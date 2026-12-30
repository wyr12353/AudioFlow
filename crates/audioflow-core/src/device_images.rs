//! Local per-device custom photo resolver with category SVG artwork fallback.
//!
//! Priority order:
//! 1. User custom photo (`<app_data_dir>/device_images/custom/<key>.<ext>`)
//! 2. `None` -> frontend renders built-in dual-theme SVG vector artwork.

use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use crate::model::{SavedThemeImage, UnifiedDevice};
use crate::state::lock_unpoison;
use crate::storage::{self, fnv1a_hex};

const MAX_THEME_IMAGE_BYTES: usize = 12 * 1024 * 1024;
const MAX_THEME_IMAGES: usize = 24;
const EXTENSIONS: &[&str] = &["png", "jpg", "webp"];
static THEME_LIBRARY_LOCK: Mutex<()> = Mutex::new(());
static NEXT_THEME_IMG_ID: AtomicU64 = AtomicU64::new(1);

pub fn device_image_key(vid: Option<u16>, pid: Option<u16>, device_name: &str) -> String {
    match (vid, pid) {
        (Some(v), Some(p)) if v != 0 && p != 0 => format!("{v:04x}_{p:04x}"),
        _ => format!(
            "name_{}",
            fnv1a_hex(&device_name.trim().to_ascii_lowercase())
        ),
    }
}

pub fn stable_device_image_key(device: &UnifiedDevice) -> String {
    if let Some(serial) = device
        .serial
        .as_deref()
        .map(str::trim)
        .filter(|serial| !serial.is_empty())
    {
        return format!(
            "serial_{}",
            fnv1a_hex(&format!(
                "{:04x}:{:04x}:{}",
                device.vid.unwrap_or(0),
                device.pid.unwrap_or(0),
                serial
            ))
        );
    }
    format!(
        "endpoint_{}",
        fnv1a_hex(&device.endpoint_id.trim().to_ascii_lowercase())
    )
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

const MAX_IMAGE_DIMENSION: u32 = 16_384;
const MAX_IMAGE_PIXELS: u64 = 64_000_000;

fn parse_image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.len() >= 24 {
        let ihdr_len = u32::from_be_bytes(bytes[8..12].try_into().ok()?);
        if ihdr_len != 13 || &bytes[12..16] != b"IHDR" {
            return None;
        }
        let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
        let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
        return Some((width, height));
    }
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut index = 2usize;
        while index + 4 <= bytes.len() {
            if bytes[index] != 0xFF {
                index += 1;
                continue;
            }
            let mut marker = bytes[index + 1];
            index += 2;
            while marker == 0xFF {
                marker = *bytes.get(index)?;
                index += 1;
            }
            match marker {
                0xD8 | 0xD9 | 0x01 | 0xD0..=0xD7 => continue,
                0xDA => return None,
                _ => {}
            }
            let segment_len =
                u16::from_be_bytes([*bytes.get(index)?, *bytes.get(index + 1)?]) as usize;
            if segment_len < 2 || index + segment_len > bytes.len() {
                return None;
            }
            if matches!(
                marker,
                0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
            ) && segment_len >= 7
            {
                let height = u16::from_be_bytes([bytes[index + 3], bytes[index + 4]]) as u32;
                let width = u16::from_be_bytes([bytes[index + 5], bytes[index + 6]]) as u32;
                return Some((width, height));
            }
            index += segment_len;
        }
        return None;
    }
    if bytes.len() >= 16 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        match &bytes[12..16] {
            b"VP8X" if bytes.len() >= 30 => {
                let width = 1 + (bytes[24] as u32
                    | (bytes[25] as u32) << 8
                    | (bytes[26] as u32) << 16);
                let height = 1 + (bytes[27] as u32
                    | (bytes[28] as u32) << 8
                    | (bytes[29] as u32) << 16);
                return Some((width, height));
            }
            b"VP8 " if bytes.len() >= 30 => {
                if bytes[23..26] != [0x9d, 0x01, 0x2a] {
                    return None;
                }
                let width = (u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3fff) as u32;
                let height = (u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3fff) as u32;
                return Some((width, height));
            }
            b"VP8L" if bytes.len() >= 25 && bytes[20] == 0x2f => {
                let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
                let width = (bits & 0x3fff) + 1;
                let height = ((bits >> 14) & 0x3fff) + 1;
                return Some((width, height));
            }
            _ => {}
        }
    }
    None
}

fn validate_image_dimensions_pair(width: u32, height: u32) -> Result<(), String> {
    if width == 0
        || height == 0
        || width > MAX_IMAGE_DIMENSION
        || height > MAX_IMAGE_DIMENSION
        || u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS
    {
        return Err(format!(
            "Image dimensions {width}x{height} exceed the supported limit"
        ));
    }
    Ok(())
}

fn validate_image_dimensions(bytes: &[u8]) -> Result<(), String> {
    let Some((width, height)) = parse_image_dimensions(bytes) else {
        return Err("Image dimensions could not be validated".to_string());
    };
    validate_image_dimensions_pair(width, height)
}

/// Parses image dimensions from an open file by reading only headers/markers
/// (30 bytes for PNG/WebP, seeking across JPEG segments) so validating saved
/// images never loads multi-megabyte files into memory.
fn parse_image_dimensions_from_file(path: &Path, max_bytes: usize) -> Option<(u32, u32)> {
    use std::io::{Seek, SeekFrom};
    let mut file = fs::File::open(path).ok()?;
    let mut head = [0u8; 32];
    let n = file.read(&mut head).ok()?;
    let head = &head[..n];
    detect_image_mime(head)?;
    if head.starts_with(b"\x89PNG\r\n\x1a\n") || (n >= 12 && &head[0..4] == b"RIFF") {
        return parse_image_dimensions(head);
    }
    // JPEG: seek across marker segments until SOF0..SOF15 (capped by file size).
    if n >= 2 && head[0] == 0xFF && head[1] == 0xD8 {
        file.seek(SeekFrom::Start(2)).ok()?;
        let mut pos = 2u64;
        let limit = max_bytes as u64;
        for _ in 0..512 {
            if pos + 4 > limit {
                return None;
            }
            let mut b = [0u8; 1];
            loop {
                file.read_exact(&mut b).ok()?;
                pos += 1;
                if b[0] == 0xFF {
                    break;
                }
                if pos >= limit {
                    return None;
                }
            }
            let mut marker = 0xFFu8;
            while marker == 0xFF {
                file.read_exact(&mut b).ok()?;
                pos += 1;
                marker = b[0];
                if pos >= limit {
                    return None;
                }
            }
            match marker {
                0xD8 | 0xD9 | 0x01 | 0xD0..=0xD7 => continue,
                0xDA => return None,
                _ => {}
            }
            let mut len_buf = [0u8; 2];
            file.read_exact(&mut len_buf).ok()?;
            pos += 2;
            let seg_len = u16::from_be_bytes(len_buf) as u64;
            if seg_len < 2 || pos + seg_len - 2 > limit {
                return None;
            }
            if matches!(
                marker,
                0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
            ) && seg_len >= 7
            {
                let mut sof = [0u8; 5];
                file.read_exact(&mut sof).ok()?;
                let height = u16::from_be_bytes([sof[1], sof[2]]) as u32;
                let width = u16::from_be_bytes([sof[3], sof[4]]) as u32;
                return Some((width, height));
            }
            file.seek(SeekFrom::Current((seg_len - 2) as i64)).ok()?;
            pos += seg_len - 2;
        }
    }
    None
}

fn read_bounded_image(src_path: &Path, max_bytes: usize) -> Result<Vec<u8>, String> {
    let file =
        fs::File::open(src_path).map_err(|e| format!("Failed to open image file: {e}"))?;
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Failed to read image file: {e}"))?;
    if bytes.is_empty() {
        return Err("Selected image file is empty".to_string());
    }
    if bytes.len() > max_bytes {
        return Err(format!(
            "Image file is too large (max {} MB)",
            max_bytes / (1024 * 1024)
        ));
    }
    if detect_image_mime(&bytes).is_none() {
        return Err("Unsupported image format (use PNG, JPG, or WebP)".to_string());
    }
    validate_image_dimensions(&bytes)?;
    Ok(bytes)
}

pub fn legacy_custom_device_images() -> Vec<(String, PathBuf)> {
    fs::read_dir(custom_dir())
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let ext = path.extension()?.to_str()?.to_ascii_lowercase();
            if !path.is_file() || !EXTENSIONS.contains(&ext.as_str()) {
                return None;
            }
            Some((path.file_stem()?.to_str()?.to_string(), path))
        })
        .collect()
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
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() > max_bytes as u64 {
        return false;
    }
    parse_image_dimensions_from_file(path, max_bytes)
        .is_some_and(|(w, h)| validate_image_dimensions_pair(w, h).is_ok())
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
    let _guard = lock_unpoison(&THEME_LIBRARY_LOCK);
    load_theme_images_in_dir(&theme_images_dir())
}

fn commit_theme_image_bytes(
    dir: &Path,
    preferred_id: Option<&str>,
    name: &str,
    fallback_name: &str,
    bytes: &[u8],
    limit_err: &str,
) -> Result<SavedThemeImage, String> {
    let (_, ext) = detect_image_mime(bytes)
        .ok_or_else(|| "Unsupported image format (use PNG, JPG, or WebP)".to_string())?;
    let mut items = load_theme_images_in_dir(dir);
    if let Some(existing) = items.iter().find(|item| {
        let Some(path) = resolve_theme_image_path_in_dir(dir, item) else {
            return false;
        };
        fs::metadata(&path).is_ok_and(|meta| meta.len() == bytes.len() as u64)
            && fs::read(&path).ok().as_deref() == Some(bytes)
    }) {
        return Ok(existing.clone());
    }
    if items.len() >= MAX_THEME_IMAGES {
        return Err(limit_err.to_string());
    }

    let id = match preferred_id {
        Some(pref)
            if pref.starts_with("ti-")
                && pref.len() <= 96
                && pref
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
                && !items.iter().any(|item| item.id == pref) =>
        {
            pref.to_string()
        }
        _ => loop {
            let millis = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let seq = NEXT_THEME_IMG_ID.fetch_add(1, Ordering::Relaxed);
            let candidate = format!("ti-{millis}-{seq}");
            if !items.iter().any(|item| item.id == candidate) {
                break candidate;
            }
        },
    };
    let file_name = format!("{id}.{ext}");
    let dest = dir.join(&file_name);

    storage::write_bytes_atomic(&dest, bytes)
        .map_err(|e| format!("Failed to save theme image: {e}"))?;

    let trimmed_name: String = name.trim().chars().take(32).collect();
    let saved = SavedThemeImage {
        id,
        name: if trimmed_name.is_empty() {
            fallback_name.to_string()
        } else {
            trimmed_name
        },
        file_name,
    };
    items.push(saved.clone());
    if let Err(err) = save_theme_images_index_in_dir(dir, &items) {
        let _ = fs::remove_file(&dest);
        return Err(err);
    }
    Ok(saved)
}

fn add_theme_image_in_dir(dir: &Path, src_path: &Path) -> Result<SavedThemeImage, String> {
    let bytes = read_bounded_image(src_path, MAX_THEME_IMAGE_BYTES)?;
    let name = src_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Theme");
    commit_theme_image_bytes(
        dir,
        None,
        name,
        "Theme",
        &bytes,
        &format!("Maximum of {MAX_THEME_IMAGES} saved theme images reached"),
    )
}

pub fn add_theme_image(src_path: &Path) -> Result<SavedThemeImage, String> {
    let _guard = lock_unpoison(&THEME_LIBRARY_LOCK);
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
    let _guard = THEME_LIBRARY_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let theme_dir = theme_images_dir();
    let removed_bytes = load_theme_images_in_dir(&theme_dir)
        .into_iter()
        .find(|item| item.id == id)
        .and_then(|item| resolve_theme_image_path_in_dir(&theme_dir, &item))
        .and_then(|path| fs::read(path).ok());
    let remaining = delete_theme_image_in_dir(&theme_dir, id)?;
    if let Some(bytes) = removed_bytes {
        remove_custom_images_matching(&custom_dir(), &bytes);
    }
    Ok(remaining)
}

pub fn export_theme_image_files() -> Result<Vec<(SavedThemeImage, Vec<u8>)>, String> {
    let _guard = THEME_LIBRARY_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = theme_images_dir();
    load_theme_images_in_dir(&dir)
        .into_iter()
        .map(|item| {
            let path = resolve_theme_image_path_in_dir(&dir, &item)
                .ok_or_else(|| format!("Saved image '{}' is missing or invalid", item.name))?;
            let bytes = fs::read(&path)
                .map_err(|error| format!("Failed to read saved image '{}': {error}", item.name))?;
            Ok((item, bytes))
        })
        .collect()
}

pub fn restore_theme_image(
    preferred_id: &str,
    name: &str,
    bytes: &[u8],
) -> Result<(SavedThemeImage, Option<String>), String> {
    let _guard = lock_unpoison(&THEME_LIBRARY_LOCK);
    if bytes.len() > MAX_THEME_IMAGE_BYTES {
        return Err(format!(
            "Backup image is too large (max {} MB)",
            MAX_THEME_IMAGE_BYTES / (1024 * 1024)
        ));
    }
    validate_image_dimensions(bytes)?;
    let saved = commit_theme_image_bytes(
        &theme_images_dir(),
        Some(preferred_id),
        name,
        "Restored image",
        bytes,
        &format!("Restoring the backup would exceed the {MAX_THEME_IMAGES}-image library limit"),
    )?;
    let remapped_from = (saved.id != preferred_id).then(|| preferred_id.to_string());
    Ok((saved, remapped_from))
}

/// Snapshot of the theme-image library used to roll back a failed backup import.
pub struct ThemeLibrarySnapshot {
    index: Vec<SavedThemeImage>,
}

pub fn theme_library_snapshot() -> Result<ThemeLibrarySnapshot, String> {
    let _guard = THEME_LIBRARY_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = theme_images_dir();
    Ok(ThemeLibrarySnapshot {
        index: load_theme_images_in_dir(&dir),
    })
}

/// Removes images added since `snapshot` and restores the previous index.
pub fn rollback_theme_library(snapshot: &ThemeLibrarySnapshot) -> Result<(), String> {
    let _guard = THEME_LIBRARY_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = theme_images_dir();
    let keep: HashSet<&str> = snapshot.index.iter().map(|item| item.id.as_str()).collect();
    let current = load_theme_images_in_dir(&dir);
    for item in current {
        if !keep.contains(item.id.as_str()) {
            let _ = fs::remove_file(dir.join(&item.file_name));
        }
    }
    save_theme_images_index_in_dir(&dir, &snapshot.index)
}

pub fn cleanup_orphaned_theme_files() -> usize {
    let _guard = THEME_LIBRARY_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = theme_images_dir();
    let referenced = load_theme_images_in_dir(&dir)
        .into_iter()
        .map(|item| item.file_name)
        .collect::<HashSet<_>>();
    let Ok(entries) = fs::read_dir(&dir) else {
        return 0;
    };
    let mut removed = 0;
    for path in entries.filter_map(Result::ok).map(|entry| entry.path()) {
        let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let orphan_image = file_name.starts_with("ti-")
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
            && !referenced.contains(file_name);
        let abandoned_stage = file_name.ends_with(".stage");
        if (orphan_image || abandoned_stage) && fs::remove_file(path).is_ok() {
            removed += 1;
        }
    }
    removed
}

fn remove_custom_images_matching(dir: &Path, bytes: &[u8]) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for path in entries.filter_map(Result::ok).map(|entry| entry.path()) {
        let same_file = fs::metadata(&path)
            .map(|meta| meta.len() == bytes.len() as u64)
            .unwrap_or(false)
            && fs::read(&path)
                .map(|existing| existing == bytes)
                .unwrap_or(false);
        if same_file {
            let _ = fs::remove_file(path);
        }
    }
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

    fn image_identity_device(serial: Option<&str>, endpoint_id: &str) -> UnifiedDevice {
        UnifiedDevice {
            device_key: format!("legacy-{endpoint_id}"),
            endpoint_id: endpoint_id.to_string(),
            name: "Same Model".to_string(),
            is_default: false,
            volume: 0.5,
            muted: false,
            volume_known: true,
            current_format: None,
            supported_formats: Vec::new(),
            vid: Some(0x1234),
            pid: Some(0x5678),
            manufacturer: None,
            product: Some("Same Model".to_string()),
            serial: serial.map(str::to_string),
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

    #[test]
    fn image_identity_separates_identical_models_without_serial_numbers() {
        let first = image_identity_device(None, "endpoint-a");
        let second = image_identity_device(None, "endpoint-b");
        assert_ne!(
            stable_device_image_key(&first),
            stable_device_image_key(&second)
        );

        let serial_a = image_identity_device(Some("serial-a"), "endpoint-c");
        let serial_a_reconnected =
            image_identity_device(Some("serial-a"), "endpoint-d");
        assert_eq!(
            stable_device_image_key(&serial_a),
            stable_device_image_key(&serial_a_reconnected)
        );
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
        fs::write(
            &src,
            b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01",
        )
        .unwrap();

        let store_dir = dir.join("store");
        let saved = add_theme_image_in_dir(&store_dir, &src).unwrap();
        assert_eq!(saved.name, "aurora_night");
        assert!(saved.file_name.ends_with(".png"));

        let loaded = load_theme_images_in_dir(&store_dir);
        assert_eq!(loaded, vec![saved.clone()]);
        assert!(resolve_theme_image_path_in_dir(&store_dir, &saved).is_some());
        let duplicate = add_theme_image_in_dir(&store_dir, &src).unwrap();
        assert_eq!(duplicate.id, saved.id);
        assert_eq!(load_theme_images_in_dir(&store_dir).len(), 1);

        let remaining = delete_theme_image_in_dir(&store_dir, &saved.id).unwrap();
        assert!(remaining.is_empty());
        assert!(resolve_theme_image_path_in_dir(&store_dir, &saved).is_none());

        fs::remove_dir_all(dir).unwrap();
    }

    fn fake_png_header(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR".to_vec();
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes
    }

    #[test]
    fn image_dimension_validation_caps_pixels_and_requires_png_ihdr() {
        assert!(validate_image_dimensions(&fake_png_header(7680, 4320)).is_ok()); // 8K wallpaper
        assert!(validate_image_dimensions(&fake_png_header(8000, 8000)).is_ok());
        assert!(validate_image_dimensions(&fake_png_header(8000, 8001)).is_err());
        assert!(validate_image_dimensions(&fake_png_header(9000, 9000)).is_err());
        assert!(validate_image_dimensions(&fake_png_header(0, 10)).is_err());
        assert!(validate_image_dimensions(&fake_png_header(16_385, 1)).is_err());

        let mut bad_chunk = fake_png_header(1, 1);
        bad_chunk[12..16].copy_from_slice(b"IDAT");
        assert!(parse_image_dimensions(&bad_chunk).is_none());
        let mut bad_len = fake_png_header(1, 1);
        bad_len[8..12].copy_from_slice(&12u32.to_be_bytes());
        assert!(parse_image_dimensions(&bad_len).is_none());
    }

    #[test]
    fn path_validation_rechecks_dimensions_and_format() {
        let dir = std::env::temp_dir().join(format!(
            "audioflow_device_image_validate_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let ok = dir.join("ok.png");
        fs::write(&ok, fake_png_header(1, 1)).unwrap();
        assert!(valid_image_with_limit(&ok, MAX_THEME_IMAGE_BYTES));

        let too_big = dir.join("big.png");
        fs::write(&too_big, fake_png_header(9000, 9000)).unwrap();
        assert!(!valid_image_with_limit(&too_big, MAX_THEME_IMAGE_BYTES));

        let not_image = dir.join("not.png");
        fs::write(&not_image, b"plain text").unwrap();
        assert!(!valid_image_with_limit(&not_image, MAX_THEME_IMAGE_BYTES));

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn deleting_history_removes_only_matching_device_custom_images() {
        let dir = std::env::temp_dir().join(format!(
            "audioflow_device_image_cleanup_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let target = b"\x89PNG\r\n\x1a\nsame";
        let other = b"\x89PNG\r\n\x1a\ndifferent";
        fs::write(dir.join("device-a.png"), target).unwrap();
        fs::write(dir.join("device-b.png"), target).unwrap();
        fs::write(dir.join("device-c.png"), other).unwrap();

        remove_custom_images_matching(&dir, target);

        assert!(!dir.join("device-a.png").exists());
        assert!(!dir.join("device-b.png").exists());
        assert!(dir.join("device-c.png").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
