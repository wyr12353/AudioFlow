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
use crate::theme::{
    AppPalette, FONT_CAPTION, FONT_MONO, FONT_SECTION, LINE_SECTION, SPACE_8,
};
use crate::views::widgets::{action_btn, lucide_icon};

const HELPER_WINDOW_WIDTH: f32 = 460.0;
const HELPER_WINDOW_HEIGHT: f32 = 280.0;

pub struct HelperArgs {
    installer: PathBuf,
    relaunch_exe: PathBuf,
    version: String,
    parent_pid: u32,
    expected_sha256: String,
    ready_path: PathBuf,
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
        .filter(|version| !version.trim().is_empty())?;
    let parent_pid = args
        .get(5)?
        .to_string_lossy()
        .trim()
        .parse::<u32>()
        .ok()?;
    let expected_sha256 = args.get(6)?.to_string_lossy().trim().to_ascii_lowercase();
    if expected_sha256.len() != 64
        || !expected_sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    let ready_path = PathBuf::from(args.get(7)?);
    if !installer.is_absolute() || !relaunch_exe.is_absolute() || !ready_path.is_absolute() {
        return None;
    }
    Some(HelperArgs {
        installer,
        relaunch_exe,
        version,
        parent_pid,
        expected_sha256,
        ready_path,
    })
}

/// Runs the helper application loop until the installer finishes and the new
/// app has been launched (or installation failed and the user closed the window).
pub fn run(args: HelperArgs) {
    if let Err(error) = validate_helper_args(&args) {
        audioflow_core::logger::record("ERROR", "update-helper", &error);
        return;
    }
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
            let close_requested = Arc::new(AtomicBool::new(false));
            let close_requested_for_close = Arc::clone(&close_requested);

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
                            if allow_close_for_close.load(Ordering::Acquire) {
                                true
                            } else {
                                close_requested_for_close.store(true, Ordering::Release);
                                false
                            }
                        });
                        cx.new(|cx| {
                            UpdateHelperView::new(
                                args_for_view,
                                settings_for_view,
                                allow_close_for_view,
                                close_requested,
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

fn validate_helper_args(args: &HelperArgs) -> Result<(), String> {
    let staging = std::fs::canonicalize(updater::update_staging_dir())
        .map_err(|error| format!("Invalid update staging directory: {error}"))?;
    let installer = std::fs::canonicalize(&args.installer)
        .map_err(|error| format!("Invalid installer path: {error}"))?;
    if !installer.starts_with(&staging) {
        return Err("Installer path is outside AudioFlow's update staging directory".to_string());
    }
    let relaunch_name = args
        .relaunch_exe
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if !relaunch_name.eq_ignore_ascii_case("audioflow.exe") {
        return Err("Relaunch path does not reference AudioFlow.exe".to_string());
    }
    let ready_parent = args
        .ready_path
        .parent()
        .and_then(|parent| std::fs::canonicalize(parent).ok());
    if ready_parent.as_deref() != Some(staging.as_path()) {
        return Err("Helper ready marker is outside the update staging directory".to_string());
    }
    Ok(())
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
    started_at: Instant,
    rx: Option<mpsc::Receiver<(u64, Result<(), String>)>>,
    allow_close: Arc<AtomicBool>,
    close_requested: Arc<AtomicBool>,
    cancel_install: Arc<AtomicBool>,
    run_generation: u64,
    cancelling: bool,
    relaunch_scheduled: bool,
    ticker_started: bool,
}

impl UpdateHelperView {
    fn new(
        args: HelperArgs,
        settings: AppSettings,
        allow_close: Arc<AtomicBool>,
        close_requested: Arc<AtomicBool>,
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
            started_at: Instant::now(),
            rx: None,
            allow_close,
            close_requested,
            cancel_install: Arc::new(AtomicBool::new(false)),
            run_generation: 0,
            cancelling: false,
            relaunch_scheduled: false,
            ticker_started: false,
        };
        if let Err(error) = std::fs::write(&view.args.ready_path, b"ready") {
            view.status = HelperStatus::Failed(format!(
                "Failed to signal the main application: {error}"
            ));
            view.spawn_ticker(cx);
        } else {
            view.start_install(cx);
        }
        view
    }

    fn start_install(&mut self, cx: &mut Context<Self>) {
        if self.rx.is_some() {
            return;
        }
        let installer = self.args.installer.clone();
        let expected_sha256 = self.args.expected_sha256.clone();
        let parent_pid = self.args.parent_pid;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel_install = Arc::clone(&cancel);
        self.run_generation = self.run_generation.wrapping_add(1);
        let generation = self.run_generation;
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.status = HelperStatus::Installing;
        self.cancelling = false;
        self.started_at = Instant::now();
        self.relaunch_scheduled = false;
        self.allow_close.store(false, Ordering::Release);
        std::thread::spawn(move || {
            // Wait for the main process to exit so the installed exe is no
            // longer locked, then leave a short grace period for handle cleanup.
            let deadline = Instant::now() + Duration::from_secs(8);
            let mut parent_exited = false;
            loop {
                if cancel.load(Ordering::Acquire) {
                    let _ = tx.send((
                        generation,
                        Err(updater::UPDATE_INSTALL_CANCELED.to_string()),
                    ));
                    return;
                }
                if updater::wait_for_process_exit(parent_pid, Duration::from_millis(100)) {
                    parent_exited = true;
                    break;
                }
                if Instant::now() >= deadline {
                    break;
                }
            }
            if !parent_exited {
                let _ = tx.send((
                    generation,
                    Err(
                        "AudioFlow did not exit within 8 seconds. Close it and retry."
                            .to_string(),
                    ),
                ));
                return;
            }
            for _ in 0..2 {
                if cancel.load(Ordering::Acquire) {
                    let _ = tx.send((
                        generation,
                        Err(updater::UPDATE_INSTALL_CANCELED.to_string()),
                    ));
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let result = updater::run_update_installer_silent(
                &installer,
                &expected_sha256,
                &cancel,
                Duration::from_secs(10 * 60),
            );
            let _ = tx.send((generation, result));
        });
        cx.notify();
        self.spawn_ticker(cx);
    }

    fn spawn_ticker(&mut self, cx: &mut Context<Self>) {
        if self.ticker_started {
            return;
        }
        self.ticker_started = true;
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
                Ok((generation, result)) if generation == self.run_generation => match result {
                    Ok(()) => outcome = Outcome::Success,
                    Err(message) if message == updater::UPDATE_INSTALL_CANCELED => {
                        outcome = Outcome::Failure(t(self.lang.as_str(), "updateHelperCanceled"));
                    }
                    Err(message) => outcome = Outcome::Failure(message),
                },
                Ok(_) => {}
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
                self.cancelling = false;
                if !self.relaunch_scheduled {
                    self.relaunch_scheduled = true;
                    let relaunch = self.args.relaunch_exe.clone();
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(950))
                            .await;
                        let result = updater::launch_updated_app(&relaunch);
                        let _ = this.update(cx, |this, cx| {
                            this.finish_relaunch(result, cx);
                        });
                    })
                    .detach();
                }
                cx.notify();
            }
            Outcome::Failure(message) => {
                self.rx = None;
                self.status = HelperStatus::Failed(message);
                self.cancelling = false;
                cx.notify();
            }
        }
        if matches!(self.status, HelperStatus::Installing) {
            cx.notify();
        } else if self.close_requested.swap(false, Ordering::AcqRel) {
            self.close_and_relaunch(cx);
        }
        true
    }

    fn finish_relaunch(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        match result {
            Ok(()) => {
                self.allow_close.store(true, Ordering::Release);
                cx.quit();
            }
            Err(error) => {
                self.relaunch_scheduled = false;
                self.status = HelperStatus::Failed(format!(
                    "{}: {error}",
                    t(self.lang.as_str(), "updateHelperRelaunchFailed")
                ));
                cx.notify();
            }
        }
    }

    fn close_and_relaunch(&mut self, cx: &mut Context<Self>) {
        let result = if matches!(self.status, HelperStatus::Done) {
            updater::launch_updated_app(&self.args.relaunch_exe)
        } else {
            updater::launch_installed_app(&self.args.relaunch_exe)
        };
        self.finish_relaunch(result, cx);
    }

    fn cancel_current_install(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.status, HelperStatus::Installing) || self.cancelling {
            return;
        }
        self.cancelling = true;
        self.cancel_install.store(true, Ordering::Release);
        cx.notify();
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
                t(
                    lang,
                    if self.cancelling {
                        "updateHelperCanceling"
                    } else {
                        "updateHelperStatus"
                    },
                ),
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
                    .px(px(SPACE_8))
                    .when_some(icon, |el, icon_el| el.child(icon_el))
                    .child(
                        div()
                            .text_size(px(FONT_SECTION))
                            .line_height(px(LINE_SECTION))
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
                                .relative()
                                .w_full()
                                .max_w(px(360.0))
                                .h(px(8.0))
                                .rounded(px(999.0))
                                .bg(pal.bg_elevated)
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .rounded(px(999.0))
                                        .bg(bar_color)
                                        .when(matches!(self.status, HelperStatus::Done), |bar| {
                                            bar.w_full()
                                        })
                                        .when(
                                            matches!(self.status, HelperStatus::Installing),
                                            |bar| {
                                                let phase = (self.started_at.elapsed()
                                                    .as_secs_f32()
                                                    % 1.8)
                                                    / 1.8;
                                                bar.absolute()
                                                    .top_0()
                                                    .w(relative(0.34))
                                                    .left(relative(phase * 0.66))
                                            },
                                        ),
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
                                    .when(matches!(self.status, HelperStatus::Installing), |el| {
                                        el.child(
                                            div()
                                                .font_family(FONT_MONO)
                                                .text_size(px(FONT_CAPTION))
                                                .text_color(pal.text_secondary)
                                                .child(format!(
                                                    "{:.0}s",
                                                    self.started_at.elapsed().as_secs_f32()
                                                )),
                                        )
                                    }),
                            )
                        })
                        .when(matches!(self.status, HelperStatus::Installing), |el| {
                            el.child(
                                action_btn(
                                    "helper-cancel",
                                    t(
                                        lang,
                                        if self.cancelling {
                                            "updateHelperCanceling"
                                        } else {
                                            "updateHelperCancelBtn"
                                        },
                                    ),
                                    false,
                                    &pal,
                                )
                                .when(!self.cancelling, |button| {
                                    button.on_click(cx.listener(|this, _, _, cx| {
                                        this.cancel_current_install(cx);
                                    }))
                                })
                                .when(self.cancelling, |button| button.opacity(0.42)),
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
    fn parse_args_extracts_complete_helper_arguments() {
        let hash = "a".repeat(64);
        let args = parse_args(&os_args(&[
            "AudioFlow.exe",
            "--update-helper",
            r"C:\Temp\setup.exe",
            r"C:\Apps\AudioFlow\audioflow.exe",
            "0.6.6",
            "1234",
            &hash,
            r"C:\Temp\AudioFlow\updates\ready.marker",
        ]))
        .expect("helper args");
        assert_eq!(args.installer, PathBuf::from(r"C:\Temp\setup.exe"));
        assert_eq!(
            args.relaunch_exe,
            PathBuf::from(r"C:\Apps\AudioFlow\audioflow.exe")
        );
        assert_eq!(args.version, "0.6.6");
        assert_eq!(args.parent_pid, 1234);
        assert_eq!(args.expected_sha256, hash);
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
        .is_none());
        assert!(parse_args(&os_args(&[
            "AudioFlow.exe",
            "--update-helper",
            r"C:\Temp\setup.exe",
            r"C:\Apps\AudioFlow\audioflow.exe",
            "0.6.6",
            "1234",
            "not-a-sha256",
            r"C:\Temp\ready.marker",
        ]))
        .is_none());
    }
}
