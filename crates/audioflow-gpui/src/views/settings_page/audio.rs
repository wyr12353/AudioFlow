use super::helpers::*;
use super::*;
use crate::theme::{FONT_SUB, RADIUS_CONTROL};
use crate::views::widgets::{
    soft_eq_progress_badge, soft_eq_progress_label, soft_eq_status_badge,
};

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
                this.update_settings_with(|c| c.auto_switch_default_on_dac_connect = v, w, cx);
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
                if v && this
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
                        this.notify(t(this.lang(), "fallbackDeviceRequired"), true, cx);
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
        let cur_label: SharedString = s
            .fallback_output_device_key
            .as_deref()
            .and_then(|k| {
                app.devices
                    .iter()
                    .find(|d| d.device_key == k || d.endpoint_id == k)
                    .map(|d| SharedString::from(app.device_display_name(d)))
            })
            .or_else(|| s.fallback_output_device_name.clone().map(SharedString::from))
            .unwrap_or_else(|| t(lang, "fallbackDeviceUnset"));
        let fallback_active_idx = s.fallback_output_device_key.as_deref().and_then(|key| {
            app.devices
                .iter()
                .position(|device| device.device_key == key || device.endpoint_id == key)
        });
        let fallback_available = fallback_active_idx.is_some();
        let fb_devices: Vec<(String, String)> = app
            .devices
            .iter()
            .map(|d| (d.device_key.clone(), d.name.clone()))
            .collect();
        let fb_options: Vec<(String, SharedString)> = app
            .devices
            .iter()
            .map(|d| {
                (
                    d.endpoint_id.clone(),
                    SharedString::from(app.device_display_name(d)),
                )
            })
            .collect();
        let trigger = settings_dropdown_opts(
            "set-dd-fallback-dev",
            fb_options,
            fallback_active_idx,
            Some(cur_label),
            240.0,
            260.0,
            app,
            pal,
            move |this, idx, w, cx| {
                if let Some((dk, dname)) = fb_devices.get(idx) {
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
                }
            },
            cx,
        );
        g_plug.push_hint(
            query,
            t(lang, "fallbackDeviceLabel"),
            (!fallback_available).then(|| t(lang, "fallbackDeviceOfflineWarning")),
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
                action_btn_opts(
                    SharedString::from(format!("dev-alias-{idx}")),
                    t(lang, "deviceRenameBtn"),
                    false,
                    app.data_operation_busy,
                    pal,
                )
                .when(!app.data_operation_busy, |button| {
                    button.on_click(cx.listener(move |this, _, window, cx| {
                        this.open_device_alias_modal(
                            dk_rename.clone(),
                            orig_name.clone(),
                            window,
                            cx,
                        );
                    }))
                }),
            )
            .child(
                action_btn_opts(
                    SharedString::from(format!("dev-hide-{idx}")),
                    if is_hidden {
                        t(lang, "deviceShowBtn")
                    } else {
                        t(lang, "deviceHideBtn")
                    },
                    is_hidden,
                    app.data_operation_busy,
                    pal,
                )
                .when(!app.data_operation_busy, |button| {
                    button.on_click(cx.listener(move |this, _, window, cx| {
                        this.toggle_device_hidden(dk_hide.clone(), window, cx);
                    }))
                }),
            );
        let kw = format!(
            "device alias rename hide show visibility {} {} 设备 别名 重命名 隐藏 显示 管理",
            dev.name, display_name
        );
        g_devs.push_hint(
            query,
            display_name,
            desc.map(SharedString::from),
            &kw,
            ctrl.into_any_element(),
            pal,
        );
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
                action_btn_opts(
                    SharedString::from(format!("dev-unhide-offline-{idx}")),
                    t(lang, "deviceShowBtn"),
                    true,
                    app.data_operation_busy,
                    pal,
                )
                .when(!app.data_operation_busy, |button| {
                    button.on_click(cx.listener(move |this, _, window, cx| {
                        this.toggle_device_hidden(dk_unhide.clone(), window, cx);
                    }))
                }),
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

    let mut target_options: Vec<(String, SharedString)> =
        crate::views::peq_editor::builtin_target_presets(lang)
            .into_iter()
            .map(|(id, lbl)| (id.to_string(), lbl))
            .collect();
    for ct in &app.custom_targets {
        target_options.push((
            format!("saved:{}", ct.id),
            SharedString::from(ct.name.clone()),
        ));
    }
    let target_ids: Vec<String> = target_options.iter().map(|(id, _)| id.clone()).collect();
    let target_active_idx = target_ids
        .iter()
        .position(|id| id == &s.peq_default_target_preset);
    let target_ctrl = settings_dropdown_opts(
        "set-dd-peq-target",
        target_options,
        target_active_idx,
        Some(t(lang, "targetNone")),
        210.0,
        230.0,
        app,
        pal,
        move |this, idx, w, cx| {
            if let Some(val) = target_ids.get(idx) {
                let v = val.clone();
                this.update_settings_with(|c| c.peq_default_target_preset = v, w, cx);
            }
        },
        cx,
    );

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
        Some(
            format!(
                "{} {}",
                t(lang, "peqLoudnessDefDesc"),
                t(lang, "appliesNowAndStartupDefault")
            )
            .into(),
        ),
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
        Some(
            format!(
                "{} {}",
                t(lang, "peqRtaDefDesc"),
                t(lang, "appliesNowAndStartupDefault")
            )
            .into(),
        ),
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
        Some(
            format!(
                "{} {}",
                t(lang, "autoPreampDefDesc"),
                t(lang, "appliesNowAndStartupDefault")
            )
            .into(),
        ),
        "auto preamp clipping headroom peq eq 防削波 前级 均衡器",
        switch_ctrl(
            "set-auto-preamp-def",
            s.auto_preamp_default,
            &app.anim,
            pal,
            |this, v, w, cx| {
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
                .rounded(px(RADIUS_CONTROL))
                .bg(pal.bg_canvas)
                .border_1()
                .border_color(pal.border_subtle)
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(16.0))
                .child(
                    div()
                        .text_size(px(FONT_SUB))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(t(lang, "safeVolCeilingLabel")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(180.0))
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
                                .flex_shrink_0()
                                .w(px(52.0))
                                .text_right()
                                .font_family(FONT_MONO)
                                .text_size(px(FONT_SUB))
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
    let soft_eq_busy = app.soft_eq_progress.is_some();
    let engine_desc = if let Some(prog) = &app.soft_eq_progress {
        Some(soft_eq_progress_label(lang, prog))
    } else if let Some(err) = &app.soft_eq_last_error {
        Some(SharedString::from(err.clone()))
    } else {
        Some(t(lang, "softEqEngineDesc"))
    };
    let mut engine_controls = div().flex().flex_wrap().items_center().justify_end().gap(px(8.0));
    if let Some(prog) = &app.soft_eq_progress {
        let (bg, fg) = if prog.stage == "error" {
            (pal.danger_soft, pal.danger)
        } else {
            (pal.soft_eq_soft, pal.soft_eq)
        };
        engine_controls = engine_controls.child(pill(
            soft_eq_progress_badge(lang, prog),
            bg,
            fg,
        ));
    } else if app.soft_eq_last_error.is_some() {
        engine_controls = engine_controls.child(pill(
            t(lang, "softEqBadgeFailed"),
            pal.danger_soft,
            pal.danger,
        ));
    } else if apo_status.installed {
        engine_controls =
            engine_controls.child(pill(t(lang, "softEqInstalledBadge"), pal.ok_soft, pal.ok));
    } else {
        engine_controls = engine_controls.child(pill(
            t(lang, "softEqNotInstalledBadge"),
            pal.bg_elevated,
            pal.text_muted,
        ));
    }
    if apo_status.installed && !soft_eq_busy {
        engine_controls = engine_controls.child(
            danger_btn(
                "settings-apo-uninstall-engine",
                t(lang, "softEqUninstallEngine"),
                pal,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.uninstall_soft_eq_engine(cx);
            })),
        );
    }
    g_soft.push_hint(
        query,
        t(lang, "softEqEngineLabel"),
        engine_desc,
        "audioflow dsp soft eq software engine 软 均衡器 自研",
        engine_controls.into_any_element(),
        pal,
    );
    for (index, dev) in app
        .devices
        .iter()
        .filter(|dev| dev.soft_eq_status.is_some())
        .enumerate()
    {
        let Some(status) = dev.soft_eq_status.as_ref() else {
            continue;
        };
        let endpoint_id = dev.endpoint_id.clone();
        let bound = status.engine_installed && status.endpoint_enabled;
        let (badge_label, badge_bg, badge_fg) = soft_eq_status_badge(lang, status, pal);
        let mut controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(8.0))
            .max_w_full()
            .child(pill(badge_label, badge_bg, badge_fg));
        if bound {
            let install_endpoint = endpoint_id.clone();
            let remove_endpoint = endpoint_id.clone();
            controls = controls
                .child(
                    action_btn(
                        format!("settings-apo-install-{index}"),
                        t(lang, "softEqRepairDevice"),
                        false,
                        pal,
                    )
                    .when(soft_eq_busy, |el| el.opacity(0.45).cursor_default())
                    .when(!soft_eq_busy, |el| {
                        el.on_click(cx.listener(move |this, _, _, cx| {
                            this.install_soft_eq_for(install_endpoint.clone(), cx);
                        }))
                    }),
                )
                .child(
                    danger_btn(
                        format!("settings-apo-remove-{index}"),
                        t(lang, "softEqRemoveDevice"),
                        pal,
                    )
                    .when(soft_eq_busy, |el| el.opacity(0.45).cursor_default())
                    .when(!soft_eq_busy, |el| {
                        el.on_click(cx.listener(move |this, _, _, cx| {
                            this.remove_soft_eq_device_for(remove_endpoint.clone(), cx);
                        }))
                    }),
                );
            if status.child_apo_ok == Some(false) {
                let disable_endpoint = endpoint_id.clone();
                controls = controls.child(
                    action_btn(
                        format!("settings-apo-disable-original-{index}"),
                        t(lang, "softEqDisableOriginal"),
                        false,
                        pal,
                    )
                    .when(soft_eq_busy, |el| el.opacity(0.45).cursor_default())
                    .when(!soft_eq_busy, |el| {
                        el.on_click(cx.listener(move |this, _, _, cx| {
                            this.disable_original_apo_for(disable_endpoint.clone(), cx);
                        }))
                    }),
                );
            }
        } else {
            let install_endpoint = endpoint_id.clone();
            controls = controls.child(
                action_btn(
                    format!("settings-apo-install-{index}"),
                    t(lang, "softEqInstallBtn"),
                    true,
                    pal,
                )
                .when(soft_eq_busy, |el| el.opacity(0.45).cursor_default())
                .when(!soft_eq_busy, |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        this.install_soft_eq_for(install_endpoint.clone(), cx);
                    }))
                }),
            );
        }
        let soft_display_name = app.device_display_name(dev);
        g_soft.push_row(
            query,
            soft_display_name.clone(),
            None,
            &format!(
                "audioflow dsp soft eq device 设备 软 均衡器 {} {}",
                dev.name, soft_display_name
            ),
            controls.into_any_element(),
            pal,
        );
    }

    if let Some(el) = g_soft.finish(t(lang, "groupSoftEqEngine"), pal) {
        groups.push(el);
    }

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
    g_ep0.push_hint(
        query,
        t(lang, "libusb0SettingsLabel"),
        Some(t(lang, "libusb0SettingsDesc")),
        "libusb0 libusb ep0 tanchjim luna space shanling onix driver 天使吉米 山灵 驱动 过滤",
        ep0_ctrl,
        pal,
    );
    if let Some(el) = g_ep0.finish(t(lang, "groupUsbControlDriver"), pal) {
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
