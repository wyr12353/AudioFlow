use audioflow_core::model::{
    DacFilter, DacWorkMode, DriverCapabilities, FilterType, GainMode, HardwareControlsPatch,
    HardwareState, UnifiedDevice,
};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::app::{ActiveModal, ActivePage, AudioFlowApp};
use crate::i18n::t;
use crate::theme::{AppPalette, FONT_BODY, FONT_CAPTION, FONT_MICRO, FONT_MONO};
use crate::views::widgets::{
    action_btn_opts, animated_pill_segmented, format_dac_filter_short, format_gain_mode,
    format_work_mode, glass_pill_btn, interactive_slider, interactive_slider_with_ticks,
    lucide_icon, peq_mini_curve_canvas_ext, text_tooltip, BlurBackdrop,
};

/// Shared empty state shown in both Bento and Immersive dashboards when no audio device is available.
pub(crate) fn render_empty_device_state(
    btn_id: &'static str,
    busy: bool,
    lang: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    div()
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
            action_btn_opts(btn_id, t(lang, "refresh"), true, busy, pal).when(!busy, |el| {
                el.on_click(cx.listener(|this, _, _, cx| {
                    this.refresh_devices(cx);
                }))
            }),
        )
        .into_any_element()
}

/// Shared hover-revealed bottom-right photo upload & reset buttons for Bento and Immersive heroes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_photo_action_buttons(
    app: &AudioFlowApp,
    visible: bool,
    has_custom_img: bool,
    pfx: &'static str,
    right_px: f32,
    bottom_px: f32,
    btn_h: f32,
    px_pad: f32,
    icon_sz: f32,
    backdrop: Option<BlurBackdrop>,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> Option<Div> {
    let reveal = app
        .anim
        .sample("hero-photo-actions", if visible { 1.0 } else { 0.0 }, 200);
    if reveal <= 0.01 {
        return None;
    }
    let lang = app.lang();
    let mut actions = div()
        .absolute()
        .right(px(right_px))
        .bottom(px(bottom_px - (1.0 - reveal) * 6.0))
        .opacity(reveal)
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            glass_pill_btn(
                SharedString::from(format!("{pfx}-upload-photo")),
                pal,
                backdrop.clone(),
            )
            .h(px(btn_h))
            .px(px(px_pad))
            .flex()
            .items_center()
            .gap(px(5.0))
            .text_size(px(FONT_CAPTION))
            .font_weight(FontWeight::MEDIUM)
            .text_color(pal.text_primary)
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_all_popovers(cx);
                this.open_modal(ActiveModal::DevicePhotoPicker, cx);
            }))
            .child(lucide_icon(IconName::Image, icon_sz, pal.text_primary))
            .child(t(lang, "devicePhotoUpload")),
        );

    if has_custom_img {
        actions = actions.child(
            glass_pill_btn(
                SharedString::from(format!("{pfx}-reset-photo")),
                pal,
                backdrop,
            )
            .w(px(btn_h))
            .h(px(btn_h))
            .flex()
            .items_center()
            .justify_center()
            .tooltip(text_tooltip(t(lang, "devicePhotoReset")))
            .on_click(cx.listener(|this, _, _, cx| {
                this.reset_custom_device_image(cx);
            }))
            .child(lucide_icon(IconName::RotateCcw, icon_sz, pal.text_primary)),
        );
    }
    Some(actions)
}

/// Shared DAC digital filter segmented selector for both Bento and Immersive dashboards.
pub(crate) fn build_dac_filter_segmented(
    app: &AudioFlowApp,
    caps: &DriverCapabilities,
    cur_f: DacFilter,
    glass: bool,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> Div {
    let pfx = if glass { "imm" } else { "bento" };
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
                format!("{pfx}-flt-{f:?}"),
                SharedString::from(format_dac_filter_short(f)),
            )
        })
        .collect();
    let entity = cx.entity().downgrade();
    animated_pill_segmented(
        &format!("{pfx}-flt-seg"),
        &labels,
        active_idx,
        glass,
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
}

pub(crate) fn format_balance_label(bal: i8, lang: &str) -> SharedString {
    if bal == 0 {
        t(lang, "balanceCenter")
    } else if bal < 0 {
        format!("L +{}", bal.abs()).into()
    } else {
        format!("R +{bal}").into()
    }
}

pub(crate) fn build_balance_slider(
    id: &'static str,
    bal: i8,
    max_b: f32,
    with_ticks: bool,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let entity_bal = cx.entity().downgrade();
    let on_change = move |v: f32, _: &mut Window, cx: &mut App| {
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
    };
    if with_ticks {
        interactive_slider_with_ticks(id, bal as f32, -max_b, max_b, 1.0, pal, on_change)
    } else {
        interactive_slider(id, bal as f32, -max_b, max_b, 1.0, None, pal, on_change)
    }
}

pub(crate) fn format_mic_gain_label(mic: f32) -> String {
    if mic > 0.0 {
        format!("+{mic:.1} dB")
    } else {
        format!("{mic:.1} dB")
    }
}

pub(crate) fn build_mic_gain_slider(
    id: &'static str,
    mic: f32,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let entity_mic = cx.entity().downgrade();
    interactive_slider(
        id,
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
    )
}

/// Shared clickable PEQ mini curve preview box + footer summary bar.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_peq_preview_surface(
    id: &'static str,
    app: &AudioFlowApp,
    caps: &DriverCapabilities,
    hw: &HardwareState,
    chart_height: f32,
    wide: bool,
    radius: f32,
    bg: Hsla,
    active_slot: Option<String>,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> Stateful<Div> {
    let lang = app.lang();
    let en = hw.peq_enabled;
    let active_count = hw
        .bands
        .iter()
        .filter(|b| b.enabled && (b.gain.abs() >= 0.05 || b.filter_type != FilterType::PK))
        .count();
    let band_summary: SharedString = if en {
        format!(
            "{}/{} {}",
            active_count,
            hw.bands.len(),
            t(lang, "bentoBandsActive")
        )
        .into()
    } else {
        t(lang, "bentoPeqBypassed")
    };
    let preamp_lbl = t(lang, "preampShort");
    let preamp_str = if hw.global_gain_db > 0.0 {
        format!("{preamp_lbl} +{:.1} dB", hw.global_gain_db)
    } else {
        format!("{preamp_lbl} {:.1} dB", hw.global_gain_db)
    };

    div()
        .id(id)
        .cursor_pointer()
        .rounded(px(radius))
        .bg(bg)
        .border_1()
        .border_color(pal.border_subtle)
        .hover({
            let b = pal.accent.opacity(0.55);
            move |s| s.border_color(b)
        })
        .active({
            let b = pal.accent;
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
            chart_height,
            wide,
            caps.uses_shelf_slope(),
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
                .gap(px(10.0))
                .text_size(px(FONT_MICRO))
                .text_color(pal.text_secondary)
                .child(div().min_w(px(0.0)).truncate().child(band_summary))
                .when(caps.has_global_gain, |el| {
                    el.child(
                        div()
                            .flex_shrink_0()
                            .font_family(FONT_MONO)
                            .whitespace_nowrap()
                            .child(preamp_str),
                    )
                })
                .when_some(active_slot, |el, slot| {
                    el.child(
                        div()
                            .min_w(px(0.0))
                            .truncate()
                            .font_family(FONT_MONO)
                            .child(slot),
                    )
                }),
        )
}

/// Unified descriptor for one hardware segmented toggle/selector shared between
/// Bento and Immersive dashboards (Gain Mode, Work Mode, LED, DRE, Depop).
pub(crate) struct AmpControlItem {
    pub(crate) row_id: Option<&'static str>,
    pub(crate) label: SharedString,
    pub(crate) tooltip: Option<SharedString>,
    pub(crate) control: AnyElement,
}

pub(crate) fn build_amp_control_items(
    app: &AudioFlowApp,
    dev: &UnifiedDevice,
    caps: &DriverCapabilities,
    hw: &HardwareState,
    glass: bool,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> Vec<AmpControlItem> {
    let lang = app.lang();
    let pfx = if glass { "imm" } else { "bento" };
    // Use one uniform segmented width across all rows in the Bento "Power & Amp" card
    // so every pill shares the exact same left & right edges.
    let uniform_bento_seg_w = if caps.has_gain_mode && caps.has_medium_gain && hw.gain_mode.is_some()
    {
        236.0
    } else {
        212.0
    };
    let mut items = Vec::with_capacity(5);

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
                        format!("{pfx}-gain-{m:?}"),
                        format_gain_mode(m, lang),
                    )
                })
                .collect();
            let entity = cx.entity().downgrade();
            let track = animated_pill_segmented(
                &format!("{pfx}-gain-seg"),
                &labels,
                active_idx,
                glass,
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
            items.push(AmpControlItem {
                row_id: None,
                label: t(lang, "gainMode"),
                tooltip: None,
                control: if glass {
                    track.into_any_element()
                } else {
                    track
                        .w(px(uniform_bento_seg_w))
                        .max_w_full()
                        .into_any_element()
                },
            });
        }
    }

    if caps.has_dac_work_mode {
        if let Some(cur) = hw.dac_work_mode {
            let labels = vec![
                (
                    format!("{pfx}-wm-ab"),
                    SharedString::from(format_work_mode(DacWorkMode::ClassAB, dev, lang)),
                ),
                (
                    format!("{pfx}-wm-h"),
                    SharedString::from(format_work_mode(DacWorkMode::ClassH, dev, lang)),
                ),
            ];
            let entity = cx.entity().downgrade();
            let track = animated_pill_segmented(
                &format!("{pfx}-wm-seg"),
                &labels,
                if cur == DacWorkMode::ClassH { 1 } else { 0 },
                glass,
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
            items.push(AmpControlItem {
                row_id: None,
                label: t(lang, "dacWorkMode"),
                tooltip: None,
                control: if glass {
                    track.into_any_element()
                } else {
                    track
                        .w(px(uniform_bento_seg_w))
                        .max_w_full()
                        .into_any_element()
                },
            });
        }
    }

    #[derive(Clone, Copy)]
    enum HwSwitchKind {
        Led,
        Dre,
        Depop,
    }

    struct HwSwitchSpec {
        supported: bool,
        current: Option<bool>,
        kind: HwSwitchKind,
        slug: &'static str,
        row_id: &'static str,
        label_key: &'static str,
        tip_key: &'static str,
        positive_accent: bool,
    }

    let switches = [
        HwSwitchSpec {
            supported: caps.has_led_switch,
            current: hw.led_enabled,
            kind: HwSwitchKind::Led,
            slug: "led",
            row_id: if glass { "imm-led-col" } else { "bento-led-row" },
            label_key: "ledIndicator",
            tip_key: "ledEnableTooltip",
            positive_accent: true,
        },
        HwSwitchSpec {
            supported: caps.has_dre_switch,
            current: hw.dre_enabled,
            kind: HwSwitchKind::Dre,
            slug: "dre",
            row_id: if glass { "imm-dre-col" } else { "bento-dre-row" },
            label_key: "dreSwitch",
            tip_key: "dreTooltip",
            positive_accent: false,
        },
        HwSwitchSpec {
            supported: caps.has_depop_switch,
            current: hw.depop_enabled,
            kind: HwSwitchKind::Depop,
            slug: "depop",
            row_id: if glass {
                "imm-depop-col"
            } else {
                "bento-depop-row"
            },
            label_key: "depopSwitch",
            tip_key: "depopTooltip",
            positive_accent: false,
        },
    ];

    for spec in switches {
        if !spec.supported {
            continue;
        }
        let Some(cur) = spec.current else { continue };
        let labels = vec![
            (
                format!("{pfx}-{}-off", spec.slug),
                t(lang, "ledOff"),
            ),
            (
                format!("{pfx}-{}-on", spec.slug),
                t(lang, "ledOn"),
            ),
        ];
        let entity = cx.entity().downgrade();
        let kind = spec.kind;
        let track = animated_pill_segmented(
            &format!("{pfx}-{}-seg", spec.slug),
            &labels,
            usize::from(cur),
            glass,
            false,
            spec.positive_accent,
            &app.anim,
            pal,
            move |idx, _, cx| {
                let enabled = idx == 1;
                let (patch, notify_led_on) = match kind {
                    HwSwitchKind::Led => (
                        HardwareControlsPatch {
                            led_enabled: Some(enabled),
                            ..Default::default()
                        },
                        enabled,
                    ),
                    HwSwitchKind::Dre => (
                        HardwareControlsPatch {
                            dre_enabled: Some(enabled),
                            ..Default::default()
                        },
                        false,
                    ),
                    HwSwitchKind::Depop => (
                        HardwareControlsPatch {
                            depop_enabled: Some(enabled),
                            ..Default::default()
                        },
                        false,
                    ),
                };
                let _ = entity.update(cx, |this, cx| {
                    this.apply_hw_patch(patch, notify_led_on, false, false, cx);
                });
            },
        );
        items.push(AmpControlItem {
            row_id: Some(spec.row_id),
            label: t(lang, spec.label_key),
            tooltip: Some(t(lang, spec.tip_key)),
            control: if glass {
                track.into_any_element()
            } else {
                track
                    .w(px(uniform_bento_seg_w))
                    .max_w_full()
                    .into_any_element()
            },
        });
    }

    items
}
