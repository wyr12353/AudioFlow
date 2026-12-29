//! Global Windows hotkey engine (`RegisterHotKey`) + GPUI keystroke converter.
//!
//! Runs on a dedicated Win32 message-only window (`HWND_MESSAGE`) so global shortcuts work
//! identically whether the main window is focused, unfocused, or minimized to the system tray.

use std::sync::{mpsc, Arc};

use audioflow_core::model::HotkeyBinding;
use audioflow_core::AppState;
use gpui_kit::Keystroke;

use crate::platform::ShellCommand;

pub const MOD_ALT_BIT: u32 = 1;
pub const MOD_CTRL_BIT: u32 = 2;
pub const MOD_SHIFT_BIT: u32 = 4;
pub const MOD_WIN_BIT: u32 = 8;

/// Converts a GPUI `Keystroke` into a Windows `HotkeyBinding`.
/// Returns `None` for bare modifier keys or unsupported keys.
pub fn gpui_keystroke_to_hotkey(ks: &Keystroke) -> Option<HotkeyBinding> {
    let key_lower = ks.key.to_ascii_lowercase();
    let (vk, key_label): (u32, String) = match key_lower.as_str() {
        "a" => (0x41, "A".into()),
        "b" => (0x42, "B".into()),
        "c" => (0x43, "C".into()),
        "d" => (0x44, "D".into()),
        "e" => (0x45, "E".into()),
        "f" => (0x46, "F".into()),
        "g" => (0x47, "G".into()),
        "h" => (0x48, "H".into()),
        "i" => (0x49, "I".into()),
        "j" => (0x4A, "J".into()),
        "k" => (0x4B, "K".into()),
        "l" => (0x4C, "L".into()),
        "m" => (0x4D, "M".into()),
        "n" => (0x4E, "N".into()),
        "o" => (0x4F, "O".into()),
        "p" => (0x50, "P".into()),
        "q" => (0x51, "Q".into()),
        "r" => (0x52, "R".into()),
        "s" => (0x53, "S".into()),
        "t" => (0x54, "T".into()),
        "u" => (0x55, "U".into()),
        "v" => (0x56, "V".into()),
        "w" => (0x57, "W".into()),
        "x" => (0x58, "X".into()),
        "y" => (0x59, "Y".into()),
        "z" => (0x5A, "Z".into()),
        "0" => (0x30, "0".into()),
        "1" => (0x31, "1".into()),
        "2" => (0x32, "2".into()),
        "3" => (0x33, "3".into()),
        "4" => (0x34, "4".into()),
        "5" => (0x35, "5".into()),
        "6" => (0x36, "6".into()),
        "7" => (0x37, "7".into()),
        "8" => (0x38, "8".into()),
        "9" => (0x39, "9".into()),
        "f1" => (0x70, "F1".into()),
        "f2" => (0x71, "F2".into()),
        "f3" => (0x72, "F3".into()),
        "f4" => (0x73, "F4".into()),
        "f5" => (0x74, "F5".into()),
        "f6" => (0x75, "F6".into()),
        "f7" => (0x76, "F7".into()),
        "f8" => (0x77, "F8".into()),
        "f9" => (0x78, "F9".into()),
        "f10" => (0x79, "F10".into()),
        "f11" => (0x7A, "F11".into()),
        "f12" => (0x7B, "F12".into()),
        "space" => (0x20, "Space".into()),
        "up" => (0x26, "Up".into()),
        "down" => (0x28, "Down".into()),
        "left" => (0x25, "Left".into()),
        "right" => (0x27, "Right".into()),
        "home" => (0x24, "Home".into()),
        "end" => (0x23, "End".into()),
        "pageup" => (0x21, "PgUp".into()),
        "pagedown" => (0x22, "PgDn".into()),
        "insert" => (0x2D, "Ins".into()),
        "delete" => (0x2E, "Del".into()),
        "-" => (0xBD, "-".into()),
        "=" => (0xBB, "=".into()),
        "[" => (0xDB, "[".into()),
        "]" => (0xDD, "]".into()),
        ";" => (0xBA, ";".into()),
        "'" => (0xDE, "'".into()),
        "," => (0xBC, ",".into()),
        "." => (0xBE, ".".into()),
        "/" => (0xBF, "/".into()),
        "`" => (0xC0, "`".into()),
        _ => return None,
    };

    let mut modifiers = 0u32;
    let mut parts = Vec::new();
    if ks.modifiers.control {
        modifiers |= MOD_CTRL_BIT;
        parts.push("Ctrl".to_string());
    }
    if ks.modifiers.alt {
        modifiers |= MOD_ALT_BIT;
        parts.push("Alt".to_string());
    }
    if ks.modifiers.shift {
        modifiers |= MOD_SHIFT_BIT;
        parts.push("Shift".to_string());
    }
    if ks.modifiers.platform {
        modifiers |= MOD_WIN_BIT;
        parts.push("Win".to_string());
    }

    let is_fn_key = (0x70..=0x87).contains(&vk);
    if modifiers == 0 && !is_fn_key {
        return None;
    }
    parts.push(key_label);
    let binding = HotkeyBinding {
        modifiers,
        vk,
        display: parts.join(" + "),
    };
    binding.is_valid().then_some(binding)
}

pub fn spawn_hotkey_thread(state: Arc<AppState>, shell_tx: mpsc::Sender<ShellCommand>) {
    #[cfg(windows)]
    win_impl::spawn(state, shell_tx);
    #[cfg(not(windows))]
    let _ = (state, shell_tx);
}

#[cfg(windows)]
mod win_impl {
    use std::cell::RefCell;
    use std::collections::{HashMap, VecDeque};
    use std::ffi::c_void;
    use std::sync::{mpsc, Arc, Condvar, Mutex};
    use std::time::Duration;

    use audioflow_core::events::{CoreEvent, HudNoticeKind};
    use audioflow_core::model::{GainMode, HotkeyBinding};
    use audioflow_core::{lock_unpoison, logger, AppState};
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
        MOD_SHIFT, MOD_WIN,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, PostMessageW,
        RegisterClassW, TranslateMessage, HWND_MESSAGE, MSG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP,
        WM_HOTKEY, WNDCLASSW,
    };

    use super::{MOD_ALT_BIT, MOD_CTRL_BIT, MOD_SHIFT_BIT, MOD_WIN_BIT};
    use crate::i18n::t;
    use crate::platform::ShellCommand;

    const WM_RELOAD_HOTKEYS: u32 = WM_APP + 21;

    #[derive(Debug, Clone)]
    enum HotkeyAction {
        CycleDefaultOutput,
        TogglePeq,
        CycleGainMode,
        ToggleMute,
        VolumeUp,
        VolumeDown,
        ToggleWindow,
        ApplyProfile(String),
    }

    /// Coalescing dispatcher for global hotkeys. Repeated volume presses
    /// accumulate into a single step count handled by a dedicated fast worker,
    /// so slow profile/PEQ actions cannot delay or replay stale volume changes.
    #[derive(Default)]
    struct HotkeyDispatch {
        // Guarded by the same mutex used by `volume_cv` so producer updates and
        // `notify_one` cannot be lost between a consumer's check and `wait`.
        volume_steps: Mutex<i32>,
        volume_cv: Condvar,
        actions: Mutex<VecDeque<HotkeyAction>>,
        action_cv: Condvar,
    }

    impl HotkeyDispatch {
        fn push_volume(&self, delta: i32) {
            {
                let mut steps = lock_unpoison(&self.volume_steps);
                *steps = steps.saturating_add(delta).clamp(-100, 100);
            }
            self.volume_cv.notify_one();
        }

        fn push_action(&self, action: HotkeyAction) {
            const MAX_PENDING_ACTIONS: usize = 32;
            let mut queue = lock_unpoison(&self.actions);
            if queue.len() >= MAX_PENDING_ACTIONS {
                queue.pop_front();
            }
            queue.push_back(action);
            drop(queue);
            self.action_cv.notify_one();
        }

        fn next_volume(&self) -> i32 {
            let mut steps = lock_unpoison(&self.volume_steps);
            loop {
                if *steps != 0 {
                    let out = *steps;
                    *steps = 0;
                    return out;
                }
                steps = self
                    .volume_cv
                    .wait(steps)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        }

        fn next_action(&self) -> HotkeyAction {
            let mut queue = lock_unpoison(&self.actions);
            loop {
                if let Some(action) = queue.pop_front() {
                    return action;
                }
                queue = self
                    .action_cv
                    .wait(queue)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        }
    }

    struct HotkeyRuntime {
        state: Arc<AppState>,
        shell_tx: mpsc::Sender<ShellCommand>,
        dispatch: Arc<HotkeyDispatch>,
        registered: HashMap<i32, HotkeyAction>,
    }

    thread_local! {
        static HK_RUNTIME: RefCell<Option<HotkeyRuntime>> = const { RefCell::new(None) };
    }

    fn to_win_mods(bits: u32) -> HOT_KEY_MODIFIERS {
        let mut m = MOD_NOREPEAT;
        if (bits & MOD_ALT_BIT) != 0 {
            m |= MOD_ALT;
        }
        if (bits & MOD_CTRL_BIT) != 0 {
            m |= MOD_CONTROL;
        }
        if (bits & MOD_SHIFT_BIT) != 0 {
            m |= MOD_SHIFT;
        }
        if (bits & MOD_WIN_BIT) != 0 {
            m |= MOD_WIN;
        }
        m
    }

    fn reload_hotkeys(hwnd: HWND, rt: &mut HotkeyRuntime) {
        for id in rt.registered.keys().copied() {
            unsafe {
                let _ = UnregisterHotKey(Some(hwnd), id);
            }
        }
        rt.registered.clear();

        let cfg = lock_unpoison(&rt.state.settings).hotkeys.clone();
        let profiles = lock_unpoison(&rt.state.profiles).clone();

        let mut desired: Vec<(String, HotkeyBinding, HotkeyAction)> = Vec::new();
        if let Some(b) = cfg.cycle_default_output {
            desired.push((
                "cycle_default_output".to_string(),
                b,
                HotkeyAction::CycleDefaultOutput,
            ));
        }
        if let Some(b) = cfg.toggle_peq {
            desired.push(("toggle_peq".to_string(), b, HotkeyAction::TogglePeq));
        }
        if let Some(b) = cfg.cycle_gain_mode {
            desired.push((
                "cycle_gain_mode".to_string(),
                b,
                HotkeyAction::CycleGainMode,
            ));
        }
        if let Some(b) = cfg.toggle_mute {
            desired.push(("toggle_mute".to_string(), b, HotkeyAction::ToggleMute));
        }
        if let Some(b) = cfg.volume_up {
            desired.push(("volume_up".to_string(), b, HotkeyAction::VolumeUp));
        }
        if let Some(b) = cfg.volume_down {
            desired.push(("volume_down".to_string(), b, HotkeyAction::VolumeDown));
        }
        if let Some(b) = cfg.toggle_window {
            desired.push(("toggle_window".to_string(), b, HotkeyAction::ToggleWindow));
        }
        for p in profiles {
            if let Some(b) = p.hotkey {
                desired.push((
                    format!("profile:{}", p.id),
                    b,
                    HotkeyAction::ApplyProfile(p.id),
                ));
            }
        }

        let mut conflicts = HashMap::new();
        let mut next_id: i32 = 1;
        for (slot_key, binding, action) in desired {
            if !binding.is_valid() {
                continue;
            }
            let id = next_id;
            next_id += 1;
            let res =
                unsafe { RegisterHotKey(Some(hwnd), id, to_win_mods(binding.modifiers), binding.vk) };
            match res {
                Ok(()) => {
                    rt.registered.insert(id, action);
                }
                Err(err) => {
                    logger::record(
                        "WARN",
                        "hotkeys",
                        &format!(
                            "RegisterHotKey failed for {} ({}): {err}",
                            slot_key, binding.display
                        ),
                    );
                    conflicts.insert(slot_key, binding.display);
                }
            }
        }

        *lock_unpoison(&rt.state.hotkey_conflicts) = conflicts;
        rt.state.events.emit(CoreEvent::HotkeyConflictsChanged);
    }

    fn execute_action(state: &AppState, action: HotkeyAction) {
        let settings_snap = lock_unpoison(&state.settings).clone();
        let lang = settings_snap.language.clone();
        let display_name = |dev: &audioflow_core::model::UnifiedDevice| -> String {
            settings_snap
                .device_aliases
                .get(&dev.device_key)
                .filter(|s| !s.trim().is_empty())
                .cloned()
                .unwrap_or_else(|| dev.name.clone())
        };
        match action {
            HotkeyAction::ToggleWindow => {}
            HotkeyAction::CycleDefaultOutput => {
                let hide_non_hw = settings_snap.hide_non_hardware_devices;
                let devs = lock_unpoison(&state.devices).clone();
                let visible: Vec<_> = devs
                    .iter()
                    .filter(|d| {
                        d.is_default || !settings_snap.hidden_device_keys.contains(&d.device_key)
                    })
                    .collect();
                let candidates: Vec<_> = if hide_non_hw {
                    let hw: Vec<_> = visible
                        .iter()
                        .copied()
                        .filter(|d| d.is_hardware_dac())
                        .collect();
                    if hw.len() >= 2 {
                        hw
                    } else {
                        visible
                    }
                } else {
                    visible
                };
                if candidates.len() < 2 {
                    return;
                }
                let cur_idx = candidates.iter().position(|d| d.is_default).unwrap_or(0);
                let next = candidates[(cur_idx + 1) % candidates.len()];
                if state.set_default_output(&next.endpoint_id).is_ok() {
                    *lock_unpoison(&state.selected_endpoint) = Some(next.endpoint_id.clone());
                    state.events.emit(CoreEvent::DevicesChanged);
                    state.events.emit(CoreEvent::TrayMenuChanged);
                    state.events.emit(CoreEvent::HudNotice {
                        title: display_name(next),
                        subtitle: t(&lang, "toastDefaultSet").to_string(),
                        badge: Some("OUTPUT".to_string()),
                        kind: HudNoticeKind::Output,
                        is_auto: false,
                    });
                }
            }
            HotkeyAction::TogglePeq => {
                let devs = lock_unpoison(&state.devices).clone();
                let sel = lock_unpoison(&state.selected_endpoint).clone();
                let target = sel
                    .as_deref()
                    .and_then(|id| devs.iter().find(|d| d.endpoint_id == id))
                    .filter(|d| d.capabilities.as_ref().is_some_and(|c| c.has_peq_toggle))
                    .or_else(|| {
                        devs.iter().find(|d| {
                            d.is_default
                                && d.capabilities.as_ref().is_some_and(|c| c.has_peq_toggle)
                        })
                    })
                    .or_else(|| {
                        devs.iter()
                            .find(|d| d.capabilities.as_ref().is_some_and(|c| c.has_peq_toggle))
                    });
                let Some(dev) = target else {
                    return;
                };
                let cur_enabled = dev
                    .hardware
                    .as_ref()
                    .map(|h| h.peq_enabled)
                    .unwrap_or(false);
                let next_enabled = !cur_enabled;
                if state
                    .set_peq_enabled(&dev.endpoint_id, next_enabled)
                    .is_ok()
                {
                    if let Some(hw) = lock_unpoison(&state.devices)
                        .iter()
                        .find(|d| d.endpoint_id == dev.endpoint_id)
                        .and_then(|d| d.hardware.clone())
                    {
                        state.events.emit(CoreEvent::HardwareSynced {
                            endpoint_id: dev.endpoint_id.clone(),
                            hardware: hw,
                            full: true,
                        });
                    }
                    state.events.emit(CoreEvent::DevicesChanged);
                    state.events.emit(CoreEvent::HudNotice {
                        title: display_name(dev),
                        subtitle: t(&lang, if next_enabled { "peqOn" } else { "peqOff" })
                            .to_string(),
                        badge: Some(if next_enabled { "PEQ ON" } else { "PEQ OFF" }.into()),
                        kind: if next_enabled {
                            HudNoticeKind::PeqOn
                        } else {
                            HudNoticeKind::PeqOff
                        },
                        is_auto: false,
                    });
                }
            }
            HotkeyAction::CycleGainMode => {
                let devs = lock_unpoison(&state.devices).clone();
                let sel = lock_unpoison(&state.selected_endpoint).clone();
                let target = sel
                    .as_deref()
                    .and_then(|id| devs.iter().find(|d| d.endpoint_id == id))
                    .filter(|d| d.capabilities.as_ref().is_some_and(|c| c.has_gain_mode))
                    .or_else(|| {
                        devs.iter().find(|d| {
                            d.is_default
                                && d.capabilities.as_ref().is_some_and(|c| c.has_gain_mode)
                        })
                    })
                    .or_else(|| {
                        devs.iter()
                            .find(|d| d.capabilities.as_ref().is_some_and(|c| c.has_gain_mode))
                    });
                let Some(dev) = target else {
                    return;
                };
                let has_med = dev.capabilities.as_ref().is_some_and(|c| c.has_medium_gain);
                let cur = dev
                    .hardware
                    .as_ref()
                    .and_then(|h| h.gain_mode)
                    .unwrap_or(GainMode::Low);
                let next = match (cur, has_med) {
                    (GainMode::Low, true) => GainMode::Medium,
                    (GainMode::Low, false) => GainMode::High,
                    (GainMode::Medium, _) => GainMode::High,
                    (GainMode::High, _) => GainMode::Low,
                };
                if state.set_gain_mode_internal(&dev.endpoint_id, next).is_ok() {
                    if let Some(hw) = lock_unpoison(&state.devices)
                        .iter()
                        .find(|d| d.endpoint_id == dev.endpoint_id)
                        .and_then(|d| d.hardware.clone())
                    {
                        state.events.emit(CoreEvent::HardwareSynced {
                            endpoint_id: dev.endpoint_id.clone(),
                            hardware: hw,
                            full: false,
                        });
                    }
                    let badge = match next {
                        GainMode::Low => t(&lang, "lowGain"),
                        GainMode::Medium => t(&lang, "mediumGain"),
                        GainMode::High => t(&lang, "highGain"),
                    };
                    state.events.emit(CoreEvent::DevicesChanged);
                    state.events.emit(CoreEvent::TrayMenuChanged);
                    state.events.emit(CoreEvent::HudNotice {
                        title: display_name(dev),
                        subtitle: t(&lang, "gainMode").to_string(),
                        badge: Some(badge.to_string()),
                        kind: HudNoticeKind::Gain,
                        is_auto: false,
                    });
                }
            }
            HotkeyAction::ToggleMute => {
                let devs = lock_unpoison(&state.devices).clone();
                let sel = lock_unpoison(&state.selected_endpoint).clone();
                let target = devs
                    .iter()
                    .find(|d| d.is_default)
                    .or_else(|| {
                        sel.as_deref()
                            .and_then(|id| devs.iter().find(|d| d.endpoint_id == id))
                    })
                    .or_else(|| devs.first());
                let Some(dev) = target else {
                    return;
                };
                if !dev.volume_known {
                    return;
                }
                let next_muted = !dev.muted;
                if let Ok((vol, muted)) =
                    state.set_endpoint_audio_state(&dev.endpoint_id, dev.volume, next_muted)
                {
                    state.events.emit(CoreEvent::VolumeChanged {
                        endpoint_id: dev.endpoint_id.clone(),
                        volume: vol,
                        muted,
                    });
                    state.events.emit(CoreEvent::HudNotice {
                        title: display_name(dev),
                        subtitle: format!("{}%", (vol * 100.0).round() as u32),
                        badge: Some(
                            if muted {
                                t(&lang, "mute")
                            } else {
                                t(&lang, "unmute")
                            }
                            .to_string(),
                        ),
                        kind: if muted {
                            HudNoticeKind::Muted
                        } else {
                            HudNoticeKind::Volume
                        },
                        is_auto: false,
                    });
                }
            }
            // Volume actions are coalesced and handled by a dedicated worker.
            HotkeyAction::VolumeUp | HotkeyAction::VolumeDown => {}
            HotkeyAction::ApplyProfile(profile_id) => {
                state.events.emit(CoreEvent::ProfileApplyRequested {
                    profile_id,
                    device_key: None,
                });
            }
        }
    }

    fn apply_volume_steps(state: &AppState, steps: i32) {
        if steps == 0 {
            return;
        }
        let settings_snap = lock_unpoison(&state.settings).clone();
        let devs = lock_unpoison(&state.devices).clone();
        let sel = lock_unpoison(&state.selected_endpoint).clone();
        let target = devs
            .iter()
            .find(|d| d.is_default)
            .or_else(|| {
                sel.as_deref()
                    .and_then(|id| devs.iter().find(|d| d.endpoint_id == id))
            })
            .or_else(|| devs.first());
        let Some(dev) = target else {
            return;
        };
        if !dev.volume_known {
            return;
        }
        let step = (settings_snap.volume_step_percent.clamp(1, 10) as f32) / 100.0;
        let raw = (dev.volume + step * steps as f32).clamp(0.0, 1.0);
        // `set_endpoint_audio_state` enforces both global and active-headphone safe volume caps.
        if let Ok((vol, muted)) =
            state.set_endpoint_audio_state(&dev.endpoint_id, raw, false)
        {
            state.events.emit(CoreEvent::VolumeChanged {
                endpoint_id: dev.endpoint_id.clone(),
                volume: vol,
                muted,
            });
            state.events.emit(CoreEvent::HudNotice {
                title: settings_snap
                    .device_aliases
                    .get(&dev.device_key)
                    .filter(|name| !name.trim().is_empty())
                    .cloned()
                    .unwrap_or_else(|| dev.name.clone()),
                subtitle: format!("{}%", (vol * 100.0).round() as u32),
                badge: Some("VOL".to_string()),
                kind: HudNoticeKind::Volume,
                is_auto: false,
            });
        }
    }

    unsafe extern "system" fn hk_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_RELOAD_HOTKEYS => {
                HK_RUNTIME.with(|cell| {
                    if let Some(rt) = cell.borrow_mut().as_mut() {
                        reload_hotkeys(hwnd, rt);
                    }
                });
                LRESULT(0)
            }
            WM_HOTKEY => {
                let id = wparam.0 as i32;
                let picked = HK_RUNTIME.with(|cell| {
                    let guard = cell.borrow();
                    let rt = guard.as_ref()?;
                    let act = rt.registered.get(&id)?.clone();
                    Some((rt.shell_tx.clone(), Arc::clone(&rt.dispatch), act))
                });
                if let Some((shell_tx, dispatch, act)) = picked {
                    match act {
                        HotkeyAction::ToggleWindow => {
                            let _ = shell_tx.send(ShellCommand::ToggleMainWindow);
                        }
                        HotkeyAction::VolumeUp => dispatch.push_volume(1),
                        HotkeyAction::VolumeDown => dispatch.push_volume(-1),
                        other => dispatch.push_action(other),
                    }
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    pub fn spawn(state: Arc<AppState>, shell_tx: mpsc::Sender<ShellCommand>) {
        let (hwnd_tx, hwnd_rx) = mpsc::channel::<isize>();
        let sub = state
            .events
            .subscribe_matching(|ev| matches!(ev, CoreEvent::HotkeysConfigChanged));
        let rt_state = Arc::clone(&state);
        let dispatch = Arc::new(HotkeyDispatch::default());
        let volume_state = Arc::clone(&state);
        let volume_dispatch = Arc::clone(&dispatch);
        std::thread::spawn(move || loop {
            let steps = volume_dispatch.next_volume();
            apply_volume_steps(&volume_state, steps);
        });
        let worker_state = Arc::clone(&state);
        let action_dispatch = Arc::clone(&dispatch);
        std::thread::spawn(move || loop {
            let action = action_dispatch.next_action();
            execute_action(&worker_state, action);
        });

        std::thread::spawn(move || unsafe {
            let hinstance = GetModuleHandleW(PCWSTR::null()).unwrap_or_default();
            let class_name = w!("AudioFlowGlobalHotkeys");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(hk_wnd_proc),
                hInstance: hinstance.into(),
                lpszClassName: class_name,
                ..Default::default()
            };
            RegisterClassW(&wc);

            let hwnd = match CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name,
                w!("AudioFlow Hotkeys"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinstance.into()),
                None,
            ) {
                Ok(h) => h,
                Err(err) => {
                    logger::record(
                        "WARN",
                        "hotkeys",
                        &format!("failed to create hotkey message window: {err}"),
                    );
                    let _ = hwnd_tx.send(0);
                    return;
                }
            };

            HK_RUNTIME.with(|cell| {
                let mut rt = HotkeyRuntime {
                    state: rt_state,
                    shell_tx,
                    dispatch,
                    registered: HashMap::new(),
                };
                reload_hotkeys(hwnd, &mut rt);
                *cell.borrow_mut() = Some(rt);
            });
            let _ = hwnd_tx.send(hwnd.0 as isize);

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });

        std::thread::spawn(move || {
            let raw_hwnd = hwnd_rx.recv_timeout(Duration::from_secs(5)).unwrap_or(0);
            if raw_hwnd == 0 {
                return;
            }
            let hwnd = HWND(raw_hwnd as *mut c_void);
            while let Ok(_ev) = sub.recv() {
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_RELOAD_HOTKEYS, WPARAM(0), LPARAM(0));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::Modifiers;

    #[test]
    fn converts_modified_and_function_keystrokes_only() {
        let bare = Keystroke {
            modifiers: Modifiers::default(),
            key: "e".into(),
            key_char: None,
        };
        assert!(gpui_keystroke_to_hotkey(&bare).is_none());

        let ctrl_alt_e = Keystroke {
            modifiers: Modifiers {
                control: true,
                alt: true,
                ..Modifiers::default()
            },
            key: "e".into(),
            key_char: None,
        };
        let hk = gpui_keystroke_to_hotkey(&ctrl_alt_e).expect("Ctrl+Alt+E should convert");
        assert_eq!(hk.modifiers, MOD_CTRL_BIT | MOD_ALT_BIT);
        assert_eq!(hk.vk, 0x45);
        assert_eq!(hk.display, "Ctrl + Alt + E");

        let f9 = Keystroke {
            modifiers: Modifiers::default(),
            key: "f9".into(),
            key_char: None,
        };
        let hk_f9 = gpui_keystroke_to_hotkey(&f9).expect("bare F9 should convert");
        assert_eq!(hk_f9.modifiers, 0);
        assert_eq!(hk_f9.vk, 0x78);
        assert_eq!(hk_f9.display, "F9");
    }
}
