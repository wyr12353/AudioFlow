use super::*;
use crate::theme::{
    FONT_BODY, FONT_SECTION, LINE_BODY, LINE_CAPTION, LINE_SECTION, RADIUS_INNER, SPACE_3, SPACE_4,
};
use crate::views::widgets::{
    format_control_option_label, format_extra_control_label, refresh_icon_canvas,
    soft_eq_progress_label,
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
                        action_btn_opts(
                            "libusb0-builtin-install",
                            if busy {
                                t(lang, "libusb0InstallingBtn")
                            } else {
                                t(lang, "libusb0InstallBtn")
                            },
                            true,
                            busy,
                            pal,
                        )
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
                        action_btn_with_icon_opts(
                            "luna-recheck",
                            IconName::RefreshCw,
                            t(lang, "softEqRecheckBtn"),
                            false,
                            recheck_busy,
                            pal,
                        )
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

/// Recovery card displayed when a device's hardware control interface matched a driver
/// (`capabilities.is_some()`) but live `read_state()` failed (`draft_hw.is_none()`),
/// preventing the dashboard from turning into a blank void and surfacing the sanitized
/// failure reason with one-click retry & device inspector actions.
pub fn render_hw_read_failed_card(
    app: &AudioFlowApp,
    dev: &UnifiedDevice,
    pal: &AppPalette,
    glass: Option<GlassBackdrop>,
    cx: &mut Context<AudioFlowApp>,
) -> Option<AnyElement> {
    if dev.capabilities.is_none() || app.draft_hw.is_some() {
        return None;
    }
    if audioflow_core::libusb0_driver::needs_libusb0_guide(dev).is_some() {
        return None;
    }
    let lang = app.lang();
    let is_glass = glass.is_some();
    let busy = app.busy;
    let error_detail = dev
        .hardware_read_error
        .as_deref()
        .map(audioflow_core::diagnostics::sanitize_log_line)
        .filter(|s| !s.trim().is_empty());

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
                            .bg(pal.warn_soft)
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .child(lucide_icon(IconName::TriangleAlert, 18.0, pal.warn)),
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
                                    .text_size(px(FONT_SECTION))
                                    .line_height(px(LINE_SECTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(t(lang, "hwReadFailedTitle")),
                            )
                            .child(
                                div()
                                    .text_size(px(FONT_BODY))
                                    .line_height(px(LINE_BODY))
                                    .text_color(pal.text_secondary)
                                    .child(t(lang, "hwReadFailedDesc")),
                            ),
                    ),
            )
            .when_some(error_detail, |el, detail| {
                el.child(
                    div()
                        .w_full()
                        .px(px(12.0))
                        .py(px(9.0))
                        .rounded(px(RADIUS_MINI))
                        .bg(if is_glass {
                            pal.glass_recessed
                        } else {
                            pal.bg_elevated
                        })
                        .border_1()
                        .border_color(pal.border_subtle)
                        .font_family(FONT_MONO)
                        .text_size(px(FONT_CAPTION))
                        .line_height(px(LINE_CAPTION))
                        .text_color(pal.text_muted)
                        .child(detail),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        action_btn_with_icon_opts(
                            "hw-read-retry",
                            IconName::RefreshCw,
                            t(lang, "softEqRecheckBtn"),
                            true,
                            busy,
                            pal,
                        )
                        .when(!busy, |el| {
                            el.on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_devices(cx);
                            }))
                        }),
                    )
                    .child(
                        action_btn_with_icon_opts(
                            "hw-read-inspect",
                            IconName::Cpu,
                            t(lang, "diagInspectorBtn"),
                            false,
                            app.inspector_busy,
                            pal,
                        )
                        .when(!app.inspector_busy, |el| {
                            el.on_click(cx.listener(|this, _, _, cx| {
                                this.open_device_inspector_modal(cx);
                            }))
                        }),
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
    if dev.capabilities.as_ref().is_some_and(|c| c.peq_bands > 0) {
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
        .border_1()
        .border_color(pal.border_subtle);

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
        card =
            card.child(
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
                    .child(spin_icon.unwrap_or_else(|| {
                        lucide_icon(IconName::SlidersVertical, 14.0, pal.soft_eq)
                    }))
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
            action_btn_with_icon_opts(
                "recheck-soft-eq",
                IconName::RefreshCw,
                t(lang, "softEqRecheckBtn"),
                false,
                recheck_busy,
                pal,
            )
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

        card = card
            .child(actions_row)
            .when(!status.engine_installed, |el| {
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

fn is_secondary_extra_control(key: &str) -> bool {
    matches!(
        key,
        "fiio_hid_mode"
            | "fiio_brightness"
            | "fiio_screen_off"
            | "fiio_screen_rotation"
            | "fiio_language"
            | "fiio_theme"
            | "fiio_indicator"
            | "fiio_uac_mode"
            | "dx1_brightness"
            | "dx1_auto_standby"
            | "rme_auto_dark"
            | "rme_dim"
            | "hiby_spectrum"
            | "hiby_fan"
    )
}

#[allow(clippy::too_many_arguments)]
fn render_extra_control_value_row(
    app: &AudioFlowApp,
    spec: &audioflow_core::model::ExtraControlSpec,
    cur_val: i32,
    pal: &AppPalette,
    glass: bool,
    needs_border: bool,
    narrow: bool,
    cx: &mut Context<AudioFlowApp>,
) -> Option<AnyElement> {
    let lang = app.lang();
    let label = format_extra_control_label(spec, lang);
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
            Some(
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
                            .overflow_hidden()
                            .child(seg),
                    )
                    .into_any_element(),
            )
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
                        format_control_option_label(o, lang),
                    )
                })
                .collect();
            let control_el: AnyElement = if options.len() > 5 {
                let track_bg = if glass {
                    pal.glass_recessed
                } else {
                    pal.bg_canvas
                };
                let track_border = if glass {
                    pal.glass_border
                } else {
                    pal.border_subtle
                };
                let mut wrap = div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(4.0))
                    .p(px(4.0))
                    .rounded(px(RADIUS_CONTROL))
                    .bg(track_bg)
                    .border_1()
                    .border_color(track_border);
                let text_hover = pal.text_primary;
                let hover_bg = pal.subtle_hover_bg();
                let press_bg = pal.subtle_active_bg();
                for (idx, (id_str, opt_label)) in labels.into_iter().enumerate() {
                    let is_active = idx == active_idx;
                    let val = opts_vals[idx];
                    let ent = entity.clone();
                    let k_btn = k.clone();
                    wrap = wrap.child(
                        div()
                            .id(SharedString::from(id_str))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(RADIUS_MINI))
                            .bg(if is_active {
                                pal.accent
                            } else {
                                transparent_black()
                            })
                            .text_color(if is_active {
                                pal.accent_contrast
                            } else {
                                pal.text_secondary
                            })
                            .text_size(px(FONT_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .whitespace_nowrap()
                            .hover(move |s| {
                                if is_active {
                                    s
                                } else {
                                    s.text_color(text_hover).bg(hover_bg)
                                }
                            })
                            .active(move |s| if is_active { s } else { s.bg(press_bg) })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(move |_, _, cx| {
                                let _ = ent.update(cx, |this, cx| {
                                    let mut patch = HardwareControlsPatch::default();
                                    patch.extra_values.insert(k_btn.clone(), val);
                                    this.apply_hw_patch(patch, false, reloads, false, cx);
                                });
                            })
                            .child(opt_label),
                    );
                }
                wrap.into_any_element()
            } else {
                let anim_key = format!("extra-sel-{key}");
                animated_pill_segmented(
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
                )
                .into_any_element()
            };
            Some(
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
                            .overflow_hidden()
                            .child(control_el),
                    )
                    .into_any_element(),
            )
        }
        ExtraControlKind::Slider {
            min,
            max,
            step,
            scale,
            unit,
        } => {
            let unit_trimmed = unit.trim();
            let display_val = if *scale != 0.0 && (*scale - 1.0).abs() > 1e-4 {
                if unit_trimmed.is_empty() {
                    format!("{:.1}", cur_val as f32 * *scale)
                } else {
                    format!("{:.1} {unit_trimmed}", cur_val as f32 * *scale)
                }
            } else if matches!(key.as_str(), "hw_volume" | "fiio_vol_limit")
                && unit_trimmed.is_empty()
            {
                format!("{cur_val} / {max}")
            } else if unit_trimmed.is_empty() {
                format!("{cur_val}")
            } else {
                format!("{cur_val} {unit_trimmed}")
            };
            let entity = cx.entity().downgrade();
            let k = key.clone();
            Some(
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
                    )
                    .into_any_element(),
            )
        }
        ExtraControlKind::Action => None,
    }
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
    let lang = app.lang();

    let mut primary_items: Vec<(&audioflow_core::model::ExtraControlSpec, i32)> = Vec::new();
    let mut secondary_items: Vec<(&audioflow_core::model::ExtraControlSpec, i32)> = Vec::new();
    let mut action_specs: Vec<&audioflow_core::model::ExtraControlSpec> = Vec::new();

    for spec in &caps.extra_controls {
        if !app.settings.dashboard_show_amp
            && spec.key != "hw_volume"
            && !matches!(&spec.kind, ExtraControlKind::Action)
        {
            continue;
        }
        if matches!(&spec.kind, ExtraControlKind::Action) {
            action_specs.push(spec);
            continue;
        }
        let Some(&cur_val) = hw.extra_values.get(&spec.key) else {
            continue;
        };
        if is_secondary_extra_control(&spec.key) {
            secondary_items.push((spec, cur_val));
        } else {
            primary_items.push((spec, cur_val));
        }
    }

    let collapse_secondary = secondary_items.len() >= 2 && !primary_items.is_empty();
    let mut rows = div().flex().flex_col();
    let mut row_count = 0usize;

    if !collapse_secondary {
        // Keep original order when there aren't enough secondary items to justify a fold group.
        for spec in &caps.extra_controls {
            if !app.settings.dashboard_show_amp && spec.key != "hw_volume" {
                continue;
            }
            if matches!(&spec.kind, ExtraControlKind::Action) {
                continue;
            }
            let Some(&cur_val) = hw.extra_values.get(&spec.key) else {
                continue;
            };
            let needs_border = row_count > 0 || first_needs_border;
            if let Some(el) = render_extra_control_value_row(
                app,
                spec,
                cur_val,
                pal,
                glass,
                needs_border,
                narrow,
                cx,
            ) {
                row_count += 1;
                rows = rows.child(el);
            }
        }
    } else {
        for (spec, cur_val) in &primary_items {
            let needs_border = row_count > 0 || first_needs_border;
            if let Some(el) = render_extra_control_value_row(
                app,
                spec,
                *cur_val,
                pal,
                glass,
                needs_border,
                narrow,
                cx,
            ) {
                row_count += 1;
                rows = rows.child(el);
            }
        }

        let dev_key = dev.device_key.clone();
        let expanded = app.expanded_secondary_extras.contains(&dev_key);
        let toggle_needs_border = row_count > 0 || first_needs_border;
        let hover_bg = pal.subtle_hover_bg();
        let active_bg = pal.subtle_active_bg();
        let secondary_count = secondary_items.len();
        row_count += 1;
        rows = rows.child(
            div()
                .id("extra-secondary-toggle")
                .cursor_pointer()
                .py(px(12.0))
                .px(px(4.0))
                .rounded(px(RADIUS_MINI))
                .when(toggle_needs_border, |el| {
                    el.border_t_1().border_color(pal.border_subtle)
                })
                .hover(move |s| s.bg(hover_bg))
                .active(move |s| s.bg(active_bg))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.expanded_secondary_extras.remove(&dev_key) {
                        this.expanded_secondary_extras.insert(dev_key.clone());
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(FONT_SUB))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(t(lang, "extraDeviceSettingsGroup")),
                        )
                        .child(
                            div()
                                .px(px(6.0))
                                .py(px(1.0))
                                .rounded(px(RADIUS_MINI))
                                .bg(if glass {
                                    pal.glass_recessed
                                } else {
                                    pal.bg_canvas
                                })
                                .font_family(FONT_MONO)
                                .text_size(px(FONT_MICRO))
                                .text_color(pal.text_muted)
                                .child(format!("{secondary_count}")),
                        ),
                )
                .child(lucide_icon(
                    if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    },
                    15.0,
                    pal.text_muted,
                )),
        );

        if expanded {
            for (spec, cur_val) in &secondary_items {
                if let Some(el) = render_extra_control_value_row(
                    app, spec, *cur_val, pal, glass, true, narrow, cx,
                ) {
                    row_count += 1;
                    rows = rows.child(el);
                }
            }
        }
    }

    for spec in action_specs {
        let label = format_extra_control_label(spec, lang);
        let needs_border = row_count > 0 || first_needs_border;
        row_count += 1;
        let entity = cx.entity().downgrade();
        let endpoint_id = dev.endpoint_id.clone();
        let device_name = app.device_display_name(dev);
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
                    danger_btn_opts(
                        SharedString::from(format!("extra-action-{}", spec.key)),
                        label,
                        action_busy,
                        pal,
                    )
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
    let extras = hw.soft_dsp_extras.clone();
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
            let _ = ent_cf.update(cx, |this, cx| {
                this.mutate_soft_dsp_extras(|e| e.crossfeed_mode = idx as u8, cx);
            });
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
            let _ = ent_ch.update(cx, |this, cx| {
                this.mutate_soft_dsp_extras(|e| e.channel_mode = idx as u8, cx);
            });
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
                        .child(if dsp_busy {
                            animated_toggle_switch_visual(
                                "soft-dsp-limiter",
                                extras.limiter_enabled,
                                &app.anim,
                                pal,
                            )
                        } else {
                            animated_toggle_switch(
                                "soft-dsp-limiter",
                                extras.limiter_enabled,
                                &app.anim,
                                pal,
                                cx.listener(move |this, next_on, _, cx| {
                                    this.mutate_soft_dsp_extras(
                                        |e| e.limiter_enabled = *next_on,
                                        cx,
                                    );
                                }),
                            )
                        })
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
                        .child(if dsp_busy {
                            animated_toggle_switch_visual(
                                "soft-dsp-loudness",
                                extras.loudness_enabled,
                                &app.anim,
                                pal,
                            )
                        } else {
                            animated_toggle_switch(
                                "soft-dsp-loudness",
                                extras.loudness_enabled,
                                &app.anim,
                                pal,
                                cx.listener(move |this, next_on, _, cx| {
                                    this.mutate_soft_dsp_extras(
                                        |e| e.loudness_enabled = *next_on,
                                        cx,
                                    );
                                }),
                            )
                        })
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
                        .relative()
                        .when(!narrow, |el| el.col_span(2))
                        .min_w(px(0.0))
                        .child(cf_seg.w_full())
                        .when(dsp_busy, |el| {
                            el.child(div().absolute().inset_0().cursor_default().occlude())
                        }),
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
                        .relative()
                        .when(!narrow, |el| el.col_span(2))
                        .min_w(px(0.0))
                        .child(ch_seg.w_full())
                        .when(dsp_busy, |el| {
                            el.child(div().absolute().inset_0().cursor_default().occlude())
                        }),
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
                                            this.mutate_soft_dsp_extras(|e| e.balance_db = 0.0, cx);
                                        }))
                                })
                                .child(bal_label)
                        }),
                )
                .child(
                    div()
                        .when(!narrow, |el| el.col_span(2))
                        .min_w(px(0.0))
                        .child(interactive_slider_opts(
                            "soft-dsp-bal-slider",
                            extras.balance_db,
                            -12.0,
                            12.0,
                            0.5,
                            None,
                            true,
                            dsp_busy,
                            pal,
                            move |v, _, cx| {
                                let _ = ent_bal.update(cx, |this, cx| {
                                    this.mutate_soft_dsp_extras(
                                        |e| e.balance_db = (v * 2.0).round() / 2.0,
                                        cx,
                                    );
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
                            .child(interactive_slider_opts(
                                "soft-dsp-loud-strength",
                                extras.loudness_strength,
                                0.0,
                                1.0,
                                0.05,
                                None,
                                false,
                                dsp_busy,
                                pal,
                                move |v, _, cx| {
                                    let _ = ent_loud_str.update(cx, |this, cx| {
                                        this.mutate_soft_dsp_extras(
                                            |e| e.loudness_strength = v,
                                            cx,
                                        );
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
                            .child(interactive_slider_opts(
                                "soft-dsp-loud-ref",
                                extras.loudness_ref_volume,
                                0.20,
                                1.0,
                                0.05,
                                None,
                                false,
                                dsp_busy,
                                pal,
                                move |v, _, cx| {
                                    let _ = ent_loud_ref.update(cx, |this, cx| {
                                        this.mutate_soft_dsp_extras(
                                            |e| e.loudness_ref_volume = v,
                                            cx,
                                        );
                                    });
                                },
                            )),
                    ),
            );
    }

    // Row 5: Partitioned FFT Convolver (WAV Impulse Response)
    // Uses the same responsive toggle+subtitle grammar as Row 1, paired with a strictly
    // 32px-aligned IR file pill + Load + Clear control strip that honors glass/plain surfaces.
    let has_ir = extras.convolver_ir_hash != 0 && extras.convolver_ir_name.is_some();
    let ir_display = extras
        .convolver_ir_name
        .clone()
        .unwrap_or_else(|| t(lang, "softDspConvolverEmpty").to_string());
    let ent_conv_mix = cx.entity().downgrade();
    let ent_conv_gain = cx.entity().downgrade();
    let recessed_bg = if is_glass {
        pal.glass_recessed
    } else {
        pal.bg_elevated
    };
    let load_btn_bg = if is_glass {
        pal.glass_recessed
    } else {
        pal.bg_elevated
    };
    let load_btn_hover = if is_glass {
        pal.subtle_hover_bg()
    } else {
        pal.bg_elevated_hover
    };
    let load_btn_active = if is_glass {
        pal.subtle_active_bg()
    } else {
        pal.bg_surface_hover
    };
    let clear_hover = load_btn_hover;
    let clear_active = load_btn_active;
    card = card.child(
        div()
            .py(px(12.0))
            .border_t_1()
            .border_color(pal.border_subtle)
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_x(px(18.0))
            .gap_y(px(10.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(240.0))
                    .max_w_full()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(if dsp_busy {
                        animated_toggle_switch_visual(
                            "soft-dsp-convolver",
                            extras.convolver_enabled && has_ir,
                            &app.anim,
                            pal,
                        )
                    } else {
                        animated_toggle_switch(
                            "soft-dsp-convolver",
                            extras.convolver_enabled && has_ir,
                            &app.anim,
                            pal,
                            cx.listener(move |this, next_on, _, cx| {
                                let cur_has_ir = this
                                    .draft_hw
                                    .as_ref()
                                    .is_some_and(|h| h.soft_dsp_extras.convolver_ir_hash != 0);
                                if *next_on && !cur_has_ir {
                                    this.pick_convolver_ir(cx);
                                    return;
                                }
                                this.mutate_soft_dsp_extras(
                                    |e| e.convolver_enabled = *next_on,
                                    cx,
                                );
                            }),
                        )
                    })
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
                                    .child(t(lang, "softDspConvolverLabel")),
                            )
                            .child(
                                div()
                                    .text_size(px(FONT_MICRO))
                                    .text_color(pal.text_muted)
                                    .child(t(lang, "softDspConvolverDesc")),
                            ),
                    ),
            )
            .child(
                div()
                    .when(narrow, |el| el.w_full())
                    .when(!narrow, |el| el.w(px(320.0)).max_w_full())
                    .min_w(px(0.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("soft-dsp-convolver-file")
                            .flex_1()
                            .min_w(px(0.0))
                            .h(px(32.0))
                            .px(px(10.0))
                            .rounded(px(RADIUS_MINI))
                            .bg(recessed_bg)
                            .border_1()
                            .border_color(if has_ir && extras.convolver_enabled {
                                pal.accent.opacity(0.40)
                            } else {
                                pal.border_subtle
                            })
                            .when(has_ir, |el| el.tooltip(text_tooltip(ir_display.clone())))
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_size(px(FONT_CAPTION))
                                    .text_color(if has_ir {
                                        pal.text_primary
                                    } else {
                                        pal.text_muted
                                    })
                                    .child(ir_display),
                            ),
                    )
                    .child(
                        div()
                            .id("soft-dsp-convolver-load")
                            .h(px(32.0))
                            .px(px(12.0))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .rounded(px(RADIUS_MINI))
                            .bg(load_btn_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_size(px(FONT_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_primary)
                            .when(!dsp_busy, |el| {
                                el.cursor_pointer()
                                    .hover(move |s| s.bg(load_btn_hover))
                                    .active(move |s| s.bg(load_btn_active))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pick_convolver_ir(cx);
                                    }))
                            })
                            .child(lucide_icon(IconName::FolderOpen, 13.0, pal.text_secondary))
                            .child(t(lang, "softDspConvolverLoad")),
                    )
                    .when(has_ir, |el| {
                        el.child(
                            div()
                                .id("soft-dsp-convolver-clear")
                                .w(px(32.0))
                                .h(px(32.0))
                                .flex_shrink_0()
                                .rounded(px(RADIUS_MINI))
                                .bg(load_btn_bg)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .flex()
                                .items_center()
                                .justify_center()
                                .tooltip(text_tooltip(t(lang, "softDspConvolverClear")))
                                .when(!dsp_busy, |el| {
                                    el.cursor_pointer()
                                        .hover(move |s| s.bg(clear_hover))
                                        .active(move |s| s.bg(clear_active))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.clear_convolver_ir(cx);
                                        }))
                                })
                                .child(lucide_icon(IconName::X, 13.0, pal.text_secondary)),
                        )
                    }),
            ),
    );

    if has_ir && extras.convolver_enabled {
        let mix_pct = (extras.convolver_mix * 100.0).round() as i32;
        let gain_nonzero = extras.convolver_gain_db.abs() >= 0.05;
        let gain_label = if !gain_nonzero {
            "0.0 dB".to_string()
        } else {
            format!("{:+.1} dB", extras.convolver_gain_db)
        };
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
                                    .child(t(lang, "softDspConvolverMix")),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .font_family(FONT_MONO)
                                    .text_size(px(FONT_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(format!("{mix_pct}%")),
                            ),
                    )
                    .child(
                        div()
                            .when(!narrow, |el| el.col_span(2))
                            .min_w(px(0.0))
                            .child(interactive_slider_opts(
                                "soft-dsp-convolver-mix",
                                extras.convolver_mix,
                                0.0,
                                1.0,
                                0.05,
                                None,
                                false,
                                dsp_busy,
                                pal,
                                move |v, _, cx| {
                                    let _ = ent_conv_mix.update(cx, |this, cx| {
                                        this.mutate_soft_dsp_extras(|e| e.convolver_mix = v, cx);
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
                                    .child(t(lang, "softDspConvolverGain")),
                            )
                            .child({
                                let hover_bg = pal.subtle_hover_bg();
                                let active_bg = pal.subtle_active_bg();
                                div()
                                    .id("soft-dsp-convolver-gain-reset")
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(RADIUS_MINI))
                                    .font_family(FONT_MONO)
                                    .text_size(px(FONT_CAPTION))
                                    .text_color(if gain_nonzero {
                                        pal.accent
                                    } else {
                                        pal.text_muted
                                    })
                                    .tooltip(text_tooltip("0.0 dB"))
                                    .when(!dsp_busy, |el| {
                                        el.cursor_pointer()
                                            .hover(move |s| s.bg(hover_bg))
                                            .active(move |s| s.bg(active_bg))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.mutate_soft_dsp_extras(
                                                    |e| e.convolver_gain_db = 0.0,
                                                    cx,
                                                );
                                            }))
                                    })
                                    .child(gain_label)
                            }),
                    )
                    .child(
                        div()
                            .when(!narrow, |el| el.col_span(2))
                            .min_w(px(0.0))
                            .child(interactive_slider_opts(
                                "soft-dsp-convolver-gain",
                                extras.convolver_gain_db,
                                -24.0,
                                24.0,
                                0.5,
                                None,
                                true,
                                dsp_busy,
                                pal,
                                move |v, _, cx| {
                                    let _ = ent_conv_gain.update(cx, |this, cx| {
                                        this.mutate_soft_dsp_extras(
                                            |e| e.convolver_gain_db = (v * 2.0).round() / 2.0,
                                            cx,
                                        );
                                    });
                                },
                            )),
                    ),
            );
    }

    Some(card.into_any_element())
}
