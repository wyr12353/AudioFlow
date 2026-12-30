use super::helpers::*;
use super::*;
use crate::theme::{FONT_SUB, RADIUS_INNER};

pub(super) fn collect_backup_groups(
    app: &AudioFlowApp,
    lang: &str,
    query: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> Vec<AnyElement> {
    let mut groups = Vec::new();
    let data_dir_str = app
        .diagnostics_cache
        .as_ref()
        .map(|d| d.data_dir.clone())
        .unwrap_or_else(|| storage::app_data_dir().display().to_string());
    let export_btn = if app.data_operation_busy {
        action_btn("bk-export", t(lang, "exportBackupBtn"), false, pal)
            .opacity(0.45)
            .cursor_default()
    } else {
        action_btn("bk-export", t(lang, "exportBackupBtn"), false, pal).on_click(cx.listener(
            |this, _, _, cx| {
                if this.data_operation_busy {
                    return;
                }
                let dialog = rfd::FileDialog::new()
                    .add_filter("JSON Backup", &["json"])
                    .set_file_name("audioflow-backup.json");
                file_dialog::save_file(cx, dialog, |this, p, cx| {
                    this.data_operation_busy = true;
                    cx.notify();
                    let settings = lock_unpoison(&this.state.settings).clone();
                    let profiles = lock_unpoison(&this.state.profiles).clone();
                    let headphones = lock_unpoison(&this.state.headphones).clone();
                    cx.spawn(async move |this, cx| {
                        let res = cx
                            .background_executor()
                            .spawn(async move {
                                storage::export_backup_json(&settings, &profiles, &headphones)
                                    .and_then(|json| {
                                        storage::write_bytes_atomic(&p, json.as_bytes())
                                            .map_err(|e| format!("Write backup failed: {e}"))
                                    })
                            })
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            this.data_operation_busy = false;
                            match res {
                                Ok(()) => {
                                    this.notify(t(this.lang(), "toastBackupExported"), false, cx)
                                }
                                Err(e) => this.notify(e, true, cx),
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                });
            },
        ))
    };
    let import_btn =
        action_btn_opts("bk-import", t(lang, "importBackupBtn"), false, app.data_operation_busy, pal)
            .when(!app.data_operation_busy, |el| {
                el.on_click(cx.listener(|_this, _, _, cx| {
                    let dialog = rfd::FileDialog::new().add_filter("JSON Backup", &["json"]);
                    file_dialog::pick_file(cx, dialog, |this, p, cx| {
                        this.open_modal(ActiveModal::ConfirmImportBackup { path: p }, cx);
                    });
                }))
            });
    let reset_btn =
        danger_btn_opts("bk-reset", t(lang, "resetSettingsBtn"), app.data_operation_busy, pal)
            .when(!app.data_operation_busy, |el| {
                el.on_click(cx.listener(|this, _, _, cx| {
                    this.open_modal(ActiveModal::ConfirmResetSettings, cx);
                }))
            });

    if let Some(el) = render_headphones_manager(app, lang, query, pal, cx) {
        groups.push(el);
    }

    if let Some(el) = render_profiles_manager(app, lang, query, pal, cx) {
        groups.push(el);
    }

    let mut g_data = FilteredGroup::new();
    g_data.push_row(
        query,
        t(lang, "exportBackupLabel"),
        Some(t(lang, "exportBackupDesc")),
        "export backup json save 导出 备份",
        export_btn.into_any_element(),
        pal,
    );
    g_data.push_row(
        query,
        t(lang, "importBackupLabel"),
        None,
        "import backup json restore 导入 备份 恢复",
        import_btn.into_any_element(),
        pal,
    );
    g_data.push_row(
        query,
        t(lang, "openDataDirLabel"),
        Some(SharedString::from(data_dir_str)),
        "data folder directory explorer path 数据 目录 文件夹",
        action_btn("bk-open-dir", t(lang, "openDataDirBtn"), false, pal)
            .on_click(cx.listener(|this, _, _, cx| {
                if let Err(e) = storage::open_data_dir_in_explorer() {
                    this.notify(e, true, cx);
                }
            }))
            .into_any_element(),
        pal,
    );
    g_data.push_row(
        query,
        t(lang, "resetSettingsLabel"),
        Some(t(lang, "resetSettingsDesc")),
        "reset factory default clear settings 重置 恢复默认",
        reset_btn.into_any_element(),
        pal,
    );
    if let Some(el) = g_data.finish(t(lang, "groupBackupReset"), pal) {
        groups.push(el);
    }

    groups
}

pub(super) fn render_backup(
    app: &AudioFlowApp,
    _s: &audioflow_core::model::AppSettings,
    lang: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let mut col = div().flex().flex_col().gap(px(18.0));
    for g in collect_backup_groups(app, lang, "", pal, cx) {
        col = col.child(g);
    }
    col.into_any_element()
}

fn render_headphones_manager(
    app: &AudioFlowApp,
    lang: &str,
    query: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> Option<AnyElement> {
    let is_searching = !query.trim().is_empty();
    let group_title = t(lang, "hpLibraryTitle");
    let group_matches = !is_searching
        || setting_matches(
            query,
            group_title.as_ref(),
            None,
            "headphone iem overear earbud library preset 耳机 耳机库 调音库",
        );
    let locked = app.data_operation_busy || app.profile_io_busy;
    let form_factor_label = |ff: &str| match ff {
        "overear" => t(lang, "hpFormOverEar"),
        "earbud" => t(lang, "hpFormEarbud"),
        "speaker" => t(lang, "hpFormSpeaker"),
        "other" => t(lang, "hpFormOther"),
        _ => t(lang, "hpFormIem"),
    };
    let matching_hps: Vec<_> = app
        .headphones
        .iter()
        .filter(|hp| {
            if group_matches {
                return true;
            }
            let ff = form_factor_label(&hp.form_factor);
            setting_matches(
                query,
                &hp.name,
                hp.source_label.as_deref(),
                ff.as_ref(),
            )
        })
        .collect();
    if is_searching && !group_matches && matching_hps.is_empty() {
        return None;
    }

    let mut list = div().flex().flex_col().gap(px(8.0));
    if matching_hps.is_empty() {
        list = list.child(
            div()
                .py(px(10.0))
                .text_size(px(FONT_SUB))
                .text_color(pal.text_muted)
                .child(t(lang, "hpEmptyHint")),
        );
    } else {
        for hp in matching_hps {
            let hp_edit = hp.clone();
            let hp_del_id = hp.id.clone();
            let hp_del_name = hp.name.clone();
            let active_bands = hp
                .bands
                .iter()
                .filter(|b| b.enabled && b.gain.abs() >= 0.05)
                .count();
            let mut summary = format!("{active_bands}B PEQ · {:+.1} dB", hp.preamp_db);
            if let Some(cap) = hp.safe_volume_limit_percent {
                summary.push_str(&format!(" · ≤{cap}%"));
            }
            if let Some(ref src) = hp.source_label {
                summary.push_str(&format!(" · {src}"));
            }
            list = list.child(
                div()
                    .px(px(14.0))
                    .py(px(10.0))
                    .rounded(px(RADIUS_INNER))
                    .bg(pal.bg_canvas)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .min_w(px(0.0))
                                            .truncate()
                                            .text_size(px(FONT_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(hp.name.clone()),
                                    )
                                    .child(pill(
                                        form_factor_label(&hp.form_factor),
                                        pal.bg_elevated,
                                        pal.text_secondary,
                                    )),
                            )
                            .child(
                                div()
                                    .min_w(px(0.0))
                                    .text_size(px(FONT_CAPTION))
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
                            .gap(px(6.0))
                            .child(
                                action_btn(
                                    SharedString::from(format!("bk-hp-edit-{}", hp.id)),
                                    t(lang, "editBtn"),
                                    false,
                                    pal,
                                )
                                .when(locked, |el| el.opacity(0.45).cursor_default())
                                .when(!locked, |el| {
                                    el.on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_headphone_modal(Some(&hp_edit), window, cx);
                                    }))
                                }),
                            )
                            .child(
                                danger_btn(
                                    SharedString::from(format!("bk-hp-del-{}", hp.id)),
                                    t(lang, "deleteBtn"),
                                    pal,
                                )
                                .when(locked, |el| el.opacity(0.45).cursor_default())
                                .when(!locked, |el| {
                                    el.on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_modal(
                                            ActiveModal::ConfirmDeleteHeadphone {
                                                id: hp_del_id.clone(),
                                                name: hp_del_name.clone(),
                                            },
                                            cx,
                                        );
                                    }))
                                }),
                            ),
                    ),
            );
        }
    }

    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(group_label(group_title, pal))
                    .child(
                        action_btn("bk-hp-add", t(lang, "hpAddNew"), false, pal)
                            .when(locked, |el| el.opacity(0.45).cursor_default())
                            .when(!locked, |el| {
                                el.on_click(cx.listener(|this, _, window, cx| {
                                    this.open_headphone_modal(None, window, cx);
                                }))
                            }),
                    ),
            )
            .child(card_box_plain(pal).child(list))
            .into_any_element(),
    )
}

fn render_profiles_manager(
    app: &AudioFlowApp,
    lang: &str,
    query: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> Option<AnyElement> {
    let is_searching = !query.trim().is_empty();
    let group_title = t(lang, "groupProfilesMgr");
    let group_matches = !is_searching
        || setting_matches(
            query,
            group_title.as_ref(),
            None,
            "profile preset scene 预设 场景 管理",
        );
    let matching_profiles: Vec<(usize, &_)> = app
        .profiles
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            if group_matches {
                return true;
            }
            let summary = format_profile_summary(p, lang);
            let dev_name = p
                .device_key
                .as_deref()
                .and_then(|dk| app.devices.iter().find(|d| d.device_key == dk))
                .map(|d| app.device_display_name(d))
                .unwrap_or_default();
            setting_matches(query, &p.name, Some(&summary), &dev_name)
        })
        .collect();
    if is_searching && !group_matches && matching_profiles.is_empty() {
        return None;
    }

    let mut prof_list = div().flex().flex_col().gap(px(8.0));
    if matching_profiles.is_empty() {
        prof_list = prof_list.child(
            div()
                .py(px(12.0))
                .text_size(px(FONT_SUB))
                .text_color(pal.text_muted)
                .child(t(lang, "noProfilesYet")),
        );
    } else {
        let total_profiles = app.profiles.len();
        let profiles_locked = app.data_operation_busy || app.profile_io_busy;
        for (p_idx, p) in matching_profiles {
            let p_edit = p.clone();
            let pid_del = p.id.clone();
            let pid_up = p.id.clone();
            let pid_dn = p.id.clone();
            let pname_del = p.name.clone();
            let can_up = p_idx > 0;
            let can_dn = p_idx + 1 < total_profiles;
            let dev_badge: SharedString = p
                .device_key
                .as_deref()
                .map(|dk| {
                    app.devices
                        .iter()
                        .find(|d| d.device_key == dk)
                        .map(|d| SharedString::from(app.device_display_name(d)))
                        .unwrap_or_else(|| SharedString::from(dk.to_string()))
                })
                .unwrap_or_else(|| t(lang, "profileGlobalDevice"));
            let summary = format_profile_summary(p, lang);
            prof_list = prof_list.child(
                div()
                    .px(px(14.0))
                    .py(px(10.0))
                    .rounded(px(RADIUS_INNER))
                    .bg(pal.bg_canvas)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .min_w(px(0.0))
                                            .truncate()
                                            .text_size(px(FONT_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(p.name.clone()),
                                    )
                                    .child(pill(dev_badge, pal.bg_elevated, pal.text_secondary))
                                    .when(p.auto_apply_on_connect, |el| {
                                        el.child(pill(
                                            t(lang, "profileAutoTag"),
                                            pal.ok_soft,
                                            pal.ok,
                                        ))
                                    })
                                    .when(p.trigger_foreground_only, |el| {
                                        el.child(pill(
                                            t(lang, "profileFocusTag"),
                                            pal.accent_soft,
                                            pal.accent,
                                        ))
                                    })
                                    .when_some(p.hotkey.as_ref(), |el, hk| {
                                        el.child(pill(
                                            hk.display.clone(),
                                            pal.bg_elevated,
                                            pal.text_secondary,
                                        ))
                                    }),
                            )
                            .when(!summary.is_empty(), |el| {
                                el.child(
                                    div()
                                        .min_w(px(0.0))
                                        .text_size(px(FONT_CAPTION))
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
                            .gap(px(6.0))
                            .flex_shrink_0()
                            .when(total_profiles > 1, |el| {
                                el.child(
                                    action_btn(
                                        SharedString::from(format!("set-prof-up-{}", p.id)),
                                        "↑",
                                        false,
                                        pal,
                                    )
                                    .when(!can_up || profiles_locked, |b| {
                                        b.opacity(0.42).cursor_default()
                                    })
                                    .when(
                                        can_up && !profiles_locked,
                                        |b| {
                                            b.on_click(cx.listener(move |this, _, _, cx| {
                                                this.move_profile_priority(pid_up.clone(), -1, cx);
                                            }))
                                        },
                                    ),
                                )
                                .child(
                                    action_btn(
                                        SharedString::from(format!("set-prof-dn-{}", p.id)),
                                        "↓",
                                        false,
                                        pal,
                                    )
                                    .when(!can_dn || profiles_locked, |b| {
                                        b.opacity(0.42).cursor_default()
                                    })
                                    .when(
                                        can_dn && !profiles_locked,
                                        |b| {
                                            b.on_click(cx.listener(move |this, _, _, cx| {
                                                this.move_profile_priority(pid_dn.clone(), 1, cx);
                                            }))
                                        },
                                    ),
                                )
                            })
                            .child(
                                action_btn(
                                    SharedString::from(format!("set-prof-edit-{}", p.id)),
                                    t(lang, "edit"),
                                    false,
                                    pal,
                                )
                                .when(!profiles_locked, |b| {
                                    b.on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_profile_modal(Some(&p_edit), window, cx);
                                    }))
                                })
                                .when(profiles_locked, |b| b.opacity(0.42).cursor_default()),
                            )
                            .child(
                                danger_btn(
                                    SharedString::from(format!("set-prof-del-{}", p.id)),
                                    t(lang, "delete"),
                                    pal,
                                )
                                .when(!profiles_locked, |b| {
                                    b.on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_modal(
                                            ActiveModal::ConfirmDeleteProfile {
                                                id: pid_del.clone(),
                                                name: pname_del.clone(),
                                            },
                                            cx,
                                        );
                                    }))
                                })
                                .when(profiles_locked, |b| b.opacity(0.42).cursor_default()),
                            ),
                    ),
            );
        }
    }

    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(group_label(group_title, pal))
                    .child(pill(
                        format!("{}", app.profiles.len()),
                        pal.bg_elevated,
                        pal.text_muted,
                    )),
            )
            .child(card_box_plain(pal).child(prof_list))
            .into_any_element(),
    )
}
