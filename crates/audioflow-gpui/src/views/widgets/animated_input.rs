//! Animated text input & textarea wrappers with smooth focus border transitions
//! (appear & disappear) and a blinking, critically-damped gliding text caret.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{Input, InputState, PrepaintCaretGeometry, Textarea, TextareaState};
use gpui_kit::*;

use crate::anim::BoolTrack;
use crate::theme::{AppPalette, RADIUS_CONTROL};

const FOCUS_IN_MS: f32 = 165.0;
const FOCUS_OUT_MS: f32 = 205.0;
const FOCUS_MIN_MS: f32 = 36.0;

/// Critically-damped spring (`zeta ≈ 1.0`, zero overshoot, ~60 ms crisp glide)
/// that preserves velocity across rapid keystrokes and arrow-key holds.
const CARET_SPRING: SpringConfig = SpringConfig::new(4000.0, 126.49, 1.0);
const CARET_SETTLE_EPS: f32 = 0.1;
const CARET_WIDTH_PX: f32 = 1.6;

/// Smooth blinking rhythm (~1.06 s period, slight visible bias):
/// 500 ms solid on -> 120 ms smooth fade out -> 320 ms off -> 120 ms smooth fade in.
const BLINK_HOLD_ON_MS: u64 = 500;
const BLINK_FADE_MS: u64 = 120;
const BLINK_HOLD_OFF_MS: u64 = 320;
const BLINK_CYCLE_MS: u64 = BLINK_HOLD_ON_MS + BLINK_FADE_MS + BLINK_HOLD_OFF_MS + BLINK_FADE_MS;
/// Step blink half-period when `reduce_motion` is enabled.
const BLINK_REDUCED_HALF_MS: u64 = 530;
/// Hand off to next vsync frame instead of spawning a sub-frame timer.
const BLINK_FRAME_HANDOFF_MS: u64 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlinkSchedule {
    NextFrame,
    WakeAt(Instant),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct BlinkSample {
    alpha: f32,
    schedule: BlinkSchedule,
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn sample_blink(origin: Instant, now: Instant, reduce_motion: bool) -> BlinkSample {
    let elapsed_ns = now.saturating_duration_since(origin).as_nanos();
    if reduce_motion {
        let half_ns = u128::from(BLINK_REDUCED_HALF_MS) * 1_000_000;
        let cycle_ns = half_ns * 2;
        let cycle_idx = elapsed_ns / cycle_ns;
        let phase_ns = elapsed_ns % cycle_ns;
        let cycle_start = origin + Duration::from_nanos((cycle_idx * cycle_ns) as u64);
        if phase_ns < half_ns {
            let next_edge = cycle_start + Duration::from_millis(BLINK_REDUCED_HALF_MS);
            return BlinkSample {
                alpha: 1.0,
                schedule: BlinkSchedule::WakeAt(next_edge),
            };
        }
        let next_edge = cycle_start + Duration::from_millis(BLINK_REDUCED_HALF_MS * 2);
        return BlinkSample {
            alpha: 0.0,
            schedule: BlinkSchedule::WakeAt(next_edge),
        };
    }

    let cycle_ns = u128::from(BLINK_CYCLE_MS) * 1_000_000;
    let cycle_idx = elapsed_ns / cycle_ns;
    let phase_ns = elapsed_ns % cycle_ns;
    let phase_ms = (phase_ns as f64) / 1_000_000.0;
    let cycle_start = origin + Duration::from_nanos((cycle_idx * cycle_ns) as u64);

    let hold_on_end = BLINK_HOLD_ON_MS as f64;
    let fade_out_end = (BLINK_HOLD_ON_MS + BLINK_FADE_MS) as f64;
    let hold_off_end = (BLINK_HOLD_ON_MS + BLINK_FADE_MS + BLINK_HOLD_OFF_MS) as f64;
    let fade_ms = BLINK_FADE_MS as f64;

    if phase_ms < hold_on_end {
        let rem_ms = hold_on_end - phase_ms;
        let schedule = if rem_ms <= BLINK_FRAME_HANDOFF_MS as f64 {
            BlinkSchedule::NextFrame
        } else {
            BlinkSchedule::WakeAt(cycle_start + Duration::from_millis(BLINK_HOLD_ON_MS))
        };
        BlinkSample {
            alpha: 1.0,
            schedule,
        }
    } else if phase_ms < fade_out_end {
        let t = ((phase_ms - hold_on_end) / fade_ms) as f32;
        BlinkSample {
            alpha: 1.0 - smoothstep(t),
            schedule: BlinkSchedule::NextFrame,
        }
    } else if phase_ms < hold_off_end {
        let rem_ms = hold_off_end - phase_ms;
        let schedule = if rem_ms <= BLINK_FRAME_HANDOFF_MS as f64 {
            BlinkSchedule::NextFrame
        } else {
            BlinkSchedule::WakeAt(
                cycle_start + Duration::from_millis(BLINK_HOLD_ON_MS + BLINK_FADE_MS + BLINK_HOLD_OFF_MS),
            )
        };
        BlinkSample {
            alpha: 0.0,
            schedule,
        }
    } else {
        let t = ((phase_ms - hold_off_end) / fade_ms) as f32;
        BlinkSample {
            alpha: smoothstep(t),
            schedule: BlinkSchedule::NextFrame,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct CaretSpring {
    x: SpringState,
    y: SpringState,
    target_x: f32,
    target_y: f32,
    last_tick: Instant,
    initialized: bool,
    moving: bool,
}

impl CaretSpring {
    fn new(now: Instant) -> Self {
        Self {
            x: SpringState::default(),
            y: SpringState::default(),
            target_x: 0.0,
            target_y: 0.0,
            last_tick: now,
            initialized: false,
            moving: false,
        }
    }

    fn snap(&mut self, x: f32, y: f32, now: Instant) {
        self.x = SpringState {
            position: x,
            velocity: 0.0,
        };
        self.y = SpringState {
            position: y,
            velocity: 0.0,
        };
        self.target_x = x;
        self.target_y = y;
        self.last_tick = now;
        self.initialized = true;
        self.moving = false;
    }

    /// Updates target and advances the 2D spring. Returns `true` while gliding.
    fn step(
        &mut self,
        target_x: f32,
        target_y: f32,
        now: Instant,
        snap_immediately: bool,
    ) -> bool {
        if !self.initialized || snap_immediately {
            self.snap(target_x, target_y, now);
            return false;
        }
        let target_moved = (target_x - self.target_x).abs() > 0.15
            || (target_y - self.target_y).abs() > 0.15;
        if target_moved {
            self.target_x = target_x;
            self.target_y = target_y;
            if !self.moving {
                // Start cleanly from rest without consuming stale idle time as a
                // large initial dt leap on frame 0.
                self.moving = true;
                self.last_tick = now;
                return true;
            }
        }
        if !self.moving {
            self.last_tick = now;
            return false;
        }
        let dt = now
            .saturating_duration_since(self.last_tick)
            .as_secs_f32()
            .clamp(0.0, 0.033);
        self.last_tick = now;
        if dt > 0.0 {
            self.x = CARET_SPRING.step(self.x, self.target_x, dt);
            self.y = CARET_SPRING.step(self.y, self.target_y, dt);
        }
        let x_settled = CARET_SPRING.is_settled(self.x, self.target_x, CARET_SETTLE_EPS);
        let y_settled = CARET_SPRING.is_settled(self.y, self.target_y, CARET_SETTLE_EPS);
        if x_settled {
            self.x = SpringState {
                position: self.target_x,
                velocity: 0.0,
            };
        }
        if y_settled {
            self.y = SpringState {
                position: self.target_y,
                velocity: 0.0,
            };
        }
        self.moving = !(x_settled && y_settled);
        self.moving
    }
}

struct InputFxState {
    focus: BoolTrack,
    caret: CaretSpring,
    was_focused: bool,
    blink_origin: Instant,
    blink_wake_at: Option<Instant>,
    blink_wake_task: Option<Task<()>>,
}

impl Default for InputFxState {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            focus: BoolTrack::settled(false, FOCUS_IN_MS, FOCUS_OUT_MS, FOCUS_MIN_MS),
            caret: CaretSpring::new(now),
            was_focused: false,
            blink_origin: now,
            blink_wake_at: None,
            blink_wake_task: None,
        }
    }
}

#[derive(Default)]
struct InputFxCell(Rc<RefCell<InputFxState>>);

struct CaretSnapshot {
    is_focused: bool,
    geom: Option<PrepaintCaretGeometry>,
}

#[allow(clippy::too_many_arguments)]
fn paint_input_fx(
    frame_bounds: Bounds<Pixels>,
    snapshot: CaretSnapshot,
    fx_cell: &Rc<RefCell<InputFxState>>,
    accent: Hsla,
    caret_color: Hsla,
    radius: Pixels,
    show_focus_border: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let now = Instant::now();
    let reduce_motion = cx.reduce_motion();
    let window_active = window.is_window_active();
    let is_focused = snapshot.is_focused;

    let mut need_frame = false;
    let mut wake_at_needed: Option<Instant> = None;
    let focus_t: f32;
    let mut caret_draw: Option<(Bounds<Pixels>, Bounds<Pixels>, bool, f32)> = None;

    {
        let mut fx = fx_cell.borrow_mut();

        // 1. Focus border fade-in / fade-out transition
        fx.focus.retarget(is_focused, now, reduce_motion);
        focus_t = fx.focus.value_at(now);
        if fx.focus.is_animating(now) {
            need_frame = true;
        }

        // 2. Smoothly gliding & blinking caret while focused and window is active
        let show_caret = is_focused && window_active;
        if show_caret {
            let just_focused = !fx.was_focused;
            fx.was_focused = true;

            if let Some(geom) = snapshot.geom {
                let input_bounds = geom.input_bounds();
                let cursor_bounds = geom.cursor_bounds();
                let target_rel_x = f32::from(cursor_bounds.origin.x - input_bounds.origin.x);
                let target_rel_y = f32::from(cursor_bounds.origin.y - input_bounds.origin.y);
                let target_changed = fx.caret.initialized
                    && ((target_rel_x - fx.caret.target_x).abs() > 0.15
                        || (target_rel_y - fx.caret.target_y).abs() > 0.15);
                let snap_now = just_focused || reduce_motion;

                let caret_moving = fx.caret.step(target_rel_x, target_rel_y, now, snap_now);
                let blink_alpha = if just_focused || target_changed || caret_moving {
                    fx.blink_origin = now;
                    fx.blink_wake_at = None;
                    fx.blink_wake_task = None;
                    if caret_moving {
                        need_frame = true;
                    } else {
                        let sample = sample_blink(fx.blink_origin, now, reduce_motion);
                        match sample.schedule {
                            BlinkSchedule::NextFrame => need_frame = true,
                            BlinkSchedule::WakeAt(deadline) => wake_at_needed = Some(deadline),
                        }
                    }
                    1.0
                } else {
                    let sample = sample_blink(fx.blink_origin, now, reduce_motion);
                    match sample.schedule {
                        BlinkSchedule::NextFrame => {
                            fx.blink_wake_at = None;
                            fx.blink_wake_task = None;
                            need_frame = true;
                        }
                        BlinkSchedule::WakeAt(deadline) => {
                            wake_at_needed = Some(deadline);
                        }
                    }
                    sample.alpha
                };

                let caret_x = input_bounds.origin.x + px(fx.caret.x.position);
                let caret_y = input_bounds.origin.y + px(fx.caret.y.position);
                let draw_bounds = Bounds::new(
                    point(caret_x, caret_y),
                    size(px(CARET_WIDTH_PX), cursor_bounds.size.height),
                );
                let clip_bounds = Bounds::new(
                    point(input_bounds.origin.x - px(1.0), input_bounds.origin.y),
                    size(input_bounds.size.width + px(2.0), input_bounds.size.height),
                );
                caret_draw = Some((draw_bounds, clip_bounds, caret_moving, blink_alpha));
            } else {
                fx.blink_wake_at = None;
                fx.blink_wake_task = None;
            }
        } else {
            fx.was_focused = false;
            fx.blink_wake_at = None;
            fx.blink_wake_task = None;
        }
    }

    // Schedule a single timer wake-up for steady blink holds (0 GPU frames while holding)
    if let Some(deadline) = wake_at_needed {
        let should_spawn = {
            let fx = fx_cell.borrow();
            fx.blink_wake_at != Some(deadline) || fx.blink_wake_task.is_none()
        };
        if should_spawn {
            let wait = deadline.saturating_duration_since(now);
            let fx_weak = Rc::downgrade(fx_cell);
            let task = window.spawn(cx, async move |cx| {
                cx.background_executor().timer(wait).await;
                if let Some(fx_rc) = fx_weak.upgrade() {
                    fx_rc.borrow_mut().blink_wake_at = None;
                    let _ = cx.update(|window, _| {
                        window.refresh();
                    });
                }
            });
            let mut fx = fx_cell.borrow_mut();
            fx.blink_wake_at = Some(deadline);
            fx.blink_wake_task = Some(task);
        }
    }

    // Paint smooth animated focus border + subtle inner accent glow
    if show_focus_border && focus_t > 0.004 {
        window.paint_quad(PaintQuad {
            bounds: frame_bounds,
            corner_radii: Corners::all(radius),
            background: transparent_black().into(),
            border_widths: Edges::all(px(1.0)),
            border_color: accent.opacity(0.88 * focus_t),
            border_style: BorderStyle::Solid,
        });
        let inner = frame_bounds.inset(px(1.0));
        if inner.size.width > px(2.0) && inner.size.height > px(2.0) {
            let inner_radius = (radius - px(1.0)).max(px(0.0));
            window.paint_quad(PaintQuad {
                bounds: inner,
                corner_radii: Corners::all(inner_radius),
                background: transparent_black().into(),
                border_widths: Edges::all(px(1.0)),
                border_color: accent.opacity(0.18 * focus_t),
                border_style: BorderStyle::Solid,
            });
        }
    }

    // Paint blinking gliding caret clipped to the text viewport
    if let Some((raw_bounds, clip_bounds, caret_moving, blink_alpha)) =
        caret_draw.filter(|(_, _, _, alpha)| *alpha > 0.004)
    {
        let scale = window.scale_factor();
        let caret_bounds = if caret_moving {
            raw_bounds
        } else {
            // Snap resting caret to whole device pixels for crisp vertical edges
            let snapped_x = (raw_bounds.origin.x * scale).round() / scale;
            let snapped_w = (raw_bounds.size.width * scale).round().max(px(1.0)) / scale;
            Bounds::new(
                point(snapped_x, raw_bounds.origin.y),
                size(snapped_w, raw_bounds.size.height),
            )
        };
        let corner_r = (caret_bounds.size.width * 0.5).min(px(0.9));
        window.with_content_mask(Some(ContentMask { bounds: clip_bounds }), |window| {
            window.paint_quad(PaintQuad {
                bounds: caret_bounds,
                corner_radii: Corners::all(corner_r),
                background: caret_color.opacity(blink_alpha).into(),
                border_widths: Edges::default(),
                border_color: transparent_black(),
                border_style: BorderStyle::Solid,
            });
        });
    }

    if need_frame {
        window.request_animation_frame_clean();
    }
}

/// Drop-in animated wrapper around `gpui_kit::component::input::Input` with
/// smooth blue focus border fade-in/out and a blinking gliding text caret.
#[derive(IntoElement)]
pub struct AnimatedInput {
    state: Entity<InputState>,
    input: Input,
    accent: Hsla,
    caret_color: Hsla,
    radius: Pixels,
    focus_border: bool,
}

impl AnimatedInput {
    pub fn new(state: &Entity<InputState>, pal: &AppPalette) -> Self {
        Self {
            state: state.clone(),
            input: Input::new(state).focus_bordered(false),
            accent: pal.accent,
            caret_color: pal.text_secondary,
            radius: px(RADIUS_CONTROL),
            focus_border: true,
        }
    }

    pub fn prefix(mut self, prefix: impl IntoElement) -> Self {
        self.input = self.input.prefix(prefix);
        self
    }

    pub fn cleanable(mut self, cleanable: bool) -> Self {
        self.input = self.input.cleanable(cleanable);
        self
    }

    pub fn bg(mut self, bg: impl Into<Hsla>) -> Self {
        self.input = self.input.bg(bg.into());
        self
    }

    pub fn rounded(mut self, radius: Pixels) -> Self {
        self.radius = radius;
        self.input = self.input.rounded(radius);
        self
    }

    pub fn focus_border(mut self, enabled: bool) -> Self {
        self.focus_border = enabled;
        self
    }
}

impl RenderOnce for AnimatedInput {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let fx = window
            .use_keyed_state(("af-input-fx", self.state.entity_id()), cx, |_, _| {
                InputFxCell::default()
            })
            .read(cx)
            .0
            .clone();
        let state = self.state;
        let accent = self.accent;
        let caret_color = self.caret_color;
        let radius = self.radius;
        let show_focus_border = self.focus_border;

        div()
            .relative()
            .w_full()
            .child(self.input)
            .child(
                div().absolute().inset_0().child(
                    canvas(
                        |bounds, _, _| bounds,
                        move |bounds, _, window, cx| {
                            let is_focused = state.focus_handle(cx).is_focused(window);
                            let geom = state.read(cx).prepaint_caret_geometry();
                            paint_input_fx(
                                bounds,
                                CaretSnapshot { is_focused, geom },
                                &fx,
                                accent,
                                caret_color,
                                radius,
                                show_focus_border,
                                window,
                                cx,
                            );
                        },
                    )
                    .size_full(),
                ),
            )
    }
}

pub fn animated_input(state: &Entity<InputState>, pal: &AppPalette) -> AnimatedInput {
    AnimatedInput::new(state, pal)
}

/// Animated multi-line textarea wrapper with smooth focus border fade-in/out
/// and a blinking 2D gliding text caret (horizontal & vertical across lines).
#[derive(IntoElement)]
pub struct AnimatedTextarea {
    state: Entity<TextareaState>,
    accent: Hsla,
    caret_color: Hsla,
    bg: Hsla,
    idle_border: Hsla,
    radius: Pixels,
    padding: Pixels,
}

impl AnimatedTextarea {
    pub fn new(
        state: &Entity<TextareaState>,
        pal: &AppPalette,
        radius: Pixels,
        padding: Pixels,
    ) -> Self {
        Self {
            state: state.clone(),
            accent: pal.accent,
            caret_color: pal.text_secondary,
            bg: pal.bg_canvas,
            idle_border: pal.border_subtle,
            radius,
            padding,
        }
    }
}

impl RenderOnce for AnimatedTextarea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let fx = window
            .use_keyed_state(("af-textarea-fx", self.state.entity_id()), cx, |_, _| {
                InputFxCell::default()
            })
            .read(cx)
            .0
            .clone();
        let state = self.state;
        let accent = self.accent;
        let caret_color = self.caret_color;
        let radius = self.radius;

        let click_state = state.clone();
        div()
            .relative()
            .size_full()
            .rounded(radius)
            .bg(self.bg)
            .border_1()
            .border_color(self.idle_border)
            .p(self.padding)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                if !window.default_prevented() && !click_state.focus_handle(cx).is_focused(window) {
                    click_state.update(cx, |s, cx| s.focus(window, cx));
                }
            })
            .child(
                Textarea::new(&state)
                    .appearance(false)
                    .bordered(false)
                    .h(relative(1.0)),
            )
            .child(
                div().absolute().inset_0().child(
                    canvas(
                        |bounds, _, _| bounds,
                        move |bounds, _, window, cx| {
                            let is_focused = state.focus_handle(cx).is_focused(window);
                            let geom = state.read(cx).prepaint_caret_geometry();
                            paint_input_fx(
                                bounds,
                                CaretSnapshot { is_focused, geom },
                                &fx,
                                accent,
                                caret_color,
                                radius,
                                true,
                                window,
                                cx,
                            );
                        },
                    )
                    .size_full(),
                ),
            )
    }
}

pub fn animated_textarea(
    state: &Entity<TextareaState>,
    pal: &AppPalette,
    radius: Pixels,
    padding: Pixels,
) -> AnimatedTextarea {
    AnimatedTextarea::new(state, pal, radius, padding)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{
        sample_blink, BlinkSchedule, CaretSpring, BLINK_CYCLE_MS, BLINK_FADE_MS,
        BLINK_HOLD_OFF_MS, BLINK_HOLD_ON_MS, BLINK_REDUCED_HALF_MS, CARET_SETTLE_EPS,
        FOCUS_IN_MS, FOCUS_MIN_MS, FOCUS_OUT_MS,
    };
    use crate::anim::BoolTrack;

    #[test]
    fn focus_track_animates_in_and_out_and_respects_reduce_motion() {
        let t0 = Instant::now();
        let mut track = BoolTrack::settled(false, FOCUS_IN_MS, FOCUS_OUT_MS, FOCUS_MIN_MS);
        assert_eq!(track.value_at(t0), 0.0);

        track.retarget(true, t0, false);
        assert!(track.is_animating(t0));
        let mid = track.value_at(t0 + Duration::from_millis(60));
        assert!(mid > 0.2 && mid < 0.99, "expected mid-fade value, got {mid}");
        assert!((track.value_at(t0 + Duration::from_millis(300)) - 1.0).abs() < 1e-4);

        let t1 = t0 + Duration::from_millis(400);
        track.retarget(false, t1, false);
        assert!(track.is_animating(t1));
        let mid_out = track.value_at(t1 + Duration::from_millis(70));
        assert!(
            mid_out > 0.01 && mid_out < 0.85,
            "expected fade-out value, got {mid_out}"
        );
        assert!(track.value_at(t1 + Duration::from_millis(300)).abs() < 1e-4);

        // Reduce motion snaps immediately
        let t2 = t1 + Duration::from_millis(500);
        track.retarget(true, t2, true);
        assert!(!track.is_animating(t2));
        assert_eq!(track.value_at(t2), 1.0);
    }

    #[test]
    fn caret_spring_starts_smoothly_after_idle_and_glides_without_overshoot() {
        let t0 = Instant::now();
        let mut spring = CaretSpring::new(t0);

        // First focus snaps immediately
        assert!(!spring.step(40.0, 4.0, t0, true));
        assert_eq!(spring.x.position, 40.0);

        // After 2 seconds idle, moving target must NOT leap ahead on frame 0
        let t_move = t0 + Duration::from_secs(2);
        assert!(spring.step(120.0, 4.0, t_move, false));
        assert_eq!(
            spring.x.position, 40.0,
            "frame 0 after idle should start from previous position without a stale-dt jump"
        );

        // Step at 60Hz and verify multi-frame visible glide with zero overshoot
        let mut t = t_move;
        let mut max_x = 40.0_f32;
        let mut mid_frames = 0usize;
        for _ in 0..30 {
            t += Duration::from_millis(16);
            let anim = spring.step(120.0, 4.0, t, false);
            max_x = max_x.max(spring.x.position);
            if spring.x.position > 46.0 && spring.x.position < 114.0 {
                mid_frames += 1;
            }
            if !anim {
                break;
            }
        }
        assert!(
            mid_frames >= 4,
            "caret glide should span multiple visible frames (got {mid_frames})"
        );
        assert!(
            max_x <= 120.2,
            "critically damped caret should not overshoot (max_x={max_x})"
        );
        assert!((spring.x.position - 120.0).abs() <= CARET_SETTLE_EPS);
    }

    #[test]
    fn caret_blink_cycles_smoothly_and_uses_timers_during_holds() {
        let origin = Instant::now();

        // Solid-on hold schedules a timer at BLINK_HOLD_ON_MS
        let s0 = sample_blink(origin, origin, false);
        assert_eq!(s0.alpha, 1.0);
        assert_eq!(
            s0.schedule,
            BlinkSchedule::WakeAt(origin + Duration::from_millis(BLINK_HOLD_ON_MS))
        );

        // Within 16 ms of edge hands off to vsync frame
        let s_edge = sample_blink(
            origin,
            origin + Duration::from_millis(BLINK_HOLD_ON_MS - 8),
            false,
        );
        assert_eq!(s_edge.alpha, 1.0);
        assert_eq!(s_edge.schedule, BlinkSchedule::NextFrame);

        // Mid fade-out is smoothly decreasing with frame-by-frame scheduling
        let s_out = sample_blink(
            origin,
            origin + Duration::from_millis(BLINK_HOLD_ON_MS + BLINK_FADE_MS / 2),
            false,
        );
        assert!(
            (s_out.alpha - 0.5).abs() < 0.02,
            "expected ~0.5 mid fade-out, got {}",
            s_out.alpha
        );
        assert_eq!(s_out.schedule, BlinkSchedule::NextFrame);

        // Solid-off hold has alpha 0 and wakes at fade-in start
        let off_start = BLINK_HOLD_ON_MS + BLINK_FADE_MS;
        let s_off = sample_blink(origin, origin + Duration::from_millis(off_start + 50), false);
        assert_eq!(s_off.alpha, 0.0);
        assert_eq!(
            s_off.schedule,
            BlinkSchedule::WakeAt(origin + Duration::from_millis(off_start + BLINK_HOLD_OFF_MS))
        );

        // Mid fade-in rises back smoothly
        let fade_in_start = off_start + BLINK_HOLD_OFF_MS;
        let s_in = sample_blink(
            origin,
            origin + Duration::from_millis(fade_in_start + BLINK_FADE_MS / 2),
            false,
        );
        assert!(
            (s_in.alpha - 0.5).abs() < 0.02,
            "expected ~0.5 mid fade-in, got {}",
            s_in.alpha
        );
        assert_eq!(s_in.schedule, BlinkSchedule::NextFrame);

        // Wraps cleanly to cycle 1
        let s_wrap = sample_blink(
            origin,
            origin + Duration::from_millis(BLINK_CYCLE_MS + 10),
            false,
        );
        assert_eq!(s_wrap.alpha, 1.0);
        assert_eq!(
            s_wrap.schedule,
            BlinkSchedule::WakeAt(
                origin + Duration::from_millis(BLINK_CYCLE_MS + BLINK_HOLD_ON_MS)
            )
        );

        // Reduce motion uses pure timer step blinking
        let r_on = sample_blink(origin, origin + Duration::from_millis(100), true);
        assert_eq!(r_on.alpha, 1.0);
        assert_eq!(
            r_on.schedule,
            BlinkSchedule::WakeAt(origin + Duration::from_millis(BLINK_REDUCED_HALF_MS))
        );
        let r_off = sample_blink(
            origin,
            origin + Duration::from_millis(BLINK_REDUCED_HALF_MS + 10),
            true,
        );
        assert_eq!(r_off.alpha, 0.0);
        assert_eq!(
            r_off.schedule,
            BlinkSchedule::WakeAt(origin + Duration::from_millis(BLINK_REDUCED_HALF_MS * 2))
        );
    }
}
