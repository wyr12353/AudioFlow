use std::cell::RefCell;
use std::panic::Location;
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::base::{InteractiveElementExt as _, Scrollbar, ScrollbarAxis, StyledExt as _};
use gpui_kit::{
    point, px, App, Div, Element, ElementId, InteractiveElement, IntoElement, Overflow,
    ParentElement, Pixels, PointRefinement, RenderOnce, ScrollDelta, ScrollHandle, Stateful,
    StatefulInteractiveElement, StyleRefinement, Styled, Window,
};

/// Exponential smoothing decay rate (1/s).
/// `18.0` gives a ~55ms time constant: instant first-frame response, silky
/// deceleration, and full settle in ~220ms regardless of 60/120/144/240Hz.
const SMOOTH_LAMBDA: f32 = 18.0;
const MAX_DT_SECS: f32 = 0.05;
const SETTLE_EPSILON_PX: f32 = 0.35;
const EXTERNAL_DRAG_THRESHOLD_PX: f32 = 0.75;

#[derive(Debug, Default)]
pub(crate) struct SmoothScrollState {
    active: bool,
    stepped_this_frame: bool,
    current_y: f32,
    target_y: f32,
    last_applied_y: f32,
    last_tick: Option<Instant>,
}

/// Shared handle + smooth-wheel state so a parent view can advance and read the
/// exact frame-synchronized scroll offset before laying out sticky children.
#[derive(Clone, Default)]
pub struct SmoothScrollController {
    handle: ScrollHandle,
    state: Rc<RefCell<SmoothScrollState>>,
}

fn clamp_scrolled_y(offset_y: f32, max_offset_y: f32) -> f32 {
    if !offset_y.is_finite() || !max_offset_y.is_finite() {
        return 0.0;
    }
    let max_y = max_offset_y.max(0.0);
    (-offset_y).clamp(0.0, max_y)
}

impl SmoothScrollController {
    /// Advances any active smooth-wheel animation once for the current frame
    /// and returns the live positive downward scroll distance clamped to the
    /// container's valid scroll range `[0, max_offset.y]` (preventing 1-frame
    /// bounce when a boundary wheel event temporarily overshoots before GPUI's
    /// `overflow_y_scroll` prepaint clamps it back).
    pub fn advance_and_read_y(&self, window: &mut Window, cx: &App) -> f32 {
        let mut state = self.state.borrow_mut();
        let max_y = f32::from(self.handle.max_offset().y).max(0.0);
        if cx.reduce_motion() {
            state.cancel();
        } else if state.is_active() {
            let cur = self.handle.offset();
            if let Some(next_y) = state.step(f32::from(cur.y), max_y, Instant::now()) {
                self.handle.set_offset(point(cur.x, px(next_y)));
            }
            if state.is_active() {
                window.request_animation_frame();
            }
        }
        state.stepped_this_frame = true;
        clamp_scrolled_y(f32::from(self.handle.offset().y), max_y)
    }
}

impl SmoothScrollState {
    /// Applies a discrete mouse-wheel impulse (`ScrollDelta::Lines` converted to px).
    ///
    /// Returns `true` if this container consumed the scroll (and should stop
    /// propagation so GPUI's native `overflow_y_scroll` doesn't jump), or `false`
    /// if the container is not scrollable / already at the boundary so parent
    /// scrollables can chain naturally.
    pub(crate) fn push_wheel_delta(
        &mut self,
        delta_y: f32,
        handle_y: f32,
        max_y: f32,
        now: Instant,
    ) -> bool {
        if !delta_y.is_finite() || !max_y.is_finite() || delta_y.abs() < 1e-3 || max_y <= 0.5 {
            return false;
        }
        let handle_y = if handle_y.is_finite() {
            handle_y.clamp(-max_y, 0.0)
        } else {
            0.0
        };

        // If the scroll offset moved externally (e.g. scrollbar thumb drag or
        // keyboard jump), resync before accumulating the new impulse.
        if !self.active || (handle_y - self.last_applied_y).abs() > EXTERNAL_DRAG_THRESHOLD_PX {
            self.current_y = handle_y;
            self.target_y = handle_y;
            self.last_applied_y = handle_y;
            self.active = false;
        }

        let next_target = (self.target_y + delta_y).clamp(-max_y, 0.0);

        // Already resting at the edge and wheeling further past it: let parent handle.
        if !self.active && (next_target - handle_y).abs() < 0.25 {
            return false;
        }

        self.target_y = next_target;
        if !self.active {
            self.current_y = handle_y;
            self.last_applied_y = handle_y;
            self.last_tick = Some(now);
            self.active = true;
        }
        true
    }

    /// Cancels any active smooth animation (used for precision pixel/touchpad
    /// scrolling so native trackpad physics remain 1:1 with zero added latency).
    pub(crate) fn cancel(&mut self) {
        self.active = false;
        self.last_tick = None;
    }

    /// Advances the smooth interpolator for the current frame.
    ///
    /// Returns `Some(new_y)` when the scroll handle should be updated, and sets
    /// `self.active = false` once settled or when an external offset change
    /// (such as dragging the scrollbar thumb) is detected.
    pub(crate) fn step(&mut self, handle_y: f32, max_y: f32, now: Instant) -> Option<f32> {
        if !self.active {
            return None;
        }

        // Yield immediately if the user dragged the scrollbar or jumped externally.
        if (handle_y - self.last_applied_y).abs() > EXTERNAL_DRAG_THRESHOLD_PX {
            self.cancel();
            return None;
        }

        let max_y = max_y.max(0.0);
        self.target_y = self.target_y.clamp(-max_y, 0.0);
        self.current_y = self.current_y.clamp(-max_y, 0.0);

        let dt = self
            .last_tick
            .map(|prev| now.saturating_duration_since(prev).as_secs_f32())
            .unwrap_or(0.0)
            .clamp(0.0, MAX_DT_SECS);
        self.last_tick = Some(now);

        let alpha = 1.0 - (-SMOOTH_LAMBDA * dt).exp();
        self.current_y += (self.target_y - self.current_y) * alpha;

        if (self.target_y - self.current_y).abs() <= SETTLE_EPSILON_PX {
            self.current_y = self.target_y;
            self.active = false;
            self.last_tick = None;
        }

        self.last_applied_y = self.current_y;
        Some(self.current_y)
    }

    pub(crate) fn is_active(&self) -> bool {
        self.active
    }
}

/// Drop-in vertical smooth-scrolling extension compatible with `gpui-kit 1.0.0`.
///
/// - Smoothly interpolates Windows discrete mouse wheel (`ScrollDelta::Lines`)
///   in the `Bubble` phase, so child `.on_scroll(...)` controls (e.g. PEQ graph
///   and numeric wheel steppers) keep priority when they call `stop_propagation()`.
/// - Passes `ScrollDelta::Pixels` (precision trackpads) straight through to GPUI.
/// - Respects system `reduce_motion()` and renders `gpui-kit`'s configured
///   floating overlay `Scrollbar`.
pub trait SmoothScrollableElement: InteractiveElement + Styled + ParentElement + Element {
    #[track_caller]
    fn overflow_y_smooth_scrollbar(self) -> SmoothScrollable<Self> {
        SmoothScrollable::new(self)
    }
}

#[derive(IntoElement)]
pub struct SmoothScrollable<E: InteractiveElement + Styled + ParentElement + Element> {
    id: ElementId,
    element: E,
    scrollbar_inset_y: Pixels,
    scrollbar_right: Pixels,
    scrollbar_compact: bool,
    reset_token: Option<u64>,
    initial_scroll_y: f32,
    controller: Option<SmoothScrollController>,
}

impl<E> SmoothScrollable<E>
where
    E: InteractiveElement + Styled + ParentElement + Element,
{
    #[track_caller]
    fn new(element: E) -> Self {
        Self {
            id: ElementId::CodeLocation(*Location::caller()),
            element,
            scrollbar_inset_y: px(4.0),
            scrollbar_right: px(0.0),
            scrollbar_compact: false,
            reset_token: None,
            initial_scroll_y: 0.0,
            controller: None,
        }
    }

    /// Uses a caller-provided [`SmoothScrollController`] so parent views can
    /// read the exact same-frame scroll offset for sticky elements.
    pub fn scroll_controller(mut self, controller: SmoothScrollController) -> Self {
        self.controller = Some(controller);
        self
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = id.into();
        self
    }

    /// Resets scroll offset whenever `token` changes (e.g. tab switch or popover reopen).
    pub fn reset_on_change(mut self, token: u64) -> Self {
        self.reset_token = Some(token);
        self
    }

    /// Sets the initial vertical scroll offset (positive pixels downward) applied
    /// on first mount and whenever `reset_on_change` triggers.
    pub fn initial_scroll_y(mut self, y_px: f32) -> Self {
        self.initial_scroll_y = if y_px.is_finite() {
            y_px.max(0.0)
        } else {
            0.0
        };
        self
    }

    /// Sets vertical top/bottom clearance for the floating scrollbar overlay so
    /// it stays clear of rounded corners and section borders.
    pub fn scrollbar_inset_y(mut self, inset_y: Pixels) -> Self {
        self.scrollbar_inset_y = inset_y;
        self
    }

    /// Offsets the floating scrollbar overlay inward from the container's right edge.
    /// Values are clamped to `>= 0px` so the scrollbar always stays inside the
    /// container's clip mask and is never half-clipped.
    pub fn scrollbar_right(mut self, right: Pixels) -> Self {
        self.scrollbar_right = right.max(px(0.0));
        self
    }

    /// Uses a slimmer capsule thumb for tight sidebars, popovers, and compact lists.
    pub fn scrollbar_compact(mut self) -> Self {
        self.scrollbar_compact = true;
        self
    }
}

impl<E> Styled for SmoothScrollable<E>
where
    E: InteractiveElement + Styled + ParentElement + Element,
{
    fn style(&mut self) -> &mut StyleRefinement {
        self.element.style()
    }
}

impl<E> ParentElement for SmoothScrollable<E>
where
    E: InteractiveElement + Styled + ParentElement + Element,
{
    fn extend(&mut self, elements: impl IntoIterator<Item = gpui_kit::AnyElement>) {
        self.element.extend(elements)
    }
}

impl<E> InteractiveElement for SmoothScrollable<E>
where
    E: InteractiveElement + Styled + ParentElement + Element,
{
    fn interactivity(&mut self) -> &mut gpui_kit::Interactivity {
        self.element.interactivity()
    }

    fn track_focus(mut self, focus: &gpui_kit::FocusHandle) -> Self {
        self.element = self.element.track_focus(focus);
        self
    }
}

impl<E> RenderOnce for SmoothScrollable<E>
where
    E: InteractiveElement + Styled + ParentElement + Element + 'static,
{
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let has_controller = self.controller.is_some();
        let initial_y = self.initial_scroll_y;
        let (scroll_handle, smooth_state) = match self.controller {
            Some(controller) => {
                if initial_y > 0.0 {
                    let initialized = window
                        .use_keyed_state((self.id.clone(), "smooth-ctrl-init"), cx, |_, _| {
                            controller.handle.set_offset(point(px(0.0), px(-initial_y)));
                            true
                        });
                    let _ = initialized.read(cx);
                }
                (controller.handle, controller.state)
            }
            None => (
                window
                    .use_keyed_state(self.id.clone(), cx, |_, _| {
                        let handle = ScrollHandle::default();
                        if initial_y > 0.0 {
                            handle.set_offset(point(px(0.0), px(-initial_y)));
                        }
                        handle
                    })
                    .read(cx)
                    .clone(),
                window
                    .use_keyed_state((self.id.clone(), "smooth-wheel"), cx, |_, _| {
                        Rc::new(RefCell::new(SmoothScrollState::default()))
                    })
                    .read(cx)
                    .clone(),
            ),
        };

        if let Some(token) = self.reset_token {
            let last_token = window
                .use_keyed_state((self.id.clone(), "smooth-reset-token"), cx, |_, _| {
                    Rc::new(RefCell::new(token))
                })
                .read(cx)
                .clone();
            let mut prev = last_token.borrow_mut();
            if *prev != token {
                *prev = token;
                smooth_state.borrow_mut().cancel();
                scroll_handle.set_offset(point(px(0.0), px(-initial_y)));
            }
        }

        // Advance active smooth-wheel animation before scroll area & scrollbar
        // prepaint so content and thumb stay in lockstep with zero 1-frame lag.
        {
            let mut state = smooth_state.borrow_mut();
            let already_stepped = std::mem::replace(&mut state.stepped_this_frame, false);
            if cx.reduce_motion() {
                state.cancel();
            } else if !already_stepped && state.is_active() {
                let cur = scroll_handle.offset();
                let max_y = f32::from(scroll_handle.max_offset().y);
                if let Some(next_y) = state.step(f32::from(cur.y), max_y, Instant::now()) {
                    scroll_handle.set_offset(point(cur.x, px(next_y)));
                }
                if state.is_active() {
                    window.request_animation_frame();
                }
            }
        }

        let root_style = root_style_from(&mut self.element);

        let root_id = self.id.clone();
        let area_id = (self.id.clone(), "area");
        let content_id = (self.id.clone(), "content");
        let scrollbar_id = (self.id.clone(), "scrollbar");

        let mut content = self
            .element
            .id(content_id)
            .flex_none()
            .h_auto()
            .min_h_full();
        content.style().max_size.height = None;

        // Intercept discrete mouse-wheel events on `content` (Bubble phase):
        // 1. Descendants with `.on_scroll` + `stop_propagation()` run first.
        // 2. This listener runs BEFORE `scroll_area`'s built-in `overflow_y_scroll`,
        //    so calling `stop_propagation()` prevents the native instant jump.
        // Capture `line_height` and `current_view` during render — `Window::current_view()`
        // asserts paint/prepaint phase and MUST NOT be called inside event listeners.
        let line_height = window.line_height();
        let current_view = window.current_view();
        let handle_for_wheel = scroll_handle.clone();
        let state_for_wheel = Rc::clone(&smooth_state);
        let content = content.on_scroll(move |event, window, cx| match event.delta {
            ScrollDelta::Lines(lines) => {
                if lines.y.abs() < 1e-4 {
                    state_for_wheel.borrow_mut().cancel();
                    return;
                }
                if cx.reduce_motion() {
                    state_for_wheel.borrow_mut().cancel();
                    if has_controller {
                        window.on_next_frame(move |_, cx| cx.notify(current_view));
                    }
                    return;
                }
                let delta_y = f32::from(event.delta.pixel_delta(line_height).y);
                let handle_y = f32::from(handle_for_wheel.offset().y);
                let max_y = f32::from(handle_for_wheel.max_offset().y);
                let consumed = state_for_wheel.borrow_mut().push_wheel_delta(
                    delta_y,
                    handle_y,
                    max_y,
                    Instant::now(),
                );
                if consumed {
                    cx.stop_propagation();
                    window.on_next_frame(move |_, cx| cx.notify(current_view));
                }
            }
            ScrollDelta::Pixels(_) => {
                state_for_wheel.borrow_mut().cancel();
                if has_controller {
                    window.on_next_frame(move |_, cx| cx.notify(current_view));
                }
            }
        });

        let scroll_area = gpui_kit::div()
            .id(area_id)
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .lock_scroll_axis()
            .track_scroll(&scroll_handle)
            .child(content);

        let mut scrollbar = Scrollbar::new(&scroll_handle)
            .id(scrollbar_id)
            .axis(ScrollbarAxis::Vertical)
            .viewport_from_layout();
        if self.scrollbar_compact {
            let pill_r = px(crate::theme::RADIUS_PILL);
            scrollbar = scrollbar.styles(|styles| {
                styles
                    .track(|s| s.width(px(10.0)))
                    .track_hover(|s| s.width(px(10.0)))
                    .track_active(|s| s.width(px(10.0)))
                    .thumb(|s| {
                        s.width(px(3.5))
                            .inset(px(2.0))
                            .radius(pill_r)
                            .min_length(px(24.0))
                    })
                    .thumb_hover(|s| s.width(px(5.0)).inset(px(1.5)).radius(pill_r))
                    .thumb_active(|s| s.width(px(5.5)).inset(px(1.5)).radius(pill_r))
            });
        }

        let scrollbar_overlay = gpui_kit::div()
            .absolute()
            .top(self.scrollbar_inset_y)
            .bottom(self.scrollbar_inset_y)
            .left(px(0.0))
            .right(self.scrollbar_right)
            .child(scrollbar);

        gpui_kit::div()
            .id(root_id)
            .size_full()
            .refine_style(&root_style)
            .relative()
            .flex()
            .flex_col()
            .child(scroll_area)
            .child(scrollbar_overlay)
    }
}

impl SmoothScrollableElement for Div {}
impl<E> SmoothScrollableElement for Stateful<E>
where
    E: ParentElement + Styled + Element,
    Self: InteractiveElement,
{
}

#[inline]
fn root_style_from<E: Styled>(element: &mut E) -> StyleRefinement {
    let style = element.style();
    let root = StyleRefinement {
        size: style.size.clone(),
        min_size: style.min_size.clone(),
        max_size: style.max_size.clone(),
        margin: style.margin.clone(),
        flex_grow: style.flex_grow,
        flex_shrink: style.flex_shrink,
        flex_basis: style.flex_basis,
        align_self: style.align_self,
        overflow: PointRefinement {
            x: None,
            y: Some(Overflow::Hidden),
        },
        ..Default::default()
    };
    style.margin = Default::default();
    style.min_size = Default::default();
    style.max_size.width = None;
    style.size.width = None;
    style.align_self = None;
    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn smooth_scroll_converges_and_settles_to_exact_target() {
        let mut st = SmoothScrollState::default();
        let t0 = Instant::now();
        assert!(st.push_wheel_delta(-120.0, 0.0, 600.0, t0));
        assert!(st.is_active());

        let mut y = 0.0;
        let mut t = t0;
        for _ in 0..40 {
            t += Duration::from_millis(16);
            if let Some(next) = st.step(y, 600.0, t) {
                y = next;
            }
            if !st.is_active() {
                break;
            }
        }
        assert!(!st.is_active());
        assert!((y - (-120.0)).abs() < 1e-3);
    }

    #[test]
    fn smooth_scroll_is_frame_rate_independent() {
        let t0 = Instant::now();

        let mut st_60 = SmoothScrollState::default();
        st_60.push_wheel_delta(-200.0, 0.0, 1000.0, t0);
        let mut y_60 = 0.0;
        let mut t_60 = t0;
        for _ in 0..6 {
            t_60 += Duration::from_millis(16);
            if let Some(next) = st_60.step(y_60, 1000.0, t_60) {
                y_60 = next;
            }
        }

        let mut st_120 = SmoothScrollState::default();
        st_120.push_wheel_delta(-200.0, 0.0, 1000.0, t0);
        let mut y_120 = 0.0;
        let mut t_120 = t0;
        for _ in 0..12 {
            t_120 += Duration::from_millis(8);
            if let Some(next) = st_120.step(y_120, 1000.0, t_120) {
                y_120 = next;
            }
        }

        assert!(
            (y_60 - y_120).abs() < 0.05,
            "60Hz ({y_60}) vs 120Hz ({y_120}) should match"
        );
    }

    #[test]
    fn smooth_scroll_yields_on_external_scrollbar_drag() {
        let mut st = SmoothScrollState::default();
        let t0 = Instant::now();
        assert!(st.push_wheel_delta(-200.0, 0.0, 800.0, t0));
        let y1 = st.step(0.0, 800.0, t0 + Duration::from_millis(16)).unwrap();
        assert!(y1 < 0.0);

        // Simulate user dragging scrollbar thumb directly to -500px
        assert!(st
            .step(-500.0, 800.0, t0 + Duration::from_millis(32))
            .is_none());
        assert!(!st.is_active());
    }

    #[test]
    fn smooth_scroll_chains_when_at_boundary_or_not_scrollable() {
        let mut st = SmoothScrollState::default();
        let t0 = Instant::now();
        // Not scrollable
        assert!(!st.push_wheel_delta(-60.0, 0.0, 0.0, t0));
        // Already at top scrolling up
        assert!(!st.push_wheel_delta(60.0, 0.0, 500.0, t0));
        // Already at bottom scrolling down
        assert!(!st.push_wheel_delta(-60.0, -500.0, 500.0, t0));
    }

    #[test]
    fn smooth_scroll_reverses_direction_immediately() {
        let mut st = SmoothScrollState::default();
        let t0 = Instant::now();
        assert!(st.push_wheel_delta(-180.0, 0.0, 800.0, t0));
        let y1 = st.step(0.0, 800.0, t0 + Duration::from_millis(16)).unwrap();
        // Reverse wheel mid-flight
        assert!(st.push_wheel_delta(240.0, y1, 800.0, t0 + Duration::from_millis(20)));
        let y2 = st.step(y1, 800.0, t0 + Duration::from_millis(36)).unwrap();
        assert!(
            y2 > y1,
            "reversed wheel should immediately pull back toward 0"
        );
    }

    #[test]
    fn clamp_scrolled_y_rejects_boundary_overshoot() {
        assert_eq!(clamp_scrolled_y(0.0, 240.0), 0.0);
        // Native wheel overshoot past top (+60) or past bottom (-340 > 240 max)
        assert_eq!(clamp_scrolled_y(60.0, 240.0), 0.0);
        assert_eq!(clamp_scrolled_y(-240.0, 240.0), 240.0);
        assert_eq!(clamp_scrolled_y(-340.0, 240.0), 240.0);
        assert_eq!(clamp_scrolled_y(-100.0, 0.0), 0.0);
    }

    #[test]
    fn push_wheel_delta_clamps_overshot_handle_and_rejects_nan() {
        let mut st = SmoothScrollState::default();
        let t0 = Instant::now();
        assert!(!st.push_wheel_delta(-60.0, 0.0, f32::NAN, t0));
        // If native scroll briefly overshot past -max_y (-300 vs max 240),
        // an immediate upward wheel notch (+60) must still pull back from -240.
        assert!(st.push_wheel_delta(60.0, -300.0, 240.0, t0));
        let y1 = st.step(-240.0, 240.0, t0 + Duration::from_millis(16)).unwrap();
        assert!(y1 > -240.0, "upward notch from overshot bottom should scroll up");
    }
}
