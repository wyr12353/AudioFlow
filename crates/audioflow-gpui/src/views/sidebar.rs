use crate::smooth_scroll::SmoothScrollableElement;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::anim::{lerp_f32, lerp_hsla, SpringPreset};
use crate::app::{ActivePage, AudioFlowApp};
use crate::i18n::t;
use crate::theme::{
    AppPalette, FONT_BODY, FONT_CAPTION, FONT_MICRO, FONT_SUB, LINE_BODY, RADIUS_INNER, RADIUS_PILL,
};
use crate::views::widgets::{lucide_icon, refresh_icon_canvas, text_tooltip};

pub const SIDEBAR_COLLAPSED_W: f32 = 58.0;
pub const SIDEBAR_EXPANDED_W: f32 = 248.0;
pub const SIDEBAR_COMPACT_EXPANDED_W: f32 = 224.0;

#[derive(Debug, Clone, Copy)]
struct SidebarCollapseMetrics {
    progress: f32,
    label_opacity: f32,
    dot_opacity: f32,
    row_h: f32,
    list_pr: f32,
    expanded_row_label_w: f32,
    expanded_footer_label_w: f32,
    expanded_empty_w: f32,
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Computes synchronized sidebar collapse/expand geometry and fade opacities.
/// Labels fade out cleanly across the upper portion of the collapse (`progress`
/// 1.0 -> 0.58) while keeping their full expanded widths locked (`flex_shrink_0`),
/// so text and pill badges never squish, re-truncate, or word-wrap mid-animation.
fn sidebar_collapse_metrics(anim_w: f32, expanded_w: f32) -> SidebarCollapseMetrics {
    let span = (expanded_w - SIDEBAR_COLLAPSED_W).max(1.0);
    let progress = ((anim_w - SIDEBAR_COLLAPSED_W) / span).clamp(0.0, 1.0);
    let label_opacity = smoothstep((progress - 0.58) / 0.42);
    let dot_opacity = smoothstep((0.42 - progress) / 0.42);
    let row_h = lerp_f32(42.0, 58.0, progress);
    let list_pr = lerp_f32(8.0, 10.0, progress);
    // Lock label slots to their exact expanded widths (row: pl 8 + pr 10 + border 2 + icon 40 = 60;
    // footer: pl 8 + pr 7 + border 2 + icon 40 = 57) so shrinking the sidebar clips & fades
    // cleanly without squeezing any child control or badge.
    let expanded_row_label_w = (expanded_w - 60.0).max(0.0);
    let expanded_footer_label_w = (expanded_w - 57.0).max(0.0);
    let expanded_empty_w = (expanded_w - 18.0).max(0.0);
    SidebarCollapseMetrics {
        progress,
        label_opacity,
        dot_opacity,
        row_h,
        list_pr,
        expanded_row_label_w,
        expanded_footer_label_w,
        expanded_empty_w,
    }
}

pub fn target_sidebar_width(collapsed: bool, viewport_width: f32) -> f32 {
    if collapsed {
        SIDEBAR_COLLAPSED_W
    } else if viewport_width < 1020.0 {
        SIDEBAR_COMPACT_EXPANDED_W
    } else {
        SIDEBAR_EXPANDED_W
    }
}

pub fn render(
    app: &AudioFlowApp,
    pal: &AppPalette,
    is_exiting: bool,
    window: &mut Window,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let treat_as_device_page = is_exiting || app.active_page != ActivePage::Settings;
    let lang = app.lang();
    let collapsed = app.sidebar_collapsed;
    let viewport_w = f32::from(window.viewport_size().width);
    let expanded_w = target_sidebar_width(false, viewport_w);
    let target_w = target_sidebar_width(collapsed, viewport_w);
    let anim_w = app
        .anim
        .sample_spring_px("sidebar-width", target_w, SpringPreset::Smooth);
    let metrics = sidebar_collapse_metrics(anim_w, expanded_w);
    let label_opacity = metrics.label_opacity;
    let show_labels = label_opacity > 0.01;
    let dot_opacity = metrics.dot_opacity;
    let row_h = metrics.row_h;
    let row_stride = row_h + 6.0;
    let visible = app.visible_devices();
    let hidden_non_hw = app.devices.len().saturating_sub(visible.len());
    let has_update = app.latest_update.as_ref().is_some_and(|u| u.has_update);

    let badge_sys_bg = pal.badge_neutral_bg();
    let dot_ring = if pal.translucent {
        pal.bg_canvas
    } else {
        pal.bg_chrome
    };
    let active_press = pal.subtle_active_bg();

    // Exact `.sidebar` geometry from app.css:
    // Expanded: 264px, Collapsed: 58px; padding: 12px 7px 12px 8px;
    // Every icon slot is locked at 40x40 inside 42px/58px row -> zero jump when toggling!
    let mut list_col = div().flex().flex_col().gap(px(6.0)).w_full();

    if visible.is_empty() {
        if show_labels {
            list_col = list_col.child(
                div()
                    .w(px(metrics.expanded_empty_w))
                    .flex_shrink_0()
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
                && treat_as_device_page;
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
                            .right(px(4.0))
                            .bottom(px(4.0))
                            .w(px(9.0))
                            .h(px(9.0))
                            .rounded(px(RADIUS_PILL))
                            .bg(pal.ok)
                            .border_1()
                            .border_color(dot_ring)
                            .opacity(dot_opacity),
                    )
                });

            let needs_tooltip = collapsed || display_name.chars().count() > 16;
            let mut row = div()
                .id(SharedString::from(format!("dev-{}", dev.endpoint_id)))
                .cursor_pointer()
                .w_full()
                .h(px(row_h))
                .rounded(px(RADIUS_INNER))
                .border_1()
                .border_color(transparent_black())
                .hover(move |s| s.bg(row_hover))
                .active(move |s| s.bg(active_press))
                .when(needs_tooltip, |el| {
                    el.tooltip(text_tooltip(display_name.clone()))
                })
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

                let pill_badge = |label: SharedString, bg: Hsla, fg: Hsla, shrink_ok: bool| {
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
                        .map(|c| SharedString::from(c.driver_name.clone()))
                        .unwrap_or_else(|| SharedString::new_static("DAC"));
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
                        .w(px(metrics.expanded_row_label_w))
                        .flex_shrink_0()
                        .pr(px(10.0))
                        .opacity(label_opacity)
                        .flex()
                        .flex_col()
                        .justify_center()
                        .gap(px(3.0))
                        .child(
                            div()
                                .min_w(px(0.0))
                                .text_size(px(FONT_BODY))
                                .line_height(px(LINE_BODY))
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

    let footer_row = |id: &'static str,
                      icon_el: AnyElement,
                      label: SharedString,
                      active: bool,
                      disabled: bool,
                      show_dot: bool| {
        let hover_bg = pal.bg_active_rail;
        let base_bg = if active {
            pal.bg_active_rail
        } else {
            transparent_black()
        };
        div()
            .id(id)
            .when(!disabled, |el| {
                el.cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .active(move |s| s.bg(active_press))
            })
            .when(disabled, |el| el.cursor_default())
            .w_full()
            .h(px(42.0))
            .rounded(px(RADIUS_INNER))
            .bg(base_bg)
            .border_1()
            .border_color(transparent_black())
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
                                .top(px(4.0))
                                .right(px(4.0))
                                .w(px(9.0))
                                .h(px(9.0))
                                .rounded(px(RADIUS_PILL))
                                .bg(pal.accent)
                                .border_1()
                                .border_color(dot_ring),
                        )
                    }),
            )
            .when(show_labels, |el| {
                el.child(
                    div()
                        .w(px(metrics.expanded_footer_label_w))
                        .flex_shrink_0()
                        .pr(px(12.0))
                        .opacity(label_opacity)
                        .text_size(px(FONT_SUB))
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
        refresh_icon_canvas(angle, 18.0, refresh_icon_color)
    } else {
        lucide_icon(IconName::RefreshCw, 18.0, refresh_icon_color)
    };
    let settings_active = !is_exiting && app.active_page == ActivePage::Settings;
    let settings_icon = lucide_icon(
        IconName::Settings,
        18.0,
        if settings_active {
            pal.text_primary
        } else {
            pal.text_secondary
        },
    );

    let active_dev_idx = if treat_as_device_page {
        visible
            .iter()
            .position(|d| app.selected_endpoint_id.as_deref() == Some(d.endpoint_id.as_str()))
    } else {
        None
    };
    let expanded_pill_bg = if pal.translucent {
        pal.bg_active_rail
    } else {
        pal.bg_surface
    };
    let active_pill_bg = lerp_hsla(pal.bg_active_rail, expanded_pill_bg, metrics.progress);
    let list_with_indicator = div()
        .relative()
        .w_full()
        .when_some(active_dev_idx, |el, idx| {
            let anim_idx = app.anim.sample_spring(
                "sidebar-dev-active-idx",
                idx as f32,
                SpringPreset::Snappy,
            );
            let pill_y = anim_idx * row_stride;
            el.child(
                div()
                    .absolute()
                    .left(px(0.0))
                    .right(px(0.0))
                    .top(px(pill_y))
                    .h(px(row_h))
                    .rounded(px(RADIUS_INNER))
                    .bg(active_pill_bg),
            )
        })
        .child(list_col);

    div()
        .w(px(anim_w))
        .h_full()
        .flex_shrink_0()
        .bg(pal.bg_chrome)
        .pt(px(12.0))
        .pb(px(12.0))
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            div()
                .mb(px(8.0))
                .pl(px(8.0))
                .pr(px(7.0))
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
                        .active(move |s| s.bg(active_press))
                        .flex()
                        .items_center()
                        .justify_center()
                        .tooltip(text_tooltip(if collapsed {
                            t(lang, "expandSidebar")
                        } else {
                            t(lang, "collapseSidebar")
                        }))
                        .on_click(cx.listener(|this, _, window, cx| {
                            let next = !this.sidebar_collapsed;
                            this.sidebar_collapsed = next;
                            this.update_settings_with(
                                |c| c.sidebar_collapsed_default = next,
                                window,
                                cx,
                            );
                        }))
                        .child(lucide_icon(IconName::PanelLeft, 18.0, pal.text_secondary)),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .pl(px(8.0))
                .pr(px(metrics.list_pr))
                .child(list_with_indicator)
                .overflow_y_smooth_scrollbar()
                .id("sidebar-device-scroll")
                .scrollbar_compact()
                .scrollbar_inset_y(px(4.0))
                .scrollbar_right(px(2.0)),
        )
        .child(
            div()
                .w_full()
                .mt(px(10.0))
                .pt(px(10.0))
                .pl(px(8.0))
                .pr(px(7.0))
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
                        app.busy,
                        false,
                    )
                    .when(collapsed, |el| {
                        el.tooltip(text_tooltip(t(lang, "refresh")))
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.busy {
                            this.refresh_devices(cx);
                        }
                    })),
                )
                .child(
                    footer_row(
                        "sidebar-settings-btn",
                        settings_icon,
                        t(lang, "settings"),
                        settings_active,
                        false,
                        has_update,
                    )
                    .when(collapsed, |el| {
                        el.tooltip(text_tooltip(t(lang, "settings")))
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.navigate_to(ActivePage::Settings, cx);
                    })),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{lerp_f32, sidebar_collapse_metrics, SIDEBAR_COLLAPSED_W, SIDEBAR_EXPANDED_W};

    #[test]
    fn sidebar_collapse_fades_labels_out_before_squishing_and_keeps_dot_disjoint() {
        let expanded = SIDEBAR_EXPANDED_W;
        let full = sidebar_collapse_metrics(expanded, expanded);
        assert!((full.label_opacity - 1.0).abs() < 1e-5);
        assert!((full.dot_opacity - 0.0).abs() < 1e-5);
        assert!((full.row_h - 58.0).abs() < 1e-5);
        assert!((full.expanded_row_label_w - 188.0).abs() < 1e-5);

        let closed = sidebar_collapse_metrics(SIDEBAR_COLLAPSED_W, expanded);
        assert!((closed.label_opacity - 0.0).abs() < 1e-5);
        assert!((closed.dot_opacity - 1.0).abs() < 1e-5);
        assert!((closed.row_h - 42.0).abs() < 1e-5);

        // Labels must vanish completely by mid-collapse (keeping row_h > 50px while visible)
        // and never overlap visually with the collapsed default-device dot.
        let mut prev_label = 1.0f32;
        for step in 0..=100 {
            let w = lerp_f32(expanded, SIDEBAR_COLLAPSED_W, step as f32 / 100.0);
            let m = sidebar_collapse_metrics(w, expanded);
            assert!(m.label_opacity <= prev_label + 1e-6);
            prev_label = m.label_opacity;
            if m.label_opacity > 0.01 {
                assert!(
                    m.row_h >= 50.0,
                    "row_h={} became too short while labels still visible at w={w}",
                    m.row_h
                );
                assert_eq!(m.dot_opacity, 0.0, "dot must not overlap labels at w={w}");
            }
        }
    }
}
