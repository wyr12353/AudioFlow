use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use audioflow_apo_protocol::{SharedBand, SharedEqData, SharedEqSnapshot, MAX_BANDS};

use crate::model::FilterType;
use crate::model::{SoftEqDeviceStatus, SoftEqEngineStatus};
use crate::soft_eq::{self, SoftEqEntry};

const APO_CLSID: &str = "{92d74466-9ce1-4a7d-a05a-40732cb1898f}";
const MFX_VALUE: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},6";
const GFX_VALUE: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},2";
const LFX_VALUE: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},1";
const SFX_VALUE: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},5";
const EFX_VALUE: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},7";
const ENHANCEMENTS_VALUE: &str = "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5";

fn shared_state_dir() -> PathBuf {
    std::env::var_os("PUBLIC")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Users\Public"))
        .join("Documents")
        .join("AudioFlow")
        .join("Apo")
}

fn filter_type_code(filter_type: FilterType) -> u32 {
    match filter_type {
        FilterType::PK => 0,
        FilterType::LSQ => 1,
        FilterType::HSQ => 2,
        FilterType::LP => 3,
        FilterType::HP => 4,
    }
}

fn shared_data(entry: &SoftEqEntry) -> SharedEqData {
    let mut data = SharedEqData {
        enabled: u32::from(entry.enabled),
        dual_channel: u32::from(entry.dual_channel_peq),
        global_gain_db: entry.global_gain_db as f64,
        ..SharedEqData::default()
    };
    let left = soft_eq::normalize_bands(&entry.bands);
    let right = if entry.dual_channel_peq {
        soft_eq::normalize_bands(&entry.bands_right)
    } else {
        soft_eq::normalize_bands(&entry.bands)
    };

    for (index, band) in left.iter().enumerate().take(MAX_BANDS) {
        data.left[index] = SharedBand {
            filter_type: filter_type_code(band.filter_type),
            enabled: u32::from(band.enabled),
            frequency_hz: band.freq as f64,
            gain_db: band.gain as f64,
            q: band.q as f64,
        };
    }
    for (index, band) in right.iter().enumerate().take(MAX_BANDS) {
        data.right[index] = SharedBand {
            filter_type: filter_type_code(band.filter_type),
            enabled: u32::from(band.enabled),
            frequency_hz: band.freq as f64,
            gain_db: band.gain as f64,
            q: band.q as f64,
        };
    }
    data
}

fn compact_endpoint_guid(endpoint_guid: &str) -> Option<String> {
    let compact = endpoint_guid
        .chars()
        .filter(|character| character.is_ascii_hexdigit())
        .flat_map(char::to_lowercase)
        .collect::<String>();
    (compact.len() == 32).then_some(compact)
}

fn snapshot_path(endpoint_guid: &str) -> Option<PathBuf> {
    compact_endpoint_guid(endpoint_guid).map(|compact| {
        shared_state_dir()
            .join("snapshots")
            .join(format!("{compact}.bin"))
    })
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

fn publish_snapshot(endpoint_guid: &str, data: SharedEqData) -> Result<(), String> {
    let path = snapshot_path(endpoint_guid)
        .ok_or_else(|| "invalid AudioFlow DSP endpoint GUID".to_string())?;
    let snapshot = SharedEqSnapshot::new(snapshot_generation(), data);
    crate::storage::write_bytes_atomic_volatile(&path, &snapshot.as_bytes())
}

pub fn publish_preview(entry: &SoftEqEntry) -> Result<(), String> {
    publish_snapshot(&entry.endpoint_guid, shared_data(entry))
}

pub fn publish_store(store: &HashMap<String, SoftEqEntry>) -> Result<(), String> {
    let mut first_error = None;
    let mut active = HashSet::with_capacity(store.len());
    for entry in store.values() {
        if let Some(compact) = compact_endpoint_guid(&entry.endpoint_guid) {
            active.insert(compact);
        }
        if let Err(error) = publish_preview(entry) {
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
            let snapshot = SharedEqSnapshot::new(snapshot_generation(), SharedEqData::default());
            if let Err(error) =
                crate::storage::write_bytes_atomic_volatile(&path, &snapshot.as_bytes())
            {
                first_error.get_or_insert(error);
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

pub fn registered_dll_path() -> Option<String> {
    #[cfg(windows)]
    {
        let subkey = format!("SOFTWARE\\Classes\\CLSID\\{APO_CLSID}\\InprocServer32");
        registry_string(&subkey, None).filter(|path| std::path::Path::new(path).is_file())
    }
    #[cfg(not(windows))]
    {
        None
    }
}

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
    let (runtime_active, child_apo_ok) = {
        let compact = guid
            .chars()
            .filter(|character| character.is_ascii_hexdigit())
            .flat_map(char::to_lowercase)
            .collect::<String>();
        let runtime_key = "SOFTWARE\\AudioFlow\\ApoProbe\\Runtime";
        let engine_ready =
            registry_dword(runtime_key, &format!("Endpoint.{compact}.EngineReady")) == Some(1);
        let runtime_active = endpoint_enabled && engine_ready;
        let child_apo_ok = registry_dword(runtime_key, &format!("Endpoint.{compact}.ChildOk"))
            .map(|value| value != 0);
        (runtime_active, child_apo_ok)
    };
    #[cfg(not(windows))]
    let (runtime_active, child_apo_ok) = (false, None);

    let eq_enabled = snapshot_path(&guid)
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| SharedEqSnapshot::from_bytes(&bytes))
        .map(|snapshot| snapshot.data.enabled != 0)
        .unwrap_or(true);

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

const APO_DLL_STEM: &str = "AudioFlowApo";

/// Parses `AudioFlowApo-<major>.<minor>.<patch>[-prerelease].dll` into a
/// comparable key; a final release outranks a pre-release of the same version.
/// The unversioned legacy name returns `None`.
fn engine_version_key(stem: &str) -> Option<(Vec<u64>, bool)> {
    let version = stem.strip_prefix(APO_DLL_STEM)?.strip_prefix('-')?;
    let is_release = !version.contains('-') && !version.contains('+');
    let numeric = version.split(['-', '+']).next()?;
    let parts = numeric
        .split('.')
        .map(|part| part.parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;
    (!parts.is_empty()).then_some((parts, is_release))
}

fn newest_versioned_dll(dir: &Path) -> Option<PathBuf> {
    let mut best: Option<((Vec<u64>, bool), PathBuf)> = None;
    for entry in std::fs::read_dir(dir).ok()? {
        let path = entry.ok()?.path();
        if !path.is_file() || path.extension().and_then(|ext| ext.to_str()) != Some("dll") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let Some(key) = engine_version_key(stem) else {
            continue;
        };
        if best
            .as_ref()
            .is_none_or(|(best_key, _)| key > *best_key)
        {
            best = Some((key, path));
        }
    }
    best.map(|(_, path)| path)
}

/// Resolves the APO DLL to register/repair with: the newest versioned DLL the
/// installer placed beside the exe, then the legacy unversioned name, then the
/// source-tree build for `cargo run`.
fn engine_dll_path() -> Option<PathBuf> {
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        if let Some(path) = newest_versioned_dll(&dir) {
            return Some(path);
        }
        let legacy = dir.join("AudioFlowApo.dll");
        if legacy.is_file() {
            return Some(legacy);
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

fn build_powershell_invocation(script: &Path, arguments: &[String], log_path: &Path) -> String {
    let log = powershell_quote(&log_path.display().to_string());
    let mut invocation = format!(
        "$ErrorActionPreference = 'Stop'; try {{ & {}",
        powershell_quote(&script.display().to_string())
    );
    for argument in arguments {
        invocation.push(' ');
        if is_powershell_switch(argument) {
            // Parameter names and switches must stay bare; quoting them makes
            // PowerShell treat them as positional values and skip the script.
            invocation.push_str(argument);
        } else {
            invocation.push_str(&powershell_quote(argument));
        }
    }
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
    let invocation = build_powershell_invocation(script, arguments, &log_path);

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
        let status = Command::new(host)
            .args(["--probe-endpoint", endpoint_id])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|error| format!("Failed to start silent endpoint activation: {error}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!(
                "Silent endpoint activation failed with exit code {:?}",
                status.code()
            ))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (host, endpoint_id);
        Err("Silent endpoint activation is only available on Windows".to_string())
    }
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
        let host = resource_path(
            "audioflow-apo-host.exe",
            r"target\dist\audioflow-apo-host.exe",
        )
        .ok_or_else(|| "AudioFlow APO probe helper is not installed".to_string())?;
        arguments.extend([
            "-DllPath".to_string(),
            dll.display().to_string(),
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
    use crate::model::DEFAULT_BAND_FREQS;

    #[test]
    fn newest_versioned_engine_dll_is_selected() {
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
        let selected = newest_versioned_dll(&dir).expect("versioned dll");
        assert_eq!(
            selected.file_name().and_then(|name| name.to_str()),
            Some("AudioFlowApo-0.10.0.dll")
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
        };

        let data = shared_data(&entry);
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
}
