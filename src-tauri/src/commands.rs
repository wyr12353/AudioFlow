use std::sync::atomic::Ordering;

use tauri::{AppHandle, Manager, State};

use crate::audio_win;
use crate::model::{
    AppDiagnostics, AppSettings, AudioFormat, AutoEqImportResult, ConfigBackup, DriverBrandInfo,
    HardwareControlsPatch, HardwareState, PeqBand, SceneProfile, UnifiedDevice,
};
use crate::state::{apply_window_theme_bg, lock_unpoison, AppState};
use crate::storage;
use crate::tray;

#[tauri::command]
pub fn list_devices(state: State<'_, AppState>) -> Vec<UnifiedDevice> {
    lock_unpoison(&state.devices).clone()
}

#[tauri::command]
pub fn refresh_devices(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<UnifiedDevice>, String> {
    let devs = state.refresh_devices_internal(true)?;
    tray::rebuild_tray_menu(&app);
    Ok(devs)
}

#[tauri::command]
pub fn select_device(app: AppHandle, state: State<'_, AppState>, endpoint_id: String) {
    *lock_unpoison(&state.selected_endpoint) = Some(endpoint_id);
    tray::rebuild_tray_menu(&app);
}

#[tauri::command]
pub fn set_audio_format(
    app: AppHandle,
    state: State<'_, AppState>,
    endpoint_id: String,
    format: AudioFormat,
) -> Result<AudioFormat, String> {
    audio_win::set_device_format(&endpoint_id, format)?;
    state.mutate_device(&endpoint_id, |d| d.current_format = Some(format));
    tray::rebuild_tray_menu(&app);
    Ok(format)
}

#[tauri::command]
pub fn set_default_device(
    app: AppHandle,
    state: State<'_, AppState>,
    endpoint_id: String,
) -> Result<(), String> {
    audio_win::set_default_endpoint(&endpoint_id)?;
    for d in lock_unpoison(&state.devices).iter_mut() {
        d.is_default = d.endpoint_id == endpoint_id;
    }
    tray::rebuild_tray_menu(&app);
    Ok(())
}

#[tauri::command]
pub fn set_volume(
    state: State<'_, AppState>,
    endpoint_id: String,
    volume: f32,
) -> Result<f32, String> {
    let mut target = volume.clamp(0.0, 1.0);
    let is_hw_dac = lock_unpoison(&state.devices)
        .iter()
        .find(|d| d.endpoint_id == endpoint_id)
        .map(|d| d.capabilities.is_some())
        .unwrap_or(false);
    if is_hw_dac {
        let cfg = lock_unpoison(&state.settings);
        if cfg.safe_volume_limit_enabled {
            let cap = (cfg.safe_volume_limit_percent.clamp(20, 100) as f32) / 100.0;
            if target > cap {
                target = cap;
            }
        }
    }
    audio_win::set_endpoint_volume(&endpoint_id, target)?;
    state.mutate_device(&endpoint_id, |d| d.volume = target);
    Ok(target)
}

#[tauri::command]
pub fn set_mute(
    state: State<'_, AppState>,
    endpoint_id: String,
    muted: bool,
) -> Result<(), String> {
    audio_win::set_endpoint_mute(&endpoint_id, muted)?;
    state.mutate_device(&endpoint_id, |d| d.muted = muted);
    Ok(())
}

#[tauri::command]
pub fn apply_hardware_controls(
    app: AppHandle,
    state: State<'_, AppState>,
    endpoint_id: String,
    patch: HardwareControlsPatch,
) -> Result<HardwareState, String> {
    let updated = state.apply_hardware_patch(&endpoint_id, &patch)?;
    tray::rebuild_tray_menu(&app);
    Ok(updated)
}

#[tauri::command]
pub fn apply_peq_ram(
    state: State<'_, AppState>,
    endpoint_id: String,
    global_gain_db: f32,
    bands: Vec<PeqBand>,
) -> Result<(), String> {
    let resolved = state.resolve_driver(&endpoint_id)?;
    let lock = state.registry.device_lock(&resolved.hid_path);
    let _g = lock_unpoison(&lock);
    resolved
        .driver
        .apply_peq_ram(&resolved.hid_path, resolved.peq_slot, global_gain_db, &bands)
}

#[tauri::command]
pub fn commit_peq_flash(
    state: State<'_, AppState>,
    endpoint_id: String,
    enabled: bool,
    global_gain_db: f32,
    bands: Vec<PeqBand>,
) -> Result<(), String> {
    let resolved = state.resolve_driver(&endpoint_id)?;
    let lock = state.registry.device_lock(&resolved.hid_path);
    let _g = lock_unpoison(&lock);
    resolved
        .driver
        .apply_peq_ram(&resolved.hid_path, resolved.peq_slot, global_gain_db, &bands)?;
    resolved
        .driver
        .commit_peq_flash(&resolved.hid_path, resolved.peq_slot, enabled)?;
    state.mutate_device(&endpoint_id, |d| {
        if let Some(hw) = d.hardware.as_mut() {
            hw.peq_enabled = enabled;
            hw.global_gain_db = global_gain_db;
            hw.bands = bands;
        }
    });
    Ok(())
}

#[tauri::command]
pub fn set_peq_enabled(
    state: State<'_, AppState>,
    endpoint_id: String,
    enabled: bool,
) -> Result<(), String> {
    let resolved = state.resolve_driver(&endpoint_id)?;
    let lock = state.registry.device_lock(&resolved.hid_path);
    let _g = lock_unpoison(&lock);
    resolved
        .driver
        .set_peq_enabled(&resolved.hid_path, resolved.peq_slot, enabled)?;
    state.mutate_device(&endpoint_id, |d| {
        if let Some(hw) = d.hardware.as_mut() {
            hw.peq_enabled = enabled;
        }
    });
    Ok(())
}

#[tauri::command]
pub fn list_profiles(state: State<'_, AppState>) -> Vec<SceneProfile> {
    lock_unpoison(&state.profiles).clone()
}

#[tauri::command]
pub fn save_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    profile: SceneProfile,
) -> Result<Vec<SceneProfile>, String> {
    let updated = {
        let mut profiles = lock_unpoison(&state.profiles);
        if profile.auto_apply_on_connect {
            if let Some(ref dk) = profile.device_key {
                for p in profiles.iter_mut() {
                    if p.id != profile.id && p.device_key.as_deref() == Some(dk.as_str()) {
                        p.auto_apply_on_connect = false;
                    }
                }
            }
        }
        if let Some(existing) = profiles.iter_mut().find(|p| p.id == profile.id) {
            *existing = profile;
        } else {
            profiles.push(profile);
        }
        storage::save_profiles(&profiles)?;
        profiles.clone()
    };
    tray::rebuild_tray_menu(&app);
    Ok(updated)
}

#[tauri::command]
pub fn delete_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: String,
) -> Result<Vec<SceneProfile>, String> {
    let updated = {
        let mut profiles = lock_unpoison(&state.profiles);
        profiles.retain(|p| p.id != profile_id);
        storage::save_profiles(&profiles)?;
        profiles.clone()
    };
    tray::rebuild_tray_menu(&app);
    Ok(updated)
}

#[tauri::command]
pub fn apply_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: String,
    device_key: Option<String>,
) -> Result<UnifiedDevice, String> {
    let dev = state.apply_profile_internal(&profile_id, device_key.as_deref())?;
    tray::rebuild_tray_menu(&app);
    Ok(dev)
}

#[tauri::command]
pub fn parse_autoeq_text(
    text: String,
    max_bands: usize,
    gain_min: f32,
    gain_max: f32,
) -> Result<AutoEqImportResult, String> {
    storage::parse_autoeq_txt(&text, max_bands, gain_min, gain_max)
}

#[tauri::command]
pub fn export_autoeq_text(preamp_db: f32, bands: Vec<PeqBand>) -> String {
    storage::export_autoeq_txt(preamp_db, &bands)
}

#[tauri::command]
pub fn import_autoeq_file(
    file_path: String,
    max_bands: usize,
    gain_min: f32,
    gain_max: f32,
) -> Result<AutoEqImportResult, String> {
    let text =
        std::fs::read_to_string(&file_path).map_err(|e| format!("Failed to read file: {e}"))?;
    storage::parse_autoeq_txt(&text, max_bands, gain_min, gain_max)
}

#[tauri::command]
pub fn export_autoeq_file(
    file_path: String,
    preamp_db: f32,
    bands: Vec<PeqBand>,
) -> Result<(), String> {
    let content = storage::export_autoeq_txt(preamp_db, &bands);
    std::fs::write(&file_path, content).map_err(|e| format!("Failed to save file: {e}"))
}

#[tauri::command]
pub fn ready_to_show(app: AppHandle, state: State<'_, AppState>) {
    if state.start_minimized || state.shown_once.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.set_focus();
    }
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> AppSettings {
    lock_unpoison(&state.settings).clone()
}

#[tauri::command]
pub fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    mut settings: AppSettings,
) -> Result<AppSettings, String> {
    settings.safe_volume_limit_percent = settings.safe_volume_limit_percent.clamp(20, 100);
    // Hold settings mutex across disk write so rapid concurrent toggles never collide on settings.tmp
    let saved = {
        let mut guard = lock_unpoison(&state.settings);
        // Preserve backend-managed window geometry unless user disabled remember_window_bounds
        settings.window_bounds = if settings.remember_window_bounds {
            guard.window_bounds
        } else {
            None
        };
        storage::save_settings(&settings)?;
        *guard = settings.clone();
        settings
    };
    apply_window_theme_bg(&app, &saved.theme);
    tray::rebuild_tray_menu(&app);
    Ok(saved)
}

#[tauri::command]
pub fn reset_settings(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AppSettings, String> {
    let saved = {
        let mut guard = lock_unpoison(&state.settings);
        let defaults = AppSettings {
            window_bounds: guard.window_bounds,
            ..AppSettings::default()
        };
        storage::save_settings(&defaults)?;
        *guard = defaults.clone();
        defaults
    };
    apply_window_theme_bg(&app, &saved.theme);
    tray::rebuild_tray_menu(&app);
    Ok(saved)
}

#[tauri::command]
pub fn export_backup_file(
    state: State<'_, AppState>,
    file_path: String,
) -> Result<(), String> {
    let settings = lock_unpoison(&state.settings).clone();
    let profiles = lock_unpoison(&state.profiles).clone();
    let json = storage::export_backup_json(&settings, &profiles)?;
    std::fs::write(&file_path, json).map_err(|e| format!("Failed to save backup: {e}"))
}

#[tauri::command]
pub fn import_backup_file(
    app: AppHandle,
    state: State<'_, AppState>,
    file_path: String,
) -> Result<ConfigBackup, String> {
    let text =
        std::fs::read_to_string(&file_path).map_err(|e| format!("Failed to read backup: {e}"))?;
    let mut backup = storage::parse_backup_json(&text)?;
    {
        let mut guard = lock_unpoison(&state.settings);
        backup.settings.window_bounds = guard.window_bounds;
        storage::save_settings(&backup.settings)?;
        *guard = backup.settings.clone();
    }
    {
        let mut profiles = lock_unpoison(&state.profiles);
        storage::save_profiles(&backup.profiles)?;
        *profiles = backup.profiles.clone();
    }
    apply_window_theme_bg(&app, &backup.settings.theme);
    tray::rebuild_tray_menu(&app);
    Ok(backup)
}

#[tauri::command]
pub fn open_data_dir() -> Result<(), String> {
    storage::open_data_dir_in_explorer()
}

#[tauri::command]
pub fn get_diagnostics(app: AppHandle, state: State<'_, AppState>) -> AppDiagnostics {
    let devices = lock_unpoison(&state.devices).clone();
    let supported_drivers = vec![
        DriverBrandInfo {
            id: "walkplay".into(),
            name: "WalkPlay (19 VIDs / 10 Schemes)".into(),
            brands_zh: "EPZ (TP35 Pro 等)、天使吉米 (Space Pro / Stargate II)、CrinEar (Protocol Max)、NiceHCK (Octave)、水月雨 (DAWN PRO 2)、Truthear (KEYX)、ddHiFi、JCally、Hi-Max / TTGK".into(),
            brands_en: "EPZ (TP35 Pro), Tanchjim (Space Pro / Stargate II), CrinEar (Protocol Max), NiceHCK (Octave), Moondrop (DAWN PRO 2), Truthear (KEYX), ddHiFi, JCally, Hi-Max / TTGK".into(),
            protocol: "USB HID 0x4B · 5–10B PEQ + HW + LED".into(),
        },
        DriverBrandInfo {
            id: "fiio".into(),
            name: "FiiO / JadeAudio / Snowsky".into(),
            brands_zh: "飞傲 KA15 / KA17 / QX13 / QX11 / BTR13 / BTR17 / K13 R2R / K15 / K17 / K19、翡声 JA11 / JIEZI、雪漫天 Melody / Tiny".into(),
            brands_en: "FiiO KA15 / KA17 / QX13 / QX11 / BTR13 / BTR17 / K13 R2R / K15 / K17 / K19, JadeAudio JA11 / JIEZI, Snowsky Melody / Tiny".into(),
            protocol: "USB HID · 5–31B PEQ + Gain".into(),
        },
        DriverBrandInfo {
            id: "moondrop".into(),
            name: "Moondrop (HID 0x4B & Conexant)".into(),
            brands_zh: "水月雨 FreeDSP Pro / Mini / DAWN PRO2 / MOONRIVER 3 / Rays / Marigold / Echo A / FreeDSP / ECHO-B".into(),
            brands_en: "Moondrop FreeDSP Pro / Mini / DAWN PRO2 / MOONRIVER 3 / Rays / Marigold / Echo A / FreeDSP / ECHO-B".into(),
            protocol: "USB HID 0x4B & 0x01 · 8–9B PEQ + HW + LED".into(),
        },
        DriverBrandInfo {
            id: "ktmicro".into(),
            name: "KT Micro (KT02H20)".into(),
            brands_zh: "水月雨 Chu II DSP / CDSP、天使吉米 ONE / Bunny / Fission DSP、Kiwi Ears Allegro / Chorus / S-Link、JCally JM12".into(),
            brands_en: "Moondrop Chu II DSP / CDSP, Tanchjim ONE / Bunny / Fission DSP, Kiwi Ears Allegro / Chorus / S-Link, JCally JM12".into(),
            protocol: "USB HID 0x4B (VID 31B2) · 5B PEQ".into(),
        },
        DriverBrandInfo {
            id: "topping".into(),
            name: "Topping".into(),
            brands_zh: "拓品 DX1 II (11段 + 高低增益/平衡)、DX5 II (11段)、E50 II (10段)".into(),
            brands_en: "Topping DX1 II (11B + Gain/Balance), DX5 II (11B), E50 II (10B)".into(),
            protocol: "USB HID 0x00 (VID 152A) · 10–11B PEQ".into(),
        },
        DriverBrandInfo {
            id: "fosi".into(),
            name: "Fosi Audio".into(),
            brands_zh: "弗西音频 DS3 等 HID 协议解码耳放".into(),
            brands_en: "Fosi Audio DS3 and compatible HID DACs".into(),
            protocol: "USB HID Feature 0x01 (VID 152A) · 8B PEQ".into(),
        },
    ];

    AppDiagnostics {
        app_version: app.package_info().version.to_string(),
        data_dir: storage::app_data_dir().display().to_string(),
        single_instance_active: cfg!(windows),
        supported_drivers,
        devices,
    }
}
