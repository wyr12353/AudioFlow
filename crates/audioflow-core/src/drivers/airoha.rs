use std::collections::HashMap;
use std::sync::Mutex;
#[cfg(windows)]
use std::thread;
#[cfg(windows)]
use std::time::{Duration, Instant};

use crate::drivers::{DacDriver, HidDeviceInfo};
use crate::model::{default_peq_band, DriverCapabilities, FilterType, HardwareState, PeqBand};
use crate::state::lock_unpoison;

// Audeze Maxwell / Airoha RACE USB HID driver (docs/IMPLEMENTATION_HANDOVER.md §2.4 & §4.2).
// Uses 62-byte HID reports: OUT Report ID = 0x06, IN Report ID = 0x07.
// Encapsulates standard Airoha RACE PEQ frames (`05 5A ...` / `05 5B BD ...`).

const AUDEZE_VID: u16 = 0x3329;
const HARMAN_AKG_VID: u16 = 0x0ECB;
const AKG_N9_PID: u16 = 0x20D9;

pub const REPORT_ID_OUT: u8 = 0x06;
pub const REPORT_ID_IN: u8 = 0x07;
pub const HID_REPORT_SIZE: usize = 62;
const HID_CHUNK_PAYLOAD: usize = HID_REPORT_SIZE - 1; // 61 bytes after Report ID

pub const NUM_BANDS: usize = 10;
pub const AIROHA_BAND_FREQS: [f32; NUM_BANDS] = [
    32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];
pub const RESPONSE_HEADER: [u8; 3] = [0x05, 0x5B, 0xBD];
pub const READ_RESPONSE_LENGTH: usize = 193;
pub const SAMPLE_RATE_SECTIONS: [(u8, u32); 4] = [
    (0x01, 44_100),
    (0x02, 48_000),
    (0x05, 88_200),
    (0x06, 96_000),
];
const WRITE_HEADER_4F: [u8; 11] = [0x05, 0x5A, 0x4F, 0x03, 0x03, 0x0E, 0x00, 0x04, 0, 0, 0];
const WRITE_HEADER_50: [u8; 12] = [
    0x05, 0x5A, 0x50, 0x03, 0x01, 0x0A, 0x2C, 0xE4, 0x04, 0, 0, 0,
];
const WRITE_SECTION_PAYLOAD_LEN: usize = 206;
const WRITE_SECTION_LEN: usize = 210;
const GAIN_HEADROOM: f64 = 1.19;
const FIRST_NUMERATOR_SCALE: f64 = 1.0 / GAIN_HEADROOM;
const FIXED_POINT_LIMIT: i64 = 1 << 23;

/// Valid Airoha EQ index range (0..=104): 0..=100 are built-in presets, 101..=104 carry custom PEQ payload (§4.2).
#[allow(dead_code)]
pub const MAX_EQ_INDEX: u8 = 104;
#[allow(dead_code)]
pub const FIRST_CUSTOM_EQ_INDEX: u8 = 101;

#[allow(dead_code)]
pub fn is_valid_eq_index(eq_index: u8) -> bool {
    eq_index <= MAX_EQ_INDEX
}

#[allow(dead_code)]
pub fn eq_index_requires_payload(eq_index: u8) -> bool {
    (FIRST_CUSTOM_EQ_INDEX..=MAX_EQ_INDEX).contains(&eq_index)
}

pub struct AirohaHidDriver {
    active_slots: Mutex<HashMap<String, u8>>,
    last_bands: Mutex<HashMap<String, Vec<PeqBand>>>,
}

impl AirohaHidDriver {
    pub fn new() -> Self {
        Self {
            active_slots: Mutex::new(HashMap::new()),
            last_bands: Mutex::new(HashMap::new()),
        }
    }

    #[cfg(windows)]
    fn send_race_over_hid(
        ch: &crate::drivers::win_hid::HidChannel,
        race_frame: &[u8],
    ) -> Result<(), String> {
        let reports = wrap_race_to_hid_reports(race_frame);
        let len = ch.output_len.max(HID_REPORT_SIZE);
        for rep in &reports {
            if len == HID_REPORT_SIZE {
                ch.write_report(rep, 800)?;
            } else {
                let mut padded = vec![0u8; len];
                padded[..HID_REPORT_SIZE].copy_from_slice(rep);
                ch.write_report(&padded, 800)?;
            }
            if reports.len() > 1 {
                thread::sleep(Duration::from_millis(8));
            }
        }
        Ok(())
    }

    #[cfg(windows)]
    fn read_peq_over_hid(
        ch: &crate::drivers::win_hid::HidChannel,
        timeout_ms: u64,
    ) -> Result<ParsedAirohaPeq, String> {
        let mut stream = Vec::with_capacity(256);
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(25, 250) as u32;
            let Ok(rx) = ch.read_input_vec(rem) else {
                continue;
            };
            if rx.len() < 2 {
                continue;
            }
            let payload = if rx[0] == REPORT_ID_IN {
                &rx[1..]
            } else {
                &rx[..]
            };
            stream.extend_from_slice(payload);

            if let Some(pos) = find_subslice(&stream, &RESPONSE_HEADER) {
                if pos > 0 {
                    stream.drain(..pos);
                }
                if stream.len() >= READ_RESPONSE_LENGTH {
                    if let Some(parsed) = parse_race_peq_response(&stream[..READ_RESPONSE_LENGTH]) {
                        return Ok(parsed);
                    }
                    stream.remove(0);
                }
            } else if stream.len() > 512 {
                let keep = stream.len().saturating_sub(4);
                stream.drain(..keep);
            }
        }
        Err("Timed out waiting for Airoha RACE PEQ response (05 5B BD)".to_string())
    }
}

impl DacDriver for AirohaHidDriver {
    fn id(&self) -> &'static str {
        "airoha_hid"
    }

    fn display_name(&self) -> &'static str {
        "Audeze Maxwell (Airoha HID)"
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if matches!(hid.usage_page, 0x0001 | 0x000C) {
            return None;
        }
        let prod_lc = hid.product.as_deref().unwrap_or("").to_ascii_lowercase();
        let is_audeze = hid.vid == AUDEZE_VID || prod_lc.contains("maxwell");
        let is_akg_n9 = hid.vid == HARMAN_AKG_VID && hid.pid == AKG_N9_PID;
        if !is_audeze && !is_akg_n9 {
            return None;
        }
        let has_race_reports = (hid.output_report_ids.is_empty()
            || hid.output_report_ids.contains(&REPORT_ID_OUT))
            && (hid.input_report_ids.is_empty() || hid.input_report_ids.contains(&REPORT_ID_IN));
        if !has_race_reports {
            return None;
        }
        if hid.output_report_len > 0 && hid.output_report_len < HID_REPORT_SIZE as u16 {
            return None;
        }

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: if is_akg_n9 {
                "AKG N9 (Airoha HID)".to_string()
            } else {
                self.display_name().to_string()
            },
            scheme_label: Some("Airoha RACE HID (10B PEQ)".to_string()),
            peq_bands: NUM_BANDS as u8,
            peq_gain_min: -12.0,
            peq_gain_max: 12.0,
            peq_q_max: Some(10.0),
            // Conservative: AirohaPeqLibrary.dll::generate_cofe only implements Type 0 (PK) and XPF;
            // LSQ/HSQ return -2 and have no official DLL evidence.
            filter_types: vec![FilterType::PK],
            supports_ram_preview: false,
            has_peq_toggle: false,
            has_global_gain: false,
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
            peq_slots: (0..4)
                .map(|i| crate::model::ExtraControlOption {
                    value: i,
                    label: format!("Custom {}", i + 1),
                })
                .collect(),
            extra_controls: Vec::new(),
            is_software_eq: false,
            write_only: false,
            instant_commit: false,
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let slot = lock_unpoison(&self.active_slots)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or(0)
            .min(3);
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        let req = build_race_read_preset(slot);
        Self::send_race_over_hid(&ch, &req)?;
        let parsed = Self::read_peq_over_hid(&ch, 2000)?;
        Ok(HardwareState {
            firmware_version: None,
            peq_slot: slot,
            peq_enabled: parsed.eq_enabled,
            global_gain_db: 0.0,
            bands: parsed.bands,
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
        })
    }

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("Airoha HID requires Windows".to_string())
    }

    #[cfg(windows)]
    fn apply_peq_ram(
        &self,
        path: &str,
        slot: u8,
        _global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        let preset = slot.min(3);
        lock_unpoison(&self.active_slots).insert(path.to_ascii_lowercase(), preset);
        let frame = build_race_write_peq_full(preset, bands);
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::send_race_over_hid(&ch, &frame)?;
        lock_unpoison(&self.last_bands).insert(path.to_ascii_lowercase(), bands.to_vec());
        Ok(())
    }

    #[cfg(not(windows))]
    fn apply_peq_ram(
        &self,
        _path: &str,
        _slot: u8,
        _global_gain_db: f32,
        _bands: &[PeqBand],
    ) -> Result<(), String> {
        Err("Airoha HID requires Windows".to_string())
    }

    fn commit_peq_flash(&self, path: &str, slot: u8, _enabled: bool) -> Result<(), String> {
        let bands = lock_unpoison(&self.last_bands)
            .get(&path.to_ascii_lowercase())
            .cloned()
            .ok_or_else(|| "Airoha PEQ write must be applied before saving".to_string())?;
        let frame = build_race_write_peq_save(slot, &bands);
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            Self::send_race_over_hid(&ch, &frame)
        }
        #[cfg(not(windows))]
        {
            Err("Airoha HID requires Windows".to_string())
        }
    }

    fn select_peq_slot(&self, path: &str, slot: u8) -> Result<(), String> {
        lock_unpoison(&self.active_slots).insert(path.to_ascii_lowercase(), slot.min(3));
        Ok(())
    }

    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct ParsedAirohaPeq {
    pub eq_enabled: bool,
    pub bands: Vec<PeqBand>,
}

/// RACE read preset command: `05 5A 06 00 00 0A <preset 0-3> EF E8 03` (§2.4).
pub fn build_race_read_preset(preset: u8) -> [u8; 10] {
    [
        0x05,
        0x5A,
        0x06,
        0x00,
        0x00,
        0x0A,
        preset.min(3),
        0xEF,
        0xE8,
        0x03,
    ]
}

fn push_u16_le(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_fixed_u32(out: &mut Vec<u8>, raw: u32) {
    push_u16_le(out, (raw >> 16) as u16);
    push_u16_le(out, raw as u16);
}

fn quantize_coefficient(value: f64, coefficient_index: usize) -> u32 {
    let scale = if matches!(coefficient_index, 1 | 3) {
        (1u32 << 22) as f64
    } else {
        (1u32 << 23) as f64
    };
    let quantized = (value * scale + 0.5)
        .floor()
        .clamp(-(FIXED_POINT_LIMIT as f64), (FIXED_POINT_LIMIT - 1) as f64)
        as i64;
    (quantized as i32 as u32) << 8
}

fn quantize_tail_gain(value: f64) -> u32 {
    let quantized = (value * ((1u32 << 18) as f64) + 0.5)
        .floor()
        .clamp(-(FIXED_POINT_LIMIT as f64), (FIXED_POINT_LIMIT - 1) as f64)
        as i64;
    (quantized as i32 as u32) << 8
}

#[derive(Clone, Copy)]
struct NormalizedBiquad {
    coefficients: [f64; 5],
    compensation: f64,
}

fn normalize_biquad([b0, b1, b2, a0, a1, a2]: [f64; 6]) -> NormalizedBiquad {
    let inv_b0 = 1.0 / b0;
    let inv_a0 = 1.0 / a0;
    NormalizedBiquad {
        coefficients: [1.0, b1 * inv_b0, b2 * inv_b0, a1 * inv_a0, a2 * inv_a0],
        compensation: b0 * inv_a0,
    }
}

fn design_band(band: &PeqBand, fs: f64) -> NormalizedBiquad {
    const MIN_FREQ: f64 = 20.0;
    const MAX_FREQ: f64 = 20_000.0;
    const MIN_Q: f64 = 0.1;
    const MAX_Q: f64 = 10.0;
    let freq = if band.freq.is_finite() {
        f64::from(band.freq.clamp(MIN_FREQ as f32, MAX_FREQ as f32))
    } else {
        1_000.0
    };
    let gain = if band.enabled && band.gain.is_finite() {
        f64::from(band.gain.clamp(-12.0, 12.0))
    } else {
        0.0
    };
    let q = if band.q.is_finite() {
        f64::from(band.q.clamp(MIN_Q as f32, MAX_Q as f32))
    } else {
        1.0
    };
    // Conservative PK-only design matching AirohaPeqLibrary.dll::generate_cofe type 0
    // (DLL returns -2 for LSQ/HSQ; fold any non-PK band to PK rather than emitting unverified shelf biquads).
    let omega = 2.0 * std::f64::consts::PI * freq / fs;
    let cos_omega = omega.cos();
    let sin_omega = omega.sin();
    let a = 10.0_f64.powf(gain / 20.0).sqrt();
    let alpha = sin_omega / (2.0 * q);
    let raw = [
        1.0 + alpha * a,
        -2.0 * cos_omega,
        1.0 - alpha * a,
        1.0 + alpha / a,
        -2.0 * cos_omega,
        1.0 - alpha / a,
    ];
    normalize_biquad(raw)
}

fn build_section_payload(sorted_bands: &[PeqBand], fs: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(WRITE_SECTION_PAYLOAD_LEN);
    push_u16_le(&mut out, sorted_bands.len() as u16);
    let mut compensation = 1.0_f64;
    for (index, band) in sorted_bands.iter().enumerate() {
        let mut designed = design_band(band, f64::from(fs));
        compensation *= designed.compensation;
        if index == 0 {
            designed.coefficients[0] *= FIRST_NUMERATOR_SCALE;
            designed.coefficients[1] *= FIRST_NUMERATOR_SCALE;
            designed.coefficients[2] *= FIRST_NUMERATOR_SCALE;
        }
        for (coefficient_index, value) in designed.coefficients.iter().enumerate() {
            push_fixed_u32(&mut out, quantize_coefficient(*value, coefficient_index));
        }
    }
    push_fixed_u32(&mut out, quantize_tail_gain(GAIN_HEADROOM * compensation));
    out
}

fn normalize_bands(bands: &[PeqBand]) -> Vec<PeqBand> {
    let mut normalized = Vec::with_capacity(NUM_BANDS);
    for (i, &fallback) in AIROHA_BAND_FREQS.iter().enumerate() {
        if let Some(b) = bands.get(i) {
            normalized.push(b.clone());
        } else {
            normalized.push(default_peq_band(i as u8, fallback));
        }
    }
    let eff_gain = |b: &PeqBand| if b.enabled { b.gain } else { 0.0 };
    normalized.sort_by(|left, right| {
        eff_gain(right)
            .partial_cmp(&eff_gain(left))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(
                left.freq
                    .partial_cmp(&right.freq)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
            .then(left.index.cmp(&right.index))
    });
    normalized
}

pub fn build_race_write_peq_sections_with_order(bands: &[PeqBand], order: &[(u8, u32)]) -> Vec<u8> {
    let sorted_bands = normalize_bands(bands);
    let mut out = Vec::with_capacity(order.len() * WRITE_SECTION_LEN);
    for &(sample_rate_id, sample_rate) in order {
        out.push(sample_rate_id);
        out.extend_from_slice(&[0x00, 0x67, 0x00]);
        out.extend_from_slice(&build_section_payload(&sorted_bands, sample_rate));
    }
    out
}

pub fn build_race_write_peq_sections(bands: &[PeqBand]) -> Vec<u8> {
    build_race_write_peq_sections_with_order(bands, &SAMPLE_RATE_SECTIONS)
}

/// Reconstructed RACE USB PEQ `05 5A 4F` frame from Audeze App captures.
/// Note: exact `0x4F` vs `0x50` RAM/save semantics and slot-index encoding remain pending hardware verification.
pub fn build_race_write_peq_full(_preset: u8, bands: &[PeqBand]) -> Vec<u8> {
    let sections = build_race_write_peq_sections(bands);
    let mut frame = Vec::with_capacity(WRITE_HEADER_4F.len() + sections.len());
    frame.extend_from_slice(&WRITE_HEADER_4F);
    frame.extend_from_slice(&sections);
    frame
}

/// Reconstructed RACE USB PEQ `05 5A 50` frame from Audeze App captures.
/// Note: exact `0x4F` vs `0x50` RAM/save semantics and slot-index encoding remain pending hardware verification.
pub fn build_race_write_peq_save(_preset: u8, bands: &[PeqBand]) -> Vec<u8> {
    let sections = build_race_write_peq_sections(bands);
    let mut frame = Vec::with_capacity(WRITE_HEADER_50.len() + sections.len());
    frame.extend_from_slice(&WRITE_HEADER_50);
    frame.extend_from_slice(&sections);
    frame
}

/// Parses the 193-byte `05 5B BD` RACE PEQ read response (§2.4).
pub fn parse_race_peq_response(data: &[u8]) -> Option<ParsedAirohaPeq> {
    if data.len() < READ_RESPONSE_LENGTH || data[0..3] != RESPONSE_HEADER {
        return None;
    }
    let num_bands = (data[5] as usize).min(NUM_BANDS);
    let eq_enabled = data[8] == 1;
    let mut bands = Vec::with_capacity(NUM_BANDS);

    for (i, &fallback) in AIROHA_BAND_FREQS.iter().enumerate() {
        let off = 13 + i * 18;
        if i >= num_bands || off + 18 > data.len() {
            bands.push(default_peq_band(i as u8, fallback));
            continue;
        }
        let ftype = match data[off + 1] {
            3 => FilterType::LSQ,
            4 => FilterType::HSQ,
            _ => FilterType::PK,
        };
        let freq_raw =
            u32::from_le_bytes([data[off + 2], data[off + 3], data[off + 4], data[off + 5]]);
        let gain_raw =
            i32::from_le_bytes([data[off + 6], data[off + 7], data[off + 8], data[off + 9]]);
        let q_raw = u32::from_le_bytes([
            data[off + 14],
            data[off + 15],
            data[off + 16],
            data[off + 17],
        ]);

        let freq = if freq_raw > 0 {
            ((freq_raw as f32) / 100.0).clamp(20.0, 20_000.0)
        } else {
            fallback
        };
        let gain = (((gain_raw as f32) / 100.0) * 100.0).round() / 100.0;
        let q = if q_raw > 0 {
            (((q_raw as f32) / 100.0) * 100.0).round() / 100.0
        } else {
            1.0
        };
        bands.push(PeqBand {
            index: i as u8,
            enabled: gain.abs() > 0.001,
            filter_type: ftype,
            freq,
            gain: gain.clamp(-12.0, 12.0),
            q: q.clamp(0.1, 10.0),
        });
    }

    Some(ParsedAirohaPeq { eq_enabled, bands })
}

/// Wraps an arbitrary-length RACE frame into 62-byte HID OUT reports (Report ID `0x06`).
pub fn wrap_race_to_hid_reports(race_frame: &[u8]) -> Vec<[u8; HID_REPORT_SIZE]> {
    let mut out = Vec::new();
    for chunk in race_frame.chunks(HID_CHUNK_PAYLOAD) {
        let mut rep = [0u8; HID_REPORT_SIZE];
        rep[0] = REPORT_ID_OUT;
        rep[1..1 + chunk.len()].copy_from_slice(chunk);
        out.push(rep);
    }
    if out.is_empty() {
        let mut rep = [0u8; HID_REPORT_SIZE];
        rep[0] = REPORT_ID_OUT;
        out.push(rep);
    }
    out
}

#[cfg(windows)]
fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fnv1a64(data: &[u8]) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for byte in data {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash
    }

    #[test]
    fn race_hid_framing_and_peq_roundtrip() {
        let req = build_race_read_preset(2);
        assert_eq!(
            req,
            [0x05, 0x5A, 0x06, 0x00, 0x00, 0x0A, 2, 0xEF, 0xE8, 0x03]
        );
        let reps = wrap_race_to_hid_reports(&req);
        assert_eq!(reps.len(), 1);
        assert_eq!(reps[0].len(), 62);
        assert_eq!(reps[0][0], REPORT_ID_OUT);
        assert_eq!(&reps[0][1..11], &req);

        // Synthesize a 193-byte 05 5B BD response
        let mut rsp = vec![0u8; READ_RESPONSE_LENGTH];
        rsp[0..3].copy_from_slice(&RESPONSE_HEADER);
        rsp[5] = 10;
        rsp[8] = 1;
        let off = 13;
        rsp[off] = 0x01;
        rsp[off + 1] = 3; // LSQ
        rsp[off + 2..off + 6].copy_from_slice(&(10500u32).to_le_bytes()); // 105 Hz
        rsp[off + 6..off + 10].copy_from_slice(&(-350i32).to_le_bytes()); // -3.50 dB
        rsp[off + 14..off + 18].copy_from_slice(&(71u32).to_le_bytes()); // Q 0.71
        let parsed = parse_race_peq_response(&rsp).expect("parsed 193B response");
        assert!(parsed.eq_enabled);
        assert_eq!(parsed.bands.len(), 10);
        assert_eq!(parsed.bands[0].filter_type, FilterType::LSQ);
        assert!((parsed.bands[0].freq - 105.0).abs() < 0.01);
        assert!((parsed.bands[0].gain + 3.5).abs() < 0.01);
        assert!((parsed.bands[0].q - 0.71).abs() < 0.01);

        // Verified 4-section USB write wraps into multiple 62-byte HID OUT=0x06 reports
        let write_frame = build_race_write_peq_full(1, &parsed.bands);
        let write_reps = wrap_race_to_hid_reports(&write_frame);
        assert_eq!(write_frame.len(), 851);
        assert_eq!(write_reps.len(), 14);
        assert!(write_reps
            .iter()
            .all(|r| r[0] == REPORT_ID_OUT && r.len() == 62));

        // EQ index boundary check (0..=104, 101..=104 custom payload)
        assert!(is_valid_eq_index(0));
        assert!(is_valid_eq_index(104));
        assert!(!is_valid_eq_index(105));
        assert!(!eq_index_requires_payload(100));
        assert!(eq_index_requires_payload(101));
        assert!(eq_index_requires_payload(104));
    }

    #[test]
    fn airoha_usb_write_model_reproduces_captured_custom_frame() {
        let gains = [0.0_f32, -3.0, 3.0, -2.0, 4.0, -3.0, 5.0, -3.0, 5.0, -4.0];
        let bands: Vec<PeqBand> = AIROHA_BAND_FREQS
            .iter()
            .enumerate()
            .map(|(index, &freq)| PeqBand {
                index: index as u8,
                enabled: true,
                filter_type: FilterType::PK,
                freq,
                gain: gains[index],
                q: 2.0,
            })
            .collect();
        let order = [
            (0x06, 96_000),
            (0x02, 48_000),
            (0x05, 88_200),
            (0x01, 44_100),
        ];
        let sections = build_race_write_peq_sections_with_order(&bands, &order);
        assert_eq!(sections.len(), 4 * WRITE_SECTION_LEN);

        let mut frame = Vec::new();
        frame.extend_from_slice(&WRITE_HEADER_4F);
        frame.extend_from_slice(&sections);
        assert_eq!(frame.len(), 851);
        assert_eq!(fnv1a64(&frame), 0x0d9a_5381_592f_8206);
        assert_eq!(frame[11], 0x06);
        assert_eq!(&frame[12..15], &[0x00, 0x67, 0x00]);
        assert_eq!(&frame[15..21], &[0x0A, 0x00, 0x90, 0x6B, 0x00, 0x22]);
        assert_eq!(
            &frame[21..29],
            &[0xCD, 0x99, 0x00, 0xE2, 0x97, 0x62, 0x00, 0x9B]
        );
        assert_eq!(&frame[217..221], &[0xA7, 0x04, 0x00, 0x0C]);
        assert_eq!(frame[221], 0x02);

        let mut save = Vec::new();
        save.extend_from_slice(&WRITE_HEADER_50);
        save.extend_from_slice(&sections);
        assert_eq!(save.len(), 852);
        assert_eq!(fnv1a64(&save), 0x2f21_fd76_bab1_ab4d);
        assert_eq!(&save[12..], &frame[11..]);
        let canonical_full = build_race_write_peq_full(0, &bands);
        let canonical_save = build_race_write_peq_save(0, &bands);
        assert_eq!(canonical_save.len(), 852);
        assert_eq!(&canonical_save[12..], &canonical_full[11..]);
    }

    #[test]
    fn airoha_boundary_and_negative_checks() {
        // 1. Probe conservatively exposes PK-only and Q max 10.0
        let drv = AirohaHidDriver::new();
        let hid = HidDeviceInfo {
            path: "hid://audeze-maxwell".into(),
            transport: crate::drivers::TransportKind::Hid,
            vid: AUDEZE_VID,
            pid: 0x4B18,
            version: 0,
            manufacturer: Some("Audeze".into()),
            product: Some("Audeze Maxwell".into()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0xFF00,
            usage: 1,
            input_report_len: 62,
            output_report_len: 62,
            feature_report_len: 0,
            input_report_ids: vec![REPORT_ID_IN],
            output_report_ids: vec![REPORT_ID_OUT],
        };
        let caps = drv.probe(&hid).expect("Audeze Maxwell should probe");
        assert_eq!(caps.filter_types, vec![FilterType::PK]);
        assert_eq!(caps.peq_q_max, Some(10.0));
        assert!(!caps.instant_commit);

        // 2. Truncated or wrong-header 05 5B BD readback responses must be rejected
        assert!(parse_race_peq_response(&[]).is_none());
        assert!(parse_race_peq_response(&[0u8; READ_RESPONSE_LENGTH - 1]).is_none());
        let mut bad_hdr = vec![0u8; READ_RESPONSE_LENGTH];
        bad_hdr[0..3].copy_from_slice(&[0x05, 0x5B, 0xBC]);
        assert!(parse_race_peq_response(&bad_hdr).is_none());

        // 3. Disabled high-gain band must NOT steal index 0 (FIRST_NUMERATOR_SCALE) from active bands
        let bands_with_disabled = vec![
            PeqBand {
                index: 0,
                enabled: false,
                filter_type: FilterType::PK,
                freq: 100.0,
                gain: 12.0,
                q: 2.0,
            },
            PeqBand {
                index: 1,
                enabled: true,
                filter_type: FilterType::PK,
                freq: 1000.0,
                gain: 4.0,
                q: 1.5,
            },
        ];
        let norm = normalize_bands(&bands_with_disabled);
        assert_eq!(norm.len(), NUM_BANDS);
        assert_eq!(norm[0].index, 1, "active +4 dB band must sort ahead of disabled +12 dB band");

        // 4. All-disabled / flat bands produce valid 206B section with tail = quantize_tail_gain(1.19)
        let flat: Vec<PeqBand> = AIROHA_BAND_FREQS
            .iter()
            .enumerate()
            .map(|(i, &f)| PeqBand {
                index: i as u8,
                enabled: false,
                filter_type: FilterType::PK,
                freq: f,
                gain: 8.0,
                q: 1.0,
            })
            .collect();
        let flat_sec = build_section_payload(&normalize_bands(&flat), 48_000);
        assert_eq!(flat_sec.len(), WRITE_SECTION_PAYLOAD_LEN);
        let mut expected_tail = Vec::new();
        push_fixed_u32(&mut expected_tail, quantize_tail_gain(GAIN_HEADROOM));
        assert_eq!(&flat_sec[flat_sec.len() - 4..], expected_tail.as_slice());

        // 5. Extreme gain/Q and NaN/Inf inputs never panic and keep exact 851B/852B lengths
        for gain in [-12.0_f32, 0.0, 12.0, f32::NAN, f32::INFINITY] {
            for q in [0.1_f32, 10.0, f32::NAN, -5.0] {
                let b = vec![PeqBand {
                    index: 0,
                    enabled: true,
                    filter_type: FilterType::LSQ,
                    freq: if gain.is_nan() { f32::NAN } else { 60.0 },
                    gain,
                    q,
                }];
                assert_eq!(build_race_write_peq_full(0, &b).len(), 851);
                assert_eq!(build_race_write_peq_save(0, &b).len(), 852);
            }
        }
    }
}
