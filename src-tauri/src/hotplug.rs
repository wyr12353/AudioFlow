use std::collections::HashSet;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};

use crate::state::{lock_unpoison, AppState};
use crate::tray;

pub fn start_device_watcher(app: AppHandle) {
    let (tx, rx) = mpsc::channel::<()>();

    // Debounce & refresh worker thread
    let app_worker = app.clone();
    thread::spawn(move || {
        // Track by endpoint_id (stable across HID settle) rather than device_key, because a newly
        // plugged USB composite DAC first enumerates with device_key = endpoint_id and transitions
        // to vid:pid[:serial] ~400ms later once its HID collection finishes enumerating.
        let mut known_endpoints: HashSet<String> =
            lock_unpoison(&app_worker.state::<AppState>().devices)
                .iter()
                .map(|d| d.endpoint_id.clone())
                .collect();

        let apply_connect_actions = |state: &AppState,
                                     settled: &[crate::model::UnifiedDevice],
                                     ep_ids: &[String],
                                     handled: &mut HashSet<String>| {
            let cfg = lock_unpoison(&state.settings).clone();
            let safe_cap = (cfg.safe_volume_limit_percent.clamp(20, 100) as f32) / 100.0;

            for ep_id in ep_ids {
                if handled.contains(ep_id) {
                    continue;
                }
                let Some(dev) = settled.iter().find(|d| &d.endpoint_id == ep_id) else {
                    continue;
                };
                let is_hw_dac = dev.is_hardware_dac();
                let hw_ready = is_hw_dac && dev.hardware.is_some();

                // 1. Ear-safety volume clamp on newly plugged hardware DACs
                if is_hw_dac
                    && cfg.safe_volume_limit_enabled
                    && dev.volume > safe_cap
                    && crate::audio_win::set_endpoint_volume(&dev.endpoint_id, safe_cap).is_ok()
                {
                    state.mutate_device(&dev.endpoint_id, |d| d.volume = safe_cap);
                }

                // 2. Auto-switch active output to newly plugged hardware DAC
                if is_hw_dac
                    && cfg.auto_switch_default_on_dac_connect
                    && !dev.is_default
                    && crate::audio_win::set_default_endpoint(&dev.endpoint_id).is_ok()
                {
                    for d in lock_unpoison(&state.devices).iter_mut() {
                        d.is_default = d.endpoint_id == dev.endpoint_id;
                    }
                }

                // 3. Auto-apply bound default profile using the settled device_key
                if cfg.auto_apply_on_connect && (hw_ready || dev.is_software_eq()) {
                    let settled_key = dev.device_key.as_str();
                    let matched_profile = lock_unpoison(&state.profiles)
                        .iter()
                        .find(|p| {
                            p.auto_apply_on_connect
                                && p.device_key.as_deref() == Some(settled_key)
                        })
                        .cloned();
                    if let Some(profile) = matched_profile {
                        let _ = state.apply_profile_internal(&profile.id, Some(settled_key));
                    }
                }

                if hw_ready || dev.is_software_eq() {
                    handled.insert(ep_id.clone());
                }
            }
        };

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

            let state = app_worker.state::<AppState>();
            // reprobe_hid = false preserves already-connected DAC cache & active RAM PEQ previews
            if let Ok(devices) = state.refresh_devices_internal(false) {
                let current_eps: HashSet<String> =
                    devices.iter().map(|d| d.endpoint_id.clone()).collect();
                let added_eps: Vec<String> =
                    current_eps.difference(&known_endpoints).cloned().collect();
                known_endpoints = current_eps;

                let mut handled: HashSet<String> = HashSet::new();
                let mut settled = devices;

                if !added_eps.is_empty() {
                    // Give newly plugged USB composite HID interfaces time to settle, then pair them
                    thread::sleep(Duration::from_millis(400));
                    settled = state.refresh_devices_internal(false).unwrap_or(settled);
                    known_endpoints = settled.iter().map(|d| d.endpoint_id.clone()).collect();
                    apply_connect_actions(&state, &settled, &added_eps, &mut handled);
                }

                tray::rebuild_tray_menu(&app_worker);
                let _ = app_worker.emit("devices-changed", ());

                // Slow-enumerating USB composite DACs or cold-booting dongles can bring up their
                // HID control collection 1-2s AFTER the Windows AudioEndpoint activates (and emit
                // no further IMMNotificationClient event). Perform up to 2 interruptible follow-up
                // probes if any newly added endpoint is still unpaired or missing hardware state.
                if !added_eps.is_empty() {
                    for delay_ms in [900u64, 1500u64] {
                        let needs_followup = added_eps.iter().any(|ep_id| {
                            settled.iter().find(|d| &d.endpoint_id == ep_id).is_some_and(|d| {
                                !d.is_hardware_dac() || d.hardware.is_none()
                            })
                        });
                        if !needs_followup {
                            break;
                        }
                        // Abort follow-up wait immediately if another PnP notification arrives,
                        // preserving it for the next loop iteration.
                        if rx.recv_timeout(Duration::from_millis(delay_ms)).is_ok() {
                            pending_event = true;
                            break;
                        }
                        let Ok(next) = state.refresh_devices_internal(false) else {
                            break;
                        };
                        let upgraded = added_eps.iter().any(|ep_id| {
                            let prev = settled.iter().find(|d| &d.endpoint_id == ep_id);
                            let curr = next.iter().find(|d| &d.endpoint_id == ep_id);
                            match (prev, curr) {
                                (Some(p), Some(c)) => {
                                    (!p.is_hardware_dac() && c.is_hardware_dac())
                                        || (p.hardware.is_none() && c.hardware.is_some())
                                }
                                _ => false,
                            }
                        });
                        settled = next;
                        known_endpoints = settled.iter().map(|d| d.endpoint_id.clone()).collect();
                        if upgraded {
                            apply_connect_actions(&state, &settled, &added_eps, &mut handled);
                            tray::rebuild_tray_menu(&app_worker);
                            let _ = app_worker.emit("devices-changed", ());
                        }
                    }
                }
            }
        }
    });

    #[cfg(windows)]
    {
        let app_notify = app.clone();
        thread::spawn(move || {
            win_watch::run_notification_loop(app_notify, tx);
        });
    }
}

#[cfg(windows)]
mod win_watch {
    use crate::audio_win::{
        AUDIOFLOW_EVENT_CONTEXT, PKEY_AUDIO_ENGINE_DEVICE_FORMAT, PKEY_DEVICE_FRIENDLY_NAME,
    };
    use crate::state::AppState;
    use serde::Serialize;
    use std::collections::{HashMap, HashSet};
    use std::sync::mpsc::{self, Sender};
    use tauri::{AppHandle, Emitter, Manager};
    use windows::core::{implement, Result as WinResult, PCWSTR};
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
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
    use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;

    #[derive(Clone, Serialize)]
    #[serde(rename_all = "camelCase")]
    struct VolumeChangedPayload {
        endpoint_id: String,
        volume: f32,
        muted: bool,
    }

    #[implement(IAudioEndpointVolumeCallback)]
    struct VolumeNotifyClient {
        endpoint_id: String,
        app: AppHandle,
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
            self.app
                .state::<AppState>()
                .mutate_device(&self.endpoint_id, |d| {
                    d.volume = volume;
                    d.muted = muted;
                });
            let _ = self.app.emit(
                "volume-changed",
                VolumeChangedPayload {
                    endpoint_id: self.endpoint_id.clone(),
                    volume,
                    muted,
                },
            );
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
            _pwstrdeviceid: &PCWSTR,
            _dwnewstate: DEVICE_STATE,
        ) -> WinResult<()> {
            let _ = self.refresh_tx.send(());
            let _ = self.resync_vol_tx.send(());
            Ok(())
        }
        fn OnDeviceAdded(&self, _pwstrdeviceid: &PCWSTR) -> WinResult<()> {
            let _ = self.refresh_tx.send(());
            let _ = self.resync_vol_tx.send(());
            Ok(())
        }
        fn OnDeviceRemoved(&self, _pwstrdeviceid: &PCWSTR) -> WinResult<()> {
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
            _pwstrdeviceid: &PCWSTR,
            key: &PROPERTYKEY,
        ) -> WinResult<()> {
            // Only react to render format or friendly-name changes; volume arrives via IAudioEndpointVolumeCallback
            if *key == PKEY_AUDIO_ENGINE_DEVICE_FORMAT || *key == PKEY_DEVICE_FRIENDLY_NAME {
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
                let _ = self.endpoint_vol.UnregisterControlChangeNotify(&self.callback);
            }
        }
    }

    unsafe fn sync_volume_watchers(
        enumerator: &IMMDeviceEnumerator,
        subs: &mut HashMap<String, VolumeSub>,
        app: &AppHandle,
    ) {
        let Ok(collection) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
            return;
        };
        let count = collection.GetCount().unwrap_or(0);
        let mut active_ids = HashSet::with_capacity(count as usize);

        for i in 0..count {
            let Ok(dev) = collection.Item(i) else { continue };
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
                    app: app.clone(),
                }
                .into();
                if endpoint_vol.RegisterControlChangeNotify(&callback).is_ok() {
                    subs.insert(id, VolumeSub { endpoint_vol, callback });
                }
            }
        }

        subs.retain(|id, _| active_ids.contains(id));
    }

    pub fn run_notification_loop(app: AppHandle, refresh_tx: Sender<()>) {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            if hr.is_err() && hr != RPC_E_CHANGED_MODE {
                return;
            }
            let Ok(enumerator) = CoCreateInstance::<_, IMMDeviceEnumerator>(
                &MMDeviceEnumerator,
                None,
                CLSCTX_ALL,
            ) else {
                return;
            };

            let (resync_vol_tx, resync_vol_rx) = mpsc::channel::<()>();
            let client: IMMNotificationClient = AudioNotifyClient {
                refresh_tx,
                resync_vol_tx,
            }
            .into();
            if enumerator.RegisterEndpointNotificationCallback(&client).is_err() {
                return;
            }

            let mut volume_subs: HashMap<String, VolumeSub> = HashMap::new();
            sync_volume_watchers(&enumerator, &mut volume_subs, &app);

            // Re-sync volume subscriptions whenever audio devices arrive or depart
            while resync_vol_rx.recv().is_ok() {
                while resync_vol_rx.try_recv().is_ok() {}
                sync_volume_watchers(&enumerator, &mut volume_subs, &app);
            }
        }
    }
}
