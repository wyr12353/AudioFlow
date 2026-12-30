//! Automatic Parametric EQ Fitting Engine (Greedy Peak Placement + Least-Squares Coordinate Refinement).
//!
//! Parses REW / squig.link / AutoEq frequency-response CSV/TXT files, overlays built-in
//! audiophile targets (Harman IE 2019, Harman OE 2018, IEF Neutral 2023, Flat) or custom
//! target files, and optimizes up to `max_bands` RBJ biquad filters to minimize weighted MSE.

use serde::{Deserialize, Serialize};

use crate::biquad::{
    calc_coeffs, compute_combined_curve_at, lut_for, mag_db_from_trig, normalized_sample_rate,
    sample_freqs, SampleLut, DEFAULT_SAMPLE_RATE, MAX_FREQ, MIN_FREQ, SAMPLE_POINT_COUNT,
};
use crate::model::{default_band_freq, default_peq_band, FilterType, PeqBand};

pub const GRID_POINTS: usize = SAMPLE_POINT_COUNT;

// Built-in standard targets (Hz, dB relative to 1 kHz)
const TARGET_HARMAN_IE_2019: &[(f64, f64)] = &[
    (20.0, 6.2), (25.0, 6.4), (31.5, 6.5), (40.0, 6.4), (50.0, 6.1), (63.0, 5.5),
    (80.0, 4.7), (100.0, 3.6), (125.0, 2.4), (160.0, 1.3), (200.0, 0.4), (250.0, -0.1),
    (315.0, -0.3), (400.0, -0.3), (500.0, -0.2), (630.0, -0.1), (800.0, 0.0), (1000.0, 0.0),
    (1250.0, 0.5), (1600.0, 2.0), (2000.0, 4.4), (2500.0, 7.2), (3150.0, 9.0), (4000.0, 7.8),
    (5000.0, 6.3), (6300.0, 4.7), (8000.0, 2.8), (10000.0, 0.5), (12500.0, -2.5),
    (16000.0, -5.5), (20000.0, -8.5),
];

const TARGET_HARMAN_OE_2018: &[(f64, f64)] = &[
    (20.0, 5.4), (25.0, 5.5), (31.5, 5.5), (40.0, 5.3), (50.0, 4.9), (63.0, 4.2),
    (80.0, 3.2), (100.0, 2.1), (125.0, 1.1), (160.0, 0.4), (200.0, 0.0), (250.0, 0.0),
    (315.0, 0.0), (400.0, 0.0), (500.0, 0.0), (630.0, 0.0), (800.0, 0.0), (1000.0, 0.0),
    (1250.0, 0.4), (1600.0, 1.8), (2000.0, 4.2), (2500.0, 6.4), (3150.0, 7.4), (4000.0, 6.1),
    (5000.0, 4.4), (6300.0, 3.0), (8000.0, 1.4), (10000.0, -0.5), (12500.0, -2.5),
    (16000.0, -5.0), (20000.0, -7.5),
];

const TARGET_IEF_NEUTRAL_2023: &[(f64, f64)] = &[
    (20.0, 0.6), (31.5, 0.6), (50.0, 0.5), (80.0, 0.4), (125.0, 0.2), (200.0, 0.0),
    (400.0, 0.0), (800.0, 0.0), (1000.0, 0.0), (1250.0, 0.6), (1600.0, 2.1), (2000.0, 4.2),
    (2500.0, 6.2), (3150.0, 7.2), (4000.0, 6.2), (5000.0, 4.8), (6300.0, 3.4), (8000.0, 1.8),
    (10000.0, 0.2), (12500.0, -1.8), (16000.0, -4.0), (20000.0, -6.5),
];

const TARGET_FLAT: &[(f64, f64)] = &[(20.0, 0.0), (1000.0, 0.0), (20000.0, 0.0)];

/// Population-average B&K 5128 JM-1 ("Meta") target with gentle -0.8 dB/oct tilt & subtle sub-bass warmth.
const TARGET_JM1_5128: &[(f64, f64)] = &[
    (20.0, 4.6), (25.0, 4.5), (31.5, 4.4), (40.0, 4.1), (50.0, 3.7), (63.0, 3.2),
    (80.0, 2.7), (100.0, 2.1), (125.0, 1.5), (160.0, 1.0), (200.0, 0.6), (250.0, 0.3),
    (315.0, 0.1), (400.0, 0.0), (500.0, -0.1), (630.0, -0.1), (800.0, 0.0), (1000.0, 0.0),
    (1250.0, 0.4), (1600.0, 1.5), (2000.0, 3.4), (2500.0, 5.4), (3150.0, 6.4), (4000.0, 5.6),
    (5000.0, 4.5), (6300.0, 3.2), (8000.0, 1.8), (10000.0, -0.2), (12500.0, -2.4),
    (16000.0, -4.8), (20000.0, -7.2),
];

/// B&K 5128 Diffuse Field with -1.0 dB/oct preference tilt (reference neutral without extra bass shelf).
const TARGET_BK5128_DF: &[(f64, f64)] = &[
    (20.0, 2.8), (31.5, 2.5), (50.0, 2.0), (80.0, 1.5), (125.0, 1.0), (200.0, 0.6),
    (315.0, 0.3), (500.0, 0.1), (800.0, 0.0), (1000.0, 0.0), (1250.0, 0.5), (1600.0, 1.8),
    (2000.0, 3.8), (2500.0, 5.8), (3150.0, 6.9), (4000.0, 6.0), (5000.0, 4.6), (6300.0, 3.0),
    (8000.0, 1.4), (10000.0, -0.8), (12500.0, -3.2), (16000.0, -5.6), (20000.0, -8.0),
];

/// IEF Preference 2025 (JM-1 inspired IEM target with crisp upper-mid balance and clean bass shelf).
const TARGET_IEF_PREF_2025: &[(f64, f64)] = &[
    (20.0, 5.8), (25.0, 5.7), (31.5, 5.5), (40.0, 5.1), (50.0, 4.6), (63.0, 3.9),
    (80.0, 3.1), (100.0, 2.2), (125.0, 1.4), (160.0, 0.7), (200.0, 0.2), (250.0, 0.0),
    (400.0, -0.1), (630.0, -0.1), (800.0, 0.0), (1000.0, 0.0), (1250.0, 0.5), (1600.0, 1.8),
    (2000.0, 3.8), (2500.0, 5.8), (3150.0, 6.8), (4000.0, 5.9), (5000.0, 4.6), (6300.0, 3.3),
    (8000.0, 2.0), (10000.0, 0.0), (12500.0, -2.2), (16000.0, -4.6), (20000.0, -7.0),
];

fn default_fit_sample_rate() -> f64 {
    DEFAULT_SAMPLE_RATE
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EqFitRequest {
    pub measured_csv: String,
    pub measured_label: Option<String>,
    /// `"harman_ie_2019"` | `"harman_oe_2018"` | `"ief_neutral_2023"` | `"flat"` | `"custom"`
    pub target_preset: String,
    pub target_csv: Option<String>,
    pub target_label: Option<String>,
    pub max_bands: u8,
    pub gain_min: f32,
    pub gain_max: f32,
    pub q_max: f32,
    pub allow_shelves: bool,
    pub fit_min_hz: Option<f32>,
    pub fit_max_hz: Option<f32>,
    /// Endpoint mix rate used to evaluate the fitted biquads.
    #[serde(default = "default_fit_sample_rate")]
    pub sample_rate: f64,
    /// True when LSQ/HSQ `q` is an RBJ shelf slope (Soft EQ / FiiO QX13)
    /// rather than resonant Q, so the fit model matches what gets stored/applied.
    #[serde(default)]
    pub shelf_slope: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CurveOverlayData {
    pub measured_label: Option<String>,
    pub target_label: String,
    /// 220-point log-spaced measured FR normalized to 0 dB @ 1 kHz (optional if target-only)
    pub measured_db: Option<Vec<f32>>,
    /// 220-point log-spaced target FR normalized to 0 dB @ 1 kHz
    pub target_db: Vec<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EqFitResult {
    pub bands: Vec<PeqBand>,
    pub recommended_preamp_db: f32,
    pub rmse_before_db: f32,
    pub rmse_after_db: f32,
    pub overlay: CurveOverlayData,
}

/// Generate the standard log frequency grid aligned with `biquad::sample_freqs()`.
pub fn generate_log_grid(points: usize) -> Vec<f64> {
    if points == SAMPLE_POINT_COUNT {
        return sample_freqs().to_vec();
    }
    let log_min = MIN_FREQ.log10();
    let log_max = MAX_FREQ.log10();
    (0..points)
        .map(|i| {
            let t = (i as f64) / ((points - 1).max(1) as f64);
            10.0_f64.powf(log_min + t * (log_max - log_min))
        })
        .collect()
}

/// Parse REW `.txt`, squig.link `.txt/.csv`, or AutoEq `.csv` frequency-response text
/// into sorted `(freq_hz, spl_db)` pairs.
pub fn parse_fr_table(text: &str) -> Result<Vec<(f64, f64)>, String> {
    let mut pts: Vec<(f64, f64)> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with('*')
            || trimmed.starts_with("//")
        {
            continue;
        }
        // Split on comma, semicolon, tab, or whitespace. Require the first two
        // tokens to be numeric so numbers inside comments/headers are not
        // misidentified as measurements.
        let mut tokens = trimmed
            .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
            .filter(|s| !s.is_empty());
        let (Some(freq_tok), Some(db_tok)) = (tokens.next(), tokens.next()) else {
            continue;
        };
        let (Ok(freq), Ok(db)) = (freq_tok.parse::<f64>(), db_tok.parse::<f64>()) else {
            continue;
        };
        if freq.is_finite() && db.is_finite() && (10.0..=24_000.0).contains(&freq) {
            pts.push((freq, db));
        }
    }
    if pts.len() < 8 {
        return Err("FR data has fewer than 8 valid (frequency, dB) points".to_string());
    }
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Deduplicate identical frequencies by averaging all duplicates (running mean).
    let mut dedup: Vec<(f64, f64)> = Vec::with_capacity(pts.len());
    let mut duplicate_count = 0u32;
    for (f, db) in pts {
        if let Some(last) = dedup.last_mut() {
            if (last.0 - f).abs() < 1e-4 {
                duplicate_count = duplicate_count.saturating_add(1);
                last.1 += (db - last.1) / f64::from(duplicate_count);
                continue;
            }
        }
        dedup.push((f, db));
        duplicate_count = 1;
    }
    Ok(dedup)
}

/// Log-frequency linear interpolation of a `(freq, db)` table onto `grid`, normalized to 0 dB @ 1 kHz.
pub fn resample_and_normalize(table: &[(f64, f64)], grid: &[f64]) -> Vec<f64> {
    let eval = |freq: f64| -> f64 {
        if freq <= table[0].0 {
            return table[0].1;
        }
        if freq >= table[table.len() - 1].0 {
            return table[table.len() - 1].1;
        }
        let idx = table.partition_point(|&(f, _)| f < freq);
        let (f0, y0) = table[idx - 1];
        let (f1, y1) = table[idx];
        let denom = (f1.ln() - f0.ln()).max(1e-12);
        let alpha = ((freq.ln() - f0.ln()) / denom).clamp(0.0, 1.0);
        y0 + alpha * (y1 - y0)
    };
    let ref_1k = eval(1000.0);
    grid.iter().map(|&f| eval(f) - ref_1k).collect()
}

pub fn target_curve_by_id(id: &str) -> (&'static str, &'static [(f64, f64)]) {
    match id {
        "harman_ie_2019" => ("Harman IE 2019", TARGET_HARMAN_IE_2019),
        "harman_oe_2018" => ("Harman OE 2018", TARGET_HARMAN_OE_2018),
        "ief_neutral_2023" => ("IEF Neutral 2023", TARGET_IEF_NEUTRAL_2023),
        "jm1_5128" => ("JM-1 (5128 Meta)", TARGET_JM1_5128),
        "bk5128_df" => ("B&K 5128 DF", TARGET_BK5128_DF),
        "ief_pref_2025" => ("IEF Preference 2025", TARGET_IEF_PREF_2025),
        _ => ("Flat 0 dB", TARGET_FLAT),
    }
}

/// Parses a saved custom target CSV/TXT string into a 220-point chart overlay.
pub fn custom_target_overlay(name: &str, csv: &str) -> Result<CurveOverlayData, String> {
    let table = parse_fr_table(csv)?;
    let grid = generate_log_grid(GRID_POINTS);
    let target_db = resample_and_normalize(&table, &grid)
        .into_iter()
        .map(|v| (v * 100.0).round() as f32 / 100.0)
        .collect();
    Ok(CurveOverlayData {
        measured_label: None,
        target_label: name.to_string(),
        measured_db: None,
        target_db,
    })
}

/// Return a built-in target curve overlay aligned to `SAMPLE_FREQS` (220 log points).
pub fn builtin_target_overlay(preset_id: &str) -> CurveOverlayData {
    let grid = generate_log_grid(GRID_POINTS);
    let (label, table) = target_curve_by_id(preset_id);
    let target_db = resample_and_normalize(table, &grid)
        .into_iter()
        .map(|v| (v * 100.0).round() as f32 / 100.0)
        .collect();
    CurveOverlayData {
        measured_label: None,
        target_label: label.to_string(),
        measured_db: None,
        target_db,
    }
}

#[derive(Debug, Clone, Copy)]
struct OptFilter {
    filter_type: FilterType,
    log_freq: f64,
    gain: f64,
    log_q: f64,
}

impl OptFilter {
    fn freq(&self) -> f64 {
        10.0_f64.powf(self.log_freq)
    }

    fn q(&self) -> f64 {
        10.0_f64.powf(self.log_q)
    }
}

fn eval_biquad_mag_grid(
    f: OptFilter,
    out: &mut [f64],
    sample_rate: f64,
    lut: &SampleLut,
    shelf_slope: bool,
) {
    let freq = f.freq();
    let gain = f.gain;
    let q = f.q();
    if gain.abs() < 1e-6 || freq <= 0.0 || q <= 0.0 {
        out.fill(0.0);
        return;
    }

    let c = calc_coeffs(freq, gain, q, f.filter_type, sample_rate, shelf_slope);
    for (i, slot) in out.iter_mut().enumerate().take(SAMPLE_POINT_COUNT) {
        *slot = mag_db_from_trig(c, lut.cos1[i], lut.sin1[i], lut.cos2[i], lut.sin2[i]);
    }
}

fn weighted_rmse(err: &[f64], weights: &[f64]) -> f64 {
    let mut num = 0.0;
    let mut den = 0.0;
    for (&e, &w) in err.iter().zip(weights.iter()) {
        if w > 0.0 {
            num += w * e * e;
            den += w;
        }
    }
    if den <= 1e-12 {
        0.0
    } else {
        (num / den).sqrt()
    }
}

fn weighted_sse_with_bias(total_eq: &[f64], desired: &[f64], weights: &[f64]) -> (f64, f64) {
    let mut sum_w = 0.0;
    let mut sum_wd = 0.0;
    for i in 0..total_eq.len() {
        let w = weights[i];
        if w > 0.0 {
            sum_w += w;
            sum_wd += w * (desired[i] - total_eq[i]);
        }
    }
    // Optimal constant offset (clamped moderately so EQ stays centered near 0 dB)
    let bias = if sum_w > 1e-12 {
        (sum_wd / sum_w).clamp(-6.0, 6.0)
    } else {
        0.0
    };
    let mut sse = 0.0;
    for i in 0..total_eq.len() {
        let w = weights[i];
        if w > 0.0 {
            let d = (total_eq[i] + bias) - desired[i];
            sse += w * d * d;
        }
    }
    (sse, bias)
}

fn weighted_sse_zero_bias(total_eq: &[f64], desired: &[f64], weights: &[f64]) -> f64 {
    let mut sse = 0.0;
    for i in 0..total_eq.len() {
        let w = weights[i];
        if w > 0.0 {
            let d = total_eq[i] - desired[i];
            sse += w * d * d;
        }
    }
    sse
}

fn sanitize_fit_range(
    fit_min_hz: Option<f32>,
    fit_max_hz: Option<f32>,
) -> Result<(f64, f64), String> {
    let min = match fit_min_hz {
        Some(value) if value.is_finite() => f64::from(value),
        Some(_) => return Err("fitMinHz must be a finite frequency".to_string()),
        None => 20.0,
    };
    let max = match fit_max_hz {
        Some(value) if value.is_finite() => f64::from(value),
        Some(_) => return Err("fitMaxHz must be a finite frequency".to_string()),
        None => 10_000.0,
    };
    Ok((min, max))
}

fn fit_peq_from_desired_grid(
    desired_unclamped: &[f64],
    req: &EqFitRequest,
    preserve_dc: bool,
) -> (Vec<PeqBand>, f32, f32, f32) {
    let max_bands = (req.max_bands as usize).clamp(1, 32);
    let gain_min = if req.gain_min.is_finite() {
        (req.gain_min as f64).min(-0.1)
    } else {
        -12.0
    };
    let gain_max = if req.gain_max.is_finite() {
        (req.gain_max as f64).max(0.1)
    } else {
        12.0
    };
    let q_max = if req.q_max.is_finite() {
        (req.q_max as f64).clamp(0.4, 10.0)
    } else {
        10.0
    };
    let q_min = 0.4_f64.min(q_max);
    let (fit_min_raw, fit_max_raw) = sanitize_fit_range(req.fit_min_hz, req.fit_max_hz)
        .unwrap_or((20.0, 16_000.0));
    let fit_min = fit_min_raw.clamp(20.0, 1000.0);
    let fit_max = fit_max_raw.clamp(2000.0, 20_000.0);

    let grid = sample_freqs();
    let sample_rate = normalized_sample_rate(req.sample_rate);
    let lut = lut_for(sample_rate);

    let mut desired = vec![0.0_f64; GRID_POINTS];
    let mut weights = vec![0.0_f64; GRID_POINTS];
    for i in 0..GRID_POINTS {
        let f = grid[i];
        desired[i] = desired_unclamped[i].clamp(-18.0, 18.0);
        weights[i] = if f >= fit_min && f <= fit_max {
            1.0
        } else if f > fit_max && f <= fit_max * 1.4 {
            0.25
        } else {
            0.0
        };
    }

    let w_sum: f64 = weights.iter().sum();
    let (init_sse, desired_centered) = if preserve_dc {
        (
            weighted_sse_zero_bias(&vec![0.0; GRID_POINTS], &desired, &weights),
            desired.clone(),
        )
    } else {
        let (sse, bias) = weighted_sse_with_bias(&vec![0.0; GRID_POINTS], &desired, &weights);
        let mut centered = desired.clone();
        for d in &mut centered {
            *d -= bias;
        }
        (sse, centered)
    };
    let rmse_before = (init_sse / w_sum.max(1e-12)).sqrt();

    let log_f_min = fit_min.log10();
    let log_f_max = fit_max.log10();
    let log_q_min = q_min.log10();
    let log_q_max = q_max.min(8.0).max(q_min).log10();

    // ── Stage 1: Greedy Peak Fitting ──────────────────────────────────────────
    let mut filters: Vec<OptFilter> = Vec::with_capacity(max_bands);
    let mut total_eq = vec![0.0_f64; GRID_POINTS];
    let mut tmp = vec![0.0_f64; GRID_POINTS];

    // Optional broad Low Shelf if allowed & bass (<120 Hz) has a consistent bias
    if req.allow_shelves && max_bands >= 3 {
        let bass_vals: Vec<f64> = grid
            .iter()
            .zip(desired_centered.iter())
            .filter(|(&f, _)| f >= fit_min && f <= 105.0)
            .map(|(_, &d)| d)
            .collect();
        if !bass_vals.is_empty() {
            let bass_mean = bass_vals.iter().sum::<f64>() / (bass_vals.len() as f64);
            if bass_mean.abs() >= 1.2 {
                let flt = OptFilter {
                    filter_type: FilterType::LSQ,
                    log_freq: 105.0_f64.log10(),
                    gain: bass_mean.clamp(gain_min, gain_max),
                    log_q: 0.71_f64.clamp(q_min, q_max).log10(),
                };
                eval_biquad_mag_grid(flt, &mut tmp, sample_rate, &lut, req.shelf_slope);
                for i in 0..GRID_POINTS {
                    total_eq[i] += tmp[i];
                }
                filters.push(flt);
            }
        }
    }

    while filters.len() < max_bands {
        let mut best_i = None;
        let mut best_abs = 0.0_f64;
        for i in 0..GRID_POINTS {
            if weights[i] < 0.99 {
                continue;
            }
            let err = desired_centered[i] - total_eq[i];
            if err.abs() > best_abs {
                best_abs = err.abs();
                best_i = Some(i);
            }
        }
        let Some(pk_i) = best_i else { break };
        if best_abs < 0.25 {
            break;
        }
        let pk_err = desired_centered[pk_i] - total_eq[pk_i];
        let half = pk_err * 0.5;
        let mut left_i = pk_i;
        while left_i > 0
            && weights[left_i - 1] > 0.0
            && (desired_centered[left_i - 1] - total_eq[left_i - 1]) * pk_err.signum()
                > half.abs()
        {
            left_i -= 1;
        }
        let mut right_i = pk_i;
        while right_i + 1 < GRID_POINTS
            && weights[right_i + 1] > 0.0
            && (desired_centered[right_i + 1] - total_eq[right_i + 1]) * pk_err.signum()
                > half.abs()
        {
            right_i += 1;
        }
        let fc = grid[pk_i];
        let bw = (grid[right_i] - grid[left_i]).max(fc * 0.12);
        let q_est = (fc / bw).clamp(q_min.max(0.6).min(q_max), q_max.min(6.0));
        let flt = OptFilter {
            filter_type: FilterType::PK,
            log_freq: fc.log10().clamp(log_f_min, log_f_max),
            gain: pk_err.clamp(gain_min, gain_max),
            log_q: q_est.log10().clamp(log_q_min, log_q_max),
        };
        eval_biquad_mag_grid(flt, &mut tmp, sample_rate, &lut, req.shelf_slope);
        for i in 0..GRID_POINTS {
            total_eq[i] += tmp[i];
        }
        filters.push(flt);
    }

    // ── Stage 2: Coordinate-Descent Least-Squares Refinement ──────────────────
    let mut band_curves: Vec<Vec<f64>> = filters
        .iter()
        .map(|&flt| {
            let mut c = vec![0.0_f64; GRID_POINTS];
            eval_biquad_mag_grid(flt, &mut c, sample_rate, &lut, req.shelf_slope);
            c
        })
        .collect();

    let mut step_log_f = 0.12_f64;
    let mut step_gain = 1.6_f64;
    let mut step_log_q = 0.18_f64;
    let mut trial_curve = vec![0.0_f64; GRID_POINTS];
    let mut base_eq = vec![0.0_f64; GRID_POINTS];
    let mut cand_eq = vec![0.0_f64; GRID_POINTS];

    let eval_sse = |eq: &[f64]| -> f64 {
        if preserve_dc {
            weighted_sse_zero_bias(eq, &desired_centered, &weights)
        } else {
            weighted_sse_with_bias(eq, &desired_centered, &weights).0
        }
    };

    for _pass in 0..10 {
        for b_idx in 0..filters.len() {
            for i in 0..GRID_POINTS {
                base_eq[i] = total_eq[i] - band_curves[b_idx][i];
            }
            let mut best_sse = eval_sse(&total_eq);
            let mut cur = filters[b_idx];

            for &(param_kind, step) in &[(0u8, step_gain), (1, step_log_f), (2, step_log_q)] {
                for delta in [step, -step] {
                    let mut cand = cur;
                    match param_kind {
                        0 => cand.gain = (cand.gain + delta).clamp(gain_min, gain_max),
                        1 => {
                            let (lo, hi) = if cand.filter_type == FilterType::LSQ {
                                (30.0_f64.log10(), 250.0_f64.log10())
                            } else {
                                (log_f_min, log_f_max)
                            };
                            cand.log_freq = (cand.log_freq + delta).clamp(lo, hi);
                        }
                        _ => {
                            let (lo, hi) = if cand.filter_type == FilterType::LSQ {
                                let hi = if req.shelf_slope {
                                    1.0_f64.min(q_max)
                                } else {
                                    1.2_f64.min(q_max)
                                };
                                (q_min.max(0.5).min(hi).log10(), hi.log10())
                            } else {
                                (log_q_min, log_q_max)
                            };
                            cand.log_q = (cand.log_q + delta).clamp(lo, hi);
                        }
                    }
                    eval_biquad_mag_grid(
                        cand,
                        &mut trial_curve,
                        sample_rate,
                        &lut,
                        req.shelf_slope,
                    );
                    for i in 0..GRID_POINTS {
                        cand_eq[i] = base_eq[i] + trial_curve[i];
                    }
                    let sse = eval_sse(&cand_eq);
                    if sse + 1e-6 < best_sse {
                        best_sse = sse;
                        cur = cand;
                        band_curves[b_idx].copy_from_slice(&trial_curve);
                        total_eq.copy_from_slice(&cand_eq);
                        break;
                    }
                }
            }
            filters[b_idx] = cur;
        }
        step_log_f *= 0.58;
        step_gain *= 0.58;
        step_log_q *= 0.58;
    }

    // Drop negligible filters & sort ascending by frequency
    filters.retain(|f| f.gain.abs() >= 0.15);
    filters.sort_by(|a, b| a.log_freq.total_cmp(&b.log_freq));

    // Recompute exact quantized bands & post-fit RMSE
    let mut final_eq = vec![0.0_f64; GRID_POINTS];
    let mut bands = Vec::with_capacity(max_bands);
    for (idx, f) in filters.iter().enumerate() {
        let freq = f.freq().round().clamp(20.0, 20_000.0);
        let gain = ((f.gain * 10.0).round() / 10.0).clamp(gain_min, gain_max);
        let q_ceiling = if req.shelf_slope
            && matches!(f.filter_type, FilterType::LSQ | FilterType::HSQ)
        {
            q_max.min(1.0)
        } else {
            q_max
        };
        let q = ((f.q() * 100.0).round() / 100.0).clamp(q_min, q_ceiling.max(q_min));
        eval_biquad_mag_grid(
            OptFilter {
                filter_type: f.filter_type,
                log_freq: freq.log10(),
                gain,
                log_q: q.log10(),
            },
            &mut tmp,
            sample_rate,
            &lut,
            req.shelf_slope,
        );
        for i in 0..GRID_POINTS {
            final_eq[i] += tmp[i];
        }
        bands.push(PeqBand {
            index: idx as u8,
            enabled: true,
            filter_type: f.filter_type,
            freq: freq as f32,
            gain: gain as f32,
            q: q as f32,
        });
    }
    while bands.len() < max_bands {
        let i = bands.len();
        bands.push(default_peq_band(i as u8, default_band_freq(i, max_bands)));
    }

    let err_after: Vec<f64> = if preserve_dc {
        (0..GRID_POINTS)
            .map(|i| final_eq[i] - desired_unclamped[i])
            .collect()
    } else {
        let (_, final_bias) = weighted_sse_with_bias(&final_eq, &desired_centered, &weights);
        (0..GRID_POINTS)
            .map(|i| (final_eq[i] + final_bias) - desired_centered[i])
            .collect()
    };
    let rmse_after = weighted_rmse(&err_after, &weights);

    let refined_max_pos =
        compute_combined_curve_at(&bands, sample_rate, req.shelf_slope).max_positive_db;
    let recommended_preamp_db = if refined_max_pos <= 0.05 {
        0.0
    } else {
        (-refined_max_pos.ceil()).clamp(-30.0, 0.0) as f32
    };

    (
        bands,
        recommended_preamp_db,
        (rmse_before * 100.0).round() as f32 / 100.0,
        (rmse_after * 100.0).round() as f32 / 100.0,
    )
}

/// Fit parametric EQ filters to match `measured_csv` onto `target_preset` / `target_csv`.
pub fn fit_peq_from_fr(req: &EqFitRequest) -> Result<EqFitResult, String> {
    sanitize_fit_range(req.fit_min_hz, req.fit_max_hz)?;
    let grid = sample_freqs();
    let measured_tbl = parse_fr_table(&req.measured_csv)?;
    let measured_norm = resample_and_normalize(&measured_tbl, grid);

    let (target_label, target_norm) = if req.target_preset == "custom" {
        let raw = req
            .target_csv
            .as_deref()
            .ok_or_else(|| "Custom target CSV is required when targetPreset == 'custom'".to_string())?;
        let tbl = parse_fr_table(raw)?;
        let lbl = req
            .target_label
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Custom Target".to_string());
        (lbl, resample_and_normalize(&tbl, grid))
    } else {
        let (lbl, tbl) = target_curve_by_id(&req.target_preset);
        (lbl.to_string(), resample_and_normalize(tbl, grid))
    };

    let desired_unclamped: Vec<f64> = (0..GRID_POINTS)
        .map(|i| target_norm[i] - measured_norm[i])
        .collect();
    let (bands, recommended_preamp_db, rmse_before_db, rmse_after_db) =
        fit_peq_from_desired_grid(&desired_unclamped, req, false);

    let overlay = CurveOverlayData {
        measured_label: req
            .measured_label
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| Some("Measured FR".to_string())),
        target_label,
        measured_db: Some(
            measured_norm
                .into_iter()
                .map(|v| (v * 100.0).round() as f32 / 100.0)
                .collect(),
        ),
        target_db: target_norm
            .into_iter()
            .map(|v| (v * 100.0).round() as f32 / 100.0)
            .collect(),
    };

    Ok(EqFitResult {
        bands,
        recommended_preamp_db,
        rmse_before_db,
        rmse_after_db,
        overlay,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefitResult {
    pub bands: Vec<PeqBand>,
    pub recommended_preamp_db: f32,
    pub rmse_db: Option<f32>,
    pub refitted: bool,
}

/// Adapts an arbitrary source PEQ curve to the target device's capabilities.
/// When the active band count exceeds `caps.peq_bands` or uses filter types
/// unsupported by the hardware, evaluates the source frequency response and
/// refits an optimal approximation using [`fit_peq_from_fr`] instead of
/// truncating and discarding upper bands.
pub fn refit_peq_bands_for_device(
    source_bands: &[PeqBand],
    source_preamp_db: f32,
    caps: &crate::model::DriverCapabilities,
    sample_rate: f64,
) -> RefitResult {
    if caps.peq_bands == 0 {
        return RefitResult {
            bands: Vec::new(),
            recommended_preamp_db: 0.0,
            rmse_db: None,
            refitted: false,
        };
    }
    let max_bands = caps.peq_bands as usize;
    let gain_min = caps.peq_gain_min;
    let gain_max = caps.peq_gain_max;
    let q_max = caps.q_max();
    let shelf_slope = caps.uses_shelf_slope();
    let finite_or = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
    let active: Vec<&PeqBand> = source_bands
        .iter()
        .filter(|b| {
            b.enabled
                && b.freq.is_finite()
                && b.q.is_finite()
                && (matches!(b.filter_type, FilterType::LP | FilterType::HP)
                    || (b.gain.is_finite() && b.gain.abs() >= 0.01))
        })
        .collect();

    let all_types_supported = active.iter().all(|b| {
        caps.filter_types.is_empty() || caps.filter_types.contains(&b.filter_type)
    });
    let fits_natively = active.len() <= max_bands && all_types_supported;

    if fits_natively || active.is_empty() {
        let mut out: Vec<PeqBand> = Vec::with_capacity(if caps.uses_soft_eq_peq() {
            source_bands.len().clamp(1, max_bands)
        } else {
            max_bands
        });
        let source_slice = if source_bands.len() <= max_bands {
            source_bands.iter().collect::<Vec<_>>()
        } else {
            active
        };
        for (i, b) in source_slice.into_iter().take(max_bands).enumerate() {
            let ftype = if caps.filter_types.is_empty() || caps.filter_types.contains(&b.filter_type)
            {
                b.filter_type
            } else {
                FilterType::PK
            };
            let q_hi = caps.q_max_for_filter(ftype);
            out.push(PeqBand {
                index: i as u8,
                enabled: b.enabled && b.freq.is_finite() && b.gain.is_finite() && b.q.is_finite(),
                filter_type: ftype,
                freq: finite_or(b.freq, 1_000.0).clamp(20.0, 20_000.0),
                gain: if matches!(ftype, FilterType::LP | FilterType::HP) {
                    0.0
                } else {
                    finite_or(b.gain, 0.0).clamp(gain_min, gain_max)
                },
                q: finite_or(b.q, 0.71).clamp(0.1, q_hi),
            });
        }
        if !caps.uses_soft_eq_peq() {
            while out.len() < max_bands {
                let i = out.len();
                out.push(default_peq_band(i as u8, default_band_freq(i, max_bands)));
            }
        } else if out.is_empty() {
            out = crate::soft_eq::default_soft_eq_bands();
        }
        for (i, b) in out.iter_mut().enumerate() {
            caps.normalize_band_limits(i, b);
        }
        let preamp = crate::biquad::clamp_global_gain_db(
            finite_or(source_preamp_db, 0.0),
            Some(caps),
        );
        return RefitResult {
            bands: out,
            recommended_preamp_db: preamp,
            rmse_db: None,
            refitted: false,
        };
    }

    // Evaluate source curve directly on the 220-point grid and fit without 1 kHz
    // normalization or DC re-centering so L/R level offsets and true RMSE are preserved.
    let sr = normalized_sample_rate(sample_rate);
    let source_curve = compute_combined_curve_at(source_bands, sr, false);
    let allow_shelves =
        caps.filter_types.is_empty() || caps.filter_types.contains(&FilterType::LSQ);
    let req = EqFitRequest {
        measured_csv: String::new(),
        measured_label: Some("Source PEQ".to_string()),
        target_preset: "flat".to_string(),
        target_csv: None,
        target_label: None,
        max_bands: max_bands.min(u8::MAX as usize) as u8,
        gain_min,
        gain_max,
        q_max,
        allow_shelves,
        fit_min_hz: Some(20.0),
        fit_max_hz: Some(16_000.0),
        sample_rate: sr,
        shelf_slope,
    };
    let (mut bands, _rec_preamp, _rmse_before, rmse_after) =
        fit_peq_from_desired_grid(&source_curve.total_db, &req, true);
    for (i, b) in bands.iter_mut().enumerate() {
        caps.normalize_band_limits(i, b);
    }
    // Preserve the source curve's absolute level, including its preamp, while
    // never allowing the refitted bands to push the output above 0 dBFS.
    let fitted_curve = compute_combined_curve_at(&bands, sr, shelf_slope);
    let fitted_peak = fitted_curve.max_positive_db;
    let source_preamp = f64::from(finite_or(source_preamp_db, 0.0));
    let level_matched_preamp = source_curve.max_positive_db + source_preamp - fitted_peak;
    let anti_clip_preamp = -fitted_peak.ceil();
    let combined_preamp = level_matched_preamp.min(anti_clip_preamp) as f32;
    let preamp = crate::biquad::clamp_global_gain_db(combined_preamp, Some(caps));
    RefitResult {
        bands,
        recommended_preamp_db: preamp,
        rmse_db: Some(rmse_after),
        refitted: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refit_native_fast_path_enforces_explicit_per_band_overrides() {
        let caps = crate::model::DriverCapabilities {
            peq_bands: 7,
            filter_types: vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::HSQ,
                FilterType::LP,
                FilterType::HP,
            ],
            band_filter_types: Some(vec![
                vec![FilterType::PK, FilterType::LSQ, FilterType::HP, FilterType::LP],
                vec![FilterType::PK],
                vec![FilterType::PK],
                vec![FilterType::PK],
                vec![FilterType::PK, FilterType::HSQ, FilterType::LP],
                vec![FilterType::LSQ],
                vec![FilterType::HSQ],
            ]),
            band_q_max: Some(vec![9.9, 9.9, 9.9, 9.9, 9.9, 1.5, 1.5]),
            band_q_min: Some(vec![0.5; 7]),
            band_freq_ranges: Some(vec![
                (20.0, 20_000.0),
                (20.0, 20_000.0),
                (20.0, 20_000.0),
                (20.0, 20_000.0),
                (20.0, 20_000.0),
                (20.0, 150.0),
                (3_000.0, 10_000.0),
            ]),
            ..Default::default()
        };
        // Types are all in global filter_types and count <= 7, so fits_natively fast path triggers.
        let mut source = vec![crate::model::default_peq_band(0, 100.0); 7];
        for (i, b) in source.iter_mut().enumerate() {
            b.index = i as u8;
            b.enabled = true;
            b.gain = 2.0;
            b.q = 2.0;
            b.freq = 1_000.0;
        }
        source[1].filter_type = FilterType::HSQ; // global supports it, band 2 slot must stay PK
        source[5].freq = 6_500.0; // Bass slot must clamp to <=150 Hz and Q <= 1.5
        source[5].q = 9.9;
        source[6].freq = 500.0; // Treble slot must clamp to >=3000 Hz
        source[6].filter_type = FilterType::LSQ; // Treble slot must become HSQ

        let res = refit_peq_bands_for_device(&source, 0.0, &caps, 48_000.0);
        assert!(!res.refitted, "test expects native fast path");
        assert_eq!(res.bands.len(), 7);
        assert_eq!(res.bands[1].filter_type, FilterType::PK);
        assert_eq!(res.bands[5].filter_type, FilterType::LSQ);
        assert!(res.bands[5].freq <= 150.0 && res.bands[5].q <= 1.5);
        assert_eq!(res.bands[6].filter_type, FilterType::HSQ);
        assert!(res.bands[6].freq >= 3_000.0 && res.bands[6].q <= 1.5);
    }

    #[test]
    fn parses_rew_and_squig_csv_formats() {
        let rew = "\
* Measurement data saved by REW
* Freq(Hz) SPL(dB) Phase(degrees)
20.0\t82.5\t-12.0
50.0\t84.0\t-5.0
100.0\t85.2\t0.0
250.0\t83.1\t2.0
500.0\t81.0\t4.0
1000.0\t80.0\t0.0
4000.0\t86.5\t-10.0
10000.0\t78.0\t-20.0
";
        let pts = parse_fr_table(rew).unwrap();
        assert_eq!(pts.len(), 8);
        assert!((pts[0].0 - 20.0).abs() < 1e-6);

        let csv = "frequency,raw\n20,80\n40,81\n80,82\n200,80\n500,79\n1000,80\n3000,85\n8000,78\n";
        let pts2 = parse_fr_table(csv).unwrap();
        assert_eq!(pts2.len(), 8);
    }

    #[test]
    fn greedy_plus_lsq_autofit_accurately_recovers_synthetic_fr() {
        // Generate synthetic measured FR that deviates from Flat by -5 dB @ 100 Hz, +6 dB @ 3000 Hz, -4 dB @ 7000 Hz
        let grid = generate_log_grid(120);
        let true_filters = [
            OptFilter { filter_type: FilterType::PK, log_freq: 100.0_f64.log10(), gain: -5.0, log_q: 1.2_f64.log10() },
            OptFilter { filter_type: FilterType::PK, log_freq: 3000.0_f64.log10(), gain: 6.0, log_q: 2.0_f64.log10() },
            OptFilter { filter_type: FilterType::PK, log_freq: 7000.0_f64.log10(), gain: -4.0, log_q: 3.0_f64.log10() },
        ];
        let mut meas = vec![0.0_f64; grid.len()];
        for flt in true_filters {
            let band = PeqBand {
                index: 0,
                enabled: true,
                filter_type: flt.filter_type,
                freq: flt.freq() as f32,
                gain: flt.gain as f32,
                q: flt.q() as f32,
            };
            for (i, &f) in grid.iter().enumerate() {
                meas[i] += crate::biquad::compute_band_gain_db_at(&band, f, 96_000.0, false);
            }
        }
        let mut csv = String::from("frequency,raw\n");
        for (&f, &db) in grid.iter().zip(meas.iter()) {
            csv.push_str(&format!("{f:.2},{db:.3}\n"));
        }

        let res = fit_peq_from_fr(&EqFitRequest {
            measured_csv: csv,
            measured_label: Some("Test IEM".into()),
            target_preset: "flat".into(),
            target_csv: None,
            target_label: None,
            max_bands: 8,
            gain_min: -12.0,
            gain_max: 12.0,
            q_max: 10.0,
            allow_shelves: true,
            fit_min_hz: Some(20.0),
            fit_max_hz: Some(10_000.0),
            sample_rate: 96_000.0,
            shelf_slope: false,
        })
        .unwrap();

        assert_eq!(res.bands.len(), 8);
        assert!(res.rmse_before_db > 1.5, "before RMSE should be significant: {}", res.rmse_before_db);
        assert!(
            res.rmse_after_db < 0.35,
            "after RMSE should drop sharply (got {} dB from {} dB)",
            res.rmse_after_db,
            res.rmse_before_db
        );
        assert!(res.overlay.measured_db.as_ref().unwrap().len() == GRID_POINTS);
        assert!(res.overlay.target_db.len() == GRID_POINTS);
    }

    #[test]
    fn refit_peq_bands_refits_excess_and_unsupported_filter_types_accurately() {
        let source = vec![
            PeqBand { index: 0, enabled: true, filter_type: FilterType::LSQ, freq: 85.0, gain: 4.5, q: 0.71 },
            PeqBand { index: 1, enabled: true, filter_type: FilterType::PK, freq: 180.0, gain: -2.0, q: 1.4 },
            PeqBand { index: 2, enabled: true, filter_type: FilterType::PK, freq: 650.0, gain: 1.5, q: 1.8 },
            PeqBand { index: 3, enabled: true, filter_type: FilterType::PK, freq: 1800.0, gain: -3.2, q: 2.2 },
            PeqBand { index: 4, enabled: true, filter_type: FilterType::PK, freq: 3400.0, gain: 3.8, q: 2.5 },
            PeqBand { index: 5, enabled: true, filter_type: FilterType::PK, freq: 5800.0, gain: -4.0, q: 3.5 },
            PeqBand { index: 6, enabled: true, filter_type: FilterType::HSQ, freq: 9500.0, gain: 2.5, q: 0.71 },
        ];
        // 5-band PK-only target device
        let mut pk5_caps = crate::soft_eq::soft_eq_capabilities();
        pk5_caps.peq_bands = 5;
        pk5_caps.filter_types = vec![FilterType::PK];
        pk5_caps.is_software_eq = false;
        pk5_caps.peq_uses_soft_eq = false;

        let res = refit_peq_bands_for_device(&source, -4.5, &pk5_caps, 48_000.0);
        assert!(res.refitted, "should refit 7-band LSQ/PK/HSQ into 5-band PK-only");
        assert_eq!(res.bands.len(), 5);
        assert!(res.bands.iter().all(|b| b.filter_type == FilterType::PK));
        assert!(
            res.rmse_db.unwrap_or(99.0) < 1.2,
            "refit RMSE should be small, got {:?}",
            res.rmse_db
        );

        // Compatible Soft EQ target should pass through all 7 source bands without refitting
        let soft_caps = crate::soft_eq::soft_eq_capabilities();
        let pass = refit_peq_bands_for_device(&source, -4.5, &soft_caps, 48_000.0);
        assert!(!pass.refitted, "compatible target should not trigger refit");
        assert_eq!(pass.bands.len(), 7);
        assert_eq!(pass.bands[0].filter_type, FilterType::LSQ);
    }

    #[test]
    fn refit_preserves_source_preamp_headroom_without_raising_output_peak() {
        let source = vec![
            PeqBand { index: 0, enabled: true, filter_type: FilterType::LSQ, freq: 85.0, gain: 4.5, q: 0.71 },
            PeqBand { index: 1, enabled: true, filter_type: FilterType::PK, freq: 180.0, gain: -2.0, q: 1.4 },
            PeqBand { index: 2, enabled: true, filter_type: FilterType::PK, freq: 650.0, gain: 1.5, q: 1.8 },
            PeqBand { index: 3, enabled: true, filter_type: FilterType::PK, freq: 1800.0, gain: -3.2, q: 2.2 },
            PeqBand { index: 4, enabled: true, filter_type: FilterType::PK, freq: 3400.0, gain: 3.8, q: 2.5 },
            PeqBand { index: 5, enabled: true, filter_type: FilterType::PK, freq: 5800.0, gain: -4.0, q: 3.5 },
            PeqBand { index: 6, enabled: true, filter_type: FilterType::HSQ, freq: 9500.0, gain: 2.5, q: 0.71 },
        ];
        let mut caps = crate::soft_eq::soft_eq_capabilities();
        caps.peq_bands = 5;
        caps.filter_types = vec![FilterType::PK];
        caps.is_software_eq = false;
        caps.peq_uses_soft_eq = false;

        let zero = refit_peq_bands_for_device(&source, 0.0, &caps, 48_000.0);
        let neg20 = refit_peq_bands_for_device(&source, -20.0, &caps, 48_000.0);
        let neg30 = refit_peq_bands_for_device(&source, -30.0, &caps, 48_000.0);
        assert!(zero.refitted && neg20.refitted && neg30.refitted);
        assert!(
            (neg30.recommended_preamp_db - neg20.recommended_preamp_db + 10.0).abs() < 0.2,
            "extra source preamp must carry through after refit, got {} vs {}",
            neg30.recommended_preamp_db,
            neg20.recommended_preamp_db
        );
        let peak_of = |res: &RefitResult| {
            crate::biquad::compute_combined_curve_at(&res.bands, 48_000.0, caps.shelf_q_is_slope)
                .max_positive_db
                + f64::from(res.recommended_preamp_db)
        };
        let source_peak = crate::biquad::compute_combined_curve_at(&source, 48_000.0, false)
            .max_positive_db;
        let zero_peak = peak_of(&zero);
        let neg20_peak = peak_of(&neg20);
        assert!(zero_peak <= 0.05, "fitted peak should not clip: {zero_peak}");
        assert!(
            (neg20_peak - (source_peak - 20.0)).abs() < 0.2,
            "refit should preserve source level: got {neg20_peak}, source total {}",
            source_peak - 20.0
        );
        assert!(neg20_peak < -15.0, "20 dB source headroom must be retained: {neg20_peak}");

        let clamped = refit_peq_bands_for_device(&source, -500.0, &caps, 48_000.0);
        let (min_gain, _) = crate::biquad::global_gain_range(Some(&caps));
        assert!(clamped.recommended_preamp_db >= min_gain);
    }

    #[test]
    fn fr_parser_ignores_comment_numbers_and_averages_duplicate_frequencies() {
        let text = "\
* header 999 123
// comment 500 600
Smooth 1/12 700 800
20,80
20,82
20,84
40,81
80,82
200,80
500,79
1000,80
3000,85
8000,78
";
        let pts = parse_fr_table(text).unwrap();
        assert_eq!(pts.len(), 8);
        assert!((pts[0].0 - 20.0).abs() < 1e-9);
        assert!((pts[0].1 - 82.0).abs() < 1e-9, "mean of 80,82,84 = 82");
        assert!(!pts.iter().any(|(f, _)| *f > 9000.0));
    }

    #[test]
    fn fit_rejects_non_finite_frequency_range() {
        let mut csv = String::from("frequency,raw\n");
        for (i, f) in [20.0, 40.0, 80.0, 200.0, 500.0, 1000.0, 3000.0, 8000.0]
            .into_iter()
            .enumerate()
        {
            csv.push_str(&format!("{f},{}\n", i as f64));
        }
        let base_req = |fit_min_hz, fit_max_hz| EqFitRequest {
            measured_csv: csv.clone(),
            measured_label: None,
            target_preset: "flat".into(),
            target_csv: None,
            target_label: None,
            max_bands: 4,
            gain_min: -12.0,
            gain_max: 12.0,
            q_max: 10.0,
            allow_shelves: true,
            fit_min_hz,
            fit_max_hz,
            sample_rate: 48_000.0,
            shelf_slope: false,
        };
        let err = fit_peq_from_fr(&base_req(Some(f32::NAN), Some(10_000.0))).unwrap_err();
        assert!(err.contains("fitMinHz"), "{err}");
        let err = fit_peq_from_fr(&base_req(Some(20.0), Some(f32::INFINITY))).unwrap_err();
        assert!(err.contains("fitMaxHz"), "{err}");
    }
}
