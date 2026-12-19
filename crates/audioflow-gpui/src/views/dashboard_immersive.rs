use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use audioflow_core::model::{
    DacFilter, DacWorkMode, ExtraControlKind, FilterType, GainMode, HardwareControlsPatch,
    UnifiedDevice,
};
use audioflow_core::updater;
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::anim::Easing;
use crate::app::{ActiveModal, ActivePage, AudioFlowApp};
use crate::backdrop_blur;
use crate::i18n::{is_chinese_lang, t};
use crate::platform::file_dialog;
use crate::theme::{AppPalette, FONT_CAPTION, FONT_HERO, FONT_MONO, FONT_SECTION};
use crate::views::widgets::{
    action_btn, animated_pill_segmented, animated_toggle_switch, card_box, danger_btn,
    device_vector_artwork_canvas, format_audio_format, format_dac_filter_desc,
    format_dac_filter_short, format_gain_mode, format_profile_summary, format_work_mode,
    frosted_popover_box, glass_btn, glass_pill_btn, immersive_backdrop_canvas,
    immersive_glass_box_blurred, interactive_slider, interactive_slider_full,
    interactive_slider_with_ticks, lucide_icon, needs_tanchjim_libusb0_guide,
    peq_mini_curve_canvas_ext, pill, pill_with_icon,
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

pub fn device_meta_line(app: &AudioFlowApp, dev: &UnifiedDevice, sep: &str, fw_prefix: &str) -> String {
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

pub fn render_profiles_popover_floating(
    app: &AudioFlowApp,
    pal: &AppPalette,
    align_right: bool,
    trigger_h: f32,
    cx: &mut Context<AudioFlowApp>,
) -> Option<AnyElement> {
    if !app.profiles_menu_open {
        return None;
    }
    let lang = app.lang();
    let profiles = app.matching_profiles_for_active();
    let count = profiles.len();
    let p_anim = app.anim.enter_progress("popover-enter");
    let slide_y = (1.0 - p_anim) * -6.0;

    let mut list = div()
        .id("profiles-popover-scroll")
        .max_h(px(272.0))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(6.0));

    if profiles.is_empty() {
        list = list.child(
            div()
                .px(px(12.0))
                .py(px(16.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .text_center()
                        .text_size(px(13.0))
                        .text_color(pal.text_muted)
                        .child(t(lang, "presetEmptyHint")),
                )
                .child(
                    action_btn("empty-prof-create", t(lang, "newProfile"), true, pal).on_click(
                        cx.listener(|this, _, window, cx| {
                            this.profiles_menu_open = false;
                            this.open_profile_modal(None, window, cx);
                        }),
                    ),
                ),
        );
    } else {
        for p in profiles {
            let pid = p.id.clone();
            let pid_btn = p.id.clone();
            let pid_edit = p.clone();
            let pid_del = p.id.clone();
            let pname_del = p.name.clone();
            let is_active = app.active_profile_id.as_deref() == Some(p.id.as_str());
            let summary = format_profile_summary(&p, lang);

            let mut title_row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if is_active {
                            pal.accent
                        } else {
                            pal.text_primary
                        })
                        .truncate()
                        .child(p.name.clone()),
                );
            if is_active {
                title_row = title_row.child(
                    div()
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded(px(999.0))
                        .bg(pal.accent_soft)
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.accent)
                        .child(t(lang, "presetActive")),
                );
            }
            if p.auto_apply_on_connect {
                title_row = title_row.child(
                    div()
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded(px(999.0))
                        .bg(pal.ok_soft)
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.ok)
                        .child(t(lang, "presetAutoBadge")),
                );
            }

            list = list.child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(10.0))
                    .bg(if is_active {
                        pal.accent_soft.opacity(0.6)
                    } else {
                        pal.bg_canvas
                    })
                    .border_1()
                    .border_color(if is_active {
                        pal.accent.opacity(0.55)
                    } else {
                        pal.border_subtle
                    })
                    .hover({
                        let b = pal.border_strong;
                        move |s| s.border_color(b)
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("apply-prof-{}", p.id)))
                            .cursor_pointer()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.profiles_menu_open = false;
                                this.apply_profile(pid.clone(), cx);
                            }))
                            .child(title_row)
                            .when(!summary.is_empty(), |el| {
                                el.child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(pal.text_muted)
                                        .truncate()
                                        .child(summary),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .id(SharedString::from(format!("apply-prof-btn-{}", p.id)))
                                    .cursor_pointer()
                                    .h(px(26.0))
                                    .px(px(8.0))
                                    .rounded(px(7.0))
                                    .bg(if is_active {
                                        pal.accent
                                    } else {
                                        pal.bg_elevated
                                    })
                                    .hover({
                                        let h = if is_active {
                                            pal.accent_hover
                                        } else {
                                            pal.bg_elevated_hover
                                        };
                                        move |s| s.bg(h)
                                    })
                                    .flex()
                                    .items_center()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if is_active {
                                        pal.accent_contrast
                                    } else {
                                        pal.text_primary
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.profiles_menu_open = false;
                                        this.apply_profile(pid_btn.clone(), cx);
                                    }))
                                    .child(t(lang, "presetApply")),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("edit-prof-{}", p.id)))
                                    .cursor_pointer()
                                    .w(px(26.0))
                                    .h(px(26.0))
                                    .rounded(px(7.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover({
                                        let h = pal.bg_elevated_hover;
                                        move |s| s.bg(h)
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.profiles_menu_open = false;
                                        this.open_profile_modal(Some(&pid_edit), window, cx);
                                    }))
                                    .child(lucide_icon(IconName::Pencil, 13.0, pal.text_muted)),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("del-prof-{}", p.id)))
                                    .cursor_pointer()
                                    .w(px(26.0))
                                    .h(px(26.0))
                                    .rounded(px(7.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover({
                                        let h = pal.danger_soft;
                                        move |s| s.bg(h)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.profiles_menu_open = false;
                                        this.open_modal(
                                            ActiveModal::ConfirmDeleteProfile {
                                                id: pid_del.clone(),
                                                name: pname_del.clone(),
                                            },
                                            cx,
                                        );
                                    }))
                                    .child(lucide_icon(IconName::X, 13.0, pal.danger)),
                            ),
                    ),
            );
        }
    }

    let popover = frosted_popover_box(pal, app.overlay_blur_snapshot.clone())
        .absolute()
        .top(px(trigger_h + 6.0 + slide_y))
        .when(align_right, |el| el.right(px(0.0)))
        .when(!align_right, |el| el.left(px(0.0)))
        .w(px(332.0))
        .p(px(10.0))
        .occlude()
        .when(p_anim < 0.999, |el| el.opacity(p_anim))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_scroll(|_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            div()
                .px(px(4.0))
                .pb(px(6.0))
                .border_b_1()
                .border_color(pal.border_subtle)
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(t(lang, "presetListTitle")),
                )
                .child(
                    div()
                        .px(px(7.0))
                        .py(px(1.0))
                        .rounded(px(999.0))
                        .bg(pal.bg_elevated)
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child(format!("{count}")),
                ),
        )
        .child(list);

    Some(deferred(popover).with_priority(2).into_any_element())
}

pub fn render_format_popover_floating(
    app: &AudioFlowApp,
    dev: &UnifiedDevice,
    pal: &AppPalette,
    min_width: Option<f32>,
    trigger_h: f32,
    cx: &mut Context<AudioFlowApp>,
) -> Option<AnyElement> {
    if !app.format_menu_open || dev.supported_formats.is_empty() {
        return None;
    }
    let ep_id = dev.endpoint_id.clone();
    let p_anim = app.anim.enter_progress("popover-enter");
    let slide_y = (1.0 - p_anim) * -6.0;

    let mut list = div()
        .id("format-popover-scroll")
        .max_h(px(268.0))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(5.0));

    for fmt in &dev.supported_formats {
        let f = *fmt;
        let ep_f = ep_id.clone();
        let active = dev.current_format == Some(f);
        list = list.child(
            div()
                .id(SharedString::from(format!(
                    "fmt-opt-{}-{}-{}",
                    f.channels, f.bit_depth, f.sample_rate
                )))
                .cursor_pointer()
                .flex_shrink_0()
                .h(px(40.0))
                .min_h(px(40.0))
                .px(px(12.0))
                .rounded(px(8.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .bg(if active {
                    pal.accent_soft
                } else {
                    transparent_black()
                })
                .hover({
                    let h = if active {
                        pal.accent_soft
                    } else {
                        pal.bg_elevated
                    };
                    move |s| s.bg(h)
                })
                .font_family(FONT_MONO)
                .text_size(px(16.0))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if active {
                    pal.accent
                } else {
                    pal.text_primary
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.format_menu_open = false;
                    this.set_audio_format(ep_f.clone(), f, cx);
                }))
                .child(div().whitespace_nowrap().child(format_audio_format(f)))
                .when(active, |el| {
                    el.child(lucide_icon(IconName::Check, 14.0, pal.accent))
                }),
        );
    }

    let mut popover = frosted_popover_box(pal, app.overlay_blur_snapshot.clone())
        .absolute()
        .top(px(trigger_h + 6.0 + slide_y))
        .left(px(0.0))
        .p(px(6.0))
        .occlude()
        .when(p_anim < 0.999, |el| el.opacity(p_anim))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_scroll(|_, _, cx| {
            cx.stop_propagation();
        })
        .child(list);

    popover = if let Some(w) = min_width {
        popover.w(px(w))
    } else {
        popover.right(px(0.0))
    };

    Some(deferred(popover).with_priority(2).into_any_element())
}

pub type GlassBackdrop = (Rc<Cell<Bounds<Pixels>>>, Option<std::sync::Arc<RenderImage>>);

pub fn render_luna_guide_card(
    app: &AudioFlowApp,
    dev: &UnifiedDevice,
    pal: &AppPalette,
    glass: Option<GlassBackdrop>,
    cx: &mut Context<AudioFlowApp>,
) -> Option<AnyElement> {
    if !needs_tanchjim_libusb0_guide(dev) {
        return None;
    }
    let lang = app.lang();
    let container = if let Some((backdrop_bounds, blurred_backdrop)) = glass {
        immersive_glass_box_blurred(pal, backdrop_bounds, blurred_backdrop)
            .px(px(20.0))
            .py(px(18.0))
    } else {
        card_box(pal)
    };
    Some(
        container
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .items_start()
                    .gap(px(14.0))
                    .child(
                        div()
                            .w(px(40.0))
                            .h(px(40.0))
                            .rounded(px(12.0))
                            .bg(pal.soft_eq_soft)
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .child(lucide_icon(IconName::Cpu, 18.0, pal.soft_eq)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(19.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(t(lang, "lunaGuideTitle")),
                            )
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .line_height(px(22.0))
                                    .text_color(pal.text_secondary)
                                    .child(t(lang, "lunaGuideDesc")),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        action_btn(
                            "luna-guide-open",
                            t(lang, "lunaGuideDownloadBtn"),
                            true,
                            pal,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Err(e) = updater::open_allowed_url(
                                "https://tanchjim.com/app-download/",
                            ) {
                                this.notify(e, true, cx);
                            }
                        })),
                    )
                    .child(
                        action_btn("luna-recheck", t(lang, "softEqRecheckBtn"), false, pal)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_devices(cx);
                            })),
                    ),
            )
            .into_any_element(),
    )
}

pub fn render_soft_eq_card(
    app: &AudioFlowApp,
    dev: &UnifiedDevice,
    pal: &AppPalette,
    glass: Option<GlassBackdrop>,
    cx: &mut Context<AudioFlowApp>,
) -> Option<AnyElement> {
    if dev.capabilities.is_some() {
        return None;
    }
    let status = dev.soft_eq_status.as_ref()?;
    let lang = app.lang();
    let is_glass = glass.is_some();
    let container = if let Some((backdrop_bounds, blurred_backdrop)) = glass {
        immersive_glass_box_blurred(pal, backdrop_bounds, blurred_backdrop)
            .px(px(20.0))
            .py(px(18.0))
    } else {
        card_box(pal)
    };

    let mut card = container.flex().flex_col().gap(px(14.0)).child(
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .items_start()
            .gap(px(14.0))
            .child(
                div()
                    .w(px(40.0))
                    .h(px(40.0))
                    .rounded(px(12.0))
                    .bg(pal.soft_eq_soft)
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .child(lucide_icon(IconName::SlidersVertical, 18.0, pal.soft_eq)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(19.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(if status.engine_installed {
                                t(lang, "softEqSetupEnableTitle")
                            } else {
                                t(lang, "softEqSetupInstallTitle")
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(15.0))
                            .line_height(px(22.0))
                            .text_color(pal.text_secondary)
                            .child(if status.engine_installed {
                                t(lang, "softEqSetupEnableDesc")
                            } else {
                                t(lang, "softEqSetupInstallDesc")
                            }),
                    ),
            ),
    );

    if let Some(prog) = &app.soft_eq_progress {
        card = card.child(
            div()
                .px(px(14.0))
                .py(px(12.0))
                .rounded(px(12.0))
                .bg(if is_glass {
                    pal.glass_recessed
                } else {
                    pal.bg_elevated
                })
                .border_1()
                .border_color(pal.border_subtle)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .text_color(pal.text_primary)
                        .child(format!(
                            "{} ({}%)",
                            prog.message.as_deref().unwrap_or(&prog.stage),
                            prog.percent.unwrap_or(0)
                        )),
                )
                .child(
                    danger_btn("cancel-soft-eq", t(lang, "softEqCancelBtn"), pal).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.state.soft_eq_cancel.store(true, Ordering::SeqCst);
                            cx.notify();
                        }),
                    ),
                ),
        );
    } else {
        let mut actions = div().flex().flex_wrap().items_center().gap(px(10.0));
        if !status.engine_installed {
            actions = actions
                .child(
                    action_btn("install-soft-eq", t(lang, "softEqInstallBtn"), true, pal)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.install_soft_eq(cx);
                        })),
                )
                .child(
                    action_btn("install-soft-eq-local", t(lang, "softEqLocalBtn"), false, pal)
                        .on_click(cx.listener(|_this, _, _, cx| {
                            let dialog = rfd::FileDialog::new()
                                .add_filter("Installer", &["exe"]);
                            file_dialog::pick_file(cx, dialog, |this, path, cx| {
                                this.install_soft_eq_from_file(path, cx);
                            });
                        })),
                )
                .child(
                    action_btn("download-soft-eq", t(lang, "softEqBrowserBtn"), false, pal)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Err(error) = audioflow_core::soft_eq::open_download_page() {
                                this.notify(error, true, cx);
                            }
                        })),
                );
        } else {
            actions = actions.child(
                action_btn(
                    "open-apo-selector",
                    t(lang, "softEqOpenSelectorBtn"),
                    true,
                    pal,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open_soft_eq_selector(cx);
                })),
            );
        }
        actions = actions.child(
            action_btn("recheck-soft-eq", t(lang, "softEqRecheckBtn"), false, pal).on_click(
                cx.listener(|this, _, _, cx| {
                    this.refresh_devices(cx);
                }),
            ),
        );
        card = card.child(actions);
    }

    Some(card.into_any_element())
}

pub fn render_extra_controls_immersive(
    app: &AudioFlowApp,
    dev: &UnifiedDevice,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> Option<AnyElement> {
    let caps = dev.capabilities.as_ref()?;
    let hw = app.draft_hw.as_ref()?;
    if caps.extra_controls.is_empty() {
        return None;
    }
    let zh = is_chinese_lang(app.lang());
    let lang = app.lang();
    let mut rows = div().flex().flex_col();
    let mut any = false;

    for spec in &caps.extra_controls {
        let Some(&cur_val) = hw.extra_values.get(&spec.key) else {
            continue;
        };
        if !app.settings.dashboard_show_amp && spec.key != "hw_volume" {
            continue;
        }
        any = true;
        let label = if zh {
            spec.label_zh.clone()
        } else {
            spec.label_en.clone()
        };
        let key = spec.key.clone();
        let reloads = spec.reloads_state;

        match &spec.kind {
            ExtraControlKind::Toggle => {
                let entity = cx.entity().downgrade();
                let k = key.clone();
                let anim_key = format!("extra-tog-{key}");
                let labels = vec![
                    (
                        format!("extra-{key}-off"),
                        SharedString::from(t(lang, "ledOff")),
                    ),
                    (
                        format!("extra-{key}-on"),
                        SharedString::from(t(lang, "ledOn")),
                    ),
                ];
                let seg = animated_pill_segmented(
                    &anim_key,
                    &labels,
                    if cur_val != 0 { 1 } else { 0 },
                    true,
                    false,
                    false,
                    &app.anim,
                    pal,
                    move |idx, _, cx| {
                        let _ = entity.update(cx, |this, cx| {
                            let mut patch = HardwareControlsPatch::default();
                            patch.extra_values.insert(k.clone(), idx as i32);
                            this.apply_hw_patch(patch, false, reloads, false, cx);
                        });
                    },
                );
                rows = rows.child(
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
                                .text_size(px(14.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(label),
                        )
                        .child(div().col_span(2).child(seg)),
                );
            }
            ExtraControlKind::Select { options } => {
                let entity = cx.entity().downgrade();
                let k = key.clone();
                let opts_vals: Vec<i32> = options.iter().map(|o| o.value).collect();
                let active_idx = opts_vals.iter().position(|&v| v == cur_val).unwrap_or(0);
                let labels: Vec<(String, SharedString)> = options
                    .iter()
                    .map(|o| {
                        (
                            format!("extra-{key}-{}", o.value),
                            SharedString::from(o.label.clone()),
                        )
                    })
                    .collect();
                let anim_key = format!("extra-sel-{key}");
                let seg = animated_pill_segmented(
                    &anim_key,
                    &labels,
                    active_idx,
                    true,
                    options.len() > 3,
                    false,
                    &app.anim,
                    pal,
                    move |idx, _, cx| {
                        if let Some(&val) = opts_vals.get(idx) {
                            let _ = entity.update(cx, |this, cx| {
                                let mut patch = HardwareControlsPatch::default();
                                patch.extra_values.insert(k.clone(), val);
                                this.apply_hw_patch(patch, false, reloads, false, cx);
                            });
                        }
                    },
                );
                rows = rows.child(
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
                                .text_size(px(15.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(label),
                        )
                        .child(div().col_span(2).child(seg)),
                );
            }
            ExtraControlKind::Slider {
                min,
                max,
                step,
                scale,
                unit,
            } => {
                let display_val = if *scale != 0.0 && (*scale - 1.0).abs() > 1e-4 {
                    format!("{:.1} {}", cur_val as f32 * *scale, unit)
                } else if key == "hw_volume" && unit.trim().is_empty() {
                    format!("{cur_val} / {max}")
                } else {
                    format!("{cur_val} {unit}").trim().to_string()
                };
                let entity = cx.entity().downgrade();
                let k = key.clone();
                rows = rows.child(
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
                                .text_size(px(14.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(label),
                        )
                        .child(
                            div()
                                .col_span(2)
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(div().flex_1().child(interactive_slider(
                                    SharedString::from(format!("extra-slider-{key}")),
                                    cur_val as f32,
                                    *min as f32,
                                    *max as f32,
                                    (*step).max(1) as f32,
                                    None,
                                    pal,
                                    move |v, _, cx| {
                                        let _ = entity.update(cx, |this, cx| {
                                            let mut patch = HardwareControlsPatch::default();
                                            patch
                                                .extra_values
                                                .insert(k.clone(), v.round() as i32);
                                            this.apply_hw_patch(patch, false, reloads, true, cx);
                                        });
                                    },
                                )))
                                .child(
                                    div()
                                        .min_w(px(72.0))
                                        .text_right()
                                        .text_size(px(14.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(display_val),
                                ),
                        ),
                );
            }
        }
    }

    if any {
        Some(rows.into_any_element())
    } else {
        None
    }
}

pub fn render(
    app: &AudioFlowApp,
    pal: &AppPalette,
    _window: &mut Window,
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
                    .text_size(px(15.0))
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

    let ep_id = dev.endpoint_id.clone();
    let is_hw = dev.is_hardware_dac();
    let is_soft = dev.is_software_eq();
    let meta = device_meta_line(app, &dev, " / ", "FW v");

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
        badges = badges.child(pill_with_icon(
            IconName::SlidersVertical,
            format!("{} · Equalizer APO", t(lang, "softEqBadge")),
            pal.soft_eq_soft,
            pal.soft_eq,
        ));
    } else {
        let sys_bg: Hsla = if pal.dark {
            rgba(0xffffff1a).into()
        } else {
            rgba(0xffffff85).into()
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
            glass_pill_btn("imm-set-default", pal)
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
        badges = badges.child(pill(t(lang, "hwSaving"), pal.accent_soft, pal.accent));
    }

    let active_prof_label = app
        .active_profile_id
        .as_deref()
        .and_then(|id| app.profiles.iter().find(|p| p.id == id))
        .map(|p| p.name.clone())
        .unwrap_or_else(|| t(lang, "presetListTitle"));

    // 1. Full-bleed Atmospheric Hero (opaque internal atmosphere inside solid workspace)
    let active_img = app.active_device_image_path();
    let backdrop_tex = backdrop_blur::immersive_textures(pal.dark, false, active_img.as_deref(), cx);
    let sharp_backdrop = backdrop_tex.as_ref().map(|t| t.sharp.clone());
    let blur_tracks_photo = backdrop_tex.as_ref().is_some_and(|t| t.is_custom_photo);
    // Only run per-card clipped image blur when a custom photo sits behind the cards;
    // the default smooth Hero gradient already looks identical with single-quad glass_surface
    // and avoids 3 redundant full-width texture passes per scroll frame.
    let blurred_backdrop = if blur_tracks_photo {
        backdrop_tex.as_ref().map(|t| t.blurred.clone())
    } else {
        None
    };
    let backdrop_bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));

    let hero_visual = if let Some(img_path) = &active_img {
        let photo_bounds_slot = if blur_tracks_photo {
            Some(Rc::clone(&backdrop_bounds))
        } else {
            None
        };
        div()
            .relative()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .when_some(photo_bounds_slot, |el, slot| {
                el.child(
                    div().absolute().inset_0().child(
                        canvas(
                            |bounds, _, _| bounds,
                            move |bounds, _, _, _| {
                                slot.set(bounds);
                            },
                        )
                        .size_full(),
                    ),
                )
            })
            .child(
                img(img_path.clone())
                    .w_full()
                    .h_full()
                    .object_fit(ObjectFit::Cover),
            )
            .into_any_element()
    } else {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .pl(px(96.0))
            .pb(px(140.0))
            .child(device_vector_artwork_canvas(
                dev.art_kind,
                pal,
                460.0,
                230.0,
            ))
            .into_any_element()
    };

    let photo_reveal = app.anim.sample(
        "hero-photo-actions",
        if app.hero_media_hovered { 1.0 } else { 0.0 },
        200,
        Easing::EaseOut,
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
                glass_pill_btn("imm-upload-photo", pal)
                    .h(px(30.0))
                    .px(px(11.0))
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .text_size(px(FONT_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_secondary)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.upload_custom_device_image(cx);
                    }))
                    .child(lucide_icon(IconName::Image, 12.5, pal.text_secondary))
                    .child(t(lang, "devicePhotoUpload")),
            );

        if active_img.is_some() {
            actions = actions.child(
                glass_pill_btn("imm-reset-photo", pal)
                    .w(px(30.0))
                    .h(px(30.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reset_custom_device_image(cx);
                    }))
                    .child(lucide_icon(IconName::RotateCcw, 12.5, pal.text_secondary)),
            );
        }
        Some(actions)
    } else {
        None
    };

    let hero = div()
        .id("imm-hero-hover-zone")
        .relative()
        .w_full()
        .h(px(356.0))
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
                .px(px(24.0))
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
                                        .child(dev.name.clone()),
                                )
                                .child(badges)
                                .when(!meta.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(px(14.5))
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
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let opening = !this.profiles_menu_open;
                                                this.close_all_popovers(cx);
                                                this.profiles_menu_open = opening;
                                                if opening {
                                                    this.anim.trigger_enter("popover-enter", 180);
                                                }
                                                cx.notify();
                                            })),
                                        )
                                        .when_some(
                                            render_profiles_popover_floating(app, pal, true, 38.0, cx),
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
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_all_popovers(cx);
                                        this.open_profile_modal(None, window, cx);
                                    })),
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
        .mt(px(-46.0))
        .px(px(24.0))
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

    let mut utility_bar = immersive_glass_box_blurred(
        pal,
        Rc::clone(&backdrop_bounds),
        blurred_backdrop.clone(),
    )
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
                        .text_size(px(15.0))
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
                                .h(px(38.0))
                                .min_w(px(184.0))
                                .px(px(13.0))
                                .rounded(px(10.0))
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
                                .text_size(px(15.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_primary)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let opening = !this.format_menu_open;
                                    this.close_all_popovers(cx);
                                    this.format_menu_open = opening;
                                    if opening {
                                        this.anim.trigger_enter("popover-enter", 180);
                                    }
                                    cx.notify();
                                }))
                                .child(cur_fmt)
                                .child(lucide_icon(IconName::ChevronDown, 13.0, pal.text_secondary)),
                        )
                        .when_some(
                            render_format_popover_floating(app, &dev, pal, Some(236.0), 38.0, cx),
                            |el, pop| el.child(pop),
                        ),
                ),
        );
    }

    utility_bar = utility_bar.child(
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
                    .text_size(px(15.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_secondary)
                    .child(t(lang, "volumeLabel")),
            )
            .when_some(safe_cap, |el, cap| {
                el.child(pill(
                    format!("{} {}%", t(lang, "safeVolumeChip"), (cap * 100.0).round() as i32),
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
                    .rounded(px(8.0))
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
            .child(
                div()
                    .flex_1()
                    .min_w(px(120.0))
                    .max_w(px(224.0))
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
                    .min_w(px(66.0))
                    .text_right()
                    .font_family(FONT_MONO)
                    .text_size(px(15.5))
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
                                    .text_size(px(13.0))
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
                                    .text_size(px(13.0))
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
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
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
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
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
                        ("imm-depop-off".into(), SharedString::from(t(lang, "ledOff"))),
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
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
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
                                        .text_size(px(15.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .truncate()
                                        .child(t(lang, "dacFilter")),
                                )
                                .child(
                                    div()
                                        .text_size(px(14.5))
                                        .text_color(pal.text_secondary)
                                        .truncate()
                                        .child(format_dac_filter_desc(cur_f, lang)),
                                ),
                        )
                        .child(div().col_span(2).min_w(px(0.0)).overflow_hidden().child(f_track)),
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
                                .text_size(px(14.0))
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
                                        .text_size(px(13.0))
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
                                        .text_size(px(13.0))
                                        .text_color(pal.text_muted)
                                        .child("R"),
                                )
                                .child(
                                    div()
                                        .id("imm-bal-center")
                                        .cursor_pointer()
                                        .min_w(px(72.0))
                                        .text_right()
                                        .text_size(px(14.0))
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
                                .text_size(px(14.0))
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
                                        .min_w(px(72.0))
                                        .text_right()
                                        .text_size(px(14.0))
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
                    .filter(|b| b.enabled && (b.gain.abs() >= 0.05 || b.filter_type != FilterType::PK))
                    .count();
                let band_summary = if en {
                    format!("{}/{} {}", active_count, hw.bands.len(), t(lang, "bentoBandsActive"))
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
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(10.0))
                                        .when(caps.has_peq_toggle, |el| {
                                            el.child(
                                                animated_toggle_switch(
                                                    "imm-peq-switch",
                                                    en,
                                                    &app.anim,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.toggle_peq_enabled(!en, cx);
                                                })),
                                            )
                                        })
                                        .child(
                                            div()
                                                .id("imm-open-peq")
                                                .cursor_pointer()
                                                .h(px(38.0))
                                                .px(px(13.0))
                                                .rounded(px(10.0))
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
                                                .text_size(px(14.0))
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
                                .rounded(px(10.0))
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
                                        .text_size(px(12.0))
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
                        .h(px(780.0))
                        .overflow_hidden()
                        .child(immersive_backdrop_canvas(
                            pal,
                            sharp_backdrop,
                            if blur_tracks_photo {
                                None
                            } else {
                                Some(backdrop_bounds)
                            },
                        ))
                        .child(
                            div()
                                .absolute()
                                .top(px(0.0))
                                .left(px(0.0))
                                .right(px(0.0))
                                .h(px(524.0))
                                .child(hero_visual),
                        ),
                )
                .child(hero)
                .child(body_col),
        )
        .overflow_y_scrollbar()
        .id("immersive-scroll")
        .into_any_element()
}
