use crate::smooth_scroll::SmoothScrollableElement;
use audioflow_core::model::{DacFilter, HardwareControlsPatch};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::app::{ActivePage, AudioFlowApp};
use crate::i18n::t;
use crate::theme::{
    AppPalette, CONTROL_HEIGHT, FONT_CAPTION, FONT_HERO, FONT_MICRO, FONT_MONO, FONT_SECTION,
    FONT_SUB, LINE_CAPTION, LINE_HERO, RADIUS_CARD, RADIUS_CONTROL, RADIUS_INNER, RADIUS_MINI,
    RADIUS_PILL,
};
use crate::views::dashboard_controls::{
    build_amp_control_items, build_balance_slider, build_dac_filter_segmented,
    build_mic_gain_slider, build_peq_preview_surface, format_balance_label, format_mic_gain_label,
    render_empty_device_state, render_photo_action_buttons,
};
use crate::views::dashboard_immersive::{
    device_meta_line, device_scheme_badge, render_extra_controls_immersive,
    render_format_popover_floating, render_headphones_popover_floating, render_luna_guide_card,
    render_profiles_popover_floating, render_soft_dsp_extras_card, render_soft_eq_card,
};
use crate::views::widgets::{
    animated_toggle_switch, animated_toggle_switch_visual, bento_media_backdrop_canvas, card_box,
    dac_filter_impulse_canvas_morph, device_vector_artwork_canvas, format_audio_format,
    format_dac_filter_desc, interactive_slider_full, lucide_icon, pill, pill_with_icon,
    soft_eq_status_badge, text_tooltip, volume_arc_canvas,
};

pub fn render(
    app: &AudioFlowApp,
    pal: &AppPalette,
    window: &mut Window,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let lang = app.lang();
    let viewport_w = f32::from(window.viewport_size().width);
    let workspace_w =
        viewport_w - crate::views::sidebar::target_sidebar_width(app.sidebar_collapsed, viewport_w);
    let stacked_hero = workspace_w < 820.0;
    let narrow_extras = workspace_w < 660.0;
    let Some(dev) = app.active_device().cloned() else {
        return render_empty_device_state("bento-empty-refresh", lang, pal, cx);
    };

    let ep_id = dev.endpoint_id.clone();
    let is_hw = dev.is_hardware_dac();
    let is_soft = dev.is_software_eq();
    let meta = device_meta_line(app, &dev, " · ", "FW v");
    let display_name = app.device_display_name(&dev);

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
                    format!("{} · AudioFlow DSP", t(lang, "softEqBadge")).into(),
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
        badges = badges.child(pill(
            t(lang, "systemAudio"),
            pal.badge_neutral_bg(),
            pal.text_secondary,
        ));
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
        let def_busy = app.default_device_saving;
        badges = badges.child(
            div()
                .id("bento-set-default")
                .flex_shrink_0()
                .h(px(26.0))
                .px(px(10.0))
                .rounded(px(RADIUS_PILL))
                .bg(pal.bg_elevated)
                .when(!def_busy, |el| {
                    let h = pal.bg_elevated_hover;
                    let a = pal.bg_surface_hover;
                    el.cursor_pointer()
                        .hover(move |s| s.bg(h))
                        .active(move |s| s.bg(a))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_default_device(ep_def.clone(), cx);
                        }))
                })
                .when(def_busy, |el| el.cursor_default().opacity(0.55))
                .border_1()
                .border_color(pal.border_subtle)
                .flex()
                .items_center()
                .gap(px(5.0))
                .text_size(px(FONT_MICRO))
                .line_height(px(LINE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .text_color(pal.text_primary)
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

    let active_prof_label: SharedString = app
        .active_profile_id
        .as_deref()
        .and_then(|id| app.profiles.iter().find(|p| p.id == id))
        .map(|p| SharedString::from(p.name.clone()))
        .unwrap_or_else(|| t(lang, "presetListTitle"));
    let active_hp_label: SharedString = app
        .active_headphone_for(&dev)
        .map(|hp| SharedString::from(hp.name.clone()))
        .unwrap_or_else(|| t(lang, "hpLibraryBtn"));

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
                .child(bento_media_backdrop_canvas(pal, stacked_hero, cx)),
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
    if let Some(media_actions) = render_photo_action_buttons(
        app,
        active_img.is_some(),
        "bento",
        12.0,
        12.0,
        28.0,
        10.0,
        12.0,
        None,
        pal,
        cx,
    ) {
        left_media = left_media.child(media_actions);
    }

    let hero_inner_w = (workspace_w.min(1440.0) - 32.0 - 2.0).max(280.0);
    let right_col_w = if stacked_hero {
        hero_inner_w
    } else {
        hero_inner_w * 0.5
    };
    let bento_format_popover_w = (right_col_w - 40.0).clamp(280.0, 560.0);

    let mut bottom_controls = div().flex().flex_col().gap(px(12.0)).child(
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w(px(124.0))
                    .child(
                        div()
                            .id("bento-headphones-btn")
                            .cursor_pointer()
                            .w_full()
                            .h(px(CONTROL_HEIGHT))
                            .px(px(12.0))
                            .rounded(px(RADIUS_CONTROL))
                            .bg(pal.bg_elevated)
                            .hover({
                                let h = pal.bg_elevated_hover;
                                let b = pal.border_strong;
                                move |s| s.bg(h).border_color(b)
                            })
                            .active({
                                let a = pal.bg_surface_hover;
                                move |s| s.bg(a)
                            })
                            .border_1()
                            .border_color(if app.headphones_menu_open {
                                pal.accent
                            } else {
                                pal.border_subtle
                            })
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .text_size(px(FONT_SUB))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_primary)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let opening = !this.headphones_menu_open;
                                this.close_all_popovers(cx);
                                this.headphones_menu_open = opening;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(lucide_icon(
                                        IconName::Headphones,
                                        14.0,
                                        pal.text_secondary,
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .truncate()
                                            .child(active_hp_label),
                                    ),
                            )
                            .child(lucide_icon(IconName::ChevronDown, 13.0, pal.text_muted)),
                    )
                    .when_some(
                        render_headphones_popover_floating(app, pal, false, CONTROL_HEIGHT, cx),
                        |el, pop| el.child(pop),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w(px(124.0))
                    .child(
                        div()
                            .id("bento-presets-btn")
                            .cursor_pointer()
                            .w_full()
                            .h(px(CONTROL_HEIGHT))
                            .px(px(12.0))
                            .rounded(px(RADIUS_CONTROL))
                            .bg(pal.bg_elevated)
                            .hover({
                                let h = pal.bg_elevated_hover;
                                let b = pal.border_strong;
                                move |s| s.bg(h).border_color(b)
                            })
                            .active({
                                let a = pal.bg_surface_hover;
                                move |s| s.bg(a)
                            })
                            .border_1()
                            .border_color(if app.profiles_menu_open {
                                pal.accent
                            } else {
                                pal.border_subtle
                            })
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .text_size(px(FONT_SUB))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_primary)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let opening = !this.profiles_menu_open;
                                this.close_all_popovers(cx);
                                this.profiles_menu_open = opening;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(lucide_icon(
                                        IconName::Bookmark,
                                        14.0,
                                        pal.text_secondary,
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .truncate()
                                            .child(active_prof_label),
                                    ),
                            )
                            .child(lucide_icon(IconName::ChevronDown, 13.0, pal.text_muted)),
                    )
                    .when_some(
                        render_profiles_popover_floating(
                            app,
                            pal,
                            !stacked_hero,
                            CONTROL_HEIGHT,
                            cx,
                        ),
                        |el, pop| el.child(pop),
                    ),
            )
            .child(
                div()
                    .id("bento-save-preset-btn")
                    .flex_shrink_0()
                    .cursor_pointer()
                    .h(px(CONTROL_HEIGHT))
                    .px(px(12.0))
                    .rounded(px(RADIUS_CONTROL))
                    .bg(pal.bg_elevated)
                    .hover({
                        let h = pal.bg_elevated_hover;
                        let b = pal.border_strong;
                        move |s| s.bg(h).border_color(b)
                    })
                    .active({
                        let a = pal.bg_surface_hover;
                        move |s| s.bg(a)
                    })
                    .border_1()
                    .border_color(pal.border_subtle)
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(FONT_SUB))
                    .font_weight(FontWeight::MEDIUM)
                    .whitespace_nowrap()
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
        let format_disabled = dev.supported_formats.is_empty() || app.format_saving;
        bottom_controls = bottom_controls.child(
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
                                .w_full()
                                .h(px(CONTROL_HEIGHT))
                                .px(px(13.0))
                                .rounded(px(RADIUS_CONTROL))
                                .bg(pal.bg_elevated)
                                .when(!format_disabled, |el| {
                                    let h = pal.bg_elevated_hover;
                                    let a = pal.bg_surface_hover;
                                    let b = pal.border_strong;
                                    el.cursor_pointer()
                                        .hover(move |s| s.bg(h).border_color(b))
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
                                    pal.border_subtle
                                })
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .font_family(FONT_MONO)
                                .text_size(px(FONT_SUB))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_primary)
                                .child(div().min_w(px(0.0)).truncate().child(cur_fmt))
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
                                Some(bento_format_popover_w),
                                CONTROL_HEIGHT,
                                cx,
                            ),
                            |el, pop| el.child(pop),
                        ),
                ),
        );
    }

    let right_info = div()
        .when(stacked_hero, |el| el.w_full())
        .when(!stacked_hero, |el| el.w(relative(0.5)).flex_none())
        .overflow_hidden()
        .px(px(20.0))
        .py(px(18.0))
        .flex()
        .flex_col()
        .justify_between()
        .gap(px(16.0))
        .child(
            div()
                .min_w(px(0.0))
                .overflow_hidden()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .id("bento-device-title")
                        .text_size(px(FONT_HERO))
                        .line_height(px(LINE_HERO))
                        .font_weight(FontWeight::BOLD)
                        .text_color(pal.text_primary)
                        .truncate()
                        .when(display_name.chars().count() > 20, |el| {
                            el.tooltip(text_tooltip(display_name.clone()))
                        })
                        .child(display_name),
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
        .child(bottom_controls);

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
    let safe_cap = app
        .active_safe_volume_cap_percent(&dev)
        .map(|pct| pct as f32 / 100.0);
    let ep_mute = ep_id.clone();
    let cur_muted = dev.muted;
    let entity_vol = cx.entity().downgrade();
    let entity_vol_commit = cx.entity().downgrade();
    let ep_vol = ep_id.clone();
    let ep_vol_commit = ep_id.clone();

    let has_bal = app.settings.dashboard_show_balance
        && dev.capabilities.as_ref().is_some_and(|c| c.has_dac_balance)
        && app.draft_hw.is_some();

    let mut vol_body = div()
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
        );

    if has_bal {
        if let (Some(caps), Some(hw)) = (dev.capabilities.as_ref(), app.draft_hw.as_ref()) {
            let bal = hw.dac_balance.unwrap_or(0);
            let max_b = caps.balance_max.unwrap_or(30) as f32;
            vol_body = vol_body.child(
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
                                    .min_w(px(64.0))
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(RADIUS_MINI))
                                    .hover({
                                        let h = pal.subtle_hover_bg();
                                        move |s| s.bg(h)
                                    })
                                    .text_right()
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
                            .child(div().flex_1().child(build_balance_slider(
                                "bento-bal-slider",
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
                            ),
                    ),
            );
        }
    }

    let vol_card = card_box(pal)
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
        .child(vol_body);

    // Card 2: Power & Amp
    let mut row2 = div()
        .flex()
        .flex_wrap()
        .items_stretch()
        .gap(px(12.0))
        .child(vol_card);

    if app.settings.dashboard_show_amp {
        if let (Some(caps), Some(hw)) = (dev.capabilities.as_ref(), app.draft_hw.as_ref()) {
            let amp_items = build_amp_control_items(app, &dev, caps, hw, false, pal, cx);
            if !amp_items.is_empty() {
                let mut rows_box = div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(12.0));

                for item in amp_items {
                    let label_el = div()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(FONT_SUB))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(item.label);
                    if let Some(row_id) = item.row_id {
                        let mut row = div()
                            .id(row_id)
                            .min_h(px(38.0))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(label_el)
                            .child(item.control);
                        if let Some(tip) = item.tooltip {
                            row = row.tooltip(text_tooltip(tip));
                        }
                        rows_box = rows_box.child(row);
                    } else {
                        rows_box = rows_box.child(
                            div()
                                .min_h(px(38.0))
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .child(label_el)
                                .child(item.control),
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
                let f_track = build_dac_filter_segmented(app, caps, cur_f, false, pal, cx).w_full();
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
                                        .flex_shrink_0()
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
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .text_right()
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
            let card_title = if show_peq && show_mic {
                t(lang, "bentoPeqMic")
            } else if show_peq {
                if caps.uses_soft_eq_peq() {
                    t(lang, "peqTitleSoft")
                } else {
                    t(lang, "peqTitle")
                }
            } else {
                t(lang, "micGain")
            };

            let peq_busy = app.peq_saving || app.switching_slot || app.peq_toggling_enabled;
            let active_slot = if caps.peq_slots.len() > 1 {
                caps.peq_slots
                    .iter()
                    .find(|s| s.value == hw.peq_slot as i32)
                    .map(|s| s.label.clone())
            } else {
                None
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
                .gap(px(12.0))
                .child(
                    div()
                        .h(px(30.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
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
                                        .min_w(px(0.0))
                                        .truncate()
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
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .when(caps.has_peq_toggle, |e| {
                                        if peq_busy {
                                            e.child(
                                                animated_toggle_switch_visual(
                                                    "bento-peq-switch",
                                                    en,
                                                    &app.anim,
                                                    pal,
                                                )
                                                .opacity(0.5),
                                            )
                                        } else {
                                            e.child(animated_toggle_switch(
                                                "bento-peq-switch",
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
                                            .id("bento-open-peq")
                                            .cursor_pointer()
                                            .w(px(32.0))
                                            .h(px(32.0))
                                            .rounded(px(RADIUS_PILL))
                                            .bg(pal.bg_elevated)
                                            .hover({
                                                let h = pal.bg_elevated_hover;
                                                let b = pal.accent;
                                                move |s| s.bg(h).border_color(b)
                                            })
                                            .active({
                                                let a = pal.bg_surface_hover;
                                                move |s| s.bg(a)
                                            })
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .tooltip(text_tooltip(t(lang, "bentoOpenPeqConsole")))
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
                peq_card = peq_card.child(build_peq_preview_surface(
                    "bento-peq-preview-click",
                    app,
                    caps,
                    hw,
                    if show_mic { 108.0 } else { 148.0 },
                    false,
                    RADIUS_INNER,
                    pal.bg_canvas,
                    active_slot,
                    pal,
                    cx,
                ));
            }

            if show_mic {
                let mic = hw.mic_gain_db.unwrap_or(0.0);
                peq_card = peq_card.child(
                    div()
                        .mt_auto()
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
                                        .min_w(px(64.0))
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(RADIUS_MINI))
                                        .hover({
                                            let h = pal.subtle_hover_bg();
                                            move |s| s.bg(h)
                                        })
                                        .text_right()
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
                                ),
                        )
                        .child(build_mic_gain_slider("bento-mic-slider", mic, pal, cx)),
                );
            }

            row3 = row3.child(peq_card);
        }
    }

    if has_row3 {
        root_col = root_col.child(row3);
    }

    if let Some(ex) =
        render_extra_controls_immersive(app, &dev, pal, false, false, narrow_extras, cx)
    {
        root_col = root_col.child(card_box(pal).py(px(6.0)).child(ex));
    }

    if app.settings.dashboard_show_peq {
        if let Some(soft_dsp_card) =
            render_soft_dsp_extras_card(app, &dev, pal, None, narrow_extras, cx)
        {
            root_col = root_col.child(soft_dsp_card);
        }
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
