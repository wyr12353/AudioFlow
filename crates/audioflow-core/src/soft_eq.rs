use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};

use crate::model::{
    default_peq_band, DriverCapabilities, FilterType, HardwareState, PeqBand, SoftEqDeviceStatus,
    SoftEqEngineStatus, DEFAULT_BAND_FREQS,
};
use crate::storage;
use crate::updater;

pub const INSTALLER_VERSION: &str = "1.4.2";
pub const INSTALLER_FILENAME: &str = "EqualizerAPO-x64-1.4.2.exe";
pub const INSTALLER_SHA256: &str =
    "7403be7427bbe1936a40dded082829b6e217fc4f5990fee5cba501f0ae055afa";
pub const DOWNLOAD_URL: &str =
    "https://downloads.sourceforge.net/project/equalizerapo/1.4.2/EqualizerAPO-x64-1.4.2.exe";
pub const DOWNLOAD_PAGE_URL: &str =
    "https://sourceforge.net/projects/equalizerapo/files/1.4.2/";

const INCLUDE_FILENAME: &str = "audioflow.txt";
const INCLUDE_DIRECTIVE: &str = "Include: audioflow.txt";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoftEqEntry {
    pub device_name: String,
    pub endpoint_guid: String,
    pub enabled: bool,
    pub global_gain_db: f32,
    pub bands: Vec<PeqBand>,
    #[serde(default)]
    pub dual_channel_peq: bool,
    #[serde(default)]
    pub bands_right: Vec<PeqBand>,
}

pub fn soft_eq_capabilities() -> DriverCapabilities {
    DriverCapabilities {
        driver_id: "equalizer_apo".to_string(),
        driver_name: "Equalizer APO".to_string(),
        scheme_label: Some("Soft EQ · 10B".to_string()),
        peq_bands: 10,
        peq_gain_min: -12.0,
        peq_gain_max: 12.0,
        peq_q_max: None,
        filter_types: vec![
            FilterType::PK,
            FilterType::LSQ,
            FilterType::HSQ,
            FilterType::LP,
            FilterType::HP,
        ],
        supports_ram_preview: true,
        has_peq_toggle: true,
        has_global_gain: true,
        global_gain_range_db: None,
        has_gain_mode: false,
        has_medium_gain: false,
        has_dac_filter: false,
        dac_filters: Vec::new(),
        has_dac_work_mode: false,
        dac_work_mode_labels: None,
        has_dac_balance: false,
        balance_max: None,
        has_mic_gain: false,
        has_led_switch: false,
        has_dre_switch: false,
        has_depop_switch: false,
        peq_slots: Vec::new(),
        extra_controls: Vec::new(),
        is_software_eq: true,
        write_only: false,
        instant_commit: true,
    }
}

pub fn default_soft_eq_bands() -> Vec<PeqBand> {
    DEFAULT_BAND_FREQS
        .iter()
        .enumerate()
        .map(|(i, &f)| default_peq_band(i as u8, f))
        .collect()
}

pub fn normalize_bands(bands: &[PeqBand]) -> Vec<PeqBand> {
    let mut out = Vec::with_capacity(DEFAULT_BAND_FREQS.len());
    for (i, &default_freq) in DEFAULT_BAND_FREQS.iter().enumerate() {
        if let Some(b) = bands.get(i) {
            let freq = if b.freq.is_finite() {
                b.freq.clamp(20.0, 20_000.0)
            } else {
                default_freq
            };
            let gain = if matches!(b.filter_type, FilterType::LP | FilterType::HP) || !b.gain.is_finite() {
                0.0
            } else {
                b.gain.clamp(-12.0, 12.0)
            };
            let q = if b.q.is_finite() {
                b.q.clamp(0.1, 16.0)
            } else {
                1.41
            };
            out.push(PeqBand {
                index: i as u8,
                enabled: b.enabled,
                filter_type: b.filter_type,
                freq,
                gain,
                q,
            });
        } else {
            out.push(default_peq_band(i as u8, default_freq));
        }
    }
    out
}

/// Extracts the endpoint GUID `{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}` from a Windows
/// MMDevice endpoint ID (`{0.0.0.00000000}.{guid}`).
pub fn extract_endpoint_guid(endpoint_id: &str) -> Option<String> {
    let start = endpoint_id.rfind('{')?;
    let rest = &endpoint_id[start..];
    let end = rest.find('}')?;
    let guid = &rest[..=end];
    if guid.len() >= 10 && guid.contains('-') {
        Some(guid.to_ascii_lowercase())
    } else {
        None
    }
}

pub fn entry_to_hardware_state(entry: &SoftEqEntry) -> HardwareState {
    HardwareState {
        firmware_version: None,
        peq_slot: 0,
        peq_enabled: entry.enabled,
        global_gain_db: entry.global_gain_db,
        bands: normalize_bands(&entry.bands),
        gain_mode: None,
        dac_filter: None,
        dac_work_mode: None,
        dac_balance: None,
        mic_gain_db: None,
        led_enabled: None,
        dre_enabled: None,
        depop_enabled: None,
        extra_values: Default::default(),
        dual_channel_peq: entry.dual_channel_peq,
        bands_right: if entry.dual_channel_peq {
            normalize_bands(&entry.bands_right)
        } else {
            Vec::new()
        },
    }
}

pub fn default_hardware_state() -> HardwareState {
    HardwareState {
        firmware_version: None,
        peq_slot: 0,
        peq_enabled: true,
        global_gain_db: 0.0,
        bands: default_soft_eq_bands(),
        gain_mode: None,
        dac_filter: None,
        dac_work_mode: None,
        dac_balance: None,
        mic_gain_db: None,
        led_enabled: None,
        dre_enabled: None,
        depop_enabled: None,
        extra_values: Default::default(),
        dual_channel_peq: false,
        bands_right: Vec::new(),
    }
}

fn store_path() -> PathBuf {
    storage::app_data_dir().join("soft_eq.json")
}

pub fn load_store() -> HashMap<String, SoftEqEntry> {
    fs::read_to_string(store_path())
        .ok()
        .and_then(|s| serde_json::from_str::<HashMap<String, SoftEqEntry>>(&s).ok())
        .unwrap_or_default()
}

pub fn save_store(map: &HashMap<String, SoftEqEntry>) -> Result<(), String> {
    let json = serde_json::to_string_pretty(map).map_err(|e| e.to_string())?;
    storage::write_atomic(&store_path(), &json)
}

pub fn has_include_directive(content: &str) -> bool {
    content.lines().any(|line| {
        let trimmed = line.split('#').next().unwrap_or("").trim();
        let lower = trimmed.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("include:") {
            rest.trim() == INCLUDE_FILENAME
        } else {
            false
        }
    })
}

/// Checks if a freshly installed `config.txt` contains ONLY Equalizer APO's untouched stock demo
/// (`Preamp: -6 dB`, `Include: example.txt`, and/or flat `GraphicEQ:`).
fn is_stock_default_config(content: &str) -> bool {
    let mut saw_stock_line = false;
    for raw in content.lines() {
        let trimmed = raw.split('#').next().unwrap_or("").trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        let is_stock = lower == "preamp: -6 db"
            || lower == "include: example.txt"
            || lower.starts_with("graphiceq:");
        if is_stock {
            saw_stock_line = true;
        } else {
            return false;
        }
    }
    saw_stock_line
}

/// Non-destructively ensures `config.txt` includes `audioflow.txt`.
/// When `disable_fresh_demo` is true AND `config.txt` is Equalizer APO's untouched stock template,
/// comments out the stock `-6 dB` / `example.txt` demo lines so fresh installs start flat at 0 dB.
pub fn patch_main_config(content: &str, disable_fresh_demo: bool) -> (String, bool) {
    if has_include_directive(content) {
        return (content.to_string(), false);
    }

    let mut out = String::new();
    if disable_fresh_demo && is_stock_default_config(content) {
        out.push_str("# [AudioFlow] Default Equalizer APO demo lines disabled on initial setup:\r\n");
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                out.push_str(line);
                out.push_str("\r\n");
            } else {
                out.push_str("# ");
                out.push_str(line);
                out.push_str("\r\n");
            }
        }
        out.push_str("\r\n# Managed by AudioFlow (non-destructive)\r\n");
        out.push_str(INCLUDE_DIRECTIVE);
        out.push_str("\r\n");
        return (out, true);
    }

    out.push_str(content);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str("\r\n");
    }
    if !out.is_empty() {
        out.push_str("\r\n");
    }
    out.push_str("# Managed by AudioFlow (non-destructive)\r\n");
    out.push_str(INCLUDE_DIRECTIVE);
    out.push_str("\r\n");
    (out, true)
}

/// Renders `audioflow.txt` with strict per-endpoint `Device: {guid}` isolation and trailing `Device: all`.
pub fn render_audioflow_config(entries: &HashMap<String, SoftEqEntry>) -> String {
    let mut sorted: Vec<&SoftEqEntry> = entries.values().collect();
    sorted.sort_by(|a, b| a.endpoint_guid.cmp(&b.endpoint_guid));

    let mut out = String::from(
        "# Auto-generated by AudioFlow. Do not edit manually; changes are overwritten on apply.\r\n",
    );

    let mut any_active = false;
    for entry in sorted {
        if !entry.enabled {
            continue;
        }
        let has_preamp = entry.global_gain_db.abs() >= 0.05;
        let band_is_active = |b: &PeqBand| {
            b.enabled
                && (matches!(b.filter_type, FilterType::LP | FilterType::HP) || b.gain.abs() >= 0.01)
        };
        let has_active_band = entry.bands.iter().any(band_is_active)
            || (entry.dual_channel_peq && entry.bands_right.iter().any(band_is_active));
        if !has_preamp && !has_active_band {
            continue;
        }
        any_active = true;
        let safe_name = entry.device_name.replace(['\r', '\n'], " ");
        out.push_str("\r\n# ");
        out.push_str(&safe_name);
        out.push_str("\r\nDevice: ");
        out.push_str(&entry.endpoint_guid);
        out.push_str("\r\n");
        if entry.dual_channel_peq {
            out.push_str(&format!("Preamp: {:.2} dB\r\n", entry.global_gain_db));
            out.push_str("Channel: L\r\n");
            let left_body = storage::export_autoeq_txt(0.0, &entry.bands);
            for line in left_body.lines().skip(1) {
                out.push_str(line);
                out.push_str("\r\n");
            }
            out.push_str("Channel: R\r\n");
            let right_body = storage::export_autoeq_txt(0.0, &entry.bands_right);
            for line in right_body.lines().skip(1) {
                out.push_str(line);
                out.push_str("\r\n");
            }
            out.push_str("Channel: all\r\n");
        } else {
            let body = storage::export_autoeq_txt(entry.global_gain_db, &entry.bands);
            for line in body.lines() {
                out.push_str(line);
                out.push_str("\r\n");
            }
        }
    }

    if any_active {
        // Restore device scope so subsequent lines in user's config.txt remain unaffected
        out.push_str("\r\nDevice: all\r\n");
    }
    out
}

pub(crate) fn write_apo_files_in_dir(
    config_dir: &Path,
    entries: &HashMap<String, SoftEqEntry>,
    disable_fresh_demo: bool,
) -> Result<(), String> {
    if !config_dir.exists() {
        fs::create_dir_all(config_dir)
            .map_err(|e| format!("Failed to access Equalizer APO config folder: {e}"))?;
    }

    let af_path = config_dir.join(INCLUDE_FILENAME);
    let main_path = config_dir.join("config.txt");

    // Never treat permission / lock / encoding errors as an empty config.txt — abort before touching disk.
    let (existing_main, main_existed) = match fs::read_to_string(&main_path) {
        Ok(content) => (content, true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (String::new(), false),
        Err(e) => {
            return Err(format!(
                "Failed to read {} (aborted to avoid overwriting existing Equalizer APO config): {e}",
                main_path.display()
            ));
        }
    };

    let prev_af = storage::snapshot_file_bytes(&af_path)?;
    let rendered_af = render_audioflow_config(entries);
    let (patched_main, main_changed) = patch_main_config(&existing_main, disable_fresh_demo);
    let need_main_write = main_changed || !main_existed;

    // Stage and fsync all target files before committing any live file.
    let af_stage = storage::write_staged_file(&af_path, rendered_af.as_bytes())
        .map_err(|e| format!("Failed to stage {}: {e}", af_path.display()))?;
    let main_stage = if need_main_write {
        match storage::write_staged_file(&main_path, patched_main.as_bytes()) {
            Ok(p) => Some(p),
            Err(e) => {
                let _ = fs::remove_file(&af_stage);
                return Err(format!("Failed to stage {}: {e}", main_path.display()));
            }
        }
    } else {
        None
    };

    if let Err(e) = fs::rename(&af_stage, &af_path) {
        let _ = fs::remove_file(&af_stage);
        if let Some(ms) = main_stage {
            let _ = fs::remove_file(ms);
        }
        return Err(format!("Failed to write {}: {e}", af_path.display()));
    }

    if let Some(ms) = main_stage {
        if let Err(e) = fs::rename(&ms, &main_path) {
            let _ = fs::remove_file(&ms);
            // Compensating rollback so audioflow.txt and config.txt never diverge
            storage::restore_file_snapshot(&af_path, prev_af.as_deref());
            return Err(format!("Failed to update {}: {e}", main_path.display()));
        }
    }
    Ok(())
}

pub fn write_apo_files(
    entries: &HashMap<String, SoftEqEntry>,
    disable_fresh_demo: bool,
) -> Result<(), String> {
    let status = detect_engine_status();
    let config_dir = status
        .config_path
        .as_deref()
        .map(PathBuf::from)
        .ok_or_else(|| "Equalizer APO is not installed".to_string())?;
    write_apo_files_in_dir(&config_dir, entries, disable_fresh_demo)
}

/// Validates that a file on disk is a real Windows PE executable (not an HTML error page).
pub fn validate_pe_installer(path: &Path) -> Result<(), String> {
    use std::io::Read;

    let meta = fs::metadata(path).map_err(|e| format!("Installer file unreadable: {e}"))?;
    if meta.len() < 1_000_000 {
        return Err(format!(
            "Downloaded file is too small ({} bytes) and does not appear to be a valid Equalizer APO installer",
            meta.len()
        ));
    }
    // Only the first 2 bytes are needed — reading the whole (11 MB+) installer here would
    // pull the entire payload into memory just to check the magic.
    let mut head = [0u8; 2];
    let mut file = fs::File::open(path).map_err(|e| format!("Failed to inspect installer header: {e}"))?;
    file.read_exact(&mut head)
        .map_err(|e| format!("Failed to inspect installer header: {e}"))?;
    if &head != b"MZ" {
        return Err("File is not a valid Windows executable (.exe)".to_string());
    }
    Ok(())
}

pub fn detect_engine_status() -> SoftEqEngineStatus {
    #[cfg(windows)]
    {
        win_apo::detect_engine_status()
    }
    #[cfg(not(windows))]
    {
        SoftEqEngineStatus {
            installed: false,
            install_path: None,
            config_path: None,
            selector_exe: None,
            include_active: false,
            installer_version: INSTALLER_VERSION.to_string(),
            download_url: DOWNLOAD_URL.to_string(),
        }
    }
}

pub fn detect_endpoint_status(endpoint_id: &str, engine_installed: bool) -> SoftEqDeviceStatus {
    if !engine_installed {
        return SoftEqDeviceStatus {
            engine_installed: false,
            endpoint_enabled: false,
            enhancements_disabled: false,
        };
    }
    #[cfg(windows)]
    {
        win_apo::detect_endpoint_status(endpoint_id)
    }
    #[cfg(not(windows))]
    {
        let _ = endpoint_id;
        SoftEqDeviceStatus {
            engine_installed: true,
            endpoint_enabled: false,
            enhancements_disabled: false,
        }
    }
}

pub const DOWNLOAD_CANCELED_ERR: &str = "__AUDIOFLOW_CANCELED__";

pub fn download_installer<F>(
    dest: &Path,
    cancel: &AtomicBool,
    on_progress: F,
) -> Result<(), String>
where
    F: FnMut(u64, u64),
{
    updater::download_https_pe_installer(
        DOWNLOAD_URL,
        dest,
        env!("CARGO_PKG_VERSION"),
        Some(cancel),
        on_progress,
    )?;
    // Fail-closed SHA-256 verification against pinned official Equalizer APO v1.4.2 hash
    let actual = updater::sha256_file_hex(dest).inspect_err(|_| cleanup_temp_installer(dest))?;
    if !actual.eq_ignore_ascii_case(INSTALLER_SHA256) {
        cleanup_temp_installer(dest);
        return Err(format!(
            "Equalizer APO installer SHA-256 mismatch (expected {INSTALLER_SHA256}, got {actual}); aborted for security"
        ));
    }
    Ok(())
}

pub fn run_silent_installer(installer_path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        win_apo::run_elevated_and_wait(installer_path, Some("/S"))
    }
    #[cfg(not(windows))]
    {
        let _ = installer_path;
        Err("Equalizer APO installation is only supported on Windows".to_string())
    }
}

pub fn launch_device_selector_and_wait() -> Result<(), String> {
    let status = detect_engine_status();
    let exe = status
        .selector_exe
        .ok_or_else(|| "Equalizer APO Device Selector not found".to_string())?;
    #[cfg(windows)]
    {
        win_apo::run_elevated_and_wait(Path::new(&exe), None)
    }
    #[cfg(not(windows))]
    {
        let _ = exe;
        Err("Device Selector is only supported on Windows".to_string())
    }
}

pub fn open_download_page() -> Result<(), String> {
    updater::shell_open_target(DOWNLOAD_PAGE_URL)
}

pub fn open_config_dir() -> Result<(), String> {
    let status = detect_engine_status();
    let dir = status
        .config_path
        .ok_or_else(|| "Equalizer APO config directory not found".to_string())?;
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

pub fn temp_installer_path() -> PathBuf {
    std::env::temp_dir()
        .join("AudioFlow")
        .join(INSTALLER_FILENAME)
}

pub fn cleanup_temp_installer(path: &Path) {
    let _ = fs::remove_file(path);
    if let Some(parent) = path.parent() {
        let _ = fs::remove_dir(parent); // succeeds only if empty
    }
}

#[cfg(windows)]
mod win_apo {
    use super::*;
    use crate::drivers::win_hid::utf16_z;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_CANCELLED};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumValueW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE,
        KEY_READ, KEY_WOW64_64KEY, REG_DWORD, REG_MULTI_SZ, REG_SZ, REG_VALUE_TYPE,
    };
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    use windows::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    const EAPO_CLSID_LFX: &str = "{eacd2258-fcac-4ff4-b36d-419e924a6d79}";
    const EAPO_CLSID_GFX: &str = "{ec1cc9ce-faed-4822-828a-82a81a6f018f}";
    const PKEY_DISABLE_SYSFX: &str = "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5";

    struct RegKey(HKEY);

    impl RegKey {
        fn open_hklm(subkey: &str) -> Option<Self> {
            let wide = utf16_z(subkey);
            let mut hkey = HKEY::default();
            unsafe {
                RegOpenKeyExW(
                    HKEY_LOCAL_MACHINE,
                    PCWSTR(wide.as_ptr()),
                    0,
                    KEY_READ | KEY_WOW64_64KEY,
                    &mut hkey,
                )
                .ok()
                .ok()?;
            }
            Some(Self(hkey))
        }

        fn read_string(&self, value_name: &str) -> Option<String> {
            let wide = utf16_z(value_name);
            let mut vtype = REG_VALUE_TYPE::default();
            let mut len: u32 = 0;
            unsafe {
                RegQueryValueExW(
                    self.0,
                    PCWSTR(wide.as_ptr()),
                    None,
                    Some(&mut vtype),
                    None,
                    Some(&mut len),
                )
                .ok()
                .ok()?;
                if len == 0 || (vtype != REG_SZ && vtype != REG_MULTI_SZ) {
                    return None;
                }
                let mut buf = vec![0u16; (len as usize).div_ceil(2)];
                RegQueryValueExW(
                    self.0,
                    PCWSTR(wide.as_ptr()),
                    None,
                    None,
                    Some(buf.as_mut_ptr() as *mut u8),
                    Some(&mut len),
                )
                .ok()
                .ok()?;
                let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                Some(String::from_utf16_lossy(&buf[..end]))
            }
        }

        fn read_u32(&self, value_name: &str) -> Option<u32> {
            let wide = utf16_z(value_name);
            let mut vtype = REG_VALUE_TYPE::default();
            let mut val: u32 = 0;
            let mut sz = std::mem::size_of::<u32>() as u32;
            unsafe {
                RegQueryValueExW(
                    self.0,
                    PCWSTR(wide.as_ptr()),
                    None,
                    Some(&mut vtype),
                    Some(&mut val as *mut u32 as *mut u8),
                    Some(&mut sz),
                )
                .ok()
                .ok()?;
            }
            (vtype == REG_DWORD).then_some(val)
        }
    }

    impl Drop for RegKey {
        fn drop(&mut self) {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    fn find_selector_exe(install_dir: &Path) -> Option<String> {
        for name in ["DeviceSelector.exe", "Configurator.exe"] {
            let p = install_dir.join(name);
            if p.exists() {
                return Some(p.display().to_string());
            }
        }
        None
    }

    pub fn detect_engine_status() -> SoftEqEngineStatus {
        let mut install_path = None;
        let mut config_path = None;

        if let Some(key) = RegKey::open_hklm(r"SOFTWARE\EqualizerAPO") {
            install_path = key.read_string("InstallPath").filter(|s| !s.is_empty());
            config_path = key.read_string("ConfigPath").filter(|s| !s.is_empty());
        }

        if install_path.is_none() {
            let default_dir = PathBuf::from(r"C:\Program Files\EqualizerAPO");
            if default_dir.join("EqualizerAPO.dll").exists() {
                install_path = Some(default_dir.display().to_string());
                config_path = Some(default_dir.join("config").display().to_string());
            }
        }

        let selector_exe = install_path
            .as_deref()
            .and_then(|p| find_selector_exe(Path::new(p)));

        let installed = install_path
            .as_deref()
            .map(|p| {
                let dir = Path::new(p);
                dir.join("EqualizerAPO.dll").exists() || selector_exe.is_some()
            })
            .unwrap_or(false);

        if installed && config_path.is_none() {
            if let Some(ref ip) = install_path {
                config_path = Some(Path::new(ip).join("config").display().to_string());
            }
        }

        let include_active = config_path
            .as_deref()
            .and_then(|cp| fs::read_to_string(Path::new(cp).join("config.txt")).ok())
            .map(|c| has_include_directive(&c))
            .unwrap_or(false);

        SoftEqEngineStatus {
            installed,
            install_path: if installed { install_path } else { None },
            config_path: if installed { config_path } else { None },
            selector_exe: if installed { selector_exe } else { None },
            include_active,
            installer_version: INSTALLER_VERSION.to_string(),
            download_url: DOWNLOAD_URL.to_string(),
        }
    }

    pub fn detect_endpoint_status(endpoint_id: &str) -> SoftEqDeviceStatus {
        let Some(guid) = extract_endpoint_guid(endpoint_id) else {
            return SoftEqDeviceStatus {
                engine_installed: true,
                endpoint_enabled: false,
                enhancements_disabled: false,
            };
        };

        let subkey = format!(
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Render\{guid}\FxProperties"
        );
        let Some(key) = RegKey::open_hklm(&subkey) else {
            return SoftEqDeviceStatus {
                engine_installed: true,
                endpoint_enabled: false,
                enhancements_disabled: false,
            };
        };

        let enhancements_disabled = key.read_u32(PKEY_DISABLE_SYSFX) == Some(1);
        let mut endpoint_enabled = false;

        // Enumerate FxProperties string values to check for Equalizer APO LFX/GFX CLSIDs
        let mut index = 0u32;
        let mut name_buf = vec![0u16; 256];
        let mut data_buf = vec![0u16; 1024];
        loop {
            let mut name_len = name_buf.len() as u32;
            let mut data_len = (data_buf.len() * 2) as u32;
            let mut vtype: u32 = 0;
            let status = unsafe {
                RegEnumValueW(
                    key.0,
                    index,
                    windows::core::PWSTR(name_buf.as_mut_ptr()),
                    &mut name_len,
                    None,
                    Some(&mut vtype),
                    Some(data_buf.as_mut_ptr() as *mut u8),
                    Some(&mut data_len),
                )
            };
            index += 1;
            if status == windows::Win32::Foundation::ERROR_MORE_DATA {
                continue;
            }
            if status.is_err() {
                break;
            }

            if vtype == REG_SZ.0 || vtype == REG_MULTI_SZ.0 {
                let u16_count = ((data_len as usize) / 2).min(data_buf.len());
                let text = String::from_utf16_lossy(&data_buf[..u16_count]).to_ascii_lowercase();
                if text.contains(EAPO_CLSID_LFX) || text.contains(EAPO_CLSID_GFX) {
                    endpoint_enabled = true;
                    break;
                }
            }
        }

        SoftEqDeviceStatus {
            engine_installed: true,
            endpoint_enabled,
            enhancements_disabled,
        }
    }

    pub fn run_elevated_and_wait(exe_path: &Path, args: Option<&str>) -> Result<(), String> {
        let file_w = utf16_z(&exe_path.display().to_string());
        let params_w = args.map(utf16_z);
        // Equalizer APO 1.4+ DeviceSelector.exe loads Qt6 plugins from relative `.\qt\platforms`,
        // so lpDirectory MUST be set to the executable's directory.
        let dir_w = exe_path
            .parent()
            .map(|p| utf16_z(&p.display().to_string()));

        let mut sei = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(file_w.as_ptr()),
            lpParameters: params_w
                .as_ref()
                .map(|p| PCWSTR(p.as_ptr()))
                .unwrap_or(PCWSTR::null()),
            lpDirectory: dir_w
                .as_ref()
                .map(|d| PCWSTR(d.as_ptr()))
                .unwrap_or(PCWSTR::null()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };

        unsafe {
            if let Err(e) = ShellExecuteExW(&mut sei) {
                let code = GetLastError();
                if code == ERROR_CANCELLED {
                    return Err("Administrator permission was canceled by user".to_string());
                }
                return Err(format!("Failed to launch {}: {e}", exe_path.display()));
            }
            if !sei.hProcess.is_invalid() {
                WaitForSingleObject(sei.hProcess, INFINITE);
                let mut exit_code: u32 = 0;
                let _ = GetExitCodeProcess(sei.hProcess, &mut exit_code);
                let _ = CloseHandle(sei.hProcess);
                if args == Some("/S") && exit_code != 0 {
                    return Err(format!("Installer exited with code {exit_code}"));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_endpoint_guid_from_mmdevice_id() {
        let id = "{0.0.0.00000000}.{A1B2C3D4-E5F6-7890-ABCD-EF0123456789}";
        assert_eq!(
            extract_endpoint_guid(id).as_deref(),
            Some("{a1b2c3d4-e5f6-7890-abcd-ef0123456789}")
        );
        assert_eq!(extract_endpoint_guid("not-a-guid"), None);
    }

    #[test]
    fn patches_config_nondestructively_and_disables_fresh_demo() {
        let stock = "Preamp: -6 dB\r\nInclude: example.txt\r\nGraphicEQ: 25 0; 40 0;\r\n";
        let (patched, changed) = patch_main_config(stock, true);
        assert!(changed);
        assert!(has_include_directive(&patched));
        assert!(!patched.lines().any(|l| l.trim() == "Preamp: -6 dB"));
        assert!(!patched.lines().any(|l| l.trim() == "Include: example.txt"));

        // Idempotent second call
        let (again, changed2) = patch_main_config(&patched, true);
        assert!(!changed2);
        assert_eq!(again, patched);

        // Existing user Peace config must NEVER have its lines commented out
        let peace = "Include: peace.txt\r\nPreamp: -3 dB\r\n";
        let (preserved, changed3) = patch_main_config(peace, true);
        assert!(changed3);
        assert!(preserved.contains("Include: peace.txt"));
        assert!(preserved.contains("Preamp: -3 dB"));
        assert!(has_include_directive(&preserved));
    }

    #[test]
    fn renders_per_device_blocks_and_resets_scope() {
        let mut map = HashMap::new();
        let mut bands = default_soft_eq_bands();
        bands[0].enabled = true;
        bands[0].filter_type = FilterType::LSQ;
        bands[0].freq = 80.0;
        bands[0].gain = 3.5;
        bands[0].q = 0.71;

        map.insert(
            "{11111111-1111-1111-1111-111111111111}".to_string(),
            SoftEqEntry {
                device_name: "Topping E70 VELVET".to_string(),
                endpoint_guid: "{11111111-1111-1111-1111-111111111111}".to_string(),
                enabled: true,
                global_gain_db: -3.5,
                bands,
                dual_channel_peq: false,
                bands_right: Vec::new(),
            },
        );
        map.insert(
            "{22222222-2222-2222-2222-222222222222}".to_string(),
            SoftEqEntry {
                device_name: "Bypassed Speaker".to_string(),
                endpoint_guid: "{22222222-2222-2222-2222-222222222222}".to_string(),
                enabled: false,
                global_gain_db: -2.0,
                bands: default_soft_eq_bands(),
                dual_channel_peq: false,
                bands_right: Vec::new(),
            },
        );

        let txt = render_audioflow_config(&map);
        assert!(txt.contains("Device: {11111111-1111-1111-1111-111111111111}"));
        assert!(txt.contains("Preamp: -3.5 dB"));
        assert!(txt.contains("Filter 1: ON LSC Fc 80 Hz Gain 3.50 dB Q 0.71"));
        assert!(!txt.contains("{22222222-2222-2222-2222-222222222222}"));
        assert!(txt.trim_end().ends_with("Device: all"));
    }

    #[test]
    fn renders_dual_channel_left_right_blocks_and_resets_channel_scope() {
        let mut left = default_soft_eq_bands();
        left[0].enabled = true;
        left[0].freq = 100.0;
        left[0].gain = 3.0;
        let mut right = default_soft_eq_bands();
        right[1].enabled = true;
        right[1].freq = 3000.0;
        right[1].gain = -2.5;
        let mut map = HashMap::new();
        map.insert(
            "{dual-guid}".to_string(),
            SoftEqEntry {
                device_name: "Dual EQ DAC".to_string(),
                endpoint_guid: "{dual-guid}".to_string(),
                enabled: true,
                global_gain_db: -3.0,
                bands: left,
                dual_channel_peq: true,
                bands_right: right,
            },
        );
        let rendered = render_audioflow_config(&map);
        assert!(rendered.contains("Preamp: -3.00 dB\r\n"));
        assert!(rendered.contains("Channel: L\r\n"));
        assert!(rendered.contains("Channel: R\r\n"));
        assert!(rendered.contains("Channel: all\r\n"));
        assert!(rendered.contains("Fc 100 Hz Gain 3.00 dB"));
        assert!(rendered.contains("Fc 3000 Hz Gain -2.50 dB"));
    }

    #[test]
    fn normalize_bands_guards_non_finite_floats() {
        let mut bands = default_soft_eq_bands();
        bands[0].enabled = true;
        bands[0].freq = f32::NAN;
        bands[0].gain = f32::INFINITY;
        bands[0].q = f32::NEG_INFINITY;
        let out = normalize_bands(&bands);
        assert!(out[0].freq.is_finite() && (20.0..=20_000.0).contains(&out[0].freq));
        assert_eq!(out[0].gain, 0.0);
        assert!(out[0].q.is_finite() && (0.1..=16.0).contains(&out[0].q));
    }

    fn unique_soft_eq_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "audioflow_soft_eq_test_{}_{}_{}",
            tag,
            std::process::id(),
            nanos
        ));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn write_apo_files_aborts_without_overwriting_unreadable_config_txt() {
        let dir = unique_soft_eq_dir("invalid_utf8");
        let main_path = dir.join("config.txt");
        let raw_bytes: &[u8] = &[0xFF, 0xFE, 0x41, 0x00, 0x42, 0x00]; // UTF-16LE / invalid UTF-8
        fs::write(&main_path, raw_bytes).unwrap();

        let entries = HashMap::new();
        let err = write_apo_files_in_dir(&dir, &entries, false);
        assert!(err.is_err(), "expected error on non-UTF-8 config.txt");

        // Existing config.txt must remain untouched and audioflow.txt must not be half-written
        assert_eq!(fs::read(&main_path).unwrap(), raw_bytes);
        assert!(!dir.join(INCLUDE_FILENAME).exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_apo_files_creates_both_files_when_config_txt_not_found() {
        let dir = unique_soft_eq_dir("fresh");
        let entries = HashMap::new();
        write_apo_files_in_dir(&dir, &entries, false).unwrap();

        let main_txt = fs::read_to_string(dir.join("config.txt")).unwrap();
        let af_txt = fs::read_to_string(dir.join(INCLUDE_FILENAME)).unwrap();
        assert!(main_txt.contains("Include: audioflow.txt"));
        assert!(af_txt.contains("Auto-generated by AudioFlow"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore]
    fn live_winhttp_download_and_detect_smoke() {
        let st = detect_engine_status();
        println!("Engine status: {st:?}");
        let dest = std::env::temp_dir()
            .join("AudioFlow_Test")
            .join(INSTALLER_FILENAME);
        let mut callbacks = 0usize;
        let mut last_dl = 0u64;
        let mut last_total = 0u64;
        let res = download_installer(&dest, &AtomicBool::new(false), |dl, total| {
            callbacks += 1;
            last_dl = dl;
            last_total = total;
        });
        cleanup_temp_installer(&dest);
        res.expect("WinHTTP download of Equalizer APO failed");
        assert!(callbacks >= 2, "expected progress callbacks, got {callbacks}");
        assert!(last_dl > 10_000_000, "unexpected size {last_dl}");
        println!("Downloaded {last_dl}/{last_total} bytes in {callbacks} progress chunks and cleaned up.");
    }
}
