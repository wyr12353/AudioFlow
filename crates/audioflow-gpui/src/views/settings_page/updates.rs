use super::helpers::*;
use super::*;
use crate::theme::{FONT_MICRO, FONT_SECTION, FONT_SUB, RADIUS_CARD, RADIUS_PILL};
use crate::views::widgets::{
    format_bytes_human, format_speed_human, icon_btn, update_progress_bar, update_stepper_row,
    UpdateStepState,
};

fn update_channel_control(
    app: &AudioFlowApp,
    s: &audioflow_core::model::AppSettings,
    lang: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let is_updating = app
        .state
        .app_updating
        .load(std::sync::atomic::Ordering::Acquire);
    let chan_label = if s.update_channel == "prerelease" {
        t(lang, "aboutChannelBeta")
    } else {
        t(lang, "aboutChannelStable")
    };
    if is_updating {
        disabled_choice_display(chan_label, 200.0, pal)
    } else {
        settings_dropdown(
            "set-dd-channel",
            vec![
                ("stable", t(lang, "aboutChannelStable")),
                ("beta", t(lang, "aboutChannelBeta")),
            ],
            if s.update_channel == "prerelease" {
                1
            } else {
                0
            },
            200.0,
            app,
            pal,
            |this, idx, window, cx| {
                let val = if idx == 1 { "prerelease" } else { "stable" };
                this.set_update_channel(val, window, cx);
            },
            cx,
        )
    }
}

pub(super) fn collect_update_groups(
    app: &AudioFlowApp,
    s: &audioflow_core::model::AppSettings,
    lang: &str,
    query: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> Vec<AnyElement> {
    let mut groups = Vec::new();
    let chan_ctrl = update_channel_control(app, s, lang, pal, cx);
    let mut g_upd = FilteredGroup::new();
    g_upd.push_row(
        query,
        t(lang, "aboutAutoCheckLabel"),
        Some(t(lang, "aboutAutoCheckDesc")),
        "update check auto version github 更新 检查 版本",
        switch_ctrl(
            "set-upd-auto",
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
    let is_updating = app
        .state
        .app_updating
        .load(std::sync::atomic::Ordering::Acquire);
    let chan_ctrl = update_channel_control(app, s, lang, pal, cx);

    let about_icon = backdrop_blur::app_icon_image(cx).map(|icon_img| {
        div()
            .w(px(72.0))
            .h(px(72.0))
            .rounded(px(RADIUS_CARD))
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
                            Corners::all(px(RADIUS_CARD)),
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

    let about_col = div().flex().flex_col().gap(px(18.0)).child(
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.0))
            .py(px(12.0))
            .when_some(about_icon, |el, ic| el.child(ic))
            .child(
                div()
                    .text_size(px(FONT_PAGE))
                    .line_height(px(LINE_PAGE))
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
                    .when(audioflow_core::storage::is_portable_mode(), |el| {
                        el.child(pill("Portable", pal.accent_soft, pal.accent))
                    })
                    .child(pill("GPL-3.0", pal.bg_elevated, pal.text_secondary)),
            )
            .child(
                div()
                    .max_w(px(460.0))
                    .text_center()
                    .text_size(px(FONT_SUB))
                    .line_height(px(LINE_BODY))
                    .text_color(pal.text_secondary)
                    .child(t(lang, "aboutTaglineShort")),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0))
                    .mt(px(6.0))
                    .child({
                        let check_disabled = app.checking_updates || is_updating;
                        action_btn_frame("upd-check", false, pal)
                            .when(check_disabled, |el| el.opacity(0.55).cursor_default())
                            .when(!check_disabled, |el| {
                                el.on_click(cx.listener(|this, _, _, cx| {
                                    this.check_updates_now(cx);
                                }))
                            })
                            .child(check_icon)
                            .child(if app.checking_updates {
                                t(lang, "aboutCheckingUpdate")
                            } else {
                                t(lang, "aboutCheckUpdate")
                            })
                    })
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
                            .when(is_updating, |b| b.opacity(0.55).cursor_default())
                            .when(!is_updating, |b| {
                                b.on_click(cx.listener(|this, _, window, cx| {
                                    this.download_and_install_update(window, cx);
                                }))
                            }),
                        );
                        if let Some(url) = update
                            .map(|u| u.release_url.clone())
                            .filter(|url| !url.is_empty())
                        {
                            row = row.child(
                                action_btn("upd-release", t(lang, "aboutViewRelease"), false, pal)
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

    let update_progress_card = app.update_progress.as_ref().map(|prog| {
        let stage = prog.stage.as_str();
        let is_error = stage == "error";
        let is_canceling = app
            .update_cancel
            .as_ref()
            .is_some_and(|c| c.load(std::sync::atomic::Ordering::Acquire));
        let target_ver = app
            .latest_update
            .as_ref()
            .map(|u| u.latest_version.as_str())
            .filter(|v| !v.is_empty());

        let (badge_icon, badge_bg, badge_fg, title_text) = match stage {
            "downloading" => (
                IconName::Download,
                pal.accent_soft,
                pal.accent,
                if is_canceling {
                    t(lang, "updateCanceling")
                } else {
                    t(lang, "updateModalDownloading")
                },
            ),
            "verifying" => (
                IconName::ShieldCheck,
                pal.accent_soft,
                pal.accent,
                t(lang, "updateModalVerifying"),
            ),
            "launching" => (
                IconName::Sparkles,
                pal.ok_soft,
                pal.ok,
                t(lang, "updateModalStarting"),
            ),
            "error" => (
                IconName::CircleAlert,
                pal.danger_soft,
                pal.danger,
                t(lang, "aboutUpdateFailed"),
            ),
            _ => (
                IconName::Download,
                pal.accent_soft,
                pal.accent,
                t(lang, "updateModalPreparing"),
            ),
        };

        let detail_text: SharedString = if is_error {
            prog.message
                .clone()
                .map(SharedString::from)
                .unwrap_or_else(|| t(lang, "aboutUpdateFailed"))
        } else if stage == "downloading" {
            let speed = format_speed_human(app.update_speed_bps);
            if prog.total_bytes > 0 {
                let bytes_part = format!(
                    "{} / {}",
                    format_bytes_human(prog.downloaded_bytes),
                    format_bytes_human(prog.total_bytes)
                );
                if speed.is_empty() {
                    SharedString::from(bytes_part)
                } else {
                    SharedString::from(format!("{bytes_part} · {speed}"))
                }
            } else if prog.downloaded_bytes > 0 {
                let bytes_part = format_bytes_human(prog.downloaded_bytes);
                if speed.is_empty() {
                    SharedString::from(bytes_part)
                } else {
                    SharedString::from(format!("{bytes_part} · {speed}"))
                }
            } else {
                t(lang, "updateModalPreparing")
            }
        } else if stage == "verifying" {
            t(lang, "updateStepVerifyDesc")
        } else if stage == "launching" {
            t(lang, "updateStepInstallDesc")
        } else {
            t(lang, "updateModalPreparing")
        };

        let raw_percent = match stage {
            "verifying" | "launching" => 100u8,
            _ => prog.percent.unwrap_or(0).min(100),
        };
        let indeterminate = stage == "preparing"
            || (stage == "downloading" && prog.total_bytes == 0)
            || stage == "verifying";
        let anim_fill = app
            .anim
            .sample("update-dl-bar", raw_percent as f32 / 100.0, 160);
        let reduce_motion = cx.reduce_motion();
        let shimmer_phase = if !is_error && !reduce_motion {
            let started = app
                .update_anim_started
                .unwrap_or_else(std::time::Instant::now);
            ((started.elapsed().as_secs_f32()) / 1.35).rem_euclid(1.0)
        } else {
            // Keep an indeterminate capsule centered and steady under reduced motion.
            0.5
        };
        let bar_color = if stage == "launching" {
            pal.ok
        } else {
            pal.accent
        };
        let sheen_color: Hsla = if reduce_motion {
            transparent_black()
        } else if pal.dark {
            gpui_kit::rgba(0xffffff42).into()
        } else {
            gpui_kit::rgba(0xffffff6b).into()
        };

        let steps = [
            (
                t(lang, "updateStepDownload"),
                match stage {
                    "verifying" | "launching" => UpdateStepState::Done,
                    "error" => UpdateStepState::Failed,
                    _ => UpdateStepState::Active,
                },
            ),
            (
                t(lang, "updateStepVerify"),
                match stage {
                    "launching" => UpdateStepState::Done,
                    "verifying" => UpdateStepState::Active,
                    _ => UpdateStepState::Pending,
                },
            ),
            (
                t(lang, "updateStepInstall"),
                match stage {
                    "launching" => UpdateStepState::Active,
                    _ => UpdateStepState::Pending,
                },
            ),
        ];

        let can_cancel = matches!(stage, "preparing" | "downloading") && !is_canceling;
        let show_pct = !is_error && !indeterminate;

        let mut card = card_box_plain(pal)
            .w_full()
            .p(px(SPACE_5))
            .when(is_error, |el| {
                el.border_1().border_color(pal.danger.opacity(0.35))
            })
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(SPACE_3))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .items_center()
                            .gap(px(SPACE_3))
                            .child(
                                div()
                                    .w(px(36.0))
                                    .h(px(36.0))
                                    .flex_shrink_0()
                                    .rounded(px(RADIUS_PILL))
                                    .bg(badge_bg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_icon(badge_icon, 16.0, badge_fg)),
                            )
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
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .min_w(px(0.0))
                                                    .truncate()
                                                    .text_size(px(FONT_BODY))
                                                    .line_height(px(LINE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(if is_error {
                                                        pal.danger
                                                    } else {
                                                        pal.text_primary
                                                    })
                                                    .child(title_text),
                                            )
                                            .when_some(target_ver, |row, ver| {
                                                row.child(
                                                    pill(
                                                        format!(
                                                            "v{} → v{ver}",
                                                            audioflow_core::APP_VERSION
                                                        ),
                                                        pal.accent_soft,
                                                        pal.accent,
                                                    )
                                                    .font_family(FONT_MONO)
                                                    .text_size(px(FONT_MICRO)),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .min_w(px(0.0))
                                            .truncate()
                                            .when(stage == "downloading", |d| d.font_family(FONT_MONO))
                                            .text_size(px(FONT_CAPTION))
                                            .line_height(px(LINE_CAPTION))
                                            .text_color(if is_error {
                                                pal.text_secondary
                                            } else {
                                                pal.text_muted
                                            })
                                            .child(detail_text),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .when(show_pct, |el| {
                                el.child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(FONT_SECTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(bar_color)
                                        .child(format!("{raw_percent}%")),
                                )
                            })
                            .when(can_cancel, |el| {
                                el.child(
                                    action_btn("upd-cancel-dl", t(lang, "cancel"), false, pal)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.cancel_update_download(cx);
                                        })),
                                )
                            })
                            .when(is_error, |el| {
                                el.child(
                                    action_btn("upd-retry", t(lang, "updateRetryBtn"), true, pal)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.download_and_install_update(window, cx);
                                        })),
                                )
                                .child(
                                    icon_btn("upd-dismiss-err", IconName::X, 14.0, pal).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.dismiss_update_progress(cx);
                                        }),
                                    ),
                                )
                            }),
                    ),
            );

        if !is_error {
            card = card
                .child(update_progress_bar(
                    anim_fill,
                    indeterminate,
                    shimmer_phase,
                    bar_color,
                    pal.bg_elevated,
                    sheen_color,
                ))
                .child(
                    div()
                        .pt(px(2.0))
                        .child(update_stepper_row(&steps, pal)),
                );
        }

        card.into_any_element()
    });

    let about_col = about_col.when_some(update_progress_card, |col, card| col.child(card));

    let about_icon_row = |icon: IconName,
                          title: SharedString,
                          desc: Option<SharedString>,
                          control: AnyElement,
                          first: bool| {
            div()
                .py(px(14.0))
                .when(!first, |el| el.border_t_1().border_color(pal.border_subtle))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_x(px(SPACE_4))
                .gap_y(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(180.0))
                        .flex()
                        .items_center()
                        .gap(px(SPACE_3))
                        .child(
                            div()
                                .w(px(36.0))
                                .h(px(36.0))
                                .rounded(px(RADIUS_PILL))
                                .bg(pal.bg_elevated)
                                .flex()
                                .items_center()
                                .justify_center()
                                .flex_shrink_0()
                                .child(lucide_icon(icon, 16.0, pal.text_secondary)),
                        )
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
                                        .line_height(px(LINE_BODY))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child(title),
                                )
                                .when_some(desc, |el, d| {
                                    el.child(
                                        div()
                                            .text_size(px(FONT_CAPTION))
                                            .line_height(px(LINE_CAPTION))
                                            .text_color(pal.text_secondary)
                                            .child(d),
                                    )
                                }),
                        ),
                )
                .child(div().max_w_full().flex_shrink_0().child(control))
        };

    let hover_row_bg = pal.bg_surface_hover;
    let update_rows = div()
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
                    this.update_settings_with(|c| c.auto_check_updates = v, w, cx);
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
        ));
    about_col
        .child(setting_group_box(
            t(lang, "aboutGroupUpdate"),
            update_rows,
            pal,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(group_label(t(lang, "aboutGroupMore"), pal))
                .child(
                    card_box_plain(pal)
                        .p(px(0.0))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .id("about-open-star")
                                .cursor_pointer()
                                .px(px(SPACE_5))
                                .py(px(14.0))
                                .rounded_t(px(RADIUS_CARD))
                                .hover(move |st| st.bg(hover_row_bg))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(SPACE_4))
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
                                                .rounded(px(RADIUS_PILL))
                                                .bg(pal.warn_soft)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .flex_shrink_0()
                                                .child(lucide_icon(IconName::Star, 16.0, pal.warn)),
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
                                                        .line_height(px(LINE_CAPTION))
                                                        .text_color(pal.text_secondary)
                                                        .child(t(lang, "aboutStarDesc")),
                                                ),
                                        ),
                                )
                                .child(lucide_icon(IconName::ExternalLink, 15.0, pal.text_muted)),
                        )
                        .child(
                            div()
                                .id("about-open-repo")
                                .cursor_pointer()
                                .px(px(SPACE_5))
                                .py(px(14.0))
                                .rounded_b(px(RADIUS_CARD))
                                .border_t_1()
                                .border_color(pal.border_subtle)
                                .hover(move |st| st.bg(hover_row_bg))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(SPACE_4))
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
                                                .rounded(px(RADIUS_PILL))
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
                                                        .child(t(lang, "aboutProjectLabel")),
                                                )
                                                .child(
                                                    div()
                                                        .font_family(FONT_MONO)
                                                        .text_size(px(FONT_CAPTION))
                                                        .line_height(px(LINE_CAPTION))
                                                        .text_color(pal.text_secondary)
                                                        .child("github.com/wyr12353/AudioFlow"),
                                                ),
                                        ),
                                )
                                .child(lucide_icon(IconName::ExternalLink, 15.0, pal.text_muted)),
                        ),
                ),
        )
        .into_any_element()
}
