use std::f32::consts::{PI, TAU};

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::*;

use crate::anim::SpringPreset;
use crate::app::AudioFlowApp;
use crate::i18n::t;
use crate::platform::dwm;
use crate::theme::AppPalette;
use crate::views::widgets::text_tooltip;

/// Animated vector pushpin: tilts upright and smoothly fills solid when `pin_t` springs `0 -> 1`.
fn pin_icon_canvas(pin_t: f32, size_px: f32, color: Hsla) -> AnyElement {
    let fill_alpha = pin_t.clamp(0.0, 1.0);
    // Unpinned: 38° classic diagonal Lucide angle; Pinned: upright 0° with slight press-in nudge
    let angle = (1.0 - pin_t) * (38.0_f32.to_radians());
    let press_y = fill_alpha * 0.7;

    canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
            let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5 + press_y;
            let s = size_px / 24.0;
            let stroke_w = (size_px * 0.105).clamp(1.35, 1.85);
            let (sin_a, cos_a) = angle.sin_cos();
            let xf = |x: f32, y: f32| {
                let lx = x * s;
                let ly = y * s;
                point(
                    px(cx + lx * cos_a - ly * sin_a),
                    px(cy + lx * sin_a + ly * cos_a),
                )
            };

            // Pushpin head + flared base silhouette
            let body_pts = [
                (-3.6_f32, -8.4_f32),
                (3.6, -8.4),
                (2.7, -2.2),
                (6.0, 1.6),
                (-6.0, 1.6),
                (-2.7, -2.2),
            ];

            if fill_alpha > 0.02 {
                let mut fill_pb = PathBuilder::fill();
                fill_pb.move_to(xf(body_pts[0].0, body_pts[0].1));
                for &(x, y) in &body_pts[1..] {
                    fill_pb.line_to(xf(x, y));
                }
                fill_pb.close();
                if let Ok(path) = fill_pb.build() {
                    window.paint_path(path, color.opacity(fill_alpha));
                }
            }

            let mut outline = PathBuilder::stroke(px(stroke_w));
            outline.move_to(xf(body_pts[0].0, body_pts[0].1));
            for &(x, y) in &body_pts[1..] {
                outline.line_to(xf(x, y));
            }
            outline.close();
            if let Ok(path) = outline.build() {
                window.paint_path(path, color);
            }

            // Needle below base
            let mut needle = PathBuilder::stroke(px(stroke_w));
            needle.move_to(xf(0.0, 1.6));
            needle.line_to(xf(0.0, 9.2));
            if let Ok(path) = needle.build() {
                window.paint_path(path, color);
            }
        },
    )
    .w(px(size_px))
    .h(px(size_px))
    .into_any_element()
}

/// Animated vector Sun (`sun_t = 1`) ↔ Moon (`sun_t = 0`) with spring rotation & radial morph.
fn theme_icon_canvas(sun_t: f32, size_px: f32, color: Hsla) -> AnyElement {
    let t = sun_t.clamp(0.0, 1.0);
    // Sun settles upright at `sun_t = 1.0`; Moon settles upright at `sun_t = 0.0`.
    let sun_rot = (1.0 - sun_t) * (-0.75_f32);
    let moon_rot = sun_t * 0.75_f32;

    canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
            let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;
            let s = size_px / 24.0;
            let stroke_w = (size_px * 0.102).clamp(1.35, 1.85);

            // Sun (visible when switching to Light from Dark, `t -> 1`)
            if t > 0.02 {
                let sun_col = color.opacity(t);
                let scale = 0.65 + 0.35 * t;
                let r = 4.1 * s * scale;
                let steps = 24usize;
                let mut ring = PathBuilder::stroke(px(stroke_w));
                for i in 0..=steps {
                    let a = (i as f32 / steps as f32) * TAU;
                    let pt = point(px(cx + r * a.cos()), px(cy + r * a.sin()));
                    if i == 0 {
                        ring.move_to(pt);
                    } else {
                        ring.line_to(pt);
                    }
                }
                if let Ok(path) = ring.build() {
                    window.paint_path(path, sun_col);
                }

                let ray_in = 6.7 * s * scale;
                let ray_out = (6.7 + 2.5 * t) * s * scale;
                for i in 0..8 {
                    let a = sun_rot + (i as f32) * (TAU / 8.0);
                    let mut ray = PathBuilder::stroke(px(stroke_w));
                    ray.move_to(point(px(cx + ray_in * a.cos()), px(cy + ray_in * a.sin())));
                    ray.line_to(point(
                        px(cx + ray_out * a.cos()),
                        px(cy + ray_out * a.sin()),
                    ));
                    if let Ok(path) = ray.build() {
                        window.paint_path(path, sun_col);
                    }
                }
            }

            // Upright Moon crescent (visible when switching to Dark from Light, `1 - t -> 1`)
            let moon_alpha = 1.0 - t;
            if moon_alpha > 0.02 {
                let moon_col = color.opacity(moon_alpha);
                let scale = 0.65 + 0.35 * moon_alpha;
                let r = 7.4 * s * scale;
                let (sin_r, cos_r) = moon_rot.sin_cos();
                let xf = |x: f32, y: f32| {
                    point(
                        px(cx + x * cos_r - y * sin_r),
                        px(cy + x * sin_r + y * cos_r),
                    )
                };

                // Symmetric upright crescent facing upper-right (matching Lucide Moon)
                let outer_start = 0.22_f32;
                let outer_end = PI * 1.43;
                let outer_steps = 20usize;
                let mut crescent = PathBuilder::stroke(px(stroke_w));
                for i in 0..=outer_steps {
                    let a = outer_start + (outer_end - outer_start) * (i as f32 / outer_steps as f32);
                    let pt = xf(r * a.cos(), r * a.sin());
                    if i == 0 {
                        crescent.move_to(pt);
                    } else {
                        crescent.line_to(pt);
                    }
                }

                // Concave inner arc connecting outer_end back to outer_start
                let p_end = (r * outer_end.cos(), r * outer_end.sin());
                let p_start = (r * outer_start.cos(), r * outer_start.sin());
                let bite_cx = r * 0.52;
                let bite_cy = -r * 0.52;
                let bite_r = ((p_end.0 - bite_cx).hypot(p_end.1 - bite_cy)
                    + (p_start.0 - bite_cx).hypot(p_start.1 - bite_cy))
                    * 0.5;
                let a_end = (p_end.1 - bite_cy).atan2(p_end.0 - bite_cx);
                let mut a_start = (p_start.1 - bite_cy).atan2(p_start.0 - bite_cx);
                if a_start > a_end {
                    a_start -= TAU;
                }
                let inner_steps = 14usize;
                for i in 1..=inner_steps {
                    let a = a_end + (a_start - a_end) * (i as f32 / inner_steps as f32);
                    crescent.line_to(xf(bite_cx + bite_r * a.cos(), bite_cy + bite_r * a.sin()));
                }
                crescent.close();
                if let Ok(path) = crescent.build() {
                    window.paint_path(path, moon_col);
                }
            }
        },
    )
    .w(px(size_px))
    .h(px(size_px))
    .into_any_element()
}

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

    let sun_t = app
        .anim
        .sample_spring("titlebar-theme", if is_dark { 1.0 } else { 0.0 }, SpringPreset::Snappy);
    let pin_t = app.anim.sample_spring(
        "titlebar-pin",
        if app.pinned_on_top { 1.0 } else { 0.0 },
        SpringPreset::Bouncy,
    );

    // Unified 46x36 button strip matching native Windows titlebar buttons
    let tool_btn = |id: &'static str, icon_el: AnyElement| {
        div()
            .id(id)
            .cursor_pointer()
            .w(px(46.0))
            .h(px(36.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(transparent_black())
            .hover(move |s| s.bg(hover_bg))
            .active(move |s| s.bg(active_bg))
            .child(icon_el)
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
        // Right unified 5-button strip (strictly outside Drag)
        .child(
            div()
                .flex()
                .items_center()
                .h_full()
                .flex_shrink_0()
                .child(
                    tool_btn(
                        "quick-theme",
                        theme_icon_canvas(sun_t, 16.0, pal.text_primary),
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
                    tool_btn("quick-pin", pin_icon_canvas(pin_t, 15.5, pal.text_primary))
                        .tooltip(text_tooltip(pin_tip))
                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            let pinned = !this.pinned_on_top;
                            this.pinned_on_top = pinned;
                            if let Some(hwnd) = dwm::window_hwnd_raw(window) {
                                dwm::set_always_on_top(hwnd, pinned);
                            }
                            this.update_settings_with(
                                |settings| settings.start_always_on_top = pinned,
                                window,
                                cx,
                            );
                            let msg = if pinned {
                                t(this.lang(), "pinWindow")
                            } else {
                                t(this.lang(), "unpinWindow")
                            };
                            this.notify(msg, false, cx);
                            cx.notify();
                        })),
                )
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
        )
        .into_any_element()
}
