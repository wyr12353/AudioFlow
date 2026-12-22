//! Offscreen premultiplied-BGRA frosted capsule HUD renderer powered by `tiny-skia` + `cosmic-text`.
//!
//! The capsule has a fixed logical size and transparent outer margin for a blurred desktop
//! backdrop. Output is ready for Win32 `UpdateLayeredWindow`, with cached font loading and exact
//! CJK/Latin measurement.

use std::sync::{Mutex, OnceLock};

use cosmic_text::{
    Attrs, Buffer, Color as TextColor, Family, FontSystem, Metrics, Shaping, SwashCache, Weight,
};
use tiny_skia::{
    Color, FillRule, Paint, Path, PathBuilder, Pixmap, PremultipliedColorU8, Stroke, Transform,
};

use crate::events::HudNoticeKind;

pub const HUD_CAPSULE_WIDTH_DP: f32 = 352.0;
pub const HUD_CAPSULE_HEIGHT_DP: f32 = 56.0;
const HUD_BACKDROP_PAD_DP: f32 = 18.0;

pub fn hud_bitmap_dimensions(dpi_scale: f32) -> (u32, u32, u32) {
    let scale = dpi_scale.clamp(1.0, 2.5);
    let pad = (HUD_BACKDROP_PAD_DP * scale).ceil();
    let width = (HUD_CAPSULE_WIDTH_DP * scale + pad * 2.0).ceil() as u32;
    let height = (HUD_CAPSULE_HEIGHT_DP * scale + pad * 2.0).ceil() as u32;
    (width, height, pad as u32)
}

#[derive(Debug, Clone)]
pub struct HudRenderOptions {
    pub title: String,
    pub subtitle: String,
    pub badge: Option<String>,
    pub kind: HudNoticeKind,
    pub dark: bool,
    pub dpi_scale: f32,
    pub accent_color: String,
}

/// A straight-alpha BGRA snapshot of the desktop behind the HUD.
#[derive(Debug, Clone)]
pub struct HudBackdrop {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct HudBitmap {
    pub width: u32,
    pub height: u32,
    /// Horizontal transparent backdrop-sampling margin around the capsule (in physical px).
    pub pad_x: u32,
    /// Top transparent backdrop-sampling margin above the capsule (in physical px).
    pub pad_top: u32,
    /// Bottom transparent backdrop-sampling margin below the capsule (in physical px).
    pub pad_bottom: u32,
    /// Premultiplied BGRA bytes (4 bytes per pixel, top-down) suitable for Win32 DIB / `UpdateLayeredWindow`.
    pub bgra: Vec<u8>,
}

struct HudTextEngine {
    font_system: FontSystem,
    swash_cache: SwashCache,
}

fn text_engine() -> &'static Mutex<HudTextEngine> {
    static ENGINE: OnceLock<Mutex<HudTextEngine>> = OnceLock::new();
    ENGINE.get_or_init(|| {
        Mutex::new(HudTextEngine {
            font_system: FontSystem::new(),
            swash_cache: SwashCache::new(),
        })
    })
}

#[derive(Debug, Clone, Copy)]
struct FlatPalette {
    accent_rgb: (u8, u8, u8),
    badge_text: TextColor,
}

fn accent_rgb_from_name(name: &str, dark: bool) -> (u8, u8, u8) {
    match (name, dark) {
        ("emerald", true) => (16, 185, 129),
        ("emerald", false) => (5, 150, 105),
        ("amber", true) => (245, 158, 11),
        ("amber", false) => (217, 119, 6),
        ("rose", true) => (244, 63, 94),
        ("rose", false) => (225, 29, 72),
        ("violet", true) => (139, 92, 246),
        ("violet", false) => (124, 58, 237),
        ("slate", true) => (148, 163, 184),
        ("slate", false) => (71, 85, 105),
        (_, true) => (59, 130, 246),
        (_, false) => (37, 99, 235),
    }
}

fn parse_volume_percent(subtitle: &str) -> Option<f32> {
    let trimmed = subtitle.trim();
    let num_str = trimmed.strip_suffix('%')?;
    let val: f32 = num_str.trim().parse().ok()?;
    if (0.0..=100.0).contains(&val) {
        Some(val / 100.0)
    } else {
        None
    }
}

fn resolve_flat_palette(kind: HudNoticeKind, accent_name: &str, dark: bool) -> FlatPalette {
    let base_rgb = match kind {
        HudNoticeKind::Muted => {
            if dark {
                (244, 63, 94)
            } else {
                (225, 29, 72)
            }
        }
        HudNoticeKind::PeqOn => {
            if dark {
                (16, 185, 129)
            } else {
                (5, 150, 105)
            }
        }
        HudNoticeKind::PeqOff => {
            if dark {
                (148, 163, 184)
            } else {
                (100, 116, 139)
            }
        }
        HudNoticeKind::Gain => {
            if dark {
                (245, 158, 11)
            } else {
                (217, 119, 6)
            }
        }
        HudNoticeKind::Volume
        | HudNoticeKind::Output
        | HudNoticeKind::Auto
        | HudNoticeKind::Info => accent_rgb_from_name(accent_name, dark),
    };

    let (r, g, b) = base_rgb;
    let text_rgb = if dark {
        (
            r.saturating_add(((255 - r) as f32 * 0.45) as u8),
            g.saturating_add(((255 - g) as f32 * 0.45) as u8),
            b.saturating_add(((255 - b) as f32 * 0.45) as u8),
        )
    } else {
        (
            (r as f32 * 0.84) as u8,
            (g as f32 * 0.84) as u8,
            (b as f32 * 0.84) as u8,
        )
    };

    FlatPalette {
        accent_rgb: base_rgb,
        badge_text: TextColor::rgba(text_rgb.0, text_rgb.1, text_rgb.2, 255),
    }
}

fn round_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = r.max(0.0).min(w * 0.5).min(h * 0.5);
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

fn fill_path(pixmap: &mut Pixmap, path: &Path, color: Color) {
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    pixmap.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
}

fn stroke_path(pixmap: &mut Pixmap, path: &Path, color: Color, width: f32) {
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    let stroke = Stroke {
        width,
        ..Stroke::default()
    };
    pixmap.stroke_path(path, &paint, &stroke, Transform::identity(), None);
}

fn downsample_backdrop(backdrop: &HudBackdrop, out_w: u32, out_h: u32) -> Vec<[u8; 3]> {
    let mut out = vec![[0u8; 3]; (out_w * out_h) as usize];
    if backdrop.width == 0 || backdrop.height == 0 || out_w == 0 || out_h == 0 {
        return out;
    }

    for oy in 0..out_h {
        let sy0 = (oy * backdrop.height / out_h) as usize;
        let sy1 = (((oy + 1) * backdrop.height).div_ceil(out_h))
            .max((sy0 + 1) as u32)
            .min(backdrop.height) as usize;
        for ox in 0..out_w {
            let sx0 = (ox * backdrop.width / out_w) as usize;
            let sx1 = (((ox + 1) * backdrop.width).div_ceil(out_w))
                .max((sx0 + 1) as u32)
                .min(backdrop.width) as usize;
            let mut sum = [0u32; 3];
            for sy in sy0..sy1 {
                let row = sy * backdrop.width as usize;
                for sx in sx0..sx1 {
                    let idx = (row + sx) * 4;
                    sum[0] += backdrop.bgra[idx + 2] as u32;
                    sum[1] += backdrop.bgra[idx + 1] as u32;
                    sum[2] += backdrop.bgra[idx] as u32;
                }
            }
            let count = ((sx1 - sx0) * (sy1 - sy0)) as u32;
            out[(oy * out_w + ox) as usize] = [
                (sum[0] / count) as u8,
                (sum[1] / count) as u8,
                (sum[2] / count) as u8,
            ];
        }
    }
    out
}

fn box_blur_rgb(src: &[[u8; 3]], width: usize, height: usize, radius: usize) -> Vec<[u8; 3]> {
    if radius == 0 || width == 0 || height == 0 {
        return src.to_vec();
    }

    let mut horizontal = vec![[0u8; 3]; src.len()];
    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            let mut sum = [0u32; 3];
            let start = x.saturating_sub(radius);
            let end = (x + radius + 1).min(width);
            for sx in start..end {
                let px = src[row + sx];
                sum[0] += px[0] as u32;
                sum[1] += px[1] as u32;
                sum[2] += px[2] as u32;
            }
            let count = (end - start) as u32;
            horizontal[row + x] = [
                (sum[0] / count) as u8,
                (sum[1] / count) as u8,
                (sum[2] / count) as u8,
            ];
        }
    }

    let mut out = vec![[0u8; 3]; src.len()];
    for y in 0..height {
        let start = y.saturating_sub(radius);
        let end = (y + radius + 1).min(height);
        for x in 0..width {
            let mut sum = [0u32; 3];
            for sy in start..end {
                let px = horizontal[sy * width + x];
                sum[0] += px[0] as u32;
                sum[1] += px[1] as u32;
                sum[2] += px[2] as u32;
            }
            let count = (end - start) as u32;
            out[y * width + x] = [
                (sum[0] / count) as u8,
                (sum[1] / count) as u8,
                (sum[2] / count) as u8,
            ];
        }
    }
    out
}

fn sample_bilinear_rgb(
    src: &[[u8; 3]],
    src_width: u32,
    src_height: u32,
    out_width: u32,
    out_height: u32,
    x: u32,
    y: u32,
) -> [u8; 3] {
    if src_width == 0 || src_height == 0 || out_width == 0 || out_height == 0 {
        return [0; 3];
    }
    let fx = ((x as f32 + 0.5) * src_width as f32 / out_width as f32 - 0.5)
        .clamp(0.0, src_width.saturating_sub(1) as f32);
    let fy = ((y as f32 + 0.5) * src_height as f32 / out_height as f32 - 0.5)
        .clamp(0.0, src_height.saturating_sub(1) as f32);
    let x0 = fx.floor() as u32;
    let y0 = fy.floor() as u32;
    let x1 = (x0 + 1).min(src_width - 1);
    let y1 = (y0 + 1).min(src_height - 1);
    let wx = fx - x0 as f32;
    let wy = fy - y0 as f32;

    let p00 = src[(y0 * src_width + x0) as usize];
    let p10 = src[(y0 * src_width + x1) as usize];
    let p01 = src[(y1 * src_width + x0) as usize];
    let p11 = src[(y1 * src_width + x1) as usize];
    let mut out = [0u8; 3];
    for channel in 0..3 {
        let top = p00[channel] as f32 + (p10[channel] as f32 - p00[channel] as f32) * wx;
        let bottom = p01[channel] as f32 + (p11[channel] as f32 - p01[channel] as f32) * wx;
        out[channel] = (top + (bottom - top) * wy).round().clamp(0.0, 255.0) as u8;
    }
    out
}

fn paint_frosted_capsule(
    pixmap: &mut Pixmap,
    mask: &Pixmap,
    backdrop: &HudBackdrop,
    dpi_scale: f32,
    dark: bool,
    tint: (u8, u8, u8),
) {
    let width = pixmap.width();
    let height = pixmap.height();
    let sample_step = (4.0 * dpi_scale).round().clamp(4.0, 10.0) as u32;
    let sample_w = (width / sample_step).max(1);
    let sample_h = (height / sample_step).max(1);
    let mut blurred = downsample_backdrop(backdrop, sample_w, sample_h);
    let radius = ((12.0 * dpi_scale) / sample_step as f32)
        .round()
        .clamp(2.0, 7.0) as usize;
    for _ in 0..3 {
        blurred = box_blur_rgb(&blurred, sample_w as usize, sample_h as usize, radius);
    }

    let tint_alpha = if dark { 0.38 } else { 0.44 };
    let pixels = pixmap.pixels_mut();
    let mask_pixels = mask.pixels();
    for y in 0..height {
        for x in 0..width {
            let idx = (y * width + x) as usize;
            let alpha = mask_pixels[idx].alpha();
            if alpha == 0 {
                continue;
            }
            let sampled = sample_bilinear_rgb(&blurred, sample_w, sample_h, width, height, x, y);
            let mixed = [
                (sampled[0] as f32 * (1.0 - tint_alpha) + tint.0 as f32 * tint_alpha)
                    .round()
                    .clamp(0.0, 255.0) as u8,
                (sampled[1] as f32 * (1.0 - tint_alpha) + tint.1 as f32 * tint_alpha)
                    .round()
                    .clamp(0.0, 255.0) as u8,
                (sampled[2] as f32 * (1.0 - tint_alpha) + tint.2 as f32 * tint_alpha)
                    .round()
                    .clamp(0.0, 255.0) as u8,
            ];
            let scale = alpha as f32 / 255.0;
            let r = (mixed[0] as f32 * scale).round() as u8;
            let g = (mixed[1] as f32 * scale).round() as u8;
            let b = (mixed[2] as f32 * scale).round() as u8;
            if let Some(px) = PremultipliedColorU8::from_rgba(r, g, b, alpha) {
                pixels[idx] = px;
            }
        }
    }
}

fn measure_single_line(
    font_system: &mut FontSystem,
    text: &str,
    font_size: f32,
    weight: Weight,
) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let line_height = (font_size * 1.25).ceil();
    let mut buffer = Buffer::new(font_system, Metrics::new(font_size, line_height));
    buffer.set_size(None, None);
    let attrs = Attrs::new().family(Family::SansSerif).weight(weight);
    buffer.set_text(text, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(font_system, false);
    buffer
        .layout_runs()
        .map(|r| r.line_w)
        .fold(0.0_f32, f32::max)
}

fn truncate_to_width(
    font_system: &mut FontSystem,
    text: &str,
    max_width: f32,
    font_size: f32,
    weight: Weight,
) -> (String, f32) {
    let full_w = measure_single_line(font_system, text, font_size, weight);
    if full_w <= max_width || text.is_empty() {
        return (text.to_string(), full_w);
    }

    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    let mut best = String::from("…");
    let mut best_w = measure_single_line(font_system, &best, font_size, weight);

    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let mut candidate: String = chars[..mid].iter().collect();
        while candidate.ends_with(' ') {
            candidate.pop();
        }
        candidate.push('…');
        let w = measure_single_line(font_system, &candidate, font_size, weight);
        if w <= max_width {
            best = candidate;
            best_w = w;
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    (best, best_w)
}

#[allow(clippy::too_many_arguments)]
fn draw_single_line_text(
    pixmap: &mut Pixmap,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    text: &str,
    x: f32,
    center_y: f32,
    font_size: f32,
    weight: Weight,
    color: TextColor,
) {
    if text.is_empty() {
        return;
    }
    let line_height = (font_size * 1.25).ceil();
    let mut buffer = Buffer::new(font_system, Metrics::new(font_size, line_height));
    buffer.set_size(None, None);
    let attrs = Attrs::new().family(Family::SansSerif).weight(weight);
    buffer.set_text(text, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(font_system, false);

    let mut min_y = i32::MAX;
    let mut max_y = i32::MIN;
    buffer.draw(font_system, swash_cache, color, |_gx, gy, _w, h, col| {
        if col.a() > 16 {
            min_y = min_y.min(gy);
            max_y = max_y.max(gy + (h.max(1) as i32) - 1);
        }
    });

    let y_origin = if min_y <= max_y {
        let ink_mid = (min_y + max_y) as f32 * 0.5;
        (center_y - ink_mid).round() as i32
    } else {
        (center_y - line_height * 0.5).round() as i32
    };
    let x_origin = x.round() as i32;

    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let pixels = pixmap.pixels_mut();

    buffer.draw(font_system, swash_cache, color, |gx, gy, w, h, col| {
        let a = col.a();
        if a == 0 {
            return;
        }
        let sa = a as f32 / 255.0;
        let inv = 1.0 - sa;
        let sr = col.r() as f32 * sa;
        let sg = col.g() as f32 * sa;
        let sb = col.b() as f32 * sa;

        let span_w = w.max(1) as i32;
        let span_h = h.max(1) as i32;
        for dy in 0..span_h {
            let py = gy + y_origin + dy;
            if py < 0 || py >= ph {
                continue;
            }
            let row_off = (py as usize) * (pw as usize);
            for dx in 0..span_w {
                let px = gx + x_origin + dx;
                if px < 0 || px >= pw {
                    continue;
                }
                let idx = row_off + (px as usize);
                let dst = pixels[idx];
                let out_a = (a as f32 + dst.alpha() as f32 * inv)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                let out_r = (sr + dst.red() as f32 * inv)
                    .round()
                    .clamp(0.0, out_a as f32) as u8;
                let out_g = (sg + dst.green() as f32 * inv)
                    .round()
                    .clamp(0.0, out_a as f32) as u8;
                let out_b = (sb + dst.blue() as f32 * inv)
                    .round()
                    .clamp(0.0, out_a as f32) as u8;
                if let Some(pm) = PremultipliedColorU8::from_rgba(out_r, out_g, out_b, out_a) {
                    pixels[idx] = pm;
                }
            }
        }
    });
}

fn render_hud_bitmap_inner(
    opts: &HudRenderOptions,
    backdrop: Option<&HudBackdrop>,
) -> Option<HudBitmap> {
    let scale = opts.dpi_scale.clamp(1.0, 2.5);
    let title_text = opts.title.trim();
    let sub_text = opts.subtitle.trim();
    let badge_text = opts
        .badge
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let kind = opts.kind;
    let vol_ratio = parse_volume_percent(sub_text);
    let has_vol_bar = vol_ratio.is_some();
    let has_subtitle = !sub_text.is_empty();
    let pal = resolve_flat_palette(kind, &opts.accent_color, opts.dark);

    let title_font = 13.0 * scale;
    let sub_font = 10.5 * scale;
    let badge_font = 10.5 * scale;

    let mut engine = text_engine().lock().unwrap_or_else(|e| e.into_inner());
    let engine = &mut *engine;

    let (badge_fit, badge_text_w) = if let Some(b) = badge_text {
        let (fit, width) = truncate_to_width(
            &mut engine.font_system,
            b,
            84.0 * scale,
            badge_font,
            Weight::SEMIBOLD,
        );
        (Some(fit), width)
    } else {
        (None, 0.0)
    };

    let card_w = HUD_CAPSULE_WIDTH_DP * scale;
    let card_h = HUD_CAPSULE_HEIGHT_DP * scale;
    let card_r = card_h * 0.5;
    let (width, height, pad_u32) = hud_bitmap_dimensions(scale);
    let pad = pad_u32 as f32;
    let mut pixmap = Pixmap::new(width, height)?;
    let card_x = pad;
    let card_y = pad;

    let card = round_rect_path(card_x, card_y, card_w, card_h, card_r)?;
    let mut mask = Pixmap::new(width, height)?;
    fill_path(&mut mask, &card, Color::from_rgba8(255, 255, 255, 255));

    let tint = if opts.dark {
        (18, 20, 25)
    } else {
        (248, 249, 251)
    };
    if let Some(backdrop) = backdrop.filter(|b| {
        b.width > 0 && b.height > 0 && b.bgra.len() >= (b.width as usize * b.height as usize * 4)
    }) {
        paint_frosted_capsule(&mut pixmap, &mask, backdrop, scale, opts.dark, tint);
    } else {
        let (r, g, b, a) = if opts.dark {
            (tint.0, tint.1, tint.2, 238)
        } else {
            (tint.0, tint.1, tint.2, 246)
        };
        fill_path(&mut pixmap, &card, Color::from_rgba8(r, g, b, a));
    }

    let border_col = if opts.dark {
        Color::from_rgba8(255, 255, 255, 42)
    } else {
        Color::from_rgba8(15, 23, 42, 24)
    };
    stroke_path(&mut pixmap, &card, border_col, 1.0 * scale);

    let left_pad = 17.0 * scale;
    let dot_d = 6.0 * scale;
    let dot_gap = 10.0 * scale;
    let right_pad = 17.0 * scale;
    let badge_gap = if badge_fit.is_some() {
        12.0 * scale
    } else {
        0.0
    };

    let text_x = card_x + left_pad + dot_d + dot_gap;
    let text_max_w = (card_w - left_pad - dot_d - dot_gap - badge_gap - badge_text_w - right_pad)
        .max(96.0 * scale);
    let title_col = if opts.dark {
        TextColor::rgba(246, 247, 250, 255)
    } else {
        TextColor::rgba(14, 18, 26, 255)
    };
    let sub_col = if opts.dark {
        TextColor::rgba(166, 173, 185, 255)
    } else {
        TextColor::rgba(84, 94, 110, 255)
    };
    let (title_fit, _) = truncate_to_width(
        &mut engine.font_system,
        title_text,
        text_max_w,
        title_font,
        Weight::SEMIBOLD,
    );

    let title_cy = if has_subtitle || has_vol_bar {
        card_y + card_h * 0.34
    } else {
        card_y + card_h * 0.5
    };
    let dot_x = card_x + left_pad;
    let dot_y = title_cy - dot_d * 0.5;
    let (ar, ag, ab) = pal.accent_rgb;
    if let Some(dot) = round_rect_path(dot_x, dot_y, dot_d, dot_d, dot_d * 0.5) {
        fill_path(&mut pixmap, &dot, Color::from_rgba8(ar, ag, ab, 255));
    }

    if has_vol_bar {
        let ratio = vol_ratio.unwrap_or(0.0).clamp(0.0, 1.0);
        let bar_cy = card_y + card_h * 0.69;
        draw_single_line_text(
            &mut pixmap,
            &mut engine.font_system,
            &mut engine.swash_cache,
            &title_fit,
            text_x,
            title_cy,
            title_font,
            Weight::SEMIBOLD,
            title_col,
        );

        let pct_w = measure_single_line(
            &mut engine.font_system,
            sub_text,
            sub_font,
            Weight::SEMIBOLD,
        );
        let pct_gap = 8.0 * scale;
        let track_w = (text_max_w - pct_w - pct_gap).max(56.0 * scale);
        let track_h = 2.5 * scale;
        let track_y = bar_cy - track_h * 0.5;
        let track_bg = if opts.dark {
            Color::from_rgba8(255, 255, 255, 24)
        } else {
            Color::from_rgba8(15, 23, 42, 20)
        };
        if let Some(track) = round_rect_path(text_x, track_y, track_w, track_h, track_h * 0.5) {
            fill_path(&mut pixmap, &track, track_bg);
        }
        let fill_w = (track_w * ratio).max(if ratio > 0.0 { track_h } else { 0.0 });
        if fill_w > 0.5 {
            let fill_col = Color::from_rgba8(
                ar,
                ag,
                ab,
                if kind == HudNoticeKind::Muted {
                    160
                } else {
                    255
                },
            );
            if let Some(fill) = round_rect_path(text_x, track_y, fill_w, track_h, track_h * 0.5) {
                fill_path(&mut pixmap, &fill, fill_col);
            }
        }
        draw_single_line_text(
            &mut pixmap,
            &mut engine.font_system,
            &mut engine.swash_cache,
            sub_text,
            text_x + track_w + pct_gap,
            bar_cy,
            sub_font,
            Weight::SEMIBOLD,
            if kind == HudNoticeKind::Muted {
                pal.badge_text
            } else {
                sub_col
            },
        );
    } else if has_subtitle {
        let sub_cy = card_y + card_h * 0.69;
        let (sub_fit, _) = truncate_to_width(
            &mut engine.font_system,
            sub_text,
            text_max_w,
            sub_font,
            Weight::NORMAL,
        );
        draw_single_line_text(
            &mut pixmap,
            &mut engine.font_system,
            &mut engine.swash_cache,
            &title_fit,
            text_x,
            title_cy,
            title_font,
            Weight::SEMIBOLD,
            title_col,
        );
        draw_single_line_text(
            &mut pixmap,
            &mut engine.font_system,
            &mut engine.swash_cache,
            &sub_fit,
            text_x,
            sub_cy,
            sub_font,
            Weight::NORMAL,
            sub_col,
        );
    } else {
        draw_single_line_text(
            &mut pixmap,
            &mut engine.font_system,
            &mut engine.swash_cache,
            &title_fit,
            text_x,
            title_cy,
            title_font,
            Weight::SEMIBOLD,
            title_col,
        );
    }

    if let Some(ref b_fit) = badge_fit {
        let bx = card_x + card_w - right_pad - badge_text_w;
        draw_single_line_text(
            &mut pixmap,
            &mut engine.font_system,
            &mut engine.swash_cache,
            b_fit,
            bx,
            card_y + card_h * 0.5,
            badge_font,
            Weight::SEMIBOLD,
            pal.badge_text,
        );
    }

    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    for px in pixmap.pixels() {
        bgra.push(px.blue());
        bgra.push(px.green());
        bgra.push(px.red());
        bgra.push(px.alpha());
    }

    Some(HudBitmap {
        width,
        height,
        pad_x: pad_u32,
        pad_top: pad_u32,
        pad_bottom: pad_u32,
        bgra,
    })
}

/// Renders the fixed-size frosted capsule with a solid fallback surface.
pub fn render_hud_bitmap(opts: &HudRenderOptions) -> Option<HudBitmap> {
    render_hud_bitmap_inner(opts, None)
}

/// Renders the fixed-size frosted capsule using the supplied desktop snapshot.
pub fn render_hud_bitmap_with_backdrop(
    opts: &HudRenderOptions,
    backdrop: Option<&HudBackdrop>,
) -> Option<HudBitmap> {
    render_hud_bitmap_inner(opts, backdrop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_non_empty_premultiplied_bgra_hud() {
        let bmp = render_hud_bitmap(&HudRenderOptions {
            title: "EPZ TP35 Pro".into(),
            subtitle: "PEQ Enabled".into(),
            badge: Some("PEQ ON".into()),
            kind: HudNoticeKind::PeqOn,
            dark: true,
            dpi_scale: 1.0,
            accent_color: "blue".into(),
        })
        .expect("HUD bitmap should render");
        let pad = HUD_BACKDROP_PAD_DP.ceil();
        assert_eq!(bmp.width, (HUD_CAPSULE_WIDTH_DP + pad * 2.0).ceil() as u32);
        assert_eq!(
            bmp.height,
            (HUD_CAPSULE_HEIGHT_DP + pad * 2.0).ceil() as u32
        );
        assert_eq!(bmp.bgra.len(), (bmp.width * bmp.height * 4) as usize);
        for chunk in bmp.bgra.as_chunks::<4>().0 {
            assert!(chunk[0] <= chunk[3] && chunk[1] <= chunk[3] && chunk[2] <= chunk[3]);
        }
    }

    #[test]
    fn renders_volume_bar_and_cjk_badge_without_overflow() {
        let bmp = render_hud_bitmap(&HudRenderOptions {
            title: "Tanchjim LUNA AT 超长设备名称测试溢出截断表现".into(),
            subtitle: "68%".into(),
            badge: Some("取消静音".into()),
            kind: HudNoticeKind::Volume,
            dark: false,
            dpi_scale: 1.5,
            accent_color: "emerald".into(),
        })
        .expect("CJK volume HUD bitmap should render");
        assert!(bmp.width > 350 && bmp.height > 70);
        assert_eq!(bmp.bgra.len(), (bmp.width * bmp.height * 4) as usize);
        for chunk in bmp.bgra.as_chunks::<4>().0 {
            assert!(chunk[0] <= chunk[3] && chunk[1] <= chunk[3] && chunk[2] <= chunk[3]);
        }
    }

    #[test]
    fn parses_volume_percentages() {
        assert_eq!(parse_volume_percent("45%"), Some(0.45));
        assert_eq!(parse_volume_percent("0%"), Some(0.0));
        assert_eq!(parse_volume_percent("100%"), Some(1.0));
        assert_eq!(parse_volume_percent("PEQ Enabled"), None);
    }

    #[test]
    fn capsule_size_is_stable_across_content() {
        let short = render_hud_bitmap(&HudRenderOptions {
            title: "PEQ".into(),
            subtitle: String::new(),
            badge: None,
            kind: HudNoticeKind::PeqOn,
            dark: true,
            dpi_scale: 1.25,
            accent_color: "blue".into(),
        })
        .unwrap();
        let long = render_hud_bitmap(&HudRenderOptions {
            title: "Tanchjim LUNA AT with an intentionally long device name".into(),
            subtitle: "68%".into(),
            badge: Some("AUTO".into()),
            kind: HudNoticeKind::Volume,
            dark: false,
            dpi_scale: 1.25,
            accent_color: "emerald".into(),
        })
        .unwrap();

        assert_eq!((short.width, short.height), (long.width, long.height));
        let pad = (HUD_BACKDROP_PAD_DP * 1.25).ceil();
        assert_eq!(
            short.width,
            (HUD_CAPSULE_WIDTH_DP * 1.25 + pad * 2.0).ceil() as u32
        );
        assert_eq!(
            short.height,
            (HUD_CAPSULE_HEIGHT_DP * 1.25 + pad * 2.0).ceil() as u32
        );
    }

    #[test]
    fn frosted_backdrop_render_is_deterministic_and_clipped() {
        let opts = HudRenderOptions {
            title: "AudioFlow".into(),
            subtitle: "Volume 42%".into(),
            badge: Some("INFO".into()),
            kind: HudNoticeKind::Info,
            dark: true,
            dpi_scale: 1.0,
            accent_color: "violet".into(),
        };
        let size = render_hud_bitmap(&opts).unwrap();
        let mut bgra = Vec::with_capacity(size.bgra.len());
        for y in 0..size.height {
            for x in 0..size.width {
                bgra.extend_from_slice(&[
                    (x % 251) as u8,
                    (y % 241) as u8,
                    ((x + y) % 239) as u8,
                    255,
                ]);
            }
        }
        let backdrop = HudBackdrop {
            width: size.width,
            height: size.height,
            bgra,
        };

        let first = render_hud_bitmap_with_backdrop(&opts, Some(&backdrop)).unwrap();
        let second = render_hud_bitmap_with_backdrop(&opts, Some(&backdrop)).unwrap();
        assert_eq!(first.bgra, second.bgra);
        assert_eq!((first.width, first.height), (size.width, size.height));
        assert_eq!(first.bgra[3], 0);
        let center = (((first.height / 2) * first.width + first.width / 2) * 4) as usize;
        assert_eq!(first.bgra[center + 3], 255);
    }
}
