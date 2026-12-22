use std::collections::HashMap;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use crate::drivers::{
    compensate_q_rbj_write, compensate_shelf_freq_write, decompensate_q_rbj_read,
    decompensate_shelf_freq_read, DacDriver, HidDeviceInfo,
};
use crate::model::{
    default_peq_band, DriverCapabilities, ExtraControlOption, FilterType, HardwareState, PeqBand,
};
use crate::state::lock_unpoison;

/// Fosi Audio USB HID driver (e.g. Fosi Audio DS3).
/// Protocol uses 63-byte payloads with 0x77 header on Report ID 0x01 via HID Feature Reports + Output Reports.
const FOSI_VID: u16 = 0x152A;
const FOSI_PID_UAC1: u16 = 0x80D5;
const FOSI_PID_TOPPING_SHARED: u16 = 0x8750;
const FOSI_PID_JDS_ELEMENT_IV: u16 = 0x88FA;
const REPORT_ID: u8 = 0x01;
const HEADER: u8 = 0x77;
const CUSTOM_SLOT_1: u8 = 7;
const CUSTOM_SLOT_MIN: u8 = 7;
const CUSTOM_SLOT_MAX: u8 = 11;
const FOSI_DEFAULT_Q: f32 = 0.71;
const FOSI_MIN_32_BAND_FW: &str = "1.4.15";

const FOSI_DEFAULT_FREQS_8: [f32; 8] = [
    32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0,
];

const FOSI_DEFAULT_FREQS_32: [f32; 32] = [
    20.0, 25.0, 31.5, 40.0, 50.0, 63.0, 80.0, 100.0, 125.0, 160.0, 200.0, 250.0, 315.0, 400.0,
    500.0, 630.0, 800.0, 1000.0, 1250.0, 1600.0, 2000.0, 2500.0, 3150.0, 4000.0, 5000.0, 6300.0,
    8000.0, 10000.0, 12500.0, 16000.0, 20000.0, 20000.0,
];

const CMD_SET_EQ_MODE: u8 = 0x8A;
const CMD_SET_EQ_PARAMS: u8 = 0x8D;
const CMD_GET_EQ_PARAMS: u8 = 0x8E;
const CMD_INIT_MODE_COUNT: u8 = 0x91;
const CMD_SAVE_EQ_MODE: u8 = 0x92;
const CMD_SET_EQ_ENABLE: u8 = 0x9D;
const CMD_GET_EQ_ENABLE: u8 = 0x9E;
const CMD_GET_SAMPLE_FORMAT: u8 = 0x9F;
const CMD_GET_FIRMWARE_VERSION: u8 = 0xA6;

const FT_BYPASS: u8 = 0;
const FT_PEAKING: u8 = 2;
const FT_LOW_SHELF: u8 = 9;
const FT_HIGH_SHELF: u8 = 10;

pub struct FosiDriver {
    slots: Mutex<HashMap<String, u8>>,
    mode_counts: Mutex<HashMap<String, (u8, u8)>>,
    band_counts: Mutex<HashMap<String, u8>>,
}

impl FosiDriver {
    pub fn new() -> Self {
        Self {
            slots: Mutex::new(HashMap::new()),
            mode_counts: Mutex::new(HashMap::new()),
            band_counts: Mutex::new(HashMap::new()),
        }
    }

    fn slot_for(&self, path: &str) -> u8 {
        lock_unpoison(&self.slots)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or(CUSTOM_SLOT_1)
    }

    fn band_count_for(&self, path: &str) -> u8 {
        lock_unpoison(&self.band_counts)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or(8)
    }
}

fn is_custom_slot(slot: u8) -> bool {
    (CUSTOM_SLOT_MIN..=CUSTOM_SLOT_MAX).contains(&slot)
}

fn is_fosi_custom_mode(mode: u8, mode_count: Option<(u8, u8)>) -> bool {
    if let Some((total, predefined)) = mode_count {
        if total > predefined {
            return mode >= predefined && mode < total;
        }
    }
    is_custom_slot(mode)
}

pub fn decode_fosi_version_byte(b: u8) -> u8 {
    let hi = (b >> 4) & 0x0F;
    let lo = b & 0x0F;
    if hi <= 9 && lo <= 9 {
        hi * 10 + lo
    } else {
        b
    }
}

pub fn parse_fosi_firmware_version(raw: &[u8]) -> Option<String> {
    let body = normalize_fosi_report(raw)?;
    if body.len() < 5 || body[1] != CMD_GET_FIRMWARE_VERSION {
        return None;
    }
    Some(format!(
        "{}.{}.{}",
        decode_fosi_version_byte(body[2]),
        decode_fosi_version_byte(body[3]),
        decode_fosi_version_byte(body[4]),
    ))
}

pub fn fosi_firmware_at_least(fw: Option<&str>, min_fw: &str) -> bool {
    let Some(fw) = fw else {
        return false;
    };
    let parse_triple = |s: &str| -> Option<(u32, u32, u32)> {
        let mut parts = s.trim().trim_start_matches(['v', 'V']).split('.');
        let major = parts.next()?.parse::<u32>().ok()?;
        let minor = parts.next().and_then(|p| p.parse::<u32>().ok()).unwrap_or(0);
        let patch = parts.next().and_then(|p| p.parse::<u32>().ok()).unwrap_or(0);
        Some((major, minor, patch))
    };
    match (parse_triple(fw), parse_triple(min_fw)) {
        (Some(cur), Some(req)) => cur >= req,
        _ => false,
    }
}

pub fn parse_fosi_mode_count(raw: &[u8]) -> Option<(u8, u8)> {
    let body = normalize_fosi_report(raw)?;
    if body.len() < 4 || body[1] != CMD_INIT_MODE_COUNT {
        return None;
    }
    Some((body[2], body[3]))
}

pub fn fosi_eq_band_count(mode: u8, mode_count: Option<(u8, u8)>, fw: Option<&str>) -> u8 {
    if is_fosi_custom_mode(mode, mode_count) && fosi_firmware_at_least(fw, FOSI_MIN_32_BAND_FW) {
        32
    } else {
        8
    }
}

fn fosi_default_band(index: u8, total_bands: u8) -> PeqBand {
    let freq = if total_bands > 8 {
        FOSI_DEFAULT_FREQS_32
            .get(index as usize)
            .copied()
            .unwrap_or(20_000.0)
    } else {
        FOSI_DEFAULT_FREQS_8
            .get(index as usize)
            .copied()
            .unwrap_or(1_000.0)
    };
    PeqBand {
        index,
        enabled: true,
        filter_type: FilterType::PK,
        freq,
        gain: 0.0,
        q: FOSI_DEFAULT_Q,
    }
}

fn fosi_cmd(cmd: u8, args: &[u8]) -> [u8; 63] {
    let mut pkt = [0u8; 63];
    pkt[0] = HEADER;
    pkt[1] = cmd;
    let n = args.len().min(61);
    pkt[2..2 + n].copy_from_slice(&args[..n]);
    pkt
}

pub fn validate_fosi_enable_ack(raw: &[u8]) -> Result<(), String> {
    if let Some(body) = normalize_fosi_report(raw) {
        if body.len() >= 5 && body[1] == CMD_SET_EQ_ENABLE && body[2] != 0 {
            return Err(format!(
                "Fosi Audio DS3 rejected EQ enable command (status={})",
                body[2]
            ));
        }
    }
    Ok(())
}

impl DacDriver for FosiDriver {
    fn id(&self) -> &'static str {
        "fosi"
    }

    fn display_name(&self) -> &'static str {
        "Fosi Audio"
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if crate::drivers::is_standard_input_hid(hid) {
            return None;
        }
        if hid.vid != FOSI_VID
            || hid.pid == FOSI_PID_JDS_ELEMENT_IV
            || hid.pid == FOSI_PID_TOPPING_SHARED
            || hid.pid == FOSI_PID_UAC1
        {
            return None;
        }
        let p = hid.product.as_deref().unwrap_or("").to_ascii_uppercase();
        if !p.contains("FOSI") && !p.contains("DS3") {
            return None;
        }
        if !hid.output_report_ids.contains(&REPORT_ID) && hid.feature_report_len < 22 {
            return None;
        }

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some("Fosi Audio HID (8B)".to_string()),
            peq_bands: 8,
            peq_gain_min: -12.0,
            peq_gain_max: 12.0,
            peq_q_max: Some(10.0),
            filter_types: vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ],
            supports_ram_preview: false,
            has_peq_toggle: true,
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
            peq_slots: (CUSTOM_SLOT_MIN..=CUSTOM_SLOT_MAX)
                .map(|slot| ExtraControlOption {
                    value: i32::from(slot),
                    label: format!("Custom {}", slot - CUSTOM_SLOT_MIN + 1),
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
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        let fs = read_fosi_sample_rate(&ch)
            .map(|rate| rate as f32)
            .unwrap_or(48_000.0);
        let firmware_version = read_fosi_firmware_version(&ch);
        let mode_count = read_fosi_mode_count(&ch);
        if let Some(mc) = mode_count {
            lock_unpoison(&self.mode_counts).insert(path.to_ascii_lowercase(), mc);
        }

        // Query EQ enable status & active preset mode (0x9E: [0x77, 0x9E, enable, mode])
        let (peq_enabled, reported_mode) = {
            let mut req = [0u8; 63];
            req[0] = HEADER;
            req[1] = CMD_GET_EQ_ENABLE;
            let _ = ch.send_output_payload(REPORT_ID, &req, 600);
            ch.get_feature_report(REPORT_ID)
                .ok()
                .and_then(|raw| {
                    let b = normalize_fosi_report(&raw)?;
                    (b.len() >= 4 && b[1] == CMD_GET_EQ_ENABLE).then_some((b[2] == 1, Some(b[3])))
                })
                .unwrap_or((true, None))
        };

        // Preserve hardware's current custom slot instead of forcing Custom 1 on connect
        let active_slot = if let Some(mode) =
            reported_mode.filter(|&m| is_fosi_custom_mode(m, mode_count))
        {
            lock_unpoison(&self.slots).insert(path.to_ascii_lowercase(), mode);
            mode
        } else {
            let slot = self.slot_for(path);
            let mut sel = [0u8; 63];
            sel[0] = HEADER;
            sel[1] = CMD_SET_EQ_MODE;
            sel[2] = slot;
            let _ = ch.set_feature_payload(REPORT_ID, &sel);
            slot
        };

        let band_count = fosi_eq_band_count(active_slot, mode_count, firmware_version.as_deref());
        lock_unpoison(&self.band_counts).insert(path.to_ascii_lowercase(), band_count);

        let mut bands = Vec::with_capacity(band_count as usize);
        let mut bands_complete = true;
        for i in 0..band_count {
            let default_band = fosi_default_band(i, band_count);
            let mut req = [0u8; 63];
            req[0] = HEADER;
            req[1] = CMD_GET_EQ_PARAMS;
            req[2] = active_slot;
            req[3] = i;
            if ch.set_feature_payload(REPORT_ID, &req).is_ok() {
                if let Ok(raw) = ch.get_feature_report(REPORT_ID) {
                    if let Some(band) = parse_fosi_band_with_fs(&raw, i, default_band.freq, fs) {
                        bands.push(band);
                        thread::sleep(Duration::from_millis(15));
                        continue;
                    }
                }
            }
            bands_complete = false;
            bands.push(default_band);
        }
        if !bands_complete {
            return Err(
                "Fosi PEQ readback was incomplete; refusing to report a flat curve".to_string(),
            );
        }

        Ok(HardwareState {
            firmware_version,
            peq_slot: active_slot,
            peq_enabled,
            global_gain_db: 0.0,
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
            dual_channel_peq: false,
            bands_right: Vec::new(),
        })
    }

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("Fosi HID requires Windows".to_string())
    }

    fn apply_peq_ram(
        &self,
        path: &str,
        slot: u8,
        _global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let mode_count = lock_unpoison(&self.mode_counts)
                .get(&path.to_ascii_lowercase())
                .copied();
            let preset = if is_fosi_custom_mode(slot, mode_count) {
                slot
            } else {
                CUSTOM_SLOT_1
            };
            let fs = read_fosi_sample_rate(&ch)
                .map(|rate| rate as f32)
                .unwrap_or(48_000.0);

            ch.set_feature_payload(REPORT_ID, &fosi_cmd(CMD_INIT_MODE_COUNT, &[]))?;
            thread::sleep(Duration::from_millis(40));

            ch.set_feature_payload(REPORT_ID, &fosi_cmd(CMD_SET_EQ_MODE, &[preset]))?;
            thread::sleep(Duration::from_millis(25));

            let max_bands = usize::from(self.band_count_for(path)).min(32);
            for (i, band) in bands.iter().take(max_bands).enumerate() {
                let pkt = encode_fosi_band_with_fs(preset, i as u8, band, fs);
                ch.set_feature_payload(REPORT_ID, &pkt)?;
                thread::sleep(Duration::from_millis(18));

                // Per-band commit uses CMD_GET_EQ_PARAMS on output report
                ch.send_output_payload(
                    REPORT_ID,
                    &fosi_cmd(CMD_GET_EQ_PARAMS, &[preset, i as u8]),
                    600,
                )?;
                thread::sleep(Duration::from_millis(18));
            }
            lock_unpoison(&self.slots).insert(path.to_ascii_lowercase(), preset);
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot, bands);
            Err("Fosi HID requires Windows".to_string())
        }
    }

    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let mode_count = lock_unpoison(&self.mode_counts)
                .get(&path.to_ascii_lowercase())
                .copied();
            let preset = if is_fosi_custom_mode(slot, mode_count) {
                slot
            } else {
                CUSTOM_SLOT_1
            };
            ch.set_feature_payload(REPORT_ID, &fosi_cmd(CMD_SAVE_EQ_MODE, &[preset]))?;
            thread::sleep(Duration::from_millis(40));
            drop(ch);
            self.set_peq_enabled(path, preset, enabled)
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot, enabled);
            Err("Fosi HID requires Windows".to_string())
        }
    }

    fn set_peq_enabled(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            ch.send_output_payload(
                REPORT_ID,
                &fosi_cmd(CMD_SET_EQ_ENABLE, &[u8::from(enabled)]),
                600,
            )?;
            thread::sleep(Duration::from_millis(25));
            if let Ok(ack) = ch.get_feature_report(REPORT_ID) {
                validate_fosi_enable_ack(&ack)?;
            }
            if enabled {
                let mode_count = lock_unpoison(&self.mode_counts)
                    .get(&path.to_ascii_lowercase())
                    .copied();
                let preset = if is_fosi_custom_mode(slot, mode_count) {
                    slot
                } else {
                    CUSTOM_SLOT_1
                };
                let _ = ch.set_feature_payload(REPORT_ID, &fosi_cmd(CMD_SET_EQ_MODE, &[preset]));
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot, enabled);
            Err("Fosi HID requires Windows".to_string())
        }
    }

    fn select_peq_slot(&self, path: &str, slot: u8) -> Result<(), String> {
        let mode_count = lock_unpoison(&self.mode_counts)
            .get(&path.to_ascii_lowercase())
            .copied();
        if !is_fosi_custom_mode(slot, mode_count) {
            return Err(format!("Unsupported Fosi Audio slot {slot}"));
        }
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            ch.set_feature_payload(REPORT_ID, &fosi_cmd(CMD_SET_EQ_MODE, &[slot]))?;
            lock_unpoison(&self.slots).insert(path.to_ascii_lowercase(), slot);
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot);
            Err("Fosi HID requires Windows".to_string())
        }
    }
}

#[cfg(windows)]
fn read_fosi_sample_rate(ch: &crate::drivers::win_hid::HidChannel) -> Option<u32> {
    let mut req = [0u8; 63];
    req[0] = HEADER;
    req[1] = CMD_GET_SAMPLE_FORMAT;
    ch.send_output_payload(REPORT_ID, &req, 600).ok()?;
    let raw = ch.get_feature_report(REPORT_ID).ok()?;
    let body = normalize_fosi_report(&raw)?;
    if body.len() < 6 || body[1] != CMD_GET_SAMPLE_FORMAT {
        return None;
    }
    let rate = u32::from_le_bytes([body[2], body[3], body[4], body[5]]);
    (8_000..=768_000).contains(&rate).then_some(rate)
}

#[cfg(windows)]
fn read_fosi_firmware_version(ch: &crate::drivers::win_hid::HidChannel) -> Option<String> {
    let mut req = [0u8; 63];
    req[0] = HEADER;
    req[1] = CMD_GET_FIRMWARE_VERSION;
    ch.send_output_payload(REPORT_ID, &req, 600).ok()?;
    let raw = ch.get_feature_report(REPORT_ID).ok()?;
    parse_fosi_firmware_version(&raw)
}

#[cfg(windows)]
fn read_fosi_mode_count(ch: &crate::drivers::win_hid::HidChannel) -> Option<(u8, u8)> {
    let mut req = [0u8; 63];
    req[0] = HEADER;
    req[1] = CMD_INIT_MODE_COUNT;
    ch.set_feature_payload(REPORT_ID, &req).ok()?;
    let raw = ch.get_feature_report(REPORT_ID).ok()?;
    parse_fosi_mode_count(&raw)
}

fn normalize_fosi_report(raw: &[u8]) -> Option<&[u8]> {
    if raw.len() >= 2 && raw[0] == REPORT_ID && raw[1] == HEADER {
        Some(&raw[1..])
    } else if raw.first() == Some(&HEADER) {
        Some(raw)
    } else {
        None
    }
}

#[cfg(test)]
pub fn encode_fosi_band(preset: u8, index: u8, band: &PeqBand) -> [u8; 63] {
    encode_fosi_band_with_fs(preset, index, band, 48_000.0)
}

fn encode_fosi_band_with_fs(preset: u8, index: u8, band: &PeqBand, fs: f32) -> [u8; 63] {
    let mut pkt = [0u8; 63];
    pkt[0] = HEADER;
    pkt[1] = CMD_SET_EQ_PARAMS;
    pkt[2] = preset;
    pkt[3] = index;
    if !band.enabled {
        pkt[4] = FT_PEAKING;
        pkt[5..9].copy_from_slice(&1000.0_f32.to_le_bytes());
        pkt[9..13].copy_from_slice(&1.0_f32.to_le_bytes());
        pkt[13..17].copy_from_slice(&0.0_f32.to_le_bytes());
        pkt[17..21].copy_from_slice(&0.0_f32.to_le_bytes());
        return pkt;
    }

    let gain = band.gain.clamp(-12.0, 12.0);
    let filter_type = match band.filter_type {
        FilterType::LSQ => FT_LOW_SHELF,
        FilterType::HSQ => FT_HIGH_SHELF,
        _ => FT_PEAKING,
    };
    let freq =
        compensate_shelf_freq_write(band.freq.clamp(20.0, 20000.0), gain, band.filter_type, fs)
            .clamp(20.0, 20000.0);
    let q = compensate_q_rbj_write(band.q, gain, band.filter_type, 0.1, 10.0);
    pkt[4] = filter_type;
    pkt[5..9].copy_from_slice(&freq.to_le_bytes());
    pkt[9..13].copy_from_slice(&q.to_le_bytes());
    pkt[13..17].copy_from_slice(&0.0_f32.to_le_bytes());
    pkt[17..21].copy_from_slice(&gain.to_le_bytes());
    pkt
}

#[cfg(test)]
pub fn parse_fosi_band(raw: &[u8], expected_idx: u8, fallback_freq: f32) -> Option<PeqBand> {
    parse_fosi_band_with_fs(raw, expected_idx, fallback_freq, 48_000.0)
}

fn parse_fosi_band_with_fs(
    raw: &[u8],
    expected_idx: u8,
    fallback_freq: f32,
    fs: f32,
) -> Option<PeqBand> {
    let body = normalize_fosi_report(raw)?;
    if body.len() < 21 || body[3] != expected_idx {
        return None;
    }
    let ftype_code = body[4];
    let freq_raw = f32::from_le_bytes([body[5], body[6], body[7], body[8]]);
    let q_stored = f32::from_le_bytes([body[9], body[10], body[11], body[12]]);
    let gain = f32::from_le_bytes([body[17], body[18], body[19], body[20]]);
    let filter_type = match ftype_code {
        FT_LOW_SHELF => FilterType::LSQ,
        FT_HIGH_SHELF => FilterType::HSQ,
        _ => FilterType::PK,
    };

    if ftype_code == FT_BYPASS
        || !freq_raw.is_finite()
        || !q_stored.is_finite()
        || !gain.is_finite()
        || freq_raw < 10.0
    {
        return Some(default_peq_band(expected_idx, fallback_freq));
    }
    let gain_clamped = gain.clamp(-12.0, 12.0);
    let freq = decompensate_shelf_freq_read(freq_raw, gain_clamped, filter_type, fs);
    let q = decompensate_q_rbj_read(q_stored.max(0.05), gain_clamped, filter_type);
    Some(PeqBand {
        index: expected_idx,
        enabled: true,
        filter_type,
        freq: freq.clamp(20.0, 20000.0),
        gain: gain_clamped,
        q: q.clamp(0.1, 10.0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fosi_float32_band_roundtrip() {
        let band = PeqBand {
            index: 3,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 1000.0,
            gain: 6.0,
            q: 1.5,
        };
        let pkt = encode_fosi_band(CUSTOM_SLOT_1, 3, &band);
        let mut raw = vec![REPORT_ID];
        raw.extend_from_slice(&pkt);
        let parsed = parse_fosi_band(&raw, 3, 1000.0).unwrap();
        assert_eq!(parsed.freq, 1000.0);
        assert!((parsed.gain - 6.0).abs() < 0.01);
        assert!((parsed.q - 1.5).abs() < 0.02);
    }

    #[test]
    fn fosi_shelf_frequency_compensation_roundtrips() {
        for (ftype, freq) in [(FilterType::LSQ, 10_000.0), (FilterType::HSQ, 8_000.0)] {
            let band = PeqBand {
                index: 1,
                enabled: true,
                filter_type: ftype,
                freq,
                gain: 12.0,
                q: 0.71,
            };
            let pkt = encode_fosi_band(CUSTOM_SLOT_1, 1, &band);
            let mut raw = vec![REPORT_ID];
            raw.extend_from_slice(&pkt);
            let parsed = parse_fosi_band(&raw, 1, 1000.0).unwrap();
            assert_eq!(parsed.filter_type, ftype);
            assert!((parsed.freq - freq).abs() < 1.0, "freq {}", parsed.freq);
            assert!((parsed.gain - 12.0).abs() < 0.01);
        }
    }

    #[test]
    fn fosi_probe_reports_upstream_q_limit_and_custom_slots() {
        let drv = FosiDriver::new();
        let hid = HidDeviceInfo {
            path: "hid://fosi-ds3".into(),
            transport: crate::drivers::TransportKind::Hid,
            vid: FOSI_VID,
            pid: 0x8751,
            version: 0,
            manufacturer: Some("Fosi Audio".into()),
            product: Some("Fosi Audio DS3".into()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0xFF00,
            usage: 1,
            input_report_len: 63,
            output_report_len: 63,
            feature_report_len: 63,
            input_report_ids: vec![REPORT_ID],
            output_report_ids: vec![REPORT_ID],
        };
        let caps = drv.probe(&hid).expect("Fosi Audio DS3 should match");
        assert_eq!(caps.peq_bands, 8);
        assert_eq!(caps.peq_q_max, Some(10.0));
        assert_eq!(caps.peq_slots.len(), 5);
        assert_eq!(caps.peq_slots[0].value, i32::from(CUSTOM_SLOT_MIN));
        assert_eq!(caps.peq_slots[4].value, i32::from(CUSTOM_SLOT_MAX));
    }

    #[test]
    fn fosi_readback_q_is_clamped_to_upstream_max() {
        let band = PeqBand {
            index: 1,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 1000.0,
            gain: 0.0,
            q: 1.0,
        };
        let mut pkt = encode_fosi_band(CUSTOM_SLOT_1, 1, &band);
        pkt[9..13].copy_from_slice(&14.1_f32.to_le_bytes());
        let mut raw = vec![REPORT_ID];
        raw.extend_from_slice(&pkt);
        let parsed = parse_fosi_band(&raw, 1, 1000.0).unwrap();
        assert!((parsed.q - 10.0).abs() < 0.001);

        pkt[9..13].copy_from_slice(&20.0_f32.to_le_bytes());
        raw.truncate(1);
        raw.extend_from_slice(&pkt);
        let parsed = parse_fosi_band(&raw, 1, 1000.0).unwrap();
        assert!(parsed.q <= 10.0);
    }

    #[test]
    fn fosi_firmware_version_mode_count_and_32_band_rules_match_apk() {
        // 0xA6 BCD nibble decoding
        assert_eq!(
            parse_fosi_firmware_version(&[REPORT_ID, HEADER, CMD_GET_FIRMWARE_VERSION, 0x01, 0x06, 0x10]).as_deref(),
            Some("1.6.10")
        );
        assert_eq!(
            parse_fosi_firmware_version(&[HEADER, CMD_GET_FIRMWARE_VERSION, 0x01, 0x04, 0x15]).as_deref(),
            Some("1.4.15")
        );
        // Non-BCD byte (>9 nibble) falls back to raw integer per official decodeVersionByte
        assert_eq!(decode_fosi_version_byte(0x0A), 0x0A);
        assert_eq!(decode_fosi_version_byte(0x10), 10);
        assert!(parse_fosi_firmware_version(&[HEADER, 0x9F, 1, 6, 10]).is_none());
        assert!(parse_fosi_firmware_version(&[HEADER, CMD_GET_FIRMWARE_VERSION, 1, 6]).is_none());

        assert!(fosi_firmware_at_least(Some("1.6.10"), "1.4.15"));
        assert!(fosi_firmware_at_least(Some("1.4.15"), "1.4.15"));
        assert!(!fosi_firmware_at_least(Some("1.4.14"), "1.4.15"));
        assert!(!fosi_firmware_at_least(Some("1.4.9"), "1.4.15"));
        assert!(!fosi_firmware_at_least(None, "1.4.15"));

        // 0x91 mode count & dynamic 8/32 band rule
        let mc = parse_fosi_mode_count(&[REPORT_ID, HEADER, CMD_INIT_MODE_COUNT, 12, 7]);
        assert_eq!(mc, Some((12, 7)));
        assert_eq!(fosi_eq_band_count(6, mc, Some("1.6.10")), 8); // factory preset -> 8
        assert_eq!(fosi_eq_band_count(7, mc, Some("1.6.10")), 32); // custom + >=1.4.15 -> 32
        assert_eq!(fosi_eq_band_count(7, mc, Some("1.4.14")), 8); // old fw -> 8
        assert_eq!(fosi_eq_band_count(7, mc, None), 8); // unknown fw -> conservative 8

        // Band 31 (0-indexed) roundtrips cleanly for 32-band mode
        let b31 = fosi_default_band(31, 32);
        assert_eq!(b31.freq, 20_000.0);
        assert!((b31.q - 0.71).abs() < 1e-4);
        let pkt = encode_fosi_band(CUSTOM_SLOT_1, 31, &b31);
        let mut raw = vec![REPORT_ID];
        raw.extend_from_slice(&pkt);
        let parsed = parse_fosi_band(&raw, 31, 20_000.0).unwrap();
        assert_eq!(parsed.index, 31);
        assert_eq!(parsed.freq, 20_000.0);

        // 0x9D status ACK validation
        assert!(validate_fosi_enable_ack(&[REPORT_ID, HEADER, CMD_SET_EQ_ENABLE, 0, 1, 7]).is_ok());
        assert!(validate_fosi_enable_ack(&[REPORT_ID, HEADER, CMD_SET_EQ_ENABLE, 1, 0, 7]).is_err());

        // PID acceptance: 0x8751 & 0x88DB accepted; 0x80D5 (UAC1), 0x8750 (Topping), 0x88FA (JDS) rejected
        let drv = FosiDriver::new();
        let mk = |pid: u16| HidDeviceInfo {
            path: format!("hid://fosi-{pid:04x}"),
            transport: crate::drivers::TransportKind::Hid,
            vid: FOSI_VID,
            pid,
            version: 0,
            manufacturer: Some("Fosi Audio".into()),
            product: Some("Fosi Audio DS3".into()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0xFF00,
            usage: 1,
            input_report_len: 63,
            output_report_len: 63,
            feature_report_len: 63,
            input_report_ids: vec![REPORT_ID],
            output_report_ids: vec![REPORT_ID],
        };
        assert!(drv.probe(&mk(0x8751)).is_some());
        assert!(drv.probe(&mk(0x88DB)).is_some());
        assert!(drv.probe(&mk(FOSI_PID_UAC1)).is_none());
        assert!(drv.probe(&mk(FOSI_PID_TOPPING_SHARED)).is_none());
        assert!(drv.probe(&mk(FOSI_PID_JDS_ELEMENT_IV)).is_none());
    }
}
