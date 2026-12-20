//! Native non-activating Win32 layered floating HUD overlay.
//!
//! Renders offscreen premultiplied BGRA pills via `audioflow_core::hud_render` and composites them
//! with `UpdateLayeredWindow` (`WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW`)
//! so fullscreen borderless games and active text inputs never lose focus.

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

    use audioflow_core::events::CoreEvent;
    use audioflow_core::hud_render::{render_hud_bitmap, HudBitmap, HudRenderOptions};
    use audioflow_core::{lock_unpoison, logger, AppState};
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
        GetDeviceCaps, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER,
        BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, LOGPIXELSX,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, GetSystemMetrics,
        KillTimer, PostMessageW, RegisterClassW, SetTimer, ShowWindow, TranslateMessage,
        UpdateLayeredWindow, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA,
        WM_APP, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };

    use crate::app::AudioFlowApp;
    use crate::i18n::t;

    const WM_HUD_WAKE: u32 = WM_APP + 11;
    const HUD_TIMER_ID: usize = 0xAF01;
    const FADE_IN_MS: f32 = 130.0;
    const FADE_OUT_MS: f32 = 260.0;

    struct HudMessage {
        title: String,
        subtitle: String,
        badge: Option<String>,
        dark: bool,
        position_bottom: bool,
        hold_ms: f32,
    }

    struct ActiveHud {
        bitmap: HudBitmap,
        dib: HBITMAP,
        started: Instant,
        hold_ms: f32,
        x: i32,
        y: i32,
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

    fn composite_hud(hwnd: HWND, hud: &ActiveHud, alpha: u8) {
        unsafe {
            let screen_dc = GetDC(HWND(null_mut()));
            let mem_dc = CreateCompatibleDC(screen_dc);
            let old_obj = SelectObject(mem_dc, hud.dib);

            let pt_src = POINT { x: 0, y: 0 };
            let pt_dst = POINT { x: hud.x, y: hud.y };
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
    }

    fn show_next_hud(hwnd: HWND, msg: HudMessage) {
        let (dpi_scale, screen_width, screen_height) = unsafe {
            let screen_dc = GetDC(HWND(null_mut()));
            let dpi = if screen_dc.0.is_null() {
                96
            } else {
                GetDeviceCaps(screen_dc, LOGPIXELSX)
            };
            if !screen_dc.0.is_null() {
                ReleaseDC(HWND(null_mut()), screen_dc);
            }
            (
                (dpi.max(96) as f32 / 96.0).clamp(1.0, 2.5),
                GetSystemMetrics(SM_CXSCREEN).max(800),
                GetSystemMetrics(SM_CYSCREEN).max(600),
            )
        };
        let Some(bitmap) = render_hud_bitmap(&HudRenderOptions {
            title: msg.title,
            subtitle: msg.subtitle,
            badge: msg.badge,
            dark: msg.dark,
            dpi_scale,
        }) else {
            return;
        };
        let Some(dib) = create_dib_from_bitmap(&bitmap) else {
            return;
        };
        let (x, y) = {
            let x = (screen_width - bitmap.width as i32) / 2;
            let y = if msg.position_bottom {
                screen_height - bitmap.height as i32 - (84.0 * dpi_scale).round() as i32
            } else {
                (44.0 * dpi_scale).round() as i32
            };
            (x, y)
        };
        let active = ActiveHud {
            bitmap,
            dib,
            started: Instant::now(),
            hold_ms: msg.hold_ms.clamp(600.0, 5000.0),
            x,
            y,
        };
        composite_hud(hwnd, &active, 16);
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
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
            let elapsed = hud.started.elapsed().as_secs_f32() * 1000.0;
            let hold_ms = hud.hold_ms;
            let total = FADE_IN_MS + hold_ms + FADE_OUT_MS;
            if elapsed >= total {
                hide = true;
                *slot = None;
                return;
            }
            let alpha_f = if elapsed < FADE_IN_MS {
                let t = (elapsed / FADE_IN_MS).clamp(0.0, 1.0);
                1.0 - (1.0 - t) * (1.0 - t)
            } else if elapsed < FADE_IN_MS + hold_ms {
                1.0
            } else {
                let t = ((elapsed - FADE_IN_MS - hold_ms) / FADE_OUT_MS).clamp(0.0, 1.0);
                1.0 - t * t
            };
            let alpha = (alpha_f * 255.0).round().clamp(1.0, 255.0) as u8;
            composite_hud(hwnd, hud, alpha);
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
                let position_bottom = cfg.hud_position == "bottom";
                let hold_ms = cfg.hud_duration_ms.clamp(800, 5000) as f32;
                let payload = match ev {
                    CoreEvent::HudNotice {
                        title,
                        subtitle,
                        badge,
                        is_auto,
                    } => {
                        if is_auto && !cfg.hud_on_auto_switch {
                            None
                        } else {
                            Some(HudMessage {
                                title,
                                subtitle,
                                badge,
                                dark,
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
                                dark,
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
