use audioflow_core::storage;
use gpui_kit::{App, Styled, Window, WindowBackgroundAppearance};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[cfg(windows)]
const SYSTEM_BACKDROP_BUILD: u32 = 22621;
#[cfg(windows)]
const LEGACY_ACRYLIC_BUILD: u32 = 17763;

pub fn window_hwnd_raw(window: &Window) -> Option<isize> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// Returns the initial GPUI `WindowBackgroundAppearance` for `WindowOptions`.
///
/// The actual OS backdrop (including `DWMSBT_TRANSIENTWINDOW` for Win11 Acrylic,
/// dark-mode frame sync, and `gpui_base::Root` surface transparency) is finalized
/// through the single unified [`apply_window_material`] entry point.
pub fn initial_background_for_material(material: &str) -> WindowBackgroundAppearance {
    if !is_material_supported(material) {
        return WindowBackgroundAppearance::Opaque;
    }
    match material {
        "mica" => WindowBackgroundAppearance::MicaBackdrop,
        "tabbed" => WindowBackgroundAppearance::MicaAltBackdrop,
        "acrylic" => WindowBackgroundAppearance::Blurred,
        _ => WindowBackgroundAppearance::Opaque,
    }
}

/// Checks whether the current Windows environment can actually composite the
/// requested native backdrop material (Windows build, DWM composition enabled,
/// non-RDP session, and Windows "Transparency effects" enabled).
#[cfg(windows)]
pub fn is_material_supported(material: &str) -> bool {
    if material == "none" {
        return false;
    }
    if !dwm_composition_enabled() || is_remote_session() || !transparency_effects_enabled() {
        return false;
    }
    let build = windows_build_number();
    match material {
        "mica" | "tabbed" => build >= SYSTEM_BACKDROP_BUILD,
        "acrylic" => build >= LEGACY_ACRYLIC_BUILD,
        _ => false,
    }
}

#[cfg(not(windows))]
pub fn is_material_supported(_material: &str) -> bool {
    false
}

/// Single unified entry point for applying the window's native backdrop material
/// and synchronizing `gpui_base::Root`'s surface background.
///
/// Returns `true` if a native translucent backdrop is actually active on the
/// window, or `false` when using solid `none` or when native backdrop is
/// unavailable/failed (so the UI safely falls back to solid chrome instead of
/// rendering black transparent holes).
#[cfg(windows)]
const APP_ICON_ICO: &[u8] = include_bytes!("../../../../assets/icons/icon.ico");

/// Syncs Win32 native popup menus (including the system tray context menu) to
/// Windows 11 Dark / Light mode using `uxtheme.dll` ordinals 135 (`SetPreferredAppMode`)
/// and 136 (`FlushMenuThemes`).
#[cfg(windows)]
pub fn sync_native_menu_theme(theme: &str) {
    use std::sync::OnceLock;
    use windows::core::PCSTR;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};

    // PreferredAppMode: 0 = Default, 1 = AllowDark (follow system), 2 = ForceDark, 3 = ForceLight
    let mode: i32 = match theme {
        "dark" => 2,
        "light" => 3,
        _ => 1,
    };

    type SetPreferredAppModeFn = unsafe extern "system" fn(i32) -> i32;
    type FlushMenuThemesFn = unsafe extern "system" fn();
    static UXTHEME_FNS: OnceLock<Option<(SetPreferredAppModeFn, FlushMenuThemesFn)>> =
        OnceLock::new();

    let fns = *UXTHEME_FNS.get_or_init(|| unsafe {
        let uxtheme = LoadLibraryA(PCSTR::from_raw(c"uxtheme.dll".as_ptr().cast())).ok()?;
        let p135 = GetProcAddress(uxtheme, PCSTR::from_raw(135usize as *const u8))?;
        let p136 = GetProcAddress(uxtheme, PCSTR::from_raw(136usize as *const u8))?;
        Some((
            std::mem::transmute::<unsafe extern "system" fn() -> isize, SetPreferredAppModeFn>(
                p135,
            ),
            std::mem::transmute::<unsafe extern "system" fn() -> isize, FlushMenuThemesFn>(p136),
        ))
    });
    if let Some((set_mode, flush)) = fns {
        unsafe {
            let _ = set_mode(mode);
            flush();
        }
    }
}

#[cfg(not(windows))]
pub fn sync_native_menu_theme(_theme: &str) {}

/// Applies AudioFlow's embedded multi-resolution `.ico` directly to the main HWND
/// via `WM_SETICON` (`ICON_BIG` + `ICON_SMALL`) so the Windows Taskbar and Alt+Tab
/// switcher always show the AudioFlow icon instead of the default system icon.
#[cfg(windows)]
pub fn apply_window_icon(hwnd_raw: isize) {
    use std::sync::OnceLock;
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateIconFromResourceEx, SendMessageW, ICON_BIG, ICON_SMALL, LR_DEFAULTCOLOR, WM_SETICON,
    };

    if hwnd_raw == 0 {
        return;
    }

    static ICONS: OnceLock<(isize, isize)> = OnceLock::new();
    let &(big_raw, small_raw) = ICONS.get_or_init(|| {
        let make = |target: u32| -> isize {
            let Some((slice, w, h)) = pick_ico_entry(APP_ICON_ICO, target) else {
                return 0;
            };
            unsafe {
                CreateIconFromResourceEx(
                    slice,
                    true,
                    0x0003_0000,
                    w as i32,
                    h as i32,
                    LR_DEFAULTCOLOR,
                )
                .map(|hicon| hicon.0 as isize)
                .unwrap_or(0)
            }
        };
        (make(48), make(16))
    });

    let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
    unsafe {
        if big_raw != 0 {
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_BIG as usize)),
                Some(LPARAM(big_raw)),
            );
        }
        if small_raw != 0 {
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_SMALL as usize)),
                Some(LPARAM(small_raw)),
            );
        }
    }
}

#[cfg(windows)]
fn pick_ico_entry(ico: &[u8], target_px: u32) -> Option<(&[u8], u32, u32)> {
    if ico.len() < 6 {
        return None;
    }
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let mut best: Option<(u32, &[u8], u32, u32)> = None;
    for i in 0..count {
        let base = 6 + i * 16;
        if base + 16 > ico.len() {
            break;
        }
        let w = match ico[base] {
            0 => 256u32,
            v => v as u32,
        };
        let h = match ico[base + 1] {
            0 => 256u32,
            v => v as u32,
        };
        let size =
            u32::from_le_bytes([ico[base + 8], ico[base + 9], ico[base + 10], ico[base + 11]])
                as usize;
        let offset = u32::from_le_bytes([
            ico[base + 12],
            ico[base + 13],
            ico[base + 14],
            ico[base + 15],
        ]) as usize;
        if offset.checked_add(size).is_none_or(|end| end > ico.len()) {
            continue;
        }
        // Prefer exact or slightly larger icon so Windows scales down cleanly
        let score = if w >= target_px {
            w - target_px
        } else {
            (target_px - w) + 1000
        };
        if best.is_none_or(|(b_score, _, _, _)| score < b_score) {
            best = Some((score, &ico[offset..offset + size], w, h));
        }
    }
    best.map(|(_, data, w, h)| (data, w, h))
}

#[cfg(not(windows))]
pub fn apply_window_icon(_hwnd_raw: isize) {}

pub fn apply_window_material(
    window: &mut Window,
    theme: &str,
    material: &str,
    cx: &mut App,
) -> bool {
    sync_native_menu_theme(theme);
    let active = apply_window_material_platform(window, theme, material);
    sync_root_surface_background(window, active, cx);
    active
}

/// Lightweight dark-mode sync when only the theme changes (chrome material unchanged).
/// Updates Win32 native popup menus and `DWMWA_USE_IMMERSIVE_DARK_MODE` without
/// clearing `AccentPolicy` or re-applying `DWMWA_SYSTEMBACKDROP_TYPE`, preventing
/// Mica / Tabbed / Acrylic titlebar & sidebar flashes.
pub fn sync_window_dark_mode(window: &Window, theme: &str) {
    sync_native_menu_theme(theme);
    sync_window_dark_mode_platform(window, theme);
}

#[cfg(windows)]
unsafe fn set_dwm_immersive_dark_mode(
    hwnd: windows::Win32::Foundation::HWND,
    theme: &str,
) -> bool {
    use std::mem::size_of;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWINDOWATTRIBUTE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    };

    let is_dark = match theme {
        "light" => false,
        "dark" => true,
        _ => storage::is_windows_dark_theme(),
    };
    let dark_val: u32 = u32::from(is_dark);
    if DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        (&dark_val as *const u32).cast(),
        size_of::<u32>() as u32,
    )
    .is_err()
    {
        // Windows 10 1809–1909 used undocumented attribute ID 19 before 20 was standardized.
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(19),
            (&dark_val as *const u32).cast(),
            size_of::<u32>() as u32,
        );
    }
    is_dark
}

#[cfg(windows)]
fn sync_window_dark_mode_platform(window: &Window, theme: &str) {
    use windows::Win32::Foundation::HWND;

    let Some(hwnd_raw) = window_hwnd_raw(window) else {
        return;
    };
    if hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
    unsafe {
        set_dwm_immersive_dark_mode(hwnd, theme);
    }
}

#[cfg(not(windows))]
fn sync_window_dark_mode_platform(_window: &Window, _theme: &str) {}

/// Overrides `gpui-component`'s `WindowStateHost::style` (which paints an opaque
/// `cx.theme().tokens.background` `#09090b` quad onto `gpui_base::Root`) so that
/// transparent TitleBar/Sidebar regions actually expose the native DWM backdrop
/// behind the DirectComposition swap chain.
pub fn sync_root_surface_background(window: &mut Window, backdrop_active: bool, cx: &mut App) {
    let apply = move |window: &mut Window, cx: &mut App| {
        if let Some(root) = window.root::<gpui_kit::base::Root>().flatten() {
            root.update(cx, |root, cx| {
                root.style().background = if backdrop_active {
                    Some(gpui_kit::transparent_black().into())
                } else {
                    None
                };
                cx.notify();
            });
        }
    };

    if window.root::<gpui_kit::base::Root>().flatten().is_some() {
        apply(window, cx);
    } else {
        // During `gpui_kit::open_window`'s build closure, `Root` is mounted right
        // after the closure returns; defer once so it runs before the first paint.
        window.defer(cx, apply);
    }
}

#[cfg(windows)]
fn apply_window_material_platform(window: &Window, theme: &str, material: &str) -> bool {
    use std::mem::size_of;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMSBT_AUTO, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    };

    let Some(hwnd_raw) = window_hwnd_raw(window) else {
        window.set_background_appearance(WindowBackgroundAppearance::Opaque);
        return false;
    };
    if hwnd_raw == 0 {
        window.set_background_appearance(WindowBackgroundAppearance::Opaque);
        return false;
    }

    let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
    let build = windows_build_number();
    let has_system_backdrop = build >= SYSTEM_BACKDROP_BUILD;

    let is_dark = unsafe {
        // Sync native frame theme & Windows 11 rounded corners without mutating
        // GWL_STYLE (WS_CAPTION) or calling DwmExtendFrameIntoClientArea(-1),
        // which conflict with GPUI's borderless DirectComposition window.
        let is_dark = set_dwm_immersive_dark_mode(hwnd, theme);
        let corner: i32 = DWMWCP_ROUND.0;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const i32).cast(),
            size_of::<i32>() as u32,
        );
        is_dark
    };

    if material == "none" || !is_material_supported(material) {
        window.set_background_appearance(WindowBackgroundAppearance::Opaque);
        if has_system_backdrop {
            let auto_val: i32 = DWMSBT_AUTO.0;
            unsafe {
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE,
                    (&auto_val as *const i32).cast(),
                    size_of::<i32>() as u32,
                );
            }
        }
        audioflow_core::logger::info(
            "dwm",
            &format!(
                "material={material} dark={is_dark} build={build} active=false (opaque/fallback)"
            ),
        );
        return false;
    }

    let active = match material {
        "mica" => {
            // Clear any legacy AccentPolicy first so only the DWM system backdrop draws,
            // then let GPUI set DWMSBT_MAINWINDOW once and clear D3D11 to transparent alpha.
            clear_accent_policy(hwnd);
            window.set_background_appearance(WindowBackgroundAppearance::MicaBackdrop);
            true
        }
        "tabbed" => {
            clear_accent_policy(hwnd);
            window.set_background_appearance(WindowBackgroundAppearance::MicaAltBackdrop);
            true
        }
        "acrylic" => {
            if has_system_backdrop {
                // Keep GPUI on its transparent D3D11 clear path via Blurred (never Mica),
                // then drop the legacy AccentPolicy and apply native Win11 DWMSBT_TRANSIENTWINDOW
                // (matching gpui-fast-windows's proven acrylic path).
                window.set_background_appearance(WindowBackgroundAppearance::Blurred);
                clear_accent_policy(hwnd);
                let acrylic_val: i32 = DWMSBT_TRANSIENTWINDOW.0;
                let ok = unsafe {
                    DwmSetWindowAttribute(
                        hwnd,
                        DWMWA_SYSTEMBACKDROP_TYPE,
                        (&acrylic_val as *const i32).cast(),
                        size_of::<i32>() as u32,
                    )
                    .is_ok()
                };
                if !ok {
                    window.set_background_appearance(WindowBackgroundAppearance::Opaque);
                }
                ok
            } else {
                // Windows 10 / pre-22H2 fallback: GPUI's built-in AccentPolicy acrylic blur.
                window.set_background_appearance(WindowBackgroundAppearance::Blurred);
                true
            }
        }
        _ => {
            window.set_background_appearance(WindowBackgroundAppearance::Opaque);
            false
        }
    };

    audioflow_core::logger::info(
        "dwm",
        &format!("material={material} dark={is_dark} build={build} active={active}"),
    );
    active
}

#[cfg(not(windows))]
fn apply_window_material_platform(window: &Window, _theme: &str, _material: &str) -> bool {
    window.set_background_appearance(WindowBackgroundAppearance::Opaque);
    false
}

#[cfg(windows)]
fn clear_accent_policy(hwnd: windows::Win32::Foundation::HWND) {
    use windows::core::{BOOL, PCSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};

    #[repr(C)]
    struct AccentPolicy {
        accent_state: u32,
        accent_flags: u32,
        gradient_color: u32,
        animation_id: u32,
    }
    #[repr(C)]
    struct WindowCompositionAttribData {
        attrib: u32,
        pv_data: *mut core::ffi::c_void,
        cb_data: usize,
    }

    unsafe {
        type SetWcaFn = unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> BOOL;
        let Ok(user32) = GetModuleHandleA(PCSTR::from_raw(c"user32.dll".as_ptr().cast())) else {
            return;
        };
        let Some(proc) = GetProcAddress(
            user32,
            PCSTR::from_raw(c"SetWindowCompositionAttribute".as_ptr().cast()),
        ) else {
            return;
        };
        let set_wca: SetWcaFn = std::mem::transmute(proc);
        let accent = AccentPolicy {
            accent_state: 0, // ACCENT_DISABLED
            accent_flags: 2,
            gradient_color: 0,
            animation_id: 0,
        };
        let mut data = WindowCompositionAttribData {
            attrib: 0x13, // WCA_ACCENT_POLICY
            pv_data: (&accent as *const AccentPolicy) as *mut core::ffi::c_void,
            cb_data: std::mem::size_of::<AccentPolicy>(),
        };
        let _ = set_wca(hwnd, &mut data);
    }
}

#[cfg(windows)]
fn windows_build_number() -> u32 {
    use std::sync::OnceLock;
    use windows::core::PCSTR;
    use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};

    #[repr(C)]
    struct RtlOsVersionInfoW {
        dw_os_version_info_size: u32,
        dw_major_version: u32,
        dw_minor_version: u32,
        dw_build_number: u32,
        dw_platform_id: u32,
        sz_csd_version: [u16; 128],
    }

    static BUILD: OnceLock<u32> = OnceLock::new();
    *BUILD.get_or_init(|| unsafe {
        type RtlGetVersionFn = unsafe extern "system" fn(*mut RtlOsVersionInfoW) -> i32;
        if let Ok(ntdll) = GetModuleHandleA(PCSTR::from_raw(c"ntdll.dll".as_ptr().cast())) {
            if let Some(proc) =
                GetProcAddress(ntdll, PCSTR::from_raw(c"RtlGetVersion".as_ptr().cast()))
            {
                let rtl_get_version: RtlGetVersionFn = std::mem::transmute(proc);
                let mut info = RtlOsVersionInfoW {
                    dw_os_version_info_size: std::mem::size_of::<RtlOsVersionInfoW>() as u32,
                    dw_major_version: 0,
                    dw_minor_version: 0,
                    dw_build_number: 0,
                    dw_platform_id: 0,
                    sz_csd_version: [0; 128],
                };
                if rtl_get_version(&mut info) == 0 {
                    return info.dw_build_number;
                }
            }
        }
        0
    })
}

#[cfg(windows)]
fn dwm_composition_enabled() -> bool {
    use windows::Win32::Graphics::Dwm::DwmIsCompositionEnabled;
    unsafe {
        DwmIsCompositionEnabled()
            .map(|b| b.as_bool())
            .unwrap_or(false)
    }
}

#[cfg(windows)]
fn is_remote_session() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION};
    unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 }
}

#[cfg(windows)]
fn transparency_effects_enabled() -> bool {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

    let mut val: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut val as *mut u32).cast()),
            Some(&mut size),
        )
    };
    if status.is_ok() {
        val != 0
    } else {
        true
    }
}

#[cfg(windows)]
pub fn set_always_on_top(hwnd_raw: isize, on_top: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    };

    if hwnd_raw == 0 {
        return;
    }
    unsafe {
        let _ = SetWindowPos(
            HWND(hwnd_raw as *mut core::ffi::c_void),
            Some(if on_top { HWND_TOPMOST } else { HWND_NOTOPMOST }),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

#[cfg(not(windows))]
pub fn set_always_on_top(_hwnd_raw: isize, _on_top: bool) {}

#[cfg(windows)]
pub fn is_window_visible(hwnd_raw: isize) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindowVisible};

    if hwnd_raw == 0 {
        return false;
    }
    unsafe {
        let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
        IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool()
    }
}

#[cfg(not(windows))]
pub fn is_window_visible(_hwnd_raw: isize) -> bool {
    true
}

#[cfg(windows)]
pub fn hide_window(hwnd_raw: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};

    if hwnd_raw != 0 {
        unsafe {
            let _ = ShowWindow(HWND(hwnd_raw as *mut core::ffi::c_void), SW_HIDE);
        }
    }
}

#[cfg(not(windows))]
pub fn hide_window(_hwnd_raw: isize) {}

/// Asks Windows to trim unused resident pages from the process working set when
/// the main window is hidden in the system tray.
#[cfg(windows)]
pub fn trim_process_working_set() {
    use windows::Win32::System::Memory::{
        SetProcessWorkingSetSizeEx, SETPROCESSWORKINGSETSIZEEX_FLAGS,
    };
    use windows::Win32::System::Threading::GetCurrentProcess;

    unsafe {
        let _ = SetProcessWorkingSetSizeEx(
            GetCurrentProcess(),
            usize::MAX,
            usize::MAX,
            SETPROCESSWORKINGSETSIZEEX_FLAGS(0),
        );
    }
}

#[cfg(not(windows))]
pub fn trim_process_working_set() {}

#[cfg(windows)]
pub fn show_and_focus_window(hwnd_raw: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
    };

    if hwnd_raw != 0 {
        unsafe {
            let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            } else {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

#[cfg(not(windows))]
pub fn show_and_focus_window(_hwnd_raw: isize) {}

/// Returns `true` if another visible, non-cloaked top-level window above `hwnd`
/// in Z-order overlaps `target_rect` in screen coordinates.
#[cfg(windows)]
unsafe fn is_occluded_by_foreign_window(
    hwnd: windows::Win32::Foundation::HWND,
    target_rect: &windows::Win32::Foundation::RECT,
) -> bool {
    use std::mem::size_of;
    use windows::Win32::Foundation::{COLORREF, RECT};
    use windows::Win32::Graphics::Dwm::{
        DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetLayeredWindowAttributes, GetWindow, GetWindowLongW, GetWindowRect, IsIconic,
        IsWindowVisible, GWL_EXSTYLE, GW_HWNDPREV, LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA,
        WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    };

    let mut cur = hwnd;
    for _ in 0..1024 {
        let Ok(prev) = GetWindow(cur, GW_HWNDPREV) else {
            return false;
        };
        if prev.0.is_null() {
            return false;
        }
        cur = prev;
        if !IsWindowVisible(cur).as_bool() || IsIconic(cur).as_bool() {
            continue;
        }
        let mut cloaked: u32 = 0;
        if DwmGetWindowAttribute(
            cur,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
        .is_ok()
            && cloaked != 0
        {
            continue;
        }
        let ex_style = GetWindowLongW(cur, GWL_EXSTYLE) as u32;
        if (ex_style & (WS_EX_TOOLWINDOW.0 | WS_EX_TRANSPARENT.0))
            == (WS_EX_TOOLWINDOW.0 | WS_EX_TRANSPARENT.0)
        {
            continue;
        }
        if (ex_style & WS_EX_LAYERED.0) != 0 {
            let mut key = COLORREF(0);
            let mut alpha: u8 = 255;
            let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
            if GetLayeredWindowAttributes(cur, Some(&mut key), Some(&mut alpha), Some(&mut flags))
                .is_ok()
                && (flags.0 & LWA_ALPHA.0) != 0
                && alpha == 0
            {
                continue;
            }
        }
        let mut other = RECT::default();
        let has_rect = DwmGetWindowAttribute(
            cur,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut other as *mut RECT).cast(),
            size_of::<RECT>() as u32,
        )
        .is_ok()
            || GetWindowRect(cur, &mut other).is_ok();
        if !has_rect || other.right <= other.left || other.bottom <= other.top {
            continue;
        }
        if other.left < target_rect.right
            && other.right > target_rect.left
            && other.top < target_rect.bottom
            && other.bottom > target_rect.top
        {
            return true;
        }
    }
    // Z-order walk hit the safety cap without reaching the top; conservatively
    // assume occluded so `capture_window_client_snapshot` falls back to PrintWindow.
    true
}

/// Captures the live rendered client area of the window into an opaque BGRA
/// `RenderImage` for true frame-to-frame view transitions (e.g. circular theme
/// reveal).
///
/// For translucent DWM backdrop windows (Mica / Tabbed / Acrylic), `PrintWindow`
/// only captures the HWND's DirectComposition surface (leaving transparent chrome
/// pixels as `(0, 0, 0, 0)`), which would flash black if forced opaque. When
/// fully on its monitor and unobstructed, this captures the true DWM-composited
/// pixels from the desktop DC via `BitBlt`, preserving the exact wallpaper-tinted
/// Mica/Acrylic titlebar and sidebar; otherwise it falls back to `PrintWindow`
/// composited over a matching chrome tone.
#[cfg(windows)]
pub fn capture_window_client_snapshot(
    hwnd_raw: isize,
    translucent: bool,
    was_dark: bool,
) -> Option<std::sync::Arc<gpui_kit::RenderImage>> {
    use std::ffi::c_void;
    use std::sync::Arc;
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::Graphics::Gdi::{
        BitBlt, ClientToScreen, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject,
        GdiFlush, GetDC, GetMonitorInfoW, MonitorFromWindow, ReleaseDC, SelectObject, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, MONITORINFO, MONITOR_DEFAULTTONEAREST, SRCCOPY,
    };
    use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
    use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, IsIconic, IsWindowVisible};

    if hwnd_raw == 0 {
        return None;
    }
    let hwnd = HWND(hwnd_raw as *mut c_void);
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut rect = RECT::default();
        if GetClientRect(hwnd, &mut rect).is_err() {
            return None;
        }
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width <= 0 || height <= 0 || width > 16_384 || height > 16_384 {
            return None;
        }

        let hdc_mem = CreateCompatibleDC(None);
        if hdc_mem.is_invalid() {
            return None;
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative height requests a top-down DIB matching GPUI's texture layout.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(hbm) = CreateDIBSection(Some(hdc_mem), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(hdc_mem);
            return None;
        };
        if bits.is_null() {
            let _ = DeleteObject(hbm.into());
            let _ = DeleteDC(hdc_mem);
            return None;
        }

        let prev_obj = SelectObject(hdc_mem, hbm.into());
        if prev_obj.is_invalid() {
            let _ = DeleteObject(hbm.into());
            let _ = DeleteDC(hdc_mem);
            return None;
        }

        // Try direct DWM-composited desktop BitBlt first for translucent Mica/Acrylic
        // windows that are fully contained on their monitor and unobstructed so
        // titlebar & sidebar keep their exact wallpaper-tinted backdrop without
        // off-screen black margins or L-shaped multi-monitor dead zones.
        let mut captured_screen_full = false;
        let mut captured_print = false;
        let mut screen_origin = POINT { x: 0, y: 0 };
        if translucent && ClientToScreen(hwnd, &mut screen_origin).as_bool() {
            let client_screen = RECT {
                left: screen_origin.x,
                top: screen_origin.y,
                right: screen_origin.x + width,
                bottom: screen_origin.y + height,
            };
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let fully_on_monitor = !hmon.is_invalid()
                && GetMonitorInfoW(hmon, &mut mi).as_bool()
                && client_screen.left >= mi.rcMonitor.left
                && client_screen.top >= mi.rcMonitor.top
                && client_screen.right <= mi.rcMonitor.right
                && client_screen.bottom <= mi.rcMonitor.bottom;

            if fully_on_monitor && !is_occluded_by_foreign_window(hwnd, &client_screen) {
                let hdc_screen = GetDC(None);
                if !hdc_screen.is_invalid() {
                    if BitBlt(
                        hdc_mem,
                        0,
                        0,
                        width,
                        height,
                        Some(hdc_screen),
                        client_screen.left,
                        client_screen.top,
                        SRCCOPY,
                    )
                    .is_ok()
                    {
                        captured_screen_full = true;
                    }
                    let _ = ReleaseDC(None, hdc_screen);
                }
            }
        }

        if !captured_screen_full {
            // PW_CLIENTONLY (1) | PW_RENDERFULLCONTENT (2) = 3
            captured_print = PrintWindow(hwnd, hdc_mem, PRINT_WINDOW_FLAGS(3)).as_bool();
        }

        let captured = captured_screen_full || captured_print;
        let byte_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4));
        let bgra = if captured {
            // Flush batched GDI operations before reading directly from the DIB section.
            let _ = GdiFlush();
            byte_len.map(|len| {
                let slice = std::slice::from_raw_parts(bits as *const u8, len);
                slice.to_vec()
            })
        } else {
            None
        };

        SelectObject(hdc_mem, prev_obj);
        let _ = DeleteObject(hbm.into());
        let _ = DeleteDC(hdc_mem);

        let mut bgra = bgra?;
        if captured_screen_full {
            // Screen BitBlt already contains fully DWM-composited RGB; force alpha=255.
            for px in bgra.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        } else if translucent {
            // PrintWindow fallback for translucent windows: blend any transparent or
            // semi-transparent chrome pixels against a matching dark/light tone instead
            // of turning `(0, 0, 0, 0)` into pitch-black `#000000`.
            let (fb_b, fb_g, fb_r): (u16, u16, u16) = if was_dark {
                (0x28, 0x22, 0x20)
            } else {
                (0xf6, 0xf3, 0xf0)
            };
            for px in bgra.as_chunks_mut::<4>().0 {
                let a = px[3];
                if (a > 0 && a < 255) || (a == 0 && px[0] == 0 && px[1] == 0 && px[2] == 0) {
                    let inv_a = (255 - a) as u16;
                    px[0] = px[0].saturating_add(((fb_b * inv_a + 127) / 255) as u8);
                    px[1] = px[1].saturating_add(((fb_g * inv_a + 127) / 255) as u8);
                    px[2] = px[2].saturating_add(((fb_r * inv_a + 127) / 255) as u8);
                }
                px[3] = 255;
            }
        } else {
            // Opaque PrintWindow: force full opacity so the captured frame cleanly
            // covers the live new theme outside the reveal circle.
            for px in bgra.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        }
        let buffer = image::RgbaImage::from_raw(width as u32, height as u32, bgra)?;
        Some(Arc::new(gpui_kit::RenderImage::new(vec![
            image::Frame::new(buffer),
        ])))
    }
}

#[cfg(not(windows))]
pub fn capture_window_client_snapshot(
    _hwnd_raw: isize,
    _translucent: bool,
    _was_dark: bool,
) -> Option<std::sync::Arc<gpui_kit::RenderImage>> {
    None
}
