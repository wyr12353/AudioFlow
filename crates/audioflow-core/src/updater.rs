use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use serde::Deserialize;

use crate::model::UpdateCheckResult;
use crate::soft_eq;

pub const GITHUB_REPO_URL: &str = "https://github.com/wyr12353/AudioFlow";
const REPO_SLUG: &str = "wyr12353/AudioFlow";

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

fn check_via_web_latest(current_version: &str) -> Result<UpdateCheckResult, String> {
    let body = http_get_host_json(
        "github.com",
        &format!("/{REPO_SLUG}/releases/latest"),
        "application/json",
        current_version,
    )?;
    let parsed: GitHubWebLatest =
        serde_json::from_str(&body).map_err(|e| format!("Invalid GitHub web release JSON: {e}"))?;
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

    match http_get_host_json(
        "api.github.com",
        &api_path,
        "application/vnd.github+json",
        current_version,
    ) {
        Ok(body) => {
            if include_pre {
                let releases: Vec<GitHubRelease> = serde_json::from_str(&body)
                    .map_err(|e| format!("Invalid GitHub releases JSON: {e}"))?;
                let best = releases
                    .into_iter()
                    .filter(|r| !r.draft)
                    .max_by(|a, b| parse_semver(&a.tag_name).cmp(&parse_semver(&b.tag_name)))
                    .ok_or_else(|| "No published releases found".to_string())?;
                Ok(to_check_result(current_version, best))
            } else {
                let rel: GitHubRelease = serde_json::from_str(&body)
                    .map_err(|e| format!("Invalid GitHub release JSON: {e}"))?;
                Ok(to_check_result(current_version, rel))
            }
        }
        Err(api_err) => {
            // Fallback to github.com/releases/latest JSON (unaffected by api.github.com 60 req/hr IP limit)
            check_via_web_latest(current_version).map_err(|_| api_err)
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
    std::env::temp_dir()
        .join("AudioFlow")
        .join("updates")
        .join(final_name)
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

/// Verifies a downloaded update installer against `SHA256SUMS.txt` (fail-closed).
/// Deletes `dest` immediately if checksum metadata is missing, untrusted, or mismatched.
pub fn verify_update_checksum(
    dest: &Path,
    asset_name: &str,
    checksum_url: Option<&str>,
    current_version: &str,
) -> Result<(), String> {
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
    let sums_text =
        win_net::get_https_url_text(url, "text/plain", current_version).map_err(|e| {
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
    Ok(())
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
    if !is_trusted_release_url(url) {
        return Err("Update URL is outside the trusted GitHub release origin".to_string());
    }
    download_https_pe_installer(url, dest, current_version, None, on_progress)
}

pub(crate) fn download_https_pe_installer<F>(
    url: &str,
    dest: &Path,
    version: &str,
    cancel: Option<&AtomicBool>,
    on_progress: F,
) -> Result<(), String>
where
    F: FnMut(u64, u64),
{
    #[cfg(windows)]
    {
        win_net::download_https_url(url, dest, version, cancel, on_progress)
    }
    #[cfg(not(windows))]
    {
        let _ = (url, dest, version, cancel, on_progress);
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

pub fn launch_update_installer(installer_path: &Path) -> Result<(), String> {
    soft_eq::validate_pe_installer(installer_path)?;
    shell_open_target(&installer_path.display().to_string())
}

pub fn open_allowed_url(url: &str) -> Result<(), String> {
    let allowed = url == GITHUB_REPO_URL
        || url.starts_with(&format!("{GITHUB_REPO_URL}/"))
        || url == "https://sourceforge.net/projects/equalizerapo"
        || url.starts_with("https://sourceforge.net/projects/equalizerapo/")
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
    #[cfg(windows)]
    {
        win_net::get_https_text(host, path, accept, current_version)
    }
    #[cfg(not(windows))]
    {
        let _ = (host, path, accept, current_version);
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
        WinHttpSendRequest, WinHttpSetOption, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_FLAG_SECURE, WINHTTP_OPTION_REDIRECT_POLICY,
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

    pub fn get_https_url_text(url: &str, accept: &str, version: &str) -> Result<String, String> {
        let (host, _port, path) = parse_https_url(url)?;
        get_https_text(host, path, accept, version)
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

    pub fn get_https_text(
        host: &str,
        path: &str,
        accept: &str,
        version: &str,
    ) -> Result<String, String> {
        let resp = get_https_text_with_etag(host, path, accept, version, None)?;
        Ok(resp.body)
    }

    pub fn get_https_text_with_etag(
        host: &str,
        path: &str,
        accept: &str,
        version: &str,
        if_none_match: Option<&str>,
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
            return Err(soft_eq::DOWNLOAD_CANCELED_ERR.to_string());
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
                        return Err(soft_eq::DOWNLOAD_CANCELED_ERR.to_string());
                    }
                    let mut avail: u32 = 0;
                    WinHttpQueryDataAvailable(h_request, &mut avail)
                        .map_err(|e| format!("Download interrupted: {e}"))?;
                    if avail == 0 {
                        break;
                    }
                    if is_canceled() {
                        return Err(soft_eq::DOWNLOAD_CANCELED_ERR.to_string());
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

            if let Err(e) = soft_eq::validate_pe_installer(&tmp) {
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
    #[ignore]
    fn live_github_release_check_smoke() {
        let res = check_for_updates("0.1.0", "stable").expect("GitHub release check failed");
        println!("GitHub release check: {res:?}");
        assert!(!res.latest_version.is_empty());
        assert!(res.release_url.contains("github.com/wyr12353/AudioFlow"));
    }
}
