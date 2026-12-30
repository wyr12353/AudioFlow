use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use audioflow_apo_protocol::{
    compact_endpoint_guid, ir_path, shared_state_dir, snapshot_path, SharedBand, SharedDspOptions,
    SharedEqData, SharedEqSnapshot, MAX_BANDS, PROTOCOL_VERSION,
};

use crate::biquad::filter_kind;
use crate::model::{SoftEqDeviceStatus, SoftEqEngineStatus};
use crate::soft_eq::{self, SoftEqEntry};

const APO_CLSID: &str = "{92d74466-9ce1-4a7d-a05a-40732cb1898f}";
const MFX_VALUE: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},6";
const GFX_VALUE: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},2";
const LFX_VALUE: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},1";
const SFX_VALUE: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},5";
const EFX_VALUE: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},7";
const ENHANCEMENTS_VALUE: &str = "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5";

fn shared_data(entry: &SoftEqEntry, current_volume: f32) -> SharedEqData {
    let extras = entry.extras.clone().sanitized();
    let vol = if current_volume.is_finite() {
        f64::from(current_volume.clamp(0.02, 1.0))
    } else {
        f64::from(extras.loudness_ref_volume)
    };
    let mut data = SharedEqData {
        enabled: u32::from(entry.enabled),
        dual_channel: u32::from(entry.dual_channel_peq),
        global_gain_db: soft_eq::clamp_global_gain_db(entry.global_gain_db) as f64,
        options: SharedDspOptions {
            limiter_enabled: u32::from(extras.limiter_enabled),
            crossfeed_mode: u32::from(extras.crossfeed_mode),
            channel_mode: u32::from(extras.channel_mode),
            loudness_enabled: u32::from(extras.loudness_enabled),
            balance_db: f64::from(extras.balance_db),
            loudness_strength: f64::from(extras.loudness_strength),
            loudness_ref_volume: f64::from(extras.loudness_ref_volume),
            current_volume: vol,
            convolver_enabled: u32::from(extras.convolver_enabled && extras.convolver_ir_hash != 0),
            convolver_reserved: 0,
            convolver_mix: f64::from(extras.convolver_mix),
            convolver_gain_db: f64::from(extras.convolver_gain_db),
            convolver_ir_hash: extras.convolver_ir_hash,
        },
        ..SharedEqData::default()
    };
    let fill_bands = |dst: &mut [SharedBand; MAX_BANDS], src: &[crate::model::PeqBand]| {
        let normalized = soft_eq::normalize_bands(src);
        for (index, band) in normalized.iter().enumerate().take(MAX_BANDS) {
            dst[index] = SharedBand {
                filter_type: filter_kind(band.filter_type) as u32,
                enabled: u32::from(band.enabled),
                frequency_hz: band.freq as f64,
                gain_db: band.gain as f64,
                q: band.q as f64,
            };
        }
    };
    fill_bands(&mut data.left, &entry.bands);
    if entry.dual_channel_peq {
        fill_bands(&mut data.right, &entry.bands_right);
    }
    data
}

fn snapshot_generation() -> u64 {
    // A process-local counter alone restarts at 1 after the app restarts, which
    // can collide with the generation the surviving audiodg APO already applied.
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0);
    (millis << 12) | (COUNTER.fetch_add(1, Ordering::Relaxed) & 0x0fff)
}

fn fnv1a_bytes_u64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    if hash == 0 { 1 } else { hash }
}

fn read_ir_file_bounded(wav_path: &Path) -> Result<Vec<u8>, String> {
    let max_bytes = audioflow_dsp::convolver::MAX_IR_BYTES;
    let file = std::fs::File::open(wav_path)
        .map_err(|e| format!("Failed to open WAV IR file: {e}"))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("Failed to read WAV IR metadata: {e}"))?;
    if !meta.is_file() {
        return Err("WAV IR path is not a regular file".to_string());
    }
    if meta.len() > max_bytes as u64 {
        return Err(format!(
            "WAV IR file exceeds {} MB limit",
            max_bytes / (1024 * 1024)
        ));
    }
    let mut bytes = Vec::new();
    let mut limited = file.take(max_bytes as u64 + 1);
    limited
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Failed to read WAV IR file: {e}"))?;
    if bytes.len() > max_bytes {
        return Err(format!(
            "WAV IR file exceeds {} MB limit",
            max_bytes / (1024 * 1024)
        ));
    }
    Ok(bytes)
}

/// Validates a WAV impulse response file, copies it into both the shared APO
/// `irs/` directory (readable by `audiodg.exe`) and a local persistent backup
/// under `<app_data_dir>/irs/`, returning `(display_name, hash, ir_info)`.
pub fn install_convolver_ir(
    endpoint_guid: &str,
    wav_path: &Path,
) -> Result<(String, u64, audioflow_dsp::convolver::WavIrInfo), String> {
    let bytes = read_ir_file_bounded(wav_path)?;
    let info = audioflow_dsp::convolver::validate_wav_ir(&bytes)?;
    let hash = fnv1a_bytes_u64(&bytes);
    let display_name = wav_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("impulse.wav")
        .to_string();

    let dir = shared_state_dir();
    ensure_shared_state_dirs(&dir)?;
    let shared_dest = ir_path(endpoint_guid)
        .ok_or_else(|| "invalid AudioFlow DSP endpoint GUID".to_string())?;
    crate::storage::write_bytes_atomic_volatile(&shared_dest, &bytes)?;

    if let Some(compact) = compact_endpoint_guid(endpoint_guid) {
        let backup_dest = crate::storage::app_data_dir()
            .join("irs")
            .join(format!("{compact}.wav"));
        let _ = crate::storage::write_bytes_atomic(&backup_dest, &bytes);
    }
    Ok((display_name, hash, info))
}

/// Removes the staged shared IR file and local backup for `endpoint_guid`.
pub fn clear_convolver_ir(endpoint_guid: &str) {
    if let Some(shared_dest) = ir_path(endpoint_guid) {
        let _ = std::fs::remove_file(shared_dest);
    }
    if let Some(compact) = compact_endpoint_guid(endpoint_guid) {
        let backup_dest = crate::storage::app_data_dir()
            .join("irs")
            .join(format!("{compact}.wav"));
        let _ = std::fs::remove_file(backup_dest);
    }
}

fn ensure_endpoint_ir_restored(endpoint_guid: &str) {
    let Some(shared_dest) = ir_path(endpoint_guid) else {
        return;
    };
    if shared_dest.is_file() {
        return;
    }
    if let Some(compact) = compact_endpoint_guid(endpoint_guid) {
        let backup = crate::storage::app_data_dir()
            .join("irs")
            .join(format!("{compact}.wav"));
        if let Ok(bytes) = std::fs::read(backup) {
            let _ = crate::storage::write_bytes_atomic_volatile(&shared_dest, &bytes);
        }
    }
}

fn publish_snapshot(endpoint_guid: &str, data: SharedEqData) -> Result<(), String> {
    let dir = shared_state_dir();
    ensure_shared_state_dirs(&dir)?;
    if data.options.convolver_enabled != 0 && data.options.convolver_ir_hash != 0 {
        ensure_endpoint_ir_restored(endpoint_guid);
    }
    let path = snapshot_path(endpoint_guid)
        .ok_or_else(|| "invalid AudioFlow DSP endpoint GUID".to_string())?;
    let snapshot = SharedEqSnapshot::new(snapshot_generation(), data);
    crate::storage::write_bytes_atomic_volatile(&path, &snapshot.as_bytes())
}

/// Creates the shared APO state directories and best-effort restricts their
/// DACLs so non-interactive services cannot tamper with snapshots consumed by
/// audiodg. ACL hardening failures are logged as warnings (never fail a live
/// Soft EQ preview just because the directory owner denies WRITE_DAC).
fn ensure_shared_state_dirs(root: &Path) -> Result<(), String> {
    let snapshots = root.join("snapshots");
    let irs = root.join("irs");
    let dirs_existed = snapshots.is_dir() && irs.is_dir();
    std::fs::create_dir_all(&snapshots)
        .map_err(|error| format!("Failed to create AudioFlow snapshot directory: {error}"))?;
    std::fs::create_dir_all(&irs)
        .map_err(|error| format!("Failed to create AudioFlow IR directory: {error}"))?;
    #[cfg(windows)]
    {
        static HARDEN_ATTEMPTED: AtomicBool = AtomicBool::new(false);
        if dirs_existed && HARDEN_ATTEMPTED.load(Ordering::Acquire) {
            return Ok(());
        }
        // Attempt ACL hardening once per process (and again only if the
        // shared directories had to be recreated) so a non-owner failure
        // never triggers repeated icacls spawns on every live slider drag.
        HARDEN_ATTEMPTED.store(true, Ordering::Release);
        for dir in [root.to_path_buf(), snapshots, irs] {
            if dir.is_dir() {
                if let Err(error) = harden_shared_directory(&dir) {
                    crate::logger::record(
                        "WARN",
                        "native_apo",
                        &format!(
                            "best-effort ACL hardening skipped for {}: {error}",
                            dir.display()
                        ),
                    );
                }
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
fn harden_shared_directory(path: &Path) -> Result<(), String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let user_sid = unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)
            .map_err(|error| format!("Failed to open process token: {error}"))?;
        let mut needed = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
        let mut buffer = vec![0u8; needed.max(1) as usize];
        let result = GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            needed,
            &mut needed,
        );
        let _ = CloseHandle(token);
        result.map_err(|error| format!("Failed to read process user SID: {error}"))?;
        // `buffer` is `Vec<u8>`; read `TOKEN_USER` without assuming alignment UB.
        let user: TOKEN_USER = std::ptr::read_unaligned(buffer.as_ptr().cast::<TOKEN_USER>());
        let mut sid_buffer = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut sid_buffer)
            .map_err(|error| format!("Failed to format user SID: {error}"))?;
        let sid = sid_buffer
            .to_string()
            .map_err(|error| format!("Failed to decode user SID: {error}"))?;
        let _ = LocalFree(Some(HLOCAL(sid_buffer.0.cast())));
        sid
    };
    let system_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let icacls = system_root.join("System32").join("icacls.exe");
    let path_text = path.display().to_string();
    // Apply in ONE icacls invocation (no non-atomic gap between /remove and /grant).
    // Interactive users (S-1-5-4) get Modify so multiple Windows accounts can all
    // publish EQ snapshots; non-interactive services/batch/Everyone are stripped;
    // LOCAL SERVICE (audiodg, S-1-5-19) keeps read access.
    let args = vec![
        path_text,
        "/inheritance:r".to_string(),
        "/remove:g".to_string(),
        "*S-1-5-6".to_string(),
        "*S-1-5-3".to_string(),
        "*S-1-5-11".to_string(),
        "*S-1-1-0".to_string(),
        "*S-1-5-32-545".to_string(),
        "/grant:r".to_string(),
        format!("*{user_sid}:(OI)(CI)F"),
        "*S-1-5-4:(OI)(CI)M".to_string(),
        "*S-1-5-18:(OI)(CI)F".to_string(),
        "*S-1-5-32-544:(OI)(CI)F".to_string(),
        "*S-1-5-19:(OI)(CI)RX".to_string(),
    ];
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = Command::new(&icacls)
        .args(&args)
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| format!("Failed to run icacls for {}: {error}", path.display()))?;
    if !output.status.success() {
        return Err(format!(
            "icacls failed for {}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
fn ensure_shared_state_dirs(_root: &Path) -> Result<(), String> {
    Ok(())
}

pub fn publish_preview(entry: &SoftEqEntry) -> Result<(), String> {
    publish_preview_with_volume(entry, entry.extras.loudness_ref_volume)
}

pub fn publish_preview_with_volume(entry: &SoftEqEntry, current_volume: f32) -> Result<(), String> {
    publish_snapshot(&entry.endpoint_guid, shared_data(entry, current_volume))
}

pub fn publish_store(store: &HashMap<String, SoftEqEntry>) -> Result<(), String> {
    publish_store_with_volumes(store, &HashMap::new())
}

pub fn publish_store_with_volumes(
    store: &HashMap<String, SoftEqEntry>,
    volumes_by_guid: &HashMap<String, f32>,
) -> Result<(), String> {
    let mut first_error = None;
    let mut active = HashSet::with_capacity(store.len());
    for entry in store.values() {
        if let Some(compact) = compact_endpoint_guid(&entry.endpoint_guid) {
            active.insert(compact);
        }
        let vol = volumes_by_guid
            .get(&entry.endpoint_guid.to_ascii_lowercase())
            .copied()
            .unwrap_or(entry.extras.loudness_ref_volume);
        if let Err(error) = publish_preview_with_volume(entry, vol) {
            first_error.get_or_insert(error);
        }
    }

    let snapshots = shared_state_dir().join("snapshots");
    if let Ok(entries) = std::fs::read_dir(&snapshots) {
        for path in entries.flatten().map(|entry| entry.path()) {
            if path.extension().and_then(|value| value.to_str()) != Some("bin") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|value| value.to_str()) else {
                continue;
            };
            if active.contains(stem) {
                continue;
            }
            // Skip rewriting snapshots that are already cleanly inactive across
            // both EQ and v4 DSP enhancement options.
            if let Ok(bytes) = std::fs::read(&path) {
                if let Some(existing) = SharedEqSnapshot::from_bytes(&bytes) {
                    if existing.data == SharedEqData::default() {
                        continue;
                    }
                }
            }
            let snapshot = SharedEqSnapshot::new(snapshot_generation(), SharedEqData::default());
            if let Err(error) =
                crate::storage::write_bytes_atomic_volatile(&path, &snapshot.as_bytes())
            {
                first_error.get_or_insert(error);
            }
        }
    }

    // Prune orphaned shared IR files whose endpoints are no longer active or no longer use a convolver.
    let active_irs: HashSet<String> = store
        .values()
        .filter(|e| e.extras.convolver_ir_hash != 0)
        .filter_map(|e| compact_endpoint_guid(&e.endpoint_guid))
        .collect();
    let irs = shared_state_dir().join("irs");
    if let Ok(entries) = std::fs::read_dir(&irs) {
        for path in entries.flatten().map(|entry| entry.path()) {
            if path.extension().and_then(|v| v.to_str()) != Some("wav") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|v| v.to_str()) else {
                continue;
            };
            if !active_irs.contains(stem) {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    first_error.map_or(Ok(()), Err)
}

#[cfg(windows)]
fn registry_string(subkey: &str, value: Option<&str>) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};

    let subkey = subkey.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    let value = value.map(|value| value.encode_utf16().chain(Some(0)).collect::<Vec<_>>());
    let mut size = 0_u32;
    unsafe {
        let _ = RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            value
                .as_ref()
                .map_or(PCWSTR::null(), |value| PCWSTR(value.as_ptr())),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        );
    }
    if size < 2 {
        return None;
    }
    let mut buffer = vec![0_u16; (size as usize).div_ceil(2)];
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            value
                .as_ref()
                .map_or(PCWSTR::null(), |value| PCWSTR(value.as_ptr())),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    (result == ERROR_SUCCESS).then(|| {
        String::from_utf16_lossy(&buffer)
            .trim_end_matches('\0')
            .to_string()
    })
}

#[cfg(windows)]
fn registry_dword(subkey: &str, value: &str) -> Option<u32> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};

    let subkey = subkey.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    let value = value.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    let mut result = 0_u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut result as *mut u32).cast()),
            Some(&mut size),
        )
    };
    (status == ERROR_SUCCESS).then_some(result)
}

#[cfg(windows)]
fn registry_qword(subkey: &str, value: &str) -> Option<u64> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_QWORD};

    let subkey = subkey.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    let value = value.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    let mut result = 0_u64;
    let mut size = std::mem::size_of::<u64>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_QWORD,
            None,
            Some((&mut result as *mut u64).cast()),
            Some(&mut size),
        )
    };
    (status == ERROR_SUCCESS).then_some(result)
}

#[cfg(windows)]
fn is_under_protected_apo_dir(path: &str) -> bool {
    let dir = protected_apo_dir()
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase();
    let candidate = path.replace('/', "\\").to_ascii_lowercase();
    candidate
        .strip_prefix(&dir)
        .is_some_and(|rest| rest.starts_with('\\'))
}

#[cfg(windows)]
fn registered_dll_exists(path: &str) -> bool {
    match std::fs::metadata(path) {
        Ok(meta) => meta.is_file(),
        // Older installs restricted ProgramData\AudioFlow\APO to SYSTEM /
        // Administrators / LOCAL SERVICE (no Users RX), so an unelevated
        // metadata check hits PermissionDenied even though the DLL exists
        // and audiodg can load it.
        Err(error)
            if error.kind() == std::io::ErrorKind::PermissionDenied
                && is_under_protected_apo_dir(path) =>
        {
            true
        }
        Err(_) => false,
    }
}

#[cfg(windows)]
fn registry_subkeys(subkey: &str) -> Vec<String> {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
    };

    let subkey_wide = subkey.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    let mut key = HKEY(std::ptr::null_mut());
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey_wide.as_ptr()),
            None,
            KEY_READ,
            &mut key,
        )
    };
    if status != ERROR_SUCCESS {
        return Vec::new();
    }
    let mut names = Vec::new();
    let mut index = 0_u32;
    loop {
        let mut buffer = [0_u16; 256];
        let mut length = buffer.len() as u32;
        let status = unsafe {
            RegEnumKeyExW(
                key,
                index,
                Some(PWSTR(buffer.as_mut_ptr())),
                &mut length,
                None,
                None,
                None,
                None,
            )
        };
        if status != ERROR_SUCCESS {
            break;
        }
        names.push(String::from_utf16_lossy(&buffer[..length as usize]));
        index += 1;
    }
    let _ = unsafe { RegCloseKey(key) };
    names
}

#[cfg(windows)]
fn has_audioflow_bindings_or_backups() -> bool {
    if !registry_subkeys("SOFTWARE\\AudioFlow\\ApoProbe\\Endpoints").is_empty() {
        return true;
    }
    for endpoint in
        registry_subkeys("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\MMDevices\\Audio\\Render")
    {
        let fx = format!(
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\MMDevices\\Audio\\Render\\{endpoint}\\FxProperties"
        );
        if [MFX_VALUE, GFX_VALUE, LFX_VALUE, SFX_VALUE, EFX_VALUE]
            .iter()
            .any(|value_name| {
                registry_string(&fx, Some(value_name))
                    .is_some_and(|value| value.eq_ignore_ascii_case(APO_CLSID))
            })
        {
            return true;
        }
    }
    false
}

#[cfg(windows)]
fn registered_dll_raw_path() -> Option<String> {
    let subkey = format!("SOFTWARE\\Classes\\CLSID\\{APO_CLSID}\\InprocServer32");
    registry_string(&subkey, None).filter(|path| !path.trim().is_empty())
}

pub fn registered_dll_path() -> Option<String> {
    #[cfg(windows)]
    {
        registered_dll_raw_path().filter(|path| registered_dll_exists(path))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(any(windows, test))]
fn refresh_attempt_key(expected_sha256: &str, registered_sha256: &str) -> String {
    format!(
        "{}|{}|{}",
        crate::APP_VERSION,
        expected_sha256.to_ascii_lowercase(),
        registered_sha256.to_ascii_lowercase()
    )
}

#[cfg(any(windows, test))]
fn should_trigger_engine_refresh(
    matches_current: bool,
    has_bindings: bool,
    attempted_key: Option<&str>,
    current_key: &str,
) -> bool {
    !matches_current && has_bindings && attempted_key != Some(current_key)
}

#[cfg(windows)]
pub fn maybe_refresh_engine_on_startup() {
    if cfg!(debug_assertions) || cfg!(test) {
        return;
    }
    static REFRESH_TRIGGERED: AtomicBool = AtomicBool::new(false);
    if REFRESH_TRIGGERED.load(Ordering::Acquire) {
        return;
    }
    let Some(raw_path) = registered_dll_raw_path().filter(|p| !p.trim().is_empty()) else {
        return;
    };
    let Some(expected_sha256) = engine_dll_path()
        .as_deref()
        .and_then(|path| verify_engine_dll(path).ok())
    else {
        return;
    };
    let registered_hash = cached_file_sha256_lower(Path::new(&raw_path)).ok();
    let matches_current = registered_hash
        .as_deref()
        .is_some_and(|registered| expected_sha256.eq_ignore_ascii_case(registered));
    if matches_current {
        return;
    }
    let registered_key = registered_hash.as_deref().unwrap_or("unreadable");
    let attempt_key = refresh_attempt_key(&expected_sha256, registered_key);
    let marker = crate::storage::app_data_dir().join("apo-refresh-attempted");
    let attempted = std::fs::read_to_string(&marker)
        .ok()
        .map(|value| value.trim().to_string());
    if !should_trigger_engine_refresh(
        matches_current,
        has_audioflow_bindings_or_backups(),
        attempted.as_deref(),
        &attempt_key,
    ) {
        return;
    }
    if REFRESH_TRIGGERED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    std::thread::spawn(move || match refresh_engine_after_update() {
        Ok(()) => {
            let _ = std::fs::remove_file(&marker);
            crate::logger::record(
                "INFO",
                "native_apo",
                &format!(
                    "Refreshed the AudioFlow DSP engine registration to {expected_sha256}"
                ),
            );
        }
        Err(error) => {
            let _ = std::fs::write(&marker, &attempt_key);
            crate::logger::record(
                "WARN",
                "native_apo",
                &format!("Automatic APO engine refresh after update failed: {error}"),
            );
        }
    });
}

#[cfg(not(windows))]
pub fn maybe_refresh_engine_on_startup() {}

pub fn engine_status() -> SoftEqEngineStatus {
    let dll_path = registered_dll_path();
    SoftEqEngineStatus {
        installed: dll_path.is_some(),
        install_path: dll_path.as_deref().and_then(|path| {
            std::path::Path::new(path)
                .parent()
                .map(|parent| parent.display().to_string())
        }),
        config_path: Some(shared_state_dir().display().to_string()),
        selector_exe: None,
        include_active: false,
        installer_version: env!("CARGO_PKG_VERSION").to_string(),
        download_url: String::new(),
    }
}

/// Small clock-skew/rounding tolerance (seconds) when comparing an APO
/// `Heartbeat` Unix timestamp against the derived Windows boot timestamp
/// (`now - GetTickCount64() / 1000`). Prevents false negatives from 1-second
/// boundary rounding while still rejecting heartbeats from a previous boot.
const BOOT_HEARTBEAT_JITTER_SECS: u64 = 5;

#[cfg(windows)]
fn system_uptime_secs() -> u64 {
    unsafe { windows::Win32::System::SystemInformation::GetTickCount64() / 1000 }
}

#[cfg(any(windows, test))]
fn heartbeat_valid_for_boot(heartbeat: Option<u64>, now_unix_secs: u64, uptime_secs: u64) -> bool {
    let Some(at) = heartbeat else {
        return false;
    };
    if at == 0
        || at > now_unix_secs.saturating_add(audioflow_apo_protocol::HEARTBEAT_FUTURE_TOLERANCE_SECS)
    {
        return false;
    }
    let boot_unix_secs = now_unix_secs.saturating_sub(uptime_secs);
    at >= boot_unix_secs.saturating_sub(BOOT_HEARTBEAT_JITTER_SECS)
}

#[cfg(any(windows, test))]
use audioflow_apo_protocol::heartbeat_fresh;

pub fn endpoint_status(endpoint_id: &str, engine_installed: bool) -> SoftEqDeviceStatus {
    let Some(guid) = soft_eq::extract_endpoint_guid(endpoint_id) else {
        return SoftEqDeviceStatus {
            engine_installed,
            endpoint_enabled: false,
            enhancements_disabled: false,
            runtime_active: false,
            eq_enabled: false,
            child_apo_ok: None,
            pending_verification: false,
            limiter_gr_mdb: 0,
        };
    };
    #[cfg(windows)]
    let endpoint_enabled = {
        let subkey = format!(
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\MMDevices\\Audio\\Render\\{guid}\\FxProperties"
        );
        [MFX_VALUE, GFX_VALUE, LFX_VALUE, SFX_VALUE, EFX_VALUE]
            .iter()
            .any(|value_name| {
                registry_string(&subkey, Some(value_name))
                    .is_some_and(|value| value.eq_ignore_ascii_case(APO_CLSID))
            })
    };
    #[cfg(not(windows))]
    let endpoint_enabled = false;
    #[cfg(windows)]
    let enhancements_disabled = {
        let subkey = format!(
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\MMDevices\\Audio\\Render\\{guid}\\FxProperties"
        );
        registry_dword(&subkey, ENHANCEMENTS_VALUE).is_some_and(|value| value != 0)
    };
    #[cfg(not(windows))]
    let enhancements_disabled = false;
    #[cfg(windows)]
    let (runtime_active, child_apo_ok, limiter_gr_mdb) = {
        let compact = guid
            .chars()
            .filter(|character| character.is_ascii_hexdigit())
            .flat_map(char::to_lowercase)
            .collect::<String>();
        let runtime_key = "SOFTWARE\\AudioFlow\\ApoProbe\\Runtime";
        let engine_ready =
            registry_dword(runtime_key, &format!("Endpoint.{compact}.EngineReady")) == Some(1);
        let heartbeat =
            registry_qword(runtime_key, &format!("Endpoint.{compact}.Heartbeat"));
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        // Windows Audio Engine (`audiodg.exe`) unlocks the APO and stops its
        // control thread whenever no stream is actively playing on the endpoint,
        // so `Heartbeat` stops refreshing while idle. Treat the endpoint as
        // active once the matching-protocol APO has locked cleanly at least once
        // since Windows booted (cleared on bind/repair/restore), and keep the
        // short `HEARTBEAT_STALE_SECS` gate for live telemetry (`LimiterGrMdb`)
        // and install-time activation probing.
        let heartbeat_since_boot = heartbeat_valid_for_boot(heartbeat, now, system_uptime_secs());
        let heartbeat_is_fresh = heartbeat_fresh(heartbeat, now);
        let protocol_version =
            registry_dword(runtime_key, &format!("Endpoint.{compact}.ProtocolVersion"));
        let protocol_matches = protocol_version == Some(PROTOCOL_VERSION);
        let runtime_active = engine_installed
            && endpoint_enabled
            && !enhancements_disabled
            && engine_ready
            && heartbeat_since_boot
            && protocol_matches;
        let child_apo_ok = registry_dword(runtime_key, &format!("Endpoint.{compact}.ChildOk"))
            .map(|value| value != 0);
        let limiter_gr_mdb = if runtime_active && heartbeat_is_fresh {
            registry_dword(runtime_key, &format!("Endpoint.{compact}.LimiterGrMdb")).unwrap_or(0)
        } else {
            0
        };
        (runtime_active, child_apo_ok, limiter_gr_mdb)
    };
    #[cfg(not(windows))]
    let (runtime_active, child_apo_ok, limiter_gr_mdb) = (false, None, 0);

    let eq_enabled = snapshot_path(&guid)
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| SharedEqSnapshot::from_bytes(&bytes))
        .map(|snapshot| snapshot.data.is_processing_active())
        .unwrap_or(false);

    #[cfg(windows)]
    let pending_verification = {
        let subkey = format!("SOFTWARE\\AudioFlow\\ApoProbe\\Endpoints\\{guid}");
        registry_dword(&subkey, "PendingVerification").is_some_and(|value| value != 0)
    };
    #[cfg(not(windows))]
    let pending_verification = false;

    SoftEqDeviceStatus {
        engine_installed,
        endpoint_enabled,
        enhancements_disabled,
        runtime_active,
        eq_enabled,
        child_apo_ok,
        pending_verification,
        limiter_gr_mdb,
    }
}

/// Lightweight registry-only read of the current Soft Limiter peak gain reduction
/// (in milli-dB) for an endpoint. Intended for PEQ meter polling without triggering
/// full device status diffs.
pub fn read_endpoint_limiter_gr_mdb(endpoint_id: &str) -> u32 {
    #[cfg(windows)]
    {
        let Some(guid) = soft_eq::extract_endpoint_guid(endpoint_id) else {
            return 0;
        };
        let compact = guid
            .chars()
            .filter(|c| c.is_ascii_hexdigit())
            .flat_map(char::to_lowercase)
            .collect::<String>();
        let runtime_key = "SOFTWARE\\AudioFlow\\ApoProbe\\Runtime";
        let heartbeat = registry_qword(runtime_key, &format!("Endpoint.{compact}.Heartbeat"));
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let protocol_ok =
            registry_dword(runtime_key, &format!("Endpoint.{compact}.ProtocolVersion"))
                == Some(PROTOCOL_VERSION);
        if !protocol_ok || !heartbeat_fresh(heartbeat, now) {
            return 0;
        }
        registry_dword(runtime_key, &format!("Endpoint.{compact}.LimiterGrMdb")).unwrap_or(0)
    }
    #[cfg(not(windows))]
    {
        let _ = endpoint_id;
        0
    }
}

pub fn open_windows_sound_settings() -> Result<(), String> {
    #[cfg(windows)]
    {
        Command::new("explorer.exe")
            .arg("ms-settings:sound")
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("Failed to open Windows sound settings: {error}"))
    }
    #[cfg(not(windows))]
    {
        Err("Windows sound settings are unavailable on this platform".to_string())
    }
}

fn resource_path(packaged: &str, source: &str) -> Option<PathBuf> {
    let beside_exe = std::env::current_exe().ok()?.parent()?.join(packaged);
    if beside_exe.is_file() {
        return Some(beside_exe);
    }
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let candidate = workspace.join(source);
    candidate.is_file().then_some(candidate)
}

const EMBEDDED_APO_DLL_SHA256: &str = env!("AUDIOFLOW_APO_DLL_SHA256");
const EMBEDDED_APO_SCRIPT_SHA256: &str = env!("AUDIOFLOW_APO_SCRIPT_SHA256");

fn protected_apo_dir() -> PathBuf {
    std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
        .join("AudioFlow")
        .join("APO")
}

fn file_sha256_lower(path: &Path) -> Result<String, String> {
    crate::updater::sha256_file_hex(path).map(|hash| hash.to_ascii_lowercase())
}

#[cfg(windows)]
fn cached_file_sha256_lower(path: &Path) -> Result<String, String> {
    use std::sync::{Mutex, OnceLock};

    type FileHashCacheKey = (PathBuf, u64, u128);
    type FileHashCache = Mutex<HashMap<FileHashCacheKey, String>>;
    static CACHE: OnceLock<FileHashCache> = OnceLock::new();
    let meta = std::fs::metadata(path).map_err(|error| error.to_string())?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let key = (path.to_path_buf(), meta.len(), modified);
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(hash) = crate::state::lock_unpoison(cache).get(&key).cloned() {
        return Ok(hash);
    }
    let hash = file_sha256_lower(path)?;
    let mut cache = crate::state::lock_unpoison(cache);
    if cache.len() >= 32 {
        cache.clear();
    }
    cache.insert(key, hash.clone());
    Ok(hash)
}

#[cfg(not(windows))]
fn cached_file_sha256_lower(path: &Path) -> Result<String, String> {
    file_sha256_lower(path)
}

/// Stages verified script bytes into a fresh user-private directory and returns
/// `(staged_path, staged_sha256_hex)`. The hash is computed on the exact staged
/// file, so a source-file swap between checking and reading cannot slip through;
/// the elevated PowerShell process re-verifies this digest while holding an
/// open deny-write handle before executing it.
fn stage_elevated_script(stage_dir: &Path, source: &Path) -> Result<(PathBuf, String), String> {
    std::fs::create_dir(stage_dir).map_err(|error| {
        format!(
            "Failed to create script staging directory {}: {error}",
            stage_dir.display()
        )
    })?;
    let protected = protected_apo_dir().join("endpoint-manager.ps1");
    let protected_bytes = file_sha256_lower(&protected)
        .ok()
        .filter(|hash| {
            cfg!(debug_assertions)
                || (!EMBEDDED_APO_SCRIPT_SHA256.is_empty()
                    && hash.eq_ignore_ascii_case(EMBEDDED_APO_SCRIPT_SHA256))
        })
        .and_then(|_| std::fs::read(&protected).ok());
    let bytes = match protected_bytes {
        Some(bytes) => bytes,
        None => std::fs::read(source).map_err(|error| {
            format!(
                "Failed to read endpoint manager script {}: {error}",
                source.display()
            )
        })?,
    };
    let staged_path = stage_dir.join("endpoint-manager.ps1");
    std::fs::write(&staged_path, &bytes)
        .map_err(|error| format!("Failed to write staged endpoint manager script: {error}"))?;
    let staged_hash = file_sha256_lower(&staged_path)?;
    if !cfg!(debug_assertions)
        && (EMBEDDED_APO_SCRIPT_SHA256.is_empty()
            || !staged_hash.eq_ignore_ascii_case(EMBEDDED_APO_SCRIPT_SHA256))
    {
        return Err(
            "The staged AudioFlow endpoint manager script failed its embedded SHA-256 integrity check. Reinstall AudioFlow to repair the installation."
                .to_string(),
        );
    }
    Ok((staged_path, staged_hash))
}

struct ScriptStageGuard(PathBuf);

impl Drop for ScriptStageGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0.join("endpoint-manager.ps1"));
        let _ = std::fs::remove_dir(&self.0);
    }
}

/// Verifies the engine DLL against the digest embedded at build time. The
/// returned lower-case SHA-256 is forwarded to the elevated script, which
/// re-checks the copy placed in the protected ProgramData directory.
fn verify_engine_dll(dll: &Path) -> Result<String, String> {
    let actual = file_sha256_lower(dll)?;
    if cfg!(debug_assertions) {
        return Ok(actual);
    }
    if EMBEDDED_APO_DLL_SHA256.is_empty() {
        return Err(
            "This AudioFlow build has no embedded APO engine digest; reinstall AudioFlow."
                .to_string(),
        );
    }
    if !actual.eq_ignore_ascii_case(EMBEDDED_APO_DLL_SHA256) {
        return Err(format!(
            "The AudioFlow DSP engine failed its integrity check (expected {}, got {actual}). Reinstall AudioFlow to repair the installation.",
            EMBEDDED_APO_DLL_SHA256
        ));
    }
    Ok(actual)
}

fn engine_dll_path_in_dir(dir: &Path, version: &str) -> Option<PathBuf> {
    let current = dir.join(format!("AudioFlowApo-{version}.dll"));
    if current.is_file() {
        return Some(current);
    }
    let legacy = dir.join("AudioFlowApo.dll");
    legacy.is_file().then_some(legacy)
}

/// Resolves the APO DLL to register/repair with: the exact versioned DLL the
/// installer placed beside the exe, then the legacy unversioned name, then the
/// source-tree build for `cargo run`.
fn engine_dll_path() -> Option<PathBuf> {
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        if let Some(path) = engine_dll_path_in_dir(&dir, crate::APP_VERSION) {
            return Some(path);
        }
    }
    resource_path("AudioFlowApo.dll", r"target\dist\AudioFlowApo.dll")
}

fn quote_windows_parameter(value: &str) -> String {
    if !value.is_empty()
        && !value
            .chars()
            .any(|character| character == '"' || character.is_whitespace())
    {
        return value.to_string();
    }

    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    let mut backslashes = 0usize;
    for character in value.chars() {
        match character {
            '\\' => backslashes += 1,
            '"' => {
                quoted.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                quoted.push('"');
                backslashes = 0;
            }
            _ => {
                quoted.extend(std::iter::repeat_n('\\', backslashes));
                quoted.push(character);
                backslashes = 0;
            }
        }
    }
    quoted.extend(std::iter::repeat_n('\\', backslashes * 2));
    quoted.push('"');
    quoted
}

fn powershell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn is_powershell_switch(argument: &str) -> bool {
    argument.strip_prefix('-').is_some_and(|name| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

#[cfg(test)]
fn build_powershell_invocation(script: &Path, arguments: &[String], log_path: &Path) -> String {
    build_powershell_invocation_checked(script, arguments, log_path, None)
}

fn build_powershell_invocation_checked(
    script: &Path,
    arguments: &[String],
    log_path: &Path,
    expected_sha256: Option<&str>,
) -> String {
    let log = powershell_quote(&log_path.display().to_string());
    let script_expr = powershell_quote(&script.display().to_string());
    let mut invoke_args = String::new();
    for argument in arguments {
        invoke_args.push(' ');
        if is_powershell_switch(argument) {
            // Parameter names and switches must stay bare; quoting them makes
            // PowerShell treat them as positional values and skip the script.
            invoke_args.push_str(argument);
        } else {
            invoke_args.push_str(&powershell_quote(argument));
        }
    }
    if let Some(hash) = expected_sha256 {
        // Hold a FileStream open with FileShare::Read (no write/delete sharing)
        // from hashing until script execution finishes: nobody can swap the
        // file between hash verification and execution.
        let expected = powershell_quote(&hash.to_ascii_lowercase());
        return format!(
            "$ErrorActionPreference = 'Stop'; $fs = $null; $code = 1; try {{ \
             $fs = [System.IO.File]::Open({script_expr}, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::Read); \
             $ms = New-Object System.IO.MemoryStream; try {{ $fs.CopyTo($ms); $bytes = $ms.ToArray() }} finally {{ $ms.Dispose() }}; \
             $sha = [System.Security.Cryptography.SHA256]::Create(); try {{ $h = ([System.BitConverter]::ToString($sha.ComputeHash($bytes))).Replace('-', '').ToLowerInvariant() }} finally {{ $sha.Dispose() }}; \
             if ($h -ne {expected}) {{ throw 'AudioFlow script integrity check failed after elevation' }}; \
             & {script_expr}{invoke_args} *>&1 | Out-File -LiteralPath {log} -Encoding utf8; $code = $LASTEXITCODE \
             }} catch {{ ($_ | Out-String) | Out-File -LiteralPath {log} -Encoding utf8 -Append; $code = 1 \
             }} finally {{ if ($null -ne $fs) {{ $fs.Dispose() }} }}; exit $code"
        );
    }
    let mut invocation = format!("$ErrorActionPreference = 'Stop'; try {{ & {script_expr}{invoke_args}");
    invocation.push_str(&format!(
        " *>&1 | Out-File -LiteralPath {log} -Encoding utf8 }} catch {{ ($_ | Out-String) | Out-File -LiteralPath {log} -Encoding utf8 -Append; exit 1 }}; exit $LASTEXITCODE"
    ));
    invocation
}

#[cfg(windows)]
fn run_elevated_script(script: &Path, arguments: &[String]) -> Result<u32, String> {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_CANCELLED, WAIT_TIMEOUT,
    };
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, GetProcessId, TerminateProcess, WaitForSingleObject,
    };
    use windows::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

    const ELEVATED_TIMEOUT_MS: u32 = 120_000;

    let system_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let powershell = system_root
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    static ELEVATED_LOG_SEQUENCE: AtomicU64 = AtomicU64::new(0);
    // The elevated helper truncates and writes this file, so its name must not
    // be predictable: the user-writable temp directory could otherwise contain
    // a pre-planted file/hardlink that the admin token writes through.
    let nonce = {
        use std::hash::{BuildHasher, Hasher};
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u32(std::process::id());
        hasher.write_u64(ELEVATED_LOG_SEQUENCE.fetch_add(1, Ordering::Relaxed));
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0),
        );
        hasher.finish()
    };
    let log_path = std::env::temp_dir().join(format!(
        "audioflow-apo-endpoint-{}-{nonce:016x}.log",
        std::process::id()
    ));
    // Never hand the elevated PowerShell a user-writable install-tree script
    // path directly: stage verified bytes into a fresh private temp folder and
    // let the elevated process re-verify the hash under a file lock.
    let stage_dir = std::env::temp_dir().join(format!(
        "audioflow-apo-script-{}-{nonce:016x}",
        std::process::id()
    ));
    let _stage_guard = ScriptStageGuard(stage_dir.clone());
    let (staged_script, staged_hash) = stage_elevated_script(&stage_dir, script)?;
    let invocation =
        build_powershell_invocation_checked(&staged_script, arguments, &log_path, Some(&staged_hash));

    let parameter_values = [
        "-NoProfile".to_string(),
        "-ExecutionPolicy".to_string(),
        "Bypass".to_string(),
        "-WindowStyle".to_string(),
        "Hidden".to_string(),
        "-Command".to_string(),
        invocation,
    ];
    let parameters = parameter_values
        .iter()
        .map(|value| quote_windows_parameter(value))
        .collect::<Vec<_>>()
        .join(" ");
    let wide = |value: &str| {
        value
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>()
    };
    let powershell_w = wide(&powershell.display().to_string());
    let parameters_w = wide(&parameters);
    let mut execute_info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(powershell_w.as_ptr()),
        lpParameters: PCWSTR(parameters_w.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };

    if let Err(error) = unsafe { ShellExecuteExW(&mut execute_info) } {
        let code = unsafe { GetLastError() };
        let _ = std::fs::remove_file(&log_path);
        if code == ERROR_CANCELLED {
            return Err("AudioFlow DSP installation was cancelled.".to_string());
        }
        let message = format!(
            "Failed to start elevated APO endpoint manager: {error} (Win32 {})",
            code.0
        );
        crate::logger::record("ERROR", "native_apo", &message);
        return Err(message);
    }

    let mut exit_code = 1u32;
    let mut timed_out = false;
    if !execute_info.hProcess.is_invalid() {
        let wait = unsafe { WaitForSingleObject(execute_info.hProcess, ELEVATED_TIMEOUT_MS) };
        if wait == WAIT_TIMEOUT {
            timed_out = true;
            let pid = unsafe { GetProcessId(execute_info.hProcess) };
            if pid != 0 {
                use std::os::windows::process::CommandExt;
                use std::process::Stdio;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                let _ = Command::new("taskkill.exe")
                    .args(["/F", "/T", "/PID", &pid.to_string()])
                    .creation_flags(CREATE_NO_WINDOW)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            unsafe {
                let _ = TerminateProcess(execute_info.hProcess, 1);
                let _ = WaitForSingleObject(execute_info.hProcess, 5_000);
            }
        }
        unsafe {
            let _ = GetExitCodeProcess(execute_info.hProcess, &mut exit_code);
            let _ = CloseHandle(execute_info.hProcess);
        }
    }
    let detail = std::fs::read_to_string(&log_path)
        .unwrap_or_default()
        .trim_start_matches('\u{feff}')
        .trim()
        .to_string();
    let _ = std::fs::remove_file(&log_path);
    if timed_out {
        let detail = if detail.is_empty() {
            "No endpoint-manager output was captured.".to_string()
        } else {
            detail
        };
        let message = format!(
            "AudioFlow DSP endpoint manager timed out after {} seconds: {detail}",
            ELEVATED_TIMEOUT_MS / 1000
        );
        crate::logger::record("ERROR", "native_apo", &message);
        return Err(message);
    }
    if exit_code == 0 || exit_code == 3010 {
        Ok(exit_code)
    } else {
        let detail = if detail.is_empty() {
            "No endpoint-manager output was captured.".to_string()
        } else {
            detail
        };
        let message = format!(
            "AudioFlow DSP endpoint manager failed with exit code {exit_code}: {detail}"
        );
        crate::logger::record("ERROR", "native_apo", &message);
        Err(message)
    }
}

#[cfg(not(windows))]
fn run_elevated_script(_script: &Path, _arguments: &[String]) -> Result<u32, String> {
    Err("AudioFlow APO endpoint management is only available on Windows.".to_string())
}

pub fn disable_legacy_background_host() {
    let Some(host) = resource_path(
        "audioflow-apo-host.exe",
        r"target\dist\audioflow-apo-host.exe",
    ) else {
        return;
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Stdio;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // The legacy host is a console executable. Without CREATE_NO_WINDOW a
        // GUI launch allocates a console and flashes a command window.
        let _ = Command::new(host)
            .arg("--uninstall-startup")
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new(host).arg("--uninstall-startup").status();
    }
}

/// Plays a short silent WASAPI stream on the endpoint so Windows loads the
/// configured APO chain and audiodg starts writing fresh runtime diagnostics.
pub fn activate_endpoint_silent(endpoint_id: &str) -> Result<(), String> {
    let host = resource_path(
        "audioflow-apo-host.exe",
        r"target\dist\audioflow-apo-host.exe",
    )
    .ok_or_else(|| "AudioFlow APO probe helper is not installed".to_string())?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Stdio;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut child = Command::new(host)
            .args(["--probe-endpoint", endpoint_id])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("Failed to start silent endpoint activation: {error}"))?;
        let started = std::time::Instant::now();
        let timeout = std::time::Duration::from_secs(15);
        let deadline = started.checked_add(timeout);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    return if status.success() {
                        Ok(())
                    } else {
                        Err(format!(
                            "Silent endpoint activation failed with exit code {:?}",
                            status.code()
                        ))
                    };
                }
                Ok(None) => {
                    let timed_out = deadline
                        .map(|deadline| std::time::Instant::now() >= deadline)
                        .unwrap_or_else(|| started.elapsed() >= timeout);
                    if timed_out {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err("Silent endpoint activation timed out".to_string());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "Failed to wait for silent endpoint activation: {error}"
                    ));
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (host, endpoint_id);
        Err("Silent endpoint activation is only available on Windows".to_string())
    }
}

/// Re-registers the packaged APO DLL after an app update so endpoints that are
/// still bound to the AudioFlow CLSID load the new engine instead of the old
/// content-addressed DLL under `%ProgramData%\AudioFlow\APO`.
pub fn refresh_engine_after_update() -> Result<(), String> {
    let script = resource_path(
        r"native\endpoint-manager.ps1",
        r"native\audioflow-apo-probe\endpoint-manager.ps1",
    )
    .ok_or_else(|| "AudioFlow APO endpoint manager is not installed".to_string())?;
    let dll = engine_dll_path()
        .ok_or_else(|| "AudioFlow APO engine DLL is not installed".to_string())?;
    let dll_sha256 = verify_engine_dll(&dll)?;
    let arguments = vec![
        "-Action".to_string(),
        "RefreshEngine".to_string(),
        "-DllPath".to_string(),
        dll.display().to_string(),
        "-ExpectedDllSha256".to_string(),
        dll_sha256,
        "-RestartAudio".to_string(),
    ];
    let exit_code = run_elevated_script(&script, &arguments)?;
    crate::logger::record(
        "INFO",
        "native_apo",
        &format!("endpoint manager action RefreshEngine completed (exit {exit_code})"),
    );
    Ok(())
}

pub fn uninstall_engine() -> Result<(), String> {
    let script = resource_path(
        r"native\endpoint-manager.ps1",
        r"native\audioflow-apo-probe\endpoint-manager.ps1",
    )
    .ok_or_else(|| "AudioFlow APO endpoint manager is not installed".to_string())?;
    run_elevated_script(
        &script,
        &[
            "-Action".to_string(),
            "UninstallEngine".to_string(),
            "-RestartAudio".to_string(),
        ],
    )?;
    disable_legacy_background_host();
    Ok(())
}

pub fn manage_endpoint(endpoint_id: &str, action: &str) -> Result<(), String> {
    let guid = soft_eq::extract_endpoint_guid(endpoint_id)
        .ok_or_else(|| "Unable to extract endpoint GUID".to_string())?;
    let script = resource_path(
        r"native\endpoint-manager.ps1",
        r"native\audioflow-apo-probe\endpoint-manager.ps1",
    )
    .ok_or_else(|| "AudioFlow APO endpoint manager is not installed".to_string())?;
    let script_action = match action {
        "Install" | "DisableOriginal" => "InstallBest",
        "Restore" => "Restore",
        _ => action,
    };
    let mut arguments = vec![
        "-Action".to_string(),
        script_action.to_string(),
        "-EndpointGuid".to_string(),
        guid.clone(),
    ];
    if !matches!(action, "Restore") {
        let dll = engine_dll_path()
            .ok_or_else(|| "AudioFlow APO engine DLL is not installed".to_string())?;
        let dll_sha256 = verify_engine_dll(&dll)?;
        let host = resource_path(
            "audioflow-apo-host.exe",
            r"target\dist\audioflow-apo-host.exe",
        )
        .ok_or_else(|| "AudioFlow APO probe helper is not installed".to_string())?;
        arguments.extend([
            "-DllPath".to_string(),
            dll.display().to_string(),
            "-ExpectedDllSha256".to_string(),
            dll_sha256,
            "-ProbePath".to_string(),
            host.display().to_string(),
            "-AllowOriginalWrap".to_string(),
        ]);
        arguments.extend([
            "-SetOriginalChild".to_string(),
            if action == "DisableOriginal" {
                "Disable".to_string()
            } else {
                // Preserve an existing repair preference; a fresh bind still
                // enables the original child APO by default.
                "Keep".to_string()
            },
        ]);
        arguments.push("-RestartAudio".to_string());
    } else if action == "Restore" {
        arguments.push("-RestartAudio".to_string());
        arguments.push("-Force".to_string());
    }
    let exit_code = run_elevated_script(&script, &arguments)?;
    crate::logger::record(
        "INFO",
        "native_apo",
        &format!(
            "endpoint manager action {script_action} completed for {guid} (exit {exit_code})"
        ),
    );
    if exit_code == 3010 {
        return Err(
            "AudioFlow DSP is installed but activation could not be verified yet. Because the APO is not signed, a Windows audio-protection compatibility switch was enabled and needs a restart. Restart Windows, then click Repair (the device shows Setup pending) to finish verification. Restoring this endpoint or uninstalling AudioFlow restores the original switch value."
                .to_string(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::FilterType;
    use crate::model::DEFAULT_BAND_FREQS;

    #[test]
    fn engine_dll_selection_uses_only_the_exact_packaged_version() {
        let dir = std::env::temp_dir().join(format!(
            "audioflow-apo-dll-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        for name in [
            "AudioFlowApo-0.6.6.dll",
            "AudioFlowApo-0.10.0.dll",
            "AudioFlowApo-0.10.0-rc1.dll",
            "AudioFlowApo.dll",
            "Unrelated.dll",
        ] {
            std::fs::write(dir.join(name), b"x").expect("write dll stub");
        }
        // A maliciously dropped "newer" DLL must never be selected; only the
        // exact packaged version (or legacy name) is eligible and is still
        // verified against the embedded digest before use.
        assert_eq!(
            engine_dll_path_in_dir(&dir, "9.9.9")
                .and_then(|path| path.file_name().map(|name| name.to_os_string())),
            Some("AudioFlowApo.dll".into())
        );
        assert_eq!(
            engine_dll_path_in_dir(&dir, "0.6.6")
                .and_then(|path| path.file_name().map(|name| name.to_os_string())),
            Some("AudioFlowApo-0.6.6.dll".into())
        );
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn entry_conversion_preserves_dual_channel_values() {
        let mut left = soft_eq::default_soft_eq_bands();
        let mut right = soft_eq::default_soft_eq_bands();
        left[0].gain = 3.5;
        left[0].q = 2.0;
        right[1].filter_type = FilterType::HSQ;
        right[1].gain = -4.0;
        let entry = SoftEqEntry {
            device_name: "test".to_string(),
            endpoint_guid: "{11111111-1111-1111-1111-111111111111}".to_string(),
            enabled: true,
            global_gain_db: -1.5,
            bands: left,
            dual_channel_peq: true,
            bands_right: right,
            extras: crate::model::SoftDspExtras::default(),
        };

        let data = shared_data(&entry, 0.75);
        assert_eq!(data.enabled, 1);
        assert_eq!(data.dual_channel, 1);
        assert_eq!(data.global_gain_db, -1.5);
        assert_eq!(data.left[0].gain_db, 3.5);
        assert_eq!(data.left[0].q, 2.0);
        assert_eq!(data.right[1].filter_type, 2);
        assert_eq!(data.right[1].gain_db, -4.0);
        assert_eq!(data.left[9].frequency_hz, DEFAULT_BAND_FREQS[9] as f64);
    }

    #[test]
    #[cfg(windows)]
    fn shared_state_directories_get_hardened_acl() {
        let base = std::env::temp_dir().join(format!(
            "audioflow-acl-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let root = base.join("AudioFlow").join("Apo");
        std::fs::create_dir_all(root.join("snapshots")).expect("create temp dirs");
        ensure_shared_state_dirs(&root).expect("harden temp dirs");
        // The current user keeps write access so publishing still works.
        std::fs::write(root.join("snapshots").join("probe.bin"), b"x").expect("write snapshot");
        std::fs::remove_file(root.join("snapshots").join("probe.bin")).expect("remove snapshot");
        std::fs::remove_dir_all(&base).expect("cleanup temp dirs");
    }

    #[test]
    fn elevated_invocation_keeps_parameter_names_unquoted() {
        let invocation = build_powershell_invocation(
            Path::new(r"C:\Program Files\AudioFlow\endpoint-manager.ps1"),
            &[
                "-Action".to_string(),
                "Restore".to_string(),
                "-EndpointGuid".to_string(),
                "{11111111-1111-1111-1111-111111111111}".to_string(),
                "-RestartAudio".to_string(),
            ],
            Path::new(r"C:\Temp\log file.log"),
        );
        assert!(invocation.contains("$ErrorActionPreference = 'Stop'"));
        assert!(invocation.contains(r"& 'C:\Program Files\AudioFlow\endpoint-manager.ps1'"));
        assert!(invocation.contains(
            " -Action 'Restore' -EndpointGuid '{11111111-1111-1111-1111-111111111111}' -RestartAudio "
        ));
        assert!(invocation.contains("catch {"));
        assert!(invocation.contains("-Encoding utf8"));
        assert!(!invocation.contains("unicode"));
    }

    #[test]
    fn elevated_checked_invocation_rehashes_under_open_file_lock() {
        let invocation = build_powershell_invocation_checked(
            Path::new(r"C:\Temp\private\endpoint-manager.ps1"),
            &["-Action".to_string(), "Restore".to_string()],
            Path::new(r"C:\Temp\log.log"),
            Some("ABCDEF012345"),
        );
        assert!(invocation.contains("[System.IO.FileShare]::Read"));
        assert!(invocation.contains("ComputeHash($bytes)"));
        assert!(invocation.contains("'abcdef012345'"));
        assert!(invocation.contains("& 'C:\\Temp\\private\\endpoint-manager.ps1' -Action 'Restore'"));
        assert!(invocation.contains("$fs.Dispose()"));
        assert!(invocation.contains("exit $code"));
    }

    #[test]
    fn windows_parameters_are_quoted_for_shell_execute() {
        assert_eq!(quote_windows_parameter("simple"), "simple");
        assert_eq!(
            quote_windows_parameter(r"C:\Program Files\AudioFlow\endpoint.ps1"),
            r#""C:\Program Files\AudioFlow\endpoint.ps1""#
        );
        assert_eq!(quote_windows_parameter(r#"say"hi"#), r#""say\"hi""#);
        assert_eq!(
            quote_windows_parameter(r"C:\path with space\"),
            r#""C:\path with space\\""#
        );
    }

    #[test]
    fn endpoint_manager_script_never_uses_destructive_new_item_force_on_registry_keys() {
        let script = include_str!("../../../native/audioflow-apo-probe/endpoint-manager.ps1");
        assert!(
            script.contains("function Ensure-RegistryKey"),
            "endpoint-manager.ps1 must define Ensure-RegistryKey"
        );
        for line in script.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('#') {
                continue;
            }
            if trimmed.contains("New-Item ")
                && !trimmed.contains("-ItemType Directory")
                && trimmed.contains("-Force")
            {
                panic!(
                    "Destructive `New-Item -Force` on registry key found in endpoint-manager.ps1: {trimmed}"
                );
            }
        }
    }

    #[test]
    fn refresh_trigger_requires_mismatch_bindings_and_no_prior_attempt() {
        let key = refresh_attempt_key("AABB", "CCDD");
        assert_eq!(key, format!("{}|aabb|ccdd", crate::APP_VERSION));
        assert!(should_trigger_engine_refresh(false, true, None, &key));
        assert!(!should_trigger_engine_refresh(true, true, None, &key));
        assert!(!should_trigger_engine_refresh(false, false, None, &key));
        assert!(!should_trigger_engine_refresh(
            false,
            true,
            Some(&key),
            &key
        ));
        assert!(should_trigger_engine_refresh(
            false,
            true,
            Some("older-attempt"),
            &key
        ));
    }

    #[test]
    fn endpoint_manager_exposes_orphan_cleanup_and_refresh_actions() {
        let script = include_str!("../../../native/audioflow-apo-probe/endpoint-manager.ps1");
        assert!(script.contains("function Get-AudioFlowBoundEndpoints"));
        assert!(script.contains("function Remove-AudioFlowSlotsVerified"));
        assert!(script.contains("function Remove-AllAudioFlowBindings"));
        assert!(script.contains("\"RefreshEngine\""));
        assert!(script.contains("if ($Action -eq \"RefreshEngine\")"));
    }

    #[test]
    fn heartbeat_boot_session_stays_active_when_idle_and_resets_after_reboot() {
        let boot = 1_798_577_661_u64;
        let now = boot + 7_200; // 2 hours after boot
        // Obvious future timestamps are rejected, small clock skew is tolerated.
        let future_tol = audioflow_apo_protocol::HEARTBEAT_FUTURE_TOLERANCE_SECS;
        assert!(heartbeat_valid_for_boot(
            Some(now + future_tol),
            now,
            7_200
        ));
        assert!(!heartbeat_valid_for_boot(
            Some(now + future_tol + 1),
            now,
            7_200
        ));
        // Heartbeat written 10 minutes ago (well beyond HEARTBEAT_STALE_SECS = 15)
        // must remain valid while the endpoint is idle in the same boot session.
        assert!(heartbeat_valid_for_boot(Some(now - 600), now, 7_200));
        // Exact boot timestamp and minor rounding jitter stay valid.
        assert!(heartbeat_valid_for_boot(Some(boot), now, 7_200));
        assert!(heartbeat_valid_for_boot(
            Some(boot - BOOT_HEARTBEAT_JITTER_SECS),
            now,
            7_200
        ));
        // Heartbeat from a previous boot before the reboot is rejected.
        assert!(!heartbeat_valid_for_boot(
            Some(boot - BOOT_HEARTBEAT_JITTER_SECS - 1),
            now,
            7_200
        ));
        assert!(!heartbeat_valid_for_boot(Some(boot - 3_600), now, 7_200));
        assert!(!heartbeat_valid_for_boot(Some(0), now, 7_200));
        assert!(!heartbeat_valid_for_boot(None, now, 7_200));
    }

    #[test]
    fn heartbeat_freshness_rejects_stale_and_far_future_timestamps() {
        let now = 1_800_000_000_u64;
        assert!(heartbeat_fresh(Some(now), now));
        assert!(heartbeat_fresh(
            Some(now - audioflow_apo_protocol::HEARTBEAT_STALE_SECS),
            now
        ));
        assert!(!heartbeat_fresh(
            Some(now - audioflow_apo_protocol::HEARTBEAT_STALE_SECS - 1),
            now
        ));
        let future_tol = audioflow_apo_protocol::HEARTBEAT_FUTURE_TOLERANCE_SECS;
        assert!(heartbeat_fresh(Some(now + future_tol), now));
        assert!(!heartbeat_fresh(
            Some(now + future_tol + 1),
            now
        ));
        assert!(!heartbeat_fresh(None, now));
    }

    #[test]
    fn convolver_ir_bounded_read_rejects_oversized_and_directory_paths() {
        let base = std::env::temp_dir().join(format!(
            "audioflow-ir-bounded-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&base).expect("create temp dir");
        let ok_path = base.join("small.wav");
        std::fs::write(&ok_path, b"RIFF").expect("write small file");
        assert_eq!(read_ir_file_bounded(&ok_path).expect("read small"), b"RIFF");
        assert!(read_ir_file_bounded(&base).is_err());

        let big_path = base.join("big.wav");
        let big = std::fs::File::create(&big_path).expect("create big file");
        big.set_len(audioflow_dsp::convolver::MAX_IR_BYTES as u64 + 1)
            .expect("set big length");
        drop(big);
        assert!(read_ir_file_bounded(&big_path).is_err());
        std::fs::remove_dir_all(base).expect("cleanup");
    }

    #[test]
    #[cfg(windows)]
    fn protected_apo_dir_prefix_matching_is_case_insensitive_and_bounded() {
        let valid = protected_apo_dir()
            .join("AudioFlowApo-2c95901d5bf0dbba.dll")
            .to_string_lossy()
            .to_ascii_lowercase();
        assert!(is_under_protected_apo_dir(&valid));
        let sibling = format!("{}2\\AudioFlowApo.dll", protected_apo_dir().display());
        assert!(!is_under_protected_apo_dir(&sibling));
    }
}
