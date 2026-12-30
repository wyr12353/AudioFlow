use super::*;

pub(super) fn render_autoeq_modal(
    app: &AudioFlowApp,
    mode: AutoEqModalMode,
    max_h: f32,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let lang = app.lang();

    if mode == AutoEqModalMode::Export {
        let export_txt = app.autoeq_export_text.clone();
        let copy_txt = export_txt.clone();
        let save_txt = export_txt.clone();
        let export_h = (max_h - 210.0).clamp(140.0, 320.0);

        let body = div()
            .px(px(20.0))
            .py(px(16.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .text_size(px(FONT_CAPTION))
                    .text_color(pal.text_secondary)
                    .child(t(lang, "exportAutoEqHint")),
            )
            .child(
                div()
                    .h(px(export_h))
                    .rounded(px(RADIUS_INNER))
                    .bg(pal.bg_canvas)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .overflow_hidden()
                    .child(
                        div()
                            .px(px(14.0))
                            .py(px(12.0))
                            .font_family(FONT_MONO)
                            .text_size(px(FONT_CAPTION))
                            .text_color(pal.text_primary)
                            .child(export_txt)
                            .overflow_y_smooth_scrollbar()
                            .id("autoeq-export-scroll")
                            .scrollbar_compact()
                            .scrollbar_inset_y(px(6.0))
                            .scrollbar_right(px(2.0)),
                    ),
            )
            .into_any_element();

        let footer = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .child(
                action_btn("aeq-copy-exp", t(lang, "copyText"), false, pal).on_click(cx.listener(
                    move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_txt.clone()));
                        this.notify(t(this.lang(), "copied"), false, cx);
                    },
                )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        action_btn("aeq-exp-close", t(lang, "close"), false, pal).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.close_modal(cx);
                            }),
                        ),
                    )
                    .child(
                        action_btn("aeq-save-exp", t(lang, "saveTxtFile"), true, pal).on_click(
                            cx.listener(move |this, _, _, cx| {
                                let modal_gen = this.modal_gen();
                                let dialog = rfd::FileDialog::new()
                                    .add_filter("AutoEQ Text", &["txt"])
                                    .set_file_name("AudioFlow-PEQ.txt");
                                let save_txt = save_txt.clone();
                                file_dialog::save_file(cx, dialog, move |this, p, cx| {
                                    match std::fs::write(&p, &save_txt) {
                                        Ok(()) => {
                                            this.close_modal_if(
                                                modal_gen,
                                                |modal| {
                                                    matches!(
                                                        modal,
                                                        ActiveModal::AutoEq(
                                                            AutoEqModalMode::Export
                                                        )
                                                    )
                                                },
                                                cx,
                                            );
                                            this.notify(t(this.lang(), "toastExported"), false, cx);
                                        }
                                        Err(e) => this.notify(
                                            format!("{}: {e}", t(this.lang(), "errWriteFailed")),
                                            true,
                                            cx,
                                        ),
                                    }
                                });
                            }),
                        ),
                    ),
            )
            .into_any_element();

        return modal_shell(
            t(lang, "exportAutoEqTitle"),
            IconName::Upload,
            false,
            560.0,
            max_h,
            true,
            app,
            pal,
            body,
            footer,
            cx,
        );
    }

    // Import mode: exact `.af-tablist` with animated blue underline bar
    let tab_idx = match app.autoeq_tab {
        AutoEqImportTab::Online => 0.0_f32,
        AutoEqImportTab::Paste => 1.0,
        AutoEqImportTab::Fit => 2.0,
    };
    let slide_tab = app
        .anim
        .sample_spring("autoeq-tab-indicator", tab_idx, SpringPreset::Snappy);
    let accent = pal.accent;
    let underline = canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let w = f32::from(bounds.size.width).max(1.0);
            let seg = w / 3.0;
            let bar_w = (seg - 28.0).max(20.0);
            let bx = f32::from(bounds.origin.x) + slide_tab * seg + (seg - bar_w) * 0.5;
            let by = f32::from(bounds.origin.y) + f32::from(bounds.size.height) - 2.5;
            window.paint_quad(
                fill(
                    Bounds::new(point(px(bx), px(by)), size(px(bar_w), px(2.5))),
                    accent,
                )
                .corner_radii(px(2.0)),
            );
        },
    )
    .size_full();

    let tab_btn = |id: &'static str, icon: IconName, label: SharedString, active: bool| {
        let fg = if active {
            pal.accent
        } else {
            pal.text_secondary
        };
        let fg_hover = pal.text_primary;
        div()
            .id(id)
            .cursor_pointer()
            .flex_1()
            .min_w(px(0.0))
            .py(px(11.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .text_size(px(FONT_SUB))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .hover(move |s| if active { s } else { s.text_color(fg_hover) })
            .child(lucide_icon(icon, 14.0, fg))
            .child(div().min_w(px(0.0)).truncate().child(label))
    };

    let tablist = div()
        .relative()
        .px(px(20.0))
        .border_b_1()
        .border_color(pal.border_subtle)
        .child(div().absolute().inset_0().px(px(20.0)).child(underline))
        .child(
            div()
                .relative()
                .flex()
                .items_stretch()
                .child(
                    tab_btn(
                        "aeq-tab-online",
                        IconName::Globe,
                        t(lang, "autoEqTabOnline"),
                        app.autoeq_tab == AutoEqImportTab::Online,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        let prev = this.autoeq_tab;
                        this.autoeq_tab = AutoEqImportTab::Online;
                        if prev != AutoEqImportTab::Online {
                            this.anim
                                .trigger_content_slide("autoeq-tab-content", -10.0, 170);
                        }
                        this.autoeq_search_input
                            .update(cx, |input, cx| input.focus(window, cx));
                        cx.notify();
                    })),
                )
                .child(
                    tab_btn(
                        "aeq-tab-paste",
                        IconName::FileText,
                        t(lang, "autoEqTabPaste"),
                        app.autoeq_tab == AutoEqImportTab::Paste,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        let prev = this.autoeq_tab;
                        this.autoeq_tab = AutoEqImportTab::Paste;
                        if prev != AutoEqImportTab::Paste {
                            let dir = if prev == AutoEqImportTab::Fit { -10.0 } else { 10.0 };
                            this.anim
                                .trigger_content_slide("autoeq-tab-content", dir, 170);
                        }
                        this.modal_focus.focus(window, cx);
                        cx.notify();
                    })),
                )
                .child(
                    tab_btn(
                        "aeq-tab-fit",
                        IconName::Sparkles,
                        t(lang, "autoEqTabFit"),
                        app.autoeq_tab == AutoEqImportTab::Fit,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        let prev = this.autoeq_tab;
                        this.autoeq_tab = AutoEqImportTab::Fit;
                        if prev != AutoEqImportTab::Fit {
                            this.anim
                                .trigger_content_slide("autoeq-tab-content", 10.0, 170);
                        }
                        this.modal_focus.focus(window, cx);
                        cx.notify();
                    })),
                ),
        );

    let import_tab_h = (max_h - 190.0).clamp(180.0, 420.0);
    let (tab_body, footer, split_footer): (AnyElement, AnyElement, bool) = match app.autoeq_tab {
        AutoEqImportTab::Online => {
            let mut results_col = div().flex().flex_col();
            if app.autoeq_results.is_empty() {
                results_col = results_col.child(
                    div()
                        .py(px(36.0))
                        .px(px(16.0))
                        .text_center()
                        .text_size(px(FONT_SUB))
                        .text_color(pal.text_muted)
                        .child(if app.autoeq_syncing {
                            t(lang, "autoEqSyncing")
                        } else {
                            t(lang, "autoEqNoMatches")
                        }),
                );
            } else {
                for (i, item) in app.autoeq_results.iter().enumerate() {
                    let entry = item.clone();
                    results_col = results_col.child(
                        div()
                            .id(SharedString::from(format!("aeq-res-{i}")))
                            .px(px(12.0))
                            .py(px(9.0))
                            .border_b_1()
                            .border_color(pal.border_subtle)
                            .hover({
                                let h = pal.bg_surface_hover;
                                move |s| s.bg(h)
                            })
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
                                            .text_size(px(FONT_BODY))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .truncate()
                                            .child(item.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .text_size(px(FONT_MICRO))
                                            .text_color(pal.text_muted)
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px(px(7.0))
                                                    .py(px(2.0))
                                                    .rounded(px(RADIUS_PILL))
                                                    .bg(pal.bg_surface)
                                                    .border_1()
                                                    .border_color(pal.border_subtle)
                                                    .text_color(pal.text_secondary)
                                                    .child(item.form_factor.clone()),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w(px(0.0))
                                                    .truncate()
                                                    .child(item.source.clone()),
                                            ),
                                    ),
                            )
                            .child({
                                let is_this_applying = app.autoeq_applying_path.as_deref()
                                    == Some(item.rel_path.as_str());
                                let any_applying = app.autoeq_applying_path.is_some();
                                let btn_label = if is_this_applying {
                                    t(lang, "autoEqFetching")
                                } else {
                                    t(lang, "autoEqApply")
                                };
                                action_btn_opts(
                                    SharedString::from(format!("aeq-apply-{i}")),
                                    btn_label,
                                    true,
                                    any_applying,
                                    pal,
                                )
                                .when(!any_applying, |el| {
                                    el.on_click(cx.listener(move |this, _, _, cx| {
                                        this.apply_online_autoeq(entry.clone(), cx);
                                    }))
                                })
                            }),
                    );
                }
            }

            let cache_text: SharedString = match &app.autoeq_sync_info {
                Some(info) if info.count > 0 => {
                    format!("{}: {}", t(lang, "autoEqCacheCount"), info.count).into()
                }
                _ => t(lang, "autoEqNoCache"),
            };

            let b = div()
                .px(px(20.0))
                .py(px(16.0))
                .h(px(import_tab_h))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .child(animated_input(&app.autoeq_search_input, pal)),
                        )
                        .child(
                            action_btn_opts(
                                "aeq-sync-btn",
                                if app.autoeq_syncing {
                                    t(lang, "autoEqSyncing")
                                } else {
                                    t(lang, "autoEqSyncBtn")
                                },
                                false,
                                app.autoeq_syncing,
                                pal,
                            )
                            .when(!app.autoeq_syncing, |el| {
                                el.on_click(cx.listener(|this, _, _, cx| {
                                    this.sync_autoeq_online(true, cx);
                                }))
                            }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .truncate()
                                .text_size(px(FONT_CAPTION))
                                .text_color(pal.text_muted)
                                .child(cache_text),
                        )
                        .child(
                            div()
                                .id("aeq-smart-refit-online")
                                .cursor_pointer()
                                .flex_shrink_0()
                                .px(px(6.0))
                                .py(px(3.0))
                                .rounded(px(RADIUS_MINI))
                                .hover({
                                    let h = pal.subtle_hover_bg();
                                    move |s| s.bg(h)
                                })
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.autoeq_smart_refit = !this.autoeq_smart_refit;
                                    cx.notify();
                                }))
                                .child(check_box(
                                    "aeq-refit-chk-online",
                                    app.autoeq_smart_refit,
                                    pal,
                                ))
                                .child(
                                    div()
                                        .text_size(px(FONT_CAPTION))
                                        .text_color(pal.text_secondary)
                                        .child(t(lang, "autoEqSmartRefitLabel")),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h(px(0.0))
                        .w_full()
                        .overflow_hidden()
                        .rounded(px(RADIUS_INNER))
                        .bg(pal.bg_canvas)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .child(
                            results_col
                                .w_full()
                                .pr(px(10.0))
                                .overflow_y_smooth_scrollbar()
                                .id("aeq-results-scroll")
                                .reset_on_change(app.autoeq_results_gen)
                                .scrollbar_compact()
                                .scrollbar_inset_y(px(6.0))
                                .scrollbar_right(px(2.0)),
                        ),
                )
                .into_any_element();

            let f = action_btn("aeq-close", t(lang, "close"), false, pal)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_modal(cx);
                }))
                .into_any_element();
            (b, f, false)
        }
        AutoEqImportTab::Paste => {
            let b = div()
                .px(px(20.0))
                .py(px(16.0))
                .h(px(import_tab_h))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(FONT_CAPTION))
                                .text_color(pal.text_secondary)
                                .child(t(lang, "importAutoEqHint")),
                        )
                        .child(
                            div()
                                .id("aeq-smart-refit-paste")
                                .cursor_pointer()
                                .flex_shrink_0()
                                .px(px(6.0))
                                .py(px(3.0))
                                .rounded(px(RADIUS_MINI))
                                .hover({
                                    let h = pal.subtle_hover_bg();
                                    move |s| s.bg(h)
                                })
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.autoeq_smart_refit = !this.autoeq_smart_refit;
                                    cx.notify();
                                }))
                                .child(check_box(
                                    "aeq-refit-chk-paste",
                                    app.autoeq_smart_refit,
                                    pal,
                                ))
                                .child(
                                    div()
                                        .text_size(px(FONT_CAPTION))
                                        .text_color(pal.text_secondary)
                                        .child(t(lang, "autoEqSmartRefitLabel")),
                                ),
                        ),
                )
                .child(
                    div().flex_1().min_h(px(0.0)).child(animated_textarea(
                        &app.autoeq_paste_input,
                        pal,
                        px(RADIUS_INNER),
                        px(8.0),
                    )),
                )
                .into_any_element();

            let f = div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    action_btn("aeq-pick-file", t(lang, "chooseTxtFile"), false, pal).on_click(
                        cx.listener(|_this, _, _, cx| {
                            let dialog =
                                rfd::FileDialog::new().add_filter("AutoEQ / APO", &["txt"]);
                            file_dialog::pick_file(cx, dialog, |this, p, cx| {
                                match storage::read_text_file_bounded(
                                    &p.display().to_string(),
                                    1024 * 1024,
                                ) {
                                    Ok(content) => this.apply_autoeq_text_str(&content, cx),
                                    Err(e) => this.notify(e, true, cx),
                                }
                            });
                        }),
                    ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            action_btn("aeq-paste-cancel", t(lang, "cancel"), false, pal).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.close_modal(cx);
                                }),
                            ),
                        )
                        .child(
                            action_btn("aeq-apply-paste", t(lang, "applyImport"), true, pal)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.apply_pasted_autoeq(cx);
                                })),
                        ),
                )
                .into_any_element();
            (b, f, true)
        }
        AutoEqImportTab::Fit => {
            let mut fit_col = div()
                .pl(px(20.0))
                .pr(px(20.0))
                .py(px(16.0))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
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
                                        .child(
                                            div()
                                                .min_w(px(0.0))
                                                .truncate()
                                                .text_size(px(FONT_SUB))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .child(t(lang, "autoFitMeasuredLabel")),
                                        )
                                        .when(!app.fit_measured_label.is_empty(), |el| {
                                            el.child(
                                                div()
                                                    .flex_shrink_0()
                                                    .max_w(px(180.0))
                                                    .px(px(8.0))
                                                    .py(px(3.0))
                                                    .rounded(px(RADIUS_PILL))
                                                    .bg(pal.bg_elevated)
                                                    .text_size(px(FONT_MICRO))
                                                    .text_color(pal.text_secondary)
                                                    .overflow_hidden()
                                                    .truncate()
                                                    .child(app.fit_measured_label.clone()),
                                            )
                                        }),
                                )
                                .child(
                                    action_btn(
                                        "fit-pick-csv",
                                        t(lang, "autoFitLoadCsv"),
                                        false,
                                        pal,
                                    )
                                    .on_click(cx.listener(|_this, _, window, cx| {
                                        let dialog = rfd::FileDialog::new()
                                            .add_filter("FR CSV/TXT", &["csv", "txt", "tsv", "frd"]);
                                        file_dialog::pick_file_in_window(
                                            window,
                                            cx,
                                            dialog,
                                            |this, p, window, cx| match storage::read_text_file_bounded(
                                                &p.display().to_string(),
                                                2 * 1024 * 1024,
                                            ) {
                                                Ok(txt) => {
                                                    this.fit_measured_label = p
                                                        .file_name()
                                                        .and_then(|n| n.to_str())
                                                        .unwrap_or("measured.csv")
                                                        .to_string();
                                                    this.fit_measured_csv = txt.clone();
                                                    this.fit_measured_input.update(cx, |s, cx| {
                                                        s.set_value(txt, window, cx);
                                                    });
                                                    this.fit_result = None;
                                                    cx.notify();
                                                }
                                                Err(e) => this.notify(e, true, cx),
                                            },
                                        );
                                    })),
                                ),
                        )
                        .child(div().h(px(96.0)).child(animated_textarea(
                            &app.fit_measured_input,
                            pal,
                            px(RADIUS_INNER),
                            px(8.0),
                        ))),
                )
                .child({
                    let target_presets: [(&'static str, &'static str, SharedString); 8] = [
                        ("fit-t-hie", "harman_ie_2019", t(lang, "targetHarmanIe")),
                        ("fit-t-hoe", "harman_oe_2018", t(lang, "targetHarmanOe")),
                        ("fit-t-ief", "ief_neutral_2023", t(lang, "targetIefNeutral")),
                        ("fit-t-jm1", "jm1_5128", SharedString::new_static("JM-1")),
                        ("fit-t-5128", "bk5128_df", SharedString::new_static("5128 DF")),
                        ("fit-t-ief25", "ief_pref_2025", SharedString::new_static("IEF 2025")),
                        ("fit-t-flat", "flat", t(lang, "targetFlat")),
                        ("fit-t-custom", "custom", t(lang, "autoFitTargetCustom")),
                    ];
                    let active_idx = target_presets
                        .iter()
                        .position(|(_, pid, _)| *pid == app.fit_target_preset)
                        .unwrap_or(0);
                    let target_col = (active_idx % 4) as f32;
                    let target_row = (active_idx / 4) as f32;
                    let slide_col = app.anim.sample_spring(
                        "fit-target-col",
                        target_col,
                        SpringPreset::Snappy,
                    );
                    let slide_row = app.anim.sample_spring(
                        "fit-target-row",
                        target_row,
                        SpringPreset::Snappy,
                    );
                    let pill_fill = pal.accent_soft;
                    let pill_border = pal.accent;
                    let selector_canvas = canvas(
                        |bounds, _, _| bounds,
                        move |bounds, _, window, _| {
                            let w = f32::from(bounds.size.width);
                            let h = f32::from(bounds.size.height);
                            if w <= 1.0 || h <= 1.0 {
                                return;
                            }
                            let gap = 4.0_f32;
                            let cell_w = ((w - 3.0 * gap) / 4.0).max(1.0);
                            let cell_h = ((h - gap) / 2.0).max(1.0);
                            let x = f32::from(bounds.origin.x) + slide_col * (cell_w + gap);
                            let y = f32::from(bounds.origin.y) + slide_row * (cell_h + gap);
                            window.paint_quad(quad(
                                Bounds::new(point(px(x), px(y)), size(px(cell_w), px(cell_h))),
                                Corners::all(px(RADIUS_MINI)),
                                pill_fill,
                                Edges::all(px(1.0)),
                                pill_border,
                                BorderStyle::Solid,
                            ));
                        },
                    )
                    .size_full();

                    let mut grid = div().relative().grid().grid_cols(4).gap(px(4.0));
                    for (elem_id, preset_id, label) in target_presets {
                        let active = app.fit_target_preset == preset_id;
                        let chip_t = app.anim.sample(
                            &format!("fit-target-chip-{preset_id}"),
                            if active { 1.0 } else { 0.0 },
                            160,
                        );
                        let fg = crate::anim::lerp_hsla(pal.text_secondary, pal.accent, chip_t);
                        let hover_bg = if active {
                            transparent_black()
                        } else {
                            pal.subtle_hover_bg()
                        };
                        let active_bg = if active {
                            transparent_black()
                        } else {
                            pal.subtle_active_bg()
                        };
                        let hover_fg = if active { pal.accent } else { pal.text_primary };
                        let tip = label.clone();
                        grid = grid.child(
                            div()
                                .id(elem_id)
                                .cursor_pointer()
                                .min_w(px(0.0))
                                .h(px(34.0))
                                .px(px(8.0))
                                .rounded(px(RADIUS_MINI))
                                .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                                .active(move |s| s.bg(active_bg))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(FONT_CAPTION))
                                .font_weight(if active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(fg)
                                .tooltip(crate::views::widgets::text_tooltip(tip))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.fit_target_preset = preset_id.into();
                                    this.fit_result = None;
                                    cx.notify();
                                }))
                                .child(div().min_w(px(0.0)).truncate().child(label)),
                        );
                    }

                    let is_custom = app.fit_target_preset == "custom";
                    let custom_t = app.anim.sample(
                        "fit-custom-target-open",
                        if is_custom { 1.0 } else { 0.0 },
                        180,
                    );

                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(FONT_SUB))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_primary)
                                .child(t(lang, "autoFitTargetLabel")),
                        )
                        .child(
                            div()
                                .mt(px(8.0))
                                .relative()
                                .p(px(3.0))
                                .rounded(px(RADIUS_INNER))
                                .bg(pal.bg_canvas)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .child(
                                    div()
                                        .absolute()
                                        .inset(px(3.0))
                                        .child(selector_canvas),
                                )
                                .child(grid),
                        )
                        .when(custom_t > 0.005, |el| {
                            let panel = div()
                                .p(px(12.0))
                                .rounded(px(RADIUS_INNER))
                                .bg(pal.bg_canvas)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .flex()
                                .flex_col()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(10.0))
                                        .child(
                                            action_btn(
                                                "fit-pick-target",
                                                t(lang, "autoFitLoadCsv"),
                                                false,
                                                pal,
                                            )
                                            .on_click(cx.listener(
                                                |_this, _, window, cx| {
                                                    let dialog = rfd::FileDialog::new().add_filter(
                                                        "Target CSV/TXT",
                                                        &["csv", "txt", "tsv", "frd"],
                                                    );
                                                    file_dialog::pick_file_in_window(
                                                        window,
                                                        cx,
                                                        dialog,
                                                        |this, p, window, cx| {
                                                            match storage::read_text_file_bounded(
                                                                &p.display().to_string(),
                                                                2 * 1024 * 1024,
                                                            ) {
                                                                Ok(txt) => {
                                                                    this.fit_target_label = p
                                                                        .file_name()
                                                                        .and_then(|n| n.to_str())
                                                                        .unwrap_or("target.csv")
                                                                        .to_string();
                                                                    this.fit_target_csv =
                                                                        txt.clone();
                                                                    this.fit_target_input.update(
                                                                        cx,
                                                                        |s, cx| {
                                                                            s.set_value(
                                                                                txt, window, cx,
                                                                            );
                                                                        },
                                                                    );
                                                                    this.fit_result = None;
                                                                    cx.notify();
                                                                }
                                                                Err(e) => this.notify(e, true, cx),
                                                            }
                                                        },
                                                    );
                                                },
                                            )),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .truncate()
                                                .text_size(px(FONT_CAPTION))
                                                .text_color(pal.text_secondary)
                                                .child(if app.fit_target_label.is_empty() {
                                                    t(lang, "autoFitTargetCustom")
                                                } else {
                                                    SharedString::from(app.fit_target_label.clone())
                                                }),
                                        )
                                        .when(!app.fit_target_csv.trim().is_empty(), |el2| {
                                            el2.child(
                                                action_btn(
                                                    "fit-save-custom-target",
                                                    t(lang, "saveCustomTargetBtn"),
                                                    false,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.save_current_custom_target(cx);
                                                })),
                                            )
                                        }),
                                )
                                .child(div().h(px(76.0)).child(animated_textarea(
                                    &app.fit_target_input,
                                    pal,
                                    px(RADIUS_CONTROL),
                                    px(8.0),
                                )));
                            el.child(
                                div()
                                    .mt(px(10.0 * custom_t))
                                    .w_full()
                                    .overflow_hidden()
                                    .when(custom_t < 0.999, |w| {
                                        w.h(px(148.0 * custom_t)).opacity(custom_t)
                                    })
                                    .child(panel),
                            )
                        })
                });

            let fit_range_values = [6000u32, 8000, 10000, 16000];
            let fit_range_idx = fit_range_values
                .iter()
                .position(|&hz| hz == app.fit_max_hz)
                .unwrap_or(2);
            let fit_range_labels: Vec<(String, SharedString)> = fit_range_values
                .iter()
                .map(|hz| {
                    (
                        format!("fit-max-{hz}"),
                        SharedString::from(format!("{} kHz", hz / 1000)),
                    )
                })
                .collect();
            let entity_range = cx.entity().downgrade();
            let fit_range = animated_pill_segmented(
                "fit-max-hz-seg",
                &fit_range_labels,
                fit_range_idx,
                false,
                true,
                false,
                &app.anim,
                pal,
                move |idx, _, cx| {
                    if let Some(&hz) = fit_range_values.get(idx) {
                        let _ = entity_range.update(cx, |this, cx| {
                            this.fit_max_hz = hz;
                            this.fit_result = None;
                            cx.notify();
                        });
                    }
                },
            )
            .w(px(268.0));
            fit_col = fit_col.child(
                div()
                    .px(px(12.0))
                    .py(px(8.0))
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
                            .text_size(px(FONT_SUB))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_primary)
                            .child(t(lang, "autoFitRangeLabel")),
                    )
                    .child(fit_range),
            );

            let result_t = app.anim.sample(
                "fit-result-vis",
                if app.fit_result.is_some() { 1.0 } else { 0.0 },
                180,
            );
            if let Some(res) = &app.fit_result {
                fit_col = fit_col.child(
                    div()
                        .relative()
                        .when(result_t < 0.999, |el| {
                            el.top(px((1.0 - result_t) * 6.0)).opacity(result_t)
                        })
                        .px(px(14.0))
                        .py(px(10.0))
                        .rounded(px(RADIUS_INNER))
                        .bg(pal.ok_soft)
                        .border_1()
                        .border_color(pal.ok.opacity(0.4))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(px(FONT_CAPTION))
                        .text_color(pal.text_primary)
                        .child(lucide_icon(IconName::Check, 14.0, pal.ok))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .font_family(FONT_MONO)
                                .child(format!(
                                    "{}: {:.2} dB → {:.2} dB · {} {:+.1} dB ({} {})",
                                    t(lang, "autoFitRmseSummary"),
                                    res.rmse_before_db,
                                    res.rmse_after_db,
                                    t(lang, "preampShort"),
                                    res.recommended_preamp_db,
                                    res.bands.iter().filter(|b| b.enabled).count(),
                                    t(lang, "autoFitBandsUnit")
                                )),
                        ),
                );
            }

            let fitted_opt = app.fit_result.clone();
            let fit_is_primary = fitted_opt.is_none();
            let fit_spin = app.anim.refresh_spin_angle("fit-running", app.fit_running);
            let f = div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    crate::views::widgets::action_btn_frame("fit-run", fit_is_primary, pal)
                        .when(app.fit_running, |el| el.opacity(0.75).cursor_default())
                        .when(!app.fit_running, |el| {
                            el.on_click(cx.listener(|this, _, _, cx| {
                                this.run_fr_autofit(cx);
                            }))
                        })
                        .when_some(fit_spin, |el, angle| {
                            el.child(crate::views::widgets::refresh_icon_canvas(
                                angle,
                                14.0,
                                if fit_is_primary {
                                    pal.accent_contrast
                                } else {
                                    pal.accent
                                },
                            ))
                        })
                        .child(if app.fit_running {
                            t(lang, "autoFitRunning")
                        } else {
                            t(lang, "autoFitRunBtn")
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            action_btn("fit-cancel", t(lang, "cancel"), false, pal).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.close_modal(cx);
                                }),
                            ),
                        )
                        .when_some(fitted_opt, |el, fitted| {
                            el.child(
                                action_btn("fit-apply", t(lang, "autoFitApplyBtn"), true, pal)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let label = match &fitted.overlay.measured_label {
                                            Some(m) if !m.is_empty() => {
                                                format!("{m} → {}", fitted.overlay.target_label)
                                            }
                                            _ => format!(
                                                "Auto-Fit → {}",
                                                fitted.overlay.target_label
                                            ),
                                        };
                                        this.share_curve_label = Some(label);
                                        this.overlay = Some(fitted.overlay.clone());
                                        this.target_preset_id = "custom".into();
                                        this.update_peq_bands(
                                            fitted.bands.clone(),
                                            Some(fitted.recommended_preamp_db),
                                            true,
                                            cx,
                                        );
                                        this.close_modal(cx);
                                        this.notify(
                                            t(this.lang(), "toastAutoFitApplied"),
                                            false,
                                            cx,
                                        );
                                    })),
                            )
                        }),
                )
                .into_any_element();
            let fit_body = div()
                .h(px(import_tab_h))
                .w_full()
                .overflow_hidden()
                .child(
                    fit_col
                        .w_full()
                        .overflow_y_smooth_scrollbar()
                        .id("autoeq-fit-scroll")
                        .scrollbar_compact()
                        .scrollbar_inset_y(px(8.0))
                        .scrollbar_right(px(2.0)),
                )
                .into_any_element();
            (fit_body, f, true)
        }
    };

    let (tab_offset_x, tab_opacity) = app.anim.sample_content_slide("autoeq-tab-content");
    let body = div()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(tablist)
        .child(
            div()
                .relative()
                .when(tab_offset_x.abs() > 0.05, |el| el.left(px(tab_offset_x)))
                .when(tab_opacity < 0.999, |el| el.opacity(tab_opacity))
                .child(tab_body),
        )
        .into_any_element();

    modal_shell(
        t(lang, "importAutoEqTitle"),
        IconName::Download,
        false,
        600.0,
        max_h,
        split_footer,
        app,
        pal,
        body,
        footer,
        cx,
    )
}

