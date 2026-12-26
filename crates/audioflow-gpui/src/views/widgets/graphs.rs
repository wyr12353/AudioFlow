use super::*;

struct MiniGraphCache {
    h_lines: Vec<(Path, bool)>,
    v_lines: Vec<Path>,
    area: Option<Path>,
    strokes: [Option<Path>; 3],
    nodes: Vec<(f32, f32)>,
}

thread_local! {
    /// Small map of recently-built miniature PEQ graph geometry (paths are in
    /// plot-local coordinates and painted with a translation, so hover/scroll
    /// frames reuse them without re-running curve math or stroke expansion).
    /// Several entries avoid thrashing when dual-channel graphs alternate.
    static MINI_GRAPH_CACHE: RefCell<HashMap<u64, Rc<MiniGraphCache>>> =
        RefCell::new(HashMap::new());
}

fn mini_graph_key(
    bands: &[PeqBand],
    global_gain_db: f32,
    wide: bool,
    w: f32,
    h: f32,
    sample_rate: f64,
    shelf_slope: bool,
) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bands.len().hash(&mut hasher);
    for b in bands {
        b.enabled.hash(&mut hasher);
        (b.filter_type as u8).hash(&mut hasher);
        b.freq.to_bits().hash(&mut hasher);
        b.gain.to_bits().hash(&mut hasher);
        b.q.to_bits().hash(&mut hasher);
    }
    global_gain_db.to_bits().hash(&mut hasher);
    wide.hash(&mut hasher);
    w.to_bits().hash(&mut hasher);
    h.to_bits().hash(&mut hasher);
    sample_rate.to_bits().hash(&mut hasher);
    shelf_slope.hash(&mut hasher);
    hasher.finish()
}

fn build_mini_graph(
    bands: &[PeqBand],
    global_gain_db: f32,
    wide: bool,
    w: f32,
    h: f32,
    sample_rate: f64,
    shelf_slope: bool,
) -> MiniGraphCache {
    let combined = compute_combined_curve_at(bands, sample_rate, shelf_slope);
    let active_pts: Vec<(f32, f32)> = bands
        .iter()
        .filter(|b| b.enabled && (b.gain.abs() >= 0.05 || b.filter_type != FilterType::PK))
        .map(|b| (freq_to_norm_x(b.freq as f64) as f32, b.gain + global_gain_db))
        .collect();

    let db_to_y = |db: f32| ((12.0 - db.clamp(-12.0, 12.0)) / 24.0) * h;
    let zero_y = db_to_y(0.0);

    let mut h_lines = Vec::new();
    let h_ticks: &[f32] = if wide {
        &[12.0, 6.0, 0.0, -6.0, -12.0]
    } else {
        &[6.0, 0.0, -6.0]
    };
    for &db in h_ticks {
        let gy = db_to_y(db);
        let mut g = PathBuilder::stroke(px(1.0));
        g.move_to(point(px(0.0), px(gy)));
        g.line_to(point(px(w), px(gy)));
        if let Ok(p) = g.build() {
            h_lines.push((p, db == 0.0));
        }
    }

    let mut v_lines = Vec::new();
    let v_freqs: &[f64] = if wide {
        &[
            32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
        ]
    } else {
        &[100.0, 1000.0, 10000.0]
    };
    for &f in v_freqs {
        let gx = (freq_to_norm_x(f) as f32) * w;
        let mut g = PathBuilder::stroke(px(1.0));
        g.move_to(point(px(gx), px(0.0)));
        g.line_to(point(px(gx), px(h)));
        if let Ok(p) = g.build() {
            v_lines.push(p);
        }
    }

    let freqs = sample_freqs();
    let mut area = PathBuilder::fill();
    area.move_to(point(px(0.0), px(zero_y)));
    for (i, &f) in freqs.iter().enumerate() {
        let x = (freq_to_norm_x(f) as f32) * w;
        let db = combined.total_db[i] as f32 + global_gain_db;
        area.line_to(point(px(x), px(db_to_y(db))));
    }
    area.line_to(point(px(w), px(zero_y)));
    area.close();
    let area = area.build().ok();

    let segs = 3;
    let n = freqs.len();
    let stroke_w = if wide { px(2.4) } else { px(2.2) };
    let mut strokes: [Option<Path>; 3] = [None, None, None];
    for (s, stroke_slot) in strokes.iter_mut().enumerate().take(segs) {
        let start = (s * (n - 1)) / segs;
        let end = ((s + 1) * (n - 1)) / segs;
        let mut pb = PathBuilder::stroke(stroke_w);
        for (k, i) in (start..=end).enumerate() {
            let x = (freq_to_norm_x(freqs[i]) as f32) * w;
            let db = combined.total_db[i] as f32 + global_gain_db;
            let pt = point(px(x), px(db_to_y(db)));
            if k == 0 {
                pb.move_to(pt);
            } else {
                pb.line_to(pt);
            }
        }
        if let Ok(p) = pb.build() {
            *stroke_slot = Some(p);
        }
    }

    let nodes = active_pts
        .into_iter()
        .map(|(nx, gain)| (nx * w, db_to_y(gain)))
        .collect();

    MiniGraphCache {
        h_lines,
        v_lines,
        area,
        strokes,
        nodes,
    }
}

/// Live miniature PEQ curve preview matching `PeqMiniPreviewChart` (both compact Bento & wide Immersive modes).
#[allow(clippy::too_many_arguments)]
pub fn peq_mini_curve_canvas_ext(
    bands: Vec<PeqBand>,
    global_gain_db: f32,
    enabled: bool,
    height_px: f32,
    wide: bool,
    shelf_slope: bool,
    sample_rate: f64,
    pal: &AppPalette,
) -> AnyElement {
    let accent = pal.accent;
    let cyan = pal.channel_right;
    let ok = pal.ok;
    let surface_c = pal.bg_surface;
    let zero_color = pal.chart_zero_line();
    let grid_color = pal.chart_grid();

    let pad_l = if wide { 34.0_f32 } else { 12.0 };
    let pad_r = if wide { 16.0_f32 } else { 12.0 };
    let pad_t = if wide { 14.0_f32 } else { 12.0 };
    let pad_b = if wide { 24.0_f32 } else { 12.0 };

    let plot = canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let w = (f32::from(bounds.size.width) - pad_l - pad_r).max(20.0);
            let h = (f32::from(bounds.size.height) - pad_t - pad_b).max(20.0);
            let x0 = f32::from(bounds.origin.x) + pad_l;
            let y0 = f32::from(bounds.origin.y) + pad_t;
            let origin = point(px(x0), px(y0));

            let key = mini_graph_key(&bands, global_gain_db, wide, w, h, sample_rate, shelf_slope);
            let graph = MINI_GRAPH_CACHE.with(|cache| {
                let mut cache = cache.borrow_mut();
                if let Some(cached) = cache.get(&key) {
                    return Rc::clone(cached);
                }
                let built = Rc::new(build_mini_graph(
                    &bands,
                    global_gain_db,
                    wide,
                    w,
                    h,
                    sample_rate,
                    shelf_slope,
                ));
                if cache.len() >= 4 {
                    cache.clear();
                }
                cache.insert(key, Rc::clone(&built));
                built
            });

            for (path, is_zero) in &graph.h_lines {
                window.paint_path_at(
                    path,
                    origin,
                    if *is_zero { zero_color } else { grid_color },
                );
            }
            for path in &graph.v_lines {
                window.paint_path_at(path, origin, grid_color);
            }
            if let Some(path) = &graph.area {
                window.paint_path_at(path, origin, accent.opacity(0.14));
            }
            let stroke_colors = [accent, cyan, ok];
            for (index, path) in graph.strokes.iter().enumerate() {
                if let Some(path) = path {
                    window.paint_path_at(path, origin, stroke_colors[index]);
                }
            }

            // Active band nodes with translucent halo
            let halo_r = if wide { 7.5_f32 } else { 6.0 };
            let dot_r = if wide { 3.6_f32 } else { 3.0 };
            for &(nx, ny) in &graph.nodes {
                let px_x = x0 + nx;
                let px_y = y0 + ny;
                window.paint_quad(
                    fill(
                        Bounds::new(
                            point(px(px_x - halo_r), px(px_y - halo_r)),
                            size(px(halo_r * 2.0), px(halo_r * 2.0)),
                        ),
                        accent.opacity(0.22),
                    )
                    .corner_radii(px(halo_r)),
                );
                window.paint_quad(quad(
                    Bounds::new(
                        point(px(px_x - dot_r), px(px_y - dot_r)),
                        size(px(dot_r * 2.0), px(dot_r * 2.0)),
                    ),
                    px(dot_r),
                    cyan,
                    px(1.2),
                    surface_c,
                    BorderStyle::Solid,
                ));
            }
        },
    )
    .w_full()
    .h(px(height_px));

    let mut container = div()
        .relative()
        .w_full()
        .h(px(height_px))
        .when(!enabled, |el| el.opacity(0.36))
        .child(plot);

    if wide {
        let plot_h = (height_px - pad_t - pad_b).max(20.0);
        for (lbl, frac) in [("+12", 0.0_f32), ("0", 0.5), ("-12", 1.0)] {
            container = container.child(
                div()
                    .absolute()
                    .left(px(4.0))
                    .w(px(24.0))
                    .top(px(pad_t + plot_h * frac - 7.0))
                    .text_right()
                    .text_size(px(FONT_NANO))
                    .text_color(pal.text_muted)
                    .child(lbl),
            );
        }
        let mut x_axis = div()
            .absolute()
            .left(px(pad_l))
            .right(px(pad_r))
            .bottom(px(4.0))
            .h(px(14.0));
        for &(hz, lbl) in &[
            (32.0_f64, "32"),
            (64.0, "64"),
            (125.0, "125"),
            (250.0, "250"),
            (500.0, "500"),
            (1000.0, "1k"),
            (2000.0, "2k"),
            (4000.0, "4k"),
            (8000.0, "8k"),
            (16000.0, "16k"),
        ] {
            let nx = freq_to_norm_x(hz) as f32;
            x_axis = x_axis.child(
                div()
                    .absolute()
                    .left(relative(nx))
                    .ml(px(-14.0))
                    .w(px(28.0))
                    .text_center()
                    .text_size(px(FONT_NANO))
                    .text_color(pal.text_muted)
                    .child(lbl),
            );
        }
        container = container.child(x_axis);
    }

    container.into_any_element()
}

fn sinc(x: f32) -> f32 {
    if x.abs() < 1e-5 {
        return 1.0;
    }
    let px = PI * x;
    px.sin() / px
}

fn sample_filter_impulse(filter: DacFilter, sample: f32) -> f32 {
    match filter {
        DacFilter::FastLL => {
            let t0 = 42.0;
            if sample <= t0 {
                return 0.0;
            }
            let s = sample - t0;
            let onset = 1.0 - (-(s / 11.0).powi(2)).exp();
            1.38 * onset * (2.0 * PI * s / 34.0).sin() * (-s / 64.0).exp()
        }
        DacFilter::FastPC => {
            let d = sample - 220.0;
            0.98 * sinc(d / 16.0) * (-(d / 110.0).powi(2)).exp()
        }
        DacFilter::SlowLL => {
            let t0 = 42.0;
            if sample <= t0 {
                return 0.0;
            }
            let s = sample - t0;
            let onset = 1.0 - (-(s / 11.0).powi(2)).exp();
            1.72 * onset * (2.0 * PI * s / 36.0).sin() * (-s / 24.0).exp()
        }
        DacFilter::SlowPC => {
            let d = sample - 220.0;
            0.98 * sinc(d / 16.0) * (-(d / 36.0).powi(2)).exp()
        }
        DacFilter::NonOS => {
            let d = sample - 230.0;
            0.92 * (-(d / 34.0).powi(2)).exp() - 0.05 * (-((d - 64.0) / 24.0).powi(2)).exp()
        }
    }
}

/// Exact port of `DeviceBentoDashboard.tsx` time-domain DAC impulse response oscilloscope
/// with smooth 280ms point-by-point curve morphing between filters (`transition: d 280ms var(--ease-out)`).
pub fn dac_filter_impulse_canvas_morph(
    prev_filter: DacFilter,
    cur_filter: DacFilter,
    morph_t: f32,
    pal: &AppPalette,
) -> AnyElement {
    let curve_color = pal.accent;
    let fill_color = pal.accent.opacity(0.18);
    let zero_color = pal.chart_zero_line();
    let grid_color = pal.chart_grid();
    let chart_h = 138.0_f32;
    let pad_l = 30.0_f32;
    let pad_r = 12.0_f32;
    let pad_t = 10.0_f32;
    let pad_b = 20.0_f32;
    let t_clamped = morph_t.clamp(0.0, 1.0);

    let plot = canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let w = (f32::from(bounds.size.width) - pad_l - pad_r).max(16.0);
            let h = (f32::from(bounds.size.height) - pad_t - pad_b).max(16.0);
            let x0 = f32::from(bounds.origin.x) + pad_l;
            let y0 = f32::from(bounds.origin.y) + pad_t;

            let val_to_y = |v: f32| {
                let norm = (v - (-0.8)) / (1.2 - (-0.8));
                y0 + (1.0 - norm) * h
            };
            let zero_y = val_to_y(0.0);

            // Batch all non-zero horizontal grid lines and all 5 vertical dashed lines into ONE path
            // (replaces ~90 separate PathBuilder::stroke tessellations per frame).
            let mut grid_pb = PathBuilder::stroke(px(1.0));
            for tick in [1.2_f32, 0.8, 0.4, 0.0, -0.4, -0.8] {
                let ty = val_to_y(tick);
                if tick == 0.0 {
                    let mut g = PathBuilder::stroke(px(1.0));
                    g.move_to(point(px(x0), px(ty)));
                    g.line_to(point(px(x0 + w), px(ty)));
                    if let Ok(p) = g.build() {
                        window.paint_path(p, zero_color);
                    }
                } else {
                    grid_pb.move_to(point(px(x0), px(ty)));
                    grid_pb.line_to(point(px(x0 + w), px(ty)));
                }
            }
            for step in 1..6 {
                let gx = x0 + (step as f32 / 6.0) * w;
                let mut y_cur = y0;
                while y_cur < y0 + h {
                    let y_end = (y_cur + 3.0).min(y0 + h);
                    grid_pb.move_to(point(px(gx), px(y_cur)));
                    grid_pb.line_to(point(px(gx), px(y_end)));
                    y_cur += 7.0;
                }
            }
            if let Ok(p) = grid_pb.build() {
                window.paint_path(p, grid_color);
            }

            const N: usize = 160;
            let exact = (t_clamped - 1.0).abs() < 1e-4 || prev_filter == cur_filter;
            let mut pts = [point(px(0.0), px(0.0)); N];
            for (i, slot) in pts.iter_mut().enumerate() {
                let frac = i as f32 / (N - 1) as f32;
                let s = frac * 600.0;
                let v = if exact {
                    sample_filter_impulse(cur_filter, s)
                } else {
                    lerp_f32(
                        sample_filter_impulse(prev_filter, s),
                        sample_filter_impulse(cur_filter, s),
                        t_clamped,
                    )
                };
                *slot = point(px(x0 + frac * w), px(val_to_y(v)));
            }

            let mut area = PathBuilder::fill();
            area.move_to(point(px(x0), px(zero_y)));
            for &pt in &pts {
                area.line_to(pt);
            }
            area.line_to(point(px(x0 + w), px(zero_y)));
            area.close();
            if let Ok(p) = area.build() {
                window.paint_path(p, fill_color);
            }

            let mut pb = PathBuilder::stroke(px(2.2));
            for (i, &pt) in pts.iter().enumerate() {
                if i == 0 {
                    pb.move_to(pt);
                } else {
                    pb.line_to(pt);
                }
            }
            if let Ok(p) = pb.build() {
                window.paint_path(p, curve_color);
            }
        },
    )
    .w_full()
    .h(px(chart_h));

    let plot_h = chart_h - pad_t - pad_b;
    let mut wrap = div().relative().w_full().h(px(chart_h)).child(plot);

    for (val, lbl) in [
        (1.2_f32, "1.2"),
        (0.8, "0.8"),
        (0.4, "0.4"),
        (0.0, "0"),
        (-0.4, "-0.4"),
        (-0.8, "-0.8"),
    ] {
        let norm = (val - (-0.8)) / 2.0;
        let y = pad_t + (1.0 - norm) * plot_h;
        wrap = wrap.child(
            div()
                .absolute()
                .left(px(2.0))
                .w(px(24.0))
                .top(px(y - 6.5))
                .text_right()
                .text_size(px(FONT_NANO))
                .text_color(pal.text_muted)
                .child(lbl),
        );
    }

    let mut x_axis = div()
        .absolute()
        .left(px(pad_l))
        .right(px(pad_r))
        .bottom(px(3.0))
        .h(px(13.0));
    for (idx, lbl) in ["0", "100", "200", "300", "400", "500", "600"]
        .iter()
        .enumerate()
    {
        let frac = idx as f32 / 6.0;
        let label_el = if idx == 0 {
            div().absolute().left(px(0.0)).text_left()
        } else if idx == 6 {
            div().absolute().right(px(0.0)).text_right()
        } else {
            div()
                .absolute()
                .left(relative(frac))
                .ml(px(-14.0))
                .w(px(28.0))
                .text_center()
        };
        x_axis = x_axis.child(
            label_el
                .text_size(px(FONT_NANO))
                .text_color(pal.text_muted)
                .child(*lbl),
        );
    }
    wrap.child(x_axis).into_any_element()
}

/// Exact `.volume-arc-gauge` (60x60px, r=24, strokeWidth=4.5, 240° sweep 150°..390°)
/// with smooth 180ms animated arc sweep.
pub fn volume_arc_canvas(
    animated_percent: f32,
    display_percent: i32,
    muted: bool,
    pal: &AppPalette,
) -> AnyElement {
    let track_color = pal.bg_elevated;
    let active_color = if muted { pal.text_muted } else { pal.accent };
    let pct = animated_percent.clamp(0.0, 100.0);

    let arc = canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
            let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;
            let r = (f32::from(bounds.size.width).min(f32::from(bounds.size.height)) * 0.5 - 6.0)
                .max(8.0);
            let start_deg = 150.0_f32;
            let sweep_deg = 240.0_f32;

            let paint_arc = |window: &mut Window, end_frac: f32, color: Hsla| {
                let stroke_w = 4.5_f32;
                let cap_r = stroke_w * 0.5;
                let steps = ((end_frac * 64.0).ceil() as usize).max(2);
                let mut pb = PathBuilder::stroke(px(stroke_w));
                for i in 0..=steps {
                    let frac = (i as f32 / steps as f32) * end_frac;
                    let rad = (start_deg + sweep_deg * frac).to_radians();
                    let pt = point(px(cx + r * rad.cos()), px(cy + r * rad.sin()));
                    if i == 0 {
                        pb.move_to(pt);
                    } else {
                        pb.line_to(pt);
                    }
                }
                if let Ok(p) = pb.build() {
                    window.paint_path(p, color);
                }
                // Rounded semicircular end-caps matching SVG `stroke-linecap="round"`
                for cap_deg in [start_deg, start_deg + sweep_deg * end_frac] {
                    let rad = cap_deg.to_radians();
                    let cap_x = cx + r * rad.cos();
                    let cap_y = cy + r * rad.sin();
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(px(cap_x - cap_r), px(cap_y - cap_r)),
                                size(px(stroke_w), px(stroke_w)),
                            ),
                            color,
                        )
                        .corner_radii(px(cap_r)),
                    );
                }
            };

            paint_arc(window, 1.0, track_color);
            if !muted && pct > 0.5 {
                paint_arc(window, pct / 100.0, active_color);
            }
        },
    )
    .w(px(60.0))
    .h(px(60.0));

    div()
        .relative()
        .w(px(60.0))
        .h(px(60.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(arc)
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(FONT_CAPTION))
                .font_family(FONT_MONO)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if muted {
                    pal.text_muted
                } else {
                    pal.text_primary
                })
                .child(if muted {
                    "—".to_string()
                } else {
                    format!("{display_percent}%")
                }),
        )
        .into_any_element()
}
