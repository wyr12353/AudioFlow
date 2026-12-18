use std::io::Cursor;

use cosmic_text::{Attrs, Buffer, Color as TextColor, Family, FontSystem, Metrics, Shaping, SwashCache, Weight};
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Rect, Stroke,
    StrokeDash, Transform,
};

use crate::biquad::{compute_combined_curve, compute_deviation_curve, freq_to_norm_x, sample_freqs};
use crate::eq_fit::CurveOverlayData;
use crate::model::{FilterType, PeqBand};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareCardViewMode {
    Response,
    Deviation,
}

#[derive(Debug, Clone)]
pub struct ShareCardOptions {
    pub device_name: String,
    pub subtitle: String,
    pub preamp_db: f32,
    pub bands: Vec<PeqBand>,
    pub overlay: Option<CurveOverlayData>,
    pub view_mode: ShareCardViewMode,
    pub dark: bool,
}

const GRID_FREQS: &[f64] = &[20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0, 20000.0];
const GRID_DBS: &[f64] = &[12.0, 6.0, 0.0, -6.0, -12.0];

fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color::from_rgba8(r, g, b, a)
}

fn hex_color(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgba8(r, g, b, 255)
}

fn text_rgb(c: Color) -> TextColor {
    let u = c.to_color_u8();
    TextColor::rgba(u.red(), u.green(), u.blue(), u.alpha())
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

fn stroke_path(pixmap: &mut Pixmap, path: &Path, color: Color, width: f32, dash: Option<&[f32]>) {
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

#[derive(Clone, Copy)]
enum HAlign {
    Left,
    Center,
    Right,
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    pixmap: &mut Pixmap,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    text: &str,
    x: f32,
    y: f32,
    font_size: f32,
    weight: Weight,
    mono: bool,
    color: Color,
    align: HAlign,
) {
    let metrics = Metrics::new(font_size, font_size * 1.25);
    let mut buffer = Buffer::new(font_system, metrics);
    buffer.set_size(Some(1500.0), Some(font_size * 2.0));
    let attrs = Attrs::new()
        .family(if mono {
            Family::Monospace
        } else {
            Family::SansSerif
        })
        .weight(weight);
    buffer.set_text(text, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(font_system, false);

    let line_w: f32 = buffer
        .layout_runs()
        .next()
        .map(|run| run.line_w)
        .unwrap_or(0.0);
    let origin_x = match align {
        HAlign::Left => x,
        HAlign::Center => x - line_w * 0.5,
        HAlign::Right => x - line_w,
    };

    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let data = pixmap.data_mut();
    let tc = text_rgb(color);

    buffer.draw(font_system, swash_cache, tc, |gx, gy, w, h, c| {
        if c.a() == 0 || w == 0 || h == 0 {
            return;
        }
        let px = origin_x.round() as i32 + gx;
        let py = y.round() as i32 + gy;
        if px < 0 || py < 0 || px >= pw || py >= ph {
            return;
        }
        let sa = c.a() as f32 / 255.0;
        let sr = c.r() as f32;
        let sg = c.g() as f32;
        let sb = c.b() as f32;
        let idx = ((py * pw + px) * 4) as usize;
        let dr = data[idx] as f32;
        let dg = data[idx + 1] as f32;
        let db = data[idx + 2] as f32;
        let da = data[idx + 3] as f32;

        // tiny-skia Pixmap stores premultiplied RGBA
        let inv = 1.0 - sa;
        data[idx] = (sr * sa + dr * inv).clamp(0.0, 255.0) as u8;
        data[idx + 1] = (sg * sa + dg * inv).clamp(0.0, 255.0) as u8;
        data[idx + 2] = (sb * sa + db * inv).clamp(0.0, 255.0) as u8;
        data[idx + 3] = (sa * 255.0 + da * inv).clamp(0.0, 255.0) as u8;
    });
}

fn filter_type_label(ft: FilterType) -> &'static str {
    match ft {
        FilterType::PK => "PK",
        FilterType::LSQ => "LSQ",
        FilterType::HSQ => "HSQ",
        FilterType::LP => "LP",
        FilterType::HP => "HP",
    }
}

pub fn render_share_card_png(opts: &ShareCardOptions) -> Result<Vec<u8>, String> {
    let active_bands: Vec<&PeqBand> = opts
        .bands
        .iter()
        .filter(|b| {
            b.enabled
                && (matches!(b.filter_type, FilterType::LP | FilterType::HP)
                    || b.gain.abs() >= 0.01)
        })
        .collect();
    let table_bands: Vec<&PeqBand> = if !active_bands.is_empty() {
        active_bands.clone()
    } else {
        opts.bands.iter().take(10).collect()
    };

    let cols = if table_bands.len() > 10 { 2usize } else { 1usize };
    let rows = table_bands.len().div_ceil(cols).max(1);

    let width: u32 = 1600;
    let header_h = 112.0_f32;
    let chart_h = 440.0_f32;
    let table_header_h = 44.0_f32;
    let row_h = 38.0_f32;
    let footer_h = 64.0_f32;
    let height = (header_h + chart_h + 28.0 + table_header_h + (rows as f32) * row_h + footer_h + 36.0)
        .ceil() as u32;

    let mut pixmap =
        Pixmap::new(width, height).ok_or_else(|| "Failed to allocate share card surface".to_string())?;
    let mut font_system = FontSystem::new();
    let mut swash_cache = SwashCache::new();

    let (bg, card, border, grid, grid_zero, text, muted, accent, target_c, raw_c, eqd_c, pill_bg) =
        if opts.dark {
            (
                hex_color(0x13, 0x16, 0x1b),
                hex_color(0x1b, 0x1f, 0x27),
                hex_color(0x2c, 0x33, 0x40),
                hex_color(0x25, 0x2b, 0x36),
                hex_color(0x43, 0x4d, 0x61),
                hex_color(0xee, 0xf2, 0xf7),
                hex_color(0x94, 0xa0, 0xb5),
                hex_color(0x4f, 0x8c, 0xff),
                hex_color(0xf5, 0x9e, 0x0b),
                hex_color(0x64, 0x74, 0x8b),
                hex_color(0x34, 0xd3, 0x99),
                hex_color(0x23, 0x2a, 0x36),
            )
        } else {
            (
                hex_color(0xee, 0xf2, 0xf7),
                hex_color(0xff, 0xff, 0xff),
                hex_color(0xd6, 0xdd, 0xe8),
                hex_color(0xe5, 0xeb, 0xf3),
                hex_color(0x98, 0xa6, 0xbd),
                hex_color(0x14, 0x19, 0x23),
                hex_color(0x5e, 0x6b, 0x82),
                hex_color(0x25, 0x63, 0xeb),
                hex_color(0xd9, 0x77, 0x06),
                hex_color(0x94, 0xa3, 0xb8),
                hex_color(0x05, 0x96, 0x69),
                hex_color(0xed, 0xf2, 0xfb),
            )
        };

    pixmap.fill(bg);

    let w_f = width as f32;
    let h_f = height as f32;
    let pad = 28.0_f32;
    if let Some(p) = round_rect_path(pad, pad, w_f - pad * 2.0, h_f - pad * 2.0, 20.0) {
        fill_path(&mut pixmap, &p, card);
        stroke_path(&mut pixmap, &p, border, 2.0, None);
    }

    let inner_x = pad + 36.0;
    let inner_w = w_f - inner_x * 2.0;

    if let Some(p) = round_rect_path(inner_x, pad + 28.0, 12.0, 46.0, 6.0) {
        fill_path(&mut pixmap, &p, accent);
    }

    draw_text(
        &mut pixmap,
        &mut font_system,
        &mut swash_cache,
        &opts.device_name,
        inner_x + 26.0,
        pad + 24.0,
        30.0,
        Weight::BOLD,
        false,
        text,
        HAlign::Left,
    );

    let sub_text = if let Some(ov) = &opts.overlay {
        let prefix = if opts.view_mode == ShareCardViewMode::Deviation {
            "Deviation vs "
        } else {
            "Target: "
        };
        format!("{}  ·  {}{}", opts.subtitle, prefix, ov.target_label)
    } else {
        opts.subtitle.clone()
    };
    draw_text(
        &mut pixmap,
        &mut font_system,
        &mut swash_cache,
        &sub_text,
        inner_x + 26.0,
        pad + 64.0,
        17.0,
        Weight::MEDIUM,
        false,
        muted,
        HAlign::Left,
    );

    let combined = compute_combined_curve(&opts.bands);
    let dev_stats = opts.overlay.as_ref().map(|ov| {
        compute_deviation_curve(
            &combined.total_db,
            &ov.target_db,
            ov.measured_db.as_deref(),
        )
    });

    let preamp_str = if opts.preamp_db > 0.0 {
        format!("+{:.1}", opts.preamp_db)
    } else {
        format!("{:.1}", opts.preamp_db)
    };
    let badge_text = match &dev_stats {
        Some(ds) => format!(
            "Preamp {preamp_str} dB  ·  RMSE {:.2} dB  ·  {}/{} Bands",
            ds.rmse_db,
            active_bands.len(),
            opts.bands.len()
        ),
        None => format!(
            "Preamp {preamp_str} dB  ·  {}/{} Bands",
            active_bands.len(),
            opts.bands.len()
        ),
    };
    let badge_w = (badge_text.len() as f32 * 10.2 + 36.0).min(inner_w * 0.48);
    if let Some(p) = round_rect_path(inner_x + inner_w - badge_w, pad + 34.0, badge_w, 38.0, 10.0) {
        fill_path(&mut pixmap, &p, pill_bg);
    }
    draw_text(
        &mut pixmap,
        &mut font_system,
        &mut swash_cache,
        &badge_text,
        inner_x + inner_w - badge_w * 0.5,
        pad + 43.0,
        16.0,
        Weight::SEMIBOLD,
        true,
        text,
        HAlign::Center,
    );

    // Chart region
    let chart_x = inner_x;
    let chart_y = pad + header_h;
    let plot_l = chart_x + 58.0;
    let plot_r = chart_x + inner_w - 22.0;
    let plot_t = chart_y + 26.0;
    let plot_b = chart_y + chart_h - 42.0;
    let plot_w = plot_r - plot_l;
    let plot_h = plot_b - plot_t;

    if let Some(p) = round_rect_path(chart_x, chart_y, inner_w, chart_h, 14.0) {
        fill_path(&mut pixmap, &p, bg);
        stroke_path(&mut pixmap, &p, border, 1.5, None);
    }

    let db_range = 12.0_f64;
    let fx = |f: f64| plot_l + (freq_to_norm_x(f) as f32) * plot_w;
    let fy = |db: f64| {
        let clamped = db.clamp(-db_range, db_range);
        plot_t + (((db_range - clamped) / (2.0 * db_range)) as f32) * plot_h
    };

    for &f in GRID_FREQS {
        let x = fx(f);
        let mut pb = PathBuilder::new();
        pb.move_to(x, plot_t);
        pb.line_to(x, plot_b);
        if let Some(p) = pb.finish() {
            stroke_path(&mut pixmap, &p, grid, 1.0, None);
        }
        let label = if f >= 1000.0 {
            format!("{}k", (f / 1000.0) as u32)
        } else {
            format!("{}", f as u32)
        };
        draw_text(
            &mut pixmap,
            &mut font_system,
            &mut swash_cache,
            &label,
            x,
            plot_b + 10.0,
            14.0,
            Weight::MEDIUM,
            true,
            muted,
            HAlign::Center,
        );
    }

    for &db in GRID_DBS {
        let y = fy(db);
        let mut pb = PathBuilder::new();
        pb.move_to(plot_l, y);
        pb.line_to(plot_r, y);
        if let Some(p) = pb.finish() {
            if db == 0.0 {
                stroke_path(&mut pixmap, &p, grid_zero, 1.8, None);
            } else {
                stroke_path(&mut pixmap, &p, grid, 1.0, Some(&[5.0, 5.0]));
            }
        }
        let label = if db > 0.0 {
            format!("+{}", db as i32)
        } else {
            format!("{}", db as i32)
        };
        draw_text(
            &mut pixmap,
            &mut font_system,
            &mut swash_cache,
            &label,
            plot_l - 12.0,
            y - 9.0,
            14.0,
            Weight::MEDIUM,
            true,
            muted,
            HAlign::Right,
        );
    }

    let freqs = sample_freqs();
    let draw_curve = |pixmap: &mut Pixmap, vals: &[f64], color: Color, width: f32, dash: Option<&[f32]>| {
        let mut pb = PathBuilder::new();
        for (i, &f) in freqs.iter().enumerate() {
            let x = fx(f);
            let y = fy(vals.get(i).copied().unwrap_or(0.0));
            if i == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
        if let Some(p) = pb.finish() {
            stroke_path(pixmap, &p, color, width, dash);
        }
    };

    if opts.view_mode == ShareCardViewMode::Deviation {
        if let Some(ds) = &dev_stats {
            let tol_color = if opts.dark {
                rgba(52, 211, 153, 22)
            } else {
                rgba(5, 150, 105, 22)
            };
            if let Some(rect) = Rect::from_xywh(plot_l, fy(1.0), plot_w, fy(-1.0) - fy(1.0)) {
                let mut paint = Paint::default();
                paint.set_color(tol_color);
                pixmap.fill_rect(rect, &paint, Transform::identity(), None);
            }
            draw_curve(&mut pixmap, &ds.deviation_db, eqd_c, 3.2, None);
        }
    } else {
        if let Some(ov) = &opts.overlay {
            if let Some(measured) = &ov.measured_db {
                let mv: Vec<f64> = measured.iter().map(|&v| v as f64).collect();
                draw_curve(&mut pixmap, &mv, raw_c, 2.0, Some(&[6.0, 5.0]));
            }
            let tv: Vec<f64> = ov.target_db.iter().map(|&v| v as f64).collect();
            draw_curve(&mut pixmap, &tv, target_c, 2.2, Some(&[8.0, 4.0]));
        }
        if let Some(eqd) = dev_stats.as_ref().and_then(|d| d.eqd_db.as_deref()) {
            draw_curve(&mut pixmap, eqd, eqd_c, 2.8, None);
        }
        draw_curve(&mut pixmap, &combined.total_db, accent, 3.4, None);

        for b in &active_bands {
            let cx = fx(b.freq as f64);
            let cy = fy(if matches!(b.filter_type, FilterType::LP | FilterType::HP) {
                0.0
            } else {
                b.gain as f64
            });
            if let Some(circle) = PathBuilder::from_circle(cx, cy, 11.0) {
                fill_path(&mut pixmap, &circle, accent);
                stroke_path(&mut pixmap, &circle, card, 2.0, None);
            }
            draw_text(
                &mut pixmap,
                &mut font_system,
                &mut swash_cache,
                &(b.index + 1).to_string(),
                cx,
                cy - 7.5,
                12.0,
                Weight::BOLD,
                true,
                hex_color(0xff, 0xff, 0xff),
                HAlign::Center,
            );
        }
    }

    // Band parameter table
    let table_top = chart_y + chart_h + 28.0;
    let col_w = if cols == 2 {
        (inner_w - 28.0) / 2.0
    } else {
        inner_w
    };

    for c in 0..cols {
        let cx = inner_x + c as f32 * (col_w + 28.0);
        if let Some(p) = round_rect_path(cx, table_top, col_w, table_header_h, 8.0) {
            fill_path(&mut pixmap, &p, pill_bg);
        }
        for (label, dx) in [
            ("#", 18.0),
            ("Type", 74.0),
            ("Frequency", 180.0),
            ("Gain", col_w * 0.58),
            ("Q", col_w * 0.82),
        ] {
            draw_text(
                &mut pixmap,
                &mut font_system,
                &mut swash_cache,
                label,
                cx + dx,
                table_top + 13.0,
                15.0,
                Weight::SEMIBOLD,
                false,
                muted,
                HAlign::Left,
            );
        }
    }

    for (idx, b) in table_bands.iter().enumerate() {
        let c = idx / rows;
        let r = idx % rows;
        let cx = inner_x + c as f32 * (col_w + 28.0);
        let ry = table_top + table_header_h + r as f32 * row_h;

        if r % 2 == 1 {
            if let Some(rect) = Rect::from_xywh(cx, ry, col_w, row_h) {
                let mut paint = Paint::default();
                paint.set_color(if opts.dark {
                    rgba(255, 255, 255, 8)
                } else {
                    rgba(0, 0, 0, 8)
                });
                pixmap.fill_rect(rect, &paint, Transform::identity(), None);
            }
        }

        let row_color = if b.enabled { text } else { muted };
        let gain_color = if b.gain > 0.05 {
            accent
        } else if b.gain < -0.05 {
            target_c
        } else {
            muted
        };
        let gain_str = if b.gain > 0.0 {
            format!("+{:.2} dB", b.gain)
        } else {
            format!("{:.2} dB", b.gain)
        };

        draw_text(
            &mut pixmap,
            &mut font_system,
            &mut swash_cache,
            &format!("{:02}", b.index + 1),
            cx + 18.0,
            ry + 10.0,
            15.5,
            Weight::MEDIUM,
            true,
            row_color,
            HAlign::Left,
        );
        draw_text(
            &mut pixmap,
            &mut font_system,
            &mut swash_cache,
            filter_type_label(b.filter_type),
            cx + 74.0,
            ry + 10.0,
            15.5,
            Weight::MEDIUM,
            true,
            row_color,
            HAlign::Left,
        );
        draw_text(
            &mut pixmap,
            &mut font_system,
            &mut swash_cache,
            &format!("{} Hz", b.freq.round() as u32),
            cx + 180.0,
            ry + 10.0,
            15.5,
            Weight::MEDIUM,
            true,
            row_color,
            HAlign::Left,
        );
        draw_text(
            &mut pixmap,
            &mut font_system,
            &mut swash_cache,
            &gain_str,
            cx + col_w * 0.58,
            ry + 10.0,
            15.5,
            Weight::MEDIUM,
            true,
            gain_color,
            HAlign::Left,
        );
        draw_text(
            &mut pixmap,
            &mut font_system,
            &mut swash_cache,
            &format!("{:.2}", b.q),
            cx + col_w * 0.82,
            ry + 10.0,
            15.5,
            Weight::MEDIUM,
            true,
            row_color,
            HAlign::Left,
        );
    }

    // Footer watermark
    let footer_y = h_f - pad - 34.0;
    draw_text(
        &mut pixmap,
        &mut font_system,
        &mut swash_cache,
        "AudioFlow · Multi-Brand DAC & Parametric EQ Control Center",
        inner_x,
        footer_y,
        14.5,
        Weight::MEDIUM,
        false,
        muted,
        HAlign::Left,
    );
    draw_text(
        &mut pixmap,
        &mut font_system,
        &mut swash_cache,
        &format!("v{}", crate::APP_VERSION),
        inner_x + inner_w,
        footer_y,
        14.5,
        Weight::MEDIUM,
        true,
        muted,
        HAlign::Right,
    );

    // Encode RGBA un-premultiplied PNG
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(Cursor::new(&mut out), width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("PNG header error: {e}"))?;
        let mut rgba_bytes = vec![0u8; (width * height * 4) as usize];
        for (dst, px) in rgba_bytes.as_chunks_mut::<4>().0.iter_mut().zip(pixmap.pixels()) {
            let c = px.demultiply();
            dst[0] = c.red();
            dst[1] = c.green();
            dst[2] = c.blue();
            dst[3] = c.alpha();
        }
        writer
            .write_image_data(&rgba_bytes)
            .map_err(|e| format!("PNG write error: {e}"))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_valid_png_bytes() {
        let opts = ShareCardOptions {
            device_name: "EPZ TP35 Pro".into(),
            subtitle: "10-Band Hardware PEQ".into(),
            preamp_db: -3.0,
            bands: vec![PeqBand {
                index: 0,
                freq: 1000.0,
                gain: 2.5,
                q: 1.41,
                filter_type: FilterType::PK,
                enabled: true,
            }],
            overlay: None,
            view_mode: ShareCardViewMode::Response,
            dark: true,
        };
        let bytes = render_share_card_png(&opts).expect("share card render failed");
        assert!(bytes.len() > 2000);
        assert_eq!(&bytes[0..8], b"\x89PNG\r\n\x1a\n");
    }
}
