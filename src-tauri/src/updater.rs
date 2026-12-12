use std::fs;
use std::path::{Path, PathBuf};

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

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    let (Some(cur), Some(cand)) = (parse_semver(current), parse_semver(candidate)) else {
        return false;
    };
    let core_cmp = (cand.major, cand.minor, cand.patch).cmp(&(cur.major, cur.minor, cur.patch));
    if core_cmp != std::cmp::Ordering::Equal {
        return core_cmp == std::cmp::Ordering::Greater;
    }
    match (&cur.pre, &cand.pre) {
        (Some(_), None) => true, // 0.2.0 > 0.2.0-beta.1
        (None, Some(_)) => false, // 0.2.0-beta.1 < 0.2.0
        (None, None) => false, // identical
        (Some(a), Some(b)) => cmp_prerelease(b, a) == std::cmp::Ordering::Greater,
    }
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

fn to_check_result(current_version: &str, rel: GitHubRelease) -> UpdateCheckResult {
    let latest_version = rel.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    let has_update = is_newer_version(current_version, &latest_version);
    let asset = pick_installer_asset(&rel.assets);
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
        published_at: None,
    })
}

pub fn check_for_updates(current_version: &str, channel: &str) -> Result<UpdateCheckResult, String> {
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
                    .max_by(|a, b| {
                        if is_newer_version(&a.tag_name, &b.tag_name) {
                            std::cmp::Ordering::Less
                        } else if is_newer_version(&b.tag_name, &a.tag_name) {
                            std::cmp::Ordering::Greater
                        } else {
                            std::cmp::Ordering::Equal
                        }
                    })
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

pub fn download_update_installer<F>(
    url: &str,
    dest: &Path,
    current_version: &str,
    on_progress: F,
) -> Result<(), String>
where
    F: FnMut(u64, u64),
{
    if !url.starts_with(&format!("{GITHUB_REPO_URL}/"))
        && !url.starts_with("https://objects.githubusercontent.com/")
    {
        return Err("Update URL is outside the trusted GitHub release origin".to_string());
    }
    #[cfg(windows)]
    {
        win_net::download_https_url(url, dest, current_version, on_progress)
    }
    #[cfg(not(windows))]
    {
        let _ = (dest, current_version, on_progress);
        Err("Auto-update download is only supported on Windows".to_string())
    }
}

pub fn launch_update_installer(installer_path: &Path) -> Result<(), String> {
    soft_eq::validate_pe_installer(installer_path)?;
    #[cfg(windows)]
    {
        win_net::shell_open(&installer_path.display().to_string())
    }
    #[cfg(not(windows))]
    {
        Err("Installer launch is only supported on Windows".to_string())
    }
}

pub fn open_allowed_url(url: &str) -> Result<(), String> {
    let allowed = url.starts_with(GITHUB_REPO_URL)
        || url.starts_with("https://sourceforge.net/projects/equalizerapo");
    if !allowed {
        return Err("Blocked opening untrusted URL".to_string());
    }
    #[cfg(windows)]
    {
        win_net::shell_open(url)
    }
    #[cfg(not(windows))]
    {
        Err("Opening links is only supported on Windows".to_string())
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
    use std::io::Write;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::GetLastError;
    use windows::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
        WinHttpSendRequest, WinHttpSetOption, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_FLAG_SECURE, WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS,
        WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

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
        let agent = utf16_z(&format!("AudioFlow/{version}"));
        let host_w = utf16_z(host);
        let path_w = utf16_z(path);
        let headers_w = utf16_z(&format!("Accept: {accept}\r\n"));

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

            let redirect_policy = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS.to_ne_bytes();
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

            if status_code == 403 {
                return Err("GitHub API rate limit reached, please try again later".to_string());
            }
            if status_code == 404 {
                return Err("No published release found on GitHub".to_string());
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
                WinHttpReadData(h_request, chunk.as_mut_ptr() as *mut c_void, to_read, &mut read)
                    .map_err(|e| format!("Read failed: {e}"))?;
                if read == 0 {
                    break;
                }
                body.extend_from_slice(&chunk[..read as usize]);
                if body.len() > 2 * 1024 * 1024 {
                    break;
                }
            }
            String::from_utf8(body).map_err(|e| format!("Invalid UTF-8 response: {e}"))
        }
    }

    pub fn download_https_url<F>(
        url: &str,
        dest: &Path,
        version: &str,
        mut on_progress: F,
    ) -> Result<(), String>
    where
        F: FnMut(u64, u64),
    {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create update dir failed: {e}"))?;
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

            let redirect_policy = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS.to_ne_bytes();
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

            let tmp = dest.with_extension("part");
            let mut file =
                fs::File::create(&tmp).map_err(|e| format!("Failed creating update file: {e}"))?;
            let mut downloaded: u64 = 0;
            let mut buf = vec![0u8; 32 * 1024];

            on_progress(0, total_bytes);
            loop {
                let mut avail: u32 = 0;
                WinHttpQueryDataAvailable(h_request, &mut avail)
                    .map_err(|e| format!("Download interrupted: {e}"))?;
                if avail == 0 {
                    break;
                }
                let to_read = (avail as usize).min(buf.len()) as u32;
                let mut read: u32 = 0;
                WinHttpReadData(h_request, buf.as_mut_ptr() as *mut c_void, to_read, &mut read)
                    .map_err(|e| format!("Download read failed: {e}"))?;
                if read == 0 {
                    break;
                }
                file.write_all(&buf[..read as usize])
                    .map_err(|e| format!("Write update failed: {e}"))?;
                downloaded += read as u64;
                on_progress(downloaded, total_bytes);
            }
            file.flush().map_err(|e| format!("Flush failed: {e}"))?;
            drop(file);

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
    #[ignore]
    fn live_github_release_check_smoke() {
        let res = check_for_updates("0.1.0", "stable").expect("GitHub release check failed");
        println!("GitHub release check: {res:?}");
        assert!(!res.latest_version.is_empty());
        assert!(res.release_url.contains("github.com/wyr12353/AudioFlow"));
    }
}
