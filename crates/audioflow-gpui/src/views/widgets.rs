use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::f32::consts::PI;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

thread_local! {
    /// Persists active slider drag `(element_id, last_value)` across GPUI re-renders
    /// so `on_mouse_up` / `on_mouse_up_out` reliably fires `on_commit` after `cx.notify()`.
    static ACTIVE_SLIDER_DRAG: RefCell<Option<(String, f32)>> = const { RefCell::new(None) };
    static ACTIVE_SWITCH_DRAG: RefCell<Option<(String, f32)>> = const { RefCell::new(None) };
    static SWITCH_DRAG_START: RefCell<Option<(String, f32, f32)>> = const { RefCell::new(None) };
    static SUPPRESS_SWITCH_CLICK: Cell<bool> = const { Cell::new(false) };
}

use audioflow_core::biquad::{compute_combined_curve_at, freq_to_norm_x, sample_freqs};
use audioflow_core::model::{
    AudioFormat, DacFilter, DacWorkMode, DeviceArtworkKind, FilterType, GainMode, HardwareState,
    PeqBand, SceneProfile, SoftEqDeviceStatus, SoftEqInstallProgress, UnifiedDevice,
};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::anim::{lerp_f32, lerp_hsla, AnimState, SpringPreset};
use crate::backdrop_blur;
use crate::i18n::{is_chinese_lang, t};
use crate::theme::{
    contrast_on_color, AppPalette, CONTROL_HEIGHT, FONT_CAPTION, FONT_MICRO, FONT_MONO, FONT_NANO,
    FONT_SUB, LINE_CAPTION, RADIUS_CARD, RADIUS_CHECK, RADIUS_CONTROL, RADIUS_MINI, RADIUS_PILL,
    RADIUS_POPOVER, SPACE_4, SPACE_5,
};

/// Returns the explicit right-hand-side status for a routed output device.
pub fn soft_eq_status_badge(
    lang: &str,
    status: &SoftEqDeviceStatus,
    pal: &AppPalette,
) -> (SharedString, Hsla, Hsla) {
    if !status.engine_installed {
        (
            t(lang, "softEqNotInstalledBadge"),
            pal.bg_elevated,
            pal.text_muted,
        )
    } else if !status.endpoint_enabled {
        (
            t(lang, "softEqUnboundBadge"),
            pal.bg_elevated,
            pal.text_muted,
        )
    } else if status.pending_verification {
        (t(lang, "softEqPendingBadge"), pal.warn_soft, pal.warn)
    } else if !status.eq_enabled {
        (
            t(lang, "softEqDisabledBadge"),
            pal.bg_elevated,
            pal.text_secondary,
        )
    } else if status.runtime_active {
        (t(lang, "softEqActiveBadge"), pal.ok_soft, pal.ok)
    } else {
        (t(lang, "softEqBoundBadge"), pal.warn_soft, pal.warn)
    }
}

pub fn soft_eq_progress_label(lang: &str, prog: &SoftEqInstallProgress) -> SharedString {
    match prog.stage.as_str() {
        "installing" | "repairing" => prog
            .message
            .clone()
            .map(SharedString::from)
            .unwrap_or_else(|| t(lang, "softEqStageInstalling")),
        "removing" => t(lang, "softEqStageRemoving"),
        "uninstalling" => t(lang, "softEqStageUninstalling"),
        "error" => prog
            .message
            .clone()
            .map(SharedString::from)
            .unwrap_or_else(|| t(lang, "softEqStageError")),
        _ => SharedString::from(prog.message.clone().unwrap_or_else(|| prog.stage.clone())),
    }
}

/// Compact badge label for the settings engine row; the full stage message is
/// shown in the row description so long instructions never stretch a pill.
pub fn soft_eq_progress_badge(lang: &str, prog: &SoftEqInstallProgress) -> SharedString {
    match prog.stage.as_str() {
        "installing" | "repairing" | "preparing" => t(lang, "softEqBadgeConfiguring"),
        "removing" => t(lang, "softEqBadgeRemoving"),
        "uninstalling" => t(lang, "softEqBadgeUninstalling"),
        "error" => t(lang, "softEqBadgeFailed"),
        _ => t(lang, "softEqBadgeConfiguring"),
    }
}

pub fn text_tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let tip: SharedString = text.into();
    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
}

struct FrostedTooltipView {
    text: SharedString,
    pal: AppPalette,
}

impl Render for FrostedTooltipView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child(
            frosted_surface_box(
                &self.pal,
                RADIUS_CONTROL,
                self.pal.popover_bg,
                self.pal.border_strong,
            )
            .px(px(10.0))
            .py(px(6.0))
            .max_w(px(300.0))
            .text_size(px(FONT_CAPTION))
            .line_height(px(LINE_CAPTION))
            .font_weight(FontWeight::MEDIUM)
            .text_color(self.pal.text_primary)
            .child(self.text.clone()),
        )
    }
}

/// Tooltip with the same GPU-blurred frosted surface used by popovers.
pub fn frosted_text_tooltip(
    text: impl Into<SharedString>,
    pal: &AppPalette,
) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let tip: SharedString = text.into();
    let pal = *pal;
    move |_, cx| {
        cx.new(|_| FrostedTooltipView {
            text: tip.clone(),
            pal,
        })
        .into()
    }
}

pub fn lucide_icon(icon: IconName, size_px: f32, color: Hsla) -> AnyElement {
    svg()
        .path(icon.path())
        .flex_shrink_0()
        .size(px(size_px))
        .text_color(color)
        .into_any_element()
}

/// Smoothly rotated Lucide `RefreshCw`-style dual-arc icon rendered on GPU canvas for 60fps spin.
pub fn refresh_icon_canvas(angle_rad: f32, size_px: f32, color: Hsla) -> AnyElement {
    canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
            let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;
            let r = (size_px * 0.36).max(3.0);
            let stroke_w = (size_px * 0.105).clamp(1.4, 2.2);
            let rot = |theta: f32, rad: f32| {
                let a = theta + angle_rad;
                point(px(cx + rad * a.cos()), px(cy + rad * a.sin()))
            };

            // Two opposite 145-degree arcs matching Lucide RefreshCw geometry
            for half in 0..2 {
                let base = if half == 0 { -2.55_f32 } else { PI - 2.55_f32 };
                let span = 2.25_f32;
                let steps = 16usize;
                let mut arc = PathBuilder::stroke(px(stroke_w));
                arc.move_to(rot(base, r));
                for i in 1..=steps {
                    let t = i as f32 / steps as f32;
                    arc.line_to(rot(base + span * t, r));
                }
                if let Ok(path) = arc.build() {
                    window.paint_path(path, color);
                }

                // Arrowhead at the leading tip of each arc
                let tip_theta = base + span;
                let tip = rot(tip_theta, r);
                let tangent = tip_theta + angle_rad + PI * 0.5;
                let head_len = r * 0.46;
                let wing1 = point(
                    px(f32::from(tip.x) - head_len * (tangent - 0.65).cos()),
                    px(f32::from(tip.y) - head_len * (tangent - 0.65).sin()),
                );
                let wing2 = point(
                    px(f32::from(tip.x) - head_len * (tangent + 0.65).cos()),
                    px(f32::from(tip.y) - head_len * (tangent + 0.65).sin()),
                );
                let mut head = PathBuilder::stroke(px(stroke_w));
                head.move_to(wing1);
                head.line_to(tip);
                head.line_to(wing2);
                if let Ok(path) = head.build() {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .flex_shrink_0()
    .size(px(size_px))
    .into_any_element()
}

pub fn format_audio_format(f: AudioFormat) -> String {
    let khz = if f.sample_rate.is_multiple_of(1000) {
        format!("{}", f.sample_rate / 1000)
    } else {
        format!("{:.1}", f.sample_rate as f32 / 1000.0)
    };
    format!("{}-bit · {} kHz", f.bit_depth, khz)
}

pub fn format_gain_mode(mode: GainMode, lang: &str) -> SharedString {
    match mode {
        GainMode::Low => t(lang, "lowGain"),
        GainMode::Medium => t(lang, "mediumGain"),
        GainMode::High => t(lang, "highGain"),
    }
}

pub fn format_dac_filter_short(filter: DacFilter) -> &'static str {
    match filter {
        DacFilter::FastLL => "FAST-LL",
        DacFilter::FastPC => "FAST-PC",
        DacFilter::SlowLL => "SLOW-LL",
        DacFilter::SlowPC => "SLOW-PC",
        DacFilter::NonOS => "NON-OS",
    }
}

pub fn format_dac_filter_desc(filter: DacFilter, lang: &str) -> SharedString {
    match filter {
        DacFilter::FastLL => t(lang, "filterDescFastLL"),
        DacFilter::FastPC => t(lang, "filterDescFastPC"),
        DacFilter::SlowLL => t(lang, "filterDescSlowLL"),
        DacFilter::SlowPC => t(lang, "filterDescSlowPC"),
        DacFilter::NonOS => t(lang, "filterDescNonOS"),
    }
}

pub fn format_work_mode(mode: DacWorkMode, dev: &UnifiedDevice, lang: &str) -> String {
    if let Some(labels) = dev
        .capabilities
        .as_ref()
        .and_then(|c| c.dac_work_mode_labels.as_ref())
    {
        let zh = is_chinese_lang(lang);
        return match mode {
            DacWorkMode::ClassAB => {
                if zh {
                    labels.ab_zh.clone()
                } else {
                    labels.ab_en.clone()
                }
            }
            DacWorkMode::ClassH => {
                if zh {
                    labels.h_zh.clone()
                } else {
                    labels.h_en.clone()
                }
            }
        };
    }
    match mode {
        DacWorkMode::ClassAB => "Class AB".into(),
        DacWorkMode::ClassH => "Class H".into(),
    }
}

pub fn is_peq_dirty(committed: Option<&HardwareState>, draft: Option<&HardwareState>) -> bool {
    let (Some(c), Some(d)) = (committed, draft) else {
        return false;
    };
    // Single source of truth for the edit/sync tolerance, shared with core.
    !audioflow_core::state::peq_states_match_for_sync(c, d)
}

pub fn device_matches_profile(profile: &SceneProfile, device_key: Option<&str>) -> bool {
    match (&profile.device_key, device_key) {
        (Some(pk), Some(dk)) => pk == dk,
        _ => true,
    }
}

pub fn format_profile_summary(p: &SceneProfile, lang: &str) -> String {
    let mut parts = Vec::new();
    if let Some(fmt) = p.audio_format {
        parts.push(format_audio_format(fmt));
    }
    if let Some(vol) = p.volume {
        if vol.is_finite() {
            parts.push(format!(
                "{} {}%",
                t(lang, "volumeLabel"),
                (vol * 100.0).round() as i32
            ));
        }
    }
    if let Some(hw) = &p.hardware {
        if let Some(gm) = hw.gain_mode {
            parts.push(format_gain_mode(gm, lang).to_string());
        }
        if let Some(wm) = hw.dac_work_mode {
            parts.push(if wm == DacWorkMode::ClassH {
                "Class H".into()
            } else {
                "Class AB".into()
            });
        }
        if let Some(flt) = hw.dac_filter {
            parts.push(format_dac_filter_short(flt).into());
        }
        parts.push(
            if hw.peq_enabled {
                t(lang, "peqOn")
            } else {
                t(lang, "peqOff")
            }
            .to_string(),
        );
    }
    if !p.trigger_processes.is_empty() {
        if p.trigger_processes.len() == 1 {
            parts.push(p.trigger_processes[0].clone());
        } else {
            parts.push(format!(
                "{} +{}",
                p.trigger_processes[0],
                p.trigger_processes.len() - 1
            ));
        }
    }
    parts.join(" · ")
}

/// Standard 18px Soft Carbon / Layered Frosted Card.
pub fn card_box(pal: &AppPalette) -> Div {
    card_box_plain(pal)
}

/// Card surface without hover or click-driven border feedback.
pub fn card_box_plain(pal: &AppPalette) -> Div {
    div()
        .bg(pal.bg_surface)
        .border_1()
        .border_color(pal.border_subtle)
        .rounded(px(RADIUS_CARD))
        .px(px(SPACE_5))
        .py(px(SPACE_4))
}

/// Clean silky frosted glass card with optional GPU-clipped Gaussian backdrop blur
/// (used over custom device photos or opaque Hero atmosphere; omitted on plain
/// translucent Acrylic/Mica so live OS desktop blur shines cleanly through).
pub fn immersive_glass_box_blurred(
    pal: &AppPalette,
    backdrop_bounds: Rc<Cell<Bounds<Pixels>>>,
    blurred_backdrop: Option<Arc<RenderImage>>,
) -> Div {
    let glaze = pal.glass_surface;

    if let Some(blurred) = blurred_backdrop {
        let texture_bottom = backdrop_blur::opaque_image_bottom_color(&blurred);
        let bg_layer = canvas(
            |bounds, _, _| bounds,
            move |card_bounds, _, window, _| {
                let inner_r = px(RADIUS_CARD - 1.0);
                let radii = Corners::all(inner_r);
                let bg_bounds = backdrop_bounds.get();
                if let Some(fallback) = texture_bottom {
                    window.paint_quad(fill(card_bounds, fallback).corner_radii(radii));
                }
                if bg_bounds.size.width > Pixels::ZERO && bg_bounds.size.height > Pixels::ZERO {
                    let img_bounds = backdrop_blur::padded_image_bounds(bg_bounds, &blurred);
                    let _ = window.paint_image(
                        card_bounds,
                        img_bounds,
                        radii,
                        blurred.clone(),
                        0,
                        false,
                    );
                }
                window.paint_quad(fill(card_bounds, glaze).corner_radii(inner_r));
            },
        )
        .size_full();

        div()
            .relative()
            .border_1()
            .border_color(pal.glass_border)
            .rounded(px(RADIUS_CARD))
            .child(div().absolute().inset_0().child(bg_layer))
    } else {
        div()
            .bg(glaze)
            .border_1()
            .border_color(pal.glass_border)
            .rounded(px(RADIUS_CARD))
    }
}

/// Shared frosted floating surface for popovers and modals. The blur is sampled
/// directly from the current GPU render target by the custom D3D backdrop blur.
pub fn frosted_surface_box(pal: &AppPalette, radius_px: f32, glaze: Hsla, border: Hsla) -> Div {
    let saturation = if pal.dark { 1.25 } else { 1.18 };
    let bg_layer = canvas(
        |bounds, _, _| bounds,
        move |box_bounds, _, window, _| {
            window.paint_backdrop_blur(
                box_bounds,
                Corners::all(px(radius_px)),
                px(20.0),
                glaze,
                saturation,
                1.0,
            );
        },
    )
    .size_full();

    div()
        .relative()
        .rounded(px(radius_px))
        .shadow_lg()
        .child(div().absolute().inset_0().child(bg_layer))
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(radius_px))
                .border_1()
                .border_color(border),
        )
}

/// Frosted floating popover container (`RADIUS_POPOVER = 14px`).
pub fn frosted_popover_box(pal: &AppPalette) -> Div {
    frosted_surface_box(pal, RADIUS_POPOVER, pal.popover_bg, pal.border_strong)
}

/// Deferred, window-edge-snapping frosted popover anchored 6px below its trigger.
/// Mount inside a zero-height sibling `div().relative().h(px(0.0))` directly after the trigger.
pub fn anchored_popover_shell(
    pal: &AppPalette,
    anchor: Anchor,
    offset_x: f32,
    p_anim: f32,
    content: Div,
) -> Deferred {
    let p_anim = p_anim.clamp(0.0, 1.0);
    let slide_y = (1.0 - p_anim) * -6.0;
    deferred(
        anchored()
            .anchor(anchor)
            .offset(point(px(offset_x), px(6.0 + slide_y)))
            .snap_to_window_with_margin(Edges::all(px(12.0)))
            .child(
                frosted_popover_box(pal)
                    .occlude()
                    .when(p_anim < 0.999, |el| el.opacity(p_anim))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_scroll(|_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(content),
            ),
    )
    .with_priority(2)
}

/// Pre-blurred hero backdrop used by floating chips/buttons over the static
/// hero image. Sampling this texture costs one sprite draw instead of a full
/// GPU backdrop-blur pass per control.
#[derive(Clone)]
pub struct BlurBackdrop {
    pub bounds: Rc<Cell<Bounds<Pixels>>>,
    pub blurred: Option<Arc<RenderImage>>,
}

fn gpu_blur_underlay(
    pal: &AppPalette,
    backdrop: Option<BlurBackdrop>,
    radius: f32,
    glaze: Hsla,
) -> Option<AnyElement> {
    let backdrop = backdrop?;
    if let Some(blurred) = backdrop.blurred {
        let bounds_slot = backdrop.bounds;
        return Some(
            div()
                .absolute()
                .inset_0()
                .rounded(px(radius))
                .overflow_hidden()
                .child(
                    canvas(
                        |bounds, _, _| bounds,
                        move |bounds, _, window, _| {
                            // Pill radii are a 999px sentinel; paint_quad does not
                            // clamp them, so clamp once for both the sprite and quad.
                            let radii = Corners::all(px(radius))
                                .clamp_radii_for_quad_size(bounds.size);
                            let bg_bounds = bounds_slot.get();
                            if bg_bounds.size.width > Pixels::ZERO
                                && bg_bounds.size.height > Pixels::ZERO
                            {
                                let img_bounds =
                                    backdrop_blur::padded_image_bounds(bg_bounds, &blurred);
                                let _ = window.paint_image(
                                    bounds,
                                    img_bounds,
                                    radii,
                                    blurred.clone(),
                                    0,
                                    false,
                                );
                            }
                            window.paint_quad(fill(bounds, glaze).corner_radii(radii));
                        },
                    )
                    .size_full(),
                )
                .into_any_element(),
        );
    }
    let saturation = if pal.dark { 1.25 } else { 1.18 };
    Some(
        div()
            .absolute()
            .inset_0()
            .rounded(px(radius))
            .overflow_hidden()
            .child(
                canvas(
                    |bounds, _, _| bounds,
                    move |bounds, _, window, _| {
                        window.paint_backdrop_blur(
                            bounds,
                            Corners::all(px(radius)),
                            px(20.0),
                            glaze,
                            saturation,
                            1.0,
                        );
                    },
                )
                .size_full(),
            )
            .into_any_element(),
    )
}

fn pill_frame(bg: Hsla, fg: Hsla) -> Div {
    div()
        .relative()
        .h(px(26.0))
        .px(px(10.0))
        .flex_shrink_0()
        .rounded(px(RADIUS_PILL))
        .bg(bg)
        .text_color(fg)
        .text_size(px(FONT_MICRO))
        .line_height(px(LINE_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .overflow_hidden()
        .flex()
        .items_center()
        .gap(px(5.0))
}

fn frosted_pill_frame(
    bg: Hsla,
    fg: Hsla,
    pal: &AppPalette,
    backdrop: Option<BlurBackdrop>,
) -> Div {
    // All blurred capsules share the same neutral glass surface as glass
    // buttons; semantic color stays on the icon/text and border only.
    let underlay = gpu_blur_underlay(pal, backdrop, RADIUS_PILL, pal.glass_btn_bg);
    let has_underlay = underlay.is_some();
    let mut frame = div()
        .relative()
        .h(px(26.0))
        .px(px(10.0))
        .flex_shrink_0()
        .rounded(px(RADIUS_PILL))
        .when(!has_underlay, |el| el.bg(bg))
        .text_color(fg)
        .text_size(px(FONT_MICRO))
        .line_height(px(LINE_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .overflow_hidden()
        .flex()
        .items_center()
        .gap(px(5.0));
    if let Some(underlay) = underlay {
        frame = frame.child(underlay);
    }
    frame.child(
        div()
            .absolute()
            .inset_0()
            .rounded(px(RADIUS_PILL))
            .border_1()
            .border_color(pal.border_strong),
    )
}

fn pill_content(icon: Option<IconName>, text: SharedString, fg: Hsla) -> Div {
    div()
        .relative()
        .min_w(px(0.0))
        .flex()
        .items_center()
        .gap(px(5.0))
        .whitespace_nowrap()
        .when_some(icon, |el, icon| el.child(lucide_icon(icon, 12.5, fg)))
        .child(div().truncate().child(text))
}

/// Standard compact badge shared by headers, cards, and settings.
pub fn pill(text: impl Into<SharedString>, bg: Hsla, fg: Hsla) -> Div {
    pill_frame(bg, fg).child(pill_content(None, text.into(), fg))
}

pub fn frosted_pill(
    text: impl Into<SharedString>,
    bg: Hsla,
    fg: Hsla,
    pal: &AppPalette,
    backdrop: Option<BlurBackdrop>,
) -> Div {
    frosted_pill_frame(bg, fg, pal, backdrop).child(pill_content(None, text.into(), fg))
}

pub fn pill_with_icon(icon: IconName, text: impl Into<SharedString>, bg: Hsla, fg: Hsla) -> Div {
    pill_frame(bg, fg).child(pill_content(Some(icon), text.into(), fg))
}

pub fn frosted_pill_with_icon(
    icon: IconName,
    text: impl Into<SharedString>,
    bg: Hsla,
    fg: Hsla,
    pal: &AppPalette,
    backdrop: Option<BlurBackdrop>,
) -> Div {
    frosted_pill_frame(bg, fg, pal, backdrop).child(pill_content(Some(icon), text.into(), fg))
}

/// Shared button frame used by every standard action button.
pub fn action_btn_frame(
    id: impl Into<ElementId>,
    primary: bool,
    pal: &AppPalette,
) -> Stateful<Div> {
    let (bg, hover_bg, active_bg, fg, border, border_hover) = if primary {
        (
            pal.accent,
            pal.accent_hover,
            pal.accent.opacity(0.86),
            pal.accent_contrast,
            transparent_black(),
            transparent_black(),
        )
    } else {
        (
            pal.bg_elevated,
            pal.bg_elevated_hover,
            pal.bg_surface_hover,
            pal.text_primary,
            pal.border_subtle,
            pal.border_strong,
        )
    };
    div()
        .id(id)
        .cursor_pointer()
        .h(px(CONTROL_HEIGHT))
        .px(px(14.0))
        .flex_shrink_0()
        .rounded(px(RADIUS_CONTROL))
        .bg(bg)
        .hover(move |s| s.bg(hover_bg).border_color(border_hover))
        .active(move |s| s.bg(active_bg))
        .border_1()
        .border_color(border)
        .text_color(fg)
        .text_size(px(FONT_SUB))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.0))
}

/// Standard `.btn.btn-sm` (height 36px, padding 0 14px, radius 10px, font-size 14px).
pub fn action_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
    pal: &AppPalette,
) -> Stateful<Div> {
    action_btn_frame(id, primary, pal).child(label.into())
}

/// Standard action button with a leading 14px icon.
pub fn action_btn_with_icon(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
    primary: bool,
    pal: &AppPalette,
) -> Stateful<Div> {
    let fg = if primary {
        pal.accent_contrast
    } else {
        pal.text_primary
    };
    action_btn_frame(id, primary, pal)
        .child(lucide_icon(icon, 14.0, fg))
        .child(label.into())
}

/// Standard square 32px icon button for modal headers and compact toolbars.
pub fn icon_btn(
    id: impl Into<ElementId>,
    icon: IconName,
    size_px: f32,
    pal: &AppPalette,
) -> Stateful<Div> {
    let hover_bg = pal.bg_elevated;
    let active_bg = pal.bg_elevated_hover;
    div()
        .id(id)
        .cursor_pointer()
        .w(px(32.0))
        .h(px(32.0))
        .flex_shrink_0()
        .rounded(px(RADIUS_MINI))
        .flex()
        .items_center()
        .justify_center()
        .hover(move |s| s.bg(hover_bg))
        .active(move |s| s.bg(active_bg))
        .child(lucide_icon(icon, size_px, pal.text_secondary))
}

/// Shared 6px progress bar used by update and soft-EQ progress surfaces.
pub fn progress_bar(percent: f32, color: Hsla, track: Hsla) -> Div {
    let clamped = if percent <= 0.001 {
        0.0
    } else {
        percent.clamp(0.02, 1.0)
    };
    div()
        .w_full()
        .h(px(6.0))
        .rounded(px(RADIUS_PILL))
        .bg(track)
        .overflow_hidden()
        .when(clamped > 0.0, |el| {
            el.child(
                div()
                    .h_full()
                    .w(relative(clamped))
                    .rounded(px(RADIUS_PILL))
                    .bg(color),
            )
        })
}

/// Shared caption above a settings card group.
pub fn group_label(text: impl Into<SharedString>, pal: &AppPalette) -> Div {
    div()
        .pl(px(4.0))
        .text_size(px(FONT_CAPTION))
        .line_height(px(LINE_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(pal.text_muted)
        .child(text.into())
}

/// Semi-transparent frosted hero button matching `.immersive-hero-actions .btn`.
pub fn glass_btn(
    id: impl Into<ElementId>,
    icon: Option<IconName>,
    label: impl Into<SharedString>,
    trailing_chevron: bool,
    pal: &AppPalette,
    backdrop: Option<BlurBackdrop>,
) -> Stateful<Div> {
    let hover_bg = pal.glass_btn_hover;
    let active_bg = pal.subtle_active_bg();
    let border = pal.glass_btn_border;
    let hover_border = pal.border_strong;
    let fg = pal.text_primary;
    let muted = pal.text_secondary;
    let element_id: ElementId = id.into();
    let underlay = gpu_blur_underlay(pal, backdrop, RADIUS_CONTROL, pal.glass_btn_bg);
    let has_underlay = underlay.is_some();
    let mut button = div()
        .id(element_id.clone())
        .cursor_pointer()
        .relative()
        .h(px(CONTROL_HEIGHT))
        .px(px(14.0))
        .flex_shrink_0()
        .rounded(px(RADIUS_CONTROL))
        .when(!has_underlay, |el| {
            el.bg(pal.glass_btn_bg)
                .border_1()
                .border_color(border)
                .hover(move |s| s.bg(hover_bg).border_color(hover_border))
                .active(move |s| s.bg(active_bg))
        })
        .text_color(fg)
        .text_size(px(FONT_SUB))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.0));
    if let Some(underlay) = underlay {
        button = button.child(underlay).child(
            div()
                .id((element_id, "glass-overlay"))
                .absolute()
                .inset_0()
                .rounded(px(RADIUS_CONTROL))
                .border_1()
                .border_color(border)
                // Hover lives above the underlay texture so it is not hidden.
                .hover(move |s| s.bg(hover_bg).border_color(hover_border))
                .active(move |s| s.bg(active_bg)),
        );
    }
    let content = div()
        .relative()
        .min_w(px(0.0))
        .flex()
        .items_center()
        .gap(px(6.0))
        .when_some(icon, |el, ic| el.child(lucide_icon(ic, 14.0, muted)))
        .child(div().min_w(px(0.0)).truncate().child(label.into()))
        .when(trailing_chevron, |el| {
            el.child(lucide_icon(IconName::ChevronDown, 13.0, pal.text_muted))
        });
    button.child(content)
}

/// Compact semi-transparent frosted pill chip button.
pub fn glass_pill_btn(
    id: impl Into<ElementId>,
    pal: &AppPalette,
    backdrop: Option<BlurBackdrop>,
) -> Stateful<Div> {
    let hover_bg = pal.glass_btn_hover;
    let active_bg = pal.subtle_active_bg();
    let hover_border = pal.border_strong;
    let element_id: ElementId = id.into();
    let underlay = gpu_blur_underlay(pal, backdrop, RADIUS_PILL, pal.glass_btn_bg);
    let has_underlay = underlay.is_some();
    let mut button = div()
        .id(element_id.clone())
        .cursor_pointer()
        .relative()
        .flex_shrink_0()
        .rounded(px(RADIUS_PILL))
        .when(!has_underlay, |el| {
            el.bg(pal.glass_btn_bg)
                .border_1()
                .border_color(pal.glass_btn_border)
                .hover(move |s| s.bg(hover_bg).border_color(hover_border))
                .active(move |s| s.bg(active_bg))
        });
    if let Some(underlay) = underlay {
        button = button.child(underlay).child(
            div()
                .id((element_id, "glass-pill-overlay"))
                .absolute()
                .inset_0()
                .rounded(px(RADIUS_PILL))
                .border_1()
                .border_color(pal.glass_btn_border)
                .hover(move |s| s.bg(hover_bg).border_color(hover_border))
                .active(move |s| s.bg(active_bg)),
        );
    }
    button
}

pub fn danger_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    pal: &AppPalette,
) -> Stateful<Div> {
    let danger = pal.danger;
    let hover_fg = contrast_on_color(danger);
    let active_bg = danger.opacity(0.84);
    div()
        .id(id)
        .cursor_pointer()
        .h(px(CONTROL_HEIGHT))
        .px(px(14.0))
        .flex_shrink_0()
        .rounded(px(RADIUS_CONTROL))
        .bg(pal.danger_soft)
        .hover(move |s| s.bg(danger).text_color(hover_fg))
        .active(move |s| s.bg(active_bg).text_color(hover_fg))
        .border_1()
        .border_color(pal.danger.opacity(0.35))
        .text_color(pal.danger)
        .text_size(px(FONT_SUB))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .child(label.into())
}

/// Compact mini segmented control matching `.peq-mini-seg`.
pub fn segmented_option(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    pal: &AppPalette,
) -> Stateful<Div> {
    let text_hover = pal.text_primary;
    let press_bg = pal.subtle_hover_bg();
    div()
        .id(id)
        .cursor_pointer()
        .px(px(11.0))
        .py(px(5.0))
        .rounded(px(RADIUS_MINI))
        .bg(if active {
            pal.accent
        } else {
            transparent_black()
        })
        .hover(move |s| if active { s } else { s.text_color(text_hover) })
        .active(move |s| if active { s } else { s.bg(press_bg) })
        .text_color(if active {
            pal.accent_contrast
        } else {
            pal.text_secondary
        })
        .text_size(px(FONT_SUB))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(label.into())
}

pub fn segmented_container(pal: &AppPalette) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(RADIUS_CONTROL))
        .bg(pal.bg_surface)
        .border_1()
        .border_color(pal.border_subtle)
}

/// Exact `.segmented` with GPU-painted sliding pill thumb powered by GPUI 0.3.0 spring physics.
#[allow(clippy::too_many_arguments)]
pub fn animated_pill_segmented<F>(
    anim_key: &str,
    labels: &[(String, SharedString)],
    active_idx: usize,
    glass: bool,
    compact: bool,
    green_on_index1: bool,
    anim: &AnimState,
    pal: &AppPalette,
    on_select: F,
) -> Div
where
    F: Fn(usize, &mut Window, &mut App) + 'static,
{
    let count = labels.len().max(1);
    let clamped_idx = active_idx.min(count - 1);
    let slide = anim.sample_spring(anim_key, clamped_idx as f32, SpringPreset::Snappy);
    let thumb_color = if green_on_index1 {
        lerp_hsla(pal.accent, pal.led_green, slide.clamp(0.0, 1.0))
    } else {
        pal.accent
    };
    let track_bg = if glass {
        pal.glass_recessed
    } else {
        pal.bg_canvas
    };
    let track_border = if glass {
        pal.glass_border
    } else {
        pal.border_subtle
    };

    let thumb_canvas = canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let pad = 3.0_f32;
            let inner_w = (f32::from(bounds.size.width) - pad * 2.0).max(1.0);
            let inner_h = (f32::from(bounds.size.height) - pad * 2.0).max(1.0);
            let seg_w = inner_w / count as f32;
            let tx = f32::from(bounds.origin.x) + pad + slide * seg_w;
            let ty = f32::from(bounds.origin.y) + pad;
            let r = inner_h * 0.5;
            window.paint_quad(
                fill(
                    Bounds::new(point(px(tx), px(ty)), size(px(seg_w), px(inner_h))),
                    thumb_color,
                )
                .corner_radii(px(r)),
            );
        },
    )
    .size_full();

    let active_text_color = contrast_on_color(if green_on_index1 && clamped_idx == 1 {
        pal.led_green
    } else {
        pal.accent
    });
    let on_select = Rc::new(on_select);
    let mut row = div().relative().size_full().flex().items_stretch();
    let text_hover = pal.text_primary;
    for (idx, (id_str, label)) in labels.iter().enumerate() {
        let is_active = idx == clamped_idx;
        let cb = Rc::clone(&on_select);
        row = row.child(
            div()
                .id(SharedString::from(id_str.clone()))
                .cursor_pointer()
                .flex_1()
                .min_w(px(0.0))
                .h_full()
                .px(px(if compact { 6.0 } else { 10.0 }))
                .rounded(px(RADIUS_PILL))
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(if compact { FONT_CAPTION } else { FONT_SUB }))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if is_active {
                    active_text_color
                } else {
                    pal.text_secondary
                })
                .hover(move |s| {
                    if is_active {
                        s
                    } else {
                        s.text_color(text_hover)
                    }
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .on_click(move |_, window, cx| {
                    cb(idx, window, cx);
                })
                .child(div().truncate().child(label.clone())),
        );
    }

    div()
        .relative()
        .h(px(CONTROL_HEIGHT))
        .p(px(3.0))
        .rounded(px(RADIUS_PILL))
        .bg(track_bg)
        .border_1()
        .border_color(track_border)
        .overflow_hidden()
        .child(div().absolute().inset_0().child(thumb_canvas))
        .child(row)
}

#[derive(Clone)]
struct SwitchDrag {
    key: String,
}

type ToggleChange = Rc<dyn Fn(&bool, &mut Window, &mut App)>;

impl Render for SwitchDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Exact `.af-switch` plump pill switch with click and knob-drag interaction.
pub fn animated_toggle_switch(
    id: &'static str,
    checked: bool,
    anim: &AnimState,
    pal: &AppPalette,
    on_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    toggle_switch(id, checked, anim, pal, Some(Rc::new(on_change)))
}

/// Non-interactive visual used for disabled settings.
pub fn animated_toggle_switch_visual(
    id: &'static str,
    checked: bool,
    anim: &AnimState,
    pal: &AppPalette,
) -> Stateful<Div> {
    toggle_switch(id, checked, anim, pal, None)
}

fn toggle_switch(
    id: &'static str,
    checked: bool,
    anim: &AnimState,
    pal: &AppPalette,
    on_change: Option<ToggleChange>,
) -> Stateful<Div> {
    let drag_progress = ACTIVE_SWITCH_DRAG.with(|slot| {
        slot.borrow()
            .as_ref()
            .filter(|(key, _)| key == id)
            .map(|(_, progress)| *progress)
    });
    let p = if let Some(progress) = drag_progress {
        anim.set_spring_position(id, progress, SpringPreset::Bouncy);
        progress
    } else {
        anim.sample_spring(id, if checked { 1.0 } else { 0.0 }, SpringPreset::Bouncy)
    };
    let track_bg = lerp_hsla(pal.bg_elevated_hover, pal.accent, p);
    let knob_bg = lerp_hsla(pal.text_secondary, pal.accent_contrast, p);
    let knob_left = 3.0 + p * 20.0;
    let drag_key = id.to_string();
    let move_key = drag_key.clone();
    let start_key = drag_key.clone();
    let knob = div()
        .id(SharedString::from(format!("{id}-knob")))
        .ml(px(knob_left))
        .w(px(20.0))
        .h(px(20.0))
        .rounded(px(RADIUS_PILL))
        .bg(knob_bg)
        .shadow(vec![gpui_kit::BoxShadow::new(
            px(0.0),
            px(0.0),
            rgba(0x00000033).into(),
        )
        .blur_radius(px(2.0))])
        .when(on_change.is_some(), move |el| {
            el.on_mouse_down(MouseButton::Left, move |event, _, _| {
                SUPPRESS_SWITCH_CLICK.set(false);
                SWITCH_DRAG_START.with(|slot| {
                    *slot.borrow_mut() = Some((
                        start_key.clone(),
                        f32::from(event.position.x),
                        p.clamp(0.0, 1.0),
                    ));
                });
            })
            .on_drag(SwitchDrag { key: drag_key }, |drag, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| drag.clone())
            })
            .on_drag_move::<SwitchDrag>(move |event, _, cx| {
                if event.drag(cx).key != move_key {
                    return;
                }
                let Some((start_x, start_progress)) = SWITCH_DRAG_START.with(|slot| {
                    slot.borrow()
                        .as_ref()
                        .filter(|(key, _, _)| key == &move_key)
                        .map(|(_, x, progress)| (*x, *progress))
                }) else {
                    return;
                };
                let delta = (f32::from(event.event.position.x) - start_x) / 20.0;
                let progress = (start_progress + delta).clamp(0.0, 1.0);
                ACTIVE_SWITCH_DRAG.with(|slot| {
                    *slot.borrow_mut() = Some((move_key.clone(), progress));
                });
                cx.refresh_windows();
            })
        });

    let is_interactive = on_change.is_some();
    let hover_bg = if checked {
        pal.accent_hover
    } else {
        pal.border_strong
    };
    let mut root = div()
        .id(id)
        .when(is_interactive, |el| {
            el.cursor_pointer().hover(move |s| s.bg(hover_bg))
        })
        .when(!is_interactive, |el| el.cursor_default())
        .relative()
        .w(px(46.0))
        .h(px(26.0))
        .rounded(px(RADIUS_PILL))
        .bg(track_bg)
        .flex_shrink_0()
        .child(div().absolute().inset_0().flex().items_center().child(knob));

    if let Some(callback) = on_change {
        let click_callback = Rc::clone(&callback);
        let key_callback = Rc::clone(&callback);
        let up_callback = Rc::clone(&callback);
        let up_out_callback = Rc::clone(&callback);
        let up_key = id.to_string();
        let up_out_key = id.to_string();

        root = root
            .tab_index(0)
            .on_key_down(move |ev, window, cx| {
                if matches!(ev.keystroke.key.as_str(), "space" | "enter") {
                    key_callback(&!checked, window, cx);
                    cx.stop_propagation();
                }
            })
            .on_mouse_down(MouseButton::Left, |_, _, _| {
                SUPPRESS_SWITCH_CLICK.set(false);
            })
            .on_click(move |_, window, cx| {
                if SUPPRESS_SWITCH_CLICK.replace(false) {
                    return;
                }
                click_callback(&!checked, window, cx);
            })
            .on_mouse_up(MouseButton::Left, move |_, window, cx| {
                finish_switch_drag(&up_key, checked, true, &up_callback, window, cx);
            })
            .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
                finish_switch_drag(&up_out_key, checked, false, &up_out_callback, window, cx);
            });
    }

    root
}

fn finish_switch_drag(
    key: &str,
    checked: bool,
    suppress_click: bool,
    callback: &ToggleChange,
    window: &mut Window,
    cx: &mut App,
) {
    let progress = ACTIVE_SWITCH_DRAG.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot
            .as_ref()
            .is_some_and(|(active_key, _)| active_key == key)
        {
            slot.take().map(|(_, progress)| progress)
        } else {
            None
        }
    });
    SWITCH_DRAG_START.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot
            .as_ref()
            .is_some_and(|(start_key, _, _)| start_key == key)
        {
            slot.take();
        }
    });
    let Some(progress) = progress else {
        return;
    };

    SUPPRESS_SWITCH_CLICK.set(suppress_click);
    let next = progress >= 0.5;
    if next != checked {
        callback(&next, window, cx);
    }
    cx.refresh_windows();
}

/// Exact `.af-checkbox` (20x20px, radius 6px, 1px border, 12px checkmark).
pub fn check_box(id: impl Into<ElementId>, checked: bool, pal: &AppPalette) -> Stateful<Div> {
    let hover_border = pal.accent;
    let active_bg = if checked {
        pal.accent.opacity(0.84)
    } else {
        pal.bg_elevated
    };
    div()
        .id(id)
        .cursor_pointer()
        .flex_shrink_0()
        .w(px(20.0))
        .h(px(20.0))
        .rounded(px(RADIUS_CHECK))
        .bg(if checked { pal.accent } else { pal.bg_canvas })
        .border_1()
        .border_color(if checked {
            pal.accent
        } else {
            pal.border_strong
        })
        .hover(move |s| s.border_color(hover_border))
        .active(move |s| s.bg(active_bg))
        .flex()
        .items_center()
        .justify_center()
        .when(checked, |el| {
            el.child(lucide_icon(IconName::Check, 12.0, pal.accent_contrast))
        })
}

/// Exact `.af-slider` (height 28px, track 7px, thumb 17px white circle with 2px accent border).
#[derive(Clone)]
struct SliderDrag {
    key: String,
}

impl Render for SliderDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[allow(clippy::too_many_arguments)]
pub fn interactive_slider(
    id: impl Into<ElementId>,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
    safe_cap_norm: Option<f32>,
    pal: &AppPalette,
    on_change: impl Fn(f32, &mut Window, &mut App) + 'static,
) -> AnyElement {
    interactive_slider_opts(
        id,
        value,
        min,
        max,
        step,
        safe_cap_norm,
        false,
        false,
        pal,
        on_change,
    )
}

/// Slider with balance tick-marks behind the track (`.immersive-balance-slider-track`).
#[allow(clippy::too_many_arguments)]
pub fn interactive_slider_with_ticks(
    id: impl Into<ElementId>,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
    pal: &AppPalette,
    on_change: impl Fn(f32, &mut Window, &mut App) + 'static,
) -> AnyElement {
    interactive_slider_opts(id, value, min, max, step, None, true, false, pal, on_change)
}

/// Slider with optional disabled state and mouse-up commit callback (for Windows volume chime).
#[allow(clippy::too_many_arguments)]
pub fn interactive_slider_opts(
    id: impl Into<ElementId>,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
    safe_cap_norm: Option<f32>,
    show_ticks: bool,
    disabled: bool,
    pal: &AppPalette,
    on_change: impl Fn(f32, &mut Window, &mut App) + 'static,
) -> AnyElement {
    interactive_slider_full(
        id,
        value,
        min,
        max,
        step,
        safe_cap_norm,
        show_ticks,
        disabled,
        pal,
        on_change,
        None::<fn(f32, &mut Window, &mut App)>,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn interactive_slider_full(
    id: impl Into<ElementId>,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
    safe_cap_norm: Option<f32>,
    show_ticks: bool,
    disabled: bool,
    pal: &AppPalette,
    on_change: impl Fn(f32, &mut Window, &mut App) + 'static,
    on_commit: Option<impl Fn(f32, &mut Window, &mut App) + 'static>,
) -> AnyElement {
    let norm = if max > min {
        ((value - min) / (max - min)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let on_change = Rc::new(on_change);
    let on_commit = on_commit.map(Rc::new);
    let bounds_cell = Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
    let last_val = Rc::new(std::cell::Cell::new(value));

    let track_bg = pal.bg_elevated_hover;
    let fill_color = if disabled { pal.text_muted } else { pal.accent };
    let thumb_bg: Hsla = if disabled {
        pal.bg_elevated
    } else {
        rgb(0xffffff).into()
    };
    let thumb_border = fill_color;
    let tick_color = pal.border_strong.opacity(0.55);
    let warn_color = pal.warn;
    let bounds_paint = Rc::clone(&bounds_cell);

    let bar = canvas(
        move |bounds, _, _| {
            bounds_paint.set(bounds);
            bounds
        },
        move |bounds, _, window, _| {
            let cy = bounds.origin.y + bounds.size.height * 0.5;
            let track_h = px(7.0);
            let track_y = cy - track_h * 0.5;
            let thumb_r_f = 8.5_f32;
            let thumb_r = px(thumb_r_f);
            let ox = f32::from(bounds.origin.x);
            let total_w = f32::from(bounds.size.width).max(thumb_r_f * 2.0);
            let usable_w = (total_w - thumb_r_f * 2.0).max(1.0);
            let thumb_cx = ox + thumb_r_f + usable_w * norm;

            if show_ticks {
                for i in 0..=10 {
                    let tx = ox + thumb_r_f + usable_w * (i as f32 / 10.0);
                    let tick_b = Bounds::new(point(px(tx), cy - px(5.0)), size(px(1.0), px(10.0)));
                    window.paint_quad(fill(tick_b, tick_color));
                }
            }

            let track_bounds = Bounds::new(
                point(bounds.origin.x, track_y),
                size(bounds.size.width, track_h),
            );
            window.paint_quad(fill(track_bounds, track_bg).corner_radii(px(3.5)));

            let fill_w = (thumb_cx - ox).clamp(0.0, total_w);
            if fill_w > 1.0 && norm > 0.001 {
                let fill_bounds =
                    Bounds::new(point(bounds.origin.x, track_y), size(px(fill_w), track_h));
                window.paint_quad(fill(fill_bounds, fill_color).corner_radii(px(3.5)));
            }

            if let Some(cap) = safe_cap_norm {
                let cap_x = ox + thumb_r_f + usable_w * cap.clamp(0.0, 1.0);
                let marker = Bounds::new(
                    point(px(cap_x - 1.0), cy - px(6.0)),
                    size(px(2.0), px(12.0)),
                );
                window.paint_quad(fill(marker, warn_color).corner_radii(px(1.0)));
            }

            // 17px thumb with 2px accent border centered directly on `thumb_cx` (zero deadzone)
            let thumb_bounds = Bounds::new(
                point(px(thumb_cx - thumb_r_f), cy - thumb_r),
                size(thumb_r * 2.0, thumb_r * 2.0),
            );
            window.paint_quad(quad(
                thumb_bounds,
                thumb_r,
                thumb_bg,
                px(2.0),
                thumb_border,
                BorderStyle::Solid,
            ));
        },
    )
    .w_full()
    .h(px(28.0));

    let b_down = Rc::clone(&bounds_cell);
    let cb_down = Rc::clone(&on_change);
    let element_id: ElementId = id.into();
    let drag_key = element_id.to_string();
    let key_down = drag_key.clone();
    let bounds_drag = Rc::clone(&bounds_cell);
    let change_drag = Rc::clone(&on_change);
    let drag_identity = drag_key.clone();
    let last_key = Rc::clone(&last_val);
    let change_key = Rc::clone(&on_change);
    let key_up = drag_key.clone();
    let cb_up = on_commit.clone();
    let key_up_out = drag_key.clone();
    let cb_up_out = on_commit.clone();
    let cb_key = on_commit;

    let mut root = div().id(element_id).w_full().h(px(28.0));
    if disabled {
        root = root.opacity(0.45).cursor_default();
    } else {
        root = root
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                cx.stop_propagation();
                let v = slider_value_at(ev.position, b_down.get(), min, max, step);
                ACTIVE_SLIDER_DRAG.with(|slot| *slot.borrow_mut() = Some((key_down.clone(), v)));
                cb_down(v, window, cx);
            })
            .on_drag(SliderDrag { key: drag_key }, |drag, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| drag.clone())
            })
            .on_drag_move::<SliderDrag>(move |ev, window, cx| {
                if ev.drag(cx).key != drag_identity {
                    return;
                }
                let v = slider_value_at(ev.event.position, bounds_drag.get(), min, max, step);
                ACTIVE_SLIDER_DRAG
                    .with(|slot| *slot.borrow_mut() = Some((drag_identity.clone(), v)));
                change_drag(v, window, cx);
            })
            .tab_index(0)
            .on_key_down(move |ev, window, cx| {
                let delta = match ev.keystroke.key.as_str() {
                    "left" | "down" => -step,
                    "right" | "up" => step,
                    "pageup" => (max - min) / 20.0,
                    "pagedown" => -(max - min) / 20.0,
                    "home" | "end" => 0.0,
                    _ => return,
                };
                let v = match ev.keystroke.key.as_str() {
                    "home" => min,
                    "end" => max,
                    _ => {
                        let raw = last_key.get() + delta;
                        let stepped = if step > 0.0 {
                            ((raw - min) / step).round() * step + min
                        } else {
                            raw
                        };
                        stepped.clamp(min, max)
                    }
                };
                last_key.set(v);
                change_key(v, window, cx);
                if let Some(commit) = &cb_key {
                    commit(v, window, cx);
                }
                cx.stop_propagation();
            })
            .on_mouse_up(MouseButton::Left, move |_, window, cx| {
                finish_slider_drag(&key_up, cb_up.as_deref(), window, cx);
            })
            .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
                finish_slider_drag(&key_up_out, cb_up_out.as_deref(), window, cx);
            });
    }
    root.child(bar).into_any_element()
}

fn finish_slider_drag<F: Fn(f32, &mut Window, &mut App)>(
    key: &str,
    on_commit: Option<&F>,
    window: &mut Window,
    cx: &mut App,
) {
    let committed = ACTIVE_SLIDER_DRAG.with(|slot| {
        let mut guard = slot.borrow_mut();
        if guard.as_ref().is_some_and(|(k, _)| k == key) {
            guard.take().map(|(_, v)| v)
        } else {
            None
        }
    });
    if let (Some(v), Some(commit)) = (committed, on_commit) {
        commit(v, window, cx);
    }
}

fn slider_value_at(
    pos: Point<Pixels>,
    bounds: Bounds<Pixels>,
    min: f32,
    max: f32,
    step: f32,
) -> f32 {
    let thumb_r = 8.5_f32;
    let usable_w = (f32::from(bounds.size.width) - thumb_r * 2.0).max(1.0);
    let rel = ((f32::from(pos.x) - (f32::from(bounds.origin.x) + thumb_r)) / usable_w)
        .clamp(0.0, 1.0);
    let raw = min + rel * (max - min);
    let stepped = if step > 0.0 {
        ((raw - min) / step).round() * step + min
    } else {
        raw
    };
    stepped.clamp(min, max)
}

/// Silky-smooth GPU-sampled Immersive Hero atmosphere (zero concentric banding)
/// that also publishes its painted screen-space bounds so frosted glass cards
/// clip and sample their exact Gaussian-blurred slice in real time while scrolling.
pub fn immersive_backdrop_canvas(
    pal: &AppPalette,
    sharp_img: Option<Arc<RenderImage>>,
    record_bounds: Option<Rc<Cell<Bounds<Pixels>>>>,
) -> AnyElement {
    let fallback_bg = pal.bg_canvas;
    canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            if let Some(ref slot) = record_bounds {
                slot.set(bounds);
            }
            if let Some(ref img) = sharp_img {
                let img_bounds = backdrop_blur::padded_image_bounds(bounds, img);
                let _ = window.paint_image(
                    bounds,
                    img_bounds,
                    Corners::default(),
                    img.clone(),
                    0,
                    false,
                );
            } else {
                window.paint_quad(fill(bounds, fallback_bg));
            }
        },
    )
    .size_full()
    .into_any_element()
}

/// Bento hero media spotlight backdrop (silky GPU-sampled smooth radial glow).
/// Adapts corner radii between side-by-side (`left` rounded) and stacked (`top` rounded) layouts.
pub fn bento_media_backdrop_canvas(pal: &AppPalette, stacked: bool, cx: &App) -> AnyElement {
    let spotlight = backdrop_blur::bento_spotlight_texture(pal.dark, cx);
    let fallback = pal.bg_recessed;
    canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let r = px(RADIUS_CARD - 1.0);
            let radii = if stacked {
                Corners {
                    top_left: r,
                    top_right: r,
                    bottom_right: px(0.0),
                    bottom_left: px(0.0),
                }
            } else {
                Corners {
                    top_left: r,
                    top_right: px(0.0),
                    bottom_right: px(0.0),
                    bottom_left: r,
                }
            };
            if let Some(ref img) = spotlight {
                let img_bounds = backdrop_blur::padded_image_bounds(bounds, img);
                let _ = window.paint_image(bounds, img_bounds, radii, img.clone(), 0, false);
            } else {
                window.paint_quad(fill(bounds, fallback).corner_radii(radii));
            }
        },
    )
    .size_full()
    .into_any_element()
}

thread_local! {
    /// Cached stroked vector paths for the device illustrations, keyed by
    /// `(kind, path slot)` and holding the most recent canvas scale. Bounded to
    /// one entry per slot so resizing the window never grows the cache forever.
    static DEVICE_ARTWORK_PATHS: RefCell<HashMap<(DeviceArtworkKind, u8), (u32, Path)>> =
        RefCell::new(HashMap::new());
}

fn cached_device_path(
    kind: DeviceArtworkKind,
    scale: f32,
    slot: u8,
    build: impl FnOnce() -> Option<Path>,
) -> Option<Path> {
    let key = (kind, slot);
    let scale_bits = scale.to_bits();
    DEVICE_ARTWORK_PATHS.with(|cache| {
        if let Some((cached_scale, path)) = cache.borrow().get(&key) {
            if *cached_scale == scale_bits {
                return Some(path.clone());
            }
        }
        let path = build()?;
        cache.borrow_mut().insert(key, (scale_bits, path.clone()));
        Some(path)
    })
}

/// Exact port of all 7 vector illustrations in `src/components/DeviceArtwork.tsx`
/// using the original `360 x 180` viewBox coordinates and dual-theme industrial hardware palette.
pub fn device_vector_artwork_canvas(
    kind: DeviceArtworkKind,
    pal: &AppPalette,
    width_px: f32,
    height_px: f32,
) -> AnyElement {
    let dark = pal.dark;
    let accent = pal.accent;

    canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let bw = f32::from(bounds.size.width).max(1.0);
            let bh = f32::from(bounds.size.height).max(1.0);
            let scale = (bw / 360.0).min(bh / 180.0);
            let ox = f32::from(bounds.origin.x) + (bw - 360.0 * scale) * 0.5;
            let oy = f32::from(bounds.origin.y) + (bh - 180.0 * scale) * 0.5;

            let sx = |x: f32| ox + x * scale;
            let sy = |y: f32| oy + y * scale;
            let ss = |v: f32| v * scale;
            let lx = |x: f32| x * scale;
            let ly = |y: f32| y * scale;
            let path_offset = point(px(ox), px(oy));

            // Exact CSS variables from `.device-artwork` (app.css lines 3598-3608)
            let art_body: Hsla = if dark {
                rgba(0xf2f4f824).into()
            } else {
                rgba(0xf4f8fff0).into()
            };
            let art_stroke: Hsla = if dark {
                rgba(0xf2f4f852).into()
            } else {
                rgba(0x1e293b3d).into()
            };
            let art_window: Hsla = if dark {
                rgba(0x1214178f).into()
            } else {
                rgba(0xeef4ffeb).into()
            };
            let art_window_stroke: Hsla = if dark {
                rgba(0xf2f4f829).into()
            } else {
                accent.opacity(0.24)
            };
            let art_detail: Hsla = if dark {
                rgba(0xf2f4f857).into()
            } else {
                rgba(0x3341555c).into()
            };
            let art_detail_soft: Hsla = if dark {
                rgba(0xf2f4f83d).into()
            } else {
                rgba(0x4755693d).into()
            };
            let art_accent_fill: Hsla = if dark {
                accent.opacity(0.22)
            } else {
                accent.opacity(0.16)
            };

            let paint_rect = |window: &mut Window,
                              x: f32,
                              y: f32,
                              w: f32,
                              h: f32,
                              rx: f32,
                              bg: Hsla,
                              stroke_w: f32,
                              stroke_c: Hsla| {
                let b = Bounds::new(point(px(sx(x)), px(sy(y))), size(px(ss(w)), px(ss(h))));
                if stroke_w > 0.0 {
                    window.paint_quad(quad(
                        b,
                        px(ss(rx)),
                        bg,
                        px((ss(stroke_w)).max(1.0)),
                        stroke_c,
                        BorderStyle::Solid,
                    ));
                } else {
                    window.paint_quad(fill(b, bg).corner_radii(px(ss(rx))));
                }
            };

            let paint_circle = |window: &mut Window,
                                cx: f32,
                                cy: f32,
                                r: f32,
                                bg: Hsla,
                                stroke_w: f32,
                                stroke_c: Hsla| {
                paint_rect(
                    window,
                    cx - r,
                    cy - r,
                    r * 2.0,
                    r * 2.0,
                    r,
                    bg,
                    stroke_w,
                    stroke_c,
                );
            };

            match kind {
                DeviceArtworkKind::Dongle => {
                    // Output jacks (x=64 y=72 6x14, x=64 y=96 6x16)
                    paint_rect(
                        window,
                        64.0,
                        72.0,
                        6.0,
                        14.0,
                        2.0,
                        art_detail,
                        0.0,
                        transparent_black(),
                    );
                    paint_rect(
                        window,
                        64.0,
                        96.0,
                        6.0,
                        16.0,
                        2.0,
                        accent.opacity(0.72),
                        0.0,
                        transparent_black(),
                    );
                    // Main body (x=70 y=48 164x84 rx=18)
                    paint_rect(
                        window, 70.0, 48.0, 164.0, 84.0, 18.0, art_body, 1.6, art_stroke,
                    );
                    // Glass window (x=88 y=62 128x56 rx=11)
                    paint_rect(
                        window,
                        88.0,
                        62.0,
                        128.0,
                        56.0,
                        11.0,
                        art_window,
                        1.2,
                        art_window_stroke,
                    );
                    // DAC core square (x=134 y=72 36x36 rx=8) + center LED circle (cx=152 cy=90 r=4.5)
                    paint_rect(
                        window,
                        134.0,
                        72.0,
                        36.0,
                        36.0,
                        8.0,
                        art_accent_fill,
                        1.3,
                        accent.opacity(0.58),
                    );
                    paint_circle(window, 152.0, 90.0, 4.5, accent, 0.0, transparent_black());
                    // Cubic Bezier pigtail cable: M 234 90 C 260 90 264 114 286 114
                    if let Some(p) = cached_device_path(kind, scale, 0, || {
                        let mut pb = PathBuilder::stroke(px((ss(4.5)).max(2.0)));
                        pb.move_to(point(px(lx(234.0)), px(ly(90.0))));
                        for i in 1..=20 {
                            let t = i as f32 / 20.0;
                            let mt = 1.0 - t;
                            let x = mt * mt * mt * 234.0
                                + 3.0 * mt * mt * t * 260.0
                                + 3.0 * mt * t * t * 264.0
                                + t * t * t * 286.0;
                            let y = mt * mt * mt * 90.0
                                + 3.0 * mt * mt * t * 90.0
                                + 3.0 * mt * t * t * 114.0
                                + t * t * t * 114.0;
                            pb.line_to(point(px(lx(x)), px(ly(y))));
                        }
                        pb.build().ok()
                    }) {
                        window.paint_path_at(&p, path_offset, art_detail);
                    }
                    // USB-C plug (x=284 y=105 18x18 rx=5)
                    paint_rect(
                        window, 284.0, 105.0, 18.0, 18.0, 5.0, art_body, 1.4, art_stroke,
                    );
                }
                DeviceArtworkKind::Desktop => {
                    paint_rect(
                        window, 46.0, 54.0, 268.0, 74.0, 14.0, art_body, 1.6, art_stroke,
                    );
                    paint_rect(
                        window,
                        64.0,
                        68.0,
                        108.0,
                        46.0,
                        8.0,
                        art_window,
                        1.2,
                        art_window_stroke,
                    );
                    // OLED wave curve
                    let pts = [
                        (76.0_f32, 96.0_f32),
                        (94.0, 89.0),
                        (114.0, 84.0),
                        (134.0, 91.0),
                        (148.0, 84.0),
                        (160.0, 86.0),
                    ];
                    if let Some(p) = cached_device_path(kind, scale, 0, || {
                        let mut pb = PathBuilder::stroke(px((ss(2.2)).max(1.5)));
                        for (i, &(x, y)) in pts.iter().enumerate() {
                            if i == 0 {
                                pb.move_to(point(px(lx(x)), px(ly(y))));
                            } else {
                                pb.line_to(point(px(lx(x)), px(ly(y))));
                            }
                        }
                        pb.build().ok()
                    }) {
                        window.paint_path_at(&p, path_offset, accent);
                    }
                    // Balanced & SE jacks
                    paint_circle(
                        window,
                        204.0,
                        91.0,
                        8.0,
                        transparent_black(),
                        1.6,
                        art_detail,
                    );
                    paint_circle(
                        window,
                        228.0,
                        91.0,
                        5.5,
                        transparent_black(),
                        1.5,
                        accent.opacity(0.72),
                    );
                    // Volume wheel
                    paint_circle(window, 276.0, 91.0, 21.0, art_body, 1.6, art_stroke);
                    if let Some(p) = cached_device_path(kind, scale, 1, || {
                        let mut needle = PathBuilder::stroke(px((ss(2.4)).max(1.6)));
                        needle.move_to(point(px(lx(276.0)), px(ly(91.0))));
                        needle.line_to(point(px(lx(286.0)), px(ly(81.0))));
                        needle.build().ok()
                    }) {
                        window.paint_path_at(&p, path_offset, accent);
                    }
                }
                DeviceArtworkKind::Overear => {
                    // Headband arc M 114 96 C 114 34 246 34 246 96
                    if let Some(p) = cached_device_path(kind, scale, 0, || {
                        let mut pb = PathBuilder::stroke(px((ss(7.0)).max(3.0)));
                        pb.move_to(point(px(lx(114.0)), px(ly(96.0))));
                        for i in 1..=24 {
                            let t = i as f32 / 24.0;
                            let mt = 1.0 - t;
                            let x = mt * mt * mt * 114.0
                                + 3.0 * mt * mt * t * 114.0
                                + 3.0 * mt * t * t * 246.0
                                + t * t * t * 246.0;
                            let y = mt * mt * mt * 96.0
                                + 3.0 * mt * mt * t * 34.0
                                + 3.0 * mt * t * t * 34.0
                                + t * t * t * 96.0;
                            pb.line_to(point(px(lx(x)), px(ly(y))));
                        }
                        pb.build().ok()
                    }) {
                        window.paint_path_at(&p, path_offset, art_detail);
                    }
                    paint_rect(
                        window, 98.0, 88.0, 32.0, 58.0, 15.0, art_body, 1.6, art_stroke,
                    );
                    paint_rect(
                        window, 230.0, 88.0, 32.0, 58.0, 15.0, art_body, 1.6, art_stroke,
                    );
                    paint_rect(
                        window,
                        106.5,
                        106.0,
                        3.0,
                        22.0,
                        1.5,
                        accent.opacity(0.82),
                        0.0,
                        transparent_black(),
                    );
                    paint_rect(
                        window,
                        250.5,
                        106.0,
                        3.0,
                        22.0,
                        1.5,
                        accent.opacity(0.82),
                        0.0,
                        transparent_black(),
                    );
                }
                DeviceArtworkKind::Iem => {
                    // Ear-hook cables
                    for (slot, flip) in [(0u8, 1.0_f32), (1, -1.0)] {
                        let mx = |v: f32| 180.0 + (v - 180.0) * flip;
                        if let Some(p) = cached_device_path(kind, scale, slot, || {
                            let mut pb = PathBuilder::stroke(px((ss(2.6)).max(1.5)));
                            let pts = [
                                (134.0, 72.0),
                                (116.0, 52.0),
                                (96.0, 58.0),
                                (92.0, 78.0),
                                (98.0, 108.0),
                                (106.0, 146.0),
                            ];
                            for (i, &(x, y)) in pts.iter().enumerate() {
                                if i == 0 {
                                    pb.move_to(point(px(lx(mx(x))), px(ly(y))));
                                } else {
                                    pb.line_to(point(px(lx(mx(x))), px(ly(y))));
                                }
                            }
                            pb.build().ok()
                        }) {
                            window.paint_path_at(&p, path_offset, art_detail);
                        }
                    }
                    // Left & right ergonomic shells
                    paint_rect(
                        window, 114.0, 68.0, 48.0, 56.0, 22.0, art_body, 1.6, art_stroke,
                    );
                    paint_rect(
                        window, 198.0, 68.0, 48.0, 56.0, 22.0, art_body, 1.6, art_stroke,
                    );
                    // Nozzle tips & faceplate dots
                    paint_rect(
                        window,
                        160.5,
                        91.0,
                        11.0,
                        18.0,
                        5.5,
                        art_detail_soft,
                        0.0,
                        transparent_black(),
                    );
                    paint_rect(
                        window,
                        188.5,
                        91.0,
                        11.0,
                        18.0,
                        5.5,
                        art_detail_soft,
                        0.0,
                        transparent_black(),
                    );
                    paint_circle(
                        window,
                        136.0,
                        96.0,
                        4.5,
                        accent.opacity(0.9),
                        0.0,
                        transparent_black(),
                    );
                    paint_circle(
                        window,
                        224.0,
                        96.0,
                        4.5,
                        accent.opacity(0.9),
                        0.0,
                        transparent_black(),
                    );
                }
                DeviceArtworkKind::Wireless => {
                    paint_rect(
                        window, 116.0, 46.0, 128.0, 92.0, 28.0, art_body, 1.6, art_stroke,
                    );
                    paint_rect(
                        window,
                        118.0,
                        81.5,
                        124.0,
                        1.4,
                        0.7,
                        art_detail_soft,
                        0.0,
                        transparent_black(),
                    );
                    paint_circle(window, 156.0, 70.0, 10.0, art_window, 1.5, art_stroke);
                    paint_rect(
                        window,
                        153.0,
                        80.0,
                        6.0,
                        22.0,
                        3.0,
                        art_detail,
                        0.0,
                        transparent_black(),
                    );
                    paint_circle(window, 204.0, 70.0, 10.0, art_window, 1.5, art_stroke);
                    paint_rect(
                        window,
                        201.0,
                        80.0,
                        6.0,
                        22.0,
                        3.0,
                        art_detail,
                        0.0,
                        transparent_black(),
                    );
                    paint_circle(window, 180.0, 116.0, 4.0, accent, 0.0, transparent_black());
                }
                DeviceArtworkKind::System => {
                    // Acoustic waves
                    for (slot, cx_w, dir) in [(0u8, 116.0_f32, -1.0_f32), (1, 244.0, 1.0)] {
                        if let Some(p) = cached_device_path(kind, scale, slot, || {
                            let mut pb = PathBuilder::stroke(px((ss(2.0)).max(1.4)));
                            pb.move_to(point(px(lx(cx_w)), px(ly(74.0))));
                            pb.line_to(point(px(lx(cx_w + dir * 6.0)), px(ly(90.0))));
                            pb.line_to(point(px(lx(cx_w)), px(ly(106.0))));
                            pb.build().ok()
                        }) {
                            window.paint_path_at(&p, path_offset, accent.opacity(0.48));
                        }
                    }
                    paint_rect(
                        window, 136.0, 32.0, 88.0, 116.0, 18.0, art_body, 1.6, art_stroke,
                    );
                    paint_circle(
                        window,
                        180.0,
                        60.0,
                        9.0,
                        transparent_black(),
                        1.5,
                        art_detail,
                    );
                    paint_circle(
                        window,
                        180.0,
                        60.0,
                        3.0,
                        art_detail,
                        0.0,
                        transparent_black(),
                    );
                    paint_circle(window, 180.0, 108.0, 24.0, art_window, 1.6, art_stroke);
                    paint_circle(
                        window,
                        180.0,
                        108.0,
                        9.0,
                        art_accent_fill,
                        1.6,
                        accent.opacity(0.82),
                    );
                }
                DeviceArtworkKind::Unknown => {
                    paint_rect(
                        window,
                        142.0,
                        76.0,
                        8.0,
                        28.0,
                        4.0,
                        art_detail_soft,
                        0.0,
                        transparent_black(),
                    );
                    paint_rect(
                        window,
                        159.0,
                        60.0,
                        8.0,
                        60.0,
                        4.0,
                        art_detail,
                        0.0,
                        transparent_black(),
                    );
                    paint_rect(
                        window,
                        176.0,
                        48.0,
                        8.0,
                        84.0,
                        4.0,
                        accent.opacity(0.9),
                        0.0,
                        transparent_black(),
                    );
                    paint_rect(
                        window,
                        193.0,
                        64.0,
                        8.0,
                        52.0,
                        4.0,
                        art_detail,
                        0.0,
                        transparent_black(),
                    );
                    paint_rect(
                        window,
                        210.0,
                        78.0,
                        8.0,
                        24.0,
                        4.0,
                        art_detail_soft,
                        0.0,
                        transparent_black(),
                    );
                }
            }
        },
    )
    .w(px(width_px))
    .h(px(height_px))
    .into_any_element()
}

struct MiniGraphCache {
    h_lines: Vec<(Path, bool)>,
    v_lines: Vec<Path>,
    area: Option<Path>,
    strokes: [Option<Path>; 3],
    nodes: Vec<(f32, f32)>,
}

thread_local! {
    /// Small map of recently-built miniature PEQ graph geometry (paths are in
    /// plot-local coordinates and painted with a translation, so hover/scroll
    /// frames reuse them without re-running curve math or stroke expansion).
    /// Several entries avoid thrashing when dual-channel graphs alternate.
    static MINI_GRAPH_CACHE: RefCell<HashMap<u64, Rc<MiniGraphCache>>> =
        RefCell::new(HashMap::new());
}

fn mini_graph_key(
    bands: &[PeqBand],
    global_gain_db: f32,
    wide: bool,
    w: f32,
    h: f32,
    sample_rate: f64,
    shelf_slope: bool,
) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bands.len().hash(&mut hasher);
    for b in bands {
        b.enabled.hash(&mut hasher);
        (b.filter_type as u8).hash(&mut hasher);
        b.freq.to_bits().hash(&mut hasher);
        b.gain.to_bits().hash(&mut hasher);
        b.q.to_bits().hash(&mut hasher);
    }
    global_gain_db.to_bits().hash(&mut hasher);
    wide.hash(&mut hasher);
    w.to_bits().hash(&mut hasher);
    h.to_bits().hash(&mut hasher);
    sample_rate.to_bits().hash(&mut hasher);
    shelf_slope.hash(&mut hasher);
    hasher.finish()
}

fn build_mini_graph(
    bands: &[PeqBand],
    global_gain_db: f32,
    wide: bool,
    w: f32,
    h: f32,
    sample_rate: f64,
    shelf_slope: bool,
) -> MiniGraphCache {
    let combined = compute_combined_curve_at(bands, sample_rate, shelf_slope);
    let active_pts: Vec<(f32, f32)> = bands
        .iter()
        .filter(|b| b.enabled && (b.gain.abs() >= 0.05 || b.filter_type != FilterType::PK))
        .map(|b| (freq_to_norm_x(b.freq as f64) as f32, b.gain + global_gain_db))
        .collect();

    let db_to_y = |db: f32| ((12.0 - db.clamp(-12.0, 12.0)) / 24.0) * h;
    let zero_y = db_to_y(0.0);

    let mut h_lines = Vec::new();
    let h_ticks: &[f32] = if wide {
        &[12.0, 6.0, 0.0, -6.0, -12.0]
    } else {
        &[6.0, 0.0, -6.0]
    };
    for &db in h_ticks {
        let gy = db_to_y(db);
        let mut g = PathBuilder::stroke(px(1.0));
        g.move_to(point(px(0.0), px(gy)));
        g.line_to(point(px(w), px(gy)));
        if let Ok(p) = g.build() {
            h_lines.push((p, db == 0.0));
        }
    }

    let mut v_lines = Vec::new();
    let v_freqs: &[f64] = if wide {
        &[
            32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
        ]
    } else {
        &[100.0, 1000.0, 10000.0]
    };
    for &f in v_freqs {
        let gx = (freq_to_norm_x(f) as f32) * w;
        let mut g = PathBuilder::stroke(px(1.0));
        g.move_to(point(px(gx), px(0.0)));
        g.line_to(point(px(gx), px(h)));
        if let Ok(p) = g.build() {
            v_lines.push(p);
        }
    }

    let freqs = sample_freqs();
    let mut area = PathBuilder::fill();
    area.move_to(point(px(0.0), px(zero_y)));
    for (i, &f) in freqs.iter().enumerate() {
        let x = (freq_to_norm_x(f) as f32) * w;
        let db = combined.total_db[i] as f32 + global_gain_db;
        area.line_to(point(px(x), px(db_to_y(db))));
    }
    area.line_to(point(px(w), px(zero_y)));
    area.close();
    let area = area.build().ok();

    let segs = 3;
    let n = freqs.len();
    let stroke_w = if wide { px(2.4) } else { px(2.2) };
    let mut strokes: [Option<Path>; 3] = [None, None, None];
    for (s, stroke_slot) in strokes.iter_mut().enumerate().take(segs) {
        let start = (s * (n - 1)) / segs;
        let end = ((s + 1) * (n - 1)) / segs;
        let mut pb = PathBuilder::stroke(stroke_w);
        for (k, i) in (start..=end).enumerate() {
            let x = (freq_to_norm_x(freqs[i]) as f32) * w;
            let db = combined.total_db[i] as f32 + global_gain_db;
            let pt = point(px(x), px(db_to_y(db)));
            if k == 0 {
                pb.move_to(pt);
            } else {
                pb.line_to(pt);
            }
        }
        if let Ok(p) = pb.build() {
            *stroke_slot = Some(p);
        }
    }

    let nodes = active_pts
        .into_iter()
        .map(|(nx, gain)| (nx * w, db_to_y(gain)))
        .collect();

    MiniGraphCache {
        h_lines,
        v_lines,
        area,
        strokes,
        nodes,
    }
}

/// Live miniature PEQ curve preview matching `PeqMiniPreviewChart` (both compact Bento & wide Immersive modes).
#[allow(clippy::too_many_arguments)]
pub fn peq_mini_curve_canvas_ext(
    bands: Vec<PeqBand>,
    global_gain_db: f32,
    enabled: bool,
    height_px: f32,
    wide: bool,
    shelf_slope: bool,
    sample_rate: f64,
    pal: &AppPalette,
) -> AnyElement {
    let accent = pal.accent;
    let cyan = pal.channel_right;
    let ok = pal.ok;
    let surface_c = pal.bg_surface;
    let zero_color = pal.chart_zero_line();
    let grid_color = pal.chart_grid();

    let pad_l = if wide { 34.0_f32 } else { 12.0 };
    let pad_r = if wide { 16.0_f32 } else { 12.0 };
    let pad_t = if wide { 14.0_f32 } else { 12.0 };
    let pad_b = if wide { 24.0_f32 } else { 12.0 };

    let plot = canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let w = (f32::from(bounds.size.width) - pad_l - pad_r).max(20.0);
            let h = (f32::from(bounds.size.height) - pad_t - pad_b).max(20.0);
            let x0 = f32::from(bounds.origin.x) + pad_l;
            let y0 = f32::from(bounds.origin.y) + pad_t;
            let origin = point(px(x0), px(y0));

            let key = mini_graph_key(&bands, global_gain_db, wide, w, h, sample_rate, shelf_slope);
            let graph = MINI_GRAPH_CACHE.with(|cache| {
                let mut cache = cache.borrow_mut();
                if let Some(cached) = cache.get(&key) {
                    return Rc::clone(cached);
                }
                let built = Rc::new(build_mini_graph(
                    &bands,
                    global_gain_db,
                    wide,
                    w,
                    h,
                    sample_rate,
                    shelf_slope,
                ));
                if cache.len() >= 4 {
                    cache.clear();
                }
                cache.insert(key, Rc::clone(&built));
                built
            });

            for (path, is_zero) in &graph.h_lines {
                window.paint_path_at(
                    path,
                    origin,
                    if *is_zero { zero_color } else { grid_color },
                );
            }
            for path in &graph.v_lines {
                window.paint_path_at(path, origin, grid_color);
            }
            if let Some(path) = &graph.area {
                window.paint_path_at(path, origin, accent.opacity(0.14));
            }
            let stroke_colors = [accent, cyan, ok];
            for (index, path) in graph.strokes.iter().enumerate() {
                if let Some(path) = path {
                    window.paint_path_at(path, origin, stroke_colors[index]);
                }
            }

            // Active band nodes with translucent halo
            let halo_r = if wide { 7.5_f32 } else { 6.0 };
            let dot_r = if wide { 3.6_f32 } else { 3.0 };
            for &(nx, ny) in &graph.nodes {
                let px_x = x0 + nx;
                let px_y = y0 + ny;
                window.paint_quad(
                    fill(
                        Bounds::new(
                            point(px(px_x - halo_r), px(px_y - halo_r)),
                            size(px(halo_r * 2.0), px(halo_r * 2.0)),
                        ),
                        accent.opacity(0.22),
                    )
                    .corner_radii(px(halo_r)),
                );
                window.paint_quad(quad(
                    Bounds::new(
                        point(px(px_x - dot_r), px(px_y - dot_r)),
                        size(px(dot_r * 2.0), px(dot_r * 2.0)),
                    ),
                    px(dot_r),
                    cyan,
                    px(1.2),
                    surface_c,
                    BorderStyle::Solid,
                ));
            }
        },
    )
    .w_full()
    .h(px(height_px));

    let mut container = div()
        .relative()
        .w_full()
        .h(px(height_px))
        .when(!enabled, |el| el.opacity(0.36))
        .child(plot);

    if wide {
        let plot_h = (height_px - pad_t - pad_b).max(20.0);
        for (lbl, frac) in [("+12", 0.0_f32), ("0", 0.5), ("-12", 1.0)] {
            container = container.child(
                div()
                    .absolute()
                    .left(px(4.0))
                    .w(px(24.0))
                    .top(px(pad_t + plot_h * frac - 7.0))
                    .text_right()
                    .text_size(px(FONT_NANO))
                    .text_color(pal.text_muted)
                    .child(lbl),
            );
        }
        let mut x_axis = div()
            .absolute()
            .left(px(pad_l))
            .right(px(pad_r))
            .bottom(px(4.0))
            .h(px(14.0));
        for &(hz, lbl) in &[
            (32.0_f64, "32"),
            (64.0, "64"),
            (125.0, "125"),
            (250.0, "250"),
            (500.0, "500"),
            (1000.0, "1k"),
            (2000.0, "2k"),
            (4000.0, "4k"),
            (8000.0, "8k"),
            (16000.0, "16k"),
        ] {
            let nx = freq_to_norm_x(hz) as f32;
            x_axis = x_axis.child(
                div()
                    .absolute()
                    .left(relative(nx))
                    .ml(px(-14.0))
                    .w(px(28.0))
                    .text_center()
                    .text_size(px(FONT_NANO))
                    .text_color(pal.text_muted)
                    .child(lbl),
            );
        }
        container = container.child(x_axis);
    }

    container.into_any_element()
}

fn sinc(x: f32) -> f32 {
    if x.abs() < 1e-5 {
        return 1.0;
    }
    let px = PI * x;
    px.sin() / px
}

fn sample_filter_impulse(filter: DacFilter, sample: f32) -> f32 {
    match filter {
        DacFilter::FastLL => {
            let t0 = 42.0;
            if sample <= t0 {
                return 0.0;
            }
            let s = sample - t0;
            let onset = 1.0 - (-(s / 11.0).powi(2)).exp();
            1.38 * onset * (2.0 * PI * s / 34.0).sin() * (-s / 64.0).exp()
        }
        DacFilter::FastPC => {
            let d = sample - 220.0;
            0.98 * sinc(d / 16.0) * (-(d / 110.0).powi(2)).exp()
        }
        DacFilter::SlowLL => {
            let t0 = 42.0;
            if sample <= t0 {
                return 0.0;
            }
            let s = sample - t0;
            let onset = 1.0 - (-(s / 11.0).powi(2)).exp();
            1.72 * onset * (2.0 * PI * s / 36.0).sin() * (-s / 24.0).exp()
        }
        DacFilter::SlowPC => {
            let d = sample - 220.0;
            0.98 * sinc(d / 16.0) * (-(d / 36.0).powi(2)).exp()
        }
        DacFilter::NonOS => {
            let d = sample - 230.0;
            0.92 * (-(d / 34.0).powi(2)).exp() - 0.05 * (-((d - 64.0) / 24.0).powi(2)).exp()
        }
    }
}

/// Exact port of `DeviceBentoDashboard.tsx` time-domain DAC impulse response oscilloscope
/// with smooth 280ms point-by-point curve morphing between filters (`transition: d 280ms var(--ease-out)`).
pub fn dac_filter_impulse_canvas_morph(
    prev_filter: DacFilter,
    cur_filter: DacFilter,
    morph_t: f32,
    pal: &AppPalette,
) -> AnyElement {
    let curve_color = pal.accent;
    let fill_color = pal.accent.opacity(0.18);
    let zero_color = pal.chart_zero_line();
    let grid_color = pal.chart_grid();
    let chart_h = 138.0_f32;
    let pad_l = 30.0_f32;
    let pad_r = 12.0_f32;
    let pad_t = 10.0_f32;
    let pad_b = 20.0_f32;
    let t_clamped = morph_t.clamp(0.0, 1.0);

    let plot = canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let w = (f32::from(bounds.size.width) - pad_l - pad_r).max(16.0);
            let h = (f32::from(bounds.size.height) - pad_t - pad_b).max(16.0);
            let x0 = f32::from(bounds.origin.x) + pad_l;
            let y0 = f32::from(bounds.origin.y) + pad_t;

            let val_to_y = |v: f32| {
                let norm = (v - (-0.8)) / (1.2 - (-0.8));
                y0 + (1.0 - norm) * h
            };
            let zero_y = val_to_y(0.0);

            // Batch all non-zero horizontal grid lines and all 5 vertical dashed lines into ONE path
            // (replaces ~90 separate PathBuilder::stroke tessellations per frame).
            let mut grid_pb = PathBuilder::stroke(px(1.0));
            for tick in [1.2_f32, 0.8, 0.4, 0.0, -0.4, -0.8] {
                let ty = val_to_y(tick);
                if tick == 0.0 {
                    let mut g = PathBuilder::stroke(px(1.0));
                    g.move_to(point(px(x0), px(ty)));
                    g.line_to(point(px(x0 + w), px(ty)));
                    if let Ok(p) = g.build() {
                        window.paint_path(p, zero_color);
                    }
                } else {
                    grid_pb.move_to(point(px(x0), px(ty)));
                    grid_pb.line_to(point(px(x0 + w), px(ty)));
                }
            }
            for step in 1..6 {
                let gx = x0 + (step as f32 / 6.0) * w;
                let mut y_cur = y0;
                while y_cur < y0 + h {
                    let y_end = (y_cur + 3.0).min(y0 + h);
                    grid_pb.move_to(point(px(gx), px(y_cur)));
                    grid_pb.line_to(point(px(gx), px(y_end)));
                    y_cur += 7.0;
                }
            }
            if let Ok(p) = grid_pb.build() {
                window.paint_path(p, grid_color);
            }

            const N: usize = 160;
            let exact = (t_clamped - 1.0).abs() < 1e-4 || prev_filter == cur_filter;
            let mut pts = [point(px(0.0), px(0.0)); N];
            for (i, slot) in pts.iter_mut().enumerate() {
                let frac = i as f32 / (N - 1) as f32;
                let s = frac * 600.0;
                let v = if exact {
                    sample_filter_impulse(cur_filter, s)
                } else {
                    lerp_f32(
                        sample_filter_impulse(prev_filter, s),
                        sample_filter_impulse(cur_filter, s),
                        t_clamped,
                    )
                };
                *slot = point(px(x0 + frac * w), px(val_to_y(v)));
            }

            let mut area = PathBuilder::fill();
            area.move_to(point(px(x0), px(zero_y)));
            for &pt in &pts {
                area.line_to(pt);
            }
            area.line_to(point(px(x0 + w), px(zero_y)));
            area.close();
            if let Ok(p) = area.build() {
                window.paint_path(p, fill_color);
            }

            let mut pb = PathBuilder::stroke(px(2.2));
            for (i, &pt) in pts.iter().enumerate() {
                if i == 0 {
                    pb.move_to(pt);
                } else {
                    pb.line_to(pt);
                }
            }
            if let Ok(p) = pb.build() {
                window.paint_path(p, curve_color);
            }
        },
    )
    .w_full()
    .h(px(chart_h));

    let plot_h = chart_h - pad_t - pad_b;
    let mut wrap = div().relative().w_full().h(px(chart_h)).child(plot);

    for (val, lbl) in [
        (1.2_f32, "1.2"),
        (0.8, "0.8"),
        (0.4, "0.4"),
        (0.0, "0"),
        (-0.4, "-0.4"),
        (-0.8, "-0.8"),
    ] {
        let norm = (val - (-0.8)) / 2.0;
        let y = pad_t + (1.0 - norm) * plot_h;
        wrap = wrap.child(
            div()
                .absolute()
                .left(px(2.0))
                .w(px(24.0))
                .top(px(y - 6.5))
                .text_right()
                .text_size(px(FONT_NANO))
                .text_color(pal.text_muted)
                .child(lbl),
        );
    }

    let mut x_axis = div()
        .absolute()
        .left(px(pad_l))
        .right(px(pad_r))
        .bottom(px(3.0))
        .h(px(13.0));
    for (idx, lbl) in ["0", "100", "200", "300", "400", "500", "600"]
        .iter()
        .enumerate()
    {
        let frac = idx as f32 / 6.0;
        let label_el = if idx == 0 {
            div().absolute().left(px(0.0)).text_left()
        } else if idx == 6 {
            div().absolute().right(px(0.0)).text_right()
        } else {
            div()
                .absolute()
                .left(relative(frac))
                .ml(px(-14.0))
                .w(px(28.0))
                .text_center()
        };
        x_axis = x_axis.child(
            label_el
                .text_size(px(FONT_NANO))
                .text_color(pal.text_muted)
                .child(*lbl),
        );
    }
    wrap.child(x_axis).into_any_element()
}

/// Exact `.volume-arc-gauge` (60x60px, r=24, strokeWidth=4.5, 240° sweep 150°..390°)
/// with smooth 180ms animated arc sweep.
pub fn volume_arc_canvas(
    animated_percent: f32,
    display_percent: i32,
    muted: bool,
    pal: &AppPalette,
) -> AnyElement {
    let track_color = pal.bg_elevated;
    let active_color = if muted { pal.text_muted } else { pal.accent };
    let pct = animated_percent.clamp(0.0, 100.0);

    let arc = canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
            let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;
            let r = (f32::from(bounds.size.width).min(f32::from(bounds.size.height)) * 0.5 - 6.0)
                .max(8.0);
            let start_deg = 150.0_f32;
            let sweep_deg = 240.0_f32;

            let paint_arc = |window: &mut Window, end_frac: f32, color: Hsla| {
                let stroke_w = 4.5_f32;
                let cap_r = stroke_w * 0.5;
                let steps = ((end_frac * 64.0).ceil() as usize).max(2);
                let mut pb = PathBuilder::stroke(px(stroke_w));
                for i in 0..=steps {
                    let frac = (i as f32 / steps as f32) * end_frac;
                    let rad = (start_deg + sweep_deg * frac).to_radians();
                    let pt = point(px(cx + r * rad.cos()), px(cy + r * rad.sin()));
                    if i == 0 {
                        pb.move_to(pt);
                    } else {
                        pb.line_to(pt);
                    }
                }
                if let Ok(p) = pb.build() {
                    window.paint_path(p, color);
                }
                // Rounded semicircular end-caps matching SVG `stroke-linecap="round"`
                for cap_deg in [start_deg, start_deg + sweep_deg * end_frac] {
                    let rad = cap_deg.to_radians();
                    let cap_x = cx + r * rad.cos();
                    let cap_y = cy + r * rad.sin();
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(px(cap_x - cap_r), px(cap_y - cap_r)),
                                size(px(stroke_w), px(stroke_w)),
                            ),
                            color,
                        )
                        .corner_radii(px(cap_r)),
                    );
                }
            };

            paint_arc(window, 1.0, track_color);
            if !muted && pct > 0.5 {
                paint_arc(window, pct / 100.0, active_color);
            }
        },
    )
    .w(px(60.0))
    .h(px(60.0));

    div()
        .relative()
        .w(px(60.0))
        .h(px(60.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(arc)
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(FONT_CAPTION))
                .font_family(FONT_MONO)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if muted {
                    pal.text_muted
                } else {
                    pal.text_primary
                })
                .child(if muted {
                    "—".to_string()
                } else {
                    format!("{display_percent}%")
                }),
        )
        .into_any_element()
}
