use std::io::Cursor;
use std::sync::{mpsc, Arc};

use audioflow_core::events::CoreEvent;
use audioflow_core::model::{
    AppSettings, AudioFormat, GainMode, HeadphonePreset, SceneProfile, UnifiedDevice,
};
use audioflow_core::{lock_unpoison, AppState};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::platform::ShellCommand;

const TRAY_PNG: &[u8] = include_bytes!("../../../../assets/icons/32x32.png");

fn compute_signature_from_parts(
    settings: &AppSettings,
    devs: &[UnifiedDevice],
    profs: &[SceneProfile],
    headphones: &[HeadphonePreset],
) -> String {
    use std::fmt::Write as _;

    let mut sig = String::with_capacity(256);
    sig.push_str(&settings.language);
    sig.push('|');
    sig.push(if settings.tray_show_profiles {
        '1'
    } else {
        '0'
    });
    sig.push(if settings.tray_show_gain { '1' } else { '0' });
    sig.push(if settings.tray_show_led { '1' } else { '0' });
    sig.push(if settings.tray_show_formats { '1' } else { '0' });
    sig.push('|');

    for dev in devs {
        let caps = dev.capabilities.as_ref();
        let display_name = settings
            .device_aliases
            .get(&dev.device_key)
            .filter(|s| !s.trim().is_empty())
            .map(String::as_str)
            .unwrap_or(&dev.name);
        let hidden = settings.hidden_device_keys.contains(&dev.device_key);
        let active_hp = settings
            .active_headphone_ids
            .get(&dev.device_key)
            .map(String::as_str)
            .unwrap_or("");
        let _ = write!(
            sig,
            "{}:{}:{}:{}:{}{}{}{}:{};",
            dev.endpoint_id,
            display_name,
            u8::from(dev.is_default),
            u8::from(hidden),
            u8::from(caps.is_some_and(|c| c.has_gain_mode)),
            u8::from(caps.is_some_and(|c| c.has_medium_gain)),
            u8::from(caps.is_some_and(|c| c.has_led_switch)),
            u8::from(caps.is_some_and(|c| c.peq_bands > 0)),
            active_hp,
        );
    }
    sig.push('|');
    if let Some(dev) = devs.iter().find(|d| d.is_default).or_else(|| devs.first()) {
        sig.push_str(&dev.endpoint_id);
        if let Some(f) = dev.current_format {
            let _ = write!(sig, ":{}/{}/{}", f.sample_rate, f.bit_depth, f.channels);
        }
        if let Some(hw) = dev.hardware.as_ref() {
            let _ = write!(sig, ":{:?}:{:?}", hw.gain_mode, hw.led_enabled);
        }
        let _ = write!(sig, ":fmts={}", dev.supported_formats.len());
    }
    sig.push('|');
    for p in profs {
        sig.push_str(&p.id);
        sig.push('=');
        sig.push_str(&p.name);
        sig.push(';');
    }
    sig.push('|');
    for h in headphones {
        sig.push_str(&h.id);
        sig.push('=');
        sig.push_str(&h.name);
        sig.push(';');
    }
    sig
}

struct TrayLabels {
    no_audio: &'static str,
    profiles: &'static str,
    headphones: &'static str,
    gain: &'static str,
    low_gain: &'static str,
    med_gain: &'static str,
    high_gain: &'static str,
    led: &'static str,
    on: &'static str,
    off: &'static str,
    sample_rate: &'static str,
    active_output: &'static str,
    open_main: &'static str,
    quit: &'static str,
}

fn tray_labels(lang: &str) -> TrayLabels {
    match lang {
        "zh-TW" => TrayLabels {
            no_audio: "未偵測到音訊裝置",
            profiles: "場景預設",
            headphones: "耳機調音庫",
            gain: "推力增益",
            low_gain: "低增益",
            med_gain: "中增益",
            high_gain: "高增益",
            led: "LED 指示燈",
            on: "開啟",
            off: "關閉",
            sample_rate: "取樣率 / 位元深度",
            active_output: "目前輸出裝置",
            open_main: "開啟主視窗",
            quit: "結束",
        },
        "en-US" => TrayLabels {
            no_audio: "No Audio Device",
            profiles: "Scene Profiles",
            headphones: "Headphone Library",
            gain: "Output Gain",
            low_gain: "Low Gain",
            med_gain: "Medium Gain",
            high_gain: "High Gain",
            led: "LED Indicator",
            on: "On",
            off: "Off",
            sample_rate: "Sample Rate",
            active_output: "Active Output",
            open_main: "Open Main Window",
            quit: "Quit",
        },
        "ja-JP" => TrayLabels {
            no_audio: "オーディオデバイスなし",
            profiles: "シーンプリセット",
            headphones: "ヘッドホンライブラリ",
            gain: "出力ゲイン",
            low_gain: "ローゲイン",
            med_gain: "ミドルゲイン",
            high_gain: "ハイゲイン",
            led: "LED インジケーター",
            on: "オン",
            off: "オフ",
            sample_rate: "サンプルレート",
            active_output: "現在の出力デバイス",
            open_main: "メインウィンドウを開く",
            quit: "終了",
        },
        "ko-KR" => TrayLabels {
            no_audio: "오디오 장치 없음",
            profiles: "장면 프리셋",
            headphones: "헤드폰 라이브러리",
            gain: "출력 게인",
            low_gain: "로우 게인",
            med_gain: "미디엄 게인",
            high_gain: "하이 게인",
            led: "LED 표시등",
            on: "켜기",
            off: "끄기",
            sample_rate: "샘플 레이트",
            active_output: "현재 출력 장치",
            open_main: "메인 창 열기",
            quit: "종료",
        },
        "de-DE" => TrayLabels {
            no_audio: "Kein Audiogerät",
            profiles: "Szenenprofile",
            headphones: "Kopfhörer-Bibliothek",
            gain: "Ausgangsverstärkung",
            low_gain: "Niedrig",
            med_gain: "Mittel",
            high_gain: "Hoch",
            led: "LED-Anzeige",
            on: "Ein",
            off: "Aus",
            sample_rate: "Abtastrate",
            active_output: "Aktives Ausgabegerät",
            open_main: "Hauptfenster öffnen",
            quit: "Beenden",
        },
        "fr-FR" => TrayLabels {
            no_audio: "Aucun périphérique audio",
            profiles: "Profils de scène",
            headphones: "Bibliothèque de casques",
            gain: "Gain de sortie",
            low_gain: "Faible",
            med_gain: "Moyen",
            high_gain: "Élevé",
            led: "Indicateur LED",
            on: "Activé",
            off: "Désactivé",
            sample_rate: "Fréquence d’échantillonnage",
            active_output: "Sortie active",
            open_main: "Ouvrir la fenêtre principale",
            quit: "Quitter",
        },
        "es-ES" => TrayLabels {
            no_audio: "Sin dispositivo de audio",
            profiles: "Perfiles de escena",
            headphones: "Biblioteca de auriculares",
            gain: "Ganancia de salida",
            low_gain: "Baja",
            med_gain: "Media",
            high_gain: "Alta",
            led: "Indicador LED",
            on: "Encendido",
            off: "Apagado",
            sample_rate: "Frecuencia de muestreo",
            active_output: "Salida activa",
            open_main: "Abrir ventana principal",
            quit: "Salir",
        },
        _ => TrayLabels {
            no_audio: "未检测到音频设备",
            profiles: "场景预设",
            headphones: "耳机调音库",
            gain: "推力增益",
            low_gain: "低增益",
            med_gain: "中增益",
            high_gain: "高增益",
            led: "LED 指示灯",
            on: "开启",
            off: "关闭",
            sample_rate: "采样率 / 位深",
            active_output: "当前输出设备",
            open_main: "打开主窗口",
            quit: "退出",
        },
    }
}

fn format_khz(rate: u32) -> String {
    if rate.is_multiple_of(1000) {
        format!("{}", rate / 1000)
    } else {
        format!("{:.1}", rate as f32 / 1000.0)
    }
}

fn truncate_menu_text(text: &str, max_units: usize) -> String {
    let total_units: usize = text
        .chars()
        .map(|ch| if ch as u32 >= 0x1100 { 2 } else { 1 })
        .sum();
    if total_units <= max_units {
        return text.to_string();
    }
    let mut used = 0usize;
    let mut out = String::new();
    for ch in text.chars() {
        let units = if ch as u32 >= 0x1100 { 2 } else { 1 };
        if used + units > max_units.saturating_sub(1) {
            out.push('…');
            return out;
        }
        used += units;
        out.push(ch);
    }
    out
}

fn decode_tray_icon() -> Option<Icon> {
    let decoder = png::Decoder::new(Cursor::new(TRAY_PNG));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf[..info.buffer_size()].to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for px in buf[..info.buffer_size()].as_chunks::<3>().0 {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            out
        }
        _ => return None,
    };
    Icon::from_rgba(rgba, info.width, info.height).ok()
}

fn compute_signature(state: &AppState) -> String {
    let settings = lock_unpoison(&state.settings).clone();
    let devices = lock_unpoison(&state.devices).clone();
    let profiles = lock_unpoison(&state.profiles).clone();
    let headphones = lock_unpoison(&state.headphones).clone();
    compute_signature_from_parts(&settings, &devices, &profiles, &headphones)
}

fn build_menu(state: &AppState) -> (Menu, String) {
    let settings = lock_unpoison(&state.settings).clone();
    let l = tray_labels(&settings.language);
    let devices = lock_unpoison(&state.devices).clone();
    let profiles = lock_unpoison(&state.profiles).clone();
    let headphones = lock_unpoison(&state.headphones).clone();
    let sig = compute_signature_from_parts(&settings, &devices, &profiles, &headphones);

    let active_dev = devices
        .iter()
        .find(|d| d.is_default)
        .or_else(|| devices.first());

    let menu = Menu::new();
    let header_text = if let Some(dev) = active_dev {
        let name = settings
            .device_aliases
            .get(&dev.device_key)
            .filter(|s| !s.trim().is_empty())
            .map(String::as_str)
            .unwrap_or(&dev.name);
        let fmt = dev
            .current_format
            .map(|f| format!(" · {}/{}k", f.bit_depth, format_khz(f.sample_rate)))
            .unwrap_or_default();
        truncate_menu_text(&format!("{name}{fmt}"), 22)
    } else {
        l.no_audio.to_string()
    };
    let _ = menu.append(&MenuItem::with_id("noop_header", header_text, false, None));

    if !devices.is_empty() {
        let sub = Submenu::new(l.active_output, true);
        for d in devices
            .iter()
            .filter(|d| d.is_default || !settings.hidden_device_keys.contains(&d.device_key))
        {
            let name = settings
                .device_aliases
                .get(&d.device_key)
                .filter(|s| !s.trim().is_empty())
                .map(String::as_str)
                .unwrap_or(&d.name);
            let label = truncate_menu_text(name, 24);
            let _ = sub.append(&CheckMenuItem::with_id(
                format!("default_dev:{}", d.endpoint_id),
                label,
                true,
                d.is_default,
                None,
            ));
        }
        let _ = menu.append(&sub);
    }

    let _ = menu.append(&PredefinedMenuItem::separator());

    let mut has_middle = false;

    if settings.tray_show_profiles && !profiles.is_empty() {
        let sub = Submenu::new(l.profiles, true);
        for p in &profiles {
            let label = truncate_menu_text(&p.name, 24);
            let _ = sub.append(&MenuItem::with_id(
                format!("profile:{}", p.id),
                label,
                true,
                None,
            ));
        }
        let _ = menu.append(&sub);
        has_middle = true;
    }

    let active_has_peq = active_dev
        .and_then(|d| d.capabilities.as_ref())
        .is_some_and(|c| c.peq_bands > 0);
    if settings.tray_show_profiles && !headphones.is_empty() && active_has_peq {
        let active_hp_id = active_dev
            .and_then(|d| settings.active_headphone_ids.get(&d.device_key))
            .map(String::as_str);
        let sub = Submenu::new(l.headphones, true);
        for hp in &headphones {
            let label = truncate_menu_text(&hp.name, 24);
            let _ = sub.append(&CheckMenuItem::with_id(
                format!("headphone:{}", hp.id),
                label,
                true,
                active_hp_id == Some(hp.id.as_str()),
                None,
            ));
        }
        let _ = menu.append(&sub);
        has_middle = true;
    }

    if let Some(dev) = active_dev {
        if settings.tray_show_gain
            && dev
                .capabilities
                .as_ref()
                .map(|c| c.has_gain_mode)
                .unwrap_or(false)
        {
            if let Some(cur_gain) = dev.hardware.as_ref().and_then(|h| h.gain_mode) {
                let has_med = dev
                    .capabilities
                    .as_ref()
                    .map(|c| c.has_medium_gain)
                    .unwrap_or(false);
                let sub = Submenu::new(l.gain, true);
                let _ = sub.append(&CheckMenuItem::with_id(
                    format!("set_gain:{}:low", dev.endpoint_id),
                    l.low_gain,
                    true,
                    cur_gain == GainMode::Low,
                    None,
                ));
                if has_med {
                    let _ = sub.append(&CheckMenuItem::with_id(
                        format!("set_gain:{}:medium", dev.endpoint_id),
                        l.med_gain,
                        true,
                        cur_gain == GainMode::Medium,
                        None,
                    ));
                }
                let _ = sub.append(&CheckMenuItem::with_id(
                    format!("set_gain:{}:high", dev.endpoint_id),
                    l.high_gain,
                    true,
                    cur_gain == GainMode::High,
                    None,
                ));
                let _ = menu.append(&sub);
                has_middle = true;
            }
        }

        if settings.tray_show_led
            && dev
                .capabilities
                .as_ref()
                .map(|c| c.has_led_switch)
                .unwrap_or(false)
        {
            if let Some(cur_led) = dev.hardware.as_ref().and_then(|h| h.led_enabled) {
                let sub = Submenu::new(l.led, true);
                let _ = sub.append(&CheckMenuItem::with_id(
                    format!("set_led:{}:on", dev.endpoint_id),
                    l.on,
                    true,
                    cur_led,
                    None,
                ));
                let _ = sub.append(&CheckMenuItem::with_id(
                    format!("set_led:{}:off", dev.endpoint_id),
                    l.off,
                    true,
                    !cur_led,
                    None,
                ));
                let _ = menu.append(&sub);
                has_middle = true;
            }
        }

        if settings.tray_show_formats && !dev.supported_formats.is_empty() {
            let sub = Submenu::new(l.sample_rate, true);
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
                    let text = format!("{}-bit / {} kHz", f.bit_depth, format_khz(f.sample_rate));
                    let _ = sub.append(&CheckMenuItem::with_id(
                        format!(
                            "fmt:{}:{}:{}:{}",
                            dev.endpoint_id, f.channels, f.bit_depth, f.sample_rate
                        ),
                        text,
                        true,
                        dev.current_format == Some(*f),
                        None,
                    ));
                    added += 1;
                }
            }
            if added > 0 {
                let _ = menu.append(&sub);
                has_middle = true;
            }
        }
    }

    if has_middle {
        let _ = menu.append(&PredefinedMenuItem::separator());
    }
    let _ = menu.append(&MenuItem::with_id("open_main", l.open_main, true, None));
    let _ = menu.append(&MenuItem::with_id("quit_app", l.quit, true, None));

    (menu, sig)
}

fn handle_menu_action(state: Arc<AppState>, id: String, shell_tx: mpsc::Sender<ShellCommand>) {
    if id == "open_main" {
        let _ = shell_tx.send(ShellCommand::ShowMainWindow);
        return;
    }
    if id == "quit_app" {
        let _ = shell_tx.send(ShellCommand::QuitApp);
        return;
    }

    std::thread::spawn(move || {
        if let Some(pid) = id.strip_prefix("profile:") {
            let bound = lock_unpoison(&state.profiles)
                .iter()
                .find(|p| p.id == pid)
                .and_then(|p| p.device_key.clone());
            let devices = lock_unpoison(&state.devices).clone();
            let target_key = match bound {
                Some(device_key) if devices.iter().any(|d| d.device_key == device_key) => {
                    Some(device_key)
                }
                Some(device_key) => {
                    audioflow_core::logger::record(
                        "WARN",
                        "tray",
                        &format!("profile '{pid}' is bound to disconnected device '{device_key}'"),
                    );
                    return;
                }
                None => devices
                    .iter()
                    .find(|d| d.is_default)
                    .or_else(|| devices.first())
                    .map(|d| d.device_key.clone()),
            };
            state.events.emit(CoreEvent::ProfileApplyRequested {
                profile_id: pid.to_string(),
                device_key: target_key,
            });
        } else if let Some(rest) = id.strip_prefix("set_gain:") {
            if let Some((ep, mode)) = rest.rsplit_once(':') {
                let gm = match mode {
                    "high" => GainMode::High,
                    "medium" => GainMode::Medium,
                    _ => GainMode::Low,
                };
                let _ = state.set_gain_mode_internal(ep, gm);
            }
        } else if let Some(rest) = id.strip_prefix("set_led:") {
            if let Some((ep, mode)) = rest.rsplit_once(':') {
                let _ = state.set_led_enabled_internal(ep, mode == "on");
            }
        } else if let Some(rest) = id.strip_prefix("fmt:") {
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
                    let _ = state.set_device_format(parts[3], fmt);
                }
            }
        } else if let Some(hp_id) = id.strip_prefix("headphone:") {
            let devices = lock_unpoison(&state.devices).clone();
            if let Some(dev) = devices
                .iter()
                .find(|d| d.is_default)
                .or_else(|| devices.first())
            {
                state.events.emit(CoreEvent::HeadphoneApplyRequested {
                    headphone_id: hp_id.to_string(),
                    endpoint_id: dev.endpoint_id.clone(),
                });
            }
            return;
        } else if let Some(ep) = id.strip_prefix("default_dev:") {
            let _ = state.set_default_output(ep);
        }

        state.events.emit(CoreEvent::TrayMenuChanged);
        state.events.emit(CoreEvent::DevicesChanged);
    });
}

/// Spawns a dedicated Windows message-loop thread that owns the tray icon & dynamic popup menu,
/// completely decoupled from GPUI's window loop so closing/hiding the main window never exits the app.
pub fn spawn_tray_thread(state: Arc<AppState>, shell_tx: mpsc::Sender<ShellCommand>) {
    let event_rx = state.events.subscribe_matching(|ev| {
        matches!(
            ev,
            CoreEvent::TrayMenuChanged
                | CoreEvent::DevicesChanged
                | CoreEvent::HardwareSynced { .. }
                | CoreEvent::QuitRequested
        )
    });
    std::thread::spawn(move || {
        let (initial_menu, mut last_sig) = build_menu(&state);
        let mut builder = TrayIconBuilder::new()
            .with_tooltip("AudioFlow")
            .with_menu(Box::new(initial_menu))
            .with_menu_on_left_click(false);
        if let Some(icon) = decode_tray_icon() {
            builder = builder.with_icon(icon);
        }
        let Ok(tray): Result<TrayIcon, _> = builder.build() else {
            audioflow_core::logger::record("WARN", "tray", "Failed to create Windows tray icon");
            let _ = shell_tx.send(ShellCommand::ShowMainWindow);
            return;
        };
        state
            .tray_available
            .store(true, std::sync::atomic::Ordering::Release);

        let tray_rx = TrayIconEvent::receiver();
        let menu_rx = MenuEvent::receiver();

        #[cfg(windows)]
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{
                DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
            };

            let mut msg = MSG::default();
            loop {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }

                while let Ok(ev) = tray_rx.try_recv() {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = ev
                    {
                        let _ = shell_tx.send(ShellCommand::ShowMainWindow);
                    }
                }

                while let Ok(ev) = menu_rx.try_recv() {
                    handle_menu_action(Arc::clone(&state), ev.id.0, shell_tx.clone());
                }

                let mut need_rebuild = false;
                let mut should_exit = false;
                while let Ok(core_ev) = event_rx.try_recv() {
                    match core_ev {
                        CoreEvent::QuitRequested => {
                            should_exit = true;
                        }
                        CoreEvent::TrayMenuChanged
                        | CoreEvent::DevicesChanged
                        | CoreEvent::HardwareSynced { .. } => {
                            need_rebuild = true;
                        }
                        _ => {}
                    }
                }
                if should_exit {
                    drop(tray);
                    break;
                }
                if need_rebuild {
                    let state = Arc::clone(&state);
                    let signature = compute_signature(&state);
                    if signature != last_sig {
                        let (menu, sig) = build_menu(&state);
                        // `sig` may legitimately differ from `signature` if hardware
                        // state changed between the two reads; store `sig` so the
                        // next rebuild refreshes cleanly instead of asserting.
                        tray.set_menu(Some(Box::new(menu)));
                        last_sig = sig;
                    }
                }

                std::thread::sleep(std::time::Duration::from_millis(25));
            }
        }
    });
}
