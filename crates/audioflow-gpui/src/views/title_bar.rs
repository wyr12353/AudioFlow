use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::*;

use crate::app::AudioFlowApp;
use crate::i18n::t;
use crate::platform::dwm;
use crate::theme::AppPalette;
use crate::views::widgets::{lucide_icon, text_tooltip};

pub fn render(
    app: &AudioFlowApp,
    pal: &AppPalette,
    window: &mut Window,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let lang = app.lang();
    let is_dark = pal.dark;
    let old_canvas_bg = pal.bg_canvas;
    let is_maximized = window.is_maximized();
    let theme_tip = if is_dark {
        t(lang, "switchToLight")
    } else {
        t(lang, "switchToDark")
    };
    let pin_tip = if app.pinned_on_top {
        t(lang, "unpinWindow")
    } else {
        t(lang, "pinWindow")
    };
    let max_tip = if is_maximized {
        t(lang, "restore")
    } else {
        t(lang, "maximize")
    };
    let hover_bg: Hsla = if pal.translucent {
        if pal.dark {
            rgba(0xffffff1a).into()
        } else {
            rgba(0x0f172a12).into()
        }
    } else {
        pal.bg_elevated
    };
    let active_bg: Hsla = if pal.translucent {
        if pal.dark {
            rgba(0xffffff29).into()
        } else {
            rgba(0x0f172a1f).into()
        }
    } else {
        pal.bg_elevated_hover
    };
    let close_hover_bg: Hsla = rgb(0xe81123).into();
    let close_active_bg: Hsla = rgb(0xc50f1f).into();
    let close_hover_fg: Hsla = rgb(0xffffff).into();

    // Keep exact 36px TitleBar height with generous 44px horizontal tap targets
    let tool_btn = |id: &'static str, icon: IconName, icon_size: f32, active: bool| {
        let fg = if active { pal.accent } else { pal.text_primary };
        let base_bg = if active {
            pal.accent_soft
        } else {
            transparent_black()
        };
        div()
            .id(id)
            .cursor_pointer()
            .w(px(44.0))
            .h(px(36.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(base_bg)
            .hover(move |s| s.bg(if active { pal.accent_soft } else { hover_bg }))
            .active(move |s| s.bg(if active { pal.accent_soft } else { active_bg }))
            .child(lucide_icon(icon, icon_size, fg))
    };

    // Sibling native Windows control buttons (NOT inside WindowControlArea::Drag) so
    // WM_NCHITTEST returns HTMINBUTTON / HTMAXBUTTON / HTCLOSE cleanly, enabling native
    // Minimize, Maximize/Restore, Windows 11 Snap Layouts on hover, and Close.
    let sys_btn = |id: &'static str,
                   icon: IconName,
                   area: WindowControlArea,
                   is_close: bool| {
        let icon_fg = pal.text_primary;
        let hbg = if is_close { close_hover_bg } else { hover_bg };
        let abg = if is_close { close_active_bg } else { active_bg };
        let hfg = if is_close {
            close_hover_fg
        } else {
            pal.text_primary
        };
        div()
            .id(id)
            .cursor_pointer()
            .w(px(46.0))
            .h(px(36.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .window_control_area(area)
            .text_color(icon_fg)
            .hover(move |s| s.bg(hbg).text_color(hfg))
            .active(move |s| s.bg(abg).text_color(hfg))
            .child(Icon::new(icon).size(px(14.5)))
    };

    // Custom 36px chrome bar (avoids gpui-component TitleBar's wrapper which nests
    // children inside WindowControlArea::Drag and intercepts mouse-down events).
    div()
        .id("app-titlebar")
        .h(px(36.0))
        .w_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .bg(pal.bg_chrome)
        .border_b_1()
        .border_color(pal.border_subtle)
        // Left flexible region: native Win32 HTCAPTION drag + double-click maximize/restore
        .child(
            div()
                .id("titlebar-drag-region")
                .flex_1()
                .h_full()
                .window_control_area(WindowControlArea::Drag),
        )
        // Right sibling control strip (strictly outside Drag)
        .child(
            div()
                .flex()
                .items_center()
                .h_full()
                .flex_shrink_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h_full()
                        .gap(px(2.0))
                        .child(
                            tool_btn(
                                "quick-theme",
                                if is_dark {
                                    IconName::Sun
                                } else {
                                    IconName::Moon
                                },
                                15.5,
                                false,
                            )
                            .tooltip(text_tooltip(theme_tip))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    let next = if AudioFlowApp::is_dark_mode(&this.settings.theme) {
                                        "light"
                                    } else {
                                        "dark"
                                    };
                                    let (accent, _, _, _) = crate::theme::accent_tokens(
                                        &this.settings.accent_color,
                                        next == "dark",
                                    );
                                    this.anim.trigger_theme_ripple(
                                        f32::from(ev.position.x),
                                        f32::from(ev.position.y),
                                        old_canvas_bg,
                                        accent,
                                    );
                                    this.update_settings_with(
                                        |s| s.theme = next.to_string(),
                                        window,
                                        cx,
                                    );
                                }),
                            ),
                        )
                        .child(
                            tool_btn("quick-pin", IconName::Pin, 15.0, app.pinned_on_top)
                                .tooltip(text_tooltip(pin_tip))
                                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.pinned_on_top = !this.pinned_on_top;
                                    if let Some(hwnd) = dwm::window_hwnd_raw(window) {
                                        dwm::set_always_on_top(hwnd, this.pinned_on_top);
                                    }
                                    let msg = if this.pinned_on_top {
                                        t(this.lang(), "pinWindow")
                                    } else {
                                        t(this.lang(), "unpinWindow")
                                    };
                                    this.notify(msg, false, cx);
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .w(px(1.0))
                        .h(px(14.0))
                        .mx(px(4.0))
                        .rounded(px(1.0))
                        .bg(pal.border_strong),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h_full()
                        .child(
                            sys_btn(
                                "win-min",
                                IconName::WindowMinimize,
                                WindowControlArea::Min,
                                false,
                            )
                            .tooltip(text_tooltip(t(lang, "minimize"))),
                        )
                        .child(
                            sys_btn(
                                "win-max",
                                if is_maximized {
                                    IconName::WindowRestore
                                } else {
                                    IconName::WindowMaximize
                                },
                                WindowControlArea::Max,
                                false,
                            )
                            .tooltip(text_tooltip(max_tip)),
                        )
                        .child(
                            sys_btn(
                                "win-close",
                                IconName::WindowClose,
                                WindowControlArea::Close,
                                true,
                            )
                            .tooltip(text_tooltip(t(lang, "close"))),
                        ),
                ),
        )
        .into_any_element()
}
