use std::collections::HashSet;
use std::time::{Duration, Instant};

use super::{hardware_states_match_for_sync, lock_unpoison, AppState};

/// Failed reads retry sooner than the adaptive idle interval (which can reach
/// 60 s) but never every 250 ms tick.
const LIVE_SYNC_FAILURE_RETRY: Duration = Duration::from_secs(5);

impl AppState {
    pub fn set_live_sync_window_visible(&self, visible: bool) {
        let was_visible = self
            .live_sync_window_visible
            .swap(visible, std::sync::atomic::Ordering::AcqRel);
        if visible && !was_visible {
            lock_unpoison(&self.live_sync_last).clear();
            lock_unpoison(&self.full_live_sync_last).clear();
            lock_unpoison(&self.live_sync_retry_at).clear();
        }
    }

    fn record_live_sync_failure(&self, endpoint_id: &str, now: Instant) {
        lock_unpoison(&self.live_sync_retry_at)
            .insert(endpoint_id.to_string(), now + LIVE_SYNC_FAILURE_RETRY);
    }

    fn record_live_sync_result(&self, endpoint_id: &str, changed: bool, now: Instant) {
        let mut idle = lock_unpoison(&self.live_sync_idle);
        if changed {
            idle.insert(endpoint_id.to_string(), 0);
            lock_unpoison(&self.live_sync_boost_until)
                .insert(endpoint_id.to_string(), now + Duration::from_secs(10));
        } else {
            let count = idle.get(endpoint_id).copied().unwrap_or(0).saturating_add(1);
            idle.insert(endpoint_id.to_string(), count);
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
        if !self
            .live_sync_window_visible
            .load(std::sync::atomic::Ordering::Acquire)
        {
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
            lock_unpoison(&self.live_sync_last).retain(|id, _| active.contains(id.as_str()));
            lock_unpoison(&self.full_live_sync_last)
                .retain(|id, _| active.contains(id.as_str()));
            lock_unpoison(&self.live_sync_idle).retain(|id, _| active.contains(id.as_str()));
            lock_unpoison(&self.live_sync_boost_until)
                .retain(|id, _| active.contains(id.as_str()));
            lock_unpoison(&self.live_sync_retry_at)
                .retain(|id, _| active.contains(id.as_str()));
        }

        let mut changed_count = 0;
        for endpoint_id in endpoints {
            let Ok(resolved) = self.resolve_driver(&endpoint_id) else {
                continue;
            };
            let now = Instant::now();
            if lock_unpoison(&self.live_sync_retry_at)
                .get(&endpoint_id)
                .is_some_and(|until| *until > now)
            {
                continue;
            }
            let selected = selected_endpoint.as_deref() == Some(endpoint_id.as_str());
            let idle_polls = lock_unpoison(&self.live_sync_idle)
                .get(&endpoint_id)
                .copied()
                .unwrap_or(0);
            let boosted = lock_unpoison(&self.live_sync_boost_until)
                .get(&endpoint_id)
                .is_some_and(|until| *until > now);
            let live_interval = Self::adaptive_live_interval(
                resolved.driver.live_sync_interval(),
                selected,
                idle_polls,
                boosted,
            );
            let live_due = !lock_unpoison(&self.live_sync_last)
                .get(&endpoint_id)
                .is_some_and(|at| now.duration_since(*at) < live_interval);
            if !live_due {
                continue;
            }

            let full_due = resolved.driver.full_live_sync_interval().is_some_and(|interval| {
                let interval =
                    Self::adaptive_live_interval(interval, selected, idle_polls, boosted);
                !lock_unpoison(&self.full_live_sync_last)
                    .get(&endpoint_id)
                    .is_some_and(|at| now.duration_since(*at) < interval)
            });

            let device_lock = self.registry.device_lock(&resolved.hid_path);
            let _device_guard = match device_lock.try_lock() {
                Ok(guard) => guard,
                Err(std::sync::TryLockError::WouldBlock) => continue,
                Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            };
            if full_due {
                let Ok(actual) = resolved.driver.read_state(&resolved.hid_path, &resolved.caps)
                else {
                    self.record_live_sync_failure(&endpoint_id, now);
                    continue;
                };
                lock_unpoison(&self.live_sync_last).insert(endpoint_id.clone(), now);
                lock_unpoison(&self.full_live_sync_last).insert(endpoint_id.clone(), now);
                lock_unpoison(&self.live_sync_retry_at).remove(&endpoint_id);
                let changed = {
                    let mut devices = lock_unpoison(&self.devices);
                    let Some(hardware) = devices
                        .iter_mut()
                        .find(|device| device.endpoint_id == endpoint_id)
                        .and_then(|device| device.hardware.as_mut())
                    else {
                        self.record_live_sync_failure(&endpoint_id, now);
                        continue;
                    };
                    if hardware_states_match_for_sync(hardware, &actual) {
                        false
                    } else {
                        *hardware = actual.clone();
                        true
                    }
                };
                if changed {
                    changed_count += 1;
                    self.record_live_sync_result(&endpoint_id, true, now);
                    self.events.emit(crate::events::CoreEvent::HardwareSynced {
                        endpoint_id,
                        hardware: actual,
                        full: true,
                    });
                } else {
                    self.record_live_sync_result(&endpoint_id, false, now);
                }
                continue;
            }

            let Some(patch) = resolved
                .driver
                .read_live_controls_snapshot(&resolved.hid_path, &resolved.caps)
            else {
                self.record_live_sync_failure(&endpoint_id, now);
                continue;
            };
            let merged = {
                let mut devices = lock_unpoison(&self.devices);
                let Some(hardware) = devices
                    .iter_mut()
                    .find(|device| device.endpoint_id == endpoint_id)
                    .and_then(|device| device.hardware.as_mut())
                else {
                    self.record_live_sync_failure(&endpoint_id, now);
                    continue;
                };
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
            };
            lock_unpoison(&self.live_sync_last).insert(endpoint_id.clone(), now);
            lock_unpoison(&self.live_sync_retry_at).remove(&endpoint_id);
            if let Some(hardware) = merged {
                changed_count += 1;
                self.record_live_sync_result(&endpoint_id, true, now);
                self.events.emit(crate::events::CoreEvent::HardwareSynced {
                    endpoint_id,
                    hardware,
                    full: false,
                });
            } else {
                self.record_live_sync_result(&endpoint_id, false, now);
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
}
