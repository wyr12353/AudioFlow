use super::*;
use crate::theme::{FONT_CAPTION, FONT_MICRO, RADIUS_INNER};

pub(super) fn render_test_tone_panel(
    app: &AudioFlowApp,
    peq_locked: bool,
    lang: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> Option<Div> {
    if !app.test_tone_open {
        return None;
    }
    let playing = app.test_tone.is_playing();
    let entity_tf = cx.entity().downgrade();
    let entity_tl = cx.entity().downgrade();
    let freq_norm = freq_to_norm_x(app.test_tone_freq as f64) as f32;

    let mut mode_seg = segmented_container(pal);
    for (id, key, mode) in [
        ("tm-sine", "testToneModeSine", TestToneMode::Sine),
        ("tm-pink", "testToneModePink", TestToneMode::Pink),
        ("tm-l", "testToneModeLeft", TestToneMode::Left),
        ("tm-r", "testToneModeRight", TestToneMode::Right),
        ("tm-ph", "testToneModePhase", TestToneMode::Phase),
    ] {
        mode_seg = mode_seg.child(
            segmented_option(id, t(lang, key), app.test_tone_mode == mode, pal).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.test_tone_mode = mode;
                    this.test_tone.set_mode(mode);
                    cx.notify();
                }),
            ),
        );
    }

    Some(
        div()
            .px(px(SPACE_4))
            .py(px(11.0))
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
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                action_btn(
                                    "tone-play-stop",
                                    if playing {
                                        format!("■ {}", t(lang, "testToneStop"))
                                    } else {
                                        format!("▶ {}", t(lang, "testTonePlay"))
                                    },
                                    playing,
                                    pal,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        if this.test_tone.is_playing() {
                                            this.test_tone.stop();
                                        } else {
                                            let output_id = this
                                                .active_device()
                                                .map(|device| device.endpoint_id.clone());
                                            this.test_tone.set_output_device(output_id);
                                            if let Err(e) = this.test_tone.start(
                                                this.test_tone_mode,
                                                this.test_tone_freq,
                                                this.test_tone_level_db,
                                            ) {
                                                this.notify(e, true, cx);
                                            }
                                        }
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(mode_seg),
                    )
                    .when(app.test_tone_mode == TestToneMode::Sine, |el| {
                        el.child(
                            action_btn("tone-cut-here", t(lang, "testToneNotchBtn"), false, pal)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.create_cut_band_at_sweep_freq(cx);
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(16.0))
                    .when(app.test_tone_mode == TestToneMode::Sine, |el| {
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .flex_1()
                                .min_w(px(240.0))
                                .child(
                                    div()
                                        .w(px(68.0))
                                        .flex_shrink_0()
                                        .text_right()
                                        .font_family(FONT_MONO)
                                        .text_size(px(FONT_CAPTION))
                                        .text_color(pal.text_secondary)
                                        .child(format!("{} Hz", app.test_tone_freq.round() as u32)),
                                )
                                .child(div().flex_1().child(interactive_slider_opts(
                                    "tone-freq-slider",
                                    freq_norm,
                                    0.0,
                                    1.0,
                                    0.002,
                                    None,
                                    false,
                                    peq_locked,
                                    pal,
                                    move |nx, _, cx| {
                                        let hz = norm_x_to_freq(nx as f64) as f32;
                                        let _ = entity_tf.update(cx, |this, cx| {
                                            this.test_tone_freq = hz;
                                            this.test_tone.set_frequency(hz);
                                            cx.notify();
                                        });
                                    },
                                ))),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .flex_1()
                            .min_w(px(220.0))
                            .max_w(px(320.0))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(FONT_CAPTION))
                                    .text_color(pal.text_muted)
                                    .whitespace_nowrap()
                                    .child(t(lang, "testToneVolume")),
                            )
                            .child(
                                div()
                                    .w(px(64.0))
                                    .flex_shrink_0()
                                    .text_right()
                                    .font_family(FONT_MONO)
                                    .text_size(px(FONT_CAPTION))
                                    .text_color(pal.text_secondary)
                                    .child(format!("{:.0} dBFS", app.test_tone_level_db)),
                            )
                            .child(div().flex_1().child(interactive_slider_opts(
                                "tone-lvl-slider",
                                app.test_tone_level_db,
                                -48.0,
                                -6.0,
                                1.0,
                                None,
                                false,
                                peq_locked,
                                pal,
                                move |db, _, cx| {
                                    let _ = entity_tl.update(cx, |this, cx| {
                                        this.test_tone_level_db = db;
                                        this.test_tone.set_level_db(db);
                                        cx.notify();
                                    });
                                },
                            ))),
                    ),
            )
            .child(
                div()
                    .text_size(px(FONT_MICRO))
                    .text_color(pal.text_muted)
                    .child(t(lang, "testToneSafetyHint")),
            ),
    )
}
