use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
#[cfg(windows)]
use std::thread;
#[cfg(windows)]
use std::time::{Duration, Instant};

use crate::drivers::{DacDriver, HidDeviceInfo};
use crate::model::{
    default_band_freq, default_peq_band, opt_i18n, DacWorkMode, DriverCapabilities,
    ExtraControlSpec, FilterType, HardwareState, PeqBand, WorkModeLabels,
};
use crate::state::lock_unpoison;

// HiBy FC series USB HID driver (docs/IMPLEMENTATION_HANDOVER.md §2.6 & §4.3).
// Matches VID 0x32BB PID [4,5,8,10] or VID 0x22E1 on usagePage 0xFF32 (usage 3), Report ID 5, 61 bytes.
// Never touches AUTH_DEVICE or DFU endpoints.

const HIBY_VID_PRIMARY: u16 = 0x32BB;
const HIBY_VID_ALT: u16 = 0x22E1;
const HIBY_PIDS: &[u16] = &[4, 5, 8, 10];
const HIBY_USAGE_PAGE: u16 = 0xFF32;

pub const REPORT_ID: u8 = 5;
pub const REPORT_LEN: usize = 61;
pub const NUM_BANDS: u8 = 10;

pub const CMD_GET_PROTOCOL_VERSION: u32 = 6;
pub const CMD_SET_PEQ_PARAMS: u32 = 7;
pub const CMD_GET_PEQ_PARAMS: u32 = 9;
pub const CMD_GET_POWER_MODE: u32 = 10;
pub const CMD_GET_FUNCTION_LIST: u32 = 0x1000_000B;
pub const CMD_SET_POWER_MODE: u32 = 0x1000_000F;
pub const CMD_SET_LIGHT_SCREEN_AUTO_OFF: u32 = 0x1000_0010;
pub const CMD_SET_MQA_ENABLE: u32 = 0x1000_0011;
pub const CMD_SET_SOUND_SPECTRUM_MODE: u32 = 0x1000_0012;
pub const CMD_SET_FAN_MODE: u32 = 0x1000_0013;

const SUB_PREAMP: u8 = 1;
const SUB_BAND_PARAM: u8 = 2;
const SUB_PEQ_SWITCH: u8 = 3;

const GET_IDX_PREAMP: u8 = 10;
const GET_IDX_PEQ_ENABLE: u8 = 11;

pub const FUNC_BIT_PEQ: u8 = 1;
pub const FUNC_BIT_POWER_MODE: u8 = 2;
pub const FUNC_BIT_LIGHT_AND_SCREEN: u8 = 4;
pub const FUNC_BIT_SOUND_SPECTRUM: u8 = 8;
pub const FUNC_BIT_MQA_RENDER: u8 = 16;

pub struct HibyDriver {
    proto_v1: Mutex<HashMap<String, bool>>,
}

impl HibyDriver {
    pub fn new() -> Self {
        Self {
            proto_v1: Mutex::new(HashMap::new()),
        }
    }

    #[cfg(windows)]
    fn is_v1(&self, path: &str) -> bool {
        lock_unpoison(&self.proto_v1)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or(false)
    }

    #[cfg(windows)]
    fn send_and_read(
        ch: &crate::drivers::win_hid::HidChannel,
        cmd: u32,
        payload: &[u8],
        timeout_ms: u64,
    ) -> Result<[u8; REPORT_LEN], String> {
        let pkt = build_hiby_packet(cmd, payload);
        ch.send_output_payload(REPORT_ID, &pkt, 600)?;

        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(20, 200) as u32;
            let Some(rx) = ch.read_input_until(rem)? else {
                continue;
            };
            if let Some(result) = match_hiby_response(&rx, cmd) {
                return result;
            }
        }
        Err(format!("Timeout waiting for HiBy CMD 0x{cmd:X}"))
    }
}

/// Matches a HiBy input report against `expect_cmd`.
/// Returns `None` for unrelated/malformed reports (caller keeps waiting), and
/// `Some(Err(_))` when the matching command reports a non-zero device status.
pub(crate) fn match_hiby_response(
    rx: &[u8],
    expect_cmd: u32,
) -> Option<Result<[u8; REPORT_LEN], String>> {
    let body = if rx.len() > REPORT_LEN && rx[0] == REPORT_ID {
        &rx[1..1 + REPORT_LEN]
    } else if rx.len() >= REPORT_LEN {
        &rx[..REPORT_LEN]
    } else {
        return None;
    };
    let rx_cmd = u32::from_le_bytes([body[0], body[1], body[2], body[3]]);
    if rx_cmd != expect_cmd || !verify_hiby_checksum(body) {
        return None;
    }
    let status = body[4];
    if status != 0 {
        return Some(Err(format!(
            "HiBy CMD 0x{expect_cmd:X} failed with status 0x{status:02X}"
        )));
    }
    let mut out = [0u8; REPORT_LEN];
    out.copy_from_slice(body);
    Some(Ok(out))
}

impl DacDriver for HibyDriver {
    fn id(&self) -> &'static str {
        "hiby"
    }

    fn display_name(&self) -> &'static str {
        "HiBy"
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        let vid_ok = (hid.vid == HIBY_VID_PRIMARY && HIBY_PIDS.contains(&hid.pid))
            || hid.vid == HIBY_VID_ALT;
        if !vid_ok || hid.usage_page != HIBY_USAGE_PAGE {
            return None;
        }
        if hid.usage != 0 && hid.usage != 3 {
            return None;
        }
        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some("HiBy HID (10B PEQ)".to_string()),
            peq_bands: NUM_BANDS,
            peq_gain_min: -12.0,
            peq_gain_max: 12.0,
            peq_q_max: None,
            shelf_q_is_slope: false,
            peq_uses_soft_eq: false,
            filter_types: vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ],
            supports_ram_preview: false,
            has_peq_toggle: true,
            has_global_gain: true,
            global_gain_range_db: None,
            has_gain_mode: false,
            has_medium_gain: false,
            has_dac_filter: false,
            dac_filters: Vec::new(),
            has_dac_work_mode: true,
            dac_work_mode_labels: Some(WorkModeLabels::new(
                "workModePowerNormal",
                "workModePowerSave",
            )),
            has_dac_balance: false,
            balance_max: None,
            has_mic_gain: false,
            has_led_switch: true,
            has_dre_switch: false,
            has_depop_switch: false,
            peq_slots: Vec::new(),
            extra_controls: vec![
                ExtraControlSpec::toggle("hiby_mqa"),
                ExtraControlSpec::select(
                    "hiby_spectrum",
                    &[
                        opt_i18n(0, "optOff", "Off"),
                        opt_i18n(1, "optVuMeter", "VU Meter"),
                        opt_i18n(2, "optSpectrum", "Spectrum"),
                    ],
                ),
                ExtraControlSpec::select(
                    "hiby_fan",
                    &[
                        opt_i18n(0, "optOff", "Off"),
                        opt_i18n(1, "optOn", "On"),
                        opt_i18n(2, "optAuto", "Auto"),
                    ],
                ),
            ],
            is_software_eq: false,
            write_only: false,
            instant_commit: true,
            ..Default::default()
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        let is_v1 = Self::send_and_read(&ch, CMD_GET_PROTOCOL_VERSION, &[], 400)
            .map(|r| r[6] <= 1 && r[7] == 0)
            .unwrap_or(false);
        lock_unpoison(&self.proto_v1).insert(path.to_ascii_lowercase(), is_v1);
        let base = if is_v1 { 0usize } else { 6usize };

        let func_mask = Self::send_and_read(&ch, CMD_GET_FUNCTION_LIST, &[], 400)
            .ok()
            .map(|r| parse_function_list_mask(&r, is_v1))
            .unwrap_or(FUNC_BIT_PEQ);

        let mut extra_values = BTreeMap::new();
        let (dac_work_mode, led_enabled) = if (func_mask
            & (FUNC_BIT_POWER_MODE
                | FUNC_BIT_LIGHT_AND_SCREEN
                | FUNC_BIT_SOUND_SPECTRUM
                | FUNC_BIT_MQA_RENDER))
            != 0
        {
            match Self::send_and_read(&ch, CMD_GET_POWER_MODE, &[], 350) {
                Ok(r) => {
                    let (wm, led) = parse_hiby_power_status(&r, is_v1);
                    let (mqa, spectrum, fan) = parse_hiby_extra_status(&r, is_v1);
                    if (func_mask & FUNC_BIT_MQA_RENDER) != 0 {
                        extra_values.insert("hiby_mqa".to_string(), i32::from(mqa));
                    }
                    if (func_mask & FUNC_BIT_SOUND_SPECTRUM) != 0 {
                        extra_values.insert("hiby_spectrum".to_string(), i32::from(spectrum));
                    }
                    if let Some(f) = fan {
                        extra_values.insert("hiby_fan".to_string(), i32::from(f));
                    }
                    (
                        if (func_mask & FUNC_BIT_POWER_MODE) != 0 {
                            Some(wm)
                        } else {
                            None
                        },
                        if (func_mask & FUNC_BIT_LIGHT_AND_SCREEN) != 0 {
                            Some(led)
                        } else {
                            None
                        },
                    )
                }
                Err(_) => (None, None),
            }
        } else {
            (None, None)
        };

        let preamp_rx = Self::send_and_read(&ch, CMD_GET_PEQ_PARAMS, &[GET_IDX_PREAMP], 400)
            .map_err(|error| format!("HiBy preamp readback failed: {error}"))?;
        let preamp_raw = i32::from_le_bytes([
            preamp_rx[base + 1],
            preamp_rx[base + 2],
            preamp_rx[base + 3],
            preamp_rx[base + 4],
        ]);
        let preamp_db = ((preamp_raw as f32) / 100.0).clamp(-12.0, 12.0);

        let peq_enabled_rx =
            Self::send_and_read(&ch, CMD_GET_PEQ_PARAMS, &[GET_IDX_PEQ_ENABLE], 400)
                .map_err(|error| format!("HiBy PEQ enable readback failed: {error}"))?;
        let peq_enabled = peq_enabled_rx[base + 1] != 0;

        let mut bands = Vec::with_capacity(NUM_BANDS as usize);
        for i in 0..NUM_BANDS {
            let fallback = default_band_freq(i as usize, NUM_BANDS as usize);
            let r = Self::send_and_read(&ch, CMD_GET_PEQ_PARAMS, &[i], 450)
                .map_err(|error| format!("HiBy PEQ band {} readback failed: {error}", i + 1))?;
            bands.push(parse_hiby_band(&r, i, is_v1, fallback));
        }

        Ok(HardwareState {
            firmware_version: None,
            peq_slot: 0,
            peq_enabled,
            global_gain_db: preamp_db,
            bands,
            gain_mode: None,
            dac_filter: None,
            dac_work_mode,
            dac_balance: None,
            mic_gain_db: None,
            led_enabled,
            dre_enabled: None,
            depop_enabled: None,
            extra_values,
            dual_channel_peq: false,
            bands_right: Vec::new(),
            soft_dsp_extras: Default::default(),
        })
    }

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("HiBy HID requires Windows".to_string())
    }

    #[cfg(windows)]
    fn apply_peq_ram(
        &self,
        path: &str,
        _slot: u8,
        global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        let is_v1 = self.is_v1(path);

        // 1. Write preamp + 30ms settle (§4.3)
        let preamp_payload = encode_hiby_preamp_payload(global_gain_db);
        let _ = Self::send_and_read(&ch, CMD_SET_PEQ_PARAMS, &preamp_payload, 500)?;
        thread::sleep(Duration::from_millis(30));

        // 2. Write each band + 30ms settle (§4.3)
        for band in bands.iter().take(NUM_BANDS as usize) {
            let payload = encode_hiby_band_payload(band);
            let _ = Self::send_and_read(&ch, CMD_SET_PEQ_PARAMS, &payload, 500)?;
            thread::sleep(Duration::from_millis(30));
        }

        // 3. Mandatory readback verification (§4.3 hard requirement)
        for band in bands.iter().take(NUM_BANDS as usize) {
            let r = Self::send_and_read(&ch, CMD_GET_PEQ_PARAMS, &[band.index], 450)?;
            let got = parse_hiby_band(&r, band.index, is_v1, band.freq);
            if !hiby_band_matches(band, &got) {
                return Err(format!(
                    "HiBy EQ readback mismatch on band {} (expected {:.0}Hz/{:.2}dB, got {:.0}Hz/{:.2}dB)",
                    band.index + 1,
                    band.freq,
                    band.gain,
                    got.freq,
                    got.gain
                ));
            }
        }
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
        Err("HiBy HID requires Windows".to_string())
    }

    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        self.set_peq_enabled(path, slot, enabled)
    }

    #[cfg(windows)]
    fn set_peq_enabled(&self, path: &str, _slot: u8, enabled: bool) -> Result<(), String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        let _ = Self::send_and_read(
            &ch,
            CMD_SET_PEQ_PARAMS,
            &[SUB_PEQ_SWITCH, if enabled { 1 } else { 0 }],
            500,
        )?;
        thread::sleep(Duration::from_millis(30));
        Ok(())
    }

    #[cfg(not(windows))]
    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("HiBy HID requires Windows".to_string())
    }

    #[cfg(windows)]
    fn set_dac_work_mode(&self, path: &str, mode: DacWorkMode) -> Result<(), String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        let _ = Self::send_and_read(
            &ch,
            CMD_SET_POWER_MODE,
            &[encode_hiby_power_mode(mode)],
            500,
        )?;
        Ok(())
    }

    #[cfg(not(windows))]
    fn set_dac_work_mode(&self, _path: &str, _mode: DacWorkMode) -> Result<(), String> {
        Err("HiBy HID requires Windows".to_string())
    }

    #[cfg(windows)]
    fn set_led_enabled(&self, path: &str, enabled: bool) -> Result<(), String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        // HiBy SET_LIGHT_SCREEN_AUTO_OFF: 0 = auto-off disabled (LED/screen stays ON), 1 = auto-off enabled
        let auto_off = u8::from(!enabled);
        let _ = Self::send_and_read(&ch, CMD_SET_LIGHT_SCREEN_AUTO_OFF, &[auto_off], 500)?;
        Ok(())
    }

    #[cfg(not(windows))]
    fn set_led_enabled(&self, _path: &str, _enabled: bool) -> Result<(), String> {
        Err("HiBy HID requires Windows".to_string())
    }

    #[cfg(windows)]
    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        match key {
            "hiby_mqa" => {
                let _ = Self::send_and_read(&ch, CMD_SET_MQA_ENABLE, &[u8::from(value != 0)], 500)?;
                Ok(())
            }
            "hiby_spectrum" => {
                let mode = (value.clamp(0, 2)) as u8;
                let _ = Self::send_and_read(&ch, CMD_SET_SOUND_SPECTRUM_MODE, &[mode], 500)?;
                Ok(())
            }
            "hiby_fan" => {
                if self.is_v1(path) {
                    return Err("HiBy fan mode requires protocol V2".to_string());
                }
                let mode = (value.clamp(0, 2)) as u8;
                let _ = Self::send_and_read(&ch, CMD_SET_FAN_MODE, &[mode], 500)?;
                for attempt in 0..6 {
                    if attempt > 0 {
                        thread::sleep(Duration::from_millis(100));
                    }
                    let status = Self::send_and_read(&ch, CMD_GET_POWER_MODE, &[], 350)?;
                    if parse_hiby_extra_status(&status, false).2 == Some(mode) {
                        return Ok(());
                    }
                }
                Err("HiBy device did not confirm the requested fan mode".to_string())
            }
            _ => Err(format!("Unsupported HiBy extra control: {key}")),
        }
    }
}

/// Computes HiBy XOR checksum: `(reportId ^ XOR(buf[0..59])) & 0xFF` (§4.3).
pub fn hiby_checksum(packet_without_crc: &[u8]) -> u8 {
    let mut acc = REPORT_ID;
    for &b in packet_without_crc.iter().take(59) {
        acc ^= b;
    }
    acc
}

pub fn verify_hiby_checksum(pkt: &[u8]) -> bool {
    pkt.len() >= REPORT_LEN && pkt[60] == hiby_checksum(&pkt[..59])
}

/// Builds a 61-byte HiBy report body (excluding Report ID byte `5`):
/// `[0..4]=cmd u32 LE`, `[4..59]=payload (max 55B)`, `[59]=0`, `[60]=XOR checksum`.
pub fn build_hiby_packet(cmd: u32, payload: &[u8]) -> [u8; REPORT_LEN] {
    let mut pkt = [0u8; REPORT_LEN];
    pkt[0..4].copy_from_slice(&cmd.to_le_bytes());
    let n = payload.len().min(55);
    pkt[4..4 + n].copy_from_slice(&payload[..n]);
    pkt[59] = 0;
    pkt[60] = hiby_checksum(&pkt[..59]);
    pkt
}

pub fn encode_hiby_preamp_payload(preamp_db: f32) -> [u8; 5] {
    let scaled = (preamp_db.clamp(-12.0, 12.0) * 100.0).round() as i32;
    let mut out = [0u8; 5];
    out[0] = SUB_PREAMP;
    out[1..5].copy_from_slice(&scaled.to_le_bytes());
    out
}

pub fn encode_hiby_filter_type(ft: FilterType) -> u32 {
    match ft {
        FilterType::LSQ => 1,
        FilterType::HSQ => 2,
        _ => 0,
    }
}

pub fn decode_hiby_filter_type(raw: u32) -> FilterType {
    match raw {
        1 => FilterType::LSQ,
        2 => FilterType::HSQ,
        _ => FilterType::PK,
    }
}

/// Encodes `SET_PEQ_PARAMS` BAND_PARAM payload (25 bytes):
/// `[2, band(u32), on(u32), filterType(u32), freq(u32), q*100(u32), gain*100(i32)]` (§4.3).
pub fn encode_hiby_band_payload(band: &PeqBand) -> [u8; 25] {
    let mut out = [0u8; 25];
    out[0] = SUB_BAND_PARAM;
    out[1..5].copy_from_slice(&(band.index as u32).to_le_bytes());
    out[5..9].copy_from_slice(&(if band.enabled { 1u32 } else { 0u32 }).to_le_bytes());
    out[9..13].copy_from_slice(&encode_hiby_filter_type(band.filter_type).to_le_bytes());
    out[13..17].copy_from_slice(&(band.freq.clamp(20.0, 20_000.0).round() as u32).to_le_bytes());
    out[17..21].copy_from_slice(&((band.q.clamp(0.2, 16.0) * 100.0).round() as u32).to_le_bytes());
    out[21..25]
        .copy_from_slice(&((band.gain.clamp(-12.0, 12.0) * 100.0).round() as i32).to_le_bytes());
    out
}

/// Parses 25-byte `GET_PEQ_PARAMS` band block starting at `offset = is_v1 ? 0 : 6` (§4.3).
pub fn parse_hiby_band(pkt: &[u8], index: u8, is_v1: bool, fallback_freq: f32) -> PeqBand {
    let base = if is_v1 { 0usize } else { 6usize };
    if pkt.len() < base + 25 {
        return default_peq_band(index, fallback_freq);
    }
    let freq_raw = u32::from_le_bytes([pkt[base + 1], pkt[base + 2], pkt[base + 3], pkt[base + 4]]);
    let on_raw = u32::from_le_bytes([pkt[base + 5], pkt[base + 6], pkt[base + 7], pkt[base + 8]]);
    let ft_raw = u32::from_le_bytes([
        pkt[base + 9],
        pkt[base + 10],
        pkt[base + 11],
        pkt[base + 12],
    ]);
    let q_raw = u32::from_le_bytes([
        pkt[base + 17],
        pkt[base + 18],
        pkt[base + 19],
        pkt[base + 20],
    ]);
    let gain_raw = i32::from_le_bytes([
        pkt[base + 21],
        pkt[base + 22],
        pkt[base + 23],
        pkt[base + 24],
    ]);

    PeqBand {
        index,
        enabled: on_raw != 0,
        filter_type: decode_hiby_filter_type(ft_raw),
        freq: if freq_raw >= 20 {
            (freq_raw as f32).clamp(20.0, 20_000.0)
        } else {
            fallback_freq
        },
        gain: ((gain_raw as f32) / 100.0).clamp(-12.0, 12.0),
        q: if q_raw >= 20 {
            ((q_raw as f32) / 100.0).clamp(0.2, 16.0)
        } else {
            1.0
        },
    }
}

pub fn parse_function_list_mask(pkt: &[u8], is_v1: bool) -> u8 {
    let idx = if is_v1 { 3 } else { 9 };
    pkt.get(idx).copied().unwrap_or(FUNC_BIT_PEQ)
}

#[cfg(test)]
pub fn parse_function_list_has_peq(pkt: &[u8], is_v1: bool) -> bool {
    (parse_function_list_mask(pkt, is_v1) & FUNC_BIT_PEQ) != 0
}

/// HiBy `Er` power mode: 0 = NORMAL (`ClassAB`), 1 = POWER_SAVE (`ClassH`).
pub fn encode_hiby_power_mode(mode: DacWorkMode) -> u8 {
    match mode {
        DacWorkMode::ClassAB => 0,
        DacWorkMode::ClassH => 1,
    }
}

/// Parses `GET_POWER_MODE` (`0x0A`) status payload at `base = is_v1 ? 0 : 6`:
/// `[powerMode, lightScreenAutoOff, mqaEnabled, soundSpectrumMode]`.
/// Returns `(dac_work_mode, led_enabled)` where `led_enabled = lightScreenAutoOff == 0`.
pub fn parse_hiby_power_status(pkt: &[u8], is_v1: bool) -> (DacWorkMode, bool) {
    let base = if is_v1 { 0usize } else { 6usize };
    let pm = pkt.get(base).copied().unwrap_or(0);
    let auto_off = pkt.get(base + 1).copied().unwrap_or(0);
    let work_mode = if pm == 1 {
        DacWorkMode::ClassH
    } else {
        DacWorkMode::ClassAB
    };
    (work_mode, auto_off == 0)
}

/// Parses extra status fields from `GET_POWER_MODE` (`0x0A`):
/// `[powerMode, lightScreenAutoOff, mqaEnabled, soundSpectrumMode, fanMode?(V2)]`.
pub fn parse_hiby_extra_status(pkt: &[u8], is_v1: bool) -> (bool, u8, Option<u8>) {
    let base = if is_v1 { 0usize } else { 6usize };
    let mqa = pkt.get(base + 2).copied().unwrap_or(0) != 0;
    let spectrum = pkt.get(base + 3).copied().unwrap_or(0).min(2);
    let fan = if !is_v1 {
        pkt.get(base + 4).copied().filter(|&v| v <= 2)
    } else {
        None
    };
    (mqa, spectrum, fan)
}

pub fn hiby_band_matches(expected: &PeqBand, actual: &PeqBand) -> bool {
    let exp_freq = expected.freq.clamp(20.0, 20_000.0).round();
    let exp_gain = expected.gain.clamp(-12.0, 12.0);
    let exp_q = expected.q.clamp(0.2, 16.0);
    expected.enabled == actual.enabled
        && encode_hiby_filter_type(expected.filter_type)
            == encode_hiby_filter_type(actual.filter_type)
        && (exp_freq - actual.freq.round()).abs() < 1.0
        && ((exp_gain * 100.0).round() - (actual.gain * 100.0).round()).abs() < 1.0
        && ((exp_q * 100.0).round() - (actual.q * 100.0).round()).abs() < 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hiby_packet_checksum_and_band_roundtrip() {
        let band = PeqBand {
            index: 4,
            enabled: true,
            filter_type: FilterType::HSQ,
            freq: 8000.0,
            gain: -3.25,
            q: 0.71,
        };
        let payload = encode_hiby_band_payload(&band);
        assert_eq!(payload[0], SUB_BAND_PARAM);
        let pkt = build_hiby_packet(CMD_SET_PEQ_PARAMS, &payload);
        assert_eq!(pkt.len(), 61);
        assert_eq!(pkt[59], 0);
        assert!(verify_hiby_checksum(&pkt));

        // Build V2 GET_PEQ_PARAMS response block at offset 6
        let mut rx = [0u8; REPORT_LEN];
        rx[0..4].copy_from_slice(&CMD_GET_PEQ_PARAMS.to_le_bytes());
        rx[4] = 0; // status SUCCESS
        rx[6] = SUB_BAND_PARAM;
        rx[7..11].copy_from_slice(&8000u32.to_le_bytes());
        rx[11..15].copy_from_slice(&1u32.to_le_bytes());
        rx[15..19].copy_from_slice(&2u32.to_le_bytes()); // HSQ
        rx[19..23].copy_from_slice(&4u32.to_le_bytes());
        rx[23..27].copy_from_slice(&71u32.to_le_bytes());
        rx[27..31].copy_from_slice(&(-325i32).to_le_bytes());
        rx[60] = hiby_checksum(&rx[..59]);
        assert!(verify_hiby_checksum(&rx));

        let parsed = parse_hiby_band(&rx, 4, false, 1000.0);
        assert!(hiby_band_matches(&band, &parsed));

        let matched = match_hiby_response(&rx, CMD_GET_PEQ_PARAMS)
            .expect("matching command response")
            .expect("status 0 response");
        assert_eq!(matched, rx);
    }

    #[test]
    fn hiby_response_uses_le_cmd_and_rejects_error_status() {
        let mut ok = [0u8; REPORT_LEN];
        ok[0..4].copy_from_slice(&CMD_GET_FUNCTION_LIST.to_le_bytes());
        ok[4] = 0;
        ok[60] = hiby_checksum(&ok[..59]);
        assert!(match_hiby_response(&ok, CMD_GET_FUNCTION_LIST).is_some_and(|r| r.is_ok()));

        // Non-zero device status must surface as an explicit error
        let mut bad_status = ok;
        bad_status[4] = 0x02;
        bad_status[60] = hiby_checksum(&bad_status[..59]);
        let err = match_hiby_response(&bad_status, CMD_GET_FUNCTION_LIST)
            .expect("matching cmd with error status")
            .expect_err("status must be rejected");
        assert!(err.contains("status 0x02"), "unexpected error: {err}");

        // Wrong command (even with valid checksum) is ignored so the caller keeps reading
        let mut wrong_cmd = [0u8; REPORT_LEN];
        wrong_cmd[0..4].copy_from_slice(&CMD_GET_POWER_MODE.to_le_bytes());
        wrong_cmd[4] = 0;
        wrong_cmd[60] = hiby_checksum(&wrong_cmd[..59]);
        assert!(match_hiby_response(&wrong_cmd, CMD_GET_FUNCTION_LIST).is_none());

        // Bad checksum is ignored
        let mut bad_crc = ok;
        bad_crc[60] ^= 0xFF;
        assert!(match_hiby_response(&bad_crc, CMD_GET_FUNCTION_LIST).is_none());

        // Prefixed report (Report ID + 61-byte body) also matches
        let mut prefixed = vec![REPORT_ID];
        prefixed.extend_from_slice(&ok);
        assert!(match_hiby_response(&prefixed, CMD_GET_FUNCTION_LIST).is_some_and(|r| r.is_ok()));
    }

    #[test]
    fn hiby_probe_and_function_list() {
        let drv = HibyDriver::new();
        let hid = HidDeviceInfo {
            path: "hid://hiby".into(),
            transport: crate::drivers::TransportKind::Hid,
            vid: HIBY_VID_PRIMARY,
            pid: 4,
            version: 0,
            manufacturer: Some("HiBy".into()),
            product: Some("HiBy FC4".into()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: HIBY_USAGE_PAGE,
            usage: 3,
            input_report_len: 62,
            output_report_len: 62,
            feature_report_len: 0,
            input_report_ids: vec![5],
            output_report_ids: vec![5],
        };
        let caps = drv.probe(&hid).expect("HiBy FC4 should match");
        assert_eq!(caps.peq_bands, 10);
        assert!(caps.has_global_gain);
        assert!(caps.has_dac_work_mode);
        assert!(caps.has_led_switch);

        let mut fn_pkt = [0u8; REPORT_LEN];
        fn_pkt[9] = FUNC_BIT_PEQ | FUNC_BIT_POWER_MODE | FUNC_BIT_LIGHT_AND_SCREEN;
        assert!(parse_function_list_has_peq(&fn_pkt, false));
        assert_eq!(
            parse_function_list_mask(&fn_pkt, false),
            FUNC_BIT_PEQ | FUNC_BIT_POWER_MODE | FUNC_BIT_LIGHT_AND_SCREEN
        );
        fn_pkt[9] = 0;
        assert!(!parse_function_list_has_peq(&fn_pkt, false));

        // Power mode + light/screen auto-off parsing & packet builders
        let mut pm_rx = [0u8; REPORT_LEN];
        pm_rx[6] = 1; // POWER_SAVE -> ClassH
        pm_rx[7] = 1; // auto-off ON -> led_enabled = false
        assert_eq!(
            parse_hiby_power_status(&pm_rx, false),
            (DacWorkMode::ClassH, false)
        );
        pm_rx[6] = 0; // NORMAL -> ClassAB
        pm_rx[7] = 0; // auto-off OFF -> led_enabled = true
        assert_eq!(
            parse_hiby_power_status(&pm_rx, false),
            (DacWorkMode::ClassAB, true)
        );

        let set_pm = build_hiby_packet(
            CMD_SET_POWER_MODE,
            &[encode_hiby_power_mode(DacWorkMode::ClassH)],
        );
        assert!(verify_hiby_checksum(&set_pm));
        assert_eq!(
            u32::from_le_bytes([set_pm[0], set_pm[1], set_pm[2], set_pm[3]]),
            CMD_SET_POWER_MODE
        );
        assert_eq!(set_pm[4], 1);

        let set_led = build_hiby_packet(CMD_SET_LIGHT_SCREEN_AUTO_OFF, &[0]);
        assert!(verify_hiby_checksum(&set_led));
        assert_eq!(
            u32::from_le_bytes([set_led[0], set_led[1], set_led[2], set_led[3]]),
            CMD_SET_LIGHT_SCREEN_AUTO_OFF
        );
        assert_eq!(set_led[4], 0);

        // Extra status fields: MQA, sound spectrum, V2 fan mode + contextual work mode labels
        let wm_lbl = caps.dac_work_mode_labels.expect("HiBy power mode labels");
        assert_eq!(wm_lbl.ab_key, "workModePowerNormal");
        assert_eq!(wm_lbl.h_key, "workModePowerSave");
        let mut ex_rx = [0u8; REPORT_LEN];
        ex_rx[8] = 1; // mqaEnabled
        ex_rx[9] = 2; // SPECTRUM
        ex_rx[10] = 2; // fanMode = AUTO
        assert_eq!(parse_hiby_extra_status(&ex_rx, false), (true, 2, Some(2)));
        assert_eq!(parse_hiby_extra_status(&ex_rx, true), (false, 0, None));
    }
}
