use super::*;

pub(super) fn render_band_table(
    app: &AudioFlowApp,
    draft: &audioflow_core::model::HardwareState,
    caps: &audioflow_core::model::DriverCapabilities,
    lang: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> Div {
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
                    .tooltip(text_tooltip(t(lang, "sortBandsBtn")))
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
            .child(div().w(px(98.0))),
    );

    let supported_fts = if caps.filter_types.is_empty() {
        vec![FilterType::PK]
    } else {
        caps.filter_types.clone()
    };
    let gain_min = caps.peq_gain_min;
    let gain_max = caps.peq_gain_max;
    let q_max = caps.peq_q_max.unwrap_or(10.0);

    let active_bands = app.active_peq_bands(draft);
    for (idx, b) in active_bands.iter().enumerate() {
        let is_sel = idx == app.selected_band_idx;
        let is_solo = app.solo_band_idx == Some(idx);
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
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        this.selected_band_idx = idx;
                        if ev.click_count >= 2 && !is_pass {
                            if let Some(mut next) = this.active_peq_bands_cloned() {
                                if let Some(band) = next.get_mut(idx) {
                                    band.gain = 0.0;
                                    this.update_peq_bands(next, None, true, cx);
                                    return;
                                }
                            }
                        }
                        cx.notify();
                    }),
                )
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
                            if let Some(mut next) = this.active_peq_bands_cloned()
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
                                            this.active_peq_bands_cloned()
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
                                        this.active_peq_bands_cloned()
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
                                        this.active_peq_bands_cloned()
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
                                        this.active_peq_bands_cloned()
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
                                            this.active_peq_bands_cloned()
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
                                            this.active_peq_bands_cloned()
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
                                            this.active_peq_bands_cloned()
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
                                        this.active_peq_bands_cloned()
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
                                        this.active_peq_bands_cloned()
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
                                        this.active_peq_bands_cloned()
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
                        .w(px(98.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(4.0))
                        .child(
                            div()
                                .id(SharedString::from(format!("b-solo-{idx}")))
                                .cursor_pointer()
                                .w(px(24.0))
                                .h(px(24.0))
                                .rounded(px(5.0))
                                .bg(if is_solo {
                                    pal.warn
                                } else {
                                    transparent_black()
                                })
                                .hover({
                                    let h = if is_solo { pal.warn } else { pal.bg_elevated };
                                    move |s| s.bg(h)
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(if is_solo {
                                    pal.accent_contrast
                                } else {
                                    pal.text_muted
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.toggle_band_solo(idx, cx);
                                }))
                                .child("S"),
                        )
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
                                .tooltip(text_tooltip(t(lang, "resetBandTitle")))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(mut next) =
                                        this.active_peq_bands_cloned()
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
                                .tooltip(text_tooltip(t(lang, "copyBandTitle")))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(mut next) =
                                        this.active_peq_bands_cloned()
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

    table
}
