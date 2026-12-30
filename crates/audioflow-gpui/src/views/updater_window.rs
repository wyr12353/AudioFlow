//! Custom-drawn GPUI self-update installer window (`--self-update-ui`).
//!
//! Runs from a staged temporary copy (`audioflow-updater.exe`) so Inno Setup's
//! `taskkill /F /IM audioflow.exe` never terminates this window and the target
//! executable is completely unlocked while Inno Setup runs silently underneath
//! (`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use audioflow_core::model::AppSettings;
use audioflow_core::{storage, updater};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::backdrop_blur;
use crate::i18n::t;
use crate::platform::dwm;
use crate::theme::{
    AppPalette, CONTROL_HEIGHT, FONT_BODY, FONT_CAPTION, FONT_MICRO, FONT_MONO, FONT_SECTION,
    LINE_BODY, LINE_CAPTION, LINE_SECTION, RADIUS_CARD, RADIUS_INNER, RADIUS_PILL, SPACE_3,
    SPACE_4, SPACE_5,
};
use crate::views::widgets::{
    action_btn, lucide_icon, pill, update_progress_bar, update_stepper_row, UpdateStepState,
};

const UPDATER_WIN_W: f32 = 468.0;
const UPDATER_WIN_H: f32 = 316.0;

#[derive(Debug, Clone, PartialEq, Eq)]
enum InstallStage {
    WaitingParent,
    Verifying,
    Installing,
    Launching,
    Failed(String),
}

impl InstallStage {
    fn can_close(&self) -> bool {
        matches!(self, Self::Launching | Self::Failed(_))
    }

    fn is_animating(&self) -> bool {
        !matches!(self, Self::Failed(_))
    }
}

struct UpdaterWindowView {
    args: updater::SelfUpdateUiArgs,
    settings: AppSettings,
    lang: String,
    backdrop_active: bool,
    stage: InstallStage,
    started_at: Instant,
    stage_started_at: Instant,
    last_render_at: Instant,
    display_progress: f32,
    pipeline_running: bool,
    launching_fallback: bool,
    can_close_flag: Arc<AtomicBool>,
}

impl UpdaterWindowView {
    fn new(
        args: updater::SelfUpdateUiArgs,
        settings: AppSettings,
        can_close_flag: Arc<AtomicBool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::app::AudioFlowApp::sync_gpui_theme(
            &settings.theme,
            &settings.accent_color,
            window,
            cx,
        );
        let backdrop_active =
            dwm::apply_window_material(window, &settings.theme, &settings.chrome_material, cx);
        let lang = settings.language.clone();
        let now = Instant::now();
        let mut view = Self {
            args,
            settings,
            lang,
            backdrop_active,
            stage: InstallStage::WaitingParent,
            started_at: now,
            stage_started_at: now,
            last_render_at: now,
            display_progress: 0.04,
            pipeline_running: false,
            launching_fallback: false,
            can_close_flag,
        };
        view.start_install_pipeline(cx);
        view
    }

    fn palette(&self) -> AppPalette {
        AppPalette::resolve_with_accent(
            &self.settings.theme,
            &self.settings.chrome_material,
            &self.settings.accent_color,
            self.backdrop_active,
        )
    }

    fn set_stage(&mut self, next: InstallStage, cx: &mut Context<Self>) {
        self.can_close_flag.store(next.can_close(), Ordering::Release);
        self.stage = next;
        self.stage_started_at = Instant::now();
        cx.notify();
    }

    fn target_progress(&self, now: Instant) -> f32 {
        let elapsed = now
            .saturating_duration_since(self.stage_started_at)
            .as_secs_f32();
        match &self.stage {
            InstallStage::WaitingParent => (0.06 + elapsed * 0.14).clamp(0.06, 0.14),
            InstallStage::Verifying => (0.16 + elapsed * 0.20).clamp(0.16, 0.26),
            InstallStage::Installing => {
                // Smooth asymptotic climb from 26% toward 92% while Inno Setup
                // extracts and replaces files silently in the background.
                0.26 + 0.66 * (1.0 - (-elapsed / 3.8).exp())
            }
            InstallStage::Launching => 1.0,
            InstallStage::Failed(_) => self.display_progress,
        }
    }

    fn start_install_pipeline(&mut self, cx: &mut Context<Self>) {
        if self.pipeline_running || self.launching_fallback {
            return;
        }
        self.pipeline_running = true;
        self.display_progress = 0.04;
        self.set_stage(InstallStage::WaitingParent, cx);
        let args = self.args.clone();
        cx.spawn(async move |this, cx| {
            // 1. Wait for parent AudioFlow process to release its executable and mutex.
            if let Some(pid) = args.parent_pid {
                cx.background_executor()
                    .spawn(async move {
                        updater::wait_for_process_exit(pid, Duration::from_secs(8));
                    })
                    .await;
            }
            let _ = this.update(cx, |this, cx| {
                this.set_stage(InstallStage::Verifying, cx);
            });
            // 2. Verify PE structure and SHA-256 before advancing to Installing.
            let verify_path = args.installer_path.clone();
            let verify_sha = args.expected_sha256.clone();
            let verify_res = cx
                .background_executor()
                .spawn(async move {
                    updater::verify_installer_before_exec(&verify_path, &verify_sha)
                })
                .await;
            if let Err(err) = verify_res {
                let _ = this.update(cx, |this, cx| {
                    this.pipeline_running = false;
                    this.set_stage(InstallStage::Failed(err), cx);
                });
                return;
            }

            // 3. Run Inno Setup completely hidden (/VERYSILENT), which also re-verifies
            //    immediately before exec to prevent TOCTOU tampering.
            let _ = this.update(cx, |this, cx| {
                this.set_stage(InstallStage::Installing, cx);
            });
            let installer_path = args.installer_path.clone();
            let sha256 = args.expected_sha256.clone();
            let install_res = cx
                .background_executor()
                .spawn(async move {
                    updater::run_silent_inno_installer(&installer_path, &sha256)
                })
                .await;

            match install_res {
                Ok(()) => {
                    let _ = this.update(cx, |this, cx| {
                        this.display_progress = 1.0;
                        this.set_stage(InstallStage::Launching, cx);
                    });
                    // Hold the crisp 100% completion state briefly before relaunching.
                    cx.background_executor()
                        .timer(Duration::from_millis(680))
                        .await;
                    let install_dir = args.install_dir.clone();
                    let relaunch_res = cx
                        .background_executor()
                        .spawn(async move { updater::launch_installed_app(&install_dir) })
                        .await;
                    match relaunch_res {
                        Ok(()) => {
                            let installer_path = args.installer_path.clone();
                            cx.background_executor()
                                .spawn(async move {
                                    updater::cleanup_staging_after_install(&installer_path);
                                })
                                .await;
                            cx.update(|cx| cx.quit());
                        }
                        Err(err) => {
                            let _ = this.update(cx, |this, cx| {
                                this.pipeline_running = false;
                                this.set_stage(InstallStage::Failed(err), cx);
                            });
                        }
                    }
                }
                Err(err) => {
                    let _ = this.update(cx, |this, cx| {
                        this.pipeline_running = false;
                        this.set_stage(InstallStage::Failed(err), cx);
                    });
                }
            }
        })
        .detach();
    }

    fn launch_classic_fallback(&mut self, cx: &mut Context<Self>) {
        if self.pipeline_running || self.launching_fallback {
            return;
        }
        self.launching_fallback = true;
        let installer_path = self.args.installer_path.clone();
        let sha256 = self.args.expected_sha256.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { updater::launch_update_installer(&installer_path, &sha256) })
                .await;
            match res {
                Ok(()) => {
                    cx.update(|cx| cx.quit());
                }
                Err(err) => {
                    let _ = this.update(cx, |this, cx| {
                        this.launching_fallback = false;
                        this.set_stage(InstallStage::Failed(err), cx);
                    });
                }
            }
        })
        .detach();
    }
}

impl Render for UpdaterWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = self.palette();
        let lang = self.lang.as_str();
        let reduce_motion = cx.reduce_motion();
        let now = Instant::now();

        let dt = now
            .saturating_duration_since(self.last_render_at)
            .as_secs_f32()
            .clamp(0.0, 0.05);
        self.last_render_at = now;
        let target = self.target_progress(now);
        if reduce_motion {
            self.display_progress = target;
        } else {
            let alpha = 1.0 - (-dt * 9.0).exp();
            self.display_progress += (target - self.display_progress) * alpha;
            if (target - self.display_progress).abs() < 0.002 {
                self.display_progress = target;
            }
        }
        let shimmer_phase = if self.stage.is_animating() && !reduce_motion {
            (now.saturating_duration_since(self.started_at).as_secs_f32() / 1.35).rem_euclid(1.0)
        } else {
            0.0
        };

        let is_failed = matches!(self.stage, InstallStage::Failed(_));
        let is_done = matches!(self.stage, InstallStage::Launching);
        let pct_int = (self.display_progress * 100.0).round().clamp(0.0, 100.0) as u8;

        let (header_title, header_color) = if is_failed {
            (t(lang, "updaterWinTitleFailed"), pal.danger)
        } else if is_done {
            (t(lang, "updaterWinTitleDone"), pal.ok)
        } else {
            (t(lang, "updaterWinTitle"), pal.text_primary)
        };

        let (stage_icon, stage_bg, stage_fg, stage_label, stage_sub) = match &self.stage {
            InstallStage::WaitingParent => (
                IconName::Clock,
                pal.accent_soft,
                pal.accent,
                t(lang, "updaterStageClosing"),
                t(lang, "updaterStageClosingDesc"),
            ),
            InstallStage::Verifying => (
                IconName::ShieldCheck,
                pal.accent_soft,
                pal.accent,
                t(lang, "updateModalVerifying"),
                t(lang, "updateStepVerifyDesc"),
            ),
            InstallStage::Installing => (
                IconName::Download,
                pal.accent_soft,
                pal.accent,
                t(lang, "updaterStageInstalling"),
                t(lang, "updaterStageInstallingDesc"),
            ),
            InstallStage::Launching => (
                IconName::CircleCheck,
                pal.ok_soft,
                pal.ok,
                t(lang, "updaterStageRelaunching"),
                t(lang, "updaterStageRelaunchingDesc"),
            ),
            InstallStage::Failed(err) => (
                IconName::CircleAlert,
                pal.danger_soft,
                pal.danger,
                t(lang, "aboutUpdateFailed"),
                SharedString::from(err.clone()),
            ),
        };

        let steps = [
            (
                t(lang, "updateStepVerify"),
                match &self.stage {
                    InstallStage::WaitingParent | InstallStage::Verifying => {
                        UpdateStepState::Active
                    }
                    InstallStage::Installing | InstallStage::Launching => UpdateStepState::Done,
                    InstallStage::Failed(_) => UpdateStepState::Done,
                },
            ),
            (
                t(lang, "updateStepInstall"),
                match &self.stage {
                    InstallStage::WaitingParent | InstallStage::Verifying => {
                        UpdateStepState::Pending
                    }
                    InstallStage::Installing => UpdateStepState::Active,
                    InstallStage::Launching => UpdateStepState::Done,
                    InstallStage::Failed(_) => UpdateStepState::Failed,
                },
            ),
            (
                t(lang, "updaterStepLaunch"),
                match &self.stage {
                    InstallStage::Launching => UpdateStepState::Active,
                    _ => UpdateStepState::Pending,
                },
            ),
        ];

        let hover_bg: Hsla = if pal.translucent {
            pal.subtle_hover_bg()
        } else {
            pal.bg_elevated
        };
        let active_bg: Hsla = if pal.translucent {
            pal.subtle_active_bg()
        } else {
            pal.bg_elevated_hover
        };
        let close_hover_bg: Hsla = rgb(0xe81123).into();
        let close_active_bg: Hsla = rgb(0xc50f1f).into();
        let close_hover_fg: Hsla = rgb(0xffffff).into();
        let can_close = self.stage.can_close();

        // Compact 36px draggable title bar matching main AudioFlow chrome
        let title_bar = div()
            .h(px(CONTROL_HEIGHT))
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .id("updater-drag-region")
                    .flex_1()
                    .h_full()
                    .pl(px(14.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .window_control_area(WindowControlArea::Drag)
                    .child(
                        div()
                            .text_size(px(FONT_MICRO))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child("AudioFlow Updater"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .h_full()
                    .flex_shrink_0()
                    .child(
                        div()
                            .id("updater-win-min")
                            .cursor_pointer()
                            .w(px(46.0))
                            .h(px(CONTROL_HEIGHT))
                            .flex()
                            .items_center()
                            .justify_center()
                            .window_control_area(WindowControlArea::Min)
                            .text_color(pal.text_primary)
                            .hover(move |s| s.bg(hover_bg))
                            .active(move |s| s.bg(active_bg))
                            .child(Icon::new(IconName::WindowMinimize).size(px(14.0))),
                    )
                    .child(
                        div()
                            .id("updater-win-close")
                            .w(px(46.0))
                            .h(px(CONTROL_HEIGHT))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(can_close, |el| {
                                el.cursor_pointer()
                                    .window_control_area(WindowControlArea::Close)
                                    .text_color(pal.text_primary)
                                    .hover(move |s| s.bg(close_hover_bg).text_color(close_hover_fg))
                                    .active(move |s| {
                                        s.bg(close_active_bg).text_color(close_hover_fg)
                                    })
                            })
                            .when(!can_close, |el| {
                                el.cursor_default()
                                    .opacity(0.32)
                                    .text_color(pal.text_muted)
                            })
                            .child(Icon::new(IconName::WindowClose).size(px(14.0))),
                    ),
            );

        let app_icon = backdrop_blur::app_icon_image(cx).map(|icon_img| {
            div()
                .w(px(48.0))
                .h(px(48.0))
                .flex_shrink_0()
                .rounded(px(RADIUS_INNER))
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
                                Corners::all(px(RADIUS_INNER)),
                                icon_img.clone(),
                                0,
                                false,
                            );
                        },
                    )
                    .size_full(),
                )
        });

        let cur_ver = if self.args.current_version.is_empty() {
            audioflow_core::APP_VERSION.to_string()
        } else {
            self.args.current_version.clone()
        };
        let target_ver = self.args.target_version.clone();

        let brand_header = div()
            .px(px(22.0))
            .pt(px(6.0))
            .pb(px(14.0))
            .flex()
            .items_center()
            .gap(px(14.0))
            .when_some(app_icon, |el, ic| el.child(ic))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(
                        div()
                            .min_w(px(0.0))
                            .truncate()
                            .text_size(px(FONT_SECTION))
                            .line_height(px(LINE_SECTION))
                            .font_weight(FontWeight::BOLD)
                            .text_color(header_color)
                            .child(header_title),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                pill(
                                    format!("v{cur_ver}"),
                                    pal.bg_elevated,
                                    pal.text_secondary,
                                )
                                .font_family(FONT_MONO)
                                .text_size(px(FONT_MICRO)),
                            )
                            .when(!target_ver.is_empty(), |row| {
                                row.child(lucide_icon(IconName::ArrowRight, 12.0, pal.text_muted))
                                    .child(
                                        pill(
                                            format!("v{target_ver}"),
                                            if is_done {
                                                pal.ok_soft
                                            } else {
                                                pal.accent_soft
                                            },
                                            if is_done { pal.ok } else { pal.accent },
                                        )
                                        .font_family(FONT_MONO)
                                        .text_size(px(FONT_MICRO)),
                                    )
                            }),
                    ),
            );

        let bar_color = if is_done { pal.ok } else { pal.accent };
        let sheen_color: Hsla = if reduce_motion {
            transparent_black()
        } else if pal.dark {
            rgba(0xffffff42).into()
        } else {
            rgba(0xffffff6b).into()
        };
        let card_bg = if pal.translucent {
            pal.glass_surface
        } else {
            pal.bg_surface
        };
        let card_border = if is_failed {
            pal.danger.opacity(0.38)
        } else if pal.translucent {
            pal.glass_border
        } else {
            pal.border_subtle
        };

        let mut progress_card = div()
            .mx(px(20.0))
            .flex_1()
            .min_h(px(0.0))
            .rounded(px(RADIUS_CARD))
            .bg(card_bg)
            .border_1()
            .border_color(card_border)
            .px(px(SPACE_5))
            .py(px(SPACE_4))
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(12.0))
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
                            .gap(px(10.0))
                            .child(
                                div()
                                    .w(px(32.0))
                                    .h(px(32.0))
                                    .flex_shrink_0()
                                    .rounded(px(RADIUS_PILL))
                                    .bg(stage_bg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_icon(stage_icon, 15.0, stage_fg)),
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
                                            .min_w(px(0.0))
                                            .truncate()
                                            .text_size(px(FONT_BODY))
                                            .line_height(px(LINE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if is_failed {
                                                pal.danger
                                            } else {
                                                pal.text_primary
                                            })
                                            .child(stage_label),
                                    )
                                    .when(!is_failed, |el| {
                                        el.child(
                                            div()
                                                .min_w(px(0.0))
                                                .truncate()
                                                .text_size(px(FONT_CAPTION))
                                                .line_height(px(LINE_CAPTION))
                                                .text_color(pal.text_secondary)
                                                .child(stage_sub.clone()),
                                        )
                                    }),
                            ),
                    )
                    .when(!is_failed, |el| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .font_family(FONT_MONO)
                                .text_size(px(FONT_SECTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(bar_color)
                                .child(format!("{pct_int}%")),
                        )
                    }),
            );

        if is_failed {
            progress_card = progress_card.child(
                div()
                    .w_full()
                    .px(px(12.0))
                    .py(px(10.0))
                    .rounded(px(RADIUS_INNER))
                    .bg(pal.bg_canvas)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .text_size(px(FONT_CAPTION))
                    .line_height(px(LINE_CAPTION))
                    .text_color(pal.text_secondary)
                    .child(stage_sub),
            );
        } else {
            progress_card = progress_card
                .child(update_progress_bar(
                    self.display_progress,
                    false,
                    shimmer_phase,
                    bar_color,
                    pal.bg_elevated,
                    sheen_color,
                ))
                .child(update_stepper_row(&steps, &pal));
        }

        let footer = if is_failed {
            div()
                .px(px(20.0))
                .py(px(14.0))
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .child(
                    action_btn("updater-close-btn", t(lang, "close"), false, &pal).on_click(
                        cx.listener(|_, _, _, cx| {
                            cx.quit();
                        }),
                    ),
                )
                .child(
                    action_btn(
                        "updater-classic-btn",
                        t(lang, "updaterClassicFallbackBtn"),
                        false,
                        &pal,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.launch_classic_fallback(cx);
                    })),
                )
                .child(
                    action_btn("updater-retry-btn", t(lang, "updateRetryBtn"), true, &pal)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.start_install_pipeline(cx);
                        })),
                )
        } else {
            div()
                .px(px(20.0))
                .py(px(12.0))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_size(px(FONT_MICRO))
                        .text_color(if is_done { pal.ok } else { pal.text_muted })
                        .child(if is_done {
                            t(lang, "updaterFooterLaunching")
                        } else {
                            t(lang, "updaterFooterHint")
                        }),
                )
        };

        if self.stage.is_animating() && (!reduce_motion || !is_done) {
            window.request_animation_frame_clean();
        }

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(if pal.translucent {
                pal.bg_chrome
            } else {
                pal.bg_canvas
            })
            .text_color(pal.text_primary)
            .child(title_bar)
            .child(brand_header)
            .child(progress_card)
            .child(footer)
    }
}

/// Entry point for the standalone custom-drawn self-update installer window.
pub fn run(args: updater::SelfUpdateUiArgs) {
    let settings = storage::load_settings();
    dwm::sync_native_menu_theme(&settings.theme);

    let can_close = Arc::new(AtomicBool::new(false));
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            let bounds =
                WindowBounds::centered(None, size(px(UPDATER_WIN_W), px(UPDATER_WIN_H)), cx);
            let options = WindowOptions {
                window_bounds: Some(bounds),
                titlebar: Some(TitlebarOptions {
                    title: Some("AudioFlow Updater".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                show: true,
                focus: true,
                is_resizable: false,
                is_minimizable: true,
                window_background: dwm::initial_background_for_material(&settings.chrome_material),
                app_id: Some("com.audioflow.updater".into()),
                ..Default::default()
            };

            let args_open = args.clone();
            let settings_open = settings.clone();
            let can_close_open = Arc::clone(&can_close);
            cx.spawn(async move |cx| {
                let _ = cx
                    .update(|cx| {
                        gpui_kit::open_window(options, cx, move |window, cx| {
                            let hwnd = dwm::window_hwnd_raw(window).unwrap_or(0);
                            dwm::apply_window_icon(hwnd);
                            let close_guard = Arc::clone(&can_close_open);
                            window.on_window_should_close(cx, move |_, cx| {
                                if close_guard.load(Ordering::Acquire) {
                                    cx.quit();
                                    true
                                } else {
                                    false
                                }
                            });
                            cx.new(|cx| {
                                UpdaterWindowView::new(
                                    args_open.clone(),
                                    settings_open.clone(),
                                    Arc::clone(&can_close_open),
                                    window,
                                    cx,
                                )
                            })
                        })
                    })
                    .await;
            })
            .detach();
        });
}
