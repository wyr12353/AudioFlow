use super::*;

impl AudioFlowApp {
    pub fn update_settings_with(
        &mut self,
        f: impl FnOnce(&mut AppSettings),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let previous = self.settings.clone();
        let mut next = previous.clone();
        f(&mut next);
        let (saved, revision) = stage_settings_update(&self.state, next);
        let theme_changed = saved.theme != self.settings.theme
            || saved.chrome_material != self.settings.chrome_material
            || saved.accent_color != self.settings.accent_color;
        let hotkeys_changed = saved.hotkeys != self.settings.hotkeys;
        let lang_changed = saved.language != self.settings.language;
        let auto_preamp_changed = saved.auto_preamp_default != self.settings.auto_preamp_default;
        let loudness_def_changed =
            saved.peq_loudness_match_default != self.settings.peq_loudness_match_default;
        let rta_def_changed = saved.peq_rta_default != self.settings.peq_rta_default;
        let target_def_changed =
            saved.peq_default_target_preset != self.settings.peq_default_target_preset;
        let sidebar_def_changed =
            saved.sidebar_collapsed_default != self.settings.sidebar_collapsed_default;
        let devices_view_changed = saved.device_aliases != self.settings.device_aliases
            || saved.hidden_device_keys != self.settings.hidden_device_keys;
        let persisted_snapshot = saved.clone();
        self.settings = saved;
        if auto_preamp_changed {
            self.auto_preamp = self.settings.auto_preamp_default;
        }
        if loudness_def_changed {
            self.loudness_match = self.settings.peq_loudness_match_default;
        }
        if rta_def_changed {
            self.rta_enabled = self.settings.peq_rta_default;
            self.audio_meter.set_rta_enabled(self.rta_enabled);
        }
        if target_def_changed {
            self.apply_default_target_preset();
        }
        if sidebar_def_changed {
            self.sidebar_collapsed = self.settings.sidebar_collapsed_default;
        }
        if lang_changed {
            self.sync_input_placeholders(window, cx);
            self.state.events.emit(CoreEvent::TrayMenuChanged);
        } else if devices_view_changed {
            self.state.events.emit(CoreEvent::TrayMenuChanged);
        }
        if hotkeys_changed {
            self.state.events.emit(CoreEvent::HotkeysConfigChanged);
        }
        self.enforce_safe_volume_limit(cx);
        if theme_changed {
            Self::sync_gpui_theme(
                &self.settings.theme,
                &self.settings.accent_color,
                window,
                cx,
            );
            self.backdrop_active = dwm::apply_window_material(
                window,
                &self.settings.theme,
                &self.settings.chrome_material,
                cx,
            );
            self.share_card_dark = Self::is_dark_mode(&self.settings.theme);
        }
        cx.notify();

        let persist_state = Arc::clone(&self.state);
        let rollback_state = Arc::clone(&self.state);
        cx.spawn_in(window, async move |this, cx| {
            // True trailing-edge debounce: only the newest staged revision persists,
            // and only after 180ms with no newer edit arriving. Avoids writing to
            // disk continuously throughout a long slider drag and avoids cloning
            // rollback snapshots for superseded tasks.
            cx.background_executor()
                .timer(std::time::Duration::from_millis(180))
                .await;
            if persist_state
                .settings_revision
                .load(std::sync::atomic::Ordering::Acquire)
                != revision
            {
                return;
            }
            let result = cx
                .background_executor()
                .spawn(async move { persist_latest_settings(&persist_state) })
                .await;
            match result {
                Ok(_) => {
                    let _ = this.update_in(cx, |this, _, _| {
                        this.last_persisted_settings = persisted_snapshot;
                    });
                }
                Err(error) => {
                    audioflow_core::logger::record(
                        "WARN",
                        "settings",
                        &format!("failed to persist settings: {error}"),
                    );
                    let _ = this.update_in(cx, |this, window, cx| {
                        let rollback_settings = this.last_persisted_settings.clone();
                        if !rollback_staged_settings(
                            &rollback_state,
                            revision,
                            rollback_settings.clone(),
                        ) {
                            return;
                        }
                        let channel_rolled_back =
                            this.settings.update_channel != rollback_settings.update_channel;
                        this.settings = rollback_settings;
                        this.auto_preamp = this.settings.auto_preamp_default;
                        this.loudness_match = this.settings.peq_loudness_match_default;
                        this.rta_enabled = this.settings.peq_rta_default;
                        this.audio_meter.set_rta_enabled(this.rta_enabled);
                        this.sidebar_collapsed = this.settings.sidebar_collapsed_default;
                        this.share_card_dark = Self::is_dark_mode(&this.settings.theme);
                        this.apply_default_target_preset();
                        this.enforce_safe_volume_limit(cx);
                        if this.settings.peq_live_ram_preview && this.is_peq_dirty() {
                            this.schedule_live_ram_preview(cx);
                        }
                        this.sync_input_placeholders(window, cx);
                        Self::sync_gpui_theme(
                            &this.settings.theme,
                            &this.settings.accent_color,
                            window,
                            cx,
                        );
                        this.backdrop_active = dwm::apply_window_material(
                            window,
                            &this.settings.theme,
                            &this.settings.chrome_material,
                            cx,
                        );
                        this.state.events.emit(CoreEvent::HotkeysConfigChanged);
                        this.state.events.emit(CoreEvent::TrayMenuChanged);
                        if channel_rolled_back {
                            this.state
                                .update_channel_revision
                                .fetch_add(1, Ordering::AcqRel);
                            this.latest_update = None;
                            *lock_unpoison(&this.state.latest_update) = None;
                            this.checking_updates = false;
                            this.check_updates_now(cx);
                        }
                        this.notify(error, true, cx);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
        true
    }

    pub fn open_device_alias_modal(
        &mut self,
        device_key: String,
        original_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self
            .settings
            .device_aliases
            .get(&device_key)
            .cloned()
            .unwrap_or_default();
        self.device_alias_input
            .update(cx, |s, cx| s.set_value(current, window, cx));
        self.open_modal(
            ActiveModal::EditDeviceAlias {
                device_key,
                original_name,
            },
            cx,
        );
    }

    pub fn save_device_alias(
        &mut self,
        device_key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let trimmed = self.device_alias_input.read(cx).value().trim().to_string();
        if self.update_settings_with(
            |c| {
                if trimmed.is_empty() {
                    c.device_aliases.remove(&device_key);
                } else {
                    c.device_aliases.insert(device_key.clone(), trimmed.clone());
                }
            },
            window,
            cx,
        ) {
            self.close_modal(cx);
            self.notify(t(self.lang(), "toastDeviceAliasSaved"), false, cx);
            cx.notify();
        }
    }

    pub fn toggle_device_hidden(
        &mut self,
        device_key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_settings_with(
            |c| {
                if let Some(pos) = c.hidden_device_keys.iter().position(|k| k == &device_key) {
                    c.hidden_device_keys.remove(pos);
                } else {
                    c.hidden_device_keys.push(device_key.clone());
                }
            },
            window,
            cx,
        );
    }

    pub fn refresh_running_processes(&mut self, cx: &mut Context<Self>) {
        self.process_list_refresh_seq = self.process_list_refresh_seq.wrapping_add(1);
        let refresh_seq = self.process_list_refresh_seq;
        cx.spawn(async move |this, cx| {
            let processes = cx
                .background_executor()
                .spawn(async { process_watcher::list_visible_app_processes() })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.process_list_refresh_seq == refresh_seq {
                    this.running_processes = processes;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn add_profile_process_from_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.profile_proc_input.read(cx).value().to_string();
        if let Some(val) = process_watcher::normalize_process_name(&raw) {
            if !self.profile_processes.contains(&val) {
                self.profile_processes.push(val);
            }
        }
        self.profile_proc_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    pub(crate) fn next_default_profile_name(&self) -> String {
        next_numbered_preset_name(&t(self.lang(), "defaultPresetPrefix"), &self.profiles)
    }

    pub fn select_profile_overwrite_target(
        &mut self,
        target_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.profile_overwrite_menu_open = false;
        self.profile_overwrite_id = target_id.clone();
        if let Some(id) = target_id {
            if let Some(p) = self.profiles.iter().find(|p| p.id == id).cloned() {
                self.profile_name_input
                    .update(cx, |s, cx| s.set_value(p.name, window, cx));
                self.profile_auto_apply = p.auto_apply_on_connect;
                self.profile_processes = p.trigger_processes;
                self.profile_foreground_only = p.trigger_foreground_only;
                self.profile_hotkey = p.hotkey;
            }
        } else {
            let default_name = self.next_default_profile_name();
            self.profile_name_input
                .update(cx, |s, cx| s.set_value(default_name, window, cx));
        }
        cx.notify();
    }

    pub fn open_profile_modal(
        &mut self,
        editing: Option<&SceneProfile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.refresh_running_processes(cx);
        self.profile_overwrite_id = None;
        self.profile_overwrite_menu_open = false;
        if let Some(p) = editing {
            let name = p.name.clone();
            self.profile_name_input
                .update(cx, |s, cx| s.set_value(name, window, cx));
            self.profile_include_format = p.audio_format.is_some();
            self.profile_include_hardware = p.hardware.is_some();
            self.profile_include_volume = p.volume.is_some();
            self.profile_auto_apply = p.auto_apply_on_connect;
            self.profile_refresh_snapshot = false;
            self.profile_processes = p.trigger_processes.clone();
            self.profile_foreground_only = p.trigger_foreground_only;
            self.profile_hotkey = p.hotkey.clone();
            self.recording_hotkey = None;
            self.open_modal(
                ActiveModal::Profile {
                    editing_id: Some(p.id.clone()),
                },
                cx,
            );
        } else {
            let default_name = self.next_default_profile_name();
            self.profile_name_input
                .update(cx, |s, cx| s.set_value(default_name, window, cx));
            self.profile_include_format = true;
            self.profile_include_hardware = self.draft_hw.is_some();
            self.profile_include_volume = false;
            self.profile_auto_apply = false;
            self.profile_refresh_snapshot = true;
            self.profile_processes.clear();
            self.profile_foreground_only = false;
            self.profile_hotkey = None;
            self.recording_hotkey = None;
            self.open_modal(ActiveModal::Profile { editing_id: None }, cx);
        }
        self.profile_proc_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    pub fn open_share_card_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let default_sub = self
            .share_curve_label
            .clone()
            .or_else(|| {
                self.active_profile_id
                    .as_deref()
                    .and_then(|id| self.profiles.iter().find(|p| p.id == id))
                    .map(|p| p.name.clone())
            })
            .or_else(|| {
                self.active_device()
                    .and_then(|d| d.capabilities.as_ref())
                    .map(|c| c.driver_name.clone())
            })
            .unwrap_or_else(|| "Parametric EQ".to_string());
        self.share_card_dark = Self::is_dark_mode(&self.settings.theme);
        if let Some(img) = self.share_preview_img.take() {
            backdrop_blur::retire_image(img);
        }
        if let Some(img) = self.share_prev_preview_img.take() {
            backdrop_blur::retire_image(img);
        }
        self.share_subtitle_input
            .update(cx, |s, cx| s.set_value(default_sub, window, cx));
        self.open_modal(ActiveModal::ShareCard, cx);
        self.refresh_share_card_preview(cx);
    }

    fn build_share_card_options(&self, cx: &Context<Self>) -> Option<ShareCardOptions> {
        let dev = self.active_device()?;
        let draft = self.draft_hw.as_ref()?;
        let sub_raw = self
            .share_subtitle_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let subtitle = if sub_raw.is_empty() {
            dev.capabilities
                .as_ref()
                .map(|c| format!("{} · {}-Band PEQ", c.driver_name, draft.bands.len()))
                .unwrap_or_else(|| format!("{}-Band PEQ", draft.bands.len()))
        } else {
            sub_raw
        };
        Some(ShareCardOptions {
            device_name: self.device_display_name(dev),
            subtitle,
            preamp_db: draft.global_gain_db,
            bands: draft.bands.clone(),
            overlay: self.overlay.clone(),
            view_mode: match self.peq_view_mode {
                PeqViewMode::Response => ShareCardViewMode::Response,
                PeqViewMode::Deviation => ShareCardViewMode::Deviation,
            },
            dark: self.share_card_dark,
        })
    }

    pub fn refresh_share_card_preview(&mut self, cx: &mut Context<Self>) {
        let Some(opts) = self.build_share_card_options(cx) else {
            return;
        };
        self.share_preview_seq += 1;
        let seq = self.share_preview_seq;
        self.share_rendering = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { share_card::render_share_card_png(&opts) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.share_preview_seq == seq {
                    this.share_rendering = false;
                    if let Ok(bytes) = res {
                        if let Ok(decoded) = Image::from_bytes(ImageFormat::Png, bytes)
                            .to_image_data(cx.svg_renderer())
                        {
                            let prev = this.share_preview_img.replace(decoded);
                            if let Some(old_prev) = this.share_prev_preview_img.take() {
                                backdrop_blur::retire_image(old_prev);
                            }
                            this.share_prev_preview_img = prev;
                            this.anim.trigger_enter("share-card-fade", 280);
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn import_backup_from_path(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.data_operation_busy {
            self.notify(t(self.lang(), "toastDataOperationBusy"), true, cx);
            return;
        }
        self.data_operation_busy = true;
        let state = Arc::clone(&self.state);
        self.notify(t(self.lang(), "toastBackupImporting"), false, cx);
        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    storage::read_text_file_bounded(
                        &path.display().to_string(),
                        storage::MAX_BACKUP_JSON_BYTES as u64,
                    )
                    .and_then(|txt| storage::parse_backup_json(&txt))
                        .and_then(|mut backup| {
                            let image_snapshot = device_images::theme_library_snapshot()?;
                            let result = (|| {
                                storage::restore_backup_images(&mut backup)?;
                                state.import_backup(backup)
                            })();
                            if result.is_err() {
                                if let Err(error) =
                                    device_images::rollback_theme_library(&image_snapshot)
                                {
                                    audioflow_core::logger::record(
                                        "WARN",
                                        "backup",
                                        &format!(
                                            "failed to roll back restored theme images: {error}"
                                        ),
                                    );
                                }
                            }
                            result
                        })
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.data_operation_busy = false;
                match res {
                    Ok(backup) => {
                        this.settings = backup.settings;
                        this.profiles = backup.profiles;
                        if backup.version >= 3 || !backup.headphones.is_empty() {
                            this.headphones = backup.headphones;
                        }
                        this.active_profile_id = None;
                        this.auto_preamp = this.settings.auto_preamp_default;
                        this.loudness_match = this.settings.peq_loudness_match_default;
                        this.rta_enabled = this.settings.peq_rta_default;
                        this.audio_meter.set_rta_enabled(this.rta_enabled);
                        this.sidebar_collapsed = this.settings.sidebar_collapsed_default;
                        this.apply_default_target_preset();
                        this.sync_input_placeholders(window, cx);
                        Self::sync_gpui_theme(
                            &this.settings.theme,
                            &this.settings.accent_color,
                            window,
                            cx,
                        );
                        this.backdrop_active = dwm::apply_window_material(
                            window,
                            &this.settings.theme,
                            &this.settings.chrome_material,
                            cx,
                        );
                        this.share_card_dark = Self::is_dark_mode(&this.settings.theme);
                        this.reload_theme_images_cache();
                        this.refresh_all_device_images_silent();
                        this.enforce_safe_volume_limit(cx);
                        this.state.events.emit(CoreEvent::HotkeysConfigChanged);
                        this.state.events.emit(CoreEvent::TrayMenuChanged);
                        this.notify(t(this.lang(), "toastBackupImported"), false, cx);
                    }
                    Err(error) => this.notify(error, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn save_current_profile(&mut self, editing_id: Option<String>, cx: &mut Context<Self>) {
        if self.profile_io_busy {
            return;
        }
        let name = self.profile_name_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.notify(t(self.lang(), "errProfileNameRequired"), true, cx);
            return;
        }
        let dev = self.active_device().cloned();
        let effective_target_id = editing_id
            .clone()
            .or_else(|| self.profile_overwrite_id.clone());
        let existing = effective_target_id
            .as_deref()
            .and_then(|id| self.profiles.iter().find(|p| p.id == id).cloned());
        if dev.is_none() && existing.is_none() {
            self.notify(t(self.lang(), "errNoConnectedDevice"), true, cx);
            return;
        }

        let is_new_or_overwrite = editing_id.is_none();
        let id = effective_target_id.unwrap_or_else(|| {
            format!(
                "prof-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0)
            )
        });
        let active_device_key = dev.as_ref().map(|device| device.device_key.clone());
        let can_snapshot_active = dev.is_some()
            && (is_new_or_overwrite
                || existing.as_ref().is_none_or(|profile| {
                    profile
                        .device_key
                        .as_deref()
                        .is_none_or(|key| Some(key) == active_device_key.as_deref())
                }));
        let device_key = if can_snapshot_active {
            active_device_key
        } else {
            existing
                .as_ref()
                .and_then(|profile| profile.device_key.clone())
        };
        let should_refresh =
            (is_new_or_overwrite || self.profile_refresh_snapshot) && can_snapshot_active;
        let audio_format = if should_refresh {
            if self.profile_include_format {
                dev.as_ref().and_then(|device| device.current_format)
            } else {
                None
            }
        } else {
            existing.as_ref().and_then(|profile| profile.audio_format)
        };
        let hardware = if should_refresh {
            if self.profile_include_hardware {
                self.draft_hw.as_ref().map(HardwareSnapshot::from)
            } else {
                None
            }
        } else {
            existing
                .as_ref()
                .and_then(|profile| profile.hardware.clone())
        };
        let volume = if should_refresh {
            if self.profile_include_volume {
                dev.as_ref().map(|device| device.volume)
            } else {
                None
            }
        } else {
            existing.as_ref().and_then(|profile| profile.volume)
        };

        let prof = SceneProfile {
            id: id.clone(),
            name,
            device_key,
            auto_apply_on_connect: self.profile_auto_apply,
            trigger_processes: process_watcher::sanitize_trigger_processes(
                self.profile_processes.clone(),
            ),
            trigger_foreground_only: self.profile_foreground_only,
            hotkey: self.profile_hotkey.clone(),
            audio_format,
            volume,
            hardware,
        };

        self.profile_io_busy = true;
        cx.notify();
        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { state.save_profile(prof) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.profile_io_busy = false;
                match result {
                    Ok(profiles) => {
                        this.profiles = profiles;
                        if can_snapshot_active {
                            this.active_profile_id = Some(id);
                        }
                        this.close_modal(cx);
                        this.state.events.emit(CoreEvent::HotkeysConfigChanged);
                        this.state.events.emit(CoreEvent::TrayMenuChanged);
                        this.notify(t(this.lang(), "toastProfileSaved"), false, cx);
                    }
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn apply_profile(&mut self, profile_id: String, cx: &mut Context<Self>) {
        self.request_apply_profile(profile_id, None, cx);
    }

    pub fn request_apply_profile(
        &mut self,
        profile_id: String,
        device_key: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.is_peq_dirty() || self.solo_band_idx.is_some() {
            self.pending_profile_apply = Some((profile_id.clone(), device_key.clone()));
            self.open_modal(
                ActiveModal::ConfirmApplyProfileWithUnsavedPeq {
                    profile_id,
                    device_key,
                },
                cx,
            );
            return;
        }
        self.apply_profile_now(profile_id, device_key, cx);
    }

    pub fn flush_pending_profile_apply(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.profile_applying {
            return;
        }
        if let Some((profile_id, device_key)) = self.pending_profile_apply.take() {
            self.request_apply_profile(profile_id, device_key, cx);
        }
    }

    pub fn apply_profile_now(
        &mut self,
        profile_id: String,
        device_key: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            self.pending_profile_apply = Some((profile_id, device_key));
            self.notify(t(self.lang(), "toastProfileQueuedBusy"), false, cx);
            return;
        }
        if self.profile_applying {
            self.pending_profile_apply = Some((profile_id, device_key));
            return;
        }
        let dk = device_key.or_else(|| self.active_device().map(|d| d.device_key.clone()));
        // Invalidate the queues for the endpoint the profile is actually applied
        // to (tray/menu actions can target a device other than the selected one).
        let target_endpoint = dk
            .as_deref()
            .and_then(|key| {
                self.devices
                    .iter()
                    .find(|device| device.device_key == key)
                    .map(|device| device.endpoint_id.clone())
            })
            .or_else(|| self.selected_endpoint_id.clone());
        if let Some(ep_id) = target_endpoint {
            self.peq_ram.invalidate(&ep_id, Some(&self.state));
            self.hw_queue.invalidate(&ep_id);
            self.volume_queue.invalidate(&ep_id);
        }
        let state = Arc::clone(&self.state);
        self.profile_applying = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let pid = profile_id.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    let r = state.apply_profile_internal(&pid, dk.as_deref())?;
                    state.notify_manual_profile_apply(&r.device.device_key);
                    state.events.emit(CoreEvent::TrayMenuChanged);
                    Ok::<_, String>(r)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.profile_applying = false;
                let has_pending = this.pending_profile_apply.is_some();
                match res {
                    Ok(r) => {
                        let applied_endpoint = r.device.endpoint_id.clone();
                        this.sync_from_core();
                        if this.selected_endpoint_id.as_deref() == Some(applied_endpoint.as_str()) {
                            this.active_profile_id = Some(profile_id);
                            if let Some(hw) = r.device.hardware {
                                this.reset_peq_session_for_hw(Some(hw));
                            }
                        }
                        if !has_pending {
                            this.notify(t(this.lang(), "toastProfileApplied"), false, cx);
                        }
                    }
                    Err(e) => {
                        this.notify(e, true, cx);
                    }
                }
                if let Some((next_pid, next_key)) = this.pending_profile_apply.take() {
                    this.request_apply_profile(next_pid, next_key, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_headphone_modal(
        &mut self,
        editing: Option<&HeadphonePreset>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(hp) = editing {
            let name = hp.name.clone();
            self.hp_name_input
                .update(cx, |s, cx| s.set_value(name, window, cx));
            self.hp_form_factor = hp.form_factor.clone();
            self.hp_safe_cap_enabled = hp.safe_volume_limit_percent.is_some();
            self.hp_safe_cap_percent = hp.safe_volume_limit_percent.unwrap_or(60);
            self.hp_recommended_gain = hp.recommended_gain_mode;
            self.hp_capture_current_peq = false;
            self.open_modal(
                ActiveModal::HeadphonePreset {
                    editing_id: Some(hp.id.clone()),
                },
                cx,
            );
        } else {
            let suggested = self
                .share_curve_label
                .as_deref()
                .and_then(|s| s.strip_prefix("AutoEQ · "))
                .map(str::to_string)
                .unwrap_or_else(|| {
                    let prefix = t(self.lang(), "hpLibraryTitle");
                    let existing_names = self
                        .headphones
                        .iter()
                        .map(|h| h.name.as_str())
                        .collect::<Vec<_>>();
                    next_numbered_name(prefix.as_ref(), &existing_names)
                });
            self.hp_name_input
                .update(cx, |s, cx| s.set_value(suggested, window, cx));
            self.hp_form_factor = "iem".to_string();
            self.hp_safe_cap_enabled = false;
            self.hp_safe_cap_percent = self.settings.safe_volume_limit_percent;
            self.hp_recommended_gain = self.draft_hw.as_ref().and_then(|h| h.gain_mode);
            self.hp_capture_current_peq = true;
            self.open_modal(ActiveModal::HeadphonePreset { editing_id: None }, cx);
        }
        cx.notify();
    }

    pub fn save_headphone_preset(&mut self, editing_id: Option<String>, cx: &mut Context<Self>) {
        if self.profile_io_busy {
            return;
        }
        let name = self.hp_name_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.notify(t(self.lang(), "errHpNameRequired"), true, cx);
            return;
        }
        let existing = editing_id
            .as_deref()
            .and_then(|id| self.headphones.iter().find(|h| h.id == id).cloned());
        let id = editing_id.unwrap_or_else(|| {
            static HP_ID_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            let seq = HP_ID_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            format!(
                "hp-{}-{seq}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0)
            )
        });
        let capture = existing.is_none() || self.hp_capture_current_peq;
        let (preamp_db, bands, dual_channel_peq, bands_right, source_label) = if capture {
            if let Some(hw) = &self.draft_hw {
                (
                    hw.global_gain_db,
                    hw.bands.clone(),
                    hw.dual_channel_peq,
                    hw.bands_right.clone(),
                    self.share_curve_label.clone(),
                )
            } else if let Some(prev) = existing {
                (
                    prev.preamp_db,
                    prev.bands,
                    prev.dual_channel_peq,
                    prev.bands_right,
                    prev.source_label,
                )
            } else {
                (
                    0.0,
                    audioflow_core::soft_eq::default_soft_eq_bands(),
                    false,
                    Vec::new(),
                    None,
                )
            }
        } else if let Some(prev) = existing {
            (
                prev.preamp_db,
                prev.bands,
                prev.dual_channel_peq,
                prev.bands_right,
                prev.source_label,
            )
        } else {
            (
                0.0,
                audioflow_core::soft_eq::default_soft_eq_bands(),
                false,
                Vec::new(),
                None,
            )
        };
        let preset = HeadphonePreset {
            id,
            name,
            form_factor: self.hp_form_factor.clone(),
            preamp_db,
            bands,
            dual_channel_peq,
            bands_right,
            source_label,
            safe_volume_limit_percent: self
                .hp_safe_cap_enabled
                .then_some(self.hp_safe_cap_percent.clamp(20, 100)),
            recommended_gain_mode: self.hp_recommended_gain,
        };
        self.profile_io_busy = true;
        cx.notify();
        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { state.save_headphone(preset) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.profile_io_busy = false;
                match res {
                    Ok(list) => {
                        this.headphones = list;
                        this.close_modal(cx);
                        this.enforce_safe_volume_limit(cx);
                        this.state.events.emit(CoreEvent::TrayMenuChanged);
                        this.notify(t(this.lang(), "toastHpSaved"), false, cx);
                    }
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn delete_headphone_preset(&mut self, id: String, cx: &mut Context<Self>) {
        if self.profile_io_busy {
            return;
        }
        self.profile_io_busy = true;
        cx.notify();
        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let target = id.clone();
            let res = cx
                .background_executor()
                .spawn(async move { state.delete_headphone(&target) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.profile_io_busy = false;
                match res {
                    Ok(list) => {
                        this.headphones = list;
                        this.settings.active_headphone_ids.retain(|_, v| v != &id);
                        this.last_persisted_settings
                            .active_headphone_ids
                            .retain(|_, v| v != &id);
                        this.close_modal(cx);
                        this.state.events.emit(CoreEvent::TrayMenuChanged);
                        this.notify(t(this.lang(), "toastHpDeleted"), false, cx);
                    }
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn apply_headphone_preset(&mut self, headphone_id: String, cx: &mut Context<Self>) {
        let Some(ep_id) = self.selected_endpoint_id.clone() else {
            return;
        };
        self.apply_headphone_preset_for_endpoint(headphone_id, ep_id, cx);
    }

    pub fn apply_headphone_preset_for_endpoint(
        &mut self,
        headphone_id: String,
        ep_id: String,
        cx: &mut Context<Self>,
    ) {
        if self.profile_applying || self.busy || self.peq_saving || self.profile_io_busy {
            return;
        }
        if self.selected_endpoint_id.as_deref() == Some(ep_id.as_str())
            && (self.is_peq_dirty() || self.solo_band_idx.is_some())
        {
            self.notify(t(self.lang(), "confirmApplyProfilePeqTitle"), true, cx);
            return;
        }
        let hp_name = self
            .headphones
            .iter()
            .find(|h| h.id == headphone_id)
            .map(|h| h.name.clone())
            .unwrap_or_default();
        self.profiles_menu_open = false;
        self.peq_ram.invalidate(&ep_id, Some(&self.state));
        self.hw_queue.invalidate(&ep_id);
        self.volume_queue.invalidate(&ep_id);
        self.profile_applying = true;
        cx.notify();

        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let hid = headphone_id.clone();
            let target_ep = ep_id.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    let r = state.apply_headphone_internal(&hid, &target_ep)?;
                    state.events.emit(CoreEvent::TrayMenuChanged);
                    Ok::<_, String>(r)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.profile_applying = false;
                match res {
                    Ok(r) => {
                        this.settings.active_headphone_ids.insert(
                            r.device.device_key.clone(),
                            headphone_id.clone(),
                        );
                        this.last_persisted_settings
                            .active_headphone_ids
                            .insert(r.device.device_key.clone(), headphone_id);
                        this.active_profile_id = None;
                        this.sync_from_core();
                        if this.selected_endpoint_id.as_deref() == Some(ep_id.as_str()) {
                            if let Some(hw) = r.device.hardware {
                                this.reset_peq_session_for_hw(Some(hw));
                            }
                            this.share_curve_label = Some(hp_name.clone());
                        }
                        if r.refitted {
                            let n = this
                                .draft_hw
                                .as_ref()
                                .map(|h| h.bands.len())
                                .unwrap_or(0);
                            let msg = t_fmt(
                                this.lang(),
                                "toastAutoEqRefitted",
                                &[
                                    ("{name}", &hp_name),
                                    ("{bands}", &n.to_string()),
                                    ("{rmse}", &format!("{:.2}", r.refit_rmse_db.unwrap_or(0.0))),
                                ],
                            );
                            this.notify(msg, false, cx);
                        } else {
                            let msg = t_fmt(
                                this.lang(),
                                "toastHpApplied",
                                &[("{name}", &hp_name)],
                            );
                            this.notify(msg, false, cx);
                        }
                    }
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_device_inspector_modal(&mut self, cx: &mut Context<Self>) {
        self.custom_db_status = device_db::custom_device_db_status();
        self.open_modal(ActiveModal::DeviceInspector, cx);
        self.run_device_inspector(cx);
    }

    pub fn run_device_inspector(&mut self, cx: &mut Context<Self>) {
        if self.inspector_busy {
            return;
        }
        self.inspector_busy = true;
        cx.notify();
        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let reports = diagnostics::inspect_connected_devices(&state);
                let _ = tx.send(reports);
            });
            let reports = loop {
                match rx.try_recv() {
                    Ok(r) => break r,
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(30))
                            .await;
                    }
                    Err(_) => break Vec::new(),
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.inspector_busy = false;
                this.inspector_reports = reports;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn reload_custom_device_db(&mut self, cx: &mut Context<Self>) {
        if self.custom_db_reloading {
            return;
        }
        self.custom_db_reloading = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let status = cx
                .background_executor()
                .spawn(async move { device_db::reload_custom_device_db() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.custom_db_reloading = false;
                this.custom_db_status = status;
                if let Some(ref err) = this.custom_db_status.error {
                    this.notify(err.clone(), true, cx);
                } else {
                    let msg = t_fmt(
                        this.lang(),
                        "toastCustomDbReloaded",
                        &[("{count}", &this.custom_db_status.loaded_count.to_string())],
                    );
                    this.notify(msg, false, cx);
                    this.refresh_devices_silent(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_hardware_verify_modal(&mut self, endpoint_id: String, cx: &mut Context<Self>) {
        self.verify_report = None;
        self.verify_error = None;
        self.verify_manual_gain = false;
        self.verify_manual_filter = false;
        self.verify_manual_peq = false;
        self.verify_manual_led = false;
        self.open_modal(
            ActiveModal::HardwareVerify {
                endpoint_id: endpoint_id.clone(),
            },
            cx,
        );
        self.run_hardware_verify(endpoint_id, cx);
    }

    pub fn run_hardware_verify(&mut self, endpoint_id: String, cx: &mut Context<Self>) {
        self.verify_seq = self.verify_seq.wrapping_add(1);
        let seq = self.verify_seq;
        self.verify_busy = true;
        self.verify_error = None;
        cx.notify();
        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { diagnostics::run_hardware_verification(&state, &endpoint_id) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.verify_seq != seq {
                    return;
                }
                this.verify_busy = false;
                match res {
                    Ok(report) => {
                        this.verify_error = None;
                        this.verify_report = Some(report);
                    }
                    Err(e) => {
                        this.verify_report = None;
                        this.verify_error = Some(e.clone());
                        this.notify(e, true, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn delete_profile(&mut self, id: String, cx: &mut Context<Self>) {
        if self.profile_io_busy {
            return;
        }
        self.profile_io_busy = true;
        cx.notify();
        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let target = id.clone();
            let result = cx
                .background_executor()
                .spawn(async move { state.delete_profile(&target) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.profile_io_busy = false;
                match result {
                    Ok(profiles) => {
                        this.profiles = profiles;
                        if this.active_profile_id.as_deref() == Some(id.as_str()) {
                            this.active_profile_id = None;
                        }
                        this.close_modal(cx);
                        this.state.events.emit(CoreEvent::HotkeysConfigChanged);
                        this.state.events.emit(CoreEvent::TrayMenuChanged);
                        this.notify(t(this.lang(), "toastProfileDeleted"), false, cx);
                    }
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn move_profile_priority(&mut self, id: String, delta: isize, cx: &mut Context<Self>) {
        if self.profile_io_busy {
            return;
        }
        self.profile_io_busy = true;
        cx.notify();
        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { state.move_profile(&id, delta) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.profile_io_busy = false;
                match result {
                    Ok(profiles) => {
                        this.profiles = profiles;
                        this.state.events.emit(CoreEvent::TrayMenuChanged);
                    }
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn copy_share_card_png(&mut self, cx: &mut Context<Self>) {
        if self.share_copying {
            return;
        }
        let Some(opts) = self.build_share_card_options(cx) else {
            return;
        };
        self.share_copying = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { share_card::render_share_card_png(&opts) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.share_copying = false;
                match res {
                    Ok(bytes) => {
                        let image = Image::from_bytes(ImageFormat::Png, bytes);
                        cx.write_to_clipboard(ClipboardItem::new_image(&image));
                        this.notify(t(this.lang(), "toastPngCopied"), false, cx);
                    }
                    Err(error) => this.notify(error, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn save_share_card_png(&mut self, cx: &mut Context<Self>) {
        if self.share_card_saving || self.share_rendering {
            return;
        }
        let Some(opts) = self.build_share_card_options(cx) else {
            return;
        };
        let default_name = format!(
            "AudioFlow-{}.png",
            opts.device_name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                })
                .collect::<String>()
        );
        let modal_gen = self.modal_gen();
        let dialog = rfd::FileDialog::new()
            .add_filter("PNG Image", &["png"])
            .set_file_name(&default_name);
        file_dialog::save_file(cx, dialog, move |this, path, cx| {
            this.share_card_saving = true;
            cx.notify();

            cx.spawn(async move |this, cx| {
                let res = cx
                    .background_executor()
                    .spawn(async move {
                        let bytes = share_card::render_share_card_png(&opts)?;
                        storage::write_bytes_atomic(&path, &bytes)
                            .map_err(|e| format!("Failed to write PNG: {e}"))?;
                        Ok::<String, String>(path.display().to_string())
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.share_card_saving = false;
                    match res {
                        Ok(_p) => {
                            this.close_modal_if(
                                modal_gen,
                                |modal| matches!(modal, ActiveModal::ShareCard),
                                cx,
                            );
                            this.notify(t(this.lang(), "toastPngSaved"), false, cx);
                        }
                        Err(e) => this.notify(e, true, cx),
                    }
                    cx.notify();
                });
            })
            .detach();
        });
    }

    pub fn set_update_channel(
        &mut self,
        channel: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings.update_channel == channel
            || self.state.app_updating.load(Ordering::Acquire)
        {
            return;
        }
        self.update_settings_with(
            |settings| settings.update_channel = channel.to_string(),
            window,
            cx,
        );
        self.state
            .update_channel_revision
            .fetch_add(1, Ordering::AcqRel);
        self.latest_update = None;
        if self
            .update_progress
            .as_ref()
            .is_some_and(|p| p.stage == "error")
        {
            self.update_progress = None;
        }
        *lock_unpoison(&self.state.latest_update) = None;
        self.checking_updates = false;
        self.check_updates_now(cx);
    }

    pub fn check_updates_now(&mut self, cx: &mut Context<Self>) {
        if self.checking_updates || self.state.app_updating.load(Ordering::Acquire) {
            return;
        }
        if self
            .update_progress
            .as_ref()
            .is_some_and(|p| p.stage == "error")
        {
            self.update_progress = None;
        }
        self.checking_updates = true;
        self.anim.trigger_refresh_spin("updates");
        self.notify(t(self.lang(), "aboutCheckingUpdate"), false, cx);

        let state = Arc::clone(&self.state);
        let channel = self.settings.update_channel.clone();
        let channel_revision = state.update_channel_revision.fetch_add(1, Ordering::AcqRel) + 1;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = updater::check_for_updates(audioflow_core::APP_VERSION, &channel);
            let _ = tx.send(result);
        });
        cx.spawn(async move |this, cx| {
            let deadline = std::time::Instant::now() + Duration::from_secs(18);
            let res = loop {
                match rx.try_recv() {
                    Ok(result) => break result,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        break Err("Update check worker terminated unexpectedly".to_string());
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty)
                        if std::time::Instant::now() >= deadline =>
                    {
                        break Err(String::new());
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(50))
                            .await;
                    }
                }
            };
            let _ = this.update(cx, |this, cx| {
                if this.state.update_channel_revision.load(Ordering::Acquire) != channel_revision {
                    return;
                }
                this.checking_updates = false;
                match res {
                    Ok(r) => {
                        let msg = if r.has_update {
                            format!(
                                "{} v{}",
                                t(this.lang(), "aboutUpdateAvailable"),
                                r.latest_version
                            )
                        } else {
                            format!(
                                "{} (v{})",
                                t(this.lang(), "aboutUpToDate"),
                                audioflow_core::APP_VERSION
                            )
                        };
                        *lock_unpoison(&this.state.latest_update) = Some(r.clone());
                        this.latest_update = Some(r);
                        this.notify(msg, false, cx);
                    }
                    Err(e) => {
                        let detail = if e.is_empty() {
                            t(this.lang(), "aboutUpdateTimedOut").to_string()
                        } else {
                            e
                        };
                        this.notify(
                            format!("{}: {detail}", t(this.lang(), "aboutUpdateFailed")),
                            true,
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn cancel_update_download(&mut self, cx: &mut Context<Self>) {
        if let Some(flag) = self.update_cancel.as_ref() {
            flag.store(true, Ordering::Release);
            cx.notify();
        }
    }

    pub fn dismiss_update_progress(&mut self, cx: &mut Context<Self>) {
        if !self.state.app_updating.load(Ordering::Acquire) {
            self.update_progress = None;
            self.update_speed_bps = 0.0;
            self.update_last_sample = None;
            self.update_anim_started = None;
            cx.notify();
        }
    }

    fn finish_update_with_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.state.app_updating.store(false, Ordering::SeqCst);
        self.update_cancel = None;
        self.update_speed_bps = 0.0;
        self.update_last_sample = None;
        self.update_anim_started = None;
        self.update_progress = Some(AppUpdateProgress {
            stage: "error".into(),
            downloaded_bytes: 0,
            total_bytes: 0,
            percent: None,
            message: Some(error.clone()),
        });
        self.notify(error, true, cx);
        cx.notify();
    }

    pub fn download_and_install_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(upd) = self.latest_update.clone() else {
            return;
        };
        let is_portable_zip = audioflow_core::storage::is_portable_mode()
            || upd
                .asset_name
                .as_deref()
                .is_some_and(|name| name.to_ascii_lowercase().ends_with(".zip"));
        if is_portable_zip {
            let target = upd
                .asset_url
                .filter(|u| !u.trim().is_empty())
                .or_else(|| (!upd.release_url.is_empty()).then_some(upd.release_url));
            let Some(target) = target else {
                self.notify(t(self.lang(), "aboutUpdateFailed"), true, cx);
                return;
            };
            if let Err(error) = updater::open_allowed_url(&target) {
                self.notify(error, true, cx);
            }
            return;
        }
        let Some(url) = upd.asset_url else {
            if !upd.release_url.is_empty() {
                if let Err(error) = updater::open_allowed_url(&upd.release_url) {
                    self.notify(error, true, cx);
                }
            } else {
                self.notify(t(self.lang(), "aboutUpdateFailed"), true, cx);
            }
            return;
        };
        if self.is_peq_dirty() {
            self.notify(t(self.lang(), "toastSavePeqBeforeUpdate"), true, cx);
            return;
        }
        if self.state.app_updating.swap(true, Ordering::SeqCst) {
            return;
        }
        crate::persist_window_bounds(&self.state, window, cx);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        self.update_cancel = Some(Arc::clone(&cancel_flag));
        self.update_speed_bps = 0.0;
        self.update_last_sample = None;
        self.update_anim_started = Some(Instant::now());
        self.update_progress = Some(AppUpdateProgress {
            stage: "preparing".into(),
            downloaded_bytes: 0,
            total_bytes: upd.asset_size,
            percent: Some(0),
            message: None,
        });
        cx.notify();
        let state = Arc::clone(&self.state);
        let allow_quit = Arc::clone(&self.allow_quit);
        let sha_url = upd.checksum_url;
        let target_version = upd.latest_version.clone();
        let asset = upd
            .asset_name
            .unwrap_or_else(|| "AudioFlow-setup.exe".into());
        cx.spawn(async move |this, cx| {
            let state_for_task = Arc::clone(&state);
            let cancel_bg = Arc::clone(&cancel_flag);
            let res = cx
                .background_executor()
                .spawn(async move {
                    let emit = |stage: &str, dl: u64, total: u64, msg: Option<String>| {
                        let pct = dl
                            .saturating_mul(100)
                            .checked_div(total)
                            .map(|p| p.min(100) as u8);
                        state_for_task
                            .events
                            .emit(CoreEvent::UpdateProgress(AppUpdateProgress {
                                stage: stage.into(),
                                downloaded_bytes: dl,
                                total_bytes: total,
                                percent: pct,
                                message: msg,
                            }));
                    };
                    let res = (|| -> Result<(updater::UpdateStaging, String), String> {
                        let staging = updater::prepare_update_staging_dir(&asset)?;
                        let dest = staging.installer_path().to_path_buf();
                        let verified = (|| -> Result<String, String> {
                            emit("downloading", 0, upd.asset_size, None);
                            let mut last_emit = std::time::Instant::now()
                                .checked_sub(Duration::from_secs(1))
                                .unwrap_or_else(std::time::Instant::now);
                            let mut last_dl = 0u64;
                            let mut last_total = upd.asset_size;
                            updater::download_update_installer_cancellable(
                                &url,
                                &dest,
                                audioflow_core::APP_VERSION,
                                Some(&cancel_bg),
                                |dl, tot| {
                                    last_dl = dl;
                                    let eff_total = if tot > 0 { tot } else { upd.asset_size };
                                    last_total = eff_total;
                                    if dl == 0
                                        || (eff_total > 0 && dl >= eff_total)
                                        || last_emit.elapsed() >= Duration::from_millis(120)
                                    {
                                        last_emit = std::time::Instant::now();
                                        emit("downloading", dl, eff_total, None);
                                    }
                                },
                            )?;
                            if cancel_bg.load(Ordering::Acquire) {
                                return Err(updater::DOWNLOAD_CANCELED_ERR.to_string());
                            }
                            emit("verifying", last_dl, last_total, None);
                            let verified_sha256 = updater::verify_update_checksum_cancellable(
                                &dest,
                                &asset,
                                sha_url.as_deref(),
                                audioflow_core::APP_VERSION,
                                Some(&cancel_bg),
                            )?;
                            if cancel_bg.load(Ordering::Acquire) {
                                return Err(updater::DOWNLOAD_CANCELED_ERR.to_string());
                            }
                            emit("launching", last_dl, last_total, None);
                            Ok(verified_sha256)
                        })();
                        match verified {
                            Ok(verified_sha256) => Ok((staging, verified_sha256)),
                            Err(error) => {
                                staging.cleanup();
                                Err(error)
                            }
                        }
                    })();
                    if let Err(ref error) = res {
                        if error != updater::DOWNLOAD_CANCELED_ERR {
                            emit("error", 0, 0, Some(error.clone()));
                        }
                    }
                    res
                })
                .await;
            let (staging, verified_sha256) = match res {
                Ok(result) => result,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        if error == updater::DOWNLOAD_CANCELED_ERR {
                            this.state.app_updating.store(false, Ordering::SeqCst);
                            this.update_cancel = None;
                            this.update_speed_bps = 0.0;
                            this.update_last_sample = None;
                            this.update_anim_started = None;
                            this.update_progress = None;
                            this.notify(t(this.lang(), "updateDownloadCanceled"), false, cx);
                            cx.notify();
                        } else {
                            this.finish_update_with_error(error, cx);
                        }
                    });
                    return;
                }
            };

            let save_state = Arc::clone(&state);
            let save_result = cx
                .background_executor()
                .spawn(async move { persist_latest_settings(&save_state) })
                .await;
            if let Err(error) = save_result {
                let staging_dir = staging.dir().to_path_buf();
                cx.background_executor()
                    .spawn(async move { updater::cleanup_staging_dir(&staging_dir) })
                    .detach();
                let _ = this.update(cx, |this, cx| {
                    this.finish_update_with_error(error, cx);
                });
                return;
            }

            let installer_path = staging.installer_path().to_path_buf();
            let staging_dir = staging.dir().to_path_buf();
            let launch_ver = target_version.clone();
            let launch_result = cx
                .background_executor()
                .spawn(async move {
                    updater::launch_self_update_ui(
                        &installer_path,
                        &verified_sha256,
                        &launch_ver,
                        audioflow_core::APP_VERSION,
                    )
                })
                .await;
            match launch_result {
                Ok(()) => {
                    state.events.emit(CoreEvent::QuitRequested);
                    allow_quit.store(true, Ordering::Release);
                    cx.update(|cx| cx.quit());
                }
                Err(error) => {
                    cx.background_executor()
                        .spawn(async move { updater::cleanup_staging_dir(&staging_dir) })
                        .detach();
                    let _ = this.update(cx, |this, cx| {
                        this.finish_update_with_error(error, cx);
                    });
                }
            }
        })
        .detach();
        cx.notify();
    }
}

pub(crate) fn next_numbered_name(prefix: &str, existing: &[&str]) -> String {
    let mut n = 1usize;
    loop {
        let candidate = format!("{prefix}{n}");
        let taken = existing
            .iter()
            .any(|name| name.trim().eq_ignore_ascii_case(candidate.trim()));
        if !taken {
            return candidate;
        }
        n += 1;
    }
}

pub(crate) fn next_numbered_preset_name(prefix: &str, profiles: &[SceneProfile]) -> String {
    let names: Vec<&str> = profiles.iter().map(|p| p.name.as_str()).collect();
    next_numbered_name(prefix, &names)
}

#[cfg(test)]
mod tests {
    use super::next_numbered_preset_name;
    use audioflow_core::model::SceneProfile;

    fn mock_profile(name: &str) -> SceneProfile {
        SceneProfile {
            id: name.to_string(),
            name: name.to_string(),
            device_key: None,
            audio_format: None,
            volume: None,
            hardware: None,
            auto_apply_on_connect: false,
            trigger_processes: Vec::new(),
            trigger_foreground_only: false,
            hotkey: None,
        }
    }

    #[test]
    fn default_preset_name_increments_and_fills_gaps() {
        assert_eq!(next_numbered_preset_name("预设", &[]), "预设1");
        let list = vec![mock_profile("预设1"), mock_profile("预设3")];
        assert_eq!(next_numbered_preset_name("预设", &list), "预设2");
        let full = vec![mock_profile("预设1"), mock_profile("预设2")];
        assert_eq!(next_numbered_preset_name("预设", &full), "预设3");
    }
}
