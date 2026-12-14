//! USB Serial (CDC-ACM) DAC drivers (P4a):
//! 1. **JDS Labs Element IV** (`0x152A:0x88FA`, 115200 baud, NUL-terminated JSON RPC).
//! 2. **FiiO USB Audio DSP dongle** (`0x1A86:0x55D3` + product name guard, 57600 baud,
//!    FiiO `AA 0A` / `BB 0B` ... `EE` framing).
//!
//! Safety guard (§6.2): Generic USB-UART VID `0x1A86` is NEVER matched by VID alone;
//! FiiO USB Serial strictly requires BOTH `PID == 0x55D3` AND a matching product/vendor string.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use serde_json::{json, Map, Value};

use crate::drivers::serial_io::SerialChannel;
use crate::drivers::{DacDriver, HidDeviceInfo, TransportKind};
use crate::model::{
    default_band_freq, DriverCapabilities, ExtraControlSpec, FilterType, HardwareState, PeqBand,
};
use crate::state::lock_unpoison;

// ── 1. JDS Labs Element IV (0x152A:0x88FA) ────────────────────────────────────

pub const JDS_VID: u16 = 0x152A;
pub const JDS_ELEMENT_IV_PID: u16 = 0x88FA;
const JDS_BAUD: u32 = 115_200;

const JDS_FILTER_12_ORDER: [&str; 12] = [
    "Lowshelf 1",
    "Lowshelf 2",
    "Peaking 1",
    "Peaking 2",
    "Peaking 3",
    "Peaking 4",
    "Peaking 5",
    "Peaking 6",
    "Peaking 7",
    "Peaking 8",
    "Highshelf 1",
    "Highshelf 2",
];

pub fn align_jds_12_filters(bands: &[PeqBand]) -> Vec<(String, PeqBand)> {
    let mut lsq = Vec::new();
    let mut pk = Vec::new();
    let mut hsq = Vec::new();
    for b in bands {
        let eff = PeqBand {
            index: b.index,
            enabled: b.enabled,
            filter_type: b.filter_type,
            freq: b.freq.clamp(20.0, 20000.0),
            gain: if b.enabled {
                b.gain.clamp(-12.0, 12.0)
            } else {
                0.0
            },
            q: b.q.clamp(0.1, 20.0),
        };
        match eff.filter_type {
            FilterType::LSQ => {
                if lsq.len() < 2 {
                    lsq.push(eff);
                }
            }
            FilterType::HSQ => {
                if hsq.len() < 2 {
                    hsq.push(eff);
                }
            }
            _ => {
                if pk.len() < 8 {
                    pk.push(PeqBand {
                        filter_type: FilterType::PK,
                        ..eff
                    });
                }
            }
        }
    }

    let mut aligned = Vec::with_capacity(12);
    for (i, &slot_name) in JDS_FILTER_12_ORDER.iter().enumerate().take(2) {
        let band = lsq.get(i).cloned().unwrap_or(PeqBand {
            index: i as u8,
            enabled: true,
            filter_type: FilterType::LSQ,
            freq: 80.0,
            gain: 0.0,
            q: 0.707,
        });
        aligned.push((slot_name.to_string(), band));
    }
    for i in 0..8 {
        let band = pk.get(i).cloned().unwrap_or(PeqBand {
            index: (2 + i) as u8,
            enabled: true,
            filter_type: FilterType::PK,
            freq: default_band_freq(i + 1, 10),
            gain: 0.0,
            q: 0.707,
        });
        aligned.push((JDS_FILTER_12_ORDER[2 + i].to_string(), band));
    }
    for i in 0..2 {
        let band = hsq.get(i).cloned().unwrap_or(PeqBand {
            index: (10 + i) as u8,
            enabled: true,
            filter_type: FilterType::HSQ,
            freq: 10000.0,
            gain: 0.0,
            q: 0.707,
        });
        aligned.push((JDS_FILTER_12_ORDER[10 + i].to_string(), band));
    }
    aligned
}

pub fn build_jds_describe_cmd() -> Vec<u8> {
    let mut b = r#"{"Product":"JDS Labs Element IV","Action":"Describe"}"#
        .as_bytes()
        .to_vec();
    b.push(0);
    b
}

pub fn build_jds_update_cmd(slot: u8, bands: &[PeqBand], preamp_db: f32) -> Vec<u8> {
    let aligned = align_jds_12_filters(bands);
    let mut dsp_map = Map::new();
    dsp_map.insert(
        "Preamp".to_string(),
        json!({
            "Gain": (preamp_db.clamp(-20.0, 12.0) * 100.0).round() / 100.0,
            "Mode": "AUTO"
        }),
    );
    for (name, band) in aligned {
        let type_str = match band.filter_type {
            FilterType::LSQ => "LOWSHELF",
            FilterType::HSQ => "HIGHSHELF",
            _ => "PEAKING",
        };
        dsp_map.insert(
            name,
            json!({
                "Gain": (band.gain * 100.0).round() / 100.0,
                "Frequency": band.freq.round() as i32,
                "Q": (band.q * 1000.0).round() / 1000.0,
                "Type": type_str
            }),
        );
    }

    let section = if slot == 1 { "RCA" } else { "Headphone" };
    let mut dsp_root = Map::new();
    dsp_root.insert(section.to_string(), Value::Object(dsp_map));

    let payload = json!({
        "Product": "JDS Labs Element IV",
        "FormatOutput": true,
        "Action": "Update",
        "Configuration": {
            "DSP": Value::Object(dsp_root)
        }
    });
    let mut bytes = payload.to_string().into_bytes();
    bytes.push(0);
    bytes
}

pub fn parse_jds_describe_json(raw: &str, slot: u8) -> Result<(f32, Vec<PeqBand>), String> {
    let trimmed = raw.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    let root: Value = serde_json::from_str(trimmed)
        .map_err(|e| format!("JDS Labs Describe JSON parse error: {e}"))?;
    let dsp = root
        .get("Configuration")
        .and_then(|c| c.get("DSP"))
        .ok_or_else(|| "JDS Labs Describe missing Configuration.DSP".to_string())?;
    let section = if slot == 1 {
        dsp.get("RCA").or_else(|| dsp.get("Headphone"))
    } else {
        dsp.get("Headphone")
    }
    .ok_or_else(|| "JDS Labs Describe missing DSP section".to_string())?;

    let preamp = section
        .get("Preamp")
        .and_then(|p| p.get("Gain"))
        .and_then(|g| g.get("Current"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0) as f32;

    let parse_filter = |idx: u8, name: &str, default_ft: FilterType, default_freq: f32| -> PeqBand {
        let Some(f) = section.get(name) else {
            return PeqBand {
                index: idx,
                enabled: true,
                filter_type: default_ft,
                freq: default_freq,
                gain: 0.0,
                q: 0.707,
            };
        };
        let freq = f
            .get("Frequency")
            .and_then(|x| x.get("Current"))
            .and_then(|v| v.as_f64())
            .unwrap_or(default_freq as f64) as f32;
        let gain = f
            .get("Gain")
            .and_then(|x| x.get("Current"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0) as f32;
        let q = f
            .get("Q")
            .and_then(|x| x.get("Current"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.707) as f32;
        let filter_type = match f
            .get("Type")
            .and_then(|x| x.get("Current"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
        {
            "LOWSHELF" => FilterType::LSQ,
            "HIGHSHELF" => FilterType::HSQ,
            "PEAKING" => FilterType::PK,
            _ => default_ft,
        };
        PeqBand {
            index: idx,
            enabled: true,
            filter_type,
            freq: freq.clamp(20.0, 20000.0),
            gain: gain.clamp(-12.0, 12.0),
            q: q.clamp(0.1, 20.0),
        }
    };

    let mut bands = Vec::with_capacity(10);
    bands.push(parse_filter(0, "Lowshelf 1", FilterType::LSQ, 80.0));
    for i in 1..=8 {
        bands.push(parse_filter(
            i as u8,
            &format!("Peaking {i}"),
            FilterType::PK,
            default_band_freq(i, 10),
        ));
    }
    bands.push(parse_filter(9, "Highshelf 1", FilterType::HSQ, 10000.0));

    Ok((preamp, bands))
}

pub struct JdsLabsElementDriver {
    active_slots: Mutex<HashMap<String, u8>>,
}

impl Default for JdsLabsElementDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl JdsLabsElementDriver {
    pub fn new() -> Self {
        Self {
            active_slots: Mutex::new(HashMap::new()),
        }
    }

    fn slot_for(&self, path: &str) -> u8 {
        lock_unpoison(&self.active_slots)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or(0)
    }
}

impl DacDriver for JdsLabsElementDriver {
    fn id(&self) -> &'static str {
        "jds_labs"
    }

    fn display_name(&self) -> &'static str {
        "JDS Labs Element IV (USB Serial)"
    }

    fn transport(&self) -> TransportKind {
        TransportKind::Serial
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if hid.transport != TransportKind::Serial
            || hid.vid != JDS_VID
            || hid.pid != JDS_ELEMENT_IV_PID
        {
            return None;
        }
        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some("Element IV · USB Serial JSON".to_string()),
            peq_bands: 10,
            peq_gain_min: -12.0,
            peq_gain_max: 12.0,
            peq_q_max: Some(20.0),
            filter_types: vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ],
            supports_ram_preview: true,
            has_peq_toggle: true,
            has_global_gain: true,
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
            peq_slots: Vec::new(),
            extra_controls: vec![ExtraControlSpec::select_reloading(
                "jds_output_slot",
                "EQ 输出通道",
                "EQ Output Channel",
                &[(0, "Headphone"), (1, "RCA")],
            )],
            is_software_eq: false,
            write_only: false,
            instant_commit: true,
        })
    }

    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let slot = self.slot_for(path);
        let ch = SerialChannel::open_path(path, JDS_BAUD)?;
        ch.write_all(&build_jds_describe_cmd())?;
        let resp = ch.read_until(0, 3000)?;
        let raw_str = String::from_utf8_lossy(&resp);
        let (global_gain_db, bands) = parse_jds_describe_json(&raw_str, slot)?;
        let peq_enabled =
            bands.iter().any(|b| b.gain.abs() > 0.01) || global_gain_db.abs() > 0.01;
        let mut extra_values = BTreeMap::new();
        extra_values.insert("jds_output_slot".to_string(), i32::from(slot));
        Ok(HardwareState {
            firmware_version: None,
            peq_slot: slot,
            peq_enabled,
            global_gain_db,
            bands,
            gain_mode: None,
            dac_filter: None,
            dac_work_mode: None,
            dac_balance: None,
            mic_gain_db: None,
            led_enabled: None,
            dre_enabled: None,
            depop_enabled: None,
            extra_values,
        })
    }

    fn apply_peq_ram(
        &self,
        path: &str,
        _slot: u8,
        global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        let effective_slot = self.slot_for(path);
        let ch = SerialChannel::open_path(path, JDS_BAUD)?;
        ch.write_all(&build_jds_update_cmd(effective_slot, bands, global_gain_db))?;
        let resp = ch.read_until(0, 3000)?;
        let raw_str = String::from_utf8_lossy(&resp);
        let trimmed = raw_str.trim_matches(|c: char| c == '\0' || c.is_whitespace());
        if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
            if v.get("Status").and_then(|s| s.as_bool()) == Some(false) {
                return Err("JDS Labs Element IV rejected Update command".to_string());
            }
        }
        Ok(())
    }

    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        if !enabled {
            return self.set_peq_enabled(path, slot, false);
        }
        Ok(())
    }

    fn set_peq_enabled(&self, path: &str, _slot: u8, enabled: bool) -> Result<(), String> {
        if !enabled {
            let flat: Vec<PeqBand> = (0..10)
                .map(|i| PeqBand {
                    index: i as u8,
                    enabled: false,
                    filter_type: FilterType::PK,
                    freq: default_band_freq(i, 10),
                    gain: 0.0,
                    q: 0.707,
                })
                .collect();
            return self.apply_peq_ram(path, self.slot_for(path), 0.0, &flat);
        }
        Ok(())
    }

    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        match key {
            "jds_output_slot" => {
                let slot = u8::from(value != 0);
                lock_unpoison(&self.active_slots).insert(path.to_ascii_lowercase(), slot);
                Ok(())
            }
            _ => Err(format!("Unsupported JDS Labs extra control: {key}")),
        }
    }
}

// ── 2. FiiO USB Audio DSP Serial Dongle (0x1A86:0x55D3) ───────────────────────

pub const FIIO_SERIAL_VID: u16 = 0x1A86;
pub const FIIO_SERIAL_PID: u16 = 0x55D3;
const FIIO_SERIAL_BAUD: u32 = 57_600;

const FIIO_SET_H1: u8 = 0xAA;
const FIIO_SET_H2: u8 = 0x0A;
const FIIO_GET_H1: u8 = 0xBB;
const FIIO_GET_H2: u8 = 0x0B;
const FIIO_END: u8 = 0xEE;

const CMD_FILTER_PARAMS: u8 = 0x15;
const CMD_PRESET_SWITCH: u8 = 0x16;
const CMD_GLOBAL_GAIN: u8 = 0x17;
const CMD_FILTER_COUNT: u8 = 0x18;
const CMD_SAVE_TO_DEVICE: u8 = 0x19;
const CMD_EQ_SWITCH: u8 = 0x1A;

/// Strict dual-condition match for FiiO USB DSP serial dongle (§6.2):
/// Never claim a generic WCH `0x1A86` USB-UART adapter without `PID 0x55D3` + product hint.
pub fn is_fiio_usb_serial(hid: &HidDeviceInfo) -> bool {
    if hid.transport != TransportKind::Serial
        || hid.vid != FIIO_SERIAL_VID
        || hid.pid != FIIO_SERIAL_PID
    {
        return false;
    }
    let combined = format!(
        "{} {}",
        hid.manufacturer.as_deref().unwrap_or(""),
        hid.product.as_deref().unwrap_or("")
    )
    .to_ascii_uppercase();
    combined.contains("FIIO")
        || combined.contains("JADE")
        || combined.contains("SNOWSKY")
        || combined.contains("AUDIO DSP")
}

pub fn build_fiio_serial_packet(h1: u8, h2: u8, cmd: u8, data: &[u8]) -> Vec<u8> {
    let mut pkt = Vec::with_capacity(8 + data.len());
    pkt.extend_from_slice(&[h1, h2, 0x00, 0x00, cmd]);
    if data.is_empty() {
        pkt.extend_from_slice(&[0x00, 0x00, FIIO_END]);
    } else {
        pkt.push(data.len() as u8);
        pkt.extend_from_slice(data);
        pkt.push(0x00);
        pkt.push(FIIO_END);
    }
    pkt
}

pub fn parse_fiio_serial_gain(hi: u8, lo: u8) -> f32 {
    i16::from_be_bytes([hi, lo]) as f32 / 10.0
}

pub fn encode_fiio_serial_gain(gain_db: f32) -> [u8; 2] {
    ((gain_db.clamp(-12.0, 12.0) * 10.0).round() as i16).to_be_bytes()
}

pub fn build_fiio_serial_band_write(band_idx: u8, band: &PeqBand) -> Vec<u8> {
    let eff_gain = if band.enabled { band.gain } else { 0.0 };
    let [g_hi, g_lo] = encode_fiio_serial_gain(eff_gain);
    let freq = (band.freq.clamp(20.0, 20000.0).round() as u16).to_be_bytes();
    let q = ((band.q.clamp(0.1, 20.0) * 100.0).round() as u16).to_be_bytes();
    let ft = match band.filter_type {
        FilterType::LSQ => 1u8,
        FilterType::HSQ => 2u8,
        _ => 0u8,
    };
    build_fiio_serial_packet(
        FIIO_SET_H1,
        FIIO_SET_H2,
        CMD_FILTER_PARAMS,
        &[band_idx, g_hi, g_lo, freq[0], freq[1], q[0], q[1], ft],
    )
}

pub fn parse_fiio_serial_band_response(band_idx: u8, resp: &[u8]) -> Option<PeqBand> {
    if resp.len() < 14 {
        return None;
    }
    let gain = parse_fiio_serial_gain(resp[7], resp[8]);
    let freq = u16::from_be_bytes([resp[9], resp[10]]) as f32;
    let q = (u16::from_be_bytes([resp[11], resp[12]]) as f32 / 100.0).max(0.1);
    let filter_type = match resp[13] {
        1 => FilterType::LSQ,
        2 => FilterType::HSQ,
        _ => FilterType::PK,
    };
    Some(PeqBand {
        index: band_idx,
        enabled: true,
        filter_type,
        freq: freq.clamp(20.0, 20000.0),
        gain: gain.clamp(-12.0, 12.0),
        q,
    })
}

fn fiio_serial_exchange(ch: &SerialChannel, tx: &[u8]) -> Result<Vec<u8>, String> {
    ch.write_all(tx)?;
    ch.read_until_pred(1500, |buf| {
        if buf.len() >= 6 {
            let len = buf[5] as usize;
            let expected = 6 + len + 2;
            buf.len() >= expected && buf[expected - 1] == FIIO_END
        } else {
            false
        }
    })
}

pub struct FiioSerialDriver;

impl Default for FiioSerialDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl FiioSerialDriver {
    pub fn new() -> Self {
        Self
    }
}

impl DacDriver for FiioSerialDriver {
    fn id(&self) -> &'static str {
        "fiio_serial"
    }

    fn display_name(&self) -> &'static str {
        "FiiO Audio DSP (USB Serial)"
    }

    fn transport(&self) -> TransportKind {
        TransportKind::Serial
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if !is_fiio_usb_serial(hid) {
            return None;
        }
        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some("USB Serial 57600 · 10B PEQ".to_string()),
            peq_bands: 10,
            peq_gain_min: -12.0,
            peq_gain_max: 12.0,
            peq_q_max: Some(20.0),
            filter_types: vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ],
            supports_ram_preview: true,
            has_peq_toggle: true,
            has_global_gain: true,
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
            peq_slots: Vec::new(),
            extra_controls: Vec::new(),
            is_software_eq: false,
            write_only: false,
            instant_commit: false,
        })
    }

    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let ch = SerialChannel::open_path(path, FIIO_SERIAL_BAUD)?;

        let preset_resp = fiio_serial_exchange(
            &ch,
            &build_fiio_serial_packet(FIIO_GET_H1, FIIO_GET_H2, CMD_PRESET_SWITCH, &[]),
        )?;
        let raw_slot = preset_resp.get(6).copied().unwrap_or(160);
        let peq_enabled = raw_slot != 240;

        let count_resp = fiio_serial_exchange(
            &ch,
            &build_fiio_serial_packet(FIIO_GET_H1, FIIO_GET_H2, CMD_FILTER_COUNT, &[]),
        )?;
        let count = count_resp.get(6).copied().unwrap_or(10).clamp(1, 10) as usize;

        let gain_resp = fiio_serial_exchange(
            &ch,
            &build_fiio_serial_packet(FIIO_GET_H1, FIIO_GET_H2, CMD_GLOBAL_GAIN, &[]),
        )?;
        let global_gain_db = if gain_resp.len() >= 8 {
            parse_fiio_serial_gain(gain_resp[6], gain_resp[7])
        } else {
            0.0
        };

        let mut bands = Vec::with_capacity(count);
        for i in 0..count {
            let b_resp = fiio_serial_exchange(
                &ch,
                &build_fiio_serial_packet(FIIO_GET_H1, FIIO_GET_H2, CMD_FILTER_PARAMS, &[i as u8]),
            )?;
            let band = parse_fiio_serial_band_response(i as u8, &b_resp).unwrap_or(PeqBand {
                index: i as u8,
                enabled: true,
                filter_type: FilterType::PK,
                freq: default_band_freq(i, count),
                gain: 0.0,
                q: 1.0,
            });
            bands.push(band);
        }

        Ok(HardwareState {
            firmware_version: None,
            peq_slot: if raw_slot == 240 { 160 } else { raw_slot },
            peq_enabled,
            global_gain_db,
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
        })
    }

    fn apply_peq_ram(
        &self,
        path: &str,
        _slot: u8,
        global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        let ch = SerialChannel::open_path(path, FIIO_SERIAL_BAUD)?;
        let [g_hi, g_lo] = encode_fiio_serial_gain(global_gain_db);
        let _ = fiio_serial_exchange(
            &ch,
            &build_fiio_serial_packet(FIIO_SET_H1, FIIO_SET_H2, CMD_GLOBAL_GAIN, &[g_hi, g_lo]),
        )?;
        for (i, band) in bands.iter().take(10).enumerate() {
            let pkt = build_fiio_serial_band_write(i as u8, band);
            let _ = fiio_serial_exchange(&ch, &pkt)?;
        }
        Ok(())
    }

    fn commit_peq_flash(&self, path: &str, slot: u8, _enabled: bool) -> Result<(), String> {
        let raw_slot = if slot == 0 { 160 } else { slot };
        let ch = SerialChannel::open_path(path, FIIO_SERIAL_BAUD)?;
        let _ = fiio_serial_exchange(
            &ch,
            &build_fiio_serial_packet(FIIO_SET_H1, FIIO_SET_H2, CMD_SAVE_TO_DEVICE, &[raw_slot]),
        )?;
        Ok(())
    }

    fn set_peq_enabled(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        let raw_slot = if slot == 0 { 160 } else { slot };
        let ch = SerialChannel::open_path(path, FIIO_SERIAL_BAUD)?;
        let _ = fiio_serial_exchange(
            &ch,
            &build_fiio_serial_packet(
                FIIO_SET_H1,
                FIIO_SET_H2,
                CMD_EQ_SWITCH,
                &[u8::from(enabled)],
            ),
        )?;
        if enabled {
            let _ = fiio_serial_exchange(
                &ch,
                &build_fiio_serial_packet(
                    FIIO_SET_H1,
                    FIIO_SET_H2,
                    CMD_PRESET_SWITCH,
                    &[raw_slot],
                ),
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_serial(vid: u16, pid: u16, mfg: &str, prod: &str) -> HidDeviceInfo {
        HidDeviceInfo {
            path: "serial://COM7".to_string(),
            transport: TransportKind::Serial,
            vid,
            pid,
            version: 0,
            manufacturer: Some(mfg.to_string()),
            product: Some(prod.to_string()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0,
            usage: 0,
            input_report_len: 0,
            output_report_len: 0,
            feature_report_len: 0,
            input_report_ids: Vec::new(),
            output_report_ids: Vec::new(),
        }
    }

    #[test]
    fn jds_describe_and_update_json_roundtrip() {
        let sample = r#"{
            "Configuration": {
                "DSP": {
                    "Headphone": {
                        "Preamp": { "Gain": { "Current": -3.5 } },
                        "Lowshelf 1": { "Frequency": { "Current": 105 }, "Gain": { "Current": 4.2 }, "Q": { "Current": 0.71 }, "Type": { "Current": "LOWSHELF" } },
                        "Peaking 1": { "Frequency": { "Current": 250 }, "Gain": { "Current": -2.0 }, "Q": { "Current": 1.4 }, "Type": { "Current": "PEAKING" } },
                        "Highshelf 1": { "Frequency": { "Current": 8000 }, "Gain": { "Current": 1.5 }, "Q": { "Current": 0.707 }, "Type": { "Current": "HIGHSHELF" } }
                    }
                }
            }
        }"#;
        let (preamp, bands) = parse_jds_describe_json(sample, 0).unwrap();
        assert!((preamp - (-3.5)).abs() < 0.01);
        assert_eq!(bands.len(), 10);
        assert_eq!(bands[0].filter_type, FilterType::LSQ);
        assert!((bands[0].gain - 4.2).abs() < 0.01);
        assert_eq!(bands[1].filter_type, FilterType::PK);
        assert!((bands[1].freq - 250.0).abs() < 0.1);
        assert_eq!(bands[9].filter_type, FilterType::HSQ);

        let tx = build_jds_update_cmd(0, &bands, preamp);
        assert_eq!(*tx.last().unwrap(), 0);
        let parsed: Value = serde_json::from_slice(&tx[..tx.len() - 1]).unwrap();
        assert_eq!(parsed["Action"], "Update");
        assert_eq!(parsed["Configuration"]["DSP"]["Headphone"]["Lowshelf 1"]["Type"], "LOWSHELF");
        assert_eq!(parsed["Configuration"]["DSP"]["Headphone"]["Peaking 1"]["Frequency"], 250);
    }

    #[test]
    fn fiio_serial_rejects_generic_ch340_and_encodes_bands_cleanly() {
        let generic_wch = mock_serial(0x1A86, 0x55D3, "wch.cn", "USB-ENHANCED-SERIAL CH343");
        assert!(!is_fiio_usb_serial(&generic_wch));

        let generic_ch340 = mock_serial(0x1A86, 0x7523, "FiiO", "FiiO Audio DSP");
        assert!(!is_fiio_usb_serial(&generic_ch340));

        let real_fiio = mock_serial(0x1A86, 0x55D3, "FiiO", "FiiO Audio DSP");
        assert!(is_fiio_usb_serial(&real_fiio));

        let band = PeqBand {
            index: 3,
            enabled: true,
            filter_type: FilterType::LSQ,
            freq: 1250.0,
            gain: -4.5,
            q: 2.35,
        };
        let pkt = build_fiio_serial_band_write(3, &band);
        assert_eq!(pkt[0], FIIO_SET_H1);
        assert_eq!(pkt[1], FIIO_SET_H2);
        assert_eq!(pkt[4], CMD_FILTER_PARAMS);
        assert_eq!(pkt[5], 8);
        assert_eq!(*pkt.last().unwrap(), FIIO_END);

        let mut echo = pkt.clone();
        echo[0] = FIIO_GET_H1;
        echo[1] = FIIO_GET_H2;
        let decoded = parse_fiio_serial_band_response(3, &echo).unwrap();
        assert!((decoded.freq - 1250.0).abs() < 0.5);
        assert!((decoded.gain - (-4.5)).abs() < 0.05);
        assert!((decoded.q - 2.35).abs() < 0.01);
        assert_eq!(decoded.filter_type, FilterType::LSQ);
    }
}
