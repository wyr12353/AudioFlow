use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock};
use tauri::menu::{Menu, MenuBuilder, MenuItem, PredefinedMenuItem, SubmenuBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

use crate::model::{AppSettings, AudioFormat, GainMode, SceneProfile, UnifiedDevice};
use crate::state::{lock_unpoison, AppState};

const TRAY_ID: &str = "audioflow-tray";
static LAST_MENU_SIG: OnceLock<Mutex<String>> = OnceLock::new();

fn compute_signature_from_parts(
    settings: &AppSettings,
    devs: &[UnifiedDevice],
    profs: &[SceneProfile],
) -> String {
    use std::fmt::Write as _;

    let mut sig = String::with_capacity(256);
    sig.push_str(&settings.language);
    sig.push('|');
    sig.push(if settings.tray_show_profiles { '1' } else { '0' });
    sig.push(if settings.tray_show_gain { '1' } else { '0' });
    sig.push(if settings.tray_show_led { '1' } else { '0' });
    sig.push(if settings.tray_show_formats { '1' } else { '0' });
    sig.push('|');

    for dev in devs {
        let caps = dev.capabilities.as_ref();
        let _ = write!(
            sig,
            "{}:{}:{}:{}{}{};",
            dev.endpoint_id,
            dev.name,
            u8::from(dev.is_default),
            u8::from(caps.is_some_and(|c| c.has_gain_mode)),
            u8::from(caps.is_some_and(|c| c.has_medium_gain)),
            u8::from(caps.is_some_and(|c| c.has_led_switch)),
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
    sig
}

fn compute_menu_signature(app: &AppHandle) -> String {
    let state = app.state::<AppState>();
    let settings = lock_unpoison(&state.settings).clone();
    let devs = lock_unpoison(&state.devices).clone();
    let profs = lock_unpoison(&state.profiles).clone();
    compute_signature_from_parts(&settings, &devs, &profs)
}

pub fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let sig = compute_menu_signature(app);
    let menu = build_menu(app)?;
    *lock_unpoison(LAST_MENU_SIG.get_or_init(|| Mutex::new(String::new()))) = sig;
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
    let sig = compute_menu_signature(app);
    let lock = LAST_MENU_SIG.get_or_init(|| Mutex::new(String::new()));
    {
        let prev = lock_unpoison(lock);
        if *prev == sig {
            return;
        }
    }
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        if let Ok(menu) = build_menu(app) {
            let _ = tray.set_menu(Some(menu));
            *lock_unpoison(lock) = sig;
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

struct TrayLabels {
    no_audio: &'static str,
    profiles: &'static str,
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
            gain: "Gain de sortie",
            low_gain: "Gain faible",
            med_gain: "Gain moyen",
            high_gain: "Gain élevé",
            led: "Indicateur LED",
            on: "Activé",
            off: "Désactivé",
            sample_rate: "Fréquence d'échantillonnage",
            active_output: "Sortie active",
            open_main: "Ouvrir la fenêtre principale",
            quit: "Quitter",
        },
        "es-ES" => TrayLabels {
            no_audio: "Sin dispositivo de audio",
            profiles: "Perfiles de escena",
            gain: "Ganancia de salida",
            low_gain: "Baja",
            med_gain: "Media",
            high_gain: "Alta",
            led: "Indicador LED",
            on: "Activado",
            off: "Desactivado",
            sample_rate: "Frecuencia de muestreo",
            active_output: "Salida activa",
            open_main: "Abrir ventana principal",
            quit: "Salir",
        },
        _ => TrayLabels {
            no_audio: "未检测到音频设备",
            profiles: "场景预设",
            gain: "推力增益",
            low_gain: "低增益",
            med_gain: "中增益",
            high_gain: "高增益",
            led: "LED 指示灯",
            on: "开启",
            off: "关闭",
            sample_rate: "采样率 / 位深",
            active_output: "当前输出设备",
            open_main: "打开主页面",
            quit: "退出",
        },
    }
}

fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let state = app.state::<AppState>();
    let settings = lock_unpoison(&state.settings).clone();
    let l = tray_labels(&settings.language);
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
    } else {
        l.no_audio.to_string()
    };
    let header = MenuItem::with_id(app, "noop_header", header_text, false, None::<&str>)?;
    mb = mb.item(&header).item(&PredefinedMenuItem::separator(app)?);

    // Scene Profiles submenu
    if settings.tray_show_profiles && !profiles.is_empty() {
        let mut sub = SubmenuBuilder::new(app, l.profiles);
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
                let mut sub = SubmenuBuilder::new(app, l.gain);
                let low_mark = if cur_gain == GainMode::Low { "✓ " } else { "   " };
                let med_mark = if cur_gain == GainMode::Medium { "✓ " } else { "   " };
                let high_mark = if cur_gain == GainMode::High { "✓ " } else { "   " };
                sub = sub.text(
                    format!("set_gain:{}:low", dev.endpoint_id),
                    format!("{}{}", low_mark, l.low_gain),
                );
                if has_med {
                    sub = sub.text(
                        format!("set_gain:{}:medium", dev.endpoint_id),
                        format!("{}{}", med_mark, l.med_gain),
                    );
                }
                sub = sub.text(
                    format!("set_gain:{}:high", dev.endpoint_id),
                    format!("{}{}", high_mark, l.high_gain),
                );
                mb = mb.item(&sub.build()?);
            }
        }

        // LED indicator quick submenu
        if settings.tray_show_led
            && dev.capabilities.as_ref().map(|c| c.has_led_switch).unwrap_or(false)
        {
            if let Some(cur_led) = dev.hardware.as_ref().and_then(|h| h.led_enabled) {
                let mut sub = SubmenuBuilder::new(app, l.led);
                let on_mark = if cur_led { "✓ " } else { "   " };
                let off_mark = if !cur_led { "✓ " } else { "   " };
                sub = sub
                    .text(
                        format!("set_led:{}:on", dev.endpoint_id),
                        format!("{}{}", on_mark, l.on),
                    )
                    .text(
                        format!("set_led:{}:off", dev.endpoint_id),
                        format!("{}{}", off_mark, l.off),
                    );
                mb = mb.item(&sub.build()?);
            }
        }

        // Quick sample rates submenu
        if settings.tray_show_formats && !dev.supported_formats.is_empty() {
            let mut sub = SubmenuBuilder::new(app, l.sample_rate);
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
        let mut sub = SubmenuBuilder::new(app, l.active_output);
        for d in &devices {
            let mark = if d.is_default { "✓ " } else { "   " };
            sub = sub.text(format!("default_dev:{}", d.endpoint_id), format!("{}{}", mark, d.name));
        }
        mb = mb.item(&sub.build()?);
    }

    mb = mb
        .item(&PredefinedMenuItem::separator(app)?)
        .text("open_main", l.open_main)
        .text("quit_app", l.quit);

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
            if let Ok(res) = state.apply_profile_internal(pid, target_key.as_deref()) {
                state.notify_manual_profile_apply(&res.device.device_key);
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DriverCapabilities;

    fn sample_dev(id: &str, name: &str, is_default: bool) -> UnifiedDevice {
        UnifiedDevice {
            endpoint_id: id.to_string(),
            device_key: id.to_string(),
            name: name.to_string(),
            is_default,
            volume: 0.5,
            muted: false,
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
            soft_eq_status: None,
            art_kind: crate::model::DeviceArtworkKind::Unknown,
        }
    }

    fn sample_caps(has_gain_mode: bool) -> DriverCapabilities {
        DriverCapabilities {
            driver_id: "test".into(),
            driver_name: "Test".into(),
            scheme_label: None,
            peq_bands: 0,
            peq_gain_min: -12.0,
            peq_gain_max: 12.0,
            peq_q_max: None,
            filter_types: Vec::new(),
            supports_ram_preview: false,
            has_peq_toggle: false,
            has_global_gain: false,
            global_gain_range_db: None,
            has_gain_mode,
            has_medium_gain: false,
            has_dac_filter: false,
            dac_filters: Vec::new(),
            has_dac_work_mode: false,
            dac_work_mode_labels: None,
            has_dac_balance: false,
            balance_max: None,
            has_mic_gain: false,
            has_led_switch: false,
            has_dre_switch: false,
            has_depop_switch: false,
            peq_slots: Vec::new(),
            extra_controls: Vec::new(),
            is_software_eq: false,
            write_only: false,
            instant_commit: false,
        }
    }

    #[test]
    fn tray_labels_cover_all_8_locales_and_fallback() {
        for lang in [
            "zh-CN", "zh-TW", "en-US", "ja-JP", "ko-KR", "de-DE", "fr-FR", "es-ES",
        ] {
            let l = tray_labels(lang);
            assert!(!l.quit.is_empty());
            assert!(!l.open_main.is_empty());
            assert!(!l.active_output.is_empty());
        }
        assert_eq!(tray_labels("xx-YY").quit, tray_labels("zh-CN").quit);
    }

    #[test]
    fn format_khz_handles_exact_and_fractional_rates() {
        assert_eq!(format_khz(48_000), "48");
        assert_eq!(format_khz(44_100), "44.1");
        assert_eq!(format_khz(192_000), "192");
        assert_eq!(format_khz(352_800), "352.8");
    }

    #[test]
    fn menu_signature_invalidates_when_non_default_device_or_caps_change() {
        let settings = AppSettings::default();
        let d1 = sample_dev("ep-1", "Main DAC", true);
        let d2 = sample_dev("ep-2", "Speakers", false);
        let sig_before = compute_signature_from_parts(&settings, &[d1.clone(), d2.clone()], &[]);

        let mut d2_renamed = d2.clone();
        d2_renamed.name = "Desk Speakers".to_string();
        let sig_renamed = compute_signature_from_parts(&settings, &[d1.clone(), d2_renamed], &[]);
        assert_ne!(sig_before, sig_renamed);

        let sig_removed = compute_signature_from_parts(&settings, std::slice::from_ref(&d1), &[]);
        assert_ne!(sig_before, sig_removed);

        let mut d1_caps = d1;
        d1_caps.capabilities = Some(sample_caps(true));
        let sig_caps = compute_signature_from_parts(&settings, &[d1_caps, d2], &[]);
        assert_ne!(sig_before, sig_caps);
    }
}
