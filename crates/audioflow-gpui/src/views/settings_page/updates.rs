use super::helpers::*;
use super::*;

pub(super) fn collect_update_groups(
    app: &AudioFlowApp,
    s: &audioflow_core::model::AppSettings,
    lang: &str,
    query: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> Vec<AnyElement> {
    let mut groups = Vec::new();
    let chan_ctrl = settings_dropdown(
        "set-dd-channel",
        vec![
            ("stable", SharedString::from(t(lang, "aboutChannelStable"))),
            ("beta", SharedString::from(t(lang, "aboutChannelBeta"))),
        ],
        if s.update_channel == "prerelease" { 1 } else { 0 },
        200.0,
        app,
        pal,
        |this, idx, window, cx| {
            let val = if idx == 1 { "prerelease" } else { "stable" };
            this.update_settings_with(|c| c.update_channel = val.into(), window, cx);
        },
        cx,
    );
    let mut g_upd = FilteredGroup::new();
    g_upd.push_row(
        query,
        t(lang, "aboutAutoCheckLabel"),
        Some(t(lang, "aboutAutoCheckDesc")),
        "update check auto version github 更新 检查 版本",
        switch_ctrl(
            "set-upd-auto-search",
            s.auto_check_updates,
            &app.anim,
            pal,
            |this, v, w, cx| {
                this.update_settings_with(|c| c.auto_check_updates = v, w, cx);
            },
            cx,
        ),
        pal,
    );
    g_upd.push_hint(
        query,
        t(lang, "aboutChannelLabel"),
        Some(t(lang, "aboutChannelDesc")),
        "update channel stable beta prerelease 更新 通道 稳定 测试版",
        chan_ctrl,
        pal,
    );
    if let Some(el) = g_upd.finish(t(lang, "aboutGroupUpdate"), pal) {
        groups.push(el);
    }
    groups
}

pub(super) fn render_updates(
    app: &AudioFlowApp,
    s: &audioflow_core::model::AppSettings,
    lang: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let has_update = app.latest_update.as_ref().is_some_and(|u| u.has_update);
    let chan_ctrl = settings_dropdown(
                "set-dd-channel",
                vec![
                    ("stable", SharedString::from(t(lang, "aboutChannelStable"))),
                    ("beta", SharedString::from(t(lang, "aboutChannelBeta"))),
                ],
                if s.update_channel == "prerelease" { 1 } else { 0 },
                200.0,
                app,
                pal,
                |this, idx, window, cx| {
                    let val = if idx == 1 { "prerelease" } else { "stable" };
                    this.update_settings_with(|c| c.update_channel = val.into(), window, cx);
                },
                cx,
            );

            let about_icon = backdrop_blur::app_icon_image(cx).map(|icon_img| {
                div()
                    .w(px(72.0))
                    .h(px(72.0))
                    .rounded(px(18.0))
                    .overflow_hidden()
                    .border_1()
                    .border_color(pal.border_subtle)
                    .child(
                        canvas(
                            |bounds, _, _| bounds,
                            move |bounds, _, window, _| {
                                let _ = window.paint_image(
                                    bounds,
                                    bounds,
                                    Corners::all(px(18.0)),
                                    icon_img.clone(),
                                    0,
                                    false,
                                );
                            },
                        )
                        .size_full(),
                    )
            });

            let check_spin = app.anim.refresh_spin_angle("updates", app.checking_updates);
            let check_icon = if let Some(angle) = check_spin {
                refresh_icon_canvas(angle, 15.0, pal.accent)
            } else {
                lucide_icon(IconName::RefreshCw, 15.0, pal.text_primary)
            };

            let mut about_col = div().flex().flex_col().gap(px(18.0)).child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.0))
                    .py(px(12.0))
                    .when_some(about_icon, |el, ic| el.child(ic))
                    .child(
                        div()
                            .text_size(px(28.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(pal.text_primary)
                            .child("AudioFlow"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                pill(
                                    format!("v{}", audioflow_core::APP_VERSION),
                                    pal.accent,
                                    pal.accent_contrast,
                                )
                                .font_family(FONT_MONO),
                            )
                            .child(pill("GPL-3.0", pal.bg_elevated, pal.text_secondary)),
                    )
                    .child(
                        div()
                            .max_w(px(460.0))
                            .text_center()
                            .text_size(px(14.0))
                            .line_height(px(21.0))
                            .text_color(pal.text_secondary)
                            .child(t(lang, "aboutTaglineShort")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .mt(px(4.0))
                            .child(
                                div()
                                    .id("upd-check")
                                    .cursor_pointer()
                                    .h(px(38.0))
                                    .px(px(18.0))
                                    .rounded(px(999.0))
                                    .bg(pal.bg_elevated)
                                    .hover({
                                        let h = pal.bg_elevated_hover;
                                        let b = pal.border_strong;
                                        move |st| st.bg(h).border_color(b)
                                    })
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .text_size(px(FONT_BODY))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .when(app.checking_updates, |el| el.opacity(0.8))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.check_updates_now(cx);
                                    }))
                                    .child(check_icon)
                                    .child(if app.checking_updates {
                                        t(lang, "aboutCheckingUpdate")
                                    } else {
                                        t(lang, "aboutCheckUpdate")
                                    }),
                            )
                            .when(has_update, |el| {
                                let update = app.latest_update.as_ref();
                                let mut row = el.child(
                                    action_btn(
                                        "upd-install",
                                        format!(
                                            "{} v{}",
                                            t(lang, "aboutDownloadUpdate"),
                                            update.map(|u| u.latest_version.as_str()).unwrap_or("")
                                        ),
                                        true,
                                        pal,
                                    )
                                    .rounded(px(999.0))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.download_and_install_update(cx);
                                    })),
                                );
                                if let Some(url) = update
                                    .map(|u| u.release_url.clone())
                                    .filter(|url| !url.is_empty())
                                {
                                    row = row.child(
                                        action_btn(
                                            "upd-release",
                                            t(lang, "aboutViewRelease"),
                                            false,
                                            pal,
                                        )
                                        .rounded(px(999.0))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Err(error) = updater::open_allowed_url(&url) {
                                                this.notify(error, true, cx);
                                            }
                                        })),
                                    );
                                }
                                row
                            }),
                    ),
            );

            if let Some(prog) = &app.update_progress {
                let stage_text = if prog.stage == "launching" {
                    t(lang, "aboutUpdatingLaunching")
                } else if prog.stage == "error" {
                    prog.message
                        .clone()
                        .unwrap_or_else(|| t(lang, "aboutUpdateFailed"))
                } else {
                    t(lang, "aboutUpdatingDownloading")
                };
                let is_dl = prog.stage == "downloading";
                let pct_f = prog
                    .percent
                    .map(|p| (p.min(100) as f32) / 100.0)
                    .unwrap_or(if is_dl { 0.0 } else { 1.0 });
                let size_str = if is_dl && prog.total_bytes > 0 {
                    let dl_mb = prog.downloaded_bytes as f64 / (1024.0 * 1024.0);
                    let tot_mb = prog.total_bytes as f64 / (1024.0 * 1024.0);
                    format!(
                        "{dl_mb:.1} / {tot_mb:.1} MB ({}%)",
                        prog.percent.unwrap_or(0)
                    )
                } else if is_dl {
                    format!("{}%", prog.percent.unwrap_or(0))
                } else {
                    String::new()
                };
                about_col = about_col.child(
                    card_box(pal)
                        .px(px(16.0))
                        .py(px(12.0))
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
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if prog.stage == "error" {
                                            pal.danger
                                        } else {
                                            pal.text_primary
                                        })
                                        .child(stage_text),
                                )
                                .when(!size_str.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(px(12.5))
                                            .text_color(pal.text_secondary)
                                            .child(size_str),
                                    )
                                }),
                        )
                        .when(prog.stage != "error", |el| {
                            el.child(
                                div()
                                    .w_full()
                                    .h(px(6.0))
                                    .rounded(px(999.0))
                                    .bg(pal.bg_canvas)
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(pct_f.clamp(0.04, 1.0)))
                                            .rounded(px(999.0))
                                            .bg(pal.accent),
                                    ),
                            )
                        }),
                );
            }

            let about_icon_row = |icon: IconName,
                                  title: String,
                                  desc: Option<String>,
                                  control: AnyElement,
                                  first: bool| {
                div()
                    .px(px(18.0))
                    .py(px(14.0))
                    .when(!first, |el| el.border_t_1().border_color(pal.border_subtle))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .w(px(34.0))
                                    .h(px(34.0))
                                    .rounded(px(999.0))
                                    .bg(pal.bg_elevated)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .child(lucide_icon(icon, 15.0, pal.text_secondary)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(px(FONT_BODY))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child(title),
                                    )
                                    .when_some(desc, |el, d| {
                                        el.child(
                                            div()
                                                .text_size(px(FONT_CAPTION))
                                                .line_height(px(17.0))
                                                .text_color(pal.text_secondary)
                                                .child(d),
                                        )
                                    }),
                            ),
                    )
                    .child(control)
            };

            let hover_row_bg = pal.bg_surface_hover;
            about_col
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .pl(px(4.0))
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(t(lang, "aboutGroupUpdate")),
                        )
                        .child(
                            card_box(pal)
                                .p(px(0.0))
                                .flex()
                                .flex_col()
                                .child(about_icon_row(
                                    IconName::RotateCcw,
                                    t(lang, "aboutAutoCheckLabel"),
                                    Some(t(lang, "aboutAutoCheckDesc")),
                                    switch_ctrl(
                                        "set-upd-auto",
                                        s.auto_check_updates,
                                        &app.anim,
                                        pal,
                                        |this, v, w, cx| {
                                            this.update_settings_with(
                                                |c| c.auto_check_updates = v,
                                                w,
                                                cx,
                                            );
                                        },
                                        cx,
                                    ),
                                    true,
                                ))
                                .child(about_icon_row(
                                    IconName::GitBranch,
                                    t(lang, "aboutChannelLabel"),
                                    Some(t(lang, "aboutChannelDesc")),
                                    chan_ctrl,
                                    false,
                                )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .pl(px(4.0))
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(t(lang, "aboutGroupMore")),
                        )
                        .child(
                            card_box(pal)
                                .p(px(0.0))
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .id("about-open-star")
                                        .cursor_pointer()
                                        .px(px(18.0))
                                        .py(px(14.0))
                                        .rounded_t(px(17.0))
                                        .hover(move |st| st.bg(hover_row_bg))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(14.0))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Err(e) = updater::open_allowed_url(
                                                "https://github.com/wyr12353/AudioFlow",
                                            ) {
                                                this.notify(e, true, cx);
                                            }
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .flex()
                                                .items_center()
                                                .gap(px(12.0))
                                                .child(
                                                    div()
                                                        .w(px(36.0))
                                                        .h(px(36.0))
                                                        .rounded(px(999.0))
                                                        .bg(pal.warn_soft)
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .flex_shrink_0()
                                                        .child(lucide_icon(
                                                            IconName::Star,
                                                            16.0,
                                                            pal.warn,
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w(px(0.0))
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(2.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(FONT_BODY))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_primary)
                                                                .child(t(lang, "aboutStarLabel")),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(FONT_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(t(lang, "aboutStarDesc")),
                                                        ),
                                                ),
                                        )
                                        .child(lucide_icon(
                                            IconName::ExternalLink,
                                            15.0,
                                            pal.text_muted,
                                        )),
                                )
                                .child(
                                    div()
                                        .id("about-open-repo")
                                        .cursor_pointer()
                                        .px(px(18.0))
                                        .py(px(14.0))
                                        .rounded_b(px(17.0))
                                        .border_t_1()
                                        .border_color(pal.border_subtle)
                                        .hover(move |st| st.bg(hover_row_bg))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(14.0))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Err(e) = updater::open_allowed_url(
                                                "https://github.com/wyr12353/AudioFlow",
                                            ) {
                                                this.notify(e, true, cx);
                                            }
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .flex()
                                                .items_center()
                                                .gap(px(12.0))
                                                .child(
                                                    div()
                                                        .w(px(36.0))
                                                        .h(px(36.0))
                                                        .rounded(px(999.0))
                                                        .bg(pal.bg_elevated)
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .flex_shrink_0()
                                                        .child(lucide_icon(
                                                            IconName::Code,
                                                            16.0,
                                                            pal.text_secondary,
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w(px(0.0))
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(2.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(FONT_BODY))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_primary)
                                                                .child(t(
                                                                    lang,
                                                                    "aboutProjectLabel",
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .font_family(FONT_MONO)
                                                                .text_size(px(FONT_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(
                                                                    "github.com/wyr12353/AudioFlow",
                                                                ),
                                                        ),
                                                ),
                                        )
                                        .child(lucide_icon(
                                            IconName::ExternalLink,
                                            15.0,
                                            pal.text_muted,
                                        )),
                                ),
                        ),
                )
                .into_any_element()
}
