use std::sync::{mpsc, Mutex};

use crate::model::{
    AppUpdateProgress, HardwareState, ProcessSwitchEvent, SoftEqInstallProgress, UpdateCheckResult,
};
use crate::state::lock_unpoison;

#[derive(Debug, Clone)]
pub enum CoreEvent {
    DevicesChanged,
    VolumeChanged {
        endpoint_id: String,
        volume: f32,
        muted: bool,
    },
    HardwareSynced {
        endpoint_id: String,
        hardware: HardwareState,
        full: bool,
    },
    ProcessProfileSwitched(ProcessSwitchEvent),
    UpdateAvailable(UpdateCheckResult),
    UpdateProgress(AppUpdateProgress),
    SoftEqProgress(SoftEqInstallProgress),
    TrayMenuChanged,
    HotkeysConfigChanged,
    HotkeyConflictsChanged,
    ProfileApplyRequested {
        profile_id: String,
        device_key: Option<String>,
    },
    QuitRequested,
    HudNotice {
        title: String,
        subtitle: String,
        badge: Option<String>,
        is_auto: bool,
    },
}

#[derive(Default)]
pub struct EventHub {
    subscribers: Mutex<Vec<mpsc::Sender<CoreEvent>>>,
}

impl EventHub {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn subscribe(&self) -> mpsc::Receiver<CoreEvent> {
        let (tx, rx) = mpsc::channel();
        lock_unpoison(&self.subscribers).push(tx);
        rx
    }

    pub fn emit(&self, event: CoreEvent) {
        let mut subs = lock_unpoison(&self.subscribers);
        subs.retain(|tx| tx.send(event.clone()).is_ok());
    }
}
