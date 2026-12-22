use crate::smooth_scroll::SmoothScrollableElement;
use audioflow_core::model::{DacWorkMode, FilterType};
use audioflow_core::storage;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::anim::SpringPreset;
use crate::app::{ActiveModal, AudioFlowApp, AutoEqImportTab, AutoEqModalMode};
use crate::i18n::t;
use crate::platform::file_dialog;
use crate::theme::{
    AppPalette, FONT_CAPTION, FONT_MONO, FONT_SECTION, FONT_SUB, LINE_SECTION, RADIUS_CARD,
    SPACE_3, SPACE_4, SPACE_5,
};
use crate::views::widgets::{
    action_btn, animated_pill_segmented, check_box, danger_btn, format_audio_format,
    format_dac_filter_short, format_gain_mode, frosted_surface_box, lucide_icon, pill,
    segmented_container, segmented_option,
};

fn modal_frame(
    width: f32,
    max_h: Option<f32>,
    app: &AudioFlowApp,
    pal: &AppPalette,
    card_inner: Div,
    dismissible: bool,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let p = app.modal_progress.clamp(0.0, 1.0);
    let slide_y = (1.0 - p) * 10.0;
    let card = frosted_surface_box(pal, RADIUS_CARD, pal.modal_bg, pal.border_strong)
        .id("modal-card")
        .w(px(width))
        .max_w_full()
        .when_some(max_h, |el, mh| el.max_h(px(mh)))
        .mt(px(slide_y))
        .when(p < 0.999, |el| el.opacity(p))
        .flex()
        .flex_col()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(card_inner);

    deferred(
        div()
            .id("modal-backdrop")
            .absolute()
            .inset_0()
            .bg(pal.modal_backdrop.opacity(p))
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.0))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if dismissible && !this.modal_closing {
                        this.close_modal(cx);
                    }
                }),
            )
            .on_scroll(|_, _, cx| {
                cx.stop_propagation();
            })
            .child(card)
            .when(app.modal_closing, |el| {
                el.child(div().absolute().inset_0().occlude().on_mouse_down(
                    MouseButton::Left,
                    |_, _, cx| {
                        cx.stop_propagation();
                    },
                ))
            }),
    )
    .with_priority(10)
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn modal_shell(
    title: impl Into<SharedString>,
    icon: IconName,
    danger_icon: bool,
    width: f32,
    max_h: f32,
    split_footer: bool,
    app: &AudioFlowApp,
    pal: &AppPalette,
    body: AnyElement,
    footer: AnyElement,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let header_bg: Hsla = if pal.dark {
        rgba(0x0f121a52).into()
    } else {
        rgba(0xf8fafc75).into()
    };
    let (icon_bg, icon_fg) = if danger_icon {
        (pal.danger_soft, pal.danger)
    } else {
        (pal.accent_soft, pal.accent)
    };

    let card_inner = div()
        .relative()
        .flex_1()
        .min_h(px(0.0))
        .flex()
        .flex_col()
        .child(
            div()
                .px(px(20.0))
                .py(px(16.0))
                .rounded_t(px(RADIUS_CARD - 1.0))
                .bg(header_bg)
                .border_b_1()
                .border_color(pal.border_subtle)
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .w(px(30.0))
                                .h(px(30.0))
                                .rounded(px(10.0))
                                .bg(icon_bg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(lucide_icon(icon, 15.0, icon_fg)),
                        )
                        .child(
                            div()
                                .text_size(px(FONT_SECTION))
                                .line_height(px(LINE_SECTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(title.into()),
                        ),
                )
                .child(
                    div()
                        .id("modal-close-x")
                        .cursor_pointer()
                        .w(px(32.0))
                        .h(px(32.0))
                        .rounded(px(8.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover({
                            let h = pal.bg_elevated;
                            move |s| s.bg(h)
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.close_modal(cx);
                        }))
                        .child(lucide_icon(IconName::X, 15.0, pal.text_secondary)),
                ),
        )
        .child(div().flex_1().min_h(px(0.0)).overflow_hidden().child(body))
        .child(
            div()
                .px(px(20.0))
                .py(px(14.0))
                .bg(header_bg)
                .border_t_1()
                .border_color(pal.border_subtle)
                .flex()
                .items_center()
                .when(split_footer, |el| el.justify_between())
                .when(!split_footer, |el| el.justify_end())
                .gap(px(10.0))
                .child(footer),
        );

    modal_frame(width, Some(max_h), app, pal, card_inner, true, cx)
}

/// Compact, single-surface confirmation dialog without heavy header/footer divider bands.
#[allow(clippy::too_many_arguments)]
fn confirm_modal_shell(
    title: impl Into<SharedString>,
    message: impl Into<SharedString>,
    icon: IconName,
    danger_icon: bool,
    cancel_id: &'static str,
    confirm_id: &'static str,
    confirm_label: impl Into<SharedString>,
    app: &AudioFlowApp,
    pal: &AppPalette,
    on_confirm: impl Fn(&mut AudioFlowApp, &ClickEvent, &mut Window, &mut Context<AudioFlowApp>)
        + 'static,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let lang = app.lang();
    let (icon_bg, icon_fg) = if danger_icon {
        (pal.danger_soft, pal.danger)
    } else {
        (pal.accent_soft, pal.accent)
    };
    let confirm_btn = if danger_icon {
        danger_btn(confirm_id, confirm_label, pal)
    } else {
        action_btn(confirm_id, confirm_label, true, pal)
    };

    let card_inner = div()
        .relative()
        .px(px(SPACE_5))
        .pt(px(SPACE_4))
        .pb(px(SPACE_4))
        .flex()
        .flex_col()
        .gap(px(SPACE_3))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .w(px(28.0))
                                .h(px(28.0))
                                .rounded(px(9.0))
                                .bg(icon_bg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .flex_shrink_0()
                                .child(lucide_icon(icon, 14.5, icon_fg)),
                        )
                        .child(
                            div()
                                .text_size(px(FONT_SECTION))
                                .line_height(px(LINE_SECTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(title.into()),
                        ),
                )
                .child(
                    div()
                        .id("modal-close-x")
                        .cursor_pointer()
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(8.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .hover({
                            let h = pal.bg_elevated;
                            move |s| s.bg(h)
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.close_modal(cx);
                        }))
                        .child(lucide_icon(IconName::X, 14.5, pal.text_secondary)),
                ),
        )
        .child(
            div()
                .pl(px(38.0))
                .pr(px(4.0))
                .text_size(px(FONT_SUB))
                .text_color(pal.text_secondary)
                .child(message.into()),
        )
        .child(
            div()
                .pt(px(6.0))
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .child(
                    action_btn(cancel_id, t(lang, "cancel"), false, pal).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.close_modal(cx);
                        },
                    )),
                )
                .child(confirm_btn.on_click(cx.listener(on_confirm))),
        );

    modal_frame(388.0, None, app, pal, card_inner, true, cx)
}

#[allow(clippy::too_many_arguments)]
fn unsaved_peq_action_modal_shell(
    title: impl Into<SharedString>,
    message: impl Into<SharedString>,
    discard_id: &'static str,
    discard_label: impl Into<SharedString>,
    primary_id: &'static str,
    primary_label: impl Into<SharedString>,
    app: &AudioFlowApp,
    pal: &AppPalette,
    on_discard: impl Fn(&mut AudioFlowApp, &ClickEvent, &mut Window, &mut Context<AudioFlowApp>)
        + 'static,
    on_primary: impl Fn(&mut AudioFlowApp, &ClickEvent, &mut Window, &mut Context<AudioFlowApp>)
        + 'static,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let lang = app.lang();
    let card_inner = div()
        .relative()
        .px(px(SPACE_5))
        .pt(px(SPACE_4))
        .pb(px(SPACE_4))
        .flex()
        .flex_col()
        .gap(px(SPACE_3))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(9.0))
                        .bg(pal.danger_soft)
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .child(lucide_icon(IconName::TriangleAlert, 14.5, pal.danger)),
                )
                .child(
                    div()
                        .text_size(px(FONT_SECTION))
                        .line_height(px(LINE_SECTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(title.into()),
                ),
        )
        .child(
            div()
                .pl(px(38.0))
                .pr(px(4.0))
                .text_size(px(FONT_SUB))
                .text_color(pal.text_secondary)
                .child(message.into()),
        )
        .child(
            div()
                .pt(px(6.0))
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .child(
                    action_btn("quit-cancel", t(lang, "cancel"), false, pal)
                        .on_click(cx.listener(|this, _, _, cx| this.close_modal(cx))),
                )
                .child(danger_btn(discard_id, discard_label, pal).on_click(cx.listener(on_discard)))
                .child(
                    action_btn(primary_id, primary_label, true, pal)
                        .on_click(cx.listener(on_primary)),
                ),
        );

    modal_frame(460.0, None, app, pal, card_inner, true, cx)
}

fn render_update_modal(
    app: &AudioFlowApp,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let lang = app.lang();
    let prog = app.update_progress.as_ref();
    let stage = prog.map(|p| p.stage.as_str()).unwrap_or("preparing");
    let is_error = stage == "error";
    let latest_version = app
        .latest_update
        .as_ref()
        .map(|u| u.latest_version.clone())
        .unwrap_or_default();
    let current_version = audioflow_core::APP_VERSION;

    let title = if is_error {
        t(lang, "updateModalErrorTitle")
    } else {
        t(lang, "updateModalTitle")
    };
    let status_text = match stage {
        "downloading" => t(lang, "updateModalDownloading"),
        "verifying" => t(lang, "updateModalVerifying"),
        "launching" => t(lang, "updateModalStarting"),
        "preparing" => t(lang, "updateModalPreparing"),
        _ => String::new(),
    };

    let finished_stage = matches!(stage, "verifying" | "launching");
    let percent_u8 = if finished_stage {
        100
    } else {
        prog.and_then(|p| p.percent).unwrap_or(0).min(100)
    };
    let bar_ratio = if finished_stage {
        1.0
    } else {
        (percent_u8 as f32 / 100.0).clamp(0.0, 1.0)
    };
    let downloaded = prog.map(|p| p.downloaded_bytes).unwrap_or(0);
    let total = prog.map(|p| p.total_bytes).unwrap_or(0);
    let size_text = if stage == "downloading" && total > 0 {
        format!(
            "{:.1} / {:.1} MB",
            downloaded as f64 / (1024.0 * 1024.0),
            total as f64 / (1024.0 * 1024.0)
        )
    } else {
        String::new()
    };
    let error_text = prog
        .and_then(|p| p.message.clone())
        .unwrap_or_else(|| t(lang, "aboutUpdateFailed"));

    let (icon, icon_bg, icon_fg) = if is_error {
        (IconName::TriangleAlert, pal.danger_soft, pal.danger)
    } else {
        (IconName::Download, pal.accent_soft, pal.accent)
    };
    let bar_color = if is_error {
        pal.danger
    } else if finished_stage {
        pal.ok
    } else {
        pal.accent
    };

    let mut card_inner = div()
        .relative()
        .px(px(20.0))
        .pt(px(18.0))
        .pb(px(18.0))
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
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .w(px(32.0))
                                .h(px(32.0))
                                .rounded(px(10.0))
                                .bg(icon_bg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .flex_shrink_0()
                                .child(lucide_icon(icon, 15.0, icon_fg)),
                        )
                        .child(
                            div()
                                .text_size(px(FONT_SECTION))
                                .line_height(px(LINE_SECTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(title),
                        ),
                )
                .when(is_error, |el| {
                    el.child(
                        div()
                            .id("update-modal-close-x")
                            .cursor_pointer()
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(8.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .hover({
                                let h = pal.bg_elevated;
                                move |s| s.bg(h)
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_modal(cx);
                            }))
                            .child(lucide_icon(IconName::X, 14.0, pal.text_secondary)),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    pill(
                        format!("v{current_version}"),
                        pal.bg_elevated,
                        pal.text_secondary,
                    )
                    .font_family(FONT_MONO),
                )
                .when(!latest_version.is_empty(), |el| {
                    el.child(lucide_icon(IconName::ArrowUpRight, 14.0, pal.text_muted))
                        .child(
                            pill(
                                format!("v{latest_version}"),
                                pal.accent,
                                pal.accent_contrast,
                            )
                            .font_family(FONT_MONO),
                        )
                }),
        );

    if is_error {
        card_inner = card_inner
            .child(
                div()
                    .w_full()
                    .px(px(14.0))
                    .py(px(10.0))
                    .rounded(px(12.0))
                    .bg(pal.danger_soft)
                    .text_size(px(FONT_CAPTION))
                    .line_height(px(19.0))
                    .text_color(pal.danger)
                    .child(error_text),
            )
            .child(
                div()
                    .pt(px(2.0))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .child(
                        action_btn("upd-modal-close", t(lang, "updateModalClose"), false, pal)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_modal(cx);
                            })),
                    )
                    .child(
                        action_btn("upd-modal-retry", t(lang, "updateModalRetry"), true, pal)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.download_and_install_update(cx);
                            })),
                    ),
            );
    } else {
        card_inner = card_inner
            .child(
                div()
                    .flex()
                    .items_end()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(FONT_SUB))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_primary)
                            .child(status_text),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(26.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(if finished_stage { pal.ok } else { pal.accent })
                            .child(format!("{percent_u8}%")),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .h(px(8.0))
                    .rounded(px(999.0))
                    .bg(pal.bg_canvas)
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(relative(bar_ratio.clamp(0.04, 1.0)))
                            .rounded(px(999.0))
                            .bg(bar_color),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .when(!size_text.is_empty(), |el| {
                        el.child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(FONT_CAPTION))
                                .text_color(pal.text_secondary)
                                .child(size_text),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_right()
                            .text_size(px(12.0))
                            .line_height(px(17.0))
                            .text_color(pal.text_muted)
                            .child(t(lang, "updateModalHint")),
                    ),
            );
    }

    modal_frame(460.0, None, app, pal, card_inner, is_error, cx)
}

pub fn render_active_modal(
    app: &AudioFlowApp,
    pal: &AppPalette,
    window: &mut Window,
    cx: &mut Context<AudioFlowApp>,
) -> Option<AnyElement> {
    let max_h = (f32::from(window.viewport_size().height) - 48.0).clamp(320.0, 680.0);
    let lang = app.lang();
    match &app.active_modal {
        ActiveModal::None => None,
        ActiveModal::AutoEq(mode) => Some(render_autoeq_modal(app, *mode, max_h, pal, cx)),
        ActiveModal::Profile { editing_id } => Some(render_profile_modal(
            app,
            editing_id.clone(),
            max_h,
            pal,
            cx,
        )),
        ActiveModal::ShareCard => Some(render_share_card_modal(app, max_h, pal, cx)),
        ActiveModal::ConfirmDeleteProfile { id, name } => {
            let id = id.clone();
            Some(confirm_modal_shell(
                t(lang, "confirmDeleteTitle"),
                format!("{} \"{name}\"?", t(lang, "delete")),
                IconName::TriangleAlert,
                true,
                "del-cancel",
                "del-confirm",
                t(lang, "delete"),
                app,
                pal,
                move |this, _, _, cx| this.delete_profile(id.clone(), cx),
                cx,
            ))
        }
        ActiveModal::ConfirmDeleteThemeImage { id, name } => {
            let id = id.clone();
            Some(confirm_modal_shell(
                t(lang, "confirmDeleteThemeImageTitle"),
                format!(
                    "{} \"{name}\"? {}",
                    t(lang, "delete"),
                    t(lang, "confirmDeleteThemeImageMsg")
                ),
                IconName::TriangleAlert,
                true,
                "theme-img-del-cancel",
                "theme-img-del-confirm",
                t(lang, "delete"),
                app,
                pal,
                move |this, _, _, cx| this.delete_custom_theme_image(id.clone(), cx),
                cx,
            ))
        }
        ActiveModal::ConfirmUninstallSoftEqEngine => Some(confirm_modal_shell(
            t(lang, "softEqUninstallEngineConfirmTitle"),
            t(lang, "softEqUninstallEngineConfirmMsg"),
            IconName::TriangleAlert,
            true,
            "soft-eq-engine-cancel",
            "soft-eq-engine-confirm",
            t(lang, "softEqUninstallEngineConfirmBtn"),
            app,
            pal,
            |this, _, _, cx| {
                this.close_modal(cx);
                this.perform_uninstall_soft_eq_engine(cx);
            },
            cx,
        )),
        ActiveModal::ConfirmUninstallLibusb0 { vid, pid } => {
            let (vid, pid) = (*vid, *pid);
            Some(confirm_modal_shell(
                t(lang, "libusbUninstallConfirmTitle"),
                t(lang, "libusbUninstallConfirmMsg"),
                IconName::TriangleAlert,
                true,
                "libusb-uninstall-cancel",
                "libusb-uninstall-confirm",
                t(lang, "libusbUninstallConfirmBtn"),
                app,
                pal,
                move |this, _, _, cx| {
                    this.close_modal(cx);
                    this.perform_uninstall_builtin_libusb0_driver(vid, pid, cx);
                },
                cx,
            ))
        }
        ActiveModal::ConfirmResetSettings => Some(confirm_modal_shell(
            t(lang, "confirmResetTitle"),
            t(lang, "confirmResetMsg"),
            IconName::TriangleAlert,
            true,
            "rst-cancel",
            "rst-confirm",
            t(lang, "resetSettingsBtn"),
            app,
            pal,
            |this, _, window, cx| {
                let defaults = audioflow_core::model::AppSettings::default();
                this.auto_preamp = defaults.auto_preamp_default;
                this.loudness_match = defaults.peq_loudness_match_default;
                this.rta_enabled = defaults.peq_rta_default;
                this.audio_meter.set_rta_enabled(this.rta_enabled);
                this.sidebar_collapsed = defaults.sidebar_collapsed_default;
                this.update_settings_with(|s| *s = defaults.clone(), window, cx);
                this.apply_default_target_preset();
                this.close_modal(cx);
                this.notify(t(this.lang(), "toastSettingsReset"), false, cx);
            },
            cx,
        )),
        ActiveModal::ConfirmSwitchDevice { endpoint_id } => {
            let endpoint_id = endpoint_id.clone();
            Some(confirm_modal_shell(
                t(lang, "confirmSwitchDeviceTitle"),
                t(lang, "confirmSwitchDeviceMsg"),
                IconName::TriangleAlert,
                true,
                "sw-cancel",
                "sw-confirm",
                t(lang, "discardAndSwitch"),
                app,
                pal,
                move |this, _, _, cx| {
                    this.close_modal(cx);
                    this.perform_select_device(endpoint_id.clone(), true, cx);
                },
                cx,
            ))
        }
        ActiveModal::ConfirmWriteOnlyCommit => Some(confirm_modal_shell(
            t(lang, "confirmWriteOnlyTitle"),
            t(lang, "confirmWriteOnlyMsg"),
            IconName::TriangleAlert,
            true,
            "wo-cancel",
            "wo-confirm",
            t(lang, "confirmWriteOnlyBtn"),
            app,
            pal,
            |this, _, _, cx| {
                this.close_modal(cx);
                this.commit_peq_flash_confirmed(cx);
            },
            cx,
        )),
        ActiveModal::ConfirmFactoryReset {
            endpoint_id,
            device_name,
        } => {
            let endpoint_id = endpoint_id.clone();
            let device_name = device_name.clone();
            Some(confirm_modal_shell(
                t(lang, "confirmFactoryResetTitle"),
                format!(
                    "{} {}. {}",
                    t(lang, "confirmFactoryResetMsg"),
                    device_name,
                    t(lang, "confirmFactoryResetWarning")
                ),
                IconName::TriangleAlert,
                true,
                "fr-cancel",
                "fr-confirm",
                t(lang, "factoryResetBtn"),
                app,
                pal,
                move |this, _, _, cx| {
                    this.restore_factory_settings(endpoint_id.clone(), cx);
                },
                cx,
            ))
        }
        ActiveModal::ConfirmImportBackup { path } => {
            let path = path.clone();
            Some(confirm_modal_shell(
                t(lang, "confirmImportTitle"),
                t(lang, "confirmImportMsg"),
                IconName::Download,
                false,
                "imp-cancel",
                "imp-confirm",
                t(lang, "importBackupBtn"),
                app,
                pal,
                move |this, _, window, cx| {
                    this.close_modal(cx);
                    this.import_backup_from_path(path.clone(), window, cx);
                },
                cx,
            ))
        }
        ActiveModal::ConfirmQuitUnsavedPeq => Some(unsaved_peq_action_modal_shell(
            t(lang, "confirmQuitPeqTitle"),
            t(lang, "confirmQuitPeqMsg"),
            "quit-discard",
            t(lang, "discardAndQuit"),
            "quit-save",
            t(lang, "saveAndQuit"),
            app,
            pal,
            |this, _, _, cx| {
                this.close_modal(cx);
                this.discard_peq_and_quit(cx);
            },
            |this, _, _, cx| {
                this.close_modal(cx);
                this.save_peq_and_quit(cx);
            },
            cx,
        )),
        ActiveModal::ConfirmApplyProfileWithUnsavedPeq {
            profile_id,
            device_key,
        } => {
            let profile_id = profile_id.clone();
            let device_key = device_key.clone();
            let discard_profile_id = profile_id.clone();
            let discard_device_key = device_key.clone();
            let save_profile_id = profile_id.clone();
            let save_device_key = device_key.clone();
            Some(unsaved_peq_action_modal_shell(
                t(lang, "confirmApplyProfilePeqTitle"),
                t(lang, "confirmApplyProfilePeqMsg"),
                "profile-peq-discard",
                t(lang, "discardAndApply"),
                "profile-peq-save",
                t(lang, "saveAndApply"),
                app,
                pal,
                move |this, _, _, cx| {
                    this.close_modal(cx);
                    this.discard_peq_and_apply_profile(
                        discard_profile_id.clone(),
                        discard_device_key.clone(),
                        cx,
                    );
                },
                move |this, _, _, cx| {
                    this.close_modal(cx);
                    this.save_peq_and_apply_profile(
                        save_profile_id.clone(),
                        save_device_key.clone(),
                        cx,
                    );
                },
                cx,
            ))
        }
        ActiveModal::EditDeviceAlias {
            device_key,
            original_name,
        } => Some(render_edit_device_alias(
            app,
            device_key.clone(),
            original_name.clone(),
            max_h,
            pal,
            cx,
        )),
        ActiveModal::UpdateProgress => Some(render_update_modal(app, pal, cx)),
    }
}

fn render_autoeq_modal(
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

        let body = div()
            .px(px(22.0))
            .py(px(18.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(pal.text_secondary)
                    .child(t(lang, "exportAutoEqHint")),
            )
            .child(
                div()
                    .h(px(300.0))
                    .px(px(14.0))
                    .py(px(12.0))
                    .rounded(px(12.0))
                    .bg(pal.bg_canvas)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .text_size(px(13.0))
                    .text_color(pal.text_primary)
                    .child(export_txt)
                    .overflow_y_smooth_scrollbar()
                    .id("autoeq-export-scroll")
                    .scrollbar_compact()
                    .scrollbar_inset_y(px(6.0))
                    .scrollbar_right(px(2.0)),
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
                            cx.listener(move |_this, _, _, cx| {
                                let dialog = rfd::FileDialog::new()
                                    .add_filter("AutoEQ Text", &["txt"])
                                    .set_file_name("AudioFlow-PEQ.txt");
                                let save_txt = save_txt.clone();
                                file_dialog::save_file(cx, dialog, move |this, p, cx| {
                                    match std::fs::write(&p, &save_txt) {
                                        Ok(()) => {
                                            this.close_modal(cx);
                                            this.notify(t(this.lang(), "toastExported"), false, cx);
                                        }
                                        Err(e) => {
                                            this.notify(format!("Write failed: {e}"), true, cx)
                                        }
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

    let tab_btn = |id: &'static str, icon: IconName, label: String, active: bool| {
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
            .py(px(11.0))
            .px(px(12.0))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .text_size(px(14.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .hover(move |s| if active { s } else { s.text_color(fg_hover) })
            .child(lucide_icon(icon, 14.0, fg))
            .child(label)
    };

    let tablist = div()
        .relative()
        .px(px(18.0))
        .border_b_1()
        .border_color(pal.border_subtle)
        .child(div().absolute().inset_0().px(px(18.0)).child(underline))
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
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.autoeq_tab = AutoEqImportTab::Online;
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
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.autoeq_tab = AutoEqImportTab::Paste;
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
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.autoeq_tab = AutoEqImportTab::Fit;
                        cx.notify();
                    })),
                ),
        );

    let (tab_body, footer, split_footer): (AnyElement, AnyElement, bool) = match app.autoeq_tab {
        AutoEqImportTab::Online => {
            let mut results_col = div().flex().flex_col();
            if app.autoeq_results.is_empty() {
                results_col = results_col.child(
                    div()
                        .py(px(36.0))
                        .px(px(16.0))
                        .text_center()
                        .text_size(px(14.0))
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
                                            .text_size(px(15.0))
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
                                            .text_size(px(12.0))
                                            .text_color(pal.text_muted)
                                            .child(
                                                div()
                                                    .px(px(7.0))
                                                    .py(px(2.0))
                                                    .rounded(px(999.0))
                                                    .bg(pal.bg_surface)
                                                    .border_1()
                                                    .border_color(pal.border_subtle)
                                                    .text_color(pal.text_secondary)
                                                    .child(item.form_factor.clone()),
                                            )
                                            .child(item.source.clone()),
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
                                action_btn(
                                    SharedString::from(format!("aeq-apply-{i}")),
                                    btn_label,
                                    true,
                                    pal,
                                )
                                .when(any_applying, |el| el.opacity(0.6).cursor_default())
                                .when(!any_applying, |el| {
                                    el.on_click(cx.listener(move |this, _, _, cx| {
                                        this.apply_online_autoeq(entry.clone(), cx);
                                    }))
                                })
                            }),
                    );
                }
            }

            let cache_text = match &app.autoeq_sync_info {
                Some(info) if info.count > 0 => {
                    format!("{}: {}", t(lang, "autoEqCacheCount"), info.count)
                }
                _ => t(lang, "autoEqNoCache"),
            };

            let b = div()
                .px(px(22.0))
                .py(px(18.0))
                .h(px(420.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(div().flex_1().child(Input::new(&app.autoeq_search_input)))
                        .child(
                            action_btn(
                                "aeq-sync-btn",
                                if app.autoeq_syncing {
                                    t(lang, "autoEqSyncing")
                                } else {
                                    t(lang, "autoEqSyncBtn")
                                },
                                false,
                                pal,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sync_autoeq_online(true, cx);
                            })),
                        ),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(pal.text_muted)
                        .child(cache_text),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h(px(0.0))
                        .w_full()
                        .overflow_hidden()
                        .rounded(px(12.0))
                        .bg(pal.bg_canvas)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .child(
                            results_col
                                .w_full()
                                .pr(px(10.0))
                                .overflow_y_smooth_scrollbar()
                                .id("aeq-results-scroll")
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
                .px(px(22.0))
                .py(px(18.0))
                .h(px(420.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(pal.text_secondary)
                        .child(t(lang, "importAutoEqHint")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h(px(0.0))
                        .rounded(px(12.0))
                        .border_1()
                        .border_color(pal.border_subtle)
                        .p(px(8.0))
                        .bg(pal.bg_canvas)
                        .child(gpui_kit::base::input::Textarea::new(
                            &app.autoeq_paste_input,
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
                .px(px(22.0))
                .py(px(18.0))
                .h(px(420.0))
                .overflow_y_smooth_scrollbar()
                .id("autoeq-fit-scroll")
                .scrollbar_inset_y(px(8.0))
                .scrollbar_right(px(2.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(15.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_primary)
                                .child(t(lang, "autoFitMeasuredLabel")),
                        )
                        .child(
                            action_btn("fit-pick-csv", t(lang, "autoFitLoadCsv"), false, pal)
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
                .when(!app.fit_measured_label.is_empty(), |el| {
                    el.child(
                        div()
                            .text_size(px(12.0))
                            .text_color(pal.text_muted)
                            .child(app.fit_measured_label.clone()),
                    )
                })
                .child(
                    div()
                        .h(px(96.0))
                        .rounded(px(10.0))
                        .bg(pal.bg_canvas)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .p(px(6.0))
                        .child(gpui_kit::base::input::Textarea::new(
                            &app.fit_measured_input,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(pal.text_secondary)
                                .child(t(lang, "autoFitTargetLabel")),
                        )
                        .child(
                            segmented_container(pal)
                                .child(
                                    segmented_option(
                                        "fit-t-hie",
                                        t(lang, "targetHarmanIe"),
                                        app.fit_target_preset == "harman_ie_2019",
                                        pal,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.fit_target_preset = "harman_ie_2019".into();
                                            this.fit_result = None;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    segmented_option(
                                        "fit-t-hoe",
                                        t(lang, "targetHarmanOe"),
                                        app.fit_target_preset == "harman_oe_2018",
                                        pal,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.fit_target_preset = "harman_oe_2018".into();
                                            this.fit_result = None;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    segmented_option(
                                        "fit-t-ief",
                                        t(lang, "targetIefNeutral"),
                                        app.fit_target_preset == "ief_neutral_2023",
                                        pal,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.fit_target_preset = "ief_neutral_2023".into();
                                            this.fit_result = None;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    segmented_option(
                                        "fit-t-jm1",
                                        "JM-1",
                                        app.fit_target_preset == "jm1_5128",
                                        pal,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.fit_target_preset = "jm1_5128".into();
                                            this.fit_result = None;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    segmented_option(
                                        "fit-t-5128",
                                        "5128 DF",
                                        app.fit_target_preset == "bk5128_df",
                                        pal,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.fit_target_preset = "bk5128_df".into();
                                            this.fit_result = None;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    segmented_option(
                                        "fit-t-ief25",
                                        "IEF 2025",
                                        app.fit_target_preset == "ief_pref_2025",
                                        pal,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.fit_target_preset = "ief_pref_2025".into();
                                            this.fit_result = None;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    segmented_option(
                                        "fit-t-flat",
                                        t(lang, "targetFlat"),
                                        app.fit_target_preset == "flat",
                                        pal,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.fit_target_preset = "flat".into();
                                            this.fit_result = None;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    segmented_option(
                                        "fit-t-custom",
                                        t(lang, "autoFitTargetCustom"),
                                        app.fit_target_preset == "custom",
                                        pal,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.fit_target_preset = "custom".into();
                                            this.fit_result = None;
                                            cx.notify();
                                        },
                                    )),
                                ),
                        ),
                );

            if app.fit_target_preset == "custom" {
                fit_col = fit_col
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
                                                        this.fit_target_csv = txt.clone();
                                                        this.fit_target_input.update(
                                                            cx,
                                                            |s, cx| {
                                                                s.set_value(txt, window, cx);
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
                                    .text_size(px(13.0))
                                    .text_color(pal.text_secondary)
                                    .child(if app.fit_target_label.is_empty() {
                                        t(lang, "autoFitTargetCustom")
                                    } else {
                                        app.fit_target_label.clone()
                                    }),
                            )
                            .when(!app.fit_target_csv.trim().is_empty(), |el| {
                                el.child(
                                    action_btn(
                                        "fit-save-custom-target",
                                        t(lang, "saveCustomTargetBtn"),
                                        false,
                                        pal,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.save_current_custom_target(cx);
                                        },
                                    )),
                                )
                            }),
                    )
                    .child(
                        div()
                            .h(px(76.0))
                            .rounded(px(10.0))
                            .bg(pal.bg_canvas)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .p(px(6.0))
                            .child(gpui_kit::base::input::Textarea::new(&app.fit_target_input)),
                    );
            }

            let fit_range_values = [6000u32, 8000, 10000, 16000];
            let mut fit_range = segmented_container(pal);
            for hz in fit_range_values {
                fit_range = fit_range.child(
                    segmented_option(
                        SharedString::from(format!("fit-max-{hz}")),
                        format!("{} kHz", hz / 1000),
                        app.fit_max_hz == hz,
                        pal,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.fit_max_hz = hz;
                        this.fit_result = None;
                        cx.notify();
                    })),
                );
            }
            fit_col = fit_col.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(pal.text_secondary)
                            .child(t(lang, "autoFitRangeLabel")),
                    )
                    .child(fit_range),
            );

            if let Some(res) = &app.fit_result {
                fit_col = fit_col.child(
                    div()
                        .px(px(14.0))
                        .py(px(10.0))
                        .rounded(px(12.0))
                        .bg(pal.ok_soft)
                        .border_1()
                        .border_color(pal.ok.opacity(0.4))
                        .text_size(px(13.0))
                        .text_color(pal.text_primary)
                        .child(format!(
                            "{}: {:.2} dB → {:.2} dB · Preamp {:+.1} dB ({} Bands)",
                            t(lang, "autoFitRmseSummary"),
                            res.rmse_before_db,
                            res.rmse_after_db,
                            res.recommended_preamp_db,
                            res.bands.iter().filter(|b| b.enabled).count()
                        )),
                );
            }

            let fitted_opt = app.fit_result.clone();
            let f = div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    action_btn(
                        "fit-run",
                        if app.fit_running {
                            t(lang, "autoFitRunning")
                        } else {
                            t(lang, "autoFitRunBtn")
                        },
                        false,
                        pal,
                    )
                    .when(app.fit_running, |el| el.opacity(0.6).cursor_default())
                    .when(!app.fit_running, |el| {
                        el.on_click(cx.listener(|this, _, _, cx| {
                            this.run_fr_autofit(cx);
                        }))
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
            (fit_col.into_any_element(), f, true)
        }
    };

    let body = div()
        .flex()
        .flex_col()
        .child(tablist)
        .child(tab_body)
        .into_any_element();

    modal_shell(
        t(lang, "importAutoEqTitle"),
        IconName::Download,
        false,
        560.0,
        max_h,
        split_footer,
        app,
        pal,
        body,
        footer,
        cx,
    )
}

fn render_profile_modal(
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
                preview_chips.push(format!("Vol {vp}%"));
            }
        }
        if app.profile_include_hardware {
            if let Some(hw) = &app.draft_hw {
                if let Some(gm) = hw.gain_mode {
                    preview_chips.push(format_gain_mode(gm, lang));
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
                    format!("PEQ ({active_bands} bands)")
                } else {
                    "PEQ Off".into()
                });
            }
        }
    }

    let check_row = |id: &'static str, checked: bool, label: String| {
        div()
            .id(id)
            .cursor_pointer()
            .min_h(px(36.0))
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
                    .text_size(px(15.0))
                    .text_color(pal.text_primary)
                    .child(label),
            )
    };

    let mut proc_tags = div().flex().flex_wrap().gap(px(6.0));
    for proc_name in &app.profile_processes {
        let rm = proc_name.clone();
        proc_tags = proc_tags.child(
            div()
                .id(SharedString::from(format!("rm-proc-{proc_name}")))
                .cursor_pointer()
                .h(px(26.0))
                .pl(px(10.0))
                .pr(px(6.0))
                .rounded(px(999.0))
                .bg(pal.accent_soft)
                .text_color(pal.accent)
                .text_size(px(12.0))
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

    let mut body_col = div()
        .w_full()
        .px(px(22.0))
        .py(px(18.0))
        .flex()
        .flex_col()
        .gap(px(14.0));

    let matching_profiles = app.matching_profiles_for_active();
    if !is_editing && !matching_profiles.is_empty() {
        let cur_target_label = app
            .profile_overwrite_id
            .as_deref()
            .and_then(|id| matching_profiles.iter().find(|p| p.id == id))
            .map(|p| p.name.clone())
            .unwrap_or_else(|| t(lang, "createNewOption"));
        let is_open = app.profile_overwrite_menu_open;
        let mut opt_list = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(6.0))
            .rounded(px(10.0))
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
                .rounded(px(7.0))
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
                    .rounded(px(7.0))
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
                        .text_size(px(14.0))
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
                        .rounded(px(9.0))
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
                        .text_size(px(14.0))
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
                    .text_size(px(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_secondary)
                    .child(t(lang, "profileName")),
            )
            .child(Input::new(&app.profile_name_input)),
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
                    format!("{} ({vp}%)", t(lang, "includeVolume")),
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
                    .rounded(px(12.0))
                    .bg(pal.bg_canvas)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(13.0))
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
                .rounded(px(12.0))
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
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(t(lang, "triggerProcessesLabel")),
                        )
                        .child(
                            div()
                                .id("prof-refresh-procs")
                                .cursor_pointer()
                                .p(px(4.0))
                                .rounded(px(6.0))
                                .hover({
                                    let h = pal.bg_elevated;
                                    move |s| s.bg(h)
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.refresh_running_processes(cx);
                                }))
                                .child(lucide_icon(IconName::RefreshCw, 13.0, pal.text_secondary)),
                        ),
                )
                .when(!app.profile_processes.is_empty(), |el| el.child(proc_tags))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(div().flex_1().child(Input::new(&app.profile_proc_input)))
                        .child(
                            action_btn("prof-add-proc", t(lang, "triggerProcessAdd"), false, pal)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.add_profile_process_from_input(window, cx);
                                })),
                        ),
                )
                .when(
                    app.running_processes
                        .iter()
                        .any(|exe| !app.profile_processes.contains(exe)),
                    |el| {
                        el.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(pal.text_muted)
                                .child(t(lang, "triggerProcessPickRunning")),
                        )
                    },
                )
                .child(running_row)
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
            let label = if recording {
                t(lang, "hotkeyRecordingHint")
            } else if let Some(ref b) = app.profile_hotkey {
                b.display.clone()
            } else {
                t(lang, "hotkeyUnbound")
            };
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .p(px(10.0))
                .rounded(px(10.0))
                .bg(pal.bg_recessed)
                .border_1()
                .border_color(pal.border_subtle)
                .child(
                    div()
                        .text_size(px(13.0))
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
            .max_h(px((max_h - 140.0).max(200.0)))
            .overflow_y_smooth_scrollbar()
            .id("prof-modal-scroll")
            .scrollbar_inset_y(px(8.0))
            .scrollbar_right(px(2.0))
            .into_any_element(),
        footer,
        cx,
    )
}

fn render_share_card_modal(
    app: &AudioFlowApp,
    max_h: f32,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let lang = app.lang();
    let theme_opts = vec![
        (
            "sc-dark".to_string(),
            SharedString::from(t(lang, "themeDark")),
        ),
        (
            "sc-light".to_string(),
            SharedString::from(t(lang, "themeLight")),
        ),
    ];
    let entity_sc = cx.entity().downgrade();
    let theme_seg = animated_pill_segmented(
        "share-card-theme-seg",
        &theme_opts,
        if app.share_card_dark { 0 } else { 1 },
        false,
        false,
        false,
        &app.anim,
        pal,
        move |idx, _, cx| {
            let _ = entity_sc.update(cx, |this, cx| {
                this.share_card_dark = idx == 0;
                this.refresh_share_card_preview(cx);
            });
        },
    )
    .w(px(180.0));

    let fade = app.anim.enter_progress("share-card-fade").clamp(0.0, 1.0);
    let paint_contained_card = |img_data: std::sync::Arc<RenderImage>| {
        canvas(
            |bounds, _, _| bounds,
            move |bounds, _, window, _| {
                let sz = img_data.size(0);
                let iw = sz.width.0.max(1) as f32;
                let ih = sz.height.0.max(1) as f32;
                let bw = f32::from(bounds.size.width).max(1.0);
                let bh = f32::from(bounds.size.height).max(1.0);
                let scale = (bw / iw).min(bh / ih);
                let dw = iw * scale;
                let dh = ih * scale;
                let dx = f32::from(bounds.origin.x) + (bw - dw) * 0.5;
                let dy = f32::from(bounds.origin.y) + (bh - dh) * 0.5;
                let dst = Bounds::new(point(px(dx), px(dy)), size(px(dw), px(dh)));
                let _ = window.paint_image(
                    dst,
                    dst,
                    Corners::all(px(10.0)),
                    img_data.clone(),
                    0,
                    false,
                );
            },
        )
        .size_full()
    };

    let stage_child: AnyElement = if let Some(cur_img) = app.share_preview_img.clone() {
        let prev_img = if fade < 0.999 {
            app.share_prev_preview_img.clone()
        } else {
            None
        };
        div()
            .relative()
            .size_full()
            .p(px(14.0))
            .when_some(prev_img, |el, prev| {
                el.child(
                    div()
                        .absolute()
                        .inset(px(14.0))
                        .opacity(1.0 - fade * 0.25)
                        .child(paint_contained_card(prev)),
                )
            })
            .child(
                div()
                    .relative()
                    .size_full()
                    .opacity(fade)
                    .child(paint_contained_card(cur_img)),
            )
            .into_any_element()
    } else {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(14.0))
            .text_color(pal.text_muted)
            .child(t(lang, "shareRendering"))
            .into_any_element()
    };

    let body = div()
        .px(px(22.0))
        .py(px(18.0))
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_end()
                .gap(px(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(240.0))
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(pal.text_secondary)
                                .child(t(lang, "shareSubtitleLabel")),
                        )
                        .child(Input::new(&app.share_subtitle_input)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(pal.text_secondary)
                                .child(t(lang, "shareCardThemeLabel")),
                        )
                        .child(theme_seg),
                ),
        )
        .child(
            div()
                .h(px(390.0))
                .rounded(px(12.0))
                .bg(pal.bg_canvas)
                .border_1()
                .border_color(pal.border_subtle)
                .overflow_hidden()
                .child(stage_child),
        )
        .into_any_element();

    let footer = div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(
            action_btn("sc-cancel", t(lang, "close"), false, pal).on_click(cx.listener(
                |this, _, _, cx| {
                    this.close_modal(cx);
                },
            )),
        )
        .child({
            let copy_busy = app.share_copying || app.share_rendering;
            action_btn(
                "sc-copy",
                if app.share_copying {
                    t(lang, "shareRendering")
                } else {
                    t(lang, "shareCopyImgBtn")
                },
                false,
                pal,
            )
            .when(copy_busy, |el| el.opacity(0.6).cursor_default())
            .when(!copy_busy, |el| {
                el.on_click(cx.listener(|this, _, _, cx| {
                    this.copy_share_card_png(cx);
                }))
            })
        })
        .child({
            let save_busy = app.share_card_saving || app.share_rendering;
            action_btn(
                "sc-save",
                if app.share_card_saving {
                    t(lang, "shareRendering")
                } else {
                    t(lang, "shareSavePngBtn")
                },
                true,
                pal,
            )
            .when(save_busy, |el| el.opacity(0.6).cursor_default())
            .when(!save_busy, |el| {
                el.on_click(cx.listener(|this, _, _, cx| {
                    this.save_share_card_png(cx);
                }))
            })
        })
        .into_any_element();

    modal_shell(
        t(lang, "shareModalTitle"),
        IconName::ImageDown,
        false,
        780.0,
        max_h,
        false,
        app,
        pal,
        body,
        footer,
        cx,
    )
}

fn render_edit_device_alias(
    app: &AudioFlowApp,
    device_key: String,
    original_name: String,
    max_h: f32,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let lang = app.lang();
    let has_alias = app.settings.device_aliases.contains_key(&device_key);
    let dk_save = device_key.clone();
    let dk_clear = device_key;
    let body = div()
        .px(px(22.0))
        .py(px(18.0))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(FONT_CAPTION))
                        .text_color(pal.text_muted)
                        .child(t(lang, "deviceOriginalNameLabel")),
                )
                .child(
                    div()
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(9.0))
                        .bg(pal.bg_canvas)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .text_size(px(FONT_SUB))
                        .text_color(pal.text_secondary)
                        .truncate()
                        .child(original_name),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(FONT_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(t(lang, "deviceAliasInputLabel")),
                )
                .child(Input::new(&app.device_alias_input).cleanable(true)),
        )
        .into_any_element();

    let footer = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .child(div().when(has_alias, |el| {
            el.child(
                action_btn("alias-reset", t(lang, "deviceAliasClearBtn"), false, pal).on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.device_alias_input
                            .update(cx, |s, cx| s.set_value("", window, cx));
                        this.save_device_alias(dk_clear.clone(), window, cx);
                    }),
                ),
            )
        }))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    action_btn("alias-cancel", t(lang, "cancel"), false, pal).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.close_modal(cx);
                        }),
                    ),
                )
                .child(
                    action_btn("alias-save", t(lang, "save"), true, pal).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.save_device_alias(dk_save.clone(), window, cx);
                        },
                    )),
                ),
        )
        .into_any_element();

    modal_shell(
        t(lang, "deviceAliasModalTitle"),
        IconName::Pencil,
        false,
        440.0,
        max_h,
        true,
        app,
        pal,
        body,
        footer,
        cx,
    )
}
