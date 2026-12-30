mod hardware;
mod live_sync;
mod profiles;
mod refresh;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard, Weak};
use std::time::Instant;

use crate::audio_win;
use crate::drivers::{DacDriver, DriverRegistry};
use crate::events::EventHub;
use crate::model::{
    effective_system_volume_with_cap, AppSettings, DriverCapabilities, HardwareState,
    HeadphonePreset, PeqBand, SceneProfile, UnifiedDevice, UpdateCheckResult,
};
use crate::soft_eq;
use crate::storage;

pub use refresh::{clean_endpoint_name, simplify_device_name};

pub fn lock_unpoison<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn read_unpoison<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|error| error.into_inner())
}

pub(super) fn write_unpoison<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(|error| error.into_inner())
}

pub(super) fn validate_peq_parameters(
    global_gain_db: f32,
    bands: &[PeqBand],
) -> Result<(), String> {
    if !global_gain_db.is_finite()
        || bands
            .iter()
            .any(|band| !band.freq.is_finite() || !band.gain.is_finite() || !band.q.is_finite())
    {
        return Err("Invalid non-finite PEQ parameter".to_string());
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct DeviceIoCoordinator {
    topology: RwLock<()>,
    endpoints: Mutex<HashMap<String, Weak<Mutex<()>>>>,
}

impl DeviceIoCoordinator {
    pub(super) fn begin_endpoint(
        &self,
        endpoint_id: &str,
    ) -> (RwLockReadGuard<'_, ()>, Arc<Mutex<()>>) {
        let topology = read_unpoison(&self.topology);
        let mut endpoints = lock_unpoison(&self.endpoints);
        let lock = endpoints
            .get(endpoint_id)
            .and_then(Weak::upgrade)
            .unwrap_or_else(|| {
                endpoints.retain(|_, lock| lock.strong_count() > 0);
                let lock = Arc::new(Mutex::new(()));
                endpoints.insert(endpoint_id.to_string(), Arc::downgrade(&lock));
                lock
            });
        (topology, lock)
    }

    pub(super) fn begin_topology_change(&self) -> RwLockWriteGuard<'_, ()> {
        write_unpoison(&self.topology)
    }
}

pub struct ResolvedDriver {
    pub driver: Arc<dyn DacDriver>,
    pub hid_path: String,
    pub caps: DriverCapabilities,
    pub peq_slot: u8,
}

fn peq_bands_match_for_sync(a: &[PeqBand], b: &[PeqBand]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.index == y.index
                && x.enabled == y.enabled
                && x.filter_type == y.filter_type
                && (x.freq - y.freq).abs() <= 0.5
                && (x.gain - y.gain).abs() <= 0.05
                && (x.q - y.q).abs() <= 0.02
        })
}

pub fn peq_states_match_for_sync(current: &HardwareState, actual: &HardwareState) -> bool {
    current.peq_slot == actual.peq_slot
        && current.peq_enabled == actual.peq_enabled
        && (current.global_gain_db - actual.global_gain_db).abs() <= 0.05
        && current.dual_channel_peq == actual.dual_channel_peq
        && peq_bands_match_for_sync(&current.bands, &actual.bands)
        && peq_bands_match_for_sync(&current.bands_right, &actual.bands_right)
}

pub fn hardware_states_match_for_sync(current: &HardwareState, actual: &HardwareState) -> bool {
    let mic_matches = match (current.mic_gain_db, actual.mic_gain_db) {
        (Some(a), Some(b)) => (a - b).abs() < 0.05,
        (None, None) => true,
        _ => false,
    };
    peq_states_match_for_sync(current, actual)
        && current.gain_mode == actual.gain_mode
        && current.dac_filter == actual.dac_filter
        && current.dac_work_mode == actual.dac_work_mode
        && current.dac_balance == actual.dac_balance
        && mic_matches
        && current.led_enabled == actual.led_enabled
        && current.dre_enabled == actual.dre_enabled
        && current.depop_enabled == actual.depop_enabled
        && current.extra_values == actual.extra_values
}

/// Per-endpoint epoch tracker guaranteeing latest-wins ordering for PEQ RAM previews
/// and discarding stale in-flight writes after Flash commits, toggles, slot switches, or device switches.
#[derive(Debug, Default)]
pub struct PeqEpochTracker {
    /// endpoint_id (lowercased) -> (server_epoch, latest_client_gen, live_preview_dirty)
    inner: Mutex<HashMap<String, (u64, u64, bool)>>,
}

impl PeqEpochTracker {
    pub fn register_ram_write(
        &self,
        endpoint_id: &str,
        client_gen: Option<u64>,
    ) -> Option<(u64, u64)> {
        let key = endpoint_id.to_ascii_lowercase();
        let mut guard = lock_unpoison(&self.inner);
        let entry = guard.entry(key).or_insert((0, 0, false));
        let gen = match client_gen {
            Some(g) => {
                if g < entry.1 {
                    return None;
                }
                entry.1 = g;
                g
            }
            None => {
                entry.1 = entry.1.wrapping_add(1);
                entry.1
            }
        };
        Some((entry.0, gen))
    }

    pub fn is_ram_write_current(
        &self,
        endpoint_id: &str,
        expected_server_epoch: u64,
        client_gen: u64,
    ) -> bool {
        let key = endpoint_id.to_ascii_lowercase();
        let guard = lock_unpoison(&self.inner);
        guard
            .get(&key)
            .map(|&(epoch, latest_gen, _)| {
                epoch == expected_server_epoch && latest_gen == client_gen
            })
            .unwrap_or(false)
    }

    pub fn mark_live_preview(&self, endpoint_id: &str) {
        let key = endpoint_id.to_ascii_lowercase();
        let mut guard = lock_unpoison(&self.inner);
        let entry = guard.entry(key).or_insert((0, 0, false));
        entry.2 = true;
    }

    pub fn take_live_preview(&self, endpoint_id: &str) -> bool {
        let key = endpoint_id.to_ascii_lowercase();
        let mut guard = lock_unpoison(&self.inner);
        guard
            .get_mut(&key)
            .map(|entry| std::mem::replace(&mut entry.2, false))
            .unwrap_or(false)
    }

    pub fn has_live_preview(&self, endpoint_id: &str) -> bool {
        let key = endpoint_id.to_ascii_lowercase();
        let guard = lock_unpoison(&self.inner);
        guard.get(&key).is_some_and(|entry| entry.2)
    }

    pub fn invalidate_endpoint(&self, endpoint_id: &str) -> u64 {
        let key = endpoint_id.to_ascii_lowercase();
        let mut guard = lock_unpoison(&self.inner);
        let entry = guard.entry(key).or_insert((0, 0, false));
        entry.0 = entry.0.wrapping_add(1);
        entry.0
    }
}

#[derive(Debug, Default)]
pub(super) struct LiveSyncEndpointState {
    pub(super) last_sync: Option<Instant>,
    pub(super) last_full_sync: Option<Instant>,
    pub(super) idle_polls: u8,
    pub(super) boost_until: Option<Instant>,
    /// Earliest retry after a failed read, so failures back off instead of
    /// hammering every 250 ms but still recover before the 60 s idle interval.
    pub(super) retry_at: Option<Instant>,
}

pub struct AppState {
    pub registry: DriverRegistry,
    pub(super) refresh_lock: Mutex<()>,
    pub(super) device_io: DeviceIoCoordinator,
    pub devices: Mutex<Vec<UnifiedDevice>>,
    pub selected_endpoint: Mutex<Option<String>>,
    pub settings: Mutex<AppSettings>,
    pub settings_write_lock: Mutex<()>,
    pub settings_revision: AtomicU64,
    pub settings_saved_revision: AtomicU64,
    pub profiles: Mutex<Vec<SceneProfile>>,
    pub headphones: Mutex<Vec<HeadphonePreset>>,
    pub soft_eq_store: Mutex<HashMap<String, soft_eq::SoftEqEntry>>,
    pub(super) write_only_hw_cache: Mutex<HashMap<String, storage::WriteOnlyHwSnapshot>>,
    pub(super) live_soft_eq_previews: Mutex<HashMap<String, soft_eq::SoftEqEntry>>,
    pub soft_eq_installing: AtomicBool,
    pub soft_eq_activating: AtomicBool,
    pub latest_update: Mutex<Option<UpdateCheckResult>>,
    pub update_channel_revision: AtomicU64,
    pub app_updating: AtomicBool,
    pub autoeq_index: Mutex<Vec<crate::autoeq_online::AutoEqIndexEntry>>,
    pub peq_epochs: PeqEpochTracker,
    pub(super) live_sync_state: Mutex<HashMap<String, LiveSyncEndpointState>>,
    pub(super) live_sync_window_visible: AtomicBool,
    pub(super) live_sync_wake: (Mutex<()>, Condvar),
    pub process_switch: Mutex<crate::process_watcher::ProcessAutoSwitchState>,
    pub start_minimized: bool,
    pub single_instance_active: bool,
    pub tray_available: AtomicBool,
    pub startup_scan_complete: AtomicBool,
    pub peq_edit_dirty: AtomicBool,
    pub startup_notices: Mutex<Vec<String>>,
    pub hotkey_conflicts: Mutex<HashMap<String, String>>,
    pub events: Arc<EventHub>,
}

impl AppState {
    pub fn new(cli_minimized: bool, single_instance_active: bool) -> Self {
        let settings_load = storage::load_settings_with_recovery();
        let profiles_load = storage::load_profiles_with_recovery();
        let headphones_load = storage::load_headphones_with_recovery();
        let settings = settings_load.settings;
        let profiles = profiles_load.profiles;
        let headphones = headphones_load.headphones;
        let mut startup_notices = settings_load
            .warning
            .into_iter()
            .chain(profiles_load.warning)
            .chain(headphones_load.warning)
            .collect::<Vec<_>>();
        let (soft_eq_store, soft_eq_warning) = soft_eq::load_store_with_recovery();
        let write_only_hw_cache = storage::load_write_only_hw_cache();
        startup_notices.extend(soft_eq_warning);
        // Legacy host cleanup can wait on a process handle; keep it off the
        // startup path so a stale host cannot delay the first frame.
        std::thread::spawn(crate::native_apo::disable_legacy_background_host);
        if let Err(error) = crate::native_apo::publish_store(&soft_eq_store) {
            startup_notices.push(format!(
                "Native APO configuration bridge is unavailable: {error}"
            ));
        }
        let start_minimized = cli_minimized || settings.start_to_tray;
        Self {
            registry: DriverRegistry::new(),
            refresh_lock: Mutex::new(()),
            device_io: DeviceIoCoordinator::default(),
            devices: Mutex::new(Vec::new()),
            selected_endpoint: Mutex::new(None),
            settings: Mutex::new(settings),
            settings_write_lock: Mutex::new(()),
            settings_revision: AtomicU64::new(0),
            settings_saved_revision: AtomicU64::new(0),
            profiles: Mutex::new(profiles),
            headphones: Mutex::new(headphones),
            soft_eq_store: Mutex::new(soft_eq_store),
            write_only_hw_cache: Mutex::new(write_only_hw_cache),
            live_soft_eq_previews: Mutex::new(HashMap::new()),
            soft_eq_installing: AtomicBool::new(false),
            soft_eq_activating: AtomicBool::new(false),
            latest_update: Mutex::new(None),
            update_channel_revision: AtomicU64::new(0),
            app_updating: AtomicBool::new(false),
            autoeq_index: Mutex::new(Vec::new()),
            peq_epochs: PeqEpochTracker::default(),
            live_sync_state: Mutex::new(HashMap::new()),
            live_sync_window_visible: AtomicBool::new(!start_minimized),
            live_sync_wake: (Mutex::new(()), Condvar::new()),
            process_switch: Mutex::new(crate::process_watcher::ProcessAutoSwitchState::default()),
            start_minimized,
            single_instance_active,
            tray_available: AtomicBool::new(false),
            startup_scan_complete: AtomicBool::new(false),
            peq_edit_dirty: AtomicBool::new(false),
            startup_notices: Mutex::new(startup_notices),
            hotkey_conflicts: Mutex::new(HashMap::new()),
            events: Arc::new(EventHub::new()),
        }
    }

    pub fn mutate_device<F>(&self, endpoint_id: &str, f: F)
    where
        F: FnOnce(&mut UnifiedDevice),
    {
        if let Some(d) = lock_unpoison(&self.devices)
            .iter_mut()
            .find(|d| d.endpoint_id == endpoint_id)
        {
            f(d);
        }
    }

    /// Resolves the active headphone preset's optional safe volume cap for `device_key`.
    pub fn active_headphone_safe_cap(&self, device_key: &str) -> Option<u8> {
        let hp_id = lock_unpoison(&self.settings)
            .active_headphone_ids
            .get(device_key)
            .cloned()?;
        lock_unpoison(&self.headphones)
            .iter()
            .find(|hp| hp.id == hp_id)
            .and_then(|hp| hp.safe_volume_limit_percent)
    }

    pub fn set_endpoint_audio_state(
        &self,
        endpoint_id: &str,
        volume: f32,
        muted: bool,
    ) -> Result<(f32, bool), String> {
        let (_topology, endpoint_lock) = self.device_io.begin_endpoint(endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);
        if !volume.is_finite() {
            return Err("Invalid non-finite volume value".to_string());
        }
        let (device_key, is_hardware_dac, current_volume, current_volume_known, current_muted) =
            lock_unpoison(&self.devices)
                .iter()
                .find(|device| device.endpoint_id == endpoint_id)
                .map(|device| {
                    (
                        device.device_key.clone(),
                        device.is_hardware_dac(),
                        device.volume,
                        device.volume_known,
                        device.muted,
                    )
                })
                .ok_or_else(|| "Device not found".to_string())?;
        let hp_cap = self.active_headphone_safe_cap(&device_key);
        let target_volume = effective_system_volume_with_cap(
            volume,
            is_hardware_dac,
            &lock_unpoison(&self.settings),
            hp_cap,
        );
        let volume_changed = (current_volume - target_volume).abs() >= 0.0001;
        let mute_changed = current_muted != muted;

        // Apply mute and volume in an order that never leaves the device loud
        // and muted while the caller believes the whole operation failed.
        if volume_changed && mute_changed && muted {
            audio_win::set_endpoint_mute(endpoint_id, true)?;
            if let Err(error) = audio_win::set_endpoint_volume(endpoint_id, target_volume) {
                let _ = audio_win::set_endpoint_mute(endpoint_id, current_muted);
                return Err(error);
            }
        } else if volume_changed {
            audio_win::set_endpoint_volume(endpoint_id, target_volume)?;
            if mute_changed {
                if let Err(error) = audio_win::set_endpoint_mute(endpoint_id, muted) {
                    // Only restore a volume we actually observed. Otherwise the
                    // 1.0 fallback would turn a failed mute write into 100%.
                    if current_volume_known {
                        let _ = audio_win::set_endpoint_volume(endpoint_id, current_volume);
                    }
                    return Err(error);
                }
            }
        } else if mute_changed {
            audio_win::set_endpoint_mute(endpoint_id, muted)?;
        }

        if volume_changed {
            self.mutate_device(endpoint_id, |device| {
                device.volume = target_volume;
                device.volume_known = true;
            });
            self.sync_soft_eq_volume(endpoint_id, target_volume);
        }
        if mute_changed {
            self.mutate_device(endpoint_id, |device| device.muted = muted);
        }
        if volume_changed || mute_changed {
            self.mark_manual_volume_change(endpoint_id);
        }
        Ok((target_volume, muted))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    #[test]
    fn device_io_is_parallel_per_endpoint_but_topology_changes_are_exclusive() {
        let coordinator = Arc::new(DeviceIoCoordinator::default());

        let (topology_a, endpoint_a) = coordinator.begin_endpoint("ep-a");
        let guard_a = lock_unpoison(&endpoint_a);
        let (topology_b, endpoint_b) = coordinator.begin_endpoint("ep-b");
        assert!(!Arc::ptr_eq(&endpoint_a, &endpoint_b));
        let guard_b = lock_unpoison(&endpoint_b);
        drop(guard_b);
        drop(guard_a);
        drop(topology_a);
        drop(topology_b);

        let (topology, endpoint) = coordinator.begin_endpoint("ep-a");
        let endpoint_guard = lock_unpoison(&endpoint);
        let (started_tx, started_rx) = mpsc::channel();
        let writer_coordinator = Arc::clone(&coordinator);
        let writer = thread::spawn(move || {
            let _topology_change = writer_coordinator.begin_topology_change();
            started_tx.send(()).unwrap();
        });

        assert!(started_rx.recv_timeout(Duration::from_millis(80)).is_err());
        drop(endpoint_guard);
        drop(topology);
        started_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("topology change should resume after endpoint I/O releases its lock");
        writer.join().unwrap();
    }

    #[test]
    fn peq_validation_rejects_non_finite_values_before_writing() {
        let finite = PeqBand {
            index: 0,
            enabled: true,
            filter_type: crate::model::FilterType::PK,
            freq: 1000.0,
            gain: -2.0,
            q: 1.0,
        };
        assert!(validate_peq_parameters(-3.0, std::slice::from_ref(&finite)).is_ok());
        assert!(validate_peq_parameters(f32::NAN, std::slice::from_ref(&finite)).is_err());
        let mut invalid = finite;
        invalid.q = f32::INFINITY;
        assert!(validate_peq_parameters(0.0, &[invalid]).is_err());
    }

    #[test]
    fn peq_epoch_tracker_rejects_stale_and_invalidated_ram_writes() {
        let tracker = PeqEpochTracker::default();
        let (e1, g1) = tracker.register_ram_write("EP-A", Some(1)).unwrap();
        assert!(tracker.is_ram_write_current("ep-a", e1, g1));

        // Newer client generation supersedes older one
        let (e2, g2) = tracker.register_ram_write("EP-A", Some(2)).unwrap();
        assert_eq!(e1, e2);
        assert!(!tracker.is_ram_write_current("EP-A", e1, g1));
        assert!(tracker.is_ram_write_current("EP-A", e2, g2));

        // Out-of-order lower generation is rejected upfront
        assert!(tracker.register_ram_write("EP-A", Some(1)).is_none());

        // Endpoint invalidation (e.g. Flash commit / device switch) drops in-flight RAM write
        let (eb, gb) = tracker.register_ram_write("EP-B", Some(1)).unwrap();
        tracker.invalidate_endpoint("ep-a");
        assert!(!tracker.is_ram_write_current("EP-A", e2, g2));
        // Other endpoints remain untouched
        assert!(tracker.is_ram_write_current("EP-B", eb, gb));
    }

    fn bare_test_app_state(device: UnifiedDevice) -> AppState {
        AppState {
            registry: DriverRegistry::new(),
            refresh_lock: Mutex::new(()),
            device_io: DeviceIoCoordinator::default(),
            devices: Mutex::new(vec![device]),
            selected_endpoint: Mutex::new(None),
            settings: Mutex::new(AppSettings::default()),
            settings_write_lock: Mutex::new(()),
            settings_revision: AtomicU64::new(0),
            settings_saved_revision: AtomicU64::new(0),
            profiles: Mutex::new(Vec::new()),
            headphones: Mutex::new(Vec::new()),
            soft_eq_store: Mutex::new(HashMap::new()),
            write_only_hw_cache: Mutex::new(HashMap::new()),
            live_soft_eq_previews: Mutex::new(HashMap::new()),
            soft_eq_installing: AtomicBool::new(false),
            soft_eq_activating: AtomicBool::new(false),
            latest_update: Mutex::new(None),
            update_channel_revision: AtomicU64::new(0),
            app_updating: AtomicBool::new(false),
            autoeq_index: Mutex::new(Vec::new()),
            peq_epochs: PeqEpochTracker::default(),
            live_sync_state: Mutex::new(HashMap::new()),
            live_sync_window_visible: AtomicBool::new(true),
            live_sync_wake: (Mutex::new(()), Condvar::new()),
            process_switch: Mutex::new(crate::process_watcher::ProcessAutoSwitchState::default()),
            start_minimized: false,
            single_instance_active: false,
            tray_available: AtomicBool::new(false),
            startup_scan_complete: AtomicBool::new(true),
            peq_edit_dirty: AtomicBool::new(false),
            startup_notices: Mutex::new(Vec::new()),
            hotkey_conflicts: Mutex::new(HashMap::new()),
            events: Arc::new(EventHub::new()),
        }
    }

    struct MockWriteOnlyDriver {
        filter_writes: std::sync::atomic::AtomicUsize,
        gain_writes: std::sync::atomic::AtomicUsize,
        extra_writes: std::sync::atomic::AtomicUsize,
    }

    impl MockWriteOnlyDriver {
        fn new() -> Self {
            Self {
                filter_writes: std::sync::atomic::AtomicUsize::new(0),
                gain_writes: std::sync::atomic::AtomicUsize::new(0),
                extra_writes: std::sync::atomic::AtomicUsize::new(0),
            }
        }
    }

    impl DacDriver for MockWriteOnlyDriver {
        fn id(&self) -> &'static str {
            "mock_write_only"
        }
        fn display_name(&self) -> &'static str {
            "Mock Write-Only"
        }
        fn probe(&self, _hid: &crate::drivers::HidDeviceInfo) -> Option<DriverCapabilities> {
            None
        }
        fn read_state(
            &self,
            _path: &str,
            _caps: &DriverCapabilities,
        ) -> Result<HardwareState, String> {
            Ok(HardwareState::default())
        }
        fn apply_peq_ram(
            &self,
            _path: &str,
            _slot: u8,
            _g: f32,
            _b: &[PeqBand],
        ) -> Result<(), String> {
            Ok(())
        }
        fn commit_peq_flash(&self, _path: &str, _slot: u8, _en: bool) -> Result<(), String> {
            Ok(())
        }
        fn set_peq_enabled(&self, _path: &str, _slot: u8, _en: bool) -> Result<(), String> {
            Ok(())
        }
        fn set_dac_filter(
            &self,
            _path: &str,
            _filter: crate::model::DacFilter,
        ) -> Result<(), String> {
            self.filter_writes
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
        fn set_gain_mode(
            &self,
            _path: &str,
            _mode: crate::model::GainMode,
        ) -> Result<(), String> {
            self.gain_writes
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
        fn set_extra_control(&self, _path: &str, _key: &str, _val: i32) -> Result<(), String> {
            self.extra_writes
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
    }

    struct MockDynamicStepsDriver {
        steps_120: AtomicBool,
    }

    impl DacDriver for MockDynamicStepsDriver {
        fn id(&self) -> &'static str {
            "mock_dynamic_steps"
        }
        fn display_name(&self) -> &'static str {
            "Mock Dynamic Steps"
        }
        fn probe(&self, _hid: &crate::drivers::HidDeviceInfo) -> Option<DriverCapabilities> {
            None
        }
        fn refresh_capabilities(&self, _path: &str, caps: &mut DriverCapabilities) {
            let max_v = if self.steps_120.load(std::sync::atomic::Ordering::SeqCst) {
                120
            } else {
                60
            };
            for c in &mut caps.extra_controls {
                if c.key == "hw_volume" {
                    if let crate::model::ExtraControlKind::Slider { max, .. } = &mut c.kind {
                        *max = max_v;
                    }
                }
            }
        }
        fn read_state(
            &self,
            _path: &str,
            _caps: &DriverCapabilities,
        ) -> Result<HardwareState, String> {
            let is_120 = self.steps_120.load(std::sync::atomic::Ordering::SeqCst);
            Ok(HardwareState {
                extra_values: [
                    ("fiio_vol_steps".to_string(), i32::from(is_120)),
                    ("hw_volume".to_string(), if is_120 { 85 } else { 42 }),
                ]
                .into_iter()
                .collect(),
                ..Default::default()
            })
        }
        fn apply_peq_ram(
            &self,
            _path: &str,
            _slot: u8,
            _g: f32,
            _b: &[PeqBand],
        ) -> Result<(), String> {
            Ok(())
        }
        fn commit_peq_flash(&self, _path: &str, _slot: u8, _en: bool) -> Result<(), String> {
            Ok(())
        }
        fn set_peq_enabled(&self, _path: &str, _slot: u8, _en: bool) -> Result<(), String> {
            Ok(())
        }
        fn set_extra_control(&self, _path: &str, key: &str, val: i32) -> Result<(), String> {
            if key == "fiio_vol_steps" {
                self.steps_120
                    .store(val != 0, std::sync::atomic::Ordering::SeqCst);
            }
            Ok(())
        }
    }

    #[test]
    fn write_only_patch_forces_equal_value_writes_and_persists_snapshot() {
        use crate::model::{opt_lit, DacFilter, ExtraControlSpec, GainMode, HardwareControlsPatch};
        let caps = DriverCapabilities {
            driver_id: "mock_write_only".to_string(),
            driver_name: "Mock Write-Only".to_string(),
            has_gain_mode: true,
            has_dac_filter: true,
            dac_filters: vec![DacFilter::FastLL, DacFilter::SlowLL],
            extra_controls: vec![
                ExtraControlSpec::select("fiio_indicator", &[opt_lit(0, "On"), opt_lit(1, "Off")]),
                ExtraControlSpec::hw_volume(0, 50, 1, 1.0, ""),
            ],
            write_only: true,
            ..Default::default()
        };
        let initial_hw = HardwareState {
            gain_mode: Some(GainMode::Low),
            dac_filter: Some(DacFilter::FastLL),
            extra_values: [
                ("fiio_indicator".to_string(), 0),
                ("hw_volume".to_string(), 25),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        let dev = UnifiedDevice {
            device_key: "2972:0061".to_string(),
            endpoint_id: "ep-ka13".to_string(),
            name: "FiiO KA13".to_string(),
            is_default: true,
            volume: 1.0,
            muted: false,
            volume_known: true,
            current_format: None,
            supported_formats: Vec::new(),
            vid: Some(0x2972),
            pid: Some(0x0061),
            manufacturer: None,
            product: None,
            serial: None,
            hid_path: Some("hid://ka13".to_string()),
            capabilities: Some(caps.clone()),
            hardware: Some(initial_hw),
            hardware_read_error: None,
            soft_eq_status: None,
            art_kind: crate::model::DeviceArtworkKind::Dongle,
            legacy_image_name: None,
            usb_pnp: None,
            container_id: None,
        };
        let state = bare_test_app_state(dev);
        let drv = Arc::new(MockWriteOnlyDriver::new());
        let resolved = ResolvedDriver {
            driver: drv.clone(),
            hid_path: "hid://ka13".to_string(),
            caps: caps.clone(),
            peq_slot: 0,
        };

        // Clicking values that ALREADY equal the guessed initial defaults MUST still write!
        let patch = HardwareControlsPatch {
            gain_mode: Some(GainMode::Low),
            dac_filter: Some(DacFilter::FastLL),
            extra_values: [("fiio_indicator".to_string(), 0)].into_iter().collect(),
            ..Default::default()
        };
        state
            .apply_patch_locked("ep-ka13", &resolved, &patch)
            .expect("write-only patch should succeed");
        assert_eq!(drv.gain_writes.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(
            drv.filter_writes.load(std::sync::atomic::Ordering::SeqCst),
            1
        );
        assert_eq!(
            drv.extra_writes.load(std::sync::atomic::Ordering::SeqCst),
            1
        );

        // Updating to a new state persists into write_only_hw_cache and restores cleanly on overlay
        let patch2 = HardwareControlsPatch {
            dac_filter: Some(DacFilter::SlowLL),
            extra_values: [
                ("fiio_indicator".to_string(), 1),
                ("hw_volume".to_string(), 40),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        state
            .apply_patch_locked("ep-ka13", &resolved, &patch2)
            .unwrap();
        let snap = lock_unpoison(&state.write_only_hw_cache)
            .get("2972:0061")
            .cloned()
            .expect("write-only snapshot should be cached by device_key");
        let mut fresh_hw = HardwareState {
            gain_mode: Some(GainMode::Low),
            dac_filter: Some(DacFilter::FastLL),
            extra_values: [
                ("fiio_indicator".to_string(), 0),
                ("hw_volume".to_string(), 25),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        storage::apply_write_only_snapshot(&mut fresh_hw, &caps, &snap);
        assert_eq!(fresh_hw.dac_filter, Some(DacFilter::SlowLL));
        assert_eq!(fresh_hw.extra_values.get("fiio_indicator"), Some(&1));
        assert_eq!(fresh_hw.extra_values.get("hw_volume"), Some(&40));
    }

    #[test]
    fn reloading_extra_control_refreshes_capabilities_in_device_cache() {
        use crate::model::{opt_lit, ExtraControlKind, ExtraControlSpec, HardwareControlsPatch};
        let caps = DriverCapabilities {
            driver_id: "mock_dynamic_steps".to_string(),
            driver_name: "Mock Dynamic Steps".to_string(),
            extra_controls: vec![
                ExtraControlSpec::hw_volume(0, 60, 1, 1.0, ""),
                ExtraControlSpec::select_reloading(
                    "fiio_vol_steps",
                    &[opt_lit(0, "60"), opt_lit(1, "120")],
                ),
            ],
            ..Default::default()
        };
        let initial_hw = HardwareState {
            extra_values: [
                ("fiio_vol_steps".to_string(), 0),
                ("hw_volume".to_string(), 42),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        let dev = UnifiedDevice {
            device_key: "2972:0093".to_string(),
            endpoint_id: "ep-ka17".to_string(),
            name: "FiiO KA17".to_string(),
            is_default: true,
            volume: 1.0,
            muted: false,
            volume_known: true,
            current_format: None,
            supported_formats: Vec::new(),
            vid: Some(0x2972),
            pid: Some(0x0093),
            manufacturer: None,
            product: None,
            serial: None,
            hid_path: Some("hid://ka17".to_string()),
            capabilities: Some(caps.clone()),
            hardware: Some(initial_hw),
            hardware_read_error: None,
            soft_eq_status: None,
            art_kind: crate::model::DeviceArtworkKind::Dongle,
            legacy_image_name: None,
            usb_pnp: None,
            container_id: None,
        };
        let state = bare_test_app_state(dev);
        let drv = Arc::new(MockDynamicStepsDriver {
            steps_120: AtomicBool::new(false),
        });
        let resolved = ResolvedDriver {
            driver: drv,
            hid_path: "hid://ka17".to_string(),
            caps,
            peq_slot: 0,
        };

        let patch = HardwareControlsPatch {
            extra_values: [("fiio_vol_steps".to_string(), 1)].into_iter().collect(),
            ..Default::default()
        };
        let updated_hw = state
            .apply_patch_locked("ep-ka17", &resolved, &patch)
            .expect("reloading patch should succeed");
        assert_eq!(updated_hw.extra_values.get("hw_volume"), Some(&85));

        let cached_caps = lock_unpoison(&state.devices)[0]
            .capabilities
            .clone()
            .expect("capabilities should stay present");
        let vol_spec = cached_caps
            .extra_controls
            .iter()
            .find(|c| c.key == "hw_volume")
            .unwrap();
        assert!(matches!(
            vol_spec.kind,
            ExtraControlKind::Slider { min: 0, max: 120, .. }
        ));
    }

    #[test]
    fn explicit_snapshot_key_hint_never_falls_back_to_unrelated_device() {
        let dev = UnifiedDevice {
            endpoint_id: "ep-other".to_string(),
            device_key: "other:0001".to_string(),
            name: "Other DAC".to_string(),
            is_default: true,
            volume: 0.5,
            muted: false,
            volume_known: true,
            current_format: None,
            supported_formats: Vec::new(),
            vid: None,
            pid: None,
            manufacturer: None,
            product: None,
            serial: None,
            hid_path: None,
            capabilities: None,
            hardware: None,
            hardware_read_error: None,
            soft_eq_status: None,
            art_kind: crate::model::DeviceArtworkKind::Dongle,
            legacy_image_name: None,
            usb_pnp: None,
            container_id: None,
        };
        let state = bare_test_app_state(dev);
        let err = state
            .apply_snapshot_internal_with_flash(Some("disconnected:9999"), None, Some(0.25), None, false)
            .expect_err("explicit missing key_hint must error instead of mutating another device");
        assert!(err.contains("not connected"), "unexpected error: {err}");
    }
}
