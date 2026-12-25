use super::*;
use crate::theme::{FONT_CAPTION, FONT_MICRO, FONT_NANO, FONT_SUB, RADIUS_CONTROL, RADIUS_MINI, RADIUS_PILL};

pub fn render_headphones_popover_floating(
    app: &AudioFlowApp,
    pal: &AppPalette,
    align_right: bool,
    trigger_h: f32,
    cx: &mut Context<AudioFlowApp>,
) -> Option<AnyElement> {
    if app.rendered_popover != Some(PopoverSlot::Headphones) {
        return None;
    }
    let lang = app.lang();
    let p_anim = app.popover_progress.clamp(0.0, 1.0);
    let active_hp_id = app
        .active_device()
        .and_then(|dev| app.settings.active_headphone_ids.get(&dev.device_key))
        .cloned();
    let count = app.headphones.len();

    let mut list = div()
        .max_h(px(272.0))
        .pr(px(4.0))
        .overflow_y_smooth_scrollbar()
        .id("headphones-popover-scroll")
        .scrollbar_compact()
        .scrollbar_inset_y(px(3.0))
        .scrollbar_right(px(0.0))
        .flex()
        .flex_col()
        .gap(px(6.0));

    if app.headphones.is_empty() {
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
                        .text_size(px(FONT_CAPTION))
                        .text_color(pal.text_muted)
                        .child(t(lang, "hpEmptyHint")),
                )
                .child(
                    action_btn("empty-hp-create", t(lang, "hpAddNew"), true, pal).on_click(
                        cx.listener(|this, _, window, cx| {
                            if !this.any_popover_open() {
                                return;
                            }
                            this.headphones_menu_open = false;
                            this.open_headphone_modal(None, window, cx);
                        }),
                    ),
                ),
        );
    } else {
        let hp_busy = app.profile_applying || app.profile_io_busy || app.busy || app.peq_saving;
        for hp in &app.headphones {
            let hp_id = hp.id.clone();
            let hp_id_btn = hp.id.clone();
            let hp_edit = hp.clone();
            let hp_del_id = hp.id.clone();
            let hp_del_name = hp.name.clone();
            let is_active = active_hp_id.as_deref() == Some(hp.id.as_str());
            let active_bands = hp
                .bands
                .iter()
                .filter(|b| b.enabled && b.gain.abs() >= 0.05)
                .count();
            let mut meta_parts = vec![format!("{}B PEQ", active_bands)];
            if let Some(cap) = hp.safe_volume_limit_percent {
                meta_parts.push(format!("≤{cap}%"));
            }
            if let Some(gm) = hp.recommended_gain_mode {
                meta_parts.push(format_gain_mode(gm, lang).to_string());
            }
            let summary = meta_parts.join(" · ");

            let inactive_bg = pal.badge_neutral_bg();
            let hover_bg = pal.subtle_hover_bg();
            let border_col: Hsla = if is_active {
                pal.accent.opacity(0.55)
            } else {
                pal.border_subtle
            };

            list = list.child(
                div()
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
                        inactive_bg
                    })
                    .border_1()
                    .border_color(border_col)
                    .hover(move |s| {
                        if is_active {
                            s
                        } else {
                            s.bg(hover_bg)
                        }
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("apply-hp-{}", hp.id)))
                            .when(hp_busy, |el| el.opacity(0.45).cursor_default())
                            .when(!hp_busy, |el| {
                                el.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.any_popover_open() {
                                        return;
                                    }
                                    this.apply_headphone_preset(hp_id.clone(), cx);
                                }))
                            })
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .min_w(px(0.0))
                                            .truncate()
                                            .text_size(px(FONT_SUB))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if is_active {
                                                pal.accent
                                            } else {
                                                pal.text_primary
                                            })
                                            .child(hp.name.clone()),
                                    )
                                    .when(is_active, |el| {
                                        el.child(pill(
                                            t(lang, "presetActive"),
                                            pal.accent_soft,
                                            pal.accent,
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(FONT_MICRO))
                                    .text_color(pal.text_muted)
                                    .truncate()
                                    .child(summary),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                icon_btn(
                                    SharedString::from(format!("hp-apply-btn-{}", hp.id)),
                                    IconName::Check,
                                    13.0,
                                    pal,
                                )
                                .tooltip(text_tooltip(t(lang, "presetApply")))
                                .when(hp_busy, |el| el.opacity(0.45).cursor_default())
                                .when(!hp_busy, |el| {
                                    el.on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.any_popover_open() {
                                            return;
                                        }
                                        this.apply_headphone_preset(hp_id_btn.clone(), cx);
                                    }))
                                }),
                            )
                            .child(
                                icon_btn(
                                    SharedString::from(format!("hp-edit-btn-{}", hp.id)),
                                    IconName::Pencil,
                                    13.0,
                                    pal,
                                )
                                .tooltip(text_tooltip(t(lang, "editBtn")))
                                .when(hp_busy, |el| el.opacity(0.45).cursor_default())
                                .when(!hp_busy, |el| {
                                    el.on_click(cx.listener(move |this, _, window, cx| {
                                        if !this.any_popover_open() {
                                            return;
                                        }
                                        this.headphones_menu_open = false;
                                        this.open_headphone_modal(Some(&hp_edit), window, cx);
                                    }))
                                }),
                            )
                            .child({
                                let d_soft = pal.danger_soft;
                                div()
                                    .id(SharedString::from(format!("hp-del-btn-{}", hp.id)))
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .rounded(px(RADIUS_MINI))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .tooltip(text_tooltip(t(lang, "deleteBtn")))
                                    .when(hp_busy, |el| el.opacity(0.45).cursor_default())
                                    .when(!hp_busy, |el| {
                                        el.cursor_pointer()
                                            .hover(move |s| s.bg(d_soft))
                                            .active(move |s| s.bg(d_soft))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if !this.any_popover_open() {
                                                    return;
                                                }
                                                this.headphones_menu_open = false;
                                                this.open_modal(
                                                    ActiveModal::ConfirmDeleteHeadphone {
                                                        id: hp_del_id.clone(),
                                                        name: hp_del_name.clone(),
                                                    },
                                                    cx,
                                                );
                                            }))
                                    })
                                    .child(lucide_icon(IconName::Trash, 13.0, pal.danger))
                            }),
                    ),
            );
        }
    }

    let hp_add_busy = app.profile_applying || app.profile_io_busy || app.busy;
    let footer = div()
        .mr(px(6.0))
        .pt(px(8.0))
        .border_t_1()
        .border_color(pal.border_subtle)
        .flex()
        .items_center()
        .justify_end()
        .child(
            action_btn("hp-pop-add", t(lang, "hpAddNew"), false, pal)
                .when(hp_add_busy, |el| el.opacity(0.45).cursor_default())
                .when(!hp_add_busy, |el| {
                    el.on_click(cx.listener(|this, _, window, cx| {
                        if !this.any_popover_open() {
                            return;
                        }
                        this.headphones_menu_open = false;
                        this.open_headphone_modal(None, window, cx);
                    }))
                }),
        );

    let content = div()
        .w(px(332.0))
        .pl(px(10.0))
        .py(px(10.0))
        .pr(px(4.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .mr(px(6.0))
                .px(px(4.0))
                .pb(px(6.0))
                .border_b_1()
                .border_color(pal.border_subtle)
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(FONT_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(t(lang, "hpLibraryTitle")),
                )
                .child(
                    div()
                        .px(px(7.0))
                        .py(px(1.0))
                        .rounded(px(RADIUS_PILL))
                        .bg(pal.bg_elevated)
                        .text_size(px(FONT_MICRO))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child(format!("{count}")),
                ),
        )
        .child(list)
        .when(!app.headphones.is_empty(), |el| el.child(footer));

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
            .child(anchored_popover_shell(pal, anchor, 0.0, p_anim, content))
            .into_any_element(),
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
    let count = profiles.len();
    let p_anim = app.popover_progress.clamp(0.0, 1.0);

    let mut list = div()
        .max_h(px(272.0))
        .pr(px(4.0))
        .overflow_y_smooth_scrollbar()
        .id("profiles-popover-scroll")
        .scrollbar_compact()
        .scrollbar_inset_y(px(3.0))
        .scrollbar_right(px(0.0))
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
                        .text_size(px(FONT_CAPTION))
                        .text_color(pal.text_muted)
                        .child(t(lang, "presetEmptyHint")),
                )
                .child(
                    action_btn("empty-prof-create", t(lang, "newProfile"), true, pal).on_click(
                        cx.listener(|this, _, window, cx| {
                            if !this.any_popover_open() {
                                return;
                            }
                            this.profiles_menu_open = false;
                            this.open_profile_modal(None, window, cx);
                        }),
                    ),
                ),
        );
    } else {
        let prof_busy = app.profile_applying || app.profile_io_busy;
        for p in profiles {
            let pid = p.id.clone();
            let pid_btn = p.id.clone();
            let pid_edit = p.clone();
            let pid_del = p.id.clone();
            let pname_del = p.name.clone();
            let is_active = app.active_profile_id.as_deref() == Some(p.id.as_str());
            let summary = format_profile_summary(&p, lang);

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
                        .child(p.name.clone()),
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
            if p.auto_apply_on_connect {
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

            let inactive_card_bg = pal.badge_neutral_bg();
            let inactive_card_hover_bg = pal.subtle_hover_bg();
            let inactive_card_border = pal.border_subtle;
            let apply_btn_bg = pal.subtle_hover_bg();
            let apply_btn_hover_bg = pal.subtle_active_bg();

            list = list.child(
                div()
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
                    .hover({
                        let b = if is_active {
                            pal.accent.opacity(0.75)
                        } else {
                            pal.border_strong
                        };
                        move |s| {
                            if is_active {
                                s.border_color(b)
                            } else {
                                s.bg(inactive_card_hover_bg).border_color(b)
                            }
                        }
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("apply-prof-{}", p.id)))
                            .when(!is_active && !prof_busy, |el| {
                                el.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.any_popover_open() {
                                        return;
                                    }
                                    this.profiles_menu_open = false;
                                    this.apply_profile(pid.clone(), cx);
                                }))
                            })
                            .when(is_active || prof_busy, |el| el.cursor_default())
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
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .flex_shrink_0()
                            .when(!is_active, |el| {
                                el.child(
                                    div()
                                        .id(SharedString::from(format!("apply-prof-btn-{}", p.id)))
                                        .h(px(28.0))
                                        .px(px(10.0))
                                        .rounded(px(RADIUS_MINI))
                                        .bg(apply_btn_bg)
                                        .when(!prof_busy, |el| {
                                            el.cursor_pointer()
                                                .hover(move |s| s.bg(apply_btn_hover_bg))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if !this.any_popover_open() {
                                                        return;
                                                    }
                                                    this.profiles_menu_open = false;
                                                    this.apply_profile(pid_btn.clone(), cx);
                                                }))
                                        })
                                        .when(prof_busy, |el| el.cursor_default().opacity(0.45))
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
                                    .id(SharedString::from(format!("edit-prof-{}", p.id)))
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .rounded(px(RADIUS_MINI))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .tooltip(text_tooltip(t(lang, "edit")))
                                    .when(!prof_busy, |el| {
                                        let h = pal.subtle_hover_bg();
                                        let a = pal.subtle_active_bg();
                                        el.cursor_pointer()
                                            .hover(move |s| s.bg(h))
                                            .active(move |s| s.bg(a))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if !this.any_popover_open() {
                                                    return;
                                                }
                                                this.profiles_menu_open = false;
                                                this.open_profile_modal(Some(&pid_edit), window, cx);
                                            }))
                                    })
                                    .when(prof_busy, |el| el.cursor_default().opacity(0.45))
                                    .child(lucide_icon(IconName::Pencil, 13.0, pal.text_muted)),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("del-prof-{}", p.id)))
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .rounded(px(RADIUS_MINI))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .tooltip(text_tooltip(t(lang, "delete")))
                                    .when(!prof_busy, |el| {
                                        let h = pal.danger_soft;
                                        el.cursor_pointer()
                                            .hover(move |s| s.bg(h))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if !this.any_popover_open() {
                                                    return;
                                                }
                                                this.profiles_menu_open = false;
                                                this.open_modal(
                                                    ActiveModal::ConfirmDeleteProfile {
                                                        id: pid_del.clone(),
                                                        name: pname_del.clone(),
                                                    },
                                                    cx,
                                                );
                                            }))
                                    })
                                    .when(prof_busy, |el| el.cursor_default().opacity(0.45))
                                    .child(lucide_icon(IconName::X, 13.0, pal.danger)),
                            ),
                    ),
            );
        }
    }

    let content = div()
        .w(px(332.0))
        .pl(px(10.0))
        .py(px(10.0))
        .pr(px(4.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .mr(px(8.0))
                .px(px(4.0))
                .pb(px(6.0))
                .border_b_1()
                .border_color(pal.border_subtle)
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(FONT_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(t(lang, "presetListTitle")),
                )
                .child(
                    div()
                        .px(px(7.0))
                        .py(px(1.0))
                        .rounded(px(RADIUS_PILL))
                        .bg(pal.bg_elevated)
                        .text_size(px(FONT_MICRO))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child(format!("{count}")),
                ),
        )
        .child(list);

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
            .child(anchored_popover_shell(pal, anchor, 0.0, p_anim, content))
            .into_any_element(),
    )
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

    let mut list = div()
        .max_h(px(268.0))
        .pr(px(4.0))
        .overflow_y_smooth_scrollbar()
        .id("format-popover-scroll")
        .scrollbar_compact()
        .scrollbar_inset_y(px(3.0))
        .scrollbar_right(px(0.0))
        .flex()
        .flex_col()
        .gap(px(4.0));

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
                    this.format_menu_open = false;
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
                content,
            ))
            .into_any_element(),
    )
}

pub type GlassBackdrop = (
    Rc<Cell<Bounds<Pixels>>>,
    Option<std::sync::Arc<RenderImage>>,
);
