use serde::{Deserialize, Serialize};

pub const DEFAULT_BAND_FREQS: [f32; 10] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::upper_case_acronyms)]
pub enum FilterType {
    PK,
    LSQ,
    HSQ,
    LP,
    HP,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DacFilter {
    FastLL,
    FastPC,
    SlowLL,
    SlowPC,
    NonOS,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GainMode {
    Low,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DacWorkMode {
    ClassAB,
    ClassH,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeqBand {
    pub index: u8,
    pub enabled: bool,
    pub filter_type: FilterType,
    pub freq: f32,
    pub gain: f32,
    pub q: f32,
}

pub fn default_peq_band(index: u8, freq: f32) -> PeqBand {
    PeqBand {
        index,
        enabled: false,
        filter_type: FilterType::PK,
        freq,
        gain: 0.0,
        q: 0.75,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioFormat {
    pub channels: u16,
    pub bit_depth: u16,
    pub sample_rate: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverCapabilities {
    pub driver_id: String,
    pub driver_name: String,
    pub scheme_label: Option<String>,
    pub peq_bands: u8,
    pub peq_gain_min: f32,
    pub peq_gain_max: f32,
    pub filter_types: Vec<FilterType>,
    pub supports_ram_preview: bool,
    pub has_peq_toggle: bool,
    pub has_global_gain: bool,
    pub has_gain_mode: bool,
    pub has_dac_filter: bool,
    pub has_dac_work_mode: bool,
    pub has_dac_balance: bool,
    pub has_mic_gain: bool,
    #[serde(default)]
    pub has_led_switch: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareState {
    pub firmware_version: Option<String>,
    pub peq_slot: u8,
    pub peq_enabled: bool,
    pub global_gain_db: f32,
    pub bands: Vec<PeqBand>,
    pub gain_mode: Option<GainMode>,
    pub dac_filter: Option<DacFilter>,
    pub dac_work_mode: Option<DacWorkMode>,
    /// -127..=127 (negative = favor left / attenuate right, positive = favor right / attenuate left, 0 = center)
    pub dac_balance: Option<i8>,
    pub mic_gain_db: Option<f32>,
    #[serde(default)]
    pub led_enabled: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareControlsPatch {
    pub gain_mode: Option<GainMode>,
    pub dac_work_mode: Option<DacWorkMode>,
    pub dac_filter: Option<DacFilter>,
    pub dac_balance: Option<i8>,
    pub mic_gain_db: Option<f32>,
    #[serde(default)]
    pub led_enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnifiedDevice {
    /// Stable key used to bind default profiles (serial or VID:PID or endpoint ID)
    pub device_key: String,
    pub endpoint_id: String,
    pub name: String,
    pub is_default: bool,
    pub volume: f32,
    pub muted: bool,
    pub current_format: Option<AudioFormat>,
    pub supported_formats: Vec<AudioFormat>,
    pub vid: Option<u16>,
    pub pid: Option<u16>,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub serial: Option<String>,
    pub hid_path: Option<String>,
    pub capabilities: Option<DriverCapabilities>,
    pub hardware: Option<HardwareState>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareSnapshot {
    pub peq_enabled: bool,
    pub global_gain_db: f32,
    pub bands: Vec<PeqBand>,
    pub gain_mode: Option<GainMode>,
    pub dac_filter: Option<DacFilter>,
    pub dac_work_mode: Option<DacWorkMode>,
    pub dac_balance: Option<i8>,
    pub mic_gain_db: Option<f32>,
    #[serde(default)]
    pub led_enabled: Option<bool>,
}

impl From<&HardwareSnapshot> for HardwareControlsPatch {
    fn from(s: &HardwareSnapshot) -> Self {
        Self {
            gain_mode: s.gain_mode,
            dac_work_mode: s.dac_work_mode,
            dac_filter: s.dac_filter,
            dac_balance: s.dac_balance,
            mic_gain_db: s.mic_gain_db,
            led_enabled: s.led_enabled,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneProfile {
    pub id: String,
    pub name: String,
    pub device_key: Option<String>,
    pub auto_apply_on_connect: bool,
    pub audio_format: Option<AudioFormat>,
    pub hardware: Option<HardwareSnapshot>,
}

fn default_true() -> bool {
    true
}

fn default_theme() -> String {
    "system".to_string()
}

fn default_language() -> String {
    "zh-CN".to_string()
}

fn default_safe_volume_limit() -> u8 {
    60
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    // Appearance & Display
    /// "system" | "light" | "dark"
    #[serde(default = "default_theme")]
    pub theme: String,
    /// "zh-CN" | "en-US"
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_true")]
    pub show_system_audio_badge: bool,
    #[serde(default)]
    pub hide_non_hardware_devices: bool,
    #[serde(default = "default_true")]
    pub remember_window_bounds: bool,
    #[serde(default)]
    pub window_bounds: Option<WindowBounds>,
    #[serde(default)]
    pub start_always_on_top: bool,

    // General & Tray
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    #[serde(default)]
    pub autostart: bool,
    #[serde(default)]
    pub start_to_tray: bool,
    #[serde(default = "default_true")]
    pub tray_show_profiles: bool,
    #[serde(default = "default_true")]
    pub tray_show_gain: bool,
    #[serde(default = "default_true")]
    pub tray_show_led: bool,
    #[serde(default = "default_true")]
    pub tray_show_formats: bool,

    // Audio & Hardware
    #[serde(default = "default_true")]
    pub auto_apply_on_connect: bool,
    #[serde(default)]
    pub auto_switch_default_on_dac_connect: bool,
    #[serde(default = "default_true")]
    pub auto_preamp_default: bool,
    #[serde(default)]
    pub safe_volume_limit_enabled: bool,
    #[serde(default = "default_safe_volume_limit")]
    pub safe_volume_limit_percent: u8,
    #[serde(default = "default_true")]
    pub peq_live_ram_preview: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: default_theme(),
            language: default_language(),
            show_system_audio_badge: true,
            hide_non_hardware_devices: false,
            remember_window_bounds: true,
            window_bounds: None,
            start_always_on_top: false,
            close_to_tray: true,
            autostart: false,
            start_to_tray: false,
            tray_show_profiles: true,
            tray_show_gain: true,
            tray_show_led: true,
            tray_show_formats: true,
            auto_apply_on_connect: true,
            auto_switch_default_on_dac_connect: false,
            auto_preamp_default: true,
            safe_volume_limit_enabled: false,
            safe_volume_limit_percent: default_safe_volume_limit(),
            peq_live_ram_preview: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigBackup {
    pub version: u32,
    pub settings: AppSettings,
    pub profiles: Vec<SceneProfile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverBrandInfo {
    pub id: String,
    pub name: String,
    pub brands_zh: String,
    pub brands_en: String,
    pub protocol: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppDiagnostics {
    pub app_version: String,
    pub data_dir: String,
    pub single_instance_active: bool,
    pub supported_drivers: Vec<DriverBrandInfo>,
    pub devices: Vec<UnifiedDevice>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoEqImportResult {
    pub preamp_db: f32,
    pub bands: Vec<PeqBand>,
    pub truncated: bool,
}
