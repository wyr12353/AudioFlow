use super::*;
use crate::theme::{
    FONT_BODY, FONT_SECTION, LINE_BODY, LINE_CAPTION, LINE_SECTION, RADIUS_INNER, SPACE_3, SPACE_4,
};
use crate::views::widgets::{
    action_btn_with_icon, refresh_icon_canvas, soft_eq_progress_label,
};

pub fn render_luna_guide_card(
    app: &AudioFlowApp,
    dev: &UnifiedDevice,
    pal: &AppPalette,
    glass: Option<GlassBackdrop>,
    cx: &mut Context<AudioFlowApp>,
) -> Option<AnyElement> {
    let candidate = audioflow_core::libusb0_driver::needs_libusb0_guide(dev)?;
    let lang = app.lang();
    let busy = app.libusb0_busy;
    let vid = candidate.vid;
    let pid = candidate.pid;
    let container_id = dev.container_id.clone();
    let container = if let Some((backdrop_bounds, blurred_backdrop)) = glass {
        immersive_glass_box_blurred(pal, backdrop_bounds, blurred_backdrop)
            .px(px(22.0))
            .py(px(18.0))
    } else {
        card_box(pal)
    };
    Some(
        container
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .items_start()
                    .gap(px(14.0))
                    .child(
                        div()
                            .w(px(40.0))
                            .h(px(40.0))
                            .rounded(px(RADIUS_INNER))
                            .bg(pal.soft_eq_soft)
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .child(lucide_icon(IconName::Cpu, 18.0, pal.soft_eq)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .text_size(px(FONT_SECTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(t(lang, "libusb0GuideTitle")),
                                    )
                                    .child(pill(
                                        format!(
                                            "{} ({:04X}:{:04X})",
                                            candidate.display_name, vid, pid
                                        ),
                                        pal.accent_soft,
                                        pal.accent,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(FONT_BODY))
                                    .line_height(px(LINE_BODY))
                                    .text_color(pal.text_secondary)
                                    .child(crate::i18n::t_fmt(
                                        lang,
                                        "libusb0GuideDesc",
                                        &[("{model}", candidate.display_name)],
                                    )),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        action_btn(
                            "libusb0-builtin-install",
                            if busy {
                                t(lang, "libusb0InstallingBtn")
                            } else {
                                t(lang, "libusb0InstallBtn")
                            },
                            true,
                            pal,
                        )
                        .when(busy, |el| el.opacity(0.6).cursor_default())
                        .when(!busy, |el| {
                            el.on_click(cx.listener(move |this, _, _, cx| {
                                this.install_builtin_libusb0_driver(
                                    vid,
                                    pid,
                                    container_id.clone(),
                                    cx,
                                );
                            }))
                        }),
                    )
                    .child({
                        let recheck_busy = app.busy || busy;
                        action_btn_with_icon(
                            "luna-recheck",
                            IconName::RefreshCw,
                            t(lang, "softEqRecheckBtn"),
                            false,
                            pal,
                        )
                        .when(recheck_busy, |el| el.opacity(0.55).cursor_default())
                        .when(!recheck_busy, |el| {
                            el.on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_devices(cx);
                            }))
                        })
                    }),
            )
            .into_any_element(),
    )
}
pub fn render_soft_eq_card(
    app: &AudioFlowApp,
    dev: &UnifiedDevice,
    pal: &AppPalette,
    glass: Option<GlassBackdrop>,
    cx: &mut Context<AudioFlowApp>,
) -> Option<AnyElement> {
    if dev
        .capabilities
        .as_ref()
        .is_some_and(|c| c.peq_bands > 0)
    {
        return None;
    }
    let status = dev.soft_eq_status.as_ref()?;
    let lang = app.lang();
    let is_glass = glass.is_some();
    let container = if let Some((backdrop_bounds, blurred_backdrop)) = glass {
        immersive_glass_box_blurred(pal, backdrop_bounds, blurred_backdrop)
            .px(px(22.0))
            .py(px(18.0))
    } else {
        card_box(pal)
    };

    let (status_label, status_bg, status_fg) = soft_eq_status_badge(lang, status, pal);
    let status_badge = pill(status_label, status_bg, status_fg)
        .h(px(22.0))
        .px(px(9.0))
        .border_1()
        .border_color(pal.border_subtle)
        .flex_shrink_0();

    let mut card = container.flex().flex_col().gap(px(SPACE_3)).child(
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_wrap()
            .items_start()
            .gap(px(SPACE_3))
            .child(
                div()
                    .w(px(40.0))
                    .h(px(40.0))
                    .flex_shrink_0()
                    .rounded(px(RADIUS_INNER))
                    .bg(pal.soft_eq_soft)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(lucide_icon(IconName::SlidersVertical, 18.0, pal.soft_eq)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(200.0))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(FONT_SECTION))
                                    .line_height(px(LINE_SECTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(if status.engine_installed {
                                        t(lang, "softEqSetupEnableTitle")
                                    } else {
                                        t(lang, "softEqSetupInstallTitle")
                                    }),
                            )
                            .child(status_badge),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_BODY))
                            .line_height(px(LINE_BODY))
                            .text_color(pal.text_secondary)
                            .child(if status.engine_installed {
                                t(lang, "softEqSetupEnableDesc")
                            } else {
                                t(lang, "softEqSetupInstallDesc")
                            }),
                    ),
            ),
    );

    if let Some(prog) = &app.soft_eq_progress {
        let stage_label = soft_eq_progress_label(lang, prog);
        let spin_icon = app
            .anim
            .refresh_spin_angle("soft-eq-progress", true)
            .map(|angle| refresh_icon_canvas(angle, 14.0, pal.soft_eq));
        card = card.child(
            div()
                .px(px(SPACE_4))
                .py(px(SPACE_3))
                .rounded(px(RADIUS_INNER))
                .bg(if is_glass {
                    pal.glass_recessed
                } else {
                    pal.bg_elevated
                })
                .border_1()
                .border_color(pal.border_subtle)
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    spin_icon
                        .unwrap_or_else(|| lucide_icon(IconName::SlidersVertical, 14.0, pal.soft_eq)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(FONT_BODY))
                        .line_height(px(LINE_BODY))
                        .text_color(pal.text_primary)
                        .child(stage_label),
                ),
        );
    } else {
        let mut primary_actions = div().flex().flex_wrap().items_center().gap(px(8.0));
        let mut trailing_danger: Option<AnyElement> = None;

        if !status.engine_installed {
            primary_actions = primary_actions.child(
                action_btn("install-soft-eq", t(lang, "softEqInstallBtn"), true, pal).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.install_soft_eq(cx);
                    }),
                ),
            );
        } else if status.endpoint_enabled {
            primary_actions = primary_actions
                .child(
                    action_btn("repair-soft-eq", t(lang, "softEqRepairDevice"), true, pal)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.install_soft_eq(cx);
                        })),
                )
                .child(
                    action_btn("remove-soft-eq", t(lang, "softEqRemoveDevice"), false, pal)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.remove_soft_eq_device(cx);
                        })),
                );
        } else {
            primary_actions = primary_actions.child(
                action_btn("install-soft-eq", t(lang, "softEqInstallBtn"), true, pal).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.install_soft_eq(cx);
                    }),
                ),
            );
            trailing_danger = Some(
                danger_btn(
                    "remove-soft-eq-engine",
                    t(lang, "softEqUninstallEngine"),
                    pal,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.uninstall_soft_eq_engine(cx);
                }))
                .into_any_element(),
            );
        }
        let recheck_busy = app.busy || app.libusb0_busy;
        primary_actions = primary_actions.child(
            action_btn_with_icon(
                "recheck-soft-eq",
                IconName::RefreshCw,
                t(lang, "softEqRecheckBtn"),
                false,
                pal,
            )
            .when(recheck_busy, |el| el.opacity(0.55).cursor_default())
            .when(!recheck_busy, |el| {
                el.on_click(cx.listener(|this, _, _, cx| {
                    this.refresh_devices(cx);
                }))
            }),
        );

        let actions_row = div()
            .pt(px(2.0))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(primary_actions)
            .when_some(trailing_danger, |el, btn| el.child(btn));

        card = card.child(actions_row).when(!status.engine_installed, |el| {
            el.child(
                div()
                    .text_size(px(FONT_CAPTION))
                    .line_height(px(LINE_CAPTION))
                    .text_color(pal.text_muted)
                    .child(t(lang, "softEqInstallTempHint")),
            )
        });
    }

    Some(card.into_any_element())
}

pub fn render_extra_controls_immersive(
    app: &AudioFlowApp,
    dev: &UnifiedDevice,
    pal: &AppPalette,
    glass: bool,
    first_needs_border: bool,
    narrow: bool,
    cx: &mut Context<AudioFlowApp>,
) -> Option<AnyElement> {
    let caps = dev.capabilities.as_ref()?;
    let hw = app.draft_hw.as_ref()?;
    if caps.extra_controls.is_empty() {
        return None;
    }
    let zh = is_chinese_lang(app.lang());
    let lang = app.lang();
    let mut rows = div().flex().flex_col();
    let mut row_count = 0usize;

    for spec in &caps.extra_controls {
        if !app.settings.dashboard_show_amp
            && spec.key != "hw_volume"
            && !matches!(&spec.kind, ExtraControlKind::Action)
        {
            continue;
        }
        let label = if zh {
            spec.label_zh.clone()
        } else {
            spec.label_en.clone()
        };
        let needs_border = row_count > 0 || first_needs_border;
        if matches!(&spec.kind, ExtraControlKind::Action) {
            row_count += 1;
            let entity = cx.entity().downgrade();
            let endpoint_id = dev.endpoint_id.clone();
            let device_name = dev.name.clone();
            let action_busy = app.hw_saving || app.peq_saving;
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .min_h(px(52.0))
                    .pt(px(14.0))
                    .pb(px(6.0))
                    .when(needs_border, |el| {
                        el.border_t_1().border_color(pal.border_subtle)
                    })
                    .child(
                        danger_btn(
                            SharedString::from(format!("extra-action-{}", spec.key)),
                            label,
                            pal,
                        )
                        .when(action_busy, |el| el.opacity(0.5).cursor_default())
                        .when(!action_busy, |el| {
                            el.on_click(move |_, _, cx| {
                                let _ = entity.update(cx, |this, cx| {
                                    if this.hw_saving || this.peq_saving {
                                        return;
                                    }
                                    this.open_modal(
                                        ActiveModal::ConfirmFactoryReset {
                                            endpoint_id: endpoint_id.clone(),
                                            device_name: device_name.clone(),
                                        },
                                        cx,
                                    );
                                });
                            })
                        }),
                    ),
            );
            continue;
        }
        let Some(&cur_val) = hw.extra_values.get(&spec.key) else {
            continue;
        };
        row_count += 1;
        let key = spec.key.clone();
        let reloads = spec.reloads_state;
        let make_row = || {
            if narrow {
                div().flex().flex_col().gap(px(8.0))
            } else {
                div().grid().grid_cols(3).gap(px(18.0)).items_center()
            }
        };
        let label_el = div()
            .when(!narrow, |el| el.col_span(1))
            .min_w(px(0.0))
            .overflow_hidden()
            .truncate()
            .text_size(px(FONT_SUB))
            .font_weight(FontWeight::MEDIUM)
            .text_color(pal.text_secondary)
            .child(label);

        match &spec.kind {
            ExtraControlKind::Toggle => {
                let entity = cx.entity().downgrade();
                let k = key.clone();
                let anim_key = format!("extra-tog-{key}");
                let labels = vec![
                    (format!("extra-{key}-off"), t(lang, "ledOff")),
                    (format!("extra-{key}-on"), t(lang, "ledOn")),
                ];
                let seg = animated_pill_segmented(
                    &anim_key,
                    &labels,
                    if cur_val != 0 { 1 } else { 0 },
                    glass,
                    false,
                    false,
                    &app.anim,
                    pal,
                    move |idx, _, cx| {
                        let _ = entity.update(cx, |this, cx| {
                            let mut patch = HardwareControlsPatch::default();
                            patch.extra_values.insert(k.clone(), idx as i32);
                            this.apply_hw_patch(patch, false, reloads, false, cx);
                        });
                    },
                );
                rows = rows.child(
                    make_row()
                        .py(px(14.0))
                        .when(needs_border, |el| {
                            el.border_t_1().border_color(pal.border_subtle)
                        })
                        .child(label_el)
                        .child(div().when(!narrow, |el| el.col_span(2)).child(seg)),
                );
            }
            ExtraControlKind::Select { options } => {
                let entity = cx.entity().downgrade();
                let k = key.clone();
                let opts_vals: Vec<i32> = options.iter().map(|o| o.value).collect();
                let active_idx = opts_vals.iter().position(|&v| v == cur_val).unwrap_or(0);
                let labels: Vec<(String, SharedString)> = options
                    .iter()
                    .map(|o| {
                        (
                            format!("extra-{key}-{}", o.value),
                            SharedString::from(o.label.clone()),
                        )
                    })
                    .collect();
                let anim_key = format!("extra-sel-{key}");
                let seg = animated_pill_segmented(
                    &anim_key,
                    &labels,
                    active_idx,
                    glass,
                    options.len() > 3,
                    false,
                    &app.anim,
                    pal,
                    move |idx, _, cx| {
                        if let Some(&val) = opts_vals.get(idx) {
                            let _ = entity.update(cx, |this, cx| {
                                let mut patch = HardwareControlsPatch::default();
                                patch.extra_values.insert(k.clone(), val);
                                this.apply_hw_patch(patch, false, reloads, false, cx);
                            });
                        }
                    },
                );
                rows = rows.child(
                    make_row()
                        .py(px(14.0))
                        .when(needs_border, |el| {
                            el.border_t_1().border_color(pal.border_subtle)
                        })
                        .child(label_el)
                        .child(div().when(!narrow, |el| el.col_span(2)).child(seg)),
                );
            }
            ExtraControlKind::Slider {
                min,
                max,
                step,
                scale,
                unit,
            } => {
                let display_val = if *scale != 0.0 && (*scale - 1.0).abs() > 1e-4 {
                    format!("{:.1} {}", cur_val as f32 * *scale, unit)
                } else if key == "hw_volume" && unit.trim().is_empty() {
                    format!("{cur_val} / {max}")
                } else {
                    format!("{cur_val} {unit}").trim().to_string()
                };
                let entity = cx.entity().downgrade();
                let k = key.clone();
                rows = rows.child(
                    make_row()
                        .py(px(14.0))
                        .when(needs_border, |el| {
                            el.border_t_1().border_color(pal.border_subtle)
                        })
                        .child(label_el)
                        .child(
                            div()
                                .when(!narrow, |el| el.col_span(2))
                                .min_w(px(0.0))
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(div().flex_1().child(interactive_slider(
                                    SharedString::from(format!("extra-slider-{key}")),
                                    cur_val as f32,
                                    *min as f32,
                                    *max as f32,
                                    (*step).max(1) as f32,
                                    None,
                                    pal,
                                    move |v, _, cx| {
                                        let _ = entity.update(cx, |this, cx| {
                                            let mut patch = HardwareControlsPatch::default();
                                            patch.extra_values.insert(k.clone(), v.round() as i32);
                                            this.apply_hw_patch(patch, false, reloads, true, cx);
                                        });
                                    },
                                )))
                                .child(
                                    div()
                                        .min_w(px(68.0))
                                        .flex_shrink_0()
                                        .text_right()
                                        .font_family(FONT_MONO)
                                        .text_size(px(FONT_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(display_val),
                                ),
                        ),
                );
            }
            ExtraControlKind::Action => {}
        }
    }

    if row_count > 0 {
        Some(rows.into_any_element())
    } else {
        None
    }
}

/// Renders AudioFlow DSP acoustic enhancements (Soft Limiter, BS2B Crossfeed,
/// Channel Mode, Soft L/R Balance, and ISO-226 Dynamic Equal-Loudness) for
/// pure Soft EQ endpoints and hybrid 0-PEQ hardware DACs.
pub fn render_soft_dsp_extras_card(
    app: &AudioFlowApp,
    dev: &UnifiedDevice,
    pal: &AppPalette,
    glass: Option<GlassBackdrop>,
    narrow: bool,
    cx: &mut Context<AudioFlowApp>,
) -> Option<AnyElement> {
    let caps = dev.capabilities.as_ref()?;
    if !caps.uses_soft_eq_peq() {
        return None;
    }
    let hw = app.draft_hw.as_ref()?;
    let extras = hw.soft_dsp_extras;
    let lang = app.lang();
    let is_glass = glass.is_some();

    let container = if let Some((backdrop_bounds, blurred_backdrop)) = glass {
        immersive_glass_box_blurred(pal, backdrop_bounds, blurred_backdrop)
            .px(px(22.0))
            .py(px(18.0))
    } else {
        card_box(pal)
    };

    let dsp_busy = app.soft_eq_progress.is_some();
    let cf_labels = [
        ("soft-cf-0".to_string(), t(lang, "off")),
        ("soft-cf-1".to_string(), SharedString::new_static("BS2B")),
        ("soft-cf-2".to_string(), SharedString::new_static("Chu Moy")),
        ("soft-cf-3".to_string(), SharedString::new_static("Meier")),
    ];
    let ent_cf = cx.entity().downgrade();
    let cf_seg = animated_pill_segmented(
        "soft-dsp-crossfeed",
        &cf_labels,
        (extras.crossfeed_mode as usize).min(3),
        is_glass,
        true,
        false,
        &app.anim,
        pal,
        move |idx, _, cx| {
            let mut next = extras;
            next.crossfeed_mode = idx as u8;
            let _ = ent_cf.update(cx, |this, cx| this.update_soft_dsp_extras(next, cx));
        },
    );

    let ch_labels = [
        ("soft-ch-0".to_string(), t(lang, "softDspStereo")),
        ("soft-ch-1".to_string(), t(lang, "softDspMono")),
        ("soft-ch-2".to_string(), t(lang, "softDspSwap")),
    ];
    let ent_ch = cx.entity().downgrade();
    let ch_seg = animated_pill_segmented(
        "soft-dsp-channel",
        &ch_labels,
        (extras.channel_mode as usize).min(2),
        is_glass,
        false,
        false,
        &app.anim,
        pal,
        move |idx, _, cx| {
            let mut next = extras;
            next.channel_mode = idx as u8;
            let _ = ent_ch.update(cx, |this, cx| this.update_soft_dsp_extras(next, cx));
        },
    );

    let bal_label = if extras.balance_db.abs() < 0.05 {
        t(lang, "balanceCenter").to_string()
    } else if extras.balance_db < 0.0 {
        format!("L {:.1} dB", -extras.balance_db)
    } else {
        format!("R {:.1} dB", extras.balance_db)
    };
    let ent_bal = cx.entity().downgrade();
    let ent_loud_str = cx.entity().downgrade();
    let ent_loud_ref = cx.entity().downgrade();

    let row_grid = |narrow_flag: bool| {
        if narrow_flag {
            div().flex().flex_col().gap(px(8.0))
        } else {
            div().grid().grid_cols(3).gap(px(18.0)).items_center()
        }
    };

    let mut card = container
        .when(dsp_busy, |el| el.opacity(0.6))
        .flex()
        .flex_col()
        .child(
            div()
                .pb(px(14.0))
                .border_b_1()
                .border_color(pal.border_subtle)
                .flex()
                .flex_wrap()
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
                        .child(lucide_icon(IconName::Sparkles, 16.0, pal.soft_eq))
                        .child(
                            div()
                                .min_w(px(0.0))
                                .truncate()
                                .text_size(px(FONT_SECTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(t(lang, "softDspTitle")),
                        ),
                )
                .child(pill(
                    if dev.is_hybrid_soft_eq_dac() {
                        t(lang, "softDspHybridBadge")
                    } else {
                        SharedString::new_static("AudioFlow DSP")
                    },
                    pal.soft_eq_soft,
                    pal.soft_eq,
                )),
        )
        // Row 1: Soft Limiter toggle + Dynamic Loudness toggle
        .child(
            div()
                .py(px(12.0))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(16.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(220.0))
                        .max_w_full()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(animated_toggle_switch(
                            "soft-dsp-limiter",
                            extras.limiter_enabled,
                            &app.anim,
                            pal,
                            cx.listener(move |this, next_on, _, cx| {
                                let mut next = extras;
                                next.limiter_enabled = *next_on;
                                this.update_soft_dsp_extras(next, cx);
                            }),
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(px(FONT_SUB))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child(t(lang, "softDspLimiterLabel")),
                                )
                                .child(
                                    div()
                                        .text_size(px(FONT_MICRO))
                                        .text_color(pal.text_muted)
                                        .child(t(lang, "softDspLimiterDesc")),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(220.0))
                        .max_w_full()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(animated_toggle_switch(
                            "soft-dsp-loudness",
                            extras.loudness_enabled,
                            &app.anim,
                            pal,
                            cx.listener(move |this, next_on, _, cx| {
                                let mut next = extras;
                                next.loudness_enabled = *next_on;
                                this.update_soft_dsp_extras(next, cx);
                            }),
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(px(FONT_SUB))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child(t(lang, "softDspLoudnessLabel")),
                                )
                                .child(
                                    div()
                                        .text_size(px(FONT_MICRO))
                                        .text_color(pal.text_muted)
                                        .child(t(lang, "softDspLoudnessDesc")),
                                ),
                        ),
                ),
        )
        // Row 2: BS2B Crossfeed
        .child(
            row_grid(narrow)
                .py(px(12.0))
                .border_t_1()
                .border_color(pal.border_subtle)
                .child(
                    div()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(FONT_SUB))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(t(lang, "softDspCrossfeedLabel")),
                )
                .child(
                    div()
                        .when(!narrow, |el| el.col_span(2))
                        .min_w(px(0.0))
                        .child(cf_seg.w_full()),
                ),
        )
        // Row 3: Channel Mode
        .child(
            row_grid(narrow)
                .py(px(12.0))
                .border_t_1()
                .border_color(pal.border_subtle)
                .child(
                    div()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(FONT_SUB))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(t(lang, "softDspChannelModeLabel")),
                )
                .child(
                    div()
                        .when(!narrow, |el| el.col_span(2))
                        .min_w(px(0.0))
                        .child(ch_seg.w_full()),
                ),
        )
        // Row 4: Soft L/R Balance (attenuation-only)
        .child(
            row_grid(narrow)
                .py(px(12.0))
                .border_t_1()
                .border_color(pal.border_subtle)
                .child(
                    div()
                        .min_w(px(0.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .min_w(px(0.0))
                                .truncate()
                                .text_size(px(FONT_SUB))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(t(lang, "softDspBalanceLabel")),
                        )
                        .child({
                            let hover_bg = pal.subtle_hover_bg();
                            let active_bg = pal.subtle_active_bg();
                            div()
                                .id("soft-dsp-bal-reset")
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(RADIUS_MINI))
                                .font_family(FONT_MONO)
                                .text_size(px(FONT_CAPTION))
                                .text_color(pal.accent)
                                .tooltip(text_tooltip(t(lang, "balanceCenter")))
                                .when(!dsp_busy, |el| {
                                    el.cursor_pointer()
                                        .hover(move |s| s.bg(hover_bg))
                                        .active(move |s| s.bg(active_bg))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let mut next = extras;
                                            next.balance_db = 0.0;
                                            this.update_soft_dsp_extras(next, cx);
                                        }))
                                })
                                .child(bal_label)
                        }),
                )
                .child(
                    div()
                        .when(!narrow, |el| el.col_span(2))
                        .min_w(px(0.0))
                        .child(interactive_slider_with_ticks(
                            "soft-dsp-bal-slider",
                            extras.balance_db,
                            -12.0,
                            12.0,
                            0.5,
                            pal,
                            move |v, _, cx| {
                                let mut next = extras;
                                next.balance_db = (v * 2.0).round() / 2.0;
                                let _ = ent_bal.update(cx, |this, cx| {
                                    this.update_soft_dsp_extras(next, cx);
                                });
                            },
                        )),
                ),
        );

    if extras.loudness_enabled {
        let strength_pct = (extras.loudness_strength * 100.0).round() as i32;
        let ref_pct = (extras.loudness_ref_volume * 100.0).round() as i32;
        card = card
            .child(
                row_grid(narrow)
                    .py(px(10.0))
                    .border_t_1()
                    .border_color(pal.border_subtle)
                    .child(
                        div()
                            .min_w(px(0.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_size(px(FONT_SUB))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(t(lang, "softDspLoudnessStrength")),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .font_family(FONT_MONO)
                                    .text_size(px(FONT_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(format!("{strength_pct}%")),
                            ),
                    )
                    .child(
                        div()
                            .when(!narrow, |el| el.col_span(2))
                            .min_w(px(0.0))
                            .child(interactive_slider(
                                "soft-dsp-loud-strength",
                                extras.loudness_strength,
                                0.0,
                                1.0,
                                0.05,
                                None,
                                pal,
                                move |v, _, cx| {
                                    let mut next = extras;
                                    next.loudness_strength = v;
                                    let _ = ent_loud_str.update(cx, |this, cx| {
                                        this.update_soft_dsp_extras(next, cx);
                                    });
                                },
                            )),
                    ),
            )
            .child(
                row_grid(narrow)
                    .py(px(10.0))
                    .border_t_1()
                    .border_color(pal.border_subtle)
                    .child(
                        div()
                            .min_w(px(0.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_size(px(FONT_SUB))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(t(lang, "softDspLoudnessRef")),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .font_family(FONT_MONO)
                                    .text_size(px(FONT_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(format!("{ref_pct}%")),
                            ),
                    )
                    .child(
                        div()
                            .when(!narrow, |el| el.col_span(2))
                            .min_w(px(0.0))
                            .child(interactive_slider(
                                "soft-dsp-loud-ref",
                                extras.loudness_ref_volume,
                                0.20,
                                1.0,
                                0.05,
                                None,
                                pal,
                                move |v, _, cx| {
                                    let mut next = extras;
                                    next.loudness_ref_volume = v;
                                    let _ = ent_loud_ref.update(cx, |this, cx| {
                                        this.update_soft_dsp_extras(next, cx);
                                    });
                                },
                            )),
                    ),
            );
    }

    Some(card.into_any_element())
}
