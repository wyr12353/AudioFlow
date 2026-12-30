use std::collections::HashSet;
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

use crate::events::{CoreEvent, HudNoticeKind};
use crate::model::effective_system_volume_with_cap;
use crate::state::{lock_unpoison, AppState};

/// Tracks active endpoints and carries unhandled newly-connected endpoints across
/// interrupted PnP bursts so connect actions (safe volume, auto-default, bound profile)
/// are never dropped when a follow-up probe is preempted by another PnP notification.
#[derive(Debug, Default)]
pub(crate) struct HotplugTracker {
    known_endpoints: HashSet<String>,
    pending_connect: HashSet<String>,
    handled_connect: HashSet<String>,
}

impl HotplugTracker {
    pub(crate) fn new(initial_endpoints: HashSet<String>) -> Self {
        Self {
            known_endpoints: initial_endpoints,
            pending_connect: HashSet::new(),
            handled_connect: HashSet::new(),
        }
    }

    /// Reconciles the latest active endpoint snapshot.
    /// Returns all currently active endpoints still awaiting connect actions.
    pub(crate) fn reconcile(&mut self, current: HashSet<String>) -> Vec<String> {
        // Endpoints that disappeared can trigger connect actions again when re-plugged
        self.pending_connect.retain(|id| current.contains(id));
        self.handled_connect.retain(|id| current.contains(id));

        for ep_id in current.difference(&self.known_endpoints) {
            if !self.handled_connect.contains(ep_id) {
                self.pending_connect.insert(ep_id.clone());
            }
        }
        self.known_endpoints = current;

        let mut pending: Vec<String> = self.pending_connect.iter().cloned().collect();
        pending.sort();
        pending
    }

    pub(crate) fn mark_handled(&mut self, ep_id: &str) {
        self.pending_connect.remove(ep_id);
        self.handled_connect.insert(ep_id.to_string());
    }

    pub(crate) fn retire_unpaired(&mut self, ep_ids: &[String]) {
        for ep_id in ep_ids {
            self.pending_connect.remove(ep_id);
            self.handled_connect.insert(ep_id.clone());
        }
    }

    pub(crate) fn pending_ids(&self) -> Vec<String> {
        let mut pending: Vec<String> = self.pending_connect.iter().cloned().collect();
        pending.sort();
        pending
    }
}

pub fn start_device_watcher(state: Arc<AppState>) {
    let (tx, rx) = mpsc::channel::<()>();

    // Debounce & refresh worker thread
    let worker_state = Arc::clone(&state);
    thread::spawn(move || {
        // Track by endpoint_id (stable across HID settle) rather than device_key, because a newly
        // plugged USB composite DAC first enumerates with device_key = endpoint_id and transitions
        // to vid:pid[:serial] ~400ms later once its HID collection finishes enumerating.
        let initial_eps: HashSet<String> = lock_unpoison(&worker_state.devices)
            .iter()
            .map(|d| d.endpoint_id.clone())
            .collect();
        let mut tracker = HotplugTracker::new(initial_eps);

        let apply_connect_actions =
            |state: &AppState,
             settled: &[crate::model::UnifiedDevice],
             ep_ids: &[String],
             tracker: &mut HotplugTracker| {
                let cfg = lock_unpoison(&state.settings).clone();

                for ep_id in ep_ids {
                    let Some(dev) = settled.iter().find(|d| &d.endpoint_id == ep_id) else {
                        continue;
                    };
                    let is_hw_dac = dev.is_hardware_dac();
                    let hw_ready = is_hw_dac && dev.hardware.is_some();
                    let mut actions_ok = true;

                    // 1. Ear-safety volume clamp on newly plugged hardware DACs or endpoints
                    //    with an active per-headphone safe volume cap. The helper reads the
                    //    live cached volume under the endpoint lock, only lowers it when it
                    //    exceeds the ceiling, and never touches mute — so a stale `settled`
                    //    snapshot cannot raise a volume the user just lowered or unmute it.
                    let hp_cap = state.active_headphone_safe_cap(&dev.device_key);
                    let safe_volume_cap =
                        effective_system_volume_with_cap(1.0, is_hw_dac, &cfg, hp_cap);
                    if (is_hw_dac || hp_cap.is_some()) && safe_volume_cap < 1.0 - 0.0001 {
                        if let Err(error) =
                            state.clamp_endpoint_volume_to_cap(&dev.endpoint_id, safe_volume_cap)
                        {
                            actions_ok = false;
                            crate::logger::record(
                                "WARN",
                                "hotplug",
                                &format!(
                                    "Safe-volume clamp failed for {}: {error}",
                                    dev.endpoint_id
                                ),
                            );
                        }
                    }

                    // 2. Auto-switch active output to newly plugged hardware DAC
                    if is_hw_dac && cfg.auto_switch_default_on_dac_connect && !dev.is_default {
                        if let Err(error) = state.set_default_output(&dev.endpoint_id) {
                            actions_ok = false;
                            crate::logger::record(
                                "WARN",
                                "hotplug",
                                &format!(
                                    "Automatic default-output switch failed for {}: {error}",
                                    dev.endpoint_id
                                ),
                            );
                        } else {
                            let display_title = cfg
                                .device_aliases
                                .get(&dev.device_key)
                                .filter(|s| !s.trim().is_empty())
                                .cloned()
                                .unwrap_or_else(|| dev.name.clone());
                            state.events.emit(CoreEvent::HudNotice {
                                title: display_title,
                                subtitle: "Default Output".to_string(),
                                badge: Some("DAC".to_string()),
                                kind: HudNoticeKind::Output,
                                is_auto: true,
                            });
                        }
                    }

                    // 3. Auto-apply bound default profile using the settled device_key
                    if cfg.auto_apply_on_connect && (hw_ready || dev.is_software_eq()) {
                        let selected_here = lock_unpoison(&state.selected_endpoint).as_deref()
                            == Some(dev.endpoint_id.as_str());
                        let edit_conflict = selected_here
                            && state.peq_edit_dirty.load(std::sync::atomic::Ordering::Acquire);
                        if edit_conflict {
                            crate::logger::record(
                                "INFO",
                                "hotplug",
                                "deferred automatic profile apply while PEQ has unsaved edits",
                            );
                        }
                        let settled_key = dev.device_key.as_str();
                        let matched_profile = lock_unpoison(&state.profiles)
                            .iter()
                            .find(|p| {
                                p.auto_apply_on_connect
                                    && p.device_key.as_deref() == Some(settled_key)
                            })
                            .cloned();
                        if let Some(profile) = matched_profile {
                            if edit_conflict {
                                state.events.emit(CoreEvent::ProfileApplyRequested {
                                    profile_id: profile.id,
                                    device_key: Some(settled_key.to_string()),
                                });
                            } else if let Err(error) =
                                state.apply_profile_internal(&profile.id, Some(settled_key))
                            {
                                actions_ok = false;
                                crate::logger::record(
                                    "WARN",
                                    "hotplug",
                                    &format!(
                                        "Automatic profile restore failed for {}: {error}",
                                        dev.endpoint_id
                                    ),
                                );
                            } else {
                                state.events.emit(CoreEvent::HudNotice {
                                    title: profile.name.clone(),
                                    subtitle: dev.name.clone(),
                                    badge: Some("AUTO".to_string()),
                                    kind: HudNoticeKind::Auto,
                                    is_auto: true,
                                });
                            }
                        }
                    }

                    if actions_ok && (hw_ready || dev.is_software_eq()) {
                        tracker.mark_handled(ep_id);
                    }
                }
            };

        let mut last_default_hw_dac: Option<String> = lock_unpoison(&worker_state.devices)
            .iter()
            .find(|d| d.is_default && d.is_hardware_dac())
            .map(|d| d.endpoint_id.clone());

        let mut pending_event = false;
        loop {
            if !pending_event && rx.recv().is_err() {
                break;
            }
            pending_event = false;
            // Coalesce bursts of Windows audio/PnP notifications
            let deadline = Instant::now() + Duration::from_millis(450);
            while rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .is_ok()
            {}

            let state = &worker_state;
            // reprobe_hid = false preserves already-connected DAC cache & active RAM PEQ previews
            if let Ok(devices) = state.refresh_devices_internal(false) {
                let current_eps: HashSet<String> =
                    devices.iter().map(|d| d.endpoint_id.clone()).collect();
                let pending_eps = tracker.reconcile(current_eps);
                let mut settled = devices;

                if !pending_eps.is_empty() {
                    // Give newly plugged USB composite HID interfaces time to settle, then pair them
                    thread::sleep(Duration::from_millis(400));
                    settled = state.refresh_devices_internal(false).unwrap_or(settled);
                    let settled_eps: HashSet<String> =
                        settled.iter().map(|d| d.endpoint_id.clone()).collect();
                    let active_pending = tracker.reconcile(settled_eps);
                    apply_connect_actions(state, &settled, &active_pending, &mut tracker);
                    settled = lock_unpoison(&state.devices).clone();
                }

                // Auto-fallback to user-designated default output if the active hardware DAC was unplugged
                if let Some(prev_dac_ep) = last_default_hw_dac.as_deref() {
                    let still_present = settled.iter().any(|d| d.endpoint_id == prev_dac_ep);
                    if !still_present {
                        let cfg = lock_unpoison(&state.settings).clone();
                        if cfg.auto_fallback_on_dac_unplug {
                            if let Some(fb_key) = cfg.fallback_output_device_key.as_deref() {
                                if let Some(target) = settled
                                    .iter()
                                    .find(|d| {
                                        d.device_key == fb_key || d.endpoint_id == fb_key
                                    })
                                    .cloned()
                                {
                                    if !target.is_default {
                                        if let Err(err) =
                                            state.set_default_output(&target.endpoint_id)
                                        {
                                            crate::logger::record(
                                                "WARN",
                                                "hotplug",
                                                &format!(
                                                    "Fallback default-output switch failed for {}: {err}",
                                                    target.endpoint_id
                                                ),
                                            );
                                        } else {
                                            settled = lock_unpoison(&state.devices).clone();
                                            let display_title = cfg
                                                .device_aliases
                                                .get(&target.device_key)
                                                .filter(|s| !s.trim().is_empty())
                                                .cloned()
                                                .unwrap_or_else(|| target.name.clone());
                                            state.events.emit(CoreEvent::HudNotice {
                                                title: display_title,
                                                subtitle: "Fallback Output".to_string(),
                                                badge: Some("AUTO".to_string()),
                                                kind: HudNoticeKind::Auto,
                                                is_auto: true,
                                            });
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                last_default_hw_dac = settled
                    .iter()
                    .find(|d| d.is_default && d.is_hardware_dac())
                    .map(|d| d.endpoint_id.clone());

                state.events.emit(CoreEvent::TrayMenuChanged);
                state.events.emit(CoreEvent::DevicesChanged);

                // Slow-enumerating USB composite DACs or cold-booting dongles can bring up their
                // HID control collection 1-2s AFTER the Windows AudioEndpoint activates (and emit
                // no further IMMNotificationClient event). Perform up to 2 interruptible follow-up
                // probes while any newly added endpoint is still unpaired or missing hardware state.
                if !tracker.pending_ids().is_empty() {
                    let mut interrupted = false;
                    for delay_ms in [900u64, 1500u64] {
                        let awaiting = tracker.pending_ids();
                        if awaiting.is_empty() {
                            break;
                        }
                        // Abort follow-up wait immediately if another PnP notification arrives;
                        // tracker.pending_connect preserves unhandled endpoints for the next pass.
                        if rx.recv_timeout(Duration::from_millis(delay_ms)).is_ok() {
                            pending_event = true;
                            interrupted = true;
                            break;
                        }
                        let Ok(next) = state.refresh_devices_internal(false) else {
                            break;
                        };
                        let next_eps: HashSet<String> =
                            next.iter().map(|d| d.endpoint_id.clone()).collect();
                        let still_pending = tracker.reconcile(next_eps);
                        settled = next;
                        // Retry even without an upgrade: the first pass may have
                        // failed transiently while hardware was already present.
                        if !still_pending.is_empty() {
                            apply_connect_actions(state, &settled, &still_pending, &mut tracker);
                            settled = lock_unpoison(&state.devices).clone();
                            last_default_hw_dac = settled
                                .iter()
                                .find(|d| d.is_default && d.is_hardware_dac())
                                .map(|d| d.endpoint_id.clone());
                            state.events.emit(CoreEvent::TrayMenuChanged);
                            state.events.emit(CoreEvent::DevicesChanged);
                        }
                    }
                    // Uninterrupted follow-up finished: retire all remaining unhandled endpoints
                    // (both plain non-HID outputs and DACs whose connect/probe persistently failed)
                    // so unrelated future PnP events don't keep re-probing forever.
                    if !interrupted {
                        let remaining = tracker.pending_ids();
                        tracker.retire_unpaired(&remaining);
                    }
                }
            }
        }
    });

    #[cfg(windows)]
    {
        let notify_state = Arc::clone(&state);
        thread::spawn(move || {
            win_watch::run_notification_loop(notify_state, tx);
        });
    }
}

/// Continuously reconciles hardware state changed by other control surfaces
/// (vendor apps, browser consoles, physical controls). Per-driver throttling in
/// AppState keeps WalkPlay fast without polling slow serial/BLE links too often.
pub fn start_live_hardware_sync(state: Arc<AppState>) {
    thread::spawn(move || loop {
        state.wait_for_live_sync_tick(Duration::from_millis(250));
        if lock_unpoison(&state.settings).live_hardware_sync_enabled {
            state.sync_live_hardware();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::HotplugTracker;
    use std::collections::HashSet;

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn interrupted_followup_preserves_pending_connect_actions() {
        let mut tracker = HotplugTracker::new(set(&["ep_builtin"]));

        // Pass 1: DAC endpoint arrives, HID not ready yet -> stays pending
        let pending1 = tracker.reconcile(set(&["ep_builtin", "ep_dac"]));
        assert_eq!(pending1, vec!["ep_dac"]);

        // Follow-up wait is interrupted by another PnP notification (e.g. second endpoint or same set)
        let pending2 = tracker.reconcile(set(&["ep_builtin", "ep_dac", "ep_hdmi"]));
        assert_eq!(pending2, vec!["ep_dac", "ep_hdmi"]);

        // Once DAC HID pairs and connect actions complete, it is marked handled
        tracker.mark_handled("ep_dac");
        assert_eq!(tracker.pending_ids(), vec!["ep_hdmi"]);

        // Uninterrupted follow-up retires plain non-HID HDMI endpoint
        let rem = tracker.pending_ids();
        tracker.retire_unpaired(&rem);
        assert!(tracker.pending_ids().is_empty());

        // Subsequent unrelated PnP event does not re-trigger already handled endpoints
        assert!(tracker
            .reconcile(set(&["ep_builtin", "ep_dac", "ep_hdmi"]))
            .is_empty());
    }

    #[test]
    fn unplug_and_replug_rearms_connect_actions() {
        let mut tracker = HotplugTracker::new(set(&["ep_builtin"]));
        assert_eq!(
            tracker.reconcile(set(&["ep_builtin", "ep_dac"])),
            vec!["ep_dac"]
        );
        tracker.mark_handled("ep_dac");
        assert!(tracker.pending_ids().is_empty());

        // Unplug DAC
        assert!(tracker.reconcile(set(&["ep_builtin"])).is_empty());

        // Replug DAC -> must be pending again
        assert_eq!(
            tracker.reconcile(set(&["ep_builtin", "ep_dac"])),
            vec!["ep_dac"]
        );
    }
}

#[cfg(windows)]
mod win_watch {
    use crate::audio_win::{
        AUDIOFLOW_EVENT_CONTEXT, PKEY_AUDIO_ENGINE_DEVICE_FORMAT, PKEY_DEVICE_FRIENDLY_NAME,
    };
    use crate::events::CoreEvent;
    use crate::state::AppState;
    use std::collections::{HashMap, HashSet};
    use std::sync::mpsc::{self, Sender};
    use std::sync::Arc;
    use windows::core::{implement, Result as WinResult, PCWSTR};
    use windows::Win32::Foundation::{PROPERTYKEY, RPC_E_CHANGED_MODE};
    use windows::Win32::Media::Audio::Endpoints::{
        IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
    };
    use windows::Win32::Media::Audio::{
        eRender, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient,
        IMMNotificationClient_Impl, MMDeviceEnumerator, AUDIO_VOLUME_NOTIFICATION_DATA,
        DEVICE_STATE, DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    #[implement(IAudioEndpointVolumeCallback)]
    struct VolumeNotifyClient {
        endpoint_id: String,
        state: Arc<AppState>,
        soft_eq_vol_tx: Sender<(String, f32)>,
    }

    impl IAudioEndpointVolumeCallback_Impl for VolumeNotifyClient_Impl {
        fn OnNotify(&self, pnotify: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> WinResult<()> {
            if pnotify.is_null() {
                return Ok(());
            }
            let data = unsafe { *pnotify };
            if data.guidEventContext == AUDIOFLOW_EVENT_CONTEXT {
                return Ok(());
            }
            let volume = data.fMasterVolume.clamp(0.0, 1.0);
            let muted = data.bMuted.as_bool();
            self.state.mutate_device(&self.endpoint_id, |d| {
                d.volume = volume;
                d.muted = muted;
                d.volume_known = true;
            });
            // Never perform blocking disk I/O or APO snapshot writes on the COM RPC callback
            // thread; coalesce rapid volume slider drags on a dedicated debounced worker.
            let _ = self
                .soft_eq_vol_tx
                .send((self.endpoint_id.clone(), volume));
            self.state.events.emit(CoreEvent::VolumeChanged {
                endpoint_id: self.endpoint_id.clone(),
                volume,
                muted,
            });
            Ok(())
        }
    }

    #[implement(IMMNotificationClient)]
    struct AudioNotifyClient {
        refresh_tx: Sender<()>,
        resync_vol_tx: Sender<()>,
    }

    impl IMMNotificationClient_Impl for AudioNotifyClient_Impl {
        fn OnDeviceStateChanged(
            &self,
            pwstrdeviceid: &PCWSTR,
            _dwnewstate: DEVICE_STATE,
        ) -> WinResult<()> {
            if let Ok(id) = unsafe { pwstrdeviceid.to_string() } {
                crate::audio_win::invalidate_format_cache(Some(&id));
            }
            let _ = self.refresh_tx.send(());
            let _ = self.resync_vol_tx.send(());
            Ok(())
        }
        fn OnDeviceAdded(&self, pwstrdeviceid: &PCWSTR) -> WinResult<()> {
            if let Ok(id) = unsafe { pwstrdeviceid.to_string() } {
                crate::audio_win::invalidate_format_cache(Some(&id));
            }
            let _ = self.refresh_tx.send(());
            let _ = self.resync_vol_tx.send(());
            Ok(())
        }
        fn OnDeviceRemoved(&self, pwstrdeviceid: &PCWSTR) -> WinResult<()> {
            if let Ok(id) = unsafe { pwstrdeviceid.to_string() } {
                crate::audio_win::invalidate_format_cache(Some(&id));
            }
            let _ = self.refresh_tx.send(());
            let _ = self.resync_vol_tx.send(());
            Ok(())
        }
        fn OnDefaultDeviceChanged(
            &self,
            flow: EDataFlow,
            _role: ERole,
            _pwstrdefaultdeviceid: &PCWSTR,
        ) -> WinResult<()> {
            if flow == eRender {
                let _ = self.refresh_tx.send(());
            }
            Ok(())
        }
        fn OnPropertyValueChanged(
            &self,
            pwstrdeviceid: &PCWSTR,
            key: &PROPERTYKEY,
        ) -> WinResult<()> {
            // Only react to render format or friendly-name changes; volume arrives via IAudioEndpointVolumeCallback
            if *key == PKEY_AUDIO_ENGINE_DEVICE_FORMAT || *key == PKEY_DEVICE_FRIENDLY_NAME {
                if *key == PKEY_AUDIO_ENGINE_DEVICE_FORMAT {
                    if let Ok(id) = unsafe { pwstrdeviceid.to_string() } {
                        crate::audio_win::invalidate_format_cache(Some(&id));
                    }
                }
                let _ = self.refresh_tx.send(());
            }
            Ok(())
        }
    }

    struct VolumeSub {
        endpoint_vol: IAudioEndpointVolume,
        callback: IAudioEndpointVolumeCallback,
    }

    impl Drop for VolumeSub {
        fn drop(&mut self) {
            unsafe {
                let _ = self
                    .endpoint_vol
                    .UnregisterControlChangeNotify(&self.callback);
            }
        }
    }

    unsafe fn sync_volume_watchers(
        enumerator: &IMMDeviceEnumerator,
        subs: &mut HashMap<String, VolumeSub>,
        state: &Arc<AppState>,
        soft_eq_vol_tx: &Sender<(String, f32)>,
    ) {
        let Ok(collection) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
            return;
        };
        let count = collection.GetCount().unwrap_or(0);
        let mut active_ids = HashSet::with_capacity(count as usize);

        for i in 0..count {
            let Ok(dev) = collection.Item(i) else {
                continue;
            };
            let Ok(id_pwstr) = dev.GetId() else { continue };
            let id = id_pwstr.to_string().unwrap_or_default();
            CoTaskMemFree(Some(id_pwstr.as_ptr() as *const _));
            if id.is_empty() {
                continue;
            }
            active_ids.insert(id.clone());

            if subs.contains_key(&id) {
                continue;
            }
            if let Ok(endpoint_vol) = dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                let callback: IAudioEndpointVolumeCallback = VolumeNotifyClient {
                    endpoint_id: id.clone(),
                    state: Arc::clone(state),
                    soft_eq_vol_tx: soft_eq_vol_tx.clone(),
                }
                .into();
                if endpoint_vol.RegisterControlChangeNotify(&callback).is_ok() {
                    subs.insert(
                        id,
                        VolumeSub {
                            endpoint_vol,
                            callback,
                        },
                    );
                }
            }
        }

        subs.retain(|id, _| active_ids.contains(id));
    }

    pub fn run_notification_loop(state: Arc<AppState>, refresh_tx: Sender<()>) {
        // Dedicated debounced worker for Dynamic Equal-Loudness volume snapshot updates.
        // Coalesces 30-60Hz OS volume slider drags into <=22Hz updates with a 0.5% deadband
        // so the APO does not repeatedly cold-rebuild filters mid-drag.
        let (soft_eq_vol_tx, soft_eq_vol_rx) = mpsc::channel::<(String, f32)>();
        {
            let vol_state = Arc::clone(&state);
            std::thread::spawn(move || {
                let mut last_sent: HashMap<String, f32> = HashMap::new();
                while let Ok((ep_id, vol)) = soft_eq_vol_rx.recv() {
                    let mut pending: HashMap<String, f32> = HashMap::new();
                    pending.insert(ep_id, vol);
                    let deadline =
                        std::time::Instant::now() + std::time::Duration::from_millis(45);
                    while let Ok((next_ep, next_vol)) = soft_eq_vol_rx
                        .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                    {
                        pending.insert(next_ep, next_vol);
                    }
                    for (endpoint_id, latest_vol) in pending {
                        let prev = last_sent.get(&endpoint_id).copied();
                        if prev.is_some_and(|p| (p - latest_vol).abs() < 0.005) {
                            continue;
                        }
                        last_sent.insert(endpoint_id.clone(), latest_vol);
                        vol_state.sync_soft_eq_volume(&endpoint_id, latest_vol);
                    }
                }
            });
        }

        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            if hr.is_err() && hr != RPC_E_CHANGED_MODE {
                return;
            }
            let Ok(enumerator) =
                CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
            else {
                return;
            };

            let (resync_vol_tx, resync_vol_rx) = mpsc::channel::<()>();
            let client: IMMNotificationClient = AudioNotifyClient {
                refresh_tx,
                resync_vol_tx,
            }
            .into();
            if enumerator
                .RegisterEndpointNotificationCallback(&client)
                .is_err()
            {
                return;
            }

            let mut volume_subs: HashMap<String, VolumeSub> = HashMap::new();
            sync_volume_watchers(&enumerator, &mut volume_subs, &state, &soft_eq_vol_tx);

            // Re-sync volume subscriptions whenever audio devices arrive or depart
            while resync_vol_rx.recv().is_ok() {
                while resync_vol_rx.try_recv().is_ok() {}
                sync_volume_watchers(&enumerator, &mut volume_subs, &state, &soft_eq_vol_tx);
            }
        }
    }
}
