use std::cell::RefCell;

use super::*;
use crate::theme::{contrast_on_color, FONT_MICRO, FONT_NANO, RADIUS_PILL};
use crate::views::widgets::frosted_surface_box;

pub(super) const GRAPH_PAD_L: f32 = 46.0;
pub(super) const GRAPH_PAD_R: f32 = 20.0;
pub(super) const GRAPH_PAD_T: f32 = 20.0;
pub(super) const GRAPH_PAD_B: f32 = 34.0;

#[derive(Clone, Copy)]
struct PeqDragTracker {
    idx: usize,
    history_recorded: bool,
    last_x: f32,
    last_y: f32,
    accum_gain: f32,
}

thread_local! {
    static PEQ_DRAG_TRACKER: RefCell<Option<PeqDragTracker>> = const { RefCell::new(None) };
    static PEQ_WHEEL_PIXEL_ACCUM: RefCell<f32> = const { RefCell::new(0.0) };
}

#[derive(Clone)]
struct PeqNodeDrag;

impl Render for PeqNodeDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

const GRID_FREQS: &[f64] = &[
    20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0, 20000.0,
];

pub(super) fn render_peq_canvas(
    app: &AudioFlowApp,
    pal: &AppPalette,
    viewport_h: f32,
    combined: audioflow_core::biquad::CombinedCurve,
    dev_stats: Option<audioflow_core::biquad::DeviationResult>,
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
    let solo_idx = app.solo_band_idx;
    let selected_idx = app.selected_band_idx.min(bands.len().saturating_sub(1));
    let db_range = caps
        .peq_gain_max
        .abs()
        .max(caps.peq_gain_min.abs())
        .clamp(12.0, 30.0);
    let gain_min = caps.peq_gain_min;
    let gain_max = caps.peq_gain_max;

    let selected_curve = bands
        .get(selected_idx)
        .map(|band| compute_single_band_curve_at(band, sample_rate, shelf_slope));
    let overlay = app.overlay.clone();
    let view_mode = app.peq_view_mode;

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

    let pad_l = GRAPH_PAD_L;
    let pad_r = GRAPH_PAD_R;
    let pad_t = GRAPH_PAD_T;
    let pad_b = GRAPH_PAD_B;
    let canvas_h = (viewport_h * 0.38).clamp(210.0, 296.0);
    let active_channel_col = if edit_right {
        pal.channel_right
    } else {
        pal.accent
    };
    let active_channel_contrast = contrast_on_color(active_channel_col);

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

            // Batch all 10 vertical + 4 non-zero horizontal grid lines into a single stroke path.
            let mut grid_pb = PathBuilder::stroke(px(1.0));
            for &f in GRID_FREQS {
                let gx = fx(f);
                grid_pb.move_to(point(px(gx), px(y0)));
                grid_pb.line_to(point(px(gx), px(y0 + h)));
            }
            for &db in &y_ticks {
                let gy = fy(db as f64);
                if db.abs() < 0.01 {
                    let mut zpb = PathBuilder::stroke(px(1.4));
                    zpb.move_to(point(px(x0), px(gy)));
                    zpb.line_to(point(px(x0 + w), px(gy)));
                    if let Ok(p) = zpb.build() {
                        window.paint_path(p, zero_c);
                    }
                } else {
                    grid_pb.move_to(point(px(x0), px(gy)));
                    grid_pb.line_to(point(px(x0 + w), px(gy)));
                }
            }
            if let Ok(p) = grid_pb.build() {
                window.paint_path(p, grid_c);
            }

            let freqs = sample_freqs();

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

            if view_mode == PeqViewMode::Deviation && dev_stats.is_some() {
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
                        let measured_alpha = if pal_copy.dark { 0.60 } else { 0.75 };
                        paint_curve(
                            window,
                            &mv,
                            pal_copy.text_muted.opacity(measured_alpha),
                            1.5,
                        );
                    }
                    let tv: Vec<f64> = ov.target_db.iter().map(|&v| v as f64).collect();
                    paint_curve(window, &tv, pal_copy.warn, 1.8);
                }
                if let Some(eqd) = dev_stats.as_ref().and_then(|d| d.eqd_db.as_deref()) {
                    paint_curve(window, eqd, pal_copy.ok, 2.0);
                }
                let right_col = pal_copy.channel_right;
                let active_col = if edit_right {
                    right_col
                } else {
                    pal_copy.accent
                };
                if let Some(sel_c) = &selected_curve {
                    let sel_alpha = if solo_idx == Some(selected_idx) {
                        0.85
                    } else if pal_copy.dark {
                        0.38
                    } else {
                        0.50
                    };
                    paint_curve(window, sel_c, active_col.opacity(sel_alpha), 1.8);
                }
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
        // Paint unselected nodes first, then the selected node last so it is never occluded.
        let ordered_indices = (0..bands.len())
            .filter(|&i| i != selected_idx)
            .chain(std::iter::once(selected_idx).filter(|&i| i < bands.len()));
        for idx in ordered_indices {
            let b = &bands[idx];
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
            let fill_c = if is_sel {
                active_channel_col
            } else {
                pal.bg_surface
            };
            let border_c = if !b.enabled {
                pal.text_muted.opacity(0.5)
            } else {
                active_channel_col
            };
            let txt_c = if is_sel {
                active_channel_contrast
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
                    .text_size(px(FONT_NANO))
                    .font_family(FONT_MONO)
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
        .left(px(4.0))
        .w(px(36.0))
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
        y_axis = y_axis.child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(FONT_NANO))
                .text_color(pal.text_muted)
                .whitespace_nowrap()
                .child(label),
        );
    }

    // Bottom log-frequency labels accurately positioned by freq_to_norm_x
    let mut x_axis = div()
        .absolute()
        .bottom(px(5.0))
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
                .font_family(FONT_MONO)
                .text_size(px(FONT_NANO))
                .text_color(pal.text_muted)
                .child(lbl),
        );
    }

    let entity_down = cx.entity().downgrade();
    let entity_rdown = cx.entity().downgrade();
    let entity_wheel = cx.entity().downgrade();
    let entity_drag = cx.entity().downgrade();
    let entity_up = cx.entity().downgrade();
    let entity_up_out = cx.entity().downgrade();
    let b_down = Rc::clone(&bounds_cell);
    let b_rdown = Rc::clone(&bounds_cell);
    let b_wheel = Rc::clone(&bounds_cell);
    let b_drag = Rc::clone(&bounds_cell);
    let bands_hit = bands.clone();
    let bands_rhit = bands.clone();
    let bands_wheel = bands.clone();
    let caps_wheel = caps.clone();
    let supports_custom_bands = caps.uses_soft_eq_peq();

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
                active_channel_col.opacity(0.55),
            )
            .absolute()
            .top(px(12.0))
            .right(px(16.0))
            .min_w(px(214.0))
            .px(px(12.0))
            .py(px(6.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .font_family(FONT_MONO)
            .text_size(px(FONT_MICRO))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(pal.text_primary)
            .child(
                div()
                    .text_color(active_channel_col)
                    .child(format!("#{:02}", d_i + 1)),
            )
            .child(format!("{:>5} Hz", b.freq.round() as u32))
            .child("·")
            .child(format!("{:>8}", gain_str))
            .child("·")
            .child(format!("Q {:.2}", b.q)),
        )
    });

    div()
        .id("peq-canvas-container")
        .relative()
        .w_full()
        .h(px(canvas_h))
        .when(view_mode == PeqViewMode::Response, |el| {
            el.cursor_crosshair()
        })
        .on_scroll(move |ev, window, cx| {
            // Only intercept wheel events when actively adjusting Q on the Response graph;
            // let page scroll pass through when PEQ is locked, busy, or in Deviation view.
            if view_mode != PeqViewMode::Response {
                return;
            }
            let dy = match ev.delta {
                ScrollDelta::Lines(delta) => {
                    PEQ_WHEEL_PIXEL_ACCUM.with(|a| *a.borrow_mut() = 0.0);
                    delta.y
                }
                ScrollDelta::Pixels(delta) => {
                    let px_y = f32::from(delta.y);
                    PEQ_WHEEL_PIXEL_ACCUM.with(|a| {
                        let mut acc = a.borrow_mut();
                        if *acc != 0.0 && acc.signum() != px_y.signum() {
                            *acc = 0.0;
                        }
                        *acc += px_y;
                        const STEP_PX: f32 = 28.0;
                        if acc.abs() >= STEP_PX {
                            let steps = (*acc / STEP_PX).trunc();
                            *acc -= steps * STEP_PX;
                            steps
                        } else {
                            0.0
                        }
                    })
                }
            };
            let b = b_wheel.get();
            let x0 = f32::from(b.origin.x) + pad_l;
            let y0 = f32::from(b.origin.y) + pad_t;
            let w = (f32::from(b.size.width) - pad_l - pad_r).max(20.0);
            let h = (f32::from(b.size.height) - pad_t - pad_b).max(20.0);
            let mx = f32::from(ev.position.x);
            let my = f32::from(ev.position.y);
            let fine = ev.modifiers.shift;

            let mut hovered: Option<(usize, f32)> = None;
            for (idx, band) in bands_wheel.iter().enumerate() {
                let bx = x0 + (freq_to_norm_x(band.freq as f64) as f32) * w;
                let bg = if matches!(band.filter_type, FilterType::LP | FilterType::HP) {
                    0.0
                } else {
                    band.gain
                };
                let by = y0 + ((db_range - bg.clamp(-db_range, db_range)) / (2.0 * db_range)) * h;
                let dist = ((mx - bx).powi(2) + (my - by).powi(2)).sqrt();
                if dist < 28.0 && hovered.is_none_or(|(_, d)| dist < d) {
                    hovered = Some((idx, dist));
                }
            }
            let caps_for_q = caps_wheel.clone();
            let handled = entity_wheel
                .update(cx, |this, cx| {
                    if this.peq_edit_busy() {
                        return false;
                    }
                    if dy.abs() < 0.01 {
                        // Trackpad sub-threshold gesture: swallow scroll over unlocked graph
                        // without committing open inline edits or mutating Q until threshold crosses.
                        return true;
                    }
                    if this.editing_band_cell.is_some() {
                        this.commit_band_cell_edit(false, window, cx);
                    }
                    let Some(mut next) = this.active_peq_bands_cloned() else {
                        return false;
                    };
                    if next.is_empty() {
                        return false;
                    }
                    let target_idx = hovered
                        .map(|(i, _)| i)
                        .unwrap_or_else(|| this.selected_band_idx.min(next.len() - 1));
                    let sel_changed = this.selected_band_idx != target_idx;
                    this.selected_band_idx = target_idx;
                    let Some(band) = next.get_mut(target_idx) else {
                        return true;
                    };
                    let (q_min, q_max) =
                        caps_for_q.q_range_for_band_filter(target_idx, band.filter_type);
                    let prev_q = band.q;
                    let next_q = if fine {
                        let step = if dy > 0.0 { 0.05 } else { -0.05 };
                        ((prev_q + step) * 100.0).round() / 100.0
                    } else {
                        let factor = if dy > 0.0 { 1.08 } else { 1.0 / 1.08 };
                        let scaled = prev_q * factor;
                        let nudged = if (scaled - prev_q).abs() < 0.05 {
                            prev_q + if dy > 0.0 { 0.05 } else { -0.05 }
                        } else {
                            scaled
                        };
                        (nudged * 100.0).round() / 100.0
                    };
                    band.q = next_q.clamp(q_min, q_max);
                    if (band.q - prev_q).abs() > 1e-4 {
                        let now = std::time::Instant::now();
                        let cur_ch = this.peq_channel_edit;
                        let cur_slot = this.ab_slot;
                        let record_hist = this.peq_wheel_last_edit.is_none_or(
                            |(last_idx, last_ch, last_slot, at)| {
                                last_idx != target_idx
                                    || last_ch != cur_ch
                                    || last_slot != cur_slot
                                    || now.duration_since(at)
                                        > std::time::Duration::from_millis(600)
                            },
                        );
                        this.update_peq_bands(next, None, record_hist, cx);
                        this.peq_wheel_last_edit = Some((target_idx, cur_ch, cur_slot, now));
                    } else if sel_changed {
                        cx.notify();
                    }
                    true
                })
                .unwrap_or(false);
            if handled {
                cx.stop_propagation();
            }
        })
        .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
            if view_mode != PeqViewMode::Response {
                return;
            }
            let b = b_rdown.get();
            let x0 = f32::from(b.origin.x) + pad_l;
            let y0 = f32::from(b.origin.y) + pad_t;
            let w = (f32::from(b.size.width) - pad_l - pad_r).max(20.0);
            let h = (f32::from(b.size.height) - pad_t - pad_b).max(20.0);
            let mx = f32::from(ev.position.x);
            let my = f32::from(ev.position.y);

            let mut best: Option<(usize, f32)> = None;
            for (idx, band) in bands_rhit.iter().enumerate() {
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
                cx.stop_propagation();
                let _ = entity_rdown.update(cx, |this, cx| {
                    if this.peq_saving
                        || this.switching_slot
                        || this.peq_toggling_enabled
                        || this.is_peq_locked()
                    {
                        return;
                    }
                    this.close_all_popovers(cx);
                    if this.editing_band_cell.is_some() {
                        this.commit_band_cell_edit(false, window, cx);
                    }
                    this.editing_band_cell = None;
                    this.selected_band_idx = idx;
                    this.band_node_context_menu = Some((
                        idx,
                        (mx + 4.0).max(8.0),
                        (my + 4.0).max(crate::theme::CONTROL_HEIGHT + 4.0),
                    ));
                    cx.notify();
                });
            }
        })
        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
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
                    PEQ_DRAG_TRACKER.with(|slot| *slot.borrow_mut() = None);
                    let _ = entity_down.update(cx, |this, cx| {
                        if this.peq_saving || this.switching_slot || this.peq_toggling_enabled {
                            return;
                        }
                        if this.editing_band_cell.is_some() {
                            this.commit_band_cell_edit(false, window, cx);
                        }
                        this.selected_band_idx = idx;
                        this.dragging_band_idx = None;
                        if let Some(mut next) = this.active_peq_bands_cloned() {
                            if let Some(band) = next.get_mut(idx) {
                                let is_pass =
                                    matches!(band.filter_type, FilterType::LP | FilterType::HP);
                                if !is_pass && band.gain.abs() >= 0.01 {
                                    band.gain = 0.0;
                                    this.update_peq_bands(next, None, true, cx);
                                } else {
                                    cx.notify();
                                }
                            }
                        }
                    });
                } else {
                    let _ = entity_down.update(cx, |this, cx| {
                        if this.peq_saving || this.switching_slot || this.peq_toggling_enabled {
                            return;
                        }
                        if this.editing_band_cell.is_some() {
                            this.commit_band_cell_edit(false, window, cx);
                        }
                        let start_gain = this
                            .active_peq_bands_cloned()
                            .and_then(|bands| bands.get(idx).map(|b| b.gain))
                            .unwrap_or(0.0);
                        this.selected_band_idx = idx;
                        this.dragging_band_idx = Some(idx);
                        PEQ_DRAG_TRACKER.with(|slot| {
                            *slot.borrow_mut() = Some(PeqDragTracker {
                                idx,
                                history_recorded: false,
                                last_x: mx,
                                last_y: my,
                                accum_gain: start_gain,
                            });
                        });
                        cx.notify();
                    });
                }
            } else if ev.click_count >= 2 && mx >= x0 && mx <= x0 + w && my >= y0 && my <= y0 + h {
                // Double-clicking empty plot space adds a band (Soft EQ) or activates
                // the nearest flat/disabled hardware band right at the clicked point.
                let nx = ((mx - x0) / w).clamp(0.0, 1.0) as f64;
                let ny = ((my - y0) / h).clamp(0.0, 1.0);
                let target_freq = (norm_x_to_freq(nx) as f32).round().clamp(20.0, 20_000.0);
                let target_gain = (((db_range - ny * 2.0 * db_range) * 10.0).round() / 10.0)
                    .clamp(gain_min, gain_max);
                let _ = entity_down.update(cx, |this, cx| {
                    if this.peq_saving
                        || this.switching_slot
                        || this.peq_toggling_enabled
                        || this.is_peq_locked()
                    {
                        return;
                    }
                    let Some(mut next) = this.active_peq_bands_cloned() else {
                        return;
                    };
                    this.solo_band_idx = None;
                    this.band_type_menu_idx = None;
                    this.editing_band_cell = None;
                    if supports_custom_bands
                        && next.len() < audioflow_core::soft_eq::MAX_SOFT_EQ_BAND_COUNT
                    {
                        let new_idx = next.len();
                        next.push(PeqBand {
                            index: new_idx as u8,
                            enabled: true,
                            filter_type: FilterType::PK,
                            freq: target_freq,
                            gain: target_gain,
                            q: 1.41,
                        });
                        this.selected_band_idx = new_idx;
                        this.update_peq_bands(next, None, true, cx);
                    } else if let Some(slot_idx) = next
                        .iter()
                        .enumerate()
                        .filter(|(_, b)| {
                            !b.enabled
                                || (!matches!(b.filter_type, FilterType::LP | FilterType::HP)
                                    && b.gain.abs() < 0.05)
                        })
                        .min_by(|(_, a), (_, b)| {
                            let da = (a.freq.max(20.0).ln() - target_freq.ln()).abs();
                            let db = (b.freq.max(20.0).ln() - target_freq.ln()).abs();
                            da.total_cmp(&db)
                        })
                        .map(|(i, _)| i)
                    {
                        if let Some(b) = next.get_mut(slot_idx) {
                            b.enabled = true;
                            b.filter_type = FilterType::PK;
                            b.freq = target_freq;
                            b.gain = target_gain;
                            b.q = 1.41;
                        }
                        this.selected_band_idx = slot_idx;
                        this.update_peq_bands(next, None, true, cx);
                    }
                });
            }
        })
        .on_drag(PeqNodeDrag, |drag, _, _, cx| {
            cx.stop_propagation();
            cx.new(|_| drag.clone())
        })
        .on_drag_move::<PeqNodeDrag>(move |ev, _, cx| {
            let b = b_drag.get();
            let x0 = f32::from(b.origin.x) + pad_l;
            let y0 = f32::from(b.origin.y) + pad_t;
            let w = (f32::from(b.size.width) - pad_l - pad_r).max(20.0);
            let h = (f32::from(b.size.height) - pad_t - pad_b).max(20.0);
            let mx = f32::from(ev.event.position.x);
            let my = f32::from(ev.event.position.y);
            let fine = ev.event.modifiers.shift;

            let mut tracker = PEQ_DRAG_TRACKER.with(|slot| *slot.borrow());
            let Some(mut tr) = tracker.take() else {
                return;
            };
            let dx = mx - tr.last_x;
            let dy = my - tr.last_y;
            if dx.abs() < 0.25 && dy.abs() < 0.25 {
                PEQ_DRAG_TRACKER.with(|slot| *slot.borrow_mut() = Some(tr));
                return;
            }
            tr.last_x = mx;
            tr.last_y = my;

            let mut drag_still_active = false;
            let _ = entity_drag.update(cx, |this, cx| {
                let Some(idx) = this.dragging_band_idx else {
                    return;
                };
                if idx != tr.idx
                    || this.peq_view_mode != PeqViewMode::Response
                    || this.peq_saving
                    || this.switching_slot
                    || this.peq_toggling_enabled
                {
                    this.dragging_band_idx = None;
                    cx.notify();
                    return;
                }
                drag_still_active = true;
                if let Some(mut next) = this.active_peq_bands_cloned() {
                    if let Some(band) = next.get_mut(idx) {
                        let prev_freq = band.freq;
                        let prev_gain = band.gain;
                        let prev_en = band.enabled;
                        band.enabled = true;
                        if fine {
                            // True relative delta scaling (0.2x) with fractional gain
                            // accumulation so slow vertical drags never stall on 0.1 dB rounding.
                            let cur_nx = freq_to_norm_x(band.freq as f64);
                            let next_nx = (cur_nx + (dx / w) as f64 * 0.2).clamp(0.0, 1.0);
                            band.freq = norm_x_to_freq(next_nx) as f32;
                            if !matches!(band.filter_type, FilterType::LP | FilterType::HP) {
                                let delta_db = -(dy / h) * (2.0 * db_range) * 0.2;
                                tr.accum_gain = (tr.accum_gain + delta_db).clamp(gain_min, gain_max);
                                band.gain = ((tr.accum_gain * 10.0).round() / 10.0)
                                    .clamp(gain_min, gain_max);
                            }
                        } else {
                            let nx = ((mx - x0) / w).clamp(0.0, 1.0) as f64;
                            let ny = ((my - y0) / h).clamp(0.0, 1.0);
                            band.freq = norm_x_to_freq(nx) as f32;
                            if !matches!(band.filter_type, FilterType::LP | FilterType::HP) {
                                let raw_gain =
                                    (db_range - ny * 2.0 * db_range).clamp(gain_min, gain_max);
                                tr.accum_gain = raw_gain;
                                band.gain = ((raw_gain * 10.0).round() / 10.0)
                                    .clamp(gain_min, gain_max);
                            }
                        }
                        if (band.freq - prev_freq).abs() > 1e-3
                            || (band.gain - prev_gain).abs() > 1e-3
                            || band.enabled != prev_en
                        {
                            if !tr.history_recorded {
                                this.record_peq_history();
                                tr.history_recorded = true;
                            }
                            this.update_peq_bands(next, None, false, cx);
                        }
                    }
                }
            });
            if drag_still_active {
                PEQ_DRAG_TRACKER.with(|slot| *slot.borrow_mut() = Some(tr));
            } else {
                PEQ_DRAG_TRACKER.with(|slot| *slot.borrow_mut() = None);
            }
        })
        .on_mouse_up(MouseButton::Left, move |_, _, cx| {
            PEQ_DRAG_TRACKER.with(|slot| *slot.borrow_mut() = None);
            let _ = entity_up.update(cx, |this, cx| {
                if this.dragging_band_idx.take().is_some() {
                    cx.notify();
                }
            });
        })
        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
            PEQ_DRAG_TRACKER.with(|slot| *slot.borrow_mut() = None);
            let _ = entity_up_out.update(cx, |this, cx| {
                if this.dragging_band_idx.take().is_some() {
                    cx.notify();
                }
            });
        })
        .child(app.peq_rta_view.clone())
        .child(graph)
        .child(y_axis)
        .child(x_axis)
        .child(node_overlay)
        .when_some(drag_hud, |el, hud| el.child(hud))
        .into_any_element()
}
