use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use audioflow_core::model::{AppSettings, HardwareControlsPatch, PeqBand};
use audioflow_core::{lock_unpoison, AppState};

struct QueueBucket<T> {
    generation: u64,
    epoch: u64,
    in_flight: bool,
    worker_active: bool,
    pending: Option<(u64, T)>,
}

impl<T> Default for QueueBucket<T> {
    fn default() -> Self {
        Self {
            generation: 0,
            epoch: 0,
            in_flight: false,
            worker_active: false,
            pending: None,
        }
    }
}

/// Per-endpoint single-flight coalescing queue shared by PEQ RAM, hardware
/// control, and volume write coordinators.
struct SingleFlightQueue<T> {
    buckets: Mutex<HashMap<String, QueueBucket<T>>>,
}

impl<T> Default for SingleFlightQueue<T> {
    fn default() -> Self {
        Self {
            buckets: Mutex::new(HashMap::new()),
        }
    }
}

impl<T> SingleFlightQueue<T> {
    fn enqueue_with<R>(
        &self,
        endpoint_id: &str,
        update: impl FnOnce(u64, u64, &mut Option<(u64, T)>) -> R,
    ) -> (R, bool) {
        let mut map = lock_unpoison(&self.buckets);
        let bucket = map.entry(endpoint_id.to_string()).or_default();
        bucket.generation += 1;
        let result = update(bucket.generation, bucket.epoch, &mut bucket.pending);
        let spawn_worker = !bucket.worker_active;
        bucket.worker_active = true;
        (result, spawn_worker)
    }

    fn invalidate(&self, endpoint_id: &str, bump_epoch: bool) {
        let mut map = lock_unpoison(&self.buckets);
        let bucket = map.entry(endpoint_id.to_string()).or_default();
        bucket.pending = None;
        if bump_epoch {
            bucket.epoch += 1;
        } else {
            bucket.generation += 1;
        }
    }

    fn has_queued_for(&self, endpoint_id: &str) -> bool {
        lock_unpoison(&self.buckets)
            .get(endpoint_id)
            .is_some_and(|b| {
                !b.in_flight && b.pending.as_ref().is_some_and(|(ep, _)| *ep == b.epoch)
            })
    }

    fn peek_queued<R>(&self, endpoint_id: &str, f: impl FnOnce(&T) -> R) -> Option<R> {
        lock_unpoison(&self.buckets)
            .get(endpoint_id)
            .filter(|b| !b.in_flight)
            .and_then(|b| b.pending.as_ref().filter(|(ep, _)| *ep == b.epoch))
            .map(|(_, item)| f(item))
    }

    fn try_take_next(&self, endpoint_id: &str) -> Option<T> {
        let mut map = lock_unpoison(&self.buckets);
        let bucket = map.get_mut(endpoint_id)?;
        if bucket.in_flight {
            return None;
        }
        let (ep, next) = bucket.pending.take()?;
        if ep != bucket.epoch {
            return None;
        }
        bucket.in_flight = true;
        Some(next)
    }

    fn finish(&self, endpoint_id: &str, generation: u64, epoch: Option<u64>) -> (bool, bool) {
        let mut map = lock_unpoison(&self.buckets);
        let Some(bucket) = map.get_mut(endpoint_id) else {
            return (false, false);
        };
        bucket.in_flight = false;
        let epoch_ok = epoch.is_none_or(|ep| bucket.epoch == ep);
        let still_current = epoch_ok && bucket.generation == generation && bucket.pending.is_none();
        let has_more = bucket
            .pending
            .as_ref()
            .is_some_and(|(ep, _)| *ep == bucket.epoch);
        (still_current, has_more)
    }

    fn keep_worker_alive(&self, endpoint_id: &str) -> bool {
        let mut map = lock_unpoison(&self.buckets);
        let Some(bucket) = map.get_mut(endpoint_id) else {
            return false;
        };
        let has_pending = bucket
            .pending
            .as_ref()
            .is_some_and(|(ep, _)| *ep == bucket.epoch);
        bucket.worker_active = has_pending;
        has_pending
    }

    fn has_pending_for(&self, endpoint_id: &str) -> bool {
        lock_unpoison(&self.buckets)
            .get(endpoint_id)
            .is_some_and(|bucket| bucket.in_flight || bucket.pending.is_some())
    }

    fn has_pending(&self) -> bool {
        lock_unpoison(&self.buckets)
            .values()
            .any(|bucket| bucket.in_flight || bucket.pending.is_some())
    }
}

#[derive(Debug, Clone)]
pub struct PendingRamWrite {
    pub endpoint_id: String,
    pub global_gain_db: f32,
    pub bands: Vec<PeqBand>,
    pub bands_right: Option<Vec<PeqBand>>,
    pub generation: u64,
    pub epoch: u64,
    pub instant_commit: bool,
    pub is_solo_preview: bool,
}

/// Per-endpoint latest-wins single-flight tracker for live PEQ RAM preview writes.
#[derive(Default)]
pub struct PeqRamCoordinator {
    queue: SingleFlightQueue<PendingRamWrite>,
}

impl PeqRamCoordinator {
    pub fn schedule(
        &self,
        endpoint_id: &str,
        global_gain_db: f32,
        bands: Vec<PeqBand>,
        bands_right: Option<Vec<PeqBand>>,
        instant_commit: bool,
        is_solo_preview: bool,
    ) -> (u64, u64, bool) {
        let ((gen, epoch), spawn_worker) =
            self.queue.enqueue_with(endpoint_id, |gen, epoch, pending| {
                *pending = Some((
                    epoch,
                    PendingRamWrite {
                        endpoint_id: endpoint_id.to_string(),
                        global_gain_db,
                        bands,
                        bands_right,
                        generation: gen,
                        epoch,
                        instant_commit,
                        is_solo_preview,
                    },
                ));
                (gen, epoch)
            });
        (gen, epoch, spawn_worker)
    }

    pub fn invalidate(&self, endpoint_id: &str, state: Option<&AppState>) {
        self.queue.invalidate(endpoint_id, true);
        if let Some(st) = state {
            st.peq_epochs.invalidate_endpoint(endpoint_id);
        }
    }

    pub fn has_queued_for(&self, endpoint_id: &str) -> bool {
        self.queue.has_queued_for(endpoint_id)
    }

    pub fn try_take_next(&self, endpoint_id: &str) -> Option<PendingRamWrite> {
        self.queue.try_take_next(endpoint_id)
    }

    pub fn finish(&self, endpoint_id: &str, gen: u64, epoch: u64) -> (bool, bool) {
        self.queue.finish(endpoint_id, gen, Some(epoch))
    }

    pub fn keep_worker_alive(&self, endpoint_id: &str) -> bool {
        self.queue.keep_worker_alive(endpoint_id)
    }

    pub fn has_pending_for(&self, endpoint_id: &str) -> bool {
        self.queue.has_pending_for(endpoint_id)
    }

    pub fn has_pending(&self) -> bool {
        self.queue.has_pending()
    }
}

#[derive(Debug, Clone)]
pub struct PendingHwWrite {
    pub endpoint_id: String,
    pub patch: HardwareControlsPatch,
    pub led_turned_on: bool,
    pub reloads_all: bool,
    pub debounce: bool,
    generation: u64,
}

impl PendingHwWrite {
    pub fn generation(&self) -> u64 {
        self.generation
    }
}

/// Per-endpoint isolated hardware controls coalescing queue.
#[derive(Default)]
pub struct HwWriteCoordinator {
    queue: SingleFlightQueue<PendingHwWrite>,
}

fn merge_hw_patch(dst: &mut HardwareControlsPatch, src: HardwareControlsPatch) {
    if src.gain_mode.is_some() {
        dst.gain_mode = src.gain_mode;
    }
    if src.dac_work_mode.is_some() {
        dst.dac_work_mode = src.dac_work_mode;
    }
    if src.dac_filter.is_some() {
        dst.dac_filter = src.dac_filter;
    }
    if src.dac_balance.is_some() {
        dst.dac_balance = src.dac_balance;
    }
    if src.mic_gain_db.is_some() {
        dst.mic_gain_db = src.mic_gain_db;
    }
    if src.led_enabled.is_some() {
        dst.led_enabled = src.led_enabled;
    }
    if src.dre_enabled.is_some() {
        dst.dre_enabled = src.dre_enabled;
    }
    if src.depop_enabled.is_some() {
        dst.depop_enabled = src.depop_enabled;
    }
    for (k, v) in src.extra_values {
        dst.extra_values.insert(k, v);
    }
}

impl HwWriteCoordinator {
    pub fn enqueue(
        &self,
        endpoint_id: String,
        patch: HardwareControlsPatch,
        led_turned_on: bool,
        reloads_all: bool,
        debounce: bool,
    ) -> (u64, bool) {
        self.queue
            .enqueue_with(&endpoint_id.clone(), |generation, epoch, pending| {
                if let Some((_, prev)) = pending.as_mut() {
                    merge_hw_patch(&mut prev.patch, patch);
                    prev.led_turned_on |= led_turned_on;
                    prev.reloads_all |= reloads_all;
                    // Immediate (non-debounced) toggles flush pending slider edits without waiting.
                    prev.debounce &= debounce;
                    prev.generation = generation;
                } else {
                    *pending = Some((
                        epoch,
                        PendingHwWrite {
                            endpoint_id,
                            patch,
                            led_turned_on,
                            reloads_all,
                            debounce,
                            generation,
                        },
                    ));
                }
                generation
            })
    }

    pub fn peek_debounce(&self, endpoint_id: &str) -> Option<bool> {
        self.queue.peek_queued(endpoint_id, |p| p.debounce)
    }

    pub fn invalidate(&self, endpoint_id: &str) {
        self.queue.invalidate(endpoint_id, false);
    }

    pub fn try_take_next(&self, endpoint_id: &str) -> Option<PendingHwWrite> {
        self.queue.try_take_next(endpoint_id)
    }

    pub fn finish(&self, endpoint_id: &str, generation: u64) -> (bool, bool) {
        self.queue.finish(endpoint_id, generation, None)
    }

    pub fn keep_worker_alive(&self, endpoint_id: &str) -> bool {
        self.queue.keep_worker_alive(endpoint_id)
    }

    pub fn has_pending(&self) -> bool {
        self.queue.has_pending()
    }

    pub fn has_pending_for(&self, endpoint_id: &str) -> bool {
        self.queue.has_pending_for(endpoint_id)
    }
}

#[derive(Debug, Clone)]
pub struct PendingVolumeWrite {
    pub endpoint_id: String,
    pub volume: f32,
    pub muted: bool,
    pub generation: u64,
}

/// Per-endpoint latest-wins single-flight queue for endpoint volume and mute writes.
#[derive(Default)]
pub struct VolumeWriteCoordinator {
    queue: SingleFlightQueue<PendingVolumeWrite>,
}

impl VolumeWriteCoordinator {
    pub fn schedule(&self, endpoint_id: &str, volume: f32, muted: bool) -> (u64, bool) {
        self.queue
            .enqueue_with(endpoint_id, |generation, epoch, pending| {
                *pending = Some((
                    epoch,
                    PendingVolumeWrite {
                        endpoint_id: endpoint_id.to_string(),
                        volume,
                        muted,
                        generation,
                    },
                ));
                generation
            })
    }

    pub fn invalidate(&self, endpoint_id: &str) {
        self.queue.invalidate(endpoint_id, false);
    }

    pub fn has_queued_for(&self, endpoint_id: &str) -> bool {
        self.queue.has_queued_for(endpoint_id)
    }

    pub fn try_take_next(&self, endpoint_id: &str) -> Option<PendingVolumeWrite> {
        self.queue.try_take_next(endpoint_id)
    }

    pub fn finish(&self, endpoint_id: &str, generation: u64) -> (bool, bool) {
        self.queue.finish(endpoint_id, generation, None)
    }

    pub fn keep_worker_alive(&self, endpoint_id: &str) -> bool {
        self.queue.keep_worker_alive(endpoint_id)
    }

    pub fn has_pending(&self) -> bool {
        self.queue.has_pending()
    }
}

pub fn apply_settings_atomic(
    state: &Arc<AppState>,
    next: AppSettings,
) -> Result<AppSettings, String> {
    let _write_guard = lock_unpoison(&state.settings_write_lock);
    let mut settings = lock_unpoison(&state.settings);
    let mut sanitized = next;
    audioflow_core::storage::merge_runtime_settings(&settings, &mut sanitized);
    audioflow_core::storage::save_settings(&sanitized)?;
    *settings = sanitized.clone();
    let revision = state
        .settings_revision
        .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
        + 1;
    state
        .settings_saved_revision
        .store(revision, std::sync::atomic::Ordering::Release);
    state
        .events
        .emit(audioflow_core::events::CoreEvent::TrayMenuChanged);
    Ok(sanitized)
}

pub fn stage_settings_update(state: &Arc<AppState>, next: AppSettings) -> (AppSettings, u64) {
    // Serialize in-memory staging with backup import/file saves.
    let _write_guard = lock_unpoison(&state.settings_write_lock);
    let mut settings = lock_unpoison(&state.settings);
    let mut sanitized = next;
    audioflow_core::storage::merge_runtime_settings(&settings, &mut sanitized);
    *settings = sanitized.clone();
    let revision = state
        .settings_revision
        .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
        + 1;
    state
        .events
        .emit(audioflow_core::events::CoreEvent::TrayMenuChanged);
    (sanitized, revision)
}

pub fn persist_latest_settings(state: &Arc<AppState>) -> Result<u64, String> {
    let _write_guard = lock_unpoison(&state.settings_write_lock);
    let (snapshot, revision) = {
        let settings = lock_unpoison(&state.settings);
        (
            settings.clone(),
            state
                .settings_revision
                .load(std::sync::atomic::Ordering::Acquire),
        )
    };
    if state
        .settings_saved_revision
        .load(std::sync::atomic::Ordering::Acquire)
        >= revision
    {
        return Ok(revision);
    }
    audioflow_core::storage::save_settings(&snapshot)?;
    state
        .settings_saved_revision
        .store(revision, std::sync::atomic::Ordering::Release);
    Ok(revision)
}

pub fn rollback_staged_settings(
    state: &Arc<AppState>,
    expected_revision: u64,
    previous: AppSettings,
) -> bool {
    let _write_guard = lock_unpoison(&state.settings_write_lock);
    let mut settings = lock_unpoison(&state.settings);
    if state
        .settings_revision
        .load(std::sync::atomic::Ordering::Acquire)
        != expected_revision
    {
        return false;
    }
    *settings = previous;
    let new_rev = state
        .settings_revision
        .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
        + 1;
    state
        .settings_saved_revision
        .store(new_rev, std::sync::atomic::Ordering::Release);
    state
        .events
        .emit(audioflow_core::events::CoreEvent::TrayMenuChanged);
    true
}

pub const PEQ_RAM_DEBOUNCE: Duration = Duration::from_millis(140);
pub const HW_SLIDER_DEBOUNCE: Duration = Duration::from_millis(110);
pub const VOLUME_DEBOUNCE: Duration = Duration::from_millis(16);

#[cfg(test)]
mod tests {
    use super::*;
    use audioflow_core::model::FilterType;

    #[test]
    fn peq_coordinator_coalesces_and_invalidates_per_endpoint() {
        let coord = PeqRamCoordinator::default();
        let b1 = vec![PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 1000.0,
            gain: 2.0,
            q: 1.0,
        }];
        let b2 = vec![PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 2000.0,
            gain: -3.0,
            q: 1.5,
        }];

        let (_, _, first_spawn) = coord.schedule("ep1", -2.0, b1.clone(), None, false, false);
        assert!(first_spawn);
        let (gen2, ep2, second_spawn) = coord.schedule("ep1", -3.0, b2.clone(), None, false, false);
        assert!(!second_spawn);
        coord.schedule("ep2", 0.0, b1, None, false, false);

        let taken = coord.try_take_next("ep1").expect("should take latest");
        assert_eq!(taken.generation, gen2);
        assert_eq!(taken.bands[0].freq, 2000.0);
        // Single-flight: second take while in-flight returns None
        assert!(coord.try_take_next("ep1").is_none());

        // Invalidate ep1 does not touch ep2
        coord.invalidate("ep1", None);
        let (still_cur, has_more) = coord.finish("ep1", gen2, ep2);
        assert!(!still_cur);
        assert!(!has_more);
        assert!(!coord.keep_worker_alive("ep1"));
        assert!(coord.try_take_next("ep2").is_some());
    }

    #[test]
    fn hw_coordinator_merges_partial_patches_and_preserves_sticky_flags() {
        let coord = HwWriteCoordinator::default();
        let (_, first_spawn) = coord.enqueue(
            "a".into(),
            HardwareControlsPatch {
                led_enabled: Some(true),
                ..Default::default()
            },
            true,
            false,
            true,
        );
        assert!(first_spawn);
        let (_, second_spawn) = coord.enqueue(
            "a".into(),
            HardwareControlsPatch {
                dac_balance: Some(12),
                ..Default::default()
            },
            false,
            true,
            false,
        );
        assert!(!second_spawn);
        coord.enqueue(
            "b".into(),
            HardwareControlsPatch::default(),
            false,
            false,
            false,
        );

        let a = coord.try_take_next("a").unwrap();
        assert_eq!(a.patch.led_enabled, Some(true));
        assert_eq!(a.patch.dac_balance, Some(12));
        assert!(a.led_turned_on);
        assert!(a.reloads_all);
        assert!(!a.debounce);
        let b = coord.try_take_next("b").unwrap();
        assert!(!b.led_turned_on);
        let (current, more) = coord.finish("a", a.generation);
        assert!(current);
        assert!(!more);
        assert!(!coord.keep_worker_alive("a"));
    }

    #[test]
    fn hw_coordinator_rejects_an_in_flight_result_after_a_newer_edit() {
        let coord = HwWriteCoordinator::default();
        coord.enqueue(
            "a".into(),
            HardwareControlsPatch::default(),
            false,
            false,
            true,
        );
        let first = coord.try_take_next("a").unwrap();
        let (latest_generation, spawn_worker) = coord.enqueue(
            "a".into(),
            HardwareControlsPatch::default(),
            false,
            false,
            true,
        );
        assert!(!spawn_worker);
        assert!(coord.try_take_next("a").is_none());

        let (still_current, has_more) = coord.finish("a", first.generation);
        assert!(!still_current);
        assert!(has_more);
        assert!(coord.keep_worker_alive("a"));
        let second = coord.try_take_next("a").unwrap();
        assert_eq!(second.generation, latest_generation);
        let (still_current, has_more) = coord.finish("a", second.generation);
        assert!(still_current);
        assert!(!has_more);
        assert!(!coord.keep_worker_alive("a"));

        coord.enqueue(
            "removed".into(),
            HardwareControlsPatch::default(),
            false,
            false,
            false,
        );
        let stale = coord.try_take_next("removed").unwrap();
        coord.invalidate("removed");
        let (still_current, has_more) = coord.finish("removed", stale.generation);
        assert!(!still_current);
        assert!(!has_more);
        assert!(coord.try_take_next("removed").is_none());
    }

    #[test]
    fn volume_coordinator_coalesces_and_invalidates_stale_writes() {
        let coord = VolumeWriteCoordinator::default();
        let (first, first_spawn) = coord.schedule("ep1", 0.4, false);
        assert!(first_spawn);
        let (second, second_spawn) = coord.schedule("ep1", 0.7, true);
        assert!(!second_spawn);
        assert!(second > first);
        assert_eq!(coord.schedule("ep2", 0.2, false).0, 1);

        let taken = coord.try_take_next("ep1").expect("latest write");
        assert_eq!(taken.generation, second);
        assert_eq!(taken.volume, 0.7);
        assert!(taken.muted);
        assert!(coord.try_take_next("ep1").is_none());

        let (still_current, has_more) = coord.finish("ep1", second);
        assert!(still_current);
        assert!(!has_more);
        assert!(!coord.keep_worker_alive("ep1"));

        coord.schedule("ep1", 0.3, false);
        let pending = coord.try_take_next("ep1").unwrap();
        coord.invalidate("ep1");
        let (still_current, has_more) = coord.finish("ep1", pending.generation);
        assert!(!still_current);
        assert!(!has_more);
        assert!(coord.try_take_next("ep2").is_some());
    }
}
