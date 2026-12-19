use crate::audio_win;
use crate::model::{
    effective_system_volume, AudioFormat, ConfigBackup, HardwareControlsPatch, HardwareSnapshot,
    ProfileApplyResult, SceneProfile,
};
use crate::storage;

use super::{lock_unpoison, validate_peq_parameters, AppState};

impl AppState {
    pub fn save_profile(&self, mut profile: SceneProfile) -> Result<Vec<SceneProfile>, String> {
        storage::sanitize_profile(&mut profile);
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
        let mut profiles = lock_unpoison(&self.profiles);
        let mut next = profiles.clone();
        next.retain(|profile| profile.id != profile_id);
        storage::save_profiles(&next)?;
        *profiles = next.clone();
        Ok(next)
    }

    pub fn move_profile(&self, profile_id: &str, delta: isize) -> Result<Vec<SceneProfile>, String> {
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
        let mut settings = lock_unpoison(&self.settings);
        let mut profiles = lock_unpoison(&self.profiles);
        backup.settings.window_bounds = settings.window_bounds.clone();
        storage::restore_backup_files(&backup.settings, &backup.profiles)?;
        *settings = backup.settings.clone();
        *profiles = backup.profiles.clone();
        Ok(backup)
    }

    pub fn notify_manual_profile_apply(&self, device_key: &str) {
        lock_unpoison(&self.process_switch).notify_manual_override(device_key);
    }

    pub fn mark_manual_device_change(&self, endpoint_id: &str) {
        let device_key = lock_unpoison(&self.devices)
            .iter()
            .find(|device| device.endpoint_id == endpoint_id)
            .map(|device| device.device_key.clone());
        if let Some(device_key) = device_key {
            self.notify_manual_profile_apply(&device_key);
        }
    }

    pub fn apply_profile_internal(
        &self,
        profile_id: &str,
        target_device_key: Option<&str>,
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
                Some(bound_key)
            }
            None => target_device_key,
        };
        self.apply_snapshot_internal(
            key_hint,
            profile.audio_format,
            profile.volume,
            profile.hardware,
        )
    }

    pub fn apply_snapshot_internal(
        &self,
        key_hint: Option<&str>,
        audio_format: Option<AudioFormat>,
        volume: Option<f32>,
        hardware: Option<HardwareSnapshot>,
    ) -> Result<ProfileApplyResult, String> {
        let _topology_change = self.device_io.begin_topology_change();
        if let Some(hardware) = hardware.as_ref() {
            validate_peq_parameters(hardware.global_gain_db, &hardware.bands)?;
            if hardware.dual_channel_peq && !hardware.bands_right.is_empty() {
                validate_peq_parameters(hardware.global_gain_db, &hardware.bands_right)?;
            }
        }
        let (target_endpoint_id, prev_format, prev_volume, is_hw_dac) = {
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
                dev.is_hardware_dac(),
            )
        };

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

        // 1. Apply Windows sample rate / bit depth if included in profile
        let mut format_changed = false;
        if let Some(fmt) = audio_format {
            audio_win::set_device_format(&target_endpoint_id, fmt)?;
            self.mutate_device(&target_endpoint_id, |d| d.current_format = Some(fmt));
            format_changed = true;
        }

        // 1b. If the profile lowers system volume, apply it BEFORE hardware/PEQ to avoid loud transients
        let mut volume_changed = false;
        if let Some(vol) = target_volume {
            if vol < prev_volume {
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
                self.mutate_device(&target_endpoint_id, |d| d.volume = vol);
                volume_changed = true;
            }
        }

        // 2. Apply hardware controls + PEQ (or Soft EQ) if included in profile
        let hw_step_res: Result<(), String> = if let Some(hw) = hardware {
            self.peq_epochs.invalidate_endpoint(&target_endpoint_id);
            let dual_right = if hw.dual_channel_peq && !hw.bands_right.is_empty() {
                Some(hw.bands_right.clone())
            } else {
                None
            };
            if is_soft_eq {
                self.commit_soft_eq(
                    &target_endpoint_id,
                    hw.peq_enabled,
                    hw.global_gain_db,
                    hw.bands,
                    dual_right,
                )
            } else if let Some(resolved) = resolved_driver {
                let lock = self.registry.device_lock(&resolved.hid_path);
                let _g = lock_unpoison(&lock);
                self.peq_epochs.invalidate_endpoint(&target_endpoint_id);
                let patch = HardwareControlsPatch::from(&hw);
                match self.apply_patch_locked(&target_endpoint_id, &resolved, &patch) {
                    Ok(updated_hw) => {
                        let active_slot = updated_hw.peq_slot;
                        if resolved.caps.peq_bands > 0 {
                            let write_res = if let Some(ref rb) = dual_right {
                                if resolved.caps.supports_dual_channel_peq() {
                                    resolved.driver.apply_dual_peq_ram(
                                        &resolved.hid_path,
                                        active_slot,
                                        hw.global_gain_db,
                                        &hw.bands,
                                        rb,
                                    )
                                } else {
                                    resolved.driver.apply_peq_ram(
                                        &resolved.hid_path,
                                        active_slot,
                                        hw.global_gain_db,
                                        &hw.bands,
                                    )
                                }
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
                                    resolved.driver.commit_peq_flash(
                                        &resolved.hid_path,
                                        active_slot,
                                        hw.peq_enabled,
                                    )
                                })
                                .map(|_| {
                                    self.mutate_device(&target_endpoint_id, |d| {
                                        if let Some(cur) = d.hardware.as_mut() {
                                            cur.peq_enabled = hw.peq_enabled;
                                            cur.global_gain_db = hw.global_gain_db;
                                            cur.bands = hw.bands;
                                            cur.dual_channel_peq =
                                                dual_right.is_some()
                                                    && resolved.caps.supports_dual_channel_peq();
                                            cur.bands_right = if cur.dual_channel_peq {
                                                dual_right.unwrap_or_default()
                                            } else {
                                                Vec::new()
                                            };
                                        }
                                    });
                                })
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
            if volume_changed
                && audio_win::set_endpoint_volume(&target_endpoint_id, prev_volume).is_ok()
            {
                self.mutate_device(&target_endpoint_id, |d| d.volume = prev_volume);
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

        // 3. If the profile raises (or keeps) system volume, apply it AFTER hardware/PEQ succeeds
        if let Some(vol) = target_volume {
            if !volume_changed {
                audio_win::set_endpoint_volume(&target_endpoint_id, vol)?;
                self.mutate_device(&target_endpoint_id, |d| d.volume = vol);
            }
        }

        let devices = self.refresh_devices_internal_locked(true)?;
        let device = devices
            .into_iter()
            .find(|d| d.endpoint_id == target_endpoint_id)
            .ok_or_else(|| "Device disconnected during profile apply".to_string())?;
        Ok(ProfileApplyResult {
            device,
            skipped_parts,
        })
    }
}
