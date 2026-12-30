use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use crate::model::UpdateCheckResult;

pub const GITHUB_REPO_URL: &str = "https://github.com/wyr12353/AudioFlow";
const REPO_SLUG: &str = "wyr12353/AudioFlow";
pub const DOWNLOAD_CANCELED_ERR: &str = "__AUDIOFLOW_CANCELED__";
const HTTP_TIMED_OUT_ERR: &str = "HTTP response timed out";
const STAGING_DIR_PREFIX: &str = "audioflow-update-";
const STALE_STAGING_MIN_AGE: Duration = Duration::from_secs(10 * 60);
const STALE_STAGING_MAX_ENTRIES: usize = 64;

/// Checks the durable wall-clock budget for an HTTP response read and the
/// shared cancellation flag. Returns the remaining budget (when a deadline is
/// configured) so callers can tighten individual receive timeouts.
fn check_http_budget(
    deadline: Option<Instant>,
    cancel: Option<&AtomicBool>,
    now: Instant,
) -> Result<Option<Duration>, String> {
    if cancel.is_some_and(|flag| flag.load(AtomicOrdering::Relaxed)) {
        return Err(DOWNLOAD_CANCELED_ERR.to_string());
    }
    match deadline {
        Some(deadline) if now >= deadline => Err(HTTP_TIMED_OUT_ERR.to_string()),
        Some(deadline) => Ok(Some(deadline.saturating_duration_since(now))),
        None => Ok(None),
    }
}

fn deadline_from_timeouts(timeouts: Option<RequestTimeouts>) -> Option<Instant> {
    let total_ms = timeouts.map(|t| t.total_ms).unwrap_or(0);
    (total_ms > 0)
        .then(|| Instant::now() + Duration::from_millis(u64::from(total_ms)))
}

fn validate_pe_executable(path: &Path) -> Result<(), String> {
    use std::io::{Read, Seek, SeekFrom};

    let metadata =
        fs::metadata(path).map_err(|error| format!("Executable file unreadable: {error}"))?;
    if metadata.len() < 1_000_000 {
        return Err(format!(
            "Downloaded file is too small ({} bytes)",
            metadata.len()
        ));
    }
    let mut file =
        fs::File::open(path).map_err(|error| format!("Failed to open executable: {error}"))?;
    let mut dos_header = [0_u8; 64];
    file.read_exact(&mut dos_header)
        .map_err(|error| format!("Failed to inspect executable: {error}"))?;
    if &dos_header[..2] != b"MZ" {
        return Err("Downloaded file is not a Windows executable".to_string());
    }
    let pe_offset = u32::from_le_bytes([
        dos_header[0x3c],
        dos_header[0x3d],
        dos_header[0x3e],
        dos_header[0x3f],
    ]);
    file.seek(SeekFrom::Start(u64::from(pe_offset)))
        .map_err(|error| format!("Failed to inspect executable: {error}"))?;
    let mut pe_header = [0_u8; 26];
    file.read_exact(&mut pe_header)
        .map_err(|_| "Downloaded file has an invalid PE header".to_string())?;
    if &pe_header[..4] != b"PE\0\0" {
        return Err("Downloaded file has an invalid PE header".to_string());
    }
    let machine = u16::from_le_bytes([pe_header[4], pe_header[5]]);
    // Inno Setup's bootstrap is typically x86 even for a 64-bit payload; accept x86, x64, and ARM64.
    if !matches!(machine, 0x014c | 0x8664 | 0xAA64) {
        return Err(format!(
            "Downloaded executable targets an unsupported CPU (0x{machine:04x})"
        ));
    }
    let optional_magic = u16::from_le_bytes([pe_header[24], pe_header[25]]);
    if optional_magic != 0x10b && optional_magic != 0x20b {
        return Err("Downloaded executable has an unsupported PE optional header".to_string());
    }
    Ok(())
}
/// Per-request timeouts so an unavailable GitHub endpoint reports an error
/// quickly instead of hanging on WinHTTP's 60-second defaults.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RequestTimeouts {
    pub resolve_ms: i32,
    pub connect_ms: i32,
    pub send_ms: i32,
    pub receive_ms: i32,
    /// Overall wall-clock budget for text responses (0 = unlimited). Per-recv
    /// timeouts alone do not bound a slow trickle because each chunk resets them.
    pub total_ms: u32,
}

const UPDATE_CHECK_TIMEOUTS: RequestTimeouts = RequestTimeouts {
    resolve_ms: 2000,
    connect_ms: 2500,
    send_ms: 3000,
    receive_ms: 4000,
    total_ms: 12_000,
};

const UPDATE_DOWNLOAD_TIMEOUTS: RequestTimeouts = RequestTimeouts {
    resolve_ms: 4000,
    connect_ms: 5000,
    send_ms: 8000,
    receive_ms: 20_000,
    // Text reads (e.g. AutoEQ JSON) share this budget; binary installer
    // downloads ignore total_ms and rely on the cancel flag instead.
    total_ms: 60_000,
};

const UPDATE_CHECKSUM_TIMEOUTS: RequestTimeouts = RequestTimeouts {
    resolve_ms: 4000,
    connect_ms: 5000,
    send_ms: 8000,
    receive_ms: 4000,
    total_ms: 45_000,
};

#[derive(Debug, Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    body: Option<String>,
    html_url: String,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Option<String>,
}

fn parse_semver(raw: &str) -> Option<SemVer> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    // Drop build metadata (+sha) which never participates in precedence
    let trimmed = trimmed.split('+').next().unwrap_or(trimmed);
    let (core, pre) = match trimmed.split_once('-') {
        Some((c, p)) => (c, Some(p.to_string())),
        None => (trimmed, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some(SemVer {
        major,
        minor,
        patch,
        pre,
    })
}

/// Compares two prerelease identifiers per semver §11.4: dot-separated fields compared
/// numerically when both are numeric, otherwise ASCII. This is what makes `beta.10 > beta.2`,
/// which plain string ordering gets backwards.
fn cmp_prerelease(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let mut ai = a.split('.');
    let mut bi = b.split('.');
    loop {
        match (ai.next(), bi.next()) {
            (None, None) => return Ordering::Equal,
            // A shorter identifier set has lower precedence
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
                    (Ok(nx), Ok(ny)) => nx.cmp(&ny),
                    // Numeric identifiers always have lower precedence than alphanumeric ones
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => x.cmp(y),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater, // 0.2.0 > 0.2.0-beta.1
                (Some(_), None) => Ordering::Less,    // 0.2.0-beta.1 < 0.2.0
                (Some(a), Some(b)) => cmp_prerelease(a, b),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    let (Some(cur), Some(cand)) = (parse_semver(current), parse_semver(candidate)) else {
        return false;
    };
    cand > cur
}

fn current_installer_arch_tag() -> &'static str {
    #[cfg(target_arch = "aarch64")]
    {
        "arm64"
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        "x64"
    }
}

fn pick_installer_asset_for_arch<'a>(
    assets: &'a [GitHubAsset],
    arch: &str,
    portable: bool,
) -> Option<&'a GitHubAsset> {
    if portable {
        let zip_suffix = format!("_{arch}.zip");
        let legacy_zip_suffix = format!("_{arch}-portable.zip");
        return assets
            .iter()
            .find(|a| a.name.to_ascii_lowercase().ends_with(&zip_suffix))
            .or_else(|| {
                assets
                    .iter()
                    .find(|a| a.name.to_ascii_lowercase().ends_with(&legacy_zip_suffix))
            });
    }
    let arch_suffix = format!("_{arch}-setup.exe");
    if let Some(exact) = assets
        .iter()
        .find(|a| a.name.to_ascii_lowercase().ends_with(&arch_suffix))
    {
        return Some(exact);
    }
    // Never fall back to an x64-only installer on ARM64: Inno's `ArchitecturesAllowed=x64os`
    // rejects it at launch. On x64, keep legacy fallback for older single-arch releases.
    if arch == "x64" {
        return assets
            .iter()
            .find(|a| {
                let lc = a.name.to_ascii_lowercase();
                lc.ends_with("-setup.exe") && !lc.ends_with("_arm64-setup.exe")
            })
            .or_else(|| {
                assets.iter().find(|a| {
                    let lc = a.name.to_ascii_lowercase();
                    lc.ends_with(".exe") && !lc.contains("_arm64")
                })
            });
    }
    None
}

fn pick_installer_asset(assets: &[GitHubAsset]) -> Option<&GitHubAsset> {
    pick_installer_asset_for_arch(
        assets,
        current_installer_arch_tag(),
        crate::storage::is_portable_mode(),
    )
}

fn pick_checksum_asset(assets: &[GitHubAsset]) -> Option<&GitHubAsset> {
    assets.iter().find(|a| {
        let lc = a.name.to_ascii_lowercase();
        lc == "sha256sums.txt" || lc == "sha256sums"
    })
}

fn to_check_result(current_version: &str, rel: GitHubRelease) -> UpdateCheckResult {
    let latest_version = rel
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    let has_update = is_newer_version(current_version, &latest_version);
    let asset = pick_installer_asset(&rel.assets);
    let checksum = pick_checksum_asset(&rel.assets);
    UpdateCheckResult {
        current_version: current_version.trim_start_matches(['v', 'V']).to_string(),
        latest_version,
        has_update,
        is_prerelease: rel.prerelease,
        release_notes: rel.body.unwrap_or_default().trim().to_string(),
        release_url: rel.html_url,
        asset_name: asset.map(|a| a.name.clone()),
        asset_url: asset.map(|a| a.browser_download_url.clone()),
        asset_size: asset.map(|a| a.size).unwrap_or(0),
        checksum_url: checksum.map(|c| c.browser_download_url.clone()),
        published_at: rel.published_at,
    }
}

#[derive(Debug, Deserialize)]
struct GitHubWebLatest {
    tag_name: String,
}

fn parse_web_latest_json(current_version: &str, body: &str) -> Result<UpdateCheckResult, String> {
    let parsed: GitHubWebLatest =
        serde_json::from_str(body).map_err(|e| format!("Invalid GitHub web release JSON: {e}"))?;
    let tag = parsed.tag_name.trim().to_string();
    let latest_version = tag.trim_start_matches(['v', 'V']).to_string();
    let arch = current_installer_arch_tag();
    let asset_name = if crate::storage::is_portable_mode() {
        format!("AudioFlow_{latest_version}_{arch}.zip")
    } else {
        format!("AudioFlow_{latest_version}_{arch}-setup.exe")
    };
    let asset_url = format!("{GITHUB_REPO_URL}/releases/download/{tag}/{asset_name}");
    let checksum_url = format!("{GITHUB_REPO_URL}/releases/download/{tag}/SHA256SUMS.txt");
    Ok(UpdateCheckResult {
        current_version: current_version.trim_start_matches(['v', 'V']).to_string(),
        has_update: is_newer_version(current_version, &latest_version),
        latest_version,
        is_prerelease: tag.contains('-'),
        release_notes: String::new(),
        release_url: format!("{GITHUB_REPO_URL}/releases/tag/{tag}"),
        asset_name: Some(asset_name),
        asset_url: Some(asset_url),
        asset_size: 0,
        checksum_url: Some(checksum_url),
        published_at: None,
    })
}

fn parse_api_releases(
    current_version: &str,
    include_pre: bool,
    body: &str,
) -> Result<UpdateCheckResult, String> {
    if include_pre {
        let releases: Vec<GitHubRelease> =
            serde_json::from_str(body).map_err(|e| format!("Invalid GitHub releases JSON: {e}"))?;
        let best = releases
            .into_iter()
            .filter(|r| !r.draft)
            .max_by(|a, b| parse_semver(&a.tag_name).cmp(&parse_semver(&b.tag_name)))
            .ok_or_else(|| "No published releases found".to_string())?;
        Ok(to_check_result(current_version, best))
    } else {
        let rel: GitHubRelease =
            serde_json::from_str(body).map_err(|e| format!("Invalid GitHub release JSON: {e}"))?;
        Ok(to_check_result(current_version, rel))
    }
}

pub fn check_for_updates(
    current_version: &str,
    channel: &str,
) -> Result<UpdateCheckResult, String> {
    let include_pre = channel == "prerelease";
    let api_path = if include_pre {
        format!("/repos/{REPO_SLUG}/releases?per_page=10")
    } else {
        format!("/repos/{REPO_SLUG}/releases/latest")
    };

    let direct_api = http_get_host_json(
        "api.github.com",
        &api_path,
        "application/vnd.github+json",
        current_version,
    )
    .and_then(|body| parse_api_releases(current_version, include_pre, &body));
    match direct_api {
        Ok(res) => Ok(res),
        Err(api_error) => {
            if include_pre || !api_error.contains("rate limit") {
                return Err(format!("GitHub update check failed: API: {api_error}"));
            }
            // GitHub API may reject rate-limited clients quickly. The official
            // release page exposes the same stable-release metadata as JSON.
            let web_path = format!("/{REPO_SLUG}/releases/latest");
            http_get_host_json("github.com", &web_path, "application/json", current_version)
            .and_then(|body| parse_web_latest_json(current_version, &body))
            .map_err(|web_error| {
                format!("GitHub update check failed: API: {api_error}; web: {web_error}")
            })
        }
    }
}

fn sanitized_asset_file_name(asset_name: &str) -> String {
    let safe_name: String = asset_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    if safe_name.to_ascii_lowercase().ends_with(".exe") {
        safe_name
    } else {
        "AudioFlow-update-setup.exe".to_string()
    }
}

fn unique_installer_file_name(asset_name: &str) -> String {
    let base = sanitized_asset_file_name(asset_name);
    let stem = if base.len() >= 4 && base[base.len() - 4..].eq_ignore_ascii_case(".exe") {
        &base[..base.len() - 4]
    } else {
        &base
    };
    format!("{stem}-{}.exe", random_hex(6))
}

fn fill_random(buf: &mut [u8]) {
    #[cfg(windows)]
    {
        use windows::Win32::Security::Cryptography::{
            BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        };
        let status = unsafe { BCryptGenRandom(None, buf, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
        if status.0 >= 0 {
            return;
        }
    }
    static FALLBACK_COUNTER: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(1);
    let mut seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
        ^ (u64::from(std::process::id()) << 32)
        ^ FALLBACK_COUNTER
            .fetch_add(1, AtomicOrdering::Relaxed)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15);
    for byte in buf {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        *byte = seed as u8;
    }
}

fn random_hex(byte_count: usize) -> String {
    let mut buf = vec![0u8; byte_count];
    fill_random(&mut buf);
    let mut out = String::with_capacity(byte_count * 2);
    for byte in buf {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn create_private_dir(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{HLOCAL, LocalFree};
        use windows::Win32::Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
        };
        use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
        use windows::Win32::Storage::FileSystem::CreateDirectoryW;

        // Private DACL granting SYSTEM, Administrators, and Owner Full Access
        // while blocking other local non-admin users.
        let sddl = crate::drivers::win_hid::utf16_z(
            "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;OW)",
        );
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        let converted = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )
        };
        if converted.is_ok() {
            let attributes = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor.0,
                bInheritHandle: false.into(),
            };
            let path_w = crate::drivers::win_hid::utf16_z(&path.to_string_lossy());
            let result = unsafe { CreateDirectoryW(PCWSTR(path_w.as_ptr()), Some(&attributes)) };
            unsafe {
                let _ = LocalFree(Some(HLOCAL(descriptor.0)));
            }
            return result.map_err(|e| format!("Failed to create private staging directory: {e}"));
        }
    }
    fs::create_dir(path).map_err(|e| format!("Failed to create staging directory: {e}"))
}

fn create_unique_staging_dir() -> Result<PathBuf, String> {
    let root = std::env::temp_dir();
    for _ in 0..8 {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let name = format!(
            "{STAGING_DIR_PREFIX}{}-{millis}-{}",
            std::process::id(),
            random_hex(8)
        );
        let dir = root.join(name);
        match create_private_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(_) if dir.exists() => continue,
            Err(error) => return Err(error),
        }
    }
    Err("Failed to allocate a unique update staging directory".to_string())
}

fn is_managed_staging_dir(dir: &Path) -> bool {
    if dir
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return false;
    }
    let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if !name.starts_with(STAGING_DIR_PREFIX) {
        return false;
    }
    dir.parent()
        .is_some_and(|parent| parent.starts_with(std::env::temp_dir()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateStaging {
    dir: PathBuf,
    installer_path: PathBuf,
}

impl UpdateStaging {
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn installer_path(&self) -> &Path {
        &self.installer_path
    }

    /// Best-effort cleanup for a staging directory that has not been handed to
    /// the updater helper yet.
    pub fn cleanup(&self) {
        cleanup_staging_dir(&self.dir);
    }
}

/// Creates a fresh, private, randomly named staging directory under the user's
/// temp folder for one update attempt. The installer file name also carries a
/// random suffix so predictable paths are not reused.
pub fn prepare_update_staging_dir(asset_name: &str) -> Result<UpdateStaging, String> {
    let dir = create_unique_staging_dir()?;
    let installer_path = dir.join(unique_installer_file_name(asset_name));
    Ok(UpdateStaging {
        dir,
        installer_path,
    })
}

/// Removes a managed staging directory (and its contents) created by
/// `prepare_update_staging_dir`. Refuses to touch unrelated paths.
pub fn cleanup_staging_dir(dir: &Path) {
    if !is_managed_staging_dir(dir) {
        return;
    }
    let _ = fs::remove_dir_all(dir);
}

/// Compatibility helper for older callers: returns a path inside a unique
/// per-process staging directory. New code should call
/// `prepare_update_staging_dir` once per update attempt.
pub fn update_temp_path(asset_name: &str) -> PathBuf {
    static COMPAT_STAGING: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let staging = COMPAT_STAGING.get_or_init(|| {
        create_unique_staging_dir().unwrap_or_else(|_| update_staging_dir())
    });
    staging.join(sanitized_asset_file_name(asset_name))
}

/// Legacy fixed location retained only for best-effort cleanup of leftovers
/// created by older builds. New staging never writes here.
pub fn update_staging_dir() -> PathBuf {
    std::env::temp_dir().join("AudioFlow").join("updates")
}

fn replace_file_atomic(src: &Path, dest: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::{
            MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        };
        let src_w = crate::drivers::win_hid::utf16_z(&src.to_string_lossy());
        let dest_w = crate::drivers::win_hid::utf16_z(&dest.to_string_lossy());
        unsafe {
            MoveFileExW(
                PCWSTR(src_w.as_ptr()),
                PCWSTR(dest_w.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        }
        .map_err(|e| format!("atomic replace failed: {e}"))
    }
    #[cfg(not(windows))]
    {
        fs::rename(src, dest).map_err(|e| format!("atomic replace failed: {e}"))
    }
}

fn unique_partial_path(dest: &Path) -> PathBuf {
    let mut name = dest
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "download".into());
    name.push(format!(".{}.dlpart", random_hex(6)));
    dest.with_file_name(name)
}

/// Deletes a staging directory only if its helper binary (and other files) can
/// actually be removed. Running helpers keep the file locked, so we check them
/// first and abort before touching the installer needed for retry.
fn try_remove_stale_staging_dir(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    let entries: Vec<_> = entries.flatten().collect();
    for entry in &entries {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("audioflow-updater-") && name.ends_with(".exe") {
            let path = entry.path();
            if fs::remove_file(&path).is_err() && path.exists() {
                return false;
            }
        }
    }
    for entry in entries {
        let path = entry.path();
        let removed = if path.is_dir() {
            fs::remove_dir_all(&path).is_ok()
        } else {
            fs::remove_file(&path).is_ok() || !path.exists()
        };
        if !removed {
            return false;
        }
    }
    fs::remove_dir(dir).is_ok()
}

fn cleanup_stale_staging_dirs_in(
    root: &Path,
    min_age: Duration,
    max_entries: usize,
    current_pid: u32,
    mut pid_is_alive: impl FnMut(u32) -> bool,
) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let now = SystemTime::now();
    let max_scan = max_entries.saturating_mul(64).max(4_096);
    let mut matched = 0usize;
    for (scanned, entry) in entries.flatten().enumerate() {
        if scanned >= max_scan || matched >= max_entries {
            break;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some(rest) = name.strip_prefix(STAGING_DIR_PREFIX) else {
            continue;
        };
        matched += 1;
        let Some(pid) = rest.split('-').next().and_then(|p| p.parse::<u32>().ok()) else {
            continue;
        };
        if pid == current_pid || pid_is_alive(pid) {
            continue;
        }
        let too_young = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|modified| now.duration_since(modified).ok())
            .is_none_or(|age| age < min_age);
        if too_young {
            continue;
        }
        let _ = try_remove_stale_staging_dir(&entry.path());
    }
}

#[cfg(windows)]
fn process_is_alive(pid: u32) -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    const STILL_ACTIVE: u32 = 259;
    if pid == 0 {
        return false;
    }
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut code = 0u32;
        let alive = GetExitCodeProcess(handle, &mut code).is_ok() && code == STILL_ACTIVE;
        let _ = CloseHandle(handle);
        alive
    }
}

#[cfg(not(windows))]
fn process_is_alive(_pid: u32) -> bool {
    false
}

fn source_label(url: &str) -> String {
    if url.starts_with(&format!("{GITHUB_REPO_URL}/")) {
        return "GitHub".to_string();
    }
    url.strip_prefix("https://")
        .and_then(|rest| rest.split('/').next())
        .unwrap_or("GitHub")
        .to_string()
}

pub fn is_trusted_release_url(url: &str) -> bool {
    url.starts_with(&format!("{GITHUB_REPO_URL}/"))
        || url.starts_with("https://objects.githubusercontent.com/")
}

pub fn parse_sha256sums_entry(text: &str, asset_name: &str) -> Option<String> {
    let target = Path::new(asset_name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(asset_name)
        .trim();
    if target.is_empty() {
        return None;
    }
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let Some(hash) = parts.next().map(str::trim) else {
            continue;
        };
        let Some(raw_file) = parts.next() else {
            continue;
        };
        let file = raw_file
            .trim()
            .trim_start_matches('*')
            .trim_start_matches("./");
        let file_base = Path::new(file)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(file);
        if hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
            && file_base.eq_ignore_ascii_case(target)
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn sha256_file_hex(path: &Path) -> Result<String, String> {
    #[cfg(windows)]
    {
        win_net::sha256_file_hex(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err("SHA-256 verification is only supported on Windows".to_string())
    }
}

/// Fetches `SHA256SUMS.txt` from the official GitHub release.
fn fetch_checksum_text(
    url: &str,
    current_version: &str,
    cancel: Option<&AtomicBool>,
) -> Result<String, String> {
    http_get_url_text(
        url,
        "text/plain",
        current_version,
        Some(UPDATE_CHECKSUM_TIMEOUTS),
        cancel,
    )
    .map_err(|error| {
        if error == DOWNLOAD_CANCELED_ERR {
            error
        } else {
            format!("{}: {error}", source_label(url))
        }
    })
}

/// Verifies a downloaded update installer against `SHA256SUMS.txt` (fail-closed).
/// Deletes `dest` immediately if checksum metadata is missing, untrusted, or mismatched.
/// Returns the verified SHA-256 so callers can hand the exact checked value to the
/// privileged helper instead of re-hashing a file that may have been replaced.
pub fn verify_update_checksum(
    dest: &Path,
    asset_name: &str,
    checksum_url: Option<&str>,
    current_version: &str,
) -> Result<String, String> {
    verify_update_checksum_cancellable(dest, asset_name, checksum_url, current_version, None)
}

/// Cancellable variant of `verify_update_checksum`. Returns `DOWNLOAD_CANCELED_ERR`
/// when `cancel` is set, and always deletes the downloaded installer on any failure.
pub fn verify_update_checksum_cancellable(
    dest: &Path,
    asset_name: &str,
    checksum_url: Option<&str>,
    current_version: &str,
    cancel: Option<&AtomicBool>,
) -> Result<String, String> {
    let is_canceled = || cancel.is_some_and(|flag| flag.load(AtomicOrdering::Acquire));
    let verify = || -> Result<String, String> {
        if is_canceled() {
            return Err(DOWNLOAD_CANCELED_ERR.to_string());
        }
        let Some(url) = checksum_url.filter(|u| !u.trim().is_empty()) else {
            return Err(
                "Release did not provide SHA256SUMS.txt; aborted installer execution for security"
                    .to_string(),
            );
        };
        if !is_trusted_release_url(url) {
            return Err("Checksum URL is outside the trusted GitHub release origin".to_string());
        }
        #[cfg(windows)]
        let sums_text = fetch_checksum_text(url, current_version, cancel).map_err(|error| {
            if error == DOWNLOAD_CANCELED_ERR || is_canceled() {
                DOWNLOAD_CANCELED_ERR.to_string()
            } else {
                format!("Failed to fetch SHA256SUMS.txt for installer verification: {error}")
            }
        })?;
        #[cfg(not(windows))]
        let sums_text: String = {
            let _ = (current_version, cancel);
            return Err("Update verification is only supported on Windows".to_string());
        };
        if is_canceled() {
            return Err(DOWNLOAD_CANCELED_ERR.to_string());
        }
        let Some(expected) = parse_sha256sums_entry(&sums_text, asset_name) else {
            return Err(format!(
                "SHA256SUMS.txt does not contain a checksum entry for {asset_name}"
            ));
        };
        if is_canceled() {
            return Err(DOWNLOAD_CANCELED_ERR.to_string());
        }
        let actual = sha256_file_hex(dest)?;
        if is_canceled() {
            return Err(DOWNLOAD_CANCELED_ERR.to_string());
        }
        if actual != expected {
            return Err(format!(
                "Installer SHA-256 checksum mismatch (expected {expected}, got {actual})"
            ));
        }
        Ok(actual)
    };
    verify().inspect_err(|_| {
        let _ = fs::remove_file(dest);
    })
}

pub const SELF_UPDATE_UI_ARG: &str = "--self-update-ui";
const SELF_UPDATER_EXE_NAME: &str = "audioflow-updater.exe";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfUpdateUiArgs {
    pub installer_path: PathBuf,
    pub expected_sha256: String,
    pub target_version: String,
    pub current_version: String,
    pub install_dir: PathBuf,
    pub parent_pid: Option<u32>,
}

/// Parses `--self-update-ui --installer <path> --sha256 <hex> --version <ver> --current <cur> --install-dir <dir> [--parent-pid <pid>]`.
pub fn parse_self_update_ui_args(args: &[String]) -> Option<SelfUpdateUiArgs> {
    if !args.iter().any(|a| a == SELF_UPDATE_UI_ARG) {
        return None;
    }
    let mut installer_path: Option<PathBuf> = None;
    let mut expected_sha256: Option<String> = None;
    let mut target_version = String::new();
    let mut current_version = crate::APP_VERSION.to_string();
    let mut install_dir: Option<PathBuf> = None;
    let mut parent_pid: Option<u32> = None;

    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--installer" if i + 1 < args.len() => {
                installer_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--sha256" if i + 1 < args.len() => {
                expected_sha256 = Some(args[i + 1].trim().to_string());
                i += 2;
            }
            "--version" if i + 1 < args.len() => {
                target_version = args[i + 1].trim().trim_start_matches(['v', 'V']).to_string();
                i += 2;
            }
            "--current" if i + 1 < args.len() => {
                current_version = args[i + 1].trim().trim_start_matches(['v', 'V']).to_string();
                i += 2;
            }
            "--install-dir" if i + 1 < args.len() => {
                install_dir = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--parent-pid" if i + 1 < args.len() => {
                parent_pid = args[i + 1].parse::<u32>().ok();
                i += 2;
            }
            _ => i += 1,
        }
    }

    let installer_path = installer_path.filter(|p| !p.as_os_str().is_empty())?;
    let expected_sha256 = expected_sha256.filter(|s| !s.is_empty())?;
    let install_dir = install_dir.or_else(|| {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|d| d.join("AudioFlow"))
    })?;
    Some(SelfUpdateUiArgs {
        installer_path,
        expected_sha256,
        target_version,
        current_version,
        install_dir,
        parent_pid,
    })
}

pub fn download_update_installer<F>(
    url: &str,
    dest: &Path,
    current_version: &str,
    on_progress: F,
) -> Result<(), String>
where
    F: FnMut(u64, u64),
{
    download_update_installer_cancellable(url, dest, current_version, None, on_progress)
}

pub fn download_update_installer_cancellable<F>(
    url: &str,
    dest: &Path,
    current_version: &str,
    cancel: Option<&AtomicBool>,
    mut on_progress: F,
) -> Result<(), String>
where
    F: FnMut(u64, u64),
{
    if !is_trusted_release_url(url) {
        return Err("Update URL is outside the trusted GitHub release origin".to_string());
    }
    download_https_pe_installer_with_timeouts(
        url,
        dest,
        current_version,
        cancel,
        Some(UPDATE_DOWNLOAD_TIMEOUTS),
        &mut on_progress,
    )
    .map_err(|error| {
        if error == DOWNLOAD_CANCELED_ERR {
            error
        } else {
            format!("Failed to download update from GitHub: {error}")
        }
    })
}

pub(crate) fn download_https_pe_installer_with_timeouts<F>(
    url: &str,
    dest: &Path,
    version: &str,
    cancel: Option<&AtomicBool>,
    timeouts: Option<RequestTimeouts>,
    on_progress: F,
) -> Result<(), String>
where
    F: FnMut(u64, u64),
{
    #[cfg(windows)]
    {
        win_net::download_https_url(url, dest, version, cancel, timeouts, on_progress)
    }
    #[cfg(not(windows))]
    {
        let _ = (url, dest, version, cancel, timeouts, on_progress);
        Err("HTTPS download is only supported on Windows".to_string())
    }
}

pub(crate) fn shell_open_target(target: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        win_net::shell_open(target)
    }
    #[cfg(not(windows))]
    {
        let _ = target;
        Err("Opening external targets is only supported on Windows".to_string())
    }
}

pub fn verify_installer_before_exec(
    installer_path: &Path,
    expected_sha256: &str,
) -> Result<(), String> {
    validate_pe_executable(installer_path)?;
    let expected_sha256 = expected_sha256.trim();
    if expected_sha256.len() != 64
        || !expected_sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err("Refusing to launch an update with an invalid verified SHA-256".to_string());
    }
    let actual_sha256 = sha256_file_hex(installer_path)?;
    if !actual_sha256.eq_ignore_ascii_case(expected_sha256) {
        return Err(format!(
            "Installer SHA-256 changed before execution (expected {expected_sha256}, got {actual_sha256})"
        ));
    }
    Ok(())
}

/// Re-verifies the downloaded installer and starts it with the normal Inno
/// Setup UI (used as an explicit manual fallback).
pub fn launch_update_installer(
    installer_path: &Path,
    expected_sha256: &str,
) -> Result<(), String> {
    verify_installer_before_exec(installer_path, expected_sha256)?;
    std::process::Command::new(installer_path)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Failed to start the installer: {error}"))
}

/// Copies the current `audioflow.exe` to a randomly named helper inside an
/// existing private staging directory so Inno Setup's `taskkill /F /IM audioflow.exe`
/// never kills our custom installer UI and the target executable is unlocked.
pub fn stage_self_updater_copy_in(staging_dir: &Path) -> Result<PathBuf, String> {
    let current_exe = std::env::current_exe()
        .map_err(|e| format!("Failed to locate current executable: {e}"))?;
    if !staging_dir.exists() {
        create_private_dir(staging_dir)?;
    }
    let dest = staging_dir.join(format!("audioflow-updater-{}.exe", random_hex(6)));
    let temp = staging_dir.join(format!(".helper-{}.tmp", random_hex(6)));
    fs::copy(&current_exe, &temp)
        .map_err(|e| format!("Failed to stage self-updater window binary: {e}"))?;
    if let Err(error) = replace_file_atomic(&temp, &dest) {
        let _ = fs::remove_file(&temp);
        return Err(format!("Failed to stage self-updater window binary: {error}"));
    }
    Ok(dest)
}

/// Compatibility helper: creates a fresh private staging directory and copies
/// the updater helper binary into it.
pub fn stage_self_updater_copy() -> Result<PathBuf, String> {
    let staging = create_unique_staging_dir()?;
    match stage_self_updater_copy_in(&staging) {
        Ok(path) => Ok(path),
        Err(error) => {
            cleanup_staging_dir(&staging);
            Err(error)
        }
    }
}

/// Best-effort, bounded cleanup of staging directories left behind by previous
/// self-updates. Only directories with our unique prefix are considered, the
/// current process's directory and directories belonging to live processes are
/// skipped, and entries must be older than `STALE_STAGING_MIN_AGE`.
pub fn cleanup_stale_self_updater() {
    // Remove a legacy fixed helper if an older build left one behind.
    let legacy_helper = update_staging_dir().join(SELF_UPDATER_EXE_NAME);
    if legacy_helper.exists() {
        let _ = fs::remove_file(legacy_helper);
    }
    cleanup_stale_staging_dirs_in(
        &std::env::temp_dir(),
        STALE_STAGING_MIN_AGE,
        STALE_STAGING_MAX_ENTRIES,
        std::process::id(),
        process_is_alive,
    );
}

/// Removes the installer and any partial/temporary files from a staging
/// directory after a successful install. The helper binary itself is still
/// running from this directory, so the directory is only removed if it is
/// already empty; any remaining helper is reclaimed by stale cleanup on the
/// next app startup.
pub fn cleanup_staging_after_install(installer_path: &Path) {
    let Some(dir) = installer_path.parent() else {
        return;
    };
    if !is_managed_staging_dir(dir) {
        return;
    }
    let _ = fs::remove_file(installer_path);
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.contains(".dlpart") || name.ends_with(".tmp") {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    let _ = fs::remove_dir(dir);
}

/// Re-verifies the installer, stages the updater helper into the same private
/// staging directory, and launches AudioFlow's custom-drawn installer window
/// which drives Inno Setup silently.
pub fn launch_self_update_ui(
    installer_path: &Path,
    expected_sha256: &str,
    target_version: &str,
    current_version: &str,
) -> Result<(), String> {
    verify_installer_before_exec(installer_path, expected_sha256)?;
    let current_exe = std::env::current_exe()
        .map_err(|e| format!("Failed to locate current executable: {e}"))?;
    // The installer always installs into the default per-user directory
    // (`%LOCALAPPDATA%\AudioFlow`, see installer/audioflow.iss), even when the
    // currently running binary was launched from a legacy or custom folder.
    let install_dir = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|d| d.join("AudioFlow"))
        .or_else(|| current_exe.parent().map(Path::to_path_buf))
        .ok_or_else(|| "Failed to determine AudioFlow install directory".to_string())?;
    let installer_dir = installer_path
        .parent()
        .filter(|dir| is_managed_staging_dir(dir));
    let helper = match installer_dir {
        Some(dir) => stage_self_updater_copy_in(dir)?,
        None => stage_self_updater_copy()?,
    };
    let pid = std::process::id().to_string();
    match std::process::Command::new(&helper)
        .arg(SELF_UPDATE_UI_ARG)
        .arg("--installer")
        .arg(installer_path)
        .arg("--sha256")
        .arg(expected_sha256.trim())
        .arg("--version")
        .arg(target_version.trim())
        .arg("--current")
        .arg(current_version.trim())
        .arg("--install-dir")
        .arg(&install_dir)
        .arg("--parent-pid")
        .arg(&pid)
        .spawn()
    {
        Ok(_) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(&helper);
            if installer_dir.is_none() {
                if let Some(dir) = helper.parent() {
                    cleanup_staging_dir(dir);
                }
            }
            Err(format!("Failed to launch update installer window: {error}"))
        }
    }
}

/// Maps Inno Setup 6 exit codes into clear human-readable diagnostics.
pub fn describe_inno_exit_code(code: Option<i32>) -> String {
    match code {
        Some(1) => "Setup failed to initialize (exit code 1)".to_string(),
        Some(2) | Some(5) => "Installation was canceled by the user".to_string(),
        Some(3) => "Fatal error preparing the next installation step (exit code 3)".to_string(),
        Some(4) => "Fatal error during installation (exit code 4)".to_string(),
        Some(6) => "Setup process was forcibly terminated (exit code 6)".to_string(),
        Some(7) => "Installation preparation failed or was cancelled (for example, administrator elevation was declined); approve elevation and retry (exit code 7)".to_string(),
        Some(8) => "A system restart is required before installation can complete (exit code 8)".to_string(),
        Some(other) => format!("Installer exited with code {other}"),
        None => "Installer terminated unexpectedly".to_string(),
    }
}

/// Re-verifies the downloaded installer and runs Inno Setup completely hidden
/// (`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-`), blocking until it finishes.
pub fn run_silent_inno_installer(
    installer_path: &Path,
    expected_sha256: &str,
) -> Result<(), String> {
    verify_installer_before_exec(installer_path, expected_sha256)?;
    let status = std::process::Command::new(installer_path)
        .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-"])
        .status()
        .map_err(|error| format!("Failed to start silent installer: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(describe_inno_exit_code(status.code()))
    }
}

/// Waits up to `timeout` for a parent process PID to exit cleanly.
pub fn wait_for_process_exit(pid: u32, timeout: std::time::Duration) {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{
            OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
        };
        unsafe {
            if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                let ms = timeout.as_millis().min(u32::MAX as u128) as u32;
                let _ = WaitForSingleObject(handle, ms);
                let _ = CloseHandle(handle);
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (pid, timeout);
    }
}

#[cfg(windows)]
fn registered_install_dir() -> Option<PathBuf> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};

    let subkey = crate::drivers::win_hid::utf16_z("Software\\AudioFlow");
    let value = crate::drivers::win_hid::utf16_z("InstallDir");
    let mut size = 0u32;
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        );
    }
    if size < 2 {
        return None;
    }
    let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if result != ERROR_SUCCESS {
        return None;
    }
    let text = String::from_utf16_lossy(&buffer);
    let trimmed = text.trim_end_matches('\0').trim();
    (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
}

#[cfg(not(windows))]
fn registered_install_dir() -> Option<PathBuf> {
    None
}

fn installed_app_candidates(
    install_dir: &Path,
    local_app_data: Option<&Path>,
    registered_install_dir: Option<&Path>,
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    let mut push_unique = |path: PathBuf| {
        if !candidates.contains(&path) {
            candidates.push(path);
        }
    };
    // Prefer the InstallDir recorded by Inno Setup (covers both default and
    // custom /DIR= installs), then default %LOCALAPPDATA%\AudioFlow, then
    // the caller-supplied fallback directory.
    if let Some(registered) = registered_install_dir {
        push_unique(registered.join("audioflow.exe"));
    }
    if let Some(local_app_data) = local_app_data {
        push_unique(local_app_data.join("AudioFlow").join("audioflow.exe"));
    }
    push_unique(install_dir.join("audioflow.exe"));
    candidates
}

/// Launches the newly installed `audioflow.exe` after silent installation succeeds.
pub fn launch_installed_app(install_dir: &Path) -> Result<(), String> {
    let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let registered = registered_install_dir();
    let candidates = installed_app_candidates(
        install_dir,
        local_app_data.as_deref(),
        registered.as_deref(),
    );
    let target = candidates
        .iter()
        .find(|candidate| candidate.exists())
        .cloned()
        .ok_or_else(|| {
            format!(
                "Updated executable not found at {}",
                install_dir.join("audioflow.exe").display()
            )
        })?;
    std::process::Command::new(&target)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Failed to relaunch AudioFlow: {e}"))
}

pub fn open_allowed_url(url: &str) -> Result<(), String> {
    let allowed = url == GITHUB_REPO_URL
        || url.starts_with(&format!("{GITHUB_REPO_URL}/"))
        || url.starts_with("https://tanchjim.com/")
        || crate::device_db::is_official_brand_support_url(url);
    if !allowed {
        return Err("Blocked opening untrusted URL".to_string());
    }
    shell_open_target(url)
}

#[derive(Debug, Clone)]
pub struct HttpTextResponse {
    pub not_modified: bool,
    pub body: String,
    pub etag: Option<String>,
}

pub fn https_get_text_with_etag(
    host: &str,
    path: &str,
    accept: &str,
    current_version: &str,
    if_none_match: Option<&str>,
) -> Result<HttpTextResponse, String> {
    #[cfg(windows)]
    {
        win_net::get_https_text_with_etag(host, path, accept, current_version, if_none_match)
    }
    #[cfg(not(windows))]
    {
        let _ = (host, path, accept, current_version, if_none_match);
        Err("HTTPS requests are only supported on Windows".to_string())
    }
}

fn http_get_host_json(
    host: &str,
    path: &str,
    accept: &str,
    current_version: &str,
) -> Result<String, String> {
    http_get_host_json_with(
        host,
        path,
        accept,
        current_version,
        Some(UPDATE_CHECK_TIMEOUTS),
    )
}

fn http_get_host_json_with(
    host: &str,
    path: &str,
    accept: &str,
    current_version: &str,
    timeouts: Option<RequestTimeouts>,
) -> Result<String, String> {
    #[cfg(windows)]
    {
        win_net::get_https_text_timed(host, path, accept, current_version, timeouts)
    }
    #[cfg(not(windows))]
    {
        let _ = (host, path, accept, current_version, timeouts);
        Err("Update check is only supported on Windows".to_string())
    }
}

fn http_get_url_text(
    url: &str,
    accept: &str,
    current_version: &str,
    timeouts: Option<RequestTimeouts>,
    cancel: Option<&AtomicBool>,
) -> Result<String, String> {
    #[cfg(windows)]
    {
        win_net::get_https_url_text_timed_cancellable(
            url,
            accept,
            current_version,
            timeouts,
            cancel,
        )
    }
    #[cfg(not(windows))]
    {
        let _ = (url, accept, current_version, timeouts, cancel);
        Err("Update check is only supported on Windows".to_string())
    }
}

#[cfg(windows)]
mod win_net {
    use super::*;
    use crate::drivers::win_hid::utf16_z;
    use std::ffi::c_void;
    use std::io::{Read, Write};
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::GetLastError;
    use windows::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
        WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_REDIRECT_POLICY,
        WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP, WINHTTP_QUERY_CONTENT_LENGTH,
        WINHTTP_QUERY_ETAG, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };
    use windows::Win32::Security::Cryptography::{
        BCryptCloseAlgorithmProvider, BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash,
        BCryptHashData, BCryptOpenAlgorithmProvider, BCRYPT_ALG_HANDLE, BCRYPT_HASH_HANDLE,
        BCRYPT_SHA256_ALGORITHM,
    };
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    pub fn sha256_file_hex(path: &Path) -> Result<String, String> {
        struct AlgGuard(BCRYPT_ALG_HANDLE);
        impl Drop for AlgGuard {
            fn drop(&mut self) {
                unsafe {
                    let _ = BCryptCloseAlgorithmProvider(self.0, 0);
                }
            }
        }
        struct HashGuard(BCRYPT_HASH_HANDLE);
        impl Drop for HashGuard {
            fn drop(&mut self) {
                unsafe {
                    let _ = BCryptDestroyHash(self.0);
                }
            }
        }

        let mut file =
            fs::File::open(path).map_err(|e| format!("Failed opening file for SHA-256: {e}"))?;
        let mut alg = BCRYPT_ALG_HANDLE::default();
        unsafe {
            BCryptOpenAlgorithmProvider(
                &mut alg,
                BCRYPT_SHA256_ALGORITHM,
                PCWSTR::null(),
                windows::Win32::Security::Cryptography::BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
            )
        }
        .ok()
        .map_err(|e| format!("BCryptOpenAlgorithmProvider(SHA256) failed: {e}"))?;
        let _alg_guard = AlgGuard(alg);

        let mut hash = BCRYPT_HASH_HANDLE::default();
        unsafe { BCryptCreateHash(alg, &mut hash, None, None, 0) }
            .ok()
            .map_err(|e| format!("BCryptCreateHash failed: {e}"))?;
        let _hash_guard = HashGuard(hash);

        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = file
                .read(&mut buf)
                .map_err(|e| format!("Read failed during SHA-256: {e}"))?;
            if n == 0 {
                break;
            }
            unsafe { BCryptHashData(hash, &buf[..n], 0) }
                .ok()
                .map_err(|e| format!("BCryptHashData failed: {e}"))?;
        }

        let mut digest = [0u8; 32];
        unsafe { BCryptFinishHash(hash, &mut digest, 0) }
            .ok()
            .map_err(|e| format!("BCryptFinishHash failed: {e}"))?;

        let mut hex = String::with_capacity(64);
        for b in digest {
            use std::fmt::Write as _;
            let _ = write!(hex, "{b:02x}");
        }
        Ok(hex)
    }

    pub fn get_https_url_text_timed_cancellable(
        url: &str,
        accept: &str,
        version: &str,
        timeouts: Option<RequestTimeouts>,
        cancel: Option<&AtomicBool>,
    ) -> Result<String, String> {
        let deadline = deadline_from_timeouts(timeouts);
        check_http_budget(deadline, cancel, Instant::now())?;
        let (host, port, path) = parse_https_url(url)?;
        let resp = get_https_text_with_etag_port_timed(
            host,
            port,
            path,
            accept,
            version,
            None,
            timeouts,
            cancel,
            deadline,
        )?;
        Ok(resp.body)
    }

    struct WinHttpHandle(*mut c_void);

    impl Drop for WinHttpHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    /// Applies per-request timeouts to a WinHTTP session. Without this, a
    /// blocked host can stall on WinHTTP's 60 s defaults before we fail over.
    fn apply_timeouts(h_session: *mut c_void, timeouts: Option<RequestTimeouts>) {
        let Some(t) = timeouts else {
            return;
        };
        unsafe {
            let _ = WinHttpSetTimeouts(
                h_session,
                t.resolve_ms,
                t.connect_ms,
                t.send_ms,
                t.receive_ms,
            );
        }
    }

    fn parse_https_url(url: &str) -> Result<(&str, u16, &str), String> {
        let rest = url
            .strip_prefix("https://")
            .ok_or_else(|| "Only HTTPS URLs are supported".to_string())?;
        let (host_port, path) = match rest.find('/') {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, "/"),
        };
        let (host, port) = match host_port.rsplit_once(':') {
            Some((h, p)) => (
                h,
                p.parse::<u16>()
                    .map_err(|_| format!("Invalid URL port: {p}"))?,
            ),
            None => (host_port, 443),
        };
        if port == 0 {
            return Err("Invalid URL port".to_string());
        }
        if host.is_empty() {
            return Err("Invalid URL host".to_string());
        }
        Ok((host, port, path))
    }

    pub fn get_https_text_timed(
        host: &str,
        path: &str,
        accept: &str,
        version: &str,
        timeouts: Option<RequestTimeouts>,
    ) -> Result<String, String> {
        let resp = get_https_text_with_etag_timed(host, path, accept, version, None, timeouts)?;
        Ok(resp.body)
    }

    pub fn get_https_text_with_etag(
        host: &str,
        path: &str,
        accept: &str,
        version: &str,
        if_none_match: Option<&str>,
    ) -> Result<HttpTextResponse, String> {
        get_https_text_with_etag_timed(
            host,
            path,
            accept,
            version,
            if_none_match,
            Some(UPDATE_DOWNLOAD_TIMEOUTS),
        )
    }

    struct OpenHttpsGet {
        _session: WinHttpHandle,
        _connect: WinHttpHandle,
        request: WinHttpHandle,
        status_code: u32,
    }

    fn open_https_get(
        host: &str,
        port: u16,
        path: &str,
        raw_headers: Option<&str>,
        version: &str,
        timeouts: Option<RequestTimeouts>,
        (send_err_prefix, recv_err_prefix): (&str, &str),
    ) -> Result<OpenHttpsGet, String> {
        let agent = utf16_z(&format!("AudioFlow/{version}"));
        let host_w = utf16_z(host);
        let path_w = utf16_z(path);
        let headers_w = raw_headers.map(utf16_z);

        unsafe {
            let h_session = WinHttpOpen(
                PCWSTR(agent.as_ptr()),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            );
            if h_session.is_null() {
                return Err(format!("WinHttpOpen failed: {:?}", GetLastError()));
            }
            let session = WinHttpHandle(h_session);
            apply_timeouts(h_session, timeouts);

            let redirect_policy =
                WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP.to_ne_bytes();
            let _ = WinHttpSetOption(
                Some(h_session),
                WINHTTP_OPTION_REDIRECT_POLICY,
                Some(&redirect_policy),
            );

            let h_connect = WinHttpConnect(h_session, PCWSTR(host_w.as_ptr()), port, 0);
            if h_connect.is_null() {
                return Err(format!("WinHttpConnect failed: {:?}", GetLastError()));
            }
            let connect = WinHttpHandle(h_connect);

            let h_request = WinHttpOpenRequest(
                h_connect,
                w!("GET"),
                PCWSTR(path_w.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            );
            if h_request.is_null() {
                return Err(format!("WinHttpOpenRequest failed: {:?}", GetLastError()));
            }
            let request = WinHttpHandle(h_request);

            let hdr_slice = headers_w
                .as_deref()
                .map(|w| &w[..w.len().saturating_sub(1)]);
            WinHttpSendRequest(h_request, hdr_slice, None, 0, 0, 0)
                .map_err(|e| format!("{send_err_prefix}: {e}"))?;
            WinHttpReceiveResponse(h_request, std::ptr::null_mut())
                .map_err(|e| format!("{recv_err_prefix}: {e}"))?;

            let mut status_code: u32 = 0;
            let mut status_len = std::mem::size_of::<u32>() as u32;
            WinHttpQueryHeaders(
                h_request,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status_code as *mut u32 as *mut c_void),
                &mut status_len,
                std::ptr::null_mut(),
            )
            .map_err(|e| format!("HTTP status query failed: {e}"))?;

            Ok(OpenHttpsGet {
                _session: session,
                _connect: connect,
                request,
                status_code,
            })
        }
    }

    pub fn get_https_text_with_etag_timed(
        host: &str,
        path: &str,
        accept: &str,
        version: &str,
        if_none_match: Option<&str>,
        timeouts: Option<RequestTimeouts>,
    ) -> Result<HttpTextResponse, String> {
        let deadline = deadline_from_timeouts(timeouts);
        get_https_text_with_etag_port_timed(
            host,
            443,
            path,
            accept,
            version,
            if_none_match,
            timeouts,
            None,
            deadline,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn get_https_text_with_etag_port_timed(
        host: &str,
        port: u16,
        path: &str,
        accept: &str,
        version: &str,
        if_none_match: Option<&str>,
        timeouts: Option<RequestTimeouts>,
        cancel: Option<&AtomicBool>,
        deadline: Option<Instant>,
    ) -> Result<HttpTextResponse, String> {
        if accept
            .bytes()
            .any(|b| b == b'\r' || b == b'\n' || b.is_ascii_control())
        {
            return Err("Invalid HTTP Accept header".to_string());
        }
        let mut raw_headers = format!("Accept: {accept}\r\n");
        if let Some(etag) = if_none_match {
            let trimmed = etag.trim();
            if !trimmed.is_empty()
                && !trimmed
                    .bytes()
                    .any(|b| b == b'\r' || b == b'\n' || b.is_ascii_control())
            {
                raw_headers.push_str(&format!("If-None-Match: {trimmed}\r\n"));
            }
        }

        let remaining = check_http_budget(deadline, cancel, Instant::now())?;
        let clamped_timeouts = match (timeouts, remaining) {
            (Some(mut t), Some(rem)) => {
                let rem_ms = rem.as_millis().clamp(1, i32::MAX as u128) as i32;
                t.resolve_ms = t.resolve_ms.min(rem_ms);
                t.connect_ms = t.connect_ms.min(rem_ms);
                t.send_ms = t.send_ms.min(rem_ms);
                t.receive_ms = t.receive_ms.min(rem_ms);
                Some(t)
            }
            (t, _) => t,
        };
        let conn = open_https_get(
            host,
            port,
            path,
            Some(&raw_headers),
            version,
            clamped_timeouts,
            ("Network request failed", "Response failed"),
        )?;
        check_http_budget(deadline, cancel, Instant::now())?;
        let h_request = conn.request.0;
        let status_code = conn.status_code;

        unsafe {
            let mut etag_buf = [0u16; 128];
            let mut etag_bytes = (etag_buf.len() * 2) as u32;
            let etag = if WinHttpQueryHeaders(
                h_request,
                WINHTTP_QUERY_ETAG,
                PCWSTR::null(),
                Some(etag_buf.as_mut_ptr() as *mut c_void),
                &mut etag_bytes,
                std::ptr::null_mut(),
            )
            .is_ok()
            {
                let u16_count = (etag_bytes as usize / 2).min(etag_buf.len());
                let s = String::from_utf16_lossy(&etag_buf[..u16_count])
                    .trim_matches('\0')
                    .trim()
                    .to_string();
                if s.is_empty() {
                    None
                } else {
                    Some(s)
                }
            } else {
                None
            };

            if status_code == 304 {
                return Ok(HttpTextResponse {
                    not_modified: true,
                    body: String::new(),
                    etag: etag.or_else(|| if_none_match.map(|s| s.to_string())),
                });
            }
            if status_code == 403 {
                return Err("GitHub API rate limit reached, please try again later".to_string());
            }
            if status_code == 404 {
                return Err("Requested resource not found on GitHub".to_string());
            }
            if status_code != 200 {
                return Err(format!("GitHub returned HTTP {status_code}"));
            }

            let mut body = Vec::new();
            let mut chunk = vec![0u8; 16 * 1024];
            let map_read_error = |error: windows::core::Error| -> String {
                if cancel.is_some_and(|flag| flag.load(AtomicOrdering::Relaxed)) {
                    return DOWNLOAD_CANCELED_ERR.to_string();
                }
                if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                    return HTTP_TIMED_OUT_ERR.to_string();
                }
                format!("Read failed: {error}")
            };
            loop {
                let remaining = check_http_budget(deadline, cancel, Instant::now())?;
                // Tighten the per-receive timeout to the remaining overall budget so a
                // stalled/trickling response cannot outlive the deadline by a full window.
                if let (Some(remaining), Some(timeouts)) = (remaining, timeouts) {
                    let max_receive_ms = u128::from(timeouts.receive_ms.max(1) as u32);
                    let receive_ms = remaining.as_millis().min(max_receive_ms).max(1) as i32;
                    let _ = WinHttpSetTimeouts(
                        h_request,
                        timeouts.resolve_ms,
                        timeouts.connect_ms,
                        timeouts.send_ms,
                        receive_ms,
                    );
                }
                let mut avail: u32 = 0;
                WinHttpQueryDataAvailable(h_request, &mut avail)
                    .map_err(map_read_error)?;
                if avail == 0 {
                    break;
                }
                check_http_budget(deadline, cancel, Instant::now())?;
                let to_read = (avail as usize).min(chunk.len()) as u32;
                let mut read: u32 = 0;
                WinHttpReadData(
                    h_request,
                    chunk.as_mut_ptr() as *mut c_void,
                    to_read,
                    &mut read,
                )
                .map_err(map_read_error)?;
                if read == 0 {
                    break;
                }
                check_http_budget(deadline, cancel, Instant::now())?;
                if body.len().saturating_add(read as usize) > 8 * 1024 * 1024 {
                    return Err("HTTP response exceeded maximum allowed size (8 MB)".to_string());
                }
                body.extend_from_slice(&chunk[..read as usize]);
            }
            let text =
                String::from_utf8(body).map_err(|e| format!("Invalid UTF-8 response: {e}"))?;
            Ok(HttpTextResponse {
                not_modified: false,
                body: text,
                etag,
            })
        }
    }

    pub fn download_https_url<F>(
        url: &str,
        dest: &Path,
        version: &str,
        cancel: Option<&AtomicBool>,
        timeouts: Option<RequestTimeouts>,
        mut on_progress: F,
    ) -> Result<(), String>
    where
        F: FnMut(u64, u64),
    {
        let is_canceled = || {
            cancel
                .map(|c| c.load(std::sync::atomic::Ordering::Relaxed))
                .unwrap_or(false)
        };
        if is_canceled() {
            return Err(DOWNLOAD_CANCELED_ERR.to_string());
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create download dir failed: {e}"))?;
        }
        let (host, port, path) = parse_https_url(url)?;
        let conn = open_https_get(
            host,
            port,
            path,
            None,
            version,
            timeouts,
            ("Update download failed", "Update response failed"),
        )?;
        let h_request = conn.request.0;
        let status_code = conn.status_code;

        unsafe {
            if status_code != 200 {
                return Err(format!("Download returned HTTP {status_code}"));
            }

            let mut total_bytes: u64 = 0;
            let mut cl_buf = [0u16; 32];
            let mut cl_len = (cl_buf.len() * 2) as u32;
            if WinHttpQueryHeaders(
                h_request,
                WINHTTP_QUERY_CONTENT_LENGTH,
                PCWSTR::null(),
                Some(cl_buf.as_mut_ptr() as *mut c_void),
                &mut cl_len,
                std::ptr::null_mut(),
            )
            .is_ok()
            {
                let chars = (cl_len as usize) / 2;
                let s = String::from_utf16_lossy(&cl_buf[..chars]);
                total_bytes = s.trim().parse::<u64>().unwrap_or(0);
            }
            const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;
            if total_bytes > MAX_DOWNLOAD_BYTES {
                return Err(format!(
                    "Download is too large ({} bytes, limit 512 MB)",
                    total_bytes
                ));
            }

            let tmp = unique_partial_path(dest);
            let mut file =
                fs::File::create(&tmp).map_err(|e| format!("Failed creating update file: {e}"))?;
            let write_res = (|| -> Result<(), String> {
                let mut downloaded: u64 = 0;
                let mut buf = vec![0u8; 32 * 1024];

                on_progress(0, total_bytes);
                loop {
                    if is_canceled() {
                        return Err(DOWNLOAD_CANCELED_ERR.to_string());
                    }
                    let mut avail: u32 = 0;
                    WinHttpQueryDataAvailable(h_request, &mut avail)
                        .map_err(|e| format!("Download interrupted: {e}"))?;
                    if avail == 0 {
                        break;
                    }
                    if is_canceled() {
                        return Err(DOWNLOAD_CANCELED_ERR.to_string());
                    }
                    let to_read = (avail as usize).min(buf.len()) as u32;
                    let mut read: u32 = 0;
                    WinHttpReadData(
                        h_request,
                        buf.as_mut_ptr() as *mut c_void,
                        to_read,
                        &mut read,
                    )
                    .map_err(|e| format!("Download read failed: {e}"))?;
                    if read == 0 {
                        break;
                    }
                    downloaded = downloaded.saturating_add(read as u64);
                    if downloaded > MAX_DOWNLOAD_BYTES {
                        return Err("Download exceeded the 512 MB safety limit".to_string());
                    }
                    file.write_all(&buf[..read as usize])
                        .map_err(|e| format!("Write update failed: {e}"))?;
                    on_progress(downloaded, total_bytes);
                }
                file.flush().map_err(|e| format!("Flush failed: {e}"))?;
                Ok(())
            })();
            drop(file);
            if let Err(e) = write_res {
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }

            if let Err(e) = validate_pe_executable(&tmp) {
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }

            if let Err(error) = replace_file_atomic(&tmp, dest) {
                let _ = fs::remove_file(&tmp);
                return Err(format!("Finalize update file failed: {error}"));
            }
            Ok(())
        }
    }

    pub fn shell_open(target: &str) -> Result<(), String> {
        let target_w = utf16_z(target);
        unsafe {
            let res = ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(target_w.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
            if (res.0 as isize) <= 32 {
                return Err(format!("Failed to open {target}"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_stable_and_prerelease() {
        assert!(is_newer_version("0.1.0", "0.2.0"));
        assert!(is_newer_version("v0.1.0", "v0.1.1"));
        assert!(is_newer_version("0.1.0", "1.0.0"));
        assert!(is_newer_version("0.2.0-beta.1", "0.2.0"));
        assert!(is_newer_version("0.2.0-beta.1", "0.2.0-beta.2"));
        assert!(!is_newer_version("0.1.0", "0.1.0"));
        assert!(!is_newer_version("0.2.0", "0.1.9"));
        assert!(!is_newer_version("0.2.0", "0.2.0-beta.1"));
    }

    #[test]
    fn semver_prerelease_uses_numeric_not_lexicographic_order() {
        // Plain string ordering ranks "beta.10" below "beta.2"; semver requires the opposite
        assert!(is_newer_version("0.2.0-beta.2", "0.2.0-beta.10"));
        assert!(!is_newer_version("0.2.0-beta.10", "0.2.0-beta.2"));
        assert!(is_newer_version("0.2.0-beta.9", "0.2.0-beta.10"));
        // Numeric identifiers sort below alphanumeric ones
        assert!(is_newer_version("0.2.0-1", "0.2.0-alpha"));
        // Fewer fields has lower precedence
        assert!(is_newer_version("0.2.0-beta", "0.2.0-beta.1"));
        // Equal prereleases are not an update
        assert!(!is_newer_version("0.2.0-beta.1", "0.2.0-beta.1"));
        // Build metadata is ignored
        assert!(!is_newer_version("0.2.0+build1", "0.2.0+build2"));
    }

    #[test]
    fn parses_sha256sums_and_hashes_file_via_cng() {
        let sample = "# checksums\n\
            e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  AudioFlow_0.5.0_x64-setup.exe\n\
            AABBCCDDEEFF00112233445566778899AABBCCDDEEFF00112233445566778899 *./Other.exe\n";
        assert_eq!(
            parse_sha256sums_entry(sample, "AudioFlow_0.5.0_x64-setup.exe").as_deref(),
            Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        );
        assert_eq!(
            parse_sha256sums_entry(sample, "other.exe").as_deref(),
            Some("aabbccddeeff00112233445566778899aabbccddeeff00112233445566778899")
        );
        assert!(parse_sha256sums_entry(sample, "missing.exe").is_none());

        #[cfg(windows)]
        {
            let tmp = std::env::temp_dir().join("audioflow_sha256_unit_test.bin");
            fs::write(&tmp, b"abc").unwrap();
            let got = sha256_file_hex(&tmp).unwrap();
            let _ = fs::remove_file(&tmp);
            // NIST SHA-256("abc") test vector
            assert_eq!(
                got,
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
            );
        }
    }

    #[test]
    #[cfg(windows)]
    fn installer_is_reverified_before_execution() {
        let path =
            std::env::temp_dir().join(format!("audioflow_hash_guard_{}.exe", std::process::id()));
        let mut bytes = vec![0u8; 1_000_002];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3c..0x40].copy_from_slice(&0x80_u32.to_le_bytes());
        bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
        bytes[0x84..0x86].copy_from_slice(&0x8664_u16.to_le_bytes());
        bytes[0x98..0x9a].copy_from_slice(&0x20b_u16.to_le_bytes());
        fs::write(&path, bytes).unwrap();
        let error = launch_update_installer(&path, &"0".repeat(64))
            .expect_err("a changed installer must be rejected");
        assert!(error.contains("SHA-256 changed"));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn malformed_pe_is_rejected_even_with_mz_prefix() {
        let path =
            std::env::temp_dir().join(format!("audioflow_pe_guard_{}.exe", std::process::id()));
        let mut bytes = vec![0u8; 1_000_002];
        bytes[..2].copy_from_slice(b"MZ");
        fs::write(&path, bytes).unwrap();
        let error = validate_pe_executable(&path).unwrap_err();
        assert!(error.contains("invalid PE header"), "{error}");
        let _ = fs::remove_file(path);
    }

    #[test]
    fn pe_header_after_the_first_page_is_accepted() {
        let path =
            std::env::temp_dir().join(format!("audioflow_pe_high_offset_{}.exe", std::process::id()));
        let mut bytes = vec![0u8; 1_000_100];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3c..0x40].copy_from_slice(&0x1800_u32.to_le_bytes());
        bytes[0x1800..0x1804].copy_from_slice(b"PE\0\0");
        bytes[0x1804..0x1806].copy_from_slice(&0x8664_u16.to_le_bytes());
        bytes[0x1818..0x181a].copy_from_slice(&0x20b_u16.to_le_bytes());
        fs::write(&path, bytes).unwrap();
        assert!(validate_pe_executable(&path).is_ok());
        let _ = fs::remove_file(path);
    }

    #[test]
    fn pe_validation_accepts_arm64_machine() {
        let path =
            std::env::temp_dir().join(format!("audioflow_pe_arm64_{}.exe", std::process::id()));
        let mut bytes = vec![0u8; 1_000_100];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3c..0x40].copy_from_slice(&0x80_u32.to_le_bytes());
        bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
        bytes[0x84..0x86].copy_from_slice(&0xAA64_u16.to_le_bytes());
        bytes[0x98..0x9a].copy_from_slice(&0x20b_u16.to_le_bytes());
        fs::write(&path, bytes).unwrap();
        assert!(validate_pe_executable(&path).is_ok());
        let _ = fs::remove_file(path);
    }

    #[test]
    fn pick_installer_asset_matches_target_architecture() {
        let dual_assets = vec![
            GitHubAsset {
                name: "AudioFlow_0.7.1_x64-setup.exe".into(),
                browser_download_url: "https://github.com/wyr12353/AudioFlow/releases/download/v0.7.1/AudioFlow_0.7.1_x64-setup.exe".into(),
                size: 100,
            },
            GitHubAsset {
                name: "AudioFlow_0.8.1_x64.zip".into(),
                browser_download_url: "https://github.com/wyr12353/AudioFlow/releases/download/v0.8.1/AudioFlow_0.8.1_x64.zip".into(),
                size: 100,
            },
            GitHubAsset {
                name: "AudioFlow_0.8.1_arm64-setup.exe".into(),
                browser_download_url: "https://github.com/wyr12353/AudioFlow/releases/download/v0.8.1/AudioFlow_0.8.1_arm64-setup.exe".into(),
                size: 100,
            },
            GitHubAsset {
                name: "AudioFlow_0.8.1_arm64.zip".into(),
                browser_download_url: "https://github.com/wyr12353/AudioFlow/releases/download/v0.8.1/AudioFlow_0.8.1_arm64.zip".into(),
                size: 100,
            },
            GitHubAsset {
                name: "SHA256SUMS.txt".into(),
                browser_download_url: "https://github.com/wyr12353/AudioFlow/releases/download/v0.8.1/SHA256SUMS.txt".into(),
                size: 10,
            },
        ];
        assert_eq!(
            pick_installer_asset_for_arch(&dual_assets, "x64", false).map(|a| a.name.as_str()),
            Some("AudioFlow_0.7.1_x64-setup.exe")
        );
        assert_eq!(
            pick_installer_asset_for_arch(&dual_assets, "arm64", false).map(|a| a.name.as_str()),
            Some("AudioFlow_0.8.1_arm64-setup.exe")
        );
        assert_eq!(
            pick_installer_asset_for_arch(&dual_assets, "x64", true).map(|a| a.name.as_str()),
            Some("AudioFlow_0.8.1_x64.zip")
        );
        assert_eq!(
            pick_installer_asset_for_arch(&dual_assets, "arm64", true).map(|a| a.name.as_str()),
            Some("AudioFlow_0.8.1_arm64.zip")
        );

        let legacy_portable = vec![
            GitHubAsset {
                name: "AudioFlow_0.8.0_x64-portable.zip".into(),
                browser_download_url: "https://github.com/wyr12353/AudioFlow/releases/download/v0.8.0/AudioFlow_0.8.0_x64-portable.zip".into(),
                size: 100,
            },
            GitHubAsset {
                name: "AudioFlow_0.8.0_arm64-portable.zip".into(),
                browser_download_url: "https://github.com/wyr12353/AudioFlow/releases/download/v0.8.0/AudioFlow_0.8.0_arm64-portable.zip".into(),
                size: 100,
            },
        ];
        assert_eq!(
            pick_installer_asset_for_arch(&legacy_portable, "x64", true).map(|a| a.name.as_str()),
            Some("AudioFlow_0.8.0_x64-portable.zip")
        );
        assert_eq!(
            pick_installer_asset_for_arch(&legacy_portable, "arm64", true).map(|a| a.name.as_str()),
            Some("AudioFlow_0.8.0_arm64-portable.zip")
        );

        let x64_only = &dual_assets[..1];
        assert_eq!(
            pick_installer_asset_for_arch(x64_only, "x64", false).map(|a| a.name.as_str()),
            Some("AudioFlow_0.7.1_x64-setup.exe")
        );
        assert!(
            pick_installer_asset_for_arch(x64_only, "arm64", false).is_none(),
            "ARM64 updater must not pick an x64-only installer"
        );
        assert!(
            pick_installer_asset_for_arch(x64_only, "x64", true).is_none(),
            "Portable updater must not pick an installer exe"
        );
    }

    #[test]
    fn trusted_release_url_rejects_foreign_and_mirror_urls() {
        assert!(is_trusted_release_url(
            "https://github.com/wyr12353/AudioFlow/releases/download/v0.6.5/SHA256SUMS.txt"
        ));
        assert!(is_trusted_release_url(
            "https://objects.githubusercontent.com/github-production-release-asset/1"
        ));
        for bad in [
            "https://example.com/AudioFlow_0.6.5_x64-setup.exe".to_string(),
            "https://ghfast.top/https://github.com/wyr12353/AudioFlow/releases/download/v1/a.exe"
                .to_string(),
            "https://gh-proxy.org/https://github.com/wyr12353/AudioFlow/releases/download/v1/a.exe"
                .to_string(),
            "https://ghfast.top/https://github.com/evil/AudioFlow/releases/download/v1/a.exe"
                .to_string(),
            "https://gh-proxy.org/https://github.com/wyr12353/AudioFlow-evil/releases/download/v1/a.exe"
                .to_string(),
        ] {
            assert!(!is_trusted_release_url(&bad), "should reject {bad}");
        }
    }

    #[test]
    fn parse_self_update_ui_args_handles_full_and_invalid_invocations() {
        let normal = vec!["audioflow.exe".to_string(), "--minimized".to_string()];
        assert!(parse_self_update_ui_args(&normal).is_none());

        let missing_sha = vec![
            "audioflow-updater.exe".to_string(),
            SELF_UPDATE_UI_ARG.to_string(),
            "--installer".to_string(),
            r"C:\Temp\setup.exe".to_string(),
        ];
        assert!(parse_self_update_ui_args(&missing_sha).is_none());

        let full = vec![
            "audioflow-updater.exe".to_string(),
            SELF_UPDATE_UI_ARG.to_string(),
            "--installer".to_string(),
            r"C:\Temp\AudioFlow_0.8.5_x64-setup.exe".to_string(),
            "--sha256".to_string(),
            "a".repeat(64),
            "--version".to_string(),
            "v0.8.5".to_string(),
            "--current".to_string(),
            "V0.8.4".to_string(),
            "--install-dir".to_string(),
            r"C:\Users\demo\AppData\Local\AudioFlow".to_string(),
            "--parent-pid".to_string(),
            "4242".to_string(),
        ];
        let parsed = parse_self_update_ui_args(&full).expect("valid args should parse");
        assert_eq!(
            parsed.installer_path,
            PathBuf::from(r"C:\Temp\AudioFlow_0.8.5_x64-setup.exe")
        );
        assert_eq!(parsed.expected_sha256, "a".repeat(64));
        assert_eq!(parsed.target_version, "0.8.5");
        assert_eq!(parsed.current_version, "0.8.4");
        assert_eq!(
            parsed.install_dir,
            PathBuf::from(r"C:\Users\demo\AppData\Local\AudioFlow")
        );
        assert_eq!(parsed.parent_pid, Some(4242));
    }

    #[test]
    fn describe_inno_exit_code_covers_known_and_unknown_codes() {
        assert!(describe_inno_exit_code(Some(2)).contains("canceled"));
        assert!(describe_inno_exit_code(Some(5)).contains("canceled"));
        let code7 = describe_inno_exit_code(Some(7));
        assert!(code7.contains("exit code 7"));
        assert!(code7.contains("elevation") || code7.contains("preparation"));
        assert!(!code7.contains("close any audio apps"));
        assert!(describe_inno_exit_code(Some(8)).contains("restart"));
        assert!(describe_inno_exit_code(Some(99)).contains("99"));
        assert!(describe_inno_exit_code(None).contains("unexpectedly"));
    }

    #[test]
    fn installed_app_candidates_prefer_actual_install_dir_over_stale_dir() {
        let stale = Path::new(r"C:\Legacy\AudioFlow");
        let default = Path::new(r"C:\Users\demo\AppData\Local");
        let custom = Path::new(r"D:\Apps\AudioFlow");
        let candidates = installed_app_candidates(stale, Some(default), Some(custom));
        assert_eq!(
            candidates,
            vec![
                PathBuf::from(r"D:\Apps\AudioFlow\audioflow.exe"),
                PathBuf::from(r"C:\Users\demo\AppData\Local\AudioFlow\audioflow.exe"),
                PathBuf::from(r"C:\Legacy\AudioFlow\audioflow.exe"),
            ]
        );

        let candidates = installed_app_candidates(stale, Some(default), None);
        assert_eq!(
            candidates.first(),
            Some(&PathBuf::from(
                r"C:\Users\demo\AppData\Local\AudioFlow\audioflow.exe"
            ))
        );
        assert_eq!(
            candidates.last(),
            Some(&PathBuf::from(r"C:\Legacy\AudioFlow\audioflow.exe"))
        );

        let candidates = installed_app_candidates(stale, None, None);
        assert_eq!(
            candidates,
            vec![PathBuf::from(r"C:\Legacy\AudioFlow\audioflow.exe")]
        );
    }

    #[test]
    fn http_read_budget_enforces_durable_deadline_and_cancel() {
        let now = Instant::now();
        let deadline = now + Duration::from_secs(5);
        let cancel = AtomicBool::new(false);
        assert_eq!(
            check_http_budget(Some(deadline), Some(&cancel), now).unwrap(),
            Some(Duration::from_secs(5))
        );

        // Simulate a slow trickle: each recv advances time, but the overall
        // deadline is fixed and must eventually time out.
        let mut t = now;
        let mut timed_out = false;
        for _ in 0..10 {
            t += Duration::from_secs(1);
            match check_http_budget(Some(deadline), Some(&cancel), t) {
                Ok(Some(remaining)) => assert!(remaining <= Duration::from_secs(5)),
                Err(error) => {
                    assert!(error.contains("timed out"), "{error}");
                    timed_out = true;
                    break;
                }
                Ok(None) => panic!("configured deadline must not disappear"),
            }
        }
        assert!(timed_out, "a slow trickle must hit the overall deadline");
        assert!(
            (30_000..=60_000).contains(&UPDATE_CHECKSUM_TIMEOUTS.total_ms),
            "checksum verification should have a 30-60s overall budget"
        );

        cancel.store(true, AtomicOrdering::Relaxed);
        assert_eq!(
            check_http_budget(Some(deadline), Some(&cancel), now).unwrap_err(),
            DOWNLOAD_CANCELED_ERR
        );
        assert!(check_http_budget(None, None, now).unwrap().is_none());
    }

    #[test]
    fn verify_update_checksum_cancellable_deletes_installer_and_returns_cancel_code() {
        let staging = prepare_update_staging_dir("AudioFlow_1.0.0_x64-setup.exe").unwrap();
        let dest = staging.installer_path().to_path_buf();
        fs::write(&dest, b"partial download").unwrap();
        let cancel = AtomicBool::new(true);
        let error = verify_update_checksum_cancellable(
            &dest,
            "AudioFlow_1.0.0_x64-setup.exe",
            Some("https://github.com/wyr12353/AudioFlow/releases/download/v1.0.0/SHA256SUMS.txt"),
            "0.1.0",
            Some(&cancel),
        )
        .unwrap_err();
        assert_eq!(error, DOWNLOAD_CANCELED_ERR);
        assert!(!dest.exists());
        staging.cleanup();
        assert!(!staging.dir().exists());
    }

    #[test]
    fn verify_update_checksum_deletes_installer_when_checksum_missing() {
        let staging = prepare_update_staging_dir("AudioFlow_1.0.0_x64-setup.exe").unwrap();
        let dest = staging.installer_path().to_path_buf();
        fs::write(&dest, b"partial download").unwrap();
        let error = verify_update_checksum(&dest, "AudioFlow_1.0.0_x64-setup.exe", None, "0.1.0")
            .unwrap_err();
        assert!(error.contains("SHA256SUMS.txt"), "{error}");
        assert!(!dest.exists());
        staging.cleanup();
    }

    #[test]
    fn update_staging_dirs_are_unique_and_managed() {
        let first = prepare_update_staging_dir("AudioFlow_1.0.0_x64-setup.exe").unwrap();
        let second = prepare_update_staging_dir("AudioFlow_1.0.0_x64-setup.exe").unwrap();
        assert_ne!(first.dir(), second.dir());
        assert_ne!(first.installer_path(), second.installer_path());
        for staging in [&first, &second] {
            assert!(staging.dir().is_dir());
            assert!(staging.dir().starts_with(std::env::temp_dir()));
            let name = staging.dir().file_name().unwrap().to_string_lossy();
            assert!(name.starts_with(STAGING_DIR_PREFIX));
            assert!(name.contains(&std::process::id().to_string()));
            assert_eq!(staging.installer_path().parent(), Some(staging.dir()));
            assert!(staging
                .installer_path()
                .to_string_lossy()
                .to_ascii_lowercase()
                .ends_with(".exe"));
        }
        first.cleanup();
        second.cleanup();
        assert!(!first.dir().exists());
        assert!(!second.dir().exists());
    }

    #[test]
    fn atomic_replace_preserves_old_file_on_failure_and_replaces_on_success() {
        let staging = prepare_update_staging_dir("AudioFlow_1.0.0_x64-setup.exe").unwrap();
        let dest = staging.dir().join("target.exe");
        fs::write(&dest, b"old").unwrap();
        assert!(replace_file_atomic(&staging.dir().join("missing.tmp"), &dest).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"old");
        let src = staging.dir().join("new.tmp");
        fs::write(&src, b"new").unwrap();
        replace_file_atomic(&src, &dest).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"new");
        assert!(!src.exists());
        staging.cleanup();
    }

    #[test]
    fn stale_staging_cleanup_skips_current_live_and_unrelated_dirs() {
        let staging = prepare_update_staging_dir("AudioFlow_1.0.0_x64-setup.exe").unwrap();
        let root = staging.dir().to_path_buf();
        let current = root.join(format!(
            "{STAGING_DIR_PREFIX}{}-1-aaaaaaaa",
            std::process::id()
        ));
        let live = root.join(format!("{STAGING_DIR_PREFIX}424242-2-bbbbbbbb"));
        let dead = root.join(format!("{STAGING_DIR_PREFIX}515151-3-cccccccc"));
        let unrelated = root.join("unrelated-dir");
        for dir in [&current, &live, &dead, &unrelated] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(dead.join("helper.exe"), b"x").unwrap();

        cleanup_stale_staging_dirs_in(
            &root,
            Duration::ZERO,
            64,
            std::process::id(),
            |pid| pid == 424242,
        );

        assert!(current.exists());
        assert!(live.exists());
        assert!(!dead.exists());
        assert!(unrelated.exists());
        cleanup_staging_dir(&root);
        assert!(!root.exists());
    }

    #[test]
    fn stale_staging_cleanup_is_bounded() {
        let staging = prepare_update_staging_dir("AudioFlow_1.0.0_x64-setup.exe").unwrap();
        let root = staging.dir().to_path_buf();
        for i in 0..5u32 {
            fs::create_dir_all(root.join(format!(
                "{STAGING_DIR_PREFIX}{}-{i}-dddddddd",
                600_000 + i
            )))
            .unwrap();
        }
        cleanup_stale_staging_dirs_in(&root, Duration::ZERO, 2, std::process::id(), |_| false);
        let remaining = fs::read_dir(&root)
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_type().map(|t| t.is_dir()).unwrap_or(false))
            .count();
        assert!(
            remaining >= 3,
            "bounded cleanup should leave most directories, remaining={remaining}"
        );
        cleanup_staging_dir(&root);
    }

    #[test]
    fn cleanup_staging_dir_refuses_unmanaged_paths() {
        let parent = std::env::temp_dir().join(format!(
            "audioflow-unmanaged-test-{}-{}",
            std::process::id(),
            random_hex(4)
        ));
        fs::create_dir_all(&parent).unwrap();
        let file = parent.join("keep.txt");
        fs::write(&file, b"keep").unwrap();
        cleanup_staging_dir(&parent);
        assert!(parent.exists());
        assert_eq!(fs::read(&file).unwrap(), b"keep");
        let _ = fs::remove_dir_all(&parent);
    }

    #[test]
    #[ignore]
    fn live_github_release_check_smoke() {
        let res = check_for_updates("0.1.0", "stable").expect("GitHub release check failed");
        println!("GitHub release check: {res:?}");
        assert!(!res.latest_version.is_empty());
        assert!(res.release_url.contains("github.com/wyr12353/AudioFlow"));
    }
}
