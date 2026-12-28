use std::collections::HashMap;
use std::f64::consts::TAU;
use std::sync::{Arc, Mutex, OnceLock};

use audioflow_dsp::{
    compute_rbj_coeffs, compute_rbj_q_coeffs, BiquadCoeffs, FilterKind, MAX_SAMPLE_RATE,
    MIN_SAMPLE_RATE,
};

use crate::model::{DriverCapabilities, FilterType, PeqBand};

/// Default sample rate used when a caller has no endpoint mix format yet.
/// Curve math should pass the endpoint's actual rate through the `_at` helpers.
pub const DEFAULT_SAMPLE_RATE: f64 = 96_000.0;
pub const MIN_FREQ: f64 = 20.0;
pub const MAX_FREQ: f64 = 20_000.0;
pub const SAMPLE_POINT_COUNT: usize = 220;
const DEFAULT_GLOBAL_GAIN_RANGE: (f32, f32) = (-12.0, 12.0);

pub(crate) struct SampleLut {
    pub(crate) freqs: &'static [f64],
    pub(crate) cos1: Vec<f64>,
    pub(crate) sin1: Vec<f64>,
    pub(crate) cos2: Vec<f64>,
    pub(crate) sin2: Vec<f64>,
    pub(crate) loudness_weights: Vec<f64>,
    pub(crate) loudness_weight_sum: f64,
}

fn frequency_grid() -> &'static [f64] {
    static FREQS: OnceLock<Vec<f64>> = OnceLock::new();
    FREQS.get_or_init(|| {
        let log_min = MIN_FREQ.log10();
        let log_max = MAX_FREQ.log10();
        (0..SAMPLE_POINT_COUNT)
            .map(|i| {
                let t = i as f64 / (SAMPLE_POINT_COUNT - 1) as f64;
                10.0_f64.powf(log_min + t * (log_max - log_min))
            })
            .collect()
    })
}

pub(crate) fn normalized_sample_rate(sample_rate: f64) -> f64 {
    if sample_rate.is_finite() && (MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&sample_rate) {
        sample_rate
    } else {
        DEFAULT_SAMPLE_RATE
    }
}

pub(crate) fn lut_for(sample_rate: f64) -> Arc<SampleLut> {
    let sr = normalized_sample_rate(sample_rate);
    static CACHE: OnceLock<Mutex<HashMap<u64, Arc<SampleLut>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    {
        let guard = cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(hit) = guard.get(&sr.to_bits()) {
            return Arc::clone(hit);
        }
    }
    let freqs = frequency_grid();
    let mut cos1 = Vec::with_capacity(SAMPLE_POINT_COUNT);
    let mut sin1 = Vec::with_capacity(SAMPLE_POINT_COUNT);
    let mut cos2 = Vec::with_capacity(SAMPLE_POINT_COUNT);
    let mut sin2 = Vec::with_capacity(SAMPLE_POINT_COUNT);
    let mut loudness_weights = Vec::with_capacity(SAMPLE_POINT_COUNT);
    let mut loudness_weight_sum = 0.0;
    for &f in freqs {
        let w = TAU * f / sr;
        cos1.push(w.cos());
        sin1.push(w.sin());
        cos2.push((2.0 * w).cos());
        sin2.push((2.0 * w).sin());
        let lw = a_weight_linear(f);
        loudness_weights.push(lw);
        loudness_weight_sum += lw;
    }
    let lut = Arc::new(SampleLut {
        freqs,
        cos1,
        sin1,
        cos2,
        sin2,
        loudness_weights,
        loudness_weight_sum,
    });
    let mut guard = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.insert(sr.to_bits(), Arc::clone(&lut));
    lut
}

pub fn sample_freqs() -> &'static [f64] {
    frequency_grid()
}

pub fn global_gain_range(caps: Option<&DriverCapabilities>) -> (f32, f32) {
    if let Some((min, max)) = caps.and_then(|c| c.global_gain_range_db) {
        if min.is_finite() && max.is_finite() && min < max {
            return (min, max);
        }
    }
    DEFAULT_GLOBAL_GAIN_RANGE
}

pub fn clamp_global_gain_db(db: f32, caps: Option<&DriverCapabilities>) -> f32 {
    let (min, max) = global_gain_range(caps);
    if db.is_finite() {
        db.clamp(min, max)
    } else {
        0.0
    }
}

pub(crate) fn filter_kind(filter_type: FilterType) -> FilterKind {
    match filter_type {
        FilterType::PK => FilterKind::Peaking,
        FilterType::LSQ => FilterKind::LowShelf,
        FilterType::HSQ => FilterKind::HighShelf,
        FilterType::LP => FilterKind::LowPass,
        FilterType::HP => FilterKind::HighPass,
    }
}

pub(crate) fn calc_coeffs(
    freq: f64,
    gain_db: f64,
    q: f64,
    filter_type: FilterType,
    sample_rate: f64,
    shelf_slope: bool,
) -> BiquadCoeffs {
    let kind = filter_kind(filter_type);
    let coeffs = if shelf_slope {
        compute_rbj_coeffs(freq, gain_db, q, kind, sample_rate)
    } else {
        compute_rbj_q_coeffs(freq, gain_db, q, kind, sample_rate)
    };
    coeffs.unwrap_or(BiquadCoeffs::IDENTITY)
}

#[inline]
pub(crate) fn mag_db_from_trig(c: BiquadCoeffs, cos1: f64, sin1: f64, cos2: f64, sin2: f64) -> f64 {
    let num_re = c.b0 + c.b1 * cos1 + c.b2 * cos2;
    let num_im = -(c.b1 * sin1 + c.b2 * sin2);
    let den_re = 1.0 + c.a1 * cos1 + c.a2 * cos2;
    let den_im = -(c.a1 * sin1 + c.a2 * sin2);

    let mag_sq =
        (num_re * num_re + num_im * num_im) / (den_re * den_re + den_im * den_im).max(1e-18);
    10.0 * mag_sq.max(1e-12).log10()
}

fn mag_db_at_freq(c: BiquadCoeffs, freq: f64, sample_rate: f64) -> f64 {
    let w = TAU * freq / sample_rate;
    mag_db_from_trig(c, w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin())
}

fn combined_gain_at(active: &[BiquadCoeffs], freq: f64, sample_rate: f64) -> f64 {
    let w = TAU * freq / sample_rate;
    let cos1 = w.cos();
    let sin1 = w.sin();
    let cos2 = (2.0 * w).cos();
    let sin2 = (2.0 * w).sin();
    active
        .iter()
        .map(|c| mag_db_from_trig(*c, cos1, sin1, cos2, sin2))
        .sum()
}

/// Golden-section maximization of the combined response on a small log-frequency
/// bracket around a grid local maximum / band center.
fn maximize_log_bracket(
    active: &[BiquadCoeffs],
    sample_rate: f64,
    low_hz: f64,
    high_hz: f64,
) -> f64 {
    const INV_PHI: f64 = 0.618_033_988_749_894_9;
    let mut low = low_hz.ln();
    let mut high = high_hz.ln();
    let mut c = high - (high - low) * INV_PHI;
    let mut d = low + (high - low) * INV_PHI;
    let mut fc = combined_gain_at(active, c.exp(), sample_rate);
    let mut fd = combined_gain_at(active, d.exp(), sample_rate);
    for _ in 0..20 {
        if fc < fd {
            low = c;
            c = d;
            fc = fd;
            d = low + (high - low) * INV_PHI;
            fd = combined_gain_at(active, d.exp(), sample_rate);
        } else {
            high = d;
            d = c;
            fd = fc;
            c = high - (high - low) * INV_PHI;
            fc = combined_gain_at(active, c.exp(), sample_rate);
        }
    }
    fc.max(fd).max(combined_gain_at(
        active,
        ((low + high) * 0.5).exp(),
        sample_rate,
    ))
}

fn active_coeffs(bands: &[PeqBand], sr: f64, shelf_slope: bool) -> Vec<BiquadCoeffs> {
    bands
        .iter()
        .filter(|b| {
            b.enabled
                && (matches!(b.filter_type, FilterType::LP | FilterType::HP)
                    || b.gain.abs() > 0.001)
        })
        .map(|b| {
            calc_coeffs(
                b.freq as f64,
                b.gain as f64,
                b.q as f64,
                b.filter_type,
                sr,
                shelf_slope,
            )
        })
        .collect()
}

fn eval_combined_grid(active: &[BiquadCoeffs], l: &SampleLut) -> Vec<f64> {
    let mut total_db = Vec::with_capacity(SAMPLE_POINT_COUNT);
    for i in 0..SAMPLE_POINT_COUNT {
        let c1 = l.cos1[i];
        let s1 = l.sin1[i];
        let c2 = l.cos2[i];
        let s2 = l.sin2[i];
        let mut sum = 0.0;
        for c in active {
            sum += mag_db_from_trig(*c, c1, s1, c2, s2);
        }
        total_db.push(sum);
    }
    total_db
}

#[derive(Debug, Clone)]
pub struct CombinedCurve {
    pub total_db: Vec<f64>,
    pub max_positive_db: f64,
}

pub fn compute_combined_curve(bands: &[PeqBand]) -> CombinedCurve {
    compute_combined_curve_at(bands, DEFAULT_SAMPLE_RATE, false)
}

/// Combined response curve. `shelf_slope` selects RBJ slope-S (`S <= 1`) for Soft
/// EQ / slope shelves and resonant Q shelves otherwise.
pub fn compute_combined_curve_at(
    bands: &[PeqBand],
    sample_rate: f64,
    shelf_slope: bool,
) -> CombinedCurve {
    let sr = normalized_sample_rate(sample_rate);
    let l = lut_for(sr);
    let active = active_coeffs(bands, sr, shelf_slope);
    let total_db = eval_combined_grid(&active, &l);

    let mut max_positive_db = total_db.iter().copied().fold(0.0_f64, f64::max);
    // The 220-point grid is ~3.2% wide per step, which underestimates narrow
    // high-Q peaks by up to ~9 dB. Refine every local maximum (and each
    // positive band's center) before using the result for preamp/headroom.
    if max_positive_db > 0.0 && !active.is_empty() {
        let mut best = max_positive_db;
        for i in 1..SAMPLE_POINT_COUNT - 1 {
            if total_db[i] > 0.0 && total_db[i] >= total_db[i - 1] && total_db[i] >= total_db[i + 1]
            {
                let center = l.freqs[i];
                best = best.max(maximize_log_bracket(
                    &active,
                    sr,
                    (center / 1.06).max(MIN_FREQ),
                    (center * 1.06).min(MAX_FREQ),
                ));
            }
        }
        for band in bands.iter().filter(|b| {
            b.enabled
                && b.gain > 0.0
                && matches!(
                    b.filter_type,
                    FilterType::PK | FilterType::LSQ | FilterType::HSQ
                )
        }) {
            let center = (band.freq as f64).clamp(MIN_FREQ, MAX_FREQ);
            best = best.max(maximize_log_bracket(
                &active,
                sr,
                (center / 1.06).max(MIN_FREQ),
                (center * 1.06).min(MAX_FREQ),
            ));
        }
        max_positive_db = best;
    }

    CombinedCurve {
        total_db,
        max_positive_db,
    }
}

pub fn compute_band_gain_db(band: &PeqBand, freq: f64) -> f64 {
    compute_band_gain_db_at(band, freq, DEFAULT_SAMPLE_RATE, false)
}

pub fn compute_band_gain_db_at(
    band: &PeqBand,
    freq: f64,
    sample_rate: f64,
    shelf_slope: bool,
) -> f64 {
    if !band.enabled {
        return 0.0;
    }
    let sr = normalized_sample_rate(sample_rate);
    mag_db_at_freq(
        calc_coeffs(
            band.freq as f64,
            band.gain as f64,
            band.q as f64,
            band.filter_type,
            sr,
            shelf_slope,
        ),
        freq,
        sr,
    )
}

pub fn compute_single_band_curve(band: &PeqBand) -> Vec<f64> {
    compute_single_band_curve_at(band, DEFAULT_SAMPLE_RATE, false)
}

pub fn compute_single_band_curve_at(
    band: &PeqBand,
    sample_rate: f64,
    shelf_slope: bool,
) -> Vec<f64> {
    if !band.enabled {
        return vec![0.0; SAMPLE_POINT_COUNT];
    }
    let sr = normalized_sample_rate(sample_rate);
    let l = lut_for(sr);
    let c = calc_coeffs(
        band.freq as f64,
        band.gain as f64,
        band.q as f64,
        band.filter_type,
        sr,
        shelf_slope,
    );
    (0..SAMPLE_POINT_COUNT)
        .map(|i| mag_db_from_trig(c, l.cos1[i], l.sin1[i], l.cos2[i], l.sin2[i]))
        .collect()
}

pub fn recommended_preamp_db(max_positive_db: f64, caps: Option<&DriverCapabilities>) -> f32 {
    if max_positive_db <= 0.05 {
        return 0.0;
    }
    let (min_gain, max_gain) = global_gain_range(caps);
    (-(max_positive_db.ceil() as f32)).clamp(min_gain, max_gain)
}

pub fn freq_to_norm_x(freq: f64) -> f64 {
    let clamped = freq.clamp(MIN_FREQ, MAX_FREQ);
    (clamped.log10() - MIN_FREQ.log10()) / (MAX_FREQ.log10() - MIN_FREQ.log10())
}

pub fn norm_x_to_freq(x: f64) -> f64 {
    let t = x.clamp(0.0, 1.0);
    10.0_f64
        .powf(MIN_FREQ.log10() + t * (MAX_FREQ.log10() - MIN_FREQ.log10()))
        .round()
}

fn a_weight_linear(f: f64) -> f64 {
    let f2 = f * f;
    let num = 12194.0 * 12194.0 * f2 * f2;
    let den = (f2 + 20.6 * 20.6)
        * ((f2 + 107.7 * 107.7) * (f2 + 737.9 * 737.9)).sqrt()
        * (f2 + 12194.0 * 12194.0);
    let ra = num / den.max(1e-18);
    ((ra / 0.794328).powi(2)).max(1e-6)
}

pub fn compute_perceptual_loudness_db(bands: &[PeqBand], global_gain_db: f32) -> f64 {
    compute_perceptual_loudness_db_at(bands, global_gain_db, DEFAULT_SAMPLE_RATE, false)
}

pub fn compute_perceptual_loudness_db_at(
    bands: &[PeqBand],
    global_gain_db: f32,
    sample_rate: f64,
    shelf_slope: bool,
) -> f64 {
    let sr = normalized_sample_rate(sample_rate);
    let l = lut_for(sr);
    let active = active_coeffs(bands, sr, shelf_slope);
    let total_db = eval_combined_grid(&active, &l);
    let mut energy = 0.0;
    for i in 0..SAMPLE_POINT_COUNT {
        energy +=
            l.loudness_weights[i] * 10.0_f64.powf((total_db[i] + global_gain_db as f64) / 10.0);
    }
    10.0 * (energy / l.loudness_weight_sum).max(1e-12).log10()
}

#[derive(Debug, Clone)]
pub struct DeviationResult {
    pub deviation_db: Vec<f64>,
    pub eqd_db: Option<Vec<f64>>,
    pub rmse_db: f64,
}

pub fn compute_deviation_curve(
    total_eq_db: &[f64],
    target_db: &[f32],
    measured_db: Option<&[f32]>,
) -> DeviationResult {
    let freqs = sample_freqs();
    let n_pts = total_eq_db.len().min(freqs.len());

    let eqd_db: Option<Vec<f64>> = measured_db.map(|m| {
        (0..n_pts)
            .map(|i| m.get(i).copied().unwrap_or(0.0) as f64 + total_eq_db[i])
            .collect()
    });

    let raw_diff: Vec<f64> = (0..n_pts)
        .map(|i| {
            let base = eqd_db.as_ref().map(|e| e[i]).unwrap_or(total_eq_db[i]);
            base - target_db.get(i).copied().unwrap_or(0.0) as f64
        })
        .collect();

    let mut sum = 0.0;
    let mut count = 0usize;
    for i in 0..n_pts {
        let f = freqs[i];
        if (100.0..=8000.0).contains(&f) {
            sum += raw_diff[i];
            count += 1;
        }
    }
    let offset = if count > 0 { sum / count as f64 } else { 0.0 };
    let deviation_db: Vec<f64> = raw_diff.into_iter().map(|d| d - offset).collect();

    let mut sq = 0.0;
    let mut n = 0usize;
    for i in 0..n_pts {
        let f = freqs[i];
        if (20.0..=10000.0).contains(&f) {
            sq += deviation_db[i] * deviation_db[i];
            n += 1;
        }
    }
    let rmse_db = if n > 0 { (sq / n as f64).sqrt() } else { 0.0 };

    DeviationResult {
        deviation_db,
        eqd_db,
        rmse_db,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_band(
        index: u8,
        freq: f32,
        gain: f32,
        q: f32,
        filter_type: FilterType,
        enabled: bool,
    ) -> PeqBand {
        PeqBand {
            index,
            freq,
            gain,
            q,
            filter_type,
            enabled,
        }
    }

    #[test]
    fn uses_capability_specific_global_gain_ranges_and_fallbacks() {
        assert_eq!(global_gain_range(None), (-12.0, 12.0));
        let mut caps = DriverCapabilities {
            driver_id: "test".into(),
            driver_name: "Test".into(),
            scheme_label: None,
            peq_bands: 10,
            peq_gain_min: -12.0,
            peq_gain_max: 12.0,
            peq_q_max: Some(10.0),
            shelf_q_is_slope: false,
            peq_uses_soft_eq: false,
            filter_types: vec![FilterType::PK],
            supports_ram_preview: true,
            has_peq_toggle: true,
            has_global_gain: true,
            global_gain_range_db: Some((-30.0, 3.0)),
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
        assert_eq!(global_gain_range(Some(&caps)), (-30.0, 3.0));
        assert_eq!(clamp_global_gain_db(-40.0, Some(&caps)), -30.0);
        assert_eq!(clamp_global_gain_db(8.0, Some(&caps)), 3.0);
        assert_eq!(recommended_preamp_db(18.2, Some(&caps)), -19.0);
        assert_eq!(recommended_preamp_db(18.2, None), -12.0);
        caps.global_gain_range_db = Some((3.0, 3.0));
        assert_eq!(global_gain_range(Some(&caps)), (-12.0, 12.0));
    }

    #[test]
    fn roundtrips_log_frequency_axis() {
        for f in [20.0, 63.0, 250.0, 1000.0, 4000.0, 12000.0, 20000.0] {
            let x = freq_to_norm_x(f);
            let back = norm_x_to_freq(x);
            assert!((back - f).abs() <= 1.0, "freq={f} back={back}");
        }
    }

    #[test]
    fn peaking_and_disabled_band_math() {
        let peak = test_band(0, 1000.0, 6.0, 1.41, FilterType::PK, true);
        assert!((compute_band_gain_db(&peak, 1000.0) - 6.0).abs() < 0.05);
        assert!(compute_band_gain_db(&peak, 20.0).abs() < 0.2);

        let disabled = test_band(0, 1000.0, 6.0, 1.41, FilterType::PK, false);
        assert_eq!(compute_band_gain_db(&disabled, 1000.0), 0.0);
    }

    #[test]
    fn handles_degenerate_inputs_without_nan() {
        let bad = test_band(0, 0.0, 6.0, 0.0, FilterType::PK, true);
        let g = compute_band_gain_db(&bad, 1000.0);
        assert!(g.is_finite() && g == 0.0);
    }

    #[test]
    fn loudness_scales_linearly_with_global_gain() {
        let bands = vec![test_band(0, 1000.0, 3.0, 1.0, FilterType::PK, true)];
        let l0 = compute_perceptual_loudness_db(&bands, 0.0);
        let l_minus = compute_perceptual_loudness_db(&bands, -4.5);
        assert!(((l_minus - l0) - (-4.5)).abs() < 0.05);
    }

    #[test]
    fn narrow_high_q_peak_is_refined_between_grid_points() {
        // 1015.1 Hz sits between the 999.2 Hz and 1031.2 Hz grid points, where the
        // coarse grid only sees ~2.7 dB of the true +12 dB peak.
        let band = test_band(0, 1015.1, 12.0, 64.0, FilterType::PK, true);
        let curve = compute_combined_curve(&[band]);
        assert!(
            (curve.max_positive_db - 12.0).abs() < 0.15,
            "refined peak: {}",
            curve.max_positive_db
        );
    }

    #[test]
    fn shelf_curves_stay_bounded_in_slope_mode_and_stable_in_q_mode() {
        for filter_type in [FilterType::LSQ, FilterType::HSQ] {
            for gain in [-12.0_f32, -6.0, 6.0, 12.0] {
                for q in [0.1_f32, 0.707, 1.0, 8.0, 64.0] {
                    let band = test_band(0, 1000.0, gain, q, filter_type, true);
                    let slope_curve =
                        compute_single_band_curve_at(&band, DEFAULT_SAMPLE_RATE, true);
                    assert!(slope_curve.iter().all(|v| v.is_finite()));
                    let peak = slope_curve.iter().copied().fold(0.0_f64, f64::max);
                    assert!(
                        peak <= gain.abs() as f64 + 0.05,
                        "slope {filter_type:?} gain={gain} q={q} peak={peak}"
                    );
                    // Hardware Q shelves allow Q > 1 with resonant overshoot, and
                    // must remain finite for every Q.
                    let q_curve = compute_single_band_curve_at(&band, DEFAULT_SAMPLE_RATE, false);
                    assert!(q_curve.iter().all(|v| v.is_finite()));
                }
            }
        }
        let resonant = test_band(0, 1000.0, 12.0, 4.0, FilterType::LSQ, true);
        let q_curve = compute_single_band_curve_at(&resonant, DEFAULT_SAMPLE_RATE, false);
        assert!(q_curve.iter().copied().fold(0.0_f64, f64::max) > 12.5);
    }

    #[test]
    fn curve_math_uses_the_requested_sample_rate() {
        let band = test_band(0, 18_000.0, 12.0, 2.0, FilterType::PK, true);
        let at_48k = compute_band_gain_db_at(&band, 18_000.0, 48_000.0, false);
        let at_96k = compute_band_gain_db_at(&band, 18_000.0, 96_000.0, false);
        assert!((at_48k - 12.0).abs() < 0.05, "48k: {at_48k}");
        assert!((at_96k - 12.0).abs() < 0.05, "96k: {at_96k}");
        let off_48k = compute_band_gain_db_at(&band, 14_000.0, 48_000.0, false);
        let off_96k = compute_band_gain_db_at(&band, 14_000.0, 96_000.0, false);
        assert!((off_48k - off_96k).abs() > 0.1);
    }
}
