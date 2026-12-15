mod audio_win;
mod autoeq_online;
mod commands;
mod device_db;
mod device_images;
mod drivers;
mod eq_fit;
mod hotplug;
mod logger;
mod model;
mod process_watcher;
mod soft_eq;
mod state;
mod storage;
mod tray;
mod updater;

use std::sync::atomic::Ordering;
use tauri::{Emitter, Manager, PhysicalPosition, PhysicalSize, WindowEvent};

use crate::model::WindowBounds;
use crate::state::{apply_window_appearance, lock_unpoison, AppState};

#[cfg(windows)]
mod single_instance {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use tauri::{AppHandle, Manager};
    use windows::core::w;
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0,
    };
    use windows::Win32::System::Threading::{
        CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE,
        INFINITE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

    const MUTEX_NAME: windows::core::PCWSTR = w!("Local\\AudioFlow_SingleInstance_Mutex");
    const WAKE_EVENT_NAME: windows::core::PCWSTR = w!("Local\\AudioFlow_ShowWindow_Event");

    pub struct SingleInstanceGuard {
        mutex: HANDLE,
        wake_event: isize,
        shutdown: Arc<AtomicBool>,
        listener: Arc<Mutex<Option<JoinHandle<()>>>>,
    }

    impl SingleInstanceGuard {
        /// Acquires the per-user single-instance lock.
        /// Returns `None` if another instance is already running (after signaling it to surface).
        pub fn acquire_or_signal(start_minimized: bool) -> Option<Self> {
            unsafe {
                let mutex = CreateMutexW(None, false, MUTEX_NAME).ok()?;
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let _ = CloseHandle(mutex);
                    if !start_minimized {
                        let _ = AllowSetForegroundWindow(ASFW_ANY);
                        if let Ok(evt) = OpenEventW(EVENT_MODIFY_STATE, false, WAKE_EVENT_NAME) {
                            let _ = SetEvent(evt);
                            let _ = CloseHandle(evt);
                        }
                    }
                    return None;
                }
                let wake_event = CreateEventW(None, false, false, WAKE_EVENT_NAME)
                    .map(|h| h.0 as isize)
                    .unwrap_or(0);
                Some(Self {
                    mutex,
                    wake_event,
                    shutdown: Arc::new(AtomicBool::new(false)),
                    listener: Arc::new(Mutex::new(None)),
                })
            }
        }

        pub fn wake_event_raw(&self) -> isize {
            self.wake_event
        }

        pub fn shutdown_flag(&self) -> Arc<AtomicBool> {
            Arc::clone(&self.shutdown)
        }

        pub fn listener_slot(&self) -> Arc<Mutex<Option<JoinHandle<()>>>> {
            Arc::clone(&self.listener)
        }

        pub fn is_active(&self) -> bool {
            !self.mutex.0.is_null()
        }

        /// Spawns a lightweight background waiter that surfaces the main window when a second launch occurs.
        pub fn spawn_wake_listener(
            wake_event: isize,
            shutdown: Arc<AtomicBool>,
            listener_slot: Arc<Mutex<Option<JoinHandle<()>>>>,
            app: AppHandle,
        ) {
            if wake_event == 0 {
                return;
            }
            let handle = std::thread::spawn(move || unsafe {
                let evt = HANDLE(wake_event as *mut core::ffi::c_void);
                while WaitForSingleObject(evt, INFINITE) == WAIT_OBJECT_0 {
                    if shutdown.load(Ordering::Acquire) {
                        break;
                    }
                    app.state::<crate::state::AppState>()
                        .shown_once
                        .store(true, Ordering::SeqCst);
                    crate::tray::show_main_window(&app);
                }
            });
            if let Ok(mut slot) = listener_slot.lock() {
                *slot = Some(handle);
            }
        }
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            self.shutdown.store(true, Ordering::Release);
            unsafe {
                if self.wake_event != 0 {
                    let evt = HANDLE(self.wake_event as *mut core::ffi::c_void);
                    let _ = SetEvent(evt);
                    if let Ok(mut slot) = self.listener.lock() {
                        if let Some(handle) = slot.take() {
                            let _ = handle.join();
                        }
                    }
                    let _ = CloseHandle(evt);
                }
                let _ = CloseHandle(self.mutex);
            }
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let start_minimized = std::env::args().any(|a| a == "--minimized");

    #[cfg(windows)]
    let Some(_instance_guard) =
        single_instance::SingleInstanceGuard::acquire_or_signal(start_minimized)
    else {
        return;
    };
    #[cfg(windows)]
    let (wake_event, wake_shutdown, wake_listener) = (
        _instance_guard.wake_event_raw(),
        _instance_guard.shutdown_flag(),
        _instance_guard.listener_slot(),
    );

    #[cfg(windows)]
    let single_instance_active = _instance_guard.is_active();
    #[cfg(not(windows))]
    let single_instance_active = false;

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState::new(start_minimized, single_instance_active))
        .setup(move |app| {
            let handle = app.handle().clone();

            #[cfg(windows)]
            single_instance::SingleInstanceGuard::spawn_wake_listener(
                wake_event,
                wake_shutdown,
                wake_listener,
                handle.clone(),
            );

            // Match native Win32 DWM material + WebView2 background before window is ever shown
            let init_settings = lock_unpoison(&app.state::<AppState>().settings).clone();
            apply_window_appearance(&handle, &init_settings.theme, &init_settings.chrome_material);

            if let Some(win) = handle.get_webview_window("main") {
                if init_settings.remember_window_bounds {
                    if let Some(bounds) = init_settings.window_bounds {
                        restore_window_bounds(&win, bounds);
                    }
                }
                if init_settings.start_always_on_top {
                    let _ = win.set_always_on_top(true);
                }
            }

            tray::setup_tray(&handle)?;

            // Seed the diagnostics log ring with the launch context (version / tray start mode),
            // so a user-reported issue always has a known-good first line to diff against.
            let boot_state = app.state::<AppState>();
            logger::info(
                "app",
                &format!(
                    "startup v{} · start_minimized={} · single_instance={}",
                    app.package_info().version,
                    boot_state.start_minimized,
                    boot_state.single_instance_active
                ),
            );

            // Run initial multi-transport device discovery off the main GUI thread so slow BLE/SPP
            // or multi-endpoint enumeration never delays window startup.
            let scan_handle = handle.clone();
            std::thread::spawn(move || {
                let _ = scan_handle.state::<AppState>().refresh_devices_internal(true);
                tray::rebuild_tray_menu(&scan_handle);
                let _ = scan_handle.emit("devices-changed", ());
                hotplug::start_device_watcher(scan_handle.clone());
                process_watcher::start_process_watcher(scan_handle);
            });

            // Non-blocking background update check on startup if enabled
            if init_settings.auto_check_updates {
                let upd_handle = handle.clone();
                let upd_channel = init_settings.update_channel.clone();
                let cur_ver = app.package_info().version.to_string();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(4));
                    if let Ok(res) = updater::check_for_updates(&cur_ver, &upd_channel) {
                        *lock_unpoison(&upd_handle.state::<AppState>().latest_update) =
                            Some(res.clone());
                        if res.has_update {
                            let _ = upd_handle.emit("update-available", res);
                        }
                    }
                });
            }

            // Safety fallback: guarantee window reveals if frontend ready_to_show is delayed
            if !app.state::<AppState>().start_minimized {
                let fallback_handle = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(700));
                    let st = fallback_handle.state::<AppState>();
                    if !st.shown_once.swap(true, Ordering::SeqCst) {
                        if let Some(win) = fallback_handle.get_webview_window("main") {
                            let _ = win.show();
                            let _ = win.set_focus();
                        }
                    }
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } => {
                persist_window_bounds(window);
                let close_to_tray = lock_unpoison(&window.app_handle().state::<AppState>().settings)
                    .close_to_tray;
                if close_to_tray {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
            WindowEvent::ThemeChanged(_) => {
                let s = lock_unpoison(&window.app_handle().state::<AppState>().settings).clone();
                if s.theme == "system" {
                    apply_window_appearance(window.app_handle(), &s.theme, &s.chrome_material);
                }
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_devices,
            commands::refresh_devices,
            commands::select_device,
            commands::set_audio_format,
            commands::set_default_device,
            commands::set_volume,
            commands::set_mute,
            commands::play_volume_chime,
            commands::apply_hardware_controls,
            commands::invalidate_peq_ram,
            commands::apply_peq_ram,
            commands::commit_peq_flash,
            commands::set_peq_enabled,
            commands::select_peq_slot,
            commands::pick_authorized_file,
            commands::list_profiles,
            commands::save_profile,
            commands::delete_profile,
            commands::apply_profile,
            commands::list_running_processes,
            commands::parse_autoeq_text,
            commands::export_autoeq_text,
            commands::import_autoeq_file,
            commands::export_autoeq_file,
            commands::ready_to_show,
            commands::get_settings,
            commands::update_settings,
            commands::reset_settings,
            commands::export_backup_file,
            commands::import_backup_file,
            commands::open_data_dir,
            commands::get_diagnostics,
            commands::get_soft_eq_status,
            commands::install_soft_eq,
            commands::cancel_soft_eq_install,
            commands::install_soft_eq_from_file,
            commands::open_soft_eq_selector,
            commands::open_soft_eq_download_page,
            commands::open_soft_eq_config_dir,
            commands::check_for_updates,
            commands::get_cached_update,
            commands::download_and_install_update,
            commands::open_external_url,
            commands::sync_autoeq_index,
            commands::search_autoeq_index,
            commands::fetch_autoeq_profile,
            commands::fit_peq_from_fr,
            commands::get_target_curve_overlay,
            commands::read_text_file,
            commands::save_png_file,
            commands::get_device_image,
            commands::set_custom_device_image,
            commands::clear_custom_device_image,
        ])
        .run(tauri::generate_context!())
        .expect("error while running AudioFlow");
}

fn restore_window_bounds(win: &tauri::WebviewWindow, bounds: WindowBounds) {
    if bounds.width < 820 || bounds.height < 560 {
        return;
    }
    let _ = win.set_size(PhysicalSize::new(bounds.width, bounds.height));
    // Verify saved position intersects at least one active monitor so disconnected screens never strand the window
    let visible_on_any_monitor = win
        .available_monitors()
        .map(|monitors| {
            monitors.iter().any(|m| {
                let pos = m.position();
                let sz = m.size();
                let cx = bounds.x + (bounds.width as i32) / 2;
                let cy = bounds.y + (bounds.height as i32) / 2;
                cx >= pos.x
                    && cx <= pos.x + sz.width as i32
                    && cy >= pos.y
                    && cy <= pos.y + sz.height as i32
            })
        })
        .unwrap_or(false);
    if visible_on_any_monitor {
        let _ = win.set_position(PhysicalPosition::new(bounds.x, bounds.y));
    }
    if bounds.maximized {
        let _ = win.maximize();
    }
}

fn persist_window_bounds(window: &tauri::Window) {
    let state = window.app_handle().state::<AppState>();
    let remember = lock_unpoison(&state.settings).remember_window_bounds;
    if !remember || window.is_minimized().unwrap_or(false) {
        return;
    }
    let maximized = window.is_maximized().unwrap_or(false);
    let Ok(pos) = window.outer_position() else {
        return;
    };
    let Ok(size) = window.inner_size() else {
        return;
    };
    if size.width < 820 || size.height < 560 {
        return;
    }
    let mut guard = lock_unpoison(&state.settings);
    let next = if maximized {
        // Keep last non-maximized size/pos if available so unmaximizing restores cleanly
        match guard.window_bounds {
            Some(prev) => WindowBounds { maximized: true, ..prev },
            None => WindowBounds {
                x: pos.x,
                y: pos.y,
                width: size.width,
                height: size.height,
                maximized: true,
            },
        }
    } else {
        WindowBounds {
            x: pos.x,
            y: pos.y,
            width: size.width,
            height: size.height,
            maximized: false,
        }
    };
    if guard.window_bounds != Some(next) {
        guard.window_bounds = Some(next);
        let _ = storage::save_settings(&guard);
    }
}

#[cfg(test)]
mod live_hw_tests {
    use super::*;
    use crate::model::{AudioFormat, DacFilter, DacWorkMode, GainMode};

    /// Run manually with: cargo test live_tp35_pro_verification -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_tp35_pro_verification() {
        let state = AppState::new(false, false);
        let devices = state.refresh_devices_internal(true).expect("refresh_devices failed");
        println!("=== DISCOVERED {} AUDIO DEVICES ===", devices.len());
        for d in &devices {
            println!(
                "  - {} | default={} | fmt={:?} ({} supported) | driver={:?} | vid={:?} pid={:?} | fw={:?}",
                d.name,
                d.is_default,
                d.current_format,
                d.supported_formats.len(),
                d.capabilities.as_ref().map(|c| &c.driver_name),
                d.vid.map(|v| format!("{v:04X}")),
                d.pid.map(|p| format!("{p:04X}")),
                d.hardware.as_ref().and_then(|h| h.firmware_version.as_ref()),
            );
        }

        let tp35 = devices
            .iter()
            .find(|d| d.vid == Some(0x3302) && d.pid == Some(0x43E6))
            .expect("EPZ TP35 Pro not paired! Check ContainerId pairing.");

        let orig_fmt = tp35.current_format.expect("missing current_format");
        let orig_hw = tp35.hardware.clone().expect("missing hardware state");
        let hid_path = tp35.hid_path.as_deref().expect("missing hid_path");
        let caps = tp35.capabilities.as_ref().expect("missing caps");
        let drv = state.registry.by_id("walkplay").expect("missing walkplay driver");

        println!(
            "TP35 Pro paired OK! Initial HW: fw={:?} filter={:?} gain={:?} work={:?} led={:?} global_gain={} bands={}",
            orig_hw.firmware_version,
            orig_hw.dac_filter,
            orig_hw.gain_mode,
            orig_hw.dac_work_mode,
            orig_hw.led_enabled,
            orig_hw.global_gain_db,
            orig_hw.bands.len()
        );

        // 1. Test DAC_FILTER write + readback + restore
        let alt_filter = if orig_hw.dac_filter == Some(DacFilter::SlowLL) {
            DacFilter::FastLL
        } else {
            DacFilter::SlowLL
        };
        drv.set_dac_filter(hid_path, alt_filter).unwrap();
        let after_flt = drv.read_state(hid_path, caps).unwrap();
        assert_eq!(after_flt.dac_filter, Some(alt_filter));
        if let Some(of) = orig_hw.dac_filter {
            drv.set_dac_filter(hid_path, of).unwrap();
        }

        // 2. Test DAC_WORK_MODE write + readback + restore
        let alt_work = if orig_hw.dac_work_mode == Some(DacWorkMode::ClassH) {
            DacWorkMode::ClassAB
        } else {
            DacWorkMode::ClassH
        };
        drv.set_dac_work_mode(hid_path, alt_work).unwrap();
        let after_work = drv.read_state(hid_path, caps).unwrap();
        assert_eq!(after_work.dac_work_mode, Some(alt_work));
        if let Some(ow) = orig_hw.dac_work_mode {
            drv.set_dac_work_mode(hid_path, ow).unwrap();
        }

        // 3. Test GAIN_MODE write + readback + restore
        let alt_gain = if orig_hw.gain_mode == Some(GainMode::High) {
            GainMode::Low
        } else {
            GainMode::High
        };
        drv.set_gain_mode(hid_path, alt_gain).unwrap();
        let after_gain = drv.read_state(hid_path, caps).unwrap();
        assert_eq!(after_gain.gain_mode, Some(alt_gain));
        if let Some(og) = orig_hw.gain_mode {
            drv.set_gain_mode(hid_path, og).unwrap();
        }

        // 3b. Test LED_SWITCH write + readback + restore
        if let Some(orig_led) = orig_hw.led_enabled {
            let alt_led = !orig_led;
            drv.set_led_enabled(hid_path, alt_led).unwrap();
            let after_led = drv.read_state(hid_path, caps).unwrap();
            assert_eq!(after_led.led_enabled, Some(alt_led));
            drv.set_led_enabled(hid_path, orig_led).unwrap();
            let restored_led = drv.read_state(hid_path, caps).unwrap();
            assert_eq!(restored_led.led_enabled, Some(orig_led));
        }

        // 4. Test PEQ RAM live preview + readback + restore (uses single-channel batch)
        let mut mod_bands = orig_hw.bands.clone();
        mod_bands[0].gain = 2.5;
        drv.apply_peq_ram(hid_path, orig_hw.peq_slot, 0.0, &mod_bands).unwrap();
        let after_peq = drv.read_state(hid_path, caps).unwrap();
        assert!((after_peq.bands[0].gain - 2.5).abs() < 0.05);
        drv.apply_peq_ram(hid_path, orig_hw.peq_slot, orig_hw.global_gain_db, &orig_hw.bands)
            .unwrap();

        // 5. Test Windows IPolicyConfig::SetDeviceFormat switch + verify + restore
        let alt_fmt = AudioFormat {
            channels: 2,
            bit_depth: 24,
            sample_rate: 96_000,
        };
        audio_win::set_device_format(&tp35.endpoint_id, alt_fmt).expect("SetDeviceFormat failed");
        std::thread::sleep(std::time::Duration::from_millis(200));
        let refreshed = audio_win::enumerate_render_endpoints().unwrap();
        let now_fmt = refreshed
            .iter()
            .find(|e| e.id == tp35.endpoint_id)
            .unwrap()
            .current_format;
        assert_eq!(now_fmt, Some(alt_fmt));
        audio_win::set_device_format(&tp35.endpoint_id, orig_fmt)
            .expect("Restore format failed");
        println!("=== ALL LIVE TP35 PRO VERIFICATIONS PASSED & RESTORED ===");
    }
}
