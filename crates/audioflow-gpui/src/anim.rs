use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use audioflow_core::model::DacFilter;
use gpui_kit::Hsla;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Easing {
    /// CSS `cubic-bezier(0.22, 1, 0.36, 1)` (`--ease-out`)
    EaseOut,
    /// CSS `cubic-bezier(0.34, 1.35, 0.64, 1)` (`--ease-spring`)
    Spring,
}

/// Evaluates a 1D cubic Bezier curve `B(u)` for control points `(0,0), (x1,y1), (x2,y2), (1,1)`
/// using 6 Newton-Raphson iterations to solve `x(u) = t`, then returning `y(u)`.
fn cubic_bezier(t: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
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

pub fn eval_easing(easing: Easing, t: f32) -> f32 {
    match easing {
        Easing::EaseOut => cubic_bezier(t, 0.22, 1.0, 0.36, 1.0),
        Easing::Spring => cubic_bezier(t, 0.34, 1.35, 0.64, 1.0),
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
    easing: Easing,
}

impl Tween {
    fn value_at(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.started).as_secs_f32();
        let dur = self.duration.as_secs_f32().max(0.001);
        if elapsed >= dur {
            self.to
        } else {
            let p = eval_easing(self.easing, elapsed / dur);
            lerp_f32(self.from, self.to, p)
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
}

impl FilterMorph {
    pub fn progress(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.started).as_secs_f32();
        let dur = self.duration.as_secs_f32().max(0.001);
        if elapsed >= dur {
            1.0
        } else {
            eval_easing(Easing::EaseOut, elapsed / dur)
        }
    }

    pub fn is_active(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started) < self.duration
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ThemeRipple {
    pub origin_x: f32,
    pub origin_y: f32,
    pub old_bg: Hsla,
    pub accent: Hsla,
    pub started: Instant,
    pub duration: Duration,
}

impl ThemeRipple {
    pub fn progress(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.started).as_secs_f32();
        let dur = self.duration.as_secs_f32().max(0.001);
        if elapsed >= dur {
            1.0
        } else {
            eval_easing(Easing::EaseOut, elapsed / dur)
        }
    }

    pub fn is_active(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started) < self.duration
    }
}

#[derive(Debug, Clone, Copy)]
struct RefreshSpin {
    started: Instant,
    stop_at: Option<Instant>,
}

const REFRESH_TURN_SECS: f32 = 0.72;

/// Interior-mutable 60fps animation registry stored on `AudioFlowApp`.
/// Views read interpolated values via `sample(...)` during render; if any animation
/// is in progress, `AudioFlowApp::render` requests the next animation frame.
/// When all animations settle, 0 frames are requested (zero idle GPU/CPU load).
pub struct AnimState {
    tweens: RefCell<HashMap<String, Tween>>,
    filter_morph: RefCell<Option<FilterMorph>>,
    theme_ripple: RefCell<Option<ThemeRipple>>,
    refresh_spin: RefCell<Option<RefreshSpin>>,
}

impl Default for AnimState {
    fn default() -> Self {
        Self::new()
    }
}

impl AnimState {
    pub fn new() -> Self {
        Self {
            tweens: RefCell::new(HashMap::new()),
            filter_morph: RefCell::new(None),
            theme_ripple: RefCell::new(None),
            refresh_spin: RefCell::new(None),
        }
    }

    /// Reads the smooth value for `key`, automatically starting a new tween from the
    /// current interpolated position whenever `target` changes.
    pub fn sample(&self, key: &str, target: f32, duration_ms: u64, easing: Easing) -> f32 {
        let now = Instant::now();
        let mut map = self.tweens.borrow_mut();
        if let Some(existing) = map.get_mut(key) {
            if (existing.to - target).abs() > 1e-3 {
                let current = existing.value_at(now);
                *existing = Tween {
                    from: current,
                    to: target,
                    started: now,
                    duration: Duration::from_millis(duration_ms),
                    easing,
                };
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
                    easing,
                },
            );
            target
        }
    }

    /// Triggers a one-shot 0.0 -> 1.0 entrance animation (for modals, popovers, toasts).
    pub fn trigger_enter(&self, key: &str, duration_ms: u64) {
        self.trigger_from_to(key, 0.0, 1.0, duration_ms, Easing::EaseOut);
    }

    /// Starts a tween explicitly from `from` to `to`.
    pub fn trigger_from_to(
        &self,
        key: &str,
        from: f32,
        to: f32,
        duration_ms: u64,
        easing: Easing,
    ) {
        let now = Instant::now();
        self.tweens.borrow_mut().insert(
            key.to_string(),
            Tween {
                from,
                to,
                started: now,
                duration: Duration::from_millis(duration_ms),
                easing,
            },
        );
    }

    /// Smoothly animates an existing tween from its current interpolated value to `to`
    /// (if no tween exists yet, starts from `1.0 - to` so enter/exit still animates).
    pub fn animate_to(&self, key: &str, to: f32, duration_ms: u64, easing: Easing) {
        let now = Instant::now();
        let mut map = self.tweens.borrow_mut();
        let current = map
            .get(key)
            .map(|tw| tw.value_at(now))
            .unwrap_or(1.0 - to);
        map.insert(
            key.to_string(),
            Tween {
                from: current,
                to,
                started: now,
                duration: Duration::from_millis(duration_ms),
                easing,
            },
        );
    }

    /// Reads an entrance tween's current progress (defaults to 1.0 if not triggered).
    pub fn enter_progress(&self, key: &str) -> f32 {
        let now = Instant::now();
        self.tweens
            .borrow()
            .get(key)
            .map(|tw| tw.value_at(now))
            .unwrap_or(1.0)
    }

    /// Smoothly morphs the DAC digital filter oscilloscope curve over 280ms.
    pub fn sample_filter_morph(&self, cur: DacFilter) -> (DacFilter, DacFilter, f32) {
        let now = Instant::now();
        let mut slot = self.filter_morph.borrow_mut();
        match *slot {
            Some(m) if m.cur == cur => (m.prev, m.cur, m.progress(now)),
            Some(m) => {
                let next = FilterMorph {
                    prev: m.cur,
                    cur,
                    started: now,
                    duration: Duration::from_millis(280),
                };
                *slot = Some(next);
                (next.prev, next.cur, 0.0)
            }
            None => {
                *slot = Some(FilterMorph {
                    prev: cur,
                    cur,
                    started: now,
                    duration: Duration::ZERO,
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
    ) {
        *self.theme_ripple.borrow_mut() = Some(ThemeRipple {
            origin_x,
            origin_y,
            old_bg,
            accent,
            started: Instant::now(),
            duration: Duration::from_millis(460),
        });
    }

    pub fn active_theme_ripple(&self) -> Option<(ThemeRipple, f32)> {
        let now = Instant::now();
        let mut slot = self.theme_ripple.borrow_mut();
        let r = (*slot)?;
        if r.is_active(now) {
            Some((r, r.progress(now)))
        } else {
            *slot = None;
            None
        }
    }

    pub fn trigger_refresh_spin(&self) {
        let now = Instant::now();
        let mut slot = self.refresh_spin.borrow_mut();
        match *slot {
            Some(mut cur) => {
                let elapsed = now.saturating_duration_since(cur.started).as_secs_f32();
                let next_turn = (elapsed / REFRESH_TURN_SECS).floor() + 1.0;
                cur.stop_at = Some(
                    cur.started + Duration::from_secs_f32(next_turn * REFRESH_TURN_SECS),
                );
                *slot = Some(cur);
            }
            None => {
                *slot = Some(RefreshSpin {
                    started: now,
                    stop_at: Some(now + Duration::from_secs_f32(REFRESH_TURN_SECS)),
                });
            }
        }
    }

    /// Returns the current clockwise rotation angle in radians while refreshing or finishing
    /// the current revolution; returns `None` once idle.
    pub fn refresh_spin_angle(&self, busy: bool) -> Option<f32> {
        let now = Instant::now();
        let mut slot = self.refresh_spin.borrow_mut();
        if busy {
            let cur = match *slot {
                Some(mut s) => {
                    s.stop_at = None;
                    s
                }
                None => RefreshSpin {
                    started: now,
                    stop_at: None,
                },
            };
            *slot = Some(cur);
            let elapsed = now.saturating_duration_since(cur.started).as_secs_f32();
            return Some((elapsed / REFRESH_TURN_SECS) * std::f32::consts::TAU);
        }

        if let Some(mut cur) = *slot {
            let elapsed = now.saturating_duration_since(cur.started).as_secs_f32();
            let stop_at = match cur.stop_at {
                Some(t) => t,
                None => {
                    let turns = (elapsed / REFRESH_TURN_SECS).ceil().max(1.0);
                    let t = cur.started + Duration::from_secs_f32(turns * REFRESH_TURN_SECS);
                    cur.stop_at = Some(t);
                    *slot = Some(cur);
                    t
                }
            };
            if now < stop_at {
                return Some((elapsed / REFRESH_TURN_SECS) * std::f32::consts::TAU);
            }
            *slot = None;
        }
        None
    }

    /// Returns true if any tween, filter morph, theme ripple, or refresh spin needs another frame.
    pub fn has_active(&self) -> bool {
        let now = Instant::now();
        if self.tweens.borrow().values().any(|tw| tw.is_active(now)) {
            return true;
        }
        if self
            .filter_morph
            .borrow()
            .is_some_and(|m| m.is_active(now))
        {
            return true;
        }
        if self
            .theme_ripple
            .borrow()
            .is_some_and(|r| r.is_active(now))
        {
            return true;
        }
        if self
            .refresh_spin
            .borrow()
            .is_some_and(|s| s.stop_at.is_none_or(|stop| now < stop))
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
        // Seed an already-expired spin to ensure clearing never double-borrows RefCell.
        *anim.refresh_spin.borrow_mut() = Some(RefreshSpin {
            started: Instant::now() - Duration::from_secs(2),
            stop_at: Some(Instant::now() - Duration::from_secs(1)),
        });
        assert!(anim.refresh_spin_angle(false).is_none());
        assert!(!anim.has_active());
    }

    #[test]
    fn refresh_spin_continues_while_busy_and_settles() {
        let anim = AnimState::new();
        anim.trigger_refresh_spin();
        assert!(anim.refresh_spin_angle(true).is_some());
        assert!(anim.has_active());
        // After busy ends, it finishes the current revolution without panicking.
        assert!(anim.refresh_spin_angle(false).is_some());
    }
}
