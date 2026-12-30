use super::*;

/// Compact mini segmented control matching `.peq-mini-seg`.
pub fn segmented_option(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    pal: &AppPalette,
) -> Stateful<Div> {
    segmented_option_ex(id, label, active, false, false, pal)
}

/// Compact mini segmented control with optional disabled/dimmed styling that
/// suppresses pointer cursor and hover/press feedback when disabled.
pub fn segmented_option_ex(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    disabled: bool,
    dim: bool,
    pal: &AppPalette,
) -> Stateful<Div> {
    let text_hover = pal.text_primary;
    let press_bg = pal.subtle_hover_bg();
    div()
        .id(id)
        .px(px(11.0))
        .py(px(5.0))
        .rounded(px(RADIUS_MINI))
        .bg(if active {
            pal.accent
        } else {
            transparent_black()
        })
        .when(!disabled, |el| {
            el.cursor_pointer()
                .hover(move |s| if active { s } else { s.text_color(text_hover) })
                .active(move |s| if active { s } else { s.bg(press_bg) })
        })
        .when(disabled, |el| el.cursor_default().when(dim, |d| d.opacity(0.42)))
        .text_color(if active {
            pal.accent_contrast
        } else {
            pal.text_secondary
        })
        .text_size(px(FONT_SUB))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(label.into())
}

pub fn segmented_container(pal: &AppPalette) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(RADIUS_CONTROL))
        .bg(pal.bg_surface)
        .border_1()
        .border_color(pal.border_subtle)
}

/// Exact `.segmented` with GPU-painted sliding pill thumb powered by GPUI 0.3.0 spring physics.
#[allow(clippy::too_many_arguments)]
pub fn animated_pill_segmented<F>(
    anim_key: &str,
    labels: &[(String, SharedString)],
    active_idx: usize,
    glass: bool,
    compact: bool,
    green_on_index1: bool,
    anim: &AnimState,
    pal: &AppPalette,
    on_select: F,
) -> Div
where
    F: Fn(usize, &mut Window, &mut App) + 'static,
{
    let count = labels.len().max(1);
    let clamped_idx = active_idx.min(count - 1);
    let slide = anim.sample_spring(anim_key, clamped_idx as f32, SpringPreset::Snappy);
    let thumb_color = if green_on_index1 {
        lerp_hsla(pal.accent, pal.led_green, slide.clamp(0.0, 1.0))
    } else {
        pal.accent
    };
    let track_bg = if glass {
        pal.glass_recessed
    } else {
        pal.bg_canvas
    };
    let track_border = if glass {
        pal.glass_border
    } else {
        pal.border_subtle
    };

    let thumb_canvas = canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let pad = 3.0_f32;
            let inner_w = (f32::from(bounds.size.width) - pad * 2.0).max(1.0);
            let inner_h = (f32::from(bounds.size.height) - pad * 2.0).max(1.0);
            let seg_w = inner_w / count as f32;
            let tx = f32::from(bounds.origin.x) + pad + slide * seg_w;
            let ty = f32::from(bounds.origin.y) + pad;
            let r = inner_h * 0.5;
            window.paint_quad(
                fill(
                    Bounds::new(point(px(tx), px(ty)), size(px(seg_w), px(inner_h))),
                    thumb_color,
                )
                .corner_radii(px(r)),
            );
        },
    )
    .size_full();

    let active_text_color = contrast_on_color(if green_on_index1 && clamped_idx == 1 {
        pal.led_green
    } else {
        pal.accent
    });
    let on_select = Rc::new(on_select);
    let mut row = div().relative().size_full().flex().items_stretch();
    let text_hover = pal.text_primary;
    let press_bg = pal.subtle_active_bg();
    for (idx, (id_str, label)) in labels.iter().enumerate() {
        let is_active = idx == clamped_idx;
        let cb = Rc::clone(&on_select);
        row = row.child(
            div()
                .id(SharedString::from(id_str.clone()))
                .cursor_pointer()
                .flex_1()
                .min_w(px(0.0))
                .h_full()
                .px(px(if compact { 6.0 } else { 10.0 }))
                .rounded(px(RADIUS_PILL))
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(if compact { FONT_CAPTION } else { FONT_SUB }))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if is_active {
                    active_text_color
                } else {
                    pal.text_secondary
                })
                .hover(move |s| {
                    if is_active {
                        s
                    } else {
                        s.text_color(text_hover)
                    }
                })
                .active(move |s| if is_active { s } else { s.bg(press_bg) })
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .on_click(move |_, window, cx| {
                    cb(idx, window, cx);
                })
                .child(div().min_w(px(0.0)).truncate().child(label.clone())),
        );
    }

    div()
        .relative()
        .h(px(CONTROL_HEIGHT))
        .p(px(3.0))
        .rounded(px(RADIUS_PILL))
        .bg(track_bg)
        .border_1()
        .border_color(track_border)
        .overflow_hidden()
        .child(div().absolute().inset_0().child(thumb_canvas))
        .child(row)
}

#[derive(Clone)]
struct SwitchDrag {
    key: String,
}

type ToggleChange = Rc<dyn Fn(&bool, &mut Window, &mut App)>;

impl Render for SwitchDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Exact `.af-switch` plump pill switch with click and knob-drag interaction.
pub fn animated_toggle_switch(
    id: &'static str,
    checked: bool,
    anim: &AnimState,
    pal: &AppPalette,
    on_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    toggle_switch(id, checked, anim, pal, Some(Rc::new(on_change)))
}

/// Non-interactive visual used for disabled settings.
pub fn animated_toggle_switch_visual(
    id: &'static str,
    checked: bool,
    anim: &AnimState,
    pal: &AppPalette,
) -> Stateful<Div> {
    toggle_switch(id, checked, anim, pal, None)
}

fn toggle_switch(
    id: &'static str,
    checked: bool,
    anim: &AnimState,
    pal: &AppPalette,
    on_change: Option<ToggleChange>,
) -> Stateful<Div> {
    let drag_progress = ACTIVE_SWITCH_DRAG.with(|slot| {
        slot.borrow()
            .as_ref()
            .filter(|(key, _)| key == id)
            .map(|(_, progress)| *progress)
    });
    let p = if let Some(progress) = drag_progress {
        anim.set_spring_position(id, progress, SpringPreset::Bouncy);
        progress
    } else {
        anim.sample_spring(id, if checked { 1.0 } else { 0.0 }, SpringPreset::Bouncy)
    };
    let track_bg = lerp_hsla(pal.bg_elevated_hover, pal.accent, p);
    let knob_bg = lerp_hsla(pal.text_secondary, pal.accent_contrast, p);
    let knob_left = 3.0 + p * 20.0;
    let drag_key = id.to_string();
    let move_key = drag_key.clone();
    let start_key = drag_key.clone();
    let knob = div()
        .id(SharedString::from(format!("{id}-knob")))
        .ml(px(knob_left))
        .w(px(20.0))
        .h(px(20.0))
        .rounded(px(RADIUS_PILL))
        .bg(knob_bg)
        .shadow(vec![gpui_kit::BoxShadow::new(
            px(0.0),
            px(0.0),
            rgba(0x00000033).into(),
        )
        .blur_radius(px(2.0))]);

    let is_interactive = on_change.is_some();
    let hover_bg = if checked {
        pal.accent_hover
    } else {
        pal.border_strong
    };
    let mut root = div()
        .id(id)
        .when(is_interactive, |el| {
            el.cursor_pointer().hover(move |s| s.bg(hover_bg))
        })
        .when(!is_interactive, |el| el.cursor_default())
        .relative()
        .w(px(46.0))
        .h(px(26.0))
        .rounded(px(RADIUS_PILL))
        .bg(track_bg)
        .flex_shrink_0()
        .child(div().absolute().inset_0().flex().items_center().child(knob));

    if let Some(callback) = on_change {
        let click_callback = Rc::clone(&callback);
        let key_callback = Rc::clone(&callback);
        let up_callback = Rc::clone(&callback);
        let up_out_callback = Rc::clone(&callback);
        let up_key = drag_key.clone();
        let up_out_key = drag_key.clone();

        root = root
            .tab_index(0)
            .on_key_down(move |ev, window, cx| {
                if matches!(ev.keystroke.key.as_str(), "space" | "enter") {
                    key_callback(&!checked, window, cx);
                    cx.stop_propagation();
                }
            })
            .on_mouse_down(MouseButton::Left, move |event, _, _| {
                ACTIVE_SWITCH_DRAG.with(|slot| {
                    slot.borrow_mut().take();
                });
                SWITCH_DRAG_START.with(|slot| {
                    *slot.borrow_mut() = Some((
                        start_key.clone(),
                        f32::from(event.position.x),
                        p.clamp(0.0, 1.0),
                    ));
                });
            })
            .on_drag(SwitchDrag { key: drag_key }, |drag, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| drag.clone())
            })
            .on_drag_move::<SwitchDrag>(move |event, _, cx| {
                if event.drag(cx).key != move_key {
                    return;
                }
                let Some((start_x, start_progress)) = SWITCH_DRAG_START.with(|slot| {
                    slot.borrow()
                        .as_ref()
                        .filter(|(key, _, _)| key == &move_key)
                        .map(|(_, x, progress)| (*x, *progress))
                }) else {
                    return;
                };
                let delta = (f32::from(event.event.position.x) - start_x) / 20.0;
                let progress = (start_progress + delta).clamp(0.0, 1.0);
                ACTIVE_SWITCH_DRAG.with(|slot| {
                    *slot.borrow_mut() = Some((move_key.clone(), progress));
                });
                cx.refresh_windows();
            })
            .on_click(move |_, window, cx| {
                click_callback(&!checked, window, cx);
            })
            .on_mouse_up(MouseButton::Left, move |_, window, cx| {
                finish_switch_drag(&up_key, checked, &up_callback, window, cx);
            })
            .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
                finish_switch_drag(&up_out_key, checked, &up_out_callback, window, cx);
            });
    }

    root
}

fn finish_switch_drag(
    key: &str,
    checked: bool,
    callback: &ToggleChange,
    window: &mut Window,
    cx: &mut App,
) {
    let progress = ACTIVE_SWITCH_DRAG.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot
            .as_ref()
            .is_some_and(|(active_key, _)| active_key == key)
        {
            slot.take().map(|(_, progress)| progress)
        } else {
            None
        }
    });
    SWITCH_DRAG_START.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot
            .as_ref()
            .is_some_and(|(start_key, _, _)| start_key == key)
        {
            slot.take();
        }
    });
    let Some(progress) = progress else {
        return;
    };

    let next = progress >= 0.5;
    if next != checked {
        callback(&next, window, cx);
    }
    cx.refresh_windows();
}

const CHECKBOX_IN_MS: f32 = 175.0;
const CHECKBOX_OUT_MS: f32 = 150.0;
const CHECKBOX_MIN_MS: f32 = 36.0;

struct CheckboxTrackCell(Rc<RefCell<crate::anim::BoolTrack>>);

/// Paints a crisp GPU-stroked checkmark that draws smoothly from left to right
/// as `progress` advances `0.0 -> 1.0`.
pub fn paint_animated_checkmark(
    bounds: Bounds<Pixels>,
    progress: f32,
    size_px: f32,
    color: Hsla,
    window: &mut Window,
) {
    let p = progress.clamp(0.0, 1.0);
    if p <= 0.02 {
        return;
    }
    let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
    let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;
    let s = size_px / 24.0;

    // Lucide Check silhouette centered inside the control
    let p0 = (-7.5_f32 * s, 0.3_f32 * s);
    let p1 = (-2.2_f32 * s, 5.6_f32 * s);
    let p2 = (8.0_f32 * s, -4.9_f32 * s);

    let len1 = ((p1.0 - p0.0).hypot(p1.1 - p0.1)).max(0.001);
    let len2 = ((p2.0 - p1.0).hypot(p2.1 - p1.1)).max(0.001);
    let total = len1 + len2;
    let drawn = p * total;

    let pt = |x: f32, y: f32| point(px(cx + x), px(cy + y));
    let stroke_w = (size_px * 0.165).clamp(1.75, 2.25);
    let mut pb = PathBuilder::stroke(px(stroke_w));
    pb.move_to(pt(p0.0, p0.1));
    if drawn <= len1 {
        let u = drawn / len1;
        pb.line_to(pt(p0.0 + (p1.0 - p0.0) * u, p0.1 + (p1.1 - p0.1) * u));
    } else {
        let u = ((drawn - len1) / len2).clamp(0.0, 1.0);
        pb.line_to(pt(p1.0, p1.1));
        pb.line_to(pt(p1.0 + (p2.0 - p1.0) * u, p1.1 + (p2.1 - p1.1) * u));
    }
    let alpha = ((p - 0.02) / 0.25).clamp(0.0, 1.0);
    if let Ok(path) = pb.build() {
        window.paint_path(path, color.opacity(alpha));
    }
}

/// Standalone animated checkmark canvas (e.g. for accent color swatches).
pub fn animated_checkmark_canvas(progress: f32, size_px: f32, color: Hsla) -> AnyElement {
    canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            paint_animated_checkmark(bounds, progress, size_px, color, window);
        },
    )
    .size_full()
    .into_any_element()
}

#[derive(IntoElement)]
struct AnimatedCheckVisual {
    key: ElementId,
    checked: bool,
    accent: Hsla,
    border_off: Hsla,
    check_color: Hsla,
}

impl RenderOnce for AnimatedCheckVisual {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let track = window
            .use_keyed_state((self.key, "af-chk-fx"), cx, |_, _| {
                CheckboxTrackCell(Rc::new(RefCell::new(crate::anim::BoolTrack::settled(
                    self.checked,
                    CHECKBOX_IN_MS,
                    CHECKBOX_OUT_MS,
                    CHECKBOX_MIN_MS,
                ))))
            })
            .read(cx)
            .0
            .clone();
        let checked = self.checked;
        let accent = self.accent;
        let border_off = self.border_off;
        let check_color = self.check_color;

        canvas(
            |bounds, _, _| bounds,
            move |bounds, _, window, cx| {
                let now = std::time::Instant::now();
                let reduce_motion = cx.reduce_motion();
                let (t, animating) = {
                    let mut tr = track.borrow_mut();
                    tr.retarget(checked, now, reduce_motion);
                    (tr.value_at(now), tr.is_animating(now))
                };

                // Box fill & border smoothly cross-fade between empty and accent
                let fill_t = crate::anim::ease_out_cubic((t / 0.72).min(1.0));
                let border_col = lerp_hsla(border_off, accent, fill_t);
                window.paint_quad(PaintQuad {
                    bounds,
                    corner_radii: Corners::all(px(RADIUS_CHECK)),
                    background: accent.opacity(fill_t).into(),
                    border_widths: Edges::all(px(1.0)),
                    border_color: border_col,
                    border_style: BorderStyle::Solid,
                });

                // Checkmark stroke draws smoothly in on check and retracts on uncheck
                let stroke_t = ((t - 0.14) / 0.86).clamp(0.0, 1.0);
                paint_animated_checkmark(bounds, stroke_t, 12.5, check_color, window);

                if animating {
                    window.request_animation_frame_clean();
                }
            },
        )
        .size_full()
    }
}

/// Exact `.af-checkbox` (20x20px, radius 6px, 1px border, animated checkmark).
pub fn check_box(id: impl Into<ElementId>, checked: bool, pal: &AppPalette) -> Stateful<Div> {
    let el_id: ElementId = id.into();
    let hover_bg = pal.bg_elevated_hover;
    div()
        .id(el_id.clone())
        .relative()
        .cursor_pointer()
        .flex_shrink_0()
        .w(px(20.0))
        .h(px(20.0))
        .rounded(px(RADIUS_CHECK))
        .bg(pal.bg_canvas)
        .hover(move |s| s.bg(hover_bg))
        .active(|s| s.opacity(0.84))
        .child(AnimatedCheckVisual {
            key: el_id,
            checked,
            accent: pal.accent,
            border_off: pal.border_strong,
            check_color: pal.accent_contrast,
        })
}

/// Exact `.af-slider` (height 28px, track 7px, thumb 17px white circle with 2px accent border).
#[derive(Clone)]
struct SliderDrag {
    key: String,
}

impl Render for SliderDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[allow(clippy::too_many_arguments)]
pub fn interactive_slider(
    id: impl Into<ElementId>,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
    safe_cap_norm: Option<f32>,
    pal: &AppPalette,
    on_change: impl Fn(f32, &mut Window, &mut App) + 'static,
) -> AnyElement {
    interactive_slider_opts(
        id,
        value,
        min,
        max,
        step,
        safe_cap_norm,
        false,
        false,
        pal,
        on_change,
    )
}

/// Slider with balance tick-marks behind the track (`.immersive-balance-slider-track`).
#[allow(clippy::too_many_arguments)]
pub fn interactive_slider_with_ticks(
    id: impl Into<ElementId>,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
    pal: &AppPalette,
    on_change: impl Fn(f32, &mut Window, &mut App) + 'static,
) -> AnyElement {
    interactive_slider_opts(id, value, min, max, step, None, true, false, pal, on_change)
}

/// Slider with optional disabled state and mouse-up commit callback (for Windows volume chime).
#[allow(clippy::too_many_arguments)]
pub fn interactive_slider_opts(
    id: impl Into<ElementId>,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
    safe_cap_norm: Option<f32>,
    show_ticks: bool,
    disabled: bool,
    pal: &AppPalette,
    on_change: impl Fn(f32, &mut Window, &mut App) + 'static,
) -> AnyElement {
    interactive_slider_full(
        id,
        value,
        min,
        max,
        step,
        safe_cap_norm,
        show_ticks,
        disabled,
        pal,
        on_change,
        None::<fn(f32, &mut Window, &mut App)>,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn interactive_slider_full(
    id: impl Into<ElementId>,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
    safe_cap_norm: Option<f32>,
    show_ticks: bool,
    disabled: bool,
    pal: &AppPalette,
    on_change: impl Fn(f32, &mut Window, &mut App) + 'static,
    on_commit: Option<impl Fn(f32, &mut Window, &mut App) + 'static>,
) -> AnyElement {
    let safe_value = if value.is_finite() { value } else { min };
    let norm = if max > min {
        ((safe_value - min) / (max - min)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let on_change = Rc::new(on_change);
    let on_commit = on_commit.map(Rc::new);
    let bounds_cell = Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
    let last_val = Rc::new(std::cell::Cell::new(safe_value));

    let track_bg = pal.bg_elevated_hover;
    let fill_color = if disabled { pal.text_muted } else { pal.accent };
    let thumb_bg: Hsla = if disabled {
        pal.bg_elevated
    } else {
        rgb(0xffffff).into()
    };
    let thumb_border = fill_color;
    let tick_color = pal.border_strong.opacity(0.55);
    let warn_color = pal.warn;
    let bounds_paint = Rc::clone(&bounds_cell);

    let bar = canvas(
        move |bounds, _, _| {
            bounds_paint.set(bounds);
            bounds
        },
        move |bounds, _, window, _| {
            let cy = bounds.origin.y + bounds.size.height * 0.5;
            let track_h = px(7.0);
            let track_y = cy - track_h * 0.5;
            let thumb_r_f = 8.5_f32;
            let thumb_r = px(thumb_r_f);
            let ox = f32::from(bounds.origin.x);
            let total_w = f32::from(bounds.size.width).max(thumb_r_f * 2.0);
            let usable_w = (total_w - thumb_r_f * 2.0).max(1.0);
            let thumb_cx = ox + thumb_r_f + usable_w * norm;

            if show_ticks {
                for i in 0..=10 {
                    let tx = ox + thumb_r_f + usable_w * (i as f32 / 10.0);
                    let tick_b = Bounds::new(point(px(tx), cy - px(5.0)), size(px(1.0), px(10.0)));
                    window.paint_quad(fill(tick_b, tick_color));
                }
            }

            let track_bounds = Bounds::new(
                point(bounds.origin.x, track_y),
                size(bounds.size.width, track_h),
            );
            window.paint_quad(fill(track_bounds, track_bg).corner_radii(px(3.5)));

            let fill_w = (thumb_cx - ox).clamp(0.0, total_w);
            if fill_w > 1.0 && norm > 0.001 {
                let fill_bounds =
                    Bounds::new(point(bounds.origin.x, track_y), size(px(fill_w), track_h));
                window.paint_quad(fill(fill_bounds, fill_color).corner_radii(px(3.5)));
            }

            if let Some(cap) = safe_cap_norm {
                let cap_x = ox + thumb_r_f + usable_w * cap.clamp(0.0, 1.0);
                let marker = Bounds::new(
                    point(px(cap_x - 1.0), cy - px(6.0)),
                    size(px(2.0), px(12.0)),
                );
                window.paint_quad(fill(marker, warn_color).corner_radii(px(1.0)));
            }

            // 17px thumb with 2px accent border centered directly on `thumb_cx` (zero deadzone)
            let thumb_bounds = Bounds::new(
                point(px(thumb_cx - thumb_r_f), cy - thumb_r),
                size(thumb_r * 2.0, thumb_r * 2.0),
            );
            window.paint_quad(quad(
                thumb_bounds,
                thumb_r,
                thumb_bg,
                px(2.0),
                thumb_border,
                BorderStyle::Solid,
            ));
        },
    )
    .w_full()
    .h(px(28.0));

    let b_down = Rc::clone(&bounds_cell);
    let cb_down = Rc::clone(&on_change);
    let element_id: ElementId = id.into();
    let drag_key = element_id.to_string();
    let key_down = drag_key.clone();
    let bounds_drag = Rc::clone(&bounds_cell);
    let change_drag = Rc::clone(&on_change);
    let drag_identity = drag_key.clone();
    let last_key = Rc::clone(&last_val);
    let change_key = Rc::clone(&on_change);
    let key_up = drag_key.clone();
    let cb_up = on_commit.clone();
    let key_up_out = drag_key.clone();
    let cb_up_out = on_commit.clone();
    let cb_key = on_commit;

    let mut root = div().id(element_id).w_full().h(px(28.0));
    if disabled {
        root = root.opacity(0.45).cursor_default();
    } else {
        root = root
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                cx.stop_propagation();
                let v = slider_value_at(ev.position, b_down.get(), min, max, step);
                ACTIVE_SLIDER_DRAG.with(|slot| *slot.borrow_mut() = Some((key_down.clone(), v)));
                cb_down(v, window, cx);
            })
            .on_drag(SliderDrag { key: drag_key }, |drag, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| drag.clone())
            })
            .on_drag_move::<SliderDrag>(move |ev, window, cx| {
                if ev.drag(cx).key != drag_identity {
                    return;
                }
                let v = slider_value_at(ev.event.position, bounds_drag.get(), min, max, step);
                ACTIVE_SLIDER_DRAG
                    .with(|slot| *slot.borrow_mut() = Some((drag_identity.clone(), v)));
                change_drag(v, window, cx);
            })
            .tab_index(0)
            .on_key_down(move |ev, window, cx| {
                let page_step = ((max - min) / 20.0).max(step.abs());
                let delta = match ev.keystroke.key.as_str() {
                    "left" | "down" => -step,
                    "right" | "up" => step,
                    "pageup" => page_step,
                    "pagedown" => -page_step,
                    "home" | "end" => 0.0,
                    _ => return,
                };
                let v = match ev.keystroke.key.as_str() {
                    "home" => min,
                    "end" => max,
                    _ => {
                        let raw = last_key.get() + delta;
                        let stepped = if step > 0.0 {
                            ((raw - min) / step).round() * step + min
                        } else {
                            raw
                        };
                        stepped.clamp(min, max)
                    }
                };
                last_key.set(v);
                change_key(v, window, cx);
                if let Some(commit) = &cb_key {
                    commit(v, window, cx);
                }
                cx.stop_propagation();
            })
            .on_mouse_up(MouseButton::Left, move |_, window, cx| {
                finish_slider_drag(&key_up, cb_up.as_deref(), window, cx);
            })
            .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
                finish_slider_drag(&key_up_out, cb_up_out.as_deref(), window, cx);
            });
    }
    root.child(bar).into_any_element()
}

fn finish_slider_drag<F: Fn(f32, &mut Window, &mut App)>(
    key: &str,
    on_commit: Option<&F>,
    window: &mut Window,
    cx: &mut App,
) {
    let committed = ACTIVE_SLIDER_DRAG.with(|slot| {
        let mut guard = slot.borrow_mut();
        if guard.as_ref().is_some_and(|(k, _)| k == key) {
            guard.take().map(|(_, v)| v)
        } else {
            None
        }
    });
    if let (Some(v), Some(commit)) = (committed, on_commit) {
        commit(v, window, cx);
    }
}

fn slider_value_at(
    pos: Point<Pixels>,
    bounds: Bounds<Pixels>,
    min: f32,
    max: f32,
    step: f32,
) -> f32 {
    let thumb_r = 8.5_f32;
    let usable_w = (f32::from(bounds.size.width) - thumb_r * 2.0).max(1.0);
    let rel = ((f32::from(pos.x) - (f32::from(bounds.origin.x) + thumb_r)) / usable_w)
        .clamp(0.0, 1.0);
    let raw = min + rel * (max - min);
    let stepped = if step > 0.0 {
        ((raw - min) / step).round() * step + min
    } else {
        raw
    };
    stepped.clamp(min, max)
}

