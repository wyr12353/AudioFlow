use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use audioflow_core::model::DacFilter;
use gpui_kit::{Hsla, RenderImage, SpringConfig, SpringState};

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

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ThemeRippleStage {
    /// First render frame: paints the captured frame 100% opaque (radius 0) so the
    /// DirectComposition swap chain covers the entire window before DWM flips dark mode.
    Armed,
    /// Second render frame: DWM dark mode flips silently behind the opaque snapshot,
    /// and the expansion clock starts at `t = 0` so DWM finishes compositing before
    /// the circular cutout opens on the following frame.
    ReadyToLaunch,
    /// Actively expanding forward from `0.0 -> 1.0`.
    Running { started: Instant },
}

#[derive(Clone)]
pub struct ThemeRipple {
    pub origin_x: f32,
    pub origin_y: f32,
    pub old_bg: Hsla,
    pub accent: Hsla,
    pub old_frame: Option<Arc<RenderImage>>,
    pub captured_viewport: (f32, f32),
    pub stage: ThemeRippleStage,
    pub duration: Duration,
}

impl ThemeRipple {
    pub fn radius_fraction(&self, now: Instant) -> f32 {
        let ThemeRippleStage::Running { started } = self.stage else {
            return 0.0;
        };
        let elapsed = now.saturating_duration_since(started).as_secs_f32();
        let dur = self.duration.as_secs_f32().max(0.001);
        if elapsed >= dur {
            1.0
        } else {
            // Crisp ease-out expansion: immediate responsive launch from the clicked
            // button, graceful deceleration into the far corner (never reverses).
            ease_out(elapsed / dur).clamp(0.0, 1.0)
        }
    }

    pub fn is_active(&self, now: Instant) -> bool {
        match self.stage {
            ThemeRippleStage::Armed | ThemeRippleStage::ReadyToLaunch => true,
            ThemeRippleStage::Running { started } => {
                now.saturating_duration_since(started) < self.duration
            }
        }
    }

    pub fn is_pre_launch(&self) -> bool {
        matches!(
            self.stage,
            ThemeRippleStage::Armed | ThemeRippleStage::ReadyToLaunch
        )
    }
}

#[derive(Debug, Clone, Copy)]
struct RefreshSpin {
    started: Instant,
    stop_at: Option<Instant>,
    last_frame: u64,
}

const REFRESH_TURN_SECS: f32 = 0.72;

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
        let stage = if old_frame.is_some() {
            ThemeRippleStage::Armed
        } else {
            ThemeRippleStage::Running {
                started: Instant::now(),
            }
        };
        *self.theme_ripple.borrow_mut() = Some(ThemeRipple {
            origin_x,
            origin_y,
            old_bg,
            accent,
            old_frame,
            captured_viewport,
            stage,
            duration: Duration::from_millis(380),
        });
    }

    /// Returns `true` if a ripple has been armed for an upcoming frame but has not
    /// yet flipped DWM dark mode or opened its circular cutout.
    pub fn is_theme_ripple_pre_launch(&self) -> bool {
        self.theme_ripple
            .borrow()
            .as_ref()
            .is_some_and(ThemeRipple::is_pre_launch)
    }

    /// Advances the active theme ripple state machine for the current frame.
    ///
    /// Returns `(ripple, radius_fraction, should_flush_dwm_dark)` when active.
    /// `should_flush_dwm_dark` becomes `true` exactly once on the frame immediately
    /// after the opaque snapshot has presented, so DWM flips Mica/Acrylic silently
    /// behind the opaque cover before the reveal hole opens.
    pub fn advance_theme_ripple(&self) -> Option<(ThemeRipple, f32, bool)> {
        if self.reduce_motion.get() {
            self.cancel_theme_ripple();
            return None;
        }
        let now = self.frame_now.get();
        let mut slot = self.theme_ripple.borrow_mut();
        let mut should_flush_dwm = false;
        let active = match slot.as_mut() {
            Some(r) => match r.stage {
                ThemeRippleStage::Armed => {
                    r.stage = ThemeRippleStage::ReadyToLaunch;
                    true
                }
                ThemeRippleStage::ReadyToLaunch => {
                    r.stage = ThemeRippleStage::Running { started: now };
                    should_flush_dwm = true;
                    true
                }
                ThemeRippleStage::Running { .. } => r.is_active(now),
            },
            None => false,
        };
        if active {
            let r = slot.as_ref()?.clone();
            let frac = r.radius_fraction(now);
            Some((r, frac, should_flush_dwm))
        } else {
            if let Some(done) = slot.take() {
                if let Some(img) = done.old_frame {
                    self.retired_theme_images.borrow_mut().push(img);
                }
            }
            None
        }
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

    pub fn trigger_refresh_spin(&self, key: &str) {
        if self.reduce_motion.get() {
            return;
        }
        let now = Instant::now();
        let frame = self.frame_id.get();
        let mut map = self.refresh_spins.borrow_mut();
        match map.get_mut(key) {
            Some(cur) => {
                let elapsed = now.saturating_duration_since(cur.started).as_secs_f32();
                let next_turn = (elapsed / REFRESH_TURN_SECS).floor() + 1.0;
                cur.stop_at =
                    Some(cur.started + Duration::from_secs_f32(next_turn * REFRESH_TURN_SECS));
                cur.last_frame = frame;
            }
            None => {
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
    fn theme_ripple_expands_forward_and_respects_reduce_motion() {
        let anim = AnimState::new();
        anim.begin_frame();
        let bg = Hsla::default();
        let accent = Hsla::default();
        let dummy = Arc::new(RenderImage::new(vec![image::Frame::new(
            image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 0, 255])),
        )]));

        anim.trigger_theme_ripple(100.0, 20.0, bg, accent, Some(dummy.clone()), (1000.0, 700.0));
        assert!(anim.is_theme_ripple_pre_launch());
        assert!(anim.has_active());

        // Frame 1: opaque cover presented before DWM flips dark mode.
        let (_, p1, flush1) = anim.advance_theme_ripple().expect("frame 1 active");
        assert_eq!(p1, 0.0);
        assert!(!flush1);
        assert!(anim.is_theme_ripple_pre_launch());

        // Frame 2: DWM dark mode flushes silently behind opaque cover; clock starts at 0.
        let (_, p2, flush2) = anim.advance_theme_ripple().expect("frame 2 active");
        assert_eq!(p2, 0.0);
        assert!(flush2);
        assert!(!anim.is_theme_ripple_pre_launch());

        // Rapid re-trigger starts a fresh forward wave and retires the previous snapshot.
        anim.trigger_theme_ripple(100.0, 20.0, bg, accent, Some(dummy), (1000.0, 700.0));
        assert_eq!(anim.take_retired_theme_images().len(), 1);
        assert!(anim.is_theme_ripple_pre_launch());

        // Enabling reduce_motion cancels immediately and retires the snapshot.
        anim.set_reduce_motion(true);
        assert!(anim.advance_theme_ripple().is_none());
        assert_eq!(anim.take_retired_theme_images().len(), 1);
        assert!(!anim.has_active());
    }
}
