//! Local per-device custom photo resolver with category SVG artwork fallback.
//!
//! Priority order:
//! 1. User custom photo (`<app_data_dir>/device_images/custom/<key>.<ext>`)
//! 2. `None` -> frontend renders built-in dual-theme SVG vector artwork.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::storage;

const MAX_IMAGE_BYTES: usize = 6 * 1024 * 1024;
const EXTENSIONS: &[&str] = &["png", "jpg", "webp"];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceImageResult {
    pub path: Option<String>,
    /// `"custom"` | `"fallback"`
    pub source: String,
}

fn fnv1a_hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in input.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

pub fn device_image_key(vid: Option<u16>, pid: Option<u16>, device_name: &str) -> String {
    match (vid, pid) {
        (Some(v), Some(p)) if v != 0 && p != 0 => format!("{v:04x}_{p:04x}"),
        _ => format!(
            "name_{}",
            fnv1a_hex(&device_name.trim().to_ascii_lowercase())
        ),
    }
}

fn custom_dir() -> PathBuf {
    storage::app_data_dir().join("device_images").join("custom")
}

/// Detect image MIME type & canonical extension from magic bytes (never trusts filename alone).
pub fn detect_image_mime(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        return Some(("image/png", "png"));
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some(("image/jpeg", "jpg"));
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(("image/webp", "webp"));
    }
    None
}

pub fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn valid_custom_image(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    if metadata.len() == 0 || metadata.len() > MAX_IMAGE_BYTES as u64 {
        return false;
    }
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut header = [0u8; 12];
    let Ok(read) = file.read(&mut header) else {
        return false;
    };
    detect_image_mime(&header[..read]).is_some()
}

fn find_custom_image(key: &str) -> Option<PathBuf> {
    let dir = custom_dir();
    for ext in EXTENSIONS {
        let path = dir.join(format!("{key}.{ext}"));
        if path.is_file() && valid_custom_image(&path) {
            return Some(path);
        }
    }
    None
}

pub fn resolve_device_image(
    vid: Option<u16>,
    pid: Option<u16>,
    device_name: &str,
) -> DeviceImageResult {
    resolve_device_image_with_fallback(vid, pid, device_name, None)
}

pub fn resolve_device_image_with_fallback(
    vid: Option<u16>,
    pid: Option<u16>,
    device_name: &str,
    legacy_name: Option<&str>,
) -> DeviceImageResult {
    let key = device_image_key(vid, pid, device_name);

    if let Some(path) = find_custom_image(&key) {
        return DeviceImageResult {
            path: Some(path.display().to_string()),
            source: "custom".to_string(),
        };
    }

    if let Some(legacy) = legacy_name {
        let legacy_key = device_image_key(vid, pid, legacy);
        if legacy_key != key {
            if let Some(path) = find_custom_image(&legacy_key) {
                return DeviceImageResult {
                    path: Some(path.display().to_string()),
                    source: "custom".to_string(),
                };
            }
        }
    }

    DeviceImageResult {
        path: None,
        source: "fallback".to_string(),
    }
}

pub fn save_custom_device_image(
    vid: Option<u16>,
    pid: Option<u16>,
    device_name: &str,
    src_path: &Path,
) -> Result<DeviceImageResult, String> {
    let bytes = fs::read(src_path).map_err(|e| format!("Failed to read image file: {e}"))?;
    if bytes.is_empty() {
        return Err("Selected image file is empty".to_string());
    }
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err("Image file is too large (max 6 MB)".to_string());
    }
    let (_, ext) = detect_image_mime(&bytes)
        .ok_or_else(|| "Unsupported image format (use PNG, JPG, or WebP)".to_string())?;

    let key = device_image_key(vid, pid, device_name);
    let dir = custom_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create image cache dir: {e}"))?;

    let dest = dir.join(format!("{key}.{ext}"));
    let stage = storage::write_staged_file(&dest, &bytes)
        .map_err(|e| format!("Failed to stage custom image: {e}"))?;
    if let Err(error) = fs::rename(&stage, &dest) {
        let _ = fs::remove_file(&stage);
        return Err(format!("Failed to save custom image: {error}"));
    }

    for old_ext in EXTENSIONS {
        if *old_ext == ext {
            continue;
        }
        let old = dir.join(format!("{key}.{old_ext}"));
        if old.is_file() {
            let _ = fs::remove_file(old);
        }
    }

    Ok(DeviceImageResult {
        path: Some(dest.display().to_string()),
        source: "custom".to_string(),
    })
}

pub fn clear_custom_device_image(
    vid: Option<u16>,
    pid: Option<u16>,
    device_name: &str,
) -> DeviceImageResult {
    let key = device_image_key(vid, pid, device_name);
    let dir = custom_dir();
    for ext in EXTENSIONS {
        let p = dir.join(format!("{key}.{ext}"));
        if p.is_file() {
            let _ = fs::remove_file(p);
        }
    }
    DeviceImageResult {
        path: None,
        source: "fallback".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_encodes_rfc4648_vectors() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn detects_magic_bytes() {
        assert_eq!(
            detect_image_mime(b"\x89PNG\r\n\x1a\n\x00"),
            Some(("image/png", "png"))
        );
        assert_eq!(
            detect_image_mime(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some(("image/jpeg", "jpg"))
        );
        assert_eq!(
            detect_image_mime(b"RIFF\x12\x34\x56\x78WEBP"),
            Some(("image/webp", "webp"))
        );
        assert_eq!(detect_image_mime(b"GIF89a"), None);
    }
}
