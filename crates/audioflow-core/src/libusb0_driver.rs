//! Built-in signed `libusb-win32` (v1.4.0.2) UpperFilter driver installer & uninstaller
//! for EP0 Vendor Control Transfer DAC-AMPs (Tanchjim ComTrue & Shanling/ONIX/EarFun A-Gen).
//!
//! Security & UX design:
//! - AudioFlow itself stays a standard non-elevated desktop app.
//! - The official Microsoft WHQL catalog (`libusb0.cat`) + EV-signed x64 `libusb0.sys`,
//!   `libusb0.dll`, and `install-filter.exe` (LGPL v2.1, v1.4.0.2) are embedded directly
//!   into the binary so offline installation works with zero external vendor software.
//! - When the user clicks "Install Built-in Driver" (or "Uninstall"), AudioFlow spawns
//!   itself once with `ShellExecuteExW("runas")` using `--install-libusb0-filter` /
//!   `--uninstall-libusb0-filter`.
//! - Both caller and elevated worker enforce a strict allowlist of verified EP0 DAC VID:PIDs
//!   so this helper can never attach a filter driver to keyboards, mice, storage, or arbitrary USB devices.

use std::path::{Path, PathBuf};

use crate::drivers::shanling_agen::AGenModel;
use crate::drivers::tanchjim_luna::{match_luna_model, PID_LUNA, PID_LUNA_AT, PID_SPACE, TANCHJIM_COMTRUE_VID};
use crate::model::UnifiedDevice;

pub const LIBUSB0_VERSION: &str = "1.4.0.2";
pub const CLI_INSTALL_ARG: &str = "--install-libusb0-filter";
pub const CLI_UNINSTALL_ARG: &str = "--uninstall-libusb0-filter";

#[cfg(windows)]
const LIBUSB0_SYS: &[u8] = include_bytes!("../assets/libusb0/libusb0.sys");
#[cfg(windows)]
const LIBUSB0_DLL: &[u8] = include_bytes!("../assets/libusb0/libusb0.dll");
#[cfg(windows)]
const INSTALL_FILTER_EXE: &[u8] = include_bytes!("../assets/libusb0/install-filter.exe");
#[cfg(windows)]
const LIBUSB0_CAT: &[u8] = include_bytes!("../assets/libusb0/libusb0.cat");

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
    (0x20B1, 0x301F), // UA1s (shared XMOS PID; UI guards product name before invoking)
    (0x26B6, 0x60C0), // ONIX Alpha XI1
    (0x2FC6, 0xF0C0), // EarFun UA100
];

pub fn is_allowed_vid_pid(vid: u16, pid: u16) -> bool {
    ALLOWED_VID_PIDS.contains(&(vid, pid))
}

/// Matches a device to a known EP0 `libusb0`-backed DAC model by USB VID/PID (preferred)
/// or Tanchjim product-name fallback when Windows hasn't exposed VID/PID on the endpoint.
pub fn match_ep0_candidate(
    vid: Option<u16>,
    pid: Option<u16>,
    name: &str,
) -> Option<Ep0LibUsb0Candidate> {
    if let (Some(v), Some(p)) = (vid, pid) {
        if let Some(model_name) = match_luna_model(v, p) {
            return Some(Ep0LibUsb0Candidate {
                vid: v,
                pid: p,
                display_name: model_name,
                brand: "Tanchjim",
            });
        }
        if let Some(agen) = AGenModel::match_device(v, p, Some(name)) {
            return Some(Ep0LibUsb0Candidate {
                vid: v,
                pid: p,
                display_name: agen.display_model(),
                brand: agen.default_manufacturer(),
            });
        }
    }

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

    None
}

/// Returns `Some(candidate)` when `dev` is a known EP0 DAC that currently has NO active
/// hardware driver (i.e. missing the `libusb0` UpperFilter).
pub fn needs_libusb0_guide(dev: &UnifiedDevice) -> Option<Ep0LibUsb0Candidate> {
    if dev.capabilities.as_ref().is_some_and(|c| !c.is_software_eq) {
        return None;
    }
    match_ep0_candidate(dev.vid, dev.pid, &dev.name)
}

/// Returns `Some(candidate)` when `dev` is currently driven by one of our `libusb0` EP0 drivers
/// (`tanchjim_luna` or `shanling_agen`), enabling one-click filter uninstallation.
pub fn active_libusb0_device(dev: &UnifiedDevice) -> Option<Ep0LibUsb0Candidate> {
    let drv_id = dev.capabilities.as_ref().map(|c| c.driver_id.as_str())?;
    if drv_id != "tanchjim_luna" && drv_id != "shanling_agen" {
        return None;
    }
    match_ep0_candidate(dev.vid, dev.pid, &dev.name)
}

pub fn format_device_hwid(vid: u16, pid: u16) -> String {
    format!("USB\\Vid_{vid:04X}&Pid_{pid:04X}")
}

/// Checks if the current process was launched as an elevated `libusb0` CLI helper.
/// Call this at the very start of `main()` before acquiring single-instance locks or GPUI.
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
        if !is_allowed_vid_pid(vid, pid) {
            return Err(format!(
                "Refused: USB device {vid:04X}:{pid:04X} is not in the AudioFlow EP0 DAC allowlist"
            ));
        }
        if is_install {
            run_elevated_install_in_process(vid, pid)
        } else {
            run_elevated_uninstall_in_process(vid, pid)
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
            if let Some(p) = result_file {
                write_result_new(&p, &err);
            }
            Some(1)
        }
    }
}

/// Launches an elevated child copy of the current AudioFlow executable (one UAC prompt)
/// to install the built-in `libusb0` UpperFilter for the specified allowlisted DAC VID:PID.
pub fn launch_elevated_install(vid: u16, pid: u16) -> Result<(), DriverActionError> {
    launch_elevated_action(CLI_INSTALL_ARG, vid, pid)
}

/// Launches an elevated child copy of the current AudioFlow executable (one UAC prompt)
/// to remove the `libusb0` UpperFilter for the specified allowlisted DAC VID:PID.
pub fn launch_elevated_uninstall(vid: u16, pid: u16) -> Result<(), DriverActionError> {
    launch_elevated_action(CLI_UNINSTALL_ARG, vid, pid)
}

fn launch_elevated_action(mode_arg: &str, vid: u16, pid: u16) -> Result<(), DriverActionError> {
    if !is_allowed_vid_pid(vid, pid) {
        return Err(DriverActionError::Failed(format!(
            "Device {vid:04X}:{pid:04X} is not eligible for built-in libusb0 filter driver"
        )));
    }
    #[cfg(windows)]
    {
        win_impl::launch_elevated(mode_arg, vid, pid)
    }
    #[cfg(not(windows))]
    {
        let _ = (mode_arg, vid, pid);
        Err(DriverActionError::Failed(
            "Built-in libusb0 driver installation is only supported on Windows".to_string(),
        ))
    }
}

fn run_elevated_install_in_process(vid: u16, pid: u16) -> Result<(), String> {
    #[cfg(windows)]
    {
        win_impl::install_in_process(vid, pid)
    }
    #[cfg(not(windows))]
    {
        let _ = (vid, pid);
        Err("Only supported on Windows".to_string())
    }
}

fn run_elevated_uninstall_in_process(vid: u16, pid: u16) -> Result<(), String> {
    #[cfg(windows)]
    {
        win_impl::uninstall_in_process(vid, pid)
    }
    #[cfg(not(windows))]
    {
        let _ = (vid, pid);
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

#[cfg(windows)]
mod win_impl {
    use super::*;
    use crate::drivers::win_hid::utf16_z;
    use std::fs;
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_CANCELLED};
    use windows::Win32::Security::Cryptography::Catalog::{
        CryptCATAdminAcquireContext2, CryptCATAdminAddCatalog, CryptCATAdminReleaseCatalogContext,
        CryptCATAdminReleaseContext,
    };
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    use windows::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    fn unique_stamp() -> String {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("{}-{nanos}", std::process::id())
    }

    fn system_root() -> PathBuf {
        std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
    }

    fn stage_dir() -> Result<PathBuf, String> {
        let dir = std::env::temp_dir().join(format!("AudioFlow-libusb0-{}", unique_stamp()));
        fs::create_dir(&dir).map_err(|e| format!("Failed to create driver temp dir: {e}"))?;
        Ok(dir)
    }

    struct TempDirGuard(PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn install_whql_catalog_best_effort(cat_path: &Path) {
        let mut hcat_admin: isize = 0;
        let ok = unsafe {
            CryptCATAdminAcquireContext2(
                &mut hcat_admin,
                None,
                w!("SHA256"),
                None,
                0,
            )
            .is_ok()
        };
        if !ok || hcat_admin == 0 {
            return;
        }
        let cat_wide = utf16_z(&cat_path.display().to_string());
        let base_wide = utf16_z("audioflow_libusb0.cat");
        let hcat_info = unsafe {
            CryptCATAdminAddCatalog(
                hcat_admin,
                PCWSTR(cat_wide.as_ptr()),
                PCWSTR(base_wide.as_ptr()),
                0,
            )
        };
        if hcat_info != 0 {
            unsafe {
                let _ = CryptCATAdminReleaseCatalogContext(hcat_admin, hcat_info, 0);
            }
        }
        unsafe {
            let _ = CryptCATAdminReleaseContext(hcat_admin, 0);
        }
    }

    fn copy_system_binary(dest: &Path, expected_bytes: &[u8]) -> Result<(), String> {
        if let Ok(existing) = fs::read(dest) {
            if existing == expected_bytes {
                return Ok(());
            }
        }
        fs::write(dest, expected_bytes)
            .map_err(|e| format!("Failed to install verified {}: {e}", dest.display()))
    }

    fn run_install_filter(exe: &Path, args: &[&str]) -> Result<(), String> {
        let output = Command::new(exe)
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("Failed to execute install-filter.exe: {e}"))?;
        if output.status.success() {
            return Ok(());
        }
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let detail = [stderr, stdout]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" | ");
        let code = output.status.code().unwrap_or(-1);
        if detail.is_empty() {
            Err(format!("install-filter.exe exited with code {code}"))
        } else {
            Err(format!("install-filter.exe failed ({code}): {detail}"))
        }
    }

    pub fn install_in_process(vid: u16, pid: u16) -> Result<(), String> {
        let stage = stage_dir()?;
        let _guard = TempDirGuard(stage.clone());

        let cat_path = stage.join("libusb0.cat");
        let sys_stage = stage.join("libusb0.sys");
        let dll_stage = stage.join("libusb0.dll");
        let exe_stage = stage.join("install-filter.exe");

        fs::write(&cat_path, LIBUSB0_CAT).map_err(|e| format!("Stage libusb0.cat failed: {e}"))?;
        fs::write(&sys_stage, LIBUSB0_SYS).map_err(|e| format!("Stage libusb0.sys failed: {e}"))?;
        fs::write(&dll_stage, LIBUSB0_DLL).map_err(|e| format!("Stage libusb0.dll failed: {e}"))?;
        fs::write(&exe_stage, INSTALL_FILTER_EXE)
            .map_err(|e| format!("Stage install-filter.exe failed: {e}"))?;

        // 1. Register the Microsoft WHQL-signed catalog (best-effort; sys also has EV Authenticode)
        install_whql_catalog_best_effort(&cat_path);

        // 2. Place signed kernel driver & runtime DLL into System32 (matching official libusb-win32)
        let sysroot = system_root();
        let sys_dest = sysroot.join("System32").join("drivers").join("libusb0.sys");
        let dll_dest = sysroot.join("System32").join("libusb0.dll");
        copy_system_binary(&sys_dest, LIBUSB0_SYS)?;
        copy_system_binary(&dll_dest, LIBUSB0_DLL)?;

        // 3. Attach libusb0 UpperFilter ONLY to this exact VID:PID and restart the USB device
        let dev_arg = format!("--device={}", format_device_hwid(vid, pid));
        run_install_filter(&exe_stage, &["install", &dev_arg])
    }

    pub fn uninstall_in_process(vid: u16, pid: u16) -> Result<(), String> {
        let stage = stage_dir()?;
        let _guard = TempDirGuard(stage.clone());

        let dll_stage = stage.join("libusb0.dll");
        let exe_stage = stage.join("install-filter.exe");
        fs::write(&dll_stage, LIBUSB0_DLL).map_err(|e| format!("Stage libusb0.dll failed: {e}"))?;
        fs::write(&exe_stage, INSTALL_FILTER_EXE)
            .map_err(|e| format!("Stage install-filter.exe failed: {e}"))?;

        let dev_arg = format!("--device={}", format_device_hwid(vid, pid));
        run_install_filter(&exe_stage, &["uninstall", &dev_arg])
    }

    pub fn launch_elevated(
        mode_arg: &str,
        vid: u16,
        pid: u16,
    ) -> Result<(), DriverActionError> {
        let exe = std::env::current_exe().map_err(|e| {
            DriverActionError::Failed(format!("Failed to locate current executable: {e}"))
        })?;
        let res_path = std::env::temp_dir()
            .join(format!("AudioFlow-libusb0-res-{}.txt", unique_stamp()));

        let exe_w = utf16_z(&exe.display().to_string());
        let params = format!(
            "{mode_arg} {vid:04X} {pid:04X} \"{}\"",
            res_path.display()
        );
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
        if !sei.hProcess.is_invalid() {
            unsafe {
                WaitForSingleObject(sei.hProcess, INFINITE);
                let _ = GetExitCodeProcess(sei.hProcess, &mut exit_code);
                let _ = CloseHandle(sei.hProcess);
            }
        }

        let msg = fs::read_to_string(&res_path).unwrap_or_default();
        let _ = fs::remove_file(&res_path);

        if exit_code == 0 {
            Ok(())
        } else {
            let trimmed = msg.trim();
            Err(DriverActionError::Failed(if trimmed.is_empty() {
                format!("Driver helper exited with code {exit_code}")
            } else {
                trimmed.to_string()
            }))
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
        // Allowed Shanling / ONIX / EarFun A-Gen
        assert!(is_allowed_vid_pid(0x20B1, 0x3026));
        assert!(is_allowed_vid_pid(0x26B6, 0x60C0));
        assert!(is_allowed_vid_pid(0x2FC6, 0xF0C0));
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
        assert_eq!(&LIBUSB0_SYS[..2], b"MZ");
        assert_eq!(&LIBUSB0_DLL[..2], b"MZ");
        assert_eq!(&INSTALL_FILTER_EXE[..2], b"MZ");
        assert!(LIBUSB0_CAT.len() > 1000);
    }
}
