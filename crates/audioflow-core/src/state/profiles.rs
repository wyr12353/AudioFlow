use crate::audio_win;
use crate::logger;
use crate::model::{
    effective_system_volume, AudioFormat, ConfigBackup, HardwareControlsPatch, HardwareSnapshot,
    HardwareState, PeqBand, ProfileApplyResult, SceneProfile,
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

    pub fn import_backup(&self, mut backup: ConfigBackup) -> Result<ConfigBackup, String> {
        storage::sanitize_settings(&mut backup.settings);
        for profile in &mut backup.profiles {
            storage::sanitize_profile(profile);
        }
        let _write_guard = lock_unpoison(&self.settings_write_lock);
        backup.settings.window_bounds = lock_unpoison(&self.settings).window_bounds.clone();
        storage::restore_backup_files(&backup.settings, &backup.profiles)?;
        let mut settings = lock_unpoison(&self.settings);
        let mut profiles = lock_unpoison(&self.profiles);
        *settings = backup.settings.clone();
        *profiles = backup.profiles.clone();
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
        let (
            target_endpoint_id,
            prev_format,
            prev_volume,
            prev_volume_known,
            prev_hw,
            is_hw_dac,
        ) = {
            let devs = lock_unpoison(&self.devices);
            let dev = key_hint
                .and_then(|k| devs.iter().find(|d| d.device_key == k))
                .or_else(|| {
                    let sel = lock_unpoison(&self.selected_endpoint);
                    sel.as_deref()
                        .and_then(|id| devs.iter().find(|d| d.endpoint_id == id))
                })
                .or_else(|| devs.first())
                .ok_or_else(|| "No connected audio device".to_string())?;
            (
                dev.endpoint_id.clone(),
                dev.current_format,
                dev.volume,
                dev.volume_known,
                dev.hardware.clone(),
                dev.is_hardware_dac(),
            )
        };
        // Serialize against volume/PEQ/format operations on the target endpoint
        // and against topology swaps, without blocking other endpoints.
        let (_topology_guard, endpoint_lock) =
            self.device_io.begin_endpoint(&target_endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);

        // Compute effective target system volume (respecting safe volume limit for hardware DACs)
        let target_volume = volume.filter(|volume| volume.is_finite()).map(|volume| {
            effective_system_volume(volume, is_hw_dac, &lock_unpoison(&self.settings))
        });

        // Pre-flight capability check before mutating Windows audio format or hardware registers
        let mut skipped_parts: Vec<String> = Vec::new();
        let is_soft_eq = self.is_soft_eq_endpoint(&target_endpoint_id);
        let resolved_driver = if hardware.is_some() && !is_soft_eq {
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
            } else if let Some(ref resolved) = resolved_driver {
                let profile_has_peq = hw.peq_enabled
                    || hw.global_gain_db.abs() >= 0.05
                    || hw.bands.iter().any(|b| b.enabled && b.gain.abs() >= 0.01)
                    || (hw.dual_channel_peq
                        && hw
                            .bands_right
                            .iter()
                            .any(|b| b.enabled && b.gain.abs() >= 0.01));
                if profile_has_peq && resolved.caps.peq_bands == 0 {
                    skipped_parts.push("peq".to_string());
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
                if already_matches {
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
}
