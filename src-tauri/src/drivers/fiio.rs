use std::collections::HashMap;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use crate::drivers::{
    compensate_q_rbj_write, decompensate_q_rbj_read, DacDriver, HidDeviceInfo,
};
use crate::model::{
    default_band_freq, default_peq_band, DriverCapabilities, FilterType, HardwareState, PeqBand,
};
use crate::state::lock_unpoison;

const FIIO_VIDS: &[u16] = &[0x2972, 0x0A12];

const SET_H1: u8 = 0xAA;
const SET_H2: u8 = 0x0A;
const GET_H1: u8 = 0xBB;
const GET_H2: u8 = 0x0B;
const END_BYTE: u8 = 0xEE;

const CMD_FILTER_PARAMS: u8 = 0x15;
const CMD_PRESET_SWITCH: u8 = 0x16;
const CMD_GLOBAL_GAIN: u8 = 0x17;
const CMD_FILTER_COUNT: u8 = 0x18;
const CMD_SAVE_V1: u8 = 0x19;
const CMD_SAVE_V2: u8 = 0x21;

#[derive(Debug, Clone, Copy)]
struct FiioModelSpec {
    report_id: u8,
    max_bands: u8,
    writable_slot: u8,
    disabled_slot: u8,
    save_cmd: u8,
    gain_min: f32,
    gain_max: f32,
    rbj_q_comp: bool,
}

fn match_fiio_spec(product: Option<&str>, hid: &HidDeviceInfo) -> Option<FiioModelSpec> {
    let p = product.unwrap_or("").to_ascii_uppercase();
    let mut spec = if p.contains("JA11") {
        FiioModelSpec {
            report_id: 2,
            max_bands: 5,
            writable_slot: 3,
            disabled_slot: 4,
            save_cmd: CMD_SAVE_V1,
            gain_min: -12.0,
            gain_max: 12.0,
            rbj_q_comp: false,
        }
    } else if p.contains("JIEZI") {
        FiioModelSpec {
            report_id: 2,
            max_bands: 5,
            writable_slot: 160,
            disabled_slot: 240,
            save_cmd: CMD_SAVE_V1,
            gain_min: -12.0,
            gain_max: 12.0,
            rbj_q_comp: false,
        }
    } else if p.contains("KA17") {
        FiioModelSpec {
            report_id: 1,
            max_bands: 10,
            writable_slot: 7,
            disabled_slot: 10,
            save_cmd: CMD_SAVE_V1,
            gain_min: -12.0,
            gain_max: 12.0,
            rbj_q_comp: true,
        }
    } else if p.contains("KA15") {
        FiioModelSpec {
            report_id: 7,
            max_bands: 10,
            writable_slot: 7,
            disabled_slot: 10,
            save_cmd: CMD_SAVE_V1,
            gain_min: -12.0,
            gain_max: 12.0,
            rbj_q_comp: false,
        }
    } else if p.contains("BTR13") {
        FiioModelSpec {
            report_id: 7,
            max_bands: 10,
            writable_slot: 7,
            disabled_slot: 11,
            save_cmd: CMD_SAVE_V1,
            gain_min: -12.0,
            gain_max: 12.0,
            rbj_q_comp: false,
        }
    } else if p.contains("BTR17") {
        FiioModelSpec {
            report_id: 7,
            max_bands: 10,
            writable_slot: 160,
            disabled_slot: 240,
            save_cmd: CMD_SAVE_V2,
            gain_min: -12.0,
            gain_max: 12.0,
            rbj_q_comp: false,
        }
    } else if p.contains("K19") || p.contains("K17") {
        FiioModelSpec {
            report_id: 7,
            max_bands: 31,
            writable_slot: 7,
            disabled_slot: 17,
            save_cmd: CMD_SAVE_V2,
            gain_min: -12.0,
            gain_max: 12.0,
            rbj_q_comp: false,
        }
    } else if p.contains("K15") {
        FiioModelSpec {
            report_id: 7,
            max_bands: 10,
            writable_slot: 7,
            disabled_slot: 240,
            save_cmd: CMD_SAVE_V1,
            gain_min: -12.0,
            gain_max: 12.0,
            rbj_q_comp: false,
        }
    } else if p.contains("QX13") {
        FiioModelSpec {
            report_id: 7,
            max_bands: 10,
            writable_slot: 160,
            disabled_slot: 240,
            save_cmd: CMD_SAVE_V1,
            gain_min: -12.0,
            gain_max: 12.0,
            rbj_q_comp: true,
        }
    } else if p.contains("TINY A") || p.contains("TINY B") || p.contains("LS-TC2") {
        FiioModelSpec {
            report_id: 7,
            max_bands: 5,
            writable_slot: 160,
            disabled_slot: 240,
            save_cmd: CMD_SAVE_V1,
            gain_min: -12.0,
            gain_max: 12.0,
            rbj_q_comp: false,
        }
    } else if p.contains("BT11") || p.contains("AIR LINK") {
        FiioModelSpec {
            report_id: 7,
            max_bands: 10,
            writable_slot: 7,
            disabled_slot: 11,
            save_cmd: CMD_SAVE_V1,
            gain_min: -12.0,
            gain_max: 12.0,
            rbj_q_comp: false,
        }
    } else {
        // Generic FiiO / JadeAudio / Snowsky (Melody, K13 R2R, BR15 R2R, QX11, FP3, FG3, FX17, Oak/Retro Nano)
        let rid = [7u8, 1u8, 2u8]
            .into_iter()
            .find(|id| hid.output_report_ids.contains(id))?;
        FiioModelSpec {
            report_id: rid,
            max_bands: 10,
            writable_slot: 160,
            disabled_slot: 240,
            save_cmd: CMD_SAVE_V1,
            gain_min: -12.0,
            gain_max: 12.0,
            rbj_q_comp: false,
        }
    };

    // Confirm this HID interface actually exposes the target report ID (skips media/consumer interfaces)
    if !hid.output_report_ids.contains(&spec.report_id) {
        spec.report_id = [7u8, 1u8, 2u8]
            .into_iter()
            .find(|id| hid.output_report_ids.contains(id) && hid.input_report_ids.contains(id))?;
    }
    Some(spec)
}

pub struct FiioDriver {
    specs: Mutex<HashMap<String, FiioModelSpec>>,
}

impl FiioDriver {
    pub fn new() -> Self {
        Self {
            specs: Mutex::new(HashMap::new()),
        }
    }

    fn spec_for(&self, path: &str) -> FiioModelSpec {
        lock_unpoison(&self.specs)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or(FiioModelSpec {
                report_id: 7,
                max_bands: 10,
                writable_slot: 160,
                disabled_slot: 240,
                save_cmd: CMD_SAVE_V1,
                gain_min: -12.0,
                gain_max: 12.0,
                rbj_q_comp: false,
            })
    }

    #[cfg(windows)]
    fn query(
        ch: &crate::drivers::win_hid::HidChannel,
        report_id: u8,
        cmd: u8,
        payload: &[u8],
        timeout_ms: u64,
    ) -> Result<Vec<u8>, String> {
        let pkt = build_fiio_packet(false, cmd, payload);
        ch.send_output_payload(report_id, &pkt, 600)?;

        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .max(1) as u32;
            let rx = ch.read_input_vec(rem)?;
            // Win32 input report starts with report_id at rx[0], protocol header at rx[1..]
            let body = if rx.first() == Some(&report_id) { &rx[1..] } else { &rx[..] };
            if body.len() >= 8 && body[0] == GET_H1 && body[1] == GET_H2 && body[4] == cmd {
                return Ok(body.to_vec());
            }
        }
        Err(format!("Timeout waiting for FiiO CMD 0x{cmd:02X}"))
    }
}

impl DacDriver for FiioDriver {
    fn id(&self) -> &'static str {
        "fiio"
    }

    fn display_name(&self) -> &'static str {
        "FiiO"
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if !FIIO_VIDS.contains(&hid.vid) {
            return None;
        }
        // VID 0x2972 / PID 0x0104 is WalkPlay-SchemeNo10, handled by WalkPlayDriver
        if hid.vid == 0x2972 && hid.pid == 0x0104 {
            return None;
        }
        let spec = match_fiio_spec(hid.product.as_deref(), hid)?;
        lock_unpoison(&self.specs).insert(hid.path.to_ascii_lowercase(), spec);

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some(format!("FiiO HID ({}B)", spec.max_bands)),
            peq_bands: spec.max_bands,
            peq_gain_min: spec.gain_min,
            peq_gain_max: spec.gain_max,
            peq_q_max: None,
            filter_types: vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ],
            supports_ram_preview: true,
            has_peq_toggle: true,
            has_global_gain: true,
            has_gain_mode: false,
            has_medium_gain: false,
            has_dac_filter: false,
            dac_filters: Vec::new(),
            has_dac_work_mode: false,
            has_dac_balance: false,
            balance_max: None,
            has_mic_gain: false,
            has_led_switch: false,
            is_software_eq: false,
            write_only: false,
            instant_commit: false,
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let spec = self.spec_for(path);
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;

        let preset_id = Self::query(&ch, spec.report_id, CMD_PRESET_SWITCH, &[], 600)
            .ok()
            .and_then(|b| b.get(6).copied())
            .unwrap_or(spec.writable_slot);
        let peq_enabled = preset_id != spec.disabled_slot;
        let peq_slot = if peq_enabled { preset_id } else { spec.writable_slot };

        let global_gain_db = Self::query(&ch, spec.report_id, CMD_GLOBAL_GAIN, &[], 500)
            .ok()
            .filter(|b| b.len() >= 8)
            .map(|b| decode_fiio_gain(b[6], b[7]))
            .unwrap_or(0.0);

        let count = Self::query(&ch, spec.report_id, CMD_FILTER_COUNT, &[], 500)
            .ok()
            .and_then(|b| b.get(6).copied())
            .unwrap_or(caps.peq_bands)
            .min(caps.peq_bands);

        let mut bands = Vec::with_capacity(caps.peq_bands as usize);
        for i in 0..caps.peq_bands {
            let fallback = default_band_freq(i as usize, caps.peq_bands as usize);
            if i < count {
                match Self::query(&ch, spec.report_id, CMD_FILTER_PARAMS, &[i], 500) {
                    Ok(body) if body.len() >= 14 => {
                        bands.push(parse_fiio_band(i, &body, spec.rbj_q_comp, fallback));
                        continue;
                    }
                    _ => {}
                }
            }
            bands.push(default_peq_band(i, fallback));
        }

        Ok(HardwareState {
            firmware_version: None,
            peq_slot,
            peq_enabled,
            global_gain_db,
            bands,
            gain_mode: None,
            dac_filter: None,
            dac_work_mode: None,
            dac_balance: None,
            mic_gain_db: None,
            led_enabled: None,
        })
    }

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("FiiO HID requires Windows".to_string())
    }

    fn apply_peq_ram(
        &self,
        path: &str,
        _slot: u8,
        global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        #[cfg(windows)]
        {
            let spec = self.spec_for(path);
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;

            let g = global_gain_db.clamp(spec.gain_min, spec.gain_max);
            let [g_hi, g_lo] = encode_fiio_gain(g);
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet(true, CMD_GLOBAL_GAIN, &[g_hi, g_lo]),
                600,
            )?;

            let count = bands.len().min(spec.max_bands as usize) as u8;
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet(true, CMD_FILTER_COUNT, &[count]),
                600,
            )?;
            thread::sleep(Duration::from_millis(60));

            for (idx, band) in bands.iter().take(count as usize).enumerate() {
                let pkt = build_fiio_band_packet(idx as u8, band, spec.rbj_q_comp);
                ch.send_output_payload(spec.report_id, &pkt, 600)?;
                thread::sleep(Duration::from_millis(12));
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, global_gain_db, bands);
            Err("FiiO HID requires Windows".to_string())
        }
    }

    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let spec = self.spec_for(path);
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let target_slot = if slot == spec.disabled_slot {
                spec.writable_slot
            } else {
                slot
            };
            thread::sleep(Duration::from_millis(60));
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet(true, spec.save_cmd, &[target_slot]),
                600,
            )?;
            let active_slot = if enabled { target_slot } else { spec.disabled_slot };
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet(true, CMD_PRESET_SWITCH, &[active_slot]),
                600,
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot, enabled);
            Err("FiiO HID requires Windows".to_string())
        }
    }

    fn set_peq_enabled(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let spec = self.spec_for(path);
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let target = if enabled {
                if slot == spec.disabled_slot { spec.writable_slot } else { slot }
            } else {
                spec.disabled_slot
            };
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet(true, CMD_PRESET_SWITCH, &[target]),
                600,
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot, enabled);
            Err("FiiO HID requires Windows".to_string())
        }
    }
}

pub fn build_fiio_packet(is_set: bool, cmd: u8, payload: &[u8]) -> Vec<u8> {
    let mut pkt = Vec::with_capacity(payload.len() + 8);
    if is_set {
        pkt.extend_from_slice(&[SET_H1, SET_H2, 0, 0, cmd, payload.len() as u8]);
    } else {
        pkt.extend_from_slice(&[GET_H1, GET_H2, 0, 0, cmd, payload.len() as u8]);
    }
    pkt.extend_from_slice(payload);
    pkt.extend_from_slice(&[0, END_BYTE]);
    pkt
}

pub fn encode_fiio_gain(gain_db: f32) -> [u8; 2] {
    let raw = (gain_db * 10.0).round().clamp(-240.0, 120.0) as i16;
    raw.to_be_bytes()
}

pub fn decode_fiio_gain(hi: u8, lo: u8) -> f32 {
    let raw = i16::from_be_bytes([hi, lo]);
    (raw as f32) / 10.0
}

pub fn build_fiio_band_packet(index: u8, band: &PeqBand, rbj_q_comp: bool) -> Vec<u8> {
    let gain = if band.enabled {
        band.gain.clamp(-12.0, 12.0)
    } else {
        0.0
    };
    let freq = band.freq.round().clamp(20.0, 20000.0) as u16;
    let q_eff = if rbj_q_comp {
        compensate_q_rbj_write(band.q, gain, band.filter_type, 0.1, 10.0)
    } else {
        band.q.clamp(0.1, 16.0)
    };
    let q_raw = (q_eff * 100.0).round() as u16;
    let ftype = match band.filter_type {
        FilterType::LSQ => 1u8,
        FilterType::HSQ => 2u8,
        _ => 0u8,
    };
    let [g_hi, g_lo] = encode_fiio_gain(gain);
    let [f_hi, f_lo] = freq.to_be_bytes();
    let [q_hi, q_lo] = q_raw.to_be_bytes();
    build_fiio_packet(
        true,
        CMD_FILTER_PARAMS,
        &[index, g_hi, g_lo, f_hi, f_lo, q_hi, q_lo, ftype],
    )
}

pub fn parse_fiio_band(index: u8, body: &[u8], rbj_q_comp: bool, fallback_freq: f32) -> PeqBand {
    let gain = decode_fiio_gain(body[7], body[8]);
    let freq = u16::from_be_bytes([body[9], body[10]]) as f32;
    let q_stored = u16::from_be_bytes([body[11], body[12]]) as f32 / 100.0;
    let filter_type = match body[13] {
        1 => FilterType::LSQ,
        2 => FilterType::HSQ,
        _ => FilterType::PK,
    };
    if freq < 10.0 && gain.abs() < 0.01 && q_stored < 0.01 {
        return default_peq_band(index, fallback_freq);
    }
    let q_base = if q_stored < 0.1 { 1.0 } else { q_stored };
    let q = if rbj_q_comp {
        decompensate_q_rbj_read(q_base, gain, filter_type)
    } else {
        q_base
    };
    PeqBand {
        index,
        enabled: true,
        filter_type,
        freq: freq.clamp(20.0, 20000.0),
        gain: gain.clamp(-12.0, 12.0),
        q: q.clamp(0.1, 16.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fiio_gain_and_band_roundtrip() {
        let [hi, lo] = encode_fiio_gain(-4.5);
        assert!((decode_fiio_gain(hi, lo) + 4.5).abs() < 0.01);

        let band = PeqBand {
            index: 2,
            enabled: true,
            filter_type: FilterType::LSQ,
            freq: 105.0,
            gain: 3.5,
            q: 0.71,
        };
        let pkt = build_fiio_band_packet(2, &band, false);
        assert_eq!(pkt[0], SET_H1);
        assert_eq!(pkt[4], CMD_FILTER_PARAMS);
        assert_eq!(*pkt.last().unwrap(), END_BYTE);

        let parsed = parse_fiio_band(2, &pkt, false, 100.0);
        assert_eq!(parsed.filter_type, FilterType::LSQ);
        assert_eq!(parsed.freq, 105.0);
        assert!((parsed.gain - 3.5).abs() < 0.05);
        assert!((parsed.q - 0.71).abs() < 0.02);
    }
}
