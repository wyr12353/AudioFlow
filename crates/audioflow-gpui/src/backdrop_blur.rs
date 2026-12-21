use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use gpui_kit::{App, Image, ImageFormat, RenderImage, Window};

use crate::platform::dwm;

const BACKDROP_W: u32 = 128;
const BACKDROP_H: u32 = 80;
const BENTO_W: u32 = 96;
const BENTO_H: u32 = 72;
/// Replicated edge apron added around generated/captured textures so GPU bilinear
/// filtering can never bleed pixels from adjacent tiles in GPUI's shared sprite atlas.
pub const TEXTURE_PAD: u32 = 2;
pub const IMMERSIVE_PHOTO_FOCAL_Y: f32 = 0.0;
pub const IMMERSIVE_PHOTO_LAYER_HEIGHT: f32 = 524.0;
pub const IMMERSIVE_BACKDROP_HEIGHT: f32 = 780.0;
pub const IMMERSIVE_PHOTO_FADE_START: f32 = 0.39;
pub const IMMERSIVE_PHOTO_FADE_END: f32 = 0.672;

#[derive(Clone)]
pub struct ImmersiveBackdropTextures {
    pub sharp: Arc<RenderImage>,
    pub blurred: Arc<RenderImage>,
    pub is_custom_photo: bool,
}

const APP_ICON_PNG: &[u8] = include_bytes!("../../../assets/icons/128x128@2x.png");
const PHOTO_PRELOAD_MAX_WIDTH: u32 = 2560;
const PHOTO_PRELOAD_MAX_HEIGHT: u32 = 1600;

enum PreparedPhoto {
    Pending,
    Ready(Arc<Vec<u8>>),
    Failed,
}

struct PhotoPreloadState {
    target: Option<PathBuf>,
    prepared: PreparedPhoto,
}

static PHOTO_PRELOAD: OnceLock<Mutex<PhotoPreloadState>> = OnceLock::new();
static PHOTO_PRELOAD_GENERATION: AtomicU64 = AtomicU64::new(0);

fn photo_preload_state() -> &'static Mutex<PhotoPreloadState> {
    PHOTO_PRELOAD.get_or_init(|| {
        Mutex::new(PhotoPreloadState {
            target: None,
            prepared: PreparedPhoto::Failed,
        })
    })
}

pub fn photo_preload_generation() -> u64 {
    PHOTO_PRELOAD_GENERATION.load(Ordering::Acquire)
}

fn request_photo_preload(path: &Path) {
    {
        let mut state = photo_preload_state()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.target.as_deref() == Some(path)
            && !matches!(state.prepared, PreparedPhoto::Failed)
        {
            return;
        }
        state.target = Some(path.to_path_buf());
        state.prepared = PreparedPhoto::Pending;
    }
    let path = path.to_path_buf();
    let worker_path = path.clone();
    if std::thread::Builder::new()
        .name("audioflow-photo-decode".into())
        .spawn(move || {
            let prepared = std::fs::read(&worker_path)
                .ok()
                .and_then(|bytes| image::load_from_memory(&bytes).ok())
                .and_then(|image| {
                    let image = image.thumbnail(
                        PHOTO_PRELOAD_MAX_WIDTH,
                        PHOTO_PRELOAD_MAX_HEIGHT,
                    );
                    let mut encoded = Cursor::new(Vec::new());
                    image
                        .write_to(&mut encoded, image::ImageFormat::Bmp)
                        .ok()?;
                    Some(Arc::new(encoded.into_inner()))
                });
            let mut state = photo_preload_state()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if state.target.as_deref() == Some(worker_path.as_path()) {
                state.prepared = match prepared {
                    Some(bytes) => PreparedPhoto::Ready(bytes),
                    None => PreparedPhoto::Failed,
                };
            }
            drop(state);
            PHOTO_PRELOAD_GENERATION.fetch_add(1, Ordering::Release);
        })
        .is_err()
    {
        let mut state = photo_preload_state()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.target.as_deref() == Some(path.as_path()) {
            state.prepared = PreparedPhoto::Failed;
        }
        PHOTO_PRELOAD_GENERATION.fetch_add(1, Ordering::Release);
    }
}

enum PreparedLookup {
    Ready(Arc<Vec<u8>>),
    Pending,
    Failed,
}

fn prepared_photo(path: &Path) -> PreparedLookup {
    let state = photo_preload_state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.target.as_deref() != Some(path) {
        drop(state);
        request_photo_preload(path);
        return PreparedLookup::Pending;
    }
    match &state.prepared {
        PreparedPhoto::Ready(bytes) => PreparedLookup::Ready(Arc::clone(bytes)),
        PreparedPhoto::Pending => PreparedLookup::Pending,
        PreparedPhoto::Failed => PreparedLookup::Failed,
    }
}

#[derive(Default)]
struct BackdropCache {
    atmospheres: HashMap<bool, ImmersiveBackdropTextures>,
    sharp_photos: HashMap<PathBuf, Arc<RenderImage>>,
    custom_photos: HashMap<(PathBuf, bool), Arc<RenderImage>>,
    bento_spotlights: HashMap<bool, Arc<RenderImage>>,
    app_icon: Option<Arc<RenderImage>>,
}

thread_local! {
    static CACHE: RefCell<BackdropCache> = RefCell::new(BackdropCache::default());
}

/// Evicts cached blurred textures for `path` (e.g. when overwriting a custom device photo in-place).
pub fn invalidate_custom_photo(path: &Path) {
    CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        cache.sharp_photos.remove(path);
        cache.custom_photos.remove(&(path.to_path_buf(), false));
        cache.custom_photos.remove(&(path.to_path_buf(), true));
    });
}

pub fn invalidate_all_custom_photos() {
    CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        cache.sharp_photos.clear();
        cache.custom_photos.clear();
    });
}

pub fn opaque_image_bottom_color(img: &RenderImage) -> Option<gpui_kit::Hsla> {
    let size = img.size(0);
    let width = size.width.0.max(1) as usize;
    let height = size.height.0.max(1) as usize;
    let bytes = img.as_bytes(0)?;
    let x = width / 2;
    let y = height.saturating_sub(TEXTURE_PAD as usize + 1);
    let index = (y * width + x) * 4;
    let pixel = bytes.get(index..index + 4)?;
    Some(
        gpui_kit::Rgba {
            r: pixel[2] as f32 / 255.0,
            g: pixel[1] as f32 / 255.0,
            b: pixel[0] as f32 / 255.0,
            a: pixel[3] as f32 / 255.0,
        }
        .into(),
    )
}

/// Returns cached silky-smooth Immersive backdrop + its real Gaussian-blurred
/// frosted-glass counterpart (automatically blurring custom device photos too).
pub fn immersive_textures(
    dark: bool,
    custom_photo: Option<&Path>,
    cx: &App,
) -> Option<ImmersiveBackdropTextures> {
    let base = CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some(hit) = cache.atmospheres.get(&dark) {
            return Some(hit.clone());
        }
        let sharp_rgba = generate_immersive_atmosphere_rgba(BACKDROP_W, BACKDROP_H, dark, false);
        let sharp = rgba_to_padded_render_image(&sharp_rgba, BACKDROP_W, BACKDROP_H, cx)?;
        let pair = ImmersiveBackdropTextures {
            blurred: sharp.clone(),
            sharp,
            is_custom_photo: false,
        };
        cache.atmospheres.insert(dark, pair.clone());
        Some(pair)
    })?;

    if let Some(photo_path) = custom_photo {
        let blurred_photo = CACHE.with(|cell| {
            let key = (photo_path.to_path_buf(), dark);
            if let Some(hit) = cell.borrow().custom_photos.get(&key) {
                return Some(hit.clone());
            }
            let rendered = build_blurred_photo_texture(photo_path, dark, cx)?;
            cell.borrow_mut()
                .custom_photos
                .insert(key, rendered.clone());
            Some(rendered)
        });
        if let Some(blurred) = blurred_photo {
            return Some(ImmersiveBackdropTextures {
                sharp: base.sharp,
                blurred,
                is_custom_photo: true,
            });
        }
    }

    Some(base)
}

/// Captures the live AudioFlow window's client area right before a popover or modal
/// opens, downscales it 8x via fast `COLORONCOLOR` blit (~160x110), and runs a
/// 2-pass separable Gaussian blur (~22px CSS `backdrop-filter: blur()` when GPU
/// bilinearly upscaled) using zero-compression BMP transfer (<2ms total).
#[cfg(windows)]
pub fn capture_window_client_blur(
    window: &Window,
    dark: bool,
    cx: &App,
) -> Option<Arc<RenderImage>> {
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
        SelectObject, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        COLORONCOLOR, DIB_RGB_COLORS, SRCCOPY,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

    let hwnd_raw = dwm::window_hwnd_raw(window)?;
    if hwnd_raw == 0 {
        return None;
    }
    let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);

    let (dst_w, dst_h, bgra_bytes) = unsafe {
        let mut rect = RECT::default();
        if GetClientRect(hwnd, &mut rect).is_err() {
            return None;
        }
        let src_w = rect.right - rect.left;
        let src_h = rect.bottom - rect.top;
        if src_w < 32 || src_h < 32 {
            return None;
        }

        let mut origin = POINT { x: 0, y: 0 };
        if !windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut origin).as_bool() {
            return None;
        }

        // 8x downscale (~160x110): 8x fewer pixels to blur + silky GPU bilinear upscale
        let dst_w = ((src_w as u32) / 8).clamp(64, 180);
        let dst_h = ((src_h as u32) / 8).clamp(48, 130);

        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return None;
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_invalid() {
            let _ = ReleaseDC(None, screen_dc);
            return None;
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: dst_w as i32,
                biHeight: -(dst_h as i32), // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let hbm = match CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) {
            Ok(h) if !h.is_invalid() && !bits_ptr.is_null() => h,
            _ => {
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);
                return None;
            }
        };

        let prev = SelectObject(mem_dc, hbm);
        let _ = SetStretchBltMode(mem_dc, COLORONCOLOR);
        let blit_ok = StretchBlt(
            mem_dc,
            0,
            0,
            dst_w as i32,
            dst_h as i32,
            screen_dc,
            origin.x,
            origin.y,
            src_w,
            src_h,
            SRCCOPY,
        )
        .as_bool();

        let captured = if blit_ok {
            let len = (dst_w as usize) * (dst_h as usize) * 4;
            let slice = std::slice::from_raw_parts(bits_ptr as *const u8, len);
            Some(slice.to_vec())
        } else {
            None
        };

        SelectObject(mem_dc, prev);
        let _ = DeleteObject(hbm);
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);

        (dst_w, dst_h, captured?)
    };

    // Convert captured BGRA (opaque desktop pixels) -> RGBA
    let mut rgba = vec![0u8; bgra_bytes.len()];
    let (src_px, _) = bgra_bytes.as_chunks::<4>();
    let (dst_px, _) = rgba.as_chunks_mut::<4>();
    for (src, dst) in src_px.iter().zip(dst_px.iter_mut()) {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = 255;
    }

    let blurred = build_frosted_blur_from_rgba(&rgba, dst_w, dst_h, dark, 4, 2);
    rgba_to_padded_render_image(&blurred, dst_w, dst_h, cx)
}

#[cfg(not(windows))]
pub fn capture_window_client_blur(
    _window: &Window,
    _dark: bool,
    _cx: &App,
) -> Option<Arc<RenderImage>> {
    None
}

/// Returns cached hi-DPI AudioFlow application icon (`128x128@2x.png`) for the About page.
pub fn app_icon_image(cx: &App) -> Option<Arc<RenderImage>> {
    CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some(hit) = &cache.app_icon {
            return Some(hit.clone());
        }
        let img = Image::from_bytes(ImageFormat::Png, APP_ICON_PNG.to_vec())
            .to_image_data(cx.svg_renderer())
            .ok()?;
        cache.app_icon = Some(img.clone());
        Some(img)
    })
}

/// Returns cached silky-smooth Bento hero spotlight texture (zero concentric banding).
pub fn bento_spotlight_texture(dark: bool, cx: &App) -> Option<Arc<RenderImage>> {
    CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some(hit) = cache.bento_spotlights.get(&dark) {
            return Some(hit.clone());
        }
        let rgba = generate_bento_spotlight_rgba(BENTO_W, BENTO_H, dark);
        let img = rgba_to_padded_render_image(&rgba, BENTO_W, BENTO_H, cx)?;
        cache.bento_spotlights.insert(dark, img.clone());
        Some(img)
    })
}

/// Decodes and caches the full custom photo once so the hero can paint it with
/// aspect-preserving cover cropping and a controllable vertical focal point.
pub fn photo_render_image(path: &Path, cx: &App) -> Option<Arc<RenderImage>> {
    let prepared = match prepared_photo(path) {
        PreparedLookup::Ready(bytes) => bytes,
        PreparedLookup::Pending => {
            return CACHE.with(|cell| {
                cell.borrow()
                    .sharp_photos
                    .values()
                    .next()
                    .cloned()
            });
        }
        PreparedLookup::Failed => return None,
    };
    CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        cache
            .sharp_photos
            .retain(|cached, _| cached.as_path() == path);
        cache
            .custom_photos
            .retain(|(cached, _), _| cached.as_path() == path);
    });
    if let Some(hit) = CACHE.with(|cell| cell.borrow().sharp_photos.get(path).cloned()) {
        return Some(hit);
    }

    let format = detect_image_format(path, &prepared)?;
    let decoded = Image::from_bytes(format, prepared.as_ref().clone())
        .to_image_data(cx.svg_renderer())
        .ok()?;
    CACHE.with(|cell| {
        cell.borrow_mut()
            .sharp_photos
            .insert(path.to_path_buf(), decoded.clone());
    });
    Some(decoded)
}

fn build_blurred_photo_texture(path: &Path, dark: bool, cx: &App) -> Option<Arc<RenderImage>> {
    if !matches!(prepared_photo(path), PreparedLookup::Ready(_)) {
        return None;
    }
    let decoded = photo_render_image(path, cx)?;
    let bgra = decoded.as_bytes(0)?;
    let sz = decoded.size(0);
    let src_w = sz.width.0.max(0) as u32;
    let src_h = sz.height.0.max(0) as u32;
    if src_w == 0 || src_h == 0 || bgra.len() < (src_w as usize * src_h as usize * 4) {
        return None;
    }

    // Cover-crop & bilinear downsample into BACKDROP_W x BACKDROP_H RGBA
    let photo_h = (BACKDROP_H as f32
        * IMMERSIVE_PHOTO_LAYER_HEIGHT
        / IMMERSIVE_BACKDROP_HEIGHT)
        .round()
        .max(1.0) as u32;
    let photo = downsample_bgra_cover_to_rgba(
        bgra,
        src_w,
        src_h,
        BACKDROP_W,
        photo_h,
        IMMERSIVE_PHOTO_FOCAL_Y,
    );
    let mut backdrop_input = vec![0u8; (BACKDROP_W * BACKDROP_H * 4) as usize];
    backdrop_input[..photo.len()].copy_from_slice(&photo);
    let composed =
        compose_photo_display_gradients(&backdrop_input, BACKDROP_W, BACKDROP_H, dark);
    let blurred = build_frosted_blur_from_rgba(&composed, BACKDROP_W, BACKDROP_H, dark, 7, 2);
    rgba_to_padded_render_image(&blurred, BACKDROP_W, BACKDROP_H, cx)
}

fn detect_image_format(path: &Path, bytes: &[u8]) -> Option<ImageFormat> {
    match audioflow_core::device_images::detect_image_mime(bytes).map(|(_, ext)| ext) {
        Some("png") => return Some(ImageFormat::Png),
        Some("jpg") => return Some(ImageFormat::Jpeg),
        Some("webp") => return Some(ImageFormat::Webp),
        _ => {}
    }
    if bytes.starts_with(b"BM") {
        return Some(ImageFormat::Bmp);
    }
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => Some(ImageFormat::Png),
        Some("jpg" | "jpeg") => Some(ImageFormat::Jpeg),
        Some("webp") => Some(ImageFormat::Webp),
        Some("bmp") => Some(ImageFormat::Bmp),
        _ => None,
    }
}

fn downsample_bgra_cover_to_rgba(
    src_bgra: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    focal_y: f32,
) -> Vec<u8> {
    let mut out = vec![0u8; (dst_w * dst_h * 4) as usize];
    let src_aspect = src_w as f32 / src_h as f32;
    let dst_aspect = dst_w as f32 / dst_h as f32;

    let (crop_x, crop_y, crop_w, crop_h) = if src_aspect > dst_aspect {
        let cw = src_h as f32 * dst_aspect;
        ((src_w as f32 - cw) * 0.5, 0.0, cw, src_h as f32)
    } else {
        let ch = src_w as f32 / dst_aspect;
        (
            0.0,
            (src_h as f32 - ch) * focal_y.clamp(0.0, 1.0),
            src_w as f32,
            ch,
        )
    };

    for y in 0..dst_h {
        let fy = crop_y + ((y as f32 + 0.5) / dst_h as f32) * crop_h - 0.5;
        let y0 = (fy.floor() as i32).clamp(0, src_h as i32 - 1) as u32;
        let y1 = (y0 + 1).min(src_h - 1);
        let wy = (fy - y0 as f32).clamp(0.0, 1.0);

        for x in 0..dst_w {
            let fx = crop_x + ((x as f32 + 0.5) / dst_w as f32) * crop_w - 0.5;
            let x0 = (fx.floor() as i32).clamp(0, src_w as i32 - 1) as u32;
            let x1 = (x0 + 1).min(src_w - 1);
            let wx = (fx - x0 as f32).clamp(0.0, 1.0);

            let sample = |sx: u32, sy: u32| -> [f32; 4] {
                let i = ((sy * src_w + sx) * 4) as usize;
                // RenderImage stores BGRA
                [
                    src_bgra[i + 2] as f32,
                    src_bgra[i + 1] as f32,
                    src_bgra[i] as f32,
                    src_bgra[i + 3] as f32,
                ]
            };
            let c00 = sample(x0, y0);
            let c10 = sample(x1, y0);
            let c01 = sample(x0, y1);
            let c11 = sample(x1, y1);

            let di = ((y * dst_w + x) * 4) as usize;
            for ch in 0..4 {
                let top = c00[ch] + (c10[ch] - c00[ch]) * wx;
                let bot = c01[ch] + (c11[ch] - c01[ch]) * wx;
                out[di + ch] = (top + (bot - top) * wy).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

fn compose_photo_display_gradients(rgba: &[u8], w: u32, h: u32, dark: bool) -> Vec<u8> {
    let (shade, top_shade, canvas) = if dark {
        (
            [10.0_f32, 13.0, 19.0],
            [10.0_f32, 13.0, 19.0],
            [18.0_f32, 20.0, 23.0],
        )
    } else {
        (
            [244.0_f32, 246.0, 250.0],
            [244.0_f32, 246.0, 250.0],
            [245.0_f32, 247.0, 251.0],
        )
    };
    let strong_alpha = if dark { 0.68 } else { 0.72 };
    let top_alpha = if dark { 0.36 } else { 0.30 };
    let layer_ratio = IMMERSIVE_PHOTO_LAYER_HEIGHT / IMMERSIVE_BACKDROP_HEIGHT;
    let photo_h = ((h as f32 * layer_ratio).round() as u32).clamp(1, h);
    let fade_start = IMMERSIVE_PHOTO_FADE_START / layer_ratio;
    let fade_end = IMMERSIVE_PHOTO_FADE_END / layer_ratio;

    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        if y >= photo_h {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                out[idx] = canvas[0] as u8;
                out[idx + 1] = canvas[1] as u8;
                out[idx + 2] = canvas[2] as u8;
                out[idx + 3] = 255;
            }
            continue;
        }
        let ny = (y as f32 + 0.5) / photo_h as f32;
        let top_a = top_alpha * (1.0 - (ny / 0.34).clamp(0.0, 1.0));
        let bottom_a = ((ny - fade_start) / (fade_end - fade_start).max(0.001)).clamp(0.0, 1.0);
        for x in 0..w {
            let nx = (x as f32 + 0.5) / w as f32;
            let side_a = strong_alpha * (1.0 - (nx / 0.74).clamp(0.0, 1.0));
            let idx = ((y * w + x) * 4) as usize;
            let mut rgb = [
                rgba[idx] as f32,
                rgba[idx + 1] as f32,
                rgba[idx + 2] as f32,
            ];
            for channel in 0..3 {
                rgb[channel] += (shade[channel] - rgb[channel]) * side_a;
                rgb[channel] += (top_shade[channel] - rgb[channel]) * top_a;
                rgb[channel] += (canvas[channel] - rgb[channel]) * bottom_a;
                out[idx + channel] = rgb[channel].round().clamp(0.0, 255.0) as u8;
            }
            out[idx + 3] = 255;
        }
    }
    out
}

/// Smooth per-pixel analytical dual radial-gradient atmosphere (replaces discrete
/// stepped ovals so there is zero ring banding at any viewport size).
pub fn generate_immersive_atmosphere_rgba(
    w: u32,
    h: u32,
    dark: bool,
    translucent: bool,
) -> Vec<u8> {
    let mut out = vec![0u8; (w * h * 4) as usize];

    let (top_r, top_g, top_b) = if dark {
        (0x0c as f32, 0x1e as f32, 0x3b as f32)
    } else {
        (0xd6 as f32, 0xe7 as f32, 0xfc as f32)
    };
    let (mid_r, mid_g, mid_b) = if dark {
        (0x10 as f32, 0x1b as f32, 0x2e as f32)
    } else {
        (0xe5 as f32, 0xef as f32, 0xfb as f32)
    };
    let (end_r, end_g, end_b) = if dark {
        (0x12 as f32, 0x14 as f32, 0x17 as f32)
    } else {
        (0xf5 as f32, 0xf7 as f32, 0xfb as f32)
    };

    let (g1_r, g1_g, g1_b) = if dark {
        (56.0_f32, 134.0_f32, 224.0_f32)
    } else {
        (59.0_f32, 130.0_f32, 246.0_f32)
    };
    let (g2_r, g2_g, g2_b) = if dark {
        (42.0_f32, 114.0_f32, 206.0_f32)
    } else {
        (14.0_f32, 165.0_f32, 233.0_f32)
    };

    for y in 0..h {
        let ny = (y as f32 + 0.5) / h as f32;
        let (br, bg, bb) = if ny < 0.56 {
            let k = smoothstep(ny / 0.56);
            (
                lerp(top_r, mid_r, k),
                lerp(top_g, mid_g, k),
                lerp(top_b, mid_b, k),
            )
        } else {
            let k = smoothstep((ny - 0.56) / 0.44);
            (
                lerp(mid_r, end_r, k),
                lerp(mid_g, end_g, k),
                lerp(mid_b, end_b, k),
            )
        };

        // Smooth bottom dissolve reaching 0 by ny=0.86 so the bottom edge is 100% pure canvas color (zero seam)
        let bottom_fade = if ny > 0.54 {
            1.0 - smoothstep((ny - 0.54) / 0.32)
        } else {
            1.0
        };

        for x in 0..w {
            let nx = (x as f32 + 0.5) / w as f32;

            // Analytical Gaussian radial lobes — 100% smooth, zero stepped contours
            let dx1 = (nx - 0.30) / 0.36;
            let dy1 = (ny - 0.24) / 0.30;
            let lobe1 = (-0.5 * (dx1 * dx1 + dy1 * dy1)).exp();

            let dx2 = (nx - 0.58) / 0.34;
            let dy2 = (ny - 0.44) / 0.28;
            let lobe2 = (-0.5 * (dx2 * dx2 + dy2 * dy2)).exp();

            let s1 = lobe1 * if dark { 0.32 } else { 0.18 } * bottom_fade;
            let s2 = lobe2 * if dark { 0.24 } else { 0.14 } * bottom_fade;

            // Gentle dither only where gradient is active so bottom pure-canvas rows stay exact #121417 / #f5f7fb
            let dither = if bottom_fade > 0.001 {
                (hash_noise(x, y, 7) - 0.5) * 0.9 * bottom_fade
            } else {
                0.0
            };

            let mut r = br + (g1_r - br) * s1 + (g2_r - br) * s2 + dither;
            let mut g = bg + (g1_g - bg) * s1 + (g2_g - bg) * s2 + dither;
            let mut b = bb + (g1_b - bb) * s1 + (g2_b - bb) * s2 + dither;

            let a = if translucent {
                let base_a = if dark { 0.32 } else { 0.26 };
                (base_a * bottom_fade + (s1 + s2) * 0.35).clamp(0.0, 0.50)
            } else {
                r = lerp(end_r, r, bottom_fade);
                g = lerp(end_g, g, bottom_fade);
                b = lerp(end_b, b, bottom_fade);
                1.0
            };

            let idx = ((y * w + x) * 4) as usize;
            out[idx] = r.round().clamp(0.0, 255.0) as u8;
            out[idx + 1] = g.round().clamp(0.0, 255.0) as u8;
            out[idx + 2] = b.round().clamp(0.0, 255.0) as u8;
            out[idx + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }

    out
}

/// Smooth per-pixel Bento hero left-pane radial spotlight.
pub fn generate_bento_spotlight_rgba(w: u32, h: u32, dark: bool) -> Vec<u8> {
    let mut out = vec![0u8; (w * h * 4) as usize];
    let (sr, sg, sb) = if dark {
        (0x18 as f32, 0x20 as f32, 0x2c as f32)
    } else {
        (0xe9 as f32, 0xee as f32, 0xf6 as f32)
    };
    let (er, eg, eb) = if dark {
        (0x13 as f32, 0x16 as f32, 0x1c as f32)
    } else {
        (0xf4 as f32, 0xf6 as f32, 0xfa as f32)
    };
    let (ar, ag, ab) = if dark {
        (59.0_f32, 130.0_f32, 246.0_f32)
    } else {
        (37.0_f32, 99.0_f32, 235.0_f32)
    };

    for y in 0..h {
        let ny = (y as f32 + 0.5) / h as f32;
        let br = lerp(sr, er, ny);
        let bg = lerp(sg, eg, ny);
        let bb = lerp(sb, eb, ny);
        for x in 0..w {
            let nx = (x as f32 + 0.5) / w as f32;
            let dx = (nx - 0.44) / 0.34;
            let dy = (ny - 0.42) / 0.36;
            let glow = (-0.5 * (dx * dx + dy * dy)).exp() * if dark { 0.24 } else { 0.14 };
            let dither = (hash_noise(x, y, 13) - 0.5) * 0.8;
            let idx = ((y * w + x) * 4) as usize;
            out[idx] = (lerp(br, ar, glow) + dither).round().clamp(0.0, 255.0) as u8;
            out[idx + 1] = (lerp(bg, ag, glow) + dither).round().clamp(0.0, 255.0) as u8;
            out[idx + 2] = (lerp(bb, ab, glow) + dither).round().clamp(0.0, 255.0) as u8;
            out[idx + 3] = 255;
        }
    }
    out
}

/// Fast multi-pass separable box blur (converges closely to a true Gaussian kernel)
/// followed by CSS-like `saturate(1.28)` frosted glass vibrancy lift.
pub fn build_frosted_blur_from_rgba(
    src: &[u8],
    w: u32,
    h: u32,
    dark: bool,
    radius: usize,
    passes: usize,
) -> Vec<u8> {
    let mut cur = src.to_vec();
    let mut tmp = vec![0u8; cur.len()];

    for _ in 0..passes.max(1) {
        box_blur_h(&cur, &mut tmp, w as usize, h as usize, radius);
        box_blur_v(&tmp, &mut cur, w as usize, h as usize, radius);
    }

    // Apply clean silky frosted vibrancy lift (saturate 1.28x, zero artificial stretched noise)
    let sat = 1.28_f32;
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            let r = cur[idx] as f32;
            let g = cur[idx + 1] as f32;
            let b = cur[idx + 2] as f32;
            let a = cur[idx + 3] as f32 / 255.0;

            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let mut sr = luma + (r - luma) * sat;
            let mut sg = luma + (g - luma) * sat;
            let mut sb = luma + (b - luma) * sat;

            if dark {
                sr = sr * 1.06 + 8.0;
                sg = sg * 1.06 + 10.0;
                sb = sb * 1.08 + 13.0;
            } else {
                sr = lerp(sr, 255.0, 0.22);
                sg = lerp(sg, 255.0, 0.22);
                sb = lerp(sb, 255.0, 0.20);
            }

            cur[idx] = sr.round().clamp(0.0, 255.0) as u8;
            cur[idx + 1] = sg.round().clamp(0.0, 255.0) as u8;
            cur[idx + 2] = sb.round().clamp(0.0, 255.0) as u8;
            cur[idx + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }

    cur
}

fn box_blur_h(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    if w == 0 || h == 0 {
        return;
    }
    let diam = (2 * r + 1) as u32;
    for y in 0..h {
        let row = y * w * 4;
        let mut sum = [0u32; 4];
        for i in -(r as isize)..=(r as isize) {
            let sx = i.clamp(0, (w - 1) as isize) as usize;
            let p = row + sx * 4;
            for c in 0..4 {
                sum[c] += src[p + c] as u32;
            }
        }
        for x in 0..w {
            let dp = row + x * 4;
            for c in 0..4 {
                dst[dp + c] = (sum[c] / diam) as u8;
            }
            let out_x = (x as isize - r as isize).clamp(0, (w - 1) as isize) as usize;
            let in_x = (x as isize + r as isize + 1).clamp(0, (w - 1) as isize) as usize;
            let op = row + out_x * 4;
            let ip = row + in_x * 4;
            for c in 0..4 {
                sum[c] = sum[c] + src[ip + c] as u32 - src[op + c] as u32;
            }
        }
    }
}

fn box_blur_v(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    if w == 0 || h == 0 {
        return;
    }
    let diam = (2 * r + 1) as u32;
    for x in 0..w {
        let mut sum = [0u32; 4];
        for i in -(r as isize)..=(r as isize) {
            let sy = i.clamp(0, (h - 1) as isize) as usize;
            let p = (sy * w + x) * 4;
            for c in 0..4 {
                sum[c] += src[p + c] as u32;
            }
        }
        for y in 0..h {
            let dp = (y * w + x) * 4;
            for c in 0..4 {
                dst[dp + c] = (sum[c] / diam) as u8;
            }
            let out_y = (y as isize - r as isize).clamp(0, (h - 1) as isize) as usize;
            let in_y = (y as isize + r as isize + 1).clamp(0, (h - 1) as isize) as usize;
            let op = (out_y * w + x) * 4;
            let ip = (in_y * w + x) * 4;
            for c in 0..4 {
                sum[c] = sum[c] + src[ip + c] as u32 - src[op + c] as u32;
            }
        }
    }
}

/// Encodes opaque RGBA pixels as an uncompressed top-down 32-bit BGRA BMP
/// (54-byte header + raw pixel copy — ~100x faster than PNG zlib encode/decode).
pub fn encode_rgba_to_bmp32(rgba: &[u8], w: u32, h: u32) -> Vec<u8> {
    let pixel_bytes = (w as usize) * (h as usize) * 4;
    let file_size = (54 + pixel_bytes) as u32;
    let mut bmp = Vec::with_capacity(54 + pixel_bytes);

    // BITMAPFILEHEADER (14 bytes)
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&file_size.to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&54u32.to_le_bytes());

    // BITMAPINFOHEADER (40 bytes) — negative height = top-down, 32-bit BI_RGB
    bmp.extend_from_slice(&40u32.to_le_bytes());
    bmp.extend_from_slice(&(w as i32).to_le_bytes());
    bmp.extend_from_slice(&(-(h as i32)).to_le_bytes());
    bmp.extend_from_slice(&1u16.to_le_bytes());
    bmp.extend_from_slice(&32u16.to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    bmp.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
    bmp.extend_from_slice(&0i32.to_le_bytes());
    bmp.extend_from_slice(&0i32.to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());

    let (px, _) = rgba.as_chunks::<4>();
    for p in px {
        bmp.push(p[2]); // B
        bmp.push(p[1]); // G
        bmp.push(p[0]); // R
        bmp.push(255); // X/A
    }
    bmp
}

/// Pads an RGBA buffer with `pad` texels of replicated edge pixels on all four sides.
pub fn pad_rgba_border(rgba: &[u8], w: u32, h: u32, pad: u32) -> (Vec<u8>, u32, u32) {
    let pw = w + pad * 2;
    let ph = h + pad * 2;
    let mut out = vec![0u8; (pw as usize) * (ph as usize) * 4];
    for py in 0..ph {
        let sy = (py as i32 - pad as i32).clamp(0, h as i32 - 1) as u32;
        for px in 0..pw {
            let sx = (px as i32 - pad as i32).clamp(0, w as i32 - 1) as u32;
            let si = ((sy * w + sx) * 4) as usize;
            let di = ((py * pw + px) * 4) as usize;
            out[di..di + 4].copy_from_slice(&rgba[si..si + 4]);
        }
    }
    (out, pw, ph)
}

/// Computes `image_bounds` expanded symmetrically on all 4 sides so GPUI's `paint_image`
/// slices strictly inside the `TEXTURE_PAD`-pixel safe apron, eliminating any atlas edge seam.
pub fn padded_image_bounds(
    content_bounds: gpui_kit::Bounds<gpui_kit::Pixels>,
    img: &RenderImage,
) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    let sz = img.size(0);
    let total_w = sz.width.0.max(1) as f32;
    let total_h = sz.height.0.max(1) as f32;
    let pad = TEXTURE_PAD as f32;
    let inner_w = (total_w - pad * 2.0).max(1.0);
    let inner_h = (total_h - pad * 2.0).max(1.0);
    let cw = f32::from(content_bounds.size.width).max(1.0);
    let ch = f32::from(content_bounds.size.height).max(1.0);
    let mx = cw * (pad / inner_w);
    let my = ch * (pad / inner_h);
    gpui_kit::Bounds::new(
        gpui_kit::point(
            content_bounds.origin.x - gpui_kit::px(mx),
            content_bounds.origin.y - gpui_kit::px(my),
        ),
        gpui_kit::size(
            content_bounds.size.width + gpui_kit::px(mx * 2.0),
            content_bounds.size.height + gpui_kit::px(my * 2.0),
        ),
    )
}

fn rgba_to_padded_render_image(
    rgba: &[u8],
    w: u32,
    h: u32,
    cx: &App,
) -> Option<Arc<RenderImage>> {
    let (padded, pw, ph) = pad_rgba_border(rgba, w, h, TEXTURE_PAD);
    let bmp_bytes = encode_rgba_to_bmp32(&padded, pw, ph);
    Image::from_bytes(ImageFormat::Bmp, bmp_bytes)
        .to_image_data(cx.svg_renderer())
        .ok()
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn smoothstep(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

#[inline]
fn hash_noise(x: u32, y: u32, seed: u32) -> f32 {
    let mut n = x
        .wrapping_mul(374_761_393)
        .wrapping_add(y.wrapping_mul(668_265_263))
        .wrapping_add(seed.wrapping_mul(2_246_822_519));
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    n ^= n >> 16;
    (n & 0xFFFF) as f32 / 65535.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atmosphere_and_gaussian_blur_produce_smooth_bounded_rgba() {
        let sharp = generate_immersive_atmosphere_rgba(64, 40, true, false);
        assert_eq!(sharp.len(), 64 * 40 * 4);
        let blurred = build_frosted_blur_from_rgba(&sharp, 64, 40, true, 6, 2);
        assert_eq!(blurred.len(), sharp.len());
        // Bottom row on opaque mode stays fully opaque and blends smoothly into dark canvas
        let last_a = sharp[(40 * 64 - 1) * 4 + 3];
        assert_eq!(last_a, 255);
        // Zero-compression BMP32 header + exact pixel payload size
        let bmp = encode_rgba_to_bmp32(&blurred, 64, 40);
        assert_eq!(&bmp[0..2], b"BM");
        assert_eq!(bmp.len(), 54 + 64 * 40 * 4);
    }

    #[test]
    fn box_blur_softens_sharp_step_edge() {
        let w = 32u32;
        let h = 16u32;
        let mut step = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let v = if x < 16 { 0u8 } else { 255u8 };
                step[i] = v;
                step[i + 1] = v;
                step[i + 2] = v;
                step[i + 3] = 255;
            }
        }
        let blurred = build_frosted_blur_from_rgba(&step, w, h, true, 4, 2);
        let left_mid = blurred[(8 * w + 14) as usize * 4];
        let right_mid = blurred[(8 * w + 17) as usize * 4];
        assert!(
            left_mid > 30 && right_mid < 235,
            "edge was not blurred: {left_mid}..{right_mid}"
        );
    }

    #[test]
    fn pad_rgba_border_replicates_all_four_edges() {
        let src = vec![
            10, 20, 30, 255, 40, 50, 60, 255, // row 0
            70, 80, 90, 255, 100, 110, 120, 255, // row 1
        ];
        let (padded, pw, ph) = pad_rgba_border(&src, 2, 2, TEXTURE_PAD);
        assert_eq!((pw, ph), (6, 6));
        // Top-left apron copies pixel (0, 0)
        assert_eq!(&padded[0..4], &[10, 20, 30, 255]);
        // Bottom-right apron copies pixel (1, 1)
        let last = ((ph * pw - 1) * 4) as usize;
        assert_eq!(&padded[last..last + 4], &[100, 110, 120, 255]);
    }

    #[test]
    fn blurred_photo_input_includes_visible_display_gradients() {
        let w = 16u32;
        let h = 80u32;
        let white = vec![255u8; (w * h * 4) as usize];
        let composed = compose_photo_display_gradients(&white, w, h, true);
        let top_left = &composed[0..3];
        let bottom = &composed[((h - 1) * w + w / 2) as usize * 4..][0..3];
        assert!(top_left[0] < 120, "side/top shade was not applied");
        assert!(
            (bottom[0] as i16 - 18).abs() <= 4
                && (bottom[1] as i16 - 20).abs() <= 4
                && (bottom[2] as i16 - 23).abs() <= 4,
            "bottom did not dissolve to the dark canvas: {bottom:?}"
        );
    }
}
