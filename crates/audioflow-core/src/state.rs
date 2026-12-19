use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard, Weak};
use std::time::{Duration, Instant};

use crate::audio_win;
use crate::drivers::{DacDriver, DriverRegistry};
use crate::events::EventHub;
use crate::model::{
    effective_system_volume, AppSettings, AudioFormat, ConfigBackup, DriverCapabilities, GainMode,
    HardwareControlsPatch, HardwareSnapshot, HardwareState, PeqBand, ProfileApplyResult,
    SceneProfile, UnifiedDevice, UpdateCheckResult,
};
use crate::soft_eq;
use crate::storage;

pub fn lock_unpoison<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn read_unpoison<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|error| error.into_inner())
}

fn write_unpoison<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(|error| error.into_inner())
}

fn commit_with_rollback<A, P, R>(
    apply_runtime: A,
    persist: P,
    rollback_runtime: R,
) -> Result<(), String>
where
    A: FnOnce() -> Result<(), String>,
    P: FnOnce() -> Result<(), String>,
    R: FnOnce() -> Result<(), String>,
{
    apply_runtime()?;
    if let Err(save_error) = persist() {
        return match rollback_runtime() {
            Ok(()) => Err(save_error),
            Err(rollback_error) => Err(format!(
                "{save_error}; additionally failed to restore runtime configuration: {rollback_error}"
            )),
        };
    }
    Ok(())
}

fn validate_peq_parameters(global_gain_db: f32, bands: &[PeqBand]) -> Result<(), String> {
    if !global_gain_db.is_finite()
        || bands
            .iter()
            .any(|band| !band.freq.is_finite() || !band.gain.is_finite() || !band.q.is_finite())
    {
        return Err("Invalid non-finite PEQ parameter".to_string());
    }
    Ok(())
}

#[derive(Default)]
struct DeviceIoCoordinator {
    topology: RwLock<()>,
    endpoints: Mutex<HashMap<String, Weak<Mutex<()>>>>,
}

impl DeviceIoCoordinator {
    fn begin_endpoint(&self, endpoint_id: &str) -> (RwLockReadGuard<'_, ()>, Arc<Mutex<()>>) {
        let topology = read_unpoison(&self.topology);
        let mut endpoints = lock_unpoison(&self.endpoints);
        let lock = endpoints
            .get(endpoint_id)
            .and_then(Weak::upgrade)
            .unwrap_or_else(|| {
                endpoints.retain(|_, lock| lock.strong_count() > 0);
                let lock = Arc::new(Mutex::new(()));
                endpoints.insert(endpoint_id.to_string(), Arc::downgrade(&lock));
                lock
            });
        (topology, lock)
    }

    fn begin_topology_change(&self) -> RwLockWriteGuard<'_, ()> {
        write_unpoison(&self.topology)
    }
}

pub struct ResolvedDriver {
    pub driver: Arc<dyn DacDriver>,
    pub hid_path: String,
    pub caps: DriverCapabilities,
    pub peq_slot: u8,
}

fn hardware_states_match_for_sync(current: &HardwareState, actual: &HardwareState) -> bool {
    let mic_matches = match (current.mic_gain_db, actual.mic_gain_db) {
        (Some(a), Some(b)) => (a - b).abs() < 0.05,
        (None, None) => true,
        _ => false,
    };
    current.peq_slot == actual.peq_slot
        && current.peq_enabled == actual.peq_enabled
        && (current.global_gain_db - actual.global_gain_db).abs() <= 0.05
        && current.gain_mode == actual.gain_mode
        && current.dac_filter == actual.dac_filter
        && current.dac_work_mode == actual.dac_work_mode
        && current.dac_balance == actual.dac_balance
        && mic_matches
        && current.led_enabled == actual.led_enabled
        && current.dre_enabled == actual.dre_enabled
        && current.depop_enabled == actual.depop_enabled
        && current.extra_values == actual.extra_values
        && current.bands.len() == actual.bands.len()
        && current.bands.iter().zip(&actual.bands).all(|(a, b)| {
            a.index == b.index
                && a.enabled == b.enabled
                && a.filter_type == b.filter_type
                && (a.freq - b.freq).abs() <= 0.5
                && (a.gain - b.gain).abs() <= 0.05
                && (a.q - b.q).abs() <= 0.02
        })
}

/// Per-endpoint epoch tracker guaranteeing latest-wins ordering for PEQ RAM previews
/// and discarding stale in-flight writes after Flash commits, toggles, slot switches, or device switches.
#[derive(Debug, Default)]
pub struct PeqEpochTracker {
    /// endpoint_id (lowercased) -> (server_epoch, latest_client_gen)
    inner: Mutex<HashMap<String, (u64, u64)>>,
}

impl PeqEpochTracker {
    pub fn register_ram_write(
        &self,
        endpoint_id: &str,
        client_gen: Option<u64>,
    ) -> Option<(u64, u64)> {
        let key = endpoint_id.to_ascii_lowercase();
        let mut guard = lock_unpoison(&self.inner);
        let entry = guard.entry(key).or_insert((0, 0));
        let gen = match client_gen {
            Some(g) => {
                if g < entry.1 {
                    return None;
                }
                entry.1 = g;
                g
            }
            None => {
                entry.1 = entry.1.wrapping_add(1);
                entry.1
            }
        };
        Some((entry.0, gen))
    }

    pub fn is_ram_write_current(
        &self,
        endpoint_id: &str,
        expected_server_epoch: u64,
        client_gen: u64,
    ) -> bool {
        let key = endpoint_id.to_ascii_lowercase();
        let guard = lock_unpoison(&self.inner);
        guard
            .get(&key)
            .map(|&(epoch, latest_gen)| epoch == expected_server_epoch && latest_gen == client_gen)
            .unwrap_or(false)
    }

    pub fn invalidate_endpoint(&self, endpoint_id: &str) -> u64 {
        let key = endpoint_id.to_ascii_lowercase();
        let mut guard = lock_unpoison(&self.inner);
        let entry = guard.entry(key).or_insert((0, 0));
        entry.0 = entry.0.wrapping_add(1);
        entry.0
    }
}

/// Explicit purpose binding for one-time file path authorization tokens issued by native OS dialogs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileGrantPurpose {
    ImportAutoEq,
    ExportAutoEq,
    ImportBackup,
    ExportBackup,
    InstallSoftEqExe,
    ReadFrText,
    SaveSharePng,
    SetCustomDeviceImage,
}

impl FileGrantPurpose {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "import_autoeq" => Ok(Self::ImportAutoEq),
            "export_autoeq" => Ok(Self::ExportAutoEq),
            "import_backup" => Ok(Self::ImportBackup),
            "export_backup" => Ok(Self::ExportBackup),
            "install_soft_eq" => Ok(Self::InstallSoftEqExe),
            "read_fr_text" => Ok(Self::ReadFrText),
            "save_share_png" => Ok(Self::SaveSharePng),
            "custom_device_image" => Ok(Self::SetCustomDeviceImage),
            _ => Err(format!("Unsupported file dialog purpose: {raw}")),
        }
    }

    pub fn is_save_dialog(self) -> bool {
        matches!(
            self,
            Self::ExportAutoEq | Self::ExportBackup | Self::SaveSharePng
        )
    }

    pub fn filter_spec(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Self::ImportAutoEq => ("AutoEQ / Equalizer APO", &["txt", "csv"]),
            Self::ExportAutoEq => ("Equalizer APO", &["txt"]),
            Self::ImportBackup | Self::ExportBackup => ("AudioFlow Backup", &["json"]),
            Self::InstallSoftEqExe => ("Equalizer APO Installer", &["exe"]),
            Self::ReadFrText => (
                "Frequency Response (CSV / TXT)",
                &["csv", "txt", "tsv", "frd"],
            ),
            Self::SaveSharePng => ("PNG Image", &["png"]),
            Self::SetCustomDeviceImage => ("Image", &["png", "jpg", "jpeg", "webp"]),
        }
    }
}

struct FilePathGrant {
    purpose: FileGrantPurpose,
    path: PathBuf,
    expires_at: Instant,
}

/// Issues short-lived, purpose-bound, single-use tokens for paths returned by native OS file dialogs
/// so frontend IPCs cannot read or write arbitrary paths without user dialog authorization.
#[derive(Default)]
pub struct FilePathGrantStore {
    inner: Mutex<HashMap<String, FilePathGrant>>,
}

impl FilePathGrantStore {
    const TTL: Duration = Duration::from_secs(10 * 60);
    const MAX_GRANTS: usize = 64;

    fn generate_token() -> String {
        let mut bytes = [0u8; 16];
        #[cfg(windows)]
        {
            use windows::Win32::Security::Cryptography::{
                BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            };
            let ok = unsafe {
                BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG).is_ok()
            };
            if !ok {
                Self::fallback_entropy(&mut bytes);
            }
        }
        #[cfg(not(windows))]
        {
            Self::fallback_entropy(&mut bytes);
        }
        let mut hex = String::with_capacity(32);
        for b in bytes {
            use std::fmt::Write as _;
            let _ = write!(hex, "{b:02x}");
        }
        hex
    }

    fn fallback_entropy(bytes: &mut [u8; 16]) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(1);
        let c = COUNTER.fetch_add(1, Ordering::Relaxed);
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        bytes[..8].copy_from_slice(&t.to_le_bytes());
        bytes[8..].copy_from_slice(&c.to_le_bytes());
    }

    pub fn issue(&self, purpose: FileGrantPurpose, path: PathBuf) -> String {
        self.issue_with_ttl(purpose, path, Self::TTL)
    }

    pub(crate) fn issue_with_ttl(
        &self,
        purpose: FileGrantPurpose,
        path: PathBuf,
        ttl: Duration,
    ) -> String {
        let now = Instant::now();
        let token = Self::generate_token();
        let mut guard = lock_unpoison(&self.inner);
        guard.retain(|_, g| g.expires_at > now);
        if guard.len() >= Self::MAX_GRANTS {
            if let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, g)| g.expires_at)
                .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest_key);
            }
        }
        guard.insert(
            token.clone(),
            FilePathGrant {
                purpose,
                path,
                expires_at: now + ttl,
            },
        );
        token
    }

    pub fn consume(
        &self,
        token: &str,
        expected_purpose: FileGrantPurpose,
    ) -> Result<PathBuf, String> {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            return Err("Missing file authorization token".to_string());
        }
        let now = Instant::now();
        let mut guard = lock_unpoison(&self.inner);
        guard.retain(|_, g| g.expires_at > now);
        let Some(grant) = guard.remove(trimmed) else {
            return Err(
                "File authorization token is invalid, expired, or already used".to_string(),
            );
        };
        if grant.purpose != expected_purpose {
            return Err("File authorization token does not match requested operation".to_string());
        }
        Ok(grant.path)
    }
}

pub struct AppState {
    pub registry: DriverRegistry,
    refresh_lock: Mutex<()>,
    device_io: DeviceIoCoordinator,
    pub devices: Mutex<Vec<UnifiedDevice>>,
    pub selected_endpoint: Mutex<Option<String>>,
    pub settings: Mutex<AppSettings>,
    pub profiles: Mutex<Vec<SceneProfile>>,
    pub soft_eq_store: Mutex<HashMap<String, soft_eq::SoftEqEntry>>,
    pub soft_eq_installing: AtomicBool,
    pub soft_eq_cancel: AtomicBool,
    pub latest_update: Mutex<Option<UpdateCheckResult>>,
    pub app_updating: AtomicBool,
    pub autoeq_index: Mutex<Vec<crate::autoeq_online::AutoEqIndexEntry>>,
    pub peq_epochs: PeqEpochTracker,
    live_sync_last: Mutex<HashMap<String, Instant>>,
    full_live_sync_last: Mutex<HashMap<String, Instant>>,
    live_sync_idle: Mutex<HashMap<String, u8>>,
    live_sync_boost_until: Mutex<HashMap<String, Instant>>,
    live_sync_window_visible: AtomicBool,
    pub file_grants: FilePathGrantStore,
    pub process_switch: Mutex<crate::process_watcher::ProcessAutoSwitchState>,
    pub start_minimized: bool,
    pub single_instance_active: bool,
    pub tray_available: AtomicBool,
    pub shown_once: AtomicBool,
    pub startup_scan_complete: AtomicBool,
    pub events: Arc<EventHub>,
}

impl AppState {
    pub fn new(cli_minimized: bool, single_instance_active: bool) -> Self {
        let settings = storage::load_settings();
        let profiles = storage::load_profiles();
        let soft_eq_store = soft_eq::load_store();
        let start_minimized = cli_minimized || settings.start_to_tray;
        Self {
            registry: DriverRegistry::new(),
            refresh_lock: Mutex::new(()),
            device_io: DeviceIoCoordinator::default(),
            devices: Mutex::new(Vec::new()),
            selected_endpoint: Mutex::new(None),
            settings: Mutex::new(settings),
            profiles: Mutex::new(profiles),
            soft_eq_store: Mutex::new(soft_eq_store),
            soft_eq_installing: AtomicBool::new(false),
            soft_eq_cancel: AtomicBool::new(false),
            latest_update: Mutex::new(None),
            app_updating: AtomicBool::new(false),
            autoeq_index: Mutex::new(crate::autoeq_online::load_cached_index().entries),
            peq_epochs: PeqEpochTracker::default(),
            live_sync_last: Mutex::new(HashMap::new()),
            full_live_sync_last: Mutex::new(HashMap::new()),
            live_sync_idle: Mutex::new(HashMap::new()),
            live_sync_boost_until: Mutex::new(HashMap::new()),
            live_sync_window_visible: AtomicBool::new(!start_minimized),
            file_grants: FilePathGrantStore::default(),
            process_switch: Mutex::new(crate::process_watcher::ProcessAutoSwitchState::default()),
            start_minimized,
            single_instance_active,
            tray_available: AtomicBool::new(false),
            shown_once: AtomicBool::new(false),
            startup_scan_complete: AtomicBool::new(false),
            events: Arc::new(EventHub::new()),
        }
    }

    pub fn save_profile(&self, mut profile: SceneProfile) -> Result<Vec<SceneProfile>, String> {
        storage::sanitize_profile(&mut profile);
        let mut profiles = lock_unpoison(&self.profiles);
        let mut next = profiles.clone();
        if profile.auto_apply_on_connect {
            if let Some(device_key) = profile.device_key.as_deref() {
                for existing in &mut next {
                    if existing.id != profile.id
                        && existing.device_key.as_deref() == Some(device_key)
                    {
                        existing.auto_apply_on_connect = false;
                    }
                }
            }
        }
        if let Some(existing) = next.iter_mut().find(|existing| existing.id == profile.id) {
            *existing = profile;
        } else {
            next.push(profile);
        }
        storage::save_profiles(&next)?;
        *profiles = next.clone();
        Ok(next)
    }

    pub fn delete_profile(&self, profile_id: &str) -> Result<Vec<SceneProfile>, String> {
        let mut profiles = lock_unpoison(&self.profiles);
        let mut next = profiles.clone();
        next.retain(|profile| profile.id != profile_id);
        storage::save_profiles(&next)?;
        *profiles = next.clone();
        Ok(next)
    }

    pub fn import_backup(&self, mut backup: ConfigBackup) -> Result<ConfigBackup, String> {
        storage::sanitize_settings(&mut backup.settings);
        for profile in &mut backup.profiles {
            storage::sanitize_profile(profile);
        }
        let mut settings = lock_unpoison(&self.settings);
        let mut profiles = lock_unpoison(&self.profiles);
        backup.settings.window_bounds = settings.window_bounds;
        storage::restore_backup_files(&backup.settings, &backup.profiles)?;
        *settings = backup.settings.clone();
        *profiles = backup.profiles.clone();
        Ok(backup)
    }

    /// Re-enumerates Windows audio endpoints and pairs them with HID DAC interfaces.
    /// When `reprobe_hid` is `false`, already-connected devices reuse their cached hardware state
    /// so background Windows audio notifications never clobber an active RAM PEQ preview.
    pub fn refresh_devices_internal(
        &self,
        reprobe_hid: bool,
    ) -> Result<Vec<UnifiedDevice>, String> {
        let _topology_change = self.device_io.begin_topology_change();
        self.refresh_devices_internal_locked(reprobe_hid)
    }

    fn refresh_devices_internal_locked(
        &self,
        reprobe_hid: bool,
    ) -> Result<Vec<UnifiedDevice>, String> {
        let _scan_guard = lock_unpoison(&self.refresh_lock);
        if reprobe_hid {
            audio_win::invalidate_format_cache(None);
        }
        let allowed_containers = audio_win::enumerate_render_endpoint_containers();
        let (endpoints_res, hids, engine) = std::thread::scope(|scope| {
            let h_ep = scope.spawn(audio_win::enumerate_render_endpoints);
            let h_ctrl = scope.spawn(|| {
                crate::drivers::enumerate_all_control_devices_for_containers(
                    allowed_containers.as_ref(),
                )
            });
            let h_eng = scope.spawn(soft_eq::detect_engine_status);
            (
                h_ep.join()
                    .unwrap_or_else(|_| Err("Audio endpoint scan worker panicked".into())),
                h_ctrl.join().unwrap_or_default(),
                h_eng.join().unwrap_or_else(|_| soft_eq::detect_engine_status()),
            )
        });
        let endpoints = endpoints_res?;

        let prev_hw_by_path: HashMap<String, HardwareState> = lock_unpoison(&self.devices)
            .iter()
            .filter_map(|d| {
                let keep = !reprobe_hid
                    || d.capabilities
                        .as_ref()
                        .map(|c| c.write_only)
                        .unwrap_or(false);
                if !keep {
                    return None;
                }
                Some((
                    d.hid_path.as_ref()?.to_ascii_lowercase(),
                    d.hardware.clone()?,
                ))
            })
            .collect();

        let mut matched_hids: Vec<_> = hids
            .into_iter()
            .filter_map(|h| {
                let (drv, caps) = self.registry.match_device(&h)?;
                Some((h, drv, caps))
            })
            .collect();
        // Prefer dedicated Vendor-Defined HID usage pages (0xFF00..=0xFFFF) over shared
        // Consumer+Vendor collections (0x000C) when a single physical DAC exposes both.
        matched_hids.sort_by_key(|(h, _, _)| !(h.usage_page >= 0xFF00));

        let soft_store = lock_unpoison(&self.soft_eq_store).clone();
        let mut used_hid_paths = HashSet::new();
        let mut unified = Vec::with_capacity(endpoints.len());

        for ep in endpoints {
            // 1. Prefer exact Windows PnP ContainerId match (1:1 physical USB device)
            let matched_idx = ep
                .container_id
                .as_deref()
                .and_then(|cid| {
                    matched_hids.iter().position(|(h, _, _)| {
                        !used_hid_paths.contains(&h.path) && h.container_id.as_deref() == Some(cid)
                    })
                })
                // 2. Fallback: product name match only when at least one side lacks a ContainerId
                //    (MIDI / Serial / Bluetooth SPP / BLE) so two distinct physical USB devices never cross-pair.
                .or_else(|| {
                    let ep_norm = clean_endpoint_name(&ep.name).to_ascii_lowercase();
                    let ep_lower = ep.name.to_ascii_lowercase();
                    matched_hids.iter().position(|(h, _, _)| {
                        if used_hid_paths.contains(&h.path) {
                            return false;
                        }
                        if ep.container_id.is_some() && h.container_id.is_some() {
                            return false;
                        }
                        let Some(prod) = h.product.as_deref() else {
                            return false;
                        };
                        let p_lower = prod.trim().to_ascii_lowercase();
                        if p_lower.len() < 3 {
                            return false;
                        }
                        // Strip trailing serial/instance parens like "ADI-2 DAC (52401234)" -> "adi-2 dac"
                        let p_base = p_lower.split('(').next().unwrap_or(&p_lower).trim();
                        ep_lower.contains(&p_lower)
                            || (!p_base.is_empty()
                                && p_base.len() >= 4
                                && ep_lower.contains(p_base))
                            || (ep_norm.len() >= 4 && p_lower.contains(&ep_norm))
                    })
                });

            let (
                vid,
                pid,
                manufacturer,
                product,
                serial,
                hid_path,
                capabilities,
                hardware,
                soft_eq_status,
            ) = if let Some(idx) = matched_idx {
                let (h, drv, caps) = &matched_hids[idx];
                used_hid_paths.insert(h.path.clone());
                let hw_state = prev_hw_by_path
                    .get(&h.path.to_ascii_lowercase())
                    .cloned()
                    .or_else(|| {
                        let lock = self.registry.device_lock(&h.path);
                        let _guard = lock_unpoison(&lock);
                        drv.read_state(&h.path, caps).ok()
                    });
                (
                    Some(h.vid),
                    Some(h.pid),
                    h.manufacturer.clone(),
                    h.product.clone(),
                    h.serial.clone(),
                    Some(h.path.clone()),
                    Some(caps.clone()),
                    hw_state,
                    None,
                )
            } else {
                let soft_status = soft_eq::detect_endpoint_status(&ep.id, engine.installed);
                if soft_status.endpoint_enabled {
                    let hw_state = soft_eq::extract_endpoint_guid(&ep.id)
                        .and_then(|g| soft_store.get(&g))
                        .map(soft_eq::entry_to_hardware_state)
                        .unwrap_or_else(soft_eq::default_hardware_state);
                    (
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                        Some(soft_eq::soft_eq_capabilities()),
                        Some(hw_state),
                        Some(soft_status),
                    )
                } else {
                    (
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                        Some(soft_status),
                    )
                }
            };

            let device_key = match (&vid, &pid, &serial) {
                (Some(v), Some(p), Some(s)) if !s.is_empty() => format!("{v:04x}:{p:04x}:{s}"),
                (Some(v), Some(p), _) => format!("{v:04x}:{p:04x}"),
                _ => ep.id.clone(),
            };

            let art_kind = if let Some(idx) = matched_idx {
                let (h, drv, _) = &matched_hids[idx];
                crate::device_db::resolve_artwork_kind(
                    Some(h),
                    Some(drv.id()),
                    &ep.name,
                    ep.form_factor,
                )
            } else {
                crate::device_db::resolve_artwork_kind(None, None, &ep.name, ep.form_factor)
            };

            let display_name = simplify_device_name(
                &ep.name,
                vid,
                pid,
                manufacturer.as_deref(),
                product.as_deref(),
            );

            unified.push(UnifiedDevice {
                device_key,
                endpoint_id: ep.id,
                name: display_name,
                is_default: ep.is_default,
                volume: ep.volume,
                muted: ep.muted,
                current_format: ep.current_format,
                supported_formats: ep.supported_formats,
                vid,
                pid,
                manufacturer,
                product,
                serial,
                hid_path,
                capabilities,
                hardware,
                soft_eq_status,
                art_kind,
            });
        }

        // Sort: hardware DACs first, then soft-EQ-enabled devices, then default device, then alphabetical
        unified.sort_by(|a, b| {
            b.is_hardware_dac()
                .cmp(&a.is_hardware_dac())
                .then_with(|| b.is_software_eq().cmp(&a.is_software_eq()))
                .then_with(|| b.is_default.cmp(&a.is_default))
                .then_with(|| {
                    a.name
                        .to_ascii_lowercase()
                        .cmp(&b.name.to_ascii_lowercase())
                })
        });

        *lock_unpoison(&self.devices) = unified.clone();

        // Keep selected endpoint valid
        {
            let mut sel = lock_unpoison(&self.selected_endpoint);
            let still_exists = sel
                .as_deref()
                .map(|id| unified.iter().any(|d| d.endpoint_id == id))
                .unwrap_or(false);
            if !still_exists {
                *sel = unified.first().map(|d| d.endpoint_id.clone());
            }
        }

        Ok(unified)
    }

    pub fn is_soft_eq_endpoint(&self, endpoint_id: &str) -> bool {
        lock_unpoison(&self.devices)
            .iter()
            .find(|d| d.endpoint_id == endpoint_id)
            .map(UnifiedDevice::is_software_eq)
            .unwrap_or(false)
    }

    fn endpoint_name_and_guid(&self, endpoint_id: &str) -> Result<(String, String, bool), String> {
        let devs = lock_unpoison(&self.devices);
        let dev = devs
            .iter()
            .find(|d| d.endpoint_id == endpoint_id)
            .ok_or_else(|| "Device not found".to_string())?;
        let guid = soft_eq::extract_endpoint_guid(&dev.endpoint_id)
            .ok_or_else(|| "Unable to extract Windows audio endpoint GUID".to_string())?;
        let cur_enabled = dev.hardware.as_ref().map(|h| h.peq_enabled).unwrap_or(true);
        Ok((dev.name.clone(), guid, cur_enabled))
    }

    fn persist_soft_eq_store(
        &self,
        store: &mut MutexGuard<'_, HashMap<String, soft_eq::SoftEqEntry>>,
        next_store: HashMap<String, soft_eq::SoftEqEntry>,
    ) -> Result<(), String> {
        let previous_store = store.clone();
        commit_with_rollback(
            || soft_eq::write_apo_files(&next_store, false),
            || soft_eq::save_store(&next_store),
            || soft_eq::write_apo_files(&previous_store, false),
        )?;
        **store = next_store;
        Ok(())
    }

    pub fn apply_soft_eq_live(
        &self,
        endpoint_id: &str,
        global_gain_db: f32,
        bands: &[PeqBand],
        epoch_guard: Option<(u64, u64)>,
    ) -> Result<bool, String> {
        let (device_name, guid, cur_enabled) = self.endpoint_name_and_guid(endpoint_id)?;
        // Hold the committed store lock across the file write so concurrent commits serialize,
        // without mutating `self.soft_eq_store` — uncommitted live previews must not leak into
        // `refresh_devices_internal` or `set_soft_eq_enabled` before an explicit save.
        let store = lock_unpoison(&self.soft_eq_store);
        if let Some((expected_epoch, client_gen)) = epoch_guard {
            if !self
                .peq_epochs
                .is_ram_write_current(endpoint_id, expected_epoch, client_gen)
            {
                return Ok(false);
            }
        }
        let mut preview_store = store.clone();
        preview_store.insert(
            guid.clone(),
            soft_eq::SoftEqEntry {
                device_name,
                endpoint_guid: guid,
                enabled: cur_enabled,
                global_gain_db: if global_gain_db.is_finite() {
                    global_gain_db.clamp(-12.0, 12.0)
                } else {
                    0.0
                },
                bands: soft_eq::normalize_bands(bands),
            },
        );
        soft_eq::write_apo_files(&preview_store, false)?;
        Ok(true)
    }

    pub fn commit_soft_eq(
        &self,
        endpoint_id: &str,
        enabled: bool,
        global_gain_db: f32,
        bands: Vec<PeqBand>,
    ) -> Result<(), String> {
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        let (device_name, guid, _) = self.endpoint_name_and_guid(endpoint_id)?;
        let norm_bands = soft_eq::normalize_bands(&bands);
        let gain = if global_gain_db.is_finite() {
            global_gain_db.clamp(-12.0, 12.0)
        } else {
            0.0
        };
        {
            let mut store = lock_unpoison(&self.soft_eq_store);
            let mut next_store = store.clone();
            next_store.insert(
                guid.clone(),
                soft_eq::SoftEqEntry {
                    device_name,
                    endpoint_guid: guid,
                    enabled,
                    global_gain_db: gain,
                    bands: norm_bands.clone(),
                },
            );
            self.persist_soft_eq_store(&mut store, next_store)?;
        }
        self.mutate_device(endpoint_id, |d| {
            if let Some(hw) = d.hardware.as_mut() {
                hw.peq_enabled = enabled;
                hw.global_gain_db = gain;
                hw.bands = norm_bands;
            }
        });
        Ok(())
    }

    pub fn set_soft_eq_enabled(&self, endpoint_id: &str, enabled: bool) -> Result<(), String> {
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        let (device_name, guid, _) = self.endpoint_name_and_guid(endpoint_id)?;
        let (cur_gain, cur_bands) = lock_unpoison(&self.devices)
            .iter()
            .find(|d| d.endpoint_id == endpoint_id)
            .and_then(|d| d.hardware.as_ref())
            .map(|h| (h.global_gain_db, h.bands.clone()))
            .unwrap_or_else(|| (0.0, soft_eq::default_soft_eq_bands()));
        {
            let mut store = lock_unpoison(&self.soft_eq_store);
            let mut next_store = store.clone();
            let entry = next_store
                .entry(guid.clone())
                .or_insert_with(|| soft_eq::SoftEqEntry {
                    device_name: device_name.clone(),
                    endpoint_guid: guid.clone(),
                    enabled,
                    global_gain_db: if cur_gain.is_finite() {
                        cur_gain.clamp(-12.0, 12.0)
                    } else {
                        0.0
                    },
                    bands: soft_eq::normalize_bands(&cur_bands),
                });
            entry.device_name = device_name;
            entry.enabled = enabled;
            self.persist_soft_eq_store(&mut store, next_store)?;
        }
        self.mutate_device(endpoint_id, |d| {
            if let Some(hw) = d.hardware.as_mut() {
                hw.peq_enabled = enabled;
            }
        });
        Ok(())
    }

    pub fn resolve_driver(&self, endpoint_id: &str) -> Result<ResolvedDriver, String> {
        let devs = lock_unpoison(&self.devices);
        let dev = devs
            .iter()
            .find(|d| d.endpoint_id == endpoint_id)
            .ok_or_else(|| "Device not found".to_string())?;
        let hid_path = dev
            .hid_path
            .clone()
            .ok_or_else(|| "Device has no hardware control interface".to_string())?;
        let caps = dev
            .capabilities
            .clone()
            .ok_or_else(|| "No hardware driver matched for device".to_string())?;
        let driver = self
            .registry
            .by_id(&caps.driver_id)
            .ok_or_else(|| format!("Driver {} unavailable", caps.driver_id))?;
        let peq_slot = dev.hardware.as_ref().map(|h| h.peq_slot).unwrap_or(0);
        Ok(ResolvedDriver {
            driver,
            hid_path,
            caps,
            peq_slot,
        })
    }

    pub fn mutate_device<F>(&self, endpoint_id: &str, f: F)
    where
        F: FnOnce(&mut UnifiedDevice),
    {
        if let Some(d) = lock_unpoison(&self.devices)
            .iter_mut()
            .find(|d| d.endpoint_id == endpoint_id)
        {
            f(d);
        }
    }

    pub fn set_endpoint_audio_state(
        &self,
        endpoint_id: &str,
        volume: f32,
        muted: bool,
    ) -> Result<(f32, bool), String> {
        let (_topology, endpoint_lock) = self.device_io.begin_endpoint(endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);
        if !volume.is_finite() {
            return Err("Invalid non-finite volume value".to_string());
        }
        let (is_hardware_dac, current_volume, current_muted) = lock_unpoison(&self.devices)
            .iter()
            .find(|device| device.endpoint_id == endpoint_id)
            .map(|device| (device.is_hardware_dac(), device.volume, device.muted))
            .ok_or_else(|| "Device not found".to_string())?;
        let target_volume =
            effective_system_volume(volume, is_hardware_dac, &lock_unpoison(&self.settings));
        let mut changed = false;

        if (current_volume - target_volume).abs() >= 0.0001 {
            audio_win::set_endpoint_volume(endpoint_id, target_volume)?;
            self.mutate_device(endpoint_id, |device| device.volume = target_volume);
            changed = true;
        }
        if current_muted != muted {
            audio_win::set_endpoint_mute(endpoint_id, muted)?;
            self.mutate_device(endpoint_id, |device| device.muted = muted);
            changed = true;
        }
        if changed {
            self.mark_manual_device_change(endpoint_id);
        }
        Ok((target_volume, muted))
    }

    pub fn set_live_sync_window_visible(&self, visible: bool) {
        let was_visible = self
            .live_sync_window_visible
            .swap(visible, std::sync::atomic::Ordering::AcqRel);
        if visible && !was_visible {
            lock_unpoison(&self.live_sync_last).clear();
            lock_unpoison(&self.full_live_sync_last).clear();
        }
    }

    fn record_live_sync_result(&self, endpoint_id: &str, changed: bool, now: Instant) {
        let mut idle = lock_unpoison(&self.live_sync_idle);
        if changed {
            idle.insert(endpoint_id.to_string(), 0);
            lock_unpoison(&self.live_sync_boost_until)
                .insert(endpoint_id.to_string(), now + Duration::from_secs(10));
        } else {
            let count = idle.get(endpoint_id).copied().unwrap_or(0).saturating_add(1);
            idle.insert(endpoint_id.to_string(), count);
        }
    }

    fn adaptive_live_interval(
        base: Duration,
        selected: bool,
        idle_polls: u8,
        boosted: bool,
    ) -> Duration {
        let scaled = |multiplier: u64, cap_ms: u64| {
            Duration::from_millis(
                (base.as_millis() as u64)
                    .saturating_mul(multiplier)
                    .min(cap_ms),
            )
        };
        if !selected {
            return scaled(4, 60_000);
        }
        if boosted {
            let accelerated = Duration::from_millis((base.as_millis() as u64 / 2).max(400));
            if base > Duration::from_secs(2) {
                return accelerated.max(Duration::from_millis(1800));
            }
            return accelerated;
        }
        if idle_polls >= 12 {
            return Duration::from_millis(scaled(3, 12_000).as_millis() as u64 / 2);
        }
        base
    }

    /// Background reconciliation for all readable hardware adapters. Fast
    /// control snapshots are driver-overridable, while full readbacks cover
    /// PEQ, vendor-specific extras, and the generic fallback for other drivers.
    pub fn sync_live_hardware(&self) -> usize {
        if !self
            .live_sync_window_visible
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return 0;
        }
        let selected_endpoint = lock_unpoison(&self.selected_endpoint).clone();
        let endpoints: Vec<String> = lock_unpoison(&self.devices)
            .iter()
            .filter(|device| {
                device.hardware.is_some()
                    && device.capabilities.as_ref().is_some_and(|caps| {
                        !caps.write_only && caps.driver_id != "soft_eq"
                    })
            })
            .map(|device| device.endpoint_id.clone())
            .collect();
        {
            let active: HashSet<&str> = endpoints.iter().map(String::as_str).collect();
            lock_unpoison(&self.live_sync_last).retain(|id, _| active.contains(id.as_str()));
            lock_unpoison(&self.full_live_sync_last)
                .retain(|id, _| active.contains(id.as_str()));
            lock_unpoison(&self.live_sync_idle).retain(|id, _| active.contains(id.as_str()));
            lock_unpoison(&self.live_sync_boost_until)
                .retain(|id, _| active.contains(id.as_str()));
        }

        let mut changed_count = 0;
        for endpoint_id in endpoints {
            let Ok(resolved) = self.resolve_driver(&endpoint_id) else {
                continue;
            };
            let now = Instant::now();
            let selected = selected_endpoint.as_deref() == Some(endpoint_id.as_str());
            let idle_polls = lock_unpoison(&self.live_sync_idle)
                .get(&endpoint_id)
                .copied()
                .unwrap_or(0);
            let boosted = lock_unpoison(&self.live_sync_boost_until)
                .get(&endpoint_id)
                .is_some_and(|until| *until > now);
            let live_interval = Self::adaptive_live_interval(
                resolved.driver.live_sync_interval(),
                selected,
                idle_polls,
                boosted,
            );
            let live_due = !lock_unpoison(&self.live_sync_last)
                .get(&endpoint_id)
                .is_some_and(|at| now.duration_since(*at) < live_interval);
            if !live_due {
                continue;
            }

            let full_due = resolved.driver.full_live_sync_interval().is_some_and(|interval| {
                let interval =
                    Self::adaptive_live_interval(interval, selected, idle_polls, boosted);
                !lock_unpoison(&self.full_live_sync_last)
                    .get(&endpoint_id)
                    .is_some_and(|at| now.duration_since(*at) < interval)
            });

            let device_lock = self.registry.device_lock(&resolved.hid_path);
            let _device_guard = match device_lock.try_lock() {
                Ok(guard) => guard,
                Err(std::sync::TryLockError::WouldBlock) => continue,
                Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            };
            lock_unpoison(&self.live_sync_last).insert(endpoint_id.clone(), now);
            if full_due {
                lock_unpoison(&self.full_live_sync_last).insert(endpoint_id.clone(), now);
            }

            if full_due {
                if let Ok(actual) = resolved.driver.read_state(&resolved.hid_path, &resolved.caps)
                {
                    let changed = {
                        let mut devices = lock_unpoison(&self.devices);
                        let Some(hardware) = devices
                            .iter_mut()
                            .find(|device| device.endpoint_id == endpoint_id)
                            .and_then(|device| device.hardware.as_mut())
                        else {
                            continue;
                        };
                        if hardware_states_match_for_sync(hardware, &actual) {
                            false
                        } else {
                            *hardware = actual.clone();
                            true
                        }
                    };
                    if changed {
                        changed_count += 1;
                        self.record_live_sync_result(&endpoint_id, true, now);
                        self.events.emit(crate::events::CoreEvent::HardwareSynced {
                            endpoint_id,
                            hardware: actual,
                            full: true,
                        });
                    } else {
                        self.record_live_sync_result(&endpoint_id, false, now);
                    }
                    continue;
                }
            }

            let Some(patch) = resolved
                .driver
                .read_live_controls_snapshot(&resolved.hid_path, &resolved.caps)
            else {
                self.record_live_sync_result(&endpoint_id, false, now);
                continue;
            };
            let merged = {
                let mut devices = lock_unpoison(&self.devices);
                let Some(hardware) = devices
                    .iter_mut()
                    .find(|device| device.endpoint_id == endpoint_id)
                    .and_then(|device| device.hardware.as_mut())
                else {
                    continue;
                };
                let mut merged = hardware.clone();
                if let Some(value) = patch.gain_mode {
                    merged.gain_mode = Some(value);
                }
                if let Some(value) = patch.dac_filter {
                    merged.dac_filter = Some(value);
                }
                if let Some(value) = patch.dac_work_mode {
                    merged.dac_work_mode = Some(value);
                }
                if let Some(value) = patch.dac_balance {
                    merged.dac_balance = Some(value);
                }
                if let Some(value) = patch.mic_gain_db {
                    merged.mic_gain_db = Some(value);
                }
                if let Some(value) = patch.led_enabled {
                    merged.led_enabled = Some(value);
                }
                if let Some(value) = patch.dre_enabled {
                    merged.dre_enabled = Some(value);
                }
                if let Some(value) = patch.depop_enabled {
                    merged.depop_enabled = Some(value);
                }
                for (key, value) in patch.extra_values {
                    merged.extra_values.insert(key, value);
                }
                if hardware_states_match_for_sync(hardware, &merged) {
                    None
                } else {
                    *hardware = merged.clone();
                    Some(merged)
                }
            };
            if let Some(hardware) = merged {
                changed_count += 1;
                self.record_live_sync_result(&endpoint_id, true, now);
                self.events.emit(crate::events::CoreEvent::HardwareSynced {
                    endpoint_id,
                    hardware,
                    full: false,
                });
            } else {
                self.record_live_sync_result(&endpoint_id, false, now);
            }
        }
        changed_count
    }

    pub fn set_device_format(&self, endpoint_id: &str, format: AudioFormat) -> Result<(), String> {
        let (_topology, endpoint_lock) = self.device_io.begin_endpoint(endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);
        audio_win::set_device_format(endpoint_id, format)?;
        self.mutate_device(endpoint_id, |device| {
            device.current_format = Some(format);
        });
        self.mark_manual_device_change(endpoint_id);
        Ok(())
    }

    pub fn set_default_output(&self, endpoint_id: &str) -> Result<(), String> {
        let _topology_change = self.device_io.begin_topology_change();
        if !lock_unpoison(&self.devices)
            .iter()
            .any(|device| device.endpoint_id == endpoint_id)
        {
            return Err("Device not found".to_string());
        }
        audio_win::set_default_endpoint(endpoint_id)?;
        let mut devices = lock_unpoison(&self.devices);
        for device in devices.iter_mut() {
            device.is_default = device.endpoint_id == endpoint_id;
        }
        Ok(())
    }

    pub fn complete_soft_eq_install(
        &self,
        installer_path: Option<&Path>,
        cleanup_after: bool,
    ) -> Result<(), String> {
        let was_installed = soft_eq::detect_engine_status().installed;
        if let Some(path) = installer_path {
            self.events.emit(crate::CoreEvent::SoftEqProgress(
                crate::model::SoftEqInstallProgress {
                    stage: "installing".to_string(),
                    downloaded_bytes: 0,
                    total_bytes: 0,
                    percent: None,
                    message: None,
                },
            ));
            let install_result = soft_eq::run_silent_installer(path);
            if cleanup_after {
                soft_eq::cleanup_temp_installer(path);
            }
            install_result?;
        }

        let status = soft_eq::detect_engine_status();
        if !status.installed {
            return Err(
                "Equalizer APO installation completed, but engine files were not detected"
                    .to_string(),
            );
        }
        {
            let _topology_change = self.device_io.begin_topology_change();
            let store = lock_unpoison(&self.soft_eq_store).clone();
            soft_eq::write_apo_files(&store, !was_installed)?;
        }

        if status.selector_exe.is_some() {
            if let Err(error) = self.launch_soft_eq_selector_internal() {
                crate::logger::record(
                    "WARN",
                    "soft_eq",
                    &format!(
                        "Equalizer APO installed, but Device Selector did not complete: {error}"
                    ),
                );
            }
        }
        let _ = self.refresh_devices_internal(false);
        self.events.emit(crate::CoreEvent::TrayMenuChanged);
        self.events.emit(crate::CoreEvent::DevicesChanged);
        Ok(())
    }

    pub fn launch_soft_eq_selector(&self) -> Result<(), String> {
        self.launch_soft_eq_selector_internal()?;
        let _topology_change = self.device_io.begin_topology_change();
        let _ = self.refresh_devices_internal_locked(false);
        self.events.emit(crate::CoreEvent::TrayMenuChanged);
        self.events.emit(crate::CoreEvent::DevicesChanged);
        Ok(())
    }

    fn launch_soft_eq_selector_internal(&self) -> Result<(), String> {
        self.events.emit(crate::CoreEvent::SoftEqProgress(
            crate::model::SoftEqInstallProgress {
                stage: "selecting".to_string(),
                downloaded_bytes: 0,
                total_bytes: 0,
                percent: None,
                message: None,
            },
        ));
        soft_eq::launch_device_selector_and_wait()
    }

    /// Writes only registers that actually differ from the cached hardware state,
    /// keeping the cache consistent even if a later register fails mid-batch.
    fn apply_patch_locked(
        &self,
        endpoint_id: &str,
        resolved: &ResolvedDriver,
        patch: &HardwareControlsPatch,
    ) -> Result<HardwareState, String> {
        let cur_hw = lock_unpoison(&self.devices)
            .iter()
            .find(|d| d.endpoint_id == endpoint_id)
            .and_then(|d| d.hardware.clone());

        let mut next = match cur_hw {
            Some(h) => h,
            None => resolved
                .driver
                .read_state(&resolved.hid_path, &resolved.caps)?,
        };

        let mut write_res: Result<(), String> = Ok(());

        if let Some(gm) = patch.gain_mode {
            if next.gain_mode != Some(gm) {
                match resolved.driver.set_gain_mode(&resolved.hid_path, gm) {
                    Ok(()) => next.gain_mode = Some(gm),
                    Err(e) => write_res = Err(e),
                }
            }
        }
        if write_res.is_ok() {
            if let Some(wm) = patch.dac_work_mode {
                if next.dac_work_mode != Some(wm) {
                    match resolved.driver.set_dac_work_mode(&resolved.hid_path, wm) {
                        Ok(()) => next.dac_work_mode = Some(wm),
                        Err(e) => write_res = Err(e),
                    }
                }
            }
        }
        if write_res.is_ok() {
            if let Some(df) = patch.dac_filter {
                if next.dac_filter != Some(df) {
                    match resolved.driver.set_dac_filter(&resolved.hid_path, df) {
                        Ok(()) => next.dac_filter = Some(df),
                        Err(e) => write_res = Err(e),
                    }
                }
            }
        }
        if write_res.is_ok() {
            if let Some(bal) = patch.dac_balance {
                if next.dac_balance != Some(bal) {
                    match resolved.driver.set_dac_balance(&resolved.hid_path, bal) {
                        Ok(()) => next.dac_balance = Some(bal),
                        Err(e) => write_res = Err(e),
                    }
                }
            }
        }
        if write_res.is_ok() {
            if let Some(mg) = patch.mic_gain_db {
                let same = next
                    .mic_gain_db
                    .map(|v| (v - mg).abs() < 0.05)
                    .unwrap_or(false);
                if !same {
                    match resolved.driver.set_mic_gain(&resolved.hid_path, mg) {
                        Ok(()) => next.mic_gain_db = Some(mg),
                        Err(e) => write_res = Err(e),
                    }
                }
            }
        }
        if write_res.is_ok() {
            if let Some(led) = patch.led_enabled {
                if next.led_enabled != Some(led) {
                    match resolved.driver.set_led_enabled(&resolved.hid_path, led) {
                        Ok(()) => next.led_enabled = Some(led),
                        Err(e) => write_res = Err(e),
                    }
                }
            }
        }
        if write_res.is_ok() {
            if let Some(dre) = patch.dre_enabled {
                if next.dre_enabled != Some(dre) {
                    match resolved.driver.set_dre_enabled(&resolved.hid_path, dre) {
                        Ok(()) => next.dre_enabled = Some(dre),
                        Err(e) => write_res = Err(e),
                    }
                }
            }
        }
        if write_res.is_ok() {
            if let Some(depop) = patch.depop_enabled {
                if next.depop_enabled != Some(depop) {
                    match resolved.driver.set_depop_enabled(&resolved.hid_path, depop) {
                        Ok(()) => next.depop_enabled = Some(depop),
                        Err(e) => write_res = Err(e),
                    }
                }
            }
        }
        let mut needs_reload = false;
        if write_res.is_ok() {
            for (k, &v) in &patch.extra_values {
                if next.extra_values.get(k) != Some(&v) {
                    match resolved.driver.set_extra_control(&resolved.hid_path, k, v) {
                        Ok(()) => {
                            next.extra_values.insert(k.clone(), v);
                            if resolved
                                .caps
                                .extra_controls
                                .iter()
                                .any(|c| c.key == *k && c.reloads_state)
                            {
                                needs_reload = true;
                            }
                        }
                        Err(e) => {
                            write_res = Err(e);
                            break;
                        }
                    }
                }
            }
        }
        if write_res.is_ok() && needs_reload {
            if let Ok(reloaded) = resolved
                .driver
                .read_state(&resolved.hid_path, &resolved.caps)
            {
                next = reloaded;
            }
        } else if write_res.is_err() && !resolved.caps.write_only {
            // Reconcile cache with actual hardware truth on partial write failure so UI/cache/device never diverge
            if let Ok(reloaded) = resolved
                .driver
                .read_state(&resolved.hid_path, &resolved.caps)
            {
                next = reloaded;
            }
        }

        // Persist the reconciled state into the device cache
        self.mutate_device(endpoint_id, |d| d.hardware = Some(next.clone()));
        write_res.map(|()| next)
    }

    fn reconcile_failed_hardware_write(&self, endpoint_id: &str, resolved: &ResolvedDriver) {
        if resolved.caps.write_only {
            return;
        }
        match resolved
            .driver
            .read_state(&resolved.hid_path, &resolved.caps)
        {
            Ok(actual) => {
                self.mutate_device(endpoint_id, |device| device.hardware = Some(actual));
            }
            Err(_) => {
                self.mutate_device(endpoint_id, |device| device.hardware = None);
            }
        }
    }

    pub fn apply_hardware_patch(
        &self,
        endpoint_id: &str,
        patch: &HardwareControlsPatch,
    ) -> Result<HardwareState, String> {
        let (_topology, endpoint_lock) = self.device_io.begin_endpoint(endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);
        let resolved = self.resolve_driver(endpoint_id)?;
        let lock = self.registry.device_lock(&resolved.hid_path);
        let _g = lock_unpoison(&lock);
        let result = self.apply_patch_locked(endpoint_id, &resolved, patch);
        if result.is_ok() {
            self.mark_manual_device_change(endpoint_id);
        }
        result
    }

    pub fn apply_peq_ram(
        &self,
        endpoint_id: &str,
        global_gain_db: f32,
        bands: &[PeqBand],
        generation: Option<u64>,
    ) -> Result<bool, String> {
        let (_topology, endpoint_lock) = self.device_io.begin_endpoint(endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);
        validate_peq_parameters(global_gain_db, bands)?;
        let Some((expected_epoch, gen)) =
            self.peq_epochs.register_ram_write(endpoint_id, generation)
        else {
            return Ok(false);
        };
        if self.is_soft_eq_endpoint(endpoint_id) {
            let result = self.apply_soft_eq_live(
                endpoint_id,
                global_gain_db,
                bands,
                Some((expected_epoch, gen)),
            );
            if matches!(result, Ok(true)) {
                self.mark_manual_device_change(endpoint_id);
            }
            return result;
        }
        let resolved = self.resolve_driver(endpoint_id)?;
        let lock = self.registry.device_lock(&resolved.hid_path);
        let _g = lock_unpoison(&lock);
        if !self
            .peq_epochs
            .is_ram_write_current(endpoint_id, expected_epoch, gen)
        {
            return Ok(false);
        }
        resolved.driver.apply_peq_ram(
            &resolved.hid_path,
            resolved.peq_slot,
            global_gain_db,
            bands,
        )?;
        self.mark_manual_device_change(endpoint_id);
        Ok(true)
    }

    pub fn commit_peq_flash(
        &self,
        endpoint_id: &str,
        enabled: bool,
        global_gain_db: f32,
        bands: Vec<PeqBand>,
    ) -> Result<(), String> {
        let (_topology, endpoint_lock) = self.device_io.begin_endpoint(endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);
        validate_peq_parameters(global_gain_db, &bands)?;
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        if self.is_soft_eq_endpoint(endpoint_id) {
            let result = self.commit_soft_eq(endpoint_id, enabled, global_gain_db, bands);
            if result.is_ok() {
                self.mark_manual_device_change(endpoint_id);
            }
            return result;
        }
        let resolved = self.resolve_driver(endpoint_id)?;
        let lock = self.registry.device_lock(&resolved.hid_path);
        let _g = lock_unpoison(&lock);
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        if let Err(error) = resolved.driver.apply_peq_ram(
            &resolved.hid_path,
            resolved.peq_slot,
            global_gain_db,
            &bands,
        ) {
            self.reconcile_failed_hardware_write(endpoint_id, &resolved);
            return Err(error);
        }
        if let Err(error) =
            resolved
                .driver
                .commit_peq_flash(&resolved.hid_path, resolved.peq_slot, enabled)
        {
            self.reconcile_failed_hardware_write(endpoint_id, &resolved);
            return Err(error);
        }
        self.mutate_device(endpoint_id, |d| {
            if let Some(hw) = d.hardware.as_mut() {
                hw.peq_enabled = enabled;
                hw.global_gain_db = global_gain_db;
                hw.bands = bands;
            }
        });
        self.mark_manual_device_change(endpoint_id);
        Ok(())
    }

    pub fn set_peq_enabled(&self, endpoint_id: &str, enabled: bool) -> Result<(), String> {
        let (_topology, endpoint_lock) = self.device_io.begin_endpoint(endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        if self.is_soft_eq_endpoint(endpoint_id) {
            let result = self.set_soft_eq_enabled(endpoint_id, enabled);
            if result.is_ok() {
                self.mark_manual_device_change(endpoint_id);
            }
            return result;
        }
        let resolved = self.resolve_driver(endpoint_id)?;
        let lock = self.registry.device_lock(&resolved.hid_path);
        let _g = lock_unpoison(&lock);
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        if let Err(error) = resolved
            .driver
            .set_peq_enabled(&resolved.hid_path, resolved.peq_slot, enabled)
        {
            self.reconcile_failed_hardware_write(endpoint_id, &resolved);
            return Err(error);
        }
        self.mutate_device(endpoint_id, |d| {
            if let Some(hw) = d.hardware.as_mut() {
                hw.peq_enabled = enabled;
            }
        });
        self.mark_manual_device_change(endpoint_id);
        Ok(())
    }

    pub fn select_peq_slot(&self, endpoint_id: &str, slot: u8) -> Result<HardwareState, String> {
        let (_topology, endpoint_lock) = self.device_io.begin_endpoint(endpoint_id);
        let _endpoint_guard = lock_unpoison(&endpoint_lock);
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        let resolved = self.resolve_driver(endpoint_id)?;
        let lock = self.registry.device_lock(&resolved.hid_path);
        let _g = lock_unpoison(&lock);
        self.peq_epochs.invalidate_endpoint(endpoint_id);
        if let Err(error) = resolved.driver.select_peq_slot(&resolved.hid_path, slot) {
            self.reconcile_failed_hardware_write(endpoint_id, &resolved);
            return Err(error);
        }
        let next_hw = match resolved
            .driver
            .read_state(&resolved.hid_path, &resolved.caps)
        {
            Ok(state) => state,
            Err(error) => {
                self.mutate_device(endpoint_id, |device| device.hardware = None);
                return Err(error);
            }
        };
        self.mutate_device(endpoint_id, |d| {
            d.hardware = Some(next_hw.clone());
        });
        self.mark_manual_device_change(endpoint_id);
        Ok(next_hw)
    }

    pub fn set_gain_mode_internal(&self, endpoint_id: &str, mode: GainMode) -> Result<(), String> {
        let patch = HardwareControlsPatch {
            gain_mode: Some(mode),
            ..Default::default()
        };
        self.apply_hardware_patch(endpoint_id, &patch).map(|_| ())
    }

    pub fn set_led_enabled_internal(&self, endpoint_id: &str, enabled: bool) -> Result<(), String> {
        let patch = HardwareControlsPatch {
            led_enabled: Some(enabled),
            ..Default::default()
        };
        self.apply_hardware_patch(endpoint_id, &patch).map(|_| ())
    }

    pub fn notify_manual_profile_apply(&self, device_key: &str) {
        lock_unpoison(&self.process_switch).notify_manual_override(device_key);
    }

    pub fn mark_manual_device_change(&self, endpoint_id: &str) {
        let device_key = lock_unpoison(&self.devices)
            .iter()
            .find(|device| device.endpoint_id == endpoint_id)
            .map(|device| device.device_key.clone());
        if let Some(device_key) = device_key {
            self.notify_manual_profile_apply(&device_key);
        }
    }

    pub fn apply_profile_internal(
        &self,
        profile_id: &str,
        target_device_key: Option<&str>,
    ) -> Result<ProfileApplyResult, String> {
        let profile = lock_unpoison(&self.profiles)
            .iter()
            .find(|p| p.id == profile_id)
            .cloned()
            .ok_or_else(|| "Profile not found".to_string())?;
        let key_hint = match profile.device_key.as_deref() {
            Some(bound_key) => {
                if target_device_key.is_some_and(|target| target != bound_key) {
                    return Err(
                        "Profile is bound to a different device than the requested target"
                            .to_string(),
                    );
                }
                Some(bound_key)
            }
            None => target_device_key,
        };
        self.apply_snapshot_internal(
            key_hint,
            profile.audio_format,
            profile.volume,
            profile.hardware,
        )
    }

    pub fn apply_snapshot_internal(
        &self,
        key_hint: Option<&str>,
        audio_format: Option<AudioFormat>,
        volume: Option<f32>,
        hardware: Option<HardwareSnapshot>,
    ) -> Result<ProfileApplyResult, String> {
        let _topology_change = self.device_io.begin_topology_change();
        if let Some(hardware) = hardware.as_ref() {
            validate_peq_parameters(hardware.global_gain_db, &hardware.bands)?;
        }
        let (target_endpoint_id, prev_format, prev_volume, is_hw_dac) = {
            let devs = lock_unpoison(&self.devices);
            let dev = key_hint
                .and_then(|k| devs.iter().find(|d| d.device_key == k))
                .or_else(|| {
                    let sel = lock_unpoison(&self.selected_endpoint);
                    sel.as_deref()
                        .and_then(|id| devs.iter().find(|d| d.endpoint_id == id))
                })
                .or_else(|| devs.first())
                .ok_or_else(|| "No connected audio device".to_string())?;
            (
                dev.endpoint_id.clone(),
                dev.current_format,
                dev.volume,
                dev.is_hardware_dac(),
            )
        };

        // Compute effective target system volume (respecting safe volume limit for hardware DACs)
        let target_volume = volume.filter(|volume| volume.is_finite()).map(|volume| {
            effective_system_volume(volume, is_hw_dac, &lock_unpoison(&self.settings))
        });

        // Pre-flight capability check before mutating Windows audio format or hardware registers
        let mut skipped_parts: Vec<String> = Vec::new();
        let is_soft_eq = self.is_soft_eq_endpoint(&target_endpoint_id);
        let resolved_driver = if hardware.is_some() && !is_soft_eq {
            self.resolve_driver(&target_endpoint_id).ok()
        } else {
            None
        };

        if let Some(ref hw) = hardware {
            if !is_soft_eq && resolved_driver.is_none() {
                if audio_format.is_none() && target_volume.is_none() {
                    return Err(
                        "Target device does not support hardware or Soft EQ parameters from this profile"
                            .to_string(),
                    );
                }
                skipped_parts.push("hardware".to_string());
            } else if let Some(ref resolved) = resolved_driver {
                let profile_has_peq = hw.peq_enabled
                    || hw.global_gain_db.abs() >= 0.05
                    || hw.bands.iter().any(|b| b.enabled && b.gain.abs() >= 0.01);
                if profile_has_peq && resolved.caps.peq_bands == 0 {
                    skipped_parts.push("peq".to_string());
                }
            }
        }

        // 1. Apply Windows sample rate / bit depth if included in profile
        let mut format_changed = false;
        if let Some(fmt) = audio_format {
            audio_win::set_device_format(&target_endpoint_id, fmt)?;
            self.mutate_device(&target_endpoint_id, |d| d.current_format = Some(fmt));
            format_changed = true;
        }

        // 1b. If the profile lowers system volume, apply it BEFORE hardware/PEQ to avoid loud transients
        let mut volume_changed = false;
        if let Some(vol) = target_volume {
            if vol < prev_volume {
                if let Err(err) = audio_win::set_endpoint_volume(&target_endpoint_id, vol) {
                    if format_changed {
                        if let Some(prev_fmt) = prev_format {
                            if audio_win::set_device_format(&target_endpoint_id, prev_fmt).is_ok() {
                                self.mutate_device(&target_endpoint_id, |d| {
                                    d.current_format = Some(prev_fmt)
                                });
                            }
                        }
                    }
                    return Err(err);
                }
                self.mutate_device(&target_endpoint_id, |d| d.volume = vol);
                volume_changed = true;
            }
        }

        // 2. Apply hardware controls + PEQ (or Soft EQ) if included in profile
        let hw_step_res: Result<(), String> = if let Some(hw) = hardware {
            self.peq_epochs.invalidate_endpoint(&target_endpoint_id);
            if is_soft_eq {
                self.commit_soft_eq(
                    &target_endpoint_id,
                    hw.peq_enabled,
                    hw.global_gain_db,
                    hw.bands,
                )
            } else if let Some(resolved) = resolved_driver {
                let lock = self.registry.device_lock(&resolved.hid_path);
                let _g = lock_unpoison(&lock);
                self.peq_epochs.invalidate_endpoint(&target_endpoint_id);
                let patch = HardwareControlsPatch::from(&hw);
                match self.apply_patch_locked(&target_endpoint_id, &resolved, &patch) {
                    Ok(updated_hw) => {
                        let active_slot = updated_hw.peq_slot;
                        if resolved.caps.peq_bands > 0 {
                            resolved
                                .driver
                                .apply_peq_ram(
                                    &resolved.hid_path,
                                    active_slot,
                                    hw.global_gain_db,
                                    &hw.bands,
                                )
                                .and_then(|_| {
                                    resolved.driver.commit_peq_flash(
                                        &resolved.hid_path,
                                        active_slot,
                                        hw.peq_enabled,
                                    )
                                })
                                .map(|_| {
                                    self.mutate_device(&target_endpoint_id, |d| {
                                        if let Some(cur) = d.hardware.as_mut() {
                                            cur.peq_enabled = hw.peq_enabled;
                                            cur.global_gain_db = hw.global_gain_db;
                                            cur.bands = hw.bands;
                                        }
                                    });
                                })
                        } else {
                            Ok(())
                        }
                    }
                    Err(e) => Err(e),
                }
            } else {
                Ok(())
            }
        } else {
            Ok(())
        };

        if let Err(err) = hw_step_res {
            // Roll back step 1 audio format & volume changes so partial failure never leaves stray mutations
            if volume_changed
                && audio_win::set_endpoint_volume(&target_endpoint_id, prev_volume).is_ok()
            {
                self.mutate_device(&target_endpoint_id, |d| d.volume = prev_volume);
            }
            if format_changed {
                if let Some(prev_fmt) = prev_format {
                    if audio_win::set_device_format(&target_endpoint_id, prev_fmt).is_ok() {
                        self.mutate_device(&target_endpoint_id, |d| {
                            d.current_format = Some(prev_fmt)
                        });
                    }
                }
            }
            return Err(err);
        }

        // 3. If the profile raises (or keeps) system volume, apply it AFTER hardware/PEQ succeeds
        if let Some(vol) = target_volume {
            if !volume_changed {
                audio_win::set_endpoint_volume(&target_endpoint_id, vol)?;
                self.mutate_device(&target_endpoint_id, |d| d.volume = vol);
            }
        }

        let devices = self.refresh_devices_internal_locked(true)?;
        let device = devices
            .into_iter()
            .find(|d| d.endpoint_id == target_endpoint_id)
            .ok_or_else(|| "Device disconnected during profile apply".to_string())?;
        Ok(ProfileApplyResult {
            device,
            skipped_parts,
        })
    }
}

/// Known USB VID:PID -> clean canonical "Brand Model" names for hardware DACs/dongles whose
/// Windows audio endpoint strings omit the brand or wrap in `耳机 (...)` / `Speakers (...)`.
fn canonical_hardware_name(vid: u16, pid: u16) -> Option<&'static str> {
    match (vid, pid) {
        // EPZ
        (0x3302, 0x43E6) => Some("EPZ TP35 Pro"),
        (0x3302, 0x4316) => Some("EPZ TP16"),
        (0x3302, 0x4383) => Some("EPZ TP55"),
        (0x3302, 0x4325) => Some("EPZ TP65"),
        (0x3302, 0x13D4) => Some("EPZ TP13"),
        // Tanchjim — TTGK / WalkPlay (VID 0x3302)
        (0x3302, 0x4307) => Some("Tanchjim SPACE PRO AT"),
        (0x3302, 0x4367) => Some("Tanchjim SPACE PRO"),
        (0x3302, 0x4381) => Some("Tanchjim SPACE II"),
        (0x3302, 0x434A) => Some("Tanchjim LUNA II"),
        (0x3302, 0x43D4) | (0x3302, 0xF3D4) => Some("Tanchjim STARGATE II"),
        (0x3302, 0x129D) => Some("Tanchjim DSP M"),
        (0x3302, 0xC20C) => Some("Tanchjim OLA II DSP"),
        (0x3302, 0xC222) => Some("Tanchjim PINTO DSP"),
        (0x3302, 0xC226) => Some("Tanchjim BUNNY FOR GAMING"),
        (0x3302, 0xC23C) => Some("Tanchjim BUNNY DSP+"),
        (0x3302, 0xC22A) => Some("Tanchjim RITA DSP"),
        (0x3302, 0xC235) => Some("Tanchjim RITA AT DSP"),
        // Tanchjim — ComTrue EP0 (VID 0x2FC6)
        (0x2FC6, 0xF070) => Some("Tanchjim SPACE"),
        (0x2FC6, 0xF072) => Some("Tanchjim LUNA"),
        (0x2FC6, 0xF0F0) => Some("Tanchjim LUNA AT"),
        // Tanchjim — KT02H20 (VID 0x31B2)
        (0x31B2, 0x1112) => Some("Tanchjim BUNNY DSP"),
        (0x31B2, 0x0113) => Some("Tanchjim ZERO ULTIMA"),
        (0x31B2, 0x1119) => Some("Tanchjim FISSION DSP"),
        (0x31B2, 0x1121) => Some("Tanchjim FOLA"),
        (0x31B2, 0x1124) => Some("Tanchjim ORIGIN AT"),
        (0x31B2, 0x0101) => Some("Tanchjim FISSION Rational HiFi"),
        // CrinEar
        (0x3302, 0x43CC) => Some("CrinEar Protocol Max"),
        (0x3302, 0xC20F) => Some("CrinEar Protocol Micro"),
        // NICEHCK
        (0x3302, 0x39C3) => Some("NICEHCK Octave"),
        (0x3302, 0x4322) => Some("NICEHCK PureAural"),
        (0x3302, 0x3347) => Some("NICEHCK NK1 Max"),
        // ddHiFi
        (0x3302, 0x43DB) => Some("ddHiFi TC44Grip"),
        (0x3302, 0x4357) => Some("ddHiFi Memory"),
        (0x3302, 0x3DCA) => Some("ddHiFi GS35"),
        // TRN / DUNU / AFUL / Truthear / JCally / Moondrop
        (0x3302, 0x43E8) => Some("TRN Black Pearl"),
        (0x3302, 0x4382) => Some("DUNU DTC 500 X"),
        (0x3302, 0x435D) => Some("AFUL SnowyNight Pro"),
        (0x3302, 0x44D1) | (0x3302, 0x44D3) => Some("Truthear 4493S-2"),
        (0x3302, 0x43C1) => Some("JCally JM20 Pro"),
        (0x3302, 0x12DB) => Some("Moondrop Quark 2"),
        // Shanling C-Gen
        (0x20B1, 0x301F) => Some("Shanling EH50"),
        (0x2E3C, 0x5745) | (0x2E3C, 0x5746) => Some("Shanling P1"),
        // Topping & JDS Labs (shared VID 0x152A)
        (0x152A, 0x8750) => Some("Topping DX1 II"),
        (0x152A, 0x88FA) => Some("JDS Labs Element IV"),
        // iBasso Family A (PEQ) & Family B/C (HW only)
        (0x0661, 0x0881) | (0x0661, 0x0882) => Some("iBasso Macchiato"),
        (0x0661, 0x0883) | (0x0661, 0x0884) => Some("iBasso DC04 Ultra"),
        (0x2FC6, 0xF0B9) => Some("iBasso Nunchaku"),
        (0x2FC6, 0x6011) => Some("iBasso DC-Tonfa R2R"),
        (0x2FC6, 0xF0B7) => Some("iBasso DC07 Pro"),
        (0x2FC6, 0xF0B5) => Some("iBasso DC-Elite"),
        (0x262A, 0x1A0B) => Some("iBasso Macaron"),
        (0x262A, 0x187F) => Some("iBasso DC04 Pro"),
        // Audeze / AKG (Airoha RACE HID)
        (0x3329, 0x4B18) | (0x3329, 0x4B19) => Some("Audeze Maxwell"),
        (0x0ECB, 0x20D9) => Some("AKG N9 Hybrid"),
        // HiBy FC series
        (0x32BB, 0x0004) => Some("HiBy FC3"),
        (0x32BB, 0x0005) => Some("HiBy FC4"),
        (0x32BB, 0x0008) => Some("HiBy FC5"),
        (0x32BB, 0x000A) => Some("HiBy FC6"),
        // RME ADI-2 (USB-MIDI)
        (0x2A39, 0x0071) => Some("RME ADI-2 DAC"),
        (0x2A39, 0x0072) => Some("RME ADI-2 Pro"),
        (0x2A39, 0x0073) => Some("RME ADI-2/4 Pro SE"),
        _ => None,
    }
}

fn is_generic_usb_token(s: &str) -> bool {
    let lc = s.trim().to_ascii_lowercase();
    lc.is_empty()
        || matches!(
            lc.as_str(),
            "generic"
                | "ttgk"
                | "walkplay"
                | "walkplay audio"
                | "comtrue"
                | "xmos"
                | "c-media"
                | "realtek"
                | "microsoft"
                | "standard"
                | "usb"
                | "usb audio"
                | "hifi audio"
                | "audio"
                | "headphones"
                | "speakers"
                | "headset"
        )
}

fn is_windows_role_prefix(prefix: &str) -> bool {
    let lc = prefix.trim().to_ascii_lowercase();
    matches!(
        lc.as_str(),
        "耳机"
            | "扬声器"
            | "头戴式耳机"
            | "耳机麦克风"
            | "数字音频"
            | "数字音频 (s/pdif)"
            | "数字输出"
            | "线路输出"
            | "headphones"
            | "headphone"
            | "speakers"
            | "speaker"
            | "headset"
            | "headset earphone"
            | "earphone"
            | "digital audio"
            | "digital audio (s/pdif)"
            | "digital output"
            | "spdif interface"
            | "line out"
    )
}

fn polish_audio_label(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    // Strip Windows USB re-enumeration duplicate numbering such as "2- " or "3- "
    if let Some((num_part, rest)) = s.split_once("- ") {
        if !num_part.is_empty()
            && num_part.len() <= 2
            && num_part.chars().all(|c| c.is_ascii_digit())
        {
            s = rest.trim().to_string();
        }
    }
    // Strip trademark clutter
    for token in ["(R)", "(TM)", "®", "™"] {
        s = s.replace(token, "");
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Strips Windows endpoint role wrappers such as `耳机 (TP35Pro)` -> `TP35Pro` or
/// `扬声器 (Misiom-Aries Pro)` / `扬声器 Misiom-Aries Pro` -> `Misiom-Aries Pro`.
pub fn clean_endpoint_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "Audio Output".to_string();
    }

    // Case 1: "<Role> (<Device>)" or "<Role>（<Device>）"
    let extracted = if let Some((open, close)) = [('(', ')'), ('（', '）')]
        .into_iter()
        .find(|&(o, c)| trimmed.ends_with(c) && trimmed.contains(o))
    {
        // Walk from the right to find the matching opening paren of the trailing group
        let mut depth = 0i32;
        let mut split_at = None;
        for (idx, ch) in trimmed.char_indices().rev() {
            if ch == close {
                depth += 1;
            } else if ch == open {
                depth -= 1;
                if depth == 0 {
                    split_at = Some(idx);
                    break;
                }
            }
        }
        split_at.and_then(|idx| {
            let prefix = trimmed[..idx].trim();
            let inner = trimmed[idx + open.len_utf8()..trimmed.len() - close.len_utf8()].trim();
            if is_windows_role_prefix(prefix) && !inner.is_empty() {
                Some(inner)
            } else {
                None
            }
        })
    } else {
        None
    };

    if let Some(inner) = extracted {
        let polished = polish_audio_label(inner);
        if !polished.is_empty() {
            return polished;
        }
    }

    // Case 2: "<Role> <Device>" without parentheses (e.g. "扬声器 Misiom-Aries Pro")
    if let Some((first, rest)) = trimmed.split_once(' ') {
        if is_windows_role_prefix(first) && !rest.trim().is_empty() {
            let polished = polish_audio_label(rest);
            if !polished.is_empty() {
                return polished;
            }
        }
    }

    let polished = polish_audio_label(trimmed);
    if polished.is_empty() {
        trimmed.to_string()
    } else {
        polished
    }
}

pub fn simplify_device_name(
    raw_endpoint: &str,
    vid: Option<u16>,
    pid: Option<u16>,
    manufacturer: Option<&str>,
    product: Option<&str>,
) -> String {
    if let (Some(v), Some(p)) = (vid, pid) {
        if let Some(known) = canonical_hardware_name(v, p) {
            return known.to_string();
        }
    }

    if let Some(prod_raw) = product {
        let prod = polish_audio_label(prod_raw);
        if !is_generic_usb_token(&prod) {
            if let Some(mfg_raw) = manufacturer {
                let mfg = polish_audio_label(mfg_raw);
                if !is_generic_usb_token(&mfg)
                    && !prod
                        .to_ascii_lowercase()
                        .contains(&mfg.to_ascii_lowercase())
                {
                    return format!("{mfg} {prod}");
                }
            }
            return prod;
        }
    }

    clean_endpoint_name(raw_endpoint)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::thread;

    #[test]
    fn device_io_is_parallel_per_endpoint_but_topology_changes_are_exclusive() {
        let coordinator = Arc::new(DeviceIoCoordinator::default());

        let (topology_a, endpoint_a) = coordinator.begin_endpoint("ep-a");
        let guard_a = lock_unpoison(&endpoint_a);
        let (topology_b, endpoint_b) = coordinator.begin_endpoint("ep-b");
        assert!(!Arc::ptr_eq(&endpoint_a, &endpoint_b));
        let guard_b = lock_unpoison(&endpoint_b);
        drop(guard_b);
        drop(guard_a);
        drop(topology_a);
        drop(topology_b);

        let (topology, endpoint) = coordinator.begin_endpoint("ep-a");
        let endpoint_guard = lock_unpoison(&endpoint);
        let (started_tx, started_rx) = mpsc::channel();
        let writer_coordinator = Arc::clone(&coordinator);
        let writer = thread::spawn(move || {
            let _topology_change = writer_coordinator.begin_topology_change();
            started_tx.send(()).unwrap();
        });

        assert!(started_rx.recv_timeout(Duration::from_millis(80)).is_err());
        drop(endpoint_guard);
        drop(topology);
        started_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("topology change should resume after endpoint I/O releases its lock");
        writer.join().unwrap();
    }

    #[test]
    fn two_phase_persistence_rolls_runtime_config_back_when_store_save_fails() {
        let steps = std::cell::RefCell::new(Vec::new());
        let result = commit_with_rollback(
            || {
                steps.borrow_mut().push("apply");
                Ok(())
            },
            || {
                steps.borrow_mut().push("persist");
                Err("disk full".to_string())
            },
            || {
                steps.borrow_mut().push("rollback");
                Ok(())
            },
        );
        assert_eq!(result.unwrap_err(), "disk full");
        assert_eq!(*steps.borrow(), ["apply", "persist", "rollback"]);

        let rollback_attempted = std::cell::Cell::new(false);
        let result = commit_with_rollback(
            || Ok(()),
            || Err("save failed".to_string()),
            || {
                rollback_attempted.set(true);
                Err("locked".to_string())
            },
        );
        assert!(rollback_attempted.get());
        assert!(result.unwrap_err().contains("locked"));
    }

    #[test]
    fn peq_validation_rejects_non_finite_values_before_writing() {
        let finite = PeqBand {
            index: 0,
            enabled: true,
            filter_type: crate::model::FilterType::PK,
            freq: 1000.0,
            gain: -2.0,
            q: 1.0,
        };
        assert!(validate_peq_parameters(-3.0, std::slice::from_ref(&finite)).is_ok());
        assert!(validate_peq_parameters(f32::NAN, std::slice::from_ref(&finite)).is_err());
        let mut invalid = finite;
        invalid.q = f32::INFINITY;
        assert!(validate_peq_parameters(0.0, &[invalid]).is_err());
    }

    #[test]
    fn simplifies_known_dacs_and_windows_endpoints() {
        assert_eq!(
            simplify_device_name(
                "耳机 (TP35Pro)",
                Some(0x3302),
                Some(0x43E6),
                Some("TTGK"),
                Some("TP35 Pro")
            ),
            "EPZ TP35 Pro"
        );
        assert_eq!(
            simplify_device_name("扬声器 (Misiom-Aries Pro)", None, None, None, None),
            "Misiom-Aries Pro"
        );
        assert_eq!(
            simplify_device_name("扬声器 Misiom-Aries Pro", None, None, None, None),
            "Misiom-Aries Pro"
        );
        assert_eq!(
            simplify_device_name("耳机（TP35Pro）", None, None, None, None),
            "TP35Pro"
        );
        assert_eq!(
            simplify_device_name("Speakers (2- Realtek(R) Audio)", None, None, None, None),
            "Realtek Audio"
        );
        assert_eq!(
            simplify_device_name(
                "Headphones (FIIO KA17)",
                Some(0x2972),
                Some(0x0081),
                Some("FIIO"),
                Some("FIIO KA17")
            ),
            "FIIO KA17"
        );
        assert_eq!(
            simplify_device_name(
                "耳机 (Unknown DAC)",
                Some(0x1234),
                Some(0x5678),
                Some("Fosi Audio"),
                Some("DS3")
            ),
            "Fosi Audio DS3"
        );
    }

    #[test]
    fn peq_epoch_tracker_rejects_stale_and_invalidated_ram_writes() {
        let tracker = PeqEpochTracker::default();
        let (e1, g1) = tracker.register_ram_write("EP-A", Some(1)).unwrap();
        assert!(tracker.is_ram_write_current("ep-a", e1, g1));

        // Newer client generation supersedes older one
        let (e2, g2) = tracker.register_ram_write("EP-A", Some(2)).unwrap();
        assert_eq!(e1, e2);
        assert!(!tracker.is_ram_write_current("EP-A", e1, g1));
        assert!(tracker.is_ram_write_current("EP-A", e2, g2));

        // Out-of-order lower generation is rejected upfront
        assert!(tracker.register_ram_write("EP-A", Some(1)).is_none());

        // Endpoint invalidation (e.g. Flash commit / device switch) drops in-flight RAM write
        let (eb, gb) = tracker.register_ram_write("EP-B", Some(1)).unwrap();
        tracker.invalidate_endpoint("ep-a");
        assert!(!tracker.is_ram_write_current("EP-A", e2, g2));
        // Other endpoints remain untouched
        assert!(tracker.is_ram_write_current("EP-B", eb, gb));
    }

    #[test]
    fn file_path_grant_store_enforces_single_use_purpose_and_ttl() {
        let store = FilePathGrantStore::default();
        let path = PathBuf::from(r"C:\Temp\curve.txt");
        let token = store.issue(FileGrantPurpose::ImportAutoEq, path.clone());

        // Wrong purpose must be rejected without burning valid purpose? Actually consume removes or rejects;
        // verify wrong purpose returns Err and token cannot be misused for ExportBackup.
        assert!(store
            .consume(&token, FileGrantPurpose::ExportBackup)
            .is_err());

        // Fresh token succeeds once with matching purpose, then fails on replay
        let token2 = store.issue(FileGrantPurpose::ImportAutoEq, path.clone());
        assert_eq!(
            store
                .consume(&token2, FileGrantPurpose::ImportAutoEq)
                .unwrap(),
            path
        );
        assert!(store
            .consume(&token2, FileGrantPurpose::ImportAutoEq)
            .is_err());

        // Expired token is rejected
        let expired = store.issue_with_ttl(
            FileGrantPurpose::SaveSharePng,
            PathBuf::from(r"C:\Temp\share.png"),
            Duration::from_nanos(0),
        );
        std::thread::sleep(Duration::from_millis(2));
        assert!(store
            .consume(&expired, FileGrantPurpose::SaveSharePng)
            .is_err());
    }
}
