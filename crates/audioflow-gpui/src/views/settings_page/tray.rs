use super::helpers::*;
use super::*;

pub(super) fn collect_tray_groups(
    app: &AudioFlowApp,
    s: &audioflow_core::model::AppSettings,
    lang: &str,
    query: &str,
    pal: &AppPalette,
    section: SettingsSection,
    cx: &mut Context<AudioFlowApp>,
) -> Vec<AnyElement> {
    let mut groups = Vec::new();
    if section == SettingsSection::General {
        let close_ctrl = settings_dropdown(
            "set-dd-close",
            vec![
                ("tray", t(lang, "closeActionTray")),
                ("exit", t(lang, "closeActionExit")),
            ],
            if s.close_to_tray { 0 } else { 1 },
            SETTINGS_DROPDOWN_W,
            app,
            pal,
            |this, idx, window, cx| {
                this.update_settings_with(|c| c.close_to_tray = idx == 0, window, cx);
            },
            cx,
        );

        let mut g_startup = FilteredGroup::new();
        g_startup.push_row(
            query,
            t(lang, "autostartLabel"),
            None,
            "autostart startup boot windows login 开机 自启 启动",
            switch_ctrl(
                "set-autostart",
                s.autostart,
                &app.anim,
                pal,
                |this, v, w, cx| {
                    this.update_settings_with(|c| c.autostart = v, w, cx);
                },
                cx,
            ),
            pal,
        );
        g_startup.push_row(
            query,
            t(lang, "startToTrayLabel"),
            None,
            "start minimize tray background 启动 托盘 最小化 静默",
            switch_ctrl(
                "set-stt",
                s.start_to_tray,
                &app.anim,
                pal,
                |this, v, w, cx| {
                    this.update_settings_with(|c| c.start_to_tray = v, w, cx);
                },
                cx,
            ),
            pal,
        );
        g_startup.push_row(
            query,
            t(lang, "skipSplashLabel"),
            None,
            "skip splash startup animation fast launch 跳过 启动 动画 开屏",
            switch_ctrl(
                "set-skip-splash",
                s.skip_splash,
                &app.anim,
                pal,
                |this, v, w, cx| {
                    this.update_settings_with(|c| c.skip_splash = v, w, cx);
                },
                cx,
            ),
            pal,
        );
        g_startup.push_row(
            query,
            t(lang, "closeActionLabel"),
            None,
            "close hide quit exit tray 关闭 托盘 退出",
            close_ctrl,
            pal,
        );
        if let Some(el) = g_startup.finish(t(lang, "groupStartup"), pal) {
            groups.push(el);
        }

        let mut g_win = FilteredGroup::new();
        g_win.push_row(
            query,
            t(lang, "rememberBoundsLabel"),
            None,
            "window size position bounds remember 窗口 尺寸 位置 记忆",
            switch_ctrl(
                "set-rem-bounds",
                s.remember_window_bounds,
                &app.anim,
                pal,
                |this, v, w, cx| {
                    this.update_settings_with(|c| c.remember_window_bounds = v, w, cx);
                },
                cx,
            ),
            pal,
        );
        g_win.push_row(
            query,
            t(lang, "startPinLabel"),
            None,
            "pin always on top window 置顶 窗口",
            switch_ctrl(
                "set-aot",
                s.start_always_on_top,
                &app.anim,
                pal,
                |this, v, w, cx| {
                    this.update_settings_with(|c| c.start_always_on_top = v, w, cx);
                },
                cx,
            ),
            pal,
        );
        g_win.push_row(
            query,
            t(lang, "sidebarCollapsedDefLabel"),
            None,
            "sidebar collapsed compact narrow default remember 侧边栏 折叠 紧凑 默认 记忆",
            switch_ctrl(
                "set-sb-collapsed",
                s.sidebar_collapsed_default,
                &app.anim,
                pal,
                |this, v, w, cx| {
                    this.update_settings_with(|c| c.sidebar_collapsed_default = v, w, cx);
                },
                cx,
            ),
            pal,
        );
        g_win.push_row(
            query,
            t(lang, "hideNonHwLabel"),
            Some(t(lang, "hideNonHwDesc")),
            "hide non hardware dac sidebar filter 隐藏 非硬件",
            switch_ctrl(
                "set-hide-non-hw",
                s.hide_non_hardware_devices,
                &app.anim,
                pal,
                |this, v, w, cx| {
                    this.update_settings_with(|c| c.hide_non_hardware_devices = v, w, cx);
                },
                cx,
            ),
            pal,
        );
        g_win.push_row(
            query,
            t(lang, "showSysBadgeLabel"),
            s.hide_non_hardware_devices
                .then(|| t(lang, "showSysBadgeHiddenHint")),
            "sidebar system audio badge 标签 系统音频 侧边栏",
            if s.hide_non_hardware_devices {
                switch_ctrl_disabled("set-sys-badge", s.show_system_audio_badge, &app.anim, pal)
            } else {
                switch_ctrl(
                    "set-sys-badge",
                    s.show_system_audio_badge,
                    &app.anim,
                    pal,
                    |this, v, w, cx| {
                        this.update_settings_with(|c| c.show_system_audio_badge = v, w, cx);
                    },
                    cx,
                )
            },
            pal,
        );
        if let Some(el) = g_win.finish(t(lang, "groupSidebarWindow"), pal) {
            groups.push(el);
        }

        let mut g_tray = FilteredGroup::new();
        g_tray.push_row(
            query,
            t(lang, "trayProfilesLabel"),
            None,
            "tray menu profiles presets headphone 托盘 预设 耳机库",
            switch_ctrl(
                "set-tp",
                s.tray_show_profiles,
                &app.anim,
                pal,
                |this, v, w, cx| {
                    this.update_settings_with(|c| c.tray_show_profiles = v, w, cx);
                },
                cx,
            ),
            pal,
        );
        g_tray.push_row(
            query,
            t(lang, "trayGainLabel"),
            None,
            "tray menu gain 托盘 增益 推力",
            switch_ctrl(
                "set-tg",
                s.tray_show_gain,
                &app.anim,
                pal,
                |this, v, w, cx| {
                    this.update_settings_with(|c| c.tray_show_gain = v, w, cx);
                },
                cx,
            ),
            pal,
        );
        g_tray.push_row(
            query,
            t(lang, "trayLedLabel"),
            None,
            "tray menu led light 托盘 指示灯 灯控",
            switch_ctrl(
                "set-tl",
                s.tray_show_led,
                &app.anim,
                pal,
                |this, v, w, cx| {
                    this.update_settings_with(|c| c.tray_show_led = v, w, cx);
                },
                cx,
            ),
            pal,
        );
        g_tray.push_row(
            query,
            t(lang, "trayFormatsLabel"),
            None,
            "tray menu format sample rate pcm 托盘 采样率 位深 格式",
            switch_ctrl(
                "set-tf",
                s.tray_show_formats,
                &app.anim,
                pal,
                |this, v, w, cx| {
                    this.update_settings_with(|c| c.tray_show_formats = v, w, cx);
                },
                cx,
            ),
            pal,
        );
        if let Some(el) = g_tray.finish(t(lang, "groupTrayMenu"), pal) {
            groups.push(el);
        }
    }

    if section == SettingsSection::Controls {
        let mut g_hk = FilteredGroup::new();
        let hotkey_specs = [
            (
                "output",
                "cycle_default_output",
                crate::app::HotkeyRecordTarget::CycleDefaultOutput,
                t(lang, "hotkeyCycleOutput"),
                s.hotkeys.cycle_default_output.as_ref(),
                "hotkey shortcut output device 快捷键 热键 输出 切换",
            ),
            (
                "peq",
                "toggle_peq",
                crate::app::HotkeyRecordTarget::TogglePeq,
                t(lang, "hotkeyTogglePeq"),
                s.hotkeys.toggle_peq.as_ref(),
                "hotkey shortcut peq eq 快捷键 热键 均衡器",
            ),
            (
                "gain",
                "cycle_gain_mode",
                crate::app::HotkeyRecordTarget::CycleGainMode,
                t(lang, "hotkeyCycleGain"),
                s.hotkeys.cycle_gain_mode.as_ref(),
                "hotkey shortcut gain 快捷键 热键 增益",
            ),
            (
                "mute",
                "toggle_mute",
                crate::app::HotkeyRecordTarget::ToggleMute,
                t(lang, "hotkeyToggleMute"),
                s.hotkeys.toggle_mute.as_ref(),
                "hotkey shortcut mute 快捷键 热键 静音",
            ),
            (
                "volup",
                "volume_up",
                crate::app::HotkeyRecordTarget::VolumeUp,
                t(lang, "hotkeyVolumeUp"),
                s.hotkeys.volume_up.as_ref(),
                "hotkey shortcut volume up louder 快捷键 热键 音量 增加",
            ),
            (
                "voldown",
                "volume_down",
                crate::app::HotkeyRecordTarget::VolumeDown,
                t(lang, "hotkeyVolumeDown"),
                s.hotkeys.volume_down.as_ref(),
                "hotkey shortcut volume down quieter 快捷键 热键 音量 减小",
            ),
            (
                "togglewin",
                "toggle_window",
                crate::app::HotkeyRecordTarget::ToggleWindow,
                t(lang, "hotkeyToggleWindow"),
                s.hotkeys.toggle_window.as_ref(),
                "hotkey shortcut window show hide boss key 快捷键 热键 窗口 显示 隐藏",
            ),
        ];
        for (id_prefix, slot_key, target, label, binding, kw) in hotkey_specs {
            let recording = app.recording_hotkey == Some(target);
            let conflict = app.hotkey_conflicts.contains_key(slot_key);
            let btn_text: SharedString = if recording {
                t(lang, "hotkeyRecordingHint")
            } else if let Some(b) = binding {
                SharedString::from(b.display.clone())
            } else {
                t(lang, "hotkeyUnbound")
            };
            let mut ctrl = div().flex().flex_wrap().items_center().gap(px(6.0));
            if conflict {
                ctrl = ctrl.child(pill(
                    t(lang, "hotkeyConflictBadge"),
                    pal.danger_soft,
                    pal.danger,
                ));
            }
            ctrl = ctrl.child(
                action_btn(
                    SharedString::from(format!("hk-rec-{id_prefix}")),
                    btn_text,
                    recording,
                    pal,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    let starting = this.recording_hotkey != Some(target);
                    this.recording_hotkey = if starting { Some(target) } else { None };
                    if starting {
                        this.root_focus.focus(window, cx);
                    }
                    cx.notify();
                })),
            );
            if binding.is_some() {
                ctrl = ctrl.child(
                    action_btn(
                        SharedString::from(format!("hk-clr-{id_prefix}")),
                        t(lang, "hotkeyClear"),
                        false,
                        pal,
                    )
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.recording_hotkey = None;
                        this.set_global_hotkey_binding(target, None, w, cx);
                    })),
                );
            }
            g_hk.push_row(query, label, None, kw, ctrl.into_any_element(), pal);
        }
        let vol_step_idx = match s.volume_step_percent {
            1 => 0,
            5 => 2,
            _ => 1,
        };
        let vol_step_ctrl = settings_dropdown(
            "set-dd-vol-step",
            vec![
                ("1", SharedString::from("1%")),
                ("2", SharedString::from("2%")),
                ("5", SharedString::from("5%")),
            ],
            vol_step_idx,
            SETTINGS_DROPDOWN_W,
            app,
            pal,
            |this, idx, w, cx| {
                let val = match idx {
                    0 => 1,
                    2 => 5,
                    _ => 2,
                };
                this.update_settings_with(|c| c.volume_step_percent = val, w, cx);
            },
            cx,
        );
        g_hk.push_row(
            query,
            t(lang, "volumeStepLabel"),
            None,
            "volume step increment hotkey percent 音量 步进 百分比 热键",
            vol_step_ctrl,
            pal,
        );
        if let Some(el) = g_hk.finish(t(lang, "groupGlobalHotkeys"), pal) {
            groups.push(el);
        }

        let pos_label = if s.hud_position == "bottom" {
            t(lang, "hudPosBottom")
        } else {
            t(lang, "hudPosTop")
        };
        let (pos_ctrl, test_btn): (AnyElement, AnyElement) = if s.hud_enabled {
            (
                settings_dropdown(
                    "set-dd-hud-pos",
                    vec![
                        ("top", t(lang, "hudPosTop")),
                        ("bottom", t(lang, "hudPosBottom")),
                    ],
                    if s.hud_position == "bottom" { 1 } else { 0 },
                    SETTINGS_DROPDOWN_W,
                    app,
                    pal,
                    |this, idx, w, cx| {
                        let val = if idx == 1 { "bottom" } else { "top" };
                        this.update_settings_with(|c| c.hud_position = val.into(), w, cx);
                    },
                    cx,
                ),
                action_btn("set-hud-test", t(lang, "hudTestBtn"), false, pal)
                    .on_click(cx.listener(|this, _, _, _| {
                        let lang = this.lang();
                        this.state
                            .events
                            .emit(audioflow_core::events::CoreEvent::HudNotice {
                                title: "AudioFlow HUD".to_string(),
                                subtitle: t(lang, "hudTestSample").to_string(),
                                badge: Some(t(lang, "peqOn").to_string()),
                                kind: audioflow_core::events::HudNoticeKind::PeqOn,
                                is_auto: false,
                            });
                    }))
                    .into_any_element(),
            )
        } else {
            (
                disabled_choice_display(pos_label, SETTINGS_DROPDOWN_W, pal),
                action_btn_opts("set-hud-test", t(lang, "hudTestBtn"), false, true, pal)
                    .into_any_element(),
            )
        };

        let mut g_hud = FilteredGroup::new();
        g_hud.push_row(
            query,
            t(lang, "hudEnabledLabel"),
            Some(t(lang, "hudEnabledDesc")),
            "hud overlay toast floating 悬浮 提示",
            switch_ctrl(
                "set-hud-en",
                s.hud_enabled,
                &app.anim,
                pal,
                |this, v, w, cx| {
                    this.update_settings_with(|c| c.hud_enabled = v, w, cx);
                },
                cx,
            ),
            pal,
        );
        g_hud.push_row(
            query,
            t(lang, "hudAutoSwitchLabel"),
            None,
            "hud auto switch process plug 悬浮 自动切换 预设 设备",
            if s.hud_enabled {
                switch_ctrl(
                    "set-hud-auto",
                    s.hud_on_auto_switch,
                    &app.anim,
                    pal,
                    |this, v, w, cx| {
                        this.update_settings_with(|c| c.hud_on_auto_switch = v, w, cx);
                    },
                    cx,
                )
            } else {
                switch_ctrl_disabled("set-hud-auto", s.hud_on_auto_switch, &app.anim, pal)
            },
            pal,
        );
        g_hud.push_row(
            query,
            t(lang, "hudPositionLabel"),
            None,
            "hud position top bottom 悬浮 位置",
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(pos_ctrl)
                .child(test_btn)
                .into_any_element(),
            pal,
        );
        let hud_dur_idx = match s.hud_duration_ms {
            ..=1350 => 0,
            1351..=1800 => 1,
            1801..=2500 => 2,
            _ => 3,
        };
        let hud_durations = ["1.2s", "1.6s", "2.0s", "3.0s"];
        let hud_dur_ctrl = if s.hud_enabled {
            settings_dropdown(
                "set-dd-hud-dur",
                vec![
                    ("1200", SharedString::from("1.2s")),
                    ("1600", SharedString::from("1.6s")),
                    ("2000", SharedString::from("2.0s")),
                    ("3000", SharedString::from("3.0s")),
                ],
                hud_dur_idx,
                SETTINGS_DROPDOWN_W,
                app,
                pal,
                |this, idx, w, cx| {
                    let val = match idx {
                        0 => 1200,
                        1 => 1600,
                        2 => 2000,
                        _ => 3000,
                    };
                    this.update_settings_with(|c| c.hud_duration_ms = val, w, cx);
                },
                cx,
            )
        } else {
            disabled_choice_display(
                hud_durations[hud_dur_idx.min(hud_durations.len() - 1)],
                SETTINGS_DROPDOWN_W,
                pal,
            )
        };
        g_hud.push_row(
            query,
            t(lang, "hudDurationLabel"),
            None,
            "hud duration timeout stay seconds 悬浮 时长 停留 时间",
            hud_dur_ctrl,
            pal,
        );
        if let Some(el) = g_hud.finish(t(lang, "groupFloatingHud"), pal) {
            groups.push(el);
        }
    }

    groups
}

pub(super) fn render_general(
    app: &AudioFlowApp,
    s: &audioflow_core::model::AppSettings,
    lang: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let mut col = div().flex().flex_col().gap(px(18.0));
    for g in collect_tray_groups(app, s, lang, "", pal, SettingsSection::General, cx) {
        col = col.child(g);
    }
    col.into_any_element()
}

pub(super) fn render_controls(
    app: &AudioFlowApp,
    s: &audioflow_core::model::AppSettings,
    lang: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let mut col = div().flex().flex_col().gap(px(18.0));
    for g in collect_tray_groups(app, s, lang, "", pal, SettingsSection::Controls, cx) {
        col = col.child(g);
    }
    col.into_any_element()
}
