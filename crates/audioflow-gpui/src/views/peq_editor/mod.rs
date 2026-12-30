mod band_table;
mod graph;
mod meter;
mod test_tone_bar;

pub use meter::{PeqMeterBarView, PeqRtaOverlayView};

use std::rc::Rc;

use crate::smooth_scroll::SmoothScrollableElement;
use audioflow_core::biquad::{
    compute_combined_curve_at, compute_deviation_curve, compute_single_band_curve_at,
    freq_to_norm_x, global_gain_range, norm_x_to_freq, sample_freqs,
};
use audioflow_core::model::{FilterType, PeqBand};
use audioflow_core::test_tone::TestToneMode;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::app::{
    AbSlot, ActivePage, AudioFlowApp, AutoEqModalMode, BandCellField, PeqChannelEdit, PeqViewMode,
    PopoverSlot,
};
use crate::i18n::t;
use crate::theme::{
    AppPalette, CONTROL_HEIGHT, FONT_CAPTION, FONT_MICRO, FONT_MONO, FONT_SECTION, FONT_SUB,
    RADIUS_CHECK, RADIUS_CONTROL, RADIUS_INNER, RADIUS_MINI, SPACE_4,
};
use crate::views::dashboard_immersive::{device_meta_line, device_scheme_badge};
use crate::views::widgets::{
    action_btn, action_btn_with_icon, anchored_popover_shell, animated_input,
    animated_pill_segmented,
    animated_toggle_switch, animated_toggle_switch_visual, card_box, check_box,
    format_control_option_label, frosted_popover_box, interactive_slider_opts, lucide_icon, pill,
    segmented_option_ex,
    pill_with_icon, segmented_container, segmented_option, soft_eq_status_badge, text_tooltip,
};

fn filter_label(ft: FilterType) -> &'static str {
    match ft {
        FilterType::PK => "PK",
        FilterType::LSQ => "LSQ",
        FilterType::HSQ => "HSQ",
        FilterType::LP => "LP",
        FilterType::HP => "HP",
    }
}

pub fn builtin_target_presets(lang: &str) -> [(&'static str, SharedString); 8] {
    [
        ("none", t(lang, "targetNone")),
        ("harman_ie_2019", t(lang, "targetHarmanIe")),
        ("harman_oe_2018", t(lang, "targetHarmanOe")),
        ("ief_neutral_2023", t(lang, "targetIefNeutral")),
        ("jm1_5128", SharedString::new_static("JM-1 (5128 Meta)")),
        ("bk5128_df", SharedString::new_static("B&K 5128 DF")),
        (
            "ief_pref_2025",
            SharedString::new_static("IEF Preference 2025"),
        ),
        ("flat", t(lang, "targetFlat")),
    ]
}

fn target_preset_label(app: &AudioFlowApp, id: &str, lang: &str) -> SharedString {
    if let Some(saved_id) = id.strip_prefix("saved:") {
        if let Some(saved) = app.custom_targets.iter().find(|t| t.id == saved_id) {
            return SharedString::from(saved.name.clone());
        }
    }
    if id == "custom" {
        return t(lang, "targetCustomLoaded");
    }
    builtin_target_presets(lang)
        .into_iter()
        .find(|(pid, _)| *pid == id)
        .map(|(_, lbl)| lbl)
        .unwrap_or_else(|| t(lang, "targetNone"))
}

fn toolbar_divider(pal: &AppPalette, height: f32) -> Div {
    div()
        .w(px(1.0))
        .h(px(height))
        .mx(px(2.0))
        .flex_shrink_0()
        .bg(pal.border_subtle)
}

fn toolbar_ghost_btn(
    id: impl Into<ElementId>,
    icon: Option<IconName>,
    label: Option<SharedString>,
    active: bool,
    disabled: bool,
    pal: &AppPalette,
) -> Stateful<Div> {
    let icon_only = label.is_none();
    let bg = if active { pal.accent } else { pal.bg_elevated };
    let hover = if active {
        pal.accent_hover
    } else {
        pal.bg_elevated_hover
    };
    let active_bg = if active {
        pal.accent.opacity(0.84)
    } else {
        pal.bg_surface_hover
    };
    let border_hover = pal.border_strong;
    let fg = if active {
        pal.accent_contrast
    } else {
        pal.text_primary
    };
    div()
        .id(id)
        .h(px(CONTROL_HEIGHT))
        .px(px(if icon_only { 9.0 } else { 13.0 }))
        .flex_shrink_0()
        .rounded(px(RADIUS_CONTROL))
        .bg(bg)
        .when(!disabled, |el| {
            el.cursor_pointer()
                .hover(move |s| s.bg(hover).border_color(border_hover))
                .active(move |s| s.bg(active_bg))
        })
        .when(disabled, |el| el.cursor_default().opacity(0.42))
        .border_1()
        .border_color(if active {
            transparent_black()
        } else {
            pal.border_subtle
        })
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .text_size(px(FONT_SUB))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .text_color(fg)
        .when_some(icon, |el, ic| el.child(lucide_icon(ic, 14.0, fg)))
        .when_some(label, |el, txt| el.child(txt))
}

fn subtle_tool_btn(
    id: impl Into<ElementId>,
    icon: Option<IconName>,
    label: SharedString,
    active: bool,
    pal: &AppPalette,
) -> Stateful<Div> {
    subtle_tool_btn_ex(id, icon, label, active, false, false, pal)
}

fn subtle_tool_btn_ex(
    id: impl Into<ElementId>,
    icon: Option<IconName>,
    label: SharedString,
    active: bool,
    disabled: bool,
    dim: bool,
    pal: &AppPalette,
) -> Stateful<Div> {
    let bg = if active {
        pal.accent
    } else {
        transparent_black()
    };
    let hover = if active {
        pal.accent_hover
    } else {
        pal.bg_surface_hover
    };
    let fg = if active {
        pal.accent_contrast
    } else {
        pal.text_secondary
    };
    let fg_hover = if active {
        pal.accent_contrast
    } else {
        pal.text_primary
    };
    div()
        .id(id)
        .h(px(32.0))
        .px(px(10.0))
        .flex_shrink_0()
        .rounded(px(RADIUS_CONTROL))
        .bg(bg)
        .when(!disabled, |el| {
            el.cursor_pointer()
                .hover(move |s| s.bg(hover).text_color(fg_hover))
                .active({
                    let a = if active {
                        pal.accent.opacity(0.84)
                    } else {
                        pal.bg_elevated_hover
                    };
                    move |s| s.bg(a)
                })
        })
        .when(disabled, |el| el.cursor_default().when(dim, |d| d.opacity(0.42)))
        .border_1()
        .border_color(if active {
            transparent_black()
        } else {
            pal.border_subtle
        })
        .flex()
        .items_center()
        .gap(px(5.0))
        .text_size(px(FONT_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .text_color(fg)
        .when_some(icon, |el, ic| el.child(lucide_icon(ic, 13.0, fg)))
        .child(label)
}

pub fn render(
    app: &AudioFlowApp,
    pal: &AppPalette,
    window: &mut Window,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let lang = app.lang();
    let vp_size = window.viewport_size();
    let vp_w = f32::from(vp_size.width);
    let vp_h = f32::from(vp_size.height);
    let Some(dev) = app.active_device().cloned() else {
        return div().into_any_element();
    };
    let Some(caps) = dev.capabilities.clone() else {
        return div().into_any_element();
    };
    let Some(draft) = app.draft_hw.clone() else {
        return div().into_any_element();
    };

    let (gmin, gmax) = global_gain_range(Some(&caps));
    let sample_rate = app.active_sample_rate();
    let combined = compute_combined_curve_at(
        app.active_peq_bands(&draft),
        sample_rate,
        caps.uses_shelf_slope(),
    );
    let dev_stats = app.overlay.as_ref().map(|ov| {
        compute_deviation_curve(&combined.total_db, &ov.target_db, ov.measured_db.as_deref())
    });
    let dirty = app.is_peq_dirty();
    let comp_db = app.loudness_comp_db();
    let scheme = device_scheme_badge(&dev);
    let meta_str = device_meta_line(app, &dev, " · ", "FW v");
    let show_saved_flash = app
        .peq_saved_until
        .is_some_and(|until| std::time::Instant::now() < until);

    // Full-width top sub-header bar (exact `.peq-console-topbar`: padding 12px 24px, gap 16px)
    let sub_header = div()
        .w_full()
        .min_h(px(62.0))
        .px(px(24.0))
        .py(px(12.0))
        .bg(pal.bg_chrome)
        .border_b_1()
        .border_color(pal.border_subtle)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.0))
        .child(
            div()
                .flex_grow(1.0)
                .flex_shrink(1.0)
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap(px(14.0))
                .child(
                    action_btn_with_icon(
                        "peq-back",
                        IconName::ArrowLeft,
                        t(lang, "settingsBack"),
                        false,
                        pal,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.navigate_to(ActivePage::Device, cx);
                    })),
                )
                .child(
                    div()
                        .min_w(px(0.0))
                        .flex_shrink(1.0)
                        .py(px(2.0))
                        .line_height(px(28.0))
                        .truncate()
                        .text_size(px(FONT_SECTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(app.device_display_name(&dev)),
                )
                .when_some(scheme, |el, s| {
                    el.child(div().flex_shrink_0().child(pill_with_icon(
                        IconName::Cpu,
                        s,
                        pal.accent_soft,
                        pal.accent,
                    )))
                }),
        )
        .when(!meta_str.is_empty(), |el| {
            el.child(
                div()
                    .id("peq-header-meta")
                    .flex_shrink(0.5)
                    .min_w(px(0.0))
                    .max_w(px(640.0))
                    .py(px(2.0))
                    .line_height(px(22.0))
                    .truncate()
                    .font_family(FONT_MONO)
                    .text_size(px(FONT_SUB))
                    .text_color(pal.text_muted)
                    .tooltip(text_tooltip(meta_str.clone()))
                    .child(meta_str),
            )
        });

    // Card Row 1: Title + PEQ Toggle Switch + Status Pill + Action Buttons (exact `.peq-toolbar`)
    let en = draft.peq_enabled;
    let peq_locked = caps.has_peq_toggle && !en;
    let share_lbl = t(lang, "sharePngBtn");
    let status_pill: Option<Div> = if app.peq_saving {
        Some(pill(t(lang, "hwSaving"), pal.accent_soft, pal.accent))
    } else if dirty {
        let lbl = if caps.uses_soft_eq_peq() {
            t(lang, "unsavedSoftEqLive")
        } else if app.settings.peq_live_ram_preview && !caps.instant_commit {
            t(lang, "unsavedRam")
        } else {
            t(lang, "unsavedPeq")
        };
        Some(pill(lbl, pal.warn_soft, pal.warn))
    } else if show_saved_flash {
        let lbl = if caps.uses_soft_eq_peq() {
            t(lang, "savedSoftEq")
        } else {
            t(lang, "savedFlash")
        };
        Some(pill(lbl, pal.ok_soft, pal.ok))
    } else {
        None
    };

    let save_btn_label = if app.peq_saving {
        "...".into()
    } else if caps.uses_soft_eq_peq() {
        t(lang, "saveSoftEq")
    } else {
        t(lang, "saveToFlash")
    };

    // Card Row 1: Title + PEQ Toggle + Status Pill (left) · Pinned Commit Actions (top-right)
    let row1 = div()
        .w_full()
        .flex()
        .items_start()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .min_h(px(CONTROL_HEIGHT))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(10.0))
                .child(lucide_icon(
                    IconName::SlidersVertical,
                    16.0,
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
                .when(caps.has_peq_toggle, |el| {
                    let peq_busy =
                        app.peq_saving || app.switching_slot || app.peq_toggling_enabled;
                    el.child(if peq_busy {
                        animated_toggle_switch_visual("peq-master-toggle", en, &app.anim, pal)
                            .opacity(0.5)
                    } else {
                        animated_toggle_switch(
                            "peq-master-toggle",
                            en,
                            &app.anim,
                            pal,
                            cx.listener(move |this, next, _, cx| {
                                this.toggle_peq_enabled(*next, cx);
                            }),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(FONT_SUB))
                            .text_color(pal.text_primary)
                            .child(t(lang, "peqEnabled")),
                    )
                })
                .when_some(status_pill, |el, sp| el.child(sp)),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child({
                    let can_revert = !peq_locked && dirty;
                    toolbar_ghost_btn(
                        "peq-revert",
                        Some(IconName::RotateCcw),
                        Some(t(lang, "revert")),
                        false,
                        !can_revert,
                        pal,
                    )
                    .when(can_revert, |el| {
                        el.on_click(cx.listener(|this, _, _, cx| {
                            this.peq_revert(cx);
                        }))
                    })
                })
                .when(!caps.instant_commit, |el| {
                    el.child(
                        action_btn("peq-save-flash", save_btn_label, dirty, pal).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.save_peq_flash(cx);
                            }),
                        ),
                    )
                }),
        );

    // Card Row 1b: Dedicated secondary action strip (always sits cleanly on line 2)
    let action_strip = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .child({
            let can_undo = !peq_locked && !app.undo_stack.is_empty();
            toolbar_ghost_btn("peq-undo", Some(IconName::Undo2), None, false, !can_undo, pal)
                .tooltip(text_tooltip(format!("{} (Ctrl+Z)", t(lang, "undoBtn"))))
                .when(can_undo, |el| {
                    el.on_click(cx.listener(|this, _, _, cx| {
                        this.peq_undo(cx);
                    }))
                })
        })
        .child({
            let can_redo = !peq_locked && !app.redo_stack.is_empty();
            toolbar_ghost_btn("peq-redo", Some(IconName::Redo2), None, false, !can_redo, pal)
                .tooltip(text_tooltip(format!("{} (Ctrl+Y)", t(lang, "redoBtn"))))
                .when(can_redo, |el| {
                    el.on_click(cx.listener(|this, _, _, cx| {
                        this.peq_redo(cx);
                    }))
                })
        })
        .child(toolbar_divider(pal, 18.0))
        .child({
            let eq_preset_popover = if app.rendered_popover == Some(PopoverSlot::EqPreset) {
                use audioflow_core::eq_presets::{EqPresetCategory, BUILTIN_EQ_PRESETS};

                let p_anim = app.popover_progress.clamp(0.0, 1.0);
                let max_list_h = (vp_h - 112.0).clamp(160.0, 336.0);
                let mut list = div()
                    .max_h(px(max_list_h))
                    .pr(px(8.0))
                    .overflow_y_smooth_scrollbar()
                    .id("peq-preset-popover-scroll")
                    .scrollbar_compact()
                    .scrollbar_inset_y(px(3.0))
                    .scrollbar_right(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(px(4.0));

                let categories = [
                    (EqPresetCategory::Music, t(lang, "eqPresetCatMusic")),
                    (EqPresetCategory::Gaming, t(lang, "eqPresetCatGaming")),
                ];
                for (cat_idx, (cat, cat_title)) in categories.into_iter().enumerate() {
                    list = list.child(
                        div()
                            .px(px(8.0))
                            .pt(px(if cat_idx == 0 { 2.0 } else { 8.0 }))
                            .pb(px(2.0))
                            .text_size(px(FONT_MICRO))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_muted)
                            .child(cat_title),
                    );
                    for preset in BUILTIN_EQ_PRESETS.iter().filter(|p| p.category == cat) {
                        let pid = preset.id;
                        list = list.child(
                            div()
                                .id(SharedString::from(format!("peq-curv-{pid}")))
                                .cursor_pointer()
                                .flex_shrink_0()
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(RADIUS_MINI))
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .hover({
                                    let h = pal.subtle_hover_bg();
                                    move |s| s.bg(h)
                                })
                                .active({
                                    let a = pal.subtle_active_bg();
                                    move |s| s.bg(a)
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.any_popover_open() {
                                        return;
                                    }
                                    this.close_all_popovers(cx);
                                    this.apply_builtin_eq_preset(pid, cx);
                                }))
                                .child(
                                    div()
                                        .text_size(px(FONT_SUB))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .child(t(lang, preset.name_key)),
                                )
                                .child(
                                    div()
                                        .text_size(px(FONT_MICRO))
                                        .text_color(pal.text_muted)
                                        .child(t(lang, preset.desc_key)),
                                ),
                        );
                    }
                }

                Some(anchored_popover_shell(
                    pal,
                    Anchor::TopLeft,
                    0.0,
                    p_anim,
                    !app.eq_preset_menu_open,
                    div()
                        .w(px(268.0))
                        .pl(px(6.0))
                        .py(px(6.0))
                        .pr(px(2.0))
                        .child(list),
                ))
            } else {
                None
            };

            div()
                .flex()
                .flex_col()
                .child(
                    toolbar_ghost_btn(
                        "peq-builtin-presets",
                        Some(IconName::Sparkles),
                        Some(t(lang, "eqPresetsBtn")),
                        app.eq_preset_menu_open,
                        peq_locked,
                        pal,
                    )
                    .child(lucide_icon(
                        IconName::ChevronDown,
                        12.0,
                        if app.eq_preset_menu_open {
                            pal.accent_contrast
                        } else {
                            pal.text_secondary
                        },
                    ))
                    .when(!peq_locked, |el| {
                        el.on_click(cx.listener(|this, _, _, cx| {
                            let opening = !this.eq_preset_menu_open;
                            this.close_all_popovers(cx);
                            this.eq_preset_menu_open = opening;
                            cx.notify();
                        }))
                    }),
                )
                .when_some(eq_preset_popover, |el, pop| {
                    el.child(div().relative().h(px(0.0)).child(pop))
                })
        })
        .child(
            toolbar_ghost_btn(
                "peq-import",
                Some(IconName::Download),
                Some(t(lang, "importAutoEq")),
                false,
                peq_locked,
                pal,
            )
            .when(!peq_locked, |el| {
                el.on_click(cx.listener(|this, _, window, cx| {
                    this.open_autoeq_modal(AutoEqModalMode::Import, window, cx);
                }))
            }),
        )
        .child(
            toolbar_ghost_btn(
                "peq-save-hp",
                Some(IconName::Headphones),
                Some(t(lang, "saveToHpLibBtn")),
                false,
                false,
                pal,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_headphone_modal(None, window, cx);
            })),
        )
        .child(toolbar_divider(pal, 18.0))
        .child({
            let paste_disabled = peq_locked
                || app.peq_saving
                || app.switching_slot
                || app.peq_toggling_enabled
                || app.autoeq_pasting;
            let more_popover = if app.rendered_popover == Some(PopoverSlot::PeqMore) {
                let p_anim = app.popover_progress.clamp(0.0, 1.0);
                let more_item = |id: &'static str,
                                 icon: IconName,
                                 label: SharedString,
                                 shortcut: Option<&'static str>,
                                 disabled: bool| {
                    let hover_bg = pal.subtle_hover_bg();
                    let active_bg = pal.subtle_active_bg();
                    div()
                        .id(id)
                        .h(px(CONTROL_HEIGHT))
                        .px(px(10.0))
                        .rounded(px(RADIUS_MINI))
                        .when(!disabled, |el| {
                            el.cursor_pointer()
                                .hover(move |s| s.bg(hover_bg))
                                .active(move |s| s.bg(active_bg))
                        })
                        .when(disabled, |el| el.cursor_default().opacity(0.42))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(px(FONT_SUB))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_primary)
                        .child(div().flex_shrink_0().child(lucide_icon(
                            icon,
                            14.0,
                            pal.text_secondary,
                        )))
                        .child(div().flex_1().min_w(px(0.0)).truncate().child(label))
                        .when_some(shortcut, |el, sc| {
                            el.child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(FONT_MONO)
                                    .text_size(px(FONT_MICRO))
                                    .text_color(pal.text_muted)
                                    .child(sc),
                            )
                        })
                };

                let menu = div()
                    .w(px(236.0))
                    .p(px(6.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        more_item(
                            "peq-export",
                            IconName::Upload,
                            t(lang, "exportAutoEq"),
                            None,
                            false,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            if !this.any_popover_open() {
                                return;
                            }
                            this.close_all_popovers(cx);
                            this.open_autoeq_modal(AutoEqModalMode::Export, window, cx);
                        })),
                    )
                    .child(
                        more_item(
                            "peq-share-png",
                            IconName::ImageDown,
                            share_lbl,
                            None,
                            false,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            if !this.any_popover_open() {
                                return;
                            }
                            this.close_all_popovers(cx);
                            this.open_share_card_modal(window, cx);
                        })),
                    )
                    .child(div().h(px(1.0)).my(px(3.0)).bg(pal.border_subtle))
                    .child(
                        more_item(
                            "peq-copy-clip",
                            IconName::Copy,
                            t(lang, "copyAutoEqQuick"),
                            Some("Ctrl+C"),
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.any_popover_open() {
                                return;
                            }
                            this.close_all_popovers(cx);
                            this.copy_peq_to_clipboard(cx);
                        })),
                    )
                    .child(
                        more_item(
                            "peq-paste-clip",
                            IconName::Clipboard,
                            t(lang, "pasteAutoEqQuick"),
                            Some("Ctrl+V"),
                            paste_disabled,
                        )
                        .when(!paste_disabled, |el| {
                            el.on_click(cx.listener(|this, _, _, cx| {
                                if !this.any_popover_open() {
                                    return;
                                }
                                this.close_all_popovers(cx);
                                this.paste_peq_from_clipboard(cx);
                            }))
                        }),
                    );

                Some(anchored_popover_shell(
                    pal,
                    Anchor::TopLeft,
                    0.0,
                    p_anim,
                    !app.peq_more_menu_open,
                    menu,
                ))
            } else {
                None
            };

            div()
                .flex()
                .flex_col()
                .child(
                    toolbar_ghost_btn(
                        "peq-more-menu",
                        None,
                        Some(t(lang, "aboutGroupMore")),
                        app.peq_more_menu_open,
                        false,
                        pal,
                    )
                    .child(lucide_icon(
                        IconName::ChevronDown,
                        12.0,
                        if app.peq_more_menu_open {
                            pal.accent_contrast
                        } else {
                            pal.text_secondary
                        },
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let opening = !this.peq_more_menu_open;
                        this.close_all_popovers(cx);
                        this.peq_more_menu_open = opening;
                        cx.notify();
                    })),
                )
                .when_some(more_popover, |el, pop| {
                    el.child(div().relative().h(px(0.0)).child(pop))
                })
        });

    // Hardware PEQ slots bar (if multi-slot device)
    let slot_bar = if !caps.peq_slots.is_empty() {
        let slot_vals: Vec<u8> = caps.peq_slots.iter().map(|o| o.value as u8).collect();
        let active_idx = slot_vals
            .iter()
            .position(|&v| v == draft.peq_slot)
            .unwrap_or(0);
        let labels: Vec<(String, SharedString)> = caps
            .peq_slots
            .iter()
            .map(|o| {
                (
                    format!("peq-slot-{}", o.value),
                    format_control_option_label(o, lang),
                )
            })
            .collect();
        let entity = cx.entity().downgrade();
        let track = animated_pill_segmented(
            "peq-slot-seg",
            &labels,
            active_idx,
            false,
            true,
            false,
            &app.anim,
            pal,
            move |idx, _, cx| {
                if let Some(&slot_val) = slot_vals.get(idx) {
                    let _ = entity.update(cx, |this, cx| {
                        this.select_peq_slot(slot_val, cx);
                    });
                }
            },
        )
        .min_w(px((caps.peq_slots.len() as f32 * 64.0).clamp(160.0, 380.0)))
        .max_w_full();
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(FONT_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(t(lang, "peqSlotLabel")),
                )
                .child(track)
                .when(app.switching_slot, |el| {
                    el.child(pill("…", pal.accent_soft, pal.accent))
                }),
        )
    } else {
        None
    };

    // Context-aware notice banners (writeOnly, softwareEq, enhancementsDisabled)
    let mut banners = div().flex().flex_col().gap(px(8.0));
    let mut has_banners = false;
    if caps.write_only {
        has_banners = true;
        banners = banners.child(
            div()
                .px(px(SPACE_4))
                .py(px(10.0))
                .rounded(px(RADIUS_INNER))
                .bg(pal.accent_soft.opacity(0.65))
                .border_1()
                .border_color(pal.accent.opacity(0.28))
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(FONT_SUB))
                .text_color(pal.text_secondary)
                .child(lucide_icon(IconName::Info, 14.0, pal.accent))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(t(lang, "writeOnlyEqHint")),
                ),
        );
    }
    if caps.uses_soft_eq_peq() {
        has_banners = true;
        let endpoint_bound = dev
            .soft_eq_status
            .as_ref()
            .is_some_and(|status| status.engine_installed && status.endpoint_enabled);
        let (status_label, status_bg, status_fg) = dev
            .soft_eq_status
            .as_ref()
            .map(|status| soft_eq_status_badge(lang, status, pal))
            .unwrap_or_else(|| (SharedString::new_static(""), pal.warn_soft, pal.warn));
        banners = banners.child(
            div()
                .px(px(SPACE_4))
                .py(px(10.0))
                .rounded(px(RADIUS_INNER))
                .bg(pal.soft_eq_soft.opacity(0.75))
                .border_1()
                .border_color(pal.soft_eq.opacity(0.28))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(px(FONT_SUB))
                        .text_color(pal.text_secondary)
                        .child(lucide_icon(IconName::SlidersVertical, 14.0, pal.soft_eq))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .child(t(lang, "softEqSharedHint")),
                        ),
                )
                .when(endpoint_bound, |el| {
                    el.child(pill(status_label, status_bg, status_fg))
                })
                .when(!endpoint_bound, |el| {
                    el.child(
                        subtle_tool_btn(
                            "peq-install-audioflow-dsp",
                            None,
                            t(lang, "softEqInstallBtn"),
                            false,
                            pal,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.install_soft_eq(cx);
                        })),
                    )
                }),
        );
    }
    if dev
        .soft_eq_status
        .as_ref()
        .is_some_and(|s| s.enhancements_disabled)
    {
        has_banners = true;
        banners = banners.child(
            div()
                .px(px(SPACE_4))
                .py(px(10.0))
                .rounded(px(RADIUS_INNER))
                .bg(pal.warn_soft)
                .border_1()
                .border_color(pal.warn.opacity(0.4))
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(FONT_SUB))
                .text_color(pal.warn)
                .child(lucide_icon(IconName::CircleAlert, 14.0, pal.warn))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(t(lang, "softEqEnhancementsWarn")),
                )
                .child(
                    subtle_tool_btn(
                        "peq-open-sound-settings",
                        None,
                        t(lang, "openSoundSettings"),
                        false,
                        pal,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Err(error) =
                            audioflow_core::native_apo::open_windows_sound_settings()
                        {
                            this.notify(error, true, cx);
                        }
                    })),
                ),
        );
    }

    // Card Row 2: Exact `.peq-preamp-bar` (bg-canvas, radius 12px, padding 11px 16px)
    let entity_gain = cx.entity().downgrade();
    let row2 = div()
        .px(px(16.0))
        .py(px(11.0))
        .rounded(px(RADIUS_INNER))
        .bg(pal.bg_canvas)
        .border_1()
        .border_color(pal.border_subtle)
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(14.0))
        .child(div().flex().flex_wrap().items_center().gap(px(12.0)).when(
            caps.has_global_gain,
            |el| {
                el.child(
                    div()
                        .text_size(px(FONT_SUB))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if app.auto_preamp {
                            pal.text_muted
                        } else {
                            pal.text_primary
                        })
                        .child(t(lang, "preamp")),
                )
                .child(
                    div()
                        .id("peq-preamp-slider-wrap")
                        .w(px(176.0))
                        .max_w_full()
                        .when(app.auto_preamp, |el| {
                            el.tooltip(text_tooltip(t(lang, "preampLockedHint")))
                        })
                        .child(interactive_slider_opts(
                            "peq-preamp-slider",
                            draft.global_gain_db,
                            gmin,
                            gmax,
                            0.5,
                            None,
                            false,
                            app.auto_preamp || peq_locked,
                            pal,
                            move |v, _, cx| {
                                let _ = entity_gain.update(cx, |this, cx| {
                                    this.auto_preamp = false;
                                    this.update_global_gain(v, cx);
                                });
                            },
                        )),
                )
                .child(
                    div()
                        .min_w(px(64.0))
                        .text_right()
                        .font_family(FONT_MONO)
                        .text_size(px(FONT_SUB))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if app.auto_preamp {
                            pal.text_muted
                        } else {
                            pal.text_secondary
                        })
                        .child(format!("{:.1} dB", draft.global_gain_db)),
                )
                .child(toolbar_divider(pal, 16.0))
                .child(if peq_locked {
                    animated_toggle_switch_visual("peq-auto-preamp", app.auto_preamp, &app.anim, pal)
                } else {
                    animated_toggle_switch(
                        "peq-auto-preamp",
                        app.auto_preamp,
                        &app.anim,
                        pal,
                        cx.listener(|this, next, _, cx| {
                            this.toggle_auto_preamp(*next, cx);
                        }),
                    )
                })
                .child(
                    div()
                        .text_size(px(FONT_SUB))
                        .text_color(pal.text_primary)
                        .child(t(lang, "autoPreamp")),
                )
            },
        ))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(app.peq_meter_view.clone())
                .child(
                    div()
                        .min_w(px(108.0))
                        .text_right()
                        .font_family(FONT_MONO)
                        .text_size(px(FONT_CAPTION))
                        .text_color(
                            if combined.max_positive_db + draft.global_gain_db as f64 > 0.1 {
                                pal.warn
                            } else {
                                pal.text_secondary
                            },
                        )
                        .child(format!(
                            "{}: {:+.1} dB",
                            t(lang, "peak"),
                            combined.max_positive_db
                        )),
                ),
        );

    // Card Row 3: Exact `.peq-tools-bar` (bg-canvas, radius 12px, padding 9px 14px)
    let ab_label = t(lang, "abCompareLabel");
    let flat_b_label = t(lang, "abLoadFlatB");
    let edit_busy = app.peq_edit_busy();
    let eq_loud_label: SharedString = if comp_db.abs() > 0.05 {
        format!(
            "{} ({} {comp_db:+.1} dB)",
            t(lang, "loudnessMatch"),
            t(lang, "loudnessOffsetPrefix")
        )
        .into()
    } else {
        t(lang, "loudnessMatch")
    };
    let tone_label = t(lang, "testToneBtn");

    let row3 = div()
        .px(px(SPACE_4))
        .py(px(10.0))
        .rounded(px(RADIUS_INNER))
        .bg(pal.bg_canvas)
        .border_1()
        .border_color(pal.border_subtle)
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(FONT_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(ab_label),
                )
                .child({
                    let dim_busy = edit_busy && !peq_locked;
                    let ab_a = segmented_option_ex(
                        "ab-a",
                        "A",
                        app.ab_slot == AbSlot::A,
                        edit_busy,
                        dim_busy,
                        pal,
                    )
                    .when(!edit_busy, |el| {
                        el.on_click(cx.listener(|this, _, _, cx| {
                            this.select_ab_slot(AbSlot::A, cx);
                        }))
                    });
                    let ab_b = segmented_option_ex(
                        "ab-b",
                        "B",
                        app.ab_slot == AbSlot::B,
                        edit_busy,
                        dim_busy,
                        pal,
                    )
                    .when(!edit_busy, |el| {
                        el.on_click(cx.listener(|this, _, _, cx| {
                            this.select_ab_slot(AbSlot::B, cx);
                        }))
                    });
                    segmented_container(pal).child(ab_a).child(ab_b)
                })
                .child({
                    let dim_busy = edit_busy && !peq_locked;
                    subtle_tool_btn_ex(
                        "ab-copy",
                        Some(IconName::Copy),
                        if app.ab_slot == AbSlot::A {
                            "A→B".into()
                        } else {
                            "B→A".into()
                        },
                        false,
                        edit_busy,
                        dim_busy,
                        pal,
                    )
                    .tooltip(text_tooltip(t(lang, "abCopyToOther")))
                    .when(!edit_busy, |el| {
                        el.on_click(cx.listener(|this, _, _, cx| {
                            this.copy_ab_to_other(cx);
                        }))
                    })
                })
                .child({
                    let dim_busy = edit_busy && !peq_locked;
                    subtle_tool_btn_ex(
                        "ab-flat-b",
                        None,
                        flat_b_label,
                        false,
                        edit_busy,
                        dim_busy,
                        pal,
                    )
                    .when(!edit_busy, |el| {
                        el.on_click(cx.listener(|this, _, _, cx| {
                            this.flat_b_slot(cx);
                        }))
                    })
                })
                .child(if peq_locked {
                    animated_toggle_switch_visual("ab-loudness", app.loudness_match, &app.anim, pal)
                } else if edit_busy {
                    animated_toggle_switch_visual("ab-loudness", app.loudness_match, &app.anim, pal)
                        .opacity(0.5)
                } else {
                    animated_toggle_switch(
                        "ab-loudness",
                        app.loudness_match,
                        &app.anim,
                        pal,
                        cx.listener(|this, next, _, cx| {
                            this.loudness_match = *next;
                            this.schedule_live_ram_preview(cx);
                            cx.notify();
                        }),
                    )
                })
                .child(
                    div()
                        .text_size(px(FONT_CAPTION))
                        .text_color(pal.text_primary)
                        .child(eq_loud_label),
                )
                .when(caps.supports_dual_channel_peq(), |el| {
                    let is_dual = draft.dual_channel_peq;
                    let dim_busy = edit_busy && !peq_locked;
                    let ch_link = segmented_option_ex(
                        "ch-link",
                        "L+R",
                        !is_dual || app.peq_channel_edit == PeqChannelEdit::Linked,
                        edit_busy,
                        dim_busy,
                        pal,
                    )
                    .when(!edit_busy, |el| {
                        el.on_click(cx.listener(|this, _, _, cx| {
                            this.set_peq_channel_edit(PeqChannelEdit::Linked, cx);
                        }))
                    });
                    let ch_left = segmented_option_ex(
                        "ch-left",
                        "L",
                        is_dual && app.peq_channel_edit == PeqChannelEdit::Left,
                        edit_busy,
                        dim_busy,
                        pal,
                    )
                    .when(!edit_busy, |el| {
                        el.on_click(cx.listener(|this, _, _, cx| {
                            this.set_peq_channel_edit(PeqChannelEdit::Left, cx);
                        }))
                    });
                    let ch_right = segmented_option_ex(
                        "ch-right",
                        "R",
                        is_dual && app.peq_channel_edit == PeqChannelEdit::Right,
                        edit_busy,
                        dim_busy,
                        pal,
                    )
                    .when(!edit_busy, |el| {
                        el.on_click(cx.listener(|this, _, _, cx| {
                            this.set_peq_channel_edit(PeqChannelEdit::Right, cx);
                        }))
                    });
                    el.child(toolbar_divider(pal, 16.0))
                        .child(
                            segmented_container(pal)
                                .child(ch_link)
                                .child(ch_left)
                                .child(ch_right),
                        )
                        .when(is_dual, |el2| {
                            let copy_l_to_r = app.peq_channel_edit != PeqChannelEdit::Right;
                            el2.child(
                                subtle_tool_btn_ex(
                                    "ch-copy-lr",
                                    Some(IconName::Copy),
                                    if copy_l_to_r {
                                        "L→R".into()
                                    } else {
                                        "R→L".into()
                                    },
                                    false,
                                    edit_busy,
                                    dim_busy,
                                    pal,
                                )
                                .when(!edit_busy, |el| {
                                    el.on_click(cx.listener(move |this, _, _, cx| {
                                        this.copy_dual_channel_bands(copy_l_to_r, cx);
                                    }))
                                }),
                            )
                        })
                }),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(
                    subtle_tool_btn(
                        "toggle-rta",
                        Some(IconName::Activity),
                        t(lang, "rtaBtn"),
                        app.rta_enabled,
                        pal,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.rta_enabled = !this.rta_enabled;
                        this.audio_meter.set_rta_enabled(this.rta_enabled);
                        if !this.rta_enabled {
                            this.peq_rta_view.update(cx, |v, cx| v.clear(cx));
                        }
                        cx.notify();
                    })),
                )
                .child(
                    subtle_tool_btn(
                        "toggle-test-tone",
                        Some(IconName::AudioWaveform),
                        tone_label,
                        app.test_tone_open || app.test_tone.is_playing(),
                        pal,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.test_tone_open = !this.test_tone_open;
                        if !this.test_tone_open {
                            this.test_tone.stop();
                        }
                        cx.notify();
                    })),
                )
                .child(toolbar_divider(pal, 16.0))
                .when(app.overlay.is_some(), |el| {
                    el.when_some(dev_stats.as_ref(), |el2, ds| {
                        el2.child(pill(
                            format!("RMSE {:.2} dB", ds.rmse_db),
                            pal.ok_soft,
                            pal.ok,
                        ))
                    })
                    .child(
                        segmented_container(pal)
                            .child(
                                segmented_option(
                                    "vm-resp",
                                    t(lang, "chartViewResponse"),
                                    app.peq_view_mode == PeqViewMode::Response,
                                    pal,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.peq_view_mode = PeqViewMode::Response;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                segmented_option(
                                    "vm-dev",
                                    t(lang, "chartViewDeviation"),
                                    app.peq_view_mode == PeqViewMode::Deviation,
                                    pal,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.peq_view_mode = PeqViewMode::Deviation;
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                })
                .child({
                    let target_popover = if app.rendered_popover == Some(PopoverSlot::Target) {
                        let p_anim = app.popover_progress.clamp(0.0, 1.0);
                        let presets = builtin_target_presets(lang);
                        let mut list = div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .pr(px(8.0));
                        for (pid, lbl) in presets {
                            let active = app.target_preset_id == pid;
                            let pid_s = pid.to_string();
                            list = list.child(
                                div()
                                    .id(SharedString::from(format!("tgt-opt-{pid}")))
                                    .cursor_pointer()
                                    .flex_shrink_0()
                                    .h(px(CONTROL_HEIGHT))
                                    .min_h(px(CONTROL_HEIGHT))
                                    .px(px(10.0))
                                    .rounded(px(RADIUS_MINI))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .bg(if active {
                                        pal.accent_soft
                                    } else {
                                        transparent_black()
                                    })
                                    .hover({
                                        let h = if active {
                                            pal.accent_soft
                                        } else {
                                            pal.subtle_hover_bg()
                                        };
                                        move |s| s.bg(h)
                                    })
                                    .active({
                                        let a = pal.subtle_active_bg();
                                        move |s| if active { s } else { s.bg(a) }
                                    })
                                    .text_size(px(FONT_SUB))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if active { pal.accent } else { pal.text_primary })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.any_popover_open() {
                                            return;
                                        }
                                        this.close_all_popovers(cx);
                                        this.select_target_preset(pid_s.clone(), cx);
                                    }))
                                    .child(div().flex_1().min_w(px(0.0)).truncate().child(lbl))
                                    .when(active, |el| {
                                        el.child(lucide_icon(IconName::Check, 13.0, pal.accent))
                                    }),
                            );
                        }
                        for saved in &app.custom_targets {
                            let pid_s = format!("saved:{}", saved.id);
                            let active = app.target_preset_id == pid_s;
                            let del_id = saved.id.clone();
                            let del_hover = pal.danger_soft;
                            let del_active = pal.danger.opacity(0.22);
                            list = list.child(
                                div()
                                    .id(SharedString::from(format!("tgt-saved-{}", saved.id)))
                                    .cursor_pointer()
                                    .flex_shrink_0()
                                    .h(px(CONTROL_HEIGHT))
                                    .min_h(px(CONTROL_HEIGHT))
                                    .px(px(10.0))
                                    .rounded(px(RADIUS_MINI))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .bg(if active {
                                        pal.accent_soft
                                    } else {
                                        transparent_black()
                                    })
                                    .hover({
                                        let h = if active {
                                            pal.accent_soft
                                        } else {
                                            pal.subtle_hover_bg()
                                        };
                                        move |s| s.bg(h)
                                    })
                                    .active({
                                        let a = pal.subtle_active_bg();
                                        move |s| if active { s } else { s.bg(a) }
                                    })
                                    .text_size(px(FONT_SUB))
                                    .text_color(if active { pal.accent } else { pal.text_primary })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.any_popover_open() {
                                            return;
                                        }
                                        this.close_all_popovers(cx);
                                        this.select_target_preset(pid_s.clone(), cx);
                                    }))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .truncate()
                                            .child(saved.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("tgt-del-{}", saved.id)))
                                            .cursor_pointer()
                                            .flex_shrink_0()
                                            .p(px(3.0))
                                            .rounded(px(RADIUS_CHECK))
                                            .hover(move |s| s.bg(del_hover))
                                            .active(move |s| s.bg(del_active))
                                            .tooltip(text_tooltip(t(lang, "delete")))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.delete_custom_target(del_id.clone(), cx);
                                            }))
                                            .child(lucide_icon(IconName::X, 11.0, pal.text_muted)),
                                    ),
                            );
                        }
                        Some(
                            div()
                                .absolute()
                                .top(px(32.0))
                                .right_0()
                                .w(px(0.0))
                                .h(px(0.0))
                                .child(anchored_popover_shell(
                                    pal,
                                    Anchor::TopRight,
                                    0.0,
                                    p_anim,
                                    !app.target_menu_open,
                                    div().w(px(222.0)).pl(px(5.0)).py(px(5.0)).pr(px(2.0)).child(
                                        list.id("peq-target-pop-list")
                                            .max_h(px((vp_h - 140.0).clamp(160.0, 320.0)))
                                            .overflow_y_smooth_scrollbar()
                                            .scrollbar_compact()
                                            .scrollbar_inset_y(px(3.0))
                                            .scrollbar_right(px(0.0)),
                                    ),
                                )),
                        )
                    } else {
                        None
                    };

                    div()
                        .relative()
                        .flex_shrink_0()
                        .child(
                            div()
                                .id("peq-target-dropdown")
                                .cursor_pointer()
                                .flex_shrink_0()
                                .h(px(32.0))
                                .max_w(px(220.0))
                                .px(px(10.0))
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
                                .border_color(if app.target_menu_open {
                                    pal.accent
                                } else {
                                    pal.border_subtle
                                })
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .text_size(px(FONT_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .whitespace_nowrap()
                                .text_color(pal.text_primary)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let opening = !this.target_menu_open;
                                    this.close_all_popovers(cx);
                                    this.target_menu_open = opening;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .min_w(px(0.0))
                                        .truncate()
                                        .child(target_preset_label(app, &app.target_preset_id, lang)),
                                )
                                .child(lucide_icon(
                                    IconName::ChevronDown,
                                    12.0,
                                    pal.text_secondary,
                                )),
                        )
                        .when_some(target_popover, |el, pop| el.child(pop))
                }),
        );

    // Collapsible Acoustic Test Tone Panel
    let test_tone_panel = test_tone_bar::render_test_tone_panel(app, peq_locked, lang, pal, cx);

    let table = band_table::render_band_table(app, &draft, &caps, peq_locked, lang, pal, cx);

    let mut studio_card = card_box(pal)
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(row1)
        .child(action_strip);

    if let Some(sb) = slot_bar {
        studio_card = studio_card.child(sb);
    }
    if has_banners {
        studio_card = studio_card.child(banners);
    }

    // Build full chart legend matching `.peq-svg-footer`
    let mut legend = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(14.0))
        .text_size(px(FONT_CAPTION))
        .text_color(pal.text_secondary);

    if app.peq_view_mode == PeqViewMode::Deviation {
        legend = legend.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(div().w(px(14.0)).h(px(2.0)).bg(pal.ok))
                .child(t(lang, "legendDeviation")),
        );
    } else {
        legend = legend.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(div().w(px(14.0)).h(px(2.0)).bg(pal.accent))
                .child(if draft.dual_channel_peq {
                    format!("{} (L)", t(lang, "legendEq")).into()
                } else {
                    t(lang, "legendEq")
                }),
        );
        if draft.dual_channel_peq {
            legend = legend.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(div().w(px(14.0)).h(px(2.0)).bg(pal.channel_right))
                    .child(format!("{} (R)", t(lang, "legendEq"))),
            );
        }
        if let Some(ov) = &app.overlay {
            legend = legend.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(div().w(px(14.0)).h(px(2.0)).bg(pal.warn))
                    .child(ov.target_label.clone()),
            );
            if ov.measured_db.is_some() {
                legend = legend
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(div().w(px(14.0)).h(px(2.0)).bg(pal.text_muted))
                            .child(t(lang, "legendRaw")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(div().w(px(14.0)).h(px(2.0)).bg(pal.ok))
                            .child(t(lang, "legendEqd")),
                    );
            }
        }
    }

    let mut peq_body = div()
        .relative()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .when(peq_locked, |el| el.opacity(0.45))
        .child(row2)
        .child(row3);

    if let Some(tt) = test_tone_panel {
        peq_body = peq_body.child(tt);
    }

    peq_body = peq_body
        .child(
            div()
                .rounded(px(RADIUS_INNER))
                .bg(pal.bg_canvas)
                .border_1()
                .border_color(pal.border_subtle)
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(graph::render_peq_canvas(
                    app, pal, vp_h, combined, dev_stats, cx,
                ))
                .child(
                    div()
                        .px(px(SPACE_4))
                        .py(px(9.0))
                        .border_t_1()
                        .border_color(pal.border_subtle)
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(legend)
                        .child(
                            div()
                                .text_size(px(FONT_CAPTION))
                                .text_color(pal.text_muted)
                                .child(t(lang, "dragHint")),
                        ),
                ),
        )
        .child(table)
        .when(peq_locked, |el| {
            // Physically block every click, drag, and hover inside the disabled PEQ area
            // while still letting vertical wheel scrolling pass through to the page.
            el.child(
                div()
                    .id("peq-disabled-shield")
                    .absolute()
                    .inset_0()
                    .cursor_default()
                    .block_mouse_except_scroll()
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_mouse_down(MouseButton::Right, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_mouse_move(|_, _, cx| {
                        cx.stop_propagation();
                    }),
            )
        });

    studio_card = studio_card.child(peq_body);

    div()
        .size_full()
        .flex()
        .flex_col()
        .child(sub_header)
        .child(
            div()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .bg(pal.workspace_bg)
                .overflow_hidden()
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(
                            div()
                                .w_full()
                                .max_w(px(1440.0))
                                .min_w(px(0.0))
                                .px(px(if vp_w < 920.0 { 16.0 } else { 28.0 }))
                                .pt(px(if vp_h < 640.0 { 12.0 } else { 20.0 }))
                                .pb(px(24.0))
                                .child(studio_card),
                        )
                        .overflow_y_smooth_scrollbar()
                        .id("peq-scroll")
                        .scrollbar_inset_y(px(8.0))
                        .scrollbar_right(px(2.0)),
                ),
        )
        .into_any_element()
}

pub fn render_band_node_context_menu(
    app: &AudioFlowApp,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> Option<AnyElement> {
    let Some(PopoverSlot::BandNodeContext(idx)) = app.rendered_popover else {
        return None;
    };
    let (menu_idx, x, y) = app.rendered_band_node_context_menu?;
    if menu_idx != idx {
        return None;
    }
    let dev = app.active_device()?;
    let caps = dev.capabilities.as_ref()?;
    let draft = app.draft_hw.as_ref()?;
    let bands = app.active_peq_bands(draft);
    let band = bands.get(idx)?;
    let lang = app.lang();
    let cur_ft = band.filter_type;
    let cur_en = band.enabled;
    let is_solo = app.solo_band_idx == Some(idx);
    let supported_fts: Vec<FilterType> = caps.selectable_filter_types_for_band(idx);
    let caps_clone = caps.clone();
    let supports_custom_bands = caps.uses_soft_eq_peq();
    let can_delete =
        supports_custom_bands && bands.len() > audioflow_core::soft_eq::MIN_SOFT_EQ_BAND_COUNT;

    let p_anim = app.popover_progress.clamp(0.0, 1.0);
    let slide_y = (1.0 - p_anim) * -6.0;

    let mut ft_row = div()
        .flex()
        .flex_wrap()
        .gap(px(4.0))
        .px(px(6.0))
        .py(px(4.0));
    for ft in supported_fts {
        let active = cur_ft == ft;
        let caps_ft = caps_clone.clone();
        let hover_bg = if active {
            pal.accent_hover
        } else {
            pal.subtle_hover_bg()
        };
        let active_bg = if active {
            pal.accent_hover
        } else {
            pal.subtle_active_bg()
        };
        ft_row = ft_row.child(
            div()
                .id(SharedString::from(format!("bnode-ft-{idx}-{ft:?}")))
                .cursor_pointer()
                .h(px(26.0))
                .px(px(8.0))
                .rounded(px(RADIUS_MINI))
                .bg(if active { pal.accent } else { pal.bg_elevated })
                .hover(move |s| s.bg(hover_bg))
                .active(move |s| s.bg(active_bg))
                .text_color(if active {
                    pal.accent_contrast
                } else {
                    pal.text_primary
                })
                .text_size(px(FONT_MICRO))
                .font_weight(FontWeight::SEMIBOLD)
                .flex()
                .items_center()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.any_popover_open() {
                        return;
                    }
                    this.close_all_popovers(cx);
                    if let Some(mut next) = this.active_peq_bands_cloned() {
                        if let Some(b) = next.get_mut(idx) {
                            b.filter_type = ft;
                            let (q_min, q_max) = caps_ft.q_range_for_band_filter(idx, ft);
                            b.q = b.q.clamp(q_min, q_max);
                            this.update_peq_bands(next, None, true, cx);
                        }
                    }
                }))
                .child(filter_label(ft)),
        );
    }

    let menu_item = |id: String, icon: IconName, label: SharedString, danger: bool| {
        let fg = if danger { pal.danger } else { pal.text_primary };
        let hover_bg = if danger {
            pal.danger_soft
        } else {
            pal.subtle_hover_bg()
        };
        let active_bg = if danger {
            pal.danger_soft
        } else {
            pal.subtle_active_bg()
        };
        div()
            .id(SharedString::from(id))
            .cursor_pointer()
            .h(px(crate::theme::CONTROL_HEIGHT))
            .px(px(10.0))
            .rounded(px(RADIUS_MINI))
            .hover(move |s| s.bg(hover_bg))
            .active(move |s| s.bg(active_bg))
            .flex()
            .items_center()
            .gap(px(8.0))
            .text_size(px(FONT_SUB))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .child(div().flex_shrink_0().child(lucide_icon(
                icon,
                13.0,
                if danger {
                    pal.danger
                } else {
                    pal.text_secondary
                },
            )))
            .child(div().flex_1().min_w(px(0.0)).truncate().child(label))
    };

    let content = frosted_popover_box(pal)
        .w(px(244.0))
        .p(px(6.0))
        .occlude()
        .when(p_anim < 0.999, |el| el.opacity(p_anim))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .px(px(8.0))
                .py(px(4.0))
                .font_family(FONT_MONO)
                .text_size(px(FONT_MICRO))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text_muted)
                .child(format!(
                    "#{} · {:.0} Hz · Q {:.2}",
                    idx + 1,
                    band.freq,
                    band.q
                )),
        )
        .child(ft_row)
        .child(div().h(px(1.0)).my(px(2.0)).bg(pal.border_subtle))
        .child(
            menu_item(
                format!("bnode-en-{idx}"),
                if cur_en {
                    IconName::EyeOff
                } else {
                    IconName::Eye
                },
                if cur_en {
                    t(lang, "bandCtxDisable")
                } else {
                    t(lang, "bandCtxEnable")
                },
                false,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.any_popover_open() {
                    return;
                }
                this.close_all_popovers(cx);
                if let Some(mut next) = this.active_peq_bands_cloned() {
                    if let Some(b) = next.get_mut(idx) {
                        b.enabled = !b.enabled;
                        this.update_peq_bands(next, None, true, cx);
                    }
                }
            })),
        )
        .child(
            menu_item(
                format!("bnode-solo-{idx}"),
                IconName::Headphones,
                if is_solo {
                    t(lang, "bandCtxUnsolo")
                } else {
                    t(lang, "soloBand")
                },
                false,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.any_popover_open() {
                    return;
                }
                this.close_all_popovers(cx);
                this.toggle_band_solo(idx, cx);
            })),
        )
        .child(
            menu_item(
                format!("bnode-reset-{idx}"),
                IconName::RotateCcw,
                t(lang, "resetBand"),
                false,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.any_popover_open() {
                    return;
                }
                this.close_all_popovers(cx);
                if let Some(mut next) = this.active_peq_bands_cloned() {
                    if let Some(b) = next.get_mut(idx) {
                        b.enabled = true;
                        b.filter_type = FilterType::PK;
                        b.gain = 0.0;
                        b.q = 1.0;
                        this.update_peq_bands(next, None, true, cx);
                    }
                }
            })),
        )
        .when(can_delete, |el| {
            el.child(
                menu_item(
                    format!("bnode-del-{idx}"),
                    IconName::Trash,
                    t(lang, "removeBand"),
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.any_popover_open() {
                        return;
                    }
                    this.close_all_popovers(cx);
                    this.remove_soft_eq_band(idx, cx);
                })),
            )
        });

    Some(
        deferred(
            anchored()
                .position(point(px(x), px(y + slide_y)))
                .anchor(Anchor::TopLeft)
                .snap_to_window_with_margin(Edges::all(px(12.0)))
                .child(content),
        )
        .with_priority(2)
        .into_any_element(),
    )
}
