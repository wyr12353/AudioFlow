use super::helpers::*;
use super::*;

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
    let import_btn = if app.data_operation_busy {
        action_btn("bk-import", t(lang, "backupImportingBtn"), false, pal).opacity(0.42)
    } else {
        action_btn("bk-import", t(lang, "importBackupBtn"), false, pal).on_click(
            cx.listener(|_this, _, _, cx| {
                let dialog = rfd::FileDialog::new().add_filter("JSON Backup", &["json"]);
                file_dialog::pick_file(cx, dialog, |this, p, cx| {
                    this.open_modal(ActiveModal::ConfirmImportBackup { path: p }, cx);
                });
            }),
        )
    };
    let reset_btn = if app.data_operation_busy {
        danger_btn("bk-reset", t(lang, "resetSettingsBtn"), pal).opacity(0.42)
    } else {
        danger_btn("bk-reset", t(lang, "resetSettingsBtn"), pal).on_click(cx.listener(
            |this, _, _, cx| {
                this.open_modal(ActiveModal::ConfirmResetSettings, cx);
            },
        ))
    };

    let mut g_data = FilteredGroup::new();
    g_data.push_row(
        query,
        t(lang, "exportBackupLabel"),
        Some(t(lang, "exportBackupDesc")),
        "export backup json save 导出 备份",
        action_btn("bk-export", t(lang, "exportBackupBtn"), false, pal)
            .on_click(cx.listener(|_this, _, _, cx| {
                let dialog = rfd::FileDialog::new()
                    .add_filter("JSON Backup", &["json"])
                    .set_file_name("audioflow-backup.json");
                file_dialog::save_file(cx, dialog, |this, p, cx| {
                    let settings = lock_unpoison(&this.state.settings).clone();
                    let profiles = lock_unpoison(&this.state.profiles).clone();
                    cx.spawn(async move |this, cx| {
                        let res = cx
                            .background_executor()
                            .spawn(async move {
                                storage::export_backup_json(&settings, &profiles).and_then(|json| {
                                    storage::write_bytes_atomic(&p, json.as_bytes())
                                        .map_err(|e| format!("Write backup failed: {e}"))
                                })
                            })
                            .await;
                        let _ = this.update(cx, |this, cx| match res {
                            Ok(()) => {
                                this.notify(t(this.lang(), "toastBackupExported"), false, cx)
                            }
                            Err(e) => this.notify(e, true, cx),
                        });
                    })
                    .detach();
                });
            }))
            .into_any_element(),
        pal,
    );
    g_data.push_row(
        query,
        t(lang, "importBackupLabel"),
        Some(t(lang, "importBackupDesc")),
        "import backup json restore 导入 备份 恢复",
        import_btn.into_any_element(),
        pal,
    );
    g_data.push_hint(
        query,
        t(lang, "openDataDirLabel"),
        Some(format!("{} · {}", t(lang, "openDataDirDesc"), data_dir_str)),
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
    let mut col = div()
        .flex()
        .flex_col()
        .gap(px(18.0))
        .child(render_profiles_manager(app, lang, pal, cx));
    for g in collect_backup_groups(app, lang, "", pal, cx) {
        col = col.child(g);
    }
    col.into_any_element()
}

fn render_profiles_manager(
    app: &AudioFlowApp,
    lang: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
            let mut prof_list = div().flex().flex_col().gap(px(8.0));
            if app.profiles.is_empty() {
                prof_list = prof_list.child(
                    div()
                        .py(px(12.0))
                        .text_size(px(FONT_SUB))
                        .text_color(pal.text_muted)
                        .child(t(lang, "noProfilesYet")),
                );
            } else {
                let total_profiles = app.profiles.len();
                let profiles_locked = app.data_operation_busy;
                for (p_idx, p) in app.profiles.iter().enumerate() {
                    let p_edit = p.clone();
                    let pid_del = p.id.clone();
                    let pid_up = p.id.clone();
                    let pid_dn = p.id.clone();
                    let pname_del = p.name.clone();
                    let can_up = p_idx > 0;
                    let can_dn = p_idx + 1 < total_profiles;
                    let dev_badge = p
                        .device_key
                        .as_deref()
                        .map(|dk| {
                            app.devices
                                .iter()
                                .find(|d| d.device_key == dk)
                                .map(|d| app.device_display_name(d))
                                .unwrap_or_else(|| dk.to_string())
                        })
                        .unwrap_or_else(|| t(lang, "profileGlobalDevice"));
                    let summary = format_profile_summary(p, lang);
                    prof_list = prof_list.child(
                        div()
                            .px(px(14.0))
                            .py(px(10.0))
                            .rounded(px(12.0))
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
                                                    .text_size(px(FONT_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(p.name.clone()),
                                            )
                                            .child(pill(
                                                dev_badge,
                                                pal.bg_elevated,
                                                pal.text_secondary,
                                            ))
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
                                            .when(!can_up || profiles_locked, |b| b.opacity(0.35))
                                            .when(can_up && !profiles_locked, |b| {
                                                b.on_click(cx.listener(move |this, _, _, cx| {
                                                    this.move_profile_priority(
                                                        pid_up.clone(),
                                                        -1,
                                                        cx,
                                                    );
                                                }))
                                            }),
                                        )
                                        .child(
                                            action_btn(
                                                SharedString::from(format!("set-prof-dn-{}", p.id)),
                                                "↓",
                                                false,
                                                pal,
                                            )
                                            .when(!can_dn || profiles_locked, |b| b.opacity(0.35))
                                            .when(can_dn && !profiles_locked, |b| {
                                                b.on_click(cx.listener(move |this, _, _, cx| {
                                                    this.move_profile_priority(
                                                        pid_dn.clone(),
                                                        1,
                                                        cx,
                                                    );
                                                }))
                                            }),
                                        )
                                    })
                                    .child(
                                        action_btn(
                                            SharedString::from(format!("set-prof-edit-{}", p.id)),
                                            t(lang, "edit"),
                                            false,
                                            pal,
                                        )
                                        .when(!profiles_locked, |b| b.on_click(
                                            cx.listener(move |this, _, window, cx| {
                                                this.open_profile_modal(Some(&p_edit), window, cx);
                                            }),
                                        ))
                                        .when(profiles_locked, |b| b.opacity(0.35)),
                                    )
                                    .child(
                                        danger_btn(
                                            SharedString::from(format!("set-prof-del-{}", p.id)),
                                            t(lang, "delete"),
                                            pal,
                                        )
                                        .when(!profiles_locked, |b| b.on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.open_modal(
                                                    ActiveModal::ConfirmDeleteProfile {
                                                        id: pid_del.clone(),
                                                        name: pname_del.clone(),
                                                    },
                                                    cx,
                                                );
                                            }),
                                        ))
                                        .when(profiles_locked, |b| b.opacity(0.35)),
                                    ),
                            ),
                    );
                }
            }

            card_box_plain(pal)
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_secondary)
                                .child(t(lang, "groupProfilesMgr")),
                        )
                        .child(pill(
                            format!("{}", app.profiles.len()),
                            pal.bg_elevated,
                            pal.text_muted,
                        )),
                )
                .child(prof_list)
                .into_any_element()
}
