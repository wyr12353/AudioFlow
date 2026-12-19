use std::rc::Rc;

use audioflow_core::biquad::{
    compute_combined_curve, compute_deviation_curve, compute_single_band_curve, freq_to_norm_x,
    global_gain_range, norm_x_to_freq, sample_freqs,
};
use audioflow_core::model::{FilterType, PeqBand};
use audioflow_core::test_tone::TestToneMode;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::app::{AbSlot, ActivePage, AudioFlowApp, AutoEqModalMode, BandCellField, PeqViewMode};
use crate::i18n::t;
use crate::theme::{AppPalette, FONT_MONO, FONT_SECTION};
use crate::views::dashboard_immersive::{device_meta_line, device_scheme_badge};
use crate::views::widgets::{
    action_btn, animated_pill_segmented, animated_toggle_switch, card_box, check_box,
    frosted_popover_box, interactive_slider, interactive_slider_opts, lucide_icon, pill,
    pill_with_icon, segmented_container, segmented_option,
};

const GRID_FREQS: &[f64] = &[
    20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0, 20000.0,
];

fn filter_label(ft: FilterType) -> &'static str {
    match ft {
        FilterType::PK => "PK",
        FilterType::LSQ => "LSQ",
        FilterType::HSQ => "HSQ",
        FilterType::LP => "LP",
        FilterType::HP => "HP",
    }
}

fn target_preset_label(id: &str, lang: &str) -> String {
    match id {
        "harman_ie_2019" => t(lang, "targetHarmanIe"),
        "harman_oe_2018" => t(lang, "targetHarmanOe"),
        "ief_neutral_2023" => t(lang, "targetIefNeutral"),
        "flat" => t(lang, "targetFlat"),
        "custom" => t(lang, "targetCustomLoaded"),
        _ => t(lang, "targetNone"),
    }
}

fn toolbar_ghost_btn(
    id: impl Into<ElementId>,
    icon: Option<IconName>,
    label: Option<SharedString>,
    active: bool,
    pal: &AppPalette,
) -> Stateful<Div> {
    let icon_only = label.is_none();
    let bg = if active { pal.accent } else { pal.bg_elevated };
    let hover = if active {
        pal.accent_hover
    } else {
        pal.bg_elevated_hover
    };
    let border_hover = pal.border_strong;
    let fg = if active {
        pal.accent_contrast
    } else {
        pal.text_primary
    };
    div()
        .id(id)
        .cursor_pointer()
        .h(px(36.0))
        .px(px(if icon_only { 9.0 } else { 13.0 }))
        .rounded(px(10.0))
        .bg(bg)
        .hover(move |s| s.bg(hover).border_color(border_hover))
        .border_1()
        .border_color(if active {
            transparent_black()
        } else {
            pal.border_subtle
        })
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .text_size(px(14.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .when_some(icon, |el, ic| el.child(lucide_icon(ic, 14.0, fg)))
        .when_some(label, |el, txt| el.child(txt))
}

fn subtle_tool_btn(
    id: impl Into<ElementId>,
    icon: Option<IconName>,
    label: SharedString,
    active: bool,
    pal: &AppPalette,
) -> Stateful<Div> {
    let bg = if active {
        pal.accent
    } else {
        transparent_black()
    };
    let hover = if active {
        pal.accent_hover
    } else {
        pal.bg_surface_hover
    };
    let fg = if active {
        pal.accent_contrast
    } else {
        pal.text_secondary
    };
    let fg_hover = if active {
        pal.accent_contrast
    } else {
        pal.text_primary
    };
    div()
        .id(id)
        .cursor_pointer()
        .h(px(30.0))
        .px(px(10.0))
        .rounded(px(10.0))
        .bg(bg)
        .hover(move |s| s.bg(hover).text_color(fg_hover))
        .border_1()
        .border_color(if active {
            transparent_black()
        } else {
            pal.border_subtle
        })
        .flex()
        .items_center()
        .gap(px(5.0))
        .text_size(px(13.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .when_some(icon, |el, ic| el.child(lucide_icon(ic, 13.0, fg)))
        .child(label)
}

fn render_peq_canvas(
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

    let bands = draft.bands.clone();
    let selected_idx = app.selected_band_idx.min(bands.len().saturating_sub(1));
    let db_range = caps
        .peq_gain_max
        .abs()
        .max(caps.peq_gain_min.abs())
        .clamp(12.0, 30.0);
    let q_max = caps.peq_q_max.unwrap_or(10.0);
    let gain_min = caps.peq_gain_min;
    let gain_max = caps.peq_gain_max;

    let combined = compute_combined_curve(&bands);
    let selected_curve = bands.get(selected_idx).map(compute_single_band_curve);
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
    let drag_idx = Rc::new(std::cell::Cell::new(None::<usize>));
    let bounds_p = Rc::clone(&bounds_cell);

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

            // Horizontal dB grid (+12, +6, 0, -6, -12)
            let db_step = if db_range > 18.0 { 10.0 } else { 6.0 };
            let mut db = -db_range;
            while db <= db_range + 0.01 {
                let gy = fy(db as f64);
                let is_zero = db.abs() < 0.1;
                let mut pb = PathBuilder::stroke(px(if is_zero { 1.4 } else { 1.0 }));
                pb.move_to(point(px(x0), px(gy)));
                pb.line_to(point(px(x0 + w), px(gy)));
                if let Ok(p) = pb.build() {
                    window.paint_path(p, if is_zero { zero_c } else { grid_c });
                }
                db += db_step;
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
                    paint_curve(window, sel_c, pal_copy.accent.opacity(0.35), 1.6);
                }
                paint_curve(window, &combined.total_db, pal_copy.accent, 2.4);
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
                rgb(0xffffff).into()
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

    // Left dB axis labels
    let y_ticks: Vec<i32> = if db_range > 18.0 {
        vec![30, 15, 0, -15, -30]
    } else {
        vec![12, 6, 0, -6, -12]
    };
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
    for db in y_ticks {
        let label = if db > 0 {
            format!("+{db}")
        } else {
            format!("{db}")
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
    let entity_scroll = cx.entity().downgrade();
    let b_down = Rc::clone(&bounds_cell);
    let d_down = Rc::clone(&drag_idx);
    let b_move = Rc::clone(&bounds_cell);
    let d_move = Rc::clone(&drag_idx);
    let d_up = Rc::clone(&drag_idx);
    let d_up_out = Rc::clone(&drag_idx);
    let bands_hit = bands.clone();

    let drag_hud = app.dragging_band_idx.and_then(|d_i| {
        let b = bands.get(d_i)?;
        let gain_str = if matches!(b.filter_type, FilterType::LP | FilterType::HP) {
            filter_label(b.filter_type).to_string()
        } else {
            format!("{:+.1} dB", b.gain)
        };
        Some(
            div()
                .absolute()
                .top(px(12.0))
                .right(px(16.0))
                .px(px(12.0))
                .py(px(6.0))
                .rounded(px(999.0))
                .bg(pal.popover_bg)
                .border_1()
                .border_color(pal.accent.opacity(0.55))
                .shadow_md()
                .flex()
                .items_center()
                .gap(px(6.0))
                .font_family(FONT_MONO)
                .text_size(px(14.0))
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
                        if let Some(mut next) = this.draft_hw.as_ref().map(|h| h.bands.clone()) {
                            if let Some(band) = next.get_mut(idx) {
                                band.gain = 0.0;
                                this.update_peq_bands(next, None, true, cx);
                            }
                        }
                    });
                    d_down.set(None);
                } else {
                    d_down.set(Some(idx));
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
            let Some(idx) = d_move.get() else {
                return;
            };
            if ev.pressed_button != Some(MouseButton::Left) {
                d_move.set(None);
                let _ = entity_move.update(cx, |this, cx| {
                    if this.dragging_band_idx.take().is_some() {
                        cx.notify();
                    }
                });
                return;
            }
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

            let _ = entity_move.update(cx, |this, cx| {
                this.dragging_band_idx = Some(idx);
                if let Some(mut next) = this.draft_hw.as_ref().map(|h| h.bands.clone()) {
                    if let Some(band) = next.get_mut(idx) {
                        band.enabled = true;
                        band.freq = new_freq;
                        if !matches!(band.filter_type, FilterType::LP | FilterType::HP) {
                            band.gain = new_gain;
                        }
                        this.update_peq_bands(next, None, false, cx);
                    }
                }
            });
        })
        .on_mouse_up(MouseButton::Left, move |_, _, cx| {
            d_up.set(None);
            let _ = entity_up.update(cx, |this, cx| {
                if this.dragging_band_idx.take().is_some() {
                    cx.notify();
                }
            });
        })
        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
            d_up_out.set(None);
            let _ = entity_up_out.update(cx, |this, cx| {
                if this.dragging_band_idx.take().is_some() {
                    cx.notify();
                }
            });
        })
        .on_scroll(move |ev, _, cx| {
            let dy = match ev.delta {
                ScrollDelta::Lines(p) => p.y,
                ScrollDelta::Pixels(p) => f32::from(p.y) / 24.0,
            };
            if dy.abs() < 0.01 {
                return;
            }
            cx.stop_propagation();
            let factor = if dy > 0.0 { 1.12 } else { 1.0 / 1.12 };
            let _ = entity_scroll.update(cx, |this, cx| {
                let locked = this
                    .active_device()
                    .and_then(|d| d.capabilities.as_ref())
                    .is_some_and(|c| c.has_peq_toggle)
                    && this.draft_hw.as_ref().is_some_and(|h| !h.peq_enabled);
                if locked {
                    return;
                }
                let idx = this.selected_band_idx;
                if let Some(mut next) = this.draft_hw.as_ref().map(|h| h.bands.clone()) {
                    if let Some(band) = next.get_mut(idx) {
                        let q = ((band.q * factor) * 100.0).round() / 100.0;
                        band.q = q.clamp(0.1, q_max);
                        this.update_peq_bands(next, None, false, cx);
                    }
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

pub fn render(
    app: &AudioFlowApp,
    pal: &AppPalette,
    _window: &mut Window,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let lang = app.lang();
    let Some(dev) = app.active_device().cloned() else {
        return div().into_any_element();
    };
    let Some(caps) = dev.capabilities.clone() else {
        return div().into_any_element();
    };
    let Some(draft) = app.draft_hw.clone() else {
        return div().into_any_element();
    };

    let (gmin, gmax) = global_gain_range(Some(&caps));
    let combined = compute_combined_curve(&draft.bands);
    let dev_stats = app.overlay.as_ref().map(|ov| {
        compute_deviation_curve(&combined.total_db, &ov.target_db, ov.measured_db.as_deref())
    });
    let dirty = app.is_peq_dirty();
    let comp_db = app.loudness_comp_db();
    let q_max = caps.peq_q_max.unwrap_or(10.0);
    let scheme = device_scheme_badge(&dev);
    let meta_str = device_meta_line(app, &dev, " · ", "FW v");
    let show_saved_flash = app
        .peq_saved_until
        .is_some_and(|until| std::time::Instant::now() < until);

    // Full-width top sub-header bar (exact `.peq-console-topbar`: padding 12px 24px, gap 16px)
    let sub_header = div()
        .w_full()
        .min_h(px(62.0))
        .px(px(24.0))
        .py(px(12.0))
        .bg(pal.bg_chrome)
        .border_b_1()
        .border_color(pal.border_subtle)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.0))
        .child(
            div()
                .flex_grow(1.0)
                .flex_shrink(1.0)
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap(px(14.0))
                .child(
                    div()
                        .id("peq-back")
                        .cursor_pointer()
                        .flex_shrink_0()
                        .h(px(36.0))
                        .px(px(13.0))
                        .rounded(px(10.0))
                        .bg(pal.bg_elevated)
                        .hover({
                            let h = pal.bg_elevated_hover;
                            let b = pal.border_strong;
                            move |s| s.bg(h).border_color(b)
                        })
                        .border_1()
                        .border_color(pal.border_subtle)
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_size(px(14.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_primary)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.navigate_to(ActivePage::Device, cx);
                        }))
                        .child(lucide_icon(IconName::ArrowLeft, 14.0, pal.text_secondary))
                        .child(t(lang, "settingsBack")),
                )
                .child(
                    div()
                        .min_w(px(0.0))
                        .flex_shrink(1.0)
                        .py(px(2.0))
                        .line_height(px(28.0))
                        .truncate()
                        .text_size(px(FONT_SECTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(dev.name.clone()),
                )
                .when_some(scheme, |el, s| {
                    el.child(div().flex_shrink_0().child(pill_with_icon(
                        IconName::Cpu,
                        s,
                        pal.accent_soft,
                        pal.accent,
                    )))
                }),
        )
        .when(!meta_str.is_empty(), |el| {
            el.child(
                div()
                    .flex_shrink(2.0)
                    .min_w(px(0.0))
                    .max_w(px(300.0))
                    .py(px(2.0))
                    .line_height(px(22.0))
                    .truncate()
                    .font_family(FONT_MONO)
                    .text_size(px(14.5))
                    .text_color(pal.text_muted)
                    .child(meta_str),
            )
        });

    // Card Row 1: Title + PEQ Toggle Switch + Status Pill + Action Buttons (exact `.peq-toolbar`)
    let en = draft.peq_enabled;
    let peq_locked = caps.has_peq_toggle && !en;
    let share_lbl = t(lang, "sharePngBtn");
    let status_pill: Option<Div> = if app.peq_saving {
        Some(pill(t(lang, "hwSaving"), pal.accent_soft, pal.accent))
    } else if dirty {
        let lbl = if caps.is_software_eq {
            t(lang, "unsavedSoftEqLive")
        } else if app.settings.peq_live_ram_preview && !caps.instant_commit {
            t(lang, "unsavedRam")
        } else {
            t(lang, "unsavedPeq")
        };
        Some(pill(lbl, pal.warn_soft, pal.warn))
    } else if show_saved_flash {
        let lbl = if caps.is_software_eq {
            t(lang, "savedSoftEq")
        } else {
            t(lang, "savedFlash")
        };
        Some(pill(lbl, pal.ok_soft, pal.ok))
    } else {
        None
    };

    let save_btn_label = if app.peq_saving {
        "...".into()
    } else if caps.is_software_eq {
        t(lang, "saveSoftEq")
    } else {
        t(lang, "saveToFlash")
    };

    let row1 = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(10.0))
                .child(lucide_icon(
                    IconName::SlidersVertical,
                    16.0,
                    pal.text_primary,
                ))
                .child(
                    div()
                        .text_size(px(FONT_SECTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(t(lang, "peqTitle")),
                )
                .when(caps.has_peq_toggle, |el| {
                    el.child(
                        animated_toggle_switch("peq-master-toggle", en, &app.anim, pal).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.toggle_peq_enabled(!en, cx);
                            }),
                        ),
                    )
                    .child(
                        div()
                            .text_size(px(14.0))
                            .text_color(pal.text_primary)
                            .child(t(lang, "peqEnabled")),
                    )
                })
                .when_some(status_pill, |el, sp| el.child(sp)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(
                    toolbar_ghost_btn("peq-undo", Some(IconName::Undo2), None, false, pal)
                        .when(peq_locked, |el| el.opacity(0.4).cursor_default())
                        .when(!peq_locked, |el| {
                            el.on_click(cx.listener(|this, _, _, cx| {
                                this.peq_undo(cx);
                            }))
                        }),
                )
                .child(
                    toolbar_ghost_btn("peq-redo", Some(IconName::Redo2), None, false, pal)
                        .when(peq_locked, |el| el.opacity(0.4).cursor_default())
                        .when(!peq_locked, |el| {
                            el.on_click(cx.listener(|this, _, _, cx| {
                                this.peq_redo(cx);
                            }))
                        }),
                )
                .child(
                    toolbar_ghost_btn(
                        "peq-import",
                        Some(IconName::Download),
                        Some(t(lang, "importAutoEq").into()),
                        false,
                        pal,
                    )
                    .when(peq_locked, |el| el.opacity(0.4).cursor_default())
                    .when(!peq_locked, |el| {
                        el.on_click(cx.listener(|this, _, window, cx| {
                            this.open_autoeq_modal(AutoEqModalMode::Import, window, cx);
                        }))
                    }),
                )
                .child(
                    toolbar_ghost_btn(
                        "peq-export",
                        Some(IconName::Upload),
                        Some(t(lang, "exportAutoEq").into()),
                        false,
                        pal,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_autoeq_modal(AutoEqModalMode::Export, window, cx);
                    })),
                )
                .child(
                    toolbar_ghost_btn(
                        "peq-share-png",
                        Some(IconName::ImageDown),
                        Some(share_lbl.into()),
                        false,
                        pal,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_share_card_modal(window, cx);
                    })),
                )
                .child(
                    toolbar_ghost_btn("peq-flat", None, Some(t(lang, "flat").into()), false, pal)
                        .when(peq_locked, |el| el.opacity(0.4).cursor_default())
                        .when(!peq_locked, |el| {
                            el.on_click(cx.listener(|this, _, _, cx| {
                                this.peq_flat(cx);
                            }))
                        }),
                )
                .child(
                    toolbar_ghost_btn(
                        "peq-revert",
                        Some(IconName::RotateCcw),
                        Some(t(lang, "revert").into()),
                        false,
                        pal,
                    )
                    .when(peq_locked, |el| el.opacity(0.4).cursor_default())
                    .when(!peq_locked, |el| {
                        el.on_click(cx.listener(|this, _, _, cx| {
                            this.peq_revert(cx);
                        }))
                    }),
                )
                .when(!caps.instant_commit, |el| {
                    el.child(
                        action_btn("peq-save-flash", save_btn_label, dirty, pal).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.save_peq_flash(cx);
                            }),
                        ),
                    )
                }),
        );

    // Hardware PEQ slots bar (if multi-slot device)
    let slot_bar = if !caps.peq_slots.is_empty() {
        let slot_vals: Vec<u8> = caps.peq_slots.iter().map(|o| o.value as u8).collect();
        let active_idx = slot_vals
            .iter()
            .position(|&v| v == draft.peq_slot)
            .unwrap_or(0);
        let labels: Vec<(String, SharedString)> = caps
            .peq_slots
            .iter()
            .map(|o| {
                (
                    format!("peq-slot-{}", o.value),
                    SharedString::from(o.label.clone()),
                )
            })
            .collect();
        let entity = cx.entity().downgrade();
        let track = animated_pill_segmented(
            "peq-slot-seg",
            &labels,
            active_idx,
            false,
            true,
            false,
            &app.anim,
            pal,
            move |idx, _, cx| {
                if let Some(&slot_val) = slot_vals.get(idx) {
                    let _ = entity.update(cx, |this, cx| {
                        this.select_peq_slot(slot_val, cx);
                    });
                }
            },
        )
        .min_w(px((caps.peq_slots.len() as f32 * 76.0).clamp(160.0, 480.0)));
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(t(lang, "peqSlotLabel")),
                )
                .child(track)
                .when(app.switching_slot, |el| {
                    el.child(pill("…", pal.accent_soft, pal.accent))
                }),
        )
    } else {
        None
    };

    // Context-aware notice banners (writeOnly, softwareEq, enhancementsDisabled)
    let mut banners = div().flex().flex_col().gap(px(8.0));
    let mut has_banners = false;
    if caps.write_only {
        has_banners = true;
        banners = banners.child(
            div()
                .px(px(14.0))
                .py(px(9.0))
                .rounded(px(10.0))
                .bg(pal.accent_soft.opacity(0.65))
                .border_1()
                .border_color(pal.accent.opacity(0.28))
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(14.0))
                .text_color(pal.text_secondary)
                .child(lucide_icon(IconName::Info, 14.0, pal.accent))
                .child(div().flex_1().min_w(px(0.0)).child(t(lang, "writeOnlyEqHint"))),
        );
    }
    if caps.is_software_eq {
        has_banners = true;
        banners = banners.child(
            div()
                .px(px(14.0))
                .py(px(9.0))
                .rounded(px(10.0))
                .bg(pal.soft_eq_soft.opacity(0.75))
                .border_1()
                .border_color(pal.soft_eq.opacity(0.28))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(px(14.0))
                        .text_color(pal.text_secondary)
                        .child(lucide_icon(IconName::SlidersVertical, 14.0, pal.soft_eq))
                        .child(div().flex_1().min_w(px(0.0)).child(t(lang, "softEqSharedHint"))),
                )
                .child(
                    subtle_tool_btn(
                        "peq-open-apo-selector",
                        None,
                        t(lang, "openDeviceSelector").into(),
                        false,
                        pal,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_soft_eq_selector(cx);
                    })),
                ),
        );
    }
    if dev
        .soft_eq_status
        .as_ref()
        .is_some_and(|s| s.enhancements_disabled)
    {
        has_banners = true;
        banners = banners.child(
            div()
                .px(px(14.0))
                .py(px(9.0))
                .rounded(px(10.0))
                .bg(pal.warn_soft)
                .border_1()
                .border_color(pal.warn.opacity(0.4))
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(13.0))
                .text_color(pal.warn)
                .child(lucide_icon(IconName::CircleAlert, 14.0, pal.warn))
                .child(t(lang, "softEqEnhancementsWarn")),
        );
    }

    // Card Row 2: Exact `.peq-preamp-bar` (bg-canvas, radius 12px, padding 11px 16px)
    let entity_gain = cx.entity().downgrade();
    let row2 = div()
        .px(px(16.0))
        .py(px(11.0))
        .rounded(px(12.0))
        .bg(pal.bg_canvas)
        .border_1()
        .border_color(pal.border_subtle)
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(14.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(14.0))
                .when(caps.has_global_gain, |el| {
                    el.child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if app.auto_preamp {
                                pal.text_muted
                            } else {
                                pal.text_primary
                            })
                            .child(t(lang, "preamp")),
                    )
                    .child(div().w(px(190.0)).child(interactive_slider_opts(
                        "peq-preamp-slider",
                        draft.global_gain_db,
                        gmin,
                        gmax,
                        0.5,
                        None,
                        false,
                        app.auto_preamp,
                        pal,
                        move |v, _, cx| {
                            let _ = entity_gain.update(cx, |this, cx| {
                                this.auto_preamp = false;
                                this.update_global_gain(v, cx);
                            });
                        },
                    )))
                    .child(
                        div()
                            .min_w(px(62.0))
                            .text_size(px(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if app.auto_preamp {
                                pal.text_muted
                            } else {
                                pal.text_secondary
                            })
                            .child(format!("{:.1} dB", draft.global_gain_db)),
                    )
                    .child(
                        animated_toggle_switch("peq-auto-preamp", app.auto_preamp, &app.anim, pal)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_auto_preamp(!this.auto_preamp, cx);
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(14.0))
                            .text_color(pal.text_primary)
                            .child(t(lang, "autoPreamp")),
                    )
                }),
        )
        .child(
            div()
                .text_size(px(13.0))
                .text_color(
                    if combined.max_positive_db + draft.global_gain_db as f64 > 0.1 {
                        pal.warn
                    } else {
                        pal.text_secondary
                    },
                )
                .child(format!(
                    "{}: {:+.1} dB",
                    t(lang, "peak"),
                    combined.max_positive_db
                )),
        );

    // Card Row 3: Exact `.peq-tools-bar` (bg-canvas, radius 12px, padding 9px 14px)
    let ab_label = t(lang, "abCompareLabel");
    let flat_b_label = t(lang, "abLoadFlatB");
    let eq_loud_label = if comp_db.abs() > 0.05 {
        format!("{} ({comp_db:+.1} dB)", t(lang, "loudnessMatch"))
    } else {
        t(lang, "loudnessMatch")
    };
    let tone_label = t(lang, "testToneBtn");

    let row3 = div()
        .px(px(14.0))
        .py(px(9.0))
        .rounded(px(12.0))
        .bg(pal.bg_canvas)
        .border_1()
        .border_color(pal.border_subtle)
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(ab_label),
                )
                .child(
                    segmented_container(pal)
                        .child(
                            segmented_option("ab-a", "A", app.ab_slot == AbSlot::A, pal).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.select_ab_slot(AbSlot::A, cx);
                                }),
                            ),
                        )
                        .child(
                            segmented_option("ab-b", "B", app.ab_slot == AbSlot::B, pal).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.select_ab_slot(AbSlot::B, cx);
                                }),
                            ),
                        ),
                )
                .child(
                    subtle_tool_btn(
                        "ab-copy",
                        Some(IconName::Copy),
                        if app.ab_slot == AbSlot::A {
                            "A→B".into()
                        } else {
                            "B→A".into()
                        },
                        false,
                        pal,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.copy_ab_to_other(cx);
                    })),
                )
                .child(
                    subtle_tool_btn("ab-flat-b", None, flat_b_label.into(), false, pal).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.flat_b_slot(cx);
                        }),
                    ),
                )
                .child(
                    animated_toggle_switch("ab-loudness", app.loudness_match, &app.anim, pal)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.loudness_match = !this.loudness_match;
                            this.schedule_live_ram_preview(cx);
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(pal.text_primary)
                        .child(eq_loud_label),
                ),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .when(app.overlay.is_some(), |el| {
                    el.when_some(dev_stats.as_ref(), |el2, ds| {
                        el2.child(pill(
                            format!("RMSE {:.2} dB", ds.rmse_db),
                            pal.ok_soft,
                            pal.ok,
                        ))
                    })
                    .child(
                        segmented_container(pal)
                            .child(
                                segmented_option(
                                    "vm-resp",
                                    t(lang, "chartViewResponse"),
                                    app.peq_view_mode == PeqViewMode::Response,
                                    pal,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.peq_view_mode = PeqViewMode::Response;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                segmented_option(
                                    "vm-dev",
                                    t(lang, "chartViewDeviation"),
                                    app.peq_view_mode == PeqViewMode::Deviation,
                                    pal,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.peq_view_mode = PeqViewMode::Deviation;
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                })
                .child(
                    subtle_tool_btn(
                        "toggle-test-tone",
                        Some(IconName::AudioWaveform),
                        tone_label.into(),
                        app.test_tone_open || app.test_tone.is_playing(),
                        pal,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.test_tone_open = !this.test_tone_open;
                        if !this.test_tone_open {
                            this.test_tone.stop();
                        }
                        cx.notify();
                    })),
                )
                .child({
                    let target_popover = if app.target_menu_open {
                        let p_anim = app.anim.enter_progress("popover-enter");
                        let slide_y = (1.0 - p_anim) * -6.0;
                        let presets = [
                            ("none", t(lang, "targetNone")),
                            ("harman_ie_2019", t(lang, "targetHarmanIe")),
                            ("harman_oe_2018", t(lang, "targetHarmanOe")),
                            ("ief_neutral_2023", t(lang, "targetIefNeutral")),
                            ("flat", t(lang, "targetFlat")),
                        ];
                        let mut list = div().flex().flex_col().gap(px(2.0));
                        for (pid, lbl) in presets {
                            let active = app.target_preset_id == pid;
                            let pid_s = pid.to_string();
                            list = list.child(
                                div()
                                    .id(SharedString::from(format!("tgt-opt-{pid}")))
                                    .cursor_pointer()
                                    .h(px(34.0))
                                    .px(px(10.0))
                                    .rounded(px(8.0))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .bg(if active {
                                        pal.accent_soft
                                    } else {
                                        transparent_black()
                                    })
                                    .hover({
                                        let h = if active {
                                            pal.accent_soft
                                        } else {
                                            pal.bg_elevated
                                        };
                                        move |s| s.bg(h)
                                    })
                                    .text_size(px(13.5))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if active { pal.accent } else { pal.text_primary })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.target_menu_open = false;
                                        this.select_target_preset(pid_s.clone(), cx);
                                    }))
                                    .child(lbl)
                                    .when(active, |el| {
                                        el.child(lucide_icon(IconName::Check, 13.0, pal.accent))
                                    }),
                            );
                        }
                        Some(
                            deferred(
                                frosted_popover_box(pal, app.overlay_blur_snapshot.clone())
                                    .absolute()
                                    .top(px(42.0 + slide_y))
                                    .right(px(0.0))
                                    .w(px(214.0))
                                    .p(px(5.0))
                                    .occlude()
                                    .when(p_anim < 0.999, |el| el.opacity(p_anim))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .child(list),
                            )
                            .with_priority(2),
                        )
                    } else {
                        None
                    };

                    div()
                        .relative()
                        .child(
                            div()
                                .id("peq-target-dropdown")
                                .cursor_pointer()
                                .h(px(36.0))
                                .px(px(10.0))
                                .rounded(px(10.0))
                                .bg(pal.bg_elevated)
                                .hover({
                                    let h = pal.bg_elevated_hover;
                                    let b = pal.border_strong;
                                    move |s| s.bg(h).border_color(b)
                                })
                                .border_1()
                                .border_color(if app.target_menu_open {
                                    pal.accent
                                } else {
                                    pal.border_subtle
                                })
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .text_size(px(14.0))
                                .text_color(pal.text_primary)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let opening = !this.target_menu_open;
                                    this.close_all_popovers(cx);
                                    this.target_menu_open = opening;
                                    if opening {
                                        this.anim.trigger_enter("popover-enter", 180);
                                    }
                                    cx.notify();
                                }))
                                .child(target_preset_label(&app.target_preset_id, lang))
                                .child(lucide_icon(
                                    IconName::ChevronDown,
                                    12.0,
                                    pal.text_secondary,
                                )),
                        )
                        .when_some(target_popover, |el, pop| el.child(pop))
                }),
        );

    // Collapsible Acoustic Test Tone Panel
    let test_tone_panel =
        if app.test_tone_open {
            let playing = app.test_tone.is_playing();
            let entity_tf = cx.entity().downgrade();
            let entity_tl = cx.entity().downgrade();
            let freq_norm = freq_to_norm_x(app.test_tone_freq as f64) as f32;

            Some(
                div()
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(pal.bg_recessed)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        action_btn(
                                            "tone-play-stop",
                                            if playing {
                                                format!("■ {}", t(lang, "testToneStop"))
                                            } else {
                                                format!("▶ {}", t(lang, "testTonePlay"))
                                            },
                                            playing,
                                            pal,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                if this.test_tone.is_playing() {
                                                    this.test_tone.stop();
                                                } else if let Err(e) = this.test_tone.start(
                                                    this.test_tone_mode,
                                                    this.test_tone_freq,
                                                    this.test_tone_level_db,
                                                ) {
                                                    this.notify(e, true, cx);
                                                }
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .child(
                                        segmented_container(pal)
                                            .child(
                                                segmented_option(
                                                    "tm-sine",
                                                    t(lang, "testToneModeSine"),
                                                    app.test_tone_mode == TestToneMode::Sine,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.test_tone_mode = TestToneMode::Sine;
                                                    this.test_tone.set_mode(TestToneMode::Sine);
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                segmented_option(
                                                    "tm-pink",
                                                    t(lang, "testToneModePink"),
                                                    app.test_tone_mode == TestToneMode::Pink,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.test_tone_mode = TestToneMode::Pink;
                                                    this.test_tone.set_mode(TestToneMode::Pink);
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                segmented_option(
                                                    "tm-l",
                                                    t(lang, "testToneModeLeft"),
                                                    app.test_tone_mode == TestToneMode::Left,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.test_tone_mode = TestToneMode::Left;
                                                    this.test_tone.set_mode(TestToneMode::Left);
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                segmented_option(
                                                    "tm-r",
                                                    t(lang, "testToneModeRight"),
                                                    app.test_tone_mode == TestToneMode::Right,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.test_tone_mode = TestToneMode::Right;
                                                    this.test_tone.set_mode(TestToneMode::Right);
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                segmented_option(
                                                    "tm-ph",
                                                    t(lang, "testToneModePhase"),
                                                    app.test_tone_mode == TestToneMode::Phase,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.test_tone_mode = TestToneMode::Phase;
                                                    this.test_tone.set_mode(TestToneMode::Phase);
                                                    cx.notify();
                                                })),
                                            ),
                                    ),
                            )
                            .when(app.test_tone_mode == TestToneMode::Sine, |el| {
                                el.child(
                                    action_btn(
                                        "tone-cut-here",
                                        t(lang, "testToneNotchBtn"),
                                        false,
                                        pal,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.create_cut_band_at_sweep_freq(cx);
                                        },
                                    )),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(16.0))
                            .when(app.test_tone_mode == TestToneMode::Sine, |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .flex_1()
                                        .min_w(px(240.0))
                                        .child(
                                            div()
                                                .w(px(64.0))
                                                .text_xs()
                                                .text_color(pal.text_secondary)
                                                .child(format!(
                                                    "{} Hz",
                                                    app.test_tone_freq.round() as u32
                                                )),
                                        )
                                        .child(div().flex_1().child(interactive_slider(
                                            "tone-freq-slider",
                                            freq_norm,
                                            0.0,
                                            1.0,
                                            0.002,
                                            None,
                                            pal,
                                            move |nx, _, cx| {
                                                let hz = norm_x_to_freq(nx as f64) as f32;
                                                let _ = entity_tf.update(cx, |this, cx| {
                                                    this.test_tone_freq = hz;
                                                    this.test_tone.set_frequency(hz);
                                                    cx.notify();
                                                });
                                            },
                                        ))),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .w(px(220.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(pal.text_secondary)
                                            .child(format!("{:.0} dBFS", app.test_tone_level_db)),
                                    )
                                    .child(div().flex_1().child(interactive_slider(
                                        "tone-lvl-slider",
                                        app.test_tone_level_db,
                                        -48.0,
                                        -6.0,
                                        1.0,
                                        None,
                                        pal,
                                        move |db, _, cx| {
                                            let _ = entity_tl.update(cx, |this, cx| {
                                                this.test_tone_level_db = db;
                                                this.test_tone.set_level_db(db);
                                                cx.notify();
                                            });
                                        },
                                    ))),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(pal.text_muted)
                            .child(t(lang, "testToneSafetyHint")),
                    ),
            )
        } else {
            None
        };

    // Precision band table (exact `.peq-bands-table`: 64px / 64px / 112px / right-aligned num inputs / 72px)
    let mut table = div().flex().flex_col();
    table = table.child(
        div()
            .flex()
            .items_center()
            .px(px(10.0))
            .py(px(8.0))
            .border_b_1()
            .border_color(pal.border_subtle)
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(pal.text_muted)
            .child(div().w(px(64.0)).text_center().child(t(lang, "band")))
            .child(div().w(px(64.0)).text_center().child(t(lang, "enable")))
            .child(div().w(px(112.0)).child(t(lang, "type")))
            .child(
                div()
                    .id("peq-sort-header")
                    .cursor_pointer()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(4.0))
                    .hover(|s| s.text_color(pal.text_primary))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.peq_sort_by_freq(cx);
                    }))
                    .child(t(lang, "freq"))
                    .child(lucide_icon(IconName::ArrowUpDown, 11.0, pal.text_muted)),
            )
            .child(div().flex_1().flex().justify_end().child(t(lang, "gain")))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .justify_end()
                    .child(t(lang, "qFactor")),
            )
            .child(div().w(px(72.0))),
    );

    let supported_fts = if caps.filter_types.is_empty() {
        vec![FilterType::PK]
    } else {
        caps.filter_types.clone()
    };
    let gain_min = caps.peq_gain_min;
    let gain_max = caps.peq_gain_max;

    for (idx, b) in draft.bands.iter().enumerate() {
        let is_sel = idx == app.selected_band_idx;
        let cur_ft = b.filter_type;
        let cur_en = b.enabled;
        let is_pass = matches!(cur_ft, FilterType::LP | FilterType::HP);
        let type_open = app.band_type_menu_idx == Some(idx);

        let mini_step = |id: String, txt: &'static str| {
            div()
                .id(SharedString::from(id))
                .cursor_pointer()
                .px(px(6.0))
                .py(px(2.0))
                .text_xs()
                .text_color(pal.text_muted)
                .hover(|s| s.text_color(pal.text_primary))
                .child(txt)
        };

        let row_bg = if is_sel {
            pal.accent_soft
        } else {
            transparent_black()
        };
        let row_hover = if is_sel {
            pal.accent_soft
        } else {
            pal.bg_surface_hover
        };

        let mut row_wrap = div().flex().flex_col();
        row_wrap = row_wrap.child(
            div()
                .id(SharedString::from(format!("band-row-{idx}")))
                .flex()
                .items_center()
                .px(px(10.0))
                .py(px(7.0))
                .bg(row_bg)
                .hover(move |s| s.bg(row_hover))
                .when(!cur_en, |el| el.opacity(0.48))
                .border_b_1()
                .border_color(pal.border_subtle)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected_band_idx = idx;
                    cx.notify();
                }))
                // Band numbered circle (28x28px `.band-index-pill`)
                .child(
                    div().w(px(64.0)).flex().justify_center().child(
                        div()
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(999.0))
                            .bg(if is_sel { pal.accent } else { pal.bg_elevated })
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_sel {
                                pal.accent_contrast
                            } else {
                                pal.text_secondary
                            })
                            .child(format!("{}", idx + 1)),
                    ),
                )
                // Blue checkbox (20x20px `.af-checkbox`)
                .child(div().w(px(64.0)).flex().justify_center().child(
                    check_box(SharedString::from(format!("b-en-{idx}")), cur_en, pal).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let Some(mut next) = this.draft_hw.as_ref().map(|h| h.bands.clone())
                            {
                                if let Some(band) = next.get_mut(idx) {
                                    band.enabled = !band.enabled;
                                    this.update_peq_bands(next, None, true, cx);
                                }
                            }
                        }),
                    ),
                ))
                // Filter Type pill dropdown (90x36px `.af-select-compact`) with floating popover
                .child({
                    let ft_popover = if type_open {
                        let p_anim = app.anim.enter_progress("popover-enter");
                        let slide_y = (1.0 - p_anim) * -6.0;
                        let mut flist = div().flex().flex_col().gap(px(2.0));
                        for &ft in &supported_fts {
                            let active = cur_ft == ft;
                            flist = flist.child(
                                div()
                                    .id(SharedString::from(format!("b-ft-pick-{idx}-{ft:?}")))
                                    .cursor_pointer()
                                    .h(px(32.0))
                                    .px(px(10.0))
                                    .rounded(px(7.0))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .bg(if active {
                                        pal.accent_soft
                                    } else {
                                        transparent_black()
                                    })
                                    .hover({
                                        let h = if active {
                                            pal.accent_soft
                                        } else {
                                            pal.bg_elevated
                                        };
                                        move |s| s.bg(h)
                                    })
                                    .text_size(px(13.5))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if active { pal.accent } else { pal.text_primary })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.band_type_menu_idx = None;
                                        if let Some(mut next) =
                                            this.draft_hw.as_ref().map(|h| h.bands.clone())
                                        {
                                            if let Some(band) = next.get_mut(idx) {
                                                band.filter_type = ft;
                                                this.update_peq_bands(next, None, true, cx);
                                            }
                                        }
                                    }))
                                    .child(filter_label(ft))
                                    .when(active, |el| {
                                        el.child(lucide_icon(IconName::Check, 12.0, pal.accent))
                                    }),
                            );
                        }
                        Some(
                            deferred(
                                frosted_popover_box(pal, app.overlay_blur_snapshot.clone())
                                    .absolute()
                                    .top(px(42.0 + slide_y))
                                    .left(px(0.0))
                                    .w(px(96.0))
                                    .p(px(4.0))
                                    .occlude()
                                    .when(p_anim < 0.999, |el| el.opacity(p_anim))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .child(flist),
                            )
                            .with_priority(2),
                        )
                    } else {
                        None
                    };

                    div().w(px(112.0)).child(
                        div()
                            .relative()
                            .w(px(90.0))
                            .child(
                                div()
                                    .id(SharedString::from(format!("b-ft-{idx}")))
                                    .cursor_pointer()
                                    .w(px(90.0))
                                    .h(px(36.0))
                                    .px(px(10.0))
                                    .rounded(px(10.0))
                                    .bg(pal.bg_elevated)
                                    .hover({
                                        let h = pal.bg_elevated_hover;
                                        move |s| s.bg(h)
                                    })
                                    .border_1()
                                    .border_color(if type_open {
                                        pal.accent
                                    } else {
                                        pal.border_subtle
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_size(px(14.0))
                                    .text_color(pal.text_primary)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let opening = this.band_type_menu_idx != Some(idx);
                                        this.close_all_popovers(cx);
                                        this.band_type_menu_idx =
                                            if opening { Some(idx) } else { None };
                                        if opening {
                                            this.anim.trigger_enter("popover-enter", 180);
                                        }
                                        cx.notify();
                                    }))
                                    .child(filter_label(cur_ft))
                                    .child(lucide_icon(
                                        IconName::ChevronDown,
                                        12.0,
                                        pal.text_secondary,
                                    )),
                            )
                            .when_some(ft_popover, |el, pop| el.child(pop)),
                    )
                })
                // Freq recessed numeric box (click-to-type + scroll wheel + +/- buttons)
                .child({
                    let editing_f = app.editing_band_cell == Some((idx, BandCellField::Freq));
                    let entity_fs = cx.entity().downgrade();
                    div().flex_1().flex().justify_end().child(if editing_f {
                        div()
                            .w(px(108.0))
                            .h(px(36.0))
                            .rounded(px(10.0))
                            .border_1()
                            .border_color(pal.accent)
                            .overflow_hidden()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(Input::new(&app.band_cell_input))
                            .into_any_element()
                    } else {
                        div()
                            .id(SharedString::from(format!("b-fbox-{idx}")))
                            .font_family(FONT_MONO)
                            .text_size(px(14.5))
                            .w(px(114.0))
                            .h(px(36.0))
                            .px(px(6.0))
                            .rounded(px(10.0))
                            .bg(pal.bg_canvas)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .hover({
                                let b = pal.border_strong;
                                move |s| s.border_color(b)
                            })
                            .flex()
                            .items_center()
                            .justify_between()
                            .on_scroll(move |ev, _, cx| {
                                let dy = match ev.delta {
                                    ScrollDelta::Lines(p) => p.y,
                                    ScrollDelta::Pixels(p) => f32::from(p.y) / 24.0,
                                };
                                if dy.abs() < 0.01 {
                                    return;
                                }
                                cx.stop_propagation();
                                let factor = if dy > 0.0 { 1.05 } else { 1.0 / 1.05 };
                                let _ = entity_fs.update(cx, |this, cx| {
                                    if let Some(mut next) =
                                        this.draft_hw.as_ref().map(|h| h.bands.clone())
                                    {
                                        if let Some(band) = next.get_mut(idx) {
                                            band.freq =
                                                (band.freq * factor).round().clamp(20.0, 20_000.0);
                                            this.update_peq_bands(next, None, false, cx);
                                        }
                                    }
                                });
                            })
                            .child(mini_step(format!("b-fm-{idx}"), "−").on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(mut next) =
                                        this.draft_hw.as_ref().map(|h| h.bands.clone())
                                    {
                                        if let Some(band) = next.get_mut(idx) {
                                            band.freq =
                                                (band.freq / 1.06).round().clamp(20.0, 20_000.0);
                                            this.update_peq_bands(next, None, true, cx);
                                        }
                                    }
                                },
                            )))
                            .child(
                                div()
                                    .id(SharedString::from(format!("b-fval-{idx}")))
                                    .cursor_text()
                                    .flex_1()
                                    .text_center()
                                    .text_size(px(14.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.start_band_cell_edit(
                                            idx,
                                            BandCellField::Freq,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(format!("{}", b.freq.round() as u32)),
                            )
                            .child(mini_step(format!("b-fp-{idx}"), "+").on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(mut next) =
                                        this.draft_hw.as_ref().map(|h| h.bands.clone())
                                    {
                                        if let Some(band) = next.get_mut(idx) {
                                            band.freq =
                                                (band.freq * 1.06).round().clamp(20.0, 20_000.0);
                                            this.update_peq_bands(next, None, true, cx);
                                        }
                                    }
                                },
                            )))
                            .into_any_element()
                    })
                })
                // Gain recessed numeric box (click-to-type + scroll wheel + +/- buttons)
                .child({
                    let editing_g = app.editing_band_cell == Some((idx, BandCellField::Gain));
                    let entity_gs = cx.entity().downgrade();
                    div()
                        .flex_1()
                        .flex()
                        .justify_end()
                        .child(if editing_g && !is_pass {
                            div()
                                .w(px(108.0))
                                .h(px(36.0))
                                .rounded(px(10.0))
                                .border_1()
                                .border_color(pal.accent)
                                .overflow_hidden()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(Input::new(&app.band_cell_input))
                                .into_any_element()
                        } else {
                            div()
                                .id(SharedString::from(format!("b-gbox-{idx}")))
                                .font_family(FONT_MONO)
                                .text_size(px(14.5))
                                .w(px(114.0))
                                .h(px(36.0))
                                .px(px(6.0))
                                .rounded(px(10.0))
                                .bg(pal.bg_canvas)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .hover({
                                    let b = pal.border_strong;
                                    move |s| s.border_color(b)
                                })
                                .flex()
                                .items_center()
                                .justify_between()
                                .on_scroll(move |ev, _, cx| {
                                    if is_pass {
                                        return;
                                    }
                                    let dy = match ev.delta {
                                        ScrollDelta::Lines(p) => p.y,
                                        ScrollDelta::Pixels(p) => f32::from(p.y) / 24.0,
                                    };
                                    if dy.abs() < 0.01 {
                                        return;
                                    }
                                    cx.stop_propagation();
                                    let step = if dy > 0.0 { 0.5 } else { -0.5 };
                                    let _ = entity_gs.update(cx, |this, cx| {
                                        if let Some(mut next) =
                                            this.draft_hw.as_ref().map(|h| h.bands.clone())
                                        {
                                            if let Some(band) = next.get_mut(idx) {
                                                band.enabled = true;
                                                band.gain = (((band.gain + step) * 10.0).round()
                                                    / 10.0)
                                                    .clamp(gain_min, gain_max);
                                                this.update_peq_bands(next, None, false, cx);
                                            }
                                        }
                                    });
                                })
                                .child(mini_step(format!("b-gm-{idx}"), "−").on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if is_pass {
                                            return;
                                        }
                                        if let Some(mut next) =
                                            this.draft_hw.as_ref().map(|h| h.bands.clone())
                                        {
                                            if let Some(band) = next.get_mut(idx) {
                                                band.enabled = true;
                                                band.gain = (((band.gain - 0.5) * 10.0).round()
                                                    / 10.0)
                                                    .clamp(gain_min, gain_max);
                                                this.update_peq_bands(next, None, true, cx);
                                            }
                                        }
                                    },
                                )))
                                .child(
                                    div()
                                        .id(SharedString::from(format!("b-gval-{idx}")))
                                        .when(!is_pass, |el| el.cursor_text())
                                        .flex_1()
                                        .text_center()
                                        .text_size(px(14.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if b.gain > 0.05 {
                                            pal.accent
                                        } else if b.gain < -0.05 {
                                            pal.warn
                                        } else {
                                            pal.text_primary
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if !is_pass {
                                                this.start_band_cell_edit(
                                                    idx,
                                                    BandCellField::Gain,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }))
                                        .child(if is_pass {
                                            "—".into()
                                        } else if b.gain.abs() < 0.01 {
                                            "0".into()
                                        } else {
                                            format!("{:+.1}", b.gain)
                                        }),
                                )
                                .child(mini_step(format!("b-gp-{idx}"), "+").on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if is_pass {
                                            return;
                                        }
                                        if let Some(mut next) =
                                            this.draft_hw.as_ref().map(|h| h.bands.clone())
                                        {
                                            if let Some(band) = next.get_mut(idx) {
                                                band.enabled = true;
                                                band.gain = (((band.gain + 0.5) * 10.0).round()
                                                    / 10.0)
                                                    .clamp(gain_min, gain_max);
                                                this.update_peq_bands(next, None, true, cx);
                                            }
                                        }
                                    },
                                )))
                                .into_any_element()
                        })
                })
                // Q recessed numeric box (click-to-type + scroll wheel + +/- buttons)
                .child({
                    let editing_q = app.editing_band_cell == Some((idx, BandCellField::Q));
                    let entity_qs = cx.entity().downgrade();
                    div().flex_1().flex().justify_end().child(if editing_q {
                        div()
                            .w(px(108.0))
                            .h(px(36.0))
                            .rounded(px(10.0))
                            .border_1()
                            .border_color(pal.accent)
                            .overflow_hidden()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(Input::new(&app.band_cell_input))
                            .into_any_element()
                    } else {
                        div()
                            .id(SharedString::from(format!("b-qbox-{idx}")))
                            .font_family(FONT_MONO)
                            .text_size(px(14.5))
                            .w(px(114.0))
                            .h(px(36.0))
                            .px(px(6.0))
                            .rounded(px(10.0))
                            .bg(pal.bg_canvas)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .hover({
                                let b = pal.border_strong;
                                move |s| s.border_color(b)
                            })
                            .flex()
                            .items_center()
                            .justify_between()
                            .on_scroll(move |ev, _, cx| {
                                let dy = match ev.delta {
                                    ScrollDelta::Lines(p) => p.y,
                                    ScrollDelta::Pixels(p) => f32::from(p.y) / 24.0,
                                };
                                if dy.abs() < 0.01 {
                                    return;
                                }
                                cx.stop_propagation();
                                let step = if dy > 0.0 { 0.1 } else { -0.1 };
                                let _ = entity_qs.update(cx, |this, cx| {
                                    if let Some(mut next) =
                                        this.draft_hw.as_ref().map(|h| h.bands.clone())
                                    {
                                        if let Some(band) = next.get_mut(idx) {
                                            band.q = (((band.q + step) * 100.0).round() / 100.0)
                                                .clamp(0.1, q_max);
                                            this.update_peq_bands(next, None, false, cx);
                                        }
                                    }
                                });
                            })
                            .child(mini_step(format!("b-qm-{idx}"), "−").on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(mut next) =
                                        this.draft_hw.as_ref().map(|h| h.bands.clone())
                                    {
                                        if let Some(band) = next.get_mut(idx) {
                                            band.q = (((band.q - 0.1) * 100.0).round() / 100.0)
                                                .clamp(0.1, q_max);
                                            this.update_peq_bands(next, None, true, cx);
                                        }
                                    }
                                },
                            )))
                            .child(
                                div()
                                    .id(SharedString::from(format!("b-qval-{idx}")))
                                    .cursor_text()
                                    .flex_1()
                                    .text_center()
                                    .text_size(px(14.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.start_band_cell_edit(
                                            idx,
                                            BandCellField::Q,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(format!("{:.2}", b.q)),
                            )
                            .child(mini_step(format!("b-qp-{idx}"), "+").on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(mut next) =
                                        this.draft_hw.as_ref().map(|h| h.bands.clone())
                                    {
                                        if let Some(band) = next.get_mut(idx) {
                                            band.q = (((band.q + 0.1) * 100.0).round() / 100.0)
                                                .clamp(0.1, q_max);
                                            this.update_peq_bands(next, None, true, cx);
                                        }
                                    }
                                },
                            )))
                            .into_any_element()
                    })
                })
                // Ghost reset & copy icons (72px center `.peq-band-row-actions`)
                .child(
                    div()
                        .w(px(72.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(4.0))
                        .child(
                            div()
                                .id(SharedString::from(format!("b-zero-{idx}")))
                                .cursor_pointer()
                                .w(px(26.0))
                                .h(px(26.0))
                                .rounded(px(5.0))
                                .hover({
                                    let h = pal.bg_elevated;
                                    move |s| s.bg(h)
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(mut next) =
                                        this.draft_hw.as_ref().map(|h| h.bands.clone())
                                    {
                                        if let Some(band) = next.get_mut(idx) {
                                            band.enabled = true;
                                            band.filter_type = FilterType::PK;
                                            band.gain = 0.0;
                                            band.q = 1.0;
                                            this.update_peq_bands(next, None, true, cx);
                                        }
                                    }
                                }))
                                .child(lucide_icon(IconName::RotateCcw, 12.0, pal.text_muted)),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("b-dup-{idx}")))
                                .cursor_pointer()
                                .w(px(26.0))
                                .h(px(26.0))
                                .rounded(px(5.0))
                                .hover({
                                    let h = pal.bg_elevated;
                                    move |s| s.bg(h)
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(mut next) =
                                        this.draft_hw.as_ref().map(|h| h.bands.clone())
                                    {
                                        let src = next[idx].clone();
                                        if let Some(empty_idx) =
                                            next.iter().enumerate().position(|(i, x)| {
                                                i != idx
                                                    && x.gain.abs() < 0.01
                                                    && x.filter_type == FilterType::PK
                                            })
                                        {
                                            let orig_index = next[empty_idx].index;
                                            next[empty_idx] = PeqBand {
                                                index: orig_index,
                                                enabled: true,
                                                ..src
                                            };
                                            this.selected_band_idx = empty_idx;
                                            this.update_peq_bands(next, None, true, cx);
                                            this.notify(
                                                t(this.lang(), "toastBandCopied"),
                                                false,
                                                cx,
                                            );
                                        } else {
                                            this.notify(
                                                t(this.lang(), "toastNoFreeBand"),
                                                true,
                                                cx,
                                            );
                                        }
                                    }
                                }))
                                .child(lucide_icon(IconName::Copy, 12.0, pal.text_muted)),
                        ),
                ),
        );

        table = table.child(row_wrap);
    }

    let mut studio_card = card_box(pal).flex().flex_col().gap(px(12.0)).child(row1);

    if let Some(sb) = slot_bar {
        studio_card = studio_card.child(sb);
    }
    if has_banners {
        studio_card = studio_card.child(banners);
    }

    // Build full chart legend matching `.peq-svg-footer`
    let mut legend = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(14.0))
        .text_size(px(13.0))
        .text_color(pal.text_secondary);

    if app.peq_view_mode == PeqViewMode::Deviation {
        legend = legend.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(div().w(px(14.0)).h(px(2.0)).bg(pal.ok))
                .child(t(lang, "legendDeviation")),
        );
    } else {
        legend = legend.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(div().w(px(14.0)).h(px(2.0)).bg(pal.accent))
                .child(t(lang, "legendEq")),
        );
        if let Some(ov) = &app.overlay {
            legend = legend.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(div().w(px(14.0)).h(px(2.0)).bg(pal.warn))
                    .child(ov.target_label.clone()),
            );
            if ov.measured_db.is_some() {
                legend = legend
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(div().w(px(14.0)).h(px(2.0)).bg(pal.text_muted))
                            .child(t(lang, "legendRaw")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(div().w(px(14.0)).h(px(2.0)).bg(pal.ok))
                            .child(t(lang, "legendEqd")),
                    );
            }
        }
    }

    let mut peq_body = div()
        .relative()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .when(peq_locked, |el| el.opacity(0.45))
        .child(row2)
        .child(row3);

    if let Some(tt) = test_tone_panel {
        peq_body = peq_body.child(tt);
    }

    peq_body = peq_body
        .child(
            div()
                .rounded(px(12.0))
                .bg(pal.bg_canvas)
                .border_1()
                .border_color(pal.border_subtle)
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(render_peq_canvas(app, pal, cx))
                .child(
                    div()
                        .px(px(14.0))
                        .py(px(8.0))
                        .border_t_1()
                        .border_color(pal.border_subtle)
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(legend)
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(pal.text_muted)
                                .child(t(lang, "dragHint")),
                        ),
                ),
        )
        .child(table)
        .when(peq_locked, |el| {
            // Physically block every click, drag, and hover inside the disabled PEQ area
            // while still letting vertical wheel scrolling pass through to the page.
            el.child(
                div()
                    .id("peq-disabled-shield")
                    .absolute()
                    .inset_0()
                    .cursor_default()
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_mouse_down(MouseButton::Right, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_mouse_move(|_, _, cx| {
                        cx.stop_propagation();
                    }),
            )
        });

    studio_card = studio_card.child(peq_body);

    div()
        .size_full()
        .flex()
        .flex_col()
        .child(sub_header)
        .child(
            div()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .bg(pal.workspace_bg)
                .overflow_hidden()
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(
                            div()
                                .w_full()
                                .max_w(px(1440.0))
                                .min_w(px(0.0))
                                .px(px(28.0))
                                .pt(px(20.0))
                                .pb(px(32.0))
                                .child(studio_card),
                        )
                        .overflow_y_scrollbar()
                        .id("peq-scroll"),
                ),
        )
        .into_any_element()
}
