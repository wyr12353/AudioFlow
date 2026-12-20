//! Self-drawn "installing update" window.
//!
//! After the main window downloads and verifies a new installer it stages a copy
//! of itself in the temp directory and starts it with `--update-helper`. The main
//! process exits so Inno Setup can replace the installed executable, while this
//! helper keeps a small GPUI window in the app's own visual style, runs the
//! installer with `/VERYSILENT`, and relaunches the freshly installed app.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use audioflow_core::model::AppSettings;
use audioflow_core::{storage, updater};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::app::AudioFlowApp;
use crate::backdrop_blur;
use crate::i18n::{t, t_fmt};
use crate::platform::dwm;
use crate::theme::{AppPalette, FONT_CAPTION, FONT_MONO, FONT_SECTION};
use crate::views::widgets::{action_btn, lucide_icon};

const HELPER_WINDOW_WIDTH: f32 = 460.0;
const HELPER_WINDOW_HEIGHT: f32 = 280.0;

pub struct HelperArgs {
    installer: PathBuf,
    relaunch_exe: PathBuf,
    version: String,
    /// PID of the AudioFlow process that spawned this helper; the installer
    /// must not start until that process has exited and released its files.
    parent_pid: Option<u32>,
}

/// Parses `--update-helper <installer> <relaunch_exe> <version> [parent_pid]`
/// from argv.
pub fn parse_args(args: &[OsString]) -> Option<HelperArgs> {
    if args.get(1).and_then(|arg| arg.to_str()) != Some("--update-helper") {
        return None;
    }
    let installer = PathBuf::from(args.get(2)?);
    let relaunch_exe = PathBuf::from(args.get(3)?);
    let version = args
        .get(4)
        .map(|v| v.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parent_pid = args
        .get(5)
        .and_then(|v| v.to_string_lossy().trim().parse::<u32>().ok());
    Some(HelperArgs {
        installer,
        relaunch_exe,
        version,
        parent_pid,
    })
}

/// Runs the helper application loop until the installer finishes and the new
/// app has been launched (or installation failed and the user closed the window).
pub fn run(args: HelperArgs) {
    let settings = storage::load_settings();
    let settings_for_view = settings.clone();
    let args_for_view = args;

    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);

            let allow_close = Arc::new(AtomicBool::new(false));
            let allow_close_for_close = Arc::clone(&allow_close);
            let allow_close_for_view = Arc::clone(&allow_close);

            let bounds = WindowBounds::centered(
                None,
                size(px(HELPER_WINDOW_WIDTH), px(HELPER_WINDOW_HEIGHT)),
                cx,
            );
            let options = WindowOptions {
                window_bounds: Some(bounds),
                titlebar: Some(TitlebarOptions {
                    title: Some("AudioFlow".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                show: true,
                focus: true,
                is_resizable: false,
                is_minimizable: false,
                window_background: WindowBackgroundAppearance::Opaque,
                app_id: Some("com.audioflow.desktop".into()),
                ..Default::default()
            };

            cx.spawn(async move |cx| {
                let open_task = cx.update(|cx| {
                    gpui_kit::open_window(options, cx, move |window, cx| {
                        let hwnd = dwm::window_hwnd_raw(window).unwrap_or(0);
                        dwm::apply_window_icon(hwnd);
                        window.on_window_should_close(cx, move |_window, _cx| {
                            allow_close_for_close.load(Ordering::Acquire)
                        });
                        cx.new(|cx| {
                            UpdateHelperView::new(
                                args_for_view,
                                settings_for_view,
                                allow_close_for_view,
                                window,
                                cx,
                            )
                        })
                    })
                });
                let _ = open_task.await;
            })
            .detach();
        });
}

enum HelperStatus {
    Installing,
    Done,
    Failed(String),
}

struct UpdateHelperView {
    args: HelperArgs,
    lang: String,
    pal: AppPalette,
    status: HelperStatus,
    progress: f32,
    started_at: Instant,
    rx: Option<mpsc::Receiver<Result<(), String>>>,
    allow_close: Arc<AtomicBool>,
    relaunch_scheduled: bool,
}

impl UpdateHelperView {
    fn new(
        args: HelperArgs,
        settings: AppSettings,
        allow_close: Arc<AtomicBool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let pal =
            AppPalette::resolve_with_accent(&settings.theme, "none", &settings.accent_color, false);
        let lang = settings.language.clone();
        AudioFlowApp::sync_gpui_theme(&settings.theme, &settings.accent_color, window, cx);
        let mut view = Self {
            args,
            lang,
            pal,
            status: HelperStatus::Installing,
            progress: 0.0,
            started_at: Instant::now(),
            rx: None,
            allow_close,
            relaunch_scheduled: false,
        };
        view.start_install(cx);
        view
    }

    fn start_install(&mut self, cx: &mut Context<Self>) {
        let installer = self.args.installer.clone();
        let parent_pid = self.args.parent_pid;
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.status = HelperStatus::Installing;
        self.progress = 0.0;
        self.started_at = Instant::now();
        self.relaunch_scheduled = false;
        self.allow_close.store(false, Ordering::Release);
        std::thread::spawn(move || {
            // Wait for the main process to exit so the installed exe is no
            // longer locked, then leave a short grace period for handle cleanup.
            match parent_pid {
                Some(pid) => {
                    updater::wait_for_process_exit(pid, Duration::from_secs(8));
                    std::thread::sleep(Duration::from_millis(200));
                }
                None => std::thread::sleep(Duration::from_millis(700)),
            }
            let _ = tx.send(updater::run_update_installer_silent(&installer));
        });
        cx.notify();
        self.spawn_ticker(cx);
    }

    fn spawn_ticker(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(33))
                .await;
            let keep_going = this.update(cx, |this, cx| this.tick(cx)).unwrap_or(false);
            if !keep_going {
                break;
            }
        })
        .detach();
    }

    /// Processes installer progress; returns `false` once the install has
    /// settled so the ticker stops repainting idle helper windows.
    fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        enum Outcome {
            None,
            Success,
            Failure(String),
        }
        let mut outcome = Outcome::None;
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(Ok(())) => outcome = Outcome::Success,
                Ok(Err(message)) => outcome = Outcome::Failure(message),
                Err(mpsc::TryRecvError::Disconnected) => {
                    outcome = Outcome::Failure("Installer process ended unexpectedly".to_string());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        match outcome {
            Outcome::None => {}
            Outcome::Success => {
                self.rx = None;
                self.status = HelperStatus::Done;
                self.progress = 1.0;
                self.allow_close.store(true, Ordering::Release);
                if !self.relaunch_scheduled {
                    self.relaunch_scheduled = true;
                    let relaunch = self.args.relaunch_exe.clone();
                    cx.spawn(async move |_this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(950))
                            .await;
                        let _ = updater::launch_updated_app(&relaunch);
                        cx.update(|cx| cx.quit());
                    })
                    .detach();
                }
            }
            Outcome::Failure(message) => {
                self.rx = None;
                self.status = HelperStatus::Failed(message);
                self.allow_close.store(true, Ordering::Release);
            }
        }
        if matches!(self.status, HelperStatus::Installing) {
            let elapsed = self.started_at.elapsed().as_secs_f32();
            let ramp = 1.0 - (-elapsed / 1.7).exp();
            self.progress = (0.07 + 0.86 * ramp).min(0.92);
            cx.notify();
            true
        } else {
            cx.notify();
            false
        }
    }

    fn close_and_relaunch(&mut self, cx: &mut Context<Self>) {
        if matches!(self.status, HelperStatus::Done) {
            let _ = updater::launch_updated_app(&self.args.relaunch_exe);
        } else {
            let _ = updater::launch_installed_app(&self.args.relaunch_exe);
        }
        cx.quit();
    }
}

impl Render for UpdateHelperView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal;
        let lang = self.lang.as_str();
        let version = self.args.version.clone();

        let is_failed = matches!(self.status, HelperStatus::Failed(_));
        let can_close = !matches!(self.status, HelperStatus::Installing);
        let (title, subtitle, status_line, error_message, bar_color) = match &self.status {
            HelperStatus::Installing => (
                t(lang, "updateHelperTitle"),
                t_fmt(lang, "updateHelperDesc", &[("{version}", &version)]),
                t(lang, "updateHelperStatus"),
                String::new(),
                pal.accent,
            ),
            HelperStatus::Done => (
                t(lang, "updateHelperTitle"),
                t(lang, "updateHelperFinishing"),
                String::new(),
                String::new(),
                pal.ok,
            ),
            HelperStatus::Failed(message) => (
                t(lang, "updateHelperFailedTitle"),
                String::new(),
                String::new(),
                message.clone(),
                pal.danger,
            ),
        };

        let icon = backdrop_blur::app_icon_image(cx).map(|icon_img| {
            div()
                .w(px(56.0))
                .h(px(56.0))
                .rounded(px(15.0))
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
                                Corners::all(px(15.0)),
                                icon_img.clone(),
                                0,
                                false,
                            );
                        },
                    )
                    .size_full(),
                )
        });

        let close_hover_bg: Hsla = rgb(0xe81123).into();

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(pal.bg_chrome)
            .text_color(pal.text_primary)
            .child(
                div()
                    .id("helper-titlebar")
                    .h(px(36.0))
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .bg(pal.bg_chrome)
                    .border_b_1()
                    .border_color(pal.border_subtle)
                    .child(
                        div()
                            .id("helper-drag-region")
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .pl(px(14.0))
                            .window_control_area(WindowControlArea::Drag)
                            .child(
                                div()
                                    .text_size(px(FONT_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child("AudioFlow"),
                            ),
                    )
                    .when(can_close, |el| {
                        el.child(
                            div()
                                .id("helper-close")
                                .cursor_pointer()
                                .w(px(46.0))
                                .h(px(36.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .window_control_area(WindowControlArea::Close)
                                .hover(move |s| s.bg(close_hover_bg))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.close_and_relaunch(cx);
                                }))
                                .child(lucide_icon(IconName::X, 14.0, pal.text_primary)),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .bg(pal.bg_canvas)
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(10.0))
                    .px(px(30.0))
                    .when_some(icon, |el, icon_el| el.child(icon_el))
                    .child(
                        div()
                            .text_size(px(FONT_SECTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(title),
                    )
                    .when(!subtitle.is_empty(), |el| {
                        el.child(
                            div()
                                .text_center()
                                .line_height(px(19.0))
                                .text_size(px(FONT_CAPTION))
                                .text_color(pal.text_secondary)
                                .child(subtitle),
                        )
                    })
                    .when(!is_failed, |el| {
                        el.child(
                            div()
                                .mt(px(4.0))
                                .w_full()
                                .max_w(px(360.0))
                                .h(px(8.0))
                                .rounded(px(999.0))
                                .bg(pal.bg_elevated)
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(self.progress.clamp(0.0, 1.0)))
                                        .rounded(px(999.0))
                                        .bg(bar_color),
                                ),
                        )
                        .when(!status_line.is_empty(), |el| {
                            el.child(
                                div()
                                    .w_full()
                                    .max_w(px(360.0))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(FONT_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(status_line),
                                    )
                                    .child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(px(FONT_CAPTION))
                                            .text_color(pal.text_secondary)
                                            .child(format!(
                                                "{}%",
                                                (self.progress * 100.0).round() as i32
                                            )),
                                    ),
                            )
                        })
                    })
                    .when(is_failed, |el| {
                        el.child(
                            div()
                                .mt(px(4.0))
                                .w_full()
                                .max_w(px(360.0))
                                .px(px(14.0))
                                .py(px(10.0))
                                .rounded(px(12.0))
                                .bg(pal.danger_soft)
                                .text_size(px(FONT_CAPTION))
                                .line_height(px(18.0))
                                .text_color(pal.danger)
                                .child(error_message),
                        )
                        .child(
                            div()
                                .mt(px(4.0))
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    action_btn(
                                        "helper-retry",
                                        t(lang, "updateModalRetry"),
                                        true,
                                        &pal,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.start_install(cx);
                                        },
                                    )),
                                )
                                .child(
                                    action_btn(
                                        "helper-back",
                                        t(lang, "updateHelperBack"),
                                        false,
                                        &pal,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.close_and_relaunch(cx);
                                        },
                                    )),
                                ),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::parse_args;
    use std::ffi::OsString;
    use std::path::PathBuf;

    fn os_args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn parse_args_extracts_helper_arguments_and_optional_pid() {
        let args = parse_args(&os_args(&[
            "AudioFlow.exe",
            "--update-helper",
            r"C:\Temp\setup.exe",
            r"C:\Apps\AudioFlow\audioflow.exe",
            "0.6.6",
            "1234",
        ]))
        .expect("helper args");
        assert_eq!(args.installer, PathBuf::from(r"C:\Temp\setup.exe"));
        assert_eq!(
            args.relaunch_exe,
            PathBuf::from(r"C:\Apps\AudioFlow\audioflow.exe")
        );
        assert_eq!(args.version, "0.6.6");
        assert_eq!(args.parent_pid, Some(1234));

        let without_pid = parse_args(&os_args(&[
            "AudioFlow.exe",
            "--update-helper",
            "setup.exe",
            "audioflow.exe",
        ]))
        .expect("helper args without pid");
        assert_eq!(without_pid.version, "");
        assert_eq!(without_pid.parent_pid, None);
    }

    #[test]
    fn parse_args_ignores_normal_launches_and_malformed_values() {
        assert!(parse_args(&os_args(&["AudioFlow.exe"])).is_none());
        assert!(parse_args(&os_args(&["AudioFlow.exe", "--other"])).is_none());
        assert!(parse_args(&os_args(&[
            "AudioFlow.exe",
            "--update-helper",
            "setup.exe",
            "audioflow.exe",
            "0.6.6",
            "not-a-pid",
        ]))
        .is_some_and(|args| args.parent_pid.is_none()));
    }
}
