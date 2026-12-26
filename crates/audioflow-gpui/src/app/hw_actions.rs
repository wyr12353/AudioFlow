use super::*;

impl AudioFlowApp {
    pub fn set_default_device(&mut self, endpoint_id: String, cx: &mut Context<Self>) {
        if self.default_device_saving {
            return;
        }
        self.default_device_saving = true;
        cx.notify();
        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let ep = endpoint_id.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    state.set_default_output(&ep)?;
                    state.events.emit(CoreEvent::TrayMenuChanged);
                    Ok::<(), String>(())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.default_device_saving = false;
                match res {
                    Ok(()) => {
                        this.sync_from_core();
                        this.notify(t(this.lang(), "toastDefaultSet"), false, cx);
                    }
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn set_audio_format(
        &mut self,
        endpoint_id: String,
        format: AudioFormat,
        cx: &mut Context<Self>,
    ) {
        if self.format_saving {
            return;
        }
        self.format_saving = true;
        cx.notify();
        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let ep = endpoint_id.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    state.set_device_format(&ep, format)?;
                    state.events.emit(CoreEvent::TrayMenuChanged);
                    Ok::<(), String>(())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.format_saving = false;
                match res {
                    Ok(()) => {
                        this.sync_from_core();
                        this.notify(t(this.lang(), "toastFormatChanged"), false, cx);
                    }
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn restore_factory_settings(&mut self, endpoint_id: String, cx: &mut Context<Self>) {
        if self.hw_saving {
            return;
        }
        self.close_modal(cx);
        self.hw_saving = true;
        cx.notify();
        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let ep = endpoint_id;
            let res = cx
                .background_executor()
                .spawn(async move {
                    state.restore_factory_settings(&ep)?;
                    std::thread::sleep(Duration::from_millis(800));
                    state.refresh_devices_internal(true)?;
                    state.events.emit(CoreEvent::TrayMenuChanged);
                    Ok::<(), String>(())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.hw_saving = false;
                match res {
                    Ok(()) => {
                        this.sync_from_core();
                        this.notify(t(this.lang(), "toastFactoryResetDone"), false, cx);
                    }
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ensure_volume_drag_timeout(&mut self, cx: &mut Context<Self>) {
        if self.volume_drag_timer_active {
            return;
        }
        self.volume_drag_timer_active = true;
        let drag_seq = self.volume_drag_seq;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let keep_running = this.update(cx, |this, cx| {
                if this.volume_drag_seq != drag_seq {
                    return false;
                }
                if !this.volume_dragging {
                    this.volume_drag_timer_active = false;
                    return false;
                }
                if this
                    .volume_drag_last_change
                    .is_some_and(|last| last.elapsed() < Duration::from_millis(350))
                {
                    return true;
                }
                this.volume_dragging = false;
                this.volume_drag_last_change = None;
                this.volume_drag_timer_active = false;
                if let Some((endpoint_id, volume, muted)) = this.deferred_external_volume.take() {
                    if this.selected_endpoint_id.as_deref() == Some(endpoint_id.as_str()) {
                        if let Some(device) = this
                            .devices
                            .iter_mut()
                            .find(|device| device.endpoint_id == endpoint_id)
                        {
                            device.volume = volume;
                            device.muted = muted;
                            device.volume_known = true;
                        }
                    }
                }
                cx.notify();
                false
            });
            if !matches!(keep_running, Ok(true)) {
                break;
            }
        })
        .detach();
    }

    pub fn set_volume(&mut self, endpoint_id: String, raw_vol: f32, cx: &mut Context<Self>) {
        let Some((muted, is_hardware_dac, hp_cap)) = self
            .devices
            .iter()
            .find(|device| device.endpoint_id == endpoint_id)
            .map(|device| {
                (
                    device.muted,
                    device.is_hardware_dac(),
                    self.active_headphone_for(device)
                        .and_then(|hp| hp.safe_volume_limit_percent),
                )
            })
        else {
            return;
        };
        if !self.volume_dragging {
            self.volume_drag_seq = self.volume_drag_seq.wrapping_add(1);
        }
        self.volume_dragging = true;
        self.volume_drag_last_change = Some(Instant::now());
        let volume =
            effective_system_volume_with_cap(raw_vol, is_hardware_dac, &self.settings, hp_cap);
        self.schedule_audio_write(endpoint_id, volume, muted, cx);
        self.ensure_volume_drag_timeout(cx);
    }

    pub fn commit_volume(&mut self, endpoint_id: String, raw_vol: f32, cx: &mut Context<Self>) {
        let Some((muted, is_hardware_dac, hp_cap)) = self
            .devices
            .iter()
            .find(|device| device.endpoint_id == endpoint_id)
            .map(|device| {
                (
                    device.muted,
                    device.is_hardware_dac(),
                    self.active_headphone_for(device)
                        .and_then(|hp| hp.safe_volume_limit_percent),
                )
            })
        else {
            return;
        };
        self.volume_dragging = false;
        self.volume_drag_seq = self.volume_drag_seq.wrapping_add(1);
        self.volume_drag_last_change = None;
        self.volume_drag_timer_active = false;
        self.deferred_external_volume = None;
        let volume =
            effective_system_volume_with_cap(raw_vol, is_hardware_dac, &self.settings, hp_cap);
        self.schedule_audio_write(endpoint_id.clone(), volume, muted, cx);
        if self.settings.volume_chime_enabled && !muted && volume > 0.001 {
            std::thread::spawn(move || {
                audioflow_core::audio_win::play_volume_chime(&endpoint_id);
            });
        }
    }

    pub fn mutate_soft_dsp_extras(
        &mut self,
        mutate: impl FnOnce(&mut SoftDspExtras),
        cx: &mut Context<Self>,
    ) {
        let mut next = self
            .draft_hw
            .as_ref()
            .map(|h| h.soft_dsp_extras.clone())
            .unwrap_or_default();
        mutate(&mut next);
        self.update_soft_dsp_extras(next, cx);
    }

    pub fn update_soft_dsp_extras(&mut self, extras: SoftDspExtras, cx: &mut Context<Self>) {
        if self.soft_eq_progress.is_some() {
            return;
        }
        let Some(ep_id) = self.selected_endpoint_id.clone() else {
            return;
        };
        let clean = extras.sanitized();
        if let Some(d) = self.draft_hw.as_mut() {
            d.soft_dsp_extras = clean.clone();
        }
        if let Some(c) = self.committed_hw.as_mut() {
            c.soft_dsp_extras = clean.clone();
        }
        self.soft_dsp_seq = self.soft_dsp_seq.wrapping_add(1);
        self.soft_dsp_pending = Some((ep_id, clean));
        cx.notify();

        if self.soft_dsp_timer_active {
            return;
        }
        self.soft_dsp_timer_active = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                let work = this
                    .update(cx, |this, _| {
                        let Some((ep_id, pending)) = this.soft_dsp_pending.take() else {
                            this.soft_dsp_timer_active = false;
                            return None;
                        };
                        Some((Arc::clone(&this.state), ep_id, pending, this.soft_dsp_seq))
                    })
                    .unwrap_or(None);
                let Some((state, ep_id, pending, seq)) = work else {
                    break;
                };
                let target_ep = ep_id.clone();
                let res = cx
                    .background_executor()
                    .spawn(async move { state.set_soft_dsp_extras(&ep_id, pending) })
                    .await;
                let keep_looping = this
                    .update(cx, |this, cx| {
                        let is_latest = this.soft_dsp_seq == seq;
                        match res {
                            Ok(saved) => {
                                if let Some(dev) = this
                                    .devices
                                    .iter_mut()
                                    .find(|d| d.endpoint_id == target_ep)
                                {
                                    if let Some(hw) = dev.hardware.as_mut() {
                                        hw.soft_dsp_extras = saved.clone();
                                    }
                                }
                                if is_latest
                                    && this.selected_endpoint_id.as_deref()
                                        == Some(target_ep.as_str())
                                {
                                    if let Some(d) = this.draft_hw.as_mut() {
                                        d.soft_dsp_extras = saved.clone();
                                    }
                                    if let Some(c) = this.committed_hw.as_mut() {
                                        c.soft_dsp_extras = saved;
                                    }
                                }
                            }
                            Err(e) => {
                                if is_latest
                                    && this.selected_endpoint_id.as_deref()
                                        == Some(target_ep.as_str())
                                {
                                    // Roll back to the last core-persisted value in `self.devices`
                                    // rather than an intermediate optimistic drag value.
                                    let persisted = this
                                        .devices
                                        .iter()
                                        .find(|d| d.endpoint_id == target_ep)
                                        .and_then(|d| d.hardware.as_ref())
                                        .map(|h| h.soft_dsp_extras.clone())
                                        .unwrap_or_default();
                                    if let Some(d) = this.draft_hw.as_mut() {
                                        d.soft_dsp_extras = persisted.clone();
                                    }
                                    if let Some(c) = this.committed_hw.as_mut() {
                                        c.soft_dsp_extras = persisted;
                                    }
                                }
                                this.notify(e, true, cx);
                            }
                        }
                        cx.notify();
                        if this.soft_dsp_pending.is_some() {
                            true
                        } else {
                            this.soft_dsp_timer_active = false;
                            false
                        }
                    })
                    .unwrap_or(false);
                if !keep_looping {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn pick_convolver_ir(&mut self, cx: &mut Context<Self>) {
        if self.soft_eq_progress.is_some() {
            return;
        }
        let Some(ep_id) = self.selected_endpoint_id.clone() else {
            return;
        };
        let dialog = rfd::FileDialog::new().add_filter("WAV Impulse Response", &["wav", "WAV"]);
        crate::platform::file_dialog::pick_file(cx, dialog, move |this, path, cx| {
            let state = Arc::clone(&this.state);
            let target_ep = ep_id.clone();
            cx.spawn(async move |this, cx| {
                let res = cx
                    .background_executor()
                    .spawn(async move { state.load_convolver_ir(&ep_id, &path) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    match res {
                        Ok((saved, info)) => {
                            if let Some(dev) = this
                                .devices
                                .iter_mut()
                                .find(|d| d.endpoint_id == target_ep)
                            {
                                if let Some(hw) = dev.hardware.as_mut() {
                                    hw.soft_dsp_extras = saved.clone();
                                }
                            }
                            if this.selected_endpoint_id.as_deref() == Some(target_ep.as_str()) {
                                if let Some(d) = this.draft_hw.as_mut() {
                                    d.soft_dsp_extras = saved.clone();
                                }
                                if let Some(c) = this.committed_hw.as_mut() {
                                    c.soft_dsp_extras = saved.clone();
                                }
                            }
                            let name = saved.convolver_ir_name.as_deref().unwrap_or("IR.wav");
                            let rate_str = format!("{:.1}", info.sample_rate as f64 / 1000.0);
                            let taps_str = info.frames.to_string();
                            let msg = crate::i18n::t_fmt(
                                this.lang(),
                                "toastConvolverLoaded",
                                &[
                                    ("{name}", name),
                                    ("{rate}", rate_str.as_str()),
                                    ("{taps}", taps_str.as_str()),
                                ],
                            );
                            this.notify(msg, false, cx);
                        }
                        Err(err) => {
                            this.notify(err, true, cx);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        });
    }

    pub fn clear_convolver_ir(&mut self, cx: &mut Context<Self>) {
        if self.soft_eq_progress.is_some() {
            return;
        }
        let Some(ep_id) = self.selected_endpoint_id.clone() else {
            return;
        };
        let state = Arc::clone(&self.state);
        let target_ep = ep_id.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { state.clear_convolver_ir(&ep_id) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(saved) => {
                        if let Some(dev) = this
                            .devices
                            .iter_mut()
                            .find(|d| d.endpoint_id == target_ep)
                        {
                            if let Some(hw) = dev.hardware.as_mut() {
                                hw.soft_dsp_extras = saved.clone();
                            }
                        }
                        if this.selected_endpoint_id.as_deref() == Some(target_ep.as_str()) {
                            if let Some(d) = this.draft_hw.as_mut() {
                                d.soft_dsp_extras = saved.clone();
                            }
                            if let Some(c) = this.committed_hw.as_mut() {
                                c.soft_dsp_extras = saved;
                            }
                        }
                        this.notify(t(this.lang(), "toastConvolverCleared"), false, cx);
                    }
                    Err(err) => this.notify(err, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn toggle_mute(&mut self, endpoint_id: String, cx: &mut Context<Self>) {
        let Some((volume, muted)) = self
            .devices
            .iter()
            .find(|device| device.endpoint_id == endpoint_id)
            .map(|device| (device.volume, !device.muted))
        else {
            return;
        };
        self.schedule_audio_write(endpoint_id, volume, muted, cx);
    }

    fn schedule_audio_write(
        &mut self,
        endpoint_id: String,
        volume: f32,
        muted: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(device) = self
            .devices
            .iter_mut()
            .find(|device| device.endpoint_id == endpoint_id)
        {
            device.volume = volume;
            device.muted = muted;
            device.volume_known = true;
        }
        let (_, spawn_worker) = self.volume_queue.schedule(&endpoint_id, volume, muted);
        cx.notify();
        if !spawn_worker {
            return;
        }

        let queue = Arc::clone(&self.volume_queue);
        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let mut immediate = true;
            loop {
                if !queue.has_queued_for(&endpoint_id) {
                    if !queue.keep_worker_alive(&endpoint_id) {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(1))
                        .await;
                    continue;
                }
                if immediate {
                    immediate = false;
                } else {
                    cx.background_executor().timer(VOLUME_DEBOUNCE).await;
                }
                let Some(next) = queue.try_take_next(&endpoint_id) else {
                    if !queue.keep_worker_alive(&endpoint_id) {
                        break;
                    }
                    continue;
                };
                let st = Arc::clone(&state);
                let ep = next.endpoint_id.clone();
                let res = cx
                    .background_executor()
                    .spawn(async move { st.set_endpoint_audio_state(&ep, next.volume, next.muted) })
                    .await;
                let (still_current, _) = queue.finish(&endpoint_id, next.generation);
                let _ = this.update(cx, |this, cx| {
                    if still_current {
                        match res {
                            Ok((volume, muted)) => {
                                if let Some(device) = this
                                    .devices
                                    .iter_mut()
                                    .find(|device| device.endpoint_id == next.endpoint_id)
                                {
                                    device.volume = volume;
                                    device.muted = muted;
                                    device.volume_known = true;
                                }
                            }
                            Err(error) => {
                                this.notify(error, true, cx);
                                this.sync_from_core();
                            }
                        }
                    }
                    cx.notify();
                });
                if !queue.keep_worker_alive(&endpoint_id) {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn enforce_safe_volume_limit(&mut self, cx: &mut Context<Self>) {
        let candidates: Vec<(String, f32, bool)> = self
            .devices
            .iter()
            .filter(|device| device.volume_known)
            .filter_map(|device| {
                let hp_cap = self
                    .active_headphone_for(device)
                    .and_then(|hp| hp.safe_volume_limit_percent);
                let limited = effective_system_volume_with_cap(
                    device.volume,
                    device.is_hardware_dac(),
                    &self.settings,
                    hp_cap,
                );
                ((device.volume - limited).abs() >= 0.0001)
                    .then(|| (device.endpoint_id.clone(), limited, device.muted))
            })
            .collect();
        for (endpoint_id, volume, muted) in candidates {
            self.schedule_audio_write(endpoint_id, volume, muted, cx);
        }
    }

    pub fn apply_hw_patch(
        &mut self,
        patch: HardwareControlsPatch,
        led_turned_on: bool,
        reloads_all: bool,
        debounce: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(ep_id) = self.selected_endpoint_id.clone() else {
            return;
        };
        // Optimistic update on draft & committed non-PEQ fields
        let apply_opt = |hw: &mut HardwareState, p: &HardwareControlsPatch| {
            if let Some(v) = p.gain_mode {
                hw.gain_mode = Some(v);
            }
            if let Some(v) = p.dac_work_mode {
                hw.dac_work_mode = Some(v);
            }
            if let Some(v) = p.dac_filter {
                hw.dac_filter = Some(v);
            }
            if let Some(v) = p.dac_balance {
                hw.dac_balance = Some(v);
            }
            if let Some(v) = p.mic_gain_db {
                hw.mic_gain_db = Some(v);
            }
            if let Some(v) = p.led_enabled {
                hw.led_enabled = Some(v);
            }
            if let Some(v) = p.dre_enabled {
                hw.dre_enabled = Some(v);
            }
            if let Some(v) = p.depop_enabled {
                hw.depop_enabled = Some(v);
            }
            for (k, &v) in &p.extra_values {
                hw.extra_values.insert(k.clone(), v);
            }
        };
        if let Some(hw) = self.draft_hw.as_mut() {
            apply_opt(hw, &patch);
        }
        if let Some(hw) = self.committed_hw.as_mut() {
            apply_opt(hw, &patch);
        }
        self.active_profile_id = None;
        let (_, spawn_worker) =
            self.hw_queue
                .enqueue(ep_id.clone(), patch, led_turned_on, reloads_all, debounce);
        cx.notify();
        if !spawn_worker {
            return;
        }

        let hw_queue = Arc::clone(&self.hw_queue);
        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| loop {
            let Some(should_debounce) = hw_queue.peek_debounce(&ep_id) else {
                if !hw_queue.keep_worker_alive(&ep_id) {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(1))
                    .await;
                continue;
            };
            if should_debounce {
                cx.background_executor().timer(HW_SLIDER_DEBOUNCE).await;
            }
            let Some(next) = hw_queue.try_take_next(&ep_id) else {
                if !hw_queue.keep_worker_alive(&ep_id) {
                    break;
                }
                continue;
            };
            let _ = this.update(cx, |this, cx| {
                this.hw_saving = true;
                cx.notify();
            });
            let st = Arc::clone(&state);
            let item = next.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    let hw = st.apply_hardware_patch(&item.endpoint_id, &item.patch)?;
                    st.events.emit(CoreEvent::TrayMenuChanged);
                    Ok::<HardwareState, String>(hw)
                })
                .await;
            let (still_current, has_more) = hw_queue.finish(&ep_id, next.generation());
            let _ = this.update(cx, |this, cx| {
                if !has_more {
                    this.hw_saving = false;
                }
                if still_current {
                    match res {
                        Ok(hw) => {
                            if this.selected_endpoint_id.as_deref()
                                == Some(next.endpoint_id.as_str())
                            {
                                if next.reloads_all {
                                    this.reset_peq_session_for_hw(Some(hw));
                                } else {
                                    this.committed_hw = Some(hw.clone());
                                    if let Some(draft) = this.draft_hw.as_mut() {
                                        sync_hw_non_peq_fields(draft, &hw);
                                    }
                                }
                            }
                            if next.led_turned_on {
                                let hint = t(this.lang(), "toastLedEnabledHint");
                                this.notify(hint, false, cx);
                            }
                            this.sync_from_core();
                        }
                        Err(e) => {
                            if this.selected_endpoint_id.as_deref()
                                == Some(next.endpoint_id.as_str())
                            {
                                let actual = this
                                    .active_device()
                                    .and_then(|device| device.hardware.clone());
                                if let Some(actual) = actual {
                                    if let Some(hw) = this.committed_hw.as_mut() {
                                        revert_hw_patch_fields(hw, &next.patch, &actual);
                                    }
                                    if let Some(hw) = this.draft_hw.as_mut() {
                                        revert_hw_patch_fields(hw, &next.patch, &actual);
                                    }
                                }
                            }
                            this.sync_from_core();
                            this.notify(e, true, cx);
                        }
                    }
                }
                cx.notify();
            });
            if !hw_queue.keep_worker_alive(&ep_id) {
                break;
            }
        })
        .detach();
    }

    pub fn install_soft_eq(&mut self, cx: &mut Context<Self>) {
        self.run_native_apo_action("Install", cx);
    }

    pub fn install_soft_eq_for(&mut self, endpoint_id: String, cx: &mut Context<Self>) {
        self.run_native_apo_action_for(endpoint_id, "Install", cx);
    }

    pub fn remove_soft_eq_device(&mut self, cx: &mut Context<Self>) {
        self.run_native_apo_action("Restore", cx);
    }

    pub fn remove_soft_eq_device_for(&mut self, endpoint_id: String, cx: &mut Context<Self>) {
        self.run_native_apo_action_for(endpoint_id, "Restore", cx);
    }

    pub fn uninstall_soft_eq_engine(&mut self, cx: &mut Context<Self>) {
        self.open_modal(ActiveModal::ConfirmUninstallSoftEqEngine, cx);
    }

    pub fn perform_uninstall_soft_eq_engine(&mut self, cx: &mut Context<Self>) {
        let done_text = t(self.lang(), "toastSoftEqEngineUninstalled").to_string();
        self.run_native_apo_task(
            "uninstalling",
            done_text,
            audioflow_core::native_apo::uninstall_engine,
            cx,
        );
    }

    pub fn disable_original_apo_for(&mut self, endpoint_id: String, cx: &mut Context<Self>) {
        self.run_native_apo_action_for(endpoint_id, "DisableOriginal", cx);
    }

    fn run_native_apo_action(&mut self, action: &str, cx: &mut Context<Self>) {
        let Some(endpoint_id) = self.selected_endpoint_id.clone() else {
            self.notify(t(self.lang(), "softEqSelectDevice"), true, cx);
            return;
        };
        self.run_native_apo_action_for(endpoint_id, action, cx);
    }

    fn run_native_apo_action_for(
        &mut self,
        endpoint_id: String,
        action: &str,
        cx: &mut Context<Self>,
    ) {
        let action = action.to_string();
        let (stage, done_key) = match action.as_str() {
            "Restore" => ("removing", "toastSoftEqRemoved"),
            "DisableOriginal" => ("repairing", "toastSoftEqReady"),
            _ => ("installing", "toastSoftEqReady"),
        };
        let done_text = t(self.lang(), done_key).to_string();
        self.run_native_apo_task(
            stage,
            done_text,
            move || audioflow_core::native_apo::manage_endpoint(&endpoint_id, &action),
            cx,
        );
    }

    fn run_native_apo_task<F>(
        &mut self,
        progress_stage: &str,
        done_text: String,
        task: F,
        cx: &mut Context<Self>,
    ) where
        F: FnOnce() -> Result<(), String> + Send + 'static,
    {
        if self.state.soft_eq_installing.swap(true, Ordering::SeqCst) {
            self.notify(t(self.lang(), "softEqBusy"), true, cx);
            return;
        }
        let state = Arc::clone(&self.state);
        state
            .events
            .emit(CoreEvent::SoftEqProgress(SoftEqInstallProgress {
                stage: progress_stage.into(),
                downloaded_bytes: 0,
                total_bytes: 0,
                percent: None,
                message: None,
            }));
        std::thread::spawn(move || {
            let res = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(task)) {
                Ok(res) => res,
                Err(_) => {
                    let message = "AudioFlow DSP configuration task panicked".to_string();
                    audioflow_core::logger::record("ERROR", "native_apo", &message);
                    Err(message)
                }
            };
            state.soft_eq_installing.store(false, Ordering::SeqCst);
            if let Err(error) = &res {
                audioflow_core::logger::record("ERROR", "native_apo", error);
            }
            let (stage, message) = match res {
                Ok(()) => ("done", Some(done_text)),
                Err(error) => ("error", Some(error)),
            };
            state
                .events
                .emit(CoreEvent::SoftEqProgress(SoftEqInstallProgress {
                    stage: stage.into(),
                    downloaded_bytes: 0,
                    total_bytes: 0,
                    percent: None,
                    message,
                }));
        });
        cx.notify();
    }

    pub fn install_builtin_libusb0_driver(
        &mut self,
        vid: u16,
        pid: u16,
        container_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.run_builtin_libusb0_driver_action(true, vid, pid, container_id, cx);
    }

    pub fn uninstall_builtin_libusb0_driver(
        &mut self,
        vid: u16,
        pid: u16,
        container_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.open_modal(
            ActiveModal::ConfirmUninstallLibusb0 {
                vid,
                pid,
                container_id,
            },
            cx,
        );
    }

    pub fn perform_uninstall_builtin_libusb0_driver(
        &mut self,
        vid: u16,
        pid: u16,
        container_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.run_builtin_libusb0_driver_action(false, vid, pid, container_id, cx);
    }

    fn run_builtin_libusb0_driver_action(
        &mut self,
        install: bool,
        vid: u16,
        pid: u16,
        container_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.libusb0_busy {
            return;
        }
        self.libusb0_busy = true;
        cx.notify();

        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let action_res = if install {
                        audioflow_core::libusb0_driver::launch_elevated_install(
                            vid,
                            pid,
                            container_id.as_deref(),
                        )
                    } else {
                        audioflow_core::libusb0_driver::launch_elevated_uninstall(
                            vid,
                            pid,
                            container_id.as_deref(),
                        )
                    };
                    if action_res.is_ok() {
                        // Give Windows PnP a brief moment to finish restarting the USB audio device.
                        std::thread::sleep(Duration::from_millis(900));
                        let _ = state.refresh_devices_internal(true);
                        state.events.emit(CoreEvent::TrayMenuChanged);
                        state.events.emit(CoreEvent::DevicesChanged);
                    }
                    action_res
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.libusb0_busy = false;
                match res {
                    Ok(()) => {
                        this.sync_from_core();
                        let key = if install {
                            "toastLibusb0Installed"
                        } else {
                            "toastLibusb0Uninstalled"
                        };
                        this.notify(t(this.lang(), key), false, cx);
                    }
                    Err(audioflow_core::libusb0_driver::DriverActionError::Canceled) => {
                        this.notify(t(this.lang(), "toastLibusb0Canceled"), false, cx);
                    }
                    Err(audioflow_core::libusb0_driver::DriverActionError::Failed(err)) => {
                        this.notify(err, true, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
