use audioflow_core::updater;
use audioflow_core::{lock_unpoison, storage};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::anim::{AnimState, Easing};
use crate::app::{ActiveModal, ActivePage, AudioFlowApp, SettingsSection};
use crate::backdrop_blur;
use crate::i18n::{is_chinese_lang, t, LANGUAGE_OPTIONS};
use crate::platform::file_dialog;
use crate::theme::{AppPalette, FONT_BODY, FONT_CAPTION, FONT_MONO, FONT_PAGE};
use crate::views::widgets::{
    action_btn, animated_toggle_switch, card_box, danger_btn, format_audio_format,
    format_profile_summary, frosted_popover_box, interactive_slider, lucide_icon, pill,
    refresh_icon_canvas,
};

#[allow(clippy::too_many_arguments)]
fn settings_dropdown(
    menu_id: &'static str,
    options: Vec<(&'static str, SharedString)>,
    active_idx: usize,
    width: f32,
    app: &AudioFlowApp,
    pal: &AppPalette,
    on_select: impl Fn(&mut AudioFlowApp, usize, &mut Window, &mut Context<AudioFlowApp>) + 'static,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let is_open = app.settings_menu_open == Some(menu_id);
    let active_label = options
        .get(active_idx)
        .map(|(_, l)| l.clone())
        .unwrap_or_default();
    let on_select = std::rc::Rc::new(on_select);

    let popover = if is_open {
        let p_anim = app.anim.enter_progress("popover-enter");
        let slide_y = (1.0 - p_anim) * -6.0;
        let mut list = div()
            .id(SharedString::from(format!("{menu_id}-scroll")))
            .max_h(px(268.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(4.0));

        for (idx, (opt_id, label)) in options.into_iter().enumerate() {
            let active = idx == active_idx;
            let cb = std::rc::Rc::clone(&on_select);
            list = list.child(
                div()
                    .id(SharedString::from(format!("{menu_id}-{opt_id}")))
                    .cursor_pointer()
                    .flex_shrink_0()
                    .h(px(36.0))
                    .min_h(px(36.0))
                    .px(px(11.0))
                    .rounded(px(8.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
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
                        move |s| s.bg(h)
                    })
                    .text_size(px(15.0))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if active {
                        pal.accent
                    } else {
                        pal.text_primary
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.settings_menu_open = None;
                        cb(this, idx, window, cx);
                    }))
                    .child(label)
                    .when(active, |el| {
                        el.child(lucide_icon(IconName::Check, 13.5, pal.accent))
                    }),
            );
        }

        Some(
            deferred(
                frosted_popover_box(pal, app.overlay_blur_snapshot.clone())
                    .absolute()
                    .top(px(40.0 + slide_y))
                    .right(px(0.0))
                    .w(px(width.max(200.0)))
                    .occlude()
                    .p(px(5.0))
                    .when(p_anim < 0.999, |el| el.opacity(p_anim))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_scroll(|_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(list),
            )
            .with_priority(2),
        )
    } else {
        None
    };

    let trigger_w = (width - 32.0).max(168.0);

    div()
        .relative()
        .flex_shrink_0()
        .child(
            div()
                .id(SharedString::from(menu_id))
                .cursor_pointer()
                .w(px(trigger_w))
                .max_w_full()
                .h(px(34.0))
                .px(px(12.0))
                .rounded(px(9.0))
                .bg(pal.bg_elevated)
                .hover({
                    let h = pal.bg_elevated_hover;
                    let b = pal.border_strong;
                    move |s| s.bg(h).border_color(b)
                })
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
                .text_size(px(14.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_primary)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let opening = this.settings_menu_open != Some(menu_id);
                    this.close_all_popovers(cx);
                    if opening {
                        this.settings_menu_open = Some(menu_id);
                        this.anim.trigger_enter("popover-enter", 180);
                    }
                    cx.notify();
                }))
                .child(div().truncate().child(active_label))
                .child(lucide_icon(IconName::ChevronDown, 13.0, pal.text_secondary)),
        )
        .when_some(popover, |el, p| el.child(p))
        .into_any_element()
}

fn setting_group_box(
    title: impl Into<SharedString>,
    rows: Div,
    pal: &AppPalette,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .pl(px(4.0))
                .text_size(px(13.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_muted)
                .child(title.into()),
        )
        .child(card_box(pal).py(px(0.0)).px(px(20.0)).child(rows))
}

fn setting_row(
    title: impl Into<SharedString>,
    desc: Option<SharedString>,
    control: AnyElement,
    first: bool,
    pal: &AppPalette,
) -> Div {
    let mut row = div()
        .py(px(14.0))
        .when(!first, |el| el.border_t_1().border_color(pal.border_subtle))
        .min_h(px(40.0))
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_x(px(20.0))
        .gap_y(px(10.0));

    let mut text_col = div()
        .flex_1()
        .min_w(px(200.0))
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(
            div()
                .text_size(px(FONT_BODY))
                .line_height(px(20.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_primary)
                .child(title.into()),
        );
    if let Some(d) = desc {
        text_col = text_col.child(
            div()
                .text_size(px(FONT_CAPTION))
                .line_height(px(17.5))
                .text_color(pal.text_secondary)
                .child(d),
        );
    }

    row = row
        .child(text_col)
        .child(div().max_w_full().flex_shrink_0().child(control));
    row
}

fn switch_ctrl(
    id: &'static str,
    checked: bool,
    anim: &AnimState,
    pal: &AppPalette,
    on_toggle: impl Fn(&mut AudioFlowApp, bool, &mut Window, &mut Context<AudioFlowApp>) + 'static,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    animated_toggle_switch(id, checked, anim, pal)
        .on_click(cx.listener(move |this, _, window, cx| {
            on_toggle(this, !checked, window, cx);
        }))
        .into_any_element()
}

pub fn render(
    app: &AudioFlowApp,
    pal: &AppPalette,
    _window: &mut Window,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let lang = app.lang();
    let s = &app.settings;
    let has_update = app.latest_update.as_ref().is_some_and(|u| u.has_update);

    let nav_items = [
        (
            SettingsSection::Appearance,
            IconName::Palette,
            t(lang, "secAppearance"),
        ),
        (
            SettingsSection::Tray,
            IconName::SlidersHorizontal,
            t(lang, "secGeneral"),
        ),
        (
            SettingsSection::Audio,
            IconName::Headphones,
            t(lang, "secAudio"),
        ),
        (
            SettingsSection::Backup,
            IconName::Database,
            t(lang, "secData"),
        ),
        (
            SettingsSection::Diagnostics,
            IconName::Activity,
            t(lang, "secDiagnostics"),
        ),
        (
            SettingsSection::Updates,
            IconName::Info,
            t(lang, "secAbout"),
        ),
    ];

    let query = app.settings_query.trim().to_lowercase();
    let visible_nav: Vec<_> = nav_items
        .iter()
        .filter(|(section, _, _)| section.matches_query(&query, lang))
        .cloned()
        .collect();
    let has_visible_section = !visible_nav.is_empty();

    let active_title = nav_items
        .iter()
        .find(|(sec, _, _)| *sec == app.settings_section)
        .map(|(_, _, lbl)| lbl.clone())
        .unwrap_or_else(|| t(lang, "settings"));

    // Left 264px `.settings-sidebar` matching original SettingsPage.tsx
    let active_nav_idx = visible_nav
        .iter()
        .position(|(sec, _, _)| *sec == app.settings_section);
    let mut nav_col = div().flex().flex_col().gap(px(3.0));
    for (sec, icon, label) in visible_nav {
        let is_cur = app.settings_section == sec;
        let show_dot = sec == SettingsSection::Updates && has_update;
        let hover_bg = if is_cur {
            transparent_black()
        } else if pal.translucent {
            pal.bg_active_rail
        } else {
            pal.bg_elevated
        };
        nav_col = nav_col.child(
            div()
                .id(SharedString::from(format!("set-nav-{sec:?}")))
                .cursor_pointer()
                .h(px(42.0))
                .px(px(13.0))
                .rounded(px(10.0))
                .hover(move |st| st.bg(hover_bg))
                .flex()
                .items_center()
                .gap(px(10.0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.settings_section != sec {
                        this.close_all_popovers(cx);
                        this.settings_section = sec;
                        if sec == SettingsSection::Diagnostics {
                            this.refresh_diagnostics();
                        }
                        cx.notify();
                    }
                }))
                .child(lucide_icon(
                    icon,
                    16.0,
                    if is_cur {
                        pal.accent
                    } else {
                        pal.text_secondary
                    },
                ))
                .child(
                    div()
                        .text_size(px(FONT_BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if is_cur {
                            pal.accent
                        } else {
                            pal.text_secondary
                        })
                        .child(label),
                )
                .when(show_dot, |el| {
                    el.child(
                        div()
                            .ml_auto()
                            .w(px(7.0))
                            .h(px(7.0))
                            .rounded(px(999.0))
                            .bg(pal.accent),
                    )
                }),
        );
    }

    let settings_sidebar = div()
        .w(px(264.0))
        .h_full()
        .flex_shrink_0()
        .bg(pal.bg_chrome)
        .border_r_1()
        .border_color(pal.border_subtle)
        .pt(px(14.0))
        .pb(px(16.0))
        .px(px(12.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .id("set-back")
                .cursor_pointer()
                .h(px(42.0))
                .px(px(13.0))
                .rounded(px(10.0))
                .bg(pal.bg_elevated)
                .hover({
                    let h = pal.bg_elevated_hover;
                    let b = pal.border_strong;
                    move |st| st.bg(h).border_color(b)
                })
                .border_1()
                .border_color(pal.border_subtle)
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(15.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_primary)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.navigate_to(ActivePage::Device, cx);
                }))
                .child(lucide_icon(IconName::ArrowLeft, 16.0, pal.text_secondary))
                .child(t(lang, "settingsBack")),
        )
        .child(
            div()
                .w_full()
                .flex_shrink_0()
                .child(
                    Input::new(&app.settings_search_input)
                        .prefix(lucide_icon(IconName::Search, 14.0, pal.text_muted))
                        .cleanable(true)
                        .bg(if pal.dark {
                            Hsla::from(rgba(0x0d101678))
                        } else {
                            pal.bg_surface
                        })
                        .rounded(px(crate::theme::RADIUS_CONTROL)),
                ),
        )
        .child(
            div()
                .relative()
                .w_full()
                .mt(px(2.0))
                .when_some(active_nav_idx, |el, idx| {
                    // Each nav item is 42px tall + 3px gap = 45px vertical stride
                    let slide_y = app.anim.sample(
                        "settings-nav-active-y",
                        idx as f32 * 45.0,
                        240,
                        Easing::EaseOut,
                    );
                    el.child(
                        div()
                            .absolute()
                            .top(px(slide_y))
                            .left(px(0.0))
                            .right(px(0.0))
                            .h(px(42.0))
                            .rounded(px(10.0))
                            .bg(pal.accent_soft),
                    )
                })
                .child(nav_col),
        );

    // Right section content cards
    let section_body: AnyElement = match app.settings_section {
        SettingsSection::Appearance => {
            let theme_idx = match s.theme.as_str() {
                "light" => 1,
                "dark" => 2,
                _ => 0,
            };
            let theme_ctrl = settings_dropdown(
                "set-dd-theme",
                vec![
                    ("sys", SharedString::from(t(lang, "themeSystem"))),
                    ("light", SharedString::from(t(lang, "themeLight"))),
                    ("dark", SharedString::from(t(lang, "themeDark"))),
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
                    this.update_settings_with(|c| c.theme = val.into(), window, cx);
                },
                cx,
            );

            let layout_ctrl = settings_dropdown(
                "set-dd-layout",
                vec![
                    ("imm", SharedString::from(t(lang, "dashboardLayoutImmersive"))),
                    ("bento", SharedString::from(t(lang, "dashboardLayoutBento"))),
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
                    ("none", SharedString::from(t(lang, "chromeMaterialNone"))),
                    ("mica", SharedString::from(t(lang, "chromeMaterialMica"))),
                    ("tabbed", SharedString::from(t(lang, "chromeMaterialTabbed"))),
                    ("acrylic", SharedString::from(t(lang, "chromeMaterialAcrylic"))),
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

            div()
                .flex()
                .flex_col()
                .gap(px(18.0))
                .child(setting_group_box(
                    t(lang, "groupVisual"),
                    div()
                        .flex()
                        .flex_col()
                        .child(setting_row(t(lang, "themeLabel"), None, theme_ctrl, true, pal))
                        .child(setting_row(
                            t(lang, "dashboardLayoutLabel"),
                            None,
                            layout_ctrl,
                            false,
                            pal,
                        ))
                        .child(setting_row(
                            t(lang, "chromeMaterialLabel"),
                            Some(t(lang, "chromeMaterialDesc").into()),
                            mat_ctrl,
                            false,
                            pal,
                        ))
                        .child(setting_row(t(lang, "langLabel"), None, lang_ctrl, false, pal)),
                    pal,
                ))
                .child(setting_group_box(
                    t(lang, "groupSidebarWindow"),
                    div()
                        .flex()
                        .flex_col()
                        .child(setting_row(
                            t(lang, "showSysBadgeLabel"),
                            None,
                            switch_ctrl(
                                "set-sys-badge",
                                s.show_system_audio_badge,
                                &app.anim,
                                pal,
                                |this, v, w, cx| {
                                    this.update_settings_with(
                                        |c| c.show_system_audio_badge = v,
                                        w,
                                        cx,
                                    );
                                },
                                cx,
                            ),
                            true,
                            pal,
                        ))
                        .child(setting_row(
                            t(lang, "hideNonHwLabel"),
                            None,
                            switch_ctrl(
                                "set-hide-non-hw",
                                s.hide_non_hardware_devices,
                                &app.anim,
                                pal,
                                |this, v, w, cx| {
                                    this.update_settings_with(
                                        |c| c.hide_non_hardware_devices = v,
                                        w,
                                        cx,
                                    );
                                },
                                cx,
                            ),
                            false,
                            pal,
                        ))
                        .child(setting_row(
                            t(lang, "rememberBoundsLabel"),
                            None,
                            switch_ctrl(
                                "set-rem-bounds",
                                s.remember_window_bounds,
                                &app.anim,
                                pal,
                                |this, v, w, cx| {
                                    this.update_settings_with(
                                        |c| c.remember_window_bounds = v,
                                        w,
                                        cx,
                                    );
                                },
                                cx,
                            ),
                            false,
                            pal,
                        ))
                        .child(setting_row(
                            t(lang, "startPinLabel"),
                            None,
                            switch_ctrl(
                                "set-aot",
                                s.start_always_on_top,
                                &app.anim,
                                pal,
                                |this, v, w, cx| {
                                    this.update_settings_with(
                                        |c| c.start_always_on_top = v,
                                        w,
                                        cx,
                                    );
                                },
                                cx,
                            ),
                            false,
                            pal,
                        )),
                    pal,
                ))
                .child(setting_group_box(
                    t(lang, "groupDashboardDisplay"),
                    div()
                        .flex()
                        .flex_col()
                        .child(setting_row(
                            t(lang, "dashShowFormatLabel"),
                            None,
                            switch_ctrl(
                                "set-dash-fmt",
                                s.dashboard_show_format,
                                &app.anim,
                                pal,
                                |this, v, w, cx| {
                                    this.update_settings_with(
                                        |c| c.dashboard_show_format = v,
                                        w,
                                        cx,
                                    );
                                },
                                cx,
                            ),
                            true,
                            pal,
                        ))
                        .child(setting_row(
                            t(lang, "dashShowAmpLabel"),
                            None,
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
                            false,
                            pal,
                        ))
                        .child(setting_row(
                            t(lang, "dashShowFilterLabel"),
                            None,
                            switch_ctrl(
                                "set-dash-flt",
                                s.dashboard_show_dac_filter,
                                &app.anim,
                                pal,
                                |this, v, w, cx| {
                                    this.update_settings_with(
                                        |c| c.dashboard_show_dac_filter = v,
                                        w,
                                        cx,
                                    );
                                },
                                cx,
                            ),
                            false,
                            pal,
                        ))
                        .child(setting_row(
                            t(lang, "dashShowBalanceLabel"),
                            None,
                            switch_ctrl(
                                "set-dash-bal",
                                s.dashboard_show_balance,
                                &app.anim,
                                pal,
                                |this, v, w, cx| {
                                    this.update_settings_with(
                                        |c| c.dashboard_show_balance = v,
                                        w,
                                        cx,
                                    );
                                },
                                cx,
                            ),
                            false,
                            pal,
                        ))
                        .child(setting_row(
                            t(lang, "dashShowMicLabel"),
                            None,
                            switch_ctrl(
                                "set-dash-mic",
                                s.dashboard_show_mic_gain,
                                &app.anim,
                                pal,
                                |this, v, w, cx| {
                                    this.update_settings_with(
                                        |c| c.dashboard_show_mic_gain = v,
                                        w,
                                        cx,
                                    );
                                },
                                cx,
                            ),
                            false,
                            pal,
                        ))
                        .child(setting_row(
                            t(lang, "dashShowPeqLabel"),
                            None,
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
                            false,
                            pal,
                        )),
                    pal,
                ))
                .into_any_element()
        }
        SettingsSection::Tray => {
            let close_ctrl = settings_dropdown(
                "set-dd-close",
                vec![
                    ("tray", SharedString::from(t(lang, "closeActionTray"))),
                    ("exit", SharedString::from(t(lang, "closeActionExit"))),
                ],
                if s.close_to_tray { 0 } else { 1 },
                200.0,
                app,
                pal,
                |this, idx, window, cx| {
                    this.update_settings_with(|c| c.close_to_tray = idx == 0, window, cx);
                },
                cx,
            );

            div()
                .flex()
                .flex_col()
                .gap(px(18.0))
                .child(setting_group_box(
                    t(lang, "groupStartup"),
                    div()
                        .flex()
                        .flex_col()
                        .child(setting_row(
                            t(lang, "autostartLabel"),
                            None,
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
                            true,
                            pal,
                        ))
                        .child(setting_row(
                            t(lang, "startToTrayLabel"),
                            None,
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
                            false,
                            pal,
                        ))
                        .child(setting_row(
                            t(lang, "closeActionLabel"),
                            None,
                            close_ctrl,
                            false,
                            pal,
                        )),
                    pal,
                ))
                .child(setting_group_box(
                    t(lang, "groupTrayMenu"),
                    div()
                        .flex()
                        .flex_col()
                        .child(setting_row(
                            t(lang, "trayProfilesLabel"),
                            None,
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
                            true,
                            pal,
                        ))
                        .child(setting_row(
                            t(lang, "trayGainLabel"),
                            None,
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
                            false,
                            pal,
                        ))
                        .child(setting_row(
                            t(lang, "trayLedLabel"),
                            None,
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
                            false,
                            pal,
                        ))
                        .child(setting_row(
                            t(lang, "trayFormatsLabel"),
                            None,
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
                            false,
                            pal,
                        )),
                    pal,
                ))
                .into_any_element()
        }
        SettingsSection::Audio => {
            let entity_cap = cx.entity().downgrade();
            let apo_status = &app.soft_eq_status;
            let mut apo_controls = div().flex().items_center().gap(px(8.0));
            if apo_status.installed {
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
            div()
                .flex()
                .flex_col()
                .gap(px(18.0))
                .child(setting_group_box(
                    t(lang, "groupPlugAutomation"),
                    div()
                        .flex()
                        .flex_col()
                        .child(setting_row(
                            t(lang, "autoApplyLabel"),
                            None,
                            switch_ctrl(
                                "set-aac",
                                s.auto_apply_on_connect,
                                &app.anim,
                                pal,
                                |this, v, w, cx| {
                                    this.update_settings_with(
                                        |c| c.auto_apply_on_connect = v,
                                        w,
                                        cx,
                                    );
                                },
                                cx,
                            ),
                            true,
                            pal,
                        ))
                        .child(setting_row(
                            t(lang, "autoSwitchProcessLabel"),
                            None,
                            switch_ctrl(
                                "set-asp",
                                s.auto_switch_by_process,
                                &app.anim,
                                pal,
                                |this, v, w, cx| {
                                    this.update_settings_with(
                                        |c| c.auto_switch_by_process = v,
                                        w,
                                        cx,
                                    );
                                },
                                cx,
                            ),
                            false,
                            pal,
                        ))
                        .child(setting_row(
                            t(lang, "autoDefaultDacLabel"),
                            None,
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
                            false,
                            pal,
                        )),
                    pal,
                ))
                .child(setting_group_box(
                    t(lang, "groupPeqSafety"),
                    div()
                        .flex()
                        .flex_col()
                        .child(setting_row(
                            t(lang, "autoPreampDefLabel"),
                            Some(t(lang, "autoPreampDefDesc").into()),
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
                            true,
                            pal,
                        ))
                        .child(setting_row(
                            t(lang, "peqLivePreviewLabel"),
                            Some(t(lang, "peqLivePreviewDesc").into()),
                            switch_ctrl(
                                "set-ram",
                                s.peq_live_ram_preview,
                                &app.anim,
                                pal,
                                |this, v, w, cx| {
                                    this.update_settings_with(
                                        |c| c.peq_live_ram_preview = v,
                                        w,
                                        cx,
                                    );
                                },
                                cx,
                            ),
                            false,
                            pal,
                        ))
                        .child(setting_row(
                            t(lang, "safeVolLabel"),
                            Some(t(lang, "safeVolDesc").into()),
                            switch_ctrl(
                                "set-svl",
                                s.safe_volume_limit_enabled,
                                &app.anim,
                                pal,
                                |this, v, w, cx| {
                                    this.update_settings_with(
                                        |c| c.safe_volume_limit_enabled = v,
                                        w,
                                        cx,
                                    );
                                },
                                cx,
                            ),
                            false,
                            pal,
                        ))
                        .when(s.safe_volume_limit_enabled, |el| {
                            el.child(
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
                                                            |c| {
                                                                c.safe_volume_limit_percent =
                                                                    v.round() as u8
                                                            },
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
                                                    .child(format!(
                                                        "{}%",
                                                        s.safe_volume_limit_percent
                                                    )),
                                            ),
                                    ),
                            )
                        }),
                    pal,
                ))
                .child(setting_group_box(
                    t(lang, "groupSoftEqEngine"),
                    div().flex().flex_col().child(setting_row(
                        t(lang, "softEqEngineLabel"),
                        Some(t(lang, "softEqEngineDesc").into()),
                        apo_controls.into_any_element(),
                        true,
                        pal,
                    )),
                    pal,
                ))
                .into_any_element()
        }
        SettingsSection::Backup => {
            let mut prof_list = div().flex().flex_col().gap(px(8.0));
            if app.profiles.is_empty() {
                prof_list = prof_list.child(
                    div()
                        .py(px(12.0))
                        .text_size(px(13.5))
                        .text_color(pal.text_muted)
                        .child(t(lang, "noProfilesYet")),
                );
            } else {
                for p in &app.profiles {
                    let p_edit = p.clone();
                    let pid_del = p.id.clone();
                    let pname_del = p.name.clone();
                    let dev_badge = p
                        .device_key
                        .as_deref()
                        .map(|dk| {
                            app.devices
                                .iter()
                                .find(|d| d.device_key == dk)
                                .map(|d| d.name.clone())
                                .unwrap_or_else(|| dk.to_string())
                        })
                        .unwrap_or_else(|| t(lang, "profileGlobalDevice"));
                    let summary = format_profile_summary(p, lang);
                    prof_list = prof_list.child(
                        div()
                            .px(px(14.0))
                            .py(px(10.0))
                            .rounded(px(12.0))
                            .bg(pal.bg_canvas)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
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
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_size(px(14.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(p.name.clone()),
                                            )
                                            .child(pill(
                                                dev_badge,
                                                pal.bg_elevated,
                                                pal.text_secondary,
                                            ))
                                            .when(p.auto_apply_on_connect, |el| {
                                                el.child(pill(
                                                    t(lang, "profileAutoTag"),
                                                    pal.ok_soft,
                                                    pal.ok,
                                                ))
                                            }),
                                    )
                                    .when(!summary.is_empty(), |el| {
                                        el.child(
                                            div()
                                                .text_size(px(12.5))
                                                .text_color(pal.text_muted)
                                                .truncate()
                                                .child(summary),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .flex_shrink_0()
                                    .child(
                                        action_btn(
                                            SharedString::from(format!("set-prof-edit-{}", p.id)),
                                            t(lang, "edit"),
                                            false,
                                            pal,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, window, cx| {
                                                this.open_profile_modal(Some(&p_edit), window, cx);
                                            }),
                                        ),
                                    )
                                    .child(
                                        danger_btn(
                                            SharedString::from(format!("set-prof-del-{}", p.id)),
                                            t(lang, "delete"),
                                            pal,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.open_modal(
                                                    ActiveModal::ConfirmDeleteProfile {
                                                        id: pid_del.clone(),
                                                        name: pname_del.clone(),
                                                    },
                                                    cx,
                                                );
                                            }),
                                        ),
                                    ),
                            ),
                    );
                }
            }

            div()
                .flex()
                .flex_col()
                .gap(px(16.0))
                .child(
                    card_box(pal)
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(14.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_secondary)
                                        .child(t(lang, "groupProfilesMgr")),
                                )
                                .child(pill(
                                    format!("{}", app.profiles.len()),
                                    pal.bg_elevated,
                                    pal.text_muted,
                                )),
                        )
                        .child(prof_list),
                )
                .child(setting_group_box(
                    t(lang, "groupBackupReset"),
                    div()
                        .flex()
                        .flex_col()
                        .child(setting_row(
                            t(lang, "exportBackupLabel"),
                            None,
                            action_btn("bk-export", t(lang, "exportBackupBtn"), false, pal)
                                .on_click(cx.listener(|_this, _, _, cx| {
                                    let dialog = rfd::FileDialog::new()
                                        .add_filter("JSON Backup", &["json"])
                                        .set_file_name("audioflow-backup.json");
                                    file_dialog::save_file(cx, dialog, |this, p, cx| {
                                        let settings = lock_unpoison(&this.state.settings).clone();
                                        let profiles = lock_unpoison(&this.state.profiles).clone();
                                        match storage::export_backup_json(&settings, &profiles)
                                            .and_then(|json| {
                                                storage::write_bytes_atomic(&p, json.as_bytes())
                                                    .map_err(|e| {
                                                        format!("Write backup failed: {e}")
                                                    })
                                            }) {
                                            Ok(()) => this.notify(
                                                t(this.lang(), "toastBackupExported"),
                                                false,
                                                cx,
                                            ),
                                            Err(e) => this.notify(e, true, cx),
                                        }
                                    });
                                }))
                                .into_any_element(),
                            true,
                            pal,
                        ))
                        .child(setting_row(
                            t(lang, "importBackupLabel"),
                            None,
                            action_btn("bk-import", t(lang, "importBackupBtn"), false, pal)
                                .on_click(cx.listener(|_this, _, _, cx| {
                                    let dialog = rfd::FileDialog::new()
                                        .add_filter("JSON Backup", &["json"]);
                                    file_dialog::pick_file(cx, dialog, |this, p, cx| {
                                        this.open_modal(
                                            ActiveModal::ConfirmImportBackup { path: p },
                                            cx,
                                        );
                                    });
                                }))
                                .into_any_element(),
                            false,
                            pal,
                        ))
                        .child(setting_row(
                            t(lang, "openDataDirLabel"),
                            None,
                            action_btn("bk-open-dir", t(lang, "openDataDirBtn"), false, pal)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Err(e) = storage::open_data_dir_in_explorer() {
                                        this.notify(e, true, cx);
                                    }
                                }))
                                .into_any_element(),
                            false,
                            pal,
                        ))
                        .child(setting_row(
                            t(lang, "resetSettingsLabel"),
                            None,
                            danger_btn("bk-reset", t(lang, "resetSettingsBtn"), pal)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_modal(ActiveModal::ConfirmResetSettings, cx);
                                }))
                                .into_any_element(),
                            false,
                            pal,
                        )),
                    pal,
                ))
                .into_any_element()
        }
        SettingsSection::Updates => {
            let chan_ctrl = settings_dropdown(
                "set-dd-channel",
                vec![
                    ("stable", SharedString::from(t(lang, "aboutChannelStable"))),
                    ("beta", SharedString::from(t(lang, "aboutChannelBeta"))),
                ],
                if s.update_channel == "prerelease" { 1 } else { 0 },
                200.0,
                app,
                pal,
                |this, idx, window, cx| {
                    let val = if idx == 1 { "prerelease" } else { "stable" };
                    this.update_settings_with(|c| c.update_channel = val.into(), window, cx);
                },
                cx,
            );

            let about_icon = backdrop_blur::app_icon_image(cx).map(|icon_img| {
                div()
                    .w(px(72.0))
                    .h(px(72.0))
                    .rounded(px(18.0))
                    .overflow_hidden()
                    .border_1()
                    .border_color(pal.border_subtle)
                    .child(
                        canvas(
                            |bounds, _, _| bounds,
                            move |bounds, _, window, _| {
                                let _ = window.paint_image(
                                    bounds,
                                    bounds,
                                    Corners::all(px(18.0)),
                                    icon_img.clone(),
                                    0,
                                    false,
                                );
                            },
                        )
                        .size_full(),
                    )
            });

            let check_spin = app.anim.refresh_spin_angle(app.checking_updates);
            let check_icon = if let Some(angle) = check_spin {
                refresh_icon_canvas(angle, 15.0, pal.accent)
            } else {
                lucide_icon(IconName::RefreshCw, 15.0, pal.text_primary)
            };

            let mut about_col = div().flex().flex_col().gap(px(18.0)).child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.0))
                    .py(px(12.0))
                    .when_some(about_icon, |el, ic| el.child(ic))
                    .child(
                        div()
                            .text_size(px(28.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(pal.text_primary)
                            .child("AudioFlow"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                pill(
                                    format!("v{}", audioflow_core::APP_VERSION),
                                    pal.accent,
                                    pal.accent_contrast,
                                )
                                .font_family(FONT_MONO),
                            )
                            .child(pill("GPL-3.0", pal.bg_elevated, pal.text_secondary)),
                    )
                    .child(
                        div()
                            .max_w(px(460.0))
                            .text_center()
                            .text_size(px(14.0))
                            .line_height(px(21.0))
                            .text_color(pal.text_secondary)
                            .child(t(lang, "aboutTaglineShort")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .mt(px(4.0))
                            .child(
                                div()
                                    .id("upd-check")
                                    .cursor_pointer()
                                    .h(px(38.0))
                                    .px(px(18.0))
                                    .rounded(px(999.0))
                                    .bg(pal.bg_elevated)
                                    .hover({
                                        let h = pal.bg_elevated_hover;
                                        let b = pal.border_strong;
                                        move |st| st.bg(h).border_color(b)
                                    })
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .text_size(px(FONT_BODY))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .when(app.checking_updates, |el| el.opacity(0.8))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.check_updates_now(cx);
                                    }))
                                    .child(check_icon)
                                    .child(if app.checking_updates {
                                        t(lang, "aboutCheckingUpdate")
                                    } else {
                                        t(lang, "aboutCheckUpdate")
                                    }),
                            )
                            .when(has_update, |el| {
                                let update = app.latest_update.as_ref();
                                let mut row = el.child(
                                    action_btn(
                                        "upd-install",
                                        format!(
                                            "{} v{}",
                                            t(lang, "aboutDownloadUpdate"),
                                            update.map(|u| u.latest_version.as_str()).unwrap_or("")
                                        ),
                                        true,
                                        pal,
                                    )
                                    .rounded(px(999.0))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.download_and_install_update(cx);
                                    })),
                                );
                                if let Some(url) = update
                                    .map(|u| u.release_url.clone())
                                    .filter(|url| !url.is_empty())
                                {
                                    row = row.child(
                                        action_btn(
                                            "upd-release",
                                            t(lang, "aboutViewRelease"),
                                            false,
                                            pal,
                                        )
                                        .rounded(px(999.0))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Err(error) = updater::open_allowed_url(&url) {
                                                this.notify(error, true, cx);
                                            }
                                        })),
                                    );
                                }
                                row
                            }),
                    ),
            );

            if let Some(prog) = &app.update_progress {
                about_col = about_col.child(pill(
                    format!(
                        "{} ({}%)",
                        prog.message.as_deref().unwrap_or(&prog.stage),
                        prog.percent.unwrap_or(0)
                    ),
                    pal.accent_soft,
                    pal.accent,
                ));
            }

            let about_icon_row = |icon: IconName,
                                  title: String,
                                  control: AnyElement,
                                  first: bool| {
                div()
                    .px(px(18.0))
                    .py(px(14.0))
                    .when(!first, |el| el.border_t_1().border_color(pal.border_subtle))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .w(px(34.0))
                                    .h(px(34.0))
                                    .rounded(px(999.0))
                                    .bg(pal.bg_elevated)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .child(lucide_icon(icon, 15.0, pal.text_secondary)),
                            )
                            .child(
                                div()
                                    .text_size(px(FONT_BODY))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child(title),
                            ),
                    )
                    .child(control)
            };

            let hover_row_bg = pal.bg_surface_hover;
            about_col
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .pl(px(4.0))
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(t(lang, "aboutGroupUpdate")),
                        )
                        .child(
                            card_box(pal)
                                .p(px(0.0))
                                .flex()
                                .flex_col()
                                .child(about_icon_row(
                                    IconName::RotateCcw,
                                    t(lang, "aboutAutoCheckLabel"),
                                    switch_ctrl(
                                        "set-upd-auto",
                                        s.auto_check_updates,
                                        &app.anim,
                                        pal,
                                        |this, v, w, cx| {
                                            this.update_settings_with(
                                                |c| c.auto_check_updates = v,
                                                w,
                                                cx,
                                            );
                                        },
                                        cx,
                                    ),
                                    true,
                                ))
                                .child(about_icon_row(
                                    IconName::GitBranch,
                                    t(lang, "aboutChannelLabel"),
                                    chan_ctrl,
                                    false,
                                )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .pl(px(4.0))
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(t(lang, "aboutGroupMore")),
                        )
                        .child(
                            card_box(pal)
                                .p(px(0.0))
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .id("about-open-star")
                                        .cursor_pointer()
                                        .px(px(18.0))
                                        .py(px(14.0))
                                        .rounded_t(px(17.0))
                                        .hover(move |st| st.bg(hover_row_bg))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(14.0))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Err(e) = updater::open_allowed_url(
                                                "https://github.com/wyr12353/AudioFlow",
                                            ) {
                                                this.notify(e, true, cx);
                                            }
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .flex()
                                                .items_center()
                                                .gap(px(12.0))
                                                .child(
                                                    div()
                                                        .w(px(36.0))
                                                        .h(px(36.0))
                                                        .rounded(px(999.0))
                                                        .bg(pal.warn_soft)
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .flex_shrink_0()
                                                        .child(lucide_icon(
                                                            IconName::Star,
                                                            16.0,
                                                            pal.warn,
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w(px(0.0))
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(2.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(FONT_BODY))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_primary)
                                                                .child(t(lang, "aboutStarLabel")),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(FONT_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(t(lang, "aboutStarDesc")),
                                                        ),
                                                ),
                                        )
                                        .child(lucide_icon(
                                            IconName::ExternalLink,
                                            15.0,
                                            pal.text_muted,
                                        )),
                                )
                                .child(
                                    div()
                                        .id("about-open-repo")
                                        .cursor_pointer()
                                        .px(px(18.0))
                                        .py(px(14.0))
                                        .rounded_b(px(17.0))
                                        .border_t_1()
                                        .border_color(pal.border_subtle)
                                        .hover(move |st| st.bg(hover_row_bg))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(14.0))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Err(e) = updater::open_allowed_url(
                                                "https://github.com/wyr12353/AudioFlow",
                                            ) {
                                                this.notify(e, true, cx);
                                            }
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .flex()
                                                .items_center()
                                                .gap(px(12.0))
                                                .child(
                                                    div()
                                                        .w(px(36.0))
                                                        .h(px(36.0))
                                                        .rounded(px(999.0))
                                                        .bg(pal.bg_elevated)
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .flex_shrink_0()
                                                        .child(lucide_icon(
                                                            IconName::Code,
                                                            16.0,
                                                            pal.text_secondary,
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w(px(0.0))
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(2.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(FONT_BODY))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_primary)
                                                                .child(t(
                                                                    lang,
                                                                    "aboutProjectLabel",
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .font_family(FONT_MONO)
                                                                .text_size(px(FONT_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(
                                                                    "github.com/wyr12353/AudioFlow",
                                                                ),
                                                        ),
                                                ),
                                        )
                                        .child(lucide_icon(
                                            IconName::ExternalLink,
                                            15.0,
                                            pal.text_muted,
                                        )),
                                ),
                        ),
                )
                .into_any_element()
        }
        SettingsSection::Diagnostics => {
            let diag = app.diagnostics_cache.as_ref();
            let zh = is_chinese_lang(lang);
            let mut wrap = div().flex().flex_col().gap(px(16.0));

            if let Some(d) = diag {
                let report_json =
                    audioflow_core::diagnostics::diagnostics_report_json(d);

                // Card 1: Connected Devices Table (exact `.diag-table`)
                let mut dev_table = div()
                    .rounded(px(10.0))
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
                            .rounded_t(px(9.0))
                            .bg(pal.bg_elevated.opacity(0.6))
                            .border_b_1()
                            .border_color(pal.border_subtle)
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .text_size(px(12.5))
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
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .truncate()
                                    .child(t(lang, "diagColDriver")),
                            )
                            .child(
                                div()
                                    .w(px(86.0))
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .truncate()
                                    .child(t(lang, "diagColIds")),
                            )
                            .child(
                                div()
                                    .w(px(48.0))
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .truncate()
                                    .child(t(lang, "diagColFw")),
                            )
                            .child(
                                div()
                                    .w(px(116.0))
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .truncate()
                                    .text_right()
                                    .child(t(lang, "diagColFormat")),
                            ),
                    );

                for dev in &d.devices {
                    let drv_str = dev
                        .capabilities
                        .as_ref()
                        .map(|c| {
                            c.scheme_label
                                .clone()
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| c.driver_name.clone())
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
                            .text_size(px(13.0))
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
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .child(pill(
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
                                    )),
                            )
                            .child(
                                div()
                                    .w(px(86.0))
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .truncate()
                                    .font_family(FONT_MONO)
                                    .text_size(px(13.0))
                                    .text_color(pal.text_secondary)
                                    .child(vid_pid),
                            )
                            .child(
                                div()
                                    .w(px(48.0))
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .font_family(FONT_MONO)
                                    .text_size(px(13.0))
                                    .text_color(pal.text_muted)
                                    .truncate()
                                    .child(fw),
                            )
                            .child(
                                div()
                                    .w(px(116.0))
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .truncate()
                                    .text_right()
                                    .font_family(FONT_MONO)
                                    .text_size(px(13.0))
                                    .text_color(pal.text_secondary)
                                    .child(fmt),
                            ),
                    );
                }

                wrap =
                    wrap.child(
                        card_box(pal)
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
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(14.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_secondary)
                                                    .child(t(lang, "groupConnectedDevices")),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .text_color(pal.text_muted)
                                                    .child(format!(
                                                        "v{} · {} devices · {}",
                                                        d.app_version,
                                                        d.devices.len(),
                                                        d.data_dir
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
                                                    "diag-refresh",
                                                    t(lang, "diagRefreshBtn"),
                                                    false,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.refresh_devices(cx);
                                                    this.refresh_diagnostics();
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                action_btn(
                                                    "diag-copy",
                                                    t(lang, "diagCopyBtn"),
                                                    true,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.write_to_clipboard(
                                                        ClipboardItem::new_string(
                                                            report_json.clone(),
                                                        ),
                                                    );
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
                    );

                // Card 2: Supported Brands 2-column `.drivers-grid`
                let mut drv_grid = div().grid().grid_cols(2).gap(px(10.0));
                for drv in &d.supported_drivers {
                    drv_grid = drv_grid.child(
                        div()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .px(px(14.0))
                            .py(px(12.0))
                            .rounded(px(10.0))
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
                                            .text_size(px(15.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(drv.name.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.accent)
                                    .child(drv.protocol.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(pal.text_secondary)
                                    .child(if zh {
                                        drv.brands_zh.clone()
                                    } else {
                                        drv.brands_en.clone()
                                    }),
                            ),
                    );
                }
                wrap = wrap.child(
                    card_box(pal)
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_secondary)
                                .child(t(lang, "groupSupportedBrands")),
                        )
                        .child(drv_grid),
                );
            }
            wrap.into_any_element()
        }
    };

    let settings_content = div()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .child(
            div()
                .w_full()
                .max_w(px(820.0))
                .min_w(px(0.0))
                .px(px(28.0))
                .pt(px(24.0))
                .pb(px(36.0))
                .flex()
                .flex_col()
                .gap(px(16.0))
                .child(
                    div()
                        .min_w(px(0.0))
                        .text_size(px(FONT_PAGE))
                        .line_height(px(32.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(pal.text_primary)
                        .truncate()
                        .child(active_title),
                )
                .child(if has_visible_section {
                    section_body
                } else {
                    card_box(pal)
                        .text_size(px(14.0))
                        .text_color(pal.text_muted)
                        .child(t(lang, "settingsSearchEmpty"))
                        .into_any_element()
                }),
        );

    let settings_main = div()
        .flex_1()
        .min_w(px(0.0))
        .h_full()
        .bg(pal.workspace_bg)
        .overflow_hidden()
        .child(
            settings_content
                .h_full()
                .overflow_y_scrollbar()
                .id("settings-scroll"),
        );

    div()
        .size_full()
        .flex()
        .overflow_hidden()
        .child(settings_sidebar)
        .child(settings_main)
        .into_any_element()
}
