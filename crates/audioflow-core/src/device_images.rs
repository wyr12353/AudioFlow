//! Local per-device custom photo resolver with category SVG artwork fallback.
//!
//! Priority order:
//! 1. User custom photo (`<app_data_dir>/device_images/custom/<key>.<ext>`)
//! 2. `None` -> frontend renders built-in dual-theme SVG vector artwork.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::model::SavedThemeImage;
use crate::storage;

const MAX_IMAGE_BYTES: usize = 6 * 1024 * 1024;
const MAX_THEME_IMAGE_BYTES: usize = 12 * 1024 * 1024;
const MAX_THEME_IMAGES: usize = 24;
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

fn read_bounded_image(src_path: &Path, max_bytes: usize) -> Result<Vec<u8>, String> {
    let meta = fs::metadata(src_path).map_err(|e| format!("Failed to inspect image file: {e}"))?;
    if meta.len() == 0 {
        return Err("Selected image file is empty".to_string());
    }
    if meta.len() > max_bytes as u64 {
        return Err(format!(
            "Image file is too large (max {} MB)",
            max_bytes / (1024 * 1024)
        ));
    }
    let bytes = fs::read(src_path).map_err(|e| format!("Failed to read image file: {e}"))?;
    if bytes.is_empty() {
        return Err("Selected image file is empty".to_string());
    }
    if bytes.len() > max_bytes {
        return Err(format!(
            "Image file is too large (max {} MB)",
            max_bytes / (1024 * 1024)
        ));
    }
    Ok(bytes)
}

fn find_custom_image(key: &str) -> Option<PathBuf> {
    let dir = custom_dir();
    for ext in EXTENSIONS {
        let path = dir.join(format!("{key}.{ext}"));
        if path.is_file() && valid_image_with_limit(&path, MAX_IMAGE_BYTES) {
            return Some(path);
        }
    }
    None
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
    let bytes = read_bounded_image(src_path, MAX_IMAGE_BYTES)?;
    let (_, ext) = detect_image_mime(&bytes)
        .ok_or_else(|| "Unsupported image format (use PNG, JPG, or WebP)".to_string())?;

    let key = device_image_key(vid, pid, device_name);
    let dir = custom_dir();
    let dest = dir.join(format!("{key}.{ext}"));
    storage::write_bytes_atomic(&dest, &bytes)
        .map_err(|e| format!("Failed to save custom image: {e}"))?;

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

fn theme_images_dir() -> PathBuf {
    storage::app_data_dir().join("theme_images")
}

fn is_safe_single_filename(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && Path::new(name).components().count() == 1
}

fn valid_image_with_limit(path: &Path, max_bytes: usize) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    if metadata.len() == 0 || metadata.len() > max_bytes as u64 {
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

pub fn resolve_theme_image_path_in_dir(dir: &Path, item: &SavedThemeImage) -> Option<PathBuf> {
    if !is_safe_single_filename(&item.file_name) {
        return None;
    }
    let p = dir.join(&item.file_name);
    (p.is_file() && valid_image_with_limit(&p, MAX_THEME_IMAGE_BYTES)).then_some(p)
}

pub fn resolve_theme_image_path(item: &SavedThemeImage) -> Option<PathBuf> {
    resolve_theme_image_path_in_dir(&theme_images_dir(), item)
}

fn load_theme_images_in_dir(dir: &Path) -> Vec<SavedThemeImage> {
    let index_path = dir.join("index.json");
    fs::read_to_string(&index_path)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<SavedThemeImage>>(&s).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|item| {
            !item.id.trim().is_empty()
                && !item.name.trim().is_empty()
                && resolve_theme_image_path_in_dir(dir, item).is_some()
        })
        .take(MAX_THEME_IMAGES)
        .collect()
}

fn save_theme_images_index_in_dir(dir: &Path, items: &[SavedThemeImage]) -> Result<(), String> {
    let json = serde_json::to_string_pretty(items).map_err(|e| e.to_string())?;
    storage::write_atomic(&dir.join("index.json"), &json)
}

pub fn load_theme_images() -> Vec<SavedThemeImage> {
    load_theme_images_in_dir(&theme_images_dir())
}

fn add_theme_image_in_dir(dir: &Path, src_path: &Path) -> Result<SavedThemeImage, String> {
    static NEXT_THEME_IMG_SEQ: AtomicU64 = AtomicU64::new(1);

    let bytes = read_bounded_image(src_path, MAX_THEME_IMAGE_BYTES)?;
    let (_, ext) = detect_image_mime(&bytes)
        .ok_or_else(|| "Unsupported image format (use PNG, JPG, or WebP)".to_string())?;

    let mut items = load_theme_images_in_dir(dir);
    if items.len() >= MAX_THEME_IMAGES {
        return Err(format!(
            "Maximum of {MAX_THEME_IMAGES} saved theme images reached"
        ));
    }

    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = NEXT_THEME_IMG_SEQ.fetch_add(1, Ordering::Relaxed);
    let id = format!("ti-{millis}-{seq}");
    let file_name = format!("{id}.{ext}");
    let dest = dir.join(&file_name);

    storage::write_bytes_atomic(&dest, &bytes)
        .map_err(|e| format!("Failed to save theme image: {e}"))?;

    let name: String = src_path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Theme")
        .chars()
        .take(32)
        .collect();

    let saved = SavedThemeImage {
        id,
        name,
        file_name,
    };
    items.push(saved.clone());
    if let Err(err) = save_theme_images_index_in_dir(dir, &items) {
        let _ = fs::remove_file(&dest);
        return Err(err);
    }
    Ok(saved)
}

pub fn add_theme_image(src_path: &Path) -> Result<SavedThemeImage, String> {
    add_theme_image_in_dir(&theme_images_dir(), src_path)
}

fn delete_theme_image_in_dir(dir: &Path, id: &str) -> Result<Vec<SavedThemeImage>, String> {
    let mut items = load_theme_images_in_dir(dir);
    let mut removed_file: Option<String> = None;
    items.retain(|item| {
        if item.id == id {
            removed_file = Some(item.file_name.clone());
            false
        } else {
            true
        }
    });
    save_theme_images_index_in_dir(dir, &items)?;
    if let Some(fname) = removed_file {
        if is_safe_single_filename(&fname) {
            let _ = fs::remove_file(dir.join(fname));
        }
    }
    Ok(items)
}

pub fn delete_theme_image(id: &str) -> Result<Vec<SavedThemeImage>, String> {
    delete_theme_image_in_dir(&theme_images_dir(), id)
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn theme_image_gallery_add_load_and_delete_roundtrip() {
        let dir = std::env::temp_dir().join(format!(
            "audioflow_theme_images_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("aurora_night.png");
        fs::write(&src, b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR").unwrap();

        let store_dir = dir.join("store");
        let saved = add_theme_image_in_dir(&store_dir, &src).unwrap();
        assert_eq!(saved.name, "aurora_night");
        assert!(saved.file_name.ends_with(".png"));

        let loaded = load_theme_images_in_dir(&store_dir);
        assert_eq!(loaded, vec![saved.clone()]);
        assert!(resolve_theme_image_path_in_dir(&store_dir, &saved).is_some());

        let remaining = delete_theme_image_in_dir(&store_dir, &saved.id).unwrap();
        assert!(remaining.is_empty());
        assert!(resolve_theme_image_path_in_dir(&store_dir, &saved).is_none());

        fs::remove_dir_all(dir).unwrap();
    }
}
