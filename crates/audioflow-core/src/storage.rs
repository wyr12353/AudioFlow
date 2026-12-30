use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

use crate::model::{
    default_band_freq, default_peq_band, AppSettings, AutoEqImportResult, BackupThemeImage,
    ConfigBackup, FilterType, HeadphonePreset, PeqBand, SceneProfile,
};
use crate::process_watcher::sanitize_trigger_processes;

/// Upper bound for an imported backup JSON text before parsing. Keeps a
/// malformed or hostile file from being fully buffered/deserialized in memory.
pub const MAX_BACKUP_JSON_BYTES: usize = 64 * 1024 * 1024;
const MAX_BACKUP_PROFILES: usize = 2_000;
const MAX_BACKUP_HEADPHONES: usize = 2_000;
const MAX_BACKUP_THEME_IMAGES: usize = 24;
const MAX_BACKUP_IMAGE_BASE64_BYTES: usize = 16 * 1024 * 1024;
const MAX_BACKUP_TOTAL_IMAGE_BASE64_BYTES: usize = 48 * 1024 * 1024;
const MAX_SETTINGS_MAP_ENTRIES: usize = 512;
const MAX_SETTINGS_VEC_ENTRIES: usize = 1024;
const MAX_SETTINGS_KEY_CHARS: usize = 256;
const MAX_SETTINGS_VALUE_CHARS: usize = 96;

fn trim_opt_bounded(value: &mut Option<String>, max_chars: usize) {
    *value = value
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(max_chars).collect());
}

fn sanitize_bounded_map(
    map: &mut std::collections::HashMap<String, String>,
    key_max: usize,
    val_max: usize,
    allow_empty_val: bool,
) {
    let mut entries: Vec<(String, String)> = std::mem::take(map)
        .into_iter()
        .filter_map(|(k, v)| {
            let k: String = k.trim().chars().take(key_max).collect();
            let v: String = v.trim().chars().take(val_max).collect();
            (!k.is_empty() && (allow_empty_val || !v.is_empty())).then_some((k, v))
        })
        .collect();
    if entries.len() > MAX_SETTINGS_MAP_ENTRIES {
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        entries.truncate(MAX_SETTINGS_MAP_ENTRIES);
    }
    *map = entries.into_iter().collect();
}

fn validate_backup_theme_images(images: &[BackupThemeImage]) -> Result<(), String> {
    if images.len() > MAX_BACKUP_THEME_IMAGES {
        return Err("Backup contains too many theme images".to_string());
    }
    let mut total_image_base64 = 0usize;
    for image in images {
        if image.data_base64.len() > MAX_BACKUP_IMAGE_BASE64_BYTES {
            return Err(format!(
                "Backup image '{}' is too large before decoding",
                image.name
            ));
        }
        total_image_base64 = total_image_base64.saturating_add(image.data_base64.len());
        if total_image_base64 > MAX_BACKUP_TOTAL_IMAGE_BASE64_BYTES {
            return Err("Backup theme images exceed the total size limit".to_string());
        }
    }
    Ok(())
}

/// Stable FNV-1a hash used for cache file names and non-VID/PID device keys.
pub(crate) fn fnv1a_hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in input.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// Marker file placed next to `audioflow.exe` in portable ZIP distributions.
/// When present, all AudioFlow configuration, presets, logs, and caches live under `<exe_dir>/data`.
pub const PORTABLE_MARKER_FILE: &str = "portable.flag";

fn portable_dir_for_exe_dir(exe_dir: Option<&Path>) -> Option<PathBuf> {
    let dir = exe_dir?;
    dir.join(PORTABLE_MARKER_FILE)
        .exists()
        .then(|| dir.join("data"))
}

fn resolve_app_data_dir(exe_dir: Option<&Path>, appdata: Option<&str>) -> PathBuf {
    if let Some(portable_data) = portable_dir_for_exe_dir(exe_dir) {
        return portable_data;
    }
    if let Some(appdata) = appdata.filter(|s| !s.trim().is_empty()) {
        PathBuf::from(appdata).join("AudioFlow")
    } else {
        PathBuf::from(".audioflow")
    }
}

/// Returns `true` when running from a portable ZIP directory containing `portable.flag`.
pub fn is_portable_mode() -> bool {
    static PORTABLE: OnceLock<bool> = OnceLock::new();
    *PORTABLE.get_or_init(|| {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        portable_dir_for_exe_dir(exe_dir.as_deref()).is_some()
    })
}

pub fn app_data_dir() -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let appdata = std::env::var("APPDATA").ok();
        let dir = resolve_app_data_dir(exe_dir.as_deref(), appdata.as_deref());
        let _ = fs::create_dir_all(&dir);
        dir
    })
    .clone()
}

pub(crate) fn write_staged_file(path: &Path, content: &[u8]) -> Result<PathBuf, String> {
    write_staged_file_with_sync(path, content, true)
}

fn write_staged_file_with_sync(path: &Path, content: &[u8], sync: bool) -> Result<PathBuf, String> {
    use std::io::Write;

    static NEXT_STAGE_ID: AtomicU64 = AtomicU64::new(1);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create_dir_all failed: {e}"))?;
    }
    let mut stage_os = path.as_os_str().to_os_string();
    stage_os.push(format!(
        ".{}.{}.stage",
        std::process::id(),
        NEXT_STAGE_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let stage = PathBuf::from(stage_os);
    let write_res = (|| -> Result<(), String> {
        let mut f = fs::File::create(&stage).map_err(|e| format!("create temp failed: {e}"))?;
        f.write_all(content)
            .map_err(|e| format!("write temp failed: {e}"))?;
        if sync {
            f.sync_all().map_err(|e| format!("sync temp failed: {e}"))?;
        }
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&stage);
        return Err(err);
    }
    Ok(stage)
}

pub(crate) fn snapshot_file_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Failed to snapshot {}: {e}", path.display())),
    }
}

pub(crate) fn restore_file_snapshot(path: &Path, prev: Option<&[u8]>) {
    match prev {
        Some(bytes) => {
            let _ = write_bytes_atomic(path, bytes);
        }
        None => {
            let _ = fs::remove_file(path);
        }
    }
}

fn write_bytes_atomic_inner(path: &Path, content: &[u8], sync: bool) -> Result<(), String> {
    let stage = write_staged_file_with_sync(path, content, sync)?;
    if let Err(e) = fs::rename(&stage, path) {
        let _ = fs::remove_file(&stage);
        return Err(format!("rename failed: {e}"));
    }
    Ok(())
}

pub fn write_bytes_atomic(path: &Path, content: &[u8]) -> Result<(), String> {
    write_bytes_atomic_inner(path, content, true)
}

pub(crate) fn write_bytes_atomic_volatile(path: &Path, content: &[u8]) -> Result<(), String> {
    write_bytes_atomic_inner(path, content, false)
}

pub(crate) fn write_atomic(path: &Path, content: &str) -> Result<(), String> {
    write_bytes_atomic(path, content.as_bytes())
}

pub fn read_text_file_bounded(path: &str, max_bytes: u64) -> Result<String, String> {
    let file = fs::File::open(path).map_err(|e| format!("Failed to open file: {e}"))?;
    let mut raw = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut raw)
        .map_err(|e| format!("Failed to read file: {e}"))?;
    if raw.len() as u64 > max_bytes {
        return Err(format!(
            "File is too large (>{} bytes, limit {} MB)",
            max_bytes,
            max_bytes / (1024 * 1024)
        ));
    }
    String::from_utf8(raw).map_err(|e| format!("Failed to decode UTF-8 text: {e}"))
}

pub fn sanitize_settings(settings: &mut AppSettings) {
    settings.safe_volume_limit_percent = settings.safe_volume_limit_percent.clamp(20, 100);
    if !matches!(
        settings.language.as_str(),
        "zh-CN" | "zh-TW" | "en-US" | "ja-JP" | "ko-KR" | "de-DE" | "fr-FR" | "es-ES"
    ) {
        settings.language = "zh-CN".to_string();
    }
    if !matches!(settings.theme.as_str(), "system" | "light" | "dark") {
        settings.theme = "system".to_string();
    }
    if settings.dashboard_layout != "bento" && settings.dashboard_layout != "immersive" {
        settings.dashboard_layout = "immersive".to_string();
    }
    if !matches!(
        settings.chrome_material.as_str(),
        "none" | "mica" | "tabbed" | "acrylic"
    ) {
        settings.chrome_material = "none".to_string();
    }
    if !matches!(
        settings.accent_color.as_str(),
        "blue" | "emerald" | "amber" | "rose" | "violet" | "slate"
    ) {
        settings.accent_color = "blue".to_string();
    }
    trim_opt_bounded(&mut settings.active_theme_image_id, 96);
    // Preserve empty-string values in `device_image_ids`: an empty string is the
    // documented sentinel explicitly selecting built-in default artwork over legacy
    // or global theme fallbacks.
    sanitize_bounded_map(
        &mut settings.device_image_ids,
        MAX_SETTINGS_KEY_CHARS,
        96,
        true,
    );
    settings.volume_step_percent = match settings.volume_step_percent {
        1 | 2 | 5 => settings.volume_step_percent,
        v if v <= 1 => 1,
        v if v <= 3 => 2,
        _ => 5,
    };
    settings.hud_duration_ms = settings.hud_duration_ms.clamp(800, 5000);
    let trimmed_target: String = settings
        .peq_default_target_preset
        .trim()
        .chars()
        .take(64)
        .collect();
    if trimmed_target.is_empty() {
        settings.peq_default_target_preset = "none".to_string();
    } else if trimmed_target != settings.peq_default_target_preset {
        settings.peq_default_target_preset = trimmed_target;
    }
    sanitize_bounded_map(
        &mut settings.device_aliases,
        MAX_SETTINGS_KEY_CHARS,
        64,
        false,
    );
    sanitize_bounded_map(
        &mut settings.active_headphone_ids,
        MAX_SETTINGS_KEY_CHARS,
        MAX_SETTINGS_VALUE_CHARS,
        false,
    );
    settings.hidden_device_keys = std::mem::take(&mut settings.hidden_device_keys)
        .into_iter()
        .filter_map(|device_key| {
            let device_key: String = device_key
                .trim()
                .chars()
                .take(MAX_SETTINGS_KEY_CHARS)
                .collect();
            (!device_key.is_empty()).then_some(device_key)
        })
        .collect();
    settings.hidden_device_keys.sort();
    settings.hidden_device_keys.dedup();
    settings.hidden_device_keys.truncate(MAX_SETTINGS_VEC_ENTRIES);
    trim_opt_bounded(
        &mut settings.fallback_output_device_key,
        MAX_SETTINGS_KEY_CHARS,
    );
    trim_opt_bounded(&mut settings.fallback_output_device_name, 128);
    if let Some(bounds) = settings.window_bounds.as_mut() {
        trim_opt_bounded(&mut bounds.display_uuid, 64);
    }
    if settings.update_channel != "stable" && settings.update_channel != "prerelease" {
        settings.update_channel = "stable".to_string();
    }
    if settings.hud_position != "top" && settings.hud_position != "bottom" {
        settings.hud_position = "top".to_string();
    }
    if settings.window_bounds_schema < crate::model::WINDOW_BOUNDS_SCHEMA {
        // Legacy bounds were raw Win32 physical pixels (window rect incl. frame)
        // that GPUI re-scaled as logical pixels, so they cannot be trusted.
        // Drop them once; the next close re-saves correct logical bounds.
        settings.window_bounds = None;
        settings.window_bounds_schema = crate::model::WINDOW_BOUNDS_SCHEMA;
    }
    sanitize_hotkey(&mut settings.hotkeys.cycle_default_output);
    sanitize_hotkey(&mut settings.hotkeys.toggle_peq);
    sanitize_hotkey(&mut settings.hotkeys.cycle_gain_mode);
    sanitize_hotkey(&mut settings.hotkeys.toggle_mute);
    sanitize_hotkey(&mut settings.hotkeys.volume_up);
    sanitize_hotkey(&mut settings.hotkeys.volume_down);
    sanitize_hotkey(&mut settings.hotkeys.toggle_window);
}

fn preserve_corrupt_file(path: &Path, stem: &str) -> Option<PathBuf> {
    let bytes = fs::read(path).ok()?;
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    let backup = path.with_file_name(format!("{stem}.corrupt-{millis}.json"));
    write_bytes_atomic(&backup, &bytes).ok()?;
    Some(backup)
}

pub(crate) fn recover_json_file<T>(path: &Path, stem: &str) -> (Option<T>, Option<String>)
where
    T: serde::de::DeserializeOwned,
{
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return (None, None),
        Err(error) => {
            crate::logger::record(
                "WARN",
                "storage",
                &format!("failed to read {}: {error}", path.display()),
            );
            return (
                None,
                Some(format!(
                    "Could not read {}. Defaults were loaded; the existing file was left untouched.",
                    path.display()
                )),
            );
        }
    };
    match serde_json::from_str::<T>(&raw) {
        Ok(value) => (Some(value), None),
        Err(error) => {
            let backup = preserve_corrupt_file(path, stem);
            let detail = match backup {
                Some(path) => format!("A copy was preserved at {}", path.display()),
                None => "The original file was left in place".to_string(),
            };
            crate::logger::record(
                "WARN",
                "storage",
                &format!("invalid {}: {error}; {detail}", path.display()),
            );
            (
                None,
                Some(format!(
                    "{} could not be read. Defaults were loaded. {detail}.",
                    path.display()
                )),
            )
        }
    }
}

fn sanitize_hotkey(slot: &mut Option<crate::model::HotkeyBinding>) {
    if let Some(hk) = slot.as_mut() {
        hk.modifiers &= 0x0F;
        hk.display = hk.display.trim().chars().take(48).collect();
        if !hk.is_valid() {
            *slot = None;
        }
    }
}

/// Returns settings ready to persist while retaining runtime-owned window geometry.
pub fn merge_runtime_settings(current: &AppSettings, next: &mut AppSettings) {
    sanitize_settings(next);
    next.window_bounds = if next.remember_window_bounds {
        current.window_bounds.clone()
    } else {
        None
    };
}

pub fn sanitize_headphone(hp: &mut HeadphonePreset) {
    hp.id = hp.id.trim().chars().take(96).collect();
    if hp.id.is_empty() {
        static FALLBACK_HP_SEQ: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(1);
        let seq = FALLBACK_HP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        hp.id = format!("hp-{ts}-{seq}");
    }
    hp.name = hp.name.trim().chars().take(96).collect();
    if hp.name.is_empty() {
        hp.name = "Headphone".to_string();
    }
    if !matches!(
        hp.form_factor.as_str(),
        "iem" | "overear" | "earbud" | "speaker" | "other"
    ) {
        hp.form_factor = "iem".to_string();
    }
    hp.preamp_db = if hp.preamp_db.is_finite() {
        hp.preamp_db.clamp(-60.0, 24.0)
    } else {
        0.0
    };
    hp.safe_volume_limit_percent = hp.safe_volume_limit_percent.map(|v| v.clamp(20, 100));
    hp.source_label = hp
        .source_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(128).collect());
    hp.bands.truncate(64);
    hp.bands_right.truncate(64);
    for (idx, band) in hp.bands.iter_mut().enumerate() {
        band.index = idx as u8;
        if !band.freq.is_finite() || !band.gain.is_finite() || !band.q.is_finite() {
            band.enabled = false;
            band.freq = 1_000.0;
            band.gain = 0.0;
            band.q = 0.75;
        }
        band.freq = band.freq.clamp(10.0, 30_000.0);
        band.gain = band.gain.clamp(-24.0, 24.0);
        band.q = band.q.clamp(0.1, 100.0);
    }
    for (idx, band) in hp.bands_right.iter_mut().enumerate() {
        band.index = idx as u8;
        if !band.freq.is_finite() || !band.gain.is_finite() || !band.q.is_finite() {
            band.enabled = false;
            band.freq = 1_000.0;
            band.gain = 0.0;
            band.q = 0.75;
        }
        band.freq = band.freq.clamp(10.0, 30_000.0);
        band.gain = band.gain.clamp(-24.0, 24.0);
        band.q = band.q.clamp(0.1, 100.0);
    }
}

pub fn sanitize_profile(profile: &mut SceneProfile) {
    profile.id = profile.id.trim().chars().take(96).collect();
    if profile.id.is_empty() {
        static FALLBACK_PROFILE_SEQ: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(1);
        let seq = FALLBACK_PROFILE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        profile.id = format!("profile-{ts}-{seq}");
    }
    profile.name = profile.name.trim().chars().take(128).collect();
    if profile.name.is_empty() {
        profile.name = "Profile".to_string();
    }
    profile.device_key = profile
        .device_key
        .as_deref()
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(|key| key.chars().take(256).collect());
    profile.volume = profile
        .volume
        .filter(|volume| volume.is_finite())
        .map(|volume| volume.clamp(0.0, 1.0));
    profile.audio_format = profile.audio_format.filter(|format| {
        (1..=8).contains(&format.channels)
            && matches!(format.bit_depth, 16 | 24 | 32)
            && (8_000..=768_000).contains(&format.sample_rate)
    });
    if let Some(hardware) = profile.hardware.as_mut() {
        let mut clean_extra = std::collections::BTreeMap::new();
        for (key, value) in std::mem::take(&mut hardware.extra_values) {
            let key: String = key.trim().chars().take(64).collect();
            if key.is_empty() || clean_extra.len() >= 64 {
                continue;
            }
            clean_extra.insert(key, value);
        }
        hardware.extra_values = clean_extra;
        if hardware.global_gain_db.is_finite() {
            hardware.global_gain_db = hardware.global_gain_db.clamp(-24.0, 24.0);
        } else {
            hardware.global_gain_db = 0.0;
        }
        hardware.mic_gain_db = hardware
            .mic_gain_db
            .filter(|gain| gain.is_finite())
            .map(|gain| gain.clamp(-24.0, 24.0));
        hardware.bands.truncate(64);
        hardware.bands_right.truncate(64);
        for band in hardware
            .bands
            .iter_mut()
            .chain(hardware.bands_right.iter_mut())
        {
            if !band.freq.is_finite() || !band.gain.is_finite() || !band.q.is_finite() {
                band.enabled = false;
                band.freq = 1_000.0;
                band.gain = 0.0;
                band.q = 0.75;
            }
            band.freq = band.freq.clamp(10.0, 30_000.0);
            band.gain = band.gain.clamp(-24.0, 24.0);
            band.q = band.q.clamp(0.1, 100.0);
        }
    }
    profile.trigger_processes =
        sanitize_trigger_processes(std::mem::take(&mut profile.trigger_processes));
    sanitize_hotkey(&mut profile.hotkey);
}

/// Ensures all scene profiles carry unique non-empty trimmed IDs after loading or import.
pub fn deduplicate_profile_ids(profiles: &mut [SceneProfile]) {
    let mut seen = std::collections::HashSet::with_capacity(profiles.len());
    for profile in profiles.iter_mut() {
        sanitize_profile(profile);
        if seen.insert(profile.id.clone()) {
            continue;
        }
        let base = profile.id.clone();
        let mut suffix = 2u32;
        loop {
            let suffix_str = format!("-{suffix}");
            let max_base = 96usize.saturating_sub(suffix_str.len());
            let prefix: String = base.chars().take(max_base).collect();
            let candidate = format!("{prefix}{suffix_str}");
            if seen.insert(candidate.clone()) {
                profile.id = candidate;
                break;
            }
            suffix += 1;
        }
    }
}

pub struct SettingsLoadOutcome {
    pub settings: AppSettings,
    pub warning: Option<String>,
}

pub fn load_settings_with_recovery() -> SettingsLoadOutcome {
    let path = app_data_dir().join("settings.json");
    let (loaded, warning) = recover_json_file::<AppSettings>(&path, "settings");
    let mut settings = loaded.unwrap_or_default();
    sanitize_settings(&mut settings);
    settings.autostart = is_autostart_enabled();
    SettingsLoadOutcome { settings, warning }
}

pub fn load_settings() -> AppSettings {
    load_settings_with_recovery().settings
}

pub(crate) fn save_settings_in_dir<F>(
    dir: &Path,
    settings: &AppSettings,
    sync_autostart: F,
) -> Result<(), String>
where
    F: FnOnce(bool) -> Result<(), String>,
{
    let path = dir.join("settings.json");
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    let prev_bytes = snapshot_file_bytes(&path)?;
    write_atomic(&path, &json)?;
    if let Err(e) = sync_autostart(settings.autostart) {
        restore_file_snapshot(&path, prev_bytes.as_deref());
        return Err(e);
    }
    Ok(())
}

pub fn save_settings(settings: &AppSettings) -> Result<(), String> {
    let dir = app_data_dir();
    save_settings_in_dir(&dir, settings, |desired| {
        if is_autostart_enabled() != desired {
            set_autostart_enabled(desired)?;
        }
        Ok(())
    })
}

/// Ensures all headphone presets carry unique non-empty IDs after loading or import.
pub fn deduplicate_headphone_ids(headphones: &mut [HeadphonePreset]) {
    let mut seen = std::collections::HashSet::with_capacity(headphones.len());
    for hp in headphones.iter_mut() {
        sanitize_headphone(hp);
        if seen.insert(hp.id.clone()) {
            continue;
        }
        let base = hp.id.clone();
        let mut suffix = 2u32;
        loop {
            let suffix_str = format!("-{suffix}");
            let max_base = 96usize.saturating_sub(suffix_str.len());
            let prefix: String = base.chars().take(max_base).collect();
            let candidate = format!("{prefix}{suffix_str}");
            if seen.insert(candidate.clone()) {
                hp.id = candidate;
                break;
            }
            suffix += 1;
        }
    }
}

/// Atomically restores `settings.json`, `profiles.json`, and optional `headphones.json`
/// with staged files and compensating rollback if any rename or Windows autostart sync fails.
pub(crate) fn restore_backup_in_dir<F>(
    dir: &Path,
    settings: &AppSettings,
    profiles: &[SceneProfile],
    headphones: Option<&[HeadphonePreset]>,
    sync_autostart: F,
) -> Result<(), String>
where
    F: FnOnce(bool) -> Result<(), String>,
{
    let settings_path = dir.join("settings.json");
    let profiles_path = dir.join("profiles.json");
    let headphones_path = dir.join("headphones.json");

    let settings_json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    let profiles_json = serde_json::to_string_pretty(profiles).map_err(|e| e.to_string())?;
    let headphones_json = match headphones {
        Some(list) => Some(serde_json::to_string_pretty(list).map_err(|e| e.to_string())?),
        None => None,
    };

    let prev_settings = snapshot_file_bytes(&settings_path)?;
    let prev_profiles = snapshot_file_bytes(&profiles_path)?;
    let prev_headphones = if headphones_json.is_some() {
        snapshot_file_bytes(&headphones_path)?
    } else {
        None
    };

    // Stage & fsync all files before committing any live file
    let settings_stage = write_staged_file(&settings_path, settings_json.as_bytes())?;
    let profiles_stage = match write_staged_file(&profiles_path, profiles_json.as_bytes()) {
        Ok(p) => p,
        Err(e) => {
            let _ = fs::remove_file(&settings_stage);
            return Err(e);
        }
    };
    let headphones_stage = match headphones_json.as_deref() {
        Some(json) => match write_staged_file(&headphones_path, json.as_bytes()) {
            Ok(p) => Some(p),
            Err(e) => {
                let _ = fs::remove_file(&settings_stage);
                let _ = fs::remove_file(&profiles_stage);
                return Err(e);
            }
        },
        None => None,
    };

    if let Err(e) = fs::rename(&settings_stage, &settings_path) {
        let _ = fs::remove_file(&settings_stage);
        let _ = fs::remove_file(&profiles_stage);
        if let Some(hp_stage) = headphones_stage {
            let _ = fs::remove_file(&hp_stage);
        }
        return Err(format!("Failed committing settings backup: {e}"));
    }

    if let Err(e) = fs::rename(&profiles_stage, &profiles_path) {
        let _ = fs::remove_file(&profiles_stage);
        if let Some(hp_stage) = headphones_stage {
            let _ = fs::remove_file(&hp_stage);
        }
        restore_file_snapshot(&settings_path, prev_settings.as_deref());
        return Err(format!("Failed committing profiles backup: {e}"));
    }

    if let Some(hp_stage) = headphones_stage {
        if let Err(e) = fs::rename(&hp_stage, &headphones_path) {
            let _ = fs::remove_file(&hp_stage);
            restore_file_snapshot(&settings_path, prev_settings.as_deref());
            restore_file_snapshot(&profiles_path, prev_profiles.as_deref());
            return Err(format!("Failed committing headphones backup: {e}"));
        }
    }

    if let Err(e) = sync_autostart(settings.autostart) {
        restore_file_snapshot(&settings_path, prev_settings.as_deref());
        restore_file_snapshot(&profiles_path, prev_profiles.as_deref());
        if headphones_json.is_some() {
            restore_file_snapshot(&headphones_path, prev_headphones.as_deref());
        }
        return Err(e);
    }

    Ok(())
}

pub fn restore_backup_files(
    settings: &AppSettings,
    profiles: &[SceneProfile],
    headphones: Option<&[HeadphonePreset]>,
) -> Result<(), String> {
    let dir = app_data_dir();
    restore_backup_in_dir(&dir, settings, profiles, headphones, |desired| {
        if is_autostart_enabled() != desired {
            set_autostart_enabled(desired)?;
        }
        Ok(())
    })
}

pub fn export_backup_json(
    settings: &AppSettings,
    profiles: &[SceneProfile],
    headphones: &[HeadphonePreset],
) -> Result<String, String> {
    let theme_images = crate::device_images::export_theme_image_files()?
        .into_iter()
        .map(|(item, bytes)| BackupThemeImage {
            id: item.id,
            name: item.name,
            data_base64: base64_encode(&bytes),
        })
        .collect();
    export_backup_json_with_images(settings, profiles, headphones, theme_images)
}

fn export_backup_json_with_images(
    settings: &AppSettings,
    profiles: &[SceneProfile],
    headphones: &[HeadphonePreset],
    theme_images: Vec<BackupThemeImage>,
) -> Result<String, String> {
    let mut clean_settings = settings.clone();
    clean_settings.window_bounds = None;
    let backup = ConfigBackup {
        version: 3,
        settings: clean_settings,
        profiles: profiles.to_vec(),
        headphones: headphones.to_vec(),
        theme_images,
    };
    serde_json::to_string_pretty(&backup).map_err(|e| e.to_string())
}

fn validate_backup_text_size(len: usize) -> Result<(), String> {
    if len > MAX_BACKUP_JSON_BYTES {
        return Err(format!(
            "Backup file is too large ({len} bytes, limit {} MB)",
            MAX_BACKUP_JSON_BYTES / (1024 * 1024)
        ));
    }
    Ok(())
}

pub fn parse_backup_json(text: &str) -> Result<ConfigBackup, String> {
    validate_backup_text_size(text.len())?;
    let mut backup: ConfigBackup =
        serde_json::from_str(text).map_err(|e| format!("Invalid backup file: {e}"))?;
    if backup.version == 0 || backup.version > 3 {
        return Err(format!(
            "Unsupported backup version {} (this build supports versions 1..=3)",
            backup.version
        ));
    }
    if backup.profiles.len() > MAX_BACKUP_PROFILES {
        return Err("Backup contains too many profiles".to_string());
    }
    if backup.headphones.len() > MAX_BACKUP_HEADPHONES {
        return Err("Backup contains too many headphone presets".to_string());
    }
    validate_backup_theme_images(&backup.theme_images)?;
    for image in &mut backup.theme_images {
        image.id = image.id.trim().chars().take(96).collect();
        image.name = image.name.trim().chars().take(128).collect();
    }
    sanitize_settings(&mut backup.settings);
    deduplicate_profile_ids(&mut backup.profiles);
    deduplicate_headphone_ids(&mut backup.headphones);
    Ok(backup)
}

pub fn restore_backup_images(backup: &mut ConfigBackup) -> Result<(), String> {
    validate_backup_theme_images(&backup.theme_images)?;
    for image in &backup.theme_images {
        let bytes = base64_decode(&image.data_base64)
            .map_err(|error| format!("Invalid backup image '{}': {error}", image.name))?;
        let (saved, remapped_from) =
            crate::device_images::restore_theme_image(&image.id, &image.name, &bytes)?;
        if let Some(old_id) = remapped_from {
            if old_id != saved.id {
                for id in backup.settings.device_image_ids.values_mut() {
                    if id == &old_id {
                        *id = saved.id.clone();
                    }
                }
                if backup.settings.active_theme_image_id.as_deref() == Some(old_id.as_str()) {
                    backup.settings.active_theme_image_id = Some(saved.id);
                }
            }
        }
    }
    Ok(())
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        output.push(TABLE[(first >> 2) as usize] as char);
        output.push(TABLE[(((first & 0x03) << 4) | (second >> 4)) as usize] as char);
        output.push(if chunk.len() > 1 {
            TABLE[(((second & 0x0f) << 2) | (third >> 6)) as usize] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            TABLE[(third & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    output
}

fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    fn value(byte: u8) -> Option<u8> {
        match byte {
            b'A'..=b'Z' => Some(byte - b'A'),
            b'a'..=b'z' => Some(byte - b'a' + 26),
            b'0'..=b'9' => Some(byte - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }

    let bytes = input.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return Err("invalid Base64 length".to_string());
    }
    let chunks = bytes.as_chunks::<4>().0;
    let mut output = Vec::with_capacity(bytes.len() / 4 * 3);
    for (chunk_index, chunk) in chunks.iter().enumerate() {
        let last = chunk_index + 1 == chunks.len();
        let a = value(chunk[0]).ok_or_else(|| "invalid Base64 data".to_string())?;
        let b = value(chunk[1]).ok_or_else(|| "invalid Base64 data".to_string())?;
        let c = if chunk[2] == b'=' {
            if !last || chunk[3] != b'=' {
                return Err("invalid Base64 padding".to_string());
            }
            None
        } else {
            Some(value(chunk[2]).ok_or_else(|| "invalid Base64 data".to_string())?)
        };
        let d = if chunk[3] == b'=' {
            if !last {
                return Err("invalid Base64 padding".to_string());
            }
            None
        } else {
            Some(value(chunk[3]).ok_or_else(|| "invalid Base64 data".to_string())?)
        };
        if c.is_none() && d.is_some() {
            return Err("invalid Base64 padding".to_string());
        }
        output.push((a << 2) | (b >> 4));
        if let Some(c) = c {
            output.push((b << 4) | (c >> 2));
            if let Some(d) = d {
                output.push((c << 6) | d);
            }
        }
    }
    Ok(output)
}

pub fn open_data_dir_in_explorer() -> Result<(), String> {
    let dir = app_data_dir();
    #[cfg(windows)]
    {
        std::process::Command::new("explorer.exe")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("Failed to open Explorer: {e}"))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        Err("Open folder is only supported on Windows".to_string())
    }
}

pub struct ProfilesLoadOutcome {
    pub profiles: Vec<SceneProfile>,
    pub warning: Option<String>,
}

pub fn load_profiles_with_recovery() -> ProfilesLoadOutcome {
    let path = app_data_dir().join("profiles.json");
    let (loaded, warning) = recover_json_file::<Vec<SceneProfile>>(&path, "profiles");
    let mut profiles = loaded.unwrap_or_default();
    profiles.truncate(MAX_BACKUP_PROFILES);
    deduplicate_profile_ids(&mut profiles);
    ProfilesLoadOutcome { profiles, warning }
}

pub fn load_custom_targets() -> Vec<crate::model::SavedTargetCurve> {
    let path = app_data_dir().join("custom_targets.json");
    fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<crate::model::SavedTargetCurve>>(&s).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|t| {
            !t.id.trim().is_empty() && !t.name.trim().is_empty() && !t.csv.trim().is_empty()
        })
        .take(32)
        .collect()
}

pub fn save_custom_targets(targets: &[crate::model::SavedTargetCurve]) -> Result<(), String> {
    let json = serde_json::to_string_pretty(targets).map_err(|e| e.to_string())?;
    write_atomic(&app_data_dir().join("custom_targets.json"), &json)
}

/// Persisted last-written hardware control snapshot for `write_only` DAC drivers
/// (e.g. FiiO KA13/KA11/Q11, iBasso Family C, WalkPlay BLE, miniDSP) that cannot
/// query their hardware registers on reconnect or app restart.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct WriteOnlyHwSnapshot {
    #[serde(default)]
    pub gain_mode: Option<crate::model::GainMode>,
    #[serde(default)]
    pub dac_filter: Option<crate::model::DacFilter>,
    #[serde(default)]
    pub dac_work_mode: Option<crate::model::DacWorkMode>,
    #[serde(default)]
    pub dac_balance: Option<i8>,
    #[serde(default)]
    pub mic_gain_db: Option<f32>,
    #[serde(default)]
    pub led_enabled: Option<bool>,
    #[serde(default)]
    pub dre_enabled: Option<bool>,
    #[serde(default)]
    pub depop_enabled: Option<bool>,
    #[serde(default)]
    pub extra_values: std::collections::BTreeMap<String, i32>,
}

pub fn write_only_snapshot_from_hw(hw: &crate::model::HardwareState) -> WriteOnlyHwSnapshot {
    WriteOnlyHwSnapshot {
        gain_mode: hw.gain_mode,
        dac_filter: hw.dac_filter,
        dac_work_mode: hw.dac_work_mode,
        dac_balance: hw.dac_balance,
        mic_gain_db: hw.mic_gain_db,
        led_enabled: hw.led_enabled,
        dre_enabled: hw.dre_enabled,
        depop_enabled: hw.depop_enabled,
        extra_values: hw.extra_values.clone(),
    }
}

/// Overlays a persisted write-only snapshot onto a freshly initialized `HardwareState`,
/// keeping only fields and value ranges that `caps` actually supports.
pub fn apply_write_only_snapshot(
    hw: &mut crate::model::HardwareState,
    caps: &crate::model::DriverCapabilities,
    snap: &WriteOnlyHwSnapshot,
) {
    if caps.has_gain_mode {
        if let Some(gm) = snap.gain_mode {
            if gm != crate::model::GainMode::Medium || caps.has_medium_gain {
                hw.gain_mode = Some(gm);
            }
        }
    }
    if caps.has_dac_filter {
        if let Some(df) = snap.dac_filter {
            if caps.dac_filters.is_empty() || caps.dac_filters.contains(&df) {
                hw.dac_filter = Some(df);
            }
        }
    }
    if caps.has_dac_work_mode {
        if let Some(wm) = snap.dac_work_mode {
            hw.dac_work_mode = Some(wm);
        }
    }
    if caps.has_dac_balance {
        if let Some(bal) = snap.dac_balance {
            let max_b = caps.balance_max.unwrap_or(30).max(1);
            hw.dac_balance = Some(bal.clamp(-max_b, max_b));
        }
    }
    if caps.has_mic_gain {
        if let Some(mg) = snap.mic_gain_db.filter(|v| v.is_finite()) {
            hw.mic_gain_db = Some(mg.clamp(-15.0, 30.0));
        }
    }
    if caps.has_led_switch {
        if let Some(v) = snap.led_enabled {
            hw.led_enabled = Some(v);
        }
    }
    if caps.has_dre_switch {
        if let Some(v) = snap.dre_enabled {
            hw.dre_enabled = Some(v);
        }
    }
    if caps.has_depop_switch {
        if let Some(v) = snap.depop_enabled {
            hw.depop_enabled = Some(v);
        }
    }
    for spec in &caps.extra_controls {
        let Some(&val) = snap.extra_values.get(&spec.key) else {
            continue;
        };
        let sanitized = match &spec.kind {
            crate::model::ExtraControlKind::Toggle => i32::from(val != 0),
            crate::model::ExtraControlKind::Select { options } => {
                if options.iter().any(|o| o.value == val) {
                    val
                } else {
                    continue;
                }
            }
            crate::model::ExtraControlKind::Slider { min, max, .. } => val.clamp(*min, *max),
            crate::model::ExtraControlKind::Action => continue,
        };
        hw.extra_values.insert(spec.key.clone(), sanitized);
    }
}

pub fn load_write_only_hw_cache() -> std::collections::HashMap<String, WriteOnlyHwSnapshot> {
    const MAX_BYTES: u64 = 512 * 1024;
    let path = app_data_dir().join("write_only_hw_cache.json");
    let Some(text) = read_text_file_bounded(&path.to_string_lossy(), MAX_BYTES).ok() else {
        return std::collections::HashMap::new();
    };
    serde_json::from_str::<std::collections::HashMap<String, WriteOnlyHwSnapshot>>(&text)
        .unwrap_or_default()
        .into_iter()
        .filter(|(k, _)| !k.trim().is_empty())
        .take(128)
        .collect()
}

pub fn save_write_only_hw_cache(
    cache: &std::collections::HashMap<String, WriteOnlyHwSnapshot>,
) -> Result<(), String> {
    let json = serde_json::to_string_pretty(cache).map_err(|e| e.to_string())?;
    write_bytes_atomic_volatile(
        &app_data_dir().join("write_only_hw_cache.json"),
        json.as_bytes(),
    )
}

pub struct HeadphonesLoadOutcome {
    pub headphones: Vec<HeadphonePreset>,
    pub warning: Option<String>,
}

pub fn load_headphones_with_recovery() -> HeadphonesLoadOutcome {
    let path = app_data_dir().join("headphones.json");
    let (loaded, warning) = recover_json_file::<Vec<HeadphonePreset>>(&path, "headphones");
    let mut headphones = loaded.unwrap_or_default();
    deduplicate_headphone_ids(&mut headphones);
    HeadphonesLoadOutcome {
        headphones,
        warning,
    }
}

pub fn save_headphones(headphones: &[HeadphonePreset]) -> Result<(), String> {
    let path = app_data_dir().join("headphones.json");
    let mut clean = headphones.to_vec();
    for hp in &mut clean {
        sanitize_headphone(hp);
    }
    let json = serde_json::to_string_pretty(&clean).map_err(|e| e.to_string())?;
    write_atomic(&path, &json)
}

pub fn save_profiles(profiles: &[SceneProfile]) -> Result<(), String> {
    let path = app_data_dir().join("profiles.json");
    let mut clean = profiles.to_vec();
    for profile in &mut clean {
        sanitize_profile(profile);
    }
    let json = serde_json::to_string_pretty(&clean).map_err(|e| e.to_string())?;
    write_atomic(&path, &json)
}

fn parse_autoeq_txt_inner(
    text: &str,
    max_bands: usize,
    gain_min: f32,
    gain_max: f32,
    q_max: f32,
    pad_to_max: bool,
) -> Result<AutoEqImportResult, String> {
    let mut preamp_db: f32 = 0.0;
    let mut parsed_bands: Vec<PeqBand> = Vec::new();
    let mut truncated = false;

    for raw_line in text.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let lower = line.to_ascii_lowercase();

        if lower.starts_with("preamp:") {
            let rest = line[7..].trim();
            if let Some(num_tok) = rest.split_whitespace().next() {
                if let Ok(v) = num_tok.replace(',', ".").parse::<f32>() {
                    if v.is_finite() {
                        preamp_db = v.clamp(-30.0, 30.0);
                    }
                }
            }
            continue;
        }

        if lower.starts_with("filter") {
            let Some((_, after_colon)) = line.split_once(':') else {
                continue;
            };
            let tokens: Vec<&str> = after_colon.split_whitespace().collect();
            if tokens.len() < 4 {
                continue;
            }
            let enabled = match tokens[0].to_ascii_uppercase().as_str() {
                "ON" => true,
                "OFF" => false,
                _ => continue,
            };
            let filter_type = match tokens[1].to_ascii_uppercase().as_str() {
                "PK" | "PEQ" | "PEAKING" => FilterType::PK,
                "LS" | "LSC" | "LSQ" | "LOWSHELF" => FilterType::LSQ,
                "HS" | "HSC" | "HSQ" | "HIGHSHELF" => FilterType::HSQ,
                "LP" | "LPQ" | "LOWPASS" => FilterType::LP,
                "HP" | "HPQ" | "HIGHPASS" => FilterType::HP,
                _ => continue,
            };

            let mut freq: Option<f32> = None;
            let mut gain: f32 = 0.0;
            let mut q: f32 = 0.71;

            let mut i = 2;
            while i < tokens.len() {
                let key = tokens[i].to_ascii_uppercase();
                if key == "FC" && i + 1 < tokens.len() {
                    if let Ok(v) = tokens[i + 1].replace(',', ".").parse::<f32>() {
                        if v.is_finite() {
                            freq = Some(v.clamp(20.0, 20000.0));
                        }
                    }
                    i += 2;
                } else if key == "GAIN" && i + 1 < tokens.len() {
                    if let Ok(v) = tokens[i + 1].replace(',', ".").parse::<f32>() {
                        if v.is_finite() {
                            gain = v.clamp(gain_min, gain_max);
                        }
                    }
                    i += 2;
                } else if key == "Q" && i + 1 < tokens.len() {
                    if let Ok(v) = tokens[i + 1].replace(',', ".").parse::<f32>() {
                        if v.is_finite() {
                            q = v.clamp(0.1, q_max);
                        }
                    }
                    i += 2;
                } else {
                    i += 1;
                }
            }

            if let Some(f) = freq {
                if parsed_bands.len() >= max_bands {
                    truncated = true;
                    continue;
                }
                let idx = parsed_bands.len() as u8;
                parsed_bands.push(PeqBand {
                    index: idx,
                    enabled,
                    filter_type,
                    freq: f,
                    gain: if matches!(filter_type, FilterType::LP | FilterType::HP) {
                        0.0
                    } else {
                        gain
                    },
                    q,
                });
            }
        }
    }

    if parsed_bands.is_empty() {
        return Err("No valid AutoEQ filter lines found".to_string());
    }

    if pad_to_max {
        // Pad remaining hardware slots with flat disabled bands using unique frequencies
        while parsed_bands.len() < max_bands {
            let idx = parsed_bands.len();
            parsed_bands.push(default_peq_band(
                idx as u8,
                default_band_freq(idx, max_bands),
            ));
        }
    }

    Ok(AutoEqImportResult {
        preamp_db,
        bands: parsed_bands,
        truncated,
    })
}

/// Parses all valid filter lines from an AutoEQ / squig.link `.txt` file without
/// truncating to a target device's band count (up to 64 bands), enabling smart
/// curve refitting onto lower-band hardware.
pub fn parse_autoeq_txt_all(text: &str) -> Result<AutoEqImportResult, String> {
    parse_autoeq_txt_inner(text, 64, -24.0, 24.0, 64.0, false)
}

/// Parses standard AutoEQ / squig.link `.txt` parametric EQ files.
pub fn parse_autoeq_txt(
    text: &str,
    max_bands: usize,
    gain_min: f32,
    gain_max: f32,
) -> Result<AutoEqImportResult, String> {
    parse_autoeq_txt_inner(text, max_bands, gain_min, gain_max, 16.0, true)
}

pub fn export_autoeq_txt(preamp_db: f32, bands: &[PeqBand]) -> String {
    let mut lines = Vec::with_capacity(bands.len() + 2);
    lines.push(format!("Preamp: {:.1} dB", preamp_db));
    for (i, b) in bands.iter().enumerate() {
        let state = if b.enabled { "ON" } else { "OFF" };
        let ftype = match b.filter_type {
            FilterType::PK => "PK",
            FilterType::LSQ => "LSC",
            FilterType::HSQ => "HSC",
            FilterType::LP => "LPQ",
            FilterType::HP => "HPQ",
        };
        if matches!(b.filter_type, FilterType::LP | FilterType::HP) {
            lines.push(format!(
                "Filter {}: {} {} Fc {:.0} Hz Q {:.2}",
                i + 1,
                state,
                ftype,
                b.freq,
                b.q
            ));
        } else {
            lines.push(format!(
                "Filter {}: {} {} Fc {:.0} Hz Gain {:.2} dB Q {:.2}",
                i + 1,
                state,
                ftype,
                b.freq,
                b.gain,
                b.q
            ));
        }
    }
    lines.join("\n")
}

#[cfg(windows)]
mod win_reg {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    use crate::drivers::win_hid::utf16_z;
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_EXPAND_SZ, REG_SAM_FLAGS, REG_SZ,
        REG_VALUE_TYPE,
    };

    const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const THEME_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

    struct RegKey(HKEY);

    impl RegKey {
        fn open_hkcu(subkey: &str, access: REG_SAM_FLAGS) -> Result<Self, String> {
            let wide = utf16_z(subkey);
            let mut hkey = HKEY::default();
            unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(wide.as_ptr()),
                    Some(0),
                    access,
                    &mut hkey,
                )
                .ok()
                .map_err(|e| format!("RegOpenKeyExW({subkey}) failed: {e}"))?;
            }
            Ok(Self(hkey))
        }
    }

    impl Drop for RegKey {
        fn drop(&mut self) {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    static DARK_THEME_CACHE_AT_MS: AtomicU64 = AtomicU64::new(0);
    static DARK_THEME_CACHE_VALUE: AtomicBool = AtomicBool::new(true);

    /// Cached Windows app-theme lookup. `palette()` runs on every GPUI frame, so
    /// reading HKCU each time is a measurable per-frame cost; the registry is
    /// re-read at most once per second (or immediately after explicit invalidation).
    pub fn is_windows_dark_theme() -> bool {
        const TTL_MS: u64 = 1_000;

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis() as u64)
            .unwrap_or(0);
        let checked_at = DARK_THEME_CACHE_AT_MS.load(Ordering::Acquire);
        if checked_at != 0 && now.saturating_sub(checked_at) < TTL_MS {
            return DARK_THEME_CACHE_VALUE.load(Ordering::Acquire);
        }
        let dark = read_windows_dark_theme_uncached();
        DARK_THEME_CACHE_VALUE.store(dark, Ordering::Release);
        DARK_THEME_CACHE_AT_MS.store(now.max(1), Ordering::Release);
        dark
    }

    /// Forces the next `is_windows_dark_theme` call to re-read the registry.
    pub fn invalidate_windows_dark_theme_cache() {
        DARK_THEME_CACHE_AT_MS.store(0, Ordering::Release);
    }

    fn read_windows_dark_theme_uncached() -> bool {
        let Ok(key) = RegKey::open_hkcu(THEME_SUBKEY, KEY_READ) else {
            return true;
        };
        let name = utf16_z("AppsUseLightTheme");
        let mut val: u32 = 0;
        let mut sz: u32 = std::mem::size_of::<u32>() as u32;
        let ok = unsafe {
            RegQueryValueExW(
                key.0,
                PCWSTR(name.as_ptr()),
                None,
                None,
                Some(&mut val as *mut u32 as *mut u8),
                Some(&mut sz),
            )
            .is_ok()
        };
        if ok {
            val == 0
        } else {
            true
        }
    }

    pub fn is_autostart_enabled() -> bool {
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let Ok(key) = RegKey::open_hkcu(RUN_SUBKEY, KEY_READ) else {
            return false;
        };
        let name = utf16_z("AudioFlow");
        let mut reg_type = REG_VALUE_TYPE::default();
        let mut size = 0u32;
        let query_len = unsafe {
            RegQueryValueExW(
                key.0,
                PCWSTR(name.as_ptr()),
                None,
                Some(&mut reg_type),
                None,
                Some(&mut size),
            )
        };
        if query_len.is_err()
            || size < 2
            || (reg_type != REG_SZ && reg_type != REG_EXPAND_SZ)
        {
            return false;
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        let query_val = unsafe {
            RegQueryValueExW(
                key.0,
                PCWSTR(name.as_ptr()),
                None,
                Some(&mut reg_type),
                Some(buf.as_mut_ptr() as *mut u8),
                Some(&mut size),
            )
        };
        if query_val.is_err() || (reg_type != REG_SZ && reg_type != REG_EXPAND_SZ) {
            return false;
        }
        let u16_len = (size as usize / 2).min(buf.len());
        let raw = String::from_utf16_lossy(&buf[..u16_len]);
        super::autostart_value_matches_exe(raw.trim_end_matches('\0'), &exe)
    }

    pub fn set_autostart_enabled(enable: bool) -> Result<(), String> {
        let key = RegKey::open_hkcu(RUN_SUBKEY, KEY_SET_VALUE)?;
        let name = utf16_z("AudioFlow");
        unsafe {
            if enable {
                let exe = std::env::current_exe().map_err(|e| e.to_string())?;
                let wide = utf16_z(&format!("\"{}\" --minimized", exe.display()));
                let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
                RegSetValueExW(key.0, PCWSTR(name.as_ptr()), Some(0), REG_SZ, Some(bytes))
                    .ok()
                    .map_err(|e| format!("RegSetValueExW failed: {e}"))
            } else {
                let _ = RegDeleteValueW(key.0, PCWSTR(name.as_ptr()));
                Ok(())
            }
        }
    }
}

fn normalize_windows_exe_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"').trim();
    let stripped = trimmed.strip_prefix(r"\\?\").unwrap_or(trimmed);
    stripped
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

fn extract_autostart_command_exe(reg_value: &str) -> &str {
    let trimmed = reg_value.trim();
    if let Some(rest) = trimmed.strip_prefix('"') {
        rest.split('"').next().unwrap_or("")
    } else {
        trimmed.split_whitespace().next().unwrap_or("")
    }
}

/// Returns `true` only when a Windows `Run` registry command line targets `current_exe`.
pub(crate) fn autostart_value_matches_exe(reg_value: &str, current_exe: &Path) -> bool {
    let reg_exe = extract_autostart_command_exe(reg_value);
    if reg_exe.is_empty() {
        return false;
    }
    let cur_str = current_exe.to_string_lossy();
    if normalize_windows_exe_path(reg_exe) == normalize_windows_exe_path(&cur_str) {
        return true;
    }
    if let (Ok(a), Ok(b)) = (fs::canonicalize(reg_exe), fs::canonicalize(current_exe)) {
        return normalize_windows_exe_path(&a.to_string_lossy())
            == normalize_windows_exe_path(&b.to_string_lossy());
    }
    false
}

#[cfg(windows)]
pub use win_reg::{
    invalidate_windows_dark_theme_cache, is_autostart_enabled, is_windows_dark_theme,
    set_autostart_enabled,
};

#[cfg(not(windows))]
pub fn is_windows_dark_theme() -> bool {
    true
}
#[cfg(not(windows))]
pub fn invalidate_windows_dark_theme_cache() {}
#[cfg(not(windows))]
pub fn is_autostart_enabled() -> bool {
    false
}
#[cfg(not(windows))]
pub fn set_autostart_enabled(_enable: bool) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_atomic_writes_use_independent_stage_files() {
        let dir = std::env::temp_dir().join(format!(
            "audioflow_atomic_concurrency_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("shared.json");
        let workers: Vec<_> = (0..8u8)
            .map(|worker| {
                let target = target.clone();
                std::thread::spawn(move || {
                    let content = vec![b'a' + worker; 32 * 1024];
                    for _ in 0..32 {
                        write_bytes_atomic(&target, &content).unwrap();
                    }
                })
            })
            .collect();
        for worker in workers {
            worker.join().unwrap();
        }

        let final_bytes = fs::read(&target).unwrap();
        assert_eq!(final_bytes.len(), 32 * 1024);
        assert!(final_bytes.iter().all(|byte| *byte == final_bytes[0]));
        let stages: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".stage"))
            .collect();
        assert!(stages.is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn corrupt_json_is_preserved_before_defaults_are_used() {
        let dir = std::env::temp_dir().join(format!(
            "audioflow_corrupt_recovery_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        fs::write(&path, b"{ definitely not json").unwrap();

        let (loaded, warning) = recover_json_file::<AppSettings>(&path, "settings");
        assert!(loaded.is_none());
        assert!(warning.is_some());
        assert_eq!(fs::read(&path).unwrap(), b"{ definitely not json");
        assert!(fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("settings.corrupt-")
            }));

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn backup_version_is_validated() {
        let mut backup = ConfigBackup {
            version: 4,
            settings: AppSettings::default(),
            profiles: Vec::new(),
            headphones: Vec::new(),
            theme_images: Vec::new(),
        };
        let unsupported = serde_json::to_string(&backup).unwrap();
        let error = parse_backup_json(&unsupported).unwrap_err();
        assert!(error.contains("Unsupported backup version 4"), "{error}");

        backup.version = 1;
        let supported = serde_json::to_string(&backup).unwrap();
        assert!(parse_backup_json(&supported).is_ok());
    }

    #[test]
    fn backup_base64_roundtrips_binary_image_data() {
        let original = b"AudioFlow\x00\xffPNG\r\n\x1a\n";
        let encoded = base64_encode(original);
        assert_eq!(base64_decode(&encoded).unwrap(), original);
    }

    #[test]
    fn autoeq_parse_and_export_roundtrip() {
        let sample = "\
# Harman IE 2019 target
Preamp: -5.4 dB
Filter 1: ON LSC Fc 105 Hz Gain 4.5 dB Q 0.71
Filter 2: ON PK Fc 1250 Hz Gain -2.3 dB Q 1.80
Filter 3: OFF HSC Fc 8000 Hz Gain 1.5 dB Q 0.70
Filter 4: ON HPQ Fc 25 Hz Q 0.71
";
        let res = parse_autoeq_txt(sample, 10, -10.0, 10.0).unwrap();
        assert!(!res.truncated);
        assert!((res.preamp_db + 5.4).abs() < 0.01);
        assert_eq!(res.bands.len(), 10);
        assert_eq!(res.bands[0].filter_type, FilterType::LSQ);
        assert_eq!(res.bands[0].freq, 105.0);
        assert!((res.bands[0].gain - 4.5).abs() < 0.01);
        assert_eq!(res.bands[1].filter_type, FilterType::PK);
        assert!(!res.bands[2].enabled);
        assert_eq!(res.bands[3].filter_type, FilterType::HP);

        let exported = export_autoeq_txt(res.preamp_db, &res.bands[..4]);
        let reparsed = parse_autoeq_txt(&exported, 4, -10.0, 10.0).unwrap();
        assert!((reparsed.bands[1].gain + 2.3).abs() < 0.02);
        assert_eq!(reparsed.bands[0].filter_type, FilterType::LSQ);
    }

    #[test]
    fn settings_backwards_compat_and_backup_roundtrip() {
        // Legacy 6-field settings.json must upgrade cleanly with all new defaults
        let legacy = r#"{"theme":"dark","language":"zh-CN","closeToTray":true,"autostart":false,"autoApplyOnConnect":true,"autoPreampDefault":false}"#;
        let upgraded: AppSettings = serde_json::from_str(legacy).unwrap();
        assert_eq!(upgraded.theme, "dark");
        assert!(!upgraded.auto_preamp_default);
        assert!(upgraded.show_system_audio_badge);
        assert!(!upgraded.hide_non_hardware_devices);
        assert!(upgraded.remember_window_bounds);
        assert_eq!(upgraded.safe_volume_limit_percent, 60);
        assert!(upgraded.peq_live_ram_preview);
        assert!(upgraded.dashboard_show_format);
        assert!(upgraded.dashboard_show_amp);
        assert!(upgraded.dashboard_show_dac_filter);
        assert!(upgraded.dashboard_show_balance);
        assert!(upgraded.dashboard_show_mic_gain);
        assert!(upgraded.dashboard_show_peq);
        assert!(upgraded.auto_switch_by_process);

        // Legacy SceneProfile without `volume` / `triggerProcesses` must deserialize cleanly
        let legacy_profile = r#"{"id":"p1","name":"Game","deviceKey":null,"autoApplyOnConnect":false,"audioFormat":null,"hardware":null}"#;
        let parsed_profile: SceneProfile = serde_json::from_str(legacy_profile).unwrap();
        assert!(parsed_profile.volume.is_none());
        assert!(parsed_profile.trigger_processes.is_empty());

        let with_vol = SceneProfile {
            volume: Some(0.35),
            trigger_processes: vec!["cs2.exe".into()],
            ..parsed_profile
        };
        let json =
            export_backup_json_with_images(&upgraded, &[with_vol], &[], Vec::new()).unwrap();
        let restored = parse_backup_json(&json).unwrap();
        assert_eq!(restored.version, 3);
        assert_eq!(restored.settings.theme, "dark");
        assert!(restored.settings.window_bounds.is_none());
        assert_eq!(restored.profiles.len(), 1);
        assert!((restored.profiles[0].volume.unwrap() - 0.35).abs() < 1e-6);
        assert_eq!(restored.profiles[0].trigger_processes, vec!["cs2.exe"]);
    }

    #[test]
    fn autoeq_padding_has_unique_monotonic_freqs_for_31_and_11_bands() {
        let one_band = "Preamp: -1.0 dB\nFilter 1: ON PK Fc 100 Hz Gain 2.0 dB Q 1.0\n";
        for total in [11usize, 31usize] {
            let res = parse_autoeq_txt(one_band, total, -12.0, 12.0).unwrap();
            assert_eq!(res.bands.len(), total);
            for pair in res.bands[1..].windows(2) {
                assert!(
                    pair[1].freq > pair[0].freq,
                    "expected strictly increasing padded freq for {total}-band: {} vs {}",
                    pair[0].freq,
                    pair[1].freq
                );
            }
        }
    }

    #[test]
    fn sanitize_settings_enforces_allowlists_and_bounds() {
        let mut s = AppSettings {
            language: "invalid-lang".into(),
            theme: "neon".into(),
            dashboard_layout: "legacy".into(),
            chrome_material: "glass".into(),
            update_channel: "nightly".into(),
            safe_volume_limit_percent: 5,
            ..AppSettings::default()
        };
        sanitize_settings(&mut s);
        assert_eq!(s.language, "zh-CN");
        assert_eq!(s.theme, "system");
        assert_eq!(s.dashboard_layout, "immersive");
        assert_eq!(s.chrome_material, "none");
        assert_eq!(s.update_channel, "stable");
        assert_eq!(s.safe_volume_limit_percent, 20);

        for lang in [
            "zh-CN", "zh-TW", "en-US", "ja-JP", "ko-KR", "de-DE", "fr-FR", "es-ES",
        ] {
            s.language = lang.into();
            sanitize_settings(&mut s);
            assert_eq!(s.language, lang);
        }
        s.safe_volume_limit_percent = 250;
        sanitize_settings(&mut s);
        assert_eq!(s.safe_volume_limit_percent, 100);
    }

    #[test]
    fn runtime_settings_keep_window_geometry_until_remembering_is_disabled() {
        let bounds = crate::model::WindowBounds {
            x: 120,
            y: 80,
            width: 1280,
            height: 720,
            maximized: true,
            display_uuid: Some("0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0".into()),
        };
        let current = AppSettings {
            window_bounds: Some(bounds.clone()),
            ..AppSettings::default()
        };
        let mut next = AppSettings {
            language: "invalid".into(),
            window_bounds: Some(crate::model::WindowBounds {
                x: 0,
                y: 0,
                width: 1100,
                height: 700,
                maximized: false,
                display_uuid: None,
            }),
            ..AppSettings::default()
        };
        merge_runtime_settings(&current, &mut next);
        assert_eq!(next.window_bounds, Some(bounds));
        assert_eq!(next.language, "zh-CN");

        next.remember_window_bounds = false;
        merge_runtime_settings(&current, &mut next);
        assert_eq!(next.window_bounds, None);
    }

    #[test]
    fn legacy_physical_window_bounds_are_dropped_once() {
        // Pre-fix builds stored raw Win32 physical pixels without a schema tag.
        let legacy = r#"{"rememberWindowBounds":true,"windowBounds":{"x":514,"y":187,"width":1778,"height":1082,"maximized":false}}"#;
        let mut settings: AppSettings = serde_json::from_str(legacy).unwrap();
        assert_eq!(settings.window_bounds_schema, 0);
        assert!(settings.window_bounds.is_some());
        sanitize_settings(&mut settings);
        assert_eq!(settings.window_bounds, None);
        assert_eq!(
            settings.window_bounds_schema,
            crate::model::WINDOW_BOUNDS_SCHEMA
        );

        // Logical bounds written by the fixed build survive sanitize + JSON round-trips.
        let bounds = crate::model::WindowBounds {
            x: 140,
            y: 90,
            width: 1120,
            height: 760,
            maximized: false,
            display_uuid: None,
        };
        settings.window_bounds = Some(bounds.clone());
        let json = serde_json::to_string(&settings).unwrap();
        let mut reloaded: AppSettings = serde_json::from_str(&json).unwrap();
        sanitize_settings(&mut reloaded);
        assert_eq!(reloaded.window_bounds, Some(bounds));
    }

    #[test]
    fn backup_profiles_are_sanitized_before_import() {
        let mut profile = SceneProfile {
            id: "p1".into(),
            name: "Game".into(),
            device_key: None,
            auto_apply_on_connect: true,
            audio_format: Some(crate::model::AudioFormat {
                channels: 0,
                bit_depth: 7,
                sample_rate: 1,
            }),
            hardware: None,
            volume: Some(2.5),
            trigger_processes: vec![
                "C:\\Games\\Arena\\Game.EXE".into(),
                "game".into(),
                "bad<name>".into(),
            ],
            trigger_foreground_only: false,
            hotkey: None,
        };
        sanitize_profile(&mut profile);
        assert_eq!(profile.volume, Some(1.0));
        assert_eq!(profile.audio_format, None);
        assert_eq!(profile.trigger_processes, vec!["game.exe"]);

        let backup = ConfigBackup {
            version: 1,
            settings: AppSettings::default(),
            profiles: vec![profile],
            headphones: Vec::new(),
            theme_images: Vec::new(),
        };
        let parsed = parse_backup_json(&serde_json::to_string(&backup).unwrap()).unwrap();
        assert_eq!(parsed.profiles[0].volume, Some(1.0));
    }

    fn unique_test_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "audioflow_storage_test_{}_{}_{}",
            tag,
            std::process::id(),
            nanos
        ));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn save_settings_rolls_back_file_when_autostart_fails() {
        let dir = unique_test_dir("settings_rb");
        let original = AppSettings {
            language: "zh-CN".into(),
            theme: "dark".into(),
            autostart: false,
            ..AppSettings::default()
        };
        save_settings_in_dir(&dir, &original, |_| Ok(())).unwrap();

        let modified = AppSettings {
            language: "en-US".into(),
            theme: "light".into(),
            autostart: true,
            ..original.clone()
        };
        let err = save_settings_in_dir(&dir, &modified, |_| {
            Err("simulated registry failure".to_string())
        });
        assert!(err.is_err());

        let on_disk: AppSettings =
            serde_json::from_str(&fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
        assert_eq!(on_disk.language, "zh-CN");
        assert_eq!(on_disk.theme, "dark");
        assert!(!on_disk.autostart);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_backup_rolls_back_both_files_when_autostart_fails() {
        let dir = unique_test_dir("backup_rb");
        let orig_settings = AppSettings {
            language: "zh-CN".into(),
            theme: "dark".into(),
            autostart: false,
            ..AppSettings::default()
        };
        let orig_profiles = vec![SceneProfile {
            id: "orig-1".into(),
            name: "Original".into(),
            device_key: None,
            auto_apply_on_connect: false,
            audio_format: None,
            hardware: None,
            volume: None,
            trigger_processes: Vec::new(),
            trigger_foreground_only: false,
            hotkey: None,
        }];
        restore_backup_in_dir(&dir, &orig_settings, &orig_profiles, None, |_| Ok(())).unwrap();

        let new_settings = AppSettings {
            language: "fr-FR".into(),
            theme: "light".into(),
            autostart: true,
            ..orig_settings.clone()
        };
        let new_profiles = vec![SceneProfile {
            id: "new-2".into(),
            name: "Restored".into(),
            ..orig_profiles[0].clone()
        }];

        let err = restore_backup_in_dir(&dir, &new_settings, &new_profiles, None, |_| {
            Err("simulated autostart error".to_string())
        });
        assert!(err.is_err());

        let disk_settings: AppSettings =
            serde_json::from_str(&fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
        let disk_profiles: Vec<SceneProfile> =
            serde_json::from_str(&fs::read_to_string(dir.join("profiles.json")).unwrap()).unwrap();
        assert_eq!(disk_settings.language, "zh-CN");
        assert_eq!(disk_profiles.len(), 1);
        assert_eq!(disk_profiles[0].id, "orig-1");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_settings_clamps_and_cleans_customization_fields() {
        let mut s = AppSettings {
            accent_color: "neon-invalid".into(),
            volume_step_percent: 3,
            hud_duration_ms: 99999,
            peq_default_target_preset: "   ".into(),
            ..AppSettings::default()
        };
        s.device_aliases
            .insert("dev-1".into(), "  Desk DAC  ".into());
        s.device_aliases.insert("dev-empty".into(), "   ".into());
        s.device_aliases.insert("dev-long".into(), "A".repeat(100));
        s.hidden_device_keys = vec!["".into(), "dev-b".into(), "dev-a".into(), "dev-b".into()];
        s.device_image_ids.insert(" dev-1 ".into(), " ti-1 ".into());
        s.device_image_ids.insert("dev-empty".into(), "   ".into());
        s.device_image_ids
            .insert("dev-long".into(), "i".repeat(100));

        sanitize_settings(&mut s);
        assert_eq!(s.accent_color, "blue");
        assert_eq!(s.volume_step_percent, 2);
        assert_eq!(s.hud_duration_ms, 5000);
        assert_eq!(s.peq_default_target_preset, "none");
        assert_eq!(
            s.device_aliases.get("dev-1").map(String::as_str),
            Some("Desk DAC")
        );
        assert!(!s.device_aliases.contains_key("dev-empty"));
        assert_eq!(
            s.device_aliases.get("dev-long").unwrap().chars().count(),
            64
        );
        assert_eq!(s.hidden_device_keys, vec!["dev-a", "dev-b"]);
        assert_eq!(
            s.device_image_ids.get("dev-1").map(String::as_str),
            Some("ti-1")
        );
        assert_eq!(
            s.device_image_ids.get("dev-empty").map(String::as_str),
            Some("")
        );
        assert_eq!(s.device_image_ids.get("dev-long").unwrap().len(), 96);

        let mut valid = AppSettings {
            accent_color: "emerald".into(),
            volume_step_percent: 5,
            hud_duration_ms: 1200,
            peq_default_target_preset: "harman_ie_2019".into(),
            ..AppSettings::default()
        };
        sanitize_settings(&mut valid);
        assert_eq!(valid.accent_color, "emerald");
        assert_eq!(valid.volume_step_percent, 5);
        assert_eq!(valid.hud_duration_ms, 1200);
        assert_eq!(valid.peq_default_target_preset, "harman_ie_2019");
    }

    #[test]
    fn headphone_preset_sanitization_and_backup_v3_roundtrip() {
        let mut hp = crate::model::HeadphonePreset {
            id: "  hp-1  ".into(),
            name: "  HD 600  ".into(),
            form_factor: "INVALID_FF".into(),
            preamp_db: 12.0,
            bands: vec![crate::model::PeqBand {
                index: 0,
                enabled: true,
                filter_type: crate::model::FilterType::PK,
                freq: 100.0,
                gain: 3.5,
                q: 1.4,
            }],
            dual_channel_peq: false,
            bands_right: Vec::new(),
            source_label: Some("  Oratory1990  ".into()),
            safe_volume_limit_percent: Some(5),
            recommended_gain_mode: Some(crate::model::GainMode::High),
        };
        sanitize_headphone(&mut hp);
        assert_eq!(hp.id, "hp-1");
        assert_eq!(hp.name, "HD 600");
        assert_eq!(hp.form_factor, "iem");
        assert_eq!(hp.safe_volume_limit_percent, Some(20));

        let json =
            export_backup_json_with_images(&AppSettings::default(), &[], &[hp.clone()], Vec::new())
                .unwrap();
        let parsed = parse_backup_json(&json).unwrap();
        assert_eq!(parsed.version, 3);
        assert_eq!(parsed.headphones.len(), 1);
        assert_eq!(parsed.headphones[0].id, "hp-1");
        assert_eq!(parsed.headphones[0].name, "HD 600");
        assert_eq!(parsed.headphones[0].safe_volume_limit_percent, Some(20));
    }

    #[test]
    fn portable_marker_redirects_app_data_dir_next_to_executable() {
        let tmp = std::env::temp_dir().join(format!(
            "audioflow_portable_dir_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        assert_eq!(
            resolve_app_data_dir(Some(&tmp), Some(r"C:\Users\Test\AppData\Roaming")),
            PathBuf::from(r"C:\Users\Test\AppData\Roaming").join("AudioFlow")
        );

        fs::write(tmp.join(PORTABLE_MARKER_FILE), b"portable\n").unwrap();
        assert_eq!(
            resolve_app_data_dir(Some(&tmp), Some(r"C:\Users\Test\AppData\Roaming")),
            tmp.join("data")
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn autostart_value_matches_only_current_executable() {
        let installed = Path::new(r"C:\Users\Alice\AppData\Local\AudioFlow\audioflow.exe");
        let portable = Path::new(r"D:\Tools\AudioFlow Portable\audioflow.exe");

        assert!(autostart_value_matches_exe(
            r#""C:\Users\Alice\AppData\Local\AudioFlow\audioflow.exe" --minimized"#,
            installed
        ));
        assert!(autostart_value_matches_exe(
            r#"c:/users/alice/appdata/local/audioflow/audioflow.exe --minimized"#,
            installed
        ));
        assert!(!autostart_value_matches_exe(
            r#""C:\Users\Alice\AppData\Local\AudioFlow\audioflow.exe" --minimized"#,
            portable
        ));
        assert!(autostart_value_matches_exe(
            r#""D:\Tools\AudioFlow Portable\audioflow.exe" --minimized"#,
            portable
        ));
        assert!(!autostart_value_matches_exe("", installed));
    }

    #[test]
    fn backup_parser_rejects_oversized_text_before_deserializing() {
        let err = parse_backup_json(&"x".repeat(MAX_BACKUP_JSON_BYTES + 1)).unwrap_err();
        assert!(err.contains("too large"), "{err}");
        assert!(validate_backup_text_size(MAX_BACKUP_JSON_BYTES).is_ok());
        assert!(validate_backup_text_size(MAX_BACKUP_JSON_BYTES + 1).is_err());
    }

    #[test]
    fn sanitize_settings_bounds_collection_sizes_and_strings() {
        let mut settings = AppSettings::default();
        for i in 0..600 {
            settings
                .device_aliases
                .insert(format!("key-{i}"), "A".repeat(100));
            settings
                .active_headphone_ids
                .insert(format!("key-{i}"), "h".repeat(200));
            settings
                .device_image_ids
                .insert(format!("key-{i}"), "i".repeat(200));
        }
        settings.hidden_device_keys = (0..1_200)
            .map(|i| format!("{i}-{}", "k".repeat(300)))
            .collect();
        settings.fallback_output_device_key = Some(format!("  {}  ", "k".repeat(300)));
        settings.fallback_output_device_name = Some(format!("  {}N  ", " ".repeat(100)));
        settings.peq_default_target_preset = format!("  {}  ", "p".repeat(100));
        settings.window_bounds = Some(crate::model::WindowBounds {
            x: 0,
            y: 0,
            width: 800,
            height: 600,
            maximized: false,
            display_uuid: Some("u".repeat(100)),
        });

        sanitize_settings(&mut settings);
        assert_eq!(settings.device_aliases.len(), MAX_SETTINGS_MAP_ENTRIES);
        assert_eq!(
            settings.active_headphone_ids.len(),
            MAX_SETTINGS_MAP_ENTRIES
        );
        assert_eq!(settings.device_image_ids.len(), MAX_SETTINGS_MAP_ENTRIES);
        assert!(settings
            .device_aliases
            .values()
            .all(|value| value.chars().count() <= 64));
        assert!(settings
            .active_headphone_ids
            .values()
            .all(|value| value.chars().count() <= MAX_SETTINGS_VALUE_CHARS));
        assert!(settings.hidden_device_keys.len() <= MAX_SETTINGS_VEC_ENTRIES);
        assert!(settings
            .hidden_device_keys
            .iter()
            .all(|key| key.chars().count() <= MAX_SETTINGS_KEY_CHARS && key.trim() == key));
        assert_eq!(
            settings
                .fallback_output_device_key
                .as_deref()
                .map(|value| value.chars().count()),
            Some(MAX_SETTINGS_KEY_CHARS)
        );
        assert_eq!(
            settings.fallback_output_device_name.as_deref(),
            Some("N")
        );
        assert_eq!(
            settings.peq_default_target_preset,
            "p".repeat(64)
        );
        assert_eq!(
            settings
                .window_bounds
                .as_ref()
                .and_then(|bounds| bounds.display_uuid.as_deref())
                .map(|uuid| uuid.chars().count()),
            Some(64)
        );
    }

    #[test]
    fn profiles_trim_ids_dedupe_and_bound_strings_and_extra_values() {
        let make_profile = |id: &str, name: &str| SceneProfile {
            id: id.into(),
            name: name.into(),
            device_key: Some(format!("  {}  ", "d".repeat(300))),
            auto_apply_on_connect: false,
            audio_format: None,
            hardware: Some(crate::model::HardwareSnapshot {
                peq_enabled: true,
                global_gain_db: 0.0,
                bands: Vec::new(),
                gain_mode: None,
                dac_filter: None,
                dac_work_mode: None,
                dac_balance: None,
                mic_gain_db: None,
                led_enabled: None,
                dre_enabled: None,
                depop_enabled: None,
                extra_values: (0..100i32)
                    .map(|i| (format!("{i}-{}", "k".repeat(100)), i))
                    .collect(),
                dual_channel_peq: false,
                bands_right: Vec::new(),
            }),
            volume: None,
            trigger_processes: Vec::new(),
            trigger_foreground_only: false,
            hotkey: None,
        };
        let mut profiles = vec![
            make_profile("  dup  ", &"n".repeat(300)),
            make_profile("dup", "Second"),
            make_profile("   ", "Third"),
        ];
        deduplicate_profile_ids(&mut profiles);
        assert_eq!(profiles[0].id, "dup");
        assert_eq!(profiles[1].id, "dup-2");
        assert!(profiles[2].id.starts_with("profile-"));
        assert!(profiles
            .iter()
            .all(|profile| !profile.id.is_empty() && profile.id.chars().count() <= 96));
        assert_eq!(profiles[0].name.chars().count(), 128);
        assert_eq!(
            profiles[0].device_key.as_deref().unwrap().chars().count(),
            256
        );
        let extra = &profiles[0].hardware.as_ref().unwrap().extra_values;
        assert_eq!(extra.len(), 64);
        assert!(extra.keys().all(|key| key.chars().count() <= 64));

        let backup = ConfigBackup {
            version: 3,
            settings: AppSettings::default(),
            profiles: vec![make_profile("same", "A"), make_profile(" same ", "B")],
            headphones: Vec::new(),
            theme_images: Vec::new(),
        };
        let parsed = parse_backup_json(&serde_json::to_string(&backup).unwrap()).unwrap();
        assert_eq!(parsed.profiles[0].id, "same");
        assert_eq!(parsed.profiles[1].id, "same-2");

        let mut too_many_images = backup;
        too_many_images.theme_images = (0..=MAX_BACKUP_THEME_IMAGES)
            .map(|i| BackupThemeImage {
                id: format!("img-{i}"),
                name: "image".into(),
                data_base64: String::new(),
            })
            .collect();
        let err = parse_backup_json(&serde_json::to_string(&too_many_images).unwrap()).unwrap_err();
        assert!(err.contains("too many theme images"), "{err}");
    }

    #[test]
    fn deduplicate_headphone_ids_handles_max_length_duplicates_without_looping() {
        let long_id = "a".repeat(96);
        let mk = |name: &str| HeadphonePreset {
            id: long_id.clone(),
            name: name.to_string(),
            form_factor: "iem".to_string(),
            preamp_db: 0.0,
            bands: Vec::new(),
            dual_channel_peq: false,
            bands_right: Vec::new(),
            source_label: None,
            safe_volume_limit_percent: None,
            recommended_gain_mode: None,
        };
        let mut list = vec![mk("One"), mk("Two"), mk("Three")];
        deduplicate_headphone_ids(&mut list);
        let unique: std::collections::HashSet<&str> = list.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(unique.len(), 3);
        assert!(list.iter().all(|h| h.id.chars().count() <= 96));
    }
}
