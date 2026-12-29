use super::*;
use crate::theme::{FONT_BODY, FONT_CAPTION, FONT_MICRO, FONT_SUB, RADIUS_CONTROL};

pub(super) fn render_diagnostics(
    app: &AudioFlowApp,
    _s: &audioflow_core::model::AppSettings,
    lang: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let diag = app.diagnostics_cache.as_ref();
    let mut wrap = div().flex().flex_col().gap(px(18.0));

    let Some(d) = diag else {
        return card_box_plain(pal)
            .py(px(28.0))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(10.0))
            .text_size(px(FONT_SUB))
            .text_color(pal.text_muted)
            .child(lucide_icon(IconName::Activity, 16.0, pal.text_muted))
            .child(t(lang, "diagCollecting"))
            .into_any_element();
    };

    {
        // Card 1: Connected Devices Table (exact `.diag-table`)
        let mut dev_table = div()
            .rounded(px(RADIUS_CONTROL))
            .bg(pal.bg_canvas)
            .border_1()
            .border_color(pal.border_subtle)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded_t(px(RADIUS_CONTROL))
                    .bg(pal.bg_elevated.opacity(0.6))
                    .border_b_1()
                    .border_color(pal.border_subtle)
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .text_size(px(FONT_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_muted)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .truncate()
                            .child(t(lang, "diagColDevice")),
                    )
                    .child(
                        div()
                            .w(px(156.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .truncate()
                            .child(t(lang, "diagColDriver")),
                    )
                    .child(
                        div()
                            .w(px(86.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .truncate()
                            .child(t(lang, "diagColIds")),
                    )
                    .child(
                        div()
                            .w(px(48.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .truncate()
                            .child(t(lang, "diagColFw")),
                    )
                    .child(
                        div()
                            .w(px(116.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .truncate()
                            .text_right()
                            .child(t(lang, "diagColFormat")),
                    ),
            );

        for dev in &d.devices {
            let drv_str: SharedString = dev
                .capabilities
                .as_ref()
                .map(|c| {
                    SharedString::from(
                        c.scheme_label
                            .clone()
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| c.driver_name.clone()),
                    )
                })
                .unwrap_or_else(|| t(lang, "diagNoHw"));
            let vid_pid = match (dev.vid, dev.pid) {
                (Some(v), Some(p)) => format!("{v:04X}:{p:04X}"),
                (Some(v), None) => format!("{v:04X}:----"),
                _ => "—".into(),
            };
            let fw = dev
                .hardware
                .as_ref()
                .and_then(|h| h.firmware_version.as_ref())
                .filter(|s| !s.is_empty())
                .cloned()
                .unwrap_or_else(|| "—".into());
            let fmt = dev
                .current_format
                .map(format_audio_format)
                .unwrap_or_else(|| "—".into());
            let is_hw = dev.is_hardware_dac();
            let is_soft = dev.is_software_eq();
            dev_table = dev_table.child(
                div()
                    .px(px(12.0))
                    .py(px(9.0))
                    .border_t_1()
                    .border_color(pal.border_subtle)
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .text_size(px(FONT_CAPTION))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_primary)
                            .truncate()
                            .child(dev.name.clone()),
                    )
                    .child(
                        div()
                            .w(px(156.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .child(
                                pill(
                                    drv_str,
                                    if is_hw {
                                        pal.accent_soft
                                    } else if is_soft {
                                        pal.soft_eq_soft
                                    } else {
                                        pal.bg_elevated
                                    },
                                    if is_hw {
                                        pal.accent
                                    } else if is_soft {
                                        pal.soft_eq
                                    } else {
                                        pal.text_muted
                                    },
                                )
                                .max_w_full(),
                            ),
                    )
                    .child(
                        div()
                            .w(px(86.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .truncate()
                            .font_family(FONT_MONO)
                            .text_size(px(FONT_CAPTION))
                            .text_color(pal.text_secondary)
                            .child(vid_pid),
                    )
                    .child(
                        div()
                            .w(px(48.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .font_family(FONT_MONO)
                            .text_size(px(FONT_CAPTION))
                            .text_color(pal.text_muted)
                            .truncate()
                            .child(fw),
                    )
                    .child(
                        div()
                            .w(px(116.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .truncate()
                            .text_right()
                            .font_family(FONT_MONO)
                            .text_size(px(FONT_CAPTION))
                            .text_color(pal.text_secondary)
                            .child(fmt),
                    ),
            );
        }

        let diag_busy = app.busy;
        let verify_ep = app
            .active_device()
            .filter(|dev| dev.is_hardware_dac())
            .map(|dev| dev.endpoint_id.clone());
        let custom_db = &app.custom_db_status;
        wrap =
            wrap.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(group_label(t(lang, "groupCommunityTools"), pal))
                    .child(
                        card_box_plain(pal)
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(200.0))
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(FONT_BODY))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .child(t(lang, "diagInspectorTitle")),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(FONT_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(t(lang, "diagInspectorDesc")),
                                            ),
                                    )
                                    .child(
                                        action_btn(
                                            "diag-open-inspector",
                                            t(lang, "diagInspectorBtn"),
                                            false,
                                            pal,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.open_device_inspector_modal(cx);
                                            }),
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .pt(px(12.0))
                                    .border_t_1()
                                    .border_color(pal.border_subtle)
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(200.0))
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(FONT_BODY))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .child(t(lang, "diagVerifyTitle")),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(FONT_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(t(lang, "diagVerifyDesc")),
                                            ),
                                    )
                                    .child({
                                        let btn = action_btn(
                                            "diag-open-verify",
                                            t(lang, "diagVerifyBtn"),
                                            verify_ep.is_some(),
                                            pal,
                                        );
                                        if let Some(ep) = verify_ep {
                                            btn.on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_hardware_verify_modal(ep.clone(), cx);
                                            }))
                                        } else {
                                            btn.opacity(0.45).cursor_default().tooltip(
                                                crate::views::widgets::text_tooltip(t(
                                                    lang,
                                                    "diagVerifyDesc",
                                                )),
                                            )
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .pt(px(12.0))
                                    .border_t_1()
                                    .border_color(pal.border_subtle)
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(200.0))
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(8.0))
                                                    .child(
                                                        div()
                                                            .text_size(px(FONT_BODY))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_primary)
                                                            .child(t(lang, "diagCustomDbTitle")),
                                                    )
                                                    .child(pill(
                                                        if custom_db.error.is_some() {
                                                            t(lang, "diagCustomDbErrBadge")
                                                        } else {
                                                            SharedString::from(format!(
                                                                "{}",
                                                                custom_db.loaded_count
                                                            ))
                                                        },
                                                        if custom_db.error.is_some() {
                                                            pal.danger_soft
                                                        } else if custom_db.loaded_count > 0 {
                                                            pal.ok_soft
                                                        } else {
                                                            pal.bg_elevated
                                                        },
                                                        if custom_db.error.is_some() {
                                                            pal.danger
                                                        } else if custom_db.loaded_count > 0 {
                                                            pal.ok
                                                        } else {
                                                            pal.text_muted
                                                        },
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(FONT_CAPTION))
                                                    .text_color(if custom_db.error.is_some() {
                                                        pal.danger
                                                    } else {
                                                        pal.text_muted
                                                    })
                                                    .child(custom_db.error.clone().unwrap_or_else(
                                                        || t(lang, "diagCustomDbDesc").to_string(),
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                action_btn(
                                                    "diag-reload-custom-db",
                                                    t(lang, "diagCustomDbReload"),
                                                    false,
                                                    pal,
                                                )
                                                .when(app.custom_db_reloading, |el| {
                                                    el.opacity(0.45).cursor_default()
                                                })
                                                .when(!app.custom_db_reloading, |el| {
                                                    el.on_click(cx.listener(|this, _, _, cx| {
                                                        this.reload_custom_device_db(cx);
                                                    }))
                                                }),
                                            )
                                            .child(
                                                action_btn(
                                                    "diag-open-custom-db-dir",
                                                    t(lang, "openDataDirBtn"),
                                                    false,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Err(e) =
                                                        storage::open_data_dir_in_explorer()
                                                    {
                                                        this.notify(e, true, cx);
                                                    }
                                                })),
                                            ),
                                    ),
                            ),
                    ),
            );
        wrap = wrap.child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(group_label(t(lang, "groupConnectedDevices"), pal))
                .child(
                    card_box_plain(pal)
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(180.0))
                                        .text_size(px(FONT_MICRO))
                                        .text_color(pal.text_muted)
                                        .truncate()
                                        .child(format!(
                                            "v{} · {} · {}",
                                            d.app_version,
                                            crate::i18n::t_fmt(
                                                lang,
                                                "diagDeviceCount",
                                                &[("{n}", &d.devices.len().to_string())],
                                            ),
                                            d.data_dir
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(
                                            action_btn(
                                                "diag-refresh",
                                                t(lang, "diagRefreshBtn"),
                                                false,
                                                pal,
                                            )
                                            .when(diag_busy, |el| el.opacity(0.5).cursor_default())
                                            .when(!diag_busy, |el| {
                                                el.on_click(cx.listener(|this, _, _, cx| {
                                                    this.refresh_devices(cx);
                                                }))
                                            }),
                                        )
                                        .child(
                                            action_btn(
                                                "diag-copy",
                                                t(lang, "diagCopyBtn"),
                                                true,
                                                pal,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let Some(diag) = this.diagnostics_cache.as_ref()
                                                else {
                                                    return;
                                                };
                                                let report =
                                                    audioflow_core::diagnostics::diagnostics_report_json(
                                                        diag,
                                                    );
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    report,
                                                ));
                                                this.notify(
                                                    t(this.lang(), "toastDiagCopied"),
                                                    false,
                                                    cx,
                                                );
                                            })),
                                        ),
                                ),
                        )
                        .child(dev_table),
                ),
        );

        // Card 2: Supported Brands responsive flex-wrap grid (2-col on wide, 1-col on narrow)
        let mut drv_grid = div().flex().flex_wrap().gap(px(10.0));
        for drv in &d.supported_drivers {
            drv_grid = drv_grid.child(
                div()
                    .flex_1()
                    .min_w(px(220.0))
                    .overflow_hidden()
                    .px(px(14.0))
                    .py(px(12.0))
                    .rounded(px(RADIUS_CONTROL))
                    .bg(pal.bg_canvas)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(
                        div()
                            .min_w(px(0.0))
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .child(lucide_icon(IconName::Cpu, 14.0, pal.accent))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_size(px(FONT_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(drv.name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_MICRO))
                            .text_color(pal.accent)
                            .child(drv.protocol.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_CAPTION))
                            .text_color(pal.text_secondary)
                            .child(if drv.brands_key.is_empty() {
                                drv.brands_en.clone()
                            } else {
                                t(lang, &drv.brands_key).to_string()
                            }),
                    ),
            );
        }
        wrap = wrap.child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(group_label(t(lang, "groupSupportedBrands"), pal))
                .child(card_box_plain(pal).child(drv_grid)),
        );
    }
    wrap.into_any_element()
}
