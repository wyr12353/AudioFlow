use super::*;

pub(super) fn render_share_card_modal(
    app: &AudioFlowApp,
    max_h: f32,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let lang = app.lang();
    let theme_opts = vec![
        (
            "sc-dark".to_string(),
            t(lang, "themeDark"),
        ),
        (
            "sc-light".to_string(),
            t(lang, "themeLight"),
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
            .text_size(px(FONT_SUB))
            .text_color(pal.text_muted)
            .child(t(lang, "shareRendering"))
            .into_any_element()
    };

    let stage_h = (max_h - 250.0).clamp(160.0, 390.0);
    let body = div()
        .px(px(20.0))
        .py(px(16.0))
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
                        .min_w(px(220.0))
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .child(
                            div()
                                .text_size(px(FONT_CAPTION))
                                .text_color(pal.text_secondary)
                                .child(t(lang, "shareSubtitleLabel")),
                        )
                        .child(animated_input(&app.share_subtitle_input, pal)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .child(
                            div()
                                .text_size(px(FONT_CAPTION))
                                .text_color(pal.text_secondary)
                                .child(t(lang, "shareCardThemeLabel")),
                        )
                        .child(theme_seg),
                ),
        )
        .child(
            div()
                .h(px(stage_h))
                .rounded(px(RADIUS_INNER))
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

pub(super) fn render_edit_device_alias(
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
        .px(px(20.0))
        .py(px(16.0))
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
                        .min_w(px(0.0))
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(RADIUS_CONTROL))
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
                .child(animated_input(&app.device_alias_input, pal).cleanable(true)),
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

pub(super) fn render_headphone_modal(
    app: &AudioFlowApp,
    editing_id: Option<String>,
    max_h: f32,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let lang = app.lang();
    let is_edit = editing_id.is_some();
    let weak = cx.entity().downgrade();

    let form_factors: [(&str, SharedString); 5] = [
        ("iem", t(lang, "hpFormIem")),
        ("overear", t(lang, "hpFormOverEar")),
        ("earbud", t(lang, "hpFormEarbud")),
        ("speaker", t(lang, "hpFormSpeaker")),
        ("other", t(lang, "hpFormOther")),
    ];
    let ff_idx = form_factors
        .iter()
        .position(|(k, _)| *k == app.hp_form_factor)
        .unwrap_or(0);
    let ff_opts: Vec<(String, SharedString)> = form_factors
        .iter()
        .map(|(k, lbl)| (format!("hp-ff-{k}"), lbl.clone()))
        .collect();
    let ff_seg = animated_pill_segmented(
        "hp-ff-seg",
        &ff_opts,
        ff_idx,
        false,
        true,
        false,
        &app.anim,
        pal,
        {
            let weak = weak.clone();
            move |idx, _window, cx| {
                let key = ["iem", "overear", "earbud", "speaker", "other"]
                    .get(idx)
                    .copied()
                    .unwrap_or("iem");
                let _ = weak.update(cx, |this, cx| {
                    this.hp_form_factor = key.to_string();
                    cx.notify();
                });
            }
        },
    );

    let gain_opts: Vec<(String, SharedString)> = vec![
        ("hp-gain-none".to_string(), t(lang, "hpRecGainNone")),
        ("hp-gain-low".to_string(), t(lang, "lowGain")),
        ("hp-gain-med".to_string(), t(lang, "mediumGain")),
        ("hp-gain-high".to_string(), t(lang, "highGain")),
    ];
    let gain_idx = match app.hp_recommended_gain {
        None => 0,
        Some(GainMode::Low) => 1,
        Some(GainMode::Medium) => 2,
        Some(GainMode::High) => 3,
    };
    let gain_seg = animated_pill_segmented(
        "hp-gain-seg",
        &gain_opts,
        gain_idx,
        false,
        true,
        false,
        &app.anim,
        pal,
        {
            let weak = weak.clone();
            move |idx, _window, cx| {
                let gm = match idx {
                    1 => Some(GainMode::Low),
                    2 => Some(GainMode::Medium),
                    3 => Some(GainMode::High),
                    _ => None,
                };
                let _ = weak.update(cx, |this, cx| {
                    this.hp_recommended_gain = gm;
                    cx.notify();
                });
            }
        },
    );

    let mut body_col = div()
        .px(px(20.0))
        .py(px(16.0))
        .flex()
        .flex_col()
        .gap(px(14.0))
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
                        .child(t(lang, "hpNameLabel")),
                )
                .child(animated_input(&app.hp_name_input, pal).cleanable(true)),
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
                        .child(t(lang, "hpFormFactorLabel")),
                )
                .child(ff_seg),
        )
        .child(
            div()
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
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(px(FONT_BODY))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child(t(lang, "hpSafeCapLabel")),
                                )
                                .child(
                                    div()
                                        .text_size(px(FONT_MICRO))
                                        .text_color(pal.text_muted)
                                        .child(t(lang, "hpSafeCapDesc")),
                                ),
                        )
                        .child(animated_toggle_switch(
                            "hp-safe-cap-toggle",
                            app.hp_safe_cap_enabled,
                            &app.anim,
                            pal,
                            {
                                let weak = weak.clone();
                                move |checked, _, cx| {
                                    let checked = *checked;
                                    let _ = weak.update(cx, |this, cx| {
                                        this.hp_safe_cap_enabled = checked;
                                        cx.notify();
                                    });
                                }
                            },
                        )),
                )
                .when(app.hp_safe_cap_enabled, |el| {
                    let weak = weak.clone();
                    el.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(div().flex_1().min_w(px(0.0)).child(interactive_slider(
                                "hp-safe-cap-slider",
                                app.hp_safe_cap_percent as f32,
                                20.0,
                                100.0,
                                1.0,
                                None,
                                pal,
                                move |v, _, cx| {
                                    let pct = v.round().clamp(20.0, 100.0) as u8;
                                    let _ = weak.update(cx, |this, cx| {
                                        this.hp_safe_cap_percent = pct;
                                        cx.notify();
                                    });
                                },
                            )))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .w(px(44.0))
                                    .text_right()
                                    .font_family(FONT_MONO)
                                    .text_size(px(FONT_CAPTION))
                                    .text_color(pal.text_primary)
                                    .child(format!("{}%", app.hp_safe_cap_percent)),
                            ),
                    )
                }),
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
                        .child(t(lang, "hpRecGainLabel")),
                )
                .child(gain_seg),
        );

    if is_edit && app.draft_hw.is_some() {
        let row_hover = pal.subtle_hover_bg();
        body_col = body_col.child(
            div()
                .id("hp-capture-peq-row")
                .cursor_pointer()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(RADIUS_MINI))
                .hover(move |s| s.bg(row_hover))
                .flex()
                .items_center()
                .gap(px(8.0))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.hp_capture_current_peq = !this.hp_capture_current_peq;
                    cx.notify();
                }))
                .child(check_box("hp-capture-peq-chk", app.hp_capture_current_peq, pal))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(FONT_CAPTION))
                        .text_color(pal.text_secondary)
                        .child(t(lang, "hpCapturePeqLabel")),
                ),
        );
    }

    let body_scroll = div()
        .max_h(px((max_h - 140.0).clamp(180.0, 460.0)))
        .overflow_y_smooth_scrollbar()
        .id("hp-modal-scroll")
        .scrollbar_compact()
        .scrollbar_inset_y(px(4.0))
        .scrollbar_right(px(2.0))
        .child(body_col)
        .into_any_element();

    let edit_id_save = editing_id;
    let footer = div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(
            action_btn("hp-modal-cancel", t(lang, "cancel"), false, pal).on_click(cx.listener(
                |this, _, _, cx| {
                    this.close_modal(cx);
                },
            )),
        )
        .child(
            action_btn_opts("hp-modal-save", t(lang, "save"), true, app.profile_io_busy, pal)
                .when(!app.profile_io_busy, |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        this.save_headphone_preset(edit_id_save.clone(), cx);
                    }))
                }),
        )
        .into_any_element();

    modal_shell(
        if is_edit {
            t(lang, "hpModalEditTitle")
        } else {
            t(lang, "hpModalNewTitle")
        },
        IconName::Headphones,
        false,
        520.0,
        max_h,
        false,
        app,
        pal,
        body_scroll,
        footer,
        cx,
    )
}

pub(super) fn render_device_photo_picker(
    app: &AudioFlowApp,
    max_h: f32,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let lang = app.lang();
    let active_dev = app.active_device().cloned();
    let target_key = active_dev
        .as_ref()
        .map(audioflow_core::device_images::stable_device_image_key);
    let device_label = active_dev
        .as_ref()
        .map(|dev| app.device_display_name(dev));
    let active_image_id = target_key
        .as_ref()
        .and_then(|key| app.effective_image_id_for_device_key(key))
        .map(str::to_string);
    let is_default_active = active_image_id.is_none();
    let upload_busy = app.data_operation_busy;

    let body_content: AnyElement = if let Some(target_key_val) = target_key.clone() {
        let mut gallery = div().flex().flex_wrap().items_center().gap(px(12.0));

        gallery = gallery.child(
            image_library_default_tile(
                "photo-picker-default",
                156.0,
                94.0,
                is_default_active,
                t(lang, "themeImageDefault"),
                pal,
            )
            .on_click({
                let key = target_key_val.clone();
                cx.listener(move |this, _, _, cx| {
                    this.set_device_library_image(key.clone(), None, cx);
                })
            }),
        );

        for (idx, item) in app.theme_images.iter().enumerate() {
            let Some(img_path) = app.theme_image_paths.get(&item.id).cloned() else {
                continue;
            };
            let is_active = active_image_id.as_deref() == Some(item.id.as_str());
            let sel_id = item.id.clone();

            gallery = gallery.child(
                image_library_photo_tile(
                    SharedString::from(format!("photo-picker-img-{idx}")),
                    156.0,
                    94.0,
                    img_path,
                    item.name.clone(),
                    is_active,
                    pal,
                )
                .on_click({
                    let key = target_key_val.clone();
                    cx.listener(move |this, _, _, cx| {
                        this.set_device_library_image(key.clone(), Some(sel_id.clone()), cx);
                    })
                }),
            );
        }

        if app.theme_images.is_empty() {
            let upload_key = target_key_val;
            let tile_hover_bg = pal.bg_elevated_hover;
            let active_ring = pal.accent;
            gallery = gallery.child(
                div()
                    .id("photo-picker-empty-upload")
                    .w(px(156.0))
                    .h(px(94.0))
                    .rounded(px(RADIUS_INNER))
                    .bg(pal.bg_elevated)
                    .border_1()
                    .border_dashed()
                    .border_color(pal.border_strong)
                    .when(upload_busy, |el| el.opacity(0.55).cursor_default())
                    .when(!upload_busy, |el| {
                        el.cursor_pointer()
                            .hover(move |st| st.bg(tile_hover_bg).border_color(active_ring))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.upload_custom_device_image_for(upload_key.clone(), cx);
                            }))
                    })
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0))
                    .child(lucide_icon(IconName::Upload, 18.0, pal.accent))
                    .child(
                        div()
                            .text_size(px(FONT_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(t(lang, "devicePhotoUploadLocal")),
                    ),
            );
        }

        gallery.into_any_element()
    } else {
        div()
            .py(px(24.0))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(FONT_SUB))
            .text_color(pal.text_muted)
            .child(t(lang, "noDevices"))
            .into_any_element()
    };

    let body_col = div()
        .px(px(20.0))
        .py(px(16.0))
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .when_some(device_label, |el, name| {
                    el.child(
                        div()
                            .w_full()
                            .min_w(px(0.0))
                            .text_size(px(FONT_SUB))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .truncate()
                            .child(name),
                    )
                })
                .child(
                    div()
                        .text_size(px(FONT_CAPTION))
                        .line_height(px(crate::theme::LINE_CAPTION))
                        .text_color(pal.text_secondary)
                        .child(t(lang, "devicePhotoPickerDesc")),
                ),
        )
        .child(body_content);

    let body_scroll = div()
        .max_h(px((max_h - 140.0).clamp(180.0, 440.0)))
        .overflow_y_smooth_scrollbar()
        .id("device-photo-picker-scroll")
        .scrollbar_compact()
        .scrollbar_inset_y(px(4.0))
        .scrollbar_right(px(2.0))
        .child(body_col)
        .into_any_element();

    let upload_key = target_key;
    let can_upload = upload_key.is_some() && !upload_busy;
    let footer = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(
            action_btn_with_icon_opts(
                "photo-picker-upload-local",
                IconName::Upload,
                t(lang, "devicePhotoUploadLocal"),
                true,
                !can_upload,
                pal,
            )
            .when(can_upload, |el| {
                el.on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(key) = upload_key.clone() {
                        this.upload_custom_device_image_for(key, cx);
                    }
                }))
            }),
        )
        .child(
            action_btn("photo-picker-close", t(lang, "close"), false, pal).on_click(cx.listener(
                |this, _, _, cx| {
                    this.close_modal(cx);
                },
            )),
        )
        .into_any_element();

    modal_shell(
        t(lang, "devicePhotoUpload"),
        IconName::Image,
        false,
        560.0,
        max_h,
        true,
        app,
        pal,
        body_scroll,
        footer,
        cx,
    )
}

