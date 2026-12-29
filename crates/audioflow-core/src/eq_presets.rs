//! Built-in curated parametric EQ curves for music listening and competitive FPS gaming.

use crate::model::{default_band_freq, default_peq_band, DriverCapabilities, FilterType, PeqBand};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EqPresetCategory {
    Music,
    Gaming,
}

#[derive(Debug, Clone, Copy)]
pub struct EqPresetBand {
    pub filter_type: FilterType,
    pub freq: f32,
    pub gain: f32,
    pub q: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct BuiltinEqPreset {
    pub id: &'static str,
    pub category: EqPresetCategory,
    pub name_key: &'static str,
    pub desc_key: &'static str,
    pub bands: &'static [EqPresetBand],
}

const fn b(filter_type: FilterType, freq: f32, gain: f32, q: f32) -> EqPresetBand {
    EqPresetBand {
        filter_type,
        freq,
        gain,
        q,
    }
}

pub const BUILTIN_EQ_PRESETS: &[BuiltinEqPreset] = &[
    // --- Music ---
    BuiltinEqPreset {
        id: "pop",
        category: EqPresetCategory::Music,
        name_key: "eqPresetPop",
        desc_key: "eqPresetPopDesc",
        bands: &[
            b(FilterType::LSQ, 65.0, 2.5, 0.71),
            b(FilterType::PK, 125.0, 1.5, 1.10),
            b(FilterType::PK, 320.0, -1.0, 1.20),
            b(FilterType::PK, 2500.0, 1.8, 1.40),
            b(FilterType::PK, 4800.0, 1.5, 1.80),
            b(FilterType::HSQ, 10000.0, 1.5, 0.71),
        ],
    },
    BuiltinEqPreset {
        id: "classical",
        category: EqPresetCategory::Music,
        name_key: "eqPresetClassical",
        desc_key: "eqPresetClassicalDesc",
        bands: &[
            b(FilterType::LSQ, 45.0, 1.5, 0.71),
            b(FilterType::PK, 220.0, 1.0, 1.00),
            b(FilterType::PK, 1200.0, 0.8, 1.20),
            b(FilterType::PK, 3200.0, 0.6, 1.40),
            b(FilterType::PK, 6500.0, 1.8, 1.60),
            b(FilterType::HSQ, 12000.0, 2.0, 0.71),
        ],
    },
    BuiltinEqPreset {
        id: "vocal",
        category: EqPresetCategory::Music,
        name_key: "eqPresetVocal",
        desc_key: "eqPresetVocalDesc",
        bands: &[
            b(FilterType::LSQ, 80.0, -1.5, 0.71),
            b(FilterType::PK, 250.0, -1.2, 1.20),
            b(FilterType::PK, 1800.0, 2.2, 1.30),
            b(FilterType::PK, 3200.0, 2.5, 1.60),
            b(FilterType::PK, 6500.0, -1.0, 2.40),
            b(FilterType::HSQ, 11000.0, 1.2, 0.71),
        ],
    },
    BuiltinEqPreset {
        id: "bass_boost",
        category: EqPresetCategory::Music,
        name_key: "eqPresetBassBoost",
        desc_key: "eqPresetBassBoostDesc",
        bands: &[
            b(FilterType::LSQ, 55.0, 4.5, 0.71),
            b(FilterType::PK, 105.0, 2.5, 1.15),
            b(FilterType::PK, 280.0, -1.5, 1.20),
            b(FilterType::PK, 3000.0, 0.8, 1.30),
            b(FilterType::HSQ, 10000.0, 0.8, 0.71),
        ],
    },
    BuiltinEqPreset {
        id: "acg",
        category: EqPresetCategory::Music,
        name_key: "eqPresetAcg",
        desc_key: "eqPresetAcgDesc",
        bands: &[
            b(FilterType::LSQ, 60.0, 3.2, 0.71),
            b(FilterType::PK, 130.0, 1.5, 1.20),
            b(FilterType::PK, 350.0, -1.5, 1.20),
            b(FilterType::PK, 3500.0, 2.0, 1.50),
            b(FilterType::PK, 8500.0, 2.2, 1.80),
            b(FilterType::HSQ, 13000.0, 1.8, 0.71),
        ],
    },
    // --- Gaming / FPS ---
    BuiltinEqPreset {
        id: "cs2",
        category: EqPresetCategory::Gaming,
        name_key: "eqPresetCs2",
        desc_key: "eqPresetCs2Desc",
        bands: &[
            b(FilterType::LSQ, 65.0, -4.5, 0.71),
            b(FilterType::PK, 160.0, -2.5, 1.10),
            b(FilterType::PK, 350.0, -1.5, 1.20),
            b(FilterType::PK, 1600.0, 2.0, 1.30),
            b(FilterType::PK, 3000.0, 3.5, 1.50),
            b(FilterType::PK, 4800.0, 3.2, 1.60),
            b(FilterType::PK, 8500.0, -1.5, 2.00),
        ],
    },
    BuiltinEqPreset {
        id: "delta_force",
        category: EqPresetCategory::Gaming,
        name_key: "eqPresetDeltaForce",
        desc_key: "eqPresetDeltaForceDesc",
        bands: &[
            b(FilterType::LSQ, 60.0, -5.0, 0.71),
            b(FilterType::PK, 140.0, -3.0, 1.10),
            b(FilterType::PK, 300.0, -1.5, 1.20),
            b(FilterType::PK, 1400.0, 2.5, 1.30),
            b(FilterType::PK, 2800.0, 3.8, 1.50),
            b(FilterType::PK, 4500.0, 3.5, 1.60),
            b(FilterType::PK, 7000.0, 2.0, 1.80),
            b(FilterType::HSQ, 12000.0, -1.5, 0.71),
        ],
    },
    BuiltinEqPreset {
        id: "fps_footsteps",
        category: EqPresetCategory::Gaming,
        name_key: "eqPresetFpsFootsteps",
        desc_key: "eqPresetFpsFootstepsDesc",
        bands: &[
            b(FilterType::LSQ, 70.0, -4.0, 0.71),
            b(FilterType::PK, 180.0, -2.0, 1.10),
            b(FilterType::PK, 2000.0, 2.2, 1.30),
            b(FilterType::PK, 4000.0, 3.5, 1.50),
            b(FilterType::PK, 6500.0, 2.0, 1.80),
            b(FilterType::HSQ, 12000.0, -1.0, 0.71),
        ],
    },
];

pub fn find_builtin_eq_preset(id: &str) -> Option<&'static BuiltinEqPreset> {
    BUILTIN_EQ_PRESETS.iter().find(|p| p.id == id)
}

/// Adapts a built-in EQ preset to the target device's band count, supported filter types,
/// gain bounds, and Q ceiling, padding unused slots with flat disabled bands.
pub fn build_bands_for_device(
    preset: &BuiltinEqPreset,
    band_count: usize,
    caps: Option<&DriverCapabilities>,
) -> Vec<PeqBand> {
    let target_len = band_count.max(1);
    let gain_min = caps.map(|c| c.peq_gain_min).unwrap_or(-12.0);
    let gain_max = caps.map(|c| c.peq_gain_max).unwrap_or(12.0);
    let q_max = caps.map_or(16.0, |c| c.q_max());
    let supports_ft = |ft: FilterType| -> bool {
        caps.map(|c| c.filter_types.is_empty() || c.filter_types.contains(&ft))
            .unwrap_or(true)
    };

    let mut out = Vec::with_capacity(target_len);
    for (idx, src) in preset.bands.iter().take(target_len).enumerate() {
        let filter_type = if supports_ft(src.filter_type) {
            src.filter_type
        } else {
            FilterType::PK
        };
        let mut band = PeqBand {
            index: idx as u8,
            enabled: true,
            filter_type,
            freq: src.freq.clamp(20.0, 20_000.0),
            gain: src.gain.clamp(gain_min, gain_max),
            q: src.q.clamp(0.1, q_max),
        };
        if let Some(c) = caps {
            c.normalize_band_limits(idx, &mut band);
        }
        out.push(band);
    }

    while out.len() < target_len {
        let idx = out.len();
        // Padding bands are inert placeholders, not part of the preset.
        let mut band = default_peq_band(idx as u8, default_band_freq(idx, target_len));
        band.enabled = false;
        if let Some(c) = caps {
            c.normalize_band_limits(idx, &mut band);
        }
        out.push(band);
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_builtin_presets_build_cleanly_for_10_band_and_pk_only_devices() {
        let pk_only = DriverCapabilities {
            driver_id: "test".into(),
            driver_name: "Test".into(),
            scheme_label: None,
            peq_bands: 5,
            peq_gain_min: -3.0,
            peq_gain_max: 3.0,
            peq_q_max: Some(1.5),
            shelf_q_is_slope: false,
            peq_uses_soft_eq: false,
            filter_types: vec![FilterType::PK],
            supports_ram_preview: true,
            has_peq_toggle: true,
            has_global_gain: true,
            global_gain_range_db: None,
            has_gain_mode: false,
            has_medium_gain: false,
            has_dac_filter: false,
            dac_filters: vec![],
            has_dac_work_mode: false,
            dac_work_mode_labels: None,
            has_dac_balance: false,
            balance_max: None,
            has_mic_gain: false,
            has_led_switch: false,
            has_dre_switch: false,
            has_depop_switch: false,
            peq_slots: vec![],
            extra_controls: vec![],
            is_software_eq: false,
            write_only: false,
            instant_commit: false,
            ..Default::default()
        };

        for preset in BUILTIN_EQ_PRESETS {
            let full = build_bands_for_device(preset, 10, None);
            assert_eq!(full.len(), 10);
            assert!(full.iter().take(preset.bands.len()).all(|b| b.enabled));
            assert!(full.iter().skip(preset.bands.len()).all(|b| !b.enabled));

            let clamped = build_bands_for_device(preset, 5, Some(&pk_only));
            assert_eq!(clamped.len(), 5);
            for (i, band) in clamped.iter().enumerate() {
                assert_eq!(band.index, i as u8);
                assert_eq!(band.filter_type, FilterType::PK);
                assert!(band.gain >= -3.0 && band.gain <= 3.0);
                assert!(band.q >= 0.1 && band.q <= 1.5);
            }
        }
    }
}
