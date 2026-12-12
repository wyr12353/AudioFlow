//! Classic Bluetooth SPP EQ drivers (P4b + P5):
//! 1. **Tanchjim Rita** (standard SPP UUID, 9600 baud, 12-band ±15 dB)
//! 2. **Moondrop Edge ANC** (standard SPP UUID, 115200 baud, 5-band ±12 dB, shifted-gain encoding)
//! 3. **EarFun Tune Pro** (standard SPP UUID, 115200 baud, 10-band ±12 dB, **WRITE-ONLY**)
//! 4. **Edifier W830NB** (standard SPP UUID, 115200 baud, 4-band ±6 dB, **WRITE-ONLY**)
//! 5. **FiiO EH11 / EH13** (standard SPP UUID, 115200 baud, 10-band ±20 dB, `F1 10` framing)
//! 6. **Nothing Headphone (1)** (private SPP UUID `aeac4a03-dff5-498f-843a-34487cf133eb`,
//!    8-band ±12 dB, slots 0–3 read-only, only slot 5 Custom writable)
//!
//! All COM ports are resolved dynamically at open time via `serial_io::SerialChannel::open_path`
//! using `(bt_service_uuid, bluetooth_device_name)` — COM numbers are never persisted.

use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use crate::drivers::serial_io::{SerialChannel, NOTHING_SPP_UUID, STANDARD_SPP_UUID};
use crate::drivers::{DacDriver, HidDeviceInfo, TransportKind};
use crate::model::{
    default_band_freq, DriverCapabilities, FilterType, HardwareState, PeqBand,
};

fn is_standard_spp(hid: &HidDeviceInfo) -> bool {
    hid.transport == TransportKind::BluetoothSpp
        && hid
            .bt_service_uuid
            .as_deref()
            .map(|u| u.eq_ignore_ascii_case(STANDARD_SPP_UUID))
            .unwrap_or(false)
}

#[allow(clippy::too_many_arguments)]
fn spp_caps(
    id: &str,
    name: &str,
    scheme: &str,
    peq_bands: u8,
    gain_min: f32,
    gain_max: f32,
    q_max: f32,
    filter_types: Vec<FilterType>,
    has_peq_toggle: bool,
    has_global_gain: bool,
    write_only: bool,
) -> DriverCapabilities {
    DriverCapabilities {
        driver_id: id.to_string(),
        driver_name: name.to_string(),
        scheme_label: Some(scheme.to_string()),
        peq_bands,
        peq_gain_min: gain_min,
        peq_gain_max: gain_max,
        peq_q_max: Some(q_max),
        filter_types,
        supports_ram_preview: true,
        has_peq_toggle,
        has_global_gain,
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
        write_only,
        instant_commit: true,
    }
}

// ── 1. Tanchjim Rita (9600 baud, 12-band ±15 dB) ──────────────────────────────

const RITA_BAUD: u32 = 9_600;
const RITA_NUM_BANDS: usize = 12;
const RITA_CMD_GET_ALL_EQ: [u8; 5] = [0xFF, 0xA1, 0x01, 0x0B, 0xAA];
const RITA_SET_EQ_HEADER: [u8; 5] = [0xFF, 0xA1, 0x56, 0x2B, 0x0C];
const RITA_EQ_RESPONSE_LEN: usize = 89;

pub fn encode_rita_band(band: &PeqBand) -> [u8; 7] {
    let eff_gain = if band.enabled {
        band.gain.clamp(-15.0, 15.0)
    } else {
        0.0
    };
    let g_bytes = ((eff_gain * 100.0).round() as i16).to_be_bytes();
    let f_bytes = (band.freq.clamp(20.0, 20000.0).round() as u16).to_be_bytes();
    let q_bytes = ((band.q.clamp(0.1, 20.0) * 100.0).round().max(1.0) as u16).to_be_bytes();
    [
        0x01, g_bytes[0], g_bytes[1], f_bytes[0], f_bytes[1], q_bytes[0], q_bytes[1],
    ]
}

pub fn decode_rita_band(index: u8, bytes: &[u8]) -> Option<PeqBand> {
    if bytes.len() < 7 {
        return None;
    }
    let gain = i16::from_be_bytes([bytes[1], bytes[2]]) as f32 / 100.0;
    let freq = u16::from_be_bytes([bytes[3], bytes[4]]) as f32;
    let q = (u16::from_be_bytes([bytes[5], bytes[6]]) as f32 / 100.0).max(0.1);
    Some(PeqBand {
        index,
        enabled: true,
        filter_type: FilterType::PK,
        freq: freq.clamp(20.0, 20000.0),
        gain: gain.clamp(-15.0, 15.0),
        q,
    })
}

pub fn build_rita_write_packet(bands: &[PeqBand]) -> Vec<u8> {
    let mut pkt = Vec::with_capacity(90);
    pkt.extend_from_slice(&RITA_SET_EQ_HEADER);
    for i in 0..RITA_NUM_BANDS {
        let b = bands.get(i).cloned().unwrap_or(PeqBand {
            index: i as u8,
            enabled: true,
            filter_type: FilterType::PK,
            freq: default_band_freq(i, RITA_NUM_BANDS),
            gain: 0.0,
            q: 1.0,
        });
        pkt.extend_from_slice(&encode_rita_band(&b));
    }
    pkt.push(0xAA);
    pkt
}

pub fn extract_rita_response(buf: &[u8]) -> Option<&[u8]> {
    for i in 0..buf.len().saturating_sub(3) {
        if buf[i] == 0xFF && buf[i + 1] == 0xA2 {
            let len = buf[i + 2] as usize;
            let total = 3 + len;
            if buf.len() >= i + total {
                return Some(&buf[i..i + total]);
            }
        }
    }
    None
}

pub fn parse_rita_eq_response(resp: &[u8]) -> Result<Vec<PeqBand>, String> {
    if resp.len() < RITA_EQ_RESPONSE_LEN || resp[0] != 0xFF || resp[1] != 0xA2 || resp[3] != 0x0B {
        return Err(format!(
            "Tanchjim Rita: invalid EQ response ({} bytes)",
            resp.len()
        ));
    }
    let mut bands = Vec::with_capacity(RITA_NUM_BANDS);
    for i in 0..RITA_NUM_BANDS {
        let off = 5 + i * 7;
        let b = decode_rita_band(i as u8, &resp[off..off + 7])
            .ok_or_else(|| format!("Tanchjim Rita: truncated band {i}"))?;
        bands.push(b);
    }
    Ok(bands)
}

pub struct TanchjimRitaDriver;

impl TanchjimRitaDriver {
    pub fn new() -> Self {
        Self
    }
}

impl Default for TanchjimRitaDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl DacDriver for TanchjimRitaDriver {
    fn id(&self) -> &'static str {
        "tanchjim_rita"
    }

    fn display_name(&self) -> &'static str {
        "Tanchjim Rita (Bluetooth SPP)"
    }

    fn transport(&self) -> TransportKind {
        TransportKind::BluetoothSpp
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if !is_standard_spp(hid) {
            return None;
        }
        let prod = hid.product.as_deref().unwrap_or("").to_ascii_uppercase();
        if !prod.contains("RITA") {
            return None;
        }
        Some(spp_caps(
            self.id(),
            self.display_name(),
            "Bluetooth SPP 9600 · 12B PEQ",
            RITA_NUM_BANDS as u8,
            -15.0,
            15.0,
            20.0,
            vec![FilterType::PK],
            false,
            false,
            false,
        ))
    }

    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let ch = SerialChannel::open_path(path, RITA_BAUD)?;
        ch.write_all(&RITA_CMD_GET_ALL_EQ)?;
        let raw = ch.read_until_pred(5000, |b| extract_rita_response(b).is_some())?;
        let frame = extract_rita_response(&raw)
            .ok_or_else(|| "Tanchjim Rita: timed out waiting for EQ response".to_string())?;
        let bands = parse_rita_eq_response(frame)?;
        Ok(HardwareState {
            firmware_version: None,
            peq_slot: 0,
            peq_enabled: true,
            global_gain_db: 0.0,
            bands,
            gain_mode: None,
            dac_filter: None,
            dac_work_mode: None,
            dac_balance: None,
            mic_gain_db: None,
            led_enabled: None,
        })
    }

    fn apply_peq_ram(
        &self,
        path: &str,
        _slot: u8,
        _global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        let ch = SerialChannel::open_path(path, RITA_BAUD)?;
        ch.write_all(&build_rita_write_packet(bands))
    }

    fn commit_peq_flash(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Ok(())
    }

    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Ok(())
    }
}

// ── 2. Moondrop Edge ANC (115200 baud, 5-band ±12 dB, shifted-gain encoding) ──

const EDGE_BAUD: u32 = 115_200;
const EDGE_NUM_BANDS: usize = 5;
const EDGE_DIR_TX: u8 = 0x0A;
const EDGE_DIR_RX: u8 = 0x0B;
const EDGE_CMD_ENABLE: u8 = 0x03;
const EDGE_CMD_QUERY: u8 = 0x05;
const EDGE_CMD_SET: u8 = 0x06;

pub fn build_edge_packet(cmd: u8, payload: &[u8]) -> Vec<u8> {
    let len = payload.len() as u16;
    let mut pkt = Vec::with_capacity(8 + payload.len());
    pkt.extend_from_slice(&[
        0xFF,
        0x04,
        (len >> 8) as u8,
        (len & 0xFF) as u8,
        0x00,
        0x1D,
        EDGE_DIR_TX,
        cmd,
    ]);
    pkt.extend_from_slice(payload);
    pkt
}

/// Encode 5 bands using Moondrop Edge's shifted-gain layout:
/// - `[0x00, 0x04]` count header
/// - Band 0 (7B): `[0x00, 0x00, f0_hi, f0_lo, q0_hi, q0_lo, 0x00]`
/// - Bands 1..3 (7B): `[g_{i-1}_hi, g_{i-1}_lo, fi_hi, fi_lo, qi_hi, qi_lo, 0x00]`
/// - Band 4 (6B, no type byte): `[g_3_hi, g_3_lo, f4_hi, f4_lo, q4_hi, q4_lo]`
/// - Tail (3B): `[g_4_hi, g_4_lo, 0x00]`
pub fn encode_edge_eq_payload(bands: &[PeqBand]) -> Vec<u8> {
    let mut norm = Vec::with_capacity(EDGE_NUM_BANDS);
    for i in 0..EDGE_NUM_BANDS {
        let b = bands.get(i).cloned().unwrap_or(PeqBand {
            index: i as u8,
            enabled: true,
            filter_type: FilterType::PK,
            freq: default_band_freq(i, EDGE_NUM_BANDS),
            gain: 0.0,
            q: 1.0,
        });
        let eff_gain = if b.enabled {
            b.gain.clamp(-12.0, 12.0)
        } else {
            0.0
        };
        norm.push((
            b.freq.clamp(20.0, 20000.0).round() as u16,
            (eff_gain * 60.0).round() as i16,
            (b.q.clamp(0.1, 15.9) * 4096.0).round().clamp(1.0, 65535.0) as u16,
        ));
    }

    let mut payload = Vec::with_capacity(39);
    payload.extend_from_slice(&[0x00, 0x04]);

    let (f0, _, q0) = norm[0];
    payload.extend_from_slice(&[0x00, 0x00]);
    payload.extend_from_slice(&f0.to_be_bytes());
    payload.extend_from_slice(&q0.to_be_bytes());
    payload.push(0x00);

    for i in 1..4 {
        let (_, prev_g, _) = norm[i - 1];
        let (f, _, q) = norm[i];
        payload.extend_from_slice(&prev_g.to_be_bytes());
        payload.extend_from_slice(&f.to_be_bytes());
        payload.extend_from_slice(&q.to_be_bytes());
        payload.push(0x00);
    }

    let (_, g3, _) = norm[3];
    let (f4, g4, q4) = norm[4];
    payload.extend_from_slice(&g3.to_be_bytes());
    payload.extend_from_slice(&f4.to_be_bytes());
    payload.extend_from_slice(&q4.to_be_bytes());

    payload.extend_from_slice(&g4.to_be_bytes());
    payload.push(0x00);
    payload
}

pub fn decode_edge_eq_payload(payload: &[u8]) -> Result<Vec<PeqBand>, String> {
    if payload.len() < 38 {
        return Err(format!(
            "Moondrop Edge: EQ payload too short ({} bytes, need >= 38)",
            payload.len()
        ));
    }
    let band_data = &payload[2..];
    let offsets = [0usize, 7, 14, 21, 28];

    let mut freqs = [1000.0f32; EDGE_NUM_BANDS];
    let mut qs = [1.0f32; EDGE_NUM_BANDS];
    let mut gains = [0.0f32; EDGE_NUM_BANDS];

    for i in 0..EDGE_NUM_BANDS {
        let off = offsets[i];
        freqs[i] = u16::from_be_bytes([band_data[off + 2], band_data[off + 3]]) as f32;
        qs[i] = (u16::from_be_bytes([band_data[off + 4], band_data[off + 5]]) as f32 / 4096.0)
            .max(0.1);
    }

    for i in 0..4 {
        let next_off = offsets[i + 1];
        let raw = i16::from_be_bytes([band_data[next_off], band_data[next_off + 1]]);
        gains[i] = raw as f32 / 60.0;
    }
    gains[4] = i16::from_be_bytes([band_data[34], band_data[35]]) as f32 / 60.0;

    Ok((0..EDGE_NUM_BANDS)
        .map(|i| PeqBand {
            index: i as u8,
            enabled: true,
            filter_type: FilterType::PK,
            freq: freqs[i].clamp(20.0, 20000.0),
            gain: (gains[i] * 100.0).round() / 100.0,
            q: (qs[i] * 1000.0).round() / 1000.0,
        })
        .collect())
}

pub struct MoondropEdgeDriver;

impl MoondropEdgeDriver {
    pub fn new() -> Self {
        Self
    }
}

impl Default for MoondropEdgeDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl DacDriver for MoondropEdgeDriver {
    fn id(&self) -> &'static str {
        "moondrop_edge"
    }

    fn display_name(&self) -> &'static str {
        "Moondrop Edge (Bluetooth SPP)"
    }

    fn transport(&self) -> TransportKind {
        TransportKind::BluetoothSpp
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if !is_standard_spp(hid) {
            return None;
        }
        let prod = hid.product.as_deref().unwrap_or("").to_ascii_uppercase();
        if !(prod.contains("MOONDROP") && prod.contains("EDGE")) {
            return None;
        }
        Some(spp_caps(
            self.id(),
            self.display_name(),
            "Bluetooth SPP · 5B PEQ",
            EDGE_NUM_BANDS as u8,
            -12.0,
            12.0,
            15.9,
            vec![FilterType::PK],
            true,
            false,
            false,
        ))
    }

    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let ch = SerialChannel::open_path(path, EDGE_BAUD)?;
        ch.write_all(&build_edge_packet(EDGE_CMD_QUERY, &[0x00, 0x04]))?;
        let resp = ch.read_until_pred(4000, |buf| {
            if buf.len() >= 8 && buf[0] == 0xFF && buf[6] == EDGE_DIR_RX && buf[7] == EDGE_CMD_QUERY
            {
                let plen = u16::from_be_bytes([buf[2], buf[3]]) as usize;
                buf.len() >= 8 + plen
            } else {
                false
            }
        })?;
        if resp.len() <= 8 || resp[6] != EDGE_DIR_RX || resp[7] != EDGE_CMD_QUERY {
            return Err("Moondrop Edge: no valid EQ query response".to_string());
        }
        let bands = decode_edge_eq_payload(&resp[8..])?;
        Ok(HardwareState {
            firmware_version: None,
            peq_slot: 0,
            peq_enabled: true,
            global_gain_db: 0.0,
            bands,
            gain_mode: None,
            dac_filter: None,
            dac_work_mode: None,
            dac_balance: None,
            mic_gain_db: None,
            led_enabled: None,
        })
    }

    fn apply_peq_ram(
        &self,
        path: &str,
        _slot: u8,
        _global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        let ch = SerialChannel::open_path(path, EDGE_BAUD)?;
        let payload = encode_edge_eq_payload(bands);
        ch.write_all(&build_edge_packet(EDGE_CMD_SET, &payload))
    }

    fn commit_peq_flash(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Ok(())
    }

    fn set_peq_enabled(&self, path: &str, _slot: u8, enabled: bool) -> Result<(), String> {
        let ch = SerialChannel::open_path(path, EDGE_BAUD)?;
        ch.write_all(&build_edge_packet(EDGE_CMD_ENABLE, &[u8::from(enabled)]))
    }
}

// ── 3. EarFun Tune Pro (115200 baud, 10-band ±12 dB, WRITE-ONLY) ──────────────

const EARFUN_BAUD: u32 = 115_200;
const EARFUN_STANDARD_FREQS: [f32; 10] = [
    31.5, 63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

pub fn build_earfun_band_packet(band_num_1based: u8, freq_hz: f32, gain_db: f32) -> [u8; 16] {
    let f_raw = ((freq_hz.clamp(20.0, 20000.0) * 3.0).round() as u16).to_be_bytes();
    let g_raw = ((gain_db.clamp(-12.0, 12.0) * 100.0 / 3.0).round() as i16).to_be_bytes();
    let payload: [u8; 10] = [
        0x0A,
        band_num_1based.clamp(1, 10),
        0xFE,
        0x20,
        f_raw[0],
        f_raw[1],
        g_raw[0],
        g_raw[1],
        0x0B,
        0x33,
    ];
    let sum: u32 = payload.iter().map(|&b| b as u32).sum();
    let checksum = ((payload[0] as u32 + sum) & 0xFF) as u8;

    let mut pkt = [0u8; 16];
    pkt[0] = 0xEF;
    pkt[1] = 0x20;
    pkt[2] = 0x95;
    pkt[3] = 0x0A;
    pkt[4..14].copy_from_slice(&payload);
    pkt[14] = checksum;
    pkt[15] = 0xFE;
    pkt
}

pub struct EarFunTuneProDriver;

impl EarFunTuneProDriver {
    pub fn new() -> Self {
        Self
    }
}

impl Default for EarFunTuneProDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl DacDriver for EarFunTuneProDriver {
    fn id(&self) -> &'static str {
        "earfun_spp"
    }

    fn display_name(&self) -> &'static str {
        "EarFun Tune Pro (Bluetooth SPP)"
    }

    fn transport(&self) -> TransportKind {
        TransportKind::BluetoothSpp
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if !is_standard_spp(hid) {
            return None;
        }
        let prod = hid.product.as_deref().unwrap_or("").to_ascii_uppercase();
        if !(prod.contains("EARFUN") && prod.contains("TUNE")) {
            return None;
        }
        Some(spp_caps(
            self.id(),
            self.display_name(),
            "Bluetooth SPP · 10B Write-Only",
            10,
            -12.0,
            12.0,
            10.0,
            vec![FilterType::PK],
            false,
            false,
            true,
        ))
    }

    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        // WRITE-ONLY (§6.4): NEVER send a read command to EarFun Tune Pro.
        let bands = EARFUN_STANDARD_FREQS
            .iter()
            .enumerate()
            .map(|(i, &freq)| PeqBand {
                index: i as u8,
                enabled: true,
                filter_type: FilterType::PK,
                freq,
                gain: 0.0,
                q: 1.0,
            })
            .collect();
        Ok(HardwareState {
            firmware_version: None,
            peq_slot: 0,
            peq_enabled: true,
            global_gain_db: 0.0,
            bands,
            gain_mode: None,
            dac_filter: None,
            dac_work_mode: None,
            dac_balance: None,
            mic_gain_db: None,
            led_enabled: None,
        })
    }

    fn apply_peq_ram(
        &self,
        path: &str,
        _slot: u8,
        _global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        let ch = SerialChannel::open_path(path, EARFUN_BAUD)?;
        for (i, &default_freq) in EARFUN_STANDARD_FREQS.iter().enumerate() {
            let (freq, gain) = bands
                .get(i)
                .map(|b| (b.freq, if b.enabled { b.gain } else { 0.0 }))
                .unwrap_or((default_freq, 0.0));
            let pkt = build_earfun_band_packet((i + 1) as u8, freq, gain);
            ch.write_all(&pkt)?;
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    fn commit_peq_flash(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Ok(())
    }

    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Ok(())
    }
}

// ── 4. Edifier W830NB (115200 baud, 4-band ±6 dB, WRITE-ONLY) ─────────────────

const EDIFIER_BAUD: u32 = 115_200;
const EDIFIER_BAND_IDS: [u8; 4] = [0xA5, 0xA4, 0xA7, 0xA6];
const EDIFIER_DEFAULT_FREQS: [f32; 4] = [100.0, 500.0, 2000.0, 8000.0];

const EDIFIER_FREQ_TABLE: [(u16, [u8; 2]); 21] = [
    (20, [0xA5, 0xB1]),
    (50, [0xA5, 0x97]),
    (75, [0xA5, 0xEE]),
    (76, [0xA5, 0xE9]),
    (77, [0xA5, 0xE8]),
    (100, [0xA5, 0xC1]),
    (150, [0xA5, 0x33]),
    (175, [0xA5, 0x0A]),
    (200, [0xA5, 0x6D]),
    (400, [0xA4, 0x35]),
    (500, [0xA4, 0x51]),
    (1000, [0xA6, 0x4D]),
    (1500, [0xA0, 0x79]),
    (2000, [0xA2, 0x75]),
    (3000, [0xAE, 0x1D]),
    (3078, [0xA9, 0xA3]),
    (4000, [0xAA, 0x05]),
    (5000, [0xB6, 0x2D]),
    (6000, [0xB2, 0xD5]),
    (8000, [0xBA, 0xE5]),
    (10000, [0x82, 0xB5]),
];

pub fn encode_edifier_freq(freq_hz: f32) -> [u8; 2] {
    let mut best = EDIFIER_FREQ_TABLE[0];
    let mut best_diff = (best.0 as f32 - freq_hz).abs();
    for entry in &EDIFIER_FREQ_TABLE[1..] {
        let diff = (entry.0 as f32 - freq_hz).abs();
        if diff < best_diff {
            best = *entry;
            best_diff = diff;
        }
    }
    best.1
}

pub fn build_edifier_band_packet(band_idx: usize, freq_hz: f32, gain_db: f32, q: f32) -> [u8; 12] {
    let band_id = EDIFIER_BAND_IDS[band_idx.min(3)];
    let [fb2, fb3] = encode_edifier_freq(freq_hz);
    let gain_byte = ((0xA9 as f32) + gain_db.clamp(-6.0, 6.0) * 4.0).round() as i32 as u8;
    let q_byte = ((0x95 as f32) + q.clamp(0.5, 5.0) * 14.0).round() as i32 as u8;

    let mut pkt = [
        0xAA, 0xEC, 0x44, 0x00, 0x06, band_id, 0xA5, fb2, fb3, gain_byte, q_byte, 0x00,
    ];
    pkt[11] = pkt[..11].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    pkt
}

pub struct EdifierSppDriver;

impl EdifierSppDriver {
    pub fn new() -> Self {
        Self
    }
}

impl Default for EdifierSppDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl DacDriver for EdifierSppDriver {
    fn id(&self) -> &'static str {
        "edifier_spp"
    }

    fn display_name(&self) -> &'static str {
        "Edifier W830NB (Bluetooth SPP)"
    }

    fn transport(&self) -> TransportKind {
        TransportKind::BluetoothSpp
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if !is_standard_spp(hid) {
            return None;
        }
        let prod = hid.product.as_deref().unwrap_or("").to_ascii_uppercase();
        if !(prod.contains("EDIFIER") && (prod.contains("W830NB") || prod.contains("830NB"))) {
            return None;
        }
        Some(spp_caps(
            self.id(),
            self.display_name(),
            "Bluetooth SPP · 4B Write-Only",
            4,
            -6.0,
            6.0,
            5.0,
            vec![FilterType::PK],
            false,
            false,
            true,
        ))
    }

    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        // WRITE-ONLY (§6.4): NEVER send a read command to Edifier W830NB.
        let bands = EDIFIER_DEFAULT_FREQS
            .iter()
            .enumerate()
            .map(|(i, &freq)| PeqBand {
                index: i as u8,
                enabled: true,
                filter_type: FilterType::PK,
                freq,
                gain: 0.0,
                q: 1.4,
            })
            .collect();
        Ok(HardwareState {
            firmware_version: None,
            peq_slot: 0,
            peq_enabled: true,
            global_gain_db: 0.0,
            bands,
            gain_mode: None,
            dac_filter: None,
            dac_work_mode: None,
            dac_balance: None,
            mic_gain_db: None,
            led_enabled: None,
        })
    }

    fn apply_peq_ram(
        &self,
        path: &str,
        _slot: u8,
        _global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        let ch = SerialChannel::open_path(path, EDIFIER_BAUD)?;
        for (i, &default_freq) in EDIFIER_DEFAULT_FREQS.iter().enumerate() {
            let (freq, gain, q) = bands
                .get(i)
                .map(|b| (b.freq, if b.enabled { b.gain } else { 0.0 }, b.q))
                .unwrap_or((default_freq, 0.0, 1.4));
            let pkt = build_edifier_band_packet(i, freq, gain, q);
            ch.write_all(&pkt)?;
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    fn commit_peq_flash(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Ok(())
    }

    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Ok(())
    }
}

// ── 5. FiiO EH11 / EH13 (115200 baud, 10-band ±20 dB, F1 10 framing) ─────────

const FIIO_SPP_BAUD: u32 = 115_200;
const FIIO_SPP_NUM_BANDS: usize = 10;

pub fn build_fiio_spp_packet(cmd1: u8, cmd2: u8, payload: &[u8]) -> Vec<u8> {
    let total = (7 + payload.len()) as u16;
    let mut pkt = Vec::with_capacity(total as usize);
    pkt.extend_from_slice(&[
        0xF1,
        0x10,
        (total >> 8) as u8,
        (total & 0xFF) as u8,
        cmd1,
        cmd2,
    ]);
    pkt.extend_from_slice(payload);
    pkt.push(0xFF);
    pkt
}

pub fn build_fiio_spp_band_write(band_idx: u8, band: &PeqBand) -> Vec<u8> {
    let eff_gain = if band.enabled {
        band.gain.clamp(-20.0, 20.0)
    } else {
        0.0
    };
    let g = ((eff_gain * 10.0).round() as i16).to_be_bytes();
    let f = (band.freq.clamp(20.0, 20000.0).round() as u16).to_be_bytes();
    let q = ((band.q.clamp(0.1, 20.0) * 100.0).round() as u16).to_be_bytes();
    let ft = match band.filter_type {
        FilterType::LSQ => 1u8,
        FilterType::HSQ => 2u8,
        _ => 0u8,
    };
    build_fiio_spp_packet(
        0x13,
        0x0D,
        &[0x01, band_idx, band_idx, g[0], g[1], f[0], f[1], q[0], q[1], ft],
    )
}

pub fn parse_fiio_spp_eq_response(data: &[u8]) -> Result<Vec<PeqBand>, String> {
    if data.len() < 80 || data[0] != 0xF1 || data[1] != 0x10 || data[4] != 0x03 || data[5] != 0x0D
    {
        return Err(format!("FiiO SPP: invalid EQ response ({} bytes)", data.len()));
    }
    let mut bands = Vec::with_capacity(FIIO_SPP_NUM_BANDS);
    for i in 0..FIIO_SPP_NUM_BANDS {
        let o = 9 + i * 7;
        let gain = i16::from_be_bytes([data[o], data[o + 1]]) as f32 / 10.0;
        let freq = u16::from_be_bytes([data[o + 2], data[o + 3]]) as f32;
        let q = (u16::from_be_bytes([data[o + 4], data[o + 5]]) as f32 / 100.0).max(0.1);
        let filter_type = match data[o + 6] {
            1 => FilterType::LSQ,
            2 => FilterType::HSQ,
            _ => FilterType::PK,
        };
        bands.push(PeqBand {
            index: i as u8,
            enabled: true,
            filter_type,
            freq: freq.clamp(20.0, 20000.0),
            gain: gain.clamp(-20.0, 20.0),
            q,
        });
    }
    Ok(bands)
}

fn fiio_spp_exchange(ch: &SerialChannel, tx: &[u8], timeout_ms: u64) -> Result<Vec<u8>, String> {
    ch.write_all(tx)?;
    ch.read_until_pred(timeout_ms, |buf| {
        if buf.len() >= 4 && buf[0] == 0xF1 && buf[1] == 0x10 {
            let expected = u16::from_be_bytes([buf[2], buf[3]]) as usize;
            expected >= 7 && buf.len() >= expected
        } else {
            false
        }
    })
}

pub struct FiioSppDriver;

impl FiioSppDriver {
    pub fn new() -> Self {
        Self
    }
}

impl Default for FiioSppDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl DacDriver for FiioSppDriver {
    fn id(&self) -> &'static str {
        "fiio_spp"
    }

    fn display_name(&self) -> &'static str {
        "FiiO EH11/EH13 (Bluetooth SPP)"
    }

    fn transport(&self) -> TransportKind {
        TransportKind::BluetoothSpp
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if !is_standard_spp(hid) {
            return None;
        }
        let prod = hid.product.as_deref().unwrap_or("").to_ascii_uppercase();
        if !(prod.contains("EH11") || prod.contains("EH13")) {
            return None;
        }
        Some(spp_caps(
            self.id(),
            self.display_name(),
            "Bluetooth SPP · 10B PEQ ±20dB",
            FIIO_SPP_NUM_BANDS as u8,
            -20.0,
            20.0,
            20.0,
            vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ],
            false,
            false,
            false,
        ))
    }

    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let ch = SerialChannel::open_path(path, FIIO_SPP_BAUD)?;
        let _ = fiio_spp_exchange(&ch, &build_fiio_spp_packet(0x00, 0x02, &[0x01]), 1000);
        let resp = fiio_spp_exchange(
            &ch,
            &build_fiio_spp_packet(0x03, 0x0D, &[0x01, 0x00, 0x09]),
            4000,
        )?;
        let bands = parse_fiio_spp_eq_response(&resp)?;
        Ok(HardwareState {
            firmware_version: None,
            peq_slot: 0,
            peq_enabled: true,
            global_gain_db: 0.0,
            bands,
            gain_mode: None,
            dac_filter: None,
            dac_work_mode: None,
            dac_balance: None,
            mic_gain_db: None,
            led_enabled: None,
        })
    }

    fn apply_peq_ram(
        &self,
        path: &str,
        _slot: u8,
        _global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        let ch = SerialChannel::open_path(path, FIIO_SPP_BAUD)?;
        for i in 0..FIIO_SPP_NUM_BANDS {
            let b = bands.get(i).cloned().unwrap_or(PeqBand {
                index: i as u8,
                enabled: true,
                filter_type: FilterType::PK,
                freq: default_band_freq(i, FIIO_SPP_NUM_BANDS),
                gain: 0.0,
                q: 0.72,
            });
            let pkt = build_fiio_spp_band_write(i as u8, &b);
            let _ = fiio_spp_exchange(&ch, &pkt, 1500);
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    fn commit_peq_flash(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Ok(())
    }

    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Ok(())
    }
}

// ── 6. Nothing Headphone (1) (Private SPP UUID, 8-band ±12 dB, Slot 5 only) ───

const NOTHING_BAUD: u32 = 115_200;
const NOTHING_NUM_BANDS: usize = 8;
const NOTHING_CMD_READ_EQ_MODE: u16 = 49183;
const NOTHING_CMD_READ_EQ_VALUES: u16 = 49229;
const NOTHING_CMD_SET_CUSTOM_EQ: u16 = 61520;
const NOTHING_RSP_EQ_MODE: u16 = 16415;
const NOTHING_RSP_EQ_VALUES: u16 = 16461;

pub const NOTHING_WRITABLE_HW_SLOT: u8 = 5;

pub fn nothing_crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &b in data {
        crc ^= b as u16;
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xA001;
            } else {
                crc >>= 1;
            }
        }
    }
    crc
}

pub fn build_nothing_packet(cmd: u16, op_id: u8, payload: &[u8]) -> Vec<u8> {
    let cmd_le = cmd.to_le_bytes();
    let mut frame = Vec::with_capacity(10 + payload.len());
    frame.extend_from_slice(&[
        0x55,
        0x60,
        0x01,
        cmd_le[0],
        cmd_le[1],
        payload.len() as u8,
        0x00,
        op_id,
    ]);
    frame.extend_from_slice(payload);
    let crc = nothing_crc16(&frame);
    frame.extend_from_slice(&crc.to_le_bytes());
    frame
}

pub fn encode_nothing_eq_payload(
    profile_idx: u8,
    bands: &[PeqBand],
    preamp_db: f32,
) -> Vec<u8> {
    let count = bands.len().min(NOTHING_NUM_BANDS);
    let mut out = Vec::with_capacity(6 + count * 13);
    out.push(profile_idx);
    out.push(count as u8);
    out.extend_from_slice(&preamp_db.clamp(-12.0, 12.0).to_le_bytes());
    for band in bands.iter().take(count) {
        let ft = match band.filter_type {
            FilterType::LSQ => 0u8,
            FilterType::HSQ => 2u8,
            _ => 1u8,
        };
        let eff_gain = if band.enabled {
            band.gain.clamp(-12.0, 12.0)
        } else {
            0.0
        };
        out.push(ft);
        out.extend_from_slice(&eff_gain.to_le_bytes());
        out.extend_from_slice(&band.freq.clamp(20.0, 20000.0).to_le_bytes());
        out.extend_from_slice(&band.q.clamp(0.1, 20.0).to_le_bytes());
    }
    out
}

pub fn parse_nothing_eq_values_frame(frame: &[u8]) -> Result<(f32, Vec<PeqBand>), String> {
    if frame.len() < 14 || frame[0] != 0x55 {
        return Err("Nothing: EQ values frame too short".to_string());
    }
    let cmd = u16::from_le_bytes([frame[3], frame[4]]);
    if cmd != NOTHING_RSP_EQ_VALUES {
        return Err(format!("Nothing: unexpected response command {cmd}"));
    }
    let num_bands = frame[9] as usize;
    let preamp = f32::from_le_bytes([frame[10], frame[11], frame[12], frame[13]]);
    let mut bands = Vec::with_capacity(num_bands);
    let mut off = 14usize;
    for i in 0..num_bands {
        if off + 13 > frame.len() {
            break;
        }
        let filter_type = match frame[off] {
            0 => FilterType::LSQ,
            2 => FilterType::HSQ,
            _ => FilterType::PK,
        };
        let gain = f32::from_le_bytes([frame[off + 1], frame[off + 2], frame[off + 3], frame[off + 4]]);
        let freq = f32::from_le_bytes([frame[off + 5], frame[off + 6], frame[off + 7], frame[off + 8]]);
        let q = f32::from_le_bytes([frame[off + 9], frame[off + 10], frame[off + 11], frame[off + 12]]);
        off += 13;
        bands.push(PeqBand {
            index: i as u8,
            enabled: true,
            filter_type,
            freq: freq.clamp(20.0, 20000.0),
            gain: (gain.clamp(-12.0, 12.0) * 100.0).round() / 100.0,
            q: (q.clamp(0.1, 20.0) * 100.0).round() / 100.0,
        });
    }
    Ok((preamp, bands))
}

/// Nothing Headphone (1) slots 0..3 are read-only built-in presets; ONLY slot 5 (Custom) is writable.
pub fn validate_nothing_writable_slot(hw_slot: u8) -> Result<(), String> {
    if hw_slot != NOTHING_WRITABLE_HW_SLOT {
        return Err(format!(
            "Nothing Headphone (1) 仅槽位 5 (Custom) 支持写入，预设槽 {hw_slot} 为只读"
        ));
    }
    Ok(())
}

pub struct NothingHeadphoneDriver {
    op_counter: AtomicU8,
}

impl Default for NothingHeadphoneDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl NothingHeadphoneDriver {
    pub fn new() -> Self {
        Self {
            op_counter: AtomicU8::new(1),
        }
    }

    fn next_op_id(&self) -> u8 {
        self.op_counter.fetch_add(1, Ordering::Relaxed)
    }

    fn exchange(&self, ch: &SerialChannel, cmd: u16, payload: &[u8]) -> Result<Vec<u8>, String> {
        let tx = build_nothing_packet(cmd, self.next_op_id(), payload);
        ch.write_all(&tx)?;
        ch.read_until_pred(3000, |buf| {
            if buf.len() >= 10 && buf[0] == 0x55 {
                let plen = buf[5] as usize;
                buf.len() >= 8 + plen + 2
            } else {
                false
            }
        })
    }
}

impl DacDriver for NothingHeadphoneDriver {
    fn id(&self) -> &'static str {
        "nothing_spp"
    }

    fn display_name(&self) -> &'static str {
        "Nothing Headphone (1) (Bluetooth SPP)"
    }

    fn transport(&self) -> TransportKind {
        TransportKind::BluetoothSpp
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if hid.transport != TransportKind::BluetoothSpp {
            return None;
        }
        let is_nothing_uuid = hid
            .bt_service_uuid
            .as_deref()
            .map(|u| u.eq_ignore_ascii_case(NOTHING_SPP_UUID))
            .unwrap_or(false);
        let prod = hid.product.as_deref().unwrap_or("").to_ascii_uppercase();
        if !is_nothing_uuid && !(prod.contains("NOTHING") && prod.contains("HEADPHONE")) {
            return None;
        }
        Some(spp_caps(
            self.id(),
            self.display_name(),
            "Bluetooth SPP (Private UUID) · 8B Custom Slot 5",
            NOTHING_NUM_BANDS as u8,
            -12.0,
            12.0,
            20.0,
            vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ],
            false,
            true,
            false,
        ))
    }

    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let ch = SerialChannel::open_path(path, NOTHING_BAUD)?;
        let mode_resp = self.exchange(&ch, NOTHING_CMD_READ_EQ_MODE, &[])?;
        let hw_slot = if mode_resp.len() >= 9
            && u16::from_le_bytes([mode_resp[3], mode_resp[4]]) == NOTHING_RSP_EQ_MODE
        {
            mode_resp[8]
        } else {
            NOTHING_WRITABLE_HW_SLOT
        };

        let (global_gain_db, bands) = if hw_slot == NOTHING_WRITABLE_HW_SLOT {
            let eq_resp = self.exchange(&ch, NOTHING_CMD_READ_EQ_VALUES, &[0x00])?;
            parse_nothing_eq_values_frame(&eq_resp)?
        } else {
            let flat = (0..NOTHING_NUM_BANDS)
                .map(|i| PeqBand {
                    index: i as u8,
                    enabled: false,
                    filter_type: FilterType::PK,
                    freq: default_band_freq(i, NOTHING_NUM_BANDS),
                    gain: 0.0,
                    q: 1.0,
                })
                .collect();
            (0.0, flat)
        };

        Ok(HardwareState {
            firmware_version: None,
            peq_slot: hw_slot,
            peq_enabled: true,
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

    fn apply_peq_ram(
        &self,
        path: &str,
        slot: u8,
        global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        validate_nothing_writable_slot(slot)?;
        let ch = SerialChannel::open_path(path, NOTHING_BAUD)?;
        let payload = encode_nothing_eq_payload(0, bands, global_gain_db);
        let resp = self.exchange(&ch, NOTHING_CMD_SET_CUSTOM_EQ, &payload)?;
        if resp.len() < 8 {
            return Err("Nothing Headphone (1): no ACK after writing Custom EQ".to_string());
        }
        Ok(())
    }

    fn commit_peq_flash(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Ok(())
    }

    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rita_12_band_packet_encode_and_parse_roundtrip() {
        let bands: Vec<PeqBand> = (0..12)
            .map(|i| PeqBand {
                index: i as u8,
                enabled: true,
                filter_type: FilterType::PK,
                freq: 50.0 * (i as f32 + 1.0),
                gain: (i as f32 - 5.5) * 2.0,
                q: 0.7 + i as f32 * 0.25,
            })
            .collect();
        let tx = build_rita_write_packet(&bands);
        assert_eq!(tx.len(), 90);
        assert_eq!(&tx[0..5], &[0xFF, 0xA1, 0x56, 0x2B, 0x0C]);
        assert_eq!(tx[89], 0xAA);

        let mut rx = vec![0xFF, 0xA2, 0x56, 0x0B, 0x0C];
        rx.extend_from_slice(&tx[5..89]);
        let extracted = extract_rita_response(&rx).unwrap();
        let decoded = parse_rita_eq_response(extracted).unwrap();
        assert_eq!(decoded.len(), 12);
        for i in 0..12 {
            assert!((decoded[i].freq - bands[i].freq).abs() < 1.0);
            assert!((decoded[i].gain - bands[i].gain).abs() < 0.02);
            assert!((decoded[i].q - bands[i].q).abs() < 0.02);
        }
    }

    #[test]
    fn moondrop_edge_shifted_gain_encoding_roundtrip() {
        let bands = vec![
            PeqBand { index: 0, enabled: true, filter_type: FilterType::PK, freq: 60.0, gain: 4.5, q: 0.8 },
            PeqBand { index: 1, enabled: true, filter_type: FilterType::PK, freq: 220.0, gain: -3.25, q: 1.5 },
            PeqBand { index: 2, enabled: true, filter_type: FilterType::PK, freq: 1000.0, gain: 0.0, q: 2.0 },
            PeqBand { index: 3, enabled: true, filter_type: FilterType::PK, freq: 3500.0, gain: -6.0, q: 3.2 },
            PeqBand { index: 4, enabled: true, filter_type: FilterType::PK, freq: 12000.0, gain: 2.5, q: 1.1 },
        ];
        let payload = encode_edge_eq_payload(&bands);
        assert_eq!(payload.len(), 39);
        assert_eq!(&payload[0..2], &[0x00, 0x04]);
        assert_eq!(&payload[2..4], &[0x00, 0x00]);
        assert_eq!(i16::from_be_bytes([payload[9], payload[10]]), 270);
        assert_eq!(i16::from_be_bytes([payload[36], payload[37]]), 150);

        let decoded = decode_edge_eq_payload(&payload).unwrap();
        assert_eq!(decoded.len(), 5);
        for i in 0..5 {
            assert!((decoded[i].freq - bands[i].freq).abs() < 1.0);
            assert!((decoded[i].gain - bands[i].gain).abs() < 0.03);
            assert!((decoded[i].q - bands[i].q).abs() < 0.01);
        }
    }

    #[test]
    fn earfun_packet_encoding_and_checksum() {
        let pkt = build_earfun_band_packet(1, 1000.0, -3.0);
        assert_eq!(&pkt[0..4], &[0xEF, 0x20, 0x95, 0x0A]);
        assert_eq!(pkt[5], 1);
        assert_eq!(u16::from_be_bytes([pkt[8], pkt[9]]), 3000);
        assert_eq!(i16::from_be_bytes([pkt[10], pkt[11]]), -100);
        assert_eq!(pkt[15], 0xFE);
        let sum: u32 = pkt[4..14].iter().map(|&b| b as u32).sum();
        assert_eq!(pkt[14], ((0x0Au32 + sum) & 0xFF) as u8);
    }

    #[test]
    fn edifier_packet_freq_snap_and_crc() {
        let pkt = build_edifier_band_packet(2, 1020.0, 2.5, 1.5);
        assert_eq!(&pkt[0..5], &[0xAA, 0xEC, 0x44, 0x00, 0x06]);
        assert_eq!(pkt[5], 0xA7);
        assert_eq!(pkt[6], 0xA5);
        assert_eq!(&pkt[7..9], &[0xA6, 0x4D]);
        assert_eq!(pkt[9], (0xA9u8).wrapping_add(10));
        assert_eq!(pkt[10], (0x95u8).wrapping_add(21));
        let expected_crc = pkt[..11].iter().fold(0u8, |a, &b| a.wrapping_add(b));
        assert_eq!(pkt[11], expected_crc);
    }

    #[test]
    fn fiio_spp_framing_and_10band_roundtrip() {
        let band = PeqBand {
            index: 4,
            enabled: true,
            filter_type: FilterType::HSQ,
            freq: 2400.0,
            gain: -8.5,
            q: 3.15,
        };
        let tx = build_fiio_spp_band_write(4, &band);
        assert_eq!(&tx[0..6], &[0xF1, 0x10, 0x00, 0x11, 0x13, 0x0D]);
        assert_eq!(*tx.last().unwrap(), 0xFF);

        let mut rx = vec![0xF1, 0x10, 0x00, 0x50, 0x03, 0x0D, 0x01, 0x00, 0x09];
        for _ in 0..10 {
            rx.extend_from_slice(&tx[9..16]);
        }
        rx.push(0xFF);
        assert_eq!(rx.len(), 80);
        let decoded = parse_fiio_spp_eq_response(&rx).unwrap();
        assert_eq!(decoded.len(), 10);
        assert!((decoded[0].gain - (-8.5)).abs() < 0.05);
        assert!((decoded[0].freq - 2400.0).abs() < 1.0);
        assert!((decoded[0].q - 3.15).abs() < 0.01);
        assert_eq!(decoded[0].filter_type, FilterType::HSQ);
    }

    #[test]
    fn nothing_crc16_float_roundtrip_and_readonly_slot_guard() {
        for ro_slot in [0u8, 1, 2, 3] {
            assert!(validate_nothing_writable_slot(ro_slot).is_err());
        }
        assert!(validate_nothing_writable_slot(5).is_ok());

        let bands = vec![
            PeqBand { index: 0, enabled: true, filter_type: FilterType::LSQ, freq: 80.0, gain: 3.5, q: 0.71 },
            PeqBand { index: 1, enabled: true, filter_type: FilterType::PK, freq: 1000.0, gain: -2.25, q: 1.41 },
            PeqBand { index: 2, enabled: true, filter_type: FilterType::HSQ, freq: 8000.0, gain: 1.75, q: 0.85 },
        ];
        let payload = encode_nothing_eq_payload(0, &bands, -3.5);
        let pkt = build_nothing_packet(NOTHING_RSP_EQ_VALUES, 7, &payload);
        assert_eq!(pkt[0], 0x55);
        assert_eq!(pkt[5] as usize, payload.len());
        let expected_crc = nothing_crc16(&pkt[..pkt.len() - 2]);
        assert_eq!(&pkt[pkt.len() - 2..], &expected_crc.to_le_bytes());

        let (preamp, decoded) = parse_nothing_eq_values_frame(&pkt).unwrap();
        assert!((preamp - (-3.5)).abs() < 0.01);
        assert_eq!(decoded.len(), 3);
        assert_eq!(decoded[0].filter_type, FilterType::LSQ);
        assert!((decoded[0].gain - 3.5).abs() < 0.02);
        assert_eq!(decoded[1].filter_type, FilterType::PK);
        assert!((decoded[1].gain - (-2.25)).abs() < 0.02);
        assert_eq!(decoded[2].filter_type, FilterType::HSQ);
    }
}
