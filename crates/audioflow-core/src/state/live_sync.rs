use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::{hardware_states_match_for_sync, lock_unpoison, AppState};

/// Failed reads retry sooner than the adaptive idle interval (which can reach
/// 60 s) but never every 250 ms tick.
const LIVE_SYNC_FAILURE_RETRY: Duration = Duration::from_secs(5);

fn live_sync_failure_deadline(now: Instant) -> Instant {
    now + LIVE_SYNC_FAILURE_RETRY
}

impl AppState {
    pub fn set_live_sync_window_visible(&self, visible: bool) {
        let was_visible = self
            .live_sync_window_visible
            .swap(visible, Ordering::AcqRel);
        if visible && !was_visible {
            let mut map = lock_unpoison(&self.live_sync_state);
            for entry in map.values_mut() {
                entry.last_sync = None;
                entry.last_full_sync = None;
                entry.retry_at = None;
            }
            drop(map);
            self.notify_live_sync_worker();
        }
    }

    pub fn is_live_sync_window_visible(&self) -> bool {
        self.live_sync_window_visible.load(Ordering::Acquire)
    }

    pub fn notify_live_sync_worker(&self) {
        let _guard = lock_unpoison(&self.live_sync_wake.0);
        self.live_sync_wake.1.notify_all();
    }

    pub(crate) fn wait_for_live_sync_tick(&self, tick: Duration) {
        let visible = self.live_sync_window_visible.load(Ordering::Acquire);
        let enabled = lock_unpoison(&self.settings).live_hardware_sync_enabled;
        let guard = lock_unpoison(&self.live_sync_wake.0);
        if visible && enabled {
            let _ = self.live_sync_wake.1.wait_timeout(guard, tick);
        } else {
            // Sleep quietly when hidden in tray or disabled; woken immediately when
            // the window is restored (or periodically every 5 s as a safety fallback).
            let _ = self
                .live_sync_wake
                .1
                .wait_timeout(guard, Duration::from_secs(5));
        }
    }

    fn record_live_sync_failure(&self, endpoint_id: &str) {
        // Capture the retry deadline when the failure is recorded, not from the
        // `now` sampled before a potentially slow I/O read.
        lock_unpoison(&self.live_sync_state)
            .entry(endpoint_id.to_string())
            .or_default()
            .retry_at = Some(live_sync_failure_deadline(Instant::now()));
    }

    fn record_live_sync_result(
        &self,
        endpoint_id: &str,
        changed: bool,
        full: bool,
        now: Instant,
    ) {
        let mut map = lock_unpoison(&self.live_sync_state);
        let entry = map.entry(endpoint_id.to_string()).or_default();
        entry.last_sync = Some(now);
        if full {
            entry.last_full_sync = Some(now);
        }
        entry.retry_at = None;
        if changed {
            entry.idle_polls = 0;
            entry.boost_until = Some(now + Duration::from_secs(10));
        } else {
            entry.idle_polls = entry.idle_polls.saturating_add(1);
        }
    }

    fn adaptive_live_interval(
        base: Duration,
        selected: bool,
        idle_polls: u8,
        boosted: bool,
    ) -> Duration {
        let scaled = |multiplier: u64, cap_ms: u64| {
            Duration::from_millis(
                (base.as_millis() as u64)
                    .saturating_mul(multiplier)
                    .min(cap_ms),
            )
        };
        if !selected {
            return scaled(4, 60_000);
        }
        if boosted {
            let accelerated = Duration::from_millis((base.as_millis() as u64 / 2).max(400));
            if base > Duration::from_secs(2) {
                return accelerated.max(Duration::from_millis(1800));
            }
            return accelerated;
        }
        if idle_polls >= 12 {
            return scaled(3, 12_000);
        }
        base
    }

    /// Background reconciliation for all readable hardware adapters. Fast
    /// control snapshots are driver-overridable, while full readbacks cover
    /// PEQ, vendor-specific extras, and the generic fallback for other drivers.
    pub fn sync_live_hardware(&self) -> usize {
        if !self.live_sync_window_visible.load(Ordering::Acquire) {
            return 0;
        }
        let selected_endpoint = lock_unpoison(&self.selected_endpoint).clone();
        let endpoints: Vec<String> = lock_unpoison(&self.devices)
            .iter()
            .filter(|device| {
                device.hardware.is_some()
                    && device.capabilities.as_ref().is_some_and(|caps| {
                        !caps.write_only && !caps.is_software_eq
                    })
            })
            .map(|device| device.endpoint_id.clone())
            .collect();
        {
            let active: HashSet<&str> = endpoints.iter().map(String::as_str).collect();
            lock_unpoison(&self.live_sync_state).retain(|id, _| active.contains(id.as_str()));
        }

        let mut changed_count = 0;
        for endpoint_id in endpoints {
            let Ok(resolved) = self.resolve_driver(&endpoint_id) else {
                continue;
            };
            let now = Instant::now();
            let selected = selected_endpoint.as_deref() == Some(endpoint_id.as_str());
            let (live_due, mut full_due) = {
                let map = lock_unpoison(&self.live_sync_state);
                let state = map.get(&endpoint_id);
                if state.and_then(|s| s.retry_at).is_some_and(|until| until > now) {
                    continue;
                }
                let idle_polls = state.map_or(0, |s| s.idle_polls);
                let boosted = state
                    .and_then(|s| s.boost_until)
                    .is_some_and(|until| until > now);
                let live_interval = Self::adaptive_live_interval(
                    resolved.driver.live_sync_interval(),
                    selected,
                    idle_polls,
                    boosted,
                );
                let live_due = !state
                    .and_then(|s| s.last_sync)
                    .is_some_and(|at| now.duration_since(at) < live_interval);
                let full_due = resolved.driver.full_live_sync_interval().is_some_and(|interval| {
                    let interval =
                        Self::adaptive_live_interval(interval, selected, idle_polls, boosted);
                    !state
                        .and_then(|s| s.last_full_sync)
                        .is_some_and(|at| now.duration_since(at) < interval)
                });
                (live_due, full_due)
            };
            if !live_due {
                continue;
            }

            // Never run a full PEQ readback while the user has an unsaved PEQ draft
            // or active RAM preview on this endpoint, otherwise temporary RAM curves
            // overwrite the committed `device.hardware` baseline.
            let peq_preview_active = (selected && self.peq_edit_dirty.load(Ordering::Acquire))
                || self.peq_epochs.has_live_preview(&endpoint_id);
            if peq_preview_active {
                full_due = false;
            }

            let device_lock = self.registry.device_lock(&resolved.hid_path);
            let _device_guard = match device_lock.try_lock() {
                Ok(guard) => guard,
                Err(std::sync::TryLockError::WouldBlock) => continue,
                Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            };
            // Re-check after acquiring `_device_guard` so a RAM preview write that
            // ran between our pre-check and locking cannot be read back as committed.
            let is_peq_preview_active = || {
                let is_sel = lock_unpoison(&self.selected_endpoint).as_deref()
                    == Some(endpoint_id.as_str());
                (is_sel && self.peq_edit_dirty.load(Ordering::Acquire))
                    || self.peq_epochs.has_live_preview(&endpoint_id)
            };
            if full_due && is_peq_preview_active() {
                full_due = false;
            }
            if full_due {
                let Ok(mut actual) = resolved.driver.read_state(&resolved.hid_path, &resolved.caps)
                else {
                    self.record_live_sync_failure(&endpoint_id);
                    continue;
                };
                if is_peq_preview_active() {
                    continue;
                }
                let update_res = {
                    let mut devices = lock_unpoison(&self.devices);
                    devices
                        .iter_mut()
                        .find(|device| device.endpoint_id == endpoint_id)
                        .and_then(|device| device.hardware.as_mut())
                        .map(|hardware| {
                            if resolved.caps.peq_uses_soft_eq {
                                // Preserve Soft EQ PEQ & DSP extras on hybrid 0-PEQ DACs.
                                crate::soft_eq::merge_soft_eq_into_hardware_state(
                                    &mut actual,
                                    hardware,
                                );
                            }
                            if hardware_states_match_for_sync(hardware, &actual) {
                                false
                            } else {
                                *hardware = actual.clone();
                                true
                            }
                        })
                };
                let Some(changed) = update_res else {
                    continue;
                };
                self.record_live_sync_result(&endpoint_id, changed, true, now);
                if changed {
                    changed_count += 1;
                    self.events.emit(crate::events::CoreEvent::HardwareSynced {
                        endpoint_id,
                        hardware: actual,
                        full: true,
                    });
                }
                continue;
            }

            let Some(patch) = resolved
                .driver
                .read_live_controls_snapshot(&resolved.hid_path, &resolved.caps)
            else {
                self.record_live_sync_failure(&endpoint_id);
                continue;
            };
            let update_res = {
                let mut devices = lock_unpoison(&self.devices);
                devices
                    .iter_mut()
                    .find(|device| device.endpoint_id == endpoint_id)
                    .and_then(|device| device.hardware.as_mut())
                    .map(|hardware| {
                        let mut merged = hardware.clone();
                        if let Some(value) = patch.gain_mode {
                            merged.gain_mode = Some(value);
                        }
                        if let Some(value) = patch.dac_filter {
                            merged.dac_filter = Some(value);
                        }
                        if let Some(value) = patch.dac_work_mode {
                            merged.dac_work_mode = Some(value);
                        }
                        if let Some(value) = patch.dac_balance {
                            merged.dac_balance = Some(value);
                        }
                        if let Some(value) = patch.mic_gain_db {
                            merged.mic_gain_db = Some(value);
                        }
                        if let Some(value) = patch.led_enabled {
                            merged.led_enabled = Some(value);
                        }
                        if let Some(value) = patch.dre_enabled {
                            merged.dre_enabled = Some(value);
                        }
                        if let Some(value) = patch.depop_enabled {
                            merged.depop_enabled = Some(value);
                        }
                        for (key, value) in patch.extra_values {
                            merged.extra_values.insert(key, value);
                        }
                        if hardware_states_match_for_sync(hardware, &merged) {
                            None
                        } else {
                            *hardware = merged.clone();
                            Some(merged)
                        }
                    })
            };
            let Some(merged) = update_res else {
                continue;
            };
            self.record_live_sync_result(&endpoint_id, merged.is_some(), false, now);
            if let Some(hardware) = merged {
                changed_count += 1;
                self.events.emit(crate::events::CoreEvent::HardwareSynced {
                    endpoint_id,
                    hardware,
                    full: false,
                });
            }
        }
        changed_count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_backoff_is_slower_and_bounded_for_selected_devices() {
        let base = Duration::from_millis(800);
        assert_eq!(
            AppState::adaptive_live_interval(base, true, 0, false),
            base
        );
        assert_eq!(
            AppState::adaptive_live_interval(base, true, 12, false),
            Duration::from_millis(2_400)
        );
        assert_eq!(
            AppState::adaptive_live_interval(Duration::from_secs(5), true, 12, false),
            Duration::from_secs(12)
        );
    }

    #[test]
    fn recent_external_change_uses_the_boosted_interval() {
        let base = Duration::from_secs(5);
        assert_eq!(
            AppState::adaptive_live_interval(base, true, 12, true),
            Duration::from_millis(2_500)
        );
        assert_eq!(
            AppState::adaptive_live_interval(Duration::from_millis(800), true, 12, true),
            Duration::from_millis(400)
        );
    }

    #[test]
    fn failure_deadline_is_relative_to_recording_instant() {
        let stale_read_start = Instant::now();
        std::thread::sleep(Duration::from_millis(5));
        let recorded = Instant::now();
        let deadline = live_sync_failure_deadline(recorded);
        assert!(deadline >= recorded + LIVE_SYNC_FAILURE_RETRY);
        assert!(deadline > live_sync_failure_deadline(stale_read_start));
    }
}
