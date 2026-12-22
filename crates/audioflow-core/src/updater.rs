use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use serde::Deserialize;

use crate::model::UpdateCheckResult;

pub const GITHUB_REPO_URL: &str = "https://github.com/wyr12353/AudioFlow";
const REPO_SLUG: &str = "wyr12353/AudioFlow";
pub const UPDATE_INSTALL_CANCELED: &str = "AUDIOFLOW_UPDATE_CANCELED";
pub const DOWNLOAD_CANCELED_ERR: &str = "__AUDIOFLOW_CANCELED__";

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
    // Inno Setup's bootstrap is typically x86 even for a 64-bit payload.
    if machine != 0x014c && machine != 0x8664 {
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
}

const UPDATE_CHECK_TIMEOUTS: RequestTimeouts = RequestTimeouts {
    resolve_ms: 2000,
    connect_ms: 2500,
    send_ms: 3000,
    receive_ms: 4000,
};

const UPDATE_DOWNLOAD_TIMEOUTS: RequestTimeouts = RequestTimeouts {
    resolve_ms: 4000,
    connect_ms: 5000,
    send_ms: 8000,
    receive_ms: 20_000,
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

fn pick_installer_asset(assets: &[GitHubAsset]) -> Option<&GitHubAsset> {
    assets
        .iter()
        .find(|a| a.name.to_ascii_lowercase().ends_with("-setup.exe"))
        .or_else(|| {
            assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with(".exe"))
        })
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
    let asset_name = format!("AudioFlow_{latest_version}_x64-setup.exe");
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

pub fn update_temp_path(asset_name: &str) -> PathBuf {
    let safe_name: String = asset_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    let final_name = if safe_name.to_ascii_lowercase().ends_with(".exe") {
        safe_name
    } else {
        "AudioFlow-update-setup.exe".to_string()
    };
    update_staging_dir().join(final_name)
}

pub fn update_staging_dir() -> PathBuf {
    std::env::temp_dir().join("AudioFlow").join("updates")
}

fn canonical_release_url(url: &str) -> Option<&str> {
    let repo_base = format!("{GITHUB_REPO_URL}/");
    url.starts_with(&repo_base).then_some(url)
}

/// The official GitHub release URL is the only download candidate.
fn release_url_candidates(url: &str) -> Vec<String> {
    vec![url.to_string()]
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
        || canonical_release_url(url).is_some()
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
fn fetch_checksum_text(url: &str, current_version: &str) -> Result<String, String> {
    http_get_url_text(
        url,
        "text/plain",
        current_version,
        Some(UPDATE_CHECK_TIMEOUTS),
    )
    .map_err(|error| format!("{}: {error}", source_label(url)))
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
    let Some(url) = checksum_url.filter(|u| !u.trim().is_empty()) else {
        let _ = fs::remove_file(dest);
        return Err(
            "Release did not provide SHA256SUMS.txt; aborted installer execution for security"
                .to_string(),
        );
    };
    if !is_trusted_release_url(url) {
        let _ = fs::remove_file(dest);
        return Err("Checksum URL is outside the trusted GitHub release origin".to_string());
    }
    #[cfg(windows)]
    let sums_text = fetch_checksum_text(url, current_version).map_err(|e| {
        let _ = fs::remove_file(dest);
        format!("Failed to fetch SHA256SUMS.txt for installer verification: {e}")
    })?;
    #[cfg(not(windows))]
    let sums_text = {
        let _ = current_version;
        let _ = fs::remove_file(dest);
        return Err("Update verification is only supported on Windows".to_string());
    };
    let Some(expected) = parse_sha256sums_entry(&sums_text, asset_name) else {
        let _ = fs::remove_file(dest);
        return Err(format!(
            "SHA256SUMS.txt does not contain a checksum entry for {asset_name}"
        ));
    };
    let actual = sha256_file_hex(dest).inspect_err(|_| {
        let _ = fs::remove_file(dest);
    })?;
    if actual != expected {
        let _ = fs::remove_file(dest);
        return Err(format!(
            "Installer SHA-256 checksum mismatch (expected {expected}, got {actual})"
        ));
    }
    Ok(actual)
}

pub fn download_update_installer<F>(
    url: &str,
    dest: &Path,
    current_version: &str,
    mut on_progress: F,
) -> Result<(), String>
where
    F: FnMut(u64, u64),
{
    if !is_trusted_release_url(url) {
        return Err("Update URL is outside the trusted GitHub release origin".to_string());
    }
    let candidate = release_url_candidates(url)
        .into_iter()
        .next()
        .ok_or_else(|| "No official GitHub download URL was provided".to_string())?;
    download_https_pe_installer_with_timeouts(
        &candidate,
        dest,
        current_version,
        None,
        Some(UPDATE_DOWNLOAD_TIMEOUTS),
        &mut on_progress,
    )
    .map_err(|error| format!("Failed to download update from GitHub: {error}"))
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

/// Temporary copy of the running executable used to display the self-drawn
/// "installing update" window. It lives outside the install directory so Inno
/// Setup can replace the installed `audioflow.exe` while the helper is alive.
pub fn update_helper_exe_path() -> PathBuf {
    update_staging_dir().join("audioflow-update-helper.exe")
}

/// Stages a copy of the current executable in the temp directory and starts it
/// with `--update-helper <installer> <relaunch_exe> <version> <pid>`.
///
/// The helper shows the custom install progress window, waits for this process
/// (`pid`) to exit, and runs the downloaded installer silently instead of
/// letting Inno Setup draw its own wizard.
pub fn launch_update_helper(
    installer_path: &Path,
    new_version: &str,
    expected_sha256: &str,
) -> Result<(), String> {
    validate_pe_executable(installer_path)?;
    let expected_sha256 = expected_sha256.trim();
    if expected_sha256.len() != 64
        || !expected_sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(
            "Refusing to launch the update helper with an invalid verified SHA-256".to_string(),
        );
    }
    let current_exe = std::env::current_exe()
        .map_err(|e| format!("Failed to locate the running executable: {e}"))?;
    let helper = update_helper_exe_path();
    fs::create_dir_all(update_staging_dir())
        .map_err(|e| format!("Failed to prepare the update helper directory: {e}"))?;
    if helper.exists() {
        let _ = fs::remove_file(&helper);
    }
    fs::copy(&current_exe, &helper)
        .map_err(|e| format!("Failed to stage the update helper: {e}"))?;
    // Verify the copy before handing it to CreateProcess. This does not fully
    // close the path-based TOCTOU window, but it rejects a helper replaced
    // during or immediately after the copy.
    let source_hash = sha256_file_hex(&current_exe)?;
    let helper_hash = sha256_file_hex(&helper)?;
    if source_hash != helper_hash {
        let _ = fs::remove_file(&helper);
        return Err("Update helper was modified while being staged".to_string());
    }
    let ready_path = update_staging_dir().join(format!(
        "helper-ready-{}-{}.marker",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or(0)
    ));
    let _ = fs::remove_file(&ready_path);
    let mut child = std::process::Command::new(&helper)
        .arg("--update-helper")
        .arg(installer_path)
        .arg(&current_exe)
        .arg(new_version)
        .arg(std::process::id().to_string())
        .arg(expected_sha256)
        .arg(&ready_path)
        .spawn()
        .map_err(|e| format!("Failed to start the update helper: {e}"))?;

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    loop {
        if ready_path.is_file() {
            let _ = fs::remove_file(&ready_path);
            return Ok(());
        }
        if let Some(status) = child
            .try_wait()
            .map_err(|e| format!("Failed to monitor the update helper: {e}"))?
        {
            let _ = fs::remove_file(&ready_path);
            return Err(format!(
                "Update helper exited before its window was ready ({status})"
            ));
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            let _ = fs::remove_file(&ready_path);
            return Err(
                "Update helper did not become ready within 8 seconds. The update was canceled."
                    .to_string(),
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// Runs the downloaded Inno Setup installer without its own window so the
/// update helper can draw the install progress UI itself.
pub fn run_update_installer_silent(
    installer_path: &Path,
    expected_sha256: &str,
    cancel: &AtomicBool,
    timeout: std::time::Duration,
) -> Result<(), String> {
    validate_pe_executable(installer_path)?;
    let actual_sha256 = sha256_file_hex(installer_path)?;
    if !actual_sha256.eq_ignore_ascii_case(expected_sha256) {
        return Err(format!(
            "Installer SHA-256 changed before execution (expected {expected_sha256}, got {actual_sha256})"
        ));
    }
    if cancel.load(std::sync::atomic::Ordering::Acquire) {
        return Err(UPDATE_INSTALL_CANCELED.to_string());
    }
    let mut child = std::process::Command::new(installer_path)
        .arg("/VERYSILENT")
        .arg("/SUPPRESSMSGBOXES")
        .arg("/NORESTART")
        .arg("/CLOSEAPPLICATIONS")
        .spawn()
        .map_err(|e| format!("Failed to start the installer: {e}"))?;
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(UPDATE_INSTALL_CANCELED.to_string());
        }
        if let Some(status) = child
            .try_wait()
            .map_err(|e| format!("Failed to monitor the installer: {e}"))?
        {
            return if status.success() {
                Ok(())
            } else {
                Err(format!(
                    "Installer exited with code {}",
                    status
                        .code()
                        .map(|code| code.to_string())
                        .unwrap_or_else(|| "unknown".to_string())
                ))
            };
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "Installer timed out after {} minutes",
                timeout.as_secs() / 60
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(80));
    }
}

/// Launches the installed executable, either after a silent update finishes or
/// to bring the app back when installation failed.
pub fn launch_installed_app(exe_path: &Path) -> Result<(), String> {
    if !exe_path.exists() {
        return Err(format!(
            "Installed executable not found: {}",
            exe_path.display()
        ));
    }
    std::process::Command::new(exe_path)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Failed to launch {}: {e}", exe_path.display()))
}

/// Resolves the executable to relaunch after a successful install. Prefers the
/// per-user install directory recorded by Inno Setup under
/// `HKCU\Software\AudioFlow\InstallDir`, falling back to `HKLM` for older
/// machine-wide layouts; this covers updates started from a portable copy or a
/// previous install location. Falls back to the executable beside the previous
/// one, then to the previous path.
pub fn resolve_updated_app_exe(previous_exe: &Path) -> PathBuf {
    #[cfg(windows)]
    if let Some(dir) = win_net::read_install_dir() {
        let candidate = Path::new(&dir).join("audioflow.exe");
        if candidate.is_file() {
            return candidate;
        }
    }
    if let Some(parent) = previous_exe.parent() {
        let sibling = parent.join("audioflow.exe");
        if sibling.is_file() {
            return sibling;
        }
    }
    previous_exe.to_path_buf()
}

/// Launches the freshly installed executable (falls back to `previous_exe` when
/// the installer did not record an install directory).
pub fn launch_updated_app(previous_exe: &Path) -> Result<(), String> {
    launch_installed_app(&resolve_updated_app_exe(previous_exe))
}

/// Blocks until process `pid` exits or `timeout` elapses. Returns `true` when
/// the process is gone (including when it had already exited).
pub fn wait_for_process_exit(pid: u32, timeout: std::time::Duration) -> bool {
    #[cfg(windows)]
    {
        win_net::wait_for_process_exit(pid, timeout)
    }
    #[cfg(not(windows))]
    {
        let _ = (pid, timeout);
        true
    }
}

pub fn open_allowed_url(url: &str) -> Result<(), String> {
    let allowed = url == GITHUB_REPO_URL
        || url.starts_with(&format!("{GITHUB_REPO_URL}/"))
        || url.starts_with("https://tanchjim.com/");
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
) -> Result<String, String> {
    #[cfg(windows)]
    {
        win_net::get_https_url_text_timed(url, accept, current_version, timeouts)
    }
    #[cfg(not(windows))]
    {
        let _ = (url, accept, current_version, timeouts);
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
    use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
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

    /// Reads the install directory recorded by the Inno Setup installer for the
    /// current user (per-user install). Falls back to the machine-wide value for
    /// older/external layouts.
    pub fn read_install_dir() -> Option<String> {
        read_install_dir_from(HKEY_CURRENT_USER)
            .or_else(|| read_install_dir_from(HKEY_LOCAL_MACHINE))
    }

    fn read_install_dir_from(root: HKEY) -> Option<String> {
        use windows::Win32::Foundation::ERROR_SUCCESS;
        use windows::Win32::System::Registry::{RegGetValueW, RRF_RT_REG_SZ};

        let subkey = utf16_z("Software\\AudioFlow");
        let value = utf16_z("InstallDir");
        let mut buf = vec![0u16; 512];
        let mut bytes = (buf.len() * 2) as u32;
        let status = unsafe {
            RegGetValueW(
                root,
                PCWSTR(subkey.as_ptr()),
                PCWSTR(value.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr() as *mut c_void),
                Some(&mut bytes),
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let len = (bytes as usize / 2).min(buf.len());
        let text = String::from_utf16_lossy(&buf[..len]);
        let trimmed = text.trim_end_matches('\0').trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    }

    pub fn wait_for_process_exit(pid: u32, timeout: std::time::Duration) -> bool {
        use windows::Win32::Foundation::{
            CloseHandle, GetLastError, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0,
        };
        use windows::Win32::System::Threading::{
            OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
        };

        unsafe {
            let handle = match OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                Ok(handle) => handle,
                Err(_) => {
                    // Only an invalid PID proves the process is gone. Access
                    // errors must not let installation overwrite a live app.
                    return GetLastError() == ERROR_INVALID_PARAMETER;
                }
            };
            let ms = timeout.as_millis().min(u32::MAX as u128) as u32;
            let result = WaitForSingleObject(handle, ms);
            let _ = CloseHandle(handle);
            result == WAIT_OBJECT_0
        }
    }

    pub fn get_https_url_text_timed(
        url: &str,
        accept: &str,
        version: &str,
        timeouts: Option<RequestTimeouts>,
    ) -> Result<String, String> {
        let (host, _port, path) = parse_https_url(url)?;
        get_https_text_timed(host, path, accept, version, timeouts)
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
            Some((h, p)) => (h, p.parse::<u16>().unwrap_or(443)),
            None => (host_port, 443),
        };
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
        get_https_text_with_etag_timed(host, path, accept, version, if_none_match, None)
    }

    pub fn get_https_text_with_etag_timed(
        host: &str,
        path: &str,
        accept: &str,
        version: &str,
        if_none_match: Option<&str>,
        timeouts: Option<RequestTimeouts>,
    ) -> Result<HttpTextResponse, String> {
        let agent = utf16_z(&format!("AudioFlow/{version}"));
        let host_w = utf16_z(host);
        let path_w = utf16_z(path);
        let mut raw_headers = format!("Accept: {accept}\r\n");
        if let Some(etag) = if_none_match {
            if !etag.trim().is_empty() {
                raw_headers.push_str(&format!("If-None-Match: {}\r\n", etag.trim()));
            }
        }
        let headers_w = utf16_z(&raw_headers);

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
            let _session = WinHttpHandle(h_session);
            apply_timeouts(h_session, timeouts);

            let redirect_policy =
                WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP.to_ne_bytes();
            let _ = WinHttpSetOption(
                Some(h_session),
                WINHTTP_OPTION_REDIRECT_POLICY,
                Some(&redirect_policy),
            );

            let h_connect = WinHttpConnect(h_session, PCWSTR(host_w.as_ptr()), 443, 0);
            if h_connect.is_null() {
                return Err(format!("WinHttpConnect failed: {:?}", GetLastError()));
            }
            let _connect = WinHttpHandle(h_connect);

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
            let _request = WinHttpHandle(h_request);

            // Slice without trailing null for WinHttpSendRequest
            let hdr_slice = &headers_w[..headers_w.len().saturating_sub(1)];
            WinHttpSendRequest(h_request, Some(hdr_slice), None, 0, 0, 0)
                .map_err(|e| format!("Network request failed: {e}"))?;
            WinHttpReceiveResponse(h_request, std::ptr::null_mut())
                .map_err(|e| format!("Response failed: {e}"))?;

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

            let mut etag_buf = vec![0u16; 128];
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
            loop {
                let mut avail: u32 = 0;
                WinHttpQueryDataAvailable(h_request, &mut avail)
                    .map_err(|e| format!("Read failed: {e}"))?;
                if avail == 0 {
                    break;
                }
                let to_read = (avail as usize).min(chunk.len()) as u32;
                let mut read: u32 = 0;
                WinHttpReadData(
                    h_request,
                    chunk.as_mut_ptr() as *mut c_void,
                    to_read,
                    &mut read,
                )
                .map_err(|e| format!("Read failed: {e}"))?;
                if read == 0 {
                    break;
                }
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
        let agent = utf16_z(&format!("AudioFlow/{version}"));
        let host_w = utf16_z(host);
        let path_w = utf16_z(path);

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
            let _session = WinHttpHandle(h_session);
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
            let _connect = WinHttpHandle(h_connect);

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
            let _request = WinHttpHandle(h_request);

            WinHttpSendRequest(h_request, None, None, 0, 0, 0)
                .map_err(|e| format!("Update download failed: {e}"))?;
            WinHttpReceiveResponse(h_request, std::ptr::null_mut())
                .map_err(|e| format!("Update response failed: {e}"))?;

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

            let mut tmp_os = dest.as_os_str().to_os_string();
            tmp_os.push(".dlpart");
            let tmp = PathBuf::from(tmp_os);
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

            let _ = fs::remove_file(dest);
            fs::rename(&tmp, dest).map_err(|e| format!("Finalize update file failed: {e}"))?;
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
        let cancel = AtomicBool::new(false);
        let error = run_update_installer_silent(
            &path,
            &"0".repeat(64),
            &cancel,
            std::time::Duration::from_secs(1),
        )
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
    fn release_url_candidates_use_official_github_only() {
        let canonical = "https://github.com/wyr12353/AudioFlow/releases/download/v0.6.5/AudioFlow_0.6.5_x64-setup.exe";
        let candidates = release_url_candidates(canonical);
        assert_eq!(candidates, vec![canonical.to_string()]);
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
    #[cfg(windows)]
    fn wait_for_process_exit_handles_running_and_missing_pids() {
        let mut child = std::process::Command::new("cmd")
            .args(["/C", "exit", "0"])
            .spawn()
            .unwrap();
        let pid = child.id();
        assert!(wait_for_process_exit(
            pid,
            std::time::Duration::from_secs(5)
        ));
        let _ = child.wait();
        // A PID that does not exist is reported as already exited.
        assert!(wait_for_process_exit(
            u32::MAX,
            std::time::Duration::from_millis(50)
        ));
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
