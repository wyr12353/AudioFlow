//! Offscreen premultiplied-BGRA frosted capsule HUD renderer powered by `tiny-skia` + `cosmic-text`.
//!
//! The capsule has a fixed logical size and transparent outer margin for a blurred desktop
//! backdrop. Output is ready for Win32 `UpdateLayeredWindow`, with cached font loading and exact
//! CJK/Latin measurement.

use cosmic_text::{
    Attrs, Buffer, Color as TextColor, Family, FontSystem, Metrics, Shaping, SwashCache, Weight,
};
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, Path, PathBuilder,
    Pixmap, Point, PremultipliedColorU8, RadialGradient, SpreadMode, Stroke, Transform,
};

use crate::events::HudNoticeKind;
use crate::render_common::{blit_text_buffer, fill_path, round_rect_path, stroke_path, text_engine};
use crate::state::lock_unpoison;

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

fn backdrop_has_exact_len(backdrop: &HudBackdrop) -> bool {
    backdrop.width > 0
        && backdrop.height > 0
        && (backdrop.width as usize)
            .checked_mul(backdrop.height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .is_some_and(|expected| backdrop.bgra.len() == expected)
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

/// Separable O(W*H) sliding-window box blur.
fn box_blur_rgb(src: &[[u8; 3]], width: usize, height: usize, radius: usize) -> Vec<[u8; 3]> {
    if radius == 0 || width == 0 || height == 0 {
        return src.to_vec();
    }

    let mut horizontal = vec![[0u8; 3]; src.len()];
    for y in 0..height {
        let row = y * width;
        let init_end = (radius + 1).min(width);
        let mut sum = [0u32; 3];
        for sx in 0..init_end {
            let px = src[row + sx];
            sum[0] += px[0] as u32;
            sum[1] += px[1] as u32;
            sum[2] += px[2] as u32;
        }
        let mut count = init_end as u32;
        for x in 0..width {
            if x > 0 {
                if x + radius < width {
                    let add = src[row + x + radius];
                    sum[0] += add[0] as u32;
                    sum[1] += add[1] as u32;
                    sum[2] += add[2] as u32;
                    count += 1;
                }
                if x > radius {
                    let sub = src[row + x - radius - 1];
                    sum[0] -= sub[0] as u32;
                    sum[1] -= sub[1] as u32;
                    sum[2] -= sub[2] as u32;
                    count -= 1;
                }
            }
            horizontal[row + x] = [
                (sum[0] / count) as u8,
                (sum[1] / count) as u8,
                (sum[2] / count) as u8,
            ];
        }
    }

    let mut out = vec![[0u8; 3]; src.len()];
    for x in 0..width {
        let init_end = (radius + 1).min(height);
        let mut sum = [0u32; 3];
        for sy in 0..init_end {
            let px = horizontal[sy * width + x];
            sum[0] += px[0] as u32;
            sum[1] += px[1] as u32;
            sum[2] += px[2] as u32;
        }
        let mut count = init_end as u32;
        for y in 0..height {
            if y > 0 {
                if y + radius < height {
                    let add = horizontal[(y + radius) * width + x];
                    sum[0] += add[0] as u32;
                    sum[1] += add[1] as u32;
                    sum[2] += add[2] as u32;
                    count += 1;
                }
                if y > radius {
                    let sub = horizontal[(y - radius - 1) * width + x];
                    sum[0] -= sub[0] as u32;
                    sum[1] -= sub[1] as u32;
                    sum[2] -= sub[2] as u32;
                    count -= 1;
                }
            }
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

/// Exact signed distance from `(x, y)` to a horizontal stadium/pill capsule.
/// Returns `<= 0.0` inside and `> 0.0` outside.
fn stadium_sdf(x: f32, y: f32, left_cx: f32, right_cx: f32, cy: f32, radius: f32) -> f32 {
    let clamped_x = x.clamp(left_cx, right_cx);
    let dx = x - clamped_x;
    let dy = y - cy;
    (dx * dx + dy * dy).sqrt() - radius
}

/// Paints a soft, two-layer elevation drop shadow strictly inside the transparent
/// `HUD_BACKDROP_PAD_DP` margin (guaranteed zero edge clipping and `alpha == 0` at corners).
fn paint_capsule_shadow(
    pixmap: &mut Pixmap,
    card_x: f32,
    card_y: f32,
    card_w: f32,
    card_h: f32,
    scale: f32,
    dark: bool,
) {
    let width = pixmap.width();
    let height = pixmap.height();
    let r = card_h * 0.5;
    let left_cx = card_x + r;
    let right_cx = card_x + card_w - r;
    let cy = card_y + r;

    let (sr, sg, sb) = if dark { (0u8, 0u8, 0u8) } else { (15u8, 23u8, 42u8) };
    let amb_y_off = 4.0 * scale;
    let amb_reach = 11.5 * scale; // 4.0 + 11.5 = 15.5 < 18.0 dp pad -> zero clip
    let amb_peak = if dark { 0.34 } else { 0.14 };

    let near_y_off = 1.5 * scale;
    let near_reach = 4.5 * scale;
    let near_peak = if dark { 0.22 } else { 0.08 };

    let pixels = pixmap.pixels_mut();
    for y in 0..height {
        let py = y as f32 + 0.5;
        for x in 0..width {
            let px = x as f32 + 0.5;
            let d_amb = stadium_sdf(px, py - amb_y_off, left_cx, right_cx, cy, r);
            if d_amb >= amb_reach {
                continue;
            }
            let a_amb = if d_amb <= 0.0 {
                amb_peak
            } else {
                let u = d_amb / amb_reach;
                let window = (1.0 - u * u).max(0.0);
                amb_peak * (-u * u * 3.6).exp() * window
            };

            let d_near = stadium_sdf(px, py - near_y_off, left_cx, right_cx, cy, r);
            let a_near = if d_near >= near_reach {
                0.0
            } else if d_near <= 0.0 {
                near_peak
            } else {
                let u = d_near / near_reach;
                let window = (1.0 - u * u).max(0.0);
                near_peak * (-u * u * 3.2).exp() * window
            };

            let a = (a_amb + a_near * (1.0 - a_amb)).clamp(0.0, 1.0);
            let a_u8 = (a * 255.0).round() as u8;
            if a_u8 == 0 {
                continue;
            }
            let rr = (sr as f32 * a).round().min(a_u8 as f32) as u8;
            let gg = (sg as f32 * a).round().min(a_u8 as f32) as u8;
            let bb = (sb as f32 * a).round().min(a_u8 as f32) as u8;
            if let Some(pm) = PremultipliedColorU8::from_rgba(rr, gg, bb, a_u8) {
                pixels[(y * width + x) as usize] = pm;
            }
        }
    }
}

fn composite_premul_over(dst: PremultipliedColorU8, sr: u8, sg: u8, sb: u8, sa: u8) -> PremultipliedColorU8 {
    if sa == 255 || dst.alpha() == 0 {
        return PremultipliedColorU8::from_rgba(sr, sg, sb, sa).unwrap_or(dst);
    }
    let inv = 1.0 - (sa as f32 / 255.0);
    let out_a = (sa as f32 + dst.alpha() as f32 * inv).round().clamp(0.0, 255.0) as u8;
    let out_r = (sr as f32 + dst.red() as f32 * inv).round().clamp(0.0, out_a as f32) as u8;
    let out_g = (sg as f32 + dst.green() as f32 * inv).round().clamp(0.0, out_a as f32) as u8;
    let out_b = (sb as f32 + dst.blue() as f32 * inv).round().clamp(0.0, out_a as f32) as u8;
    PremultipliedColorU8::from_rgba(out_r, out_g, out_b, out_a).unwrap_or(dst)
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

    let tint_alpha = if dark { 0.56 } else { 0.64 };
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
            let r = (mixed[0] as f32 * scale).round().min(alpha as f32) as u8;
            let g = (mixed[1] as f32 * scale).round().min(alpha as f32) as u8;
            let b = (mixed[2] as f32 * scale).round().min(alpha as f32) as u8;
            pixels[idx] = composite_premul_over(pixels[idx], r, g, b, alpha);
        }
    }
}

fn fill_linear_gradient(
    pixmap: &mut Pixmap,
    path: &Path,
    start: Point,
    end: Point,
    c0: Color,
    c1: Color,
) {
    if let Some(shader) = LinearGradient::new(
        start,
        end,
        vec![GradientStop::new(0.0, c0), GradientStop::new(1.0, c1)],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        let paint = Paint {
            shader,
            anti_alias: true,
            ..Paint::default()
        };
        pixmap.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

fn stroke_linear_gradient(
    pixmap: &mut Pixmap,
    path: &Path,
    start: Point,
    end: Point,
    c0: Color,
    c1: Color,
    width: f32,
) {
    if let Some(shader) = LinearGradient::new(
        start,
        end,
        vec![GradientStop::new(0.0, c0), GradientStop::new(1.0, c1)],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        let paint = Paint {
            shader,
            anti_alias: true,
            ..Paint::default()
        };
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(path, &paint, &stroke, Transform::identity(), None);
    }
}

fn fill_radial_glow(
    pixmap: &mut Pixmap,
    path: &Path,
    center: Point,
    radius: f32,
    c0: Color,
    c1: Color,
) {
    if let Some(shader) = RadialGradient::new(
        center,
        0.0,
        center,
        radius.max(1.0),
        vec![GradientStop::new(0.0, c0), GradientStop::new(1.0, c1)],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        let paint = Paint {
            shader,
            anti_alias: true,
            ..Paint::default()
        };
        pixmap.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

fn draw_line(pixmap: &mut Pixmap, x0: f32, y0: f32, x1: f32, y1: f32, color: Color, width: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(x0, y0);
    pb.line_to(x1, y1);
    if let Some(path) = pb.finish() {
        stroke_path(pixmap, &path, color, width);
    }
}

fn draw_circle_fill(pixmap: &mut Pixmap, cx: f32, cy: f32, r: f32, color: Color) {
    if let Some(path) = round_rect_path(cx - r, cy - r, r * 2.0, r * 2.0, r) {
        fill_path(pixmap, &path, color);
    }
}

fn draw_circle_stroke(pixmap: &mut Pixmap, cx: f32, cy: f32, r: f32, color: Color, width: f32) {
    if let Some(path) = round_rect_path(cx - r, cy - r, r * 2.0, r * 2.0, r) {
        stroke_path(pixmap, &path, color, width);
    }
}

/// Draws a crisp Lucide-style vector icon centered at `(cx, cy)` inside the HUD medallion.
fn draw_kind_icon(
    pixmap: &mut Pixmap,
    kind: HudNoticeKind,
    cx: f32,
    cy: f32,
    icon_size: f32,
    color: Color,
    muted_color: Color,
) {
    let u = icon_size / 24.0;
    let ox = cx - icon_size * 0.5;
    let oy = cy - icon_size * 0.5;
    let sw = (2.0 * u).max(1.25);
    let px = |x: f32| ox + x * u;
    let py = |y: f32| oy + y * u;

    match kind {
        HudNoticeKind::Volume => {
            // Speaker cone
            let mut pb = PathBuilder::new();
            pb.move_to(px(3.0), py(9.4));
            pb.line_to(px(7.4), py(9.4));
            pb.line_to(px(12.2), py(5.3));
            pb.line_to(px(12.2), py(18.7));
            pb.line_to(px(7.4), py(14.6));
            pb.line_to(px(3.0), py(14.6));
            pb.close();
            if let Some(path) = pb.finish() {
                fill_path(pixmap, &path, color);
                stroke_path(pixmap, &path, color, sw * 0.65);
            }
            // Inner wave
            let mut w1 = PathBuilder::new();
            w1.move_to(px(15.4), py(8.6));
            w1.cubic_to(px(17.7), py(10.3), px(17.7), py(13.7), px(15.4), py(15.4));
            if let Some(path) = w1.finish() {
                stroke_path(pixmap, &path, color, sw);
            }
            // Outer wave
            let mut w2 = PathBuilder::new();
            w2.move_to(px(18.2), py(5.9));
            w2.cubic_to(px(21.7), py(9.1), px(21.7), py(14.9), px(18.2), py(18.1));
            if let Some(path) = w2.finish() {
                stroke_path(pixmap, &path, muted_color, sw);
            }
        }
        HudNoticeKind::Muted => {
            // Speaker cone
            let mut pb = PathBuilder::new();
            pb.move_to(px(2.6), py(9.4));
            pb.line_to(px(6.8), py(9.4));
            pb.line_to(px(11.4), py(5.3));
            pb.line_to(px(11.4), py(18.7));
            pb.line_to(px(6.8), py(14.6));
            pb.line_to(px(2.6), py(14.6));
            pb.close();
            if let Some(path) = pb.finish() {
                fill_path(pixmap, &path, color);
                stroke_path(pixmap, &path, color, sw * 0.65);
            }
            // Mute X
            draw_line(pixmap, px(15.4), py(9.0), px(21.0), py(15.0), color, sw);
            draw_line(pixmap, px(21.0), py(9.0), px(15.4), py(15.0), color, sw);
        }
        HudNoticeKind::PeqOn => {
            let cols = [(6.2, 8.8), (12.0, 15.2), (17.8, 10.2)];
            for (x, ky) in cols {
                draw_line(pixmap, px(x), py(4.6), px(x), py(19.4), muted_color, sw * 0.95);
                draw_circle_fill(pixmap, px(x), py(ky), 2.35 * u, color);
            }
        }
        HudNoticeKind::PeqOff => {
            for x in [6.2, 12.0, 17.8] {
                draw_line(pixmap, px(x), py(5.2), px(x), py(18.8), muted_color, sw * 0.9);
                draw_circle_fill(pixmap, px(x), py(12.0), 2.0 * u, muted_color);
            }
            draw_line(pixmap, px(4.5), py(19.5), px(19.5), py(4.5), color, sw);
        }
        HudNoticeKind::Gain => {
            // Crisp Hi-Fi amp bolt
            let mut pb = PathBuilder::new();
            pb.move_to(px(13.4), py(3.0));
            pb.line_to(px(5.6), py(13.1));
            pb.line_to(px(11.6), py(13.1));
            pb.line_to(px(10.6), py(21.0));
            pb.line_to(px(18.4), py(10.9));
            pb.line_to(px(12.4), py(10.9));
            pb.close();
            if let Some(path) = pb.finish() {
                fill_path(pixmap, &path, color);
                stroke_path(pixmap, &path, color, sw * 0.5);
            }
        }
        HudNoticeKind::Output => {
            // Headphone band
            let mut pb = PathBuilder::new();
            pb.move_to(px(4.5), py(14.0));
            pb.line_to(px(4.5), py(12.2));
            pb.cubic_to(px(4.5), py(6.6), px(7.8), py(4.2), px(12.0), py(4.2));
            pb.cubic_to(px(16.2), py(4.2), px(19.5), py(6.6), px(19.5), py(12.2));
            pb.line_to(px(19.5), py(14.0));
            if let Some(path) = pb.finish() {
                stroke_path(pixmap, &path, color, sw);
            }
            // Earcups
            if let Some(left_cup) = round_rect_path(px(3.0), py(12.6), 4.0 * u, 6.8 * u, 1.9 * u) {
                fill_path(pixmap, &left_cup, color);
            }
            if let Some(right_cup) = round_rect_path(px(17.0), py(12.6), 4.0 * u, 6.8 * u, 1.9 * u) {
                fill_path(pixmap, &right_cup, color);
            }
        }
        HudNoticeKind::Auto => {
            // Main 4-point sparkle
            let mut pb = PathBuilder::new();
            pb.move_to(px(10.6), py(3.4));
            pb.cubic_to(px(11.1), py(9.8), px(12.2), py(10.9), px(18.6), py(12.0));
            pb.cubic_to(px(12.2), py(13.1), px(11.1), py(14.2), px(10.6), py(20.6));
            pb.cubic_to(px(10.1), py(14.2), px(9.0), py(13.1), px(2.6), py(12.0));
            pb.cubic_to(px(9.0), py(10.9), px(10.1), py(9.8), px(10.6), py(3.4));
            pb.close();
            if let Some(path) = pb.finish() {
                fill_path(pixmap, &path, color);
            }
            // Accent mini-sparkle
            let mut sp = PathBuilder::new();
            sp.move_to(px(18.4), py(3.4));
            sp.cubic_to(px(18.6), py(5.7), px(19.1), py(6.2), px(21.4), py(6.4));
            sp.cubic_to(px(19.1), py(6.6), px(18.6), py(7.1), px(18.4), py(9.4));
            sp.cubic_to(px(18.2), py(7.1), px(17.7), py(6.6), px(15.4), py(6.4));
            sp.cubic_to(px(17.7), py(6.2), px(18.2), py(5.7), px(18.4), py(3.4));
            sp.close();
            if let Some(path) = sp.finish() {
                fill_path(pixmap, &path, muted_color);
            }
        }
        HudNoticeKind::Info => {
            draw_circle_stroke(pixmap, px(12.0), py(12.0), 8.2 * u, color, sw);
            draw_circle_fill(pixmap, px(12.0), py(8.1), 1.35 * u, color);
            draw_line(pixmap, px(12.0), py(11.5), px(12.0), py(16.4), color, sw);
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

/// Computes a fixed optical vertical offset for `(font_size, weight)` using a
/// stable reference sample so baselines never jump when text gains or loses
/// descenders (`g/p/y`) or switches between Latin, digits, and CJK.
fn fixed_optical_mid_y(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    font_size: f32,
    weight: Weight,
) -> f32 {
    let line_height = (font_size * 1.25).ceil();
    let mut buffer = Buffer::new(font_system, Metrics::new(font_size, line_height));
    buffer.set_size(None, None);
    let attrs = Attrs::new().family(Family::SansSerif).weight(weight);
    buffer.set_text("H0中", &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(font_system, false);

    let mut min_y = i32::MAX;
    let mut max_y = i32::MIN;
    let probe = TextColor::rgba(255, 255, 255, 255);
    buffer.draw(font_system, swash_cache, probe, |_gx, gy, _w, h, col| {
        if col.a() > 16 {
            min_y = min_y.min(gy);
            max_y = max_y.max(gy + (h.max(1) as i32) - 1);
        }
    });
    if min_y <= max_y {
        (min_y + max_y) as f32 * 0.5
    } else {
        line_height * 0.5
    }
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
    let optical_mid = fixed_optical_mid_y(font_system, swash_cache, font_size, weight);
    let mut buffer = Buffer::new(font_system, Metrics::new(font_size, line_height));
    buffer.set_size(None, None);
    let attrs = Attrs::new().family(Family::SansSerif).weight(weight);
    buffer.set_text(text, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(font_system, false);

    let y_origin = (center_y - optical_mid).round() as i32;
    let x_origin = x.round() as i32;
    blit_text_buffer(
        pixmap,
        &mut buffer,
        font_system,
        swash_cache,
        x_origin,
        y_origin,
        color,
    );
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

    let title_font = 15.0 * scale;
    let sub_font = 12.5 * scale;
    let vol_pct_font = 13.0 * scale;
    let badge_font = 12.0 * scale;
    let badge_pill_h = 26.0 * scale;
    // Fixed badge pill width so neither the badge pill nor the center column / volume bar
    // shifts width or position when switching between VOL, 静音, 取消静音, PEQ ON/OFF, etc.
    let badge_slot_w = 68.0 * scale;
    let badge_text_max_w = 54.0 * scale;

    let (badge_fit, badge_text_w, badge_pill_w) = if let Some(b) = badge_text {
        let mut badge_guard = lock_unpoison(text_engine());
        let (fit, width) = truncate_to_width(
            &mut badge_guard.font_system,
            b,
            badge_text_max_w,
            badge_font,
            Weight::SEMIBOLD,
        );
        (Some(fit), width, badge_slot_w)
    } else {
        (None, 0.0, 0.0)
    };

    let card_w = HUD_CAPSULE_WIDTH_DP * scale;
    let card_h = HUD_CAPSULE_HEIGHT_DP * scale;
    let card_r = card_h * 0.5;
    let (width, height, pad_u32) = hud_bitmap_dimensions(scale);
    let pad = pad_u32 as f32;
    let mut pixmap = Pixmap::new(width, height)?;
    let card_x = pad;
    let card_y = pad;

    // 1. Soft two-layer floating elevation shadow inside the transparent backdrop pad
    paint_capsule_shadow(&mut pixmap, card_x, card_y, card_w, card_h, scale, opts.dark);

    let card = round_rect_path(card_x, card_y, card_w, card_h, card_r)?;

    // 2. Frosted desktop glass base (or solid translucent fallback)
    let tint = if opts.dark {
        (17, 19, 25)
    } else {
        (250, 251, 253)
    };
    if let Some(backdrop) = backdrop.filter(|b| backdrop_has_exact_len(b)) {
        let mut mask = Pixmap::new(width, height)?;
        fill_path(&mut mask, &card, Color::from_rgba8(255, 255, 255, 255));
        paint_frosted_capsule(&mut pixmap, &mask, backdrop, scale, opts.dark, tint);
    } else {
        let (r, g, b, a) = if opts.dark {
            (tint.0, tint.1, tint.2, 240)
        } else {
            (tint.0, tint.1, tint.2, 248)
        };
        fill_path(&mut pixmap, &card, Color::from_rgba8(r, g, b, a));
    }

    // Concentric left icon medallion geometry (28 dp outer radius - 10 dp inset = 18 dp inner radius)
    let left_inset = 10.0 * scale;
    let icon_d = 36.0 * scale;
    let icon_r = icon_d * 0.5;
    let icon_x = card_x + left_inset;
    let icon_y = card_y + (card_h - icon_d) * 0.5;
    let icon_cx = icon_x + icon_r;
    let icon_cy = icon_y + icon_r;
    let (ar, ag, ab) = pal.accent_rgb;

    // 3. Subtle ambient accent glow behind the medallion + top glass sheen
    let glow_alpha = if opts.dark { 26 } else { 15 };
    fill_radial_glow(
        &mut pixmap,
        &card,
        Point::from_xy(icon_cx, icon_cy),
        84.0 * scale,
        Color::from_rgba8(ar, ag, ab, glow_alpha),
        Color::from_rgba8(ar, ag, ab, 0),
    );
    fill_linear_gradient(
        &mut pixmap,
        &card,
        Point::from_xy(card_x, card_y),
        Point::from_xy(card_x, card_y + card_h * 0.58),
        if opts.dark {
            Color::from_rgba8(255, 255, 255, 16)
        } else {
            Color::from_rgba8(255, 255, 255, 76)
        },
        Color::from_rgba8(255, 255, 255, 0),
    );

    // 4. Specular glass rim border
    if opts.dark {
        stroke_linear_gradient(
            &mut pixmap,
            &card,
            Point::from_xy(card_x, card_y),
            Point::from_xy(card_x, card_y + card_h),
            Color::from_rgba8(255, 255, 255, 68),
            Color::from_rgba8(255, 255, 255, 20),
            1.0 * scale,
        );
    } else {
        if let Some(inner_card) = round_rect_path(
            card_x + 1.0 * scale,
            card_y + 1.0 * scale,
            card_w - 2.0 * scale,
            card_h - 2.0 * scale,
            card_r - 1.0 * scale,
        ) {
            stroke_linear_gradient(
                &mut pixmap,
                &inner_card,
                Point::from_xy(card_x, card_y),
                Point::from_xy(card_x, card_y + card_h),
                Color::from_rgba8(255, 255, 255, 205),
                Color::from_rgba8(255, 255, 255, 28),
                1.0 * scale,
            );
        }
        stroke_path(
            &mut pixmap,
            &card,
            Color::from_rgba8(15, 23, 42, 26),
            1.0 * scale,
        );
    }

    // 5. Left circular icon medallion with bespoke vector icon
    if let Some(medallion) = round_rect_path(icon_x, icon_y, icon_d, icon_d, icon_r) {
        let med_fill = if opts.dark {
            Color::from_rgba8(ar, ag, ab, 48)
        } else {
            Color::from_rgba8(ar, ag, ab, 32)
        };
        let med_stroke = if opts.dark {
            Color::from_rgba8(ar, ag, ab, 92)
        } else {
            Color::from_rgba8(ar, ag, ab, 60)
        };
        fill_path(&mut pixmap, &medallion, med_fill);
        stroke_path(&mut pixmap, &medallion, med_stroke, 1.0 * scale);
    }
    let icon_fg = Color::from_rgba8(
        pal.badge_text.r(),
        pal.badge_text.g(),
        pal.badge_text.b(),
        255,
    );
    let icon_muted = Color::from_rgba8(
        pal.badge_text.r(),
        pal.badge_text.g(),
        pal.badge_text.b(),
        if opts.dark { 150 } else { 140 },
    );
    draw_kind_icon(
        &mut pixmap,
        kind,
        icon_cx,
        icon_cy,
        19.5 * scale,
        icon_fg,
        icon_muted,
    );

    // 6. Center text & tactile volume bar layout (fixed column geometry)
    let icon_gap = 11.0 * scale;
    let right_pad = if badge_fit.is_some() {
        12.0 * scale
    } else {
        16.0 * scale
    };
    let badge_gap = if badge_fit.is_some() {
        10.0 * scale
    } else {
        0.0
    };
    let reserved_badge_w = if badge_fit.is_some() {
        badge_slot_w
    } else {
        0.0
    };

    let text_x = icon_x + icon_d + icon_gap;
    let text_max_w =
        (card_w - left_inset - icon_d - icon_gap - badge_gap - reserved_badge_w - right_pad)
            .max(96.0 * scale);
    let title_col = if opts.dark {
        TextColor::rgba(248, 249, 252, 255)
    } else {
        TextColor::rgba(14, 18, 26, 255)
    };
    let sub_col = if opts.dark {
        TextColor::rgba(176, 184, 198, 255)
    } else {
        TextColor::rgba(78, 88, 104, 255)
    };
    let mut engine_guard = lock_unpoison(text_engine());
    let engine = &mut *engine_guard;
    let (title_fit, _) = truncate_to_width(
        &mut engine.font_system,
        title_text,
        text_max_w,
        title_font,
        Weight::SEMIBOLD,
    );

    let title_cy = if has_subtitle || has_vol_bar {
        card_y + card_h * 0.31
    } else {
        card_y + card_h * 0.50
    };

    if has_vol_bar {
        let ratio = vol_ratio.unwrap_or(0.0).clamp(0.0, 1.0);
        let bar_cy = card_y + card_h * 0.71;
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

        // Fixed percentage slot width ("100%") so the volume bar never jitters across 9% <-> 10% <-> 100%,
        // while still reserving enough room if the rendered value is wider than "100%".
        let pct_w = measure_single_line(
            &mut engine.font_system,
            sub_text,
            vol_pct_font,
            Weight::SEMIBOLD,
        );
        let pct_slot_w = measure_single_line(
            &mut engine.font_system,
            "100%",
            vol_pct_font,
            Weight::SEMIBOLD,
        )
        .max(pct_w);
        let pct_gap = 9.0 * scale;
        let track_w = (text_max_w - pct_slot_w - pct_gap).max(56.0 * scale);
        let track_h = 6.0 * scale;
        let track_y = bar_cy - track_h * 0.5;
        let track_bg = if opts.dark {
            Color::from_rgba8(255, 255, 255, 32)
        } else {
            Color::from_rgba8(15, 23, 42, 24)
        };
        if let Some(track) = round_rect_path(text_x, track_y, track_w, track_h, track_h * 0.5) {
            fill_path(&mut pixmap, &track, track_bg);
        }
        let fill_w = (track_w * ratio).max(if ratio > 0.0 { track_h } else { 0.0 });
        if fill_w > 0.5 {
            let alpha = if kind == HudNoticeKind::Muted { 165 } else { 255 };
            let hi_r = ar.saturating_add(((255 - ar) as f32 * 0.28) as u8);
            let hi_g = ag.saturating_add(((255 - ag) as f32 * 0.28) as u8);
            let hi_b = ab.saturating_add(((255 - ab) as f32 * 0.28) as u8);
            if let Some(fill) = round_rect_path(text_x, track_y, fill_w, track_h, track_h * 0.5) {
                fill_linear_gradient(
                    &mut pixmap,
                    &fill,
                    Point::from_xy(text_x, track_y),
                    Point::from_xy(text_x + fill_w, track_y),
                    Color::from_rgba8(ar, ag, ab, alpha),
                    Color::from_rgba8(hi_r, hi_g, hi_b, alpha),
                );
            }
        }
        let pct_x = text_x + track_w + pct_gap + (pct_slot_w - pct_w).max(0.0);
        draw_single_line_text(
            &mut pixmap,
            &mut engine.font_system,
            &mut engine.swash_cache,
            sub_text,
            pct_x,
            bar_cy,
            vol_pct_font,
            Weight::SEMIBOLD,
            if kind == HudNoticeKind::Muted {
                pal.badge_text
            } else {
                title_col
            },
        );
    } else if has_subtitle {
        let sub_cy = card_y + card_h * 0.71;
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

    // 7. Right soft-tinted status pill chip
    if let Some(ref b_fit) = badge_fit {
        let pill_x = card_x + card_w - right_pad - badge_pill_w;
        let pill_y = card_y + (card_h - badge_pill_h) * 0.5;
        if let Some(pill) =
            round_rect_path(pill_x, pill_y, badge_pill_w, badge_pill_h, badge_pill_h * 0.5)
        {
            let pill_fill = if opts.dark {
                Color::from_rgba8(ar, ag, ab, 44)
            } else {
                Color::from_rgba8(ar, ag, ab, 28)
            };
            let pill_stroke = if opts.dark {
                Color::from_rgba8(ar, ag, ab, 92)
            } else {
                Color::from_rgba8(ar, ag, ab, 58)
            };
            fill_path(&mut pixmap, &pill, pill_fill);
            stroke_path(&mut pixmap, &pill, pill_stroke, 1.0 * scale);
        }
        let bx = pill_x + (badge_pill_w - badge_text_w) * 0.5;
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

    drop(engine_guard);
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

    #[test]
    fn backdrop_length_validation_rejects_mismatched_and_overflowing_buffers() {
        let valid = HudBackdrop {
            width: 2,
            height: 2,
            bgra: vec![0; 16],
        };
        assert!(backdrop_has_exact_len(&valid));
        assert!(!backdrop_has_exact_len(&HudBackdrop {
            width: 2,
            height: 2,
            bgra: vec![0; 15],
        }));
        assert!(!backdrop_has_exact_len(&HudBackdrop {
            width: 2,
            height: 2,
            bgra: vec![0; 17],
        }));
        assert!(!backdrop_has_exact_len(&HudBackdrop {
            width: 0,
            height: 2,
            bgra: Vec::new(),
        }));
        assert!(!backdrop_has_exact_len(&HudBackdrop {
            width: u32::MAX,
            height: u32::MAX,
            bgra: Vec::new(),
        }));
    }

    #[test]
    fn volume_bar_renders_100_percent_and_ignores_invalid_backdrop() {
        let opts = HudRenderOptions {
            title: "AudioFlow".into(),
            subtitle: "100%".into(),
            badge: Some("VOL".into()),
            kind: HudNoticeKind::Volume,
            dark: true,
            dpi_scale: 1.5,
            accent_color: "blue".into(),
        };
        let bmp = render_hud_bitmap_with_backdrop(
            &opts,
            Some(&HudBackdrop {
                width: 2,
                height: 2,
                bgra: vec![0; 3],
            }),
        )
        .expect("100% volume HUD should render with fallback surface");
        assert_eq!(bmp.bgra.len(), (bmp.width * bmp.height * 4) as usize);
        for chunk in bmp.bgra.as_chunks::<4>().0 {
            assert!(chunk[0] <= chunk[3] && chunk[1] <= chunk[3] && chunk[2] <= chunk[3]);
        }
    }

    #[test]
    fn renders_all_notice_kinds_in_dark_and_light_modes() {
        let cases = [
            ("EPZ TP35 Pro", "68%", Some("VOL"), HudNoticeKind::Volume, "blue"),
            ("EPZ TP35 Pro", "0%", Some("静音"), HudNoticeKind::Muted, "rose"),
            ("AudioFlow HUD", "PEQ 均衡器已开启", Some("PEQ ON"), HudNoticeKind::PeqOn, "emerald"),
            ("AudioFlow HUD", "PEQ 均衡器已关闭", Some("PEQ OFF"), HudNoticeKind::PeqOff, "slate"),
            ("FiiO KA17", "高增益模式", Some("HIGH"), HudNoticeKind::Gain, "amber"),
            ("Misiom-Aries Pro", "默认输出设备", Some("DAC"), HudNoticeKind::Output, "blue"),
            ("人声流行预设", "cloudmusic.exe", Some("AUTO"), HudNoticeKind::Auto, "violet"),
            ("AudioFlow", "硬件同步完成", Some("INFO"), HudNoticeKind::Info, "blue"),
        ];

        for dark in [true, false] {
            for (title, subtitle, badge, kind, accent) in cases {
                let bmp = render_hud_bitmap(&HudRenderOptions {
                    title: title.into(),
                    subtitle: subtitle.into(),
                    badge: badge.map(str::to_string),
                    kind,
                    dark,
                    dpi_scale: 2.0,
                    accent_color: accent.into(),
                })
                .expect("HUD kind should render");
                assert_eq!(bmp.bgra[3], 0, "corner pixel must stay fully transparent");
                for chunk in bmp.bgra.as_chunks::<4>().0 {
                    assert!(
                        chunk[0] <= chunk[3] && chunk[1] <= chunk[3] && chunk[2] <= chunk[3],
                        "premultiplied invariant violated for {kind:?} dark={dark}"
                    );
                }
            }
        }

        // Standard badges fit cleanly inside the fixed badge pill without truncation.
        let mut engine = lock_unpoison(text_engine());
        for label in ["VOL", "静音", "取消静音", "PEQ ON", "PEQ OFF", "AUTO", "HIGH", "DAC"] {
            let (fit, _) = truncate_to_width(
                &mut engine.font_system,
                label,
                54.0,
                12.0,
                Weight::SEMIBOLD,
            );
            assert_eq!(fit, label, "standard HUD badge `{label}` should not truncate");
        }
    }
}
