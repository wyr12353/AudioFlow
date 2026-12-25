use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crate::events::CoreEvent;
use crate::logger;
use crate::model::{
    AudioFormat, HardwareSnapshot, ProcessSwitchEvent, SceneProfile, UnifiedDevice,
};
use crate::state::{lock_unpoison, AppState};

const POLL_INTERVAL: Duration = Duration::from_secs(2);
const FOREGROUND_POLL_INTERVAL: Duration = Duration::from_millis(650);
const MAX_TRIGGERS_PER_PROFILE: usize = 20;

/// Normalizes a user-supplied executable name or path into a lowercase `.exe` basename.
/// Examples:
/// - `"C:\\Games\\CS2\\cs2.exe"` -> `Some("cs2.exe")`
/// - `"Valorant"` -> `Some("valorant.exe")`
/// - `"  \"foo.exe\" "` -> `Some("foo.exe")`
pub fn normalize_process_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return None;
    }
    let base = trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(trimmed)
        .trim();
    if base.is_empty() || base.len() > 128 {
        return None;
    }
    if base.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        return None;
    }
    let mut lower = base.to_ascii_lowercase();
    if !lower.contains('.') {
        lower.push_str(".exe");
    }
    if lower == ".exe" {
        return None;
    }
    Some(lower)
}

/// Normalizes, deduplicates, and caps a profile's `trigger_processes` list.
pub fn sanitize_trigger_processes(list: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in list {
        if let Some(norm) = normalize_process_name(&raw) {
            if seen.insert(norm.clone()) {
                out.push(norm);
                if out.len() >= MAX_TRIGGERS_PER_PROFILE {
                    break;
                }
            }
        }
    }
    out
}

/// Pre-trigger device state saved before an automatic process switch so exiting the
/// app restores only the parameters that the triggered profile(s) actually modified.
#[derive(Debug, Clone)]
pub struct RestoreSnapshot {
    pub audio_format: Option<AudioFormat>,
    pub volume: Option<f32>,
    pub hardware: Option<HardwareSnapshot>,
    pub touched_format: bool,
    pub touched_volume: bool,
    pub touched_hardware: bool,
}

impl RestoreSnapshot {
    pub fn from_device(dev: &UnifiedDevice) -> Self {
        Self {
            audio_format: dev.current_format,
            // An unreadable volume falls back to 1.0; never restore that as if
            // it were the user's real level.
            volume: dev.volume_known.then_some(dev.volume),
            hardware: dev.hardware.as_ref().map(HardwareSnapshot::from),
            touched_format: false,
            touched_volume: false,
            touched_hardware: false,
        }
    }

    pub fn record_touched(&mut self, profile: &SceneProfile) {
        if profile.audio_format.is_some() {
            self.touched_format = true;
        }
        if profile.volume.is_some() {
            self.touched_volume = true;
        }
        if profile.hardware.is_some() {
            self.touched_hardware = true;
        }
    }

    pub fn effective_parts(
        &self,
    ) -> (Option<AudioFormat>, Option<f32>, Option<HardwareSnapshot>) {
        (
            if self.touched_format {
                self.audio_format
            } else {
                None
            },
            if self.touched_volume {
                self.volume
            } else {
                None
            },
            if self.touched_hardware {
                self.hardware.clone()
            } else {
                None
            },
        )
    }

    pub fn has_any_touched(&self) -> bool {
        (self.touched_format && self.audio_format.is_some())
            || (self.touched_volume && self.volume.is_some())
            || (self.touched_hardware && self.hardware.is_some())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManualChangeKind {
    Format,
    Volume,
    Hardware,
}

#[derive(Debug, Clone)]
struct DeviceTriggerSlot {
    active_profile_id: String,
    active_process: String,
    /// `None` if the user manually overrode the profile mid-session (or if capture failed).
    restore: Option<RestoreSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessSwitchAction {
    ApplyProfile {
        device_key: String,
        profile_id: String,
        matched_process: String,
        /// `true` when transitioning from idle -> triggered (caller should capture pre-trigger state).
        capture_restore: bool,
    },
    RestorePrevious {
        device_key: String,
        exited_process: String,
    },
}

/// Pure per-device state machine for process-triggered profile switching and restoration.
#[derive(Debug, Default)]
pub struct ProcessAutoSwitchState {
    slots: HashMap<String, DeviceTriggerSlot>,
    /// `(consecutive_failures, next_retry_at)` per device_key for restore retries.
    restore_retries: HashMap<String, (u32, Instant)>,
    /// `(consecutive_failures, next_retry_at)` per device_key for failed apply retries.
    apply_retries: HashMap<String, (u32, Instant)>,
}

const MAX_RESTORE_ATTEMPTS: u32 = 8;

impl ProcessAutoSwitchState {
    pub fn has_active_slots(&self) -> bool {
        !self.slots.is_empty()
    }

    /// Resets all active trigger tracking (e.g., when the user disables process auto-switching).
    pub fn clear(&mut self) {
        self.slots.clear();
        self.restore_retries.clear();
        self.apply_retries.clear();
    }

    pub fn apply_retry_due(&self, device_key: &str, now: Instant) -> bool {
        match self.apply_retries.get(device_key) {
            Some((fails, next_at)) if *fails > 0 => now >= *next_at,
            _ => true,
        }
    }

    pub fn record_apply_result(&mut self, device_key: &str, ok: bool, now: Instant) {
        if ok {
            self.apply_retries.remove(device_key);
            return;
        }
        let fails = self
            .apply_retries
            .get(device_key)
            .map(|(count, _)| *count)
            .unwrap_or(0)
            .saturating_add(1);
        let shift = (fails - 1).min(5);
        let backoff_ms = (2_000u64.saturating_mul(1u64 << shift)).min(60_000);
        self.apply_retries.insert(
            device_key.to_string(),
            (fails, now + std::time::Duration::from_millis(backoff_ms)),
        );
    }

    pub fn restore_retry_due(&self, device_key: &str, now: Instant) -> bool {
        match self.restore_retries.get(device_key) {
            Some((fails, next_at)) if *fails > 0 => now >= *next_at,
            _ => true,
        }
    }

    /// Records a restore outcome. Returns `true` when retries are exhausted and
    /// the caller should drop the restore slot permanently.
    pub fn record_restore_result(&mut self, device_key: &str, ok: bool, now: Instant) -> bool {
        if ok {
            self.restore_retries.remove(device_key);
            return false;
        }
        let fails = self
            .restore_retries
            .get(device_key)
            .map(|(count, _)| *count)
            .unwrap_or(0)
            + 1;
        if fails >= MAX_RESTORE_ATTEMPTS {
            self.restore_retries.remove(device_key);
            return true;
        }
        // Exponential backoff: 1s, 2s, 4s, ... capped at 60s.
        let shift = (fails - 1).min(6);
        let backoff_ms = (1_000u64.saturating_mul(1u64 << shift)).min(60_000);
        self.restore_retries.insert(
            device_key.to_string(),
            (fails, now + std::time::Duration::from_millis(backoff_ms)),
        );
        false
    }

    /// Called when the user manually applies a profile via UI/tray. Clears the pending restore
    /// snapshot so the user's explicit choice won't be overwritten when the game later exits,
    /// while keeping the active latch so the still-running game doesn't immediately override them.
    pub fn notify_manual_override(&mut self, device_key: &str) {
        if let Some(slot) = self.slots.get_mut(device_key) {
            slot.restore = None;
        }
    }

    /// Manual change of one category only invalidates that category's saved
    /// restore value; e.g. changing volume must not discard saved PEQ state.
    pub fn notify_manual_override_kind(&mut self, device_key: &str, kind: ManualChangeKind) {
        let Some(slot) = self.slots.get_mut(device_key) else {
            return;
        };
        let Some(snapshot) = slot.restore.as_mut() else {
            return;
        };
        match kind {
            ManualChangeKind::Format => snapshot.touched_format = false,
            ManualChangeKind::Volume => snapshot.touched_volume = false,
            ManualChangeKind::Hardware => snapshot.touched_hardware = false,
        }
        if !snapshot.has_any_touched() {
            slot.restore = None;
        }
    }

    /// Stores or updates the restore snapshot for a device after transitioning into a triggered profile.
    pub fn set_restore_snapshot(&mut self, device_key: &str, snapshot: RestoreSnapshot) {
        if let Some(slot) = self.slots.get_mut(device_key) {
            slot.restore = Some(snapshot);
        }
    }

    /// Records which parameter categories a newly applied trigger profile modified on this device.
    pub fn mark_touched(&mut self, device_key: &str, profile: &SceneProfile) {
        if let Some(slot) = self.slots.get_mut(device_key) {
            if let Some(ref mut snap) = slot.restore {
                snap.record_touched(profile);
            }
        }
    }

    /// Removes and returns the stored restore snapshot for a device being restored to idle.
    pub fn take_restore_slot(&mut self, device_key: &str) -> Option<RestoreSnapshot> {
        self.restore_retries.remove(device_key);
        self.slots.remove(device_key).and_then(|s| s.restore)
    }

    /// Returns a copy of the restore snapshot without removing the latch, so
    /// a failed restore can be retried on the next poll instead of losing it.
    pub fn peek_restore_slot(&self, device_key: &str) -> Option<RestoreSnapshot> {
        self.slots.get(device_key).and_then(|s| s.restore.clone())
    }

    /// Forgets a latch whose profile application failed so the next poll can
    /// retry the trigger instead of treating it as already active.
    pub fn rollback_failed_apply(&mut self, device_key: &str) {
        self.slots.remove(device_key);
    }

    /// Reconciles currently running processes against saved profiles and connected devices.
    ///
    /// Rules:
    /// - A profile matches if any of its `trigger_processes` (case-insensitive) is in `running`.
    /// - A device-specific profile (`device_key == Some(dk)`) targets `dk` if connected; a global
    ///   profile (`device_key == None`) targets `fallback_device_key` if connected.
    /// - Device-specific profiles take priority over global profiles for the same device.
    /// - Hysteresis: if the currently latched profile for a device still matches, it keeps winning
    ///   among equal-specificity profiles so overlapping apps never flap.
    /// - When a latched device no longer has any matching profile, emits `RestorePrevious`.
    pub fn reconcile(
        &mut self,
        running: &HashSet<String>,
        profiles: &[SceneProfile],
        connected_device_keys: &HashSet<String>,
        fallback_device_key: Option<&str>,
    ) -> Vec<ProcessSwitchAction> {
        self.reconcile_with_foreground(
            running,
            None,
            profiles,
            connected_device_keys,
            fallback_device_key,
        )
    }

    pub fn reconcile_with_foreground(
        &mut self,
        running: &HashSet<String>,
        foreground_proc: Option<&str>,
        profiles: &[SceneProfile],
        connected_device_keys: &HashSet<String>,
        fallback_device_key: Option<&str>,
    ) -> Vec<ProcessSwitchAction> {
        self.reconcile_with_foreground_and_dirty(
            running,
            foreground_proc,
            profiles,
            connected_device_keys,
            fallback_device_key,
            None,
        )
    }

    /// Like [`Self::reconcile_with_foreground`], but leaves `dirty_device_key`
    /// untouched so unsaved edits on one device do not block auto-switching
    /// on every other device.
    pub fn reconcile_with_foreground_and_dirty(
        &mut self,
        running: &HashSet<String>,
        foreground_proc: Option<&str>,
        profiles: &[SceneProfile],
        connected_device_keys: &HashSet<String>,
        fallback_device_key: Option<&str>,
        dirty_device_key: Option<&str>,
    ) -> Vec<ProcessSwitchAction> {
        // Drop slots for disconnected devices cleanly
        self.slots
            .retain(|dk, _| connected_device_keys.contains(dk));
        self.restore_retries
            .retain(|dk, _| connected_device_keys.contains(dk));

        // Gather best matching profile per target device_key:
        // specificity: 2 = device-specific, 1 = global
        // Earlier index in `profiles` breaks ties when `(specificity, foreground_only, is_current)` are equal.
        struct Candidate {
            specificity: u8,
            foreground_only: bool,
            is_current: bool,
            profile_id: String,
            matched_process: String,
        }

        let mut winners: HashMap<String, Candidate> = HashMap::new();

        for prof in profiles {
            if prof.trigger_processes.is_empty() {
                continue;
            }
            let Some(matched_proc) = prof
                .trigger_processes
                .iter()
                .filter_map(|p| normalize_process_name(p))
                .find(|norm| {
                    if prof.trigger_foreground_only {
                        foreground_proc == Some(norm.as_str())
                    } else {
                        running.contains(norm)
                    }
                })
            else {
                continue;
            };

            let (target_dk, specificity) = match prof.device_key.as_deref() {
                Some(dk) if connected_device_keys.contains(dk) => (dk.to_string(), 2u8),
                Some(_) => continue,
                None => match fallback_device_key {
                    Some(dk) if connected_device_keys.contains(dk) => (dk.to_string(), 1u8),
                    _ => continue,
                },
            };

            let is_current = self
                .slots
                .get(&target_dk)
                .map(|s| s.active_profile_id == prof.id)
                .unwrap_or(false);

            let key = (specificity, prof.trigger_foreground_only, is_current);
            let replace = winners.get(&target_dk).is_none_or(|existing| {
                key > (existing.specificity, existing.foreground_only, existing.is_current)
            });

            if replace {
                winners.insert(
                    target_dk,
                    Candidate {
                        specificity,
                        foreground_only: prof.trigger_foreground_only,
                        is_current,
                        profile_id: prof.id.clone(),
                        matched_process: matched_proc,
                    },
                );
            }
        }

        let mut actions = Vec::new();

        // 1. Apply newly triggered or switched profiles
        let mut winner_keys: Vec<String> = winners.keys().cloned().collect();
        winner_keys.sort();
        for dk in winner_keys {
            if dirty_device_key == Some(dk.as_str()) {
                // Wait for the user's unsaved edit on this device to settle.
                continue;
            }
            let cand = &winners[&dk];
            match self.slots.get_mut(&dk) {
                Some(slot) if slot.active_profile_id == cand.profile_id => {
                    // Already active; keep process name fresh
                    slot.active_process = cand.matched_process.clone();
                }
                Some(slot) => {
                    // Transitioning from Game A -> Game B: keep original pre-A restore snapshot!
                    slot.active_profile_id = cand.profile_id.clone();
                    slot.active_process = cand.matched_process.clone();
                    actions.push(ProcessSwitchAction::ApplyProfile {
                        device_key: dk,
                        profile_id: cand.profile_id.clone(),
                        matched_process: cand.matched_process.clone(),
                        capture_restore: false,
                    });
                }
                None => {
                    // Transitioning from idle -> triggered
                    self.slots.insert(
                        dk.clone(),
                        DeviceTriggerSlot {
                            active_profile_id: cand.profile_id.clone(),
                            active_process: cand.matched_process.clone(),
                            restore: None,
                        },
                    );
                    actions.push(ProcessSwitchAction::ApplyProfile {
                        device_key: dk,
                        profile_id: cand.profile_id.clone(),
                        matched_process: cand.matched_process.clone(),
                        capture_restore: true,
                    });
                }
            }
        }

        // 2. Detect exited triggers for devices that no longer have a winner
        let mut to_restore: Vec<(String, String)> = self
            .slots
            .iter()
            .filter(|(dk, _)| {
                !winners.contains_key(*dk) && dirty_device_key != Some(dk.as_str())
            })
            .map(|(dk, slot)| (dk.clone(), slot.active_process.clone()))
            .collect();
        to_restore.sort_by(|a, b| a.0.cmp(&b.0));

        for (dk, exited_process) in to_restore {
            actions.push(ProcessSwitchAction::RestorePrevious {
                device_key: dk,
                exited_process,
            });
        }

        actions
    }
}

/// Spawns the lightweight background process watcher thread.
/// Completely idle (zero OS process snapshots) when disabled or when no profile binds processes.
pub fn start_process_watcher(state: Arc<AppState>) {
    thread::spawn(move || {
        let mut sleep_dur = POLL_INTERVAL;
        loop {
            thread::sleep(sleep_dur);

            let enabled = lock_unpoison(&state.settings).auto_switch_by_process;
            if !enabled {
                let mut tracker = lock_unpoison(&state.process_switch);
                if tracker.has_active_slots() {
                    tracker.clear();
                }
                sleep_dur = POLL_INTERVAL;
                continue;
            }

            let (any_triggers, any_fg, any_background) = {
                let profiles = lock_unpoison(&state.profiles);
                let any_triggers = profiles.iter().any(|p| !p.trigger_processes.is_empty());
                let any_fg = profiles
                    .iter()
                    .any(|p| !p.trigger_processes.is_empty() && p.trigger_foreground_only);
                let any_background = profiles
                    .iter()
                    .any(|p| !p.trigger_processes.is_empty() && !p.trigger_foreground_only);
                (any_triggers, any_fg, any_background)
            };
            sleep_dur = if any_fg {
                FOREGROUND_POLL_INTERVAL
            } else {
                POLL_INTERVAL
            };
            let has_active = lock_unpoison(&state.process_switch).has_active_slots();
            if !any_triggers && !has_active {
                continue;
            }

            let (running, fg_proc) =
                enumerate_running_and_foreground(any_background, any_fg);
            let profiles = lock_unpoison(&state.profiles).clone();
            let (devices, selected_ep) = {
                let devs = lock_unpoison(&state.devices).clone();
                let sel = lock_unpoison(&state.selected_endpoint).clone();
                (devs, sel)
            };
            if devices.is_empty() {
                continue;
            }

            let connected_keys: HashSet<String> =
                devices.iter().map(|d| d.device_key.clone()).collect();
            let fallback_dk = selected_ep
                .as_deref()
                .and_then(|ep| devices.iter().find(|d| d.endpoint_id == ep))
                .or_else(|| devices.iter().find(|d| d.is_default))
                .or_else(|| devices.first())
                .map(|d| d.device_key.clone());

            // Only pause auto-switching for the device that actually has
            // unsaved PEQ edits; other devices keep switching normally.
            let dirty_device_key = if state
                .peq_edit_dirty
                .load(std::sync::atomic::Ordering::Acquire)
            {
                selected_ep.as_deref().and_then(|ep| {
                    devices
                        .iter()
                        .find(|device| device.endpoint_id == ep)
                        .map(|device| device.device_key.clone())
                })
            } else {
                None
            };

            let actions = lock_unpoison(&state.process_switch)
                .reconcile_with_foreground_and_dirty(
                    &running,
                    fg_proc.as_deref(),
                    &profiles,
                    &connected_keys,
                    fallback_dk.as_deref(),
                    dirty_device_key.as_deref(),
                );

        for action in actions {
            match action {
                ProcessSwitchAction::ApplyProfile {
                    device_key,
                    profile_id,
                    matched_process,
                    capture_restore,
                } => {
                    let now = Instant::now();
                    if !lock_unpoison(&state.process_switch).apply_retry_due(&device_key, now) {
                        // Roll back the tentative slot so it retries once backoff expires.
                        lock_unpoison(&state.process_switch).rollback_failed_apply(&device_key);
                        continue;
                    }
                    let Some(profile) = profiles.iter().find(|p| p.id == profile_id) else {
                        continue;
                    };

                    if capture_restore {
                        if let Some(dev) = devices.iter().find(|d| d.device_key == device_key) {
                            let snap = RestoreSnapshot::from_device(dev);
                            lock_unpoison(&state.process_switch)
                                .set_restore_snapshot(&device_key, snap);
                        }
                    }

                    match state.apply_profile_internal_with_flash(
                        &profile_id,
                        Some(&device_key),
                        false,
                    ) {
                        Ok(res) => {
                            let mut tracker = lock_unpoison(&state.process_switch);
                            tracker.record_apply_result(&device_key, true, now);
                            tracker.mark_touched(&device_key, profile);
                            drop(tracker);
                            logger::info(
                                "process_watcher",
                                &format!(
                                    "auto-switched device={} to profile='{}' (trigger={})",
                                    device_key, profile.name, matched_process
                                ),
                            );
                            state.events.emit(CoreEvent::TrayMenuChanged);
                            state.events.emit(CoreEvent::DevicesChanged);
                            state
                                .events
                                .emit(CoreEvent::ProcessProfileSwitched(ProcessSwitchEvent {
                                    device_key,
                                    endpoint_id: res.device.endpoint_id,
                                    profile_id: Some(profile.id.clone()),
                                    profile_name: Some(profile.name.clone()),
                                    process_name: matched_process,
                                    restored: false,
                                }));
                        }
                        Err(err) => {
                            let mut tracker = lock_unpoison(&state.process_switch);
                            tracker.rollback_failed_apply(&device_key);
                            tracker.record_apply_result(&device_key, false, now);
                            drop(tracker);
                            logger::record(
                                "WARN",
                                "process_watcher",
                                &format!(
                                    "failed to apply trigger profile '{}' for {}: {}",
                                    profile.name, matched_process, err
                                ),
                            );
                        }
                    }
                }
                ProcessSwitchAction::RestorePrevious {
                    device_key,
                    exited_process,
                } => {
                    if !lock_unpoison(&state.process_switch)
                        .restore_retry_due(&device_key, Instant::now())
                    {
                        continue;
                    }
                    let restore_snap =
                        lock_unpoison(&state.process_switch).peek_restore_slot(&device_key);

                    // Prefer restoring the exact pre-trigger state; if none was captured (e.g.
                    // user manually switched mid-session), respect their choice unless a device
                    // default profile fallback is needed? Wait: `restore_snap == None` means
                    // manual override OR missing device at capture time; do NOT overwrite manual
                    // choices. If `Some(snap)` and touched, restore exact pre-trigger parameters.
                    let Some(snap) = restore_snap else {
                        lock_unpoison(&state.process_switch).take_restore_slot(&device_key);
                        continue;
                    };

                    if !snap.has_any_touched() {
                        lock_unpoison(&state.process_switch).take_restore_slot(&device_key);
                        continue;
                    }

                    let (fmt, vol, hw) = snap.effective_parts();
                    match state.apply_snapshot_internal_with_flash(
                        Some(&device_key),
                        fmt,
                        vol,
                        hw,
                        false,
                    ) {
                        Ok(res) => {
                            lock_unpoison(&state.process_switch).take_restore_slot(&device_key);
                            logger::info(
                                "process_watcher",
                                &format!(
                                    "restored previous state on device={} after '{}' exited",
                                    device_key, exited_process
                                ),
                            );
                            state.events.emit(CoreEvent::TrayMenuChanged);
                            state.events.emit(CoreEvent::DevicesChanged);
                            state
                                .events
                                .emit(CoreEvent::ProcessProfileSwitched(ProcessSwitchEvent {
                                    device_key,
                                    endpoint_id: res.device.endpoint_id,
                                    profile_id: None,
                                    profile_name: None,
                                    process_name: exited_process,
                                    restored: true,
                                }));
                        }
                        Err(err) => {
                            // Fallback: try applying the device's default auto-apply profile if snapshot restore failed
                            let fallback_prof = profiles.iter().find(|p| {
                                p.auto_apply_on_connect
                                    && p.device_key.as_deref() == Some(device_key.as_str())
                            });
                            if let Some(def_prof) = fallback_prof {
                                if let Ok(res) = state.apply_profile_internal_with_flash(
                                    &def_prof.id,
                                    Some(&device_key),
                                    false,
                                ) {
                                    let mut ps = lock_unpoison(&state.process_switch);
                                    ps.record_restore_result(&device_key, true, Instant::now());
                                    ps.take_restore_slot(&device_key);
                                    drop(ps);
                                    state.events.emit(CoreEvent::TrayMenuChanged);
                                    state.events.emit(CoreEvent::DevicesChanged);
                                    state.events.emit(CoreEvent::ProcessProfileSwitched(
                                        ProcessSwitchEvent {
                                            device_key,
                                            endpoint_id: res.device.endpoint_id,
                                            profile_id: Some(def_prof.id.clone()),
                                            profile_name: Some(def_prof.name.clone()),
                                            process_name: exited_process,
                                            restored: true,
                                        },
                                    ));
                                    continue;
                                }
                            }
                            let give_up = lock_unpoison(&state.process_switch)
                                .record_restore_result(&device_key, false, Instant::now());
                            logger::record(
                                "WARN",
                                "process_watcher",
                                &format!(
                                    "failed to restore device={} after '{}' exited{}: {}",
                                    device_key,
                                    exited_process,
                                    if give_up { " (giving up after max retries)" } else { "" },
                                    err
                                ),
                            );
                            if give_up {
                                lock_unpoison(&state.process_switch)
                                    .take_restore_slot(&device_key);
                            }
                        }
                    }
                }
            }
            }
        }
    });
}

#[cfg(windows)]
fn enumerate_running_and_foreground(
    include_running: bool,
    include_foreground: bool,
) -> (HashSet<String>, Option<String>) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    use windows::core::PWSTR;

    let map = if include_running {
        enumerate_process_map()
    } else {
        HashMap::new()
    };
    let fg_proc = if include_foreground {
        unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            None
        } else {
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if let Some(name) = map.get(&pid) {
                normalize_process_name(name)
            } else if pid == 0 {
                None
            } else {
                OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
                    .ok()
                    .and_then(|handle| {
                        let mut buf = [0u16; 512];
                        let mut len = buf.len() as u32;
                        let ok = QueryFullProcessImageNameW(
                            handle,
                            PROCESS_NAME_WIN32,
                            PWSTR(buf.as_mut_ptr()),
                            &mut len,
                        )
                        .is_ok();
                        let _ = CloseHandle(handle);
                        if !ok || len == 0 {
                            return None;
                        }
                        let full = String::from_utf16_lossy(&buf[..len as usize]);
                        normalize_process_name(&full)
                    })
            }
        }
        }
    } else {
        None
    };
    let running = map.into_values().map(|s| s.to_ascii_lowercase()).collect();
    (running, fg_proc)
}

#[cfg(not(windows))]
fn enumerate_running_and_foreground(
    _include_running: bool,
    _include_foreground: bool,
) -> (HashSet<String>, Option<String>) {
    (HashSet::new(), None)
}

#[cfg(windows)]
fn enumerate_process_map() -> HashMap<u32, String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let mut map = HashMap::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return map;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                if !name.is_empty() {
                    map.insert(entry.th32ProcessID, name);
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    map
}

/// Returns deduplicated, sorted executable names for apps that currently own a visible
/// top-level desktop window — ideal for the UI "pick running app" selector without cluttering
/// the user with hundreds of background Windows services.
#[cfg(windows)]
pub fn list_visible_app_processes() -> Vec<String> {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible,
    };

    const IGNORED_SHELL_APPS: &[&str] = &[
        "audioflow.exe",
        "applicationframehost.exe",
        "explorer.exe",
        "lockapp.exe",
        "nvidia overlay.exe",
        "searchapp.exe",
        "searchhost.exe",
        "shellexperiencehost.exe",
        "startmenuexperiencehost.exe",
        "systemsettings.exe",
        "textinputhost.exe",
        "widgets.exe",
    ];

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if IsWindowVisible(hwnd).as_bool() && GetWindowTextLengthW(hwnd) > 0 {
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid != 0 {
                let pids = &mut *(lparam.0 as *mut HashSet<u32>);
                pids.insert(pid);
            }
        }
        BOOL(1)
    }

    let mut visible_pids = HashSet::<u32>::new();
    unsafe {
        let _ = EnumWindows(
            Some(enum_cb),
            LPARAM(&mut visible_pids as *mut HashSet<u32> as isize),
        );
    }

    let proc_map = enumerate_process_map();
    let mut seen_lower = HashSet::new();
    let mut names = Vec::new();
    for pid in visible_pids {
        if let Some(exe) = proc_map.get(&pid) {
            let lower = exe.to_ascii_lowercase();
            if IGNORED_SHELL_APPS.contains(&lower.as_str()) {
                continue;
            }
            if seen_lower.insert(lower) {
                names.push(exe.clone());
            }
        }
    }
    names.sort_by_key(|a| a.to_ascii_lowercase());
    names
}

#[cfg(not(windows))]
pub fn list_visible_app_processes() -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    fn make_profile(
        id: &str,
        device_key: Option<&str>,
        triggers: &[&str],
        volume: Option<f32>,
    ) -> SceneProfile {
        SceneProfile {
            id: id.into(),
            name: id.into(),
            device_key: device_key.map(str::to_string),
            auto_apply_on_connect: false,
            audio_format: None,
            hardware: None,
            volume,
            trigger_processes: triggers.iter().map(|s| (*s).to_string()).collect(),
            trigger_foreground_only: false,
            hotkey: None,
        }
    }

    #[test]
    fn normalizes_paths_quotes_and_bare_names() {
        assert_eq!(
            normalize_process_name(r#" "C:\Games\Counter-Strike\CS2.EXE" "#).as_deref(),
            Some("cs2.exe")
        );
        assert_eq!(normalize_process_name("Valorant").as_deref(), Some("valorant.exe"));
        assert_eq!(normalize_process_name("  "), None);
        assert_eq!(normalize_process_name("bad|name.exe"), None);
        assert_eq!(
            sanitize_trigger_processes(vec![
                "CS2.exe".into(),
                "cs2".into(),
                "foobar2000.exe".into()
            ]),
            vec!["cs2.exe", "foobar2000.exe"]
        );
    }

    #[test]
    fn single_game_triggers_and_restores_on_exit() {
        let mut sm = ProcessAutoSwitchState::default();
        let profiles = vec![make_profile("fps", Some("dac-1"), &["cs2.exe"], Some(0.5))];
        let connected = set(&["dac-1"]);

        // Idle
        assert!(sm
            .reconcile(&set(&["chrome.exe"]), &profiles, &connected, Some("dac-1"))
            .is_empty());

        // Game starts -> apply + capture restore
        let a1 = sm.reconcile(
            &set(&["chrome.exe", "cs2.exe"]),
            &profiles,
            &connected,
            Some("dac-1"),
        );
        assert_eq!(
            a1,
            vec![ProcessSwitchAction::ApplyProfile {
                device_key: "dac-1".into(),
                profile_id: "fps".into(),
                matched_process: "cs2.exe".into(),
                capture_restore: true,
            }]
        );

        // Next tick while game still running -> no duplicate apply
        assert!(sm
            .reconcile(&set(&["cs2.exe"]), &profiles, &connected, Some("dac-1"))
            .is_empty());

        // Game exits -> restore previous
        let a2 = sm.reconcile(&set(&["chrome.exe"]), &profiles, &connected, Some("dac-1"));
        assert_eq!(
            a2,
            vec![ProcessSwitchAction::RestorePrevious {
                device_key: "dac-1".into(),
                exited_process: "cs2.exe".into(),
            }]
        );
    }

    #[test]
    fn overlapping_games_preserve_original_restore_snapshot_and_avoid_flapping() {
        let mut sm = ProcessAutoSwitchState::default();
        let p_a = make_profile("game-a", Some("dac-1"), &["a.exe"], Some(0.4));
        let p_b = make_profile("game-b", Some("dac-1"), &["b.exe"], None);
        let profiles = vec![p_a.clone(), p_b.clone()];
        let connected = set(&["dac-1"]);

        // Launch A -> capture_restore = true
        let a1 = sm.reconcile(&set(&["a.exe"]), &profiles, &connected, Some("dac-1"));
        assert!(matches!(
            &a1[0],
            ProcessSwitchAction::ApplyProfile {
                profile_id,
                capture_restore: true,
                ..
            } if profile_id == "game-a"
        ));
        sm.set_restore_snapshot(
            "dac-1",
            RestoreSnapshot {
                audio_format: None,
                volume: Some(0.8),
                hardware: None,
                touched_format: false,
                touched_volume: false,
                touched_hardware: false,
            },
        );
        sm.mark_touched("dac-1", &p_a);

        // Launch B while A still running -> hysteresis keeps A active (no flapping)
        assert!(sm
            .reconcile(&set(&["a.exe", "b.exe"]), &profiles, &connected, Some("dac-1"))
            .is_empty());

        // A exits while B still running -> switches to B with capture_restore = false (preserves pre-A snapshot!)
        let a2 = sm.reconcile(&set(&["b.exe"]), &profiles, &connected, Some("dac-1"));
        assert_eq!(
            a2,
            vec![ProcessSwitchAction::ApplyProfile {
                device_key: "dac-1".into(),
                profile_id: "game-b".into(),
                matched_process: "b.exe".into(),
                capture_restore: false,
            }]
        );

        // B exits -> restores ORIGINAL pre-A snapshot (volume = 0.8)
        let a3 = sm.reconcile(&set(&[]), &profiles, &connected, Some("dac-1"));
        assert_eq!(
            a3,
            vec![ProcessSwitchAction::RestorePrevious {
                device_key: "dac-1".into(),
                exited_process: "b.exe".into(),
            }]
        );
        let snap = sm.take_restore_slot("dac-1").unwrap();
        assert_eq!(snap.effective_parts().1, Some(0.8));
    }

    #[test]
    fn restore_failure_backoff_and_retry_cap() {
        let mut sm = ProcessAutoSwitchState::default();
        sm.slots.insert(
            "dac-1".to_string(),
            DeviceTriggerSlot {
                active_profile_id: "p".to_string(),
                active_process: "a.exe".to_string(),
                restore: None,
            },
        );
        let t0 = Instant::now();
        assert!(sm.restore_retry_due("dac-1", t0));
        // Attempt 1 fails -> next retry not before backoff.
        assert!(!sm.record_restore_result("dac-1", false, t0));
        assert!(!sm.restore_retry_due("dac-1", t0));
        assert!(sm.restore_retry_due("dac-1", t0 + Duration::from_millis(1100)));
        for _ in 2..MAX_RESTORE_ATTEMPTS {
            assert!(!sm.record_restore_result("dac-1", false, t0));
        }
        assert!(sm.record_restore_result("dac-1", false, t0));
        assert!(sm.restore_retry_due("dac-1", t0), "exhausted clears backoff entry");
    }

    #[test]
    fn device_specific_profile_outranks_global_and_manual_override_clears_restore() {
        let mut sm = ProcessAutoSwitchState::default();
        let profiles = vec![
            make_profile("global-music", None, &["music.exe"], Some(0.6)),
            make_profile("dac-game", Some("dac-1"), &["game.exe"], Some(0.4)),
        ];
        let connected = set(&["dac-1"]);

        // Both running: device-specific wins over global
        let a1 = sm.reconcile(
            &set(&["music.exe", "game.exe"]),
            &profiles,
            &connected,
            Some("dac-1"),
        );
        assert_eq!(
            a1,
            vec![ProcessSwitchAction::ApplyProfile {
                device_key: "dac-1".into(),
                profile_id: "dac-game".into(),
                matched_process: "game.exe".into(),
                capture_restore: true,
            }]
        );
        sm.set_restore_snapshot(
            "dac-1",
            RestoreSnapshot {
                audio_format: None,
                volume: Some(0.75),
                hardware: None,
                touched_format: false,
                touched_volume: true,
                touched_hardware: false,
            },
        );

        // User manually overrides profile mid-game
        sm.notify_manual_override("dac-1");

        // Still running -> does not fight user
        assert!(sm
            .reconcile(&set(&["game.exe"]), &profiles, &connected, Some("dac-1"))
            .is_empty());

        // Game exits -> RestorePrevious emitted, but take_restore_slot returns None so manual choice stays
        let a2 = sm.reconcile(&set(&[]), &profiles, &connected, Some("dac-1"));
        assert_eq!(a2.len(), 1);
        assert!(sm.take_restore_slot("dac-1").is_none());
    }

    #[test]
    fn foreground_only_and_priority_ordering_switch_and_fallback_cleanly() {
        let mut sm = ProcessAutoSwitchState::default();
        let connected = set(&["dac-1"]);

        let mut high_prio = make_profile("fps-fg", Some("dac-1"), &["cs2.exe"], Some(0.5));
        high_prio.trigger_foreground_only = true;
        let low_prio = make_profile("music-bg", Some("dac-1"), &["foobar2000.exe"], Some(0.3));
        let profiles = vec![high_prio, low_prio];

        // Both running, but foobar is foreground -> music-bg activates
        let a1 = sm.reconcile_with_foreground(
            &set(&["cs2.exe", "foobar2000.exe"]),
            Some("foobar2000.exe"),
            &profiles,
            &connected,
            Some("dac-1"),
        );
        assert_eq!(a1.len(), 1);
        assert!(matches!(
            &a1[0],
            ProcessSwitchAction::ApplyProfile { profile_id, .. } if profile_id == "music-bg"
        ));

        // User Alt-Tabs into cs2.exe -> higher-priority foreground profile preempts music-bg
        let a2 = sm.reconcile_with_foreground(
            &set(&["cs2.exe", "foobar2000.exe"]),
            Some("cs2.exe"),
            &profiles,
            &connected,
            Some("dac-1"),
        );
        assert_eq!(a2.len(), 1);
        assert!(matches!(
            &a2[0],
            ProcessSwitchAction::ApplyProfile { profile_id, capture_restore: false, .. }
                if profile_id == "fps-fg"
        ));

        // User Alt-Tabs out to explorer -> fps-fg no longer focused, seamlessly falls back to music-bg
        let a3 = sm.reconcile_with_foreground(
            &set(&["cs2.exe", "foobar2000.exe"]),
            Some("explorer.exe"),
            &profiles,
            &connected,
            Some("dac-1"),
        );
        assert_eq!(a3.len(), 1);
        assert!(matches!(
            &a3[0],
            ProcessSwitchAction::ApplyProfile { profile_id, capture_restore: false, .. }
                if profile_id == "music-bg"
        ));

        // Foreground-only profile placed AFTER an active background profile must still preempt it on focus
        let mut late_fg = make_profile("late-fg", Some("dac-1"), &["valorant.exe"], Some(0.5));
        late_fg.trigger_foreground_only = true;
        let bg_first = make_profile("music-first", Some("dac-1"), &["foobar2000.exe"], Some(0.3));
        let ordered = vec![bg_first, late_fg];
        let mut sm2 = ProcessAutoSwitchState::default();
        let _ = sm2.reconcile_with_foreground(
            &set(&["foobar2000.exe", "valorant.exe"]),
            Some("foobar2000.exe"),
            &ordered,
            &connected,
            Some("dac-1"),
        );
        let preempt = sm2.reconcile_with_foreground(
            &set(&["foobar2000.exe", "valorant.exe"]),
            Some("valorant.exe"),
            &ordered,
            &connected,
            Some("dac-1"),
        );
        assert!(matches!(
            preempt.as_slice(),
            [ProcessSwitchAction::ApplyProfile { profile_id, .. }] if profile_id == "late-fg"
        ));
    }
}
