use super::*;

pub(super) fn render_profile_modal(
    app: &AudioFlowApp,
    editing_id: Option<String>,
    max_h: f32,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let lang = app.lang();
    let is_editing = editing_id.is_some();
    let title = if is_editing {
        t(lang, "editProfileTitle")
    } else {
        t(lang, "saveProfileTitle")
    };
    let dev = app.active_device();
    let cur_vol_pct = dev.map(|d| (d.volume * 100.0).round() as i32);

    // Live Snapshot Preview Chips (exact `.profile-preview-box` from ProfileModal.tsx)
    let mut preview_chips: Vec<String> = Vec::new();
    let show_snapshot_opts = !is_editing || app.profile_refresh_snapshot;
    if show_snapshot_opts {
        if app.profile_include_format {
            if let Some(fmt) = dev.and_then(|d| d.current_format) {
                preview_chips.push(format_audio_format(fmt));
            }
        }
        if app.profile_include_volume {
            if let Some(vp) = cur_vol_pct {
                preview_chips.push(format!("{} {vp}%", t(lang, "previewVolLabel")));
            }
        }
        if app.profile_include_hardware {
            if let Some(hw) = &app.draft_hw {
                if let Some(gm) = hw.gain_mode {
                    preview_chips.push(format_gain_mode(gm, lang).to_string());
                }
                if let Some(wm) = hw.dac_work_mode {
                    preview_chips.push(if wm == DacWorkMode::ClassH {
                        "Class H".into()
                    } else {
                        "Class AB".into()
                    });
                }
                if let Some(f) = hw.dac_filter {
                    preview_chips.push(format_dac_filter_short(f).into());
                }
                if let Some(led) = hw.led_enabled {
                    preview_chips.push(format!(
                        "LED {}",
                        if led {
                            t(lang, "ledOn")
                        } else {
                            t(lang, "ledOff")
                        }
                    ));
                }
                let active_bands = hw
                    .bands
                    .iter()
                    .filter(|b| {
                        b.enabled
                            && (matches!(b.filter_type, FilterType::LP | FilterType::HP)
                                || b.gain.abs() > 0.01)
                    })
                    .count();
                preview_chips.push(if hw.peq_enabled {
                    crate::i18n::t_fmt(
                        lang,
                        "previewPeqBands",
                        &[("{n}", &active_bands.to_string())],
                    )
                } else {
                    t(lang, "previewPeqOff").to_string()
                });
            }
        }
    }

    let row_hover = pal.subtle_hover_bg();
    let check_row = |id: &'static str, checked: bool, label: SharedString| {
        div()
            .id(id)
            .cursor_pointer()
            .min_h(px(crate::theme::CONTROL_HEIGHT))
            .px(px(6.0))
            .rounded(px(RADIUS_MINI))
            .hover(move |s| s.bg(row_hover))
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(check_box(
                SharedString::from(format!("{id}-cb")),
                checked,
                pal,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(FONT_BODY))
                    .text_color(pal.text_primary)
                    .child(label),
            )
    };

    let mut proc_tags = div().flex().flex_wrap().gap(px(6.0));
    let chip_hover = pal.accent.opacity(0.26);
    let chip_active = pal.accent.opacity(0.36);
    for proc_name in &app.profile_processes {
        let rm = proc_name.clone();
        proc_tags = proc_tags.child(
            div()
                .id(SharedString::from(format!("rm-proc-{proc_name}")))
                .cursor_pointer()
                .h(px(26.0))
                .pl(px(10.0))
                .pr(px(6.0))
                .rounded(px(RADIUS_PILL))
                .bg(pal.accent_soft)
                .hover(move |s| s.bg(chip_hover))
                .active(move |s| s.bg(chip_active))
                .text_color(pal.accent)
                .text_size(px(FONT_MICRO))
                .font_weight(FontWeight::MEDIUM)
                .flex()
                .items_center()
                .gap(px(5.0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.profile_processes.retain(|x| x != &rm);
                    cx.notify();
                }))
                .child(proc_name.clone())
                .child(lucide_icon(IconName::X, 11.0, pal.accent)),
        );
    }

    let mut running_row = div().flex().flex_wrap().gap(px(4.0));
    for rp in app
        .running_processes
        .iter()
        .filter(|exe| !app.profile_processes.contains(*exe))
        .take(12)
    {
        let name = rp.clone();
        running_row = running_row.child(
            segmented_option(
                SharedString::from(format!("pick-rp-{rp}")),
                rp.clone(),
                false,
                pal,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.profile_processes.contains(&name) {
                    this.profile_processes.push(name.clone());
                    cx.notify();
                }
            })),
        );
    }

    let has_pickable_procs = app
        .running_processes
        .iter()
        .any(|exe| !app.profile_processes.contains(exe));
    let mut body_col = div()
        .w_full()
        .px(px(SPACE_5))
        .py(px(SPACE_4))
        .flex()
        .flex_col()
        .gap(px(14.0));

    let matching_profiles = app.matching_profiles_for_active();
    if !is_editing && !matching_profiles.is_empty() {
        let cur_target_label: SharedString = app
            .profile_overwrite_id
            .as_deref()
            .and_then(|id| matching_profiles.iter().find(|p| p.id == id))
            .map(|p| SharedString::from(p.name.clone()))
            .unwrap_or_else(|| t(lang, "createNewOption"));
        let is_open = app.profile_overwrite_menu_open;
        let mut opt_list = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(6.0))
            .rounded(px(RADIUS_CONTROL))
            .bg(pal.bg_canvas)
            .border_1()
            .border_color(pal.border_subtle);
        let new_active = app.profile_overwrite_id.is_none();
        opt_list = opt_list.child(
            div()
                .id("prof-ov-new")
                .cursor_pointer()
                .h(px(32.0))
                .px(px(10.0))
                .rounded(px(RADIUS_MINI))
                .bg(if new_active {
                    pal.accent_soft
                } else {
                    transparent_black()
                })
                .hover({
                    let h = if new_active {
                        pal.accent_soft
                    } else {
                        pal.bg_elevated
                    };
                    move |s| s.bg(h)
                })
                .flex()
                .items_center()
                .justify_between()
                .text_size(px(FONT_SUB))
                .text_color(if new_active {
                    pal.accent
                } else {
                    pal.text_primary
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    this.select_profile_overwrite_target(None, window, cx);
                }))
                .child(t(lang, "createNewOption"))
                .when(new_active, |el| {
                    el.child(lucide_icon(IconName::Check, 12.0, pal.accent))
                }),
        );
        for p in &matching_profiles {
            let pid = p.id.clone();
            let active = app.profile_overwrite_id.as_deref() == Some(pid.as_str());
            opt_list = opt_list.child(
                div()
                    .id(SharedString::from(format!("prof-ov-{pid}")))
                    .cursor_pointer()
                    .h(px(32.0))
                    .px(px(10.0))
                    .rounded(px(RADIUS_MINI))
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
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(FONT_SUB))
                    .text_color(if active { pal.accent } else { pal.text_primary })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_profile_overwrite_target(Some(pid.clone()), window, cx);
                    }))
                    .child(p.name.clone())
                    .when(active, |el| {
                        el.child(lucide_icon(IconName::Check, 12.0, pal.accent))
                    }),
            );
        }

        body_col = body_col.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(FONT_SUB))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(t(lang, "overwriteExisting")),
                )
                .child(
                    div()
                        .id("prof-ov-trigger")
                        .cursor_pointer()
                        .h(px(36.0))
                        .px(px(12.0))
                        .rounded(px(RADIUS_CONTROL))
                        .bg(pal.bg_elevated)
                        .hover({
                            let h = pal.bg_elevated_hover;
                            move |s| s.bg(h)
                        })
                        .border_1()
                        .border_color(if is_open {
                            pal.accent
                        } else {
                            pal.border_subtle
                        })
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(px(FONT_SUB))
                        .text_color(pal.text_primary)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.profile_overwrite_menu_open = !this.profile_overwrite_menu_open;
                            cx.notify();
                        }))
                        .child(cur_target_label)
                        .child(lucide_icon(IconName::ChevronDown, 13.0, pal.text_secondary)),
                )
                .when(is_open, |el| el.child(opt_list)),
        );
    }

    body_col = body_col.child(
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(FONT_SUB))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_secondary)
                    .child(t(lang, "profileName")),
            )
            .child(animated_input(&app.profile_name_input, pal)),
    );

    if is_editing {
        body_col = body_col.child(
            check_row(
                "prof-refresh-snap",
                app.profile_refresh_snapshot,
                t(lang, "refreshSnapshot"),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.profile_refresh_snapshot = !this.profile_refresh_snapshot;
                cx.notify();
            })),
        );
    }

    if show_snapshot_opts {
        body_col = body_col.child(
            check_row(
                "prof-inc-fmt",
                app.profile_include_format,
                t(lang, "includeFormat"),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.profile_include_format = !this.profile_include_format;
                cx.notify();
            })),
        );
        if app.draft_hw.is_some() {
            let hw_label = if dev.is_some_and(|d| d.is_software_eq()) {
                t(lang, "includeSoftEq")
            } else {
                t(lang, "includeHardware")
            };
            body_col = body_col.child(
                check_row("prof-inc-hw", app.profile_include_hardware, hw_label).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.profile_include_hardware = !this.profile_include_hardware;
                        cx.notify();
                    }),
                ),
            );
        }
        if let Some(vp) = cur_vol_pct {
            body_col = body_col.child(
                check_row(
                    "prof-inc-vol",
                    app.profile_include_volume,
                    format!("{} ({vp}%)", t(lang, "includeVolume")).into(),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.profile_include_volume = !this.profile_include_volume;
                    cx.notify();
                })),
            );
        }
        if !preview_chips.is_empty() {
            let mut chips_wrap = div().flex().flex_wrap().gap(px(6.0));
            for c in preview_chips {
                chips_wrap = chips_wrap.child(pill(c, pal.accent_soft, pal.accent));
            }
            body_col = body_col.child(
                div()
                    .px(px(14.0))
                    .py(px(12.0))
                    .rounded(px(RADIUS_INNER))
                    .bg(pal.bg_canvas)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(FONT_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(t(lang, "profilePreviewLabel")),
                    )
                    .child(chips_wrap),
            );
        }
    }

    body_col = body_col
        .child(
            check_row(
                "prof-auto-app",
                app.profile_auto_apply,
                t(lang, "bindAutoApply"),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.profile_auto_apply = !this.profile_auto_apply;
                cx.notify();
            })),
        )
        .child(
            div()
                .px(px(14.0))
                .py(px(12.0))
                .rounded(px(RADIUS_INNER))
                .bg(pal.bg_canvas)
                .border_1()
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
                                .text_size(px(FONT_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(t(lang, "triggerProcessesLabel")),
                        )
                        .child(
                            icon_btn("prof-refresh-procs", IconName::RefreshCw, 13.0, pal)
                                .w(px(26.0))
                                .h(px(26.0))
                                .tooltip(crate::views::widgets::text_tooltip(t(lang, "refresh")))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.refresh_running_processes(cx);
                                })),
                        ),
                )
                .when(!app.profile_processes.is_empty(), |el| el.child(proc_tags))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .child(animated_input(&app.profile_proc_input, pal)),
                        )
                        .child(
                            action_btn("prof-add-proc", t(lang, "triggerProcessAdd"), false, pal)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.add_profile_process_from_input(window, cx);
                                })),
                        ),
                )
                .when(has_pickable_procs, |el| {
                    el.child(
                        div()
                            .text_size(px(FONT_MICRO))
                            .text_color(pal.text_muted)
                            .child(t(lang, "triggerProcessPickRunning")),
                    )
                    .child(running_row)
                })
                .child(
                    check_row(
                        "prof-fg-only",
                        app.profile_foreground_only,
                        t(lang, "triggerForegroundOnlyLabel"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.profile_foreground_only = !this.profile_foreground_only;
                        cx.notify();
                    })),
                ),
        )
        .child({
            let recording =
                app.recording_hotkey == Some(crate::app::HotkeyRecordTarget::ProfileDraft);
            let label: SharedString = if recording {
                t(lang, "hotkeyRecordingHint")
            } else if let Some(ref b) = app.profile_hotkey {
                SharedString::from(b.display.clone())
            } else {
                t(lang, "hotkeyUnbound")
            };
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .p(px(10.0))
                .rounded(px(RADIUS_CONTROL))
                .bg(pal.bg_canvas)
                .border_1()
                .border_color(pal.border_subtle)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(120.0))
                        .text_size(px(FONT_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(t(lang, "profileHotkeyLabel")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(action_btn("prof-hk-rec", label, recording, pal).on_click(
                            cx.listener(|this, _, window, cx| {
                                let starting = this.recording_hotkey
                                    != Some(crate::app::HotkeyRecordTarget::ProfileDraft);
                                this.recording_hotkey = if starting {
                                    Some(crate::app::HotkeyRecordTarget::ProfileDraft)
                                } else {
                                    None
                                };
                                if starting {
                                    this.root_focus.focus(window, cx);
                                }
                                cx.notify();
                            }),
                        ))
                        .when(app.profile_hotkey.is_some(), |el| {
                            el.child(
                                action_btn("prof-hk-clr", t(lang, "hotkeyClear"), false, pal)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.recording_hotkey = None;
                                        this.profile_hotkey = None;
                                        cx.notify();
                                    })),
                            )
                        }),
                )
        });

    let edit_save = editing_id.clone();
    let footer = div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(
            action_btn("prof-cancel", t(lang, "cancel"), false, pal).on_click(cx.listener(
                |this, _, _, cx| {
                    this.close_modal(cx);
                },
            )),
        )
        .child(
            action_btn("prof-save", t(lang, "save"), true, pal).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.save_current_profile(edit_save.clone(), cx);
                },
            )),
        )
        .into_any_element();

    modal_shell(
        title,
        if is_editing {
            IconName::Pencil
        } else {
            IconName::BookmarkPlus
        },
        false,
        500.0,
        max_h,
        false,
        app,
        pal,
        body_col
            .max_h(px((max_h - 140.0).max(180.0)))
            .overflow_y_smooth_scrollbar()
            .id("prof-modal-scroll")
            .scrollbar_compact()
            .scrollbar_inset_y(px(8.0))
            .scrollbar_right(px(2.0))
            .into_any_element(),
        footer,
        cx,
    )
}

