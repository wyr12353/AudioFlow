use super::*;

pub(super) fn render_device_inspector_modal(
    app: &AudioFlowApp,
    max_h: f32,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let lang = app.lang();
    let list_h = (max_h - 170.0).clamp(180.0, 460.0);

    let mut list = div().flex().flex_col().gap(px(10.0)).pr(px(10.0));
    if app.inspector_busy {
        list = list.child(
            div()
                .py(px(40.0))
                .text_center()
                .text_size(px(FONT_SUB))
                .text_color(pal.text_muted)
                .child(t(lang, "inspectorScanning")),
        );
    } else if app.inspector_reports.is_empty() {
        list = list.child(
            div()
                .py(px(40.0))
                .text_center()
                .text_size(px(FONT_SUB))
                .text_color(pal.text_muted)
                .child(t(lang, "inspectorEmpty")),
        );
    } else {
        for (idx, rep) in app.inspector_reports.iter().enumerate() {
            let md_text = diagnostics::format_device_request_markdown(rep);
            let parsed_vp = rep.vid_pid.as_deref().and_then(|s| {
                let (v, p) = s.split_once(':')?;
                Some((u16::from_str_radix(v, 16).ok()?, u16::from_str_radix(p, 16).ok()?))
            });
            let support_link = audioflow_core::device_db::official_support_link_for_device(
                parsed_vp.map(|(v, _)| v),
                parsed_vp.map(|(_, p)| p),
                &rep.device_name,
                rep.interfaces
                    .first()
                    .and_then(|i| i.manufacturer.as_deref()),
                rep.interfaces.first().and_then(|i| i.product.as_deref()),
                rep.matched_driver.as_deref(),
            );
            let mut card = div()
                .p(px(12.0))
                .rounded(px(RADIUS_INNER))
                .bg(pal.bg_canvas)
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
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .min_w(px(0.0))
                                                .text_size(px(FONT_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .truncate()
                                                .child(rep.device_name.clone()),
                                        )
                                        .when_some(rep.vid_pid.clone(), |el, vp| {
                                            el.child(pill(vp, pal.bg_surface, pal.text_secondary))
                                        })
                                        .child(if let Some(ref drv) = rep.matched_driver {
                                            pill(
                                                format!(
                                                    "{}: {drv}",
                                                    t(lang, "inspectorMatchedDriver")
                                                ),
                                                pal.ok_soft,
                                                pal.ok,
                                            )
                                        } else {
                                            pill(
                                                t(lang, "inspectorUnmatched"),
                                                pal.warn_soft,
                                                pal.warn,
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(px(FONT_MICRO))
                                        .text_color(pal.text_muted)
                                        .child(rep.protocol_hint.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .when_some(support_link, |el, link| {
                                    let tip = crate::i18n::t_fmt(
                                        lang,
                                        "officialSupportTooltip",
                                        &[("{brand}", link.brand)],
                                    );
                                    el.child(
                                        action_btn_with_icon_opts(
                                            SharedString::from(format!("insp-support-{idx}")),
                                            IconName::ExternalLink,
                                            t(lang, "deviceMenuOfficialSupport"),
                                            false,
                                            false,
                                            pal,
                                        )
                                        .tooltip(crate::views::widgets::text_tooltip(tip))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Err(e) =
                                                audioflow_core::updater::open_allowed_url(link.url)
                                            {
                                                this.notify(e, true, cx);
                                            }
                                        })),
                                    )
                                })
                                .child(
                                    action_btn(
                                        SharedString::from(format!("insp-copy-{idx}")),
                                        t(lang, "inspectorCopyMdBtn"),
                                        false,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            md_text.clone(),
                                        ));
                                        this.notify(t(this.lang(), "copied"), false, cx);
                                    })),
                                ),
                        ),
                );

            if rep.interfaces.is_empty() {
                card = card.child(
                    div()
                        .text_size(px(FONT_MICRO))
                        .text_color(pal.text_muted)
                        .child(t(lang, "inspectorNoInterfaces")),
                );
            } else {
                let mut if_col = div().flex().flex_col().gap(px(4.0));
                for iface in &rep.interfaces {
                    let rids = if iface.output_report_ids.is_empty() {
                        "—".to_string()
                    } else {
                        iface
                            .output_report_ids
                            .iter()
                            .map(|r| format!("0x{r:02X}"))
                            .collect::<Vec<_>>()
                            .join(",")
                    };
                    let row_str = format!(
                        "[{}] {:04X}:{:04X} · UP 0x{:04X}:0x{:04X} · I/O/F {}/{}/{}B · OutIDs {}",
                        iface.transport,
                        iface.vid,
                        iface.pid,
                        iface.usage_page,
                        iface.usage,
                        iface.input_report_len,
                        iface.output_report_len,
                        iface.feature_report_len,
                        rids
                    );
                    if_col = if_col.child(
                        div()
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(RADIUS_MINI))
                            .bg(pal.bg_surface)
                            .font_family(FONT_MONO)
                            .text_size(px(FONT_MICRO))
                            .text_color(pal.text_secondary)
                            .child(row_str),
                    );
                }
                card = card.child(if_col);
            }
            list = list.child(card);
        }
    }

    let body = div()
        .px(px(20.0))
        .py(px(14.0))
        .h(px(list_h))
        .overflow_hidden()
        .child(
            list.h_full()
                .overflow_y_smooth_scrollbar()
                .id("inspector-scroll")
                .scrollbar_compact()
                .scrollbar_inset_y(px(6.0))
                .scrollbar_right(px(2.0)),
        )
        .into_any_element();

    let footer = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .child(
            action_btn(
                "insp-rescan",
                if app.inspector_busy {
                    t(lang, "inspectorScanning")
                } else {
                    t(lang, "inspectorRescanBtn")
                },
                false,
                pal,
            )
            .when(app.inspector_busy, |el| el.opacity(0.6).cursor_default())
            .when(!app.inspector_busy, |el| {
                el.on_click(cx.listener(|this, _, _, cx| {
                    this.run_device_inspector(cx);
                }))
            }),
        )
        .child(
            action_btn("insp-close", t(lang, "close"), true, pal).on_click(cx.listener(
                |this, _, _, cx| {
                    this.close_modal(cx);
                },
            )),
        )
        .into_any_element();

    modal_shell(
        t(lang, "inspectorModalTitle"),
        IconName::Search,
        false,
        740.0,
        max_h,
        true,
        app,
        pal,
        body,
        footer,
        cx,
    )
}

pub(super) fn render_hardware_verify_modal(
    app: &AudioFlowApp,
    endpoint_id: String,
    max_h: f32,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let lang = app.lang();
    let list_h = (max_h - 170.0).clamp(200.0, 460.0);

    let mut content = div().flex().flex_col().gap(px(12.0)).pr(px(10.0));
    if app.verify_busy {
        content = content.child(
            div()
                .py(px(40.0))
                .text_center()
                .text_size(px(FONT_SUB))
                .text_color(pal.text_muted)
                .child(t(lang, "verifyRunning")),
        );
    } else if let Some(ref err) = app.verify_error {
        content = content.child(
            div()
                .p(px(14.0))
                .rounded(px(RADIUS_INNER))
                .bg(pal.danger_soft)
                .border_1()
                .border_color(pal.danger.opacity(0.35))
                .text_size(px(FONT_SUB))
                .text_color(pal.danger)
                .child(err.clone()),
        );
    } else if let Some(ref rep) = app.verify_report {
        content = content.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(FONT_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(rep.device_name.clone()),
                )
                .child(pill(rep.vid_pid.clone(), pal.bg_surface, pal.text_secondary))
                .child(pill(rep.driver_id.clone(), pal.accent_soft, pal.accent))
                .when_some(rep.firmware_version.clone(), |el, fw| {
                    el.child(pill(format!("FW {fw}"), pal.bg_surface, pal.text_secondary))
                }),
        );

        let mut checks_col = div().flex().flex_col().gap(px(6.0)).child(
            div()
                .text_size(px(FONT_CAPTION))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text_secondary)
                .child(t(lang, "verifyAutoChecksTitle")),
        );
        for c in &rep.checks {
            let (st_text, st_bg, st_fg) = match c.status {
                VerifyCheckStatus::Pass => ("PASS", pal.ok_soft, pal.ok),
                VerifyCheckStatus::Fail => ("FAIL", pal.danger_soft, pal.danger),
                VerifyCheckStatus::Skip => ("SKIP", pal.bg_surface, pal.text_muted),
            };
            checks_col = checks_col.child(
                div()
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(RADIUS_INNER))
                    .bg(pal.bg_canvas)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(FONT_SUB))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child(c.name.clone()),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(FONT_MICRO))
                                    .text_color(pal.text_muted)
                                    .child(c.detail.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .font_family(FONT_MONO)
                                    .text_size(px(FONT_MICRO))
                                    .text_color(pal.text_muted)
                                    .child(format!("{} ms", c.duration_ms)),
                            )
                            .child(pill(st_text, st_bg, st_fg)),
                    ),
            );
        }
        content = content.child(checks_col);

        let manual_row = |id: &'static str,
                          chk_id: &'static str,
                          checked: bool,
                          label: SharedString| {
            let row_hover = pal.subtle_hover_bg();
            div()
                .id(id)
                .cursor_pointer()
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(RADIUS_CONTROL))
                .bg(pal.bg_canvas)
                .border_1()
                .border_color(pal.border_subtle)
                .hover(move |s| s.bg(row_hover))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(check_box(chk_id, checked, pal))
                .child(
                    div()
                        .text_size(px(FONT_CAPTION))
                        .text_color(pal.text_primary)
                        .child(label),
                )
        };

        content = content.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(FONT_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_secondary)
                        .child(t(lang, "verifyManualChecksTitle")),
                )
                .child(
                    manual_row(
                        "ver-man-gain",
                        "ver-chk-gain",
                        app.verify_manual_gain,
                        t(lang, "verifyManualGain"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.verify_manual_gain = !this.verify_manual_gain;
                        cx.notify();
                    })),
                )
                .child(
                    manual_row(
                        "ver-man-filter",
                        "ver-chk-filter",
                        app.verify_manual_filter,
                        t(lang, "verifyManualFilter"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.verify_manual_filter = !this.verify_manual_filter;
                        cx.notify();
                    })),
                )
                .child(
                    manual_row(
                        "ver-man-peq",
                        "ver-chk-peq",
                        app.verify_manual_peq,
                        t(lang, "verifyManualPeq"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.verify_manual_peq = !this.verify_manual_peq;
                        cx.notify();
                    })),
                )
                .child(
                    manual_row(
                        "ver-man-led",
                        "ver-chk-led",
                        app.verify_manual_led,
                        t(lang, "verifyManualLed"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.verify_manual_led = !this.verify_manual_led;
                        cx.notify();
                    })),
                ),
        );
    }

    let body = div()
        .px(px(20.0))
        .py(px(14.0))
        .h(px(list_h))
        .overflow_hidden()
        .child(
            content
                .h_full()
                .overflow_y_smooth_scrollbar()
                .id("verify-scroll")
                .scrollbar_compact()
                .scrollbar_inset_y(px(6.0))
                .scrollbar_right(px(2.0)),
        )
        .into_any_element();

    let ep_rerun = endpoint_id;
    let copy_md = app.verify_report.as_ref().map(|rep| {
        diagnostics::format_hardware_verification_markdown(
            rep,
            app.verify_manual_gain,
            app.verify_manual_filter,
            app.verify_manual_peq,
            app.verify_manual_led,
        )
    });

    let footer = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .child(
            action_btn_opts(
                "ver-rerun",
                if app.verify_busy {
                    t(lang, "verifyRunning")
                } else {
                    t(lang, "verifyRerunBtn")
                },
                false,
                app.verify_busy,
                pal,
            )
            .when(!app.verify_busy, |el| {
                el.on_click(cx.listener(move |this, _, _, cx| {
                    this.run_hardware_verify(ep_rerun.clone(), cx);
                }))
            }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    action_btn("ver-close", t(lang, "close"), false, pal).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.close_modal(cx);
                        },
                    )),
                )
                .when_some(copy_md, |el, md| {
                    el.child(
                        action_btn("ver-copy-md", t(lang, "verifyCopyMdBtn"), true, pal).on_click(
                            cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(md.clone()));
                                this.notify(t(this.lang(), "copied"), false, cx);
                            }),
                        ),
                    )
                }),
        )
        .into_any_element();

    modal_shell(
        t(lang, "verifyModalTitle"),
        IconName::Check,
        false,
        660.0,
        max_h,
        true,
        app,
        pal,
        body,
        footer,
        cx,
    )
}
