use audioflow_core::storage;
use gpui_kit::{hsla, rgb, rgba, transparent_black, Hsla};

// Unified Corner Radius System (concentric, consistent across every view)
pub const RADIUS_CARD: f32 = 18.0;
pub const RADIUS_POPOVER: f32 = 14.0;
pub const RADIUS_WORKSPACE_CORNER: f32 = 14.0;
pub const RADIUS_INNER: f32 = 12.0;
pub const RADIUS_CONTROL: f32 = 10.0;
pub const RADIUS_MINI: f32 = 8.0;
pub const RADIUS_CHECK: f32 = 6.0;
pub const RADIUS_PILL: f32 = 999.0;

// Unified layout rhythm
pub const SPACE_3: f32 = 12.0;
pub const SPACE_4: f32 = 16.0;
pub const SPACE_5: f32 = 20.0;
pub const SPACE_6: f32 = 24.0;
pub const SPACE_8: f32 = 32.0;
pub const CONTROL_HEIGHT: f32 = 36.0;

// Unified Typography Scale (semantic hierarchy; all Windows DPI-aware logical px)
pub const FONT_HERO: f32 = 34.0;
pub const FONT_PAGE: f32 = 26.0;
pub const FONT_SECTION: f32 = 18.0;
pub const FONT_CARD_TITLE: f32 = 16.0;
pub const FONT_BODY: f32 = 15.0;
pub const FONT_SUB: f32 = 14.0;
pub const FONT_CAPTION: f32 = 13.0;
pub const FONT_MICRO: f32 = 12.0;
pub const FONT_NANO: f32 = 11.0;
pub const LINE_HERO: f32 = 42.0;
pub const LINE_PAGE: f32 = 32.0;
pub const LINE_SECTION: f32 = 24.0;
pub const LINE_BODY: f32 = 20.0;
pub const LINE_CAPTION: f32 = 18.0;
pub const FONT_MONO: &str = "Consolas";

#[derive(Debug, Clone, Copy)]
pub struct AppPalette {
    pub dark: bool,
    pub translucent: bool,
    pub workspace_bg: Hsla,
    pub bg_chrome: Hsla,
    pub bg_canvas: Hsla,
    pub bg_surface: Hsla,
    pub bg_surface_hover: Hsla,
    pub bg_recessed: Hsla,
    pub bg_elevated: Hsla,
    pub bg_elevated_hover: Hsla,
    pub bg_active_rail: Hsla,
    // Clean semi-transparent frosted glass tokens
    pub glass_surface: Hsla,
    pub glass_border: Hsla,
    pub glass_recessed: Hsla,
    pub glass_btn_bg: Hsla,
    pub glass_btn_hover: Hsla,
    pub glass_btn_border: Hsla,
    pub popover_bg: Hsla,
    pub modal_bg: Hsla,
    pub modal_backdrop: Hsla,
    pub border_subtle: Hsla,
    pub border_strong: Hsla,
    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub accent_soft: Hsla,
    pub accent_contrast: Hsla,
    /// Right-channel curve color; kept distinct from accent and warning hues.
    pub channel_right: Hsla,
    pub ok: Hsla,
    pub ok_soft: Hsla,
    pub led_green: Hsla,
    pub warn: Hsla,
    pub warn_soft: Hsla,
    pub danger: Hsla,
    pub danger_soft: Hsla,
    pub soft_eq: Hsla,
    pub soft_eq_soft: Hsla,
}

pub const ACCENT_PRESETS: &[(&str, u32)] = &[
    ("blue", 0x3b82f6),
    ("emerald", 0x10b981),
    ("amber", 0xf59e0b),
    ("rose", 0xf43f5e),
    ("violet", 0x8b5cf6),
    ("slate", 0x64748b),
];

pub fn accent_tokens(accent_name: &str, dark: bool) -> (Hsla, Hsla, Hsla, Hsla) {
    match (accent_name, dark) {
        ("emerald", true) => (
            rgb(0x10b981).into(),
            rgb(0x34d399).into(),
            rgba(0x10b9812e).into(),
            rgba(0xffffff16).into(),
        ),
        ("emerald", false) => (
            rgb(0x047857).into(),
            rgb(0x065f46).into(),
            rgba(0x0478571c).into(),
            rgba(0x0478571e).into(),
        ),
        ("amber", true) => (
            rgb(0xf59e0b).into(),
            rgb(0xfbbf24).into(),
            rgba(0xf59e0b2e).into(),
            rgba(0xffffff16).into(),
        ),
        ("amber", false) => (
            rgb(0xb45309).into(),
            rgb(0x92400e).into(),
            rgba(0xb453091c).into(),
            rgba(0xb453091e).into(),
        ),
        ("rose", true) => (
            rgb(0xe11d48).into(),
            rgb(0xf43f5e).into(),
            rgba(0xe11d4830).into(),
            rgba(0xffffff16).into(),
        ),
        ("rose", false) => (
            rgb(0xbe123c).into(),
            rgb(0x9f1239).into(),
            rgba(0xbe123c1c).into(),
            rgba(0xbe123c1e).into(),
        ),
        ("violet", true) => (
            rgb(0x7c3aed).into(),
            rgb(0x8b5cf6).into(),
            rgba(0x8b5cf62e).into(),
            rgba(0xffffff16).into(),
        ),
        ("violet", false) => (
            rgb(0x6d28d9).into(),
            rgb(0x5b21b6).into(),
            rgba(0x6d28d91c).into(),
            rgba(0x6d28d91e).into(),
        ),
        ("slate", true) => (
            rgb(0x94a3b8).into(),
            rgb(0xcbd5e1).into(),
            rgba(0x94a3b82e).into(),
            rgba(0xffffff16).into(),
        ),
        ("slate", false) => (
            rgb(0x475569).into(),
            rgb(0x334155).into(),
            rgba(0x4755691c).into(),
            rgba(0x4755691e).into(),
        ),
        (_, true) => (
            rgb(0x2f74f0).into(),
            rgb(0x4485ff).into(),
            rgba(0x3b82f62e).into(),
            rgba(0xffffff16).into(),
        ),
        (_, false) => (
            rgb(0x2563eb).into(),
            rgb(0x1d4ed8).into(),
            rgba(0x2563eb1c).into(),
            rgba(0x2563eb1e).into(),
        ),
    }
}

/// Relative luminance of an sRGB color, used to choose a readable foreground.
fn relative_luminance(color: Hsla) -> f32 {
    let rgb_color = color.to_rgb();
    let linear = |channel: f32| {
        if channel <= 0.03928 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(rgb_color.r)
        + 0.7152 * linear(rgb_color.g)
        + 0.0722 * linear(rgb_color.b)
}

/// Readable foreground for text/icons placed on an arbitrary colored surface.
/// Dark ink is reserved for genuinely bright fills (amber, emerald, light
/// slate, LED green); regular accents use white instead of near-black text.
pub fn contrast_on_color(color: Hsla) -> Hsla {
    if relative_luminance(color) > 0.33 {
        rgb(0x0f172a).into()
    } else {
        rgb(0xffffff).into()
    }
}

impl AppPalette {
    #[cfg(test)]
    pub fn resolve(theme_pref: &str, chrome_material: &str, backdrop_active: bool) -> Self {
        Self::resolve_with_accent(theme_pref, chrome_material, "blue", backdrop_active)
    }

    pub fn resolve_with_accent(
        theme_pref: &str,
        chrome_material: &str,
        accent_color: &str,
        backdrop_active: bool,
    ) -> Self {
        let dark = match theme_pref {
            "light" => false,
            "dark" => true,
            _ => storage::is_windows_dark_theme(),
        };
        let (accent, accent_hover, accent_soft, active_rail) = accent_tokens(accent_color, dark);
        let accent_contrast = contrast_on_color(accent);
        // Only expose transparent chrome when the OS backdrop is actually active;
        // if DWM/transparency is unavailable, fall back cleanly to solid chrome.
        let translucent = backdrop_active && chrome_material != "none";
        let is_acrylic = translucent && chrome_material == "acrylic";

        if dark {
            // Native Win11 Mica / Mica Alt / Acrylic applies ONLY to TitleBar & Sidebar chrome.
            let bg_chrome = if !translucent {
                rgb(0x181a1f).into()
            } else if is_acrylic {
                rgba(0x14182038).into()
            } else {
                transparent_black()
            };
            // Main workspace canvas & standard cards stay 100% solid opaque (never leaking desktop);
            // internal cards & popovers blur internal workspace content independently.
            let bg_canvas: Hsla = rgb(0x121417).into();
            let workspace_bg = bg_canvas;
            let bg_surface: Hsla = rgb(0x1e2127).into();
            let glass_surface: Hsla = rgba(0x181c26ad).into();
            let popover_bg: Hsla = rgba(0x181c26b8).into();
            let modal_bg: Hsla = rgba(0x181c26cc).into();
            Self {
                dark: true,
                translucent,
                workspace_bg,
                bg_chrome,
                bg_canvas,
                bg_surface,
                bg_surface_hover: rgb(0x252931).into(),
                bg_recessed: rgb(0x121417).into(),
                bg_elevated: rgb(0x272b33).into(),
                bg_elevated_hover: rgb(0x303540).into(),
                bg_active_rail: active_rail,
                // Internal frosted glass card tokens (blurs internal Hero backdrop / photo)
                glass_surface,
                glass_border: rgba(0xffffff22).into(),
                glass_recessed: rgba(0x0d101696).into(),
                glass_btn_bg: rgba(0x232a38a8).into(),
                glass_btn_hover: rgba(0x2e3748d4).into(),
                glass_btn_border: rgba(0xffffff2b).into(),
                popover_bg,
                modal_bg,
                modal_backdrop: rgba(0x05070ca3).into(),
                border_subtle: rgba(0xffffff15).into(),
                border_strong: rgba(0xffffff29).into(),
                text_primary: rgb(0xf2f4f8).into(),
                text_secondary: rgb(0xa7b0c0).into(),
                text_muted: rgb(0x8792a6).into(),
                accent,
                accent_hover,
                accent_soft,
                accent_contrast,
                channel_right: rgb(0x22d3ee).into(),
                ok: rgb(0x4ade80).into(),
                ok_soft: rgba(0x4ade8026).into(),
                led_green: rgb(0x4ade80).into(),
                warn: rgb(0xfbbf24).into(),
                warn_soft: rgba(0xfbbf2426).into(),
                danger: rgb(0xf87171).into(),
                danger_soft: rgba(0xf8717129).into(),
                soft_eq: rgb(0xa78bfa).into(),
                soft_eq_soft: rgba(0xa78bfa2b).into(),
            }
        } else {
            let bg_chrome = if !translucent {
                rgb(0xeef1f5).into()
            } else if is_acrylic {
                rgba(0xf7faff3d).into()
            } else {
                transparent_black()
            };
            let bg_canvas: Hsla = rgb(0xf5f7fb).into();
            let workspace_bg = bg_canvas;
            let bg_surface: Hsla = rgb(0xffffff).into();
            let glass_surface: Hsla = rgba(0xffffffbf).into();
            let popover_bg: Hsla = rgba(0xffffffc4).into();
            let modal_bg: Hsla = rgba(0xffffffd4).into();
            Self {
                dark: false,
                translucent,
                workspace_bg,
                bg_chrome,
                bg_canvas,
                bg_surface,
                bg_surface_hover: rgb(0xf2f5fa).into(),
                bg_recessed: rgb(0xf0f3f8).into(),
                bg_elevated: rgb(0xedf0f5).into(),
                bg_elevated_hover: rgb(0xe2e7f0).into(),
                bg_active_rail: rgba(0x0f172a12).into(),
                // Internal frosted light glass card tokens
                glass_surface,
                glass_border: rgba(0x0f172a1c).into(),
                glass_recessed: rgba(0x0f172a10).into(),
                glass_btn_bg: rgba(0xffffffba).into(),
                glass_btn_hover: rgba(0xffffffe8).into(),
                glass_btn_border: rgba(0x0f172a24).into(),
                popover_bg,
                modal_bg,
                modal_backdrop: rgba(0x0f172a7a).into(),
                border_subtle: rgba(0x0f172a16).into(),
                border_strong: rgba(0x0f172a2b).into(),
                text_primary: rgb(0x111827).into(),
                text_secondary: rgb(0x4b5563).into(),
                text_muted: rgb(0x6b7280).into(),
                accent,
                accent_hover,
                accent_soft,
                accent_contrast,
                channel_right: rgb(0x0e7490).into(),
                ok: rgb(0x15803d).into(),
                ok_soft: rgba(0x15803d1f).into(),
                led_green: rgb(0x16a34a).into(),
                warn: rgb(0xb45309).into(),
                warn_soft: rgba(0xb453091f).into(),
                danger: rgb(0xdc2626).into(),
                danger_soft: rgba(0xdc26261f).into(),
                soft_eq: rgb(0x7c3aed).into(),
                soft_eq_soft: rgba(0x7c3aed1c).into(),
            }
        }
    }

    pub fn chart_grid(&self) -> Hsla {
        if self.dark {
            hsla(0.60, 0.08, 0.95, 0.065)
        } else {
            hsla(0.60, 0.25, 0.14, 0.08)
        }
    }

    pub fn chart_zero_line(&self) -> Hsla {
        if self.dark {
            hsla(0.60, 0.08, 0.95, 0.14)
        } else {
            hsla(0.60, 0.25, 0.14, 0.18)
        }
    }

    /// Subtle translucent surface hover for chrome / frosted menus (keeps blur intact).
    pub fn subtle_hover_bg(&self) -> Hsla {
        if self.dark {
            rgba(0xffffff17).into()
        } else {
            rgba(0x0f172a12).into()
        }
    }

    /// Slightly stronger translucent press state for chrome / frosted controls.
    pub fn subtle_active_bg(&self) -> Hsla {
        if self.dark {
            rgba(0xffffff26).into()
        } else {
            rgba(0x0f172a1f).into()
        }
    }

    /// Neutral translucent badge background (system device tag, etc.).
    pub fn badge_neutral_bg(&self) -> Hsla {
        if self.dark {
            rgba(0xffffff17).into()
        } else {
            rgba(0x0f172a12).into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::AppPalette;

    #[test]
    fn inactive_backdrop_falls_back_to_solid_chrome() {
        for theme in ["dark", "light"] {
            let pal = AppPalette::resolve(theme, "mica", false);
            assert!(!pal.translucent);
            assert_eq!(pal.bg_chrome.a, 1.0);
            assert_eq!(pal.workspace_bg.a, 1.0);
            assert_eq!(pal.bg_canvas.a, 1.0);
            assert_eq!(pal.bg_surface.a, 1.0);
        }
    }

    #[test]
    fn active_backdrop_applies_only_to_chrome_while_workspace_stays_solid() {
        for theme in ["dark", "light"] {
            let mica = AppPalette::resolve(theme, "mica", true);
            assert!(mica.translucent);
            assert_eq!(mica.bg_chrome.a, 0.0);
            assert_eq!(mica.workspace_bg.a, 1.0);
            assert_eq!(mica.bg_canvas.a, 1.0);
            assert_eq!(mica.bg_surface.a, 1.0);
            assert!(mica.popover_bg.a >= 0.68 && mica.popover_bg.a <= 0.82);
            assert!(mica.modal_bg.a >= 0.75 && mica.modal_bg.a <= 0.88);

            let acrylic = AppPalette::resolve(theme, "acrylic", true);
            assert!(acrylic.translucent);
            assert!(acrylic.bg_chrome.a > 0.15 && acrylic.bg_chrome.a < 0.30);
            assert_eq!(acrylic.workspace_bg.a, 1.0);
            assert_eq!(acrylic.bg_canvas.a, 1.0);
            assert_eq!(acrylic.bg_surface.a, 1.0);
        }
    }

    #[test]
    fn resolve_with_accent_produces_distinct_accents_for_all_presets() {
        use super::ACCENT_PRESETS;
        for theme in ["dark", "light"] {
            let mut seen = Vec::new();
            for &(name, _) in ACCENT_PRESETS {
                let pal = AppPalette::resolve_with_accent(theme, "none", name, false);
                assert!(
                    !seen.contains(&pal.accent),
                    "accent preset '{name}' collided in {theme} theme"
                );
                seen.push(pal.accent);
            }
            let fallback = AppPalette::resolve_with_accent(theme, "none", "unknown", false);
            let blue = AppPalette::resolve_with_accent(theme, "none", "blue", false);
            assert_eq!(fallback.accent, blue.accent);
        }
    }
}
