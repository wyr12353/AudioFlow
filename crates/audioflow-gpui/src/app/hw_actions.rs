use super::*;

impl AudioFlowApp {
    pub fn set_default_device(&mut self, endpoint_id: String, cx: &mut Context<Self>) {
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

    pub fn restore_factory_settings(
        &mut self,
        endpoint_id: String,
        cx: &mut Context<Self>,
    ) {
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
                if this.volume_drag_last_change.is_some_and(|last| {
                    last.elapsed() < Duration::from_millis(350)
                }) {
                    return true;
                }
                this.volume_dragging = false;
                this.volume_drag_last_change = None;
                this.volume_drag_timer_active = false;
                if let Some((endpoint_id, volume, muted)) =
                    this.deferred_external_volume.take()
                {
                    if this.selected_endpoint_id.as_deref() == Some(endpoint_id.as_str()) {
                        if let Some(device) = this
                            .devices
                            .iter_mut()
                            .find(|device| device.endpoint_id == endpoint_id)
                        {
                            device.volume = volume;
                            device.muted = muted;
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
        let Some((muted, is_hardware_dac)) = self
            .devices
            .iter()
            .find(|device| device.endpoint_id == endpoint_id)
            .map(|device| (device.muted, device.is_hardware_dac()))
        else {
            return;
        };
        if !self.volume_dragging {
            self.volume_drag_seq = self.volume_drag_seq.wrapping_add(1);
        }
        self.volume_dragging = true;
        self.volume_drag_last_change = Some(Instant::now());
        let volume = effective_system_volume(raw_vol, is_hardware_dac, &self.settings);
        self.schedule_audio_write(endpoint_id, volume, muted, cx);
        self.ensure_volume_drag_timeout(cx);
    }

    pub fn commit_volume(&mut self, endpoint_id: String, raw_vol: f32, cx: &mut Context<Self>) {
        let Some((muted, is_hardware_dac)) = self
            .devices
            .iter()
            .find(|device| device.endpoint_id == endpoint_id)
            .map(|device| (device.muted, device.is_hardware_dac()))
        else {
            return;
        };
        self.volume_dragging = false;
        self.volume_drag_seq = self.volume_drag_seq.wrapping_add(1);
        self.volume_drag_last_change = None;
        self.volume_drag_timer_active = false;
        self.deferred_external_volume = None;
        let volume = effective_system_volume(raw_vol, is_hardware_dac, &self.settings);
        self.schedule_audio_write(endpoint_id.clone(), volume, muted, cx);
        if self.settings.volume_chime_enabled && !muted && volume > 0.001 {
            std::thread::spawn(move || {
                audioflow_core::audio_win::play_volume_chime(&endpoint_id);
            });
        }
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
                    .spawn(async move {
                        st.set_endpoint_audio_state(&ep, next.volume, next.muted)
                    })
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
            .filter(|device| device.is_hardware_dac())
            .filter_map(|device| {
                let limited = effective_system_volume(device.volume, true, &self.settings);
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
        cx.spawn(async move |this, cx| {
            loop {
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
            }
        })
        .detach();
    }


    pub fn install_soft_eq(&mut self, cx: &mut Context<Self>) {
        if self.state.soft_eq_installing.swap(true, Ordering::SeqCst) {
            return;
        }
        self.state.soft_eq_cancel.store(false, Ordering::SeqCst);
        let state = Arc::clone(&self.state);
        std::thread::spawn(move || {
            let emit = |stage: &str, dl: u64, total: u64, msg: Option<String>| {
                let pct = dl
                    .saturating_mul(100)
                    .checked_div(total)
                    .map(|p| p.min(100) as u8);
                state
                    .events
                    .emit(CoreEvent::SoftEqProgress(SoftEqInstallProgress {
                        stage: stage.into(),
                        downloaded_bytes: dl,
                        total_bytes: total,
                        percent: pct,
                        message: msg,
                    }));
            };
            let res = (|| -> Result<(), String> {
                let dest = soft_eq::temp_installer_path();
                emit("downloading", 0, 0, None);
                let mut last_emit = std::time::Instant::now()
                    .checked_sub(Duration::from_secs(1))
                    .unwrap_or_else(std::time::Instant::now);
                soft_eq::download_installer(&dest, &state.soft_eq_cancel, |dl, tot| {
                    if dl == 0
                        || (tot > 0 && dl >= tot)
                        || last_emit.elapsed() >= Duration::from_millis(120)
                    {
                        last_emit = std::time::Instant::now();
                        emit("downloading", dl, tot, None);
                    }
                })?;
                if state.soft_eq_cancel.load(Ordering::SeqCst) {
                    soft_eq::cleanup_temp_installer(&dest);
                    return Err(soft_eq::DOWNLOAD_CANCELED_ERR.to_string());
                }
                state.complete_soft_eq_install(Some(&dest), true)
            })();
            state.soft_eq_installing.store(false, Ordering::SeqCst);
            state.soft_eq_cancel.store(false, Ordering::SeqCst);
            match res {
                Ok(()) => {
                    emit("done", 0, 0, None);
                }
                Err(e) => {
                    if e == soft_eq::DOWNLOAD_CANCELED_ERR {
                        emit("canceled", 0, 0, None);
                    } else {
                        emit("error", 0, 0, Some(e));
                    }
                }
            }
        });
        cx.notify();
    }

    pub fn install_soft_eq_from_file(&mut self, installer_path: PathBuf, cx: &mut Context<Self>) {
        if self.state.soft_eq_installing.swap(true, Ordering::SeqCst) {
            let text = "Equalizer APO setup is already in progress";
            self.notify(text, true, cx);
            return;
        }
        self.state.soft_eq_cancel.store(false, Ordering::SeqCst);
        let state = Arc::clone(&self.state);
        std::thread::spawn(move || {
            let emit = |stage: &str, message: Option<String>| {
                state
                    .events
                    .emit(CoreEvent::SoftEqProgress(SoftEqInstallProgress {
                        stage: stage.into(),
                        downloaded_bytes: 0,
                        total_bytes: 0,
                        percent: None,
                        message,
                    }));
            };
            let res = soft_eq::validate_pe_installer(&installer_path)
                .and_then(|()| state.complete_soft_eq_install(Some(&installer_path), false));
            state.soft_eq_installing.store(false, Ordering::SeqCst);
            match res {
                Ok(()) => emit("done", None),
                Err(error) => emit("error", Some(error)),
            }
        });
        cx.notify();
    }

    pub fn open_soft_eq_selector(&mut self, cx: &mut Context<Self>) {
        if self.state.soft_eq_installing.swap(true, Ordering::SeqCst) {
            let text = "Equalizer APO setup is already in progress";
            self.notify(text, true, cx);
            return;
        }
        let state = Arc::clone(&self.state);
        std::thread::spawn(move || {
            let res = state.launch_soft_eq_selector();
            state.soft_eq_installing.store(false, Ordering::SeqCst);
            match res {
                Ok(()) => state
                    .events
                    .emit(CoreEvent::SoftEqProgress(SoftEqInstallProgress {
                        stage: "done".into(),
                        downloaded_bytes: 0,
                        total_bytes: 0,
                        percent: None,
                        message: None,
                    })),
                Err(error) => state
                    .events
                    .emit(CoreEvent::SoftEqProgress(SoftEqInstallProgress {
                        stage: "error".into(),
                        downloaded_bytes: 0,
                        total_bytes: 0,
                        percent: None,
                        message: Some(error),
                    })),
            }
        });
        cx.notify();
    }

    pub fn install_builtin_libusb0_driver(&mut self, vid: u16, pid: u16, cx: &mut Context<Self>) {
        self.run_builtin_libusb0_driver_action(true, vid, pid, cx);
    }

    pub fn uninstall_builtin_libusb0_driver(&mut self, vid: u16, pid: u16, cx: &mut Context<Self>) {
        self.run_builtin_libusb0_driver_action(false, vid, pid, cx);
    }

    fn run_builtin_libusb0_driver_action(
        &mut self,
        install: bool,
        vid: u16,
        pid: u16,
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
                        audioflow_core::libusb0_driver::launch_elevated_install(vid, pid)
                    } else {
                        audioflow_core::libusb0_driver::launch_elevated_uninstall(vid, pid)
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
