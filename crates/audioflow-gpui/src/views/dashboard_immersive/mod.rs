mod cards;
mod popovers;

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use crate::smooth_scroll::SmoothScrollableElement;
use audioflow_core::model::{
    DacFilter, DacWorkMode, ExtraControlKind, FilterType, GainMode, HardwareControlsPatch,
    UnifiedDevice,
};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::app::{ActiveModal, ActivePage, AudioFlowApp, PopoverSlot};
use crate::backdrop_blur;
use crate::i18n::{is_chinese_lang, t};
use crate::theme::{AppPalette, CONTROL_HEIGHT, FONT_CAPTION, FONT_CARD_TITLE, FONT_HERO, FONT_MICRO, FONT_MONO, FONT_SECTION, FONT_SUB, FONT_BODY, RADIUS_CONTROL, RADIUS_MINI};
use crate::views::widgets::{
    action_btn, anchored_popover_shell, animated_pill_segmented, animated_toggle_switch, card_box,
    danger_btn, device_vector_artwork_canvas, format_audio_format, format_dac_filter_desc,
    format_dac_filter_short, format_gain_mode, format_profile_summary, format_work_mode,
    frosted_pill, frosted_pill_with_icon, glass_btn, glass_pill_btn, immersive_backdrop_canvas,
    immersive_glass_box_blurred, interactive_slider, interactive_slider_full,
    interactive_slider_with_ticks, lucide_icon, peq_mini_curve_canvas_ext, pill,
    soft_eq_status_badge, text_tooltip,
};

pub use cards::{render_extra_controls_immersive, render_luna_guide_card, render_soft_eq_card};
pub use popovers::{
    render_format_popover_floating, render_profiles_popover_floating, GlassBackdrop,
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
    if let Some(fw) = app
        .draft_hw
        .as_ref()
        .and_then(|h| h.firmware_version.as_ref())
    {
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
    let hero_height = (viewport_height * 0.58).clamp(390.0, 540.0);
    let photo_layer_height = hero_height + 168.0;
    let ratio =
        backdrop_blur::IMMERSIVE_PHOTO_LAYER_HEIGHT / backdrop_blur::IMMERSIVE_BACKDROP_HEIGHT;
    ImmersiveLayout {
        hero_height,
        photo_layer_height,
        backdrop_height: photo_layer_height / ratio,
        body_overlap: (hero_height * 0.06).clamp(18.0, 32.0),
    }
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
        let (pal, active_img, art_kind, bounds_slot) = {
            let app = parent.read(cx);
            self.last_signature
                .set(Some(hero_backdrop_signature(app)));
            (
                app.palette(),
                app.active_device_image_path(),
                app.active_device()
                    .map(|dev| dev.art_kind)
                    .unwrap_or_default(),
                Rc::clone(&app.hero_backdrop_bounds),
            )
        };
        let viewport = window.viewport_size();
        let compact_width = f32::from(viewport.width) < 1020.0;
        let layout = immersive_layout_for_viewport(f32::from(viewport.height));
        let photo_aspect =
            f32::from(viewport.width).max(1.0) / layout.photo_layer_height.max(1.0);
        let backdrop_tex =
            backdrop_blur::immersive_textures(pal.dark, active_img.as_deref(), photo_aspect, cx);
        let sharp_backdrop = backdrop_tex.as_ref().map(|t| t.sharp.clone());

        let hero_visual = if let Some(img_path) = &active_img {
            let shade: Hsla = if pal.dark {
                rgba(0x0a0d13ad).into()
            } else {
                rgba(0xf4f6fab8).into()
            };
            let top_shade: Hsla = if pal.dark {
                rgba(0x0a0d135c).into()
            } else {
                rgba(0xf4f6fa4d).into()
            };
            let side_gradient = linear_gradient(
                115.0,
                linear_color_stop(shade, 0.0),
                linear_color_stop(shade.opacity(0.0), 0.74),
            );
            let top_gradient = linear_gradient(
                180.0,
                linear_color_stop(top_shade, 0.0),
                linear_color_stop(top_shade.opacity(0.0), 0.34),
            );
            div()
                .relative()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(immersive_photo_canvas(img_path, cx))
                .child(div().absolute().inset_0().bg(side_gradient))
                .child(div().absolute().inset_0().bg(top_gradient))
                .into_any_element()
        } else {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .pl(px(if compact_width { 24.0 } else { 96.0 }))
                .pb(px(if compact_width { 120.0 } else { 140.0 }))
                .child(device_vector_artwork_canvas(
                    art_kind,
                    &pal,
                    460.0,
                    230.0,
                ))
                .into_any_element()
        };

        let photo_fade_overlay = active_img.as_ref().map(|_| {
            let canvas_bg = pal.workspace_bg;
            div()
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .right(px(0.0))
                .h(px(layout.backdrop_height))
                .bg(linear_gradient(
                    180.0,
                    linear_color_stop(
                        canvas_bg.opacity(0.0),
                        backdrop_blur::IMMERSIVE_PHOTO_FADE_START,
                    ),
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
        return div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.0))
            .child(lucide_icon(IconName::Volume2, 36.0, pal.text_muted))
            .child(
                div()
                    .text_size(px(FONT_BODY))
                    .text_color(pal.text_secondary)
                    .child(t(lang, "noDevices")),
            )
            .child(
                action_btn("empty-refresh", t(lang, "refresh"), true, pal).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.refresh_devices(cx);
                    },
                )),
            )
            .into_any_element();
    };

    let viewport = window.viewport_size();
    let compact_width = f32::from(viewport.width) < 1020.0;
    let side_padding = if compact_width { 16.0 } else { 24.0 };
    let layout = immersive_layout_for_viewport(f32::from(viewport.height));
    let ep_id = dev.endpoint_id.clone();
    let is_hw = dev.is_hardware_dac();
    let is_soft = dev.is_software_eq();
    let meta = device_meta_line(app, &dev, " / ", "FW v");

    // 1. Full-bleed Atmospheric Hero (opaque internal atmosphere inside solid workspace)
    let active_img = app.active_device_image_path();
    let photo_aspect =
        f32::from(viewport.width).max(1.0) / layout.photo_layer_height.max(1.0);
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

    let mut badges = div().flex().flex_wrap().items_center().gap(px(8.0));
    if is_hw {
        if let Some(scheme) = device_scheme_badge(&dev) {
            badges = badges.child(frosted_pill_with_icon(
                IconName::Cpu,
                scheme,
                pal.accent_soft,
                pal.accent,
                pal,
                pill_backdrop.clone(),
            ));
        }
    } else if is_soft {
        let (label, bg, fg) = dev
            .soft_eq_status
            .as_ref()
            .map(|status| soft_eq_status_badge(lang, status, pal))
            .unwrap_or_else(|| {
                (
                    format!("{} · AudioFlow DSP", t(lang, "softEqBadge")),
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
            pill_backdrop.clone(),
        ));
    } else {
        let sys_bg: Hsla = if pal.dark {
            rgba(0xffffff1a).into()
        } else {
            rgba(0xffffff85).into()
        };
        badges = badges.child(frosted_pill(
            t(lang, "systemAudio"),
            sys_bg,
            pal.text_secondary,
            pal,
            pill_backdrop.clone(),
        ));
    }

    if dev.is_default {
        badges = badges.child(frosted_pill_with_icon(
            IconName::Check,
            t(lang, "defaultDevice"),
            pal.ok_soft,
            pal.ok,
            pal,
            pill_backdrop.clone(),
        ));
    } else {
        let ep_def = ep_id.clone();
        badges = badges.child(
            glass_pill_btn("imm-set-default", pal, pill_backdrop.clone())
                .h(px(26.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(5.0))
                .text_size(px(FONT_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_primary)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_default_device(ep_def.clone(), cx);
                }))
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
            pill_backdrop.clone(),
        ));
    }

    let active_prof_label = app
        .active_profile_id
        .as_deref()
        .and_then(|id| app.profiles.iter().find(|p| p.id == id))
        .map(|p| p.name.clone())
        .unwrap_or_else(|| t(lang, "presetListTitle"));

    // Only run per-card clipped image blur when a custom photo sits behind the cards;
    // the default smooth Hero gradient already looks identical with single-quad glass_surface
    // and avoids 3 redundant full-width texture passes per scroll frame.

    let photo_reveal = app.anim.sample(
        "hero-photo-actions",
        if app.hero_media_hovered { 1.0 } else { 0.0 },
        200,
    );
    let photo_actions = if photo_reveal > 0.01 {
        let mut actions = div()
            .absolute()
            .right(px(24.0))
            .bottom(px(58.0 - (1.0 - photo_reveal) * 6.0))
            .opacity(photo_reveal)
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                glass_pill_btn("imm-upload-photo", pal, pill_backdrop.clone())
                    .h(px(30.0))
                    .px(px(11.0))
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .text_size(px(FONT_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_primary)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.upload_custom_device_image(cx);
                    }))
                    .child(lucide_icon(IconName::Image, 12.5, pal.text_primary))
                    .child(t(lang, "devicePhotoUpload")),
            );

        if active_img.is_some() {
            actions = actions.child(
                glass_pill_btn("imm-reset-photo", pal, pill_backdrop.clone())
                    .w(px(30.0))
                    .h(px(30.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .tooltip(text_tooltip(t(lang, "devicePhotoReset")))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reset_custom_device_image(cx);
                    }))
                    .child(lucide_icon(IconName::RotateCcw, 12.5, pal.text_primary)),
            );
        }
        Some(actions)
    } else {
        None
    };

    let hero =
        div()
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
                    .px(px(side_padding))
                    .pt(px(24.0))
                    .pb(px(62.0))
                    .flex()
                    .flex_col()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_start()
                            .justify_between()
                            .gap(px(16.0))
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(9.0))
                                    .min_w(px(220.0))
                                    .max_w(px(760.0))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .text_size(px(FONT_HERO))
                                            .line_height(px(46.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(pal.text_primary)
                                            .truncate()
                                            .child(app.device_display_name(&dev)),
                                    )
                                    .child(badges)
                                    .when(!meta.is_empty(), |el| {
                                        el.child(
                                            div()
                                                .font_family(FONT_MONO)
                                                .text_size(px(FONT_SUB))
                                                .text_color(pal.text_secondary)
                                                .truncate()
                                                .child(meta),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .relative()
                                            .child(
                                                glass_btn(
                                                    "imm-presets-btn",
                                                    Some(IconName::Bookmark),
                                                    active_prof_label,
                                                    true,
                                                    pal,
                                                    pill_backdrop.clone(),
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let opening = !this.profiles_menu_open;
                                                    this.close_all_popovers(cx);
                                                    this.profiles_menu_open = opening;
                                                    cx.notify();
                                                })),
                                            )
                                            .when_some(
                                                render_profiles_popover_floating(
                                                    app, pal, true, 38.0, cx,
                                                ),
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
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.close_all_popovers(cx);
                                                this.open_profile_modal(None, window, cx);
                                            }),
                                        ),
                                    ),
                            ),
                    )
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
    let safe_cap = if dev.is_hardware_dac() && app.settings.safe_volume_limit_enabled {
        Some(app.settings.safe_volume_limit_percent as f32 / 100.0)
    } else {
        None
    };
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
        utility_bar = utility_bar.child(
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(
                    div()
                        .text_size(px(FONT_BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(t(lang, "formatLabel")),
                )
                .child(
                    div()
                        .relative()
                        .child(
                            div()
                                .id("imm-format-trigger")
                                .cursor_pointer()
                                .h(px(CONTROL_HEIGHT))
                                .min_w(px(184.0))
                                .px(px(13.0))
                                .rounded(px(RADIUS_CONTROL))
                                .bg(pal.glass_recessed)
                                .hover({
                                    let h = pal.bg_elevated;
                                    move |s| s.bg(h)
                                })
                                .border_1()
                                .border_color(if app.format_menu_open {
                                    pal.accent
                                } else {
                                    pal.glass_border
                                })
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(14.0))
                                .font_family(FONT_MONO)
                                .text_size(px(FONT_CARD_TITLE))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_primary)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let opening = !this.format_menu_open;
                                    this.close_all_popovers(cx);
                                    this.format_menu_open = opening;
                                    cx.notify();
                                }))
                                .child(cur_fmt)
                                .child(lucide_icon(
                                    IconName::ChevronDown,
                                    13.0,
                                    pal.text_secondary,
                                )),
                        )
                        .when_some(
                            render_format_popover_floating(app, &dev, pal, Some(236.0), CONTROL_HEIGHT, cx),
                            |el, pop| el.child(pop),
                        ),
                ),
        );
    }

    utility_bar =
        utility_bar.child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(10.0))
                .flex_1()
                .min_w(px(260.0))
                .max_w(px(400.0))
                .child(
                    div()
                        .text_size(px(FONT_BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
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
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(RADIUS_MINI))
                        .hover({
                            let h = pal.bg_elevated;
                            move |s| s.bg(h)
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
                            16.0,
                            if cur_muted {
                                pal.text_muted
                            } else {
                                pal.text_secondary
                            },
                        )),
                )
                .child(div().flex_1().min_w(px(120.0)).max_w(px(224.0)).child(
                    interactive_slider_full(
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
                    ),
                ))
                .child(
                    div()
                        .min_w(px(66.0))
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

    // 3. Unified Hardware Chip Parameters Card (exact 3-col master grid from `.immersive-hw-card`)
    if let (Some(caps), Some(hw)) = (dev.capabilities.as_ref(), app.draft_hw.as_ref()) {
        let mut toggle_cols: Vec<AnyElement> = Vec::new();

        if app.settings.dashboard_show_amp {
            if caps.has_gain_mode {
                if let Some(cur) = hw.gain_mode {
                    let modes: Vec<GainMode> = if caps.has_medium_gain {
                        vec![GainMode::Low, GainMode::Medium, GainMode::High]
                    } else {
                        vec![GainMode::Low, GainMode::High]
                    };
                    let active_idx = modes.iter().position(|&m| m == cur).unwrap_or(0);
                    let labels: Vec<(String, SharedString)> = modes
                        .iter()
                        .map(|&m| {
                            (
                                format!("imm-gain-{m:?}"),
                                SharedString::from(format_gain_mode(m, lang)),
                            )
                        })
                        .collect();
                    let entity = cx.entity().downgrade();
                    let track = animated_pill_segmented(
                        "imm-gain-seg",
                        &labels,
                        active_idx,
                        true,
                        false,
                        false,
                        &app.anim,
                        pal,
                        move |idx, _, cx| {
                            if let Some(&m) = modes.get(idx) {
                                let _ = entity.update(cx, |this, cx| {
                                    this.apply_hw_patch(
                                        HardwareControlsPatch {
                                            gain_mode: Some(m),
                                            ..Default::default()
                                        },
                                        false,
                                        false,
                                        false,
                                        cx,
                                    );
                                });
                            }
                        },
                    );
                    toggle_cols.push(
                        div()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(FONT_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .truncate()
                                    .child(t(lang, "gainMode")),
                            )
                            .child(track)
                            .into_any_element(),
                    );
                }
            }

            if caps.has_dac_work_mode {
                if let Some(cur) = hw.dac_work_mode {
                    let labels = vec![
                        (
                            "imm-wm-ab".into(),
                            SharedString::from(format_work_mode(DacWorkMode::ClassAB, &dev, lang)),
                        ),
                        (
                            "imm-wm-h".into(),
                            SharedString::from(format_work_mode(DacWorkMode::ClassH, &dev, lang)),
                        ),
                    ];
                    let active_idx = if cur == DacWorkMode::ClassH { 1 } else { 0 };
                    let entity = cx.entity().downgrade();
                    let track = animated_pill_segmented(
                        "imm-wm-seg",
                        &labels,
                        active_idx,
                        true,
                        false,
                        false,
                        &app.anim,
                        pal,
                        move |idx, _, cx| {
                            let wm = if idx == 1 {
                                DacWorkMode::ClassH
                            } else {
                                DacWorkMode::ClassAB
                            };
                            let _ = entity.update(cx, |this, cx| {
                                this.apply_hw_patch(
                                    HardwareControlsPatch {
                                        dac_work_mode: Some(wm),
                                        ..Default::default()
                                    },
                                    false,
                                    false,
                                    false,
                                    cx,
                                );
                            });
                        },
                    );
                    toggle_cols.push(
                        div()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(FONT_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .truncate()
                                    .child(t(lang, "dacWorkMode")),
                            )
                            .child(track)
                            .into_any_element(),
                    );
                }
            }

            if caps.has_led_switch {
                if let Some(cur) = hw.led_enabled {
                    let labels = vec![
                        ("imm-led-off".into(), SharedString::from(t(lang, "ledOff"))),
                        ("imm-led-on".into(), SharedString::from(t(lang, "ledOn"))),
                    ];
                    let entity = cx.entity().downgrade();
                    let track = animated_pill_segmented(
                        "imm-led-seg",
                        &labels,
                        if cur { 1 } else { 0 },
                        true,
                        false,
                        true,
                        &app.anim,
                        pal,
                        move |idx, _, cx| {
                            let enabled = idx == 1;
                            let _ = entity.update(cx, |this, cx| {
                                this.apply_hw_patch(
                                    HardwareControlsPatch {
                                        led_enabled: Some(enabled),
                                        ..Default::default()
                                    },
                                    enabled,
                                    false,
                                    false,
                                    cx,
                                );
                            });
                        },
                    );
                    toggle_cols.push(
                        div()
                            .id("imm-led-col")
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .tooltip(text_tooltip(t(lang, "ledEnableTooltip")))
                            .child(
                                div()
                                    .text_size(px(FONT_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .truncate()
                                    .child(t(lang, "ledIndicator")),
                            )
                            .child(track)
                            .into_any_element(),
                    );
                }
            }

            if caps.has_dre_switch {
                if let Some(cur) = hw.dre_enabled {
                    let labels = vec![
                        ("imm-dre-off".into(), SharedString::from(t(lang, "ledOff"))),
                        ("imm-dre-on".into(), SharedString::from(t(lang, "ledOn"))),
                    ];
                    let entity = cx.entity().downgrade();
                    let track = animated_pill_segmented(
                        "imm-dre-seg",
                        &labels,
                        if cur { 1 } else { 0 },
                        true,
                        false,
                        false,
                        &app.anim,
                        pal,
                        move |idx, _, cx| {
                            let _ = entity.update(cx, |this, cx| {
                                this.apply_hw_patch(
                                    HardwareControlsPatch {
                                        dre_enabled: Some(idx == 1),
                                        ..Default::default()
                                    },
                                    false,
                                    false,
                                    false,
                                    cx,
                                );
                            });
                        },
                    );
                    toggle_cols.push(
                        div()
                            .id("imm-dre-col")
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .tooltip(text_tooltip(t(lang, "dreTooltip")))
                            .child(
                                div()
                                    .text_size(px(FONT_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .truncate()
                                    .child(t(lang, "dreSwitch")),
                            )
                            .child(track)
                            .into_any_element(),
                    );
                }
            }

            if caps.has_depop_switch {
                if let Some(cur) = hw.depop_enabled {
                    let labels = vec![
                        (
                            "imm-depop-off".into(),
                            SharedString::from(t(lang, "ledOff")),
                        ),
                        ("imm-depop-on".into(), SharedString::from(t(lang, "ledOn"))),
                    ];
                    let entity = cx.entity().downgrade();
                    let track = animated_pill_segmented(
                        "imm-depop-seg",
                        &labels,
                        if cur { 1 } else { 0 },
                        true,
                        false,
                        false,
                        &app.anim,
                        pal,
                        move |idx, _, cx| {
                            let _ = entity.update(cx, |this, cx| {
                                this.apply_hw_patch(
                                    HardwareControlsPatch {
                                        depop_enabled: Some(idx == 1),
                                        ..Default::default()
                                    },
                                    false,
                                    false,
                                    false,
                                    cx,
                                );
                            });
                        },
                    );
                    toggle_cols.push(
                        div()
                            .id("imm-depop-col")
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .tooltip(text_tooltip(t(lang, "depopTooltip")))
                            .child(
                                div()
                                    .text_size(px(FONT_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .truncate()
                                    .child(t(lang, "depopSwitch")),
                            )
                            .child(track)
                            .into_any_element(),
                    );
                }
            }
        }

        let show_filter = app.settings.dashboard_show_dac_filter && caps.has_dac_filter;
        let show_bal = app.settings.dashboard_show_balance && caps.has_dac_balance;
        let show_mic = app.settings.dashboard_show_mic_gain && caps.has_mic_gain;
        let extras = render_extra_controls_immersive(app, &dev, pal, cx);

        if !toggle_cols.is_empty() || show_filter || show_bal || show_mic || extras.is_some() {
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
                    .text_size(px(FONT_SECTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_primary)
                    .child(t(lang, "hardwareTitle")),
            );

            if !toggle_cols.is_empty() {
                let cols = toggle_cols.len().min(3) as u16;
                let mut toggle_grid = div()
                    .grid()
                    .grid_cols(cols)
                    .gap(px(18.0))
                    .pt(px(16.0))
                    .pb(px(18.0));
                for item in toggle_cols {
                    toggle_grid = toggle_grid.child(item);
                }
                hw_card = hw_card.child(toggle_grid);
            }

            // DAC Filter row (exact 3-col grid: col 1 = title+desc, col 2+3 = 5-pill segmented bar)
            if show_filter {
                let cur_f = hw.dac_filter.unwrap_or(DacFilter::FastLL);
                let filters: Vec<DacFilter> = if caps.dac_filters.is_empty() {
                    vec![
                        DacFilter::FastLL,
                        DacFilter::FastPC,
                        DacFilter::SlowLL,
                        DacFilter::SlowPC,
                        DacFilter::NonOS,
                    ]
                } else {
                    caps.dac_filters.clone()
                };
                let active_idx = filters.iter().position(|&f| f == cur_f).unwrap_or(0);
                let labels: Vec<(String, SharedString)> = filters
                    .iter()
                    .map(|&f| {
                        (
                            format!("imm-flt-{f:?}"),
                            SharedString::from(format_dac_filter_short(f)),
                        )
                    })
                    .collect();
                let entity = cx.entity().downgrade();
                let f_track = animated_pill_segmented(
                    "imm-flt-seg",
                    &labels,
                    active_idx,
                    true,
                    true,
                    false,
                    &app.anim,
                    pal,
                    move |idx, _, cx| {
                        if let Some(&f) = filters.get(idx) {
                            let _ = entity.update(cx, |this, cx| {
                                this.apply_hw_patch(
                                    HardwareControlsPatch {
                                        dac_filter: Some(f),
                                        ..Default::default()
                                    },
                                    false,
                                    false,
                                    false,
                                    cx,
                                );
                            });
                        }
                    },
                );
                hw_card = hw_card.child(
                    div()
                        .grid()
                        .grid_cols(3)
                        .gap(px(18.0))
                        .items_center()
                        .py(px(14.0))
                        .border_t_1()
                        .border_color(pal.border_subtle)
                        .child(
                            div()
                                .col_span(1)
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .text_size(px(FONT_CARD_TITLE))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .truncate()
                                        .child(t(lang, "dacFilter")),
                                )
                                .child(
                                    div()
                                        .text_size(px(FONT_SUB))
                                        .text_color(pal.text_secondary)
                                        .truncate()
                                        .child(format_dac_filter_desc(cur_f, lang)),
                                ),
                        )
                        .child(
                            div()
                                .col_span(2)
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .child(f_track),
                        ),
                );
            }

            // Channel Balance row (exact 3-col grid + tick marks behind track)
            if show_bal {
                let bal = hw.dac_balance.unwrap_or(0);
                let max_b = caps.balance_max.unwrap_or(30) as f32;
                let entity_bal = cx.entity().downgrade();
                let bal_text = if bal == 0 {
                    t(lang, "balanceCenter")
                } else if bal < 0 {
                    format!("L +{}", bal.abs())
                } else {
                    format!("R +{bal}")
                };
                hw_card = hw_card.child(
                    div()
                        .grid()
                        .grid_cols(3)
                        .gap(px(18.0))
                        .items_center()
                        .py(px(14.0))
                        .border_t_1()
                        .border_color(pal.border_subtle)
                        .child(
                            div()
                                .col_span(1)
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .truncate()
                                .text_size(px(FONT_SUB))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(t(lang, "balance")),
                        )
                        .child(
                            div()
                                .col_span(2)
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
                                .child(div().flex_1().child(interactive_slider_with_ticks(
                                    "imm-bal-slider",
                                    bal as f32,
                                    -max_b,
                                    max_b,
                                    1.0,
                                    pal,
                                    move |v, _, cx| {
                                        let _ = entity_bal.update(cx, |this, cx| {
                                            this.apply_hw_patch(
                                                HardwareControlsPatch {
                                                    dac_balance: Some(v.round() as i8),
                                                    ..Default::default()
                                                },
                                                false,
                                                false,
                                                true,
                                                cx,
                                            );
                                        });
                                    },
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
                                        .h(px(38.0))
                                        .min_w(px(72.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_center()
                                        .text_size(px(FONT_SUB))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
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
                                        .child(bal_text),
                                ),
                        ),
                );
            }

            // Mic Gain row (exact 3-col grid)
            if show_mic {
                let mic = hw.mic_gain_db.unwrap_or(0.0);
                let entity_mic = cx.entity().downgrade();
                let mic_str = if mic > 0.0 {
                    format!("+{mic:.1} dB")
                } else {
                    format!("{mic:.1} dB")
                };
                hw_card = hw_card.child(
                    div()
                        .grid()
                        .grid_cols(3)
                        .gap(px(18.0))
                        .items_center()
                        .pt(px(14.0))
                        .pb(px(2.0))
                        .border_t_1()
                        .border_color(pal.border_subtle)
                        .child(
                            div()
                                .col_span(1)
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .truncate()
                                .text_size(px(FONT_SUB))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(t(lang, "micGain")),
                        )
                        .child(
                            div()
                                .col_span(2)
                                .min_w(px(0.0))
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(div().flex_1().child(interactive_slider(
                                    "imm-mic-slider",
                                    mic,
                                    -15.0,
                                    15.0,
                                    0.5,
                                    None,
                                    pal,
                                    move |v, _, cx| {
                                        let _ = entity_mic.update(cx, |this, cx| {
                                            this.apply_hw_patch(
                                                HardwareControlsPatch {
                                                    mic_gain_db: Some(v),
                                                    ..Default::default()
                                                },
                                                false,
                                                false,
                                                true,
                                                cx,
                                            );
                                        });
                                    },
                                )))
                                .child(
                                    div()
                                        .id("imm-mic-reset")
                                        .cursor_pointer()
                                        .h(px(38.0))
                                        .min_w(px(72.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_center()
                                        .text_size(px(FONT_SUB))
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
                                        .child(mic_str),
                                ),
                        ),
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
                let active_count = hw
                    .bands
                    .iter()
                    .filter(|b| {
                        b.enabled && (b.gain.abs() >= 0.05 || b.filter_type != FilterType::PK)
                    })
                    .count();
                let band_summary = if en {
                    format!(
                        "{}/{} {}",
                        active_count,
                        hw.bands.len(),
                        t(lang, "bentoBandsActive")
                    )
                } else {
                    t(lang, "bentoPeqBypassed")
                };
                let preamp_str = if hw.global_gain_db > 0.0 {
                    format!("Preamp +{:.1} dB", hw.global_gain_db)
                } else {
                    format!("Preamp {:.1} dB", hw.global_gain_db)
                };
                let active_slot = if caps.peq_slots.len() > 1 {
                    caps.peq_slots
                        .iter()
                        .find(|s| s.value == hw.peq_slot as i32)
                        .map(|s| s.label.clone())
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
                    .pt(px(18.0))
                    .pb(px(20.0))
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(
                        div()
                            .flex()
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
                                            .child(t(lang, "peqTitle")),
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
                                        el.child(animated_toggle_switch(
                                            "imm-peq-switch",
                                            en,
                                            &app.anim,
                                            pal,
                                            cx.listener(move |this, next, _, cx| {
                                                this.toggle_peq_enabled(*next, cx);
                                            }),
                                        ))
                                    })
                                    .child(
                                        div()
                                            .id("imm-open-peq")
                                            .cursor_pointer()
                                            .h(px(38.0))
                                            .px(px(13.0))
                                            .rounded(px(RADIUS_CONTROL))
                                            .bg(pal.bg_elevated)
                                            .hover({
                                                let h = pal.bg_elevated_hover;
                                                let b = pal.border_strong;
                                                move |s| s.bg(h).border_color(b)
                                            })
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .text_size(px(FONT_SUB))
                                            .font_weight(FontWeight::MEDIUM)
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
                    .child(
                        div()
                            .id("imm-peq-preview-click")
                            .cursor_pointer()
                            .rounded(px(RADIUS_CONTROL))
                            .bg(pal.glass_recessed)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .hover({
                                let b = pal.accent.opacity(0.55);
                                move |s| s.border_color(b)
                            })
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.navigate_to(ActivePage::Peq, cx);
                            }))
                            .child(peq_mini_curve_canvas_ext(
                                hw.bands.clone(),
                                hw.global_gain_db,
                                en,
                                160.0,
                                true,
                                app.active_device()
                                    .and_then(|d| d.capabilities.as_ref())
                                    .is_some_and(|c| c.uses_shelf_slope()),
                                app.active_sample_rate(),
                                pal,
                            ))
                            .child(
                                div()
                                    .h(px(30.0))
                                    .px(px(12.0))
                                    .border_t_1()
                                    .border_color(pal.border_subtle)
                                    .bg(pal.bg_surface.opacity(0.55))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_size(px(FONT_MICRO))
                                    .text_color(pal.text_secondary)
                                    .child(band_summary)
                                    .when(caps.has_global_gain, |el| el.child(preamp_str))
                                    .when_some(active_slot, |el, slot| el.child(slot)),
                            ),
                    ),
                );
            }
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
        .scrollbar_inset_y(px(8.0))
        .scrollbar_right(px(2.0))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{cover_photo_geometry, immersive_layout_for_viewport};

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
        let compact = immersive_layout_for_viewport(600.0);
        let regular = immersive_layout_for_viewport(720.0);
        let tall = immersive_layout_for_viewport(1080.0);

        assert_eq!(compact.hero_height, 390.0);
        assert!((regular.hero_height - 417.6).abs() < 0.01);
        assert_eq!(tall.hero_height, 540.0);
        assert!(compact.hero_height < regular.hero_height);
        assert!(regular.hero_height < tall.hero_height);

        let regular_body_top = regular.hero_height - regular.body_overlap;
        assert!(regular_body_top > 390.0);
        assert!((regular.photo_layer_height - regular.hero_height - 168.0).abs() < 0.01);
        assert!(regular.backdrop_height > regular.photo_layer_height);
        assert!((regular.body_overlap - 25.056).abs() < 0.01);
    }
}
