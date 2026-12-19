use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::time::Duration;

use gpui_kit::*;

static DIALOG_OPEN: AtomicBool = AtomicBool::new(false);

struct DialogGuard;

impl DialogGuard {
    fn acquire() -> Option<Self> {
        DIALOG_OPEN
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self)
    }
}

impl Drop for DialogGuard {
    fn drop(&mut self) {
        DIALOG_OPEN.store(false, Ordering::Release);
    }
}

/// Runs a native file picker off the GPUI thread. Native Windows dialogs pump
/// window messages while open; showing one inside a GPUI callback can re-enter
/// the entity that is still mutably borrowed by that callback.
pub fn pick_file<T, F>(cx: &mut Context<T>, dialog: rfd::FileDialog, on_pick: F)
where
    T: 'static,
    F: FnOnce(&mut T, PathBuf, &mut Context<T>) + 'static,
{
    run_dialog(cx, dialog, rfd::FileDialog::pick_file, on_pick);
}

pub fn pick_file_in_window<T, F>(
    window: &mut Window,
    cx: &mut Context<T>,
    dialog: rfd::FileDialog,
    on_pick: F,
) where
    T: 'static,
    F: FnOnce(&mut T, PathBuf, &mut Window, &mut Context<T>) + 'static,
{
    let Some(guard) = DialogGuard::acquire() else {
        return;
    };
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("audioflow-file-dialog".into())
        .spawn(move || {
            let result = dialog.pick_file();
            drop(guard);
            let _ = tx.send(result);
        })
        .ok();

    cx.spawn_in(window, async move |this, cx| {
        let result = loop {
            match rx.try_recv() {
                Ok(result) => break result,
                Err(TryRecvError::Disconnected) => break None,
                Err(TryRecvError::Empty) => {
                    cx.background_executor()
                        .timer(Duration::from_millis(25))
                        .await;
                }
            }
        };
        if let Some(path) = result {
            let _ = this.update_in(cx, |this, window, cx| on_pick(this, path, window, cx));
        }
    })
    .detach();
}

pub fn save_file<T, F>(cx: &mut Context<T>, dialog: rfd::FileDialog, on_save: F)
where
    T: 'static,
    F: FnOnce(&mut T, PathBuf, &mut Context<T>) + 'static,
{
    run_dialog(cx, dialog, rfd::FileDialog::save_file, on_save);
}

fn run_dialog<T, F>(
    cx: &mut Context<T>,
    dialog: rfd::FileDialog,
    show: fn(rfd::FileDialog) -> Option<PathBuf>,
    on_result: F,
) where
    T: 'static,
    F: FnOnce(&mut T, PathBuf, &mut Context<T>) + 'static,
{
    let Some(guard) = DialogGuard::acquire() else {
        return;
    };
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("audioflow-file-dialog".into())
        .spawn(move || {
            let result = show(dialog);
            drop(guard);
            let _ = tx.send(result);
        })
        .ok();

    cx.spawn(async move |this, cx| {
        let result = loop {
            match rx.try_recv() {
                Ok(result) => break result,
                Err(TryRecvError::Disconnected) => break None,
                Err(TryRecvError::Empty) => {
                    cx.background_executor()
                        .timer(Duration::from_millis(25))
                        .await;
                }
            }
        };
        if let Some(path) = result {
            let _ = this.update(cx, |this, cx| on_result(this, path, cx));
        }
    })
    .detach();
}
