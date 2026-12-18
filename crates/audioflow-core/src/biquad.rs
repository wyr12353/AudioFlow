use std::f64::consts::TAU;
use std::sync::OnceLock;

use crate::model::{DriverCapabilities, FilterType, PeqBand};

const FS: f64 = 96_000.0;
pub const MIN_FREQ: f64 = 20.0;
pub const MAX_FREQ: f64 = 20_000.0;
pub const SAMPLE_POINT_COUNT: usize = 220;
const DEFAULT_GLOBAL_GAIN_RANGE: (f32, f32) = (-12.0, 12.0);

#[derive(Debug, Clone, Copy)]
struct BiquadCoeffs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

struct SampleLut {
    freqs: Vec<f64>,
    cos1: Vec<f64>,
    sin1: Vec<f64>,
    cos2: Vec<f64>,
    sin2: Vec<f64>,
    loudness_weights: Vec<f64>,
    loudness_weight_sum: f64,
}

fn lut() -> &'static SampleLut {
    static LUT: OnceLock<SampleLut> = OnceLock::new();
    LUT.get_or_init(|| {
        let log_min = MIN_FREQ.log10();
        let log_max = MAX_FREQ.log10();
        let mut freqs = Vec::with_capacity(SAMPLE_POINT_COUNT);
        let mut cos1 = Vec::with_capacity(SAMPLE_POINT_COUNT);
        let mut sin1 = Vec::with_capacity(SAMPLE_POINT_COUNT);
        let mut cos2 = Vec::with_capacity(SAMPLE_POINT_COUNT);
        let mut sin2 = Vec::with_capacity(SAMPLE_POINT_COUNT);
        let mut loudness_weights = Vec::with_capacity(SAMPLE_POINT_COUNT);
        let mut loudness_weight_sum = 0.0;

        for i in 0..SAMPLE_POINT_COUNT {
            let t = i as f64 / (SAMPLE_POINT_COUNT - 1) as f64;
            let f = 10.0_f64.powf(log_min + t * (log_max - log_min));
            let w = TAU * f / FS;
            freqs.push(f);
            cos1.push(w.cos());
            sin1.push(w.sin());
            cos2.push((2.0 * w).cos());
            sin2.push((2.0 * w).sin());
            let lw = a_weight_linear(f);
            loudness_weights.push(lw);
            loudness_weight_sum += lw;
        }

        SampleLut {
            freqs,
            cos1,
            sin1,
            cos2,
            sin2,
            loudness_weights,
            loudness_weight_sum,
        }
    })
}

pub fn sample_freqs() -> &'static [f64] {
    &lut().freqs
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
    db.clamp(min, max)
}

fn calc_coeffs(freq: f64, gain_db: f64, q: f64, filter_type: FilterType) -> BiquadCoeffs {
    if !(freq.is_finite() && freq > 0.0 && q.is_finite() && q > 0.0 && gain_db.is_finite()) {
        return BiquadCoeffs {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        };
    }

    let a = 10.0_f64.powf(gain_db / 40.0);
    let w0 = TAU * freq / FS;
    let sin_w0 = w0.sin();
    let cos_w0 = w0.cos();
    let alpha = sin_w0 / (2.0 * q);

    let (b0, b1, b2, a0, a1, a2) = match filter_type {
        FilterType::LSQ | FilterType::HSQ => {
            let inner = ((a + 1.0 / a) * (1.0 / q - 1.0) + 2.0).max(0.0);
            let shelf_alpha = (sin_w0 / 2.0) * inner.sqrt();
            let two_sqrt_a_alpha = 2.0 * a.sqrt() * shelf_alpha;
            if filter_type == FilterType::LSQ {
                (
                    a * ((a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0),
                    a * ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
                    (a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0),
                    (a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
                )
            } else {
                (
                    a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0),
                    a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
                    (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
                    2.0 * ((a - 1.0) - (a + 1.0) * cos_w0),
                    (a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
                )
            }
        }
        FilterType::LP => {
            let k = 1.0 - cos_w0;
            (
                k / 2.0,
                k,
                k / 2.0,
                1.0 + alpha,
                -2.0 * cos_w0,
                1.0 - alpha,
            )
        }
        FilterType::HP => {
            let k = 1.0 + cos_w0;
            (
                k / 2.0,
                -k,
                k / 2.0,
                1.0 + alpha,
                -2.0 * cos_w0,
                1.0 - alpha,
            )
        }
        FilterType::PK => (
            1.0 + alpha * a,
            -2.0 * cos_w0,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cos_w0,
            1.0 - alpha / a,
        ),
    };

    BiquadCoeffs {
        b0: b0 / a0,
        b1: b1 / a0,
        b2: b2 / a0,
        a1: a1 / a0,
        a2: a2 / a0,
    }
}

fn mag_db_from_trig(c: BiquadCoeffs, cos1: f64, sin1: f64, cos2: f64, sin2: f64) -> f64 {
    let num_re = c.b0 + c.b1 * cos1 + c.b2 * cos2;
    let num_im = -(c.b1 * sin1 + c.b2 * sin2);
    let den_re = 1.0 + c.a1 * cos1 + c.a2 * cos2;
    let den_im = -(c.a1 * sin1 + c.a2 * sin2);

    let mag_sq = (num_re * num_re + num_im * num_im)
        / (den_re * den_re + den_im * den_im).max(1e-18);
    10.0 * mag_sq.max(1e-12).log10()
}

fn mag_db_at_freq(c: BiquadCoeffs, freq: f64) -> f64 {
    let w = TAU * freq / FS;
    mag_db_from_trig(c, w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin())
}

#[derive(Debug, Clone)]
pub struct CombinedCurve {
    pub total_db: Vec<f64>,
    pub max_positive_db: f64,
}

pub fn compute_combined_curve(bands: &[PeqBand]) -> CombinedCurve {
    let l = lut();
    let active: Vec<BiquadCoeffs> = bands
        .iter()
        .filter(|b| {
            b.enabled
                && (matches!(b.filter_type, FilterType::LP | FilterType::HP)
                    || b.gain.abs() > 0.001)
        })
        .map(|b| calc_coeffs(b.freq as f64, b.gain as f64, b.q as f64, b.filter_type))
        .collect();

    let mut total_db = Vec::with_capacity(SAMPLE_POINT_COUNT);
    let mut max_positive_db = 0.0_f64;

    for i in 0..SAMPLE_POINT_COUNT {
        let mut sum = 0.0;
        let c1 = l.cos1[i];
        let s1 = l.sin1[i];
        let c2 = l.cos2[i];
        let s2 = l.sin2[i];
        for c in &active {
            sum += mag_db_from_trig(*c, c1, s1, c2, s2);
        }
        if sum > max_positive_db {
            max_positive_db = sum;
        }
        total_db.push(sum);
    }

    CombinedCurve {
        total_db,
        max_positive_db,
    }
}

pub fn compute_band_gain_db(band: &PeqBand, freq: f64) -> f64 {
    if !band.enabled {
        return 0.0;
    }
    mag_db_at_freq(
        calc_coeffs(
            band.freq as f64,
            band.gain as f64,
            band.q as f64,
            band.filter_type,
        ),
        freq,
    )
}

pub fn compute_single_band_curve(band: &PeqBand) -> Vec<f64> {
    if !band.enabled {
        return vec![0.0; SAMPLE_POINT_COUNT];
    }
    let l = lut();
    let c = calc_coeffs(
        band.freq as f64,
        band.gain as f64,
        band.q as f64,
        band.filter_type,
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
    let l = lut();
    let combined = compute_combined_curve(bands);
    let mut energy = 0.0;
    for i in 0..SAMPLE_POINT_COUNT {
        energy += l.loudness_weights[i]
            * 10.0_f64.powf((combined.total_db[i] + global_gain_db as f64) / 10.0);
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

    fn test_band(index: u8, freq: f32, gain: f32, q: f32, filter_type: FilterType, enabled: bool) -> PeqBand {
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
}
