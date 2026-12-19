//! Offscreen premultiplied-BGRA floating HUD renderer powered by `tiny-skia` + `cosmic-text`.
//!
//! Produces crisp, anti-aliased, per-pixel transparent rounded pill notifications ready for
//! Win32 `UpdateLayeredWindow` without pulling any extra graphics crate.

use cosmic_text::{
    Attrs, Buffer, Color as TextColor, Family, FontSystem, Metrics, Shaping, SwashCache, Weight,
};
use tiny_skia::{Color, FillRule, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

#[derive(Debug, Clone)]
pub struct HudRenderOptions {
    pub title: String,
    pub subtitle: String,
    pub badge: Option<String>,
    pub dark: bool,
    pub dpi_scale: f32,
}

#[derive(Debug, Clone)]
pub struct HudBitmap {
    pub width: u32,
    pub height: u32,
    /// Premultiplied BGRA bytes (4 bytes per pixel, top-down) suitable for Win32 DIB / `UpdateLayeredWindow`.
    pub bgra: Vec<u8>,
}

fn round_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w * 0.5).min(h * 0.5);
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

#[allow(clippy::too_many_arguments)]
fn draw_text(
    pixmap: &mut Pixmap,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    text: &str,
    x: f32,
    y: f32,
    max_width: f32,
    font_size: f32,
    weight: Weight,
    color: TextColor,
) {
    let mut buffer = Buffer::new(font_system, Metrics::new(font_size, font_size * 1.28));
    buffer.set_size(Some(max_width.max(20.0)), Some(font_size * 1.6));
    let attrs = Attrs::new().family(Family::SansSerif).weight(weight);
    buffer.set_text(text, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(font_system, false);

    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let pixels = pixmap.pixels_mut();

    buffer.draw(font_system, swash_cache, color, |gx, gy, _w, _h, col| {
        let px = gx + x.round() as i32;
        let py = gy + y.round() as i32;
        if px < 0 || py < 0 || px >= pw || py >= ph {
            return;
        }
        let a = col.a();
        if a == 0 {
            return;
        }
        let idx = (py as usize) * (pw as usize) + (px as usize);
        let dst = pixels[idx];
        let sa = a as f32 / 255.0;
        let inv = 1.0 - sa;
        let out_r = (col.r() as f32 * sa + dst.red() as f32 * inv).round().clamp(0.0, 255.0) as u8;
        let out_g = (col.g() as f32 * sa + dst.green() as f32 * inv).round().clamp(0.0, 255.0) as u8;
        let out_b = (col.b() as f32 * sa + dst.blue() as f32 * inv).round().clamp(0.0, 255.0) as u8;
        let out_a = (a as f32 + dst.alpha() as f32 * inv).round().clamp(0.0, 255.0) as u8;
        if let Some(pm) = tiny_skia::PremultipliedColorU8::from_rgba(
            out_r.min(out_a),
            out_g.min(out_a),
            out_b.min(out_a),
            out_a,
        ) {
            pixels[idx] = pm;
        }
    });
}

/// Renders the floating HUD pill into a premultiplied BGRA bitmap.
pub fn render_hud_bitmap(opts: &HudRenderOptions) -> Option<HudBitmap> {
    let scale = opts.dpi_scale.clamp(1.0, 2.5);
    let pad = 10.0 * scale;
    let card_w = 376.0 * scale;
    let card_h = if opts.subtitle.trim().is_empty() {
        56.0 * scale
    } else {
        70.0 * scale
    };
    let width = (card_w + pad * 2.0).ceil() as u32;
    let height = (card_h + pad * 2.0).ceil() as u32;
    let mut pixmap = Pixmap::new(width, height)?;

    // Soft outer drop shadow (3 layered rounded rects)
    let shadow_alpha = if opts.dark { [14u8, 24, 34] } else { [8u8, 14, 22] };
    for (step, alpha) in shadow_alpha.iter().enumerate() {
        let spread = (3 - step) as f32 * 2.2 * scale;
        let y_off = (3 - step) as f32 * 1.4 * scale;
        if let Some(p) = round_rect_path(
            pad - spread * 0.5,
            pad + y_off,
            card_w + spread,
            card_h + spread * 0.4,
            16.0 * scale,
        ) {
            fill_path(&mut pixmap, &p, Color::from_rgba8(0, 0, 0, *alpha));
        }
    }

    let bg = if opts.dark {
        Color::from_rgba8(22, 24, 31, 236)
    } else {
        Color::from_rgba8(252, 253, 255, 242)
    };
    let border = if opts.dark {
        Color::from_rgba8(255, 255, 255, 34)
    } else {
        Color::from_rgba8(15, 23, 42, 28)
    };
    let accent = Color::from_rgba8(0, 122, 255, 255);
    let title_col = if opts.dark {
        TextColor::rgba(244, 246, 250, 255)
    } else {
        TextColor::rgba(17, 24, 39, 255)
    };
    let sub_col = if opts.dark {
        TextColor::rgba(156, 163, 175, 255)
    } else {
        TextColor::rgba(75, 85, 99, 255)
    };

    if let Some(card) = round_rect_path(pad, pad, card_w, card_h, 15.0 * scale) {
        fill_path(&mut pixmap, &card, bg);
        stroke_path(&mut pixmap, &card, border, 1.0 * scale);
    }

    // Left accent vertical capsule
    if let Some(bar) = round_rect_path(
        pad + 12.0 * scale,
        pad + 13.0 * scale,
        4.0 * scale,
        card_h - 26.0 * scale,
        2.0 * scale,
    ) {
        fill_path(&mut pixmap, &bar, accent);
    }

    let mut font_system = FontSystem::new();
    let mut swash_cache = SwashCache::new();

    let badge_reserve = if let Some(ref b) = opts.badge {
        let chars = b.chars().count().clamp(2, 16) as f32;
        (chars * 8.2 + 24.0) * scale
    } else {
        0.0
    };

    let text_x = pad + 26.0 * scale;
    let text_max_w = (card_w - 42.0 * scale - badge_reserve).max(100.0 * scale);
    if opts.subtitle.trim().is_empty() {
        draw_text(
            &mut pixmap,
            &mut font_system,
            &mut swash_cache,
            &opts.title,
            text_x,
            pad + 18.0 * scale,
            text_max_w,
            15.0 * scale,
            Weight::SEMIBOLD,
            title_col,
        );
    } else {
        draw_text(
            &mut pixmap,
            &mut font_system,
            &mut swash_cache,
            &opts.title,
            text_x,
            pad + 14.0 * scale,
            text_max_w,
            14.5 * scale,
            Weight::SEMIBOLD,
            title_col,
        );
        draw_text(
            &mut pixmap,
            &mut font_system,
            &mut swash_cache,
            &opts.subtitle,
            text_x,
            pad + 37.0 * scale,
            text_max_w,
            12.2 * scale,
            Weight::NORMAL,
            sub_col,
        );
    }

    if let Some(ref badge) = opts.badge {
        if !badge.trim().is_empty() {
            let pill_w = (badge_reserve - 10.0 * scale).max(46.0 * scale);
            let pill_h = 24.0 * scale;
            let pill_x = pad + card_w - pill_w - 14.0 * scale;
            let pill_y = pad + (card_h - pill_h) * 0.5;
            let pill_bg = if opts.dark {
                Color::from_rgba8(0, 122, 255, 52)
            } else {
                Color::from_rgba8(0, 122, 255, 30)
            };
            if let Some(pill) = round_rect_path(pill_x, pill_y, pill_w, pill_h, pill_h * 0.5) {
                fill_path(&mut pixmap, &pill, pill_bg);
            }
            let badge_col = if opts.dark {
                TextColor::rgba(110, 185, 255, 255)
            } else {
                TextColor::rgba(0, 102, 224, 255)
            };
            draw_text(
                &mut pixmap,
                &mut font_system,
                &mut swash_cache,
                badge,
                pill_x + 10.0 * scale,
                pill_y + 4.5 * scale,
                pill_w - 16.0 * scale,
                11.5 * scale,
                Weight::SEMIBOLD,
                badge_col,
            );
        }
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
            dark: true,
            dpi_scale: 1.0,
        })
        .expect("HUD bitmap should render");
        assert!(bmp.width > 350 && bmp.height > 60);
        assert_eq!(bmp.bgra.len(), (bmp.width * bmp.height * 4) as usize);
        // Verify premultiplied invariant (B,G,R <= A) for UpdateLayeredWindow
        for chunk in bmp.bgra.as_chunks::<4>().0 {
            assert!(chunk[0] <= chunk[3] && chunk[1] <= chunk[3] && chunk[2] <= chunk[3]);
        }
    }
}
