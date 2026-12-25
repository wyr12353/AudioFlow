//! Shared `tiny-skia` + `cosmic-text` rendering primitives used by both `hud_render`
//! and `share_card`. Keeping a single cached `FontSystem` + `SwashCache` avoids
//! re-scanning Windows system fonts (150–400 ms) on every share-card export.

use std::sync::{Mutex, OnceLock};

use cosmic_text::{Buffer, Color as TextColor, FontSystem, SwashCache};
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, PremultipliedColorU8,
    Stroke, StrokeDash, Transform,
};

pub(crate) struct TextEngine {
    pub(crate) font_system: FontSystem,
    pub(crate) swash_cache: SwashCache,
}

pub(crate) fn text_engine() -> &'static Mutex<TextEngine> {
    static ENGINE: OnceLock<Mutex<TextEngine>> = OnceLock::new();
    ENGINE.get_or_init(|| {
        Mutex::new(TextEngine {
            font_system: FontSystem::new(),
            swash_cache: SwashCache::new(),
        })
    })
}

pub(crate) fn round_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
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

pub(crate) fn fill_path(pixmap: &mut Pixmap, path: &Path, color: Color) {
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    pixmap.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
}

pub(crate) fn stroke_path(pixmap: &mut Pixmap, path: &Path, color: Color, width: f32) {
    stroke_path_styled(pixmap, path, color, width, None);
}

pub(crate) fn stroke_path_styled(
    pixmap: &mut Pixmap,
    path: &Path,
    color: Color,
    width: f32,
    dash: Option<&[f32]>,
) {
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    let mut stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    if let Some(d) = dash {
        stroke.dash = StrokeDash::new(d.to_vec(), 0.0);
    }
    pixmap.stroke_path(path, &paint, &stroke, Transform::identity(), None);
}

/// Blits a shaped `cosmic_text::Buffer` into a premultiplied-RGBA `tiny_skia::Pixmap`,
/// honoring multi-pixel glyph spans (`w > 1` / `h > 1`) and preserving the `r, g, b <= a`
/// premultiplied invariant.
pub(crate) fn blit_text_buffer(
    pixmap: &mut Pixmap,
    buffer: &mut Buffer,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    x_origin: i32,
    y_origin: i32,
    color: TextColor,
) {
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
