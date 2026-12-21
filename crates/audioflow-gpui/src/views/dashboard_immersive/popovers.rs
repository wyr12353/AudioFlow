use super::*;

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
        .pr(px(8.0))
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

            let inactive_card_bg: Hsla = if pal.dark {
                rgba(0xffffff0d).into()
            } else {
                rgba(0x0f172a08).into()
            };
            let inactive_card_hover_bg: Hsla = if pal.dark {
                rgba(0xffffff16).into()
            } else {
                rgba(0x0f172a10).into()
            };
            let inactive_card_border: Hsla = if pal.dark {
                rgba(0xffffff1a).into()
            } else {
                pal.border_subtle
            };
            let apply_btn_bg: Hsla = if pal.dark {
                rgba(0xffffff16).into()
            } else {
                rgba(0x0f172a0d).into()
            };
            let apply_btn_hover_bg: Hsla = if pal.dark {
                rgba(0xffffff24).into()
            } else {
                rgba(0x0f172a18).into()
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
                    .rounded(px(10.0))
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
                            .when(!is_active, |el| {
                                el.child(
                                    div()
                                        .id(SharedString::from(format!("apply-prof-btn-{}", p.id)))
                                        .cursor_pointer()
                                        .h(px(26.0))
                                        .px(px(8.0))
                                        .rounded(px(7.0))
                                        .bg(apply_btn_bg)
                                        .hover(move |s| s.bg(apply_btn_hover_bg))
                                        .flex()
                                        .items_center()
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.profiles_menu_open = false;
                                            this.apply_profile(pid_btn.clone(), cx);
                                        }))
                                        .child(t(lang, "presetApply")),
                                )
                            })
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
            .child(anchored_popover_shell(
                pal,
                app.overlay_blur_snapshot.clone(),
                anchor,
                0.0,
                p_anim,
                content,
            ))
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
        .pr(px(8.0))
        .overflow_y_smooth_scrollbar()
        .id("format-popover-scroll")
        .scrollbar_compact()
        .scrollbar_inset_y(px(3.0))
        .scrollbar_right(px(0.0))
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

    let mut content = div().pl(px(6.0)).py(px(6.0)).pr(px(2.0)).child(list);
    content = if let Some(w) = min_width {
        content.w(px(w))
    } else {
        content.min_w(px(240.0))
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
                app.overlay_blur_snapshot.clone(),
                Anchor::TopLeft,
                0.0,
                p_anim,
                content,
            ))
            .into_any_element(),
    )
}

pub type GlassBackdrop = (Rc<Cell<Bounds<Pixels>>>, Option<std::sync::Arc<RenderImage>>);
