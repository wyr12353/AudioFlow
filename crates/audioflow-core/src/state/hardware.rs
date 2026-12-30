use std::collections::HashMap;
use std::sync::MutexGuard;

use crate::model::{
    AudioFormat, GainMode, HardwareControlsPatch, HardwareState, PeqBand, SoftDspExtras,
    UnifiedDevice,
};
use crate::soft_eq;
use crate::{audio_win, logger, native_apo};

use super::{lock_unpoison, validate_peq_parameters, AppState, ResolvedDriver};

/// Pure safe-volume clamp decision used by hotplug handling. It only ever lowers
/// the volume to `cap`, and never changes mute state.
fn plan_safe_volume_clamp(current_volume: f32, volume_known: bool, cap: f32) -> Option<f32> {
    if volume_known && current_volume.is_finite() && cap.is_finite() {
        let cap = cap.clamp(0.0, 1.0);
        (current_volume > cap + 0.0001).then_some(cap)
    } else {
        None
    }
}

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
            if let Some(prev) = device.soft_eq_status {
                // Compare structural status fields without `limiter_gr_mdb` so
                // volatile GR telemetry changes do not trigger root UI re-renders;
                // `PeqMeterBarView` polls `read_endpoint_limiter_gr_mdb` directly.
                let structural_changed = prev.engine_installed != next.engine_installed
                    || prev.endpoint_enabled != next.endpoint_enabled
                    || prev.enhancements_disabled != next.enhancements_disabled
                    || prev.runtime_active != next.runtime_active
                    || prev.eq_enabled != next.eq_enabled
                    || prev.child_apo_ok != next.child_apo_ok
                    || prev.pending_verification != next.pending_verification;
                device.soft_eq_status = Some(next);
                if structural_changed {
                    changed = true;
                }
            }
        }
        changed
    }

    pub fn is_soft_eq_endpoint(&self, endpoint_id: &str) -> bool {
        lock_unpoison(&self.devices)
            .iter()
            .find(|d| d.endpoint_id == endpoint_id)
            .map(UnifiedDevice::uses_soft_eq_peq)
            .unwrap_or(false)
    }

    fn endpoint_volumes_by_guid(&self) -> HashMap<String, f32> {
        lock_unpoison(&self.devices)
            .iter()
            .filter_map(|d| {
                if !d.volume_known || !d.volume.is_finite() {
                    return None;
                }
                let guid = soft_eq::extract_endpoint_guid(&d.endpoint_id)?;
                Some((guid, d.volume.clamp(0.02, 1.0)))
            })
            .collect()
    }

    fn endpoint_name_guid_and_vol(
        &self,
        endpoint_id: &str,
    ) -> Result<(String, String, bool, f32, SoftDspExtras), String> {
        let devs = lock_unpoison(&self.devices);
        let dev = devs
            .iter()
            .find(|d| d.endpoint_id == endpoint_id)
            .ok_or_else(|| "Device not found".to_string())?;
        let guid = soft_eq::extract_endpoint_guid(&dev.endpoint_id)
            .ok_or_else(|| "Unable to extract Windows audio endpoint GUID".to_string())?;
        let cur_enabled = dev.hardware.as_ref().map(|h| h.peq_enabled).unwrap_or(true);
        let extras = dev
            .hardware
            .as_ref()
            .map(|h| h.soft_dsp_extras.clone())
            .unwrap_or_default();
        let vol = if dev.volume_known && dev.volume.is_finite() {
            dev.volume.clamp(0.02, 1.0)
        } else {
            extras.loudness_ref_volume
        };
        Ok((dev.name.clone(), guid, cur_enabled, vol, extras))
    }

    fn persist_soft_eq_store(
        &self,
        store: &mut MutexGuard<'_, HashMap<String, soft_eq::SoftEqEntry>>,
        next_store: HashMap<String, soft_eq::SoftEqEntry>,
    ) -> Result<(), String> {
        let volumes = self.endpoint_volumes_by_guid();
        soft_eq::save_store(&next_store)?;
        if let Err(error) = native_apo::publish_store_with_volumes(&next_store, &volumes) {
            let rollback_error = soft_eq::save_store(store).err();
            // The publish may have updated some endpoint snapshots before failing.
            // Republish the committed store so the APO, disk and UI converge again.
            let republish_error = native_apo::publish_store_with_volumes(store, &volumes).err();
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

    /// Pushes updated Windows endpoint volume into the live Soft EQ snapshot when
    /// Dynamic Equal-Loudness is enabled on that endpoint, preserving any active
    /// uncommitted live PEQ preview.
    pub fn sync_soft_eq_volume(&self, endpoint_id: &str, volume: f32) {
        if !volume.is_finite() || !self.is_soft_eq_endpoint(endpoint_id) {
            return;
        }
        let Ok((device_name, guid, cur_enabled, _, extras)) =
            self.endpoint_name_guid_and_vol(endpoint_id)
        else {
            return;
        };
        if !extras.loudness_enabled {
            return;
        }
        let store = lock_unpoison(&self.soft_eq_store);
        let live_preview = if self.peq_epochs.has_live_preview(endpoint_id) {
            lock_unpoison(&self.live_soft_eq_previews)
                .get(&guid)
                .cloned()
        } else {
            None
        };
        let entry = live_preview
            .or_else(|| store.get(&guid).cloned())
            .unwrap_or_else(|| {
                let (gain, bands, dual, right) = lock_unpoison(&self.devices)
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
                soft_eq::SoftEqEntry {
                    device_name,
                    endpoint_guid: guid,
                    enabled: cur_enabled,
                    global_gain_db: soft_eq::clamp_global_gain_db(gain),
                    bands: soft_eq::normalize_bands(&bands),
                    dual_channel_peq: dual,
                    bands_right: if dual {
                        soft_eq::normalize_bands(&right)
                    } else {
                        Vec::new()
                    },
                    extras,
                }
            });
        let _ = native_apo::publish_preview_with_volume(&entry, volume.clamp(0.02, 1.0));
    }

    /// Saves and immediately publishes Soft DSP enhancements (Limiter, Balance,
    /// Mono/Swap, BS2B Crossfeed, Dynamic Loudness) for a Soft EQ or hybrid 0-PEQ endpoint.
    pub fn set_soft_dsp_extras(
        &self,
        endpoint_id: &str,
        extras: SoftDspExtras,
    ) -> Result<SoftDspExtras, String> {
        let (_topology, endpoint_lock) = self.device_io.begin_endpoint(endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);
        self.set_soft_dsp_extras_locked(endpoint_id, extras)
    }

    fn set_soft_dsp_extras_locked(
        &self,
        endpoint_id: &str,
        extras: SoftDspExtras,
    ) -> Result<SoftDspExtras, String> {
        if !self.is_soft_eq_endpoint(endpoint_id) {
            return Err("Soft DSP enhancements require AudioFlow DSP on this endpoint".to_string());
        }
        let clean = extras.sanitized();
        let (device_name, guid, cur_enabled, cur_vol, _) =
            self.endpoint_name_guid_and_vol(endpoint_id)?;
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
                    enabled: cur_enabled,
                    global_gain_db: soft_eq::clamp_global_gain_db(cur_gain),
                    bands: soft_eq::normalize_bands(&cur_bands),
                    dual_channel_peq: cur_dual,
                    bands_right: if cur_dual {
                        soft_eq::normalize_bands(&cur_right)
                    } else {
                        Vec::new()
                    },
                    extras: clean.clone(),
                });
            entry.device_name = device_name;
            entry.extras = clean.clone();
            self.persist_soft_eq_store(&mut store, next_store)?;
            // If an uncommitted live PEQ preview is active, re-publish it with the
            // new extras so adjusting balance/crossfeed/limiter doesn't discard it.
            if self.peq_epochs.has_live_preview(endpoint_id) {
                let mut previews = lock_unpoison(&self.live_soft_eq_previews);
                if let Some(preview) = previews.get_mut(&guid) {
                    preview.extras = clean.clone();
                    let _ = native_apo::publish_preview_with_volume(preview, cur_vol);
                }
            }
        }
        self.mutate_device(endpoint_id, |d| {
            let peq_on = d.hardware.as_ref().is_some_and(|h| h.peq_enabled);
            if let Some(hw) = d.hardware.as_mut() {
                hw.soft_dsp_extras = clean.clone();
            }
            if let Some(status) = d.soft_eq_status.as_mut() {
                status.eq_enabled = peq_on || clean.has_any_active();
            }
        });
        Ok(clean)
    }

    /// Loads and validates a WAV impulse response file for the endpoint's Soft DSP
    /// partitioned FFT convolver, staging it for `audiodg.exe` and enabling convolution.
    pub fn load_convolver_ir(
        &self,
        endpoint_id: &str,
        wav_path: &std::path::Path,
    ) -> Result<(SoftDspExtras, audioflow_dsp::convolver::WavIrInfo), String> {
        let (_topology, endpoint_lock) = self.device_io.begin_endpoint(endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);
        if !self.is_soft_eq_endpoint(endpoint_id) {
            return Err("Soft DSP enhancements require AudioFlow DSP on this endpoint".to_string());
        }
        let (_, guid, _, _, mut extras) = self.endpoint_name_guid_and_vol(endpoint_id)?;
        let (display_name, hash, info) = native_apo::install_convolver_ir(&guid, wav_path)?;
        extras.convolver_ir_name = Some(display_name);
        extras.convolver_ir_hash = hash;
        extras.convolver_enabled = true;
        let saved = self.set_soft_dsp_extras_locked(endpoint_id, extras)?;
        Ok((saved, info))
    }

    /// Clears the loaded WAV impulse response and disables the convolver on `endpoint_id`.
    pub fn clear_convolver_ir(&self, endpoint_id: &str) -> Result<SoftDspExtras, String> {
        let (_topology, endpoint_lock) = self.device_io.begin_endpoint(endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);
        if !self.is_soft_eq_endpoint(endpoint_id) {
            return Err("Soft DSP enhancements require AudioFlow DSP on this endpoint".to_string());
        }
        let (_, guid, _, _, mut extras) = self.endpoint_name_guid_and_vol(endpoint_id)?;
        native_apo::clear_convolver_ir(&guid);
        extras.convolver_enabled = false;
        extras.convolver_ir_name = None;
        extras.convolver_ir_hash = 0;
        self.set_soft_dsp_extras_locked(endpoint_id, extras)
    }

    pub fn apply_soft_eq_live(
        &self,
        endpoint_id: &str,
        global_gain_db: f32,
        bands: &[PeqBand],
        bands_right: Option<&[PeqBand]>,
        epoch_guard: Option<(u64, u64)>,
    ) -> Result<bool, String> {
        let (device_name, guid, cur_enabled, cur_vol, extras) =
            self.endpoint_name_guid_and_vol(endpoint_id)?;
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
            endpoint_guid: guid.clone(),
            enabled: cur_enabled,
            global_gain_db: soft_eq::clamp_global_gain_db(global_gain_db),
            bands: soft_eq::normalize_bands(bands),
            dual_channel_peq: bands_right.is_some(),
            bands_right: bands_right
                .map(soft_eq::normalize_bands)
                .unwrap_or_default(),
            extras,
        };
        native_apo::publish_preview_with_volume(&entry, cur_vol)
            .map_err(|error| format!("AudioFlow DSP live update failed: {error}"))?;
        lock_unpoison(&self.live_soft_eq_previews).insert(guid, entry);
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
        let (device_name, guid, _, _, extras) = self.endpoint_name_guid_and_vol(endpoint_id)?;
        lock_unpoison(&self.live_soft_eq_previews).remove(&guid);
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
                    extras: extras.clone(),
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
                hw.soft_dsp_extras = extras.clone();
            }
            if let Some(status) = d.soft_eq_status.as_mut() {
                status.eq_enabled = enabled || extras.has_any_active();
            }
        });
        Ok(())
    }

    pub fn set_soft_eq_enabled(&self, endpoint_id: &str, enabled: bool) -> Result<(), String> {
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        self.peq_epochs.take_live_preview(endpoint_id);
        let (device_name, guid, _, _, extras) = self.endpoint_name_guid_and_vol(endpoint_id)?;
        let extras_active = extras.has_any_active();
        lock_unpoison(&self.live_soft_eq_previews).remove(&guid);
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
                    global_gain_db: soft_eq::clamp_global_gain_db(cur_gain),
                    bands: soft_eq::normalize_bands(&cur_bands),
                    dual_channel_peq: cur_dual,
                    bands_right: if cur_dual {
                        soft_eq::normalize_bands(&cur_right)
                    } else {
                        Vec::new()
                    },
                    extras,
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
                status.eq_enabled = enabled || extras_active;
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
            None => {
                let mut reloaded = resolved
                    .driver
                    .read_state(&resolved.hid_path, &resolved.caps)?;
                if resolved.caps.peq_uses_soft_eq {
                    let soft_hw = soft_eq::extract_endpoint_guid(endpoint_id)
                        .and_then(|g| lock_unpoison(&self.soft_eq_store).get(&g).cloned())
                        .map(|e| soft_eq::entry_to_hardware_state(&e))
                        .unwrap_or_else(soft_eq::default_hardware_state);
                    soft_eq::merge_soft_eq_into_hardware_state(&mut reloaded, &soft_hw);
                }
                reloaded
            }
        };

        let force_write = resolved.caps.write_only;
        let mut needs_reload = false;
        let write_res: Result<(), String> = (|| {
            if let Some(gm) = patch.gain_mode {
                if force_write || next.gain_mode != Some(gm) {
                    resolved.driver.set_gain_mode(&resolved.hid_path, gm)?;
                    next.gain_mode = Some(gm);
                }
            }
            if let Some(wm) = patch.dac_work_mode {
                if force_write || next.dac_work_mode != Some(wm) {
                    resolved.driver.set_dac_work_mode(&resolved.hid_path, wm)?;
                    next.dac_work_mode = Some(wm);
                }
            }
            if let Some(df) = patch.dac_filter {
                if force_write || next.dac_filter != Some(df) {
                    resolved.driver.set_dac_filter(&resolved.hid_path, df)?;
                    next.dac_filter = Some(df);
                }
            }
            if let Some(bal) = patch.dac_balance {
                if force_write || next.dac_balance != Some(bal) {
                    resolved.driver.set_dac_balance(&resolved.hid_path, bal)?;
                    next.dac_balance = Some(bal);
                }
            }
            if let Some(mg) = patch.mic_gain_db {
                let same = next
                    .mic_gain_db
                    .is_some_and(|v| (v - mg).abs() < 0.05);
                if force_write || !same {
                    resolved.driver.set_mic_gain(&resolved.hid_path, mg)?;
                    next.mic_gain_db = Some(mg);
                }
            }
            if let Some(led) = patch.led_enabled {
                if force_write || next.led_enabled != Some(led) {
                    resolved.driver.set_led_enabled(&resolved.hid_path, led)?;
                    next.led_enabled = Some(led);
                }
            }
            if let Some(dre) = patch.dre_enabled {
                if force_write || next.dre_enabled != Some(dre) {
                    resolved.driver.set_dre_enabled(&resolved.hid_path, dre)?;
                    next.dre_enabled = Some(dre);
                }
            }
            if let Some(depop) = patch.depop_enabled {
                if force_write || next.depop_enabled != Some(depop) {
                    resolved
                        .driver
                        .set_depop_enabled(&resolved.hid_path, depop)?;
                    next.depop_enabled = Some(depop);
                }
            }
            for (k, &v) in &patch.extra_values {
                if force_write || next.extra_values.get(k) != Some(&v) {
                    resolved.driver.set_extra_control(&resolved.hid_path, k, v)?;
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
            }
            Ok(())
        })();
        let mut refreshed_caps = None;
        if write_res.is_ok() && needs_reload {
            let mut next_caps = resolved.caps.clone();
            if let Ok(mut reloaded) = resolved
                .driver
                .read_state(&resolved.hid_path, &next_caps)
            {
                resolved
                    .driver
                    .refresh_capabilities(&resolved.hid_path, &mut next_caps);
                if resolved.caps.peq_uses_soft_eq {
                    soft_eq::merge_soft_eq_into_hardware_state(&mut reloaded, &next);
                }
                next = reloaded;
                refreshed_caps = Some(next_caps);
            }
        } else if write_res.is_err() && !resolved.caps.write_only {
            // Reconcile cache with actual hardware truth on partial write failure so UI/cache/device never diverge
            if let Ok(mut reloaded) = resolved
                .driver
                .read_state(&resolved.hid_path, &resolved.caps)
            {
                if resolved.caps.peq_uses_soft_eq {
                    soft_eq::merge_soft_eq_into_hardware_state(&mut reloaded, &next);
                }
                next = reloaded;
            }
        }

        // Persist the reconciled state (and any dynamic capability updates, e.g. 60/120 volume steps)
        let mut write_only_device_key: Option<String> = None;
        self.mutate_device(endpoint_id, |d| {
            d.hardware = Some(next.clone());
            if let Some(caps) = refreshed_caps.clone() {
                d.capabilities = Some(caps);
            }
            if write_res.is_ok() && force_write && !d.device_key.trim().is_empty() {
                write_only_device_key = Some(d.device_key.clone());
            }
        });
        if let Some(device_key) = write_only_device_key {
            let snap = crate::storage::write_only_snapshot_from_hw(&next);
            let mut cache = lock_unpoison(&self.write_only_hw_cache);
            if !cache.contains_key(&device_key) && cache.len() >= 128 {
                if let Some(oldest_key) = cache.keys().next().cloned() {
                    cache.remove(&oldest_key);
                }
            }
            cache.insert(device_key, snap);
            if !cfg!(test) {
                let _ = crate::storage::save_write_only_hw_cache(&cache);
            }
        }
        write_res.map(|()| next)
    }

    pub(super) fn reconcile_failed_hardware_write(
        &self,
        endpoint_id: &str,
        resolved: &ResolvedDriver,
    ) {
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
        // Invalidate any in-flight RAM preview before waiting for the endpoint lock
        // so a preview that started earlier cannot land after the factory reset.
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        let (_topology, endpoint_lock) = self.device_io.begin_endpoint(endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);
        let resolved = self.resolve_driver(endpoint_id)?;
        let lock = self.registry.device_lock(&resolved.hid_path);
        let _guard = lock_unpoison(&lock);
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        resolved
            .driver
            .restore_factory_settings(&resolved.hid_path)?;
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        self.peq_epochs.take_live_preview(endpoint_id);
        self.mark_manual_device_change(endpoint_id);
        Ok(())
    }

    /// Atomically lowers an endpoint's system volume to `cap` under the endpoint
    /// I/O lock, reading the live cached volume/mute state first. It never raises
    /// the volume and never writes mute, so a user's recent volume reduction or
    /// mute is preserved when hotplug connect actions run against a stale snapshot.
    pub fn clamp_endpoint_volume_to_cap(
        &self,
        endpoint_id: &str,
        cap: f32,
    ) -> Result<Option<f32>, String> {
        if !cap.is_finite() {
            return Err("Invalid non-finite safe volume cap".to_string());
        }
        let (_topology, endpoint_lock) = self.device_io.begin_endpoint(endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);
        let (current_volume, volume_known) = lock_unpoison(&self.devices)
            .iter()
            .find(|device| device.endpoint_id == endpoint_id)
            .map(|device| (device.volume, device.volume_known))
            .ok_or_else(|| "Device not found".to_string())?;
        let Some(target_volume) = plan_safe_volume_clamp(current_volume, volume_known, cap) else {
            return Ok(None);
        };
        audio_win::set_endpoint_volume(endpoint_id, target_volume)?;
        self.mutate_device(endpoint_id, |device| {
            device.volume = target_volume;
            device.volume_known = true;
        });
        self.sync_soft_eq_volume(endpoint_id, target_volume);
        self.mark_manual_volume_change(endpoint_id);
        Ok(Some(target_volume))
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
            self.peq_epochs.take_live_preview(endpoint_id);
            self.mark_manual_device_change(endpoint_id);
        } else {
            self.peq_epochs.mark_live_preview(endpoint_id);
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
        if !enabled {
            self.peq_epochs.take_live_preview(endpoint_id);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_volume_clamp_only_lowers_and_never_changes_mute() {
        assert_eq!(plan_safe_volume_clamp(0.9, true, 0.6), Some(0.6));
        assert_eq!(plan_safe_volume_clamp(0.6, true, 0.6), None);
        assert_eq!(plan_safe_volume_clamp(0.3, true, 0.6), None);
        assert_eq!(plan_safe_volume_clamp(0.9, false, 0.6), None);
        assert_eq!(plan_safe_volume_clamp(f32::NAN, true, 0.6), None);
        assert_eq!(plan_safe_volume_clamp(0.9, true, f32::NAN), None);
    }

    #[test]
    fn factory_restore_invalidation_clears_live_preview_epoch_state() {
        let tracker = crate::state::PeqEpochTracker::default();
        let (epoch, _gen) = tracker.register_ram_write("ep-1", None).expect("epoch");
        tracker.mark_live_preview("ep-1");
        assert!(tracker.has_live_preview("ep-1"));
        let next_epoch = tracker.invalidate_endpoint("ep-1");
        assert_ne!(next_epoch, epoch);
        assert!(tracker.take_live_preview("ep-1"));
        assert!(!tracker.has_live_preview("ep-1"));
    }
}
