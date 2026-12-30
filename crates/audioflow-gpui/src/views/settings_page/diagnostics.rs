use super::helpers::*;
use super::*;
use crate::theme::{
    FONT_BODY, FONT_CAPTION, FONT_MICRO, FONT_SUB, RADIUS_CARD, RADIUS_INNER, RADIUS_PILL,
};

fn render_supported_drivers_grid(
    drivers: &[&audioflow_core::model::DriverBrandInfo],
    cols: u16,
    lang: &str,
    pal: &AppPalette,
) -> AnyElement {
    let mut drv_grid = div().grid().grid_cols(cols).gap(px(10.0));
    for drv in drivers {
        drv_grid = drv_grid.child(
            div()
                .min_w(px(0.0))
                .overflow_hidden()
                .px(px(14.0))
                .py(px(12.0))
                .rounded(px(RADIUS_INNER))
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
                                .line_height(px(LINE_BODY))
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
                        .line_height(px(LINE_CAPTION))
                        .text_color(pal.text_secondary)
                        .child(if drv.brands_key.is_empty() {
                            drv.brands_en.clone()
                        } else {
                            t(lang, &drv.brands_key).to_string()
                        }),
                ),
        );
    }
    card_box_plain(pal).child(drv_grid).into_any_element()
}

pub(super) fn render_supported_drivers_subpage(
    app: &AudioFlowApp,
    compact: bool,
    lang: &str,
    pal: &AppPalette,
) -> AnyElement {
    let Some(d) = app.diagnostics_cache.as_ref() else {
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
    let all_drivers: Vec<_> = d.supported_drivers.iter().collect();
    let cols = if compact { 1 } else { 2 };
    render_supported_drivers_grid(&all_drivers, cols, lang, pal)
}

pub(super) fn collect_diagnostics_groups(
    app: &AudioFlowApp,
    _s: &audioflow_core::model::AppSettings,
    compact: bool,
    lang: &str,
    query: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> Vec<AnyElement> {
    let mut groups = Vec::new();
    let is_searching = !query.trim().is_empty();

    // 1. Community Device Adaptation & Hardware Verification Tools
    let verify_ep = app
        .active_device()
        .filter(|dev| dev.is_hardware_dac())
        .map(|dev| dev.endpoint_id.clone());
    let custom_db = &app.custom_db_status;
    let mut g_tools = FilteredGroup::new();
    g_tools.push_row(
        query,
        t(lang, "diagInspectorTitle"),
        Some(t(lang, "diagInspectorDesc")),
        "diagnostics inspector probe scan usb hid ble spp ep0 report 诊断 社区 探测 探测仪 扫描 描述符 报告",
        action_btn("diag-open-inspector", t(lang, "diagInspectorBtn"), false, pal)
            .on_click(cx.listener(|this, _, _, cx| {
                this.open_device_inspector_modal(cx);
            }))
            .into_any_element(),
        pal,
    );
    let verify_btn = {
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
            .into_any_element()
        } else {
            btn.opacity(0.45)
                .cursor_default()
                .tooltip(crate::views::widgets::text_tooltip(t(
                    lang,
                    "diagVerifyDesc",
                )))
                .into_any_element()
        }
    };
    g_tools.push_row(
        query,
        t(lang, "diagVerifyTitle"),
        Some(t(lang, "diagVerifyDesc")),
        "diagnostics hardware verify verifier checklist dac 诊断 硬件 实机 验证 验证器",
        verify_btn,
        pal,
    );
    let custom_db_badge = pill(
        if custom_db.error.is_some() {
            t(lang, "diagCustomDbErrBadge")
        } else {
            SharedString::from(format!("{}", custom_db.loaded_count))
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
    );
    let custom_db_desc: SharedString = custom_db
        .error
        .clone()
        .map(SharedString::from)
        .unwrap_or_else(|| t(lang, "diagCustomDbDesc"));
    let custom_db_ctrl = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(px(8.0))
        .child(custom_db_badge)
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
                if let Err(e) = storage::open_data_dir_in_explorer() {
                    this.notify(e, true, cx);
                }
            })),
        )
        .into_any_element();
    g_tools.push_row(
        query,
        t(lang, "diagCustomDbTitle"),
        Some(custom_db_desc),
        "custom_device_db json custom device db reload 诊断 自定义 设备 映射库 热重载",
        custom_db_ctrl,
        pal,
    );
    if let Some(el) = g_tools.finish(t(lang, "groupCommunityTools"), pal) {
        groups.push(el);
    }

    // 2. USB EP0 Control Driver (libusb0)
    let libusb0_busy = app.libusb0_busy;
    let mut ep0_rows: Vec<AnyElement> = Vec::new();
    for (idx, dev) in app.devices.iter().enumerate() {
        let container_id = dev.container_id.clone();
        if let Some(c) = audioflow_core::libusb0_driver::active_libusb0_device(dev) {
            let vid = c.vid;
            let pid = c.pid;
            ep0_rows.push(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .child(pill(
                        format!("{} ({:04X}:{:04X})", c.display_name, vid, pid),
                        pal.ok_soft,
                        pal.ok,
                    ))
                    .child(
                        danger_btn(
                            format!("settings-libusb0-uninstall-{idx}"),
                            if libusb0_busy {
                                t(lang, "libusb0UninstallingBtn")
                            } else {
                                t(lang, "libusb0UninstallBtn")
                            },
                            pal,
                        )
                        .when(libusb0_busy, |el| el.opacity(0.6).cursor_default())
                        .when(!libusb0_busy, |el| {
                            el.on_click(cx.listener(move |this, _, _, cx| {
                                this.uninstall_builtin_libusb0_driver(
                                    vid,
                                    pid,
                                    container_id.clone(),
                                    cx,
                                );
                            }))
                        }),
                    )
                    .into_any_element(),
            );
        } else if let Some(c) = audioflow_core::libusb0_driver::needs_libusb0_guide(dev) {
            let vid = c.vid;
            let pid = c.pid;
            ep0_rows.push(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .child(pill(
                        format!("{} ({:04X}:{:04X})", c.display_name, vid, pid),
                        pal.bg_elevated,
                        pal.text_secondary,
                    ))
                    .child(
                        action_btn(
                            format!("settings-libusb0-install-{idx}"),
                            if libusb0_busy {
                                t(lang, "libusb0InstallingBtn")
                            } else {
                                t(lang, "libusb0InstallBtn")
                            },
                            true,
                            pal,
                        )
                        .when(libusb0_busy, |el| el.opacity(0.6).cursor_default())
                        .when(!libusb0_busy, |el| {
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
                    .into_any_element(),
            );
        }
    }
    let ep0_ctrl = if ep0_rows.is_empty() {
        pill(
            t(lang, "libusb0ReadyHint"),
            pal.bg_elevated,
            pal.text_muted,
        )
        .into_any_element()
    } else {
        let mut col = div().flex().flex_col().gap(px(8.0));
        for row in ep0_rows {
            col = col.child(row);
        }
        col.into_any_element()
    };
    let mut g_ep0 = FilteredGroup::new();
    g_ep0.push_row(
        query,
        t(lang, "libusb0SettingsLabel"),
        Some(t(lang, "libusb0SettingsDesc")),
        "libusb0 libusb ep0 tanchjim luna space shanling onix earfun driver 天使吉米 山灵 驱动 过滤 兼容",
        ep0_ctrl,
        pal,
    );
    if let Some(el) = g_ep0.finish(t(lang, "groupUsbControlDriver"), pal) {
        groups.push(el);
    }

    // 3 & 4. Connected Devices Table + Supported Drivers Grid (backed by diagnostics_cache)
    let Some(d) = app.diagnostics_cache.as_ref() else {
        let needs_diag_cache = !is_searching
            || setting_matches(
                query,
                &t(lang, "groupConnectedDevices"),
                None,
                "diagnostics logs report devices drivers copy debug vid pid hid ble 诊断 日志 报告 设备 驱动 复制 兼容",
            )
            || setting_matches(
                query,
                &t(lang, "groupSupportedBrands"),
                None,
                "supported brands drivers protocol native hardware 支持 品牌 驱动 清单 协议",
            );
        if needs_diag_cache {
            groups.push(
                card_box_plain(pal)
                    .py(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(10.0))
                    .text_size(px(FONT_SUB))
                    .text_color(pal.text_muted)
                    .child(lucide_icon(IconName::Activity, 16.0, pal.text_muted))
                    .child(t(lang, "diagCollecting"))
                    .into_any_element(),
            );
        }
        return groups;
    };

    let devices_group_title = t(lang, "groupConnectedDevices");
    let devices_group_matches = !is_searching
        || setting_matches(
            query,
            &devices_group_title,
            None,
            "diagnostics logs report connected devices drivers copy debug vid pid hid ble 诊断 日志 报告 设备 驱动 复制",
        );
    let filtered_devices: Vec<_> = d
        .devices
        .iter()
        .filter(|dev| {
            if devices_group_matches {
                return true;
            }
            let drv_str = dev
                .capabilities
                .as_ref()
                .map(|c| {
                    c.scheme_label
                        .clone()
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| c.driver_name.clone())
                })
                .unwrap_or_default();
            let vid_pid = match (dev.vid, dev.pid) {
                (Some(v), Some(p)) => format!("{v:04x}:{p:04x}"),
                (Some(v), None) => format!("{v:04x}"),
                _ => String::new(),
            };
            setting_matches(query, &dev.name, Some(&drv_str), &vid_pid)
        })
        .collect();

    if devices_group_matches || !filtered_devices.is_empty() {
        let mut dev_table = div()
            .rounded(px(RADIUS_INNER))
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
                    .rounded_t(px(RADIUS_INNER))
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

        for dev in filtered_devices {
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
        groups.push(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(group_label(devices_group_title, pal))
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
                )
                .into_any_element(),
        );
    }

    let brands_group_title = t(lang, "groupSupportedBrands");
    let brands_group_matches = !is_searching
        || setting_matches(
            query,
            &brands_group_title,
            None,
            "supported brands drivers protocol native hardware 支持 品牌 驱动 清单 协议",
        );
    let filtered_drivers: Vec<_> = d
        .supported_drivers
        .iter()
        .filter(|drv| {
            if !is_searching || brands_group_matches {
                return true;
            }
            let brands = if drv.brands_key.is_empty() {
                drv.brands_en.clone()
            } else {
                t(lang, &drv.brands_key).to_string()
            };
            setting_matches(query, &drv.name, Some(&brands), &drv.protocol)
        })
        .collect();

    if !is_searching || brands_group_matches {
        let count_s = d.supported_drivers.len().to_string();
        let summary = crate::i18n::t_fmt(lang, "diagSupportedDriversSummary", &[("{n}", &count_s)]);
        let hover_bg = pal.bg_surface_hover;
        let active_bg = pal.bg_elevated;
        groups.push(
            card_box_plain(pal)
                .p(px(0.0))
                .overflow_hidden()
                .child(
                    div()
                        .id("diag-open-supported-drivers")
                        .cursor_pointer()
                        .min_h(px(60.0))
                        .px(px(SPACE_5))
                        .py(px(12.0))
                        .rounded(px(RADIUS_CARD))
                        .hover(move |st| st.bg(hover_bg))
                        .active(move |st| st.bg(active_bg))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(SPACE_4))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_settings_subpage(
                                SettingsSubPage::SupportedDrivers,
                                window,
                                cx,
                            );
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex()
                                .items_center()
                                .gap(px(SPACE_3))
                                .child(
                                    div()
                                        .w(px(36.0))
                                        .h(px(36.0))
                                        .rounded(px(RADIUS_PILL))
                                        .bg(pal.bg_elevated)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .flex_shrink_0()
                                        .child(lucide_icon(IconName::Cpu, 16.0, pal.accent)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.0))
                                        .child(
                                            div()
                                                .text_size(px(FONT_BODY))
                                                .line_height(px(LINE_BODY))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .child(brands_group_title),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(FONT_CAPTION))
                                                .line_height(px(LINE_CAPTION))
                                                .text_color(pal.text_secondary)
                                                .child(summary),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    pill(count_s, pal.bg_elevated, pal.text_secondary)
                                        .font_family(FONT_MONO),
                                )
                                .child(lucide_icon(IconName::ChevronRight, 16.0, pal.text_muted)),
                        ),
                )
                .into_any_element(),
        );
    } else if !filtered_drivers.is_empty() {
        let cols = if compact { 1 } else { 2 };
        groups.push(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(group_label(brands_group_title, pal))
                .child(render_supported_drivers_grid(
                    &filtered_drivers,
                    cols,
                    lang,
                    pal,
                ))
                .into_any_element(),
        );
    }

    groups
}

pub(super) fn render_diagnostics(
    app: &AudioFlowApp,
    s: &audioflow_core::model::AppSettings,
    compact: bool,
    lang: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let mut col = div().flex().flex_col().gap(px(18.0));
    for g in collect_diagnostics_groups(app, s, compact, lang, "", pal, cx) {
        col = col.child(g);
    }
    col.into_any_element()
}
