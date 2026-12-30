use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const DEFAULT_BAND_FREQS: [f32; 10] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

/// Standard ISO 1/3-octave 31-band graphic EQ center frequencies (20 Hz – 20 kHz).
pub const DEFAULT_31_BAND_FREQS: [f32; 31] = [
    20.0, 25.0, 31.5, 40.0, 50.0, 63.0, 80.0, 100.0, 125.0, 160.0, 200.0, 250.0, 315.0, 400.0,
    500.0, 630.0, 800.0, 1000.0, 1250.0, 1600.0, 2000.0, 2500.0, 3150.0, 4000.0, 5000.0, 6300.0,
    8000.0, 10000.0, 12500.0, 16000.0, 20000.0,
];

/// Returns a unique, monotonically increasing default center frequency for band `idx` out of
/// `total_bands` (10-band octave table, 31-band ISO 1/3-octave table, or log-spaced fallback).
pub fn default_band_freq(idx: usize, total_bands: usize) -> f32 {
    if total_bands <= DEFAULT_BAND_FREQS.len() && idx < DEFAULT_BAND_FREQS.len() {
        return DEFAULT_BAND_FREQS[idx];
    }
    if total_bands == DEFAULT_31_BAND_FREQS.len() && idx < DEFAULT_31_BAND_FREQS.len() {
        return DEFAULT_31_BAND_FREQS[idx];
    }
    let denom = total_bands.saturating_sub(1).max(1) as f64;
    let ratio = (idx.min(total_bands.saturating_sub(1)) as f64) / denom;
    let freq = 20.0 * (20_000.0_f64 / 20.0).powf(ratio);
    (freq.round() as f32).clamp(20.0, 20_000.0)
}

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
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DacWorkMode {
    ClassAB,
    ClassH,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
        enabled: true,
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

/// Convert `snake_case` driver keys into PascalCase suffixes for locale keys.
fn snake_to_pascal(snake: &str) -> String {
    let mut out = String::with_capacity(snake.len());
    for part in snake.split('_').filter(|s| !s.is_empty()) {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    out
}

/// Locale key for an `ExtraControlSpec` label, derived deterministically from its `key`.
pub fn extra_control_label_key(key: &str) -> String {
    match key {
        "kt_adc_gain" | "ttgk_adc_gain" => "extraDigitalAdcGain".to_string(),
        "dx1_mute" | "d900_mute" | "fiio_hw_mute" => "extraHardwareMute".to_string(),
        "restore_factory" => "factoryResetBtn".to_string(),
        other => format!("extra{}", snake_to_pascal(other)),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkModeLabels {
    /// Locale keys resolved by the UI for the active language (`ab` = ClassAB slot, `h` = ClassH slot).
    #[serde(default)]
    pub ab_key: String,
    #[serde(default)]
    pub h_key: String,
}

impl WorkModeLabels {
    pub fn new(ab_key: &str, h_key: &str) -> Self {
        Self {
            ab_key: ab_key.to_string(),
            h_key: h_key.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtraControlOption {
    pub value: i32,
    /// Literal label (always shown when `label_key` is `None`; also the English fallback in JSON).
    pub label: String,
    /// Optional locale key resolved by the UI for the active language.
    #[serde(default)]
    pub label_key: Option<String>,
    /// Optional `{n}` substitution for localized templates such as `Custom {n}`.
    #[serde(default)]
    pub label_num: Option<u32>,
}

impl ExtraControlOption {
    /// Translatable label template containing `{n}` (e.g. `Custom {n}` / `自定义 {n}`).
    pub fn i18n_num(value: i32, label_key: &str, n: u32, label_en_prefix: &str) -> Self {
        Self {
            value,
            label: format!("{label_en_prefix} {n}"),
            label_key: Some(label_key.to_string()),
            label_num: Some(n),
        }
    }
}

/// Non-translatable literal option label (acronyms, voltages, vendor codes like `F1`/`4V`).
pub fn opt_lit(value: i32, label: &str) -> ExtraControlOption {
    ExtraControlOption {
        value,
        label: label.to_string(),
        label_key: None,
        label_num: None,
    }
}

/// Translatable option label looked up by `label_key` (with `label_en` fallback in JSON).
pub fn opt_i18n(value: i32, label_key: &str, label_en: &str) -> ExtraControlOption {
    ExtraControlOption {
        value,
        label: label_en.to_string(),
        label_key: Some(label_key.to_string()),
        label_num: None,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ExtraControlKind {
    Toggle,
    Select {
        options: Vec<ExtraControlOption>,
    },
    Slider {
        min: i32,
        max: i32,
        step: i32,
        scale: f32,
        unit: String,
    },
    Action,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtraControlSpec {
    pub key: String,
    /// Locale key resolved by the UI (`extra_control_label_key(key)` by default).
    #[serde(default)]
    pub label_key: String,
    #[serde(flatten)]
    pub kind: ExtraControlKind,
    #[serde(default)]
    pub reloads_state: bool,
}

impl ExtraControlSpec {
    pub fn toggle(key: &str) -> Self {
        Self {
            key: key.to_string(),
            label_key: extra_control_label_key(key),
            kind: ExtraControlKind::Toggle,
            reloads_state: false,
        }
    }

    pub fn select(key: &str, options: &[ExtraControlOption]) -> Self {
        Self {
            key: key.to_string(),
            label_key: extra_control_label_key(key),
            kind: ExtraControlKind::Select {
                options: options.to_vec(),
            },
            reloads_state: false,
        }
    }

    pub fn action(key: &str) -> Self {
        Self {
            key: key.to_string(),
            label_key: extra_control_label_key(key),
            kind: ExtraControlKind::Action,
            reloads_state: true,
        }
    }

    pub fn select_reloading(key: &str, options: &[ExtraControlOption]) -> Self {
        let mut s = Self::select(key, options);
        s.reloads_state = true;
        s
    }

    pub fn slider(key: &str, min: i32, max: i32, step: i32, scale: f32, unit: &str) -> Self {
        Self {
            key: key.to_string(),
            label_key: extra_control_label_key(key),
            kind: ExtraControlKind::Slider {
                min,
                max,
                step,
                scale,
                unit: unit.to_string(),
            },
            reloads_state: false,
        }
    }

    pub fn hw_volume(min: i32, max: i32, step: i32, scale: f32, unit: &str) -> Self {
        Self::slider("hw_volume", min, max, step, scale, unit)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverCapabilities {
    pub driver_id: String,
    pub driver_name: String,
    pub scheme_label: Option<String>,
    pub peq_bands: u8,
    pub peq_gain_min: f32,
    pub peq_gain_max: f32,
    #[serde(default)]
    pub peq_q_max: Option<f32>,
    /// Shelving filters store RBJ slope (0.1..=1.0) in `PeqBand::q` rather than resonant Q.
    #[serde(default)]
    pub shelf_q_is_slope: bool,
    /// True when PEQ is served by AudioFlow DSP Soft EQ (either pure Soft EQ or
    /// fused onto a 0-PEQ hardware DAC such as LUNA / Shanling / iBasso).
    #[serde(default)]
    pub peq_uses_soft_eq: bool,
    pub filter_types: Vec<FilterType>,
    /// Optional per-band filter menus (same order as bands). When a non-empty entry
    /// is present it overrides the global `filter_types` for that band index.
    #[serde(default)]
    pub band_filter_types: Option<Vec<Vec<FilterType>>>,
    /// Optional per-band Q (or shelf slope) upper limits, overriding `peq_q_max`.
    #[serde(default)]
    pub band_q_max: Option<Vec<f32>>,
    /// Optional per-band Q (or shelf slope) lower limits (defaults to `0.1`).
    #[serde(default)]
    pub band_q_min: Option<Vec<f32>>,
    /// Optional per-band `(freq_min_hz, freq_max_hz)` ranges (defaults to `20..=20000`).
    #[serde(default)]
    pub band_freq_ranges: Option<Vec<(f32, f32)>>,
    pub supports_ram_preview: bool,
    pub has_peq_toggle: bool,
    pub has_global_gain: bool,
    #[serde(default)]
    pub global_gain_range_db: Option<(f32, f32)>,
    pub has_gain_mode: bool,
    #[serde(default)]
    pub has_medium_gain: bool,
    pub has_dac_filter: bool,
    #[serde(default)]
    pub dac_filters: Vec<DacFilter>,
    pub has_dac_work_mode: bool,
    #[serde(default)]
    pub dac_work_mode_labels: Option<WorkModeLabels>,
    pub has_dac_balance: bool,
    #[serde(default)]
    pub balance_max: Option<i8>,
    pub has_mic_gain: bool,
    #[serde(default)]
    pub has_led_switch: bool,
    #[serde(default)]
    pub has_dre_switch: bool,
    #[serde(default)]
    pub has_depop_switch: bool,
    #[serde(default)]
    pub peq_slots: Vec<ExtraControlOption>,
    #[serde(default)]
    pub extra_controls: Vec<ExtraControlSpec>,
    #[serde(default)]
    pub is_software_eq: bool,
    #[serde(default)]
    pub write_only: bool,
    #[serde(default)]
    pub instant_commit: bool,
}

impl DriverCapabilities {
    /// True whenever PEQ runs through AudioFlow DSP (pure Soft EQ or hybrid 0-PEQ DAC).
    pub fn uses_soft_eq_peq(&self) -> bool {
        self.is_software_eq || self.peq_uses_soft_eq
    }

    /// Returns true for backends that expose independent Left & Right PEQ filter banks.
    pub fn supports_dual_channel_peq(&self) -> bool {
        self.uses_soft_eq_peq()
            || matches!(
                self.driver_id.as_str(),
                "audioflow_apo" | "rme" | "minidsp" | "topping"
            )
    }

    /// Whether live drag previews may push RAM edits directly to hardware.
    /// Write-only devices never support RAM-only preview: their edits must stay
    /// in the draft until the user confirms the explicit write-only save modal.
    pub fn can_live_preview_peq(&self) -> bool {
        self.supports_ram_preview && !self.write_only
    }

    /// Q is the only numeric PEQ limit without a universal hardware range.
    pub fn q_max(&self) -> f32 {
        self.peq_q_max.unwrap_or(16.0).max(0.1)
    }

    /// True when `PeqBand::q` on LSQ/HSQ represents RBJ shelf slope `S` (0.1..=1.0)
    /// rather than resonant Q. Soft EQ and hardware whose firmware takes shelf
    /// slope directly (FiiO QX13, advertised via `shelf_q_is_slope`) use slope
    /// semantics; other hardware takes Q.
    pub fn uses_shelf_slope(&self) -> bool {
        self.uses_soft_eq_peq() || self.shelf_q_is_slope
    }

    /// Maximum Q (or slope for slope-based shelves) allowed for a filter type.
    pub fn q_max_for_filter(&self, filter_type: FilterType) -> f32 {
        let q = self.q_max();
        if self.uses_shelf_slope() && matches!(filter_type, FilterType::LSQ | FilterType::HSQ) {
            q.min(1.0)
        } else {
            q
        }
    }

    /// Filter types selectable for a specific band index. Falls back to the
    /// global `filter_types` list when no per-band menu is configured.
    pub fn filter_types_for_band(&self, band_index: usize) -> &[FilterType] {
        self.band_filter_types
            .as_ref()
            .and_then(|bands| bands.get(band_index))
            .filter(|list| !list.is_empty())
            .map(Vec::as_slice)
            .unwrap_or(self.filter_types.as_slice())
    }

    /// Maximum Q (or shelf slope) allowed on a specific band, honoring per-band
    /// limits such as RME Bass/Treble shelves (`Q <= 1.5`).
    pub fn q_max_for_band_filter(&self, band_index: usize, filter_type: FilterType) -> f32 {
        let base = self
            .band_q_max
            .as_ref()
            .and_then(|bands| bands.get(band_index))
            .copied()
            .filter(|q| q.is_finite() && *q >= 0.1)
            .unwrap_or_else(|| self.q_max());
        if self.uses_shelf_slope() && matches!(filter_type, FilterType::LSQ | FilterType::HSQ) {
            base.min(1.0)
        } else {
            base
        }
    }

    /// Minimum Q (or shelf slope) allowed on a specific band (defaults to `0.1`,
    /// or `0.5` on hardware such as RME whose SysEx Q floor is `0.5`).
    pub fn q_min_for_band_filter(&self, band_index: usize, _filter_type: FilterType) -> f32 {
        self.band_q_min
            .as_ref()
            .and_then(|bands| bands.get(band_index))
            .copied()
            .filter(|q| q.is_finite() && *q >= 0.01)
            .unwrap_or(0.1)
    }

    /// Allowed center-frequency range in Hz for a specific band (defaults to 20–20000 Hz).
    pub fn freq_range_for_band(&self, band_index: usize) -> (f32, f32) {
        self.band_freq_ranges
            .as_ref()
            .and_then(|ranges| ranges.get(band_index))
            .copied()
            .filter(|(lo, hi)| lo.is_finite() && hi.is_finite() && *lo < *hi)
            .unwrap_or((20.0, 20_000.0))
    }

    /// Allowed `(q_min, q_max)` pair for a band (guaranteed finite with `q_min <= q_max`).
    pub fn q_range_for_band_filter(&self, band_index: usize, filter_type: FilterType) -> (f32, f32) {
        let q_min = self.q_min_for_band_filter(band_index, filter_type);
        let q_max = self.q_max_for_band_filter(band_index, filter_type).max(q_min);
        (q_min, q_max)
    }

    /// Filter types menu for a band that is safe for UI pickers (never empty;
    /// defaults to `[PK]` if neither per-band nor global menus provide any type).
    pub fn selectable_filter_types_for_band(&self, band_index: usize) -> Vec<FilterType> {
        let menu = self.filter_types_for_band(band_index);
        if menu.is_empty() {
            vec![FilterType::PK]
        } else {
            menu.to_vec()
        }
    }

    /// Maps a requested filter type onto an explicitly configured per-band menu
    /// (first entry as fallback). Drivers without `band_filter_types` keep the
    /// caller's filter type untouched so firmware LP/HP readbacks are never
    /// rewritten into `filter_types[0]` behind the user's back.
    pub fn normalize_filter_type_for_band(
        &self,
        band_index: usize,
        filter_type: FilterType,
    ) -> FilterType {
        let Some(allowed) = self
            .band_filter_types
            .as_ref()
            .and_then(|bands| bands.get(band_index))
            .filter(|list| !list.is_empty())
        else {
            return filter_type;
        };
        if allowed.contains(&filter_type) {
            filter_type
        } else {
            allowed[0]
        }
    }

    /// Applies only explicitly declared per-band overrides (`band_filter_types`,
    /// `band_freq_ranges`, `band_q_min`/`band_q_max`) to a band. Bands/devices
    /// without per-band overrides are left unchanged (preserving firmware
    /// filter/Q/frequency fidelity). Shared by UI edits and profile refits.
    pub fn normalize_band_limits(&self, band_index: usize, band: &mut PeqBand) {
        band.filter_type = self.normalize_filter_type_for_band(band_index, band.filter_type);
        if let Some((lo, hi)) = self
            .band_freq_ranges
            .as_ref()
            .and_then(|ranges| ranges.get(band_index))
            .copied()
            .filter(|(lo, hi)| lo.is_finite() && hi.is_finite() && *lo < *hi)
        {
            band.freq = if band.freq.is_finite() {
                band.freq.clamp(lo, hi)
            } else {
                1_000.0_f32.clamp(lo, hi)
            };
        }
        let has_band_q = self
            .band_q_min
            .as_ref()
            .is_some_and(|v| v.get(band_index).is_some_and(|q| q.is_finite()))
            || self
                .band_q_max
                .as_ref()
                .is_some_and(|v| v.get(band_index).is_some_and(|q| q.is_finite()));
        if has_band_q {
            let (q_min, q_max) = self.q_range_for_band_filter(band_index, band.filter_type);
            band.q = if band.q.is_finite() {
                band.q.clamp(q_min, q_max)
            } else {
                q_min
            };
        }
    }

    /// Drops controls a cross-model profile carries that this device cannot
    /// represent, clamping values to the advertised ranges. Prevents one
    /// unsupported extra/switch from failing an entire profile apply.
    pub fn filter_controls_patch(&self, patch: &mut HardwareControlsPatch) {
        if !self.has_gain_mode {
            patch.gain_mode = None;
        }
        if !self.has_dac_work_mode {
            patch.dac_work_mode = None;
        }
        if !self.has_dac_filter
            || (!self.dac_filters.is_empty()
                && patch
                    .dac_filter
                    .is_some_and(|filter| !self.dac_filters.contains(&filter)))
        {
            patch.dac_filter = None;
        }
        if !self.has_dac_balance {
            patch.dac_balance = None;
        } else if let (Some(balance), Some(max)) = (patch.dac_balance, self.balance_max) {
            let max = max.saturating_abs();
            patch.dac_balance = Some(balance.clamp(-max, max));
        }
        if !self.has_mic_gain {
            patch.mic_gain_db = None;
        }
        if !self.has_led_switch {
            patch.led_enabled = None;
        }
        if !self.has_dre_switch {
            patch.dre_enabled = None;
        }
        if !self.has_depop_switch {
            patch.depop_enabled = None;
        }
        patch.extra_values.retain(|key, value| {
            let Some(spec) = self.extra_controls.iter().find(|spec| spec.key == *key) else {
                return false;
            };
            match &spec.kind {
                ExtraControlKind::Toggle => {
                    *value = i32::from(*value != 0);
                    true
                }
                ExtraControlKind::Select { options } => {
                    options.iter().any(|option| option.value == *value)
                }
                ExtraControlKind::Slider { min, max, .. } => {
                    *value = (*value).clamp(*min, *max);
                    true
                }
                // Action entries describe momentary triggers, not state; never
                // replay them from saved profiles / cross-model patches.
                ExtraControlKind::Action => false,
            }
        });
    }
}

/// Advanced real-time DSP modules running inside AudioFlow DSP (Soft EQ / hybrid 0-PEQ DACs).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoftDspExtras {
    #[serde(default)]
    pub limiter_enabled: bool,
    /// 0 = Off, 1 = BS2B Default, 2 = Chu Moy, 3 = Jan Meier
    #[serde(default)]
    pub crossfeed_mode: u8,
    /// 0 = Stereo, 1 = Mono, 2 = Swap L/R
    #[serde(default)]
    pub channel_mode: u8,
    /// Soft attenuation-only L/R balance in dB (-12.0..=+12.0)
    #[serde(default)]
    pub balance_db: f32,
    #[serde(default)]
    pub loudness_enabled: bool,
    /// Dynamic loudness strength 0.0..=1.0
    #[serde(default = "default_loudness_strength")]
    pub loudness_strength: f32,
    /// Reference Windows volume 0.1..=1.0 where dynamic loudness drops to 0 dB
    #[serde(default = "default_loudness_ref")]
    pub loudness_ref_volume: f32,
    /// Partitioned FFT WAV impulse response convolver
    #[serde(default)]
    pub convolver_enabled: bool,
    /// Convolver dry/wet mix 0.0..=1.0 (default 1.0 = 100% wet)
    #[serde(default = "default_convolver_mix")]
    pub convolver_mix: f32,
    /// Convolver wet gain in dB (-24.0..=+24.0)
    #[serde(default)]
    pub convolver_gain_db: f32,
    /// Display filename of the loaded WAV impulse response
    #[serde(default)]
    pub convolver_ir_name: Option<String>,
    /// 64-bit FNV-1a hash of the loaded WAV IR bytes (0 = none loaded)
    #[serde(default)]
    pub convolver_ir_hash: u64,
}

fn default_loudness_strength() -> f32 {
    0.5
}

fn default_loudness_ref() -> f32 {
    0.75
}

fn default_convolver_mix() -> f32 {
    1.0
}

impl Default for SoftDspExtras {
    fn default() -> Self {
        Self {
            limiter_enabled: false,
            crossfeed_mode: 0,
            channel_mode: 0,
            balance_db: 0.0,
            loudness_enabled: false,
            loudness_strength: default_loudness_strength(),
            loudness_ref_volume: default_loudness_ref(),
            convolver_enabled: false,
            convolver_mix: default_convolver_mix(),
            convolver_gain_db: 0.0,
            convolver_ir_name: None,
            convolver_ir_hash: 0,
        }
    }
}

impl SoftDspExtras {
    pub fn sanitized(mut self) -> Self {
        self.crossfeed_mode = self.crossfeed_mode.min(3);
        self.channel_mode = self.channel_mode.min(2);
        self.balance_db = if self.balance_db.is_finite() {
            (self.balance_db.clamp(-12.0, 12.0) * 2.0).round() / 2.0
        } else {
            0.0
        };
        self.loudness_strength = if self.loudness_strength.is_finite() {
            self.loudness_strength.clamp(0.0, 1.0)
        } else {
            0.5
        };
        self.loudness_ref_volume = if self.loudness_ref_volume.is_finite() {
            self.loudness_ref_volume.clamp(0.10, 1.0)
        } else {
            0.75
        };
        self.convolver_mix = if self.convolver_mix.is_finite() {
            self.convolver_mix.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.convolver_gain_db = if self.convolver_gain_db.is_finite() {
            (self.convolver_gain_db.clamp(-24.0, 24.0) * 2.0).round() / 2.0
        } else {
            0.0
        };
        self.convolver_ir_name = self.convolver_ir_name.and_then(|s| {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.chars().take(120).collect())
        });
        if self.convolver_ir_hash == 0 || self.convolver_ir_name.is_none() {
            self.convolver_enabled = false;
            self.convolver_ir_hash = 0;
            self.convolver_ir_name = None;
        }
        self
    }

    pub fn has_any_active(&self) -> bool {
        self.limiter_enabled
            || self.crossfeed_mode != 0
            || self.channel_mode != 0
            || self.balance_db.abs() > 0.01
            || self.loudness_enabled
            || (self.convolver_enabled && self.convolver_ir_hash != 0)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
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
    #[serde(default)]
    pub dre_enabled: Option<bool>,
    #[serde(default)]
    pub depop_enabled: Option<bool>,
    #[serde(default)]
    pub extra_values: BTreeMap<String, i32>,
    #[serde(default)]
    pub dual_channel_peq: bool,
    #[serde(default)]
    pub bands_right: Vec<PeqBand>,
    #[serde(default)]
    pub soft_dsp_extras: SoftDspExtras,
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
    #[serde(default)]
    pub dre_enabled: Option<bool>,
    #[serde(default)]
    pub depop_enabled: Option<bool>,
    #[serde(default)]
    pub extra_values: BTreeMap<String, i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoftEqEngineStatus {
    pub installed: bool,
    pub install_path: Option<String>,
    pub config_path: Option<String>,
    pub selector_exe: Option<String>,
    pub include_active: bool,
    pub installer_version: String,
    pub download_url: String,
}

fn default_eq_enabled() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoftEqDeviceStatus {
    pub engine_installed: bool,
    pub endpoint_enabled: bool,
    pub enhancements_disabled: bool,
    /// True once audiodg locked the bound APO and started its control loop.
    /// This is a sticky readiness flag: it does not drop when playback idles,
    /// and is cleared when the endpoint is bound, restarted or restored.
    #[serde(default)]
    pub runtime_active: bool,
    /// Whether the published AudioFlow DSP snapshot has the PEQ master switch
    /// enabled. Lets the UI show "PEQ off" instead of "waiting for the engine".
    #[serde(default = "default_eq_enabled")]
    pub eq_enabled: bool,
    #[serde(default)]
    pub child_apo_ok: Option<bool>,
    /// Set when a reboot-required install could not be verified yet; the app
    /// should offer to finish setup after the restart.
    #[serde(default)]
    pub pending_verification: bool,
    /// Peak limiter gain reduction reported by the APO runtime in milli-dB (1000 = 1.0 dB).
    #[serde(default)]
    pub limiter_gr_mdb: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoftEqInstallProgress {
    /// "downloading" | "installing" | "selecting" | "done" | "error"
    pub stage: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: Option<u8>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DeviceArtworkKind {
    Dongle,
    Desktop,
    Overear,
    Iem,
    Wireless,
    System,
    #[default]
    Unknown,
}

fn default_volume_known() -> bool {
    true
}

/// USB VID/PID and best human-readable product recovered from the Windows PnP device
/// sharing this audio endpoint's ContainerId. Present even when no control interface matched.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsbPnpIdentity {
    pub vid: u16,
    pub pid: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product: Option<String>,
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
    #[serde(default = "default_volume_known")]
    pub volume_known: bool,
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
    /// Last driver `read_state` failure when a control interface was matched but
    /// could not be read back (e.g. busy HID handle, timeout, or unsupported mode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware_read_error: Option<String>,
    #[serde(default)]
    pub soft_eq_status: Option<SoftEqDeviceStatus>,
    #[serde(default)]
    pub art_kind: DeviceArtworkKind,
    /// Optional pre-canonicalized endpoint/product name retained solely for
    /// backward-compatible lookup of custom device photos on VID/PID-less BT devices.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_image_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usb_pnp: Option<UsbPnpIdentity>,
    /// Physical USB ContainerId of the playback endpoint; kept in memory for exact driver targeting.
    #[serde(default, skip_serializing)]
    pub container_id: Option<String>,
}

impl UnifiedDevice {
    pub fn is_hardware_dac(&self) -> bool {
        self.capabilities
            .as_ref()
            .map(|c| !c.is_software_eq)
            .unwrap_or(false)
    }

    pub fn is_software_eq(&self) -> bool {
        self.capabilities
            .as_ref()
            .map(|c| c.is_software_eq)
            .unwrap_or(false)
    }

    pub fn uses_soft_eq_peq(&self) -> bool {
        self.capabilities
            .as_ref()
            .map(DriverCapabilities::uses_soft_eq_peq)
            .unwrap_or(false)
    }

    pub fn is_hybrid_soft_eq_dac(&self) -> bool {
        self.capabilities
            .as_ref()
            .map(|c| !c.is_software_eq && c.peq_uses_soft_eq)
            .unwrap_or(false)
    }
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
    #[serde(default)]
    pub dre_enabled: Option<bool>,
    #[serde(default)]
    pub depop_enabled: Option<bool>,
    #[serde(default)]
    pub extra_values: BTreeMap<String, i32>,
    #[serde(default)]
    pub dual_channel_peq: bool,
    #[serde(default)]
    pub bands_right: Vec<PeqBand>,
}

impl From<&HardwareState> for HardwareSnapshot {
    fn from(s: &HardwareState) -> Self {
        Self {
            peq_enabled: s.peq_enabled,
            global_gain_db: s.global_gain_db,
            bands: s.bands.clone(),
            gain_mode: s.gain_mode,
            dac_filter: s.dac_filter,
            dac_work_mode: s.dac_work_mode,
            dac_balance: s.dac_balance,
            mic_gain_db: s.mic_gain_db,
            led_enabled: s.led_enabled,
            dre_enabled: s.dre_enabled,
            depop_enabled: s.depop_enabled,
            extra_values: s.extra_values.clone(),
            dual_channel_peq: s.dual_channel_peq,
            bands_right: s.bands_right.clone(),
        }
    }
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
            dre_enabled: s.dre_enabled,
            depop_enabled: s.depop_enabled,
            extra_values: s.extra_values.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyBinding {
    /// Win32 modifier flags bitmask: 1=Alt, 2=Ctrl, 4=Shift, 8=Win.
    pub modifiers: u32,
    /// Win32 virtual key code (e.g. 0x45 = 'E', 0x70 = F1).
    pub vk: u32,
    /// Human-readable display label (e.g. "Ctrl + Alt + E").
    pub display: String,
}

impl HotkeyBinding {
    pub fn is_valid(&self) -> bool {
        if self.vk == 0 || self.display.trim().is_empty() {
            return false;
        }
        // Require at least one modifier unless it is a function key (F1..=F24)
        let is_fn_key = (0x70..=0x87).contains(&self.vk);
        (self.modifiers & 0x0F) != 0 || is_fn_key
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalHotkeysConfig {
    #[serde(default)]
    pub cycle_default_output: Option<HotkeyBinding>,
    #[serde(default)]
    pub toggle_peq: Option<HotkeyBinding>,
    #[serde(default)]
    pub cycle_gain_mode: Option<HotkeyBinding>,
    #[serde(default)]
    pub toggle_mute: Option<HotkeyBinding>,
    #[serde(default)]
    pub volume_up: Option<HotkeyBinding>,
    #[serde(default)]
    pub volume_down: Option<HotkeyBinding>,
    #[serde(default)]
    pub toggle_window: Option<HotkeyBinding>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeadphonePreset {
    pub id: String,
    pub name: String,
    /// "iem" | "overear" | "earbud" | "speaker" | "other"
    #[serde(default = "default_headphone_form")]
    pub form_factor: String,
    #[serde(default)]
    pub preamp_db: f32,
    #[serde(default)]
    pub bands: Vec<PeqBand>,
    #[serde(default)]
    pub dual_channel_peq: bool,
    #[serde(default)]
    pub bands_right: Vec<PeqBand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_label: Option<String>,
    /// Optional per-headphone safe volume ceiling (20..=100%) overriding the global limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safe_volume_limit_percent: Option<u8>,
    /// Optional recommended amplifier gain mode applied when switching to this headphone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended_gain_mode: Option<GainMode>,
}

fn default_headphone_form() -> String {
    "iem".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeadphoneApplyResult {
    pub device: UnifiedDevice,
    pub refitted: bool,
    pub refit_rmse_db: Option<f32>,
    pub volume_clamped_to: Option<f32>,
    pub gain_applied: Option<GainMode>,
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
    /// Optional system output volume snapshot (`0.0..=1.0`). When `Some`, applying the
    /// profile restores this Windows endpoint volume (subject to the safe volume limit).
    #[serde(default)]
    pub volume: Option<f32>,
    /// Optional executable names (lowercased basename, e.g. `["cs2.exe"]`) that
    /// automatically activate this profile while running and restore on exit.
    #[serde(default)]
    pub trigger_processes: Vec<String>,
    /// When `true`, `trigger_processes` only activate while the matching app owns the active
    /// foreground window (focus mode), instead of whenever the process exists in the background.
    #[serde(default)]
    pub trigger_foreground_only: bool,
    /// Optional global hotkey that activates this profile from anywhere.
    #[serde(default)]
    pub hotkey: Option<HotkeyBinding>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessSwitchEvent {
    pub device_key: String,
    pub endpoint_id: String,
    pub profile_id: Option<String>,
    pub profile_name: Option<String>,
    pub process_name: String,
    pub restored: bool,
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

fn default_dashboard_layout() -> String {
    "immersive".to_string()
}

fn default_chrome_material() -> String {
    "none".to_string()
}

fn default_safe_volume_limit() -> u8 {
    60
}

fn default_update_channel() -> String {
    "stable".to_string()
}

fn default_hud_position() -> String {
    "top".to_string()
}

fn default_accent_color() -> String {
    "blue".to_string()
}

fn default_volume_step_percent() -> u8 {
    2
}

fn default_hud_duration_ms() -> u32 {
    1600
}

fn default_peq_target_preset() -> String {
    "none".to_string()
}

/// Current `window_bounds` coordinate space: logical client pixels as reported
/// by GPUI's `Window::window_bounds()`.
pub const WINDOW_BOUNDS_SCHEMA: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
    /// Stable (persistable) UUID of the display the window was last placed on.
    /// `None` for older entries; startup then locates the display by position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_uuid: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    // Appearance & Display
    /// "system" | "light" | "dark"
    #[serde(default = "default_theme")]
    pub theme: String,
    /// "zh-CN" | "zh-TW" | "en-US" | "ja-JP" | "ko-KR" | "de-DE" | "fr-FR" | "es-ES"
    #[serde(default = "default_language")]
    pub language: String,
    /// "bento" | "immersive"
    #[serde(default = "default_dashboard_layout")]
    pub dashboard_layout: String,
    /// "none" | "mica" | "tabbed" | "acrylic"
    #[serde(default = "default_chrome_material")]
    pub chrome_material: String,
    /// "blue" | "emerald" | "amber" | "rose" | "violet" | "slate"
    #[serde(default = "default_accent_color")]
    pub accent_color: String,
    /// Legacy library-wide default retained for upgrades. Per-device entries override it.
    #[serde(default)]
    pub active_theme_image_id: Option<String>,
    /// Stable per-device assignments into the shared image library.
    /// An empty string explicitly selects the built-in default and prevents legacy fallback.
    #[serde(default)]
    pub device_image_ids: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub sidebar_collapsed_default: bool,
    #[serde(default)]
    pub skip_splash: bool,
    #[serde(default)]
    pub device_aliases: std::collections::HashMap<String, String>,
    /// Active `HeadphonePreset::id` per `device_key`, decoupled from DAC hardware controls.
    #[serde(default)]
    pub active_headphone_ids: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub hidden_device_keys: Vec<String>,
    #[serde(default = "default_true")]
    pub show_system_audio_badge: bool,
    #[serde(default)]
    pub hide_non_hardware_devices: bool,
    #[serde(default = "default_true")]
    pub remember_window_bounds: bool,
    #[serde(default)]
    pub window_bounds: Option<WindowBounds>,
    /// Coordinate-space version of `window_bounds`.
    /// Older builds wrote raw Win32 physical-pixel window rects, which GPUI then
    /// re-scaled as logical pixels (inflating the window on every restart).
    /// `0`/missing marks those legacy values so they are dropped once on load.
    #[serde(default)]
    pub window_bounds_schema: u32,
    #[serde(default)]
    pub start_always_on_top: bool,

    // Dashboard visibility
    #[serde(default = "default_true")]
    pub dashboard_show_format: bool,
    #[serde(default = "default_true")]
    pub dashboard_show_amp: bool,
    #[serde(default = "default_true")]
    pub dashboard_show_dac_filter: bool,
    #[serde(default = "default_true")]
    pub dashboard_show_balance: bool,
    #[serde(default = "default_true")]
    pub dashboard_show_mic_gain: bool,
    #[serde(default = "default_true")]
    pub dashboard_show_peq: bool,
    #[serde(default)]
    pub dashboard_hero_title_backdrop: bool,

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
    #[serde(default = "default_true")]
    pub auto_switch_by_process: bool,
    #[serde(default)]
    pub auto_switch_default_on_dac_connect: bool,
    #[serde(default)]
    pub auto_fallback_on_dac_unplug: bool,
    #[serde(default)]
    pub fallback_output_device_key: Option<String>,
    #[serde(default)]
    pub fallback_output_device_name: Option<String>,
    #[serde(default = "default_true")]
    pub auto_preamp_default: bool,
    #[serde(default)]
    pub safe_volume_limit_enabled: bool,
    #[serde(default = "default_safe_volume_limit")]
    pub safe_volume_limit_percent: u8,
    #[serde(default = "default_true")]
    pub peq_live_ram_preview: bool,
    #[serde(default = "default_true")]
    pub volume_chime_enabled: bool,
    #[serde(default = "default_volume_step_percent")]
    pub volume_step_percent: u8,
    #[serde(default = "default_true")]
    pub live_hardware_sync_enabled: bool,
    #[serde(default = "default_peq_target_preset")]
    pub peq_default_target_preset: String,
    #[serde(default = "default_true")]
    pub peq_loudness_match_default: bool,
    #[serde(default)]
    pub peq_rta_default: bool,

    // Updates
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    /// "stable" | "prerelease"
    #[serde(default = "default_update_channel")]
    pub update_channel: String,

    // Global Hotkeys & Floating HUD
    #[serde(default)]
    pub hotkeys: GlobalHotkeysConfig,
    #[serde(default = "default_true")]
    pub hud_enabled: bool,
    #[serde(default = "default_true")]
    pub hud_on_auto_switch: bool,
    /// "top" | "bottom"
    #[serde(default = "default_hud_position")]
    pub hud_position: String,
    #[serde(default = "default_hud_duration_ms")]
    pub hud_duration_ms: u32,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: default_theme(),
            language: default_language(),
            dashboard_layout: default_dashboard_layout(),
            chrome_material: default_chrome_material(),
            accent_color: default_accent_color(),
            active_theme_image_id: None,
            device_image_ids: std::collections::HashMap::new(),
            sidebar_collapsed_default: false,
            skip_splash: false,
            device_aliases: std::collections::HashMap::new(),
            active_headphone_ids: std::collections::HashMap::new(),
            hidden_device_keys: Vec::new(),
            show_system_audio_badge: true,
            hide_non_hardware_devices: false,
            remember_window_bounds: true,
            window_bounds: None,
            window_bounds_schema: WINDOW_BOUNDS_SCHEMA,
            start_always_on_top: false,
            dashboard_show_format: true,
            dashboard_show_amp: true,
            dashboard_show_dac_filter: true,
            dashboard_show_balance: true,
            dashboard_show_mic_gain: true,
            dashboard_show_peq: true,
            dashboard_hero_title_backdrop: false,
            close_to_tray: true,
            autostart: false,
            start_to_tray: false,
            tray_show_profiles: true,
            tray_show_gain: true,
            tray_show_led: true,
            tray_show_formats: true,
            auto_apply_on_connect: true,
            auto_switch_by_process: true,
            auto_switch_default_on_dac_connect: false,
            auto_fallback_on_dac_unplug: false,
            fallback_output_device_key: None,
            fallback_output_device_name: None,
            auto_preamp_default: true,
            safe_volume_limit_enabled: false,
            safe_volume_limit_percent: default_safe_volume_limit(),
            peq_live_ram_preview: true,
            volume_chime_enabled: true,
            volume_step_percent: default_volume_step_percent(),
            live_hardware_sync_enabled: true,
            peq_default_target_preset: default_peq_target_preset(),
            peq_loudness_match_default: true,
            peq_rta_default: false,
            auto_check_updates: true,
            update_channel: default_update_channel(),
            hotkeys: GlobalHotkeysConfig::default(),
            hud_enabled: true,
            hud_on_auto_switch: true,
            hud_position: default_hud_position(),
            hud_duration_ms: default_hud_duration_ms(),
        }
    }
}

/// Clamps a Windows endpoint volume and applies the optional hardware-DAC safety
/// ceiling. Non-finite input fails safe to silence instead of reaching WASAPI.
pub fn effective_system_volume(volume: f32, is_hardware_dac: bool, settings: &AppSettings) -> f32 {
    effective_system_volume_with_cap(volume, is_hardware_dac, settings, None)
}

/// Like [`effective_system_volume`], allowing an active headphone preset to specify
/// its own safe volume ceiling (which applies regardless of global toggle when set).
pub fn effective_system_volume_with_cap(
    volume: f32,
    is_hardware_dac: bool,
    settings: &AppSettings,
    headphone_cap_percent: Option<u8>,
) -> f32 {
    let mut target = if volume.is_finite() {
        volume.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if let Some(hp_cap) = headphone_cap_percent {
        let cap = f32::from(hp_cap.clamp(20, 100)) / 100.0;
        target = target.min(cap);
    } else if is_hardware_dac && settings.safe_volume_limit_enabled {
        let cap = f32::from(settings.safe_volume_limit_percent.clamp(20, 100)) / 100.0;
        target = target.min(cap);
    }
    target
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub is_prerelease: bool,
    pub release_notes: String,
    pub release_url: String,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub asset_size: u64,
    #[serde(default)]
    pub checksum_url: Option<String>,
    pub published_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateProgress {
    /// "preparing" | "downloading" | "verifying" | "launching" | "error"
    pub stage: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: Option<u8>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigBackup {
    pub version: u32,
    pub settings: AppSettings,
    pub profiles: Vec<SceneProfile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headphones: Vec<HeadphonePreset>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub theme_images: Vec<BackupThemeImage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupThemeImage {
    pub id: String,
    pub name: String,
    pub data_base64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverBrandInfo {
    pub id: String,
    pub name: String,
    /// English fallback used when exporting diagnostics JSON outside the UI.
    pub brands_en: String,
    /// Locale key resolved by the UI for the active language.
    #[serde(default)]
    pub brands_key: String,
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
    #[serde(default)]
    pub recent_logs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedTargetCurve {
    pub id: String,
    pub name: String,
    pub csv: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedThemeImage {
    pub id: String,
    pub name: String,
    pub file_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoEqImportResult {
    pub preamp_db: f32,
    pub bands: Vec<PeqBand>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileApplyResult {
    pub device: UnifiedDevice,
    #[serde(default)]
    pub skipped_parts: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_volume_clamps_only_hardware_dacs_and_rejects_non_finite_values() {
        let mut settings = AppSettings {
            safe_volume_limit_enabled: true,
            safe_volume_limit_percent: 60,
            ..AppSettings::default()
        };
        assert_eq!(effective_system_volume(0.9, true, &settings), 0.6);
        assert_eq!(effective_system_volume(0.9, false, &settings), 0.9);
        assert_eq!(effective_system_volume(f32::NAN, true, &settings), 0.0);

        settings.safe_volume_limit_enabled = false;
        assert_eq!(effective_system_volume(1.5, true, &settings), 1.0);
        assert_eq!(effective_system_volume(-0.5, true, &settings), 0.0);
    }

    #[test]
    fn per_band_normalization_preserves_unconfigured_drivers_and_enforces_explicit_roles() {
        let plain = DriverCapabilities {
            filter_types: vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ],
            ..Default::default()
        };
        // Drivers without explicit per-band overrides keep firmware LP/HP and wider
        // frequency/Q values untouched even when `filter_types` omits LP.
        let mut fw_lp = default_peq_band(0, 100.0);
        fw_lp.filter_type = FilterType::LP;
        fw_lp.freq = 18.0;
        fw_lp.q = 14.0;
        let before = fw_lp.clone();
        plain.normalize_band_limits(0, &mut fw_lp);
        assert_eq!(fw_lp.filter_type, before.filter_type);
        assert_eq!(fw_lp.freq, before.freq);
        assert_eq!(fw_lp.q, before.q);

        let rme_like = DriverCapabilities {
            filter_types: vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::HSQ,
                FilterType::HP,
                FilterType::LP,
            ],
            band_filter_types: Some(vec![
                vec![FilterType::PK, FilterType::LSQ],
                vec![FilterType::PK],
                vec![FilterType::LSQ],
            ]),
            band_q_max: Some(vec![9.9, 9.9, 1.5]),
            band_q_min: Some(vec![0.5, 0.5, 0.5]),
            band_freq_ranges: Some(vec![
                (20.0, 20_000.0),
                (20.0, 20_000.0),
                (20.0, 150.0),
            ]),
            ..Default::default()
        };
        let mut bass = default_peq_band(2, 6_500.0);
        bass.filter_type = FilterType::PK;
        bass.q = 12.0;
        rme_like.normalize_band_limits(2, &mut bass);
        assert_eq!(bass.filter_type, FilterType::LSQ);
        assert_eq!(bass.freq, 150.0);
        assert_eq!(bass.q, 1.5);

        let mut b0 = default_peq_band(0, 1_000.0);
        b0.filter_type = FilterType::HP; // present in global filter_types but not band 0 menu
        rme_like.normalize_band_limits(0, &mut b0);
        assert_eq!(b0.filter_type, FilterType::PK);

        // Misconfigured q_min > q_max still yields a non-panicking clamp range.
        let inverted = DriverCapabilities {
            band_q_min: Some(vec![5.0]),
            band_q_max: Some(vec![1.0]),
            ..Default::default()
        };
        let (lo, hi) = inverted.q_range_for_band_filter(0, FilterType::PK);
        assert!(lo <= hi);
    }
}
