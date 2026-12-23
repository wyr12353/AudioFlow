use crate::smooth_scroll::SmoothScrollableElement;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::anim::SpringPreset;
use crate::app::{ActivePage, AudioFlowApp};
use crate::i18n::t;
use crate::theme::{AppPalette, FONT_BODY, FONT_CARD_TITLE, FONT_MICRO, RADIUS_INNER, FONT_CAPTION, RADIUS_PILL};
use crate::views::widgets::{frosted_text_tooltip, lucide_icon, refresh_icon_canvas};

pub fn render(
    app: &AudioFlowApp,
    pal: &AppPalette,
    _window: &mut Window,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let lang = app.lang();
    let collapsed = app.sidebar_collapsed;
    let anim_w = app.anim.sample_spring_px(
        "sidebar-width",
        if collapsed { 58.0 } else { 264.0 },
        SpringPreset::Smooth,
    );
    let label_opacity = ((anim_w - 86.0) / 110.0).clamp(0.0, 1.0);
    let show_labels = label_opacity > 0.02;
    let dot_opacity = (1.0 - label_opacity).clamp(0.0, 1.0);
    let visible = app.visible_devices();
    let hidden_non_hw = app.devices.len().saturating_sub(visible.len());
    let has_update = app.latest_update.as_ref().is_some_and(|u| u.has_update);

    let badge_sys_bg: Hsla = if pal.dark {
        rgba(0xffffff17).into()
    } else {
        rgba(0x0f172a12).into()
    };

    // Exact `.sidebar` geometry from app.css:
    // Expanded: 264px, Collapsed: 58px; padding: 12px 7px 12px 8px;
    // Every icon slot is locked at 40x40 inside 42px/58px row -> zero jump when toggling!
    let mut list_col = div().flex().flex_col().gap(px(6.0)).w_full();

    if visible.is_empty() {
        if show_labels {
            list_col = list_col.child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .opacity(label_opacity)
                    .text_size(px(FONT_CAPTION))
                    .text_color(pal.text_muted)
                    .child(if hidden_non_hw > 0 {
                        t(lang, "noHwDevicesFiltered")
                    } else {
                        t(lang, "noDevices")
                    }),
            );
        }
    } else {
        for dev in &visible {
            let ep_id = dev.endpoint_id.clone();
            let ep_menu = ep_id.clone();
            let display_name = app.device_display_name(dev);
            let active = app.selected_endpoint_id.as_deref() == Some(dev.endpoint_id.as_str())
                && app.active_page != ActivePage::Settings;
            let is_hw = dev.is_hardware_dac();
            let is_soft = dev.is_software_eq();
            let show_sys = !is_hw && !is_soft && app.settings.show_system_audio_badge;

            let dev_icon = if is_hw {
                IconName::Cpu
            } else if is_soft {
                IconName::SlidersVertical
            } else {
                IconName::Volume2
            };
            let icon_color = if active {
                pal.accent
            } else {
                pal.text_secondary
            };

            let row_hover = if active {
                transparent_black()
            } else {
                pal.bg_active_rail
            };

            let icon_slot = div()
                .relative()
                .w(px(40.0))
                .h(px(40.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(lucide_icon(dev_icon, 18.0, icon_color))
                .when(dot_opacity > 0.05 && dev.is_default, |el| {
                    el.child(
                        div()
                            .absolute()
                            .right(px(5.0))
                            .bottom(px(5.0))
                            .w(px(7.0))
                            .h(px(7.0))
                            .rounded(px(RADIUS_PILL))
                            .bg(pal.ok)
                            .opacity(dot_opacity),
                    )
                });

            let mut row = div()
                .id(SharedString::from(format!("dev-{}", dev.endpoint_id)))
                .cursor_pointer()
                .w_full()
                .h(px(58.0))
                .rounded(px(RADIUS_INNER))
                .border_1()
                .border_color(transparent_black())
                .hover(move |s| s.bg(row_hover))
                .tooltip(frosted_text_tooltip(display_name.clone(), pal))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_device(ep_id.clone(), cx);
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.open_device_context_menu(
                            ep_menu.clone(),
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                            window,
                            cx,
                        );
                    }),
                )
                .flex()
                .items_center()
                .overflow_hidden()
                .child(icon_slot);

            if show_labels {
                let mut meta = div()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .min_w(px(0.0))
                    .overflow_hidden();

                let pill_badge = |label: String, bg: Hsla, fg: Hsla, shrink_ok: bool| {
                    div()
                        .h(px(20.0))
                        .px(px(7.0))
                        .rounded(px(RADIUS_PILL))
                        .bg(bg)
                        .text_color(fg)
                        .text_size(px(FONT_MICRO))
                        .font_weight(FontWeight::MEDIUM)
                        .flex()
                        .items_center()
                        .when(!shrink_ok, |el| el.flex_shrink_0())
                        .when(shrink_ok, |el| el.min_w(px(0.0)).overflow_hidden())
                        .child(div().truncate().child(label))
                };

                let has_any_meta = is_hw || is_soft || show_sys || dev.is_default;
                if is_hw {
                    let drv = dev
                        .capabilities
                        .as_ref()
                        .map(|c| c.driver_name.clone())
                        .unwrap_or_else(|| "DAC".into());
                    meta = meta.child(pill_badge(drv, pal.accent_soft, pal.accent, true));
                } else if is_soft {
                    meta = meta.child(pill_badge(
                        t(lang, "softEqBadge"),
                        pal.soft_eq_soft,
                        pal.soft_eq,
                        true,
                    ));
                } else if show_sys {
                    meta = meta.child(pill_badge(
                        t(lang, "systemAudio"),
                        badge_sys_bg,
                        pal.text_secondary,
                        true,
                    ));
                }

                if dev.is_default {
                    meta = meta.child(pill_badge(
                        t(lang, "defaultDevice"),
                        pal.ok_soft,
                        pal.ok,
                        false,
                    ));
                }

                row = row.child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .pr(px(10.0))
                        .opacity(label_opacity)
                        .flex()
                        .flex_col()
                        .justify_center()
                        .gap(px(3.0))
                        .child(
                            div()
                                .text_size(px(FONT_CARD_TITLE))
                                .line_height(px(23.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_primary)
                                .truncate()
                                .child(display_name),
                        )
                        .when(has_any_meta, |el| el.child(meta)),
                );
            }

            list_col = list_col.child(row);
        }
    }

    let footer_row =
        |id: &'static str, icon_el: AnyElement, label: String, active: bool, show_dot: bool| {
            let hover_bg = pal.bg_active_rail;
            let base_bg = if active {
                pal.bg_active_rail
            } else {
                transparent_black()
            };
            div()
                .id(id)
                .cursor_pointer()
                .w_full()
                .h(px(42.0))
                .rounded(px(RADIUS_INNER))
                .bg(base_bg)
                .border_1()
                .border_color(transparent_black())
                .hover(move |s| s.bg(hover_bg))
                .flex()
                .items_center()
                .overflow_hidden()
                .child(
                    div()
                        .relative()
                        .w(px(40.0))
                        .h(px(40.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon_el)
                        .when(show_dot, |el| {
                            el.child(
                                div()
                                    .absolute()
                                    .top(px(5.0))
                                    .right(px(5.0))
                                    .w(px(7.0))
                                    .h(px(7.0))
                                    .rounded(px(RADIUS_PILL))
                                    .bg(pal.accent),
                            )
                        }),
                )
                .when(show_labels, |el| {
                    el.child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .pr(px(12.0))
                            .opacity(label_opacity)
                            .text_size(px(FONT_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if active {
                                pal.text_primary
                            } else {
                                pal.text_secondary
                            })
                            .truncate()
                            .child(label),
                    )
                })
        };

    let spin_angle = app.anim.refresh_spin_angle("sidebar", app.busy);
    let refresh_active = app.busy || spin_angle.is_some();
    let refresh_icon_color = if refresh_active {
        pal.accent
    } else {
        pal.text_secondary
    };
    let refresh_icon = if let Some(angle) = spin_angle {
        refresh_icon_canvas(angle, 17.0, refresh_icon_color)
    } else {
        lucide_icon(IconName::RefreshCw, 17.0, refresh_icon_color)
    };
    let settings_active = app.active_page == ActivePage::Settings;
    let settings_icon = lucide_icon(
        IconName::Settings,
        18.0,
        if settings_active {
            pal.text_primary
        } else {
            pal.text_secondary
        },
    );

    let active_dev_idx = if app.active_page != ActivePage::Settings {
        visible
            .iter()
            .position(|d| app.selected_endpoint_id.as_deref() == Some(d.endpoint_id.as_str()))
    } else {
        None
    };
    let active_pill_bg = if collapsed || pal.translucent {
        pal.bg_active_rail
    } else {
        pal.bg_surface
    };
    let active_pill_border = if !collapsed {
        if pal.translucent {
            pal.glass_border
        } else {
            pal.border_subtle
        }
    } else {
        transparent_black()
    };
    let list_with_indicator = div()
        .relative()
        .w_full()
        .when_some(active_dev_idx, |el, idx| {
            // Each row is 58px tall + 6px gap = 64px vertical stride
            el.child(
                div()
                    .absolute()
                    .left(px(0.0))
                    .right(px(0.0))
                    .h(px(58.0))
                    .rounded(px(RADIUS_INNER))
                    .bg(active_pill_bg)
                    .border_1()
                    .border_color(active_pill_border)
                    .with_spring(
                        "sidebar-dev-active-y",
                        SpringAnimation::new(SpringPreset::Snappy.config())
                            .to(px(idx as f32 * 64.0))
                            .with_epsilon(0.2),
                        |pill, top| pill.top(top),
                    ),
            )
        })
        .child(list_col);

    div()
        .w(px(anim_w))
        .h_full()
        .flex_shrink_0()
        .bg(pal.bg_chrome)
        .border_r_1()
        .border_color(pal.border_subtle)
        .pt(px(12.0))
        .pb(px(12.0))
        .pl(px(8.0))
        .pr(px(2.0))
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            div()
                .mb(px(8.0))
                .pr(px(5.0))
                .flex()
                .items_center()
                .flex_shrink_0()
                .child(
                    div()
                        .id("sidebar-toggle-btn")
                        .cursor_pointer()
                        .w(px(42.0))
                        .h(px(42.0))
                        .rounded(px(RADIUS_INNER))
                        .border_1()
                        .border_color(transparent_black())
                        .hover({
                            let h = pal.bg_active_rail;
                            move |s| s.bg(h)
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .tooltip(frosted_text_tooltip(
                            if collapsed {
                                t(lang, "expandSidebar")
                            } else {
                                t(lang, "collapseSidebar")
                            },
                            pal,
                        ))
                        .on_click(cx.listener(|this, _, window, cx| {
                            let next = !this.sidebar_collapsed;
                            this.sidebar_collapsed = next;
                            this.update_settings_with(
                                |c| c.sidebar_collapsed_default = next,
                                window,
                                cx,
                            );
                        }))
                        .child(lucide_icon(IconName::PanelLeft, 19.0, pal.text_secondary)),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_h(px(100.0))
                .w_full()
                .pr(px(5.0))
                .child(list_with_indicator)
                .overflow_y_smooth_scrollbar()
                .id("sidebar-device-scroll")
                .scrollbar_compact()
                .scrollbar_inset_y(px(4.0))
                .scrollbar_right(px(0.0)),
        )
        .child(
            div()
                .mt(px(10.0))
                .mr(px(5.0))
                .pt(px(10.0))
                .border_t_1()
                .border_color(pal.border_subtle)
                .flex()
                .flex_col()
                .gap(px(6.0))
                .flex_shrink_0()
                .child(
                    footer_row(
                        "sidebar-refresh",
                        refresh_icon,
                        t(lang, "refresh"),
                        refresh_active,
                        false,
                    )
                    .tooltip(frosted_text_tooltip(t(lang, "refresh"), pal))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.refresh_devices(cx);
                    })),
                )
                .child(
                    footer_row(
                        "sidebar-settings-btn",
                        settings_icon,
                        t(lang, "settings"),
                        settings_active,
                        has_update,
                    )
                    .tooltip(frosted_text_tooltip(t(lang, "settings"), pal))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.navigate_to(ActivePage::Settings, cx);
                    })),
                ),
        )
        .into_any_element()
}
