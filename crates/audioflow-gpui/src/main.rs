#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod anim;
mod app;
mod backdrop_blur;
mod i18n;
mod platform;
mod schedulers;
mod theme;
mod views;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use audioflow_core::events::CoreEvent;
use audioflow_core::{hotplug, lock_unpoison, logger, process_watcher, storage, updater, AppState};
use gpui_kit::*;

use crate::app::AudioFlowApp;
use crate::platform::dwm;
use crate::platform::hotkeys;
use crate::platform::hud;
use crate::platform::single_instance::SingleInstanceGuard;
use crate::platform::tray;
use crate::platform::ShellCommand;

fn main() {
    let cli_args: Vec<String> = std::env::args().collect();
    if let Some(exit_code) = audioflow_core::libusb0_driver::maybe_handle_cli_helper_args(&cli_args)
    {
        std::process::exit(exit_code);
    }

    let start_minimized = cli_args.iter().any(|a| a == "--minimized");

    let Some(instance_guard) = SingleInstanceGuard::acquire_or_signal(start_minimized) else {
        return;
    };
    let single_instance_active = instance_guard.is_active();

    let state = Arc::new(AppState::new(start_minimized, single_instance_active));
    let init_settings = lock_unpoison(&state.settings).clone();

    logger::info(
        "app",
        &format!(
            "booting AudioFlow GPUI v{} (start_minimized={}, single_instance={})",
            audioflow_core::APP_VERSION,
            state.start_minimized,
            single_instance_active
        ),
    );

    let (shell_tx, shell_rx) = mpsc::channel::<ShellCommand>();
    dwm::sync_native_menu_theme(&init_settings.theme);
    instance_guard.spawn_wake_listener(shell_tx.clone());
    tray::spawn_tray_thread(Arc::clone(&state), shell_tx.clone());
    hud::spawn_hud_thread(Arc::clone(&state));
    hotkeys::spawn_hotkey_thread(Arc::clone(&state), shell_tx.clone());

    // Initial background scan + watchers
    {
        let scan_state = Arc::clone(&state);
        std::thread::spawn(move || {
            let _ = scan_state.refresh_devices_internal(true);
            scan_state
                .startup_scan_complete
                .store(true, Ordering::Release);
            scan_state.events.emit(CoreEvent::TrayMenuChanged);
            scan_state.events.emit(CoreEvent::DevicesChanged);
            hotplug::start_device_watcher(Arc::clone(&scan_state));
            hotplug::start_live_hardware_sync(Arc::clone(&scan_state));
            process_watcher::start_process_watcher(scan_state);
        });
    }

    if init_settings.auto_check_updates {
        let upd_state = Arc::clone(&state);
        let channel = init_settings.update_channel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(4));
            if let Ok(res) = updater::check_for_updates(audioflow_core::APP_VERSION, &channel) {
                let has_update = res.has_update;
                *lock_unpoison(&upd_state.latest_update) = Some(res.clone());
                if has_update {
                    upd_state.events.emit(CoreEvent::UpdateAvailable(res));
                }
            }
        });
    }

    let allow_quit = Arc::new(AtomicBool::new(false));
    let state_for_app = Arc::clone(&state);
    let allow_quit_for_app = Arc::clone(&allow_quit);

    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);

            let settings = lock_unpoison(&state_for_app.settings).clone();
            let bounds = if settings.remember_window_bounds {
                settings.window_bounds.map(|b| {
                    let rect = Bounds::new(
                        point(px(b.x as f32), px(b.y as f32)),
                        size(px(b.width.max(980) as f32), px(b.height.max(680) as f32)),
                    );
                    if b.maximized {
                        WindowBounds::Maximized(rect)
                    } else {
                        WindowBounds::Windowed(rect)
                    }
                })
            } else {
                None
            }
            .unwrap_or_else(|| WindowBounds::centered(None, size(px(1220.0), px(840.0)), cx));

            let options = WindowOptions {
                window_bounds: Some(bounds),
                titlebar: Some(TitlebarOptions {
                    title: Some("AudioFlow".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                show: !state_for_app.start_minimized,
                focus: !state_for_app.start_minimized,
                is_resizable: true,
                is_minimizable: true,
                window_background: dwm::initial_background_for_material(&settings.chrome_material),
                window_min_size: Some(size(px(980.0), px(680.0))),
                app_id: Some("com.audioflow.desktop".into()),
                ..Default::default()
            };

            let state_open = Arc::clone(&state_for_app);
            let allow_quit_open = Arc::clone(&allow_quit_for_app);

            cx.spawn(async move |cx| {
                let open_task = cx.update(|cx| {
                    gpui_kit::open_window(options, cx, move |window, cx| {
                        let hwnd = dwm::window_hwnd_raw(window).unwrap_or(0);
                        dwm::apply_window_icon(hwnd);
                        let s = lock_unpoison(&state_open.settings).clone();
                        if s.start_always_on_top {
                            dwm::set_always_on_top(hwnd, true);
                        }

                        let close_state = Arc::clone(&state_open);
                        let close_quit = Arc::clone(&allow_quit_open);
                        window.on_window_should_close(cx, move |window, _cx| {
                            let cur_hwnd = dwm::window_hwnd_raw(window).unwrap_or(0);
                            {
                                let mut cfg = lock_unpoison(&close_state.settings);
                                if cfg.remember_window_bounds {
                                    if let Some(wb) = dwm::query_window_bounds(cur_hwnd) {
                                        if cfg.window_bounds != Some(wb) {
                                            cfg.window_bounds = Some(wb);
                                            if let Err(error) = storage::save_settings(&cfg) {
                                                logger::record(
                                                    "WARN",
                                                    "window",
                                                    &format!(
                                                        "failed to save window bounds: {error}"
                                                    ),
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                            if close_quit.load(Ordering::Acquire) {
                                return true;
                            }
                            let close_to_tray = lock_unpoison(&close_state.settings).close_to_tray;
                            let tray_available = close_state
                                .tray_available
                                .load(std::sync::atomic::Ordering::Acquire);
                            if close_to_tray && tray_available {
                                dwm::hide_window(cur_hwnd);
                                return false;
                            }
                            true
                        });

                        cx.new(|cx| {
                            AudioFlowApp::new(
                                Arc::clone(&state_open),
                                Arc::clone(&allow_quit_open),
                                window,
                                cx,
                            )
                        })
                    })
                });
                let Ok((win_handle, _view)) = open_task.await else {
                    return;
                };

                loop {
                    while let Ok(cmd) = shell_rx.try_recv() {
                        match cmd {
                            ShellCommand::ShowMainWindow => {
                                let _ = cx.update_window(win_handle, |_, window, cx| {
                                    if let Some(hwnd) = dwm::window_hwnd_raw(window) {
                                        dwm::show_and_focus_window(hwnd);
                                    }
                                    cx.activate(true);
                                    window.activate_window();
                                });
                            }
                            ShellCommand::ToggleMainWindow => {
                                let _ = cx.update_window(win_handle, |_, window, cx| {
                                    if let Some(hwnd) = dwm::window_hwnd_raw(window) {
                                        if dwm::is_window_visible(hwnd) {
                                            dwm::hide_window(hwnd);
                                        } else {
                                            dwm::show_and_focus_window(hwnd);
                                            cx.activate(true);
                                            window.activate_window();
                                        }
                                    }
                                });
                            }
                            ShellCommand::QuitApp => {
                                allow_quit_for_app.store(true, Ordering::Release);
                                cx.update(|cx| cx.quit());
                                return;
                            }
                        }
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(50))
                        .await;
                }
            })
            .detach();
        });

    drop(instance_guard);
}
