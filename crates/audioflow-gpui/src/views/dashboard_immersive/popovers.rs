use super::*;
use crate::anim::SpringPreset;
use crate::app::PresetPopoverTab;
use crate::theme::{
    contrast_on_color, FONT_CAPTION, FONT_MICRO, FONT_NANO, FONT_SUB, RADIUS_CONTROL, RADIUS_MINI,
    RADIUS_PILL,
};

/// Computes the combined trigger button icon & label for the unified Presets button
/// (merges active Scene Profile and active Headphone Preset cleanly).
pub fn preset_trigger_display(
    app: &AudioFlowApp,
    dev: &UnifiedDevice,
    lang: &str,
) -> (IconName, SharedString) {
    let active_prof = app
        .active_profile_id
        .as_deref()
        .and_then(|id| app.profiles.iter().find(|p| p.id == id))
        .map(|p| p.name.as_str());
    let active_hp = app.active_headphone_for(dev).map(|hp| hp.name.as_str());

    match (active_prof, active_hp) {
        (Some(p), Some(h)) => (IconName::Bookmark, format!("{p} · {h}").into()),
        (Some(p), None) => (IconName::Bookmark, p.to_string().into()),
        (None, Some(h)) => (IconName::Headphones, h.to_string().into()),
        (None, None) => (IconName::Bookmark, t(lang, "presetListTitle")),
    }
}

fn render_preset_tab_switcher(
    app: &AudioFlowApp,
    pal: &AppPalette,
    scenes_count: usize,
    hp_count: usize,
    cx: &mut Context<AudioFlowApp>,
) -> Div {
    let lang = app.lang();
    let active_idx = match app.preset_popover_tab {
        PresetPopoverTab::Scenes => 0usize,
        PresetPopoverTab::Headphones => 1usize,
    };
    let slide = app
        .anim
        .sample_spring("preset-pop-tab", active_idx as f32, SpringPreset::Snappy);
    let thumb_color = pal.accent;
    let active_fg = contrast_on_color(thumb_color);

    let thumb_canvas = canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let pad = 3.0_f32;
            let inner_w = (f32::from(bounds.size.width) - pad * 2.0).max(1.0);
            let inner_h = (f32::from(bounds.size.height) - pad * 2.0).max(1.0);
            let seg_w = inner_w * 0.5;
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

    let tab_btn = |id: &'static str,
                       tab: PresetPopoverTab,
                       icon: IconName,
                       label: SharedString,
                       count: usize,
                       is_active: bool| {
        let hover_fg = pal.text_primary;
        let fg = if is_active {
            active_fg
        } else {
            pal.text_secondary
        };
        let icon_fg = if is_active { active_fg } else { pal.text_muted };
        let badge_bg = if is_active {
            active_fg.opacity(0.20)
        } else {
            pal.bg_elevated
        };
        let badge_fg = if is_active { active_fg } else { pal.text_muted };
        div()
            .id(id)
            .cursor_pointer()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .px(px(8.0))
            .rounded(px(RADIUS_PILL))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(5.0))
            .text_size(px(FONT_CAPTION))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .when(!is_active, |el| el.hover(move |s| s.text_color(hover_fg)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.preset_popover_tab != tab {
                    this.preset_popover_tab = tab;
                    cx.notify();
                }
            }))
            .child(lucide_icon(icon, 13.0, icon_fg))
            .child(div().min_w(px(0.0)).truncate().child(label))
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(5.5))
                    .py(px(0.5))
                    .rounded(px(RADIUS_PILL))
                    .bg(badge_bg)
                    .text_size(px(FONT_NANO))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(badge_fg)
                    .child(format!("{count}")),
            )
    };

    div()
        .relative()
        .mr(px(6.0))
        .h(px(CONTROL_HEIGHT))
        .p(px(3.0))
        .rounded(px(RADIUS_PILL))
        .bg(pal.bg_canvas)
        .border_1()
        .border_color(pal.border_subtle)
        .overflow_hidden()
        .child(div().absolute().inset_0().child(thumb_canvas))
        .child(
            div()
                .relative()
                .size_full()
                .flex()
                .items_stretch()
                .child(tab_btn(
                    "preset-tab-scenes",
                    PresetPopoverTab::Scenes,
                    IconName::Bookmark,
                    t(lang, "presetListTitle"),
                    scenes_count,
                    active_idx == 0,
                ))
                .child(tab_btn(
                    "preset-tab-headphones",
                    PresetPopoverTab::Headphones,
                    IconName::Headphones,
                    t(lang, "hpLibraryBtn"),
                    hp_count,
                    active_idx == 1,
                )),
        )
}

struct PresetCardSpec {
    id_prefix: &'static str,
    item_id: String,
    name: String,
    summary: String,
    is_active: bool,
    auto_apply_badge: bool,
    busy: bool,
}

fn render_preset_empty_state(
    btn_id: &'static str,
    hint: SharedString,
    btn_label: SharedString,
    busy: bool,
    pal: &AppPalette,
    on_create: impl Fn(&mut AudioFlowApp, &mut Window, &mut Context<AudioFlowApp>) + 'static,
    cx: &mut Context<AudioFlowApp>,
) -> Div {
    div()
        .px(px(12.0))
        .py(px(18.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(10.0))
        .child(
            div()
                .text_center()
                .text_size(px(FONT_CAPTION))
                .text_color(pal.text_muted)
                .child(hint),
        )
        .child(
            action_btn_opts(btn_id, btn_label, true, busy, pal).when(!busy, |el| {
                el.on_click(cx.listener(move |this, _, window, cx| {
                    if !this.any_popover_open() {
                        return;
                    }
                    this.close_all_popovers(cx);
                    on_create(this, window, cx);
                }))
            }),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_preset_item_card(
    spec: PresetCardSpec,
    lang: &str,
    pal: &AppPalette,
    on_apply: impl Fn(&mut AudioFlowApp, &mut Context<AudioFlowApp>) + 'static,
    on_edit: impl Fn(&mut AudioFlowApp, &mut Window, &mut Context<AudioFlowApp>) + 'static,
    on_delete: impl Fn(&mut AudioFlowApp, &mut Context<AudioFlowApp>) + 'static,
    cx: &mut Context<AudioFlowApp>,
) -> Stateful<Div> {
    let PresetCardSpec {
        id_prefix,
        item_id,
        name,
        summary,
        is_active,
        auto_apply_badge,
        busy,
    } = spec;

    let inactive_card_bg = pal.badge_neutral_bg();
    let inactive_card_hover_bg = pal.subtle_hover_bg();
    let inactive_card_border = pal.border_subtle;
    let apply_btn_bg = pal.subtle_hover_bg();
    let apply_btn_hover_bg = pal.subtle_active_bg();
    let on_apply = Rc::new(on_apply);
    let on_apply_btn = Rc::clone(&on_apply);

    let mut title_row = div()
        .min_w(px(0.0))
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .min_w(px(0.0))
                .text_size(px(FONT_SUB))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if is_active {
                    pal.accent
                } else {
                    pal.text_primary
                })
                .truncate()
                .child(name),
        );
    if is_active {
        title_row = title_row.child(
            div()
                .flex_shrink_0()
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(RADIUS_PILL))
                .bg(pal.accent_soft)
                .text_size(px(FONT_NANO))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.accent)
                .child(t(lang, "presetActive")),
        );
    }
    if auto_apply_badge {
        title_row = title_row.child(
            div()
                .flex_shrink_0()
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(RADIUS_PILL))
                .bg(pal.ok_soft)
                .text_size(px(FONT_NANO))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.ok)
                .child(t(lang, "presetAutoBadge")),
        );
    }

    let hover_border = if is_active {
        pal.accent.opacity(0.75)
    } else {
        pal.border_strong
    };
    let icon_hover = pal.subtle_hover_bg();
    let icon_active = pal.subtle_active_bg();
    let danger_soft = pal.danger_soft;
    let danger_active = pal.danger.opacity(0.22);
    let apply_btn_active_bg = pal.subtle_active_bg();

    div()
        .id(SharedString::from(format!("preset-card-{id_prefix}-{item_id}")))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(RADIUS_CONTROL))
        .bg(if is_active {
            pal.accent_soft.opacity(0.6)
        } else {
            inactive_card_bg
        })
        .border_1()
        .border_color(if is_active {
            pal.accent.opacity(0.55)
        } else {
            inactive_card_border
        })
        .hover(move |s| {
            if is_active {
                s.border_color(hover_border)
            } else {
                s.bg(inactive_card_hover_bg).border_color(hover_border)
            }
        })
        .child(
            div()
                .id(SharedString::from(format!("apply-{id_prefix}-{item_id}")))
                .when(!is_active && !busy, |el| {
                    el.cursor_pointer().on_click(cx.listener(
                        move |this, _, _, cx| {
                            if !this.any_popover_open() {
                                return;
                            }
                            this.close_all_popovers(cx);
                            on_apply(this, cx);
                        },
                    ))
                })
                .when(is_active || busy, |el| el.cursor_default())
                .when(busy, |el| el.opacity(0.55))
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(title_row)
                .when(!summary.is_empty(), |el| {
                    el.child(
                        div()
                            .text_size(px(FONT_MICRO))
                            .text_color(pal.text_muted)
                            .truncate()
                            .child(summary),
                    )
                }),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(4.0))
                .when(!is_active, |el| {
                    el.child(
                        div()
                            .id(SharedString::from(format!(
                                "apply-btn-{id_prefix}-{item_id}"
                            )))
                            .h(px(28.0))
                            .px(px(10.0))
                            .rounded(px(RADIUS_MINI))
                            .bg(apply_btn_bg)
                            .when(!busy, |el| {
                                el.cursor_pointer()
                                    .hover(move |s| s.bg(apply_btn_hover_bg))
                                    .active(move |s| s.bg(apply_btn_active_bg))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.any_popover_open() {
                                            return;
                                        }
                                        this.close_all_popovers(cx);
                                        on_apply_btn(this, cx);
                                    }))
                            })
                            .when(busy, |el| el.cursor_default().opacity(0.45))
                            .flex()
                            .items_center()
                            .text_size(px(FONT_MICRO))
                            .font_weight(FontWeight::MEDIUM)
                            .whitespace_nowrap()
                            .text_color(pal.text_primary)
                            .child(t(lang, "presetApply")),
                    )
                })
                .child(
                    div()
                        .id(SharedString::from(format!("edit-{id_prefix}-{item_id}")))
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(RADIUS_MINI))
                        .flex()
                        .items_center()
                        .justify_center()
                        .tooltip(text_tooltip(t(lang, "edit")))
                        .when(!busy, |el| {
                            el.cursor_pointer()
                                .hover(move |s| s.bg(icon_hover))
                                .active(move |s| s.bg(icon_active))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if !this.any_popover_open() {
                                        return;
                                    }
                                    this.close_all_popovers(cx);
                                    on_edit(this, window, cx);
                                }))
                        })
                        .when(busy, |el| el.cursor_default().opacity(0.45))
                        .child(lucide_icon(IconName::Pencil, 13.0, pal.text_muted)),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("del-{id_prefix}-{item_id}")))
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(RADIUS_MINI))
                        .flex()
                        .items_center()
                        .justify_center()
                        .tooltip(text_tooltip(t(lang, "delete")))
                        .when(!busy, |el| {
                            el.cursor_pointer()
                                .hover(move |s| s.bg(danger_soft))
                                .active(move |s| s.bg(danger_active))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.any_popover_open() {
                                        return;
                                    }
                                    this.close_all_popovers(cx);
                                    on_delete(this, cx);
                                }))
                        })
                        .when(busy, |el| el.cursor_default().opacity(0.45))
                        .child(lucide_icon(IconName::Trash, 13.0, pal.danger)),
                ),
        )
}

pub fn render_profiles_popover_floating(
    app: &AudioFlowApp,
    pal: &AppPalette,
    align_right: bool,
    trigger_h: f32,
    cx: &mut Context<AudioFlowApp>,
) -> Option<AnyElement> {
    if app.rendered_popover != Some(PopoverSlot::Profiles) {
        return None;
    }
    let lang = app.lang();
    let profiles = app.matching_profiles_for_active();
    let scenes_count = profiles.len();
    let hp_count = app.headphones.len();
    let p_anim = app.popover_progress.clamp(0.0, 1.0);
    let tab = app.preset_popover_tab;
    let add_busy = app.profile_applying || app.profile_io_busy || app.busy;

    let scroll_id = match tab {
        PresetPopoverTab::Scenes => "profiles-popover-scroll",
        PresetPopoverTab::Headphones => "headphones-popover-scroll",
    };
    let mut list = div()
        .max_h(px(276.0))
        .pr(px(4.0))
        .overflow_y_smooth_scrollbar()
        .id(scroll_id)
        .reset_on_change(app.popover_gen)
        .scrollbar_compact()
        .scrollbar_inset_y(px(3.0))
        .scrollbar_right(px(0.0))
        .flex()
        .flex_col()
        .gap(px(6.0));

    let show_footer = match tab {
        PresetPopoverTab::Scenes => {
            if profiles.is_empty() {
                list = list.child(render_preset_empty_state(
                    "empty-prof-create",
                    t(lang, "presetEmptyHint"),
                    t(lang, "newProfile"),
                    add_busy,
                    pal,
                    |this, window, cx| this.open_profile_modal(None, window, cx),
                    cx,
                ));
                false
            } else {
                let prof_busy = app.profile_applying || app.profile_io_busy;
                for p in profiles {
                    let pid = p.id.clone();
                    let pid_edit = p.clone();
                    let pid_del = p.id.clone();
                    let pname_del = p.name.clone();
                    let is_active = app.active_profile_id.as_deref() == Some(p.id.as_str());
                    let summary = format_profile_summary(&p, lang);
                    list = list.child(render_preset_item_card(
                        PresetCardSpec {
                            id_prefix: "prof",
                            item_id: p.id,
                            name: p.name,
                            summary,
                            is_active,
                            auto_apply_badge: p.auto_apply_on_connect,
                            busy: prof_busy,
                        },
                        lang,
                        pal,
                        move |this, cx| this.apply_profile(pid.clone(), cx),
                        move |this, window, cx| this.open_profile_modal(Some(&pid_edit), window, cx),
                        move |this, cx| {
                            this.open_modal(
                                ActiveModal::ConfirmDeleteProfile {
                                    id: pid_del.clone(),
                                    name: pname_del.clone(),
                                },
                                cx,
                            );
                        },
                        cx,
                    ));
                }
                true
            }
        }
        PresetPopoverTab::Headphones => {
            let active_hp_id = app
                .active_device()
                .and_then(|dev| app.settings.active_headphone_ids.get(&dev.device_key))
                .cloned();
            if app.headphones.is_empty() {
                list = list.child(render_preset_empty_state(
                    "empty-hp-create",
                    t(lang, "hpEmptyHint"),
                    t(lang, "hpAddNew"),
                    add_busy,
                    pal,
                    |this, window, cx| this.open_headphone_modal(None, window, cx),
                    cx,
                ));
                false
            } else {
                let hp_busy =
                    app.profile_applying || app.profile_io_busy || app.busy || app.peq_saving;
                for hp in &app.headphones {
                    let hp_id = hp.id.clone();
                    let hp_edit = hp.clone();
                    let hp_del_id = hp.id.clone();
                    let hp_del_name = hp.name.clone();
                    let is_active = active_hp_id.as_deref() == Some(hp.id.as_str());
                    let active_bands = hp
                        .bands
                        .iter()
                        .filter(|b| {
                            b.enabled
                                && (b.gain.abs() >= 0.05
                                    || b.filter_type != audioflow_core::model::FilterType::PK)
                        })
                        .count();
                    let mut meta_parts = vec![format!("{active_bands}B PEQ")];
                    if let Some(cap) = hp.safe_volume_limit_percent {
                        meta_parts.push(format!("≤{cap}%"));
                    }
                    if let Some(gm) = hp.recommended_gain_mode {
                        meta_parts.push(format_gain_mode(gm, lang).to_string());
                    }
                    list = list.child(render_preset_item_card(
                        PresetCardSpec {
                            id_prefix: "hp",
                            item_id: hp.id.clone(),
                            name: hp.name.clone(),
                            summary: meta_parts.join(" · "),
                            is_active,
                            auto_apply_badge: false,
                            busy: hp_busy,
                        },
                        lang,
                        pal,
                        move |this, cx| this.apply_headphone_preset(hp_id.clone(), cx),
                        move |this, window, cx| {
                            this.open_headphone_modal(Some(&hp_edit), window, cx)
                        },
                        move |this, cx| {
                            this.open_modal(
                                ActiveModal::ConfirmDeleteHeadphone {
                                    id: hp_del_id.clone(),
                                    name: hp_del_name.clone(),
                                },
                                cx,
                            );
                        },
                        cx,
                    ));
                }
                true
            }
        }
    };

    let footer = show_footer.then(|| {
        let (btn_id, btn_label) = match tab {
            PresetPopoverTab::Scenes => ("prof-pop-add", t(lang, "newProfile")),
            PresetPopoverTab::Headphones => ("hp-pop-add", t(lang, "hpAddNew")),
        };
        div()
            .mr(px(6.0))
            .pt(px(8.0))
            .border_t_1()
            .border_color(pal.border_subtle)
            .flex()
            .items_center()
            .justify_end()
            .child(
                action_btn_opts(btn_id, btn_label, false, add_busy, pal).when(!add_busy, |el| {
                    el.on_click(cx.listener(move |this, _, window, cx| {
                        if !this.any_popover_open() {
                            return;
                        }
                        this.close_all_popovers(cx);
                        match tab {
                            PresetPopoverTab::Scenes => {
                                this.open_profile_modal(None, window, cx);
                            }
                            PresetPopoverTab::Headphones => {
                                this.open_headphone_modal(None, window, cx);
                            }
                        }
                    }))
                }),
            )
    });

    let content = div()
        .w(px(348.0))
        .pl(px(10.0))
        .py(px(10.0))
        .pr(px(4.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(render_preset_tab_switcher(
            app,
            pal,
            scenes_count,
            hp_count,
            cx,
        ))
        .child(list)
        .when_some(footer, |el, f| el.child(f));

    let anchor = if align_right {
        Anchor::TopRight
    } else {
        Anchor::TopLeft
    };
    Some(
        div()
            .absolute()
            .top(px(trigger_h))
            .when(align_right, |el| el.right_0())
            .when(!align_right, |el| el.left_0())
            .w(px(0.0))
            .h(px(0.0))
            .child(anchored_popover_shell(
                pal,
                anchor,
                0.0,
                p_anim,
                !app.profiles_menu_open,
                content,
            ))
            .into_any_element(),
    )
}

const FORMAT_LIST_MAX_H: f32 = 268.0;
const FORMAT_ROW_GAP: f32 = 4.0;

fn format_popover_initial_scroll_y(total_count: usize, active_idx: Option<usize>) -> f32 {
    if total_count == 0 {
        return 0.0;
    }
    let total_h = total_count as f32 * CONTROL_HEIGHT
        + total_count.saturating_sub(1) as f32 * FORMAT_ROW_GAP;
    let max_scroll = (total_h - FORMAT_LIST_MAX_H).max(0.0);
    active_idx
        .map(|idx| {
            let row_center =
                idx as f32 * (CONTROL_HEIGHT + FORMAT_ROW_GAP) + CONTROL_HEIGHT * 0.5;
            (row_center - FORMAT_LIST_MAX_H * 0.5).clamp(0.0, max_scroll)
        })
        .unwrap_or(0.0)
}

pub fn render_format_popover_floating(
    app: &AudioFlowApp,
    dev: &UnifiedDevice,
    pal: &AppPalette,
    min_width: Option<f32>,
    trigger_h: f32,
    cx: &mut Context<AudioFlowApp>,
) -> Option<AnyElement> {
    if app.rendered_popover != Some(PopoverSlot::Format) || dev.supported_formats.is_empty() {
        return None;
    }
    let ep_id = dev.endpoint_id.clone();
    let p_anim = app.popover_progress.clamp(0.0, 1.0);

    let active_idx = dev
        .current_format
        .and_then(|cur| dev.supported_formats.iter().position(|&f| f == cur));
    let initial_scroll_y =
        format_popover_initial_scroll_y(dev.supported_formats.len(), active_idx);

    let mut list = div()
        .max_h(px(FORMAT_LIST_MAX_H))
        .pr(px(4.0))
        .overflow_y_smooth_scrollbar()
        .id("format-popover-scroll")
        .reset_on_change(app.popover_gen)
        .initial_scroll_y(initial_scroll_y)
        .scrollbar_compact()
        .scrollbar_inset_y(px(3.0))
        .scrollbar_right(px(0.0))
        .flex()
        .flex_col()
        .gap(px(FORMAT_ROW_GAP));

    for fmt in &dev.supported_formats {
        let f = *fmt;
        let ep_f = ep_id.clone();
        let active = dev.current_format == Some(f);
        let hover_bg = if active {
            pal.accent_soft
        } else {
            pal.subtle_hover_bg()
        };
        let active_bg = pal.subtle_active_bg();
        list = list.child(
            div()
                .id(SharedString::from(format!(
                    "fmt-opt-{}-{}-{}",
                    f.channels, f.bit_depth, f.sample_rate
                )))
                .cursor_pointer()
                .flex_shrink_0()
                .h(px(CONTROL_HEIGHT))
                .min_h(px(CONTROL_HEIGHT))
                .px(px(12.0))
                .rounded(px(RADIUS_MINI))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .bg(if active {
                    pal.accent_soft
                } else {
                    transparent_black()
                })
                .hover(move |s| s.bg(hover_bg))
                .active(move |s| if active { s } else { s.bg(active_bg) })
                .font_family(FONT_MONO)
                .text_size(px(FONT_SUB))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if active { pal.accent } else { pal.text_primary })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.any_popover_open() {
                        return;
                    }
                    this.close_all_popovers(cx);
                    if active || this.format_saving {
                        return;
                    }
                    this.set_audio_format(ep_f.clone(), f, cx);
                }))
                .child(div().whitespace_nowrap().child(format_audio_format(f)))
                .when(active, |el| {
                    el.child(lucide_icon(IconName::Check, 14.0, pal.accent))
                }),
        );
    }

    let mut content = div().pl(px(6.0)).py(px(6.0)).pr(px(4.0)).child(list);
    content = if let Some(w) = min_width {
        content.w(px(w.max(256.0)))
    } else {
        content.min_w(px(268.0))
    };

    Some(
        div()
            .absolute()
            .top(px(trigger_h))
            .left_0()
            .w(px(0.0))
            .h(px(0.0))
            .child(anchored_popover_shell(
                pal,
                Anchor::TopLeft,
                0.0,
                p_anim,
                !app.format_menu_open,
                content,
            ))
            .into_any_element(),
    )
}

pub type GlassBackdrop = (
    Rc<Cell<Bounds<Pixels>>>,
    Option<std::sync::Arc<RenderImage>>,
);

#[cfg(test)]
mod tests {
    use super::format_popover_initial_scroll_y;

    #[test]
    fn format_popover_centers_selected_item_and_clamps_edges() {
        assert_eq!(format_popover_initial_scroll_y(0, None), 0.0);
        assert_eq!(format_popover_initial_scroll_y(4, Some(3)), 0.0);
        assert_eq!(format_popover_initial_scroll_y(16, None), 0.0);
        assert_eq!(format_popover_initial_scroll_y(16, Some(0)), 0.0);

        let mid = format_popover_initial_scroll_y(16, Some(8));
        assert!((mid - 204.0).abs() < 0.01, "expected 204.0, got {mid}");

        let bottom = format_popover_initial_scroll_y(16, Some(15));
        assert!((bottom - 368.0).abs() < 0.01, "expected 368.0, got {bottom}");
    }
}
