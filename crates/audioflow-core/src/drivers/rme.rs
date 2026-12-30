//! RME ADI-2 DAC / Pro / 2/4 Pro USB-MIDI SysEx driver (P1).
//!
//! Verified against RME MIDITable v1.2 (2026-10-30) via `rme-adi2-linux`:
//! - Class-compliant USB-MIDI via built-in Windows `usbmidi.sys` (`winmm` `midiIn*`/`midiOut*`).
//! - User must enable `SETUP -> Options -> Device Mode / DSD -> MIDI Control = On`.
//! - SysEx: `F0 00 20 0D <dev_id> <cmd> <3-byte containers...> F7` (`dac=0x71`, `pro=0x72`, `pro24=0x73`).
//! - EQ edits apply and persist immediately (`instant_commit = true`).

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use crate::drivers::{DacDriver, HidDeviceInfo, TransportKind};
use crate::model::{
    default_band_freq, opt_i18n, opt_lit, DacFilter, DriverCapabilities, ExtraControlOption,
    ExtraControlSpec, FilterType, GainMode, HardwareState, PeqBand,
};
use crate::state::lock_unpoison;

pub const RME_VENDOR_SYSEX: [u8; 3] = [0x00, 0x20, 0x0D];
pub const RME_USB_VID: u16 = 0x2A39;

pub const DEV_ID_DAC: u8 = 0x71;
pub const DEV_ID_PRO: u8 = 0x72;
pub const DEV_ID_PRO24: u8 = 0x73;

pub const CMD_TO_REMOTE: u8 = 0x01;
pub const CMD_TO_DEVICE: u8 = 0x02;
pub const CMD_REQUEST: u8 = 0x03;

pub const ADDR_LINE_CH: u8 = 3;
pub const ADDR_LINE_EQ_L: u8 = 4;
pub const ADDR_LINE_EQ_R: u8 = 5;
pub const ADDR_PHONES_CH: u8 = 6;
pub const ADDR_PHONES_EQ_L: u8 = 7;
pub const ADDR_PHONES_EQ_R: u8 = 8;
pub const ADDR_PHONES34_CH: u8 = 9;
pub const ADDR_PHONES34_EQ_L: u8 = 10;
pub const ADDR_PHONES34_EQ_R: u8 = 11;
pub const ADDR_DEVICE: u8 = 12;

const CH_IDX_REF_LEVEL: u8 = 2; // Phones: 0=Lo-Power, 1=Hi-Power
const CH_IDX_AUTO_REF: u8 = 3; // 0=Off, 1=On
const CH_IDX_MONO: u8 = 4; // 0=Off, 1=On, 2=To Left
const CH_IDX_POLARITY: u8 = 7; // 0=Off, 1=Both, 2=Left, 3=Right
const CH_IDX_CROSSFEED: u8 = 8; // 0=Off, 1..5
const CH_IDX_DA_FILTER: u8 = 9; // 0=SD Sharp, 1=SD Slow, 2=Sharp, 3=Slow, 4=NOS, 5=SD LD
const CH_IDX_DUAL_EQ: u8 = 11;
const CH_IDX_BALANCE: u8 = 14; // -100..100 (0.01 steps)
const CH_IDX_DIM: u8 = 16; // 0=Off, 1=On (-20 dB)
const CH_IDX_LOUDNESS: u8 = 20; // 0=Off, 1=On
const CH_IDX_LOUDNESS_BASS: u8 = 21; // 2..20 (0.5 dB steps -> 1.0..10.0 dB)
const CH_IDX_LOUDNESS_TREBLE: u8 = 22; // 2..20 (0.5 dB steps -> 1.0..10.0 dB)
const CH_IDX_LOUDNESS_REF: u8 = 23; // -180..-40 (0.5 dB steps -> -90.0..-20.0 dB)
const DEV_IDX_AUTO_DARK: u8 = 35; // ADDR_DEVICE: 0=Off, 1=On

const EQ_IDX_ENABLE: u8 = 2;
const EQ_IDX_BT_ENABLE: u8 = 20;
const EQ_IDX_BASS_GAIN: u8 = 21;
const EQ_IDX_BASS_FREQ: u8 = 22;
const EQ_IDX_BASS_Q: u8 = 23;
const EQ_IDX_TREBLE_GAIN: u8 = 24;
const EQ_IDX_TREBLE_FREQ: u8 = 25;
const EQ_IDX_TREBLE_Q: u8 = 26;

const EQ_BAND_MAP: [(usize, Option<u8>, u8, u8, u8); 5] = [
    (1, Some(3), 4, 5, 6),
    (2, None, 7, 8, 9),
    (3, None, 10, 11, 12),
    (4, None, 13, 14, 15),
    (5, Some(16), 17, 18, 19),
];

const EQ_FREQ_INDICES: [u8; 7] = [5, 8, 11, 14, 18, 22, 25];

/// Per-band filter menus from upstream RME `t_params.py`:
/// - `BAND_TYPES_1 = ("Peak", "Shelf", "High Pass", "High Cut")` on band 1
///   (`High Cut` is a low-pass filter).
/// - Bands 2–4 are fixed Peak structures with no writable type index.
/// - `BAND_TYPES_5 = ("Peak", "Shelf", "High Cut")` on band 5.
/// - Bands 6–7 are fixed Bass (`LSQ`) and Treble (`HSQ`) shelves with Q `0.5..=1.5`.
fn rme_band_filter_types() -> Vec<Vec<FilterType>> {
    vec![
        vec![
            FilterType::PK,
            FilterType::LSQ,
            FilterType::HP,
            FilterType::LP,
        ],
        vec![FilterType::PK],
        vec![FilterType::PK],
        vec![FilterType::PK],
        vec![FilterType::PK, FilterType::HSQ, FilterType::LP],
        vec![FilterType::LSQ],
        vec![FilterType::HSQ],
    ]
}

fn rme_band_q_max() -> Vec<f32> {
    vec![9.9, 9.9, 9.9, 9.9, 9.9, 1.5, 1.5]
}

fn rme_band_q_min() -> Vec<f32> {
    vec![0.5; 7]
}

fn rme_band_freq_ranges() -> Vec<(f32, f32)> {
    vec![
        (20.0, 20_000.0),
        (20.0, 20_000.0),
        (20.0, 20_000.0),
        (20.0, 20_000.0),
        (20.0, 20_000.0),
        (20.0, 150.0),
        (3_000.0, 10_000.0),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputAddrs {
    pub ch: u8,
    pub eq_l: u8,
    pub eq_r: u8,
}

pub fn output_addrs_for_slot(slot: u8) -> OutputAddrs {
    match slot {
        1 => OutputAddrs {
            ch: ADDR_LINE_CH,
            eq_l: ADDR_LINE_EQ_L,
            eq_r: ADDR_LINE_EQ_R,
        },
        2 => OutputAddrs {
            ch: ADDR_PHONES34_CH,
            eq_l: ADDR_PHONES34_EQ_L,
            eq_r: ADDR_PHONES34_EQ_R,
        },
        _ => OutputAddrs {
            ch: ADDR_PHONES_CH,
            eq_l: ADDR_PHONES_EQ_L,
            eq_r: ADDR_PHONES_EQ_R,
        },
    }
}

pub fn infer_device_id(product: &str) -> u8 {
    let up = product.to_ascii_uppercase();
    if up.contains("2/4") || up.contains("PRO SE") || up.contains("PRO24") {
        DEV_ID_PRO24
    } else if up.contains("PRO") {
        DEV_ID_PRO
    } else {
        DEV_ID_DAC
    }
}

pub fn is_rme_midi_port(name: &str) -> bool {
    let up = name.to_ascii_uppercase();
    up.contains("ADI-2") || (up.contains("RME") && up.contains("ADI"))
}

// ── Pure SysEx Protocol Codec ─────────────────────────────────────────────────

pub fn encode_param(address: u8, index: u8, raw: i32) -> Result<[u8; 3], String> {
    if address > 15 {
        return Err(format!("RME address {address} outside 0..=15"));
    }
    if index > 31 {
        return Err(format!("RME param index {index} outside 0..=31"));
    }
    if !(-2048..=2047).contains(&raw) {
        return Err(format!("RME raw value {raw} outside -2048..=2047"));
    }
    let v = (raw & 0xFFF) as u16;
    Ok([
        (address << 3) | (index >> 2),
        ((index & 0x03) << 5) | (((v >> 7) & 0x1F) as u8),
        (v & 0x7F) as u8,
    ])
}

pub fn decode_param(b: &[u8]) -> Result<(u8, u8, i32), String> {
    if b.len() != 3 {
        return Err("RME container must be 3 bytes".to_string());
    }
    let address = (b[0] >> 3) & 0x0F;
    let index = ((b[0] & 0x07) << 2) | ((b[1] >> 5) & 0x03);
    let raw = (((b[1] & 0x1F) as i32) << 7) | ((b[2] & 0x7F) as i32);
    let signed = if raw > 2047 { raw - 4096 } else { raw };
    Ok((address, index, signed))
}

pub fn encode_freq(address: u8, index: u8, hz: f32) -> Result<[u8; 3], String> {
    if address > 15 || index > 31 {
        return Err("RME freq address/index out of range".to_string());
    }
    let hz_clamped = hz.clamp(20.0, 20000.0);
    let (raw, factor): (u16, u8) = if hz_clamped <= 2047.0 {
        (hz_clamped.round() as u16, 0)
    } else {
        ((hz_clamped / 10.0).round() as u16, 1)
    };
    if raw > 2047 {
        return Err(format!("RME freq {hz} Hz not representable"));
    }
    Ok([
        (address << 3) | (index >> 2),
        ((index & 0x03) << 5) | (factor << 4) | (((raw >> 7) & 0x0F) as u8),
        (raw & 0x7F) as u8,
    ])
}

pub fn decode_freq(b: &[u8]) -> Result<(u8, u8, u32), String> {
    if b.len() != 3 {
        return Err("RME freq container must be 3 bytes".to_string());
    }
    let address = (b[0] >> 3) & 0x0F;
    let index = ((b[0] & 0x07) << 2) | ((b[1] >> 5) & 0x03);
    let raw11 = (((b[1] & 0x0F) as u32) << 7) | ((b[2] & 0x7F) as u32);
    let hz = if ((b[1] >> 4) & 1) != 0 {
        raw11 * 10
    } else {
        raw11
    };
    Ok((address, index, hz))
}

pub fn decode_device_param(b: &[u8]) -> Result<(u8, u16), String> {
    if b.len() != 3 {
        return Err("RME device container must be 3 bytes".to_string());
    }
    let index = ((b[0] & 0x07) << 3) | ((b[1] >> 4) & 0x07);
    let raw = (((b[1] & 0x0F) as u16) << 7) | ((b[2] & 0x7F) as u16);
    Ok((index, raw))
}

pub fn encode_device_param(index: u8, raw: u16) -> Result<[u8; 3], String> {
    if index > 63 || raw > 2047 {
        return Err(format!(
            "RME device param out of range (idx={index}, raw={raw})"
        ));
    }
    Ok([
        (ADDR_DEVICE << 3) | ((index >> 3) & 0x07),
        ((index & 0x07) << 4) | (((raw >> 7) & 0x0F) as u8),
        (raw & 0x7F) as u8,
    ])
}

pub fn build_sysex(device_id: u8, command: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(7 + payload.len());
    out.push(0xF0);
    out.extend_from_slice(&RME_VENDOR_SYSEX);
    out.push(device_id);
    out.push(command);
    out.extend_from_slice(payload);
    out.push(0xF7);
    out
}

pub fn build_request_all(device_id: u8) -> Vec<u8> {
    build_sysex(device_id, CMD_REQUEST, &[0x09])
}

pub fn build_params_message(device_id: u8, containers: &[[u8; 3]]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(containers.len() * 3);
    for c in containers {
        payload.extend_from_slice(c);
    }
    build_sysex(device_id, CMD_TO_DEVICE, &payload)
}

pub fn split_sysex_messages(stream: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut cur: Option<Vec<u8>> = None;
    for &byte in stream {
        if byte == 0xF0 {
            cur = Some(vec![0xF0]);
        } else if let Some(ref mut buf) = cur {
            buf.push(byte);
            if byte == 0xF7 {
                out.push(std::mem::take(buf));
                cur = None;
            }
        }
    }
    out
}

pub fn parse_sysex(msg: &[u8]) -> Option<(u8, u8, &[u8])> {
    if msg.len() < 7 || msg[0] != 0xF0 || msg[1..4] != RME_VENDOR_SYSEX || *msg.last()? != 0xF7 {
        return None;
    }
    Some((msg[4], msg[5], &msg[6..msg.len() - 1]))
}

fn is_eq_address(addr: u8) -> bool {
    matches!(addr, 1 | 2 | 4 | 5 | 7 | 8 | 10 | 11 | 13 | 14)
}

pub type RmeParamMap = HashMap<(u8, u8), i32>;

/// Parses a state dump response, accepting only `CMD_TO_REMOTE` messages whose
/// device ID matches the requested `expected_dev_id`. Returns `None` unless at
/// least one matching message was received.
fn parse_state_dump_for_device(msgs: &[Vec<u8>], expected_dev_id: u8) -> Option<RmeParamMap> {
    let mut combined = RmeParamMap::new();
    let mut matched = false;
    for msg in msgs {
        if let Some((mid, cmd, payload)) = parse_sysex(msg) {
            if cmd == CMD_TO_REMOTE && mid == expected_dev_id {
                matched = true;
                combined.extend(parse_params_map(payload));
            }
        }
    }
    matched.then_some(combined)
}

pub fn parse_params_map(payload: &[u8]) -> RmeParamMap {
    let mut map = HashMap::new();
    for chunk in payload.as_chunks::<3>().0 {
        let addr = (chunk[0] >> 3) & 0x0F;
        if addr == ADDR_DEVICE {
            if let Ok((idx, raw)) = decode_device_param(chunk) {
                map.insert((addr, idx), raw as i32);
            }
        } else if let Ok((a, idx, raw)) = decode_param(chunk) {
            if is_eq_address(a) && EQ_FREQ_INDICES.contains(&idx) {
                if let Ok((_, _, hz)) = decode_freq(chunk) {
                    map.insert((a, idx), hz as i32);
                    continue;
                }
            }
            map.insert((a, idx), raw);
        }
    }
    map
}

fn decode_band1_type(raw: i32) -> FilterType {
    match raw {
        1 => FilterType::LSQ,
        2 => FilterType::HP,
        3 => FilterType::LP,
        _ => FilterType::PK,
    }
}

fn encode_band1_type(ft: FilterType) -> i32 {
    match ft {
        FilterType::LSQ => 1,
        FilterType::HP => 2,
        FilterType::LP => 3,
        _ => 0,
    }
}

fn decode_band5_type(raw: i32) -> FilterType {
    match raw {
        1 => FilterType::HSQ,
        2 => FilterType::LP,
        _ => FilterType::PK,
    }
}

fn encode_band5_type(ft: FilterType) -> i32 {
    match ft {
        FilterType::HSQ => 1,
        FilterType::LP => 2,
        _ => 0,
    }
}

fn rme_filter_to_dac(raw: i32) -> DacFilter {
    match raw {
        0 => DacFilter::FastLL, // SD Sharp
        1 => DacFilter::SlowLL, // SD Slow
        2 => DacFilter::FastPC, // Sharp
        3 => DacFilter::SlowPC, // Slow
        _ => DacFilter::NonOS,  // NOS / SD LD
    }
}

fn dac_filter_to_rme(f: DacFilter) -> i32 {
    match f {
        DacFilter::FastLL => 0,
        DacFilter::SlowLL => 1,
        DacFilter::FastPC => 2,
        DacFilter::SlowPC => 3,
        DacFilter::NonOS => 4,
    }
}

/// Maps headphone gain mode to the RME channel index 2 value.
///
/// Only the Phones 1/2 output (slot 0) uses index 2 as a Lo-Power/Hi-Power
/// gain switch. On Line Out (slot 1) index 2 is a 4-level Ref Level, and on
/// Phones 3/4 it is not verified here, so both are rejected rather than
/// writing an incorrect 0/1 value.
fn gain_mode_ref_level_raw(slot: u8, mode: GainMode) -> Result<i32, String> {
    if slot != 0 {
        return Err(
            "RME headphone gain switch is only supported on Phones 1/2 (slot 0)".to_string(),
        );
    }
    Ok(match mode {
        GainMode::Low => 0,
        GainMode::Medium | GainMode::High => 1,
    })
}

fn decode_gain_mode(slot: u8, raw: i32) -> Option<GainMode> {
    if slot != 0 {
        return None;
    }
    Some(if raw > 0 {
        GainMode::High
    } else {
        GainMode::Low
    })
}

fn validate_rme_param_map(map: &RmeParamMap, addrs: OutputAddrs, dual: bool) -> Result<(), String> {
    const CH_REQUIRED: [u8; 13] = [
        CH_IDX_REF_LEVEL,
        CH_IDX_AUTO_REF,
        CH_IDX_MONO,
        CH_IDX_POLARITY,
        CH_IDX_CROSSFEED,
        CH_IDX_DA_FILTER,
        CH_IDX_DUAL_EQ,
        CH_IDX_BALANCE,
        CH_IDX_DIM,
        CH_IDX_LOUDNESS,
        CH_IDX_LOUDNESS_BASS,
        CH_IDX_LOUDNESS_TREBLE,
        CH_IDX_LOUDNESS_REF,
    ];
    for idx in CH_REQUIRED {
        if !map.contains_key(&(addrs.ch, idx)) {
            return Err(format!(
                "RME state dump incomplete: missing channel parameter {idx} for output {:#x}",
                addrs.ch
            ));
        }
    }
    let mut eq_addrs = vec![addrs.eq_l];
    if dual {
        eq_addrs.push(addrs.eq_r);
    }
    for eq_addr in eq_addrs {
        for idx in 2u8..=26 {
            if !map.contains_key(&(eq_addr, idx)) {
                return Err(format!(
                    "RME state dump incomplete: missing EQ parameter {idx} for address {eq_addr:#x}"
                ));
            }
        }
    }
    Ok(())
}

pub fn decode_eq_bands_from_map(map: &HashMap<(u8, u8), i32>, eq_addr: u8) -> (bool, Vec<PeqBand>) {
    let eq_enabled = map.get(&(eq_addr, EQ_IDX_ENABLE)).copied().unwrap_or(0) != 0;
    let bt_enabled = map.get(&(eq_addr, EQ_IDX_BT_ENABLE)).copied().unwrap_or(0) != 0;

    let mut bands = Vec::with_capacity(7);
    for &(band_no, type_idx, gain_idx, freq_idx, q_idx) in &EQ_BAND_MAP {
        let filter_type = match (band_no, type_idx) {
            (1, Some(ti)) => decode_band1_type(map.get(&(eq_addr, ti)).copied().unwrap_or(0)),
            (5, Some(ti)) => decode_band5_type(map.get(&(eq_addr, ti)).copied().unwrap_or(0)),
            _ => FilterType::PK,
        };
        let gain = map.get(&(eq_addr, gain_idx)).copied().unwrap_or(0) as f32 * 0.5;
        let freq = map
            .get(&(eq_addr, freq_idx))
            .copied()
            .map(|v| v.clamp(20, 20000) as f32)
            .unwrap_or_else(|| default_band_freq(band_no - 1, 7));
        let q = (map.get(&(eq_addr, q_idx)).copied().unwrap_or(10) as f32 * 0.1).clamp(0.5, 9.9);
        bands.push(PeqBand {
            index: (band_no - 1) as u8,
            enabled: true,
            filter_type,
            freq,
            gain,
            q,
        });
    }

    // Band 6: Bass shelf (indices 21/22/23)
    bands.push(PeqBand {
        index: 5,
        enabled: bt_enabled,
        filter_type: FilterType::LSQ,
        freq: map
            .get(&(eq_addr, EQ_IDX_BASS_FREQ))
            .copied()
            .unwrap_or(85)
            .clamp(20, 150) as f32,
        gain: map.get(&(eq_addr, EQ_IDX_BASS_GAIN)).copied().unwrap_or(0) as f32 * 0.5,
        q: (map.get(&(eq_addr, EQ_IDX_BASS_Q)).copied().unwrap_or(9) as f32 * 0.1).clamp(0.5, 1.5),
    });

    // Band 7: Treble shelf (indices 24/25/26)
    bands.push(PeqBand {
        index: 6,
        enabled: bt_enabled,
        filter_type: FilterType::HSQ,
        freq: map
            .get(&(eq_addr, EQ_IDX_TREBLE_FREQ))
            .copied()
            .unwrap_or(6500)
            .clamp(3000, 10000) as f32,
        gain: map
            .get(&(eq_addr, EQ_IDX_TREBLE_GAIN))
            .copied()
            .unwrap_or(0) as f32
            * 0.5,
        q: (map.get(&(eq_addr, EQ_IDX_TREBLE_Q)).copied().unwrap_or(7) as f32 * 0.1)
            .clamp(0.5, 1.5),
    });

    (eq_enabled, bands)
}

pub fn encode_eq_channel_containers(
    eq_addr: u8,
    bands: &[PeqBand],
    eq_enable: Option<bool>,
) -> Result<Vec<[u8; 3]>, String> {
    let mut out = Vec::with_capacity(28);
    if let Some(en) = eq_enable {
        out.push(encode_param(eq_addr, EQ_IDX_ENABLE, i32::from(en))?);
    }

    for (i, &(band_no, type_idx, gain_idx, freq_idx, q_idx)) in EQ_BAND_MAP.iter().enumerate() {
        let Some(band) = bands.get(i) else { break };
        if let Some(ti) = type_idx {
            let eff_type = if band.enabled {
                band.filter_type
            } else {
                FilterType::PK
            };
            let raw_t = if band_no == 1 {
                encode_band1_type(eff_type)
            } else {
                encode_band5_type(eff_type)
            };
            out.push(encode_param(eq_addr, ti, raw_t)?);
        }
        let eff_gain = if band.enabled { band.gain } else { 0.0 };
        out.push(encode_param(
            eq_addr,
            gain_idx,
            (eff_gain.clamp(-12.0, 12.0) * 2.0).round() as i32,
        )?);
        out.push(encode_freq(
            eq_addr,
            freq_idx,
            band.freq.clamp(20.0, 20000.0),
        )?);
        out.push(encode_param(
            eq_addr,
            q_idx,
            (band.q.clamp(0.5, 9.9) * 10.0).round() as i32,
        )?);
    }

    if bands.len() >= 7 {
        let bass = &bands[5];
        let treble = &bands[6];
        let bt_on = bass.enabled || treble.enabled;
        out.push(encode_param(eq_addr, EQ_IDX_BT_ENABLE, i32::from(bt_on))?);
        let bg = (if bass.enabled { bass.gain } else { 0.0 }).clamp(-12.0, 12.0);
        out.push(encode_param(
            eq_addr,
            EQ_IDX_BASS_GAIN,
            (bg * 2.0).round() as i32,
        )?);
        out.push(encode_freq(
            eq_addr,
            EQ_IDX_BASS_FREQ,
            bass.freq.clamp(20.0, 150.0),
        )?);
        out.push(encode_param(
            eq_addr,
            EQ_IDX_BASS_Q,
            (bass.q.clamp(0.5, 1.5) * 10.0).round() as i32,
        )?);

        let tg = (if treble.enabled { treble.gain } else { 0.0 }).clamp(-12.0, 12.0);
        out.push(encode_param(
            eq_addr,
            EQ_IDX_TREBLE_GAIN,
            (tg * 2.0).round() as i32,
        )?);
        out.push(encode_freq(
            eq_addr,
            EQ_IDX_TREBLE_FREQ,
            treble.freq.clamp(3000.0, 10000.0),
        )?);
        out.push(encode_param(
            eq_addr,
            EQ_IDX_TREBLE_Q,
            (treble.q.clamp(0.5, 1.5) * 10.0).round() as i32,
        )?);
    }

    Ok(out)
}

/// Builds the containers for toggling PEQ enable.
///
/// Disabling PEQ must also clear the Bass/Treble shelf enable (`EQ_IDX_BT_ENABLE`)
/// for every active EQ channel; otherwise the shelves keep filtering audio even
/// though the main EQ flag is off. Enabling only writes the main flag so that
/// existing shelf state is not silently overwritten.
fn build_peq_enable_containers(
    addrs: OutputAddrs,
    dual_eq: bool,
    enabled: bool,
) -> Result<Vec<[u8; 3]>, String> {
    let mut eq_addrs = vec![addrs.eq_l];
    if dual_eq {
        eq_addrs.push(addrs.eq_r);
    }
    let mut containers = Vec::with_capacity(eq_addrs.len() * 2);
    for eq_addr in eq_addrs {
        containers.push(encode_param(eq_addr, EQ_IDX_ENABLE, i32::from(enabled))?);
        if !enabled {
            containers.push(encode_param(eq_addr, EQ_IDX_BT_ENABLE, 0)?);
        }
    }
    Ok(containers)
}

/// Encode Dual EQ (independent Left & Right channels) into one SysEx message.
pub fn build_dual_eq_sysex(
    device_id: u8,
    addrs: OutputAddrs,
    left_bands: &[PeqBand],
    right_bands: &[PeqBand],
) -> Result<Vec<u8>, String> {
    let mut containers = vec![encode_param(addrs.ch, CH_IDX_DUAL_EQ, 1)?];
    containers.extend(encode_eq_channel_containers(
        addrs.eq_l,
        left_bands,
        Some(true),
    )?);
    containers.extend(encode_eq_channel_containers(
        addrs.eq_r,
        right_bands,
        Some(true),
    )?);
    Ok(build_params_message(device_id, &containers))
}

/// Polls `is_done` until it returns `true` or `timeout` elapses.
fn wait_for_done(
    mut is_done: impl FnMut() -> bool,
    timeout: std::time::Duration,
    poll: std::time::Duration,
) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if is_done() {
            return true;
        }
        let now = std::time::Instant::now();
        if now >= deadline {
            return false;
        }
        std::thread::sleep(poll.min(deadline.saturating_duration_since(now)));
    }
}

/// Converts the result of `midiOutLongMsg` plus the final `MHDR_DONE` state
/// into a send result. A zero return code with a header that never reaches
/// `MHDR_DONE` (even after `midiOutReset`) must be reported as an error.
fn midi_send_result(send: u32, completed: bool) -> Result<(), String> {
    if send != 0 {
        Err(format!("midiOutLongMsg failed (MMRESULT={send})"))
    } else if !completed {
        Err("RME MIDI SysEx send timed out waiting for MHDR_DONE".to_string())
    } else {
        Ok(())
    }
}

// ── Win32 winmm USB-MIDI Transport ────────────────────────────────────────────

#[cfg(windows)]
mod win_midi {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    use windows::core::PSTR;
    use windows::Win32::Media::Audio::{
        midiInAddBuffer, midiInClose, midiInGetDevCapsW, midiInGetNumDevs, midiInOpen,
        midiInPrepareHeader, midiInReset, midiInStart, midiInStop, midiInUnprepareHeader,
        midiOutClose, midiOutGetDevCapsW, midiOutGetNumDevs, midiOutLongMsg, midiOutOpen,
        midiOutPrepareHeader, midiOutReset, midiOutUnprepareHeader, CALLBACK_FUNCTION,
        CALLBACK_NULL, HMIDIIN, HMIDIOUT, MHDR_DONE, MIDIHDR, MIDIINCAPSW, MIDIOUTCAPSW,
    };

    const MIM_LONGDATA: u32 = 0x3C4;
    const SYSEX_RX_BUF_LEN: usize = 4096;
    const SYSEX_RX_BUFFER_COUNT: usize = 8;
    const SYSEX_IDLE_MS: u64 = 300;

    struct MidiInContext {
        tx: mpsc::Sender<(usize, Vec<u8>)>,
    }

    fn utf16z_to_string(buf: &[u16]) -> String {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..len]).trim().to_string()
    }

    pub fn enumerate_rme_midi_devices() -> Vec<HidDeviceInfo> {
        let in_ports = list_midi_in_ports();
        let out_ports = list_midi_out_ports();
        let out_rme: Vec<&(u32, String)> = out_ports
            .iter()
            .filter(|(_, name)| is_rme_midi_port(name))
            .collect();
        let in_rme: Vec<&(u32, String)> = in_ports
            .iter()
            .filter(|(_, name)| is_rme_midi_port(name))
            .collect();
        let unique_pair = out_rme.len() == 1 && in_rme.len() == 1;
        let mut results = Vec::new();
        for (_, out_name) in &out_rme {
            let has_in = in_ports
                .iter()
                .any(|(_, name)| name.eq_ignore_ascii_case(out_name))
                || unique_pair;
            if !has_in {
                continue;
            }
            let dev_id = infer_device_id(out_name);
            results.push(HidDeviceInfo {
                path: format!("midi://{out_name}"),
                transport: TransportKind::Midi,
                vid: RME_USB_VID,
                pid: dev_id as u16,
                manufacturer: Some("RME".to_string()),
                product: Some(out_name.clone()),
                ..Default::default()
            });
        }
        results
    }

    fn list_midi_in_ports() -> Vec<(u32, String)> {
        let count = unsafe { midiInGetNumDevs() };
        let mut ports = Vec::with_capacity(count as usize);
        for i in 0..count {
            let mut caps = MIDIINCAPSW::default();
            let res = unsafe {
                midiInGetDevCapsW(
                    i as usize,
                    &mut caps,
                    std::mem::size_of::<MIDIINCAPSW>() as u32,
                )
            };
            if res == 0 {
                let name_buf = caps.szPname;
                ports.push((i, utf16z_to_string(&name_buf)));
            }
        }
        ports
    }

    fn list_midi_out_ports() -> Vec<(u32, String)> {
        let count = unsafe { midiOutGetNumDevs() };
        let mut ports = Vec::with_capacity(count as usize);
        for i in 0..count {
            let mut caps = MIDIOUTCAPSW::default();
            let res = unsafe {
                midiOutGetDevCapsW(
                    i as usize,
                    &mut caps,
                    std::mem::size_of::<MIDIOUTCAPSW>() as u32,
                )
            };
            if res == 0 {
                let name_buf = caps.szPname;
                ports.push((i, utf16z_to_string(&name_buf)));
            }
        }
        ports
    }

    fn pick_port(ports: &[(u32, String)], port_name: &str, kind: &str) -> Result<u32, String> {
        if let Some((id, _)) = ports
            .iter()
            .find(|(_, name)| name.eq_ignore_ascii_case(port_name))
        {
            return Ok(*id);
        }
        let rme_ports: Vec<&(u32, String)> = ports
            .iter()
            .filter(|(_, name)| is_rme_midi_port(name))
            .collect();
        match rme_ports.len() {
            1 => Ok(rme_ports[0].0),
            0 => Err(format!("RME MIDI {kind} port not found: {port_name}")),
            _ => Err(format!(
                "Multiple RME MIDI {kind} ports present; refusing to guess for {port_name}"
            )),
        }
    }

    fn resolve_port_ids(port_name: &str) -> Result<(u32, u32), String> {
        let in_ports = list_midi_in_ports();
        let out_ports = list_midi_out_ports();
        let out_id = pick_port(&out_ports, port_name, "OUT")?;
        let in_id = pick_port(&in_ports, port_name, "IN")?;
        Ok((in_id, out_id))
    }

    unsafe extern "system" fn midi_in_callback(
        _hmi: HMIDIIN,
        wmsg: u32,
        dwinstance: usize,
        dwparam1: usize,
        _dwparam2: usize,
    ) {
        // Win32 forbids calling midiInAddBuffer from inside midiInProc (deadlock &
        // teardown UAF hazard). Copy the payload and send the header index to the
        // receiver thread, which safely re-queues the buffer outside the callback.
        if wmsg == MIM_LONGDATA && dwinstance != 0 && dwparam1 != 0 {
            let ctx = &*(dwinstance as *const MidiInContext);
            let hdr = &*(dwparam1 as *const MIDIHDR);
            let recorded = hdr.dwBytesRecorded;
            let data_ptr = hdr.lpData;
            let idx = hdr.dwUser;
            if recorded > 0 && !data_ptr.is_null() {
                let slice = std::slice::from_raw_parts(data_ptr.0, recorded as usize);
                let _ = ctx.tx.send((idx, slice.to_vec()));
            } else {
                let _ = ctx.tx.send((idx, Vec::new()));
            }
        }
    }

    fn send_sysex_to_port(out_id: u32, msg: &[u8]) -> Result<(), String> {
        let mut h_out = HMIDIOUT::default();
        let r = unsafe { midiOutOpen(&mut h_out, out_id, None, None, CALLBACK_NULL) };
        if r != 0 {
            return Err(format!("midiOutOpen failed (MMRESULT={r})"));
        }

        let mut tx_buf = msg.to_vec();
        let mut hdr = MIDIHDR {
            lpData: PSTR(tx_buf.as_mut_ptr()),
            dwBufferLength: tx_buf.len() as u32,
            ..Default::default()
        };
        let hdr_sz = std::mem::size_of::<MIDIHDR>() as u32;
        let prep = unsafe { midiOutPrepareHeader(h_out, &mut hdr, hdr_sz) };
        if prep != 0 {
            unsafe {
                let _ = midiOutClose(h_out);
            }
            return Err(format!("midiOutPrepareHeader failed (MMRESULT={prep})"));
        }
        let send = unsafe { midiOutLongMsg(h_out, &hdr, hdr_sz) };
        let is_done = |h: &MIDIHDR| -> bool {
            std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
            (unsafe { std::ptr::read_volatile(std::ptr::addr_of!(h.dwFlags)) } & MHDR_DONE) != 0
        };
        let completed = if send == 0 {
            // Wait until WinMM marks MHDR_DONE before unpreparing/freeing `tx_buf` & `hdr`.
            let done =
                wait_for_done(|| is_done(&hdr), Duration::from_millis(500), Duration::from_millis(5));
            if !done {
                unsafe {
                    let _ = midiOutReset(h_out);
                }
                let _ = wait_for_done(
                    || is_done(&hdr),
                    Duration::from_millis(100),
                    Duration::from_millis(2),
                );
            }
            done
        } else {
            unsafe {
                let _ = midiOutReset(h_out);
            }
            false
        };
        unsafe {
            let _ = midiOutUnprepareHeader(h_out, &mut hdr, hdr_sz);
            let _ = midiOutClose(h_out);
        }
        midi_send_result(send, completed)
    }

    pub fn send_sysex(port_name: &str, msg: &[u8]) -> Result<(), String> {
        let (_, out_id) = resolve_port_ids(port_name)?;
        send_sysex_to_port(out_id, msg)
    }

    pub fn request_sysex(
        port_name: &str,
        req: &[u8],
        timeout_ms: u64,
    ) -> Result<Vec<Vec<u8>>, String> {
        let (in_id, out_id) = resolve_port_ids(port_name)?;
        let (tx, rx) = mpsc::channel::<(usize, Vec<u8>)>();
        let ctx = Box::into_raw(Box::new(MidiInContext { tx }));

        let mut h_in = HMIDIIN::default();
        let r_in = unsafe {
            midiInOpen(
                &mut h_in,
                in_id,
                Some(midi_in_callback as *const () as usize),
                Some(ctx as usize),
                CALLBACK_FUNCTION,
            )
        };
        if r_in != 0 {
            unsafe { drop(Box::from_raw(ctx)) };
            return Err(format!("midiInOpen failed (MMRESULT={r_in})"));
        }

        let mut rx_bufs: Vec<Box<[u8]>> = (0..SYSEX_RX_BUFFER_COUNT)
            .map(|_| vec![0u8; SYSEX_RX_BUF_LEN].into_boxed_slice())
            .collect();
        let mut hdrs: Vec<Box<MIDIHDR>> = rx_bufs
            .iter_mut()
            .enumerate()
            .map(|(idx, b)| {
                Box::new(MIDIHDR {
                    lpData: PSTR(b.as_mut_ptr()),
                    dwBufferLength: b.len() as u32,
                    dwUser: idx,
                    ..Default::default()
                })
            })
            .collect();
        let hdr_sz = std::mem::size_of::<MIDIHDR>() as u32;
        for h in &mut hdrs {
            unsafe {
                let _ = midiInPrepareHeader(h_in, h.as_mut(), hdr_sz);
                let _ = midiInAddBuffer(h_in, h.as_mut(), hdr_sz);
            }
        }
        unsafe {
            let _ = midiInStart(h_in);
        }

        let send_res = send_sysex_to_port(out_id, req);

        let mut stream = Vec::new();
        if send_res.is_ok() {
            let deadline = Instant::now() + Duration::from_millis(timeout_ms);
            let mut got_any = false;
            while Instant::now() < deadline {
                let remaining = deadline.saturating_duration_since(Instant::now());
                let wait = if got_any {
                    remaining.min(Duration::from_millis(SYSEX_IDLE_MS))
                } else {
                    remaining
                };
                match rx.recv_timeout(wait) {
                    Ok((idx, chunk)) => {
                        if !chunk.is_empty() {
                            stream.extend_from_slice(&chunk);
                            got_any = true;
                        }
                        // Safely re-queue the completed buffer from this thread (never
                        // from inside midiInProc) so long SysEx dumps are not truncated.
                        if let Some(h) = hdrs.get_mut(idx) {
                            h.dwBytesRecorded = 0;
                            unsafe {
                                let _ = midiInAddBuffer(h_in, h.as_mut(), hdr_sz);
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
        }

        unsafe {
            let _ = midiInStop(h_in);
            let _ = midiInReset(h_in);
            for h in &mut hdrs {
                let _ = midiInUnprepareHeader(h_in, h.as_mut(), hdr_sz);
            }
            let _ = midiInClose(h_in);
            drop(Box::from_raw(ctx));
        }

        send_res?;
        Ok(split_sysex_messages(&stream))
    }
}

#[cfg(not(windows))]
mod win_midi {
    use super::*;
    pub fn enumerate_rme_midi_devices() -> Vec<HidDeviceInfo> {
        Vec::new()
    }
    pub fn send_sysex(_port_name: &str, _msg: &[u8]) -> Result<(), String> {
        Err("RME USB-MIDI is only supported on Windows".to_string())
    }
    pub fn request_sysex(
        _port_name: &str,
        _req: &[u8],
        _timeout_ms: u64,
    ) -> Result<Vec<Vec<u8>>, String> {
        Err("RME USB-MIDI is only supported on Windows".to_string())
    }
}

pub fn enumerate_midi_devices() -> Vec<HidDeviceInfo> {
    win_midi::enumerate_rme_midi_devices()
}

// ── RmeDriver Implementation ──────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, Default)]
struct RmeDeviceMeta {
    dual_eq: bool,
    device_id: Option<u8>,
    slot: u8,
}

pub struct RmeDriver {
    devices: Mutex<HashMap<String, RmeDeviceMeta>>,
}

impl Default for RmeDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl RmeDriver {
    pub fn new() -> Self {
        Self {
            devices: Mutex::new(HashMap::new()),
        }
    }

    fn meta_for(&self, path: &str) -> RmeDeviceMeta {
        lock_unpoison(&self.devices)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or_default()
    }

    fn port_name(path: &str) -> &str {
        path.strip_prefix("midi://").unwrap_or(path)
    }

    fn cached_dev_id(&self, path: &str) -> u8 {
        self.meta_for(path)
            .device_id
            .unwrap_or_else(|| infer_device_id(Self::port_name(path)))
    }

    fn request_state_dump(&self, path: &str) -> Result<(u8, RmeParamMap), String> {
        let port = Self::port_name(path);
        let primary_id = self.cached_dev_id(path);
        let mut try_ids = vec![primary_id];
        for id in [DEV_ID_DAC, DEV_ID_PRO, DEV_ID_PRO24] {
            if !try_ids.contains(&id) {
                try_ids.push(id);
            }
        }

        let mut last_err = "RME ADI-2 did not respond to SysEx request (check SETUP -> Options -> Device Mode/DSD -> MIDI Control = On)".to_string();
        for dev_id in try_ids {
            let req = build_request_all(dev_id);
            match win_midi::request_sysex(port, &req, 700) {
                Ok(msgs) => {
                    if let Some(combined) = parse_state_dump_for_device(&msgs, dev_id) {
                        lock_unpoison(&self.devices)
                            .entry(path.to_ascii_lowercase())
                            .or_default()
                            .device_id = Some(dev_id);
                        return Ok((dev_id, combined));
                    }
                }
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }
}

impl DacDriver for RmeDriver {
    fn id(&self) -> &'static str {
        "rme"
    }

    fn display_name(&self) -> &'static str {
        "RME ADI-2 (USB-MIDI)"
    }

    fn transport(&self) -> TransportKind {
        TransportKind::Midi
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if hid.transport != TransportKind::Midi {
            return None;
        }
        let prod = hid.product.as_deref().unwrap_or("");
        if !is_rme_midi_port(prod) {
            return None;
        }
        let dev_id = infer_device_id(prod);
        let label = match dev_id {
            DEV_ID_PRO24 => "ADI-2/4 Pro SE · USB-MIDI SysEx",
            DEV_ID_PRO => "ADI-2 Pro · USB-MIDI SysEx",
            _ => "ADI-2 DAC · USB-MIDI SysEx",
        };
        let is_pro = dev_id == DEV_ID_PRO || dev_id == DEV_ID_PRO24;
        let pro_outputs = [
            opt_i18n(0, "optPhones12", "Phones 1/2"),
            opt_i18n(1, "optLineOut", "Line Out"),
            opt_i18n(2, "optPhones34", "Phones 3/4"),
        ];
        let dac_outputs = [
            opt_i18n(0, "optHeadphone", "Headphone"),
            opt_i18n(1, "optLineOut", "Line Out"),
        ];
        let output_opts: &[ExtraControlOption] = if is_pro { &pro_outputs } else { &dac_outputs };
        let extra_controls = vec![
            ExtraControlSpec::select_reloading("rme_output", output_opts),
            ExtraControlSpec::select(
                "rme_da_filter",
                &[
                    opt_lit(0, "SD Sharp"),
                    opt_lit(1, "SD Slow"),
                    opt_lit(2, "Sharp"),
                    opt_lit(3, "Slow"),
                    opt_lit(4, "NOS"),
                    opt_lit(5, "SD LD"),
                ],
            ),
            ExtraControlSpec::select(
                "rme_crossfeed",
                &[
                    opt_i18n(0, "optOff", "Off"),
                    opt_lit(1, "1"),
                    opt_lit(2, "2"),
                    opt_lit(3, "3"),
                    opt_lit(4, "4"),
                    opt_lit(5, "5"),
                ],
            ),
            ExtraControlSpec::toggle("rme_loudness"),
            ExtraControlSpec::slider("rme_loudness_bass", 2, 20, 1, 0.5, "dB"),
            ExtraControlSpec::slider("rme_loudness_treble", 2, 20, 1, 0.5, "dB"),
            ExtraControlSpec::slider("rme_loudness_ref", -180, -40, 1, 0.5, "dB"),
            ExtraControlSpec::toggle("rme_auto_ref"),
            ExtraControlSpec::select(
                "rme_mono",
                &[
                    opt_i18n(0, "optOff", "Off"),
                    opt_i18n(1, "optOn", "On"),
                    opt_i18n(2, "optToLeft", "To Left"),
                ],
            ),
            ExtraControlSpec::select(
                "rme_polarity",
                &[
                    opt_i18n(0, "optOff", "Off"),
                    opt_i18n(1, "optBoth", "Both"),
                    opt_i18n(2, "optLeftChannel", "Left Channel"),
                    opt_i18n(3, "optRightChannel", "Right Channel"),
                ],
            ),
            ExtraControlSpec::toggle("rme_dim"),
            ExtraControlSpec::toggle("rme_auto_dark"),
        ];

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some(label.to_string()),
            peq_bands: 7, // 5 parametric bands + Bass shelf + Treble shelf
            peq_gain_min: -12.0,
            peq_gain_max: 12.0,
            peq_q_max: Some(9.9),
            filter_types: vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::HSQ,
                FilterType::LP,
                FilterType::HP,
            ],
            band_filter_types: Some(rme_band_filter_types()),
            band_q_max: Some(rme_band_q_max()),
            band_q_min: Some(rme_band_q_min()),
            band_freq_ranges: Some(rme_band_freq_ranges()),
            supports_ram_preview: true,
            has_peq_toggle: true,
            has_gain_mode: true,
            // Full 6-mode DA Filter (incl. SD LD / Brickwall) is exposed via `extra_controls` (`rme_da_filter`).
            has_dac_balance: true,
            balance_max: Some(100),
            extra_controls,
            instant_commit: true,
            ..Default::default()
        })
    }

    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let (_dev_id, map) = self.request_state_dump(path)?;
        let slot = self.meta_for(path).slot;
        let addrs = output_addrs_for_slot(slot);
        let dual = map
            .get(&(addrs.ch, CH_IDX_DUAL_EQ))
            .copied()
            .ok_or_else(|| "RME state dump incomplete: missing dual-EQ flag".to_string())?
            != 0;
        validate_rme_param_map(&map, addrs, dual)?;
        let (peq_enabled, bands) = decode_eq_bands_from_map(&map, addrs.eq_l);
        lock_unpoison(&self.devices)
            .entry(path.to_ascii_lowercase())
            .or_default()
            .dual_eq = dual;
        let bands_right = if dual {
            decode_eq_bands_from_map(&map, addrs.eq_r).1
        } else {
            Vec::new()
        };

        let da_filter_raw = map
            .get(&(addrs.ch, CH_IDX_DA_FILTER))
            .copied()
            .unwrap_or(0)
            .clamp(0, 5);
        let dac_filter = Some(rme_filter_to_dac(da_filter_raw));
        let gain_mode = map
            .get(&(addrs.ch, CH_IDX_REF_LEVEL))
            .copied()
            .and_then(|v| decode_gain_mode(slot, v));
        let dac_balance = map
            .get(&(addrs.ch, CH_IDX_BALANCE))
            .copied()
            .map(|v| v.clamp(-100, 100) as i8);

        let mut extra_values = BTreeMap::new();
        extra_values.insert("rme_output".to_string(), i32::from(slot));
        extra_values.insert("rme_da_filter".to_string(), da_filter_raw);
        extra_values.insert(
            "rme_crossfeed".to_string(),
            map.get(&(addrs.ch, CH_IDX_CROSSFEED))
                .copied()
                .unwrap_or(0)
                .clamp(0, 5),
        );
        extra_values.insert(
            "rme_loudness".to_string(),
            i32::from(map.get(&(addrs.ch, CH_IDX_LOUDNESS)).copied().unwrap_or(0) != 0),
        );
        extra_values.insert(
            "rme_loudness_bass".to_string(),
            map.get(&(addrs.ch, CH_IDX_LOUDNESS_BASS))
                .copied()
                .unwrap_or(14)
                .clamp(2, 20),
        );
        extra_values.insert(
            "rme_loudness_treble".to_string(),
            map.get(&(addrs.ch, CH_IDX_LOUDNESS_TREBLE))
                .copied()
                .unwrap_or(14)
                .clamp(2, 20),
        );
        extra_values.insert(
            "rme_loudness_ref".to_string(),
            map.get(&(addrs.ch, CH_IDX_LOUDNESS_REF))
                .copied()
                .unwrap_or(-60)
                .clamp(-180, -40),
        );
        extra_values.insert(
            "rme_auto_ref".to_string(),
            i32::from(map.get(&(addrs.ch, CH_IDX_AUTO_REF)).copied().unwrap_or(1) != 0),
        );
        extra_values.insert(
            "rme_mono".to_string(),
            map.get(&(addrs.ch, CH_IDX_MONO))
                .copied()
                .unwrap_or(0)
                .clamp(0, 2),
        );
        extra_values.insert(
            "rme_polarity".to_string(),
            map.get(&(addrs.ch, CH_IDX_POLARITY))
                .copied()
                .unwrap_or(0)
                .clamp(0, 3),
        );
        extra_values.insert(
            "rme_dim".to_string(),
            i32::from(map.get(&(addrs.ch, CH_IDX_DIM)).copied().unwrap_or(0) != 0),
        );
        extra_values.insert(
            "rme_auto_dark".to_string(),
            i32::from(
                map.get(&(ADDR_DEVICE, DEV_IDX_AUTO_DARK))
                    .copied()
                    .unwrap_or(0)
                    != 0,
            ),
        );

        Ok(HardwareState {
            peq_slot: slot,
            peq_enabled,
            bands,
            gain_mode,
            dac_filter,
            dac_balance,
            extra_values,
            dual_channel_peq: dual,
            bands_right,
            ..Default::default()
        })
    }

    fn apply_peq_ram(
        &self,
        path: &str,
        _slot: u8,
        _global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        let meta = self.meta_for(path);
        let dev_id = meta
            .device_id
            .unwrap_or_else(|| infer_device_id(Self::port_name(path)));
        let addrs = output_addrs_for_slot(meta.slot);

        let mut containers = vec![encode_param(addrs.ch, CH_IDX_DUAL_EQ, 0)?];
        containers.extend(encode_eq_channel_containers(addrs.eq_l, bands, Some(true))?);
        if meta.dual_eq {
            containers.extend(encode_eq_channel_containers(addrs.eq_r, bands, Some(true))?);
        }
        let msg = build_params_message(dev_id, &containers);
        win_midi::send_sysex(Self::port_name(path), &msg)?;
        lock_unpoison(&self.devices)
            .entry(path.to_ascii_lowercase())
            .or_default()
            .dual_eq = false;
        Ok(())
    }

    fn apply_dual_peq_ram(
        &self,
        path: &str,
        _slot: u8,
        _global_gain_db: f32,
        left_bands: &[PeqBand],
        right_bands: &[PeqBand],
    ) -> Result<(), String> {
        let meta = self.meta_for(path);
        let dev_id = meta
            .device_id
            .unwrap_or_else(|| infer_device_id(Self::port_name(path)));
        let addrs = output_addrs_for_slot(meta.slot);
        let msg = build_dual_eq_sysex(dev_id, addrs, left_bands, right_bands)?;
        win_midi::send_sysex(Self::port_name(path), &msg)?;
        lock_unpoison(&self.devices)
            .entry(path.to_ascii_lowercase())
            .or_default()
            .dual_eq = true;
        Ok(())
    }

    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        // RME ADI-2 applies and persists immediately upon CMD_TO_DEVICE (instant_commit = true).
        // Still apply `enabled == false` when saving/applying a profile with EQ disabled.
        if !enabled {
            return self.set_peq_enabled(path, slot, false);
        }
        Ok(())
    }

    fn set_peq_enabled(&self, path: &str, _slot: u8, enabled: bool) -> Result<(), String> {
        let meta = self.meta_for(path);
        let dev_id = meta
            .device_id
            .unwrap_or_else(|| infer_device_id(Self::port_name(path)));
        let addrs = output_addrs_for_slot(meta.slot);
        let containers = build_peq_enable_containers(addrs, meta.dual_eq, enabled)?;
        let msg = build_params_message(dev_id, &containers);
        win_midi::send_sysex(Self::port_name(path), &msg)
    }

    fn set_dac_filter(&self, path: &str, filter: DacFilter) -> Result<(), String> {
        let dev_id = self.cached_dev_id(path);
        let addrs = output_addrs_for_slot(self.meta_for(path).slot);
        let msg = build_params_message(
            dev_id,
            &[encode_param(
                addrs.ch,
                CH_IDX_DA_FILTER,
                dac_filter_to_rme(filter),
            )?],
        );
        win_midi::send_sysex(Self::port_name(path), &msg)
    }

    fn set_gain_mode(&self, path: &str, mode: GainMode) -> Result<(), String> {
        let dev_id = self.cached_dev_id(path);
        let slot = self.meta_for(path).slot;
        let raw = gain_mode_ref_level_raw(slot, mode)?;
        let addrs = output_addrs_for_slot(slot);
        let msg = build_params_message(dev_id, &[encode_param(addrs.ch, CH_IDX_REF_LEVEL, raw)?]);
        win_midi::send_sysex(Self::port_name(path), &msg)
    }

    fn set_dac_balance(&self, path: &str, balance: i8) -> Result<(), String> {
        let dev_id = self.cached_dev_id(path);
        let addrs = output_addrs_for_slot(self.meta_for(path).slot);
        let raw = (balance as i32).clamp(-100, 100);
        let msg = build_params_message(dev_id, &[encode_param(addrs.ch, CH_IDX_BALANCE, raw)?]);
        win_midi::send_sysex(Self::port_name(path), &msg)
    }

    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        if key == "rme_output" {
            let slot = (value.clamp(0, 2)) as u8;
            lock_unpoison(&self.devices)
                .entry(path.to_ascii_lowercase())
                .or_default()
                .slot = slot;
            return Ok(());
        }
        let meta = self.meta_for(path);
        let dev_id = meta
            .device_id
            .unwrap_or_else(|| infer_device_id(Self::port_name(path)));
        let addrs = output_addrs_for_slot(meta.slot);
        let container = match key {
            "rme_da_filter" => encode_param(addrs.ch, CH_IDX_DA_FILTER, value.clamp(0, 5))?,
            "rme_crossfeed" => encode_param(addrs.ch, CH_IDX_CROSSFEED, value.clamp(0, 5))?,
            "rme_loudness" => encode_param(addrs.ch, CH_IDX_LOUDNESS, i32::from(value != 0))?,
            "rme_loudness_bass" => {
                encode_param(addrs.ch, CH_IDX_LOUDNESS_BASS, value.clamp(2, 20))?
            }
            "rme_loudness_treble" => {
                encode_param(addrs.ch, CH_IDX_LOUDNESS_TREBLE, value.clamp(2, 20))?
            }
            "rme_loudness_ref" => {
                encode_param(addrs.ch, CH_IDX_LOUDNESS_REF, value.clamp(-180, -40))?
            }
            "rme_auto_ref" => encode_param(addrs.ch, CH_IDX_AUTO_REF, i32::from(value != 0))?,
            "rme_mono" => encode_param(addrs.ch, CH_IDX_MONO, value.clamp(0, 2))?,
            "rme_polarity" => encode_param(addrs.ch, CH_IDX_POLARITY, value.clamp(0, 3))?,
            "rme_dim" => encode_param(addrs.ch, CH_IDX_DIM, i32::from(value != 0))?,
            "rme_auto_dark" => encode_device_param(DEV_IDX_AUTO_DARK, u16::from(value != 0))?,
            _ => return Err(format!("Unsupported RME extra control: {key}")),
        };
        let msg = build_params_message(dev_id, &[container]);
        win_midi::send_sysex(Self::port_name(path), &msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn param_container_roundtrip_positive_and_negative() {
        for &(addr, idx, raw) in &[
            (7u8, 4u8, 12i32),
            (7, 4, -24),
            (6, 14, -100),
            (4, 6, 99),
            (11, 31, -2048),
            (15, 0, 2047),
        ] {
            let c = encode_param(addr, idx, raw).unwrap();
            assert!(c.iter().all(|&b| b < 0x80), "SysEx bytes must be 7-bit");
            assert_eq!(decode_param(&c).unwrap(), (addr, idx, raw));
        }
    }

    #[test]
    fn freq_container_factor_10_threshold() {
        let c_lo = encode_freq(7, 5, 1000.0).unwrap();
        assert_eq!(c_lo[1] & 0x10, 0);
        assert_eq!(decode_freq(&c_lo).unwrap(), (7, 5, 1000));

        let c_edge = encode_freq(7, 5, 2047.0).unwrap();
        assert_eq!(c_edge[1] & 0x10, 0);
        assert_eq!(decode_freq(&c_edge).unwrap(), (7, 5, 2047));

        let c_hi = encode_freq(7, 18, 6500.0).unwrap();
        assert_ne!(c_hi[1] & 0x10, 0);
        assert_eq!(decode_freq(&c_hi).unwrap(), (7, 18, 6500));

        let c_20k = encode_freq(7, 18, 20000.0).unwrap();
        assert_eq!(decode_freq(&c_20k).unwrap(), (7, 18, 20000));
    }

    #[test]
    fn sysex_encode_split_parse_and_7band_roundtrip() {
        let bands = vec![
            PeqBand {
                index: 0,
                enabled: true,
                filter_type: FilterType::LSQ,
                freq: 60.0,
                gain: 3.5,
                q: 0.7,
            },
            PeqBand {
                index: 1,
                enabled: true,
                filter_type: FilterType::PK,
                freq: 250.0,
                gain: -2.0,
                q: 1.4,
            },
            PeqBand {
                index: 2,
                enabled: true,
                filter_type: FilterType::PK,
                freq: 1000.0,
                gain: 0.0,
                q: 1.0,
            },
            PeqBand {
                index: 3,
                enabled: true,
                filter_type: FilterType::PK,
                freq: 3200.0,
                gain: -4.5,
                q: 2.5,
            },
            PeqBand {
                index: 4,
                enabled: true,
                filter_type: FilterType::HSQ,
                freq: 10000.0,
                gain: 2.0,
                q: 0.8,
            },
            PeqBand {
                index: 5,
                enabled: true,
                filter_type: FilterType::LSQ,
                freq: 85.0,
                gain: 1.5,
                q: 0.9,
            },
            PeqBand {
                index: 6,
                enabled: true,
                filter_type: FilterType::HSQ,
                freq: 6500.0,
                gain: -1.0,
                q: 0.7,
            },
        ];
        let containers =
            encode_eq_channel_containers(ADDR_PHONES_EQ_L, &bands, Some(true)).unwrap();
        let msg = build_params_message(DEV_ID_DAC, &containers);
        assert_eq!(&msg[0..6], &[0xF0, 0x00, 0x20, 0x0D, 0x71, 0x02]);
        assert_eq!(*msg.last().unwrap(), 0xF7);

        let msgs = split_sysex_messages(&msg);
        assert_eq!(msgs.len(), 1);
        let (dev_id, cmd, payload) = parse_sysex(&msgs[0]).unwrap();
        assert_eq!(dev_id, DEV_ID_DAC);
        assert_eq!(cmd, CMD_TO_DEVICE);

        let map = parse_params_map(payload);
        let (enabled, decoded) = decode_eq_bands_from_map(&map, ADDR_PHONES_EQ_L);
        assert!(enabled);
        assert_eq!(decoded.len(), 7);
        assert_eq!(decoded[0].filter_type, FilterType::LSQ);
        assert!((decoded[0].gain - 3.5).abs() < 0.01);
        assert!((decoded[3].freq - 3200.0).abs() < 1.0);
        assert!((decoded[3].gain - (-4.5)).abs() < 0.01);
        assert_eq!(decoded[4].filter_type, FilterType::HSQ);
        assert!((decoded[5].gain - 1.5).abs() < 0.01);
        assert!((decoded[6].freq - 6500.0).abs() < 1.0);
    }

    #[test]
    fn dual_eq_writes_independent_left_and_right_channels() {
        let left = vec![PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 100.0,
            gain: 4.0,
            q: 1.0,
        }];
        let right = vec![PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 100.0,
            gain: -4.0,
            q: 1.0,
        }];
        let msg = build_dual_eq_sysex(DEV_ID_PRO, output_addrs_for_slot(0), &left, &right).unwrap();
        let (_, _, payload) = parse_sysex(&msg).unwrap();
        let map = parse_params_map(payload);
        assert_eq!(map.get(&(ADDR_PHONES_CH, CH_IDX_DUAL_EQ)), Some(&1));
        assert_eq!(map.get(&(ADDR_PHONES_EQ_L, 4)), Some(&8));
        assert_eq!(map.get(&(ADDR_PHONES_EQ_R, 4)), Some(&-8));
    }

    #[test]
    fn device_param_roundtrip_for_auto_dark() {
        let c = encode_device_param(DEV_IDX_AUTO_DARK, 1).unwrap();
        assert!(c.iter().all(|&b| b < 0x80));
        assert_eq!(decode_device_param(&c).unwrap(), (DEV_IDX_AUTO_DARK, 1));
        let c0 = encode_device_param(DEV_IDX_AUTO_DARK, 0).unwrap();
        assert_eq!(decode_device_param(&c0).unwrap(), (DEV_IDX_AUTO_DARK, 0));
    }

    #[test]
    fn per_band_filter_menus_and_q_limits_match_hardware_band_types() {
        let menus = rme_band_filter_types();
        assert_eq!(menus.len(), 7);
        assert_eq!(
            menus[0],
            vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::HP,
                FilterType::LP
            ]
        );
        assert_eq!(menus[1], vec![FilterType::PK]);
        assert_eq!(menus[2], vec![FilterType::PK]);
        assert_eq!(menus[3], vec![FilterType::PK]);
        assert_eq!(
            menus[4],
            vec![FilterType::PK, FilterType::HSQ, FilterType::LP]
        );
        assert_eq!(menus[5], vec![FilterType::LSQ]);
        assert_eq!(menus[6], vec![FilterType::HSQ]);

        // Every advertised type must survive its SysEx code roundtrip.
        for ft in &menus[0] {
            assert_eq!(decode_band1_type(encode_band1_type(*ft)), *ft);
        }
        for ft in &menus[4] {
            assert_eq!(decode_band5_type(encode_band5_type(*ft)), *ft);
        }
        // Upstream excludes HSQ on band 1 and LSQ/HP on band 5.
        assert_eq!(encode_band1_type(FilterType::HSQ), 0);
        assert_eq!(encode_band5_type(FilterType::LSQ), 0);
        assert_eq!(encode_band5_type(FilterType::HP), 0);

        let caps = DriverCapabilities {
            driver_id: "rme".into(),
            peq_bands: 7,
            peq_q_max: Some(9.9),
            filter_types: vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::HSQ,
                FilterType::LP,
                FilterType::HP,
            ],
            band_filter_types: Some(rme_band_filter_types()),
            band_q_max: Some(rme_band_q_max()),
            band_q_min: Some(rme_band_q_min()),
            band_freq_ranges: Some(rme_band_freq_ranges()),
            ..Default::default()
        };
        assert_eq!(
            caps.filter_types_for_band(0),
            &[
                FilterType::PK,
                FilterType::LSQ,
                FilterType::HP,
                FilterType::LP
            ]
        );
        assert_eq!(caps.filter_types_for_band(2), &[FilterType::PK]);
        assert_eq!(
            caps.filter_types_for_band(4),
            &[FilterType::PK, FilterType::HSQ, FilterType::LP]
        );
        assert_eq!(caps.filter_types_for_band(5), &[FilterType::LSQ]);
        assert_eq!(caps.filter_types_for_band(6), &[FilterType::HSQ]);
        assert_eq!(
            caps.normalize_filter_type_for_band(1, FilterType::HSQ),
            FilterType::PK
        );
        assert_eq!(
            caps.normalize_filter_type_for_band(5, FilterType::PK),
            FilterType::LSQ
        );
        assert_eq!(
            caps.normalize_filter_type_for_band(6, FilterType::PK),
            FilterType::HSQ
        );
        assert_eq!(
            caps.normalize_filter_type_for_band(0, FilterType::HP),
            FilterType::HP
        );

        assert_eq!(caps.q_max_for_band_filter(0, FilterType::PK), 9.9);
        assert_eq!(caps.q_max_for_band_filter(4, FilterType::LP), 9.9);
        assert_eq!(caps.q_max_for_band_filter(5, FilterType::LSQ), 1.5);
        assert_eq!(caps.q_max_for_band_filter(6, FilterType::HSQ), 1.5);
        assert_eq!(caps.q_min_for_band_filter(0, FilterType::PK), 0.5);
        assert_eq!(caps.q_min_for_band_filter(5, FilterType::LSQ), 0.5);
        assert_eq!(caps.freq_range_for_band(0), (20.0, 20_000.0));
        assert_eq!(caps.freq_range_for_band(4), (20.0, 20_000.0));
        assert_eq!(caps.freq_range_for_band(5), (20.0, 150.0));
        assert_eq!(caps.freq_range_for_band(6), (3_000.0, 10_000.0));

        // Drivers without per-band metadata keep the global behavior.
        let plain = DriverCapabilities {
            filter_types: vec![FilterType::PK, FilterType::LSQ],
            peq_q_max: Some(10.0),
            ..Default::default()
        };
        assert_eq!(
            plain.filter_types_for_band(3),
            &[FilterType::PK, FilterType::LSQ]
        );
        assert_eq!(plain.q_max_for_band_filter(6, FilterType::PK), 10.0);
        assert_eq!(plain.q_min_for_band_filter(6, FilterType::PK), 0.1);
        assert_eq!(plain.freq_range_for_band(6), (20.0, 20_000.0));
    }

    #[test]
    fn peq_disable_clears_bass_treble_enable_on_active_eq_channels() {
        let addrs = output_addrs_for_slot(0);
        let single = build_peq_enable_containers(addrs, false, false).unwrap();
        assert_eq!(single.len(), 2);
        let map = parse_params_map(&single.concat());
        assert_eq!(map.get(&(ADDR_PHONES_EQ_L, EQ_IDX_ENABLE)), Some(&0));
        assert_eq!(map.get(&(ADDR_PHONES_EQ_L, EQ_IDX_BT_ENABLE)), Some(&0));
        assert!(!map.contains_key(&(ADDR_PHONES_EQ_R, EQ_IDX_ENABLE)));

        let dual = build_peq_enable_containers(addrs, true, false).unwrap();
        assert_eq!(dual.len(), 4);
        let map = parse_params_map(&dual.concat());
        for eq in [ADDR_PHONES_EQ_L, ADDR_PHONES_EQ_R] {
            assert_eq!(map.get(&(eq, EQ_IDX_ENABLE)), Some(&0));
            assert_eq!(map.get(&(eq, EQ_IDX_BT_ENABLE)), Some(&0));
        }

        // Enabling only writes index 2 and leaves shelf state untouched.
        let enable = build_peq_enable_containers(addrs, true, true).unwrap();
        assert_eq!(enable.len(), 2);
        let map = parse_params_map(&enable.concat());
        assert_eq!(map.get(&(ADDR_PHONES_EQ_L, EQ_IDX_ENABLE)), Some(&1));
        assert_eq!(map.get(&(ADDR_PHONES_EQ_R, EQ_IDX_ENABLE)), Some(&1));
        assert!(!map.contains_key(&(ADDR_PHONES_EQ_L, EQ_IDX_BT_ENABLE)));
        assert!(!map.contains_key(&(ADDR_PHONES_EQ_R, EQ_IDX_BT_ENABLE)));
    }

    #[test]
    fn decode_eq_enabled_and_shelf_state_are_consistent() {
        let addr = ADDR_PHONES_EQ_L;
        let mut map = HashMap::new();
        map.insert((addr, EQ_IDX_ENABLE), 1);
        map.insert((addr, EQ_IDX_BT_ENABLE), 1);
        let (enabled, bands) = decode_eq_bands_from_map(&map, addr);
        assert!(enabled);
        assert!(bands[5].enabled && bands[6].enabled);

        map.insert((addr, EQ_IDX_ENABLE), 0);
        map.insert((addr, EQ_IDX_BT_ENABLE), 0);
        let (enabled, bands) = decode_eq_bands_from_map(&map, addr);
        assert!(!enabled);
        assert!(!bands[5].enabled && !bands[6].enabled);
    }

    #[test]
    fn line_out_ref_level_is_not_treated_as_headphone_gain() {
        assert_eq!(gain_mode_ref_level_raw(0, GainMode::Low), Ok(0));
        assert_eq!(gain_mode_ref_level_raw(0, GainMode::High), Ok(1));
        assert!(gain_mode_ref_level_raw(1, GainMode::Low).is_err());
        assert!(gain_mode_ref_level_raw(1, GainMode::High).is_err());
        assert!(gain_mode_ref_level_raw(2, GainMode::Low).is_err());

        assert_eq!(decode_gain_mode(0, 0), Some(GainMode::Low));
        assert_eq!(decode_gain_mode(0, 3), Some(GainMode::High));
        assert_eq!(decode_gain_mode(1, 0), None);
        assert_eq!(decode_gain_mode(1, 3), None);
        assert_eq!(decode_gain_mode(2, 1), None);
    }

    #[test]
    fn midi_send_timeout_is_reported_as_error() {
        assert!(midi_send_result(0, true).is_ok());
        assert!(midi_send_result(0, false).is_err());
        assert!(midi_send_result(5, true).is_err());

        assert!(wait_for_done(
            || true,
            std::time::Duration::from_millis(50),
            std::time::Duration::from_millis(1)
        ));
        let mut calls = 0;
        assert!(wait_for_done(
            || {
                calls += 1;
                calls >= 3
            },
            std::time::Duration::from_millis(200),
            std::time::Duration::from_millis(1)
        ));
        assert!(!wait_for_done(
            || false,
            std::time::Duration::from_millis(10),
            std::time::Duration::from_millis(1)
        ));
    }

    #[test]
    fn state_dump_accepts_only_matching_device_id() {
        let payload = encode_param(ADDR_PHONES_CH, CH_IDX_DUAL_EQ, 0).unwrap();
        let matching = build_sysex(DEV_ID_PRO, CMD_TO_REMOTE, &payload);
        let other = build_sysex(DEV_ID_DAC, CMD_TO_REMOTE, &payload);
        let device_cmd = build_sysex(DEV_ID_PRO, CMD_TO_DEVICE, &payload);

        assert!(
            parse_state_dump_for_device(&[other.clone(), device_cmd], DEV_ID_PRO).is_none()
        );
        let map = parse_state_dump_for_device(&[other, matching], DEV_ID_PRO).unwrap();
        assert_eq!(map.get(&(ADDR_PHONES_CH, CH_IDX_DUAL_EQ)), Some(&0));
    }
}
