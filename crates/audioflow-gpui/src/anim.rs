use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use audioflow_core::model::DacFilter;
use gpui_kit::{Hsla, RenderImage, SpringConfig, SpringState};

use crate::app::ActivePage;
use crate::theme::AppPalette;

/// Physical spring presets built on official GPUI 0.3.0 `SpringConfig`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpringPreset {
    /// Crisp, lightly underdamped (`zeta ≈ 0.87`) for segmented pills and nav indicators.
    Snappy,
    /// Playful, tactile overshoot (`zeta ≈ 0.61`) for toggle switches.
    Bouncy,
    /// Critically damped (`zeta ≈ 1.0`, zero overshoot, ~220ms feel) for layout dimensions like sidebar width.
    Smooth,
}

impl SpringPreset {
    pub const fn config(self) -> SpringConfig {
        match self {
            Self::Snappy => SpringConfig::new(580.0, 42.0, 1.0),
            Self::Bouncy => SpringConfig::new(560.0, 29.0, 1.0),
            Self::Smooth => SpringConfig::new(900.0, 60.0, 1.0),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct SpringTrack {
    state: SpringState,
    target: f32,
    config: SpringConfig,
    epsilon: f32,
    last_tick: Instant,
    last_frame: u64,
    active: bool,
}

impl SpringTrack {
    fn settled(target: f32, config: SpringConfig, epsilon: f32, now: Instant, frame: u64) -> Self {
        Self {
            state: SpringState {
                position: target,
                velocity: 0.0,
            },
            target,
            config,
            epsilon,
            last_tick: now,
            last_frame: frame,
            active: false,
        }
    }

    fn advance(&mut self, now: Instant) -> f32 {
        if !self.active {
            self.last_tick = now;
            return self.target;
        }
        let dt = now
            .saturating_duration_since(self.last_tick)
            .as_secs_f32()
            .clamp(0.0, 0.05);
        self.last_tick = now;
        if dt > 0.0 {
            self.state = self.config.step(self.state, self.target, dt);
        }
        if self
            .config
            .is_settled(self.state, self.target, self.epsilon)
        {
            self.state = SpringState {
                position: self.target,
                velocity: 0.0,
            };
            self.active = false;
        }
        self.state.position
    }
}

/// Evaluates a CSS cubic-bezier curve using 6 Newton-Raphson iterations.
fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let mut u = t;
    for _ in 0..6 {
        let mu = 1.0 - u;
        let x = 3.0 * mu * mu * u * x1 + 3.0 * mu * u * u * x2 + u * u * u;
        let dx = 3.0 * mu * mu * x1 + 6.0 * mu * u * (x2 - x1) + 3.0 * u * u * (1.0 - x2);
        if dx.abs() < 1e-5 {
            break;
        }
        u = (u - (x - t) / dx).clamp(0.0, 1.0);
    }
    let mu = 1.0 - u;
    3.0 * mu * mu * u * y1 + 3.0 * mu * u * u * y2 + u * u * u
}

/// Evaluates CSS `cubic-bezier(0.22, 1, 0.36, 1)` (`--ease-out`).
pub fn ease_out(t: f32) -> f32 {
    cubic_bezier(0.22, 1.0, 0.36, 1.0, t)
}

/// Evaluates `1 - (1 - t)^3` (`ease-out cubic`) for crisp micro-interactions.
pub fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

/// Reusable 0..1 boolean state transition with ease-out cubic retargeting
/// (used by input focus rings, checkboxes, and similar binary micro-animations).
#[derive(Debug, Clone, Copy)]
pub struct BoolTrack {
    from: f32,
    to: f32,
    started: Option<Instant>,
    duration: Duration,
    in_ms: f32,
    out_ms: f32,
    min_ms: f32,
}

impl BoolTrack {
    pub const fn settled(active: bool, in_ms: f32, out_ms: f32, min_ms: f32) -> Self {
        let v = if active { 1.0 } else { 0.0 };
        Self {
            from: v,
            to: v,
            started: None,
            duration: Duration::ZERO,
            in_ms,
            out_ms,
            min_ms,
        }
    }

    pub fn value_at(&self, now: Instant) -> f32 {
        let Some(started) = self.started else {
            return self.to;
        };
        let dur = self.duration.as_secs_f32();
        if dur <= 0.0 {
            return self.to;
        }
        let elapsed = now.saturating_duration_since(started).as_secs_f32();
        if elapsed >= dur {
            return self.to;
        }
        let eased = ease_out_cubic(elapsed / dur);
        self.from + (self.to - self.from) * eased
    }

    pub fn is_animating(&self, now: Instant) -> bool {
        self.started
            .is_some_and(|started| now.saturating_duration_since(started) < self.duration)
    }

    pub fn retarget(&mut self, active: bool, now: Instant, reduce_motion: bool) {
        let target = if active { 1.0 } else { 0.0 };
        if (self.to - target).abs() <= 1e-4
            && (self.started.is_some() || (self.from - target).abs() <= 1e-4)
        {
            return;
        }
        if reduce_motion {
            self.from = target;
            self.to = target;
            self.started = None;
            self.duration = Duration::ZERO;
            return;
        }
        let current = self.value_at(now);
        let dist = (target - current).abs().clamp(0.0, 1.0);
        if dist <= 1e-4 {
            self.from = target;
            self.to = target;
            self.started = None;
            self.duration = Duration::ZERO;
            return;
        }
        let base_ms = if active { self.in_ms } else { self.out_ms };
        let dur_ms = (base_ms * dist).max(self.min_ms);
        self.from = current;
        self.to = target;
        self.started = Some(now);
        self.duration = Duration::from_secs_f32(dur_ms / 1000.0);
    }
}

/// Evaluates the standard CSS `ease` curve (`cubic-bezier(0.25, 0.1, 0.25, 1)`).
pub fn css_ease(t: f32) -> f32 {
    cubic_bezier(0.25, 0.1, 0.25, 1.0, t)
}

fn timed_progress(started: Instant, duration: Duration, now: Instant) -> f32 {
    let elapsed = now.saturating_duration_since(started).as_secs_f32();
    let dur = duration.as_secs_f32().max(0.001);
    if elapsed >= dur {
        1.0
    } else {
        ease_out(elapsed / dur)
    }
}

pub fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn lerp_hsla(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0.0, 1.0);
    // Blend in RGBA space to avoid rainbow hue wrap-around between neutral gray and blue/green
    let ra = a.to_rgb();
    let rb = b.to_rgb();
    gpui_kit::Rgba {
        r: lerp_f32(ra.r, rb.r, t),
        g: lerp_f32(ra.g, rb.g, t),
        b: lerp_f32(ra.b, rb.b, t),
        a: lerp_f32(ra.a, rb.a, t),
    }
    .into()
}

#[derive(Debug, Clone)]
struct Tween {
    from: f32,
    to: f32,
    started: Instant,
    duration: Duration,
    last_frame: u64,
}

impl Tween {
    fn value_at(&self, now: Instant) -> f32 {
        if now.saturating_duration_since(self.started) >= self.duration {
            self.to
        } else {
            lerp_f32(
                self.from,
                self.to,
                timed_progress(self.started, self.duration, now),
            )
        }
    }

    fn is_active(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started) < self.duration
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FilterMorph {
    pub prev: DacFilter,
    pub cur: DacFilter,
    pub started: Instant,
    pub duration: Duration,
    last_frame: u64,
}

impl FilterMorph {
    pub fn progress(&self, now: Instant) -> f32 {
        timed_progress(self.started, self.duration, now)
    }

    pub fn is_active(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started) < self.duration
    }
}

#[derive(Clone)]
pub struct ThemeRipple {
    pub origin_x: f32,
    pub origin_y: f32,
    pub old_bg: Hsla,
    pub accent: Hsla,
    pub old_frame: Option<Arc<RenderImage>>,
    pub captured_viewport: (f32, f32),
    pub start_frac: f32,
    pub target_frac: f32,
    /// Stamped on the first rendered frame so frame 0 always launches cleanly at
    /// exact `start_frac` even if DWM material switching took extra milliseconds.
    pub started: Option<Instant>,
    pub duration: Duration,
}

impl ThemeRipple {
    pub fn radius_fraction(&mut self, now: Instant) -> f32 {
        let started = *self.started.get_or_insert(now);
        let elapsed = now.saturating_duration_since(started).as_secs_f32();
        let dur = self.duration.as_secs_f32().max(0.001);
        let t = if elapsed >= dur {
            1.0
        } else {
            // Smooth cinematic S-out curve: gentle launch from the toggle button,
            // fluid sweep across the canvas, graceful deceleration into the far corner.
            cubic_bezier(0.32, 0.0, 0.16, 1.0, elapsed / dur)
        };
        (self.start_frac + (self.target_frac - self.start_frac) * t).clamp(0.0, 1.0)
    }

    pub fn is_active(&self, now: Instant) -> bool {
        match self.started {
            None => true,
            Some(started) => now.saturating_duration_since(started) < self.duration,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct RefreshSpin {
    started: Instant,
    stop_at: Option<Instant>,
    last_frame: u64,
}

const REFRESH_TURN_SECS: f32 = 0.72;
pub const PAGE_TRANSITION_MS: u64 = 210;
const PAGE_IN_OFFSET_PX: f32 = 20.0;
const PAGE_OUT_OFFSET_PX: f32 = 12.0;
/// Outgoing page clears completely within the first 25% (~52ms); the incoming
/// page starts at the same point, preserving the existing single-axis handoff
/// and clean single-layer concave corner fillet on every frame. A brief low
/// opacity floor keeps the outgoing page mounted across the seam so no frame
/// can flash empty chrome between the two phases.
const PAGE_OUT_END_T: f32 = 0.25;
const PAGE_IN_START_T: f32 = 0.25;
const PAGE_SEAM_FLOOR_OPACITY: f32 = 0.02;
/// Minimum opacity above which a page-transition layer is mounted in `render.rs`.
pub const PAGE_MOUNT_THRESHOLD: f32 = 0.005;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageTransitionDir {
    /// Drilling forward into a secondary page (e.g. Device -> PEQ / Settings).
    Forward,
    /// Returning back toward the main page (e.g. PEQ / Settings -> Device).
    Backward,
}

#[derive(Debug, Clone, Copy)]
pub struct PageTransitionSample {
    pub out_offset_x: f32,
    pub out_opacity: f32,
    pub in_offset_x: f32,
    pub in_opacity: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct PageTransition {
    pub from: ActivePage,
    pub to: ActivePage,
    pub dir: PageTransitionDir,
    pub started: Instant,
    pub duration: Duration,
}

impl PageTransition {
    pub fn raw_progress(&self, now: Instant) -> f32 {
        let dur = self.duration.as_secs_f32();
        if dur <= 0.0 {
            return 1.0;
        }
        (now.saturating_duration_since(self.started).as_secs_f32() / dur).clamp(0.0, 1.0)
    }

    pub fn is_active(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started) < self.duration
    }

    pub fn sample(&self, now: Instant) -> PageTransitionSample {
        let raw_t = self.raw_progress(now);
        let sign = match self.dir {
            PageTransitionDir::Forward => 1.0,
            PageTransitionDir::Backward => -1.0,
        };
        let out_t = (raw_t / PAGE_OUT_END_T).clamp(0.0, 1.0);
        let out_eased = ease_out(out_t);
        let out_offset_x = -sign * PAGE_OUT_OFFSET_PX * out_eased;
        let mut out_opacity = (1.0 - out_eased).clamp(0.0, 1.0);

        let in_t = ((raw_t - PAGE_IN_START_T) / (1.0 - PAGE_IN_START_T)).clamp(0.0, 1.0);
        let in_motion = ease_out(in_t);
        let in_offset_x = sign * PAGE_IN_OFFSET_PX * (1.0 - in_motion);
        let in_opacity = ease_out((in_t / 0.62).clamp(0.0, 1.0)).clamp(0.0, 1.0);
        // Keep a barely visible ghost of the outgoing page until the incoming
        // layer has passed the render mount threshold, without shifting either
        // phase's timing curve or creating meaningful visual overlap.
        if in_opacity <= PAGE_MOUNT_THRESHOLD {
            out_opacity = out_opacity.max(PAGE_SEAM_FLOOR_OPACITY);
        }
        PageTransitionSample {
            out_offset_x,
            out_opacity,
            in_offset_x,
            in_opacity,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct ContentSlide {
    offset_start: f32,
    started: Instant,
    duration: Duration,
    last_frame: u64,
}

impl ContentSlide {
    fn is_active(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started) < self.duration
    }

    fn sample(&self, now: Instant) -> (f32, f32) {
        let dur = self.duration.as_secs_f32();
        if dur <= 0.0 {
            return (0.0, 1.0);
        }
        let raw_t =
            (now.saturating_duration_since(self.started).as_secs_f32() / dur).clamp(0.0, 1.0);
        if raw_t >= 1.0 {
            return (0.0, 1.0);
        }
        let motion = ease_out(raw_t);
        let offset = self.offset_start * (1.0 - motion);
        let opacity = ease_out((raw_t / 0.82).clamp(0.0, 1.0)).clamp(0.0, 1.0);
        (offset, opacity)
    }
}

const ACCENT_TRANSITION_MS: u64 = 280;

#[derive(Debug, Clone, Copy)]
struct AccentTokensSnapshot {
    dark: bool,
    accent: Hsla,
    accent_hover: Hsla,
    accent_soft: Hsla,
    accent_contrast: Hsla,
}

impl AccentTokensSnapshot {
    fn from_palette(pal: &AppPalette) -> Self {
        Self {
            dark: pal.dark,
            accent: pal.accent,
            accent_hover: pal.accent_hover,
            accent_soft: pal.accent_soft,
            accent_contrast: pal.accent_contrast,
        }
    }

    fn apply_to(self, pal: &mut AppPalette) {
        pal.accent = self.accent;
        pal.accent_hover = self.accent_hover;
        pal.accent_soft = self.accent_soft;
        pal.accent_contrast = self.accent_contrast;
    }

    fn lerp(a: Self, b: Self, t: f32) -> Self {
        Self {
            dark: b.dark,
            accent: lerp_hsla(a.accent, b.accent, t),
            accent_hover: lerp_hsla(a.accent_hover, b.accent_hover, t),
            accent_soft: lerp_hsla(a.accent_soft, b.accent_soft, t),
            accent_contrast: lerp_hsla(a.accent_contrast, b.accent_contrast, t),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct AccentTransition {
    from: AccentTokensSnapshot,
    to: AccentTokensSnapshot,
    started: Instant,
    duration: Duration,
}

impl AccentTransition {
    fn is_active(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started) < self.duration
    }

    fn sample(&self, now: Instant) -> AccentTokensSnapshot {
        let p = timed_progress(self.started, self.duration, now);
        AccentTokensSnapshot::lerp(self.from, self.to, p)
    }
}

/// Interior-mutable 60fps animation registry stored on `AudioFlowApp`.
/// Views read interpolated values via `sample(...)` during render; if any animation
/// sampled on the current frame is in progress, `AudioFlowApp::render` requests the next frame.
/// Unmounted/off-page tracks automatically stop requesting frames (zero idle GPU/CPU load).
pub struct AnimState {
    reduce_motion: Cell<bool>,
    frame_id: Cell<u64>,
    frame_now: Cell<Instant>,
    tweens: RefCell<HashMap<String, Tween>>,
    springs: RefCell<HashMap<String, SpringTrack>>,
    filter_morph: RefCell<Option<FilterMorph>>,
    theme_ripple: RefCell<Option<ThemeRipple>>,
    retired_theme_images: RefCell<Vec<Arc<RenderImage>>>,
    refresh_spins: RefCell<HashMap<String, RefreshSpin>>,
    page_transition: RefCell<Option<PageTransition>>,
    content_slides: RefCell<HashMap<String, ContentSlide>>,
    last_accent_target: RefCell<Option<AccentTokensSnapshot>>,
    accent_transition: RefCell<Option<AccentTransition>>,
}

impl Default for AnimState {
    fn default() -> Self {
        Self::new()
    }
}

impl AnimState {
    pub fn new() -> Self {
        Self {
            reduce_motion: Cell::new(false),
            frame_id: Cell::new(0),
            frame_now: Cell::new(Instant::now()),
            tweens: RefCell::new(HashMap::new()),
            springs: RefCell::new(HashMap::new()),
            filter_morph: RefCell::new(None),
            theme_ripple: RefCell::new(None),
            retired_theme_images: RefCell::new(Vec::new()),
            refresh_spins: RefCell::new(HashMap::new()),
            page_transition: RefCell::new(None),
            content_slides: RefCell::new(HashMap::new()),
            last_accent_target: RefCell::new(None),
            accent_transition: RefCell::new(None),
        }
    }

    /// Marks the start of a render pass so `has_active()` only counts tracks visible this frame,
    /// caching a single `Instant::now()` timestamp for the frame and periodically pruning stale entries.
    pub fn begin_frame(&self) {
        let next_frame = self.frame_id.get().wrapping_add(1);
        self.frame_id.set(next_frame);
        let now = Instant::now();
        self.frame_now.set(now);
        if next_frame.is_multiple_of(256) {
            self.tweens
                .borrow_mut()
                .retain(|_, tw| next_frame.saturating_sub(tw.last_frame) < 256 || tw.is_active(now));
            self.springs
                .borrow_mut()
                .retain(|_, sp| next_frame.saturating_sub(sp.last_frame) < 256 || sp.active);
            self.refresh_spins.borrow_mut().retain(|_, sp| {
                next_frame.saturating_sub(sp.last_frame) < 256
                    || sp.stop_at.is_none_or(|stop| now < stop)
            });
            self.content_slides.borrow_mut().retain(|_, cs| {
                next_frame.saturating_sub(cs.last_frame) < 256 || cs.is_active(now)
            });
        }
    }

    /// Removes cached tweens and springs matching `predicate` and optionally resets `filter_morph`.
    /// Used on device switches so animations from Device A never interpolate into Device B.
    pub fn reset_matching(&self, predicate: impl Fn(&str) -> bool, reset_filter_morph: bool) {
        self.tweens.borrow_mut().retain(|k, _| !predicate(k));
        self.springs.borrow_mut().retain(|k, _| !predicate(k));
        if reset_filter_morph {
            *self.filter_morph.borrow_mut() = None;
        }
    }

    /// Syncs the OS/app reduced-motion preference once per frame from `cx.reduce_motion()`.
    pub fn set_reduce_motion(&self, reduce: bool) {
        self.reduce_motion.set(reduce);
    }

    /// Reads the smooth value for `key`, automatically starting a new tween from the
    /// current interpolated position whenever `target` changes.
    pub fn sample(&self, key: &str, target: f32, duration_ms: u64) -> f32 {
        let now = self.frame_now.get();
        let frame = self.frame_id.get();
        let duration = if self.reduce_motion.get() {
            Duration::ZERO
        } else {
            Duration::from_millis(duration_ms)
        };
        let mut map = self.tweens.borrow_mut();
        if let Some(existing) = map.get_mut(key) {
            if self.reduce_motion.get() {
                existing.from = target;
                existing.to = target;
                existing.started = now;
                existing.duration = Duration::ZERO;
                existing.last_frame = frame;
                return target;
            }
            if (existing.to - target).abs() > 1e-3 {
                let current = existing.value_at(now);
                *existing = Tween {
                    from: current,
                    to: target,
                    started: now,
                    duration,
                    last_frame: frame,
                };
            } else {
                existing.last_frame = frame;
            }
            existing.value_at(now)
        } else {
            // First observation snaps immediately (no unwanted entry motion on initial mount)
            map.insert(
                key.to_string(),
                Tween {
                    from: target,
                    to: target,
                    started: now,
                    duration: Duration::ZERO,
                    last_frame: frame,
                },
            );
            target
        }
    }

    /// Samples an analytic, velocity-preserving GPUI 0.3.0 spring for normalized values (`0..1` / indices).
    pub fn sample_spring(&self, key: &str, target: f32, preset: SpringPreset) -> f32 {
        self.sample_spring_with_epsilon(key, target, preset, 0.001, self.frame_now.get())
    }

    /// Synchronizes a spring to a manually dragged position without starting a new animation.
    /// The next `sample_spring` call can retarget from this exact position with zero velocity.
    pub fn set_spring_position(&self, key: &str, position: f32, preset: SpringPreset) {
        let now = self.frame_now.get();
        let frame = self.frame_id.get();
        let config = preset.config();
        let mut springs = self.springs.borrow_mut();
        if let Some(track) = springs.get_mut(key) {
            track.state.position = position;
            track.state.velocity = 0.0;
            track.target = position;
            track.config = config;
            track.last_tick = now;
            track.last_frame = frame;
            track.active = false;
        } else {
            springs.insert(
                key.to_string(),
                SpringTrack::settled(position, config, 0.001, now, frame),
            );
        }
    }

    /// Samples an analytic, velocity-preserving GPUI 0.3.0 spring for pixel coordinates.
    pub fn sample_spring_px(&self, key: &str, target: f32, preset: SpringPreset) -> f32 {
        self.sample_spring_with_epsilon(key, target, preset, 0.2, self.frame_now.get())
    }

    fn sample_spring_with_epsilon(
        &self,
        key: &str,
        target: f32,
        preset: SpringPreset,
        epsilon: f32,
        now: Instant,
    ) -> f32 {
        let config = preset.config();
        let reduce = self.reduce_motion.get();
        let frame = self.frame_id.get();
        let mut map = self.springs.borrow_mut();
        if let Some(track) = map.get_mut(key) {
            track.config = config;
            track.epsilon = epsilon;
            track.last_frame = frame;
            if reduce {
                *track = SpringTrack::settled(target, config, epsilon, now, frame);
                return target;
            }
            if (track.target - target).abs() > epsilon * 0.5 {
                // Advance to `now` first so retargeting preserves instantaneous velocity.
                let _ = track.advance(now);
                track.target = target;
                track.last_tick = now;
                track.active = !config.is_settled(track.state, target, epsilon);
            }
            track.advance(now)
        } else {
            // First observation snaps immediately (no unwanted entry motion on initial mount)
            map.insert(
                key.to_string(),
                SpringTrack::settled(target, config, epsilon, now, frame),
            );
            target
        }
    }

    /// Triggers a one-shot 0.0 -> 1.0 entrance animation.
    pub fn trigger_enter(&self, key: &str, duration_ms: u64) {
        let now = Instant::now();
        let duration = if self.reduce_motion.get() {
            Duration::ZERO
        } else {
            Duration::from_millis(duration_ms)
        };
        self.tweens.borrow_mut().insert(
            key.to_string(),
            Tween {
                from: 0.0,
                to: 1.0,
                started: now,
                duration,
                last_frame: self.frame_id.get(),
            },
        );
    }

    /// Reads an entrance tween's current progress (defaults to 1.0 if not triggered).
    pub fn enter_progress(&self, key: &str) -> f32 {
        let now = self.frame_now.get();
        let frame = self.frame_id.get();
        if let Some(tw) = self.tweens.borrow_mut().get_mut(key) {
            tw.last_frame = frame;
            if self.reduce_motion.get() {
                tw.from = tw.to;
                tw.started = now;
                tw.duration = Duration::ZERO;
                return tw.to;
            }
            tw.value_at(now)
        } else {
            1.0
        }
    }

    /// Smoothly morphs the DAC digital filter oscilloscope curve over 280ms.
    pub fn sample_filter_morph(&self, cur: DacFilter) -> (DacFilter, DacFilter, f32) {
        let now = self.frame_now.get();
        let frame = self.frame_id.get();
        let reduce = self.reduce_motion.get();
        let mut slot = self.filter_morph.borrow_mut();
        match *slot {
            Some(mut m) if m.cur == cur => {
                m.last_frame = frame;
                if reduce {
                    m.duration = Duration::ZERO;
                }
                *slot = Some(m);
                (m.prev, m.cur, m.progress(now))
            }
            Some(m) => {
                let duration = if reduce {
                    Duration::ZERO
                } else {
                    Duration::from_millis(280)
                };
                let next = FilterMorph {
                    prev: m.cur,
                    cur,
                    started: now,
                    duration,
                    last_frame: frame,
                };
                *slot = Some(next);
                (next.prev, next.cur, next.progress(now))
            }
            None => {
                *slot = Some(FilterMorph {
                    prev: cur,
                    cur,
                    started: now,
                    duration: Duration::ZERO,
                    last_frame: frame,
                });
                (cur, cur, 1.0)
            }
        }
    }

    pub fn trigger_theme_ripple(
        &self,
        origin_x: f32,
        origin_y: f32,
        old_bg: Hsla,
        accent: Hsla,
        old_frame: Option<Arc<RenderImage>>,
        captured_viewport: (f32, f32),
    ) {
        if let Some(prev) = self.theme_ripple.borrow_mut().take() {
            if let Some(img) = prev.old_frame {
                self.retired_theme_images.borrow_mut().push(img);
            }
        }
        if self.reduce_motion.get() {
            if let Some(img) = old_frame {
                self.retired_theme_images.borrow_mut().push(img);
            }
            return;
        }
        *self.theme_ripple.borrow_mut() = Some(ThemeRipple {
            origin_x,
            origin_y,
            old_bg,
            accent,
            old_frame,
            captured_viewport,
            start_frac: 0.0,
            target_frac: 1.0,
            started: None,
            duration: Duration::from_millis(400),
        });
    }

    /// Smoothly retargets an in-flight theme ripple (e.g. reversing from expand to
    /// retract or resuming expand) without capturing a dirty mid-transition frame.
    /// Returns `true` if an active ripple was retargeted.
    pub fn retarget_theme_ripple(&self, target_frac: f32, accent: Hsla) -> bool {
        if self.reduce_motion.get() {
            self.cancel_theme_ripple();
            return false;
        }
        let now = Instant::now();
        let mut slot = self.theme_ripple.borrow_mut();
        let Some(r) = slot.as_mut() else {
            return false;
        };
        if !r.is_active(now) {
            if let Some(done) = slot.take() {
                if let Some(img) = done.old_frame {
                    self.retired_theme_images.borrow_mut().push(img);
                }
            }
            return false;
        }
        let cur = if r.started.is_some() {
            r.radius_fraction(now)
        } else {
            r.start_frac
        };
        let dist = (target_frac - cur).abs();
        r.start_frac = cur;
        r.target_frac = target_frac;
        r.accent = accent;
        r.started = Some(now);
        r.duration = Duration::from_millis((400.0 * dist.sqrt()).clamp(80.0, 400.0) as u64);
        true
    }

    pub fn active_theme_ripple(&self) -> Option<(ThemeRipple, f32)> {
        let now = self.frame_now.get();
        let mut slot = self.theme_ripple.borrow_mut();
        let active = slot.as_ref().is_some_and(|r| r.is_active(now));
        if active {
            let r = slot.as_mut()?;
            let frac = r.radius_fraction(now);
            Some((r.clone(), frac))
        } else {
            if let Some(done) = slot.take() {
                if let Some(img) = done.old_frame {
                    self.retired_theme_images.borrow_mut().push(img);
                }
            }
            None
        }
    }

    /// Peeks the current active theme ripple without mutating or stamping it,
    /// allowing child views (such as the title-bar icon fallback) to stay locked
    /// to the exact same progress clock.
    pub fn peek_theme_ripple(&self) -> Option<(bool, f32)> {
        let now = self.frame_now.get();
        let slot = self.theme_ripple.borrow();
        let r = slot.as_ref()?;
        if !r.is_active(now) {
            return None;
        }
        let mut copy = r.clone();
        let frac = copy.radius_fraction(now);
        Some((copy.old_frame.is_some(), frac))
    }

    pub fn cancel_theme_ripple(&self) {
        if let Some(prev) = self.theme_ripple.borrow_mut().take() {
            if let Some(img) = prev.old_frame {
                self.retired_theme_images.borrow_mut().push(img);
            }
        }
    }

    pub fn take_retired_theme_images(&self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut *self.retired_theme_images.borrow_mut())
    }

    /// Starts a dual-layer cross-transition between two top-level `ActivePage`s.
    /// If navigating directly back to the outgoing page mid-flight, reverses smoothly
    /// from the current progress so rapid toggles stay physically continuous.
    pub fn trigger_page_transition(
        &self,
        from: ActivePage,
        to: ActivePage,
        dir: PageTransitionDir,
        duration_ms: u64,
    ) {
        if from == to || self.reduce_motion.get() || duration_ms == 0 {
            *self.page_transition.borrow_mut() = None;
            return;
        }
        let now = Instant::now();
        let duration = Duration::from_millis(duration_ms);
        let mut slot = self.page_transition.borrow_mut();
        let started = if let Some(prev) = *slot {
            if prev.is_active(now) && prev.from == to && prev.to == from {
                let prev_t = prev.raw_progress(now);
                if prev_t < PAGE_IN_START_T {
                    // The cancelled destination hasn't appeared yet: jump straight into
                    // the incoming phase so the original page smoothly settles back in
                    // without flashing the cancelled page.
                    let remaining_exit = (1.0 - prev_t / PAGE_IN_START_T).clamp(0.0, 0.85);
                    let rev_t = PAGE_IN_START_T + (1.0 - PAGE_IN_START_T) * remaining_exit;
                    let rev_elapsed = duration.mul_f32(rev_t.clamp(0.0, 1.0));
                    now.checked_sub(rev_elapsed).unwrap_or(now)
                } else {
                    now
                }
            } else {
                now
            }
        } else {
            now
        };
        *slot = Some(PageTransition {
            from,
            to,
            dir,
            started,
            duration,
        });
    }

    pub fn cancel_page_transition(&self) {
        *self.page_transition.borrow_mut() = None;
    }

    /// Returns the active top-level page transition and its current frame sample,
    /// automatically clearing the track once completed or when reduced motion is active.
    pub fn active_page_transition(&self) -> Option<(PageTransition, PageTransitionSample)> {
        if self.reduce_motion.get() {
            *self.page_transition.borrow_mut() = None;
            return None;
        }
        let now = self.frame_now.get();
        let mut slot = self.page_transition.borrow_mut();
        match *slot {
            Some(tr) if tr.is_active(now) => Some((tr, tr.sample(now))),
            Some(_) => {
                *slot = None;
                None
            }
            None => None,
        }
    }

    /// Starts a one-shot directional slide + fade entrance animation for sub-pages
    /// (e.g. settings sections or device dashboard switches).
    pub fn trigger_content_slide(&self, key: &str, offset_start: f32, duration_ms: u64) {
        if self.reduce_motion.get() || duration_ms == 0 {
            self.content_slides.borrow_mut().remove(key);
            return;
        }
        self.content_slides.borrow_mut().insert(
            key.to_string(),
            ContentSlide {
                offset_start,
                started: Instant::now(),
                duration: Duration::from_millis(duration_ms),
                last_frame: self.frame_id.get(),
            },
        );
    }

    pub fn cancel_content_slide(&self, key: &str) {
        self.content_slides.borrow_mut().remove(key);
    }

    /// Samples a content slide's `(offset_px, opacity)` for the current frame.
    pub fn sample_content_slide(&self, key: &str) -> (f32, f32) {
        if self.reduce_motion.get() {
            self.content_slides.borrow_mut().remove(key);
            return (0.0, 1.0);
        }
        let now = self.frame_now.get();
        let frame = self.frame_id.get();
        let mut map = self.content_slides.borrow_mut();
        if let Some(slide) = map.get_mut(key) {
            if slide.is_active(now) {
                slide.last_frame = frame;
                return slide.sample(now);
            }
            map.remove(key);
        }
        (0.0, 1.0)
    }

    pub fn trigger_refresh_spin(&self, key: &str) {
        if self.reduce_motion.get() {
            return;
        }
        let now = Instant::now();
        let frame = self.frame_id.get();
        let mut map = self.refresh_spins.borrow_mut();
        match map.get_mut(key) {
            Some(cur) if cur.stop_at.is_none_or(|stop| now < stop) => {
                let elapsed = now.saturating_duration_since(cur.started).as_secs_f32();
                let next_turn = (elapsed / REFRESH_TURN_SECS).floor() + 1.0;
                cur.stop_at =
                    Some(cur.started + Duration::from_secs_f32(next_turn * REFRESH_TURN_SECS));
                cur.last_frame = frame;
            }
            _ => {
                map.insert(
                    key.to_string(),
                    RefreshSpin {
                        started: now,
                        stop_at: Some(now + Duration::from_secs_f32(REFRESH_TURN_SECS)),
                        last_frame: frame,
                    },
                );
            }
        }
    }

    /// Returns the current clockwise rotation angle in radians while refreshing or finishing
    /// the current revolution; returns `None` once idle or when reduced motion is active.
    pub fn refresh_spin_angle(&self, key: &str, busy: bool) -> Option<f32> {
        if self.reduce_motion.get() {
            self.refresh_spins.borrow_mut().remove(key);
            return None;
        }
        let now = self.frame_now.get();
        let frame = self.frame_id.get();
        let mut map = self.refresh_spins.borrow_mut();
        if busy {
            let cur = map.entry(key.to_string()).or_insert(RefreshSpin {
                started: now,
                stop_at: None,
                last_frame: frame,
            });
            cur.stop_at = None;
            cur.last_frame = frame;
            let elapsed = now.saturating_duration_since(cur.started).as_secs_f32();
            return Some((elapsed / REFRESH_TURN_SECS) * std::f32::consts::TAU);
        }

        if let Some(cur) = map.get_mut(key) {
            cur.last_frame = frame;
            let elapsed = now.saturating_duration_since(cur.started).as_secs_f32();
            let stop_at = match cur.stop_at {
                Some(t) => t,
                None => {
                    let turns = (elapsed / REFRESH_TURN_SECS).ceil().max(1.0);
                    let t = cur.started + Duration::from_secs_f32(turns * REFRESH_TURN_SECS);
                    cur.stop_at = Some(t);
                    t
                }
            };
            if now < stop_at {
                return Some((elapsed / REFRESH_TURN_SECS) * std::f32::consts::TAU);
            }
            map.remove(key);
        }
        None
    }

    /// Smoothly cross-fades `AppPalette`'s accent tokens whenever the user changes
    /// the accent color within the same light/dark theme, automatically retargeting
    /// on rapid clicks and snapping immediately on dark/light theme switches or
    /// reduced-motion mode.
    pub fn sample_accent_palette(&self, mut pal: AppPalette) -> AppPalette {
        let now = self.frame_now.get();
        let target = AccentTokensSnapshot::from_palette(&pal);
        let reduce = self.reduce_motion.get();

        let mut last_slot = self.last_accent_target.borrow_mut();
        let mut tr_slot = self.accent_transition.borrow_mut();

        match *last_slot {
            None => {
                *last_slot = Some(target);
                *tr_slot = None;
                return pal;
            }
            Some(prev) => {
                let colors_changed = prev.accent != target.accent
                    || prev.accent_hover != target.accent_hover
                    || prev.accent_soft != target.accent_soft
                    || prev.accent_contrast != target.accent_contrast;
                if prev.dark != target.dark || reduce {
                    *last_slot = Some(target);
                    *tr_slot = None;
                    return pal;
                }
                if colors_changed {
                    let current = tr_slot
                        .as_ref()
                        .filter(|tr| tr.is_active(now))
                        .map(|tr| tr.sample(now))
                        .unwrap_or(prev);
                    *last_slot = Some(target);
                    *tr_slot = Some(AccentTransition {
                        from: current,
                        to: target,
                        started: now,
                        duration: Duration::from_millis(ACCENT_TRANSITION_MS),
                    });
                }
            }
        }

        if let Some(tr) = *tr_slot {
            if tr.is_active(now) {
                tr.sample(now).apply_to(&mut pal);
            } else {
                *tr_slot = None;
            }
        }
        pal
    }

    /// Returns true if any animation sampled on the current frame needs another frame.
    /// Uses `frame_now` so sampling and continuation checks share the exact same timestamp,
    /// preventing penultimate-frame freezes.
    pub fn has_active(&self) -> bool {
        let now = self.frame_now.get();
        let frame = self.frame_id.get();
        if self
            .tweens
            .borrow()
            .values()
            .any(|tw| tw.last_frame == frame && tw.is_active(now))
        {
            return true;
        }
        if self
            .springs
            .borrow()
            .values()
            .any(|sp| sp.last_frame == frame && sp.active)
        {
            return true;
        }
        if self
            .filter_morph
            .borrow()
            .is_some_and(|m| m.last_frame == frame && m.is_active(now))
        {
            return true;
        }
        if self
            .theme_ripple
            .borrow()
            .as_ref()
            .is_some_and(|r| r.is_active(now))
        {
            return true;
        }
        if self
            .refresh_spins
            .borrow()
            .values()
            .any(|s| s.last_frame == frame && s.stop_at.is_none_or(|stop| now < stop))
        {
            return true;
        }
        if self
            .page_transition
            .borrow()
            .is_some_and(|tr| tr.is_active(now))
        {
            return true;
        }
        if self
            .content_slides
            .borrow()
            .values()
            .any(|cs| cs.last_frame == frame && cs.is_active(now))
        {
            return true;
        }
        if self
            .accent_transition
            .borrow()
            .is_some_and(|tr| tr.is_active(now))
        {
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_spin_expiry_does_not_panic() {
        let anim = AnimState::new();
        anim.begin_frame();
        // Seed an already-expired spin to ensure clearing never double-borrows RefCell.
        anim.refresh_spins.borrow_mut().insert(
            "sidebar".into(),
            RefreshSpin {
                started: Instant::now() - Duration::from_secs(2),
                stop_at: Some(Instant::now() - Duration::from_secs(1)),
                last_frame: anim.frame_id.get(),
            },
        );
        assert!(anim.refresh_spin_angle("sidebar", false).is_none());
        assert!(!anim.has_active());
    }

    #[test]
    fn refresh_spin_continues_while_busy_and_settles() {
        let anim = AnimState::new();
        anim.begin_frame();
        anim.trigger_refresh_spin("sidebar");
        assert!(anim.refresh_spin_angle("sidebar", true).is_some());
        assert!(anim.has_active());
        // After busy ends, it finishes the current revolution without panicking.
        assert!(anim.refresh_spin_angle("sidebar", false).is_some());
        // Navigating away (new frame without sampling) immediately stops requesting frames.
        anim.begin_frame();
        assert!(!anim.has_active());
    }

    #[test]
    fn spring_retargets_preserving_velocity_and_settles() {
        let anim = AnimState::new();
        let t0 = Instant::now();
        // First observation snaps immediately.
        assert_eq!(
            anim.sample_spring_with_epsilon("sw", 0.0, SpringPreset::Bouncy, 0.001, t0),
            0.0
        );
        assert!(!anim.has_active());

        // Retarget to 1.0 -> spring becomes active and moves forward.
        let _ = anim.sample_spring_with_epsilon("sw", 1.0, SpringPreset::Bouncy, 0.001, t0);
        assert!(anim.has_active());
        let mid = anim.sample_spring_with_epsilon(
            "sw",
            1.0,
            SpringPreset::Bouncy,
            0.001,
            t0 + Duration::from_millis(40),
        );
        assert!(mid > 0.1 && mid < 1.2);

        // Retarget back to 0.0 mid-flight and advance until settled.
        let mut t = t0 + Duration::from_millis(40);
        let mut val = anim.sample_spring_with_epsilon("sw", 0.0, SpringPreset::Bouncy, 0.001, t);
        for _ in 0..80 {
            t += Duration::from_millis(16);
            val = anim.sample_spring_with_epsilon("sw", 0.0, SpringPreset::Bouncy, 0.001, t);
            if !anim.has_active() {
                break;
            }
        }
        assert!(!anim.has_active());
        assert!((val - 0.0).abs() < 1e-3);
    }

    #[test]
    fn spring_respects_reduce_motion() {
        let anim = AnimState::new();
        anim.set_reduce_motion(true);
        let t0 = Instant::now();
        assert_eq!(
            anim.sample_spring_with_epsilon("tab", 0.0, SpringPreset::Snappy, 0.001, t0),
            0.0
        );
        assert_eq!(
            anim.sample_spring_with_epsilon("tab", 2.0, SpringPreset::Snappy, 0.001, t0),
            2.0
        );
        assert!(!anim.has_active());
    }

    #[test]
    fn theme_ripple_starts_at_zero_retargets_and_respects_reduce_motion() {
        let anim = AnimState::new();
        anim.begin_frame();
        let bg = Hsla::default();
        let accent = Hsla::default();

        anim.trigger_theme_ripple(100.0, 20.0, bg, accent, None, (1000.0, 700.0));
        // Frame 0 stamps `started` on first sample so initial radius is always exact 0.0.
        let (_, p0) = anim
            .active_theme_ripple()
            .expect("ripple should be active on frame 0");
        assert_eq!(p0, 0.0);
        assert!(anim.has_active());

        // Retargeting mid-flight reverses the single active circle without spawning a second.
        assert!(anim.retarget_theme_ripple(0.0, accent));
        let (retracted, _) = anim.active_theme_ripple().expect("still active");
        assert_eq!(retracted.target_frac, 0.0);

        // Enabling reduce_motion immediately cancels any in-flight retarget.
        anim.set_reduce_motion(true);
        assert!(!anim.retarget_theme_ripple(1.0, accent));
        assert!(anim.active_theme_ripple().is_none());
    }

    #[test]
    fn page_transition_animates_reverses_and_respects_reduce_motion() {
        let anim = AnimState::new();
        anim.begin_frame();

        anim.trigger_page_transition(
            ActivePage::Device,
            ActivePage::Settings,
            PageTransitionDir::Forward,
            PAGE_TRANSITION_MS,
        );
        let (tr, sample) = anim
            .active_page_transition()
            .expect("page transition should be active");
        assert_eq!(tr.from, ActivePage::Device);
        assert_eq!(tr.to, ActivePage::Settings);
        assert!(sample.in_offset_x >= 0.0 && sample.in_offset_x <= PAGE_IN_OFFSET_PX);
        assert!(sample.out_offset_x <= 0.0 && sample.out_offset_x >= -PAGE_OUT_OFFSET_PX);
        assert!(anim.has_active());

        // Mid-flight reversal swaps from/to and stays active smoothly without flashing
        // the cancelled destination page.
        anim.trigger_page_transition(
            ActivePage::Settings,
            ActivePage::Device,
            PageTransitionDir::Backward,
            PAGE_TRANSITION_MS,
        );
        let (rev, rev_sample) = anim
            .active_page_transition()
            .expect("reversed transition should be active");
        assert_eq!(rev.from, ActivePage::Settings);
        assert_eq!(rev.to, ActivePage::Device);
        assert!(rev_sample.in_offset_x <= 0.0);
        assert_eq!(rev_sample.out_opacity, 0.0);
        assert!(rev_sample.in_opacity > 0.0);

        // Reduced motion immediately cancels active page transitions.
        anim.set_reduce_motion(true);
        assert!(anim.active_page_transition().is_none());
        anim.trigger_page_transition(
            ActivePage::Device,
            ActivePage::Peq,
            PageTransitionDir::Forward,
            PAGE_TRANSITION_MS,
        );
        assert!(anim.active_page_transition().is_none());
    }

    #[test]
    fn page_transition_avoids_simultaneous_visual_overlap() {
        let started = Instant::now();
        let tr = PageTransition {
            from: ActivePage::Device,
            to: ActivePage::Peq,
            dir: PageTransitionDir::Forward,
            started,
            duration: Duration::from_millis(PAGE_TRANSITION_MS),
        };
        for ms in (0..=PAGE_TRANSITION_MS).step_by(5) {
            let now = started + Duration::from_millis(ms);
            let s = tr.sample(now);
            let overlap = s.out_opacity.min(s.in_opacity);
            assert!(
                overlap <= 0.05,
                "pages visually overlapped at {}ms: out={} in={}",
                ms,
                s.out_opacity,
                s.in_opacity
            );
            assert!(
                s.out_opacity > 0.005 || s.in_opacity > 0.005,
                "transition flashed empty chrome at {}ms: out={} in={}",
                ms,
                s.out_opacity,
                s.in_opacity
            );
        }
        // Outgoing page must already be completely cleared early in the transition.
        let after_exit = tr.sample(started + Duration::from_millis(65));
        assert_eq!(after_exit.out_opacity, 0.0);
        assert!(after_exit.in_opacity > 0.25);

        let end = tr.sample(started + Duration::from_millis(PAGE_TRANSITION_MS));
        assert_eq!(end.out_opacity, 0.0);
        assert_eq!(end.in_opacity, 1.0);
        assert_eq!(end.in_offset_x, 0.0);
    }

    #[test]
    fn content_slide_samples_and_stops_when_unmounted() {
        let anim = AnimState::new();
        anim.begin_frame();
        assert_eq!(anim.sample_content_slide("settings-section"), (0.0, 1.0));
        assert!(!anim.has_active());

        anim.trigger_content_slide("settings-section", 14.0, 180);
        let (offset, opacity) = anim.sample_content_slide("settings-section");
        assert!((0.0..=14.0).contains(&offset));
        assert!((0.0..=1.0).contains(&opacity));
        assert!(anim.has_active());

        // Advancing to a frame where the view does not sample immediately stops requesting frames.
        anim.begin_frame();
        assert!(!anim.has_active());

        // Reduced motion snaps to settled state.
        anim.set_reduce_motion(true);
        anim.trigger_content_slide("settings-section", 14.0, 180);
        assert_eq!(anim.sample_content_slide("settings-section"), (0.0, 1.0));
    }

    #[test]
    fn accent_palette_transitions_smoothly_and_snaps_on_theme_or_reduce_motion() {
        let anim = AnimState::new();
        anim.begin_frame();
        let blue = AppPalette::resolve_with_accent("dark", "none", "blue", false);
        let emerald = AppPalette::resolve_with_accent("dark", "none", "emerald", false);
        let rose = AppPalette::resolve_with_accent("dark", "none", "rose", false);
        let light_rose = AppPalette::resolve_with_accent("light", "none", "rose", false);

        // First call initializes without animating
        let p0 = anim.sample_accent_palette(blue);
        assert_eq!(p0.accent, blue.accent);
        assert!(!anim.has_active());

        // Switching accent in same theme starts smooth cross-fade
        let p1 = anim.sample_accent_palette(emerald);
        assert!(anim.has_active());
        assert_eq!(p1.accent, blue.accent);

        // Mid-transition sample blends between blue and emerald
        let t_mid = anim.frame_now.get() + Duration::from_millis(120);
        anim.frame_now.set(t_mid);
        let p_mid = anim.sample_accent_palette(emerald);
        assert_ne!(p_mid.accent, blue.accent);
        assert_ne!(p_mid.accent, emerald.accent);

        // Rapid retarget mid-flight starts seamlessly from the current blended color
        let p_retarget = anim.sample_accent_palette(rose);
        assert_eq!(p_retarget.accent, p_mid.accent);
        assert!(anim.has_active());

        // Switching dark -> light snaps immediately (theme ripple owns it)
        let p_light = anim.sample_accent_palette(light_rose);
        assert_eq!(p_light.accent, light_rose.accent);
        assert!(!anim.has_active());

        // Reduced motion snaps immediately
        anim.set_reduce_motion(true);
        let light_blue = AppPalette::resolve_with_accent("light", "none", "blue", false);
        let p_rm = anim.sample_accent_palette(light_blue);
        assert_eq!(p_rm.accent, light_blue.accent);
        assert!(!anim.has_active());
    }
}
