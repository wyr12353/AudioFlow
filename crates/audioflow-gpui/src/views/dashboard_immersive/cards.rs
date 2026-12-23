use super::*;
use crate::theme::{
    FONT_BODY, FONT_SECTION, LINE_BODY, LINE_CAPTION, LINE_SECTION, RADIUS_INNER, SPACE_3, SPACE_4,
    SPACE_5,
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
            .px(px(20.0))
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
                                    .line_height(px(22.0))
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
                    .child(
                        action_btn_with_icon(
                            "luna-recheck",
                            IconName::RefreshCw,
                            t(lang, "softEqRecheckBtn"),
                            false,
                            pal,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.refresh_devices(cx);
                        })),
                    ),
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
    if dev.capabilities.is_some() {
        return None;
    }
    let status = dev.soft_eq_status.as_ref()?;
    let lang = app.lang();
    let is_glass = glass.is_some();
    let container = if let Some((backdrop_bounds, blurred_backdrop)) = glass {
        immersive_glass_box_blurred(pal, backdrop_bounds, blurred_backdrop)
            .px(px(SPACE_5))
            .py(px(SPACE_4))
    } else {
        card_box(pal)
    };

    let mut card = container.flex().flex_col().gap(px(SPACE_4)).child(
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
                    )
                    .child({
                        let (label, bg, fg) = soft_eq_status_badge(lang, status, pal);
                        pill(label, bg, fg)
                    }),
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
        let mut actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.0));
        if !status.engine_installed {
            actions = actions.child(
                action_btn("install-soft-eq", t(lang, "softEqInstallBtn"), true, pal).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.install_soft_eq(cx);
                    }),
                ),
            );
        } else if status.endpoint_enabled {
            actions = actions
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
            actions = actions
                .child(
                    action_btn("install-soft-eq", t(lang, "softEqInstallBtn"), true, pal).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.install_soft_eq(cx);
                        }),
                    ),
                )
                .child(
                    danger_btn(
                        "remove-soft-eq-engine",
                        t(lang, "softEqUninstallEngine"),
                        pal,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.uninstall_soft_eq_engine(cx);
                    })),
                );
        }
        actions = actions.child(
            action_btn_with_icon(
                "recheck-soft-eq",
                IconName::RefreshCw,
                t(lang, "softEqRecheckBtn"),
                false,
                pal,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.refresh_devices(cx);
            })),
        );
        card = card.child(actions).when(!status.engine_installed, |el| {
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
    let mut any = false;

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
        if matches!(&spec.kind, ExtraControlKind::Action) {
            any = true;
            let entity = cx.entity().downgrade();
            let endpoint_id = dev.endpoint_id.clone();
            let device_name = dev.name.clone();
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .min_h(px(56.0))
                    .pt(px(18.0))
                    .pb(px(10.0))
                    .child(danger_btn("factory-reset-action", label, pal).on_click(
                        move |_, _, cx| {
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
                        },
                    )),
            );
            continue;
        }
        let Some(&cur_val) = hw.extra_values.get(&spec.key) else {
            continue;
        };
        any = true;
        let key = spec.key.clone();
        let reloads = spec.reloads_state;

        match &spec.kind {
            ExtraControlKind::Toggle => {
                let entity = cx.entity().downgrade();
                let k = key.clone();
                let anim_key = format!("extra-tog-{key}");
                let labels = vec![
                    (
                        format!("extra-{key}-off"),
                        SharedString::from(t(lang, "ledOff")),
                    ),
                    (
                        format!("extra-{key}-on"),
                        SharedString::from(t(lang, "ledOn")),
                    ),
                ];
                let seg = animated_pill_segmented(
                    &anim_key,
                    &labels,
                    if cur_val != 0 { 1 } else { 0 },
                    true,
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
                    div()
                        .grid()
                        .grid_cols(3)
                        .gap(px(18.0))
                        .items_center()
                        .py(px(14.0))
                        .border_t_1()
                        .border_color(pal.border_subtle)
                        .child(
                            div()
                                .col_span(1)
                                .text_size(px(FONT_SUB))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(label),
                        )
                        .child(div().col_span(2).child(seg)),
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
                    true,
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
                    div()
                        .grid()
                        .grid_cols(3)
                        .gap(px(18.0))
                        .items_center()
                        .py(px(14.0))
                        .border_t_1()
                        .border_color(pal.border_subtle)
                        .child(
                            div()
                                .col_span(1)
                                .text_size(px(FONT_BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(label),
                        )
                        .child(div().col_span(2).child(seg)),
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
                    div()
                        .grid()
                        .grid_cols(3)
                        .gap(px(18.0))
                        .items_center()
                        .py(px(14.0))
                        .border_t_1()
                        .border_color(pal.border_subtle)
                        .child(
                            div()
                                .col_span(1)
                                .text_size(px(FONT_SUB))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(label),
                        )
                        .child(
                            div()
                                .col_span(2)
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
                                        .min_w(px(72.0))
                                        .text_right()
                                        .text_size(px(FONT_SUB))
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

    if any {
        Some(rows.into_any_element())
    } else {
        None
    }
}
