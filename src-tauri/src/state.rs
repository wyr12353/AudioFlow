use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};

use tauri::{AppHandle, Manager};

use crate::audio_win;
use crate::drivers::{DacDriver, DriverRegistry};
use crate::model::{
    AppSettings, DriverCapabilities, GainMode, HardwareControlsPatch, HardwareState, SceneProfile,
    UnifiedDevice,
};
use crate::storage;

pub fn lock_unpoison<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn apply_window_theme_bg(app: &AppHandle, theme: &str) {
    if let Some(win) = app.get_webview_window("main") {
        let is_dark = match theme {
            "light" => false,
            "dark" => true,
            _ => storage::is_windows_dark_theme(),
        };
        let bg = if is_dark {
            tauri::window::Color(24, 26, 31, 255)
        } else {
            tauri::window::Color(238, 241, 245, 255)
        };
        let _ = win.set_background_color(Some(bg));
    }
}

pub struct ResolvedDriver {
    pub driver: Arc<dyn DacDriver>,
    pub hid_path: String,
    pub caps: DriverCapabilities,
    pub peq_slot: u8,
}

pub struct AppState {
    pub registry: DriverRegistry,
    pub devices: Mutex<Vec<UnifiedDevice>>,
    pub selected_endpoint: Mutex<Option<String>>,
    pub settings: Mutex<AppSettings>,
    pub profiles: Mutex<Vec<SceneProfile>>,
    pub start_minimized: bool,
    pub shown_once: AtomicBool,
}

impl AppState {
    pub fn new(cli_minimized: bool) -> Self {
        let settings = storage::load_settings();
        let profiles = storage::load_profiles();
        let start_minimized = cli_minimized || settings.start_to_tray;
        Self {
            registry: DriverRegistry::new(),
            devices: Mutex::new(Vec::new()),
            selected_endpoint: Mutex::new(None),
            settings: Mutex::new(settings),
            profiles: Mutex::new(profiles),
            start_minimized,
            shown_once: AtomicBool::new(false),
        }
    }

    /// Re-enumerates Windows audio endpoints and pairs them with HID DAC interfaces.
    /// When `reprobe_hid` is `false`, already-connected devices reuse their cached hardware state
    /// so background Windows audio notifications never clobber an active RAM PEQ preview.
    pub fn refresh_devices_internal(&self, reprobe_hid: bool) -> Result<Vec<UnifiedDevice>, String> {
        let endpoints = audio_win::enumerate_render_endpoints()?;
        let hids = crate::drivers::enumerate_hid_devices();

        let prev_hw_by_path: HashMap<String, HardwareState> = if reprobe_hid {
            HashMap::new()
        } else {
            lock_unpoison(&self.devices)
                .iter()
                .filter_map(|d| {
                    Some((
                        d.hid_path.as_ref()?.to_ascii_lowercase(),
                        d.hardware.clone()?,
                    ))
                })
                .collect()
        };

        let matched_hids: Vec<_> = hids
            .into_iter()
            .filter_map(|h| {
                let (drv, caps) = self.registry.match_device(&h)?;
                Some((h, drv, caps))
            })
            .collect();

        let mut used_hid_paths = HashSet::new();
        let mut unified = Vec::with_capacity(endpoints.len());

        for ep in endpoints {
            // 1. Prefer exact Windows PnP ContainerId match (1:1 physical USB device)
            let matched_idx = ep
                .container_id
                .as_deref()
                .and_then(|cid| {
                    matched_hids.iter().position(|(h, _, _)| {
                        !used_hid_paths.contains(&h.path)
                            && h.container_id.as_deref() == Some(cid)
                    })
                })
                // 2. Fallback: product name match if container ID is unavailable
                .or_else(|| {
                    let ep_lower = ep.name.to_ascii_lowercase();
                    matched_hids.iter().position(|(h, _, _)| {
                        !used_hid_paths.contains(&h.path)
                            && h.product
                                .as_deref()
                                .map(|p| !p.is_empty() && ep_lower.contains(&p.to_ascii_lowercase()))
                                .unwrap_or(false)
                    })
                });

            let (vid, pid, manufacturer, product, serial, hid_path, capabilities, hardware) =
                if let Some(idx) = matched_idx {
                    let (h, drv, caps) = &matched_hids[idx];
                    used_hid_paths.insert(h.path.clone());
                    let hw_state = prev_hw_by_path
                        .get(&h.path.to_ascii_lowercase())
                        .cloned()
                        .or_else(|| {
                            let lock = self.registry.device_lock(&h.path);
                            let _guard = lock_unpoison(&lock);
                            drv.read_state(&h.path, caps).ok()
                        });
                    (
                        Some(h.vid),
                        Some(h.pid),
                        h.manufacturer.clone(),
                        h.product.clone(),
                        h.serial.clone(),
                        Some(h.path.clone()),
                        Some(caps.clone()),
                        hw_state,
                    )
                } else {
                    (None, None, None, None, None, None, None, None)
                };

            let device_key = match (&vid, &pid, &serial) {
                (Some(v), Some(p), Some(s)) if !s.is_empty() => format!("{v:04x}:{p:04x}:{s}"),
                (Some(v), Some(p), _) => format!("{v:04x}:{p:04x}"),
                _ => ep.id.clone(),
            };

            unified.push(UnifiedDevice {
                device_key,
                endpoint_id: ep.id,
                name: ep.name,
                is_default: ep.is_default,
                volume: ep.volume,
                muted: ep.muted,
                current_format: ep.current_format,
                supported_formats: ep.supported_formats,
                vid,
                pid,
                manufacturer,
                product,
                serial,
                hid_path,
                capabilities,
                hardware,
            });
        }

        // Sort: hardware-capable devices first, then default device, then alphabetical
        unified.sort_by(|a, b| {
            b.capabilities
                .is_some()
                .cmp(&a.capabilities.is_some())
                .then_with(|| b.is_default.cmp(&a.is_default))
                .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
        });

        *lock_unpoison(&self.devices) = unified.clone();

        // Keep selected endpoint valid
        {
            let mut sel = lock_unpoison(&self.selected_endpoint);
            let still_exists = sel
                .as_deref()
                .map(|id| unified.iter().any(|d| d.endpoint_id == id))
                .unwrap_or(false);
            if !still_exists {
                *sel = unified.first().map(|d| d.endpoint_id.clone());
            }
        }

        Ok(unified)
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
        let peq_slot = dev.hardware.as_ref().map(|h| h.peq_slot).unwrap_or(1);
        Ok(ResolvedDriver {
            driver,
            hid_path,
            caps,
            peq_slot,
        })
    }

    pub fn mutate_device<F>(&self, endpoint_id: &str, f: F)
    where
        F: FnOnce(&mut UnifiedDevice),
    {
        if let Some(d) = lock_unpoison(&self.devices)
            .iter_mut()
            .find(|d| d.endpoint_id == endpoint_id)
        {
            f(d);
        }
    }

    /// Writes only registers that actually differ from the cached hardware state,
    /// keeping the cache consistent even if a later register fails mid-batch.
    fn apply_patch_locked(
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
            None => resolved.driver.read_state(&resolved.hid_path, &resolved.caps)?,
        };

        let mut write_res: Result<(), String> = Ok(());

        if let Some(gm) = patch.gain_mode {
            if next.gain_mode != Some(gm) {
                match resolved.driver.set_gain_mode(&resolved.hid_path, gm == GainMode::High) {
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

        // Always persist whichever registers succeeded into the device cache
        self.mutate_device(endpoint_id, |d| d.hardware = Some(next.clone()));
        write_res.map(|()| next)
    }

    pub fn apply_hardware_patch(
        &self,
        endpoint_id: &str,
        patch: &HardwareControlsPatch,
    ) -> Result<HardwareState, String> {
        let resolved = self.resolve_driver(endpoint_id)?;
        let lock = self.registry.device_lock(&resolved.hid_path);
        let _g = lock_unpoison(&lock);
        self.apply_patch_locked(endpoint_id, &resolved, patch)
    }

    pub fn set_gain_mode_internal(&self, endpoint_id: &str, high_gain: bool) -> Result<(), String> {
        let patch = HardwareControlsPatch {
            gain_mode: Some(if high_gain { GainMode::High } else { GainMode::Low }),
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

    pub fn apply_profile_internal(
        &self,
        profile_id: &str,
        target_device_key: Option<&str>,
    ) -> Result<UnifiedDevice, String> {
        let profile = lock_unpoison(&self.profiles)
            .iter()
            .find(|p| p.id == profile_id)
            .cloned()
            .ok_or_else(|| "Profile not found".to_string())?;

        let target_endpoint_id = {
            let devs = lock_unpoison(&self.devices);
            let key_hint = target_device_key.or(profile.device_key.as_deref());
            key_hint
                .and_then(|k| devs.iter().find(|d| d.device_key == k))
                .or_else(|| {
                    let sel = lock_unpoison(&self.selected_endpoint);
                    sel.as_deref()
                        .and_then(|id| devs.iter().find(|d| d.endpoint_id == id))
                })
                .or_else(|| devs.first())
                .map(|d| d.endpoint_id.clone())
                .ok_or_else(|| "No connected audio device".to_string())?
        };

        // 1. Apply Windows sample rate / bit depth if included in profile
        if let Some(fmt) = profile.audio_format {
            audio_win::set_device_format(&target_endpoint_id, fmt)?;
        }

        // 2. Apply hardware controls + PEQ if included and device has a driver
        if let Some(hw) = profile.hardware {
            if let Ok(resolved) = self.resolve_driver(&target_endpoint_id) {
                let lock = self.registry.device_lock(&resolved.hid_path);
                let _g = lock_unpoison(&lock);
                let patch = HardwareControlsPatch::from(&hw);
                self.apply_patch_locked(&target_endpoint_id, &resolved, &patch)?;
                resolved.driver.apply_peq_ram(
                    &resolved.hid_path,
                    resolved.peq_slot,
                    hw.global_gain_db,
                    &hw.bands,
                )?;
                resolved.driver.commit_peq_flash(
                    &resolved.hid_path,
                    resolved.peq_slot,
                    hw.peq_enabled,
                )?;
            }
        }

        let devices = self.refresh_devices_internal(true)?;
        devices
            .into_iter()
            .find(|d| d.endpoint_id == target_endpoint_id)
            .ok_or_else(|| "Device disconnected during profile apply".to_string())
    }
}
