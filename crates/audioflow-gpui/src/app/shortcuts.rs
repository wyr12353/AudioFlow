use audioflow_core::model::HotkeyBinding;
use gpui_kit::{Context, Focusable, KeyDownEvent, Window};

use crate::i18n::t;
use crate::platform::hotkeys::gpui_keystroke_to_hotkey;

use super::{AbSlot, ActiveModal, ActivePage, AudioFlowApp, HotkeyRecordTarget};

impl AudioFlowApp {
    pub fn find_duplicate_hotkey(
        &self,
        candidate: &HotkeyBinding,
        ignore: HotkeyRecordTarget,
    ) -> Option<String> {
        let hk = &self.settings.hotkeys;
        if ignore != HotkeyRecordTarget::CycleDefaultOutput
            && hk.cycle_default_output.as_ref() == Some(candidate)
        {
            return Some(t(self.lang(), "hotkeyCycleOutput").to_string());
        }
        if ignore != HotkeyRecordTarget::TogglePeq && hk.toggle_peq.as_ref() == Some(candidate) {
            return Some(t(self.lang(), "hotkeyTogglePeq").to_string());
        }
        if ignore != HotkeyRecordTarget::CycleGainMode
            && hk.cycle_gain_mode.as_ref() == Some(candidate)
        {
            return Some(t(self.lang(), "hotkeyCycleGain").to_string());
        }
        if ignore != HotkeyRecordTarget::ToggleMute && hk.toggle_mute.as_ref() == Some(candidate) {
            return Some(t(self.lang(), "hotkeyToggleMute").to_string());
        }
        if ignore != HotkeyRecordTarget::VolumeUp && hk.volume_up.as_ref() == Some(candidate) {
            return Some(t(self.lang(), "hotkeyVolumeUp").to_string());
        }
        if ignore != HotkeyRecordTarget::VolumeDown && hk.volume_down.as_ref() == Some(candidate) {
            return Some(t(self.lang(), "hotkeyVolumeDown").to_string());
        }
        if ignore != HotkeyRecordTarget::ToggleWindow
            && hk.toggle_window.as_ref() == Some(candidate)
        {
            return Some(t(self.lang(), "hotkeyToggleWindow").to_string());
        }
        let editing_id = match &self.active_modal {
            ActiveModal::Profile { editing_id } => editing_id.as_deref(),
            _ => None,
        };
        for p in &self.profiles {
            if ignore == HotkeyRecordTarget::ProfileDraft && editing_id == Some(p.id.as_str()) {
                continue;
            }
            if p.hotkey.as_ref() == Some(candidate) {
                return Some(p.name.clone());
            }
        }
        None
    }

    pub fn set_global_hotkey_binding(
        &mut self,
        target: HotkeyRecordTarget,
        binding: Option<HotkeyBinding>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            HotkeyRecordTarget::CycleDefaultOutput => {
                self.update_settings_with(|c| c.hotkeys.cycle_default_output = binding, window, cx);
            }
            HotkeyRecordTarget::TogglePeq => {
                self.update_settings_with(|c| c.hotkeys.toggle_peq = binding, window, cx);
            }
            HotkeyRecordTarget::CycleGainMode => {
                self.update_settings_with(|c| c.hotkeys.cycle_gain_mode = binding, window, cx);
            }
            HotkeyRecordTarget::ToggleMute => {
                self.update_settings_with(|c| c.hotkeys.toggle_mute = binding, window, cx);
            }
            HotkeyRecordTarget::VolumeUp => {
                self.update_settings_with(|c| c.hotkeys.volume_up = binding, window, cx);
            }
            HotkeyRecordTarget::VolumeDown => {
                self.update_settings_with(|c| c.hotkeys.volume_down = binding, window, cx);
            }
            HotkeyRecordTarget::ToggleWindow => {
                self.update_settings_with(|c| c.hotkeys.toggle_window = binding, window, cx);
            }
            HotkeyRecordTarget::ProfileDraft => {
                self.profile_hotkey = binding;
                cx.notify();
            }
        }
    }

    pub(super) fn handle_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.splash_done {
            return;
        }

        // 1. Hotkey recording mode captures any keystroke first
        if let Some(target) = self.recording_hotkey {
            let key = ev.keystroke.key.as_str();
            if key == "escape" {
                self.recording_hotkey = None;
                cx.notify();
                return;
            }
            if (key == "backspace" || key == "delete")
                && !ev.keystroke.modifiers.control
                && !ev.keystroke.modifiers.alt
                && !ev.keystroke.modifiers.shift
                && !ev.keystroke.modifiers.platform
            {
                self.recording_hotkey = None;
                self.set_global_hotkey_binding(target, None, window, cx);
                return;
            }
            if let Some(binding) = gpui_keystroke_to_hotkey(&ev.keystroke) {
                if let Some(existing) = self.find_duplicate_hotkey(&binding, target) {
                    let msg = format!("{}: {}", t(self.lang(), "hotkeyDuplicateErr"), existing);
                    self.notify(msg, true, cx);
                    return;
                }
                self.recording_hotkey = None;
                self.set_global_hotkey_binding(target, Some(binding), window, cx);
            }
            return;
        }

        let key = ev.keystroke.key.as_str();
        let ctrl = ev.keystroke.modifiers.control;
        let shift = ev.keystroke.modifiers.shift;
        let alt = ev.keystroke.modifiers.alt;

        // Tab stays inside an open modal dialog (focus trap).
        if key == "tab" && !matches!(self.active_modal, ActiveModal::None) {
            if shift {
                window.focus_prev_in_group(super::MODAL_TAB_GROUP, cx);
            } else {
                window.focus_next_in_group(super::MODAL_TAB_GROUP, cx);
            }
            cx.stop_propagation();
            return;
        }

        // While the settings search box is focused, let the text input own its
        // keys, except Escape which still respects open modals/popovers first
        // before clearing the query or returning focus to the window.
        if self.active_page == ActivePage::Settings
            && window.focused(cx).is_some_and(|focused| {
                focused == self.settings_search_input.read(cx).focus_handle(cx)
            })
        {
            if key == "escape" {
                if !matches!(self.active_modal, ActiveModal::None) {
                    if self.profile_overwrite_menu_open {
                        self.profile_overwrite_menu_open = false;
                    } else {
                        self.close_modal(cx);
                    }
                    cx.notify();
                } else if self.any_popover_open() {
                    self.close_all_popovers(cx);
                } else if !self.settings_query.is_empty() {
                    self.settings_search_input
                        .update(cx, |s, cx| s.set_value("", window, cx));
                    self.set_settings_query(String::new(), cx);
                } else {
                    self.root_focus.focus(window, cx);
                }
            }
            return;
        }

        // 2. Escape always dismisses in strict top-down z-order priority
        if key == "escape" {
            if !matches!(self.active_modal, ActiveModal::None) {
                if self.profile_overwrite_menu_open {
                    self.profile_overwrite_menu_open = false;
                } else {
                    self.close_modal(cx);
                }
            } else if self.any_popover_open() {
                self.close_all_popovers(cx);
            } else if self.editing_band_cell.is_some() {
                self.cancel_band_cell_edit(cx);
                self.root_focus.focus(window, cx);
            } else if self.active_page == ActivePage::Peq && self.test_tone_open {
                self.test_tone.stop();
                self.test_tone_open = false;
            } else if self.active_page == ActivePage::Settings {
                if self.settings_subpage.is_some() {
                    self.close_settings_subpage(cx);
                } else {
                    self.navigate_to(ActivePage::Device, cx);
                }
            }
            cx.notify();
            return;
        }

        // Do not hijack keys while a modal, popover, or inline band-cell text input is open
        if !matches!(self.active_modal, ActiveModal::None)
            || self.editing_band_cell.is_some()
            || self.any_popover_open()
        {
            return;
        }

        // 3. Global in-app shortcuts
        if ctrl && !alt && key == "," {
            self.navigate_to(ActivePage::Settings, cx);
            return;
        }
        let platform = ev.keystroke.modifiers.platform;
        if (key == "f5" && !ctrl && !alt && !platform)
            || (ctrl && !alt && !platform && key == "r")
        {
            self.refresh_devices(cx);
            return;
        }

        // 4. PEQ Studio keyboard workflow
        if self.active_page != ActivePage::Peq {
            return;
        }

        if ctrl && !alt && !platform && !shift && key == "c" {
            self.copy_peq_to_clipboard(cx);
            return;
        }

        if self.is_peq_locked() {
            return;
        }

        if ctrl && !alt && !platform {
            match key {
                "z" if shift => {
                    self.peq_redo(cx);
                    return;
                }
                "z" => {
                    self.peq_undo(cx);
                    return;
                }
                "y" if !shift => {
                    self.peq_redo(cx);
                    return;
                }
                "s" if !shift => {
                    self.save_peq_flash(cx);
                    return;
                }
                "v" if !shift => {
                    self.paste_peq_from_clipboard(cx);
                    return;
                }
                _ => {}
            }
        }

        if !ctrl && !alt && !platform {
            if self.peq_edit_busy() {
                return;
            }
            match key {
                "space" => {
                    let target = match self.ab_slot {
                        AbSlot::A => AbSlot::B,
                        AbSlot::B => AbSlot::A,
                    };
                    self.select_ab_slot(target, cx);
                }
                "s" => {
                    let idx = self.selected_band_idx;
                    self.toggle_band_solo(idx, cx);
                }
                "m" => {
                    let idx = self.selected_band_idx;
                    if let Some(mut next) = self.active_peq_bands_cloned() {
                        if let Some(b) = next.get_mut(idx) {
                            b.enabled = !b.enabled;
                            self.update_peq_bands(next, None, true, cx);
                        }
                    }
                }
                "left" | "right" => {
                    let idx = self.selected_band_idx;
                    let factor = if shift { 1.01_f32 } else { 1.05_f32 };
                    let mul = if key == "right" { factor } else { 1.0 / factor };
                    if let Some(mut next) = self.active_peq_bands_cloned() {
                        if let Some(b) = next.get_mut(idx) {
                            b.freq = (b.freq * mul).round().clamp(20.0, 20_000.0);
                            self.update_peq_bands(next, None, true, cx);
                        }
                    }
                }
                "up" | "down" => {
                    let idx = self.selected_band_idx;
                    let (gmin, gmax) = self
                        .active_device()
                        .and_then(|d| d.capabilities.as_ref())
                        .map(|c| (c.peq_gain_min, c.peq_gain_max))
                        .unwrap_or((-12.0, 12.0));
                    let step = if shift { 0.1_f32 } else { 0.5_f32 };
                    let delta = if key == "up" { step } else { -step };
                    if let Some(mut next) = self.active_peq_bands_cloned() {
                        if let Some(b) = next.get_mut(idx) {
                            if !matches!(
                                b.filter_type,
                                audioflow_core::model::FilterType::LP
                                    | audioflow_core::model::FilterType::HP
                            ) {
                                b.enabled = true;
                                b.gain =
                                    (((b.gain + delta) * 10.0).round() / 10.0).clamp(gmin, gmax);
                                self.update_peq_bands(next, None, true, cx);
                            }
                        }
                    }
                }
                "0" | "delete" | "backspace" => {
                    let idx = self.selected_band_idx;
                    if let Some(mut next) = self.active_peq_bands_cloned() {
                        if let Some(b) = next.get_mut(idx) {
                            if !matches!(
                                b.filter_type,
                                audioflow_core::model::FilterType::LP
                                    | audioflow_core::model::FilterType::HP
                            ) {
                                b.gain = 0.0;
                                self.update_peq_bands(next, None, true, cx);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}
