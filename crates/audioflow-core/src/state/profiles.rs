use crate::audio_win;
use crate::eq_fit::refit_peq_bands_for_device;
use crate::logger;
use crate::model::{
    effective_system_volume_with_cap, AudioFormat, ConfigBackup, HardwareControlsPatch,
    HardwareSnapshot, HardwareState, HeadphoneApplyResult, HeadphonePreset, PeqBand,
    ProfileApplyResult, SceneProfile,
};
use crate::storage;

use super::{lock_unpoison, validate_peq_parameters, AppState};

fn bands_match(a: &[PeqBand], b: &[PeqBand]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(x, y)| {
            x.enabled == y.enabled
                && x.filter_type == y.filter_type
                && (x.freq - y.freq).abs() < 0.05
                && (x.gain - y.gain).abs() < 0.01
                && (x.q - y.q).abs() < 0.005
        })
}

fn resolve_target_endpoint_id(
    devices: &[crate::model::UnifiedDevice],
    key_hint: Option<&str>,
    selected_endpoint: Option<&str>,
) -> Result<String, String> {
    if let Some(key) = key_hint {
        return devices
            .iter()
            .find(|device| device.device_key == key)
            .map(|device| device.endpoint_id.clone())
            .ok_or_else(|| "Target device is not connected".to_string());
    }
    match selected_endpoint {
        Some(id) => devices
            .iter()
            .find(|device| device.endpoint_id == id)
            .map(|device| device.endpoint_id.clone())
            .ok_or_else(|| "Selected audio device is no longer connected".to_string()),
        None => devices
            .iter()
            .find(|device| device.is_default)
            .or_else(|| devices.first())
            .map(|device| device.endpoint_id.clone())
            .ok_or_else(|| "No connected audio device".to_string()),
    }
}

fn profile_peq_skipped_for_device(
    hw: &HardwareSnapshot,
    is_soft_eq: bool,
    hw_peq_bands: u8,
) -> bool {
    if is_soft_eq || hw_peq_bands > 0 {
        return false;
    }
    hw.peq_enabled
        || hw.global_gain_db.abs() >= 0.05
        || hw.bands.iter().any(|b| b.enabled && b.gain.abs() >= 0.01)
        || (hw.dual_channel_peq
            && hw
                .bands_right
                .iter()
                .any(|b| b.enabled && b.gain.abs() >= 0.01))
}

fn peq_state_matches(
    cur: &HardwareState,
    enabled: bool,
    global_gain_db: f32,
    bands: &[PeqBand],
    dual_channel: bool,
    bands_right: &[PeqBand],
) -> bool {
    cur.peq_enabled == enabled
        && (cur.global_gain_db - global_gain_db).abs() < 0.05
        && cur.dual_channel_peq == dual_channel
        && bands_match(&cur.bands, bands)
        && (!dual_channel || bands_match(&cur.bands_right, bands_right))
}

impl AppState {
    pub fn save_profile(&self, mut profile: SceneProfile) -> Result<Vec<SceneProfile>, String> {
        storage::sanitize_profile(&mut profile);
        let _write_guard = lock_unpoison(&self.settings_write_lock);
        let mut profiles = lock_unpoison(&self.profiles);
        let mut next = profiles.clone();
        if profile.auto_apply_on_connect {
            if let Some(device_key) = profile.device_key.as_deref() {
                for existing in &mut next {
                    if existing.id != profile.id
                        && existing.device_key.as_deref() == Some(device_key)
                    {
                        existing.auto_apply_on_connect = false;
                    }
                }
            }
        }
        if let Some(existing) = next.iter_mut().find(|existing| existing.id == profile.id) {
            *existing = profile;
        } else {
            next.push(profile);
        }
        storage::save_profiles(&next)?;
        *profiles = next.clone();
        Ok(next)
    }

    pub fn delete_profile(&self, profile_id: &str) -> Result<Vec<SceneProfile>, String> {
        let _write_guard = lock_unpoison(&self.settings_write_lock);
        let mut profiles = lock_unpoison(&self.profiles);
        let mut next = profiles.clone();
        next.retain(|profile| profile.id != profile_id);
        storage::save_profiles(&next)?;
        *profiles = next.clone();
        Ok(next)
    }

    pub fn move_profile(&self, profile_id: &str, delta: isize) -> Result<Vec<SceneProfile>, String> {
        let _write_guard = lock_unpoison(&self.settings_write_lock);
        let mut profiles = lock_unpoison(&self.profiles);
        let mut next = profiles.clone();
        let Some(idx) = next.iter().position(|p| p.id == profile_id) else {
            return Ok(next);
        };
        let target = (idx as isize + delta).clamp(0, next.len().saturating_sub(1) as isize) as usize;
        if target == idx {
            return Ok(next);
        }
        next.swap(idx, target);
        storage::save_profiles(&next)?;
        *profiles = next.clone();
        Ok(next)
    }

    pub fn save_headphone(
        &self,
        mut headphone: HeadphonePreset,
    ) -> Result<Vec<HeadphonePreset>, String> {
        storage::sanitize_headphone(&mut headphone);
        let _write_guard = lock_unpoison(&self.settings_write_lock);
        let mut list = lock_unpoison(&self.headphones);
        let mut next = list.clone();
        if let Some(existing) = next.iter_mut().find(|h| h.id == headphone.id) {
            *existing = headphone;
        } else {
            next.push(headphone);
        }
        storage::save_headphones(&next)?;
        *list = next.clone();
        Ok(next)
    }

    pub fn delete_headphone(&self, headphone_id: &str) -> Result<Vec<HeadphonePreset>, String> {
        let _write_guard = lock_unpoison(&self.settings_write_lock);
        let next = {
            let mut list = lock_unpoison(&self.headphones);
            let mut next = list.clone();
            next.retain(|h| h.id != headphone_id);
            storage::save_headphones(&next)?;
            *list = next.clone();
            next
        };
        // Clean dangling active_headphone_ids references after releasing `self.headphones`
        // to preserve canonical lock order (`settings -> profiles -> headphones`).
        let mut settings = lock_unpoison(&self.settings);
        let prev_len = settings.active_headphone_ids.len();
        settings
            .active_headphone_ids
            .retain(|_, id| id != headphone_id);
        if settings.active_headphone_ids.len() != prev_len {
            if let Err(err) = storage::save_settings(&settings) {
                logger::record(
                    "WARN",
                    "profiles",
                    &format!("failed to save settings after headphone delete: {err}"),
                );
            } else {
                let rev = self
                    .settings_revision
                    .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                    + 1;
                self.settings_saved_revision
                    .store(rev, std::sync::atomic::Ordering::Release);
            }
        }
        Ok(next)
    }

    /// Applies a HeadphonePreset to `endpoint_id` WITHOUT touching DAC sample rate,
    /// DAC filter, work mode, or LED. Automatically smart-refits the curve if the
    /// target device has fewer bands or narrower filter support, enforces the
    /// headphone's optional safe volume cap, and optionally applies its recommended gain.
    pub fn apply_headphone_internal(
        &self,
        headphone_id: &str,
        endpoint_id: &str,
    ) -> Result<HeadphoneApplyResult, String> {
        let hp = lock_unpoison(&self.headphones)
            .iter()
            .find(|h| h.id == headphone_id)
            .cloned()
            .ok_or_else(|| "Headphone preset not found".to_string())?;
        let (_topology, endpoint_lock) = self.device_io.begin_endpoint(endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);

        let (device_key, is_hw_dac, caps, cur_vol, vol_known, sample_rate) = {
            let devs = lock_unpoison(&self.devices);
            let dev = devs
                .iter()
                .find(|d| d.endpoint_id == endpoint_id)
                .ok_or_else(|| "Device not found".to_string())?;
            let sr = dev
                .current_format
                .map(|f| f64::from(f.sample_rate))
                .unwrap_or(crate::biquad::DEFAULT_SAMPLE_RATE);
            (
                dev.device_key.clone(),
                dev.is_hardware_dac(),
                dev.capabilities.clone(),
                dev.volume,
                dev.volume_known,
                sr,
            )
        };
        let caps = caps.ok_or_else(|| {
            "Target device has no PEQ capability (enable AudioFlow DSP first)".to_string()
        })?;
        if caps.peq_bands == 0 {
            return Err(
                "Target device has 0 PEQ bands (enable AudioFlow DSP first)".to_string(),
            );
        }

        // 1. Enforce effective safe volume ceiling (per-headphone override OR global
        //    safe limit fallback when switching from a high-cap preset back to None)
        //    BEFORE raising EQ/gain.
        let mut volume_clamped_to = None;
        let settings_snap = lock_unpoison(&self.settings).clone();
        let effective_vol = crate::model::effective_system_volume_with_cap(
            cur_vol,
            is_hw_dac,
            &settings_snap,
            hp.safe_volume_limit_percent,
        );
        if (is_hw_dac || hp.safe_volume_limit_percent.is_some())
            && vol_known
            && cur_vol > effective_vol + 0.002
        {
            audio_win::set_endpoint_volume(endpoint_id, effective_vol)?;
            self.mutate_device(endpoint_id, |d| {
                d.volume = effective_vol;
                d.volume_known = true;
            });
            self.sync_soft_eq_volume(endpoint_id, effective_vol);
            volume_clamped_to = Some(effective_vol);
        }

        // 2. Smart refit curve (L, and R if dual-channel) to device caps
        let fit_l = refit_peq_bands_for_device(&hp.bands, hp.preamp_db, &caps, sample_rate);
        let (dual_right, effective_preamp_db, refitted, rmse_db) = if hp.dual_channel_peq
            && !hp.bands_right.is_empty()
            && caps.supports_dual_channel_peq()
        {
            let fit_r =
                refit_peq_bands_for_device(&hp.bands_right, hp.preamp_db, &caps, sample_rate);
            let combined_preamp = crate::biquad::clamp_global_gain_db(
                fit_l.recommended_preamp_db.min(fit_r.recommended_preamp_db),
                Some(&caps),
            );
            let rmse = fit_l
                .rmse_db
                .into_iter()
                .chain(fit_r.rmse_db)
                .fold(None, |acc: Option<f32>, v| Some(acc.map_or(v, |a| a.max(v))));
            (
                Some(fit_r.bands),
                combined_preamp,
                fit_l.refitted || fit_r.refitted,
                rmse,
            )
        } else {
            (
                None,
                fit_l.recommended_preamp_db,
                fit_l.refitted,
                fit_l.rmse_db,
            )
        };

        // 3. Write PEQ (Soft EQ or Hardware)
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        if caps.uses_soft_eq_peq() {
            self.commit_soft_eq(
                endpoint_id,
                true,
                effective_preamp_db,
                fit_l.bands,
                dual_right,
            )?;
        } else {
            let resolved = self.resolve_driver(endpoint_id)?;
            let lock = self.registry.device_lock(&resolved.hid_path);
            let _g = lock_unpoison(&lock);
            let write_res = if let Some(ref rb) = dual_right {
                resolved.driver.apply_dual_peq_ram(
                    &resolved.hid_path,
                    resolved.peq_slot,
                    effective_preamp_db,
                    &fit_l.bands,
                    rb,
                )
            } else {
                resolved.driver.apply_peq_ram(
                    &resolved.hid_path,
                    resolved.peq_slot,
                    effective_preamp_db,
                    &fit_l.bands,
                )
            }
            .and_then(|_| {
                resolved
                    .driver
                    .commit_peq_flash(&resolved.hid_path, resolved.peq_slot, true)
            });
            if let Err(err) = write_res {
                self.reconcile_failed_hardware_write(endpoint_id, &resolved);
                return Err(err);
            }
            self.peq_epochs.take_live_preview(endpoint_id);
            let dual = dual_right.is_some();
            self.mutate_device(endpoint_id, |d| {
                if let Some(hw) = d.hardware.as_mut() {
                    hw.peq_enabled = true;
                    hw.global_gain_db = effective_preamp_db;
                    hw.bands = fit_l.bands;
                    hw.dual_channel_peq = dual;
                    hw.bands_right = dual_right.unwrap_or_default();
                }
            });
        }

        // 4. Optional recommended gain mode (only if hardware supports gain mode)
        let mut gain_applied = None;
        if let Some(gm) = hp.recommended_gain_mode {
            if caps.has_gain_mode && (gm != crate::model::GainMode::Medium || caps.has_medium_gain)
            {
                if let Ok(resolved) = self.resolve_driver(endpoint_id) {
                    let lock = self.registry.device_lock(&resolved.hid_path);
                    let _g = lock_unpoison(&lock);
                    let patch = HardwareControlsPatch {
                        gain_mode: Some(gm),
                        ..Default::default()
                    };
                    if self
                        .apply_patch_locked(endpoint_id, &resolved, &patch)
                        .is_ok()
                    {
                        gain_applied = Some(gm);
                    }
                }
            }
        }

        // 5. Persist active headphone binding for this device_key
        {
            let _write_guard = lock_unpoison(&self.settings_write_lock);
            let mut settings = lock_unpoison(&self.settings);
            settings
                .active_headphone_ids
                .insert(device_key, hp.id.clone());
            let rev = self
                .settings_revision
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                + 1;
            match storage::save_settings(&settings) {
                Ok(()) => {
                    self.settings_saved_revision
                        .store(rev, std::sync::atomic::Ordering::Release);
                }
                Err(error) => {
                    crate::logger::record(
                        "WARN",
                        "storage",
                        &format!("Failed to persist active headphone binding: {error}"),
                    );
                }
            }
        }

        self.mark_manual_device_change(endpoint_id);
        let device = lock_unpoison(&self.devices)
            .iter()
            .find(|d| d.endpoint_id == endpoint_id)
            .cloned()
            .ok_or_else(|| "Device disconnected during headphone apply".to_string())?;
        Ok(HeadphoneApplyResult {
            device,
            refitted,
            refit_rmse_db: rmse_db,
            volume_clamped_to,
            gain_applied,
        })
    }

    pub fn import_backup(&self, mut backup: ConfigBackup) -> Result<ConfigBackup, String> {
        storage::sanitize_settings(&mut backup.settings);
        storage::deduplicate_profile_ids(&mut backup.profiles);
        storage::deduplicate_headphone_ids(&mut backup.headphones);
        let _write_guard = lock_unpoison(&self.settings_write_lock);
        backup.settings.window_bounds = lock_unpoison(&self.settings).window_bounds.clone();
        let include_headphones = backup.version >= 3 || !backup.headphones.is_empty();
        storage::restore_backup_files(
            &backup.settings,
            &backup.profiles,
            include_headphones.then_some(backup.headphones.as_slice()),
        )?;
        let mut settings = lock_unpoison(&self.settings);
        let mut profiles = lock_unpoison(&self.profiles);
        let mut headphones = lock_unpoison(&self.headphones);
        *settings = backup.settings.clone();
        *profiles = backup.profiles.clone();
        if include_headphones {
            *headphones = backup.headphones.clone();
        }
        let revision = self
            .settings_revision
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        self.settings_saved_revision
            .store(revision, std::sync::atomic::Ordering::Release);
        Ok(backup)
    }

    pub fn notify_manual_profile_apply(&self, device_key: &str) {
        lock_unpoison(&self.process_switch).notify_manual_override(device_key);
    }

    pub fn mark_manual_device_change(&self, endpoint_id: &str) {
        self.mark_manual_device_change_kind(
            endpoint_id,
            crate::process_watcher::ManualChangeKind::Hardware,
        );
    }

    pub fn mark_manual_volume_change(&self, endpoint_id: &str) {
        self.mark_manual_device_change_kind(
            endpoint_id,
            crate::process_watcher::ManualChangeKind::Volume,
        );
    }

    pub(super) fn mark_manual_device_change_kind(
        &self,
        endpoint_id: &str,
        kind: crate::process_watcher::ManualChangeKind,
    ) {
        let device_key = lock_unpoison(&self.devices)
            .iter()
            .find(|device| device.endpoint_id == endpoint_id)
            .map(|device| device.device_key.clone());
        if let Some(device_key) = device_key {
            lock_unpoison(&self.process_switch).notify_manual_override_kind(&device_key, kind);
        }
    }

    pub fn apply_profile_internal(
        &self,
        profile_id: &str,
        target_device_key: Option<&str>,
    ) -> Result<ProfileApplyResult, String> {
        self.apply_profile_internal_with_flash(profile_id, target_device_key, true)
    }

    /// `write_flash = false` is used for process auto-switching, where rapid
    /// game start/stop cycles must not wear out the DAC's flash.
    pub fn apply_profile_internal_with_flash(
        &self,
        profile_id: &str,
        target_device_key: Option<&str>,
        write_flash: bool,
    ) -> Result<ProfileApplyResult, String> {
        let profile = lock_unpoison(&self.profiles)
            .iter()
            .find(|p| p.id == profile_id)
            .cloned()
            .ok_or_else(|| "Profile not found".to_string())?;
        let key_hint = match profile.device_key.as_deref() {
            Some(bound_key) => {
                if target_device_key.is_some_and(|target| target != bound_key) {
                    return Err(
                        "Profile is bound to a different device than the requested target"
                            .to_string(),
                    );
                }
                let connected = lock_unpoison(&self.devices)
                    .iter()
                    .any(|device| device.device_key == bound_key);
                if !connected {
                    return Err(
                        "Profile is bound to a device that is not currently connected".to_string(),
                    );
                }
                Some(bound_key)
            }
            None => target_device_key,
        };
        self.apply_snapshot_internal_with_flash(
            key_hint,
            profile.audio_format,
            profile.volume,
            profile.hardware,
            write_flash,
        )
    }

    pub fn apply_snapshot_internal(
        &self,
        key_hint: Option<&str>,
        audio_format: Option<AudioFormat>,
        volume: Option<f32>,
        hardware: Option<HardwareSnapshot>,
    ) -> Result<ProfileApplyResult, String> {
        self.apply_snapshot_internal_with_flash(key_hint, audio_format, volume, hardware, true)
    }

    pub fn apply_snapshot_internal_with_flash(
        &self,
        key_hint: Option<&str>,
        audio_format: Option<AudioFormat>,
        volume: Option<f32>,
        hardware: Option<HardwareSnapshot>,
        write_flash: bool,
    ) -> Result<ProfileApplyResult, String> {
        if let Some(hardware) = hardware.as_ref() {
            validate_peq_parameters(hardware.global_gain_db, &hardware.bands)?;
            if hardware.dual_channel_peq && !hardware.bands_right.is_empty() {
                validate_peq_parameters(hardware.global_gain_db, &hardware.bands_right)?;
            }
        }
        let target_endpoint_id = {
            let devs = lock_unpoison(&self.devices);
            let sel = lock_unpoison(&self.selected_endpoint);
            resolve_target_endpoint_id(&devs, key_hint, sel.as_deref())?
        };
        // Serialize against volume/PEQ/format operations on the target endpoint
        // and against topology swaps, without blocking other endpoints.
        let (_topology_guard, endpoint_lock) =
            self.device_io.begin_endpoint(&target_endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);

        let (
            target_device_key,
            prev_format,
            prev_volume,
            prev_volume_known,
            prev_hw,
            is_hw_dac,
        ) = {
            let devs = lock_unpoison(&self.devices);
            let dev = devs
                .iter()
                .find(|d| d.endpoint_id == target_endpoint_id)
                .ok_or_else(|| "Target device disconnected before apply".to_string())?;
            if let Some(k) = key_hint {
                if dev.device_key != k {
                    return Err("Target device is not connected".to_string());
                }
            }
            (
                dev.device_key.clone(),
                dev.current_format,
                dev.volume,
                dev.volume_known,
                dev.hardware.clone(),
                dev.is_hardware_dac(),
            )
        };

        // Compute effective target system volume (respecting headphone/global safe volume limit)
        let hp_cap = self.active_headphone_safe_cap(&target_device_key);
        let target_volume = volume.filter(|volume| volume.is_finite()).map(|volume| {
            effective_system_volume_with_cap(
                volume,
                is_hw_dac,
                &lock_unpoison(&self.settings),
                hp_cap,
            )
        });

        // Pre-flight capability check before mutating Windows audio format or hardware registers
        let mut skipped_parts: Vec<String> = Vec::new();
        let is_soft_eq = self.is_soft_eq_endpoint(&target_endpoint_id);
        let resolved_driver = if hardware.is_some() {
            self.resolve_driver(&target_endpoint_id).ok()
        } else {
            None
        };

        if let Some(ref hw) = hardware {
            if !is_soft_eq && resolved_driver.is_none() {
                if audio_format.is_none() && target_volume.is_none() {
                    return Err(
                        "Target device does not support hardware or Soft EQ parameters from this profile"
                            .to_string(),
                    );
                }
                skipped_parts.push("hardware".to_string());
            } else if !is_soft_eq {
                if let Some(ref resolved) = resolved_driver {
                    if profile_peq_skipped_for_device(hw, is_soft_eq, resolved.caps.peq_bands) {
                        skipped_parts.push("peq".to_string());
                    }
                }
            }
        }

        // 1. Apply Windows sample rate / bit depth only when it actually changed
        //    (avoids costly audio-engine stream teardown & glitch on identical formats)
        let mut format_changed = false;
        if let Some(fmt) = audio_format {
            if prev_format != Some(fmt) {
                audio_win::set_device_format(&target_endpoint_id, fmt)?;
                self.mutate_device(&target_endpoint_id, |d| d.current_format = Some(fmt));
                format_changed = true;
            }
        }

        // 1b. If the profile lowers system volume, apply it BEFORE hardware/PEQ to avoid loud transients
        let mut volume_changed = false;
        if let Some(vol) = target_volume {
            if vol + 0.002 < prev_volume {
                if let Err(err) = audio_win::set_endpoint_volume(&target_endpoint_id, vol) {
                    if format_changed {
                        if let Some(prev_fmt) = prev_format {
                            if audio_win::set_device_format(&target_endpoint_id, prev_fmt).is_ok() {
                                self.mutate_device(&target_endpoint_id, |d| {
                                    d.current_format = Some(prev_fmt)
                                });
                            }
                        }
                    }
                    return Err(err);
                }
                self.mutate_device(&target_endpoint_id, |d| {
                    d.volume = vol;
                    d.volume_known = true;
                });
                self.sync_soft_eq_volume(&target_endpoint_id, vol);
                volume_changed = true;
            }
        }

        // 2. Apply hardware controls + PEQ (or Soft EQ) if included in profile
        let hw_step_res: Result<(), String> = if let Some(hw) = hardware {
            self.peq_epochs.invalidate_endpoint(&target_endpoint_id);
            let had_live_preview = self.peq_epochs.take_live_preview(&target_endpoint_id);
            let dual_right = if hw.dual_channel_peq && !hw.bands_right.is_empty() {
                Some(hw.bands_right.clone())
            } else {
                None
            };
            if is_soft_eq {
                // Hybrid 0-PEQ hardware DACs also apply non-PEQ hardware controls first!
                // Aggregate the error into `hw_step_res` (instead of `?` escaping the
                // function) so format/volume rollback below runs on failure.
                let hybrid_controls_res: Result<(), String> = if let Some(ref resolved) =
                    resolved_driver
                {
                    let lock = self.registry.device_lock(&resolved.hid_path);
                    let _g = lock_unpoison(&lock);
                    let mut patch = HardwareControlsPatch::from(&hw);
                    resolved.caps.filter_controls_patch(&mut patch);
                    self.apply_patch_locked(&target_endpoint_id, resolved, &patch)
                        .map(|_| ())
                } else {
                    Ok(())
                };
                hybrid_controls_res.and_then(|()| {
                    let target_dual = dual_right.is_some();
                    let right_slice = dual_right.as_deref().unwrap_or(&[]);
                    let already_matches = !had_live_preview
                        && prev_hw.as_ref().is_some_and(|cur| {
                            peq_state_matches(
                                cur,
                                hw.peq_enabled,
                                hw.global_gain_db,
                                &hw.bands,
                                target_dual,
                                right_slice,
                            )
                        });
                    // Pre-hybrid 0-PEQ DAC profiles have empty bands & disabled PEQ;
                    // do not wipe the user's active Hybrid Soft EQ curve when applying them.
                    let is_empty_legacy_hybrid = resolved_driver.is_some()
                        && hw.bands.is_empty()
                        && !hw.peq_enabled
                        && hw.global_gain_db.abs() < 0.01
                        && !hw.dual_channel_peq;
                    if already_matches || is_empty_legacy_hybrid {
                        Ok(())
                    } else {
                        self.commit_soft_eq(
                            &target_endpoint_id,
                            hw.peq_enabled,
                            hw.global_gain_db,
                            hw.bands,
                            dual_right,
                        )
                    }
                })
            } else if let Some(resolved) = resolved_driver {
                let lock = self.registry.device_lock(&resolved.hid_path);
                let _g = lock_unpoison(&lock);
                self.peq_epochs.invalidate_endpoint(&target_endpoint_id);
                let mut patch = HardwareControlsPatch::from(&hw);
                resolved.caps.filter_controls_patch(&mut patch);
                match self.apply_patch_locked(&target_endpoint_id, &resolved, &patch) {
                    Ok(updated_hw) => {
                        let active_slot = updated_hw.peq_slot;
                        if resolved.caps.peq_bands > 0 {
                            let effective_dual =
                                dual_right.is_some() && resolved.caps.supports_dual_channel_peq();
                            let right_slice = if effective_dual {
                                dual_right.as_deref().unwrap_or(&[])
                            } else {
                                &[]
                            };
                            let peq_unchanged = !had_live_preview
                                && !resolved.caps.write_only
                                && peq_state_matches(
                                    &updated_hw,
                                    hw.peq_enabled,
                                    hw.global_gain_db,
                                    &hw.bands,
                                    effective_dual,
                                    right_slice,
                                );
                            if peq_unchanged {
                                Ok(())
                            } else {
                                let write_res = if effective_dual {
                                    resolved.driver.apply_dual_peq_ram(
                                        &resolved.hid_path,
                                        active_slot,
                                        hw.global_gain_db,
                                        &hw.bands,
                                        right_slice,
                                    )
                                } else {
                                    resolved.driver.apply_peq_ram(
                                        &resolved.hid_path,
                                        active_slot,
                                        hw.global_gain_db,
                                        &hw.bands,
                                    )
                                };
                                write_res
                                    .and_then(|_| {
                                        if write_flash {
                                            resolved.driver.commit_peq_flash(
                                                &resolved.hid_path,
                                                active_slot,
                                                hw.peq_enabled,
                                            )
                                        } else if resolved.caps.has_peq_toggle
                                            && updated_hw.peq_enabled != hw.peq_enabled
                                        {
                                            resolved.driver.set_peq_enabled(
                                                &resolved.hid_path,
                                                active_slot,
                                                hw.peq_enabled,
                                            )
                                        } else {
                                            Ok(())
                                        }
                                    })
                                    .map(|_| {
                                        self.mutate_device(&target_endpoint_id, |d| {
                                            if let Some(cur) = d.hardware.as_mut() {
                                                cur.peq_enabled = hw.peq_enabled;
                                                cur.global_gain_db = hw.global_gain_db;
                                                cur.bands = hw.bands;
                                                cur.dual_channel_peq = effective_dual;
                                                cur.bands_right = if effective_dual {
                                                    dual_right.unwrap_or_default()
                                                } else {
                                                    Vec::new()
                                                };
                                            }
                                        });
                                    })
                            }
                        } else {
                            Ok(())
                        }
                    }
                    Err(e) => Err(e),
                }
            } else {
                Ok(())
            }
        } else {
            Ok(())
        };

        if let Err(err) = hw_step_res {
            // Roll back step 1 audio format & volume changes so partial failure never leaves stray mutations
            // Only restore a volume we actually observed; the unknown fallback
            // (1.0) must never be written back as a "restore".
            if volume_changed
                && prev_volume_known
                && audio_win::set_endpoint_volume(&target_endpoint_id, prev_volume).is_ok()
            {
                self.mutate_device(&target_endpoint_id, |d| {
                    d.volume = prev_volume;
                    d.volume_known = true;
                });
                self.sync_soft_eq_volume(&target_endpoint_id, prev_volume);
            }
            if format_changed {
                if let Some(prev_fmt) = prev_format {
                    if audio_win::set_device_format(&target_endpoint_id, prev_fmt).is_ok() {
                        self.mutate_device(&target_endpoint_id, |d| {
                            d.current_format = Some(prev_fmt)
                        });
                    }
                }
            }
            return Err(err);
        }

        // 3. If the profile raises system volume, apply it AFTER hardware/PEQ succeeds.
        // A failure here must not report the whole apply as failed: format and PEQ
        // are already committed and cannot be cheaply rolled back.
        if let Some(vol) = target_volume {
            if !volume_changed && (vol - prev_volume).abs() >= 0.002 {
                match audio_win::set_endpoint_volume(&target_endpoint_id, vol) {
                    Ok(()) => {
                        self.mutate_device(&target_endpoint_id, |d| {
                            d.volume = vol;
                            d.volume_known = true;
                        });
                        self.sync_soft_eq_volume(&target_endpoint_id, vol);
                    }
                    Err(error) => {
                        logger::record(
                            "WARN",
                            "profiles",
                            &format!("volume raise after profile apply failed: {error}"),
                        );
                        skipped_parts.push("volume".to_string());
                    }
                }
            }
        }

        // All applied fields (format, volume, hardware controls, PEQ / Soft EQ) are already
        // synchronized into `self.devices`; avoid triggering a multi-second full endpoint/HID rescan.
        let device = lock_unpoison(&self.devices)
            .iter()
            .find(|d| d.endpoint_id == target_endpoint_id)
            .cloned()
            .ok_or_else(|| "Device disconnected during profile apply".to_string())?;
        Ok(ProfileApplyResult {
            device,
            skipped_parts,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::FilterType;

    fn sample_band(freq: f32, gain: f32, q: f32) -> PeqBand {
        PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::PK,
            freq,
            gain,
            q,
        }
    }

    #[test]
    fn peq_state_matches_detects_equal_and_changed_bands() {
        let mut hw: HardwareState = serde_json::from_value(serde_json::json!({
            "firmwareVersion": null,
            "peqSlot": 0,
            "peqEnabled": true,
            "globalGainDb": -2.0,
            "bands": []
        }))
        .expect("valid hardware state");
        hw.bands = vec![sample_band(1000.0, 2.5, 1.4)];

        assert!(peq_state_matches(
            &hw,
            true,
            -2.01,
            &[sample_band(1000.02, 2.502, 1.401)],
            false,
            &[],
        ));
        assert!(!peq_state_matches(
            &hw,
            false,
            -2.0,
            &[sample_band(1000.0, 2.5, 1.4)],
            false,
            &[],
        ));
        assert!(!peq_state_matches(
            &hw,
            true,
            -2.0,
            &[sample_band(1000.0, 3.0, 1.4)],
            false,
            &[],
        ));
        assert!(!peq_state_matches(
            &hw,
            true,
            -2.0,
            &[sample_band(1000.0, 2.5, 1.4)],
            true,
            &[sample_band(500.0, 1.0, 1.0)],
        ));
    }

    fn test_device(endpoint_id: &str, device_key: &str, is_default: bool) -> crate::model::UnifiedDevice {
        crate::model::UnifiedDevice {
            device_key: device_key.to_string(),
            endpoint_id: endpoint_id.to_string(),
            name: endpoint_id.to_string(),
            is_default,
            volume: 0.5,
            muted: false,
            volume_known: true,
            current_format: None,
            supported_formats: Vec::new(),
            vid: None,
            pid: None,
            manufacturer: None,
            product: None,
            serial: None,
            hid_path: None,
            capabilities: None,
            hardware: None,
            hardware_read_error: None,
            soft_eq_status: None,
            art_kind: Default::default(),
            legacy_image_name: None,
            usb_pnp: None,
            container_id: None,
        }
    }

    #[test]
    fn target_resolution_rejects_missing_selected_endpoint_and_prefers_default() {
        let devices = vec![
            test_device("ep-1", "key-1", false),
            test_device("ep-2", "key-2", true),
        ];
        assert_eq!(
            resolve_target_endpoint_id(&devices, Some("key-1"), None).unwrap(),
            "ep-1"
        );
        assert!(resolve_target_endpoint_id(&devices, Some("missing"), None).is_err());
        assert_eq!(
            resolve_target_endpoint_id(&devices, None, Some("ep-1")).unwrap(),
            "ep-1"
        );
        let err = resolve_target_endpoint_id(&devices, None, Some("ep-missing"))
            .expect_err("selected endpoint must not fall back to first device");
        assert!(err.contains("no longer connected"), "{err}");
        assert_eq!(resolve_target_endpoint_id(&devices, None, None).unwrap(), "ep-2");

        let no_default = vec![test_device("ep-a", "key-a", false)];
        assert_eq!(
            resolve_target_endpoint_id(&no_default, None, None).unwrap(),
            "ep-a"
        );
        assert!(resolve_target_endpoint_id(&[], None, None).is_err());
    }

    #[test]
    fn hybrid_zero_peq_dac_does_not_mark_peq_as_skipped() {
        let snap = HardwareSnapshot {
            peq_enabled: true,
            global_gain_db: -2.0,
            bands: vec![sample_band(1000.0, 3.0, 1.4)],
            dual_channel_peq: false,
            bands_right: Vec::new(),
            gain_mode: None,
            dac_filter: None,
            dac_work_mode: None,
            dac_balance: None,
            mic_gain_db: None,
            led_enabled: None,
            dre_enabled: None,
            depop_enabled: None,
            extra_values: Default::default(),
        };
        assert!(profile_peq_skipped_for_device(&snap, false, 0));
        assert!(!profile_peq_skipped_for_device(&snap, true, 0));
        assert!(!profile_peq_skipped_for_device(&snap, false, 10));
    }
}
