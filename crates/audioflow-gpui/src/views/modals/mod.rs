mod autoeq;
mod device_and_share;
mod inspector;
mod profile;

use autoeq::render_autoeq_modal;
use device_and_share::{
    render_device_photo_picker, render_edit_device_alias, render_headphone_modal,
    render_share_card_modal,
};
use inspector::{render_device_inspector_modal, render_hardware_verify_modal};
use profile::render_profile_modal;

use crate::smooth_scroll::SmoothScrollableElement;
use audioflow_core::diagnostics::{
    self, VerifyCheckStatus,
};
use audioflow_core::model::{DacWorkMode, FilterType, GainMode};
use audioflow_core::storage;
use gpui_kit::assets::IconName;
use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::anim::SpringPreset;
use crate::app::{ActiveModal, AudioFlowApp, AutoEqImportTab, AutoEqModalMode};
use crate::i18n::t;
use crate::platform::file_dialog;
use crate::theme::{
    AppPalette, FONT_BODY, FONT_CAPTION, FONT_MICRO, FONT_MONO, FONT_SECTION, FONT_SUB,
    LINE_SECTION, RADIUS_CARD, RADIUS_CONTROL, RADIUS_INNER, RADIUS_MINI, RADIUS_PILL, SPACE_3,
    SPACE_4, SPACE_5,
};
use crate::views::widgets::{
    action_btn, action_btn_opts, action_btn_with_icon_opts, animated_pill_segmented,
    animated_toggle_switch, check_box, danger_btn, format_audio_format, format_dac_filter_short,
    format_gain_mode, frosted_surface_box, icon_btn, image_library_default_tile,
    image_library_photo_tile, interactive_slider, lucide_icon, pill, segmented_container,
    segmented_option,
};

pub(super) fn modal_frame(
    width: f32,
    max_h: Option<f32>,
    app: &AudioFlowApp,
    pal: &AppPalette,
    card_inner: Div,
    dismissible: bool,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let p = app.modal_progress.clamp(0.0, 1.0);
    let compact_pad = max_h.is_some_and(|mh| mh < 560.0);
    let card = frosted_surface_box(pal, RADIUS_CARD, pal.modal_bg, pal.border_strong)
        .id("modal-card")
        .w(px(width))
        .max_w_full()
        .when_some(max_h, |el, mh| el.max_h(px(mh)))
        .when(p < 0.999, |el| el.opacity(p))
        .flex()
        .flex_col()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_mouse_down(MouseButton::Right, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(card_inner);

    deferred(
        div()
            .id("modal-backdrop")
            .absolute()
            .inset_0()
            .track_focus(&app.modal_focus)
            .tab_index(crate::app::MODAL_TAB_GROUP)
            .tab_stop(false)
            .tab_group()
            .bg(pal.modal_backdrop.opacity(p))
            .flex()
            .items_center()
            .justify_center()
            .p(px(if compact_pad { 14.0 } else { 24.0 }))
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
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_mouse_down(MouseButton::Right, |_, _, cx| {
                            cx.stop_propagation();
                        }),
                )
            })
            .focus_trap("modal-focus-trap", &app.modal_focus),
    )
    .with_priority(10)
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn modal_shell(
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
                .px(px(SPACE_5))
                .py(px(SPACE_4))
                .rounded_t(px(RADIUS_CARD - 1.0))
                .bg(header_bg)
                .border_b_1()
                .border_color(pal.border_subtle)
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
                        .gap(px(10.0))
                        .child(
                            div()
                                .w(px(32.0))
                                .h(px(32.0))
                                .flex_shrink_0()
                                .rounded(px(RADIUS_CONTROL))
                                .bg(icon_bg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(lucide_icon(icon, 15.0, icon_fg)),
                        )
                        .child(
                            div()
                                .min_w(px(0.0))
                                .truncate()
                                .text_size(px(FONT_SECTION))
                                .line_height(px(LINE_SECTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(title.into()),
                        ),
                )
                .child(
                    icon_btn("modal-close-x", IconName::X, 15.0, pal)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.close_modal(cx);
                        })),
                ),
        )
        .child(div().flex_1().min_h(px(0.0)).overflow_hidden().child(body))
        .child(
            div()
                .px(px(20.0))
                .py(px(14.0))
                .rounded_b(px(RADIUS_CARD - 1.0))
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

/// Compact, single-surface dialog without heavy header/footer divider bands.
#[allow(clippy::too_many_arguments)]
pub(super) fn compact_dialog_shell(
    width: f32,
    title: impl Into<SharedString>,
    message: impl Into<SharedString>,
    icon: IconName,
    danger_icon: bool,
    show_close_x: bool,
    actions: Div,
    app: &AudioFlowApp,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let (icon_bg, icon_fg) = if danger_icon {
        (pal.danger_soft, pal.danger)
    } else {
        (pal.accent_soft, pal.accent)
    };

    let header_left = div()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(
            div()
                .w(px(32.0))
                .h(px(32.0))
                .rounded(px(RADIUS_CONTROL))
                .bg(icon_bg)
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .child(lucide_icon(icon, 15.0, icon_fg)),
        )
        .child(
            div()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(FONT_SECTION))
                .line_height(px(LINE_SECTION))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text_primary)
                .child(title.into()),
        );

    let header = if show_close_x {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(header_left)
            .child(
                icon_btn("modal-close-x", IconName::X, 15.0, pal).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.close_modal(cx);
                    },
                )),
            )
    } else {
        header_left
    };

    let card_inner = div()
        .relative()
        .px(px(SPACE_5))
        .pt(px(SPACE_4))
        .pb(px(SPACE_4))
        .flex()
        .flex_col()
        .gap(px(SPACE_3))
        .child(header)
        .child(
            div()
                .pl(px(42.0))
                .pr(px(4.0))
                .text_size(px(FONT_SUB))
                .text_color(pal.text_secondary)
                .child(message.into()),
        )
        .child(
            actions
                .pt(px(6.0))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(10.0)),
        );

    modal_frame(width, Some(520.0), app, pal, card_inner, true, cx)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn confirm_modal_shell(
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
    let confirm_btn = if danger_icon {
        danger_btn(confirm_id, confirm_label, pal)
    } else {
        action_btn(confirm_id, confirm_label, true, pal)
    };
    let actions = div()
        .child(
            action_btn(cancel_id, t(lang, "cancel"), false, pal).on_click(cx.listener(
                |this, _, _, cx| {
                    this.close_modal(cx);
                },
            )),
        )
        .child(confirm_btn.on_click(cx.listener(on_confirm)));

    compact_dialog_shell(388.0, title, message, icon, danger_icon, true, actions, app, pal, cx)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn unsaved_peq_action_modal_shell(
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
    let actions = div()
        .child(
            action_btn("quit-cancel", t(lang, "cancel"), false, pal)
                .on_click(cx.listener(|this, _, _, cx| this.close_modal(cx))),
        )
        .child(danger_btn(discard_id, discard_label, pal).on_click(cx.listener(on_discard)))
        .child(action_btn(primary_id, primary_label, true, pal).on_click(cx.listener(on_primary)));

    compact_dialog_shell(
        460.0,
        title,
        message,
        IconName::TriangleAlert,
        true,
        true,
        actions,
        app,
        pal,
        cx,
    )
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
        ActiveModal::ConfirmUninstallLibusb0 {
            vid,
            pid,
            container_id,
        } => {
            let (vid, pid, container_id) = (*vid, *pid, container_id.clone());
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
                    this.perform_uninstall_builtin_libusb0_driver(
                        vid,
                        pid,
                        container_id.clone(),
                        cx,
                    );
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
                this.pinned_on_top = defaults.start_always_on_top;
                if let Some(hwnd) = crate::platform::dwm::window_hwnd_raw(window) {
                    crate::platform::dwm::set_always_on_top(hwnd, false);
                }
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
                crate::i18n::t_fmt(
                    lang,
                    "confirmFactoryResetFull",
                    &[("{name}", &device_name)],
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
        ActiveModal::DevicePhotoPicker => {
            Some(render_device_photo_picker(app, max_h, pal, cx))
        }
        ActiveModal::HeadphonePreset { editing_id } => Some(render_headphone_modal(
            app,
            editing_id.clone(),
            max_h,
            pal,
            cx,
        )),
        ActiveModal::ConfirmDeleteHeadphone { id, name } => {
            let id = id.clone();
            Some(confirm_modal_shell(
                t(lang, "confirmDeleteHpTitle"),
                format!("{} \"{name}\"?", t(lang, "delete")),
                IconName::TriangleAlert,
                true,
                "hp-del-cancel",
                "hp-del-confirm",
                t(lang, "delete"),
                app,
                pal,
                move |this, _, _, cx| this.delete_headphone_preset(id.clone(), cx),
                cx,
            ))
        }
        ActiveModal::DeviceInspector => {
            Some(render_device_inspector_modal(app, max_h, pal, cx))
        }
        ActiveModal::HardwareVerify { endpoint_id } => Some(render_hardware_verify_modal(
            app,
            endpoint_id.clone(),
            max_h,
            pal,
            cx,
        )),
    }
}

