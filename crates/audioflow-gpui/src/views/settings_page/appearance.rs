use super::helpers::*;
use super::*;
use crate::theme::{RADIUS_CONTROL, RADIUS_INNER, RADIUS_PILL};

pub(super) fn collect_appearance_groups(
    app: &AudioFlowApp,
    s: &audioflow_core::model::AppSettings,
    lang: &str,
    query: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> Vec<AnyElement> {
    let mut groups = Vec::new();

    let theme_idx = match app.effective_theme() {
        "light" => 1,
        "dark" => 2,
        _ => 0,
    };
    let theme_ctrl = settings_dropdown(
        "set-dd-theme",
        vec![
            ("sys", t(lang, "themeSystem")),
            ("light", t(lang, "themeLight")),
            ("dark", t(lang, "themeDark")),
        ],
        theme_idx,
        200.0,
        app,
        pal,
        |this, idx, window, cx| {
            let val = match idx {
                1 => "light",
                2 => "dark",
                _ => "system",
            };
            this.switch_theme_with_ripple(
                val.into(),
                Some(window.mouse_position()),
                window,
                cx,
            );
        },
        cx,
    );

    let layout_ctrl = settings_dropdown(
        "set-dd-layout",
        vec![
            (
                "imm",
                t(lang, "dashboardLayoutImmersive"),
            ),
            ("bento", t(lang, "dashboardLayoutBento")),
        ],
        if s.dashboard_layout == "bento" { 1 } else { 0 },
        200.0,
        app,
        pal,
        |this, idx, window, cx| {
            let val = if idx == 1 { "bento" } else { "immersive" };
            this.update_settings_with(|c| c.dashboard_layout = val.into(), window, cx);
        },
        cx,
    );

    let mat_idx = match s.chrome_material.as_str() {
        "mica" => 1,
        "tabbed" => 2,
        "acrylic" => 3,
        _ => 0,
    };
    let mat_ctrl = settings_dropdown(
        "set-dd-material",
        vec![
            ("none", t(lang, "chromeMaterialNone")),
            ("mica", t(lang, "chromeMaterialMica")),
            (
                "tabbed",
                t(lang, "chromeMaterialTabbed"),
            ),
            (
                "acrylic",
                t(lang, "chromeMaterialAcrylic"),
            ),
        ],
        mat_idx,
        200.0,
        app,
        pal,
        |this, idx, window, cx| {
            let val = match idx {
                1 => "mica",
                2 => "tabbed",
                3 => "acrylic",
                _ => "none",
            };
            this.update_settings_with(|c| c.chrome_material = val.into(), window, cx);
        },
        cx,
    );

    let lang_idx = LANGUAGE_OPTIONS
        .iter()
        .position(|&(code, _)| code == s.language)
        .unwrap_or(0);
    let lang_options: Vec<(&'static str, SharedString)> = LANGUAGE_OPTIONS
        .iter()
        .map(|&(code, name)| (code, SharedString::from(name)))
        .collect();
    let lang_ctrl = settings_dropdown(
        "set-dd-lang",
        lang_options,
        lang_idx,
        200.0,
        app,
        pal,
        |this, idx, window, cx| {
            if let Some(&(code, _)) = LANGUAGE_OPTIONS.get(idx) {
                this.update_settings_with(|c| c.language = code.to_string(), window, cx);
            }
        },
        cx,
    );

    let mut accent_row = div().flex().items_center().gap(px(8.0));
    for &(key, hex) in crate::theme::ACCENT_PRESETS {
        let active = s.accent_color == key;
        let tip_key = match key {
            "emerald" => "accentEmerald",
            "amber" => "accentAmber",
            "rose" => "accentRose",
            "violet" => "accentViolet",
            "slate" => "accentSlate",
            _ => "accentBlue",
        };
        let tip = t(lang, tip_key);
        let swatch_color: Hsla = rgb(hex).into();
        let ring_color = if active {
            pal.text_primary
        } else {
            pal.border_subtle
        };
        let accent_key = key.to_string();
        accent_row = accent_row.child(
            div()
                .id(SharedString::from(format!("set-accent-{key}")))
                .cursor_pointer()
                .w(px(28.0))
                .h(px(28.0))
                .rounded(px(RADIUS_PILL))
                .border_2()
                .border_color(ring_color)
                .p(px(2.0))
                .flex()
                .items_center()
                .justify_center()
                .tooltip(crate::views::widgets::text_tooltip(tip))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let k = accent_key.clone();
                    this.update_settings_with(|c| c.accent_color = k, window, cx);
                }))
                .child(
                    div()
                        .size_full()
                        .rounded(px(RADIUS_PILL))
                        .bg(swatch_color)
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(active, |el| {
                            el.child(lucide_icon(IconName::Check, 12.0, pal.accent_contrast))
                        }),
                ),
        );
    }

    let mut g_visual = FilteredGroup::new();
    g_visual.push_row(
        query,
        t(lang, "themeLabel"),
        Some(t(lang, "themeDesc")),
        "theme dark light system appearance 主题 深色 浅色 外观",
        theme_ctrl,
        pal,
    );
    g_visual.push_row(
        query,
        t(lang, "accentColorLabel"),
        Some(t(lang, "accentColorDesc")),
        "accent color palette blue emerald amber rose violet slate 强调色 主题色 配色 颜色",
        accent_row.into_any_element(),
        pal,
    );
    g_visual.push_row(
        query,
        t(lang, "dashboardLayoutLabel"),
        Some(t(lang, "dashboardLayoutDesc")),
        "layout bento immersive dashboard 布局 沉浸 卡片",
        layout_ctrl,
        pal,
    );
    g_visual.push_row(
        query,
        t(lang, "chromeMaterialLabel"),
        Some(t(lang, "chromeMaterialDesc")),
        "mica acrylic tabbed translucent glass dwm 材质 云母 亚克力 毛玻璃",
        mat_ctrl,
        pal,
    );
    g_visual.push_row(
        query,
        t(lang, "langLabel"),
        Some(t(lang, "langDesc")),
        "language locale english chinese japanese korean 语言 中文 英文",
        lang_ctrl,
        pal,
    );
    if let Some(el) = g_visual.finish(t(lang, "groupVisual"), pal) {
        groups.push(el);
    }

    let theme_img_title = t(lang, "groupThemeImages");
    let theme_img_desc = t(lang, "themeImagesDesc");
    if setting_matches(
        query,
        &theme_img_title,
        Some(&theme_img_desc),
        "theme image wallpaper background photo gallery custom switch 主题图片 自定义 壁纸 背景 照片 快捷切换",
    ) {
        let target_pairs = app
            .visible_devices()
            .into_iter()
            .map(|dev| {
                (
                    audioflow_core::device_images::stable_device_image_key(dev),
                    app.device_display_name(dev),
                )
            })
            .collect::<Vec<_>>();
        let target_keys = target_pairs
            .iter()
            .map(|(key, _)| key.clone())
            .collect::<Vec<_>>();
        let target_options = target_pairs
            .iter()
            .map(|(key, label)| {
                (
                    key.clone(),
                    SharedString::from(label.clone()),
                )
            })
            .collect::<Vec<_>>();
        let target_key = app.image_library_target_key();
        let target_idx = target_key
            .as_ref()
            .and_then(|key| target_keys.iter().position(|candidate| candidate == key))
            .unwrap_or(0);
        let target_ctrl = if target_options.is_empty() {
            div()
                .text_size(px(FONT_CAPTION))
                .text_color(pal.text_muted)
                .child(t(lang, "noDevices"))
                .into_any_element()
        } else {
            settings_dropdown(
                "set-image-assign-target",
                target_options,
                target_idx,
                200.0,
                app,
                pal,
                move |this, idx, _, cx| {
                    if let Some(key) = target_keys.get(idx) {
                        this.set_image_manager_target(key.clone(), cx);
                    }
                },
                cx,
            )
        };
        let active_image_id = target_key
            .as_ref()
            .and_then(|key| app.effective_image_id_for_device_key(key))
            .map(str::to_string);
        let is_default_active = active_image_id.is_none();
        let active_ring = pal.accent;
        let idle_border = pal.border_subtle;
        let hover_border = pal.border_strong;

        let mut gallery = div()
            .pb(px(16.0))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.0));

        // Tile 0: Default theme background
        gallery = gallery.child(
            div()
                .id("set-theme-img-default")
                .cursor_pointer()
                .relative()
                .w(px(136.0))
                .h(px(82.0))
                .rounded(px(RADIUS_INNER))
                .overflow_hidden()
                .bg(pal.bg_elevated)
                .border_2()
                .border_color(if is_default_active {
                    active_ring
                } else {
                    idle_border
                })
                .hover(move |st| {
                    if is_default_active {
                        st
                    } else {
                        st.border_color(hover_border)
                    }
                })
                .on_click({
                    let target_key = target_key.clone();
                    cx.listener(move |this, _, _, cx| {
                        if let Some(key) = target_key.clone() {
                            this.set_device_library_image(key, None, cx);
                        }
                    })
                })
                .child(
                    div()
                        .size_full()
                        .pb(px(18.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(lucide_icon(
                            IconName::Sparkles,
                            20.0,
                            if is_default_active {
                                pal.accent
                            } else {
                                pal.text_muted
                            },
                        )),
                )
                .when(is_default_active, |el| {
                    el.child(
                        div()
                            .absolute()
                            .top(px(6.0))
                            .left(px(6.0))
                            .w(px(20.0))
                            .h(px(20.0))
                            .rounded(px(RADIUS_PILL))
                            .bg(pal.accent)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(lucide_icon(IconName::Check, 11.5, pal.accent_contrast)),
                    )
                })
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded_b(px(RADIUS_CONTROL))
                        .bg(if pal.dark {
                            Hsla::from(rgba(0x0b0e14a6))
                        } else {
                            Hsla::from(rgba(0x0f172a12))
                        })
                        .text_size(px(FONT_MICRO))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if pal.dark {
                            rgb(0xf2f4f8).into()
                        } else {
                            pal.text_primary
                        })
                        .truncate()
                        .child(t(lang, "themeImageDefault")),
                ),
        );

        // Saved custom theme image tiles (read pre-resolved path cache — zero disk I/O in render)
        for (idx, item) in app.theme_images.iter().enumerate() {
            let Some(img_path) = app.theme_image_paths.get(&item.id).cloned() else {
                continue;
            };
            let is_active = active_image_id.as_deref() == Some(item.id.as_str());
            let sel_id = item.id.clone();
            let del_id = item.id.clone();
            let del_name = item.name.clone();
            let del_hover_bg = pal.danger;

            gallery = gallery.child(
                div()
                    .id(SharedString::from(format!("set-theme-img-{idx}")))
                    .cursor_pointer()
                    .relative()
                    .w(px(136.0))
                    .h(px(82.0))
                    .rounded(px(RADIUS_INNER))
                    .overflow_hidden()
                    .bg(pal.bg_elevated)
                    .border_2()
                    .border_color(if is_active { active_ring } else { idle_border })
                    .hover(move |st| {
                        if is_active {
                            st
                        } else {
                            st.border_color(hover_border)
                        }
                    })
                    .on_click({
                        let target_key = target_key.clone();
                        cx.listener(move |this, _, _, cx| {
                            if let Some(key) = target_key.clone() {
                                this.set_device_library_image(
                                    key,
                                    Some(sel_id.clone()),
                                    cx,
                                );
                            }
                        })
                    })
                    .child(
                        img(img_path)
                            .w_full()
                            .h_full()
                            .rounded(px(RADIUS_CONTROL))
                            .overflow_hidden()
                            .object_fit(ObjectFit::Cover),
                    )
                    .when(is_active, |el| {
                        el.child(
                            div()
                                .absolute()
                                .top(px(6.0))
                                .left(px(6.0))
                                .w(px(20.0))
                                .h(px(20.0))
                                .rounded(px(RADIUS_PILL))
                                .bg(pal.accent)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(lucide_icon(IconName::Check, 11.5, pal.accent_contrast)),
                        )
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("set-theme-img-del-{idx}")))
                            .cursor_pointer()
                            .absolute()
                            .top(px(5.0))
                            .right(px(5.0))
                            .w(px(22.0))
                            .h(px(22.0))
                            .rounded(px(RADIUS_PILL))
                            .bg(rgba(0x0b0e14a8))
                            .hover(move |st| st.bg(del_hover_bg))
                            .flex()
                            .items_center()
                            .justify_center()
                            .tooltip(crate::views::widgets::text_tooltip(t(lang, "delete")))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.open_modal(
                                    ActiveModal::ConfirmDeleteThemeImage {
                                        id: del_id.clone(),
                                        name: del_name.clone(),
                                    },
                                    cx,
                                );
                            }))
                            .child(lucide_icon(IconName::X, 11.5, rgb(0xffffff).into())),
                    )
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded_b(px(RADIUS_CONTROL))
                            .bg(rgba(0x0b0e14b0))
                            .text_size(px(FONT_MICRO))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(0xffffff))
                            .truncate()
                            .child(item.name.clone()),
                    ),
            );
        }

        let theme_img_rows = div()
            .flex()
            .flex_col()
            .child(
                div()
                    .py(px(14.0))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(200.0))
                            .text_size(px(FONT_CAPTION))
                            .line_height(px(18.0))
                            .text_color(pal.text_secondary)
                            .child(theme_img_desc),
                    )
                    .child(
                        action_btn(
                            "set-add-theme-img",
                            t(lang, "themeImageAddBtn"),
                            true,
                            pal,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.add_custom_theme_image(cx);
                        })),
                    ),
            )
            .child(
                div()
                    .py(px(12.0))
                    .border_t_1()
                    .border_color(pal.border_subtle)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .text_size(px(FONT_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_primary)
                            .child(t(lang, "imageTargetLabel")),
                    )
                    .child(target_ctrl),
            )
            .child(gallery);

        groups.push(
            setting_group_box(theme_img_title, theme_img_rows, pal).into_any_element(),
        );
    }

    let mut g_win = FilteredGroup::new();
    let system_badge_desc: SharedString = if s.hide_non_hardware_devices {
        format!(
            "{} {}",
            t(lang, "showSysBadgeDesc"),
            t(lang, "showSysBadgeHiddenHint")
        )
        .into()
    } else {
        t(lang, "showSysBadgeDesc")
    };
    g_win.push_row(
        query,
        t(lang, "showSysBadgeLabel"),
        Some(system_badge_desc),
        "sidebar system audio badge 标签 侧边栏",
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
        t(lang, "rememberBoundsLabel"),
        Some(t(lang, "rememberBoundsDesc")),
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
        Some(t(lang, "startPinDesc")),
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
        Some(
            format!(
                "{} {}",
                t(lang, "sidebarCollapsedDefDesc"),
                t(lang, "appliesNowAndStartupDefault")
            )
            .into(),
        ),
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
        t(lang, "skipSplashLabel"),
        Some(t(lang, "skipSplashDesc")),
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
    if let Some(el) = g_win.finish(t(lang, "groupSidebarWindow"), pal) {
        groups.push(el);
    }

    let mut g_dash = FilteredGroup::new();
    g_dash.push_row(
        query,
        t(lang, "dashShowFormatLabel"),
        None,
        "dashboard format sample rate bit depth 仪表盘 采样率 格式",
        switch_ctrl(
            "set-dash-fmt",
            s.dashboard_show_format,
            &app.anim,
            pal,
            |this, v, w, cx| {
                this.update_settings_with(|c| c.dashboard_show_format = v, w, cx);
            },
            cx,
        ),
        pal,
    );
    g_dash.push_row(
        query,
        t(lang, "dashShowAmpLabel"),
        None,
        "dashboard amp gain class ab h 仪表盘 增益 耳放",
        switch_ctrl(
            "set-dash-amp",
            s.dashboard_show_amp,
            &app.anim,
            pal,
            |this, v, w, cx| {
                this.update_settings_with(|c| c.dashboard_show_amp = v, w, cx);
            },
            cx,
        ),
        pal,
    );
    g_dash.push_row(
        query,
        t(lang, "dashShowFilterLabel"),
        None,
        "dashboard dac filter 仪表盘 滤波",
        switch_ctrl(
            "set-dash-flt",
            s.dashboard_show_dac_filter,
            &app.anim,
            pal,
            |this, v, w, cx| {
                this.update_settings_with(|c| c.dashboard_show_dac_filter = v, w, cx);
            },
            cx,
        ),
        pal,
    );
    g_dash.push_row(
        query,
        t(lang, "dashShowBalanceLabel"),
        None,
        "dashboard balance channel 仪表盘 声道 平衡",
        switch_ctrl(
            "set-dash-bal",
            s.dashboard_show_balance,
            &app.anim,
            pal,
            |this, v, w, cx| {
                this.update_settings_with(|c| c.dashboard_show_balance = v, w, cx);
            },
            cx,
        ),
        pal,
    );
    g_dash.push_row(
        query,
        t(lang, "dashShowMicLabel"),
        None,
        "dashboard mic gain 仪表盘 麦克风",
        switch_ctrl(
            "set-dash-mic",
            s.dashboard_show_mic_gain,
            &app.anim,
            pal,
            |this, v, w, cx| {
                this.update_settings_with(|c| c.dashboard_show_mic_gain = v, w, cx);
            },
            cx,
        ),
        pal,
    );
    g_dash.push_row(
        query,
        t(lang, "dashShowPeqLabel"),
        None,
        "dashboard peq eq curve 仪表盘 均衡器",
        switch_ctrl(
            "set-dash-peq",
            s.dashboard_show_peq,
            &app.anim,
            pal,
            |this, v, w, cx| {
                this.update_settings_with(|c| c.dashboard_show_peq = v, w, cx);
            },
            cx,
        ),
        pal,
    );
    if let Some(el) = g_dash.finish(t(lang, "groupDashboardDisplay"), pal) {
        groups.push(el);
    }

    groups
}

pub(super) fn render_appearance(
    app: &AudioFlowApp,
    s: &audioflow_core::model::AppSettings,
    lang: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let mut col = div().flex().flex_col().gap(px(18.0));
    for g in collect_appearance_groups(app, s, lang, "", pal, cx) {
        col = col.child(g);
    }
    col.into_any_element()
}
