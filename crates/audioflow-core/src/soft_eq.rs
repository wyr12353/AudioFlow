use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::model::{
    default_band_freq, default_peq_band, DriverCapabilities, FilterType, HardwareState, PeqBand,
    DEFAULT_BAND_FREQS,
};
use crate::storage;

pub const DEFAULT_SOFT_EQ_BAND_COUNT: usize = DEFAULT_BAND_FREQS.len();
pub const MIN_SOFT_EQ_BAND_COUNT: usize = 1;
pub const MAX_SOFT_EQ_BAND_COUNT: usize = audioflow_apo_protocol::MAX_BANDS;
pub const MIN_SOFT_EQ_Q: f32 = 0.1;
pub const MAX_SOFT_EQ_Q: f32 = 64.0;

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
        scheme_label: Some("AudioFlow DSP · 10–32B".to_string()),
        peq_bands: MAX_SOFT_EQ_BAND_COUNT as u8,
        peq_gain_min: -12.0,
        peq_gain_max: 12.0,
        peq_q_max: Some(MAX_SOFT_EQ_Q),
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
    if bands.is_empty() {
        return default_soft_eq_bands();
    }
    let count = bands
        .len()
        .clamp(MIN_SOFT_EQ_BAND_COUNT, MAX_SOFT_EQ_BAND_COUNT);
    let mut normalized = Vec::with_capacity(count);
    for (index, band) in bands.iter().take(count).enumerate() {
        let frequency = if band.freq.is_finite() {
            band.freq.clamp(20.0, 20_000.0)
        } else {
            default_band_freq(index, count)
        };
        let gain = if matches!(band.filter_type, FilterType::LP | FilterType::HP)
            || !band.gain.is_finite()
        {
            0.0
        } else {
            band.gain.clamp(-12.0, 12.0)
        };
        let q = if band.q.is_finite() {
            band.q.clamp(MIN_SOFT_EQ_Q, MAX_SOFT_EQ_Q)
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
    }
    normalized
}

fn next_soft_eq_frequency(bands: &[PeqBand]) -> f32 {
    let mut frequencies: Vec<f32> = bands
        .iter()
        .filter_map(|band| band.freq.is_finite().then_some(band.freq))
        .map(|frequency| frequency.clamp(20.0, 20_000.0))
        .collect();
    frequencies.sort_by(f32::total_cmp);
    frequencies.dedup_by(|a, b| (*a - *b).abs() < 0.5);

    let mut previous = 20.0_f64;
    let mut best = (20.0_f64, 20_000.0_f64, 0.0_f64);
    for &frequency in &frequencies {
        let high = frequency as f64;
        if high > previous * 1.01 {
            let span = (high / previous).ln();
            if span > best.2 {
                best = (previous, high, span);
            }
        }
        previous = previous.max(high);
    }
    if previous < 20_000.0 / 1.01 {
        let span = (20_000.0_f64 / previous).ln();
        if span > best.2 {
            best = (previous, 20_000.0, span);
        }
    }
    (best.0 * best.1).sqrt().round().clamp(20.0, 20_000.0) as f32
}

pub fn append_soft_eq_band(bands: &mut Vec<PeqBand>) -> Option<usize> {
    if bands.len() >= MAX_SOFT_EQ_BAND_COUNT {
        return None;
    }
    let index = bands.len();
    let mut band = default_peq_band(index as u8, next_soft_eq_frequency(bands));
    band.enabled = true;
    bands.push(band);
    Some(index)
}

pub fn remove_soft_eq_band(bands: &mut Vec<PeqBand>, index: usize) -> bool {
    if bands.len() <= MIN_SOFT_EQ_BAND_COUNT || index >= bands.len() {
        return false;
    }
    bands.remove(index);
    for (band_index, band) in bands.iter_mut().enumerate() {
        band.index = band_index as u8;
    }
    true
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

/// Older builds created 10 disabled, zero-gain bands. Treat that untouched
/// shape as "all bands off by default" and enable it for the new default.
fn enable_untouched_default_bands(bands: &mut [PeqBand]) {
    let untouched = bands.iter().all(|band| {
        !band.enabled && band.gain.abs() < 0.01 && band.filter_type == FilterType::PK
    });
    if untouched {
        for band in bands {
            band.enabled = true;
        }
    }
}

pub fn entry_to_hardware_state(entry: &SoftEqEntry) -> HardwareState {
    let mut bands = normalize_bands(&entry.bands);
    let mut bands_right = if entry.dual_channel_peq {
        normalize_bands(&entry.bands_right)
    } else {
        Vec::new()
    };
    if !entry.enabled {
        enable_untouched_default_bands(&mut bands);
        enable_untouched_default_bands(&mut bands_right);
    }
    HardwareState {
        firmware_version: None,
        peq_slot: 0,
        peq_enabled: entry.enabled,
        global_gain_db: entry.global_gain_db,
        bands,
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
        bands_right,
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

pub fn load_store_with_recovery() -> (HashMap<String, SoftEqEntry>, Option<String>) {
    let (store, warning) =
        storage::recover_json_file::<HashMap<String, SoftEqEntry>>(&store_path(), "soft_eq");
    (store.unwrap_or_default(), warning)
}

pub fn save_store(store: &HashMap<String, SoftEqEntry>) -> Result<(), String> {
    let json = serde_json::to_string_pretty(store).map_err(|error| error.to_string())?;
    storage::write_atomic(&store_path(), &json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_soft_eq_starts_at_ten_bands() {
        let bands = default_soft_eq_bands();
        assert_eq!(bands.len(), DEFAULT_SOFT_EQ_BAND_COUNT);
        assert_eq!(DEFAULT_SOFT_EQ_BAND_COUNT, 10);
        assert_eq!(MAX_SOFT_EQ_BAND_COUNT, 32);
        assert_eq!(soft_eq_capabilities().peq_q_max, Some(MAX_SOFT_EQ_Q));
    }

    #[test]
    fn soft_eq_bands_can_grow_to_the_protocol_maximum_and_shrink_to_one() {
        let mut bands = default_soft_eq_bands();
        while bands.len() < MAX_SOFT_EQ_BAND_COUNT {
            assert!(append_soft_eq_band(&mut bands).is_some());
        }
        assert_eq!(bands.len(), MAX_SOFT_EQ_BAND_COUNT);
        assert!(append_soft_eq_band(&mut bands).is_none());

        while bands.len() > MIN_SOFT_EQ_BAND_COUNT {
            let last = bands.len() - 1;
            assert!(remove_soft_eq_band(&mut bands, last));
        }
        assert_eq!(bands.len(), MIN_SOFT_EQ_BAND_COUNT);
        assert!(!remove_soft_eq_band(&mut bands, 0));
    }

    #[test]
    fn removing_a_middle_band_reindexes_the_remaining_bands() {
        let mut bands = default_soft_eq_bands();
        let removed_frequency = bands[4].freq;
        assert!(remove_soft_eq_band(&mut bands, 4));
        assert_eq!(bands.len(), 9);
        assert!(bands.iter().all(|band| band.freq != removed_frequency));
        assert!(bands
            .iter()
            .enumerate()
            .all(|(index, band)| band.index == index as u8));
    }

    #[test]
    fn normalize_preserves_custom_band_count_and_clamps_to_protocol_limit() {
        let five = default_soft_eq_bands()
            .into_iter()
            .take(5)
            .collect::<Vec<_>>();
        assert_eq!(normalize_bands(&five).len(), 5);
        assert_eq!(normalize_bands(&[]).len(), DEFAULT_SOFT_EQ_BAND_COUNT);

        let oversized = (0..40)
            .map(|index| default_peq_band(index as u8, 20.0 + index as f32 * 100.0))
            .collect::<Vec<_>>();
        assert_eq!(normalize_bands(&oversized).len(), MAX_SOFT_EQ_BAND_COUNT);
    }

    #[test]
    fn normalize_clamps_q_to_the_same_limit_exposed_by_capabilities() {
        let mut bands = default_soft_eq_bands();
        bands[0].q = 100.0;
        bands[1].q = f32::NAN;
        let normalized = normalize_bands(&bands);
        assert_eq!(normalized[0].q, MAX_SOFT_EQ_Q);
        assert_eq!(normalized[1].q, 1.41);
    }
}
