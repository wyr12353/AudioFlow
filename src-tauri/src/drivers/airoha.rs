use std::collections::HashMap;
use std::sync::Mutex;
#[cfg(windows)]
use std::thread;
#[cfg(windows)]
use std::time::{Duration, Instant};

use crate::drivers::{DacDriver, HidDeviceInfo};
use crate::model::{
    default_band_freq, default_peq_band, DriverCapabilities, FilterType, HardwareState, PeqBand,
};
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
pub const RESPONSE_HEADER: [u8; 3] = [0x05, 0x5B, 0xBD];
pub const READ_RESPONSE_LENGTH: usize = 193;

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
}

impl AirohaHidDriver {
    pub fn new() -> Self {
        Self {
            active_slots: Mutex::new(HashMap::new()),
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
            let payload = if rx[0] == REPORT_ID_IN { &rx[1..] } else { &rx[..] };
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
            peq_q_max: None,
            filter_types: vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ],
            supports_ram_preview: false,
            has_peq_toggle: false,
            has_global_gain: false,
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
            instant_commit: true,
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
        Self::send_race_over_hid(&ch, &frame)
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

    fn commit_peq_flash(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Ok(())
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
    [0x05, 0x5A, 0x06, 0x00, 0x00, 0x0A, preset.min(3), 0xEF, 0xE8, 0x03]
}

/// RACE full 10-band × 6-sample-rate PEQ write command (`05 5A 4F ...`) matching `airohaUsbSerialHandler.js`.
pub fn build_race_write_peq_full(preset: u8, bands: &[PeqBand]) -> Vec<u8> {
    let mut normalized = Vec::with_capacity(NUM_BANDS);
    for i in 0..NUM_BANDS {
        if let Some(b) = bands.get(i) {
            normalized.push(b.clone());
        } else {
            normalized.push(default_peq_band(i as u8, default_band_freq(i, NUM_BANDS)));
        }
    }

    let mut cmd = Vec::with_capacity(1200);
    cmd.extend_from_slice(&[0x05, 0x5A, 0x4F, 0x00, 0x00, 0x03, 0x0E, 0x00]);
    cmd.extend_from_slice(&(preset.min(3) as u32).to_le_bytes());
    cmd.push(0x06); // 6 sample-rate sections

    const SAMPLE_RATES: [u32; 6] = [44100, 48000, 88200, 96000, 44100, 48000];
    for sr in SAMPLE_RATES {
        cmd.extend_from_slice(&[0x00, 0x67, 0x00, 0x0A, 0x00]);
        cmd.extend_from_slice(&sr.to_le_bytes());
        for b in &normalized {
            let ftype = match b.filter_type {
                FilterType::LSQ => 3u8,
                FilterType::HSQ => 4u8,
                _ => 2u8,
            };
            let freq_x100 = (b.freq.clamp(20.0, 20_000.0) * 100.0).round() as u32;
            let gain_x100 = if b.enabled {
                (b.gain.clamp(-12.0, 12.0) * 100.0).round() as i32
            } else {
                0
            };
            let q_x100 = (b.q.clamp(0.1, 16.0) * 100.0).round() as u32;

            cmd.extend_from_slice(&[0x01, ftype]);
            cmd.extend_from_slice(&freq_x100.to_le_bytes());
            cmd.extend_from_slice(&gain_x100.to_le_bytes());
            cmd.extend_from_slice(&q_x100.to_le_bytes());
            cmd.extend_from_slice(&[0xC8, 0x00, 0x00, 0x00]);
        }
    }

    let payload_len = (cmd.len() - 3) as u16;
    cmd[3..5].copy_from_slice(&payload_len.to_le_bytes());
    cmd
}

/// Parses the 193-byte `05 5B BD` RACE PEQ read response (§2.4).
pub fn parse_race_peq_response(data: &[u8]) -> Option<ParsedAirohaPeq> {
    if data.len() < READ_RESPONSE_LENGTH || data[0..3] != RESPONSE_HEADER {
        return None;
    }
    let num_bands = (data[5] as usize).min(NUM_BANDS);
    let eq_enabled = data[8] == 1;
    let mut bands = Vec::with_capacity(NUM_BANDS);

    for i in 0..NUM_BANDS {
        let fallback = default_band_freq(i, NUM_BANDS);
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
        let freq_raw = u32::from_le_bytes([data[off + 2], data[off + 3], data[off + 4], data[off + 5]]);
        let gain_raw = i32::from_le_bytes([data[off + 6], data[off + 7], data[off + 8], data[off + 9]]);
        let q_raw = u32::from_le_bytes([data[off + 14], data[off + 15], data[off + 16], data[off + 17]]);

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
            q: q.clamp(0.1, 16.0),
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

    #[test]
    fn race_hid_framing_and_peq_roundtrip() {
        let req = build_race_read_preset(2);
        assert_eq!(req, [0x05, 0x5A, 0x06, 0x00, 0x00, 0x0A, 2, 0xEF, 0xE8, 0x03]);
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

        // Full 6-sample-rate write wraps into multiple 62-byte HID OUT=0x06 reports
        let write_frame = build_race_write_peq_full(1, &parsed.bands);
        let write_reps = wrap_race_to_hid_reports(&write_frame);
        assert!(write_reps.len() > 15);
        assert!(write_reps.iter().all(|r| r[0] == REPORT_ID_OUT && r.len() == 62));

        // EQ index boundary check (0..=104, 101..=104 custom payload)
        assert!(is_valid_eq_index(0));
        assert!(is_valid_eq_index(104));
        assert!(!is_valid_eq_index(105));
        assert!(!eq_index_requires_payload(100));
        assert!(eq_index_requires_payload(101));
        assert!(eq_index_requires_payload(104));
    }
}
