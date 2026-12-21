use super::helpers::*;
use super::*;

pub(super) fn collect_audio_groups(
    app: &AudioFlowApp,
    s: &audioflow_core::model::AppSettings,
    lang: &str,
    query: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> Vec<AnyElement> {
    let mut groups = Vec::new();
    let entity_cap = cx.entity().downgrade();
            let apo_status = &app.soft_eq_status;
            let mut apo_controls = div().flex().flex_wrap().items_center().gap(px(8.0));
            if let Some(prog) = &app.soft_eq_progress {
                let stage_text = match prog.stage.as_str() {
                    "downloading" => t(lang, "softEqStageDownloading"),
                    "installing" => t(lang, "softEqStageInstalling"),
                    "selecting" => t(lang, "softEqStageSelecting"),
                    "error" => prog
                        .message
                        .clone()
                        .unwrap_or_else(|| t(lang, "softEqStageError")),
                    _ => prog.stage.clone(),
                };
                let is_dl = prog.stage == "downloading";
                let label = if is_dl && prog.total_bytes > 0 {
                    let dl_mb = prog.downloaded_bytes as f64 / (1024.0 * 1024.0);
                    let tot_mb = prog.total_bytes as f64 / (1024.0 * 1024.0);
                    format!("{stage_text} ({dl_mb:.1}/{tot_mb:.1} MB)")
                } else if is_dl {
                    format!("{stage_text} ({}%)", prog.percent.unwrap_or(0))
                } else {
                    stage_text
                };
                apo_controls = apo_controls.child(pill(label, pal.soft_eq_soft, pal.soft_eq));
                if is_dl {
                    apo_controls = apo_controls.child(
                        danger_btn("settings-apo-cancel", t(lang, "softEqCancelBtn"), pal)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state
                                    .soft_eq_cancel
                                    .store(true, std::sync::atomic::Ordering::SeqCst);
                                cx.notify();
                            })),
                    );
                }
            } else if apo_status.installed {
                apo_controls = apo_controls
                    .child(pill(t(lang, "softEqInstalledBadge"), pal.ok_soft, pal.ok))
                    .child(
                        action_btn(
                            "settings-apo-selector",
                            t(lang, "openDeviceSelector"),
                            true,
                            pal,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_soft_eq_selector(cx);
                        })),
                    )
                    .child(
                        action_btn(
                            "settings-apo-config",
                            t(lang, "softEqOpenConfigDirBtn"),
                            false,
                            pal,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Err(error) = audioflow_core::soft_eq::open_config_dir() {
                                this.notify(error, true, cx);
                            }
                        })),
                    );
            } else {
                apo_controls = apo_controls
                    .child(pill(
                        t(lang, "softEqNotInstalledBadge"),
                        pal.bg_elevated,
                        pal.text_muted,
                    ))
                    .child(
                        action_btn(
                            "settings-apo-install",
                            t(lang, "softEqInstallBtn"),
                            true,
                            pal,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.install_soft_eq(cx);
                        })),
                    )
                    .child(
                        action_btn(
                            "settings-apo-local",
                            t(lang, "softEqLocalBtn"),
                            false,
                            pal,
                        )
                        .on_click(cx.listener(|_this, _, _, cx| {
                            let dialog = rfd::FileDialog::new()
                                .add_filter("Installer", &["exe"]);
                            file_dialog::pick_file(cx, dialog, |this, path, cx| {
                                this.install_soft_eq_from_file(path, cx);
                            });
                        })),
                    )
                    .child(
                        action_btn(
                            "settings-apo-browser",
                            t(lang, "softEqBrowserBtn"),
                            false,
                            pal,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Err(error) = audioflow_core::soft_eq::open_download_page() {
                                this.notify(error, true, cx);
                            }
                        })),
                    );
            }
            let mut g_plug = FilteredGroup::new();
            g_plug.push_row(
                query,
                t(lang, "autoApplyLabel"),
                Some(t(lang, "autoApplyDesc")),
                "auto apply connect plug profile 自动 应用 连接 预设",
                switch_ctrl(
                    "set-aac",
                    s.auto_apply_on_connect,
                    &app.anim,
                    pal,
                    |this, v, w, cx| {
                        this.update_settings_with(|c| c.auto_apply_on_connect = v, w, cx);
                    },
                    cx,
                ),
                pal,
            );
            g_plug.push_row(
                query,
                t(lang, "autoSwitchProcessLabel"),
                None,
                "process app exe auto switch profile 进程 应用 自动切换",
                switch_ctrl(
                    "set-asp",
                    s.auto_switch_by_process,
                    &app.anim,
                    pal,
                    |this, v, w, cx| {
                        this.update_settings_with(|c| c.auto_switch_by_process = v, w, cx);
                    },
                    cx,
                ),
                pal,
            );
            g_plug.push_row(
                query,
                t(lang, "autoDefaultDacLabel"),
                Some(t(lang, "autoDefaultDacDesc")),
                "default output dac connect plug 默认 输出 接入",
                switch_ctrl(
                    "set-asd",
                    s.auto_switch_default_on_dac_connect,
                    &app.anim,
                    pal,
                    |this, v, w, cx| {
                        this.update_settings_with(
                            |c| c.auto_switch_default_on_dac_connect = v,
                            w,
                            cx,
                        );
                    },
                    cx,
                ),
                pal,
            );
            let show_fallback = g_plug.push_row(
                query,
                t(lang, "autoFallbackUnplugLabel"),
                Some(t(lang, "autoFallbackUnplugDesc")),
                "unplug disconnect fallback speaker output 拔出 回退 音箱",
                switch_ctrl(
                    "set-afbu",
                    s.auto_fallback_on_dac_unplug,
                    &app.anim,
                    pal,
                    |this, v, w, cx| {
                        if v
                            && this
                                .settings
                                .fallback_output_device_key
                                .as_deref()
                                .is_none()
                        {
                            let Some(candidate) = this
                                .devices
                                .iter()
                                .find(|device| !device.is_hardware_dac())
                                .cloned()
                            else {
                                this.notify(
                                    t(this.lang(), "fallbackDeviceRequired"),
                                    true,
                                    cx,
                                );
                                return;
                            };
                            let key = candidate.device_key;
                            let name = candidate.name;
                            this.update_settings_with(
                                |settings| {
                                    settings.fallback_output_device_key = Some(key);
                                    settings.fallback_output_device_name = Some(name);
                                    settings.auto_fallback_on_dac_unplug = true;
                                },
                                w,
                                cx,
                            );
                        } else {
                            this.update_settings_with(
                                |settings| settings.auto_fallback_on_dac_unplug = v,
                                w,
                                cx,
                            );
                        }
                    },
                    cx,
                ),
                pal,
            );
            if s.auto_fallback_on_dac_unplug && show_fallback {
                let is_open = app.settings_menu_open == Some("set-dd-fallback-dev");
                let cur_label = s
                    .fallback_output_device_key
                    .as_deref()
                    .and_then(|k| {
                        app.devices
                            .iter()
                            .find(|d| d.device_key == k || d.endpoint_id == k)
                            .map(|d| app.device_display_name(d))
                    })
                    .or_else(|| s.fallback_output_device_name.clone())
                    .unwrap_or_else(|| t(lang, "fallbackDeviceUnset"));
                let fallback_available = s
                    .fallback_output_device_key
                    .as_deref()
                    .is_some_and(|key| {
                        app.devices
                            .iter()
                            .any(|device| device.device_key == key || device.endpoint_id == key)
                    });
                let popover =
                    if app.rendered_popover == Some(PopoverSlot::Settings("set-dd-fallback-dev")) {
                        let p_anim = app.popover_progress.clamp(0.0, 1.0);
                        let mut list = div()
                        .max_h(px(240.0))
                        .pr(px(8.0))
                        .overflow_y_smooth_scrollbar()
                        .id("set-dd-fb-scroll")
                        .scrollbar_compact()
                        .scrollbar_inset_y(px(3.0))
                        .scrollbar_right(px(0.0))
                        .flex()
                        .flex_col()
                        .gap(px(4.0));
                    for dev in &app.devices {
                        let dk = dev.device_key.clone();
                        let dname = dev.name.clone();
                        let active = s.fallback_output_device_key.as_deref() == Some(dk.as_str())
                            || s.fallback_output_device_key.as_deref()
                                == Some(dev.endpoint_id.as_str());
                        list = list.child(
                            div()
                                .id(SharedString::from(format!("set-fb-opt-{}", dev.endpoint_id)))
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
                                    move |st| st.bg(h)
                                })
                                .text_size(px(13.0))
                                .text_color(if active {
                                    pal.accent
                                } else {
                                    pal.text_primary
                                })
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.settings_menu_open = None;
                                    let k = dk.clone();
                                    let n = dname.clone();
                                    this.update_settings_with(
                                        |c| {
                                            c.fallback_output_device_key = Some(k);
                                            c.fallback_output_device_name = Some(n);
                                        },
                                        w,
                                        cx,
                                    );
                                }))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .truncate()
                                        .child(app.device_display_name(dev)),
                                )
                                .when(active, |e| {
                                    e.child(lucide_icon(IconName::Check, 13.0, pal.accent))
                                }),
                        );
                    }
                    Some(
                        div()
                            .absolute()
                            .top(px(36.0))
                            .right_0()
                            .w(px(0.0))
                            .h(px(0.0))
                            .child(anchored_popover_shell(
                                pal,
                                app.overlay_blur_snapshot.clone(),
                                Anchor::TopRight,
                                0.0,
                                p_anim,
                                div()
                                    .w(px(260.0))
                                    .pl(px(5.0))
                                    .py(px(5.0))
                                    .pr(px(2.0))
                                    .child(list),
                            )),
                    )
                } else {
                    None
                };
                let trigger = div()
                    .relative()
                    .child(
                        div()
                            .id("set-dd-fallback-dev")
                            .cursor_pointer()
                            .w(px(240.0))
                            .h(px(36.0))
                            .px(px(12.0))
                            .rounded(px(10.0))
                            .bg(pal.bg_elevated)
                            .border_1()
                            .border_color(if is_open {
                                pal.accent
                            } else {
                                pal.border_subtle
                            })
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .text_size(px(FONT_SUB))
                            .text_color(pal.text_primary)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let opening =
                                    this.settings_menu_open != Some("set-dd-fallback-dev");
                                this.close_all_popovers(cx);
                                if opening {
                                    this.settings_menu_open = Some("set-dd-fallback-dev");
                                }
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .child(cur_label),
                            )
                            .child(lucide_icon(
                                IconName::ChevronDown,
                                13.0,
                                pal.text_secondary,
                            )),
                    )
                    .when_some(popover, |e, p| e.child(p))
                    .into_any_element();
                g_plug.push_hint(
                    query,
                    t(lang, "fallbackDeviceLabel"),
                    (!fallback_available)
                        .then(|| t(lang, "fallbackDeviceOfflineWarning")),
                    "fallback output target device unplug warning 回退 目标 输出 设备",
                    trigger,
                    pal,
                );
            }
            g_plug.push_row(
                query,
                t(lang, "volumeChimeLabel"),
                Some(t(lang, "volumeChimeDesc")),
                "volume chime sound feedback beep 音量 提示音 反馈 音效",
                switch_ctrl(
                    "set-vol-chime",
                    s.volume_chime_enabled,
                    &app.anim,
                    pal,
                    |this, v, w, cx| {
                        this.update_settings_with(|c| c.volume_chime_enabled = v, w, cx);
                    },
                    cx,
                ),
                pal,
            );
            g_plug.push_hint(
                query,
                t(lang, "liveSyncLabel"),
                Some(t(lang, "liveSyncDesc")),
                "live hardware sync poll background knob button 实时 硬件 同步 轮询 旋钮 按键",
                switch_ctrl(
                    "set-live-sync",
                    s.live_hardware_sync_enabled,
                    &app.anim,
                    pal,
                    |this, v, w, cx| {
                        this.update_settings_with(|c| c.live_hardware_sync_enabled = v, w, cx);
                    },
                    cx,
                ),
                pal,
            );
            if let Some(el) = g_plug.finish(t(lang, "groupPlugAutomation"), pal) {
                groups.push(el);
            }

            let mut g_devs = FilteredGroup::new();
            for (idx, dev) in app.devices.iter().enumerate() {
                let display_name = app.device_display_name(dev);
                let has_alias = s.device_aliases.contains_key(&dev.device_key);
                let is_hidden = s.hidden_device_keys.contains(&dev.device_key);
                let desc = if has_alias {
                    Some(format!(
                        "{}: {}",
                        t(lang, "deviceOriginalNameLabel"),
                        dev.name
                    ))
                } else {
                    dev.capabilities.as_ref().map(|c| c.driver_name.clone())
                };
                let dk_rename = dev.device_key.clone();
                let orig_name = dev.name.clone();
                let dk_hide = dev.device_key.clone();
                let mut ctrl = div().flex().items_center().gap(px(8.0));
                if is_hidden {
                    ctrl = ctrl.child(pill(
                        t(lang, "deviceHiddenBadge"),
                        pal.bg_elevated,
                        pal.text_muted,
                    ));
                }
                ctrl = ctrl
                    .child(
                        action_btn(
                            SharedString::from(format!("dev-alias-{idx}")),
                            t(lang, "deviceRenameBtn"),
                            false,
                            pal,
                        )
                        .when(!app.data_operation_busy, |button| button.on_click(cx.listener(move |this, _, window, cx| {
                            this.open_device_alias_modal(
                                dk_rename.clone(),
                                orig_name.clone(),
                                window,
                                cx,
                            );
                        })))
                        .when(app.data_operation_busy, |button| button.opacity(0.35)),
                    )
                    .child(
                        action_btn(
                            SharedString::from(format!("dev-hide-{idx}")),
                            if is_hidden {
                                t(lang, "deviceShowBtn")
                            } else {
                                t(lang, "deviceHideBtn")
                            },
                            is_hidden,
                            pal,
                        )
                        .when(!app.data_operation_busy, |button| button.on_click(cx.listener(move |this, _, window, cx| {
                            this.toggle_device_hidden(dk_hide.clone(), window, cx);
                        })))
                        .when(app.data_operation_busy, |button| button.opacity(0.35)),
                    );
                let kw = format!(
                    "device alias rename hide show visibility {} {} 设备 别名 重命名 隐藏 显示 管理",
                    dev.name, display_name
                );
                g_devs.push_hint(query, display_name, desc, &kw, ctrl.into_any_element(), pal);
            }
            for (idx, hidden_key) in s.hidden_device_keys.iter().enumerate() {
                if app.devices.iter().any(|d| &d.device_key == hidden_key) {
                    continue;
                }
                let label = s
                    .device_aliases
                    .get(hidden_key)
                    .cloned()
                    .unwrap_or_else(|| hidden_key.clone());
                let dk_unhide = hidden_key.clone();
                let ctrl = div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(pill(
                        t(lang, "deviceHiddenBadge"),
                        pal.bg_elevated,
                        pal.text_muted,
                    ))
                    .child(
                        action_btn(
                            SharedString::from(format!("dev-unhide-offline-{idx}")),
                            t(lang, "deviceShowBtn"),
                            true,
                            pal,
                        )
                        .when(!app.data_operation_busy, |button| button.on_click(cx.listener(move |this, _, window, cx| {
                            this.toggle_device_hidden(dk_unhide.clone(), window, cx);
                        })))
                        .when(app.data_operation_busy, |button| button.opacity(0.35)),
                    );
                let kw = format!(
                    "device alias hidden offline show restore {} {} 设备 隐藏 离线 恢复 显示",
                    hidden_key, label
                );
                g_devs.push_hint(
                    query,
                    label,
                    Some(t(lang, "deviceOfflineHiddenDesc")),
                    &kw,
                    ctrl.into_any_element(),
                    pal,
                );
            }
            if let Some(el) = g_devs.finish(t(lang, "groupDeviceManagement"), pal) {
                groups.push(el);
            }

            let mut target_options: Vec<(String, SharedString)> = vec![
                ("none".into(), SharedString::from(t(lang, "targetNone"))),
                (
                    "harman_ie_2019".into(),
                    SharedString::from(t(lang, "targetHarmanIe")),
                ),
                (
                    "harman_oe_2018".into(),
                    SharedString::from(t(lang, "targetHarmanOe")),
                ),
                (
                    "ief_neutral_2023".into(),
                    SharedString::from(t(lang, "targetIefNeutral")),
                ),
                ("jm1_5128".into(), SharedString::from("JM-1 (5128 Meta)")),
                ("bk5128_df".into(), SharedString::from("B&K 5128 DF")),
                (
                    "ief_pref_2025".into(),
                    SharedString::from("IEF Preference 2025"),
                ),
                ("flat".into(), SharedString::from(t(lang, "targetFlat"))),
            ];
            for ct in &app.custom_targets {
                target_options.push((
                    format!("saved:{}", ct.id),
                    SharedString::from(ct.name.clone()),
                ));
            }
            let cur_target_label = target_options
                .iter()
                .find(|(id, _)| id == &s.peq_default_target_preset)
                .map(|(_, l)| l.clone())
                .unwrap_or_else(|| SharedString::from(t(lang, "targetNone")));
            let is_target_open = app.settings_menu_open == Some("set-dd-peq-target");
            let target_popover =
                if app.rendered_popover == Some(PopoverSlot::Settings("set-dd-peq-target")) {
                    let p_anim = app.popover_progress.clamp(0.0, 1.0);
                    let mut list = div()
                    .max_h(px(268.0))
                    .pr(px(8.0))
                    .overflow_y_smooth_scrollbar()
                    .id("set-dd-peq-target-scroll")
                    .scrollbar_compact()
                    .scrollbar_inset_y(px(3.0))
                    .scrollbar_right(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(px(4.0));
                for (idx, (opt_id, label)) in target_options.iter().enumerate() {
                    let active = opt_id == &s.peq_default_target_preset;
                    let val = opt_id.clone();
                    list = list.child(
                        div()
                            .id(SharedString::from(format!("set-peq-target-opt-{idx}")))
                            .cursor_pointer()
                            .flex_shrink_0()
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
                                move |st| st.bg(h)
                            })
                            .text_size(px(FONT_SUB))
                            .text_color(if active {
                                pal.accent
                            } else {
                                pal.text_primary
                            })
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.settings_menu_open = None;
                                let v = val.clone();
                                this.update_settings_with(
                                    |c| c.peq_default_target_preset = v,
                                    w,
                                    cx,
                                );
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .child(label.clone()),
                            )
                            .when(active, |e| {
                                e.child(lucide_icon(IconName::Check, 13.0, pal.accent))
                            }),
                    );
                }
                Some(
                    div()
                        .absolute()
                        .top(px(34.0))
                        .right_0()
                        .w(px(0.0))
                        .h(px(0.0))
                        .child(anchored_popover_shell(
                            pal,
                            app.overlay_blur_snapshot.clone(),
                            Anchor::TopRight,
                            0.0,
                            p_anim,
                            div()
                                .w(px(230.0))
                                .pl(px(5.0))
                                .py(px(5.0))
                                .pr(px(2.0))
                                .child(list),
                        )),
                )
            } else {
                None
            };
            let target_ctrl = div()
                .relative()
                .flex_shrink_0()
                .child(
                    div()
                        .id("set-dd-peq-target")
                        .cursor_pointer()
                        .w(px(210.0))
                        .h(px(34.0))
                        .px(px(12.0))
                        .rounded(px(9.0))
                        .bg(pal.bg_elevated)
                        .hover({
                            let h = pal.bg_elevated_hover;
                            let b = pal.border_strong;
                            move |st| st.bg(h).border_color(b)
                        })
                        .border_1()
                        .border_color(if is_target_open {
                            pal.accent
                        } else {
                            pal.border_subtle
                        })
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .text_size(px(14.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_primary)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let opening = this.settings_menu_open != Some("set-dd-peq-target");
                            this.close_all_popovers(cx);
                            if opening {
                                this.settings_menu_open = Some("set-dd-peq-target");
                            }
                            cx.notify();
                        }))
                        .child(div().flex_1().min_w(px(0.0)).truncate().child(cur_target_label))
                        .child(lucide_icon(
                            IconName::ChevronDown,
                            13.0,
                            pal.text_secondary,
                        )),
                )
                .when_some(target_popover, |e, p| e.child(p))
                .into_any_element();

            let mut g_peq = FilteredGroup::new();
            g_peq.push_row(
                query,
                t(lang, "peqDefaultTargetLabel"),
                Some(t(lang, "peqDefaultTargetDesc")),
                "peq target curve harman ief jm1 default reference 目标曲线 哈曼 参考",
                target_ctrl,
                pal,
            );
            g_peq.push_row(
                query,
                t(lang, "peqLoudnessDefLabel"),
                Some(format!(
                    "{} {}",
                    t(lang, "peqLoudnessDefDesc"),
                    t(lang, "appliesNowAndStartupDefault")
                )),
                "peq ab loudness match default compare 响度 匹配 对比 默认",
                switch_ctrl(
                    "set-peq-loudness-def",
                    s.peq_loudness_match_default,
                    &app.anim,
                    pal,
                    |this, v, w, cx| {
                        this.update_settings_with(|c| c.peq_loudness_match_default = v, w, cx);
                    },
                    cx,
                ),
                pal,
            );
            g_peq.push_row(
                query,
                t(lang, "peqRtaDefLabel"),
                Some(format!(
                    "{} {}",
                    t(lang, "peqRtaDefDesc"),
                    t(lang, "appliesNowAndStartupDefault")
                )),
                "peq rta spectrum analyzer default 频谱 实时 默认",
                switch_ctrl(
                    "set-peq-rta-def",
                    s.peq_rta_default,
                    &app.anim,
                    pal,
                    |this, v, w, cx| {
                        this.update_settings_with(|c| c.peq_rta_default = v, w, cx);
                    },
                    cx,
                ),
                pal,
            );
            g_peq.push_row(
                query,
                t(lang, "autoPreampDefLabel"),
                Some(format!(
                    "{} {}",
                    t(lang, "autoPreampDefDesc"),
                    t(lang, "appliesNowAndStartupDefault")
                )),
                "auto preamp clipping headroom peq eq 防削波 前级 均衡器",
                switch_ctrl(
                    "set-auto-preamp-def",
                    s.auto_preamp_default,
                    &app.anim,
                    pal,
                    |this, v, w, cx| {
                        this.auto_preamp = v;
                        this.update_settings_with(|c| c.auto_preamp_default = v, w, cx);
                    },
                    cx,
                ),
                pal,
            );
            g_peq.push_row(
                query,
                t(lang, "peqLivePreviewLabel"),
                Some(t(lang, "peqLivePreviewDesc")),
                "peq live ram preview realtime eq 实时 预览",
                switch_ctrl(
                    "set-ram",
                    s.peq_live_ram_preview,
                    &app.anim,
                    pal,
                    |this, v, w, cx| {
                        this.set_peq_live_preview(v, w, cx);
                    },
                    cx,
                ),
                pal,
            );
            let show_safe_vol = g_peq.push_hint(
                query,
                t(lang, "safeVolLabel"),
                Some(t(lang, "safeVolDesc")),
                "safe volume limit cap protection hearing 防炸耳 音量 上限 保护",
                switch_ctrl(
                    "set-svl",
                    s.safe_volume_limit_enabled,
                    &app.anim,
                    pal,
                    |this, v, w, cx| {
                        this.update_settings_with(|c| c.safe_volume_limit_enabled = v, w, cx);
                    },
                    cx,
                ),
                pal,
            );
            if s.safe_volume_limit_enabled && show_safe_vol {
                g_peq.push_custom(
                    div()
                        .mb(px(14.0))
                        .px(px(14.0))
                        .py(px(10.0))
                        .rounded(px(10.0))
                        .bg(pal.bg_canvas)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(16.0))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(t(lang, "safeVolCeilingLabel")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .max_w(px(300.0))
                                .flex()
                                .items_center()
                                .gap(px(12.0))
                                .child(div().flex_1().child(interactive_slider(
                                    "set-svl-slider",
                                    s.safe_volume_limit_percent as f32,
                                    20.0,
                                    100.0,
                                    5.0,
                                    None,
                                    pal,
                                    move |v, w, cx| {
                                        let _ = entity_cap.update(cx, |this, cx| {
                                            this.update_settings_with(
                                                |c| c.safe_volume_limit_percent = v.round() as u8,
                                                w,
                                                cx,
                                            );
                                        });
                                    },
                                )))
                                .child(
                                    div()
                                        .w(px(52.0))
                                        .text_right()
                                        .font_family(FONT_MONO)
                                        .text_size(px(14.0))
                                        .text_color(pal.text_secondary)
                                        .child(format!("{}%", s.safe_volume_limit_percent)),
                                ),
                        )
                        .into_any_element(),
                );
            }
            if let Some(el) = g_peq.finish(t(lang, "groupPeqSafety"), pal) {
                groups.push(el);
            }

            let mut g_soft = FilteredGroup::new();
            g_soft.push_hint(
                query,
                t(lang, "softEqEngineLabel"),
                Some(t(lang, "softEqEngineDesc")),
                "equalizer apo soft eq software engine 软 均衡器 引擎",
                apo_controls.into_any_element(),
                pal,
            );

            let active_libusb0 = app
                .active_device()
                .and_then(audioflow_core::libusb0_driver::active_libusb0_device)
                .or_else(|| {
                    app.devices
                        .iter()
                        .find_map(audioflow_core::libusb0_driver::active_libusb0_device)
                });
            let pending_libusb0 = app
                .active_device()
                .and_then(audioflow_core::libusb0_driver::needs_libusb0_guide)
                .or_else(|| {
                    app.devices
                        .iter()
                        .find_map(audioflow_core::libusb0_driver::needs_libusb0_guide)
                });
            let libusb0_busy = app.libusb0_busy;
            let mut ep0_ctrl = div().flex().flex_wrap().items_center().gap(px(8.0));
            if let Some(c) = active_libusb0 {
                let vid = c.vid;
                let pid = c.pid;
                ep0_ctrl = ep0_ctrl
                    .child(pill(
                        format!("{} ({:04X}:{:04X})", c.display_name, vid, pid),
                        pal.ok_soft,
                        pal.ok,
                    ))
                    .child(
                        danger_btn(
                            "settings-libusb0-uninstall",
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
                                this.uninstall_builtin_libusb0_driver(vid, pid, cx);
                            }))
                        }),
                    );
            } else if let Some(c) = pending_libusb0 {
                let vid = c.vid;
                let pid = c.pid;
                ep0_ctrl = ep0_ctrl
                    .child(pill(
                        format!("{} ({:04X}:{:04X})", c.display_name, vid, pid),
                        pal.bg_elevated,
                        pal.text_secondary,
                    ))
                    .child(
                        action_btn(
                            "settings-libusb0-install",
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
                                this.install_builtin_libusb0_driver(vid, pid, cx);
                            }))
                        }),
                    );
            } else {
                ep0_ctrl = ep0_ctrl.child(pill(
                    t(lang, "libusb0ReadyHint"),
                    pal.bg_elevated,
                    pal.text_muted,
                ));
            }
            g_soft.push_hint(
                query,
                t(lang, "libusb0SettingsLabel"),
                Some(t(lang, "libusb0SettingsDesc")),
                "libusb0 libusb ep0 tanchjim luna space shanling onix driver 天使吉米 山灵 驱动 过滤",
                ep0_ctrl.into_any_element(),
                pal,
            );
            if let Some(el) = g_soft.finish(t(lang, "groupSoftEqEngine"), pal) {
                groups.push(el);
            }

            groups
}

pub(super) fn render_audio(
    app: &AudioFlowApp,
    s: &audioflow_core::model::AppSettings,
    lang: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let mut col = div().flex().flex_col().gap(px(18.0));
    for g in collect_audio_groups(app, s, lang, "", pal, cx) {
        col = col.child(g);
    }
    col.into_any_element()
}
