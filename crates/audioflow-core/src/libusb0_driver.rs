//! Built-in signed `libusb-win32` (v1.4.0.2) UpperFilter driver installer & uninstaller
//! for EP0 Vendor Control Transfer DAC-AMPs (Tanchjim ComTrue & Shanling/ONIX/EarFun A-Gen).
//!
//! Security & UX design:
//! - AudioFlow itself stays a standard non-elevated desktop app.
//! - The official Microsoft WHQL catalog (`libusb0.cat`) + EV-signed x64/ARM64 `libusb0.sys`,
//!   `libusb0.dll`, and `install-filter.exe` (LGPL v2.1, v1.4.0.2) are embedded directly
//!   into the binary (per target architecture) so offline installation works with zero external vendor software.
//! - When the user clicks "Install Built-in Driver" (or "Uninstall"), AudioFlow spawns
//!   itself once with `ShellExecuteExW("runas")` using `--install-libusb0-filter` /
//!   `--uninstall-libusb0-filter`.
//! - Both caller and elevated worker enforce a strict allowlist of verified EP0 DAC VID:PIDs
//!   so this helper can never attach a filter driver to keyboards, mice, storage, or arbitrary USB devices.
//! - The worker attaches the filter to the exact USB ContainerId/device instances of the
//!   selected playback endpoint (never a wildcard VID:PID that could hit devices sharing
//!   that PID, such as the Shanling XMOS `20B1:301F` family).

use std::path::{Path, PathBuf};

use crate::drivers::fiio_legacy::{match_ka5, match_ka5_name, FIIO_VID, PID_KA5};
use crate::drivers::shanling_agen::AGenModel;
use crate::drivers::tanchjim_luna::{
    match_luna_model, PID_LUNA, PID_LUNA_AT, PID_SPACE, TANCHJIM_COMTRUE_VID,
};
use crate::drivers::yunji_xuanrun::{
    match_xuanrun_model, XuanRunModel, PID_43198_PRO, PID_43198_ULTRA, PID_YOU_GOT_ME,
    YUNJI_XUANRUN_VID,
};
use crate::model::{UnifiedDevice, UsbPnpIdentity};

pub const CLI_INSTALL_ARG: &str = "--install-libusb0-filter";
pub const CLI_UNINSTALL_ARG: &str = "--uninstall-libusb0-filter";

#[cfg(all(windows, target_arch = "x86_64"))]
const LIBUSB0_SYS: &[u8] = include_bytes!("../assets/libusb0/x64/libusb0.sys");
#[cfg(all(windows, target_arch = "x86_64"))]
const LIBUSB0_DLL: &[u8] = include_bytes!("../assets/libusb0/x64/libusb0.dll");
#[cfg(all(windows, target_arch = "x86_64"))]
const INSTALL_FILTER_EXE: &[u8] = include_bytes!("../assets/libusb0/x64/install-filter.exe");

#[cfg(all(windows, target_arch = "aarch64"))]
const LIBUSB0_SYS: &[u8] = include_bytes!("../assets/libusb0/arm64/libusb0.sys");
#[cfg(all(windows, target_arch = "aarch64"))]
const LIBUSB0_DLL: &[u8] = include_bytes!("../assets/libusb0/arm64/libusb0.dll");
#[cfg(all(windows, target_arch = "aarch64"))]
const INSTALL_FILTER_EXE: &[u8] = include_bytes!("../assets/libusb0/arm64/install-filter.exe");

#[cfg(windows)]
const LIBUSB0_CAT: &[u8] = include_bytes!("../assets/libusb0/libusb0.cat");

/// Shared Shanling XMOS PID used by UA1s and several other unrelated USB devices.
const SHANLING_SHARED_VID_PID: (u16, u16) = (0x20B1, 0x301F);

/// Windows uses this synthetic ContainerId for devices that do not expose a unique one.
pub(crate) const NULL_CONTAINER_GUID: &str = "{00000000-0000-0000-ffff-ffffffffffff}";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ep0LibUsb0Candidate {
    pub vid: u16,
    pub pid: u16,
    pub display_name: &'static str,
    pub brand: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriverActionError {
    Canceled,
    Failed(String),
}

/// Hardcoded allowlist of verified ComTrue EP0 DAC-AMP USB IDs that require `libusb0` UpperFilter.
const ALLOWED_VID_PIDS: &[(u16, u16)] = &[
    // Tanchjim ComTrue
    (TANCHJIM_COMTRUE_VID, PID_SPACE),
    (TANCHJIM_COMTRUE_VID, PID_LUNA),
    (TANCHJIM_COMTRUE_VID, PID_LUNA_AT),
    // Shanling / ONIX / EarFun A-Gen
    (0x20B1, 0x302F), // UA1
    (0x20B1, 0x302E), // UA1 Pro
    (0x20B1, 0x303F), // UA2
    (0x20B1, 0x3027), // UA1 Plus
    (0x20B1, 0x3028), // UA2 Plus
    (0x20B1, 0x302B), // UA3
    (0x20B1, 0x3026), // UA4
    (0x20B1, 0x26B6), // UA4 alt PID
    (0x20B1, 0x302D), // UA5
    SHANLING_SHARED_VID_PID, // UA1s (shared XMOS PID; product name is verified before install)
    (0x26B6, 0x60C0), // ONIX Alpha XI1
    (0x2FC6, 0xF0C0), // EarFun UA100
    // Yunji XuanRun (ComTrue CT7601)
    (YUNJI_XUANRUN_VID, PID_YOU_GOT_ME),  // YUNJI You Got Me
    (YUNJI_XUANRUN_VID, PID_43198_PRO),   // YUNJI 43198 Pro
    (YUNJI_XUANRUN_VID, PID_43198_ULTRA), // YUNJI 43198 Ultra
    // FiiO ComTrue EP0 (KA5)
    (FIIO_VID, PID_KA5),
];

pub fn is_allowed_vid_pid(vid: u16, pid: u16) -> bool {
    ALLOWED_VID_PIDS.contains(&(vid, pid))
}

/// Matches a device to a known EP0 `libusb0`-backed DAC model by USB VID/PID (preferred)
/// or product-name fallback when Windows hasn't exposed VID/PID on the endpoint.
pub fn match_ep0_candidate(
    vid: Option<u16>,
    pid: Option<u16>,
    name: &str,
) -> Option<Ep0LibUsb0Candidate> {
    if let (Some(v), Some(p)) = (vid, pid) {
        return match_ep0_candidate_by_ids(v, p, name);
    }
    match_ep0_candidate_by_name(name)
}

fn match_ep0_candidate_by_ids(
    vid: u16,
    pid: u16,
    product: &str,
) -> Option<Ep0LibUsb0Candidate> {
    if let Some(model_name) = match_luna_model(vid, pid) {
        return Some(Ep0LibUsb0Candidate {
            vid,
            pid,
            display_name: model_name,
            brand: "Tanchjim",
        });
    }
    if let Some(agen) = AGenModel::match_device(vid, pid, Some(product)) {
        return Some(Ep0LibUsb0Candidate {
            vid,
            pid,
            display_name: agen.display_model(),
            brand: agen.default_manufacturer(),
        });
    }
    if let Some(model_name) = match_xuanrun_model(vid, pid) {
        return Some(Ep0LibUsb0Candidate {
            vid,
            pid,
            display_name: model_name,
            brand: "YUNJI",
        });
    }
    if match_ka5(vid, pid) {
        return Some(Ep0LibUsb0Candidate {
            vid,
            pid,
            display_name: "FiiO KA5",
            brand: "FiiO",
        });
    }
    None
}

fn match_ep0_candidate_by_name(name: &str) -> Option<Ep0LibUsb0Candidate> {
    // Name-based fallback for Tanchjim LUNA AT / LUNA / SPACE when endpoint metadata omitted VID/PID
    let u = name.to_ascii_uppercase();
    if u.contains("TANCHJIM") {
        if u.contains("LUNA") && !u.contains("LUNA II") && !u.contains("LUNA2") {
            let is_at = u.contains("LUNA AT") || u.contains("LUNA-AT") || u.contains("LUNA_AT");
            return Some(Ep0LibUsb0Candidate {
                vid: TANCHJIM_COMTRUE_VID,
                pid: if is_at { PID_LUNA_AT } else { PID_LUNA },
                display_name: if is_at {
                    "TANCHJIM-LUNA AT"
                } else {
                    "TANCHJIM-LUNA"
                },
                brand: "Tanchjim",
            });
        }
        if u.contains("SPACE")
            && !u.contains("SPACE II")
            && !u.contains("SPACE2")
            && !u.contains("SPACE PRO")
            && !u.contains("SPACE LITE")
        {
            return Some(Ep0LibUsb0Candidate {
                vid: TANCHJIM_COMTRUE_VID,
                pid: PID_SPACE,
                display_name: "TANCHJIM-SPACE",
                brand: "Tanchjim",
            });
        }
    }

    if let Some(agen) = AGenModel::match_device_name(name) {
        let (vid, pid) = agen.vid_pid();
        return Some(Ep0LibUsb0Candidate {
            vid,
            pid,
            display_name: agen.display_model(),
            brand: agen.default_manufacturer(),
        });
    }

    if let Some(xr) = XuanRunModel::match_device_name(name) {
        let (vid, pid) = xr.vid_pid();
        return Some(Ep0LibUsb0Candidate {
            vid,
            pid,
            display_name: xr.display_model(),
            brand: "YUNJI",
        });
    }

    if match_ka5_name(name) {
        return Some(Ep0LibUsb0Candidate {
            vid: FIIO_VID,
            pid: PID_KA5,
            display_name: "FiiO KA5",
            brand: "FiiO",
        });
    }

    None
}

/// Picks the EP0 candidate for a playback endpoint using its hardware IDs (or ContainerId-backed
/// PnP identity) and both the display name and PnP product name.
fn ep0_candidate_for_device(dev: &UnifiedDevice) -> Option<Ep0LibUsb0Candidate> {
    let ids = dev
        .vid
        .zip(dev.pid)
        .or_else(|| dev.usb_pnp.as_ref().map(|pnp| (pnp.vid, pnp.pid)));
    let mut names: Vec<&str> = Vec::with_capacity(3);
    names.push(dev.name.as_str());
    if let Some(product) = dev.product.as_deref() {
        if !names.contains(&product) {
            names.push(product);
        }
    }
    if let Some(product) = dev.usb_pnp.as_ref().and_then(|pnp| pnp.product.as_deref()) {
        if !names.contains(&product) {
            names.push(product);
        }
    }
    let (vid, pid) = match ids {
        Some((v, p)) => (Some(v), Some(p)),
        None => (None, None),
    };
    names
        .into_iter()
        .find_map(|name| match_ep0_candidate(vid, pid, name))
}

/// Returns `Some(candidate)` when `dev` is a known EP0 DAC that currently has NO active
/// hardware driver (i.e. missing the `libusb0` UpperFilter).
pub fn needs_libusb0_guide(dev: &UnifiedDevice) -> Option<Ep0LibUsb0Candidate> {
    if dev.capabilities.as_ref().is_some_and(|c| !c.is_software_eq) {
        return None;
    }
    ep0_candidate_for_device(dev)
}

/// Returns `Some(candidate)` when `dev` is currently driven by one of our `libusb0` EP0 drivers
/// (`tanchjim_luna`, `shanling_agen`, `yunji_xuanrun`, or `fiio_ka5`), enabling one-click filter uninstallation.
pub fn active_libusb0_device(dev: &UnifiedDevice) -> Option<Ep0LibUsb0Candidate> {
    let drv_id = dev.capabilities.as_ref().map(|c| c.driver_id.as_str())?;
    if !matches!(
        drv_id,
        "tanchjim_luna" | "shanling_agen" | "yunji_xuanrun" | "fiio_ka5"
    ) {
        return None;
    }
    ep0_candidate_for_device(dev)
}

pub fn format_device_hwid(vid: u16, pid: u16) -> String {
    format!("USB\\Vid_{vid:04X}&Pid_{pid:04X}")
}

/// Present USB PnP nodes grouped by ContainerId, used to identify EP0 DACs that have
/// no control interface matched yet and therefore carry no HID-reported VID/PID.
#[cfg(windows)]
pub fn present_usb_pnp_by_container() -> std::collections::HashMap<String, UsbPnpIdentity> {
    win_impl::present_usb_pnp_by_container()
}

#[cfg(not(windows))]
pub fn present_usb_pnp_by_container() -> std::collections::HashMap<String, UsbPnpIdentity> {
    std::collections::HashMap::new()
}

fn parse_container_guid(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() != 38 || bytes[0] != b'{' || bytes[37] != b'}' {
        return Err(format!("Invalid container GUID: {raw}"));
    }
    for (idx, byte) in bytes.iter().enumerate() {
        let is_dash_position = matches!(idx, 9 | 14 | 19 | 24);
        if is_dash_position {
            if *byte != b'-' {
                return Err(format!("Invalid container GUID: {raw}"));
            }
        } else if idx != 0 && idx != 37 && !byte.is_ascii_hexdigit() {
            return Err(format!("Invalid container GUID: {raw}"));
        }
    }
    Ok(trimmed.to_ascii_lowercase())
}

/// Checks if the current process was launched as an elevated `libusb0` CLI helper.
/// Call this at the very start of `main()` before acquiring single-instance locks or GPUI.
/// Arguments: `[exe, mode, vid, pid, result_file, container_guid?]`.
/// Returns `Some(exit_code)` when handled, or `None` for normal GUI startup.
pub fn maybe_handle_cli_helper_args(args: &[String]) -> Option<i32> {
    let mode = args.get(1)?.as_str();
    let is_install = match mode {
        CLI_INSTALL_ARG => true,
        CLI_UNINSTALL_ARG => false,
        _ => return None,
    };

    let result_file = match args.get(4) {
        Some(raw) => match validated_result_file(raw) {
            Ok(path) => Some(path),
            Err(_) => return Some(1),
        },
        None => None,
    };
    let outcome = (|| -> Result<(), String> {
        let vid_hex = args
            .get(2)
            .ok_or_else(|| "Missing VID argument".to_string())?;
        let pid_hex = args
            .get(3)
            .ok_or_else(|| "Missing PID argument".to_string())?;
        let vid = u16::from_str_radix(vid_hex.trim_start_matches("0x"), 16)
            .map_err(|_| format!("Invalid VID hex: {vid_hex}"))?;
        let pid = u16::from_str_radix(pid_hex.trim_start_matches("0x"), 16)
            .map_err(|_| format!("Invalid PID hex: {pid_hex}"))?;
        let container_id = match args.get(5).map(|raw| raw.trim()) {
            Some(raw) if !raw.is_empty() => Some(parse_container_guid(raw)?),
            _ => None,
        };
        if !is_allowed_vid_pid(vid, pid) {
            return Err(format!(
                "Refused: USB device {vid:04X}:{pid:04X} is not in the AudioFlow EP0 DAC allowlist"
            ));
        }
        if is_install {
            run_elevated_install_in_process(vid, pid, container_id.as_deref())
        } else {
            run_elevated_uninstall_in_process(vid, pid, container_id.as_deref())
        }
    })();

    match outcome {
        Ok(()) => {
            if let Some(p) = result_file {
                write_result_new(&p, "OK");
            }
            Some(0)
        }
        Err(err) => {
            crate::logger::error("libusb0", &err);
            if let Some(p) = result_file {
                write_result_new(&p, &err);
            }
            Some(1)
        }
    }
}

/// Launches an elevated child copy of the current AudioFlow executable (one UAC prompt)
/// to install the built-in `libusb0` UpperFilter for the specified allowlisted DAC VID:PID.
pub fn launch_elevated_install(
    vid: u16,
    pid: u16,
    container_id: Option<&str>,
) -> Result<(), DriverActionError> {
    launch_elevated_action(CLI_INSTALL_ARG, vid, pid, container_id)
}

/// Launches an elevated child copy of the current AudioFlow executable (one UAC prompt)
/// to remove the `libusb0` UpperFilter for the specified allowlisted DAC VID:PID.
pub fn launch_elevated_uninstall(
    vid: u16,
    pid: u16,
    container_id: Option<&str>,
) -> Result<(), DriverActionError> {
    launch_elevated_action(CLI_UNINSTALL_ARG, vid, pid, container_id)
}

fn launch_elevated_action(
    mode_arg: &str,
    vid: u16,
    pid: u16,
    container_id: Option<&str>,
) -> Result<(), DriverActionError> {
    if !is_allowed_vid_pid(vid, pid) {
        return Err(DriverActionError::Failed(format!(
            "Device {vid:04X}:{pid:04X} is not eligible for built-in libusb0 filter driver"
        )));
    }
    let normalized_container = match container_id {
        Some(raw) if !raw.trim().is_empty() => Some(
            parse_container_guid(raw)
                .map_err(DriverActionError::Failed)?,
        ),
        _ => None,
    };
    #[cfg(windows)]
    {
        win_impl::launch_elevated(mode_arg, vid, pid, normalized_container.as_deref())
    }
    #[cfg(not(windows))]
    {
        let _ = (mode_arg, vid, pid, normalized_container);
        Err(DriverActionError::Failed(
            "Built-in libusb0 driver installation is only supported on Windows".to_string(),
        ))
    }
}

fn run_elevated_install_in_process(
    vid: u16,
    pid: u16,
    container_id: Option<&str>,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        win_impl::install_in_process(vid, pid, container_id)
    }
    #[cfg(not(windows))]
    {
        let _ = (vid, pid, container_id);
        Err("Only supported on Windows".to_string())
    }
}

fn run_elevated_uninstall_in_process(
    vid: u16,
    pid: u16,
    container_id: Option<&str>,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        win_impl::uninstall_in_process(vid, pid, container_id)
    }
    #[cfg(not(windows))]
    {
        let _ = (vid, pid, container_id);
        Err("Only supported on Windows".to_string())
    }
}

fn is_windows_user_temp_dir(canonical_dir: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::Component;
        let parts: Vec<String> = canonical_dir
            .components()
            .filter_map(|c| match c {
                Component::Normal(os) => Some(os.to_string_lossy().to_ascii_lowercase()),
                _ => None,
            })
            .collect();
        // Matches `\\?\<Drive>:\Users\<single-user>\AppData\Local\Temp`
        // (canonicalize already resolved any symlinks/reparse points and `..`).
        parts.len() == 5
            && parts[0] == "users"
            && !parts[1].is_empty()
            && parts[2] == "appdata"
            && parts[3] == "local"
            && parts[4] == "temp"
    }
    #[cfg(not(windows))]
    {
        let _ = canonical_dir;
        false
    }
}

fn validated_result_file(raw: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(raw);
    let parent = path
        .parent()
        .ok_or_else(|| "Driver helper result path has no parent directory".to_string())?;
    let canonical_parent = std::fs::canonicalize(parent)
        .map_err(|error| format!("Invalid driver helper result directory: {error}"))?;
    let canonical_temp = std::fs::canonicalize(std::env::temp_dir())
        .map_err(|error| format!("Unable to resolve temporary directory: {error}"))?;
    if canonical_parent != canonical_temp && !is_windows_user_temp_dir(&canonical_parent) {
        return Err("Refused driver helper result path outside the temporary directory".to_string());
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "Invalid driver helper result filename".to_string())?;
    if !name.starts_with("AudioFlow-libusb0-res-") || !name.ends_with(".txt") {
        return Err("Refused unexpected driver helper result filename".to_string());
    }
    Ok(canonical_parent.join(name))
}

fn write_result_new(path: &Path, text: &str) {
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        let _ = file.write_all(text.as_bytes());
    }
}

fn is_generic_usb_pnp_name(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    lower.is_empty()
        || matches!(
            lower.as_str(),
            "usb composite device"
                | "usb 复合设备"
                | "usb 輸入裝置"
                | "usb 输入设备"
                | "usb input device"
                | "usb audio device"
                | "usb 音频设备"
                | "usb 音訊裝置"
                | "usb audio"
                | "usb 2.0 composite device"
                | "composite usb device"
        )
}

#[cfg(windows)]
mod win_impl {
    use super::*;
    use crate::drivers::win_hid::utf16_z;
    use std::collections::HashMap;
    use std::fs;
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::thread;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    use windows::core::{w, GUID, PCWSTR};
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
        SetupDiGetDeviceInstanceIdW, SetupDiGetDevicePropertyW,
        SetupDiGetDeviceRegistryPropertyW, DIGCF_ALLCLASSES, DIGCF_PRESENT, HDEVINFO,
        SETUP_DI_REGISTRY_PROPERTY, SPDRP_DEVICEDESC, SPDRP_FRIENDLYNAME, SPDRP_HARDWAREID,
        SPDRP_LOWERFILTERS, SPDRP_UPPERFILTERS, SP_DEVINFO_DATA,
    };
    use windows::Win32::Devices::Properties::{DEVPKEY_Device_ContainerId, DEVPROPTYPE};
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_CANCELLED, INVALID_HANDLE_VALUE, WAIT_TIMEOUT,
    };
    use windows::Win32::Security::Cryptography::Catalog::{
        CryptCATAdminAcquireContext2, CryptCATAdminAddCatalog, CryptCATAdminCalcHashFromFileHandle2,
        CryptCATAdminEnumCatalogFromHash, CryptCATAdminReleaseCatalogContext,
        CryptCATAdminReleaseContext,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
    };
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, TerminateProcess, WaitForSingleObject,
    };
    use windows::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const HELPER_TIMEOUT_MS: u32 = 120_000;
    const INSTALL_FILTER_TIMEOUT: Duration = Duration::from_secs(60);
    const VERIFY_TIMEOUT: Duration = Duration::from_secs(8);

    fn unique_stamp() -> String {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("{}-{nanos}", std::process::id())
    }

    fn system_directory() -> Result<PathBuf, String> {
        let mut buf = [0u16; 1024];
        let len = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
        if len == 0 || len >= buf.len() {
            return Err("Unable to resolve Windows System32 directory".to_string());
        }
        Ok(PathBuf::from(String::from_utf16_lossy(&buf[..len])))
    }

    fn stage_dir() -> Result<PathBuf, String> {
        // System32 inherits an administrator/System-only write ACL, unlike the user-writable
        // %TEMP%; the elevated helper must never execute a binary staged in %TEMP%.
        let dir = system_directory()?.join(format!("AudioFlow-libusb0-{}", unique_stamp()));
        fs::create_dir(&dir).map_err(|e| format!("Failed to create driver staging dir: {e}"))?;
        Ok(dir)
    }

    struct TempDirGuard(PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[derive(Debug, Clone)]
    struct RawUsbNode {
        instance_id: String,
        container_id: Option<String>,
        vid: u16,
        pid: u16,
        friendly_name: Option<String>,
        desc: Option<String>,
        upper_filters: Vec<String>,
        lower_filters: Vec<String>,
    }

    impl RawUsbNode {
        fn product_names(&self) -> impl Iterator<Item = &str> {
            self.friendly_name
                .as_deref()
                .into_iter()
                .chain(self.desc.as_deref())
        }

        fn has_libusb0_upper(&self) -> bool {
            self.upper_filters
                .iter()
                .any(|filter| filter.eq_ignore_ascii_case("libusb0"))
        }

        fn has_libusb0_any(&self) -> bool {
            self.upper_filters
                .iter()
                .chain(self.lower_filters.iter())
                .any(|filter| filter.eq_ignore_ascii_case("libusb0"))
        }
    }

    fn parse_usb_vid_pid(hardware_id: &str) -> Option<(u16, u16)> {
        let upper = hardware_id.to_ascii_uppercase();
        let vid_pos = upper.find("VID_")?;
        let vid_hex = upper.get(vid_pos + 4..vid_pos + 8)?;
        let pid_pos = upper.find("PID_")?;
        let pid_hex = upper.get(pid_pos + 4..pid_pos + 8)?;
        let vid = u16::from_str_radix(vid_hex, 16).ok()?;
        let pid = u16::from_str_radix(pid_hex, 16).ok()?;
        Some((vid, pid))
    }

    fn read_property_bytes(
        dev_info: HDEVINFO,
        dev_data: &SP_DEVINFO_DATA,
        prop: SETUP_DI_REGISTRY_PROPERTY,
    ) -> Option<Vec<u8>> {
        let mut buf = vec![0u8; 4096];
        let mut required = 0u32;
        let first = unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                dev_info,
                dev_data,
                prop,
                None,
                Some(&mut buf),
                Some(&mut required),
            )
        };
        if first.is_err() {
            if required == 0 || required as usize <= buf.len() {
                return None;
            }
            buf = vec![0u8; required as usize];
            unsafe {
                SetupDiGetDeviceRegistryPropertyW(
                    dev_info,
                    dev_data,
                    prop,
                    None,
                    Some(&mut buf),
                    Some(&mut required),
                )
            }
            .ok()?;
        }
        buf.truncate((required as usize).min(buf.len()));
        Some(buf)
    }

    fn read_property_strings(
        dev_info: HDEVINFO,
        dev_data: &SP_DEVINFO_DATA,
        prop: SETUP_DI_REGISTRY_PROPERTY,
    ) -> Vec<String> {
        let Some(bytes) = read_property_bytes(dev_info, dev_data, prop) else {
            return Vec::new();
        };
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|chunk| u16::from_le_bytes(*chunk))
            .collect();
        units
            .split(|&c| c == 0)
            .filter(|part| !part.is_empty())
            .map(|part| String::from_utf16_lossy(part).trim().to_string())
            .filter(|part| !part.is_empty())
            .collect()
    }

    fn read_instance_id(dev_info: HDEVINFO, dev_data: &SP_DEVINFO_DATA) -> Option<String> {
        let mut buf = [0u16; 512];
        let mut required = 0u32;
        let result = unsafe {
            SetupDiGetDeviceInstanceIdW(dev_info, dev_data, Some(&mut buf), Some(&mut required))
        };
        if result.is_err() && required as usize > buf.len() {
            let mut larger = vec![0u16; required as usize];
            unsafe {
                SetupDiGetDeviceInstanceIdW(
                    dev_info,
                    dev_data,
                    Some(&mut larger),
                    Some(&mut required),
                )
            }
            .ok()?;
            let len = larger.iter().position(|&c| c == 0).unwrap_or(larger.len());
            return Some(String::from_utf16_lossy(&larger[..len]));
        }
        result.ok()?;
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }

    fn scan_usb_pnp_nodes(present_only: bool) -> Vec<RawUsbNode> {
        let mut nodes = Vec::new();
        let flags = if present_only {
            DIGCF_ALLCLASSES | DIGCF_PRESENT
        } else {
            DIGCF_ALLCLASSES
        };
        let Ok(dev_info) = (unsafe { SetupDiGetClassDevsW(None, w!("USB"), None, flags) }) else {
            return nodes;
        };
        let mut idx = 0u32;
        loop {
            let mut dev_data = SP_DEVINFO_DATA {
                cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            if unsafe { SetupDiEnumDeviceInfo(dev_info, idx, &mut dev_data) }.is_err() {
                break;
            }
            idx += 1;

            let hardware_ids = read_property_strings(dev_info, &dev_data, SPDRP_HARDWAREID);
            let Some((vid, pid)) = hardware_ids
                .iter()
                .find_map(|hardware_id| parse_usb_vid_pid(hardware_id))
            else {
                continue;
            };
            let Some(instance_id) = read_instance_id(dev_info, &dev_data) else {
                continue;
            };

            let mut prop_type = DEVPROPTYPE::default();
            let mut guid_buf = [0u8; 16];
            let mut prop_req = 0u32;
            let container_id = if unsafe {
                SetupDiGetDevicePropertyW(
                    dev_info,
                    &dev_data,
                    &DEVPKEY_Device_ContainerId,
                    &mut prop_type,
                    Some(&mut guid_buf),
                    Some(&mut prop_req),
                    0,
                )
            }
            .is_ok()
                && prop_req == 16
            {
                let guid = unsafe {
                    std::ptr::read_unaligned(guid_buf.as_ptr() as *const GUID)
                };
                Some(crate::drivers::win_hid::format_guid(&guid).to_ascii_lowercase())
            } else {
                None
            };

            let friendly_name = read_property_strings(dev_info, &dev_data, SPDRP_FRIENDLYNAME)
                .into_iter()
                .next();
            let desc = read_property_strings(dev_info, &dev_data, SPDRP_DEVICEDESC)
                .into_iter()
                .next();
            let upper_filters = read_property_strings(dev_info, &dev_data, SPDRP_UPPERFILTERS);
            let lower_filters = read_property_strings(dev_info, &dev_data, SPDRP_LOWERFILTERS);

            nodes.push(RawUsbNode {
                instance_id,
                container_id,
                vid,
                pid,
                friendly_name,
                desc,
                upper_filters,
                lower_filters,
            });
        }
        unsafe {
            let _ = SetupDiDestroyDeviceInfoList(dev_info);
        }
        nodes
    }

    pub(super) fn present_usb_pnp_by_container() -> HashMap<String, UsbPnpIdentity> {
        let mut map: HashMap<String, UsbPnpIdentity> = HashMap::new();
        for node in scan_usb_pnp_nodes(true) {
            let Some(container_id) = node.container_id.clone() else {
                continue;
            };
            if container_id.eq_ignore_ascii_case(NULL_CONTAINER_GUID) {
                continue;
            }
            let entry = map.entry(container_id).or_insert_with(|| UsbPnpIdentity {
                vid: node.vid,
                pid: node.pid,
                product: None,
            });
            if entry.product.is_none() {
                if let Some(product) = node
                    .friendly_name
                    .as_deref()
                    .filter(|name| !is_generic_usb_pnp_name(name))
                    .or_else(|| {
                        node.desc
                            .as_deref()
                            .filter(|name| !is_generic_usb_pnp_name(name))
                    })
                {
                    entry.product = Some(product.trim().to_string());
                }
            }
        }
        map
    }

    fn target_nodes(
        vid: u16,
        pid: u16,
        container_id: Option<&str>,
    ) -> Result<Vec<RawUsbNode>, String> {
        let mut targets: Vec<RawUsbNode> = scan_usb_pnp_nodes(true)
            .into_iter()
            .filter(|node| {
                node.vid == vid
                    && node.pid == pid
                    && container_id.is_none_or(|cid| {
                        node.container_id.as_deref() == Some(cid)
                    })
            })
            .collect();
        targets.sort_by(|a, b| a.instance_id.cmp(&b.instance_id));
        targets.dedup_by(|a, b| a.instance_id.eq_ignore_ascii_case(&b.instance_id));
        if targets.is_empty() {
            let scope = container_id
                .map(|cid| format!(" in container {cid}"))
                .unwrap_or_default();
            return Err(format!(
                "USB control device {vid:04X}:{pid:04X}{scope} is not connected"
            ));
        }
        Ok(targets)
    }

    fn verify_shared_pid_product(
        vid: u16,
        pid: u16,
        targets: &[RawUsbNode],
        container_id: Option<&str>,
    ) -> Result<(), String> {
        if (vid, pid) != SHANLING_SHARED_VID_PID {
            return Ok(());
        }
        if container_id.is_none()
            || container_id.is_some_and(|cid| cid.eq_ignore_ascii_case(NULL_CONTAINER_GUID))
        {
            return Err(
                "Refused: Shanling UA1s shares USB PID 20B1:301F and requires a unique USB ContainerId before installing"
                    .to_string(),
            );
        }
        let mut names: Vec<String> = Vec::new();
        for node in targets {
            for name in node.product_names() {
                names.push(name.to_string());
            }
        }
        if let Some(cid) = container_id {
            if let Ok(endpoints) = crate::audio_win::enumerate_render_endpoints() {
                for endpoint in endpoints {
                    if endpoint.container_id.as_deref() == Some(cid) {
                        names.push(endpoint.name);
                    }
                }
            }
        }
        let is_ua1s = names.iter().any(|name| {
            AGenModel::match_device(vid, pid, Some(name)) == Some(AGenModel::Ua1s)
                || AGenModel::match_device_name(name) == Some(AGenModel::Ua1s)
        });
        if is_ua1s {
            Ok(())
        } else {
            Err(
                "Refused: 20B1:301F is shared by multiple USB devices and this device is not identified as Shanling UA1s"
                    .to_string(),
            )
        }
    }

    fn verify_filter_state(
        vid: u16,
        pid: u16,
        container_id: Option<&str>,
        want_attached: bool,
    ) -> Result<(), String> {
        let deadline = Instant::now() + VERIFY_TIMEOUT;
        loop {
            let targets: Vec<RawUsbNode> = scan_usb_pnp_nodes(true)
                .into_iter()
                .filter(|node| {
                    node.vid == vid
                        && node.pid == pid
                    && container_id.is_none_or(|cid| {
                        node.container_id.as_deref() == Some(cid)
                    })
                })
                .collect();
            let state_ok = !targets.is_empty()
                && if want_attached {
                    // Some composite stacks only keep the filter on one of the matched
                    // devnodes; the loaded-driver check below is the real success signal.
                    targets.iter().any(|node| node.has_libusb0_upper())
                } else {
                    targets.iter().all(|node| !node.has_libusb0_any())
                };
            if state_ok {
                if !want_attached {
                    return Ok(());
                }
                // Registry property alone can be written while the signed kernel driver fails
                // to load (e.g. blocked by signature policy). Require libusb0 to expose the
                // device interface before reporting a successful installation.
                let driver_loaded = crate::drivers::tanchjim_luna::enumerate_libusb0_devices()
                    .iter()
                    .any(|device| device.vid == vid && device.pid == pid);
                if driver_loaded {
                    return Ok(());
                }
            }
            if Instant::now() >= deadline {
                let detail = if targets.is_empty() {
                    "target USB device did not reappear after restart"
                } else if want_attached
                    && targets.iter().any(|node| node.has_libusb0_upper())
                {
                    "libusb0 filter is attached but the driver interface did not load"
                } else if want_attached {
                    "libusb0 filter is not attached to the target device"
                } else {
                    "libusb0 filter is still attached to the target device"
                };
                return Err(format!("Driver verification failed: {detail}"));
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    fn libusb0_service_registered() -> bool {
        let key = utf16_z(r"SYSTEM\CurrentControlSet\Services\libusb0");
        let mut hkey = HKEY::default();
        let opened =
            unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, PCWSTR(key.as_ptr()), Some(0), KEY_READ, &mut hkey) }
                .is_ok();
        if opened {
            unsafe {
                let _ = RegCloseKey(hkey);
            }
        }
        opened
    }

    fn install_system_file(dest: &Path, bytes: &[u8]) -> Result<(), String> {
        let parent = dest
            .parent()
            .ok_or_else(|| format!("Invalid system file destination: {}", dest.display()))?;
        let tmp = parent.join(format!("AudioFlow-{}.tmp", unique_stamp()));
        if let Err(error) = fs::write(&tmp, bytes) {
            let _ = fs::remove_file(&tmp);
            return Err(format!(
                "Failed to stage {}: {error}",
                dest.display()
            ));
        }
        if let Err(error) = fs::rename(&tmp, dest) {
            let _ = fs::remove_file(&tmp);
            return Err(format!(
                "Failed to install {}: {error}",
                dest.display()
            ));
        }
        Ok(())
    }

    fn ensure_sys_catalog_registered(cat_path: &Path, sys_path: &Path) -> Result<(), String> {
        let mut hcat_admin: isize = 0;
        unsafe {
            CryptCATAdminAcquireContext2(&mut hcat_admin, None, w!("SHA256"), None, Some(0))
        }
        .map_err(|e| format!("Failed to open Windows catalog database: {e}"))?;
        let result = (|| -> Result<(), String> {
            let wide = utf16_z(&sys_path.display().to_string());
            let handle = unsafe {
                CreateFileW(
                    PCWSTR(wide.as_ptr()),
                    FILE_GENERIC_READ.0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    None,
                )
            }
            .map_err(|e| format!("Failed to open libusb0.sys for hashing: {e}"))?;
            if handle == INVALID_HANDLE_VALUE {
                return Err("Invalid handle opening libusb0.sys for hashing".to_string());
            }
            let mut hash = [0u8; 64];
            let mut hash_len = hash.len() as u32;
            let calc = unsafe {
                CryptCATAdminCalcHashFromFileHandle2(
                    hcat_admin,
                    handle,
                    &mut hash_len,
                    Some(hash.as_mut_ptr()),
                    Some(0),
                )
            };
            unsafe {
                let _ = CloseHandle(handle);
            }
            calc.map_err(|e| format!("Failed to hash libusb0.sys for catalog: {e}"))?;
            if hash_len == 0 || hash_len as usize > hash.len() {
                return Err(format!("Unexpected libusb0.sys catalog hash length: {hash_len}"));
            }
            let existing = unsafe {
                CryptCATAdminEnumCatalogFromHash(
                    hcat_admin,
                    &hash[..hash_len as usize],
                    Some(0),
                    None,
                )
            };
            if existing != 0 {
                unsafe {
                    let _ = CryptCATAdminReleaseCatalogContext(hcat_admin, existing, 0);
                }
                return Ok(());
            }
            let cat_wide = utf16_z(&cat_path.display().to_string());
            let base_wide = utf16_z("audioflow_libusb0.cat");
            let info = unsafe {
                CryptCATAdminAddCatalog(
                    hcat_admin,
                    PCWSTR(cat_wide.as_ptr()),
                    PCWSTR(base_wide.as_ptr()),
                    0,
                )
            };
            if info == 0 {
                let error = unsafe { GetLastError() };
                return Err(format!(
                    "Failed to register WHQL libusb0 catalog (Win32 error {})",
                    error.0
                ));
            }
            unsafe {
                let _ = CryptCATAdminReleaseCatalogContext(hcat_admin, info, 0);
            }
            Ok(())
        })();
        unsafe {
            let _ = CryptCATAdminReleaseContext(hcat_admin, 0);
        }
        result
    }

    fn run_install_filter(exe: &Path, args: &[String]) -> Result<(), String> {
        let mut child = Command::new(exe)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Failed to execute install-filter.exe: {e}"))?;
        let stdout_reader = child.stdout.take().map(|mut stream| {
            thread::spawn(move || {
                let mut bytes = Vec::new();
                let _ = stream.read_to_end(&mut bytes);
                bytes
            })
        });
        let stderr_reader = child.stderr.take().map(|mut stream| {
            thread::spawn(move || {
                let mut bytes = Vec::new();
                let _ = stream.read_to_end(&mut bytes);
                bytes
            })
        });

        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    if started.elapsed() >= INSTALL_FILTER_TIMEOUT {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = stdout_reader.map(|handle| handle.join());
                        let _ = stderr_reader.map(|handle| handle.join());
                        return Err(format!(
                            "install-filter.exe timed out after {} seconds",
                            INSTALL_FILTER_TIMEOUT.as_secs()
                        ));
                    }
                    thread::sleep(Duration::from_millis(25));
                }
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("install-filter.exe wait failed: {error}"));
                }
            }
        };
        let stdout = stdout_reader
            .and_then(|handle| handle.join().ok())
            .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_string())
            .unwrap_or_default();
        let stderr = stderr_reader
            .and_then(|handle| handle.join().ok())
            .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_string())
            .unwrap_or_default();

        if status.success() {
            return Ok(());
        }
        let detail = [stderr, stdout]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" | ");
        let code = status.code().unwrap_or(-1);
        if detail.is_empty() {
            Err(format!("install-filter.exe exited with code {code}"))
        } else {
            Err(format!("install-filter.exe failed ({code}): {detail}"))
        }
    }

    pub fn install_in_process(
        vid: u16,
        pid: u16,
        container_id: Option<&str>,
    ) -> Result<(), String> {
        crate::logger::info(
            "libusb0",
            &format!("install start vid={vid:04X} pid={pid:04X}"),
        );
        let targets = target_nodes(vid, pid, container_id)?;
        verify_shared_pid_product(vid, pid, &targets, container_id)?;

        let stage = stage_dir()?;
        let _guard = TempDirGuard(stage.clone());
        let cat_path = stage.join("libusb0.cat");
        let sys_stage = stage.join("libusb0.sys");
        let dll_stage = stage.join("libusb0.dll");
        let exe_stage = stage.join("install-filter.exe");
        fs::write(&cat_path, LIBUSB0_CAT)
            .map_err(|e| format!("Stage libusb0.cat failed: {e}"))?;
        fs::write(&sys_stage, LIBUSB0_SYS)
            .map_err(|e| format!("Stage libusb0.sys failed: {e}"))?;
        fs::write(&dll_stage, LIBUSB0_DLL)
            .map_err(|e| format!("Stage libusb0.dll failed: {e}"))?;
        fs::write(&exe_stage, INSTALL_FILTER_EXE)
            .map_err(|e| format!("Stage install-filter.exe failed: {e}"))?;

        let sysroot = system_directory()?;
        let sys_dest = sysroot.join("drivers").join("libusb0.sys");
        let dll_dest = sysroot.join("libusb0.dll");

        // Never overwrite an existing different libusb0.sys/dll: it may belong to another
        // vendor's installed libusb-win32 stack or be loaded and locked by the kernel.
        let mut installed_our_sys = false;
        match fs::read(&sys_dest) {
            Ok(existing) if existing == LIBUSB0_SYS => installed_our_sys = true,
            Ok(_) => {
                if libusb0_service_registered() {
                    crate::logger::info(
                        "libusb0",
                        "preserving existing vendor libusb0.sys while service is registered",
                    );
                } else {
                    install_system_file(&sys_dest, LIBUSB0_SYS)?;
                    installed_our_sys = true;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                install_system_file(&sys_dest, LIBUSB0_SYS)?;
                installed_our_sys = true;
            }
            Err(error) => {
                return Err(format!(
                    "Failed to inspect existing {}: {error}",
                    sys_dest.display()
                ));
            }
        }

        // libusb0.dll is not required by AudioFlow's direct DeviceIoControl path; only add it
        // when missing so an existing vendor-installed DLL is never replaced.
        match fs::read(&dll_dest) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                install_system_file(&dll_dest, LIBUSB0_DLL)?;
            }
            Err(error) => {
                return Err(format!(
                    "Failed to inspect existing {}: {error}",
                    dll_dest.display()
                ));
            }
        }

        if installed_our_sys {
            ensure_sys_catalog_registered(&cat_path, &sys_dest)?;
        }

        let mut args = vec!["install".to_string()];
        for target in &targets {
            args.push(format!("--device-id={}", target.instance_id));
        }
        run_install_filter(&exe_stage, &args)?;
        verify_filter_state(vid, pid, container_id, true)?;
        crate::logger::info(
            "libusb0",
            &format!("install verified vid={vid:04X} pid={pid:04X} targets={}", targets.len()),
        );
        Ok(())
    }

    pub fn uninstall_in_process(
        vid: u16,
        pid: u16,
        container_id: Option<&str>,
    ) -> Result<(), String> {
        crate::logger::info(
            "libusb0",
            &format!("uninstall start vid={vid:04X} pid={pid:04X}"),
        );
        let targets = target_nodes(vid, pid, container_id)?;
        verify_shared_pid_product(vid, pid, &targets, container_id)?;
        let stage = stage_dir()?;
        let _guard = TempDirGuard(stage.clone());
        let exe_stage = stage.join("install-filter.exe");
        fs::write(&exe_stage, INSTALL_FILTER_EXE)
            .map_err(|e| format!("Stage install-filter.exe failed: {e}"))?;

        let mut args = vec!["uninstall".to_string()];
        for target in &targets {
            args.push(format!("--device-id={}", target.instance_id));
        }
        run_install_filter(&exe_stage, &args)?;
        verify_filter_state(vid, pid, container_id, false)?;
        crate::logger::info(
            "libusb0",
            &format!("uninstall verified vid={vid:04X} pid={pid:04X} targets={}", targets.len()),
        );
        Ok(())
    }

    pub fn launch_elevated(
        mode_arg: &str,
        vid: u16,
        pid: u16,
        container_id: Option<&str>,
    ) -> Result<(), DriverActionError> {
        let exe = std::env::current_exe().map_err(|e| {
            DriverActionError::Failed(format!("Failed to locate current executable: {e}"))
        })?;
        let res_path = std::env::temp_dir()
            .join(format!("AudioFlow-libusb0-res-{}.txt", unique_stamp()));

        let exe_w = utf16_z(&exe.display().to_string());
        let mut params = format!(
            "{mode_arg} {vid:04X} {pid:04X} \"{}\"",
            res_path.display()
        );
        if let Some(container_id) = container_id {
            params.push_str(&format!(" \"{container_id}\""));
        }
        let params_w = utf16_z(&params);

        let mut sei = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(exe_w.as_ptr()),
            lpParameters: PCWSTR(params_w.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };

        let ok = unsafe { ShellExecuteExW(&mut sei).is_ok() };
        if !ok {
            let err = unsafe { GetLastError() };
            let _ = fs::remove_file(&res_path);
            if err == ERROR_CANCELLED {
                return Err(DriverActionError::Canceled);
            }
            return Err(DriverActionError::Failed(format!(
                "UAC elevation failed (Win32 error {})",
                err.0
            )));
        }

        let mut exit_code: u32 = 1;
        let mut timed_out = false;
        if !sei.hProcess.is_invalid() {
            let wait = unsafe { WaitForSingleObject(sei.hProcess, HELPER_TIMEOUT_MS) };
            if wait == WAIT_TIMEOUT {
                timed_out = true;
                unsafe {
                    let _ = TerminateProcess(sei.hProcess, 1);
                    let _ = WaitForSingleObject(sei.hProcess, 5000);
                }
            }
            unsafe {
                let _ = GetExitCodeProcess(sei.hProcess, &mut exit_code);
                let _ = CloseHandle(sei.hProcess);
            }
        }

        let msg = fs::read_to_string(&res_path).unwrap_or_default();
        let _ = fs::remove_file(&res_path);

        if timed_out {
            let error = format!(
                "Driver helper timed out after {} seconds",
                HELPER_TIMEOUT_MS / 1000
            );
            crate::logger::error("libusb0", &error);
            return Err(DriverActionError::Failed(error));
        }
        if exit_code == 0 {
            Ok(())
        } else {
            let trimmed = msg.trim();
            let error = if trimmed.is_empty() {
                format!("Driver helper exited with code {exit_code}")
            } else {
                trimmed.to_string()
            };
            crate::logger::error("libusb0", &error);
            Err(DriverActionError::Failed(error))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_accepts_tanchjim_and_shanling_ep0_and_rejects_arbitrary_usb() {
        // Allowed Tanchjim ComTrue
        assert!(is_allowed_vid_pid(0x2FC6, 0xF070));
        assert!(is_allowed_vid_pid(0x2FC6, 0xF072));
        assert!(is_allowed_vid_pid(0x2FC6, 0xF0F0));
        // Every A-Gen model's primary VID:PID must stay in the installer allowlist.
        for model in [
            AGenModel::Ua1,
            AGenModel::Ua1Pro,
            AGenModel::Ua2,
            AGenModel::Ua1s,
            AGenModel::Ua1Plus,
            AGenModel::Ua2Plus,
            AGenModel::Ua3,
            AGenModel::Ua4,
            AGenModel::OnixXi1,
            AGenModel::Ua5,
            AGenModel::EarFunUa100,
        ] {
            let (vid, pid) = model.vid_pid();
            assert!(is_allowed_vid_pid(vid, pid), "{model:?} not allowlisted");
        }
        assert!(is_allowed_vid_pid(0x20B1, 0x26B6));
        // Arbitrary USB devices (keyboard/mouse/unknown) must be rejected
        assert!(!is_allowed_vid_pid(0x046D, 0xC52B));
        assert!(!is_allowed_vid_pid(0x0000, 0x0000));
        assert!(!is_allowed_vid_pid(0x2FC6, 0x9999));
    }

    #[test]
    fn match_ep0_candidate_identifies_tanchjim_and_shanling_and_excludes_hid_variants() {
        let luna_at = match_ep0_candidate(Some(0x2FC6), Some(0xF0F0), "TANCHJIM-LUNA AT")
            .expect("LUNA AT must match");
        assert_eq!(luna_at.brand, "Tanchjim");
        assert_eq!(format_device_hwid(luna_at.vid, luna_at.pid), "USB\\Vid_2FC6&Pid_F0F0");

        let ua4 = match_ep0_candidate(Some(0x20B1), Some(0x3026), "Shanling UA4")
            .expect("UA4 must match");
        assert_eq!(ua4.brand, "Shanling");

        let onix = match_ep0_candidate(Some(0x26B6), Some(0x60C0), "ONIX Alpha XI1")
            .expect("ONIX XI1 must match");
        assert_eq!(onix.brand, "ONIX");

        // Name fallback for Tanchjim LUNA without VID/PID, but NOT LUNA II / SPACE PRO
        let fallback = match_ep0_candidate(None, None, "TANCHJIM LUNA AT")
            .expect("name fallback should match LUNA AT");
        assert_eq!((fallback.vid, fallback.pid), (0x2FC6, 0xF0F0));
        assert!(match_ep0_candidate(None, None, "TANCHJIM LUNA II").is_none());
        assert!(match_ep0_candidate(None, None, "TANCHJIM SPACE PRO").is_none());

        // Name fallback covers Shanling / ONIX / EarFun models too, because unmatched
        // audio endpoints often have no VID/PID until libusb0 is installed.
        let shanling = match_ep0_candidate(None, None, "Shanling UA4")
            .expect("name fallback should match Shanling UA4");
        assert_eq!((shanling.vid, shanling.pid, shanling.brand), (0x20B1, 0x3026, "Shanling"));
        let ua1s = match_ep0_candidate(None, None, "Shanling UA1s")
            .expect("name fallback should match Shanling UA1s");
        assert_eq!((ua1s.vid, ua1s.pid), (0x20B1, 0x301F));
        let ua1_pro = match_ep0_candidate(None, None, "Shanling UA1 Pro").unwrap();
        assert_eq!((ua1_pro.vid, ua1_pro.pid), (0x20B1, 0x302E));
        let onix = match_ep0_candidate(None, None, "ONIX Alpha XI1").unwrap();
        assert_eq!((onix.vid, onix.pid, onix.brand), (0x26B6, 0x60C0, "ONIX"));
        let earfun = match_ep0_candidate(None, None, "EarFun UA100").unwrap();
        assert_eq!((earfun.vid, earfun.pid, earfun.brand), (0x2FC6, 0xF0C0, "EarFun"));
        assert!(is_allowed_vid_pid(0x2FC6, 0xF0FB));
        assert!(is_allowed_vid_pid(0x2FC6, 0xF0FC));
        assert!(is_allowed_vid_pid(0x2FC6, 0xF0FD));
        let yj_pro = match_ep0_candidate(Some(0x2FC6), Some(0xF0FC), "YUNJI43198PRO").unwrap();
        assert_eq!(
            (yj_pro.vid, yj_pro.pid, yj_pro.brand, yj_pro.display_name),
            (0x2FC6, 0xF0FC, "YUNJI", "YUNJI 43198 Pro")
        );
        let yj_pro_name = match_ep0_candidate(None, None, "YUNJI 43198 Pro").unwrap();
        assert_eq!((yj_pro_name.vid, yj_pro_name.pid), (0x2FC6, 0xF0FC));
        assert!(is_allowed_vid_pid(0x2972, 0x0055));
        let ka5 = match_ep0_candidate(Some(0x2972), Some(0x0055), "FiiO KA5").unwrap();
        assert_eq!(
            (ka5.vid, ka5.pid, ka5.brand, ka5.display_name),
            (0x2972, 0x0055, "FiiO", "FiiO KA5")
        );
        let ka5_name = match_ep0_candidate(None, None, "FiiO KA5").unwrap();
        assert_eq!((ka5_name.vid, ka5_name.pid), (0x2972, 0x0055));

        // Shared 301F PID must never be matched without a UA1s product identity.
        assert!(match_ep0_candidate(Some(0x20B1), Some(0x301F), "Shanling EH50").is_none());
        assert!(match_ep0_candidate(Some(0x20B1), Some(0x301F), "Shanling UA1s").is_some());

        // Present but unrecognized IDs must NOT fall back to the product name.
        assert!(match_ep0_candidate(Some(0x1234), Some(0x5678), "Shanling UA4").is_none());
        assert!(match_ep0_candidate(Some(0x20B1), Some(0x301F), "Shanling UA1s").is_some());
    }

    #[test]
    fn needs_guide_uses_pnp_identity_when_endpoint_has_no_vid_pid() {
        let mut dev = mock_device("USB Audio Device", None, None);
        assert!(needs_libusb0_guide(&dev).is_none());
        dev.usb_pnp = Some(UsbPnpIdentity {
            vid: 0x20B1,
            pid: 0x3026,
            product: Some("Shanling UA4".into()),
        });
        let c = needs_libusb0_guide(&dev).expect("PnP identity should enable guide");
        assert_eq!((c.vid, c.pid, c.brand), (0x20B1, 0x3026, "Shanling"));
    }

    #[test]
    fn parse_container_guid_accepts_formatted_guid_and_rejects_junk() {
        assert_eq!(
            parse_container_guid("{2a5f0c2b-7e1d-4a5f-9b8e-123456789abc}").unwrap(),
            "{2a5f0c2b-7e1d-4a5f-9b8e-123456789abc}"
        );
        assert!(parse_container_guid("<bad>").is_err());
        assert!(parse_container_guid("{2a5f0c2b-7e1d-4a5f-9b8e-123456789abz}").is_err());
        assert!(parse_container_guid("2a5f0c2b-7e1d-4a5f-9b8e-123456789abc").is_err());
    }

    #[test]
    fn cli_helper_ignores_normal_args_and_rejects_disallowed_vid_pid() {
        let normal = vec!["audioflow.exe".to_string(), "--minimized".to_string()];
        assert_eq!(maybe_handle_cli_helper_args(&normal), None);

        let bad = vec![
            "audioflow.exe".to_string(),
            CLI_INSTALL_ARG.to_string(),
            "046D".to_string(),
            "C52B".to_string(),
        ];
        assert_eq!(maybe_handle_cli_helper_args(&bad), Some(1));
    }

    #[test]
    fn helper_result_file_cannot_target_paths_outside_temp() {
        let good = std::env::temp_dir().join(format!(
            "AudioFlow-libusb0-res-test-{}.txt",
            std::process::id()
        ));
        let validated = validated_result_file(&good.to_string_lossy()).unwrap();
        assert_eq!(validated.file_name(), good.file_name());
        assert_eq!(
            validated.parent().unwrap(),
            std::fs::canonicalize(std::env::temp_dir())
                .unwrap()
                .as_path()
        );

        let outside = std::env::current_dir()
            .unwrap()
            .join("AudioFlow-libusb0-res-unsafe.txt");
        assert!(validated_result_file(&outside.to_string_lossy()).is_err());

        let wrong_name = std::env::temp_dir().join("arbitrary.txt");
        assert!(validated_result_file(&wrong_name.to_string_lossy()).is_err());

        #[cfg(windows)]
        {
            assert!(is_windows_user_temp_dir(Path::new(
                r"\\?\C:\Users\Alice\AppData\Local\Temp"
            )));
            assert!(!is_windows_user_temp_dir(Path::new(
                r"\\?\C:\Windows\System32"
            )));
            assert!(!is_windows_user_temp_dir(Path::new(
                r"\\?\C:\Users\Alice\AppData\Local\Temp\Subdir"
            )));
        }
    }

    #[cfg(windows)]
    #[test]
    fn embedded_libusb0_assets_are_non_empty_valid_pe_and_cat() {
        fn pe_machine(bytes: &[u8]) -> u16 {
            assert_eq!(&bytes[..2], b"MZ");
            let off = u32::from_le_bytes(bytes[0x3c..0x40].try_into().unwrap()) as usize;
            assert_eq!(&bytes[off..off + 4], b"PE\0\0");
            u16::from_le_bytes(bytes[off + 4..off + 6].try_into().unwrap())
        }
        #[cfg(target_arch = "x86_64")]
        const EXPECTED_MACHINE: u16 = 0x8664;
        #[cfg(target_arch = "aarch64")]
        const EXPECTED_MACHINE: u16 = 0xAA64;

        assert_eq!(pe_machine(LIBUSB0_SYS), EXPECTED_MACHINE);
        assert_eq!(pe_machine(LIBUSB0_DLL), EXPECTED_MACHINE);
        assert_eq!(pe_machine(INSTALL_FILTER_EXE), EXPECTED_MACHINE);
        assert!(LIBUSB0_CAT.len() > 1000);
    }

    fn mock_device(name: &str, vid: Option<u16>, pid: Option<u16>) -> UnifiedDevice {
        UnifiedDevice {
            device_key: "k".into(),
            endpoint_id: "{endpoint}".into(),
            name: name.into(),
            is_default: false,
            volume: 1.0,
            muted: false,
            volume_known: true,
            current_format: None,
            supported_formats: Vec::new(),
            vid,
            pid,
            manufacturer: None,
            product: Some(name.into()),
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
}
