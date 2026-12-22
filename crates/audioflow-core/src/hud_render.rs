//! Offscreen premultiplied-BGRA minimalist floating HUD renderer powered by `tiny-skia` + `cosmic-text`.
//!
//! Flat, crisp, zero-shadow, zero-gradient per-pixel transparent bar ready for Win32
//! `UpdateLayeredWindow`, with cached font loading and exact CJK/Latin measurement.

use std::sync::{Mutex, OnceLock};

use cosmic_text::{
    Attrs, Buffer, Color as TextColor, Family, FontSystem, Metrics, Shaping, SwashCache, Weight,
};
use tiny_skia::{Color, FillRule, Paint, Path, PathBuilder, Pixmap, PremultipliedColorU8, Stroke, Transform};

use crate::events::HudNoticeKind;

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

#[derive(Debug, Clone)]
pub struct HudBitmap {
    pub width: u32,
    pub height: u32,
    /// Horizontal transparent anti-alias padding on each side of the visual bar (in physical px).
    pub pad_x: u32,
    /// Top transparent anti-alias padding above the visual bar (in physical px).
    pub pad_top: u32,
    /// Bottom transparent anti-alias padding below the visual bar (in physical px).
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
    badge_bg: Color,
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
        badge_bg: Color::from_rgba8(r, g, b, if dark { 34 } else { 24 }),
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

/// Renders a clean, flat, minimalist floating HUD bar into a premultiplied BGRA bitmap.
pub fn render_hud_bitmap(opts: &HudRenderOptions) -> Option<HudBitmap> {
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

    let title_font = 13.5 * scale;
    let sub_font = 11.5 * scale;
    let badge_font = 11.0 * scale;

    let mut engine = text_engine()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let engine = &mut *engine;

    // 1. Measure badge width accurately (handles both CJK and ASCII)
    let (badge_fit, badge_text_w, pill_w) = if let Some(b) = badge_text {
        let max_badge_text_w = 96.0 * scale;
        let (fit, tw) = truncate_to_width(
            &mut engine.font_system,
            b,
            max_badge_text_w,
            badge_font,
            Weight::SEMIBOLD,
        );
        let pw = (tw + 16.0 * scale).max(40.0 * scale);
        (Some(fit), tw, pw)
    } else {
        (None, 0.0, 0.0)
    };

    // 2. Compute compact dynamic bar dimensions
    let raw_title_w =
        measure_single_line(&mut engine.font_system, title_text, title_font, Weight::SEMIBOLD);
    let raw_sub_w = if has_vol_bar {
        let pct_w =
            measure_single_line(&mut engine.font_system, sub_text, sub_font, Weight::SEMIBOLD);
        120.0 * scale + 8.0 * scale + pct_w
    } else if has_subtitle {
        measure_single_line(&mut engine.font_system, sub_text, sub_font, Weight::NORMAL)
    } else {
        0.0
    };

    let left_pad = 14.0 * scale;
    let dot_d = 6.0 * scale;
    let dot_gap = 10.0 * scale;
    let right_pad = 12.0 * scale;
    let badge_gap = if badge_fit.is_some() { 14.0 * scale } else { 0.0 };

    let content_desired_w = raw_title_w.max(raw_sub_w);
    let min_card_w = if has_vol_bar { 268.0 * scale } else { 216.0 * scale };
    let max_card_w = 384.0 * scale;
    let card_w = (left_pad + dot_d + dot_gap + content_desired_w + badge_gap + pill_w + right_pad)
        .clamp(min_card_w, max_card_w);
    let card_h = if has_subtitle || has_vol_bar {
        52.0 * scale
    } else {
        42.0 * scale
    };
    let card_r = 12.0 * scale;

    // Minimal 2px margin strictly for clean 1px anti-aliased border (no drop shadow)
    let pad = (2.0 * scale).ceil();
    let width = (card_w + pad * 2.0).ceil() as u32;
    let height = (card_h + pad * 2.0).ceil() as u32;
    let mut pixmap = Pixmap::new(width, height)?;

    let card_x = pad;
    let card_y = pad;

    // 3. Flat surface + crisp 1px hairline border (no gradient, no shadow)
    let (bg_col, border_col) = if opts.dark {
        (
            Color::from_rgba8(24, 26, 32, 242),
            Color::from_rgba8(255, 255, 255, 28),
        )
    } else {
        (
            Color::from_rgba8(255, 255, 255, 246),
            Color::from_rgba8(15, 23, 42, 24),
        )
    };
    if let Some(card) = round_rect_path(card_x, card_y, card_w, card_h, card_r) {
        fill_path(&mut pixmap, &card, bg_col);
        stroke_path(&mut pixmap, &card, border_col, 1.0 * scale);
    }

    // 4. Minimal flat status dot on the left
    let (ar, ag, ab) = pal.accent_rgb;
    let dot_x = card_x + left_pad;
    let dot_y = card_y + (card_h - dot_d) * 0.5;
    if let Some(dot) = round_rect_path(dot_x, dot_y, dot_d, dot_d, dot_d * 0.5) {
        fill_path(&mut pixmap, &dot, Color::from_rgba8(ar, ag, ab, 255));
    }

    // 5. Title + subtitle / flat inline volume bar
    let text_x = dot_x + dot_d + dot_gap;
    let text_max_w = (card_w - left_pad - dot_d - dot_gap - badge_gap - pill_w - right_pad)
        .max(72.0 * scale);

    let title_col = if opts.dark {
        TextColor::rgba(242, 244, 248, 255)
    } else {
        TextColor::rgba(15, 23, 42, 255)
    };
    let sub_col = if opts.dark {
        TextColor::rgba(148, 158, 174, 255)
    } else {
        TextColor::rgba(100, 116, 139, 255)
    };

    let (title_fit, _) = truncate_to_width(
        &mut engine.font_system,
        title_text,
        text_max_w,
        title_font,
        Weight::SEMIBOLD,
    );

    if has_vol_bar {
        let ratio = vol_ratio.unwrap_or(0.0).clamp(0.0, 1.0);
        let title_cy = card_y + card_h * 0.33;
        let bar_cy = card_y + card_h * 0.70;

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

        let pct_w =
            measure_single_line(&mut engine.font_system, sub_text, sub_font, Weight::SEMIBOLD);
        let pct_gap = 8.0 * scale;
        let track_w = (text_max_w - pct_w - pct_gap).max(48.0 * scale);
        let track_h = 3.5 * scale;
        let track_y = bar_cy - track_h * 0.5;
        let track_bg = if opts.dark {
            Color::from_rgba8(255, 255, 255, 26)
        } else {
            Color::from_rgba8(15, 23, 42, 20)
        };
        if let Some(track) = round_rect_path(text_x, track_y, track_w, track_h, track_h * 0.5) {
            fill_path(&mut pixmap, &track, track_bg);
        }
        let fill_w = (track_w * ratio).max(if ratio > 0.0 { track_h } else { 0.0 });
        if fill_w > 0.5 {
            let fill_col = Color::from_rgba8(ar, ag, ab, if kind == HudNoticeKind::Muted { 160 } else { 255 });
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
            if kind == HudNoticeKind::Muted { pal.badge_text } else { sub_col },
        );
    } else if has_subtitle {
        let title_cy = card_y + card_h * 0.34;
        let sub_cy = card_y + card_h * 0.70;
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
            card_y + card_h * 0.5,
            title_font,
            Weight::SEMIBOLD,
            title_col,
        );
    }

    // 6. Flat right status tag (no border, centered text)
    if let Some(ref b_fit) = badge_fit {
        let pill_h = 22.0 * scale;
        let pill_x = card_x + card_w - pill_w - right_pad;
        let pill_y = card_y + (card_h - pill_h) * 0.5;
        if let Some(pill) = round_rect_path(pill_x, pill_y, pill_w, pill_h, 6.0 * scale) {
            fill_path(&mut pixmap, &pill, pal.badge_bg);
        }
        let bx = pill_x + (pill_w - badge_text_w) * 0.5;
        let by = pill_y + pill_h * 0.5;
        draw_single_line_text(
            &mut pixmap,
            &mut engine.font_system,
            &mut engine.swash_cache,
            b_fit,
            bx,
            by,
            badge_font,
            Weight::SEMIBOLD,
            pal.badge_text,
        );
    }

    // Convert tiny-skia premultiplied RGBA -> Win32 premultiplied BGRA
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
        pad_x: pad as u32,
        pad_top: pad as u32,
        pad_bottom: pad as u32,
        bgra,
    })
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
        assert!(bmp.width >= 216 && bmp.height >= 52);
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
}
