use super::*;

impl AudioFlowApp {
    pub fn record_peq_history(&mut self) {
        self.peq_wheel_last_edit = None;
        if let Some(hw) = &self.draft_hw {
            self.undo_stack.push(PeqSlotSnapshot {
                bands: hw.bands.clone(),
                dual_channel_peq: hw.dual_channel_peq,
                bands_right: hw.bands_right.clone(),
                global_gain_db: hw.global_gain_db,
            });
            if self.undo_stack.len() > 60 {
                self.undo_stack.remove(0);
            }
            self.redo_stack.clear();
        }
    }

    pub fn is_peq_locked(&self) -> bool {
        self.active_device()
            .and_then(|d| d.capabilities.as_ref())
            .is_some_and(|c| c.has_peq_toggle)
            && self.draft_hw.as_ref().is_some_and(|h| !h.peq_enabled)
    }

    pub fn peq_edit_busy(&self) -> bool {
        self.is_peq_locked()
            || self.peq_saving
            || self.switching_slot
            || self.peq_toggling_enabled
            || self.hw_saving
    }

    pub fn update_peq_bands(
        &mut self,
        next_bands: Vec<PeqBand>,
        explicit_gain: Option<f32>,
        push_history: bool,
        cx: &mut Context<Self>,
    ) {
        if self.is_peq_locked()
            || self.peq_saving
            || self.switching_slot
            || self.peq_toggling_enabled
        {
            return;
        }
        let caps = self.active_device().and_then(|d| d.capabilities.clone());
        let mut next_bands = next_bands;
        if let Some(caps) = caps.as_ref() {
            for (idx, band) in next_bands.iter_mut().enumerate() {
                caps.normalize_band_limits(idx, band);
            }
        }
        let sample_rate = self.active_sample_rate();
        if push_history {
            self.record_peq_history();
        }
        let edit_right = self.peq_channel_edit == PeqChannelEdit::Right;
        let Some(draft) = self.draft_hw.as_mut() else {
            return;
        };
        if draft.dual_channel_peq && edit_right {
            draft.bands_right = next_bands;
        } else {
            draft.bands = next_bands;
        }
        let mut next_gain = explicit_gain.unwrap_or(draft.global_gain_db);
        if self.auto_preamp && explicit_gain.is_none() {
            let shelf_slope = caps.as_ref().is_some_and(|c| c.uses_shelf_slope());
            let mut max_pos =
                compute_combined_curve_at(&draft.bands, sample_rate, shelf_slope).max_positive_db;
            if draft.dual_channel_peq && !draft.bands_right.is_empty() {
                max_pos = max_pos.max(
                    compute_combined_curve_at(&draft.bands_right, sample_rate, shelf_slope)
                        .max_positive_db,
                );
            }
            next_gain = recommended_preamp_db(max_pos, caps.as_ref());
        } else {
            next_gain = clamp_global_gain_db(next_gain, caps.as_ref());
        }
        draft.global_gain_db = next_gain;
        self.active_profile_id = None;
        self.schedule_live_ram_preview(cx);
        cx.notify();
    }

    pub fn set_peq_channel_edit(&mut self, mode: PeqChannelEdit, cx: &mut Context<Self>) {
        if self.peq_edit_busy() {
            return;
        }
        let supports_dual = self
            .active_device()
            .and_then(|d| d.capabilities.as_ref())
            .is_some_and(|c| c.supports_dual_channel_peq());
        if !supports_dual {
            return;
        }
        self.solo_band_idx = None;
        self.peq_wheel_last_edit = None;
        let prev_mode = self.peq_channel_edit;
        if prev_mode == mode {
            return;
        }
        self.record_peq_history();
        let Some(draft) = self.draft_hw.as_mut() else {
            return;
        };
        match mode {
            PeqChannelEdit::Linked => {
                if prev_mode == PeqChannelEdit::Right && !draft.bands_right.is_empty() {
                    draft.bands = draft.bands_right.clone();
                }
                draft.dual_channel_peq = false;
                draft.bands_right.clear();
            }
            PeqChannelEdit::Left | PeqChannelEdit::Right => {
                if !draft.dual_channel_peq {
                    draft.bands_right = draft.bands.clone();
                    draft.dual_channel_peq = true;
                } else if draft.bands_right.is_empty() {
                    draft.bands_right = draft.bands.clone();
                }
            }
        }
        self.peq_channel_edit = mode;
        self.active_profile_id = None;
        self.schedule_live_ram_preview(cx);
        cx.notify();
    }

    pub fn copy_dual_channel_bands(&mut self, left_to_right: bool, cx: &mut Context<Self>) {
        if self.peq_edit_busy() {
            return;
        }
        let Some(draft) = self.draft_hw.as_mut() else {
            return;
        };
        if !draft.dual_channel_peq {
            return;
        }
        self.record_peq_history();
        if let Some(draft) = self.draft_hw.as_mut() {
            if left_to_right {
                draft.bands_right = draft.bands.clone();
            } else if !draft.bands_right.is_empty() {
                draft.bands = draft.bands_right.clone();
            }
        }
        self.active_profile_id = None;
        self.schedule_live_ram_preview(cx);
        self.notify(
            t(
                self.lang(),
                if left_to_right {
                    "toastCopiedLeftToRight"
                } else {
                    "toastCopiedRightToLeft"
                },
            ),
            false,
            cx,
        );
        cx.notify();
    }

    pub fn toggle_band_solo(&mut self, idx: usize, cx: &mut Context<Self>) {
        if self.peq_edit_busy() {
            return;
        }
        if self.solo_band_idx == Some(idx) {
            self.solo_band_idx = None;
        } else {
            self.solo_band_idx = Some(idx);
            self.selected_band_idx = idx;
        }
        self.schedule_live_ram_preview(cx);
        cx.notify();
    }

    pub fn update_global_gain(&mut self, gain_db: f32, cx: &mut Context<Self>) {
        if self.is_peq_locked()
            || self.peq_saving
            || self.switching_slot
            || self.peq_toggling_enabled
        {
            return;
        }
        let caps = self.active_device().and_then(|d| d.capabilities.clone());
        let clamped = clamp_global_gain_db(gain_db, caps.as_ref());
        if let Some(draft) = self.draft_hw.as_mut() {
            draft.global_gain_db = clamped;
        }
        self.active_profile_id = None;
        self.schedule_live_ram_preview(cx);
        cx.notify();
    }

    pub fn add_soft_eq_band(&mut self, cx: &mut Context<Self>) {
        let supports_custom_bands = self
            .active_device()
            .and_then(|device| device.capabilities.as_ref())
            .is_some_and(|caps| caps.uses_soft_eq_peq());
        if !supports_custom_bands
            || self.is_peq_locked()
            || self.peq_saving
            || self.switching_slot
            || self.peq_toggling_enabled
        {
            return;
        }
        let Some(mut bands) = self.active_peq_bands_cloned() else {
            return;
        };
        let Some(index) = audioflow_core::soft_eq::append_soft_eq_band(&mut bands) else {
            return;
        };
        self.selected_band_idx = index;
        self.solo_band_idx = None;
        self.band_type_menu_idx = None;
        self.editing_band_cell = None;
        self.update_peq_bands(bands, None, true, cx);
    }

    pub fn remove_soft_eq_band(&mut self, index: usize, cx: &mut Context<Self>) {
        let supports_custom_bands = self
            .active_device()
            .and_then(|device| device.capabilities.as_ref())
            .is_some_and(|caps| caps.uses_soft_eq_peq());
        if !supports_custom_bands
            || self.is_peq_locked()
            || self.peq_saving
            || self.switching_slot
            || self.peq_toggling_enabled
        {
            return;
        }
        let Some(mut bands) = self.active_peq_bands_cloned() else {
            return;
        };
        if !audioflow_core::soft_eq::remove_soft_eq_band(&mut bands, index) {
            return;
        }
        let len = bands.len();
        let remap_surviving = |current: usize| {
            if current == index {
                None
            } else if current > index {
                Some(current - 1)
            } else {
                Some(current)
            }
        };
        self.selected_band_idx =
            remap_surviving(self.selected_band_idx).unwrap_or(index.min(len - 1));
        self.solo_band_idx = self.solo_band_idx.and_then(remap_surviving);
        self.band_type_menu_idx = self.band_type_menu_idx.and_then(remap_surviving);
        self.band_node_context_menu = self
            .band_node_context_menu
            .and_then(|(band_index, x, y)| remap_surviving(band_index).map(|next| (next, x, y)));
        self.rendered_band_node_context_menu = self
            .rendered_band_node_context_menu
            .and_then(|(band_index, x, y)| remap_surviving(band_index).map(|next| (next, x, y)));
        if self.band_node_context_menu.is_none()
            && matches!(self.rendered_popover, Some(PopoverSlot::BandNodeContext(_)))
        {
            self.rendered_popover = None;
        }
        self.editing_band_cell = self
            .editing_band_cell
            .and_then(|(band_index, field)| remap_surviving(band_index).map(|next| (next, field)));
        self.update_peq_bands(bands, None, true, cx);
    }

    pub fn toggle_auto_preamp(&mut self, next_auto: bool, cx: &mut Context<Self>) {
        self.auto_preamp = next_auto;
        if next_auto {
            let caps = self.active_device().and_then(|d| d.capabilities.clone());
            let sample_rate = self.active_sample_rate();
            let shelf_slope = caps.as_ref().is_some_and(|c| c.uses_shelf_slope());
            if let Some(draft) = self.draft_hw.as_mut() {
                let mut max_pos = compute_combined_curve_at(&draft.bands, sample_rate, shelf_slope)
                    .max_positive_db;
                if draft.dual_channel_peq && !draft.bands_right.is_empty() {
                    max_pos = max_pos.max(
                        compute_combined_curve_at(&draft.bands_right, sample_rate, shelf_slope)
                            .max_positive_db,
                    );
                }
                let rec = recommended_preamp_db(max_pos, caps.as_ref());
                if (rec - draft.global_gain_db).abs() > 0.01 {
                    self.record_peq_history();
                    if let Some(d) = self.draft_hw.as_mut() {
                        d.global_gain_db = rec;
                    }
                    self.schedule_live_ram_preview(cx);
                }
            }
        }
        cx.notify();
    }

    pub fn schedule_live_ram_preview(&mut self, cx: &mut Context<Self>) {
        let _ = self.is_peq_dirty();
        if !self.settings.peq_live_ram_preview {
            return;
        }
        let Some(dev) = self.active_device().cloned() else {
            return;
        };
        let Some(caps) = dev.capabilities.as_ref() else {
            return;
        };
        if !caps.can_live_preview_peq() {
            return;
        }
        let Some(draft) = self.draft_hw.clone() else {
            return;
        };
        let comp = self.loudness_comp_db();
        let effective_gain = clamp_global_gain_db(draft.global_gain_db + comp, Some(caps));
        let ep_id = dev.endpoint_id.clone();
        let instant_commit = caps.instant_commit;
        let solo_idx = self.solo_band_idx;
        let apply_solo = |src: &[PeqBand], only_idx: usize| -> Vec<PeqBand> {
            src.iter()
                .enumerate()
                .map(|(i, b)| PeqBand {
                    enabled: i == only_idx,
                    ..b.clone()
                })
                .collect()
        };
        let (send_left, send_right) = if draft.dual_channel_peq && !draft.bands_right.is_empty() {
            match (solo_idx, self.peq_channel_edit) {
                (Some(s), PeqChannelEdit::Right) => (
                    draft
                        .bands
                        .iter()
                        .map(|b| PeqBand {
                            enabled: false,
                            ..b.clone()
                        })
                        .collect(),
                    Some(apply_solo(&draft.bands_right, s)),
                ),
                (Some(s), _) => (
                    apply_solo(&draft.bands, s),
                    Some(
                        draft
                            .bands_right
                            .iter()
                            .map(|b| PeqBand {
                                enabled: false,
                                ..b.clone()
                            })
                            .collect(),
                    ),
                ),
                (None, _) => (draft.bands.clone(), Some(draft.bands_right.clone())),
            }
        } else if let Some(s) = solo_idx {
            (apply_solo(&draft.bands, s), None)
        } else {
            (draft.bands.clone(), None)
        };
        let (_, _, spawn_worker) = self.peq_ram.schedule(
            &ep_id,
            effective_gain,
            send_left,
            send_right,
            instant_commit,
            solo_idx.is_some(),
        );
        if !spawn_worker {
            return;
        }

        let coord = Arc::clone(&self.peq_ram);
        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            loop {
                if !coord.has_queued_for(&ep_id) {
                    if !coord.keep_worker_alive(&ep_id) {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(1))
                        .await;
                    continue;
                }
                // Debounce BEFORE taking so newer edits coalesce and invalidations cancel cleanly.
                cx.background_executor().timer(PEQ_RAM_DEBOUNCE).await;
                let Some(next) = coord.try_take_next(&ep_id) else {
                    if !coord.keep_worker_alive(&ep_id) {
                        break;
                    }
                    continue;
                };
                let st = Arc::clone(&state);
                let ep = next.endpoint_id.clone();
                let gain = next.global_gain_db;
                let bands = next.bands.clone();
                let bands_right = next.bands_right.clone();
                let gen = next.generation;
                let commit_now = next.instant_commit && !next.is_solo_preview;
                let res = cx
                    .background_executor()
                    .spawn(async move {
                        st.apply_peq_ram_dual(
                            &ep,
                            gain,
                            &bands,
                            bands_right.as_deref(),
                            Some(gen),
                            commit_now,
                        )
                    })
                    .await;
                let (still_current, _) = coord.finish(&ep_id, gen, next.epoch);
                let _ = this.update(cx, |this, cx| {
                    match res {
                        Ok(true) if still_current && commit_now => {
                            let raw_gain = this
                                .draft_hw
                                .as_ref()
                                .map(|d| d.global_gain_db)
                                .unwrap_or(next.global_gain_db);
                            if let Some(c) = this.committed_hw.as_mut() {
                                c.global_gain_db = raw_gain;
                                c.bands = next.bands.clone();
                                c.dual_channel_peq = next.bands_right.is_some();
                                c.bands_right = next.bands_right.clone().unwrap_or_default();
                            }
                            // Keep the shared dirty atomic in sync with the new
                            // committed baseline so sync_from_core cannot roll back.
                            let _ = this.is_peq_dirty();
                        }
                        Err(e) if still_current => this.notify(e, true, cx),
                        _ => {}
                    }
                    cx.notify();
                });
                if !coord.keep_worker_alive(&ep_id) {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn start_band_cell_edit(
        &mut self,
        idx: usize,
        field: BandCellField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(prev) = self.editing_band_cell {
            if prev == (idx, field) {
                return;
            }
            self.commit_band_cell_edit(false, window, cx);
        }
        let Some(band) = self
            .draft_hw
            .as_ref()
            .and_then(|h| self.active_peq_bands(h).get(idx))
        else {
            return;
        };
        let initial = match field {
            BandCellField::Freq => format!("{}", band.freq.round() as u32),
            BandCellField::Gain => {
                if band.gain.abs() < 0.005 {
                    "0".to_string()
                } else {
                    format!("{:.2}", band.gain)
                }
            }
            BandCellField::Q => format!("{:.2}", band.q),
        };
        self.selected_band_idx = idx;
        self.editing_band_cell = Some((idx, field));
        self.band_cell_input.update(cx, |s, cx| {
            s.set_value(initial, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    pub fn commit_band_cell_edit(
        &mut self,
        from_enter: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((idx, field)) = self.editing_band_cell else {
            return;
        };
        let raw = self
            .band_cell_input
            .read(cx)
            .value()
            .trim()
            .replace(',', ".");
        let parsed = match raw.parse::<f32>() {
            Ok(parsed) if parsed.is_finite() => parsed,
            _ => {
                self.reject_band_cell_value(
                    t(self.lang(), "peqInvalidNumber").to_string(),
                    from_enter,
                    window,
                    cx,
                );
                return;
            }
        };
        let Some(caps) = self.active_device().and_then(|d| d.capabilities.clone()) else {
            self.editing_band_cell = None;
            cx.notify();
            return;
        };
        let Some(mut next) = self.active_peq_bands_cloned() else {
            self.editing_band_cell = None;
            cx.notify();
            return;
        };
        let Some(band) = next.get_mut(idx) else {
            self.editing_band_cell = None;
            cx.notify();
            return;
        };
        let (q_min, q_max) = caps.q_range_for_band_filter(idx, band.filter_type);
        let editable_gain = !matches!(band.filter_type, FilterType::LP | FilterType::HP);
        let (minimum, maximum) = match field {
            BandCellField::Freq => caps.freq_range_for_band(idx),
            BandCellField::Gain if editable_gain => (caps.peq_gain_min, caps.peq_gain_max),
            BandCellField::Gain => (parsed, parsed),
            BandCellField::Q => (q_min, q_max),
        };
        if parsed < minimum || parsed > maximum {
            let reason = t_fmt(
                self.lang(),
                "peqValueRange",
                &[
                    ("{min}", &format!("{minimum:.2}")),
                    ("{max}", &format!("{maximum:.2}")),
                ],
            );
            self.reject_band_cell_value(reason, from_enter, window, cx);
            return;
        }
        match field {
            BandCellField::Freq => {
                band.freq = parsed.round().clamp(minimum, maximum);
            }
            BandCellField::Gain => {
                if !matches!(band.filter_type, FilterType::LP | FilterType::HP) {
                    band.enabled = true;
                    band.gain = ((parsed * 100.0).round() / 100.0)
                        .clamp(caps.peq_gain_min, caps.peq_gain_max);
                }
            }
            BandCellField::Q => {
                band.q = ((parsed * 100.0).round() / 100.0).clamp(q_min, q_max);
            }
        }
        self.editing_band_cell = None;
        self.update_peq_bands(next, None, true, cx);
        if from_enter {
            self.root_focus.focus(window, cx);
        }
    }

    fn reject_band_cell_value(
        &mut self,
        reason: String,
        from_enter: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if from_enter {
            self.band_cell_input.update(cx, |s, cx| s.focus(window, cx));
        } else {
            self.editing_band_cell = None;
        }
        self.notify(reason, true, cx);
        cx.notify();
    }

    pub fn cancel_band_cell_edit(&mut self, cx: &mut Context<Self>) {
        if self.editing_band_cell.take().is_some() {
            self.root_focus_pending = true;
            cx.notify();
        }
    }

    pub fn save_peq_flash(&mut self, cx: &mut Context<Self>) {
        if self.peq_saving || self.switching_slot || self.peq_toggling_enabled {
            return;
        }
        if !self.is_peq_dirty() {
            return;
        }
        let Some(dev) = self.active_device().cloned() else {
            return;
        };
        if dev.capabilities.as_ref().is_some_and(|c| c.write_only) {
            self.open_modal(ActiveModal::ConfirmWriteOnlyCommit, cx);
            return;
        }
        self.commit_peq_flash_confirmed(cx);
    }

    pub fn commit_peq_flash_confirmed(&mut self, cx: &mut Context<Self>) {
        if self.peq_saving || self.switching_slot || self.peq_toggling_enabled {
            return;
        }
        let Some(dev) = self.active_device().cloned() else {
            return;
        };
        let Some(draft) = self.draft_hw.clone() else {
            return;
        };
        self.solo_band_idx = None;
        let is_soft_eq = dev.is_software_eq();
        let saved_snapshot = draft.clone();
        let saved_endpoint_id = dev.endpoint_id.clone();
        self.peq_ram.invalidate(&dev.endpoint_id, Some(&self.state));
        self.peq_saving = true;
        cx.notify();

        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let ep = dev.endpoint_id.clone();
            let gain = draft.global_gain_db;
            let bands = draft.bands.clone();
            let bands_right = if draft.dual_channel_peq && !draft.bands_right.is_empty() {
                Some(draft.bands_right.clone())
            } else {
                None
            };
            let enabled = draft.peq_enabled;
            let res = cx
                .background_executor()
                .spawn(async move {
                    state.commit_peq_flash_dual(&ep, enabled, gain, bands, bands_right)?;
                    state.events.emit(CoreEvent::TrayMenuChanged);
                    Ok::<(), String>(())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.peq_saving = false;
                let mut restore_after_failed_save = false;
                if res.is_err() {
                    this.quit_after_peq_save = false;
                    this.apply_profile_after_peq_save = None;
                    restore_after_failed_save = std::mem::take(&mut this.restore_ram_after_save);
                } else {
                    this.restore_ram_after_save = false;
                }
                match res {
                    Ok(()) => {
                        if this.selected_endpoint_id.as_deref() == Some(saved_endpoint_id.as_str())
                        {
                            this.committed_hw = Some(saved_snapshot);
                        }
                        this.sync_from_core();
                        this.peq_saved_until =
                            Some(std::time::Instant::now() + Duration::from_secs(3));
                        let toast_key = if is_soft_eq {
                            "toastSoftEqSaved"
                        } else {
                            "toastSavedFlash"
                        };
                        this.notify(t(this.lang(), toast_key), false, cx);
                        if std::mem::take(&mut this.quit_after_peq_save) {
                            this.finalize_quit(cx);
                        } else if let Some((profile_id, device_key)) =
                            this.apply_profile_after_peq_save.take()
                        {
                            this.apply_profile_now(profile_id, device_key, cx);
                        } else if let Some((profile_id, device_key)) =
                            this.profile_after_ram_restore.take()
                        {
                            this.apply_profile_now(profile_id, device_key, cx);
                        }
                    }
                    Err(e) => this.notify(e, true, cx),
                }
                if restore_after_failed_save {
                    this.restore_committed_ram(false, cx);
                }
                cx.notify();
            });
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = this.update(cx, |this, cx| {
                if this
                    .peq_saved_until
                    .is_some_and(|u| std::time::Instant::now() >= u)
                {
                    this.peq_saved_until = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn quit_has_inflight_work(&self) -> bool {
        self.busy
            || self.data_operation_busy
            || self.format_saving
            || self.default_device_saving
            || self.profile_applying
            || self.profile_io_busy
            || self.libusb0_busy
            || self.hw_saving
            || self.peq_saving
            || self.switching_slot
            || self.peq_toggling_enabled
            || self.share_card_saving
            || self.autoeq_applying_path.is_some()
            || self.autoeq_pasting
            || self.soft_dsp_pending.is_some()
            || self.soft_dsp_timer_active
            || self.pending_profile_apply.is_some()
            || self.state.soft_eq_installing.load(Ordering::Acquire)
            || self.state.soft_eq_activating.load(Ordering::Acquire)
            || self.hw_queue.has_pending()
            || self.peq_ram.has_pending()
            || self.volume_queue.has_pending()
    }

    /// Keeps the app alive while any hardware, Flash, profile, or persistence
    /// task is still in flight. The poll re-checks UI flags and shared core
    /// atomics so every async completion path drains without adding ad-hoc
    /// callbacks to each worker.
    fn start_quit_drain_poll(&mut self, cx: &mut Context<Self>) {
        if self.quit_drain_poll_active {
            return;
        }
        self.quit_drain_poll_active = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let keep_waiting = this
                .update(cx, |this, cx| {
                    if !this.quit_pending {
                        this.quit_drain_poll_active = false;
                        return false;
                    }
                    if this.quit_has_inflight_work() {
                        return true;
                    }
                    this.quit_drain_poll_active = false;
                    this.quit_pending = false;
                    this.request_quit(cx);
                    false
                })
                .unwrap_or(false);
            if !keep_waiting {
                break;
            }
        })
        .detach();
    }

    pub fn request_quit(&mut self, cx: &mut Context<Self>) {
        if self.is_peq_dirty() || self.solo_band_idx.is_some() || self.quit_after_peq_save {
            self.reveal_window_pending = true;
            self.open_modal(ActiveModal::ConfirmQuitUnsavedPeq, cx);
            return;
        }
        self.finalize_quit(cx);
    }

    pub fn finalize_quit(&mut self, cx: &mut Context<Self>) {
        if self.quit_has_inflight_work() {
            self.quit_pending = true;
            self.start_quit_drain_poll(cx);
            return;
        }
        if self.state.settings_saved_revision.load(Ordering::Acquire)
            >= self.state.settings_revision.load(Ordering::Acquire)
        {
            self.quit_pending = false;
            self.allow_quit.store(true, Ordering::Release);
            cx.quit();
            return;
        }
        if self.quit_flushing_settings {
            return;
        }
        self.quit_flushing_settings = true;
        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { persist_latest_settings(&state) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.quit_flushing_settings = false;
                match result {
                    Ok(_) => this.finalize_quit(cx),
                    Err(error) => {
                        this.quit_pending = false;
                        this.notify(error, true, cx);
                    }
                }
            });
        })
        .detach();
    }

    pub fn save_peq_and_quit(&mut self, cx: &mut Context<Self>) {
        self.quit_after_peq_save = true;
        if self.peq_saving {
            return;
        }
        self.commit_peq_flash_confirmed(cx);
    }

    pub fn discard_peq_and_quit(&mut self, cx: &mut Context<Self>) {
        self.restore_committed_ram(true, cx);
    }

    pub fn save_peq_and_apply_profile(
        &mut self,
        profile_id: String,
        device_key: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.apply_profile_after_peq_save = Some((profile_id, device_key));
        if self.peq_saving {
            return;
        }
        self.commit_peq_flash_confirmed(cx);
    }

    pub fn discard_peq_and_apply_profile(
        &mut self,
        profile_id: String,
        device_key: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.profile_after_ram_restore = Some((profile_id, device_key));
        self.restore_committed_ram(false, cx);
    }

    pub fn set_peq_live_preview(
        &mut self,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_settings_with(
            |settings| settings.peq_live_ram_preview = enabled,
            window,
            cx,
        );
        if !enabled && (self.is_peq_dirty() || self.solo_band_idx.is_some()) {
            self.solo_band_idx = None;
            self.restore_committed_ram(false, cx);
        }
    }

    fn restore_committed_ram(&mut self, quit_after: bool, cx: &mut Context<Self>) {
        if self.peq_saving {
            if quit_after {
                self.quit_after_peq_save = true;
            } else {
                self.restore_ram_after_save = true;
            }
            return;
        }
        let Some(device) = self.active_device().cloned() else {
            if quit_after {
                self.finalize_quit(cx);
            } else if let Some((profile_id, device_key)) = self.profile_after_ram_restore.take() {
                self.apply_profile_now(profile_id, device_key, cx);
            }
            return;
        };
        let Some(committed) = self.committed_hw.clone() else {
            if quit_after {
                self.finalize_quit(cx);
            } else if let Some((profile_id, device_key)) = self.profile_after_ram_restore.take() {
                self.apply_profile_now(profile_id, device_key, cx);
            }
            return;
        };
        self.peq_ram
            .invalidate(&device.endpoint_id, Some(&self.state));
        self.peq_saving = true;
        cx.notify();

        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let endpoint_id = device.endpoint_id;
            let gain = committed.global_gain_db;
            let bands = committed.bands.clone();
            let bands_right = (committed.dual_channel_peq && !committed.bands_right.is_empty())
                .then(|| committed.bands_right.clone());
            let res = cx
                .background_executor()
                .spawn(async move {
                    state.apply_peq_ram_dual(
                        &endpoint_id,
                        gain,
                        &bands,
                        bands_right.as_deref(),
                        None,
                        true,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.peq_saving = false;
                match res {
                    Ok(_) => {
                        if quit_after {
                            this.finalize_quit(cx);
                        } else if let Some((profile_id, device_key)) =
                            this.profile_after_ram_restore.take()
                        {
                            this.apply_profile_now(profile_id, device_key, cx);
                        }
                    }
                    Err(error) => {
                        this.quit_after_peq_save = false;
                        this.profile_after_ram_restore = None;
                        this.notify(error, true, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn toggle_peq_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.peq_saving || self.switching_slot || self.peq_toggling_enabled {
            return;
        }
        let Some(ep_id) = self.selected_endpoint_id.clone() else {
            return;
        };
        let previous_enabled = self
            .active_device()
            .and_then(|device| device.hardware.as_ref())
            .map(|hardware| hardware.peq_enabled)
            .unwrap_or(!enabled);
        let was_dirty = self.is_peq_dirty();
        let had_solo = self.solo_band_idx.is_some();
        let restore_hw_ram = !enabled
            && (was_dirty || had_solo)
            && self
                .active_device()
                .and_then(|d| d.capabilities.as_ref())
                .is_some_and(|c| c.can_live_preview_peq() && !c.uses_soft_eq_peq());

        self.peq_ram.invalidate(&ep_id, Some(&self.state));

        let rollback_session = if !enabled && (was_dirty || had_solo) {
            Some((
                self.draft_hw.clone(),
                self.undo_stack.clone(),
                self.redo_stack.clone(),
                self.ab_slot,
                self.ab_other.clone(),
                self.peq_channel_edit,
                self.solo_band_idx,
            ))
        } else {
            None
        };

        let mut restore_ram_payload: Option<(f32, Vec<PeqBand>, Option<Vec<PeqBand>>)> = None;
        if !enabled {
            self.test_tone.stop();
            self.test_tone_open = false;
            self.solo_band_idx = None;
            self.editing_band_cell = None;
            self.dragging_band_idx = None;
            if was_dirty || had_solo {
                if let Some(mut committed) = self.committed_hw.clone() {
                    committed.peq_enabled = false;
                    if restore_hw_ram {
                        let right = (committed.dual_channel_peq
                            && !committed.bands_right.is_empty())
                        .then(|| committed.bands_right.clone());
                        restore_ram_payload =
                            Some((committed.global_gain_db, committed.bands.clone(), right));
                    }
                    self.reset_peq_session_for_hw(Some(committed));
                }
            }
        }
        if let Some(d) = self.draft_hw.as_mut() {
            d.peq_enabled = enabled;
        }
        if let Some(c) = self.committed_hw.as_mut() {
            c.peq_enabled = enabled;
        }
        self.peq_toggling_enabled = true;
        cx.notify();

        let state = Arc::clone(&self.state);
        let target_endpoint_id = ep_id.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    if let Some((gain, bands, bands_right)) = restore_ram_payload {
                        state.apply_peq_ram_dual(
                            &ep_id,
                            gain,
                            &bands,
                            bands_right.as_deref(),
                            None,
                            false,
                        )?;
                    }
                    state.set_peq_enabled(&ep_id, enabled)?;
                    state.events.emit(CoreEvent::TrayMenuChanged);
                    Ok::<(), String>(())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.peq_toggling_enabled = false;
                match res {
                    Ok(()) => {
                        this.sync_from_core();
                    }
                    Err(e) => {
                        this.sync_from_core();
                        if this.selected_endpoint_id.as_deref() == Some(target_endpoint_id.as_str())
                        {
                            let actual = this
                                .active_device()
                                .and_then(|device| device.hardware.as_ref())
                                .map(|hardware| hardware.peq_enabled)
                                .unwrap_or(previous_enabled);
                            if let Some((
                                prev_draft,
                                prev_undo,
                                prev_redo,
                                prev_ab_slot,
                                prev_ab_other,
                                prev_ch_edit,
                                prev_solo,
                            )) = rollback_session
                            {
                                this.draft_hw = prev_draft;
                                this.undo_stack = prev_undo;
                                this.redo_stack = prev_redo;
                                this.ab_slot = prev_ab_slot;
                                this.ab_other = prev_ab_other;
                                this.peq_channel_edit = prev_ch_edit;
                                this.solo_band_idx = prev_solo;
                            }
                            if let Some(draft) = this.draft_hw.as_mut() {
                                draft.peq_enabled = actual;
                            }
                            if let Some(committed) = this.committed_hw.as_mut() {
                                committed.peq_enabled = actual;
                            }
                        }
                        this.notify(e, true, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn select_peq_slot(&mut self, slot: u8, cx: &mut Context<Self>) {
        if self.peq_saving || self.switching_slot || self.peq_toggling_enabled {
            return;
        }
        let Some(ep_id) = self.selected_endpoint_id.clone() else {
            return;
        };
        if self
            .draft_hw
            .as_ref()
            .is_some_and(|draft| draft.peq_slot == slot)
        {
            return;
        }
        if self.is_peq_dirty() || self.solo_band_idx.is_some() {
            // Switching resets the draft, undo stack and solo state; make the
            // user save or discard explicitly instead of losing edits silently.
            self.notify(t(self.lang(), "toastSavePeqBeforeSlot"), true, cx);
            return;
        }
        self.peq_ram.invalidate(&ep_id, Some(&self.state));
        self.switching_slot = true;
        cx.notify();

        let state = Arc::clone(&self.state);
        let target_endpoint_id = ep_id.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { state.select_peq_slot(&ep_id, slot) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.switching_slot = false;
                match res {
                    Ok(hw) => {
                        if this.selected_endpoint_id.as_deref() == Some(target_endpoint_id.as_str())
                        {
                            this.reset_peq_session_for_hw(Some(hw));
                            this.active_profile_id = None;
                            this.sync_from_core();
                        }
                        this.notify(t(this.lang(), "toastSlotSwitched"), false, cx);
                    }
                    Err(e) => {
                        if this.selected_endpoint_id.as_deref() == Some(target_endpoint_id.as_str())
                        {
                            this.reset_peq_draft_from_active();
                        }
                        this.notify(e, true, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn sanitize_band_selection_after_history(&mut self) {
        self.solo_band_idx = None;
        self.editing_band_cell = None;
        self.dragging_band_idx = None;
        self.peq_wheel_last_edit = None;
        self.band_type_menu_idx = None;
        self.band_node_context_menu = None;
        self.rendered_band_node_context_menu = None;
        if matches!(self.rendered_popover, Some(PopoverSlot::BandNodeContext(_))) {
            self.rendered_popover = None;
        }
        let len = self
            .draft_hw
            .as_ref()
            .map(|h| self.active_peq_bands(h).len())
            .unwrap_or(0);
        if len == 0 {
            self.selected_band_idx = 0;
        } else if self.selected_band_idx >= len {
            self.selected_band_idx = len - 1;
        }
    }

    pub fn peq_undo(&mut self, cx: &mut Context<Self>) {
        if self.is_peq_locked()
            || self.peq_saving
            || self.switching_slot
            || self.peq_toggling_enabled
        {
            return;
        }
        let Some(prev) = self.undo_stack.pop() else {
            return;
        };
        if let Some(cur) = &self.draft_hw {
            self.redo_stack.push(PeqSlotSnapshot {
                bands: cur.bands.clone(),
                dual_channel_peq: cur.dual_channel_peq,
                bands_right: cur.bands_right.clone(),
                global_gain_db: cur.global_gain_db,
            });
        }
        if let Some(d) = self.draft_hw.as_mut() {
            d.bands = prev.bands;
            d.dual_channel_peq = prev.dual_channel_peq;
            d.bands_right = prev.bands_right;
            d.global_gain_db = prev.global_gain_db;
            if !d.dual_channel_peq {
                self.peq_channel_edit = PeqChannelEdit::Linked;
            } else if self.peq_channel_edit == PeqChannelEdit::Linked {
                self.peq_channel_edit = PeqChannelEdit::Left;
            }
        }
        self.sanitize_band_selection_after_history();
        self.schedule_live_ram_preview(cx);
        cx.notify();
    }

    pub fn peq_redo(&mut self, cx: &mut Context<Self>) {
        if self.is_peq_locked()
            || self.peq_saving
            || self.switching_slot
            || self.peq_toggling_enabled
        {
            return;
        }
        let Some(next) = self.redo_stack.pop() else {
            return;
        };
        if let Some(cur) = &self.draft_hw {
            self.undo_stack.push(PeqSlotSnapshot {
                bands: cur.bands.clone(),
                dual_channel_peq: cur.dual_channel_peq,
                bands_right: cur.bands_right.clone(),
                global_gain_db: cur.global_gain_db,
            });
        }
        if let Some(d) = self.draft_hw.as_mut() {
            d.bands = next.bands;
            d.dual_channel_peq = next.dual_channel_peq;
            d.bands_right = next.bands_right;
            d.global_gain_db = next.global_gain_db;
            if !d.dual_channel_peq {
                self.peq_channel_edit = PeqChannelEdit::Linked;
            } else if self.peq_channel_edit == PeqChannelEdit::Linked {
                self.peq_channel_edit = PeqChannelEdit::Left;
            }
        }
        self.sanitize_band_selection_after_history();
        self.schedule_live_ram_preview(cx);
        cx.notify();
    }

    pub fn apply_builtin_eq_preset(&mut self, preset_id: &str, cx: &mut Context<Self>) {
        if self.is_peq_locked() {
            return;
        }
        let Some(preset) = audioflow_core::eq_presets::find_builtin_eq_preset(preset_id) else {
            return;
        };
        let caps = self.active_device().and_then(|d| d.capabilities.clone());
        let band_count = self
            .draft_hw
            .as_ref()
            .map(|h| self.active_peq_bands(h).len())
            .filter(|&n| n > 0)
            .or_else(|| caps.as_ref().map(|c| c.peq_bands as usize))
            .unwrap_or(10);
        let bands =
            audioflow_core::eq_presets::build_bands_for_device(preset, band_count, caps.as_ref());
        let name = t(self.lang(), preset.name_key);
        self.share_curve_label = Some(name.to_string());
        self.update_peq_bands(bands, None, true, cx);
        self.notify(
            format!("{}: {name}", t(self.lang(), "toastEqPresetApplied")),
            false,
            cx,
        );
    }

    pub fn set_all_peq_bands_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.is_peq_locked() {
            return;
        }
        let Some(mut bands) = self.active_peq_bands_cloned() else {
            return;
        };
        if bands.is_empty() || bands.iter().all(|band| band.enabled == enabled) {
            return;
        }
        for band in &mut bands {
            band.enabled = enabled;
        }
        self.update_peq_bands(bands, None, true, cx);
    }

    pub fn peq_flat(&mut self, cx: &mut Context<Self>) {
        let Some(bands) = self.active_peq_bands_cloned() else {
            return;
        };
        let dual_channel = self.draft_hw.as_ref().is_some_and(|d| d.dual_channel_peq);
        let flat_bands: Vec<PeqBand> = bands
            .into_iter()
            .map(|mut b| {
                b.gain = 0.0;
                b.enabled = false;
                b.filter_type = FilterType::PK;
                b
            })
            .collect();
        // In dual-channel mode, preserve/recalculate shared preamp for the opposite channel.
        let explicit_gain = if dual_channel { None } else { Some(0.0) };
        self.update_peq_bands(flat_bands, explicit_gain, true, cx);
    }

    pub fn peq_revert(&mut self, cx: &mut Context<Self>) {
        if self.is_peq_locked() {
            return;
        }
        let Some(committed) = self.committed_hw.clone() else {
            return;
        };
        self.solo_band_idx = None;
        self.record_peq_history();
        self.peq_channel_edit = if committed.dual_channel_peq {
            PeqChannelEdit::Left
        } else {
            PeqChannelEdit::Linked
        };
        self.draft_hw = Some(committed);
        self.schedule_live_ram_preview(cx);
        self.notify(t(self.lang(), "toastReverted"), false, cx);
        cx.notify();
    }

    pub fn peq_sort_by_freq(&mut self, cx: &mut Context<Self>) {
        // Devices with fixed per-slot filter roles (e.g. RME Bass/Treble slots) are
        // position-bound hardware; reordering them would swap slot semantics.
        if self
            .active_device()
            .and_then(|d| d.capabilities.as_ref())
            .is_some_and(|c| c.band_filter_types.is_some())
        {
            return;
        }
        let Some(mut bands) = self.active_peq_bands_cloned() else {
            return;
        };
        bands.sort_by(|a, b| a.freq.total_cmp(&b.freq));
        for (i, b) in bands.iter_mut().enumerate() {
            b.index = i as u8;
        }
        self.update_peq_bands(bands, None, true, cx);
    }

    pub fn select_ab_slot(&mut self, target: AbSlot, cx: &mut Context<Self>) {
        if self.peq_edit_busy() {
            return;
        }
        if target == self.ab_slot {
            return;
        }
        self.solo_band_idx = None;
        let Some(cur) = self.draft_hw.clone() else {
            return;
        };
        let cur_snap = PeqSlotSnapshot {
            bands: cur.bands.clone(),
            dual_channel_peq: cur.dual_channel_peq,
            bands_right: cur.bands_right.clone(),
            global_gain_db: cur.global_gain_db,
        };
        let next_snap = self.ab_other.take().unwrap_or_else(|| PeqSlotSnapshot {
            bands: cur
                .bands
                .iter()
                .map(|b| PeqBand {
                    gain: 0.0,
                    enabled: false,
                    ..b.clone()
                })
                .collect(),
            dual_channel_peq: cur.dual_channel_peq,
            bands_right: cur
                .bands_right
                .iter()
                .map(|b| PeqBand {
                    gain: 0.0,
                    enabled: false,
                    ..b.clone()
                })
                .collect(),
            global_gain_db: 0.0,
        });
        self.ab_other = Some(cur_snap);
        self.ab_slot = target;
        std::mem::swap(&mut self.undo_stack, &mut self.ab_other_undo);
        std::mem::swap(&mut self.redo_stack, &mut self.ab_other_redo);
        if let Some(d) = self.draft_hw.as_mut() {
            d.bands = next_snap.bands;
            d.dual_channel_peq = next_snap.dual_channel_peq;
            d.bands_right = next_snap.bands_right;
            d.global_gain_db = next_snap.global_gain_db;
            if !d.dual_channel_peq {
                self.peq_channel_edit = PeqChannelEdit::Linked;
            } else if self.peq_channel_edit == PeqChannelEdit::Linked {
                self.peq_channel_edit = PeqChannelEdit::Left;
            }
        }
        self.sanitize_band_selection_after_history();
        self.schedule_live_ram_preview(cx);
        cx.notify();
    }

    pub fn copy_ab_to_other(&mut self, cx: &mut Context<Self>) {
        if self.peq_edit_busy() {
            return;
        }
        if let Some(cur) = &self.draft_hw {
            self.ab_other = Some(PeqSlotSnapshot {
                bands: cur.bands.clone(),
                dual_channel_peq: cur.dual_channel_peq,
                bands_right: cur.bands_right.clone(),
                global_gain_db: cur.global_gain_db,
            });
            self.ab_other_undo.clear();
            self.ab_other_redo.clear();
            self.notify(t(self.lang(), "toastCopiedToOtherSlot"), false, cx);
        }
    }

    pub fn flat_b_slot(&mut self, cx: &mut Context<Self>) {
        if self.peq_edit_busy() {
            return;
        }
        let Some(cur) = &self.draft_hw else {
            return;
        };
        let flat = PeqSlotSnapshot {
            bands: cur
                .bands
                .iter()
                .map(|b| PeqBand {
                    gain: 0.0,
                    enabled: false,
                    ..b.clone()
                })
                .collect(),
            dual_channel_peq: cur.dual_channel_peq,
            bands_right: cur
                .bands_right
                .iter()
                .map(|b| PeqBand {
                    gain: 0.0,
                    enabled: false,
                    ..b.clone()
                })
                .collect(),
            global_gain_db: 0.0,
        };
        if self.ab_slot == AbSlot::A {
            self.ab_other = Some(flat);
            self.ab_other_undo.clear();
            self.ab_other_redo.clear();
        } else {
            self.record_peq_history();
            if let Some(d) = self.draft_hw.as_mut() {
                if d.dual_channel_peq {
                    d.bands = flat.bands.clone();
                    d.bands_right = flat.bands_right;
                }
            }
            self.update_peq_bands(flat.bands, Some(0.0), false, cx);
        }
        cx.notify();
    }

    pub fn select_target_preset(&mut self, preset_id: String, cx: &mut Context<Self>) {
        self.target_preset_id = preset_id.clone();
        if preset_id == "none" {
            self.overlay = None;
            self.peq_view_mode = PeqViewMode::Response;
        } else if let Some(saved_id) = preset_id.strip_prefix("saved:") {
            if let Some(saved) = self.custom_targets.iter().find(|t| t.id == saved_id) {
                match eq_fit::custom_target_overlay(&saved.name, &saved.csv) {
                    Ok(ov) => self.overlay = Some(ov),
                    Err(e) => self.notify(e, true, cx),
                }
            }
        } else {
            self.overlay = Some(eq_fit::builtin_target_overlay(&preset_id));
        }
        cx.notify();
    }

    pub fn save_current_custom_target(&mut self, cx: &mut Context<Self>) {
        if self.fit_target_csv.trim().is_empty() {
            return;
        }
        let name = if self.fit_target_label.trim().is_empty() {
            format!("Custom Target {}", self.custom_targets.len() + 1)
        } else {
            self.fit_target_label
                .trim()
                .trim_end_matches(".csv")
                .trim_end_matches(".txt")
                .to_string()
        };
        if let Err(err) = eq_fit::custom_target_overlay(&name, &self.fit_target_csv) {
            self.notify(err, true, cx);
            return;
        }
        let id = format!(
            "ct-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        );
        self.custom_targets.push(SavedTargetCurve {
            id: id.clone(),
            name: name.clone(),
            csv: self.fit_target_csv.clone(),
        });
        match storage::save_custom_targets(&self.custom_targets) {
            Ok(()) => {
                self.notify(t(self.lang(), "toastCustomTargetSaved"), false, cx);
                self.select_target_preset(format!("saved:{id}"), cx);
            }
            Err(e) => self.notify(e, true, cx),
        }
    }

    pub fn delete_custom_target(&mut self, id: String, cx: &mut Context<Self>) {
        self.custom_targets.retain(|t| t.id != id);
        if self.target_preset_id == format!("saved:{id}") {
            self.target_preset_id = "none".into();
            self.overlay = None;
            self.peq_view_mode = PeqViewMode::Response;
        }
        if let Err(e) = storage::save_custom_targets(&self.custom_targets) {
            self.notify(e, true, cx);
        }
        cx.notify();
    }

    pub fn create_cut_band_at_sweep_freq(&mut self, cx: &mut Context<Self>) {
        let Some(mut bands) = self.active_peq_bands_cloned() else {
            return;
        };
        let freq = self.test_tone_freq.round().clamp(20.0, 20_000.0);
        let target_idx = bands
            .iter()
            .position(|b| !b.enabled || b.gain.abs() < 0.05)
            .unwrap_or(self.selected_band_idx.min(bands.len().saturating_sub(1)));
        if let Some(b) = bands.get_mut(target_idx) {
            b.enabled = true;
            b.filter_type = FilterType::PK;
            b.freq = freq;
            b.gain = -3.0;
            b.q = 3.0;
            self.selected_band_idx = target_idx;
            self.update_peq_bands(bands, None, true, cx);
            self.notify(
                format!(
                    "{} ({} Hz)",
                    t(self.lang(), "toastNotchCreated"),
                    freq as u32
                ),
                false,
                cx,
            );
        }
    }

    pub fn open_autoeq_modal(
        &mut self,
        mode: AutoEqModalMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if mode == AutoEqModalMode::Export {
            if let Some(draft) = &self.draft_hw {
                self.autoeq_export_text =
                    storage::export_autoeq_txt(draft.global_gain_db, &draft.bands);
            }
        } else {
            self.autoeq_tab = AutoEqImportTab::Online;
            self.autoeq_applying_path = None;
            self.autoeq_search_input
                .update(cx, |s, cx| s.set_value("", window, cx));
            {
                let mut idx = lock_unpoison(&self.state.autoeq_index);
                if idx.is_empty() {
                    let cached = autoeq_online::load_cached_index();
                    if !cached.entries.is_empty() {
                        self.autoeq_sync_info = Some(AutoEqSyncResult {
                            count: cached.entries.len(),
                            updated: false,
                            from_cache: true,
                            updated_at: cached.updated_at,
                        });
                        *idx = cached.entries;
                    }
                }
                self.autoeq_results = autoeq_online::search_entries(&idx, "", 40);
                self.autoeq_results_gen = self.autoeq_results_gen.wrapping_add(1);
            }
            if self.autoeq_results.is_empty() && !self.autoeq_syncing {
                self.sync_autoeq_online(false, cx);
            }
        }
        self.open_modal(ActiveModal::AutoEq(mode), cx);
    }

    pub fn sync_autoeq_online(&mut self, force: bool, cx: &mut Context<Self>) {
        if self.autoeq_syncing {
            return;
        }
        self.autoeq_syncing = true;
        cx.notify();
        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let (sync_res, entries) =
                        autoeq_online::sync_index(audioflow_core::APP_VERSION, force)?;
                    *lock_unpoison(&state.autoeq_index) = entries;
                    Ok::<AutoEqSyncResult, String>(sync_res)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.autoeq_syncing = false;
                match res {
                    Ok(info) => {
                        let updated = info.updated;
                        let query = this.autoeq_search_input.read(cx).value().to_string();
                        this.autoeq_results = {
                            let index = lock_unpoison(&this.state.autoeq_index);
                            autoeq_online::search_entries(&index, &query, 40)
                        };
                        this.autoeq_results_gen = this.autoeq_results_gen.wrapping_add(1);
                        this.autoeq_sync_info = Some(info);
                        if force {
                            let key = if updated {
                                "toastAutoEqSynced"
                            } else {
                                "toastAutoEqUpToDate"
                            };
                            this.notify(t(this.lang(), key), false, cx);
                        }
                    }
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn refresh_autoeq_search(&mut self, cx: &mut Context<Self>) {
        self.autoeq_search_seq = self.autoeq_search_seq.wrapping_add(1);
        let seq = self.autoeq_search_seq;
        let query = self.autoeq_search_input.read(cx).value().to_string();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.autoeq_search_seq != seq {
                    return;
                }
                let idx = lock_unpoison(&this.state.autoeq_index);
                this.autoeq_results = autoeq_online::search_entries(&idx, &query, 50);
                this.autoeq_results_gen = this.autoeq_results_gen.wrapping_add(1);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn copy_peq_to_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &self.draft_hw else {
            return;
        };
        let bands = self.active_peq_bands(draft);
        let text = storage::export_autoeq_txt(draft.global_gain_db, bands);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.notify(t(self.lang(), "toastAutoEqCopied"), false, cx);
    }

    pub fn paste_peq_from_clipboard(&mut self, cx: &mut Context<Self>) {
        if self.is_peq_locked()
            || self.peq_saving
            || self.switching_slot
            || self.peq_toggling_enabled
            || self.autoeq_pasting
            || self.draft_hw.is_none()
        {
            return;
        }
        let Some(text) = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .filter(|s| !s.trim().is_empty())
        else {
            self.notify(t(self.lang(), "toastClipboardEmpty"), true, cx);
            return;
        };
        self.apply_autoeq_text_str(&text, cx);
    }

    pub fn apply_online_autoeq(&mut self, entry: AutoEqIndexEntry, cx: &mut Context<Self>) {
        if self.autoeq_applying_path.is_some() || self.is_peq_locked() {
            return;
        }
        let Some(dev) = self.active_device().cloned() else {
            return;
        };
        let target_endpoint_id = dev.endpoint_id.clone();
        let caps = dev.capabilities.clone();
        let sample_rate = self.active_sample_rate();
        let smart_refit = self.autoeq_smart_refit;
        let band_count = self
            .draft_hw
            .as_ref()
            .map(|h| self.active_peq_bands(h).len())
            .filter(|&n| n > 0)
            .or_else(|| caps.as_ref().map(|c| c.peq_bands as usize))
            .unwrap_or(10);
        let gain_min = caps.as_ref().map(|c| c.peq_gain_min).unwrap_or(-12.0);
        let gain_max = caps.as_ref().map(|c| c.peq_gain_max).unwrap_or(12.0);

        let modal_gen = self.modal_gen();
        self.autoeq_applying_path = Some(entry.rel_path.clone());
        cx.notify();

        cx.spawn(async move |this, cx| {
            let path = entry.rel_path.clone();
            let name = entry.name.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    let txt =
                        autoeq_online::fetch_profile_text(&path, audioflow_core::APP_VERSION)?;
                    if smart_refit {
                        if let Some(ref c) = caps {
                            let all = storage::parse_autoeq_txt_all(&txt)?;
                            let fit = eq_fit::refit_peq_bands_for_device(
                                &all.bands,
                                all.preamp_db,
                                c,
                                sample_rate,
                            );
                            return Ok::<(Vec<PeqBand>, f32, bool, Option<f32>), String>((
                                fit.bands,
                                fit.recommended_preamp_db,
                                fit.refitted,
                                fit.rmse_db,
                            ));
                        }
                    }
                    let parsed = storage::parse_autoeq_txt(&txt, band_count, gain_min, gain_max)?;
                    Ok((parsed.bands, parsed.preamp_db, false, None))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.autoeq_applying_path = None;
                match res {
                    Ok((bands, preamp_db, refitted, rmse_db)) => {
                        if this.selected_endpoint_id.as_deref() == Some(target_endpoint_id.as_str())
                            && this.modal_is_current(modal_gen, |modal| {
                                matches!(modal, ActiveModal::AutoEq(AutoEqModalMode::Import))
                            })
                            && !this.is_peq_locked()
                            && !this.peq_saving
                            && !this.switching_slot
                            && !this.peq_toggling_enabled
                            && this.draft_hw.is_some()
                        {
                            this.share_curve_label = Some(format!("AutoEQ · {name}"));
                            let n = bands.len();
                            let dual_active =
                                this.draft_hw.as_ref().is_some_and(|h| h.dual_channel_peq);
                            let explicit_gain = if dual_active || this.auto_preamp {
                                None
                            } else {
                                Some(preamp_db)
                            };
                            this.update_peq_bands(bands, explicit_gain, true, cx);
                            this.sanitize_band_selection_after_history();
                            this.close_modal(cx);
                            if refitted {
                                let msg = t_fmt(
                                    this.lang(),
                                    "toastAutoEqRefitted",
                                    &[
                                        ("{name}", &name),
                                        ("{bands}", &n.to_string()),
                                        ("{rmse}", &format!("{:.2}", rmse_db.unwrap_or(0.0))),
                                    ],
                                );
                                this.notify(msg, false, cx);
                            } else {
                                this.notify(format!("AutoEQ: {name}"), false, cx);
                            }
                        }
                    }
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn apply_pasted_autoeq(&mut self, cx: &mut Context<Self>) {
        let raw = self.autoeq_paste_input.read(cx).value().to_string();
        self.apply_autoeq_text_str(&raw, cx);
    }

    pub fn apply_autoeq_text_str(&mut self, raw: &str, cx: &mut Context<Self>) {
        if self.peq_edit_busy() || self.autoeq_pasting || self.draft_hw.is_none() {
            return;
        }
        let Some(target_endpoint_id) = self.selected_endpoint_id.clone() else {
            return;
        };
        let caps = self.active_device().and_then(|d| d.capabilities.clone());
        let sample_rate = self.active_sample_rate();
        if self.autoeq_smart_refit {
            if let Some(c) = caps.clone() {
                let raw_owned = raw.to_string();
                let modal_gen = self.modal_gen;
                let from_autoeq_modal = matches!(self.active_modal, ActiveModal::AutoEq(_));
                self.autoeq_pasting = true;
                cx.notify();
                cx.spawn(async move |this, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move {
                            let all = storage::parse_autoeq_txt_all(&raw_owned)?;
                            let fit = eq_fit::refit_peq_bands_for_device(
                                &all.bands,
                                all.preamp_db,
                                &c,
                                sample_rate,
                            );
                            Ok::<_, String>(fit)
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.autoeq_pasting = false;
                        if from_autoeq_modal
                            && !this.modal_is_current(modal_gen, |m| {
                                matches!(m, ActiveModal::AutoEq(_))
                            })
                        {
                            cx.notify();
                            return;
                        }
                        match res {
                            Ok(fit) => {
                                if this.selected_endpoint_id.as_deref()
                                    == Some(target_endpoint_id.as_str())
                                    && !this.peq_edit_busy()
                                    && this.draft_hw.is_some()
                                {
                                    let n = fit.bands.len();
                                    let dual_active =
                                        this.draft_hw.as_ref().is_some_and(|h| h.dual_channel_peq);
                                    let explicit_gain = if dual_active || this.auto_preamp {
                                        None
                                    } else {
                                        Some(fit.recommended_preamp_db)
                                    };
                                    this.update_peq_bands(fit.bands, explicit_gain, true, cx);
                                    this.sanitize_band_selection_after_history();
                                    if from_autoeq_modal {
                                        this.close_modal(cx);
                                    }
                                    if fit.refitted {
                                        let msg = t_fmt(
                                            this.lang(),
                                            "toastAutoEqRefitted",
                                            &[
                                                ("{name}", "AutoEQ"),
                                                ("{bands}", &n.to_string()),
                                                (
                                                    "{rmse}",
                                                    &format!("{:.2}", fit.rmse_db.unwrap_or(0.0)),
                                                ),
                                            ],
                                        );
                                        this.notify(msg, false, cx);
                                    } else {
                                        this.notify(
                                            t(this.lang(), "toastAutoEqApplied"),
                                            false,
                                            cx,
                                        );
                                    }
                                }
                            }
                            Err(e) => this.notify(e, true, cx),
                        }
                        cx.notify();
                    });
                })
                .detach();
                return;
            }
        }
        let band_count = self
            .draft_hw
            .as_ref()
            .map(|h| self.active_peq_bands(h).len())
            .filter(|&n| n > 0)
            .or_else(|| caps.as_ref().map(|c| c.peq_bands as usize))
            .unwrap_or(10);
        let gain_min = caps.as_ref().map(|c| c.peq_gain_min).unwrap_or(-12.0);
        let gain_max = caps.as_ref().map(|c| c.peq_gain_max).unwrap_or(12.0);
        match storage::parse_autoeq_txt(raw, band_count, gain_min, gain_max) {
            Ok(parsed) => {
                let dual_active = self.draft_hw.as_ref().is_some_and(|h| h.dual_channel_peq);
                let explicit_gain = if dual_active || self.auto_preamp {
                    None
                } else {
                    Some(parsed.preamp_db)
                };
                self.update_peq_bands(parsed.bands, explicit_gain, true, cx);
                self.sanitize_band_selection_after_history();
                self.close_modal(cx);
                self.notify(t(self.lang(), "toastImported"), false, cx);
            }
            Err(e) => self.notify(e, true, cx),
        }
    }

    pub fn run_fr_autofit(&mut self, cx: &mut Context<Self>) {
        if self.fit_running {
            return;
        }
        let measured_raw = self.fit_measured_input.read(cx).value().to_string();
        if !measured_raw.trim().is_empty() {
            self.fit_measured_csv = measured_raw;
        }
        if self.fit_measured_csv.trim().is_empty() {
            self.notify(t(self.lang(), "autoFitNeedMeasured"), true, cx);
            return;
        }
        let custom_target = self.fit_target_preset == "custom";
        if custom_target {
            let target_raw = self.fit_target_input.read(cx).value().to_string();
            if !target_raw.trim().is_empty() {
                self.fit_target_csv = target_raw;
            }
            if self.fit_target_csv.trim().is_empty() {
                self.notify(t(self.lang(), "autoFitNeedCustomTarget"), true, cx);
                return;
            }
        }
        let caps = self.active_device().and_then(|d| d.capabilities.clone());
        let band_count = self
            .draft_hw
            .as_ref()
            .map(|h| self.active_peq_bands(h).len())
            .filter(|&n| n > 0)
            .or_else(|| caps.as_ref().map(|c| c.peq_bands as usize))
            .unwrap_or(10);
        let gain_min = caps.as_ref().map(|c| c.peq_gain_min).unwrap_or(-12.0);
        let gain_max = caps.as_ref().map(|c| c.peq_gain_max).unwrap_or(12.0);
        let q_max = caps.as_ref().map_or(16.0, |c| c.q_max());
        let allow_shelves = caps.as_ref().is_some_and(|c| {
            c.filter_types.contains(&FilterType::LSQ) || c.filter_types.contains(&FilterType::HSQ)
        });
        let req = EqFitRequest {
            measured_csv: self.fit_measured_csv.clone(),
            measured_label: if self.fit_measured_label.is_empty() {
                None
            } else {
                Some(self.fit_measured_label.clone())
            },
            target_preset: self.fit_target_preset.clone(),
            target_csv: custom_target.then(|| self.fit_target_csv.clone()),
            target_label: custom_target.then(|| {
                if self.fit_target_label.is_empty() {
                    "custom-target".to_string()
                } else {
                    self.fit_target_label.clone()
                }
            }),
            max_bands: band_count.min(32) as u8,
            gain_min,
            gain_max,
            q_max,
            allow_shelves,
            fit_min_hz: Some(20.0),
            fit_max_hz: Some(self.fit_max_hz as f32),
            sample_rate: self.active_sample_rate(),
            shelf_slope: caps.as_ref().is_some_and(|c| c.uses_shelf_slope()),
        };

        let target_endpoint_id = self.selected_endpoint_id.clone();
        self.fit_request_seq = self.fit_request_seq.wrapping_add(1);
        let request_seq = self.fit_request_seq;
        self.fit_running = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { eq_fit::fit_peq_from_fr(&req) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.fit_request_seq != request_seq
                    || this.selected_endpoint_id != target_endpoint_id
                {
                    return;
                }
                this.fit_running = false;
                match res {
                    Ok(fit) => this.fit_result = Some(fit),
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
