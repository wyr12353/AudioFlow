use super::*;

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
                            .rounded(px(12.0))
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
                                            .text_size(px(19.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(t(lang, "libusb0GuideTitle")),
                                    )
                                    .child(pill(
                                        format!("{} ({:04X}:{:04X})", candidate.display_name, vid, pid),
                                        pal.accent_soft,
                                        pal.accent,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(15.0))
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
                                this.install_builtin_libusb0_driver(vid, pid, cx);
                            }))
                        }),
                    )
                    .child(
                        action_btn("luna-recheck", t(lang, "softEqRecheckBtn"), false, pal)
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
            .px(px(20.0))
            .py(px(18.0))
    } else {
        card_box(pal)
    };

    let mut card = container.flex().flex_col().gap(px(14.0)).child(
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
                    .rounded(px(12.0))
                    .bg(pal.soft_eq_soft)
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .child(lucide_icon(IconName::SlidersVertical, 18.0, pal.soft_eq)),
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
                            .text_size(px(19.0))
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
                            .text_size(px(15.0))
                            .line_height(px(22.0))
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
        let stage_label = match prog.stage.as_str() {
            "downloading" => t(lang, "softEqStageDownloading"),
            "installing" => t(lang, "softEqStageInstalling"),
            "selecting" => t(lang, "softEqStageSelecting"),
            "error" => prog
                .message
                .clone()
                .unwrap_or_else(|| t(lang, "softEqStageError")),
            _ => prog
                .message
                .clone()
                .unwrap_or_else(|| prog.stage.clone()),
        };
        let is_downloading = prog.stage == "downloading";
        let pct_f = prog
            .percent
            .map(|p| (p.min(100) as f32) / 100.0)
            .unwrap_or(if is_downloading { 0.0 } else { 1.0 });
        let size_text = if is_downloading && prog.total_bytes > 0 {
            let dl_mb = prog.downloaded_bytes as f64 / (1024.0 * 1024.0);
            let tot_mb = prog.total_bytes as f64 / (1024.0 * 1024.0);
            format!(
                "{dl_mb:.1} / {tot_mb:.1} MB ({}%)",
                prog.percent.unwrap_or(0)
            )
        } else if is_downloading {
            format!("{}%", prog.percent.unwrap_or(0))
        } else {
            String::new()
        };

        card = card.child(
            div()
                .px(px(14.0))
                .py(px(12.0))
                .rounded(px(12.0))
                .bg(if is_glass {
                    pal.glass_recessed
                } else {
                    pal.bg_elevated
                })
                .border_1()
                .border_color(pal.border_subtle)
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(14.0))
                                .text_color(pal.text_primary)
                                .child(stage_label),
                        )
                        .when(!size_text.is_empty(), |el| {
                            el.child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(FONT_CAPTION))
                                    .text_color(pal.text_secondary)
                                    .child(size_text),
                            )
                        })
                        .when(is_downloading, |el| {
                            el.child(
                                danger_btn("cancel-soft-eq", t(lang, "softEqCancelBtn"), pal)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.state.soft_eq_cancel.store(true, Ordering::SeqCst);
                                        cx.notify();
                                    })),
                            )
                        }),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(6.0))
                        .rounded(px(999.0))
                        .bg(pal.bg_canvas)
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(pct_f.clamp(0.04, 1.0)))
                                .rounded(px(999.0))
                                .bg(pal.soft_eq),
                        ),
                ),
        );
    } else {
        let mut actions = div().flex().flex_wrap().items_center().gap(px(10.0));
        if !status.engine_installed {
            actions = actions
                .child(
                    action_btn("install-soft-eq", t(lang, "softEqInstallBtn"), true, pal)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.install_soft_eq(cx);
                        })),
                )
                .child(
                    action_btn("install-soft-eq-local", t(lang, "softEqLocalBtn"), false, pal)
                        .on_click(cx.listener(|_this, _, _, cx| {
                            let dialog = rfd::FileDialog::new()
                                .add_filter("Installer", &["exe"]);
                            file_dialog::pick_file(cx, dialog, |this, path, cx| {
                                this.install_soft_eq_from_file(path, cx);
                            });
                        })),
                )
                .child(
                    action_btn("download-soft-eq", t(lang, "softEqBrowserBtn"), false, pal)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Err(error) = audioflow_core::soft_eq::open_download_page() {
                                this.notify(error, true, cx);
                            }
                        })),
                );
        } else {
            actions = actions.child(
                action_btn(
                    "open-apo-selector",
                    t(lang, "softEqOpenSelectorBtn"),
                    true,
                    pal,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open_soft_eq_selector(cx);
                })),
            );
        }
        actions = actions.child(
            action_btn("recheck-soft-eq", t(lang, "softEqRecheckBtn"), false, pal).on_click(
                cx.listener(|this, _, _, cx| {
                    this.refresh_devices(cx);
                }),
            ),
        );
        card = card.child(actions).when(!status.engine_installed, |el| {
            el.child(
                div()
                    .text_size(px(FONT_CAPTION))
                    .line_height(px(18.0))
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
                    .justify_between()
                    .gap(px(18.0))
                    .py(px(14.0))
                    .border_t_1()
                    .border_color(pal.border_subtle)
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(label.clone()),
                    )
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
                                .text_size(px(14.0))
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
                                .text_size(px(15.0))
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
                                .text_size(px(14.0))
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
                                            patch
                                                .extra_values
                                                .insert(k.clone(), v.round() as i32);
                                            this.apply_hw_patch(patch, false, reloads, true, cx);
                                        });
                                    },
                                )))
                                .child(
                                    div()
                                        .min_w(px(72.0))
                                        .text_right()
                                        .text_size(px(14.0))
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
