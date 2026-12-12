use std::sync::atomic::Ordering;
use tauri::menu::{Menu, MenuBuilder, MenuItem, PredefinedMenuItem, SubmenuBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

use crate::model::{AudioFormat, GainMode};
use crate::state::{lock_unpoison, AppState};

const TRAY_ID: &str = "audioflow-tray";

pub fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = build_menu(app)?;
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("AudioFlow")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        })
        .on_menu_event(|app, event| {
            handle_menu_event(app, event.id().as_ref());
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    builder.build(app)?;
    Ok(())
}

pub fn rebuild_tray_menu(app: &AppHandle) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        if let Ok(menu) = build_menu(app) {
            let _ = tray.set_menu(Some(menu));
        }
    }
}

pub fn show_main_window(app: &AppHandle) {
    app.state::<AppState>()
        .shown_once
        .store(true, Ordering::SeqCst);
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let state = app.state::<AppState>();
    let settings = lock_unpoison(&state.settings).clone();
    let is_en = settings.language.starts_with("en");
    let devices = lock_unpoison(&state.devices).clone();
    let profiles = lock_unpoison(&state.profiles).clone();

    // Tray always tracks the system's active default output device (never sidebar selection)
    let active_dev = devices
        .iter()
        .find(|d| d.is_default)
        .or_else(|| devices.first());

    let mut mb = MenuBuilder::new(app);

    let header_text = if let Some(dev) = active_dev {
        let fmt = dev
            .current_format
            .map(|f| format!(" · {}bit/{}k", f.bit_depth, format_khz(f.sample_rate)))
            .unwrap_or_default();
        format!("{}{}", dev.name, fmt)
    } else if is_en {
        "No Audio Device".to_string()
    } else {
        "未检测到音频设备".to_string()
    };
    let header = MenuItem::with_id(app, "noop_header", header_text, false, None::<&str>)?;
    mb = mb.item(&header).item(&PredefinedMenuItem::separator(app)?);

    // Scene Profiles submenu
    if settings.tray_show_profiles && !profiles.is_empty() {
        let mut sub = SubmenuBuilder::new(app, if is_en { "Scene Profiles" } else { "场景预设" });
        for p in &profiles {
            sub = sub.text(format!("profile:{}", p.id), &p.name);
        }
        mb = mb.item(&sub.build()?);
    }

    if let Some(dev) = active_dev {
        // Gain quick submenu (only shown when hardware reports an active gain mode)
        if settings.tray_show_gain
            && dev.capabilities.as_ref().map(|c| c.has_gain_mode).unwrap_or(false)
        {
            if let Some(cur_gain) = dev.hardware.as_ref().and_then(|h| h.gain_mode) {
                let has_med = dev
                    .capabilities
                    .as_ref()
                    .map(|c| c.has_medium_gain)
                    .unwrap_or(false);
                let mut sub = SubmenuBuilder::new(app, if is_en { "Output Gain" } else { "推力增益" });
                let low_mark = if cur_gain == GainMode::Low { "✓ " } else { "   " };
                let med_mark = if cur_gain == GainMode::Medium { "✓ " } else { "   " };
                let high_mark = if cur_gain == GainMode::High { "✓ " } else { "   " };
                sub = sub.text(
                    format!("set_gain:{}:low", dev.endpoint_id),
                    format!("{}{}", low_mark, if is_en { "Low Gain" } else { "低增益" }),
                );
                if has_med {
                    sub = sub.text(
                        format!("set_gain:{}:medium", dev.endpoint_id),
                        format!("{}{}", med_mark, if is_en { "Medium Gain" } else { "中增益" }),
                    );
                }
                sub = sub.text(
                    format!("set_gain:{}:high", dev.endpoint_id),
                    format!("{}{}", high_mark, if is_en { "High Gain" } else { "高增益" }),
                );
                mb = mb.item(&sub.build()?);
            }
        }

        // LED indicator quick submenu
        if settings.tray_show_led
            && dev.capabilities.as_ref().map(|c| c.has_led_switch).unwrap_or(false)
        {
            if let Some(cur_led) = dev.hardware.as_ref().and_then(|h| h.led_enabled) {
                let mut sub = SubmenuBuilder::new(app, if is_en { "LED Indicator" } else { "LED 指示灯" });
                let on_mark = if cur_led { "✓ " } else { "   " };
                let off_mark = if !cur_led { "✓ " } else { "   " };
                sub = sub
                    .text(
                        format!("set_led:{}:on", dev.endpoint_id),
                        format!("{}{}", on_mark, if is_en { "On" } else { "开启" }),
                    )
                    .text(
                        format!("set_led:{}:off", dev.endpoint_id),
                        format!("{}{}", off_mark, if is_en { "Off" } else { "关闭" }),
                    );
                mb = mb.item(&sub.build()?);
            }
        }

        // Quick sample rates submenu
        if settings.tray_show_formats && !dev.supported_formats.is_empty() {
            let mut sub = SubmenuBuilder::new(app, if is_en { "Sample Rate" } else { "采样率 / 位深" });
            let preferred: &[(u16, u32)] = &[
                (16, 44_100),
                (24, 48_000),
                (24, 96_000),
                (24, 192_000),
                (32, 96_000),
                (32, 192_000),
                (32, 384_000),
            ];
            let mut added = 0;
            for &(bits, rate) in preferred {
                if let Some(f) = dev
                    .supported_formats
                    .iter()
                    .find(|sf| sf.bit_depth == bits && sf.sample_rate == rate)
                {
                    let active_mark = if dev.current_format == Some(*f) { "✓ " } else { "   " };
                    let text = format!(
                        "{}{}-bit / {} kHz",
                        active_mark,
                        f.bit_depth,
                        format_khz(f.sample_rate)
                    );
                    sub = sub.text(
                        format!(
                            "fmt:{}:{}:{}:{}",
                            dev.endpoint_id, f.channels, f.bit_depth, f.sample_rate
                        ),
                        text,
                    );
                    added += 1;
                }
            }
            if added > 0 {
                mb = mb.item(&sub.build()?);
            }
        }
    }

    // Active Output Device switcher
    if !devices.is_empty() {
        let mut sub = SubmenuBuilder::new(app, if is_en { "Active Output" } else { "当前输出设备" });
        for d in &devices {
            let mark = if d.is_default { "✓ " } else { "   " };
            sub = sub.text(format!("default_dev:{}", d.endpoint_id), format!("{}{}", mark, d.name));
        }
        mb = mb.item(&sub.build()?);
    }

    mb = mb
        .item(&PredefinedMenuItem::separator(app)?)
        .text("open_main", if is_en { "Open Main Window" } else { "打开主页面" })
        .text("quit_app", if is_en { "Quit" } else { "退出" });

    mb.build()
}

fn format_khz(rate: u32) -> String {
    if rate.is_multiple_of(1000) {
        format!("{}", rate / 1000)
    } else {
        format!("{:.1}", rate as f32 / 1000.0)
    }
}

fn handle_menu_event(app: &AppHandle, id: &str) {
    if id == "open_main" {
        show_main_window(app);
        return;
    }
    if id == "quit_app" {
        app.exit(0);
        return;
    }

    let app_clone = app.clone();
    let id_owned = id.to_string();
    std::thread::spawn(move || {
        let state = app_clone.state::<AppState>();
        if let Some(pid) = id_owned.strip_prefix("profile:") {
            let bound = lock_unpoison(&state.profiles)
                .iter()
                .find(|p| p.id == pid)
                .and_then(|p| p.device_key.clone());
            let target_key = bound.or_else(|| {
                lock_unpoison(&state.devices)
                    .iter()
                    .find(|d| d.is_default)
                    .map(|d| d.device_key.clone())
            });
            let _ = state.apply_profile_internal(pid, target_key.as_deref());
        } else if let Some(rest) = id_owned.strip_prefix("set_gain:") {
            if let Some((ep, mode)) = rest.rsplit_once(':') {
                let gm = match mode {
                    "high" => GainMode::High,
                    "medium" => GainMode::Medium,
                    _ => GainMode::Low,
                };
                let _ = state.set_gain_mode_internal(ep, gm);
            }
        } else if let Some(rest) = id_owned.strip_prefix("set_led:") {
            if let Some((ep, mode)) = rest.rsplit_once(':') {
                let _ = state.set_led_enabled_internal(ep, mode == "on");
            }
        } else if let Some(rest) = id_owned.strip_prefix("fmt:") {
            let parts: Vec<&str> = rest.rsplitn(4, ':').collect();
            if parts.len() == 4 {
                if let (Ok(rate), Ok(bits), Ok(ch)) = (
                    parts[0].parse::<u32>(),
                    parts[1].parse::<u16>(),
                    parts[2].parse::<u16>(),
                ) {
                    let fmt = AudioFormat {
                        channels: ch,
                        bit_depth: bits,
                        sample_rate: rate,
                    };
                    if crate::audio_win::set_device_format(parts[3], fmt).is_ok() {
                        state.mutate_device(parts[3], |d| d.current_format = Some(fmt));
                    }
                }
            }
        } else if let Some(ep) = id_owned.strip_prefix("default_dev:") {
            if crate::audio_win::set_default_endpoint(ep).is_ok() {
                for d in lock_unpoison(&state.devices).iter_mut() {
                    d.is_default = d.endpoint_id == ep;
                }
            }
        }

        rebuild_tray_menu(&app_clone);
        let _ = app_clone.emit("devices-changed", ());
    });
}
