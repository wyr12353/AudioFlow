use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::model::{
    default_band_freq, default_peq_band, DriverCapabilities, FilterType, HardwareState, PeqBand,
    SoftDspExtras, DEFAULT_BAND_FREQS,
};
use crate::storage;

pub const DEFAULT_SOFT_EQ_BAND_COUNT: usize = DEFAULT_BAND_FREQS.len();
pub const MIN_SOFT_EQ_BAND_COUNT: usize = 1;
pub const MAX_SOFT_EQ_BAND_COUNT: usize = audioflow_apo_protocol::MAX_BANDS;
pub const MIN_SOFT_EQ_Q: f32 = 0.1;
pub const MAX_SOFT_EQ_Q: f32 = 64.0;
/// Shelving filters interpret Q as the RBJ shelf slope; slopes above 1.0 make
/// the biquad resonate / approach the unit circle, so keep them in the stable
/// range exposed to the UI.
pub const MAX_SOFT_EQ_SHELF_Q: f32 = 1.0;
/// Soft EQ global gain is a preamp: attenuation only, deep enough for +60 dB
/// of cumulative band boost.
pub const SOFT_EQ_GLOBAL_GAIN_RANGE: (f32, f32) = (-60.0, 0.0);

pub fn clamp_global_gain_db(db: f32) -> f32 {
    if db.is_finite() {
        db.clamp(SOFT_EQ_GLOBAL_GAIN_RANGE.0, SOFT_EQ_GLOBAL_GAIN_RANGE.1)
    } else {
        0.0
    }
}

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
    #[serde(default)]
    pub extras: SoftDspExtras,
}

pub fn soft_eq_capabilities() -> DriverCapabilities {
    DriverCapabilities {
        driver_id: "audioflow_apo".to_string(),
        driver_name: "AudioFlow DSP".to_string(),
        scheme_label: Some("AudioFlow DSP · 1–32B".to_string()),
        peq_bands: MAX_SOFT_EQ_BAND_COUNT as u8,
        peq_gain_min: -12.0,
        peq_gain_max: 12.0,
        peq_q_max: Some(MAX_SOFT_EQ_Q),
        shelf_q_is_slope: true,
        peq_uses_soft_eq: true,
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
        global_gain_range_db: Some(SOFT_EQ_GLOBAL_GAIN_RANGE),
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
        // Soft EQ live edits are published as preview snapshots and are only
        // persisted to soft_eq.json when the user saves. Keeping this false
        // makes the editor show the Save button and keeps edits dirty until
        // they are committed.
        instant_commit: false,
        ..Default::default()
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
        let shelf = matches!(band.filter_type, FilterType::LSQ | FilterType::HSQ);
        let q_max = if shelf {
            MAX_SOFT_EQ_SHELF_Q
        } else {
            MAX_SOFT_EQ_Q
        };
        let q = if band.q.is_finite() {
            band.q.clamp(MIN_SOFT_EQ_Q, q_max)
        } else if shelf {
            MAX_SOFT_EQ_SHELF_Q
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

/// Older builds created 10 disabled, zero-gain bands. This shape is treated
/// as the untouched legacy default and migrated once when the store loads.
fn is_untouched_default_bands(bands: &[PeqBand]) -> bool {
    !bands.is_empty()
        && bands.iter().all(|band| {
            !band.enabled && band.gain.abs() < 0.01 && band.filter_type == FilterType::PK
        })
}

fn enable_untouched_default_bands(bands: &mut [PeqBand]) -> bool {
    if !is_untouched_default_bands(bands) {
        return false;
    }
    for band in bands {
        band.enabled = true;
    }
    true
}

fn migrate_entry(entry: &mut SoftEqEntry) -> bool {
    let mut changed = false;
    let gain = clamp_global_gain_db(entry.global_gain_db);
    if gain.to_bits() != entry.global_gain_db.to_bits() {
        entry.global_gain_db = gain;
        changed = true;
    }
    let mut bands = normalize_bands(&entry.bands);
    if bands != entry.bands {
        entry.bands = bands.clone();
        changed = true;
    }
    let untuned = entry.global_gain_db.abs() < 0.01;
    if untuned && enable_untouched_default_bands(&mut bands) {
        entry.bands = bands;
        // An entirely untouched legacy entry represents the old default
        // shape, not a deliberate user choice: the new default enables both
        // the master toggle and the bands.
        entry.enabled = true;
        changed = true;
    }
    if entry.dual_channel_peq {
        let mut right = normalize_bands(&entry.bands_right);
        if right != entry.bands_right {
            entry.bands_right = right.clone();
            changed = true;
        }
        if untuned && enable_untouched_default_bands(&mut right) {
            entry.bands_right = right;
            entry.enabled = true;
            changed = true;
        }
    }
    changed
}

/// Migrates legacy entries in place. Returns true when the store must be saved
/// so the migration survives refreshes, app restarts and snapshot publishing.
pub fn migrate_store(store: &mut HashMap<String, SoftEqEntry>) -> bool {
    let mut changed = false;
    for entry in store.values_mut() {
        changed |= migrate_entry(entry);
    }
    changed
}

/// Merges AudioFlow DSP PEQ capabilities onto a 0-PEQ hardware DAC driver so
/// pure DACs (e.g. LUNA, Shanling UA/H, iBasso DC-Elite/Nunchaku) keep all
/// hardware amp/filter controls while gaining 1-32 band dual-channel Soft EQ.
pub fn merge_hybrid_soft_eq_capabilities(mut hw_caps: DriverCapabilities) -> DriverCapabilities {
    hw_caps.peq_bands = MAX_SOFT_EQ_BAND_COUNT as u8;
    hw_caps.peq_gain_min = -12.0;
    hw_caps.peq_gain_max = 12.0;
    hw_caps.peq_q_max = Some(MAX_SOFT_EQ_Q);
    hw_caps.shelf_q_is_slope = true;
    hw_caps.peq_uses_soft_eq = true;
    hw_caps.filter_types = vec![
        FilterType::PK,
        FilterType::LSQ,
        FilterType::HSQ,
        FilterType::LP,
        FilterType::HP,
    ];
    hw_caps.supports_ram_preview = true;
    hw_caps.has_peq_toggle = true;
    hw_caps.has_global_gain = true;
    hw_caps.global_gain_range_db = Some(SOFT_EQ_GLOBAL_GAIN_RANGE);
    hw_caps.instant_commit = false;
    hw_caps.scheme_label = Some(match hw_caps.scheme_label {
        Some(ref existing) if !existing.is_empty() => format!("{existing} + AudioFlow DSP"),
        _ => "AudioFlow DSP · 1–32B".to_string(),
    });
    hw_caps
}

pub fn entry_to_hardware_state(entry: &SoftEqEntry) -> HardwareState {
    let bands = normalize_bands(&entry.bands);
    let bands_right = if entry.dual_channel_peq {
        normalize_bands(&entry.bands_right)
    } else {
        Vec::new()
    };
    HardwareState {
        firmware_version: None,
        peq_slot: 0,
        peq_enabled: entry.enabled,
        global_gain_db: clamp_global_gain_db(entry.global_gain_db),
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
        soft_dsp_extras: entry.extras.clone().sanitized(),
    }
}

/// Applies Soft EQ PEQ & DSP extras onto an existing 0-PEQ hardware state without
/// clobbering hardware controls (`gain_mode`, `dac_filter`, `dac_work_mode`, etc.).
pub fn merge_soft_eq_into_hardware_state(hw: &mut HardwareState, soft: &HardwareState) {
    hw.peq_enabled = soft.peq_enabled;
    hw.global_gain_db = soft.global_gain_db;
    hw.bands = soft.bands.clone();
    hw.dual_channel_peq = soft.dual_channel_peq;
    hw.bands_right = soft.bands_right.clone();
    hw.soft_dsp_extras = soft.soft_dsp_extras.clone().sanitized();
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
        soft_dsp_extras: SoftDspExtras::default(),
    }
}

fn store_path() -> PathBuf {
    storage::app_data_dir().join("soft_eq.json")
}

pub fn load_store_with_recovery() -> (HashMap<String, SoftEqEntry>, Option<String>) {
    let (store, mut warning) =
        storage::recover_json_file::<HashMap<String, SoftEqEntry>>(&store_path(), "soft_eq");
    let mut store = store.unwrap_or_default();
    if migrate_store(&mut store) {
        if let Err(error) = save_store(&store) {
            let notice = format!("AudioFlow DSP configuration migration was not saved: {error}");
            warning = Some(match warning {
                Some(existing) => format!("{existing}; {notice}"),
                None => notice,
            });
        }
    }
    (store, warning)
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

    #[test]
    fn legacy_untouched_bands_migrate_and_are_marked_changed() {
        let mut entry = SoftEqEntry {
            device_name: "test".to_string(),
            endpoint_guid: "{11111111-1111-1111-1111-111111111111}".to_string(),
            enabled: false,
            global_gain_db: 0.0,
            bands: default_soft_eq_bands()
                .into_iter()
                .map(|mut band| {
                    band.enabled = false;
                    band
                })
                .collect(),
            dual_channel_peq: false,
            bands_right: Vec::new(),
            extras: SoftDspExtras::default(),
        };
        let mut store = HashMap::from([(entry.endpoint_guid.clone(), entry.clone())]);
        assert!(migrate_store(&mut store));
        let migrated = &store[&entry.endpoint_guid];
        assert!(migrated.bands.iter().all(|band| band.enabled));
        assert!(migrated.enabled, "untouched legacy default becomes enabled");
        assert!(!migrate_store(&mut store), "migration is one-shot");

        entry.bands[0].gain = 3.0;
        entry.bands[0].enabled = false;
        let mut touched = HashMap::from([(entry.endpoint_guid.clone(), entry)]);
        assert!(!migrate_store(&mut touched));
    }

    #[test]
    fn soft_eq_requires_explicit_save() {
        assert!(!soft_eq_capabilities().instant_commit);
    }

    #[test]
    fn soft_eq_shelf_q_is_clamped_to_the_stable_range() {
        let mut bands = default_soft_eq_bands();
        bands[0].filter_type = FilterType::LSQ;
        bands[0].q = 64.0;
        bands[1].filter_type = FilterType::HSQ;
        bands[1].q = f32::NAN;
        let normalized = normalize_bands(&bands);
        assert_eq!(normalized[0].q, MAX_SOFT_EQ_SHELF_Q);
        assert_eq!(normalized[1].q, MAX_SOFT_EQ_SHELF_Q);
        assert_eq!(
            soft_eq_capabilities().global_gain_range_db,
            Some((-60.0, 0.0))
        );
    }

    #[test]
    fn soft_eq_global_gain_is_clamped_on_migration_and_export() {
        assert_eq!(clamp_global_gain_db(12.0), 0.0);
        assert_eq!(clamp_global_gain_db(-120.0), -60.0);
        assert_eq!(clamp_global_gain_db(f32::NAN), 0.0);

        let mut entry = SoftEqEntry {
            device_name: "test".to_string(),
            endpoint_guid: "{11111111-1111-1111-1111-111111111111}".to_string(),
            enabled: true,
            global_gain_db: 100.0,
            bands: default_soft_eq_bands(),
            dual_channel_peq: false,
            bands_right: Vec::new(),
            extras: SoftDspExtras::default(),
        };
        let mut store = HashMap::from([(entry.endpoint_guid.clone(), entry.clone())]);
        assert!(migrate_store(&mut store));
        assert_eq!(store[&entry.endpoint_guid].global_gain_db, 0.0);
        entry.global_gain_db = 100.0;
        assert_eq!(entry_to_hardware_state(&entry).global_gain_db, 0.0);
        entry.global_gain_db = -40.0;
        assert_eq!(entry_to_hardware_state(&entry).global_gain_db, -40.0);
    }

    #[test]
    fn hybrid_merge_preserves_hardware_controls_and_mounts_soft_eq() {
        let mut hw_caps = soft_eq_capabilities();
        hw_caps.driver_id = "test_0peq_dac".into();
        hw_caps.is_software_eq = false;
        hw_caps.peq_uses_soft_eq = false;
        hw_caps.peq_bands = 0;
        hw_caps.has_gain_mode = true;
        hw_caps.has_dac_filter = true;
        hw_caps.has_led_switch = true;

        let merged = merge_hybrid_soft_eq_capabilities(hw_caps);
        assert!(!merged.is_software_eq);
        assert!(merged.peq_uses_soft_eq);
        assert!(merged.uses_soft_eq_peq());
        assert!(merged.has_gain_mode);
        assert!(merged.has_dac_filter);
        assert!(merged.has_led_switch);
        assert_eq!(merged.peq_bands, MAX_SOFT_EQ_BAND_COUNT as u8);
        assert!(merged.supports_dual_channel_peq());

        let mut hw = default_hardware_state();
        hw.gain_mode = Some(crate::model::GainMode::High);
        hw.dac_filter = Some(crate::model::DacFilter::NonOS);
        hw.led_enabled = Some(false);

        let mut soft = default_hardware_state();
        soft.global_gain_db = -3.5;
        soft.soft_dsp_extras.balance_db = -2.0;
        soft.soft_dsp_extras.crossfeed_mode = 1;
        merge_soft_eq_into_hardware_state(&mut hw, &soft);

        assert_eq!(hw.gain_mode, Some(crate::model::GainMode::High));
        assert_eq!(hw.dac_filter, Some(crate::model::DacFilter::NonOS));
        assert_eq!(hw.led_enabled, Some(false));
        assert!((hw.global_gain_db - (-3.5)).abs() < 1e-6);
        assert!((hw.soft_dsp_extras.balance_db - (-2.0)).abs() < 1e-6);
        assert_eq!(hw.soft_dsp_extras.crossfeed_mode, 1);
    }
}
