use super::*;

enum UiWakeEvent {
    Core(Box<CoreEvent>),
    PhotoPreloaded,
}

impl AudioFlowApp {
    pub(super) fn subscribe_core_events(&self, cx: &mut Context<Self>) {
        let rx = self.state.events.subscribe();
        let (wake_tx, wake_rx) = crate::platform::async_wake::async_channel::<UiWakeEvent>();

        // Wake the UI immediately when an async custom background photo finishes decoding.
        let photo_tx = wake_tx.clone();
        backdrop_blur::set_photo_preload_wake(move || {
            let _ = photo_tx.send(UiWakeEvent::PhotoPreloaded);
        });

        // Blocking bridge thread waits on CoreEvent's Condvar (0% CPU, 0 timers when idle
        // in tray) and immediately wakes the GPUI task on any incoming core event.
        let _ = std::thread::Builder::new()
            .name("audioflow-core-event-bridge".into())
            .spawn(move || {
                while let Ok(ev) = rx.recv() {
                    if !wake_tx.send(UiWakeEvent::Core(Box::new(ev))) {
                        break;
                    }
                }
            });

        // Task 1: Purely event-driven CoreEvent & photo-preload dispatcher (zero timers).
        cx.spawn(async move |this, cx| {
            let mut batch = Vec::new();
            while let Some(first) = wake_rx.recv().await {
                let mut photo_changed = false;
                match first {
                    UiWakeEvent::Core(ev) => batch.push(*ev),
                    UiWakeEvent::PhotoPreloaded => photo_changed = true,
                }
                while let Some(next) = wake_rx.try_recv() {
                    match next {
                        UiWakeEvent::Core(ev) => batch.push(*ev),
                        UiWakeEvent::PhotoPreloaded => photo_changed = true,
                    }
                }
                if !batch.is_empty() || photo_changed {
                    let events = std::mem::take(&mut batch);
                    if this
                        .update(cx, |this, cx| {
                            for ev in events {
                                this.handle_core_event(ev, cx);
                            }
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }
        })
        .detach();

        // Task 2: Native APO status monitor. Completely parks with zero timers while
        // hidden in the system tray, waking immediately when the window becomes visible.
        let poll_state = Arc::clone(&self.state);
        let apo_poll_wake = Arc::clone(&self.apo_poll_wake);
        cx.spawn(async move |this, cx| loop {
            if !poll_state.is_live_sync_window_visible() {
                apo_poll_wake.wait().await;
                continue;
            }
            cx.background_executor().timer(Duration::from_secs(2)).await;
            if !poll_state.is_live_sync_window_visible() {
                continue;
            }
            let poll_state_bg = Arc::clone(&poll_state);
            let status_changed = cx
                .background_executor()
                .spawn(async move { poll_state_bg.refresh_native_apo_status() })
                .await;
            let updated_statuses = status_changed.then(|| {
                lock_unpoison(&poll_state.devices)
                    .iter()
                    .filter_map(|device| {
                        device
                            .soft_eq_status
                            .map(|status| (device.endpoint_id.clone(), status))
                    })
                    .collect::<HashMap<_, _>>()
            });
            let alive = this.update(cx, |this, cx| {
                if let Some(statuses) = updated_statuses {
                    for device in &mut this.devices {
                        if let Some(status) = statuses.get(&device.endpoint_id) {
                            device.soft_eq_status = Some(*status);
                        }
                    }
                }
                let activated = this.maybe_activate_soft_eq_silent();
                if status_changed || activated {
                    cx.notify();
                }
            });
            if alive.is_err() {
                break;
            }
        })
        .detach();
    }

    fn handle_core_event(&mut self, ev: CoreEvent, cx: &mut Context<Self>) {
        match ev {
            CoreEvent::DevicesChanged => {
                self.sync_from_core();
            }
            CoreEvent::VolumeChanged {
                endpoint_id,
                volume,
                muted,
            } => {
                let is_selected =
                    self.selected_endpoint_id.as_deref() == Some(endpoint_id.as_str());
                if is_selected && self.volume_dragging {
                    self.deferred_external_volume = Some((endpoint_id, volume, muted));
                } else if let Some(dev) = self
                    .devices
                    .iter_mut()
                    .find(|d| d.endpoint_id == endpoint_id)
                {
                    dev.volume = volume;
                    dev.muted = muted;
                    dev.volume_known = true;
                }
            }
            CoreEvent::HardwareSynced {
                endpoint_id,
                hardware,
                full,
            } => {
                if self.hw_queue.has_pending_for(&endpoint_id)
                    || self.peq_ram.has_pending_for(&endpoint_id)
                    || self.profile_applying
                    || (self.selected_endpoint_id.as_deref() == Some(endpoint_id.as_str())
                        && (self.peq_saving
                            || self.switching_slot
                            || self.peq_toggling_enabled
                            || self.volume_dragging
                            || self.editing_band_cell.is_some()
                            || self.dragging_band_idx.is_some()))
                {
                    return;
                }
                let current = lock_unpoison(&self.state.devices)
                    .iter()
                    .find(|device| device.endpoint_id == endpoint_id)
                    .and_then(|device| device.hardware.clone());
                if current
                    .as_ref()
                    .is_some_and(|current| !hardware_sync_matches(current, &hardware))
                {
                    return;
                }
                if let Some(device) = self
                    .devices
                    .iter_mut()
                    .find(|device| device.endpoint_id == endpoint_id)
                {
                    device.hardware = Some(hardware.clone());
                }
                if self.selected_endpoint_id.as_deref() == Some(endpoint_id.as_str()) {
                    // A full readback while Solo audition is active contains the
                    // solo-only curve; never let it replace the draft/undo stack.
                    let replace_peq = full && !self.is_peq_dirty() && self.solo_band_idx.is_none();
                    if replace_peq {
                        let peq_changed = self
                            .draft_hw
                            .as_ref()
                            .is_none_or(|draft| !peq_sync_matches(draft, &hardware));
                        if peq_changed {
                            self.reset_peq_session_for_hw(Some(hardware));
                        } else {
                            self.committed_hw = Some(hardware.clone());
                            self.draft_hw = Some(hardware);
                        }
                    } else {
                        if let Some(committed) = self.committed_hw.as_mut() {
                            sync_hw_non_peq_fields(committed, &hardware);
                            committed.peq_enabled = hardware.peq_enabled;
                        }
                        if let Some(draft) = self.draft_hw.as_mut() {
                            sync_hw_non_peq_fields(draft, &hardware);
                            draft.peq_enabled = hardware.peq_enabled;
                        }
                    }
                }
            }
            CoreEvent::ProcessProfileSwitched(evt) => {
                // process_watcher always emits DevicesChanged first, which has
                // already run sync_from_core for this transition.
                if self.selected_endpoint_id.as_deref() == Some(evt.endpoint_id.as_str()) {
                    self.active_profile_id = evt.profile_id.clone();
                }
                let lang = self.lang();
                let msg = if evt.restored {
                    let detail = match evt.profile_name.as_deref().filter(|s| !s.is_empty()) {
                        Some(pname) => {
                            format!("{} {pname}", t(lang, "toastProcessRestoredProfile"))
                        }
                        None => t(lang, "toastProcessRestored").to_string(),
                    };
                    format!("{} · {detail}", evt.process_name)
                } else {
                    t_fmt(
                        lang,
                        "toastProcessSwitched",
                        &[
                            ("{process}", &evt.process_name),
                            ("{profile}", evt.profile_name.as_deref().unwrap_or("")),
                        ],
                    )
                };
                self.notify(msg, false, cx);
            }
            CoreEvent::UpdateAvailable(res) => {
                self.latest_update = Some(res);
            }
            CoreEvent::UpdateProgress(prog) => {
                // Drop stale queued progress notifications once an update has already
                // finished or been canceled so a late event never resurrects the card.
                let updating = self.state.app_updating.load(Ordering::Acquire);
                let canceled = self
                    .update_cancel
                    .as_ref()
                    .is_some_and(|c| c.load(Ordering::Acquire));
                if (!updating && prog.stage != "error")
                    || (canceled && prog.stage == "downloading")
                {
                    return;
                }
                if prog.stage == "downloading" {
                    let now = Instant::now();
                    if let Some((prev_t, prev_b)) = self.update_last_sample {
                        let dt = now.saturating_duration_since(prev_t).as_secs_f64();
                        if dt >= 0.08 && prog.downloaded_bytes >= prev_b {
                            let inst_bps = (prog.downloaded_bytes - prev_b) as f64 / dt;
                            self.update_speed_bps = if self.update_speed_bps > 1.0 {
                                self.update_speed_bps * 0.65 + inst_bps * 0.35
                            } else {
                                inst_bps
                            };
                            self.update_last_sample = Some((now, prog.downloaded_bytes));
                        }
                    } else {
                        self.update_last_sample = Some((now, prog.downloaded_bytes));
                        self.update_speed_bps = 0.0;
                    }
                } else {
                    self.update_last_sample = None;
                    self.update_speed_bps = 0.0;
                }
                self.update_progress = Some(prog);
            }
            CoreEvent::SoftEqProgress(prog) => {
                let finished = matches!(prog.stage.as_str(), "done" | "error" | "canceled");
                let stage = prog.stage.clone();
                let message = prog.message.clone();
                if !finished {
                    self.soft_eq_last_error = None;
                }
                self.soft_eq_progress = if finished { None } else { Some(prog) };
                if finished {
                    self.soft_eq_status = audioflow_core::native_apo::engine_status();
                    match stage.as_str() {
                        "done" => {
                            self.soft_eq_last_error = None;
                            let text = message
                                .unwrap_or_else(|| t(self.lang(), "toastSoftEqReady").to_string());
                            self.notify(text, false, cx);
                            self.refresh_devices_silent(cx);
                        }
                        "canceled" => {
                            let text = t(self.lang(), "toastSoftEqCanceled");
                            self.notify(text, false, cx);
                        }
                        "error" => {
                            let err_text = message
                                .unwrap_or_else(|| t(self.lang(), "softEqStageError").to_string());
                            self.soft_eq_last_error = Some(err_text.clone());
                            self.notify(err_text, true, cx);
                        }
                        _ => {}
                    }
                }
            }
            CoreEvent::TrayMenuChanged => {}
            CoreEvent::HotkeysConfigChanged => {}
            CoreEvent::HotkeyConflictsChanged => {
                self.hotkey_conflicts = lock_unpoison(&self.state.hotkey_conflicts).clone();
            }
            CoreEvent::ProfileApplyRequested {
                profile_id,
                device_key,
            } => self.request_apply_profile(profile_id, device_key, cx),
            CoreEvent::HeadphoneApplyRequested {
                headphone_id,
                endpoint_id,
            } => self.apply_headphone_preset_for_endpoint(headphone_id, endpoint_id, cx),
            CoreEvent::QuitRequested => self.request_quit(cx),
            CoreEvent::HudNotice { .. } => {}
        }
    }

    pub fn sync_from_core(&mut self) {
        let next_devices = lock_unpoison(&self.state.devices).clone();
        let next_profiles = lock_unpoison(&self.state.profiles).clone();
        let next_headphones = lock_unpoison(&self.state.headphones).clone();
        let next_active_hps = lock_unpoison(&self.state.settings)
            .active_headphone_ids
            .clone();
        let prev_sel = self.selected_endpoint_id.clone();
        let removed_endpoints: Vec<String> = self
            .devices
            .iter()
            .filter(|device| {
                !next_devices
                    .iter()
                    .any(|next| next.endpoint_id == device.endpoint_id)
            })
            .map(|device| device.endpoint_id.clone())
            .collect();

        self.devices = next_devices;
        self.profiles = next_profiles;
        self.headphones = next_headphones;
        self.settings.active_headphone_ids = next_active_hps.clone();
        self.last_persisted_settings.active_headphone_ids = next_active_hps;
        for endpoint_id in removed_endpoints {
            self.volume_queue.invalidate(&endpoint_id);
            self.peq_ram.invalidate(&endpoint_id, Some(&self.state));
            self.hw_queue.invalidate(&endpoint_id);
        }

        let core_sel = lock_unpoison(&self.state.selected_endpoint).clone();
        let core_sel_valid = core_sel
            .as_deref()
            .is_some_and(|id| self.devices.iter().any(|d| d.endpoint_id == id));
        let valid_sel = prev_sel
            .as_deref()
            .is_some_and(|id| self.devices.iter().any(|d| d.endpoint_id == id));
        let switched_externally = core_sel_valid && core_sel != prev_sel && !self.is_peq_dirty();

        if !valid_sel || switched_externally {
            self.selected_endpoint_id = if core_sel_valid {
                core_sel
            } else {
                self.devices
                    .iter()
                    .find(|d| d.is_default)
                    .or_else(|| self.devices.first())
                    .map(|d| d.endpoint_id.clone())
            };
            *lock_unpoison(&self.state.selected_endpoint) = self.selected_endpoint_id.clone();
            self.active_profile_id = None;
            self.share_curve_label = None;
            self.fit_request_seq = self.fit_request_seq.wrapping_add(1);
            self.fit_running = false;
            self.fit_result = None;
            self.hero_media_hovered = false;
            self.editing_band_cell = None;
            self.dragging_band_idx = None;
            self.clear_popovers_silent();
            self.reset_device_scoped_animations();
            if self.is_active_modal_device_bound() {
                self.active_modal = ActiveModal::None;
                self.modal_closing = false;
                self.profile_overwrite_menu_open = false;
            }
            self.reset_peq_draft_from_active();
            if self.active_page == ActivePage::Peq {
                if let Some(ep_id) = self.selected_endpoint_id.clone() {
                    if self.window_visible {
                        self.audio_meter.start(ep_id, self.rta_enabled);
                    }
                } else {
                    self.audio_meter.stop();
                }
            } else {
                self.audio_meter.stop();
            }
        } else if !self.is_peq_dirty() && self.solo_band_idx.is_none() {
            let hw = self.active_device().and_then(|d| d.hardware.clone());
            self.committed_hw = hw.clone();
            self.draft_hw = hw;
        } else if let Some(hw) = self.active_device().and_then(|d| d.hardware.clone()) {
            if let Some(committed) = self.committed_hw.as_mut() {
                sync_hw_non_peq_fields(committed, &hw);
            }
            if let Some(draft) = self.draft_hw.as_mut() {
                sync_hw_non_peq_fields(draft, &hw);
            }
        }
        // Clear dangling device context menu if its target disappeared.
        if let Some(menu) = &self.device_context_menu {
            if !self
                .devices
                .iter()
                .any(|d| d.endpoint_id == menu.endpoint_id)
            {
                self.device_context_menu = None;
                self.rendered_device_context_menu = None;
                if self.rendered_popover == Some(PopoverSlot::DeviceContext) {
                    self.rendered_popover = None;
                }
            }
        }
        if self.active_page == ActivePage::Peq
            && (self.selected_endpoint_id.is_none()
                || self
                    .active_device()
                    .and_then(|device| device.capabilities.as_ref())
                    .is_none()
                || self.draft_hw.is_none())
        {
            // The PEQ editor has no renderable content without a device, its
            // capabilities and a draft. Returning to the device page is better
            // than leaving the user on a blank page after an unplug.
            self.active_page = ActivePage::Device;
            self.begin_page_transition(ActivePage::Peq, ActivePage::Device);
            self.clear_popovers_silent();
            self.audio_meter.stop();
        }
        self.refresh_all_device_images_silent();
        self.soft_eq_status = audioflow_core::native_apo::engine_status();
    }

    pub(super) fn maybe_activate_soft_eq_silent(&mut self) -> bool {
        if !self.window_active || !self.window_visible {
            return false;
        }
        if self.state.soft_eq_installing.load(Ordering::Acquire)
            || self.state.soft_eq_activating.load(Ordering::Acquire)
            || self.soft_eq_progress.is_some()
        {
            return false;
        }
        let selected = self.selected_endpoint_id.clone();
        let mut candidate: Option<String> = None;
        for dev in &self.devices {
            let Some(status) = dev.soft_eq_status.as_ref() else {
                continue;
            };
            if !status.engine_installed
                || !status.endpoint_enabled
                || status.enhancements_disabled
                || status.pending_verification
                || !status.eq_enabled
                || status.runtime_active
            {
                continue;
            }
            if selected.as_deref() == Some(dev.endpoint_id.as_str()) {
                candidate = Some(dev.endpoint_id.clone());
                break;
            }
            if candidate.is_none() {
                candidate = Some(dev.endpoint_id.clone());
            }
        }
        let Some(endpoint_id) = candidate else {
            return false;
        };
        // One silent activation per endpoint per app session is enough to make
        // the stickiness flag flip; failed attempts must not keep opening an
        // audio stream on every poll.
        if !self
            .soft_eq_activation_attempted
            .insert(endpoint_id.clone())
        {
            return false;
        }
        self.state.soft_eq_activating.store(true, Ordering::SeqCst);
        let state = Arc::clone(&self.state);
        std::thread::spawn(move || {
            let _ = audioflow_core::native_apo::activate_endpoint_silent(&endpoint_id);
            state.soft_eq_activating.store(false, Ordering::SeqCst);
        });
        false
    }

    pub fn reset_peq_session_for_hw(&mut self, hw: Option<HardwareState>) {
        self.committed_hw = hw.clone();
        self.draft_hw = hw;
        self.selected_band_idx = 0;
        self.editing_band_cell = None;
        self.dragging_band_idx = None;
        self.peq_wheel_last_edit = None;
        self.band_node_context_menu = None;
        self.rendered_band_node_context_menu = None;
        if matches!(self.rendered_popover, Some(PopoverSlot::BandNodeContext(_))) {
            self.rendered_popover = None;
        }
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.ab_slot = AbSlot::A;
        self.ab_other = None;
        self.ab_other_undo.clear();
        self.ab_other_redo.clear();
        self.solo_band_idx = None;
        self.peq_channel_edit = if self.draft_hw.as_ref().is_some_and(|h| h.dual_channel_peq) {
            PeqChannelEdit::Left
        } else {
            PeqChannelEdit::Linked
        };
        self.state.peq_edit_dirty.store(false, Ordering::Release);
    }

    pub fn reset_peq_draft_from_active(&mut self) {
        let hw = self.active_device().and_then(|d| d.hardware.clone());
        self.reset_peq_session_for_hw(hw);
        self.volume_dragging = false;
        self.volume_drag_seq = self.volume_drag_seq.wrapping_add(1);
        self.volume_drag_last_change = None;
        self.volume_drag_timer_active = false;
        self.deferred_external_volume = None;
        self.test_tone.stop();
        self.test_tone_open = false;
    }

    pub fn select_device(&mut self, endpoint_id: String, cx: &mut Context<Self>) {
        self.recording_hotkey = None;
        if self.selected_endpoint_id.as_deref() == Some(endpoint_id.as_str()) {
            if self.active_page == ActivePage::Settings {
                self.navigate_to(ActivePage::Device, cx);
            }
            return;
        }
        if self.is_peq_dirty() {
            self.open_modal(ActiveModal::ConfirmSwitchDevice { endpoint_id }, cx);
            return;
        }
        let revert_solo = self.solo_band_idx.is_some();
        self.perform_select_device(endpoint_id, revert_solo, cx);
    }

    pub fn perform_select_device(
        &mut self,
        endpoint_id: String,
        revert_unsaved_ram: bool,
        cx: &mut Context<Self>,
    ) {
        let prev_page = self.active_page;
        let old_id = self.selected_endpoint_id.clone();
        let (old_visible_idx, new_visible_idx) = {
            let visible = self.visible_devices();
            let old_idx = old_id
                .as_deref()
                .and_then(|id| visible.iter().position(|d| d.endpoint_id == id));
            let new_idx = visible.iter().position(|d| d.endpoint_id == endpoint_id);
            (old_idx, new_idx)
        };
        if let Some(old_id) = old_id.clone() {
            self.peq_ram.invalidate(&old_id, Some(&self.state));
            if revert_unsaved_ram {
                if let (Some(dev), Some(committed)) =
                    (self.active_device().cloned(), self.committed_hw.clone())
                {
                    if dev
                        .capabilities
                        .as_ref()
                        .is_some_and(|c| c.can_live_preview_peq())
                    {
                        let state = Arc::clone(&self.state);
                        let right = (committed.dual_channel_peq
                            && !committed.bands_right.is_empty())
                        .then(|| committed.bands_right.clone());
                        std::thread::spawn(move || {
                            let _ = state.apply_peq_ram_dual(
                                &old_id,
                                committed.global_gain_db,
                                &committed.bands,
                                right.as_deref(),
                                None,
                                false,
                            );
                        });
                    }
                }
            }
        }
        self.selected_endpoint_id = Some(endpoint_id.clone());
        *lock_unpoison(&self.state.selected_endpoint) = Some(endpoint_id.clone());
        self.active_page = ActivePage::Device;
        if prev_page != ActivePage::Device {
            if prev_page == ActivePage::Settings {
                self.root_focus_pending = true;
                self.anim.reset_matching(|k| k == "sidebar-width", false);
            }
            self.begin_page_transition(prev_page, ActivePage::Device);
        } else if old_id.as_deref() != Some(endpoint_id.as_str()) && self.splash_done {
            let offset_y = match (old_visible_idx, new_visible_idx) {
                (Some(old_i), Some(new_i)) if new_i < old_i => -14.0,
                _ => 14.0,
            };
            self.anim
                .trigger_content_slide("device-switch", offset_y, 190);
        }
        self.audio_meter.stop();
        self.clear_meter_views(cx);
        self.active_profile_id = None;
        self.share_curve_label = None;
        self.fit_request_seq = self.fit_request_seq.wrapping_add(1);
        self.fit_running = false;
        self.fit_result = None;
        self.hero_media_hovered = false;
        self.apply_default_target_preset();
        self.peq_view_mode = PeqViewMode::Response;
        self.editing_band_cell = None;
        self.dragging_band_idx = None;
        self.clear_popovers_silent();
        self.reset_device_scoped_animations();
        if self.is_active_modal_device_bound() {
            self.active_modal = ActiveModal::None;
            self.modal_closing = false;
            self.profile_overwrite_menu_open = false;
        }
        self.reset_peq_draft_from_active();
        self.load_device_image_for_active(cx);
        cx.notify();
    }

    fn load_device_image_for_active_silent(&mut self) {
        self.refresh_all_device_images_silent();
    }

    pub fn refresh_all_device_images_silent(&mut self) {
        self.device_image_paths = self
            .devices
            .iter()
            .map(|dev| {
                let key = device_images::stable_device_image_key(dev);
                let path = self
                    .effective_image_id_for_device(dev)
                    .and_then(|id| self.theme_image_paths.get(id))
                    .map(|path| path.display().to_string());
                (key, path)
            })
            .collect();
    }

    fn effective_image_id_for_device(&self, dev: &UnifiedDevice) -> Option<&str> {
        let image_key = device_images::stable_device_image_key(dev);
        let stable = self.settings.device_image_ids.get(&image_key);
        if let Some(id) = stable {
            return (!id.is_empty()).then_some(id.as_str());
        }
        if let Some(id) = self.settings.device_image_ids.get(&dev.device_key) {
            return (!id.is_empty()).then_some(id.as_str());
        }
        let legacy_key = device_images::device_image_key(dev.vid, dev.pid, &dev.name);
        if let Some(id) = self.settings.device_image_ids.get(&legacy_key) {
            return (!id.is_empty()).then_some(id.as_str());
        }
        self.settings.active_theme_image_id.as_deref()
    }

    pub fn effective_image_id_for_device_key(&self, key: &str) -> Option<&str> {
        if let Some(dev) = self
            .devices
            .iter()
            .find(|dev| device_images::stable_device_image_key(dev) == key)
        {
            self.effective_image_id_for_device(dev)
        } else {
            self.settings.active_theme_image_id.as_deref()
        }
    }

    pub fn load_device_image_for_active(&mut self, cx: &mut Context<Self>) {
        self.load_device_image_for_active_silent();
        cx.notify();
    }

    pub fn reload_theme_images_cache(&mut self) {
        let items = device_images::load_theme_images();
        let mut paths = HashMap::with_capacity(items.len());
        for item in &items {
            if let Some(p) = device_images::resolve_theme_image_path(item) {
                paths.insert(item.id.clone(), p);
            }
        }
        self.theme_images = items;
        self.theme_image_paths = paths;
    }

    pub fn active_device_image_path(&self) -> Option<PathBuf> {
        let dev = self.active_device()?;
        let image_id = self.effective_image_id_for_device(dev)?;
        self.theme_image_paths.get(image_id).cloned()
    }

    pub fn image_library_target_key(&self) -> Option<String> {
        self.image_manager_target
            .as_ref()
            .filter(|selected| {
                self.devices
                    .iter()
                    .any(|dev| device_images::stable_device_image_key(dev) == **selected)
            })
            .cloned()
            .or_else(|| {
                let dev = self.active_device()?;
                Some(device_images::stable_device_image_key(dev))
            })
    }

    pub fn set_image_manager_target(&mut self, key: String, cx: &mut Context<Self>) {
        self.image_manager_target = Some(key);
        cx.notify();
    }

    fn assign_library_image_to_device(
        &mut self,
        device_key: String,
        image_id: Option<String>,
        notify_error: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(id) = image_id.as_deref() {
            if !self.theme_image_paths.contains_key(id) {
                return false;
            }
        }
        let previous = self.settings.clone();
        let mut next = previous.clone();
        match image_id {
            Some(id) => {
                next.device_image_ids.insert(device_key.clone(), id);
            }
            None => {
                next.device_image_ids
                    .insert(device_key.clone(), String::new());
            }
        }
        let (saved, revision) = stage_settings_update(&self.state, next);
        self.settings = saved;
        self.refresh_all_device_images_silent();
        cx.notify();

        let persist_state = Arc::clone(&self.state);
        let rollback_state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { persist_latest_settings(&persist_state) })
                .await;
            if let Err(error) = result {
                let _ = this.update(cx, |this, cx| {
                    if rollback_staged_settings(&rollback_state, revision, previous) {
                        this.settings = lock_unpoison(&rollback_state.settings).clone();
                        this.refresh_all_device_images_silent();
                        if notify_error {
                            this.notify(error, true, cx);
                        }
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        true
    }

    pub fn set_device_library_image(
        &mut self,
        device_key: String,
        image_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let _ = self.assign_library_image_to_device(device_key, image_id, true, cx);
    }

    pub(super) fn migrate_unified_image_storage(&mut self) {
        let mut next = self.settings.clone();
        let mut changed = false;
        for dev in &self.devices {
            let image_key = device_images::stable_device_image_key(dev);
            if next.device_image_ids.contains_key(&image_key)
                || next.device_image_ids.contains_key(&dev.device_key)
            {
                continue;
            }
            let legacy_key = device_images::device_image_key(dev.vid, dev.pid, &dev.name);
            if let Some(id) = next.device_image_ids.get(&legacy_key).cloned() {
                next.device_image_ids.insert(image_key, id);
                changed = true;
            }
        }
        let mut removable_legacy_files = Vec::new();
        for (device_key, path) in device_images::legacy_custom_device_images() {
            if next
                .device_image_ids
                .get(&device_key)
                .is_some_and(|id| self.theme_image_paths.contains_key(id))
            {
                removable_legacy_files.push(path);
                continue;
            }
            if let Ok(saved) = device_images::add_theme_image(&path) {
                next.device_image_ids.insert(device_key, saved.id);
                changed = true;
                removable_legacy_files.push(path);
            }
        }
        let migration_committed = if changed {
            match apply_settings_atomic(&self.state, next) {
                Ok(saved) => {
                    self.settings = saved;
                    true
                }
                Err(error) => {
                    audioflow_core::logger::record(
                        "WARN",
                        "images",
                        &format!(
                            "image migration was not finalized; source files were kept: {error}"
                        ),
                    );
                    lock_unpoison(&self.state.startup_notices).push(format!(
                        "Image migration could not be saved. The original files were kept: {error}"
                    ));
                    false
                }
            }
        } else {
            true
        };
        if migration_committed {
            for path in removable_legacy_files {
                if let Err(error) = std::fs::remove_file(&path) {
                    audioflow_core::logger::record(
                        "WARN",
                        "images",
                        &format!(
                            "migrated image was kept because cleanup failed for {}: {error}",
                            path.display()
                        ),
                    );
                }
            }
        }
        self.reload_theme_images_cache();
    }

    pub fn add_custom_theme_image(&mut self, cx: &mut Context<Self>) {
        if self.data_operation_busy {
            return;
        }
        let target = self.image_library_target_key();
        let dialog = rfd::FileDialog::new()
            .add_filter("Image", &["png", "jpg", "jpeg", "webp"])
            .set_title(t(self.lang(), "themeImageAddBtn"));
        file_dialog::pick_file(cx, dialog, move |this, src, cx| {
            this.data_operation_busy = true;
            cx.notify();
            cx.spawn(async move |this, cx| {
                let res = cx
                    .background_executor()
                    .spawn(async move { device_images::add_theme_image(&src) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.data_operation_busy = false;
                    match res {
                        Ok(saved) => {
                            let saved_id = saved.id.clone();
                            if let Some(p) = device_images::resolve_theme_image_path(&saved) {
                                this.theme_image_paths.insert(saved_id.clone(), p);
                            }
                            if !this.theme_images.iter().any(|item| item.id == saved_id) {
                                this.theme_images.push(saved);
                            }
                            let mut assigned = true;
                            if let Some(target) = target {
                                assigned = this.assign_library_image_to_device(
                                    target,
                                    Some(saved_id),
                                    true,
                                    cx,
                                );
                            }
                            if assigned {
                                let message = t(this.lang(), "toastThemeImageAdded");
                                this.notify(message, false, cx);
                            }
                        }
                        Err(e) => this.notify(e, true, cx),
                    }
                    cx.notify();
                });
            })
            .detach();
        });
    }

    pub fn delete_custom_theme_image(&mut self, id: String, cx: &mut Context<Self>) {
        if self.data_operation_busy {
            return;
        }
        self.data_operation_busy = true;
        cx.notify();
        let state = Arc::clone(&self.state);
        let mut next = self.settings.clone();
        next.device_image_ids.retain(|_, image_id| image_id != &id);
        if next.active_theme_image_id.as_deref() == Some(id.as_str()) {
            next.active_theme_image_id = None;
        }
        cx.spawn(async move |this, cx| {
            let id_bg = id.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    let saved = apply_settings_atomic(&state, next)?;
                    let remaining = device_images::delete_theme_image(&id_bg)?;
                    Ok::<(AppSettings, Vec<SavedThemeImage>), String>((saved, remaining))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.data_operation_busy = false;
                match res {
                    Ok((saved, remaining)) => {
                        this.last_persisted_settings = saved.clone();
                        this.settings = saved;
                        backdrop_blur::invalidate_all_custom_photos();
                        this.theme_images_after_delete(remaining, &id, cx);
                        this.refresh_all_device_images_silent();
                        this.close_modal(cx);
                    }
                    Err(e) => {
                        this.reload_theme_images_cache();
                        this.refresh_all_device_images_silent();
                        this.notify(e, true, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn theme_images_after_delete(
        &mut self,
        remaining: Vec<SavedThemeImage>,
        deleted_id: &str,
        cx: &mut Context<Self>,
    ) {
        self.theme_images = remaining;
        if let Some(removed_path) = self.theme_image_paths.remove(deleted_id) {
            backdrop_blur::invalidate_custom_photo(&removed_path);
        }
        cx.notify();
        let message = t(self.lang(), "toastThemeImageDeleted");
        self.notify(message, false, cx);
    }

    pub fn upload_custom_device_image_for(&mut self, key: String, cx: &mut Context<Self>) {
        if self.data_operation_busy {
            return;
        }
        let dialog = rfd::FileDialog::new()
            .add_filter("Image", &["png", "jpg", "jpeg", "webp"])
            .set_title(t(self.lang(), "devicePhotoUpload"));
        file_dialog::pick_file(cx, dialog, move |this, src, cx| {
            this.data_operation_busy = true;
            cx.notify();
            cx.spawn(async move |this, cx| {
                let res = cx
                    .background_executor()
                    .spawn(async move { device_images::add_theme_image(&src) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.data_operation_busy = false;
                    match res {
                        Ok(saved) => {
                            let saved_id = saved.id.clone();
                            if let Some(path) = device_images::resolve_theme_image_path(&saved) {
                                this.theme_image_paths.insert(saved_id.clone(), path);
                            }
                            if !this.theme_images.iter().any(|item| item.id == saved_id) {
                                this.theme_images.push(saved);
                            }
                            let assigned = this.assign_library_image_to_device(
                                key.clone(),
                                Some(saved_id),
                                true,
                                cx,
                            );
                            if assigned {
                                if matches!(this.active_modal, ActiveModal::DevicePhotoPicker) {
                                    this.close_modal(cx);
                                }
                                let message = t(this.lang(), "toastDevicePhotoUpdated");
                                this.notify(message, false, cx);
                            }
                        }
                        Err(e) => this.notify(e, true, cx),
                    }
                    cx.notify();
                });
            })
            .detach();
        });
    }

    pub fn reset_custom_device_image(&mut self, cx: &mut Context<Self>) {
        let Some(dev) = self.active_device().cloned() else {
            return;
        };
        self.clear_custom_device_image_for(device_images::stable_device_image_key(&dev), cx);
    }

    pub fn clear_custom_device_image_for(&mut self, key: String, cx: &mut Context<Self>) {
        if let Some(old_path) = self
            .device_image_paths
            .get(&key)
            .and_then(|path| path.as_deref())
        {
            backdrop_blur::invalidate_custom_photo(std::path::Path::new(old_path));
        }
        if self.assign_library_image_to_device(key, None, true, cx) {
            let message = t(self.lang(), "toastDevicePhotoReset");
            self.notify(message, false, cx);
        }
    }

    fn hardware_sync_is_blocked(&self) -> bool {
        self.is_peq_dirty()
            || self.busy
            || self.profile_applying
            || self.hw_saving
            || self.peq_saving
            || self.switching_slot
            || self.peq_toggling_enabled
            || self.volume_dragging
            || self.editing_band_cell.is_some()
            || self.dragging_band_idx.is_some()
            || self.hw_queue.has_pending()
            || self.peq_ram.has_pending()
    }

    /// Port of the v0.5 window-focus reconciliation: when the user returns
    /// from another control surface (for example the browser WalkPlay page),
    /// re-read every connected device's hardware state in the background.
    pub fn sync_from_external_tools(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        if self
            .last_focus_sync
            .is_some_and(|last| now.duration_since(last) < Duration::from_millis(1500))
        {
            return;
        }
        if self.external_sync_inflight || self.hardware_sync_is_blocked() {
            return;
        }
        self.last_focus_sync = Some(now);
        self.external_sync_inflight = true;

        let state = Arc::clone(&self.state);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(state.refresh_devices_internal(true));
        });
        cx.spawn(async move |this, cx| {
            let res = loop {
                match rx.try_recv() {
                    Ok(res) => break res,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        break Err("Device sync worker terminated unexpectedly".to_string());
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(25))
                            .await;
                    }
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.external_sync_inflight = false;
                match res {
                    Ok(_) => {
                        if !this.hardware_sync_is_blocked() {
                            this.sync_from_core();
                            this.state.events.emit(CoreEvent::TrayMenuChanged);
                            cx.notify();
                        }
                    }
                    Err(error) => {
                        audioflow_core::logger::record(
                            "WARN",
                            "external-sync",
                            &format!("focus refresh failed: {error}"),
                        );
                    }
                }
            });
        })
        .detach();
    }

    pub fn refresh_devices(&mut self, cx: &mut Context<Self>) {
        self.refresh_devices_impl(true, cx);
    }

    /// Refreshes the device list without the bottom-right "device list
    /// refreshed" toast, for internal post-action synchronization.
    pub fn refresh_devices_silent(&mut self, cx: &mut Context<Self>) {
        self.refresh_devices_impl(false, cx);
    }

    fn refresh_devices_impl(&mut self, show_toast: bool, cx: &mut Context<Self>) {
        self.anim.trigger_refresh_spin("sidebar");
        if self.busy {
            cx.notify();
            return;
        }
        self.busy = true;
        cx.notify();
        let state = Arc::clone(&self.state);
        let (tx, rx) = std::sync::mpsc::channel();
        // Run USB/HID/WASAPI/WinRT BLE probing on a dedicated OS thread (matching startup scan)
        // so Windows COM apartment state never collides with GPUI's background executor pool.
        std::thread::spawn(move || {
            let res = state.refresh_devices_internal(true);
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let res = loop {
                match rx.try_recv() {
                    Ok(r) => break r,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        break Err("Device refresh worker terminated unexpectedly".into());
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(25))
                            .await;
                    }
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match res {
                    Ok(devs) => {
                        let count = devs.len();
                        this.sync_from_core();
                        if this.active_page == ActivePage::Settings {
                            this.refresh_diagnostics(cx);
                        }
                        this.state.events.emit(CoreEvent::TrayMenuChanged);
                        if show_toast {
                            let count_s = count.to_string();
                            this.notify(
                                crate::i18n::t_fmt(
                                    this.lang(),
                                    "toastDevicesRefreshed",
                                    &[("{count}", count_s.as_str())],
                                ),
                                false,
                                cx,
                            );
                        }
                    }
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
            let _ = this.update(cx, |this, cx| this.flush_pending_profile_apply(cx));
        })
        .detach();
    }
}
