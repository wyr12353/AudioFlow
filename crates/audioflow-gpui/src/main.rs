#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod anim;
mod app;
mod backdrop_blur;
mod i18n;
mod platform;
mod schedulers;
mod smooth_scroll;
mod theme;
mod views;

use std::rc::Rc;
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

pub(crate) const WINDOW_MIN_WIDTH: f32 = 760.0;
pub(crate) const WINDOW_MIN_HEIGHT: f32 = 540.0;
const WINDOW_PERSIST_MIN_WIDTH: f32 = 480.0;
const WINDOW_PERSIST_MIN_HEIGHT: f32 = 360.0;
const WINDOW_DEFAULT_WIDTH: f32 = 1060.0;
const WINDOW_DEFAULT_HEIGHT: f32 = 720.0;

/// Snapshot the main window geometry in GPUI's coordinate space (logical client
/// pixels), matching what `WindowOptions::window_bounds` expects on restore.
///
/// Win32 `GetWindowPlacement` returns physical pixels of the outer window rect
/// (frame included); feeding those back as logical pixels made GPUI scale them
/// by the display factor again on the next launch, so on a 125% display the
/// window grew every restart until it stuck at the maximized tracking size.
fn capture_window_bounds(window: &Window, cx: &App) -> Option<audioflow_core::model::WindowBounds> {
    let (rect, maximized) = match window.window_bounds() {
        WindowBounds::Windowed(rect) => (rect, false),
        WindowBounds::Maximized(rect) => (rect, true),
        WindowBounds::Fullscreen(rect) => (rect, true),
    };
    let width = f32::from(rect.size.width);
    let height = f32::from(rect.size.height);
    if !width.is_finite()
        || !height.is_finite()
        || width < WINDOW_PERSIST_MIN_WIDTH
        || height < WINDOW_PERSIST_MIN_HEIGHT
    {
        return None;
    }
    let display_uuid = window
        .display(cx)
        .and_then(|display| display.uuid().ok())
        .map(|uuid| uuid.to_string());
    Some(audioflow_core::model::WindowBounds {
        x: f32::from(rect.origin.x).round() as i32,
        y: f32::from(rect.origin.y).round() as i32,
        width: width.round() as u32,
        height: height.round() as u32,
        maximized,
        display_uuid,
    })
}

pub(crate) fn persist_window_bounds(state: &AppState, window: &Window, cx: &App) {
    if !lock_unpoison(&state.settings).remember_window_bounds {
        return;
    }
    let Some(bounds) = capture_window_bounds(window, cx) else {
        return;
    };
    let _write_guard = lock_unpoison(&state.settings_write_lock);
    let mut cfg = lock_unpoison(&state.settings);
    if !cfg.remember_window_bounds || cfg.window_bounds.as_ref() == Some(&bounds) {
        return;
    }
    cfg.window_bounds = Some(bounds);
    if let Err(error) = storage::save_settings(&cfg) {
        logger::record(
            "WARN",
            "window",
            &format!("failed to save window bounds: {error}"),
        );
    } else {
        let revision = state.settings_revision.fetch_add(1, Ordering::AcqRel) + 1;
        state
            .settings_saved_revision
            .store(revision, Ordering::Release);
    }
}

/// Pick the startup window bounds and target display.
///
/// Saved geometry is logical client pixels captured on a specific display. On
/// startup the display is looked up by its stable UUID (then by whichever
/// display contains the saved center, then the primary display), and the
/// rectangle is clamped inside that display's visible work area. This keeps a
/// window parked on a secondary monitor there, and adapts gracefully to DPI
/// scale changes, smaller resolutions and taskbar changes.
fn resolve_initial_window(
    settings: &audioflow_core::model::AppSettings,
    cx: &App,
) -> (WindowBounds, Option<DisplayId>, Size<Pixels>) {
    let clamp_min_for = |display: Option<&Rc<dyn PlatformDisplay>>| -> Size<Pixels> {
        if let Some(d) = display {
            let visible = d.visible_bounds();
            let vis_w = f32::from(visible.size.width).max(WINDOW_PERSIST_MIN_WIDTH);
            let vis_h = f32::from(visible.size.height).max(WINDOW_PERSIST_MIN_HEIGHT);
            size(
                px(WINDOW_MIN_WIDTH.min(vis_w)),
                px(WINDOW_MIN_HEIGHT.min(vis_h)),
            )
        } else {
            size(px(WINDOW_MIN_WIDTH), px(WINDOW_MIN_HEIGHT))
        }
    };
    let default_bounds = || {
        let primary = cx.primary_display();
        let min_sz = clamp_min_for(primary.as_ref());
        (
            WindowBounds::centered(
                None,
                size(px(WINDOW_DEFAULT_WIDTH), px(WINDOW_DEFAULT_HEIGHT)),
                cx,
            ),
            None,
            min_sz,
        )
    };
    let Some(saved) = settings
        .remember_window_bounds
        .then(|| settings.window_bounds.clone())
        .flatten()
    else {
        return default_bounds();
    };

    let displays = cx.displays();
    let saved_x = saved.x as f32;
    let saved_y = saved.y as f32;
    let saved_w = (saved.width as f32).max(WINDOW_MIN_WIDTH);
    let saved_h = (saved.height as f32).max(WINDOW_MIN_HEIGHT);
    let center_x = saved_x + saved_w * 0.5;
    let center_y = saved_y + saved_h * 0.5;

    let by_uuid = saved.display_uuid.as_deref().and_then(|uuid| {
        displays
            .iter()
            .find(|d| d.uuid().ok().is_some_and(|u| u.to_string() == uuid))
            .cloned()
    });
    let by_position = displays
        .iter()
        .find(|d| {
            let bounds = d.bounds();
            let left = f32::from(bounds.origin.x);
            let top = f32::from(bounds.origin.y);
            center_x >= left
                && center_x <= left + f32::from(bounds.size.width)
                && center_y >= top
                && center_y <= top + f32::from(bounds.size.height)
        })
        .cloned();
    let Some(display): Option<Rc<dyn PlatformDisplay>> = by_uuid
        .or(by_position)
        .or_else(|| cx.primary_display())
        .or_else(|| displays.first().cloned())
    else {
        return default_bounds();
    };

    let display_id = display.id();
    let min_sz = clamp_min_for(Some(&display));
    let visible = display.visible_bounds();
    let vis_left = f32::from(visible.origin.x);
    let vis_top = f32::from(visible.origin.y);
    let vis_w = f32::from(visible.size.width).max(1.0);
    let vis_h = f32::from(visible.size.height).max(1.0);

    // Shrink to the work area when the display is smaller than the saved
    // window; never grow beyond the remembered logical size.
    let width = saved_w.min(vis_w).max(WINDOW_MIN_WIDTH.min(vis_w));
    let height = saved_h.min(vis_h).max(WINDOW_MIN_HEIGHT.min(vis_h));
    let max_x = vis_left + (vis_w - width).max(0.0);
    let max_y = vis_top + (vis_h - height).max(0.0);
    let x = saved_x.clamp(vis_left, max_x);
    let y = saved_y.clamp(vis_top, max_y);

    let rect = Bounds::new(point(px(x), px(y)), size(px(width), px(height)));
    let bounds = if saved.maximized {
        WindowBounds::Maximized(rect)
    } else {
        WindowBounds::Windowed(rect)
    };
    (bounds, Some(display_id), min_sz)
}

fn main() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = format!("{info}");
        logger::record("PANIC", "app", &msg);
        eprintln!("[PANIC] {msg}");
        default_hook(info);
    }));

    let cli_args: Vec<String> = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    if let Some(exit_code) = audioflow_core::libusb0_driver::maybe_handle_cli_helper_args(&cli_args)
    {
        std::process::exit(exit_code);
    }
    if let Some(update_args) = updater::parse_self_update_ui_args(&cli_args) {
        views::updater_window::run(update_args);
        return;
    }
    updater::cleanup_stale_self_updater();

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
            let revision = upd_state.update_channel_revision.load(Ordering::Acquire);
            std::thread::sleep(Duration::from_secs(4));
            if upd_state.update_channel_revision.load(Ordering::Acquire) != revision {
                return;
            }
            if let Ok(res) = updater::check_for_updates(audioflow_core::APP_VERSION, &channel) {
                if upd_state.update_channel_revision.load(Ordering::Acquire) != revision {
                    return;
                }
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
            let (bounds, display_id, min_window_size) = resolve_initial_window(&settings, cx);
            let initial_material = if settings.skip_splash {
                settings.chrome_material.as_str()
            } else {
                "acrylic"
            };

            let options = WindowOptions {
                window_bounds: Some(bounds),
                display_id,
                titlebar: Some(TitlebarOptions {
                    title: Some("AudioFlow".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                show: !state_for_app.start_minimized,
                focus: !state_for_app.start_minimized,
                is_resizable: true,
                is_minimizable: true,
                window_background: dwm::initial_background_for_material(initial_material),
                window_min_size: Some(min_window_size),
                app_id: Some("com.audioflow.desktop".into()),
                ..Default::default()
            };

            let state_open = Arc::clone(&state_for_app);
            let state_shell = Arc::clone(&state_for_app);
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

                        let view = cx.new(|cx| {
                            AudioFlowApp::new(
                                Arc::clone(&state_open),
                                Arc::clone(&allow_quit_open),
                                window,
                                cx,
                            )
                        });
                        let close_view = view.downgrade();
                        let close_state = Arc::clone(&state_open);
                        let close_quit = Arc::clone(&allow_quit_open);
                        window.on_window_should_close(cx, move |window, cx| {
                            let cur_hwnd = dwm::window_hwnd_raw(window).unwrap_or(0);
                            persist_window_bounds(&close_state, window, cx);
                            if close_quit.load(Ordering::Acquire) {
                                return true;
                            }
                            let close_to_tray = lock_unpoison(&close_state.settings).close_to_tray;
                            let tray_available = close_state
                                .tray_available
                                .load(std::sync::atomic::Ordering::Acquire);
                            if close_to_tray && tray_available {
                                let _ = close_view.update(cx, |this, cx| this.stop_test_tone(cx));
                                dwm::hide_window(cur_hwnd);
                                return false;
                            }
                            close_state.events.emit(CoreEvent::QuitRequested);
                            false
                        });
                        view
                    })
                });
                let Ok((win_handle, view)) = open_task.await else {
                    return;
                };

                // Event-driven bridge: blocks in OS condvar/mpsc wait (0% CPU, 0 timers
                // when idle/hidden in tray) and wakes this GPUI task immediately on command.
                let (shell_async_tx, shell_async_rx) =
                    crate::platform::async_wake::async_channel::<ShellCommand>();
                let _ = std::thread::Builder::new()
                    .name("audioflow-shell-bridge".into())
                    .spawn(move || {
                        while let Ok(cmd) = shell_rx.recv() {
                            if !shell_async_tx.send(cmd) {
                                break;
                            }
                        }
                    });

                while let Some(first_cmd) = shell_async_rx.recv().await {
                    let mut cmds = vec![first_cmd];
                    while let Some(cmd) = shell_async_rx.try_recv() {
                        cmds.push(cmd);
                    }
                    for cmd in cmds {
                        match cmd {
                            ShellCommand::ShowMainWindow => {
                                let _ = cx.update_window(win_handle, |_, window, cx| {
                                    if let Some(img_path) = view.read(cx).active_device_image_path()
                                    {
                                        backdrop_blur::ensure_photo_loaded_sync(&img_path);
                                    }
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
                                            view.update(cx, |this, cx| {
                                                this.stop_test_tone(cx);
                                            });
                                            dwm::hide_window(hwnd);
                                        } else {
                                            if let Some(img_path) =
                                                view.read(cx).active_device_image_path()
                                            {
                                                backdrop_blur::ensure_photo_loaded_sync(&img_path);
                                            }
                                            dwm::show_and_focus_window(hwnd);
                                            cx.activate(true);
                                            window.activate_window();
                                        }
                                    }
                                });
                            }
                            ShellCommand::QuitApp => {
                                let quit_state = Arc::clone(&state_shell);
                                let _ = cx.update_window(win_handle, |_, window, cx| {
                                    // The tray/update quit path bypasses the
                                    // window-close handler, so save geometry here too.
                                    // Avoid flashing a hidden tray window onto screen;
                                    // AudioFlowApp will reveal the window only if an
                                    // unsaved-PEQ confirmation modal is needed.
                                    persist_window_bounds(&quit_state, window, cx);
                                    quit_state.events.emit(CoreEvent::QuitRequested);
                                });
                            }
                        }
                    }
                }
            })
            .detach();
        });

    drop(instance_guard);
}
