use super::*;
use crate::theme::{
    contrast_on_color, FONT_CAPTION, FONT_MICRO, FONT_NANO, FONT_SUB, RADIUS_CHECK, RADIUS_CONTROL,
    RADIUS_MINI, RADIUS_PILL,
};

pub(super) fn render_band_table(
    app: &AudioFlowApp,
    draft: &audioflow_core::model::HardwareState,
    caps: &audioflow_core::model::DriverCapabilities,
    peq_locked: bool,
    lang: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> Div {
    let active_bands = app.active_peq_bands(draft);
    let supports_custom_bands = caps.uses_soft_eq_peq();
    let action_col_w = if supports_custom_bands { 122.0 } else { 96.0 };
    let num_box_w = 110.0_f32;

    // Precision band table with shrink-safe fixed columns and centered headers matching numeric boxes.
    let mut table = div().flex().flex_col();
    table = table.child(
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(8.0))
            .border_b_1()
            .border_color(pal.border_subtle)
            .text_size(px(FONT_CAPTION))
            .font_weight(FontWeight::MEDIUM)
            .text_color(pal.text_muted)
            .child(
                div()
                    .w(px(50.0))
                    .flex_shrink_0()
                    .text_center()
                    .child(t(lang, "band")),
            )
            .child(
                div()
                    .w(px(48.0))
                    .flex_shrink_0()
                    .text_center()
                    .child(t(lang, "enable")),
            )
            .child(div().w(px(96.0)).flex_shrink_0().child(t(lang, "type")))
            .child(
                div()
                    .flex_1()
                    .min_w(px(num_box_w))
                    .flex()
                    .justify_end()
                    .child(
                        div()
                            .id("peq-sort-header")
                            .when(caps.band_filter_types.is_none(), |el| {
                                el.cursor_pointer()
                                    .hover(|s| s.text_color(pal.text_primary))
                                    .tooltip(text_tooltip(t(lang, "sortBandsBtn")))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if this.editing_band_cell.is_some() {
                                            this.commit_band_cell_edit(false, window, cx);
                                        }
                                        this.peq_sort_by_freq(cx);
                                    }))
                            })
                            .w(px(num_box_w))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(4.0))
                            .child(t(lang, "freq"))
                            .when(caps.band_filter_types.is_none(), |el| {
                                el.child(lucide_icon(IconName::ArrowUpDown, 11.0, pal.text_muted))
                            }),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(num_box_w))
                    .flex()
                    .justify_end()
                    .child(div().w(px(num_box_w)).text_center().child(t(lang, "gain"))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(num_box_w))
                    .flex()
                    .justify_end()
                    .child(
                        div()
                            .w(px(num_box_w))
                            .text_center()
                            .child(t(lang, "qFactor")),
                    ),
            )
            .child(div().w(px(action_col_w)).flex_shrink_0()),
    );

    let gain_min = caps.peq_gain_min;
    let gain_max = caps.peq_gain_max;

    for (idx, b) in active_bands.iter().enumerate() {
        let is_sel = idx == app.selected_band_idx;
        let is_solo = app.solo_band_idx == Some(idx);
        let cur_ft = b.filter_type;
        let cur_en = b.enabled;
        let is_pass = matches!(cur_ft, FilterType::LP | FilterType::HP);
        let (band_q_min, band_q_max) = caps.q_range_for_band_filter(idx, cur_ft);
        let (band_freq_min, band_freq_max) = caps.freq_range_for_band(idx);
        let type_open = app.band_type_menu_idx == Some(idx);

        let mini_step = |id: String, txt: &'static str, enabled: bool| {
            div()
                .id(SharedString::from(id))
                .when(enabled, |el| {
                    el.cursor_pointer()
                        .hover(|s| s.text_color(pal.text_primary))
                })
                .when(!enabled, |el| el.cursor_default().opacity(0.35))
                .px(px(6.0))
                .py(px(2.0))
                .font_family(FONT_MONO)
                .text_size(px(FONT_MICRO))
                .text_color(pal.text_muted)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(txt)
        };

        type BandStepFn =
            Box<dyn Fn(&mut AudioFlowApp, &ClickEvent, &mut Window, &mut Context<AudioFlowApp>)>;
        let render_numeric_cell =
            |editing: bool,
             box_id: String,
             val_id: String,
             minus_id: String,
             plus_id: String,
             display_val: String,
             val_color: Hsla,
             editable: bool,
             field: BandCellField,
             on_minus: BandStepFn,
             on_plus: BandStepFn,
             cx: &mut Context<AudioFlowApp>| {
                div()
                    .flex_1()
                    .min_w(px(num_box_w))
                    .flex()
                    .justify_end()
                    .child(if editing && editable {
                        div()
                            .w(px(num_box_w))
                            .h(px(CONTROL_HEIGHT))
                            .rounded(px(RADIUS_CONTROL))
                            .border_1()
                            .border_color(pal.accent)
                            .overflow_hidden()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(animated_input(&app.band_cell_input, pal).focus_border(false))
                            .into_any_element()
                    } else {
                        div()
                            .id(SharedString::from(box_id))
                            .font_family(FONT_MONO)
                            .text_size(px(FONT_SUB))
                            .w(px(num_box_w))
                            .h(px(CONTROL_HEIGHT))
                            .px(px(5.0))
                            .rounded(px(RADIUS_CONTROL))
                            .bg(pal.bg_canvas)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .when(editable, |el| {
                                let b = pal.border_strong;
                                el.hover(move |s| s.border_color(b))
                            })
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                mini_step(minus_id, "−", editable)
                                    .when(editable, |el| el.on_click(cx.listener(on_minus))),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(val_id))
                                    .when(editable, |el| el.cursor_text())
                                    .flex_1()
                                    .text_center()
                                    .text_size(px(FONT_SUB))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(val_color)
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if editable {
                                            this.start_band_cell_edit(idx, field, window, cx);
                                        }
                                    }))
                                    .child(display_val),
                            )
                            .child(
                                mini_step(plus_id, "+", editable)
                                    .when(editable, |el| el.on_click(cx.listener(on_plus))),
                            )
                            .into_any_element()
                    })
            };

        let row_is_editing = app
            .editing_band_cell
            .is_some_and(|(edit_idx, _)| edit_idx == idx);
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
                .gap(px(6.0))
                .px(px(10.0))
                .py(px(7.0))
                .bg(row_bg)
                .hover(move |s| s.bg(row_hover))
                .when(!cur_en && !row_is_editing, |el| el.opacity(0.48))
                .border_b_1()
                .border_color(pal.border_subtle)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        if this.editing_band_cell.is_some() {
                            this.commit_band_cell_edit(false, window, cx);
                        }
                        this.selected_band_idx = idx;
                        if ev.click_count >= 2 && !is_pass {
                            if let Some(mut next) = this.active_peq_bands_cloned() {
                                if let Some(band) = next.get_mut(idx) {
                                    if band.gain.abs() >= 0.01 {
                                        band.gain = 0.0;
                                        this.update_peq_bands(next, None, true, cx);
                                        return;
                                    }
                                }
                            }
                        }
                        cx.notify();
                    }),
                )
                // Band numbered circle (28x28px `.band-index-pill`)
                .child(
                    div()
                        .w(px(50.0))
                        .flex_shrink_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .w(px(28.0))
                                .h(px(28.0))
                                .rounded(px(RADIUS_PILL))
                                .bg(if is_sel { pal.accent } else { pal.bg_elevated })
                                .flex()
                                .items_center()
                                .justify_center()
                                .font_family(FONT_MONO)
                                .text_size(px(FONT_CAPTION))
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
                .child(
                    div()
                        .w(px(48.0))
                        .flex_shrink_0()
                        .flex()
                        .justify_center()
                        .child(
                            check_box(SharedString::from(format!("b-en-{idx}")), cur_en, pal)
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if this.editing_band_cell.is_some() {
                                        this.commit_band_cell_edit(false, window, cx);
                                    }
                                    if let Some(mut next) = this.active_peq_bands_cloned() {
                                        if let Some(band) = next.get_mut(idx) {
                                            band.enabled = !band.enabled;
                                            this.update_peq_bands(next, None, true, cx);
                                        }
                                    }
                                })),
                        ),
                )
                // Filter Type pill dropdown (90x36px `.af-select-compact`) with floating popover
                .child({
                    let ft_popover = if app.rendered_popover == Some(PopoverSlot::BandType(idx)) {
                        let p_anim = app.popover_progress.clamp(0.0, 1.0);
                        let mut flist = div().flex().flex_col().gap(px(2.0));
                        let supported_fts = caps.selectable_filter_types_for_band(idx);
                        for &ft in &supported_fts {
                            let active = cur_ft == ft;
                            let (q_min_for_ft, q_max_for_ft) = caps.q_range_for_band_filter(idx, ft);
                            let hover_bg = if active {
                                pal.accent_soft
                            } else {
                                pal.subtle_hover_bg()
                            };
                            flist = flist.child(
                                div()
                                    .id(SharedString::from(format!("b-ft-pick-{idx}-{ft:?}")))
                                    .cursor_pointer()
                                    .h(px(CONTROL_HEIGHT))
                                    .px(px(10.0))
                                    .rounded(px(RADIUS_MINI))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .bg(if active {
                                        pal.accent_soft
                                    } else {
                                        transparent_black()
                                    })
                                    .hover(move |s| s.bg(hover_bg))
                                    .text_size(px(FONT_SUB))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if active { pal.accent } else { pal.text_primary })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.any_popover_open() {
                                            return;
                                        }
                                        this.band_type_menu_idx = None;
                                        if let Some(mut next) = this.active_peq_bands_cloned() {
                                            if let Some(band) = next.get_mut(idx) {
                                                band.filter_type = ft;
                                                band.q = band.q.clamp(q_min_for_ft, q_max_for_ft);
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
                        Some(anchored_popover_shell(
                            pal,
                            Anchor::TopLeft,
                            0.0,
                            p_anim,
                            app.band_type_menu_idx != Some(idx),
                            div().w(px(96.0)).p(px(4.0)).child(flist),
                        ))
                    } else {
                        None
                    };

                    div().w(px(96.0)).flex_shrink_0().child(
                        div()
                            .w(px(90.0))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id(SharedString::from(format!("b-ft-{idx}")))
                                    .cursor_pointer()
                                    .w(px(90.0))
                                    .h(px(CONTROL_HEIGHT))
                                    .px(px(10.0))
                                    .rounded(px(RADIUS_CONTROL))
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
                                    .text_size(px(FONT_SUB))
                                    .text_color(pal.text_primary)
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if this.editing_band_cell.is_some() {
                                            this.commit_band_cell_edit(false, window, cx);
                                        }
                                        let opening = this.band_type_menu_idx != Some(idx);
                                        this.close_all_popovers(cx);
                                        this.band_type_menu_idx =
                                            if opening { Some(idx) } else { None };
                                        cx.notify();
                                    }))
                                    .child(filter_label(cur_ft))
                                    .child(lucide_icon(
                                        IconName::ChevronDown,
                                        12.0,
                                        pal.text_secondary,
                                    )),
                            )
                            .when_some(ft_popover, |el, pop| {
                                el.child(div().relative().h(px(0.0)).child(pop))
                            }),
                    )
                })
                // Freq, Gain, Q recessed numeric boxes (click-to-type + +/- buttons)
                .child(render_numeric_cell(
                    app.editing_band_cell == Some((idx, BandCellField::Freq)),
                    format!("b-fbox-{idx}"),
                    format!("b-fval-{idx}"),
                    format!("b-fm-{idx}"),
                    format!("b-fp-{idx}"),
                    format!("{}", b.freq.round() as u32),
                    pal.text_primary,
                    true,
                    BandCellField::Freq,
                    Box::new(move |this, _, window, cx| {
                        if this.editing_band_cell.is_some() {
                            this.commit_band_cell_edit(false, window, cx);
                        }
                        if let Some(mut next) = this.active_peq_bands_cloned() {
                            if let Some(band) = next.get_mut(idx) {
                                band.freq = (band.freq / 1.06)
                                    .round()
                                    .clamp(band_freq_min, band_freq_max);
                                this.update_peq_bands(next, None, true, cx);
                            }
                        }
                    }),
                    Box::new(move |this, _, window, cx| {
                        if this.editing_band_cell.is_some() {
                            this.commit_band_cell_edit(false, window, cx);
                        }
                        if let Some(mut next) = this.active_peq_bands_cloned() {
                            if let Some(band) = next.get_mut(idx) {
                                band.freq = (band.freq * 1.06)
                                    .round()
                                    .clamp(band_freq_min, band_freq_max);
                                this.update_peq_bands(next, None, true, cx);
                            }
                        }
                    }),
                    cx,
                ))
                .child(render_numeric_cell(
                    app.editing_band_cell == Some((idx, BandCellField::Gain)),
                    format!("b-gbox-{idx}"),
                    format!("b-gval-{idx}"),
                    format!("b-gm-{idx}"),
                    format!("b-gp-{idx}"),
                    if is_pass {
                        "—".into()
                    } else if b.gain.abs() < 0.01 {
                        "0".into()
                    } else {
                        format!("{:+.1}", b.gain)
                    },
                    if is_pass {
                        pal.text_muted
                    } else if b.gain > 0.05 {
                        pal.accent
                    } else if b.gain < -0.05 {
                        pal.warn
                    } else {
                        pal.text_primary
                    },
                    !is_pass,
                    BandCellField::Gain,
                    Box::new(move |this, _, window, cx| {
                        if is_pass {
                            return;
                        }
                        if this.editing_band_cell.is_some() {
                            this.commit_band_cell_edit(false, window, cx);
                        }
                        if let Some(mut next) = this.active_peq_bands_cloned() {
                            if let Some(band) = next.get_mut(idx) {
                                band.enabled = true;
                                band.gain = (((band.gain - 0.5) * 10.0).round() / 10.0)
                                    .clamp(gain_min, gain_max);
                                this.update_peq_bands(next, None, true, cx);
                            }
                        }
                    }),
                    Box::new(move |this, _, window, cx| {
                        if is_pass {
                            return;
                        }
                        if this.editing_band_cell.is_some() {
                            this.commit_band_cell_edit(false, window, cx);
                        }
                        if let Some(mut next) = this.active_peq_bands_cloned() {
                            if let Some(band) = next.get_mut(idx) {
                                band.enabled = true;
                                band.gain = (((band.gain + 0.5) * 10.0).round() / 10.0)
                                    .clamp(gain_min, gain_max);
                                this.update_peq_bands(next, None, true, cx);
                            }
                        }
                    }),
                    cx,
                ))
                .child(render_numeric_cell(
                    app.editing_band_cell == Some((idx, BandCellField::Q)),
                    format!("b-qbox-{idx}"),
                    format!("b-qval-{idx}"),
                    format!("b-qm-{idx}"),
                    format!("b-qp-{idx}"),
                    format!("{:.2}", b.q),
                    pal.text_primary,
                    true,
                    BandCellField::Q,
                    Box::new(move |this, _, window, cx| {
                        if this.editing_band_cell.is_some() {
                            this.commit_band_cell_edit(false, window, cx);
                        }
                        if let Some(mut next) = this.active_peq_bands_cloned() {
                            if let Some(band) = next.get_mut(idx) {
                                band.q = (((band.q - 0.1) * 100.0).round() / 100.0)
                                    .clamp(band_q_min, band_q_max);
                                this.update_peq_bands(next, None, true, cx);
                            }
                        }
                    }),
                    Box::new(move |this, _, window, cx| {
                        if this.editing_band_cell.is_some() {
                            this.commit_band_cell_edit(false, window, cx);
                        }
                        if let Some(mut next) = this.active_peq_bands_cloned() {
                            if let Some(band) = next.get_mut(idx) {
                                band.q = (((band.q + 0.1) * 100.0).round() / 100.0)
                                    .clamp(band_q_min, band_q_max);
                                this.update_peq_bands(next, None, true, cx);
                            }
                        }
                    }),
                    cx,
                ))
                // Unified 26x26 solo, reset, copy, and delete buttons
                .child(
                    div()
                        .w(px(action_col_w))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(4.0))
                        .child({
                            let solo_busy = app.peq_edit_busy();
                            let solo = div()
                                .id(SharedString::from(format!("b-solo-{idx}")))
                                .w(px(26.0))
                                .h(px(26.0))
                                .rounded(px(RADIUS_CHECK))
                                .bg(if is_solo {
                                    pal.warn
                                } else {
                                    transparent_black()
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(FONT_NANO))
                                .font_weight(FontWeight::BOLD)
                                .text_color(if is_solo {
                                    contrast_on_color(pal.warn)
                                } else {
                                    pal.text_muted
                                })
                                .tooltip(text_tooltip(if is_solo {
                                    t(lang, "bandCtxUnsolo")
                                } else {
                                    t(lang, "soloBand")
                                }))
                                .child("S");
                            if solo_busy {
                                let dim_solo = !app.is_peq_locked();
                                solo.cursor_default().when(dim_solo, |el| el.opacity(0.42))
                            } else {
                                solo.cursor_pointer()
                                    .hover({
                                        let h = if is_solo { pal.warn } else { pal.bg_elevated };
                                        move |s| s.bg(h)
                                    })
                                    .active({
                                        let a = pal.bg_elevated_hover;
                                        move |s| if is_solo { s } else { s.bg(a) }
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        if this.editing_band_cell.is_some() {
                                            this.commit_band_cell_edit(false, window, cx);
                                        }
                                        this.toggle_band_solo(idx, cx);
                                    }))
                            }
                        })
                        .child(
                            div()
                                .id(SharedString::from(format!("b-zero-{idx}")))
                                .cursor_pointer()
                                .w(px(26.0))
                                .h(px(26.0))
                                .rounded(px(RADIUS_CHECK))
                                .hover({
                                    let h = pal.bg_elevated;
                                    move |s| s.bg(h)
                                })
                                .active({
                                    let a = pal.bg_elevated_hover;
                                    move |s| s.bg(a)
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .tooltip(text_tooltip(t(lang, "resetBandTitle")))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if let Some((edit_idx, _)) = this.editing_band_cell {
                                        if edit_idx == idx {
                                            this.cancel_band_cell_edit(cx);
                                        } else {
                                            this.commit_band_cell_edit(false, window, cx);
                                        }
                                    }
                                    if let Some(mut next) = this.active_peq_bands_cloned() {
                                        let caps = this
                                            .active_device()
                                            .and_then(|d| d.capabilities.as_ref())
                                            .cloned();
                                        if let Some(band) = next.get_mut(idx) {
                                            band.enabled = true;
                                            band.filter_type = FilterType::PK;
                                            band.gain = 0.0;
                                            band.q = 1.0;
                                            if let Some(c) = caps.as_ref() {
                                                c.normalize_band_limits(idx, band);
                                            }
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
                                .rounded(px(RADIUS_CHECK))
                                .hover({
                                    let h = pal.bg_elevated;
                                    move |s| s.bg(h)
                                })
                                .active({
                                    let a = pal.bg_elevated_hover;
                                    move |s| s.bg(a)
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .tooltip(text_tooltip(t(lang, "copyBandTitle")))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if this.editing_band_cell.is_some() {
                                        this.commit_band_cell_edit(false, window, cx);
                                    }
                                    if let Some(mut next) = this.active_peq_bands_cloned() {
                                        let Some(src) = next.get(idx).cloned() else {
                                            return;
                                        };
                                        if let Some(empty_idx) =
                                            next.iter().enumerate().position(|(i, x)| {
                                                i != idx
                                                    && x.gain.abs() < 0.01
                                                    && x.filter_type == FilterType::PK
                                            })
                                        {
                                            let orig_index = next[empty_idx].index;
                                            let caps = this
                                                .active_device()
                                                .and_then(|d| d.capabilities.as_ref())
                                                .cloned();
                                            next[empty_idx] = PeqBand {
                                                index: orig_index,
                                                enabled: true,
                                                ..src
                                            };
                                            if let Some(c) = caps.as_ref() {
                                                c.normalize_band_limits(
                                                    empty_idx,
                                                    &mut next[empty_idx],
                                                );
                                            }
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
                        )
                        .when(
                            supports_custom_bands
                                && active_bands.len()
                                    > audioflow_core::soft_eq::MIN_SOFT_EQ_BAND_COUNT,
                            |el| {
                                el.child(
                                    div()
                                        .id(SharedString::from(format!("b-del-{idx}")))
                                        .cursor_pointer()
                                        .w(px(26.0))
                                        .h(px(26.0))
                                        .rounded(px(RADIUS_CHECK))
                                        .hover({
                                            let hover = pal.danger_soft;
                                            move |s| s.bg(hover)
                                        })
                                        .active({
                                            let active = pal.danger.opacity(0.24);
                                            move |s| s.bg(active)
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .tooltip(text_tooltip(t(lang, "removeBand")))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.remove_soft_eq_band(idx, cx);
                                        }))
                                        .child(lucide_icon(IconName::Trash, 12.0, pal.danger)),
                                )
                            },
                        ),
                ),
        );

        table = table.child(row_wrap);
    }

    let count = active_bands.len();
    let all_enabled = !active_bands.is_empty() && active_bands.iter().all(|band| band.enabled);
    let can_add = supports_custom_bands && count < audioflow_core::soft_eq::MAX_SOFT_EQ_BAND_COUNT;
    let count_text = if supports_custom_bands {
        format!(
            "{} / {} {}",
            count,
            audioflow_core::soft_eq::MAX_SOFT_EQ_BAND_COUNT,
            t(lang, "band")
        )
    } else {
        format!("{} {}", count, t(lang, "band"))
    };
    table = table.child(
        div()
            .px(px(10.0))
            .pt(px(10.0))
            .pb(px(4.0))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(FONT_CAPTION))
                    .text_color(pal.text_muted)
                    .child(lucide_icon(IconName::SlidersVertical, 13.0, pal.text_muted))
                    .child(count_text),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        subtle_tool_btn(
                            "peq-toggle-all",
                            Some(if all_enabled {
                                IconName::EyeOff
                            } else {
                                IconName::Eye
                            }),
                            if all_enabled {
                                t(lang, "disableAllBands")
                            } else {
                                t(lang, "enableAllBands")
                            },
                            false,
                            pal,
                        )
                        .when(peq_locked, |el| el.opacity(0.42).cursor_default())
                        .when(!peq_locked, |el| {
                            el.on_click(cx.listener(move |this, _, _, cx| {
                                this.set_all_peq_bands_enabled(!all_enabled, cx);
                            }))
                        }),
                    )
                    .child(
                        subtle_tool_btn(
                            "peq-flat",
                            Some(IconName::RotateCcw),
                            t(lang, "flat"),
                            false,
                            pal,
                        )
                        .when(peq_locked, |el| el.opacity(0.42).cursor_default())
                        .when(!peq_locked, |el| {
                            el.on_click(cx.listener(|this, _, _, cx| {
                                this.peq_flat(cx);
                            }))
                        }),
                    )
                    .when(supports_custom_bands, |el| {
                        el.child(toolbar_divider(pal, 16.0)).child(
                            subtle_tool_btn(
                                "soft-eq-add-band",
                                Some(IconName::Plus),
                                t(lang, "addBand"),
                                false,
                                pal,
                            )
                            .when(!can_add || peq_locked, |el| {
                                el.opacity(0.42).cursor_default()
                            })
                            .when(can_add && !peq_locked, |el| {
                                el.on_click(cx.listener(|this, _, _, cx| {
                                    this.add_soft_eq_band(cx);
                                }))
                            }),
                        )
                    }),
            ),
    );

    table
}
