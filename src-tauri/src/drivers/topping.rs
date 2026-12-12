use std::collections::HashMap;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use crate::drivers::{DacDriver, HidDeviceInfo};
use crate::model::{
    default_band_freq, default_peq_band, DriverCapabilities, FilterType, GainMode, HardwareState,
    PeqBand,
};
use crate::state::lock_unpoison;

/// Topping USB HID driver (DX1 II, DX5 II, E50 II).
/// Shares VID 0x152A with Fosi Audio — matched by PID 0x8750 or explicit Topping product name.
const TOPPING_VID: u16 = 0x152A;
const TOPPING_LEGACY_PID: u16 = 0x8750;
const REPORT_ID: u8 = 0x00;

const PROTO_READ_NACK: u8 = 16;
const PROTO_WRITE_NACK: u8 = 32;

const CMD_CONNECT_STATE: u16 = 0x1101;
const CMD_UPLOAD: u16 = 0x1106;
const CMD_AGREEMENT_CFG: u16 = 0x1120;
const CMD_CURRENT_CONFIG: u16 = 0x1206;
const CMD_HIGH_GAIN: u16 = 0x7500;
const CMD_CHANNEL_BAL: u16 = 0x8108;
const CMD_PREAMP_L: u16 = 0x9C01;
const CMD_ENABLE_L: u16 = 0x9C02;
const CMD_PREAMP_R: u16 = 0x9C03;
const CMD_ENABLE_R: u16 = 0x9C04;
const CMD_CONFIG_SWITCH: u16 = 0x9E01;

#[derive(Debug, Clone, Copy)]
struct ToppingSpec {
    bands: u8,
    has_hw_controls: bool,
}

fn match_topping_spec(hid: &HidDeviceInfo) -> Option<ToppingSpec> {
    if hid.vid != TOPPING_VID || hid.pid == 0x88FA {
        return None;
    }
    let p = hid.product.as_deref().unwrap_or("").to_ascii_uppercase();
    if p.contains("FOSI") || p.contains("DS3") || p.contains("JDS") || p.contains("ELEMENT") {
        return None;
    }
    if p.contains("E50 II") {
        return Some(ToppingSpec {
            bands: 10,
            has_hw_controls: false,
        });
    }
    if (p.contains("DX1 II") || p.contains("DX5 II") || hid.pid == TOPPING_LEGACY_PID)
        && hid.output_report_len >= 16
        && hid.input_report_len >= 16
    {
        return Some(ToppingSpec {
            bands: 11,
            has_hw_controls: p.contains("DX1 II"),
        });
    }
    None
}

pub struct ToppingDriver {
    specs: Mutex<HashMap<String, ToppingSpec>>,
}

impl ToppingDriver {
    pub fn new() -> Self {
        Self {
            specs: Mutex::new(HashMap::new()),
        }
    }

    fn spec_for(&self, path: &str) -> ToppingSpec {
        lock_unpoison(&self.specs)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or(ToppingSpec {
                bands: 11,
                has_hw_controls: false,
            })
    }

    #[cfg(windows)]
    fn send_frame(
        ch: &crate::drivers::win_hid::HidChannel,
        cmd: u16,
        data: i32,
        proto: u8,
    ) -> Result<(), String> {
        let frame = build_topping_frame(cmd, data, proto);
        ch.send_output_payload(REPORT_ID, &frame, 600)
    }

    #[cfg(windows)]
    fn send_and_ack(
        ch: &crate::drivers::win_hid::HidChannel,
        cmd: u16,
        data: i32,
        proto: u8,
        timeout_ms: u64,
    ) -> Result<ToppingFrame, String> {
        Self::send_frame(ch, cmd, data, proto)?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .max(1) as u32;
            let rx = ch.read_input_vec(rem)?;
            let body = if rx.len() > 16 && rx[0] == REPORT_ID { &rx[1..] } else { &rx[..] };
            if let Some(frame) = parse_topping_frame(body) {
                if frame.cmd == cmd {
                    return Ok(frame);
                }
            }
        }
        Err(format!("Timeout waiting for Topping CMD 0x{cmd:04X}"))
    }
}

impl DacDriver for ToppingDriver {
    fn id(&self) -> &'static str {
        "topping"
    }

    fn display_name(&self) -> &'static str {
        "Topping"
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        let spec = match_topping_spec(hid)?;
        lock_unpoison(&self.specs).insert(hid.path.to_ascii_lowercase(), spec);

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some(format!("Topping HID ({}B)", spec.bands)),
            peq_bands: spec.bands,
            peq_gain_min: -12.0,
            peq_gain_max: 12.0,
            peq_q_max: None,
            filter_types: vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::HSQ,
                FilterType::LP,
                FilterType::HP,
            ],
            // Full L+R push sends ~110 frames; apply explicitly on Save
            supports_ram_preview: false,
            has_peq_toggle: true,
            has_global_gain: true,
            has_gain_mode: spec.has_hw_controls,
            has_medium_gain: false,
            has_dac_filter: false,
            dac_filters: Vec::new(),
            has_dac_work_mode: false,
            has_dac_balance: spec.has_hw_controls,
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

        // Handshake starts the 0x1106 multiframe profile broadcast (never probe 0x9XYY directly — they write!)
        let _ = Self::send_frame(&ch, CMD_CONNECT_STATE, 1, PROTO_WRITE_NACK);
        thread::sleep(Duration::from_millis(80));
        let _ = Self::send_frame(&ch, CMD_AGREEMENT_CFG, 1, PROTO_WRITE_NACK);
        thread::sleep(Duration::from_millis(80));
        let live_slot = Self::send_and_ack(&ch, CMD_CURRENT_CONFIG, 0, PROTO_READ_NACK, 350)
            .ok()
            .filter(|f| (0..=2).contains(&f.data))
            .map(|f| f.data as u8)
            .unwrap_or(0);
        let _ = Self::send_frame(&ch, CMD_UPLOAD, 0, PROTO_READ_NACK);

        // Collect at least the live profile from the 0x1106 upload stream
        let mut configs: Vec<HashMap<u8, u32>> = Vec::new();
        let mut current: HashMap<u8, u32> = HashMap::new();
        let mut header_seen = false;
        let mut expected_profiles = 0usize;

        let deadline = Instant::now() + Duration::from_millis(5500);
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .max(1) as u32;
            let Ok(rx) = ch.read_input_vec(rem) else { break };
            let body = if rx.len() > 16 && rx[0] == REPORT_ID { &rx[1..] } else { &rx[..] };
            let Some(frame) = parse_topping_frame(body) else { continue };
            if frame.cmd != CMD_UPLOAD {
                continue;
            }
            if frame.total_len == 2 {
                if frame.cur_frame == 0 {
                    header_seen = true;
                    expected_profiles = (frame.data as u32) as usize;
                    configs.clear();
                    current.clear();
                }
                continue;
            }
            if frame.total_len < 70 {
                continue;
            }
            if frame.cur_frame == 0 {
                current.clear();
            }
            current.insert(frame.cur_frame, frame.data as u32);
            if frame.cur_frame + 1 == frame.total_len && current.len() >= frame.total_len as usize {
                configs.push(std::mem::take(&mut current));
                let target_idx = live_slot as usize;
                if (header_seen && expected_profiles > 0 && configs.len() >= expected_profiles)
                    || (!header_seen && !configs.is_empty())
                    || (header_seen && configs.len() > target_idx)
                {
                    break;
                }
            }
        }

        let chosen = configs
            .get(live_slot as usize)
            .or_else(|| configs.first());

        let (peq_enabled, global_gain_db, bands) = if let Some(words) = chosen {
            let enabled = words.get(&4).copied().unwrap_or(1) == 1;
            let preamp = decode_topping_preamp(words.get(&5).copied().unwrap_or(0));
            let mut out = Vec::with_capacity(spec.bands as usize);
            for i in 0..spec.bands {
                let base = 8 + i * 3;
                let packed = words.get(&base).copied().unwrap_or(0);
                let freq = words.get(&(base + 1)).copied().unwrap_or(1000);
                let q_raw = words.get(&(base + 2)).copied().unwrap_or(7070);
                out.push(decode_topping_packed_band(i, packed, freq, q_raw));
            }
            (enabled, preamp, out)
        } else {
            let fallback_bands = (0..caps.peq_bands)
                .map(|i| {
                    default_peq_band(i, default_band_freq(i as usize, caps.peq_bands as usize))
                })
                .collect();
            (true, 0.0, fallback_bands)
        };

        Ok(HardwareState {
            firmware_version: None,
            peq_slot: live_slot,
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
        Err("Topping HID requires Windows".to_string())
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

            let preamp_raw = encode_topping_preamp(global_gain_db);
            let _ = Self::send_and_ack(&ch, CMD_PREAMP_L, preamp_raw, PROTO_WRITE_NACK, 800);
            let _ = Self::send_and_ack(&ch, CMD_PREAMP_R, preamp_raw, PROTO_WRITE_NACK, 800);

            for (idx, band) in bands.iter().take(spec.bands as usize).enumerate() {
                let base = 0x9000u16 | (((idx as u16) + 1) << 8);
                let ftype = match band.filter_type {
                    FilterType::LP => 2,
                    FilterType::HP => 3,
                    FilterType::LSQ => 4,
                    FilterType::HSQ => 5,
                    FilterType::PK => 1,
                };
                let freq = band.freq.round().clamp(20.0, 20000.0) as i32;
                let gain_raw = (band.gain.clamp(-12.0, 12.0) * 10.0).round() as i32;
                let q_raw = (band.q.clamp(0.1, 20.0) * 10000.0).round() as i32;
                let en = if band.enabled { 1 } else { 0 };

                for ch_off in [0u16, 5u16] {
                    Self::send_and_ack(&ch, base | (1 + ch_off), ftype, PROTO_WRITE_NACK, 800)?;
                    Self::send_and_ack(&ch, base | (2 + ch_off), freq, PROTO_WRITE_NACK, 800)?;
                    Self::send_and_ack(&ch, base | (3 + ch_off), gain_raw, PROTO_WRITE_NACK, 800)?;
                    Self::send_and_ack(&ch, base | (4 + ch_off), q_raw, PROTO_WRITE_NACK, 800)?;
                    Self::send_and_ack(&ch, base | (5 + ch_off), en, PROTO_WRITE_NACK, 800)?;
                }
            }
            let _ = Self::send_and_ack(&ch, CMD_CONFIG_SWITCH, 0, PROTO_WRITE_NACK, 1000);
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, global_gain_db, bands);
            Err("Topping HID requires Windows".to_string())
        }
    }

    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        self.set_peq_enabled(path, slot, enabled)
    }

    fn set_peq_enabled(&self, path: &str, _slot: u8, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let v = if enabled { 1 } else { 0 };
            Self::send_and_ack(&ch, CMD_ENABLE_L, v, PROTO_WRITE_NACK, 800)?;
            Self::send_and_ack(&ch, CMD_ENABLE_R, v, PROTO_WRITE_NACK, 800)?;
            let _ = Self::send_and_ack(&ch, CMD_CONFIG_SWITCH, 0, PROTO_WRITE_NACK, 1000);
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, enabled);
            Err("Topping HID requires Windows".to_string())
        }
    }

    fn set_gain_mode(&self, path: &str, mode: GainMode) -> Result<(), String> {
        let high_gain = mode == GainMode::High;
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            Self::send_and_ack(
                &ch,
                CMD_HIGH_GAIN,
                if high_gain { 1 } else { 0 },
                PROTO_WRITE_NACK,
                800,
            )
            .map(|_| ())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, high_gain);
            Err("Topping HID requires Windows".to_string())
        }
    }

    fn set_dac_balance(&self, path: &str, balance: i8) -> Result<(), String> {
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            Self::send_and_ack(&ch, CMD_CHANNEL_BAL, balance as i32, PROTO_WRITE_NACK, 800)
                .map(|_| ())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, balance);
            Err("Topping HID requires Windows".to_string())
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ToppingFrame {
    pub total_len: u8,
    pub cur_frame: u8,
    pub cmd: u16,
    pub data: i32,
}

pub fn build_topping_frame(cmd: u16, data: i32, proto: u8) -> [u8; 16] {
    let mut f = [0u8; 16];
    f[0] = 0x22;
    f[1] = 0x33;
    f[2] = proto;
    f[3] = 1;
    f[4] = 1;
    f[5..7].copy_from_slice(&cmd.to_be_bytes());
    f[7..11].copy_from_slice(&data.to_be_bytes());
    f[13] = 0x66;
    f[14] = 0x77;
    f
}

pub fn parse_topping_frame(buf: &[u8]) -> Option<ToppingFrame> {
    if buf.len() < 15 || buf[0] != 0x22 || buf[1] != 0x33 || buf[13] != 0x66 || buf[14] != 0x77 {
        return None;
    }
    Some(ToppingFrame {
        total_len: buf[3],
        cur_frame: buf[4],
        cmd: u16::from_be_bytes([buf[5], buf[6]]),
        data: i32::from_be_bytes([buf[7], buf[8], buf[9], buf[10]]),
    })
}

pub fn encode_topping_preamp(db: f32) -> i32 {
    let g = db.clamp(-12.0, 12.0) as f64;
    (33_554_432.0 * 10.0_f64.powf(g / 20.0)).round() as i32
}

pub fn decode_topping_preamp(raw: u32) -> f32 {
    if raw == 0 {
        return 0.0;
    }
    let db = 20.0 * ((raw as f64) / 33_554_432.0).log10();
    ((db * 10.0).round() / 10.0).clamp(-12.0, 12.0) as f32
}

pub fn decode_topping_packed_band(index: u8, packed: u32, freq: u32, q_raw: u32) -> PeqBand {
    let enabled = (packed & 0xFF) == 1;
    let filter_type = match (packed >> 8) & 0xFF {
        2 => FilterType::LP,
        3 => FilterType::HP,
        4 => FilterType::LSQ,
        5 => FilterType::HSQ,
        _ => FilterType::PK,
    };
    let gain = (((packed >> 16) & 0xFF) as u8 as i8) as f32 / 10.0;
    PeqBand {
        index,
        enabled,
        filter_type,
        freq: (freq as f32).clamp(20.0, 20000.0),
        gain: gain.clamp(-12.0, 12.0),
        q: ((q_raw as f32 / 10000.0) * 100.0).round().max(10.0) / 100.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topping_frame_and_preamp_roundtrip() {
        let f = build_topping_frame(CMD_CONFIG_SWITCH, -42, PROTO_WRITE_NACK);
        let parsed = parse_topping_frame(&f).unwrap();
        assert_eq!(parsed.cmd, CMD_CONFIG_SWITCH);
        assert_eq!(parsed.data, -42);

        let raw = encode_topping_preamp(-3.5) as u32;
        assert!((decode_topping_preamp(raw) + 3.5).abs() < 0.15);

        // packed: enabled=1, HSQ=5, gain=-2.5 (-25 -> 0xE7)
        let packed = 1u32 | (5u32 << 8) | (((-25i8) as u8 as u32) << 16);
        let band = decode_topping_packed_band(0, packed, 6000, 7100);
        assert!(band.enabled);
        assert_eq!(band.filter_type, FilterType::HSQ);
        assert_eq!(band.freq, 6000.0);
        assert!((band.gain + 2.5).abs() < 0.05);
        assert!((band.q - 0.71).abs() < 0.01);
    }
}
