use super::*;

impl AudioFlowApp {
    pub(super) fn subscribe_core_events(&self, cx: &mut Context<Self>) {
        let rx = self.state.events.subscribe();
        let poll_state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| loop {
            let mut batch = Vec::new();
            while let Ok(ev) = rx.try_recv() {
                batch.push(ev);
            }
            if !batch.is_empty() {
                let _ = this.update(cx, |this, cx| {
                    for ev in batch {
                        this.handle_core_event(ev, cx);
                    }
                    cx.notify();
                });
            }
            let empty_boot = lock_unpoison(&poll_state.devices).is_empty();
            cx.background_executor()
                .timer(Duration::from_millis(if empty_boot { 15 } else { 40 }))
                .await;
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
                    let replace_peq = full && !self.is_peq_dirty();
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
                self.sync_from_core();
                if self.selected_endpoint_id.as_deref() == Some(evt.endpoint_id.as_str()) {
                    self.active_profile_id = evt.profile_id.clone();
                }
                let lang = self.lang();
                let msg = if evt.restored {
                    let detail = match evt.profile_name.as_deref().filter(|s| !s.is_empty()) {
                        Some(pname) => format!("{} {pname}", t(lang, "toastProcessRestoredProfile")),
                        None => t(lang, "toastProcessRestored"),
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
                self.update_progress = Some(prog);
            }
            CoreEvent::SoftEqProgress(prog) => {
                let finished = matches!(prog.stage.as_str(), "done" | "error" | "canceled");
                let stage = prog.stage.clone();
                let message = prog.message.clone();
                self.soft_eq_progress = if finished { None } else { Some(prog) };
                if finished {
                    self.soft_eq_status = soft_eq::detect_engine_status();
                    match stage.as_str() {
                        "done" => {
                            let text = t(self.lang(), "toastSoftEqReady");
                            self.notify(text, false, cx);
                        }
                        "canceled" => {
                            let text = t(self.lang(), "toastSoftEqCanceled");
                            self.notify(text, false, cx);
                        }
                        "error" => self.notify(
                            message.unwrap_or_else(|| "Equalizer APO setup failed".to_string()),
                            true,
                            cx,
                        ),
                        _ => {}
                    }
                }
            }
            CoreEvent::TrayMenuChanged => {}
            CoreEvent::HotkeysConfigChanged => {}
            CoreEvent::HotkeyConflictsChanged => {
                self.hotkey_conflicts = lock_unpoison(&self.state.hotkey_conflicts).clone();
            }
            CoreEvent::HudNotice { .. } => {}
        }
    }

    pub fn sync_from_core(&mut self) {
        let next_devices = lock_unpoison(&self.state.devices).clone();
        let next_profiles = lock_unpoison(&self.state.profiles).clone();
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
            self.editing_band_cell = None;
            self.dragging_band_idx = None;
            self.reset_peq_draft_from_active();
            if self.active_page != ActivePage::Peq || self.selected_endpoint_id.is_none() {
                self.audio_meter.stop();
                self.meter_snapshot = MeterSnapshot::default();
            }
        } else if !self.is_peq_dirty() {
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
        self.load_device_image_for_active_silent();
        self.soft_eq_status = soft_eq::detect_engine_status();
    }

    pub fn reset_peq_session_for_hw(&mut self, hw: Option<HardwareState>) {
        self.committed_hw = hw.clone();
        self.draft_hw = hw;
        self.selected_band_idx = 0;
        self.editing_band_cell = None;
        self.dragging_band_idx = None;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.ab_slot = AbSlot::A;
        self.ab_other = None;
        self.solo_band_idx = None;
        self.peq_channel_edit = if self.draft_hw.as_ref().is_some_and(|h| h.dual_channel_peq) {
            PeqChannelEdit::Left
        } else {
            PeqChannelEdit::Linked
        };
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
                self.active_page = ActivePage::Device;
                cx.notify();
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
        if let Some(old_id) = self.selected_endpoint_id.clone() {
            self.peq_ram.invalidate(&old_id, Some(&self.state));
            if revert_unsaved_ram {
                if let (Some(dev), Some(committed)) =
                    (self.active_device().cloned(), self.committed_hw.clone())
                {
                    if dev
                        .capabilities
                        .as_ref()
                        .is_some_and(|c| c.supports_ram_preview && !c.write_only)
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
                            );
                        });
                    }
                }
            }
        }
        self.selected_endpoint_id = Some(endpoint_id.clone());
        *lock_unpoison(&self.state.selected_endpoint) = Some(endpoint_id);
        self.active_page = ActivePage::Device;
        self.audio_meter.stop();
        self.meter_snapshot = MeterSnapshot::default();
        self.active_profile_id = None;
        self.share_curve_label = None;
        self.apply_default_target_preset();
        self.peq_view_mode = PeqViewMode::Response;
        self.editing_band_cell = None;
        self.dragging_band_idx = None;
        self.format_menu_open = false;
        self.profiles_menu_open = false;
        self.target_menu_open = false;
        self.eq_preset_menu_open = false;
        self.band_type_menu_idx = None;
        self.settings_menu_open = None;
        self.reset_peq_draft_from_active();
        self.load_device_image_for_active(cx);
        cx.notify();
    }

    fn load_device_image_for_active_silent(&mut self) {
        let Some(dev) = self.active_device() else {
            return;
        };
        let key = device_images::device_image_key(dev.vid, dev.pid, &dev.name);
        if self.device_image_paths.contains_key(&key) {
            return;
        }
        let res = device_images::resolve_device_image_with_fallback(
            dev.vid,
            dev.pid,
            &dev.name,
            dev.legacy_image_name.as_deref(),
        );
        self.device_image_paths.insert(key, res.path);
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

    pub fn active_theme_image_path(&self) -> Option<PathBuf> {
        let id = self.settings.active_theme_image_id.as_deref()?;
        self.theme_image_paths.get(id).cloned()
    }

    pub fn active_device_image_path(&self) -> Option<PathBuf> {
        if let Some(theme_path) = self.active_theme_image_path() {
            return Some(theme_path);
        }
        let dev = self.active_device()?;
        let key = device_images::device_image_key(dev.vid, dev.pid, &dev.name);
        self.device_image_paths
            .get(&key)
            .and_then(|opt| opt.as_ref())
            .map(PathBuf::from)
    }

    pub fn set_active_theme_image_id(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.settings.active_theme_image_id == id {
            return;
        }
        let mut next = self.settings.clone();
        next.active_theme_image_id = id;
        match apply_settings_atomic(&self.state, next) {
            Ok(saved) => {
                self.settings = saved;
                cx.notify();
            }
            Err(e) => self.notify(e, true, cx),
        }
    }

    pub fn add_custom_theme_image(&mut self, cx: &mut Context<Self>) {
        let dialog = rfd::FileDialog::new()
            .add_filter("Image", &["png", "jpg", "jpeg", "webp"])
            .set_title(t(self.lang(), "themeImageAddBtn"));
        file_dialog::pick_file(cx, dialog, |this, src, cx| {
            match device_images::add_theme_image(&src) {
                Ok(saved) => {
                    let saved_id = saved.id.clone();
                    if let Some(p) = device_images::resolve_theme_image_path(&saved) {
                        this.theme_image_paths.insert(saved_id.clone(), p);
                    }
                    this.theme_images.push(saved);
                    this.set_active_theme_image_id(Some(saved_id), cx);
                    let message = t(this.lang(), "toastThemeImageAdded");
                    this.notify(message, false, cx);
                }
                Err(e) => this.notify(e, true, cx),
            }
        });
    }

    pub fn delete_custom_theme_image(&mut self, id: String, cx: &mut Context<Self>) {
        match device_images::delete_theme_image(&id) {
            Ok(remaining) => {
                self.theme_images_after_delete(remaining, &id, cx);
            }
            Err(e) => self.notify(e, true, cx),
        }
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
        if self.settings.active_theme_image_id.as_deref() == Some(deleted_id) {
            self.set_active_theme_image_id(None, cx);
        } else {
            cx.notify();
        }
        let message = t(self.lang(), "toastThemeImageDeleted");
        self.notify(message, false, cx);
    }

    pub fn upload_custom_device_image(&mut self, cx: &mut Context<Self>) {
        let Some(dev) = self.active_device().cloned() else {
            return;
        };
        let dialog = rfd::FileDialog::new()
            .add_filter("Image", &["png", "jpg", "jpeg", "webp"])
            .set_title(t(self.lang(), "devicePhotoUpload"));
        file_dialog::pick_file(cx, dialog, move |this, src, cx| {
            match device_images::save_custom_device_image(dev.vid, dev.pid, &dev.name, &src) {
                Ok(res) => {
                    if let Some(path_str) = res.path.as_deref() {
                        backdrop_blur::invalidate_custom_photo(std::path::Path::new(path_str));
                    }
                    let key = device_images::device_image_key(dev.vid, dev.pid, &dev.name);
                    this.device_image_paths.insert(key, res.path);
                    if this.settings.active_theme_image_id.is_some() {
                        this.set_active_theme_image_id(None, cx);
                    }
                    let message = t(this.lang(), "toastDevicePhotoUpdated");
                    this.notify(message, false, cx);
                }
                Err(e) => this.notify(e, true, cx),
            }
        });
    }

    pub fn reset_custom_device_image(&mut self, cx: &mut Context<Self>) {
        if self.settings.active_theme_image_id.is_some() {
            self.set_active_theme_image_id(None, cx);
            let message = t(self.lang(), "toastThemeImageReset");
            self.notify(message, false, cx);
            return;
        }
        let Some(dev) = self.active_device().cloned() else {
            return;
        };
        let res = device_images::clear_custom_device_image(dev.vid, dev.pid, &dev.name);
        let key = device_images::device_image_key(dev.vid, dev.pid, &dev.name);
        self.device_image_paths.insert(key, res.path);
        let message = t(self.lang(), "toastDevicePhotoReset");
        self.notify(message, false, cx);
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
                            this.refresh_diagnostics();
                        }
                        this.state.events.emit(CoreEvent::TrayMenuChanged);
                        this.notify(t_refresh_success(this.lang(), count), false, cx);
                    }
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

}
