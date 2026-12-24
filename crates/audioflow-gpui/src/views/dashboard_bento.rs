use crate::smooth_scroll::SmoothScrollableElement;
use audioflow_core::model::{DacFilter, DacWorkMode, FilterType, GainMode, HardwareControlsPatch};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::app::{ActivePage, AudioFlowApp};
use crate::i18n::t;
use crate::theme::{AppPalette, CONTROL_HEIGHT, FONT_CAPTION, FONT_CARD_TITLE, FONT_MONO, FONT_SECTION, FONT_SUB, FONT_BODY, FONT_MICRO, RADIUS_CARD, RADIUS_CONTROL, RADIUS_INNER, RADIUS_MINI, RADIUS_PILL, FONT_HERO};
use crate::views::dashboard_immersive::{
    device_meta_line, device_scheme_badge, render_extra_controls_immersive,
    render_format_popover_floating, render_luna_guide_card, render_profiles_popover_floating,
    render_soft_eq_card,
};
use crate::views::widgets::{
    action_btn, animated_pill_segmented, animated_toggle_switch, bento_media_backdrop_canvas,
    card_box, dac_filter_impulse_canvas_morph, device_vector_artwork_canvas, format_audio_format,
    format_dac_filter_desc, format_dac_filter_short, format_gain_mode, format_work_mode,
    glass_pill_btn, interactive_slider, interactive_slider_full, lucide_icon,
    peq_mini_curve_canvas_ext, pill, pill_with_icon, soft_eq_status_badge, text_tooltip,
    volume_arc_canvas,
};

pub fn render(
    app: &AudioFlowApp,
    pal: &AppPalette,
    window: &mut Window,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let lang = app.lang();
    let stacked_hero = f32::from(window.viewport_size().width) < 1020.0;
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
                action_btn("bento-empty-refresh", t(lang, "refresh"), true, pal).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.refresh_devices(cx);
                    }),
                ),
            )
            .into_any_element();
    };

    let ep_id = dev.endpoint_id.clone();
    let is_hw = dev.is_hardware_dac();
    let is_soft = dev.is_software_eq();
    let meta = device_meta_line(app, &dev, " · ", "FW ");

    let mut badges = div().flex().flex_wrap().items_center().gap(px(8.0));
    if is_hw {
        if let Some(scheme) = device_scheme_badge(&dev) {
            badges = badges.child(pill_with_icon(
                IconName::Cpu,
                scheme,
                pal.accent_soft,
                pal.accent,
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
        badges = badges.child(pill_with_icon(
            IconName::SlidersVertical,
            label,
            bg,
            fg,
        ));
    } else {
        let sys_bg: Hsla = if pal.dark {
            rgba(0xffffff17).into()
        } else {
            rgba(0x0f172a12).into()
        };
        badges = badges.child(pill(t(lang, "systemAudio"), sys_bg, pal.text_secondary));
    }

    if dev.is_default {
        badges = badges.child(pill_with_icon(
            IconName::Check,
            t(lang, "defaultDevice"),
            pal.ok_soft,
            pal.ok,
        ));
    } else {
        let ep_def = ep_id.clone();
        badges = badges.child(
            div()
                .id("bento-set-default")
                .cursor_pointer()
                .h(px(26.0))
                .px(px(10.0))
                .rounded(px(RADIUS_PILL))
                .bg(pal.bg_elevated)
                .hover({
                    let h = pal.bg_elevated_hover;
                    move |s| s.bg(h)
                })
                .border_1()
                .border_color(pal.border_subtle)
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
        badges = badges.child(pill(t(lang, "hwSaving"), pal.accent_soft, pal.accent));
    }

    let watermark = dev
        .capabilities
        .as_ref()
        .map(|c| c.driver_name.to_ascii_uppercase())
        .unwrap_or_else(|| "AUDIO OUTPUT".into());

    let active_prof_label = app
        .active_profile_id
        .as_deref()
        .and_then(|id| app.profiles.iter().find(|p| p.id == id))
        .map(|p| p.name.clone())
        .unwrap_or_else(|| t(lang, "presetListTitle"));

    // 1. Top Split Hero Card (exact `.hero-card`: 50/50 split, min-height 236px, radius 18px)
    let mut left_media = div()
        .id("bento-hero-media-hover")
        .relative()
        .when(stacked_hero, |el| {
            el.w_full()
                .min_h(px(216.0))
                .rounded_t(px(RADIUS_CARD - 1.0))
                .border_b_1()
        })
        .when(!stacked_hero, |el| {
            el.w(relative(0.5))
                .flex_none()
                .min_h(px(248.0))
                .rounded_l(px(RADIUS_CARD - 1.0))
                .border_r_1()
        })
        .border_color(pal.border_subtle)
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .on_hover(cx.listener(|this, &hovered, _, cx| {
            if this.hero_media_hovered != hovered {
                this.hero_media_hovered = hovered;
                cx.notify();
            }
        }))
        .child(
            div()
                .absolute()
                .inset_0()
                .child(bento_media_backdrop_canvas(pal, cx)),
        );

    let active_img = app.active_device_image_path();
    if let Some(img_path) = &active_img {
        left_media = left_media.child(
            img(img_path.clone())
                .w_full()
                .h_full()
                .when(stacked_hero, |el| el.rounded_t(px(RADIUS_CARD - 1.0)))
                .when(!stacked_hero, |el| el.rounded_l(px(RADIUS_CARD - 1.0)))
                .object_fit(ObjectFit::Cover),
        );
    } else {
        left_media = left_media
            .child(
                div()
                    .relative()
                    .p(px(14.0))
                    .child(device_vector_artwork_canvas(
                        dev.art_kind,
                        pal,
                        320.0,
                        160.0,
                    )),
            )
            .child(
                div()
                    .absolute()
                    .left(px(14.0))
                    .bottom(px(12.0))
                    .text_size(px(FONT_MICRO))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted.opacity(0.85))
                    .child(watermark),
            );
    }

    // Hover-revealed bottom-right photo upload action matching `.hero-media-actions`
    let media_reveal = app.anim.sample(
        "hero-photo-actions",
        if app.hero_media_hovered { 1.0 } else { 0.0 },
        200,
    );
    if media_reveal > 0.01 {
        let mut media_actions = div()
            .absolute()
            .right(px(12.0))
            .bottom(px(12.0 - (1.0 - media_reveal) * 6.0))
            .opacity(media_reveal)
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                glass_pill_btn("bento-upload-photo", pal, None)
                    .h(px(28.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .text_size(px(FONT_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_primary)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.upload_custom_device_image(cx);
                    }))
                    .child(lucide_icon(IconName::Image, 12.0, pal.text_primary))
                    .child(t(lang, "devicePhotoUpload")),
            );
        if active_img.is_some() {
            media_actions = media_actions.child(
                glass_pill_btn("bento-reset-photo", pal, None)
                    .w(px(28.0))
                    .h(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .tooltip(text_tooltip(t(lang, "devicePhotoReset")))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reset_custom_device_image(cx);
                    }))
                    .child(lucide_icon(IconName::RotateCcw, 12.0, pal.text_primary)),
            );
        }
        left_media = left_media.child(media_actions);
    }

    let mut right_info = div()
        .when(stacked_hero, |el| el.w_full())
        .when(!stacked_hero, |el| el.w(relative(0.5)).flex_none())
        .overflow_hidden()
        .px(px(20.0))
        .py(px(18.0))
        .flex()
        .flex_col()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .min_w(px(0.0))
                .overflow_hidden()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(FONT_HERO))
                        .line_height(px(42.0))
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
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .relative()
                        .child(
                            div()
                                .id("bento-presets-btn")
                                .cursor_pointer()
                                .h(px(36.0))
                                .px(px(13.0))
                                .rounded(px(RADIUS_CONTROL))
                                .bg(pal.bg_elevated)
                                .hover({
                                    let h = pal.bg_elevated_hover;
                                    let b = pal.border_strong;
                                    move |s| s.bg(h).border_color(b)
                                })
                                .border_1()
                                .border_color(if app.profiles_menu_open {
                                    pal.accent
                                } else {
                                    pal.border_subtle
                                })
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_size(px(FONT_SUB))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_primary)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let opening = !this.profiles_menu_open;
                                    this.close_all_popovers(cx);
                                    this.profiles_menu_open = opening;
                                    cx.notify();
                                }))
                                .child(lucide_icon(IconName::Bookmark, 14.0, pal.text_secondary))
                                .child(active_prof_label)
                                .child(lucide_icon(IconName::ChevronDown, 13.0, pal.text_muted)),
                        )
                        .when_some(
                            render_profiles_popover_floating(app, pal, false, 36.0, cx),
                            |el, pop| el.child(pop),
                        ),
                )
                .child(
                    div()
                        .id("bento-save-preset-btn")
                        .cursor_pointer()
                        .h(px(36.0))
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
                        .gap(px(6.0))
                        .text_size(px(FONT_SUB))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_primary)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_all_popovers(cx);
                            this.open_profile_modal(None, window, cx);
                        }))
                        .child(lucide_icon(
                            IconName::BookmarkPlus,
                            14.0,
                            pal.text_secondary,
                        ))
                        .child(t(lang, "newProfile")),
                ),
        );

    if app.settings.dashboard_show_format {
        let cur_fmt = dev
            .current_format
            .map(format_audio_format)
            .unwrap_or_else(|| "—".into());
        right_info = right_info.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(FONT_SUB))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(t(lang, "formatLabel")),
                )
                .child(
                    div()
                        .relative()
                        .w_full()
                        .child(
                            div()
                                .id("bento-format-trigger")
                                .cursor_pointer()
                                .w_full()
                                .h(px(CONTROL_HEIGHT))
                                .px(px(13.0))
                                .rounded(px(RADIUS_CONTROL))
                                .bg(pal.bg_elevated)
                                .hover({
                                    let h = pal.bg_elevated_hover;
                                    let b = pal.border_strong;
                                    move |s| s.bg(h).border_color(b)
                                })
                                .border_1()
                                .border_color(if app.format_menu_open {
                                    pal.accent
                                } else {
                                    pal.border_subtle
                                })
                                .flex()
                                .items_center()
                                .justify_between()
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
                            render_format_popover_floating(app, &dev, pal, None, CONTROL_HEIGHT, cx),
                            |el, pop| el.child(pop),
                        ),
                ),
        );
    }

    let hero_card = card_box(pal)
        .p(px(0.0))
        .when(stacked_hero, |el| el.flex().flex_col())
        .when(!stacked_hero, |el| el.flex())
        .child(left_media)
        .child(right_info);

    let mut root_col = div()
        .w_full()
        .max_w(px(1440.0))
        .px(px(16.0))
        .pt(px(12.0))
        .pb(px(16.0))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(hero_card);

    if let Some(luna) = render_luna_guide_card(app, &dev, pal, None, cx) {
        root_col = root_col.child(luna);
    }

    // 2. Adaptive 2x2 Bento Grid (exact `.bento-grid`: gap 12px)
    let vol_pct = (dev.volume * 100.0).round() as i32;
    let anim_vol_pct = app.anim.sample("bento-vol-arc", vol_pct as f32, 180);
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

    let has_bal = app.settings.dashboard_show_balance
        && dev.capabilities.as_ref().is_some_and(|c| c.has_dac_balance)
        && app.draft_hw.is_some();

    // Card 1: Volume & Balance
    let mut vol_card = card_box(pal)
        .flex_1()
        .min_w(px(280.0))
        .overflow_hidden()
        .px(px(20.0))
        .pt(px(16.0))
        .pb(px(18.0))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .h(px(30.0))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(lucide_icon(IconName::Volume2, 17.0, pal.text_primary))
                        .child(
                            div()
                                .text_size(px(FONT_SECTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(if has_bal {
                                    t(lang, "bentoVolumeBalance")
                                } else {
                                    t(lang, "volumeLabel")
                                }),
                        ),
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
                }),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .child(
                            div()
                                .id("bento-mute-btn")
                                .cursor_pointer()
                                .w(px(30.0))
                                .h(px(30.0))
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
                                    18.0,
                                    if cur_muted {
                                        pal.text_muted
                                    } else {
                                        pal.text_secondary
                                    },
                                )),
                        )
                        .child(div().flex_1().child(interactive_slider_full(
                            "bento-vol-slider",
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
                        )))
                        .child(volume_arc_canvas(anim_vol_pct, vol_pct, cur_muted, pal)),
                ),
        );

    if has_bal {
        if let (Some(caps), Some(hw)) = (dev.capabilities.as_ref(), app.draft_hw.as_ref()) {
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
            vol_card = vol_card.child(
                div()
                    .pt(px(12.0))
                    .border_t_1()
                    .border_color(pal.border_subtle)
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(FONT_SUB))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(t(lang, "balance")),
                            )
                            .child(
                                div()
                                    .id("bento-bal-reset")
                                    .cursor_pointer()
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
                                    .child(bal_text),
                            ),
                    )
                    .child(
                        div()
                            .h(px(32.0))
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
                            .child(div().flex_1().child(interactive_slider(
                                "bento-bal-slider",
                                bal as f32,
                                -max_b,
                                max_b,
                                1.0,
                                None,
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
                            ),
                    ),
            );
        }
    }

    // Card 2: Power & Amp
    let mut row2 = div()
        .flex()
        .flex_wrap()
        .items_stretch()
        .gap(px(12.0))
        .child(vol_card);

    if app.settings.dashboard_show_amp {
        if let (Some(caps), Some(hw)) = (dev.capabilities.as_ref(), app.draft_hw.as_ref()) {
            let has_amp = caps.has_gain_mode
                || caps.has_dac_work_mode
                || caps.has_led_switch
                || caps.has_dre_switch
                || caps.has_depop_switch;
            if has_amp {
                let mut rows_box = div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(12.0));

                if caps.has_gain_mode {
                    if let Some(cur) = hw.gain_mode {
                        let modes: Vec<GainMode> = if caps.has_medium_gain {
                            vec![GainMode::Low, GainMode::Medium, GainMode::High]
                        } else {
                            vec![GainMode::Low, GainMode::High]
                        };
                        let seg_w = if modes.len() == 3 { 280.0 } else { 224.0 };
                        let active_idx = modes.iter().position(|&m| m == cur).unwrap_or(0);
                        let labels: Vec<(String, SharedString)> = modes
                            .iter()
                            .map(|&m| {
                                (
                                    format!("bento-gain-{m:?}"),
                                    SharedString::from(format_gain_mode(m, lang)),
                                )
                            })
                            .collect();
                        let entity = cx.entity().downgrade();
                        let track = animated_pill_segmented(
                            "bento-gain-seg",
                            &labels,
                            active_idx,
                            false,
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
                        )
                        .w(px(seg_w))
                        .max_w_full();
                        rows_box = rows_box.child(
                            div()
                                .min_h(px(38.0))
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .min_w(px(0.0))
                                        .truncate()
                                        .text_size(px(FONT_SUB))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(t(lang, "gainMode")),
                                )
                                .child(track),
                        );
                    }
                }

                if caps.has_dac_work_mode {
                    if let Some(cur) = hw.dac_work_mode {
                        let labels = vec![
                            (
                                "bento-wm-ab".into(),
                                SharedString::from(format_work_mode(
                                    DacWorkMode::ClassAB,
                                    &dev,
                                    lang,
                                )),
                            ),
                            (
                                "bento-wm-h".into(),
                                SharedString::from(format_work_mode(
                                    DacWorkMode::ClassH,
                                    &dev,
                                    lang,
                                )),
                            ),
                        ];
                        let entity = cx.entity().downgrade();
                        let track = animated_pill_segmented(
                            "bento-wm-seg",
                            &labels,
                            if cur == DacWorkMode::ClassH { 1 } else { 0 },
                            false,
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
                        )
                        .w(px(224.0))
                        .max_w_full();
                        rows_box = rows_box.child(
                            div()
                                .min_h(px(38.0))
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .min_w(px(0.0))
                                        .truncate()
                                        .text_size(px(FONT_SUB))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(t(lang, "dacWorkMode")),
                                )
                                .child(track),
                        );
                    }
                }

                if caps.has_led_switch {
                    if let Some(cur) = hw.led_enabled {
                        let labels = vec![
                            (
                                "bento-led-off".into(),
                                SharedString::from(t(lang, "ledOff")),
                            ),
                            ("bento-led-on".into(), SharedString::from(t(lang, "ledOn"))),
                        ];
                        let entity = cx.entity().downgrade();
                        let track = animated_pill_segmented(
                            "bento-led-seg",
                            &labels,
                            if cur { 1 } else { 0 },
                            false,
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
                        )
                        .w(px(224.0))
                        .max_w_full();
                        rows_box = rows_box.child(
                            div()
                                .id("bento-led-row")
                                .min_h(px(38.0))
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .tooltip(text_tooltip(t(lang, "ledEnableTooltip")))
                                .child(
                                    div()
                                        .min_w(px(0.0))
                                        .truncate()
                                        .text_size(px(FONT_SUB))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(t(lang, "ledIndicator")),
                                )
                                .child(track),
                        );
                    }
                }

                if caps.has_dre_switch {
                    if let Some(cur) = hw.dre_enabled {
                        let labels = vec![
                            (
                                "bento-dre-off".into(),
                                SharedString::from(t(lang, "ledOff")),
                            ),
                            ("bento-dre-on".into(), SharedString::from(t(lang, "ledOn"))),
                        ];
                        let entity = cx.entity().downgrade();
                        let track = animated_pill_segmented(
                            "bento-dre-seg",
                            &labels,
                            if cur { 1 } else { 0 },
                            false,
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
                        )
                        .w(px(224.0))
                        .max_w_full();
                        rows_box = rows_box.child(
                            div()
                                .id("bento-dre-row")
                                .min_h(px(38.0))
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .tooltip(text_tooltip(t(lang, "dreTooltip")))
                                .child(
                                    div()
                                        .min_w(px(0.0))
                                        .truncate()
                                        .text_size(px(FONT_SUB))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(t(lang, "dreSwitch")),
                                )
                                .child(track),
                        );
                    }
                }

                if caps.has_depop_switch {
                    if let Some(cur) = hw.depop_enabled {
                        let labels = vec![
                            (
                                "bento-depop-off".into(),
                                SharedString::from(t(lang, "ledOff")),
                            ),
                            (
                                "bento-depop-on".into(),
                                SharedString::from(t(lang, "ledOn")),
                            ),
                        ];
                        let entity = cx.entity().downgrade();
                        let track = animated_pill_segmented(
                            "bento-depop-seg",
                            &labels,
                            if cur { 1 } else { 0 },
                            false,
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
                        )
                        .w(px(224.0))
                        .max_w_full();
                        rows_box = rows_box.child(
                            div()
                                .id("bento-depop-row")
                                .min_h(px(38.0))
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .tooltip(text_tooltip(t(lang, "depopTooltip")))
                                .child(
                                    div()
                                        .min_w(px(0.0))
                                        .truncate()
                                        .text_size(px(FONT_SUB))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(t(lang, "depopSwitch")),
                                )
                                .child(track),
                        );
                    }
                }

                let amp_card = card_box(pal)
                    .flex_1()
                    .min_w(px(280.0))
                    .overflow_hidden()
                    .px(px(20.0))
                    .pt(px(16.0))
                    .pb(px(18.0))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(
                        div()
                            .h(px(30.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(lucide_icon(IconName::Power, 17.0, pal.text_primary))
                            .child(
                                div()
                                    .text_size(px(FONT_SECTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(t(lang, "bentoPowerAmp")),
                            ),
                    )
                    .child(rows_box);

                row2 = row2.child(amp_card);
            }
        }
    }
    root_col = root_col.child(row2);

    // 3. Row 3: DAC Digital Filter Card + PEQ & Mic Card
    let mut row3 = div().flex().flex_wrap().items_stretch().gap(px(12.0));
    let mut has_row3 = false;

    if app.settings.dashboard_show_dac_filter {
        if let (Some(caps), Some(hw)) = (dev.capabilities.as_ref(), app.draft_hw.as_ref()) {
            if caps.has_dac_filter {
                has_row3 = true;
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
                            format!("bento-flt-{f:?}"),
                            SharedString::from(format_dac_filter_short(f)),
                        )
                    })
                    .collect();
                let entity = cx.entity().downgrade();
                let f_track = animated_pill_segmented(
                    "bento-flt-seg",
                    &labels,
                    active_idx,
                    false,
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
                )
                .h(px(40.0))
                .w_full();
                let (prev_f, cur_morph_f, morph_t) = app.anim.sample_filter_morph(cur_f);

                row3 = row3.child(
                    card_box(pal)
                        .flex_1()
                        .min_w(px(280.0))
                        .overflow_hidden()
                        .px(px(20.0))
                        .pt(px(16.0))
                        .pb(px(18.0))
                        .flex()
                        .flex_col()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .h(px(30.0))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(lucide_icon(
                                            IconName::Activity,
                                            17.0,
                                            pal.text_primary,
                                        ))
                                        .child(
                                            div()
                                                .text_size(px(FONT_SECTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(t(lang, "dacFilter")),
                                        ),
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
                                .rounded(px(RADIUS_INNER))
                                .bg(pal.bg_canvas)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .overflow_hidden()
                                .child(dac_filter_impulse_canvas_morph(
                                    prev_f,
                                    cur_morph_f,
                                    morph_t,
                                    pal,
                                )),
                        )
                        .child(div().min_h(px(56.0)).flex().items_end().child(f_track)),
                );
            }
        }
    }

    if let (Some(caps), Some(hw)) = (dev.capabilities.as_ref(), app.draft_hw.as_ref()) {
        let show_peq = app.settings.dashboard_show_peq && caps.peq_bands > 0;
        let show_mic = app.settings.dashboard_show_mic_gain && caps.has_mic_gain;
        if show_peq || show_mic {
            has_row3 = true;
            let en = hw.peq_enabled;
            let active_count = hw
                .bands
                .iter()
                .filter(|b| b.enabled && (b.gain.abs() >= 0.05 || b.filter_type != FilterType::PK))
                .count();
            let card_title = if show_peq && show_mic {
                t(lang, "bentoPeqMic")
            } else if show_peq {
                t(lang, "peqTitle")
            } else {
                t(lang, "micGain")
            };

            let mut peq_card = card_box(pal)
                .flex_1()
                .min_w(px(280.0))
                .overflow_hidden()
                .px(px(20.0))
                .pt(px(16.0))
                .pb(px(18.0))
                .flex()
                .flex_col()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .h(px(30.0))
                        .flex()
                        .items_center()
                        .justify_between()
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
                                        .child(card_title),
                                )
                                .when(show_peq && app.is_peq_dirty(), |el| {
                                    el.child(pill(
                                        t(lang, "bentoUnsavedShort"),
                                        pal.warn_soft,
                                        pal.warn,
                                    ))
                                }),
                        )
                        .when(show_peq, |el| {
                            el.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .when(caps.has_peq_toggle, |e| {
                                        e.child(animated_toggle_switch(
                                            "bento-peq-switch",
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
                                            .id("bento-open-peq")
                                            .cursor_pointer()
                                            .w(px(32.0))
                                            .h(px(32.0))
                                            .rounded(px(RADIUS_PILL))
                                            .bg(pal.bg_elevated)
                                            .hover({
                                                let b = pal.accent;
                                                move |s| s.border_color(b)
                                            })
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.navigate_to(ActivePage::Peq, cx);
                                            }))
                                            .child(lucide_icon(
                                                IconName::ArrowUpRight,
                                                15.0,
                                                pal.text_primary,
                                            )),
                                    ),
                            )
                        }),
                );

            if show_peq {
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
                peq_card = peq_card.child(
                    div()
                        .id("bento-peq-preview-click")
                        .cursor_pointer()
                        .rounded(px(RADIUS_INNER))
                        .bg(pal.bg_canvas)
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
                            108.0,
                            false,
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
                                .when(caps.has_global_gain, |el| el.child(preamp_str)),
                        ),
                );
            }

            if show_mic {
                let mic = hw.mic_gain_db.unwrap_or(0.0);
                let entity_mic = cx.entity().downgrade();
                let mic_str = if mic > 0.0 {
                    format!("+{mic:.1} dB")
                } else {
                    format!("{mic:.1} dB")
                };
                peq_card = peq_card.child(
                    div()
                        .min_h(px(56.0))
                        .flex()
                        .flex_col()
                        .justify_end()
                        .gap(px(4.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(FONT_SUB))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(t(lang, "micGain")),
                                )
                                .child(
                                    div()
                                        .id("bento-mic-reset")
                                        .cursor_pointer()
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
                                        .child(mic_str),
                                ),
                        )
                        .child(interactive_slider(
                            "bento-mic-slider",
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
                        )),
                );
            }

            row3 = row3.child(peq_card);
        }
    }

    if has_row3 {
        root_col = root_col.child(row3);
    }

    if let Some(ex) = render_extra_controls_immersive(app, &dev, pal, cx) {
        root_col = root_col.child(card_box(pal).py(px(6.0)).child(ex));
    }

    if app.settings.dashboard_show_peq {
        if let Some(soft_eq_card) = render_soft_eq_card(app, &dev, pal, None, cx) {
            root_col = root_col.child(soft_eq_card);
        }
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .child(root_col)
        .overflow_y_smooth_scrollbar()
        .id("bento-scroll")
        .scrollbar_inset_y(px(8.0))
        .scrollbar_right(px(2.0))
        .into_any_element()
}
