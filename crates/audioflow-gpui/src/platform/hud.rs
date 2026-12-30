//! Native non-activating Win32 layered floating HUD overlay.
//!
//! Renders offscreen premultiplied BGRA pills via `audioflow_core::hud_render` and composites them
//! with `UpdateLayeredWindow` (`WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW`)
//! so fullscreen borderless games and active text inputs never lose focus.
//!
//! Uses a short-lived desktop snapshot, blurred offscreen, so the fixed capsule keeps real frosted
//! depth without the rectangular clipping and fade flicker of Acrylic on layered windows.
//!
//! True D3D exclusive fullscreen cannot be safely overlaid by a normal Win32 window. In that mode
//! notifications are deferred briefly instead of forcing a topmost window over the game.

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
    use std::cell::{Cell, RefCell};
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use std::sync::{mpsc, Arc};
    use std::time::{Duration, Instant};

    use audioflow_core::events::{CoreEvent, HudNoticeKind};
    use audioflow_core::hud_render::{
        hud_bitmap_dimensions, render_hud_bitmap_with_backdrop, HudBackdrop, HudBitmap,
        HudRenderOptions,
    };
    use audioflow_core::{lock_unpoison, logger, AppState};
    use windows::core::{w, HRESULT, PCSTR, PCWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
    use windows::Win32::Graphics::Dwm::{
        DwmFlush, DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE,
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
    };
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC,
        GetDeviceCaps, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, ReleaseDC,
        SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HMONITOR, LOGPIXELSX, MONITORINFO,
        MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, SRCCOPY,
    };
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryA};
    use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetForegroundWindow,
        GetMessageW, GetSystemMetrics, KillTimer, PostMessageW, RegisterClassW, SetTimer,
        SetWindowPos, ShowWindow, SystemParametersInfoW, TranslateMessage, UpdateLayeredWindow,
        HWND_TOPMOST, MA_NOACTIVATE, MSG, SM_CXSCREEN, SM_CYSCREEN, SPI_GETCLIENTAREAANIMATION,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE,
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, ULW_ALPHA, WM_APP, WM_MOUSEACTIVATE, WM_TIMER,
        WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_EX_TRANSPARENT, WS_POPUP,
    };

    use crate::app::AudioFlowApp;
    use crate::i18n::t;

    const WM_HUD_WAKE: u32 = WM_APP + 11;
    const HUD_TIMER_ID: usize = 0xAF01;
    const HUD_FULLSCREEN_TIMER_ID: usize = 0xAF02;
    const FULLSCREEN_POLL_MS: u32 = 250;
    const DEFERRED_HUD_TTL_MS: u128 = 5_000;
    const FADE_IN_MS: f32 = 120.0;
    const FADE_OUT_MS: f32 = 180.0;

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
        backdrop: Option<HudBackdrop>,
        phase: HudPhase,
        phase_started: Instant,
        start_alpha: f32,
        current_alpha: f32,
        hold_ms: f32,
        dpi_scale: f32,
        position_bottom: bool,
        base_x: i32,
        base_y: i32,
        reduce_motion: bool,
        last_drawn_alpha: Option<u8>,
        composite_error_logged: bool,
    }

    struct PreviousHud {
        alpha: f32,
        backdrop: Option<HudBackdrop>,
        dpi_scale: f32,
        position_bottom: bool,
        base_x: i32,
        base_y: i32,
    }

    struct DeferredHud {
        message: HudMessage,
        queued_at: Instant,
    }

    impl Drop for ActiveHud {
        fn drop(&mut self) {
            if !self.dib.is_invalid() {
                unsafe {
                    let _ = DeleteObject(self.dib.into());
                }
            }
        }
    }

    thread_local! {
        static HUD_RX: RefCell<Option<mpsc::Receiver<HudMessage>>> = const { RefCell::new(None) };
        static HUD_ACTIVE: RefCell<Option<ActiveHud>> = const { RefCell::new(None) };
        static HUD_DEFERRED: RefCell<Option<DeferredHud>> = const { RefCell::new(None) };
        static HUD_FULLSCREEN_LOGGED: Cell<bool> = const { Cell::new(false) };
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
            let hdc = GetDC(None);
            let hbm_res = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0);
            ReleaseDC(None, hdc);
            let hbm = hbm_res.ok()?;
            if bits.is_null() {
                let _ = DeleteObject(hbm.into());
                return None;
            }
            std::ptr::copy_nonoverlapping(bmp.bgra.as_ptr(), bits as *mut u8, expected_len);
            Some(hbm)
        }
    }

    fn capture_hud_backdrop(x: i32, y: i32, width: u32, height: u32) -> Option<HudBackdrop> {
        let expected_len = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if expected_len == 0 {
            return None;
        }

        unsafe {
            let screen_dc = GetDC(None);
            if screen_dc.0.is_null() {
                return None;
            }
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            if mem_dc.0.is_null() {
                ReleaseDC(None, screen_dc);
                return None;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = null_mut();
            let dib = CreateDIBSection(Some(screen_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0);
            let hbm = match dib {
                Ok(hbm) if !bits.is_null() => hbm,
                Ok(hbm) => {
                    let _ = DeleteObject(hbm.into());
                    let _ = DeleteDC(mem_dc);
                    ReleaseDC(None, screen_dc);
                    return None;
                }
                Err(_) => {
                    let _ = DeleteDC(mem_dc);
                    ReleaseDC(None, screen_dc);
                    return None;
                }
            };

            let old_obj = SelectObject(mem_dc, hbm.into());
            let copied = BitBlt(
                mem_dc,
                0,
                0,
                width as i32,
                height as i32,
                Some(screen_dc),
                x,
                y,
                SRCCOPY,
            )
            .is_ok();
            let _ = GdiFlush();
            SelectObject(mem_dc, old_obj);

            let mut bgra = if copied {
                std::slice::from_raw_parts(bits as *const u8, expected_len).to_vec()
            } else {
                Vec::new()
            };
            let _ = DeleteObject(hbm.into());
            let _ = DeleteDC(mem_dc);
            ReleaseDC(None, screen_dc);

            if bgra.is_empty() {
                return None;
            }
            for pixel in bgra.as_chunks_mut::<4>().0 {
                pixel[3] = 255;
            }
            Some(HudBackdrop {
                width,
                height,
                bgra,
            })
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
                    let shcore =
                        LoadLibraryA(PCSTR::from_raw(c"shcore.dll".as_ptr().cast())).ok()?;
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
                let screen_dc = GetDC(None);
                let fallback = if screen_dc.0.is_null() {
                    96
                } else {
                    GetDeviceCaps(Some(screen_dc), LOGPIXELSX).max(96) as u32
                };
                if !screen_dc.0.is_null() {
                    ReleaseDC(None, screen_dc);
                }
                dpi_x = fallback;
            }
            let dpi_scale = (dpi_x as f32 / 96.0).clamp(1.0, 4.0);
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

    fn exclusive_fullscreen_active() -> bool {
        unsafe {
            SHQueryUserNotificationState()
                .map(|state| state == QUNS_RUNNING_D3D_FULL_SCREEN)
                .unwrap_or(false)
        }
    }

    fn hide_active_hud(hwnd: HWND) {
        HUD_ACTIVE.with(|cell| {
            *cell.borrow_mut() = None;
        });
        unsafe {
            let _ = KillTimer(Some(hwnd), HUD_TIMER_ID);
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }

    fn cancel_deferred_hud(hwnd: HWND) {
        let had_deferred = HUD_DEFERRED.with(|cell| cell.borrow_mut().take().is_some());
        if had_deferred {
            unsafe {
                let _ = KillTimer(Some(hwnd), HUD_FULLSCREEN_TIMER_ID);
            }
        }
        HUD_FULLSCREEN_LOGGED.with(|logged| logged.set(false));
    }

    fn defer_hud(hwnd: HWND, message: HudMessage) {
        hide_active_hud(hwnd);
        HUD_DEFERRED.with(|cell| {
            *cell.borrow_mut() = Some(DeferredHud {
                message,
                queued_at: Instant::now(),
            });
        });
        if !HUD_FULLSCREEN_LOGGED.with(|logged| logged.replace(true)) {
            logger::info(
                "hud",
                "D3D exclusive fullscreen detected; HUD notifications deferred",
            );
        }
        unsafe {
            let _ = SetTimer(Some(hwnd), HUD_FULLSCREEN_TIMER_ID, FULLSCREEN_POLL_MS, None);
        }
    }

    fn show_or_defer_hud(hwnd: HWND, message: HudMessage) {
        if exclusive_fullscreen_active() {
            defer_hud(hwnd, message);
        } else {
            cancel_deferred_hud(hwnd);
            show_next_hud(hwnd, message);
        }
    }

    fn poll_deferred_hud(hwnd: HWND) {
        if exclusive_fullscreen_active() {
            if HUD_ACTIVE.with(|cell| cell.borrow().is_some()) {
                hide_active_hud(hwnd);
                logger::info("hud", "hid active HUD after exclusive fullscreen began");
            }
            let has_deferred = HUD_DEFERRED.with(|cell| cell.borrow().is_some());
            if !has_deferred {
                unsafe {
                    let _ = KillTimer(Some(hwnd), HUD_FULLSCREEN_TIMER_ID);
                }
            }
            return;
        }
        let Some(deferred) = HUD_DEFERRED.with(|cell| cell.borrow_mut().take()) else {
            if HUD_ACTIVE.with(|cell| cell.borrow().is_none()) {
                unsafe {
                    let _ = KillTimer(Some(hwnd), HUD_FULLSCREEN_TIMER_ID);
                }
            }
            return;
        };
        unsafe {
            let _ = KillTimer(Some(hwnd), HUD_FULLSCREEN_TIMER_ID);
        }
        HUD_FULLSCREEN_LOGGED.with(|logged| logged.set(false));
        if deferred.queued_at.elapsed().as_millis() > DEFERRED_HUD_TTL_MS {
            logger::info(
                "hud",
                "discarded stale HUD notification after exclusive fullscreen",
            );
            return;
        }
        logger::info(
            "hud",
            "exclusive fullscreen ended; showing deferred HUD notification",
        );
        show_next_hud(hwnd, deferred.message);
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

    fn composite_hud(hwnd: HWND, hud: &mut ActiveHud, alpha: u8, force: bool) {
        if !force && hud.last_drawn_alpha == Some(alpha) {
            return;
        }
        let result = unsafe {
            let screen_dc = GetDC(None);
            if screen_dc.0.is_null() {
                return;
            }
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            if mem_dc.0.is_null() {
                ReleaseDC(None, screen_dc);
                return;
            }
            let old_obj = SelectObject(mem_dc, hud.dib.into());

            let pt_src = POINT { x: 0, y: 0 };
            let pt_dst = POINT {
                x: hud.base_x,
                y: hud.base_y,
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
            let result = UpdateLayeredWindow(
                hwnd,
                Some(screen_dc),
                Some(&pt_dst),
                Some(&sz),
                Some(mem_dc),
                Some(&pt_src),
                windows::Win32::Foundation::COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            SelectObject(mem_dc, old_obj);
            let _ = DeleteDC(mem_dc);
            ReleaseDC(None, screen_dc);
            result
        };
        match result {
            Ok(()) => {
                hud.last_drawn_alpha = Some(alpha);
                hud.composite_error_logged = false;
            }
            Err(error) => {
                // Leave last_drawn_alpha untouched so the next tick retries,
                // but log once per failure streak instead of spamming at 60 Hz.
                if !hud.composite_error_logged {
                    hud.composite_error_logged = true;
                    logger::record(
                        "WARN",
                        "hud",
                        &format!("UpdateLayeredWindow failed: {error}"),
                    );
                }
            }
        }
    }

    fn show_next_hud(hwnd: HWND, msg: HudMessage) {
        let mut previous = HUD_ACTIVE.with(|cell| {
            let mut slot = cell.borrow_mut();
            slot.as_mut().map(|prev| PreviousHud {
                alpha: prev.current_alpha,
                backdrop: prev.backdrop.take(),
                dpi_scale: prev.dpi_scale,
                position_bottom: prev.position_bottom,
                base_x: prev.base_x,
                base_y: prev.base_y,
            })
        });
        let was_visible = previous.is_some();
        // Always query the active monitor so a new notice on another display
        // (different work area / DPI) never reuses the previous anchor.
        let (work, dpi_scale) = query_active_monitor_work_and_dpi();
        let options = HudRenderOptions {
            title: msg.title,
            subtitle: msg.subtitle,
            badge: msg.badge,
            kind: msg.kind,
            dark: msg.dark,
            dpi_scale,
            accent_color: msg.accent_color,
        };
        let (bitmap_width, bitmap_height, pad) = hud_bitmap_dimensions(dpi_scale);
        let work_w = (work.right - work.left).max(320);
        let visual_w = bitmap_width as i32 - (pad as i32 * 2);
        let visual_h = bitmap_height as i32 - (pad as i32 * 2);
        let margin = (32.0 * dpi_scale).round() as i32;
        let x = work.left + (work_w - visual_w) / 2 - pad as i32;
        let y = if msg.position_bottom {
            work.bottom - visual_h - margin - pad as i32
        } else {
            work.top + margin - pad as i32
        };
        let can_reuse = previous.as_ref().is_some_and(|prev| {
            prev.position_bottom == msg.position_bottom
                && (prev.dpi_scale - dpi_scale).abs() < 0.001
                && prev.base_x == x
                && prev.base_y == y
        });

        let mut hidden_for_capture = false;
        let (base_x, base_y, captured_backdrop) = if can_reuse {
            let prev = previous.as_ref().expect("reuse requires an active HUD");
            (prev.base_x, prev.base_y, None)
        } else {
            if was_visible {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    let _ = DwmFlush();
                }
                hidden_for_capture = true;
            }
            let captured = capture_hud_backdrop(x, y, bitmap_width, bitmap_height);
            (x, y, captured)
        };
        let backdrop = if can_reuse {
            previous.as_mut().and_then(|prev| prev.backdrop.take())
        } else {
            captured_backdrop
        };
        let Some(bitmap) = render_hud_bitmap_with_backdrop(&options, backdrop.as_ref()) else {
            hide_active_hud(hwnd);
            return;
        };
        let Some(dib) = create_dib_from_bitmap(&bitmap) else {
            hide_active_hud(hwnd);
            return;
        };

        let reduce_motion = system_reduce_motion();
        let (phase, start_alpha) = if reduce_motion {
            (HudPhase::Hold, 1.0)
        } else if can_reuse {
            match previous.as_ref().map(|prev| prev.alpha).unwrap_or(0.04) {
                alpha if alpha >= 0.92 => (HudPhase::Hold, 1.0),
                alpha => (HudPhase::FadeIn, alpha.clamp(0.05, 0.95)),
            }
        } else {
            (HudPhase::FadeIn, 0.04)
        };

        let mut active = ActiveHud {
            bitmap,
            dib,
            backdrop,
            phase,
            phase_started: Instant::now(),
            start_alpha,
            current_alpha: start_alpha,
            hold_ms: msg.hold_ms.clamp(600.0, 5000.0),
            dpi_scale,
            position_bottom: msg.position_bottom,
            base_x,
            base_y,
            reduce_motion,
            last_drawn_alpha: None,
            composite_error_logged: false,
        };

        let init_alpha = (start_alpha * 255.0).round().clamp(1.0, 255.0) as u8;
        composite_hud(hwnd, &mut active, init_alpha, true);

        let initial_timer_ms = match active.phase {
            HudPhase::Hold => active.hold_ms.round().max(16.0) as u32,
            HudPhase::FadeIn | HudPhase::FadeOut => 16,
        };
        unsafe {
            if !was_visible || hidden_for_capture {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                );
            }
            let _ = SetTimer(Some(hwnd), HUD_TIMER_ID, initial_timer_ms, None);
            let _ = SetTimer(Some(hwnd), HUD_FULLSCREEN_TIMER_ID, FULLSCREEN_POLL_MS, None);
        }
        HUD_ACTIVE.with(|cell| {
            *cell.borrow_mut() = Some(active);
        });
    }

    fn tick_hud(hwnd: HWND) {
        let mut hide = false;
        let mut next_timer_ms: Option<u32> = None;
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
                    let a = (hud.current_alpha * 255.0).round().clamp(1.0, 255.0) as u8;
                    composite_hud(hwnd, hud, a, false);
                    if t >= 1.0 {
                        hud.phase = HudPhase::Hold;
                        hud.phase_started = Instant::now();
                        hud.current_alpha = 1.0;
                        composite_hud(hwnd, hud, 255, false);
                        // Switch from 60Hz animation ticks to a single timer for Hold duration.
                        next_timer_ms = Some(hud.hold_ms.round().max(16.0) as u32);
                    }
                }
                HudPhase::Hold => {
                    if elapsed >= hud.hold_ms {
                        hud.phase = HudPhase::FadeOut;
                        hud.phase_started = Instant::now();
                        next_timer_ms = Some(16);
                    } else {
                        next_timer_ms = Some((hud.hold_ms - elapsed).ceil().max(16.0) as u32);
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
                    hud.current_alpha = 1.0 - ease_in;
                    let a = (hud.current_alpha * 255.0).round().clamp(1.0, 255.0) as u8;
                    composite_hud(hwnd, hud, a, false);
                }
            }
        });
        if hide {
            unsafe {
                let _ = KillTimer(Some(hwnd), HUD_TIMER_ID);
                let _ = KillTimer(Some(hwnd), HUD_FULLSCREEN_TIMER_ID);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        } else if let Some(ms) = next_timer_ms {
            unsafe {
                let _ = SetTimer(Some(hwnd), HUD_TIMER_ID, ms, None);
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
                    show_or_defer_hud(hwnd, m);
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == HUD_TIMER_ID => {
                tick_hud(hwnd);
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == HUD_FULLSCREEN_TIMER_ID => {
                poll_deferred_hud(hwnd);
                LRESULT(0)
            }
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    pub fn spawn(state: Arc<AppState>) {
        let (tx, rx) = mpsc::channel::<HudMessage>();
        let (hwnd_tx, hwnd_rx) = mpsc::channel::<isize>();
        let sub = state.events.subscribe_matching(|ev| {
            matches!(
                ev,
                CoreEvent::HudNotice { .. } | CoreEvent::ProcessProfileSwitched(_)
            )
        });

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
                Some(hinstance.into()),
                None,
            ) {
                Ok(h) => h,
                Err(err) => {
                    logger::record(
                        "WARN",
                        "hud",
                        &format!("failed to create HUD window: {err}"),
                    );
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
            let raw_hwnd = hwnd_rx.recv_timeout(Duration::from_secs(5)).unwrap_or(0);
            if raw_hwnd == 0 {
                return;
            }
            let hwnd = HWND(raw_hwnd as *mut c_void);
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
                            let lang = cfg.language.as_str();
                            let subtitle = match subtitle.as_str() {
                                "Default Output" => t(lang, "hudDefaultOutput").to_string(),
                                "Fallback Output" => t(lang, "hudFallbackOutput").to_string(),
                                _ => subtitle,
                            };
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
                                    (
                                        t(lang, "hudRestoredPrev").to_string(),
                                        Some("AUTO".to_string()),
                                    )
                                }
                            } else {
                                (
                                    sw.profile_name.unwrap_or_else(|| {
                                        t(lang, "toastProfileApplied").to_string()
                                    }),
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
                            let _ = PostMessageW(Some(hwnd), WM_HUD_WAKE, WPARAM(0), LPARAM(0));
                        }
                    }
                }
            }
        });
    }
}
