mod cards;
mod popovers;

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use crate::smooth_scroll::{SmoothScrollController, SmoothScrollableElement};
use audioflow_core::model::{DacFilter, ExtraControlKind, HardwareControlsPatch, UnifiedDevice};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::app::{ActiveModal, ActivePage, AudioFlowApp, PopoverSlot};
use crate::backdrop_blur;
use crate::i18n::t;
use crate::theme::{
    AppPalette, CONTROL_HEIGHT, FONT_CAPTION, FONT_CARD_TITLE, FONT_HERO, FONT_MICRO, FONT_MONO,
    FONT_SECTION, FONT_SUB, LINE_CAPTION, LINE_HERO, RADIUS_CARD, RADIUS_CONTROL, RADIUS_INNER,
    RADIUS_MINI,
};
use crate::views::dashboard_controls::{
    build_amp_control_items, build_balance_slider, build_dac_filter_segmented,
    build_mic_gain_slider, build_peq_preview_surface, format_balance_label, format_mic_gain_label,
    render_empty_device_state, render_photo_action_buttons,
};
use crate::views::widgets::{
    action_btn, action_btn_opts, action_btn_with_icon_opts, anchored_popover_shell,
    animated_pill_segmented, animated_toggle_switch, animated_toggle_switch_visual, card_box,
    danger_btn, danger_btn_opts, device_vector_artwork_canvas, format_audio_format,
    format_control_option_label, format_dac_filter_desc, format_gain_mode, format_profile_summary,
    frosted_pill, frosted_pill_with_icon, frosted_surface_box, glass_btn, glass_btn_opts,
    glass_pill_btn_opts,
    immersive_backdrop_canvas, immersive_glass_box_blurred, interactive_slider,
    interactive_slider_full, interactive_slider_opts, lucide_icon, pill, soft_eq_status_badge,
    text_tooltip,
};

pub use cards::{
    render_extra_controls_immersive, render_hw_read_failed_card, render_luna_guide_card,
    render_soft_dsp_extras_card, render_soft_eq_card,
};
pub use popovers::{
    preset_trigger_display, render_format_popover_floating, render_profiles_popover_floating,
    GlassBackdrop,
};

pub fn device_scheme_badge(dev: &UnifiedDevice) -> Option<String> {
    let caps = dev.capabilities.as_ref()?;
    if caps.is_software_eq {
        return None;
    }
    if let Some(scheme) = &caps.scheme_label {
        if !scheme.is_empty() {
            return Some(scheme.clone());
        }
    }
    Some(caps.driver_name.clone())
}

pub fn device_meta_line(
    app: &AudioFlowApp,
    dev: &UnifiedDevice,
    sep: &str,
    fw_prefix: &str,
) -> String {
    let mut parts = Vec::new();
    if let (Some(v), Some(p)) = (dev.vid, dev.pid) {
        if sep == " / " {
            parts.push(format!("VID:{v:04X} · PID:{p:04X}"));
        } else {
            parts.push(format!("VID:{v:04X}"));
            parts.push(format!("PID:{p:04X}"));
        }
    } else if let Some(v) = dev.vid {
        parts.push(format!("VID:{v:04X}"));
    }
    let hw_state = if app.selected_endpoint_id.as_deref() == Some(dev.endpoint_id.as_str()) {
        app.draft_hw.as_ref().or(dev.hardware.as_ref())
    } else {
        dev.hardware.as_ref()
    };
    if let Some(fw) = hw_state.and_then(|h| h.firmware_version.as_ref()) {
        if !fw.is_empty() {
            parts.push(format!("{fw_prefix}{fw}"));
        }
    }
    if let Some(m) = &dev.manufacturer {
        if !m.is_empty() {
            parts.push(m.clone());
        }
    }
    parts.join(sep)
}

fn cover_photo_geometry(
    bounds_w: f32,
    bounds_h: f32,
    image_w: f32,
    image_h: f32,
    focal_y: f32,
) -> (f32, f32, f32, f32) {
    let image_w = image_w.max(1.0);
    let image_h = image_h.max(1.0);
    let scale = (bounds_w / image_w).max(bounds_h / image_h);
    let paint_w = image_w * scale;
    let paint_h = image_h * scale;
    (
        paint_w,
        paint_h,
        (bounds_w - paint_w) * 0.5,
        (bounds_h - paint_h) * focal_y,
    )
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct ImmersiveLayout {
    hero_height: f32,
    photo_layer_height: f32,
    backdrop_height: f32,
    body_overlap: f32,
}

fn immersive_layout_for_viewport(viewport_height: f32) -> ImmersiveLayout {
    // Give the hero artwork and custom photos expansive showcase height before
    // the card stack begins, while keeping the top utility bar visible.
    let hero_height = (viewport_height * 0.68).clamp(350.0, 740.0);
    let photo_layer_height = hero_height + 168.0;
    let ratio =
        backdrop_blur::IMMERSIVE_PHOTO_LAYER_HEIGHT / backdrop_blur::IMMERSIVE_BACKDROP_HEIGHT;
    ImmersiveLayout {
        hero_height,
        photo_layer_height,
        backdrop_height: photo_layer_height / ratio,
        body_overlap: (hero_height * 0.035).clamp(10.0, 22.0),
    }
}

/// Computes the sticky header's Y offset inside the hero container:
/// tracks `scrolled_px` down through the hero, then stops cleanly above
/// the card stack without ever floating over card content.
fn sticky_header_offset_y(scrolled_px: f32, card_top: f32, header_h: f32) -> f32 {
    if !scrolled_px.is_finite() || scrolled_px <= 0.0 {
        return 0.0;
    }
    let max_y = (card_top - header_h - 14.0).max(0.0);
    scrolled_px.clamp(0.0, max_y)
}

fn immersive_photo_canvas(path: &Path, cx: &App) -> AnyElement {
    let photo = backdrop_blur::photo_render_image(path, cx);
    canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let Some(photo) = photo.as_ref() else {
                return;
            };
            let image_size = photo.size(0);
            let image_w = image_size.width.0.max(1) as f32;
            let image_h = image_size.height.0.max(1) as f32;
            let bounds_w = f32::from(bounds.size.width).max(1.0);
            let bounds_h = f32::from(bounds.size.height).max(1.0);
            let (paint_w, paint_h, offset_x, offset_y) = cover_photo_geometry(
                bounds_w,
                bounds_h,
                image_w,
                image_h,
                backdrop_blur::IMMERSIVE_PHOTO_FOCAL_Y,
            );
            let image_bounds = Bounds::new(
                point(
                    px(f32::from(bounds.origin.x) + offset_x),
                    px(f32::from(bounds.origin.y) + offset_y),
                ),
                size(px(paint_w), px(paint_h)),
            );
            let _ = window.paint_image(
                bounds,
                image_bounds,
                Corners::default(),
                photo.clone(),
                0,
                false,
            );
        },
    )
    .size_full()
    .into_any_element()
}

/// Hero backdrop + device artwork layer. Rendered without `.cached()` so the
/// worker-decoded custom photo appears immediately on completion and the shared
/// `hero_backdrop_bounds` sampling slot stays up to date on every frame.
pub struct HeroBackdropView {
    parent: WeakEntity<AudioFlowApp>,
    _subscription: Subscription,
    last_signature: std::cell::Cell<Option<u64>>,
}

fn hero_backdrop_signature(app: &AudioFlowApp) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    app.palette().dark.hash(&mut hasher);
    app.settings.accent_color.hash(&mut hasher);
    app.sidebar_collapsed.hash(&mut hasher);
    backdrop_blur::photo_preload_generation().hash(&mut hasher);
    app.active_device_image_path().hash(&mut hasher);
    app.active_device()
        .map(|device| device.art_kind)
        .unwrap_or_default()
        .hash(&mut hasher);
    hasher.finish()
}

impl HeroBackdropView {
    pub fn new(parent: Entity<AudioFlowApp>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&parent, |this: &mut Self, parent, cx| {
            let next = hero_backdrop_signature(parent.read(cx));
            let previous = this.last_signature.replace(Some(next));
            if previous.is_some_and(|previous| previous != next) {
                cx.notify();
            }
        });
        Self {
            parent: parent.downgrade(),
            _subscription: subscription,
            last_signature: std::cell::Cell::new(None),
        }
    }
}

impl Render for HeroBackdropView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(parent) = self.parent.upgrade() else {
            return div().size_full().into_any_element();
        };
        let (pal, active_img, art_kind, bounds_slot, sidebar_collapsed) = {
            let app = parent.read(cx);
            self.last_signature.set(Some(hero_backdrop_signature(app)));
            (
                app.palette(),
                app.active_device_image_path(),
                app.active_device()
                    .map(|dev| dev.art_kind)
                    .unwrap_or_default(),
                Rc::clone(&app.hero_backdrop_bounds),
                app.sidebar_collapsed,
            )
        };
        let viewport = window.viewport_size();
        let viewport_w = f32::from(viewport.width);
        let workspace_w = (viewport_w
            - crate::views::sidebar::target_sidebar_width(sidebar_collapsed, viewport_w))
        .max(320.0);
        let compact_width = workspace_w < 780.0;
        let layout = immersive_layout_for_viewport(f32::from(viewport.height));
        let photo_aspect = workspace_w.max(1.0) / layout.photo_layer_height.max(1.0);
        let backdrop_tex =
            backdrop_blur::immersive_textures(pal.dark, active_img.as_deref(), photo_aspect, cx);
        let sharp_backdrop = backdrop_tex.as_ref().map(|t| t.sharp.clone());

        let hero_visual = if let Some(img_path) = &active_img {
            div()
                .relative()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(immersive_photo_canvas(img_path, cx))
                .into_any_element()
        } else {
            let art_w = (workspace_w * 0.50).clamp(220.0, 440.0);
            let art_h = (art_w * 0.5).min((layout.hero_height - 130.0).max(110.0));
            let art_w = art_h * 2.0;
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .pl(px(if compact_width { 16.0 } else { 72.0 }))
                .pt(px(if layout.hero_height < 340.0 {
                    48.0
                } else {
                    20.0
                }))
                .pb(px(if layout.hero_height < 340.0 {
                    92.0
                } else if compact_width {
                    118.0
                } else {
                    136.0
                }))
                .child(device_vector_artwork_canvas(art_kind, &pal, art_w, art_h))
                .into_any_element()
        };

        let photo_fade_overlay = active_img.as_ref().map(|_| {
            let canvas_bg = pal.workspace_bg;
            // Start the bottom dissolve right at the top of the card stack so
            // the visible hero photo above the cards is never washed out.
            let card_top = layout.hero_height - layout.body_overlap;
            let fade_start = (card_top / layout.backdrop_height)
                .clamp(0.40, backdrop_blur::IMMERSIVE_PHOTO_FADE_END - 0.08);
            div()
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .right(px(0.0))
                .h(px(layout.backdrop_height))
                .bg(linear_gradient(
                    180.0,
                    linear_color_stop(canvas_bg.opacity(0.0), fade_start),
                    linear_color_stop(canvas_bg, backdrop_blur::IMMERSIVE_PHOTO_FADE_END),
                ))
        });

        div()
            .relative()
            .size_full()
            .child(immersive_backdrop_canvas(
                &pal,
                sharp_backdrop,
                Some(bounds_slot),
            ))
            .child(
                div()
                    .absolute()
                    .top(px(0.0))
                    .left(px(0.0))
                    .right(px(0.0))
                    .h(px(layout.photo_layer_height))
                    .child(hero_visual),
            )
            .when_some(photo_fade_overlay, |el, fade| el.child(fade))
            .into_any_element()
    }
}

pub fn render(
    app: &AudioFlowApp,
    pal: &AppPalette,
    window: &mut Window,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let lang = app.lang();
    let Some(dev) = app.active_device().cloned() else {
        return render_empty_device_state("empty-refresh", app.busy, lang, pal, cx);
    };

    let viewport = window.viewport_size();
    let viewport_w = f32::from(viewport.width);
    let workspace_w = (viewport_w
        - crate::views::sidebar::target_sidebar_width(app.sidebar_collapsed, viewport_w))
    .max(320.0);
    let compact_width = workspace_w < 780.0;
    let narrow_grid = workspace_w < 660.0;
    let side_padding = if compact_width { 16.0 } else { 24.0 };
    let layout = immersive_layout_for_viewport(f32::from(viewport.height));
    let ep_id = dev.endpoint_id.clone();
    let is_hw = dev.is_hardware_dac();
    let is_soft = dev.is_software_eq();
    let display_name = app.device_display_name(&dev);

    // 1. Full-bleed Atmospheric Hero (opaque internal atmosphere inside solid workspace)
    let active_img = app.active_device_image_path();
    let photo_aspect = workspace_w.max(1.0) / layout.photo_layer_height.max(1.0);
    let backdrop_tex =
        backdrop_blur::immersive_textures(pal.dark, active_img.as_deref(), photo_aspect, cx);
    let blur_tracks_photo = backdrop_tex.as_ref().is_some_and(|t| t.is_custom_photo);
    let blurred_backdrop = if blur_tracks_photo {
        backdrop_tex.as_ref().map(|t| t.blurred.clone())
    } else {
        None
    };
    let backdrop_bounds = Rc::clone(&app.hero_backdrop_bounds);
    // Pills and glass chips over the hero use real-time GPU backdrop blur
    // (`paint_backdrop_blur`, radius 20px) with `blurred: None` so they blur the
    // sharp photo actually behind them instead of sampling a heavily pre-blurred
    // 128x80 texture (or the unblurred fallback atmosphere).
    let pill_backdrop = Some(crate::views::widgets::BlurBackdrop {
        bounds: Rc::clone(&backdrop_bounds),
        blurred: None,
    });
    let show_title_backdrop = app.settings.dashboard_hero_title_backdrop;
    // When the whole title+badges block already sits on a real-time frosted plate,
    // render the inner badges as crisp translucent chips instead of nesting a second
    // GPU backdrop blur pass on top of the plate.
    let badge_backdrop = if show_title_backdrop {
        None
    } else {
        pill_backdrop.clone()
    };

    let mut badges = div().flex().flex_wrap().items_center().gap(px(8.0));
    if is_hw {
        if let Some(scheme) = device_scheme_badge(&dev) {
            badges = badges.child(frosted_pill_with_icon(
                IconName::Cpu,
                scheme,
                pal.accent_soft,
                pal.accent,
                pal,
                badge_backdrop.clone(),
            ));
        }
    } else if is_soft {
        let (label, bg, fg) = dev
            .soft_eq_status
            .as_ref()
            .map(|status| soft_eq_status_badge(lang, status, pal))
            .unwrap_or_else(|| {
                (
                    format!("{} · AudioFlow DSP", t(lang, "softEqBadge")).into(),
                    pal.soft_eq_soft,
                    pal.soft_eq,
                )
            });
        badges = badges.child(frosted_pill_with_icon(
            IconName::SlidersVertical,
            label,
            bg,
            fg,
            pal,
            badge_backdrop.clone(),
        ));
    } else {
        badges = badges.child(frosted_pill(
            t(lang, "systemAudio"),
            pal.badge_neutral_bg(),
            pal.text_secondary,
            pal,
            badge_backdrop.clone(),
        ));
    }

    if dev.is_default {
        badges = badges.child(frosted_pill_with_icon(
            IconName::Check,
            t(lang, "defaultDevice"),
            pal.ok_soft,
            pal.ok,
            pal,
            badge_backdrop.clone(),
        ));
    } else {
        let ep_def = ep_id.clone();
        let def_busy = app.default_device_saving;
        badges = badges.child(
            glass_pill_btn_opts("imm-set-default", def_busy, pal, badge_backdrop.clone())
                .h(px(26.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(5.0))
                .text_size(px(FONT_MICRO))
                .line_height(px(LINE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .text_color(pal.text_primary)
                .when(!def_busy, |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        this.set_default_device(ep_def.clone(), cx);
                    }))
                })
                .child(lucide_icon(IconName::Zap, 12.0, pal.text_secondary))
                .child(t(lang, "setAsDefault")),
        );
    }

    if app.hw_saving {
        badges = badges.child(frosted_pill(
            t(lang, "hwSaving"),
            pal.accent_soft,
            pal.accent,
            pal,
            badge_backdrop.clone(),
        ));
    }

    let (preset_trigger_icon, preset_trigger_label) = preset_trigger_display(app, &dev, lang);

    // Only run per-card clipped image blur when a custom photo sits behind the cards;
    // the default smooth Hero gradient already looks identical with single-quad glass_surface
    // and avoids 3 redundant full-width texture passes per scroll frame.

    let scroll_ctrl = window
        .use_keyed_state("immersive-scroll-ctrl", cx, |_, _| {
            SmoothScrollController::default()
        })
        .read(cx)
        .clone();
    let scrolled_y = scroll_ctrl.advance_and_read_y(window, cx);
    let left_h_cell = window
        .use_keyed_state("immersive-header-left-h", cx, |_, _| {
            Rc::new(Cell::new(96.0_f32))
        })
        .read(cx)
        .clone();
    let right_size_cell = window
        .use_keyed_state("immersive-header-right-sz", cx, |_, _| {
            Rc::new(Cell::new((280.0_f32, 60.0_f32)))
        })
        .read(cx)
        .clone();
    let (right_w, right_h) = right_size_cell.get();
    let card_top = layout.hero_height - layout.body_overlap;
    let left_sticky_y = sticky_header_offset_y(scrolled_y, card_top, left_h_cell.get());
    let right_sticky_y = sticky_header_offset_y(scrolled_y, card_top, right_h);
    let available_left_w = (workspace_w.min(1440.0) - side_padding * 2.0 - right_w - 16.0).max(80.0);
    let max_left_w = available_left_w.min(760.0);
    let presets_btn_max_w = (workspace_w * 0.30).clamp(108.0, 260.0);

    // Smoothly fade out bottom-right photo hover actions once scrolled so the
    // right preset buttons can glide all the way down cleanly above the cards.
    let photo_actions = render_photo_action_buttons(
        app,
        app.hero_media_hovered && scrolled_y <= 8.0,
        active_img.is_some(),
        "imm",
        side_padding,
        (layout.body_overlap + 18.0).clamp(34.0, 58.0),
        30.0,
        11.0,
        12.5,
        pill_backdrop.clone(),
        pal,
        cx,
    );

    let left_h_measure = Rc::clone(&left_h_cell);
    let title_el = div()
        .id("imm-device-title")
        .min_w(px(0.0))
        .max_w_full()
        .text_size(px(FONT_HERO))
        .line_height(px(LINE_HERO))
        .font_weight(FontWeight::BOLD)
        .text_color(pal.text_primary)
        .truncate()
        .when(display_name.chars().count() > 22, |el| {
            el.tooltip(text_tooltip(display_name.clone()))
        })
        .child(display_name);

    let sticky_title_shell = div()
        .absolute()
        .top(px(left_sticky_y))
        .left(px(side_padding))
        .when(!show_title_backdrop, |el| el.w(px(max_left_w)))
        .when(show_title_backdrop, |el| {
            el.max_w(px(max_left_w)).items_start()
        })
        .pt(px(24.0))
        .flex()
        .flex_col()
        .gap(px(9.0))
        .child(
            div().absolute().inset_0().child(
                canvas(
                    move |bounds, window, _| {
                        let h = f32::from(bounds.size.height);
                        if h > 1.0 && (h - left_h_measure.get()).abs() > 1.0 {
                            left_h_measure.set(h);
                            window.request_animation_frame_clean();
                        }
                    },
                    |_, _, _, _| {},
                )
                .size_full(),
            ),
        );
    let sticky_title_block = if show_title_backdrop {
        sticky_title_shell.child(
            frosted_surface_box(pal, RADIUS_CARD, pal.glass_btn_bg, pal.glass_btn_border)
                .min_w(px(0.0))
                .max_w_full()
                .px(px(16.0))
                .py(px(12.0))
                .flex()
                .flex_col()
                .gap(px(9.0))
                .child(title_el)
                .child(badges),
        )
    } else {
        sticky_title_shell.child(title_el).child(badges)
    };

    let right_sz_measure = Rc::clone(&right_size_cell);
    let sticky_preset_actions = div()
        .absolute()
        .top(px(right_sticky_y))
        .right(px(side_padding))
        .pt(px(24.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div().absolute().inset_0().child(
                canvas(
                    move |bounds, window, _| {
                        let w = f32::from(bounds.size.width);
                        let h = f32::from(bounds.size.height);
                        let (prev_w, prev_h) = right_sz_measure.get();
                        if w > 1.0 && h > 1.0 && ((w - prev_w).abs() > 1.0 || (h - prev_h).abs() > 1.0)
                        {
                            right_sz_measure.set((w, h));
                            window.request_animation_frame_clean();
                        }
                    },
                    |_, _, _, _| {},
                )
                .size_full(),
            ),
        )
        .child(
            div()
                .relative()
                .child(
                    glass_btn_opts(
                        "imm-presets-btn",
                        Some(preset_trigger_icon),
                        preset_trigger_label,
                        true,
                        app.profiles_menu_open,
                        pal,
                        pill_backdrop.clone(),
                    )
                    .max_w(px(presets_btn_max_w))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let opening = !this.profiles_menu_open;
                        this.close_all_popovers(cx);
                        this.profiles_menu_open = opening;
                        cx.notify();
                    })),
                )
                .when_some(
                    render_profiles_popover_floating(app, pal, true, CONTROL_HEIGHT, cx),
                    |el, pop| el.child(pop),
                ),
        )
        .child(
            glass_btn(
                "imm-save-preset-btn",
                Some(IconName::BookmarkPlus),
                t(lang, "newProfile"),
                false,
                pal,
                pill_backdrop.clone(),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.close_all_popovers(cx);
                this.open_profile_modal(None, window, cx);
            })),
        );

    let hero = div()
        .id("imm-hero-hover-zone")
        .relative()
        .w_full()
        .h(px(layout.hero_height))
        .flex_shrink_0()
        .flex()
        .justify_center()
        .on_hover(cx.listener(|this, &hovered, _, cx| {
            if this.hero_media_hovered != hovered {
                this.hero_media_hovered = hovered;
                cx.notify();
            }
        }))
        .child(
            div()
                .relative()
                .w_full()
                .max_w(px(1440.0))
                .h_full()
                .child(sticky_title_block)
                .child(sticky_preset_actions)
                .when_some(photo_actions, |el, act| el.child(act)),
        );

    // 2. Main Body Column (exact `.immersive-body`: max-w 1440px, px 24px, mt -46px, gap 14px)
    let mut body_col = div()
        .relative()
        .w_full()
        .max_w(px(1440.0))
        .mt(px(-layout.body_overlap))
        .px(px(side_padding))
        .pb(px(28.0))
        .flex()
        .flex_col()
        .gap(px(14.0));

    if let Some(luna) = render_luna_guide_card(
        app,
        &dev,
        pal,
        Some((Rc::clone(&backdrop_bounds), blurred_backdrop.clone())),
        cx,
    ) {
        body_col = body_col.child(luna);
    }

    // 2a. Slim Frosted-Glass Utility Bar (exact `.immersive-utility-bar`: min-h 60px, px 22px, py 11px)
    let vol_pct = (dev.volume * 100.0).round() as i32;
    let safe_cap = app
        .active_safe_volume_cap_percent(&dev)
        .map(|pct| pct as f32 / 100.0);
    let ep_mute = ep_id.clone();
    let cur_muted = dev.muted;
    let entity_vol = cx.entity().downgrade();
    let entity_vol_commit = cx.entity().downgrade();
    let ep_vol = ep_id.clone();
    let ep_vol_commit = ep_id.clone();

    let mut utility_bar =
        immersive_glass_box_blurred(pal, Rc::clone(&backdrop_bounds), blurred_backdrop.clone())
            .min_h(px(60.0))
            .px(px(22.0))
            .py(px(11.0))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(16.0));

    if app.settings.dashboard_show_format {
        let cur_fmt = dev
            .current_format
            .map(format_audio_format)
            .unwrap_or_else(|| "—".into());
        let format_disabled = dev.supported_formats.is_empty() || app.format_saving;
        utility_bar = utility_bar.child(
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(
                    div()
                        .text_size(px(FONT_SUB))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .whitespace_nowrap()
                        .child(t(lang, "formatLabel")),
                )
                .child(
                    div()
                        .relative()
                        .child(
                            div()
                                .id("imm-format-trigger")
                                .h(px(CONTROL_HEIGHT))
                                .min_w(px(196.0))
                                .px(px(13.0))
                                .rounded(px(RADIUS_CONTROL))
                                .bg(pal.glass_recessed)
                                .when(!format_disabled, |el| {
                                    let h = pal.bg_elevated;
                                    let a = pal.bg_elevated_hover;
                                    el.cursor_pointer()
                                        .hover(move |s| s.bg(h))
                                        .active(move |s| s.bg(a))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let opening = !this.format_menu_open;
                                            this.close_all_popovers(cx);
                                            this.format_menu_open = opening;
                                            cx.notify();
                                        }))
                                })
                                .when(format_disabled, |el| el.cursor_default().opacity(0.55))
                                .border_1()
                                .border_color(if app.format_menu_open && !format_disabled {
                                    pal.accent
                                } else {
                                    pal.glass_border
                                })
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(12.0))
                                .font_family(FONT_MONO)
                                .text_size(px(FONT_SUB))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_primary)
                                .child(div().whitespace_nowrap().child(cur_fmt))
                                .when(!dev.supported_formats.is_empty(), |el| {
                                    el.child(lucide_icon(
                                        IconName::ChevronDown,
                                        13.0,
                                        pal.text_secondary,
                                    ))
                                }),
                        )
                        .when_some(
                            render_format_popover_floating(
                                app,
                                &dev,
                                pal,
                                Some(260.0),
                                CONTROL_HEIGHT,
                                cx,
                            ),
                            |el, pop| el.child(pop),
                        ),
                ),
        );
    }

    let show_format = app.settings.dashboard_show_format;
    utility_bar = utility_bar.child(
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(10.0))
            .flex_1()
            .min_w(px(240.0))
            .when(show_format, |el| el.max_w(px(540.0)))
            .child(
                div()
                    .text_size(px(FONT_SUB))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_secondary)
                    .whitespace_nowrap()
                    .child(t(lang, "volumeLabel")),
            )
            .when_some(safe_cap, |el, cap| {
                el.child(pill(
                    format!(
                        "{} {}%",
                        t(lang, "safeVolumeChip"),
                        (cap * 100.0).round() as i32
                    ),
                    pal.warn_soft,
                    pal.warn,
                ))
            })
            .child(
                div()
                    .id("imm-mute-btn")
                    .cursor_pointer()
                    .w(px(30.0))
                    .h(px(30.0))
                    .flex_shrink_0()
                    .rounded(px(RADIUS_MINI))
                    .hover({
                        let h = pal.bg_elevated;
                        move |s| s.bg(h)
                    })
                    .active({
                        let a = pal.bg_elevated_hover;
                        move |s| s.bg(a)
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_mute(ep_mute.clone(), cx);
                    }))
                    .child(lucide_icon(
                        if cur_muted {
                            IconName::VolumeX
                        } else {
                            IconName::Volume2
                        },
                        18.0,
                        if cur_muted {
                            pal.text_muted
                        } else {
                            pal.text_secondary
                        },
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(110.0))
                    .when(show_format, |el| el.max_w(px(240.0)))
                    .child(interactive_slider_full(
                        "imm-vol-slider",
                        dev.volume,
                        0.0,
                        1.0,
                        0.01,
                        safe_cap,
                        false,
                        cur_muted,
                        pal,
                        move |v, _, cx| {
                            let _ = entity_vol.update(cx, |this, cx| {
                                this.set_volume(ep_vol.clone(), v, cx);
                            });
                        },
                        Some(move |v: f32, _: &mut Window, cx: &mut App| {
                            let _ = entity_vol_commit.update(cx, |this, cx| {
                                this.commit_volume(ep_vol_commit.clone(), v, cx);
                            });
                        }),
                    )),
            )
            .child(
                div()
                    .min_w(px(58.0))
                    .flex_shrink_0()
                    .text_right()
                    .font_family(FONT_MONO)
                    .text_size(px(FONT_CARD_TITLE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if cur_muted {
                        pal.text_muted
                    } else {
                        pal.text_primary
                    })
                    .child(if cur_muted {
                        "—".to_string()
                    } else {
                        format!("{vol_pct}%")
                    }),
            ),
    );

    body_col = body_col.child(utility_bar);

    if let Some(err_card) = render_hw_read_failed_card(
        app,
        &dev,
        pal,
        Some((Rc::clone(&backdrop_bounds), blurred_backdrop.clone())),
        cx,
    ) {
        body_col = body_col.child(err_card);
    }

    // 3. Unified Hardware Chip Parameters Card (exact 3-col master grid from `.immersive-hw-card`)
    if let (Some(caps), Some(hw)) = (dev.capabilities.as_ref(), app.draft_hw.as_ref()) {
        let mut toggle_cols: Vec<AnyElement> = Vec::new();

        if app.settings.dashboard_show_amp {
            for item in build_amp_control_items(app, &dev, caps, hw, true, pal, cx) {
                let label_el = div()
                    .min_w(px(0.0))
                    .text_size(px(FONT_SUB))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_secondary)
                    .truncate()
                    .child(item.label);
                let col = if let Some(row_id) = item.row_id {
                    let mut el = div()
                        .id(row_id)
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(label_el)
                        .child(item.control);
                    if let Some(tip) = item.tooltip {
                        el = el.tooltip(text_tooltip(tip));
                    }
                    el.into_any_element()
                } else {
                    div()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(label_el)
                        .child(item.control)
                        .into_any_element()
                };
                toggle_cols.push(col);
            }
        }

        let show_filter = app.settings.dashboard_show_dac_filter && caps.has_dac_filter;
        let show_bal = app.settings.dashboard_show_balance && caps.has_dac_balance;
        let show_mic = app.settings.dashboard_show_mic_gain && caps.has_mic_gain;
        let mut has_prev_section = !toggle_cols.is_empty();
        let extras_needs_top_border = has_prev_section || show_filter || show_bal || show_mic;
        let extras = render_extra_controls_immersive(
            app,
            &dev,
            pal,
            true,
            extras_needs_top_border,
            narrow_grid,
            cx,
        );
        let has_extras = extras.is_some();

        if !toggle_cols.is_empty() || show_filter || show_bal || show_mic || has_extras {
            let mut hw_card = immersive_glass_box_blurred(
                pal,
                Rc::clone(&backdrop_bounds),
                blurred_backdrop.clone(),
            )
            .px(px(22.0))
            .py(px(18.0))
            .flex()
            .flex_col()
            .child(
                div()
                    .pb(px(14.0))
                    .border_b_1()
                    .border_color(pal.border_subtle)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(lucide_icon(IconName::Cpu, 17.0, pal.text_primary))
                    .child(
                        div()
                            .text_size(px(FONT_SECTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(t(lang, "hardwareTitle")),
                    ),
            );

            if !toggle_cols.is_empty() {
                let max_cols = if narrow_grid {
                    1
                } else if compact_width {
                    2
                } else {
                    3
                };
                let cols = toggle_cols.len().min(max_cols) as u16;
                let mut toggle_grid = div()
                    .grid()
                    .grid_cols(cols)
                    .gap(px(16.0))
                    .pt(px(16.0))
                    .pb(px(
                        if show_filter || show_bal || show_mic || has_extras {
                            16.0
                        } else {
                            2.0
                        },
                    ));
                for item in toggle_cols {
                    toggle_grid = toggle_grid.child(item);
                }
                hw_card = hw_card.child(toggle_grid);
            }

            // DAC Filter row (responsive: 3-col grid on wide, stacked on narrow)
            if show_filter {
                let cur_f = hw.dac_filter.unwrap_or(DacFilter::FastLL);
                let f_track = build_dac_filter_segmented(app, caps, cur_f, true, pal, cx);
                let label_box = div()
                    .when(!narrow_grid, |el| el.col_span(1))
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(
                        div()
                            .min_w(px(0.0))
                            .text_size(px(FONT_SUB))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .truncate()
                            .child(t(lang, "dacFilter")),
                    )
                    .child(
                        div()
                            .min_w(px(0.0))
                            .text_size(px(FONT_CAPTION))
                            .text_color(pal.text_muted)
                            .truncate()
                            .child(format_dac_filter_desc(cur_f, lang)),
                    );
                let control_box = div()
                    .when(!narrow_grid, |el| el.col_span(2))
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .child(f_track);
                let row = if narrow_grid {
                    div().flex().flex_col().gap(px(8.0))
                } else {
                    div().grid().grid_cols(3).gap(px(18.0)).items_center()
                };
                hw_card = hw_card.child(
                    row.pt(px(14.0))
                        .pb(px(if show_bal || show_mic || has_extras {
                            14.0
                        } else {
                            2.0
                        }))
                        .when(has_prev_section, |el| {
                            el.border_t_1().border_color(pal.border_subtle)
                        })
                        .child(label_box)
                        .child(control_box),
                );
                has_prev_section = true;
            }

            // Channel Balance row
            if show_bal {
                let bal = hw.dac_balance.unwrap_or(0);
                let max_b = caps.balance_max.unwrap_or(30) as f32;
                let label_box = div()
                    .when(!narrow_grid, |el| el.col_span(1))
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .truncate()
                    .text_size(px(FONT_SUB))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_secondary)
                    .child(t(lang, "balance"));
                let control_box = div()
                    .when(!narrow_grid, |el| el.col_span(2))
                    .min_w(px(0.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .w(px(12.0))
                            .text_center()
                            .text_size(px(FONT_CAPTION))
                            .text_color(pal.text_muted)
                            .child("L"),
                    )
                    .child(div().flex_1().child(build_balance_slider(
                        "imm-bal-slider",
                        bal,
                        max_b,
                        true,
                        pal,
                        cx,
                    )))
                    .child(
                        div()
                            .w(px(12.0))
                            .text_center()
                            .text_size(px(FONT_CAPTION))
                            .text_color(pal.text_muted)
                            .child("R"),
                    )
                    .child(
                        div()
                            .id("imm-bal-center")
                            .cursor_pointer()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .h(px(30.0))
                            .min_w(px(68.0))
                            .px(px(6.0))
                            .rounded(px(RADIUS_MINI))
                            .hover({
                                let h = pal.subtle_hover_bg();
                                move |s| s.bg(h)
                            })
                            .active({
                                let a = pal.subtle_active_bg();
                                move |s| s.bg(a)
                            })
                            .tooltip(text_tooltip(t(lang, "balanceCenter")))
                            .flex()
                            .items_center()
                            .justify_end()
                            .font_family(FONT_MONO)
                            .text_size(px(FONT_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.accent)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.apply_hw_patch(
                                    HardwareControlsPatch {
                                        dac_balance: Some(0),
                                        ..Default::default()
                                    },
                                    false,
                                    false,
                                    false,
                                    cx,
                                );
                            }))
                            .child(format_balance_label(bal, lang)),
                    );
                let row = if narrow_grid {
                    div().flex().flex_col().gap(px(8.0))
                } else {
                    div().grid().grid_cols(3).gap(px(18.0)).items_center()
                };
                hw_card = hw_card.child(
                    row.pt(px(14.0))
                        .pb(px(if show_mic || has_extras { 14.0 } else { 2.0 }))
                        .when(has_prev_section, |el| {
                            el.border_t_1().border_color(pal.border_subtle)
                        })
                        .child(label_box)
                        .child(control_box),
                );
                has_prev_section = true;
            }

            // Mic Gain row
            if show_mic {
                let mic = hw.mic_gain_db.unwrap_or(0.0);
                let label_box = div()
                    .when(!narrow_grid, |el| el.col_span(1))
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .truncate()
                    .text_size(px(FONT_SUB))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_secondary)
                    .child(t(lang, "micGain"));
                let control_box = div()
                    .when(!narrow_grid, |el| el.col_span(2))
                    .min_w(px(0.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(div().flex_1().child(build_mic_gain_slider(
                        "imm-mic-slider",
                        mic,
                        pal,
                        cx,
                    )))
                    .child(
                        div()
                            .id("imm-mic-reset")
                            .cursor_pointer()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .h(px(30.0))
                            .min_w(px(68.0))
                            .px(px(6.0))
                            .rounded(px(RADIUS_MINI))
                            .hover({
                                let h = pal.subtle_hover_bg();
                                move |s| s.bg(h)
                            })
                            .active({
                                let a = pal.subtle_active_bg();
                                move |s| s.bg(a)
                            })
                            .tooltip(text_tooltip("0.0 dB"))
                            .flex()
                            .items_center()
                            .justify_end()
                            .font_family(FONT_MONO)
                            .text_size(px(FONT_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.accent)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.apply_hw_patch(
                                    HardwareControlsPatch {
                                        mic_gain_db: Some(0.0),
                                        ..Default::default()
                                    },
                                    false,
                                    false,
                                    false,
                                    cx,
                                );
                            }))
                            .child(format_mic_gain_label(mic)),
                    );
                let row = if narrow_grid {
                    div().flex().flex_col().gap(px(8.0))
                } else {
                    div().grid().grid_cols(3).gap(px(18.0)).items_center()
                };
                hw_card = hw_card.child(
                    row.pt(px(14.0))
                        .pb(px(if has_extras { 14.0 } else { 2.0 }))
                        .when(has_prev_section, |el| {
                            el.border_t_1().border_color(pal.border_subtle)
                        })
                        .child(label_box)
                        .child(control_box),
                );
            }

            if let Some(ex) = extras {
                hw_card = hw_card.child(ex);
            }

            body_col = body_col.child(hw_card);
        }
    }

    // 4. Bottom PEQ Preview Card (exact `.immersive-peq-card` + wide PeqMiniPreviewChart + meta footer)
    if app.settings.dashboard_show_peq {
        if let (Some(caps), Some(hw)) = (dev.capabilities.as_ref(), app.draft_hw.as_ref()) {
            if caps.peq_bands > 0 {
                let en = hw.peq_enabled;
                let peq_busy = app.peq_saving || app.switching_slot || app.peq_toggling_enabled;
                let active_slot = if caps.peq_slots.len() > 1 {
                    caps.peq_slots
                        .iter()
                        .find(|s| s.value == hw.peq_slot as i32)
                        .map(|s| format_control_option_label(s, lang).to_string())
                } else {
                    None
                };

                body_col = body_col.child(
                    immersive_glass_box_blurred(
                        pal,
                        Rc::clone(&backdrop_bounds),
                        blurred_backdrop.clone(),
                    )
                    .px(px(22.0))
                    .py(px(18.0))
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(lucide_icon(
                                        IconName::SlidersVertical,
                                        17.0,
                                        pal.text_primary,
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(FONT_SECTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(if caps.uses_soft_eq_peq() {
                                                t(lang, "peqTitleSoft")
                                            } else {
                                                t(lang, "peqTitle")
                                            }),
                                    )
                                    .when(app.is_peq_dirty(), |el| {
                                        el.child(pill(
                                            t(lang, "bentoUnsavedShort"),
                                            pal.warn_soft,
                                            pal.warn,
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .when(caps.has_peq_toggle, |el| {
                                        if peq_busy {
                                            el.child(
                                                animated_toggle_switch_visual(
                                                    "imm-peq-switch",
                                                    en,
                                                    &app.anim,
                                                    pal,
                                                )
                                                .opacity(0.5),
                                            )
                                        } else {
                                            el.child(animated_toggle_switch(
                                                "imm-peq-switch",
                                                en,
                                                &app.anim,
                                                pal,
                                                cx.listener(move |this, next, _, cx| {
                                                    this.toggle_peq_enabled(*next, cx);
                                                }),
                                            ))
                                        }
                                    })
                                    .child(
                                        div()
                                            .id("imm-open-peq")
                                            .cursor_pointer()
                                            .h(px(CONTROL_HEIGHT))
                                            .px(px(13.0))
                                            .rounded(px(RADIUS_CONTROL))
                                            .bg(pal.glass_btn_bg)
                                            .hover({
                                                let h = pal.glass_btn_hover;
                                                let b = pal.border_strong;
                                                move |s| s.bg(h).border_color(b)
                                            })
                                            .active({
                                                let a = pal.subtle_active_bg();
                                                move |s| s.bg(a)
                                            })
                                            .border_1()
                                            .border_color(pal.glass_btn_border)
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .text_size(px(FONT_SUB))
                                            .font_weight(FontWeight::MEDIUM)
                                            .whitespace_nowrap()
                                            .text_color(pal.text_primary)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.navigate_to(ActivePage::Peq, cx);
                                            }))
                                            .child(t(lang, "bentoOpenPeqConsole"))
                                            .child(lucide_icon(
                                                IconName::ArrowUpRight,
                                                15.0,
                                                pal.text_secondary,
                                            )),
                                    ),
                            ),
                    )
                    .child(build_peq_preview_surface(
                        "imm-peq-preview-click",
                        app,
                        caps,
                        hw,
                        160.0,
                        true,
                        RADIUS_INNER,
                        pal.glass_recessed,
                        active_slot,
                        pal,
                        cx,
                    )),
                );
            }
        }
        if let Some(soft_dsp_card) = render_soft_dsp_extras_card(
            app,
            &dev,
            pal,
            Some((Rc::clone(&backdrop_bounds), blurred_backdrop.clone())),
            narrow_grid,
            cx,
        ) {
            body_col = body_col.child(soft_dsp_card);
        }
        if let Some(soft_eq_card) = render_soft_eq_card(
            app,
            &dev,
            pal,
            Some((Rc::clone(&backdrop_bounds), blurred_backdrop.clone())),
            cx,
        ) {
            body_col = body_col.child(soft_eq_card);
        }
    }

    // Wrap entire scrollable view inside a full-width inner container so `overflow_y_scrollbar`
    // (which lifts `w_full` to its outer wrapper) never leaves a dark gap along the right window edge.
    div()
        .w_full()
        .child(
            div()
                .relative()
                .w_full()
                .min_h_full()
                .flex()
                .flex_col()
                .items_center()
                .child(
                    div()
                        .absolute()
                        .top(px(0.0))
                        .left(px(0.0))
                        .right(px(0.0))
                        .h(px(layout.backdrop_height))
                        .overflow_hidden()
                        .child(app.hero_backdrop_view.clone()),
                )
                .child(hero)
                .child(body_col),
        )
        .overflow_y_smooth_scrollbar()
        .id("immersive-scroll")
        .scroll_controller(scroll_ctrl)
        .scrollbar_inset_y(px(8.0))
        .scrollbar_right(px(2.0))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{cover_photo_geometry, immersive_layout_for_viewport, sticky_header_offset_y};

    #[test]
    fn custom_photo_cover_geometry_preserves_aspect_and_vertical_focus() {
        let (width, height, offset_x, offset_y) =
            cover_photo_geometry(1074.0, 524.0, 2560.0, 1440.0, 0.42);
        assert!((width - 1074.0).abs() < 0.01);
        assert!(height > 524.0);
        assert!(offset_x.abs() < 0.01);
        assert!((width / height - 2560.0 / 1440.0).abs() < 0.0001);
        assert!((offset_y - (524.0 - height) * 0.42).abs() < 0.01);
    }

    #[test]
    fn custom_photo_cover_geometry_adapts_to_window_aspect_ratio() {
        let (wide_w, wide_h, _, wide_y) = cover_photo_geometry(1600.0, 524.0, 2560.0, 1440.0, 0.0);
        let (narrow_w, narrow_h, narrow_x, narrow_y) =
            cover_photo_geometry(800.0, 524.0, 2560.0, 1440.0, 0.0);
        assert!(wide_w > narrow_w && wide_h > narrow_h);
        assert!((wide_w / wide_h - 2560.0 / 1440.0).abs() < 0.0001);
        assert!((narrow_w / narrow_h - 2560.0 / 1440.0).abs() < 0.0001);
        assert_eq!(wide_y, 0.0);
        assert_eq!(narrow_y, 0.0);
        assert!(narrow_x < 0.0);
    }

    #[test]
    fn immersive_layout_moves_card_area_down_with_viewport_height() {
        let compact = immersive_layout_for_viewport(540.0);
        let regular = immersive_layout_for_viewport(720.0);
        let tall = immersive_layout_for_viewport(1080.0);

        assert!((compact.hero_height - 367.2).abs() < 0.1);
        assert!((regular.hero_height - 489.6).abs() < 0.1);
        assert!((tall.hero_height - 734.4).abs() < 0.1);
        assert!(compact.hero_height < regular.hero_height);
        assert!(regular.hero_height < tall.hero_height);

        let regular_body_top = regular.hero_height - regular.body_overlap;
        assert!(regular_body_top > 465.0);
        assert!((regular.photo_layer_height - regular.hero_height - 168.0).abs() < 0.01);
        assert!(regular.backdrop_height > regular.photo_layer_height);
        assert!((regular.body_overlap - 17.136).abs() < 0.05);
    }

    #[test]
    fn sticky_header_tracks_scroll_and_stops_above_cards() {
        assert_eq!(sticky_header_offset_y(0.0, 400.0, 118.0), 0.0);
        assert_eq!(sticky_header_offset_y(-10.0, 400.0, 118.0), 0.0);
        assert_eq!(sticky_header_offset_y(120.0, 400.0, 118.0), 120.0);
        // Title block stops 14 px above the card top (`400 - 118 - 14 = 268`).
        assert_eq!(sticky_header_offset_y(268.0, 400.0, 118.0), 268.0);
        assert_eq!(sticky_header_offset_y(500.0, 400.0, 118.0), 268.0);
        // Shorter preset buttons continue further down to align their bottom
        // edge 14 px above the card top (`400 - 60 - 14 = 326`).
        assert_eq!(sticky_header_offset_y(300.0, 400.0, 60.0), 300.0);
        assert_eq!(sticky_header_offset_y(500.0, 400.0, 60.0), 326.0);
    }
}
