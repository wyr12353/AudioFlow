use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::model::{
    default_peq_band, DriverCapabilities, FilterType, HardwareState, PeqBand, DEFAULT_BAND_FREQS,
};
use crate::storage;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoftEqEntry {
    pub device_name: String,
    pub endpoint_guid: String,
    pub enabled: bool,
    pub global_gain_db: f32,
    pub bands: Vec<PeqBand>,
    #[serde(default)]
    pub dual_channel_peq: bool,
    #[serde(default)]
    pub bands_right: Vec<PeqBand>,
}

pub fn soft_eq_capabilities() -> DriverCapabilities {
    DriverCapabilities {
        driver_id: "audioflow_apo".to_string(),
        driver_name: "AudioFlow DSP".to_string(),
        scheme_label: Some("AudioFlow DSP · 10B".to_string()),
        peq_bands: 10,
        peq_gain_min: -12.0,
        peq_gain_max: 12.0,
        peq_q_max: None,
        filter_types: vec![
            FilterType::PK,
            FilterType::LSQ,
            FilterType::HSQ,
            FilterType::LP,
            FilterType::HP,
        ],
        supports_ram_preview: true,
        has_peq_toggle: true,
        has_global_gain: true,
        global_gain_range_db: None,
        has_gain_mode: false,
        has_medium_gain: false,
        has_dac_filter: false,
        dac_filters: Vec::new(),
        has_dac_work_mode: false,
        dac_work_mode_labels: None,
        has_dac_balance: false,
        balance_max: None,
        has_mic_gain: false,
        has_led_switch: false,
        has_dre_switch: false,
        has_depop_switch: false,
        peq_slots: Vec::new(),
        extra_controls: Vec::new(),
        is_software_eq: true,
        write_only: false,
        instant_commit: true,
    }
}

pub fn default_soft_eq_bands() -> Vec<PeqBand> {
    DEFAULT_BAND_FREQS
        .iter()
        .enumerate()
        .map(|(index, &frequency)| default_peq_band(index as u8, frequency))
        .collect()
}

pub fn normalize_bands(bands: &[PeqBand]) -> Vec<PeqBand> {
    let mut normalized = Vec::with_capacity(DEFAULT_BAND_FREQS.len());
    for (index, &default_frequency) in DEFAULT_BAND_FREQS.iter().enumerate() {
        if let Some(band) = bands.get(index) {
            let frequency = if band.freq.is_finite() {
                band.freq.clamp(20.0, 20_000.0)
            } else {
                default_frequency
            };
            let gain = if matches!(band.filter_type, FilterType::LP | FilterType::HP)
                || !band.gain.is_finite()
            {
                0.0
            } else {
                band.gain.clamp(-12.0, 12.0)
            };
            let q = if band.q.is_finite() {
                band.q.clamp(0.1, 16.0)
            } else {
                1.41
            };
            normalized.push(PeqBand {
                index: index as u8,
                enabled: band.enabled,
                filter_type: band.filter_type,
                freq: frequency,
                gain,
                q,
            });
        } else {
            normalized.push(default_peq_band(index as u8, default_frequency));
        }
    }
    normalized
}

pub fn extract_endpoint_guid(endpoint_id: &str) -> Option<String> {
    let start = endpoint_id.rfind('{')?;
    let rest = &endpoint_id[start..];
    let end = rest.find('}')?;
    let guid = &rest[..=end];
    if guid.len() >= 10 && guid.contains('-') {
        Some(guid.to_ascii_lowercase())
    } else {
        None
    }
}

pub fn entry_to_hardware_state(entry: &SoftEqEntry) -> HardwareState {
    HardwareState {
        firmware_version: None,
        peq_slot: 0,
        peq_enabled: entry.enabled,
        global_gain_db: entry.global_gain_db,
        bands: normalize_bands(&entry.bands),
        gain_mode: None,
        dac_filter: None,
        dac_work_mode: None,
        dac_balance: None,
        mic_gain_db: None,
        led_enabled: None,
        dre_enabled: None,
        depop_enabled: None,
        extra_values: Default::default(),
        dual_channel_peq: entry.dual_channel_peq,
        bands_right: if entry.dual_channel_peq {
            normalize_bands(&entry.bands_right)
        } else {
            Vec::new()
        },
    }
}

pub fn default_hardware_state() -> HardwareState {
    HardwareState {
        firmware_version: None,
        peq_slot: 0,
        peq_enabled: true,
        global_gain_db: 0.0,
        bands: default_soft_eq_bands(),
        gain_mode: None,
        dac_filter: None,
        dac_work_mode: None,
        dac_balance: None,
        mic_gain_db: None,
        led_enabled: None,
        dre_enabled: None,
        depop_enabled: None,
        extra_values: Default::default(),
        dual_channel_peq: false,
        bands_right: Vec::new(),
    }
}

fn store_path() -> PathBuf {
    storage::app_data_dir().join("soft_eq.json")
}

pub fn load_store() -> HashMap<String, SoftEqEntry> {
    load_store_with_recovery().0
}

pub fn load_store_with_recovery() -> (HashMap<String, SoftEqEntry>, Option<String>) {
    let (store, warning) =
        storage::recover_json_file::<HashMap<String, SoftEqEntry>>(&store_path(), "soft_eq");
    (store.unwrap_or_default(), warning)
}

pub fn save_store(store: &HashMap<String, SoftEqEntry>) -> Result<(), String> {
    let json = serde_json::to_string_pretty(store).map_err(|error| error.to_string())?;
    storage::write_atomic(&store_path(), &json)
}
