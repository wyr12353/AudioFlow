use super::*;

pub(super) fn render_test_tone_panel(
    app: &AudioFlowApp,
    lang: &str,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> Option<Div> {
    let test_tone_panel =
        if app.test_tone_open {
            let playing = app.test_tone.is_playing();
            let entity_tf = cx.entity().downgrade();
            let entity_tl = cx.entity().downgrade();
            let freq_norm = freq_to_norm_x(app.test_tone_freq as f64) as f32;

            Some(
                div()
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(pal.bg_recessed)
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
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                if this.test_tone.is_playing() {
                                                    this.test_tone.stop();
                                                } else if let Err(e) = this.test_tone.start(
                                                    this.test_tone_mode,
                                                    this.test_tone_freq,
                                                    this.test_tone_level_db,
                                                ) {
                                                    this.notify(e, true, cx);
                                                }
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .child(
                                        segmented_container(pal)
                                            .child(
                                                segmented_option(
                                                    "tm-sine",
                                                    t(lang, "testToneModeSine"),
                                                    app.test_tone_mode == TestToneMode::Sine,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.test_tone_mode = TestToneMode::Sine;
                                                    this.test_tone.set_mode(TestToneMode::Sine);
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                segmented_option(
                                                    "tm-pink",
                                                    t(lang, "testToneModePink"),
                                                    app.test_tone_mode == TestToneMode::Pink,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.test_tone_mode = TestToneMode::Pink;
                                                    this.test_tone.set_mode(TestToneMode::Pink);
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                segmented_option(
                                                    "tm-l",
                                                    t(lang, "testToneModeLeft"),
                                                    app.test_tone_mode == TestToneMode::Left,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.test_tone_mode = TestToneMode::Left;
                                                    this.test_tone.set_mode(TestToneMode::Left);
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                segmented_option(
                                                    "tm-r",
                                                    t(lang, "testToneModeRight"),
                                                    app.test_tone_mode == TestToneMode::Right,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.test_tone_mode = TestToneMode::Right;
                                                    this.test_tone.set_mode(TestToneMode::Right);
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                segmented_option(
                                                    "tm-ph",
                                                    t(lang, "testToneModePhase"),
                                                    app.test_tone_mode == TestToneMode::Phase,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.test_tone_mode = TestToneMode::Phase;
                                                    this.test_tone.set_mode(TestToneMode::Phase);
                                                    cx.notify();
                                                })),
                                            ),
                                    ),
                            )
                            .when(app.test_tone_mode == TestToneMode::Sine, |el| {
                                el.child(
                                    action_btn(
                                        "tone-cut-here",
                                        t(lang, "testToneNotchBtn"),
                                        false,
                                        pal,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.create_cut_band_at_sweep_freq(cx);
                                        },
                                    )),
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
                                                .w(px(64.0))
                                                .text_xs()
                                                .text_color(pal.text_secondary)
                                                .child(format!(
                                                    "{} Hz",
                                                    app.test_tone_freq.round() as u32
                                                )),
                                        )
                                        .child(div().flex_1().child(interactive_slider(
                                            "tone-freq-slider",
                                            freq_norm,
                                            0.0,
                                            1.0,
                                            0.002,
                                            None,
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
                                    .w(px(280.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(pal.text_muted)
                                            .child(t(lang, "testToneVolume")),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(pal.text_secondary)
                                            .child(format!("{:.0} dBFS", app.test_tone_level_db)),
                                    )
                                    .child(div().flex_1().child(interactive_slider(
                                        "tone-lvl-slider",
                                        app.test_tone_level_db,
                                        -48.0,
                                        -6.0,
                                        1.0,
                                        None,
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
                            .text_size(px(12.0))
                            .text_color(pal.text_muted)
                            .child(t(lang, "testToneSafetyHint")),
                    ),
            )
        } else {
            None
        };
    test_tone_panel
}
