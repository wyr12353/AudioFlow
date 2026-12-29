mod animated_input;
mod artwork;
mod controls;
mod graphs;

pub use animated_input::*;
pub use artwork::*;
pub use controls::*;
pub use graphs::*;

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
}

/// Clears any lingering switch drag state if a switch unmounted mid-drag (e.g. via Escape).
pub fn clear_stale_switch_drag(cx: &App) {
    if !cx.has_active_drag() {
        ACTIVE_SWITCH_DRAG.with(|slot| {
            slot.borrow_mut().take();
        });
    }
}

use audioflow_core::biquad::{compute_combined_curve_at, freq_to_norm_x, sample_freqs};
use audioflow_core::model::{
    extra_control_label_key, AudioFormat, DacFilter, DacWorkMode, DeviceArtworkKind,
    ExtraControlOption, ExtraControlSpec, FilterType, GainMode, HardwareState, PeqBand,
    SceneProfile, SoftEqDeviceStatus, SoftEqInstallProgress, UnifiedDevice,
};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::anim::{lerp_f32, lerp_hsla, AnimState, SpringPreset};
use crate::backdrop_blur;
use crate::i18n::{t, t_fmt};
use crate::theme::{
    contrast_on_color, AppPalette, CONTROL_HEIGHT, FONT_CAPTION, FONT_MICRO, FONT_MONO, FONT_NANO,
    FONT_SUB, LINE_CAPTION, RADIUS_CARD, RADIUS_CHECK, RADIUS_CONTROL, RADIUS_INNER, RADIUS_MINI,
    RADIUS_PILL, RADIUS_POPOVER, SPACE_4, SPACE_5,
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

struct FrostedTooltipView {
    text: SharedString,
    dark: bool,
}

impl Render for FrostedTooltipView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let pal = crate::theme::AppPalette::resolve_with_accent(
            if self.dark { "dark" } else { "light" },
            "none",
            "blue",
            false,
        );
        div().child(
            frosted_surface_box(&pal, RADIUS_CONTROL, pal.popover_bg, pal.border_strong)
                .px(px(10.0))
                .py(px(6.0))
                .max_w(px(300.0))
                .text_size(px(FONT_CAPTION))
                .line_height(px(LINE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_primary)
                .child(self.text.clone()),
        )
    }
}

/// Unified GPU-blurred frosted tooltip matching popovers and modals across all views.
pub fn text_tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let tip: SharedString = text.into();
    move |_, cx| {
        let dark = gpui_kit::component::theme::Theme::global(cx).mode
            == gpui_kit::component::theme::ThemeMode::Dark;
        cx.new(|_| FrostedTooltipView {
            text: tip.clone(),
            dark,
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
        let key = match mode {
            DacWorkMode::ClassAB => &labels.ab_key,
            DacWorkMode::ClassH => &labels.h_key,
        };
        if !key.is_empty() {
            return t(lang, key).to_string();
        }
    }
    match mode {
        DacWorkMode::ClassAB => "Class AB".into(),
        DacWorkMode::ClassH => "Class H".into(),
    }
}

/// Resolve an extra control's display label in the active UI locale.
pub fn format_extra_control_label(spec: &ExtraControlSpec, lang: &str) -> SharedString {
    let key = if spec.label_key.is_empty() {
        extra_control_label_key(&spec.key)
    } else {
        spec.label_key.clone()
    };
    t(lang, &key)
}

/// Resolve an option / PEQ slot label in the active UI locale (supporting `{n}` templates).
pub fn format_control_option_label(o: &ExtraControlOption, lang: &str) -> SharedString {
    if let Some(key) = o.label_key.as_deref().filter(|k| !k.is_empty()) {
        let resolved = match o.label_num {
            Some(n) => {
                let num = n.to_string();
                t_fmt(lang, key, &[("{n}", num.as_str())])
            }
            None => t(lang, key).to_string(),
        };
        // `t` returns the raw key on a locale miss: prefer the literal fallback then.
        if resolved != key {
            return SharedString::from(resolved);
        }
    }
    SharedString::from(o.label.clone())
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

/// Two-layer elevation shadow for primary dashboard cards.
fn subtle_card_shadows(pal: &AppPalette) -> Vec<BoxShadow> {
    if pal.dark {
        vec![
            BoxShadow::new(px(0.0), px(8.0), rgba(0x00000066).into())
                .blur_radius(px(24.0))
                .spread_radius(px(-3.0)),
            BoxShadow::new(px(0.0), px(2.0), rgba(0x00000042).into()).blur_radius(px(6.0)),
        ]
    } else {
        vec![
            BoxShadow::new(px(0.0), px(8.0), rgba(0x0f172a29).into())
                .blur_radius(px(24.0))
                .spread_radius(px(-3.0)),
            BoxShadow::new(px(0.0), px(2.0), rgba(0x0f172a1a).into()).blur_radius(px(6.0)),
        ]
    }
}

/// Standard 18px borderless elevated dashboard card.
pub fn card_box(pal: &AppPalette) -> Div {
    div()
        .bg(pal.bg_surface)
        .rounded(px(RADIUS_CARD))
        .px(px(SPACE_5))
        .py(px(SPACE_4))
        .shadow(subtle_card_shadows(pal))
}

/// Elevated settings card surface matching primary dashboard cards.
pub fn card_box_plain(pal: &AppPalette) -> Div {
    card_box(pal)
}

fn image_library_tile_frame(
    id: impl Into<ElementId>,
    w: f32,
    h: f32,
    is_active: bool,
    pal: &AppPalette,
) -> Stateful<Div> {
    let active_ring = pal.accent;
    let idle_border = pal.border_subtle;
    let hover_border = pal.border_strong;
    div()
        .id(id)
        .cursor_pointer()
        .relative()
        .w(px(w))
        .h(px(h))
        .rounded(px(RADIUS_INNER))
        .overflow_hidden()
        .bg(pal.bg_elevated)
        .border_2()
        .border_color(if is_active { active_ring } else { idle_border })
        .hover(move |st| {
            if is_active {
                st
            } else {
                st.border_color(hover_border)
            }
        })
}

fn image_library_active_badge(pal: &AppPalette) -> Div {
    div()
        .absolute()
        .top(px(6.0))
        .left(px(6.0))
        .w(px(20.0))
        .h(px(20.0))
        .rounded(px(RADIUS_PILL))
        .bg(pal.accent)
        .flex()
        .items_center()
        .justify_center()
        .child(lucide_icon(IconName::Check, 11.5, pal.accent_contrast))
}

/// Shared "Default artwork / backdrop" tile used by Settings -> Appearance and the
/// Home Photo Picker modal so both surfaces stay visually identical.
pub fn image_library_default_tile(
    id: impl Into<ElementId>,
    w: f32,
    h: f32,
    is_active: bool,
    label: SharedString,
    pal: &AppPalette,
) -> Stateful<Div> {
    image_library_tile_frame(id, w, h, is_active, pal)
        .child(
            div()
                .size_full()
                .pb(px(18.0))
                .flex()
                .items_center()
                .justify_center()
                .child(lucide_icon(
                    IconName::Sparkles,
                    20.0,
                    if is_active {
                        pal.accent
                    } else {
                        pal.text_muted
                    },
                )),
        )
        .when(is_active, |el| el.child(image_library_active_badge(pal)))
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .px(px(8.0))
                .py(px(4.0))
                .rounded_b(px(RADIUS_CONTROL))
                .bg(if pal.dark {
                    Hsla::from(rgba(0x0b0e14a6))
                } else {
                    Hsla::from(rgba(0x0f172a12))
                })
                .text_size(px(FONT_MICRO))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if pal.dark {
                    rgb(0xf2f4f8).into()
                } else {
                    pal.text_primary
                })
                .min_w(px(0.0))
                .truncate()
                .child(label),
        )
}

/// Shared uploaded photo thumbnail tile used by Settings -> Appearance and the
/// Home Photo Picker modal. Locks `img` to the exact inner box (`w - 4, h - 4`)
/// and sets explicit `aspect_ratio(inner_w / inner_h)` so GPUI's `Img` element
/// does not inject the photo's intrinsic aspect ratio (which Taffy's
/// `compute_leaf_layout` uses to expand `height = max(h, w / ratio)` past the
/// bottom rounded corners).
pub fn image_library_photo_tile(
    id: impl Into<ElementId>,
    w: f32,
    h: f32,
    img_path: std::path::PathBuf,
    caption: impl Into<SharedString>,
    is_active: bool,
    pal: &AppPalette,
) -> Stateful<Div> {
    let inner_w = (w - 4.0).max(1.0);
    let inner_h = (h - 4.0).max(1.0);
    let media: AnyElement =
        if let Some(thumb) = crate::backdrop_blur::thumbnail_render_image(&img_path) {
            img(thumb)
                .w(px(inner_w))
                .h(px(inner_h))
                .aspect_ratio(inner_w / inner_h)
                .rounded(px(RADIUS_CONTROL))
                .object_fit(ObjectFit::Cover)
                .into_any_element()
        } else {
            div()
                .w(px(inner_w))
                .h(px(inner_h))
                .rounded(px(RADIUS_CONTROL))
                .bg(pal.bg_canvas)
                .into_any_element()
        };
    image_library_tile_frame(id, w, h, is_active, pal)
        .child(media)
        .when(is_active, |el| el.child(image_library_active_badge(pal)))
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .px(px(8.0))
                .py(px(4.0))
                .rounded_b(px(RADIUS_CONTROL))
                .bg(rgba(0x0b0e14b0))
                .text_size(px(FONT_MICRO))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(0xffffff))
                .min_w(px(0.0))
                .truncate()
                .child(caption.into()),
        )
}

fn paint_blurred_backdrop_slice(
    window: &mut Window,
    target_bounds: Bounds<Pixels>,
    bg_bounds: Bounds<Pixels>,
    radii: Corners<Pixels>,
    blurred: &Arc<RenderImage>,
) {
    if bg_bounds.size.width <= Pixels::ZERO || bg_bounds.size.height <= Pixels::ZERO {
        return;
    }
    // Always clip strictly to `bg_bounds` (never out into `padded_image_bounds`'s
    // `TEXTURE_PAD` apron): when a lower card straddles `bg_bounds.bottom()`,
    // letting `paint_image` extend to the raw atlas tile edge causes GPU bilinear
    // sampling to bleed into empty transparent-black atlas texels, producing a
    // soft dark horizontal band across the card.
    let clip_bounds = target_bounds.intersect(&bg_bounds);
    let min_span = radii.top_left.max(radii.bottom_left);
    if clip_bounds.size.width <= min_span || clip_bounds.size.height <= min_span {
        return;
    }
    let tol = px(0.5);
    let touches_top = clip_bounds.origin.y <= target_bounds.origin.y + tol;
    let touches_bottom = clip_bounds.bottom() >= target_bounds.bottom() - tol;
    let touches_left = clip_bounds.origin.x <= target_bounds.origin.x + tol;
    let touches_right = clip_bounds.right() >= target_bounds.right() - tol;
    let clip_radii = Corners {
        top_left: if touches_top && touches_left {
            radii.top_left
        } else {
            px(0.0)
        },
        top_right: if touches_top && touches_right {
            radii.top_right
        } else {
            px(0.0)
        },
        bottom_right: if touches_bottom && touches_right {
            radii.bottom_right
        } else {
            px(0.0)
        },
        bottom_left: if touches_bottom && touches_left {
            radii.bottom_left
        } else {
            px(0.0)
        },
    };
    let img_bounds = backdrop_blur::padded_image_bounds(bg_bounds, blurred);
    let _ = window.paint_image(
        clip_bounds,
        img_bounds,
        clip_radii,
        blurred.clone(),
        0,
        false,
    );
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
                let inner_r = px(RADIUS_CARD);
                let radii = Corners::all(inner_r);
                let bg_bounds = backdrop_bounds.get();
                if let Some(fallback) = texture_bottom {
                    window.paint_quad(fill(card_bounds, fallback).corner_radii(radii));
                }
                paint_blurred_backdrop_slice(window, card_bounds, bg_bounds, radii, &blurred);
                window.paint_quad(fill(card_bounds, glaze).corner_radii(inner_r));
            },
        )
        .size_full();

        div()
            .relative()
            .rounded(px(RADIUS_CARD))
            .shadow(subtle_card_shadows(pal))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(RADIUS_CARD))
                    .overflow_hidden()
                    .child(bg_layer),
            )
    } else {
        div()
            .bg(glaze)
            .rounded(px(RADIUS_CARD))
            .shadow(subtle_card_shadows(pal))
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
        .shadow(subtle_card_shadows(pal))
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
    closing: bool,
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
                    .on_mouse_down(MouseButton::Right, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_scroll(|_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(content)
                    .when(closing, |el| {
                        el.child(
                            div()
                                .absolute()
                                .inset_0()
                                .occlude()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_mouse_down(MouseButton::Right, |_, _, cx| {
                                    cx.stop_propagation();
                                }),
                        )
                    }),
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
        let texture_bottom = backdrop_blur::opaque_image_bottom_color(&blurred);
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
                            let radii =
                                Corners::all(px(radius)).clamp_radii_for_quad_size(bounds.size);
                            let bg_bounds = bounds_slot.get();
                            if let Some(fallback) = texture_bottom {
                                window.paint_quad(fill(bounds, fallback).corner_radii(radii));
                            }
                            paint_blurred_backdrop_slice(
                                window, bounds, bg_bounds, radii, &blurred,
                            );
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

fn frosted_pill_frame(bg: Hsla, fg: Hsla, pal: &AppPalette, backdrop: Option<BlurBackdrop>) -> Div {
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
        if bg.a > 0.001 {
            frame = frame.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(RADIUS_PILL))
                    .bg(bg.opacity((bg.a * 0.65).clamp(0.0, 0.28))),
            );
        }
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
        .child(div().min_w(px(0.0)).truncate().child(text))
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

/// Shared button frame used by every standard action button (with optional disabled state).
pub fn action_btn_frame_opts(
    id: impl Into<ElementId>,
    primary: bool,
    disabled: bool,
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
        .h(px(CONTROL_HEIGHT))
        .px(px(14.0))
        .flex_shrink_0()
        .rounded(px(RADIUS_CONTROL))
        .bg(bg)
        .when(!disabled, |el| {
            el.cursor_pointer()
                .hover(move |s| s.bg(hover_bg).border_color(border_hover))
                .active(move |s| s.bg(active_bg))
        })
        .when(disabled, |el| el.cursor_default().opacity(0.45))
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

/// Shared button frame used by every standard action button.
pub fn action_btn_frame(
    id: impl Into<ElementId>,
    primary: bool,
    pal: &AppPalette,
) -> Stateful<Div> {
    action_btn_frame_opts(id, primary, false, pal)
}

/// Standard `.btn.btn-sm` (height 36px, padding 0 14px, radius 10px, font-size 14px).
pub fn action_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
    pal: &AppPalette,
) -> Stateful<Div> {
    action_btn_frame_opts(id, primary, false, pal).child(label.into())
}

/// Standard action button with explicit disabled flag (suppresses hover/active & pointer cursor).
pub fn action_btn_opts(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
    disabled: bool,
    pal: &AppPalette,
) -> Stateful<Div> {
    action_btn_frame_opts(id, primary, disabled, pal).child(label.into())
}

/// Standard action button with a leading 14px icon.
pub fn action_btn_with_icon(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
    primary: bool,
    pal: &AppPalette,
) -> Stateful<Div> {
    action_btn_with_icon_opts(id, icon, label, primary, false, pal)
}

/// Standard action button with a leading 14px icon and explicit disabled flag.
pub fn action_btn_with_icon_opts(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
    primary: bool,
    disabled: bool,
    pal: &AppPalette,
) -> Stateful<Div> {
    let fg = if primary {
        pal.accent_contrast
    } else {
        pal.text_primary
    };
    action_btn_frame_opts(id, primary, disabled, pal)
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

/// GPU-painted 7px pill progress bar supporting smooth subpixel fill,
/// indeterminate gliding capsule, and subtle traveling highlight sheen.
pub fn update_progress_bar(
    percent: f32,
    indeterminate: bool,
    shimmer_phase: f32,
    color: Hsla,
    track: Hsla,
    sheen_color: Hsla,
) -> AnyElement {
    let p = percent.clamp(0.0, 1.0);
    let phase = shimmer_phase.rem_euclid(1.0);
    canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let ox = f32::from(bounds.origin.x);
            let oy = f32::from(bounds.origin.y);
            let w = f32::from(bounds.size.width).max(1.0);
            let h = f32::from(bounds.size.height).max(1.0);
            let r = px(h * 0.5);

            // Track
            window.paint_quad(fill(bounds, track).corner_radii(r));

            if indeterminate {
                let seg_w = (w * 0.30).clamp(36.0, 140.0);
                let travel = w + seg_w;
                let sx = ox - seg_w + travel * phase;
                let left = sx.max(ox);
                let right = (sx + seg_w).min(ox + w);
                if right > left + 1.0 {
                    let seg = Bounds::new(point(px(left), px(oy)), size(px(right - left), px(h)));
                    window.paint_quad(fill(seg, color).corner_radii(r));
                }
                return;
            }

            if p <= 0.001 {
                return;
            }
            let fill_w = (w * p).max(h).min(w);
            let fill_bounds = Bounds::new(point(px(ox), px(oy)), size(px(fill_w), px(h)));
            window.paint_quad(fill(fill_bounds, color).corner_radii(r));

            if p < 0.999 && fill_w > 24.0 && sheen_color.a > 0.005 {
                let sheen_w = (fill_w * 0.34).clamp(18.0, 72.0);
                let sx = ox - sheen_w + (fill_w + sheen_w) * phase;
                let left = sx.max(ox);
                let right = (sx + sheen_w).min(ox + fill_w);
                if right > left + 2.0 {
                    let sheen_bounds =
                        Bounds::new(point(px(left), px(oy)), size(px(right - left), px(h)));
                    window.paint_quad(fill(sheen_bounds, sheen_color).corner_radii(r));
                }
            }
        },
    )
    .w_full()
    .h(px(7.0))
    .into_any_element()
}

pub fn format_bytes_human(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_speed_human(bytes_per_sec: f64) -> String {
    if !bytes_per_sec.is_finite() || bytes_per_sec < 1024.0 {
        return String::new();
    }
    const MB: f64 = 1024.0 * 1024.0;
    if bytes_per_sec >= MB {
        format!("{:.1} MB/s", bytes_per_sec / MB)
    } else {
        format!("{:.0} KB/s", bytes_per_sec / 1024.0)
    }
}

/// Visual state for a single node in [`update_stepper_row`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateStepState {
    Pending,
    Active,
    Done,
    Failed,
}

/// Shared 3-step horizontal progress indicator used by both the Settings -> Updates
/// progress card and the custom-drawn self-update installer window.
pub fn update_stepper_row(steps: &[(SharedString, UpdateStepState)], pal: &AppPalette) -> Div {
    let mut row = div().w_full().flex().items_center().gap(px(8.0));
    for (idx, (label, state)) in steps.iter().enumerate() {
        let (dot_bg, dot_border, text_col) = match state {
            UpdateStepState::Done => (pal.ok, pal.ok, pal.text_primary),
            UpdateStepState::Active => (pal.accent_soft, pal.accent, pal.text_primary),
            UpdateStepState::Failed => (pal.danger_soft, pal.danger, pal.danger),
            UpdateStepState::Pending => (pal.bg_elevated, pal.border_subtle, pal.text_muted),
        };
        let mut dot = div()
            .w(px(16.0))
            .h(px(16.0))
            .flex_shrink_0()
            .rounded(px(RADIUS_PILL))
            .bg(dot_bg)
            .border_1()
            .border_color(dot_border)
            .flex()
            .items_center()
            .justify_center();
        match state {
            UpdateStepState::Done => {
                dot = dot.child(lucide_icon(
                    IconName::Check,
                    10.0,
                    contrast_on_color(pal.ok),
                ));
            }
            UpdateStepState::Active => {
                dot = dot.child(
                    div()
                        .w(px(6.0))
                        .h(px(6.0))
                        .rounded(px(RADIUS_PILL))
                        .bg(pal.accent),
                );
            }
            UpdateStepState::Failed => {
                dot = dot.child(lucide_icon(IconName::X, 10.0, pal.danger));
            }
            UpdateStepState::Pending => {}
        }

        row = row.child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(dot)
                .child(
                    div()
                        .text_size(px(FONT_MICRO))
                        .font_weight(if matches!(state, UpdateStepState::Active) {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(text_col)
                        .whitespace_nowrap()
                        .child(label.clone()),
                ),
        );

        if idx + 1 < steps.len() {
            let line_col = if matches!(state, UpdateStepState::Done) {
                pal.ok.opacity(0.45)
            } else {
                pal.border_subtle
            };
            row = row.child(
                div()
                    .flex_1()
                    .min_w(px(12.0))
                    .h(px(1.5))
                    .rounded(px(RADIUS_PILL))
                    .bg(line_col),
            );
        }
    }
    row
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
    glass_btn_opts(id, icon, label, trailing_chevron, false, pal, backdrop)
}

pub fn glass_btn_opts(
    id: impl Into<ElementId>,
    icon: Option<IconName>,
    label: impl Into<SharedString>,
    trailing_chevron: bool,
    active_border: bool,
    pal: &AppPalette,
    backdrop: Option<BlurBackdrop>,
) -> Stateful<Div> {
    let hover_bg = pal.glass_btn_hover;
    let active_bg = pal.subtle_active_bg();
    let border = if active_border {
        pal.accent
    } else {
        pal.glass_btn_border
    };
    let hover_border = if active_border {
        pal.accent
    } else {
        pal.border_strong
    };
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
    glass_pill_btn_opts(id, false, pal, backdrop)
}

pub fn glass_pill_btn_opts(
    id: impl Into<ElementId>,
    disabled: bool,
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
        .relative()
        .flex_shrink_0()
        .rounded(px(RADIUS_PILL))
        .when(!disabled, |el| el.cursor_pointer())
        .when(disabled, |el| el.cursor_default().opacity(0.5))
        .when(!has_underlay, |el| {
            el.bg(pal.glass_btn_bg)
                .border_1()
                .border_color(pal.glass_btn_border)
                .when(!disabled, |el| {
                    el.hover(move |s| s.bg(hover_bg).border_color(hover_border))
                        .active(move |s| s.bg(active_bg))
                })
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
                .when(!disabled, |el| {
                    el.hover(move |s| s.bg(hover_bg).border_color(hover_border))
                        .active(move |s| s.bg(active_bg))
                }),
        );
    }
    button
}

pub fn danger_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    pal: &AppPalette,
) -> Stateful<Div> {
    danger_btn_opts(id, label, false, pal)
}

pub fn danger_btn_opts(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    disabled: bool,
    pal: &AppPalette,
) -> Stateful<Div> {
    let danger = pal.danger;
    let hover_fg = contrast_on_color(danger);
    let active_bg = danger.opacity(0.84);
    div()
        .id(id)
        .h(px(CONTROL_HEIGHT))
        .px(px(14.0))
        .flex_shrink_0()
        .rounded(px(RADIUS_CONTROL))
        .bg(pal.danger_soft)
        .when(!disabled, |el| {
            el.cursor_pointer()
                .hover(move |s| s.bg(danger).text_color(hover_fg))
                .active(move |s| s.bg(active_bg).text_color(hover_fg))
        })
        .when(disabled, |el| el.cursor_default().opacity(0.45))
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
