use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

use crate::audio_win;
use crate::device_images::{self, DeviceImageResult};
use crate::logger;
use crate::model::{
    AppDiagnostics, AppSettings, AppUpdateProgress, AudioFormat, AutoEqImportResult, ConfigBackup,
    DriverBrandInfo, HardwareControlsPatch, HardwareState, PeqBand, PickedFileGrant,
    ProfileApplyResult, SceneProfile, SoftEqEngineStatus, SoftEqInstallProgress, UnifiedDevice,
    UpdateCheckResult,
};
use crate::soft_eq;
use crate::state::{apply_window_appearance, lock_unpoison, AppState, FileGrantPurpose};
use crate::storage;
use crate::tray;
use crate::updater;

const MAX_IMPORT_TEXT_BYTES: u64 = 8 * 1024 * 1024;

/// Guards file-path IPC commands against UNC/device paths, parent-directory traversal,
/// and unexpected file extensions (defense in depth alongside native OS file dialogs).
fn validate_user_file_path(raw: &str, allowed_exts: &[&str]) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err("Invalid empty file path".to_string());
    }
    if trimmed.starts_with(r"\\") || trimmed.starts_with("//") {
        return Err("UNC or Windows device paths are not permitted".to_string());
    }
    let p = PathBuf::from(trimmed);
    if !p.is_absolute() {
        return Err("File path must be absolute".to_string());
    }
    for comp in p.components() {
        if matches!(comp, std::path::Component::ParentDir) {
            return Err("Parent directory traversal ('..') is not permitted".to_string());
        }
    }
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if !allowed_exts.iter().any(|allowed| *allowed == ext) {
        return Err(format!(
            "Unsupported file extension '.{ext}' (allowed: {})",
            allowed_exts.join(", ")
        ));
    }
    Ok(p)
}

fn calc_progress_percent(downloaded: u64, total: u64) -> Option<u8> {
    downloaded
        .saturating_mul(100)
        .checked_div(total)
        .map(|p| p.min(100) as u8)
}

#[tauri::command]
pub fn list_devices(state: State<'_, AppState>) -> Vec<UnifiedDevice> {
    lock_unpoison(&state.devices).clone()
}

#[tauri::command]
pub async fn refresh_devices(app: AppHandle) -> Result<Vec<UnifiedDevice>, String> {
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let devs = app_clone
            .state::<AppState>()
            .refresh_devices_internal(true)?;
        tray::rebuild_tray_menu(&app_clone);
        Ok(devs)
    })
    .await
    .map_err(|e| format!("Refresh task failed: {e}"))?
}

#[tauri::command]
pub fn select_device(state: State<'_, AppState>, endpoint_id: String) {
    *lock_unpoison(&state.selected_endpoint) = Some(endpoint_id);
}

#[tauri::command]
pub async fn set_audio_format(
    app: AppHandle,
    endpoint_id: String,
    format: AudioFormat,
) -> Result<AudioFormat, String> {
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        audio_win::set_device_format(&endpoint_id, format)?;
        app_clone
            .state::<AppState>()
            .mutate_device(&endpoint_id, |d| d.current_format = Some(format));
        tray::rebuild_tray_menu(&app_clone);
        Ok(format)
    })
    .await
    .map_err(|e| format!("Format task failed: {e}"))?
}

#[tauri::command]
pub async fn set_default_device(app: AppHandle, endpoint_id: String) -> Result<(), String> {
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        audio_win::set_default_endpoint(&endpoint_id)?;
        for d in lock_unpoison(&app_clone.state::<AppState>().devices).iter_mut() {
            d.is_default = d.endpoint_id == endpoint_id;
        }
        tray::rebuild_tray_menu(&app_clone);
        Ok(())
    })
    .await
    .map_err(|e| format!("Default device task failed: {e}"))?
}

#[tauri::command]
pub fn set_volume(
    state: State<'_, AppState>,
    endpoint_id: String,
    volume: f32,
) -> Result<f32, String> {
    if !volume.is_finite() {
        return Err("Invalid non-finite volume value".to_string());
    }
    let mut target = volume.clamp(0.0, 1.0);
    let is_hw_dac = lock_unpoison(&state.devices)
        .iter()
        .find(|d| d.endpoint_id == endpoint_id)
        .map(UnifiedDevice::is_hardware_dac)
        .unwrap_or(false);
    if is_hw_dac {
        let cfg = lock_unpoison(&state.settings);
        if cfg.safe_volume_limit_enabled {
            let cap = (cfg.safe_volume_limit_percent.clamp(20, 100) as f32) / 100.0;
            if target > cap {
                target = cap;
            }
        }
    }
    audio_win::set_endpoint_volume(&endpoint_id, target)?;
    state.mutate_device(&endpoint_id, |d| d.volume = target);
    Ok(target)
}

#[tauri::command]
pub fn set_mute(
    state: State<'_, AppState>,
    endpoint_id: String,
    muted: bool,
) -> Result<(), String> {
    audio_win::set_endpoint_mute(&endpoint_id, muted)?;
    state.mutate_device(&endpoint_id, |d| d.muted = muted);
    Ok(())
}

#[tauri::command]
pub fn play_volume_chime(endpoint_id: String) {
    audio_win::play_volume_chime(&endpoint_id);
}

#[tauri::command]
pub async fn apply_hardware_controls(
    app: AppHandle,
    endpoint_id: String,
    patch: HardwareControlsPatch,
) -> Result<HardwareState, String> {
    let app_clone = app.clone();
    let res = tauri::async_runtime::spawn_blocking(move || -> Result<HardwareState, String> {
        let updated = app_clone
            .state::<AppState>()
            .apply_hardware_patch(&endpoint_id, &patch)?;
        tray::rebuild_tray_menu(&app_clone);
        Ok(updated)
    })
    .await
    .map_err(|e| format!("Hardware controls task failed: {e}"))?;
    if let Err(ref e) = res {
        logger::error("hw", e);
    }
    res
}

fn validate_peq_floats(global_gain_db: f32, bands: &[PeqBand]) -> Result<(), String> {
    if !global_gain_db.is_finite() {
        return Err("Invalid non-finite global gain".to_string());
    }
    for b in bands {
        if !b.freq.is_finite() || !b.gain.is_finite() || !b.q.is_finite() {
            return Err(format!(
                "Invalid non-finite PEQ parameter on band {}",
                b.index
            ));
        }
    }
    Ok(())
}

fn consume_authorized_path(
    state: &AppState,
    file_token: &str,
    purpose: FileGrantPurpose,
) -> Result<PathBuf, String> {
    let raw_path = state.file_grants.consume(file_token, purpose)?;
    let (_, exts) = purpose.filter_spec();
    validate_user_file_path(&raw_path.to_string_lossy(), exts)
}

#[tauri::command]
pub async fn pick_authorized_file(
    app: AppHandle,
    purpose: String,
    default_name: Option<String>,
) -> Result<Option<PickedFileGrant>, String> {
    let grant_purpose = FileGrantPurpose::parse(&purpose)?;
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (filter_name, exts) = grant_purpose.filter_spec();
        let mut builder = app_clone.dialog().file().add_filter(filter_name, exts);
        if let Some(ref name) = default_name {
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                builder = builder.set_file_name(trimmed);
            }
        }
        let picked = if grant_purpose.is_save_dialog() {
            builder.blocking_save_file()
        } else {
            builder.blocking_pick_file()
        };
        let Some(fp) = picked else {
            return Ok(None);
        };
        let path = fp
            .into_path()
            .map_err(|e| format!("Selected path is not a local filesystem path: {e}"))?;
        let valid = validate_user_file_path(&path.to_string_lossy(), exts)?;
        let display_name = valid
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
            .to_string();
        let token = app_clone
            .state::<AppState>()
            .file_grants
            .issue(grant_purpose, valid);
        Ok(Some(PickedFileGrant {
            token,
            display_name,
        }))
    })
    .await
    .map_err(|e| format!("File dialog task failed: {e}"))?
}

#[tauri::command]
pub fn invalidate_peq_ram(state: State<'_, AppState>, endpoint_id: String) -> u64 {
    state.peq_epochs.invalidate_endpoint(&endpoint_id)
}

#[tauri::command]
pub async fn apply_peq_ram(
    app: AppHandle,
    state: State<'_, AppState>,
    endpoint_id: String,
    global_gain_db: f32,
    bands: Vec<PeqBand>,
    generation: Option<u64>,
) -> Result<bool, String> {
    validate_peq_floats(global_gain_db, &bands)?;
    let Some((expected_epoch, gen)) = state
        .peq_epochs
        .register_ram_write(&endpoint_id, generation)
    else {
        return Ok(false);
    };
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        if state.is_soft_eq_endpoint(&endpoint_id) {
            return state.apply_soft_eq_live(
                &endpoint_id,
                global_gain_db,
                &bands,
                Some((expected_epoch, gen)),
            );
        }
        let resolved = state.resolve_driver(&endpoint_id)?;
        let lock = state.registry.device_lock(&resolved.hid_path);
        let _g = lock_unpoison(&lock);
        // Re-check inside device lock so stale or invalidated writes never clobber newer state
        if !state
            .peq_epochs
            .is_ram_write_current(&endpoint_id, expected_epoch, gen)
        {
            return Ok(false);
        }
        resolved.driver.apply_peq_ram(
            &resolved.hid_path,
            resolved.peq_slot,
            global_gain_db,
            &bands,
        )?;
        Ok(true)
    })
    .await
    .map_err(|e| format!("PEQ RAM task failed: {e}"))?
}

#[tauri::command]
pub async fn commit_peq_flash(
    app: AppHandle,
    state: State<'_, AppState>,
    endpoint_id: String,
    enabled: bool,
    global_gain_db: f32,
    bands: Vec<PeqBand>,
) -> Result<(), String> {
    validate_peq_floats(global_gain_db, &bands)?;
    state.peq_epochs.invalidate_endpoint(&endpoint_id);
    let app_clone = app.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        if state.is_soft_eq_endpoint(&endpoint_id) {
            return state.commit_soft_eq(&endpoint_id, enabled, global_gain_db, bands);
        }
        let resolved = state.resolve_driver(&endpoint_id)?;
        let lock = state.registry.device_lock(&resolved.hid_path);
        let _g = lock_unpoison(&lock);
        state.peq_epochs.invalidate_endpoint(&endpoint_id);
        resolved.driver.apply_peq_ram(
            &resolved.hid_path,
            resolved.peq_slot,
            global_gain_db,
            &bands,
        )?;
        resolved
            .driver
            .commit_peq_flash(&resolved.hid_path, resolved.peq_slot, enabled)?;
        state.mutate_device(&endpoint_id, |d| {
            if let Some(hw) = d.hardware.as_mut() {
                hw.peq_enabled = enabled;
                hw.global_gain_db = global_gain_db;
                hw.bands = bands;
            }
        });
        Ok(())
    })
    .await
    .map_err(|e| format!("PEQ flash task failed: {e}"))?;
    if let Err(ref e) = res {
        logger::error("peq", e);
    }
    res
}

#[tauri::command]
pub async fn set_peq_enabled(
    app: AppHandle,
    state: State<'_, AppState>,
    endpoint_id: String,
    enabled: bool,
) -> Result<(), String> {
    state.peq_epochs.invalidate_endpoint(&endpoint_id);
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        if state.is_soft_eq_endpoint(&endpoint_id) {
            return state.set_soft_eq_enabled(&endpoint_id, enabled);
        }
        let resolved = state.resolve_driver(&endpoint_id)?;
        let lock = state.registry.device_lock(&resolved.hid_path);
        let _g = lock_unpoison(&lock);
        state.peq_epochs.invalidate_endpoint(&endpoint_id);
        resolved
            .driver
            .set_peq_enabled(&resolved.hid_path, resolved.peq_slot, enabled)?;
        state.mutate_device(&endpoint_id, |d| {
            if let Some(hw) = d.hardware.as_mut() {
                hw.peq_enabled = enabled;
            }
        });
        Ok(())
    })
    .await
    .map_err(|e| format!("PEQ toggle task failed: {e}"))?
}

#[tauri::command]
pub async fn select_peq_slot(
    app: AppHandle,
    state: State<'_, AppState>,
    endpoint_id: String,
    slot: u8,
) -> Result<HardwareState, String> {
    state.peq_epochs.invalidate_endpoint(&endpoint_id);
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app_clone.state::<AppState>();
        let resolved = state.resolve_driver(&endpoint_id)?;
        let lock = state.registry.device_lock(&resolved.hid_path);
        let _g = lock_unpoison(&lock);
        state.peq_epochs.invalidate_endpoint(&endpoint_id);
        resolved.driver.select_peq_slot(&resolved.hid_path, slot)?;
        let next_hw = resolved
            .driver
            .read_state(&resolved.hid_path, &resolved.caps)?;
        state.mutate_device(&endpoint_id, |d| {
            d.hardware = Some(next_hw.clone());
        });
        Ok(next_hw)
    })
    .await
    .map_err(|e| format!("PEQ slot task failed: {e}"))?
}

#[tauri::command]
pub fn list_profiles(state: State<'_, AppState>) -> Vec<SceneProfile> {
    lock_unpoison(&state.profiles).clone()
}

#[tauri::command]
pub fn save_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    mut profile: SceneProfile,
) -> Result<Vec<SceneProfile>, String> {
    profile.volume = profile
        .volume
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 1.0));
    profile.trigger_processes =
        crate::process_watcher::sanitize_trigger_processes(profile.trigger_processes);
    let updated = {
        let mut profiles = lock_unpoison(&state.profiles);
        let mut next = profiles.clone();
        if profile.auto_apply_on_connect {
            if let Some(ref dk) = profile.device_key {
                for p in next.iter_mut() {
                    if p.id != profile.id && p.device_key.as_deref() == Some(dk.as_str()) {
                        p.auto_apply_on_connect = false;
                    }
                }
            }
        }
        if let Some(existing) = next.iter_mut().find(|p| p.id == profile.id) {
            *existing = profile;
        } else {
            next.push(profile);
        }
        storage::save_profiles(&next)?;
        *profiles = next.clone();
        next
    };
    tray::rebuild_tray_menu(&app);
    Ok(updated)
}

#[tauri::command]
pub fn delete_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: String,
) -> Result<Vec<SceneProfile>, String> {
    let updated = {
        let mut profiles = lock_unpoison(&state.profiles);
        let mut next = profiles.clone();
        next.retain(|p| p.id != profile_id);
        storage::save_profiles(&next)?;
        *profiles = next.clone();
        next
    };
    tray::rebuild_tray_menu(&app);
    Ok(updated)
}

#[tauri::command]
pub async fn apply_profile(
    app: AppHandle,
    profile_id: String,
    device_key: Option<String>,
) -> Result<ProfileApplyResult, String> {
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let st = app_clone.state::<AppState>();
        let res = st.apply_profile_internal(&profile_id, device_key.as_deref())?;
        st.notify_manual_profile_apply(&res.device.device_key);
        tray::rebuild_tray_menu(&app_clone);
        Ok(res)
    })
    .await
    .map_err(|e| format!("Profile apply task failed: {e}"))?
}

#[tauri::command]
pub fn list_running_processes() -> Vec<String> {
    crate::process_watcher::list_visible_app_processes()
}

#[tauri::command]
pub fn parse_autoeq_text(
    text: String,
    max_bands: usize,
    gain_min: f32,
    gain_max: f32,
) -> Result<AutoEqImportResult, String> {
    storage::parse_autoeq_txt(&text, max_bands, gain_min, gain_max)
}

#[tauri::command]
pub fn export_autoeq_text(preamp_db: f32, bands: Vec<PeqBand>) -> String {
    storage::export_autoeq_txt(preamp_db, &bands)
}

#[tauri::command]
pub fn import_autoeq_file(
    state: State<'_, AppState>,
    file_token: String,
    max_bands: usize,
    gain_min: f32,
    gain_max: f32,
) -> Result<AutoEqImportResult, String> {
    let valid = consume_authorized_path(&state, &file_token, FileGrantPurpose::ImportAutoEq)?;
    let text = storage::read_text_file_bounded(&valid.to_string_lossy(), MAX_IMPORT_TEXT_BYTES)?;
    storage::parse_autoeq_txt(&text, max_bands, gain_min, gain_max)
}

#[tauri::command]
pub fn export_autoeq_file(
    state: State<'_, AppState>,
    file_token: String,
    preamp_db: f32,
    bands: Vec<PeqBand>,
) -> Result<(), String> {
    let valid = consume_authorized_path(&state, &file_token, FileGrantPurpose::ExportAutoEq)?;
    let content = storage::export_autoeq_txt(preamp_db, &bands);
    storage::write_atomic(&valid, &content).map_err(|e| format!("Failed to save file: {e}"))
}

#[tauri::command]
pub fn ready_to_show(app: AppHandle, state: State<'_, AppState>) {
    if state.start_minimized || state.shown_once.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.set_focus();
    }
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> AppSettings {
    lock_unpoison(&state.settings).clone()
}

#[tauri::command]
pub fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    mut settings: AppSettings,
) -> Result<AppSettings, String> {
    storage::sanitize_settings(&mut settings);
    // Hold settings mutex across disk write so rapid concurrent toggles never collide on settings.tmp
    let saved = {
        let mut guard = lock_unpoison(&state.settings);
        // Preserve backend-managed window geometry unless user disabled remember_window_bounds
        settings.window_bounds = if settings.remember_window_bounds {
            guard.window_bounds
        } else {
            None
        };
        storage::save_settings(&settings)?;
        *guard = settings.clone();
        settings
    };
    apply_window_appearance(&app, &saved.theme, &saved.chrome_material);
    tray::rebuild_tray_menu(&app);
    Ok(saved)
}

#[tauri::command]
pub fn reset_settings(app: AppHandle, state: State<'_, AppState>) -> Result<AppSettings, String> {
    let saved = {
        let mut guard = lock_unpoison(&state.settings);
        let defaults = AppSettings {
            window_bounds: guard.window_bounds,
            ..AppSettings::default()
        };
        storage::save_settings(&defaults)?;
        *guard = defaults.clone();
        defaults
    };
    apply_window_appearance(&app, &saved.theme, &saved.chrome_material);
    tray::rebuild_tray_menu(&app);
    Ok(saved)
}

#[tauri::command]
pub fn export_backup_file(state: State<'_, AppState>, file_token: String) -> Result<(), String> {
    let valid = consume_authorized_path(&state, &file_token, FileGrantPurpose::ExportBackup)?;
    let settings = lock_unpoison(&state.settings).clone();
    let profiles = lock_unpoison(&state.profiles).clone();
    let json = storage::export_backup_json(&settings, &profiles)?;
    storage::write_atomic(&valid, &json).map_err(|e| format!("Failed to save backup: {e}"))
}

#[tauri::command]
pub fn import_backup_file(
    app: AppHandle,
    state: State<'_, AppState>,
    file_token: String,
) -> Result<ConfigBackup, String> {
    let valid = consume_authorized_path(&state, &file_token, FileGrantPurpose::ImportBackup)?;
    let text = storage::read_text_file_bounded(&valid.to_string_lossy(), MAX_IMPORT_TEXT_BYTES)?;
    let mut backup = storage::parse_backup_json(&text)?;
    {
        // Hold both mutexes in consistent lock order across staged commit + rollback
        let mut settings_guard = lock_unpoison(&state.settings);
        let mut profiles_guard = lock_unpoison(&state.profiles);
        backup.settings.window_bounds = settings_guard.window_bounds;
        storage::restore_backup_files(&backup.settings, &backup.profiles)?;
        *settings_guard = backup.settings.clone();
        *profiles_guard = backup.profiles.clone();
    }
    apply_window_appearance(
        &app,
        &backup.settings.theme,
        &backup.settings.chrome_material,
    );
    tray::rebuild_tray_menu(&app);
    Ok(backup)
}

#[tauri::command]
pub fn open_data_dir() -> Result<(), String> {
    storage::open_data_dir_in_explorer()
}

fn emit_install_progress(
    app: &AppHandle,
    stage: &str,
    downloaded_bytes: u64,
    total_bytes: u64,
    message: Option<String>,
) {
    let _ = app.emit(
        "soft-eq-install-progress",
        SoftEqInstallProgress {
            stage: stage.to_string(),
            downloaded_bytes,
            total_bytes,
            percent: calc_progress_percent(downloaded_bytes, total_bytes),
            message,
        },
    );
}

fn finish_soft_eq_install_pipeline(
    app: &AppHandle,
    installer_path: &Path,
    cleanup_after: bool,
) -> Result<(), String> {
    let was_installed = soft_eq::detect_engine_status().installed;

    emit_install_progress(app, "installing", 0, 0, None);
    let install_res = soft_eq::run_silent_installer(installer_path);
    if cleanup_after {
        soft_eq::cleanup_temp_installer(installer_path);
    }
    install_res?;

    // Verify engine is now visible and non-destructively wire `Include: audioflow.txt`
    let status = soft_eq::detect_engine_status();
    if !status.installed {
        return Err(
            "Equalizer APO installation completed, but engine files were not detected".to_string(),
        );
    }
    {
        let st = app.state::<AppState>();
        let store = lock_unpoison(&st.soft_eq_store).clone();
        let _ = soft_eq::write_apo_files(&store, !was_installed);
    }

    // Launch Device Selector so the user checks which playback devices get soft EQ
    if status.selector_exe.is_some() {
        emit_install_progress(app, "selecting", 0, 0, None);
        let _ = soft_eq::launch_device_selector_and_wait();
    }

    let st = app.state::<AppState>();
    let _ = st.refresh_devices_internal(false);
    tray::rebuild_tray_menu(app);
    let _ = app.emit("devices-changed", ());
    emit_install_progress(app, "done", 0, 0, None);
    Ok(())
}

#[tauri::command]
pub fn get_soft_eq_status() -> SoftEqEngineStatus {
    soft_eq::detect_engine_status()
}

#[tauri::command]
pub fn cancel_soft_eq_install(state: State<'_, AppState>) {
    state.soft_eq_cancel.store(true, Ordering::SeqCst);
}

#[tauri::command]
pub fn install_soft_eq(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if state.soft_eq_installing.swap(true, Ordering::SeqCst) {
        return Err("Equalizer APO installation is already in progress".to_string());
    }
    state.soft_eq_cancel.store(false, Ordering::SeqCst);
    std::thread::spawn(move || {
        let res = (|| -> Result<(), String> {
            let dest = soft_eq::temp_installer_path();
            emit_install_progress(&app, "downloading", 0, 0, None);
            let mut last_emit = std::time::Instant::now()
                .checked_sub(std::time::Duration::from_secs(1))
                .unwrap_or_else(std::time::Instant::now);
            let cancel_ref = &app.state::<AppState>().soft_eq_cancel;
            soft_eq::download_installer(&dest, cancel_ref, |downloaded, total| {
                if downloaded == 0
                    || (total > 0 && downloaded >= total)
                    || last_emit.elapsed() >= std::time::Duration::from_millis(120)
                {
                    last_emit = std::time::Instant::now();
                    emit_install_progress(&app, "downloading", downloaded, total, None);
                }
            })?;
            if cancel_ref.load(Ordering::SeqCst) {
                soft_eq::cleanup_temp_installer(&dest);
                return Err(soft_eq::DOWNLOAD_CANCELED_ERR.to_string());
            }
            finish_soft_eq_install_pipeline(&app, &dest, true)
        })();
        let st = app.state::<AppState>();
        st.soft_eq_installing.store(false, Ordering::SeqCst);
        st.soft_eq_cancel.store(false, Ordering::SeqCst);
        if let Err(e) = res {
            if e == soft_eq::DOWNLOAD_CANCELED_ERR {
                emit_install_progress(&app, "canceled", 0, 0, None);
            } else {
                emit_install_progress(&app, "error", 0, 0, Some(e));
            }
        }
    });
    Ok(())
}

#[tauri::command]
pub fn install_soft_eq_from_file(
    app: AppHandle,
    state: State<'_, AppState>,
    file_token: String,
) -> Result<(), String> {
    let path = consume_authorized_path(&state, &file_token, FileGrantPurpose::InstallSoftEqExe)?;
    soft_eq::validate_pe_installer(&path)?;
    if state.soft_eq_installing.swap(true, Ordering::SeqCst) {
        return Err("Equalizer APO installation is already in progress".to_string());
    }
    std::thread::spawn(move || {
        let res = finish_soft_eq_install_pipeline(&app, &path, false);
        app.state::<AppState>()
            .soft_eq_installing
            .store(false, Ordering::SeqCst);
        if let Err(e) = res {
            emit_install_progress(&app, "error", 0, 0, Some(e));
        }
    });
    Ok(())
}

#[tauri::command]
pub fn open_soft_eq_selector(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let status = soft_eq::detect_engine_status();
    if status.selector_exe.is_none() {
        return Err("Equalizer APO Device Selector not found".to_string());
    }
    if state.soft_eq_installing.swap(true, Ordering::SeqCst) {
        return Err("Equalizer APO Device Selector or installer is already open".to_string());
    }
    std::thread::spawn(move || {
        emit_install_progress(&app, "selecting", 0, 0, None);
        let res = soft_eq::launch_device_selector_and_wait();
        let st = app.state::<AppState>();
        let _ = st.refresh_devices_internal(false);
        tray::rebuild_tray_menu(&app);
        let _ = app.emit("devices-changed", ());
        st.soft_eq_installing.store(false, Ordering::SeqCst);
        match res {
            Ok(()) => emit_install_progress(&app, "done", 0, 0, None),
            Err(e) => emit_install_progress(&app, "error", 0, 0, Some(e)),
        }
    });
    Ok(())
}

#[tauri::command]
pub fn open_soft_eq_download_page() -> Result<(), String> {
    soft_eq::open_download_page()
}

#[tauri::command]
pub fn open_soft_eq_config_dir() -> Result<(), String> {
    soft_eq::open_config_dir()
}

#[tauri::command]
pub async fn check_for_updates(
    app: AppHandle,
    channel: Option<String>,
) -> Result<UpdateCheckResult, String> {
    let ch = channel.unwrap_or_else(|| {
        lock_unpoison(&app.state::<AppState>().settings)
            .update_channel
            .clone()
    });
    let current = app.package_info().version.to_string();
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let res = updater::check_for_updates(&current, &ch)?;
        *lock_unpoison(&app_clone.state::<AppState>().latest_update) = Some(res.clone());
        Ok(res)
    })
    .await
    .map_err(|e| format!("Update task failed: {e}"))?
}

#[tauri::command]
pub fn get_cached_update(state: State<'_, AppState>) -> Option<UpdateCheckResult> {
    lock_unpoison(&state.latest_update).clone()
}

#[tauri::command]
pub fn download_and_install_update(
    app: AppHandle,
    state: State<'_, AppState>,
    asset_url: String,
    asset_name: String,
) -> Result<(), String> {
    if state.app_updating.swap(true, Ordering::SeqCst) {
        return Err("An update download is already in progress".to_string());
    }
    let current = app.package_info().version.to_string();
    let checksum_url = lock_unpoison(&state.latest_update)
        .as_ref()
        .filter(|u| u.asset_url.as_deref() == Some(asset_url.as_str()))
        .and_then(|u| u.checksum_url.clone());
    std::thread::spawn(move || {
        let emit_prog = |stage: &str, dl: u64, total: u64, message: Option<String>| {
            let _ = app.emit(
                "app-update-progress",
                AppUpdateProgress {
                    stage: stage.to_string(),
                    downloaded_bytes: dl,
                    total_bytes: total,
                    percent: calc_progress_percent(dl, total),
                    message,
                },
            );
        };

        let res = (|| -> Result<(), String> {
            let dest = updater::update_temp_path(&asset_name);
            emit_prog("downloading", 0, 0, None);
            let mut last_emit = std::time::Instant::now()
                .checked_sub(std::time::Duration::from_secs(1))
                .unwrap_or_else(std::time::Instant::now);
            updater::download_update_installer(&asset_url, &dest, &current, |dl, total| {
                if dl == 0
                    || (total > 0 && dl >= total)
                    || last_emit.elapsed() >= std::time::Duration::from_millis(120)
                {
                    last_emit = std::time::Instant::now();
                    emit_prog("downloading", dl, total, None);
                }
            })?;
            updater::verify_update_checksum(&dest, &asset_name, checksum_url.as_deref(), &current)?;
            emit_prog("launching", 0, 0, None);
            updater::launch_update_installer(&dest)?;
            Ok(())
        })();

        app.state::<AppState>()
            .app_updating
            .store(false, Ordering::SeqCst);

        match res {
            Ok(()) => {
                // Exit so the NSIS installer can cleanly replace audioflow.exe in place
                std::thread::sleep(std::time::Duration::from_millis(450));
                app.exit(0);
            }
            Err(e) => {
                emit_prog("error", 0, 0, Some(e));
            }
        }
    });
    Ok(())
}

#[tauri::command]
pub fn open_external_url(url: String) -> Result<(), String> {
    updater::open_allowed_url(&url)
}

#[tauri::command]
pub async fn sync_autoeq_index(
    app: AppHandle,
    state: State<'_, AppState>,
    force: bool,
) -> Result<crate::autoeq_online::AutoEqSyncResult, String> {
    let ver = app.package_info().version.to_string();
    let (res, entries) =
        tauri::async_runtime::spawn_blocking(move || crate::autoeq_online::sync_index(&ver, force))
            .await
            .map_err(|e| format!("AutoEQ sync task failed: {e}"))??;
    *lock_unpoison(&state.autoeq_index) = entries;
    Ok(res)
}

#[tauri::command]
pub fn search_autoeq_index(
    state: State<'_, AppState>,
    query: String,
    limit: Option<usize>,
) -> Vec<crate::autoeq_online::AutoEqIndexEntry> {
    let guard = lock_unpoison(&state.autoeq_index);
    crate::autoeq_online::search_entries(&guard, &query, limit.unwrap_or(40).clamp(1, 100))
}

#[tauri::command]
pub async fn fetch_autoeq_profile(
    app: AppHandle,
    rel_path: String,
    target_bands: u8,
    gain_min: f32,
    gain_max: f32,
) -> Result<AutoEqImportResult, String> {
    let ver = app.package_info().version.to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let raw_txt = crate::autoeq_online::fetch_profile_text(&rel_path, &ver)?;
        storage::parse_autoeq_txt(&raw_txt, target_bands as usize, gain_min, gain_max)
    })
    .await
    .map_err(|e| format!("AutoEQ fetch task failed: {e}"))?
}

#[tauri::command]
pub async fn fit_peq_from_fr(
    req: crate::eq_fit::EqFitRequest,
) -> Result<crate::eq_fit::EqFitResult, String> {
    tauri::async_runtime::spawn_blocking(move || crate::eq_fit::fit_peq_from_fr(&req))
        .await
        .map_err(|e| format!("PEQ auto-fit task failed: {e}"))?
}

#[tauri::command]
pub fn get_target_curve_overlay(preset_id: String) -> crate::eq_fit::CurveOverlayData {
    crate::eq_fit::builtin_target_overlay(&preset_id)
}

#[tauri::command]
pub fn read_text_file(state: State<'_, AppState>, file_token: String) -> Result<String, String> {
    let valid = consume_authorized_path(&state, &file_token, FileGrantPurpose::ReadFrText)?;
    storage::read_text_file_bounded(&valid.to_string_lossy(), MAX_IMPORT_TEXT_BYTES)
}

#[tauri::command]
pub async fn save_png_file(
    state: State<'_, AppState>,
    req: tauri::ipc::Request<'_>,
) -> Result<(), String> {
    let raw_token = req
        .headers()
        .get("x-file-token")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| "Missing x-file-token header".to_string())?;
    let raw: &[u8] = match req.body() {
        tauri::ipc::InvokeBody::Raw(raw) => raw.as_slice(),
        tauri::ipc::InvokeBody::Json(_) => {
            return Err("Expected raw binary PNG payload".to_string());
        }
    };
    if raw.len() < 8 || &raw[0..8] != b"\x89PNG\r\n\x1a\n" {
        return Err("Invalid PNG payload".to_string());
    }
    if raw.len() > 24 * 1024 * 1024 {
        return Err("PNG payload exceeds 24 MB limit".to_string());
    }
    let valid = consume_authorized_path(&state, raw_token, FileGrantPurpose::SaveSharePng)?;
    let bytes = raw.to_vec();
    tauri::async_runtime::spawn_blocking(move || {
        std::fs::write(&valid, bytes).map_err(|e| format!("Failed to save PNG: {e}"))
    })
    .await
    .map_err(|e| format!("Save PNG task failed: {e}"))?
}

#[tauri::command]
pub fn get_diagnostics(app: AppHandle, state: State<'_, AppState>) -> AppDiagnostics {
    let devices = lock_unpoison(&state.devices).clone();
    let supported_drivers = vec![
        DriverBrandInfo {
            id: "walkplay".into(),
            name: "WalkPlay (19 VIDs / 10 Schemes)".into(),
            brands_zh: "EPZ (TP35 Pro 等)、天使吉米 (SPACE II / SPACE PRO / SPACE PRO AT / STARGATE II / OLA II / PINTO / BUNNY Gaming / DSP+ / RITA DSP / DSP M)、CrinEar (Protocol Max)、NiceHCK (Octave)、水月雨 (DAWN PRO 2)、Truthear (KEYX)、ddHiFi、JCally、Hi-Max / TTGK".into(),
            brands_en: "EPZ (TP35 Pro), Tanchjim (SPACE II / SPACE PRO / SPACE PRO AT / STARGATE II / OLA II / PINTO / BUNNY Gaming / DSP+ / RITA DSP / DSP M), CrinEar (Protocol Max), NiceHCK (Octave), Moondrop (DAWN PRO 2), Truthear (KEYX), ddHiFi, JCally, Hi-Max / TTGK".into(),
            protocol: "USB HID 0x4B · 5–10B PEQ + HW + DRE + LED".into(),
        },
        DriverBrandInfo {
            id: "tanchjim_luna".into(),
            name: "Tanchjim LUNA / SPACE (libusb0 EP0)".into(),
            brands_zh: "天使吉米 LUNA AT「银之剑」 / LUNA / SPACE（被动检测本机 libusb0 过滤驱动，支持滤波 / 增益 / Class AB·H / 平衡 / LED / DRE / DEPOP）".into(),
            brands_en: "Tanchjim LUNA AT / LUNA / SPACE (passive libusb0 filter detection: Filter / Gain / Class AB·H / Balance / LED / DRE / DEPOP)".into(),
            protocol: "USB EP0 Vendor Control (libusb0) · HW Only".into(),
        },
        DriverBrandInfo {
            id: "fiio".into(),
            name: "FiiO / JadeAudio / Snowsky".into(),
            brands_zh: "飞傲 KA15 / KA17 / QX13 / QX11 / BTR13 / BTR17 / K13 R2R / K15 / K17 / K19、翡声 JA11 / JIEZI、雪漫天 Melody / Tiny".into(),
            brands_en: "FiiO KA15 / KA17 / QX13 / QX11 / BTR13 / BTR17 / K13 R2R / K15 / K17 / K19, JadeAudio JA11 / JIEZI, Snowsky Melody / Tiny".into(),
            protocol: "USB HID · 5–31B PEQ + Gain".into(),
        },
        DriverBrandInfo {
            id: "moondrop".into(),
            name: "Moondrop (HID 0x4B & Conexant)".into(),
            brands_zh: "水月雨 FreeDSP Pro / Mini / DAWN PRO2 / MOONRIVER 3 / Rays / Marigold / Echo A / FreeDSP / ECHO-B".into(),
            brands_en: "Moondrop FreeDSP Pro / Mini / DAWN PRO2 / MOONRIVER 3 / Rays / Marigold / Echo A / FreeDSP / ECHO-B".into(),
            protocol: "USB HID 0x4B & 0x01 · 8–9B PEQ + HW + LED".into(),
        },
        DriverBrandInfo {
            id: "ktmicro".into(),
            name: "KT Micro (KT02H20)".into(),
            brands_zh: "水月雨 Chu II DSP / CDSP、天使吉米 ONE / ZERO / ZERO ULTIMA / TANYA / BUNNY / FISSION / FOLA / EA FORCE / NORA / ORIGIN AT / DSP S、Kiwi Ears Allegro / Chorus / S-Link、JCally JM12".into(),
            brands_en: "Moondrop Chu II DSP / CDSP, Tanchjim ONE / ZERO / ZERO ULTIMA / TANYA / BUNNY / FISSION / FOLA / EA FORCE / NORA / ORIGIN AT / DSP S, Kiwi Ears Allegro / Chorus / S-Link, JCally JM12".into(),
            protocol: "USB HID 0x4B (VID 31B2) · 5B PEQ".into(),
        },
        DriverBrandInfo {
            id: "topping".into(),
            name: "Topping".into(),
            brands_zh: "拓品 DX1 II (11段 + 路由/8滤波/亮度/增益/平衡)、DX5 II (11段)、E50 II / D50 III / D90 III Discrete / Centaurus / DX9 Discrete (10段)".into(),
            brands_en: "Topping DX1 II (11B + Route/8-Filter/Brightness/Gain/Balance), DX5 II (11B), E50 II / D50 III / D90 III Discrete / Centaurus / DX9 Discrete (10B)".into(),
            protocol: "USB HID 0x00 (VID 152A) · 10–11B PEQ".into(),
        },
        DriverBrandInfo {
            id: "fosi".into(),
            name: "Fosi Audio".into(),
            brands_zh: "弗西音频 DS3 等 HID 协议解码耳放".into(),
            brands_en: "Fosi Audio DS3 and compatible HID DACs".into(),
            protocol: "USB HID Feature 0x01 (VID 152A) · 8B PEQ".into(),
        },
        DriverBrandInfo {
            id: "shanling".into(),
            name: "Shanling / ONIX / YBA (全系适配 Beta)".into(),
            brands_zh: "C 代 31段PEQ+硬件 (EH50 / YBA P1)；Legacy41 HID 硬件控制 (UA6 / UA6 II / UA7 / ONIX Beta XI2 / UA1 II)；B 代 HID 硬件控制 (EH3 / H0 / H2 / H5 / H7 / ONIX XP1 / XP10)；蓝牙 GAIA 5–10段GEQ+硬件 (UP2 / UP4 / UP4(22) / UP5 / UP6 / MW200 / BA1 / ONIX BT10)；A 代被动 libusb0 硬件控制 (UA1 / UA1 Pro / UA1s / UA1 Plus / UA2 / UA2 Plus / UA3 / UA4 / ONIX Alpha XI1 / UA5 / EarFun UA100)".into(),
            brands_en: "C-Gen 31B PEQ+HW (EH50 / YBA P1); Legacy41 HID HW (UA6 / UA6 II / UA7 / ONIX Beta XI2 / UA1 II); B-Gen HID HW (EH3 / H0 / H2 / H5 / H7 / ONIX XP1 / XP10); Bluetooth GAIA 5–10B GEQ+HW (UP2 / UP4 / UP4(22) / UP5 / UP6 / MW200 / BA1 / ONIX BT10); A-Gen passive libusb0 HW (UA1 / UA1 Pro / UA1s / UA1 Plus / UA2 / UA2 Plus / UA3 / UA4 / ONIX Alpha XI1 / UA5 / EarFun UA100)".into(),
            protocol: "USB HID (CBOR/41B/C7A3) · BT GAIA · Passive libusb0".into(),
        },
        DriverBrandInfo {
            id: "ibasso".into(),
            name: "iBasso (Family A / B / C)".into(),
            brands_zh: "艾巴索 DC04 Ultra / Macchiato (10段 PEQ + PreAmp)；Nunchaku / Tonfa R2R / DC07 Pro / DC-Elite / Macaron / DC04 Pro (硬件滤波/增益/平衡)".into(),
            brands_en: "iBasso DC04 Ultra / Macchiato (10B PEQ + PreAmp); Nunchaku / DC-Tonfa R2R / DC07 Pro / DC-Elite / Macaron / DC04 Pro (HW Filter/Gain/Balance)".into(),
            protocol: "USB HID 0x4B / 0x00 · 10B PEQ or HW Only".into(),
        },
        DriverBrandInfo {
            id: "rme".into(),
            name: "RME ADI-2 (USB-MIDI)".into(),
            brands_zh: "RME ADI-2 DAC / Pro / 2/4 Pro SE（多输出口 / Crossfeed / Loudness / 6档滤波 / 5+2段 PEQ，即时持久化）".into(),
            brands_en: "RME ADI-2 DAC / Pro / 2/4 Pro SE (Multi-Out / Crossfeed / Loudness / 6-Filter / 5+2B PEQ, instant persist)".into(),
            protocol: "USB-MIDI SysEx · 5+2B PEQ + Full DSP Controls".into(),
        },
        DriverBrandInfo {
            id: "airoha_hid".into(),
            name: "Audeze / AKG (Airoha RACE HID)".into(),
            brands_zh: "Audeze Maxwell、AKG N9 Hybrid（USB 接收器 HID 62B RACE 协议）".into(),
            brands_en: "Audeze Maxwell, AKG N9 Hybrid (USB HID 62B Airoha RACE)".into(),
            protocol: "USB HID OUT=0x06/IN=0x07 · 10B PEQ".into(),
        },
        DriverBrandInfo {
            id: "hiby".into(),
            name: "HiBy FC Series".into(),
            brands_zh: "海贝 FC3 / FC4 / FC5 / FC6 等 USB HID 协议小尾巴（写后 30ms 回读校验）".into(),
            brands_en: "HiBy FC3 / FC4 / FC5 / FC6 USB HID dongles (30ms settle + readback verify)".into(),
            protocol: "USB HID 0xFF32 Report 5 · 10B PEQ".into(),
        },
        DriverBrandInfo {
            id: "qudelix".into(),
            name: "Qudelix 5K / T71".into(),
            brands_zh: "Qudelix 5K / 5K+ (10段) / T71 (20段)，动态探测 Report 长度防掉线".into(),
            brands_en: "Qudelix 5K / 5K+ (10B) / T71 (20B), dynamic report length probe".into(),
            protocol: "USB HID 0xFF00 Report 8/9 · 10–20B PEQ".into(),
        },
        DriverBrandInfo {
            id: "minidsp".into(),
            name: "miniDSP (2x4 HD / Flex)".into(),
            brands_zh: "miniDSP 2x4 HD / DDRC-24 / Flex / Flex DL（10段浮点 Biquad + 4预设槽 / 输入源 / Dirac Live / 总静音）".into(),
            brands_en: "miniDSP 2x4 HD / DDRC-24 / Flex / Flex DL (10B float Biquad + 4 Presets / Source / Dirac Live / Mute)".into(),
            protocol: "USB HID 0x00 (VID 2752) · 10B Biquad + DSP".into(),
        },
        DriverBrandInfo {
            id: "usb_serial".into(),
            name: "USB Serial (JDS Labs / FiiO DSP)".into(),
            brands_zh: "JDS Labs Element IV (12段 JSON RPC)、飞傲 USB DSP 串口小尾巴 (0x1A86:0x55D3)".into(),
            brands_en: "JDS Labs Element IV (12B JSON RPC), FiiO USB DSP serial dongle (0x1A86:0x55D3)".into(),
            protocol: "USB Serial CDC-ACM · 12B / 10B PEQ".into(),
        },
        DriverBrandInfo {
            id: "bluetooth_spp".into(),
            name: "Bluetooth SPP Headphones".into(),
            brands_zh: "天使吉米 RITA / RITA AT / 初音版 (12段) / SOVA (9段) / REVO (8段) / MINO 系列 (10段) / ECHO (5段 GAIA)、水月雨 Edge (5段)、飞傲 EH11/EH13 (10段)、Nothing Headphone (1) (8段槽5)、EarFun Tune Pro (只写10段)、漫步者 W830NB (只写4段)".into(),
            brands_en: "Tanchjim RITA / RITA AT / Miku (12B) / SOVA (9B) / REVO (8B) / MINO series (10B) / ECHO (5B GAIA), Moondrop Edge (5B), FiiO EH11/EH13 (10B), Nothing Headphone (1) (8B Slot 5), EarFun Tune Pro (WO 10B), Edifier W830NB (WO 4B)".into(),
            protocol: "Classic Bluetooth SPP · Dynamic COM Lookup".into(),
        },
        DriverBrandInfo {
            id: "bluetooth_ble".into(),
            name: "Bluetooth LE GATT (WinRT)".into(),
            brands_zh: "Qudelix 5K / T71 无线 (10–20段)、飞傲 EH11/EH13 BLE (10段)、Audeze Maxwell 蓝牙 (10段)、WalkPlay BLE 小尾巴 (只写8段 + 滤波/增益/ENC)".into(),
            brands_en: "Qudelix 5K / T71 BLE (10–20B), FiiO EH11/EH13 BLE (10B), Audeze Maxwell BLE (10B), WalkPlay BLE dongles (WO 8B + Filter/Gain/ENC)".into(),
            protocol: "Windows WinRT BLE GATT · Zero 3rd-Party Driver".into(),
        },
        DriverBrandInfo {
            id: "equalizer_apo".into(),
            name: "Equalizer APO (Soft EQ)".into(),
            brands_zh: "所有无硬件 EQ 的 Windows 播放设备（纯解码、NK1 Max、蓝牙、板载声卡与音箱）".into(),
            brands_en: "All Windows playback endpoints without hardware EQ (pure DACs, dongles, Bluetooth, speakers)".into(),
            protocol: "Windows APO Bridge · 10B PEQ (Shared Mode)".into(),
        },
    ];

    AppDiagnostics {
        app_version: app.package_info().version.to_string(),
        data_dir: storage::app_data_dir().display().to_string(),
        single_instance_active: state.single_instance_active,
        supported_drivers,
        devices,
        recent_logs: logger::recent_entries(40),
    }
}

#[tauri::command]
pub async fn get_device_image(
    vid: Option<u16>,
    pid: Option<u16>,
    device_name: String,
) -> Result<DeviceImageResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        device_images::resolve_device_image(vid, pid, &device_name)
    })
    .await
    .map_err(|e| format!("Device image task failed: {e}"))
}

#[tauri::command]
pub async fn set_custom_device_image(
    state: State<'_, AppState>,
    vid: Option<u16>,
    pid: Option<u16>,
    device_name: String,
    file_token: String,
) -> Result<DeviceImageResult, String> {
    let valid =
        consume_authorized_path(&state, &file_token, FileGrantPurpose::SetCustomDeviceImage)?;
    tauri::async_runtime::spawn_blocking(move || {
        device_images::save_custom_device_image(vid, pid, &device_name, &valid)
    })
    .await
    .map_err(|e| format!("Save custom device image failed: {e}"))?
}

#[tauri::command]
pub async fn clear_custom_device_image(
    vid: Option<u16>,
    pid: Option<u16>,
    device_name: String,
) -> Result<DeviceImageResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        device_images::clear_custom_device_image(vid, pid, &device_name)
    })
    .await
    .map_err(|e| format!("Clear custom device image failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::validate_user_file_path;

    #[test]
    fn validates_user_file_paths_and_rejects_traversal_and_unc() {
        assert!(validate_user_file_path(r"C:\Users\test\curve.txt", &["txt", "csv"]).is_ok());
        assert!(validate_user_file_path(r"C:\Users\test\card.PNG", &["png"]).is_ok());
        assert!(validate_user_file_path(r"\\server\share\curve.txt", &["txt"]).is_err());
        assert!(validate_user_file_path(r"\\.\PhysicalDrive0", &["txt"]).is_err());
        assert!(validate_user_file_path(r"C:\Users\..\Windows\win.txt", &["txt"]).is_err());
        assert!(validate_user_file_path(r"C:\Users\test\evil.exe", &["txt", "csv"]).is_err());
        assert!(validate_user_file_path("relative.txt", &["txt"]).is_err());
        assert!(validate_user_file_path("", &["txt"]).is_err());
    }
}
