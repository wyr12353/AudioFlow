use std::collections::HashMap;
use std::sync::MutexGuard;

use crate::model::{
    AudioFormat, GainMode, HardwareControlsPatch, HardwareState, PeqBand, UnifiedDevice,
};
use crate::soft_eq;
use crate::{audio_win, logger, native_apo};

use super::{lock_unpoison, validate_peq_parameters, AppState, ResolvedDriver};

impl AppState {
    pub fn refresh_native_apo_status(&self) -> bool {
        let installed = native_apo::engine_status().installed;
        // Collect endpoints under the lock, then perform registry/file IO with
        // the devices lock released so volume/PEQ callers are not blocked.
        let snapshots: Vec<String> = {
            let devices = lock_unpoison(&self.devices);
            devices
                .iter()
                .filter(|device| device.soft_eq_status.is_some())
                .map(|device| device.endpoint_id.clone())
                .collect()
        };
        if snapshots.is_empty() {
            return false;
        }
        let updates: Vec<(String, crate::model::SoftEqDeviceStatus)> = snapshots
            .into_iter()
            .map(|endpoint_id| {
                let next = native_apo::endpoint_status(&endpoint_id, installed);
                (endpoint_id, next)
            })
            .collect();
        let mut devices = lock_unpoison(&self.devices);
        let mut changed = false;
        for (endpoint_id, next) in updates {
            let Some(device) = devices
                .iter_mut()
                .find(|device| device.endpoint_id == endpoint_id)
            else {
                continue;
            };
            if device.soft_eq_status.is_some() && device.soft_eq_status != Some(next) {
                device.soft_eq_status = Some(next);
                changed = true;
            }
        }
        changed
    }

    pub fn is_soft_eq_endpoint(&self, endpoint_id: &str) -> bool {
        lock_unpoison(&self.devices)
            .iter()
            .find(|d| d.endpoint_id == endpoint_id)
            .map(UnifiedDevice::is_software_eq)
            .unwrap_or(false)
    }

    fn endpoint_name_and_guid(&self, endpoint_id: &str) -> Result<(String, String, bool), String> {
        let devs = lock_unpoison(&self.devices);
        let dev = devs
            .iter()
            .find(|d| d.endpoint_id == endpoint_id)
            .ok_or_else(|| "Device not found".to_string())?;
        let guid = soft_eq::extract_endpoint_guid(&dev.endpoint_id)
            .ok_or_else(|| "Unable to extract Windows audio endpoint GUID".to_string())?;
        let cur_enabled = dev.hardware.as_ref().map(|h| h.peq_enabled).unwrap_or(true);
        Ok((dev.name.clone(), guid, cur_enabled))
    }

    fn persist_soft_eq_store(
        &self,
        store: &mut MutexGuard<'_, HashMap<String, soft_eq::SoftEqEntry>>,
        next_store: HashMap<String, soft_eq::SoftEqEntry>,
    ) -> Result<(), String> {
        soft_eq::save_store(&next_store)?;
        if let Err(error) = native_apo::publish_store(&next_store) {
            let rollback_error = soft_eq::save_store(store).err();
            // The publish may have updated some endpoint snapshots before failing.
            // Republish the committed store so the APO, disk and UI converge again.
            let republish_error = native_apo::publish_store(store).err();
            let detail = rollback_error
                .map(|rollback| format!("; rollback also failed: {rollback}"))
                .or_else(|| {
                    republish_error.map(|republish| {
                        format!("; committed snapshot republish also failed: {republish}")
                    })
                })
                .unwrap_or_default();
            logger::record("ERROR", "native_apo", &error);
            return Err(format!(
                "AudioFlow DSP configuration was not published: {error}{detail}"
            ));
        }
        **store = next_store;
        Ok(())
    }

    pub fn apply_soft_eq_live(
        &self,
        endpoint_id: &str,
        global_gain_db: f32,
        bands: &[PeqBand],
        bands_right: Option<&[PeqBand]>,
        epoch_guard: Option<(u64, u64)>,
    ) -> Result<bool, String> {
        let (device_name, guid, cur_enabled) = self.endpoint_name_and_guid(endpoint_id)?;
        // Hold the committed store lock across the file write so concurrent commits serialize,
        // without mutating `self.soft_eq_store` — uncommitted live previews must not leak into
        // `refresh_devices_internal` or `set_soft_eq_enabled` before an explicit save.
        let _store = lock_unpoison(&self.soft_eq_store);
        if let Some((expected_epoch, client_gen)) = epoch_guard {
            if !self
                .peq_epochs
                .is_ram_write_current(endpoint_id, expected_epoch, client_gen)
            {
                return Ok(false);
            }
        }
        let entry = soft_eq::SoftEqEntry {
            device_name,
            endpoint_guid: guid,
            enabled: cur_enabled,
            global_gain_db: soft_eq::clamp_global_gain_db(global_gain_db),
            bands: soft_eq::normalize_bands(bands),
            dual_channel_peq: bands_right.is_some(),
            bands_right: bands_right
                .map(soft_eq::normalize_bands)
                .unwrap_or_default(),
        };
        native_apo::publish_preview(&entry)
            .map_err(|error| format!("AudioFlow DSP live update failed: {error}"))?;
        self.peq_epochs.mark_live_preview(endpoint_id);
        Ok(true)
    }

    pub fn commit_soft_eq(
        &self,
        endpoint_id: &str,
        enabled: bool,
        global_gain_db: f32,
        bands: Vec<PeqBand>,
        bands_right: Option<Vec<PeqBand>>,
    ) -> Result<(), String> {
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        self.peq_epochs.take_live_preview(endpoint_id);
        let (device_name, guid, _) = self.endpoint_name_and_guid(endpoint_id)?;
        let norm_bands = soft_eq::normalize_bands(&bands);
        let dual_channel_peq = bands_right.is_some();
        let norm_right = bands_right
            .as_deref()
            .map(soft_eq::normalize_bands)
            .unwrap_or_default();
        let gain = soft_eq::clamp_global_gain_db(global_gain_db);
        {
            let mut store = lock_unpoison(&self.soft_eq_store);
            let mut next_store = store.clone();
            next_store.insert(
                guid.clone(),
                soft_eq::SoftEqEntry {
                    device_name,
                    endpoint_guid: guid,
                    enabled,
                    global_gain_db: gain,
                    bands: norm_bands.clone(),
                    dual_channel_peq,
                    bands_right: norm_right.clone(),
                },
            );
            self.persist_soft_eq_store(&mut store, next_store)?;
        }
        self.mutate_device(endpoint_id, |d| {
            if let Some(hw) = d.hardware.as_mut() {
                hw.peq_enabled = enabled;
                hw.global_gain_db = gain;
                hw.bands = norm_bands;
                hw.dual_channel_peq = dual_channel_peq;
                hw.bands_right = norm_right;
            }
            if let Some(status) = d.soft_eq_status.as_mut() {
                status.eq_enabled = enabled;
            }
        });
        Ok(())
    }

    pub fn set_soft_eq_enabled(&self, endpoint_id: &str, enabled: bool) -> Result<(), String> {
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        self.peq_epochs.take_live_preview(endpoint_id);
        let (device_name, guid, _) = self.endpoint_name_and_guid(endpoint_id)?;
        let (cur_gain, cur_bands, cur_dual, cur_right) = lock_unpoison(&self.devices)
            .iter()
            .find(|d| d.endpoint_id == endpoint_id)
            .and_then(|d| d.hardware.as_ref())
            .map(|h| {
                (
                    h.global_gain_db,
                    h.bands.clone(),
                    h.dual_channel_peq,
                    h.bands_right.clone(),
                )
            })
            .unwrap_or_else(|| (0.0, soft_eq::default_soft_eq_bands(), false, Vec::new()));
        {
            let mut store = lock_unpoison(&self.soft_eq_store);
            let mut next_store = store.clone();
            let entry = next_store
                .entry(guid.clone())
                .or_insert_with(|| soft_eq::SoftEqEntry {
                    device_name: device_name.clone(),
                    endpoint_guid: guid.clone(),
                    enabled,
                    global_gain_db: if cur_gain.is_finite() {
                        cur_gain.clamp(-12.0, 12.0)
                    } else {
                        0.0
                    },
                    bands: soft_eq::normalize_bands(&cur_bands),
                    dual_channel_peq: cur_dual,
                    bands_right: if cur_dual {
                        soft_eq::normalize_bands(&cur_right)
                    } else {
                        Vec::new()
                    },
                });
            entry.device_name = device_name;
            entry.enabled = enabled;
            self.persist_soft_eq_store(&mut store, next_store)?;
        }
        self.mutate_device(endpoint_id, |d| {
            if let Some(hw) = d.hardware.as_mut() {
                hw.peq_enabled = enabled;
            }
            if let Some(status) = d.soft_eq_status.as_mut() {
                status.eq_enabled = enabled;
            }
        });
        Ok(())
    }

    pub fn resolve_driver(&self, endpoint_id: &str) -> Result<ResolvedDriver, String> {
        let devs = lock_unpoison(&self.devices);
        let dev = devs
            .iter()
            .find(|d| d.endpoint_id == endpoint_id)
            .ok_or_else(|| "Device not found".to_string())?;
        let hid_path = dev
            .hid_path
            .clone()
            .ok_or_else(|| "Device has no hardware control interface".to_string())?;
        let caps = dev
            .capabilities
            .clone()
            .ok_or_else(|| "No hardware driver matched for device".to_string())?;
        let driver = self
            .registry
            .by_id(&caps.driver_id)
            .ok_or_else(|| format!("Driver {} unavailable", caps.driver_id))?;
        let peq_slot = dev.hardware.as_ref().map(|h| h.peq_slot).unwrap_or(0);
        Ok(ResolvedDriver {
            driver,
            hid_path,
            caps,
            peq_slot,
        })
    }

    pub fn set_device_format(&self, endpoint_id: &str, format: AudioFormat) -> Result<(), String> {
        let (_topology, endpoint_lock) = self.device_io.begin_endpoint(endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);
        audio_win::set_device_format(endpoint_id, format)?;
        self.mutate_device(endpoint_id, |device| {
            device.current_format = Some(format);
        });
        self.mark_manual_device_change_kind(
            endpoint_id,
            crate::process_watcher::ManualChangeKind::Format,
        );
        Ok(())
    }

    pub fn set_default_output(&self, endpoint_id: &str) -> Result<(), String> {
        let _topology_change = self.device_io.begin_topology_change();
        if !lock_unpoison(&self.devices)
            .iter()
            .any(|device| device.endpoint_id == endpoint_id)
        {
            return Err("Device not found".to_string());
        }
        audio_win::set_default_endpoint(endpoint_id)?;
        let mut devices = lock_unpoison(&self.devices);
        for device in devices.iter_mut() {
            device.is_default = device.endpoint_id == endpoint_id;
        }
        Ok(())
    }

    /// Writes only registers that actually differ from the cached hardware state,
    /// keeping the cache consistent even if a later register fails mid-batch.
    pub(super) fn apply_patch_locked(
        &self,
        endpoint_id: &str,
        resolved: &ResolvedDriver,
        patch: &HardwareControlsPatch,
    ) -> Result<HardwareState, String> {
        let cur_hw = lock_unpoison(&self.devices)
            .iter()
            .find(|d| d.endpoint_id == endpoint_id)
            .and_then(|d| d.hardware.clone());

        let mut next = match cur_hw {
            Some(h) => h,
            None => resolved
                .driver
                .read_state(&resolved.hid_path, &resolved.caps)?,
        };

        let mut write_res: Result<(), String> = Ok(());

        if let Some(gm) = patch.gain_mode {
            if next.gain_mode != Some(gm) {
                match resolved.driver.set_gain_mode(&resolved.hid_path, gm) {
                    Ok(()) => next.gain_mode = Some(gm),
                    Err(e) => write_res = Err(e),
                }
            }
        }
        if write_res.is_ok() {
            if let Some(wm) = patch.dac_work_mode {
                if next.dac_work_mode != Some(wm) {
                    match resolved.driver.set_dac_work_mode(&resolved.hid_path, wm) {
                        Ok(()) => next.dac_work_mode = Some(wm),
                        Err(e) => write_res = Err(e),
                    }
                }
            }
        }
        if write_res.is_ok() {
            if let Some(df) = patch.dac_filter {
                if next.dac_filter != Some(df) {
                    match resolved.driver.set_dac_filter(&resolved.hid_path, df) {
                        Ok(()) => next.dac_filter = Some(df),
                        Err(e) => write_res = Err(e),
                    }
                }
            }
        }
        if write_res.is_ok() {
            if let Some(bal) = patch.dac_balance {
                if next.dac_balance != Some(bal) {
                    match resolved.driver.set_dac_balance(&resolved.hid_path, bal) {
                        Ok(()) => next.dac_balance = Some(bal),
                        Err(e) => write_res = Err(e),
                    }
                }
            }
        }
        if write_res.is_ok() {
            if let Some(mg) = patch.mic_gain_db {
                let same = next
                    .mic_gain_db
                    .map(|v| (v - mg).abs() < 0.05)
                    .unwrap_or(false);
                if !same {
                    match resolved.driver.set_mic_gain(&resolved.hid_path, mg) {
                        Ok(()) => next.mic_gain_db = Some(mg),
                        Err(e) => write_res = Err(e),
                    }
                }
            }
        }
        if write_res.is_ok() {
            if let Some(led) = patch.led_enabled {
                if next.led_enabled != Some(led) {
                    match resolved.driver.set_led_enabled(&resolved.hid_path, led) {
                        Ok(()) => next.led_enabled = Some(led),
                        Err(e) => write_res = Err(e),
                    }
                }
            }
        }
        if write_res.is_ok() {
            if let Some(dre) = patch.dre_enabled {
                if next.dre_enabled != Some(dre) {
                    match resolved.driver.set_dre_enabled(&resolved.hid_path, dre) {
                        Ok(()) => next.dre_enabled = Some(dre),
                        Err(e) => write_res = Err(e),
                    }
                }
            }
        }
        if write_res.is_ok() {
            if let Some(depop) = patch.depop_enabled {
                if next.depop_enabled != Some(depop) {
                    match resolved.driver.set_depop_enabled(&resolved.hid_path, depop) {
                        Ok(()) => next.depop_enabled = Some(depop),
                        Err(e) => write_res = Err(e),
                    }
                }
            }
        }
        let mut needs_reload = false;
        if write_res.is_ok() {
            for (k, &v) in &patch.extra_values {
                if next.extra_values.get(k) != Some(&v) {
                    match resolved.driver.set_extra_control(&resolved.hid_path, k, v) {
                        Ok(()) => {
                            next.extra_values.insert(k.clone(), v);
                            if resolved
                                .caps
                                .extra_controls
                                .iter()
                                .any(|c| c.key == *k && c.reloads_state)
                            {
                                needs_reload = true;
                            }
                        }
                        Err(e) => {
                            write_res = Err(e);
                            break;
                        }
                    }
                }
            }
        }
        if write_res.is_ok() && needs_reload {
            if let Ok(reloaded) = resolved
                .driver
                .read_state(&resolved.hid_path, &resolved.caps)
            {
                next = reloaded;
            }
        } else if write_res.is_err() && !resolved.caps.write_only {
            // Reconcile cache with actual hardware truth on partial write failure so UI/cache/device never diverge
            if let Ok(reloaded) = resolved
                .driver
                .read_state(&resolved.hid_path, &resolved.caps)
            {
                next = reloaded;
            }
        }

        // Persist the reconciled state into the device cache
        self.mutate_device(endpoint_id, |d| d.hardware = Some(next.clone()));
        write_res.map(|()| next)
    }

    fn reconcile_failed_hardware_write(&self, endpoint_id: &str, resolved: &ResolvedDriver) {
        if resolved.caps.write_only {
            return;
        }
        match resolved
            .driver
            .read_state(&resolved.hid_path, &resolved.caps)
        {
            Ok(actual) => {
                self.mutate_device(endpoint_id, |device| device.hardware = Some(actual));
            }
            Err(_) => {
                self.mutate_device(endpoint_id, |device| device.hardware = None);
            }
        }
    }

    pub fn apply_hardware_patch(
        &self,
        endpoint_id: &str,
        patch: &HardwareControlsPatch,
    ) -> Result<HardwareState, String> {
        let (_topology, endpoint_lock) = self.device_io.begin_endpoint(endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);
        let resolved = self.resolve_driver(endpoint_id)?;
        let lock = self.registry.device_lock(&resolved.hid_path);
        let _g = lock_unpoison(&lock);
        let result = self.apply_patch_locked(endpoint_id, &resolved, patch);
        if result.is_ok() {
            self.mark_manual_device_change(endpoint_id);
        }
        result
    }

    pub fn restore_factory_settings(&self, endpoint_id: &str) -> Result<(), String> {
        let (_topology, endpoint_lock) = self.device_io.begin_endpoint(endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);
        let resolved = self.resolve_driver(endpoint_id)?;
        let lock = self.registry.device_lock(&resolved.hid_path);
        let _guard = lock_unpoison(&lock);
        resolved
            .driver
            .restore_factory_settings(&resolved.hid_path)?;
        self.mark_manual_device_change(endpoint_id);
        Ok(())
    }

    pub fn apply_peq_ram(
        &self,
        endpoint_id: &str,
        global_gain_db: f32,
        bands: &[PeqBand],
        generation: Option<u64>,
    ) -> Result<bool, String> {
        self.apply_peq_ram_dual(endpoint_id, global_gain_db, bands, None, generation, false)
    }

    /// Writes PEQ to RAM. When `update_cached_state` is `false` this is a
    /// temporary preview (drag / Solo): the committed hardware cache in
    /// `self.devices` and process-restore manual-override flags are left intact.
    pub fn apply_peq_ram_dual(
        &self,
        endpoint_id: &str,
        global_gain_db: f32,
        bands: &[PeqBand],
        bands_right: Option<&[PeqBand]>,
        generation: Option<u64>,
        update_cached_state: bool,
    ) -> Result<bool, String> {
        validate_peq_parameters(global_gain_db, bands)?;
        if let Some(rb) = bands_right {
            validate_peq_parameters(global_gain_db, rb)?;
        }
        // Register epoch BEFORE waiting on endpoint_lock so concurrent Flash commit / toggle /
        // slot switch / profile apply invalidates this preview before it can run.
        let Some((expected_epoch, gen)) =
            self.peq_epochs.register_ram_write(endpoint_id, generation)
        else {
            return Ok(false);
        };
        let (_topology, endpoint_lock) = self.device_io.begin_endpoint(endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);
        if !self
            .peq_epochs
            .is_ram_write_current(endpoint_id, expected_epoch, gen)
        {
            return Ok(false);
        }
        if self.is_soft_eq_endpoint(endpoint_id) {
            let result = self.apply_soft_eq_live(
                endpoint_id,
                global_gain_db,
                bands,
                bands_right,
                Some((expected_epoch, gen)),
            );
            if matches!(result, Ok(true)) && update_cached_state {
                self.mark_manual_device_change(endpoint_id);
            }
            return result;
        }
        let resolved = self.resolve_driver(endpoint_id)?;
        let bands_right = if resolved.caps.supports_dual_channel_peq() {
            bands_right
        } else {
            None
        };
        let lock = self.registry.device_lock(&resolved.hid_path);
        let _g = lock_unpoison(&lock);
        if !self
            .peq_epochs
            .is_ram_write_current(endpoint_id, expected_epoch, gen)
        {
            return Ok(false);
        }
        if let Some(rb) = bands_right {
            resolved.driver.apply_dual_peq_ram(
                &resolved.hid_path,
                resolved.peq_slot,
                global_gain_db,
                bands,
                rb,
            )?;
        } else {
            resolved.driver.apply_peq_ram(
                &resolved.hid_path,
                resolved.peq_slot,
                global_gain_db,
                bands,
            )?;
        }
        // Only committed/instant-commit RAM writes update the core's cached
        // hardware baseline; temporary previews must not pollute `device.hardware`
        // (or UI sync_from_core / profile pre-trigger snapshots would adopt them).
        if update_cached_state {
            self.mutate_device(endpoint_id, |device| {
                if let Some(hardware) = device.hardware.as_mut() {
                    hardware.global_gain_db = global_gain_db;
                    hardware.bands = bands.to_vec();
                    hardware.dual_channel_peq = bands_right.is_some();
                    hardware.bands_right = bands_right
                        .map(<[PeqBand]>::to_vec)
                        .unwrap_or_default();
                }
            });
        }
        self.peq_epochs.mark_live_preview(endpoint_id);
        if update_cached_state {
            self.mark_manual_device_change(endpoint_id);
        }
        Ok(true)
    }

    pub fn commit_peq_flash_dual(
        &self,
        endpoint_id: &str,
        enabled: bool,
        global_gain_db: f32,
        bands: Vec<PeqBand>,
        bands_right: Option<Vec<PeqBand>>,
    ) -> Result<(), String> {
        validate_peq_parameters(global_gain_db, &bands)?;
        if let Some(rb) = bands_right.as_deref() {
            validate_peq_parameters(global_gain_db, rb)?;
        }
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        let (_topology, endpoint_lock) = self.device_io.begin_endpoint(endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        if self.is_soft_eq_endpoint(endpoint_id) {
            let result =
                self.commit_soft_eq(endpoint_id, enabled, global_gain_db, bands, bands_right);
            if result.is_ok() {
                self.mark_manual_device_change(endpoint_id);
            }
            return result;
        }
        let resolved = self.resolve_driver(endpoint_id)?;
        let bands_right = if resolved.caps.supports_dual_channel_peq() {
            bands_right
        } else {
            None
        };
        let lock = self.registry.device_lock(&resolved.hid_path);
        let _g = lock_unpoison(&lock);
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        let write_res = if let Some(rb) = bands_right.as_deref() {
            resolved.driver.apply_dual_peq_ram(
                &resolved.hid_path,
                resolved.peq_slot,
                global_gain_db,
                &bands,
                rb,
            )
        } else {
            resolved.driver.apply_peq_ram(
                &resolved.hid_path,
                resolved.peq_slot,
                global_gain_db,
                &bands,
            )
        };
        if let Err(error) = write_res {
            self.reconcile_failed_hardware_write(endpoint_id, &resolved);
            return Err(error);
        }
        if let Err(error) =
            resolved
                .driver
                .commit_peq_flash(&resolved.hid_path, resolved.peq_slot, enabled)
        {
            self.reconcile_failed_hardware_write(endpoint_id, &resolved);
            return Err(error);
        }
        self.peq_epochs.take_live_preview(endpoint_id);
        let dual_channel_peq = bands_right.is_some();
        let saved_right = bands_right.unwrap_or_default();
        self.mutate_device(endpoint_id, |d| {
            if let Some(hw) = d.hardware.as_mut() {
                hw.peq_enabled = enabled;
                hw.global_gain_db = global_gain_db;
                hw.bands = bands;
                hw.dual_channel_peq = dual_channel_peq;
                hw.bands_right = saved_right;
            }
        });
        self.mark_manual_device_change(endpoint_id);
        Ok(())
    }

    pub fn set_peq_enabled(&self, endpoint_id: &str, enabled: bool) -> Result<(), String> {
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        let (_topology, endpoint_lock) = self.device_io.begin_endpoint(endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        if self.is_soft_eq_endpoint(endpoint_id) {
            let result = self.set_soft_eq_enabled(endpoint_id, enabled);
            if result.is_ok() {
                self.mark_manual_device_change(endpoint_id);
            }
            return result;
        }
        let resolved = self.resolve_driver(endpoint_id)?;
        let lock = self.registry.device_lock(&resolved.hid_path);
        let _g = lock_unpoison(&lock);
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        if let Err(error) =
            resolved
                .driver
                .set_peq_enabled(&resolved.hid_path, resolved.peq_slot, enabled)
        {
            self.reconcile_failed_hardware_write(endpoint_id, &resolved);
            return Err(error);
        }
        self.mutate_device(endpoint_id, |d| {
            if let Some(hw) = d.hardware.as_mut() {
                hw.peq_enabled = enabled;
            }
        });
        self.mark_manual_device_change(endpoint_id);
        Ok(())
    }

    pub fn select_peq_slot(&self, endpoint_id: &str, slot: u8) -> Result<HardwareState, String> {
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        let (_topology, endpoint_lock) = self.device_io.begin_endpoint(endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        let resolved = self.resolve_driver(endpoint_id)?;
        let lock = self.registry.device_lock(&resolved.hid_path);
        let _g = lock_unpoison(&lock);
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        if let Err(error) = resolved.driver.select_peq_slot(&resolved.hid_path, slot) {
            self.reconcile_failed_hardware_write(endpoint_id, &resolved);
            return Err(error);
        }
        let next_hw = match resolved
            .driver
            .read_state(&resolved.hid_path, &resolved.caps)
        {
            Ok(state) => state,
            Err(error) => {
                self.mutate_device(endpoint_id, |device| device.hardware = None);
                return Err(error);
            }
        };
        self.peq_epochs.take_live_preview(endpoint_id);
        self.mutate_device(endpoint_id, |d| {
            d.hardware = Some(next_hw.clone());
        });
        self.mark_manual_device_change(endpoint_id);
        Ok(next_hw)
    }

    pub fn set_gain_mode_internal(&self, endpoint_id: &str, mode: GainMode) -> Result<(), String> {
        let patch = HardwareControlsPatch {
            gain_mode: Some(mode),
            ..Default::default()
        };
        self.apply_hardware_patch(endpoint_id, &patch).map(|_| ())
    }

    pub fn set_led_enabled_internal(&self, endpoint_id: &str, enabled: bool) -> Result<(), String> {
        let patch = HardwareControlsPatch {
            led_enabled: Some(enabled),
            ..Default::default()
        };
        self.apply_hardware_patch(endpoint_id, &patch).map(|_| ())
    }
}
