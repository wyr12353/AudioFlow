use super::*;
use crate::theme::{FONT_SUB, RADIUS_PILL};
use crate::views::widgets::frosted_surface_box;

const GRID_FREQS: &[f64] = &[
    20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0, 20000.0,
];

pub(super) fn render_peq_canvas(
    app: &AudioFlowApp,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let Some(dev) = app.active_device() else {
        return div().into_any_element();
    };
    let Some(caps) = dev.capabilities.as_ref() else {
        return div().into_any_element();
    };
    let Some(draft) = app.draft_hw.as_ref() else {
        return div().into_any_element();
    };

    let dual_mode = draft.dual_channel_peq && !draft.bands_right.is_empty();
    let edit_right = dual_mode && app.peq_channel_edit == PeqChannelEdit::Right;
    let sample_rate = app.active_sample_rate();
    let shelf_slope = caps.uses_shelf_slope();
    let bands = app.active_peq_bands(draft).to_vec();
    let other_channel_curve = if dual_mode {
        let other = if edit_right {
            &draft.bands
        } else {
            &draft.bands_right
        };
        Some(compute_combined_curve_at(other, sample_rate, shelf_slope).total_db)
    } else {
        None
    };
    let rta_spectrum = if app.rta_enabled {
        Some(app.meter_snapshot.spectrum)
    } else {
        None
    };
    let solo_idx = app.solo_band_idx;
    let selected_idx = app.selected_band_idx.min(bands.len().saturating_sub(1));
    let db_range = caps
        .peq_gain_max
        .abs()
        .max(caps.peq_gain_min.abs())
        .clamp(12.0, 30.0);
    let gain_min = caps.peq_gain_min;
    let gain_max = caps.peq_gain_max;

    let combined = compute_combined_curve_at(&bands, sample_rate, shelf_slope);
    let selected_curve = bands
        .get(selected_idx)
        .map(|band| compute_single_band_curve_at(band, sample_rate, shelf_slope));
    let overlay = app.overlay.clone();
    let view_mode = app.peq_view_mode;
    let dev_stats = overlay.as_ref().map(|ov| {
        compute_deviation_curve(&combined.total_db, &ov.target_db, ov.measured_db.as_deref())
    });

    let sweep_freq = if app.test_tone.is_playing() && app.test_tone_mode == TestToneMode::Sine {
        Some(app.test_tone_freq as f64)
    } else {
        None
    };

    let pal_copy = *pal;
    let bounds_cell = Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
    let bounds_p = Rc::clone(&bounds_cell);
    let y_ticks = [
        db_range,
        db_range * 0.5,
        0.0_f32,
        -db_range * 0.5,
        -db_range,
    ];

    let pad_l = 46.0_f32;
    let pad_r = 20.0_f32;
    let pad_t = 20.0_f32;
    let pad_b = 30.0_f32;
    let canvas_h = 296.0_f32;

    let graph = canvas(
        move |bounds, _, _| {
            bounds_p.set(bounds);
            bounds
        },
        move |bounds, _, window, _| {
            let x0 = f32::from(bounds.origin.x) + pad_l;
            let y0 = f32::from(bounds.origin.y) + pad_t;
            let w = (f32::from(bounds.size.width) - pad_l - pad_r).max(20.0);
            let h = (f32::from(bounds.size.height) - pad_t - pad_b).max(20.0);

            let fx = |f: f64| x0 + (freq_to_norm_x(f) as f32) * w;
            let fy = |db: f64| {
                let c = (db as f32).clamp(-db_range, db_range);
                y0 + ((db_range - c) / (2.0 * db_range)) * h
            };

            let grid_c = pal_copy.chart_grid();
            let zero_c = pal_copy.chart_zero_line();

            // Vertical log grid
            for &f in GRID_FREQS {
                let gx = fx(f);
                let mut pb = PathBuilder::stroke(px(1.0));
                pb.move_to(point(px(gx), px(y0)));
                pb.line_to(point(px(gx), px(y0 + h)));
                if let Ok(p) = pb.build() {
                    window.paint_path(p, grid_c);
                }
            }

            // Horizontal dB grid aligned to y_ticks (+db_range, +half, 0, -half, -db_range)
            for &db in &y_ticks {
                let gy = fy(db as f64);
                let is_zero = db.abs() < 0.01;
                let mut pb = PathBuilder::stroke(px(if is_zero { 1.4 } else { 1.0 }));
                pb.move_to(point(px(x0), px(gy)));
                pb.line_to(point(px(x0 + w), px(gy)));
                if let Ok(p) = pb.build() {
                    window.paint_path(p, if is_zero { zero_c } else { grid_c });
                }
            }

            let freqs = sample_freqs();

            // Optional real-time WASAPI Loopback RTA spectrum background fill (aligned 20 Hz .. 20 kHz)
            if let Some(spec) = rta_spectrum {
                let n = spec.len();
                let bar_w = (w / (n as f32)).max(1.5);
                for (i, &lvl) in spec.iter().enumerate() {
                    if lvl <= 0.008 {
                        continue;
                    }
                    let bh = (lvl * h * 0.92).max(1.5);
                    let bx = x0 + (i as f32) * (w / (n as f32));
                    let by = y0 + h - bh;
                    let rect = Bounds::new(
                        point(px(bx), px(by)),
                        size(px((bar_w - 1.2).max(1.0)), px(bh)),
                    );
                    window.paint_quad(fill(rect, pal_copy.accent.opacity(0.18)));
                }
            }

            let paint_curve = |window: &mut Window, vals: &[f64], color: Hsla, width: f32| {
                let mut pb = PathBuilder::stroke(px(width));
                for (i, &f) in freqs.iter().enumerate() {
                    let pt = point(px(fx(f)), px(fy(vals.get(i).copied().unwrap_or(0.0))));
                    if i == 0 {
                        pb.move_to(pt);
                    } else {
                        pb.line_to(pt);
                    }
                }
                if let Ok(p) = pb.build() {
                    window.paint_path(p, color);
                }
            };

            if view_mode == PeqViewMode::Deviation {
                if let Some(ds) = &dev_stats {
                    let tol_top = fy(1.0);
                    let tol_bot = fy(-1.0);
                    let tol_rect = Bounds::new(
                        point(px(x0), px(tol_top)),
                        size(px(w), px((tol_bot - tol_top).max(1.0))),
                    );
                    window.paint_quad(fill(tol_rect, pal_copy.ok.opacity(0.10)));
                    paint_curve(window, &ds.deviation_db, pal_copy.ok, 2.4);
                }
            } else {
                if let Some(ov) = &overlay {
                    if let Some(measured) = &ov.measured_db {
                        let mv: Vec<f64> = measured.iter().map(|&v| v as f64).collect();
                        paint_curve(window, &mv, pal_copy.text_muted.opacity(0.6), 1.5);
                    }
                    let tv: Vec<f64> = ov.target_db.iter().map(|&v| v as f64).collect();
                    paint_curve(window, &tv, pal_copy.warn, 1.8);
                }
                if let Some(eqd) = dev_stats.as_ref().and_then(|d| d.eqd_db.as_deref()) {
                    paint_curve(window, eqd, pal_copy.ok, 2.0);
                }
                if let Some(sel_c) = &selected_curve {
                    let sel_alpha = if solo_idx == Some(selected_idx) {
                        0.85
                    } else {
                        0.35
                    };
                    paint_curve(window, sel_c, pal_copy.accent.opacity(sel_alpha), 1.8);
                }
                let right_col = pal_copy.channel_right;
                let active_col = if edit_right {
                    right_col
                } else {
                    pal_copy.accent
                };
                if let Some(other_db) = &other_channel_curve {
                    let other_col = if edit_right {
                        pal_copy.accent.opacity(0.45)
                    } else {
                        right_col.opacity(0.45)
                    };
                    paint_curve(window, other_db, other_col, 1.8);
                }
                paint_curve(window, &combined.total_db, active_col, 2.4);
            }

            if let Some(sf) = sweep_freq {
                let sx = fx(sf);
                let mut pb = PathBuilder::stroke(px(2.0));
                pb.move_to(point(px(sx), px(y0)));
                pb.line_to(point(px(sx), px(y0 + h)));
                if let Ok(p) = pb.build() {
                    window.paint_path(p, pal_copy.warn);
                }
            }
        },
    )
    .w_full()
    .h(px(canvas_h));

    // Positioned numbered circular control nodes (Screenshot 2: large crisp 26px circles with numbers!)
    let mut node_overlay = div()
        .absolute()
        .top(px(pad_t))
        .bottom(px(pad_b))
        .left(px(pad_l))
        .right(px(pad_r));

    if view_mode == PeqViewMode::Response {
        for (idx, b) in bands.iter().enumerate() {
            let nx = freq_to_norm_x(b.freq as f64) as f32;
            let bg_val = if matches!(b.filter_type, FilterType::LP | FilterType::HP) {
                0.0
            } else {
                b.gain
            };
            let ny = (db_range - bg_val.clamp(-db_range, db_range)) / (2.0 * db_range);
            let is_sel = idx == selected_idx;
            let sz = if is_sel { 26.0_f32 } else { 22.0_f32 };
            let half = sz * 0.5;
            let fill_c = if is_sel { pal.accent } else { pal.bg_surface };
            let border_c = if !b.enabled {
                pal.text_muted.opacity(0.5)
            } else {
                pal.accent
            };
            let txt_c = if is_sel {
                pal.accent_contrast
            } else if b.enabled {
                pal.text_primary
            } else {
                pal.text_muted
            };

            node_overlay = node_overlay.child(
                div()
                    .absolute()
                    .left(relative(nx))
                    .top(relative(ny))
                    .ml(px(-half))
                    .mt(px(-half))
                    .w(px(sz))
                    .h(px(sz))
                    .rounded(px(half))
                    .bg(fill_c)
                    .border_2()
                    .border_color(border_c)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(txt_c)
                    .child(format!("{}", idx + 1)),
            );
        }
    }

    // Left dB axis labels aligned 1:1 with horizontal grid lines
    let mut y_axis = div()
        .absolute()
        .top(px(pad_t - 7.0))
        .bottom(px(pad_b - 7.0))
        .left(px(8.0))
        .w(px(32.0))
        .flex()
        .flex_col()
        .justify_between()
        .items_end();
    for &db in &y_ticks {
        let label = if db.abs() < 0.01 {
            "0".to_string()
        } else if (db - db.round()).abs() < 0.05 {
            format!("{:+.0}", db.round())
        } else {
            format!("{:+.1}", db)
        };
        y_axis = y_axis.child(div().text_xs().text_color(pal.text_muted).child(label));
    }

    // Bottom log-frequency labels accurately positioned by freq_to_norm_x
    let mut x_axis = div()
        .absolute()
        .bottom(px(6.0))
        .left(px(pad_l))
        .right(px(pad_r))
        .h(px(16.0));
    for &(f, lbl) in &[
        (20.0, "20"),
        (50.0, "50"),
        (100.0, "100"),
        (200.0, "200"),
        (500.0, "500"),
        (1000.0, "1k"),
        (2000.0, "2k"),
        (5000.0, "5k"),
        (10000.0, "10k"),
        (20000.0, "20k"),
    ] {
        let nx = freq_to_norm_x(f) as f32;
        x_axis = x_axis.child(
            div()
                .absolute()
                .left(relative(nx))
                .ml(px(-14.0))
                .w(px(28.0))
                .flex()
                .justify_center()
                .text_xs()
                .text_color(pal.text_muted)
                .child(lbl),
        );
    }

    let entity_down = cx.entity().downgrade();
    let entity_move = cx.entity().downgrade();
    let entity_up = cx.entity().downgrade();
    let entity_up_out = cx.entity().downgrade();
    let b_down = Rc::clone(&bounds_cell);
    let b_move = Rc::clone(&bounds_cell);
    let bands_hit = bands.clone();

    let drag_hud = app.dragging_band_idx.and_then(|d_i| {
        let b = bands.get(d_i)?;
        let gain_str = if matches!(b.filter_type, FilterType::LP | FilterType::HP) {
            filter_label(b.filter_type).to_string()
        } else {
            format!("{:+.1} dB", b.gain)
        };
        Some(
            frosted_surface_box(
                pal,
                RADIUS_PILL,
                pal.popover_bg,
                pal.accent.opacity(0.55),
            )
                .absolute()
                .top(px(12.0))
                .right(px(16.0))
                .px(px(12.0))
                .py(px(6.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .font_family(FONT_MONO)
                .text_size(px(FONT_SUB))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text_primary)
                .child(div().text_color(pal.accent).child(format!("#{}", d_i + 1)))
                .child(format!("{} Hz", b.freq.round() as u32))
                .child("·")
                .child(gain_str)
                .child("·")
                .child(format!("Q {:.2}", b.q)),
        )
    });

    div()
        .id("peq-canvas-container")
        .relative()
        .w_full()
        .h(px(canvas_h))
        .cursor_crosshair()
        .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
            if view_mode != PeqViewMode::Response {
                return;
            }
            let b = b_down.get();
            let x0 = f32::from(b.origin.x) + pad_l;
            let y0 = f32::from(b.origin.y) + pad_t;
            let w = (f32::from(b.size.width) - pad_l - pad_r).max(20.0);
            let h = (f32::from(b.size.height) - pad_t - pad_b).max(20.0);
            let mx = f32::from(ev.position.x);
            let my = f32::from(ev.position.y);

            let mut best: Option<(usize, f32)> = None;
            for (idx, band) in bands_hit.iter().enumerate() {
                let bx = x0 + (freq_to_norm_x(band.freq as f64) as f32) * w;
                let bg = if matches!(band.filter_type, FilterType::LP | FilterType::HP) {
                    0.0
                } else {
                    band.gain
                };
                let by = y0 + ((db_range - bg.clamp(-db_range, db_range)) / (2.0 * db_range)) * h;
                let dist = ((mx - bx).powi(2) + (my - by).powi(2)).sqrt();
                if dist < 24.0 && best.is_none_or(|(_, d)| dist < d) {
                    best = Some((idx, dist));
                }
            }

            if let Some((idx, _)) = best {
                if ev.click_count >= 2 {
                    let _ = entity_down.update(cx, |this, cx| {
                        this.selected_band_idx = idx;
                        this.dragging_band_idx = None;
                        if let Some(mut next) = this.active_peq_bands_cloned() {
                            if let Some(band) = next.get_mut(idx) {
                                band.gain = 0.0;
                                this.update_peq_bands(next, None, true, cx);
                            }
                        }
                    });
                } else {
                    let _ = entity_down.update(cx, |this, cx| {
                        this.selected_band_idx = idx;
                        this.dragging_band_idx = Some(idx);
                        this.record_peq_history();
                        cx.notify();
                    });
                }
            }
        })
        .on_mouse_move(move |ev, _, cx| {
            let b = b_move.get();
            let x0 = f32::from(b.origin.x) + pad_l;
            let y0 = f32::from(b.origin.y) + pad_t;
            let w = (f32::from(b.size.width) - pad_l - pad_r).max(20.0);
            let h = (f32::from(b.size.height) - pad_t - pad_b).max(20.0);
            let nx = ((f32::from(ev.position.x) - x0) / w).clamp(0.0, 1.0) as f64;
            let ny = ((f32::from(ev.position.y) - y0) / h).clamp(0.0, 1.0);
            let new_freq = norm_x_to_freq(nx) as f32;
            let new_gain = (((db_range - ny * 2.0 * db_range) * 10.0).round() / 10.0)
                .clamp(gain_min, gain_max);

            let fine = ev.modifiers.shift;
            let left_held = ev.pressed_button == Some(MouseButton::Left);
            let _ = entity_move.update(cx, |this, cx| {
                let Some(idx) = this.dragging_band_idx else {
                    return;
                };
                if !left_held || this.peq_view_mode != PeqViewMode::Response {
                    this.dragging_band_idx = None;
                    cx.notify();
                    return;
                }
                if let Some(mut next) = this.active_peq_bands_cloned() {
                    if let Some(band) = next.get_mut(idx) {
                        band.enabled = true;
                        if fine {
                            let cur_nx = freq_to_norm_x(band.freq as f64);
                            let blended_nx = (cur_nx + (nx - cur_nx) * 0.25).clamp(0.0, 1.0);
                            band.freq = norm_x_to_freq(blended_nx) as f32;
                            if !matches!(band.filter_type, FilterType::LP | FilterType::HP) {
                                let blended_g = band.gain + (new_gain - band.gain) * 0.25;
                                band.gain =
                                    ((blended_g * 10.0).round() / 10.0).clamp(gain_min, gain_max);
                            }
                        } else {
                            band.freq = new_freq;
                            if !matches!(band.filter_type, FilterType::LP | FilterType::HP) {
                                band.gain = new_gain;
                            }
                        }
                        this.update_peq_bands(next, None, false, cx);
                    }
                }
            });
        })
        .on_mouse_up(MouseButton::Left, move |_, _, cx| {
            let _ = entity_up.update(cx, |this, cx| {
                if this.dragging_band_idx.take().is_some() {
                    cx.notify();
                }
            });
        })
        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
            let _ = entity_up_out.update(cx, |this, cx| {
                if this.dragging_band_idx.take().is_some() {
                    cx.notify();
                }
            });
        })
        .child(graph)
        .child(y_axis)
        .child(x_axis)
        .child(node_overlay)
        .when_some(drag_hud, |el, hud| el.child(hud))
        .into_any_element()
}
