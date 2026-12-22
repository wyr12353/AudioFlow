//! Native non-activating Win32 layered floating HUD overlay.
//!
//! Renders offscreen premultiplied BGRA pills via `audioflow_core::hud_render` and composites them
//! with `UpdateLayeredWindow` (`WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW`)
//! so fullscreen borderless games and active text inputs never lose focus.
//!
//! Avoids Win32 DWM Acrylic (`SetWindowCompositionAttribute`) on layered windows because Acrylic
//! clips to the rectangular window bounds and flickers during `SourceConstantAlpha` fades; instead
//! composites a flat, zero-shadow per-pixel alpha bar drawn by `tiny-skia`.

use std::sync::Arc;

use audioflow_core::AppState;

pub fn spawn_hud_thread(state: Arc<AppState>) {
    #[cfg(windows)]
    win_impl::spawn(state);
    #[cfg(not(windows))]
    let _ = state;
}

#[cfg(windows)]
mod win_impl {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use std::sync::{mpsc, Arc};
    use std::time::{Duration, Instant};

    use audioflow_core::events::{CoreEvent, HudNoticeKind};
    use audioflow_core::hud_render::{render_hud_bitmap, HudBitmap, HudRenderOptions};
    use audioflow_core::{lock_unpoison, logger, AppState};
    use windows::core::{w, HRESULT, PCSTR, PCWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_DONOTROUND,
    };
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, GetDeviceCaps,
        GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, ReleaseDC, SelectObject,
        AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
        DIB_RGB_COLORS, HBITMAP, HMONITOR, LOGPIXELSX, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
        MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::System::LibraryLoader::{
        GetModuleHandleW, GetProcAddress, LoadLibraryA,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetForegroundWindow,
        GetMessageW, GetSystemMetrics, KillTimer, PostMessageW, RegisterClassW, SetTimer,
        SetWindowPos, ShowWindow, SystemParametersInfoW, TranslateMessage, UpdateLayeredWindow,
        HWND_TOPMOST, MSG, SM_CXSCREEN, SM_CYSCREEN, SPI_GETCLIENTAREAANIMATION,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE,
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, ULW_ALPHA, WM_APP, WM_TIMER, WNDCLASSW,
        WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
        WS_POPUP,
    };

    use crate::app::AudioFlowApp;
    use crate::i18n::t;

    const WM_HUD_WAKE: u32 = WM_APP + 11;
    const HUD_TIMER_ID: usize = 0xAF01;
    const FADE_IN_MS: f32 = 120.0;
    const FADE_OUT_MS: f32 = 180.0;
    const SLIDE_IN_DP: f32 = 4.0;
    const SLIDE_OUT_DP: f32 = 0.0;

    struct HudMessage {
        title: String,
        subtitle: String,
        badge: Option<String>,
        kind: HudNoticeKind,
        dark: bool,
        accent_color: String,
        position_bottom: bool,
        hold_ms: f32,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum HudPhase {
        FadeIn,
        Hold,
        FadeOut,
    }

    struct ActiveHud {
        bitmap: HudBitmap,
        dib: HBITMAP,
        phase: HudPhase,
        phase_started: Instant,
        start_alpha: f32,
        start_slide: f32,
        current_alpha: f32,
        current_slide: f32,
        hold_ms: f32,
        dpi_scale: f32,
        position_bottom: bool,
        base_x: i32,
        base_y: i32,
        reduce_motion: bool,
        last_drawn_alpha: Option<u8>,
        last_drawn_y: Option<i32>,
    }

    impl Drop for ActiveHud {
        fn drop(&mut self) {
            if !self.dib.is_invalid() {
                unsafe {
                    let _ = DeleteObject(self.dib);
                }
            }
        }
    }

    thread_local! {
        static HUD_RX: RefCell<Option<mpsc::Receiver<HudMessage>>> = const { RefCell::new(None) };
        static HUD_ACTIVE: RefCell<Option<ActiveHud>> = const { RefCell::new(None) };
    }

    fn create_dib_from_bitmap(bmp: &HudBitmap) -> Option<HBITMAP> {
        let expected_len = (bmp.width as usize)
            .checked_mul(bmp.height as usize)?
            .checked_mul(4)?;
        if expected_len == 0 || bmp.bgra.len() != expected_len {
            return None;
        }
        unsafe {
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: bmp.width as i32,
                    biHeight: -(bmp.height as i32), // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = null_mut();
            let hdc = GetDC(HWND(null_mut()));
            let hbm_res = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0);
            ReleaseDC(HWND(null_mut()), hdc);
            let hbm = hbm_res.ok()?;
            if bits.is_null() {
                let _ = DeleteObject(hbm);
                return None;
            }
            std::ptr::copy_nonoverlapping(bmp.bgra.as_ptr(), bits as *mut u8, expected_len);
            Some(hbm)
        }
    }

    fn query_active_monitor_work_and_dpi() -> (RECT, f32) {
        unsafe {
            let fg = GetForegroundWindow();
            let hmon: HMONITOR = if !fg.0.is_null() {
                MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST)
            } else {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY)
            };

            let mut work = RECT {
                left: 0,
                top: 0,
                right: GetSystemMetrics(SM_CXSCREEN).max(800),
                bottom: GetSystemMetrics(SM_CYSCREEN).max(600),
            };
            if !hmon.is_invalid() {
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                    work = mi.rcWork;
                }
            }

            let mut dpi_x: u32 = 0;
            if !hmon.is_invalid() {
                type GetDpiForMonitorFn =
                    unsafe extern "system" fn(HMONITOR, i32, *mut u32, *mut u32) -> HRESULT;
                static GET_DPI_FOR_MONITOR: std::sync::OnceLock<Option<GetDpiForMonitorFn>> =
                    std::sync::OnceLock::new();
                let fn_opt = *GET_DPI_FOR_MONITOR.get_or_init(|| {
                    let shcore = LoadLibraryA(PCSTR::from_raw(c"shcore.dll".as_ptr().cast())).ok()?;
                    let proc = GetProcAddress(
                        shcore,
                        PCSTR::from_raw(c"GetDpiForMonitor".as_ptr().cast()),
                    )?;
                    Some(std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        GetDpiForMonitorFn,
                    >(proc))
                });
                if let Some(get_dpi) = fn_opt {
                    let mut dx = 0u32;
                    let mut dy = 0u32;
                    if get_dpi(hmon, 0, &mut dx, &mut dy).is_ok() && dx >= 96 {
                        dpi_x = dx;
                    }
                }
            }
            if dpi_x < 96 {
                let screen_dc = GetDC(HWND(null_mut()));
                let fallback = if screen_dc.0.is_null() {
                    96
                } else {
                    GetDeviceCaps(screen_dc, LOGPIXELSX).max(96) as u32
                };
                if !screen_dc.0.is_null() {
                    ReleaseDC(HWND(null_mut()), screen_dc);
                }
                dpi_x = fallback;
            }
            let dpi_scale = (dpi_x as f32 / 96.0).clamp(1.0, 2.5);
            (work, dpi_scale)
        }
    }

    /// Honors the Windows "Show animations" accessibility preference.
    fn system_reduce_motion() -> bool {
        let mut animations_enabled: i32 = 1;
        unsafe {
            let _ = SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some(&mut animations_enabled as *mut i32 as *mut c_void),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            );
        }
        animations_enabled == 0
    }

    fn disable_dwm_frame_artifacts(hwnd: HWND) {
        unsafe {
            let color = DWMWA_COLOR_NONE;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                (&color as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            let corner: i32 = DWMWCP_DONOTROUND.0;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&corner as *const i32).cast(),
                std::mem::size_of::<i32>() as u32,
            );
        }
    }

    fn composite_hud(hwnd: HWND, hud: &mut ActiveHud, y_pos: i32, alpha: u8, force: bool) {
        if !force && hud.last_drawn_alpha == Some(alpha) && hud.last_drawn_y == Some(y_pos) {
            return;
        }
        unsafe {
            let screen_dc = GetDC(HWND(null_mut()));
            let mem_dc = CreateCompatibleDC(screen_dc);
            let old_obj = SelectObject(mem_dc, hud.dib);

            let pt_src = POINT { x: 0, y: 0 };
            let pt_dst = POINT {
                x: hud.base_x,
                y: y_pos,
            };
            let sz = SIZE {
                cx: hud.bitmap.width as i32,
                cy: hud.bitmap.height as i32,
            };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                hwnd,
                screen_dc,
                Some(&pt_dst),
                Some(&sz),
                mem_dc,
                Some(&pt_src),
                windows::Win32::Foundation::COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            SelectObject(mem_dc, old_obj);
            let _ = DeleteDC(mem_dc);
            ReleaseDC(HWND(null_mut()), screen_dc);
        }
        hud.last_drawn_alpha = Some(alpha);
        hud.last_drawn_y = Some(y_pos);
    }

    fn show_next_hud(hwnd: HWND, msg: HudMessage) {
        let (work, dpi_scale) = query_active_monitor_work_and_dpi();
        let Some(bitmap) = render_hud_bitmap(&HudRenderOptions {
            title: msg.title,
            subtitle: msg.subtitle,
            badge: msg.badge,
            kind: msg.kind,
            dark: msg.dark,
            dpi_scale,
            accent_color: msg.accent_color,
        }) else {
            return;
        };
        let Some(dib) = create_dib_from_bitmap(&bitmap) else {
            return;
        };

        let work_w = (work.right - work.left).max(320);
        let visual_w = bitmap.width as i32 - (bitmap.pad_x as i32 * 2);
        let visual_h = bitmap.height as i32 - bitmap.pad_top as i32 - bitmap.pad_bottom as i32;
        let margin = (36.0 * dpi_scale).round() as i32;

        let base_x = work.left + (work_w - visual_w) / 2 - bitmap.pad_x as i32;
        let base_y = if msg.position_bottom {
            work.bottom - visual_h - margin - bitmap.pad_top as i32
        } else {
            work.top + margin - bitmap.pad_top as i32
        };

        // Check if HUD is already visible to prevent flicker on rapid updates (e.g. volume steps)
        let prev_state = HUD_ACTIVE.with(|cell| {
            cell.borrow().as_ref().map(|prev| {
                (
                    prev.current_alpha,
                    prev.current_slide,
                    prev.position_bottom == msg.position_bottom,
                )
            })
        });

        let was_visible = prev_state.is_some();
        let reduce_motion = system_reduce_motion();
        let entry_slide = if reduce_motion {
            0.0
        } else if msg.position_bottom {
            SLIDE_IN_DP * dpi_scale
        } else {
            -SLIDE_IN_DP * dpi_scale
        };

        let (phase, start_alpha, start_slide) = match prev_state {
            Some((prev_a, _prev_s, true)) if prev_a >= 0.92 => (HudPhase::Hold, 1.0, 0.0),
            Some((prev_a, prev_s, true)) => (HudPhase::FadeIn, prev_a.clamp(0.05, 0.95), prev_s),
            _ => (HudPhase::FadeIn, 0.04, entry_slide),
        };
        let (phase, start_alpha) = if reduce_motion {
            (HudPhase::Hold, 1.0)
        } else {
            (phase, start_alpha)
        };
        let start_slide = if reduce_motion { 0.0 } else { start_slide };

        let mut active = ActiveHud {
            bitmap,
            dib,
            phase,
            phase_started: Instant::now(),
            start_alpha,
            start_slide,
            current_alpha: start_alpha,
            current_slide: start_slide,
            hold_ms: msg.hold_ms.clamp(600.0, 5000.0),
            dpi_scale,
            position_bottom: msg.position_bottom,
            base_x,
            base_y,
            reduce_motion,
            last_drawn_alpha: None,
            last_drawn_y: None,
        };

        let init_alpha = (start_alpha * 255.0).round().clamp(1.0, 255.0) as u8;
        let init_y = base_y + start_slide.round() as i32;
        composite_hud(hwnd, &mut active, init_y, init_alpha, true);

        unsafe {
            if !was_visible {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                );
            }
            let _ = SetTimer(hwnd, HUD_TIMER_ID, 16, None);
        }
        HUD_ACTIVE.with(|cell| {
            *cell.borrow_mut() = Some(active);
        });
    }

    fn tick_hud(hwnd: HWND) {
        let mut hide = false;
        HUD_ACTIVE.with(|cell| {
            let mut slot = cell.borrow_mut();
            let Some(hud) = slot.as_mut() else {
                hide = true;
                return;
            };
            let elapsed = hud.phase_started.elapsed().as_secs_f32() * 1000.0;
            match hud.phase {
                HudPhase::FadeIn => {
                    let t = (elapsed / FADE_IN_MS).clamp(0.0, 1.0);
                    let ease = 1.0 - (1.0 - t).powi(3);
                    hud.current_alpha = hud.start_alpha + (1.0 - hud.start_alpha) * ease;
                    hud.current_slide = hud.start_slide * (1.0 - ease);
                    let y = hud.base_y + hud.current_slide.round() as i32;
                    let a = (hud.current_alpha * 255.0).round().clamp(1.0, 255.0) as u8;
                    composite_hud(hwnd, hud, y, a, false);
                    if t >= 1.0 {
                        hud.phase = HudPhase::Hold;
                        hud.phase_started = Instant::now();
                        hud.current_alpha = 1.0;
                        hud.current_slide = 0.0;
                        composite_hud(hwnd, hud, hud.base_y, 255, false);
                    }
                }
                HudPhase::Hold => {
                    if elapsed >= hud.hold_ms {
                        hud.phase = HudPhase::FadeOut;
                        hud.phase_started = Instant::now();
                    }
                }
                HudPhase::FadeOut => {
                    if hud.reduce_motion {
                        hide = true;
                        *slot = None;
                        return;
                    }
                    let t = (elapsed / FADE_OUT_MS).clamp(0.0, 1.0);
                    if t >= 1.0 {
                        hide = true;
                        *slot = None;
                        return;
                    }
                    let ease_in = t.powi(3);
                    let exit_slide = if hud.position_bottom {
                        SLIDE_OUT_DP * hud.dpi_scale
                    } else {
                        -SLIDE_OUT_DP * hud.dpi_scale
                    };
                    hud.current_alpha = 1.0 - ease_in;
                    hud.current_slide = exit_slide * ease_in;
                    let y = hud.base_y + hud.current_slide.round() as i32;
                    let a = (hud.current_alpha * 255.0).round().clamp(1.0, 255.0) as u8;
                    composite_hud(hwnd, hud, y, a, false);
                }
            }
        });
        if hide {
            unsafe {
                let _ = KillTimer(hwnd, HUD_TIMER_ID);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }

    unsafe extern "system" fn hud_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_HUD_WAKE => {
                let mut latest: Option<HudMessage> = None;
                HUD_RX.with(|cell| {
                    if let Some(rx) = cell.borrow().as_ref() {
                        while let Ok(m) = rx.try_recv() {
                            latest = Some(m);
                        }
                    }
                });
                if let Some(m) = latest {
                    show_next_hud(hwnd, m);
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == HUD_TIMER_ID => {
                tick_hud(hwnd);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    pub fn spawn(state: Arc<AppState>) {
        let (tx, rx) = mpsc::channel::<HudMessage>();
        let (hwnd_tx, hwnd_rx) = mpsc::channel::<isize>();

        std::thread::spawn(move || unsafe {
            HUD_RX.with(|cell| *cell.borrow_mut() = Some(rx));

            let hinstance = GetModuleHandleW(PCWSTR::null()).unwrap_or_default();
            let class_name = w!("AudioFlowHudOverlay");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(hud_wnd_proc),
                hInstance: hinstance.into(),
                lpszClassName: class_name,
                ..Default::default()
            };
            RegisterClassW(&wc);

            let hwnd = match CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW,
                class_name,
                w!("AudioFlow HUD"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                hinstance,
                None,
            ) {
                Ok(h) => h,
                Err(err) => {
                    logger::record("WARN", "hud", &format!("failed to create HUD window: {err}"));
                    let _ = hwnd_tx.send(0);
                    return;
                }
            };
            disable_dwm_frame_artifacts(hwnd);
            let _ = hwnd_tx.send(hwnd.0 as isize);

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });

        // Bridge CoreEvents -> HUD overlay
        std::thread::spawn(move || {
            let raw_hwnd = hwnd_rx
                .recv_timeout(Duration::from_secs(5))
                .unwrap_or(0);
            if raw_hwnd == 0 {
                return;
            }
            let hwnd = HWND(raw_hwnd as *mut c_void);
            let sub = state.events.subscribe();
            while let Ok(ev) = sub.recv() {
                let cfg = lock_unpoison(&state.settings).clone();
                if !cfg.hud_enabled {
                    continue;
                }
                let dark = AudioFlowApp::is_dark_mode(&cfg.theme);
                let accent_color = cfg.accent_color.clone();
                let position_bottom = cfg.hud_position == "bottom";
                let hold_ms = cfg.hud_duration_ms.clamp(800, 5000) as f32;
                let payload = match ev {
                    CoreEvent::HudNotice {
                        title,
                        subtitle,
                        badge,
                        kind,
                        is_auto,
                    } => {
                        if is_auto && !cfg.hud_on_auto_switch {
                            None
                        } else {
                            Some(HudMessage {
                                title,
                                subtitle,
                                badge,
                                kind,
                                dark,
                                accent_color,
                                position_bottom,
                                hold_ms,
                            })
                        }
                    }
                    CoreEvent::ProcessProfileSwitched(sw) => {
                        if !cfg.hud_on_auto_switch {
                            None
                        } else {
                            let lang = cfg.language.as_str();
                            let (title, badge) = if sw.restored {
                                if let Some(name) = sw.profile_name {
                                    (
                                        format!("{}: {name}", t(lang, "hudRestoredPrefix")),
                                        Some("AUTO".to_string()),
                                    )
                                } else {
                                    (t(lang, "hudRestoredPrev"), Some("AUTO".to_string()))
                                }
                            } else {
                                (
                                    sw.profile_name
                                        .unwrap_or_else(|| t(lang, "toastProfileApplied")),
                                    Some("AUTO".to_string()),
                                )
                            };
                            Some(HudMessage {
                                title,
                                subtitle: sw.process_name,
                                badge,
                                kind: HudNoticeKind::Auto,
                                dark,
                                accent_color,
                                position_bottom,
                                hold_ms,
                            })
                        }
                    }
                    _ => None,
                };
                if let Some(msg) = payload {
                    if tx.send(msg).is_ok() {
                        unsafe {
                            let _ = PostMessageW(hwnd, WM_HUD_WAKE, WPARAM(0), LPARAM(0));
                        }
                    }
                }
            }
        });
    }
}
