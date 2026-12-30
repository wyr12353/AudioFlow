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

/// Fosi Audio USB HID driver (`DS3`, `ZH3`, `ZH1`, `C1`, `C3`).
///
/// All models share the 63-byte `0x77` Report ID 0x01 command family verified from official
/// `cc.fosiaudio.com` JS, with per-model VID/PID, transport, and PEQ protocol differences:
/// - **DS3** (`152A:8751 / 889B / 88DB`): 8-band PEQ (32-band on fw >= 1.4.15), custom slots `7..=11`,
///   Feature Report writes + per-band Output Report commit.
/// - **ZH3** (`152A:889B` + product `ZH3`): 8-band PEQ, custom slots `6..=9` (modes `0..=9`),
///   Output Report commands + Feature Report readback (`0x8A`/`0x8B` mode control).
/// - **ZH1** (`152A:8988 / 8989` or product `ZH1`): 8-band PEQ, custom slots `6..=9`,
///   Output Report `0x77` PEQ commands + `55 AA 00 EE 39 10` passthrough frames for `PEQ_MODE` (`0x08`).
/// - **C1 / C3** (`152A` / `152B`): 10-band FPS PEQ (`0xB5..0xBA`, `0xC6`/`0xC7`), `PK/LSQ/HSQ/LP/HP`,
///   pre-gain (`-30..=0 dB` on C1), custom slots `0..=9`, instant commit per band.
///
/// Unsupported Fosi families sharing VID `0x152A` (`Q8`, `DA30`, `K9`, `MD3`) and
/// third-party devices sharing `0x152A` (Topping, JDS Labs, SMSL) are explicitly excluded.
const FOSI_VID: u16 = 0x152A;
const FOSI_VID_ALT: u16 = 0x152B;
const FOSI_PID_DS3_UAC1: u16 = 0x80D5;
const FOSI_PID_DS3_ALT_1: u16 = 0x8751;
const FOSI_PID_DS3_ZH3_SHARED: u16 = 0x889B;
const FOSI_PID_DS3_ALT_2: u16 = 0x88DB;
const FOSI_PID_ZH1_UAC1: u16 = 0x8988;
const FOSI_PID_ZH1_UAC2: u16 = 0x8989;
const FOSI_PID_C1_UAC1: u16 = 0x26C1;
const FOSI_PID_C1_UAC2: u16 = 0x27C1;
const FOSI_PID_C3_UAC1: u16 = 0x889C;
const FOSI_PID_C3_UAC1_V3: u16 = 0x26C3;
const FOSI_PID_C3_20C1: u16 = 0x20C1;
const FOSI_PID_C3_21C1: u16 = 0x21C1;
const FOSI_PID_C3_7DOT1: u16 = 0x8D77;
const FOSI_PID_C3_7DOT1_V1: u16 = 0x27C3;
const FOSI_PID_C3_UAC2: u16 = 0x8977;
const FOSI_PID_TOPPING_SHARED: u16 = 0x8750;
const FOSI_PID_JDS_ELEMENT_IV: u16 = 0x88FA;

const REPORT_ID: u8 = 0x01;
const HEADER: u8 = 0x77;

const DS3_CUSTOM_SLOT_MIN: u8 = 7;
const DS3_CUSTOM_SLOT_MAX: u8 = 11;
const ZH_CUSTOM_SLOT_MIN: u8 = 6;
const ZH_CUSTOM_SLOT_MAX: u8 = 9;
const FPS_CUSTOM_SLOT_MIN: u8 = 0;
const FPS_CUSTOM_SLOT_MAX: u8 = 9;
const FOSI_DEFAULT_Q: f32 = 0.71;
const FOSI_FPS_DEFAULT_Q: f32 = 0.707;
const FOSI_MIN_32_BAND_FW: &str = "1.4.15";

const FOSI_DEFAULT_FREQS_8: [f32; 8] = [32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0];

const FOSI_FPS_DEFAULT_FREQS_10: [f32; 10] = [
    63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 6000.0, 8000.0, 16000.0,
];

const FOSI_DEFAULT_FREQS_32: [f32; 32] = [
    20.0, 25.0, 31.5, 40.0, 50.0, 63.0, 80.0, 100.0, 125.0, 160.0, 200.0, 250.0, 315.0, 400.0,
    500.0, 630.0, 800.0, 1000.0, 1250.0, 1600.0, 2000.0, 2500.0, 3150.0, 4000.0, 5000.0, 6300.0,
    8000.0, 10000.0, 12500.0, 16000.0, 20000.0, 20000.0,
];

const CMD_SET_EQ_MODE: u8 = 0x8A;
const CMD_GET_EQ_MODE: u8 = 0x8B;
const CMD_SET_EQ_PARAMS: u8 = 0x8D;
const CMD_GET_EQ_PARAMS: u8 = 0x8E;
const CMD_INIT_MODE_COUNT: u8 = 0x91;
const CMD_SAVE_EQ_MODE: u8 = 0x92;
const CMD_SET_EQ_ENABLE: u8 = 0x9D;
const CMD_GET_EQ_ENABLE: u8 = 0x9E;
const CMD_GET_SAMPLE_FORMAT: u8 = 0x9F;
const CMD_GET_FIRMWARE_VERSION: u8 = 0xA6;

// C1 / C3 10-band FPS PEQ command family (`_t` / `pt` in cc.fosiaudio.com)
const CMD_FPS_SET_MODULE_ENABLE: u8 = 0xB5;
const CMD_FPS_GET_MODULE_ENABLE: u8 = 0xB6;
const CMD_FPS_SET_EQ_MODE: u8 = 0xB7;
const CMD_FPS_GET_EQ_MODE: u8 = 0xB8;
const CMD_FPS_SET_EQ_BAND: u8 = 0xB9;
const CMD_FPS_GET_EQ_BAND: u8 = 0xBA;
const CMD_FPS_SET_PRE_GAIN: u8 = 0xC6;
const CMD_FPS_GET_PRE_GAIN: u8 = 0xC7;

const FPS_FT_PEAKING: u8 = 0;
const FPS_FT_LOW_SHELF: u8 = 1;
const FPS_FT_HIGH_SHELF: u8 = 2;
const FPS_FT_LOW_PASS: u8 = 3;
const FPS_FT_HIGH_PASS: u8 = 4;

// ZH1 MCU passthrough parameter framing (`55 AA 00 EE 39 ... <sum8>`) from cc.fosiaudio.com
const ZH1_HEAD_0: u8 = 0x55;
const ZH1_HEAD_1: u8 = 0xAA;
const ZH1_APP_VERSION: u8 = 0x00;
const ZH1_CMD_PASSTHROUGH: u8 = 0xEE;
const ZH1_DATA_LEN: u8 = 57;
const ZH1_OP_PARAMETER: u8 = 0x10;
const ZH1_PARAM_GET: u8 = 0x00;
const ZH1_PARAM_SET: u8 = 0x01;
const ZH1_ADDR_PEQ_MODE: u8 = 0x08;

const FT_BYPASS: u8 = 0;
const FT_PEAKING: u8 = 2;
const FT_LOW_SHELF: u8 = 9;
const FT_HIGH_SHELF: u8 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FosiModel {
    #[default]
    Ds3,
    Zh3,
    Zh1,
    C1,
    C3,
}

impl FosiModel {
    fn is_fps_peq(self) -> bool {
        matches!(self, FosiModel::C1 | FosiModel::C3)
    }

    fn default_custom_range(self) -> (u8, u8) {
        match self {
            FosiModel::Ds3 => (DS3_CUSTOM_SLOT_MIN, DS3_CUSTOM_SLOT_MAX),
            FosiModel::Zh3 | FosiModel::Zh1 => (ZH_CUSTOM_SLOT_MIN, ZH_CUSTOM_SLOT_MAX),
            FosiModel::C1 | FosiModel::C3 => (FPS_CUSTOM_SLOT_MIN, FPS_CUSTOM_SLOT_MAX),
        }
    }

    fn display_label(self) -> &'static str {
        match self {
            FosiModel::Ds3 => "Fosi Audio DS3",
            FosiModel::Zh3 => "Fosi Audio ZH3",
            FosiModel::Zh1 => "Fosi Audio ZH1",
            FosiModel::C1 => "Fosi Audio C1",
            FosiModel::C3 => "Fosi Audio C3",
        }
    }

    fn scheme_label(self) -> &'static str {
        match self {
            FosiModel::Ds3 => "Fosi Audio DS3 HID (8B)",
            FosiModel::Zh3 => "Fosi Audio ZH3 HID (8B)",
            FosiModel::Zh1 => "Fosi Audio ZH1 HID (8B)",
            FosiModel::C1 => "Fosi Audio C1 FPS PEQ (10B)",
            FosiModel::C3 => "Fosi Audio C3 FPS PEQ (10B)",
        }
    }

    fn pre_gain_range_db(self) -> (f32, f32) {
        match self {
            FosiModel::C1 => (-30.0, 0.0),
            FosiModel::C3 => (-12.0, 12.0),
            _ => (-12.0, 12.0),
        }
    }

    /// Official `cc.fosiaudio.com` ZH3/ZH1/C1/C3 controllers transmit `0x77` requests via Output Report
    /// and read responses via Feature Report; DS3 uses Feature Report writes + Output Report commit.
    fn uses_output_report_commands(self) -> bool {
        matches!(
            self,
            FosiModel::Zh3 | FosiModel::Zh1 | FosiModel::C1 | FosiModel::C3
        )
    }
}

fn is_excluded_fosi_pid(pid: u16) -> bool {
    matches!(
        pid,
        // Q8
        0x8982 | 0x8983
        // DA30 (UAC1/UAC2/DFU)
        | 0x8991 | 0x8992 | 0x5982
    )
}

fn is_excluded_fosi_product(upper: &str) -> bool {
    upper.contains("SMSL")
        || upper.contains("SU-3")
        || upper.contains("SU3")
        || upper.contains("D150")
        || upper.contains("DA30")
        || upper.contains("DA 30")
        || upper.contains("MD3")
        || has_model_token(upper, "Q8")
        || has_model_token(upper, "K9")
}

fn has_model_token(upper: &str, token: &str) -> bool {
    upper
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|part| part == token)
}

pub fn match_fosi_model(hid: &HidDeviceInfo) -> Option<FosiModel> {
    if !matches!(hid.vid, FOSI_VID | FOSI_VID_ALT)
        || hid.pid == FOSI_PID_JDS_ELEMENT_IV
        || hid.pid == FOSI_PID_TOPPING_SHARED
        || hid.pid == FOSI_PID_DS3_UAC1
        || is_excluded_fosi_pid(hid.pid)
    {
        return None;
    }
    let p = hid.product.as_deref().unwrap_or("").to_ascii_uppercase();
    let combined = format!(
        "{} {}",
        hid.manufacturer.as_deref().unwrap_or(""),
        hid.product.as_deref().unwrap_or("")
    )
    .to_ascii_uppercase();
    if is_excluded_fosi_product(&combined) {
        return None;
    }
    if !hid.output_report_ids.contains(&REPORT_ID) && hid.feature_report_len < 22 {
        return None;
    }

    if matches!(hid.pid, FOSI_PID_C1_UAC1 | FOSI_PID_C1_UAC2)
        || (has_model_token(&p, "C1")
            && (combined.contains("FOSI") || combined.contains("STEPSENSE")))
    {
        return Some(FosiModel::C1);
    }
    if matches!(
        hid.pid,
        FOSI_PID_C3_UAC1 | FOSI_PID_C3_20C1 | FOSI_PID_C3_21C1
    ) || (hid.vid == FOSI_VID_ALT
        && matches!(hid.pid, FOSI_PID_C3_UAC1_V3 | FOSI_PID_C3_7DOT1_V1))
        || (hid.vid == FOSI_VID && matches!(hid.pid, FOSI_PID_C3_7DOT1 | FOSI_PID_C3_UAC2))
        || (has_model_token(&p, "C3") && combined.contains("FOSI"))
    {
        return Some(FosiModel::C3);
    }

    if hid.vid != FOSI_VID {
        return None;
    }

    if has_model_token(&p, "ZH1")
        || p.ends_with("ZH1")
        || matches!(hid.pid, FOSI_PID_ZH1_UAC1 | FOSI_PID_ZH1_UAC2)
    {
        return Some(FosiModel::Zh1);
    }
    if has_model_token(&p, "ZH3") || p.ends_with("ZH3") {
        return Some(FosiModel::Zh3);
    }
    if has_model_token(&p, "DS3")
        || (combined.contains("FOSI")
            && matches!(
                hid.pid,
                FOSI_PID_DS3_ALT_1 | FOSI_PID_DS3_ZH3_SHARED | FOSI_PID_DS3_ALT_2
            ))
    {
        return Some(FosiModel::Ds3);
    }
    None
}

#[derive(Debug, Clone, Copy, Default)]
struct FosiDeviceMeta {
    model: FosiModel,
    slot: Option<u8>,
    mode_count: Option<(u8, u8)>,
    band_count: Option<u8>,
    fps_modules: Option<(u8, u8)>,
}

pub struct FosiDriver {
    devices: Mutex<HashMap<String, FosiDeviceMeta>>,
}

impl FosiDriver {
    pub fn new() -> Self {
        Self {
            devices: Mutex::new(HashMap::new()),
        }
    }

    fn meta_for(&self, path: &str) -> FosiDeviceMeta {
        lock_unpoison(&self.devices)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or_default()
    }

    #[cfg(windows)]
    fn set_mode_on_channel(
        ch: &crate::drivers::win_hid::HidChannel,
        model: FosiModel,
        slot: u8,
    ) -> Result<(), String> {
        match model {
            FosiModel::Ds3 => {
                ch.set_feature_payload(REPORT_ID, &fosi_cmd(CMD_SET_EQ_MODE, &[slot]))
            }
            FosiModel::Zh3 => {
                ch.send_output_payload(REPORT_ID, &fosi_cmd(CMD_SET_EQ_MODE, &[slot]), 600)
            }
            FosiModel::Zh1 => {
                let wire = encode_zh1_peq_mode_wire(slot)?;
                let frame = build_zh1_passthrough_frame(ZH1_PARAM_SET, ZH1_ADDR_PEQ_MODE, &[wire]);
                ch.send_output_payload(REPORT_ID, &frame, 600)
            }
            FosiModel::C1 | FosiModel::C3 => {
                // Official FPS controllers never assume `0xB7` applied without readback:
                // C3 reads the 0xB7 Feature response and C1 reads back via 0xB8 GET.
                // Verify via 0xB8 here (covers both controllers uniformly).
                ch.send_output_payload(REPORT_ID, &fosi_cmd(CMD_FPS_SET_EQ_MODE, &[slot]), 600)?;
                for attempt in 0..3 {
                    if read_fosi_fps_eq_mode(ch) == Some(slot) {
                        return Ok(());
                    }
                    if attempt < 2 {
                        thread::sleep(Duration::from_millis(20));
                    }
                }
                Err(format!(
                    "Fosi FPS mode switch to {slot} could not be verified via 0xB8 readback"
                ))
            }
        }
    }

    #[cfg(windows)]
    fn set_peq_enabled_on_channel(
        &self,
        ch: &crate::drivers::win_hid::HidChannel,
        path: &str,
        slot: u8,
        enabled: bool,
    ) -> Result<(), String> {
        let meta = self.meta_for(path);
        if meta.model.is_fps_peq() {
            // Preserve live DRC & StepSense FPS switches before updating eqEnable via 0xB5.
            let live_mods = read_fosi_fps_module_enable(ch).or_else(|| {
                thread::sleep(Duration::from_millis(20));
                read_fosi_fps_module_enable(ch)
            });
            let Some((drc_en, fps_en)) = live_mods.map(|(d, f, _)| (d, f)).or(meta.fps_modules)
            else {
                return Err(
                    "Unable to read Fosi FPS module enable state (0xB6); refusing to overwrite DRC/FPS switches"
                        .to_string(),
                );
            };
            let preset = resolve_fosi_custom_slot(slot, meta.model, None);
            if enabled {
                Self::set_mode_on_channel(ch, meta.model, preset)?;
                thread::sleep(Duration::from_millis(20));
            }
            let pkt = encode_fosi_fps_module_enable(drc_en, fps_en, u8::from(enabled));
            ch.send_output_payload(REPORT_ID, &pkt, 600)?;
            // Official FPS helper `Yp` verifies module switches by polling 0xB6 for up
            // to 500 ms. Never return Ok or cache target flags on an unverified write.
            let expected_eq = u8::from(enabled);
            let deadline = std::time::Instant::now() + Duration::from_millis(500);
            let mut verified = false;
            while std::time::Instant::now() < deadline {
                if read_fosi_fps_module_enable(ch)
                    .is_some_and(|(d, f, e)| d == drc_en && f == fps_en && e == expected_eq)
                {
                    verified = true;
                    break;
                }
                thread::sleep(Duration::from_millis(40));
            }
            if !verified {
                return Err(
                    "Fosi FPS module enable write could not be verified via 0xB6".to_string(),
                );
            }
            {
                let mut guard = lock_unpoison(&self.devices);
                let entry = guard.entry(path.to_ascii_lowercase()).or_default();
                entry.fps_modules = Some((drc_en, fps_en));
                if enabled {
                    entry.slot = Some(preset);
                }
            }
            return Ok(());
        }
        let enable_pkt = fosi_cmd(CMD_SET_EQ_ENABLE, &[u8::from(enabled)]);
        ch.send_output_payload(REPORT_ID, &enable_pkt, 600)?;
        let ack = poll_fosi_feature_matching(ch, 500, |b| fosi_enable_ack_matches(b, enabled))
            .ok_or_else(|| {
                "Fosi Audio EQ enable (0x9D) timed out without a valid response".to_string()
            })?;
        validate_fosi_enable_ack_for(&ack, Some(enabled))?;
        if enabled {
            let preset = resolve_fosi_custom_slot(slot, meta.model, meta.mode_count);
            Self::set_mode_on_channel(ch, meta.model, preset)?;
            thread::sleep(Duration::from_millis(25));
            lock_unpoison(&self.devices)
                .entry(path.to_ascii_lowercase())
                .or_default()
                .slot = Some(preset);
        }
        Ok(())
    }
}

fn is_fosi_custom_mode(mode: u8, model: FosiModel, mode_count: Option<(u8, u8)>) -> bool {
    if let Some((total, predefined)) = mode_count {
        if total > predefined {
            return mode >= predefined && mode < total;
        }
    }
    let (min_slot, max_slot) = model.default_custom_range();
    (min_slot..=max_slot).contains(&mode)
}

fn resolve_fosi_custom_slot(slot: u8, model: FosiModel, mode_count: Option<(u8, u8)>) -> u8 {
    if is_fosi_custom_mode(slot, model, mode_count) {
        return slot;
    }
    if let Some((total, predefined)) = mode_count {
        if total > predefined {
            return predefined;
        }
    }
    model.default_custom_range().0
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
        let minor = parts
            .next()
            .and_then(|p| p.parse::<u32>().ok())
            .unwrap_or(0);
        let patch = parts
            .next()
            .and_then(|p| p.parse::<u32>().ok())
            .unwrap_or(0);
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
    fosi_eq_band_count_for_model(FosiModel::Ds3, mode, mode_count, fw)
}

pub fn fosi_eq_band_count_for_model(
    model: FosiModel,
    mode: u8,
    mode_count: Option<(u8, u8)>,
    fw: Option<&str>,
) -> u8 {
    match model {
        FosiModel::Ds3 => {
            if is_fosi_custom_mode(mode, model, mode_count)
                && fosi_firmware_at_least(fw, FOSI_MIN_32_BAND_FW)
            {
                32
            } else {
                8
            }
        }
        FosiModel::Zh3 | FosiModel::Zh1 => 8,
        FosiModel::C1 | FosiModel::C3 => 10,
    }
}

fn fosi_fps_default_band(index: u8) -> PeqBand {
    PeqBand {
        index,
        enabled: true,
        filter_type: FilterType::PK,
        freq: FOSI_FPS_DEFAULT_FREQS_10
            .get(index as usize)
            .copied()
            .unwrap_or(1_000.0),
        gain: 0.0,
        q: FOSI_FPS_DEFAULT_Q,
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

pub(crate) fn build_xmos_77_cmd(cmd: u8, args: &[u8]) -> [u8; 63] {
    let mut pkt = [0u8; 63];
    pkt[0] = HEADER;
    pkt[1] = cmd;
    let n = args.len().min(61);
    pkt[2..2 + n].copy_from_slice(&args[..n]);
    pkt
}

fn fosi_cmd(cmd: u8, args: &[u8]) -> [u8; 63] {
    build_xmos_77_cmd(cmd, args)
}

/// ZH1 `PEQ_MODE` wire values are 1-based (wire = slot + 1); wire 0 means
/// EQ off / no mode and must never decode as slot 0. Documented custom slots
/// are 6..=9, so slot 9 maps to wire 10.
const ZH1_PEQ_MODE_WIRE_MIN: u8 = 1;
const ZH1_PEQ_MODE_WIRE_MAX: u8 = 10;

fn encode_zh1_peq_mode_wire(slot: u8) -> Result<u8, String> {
    let wire = slot
        .checked_add(1)
        .ok_or_else(|| format!("Fosi ZH1 PEQ slot {slot} out of range"))?;
    if !(ZH1_PEQ_MODE_WIRE_MIN..=ZH1_PEQ_MODE_WIRE_MAX).contains(&wire) {
        return Err(format!(
            "Fosi ZH1 PEQ slot {slot} out of range (wire {wire} not in {}..={})",
            ZH1_PEQ_MODE_WIRE_MIN, ZH1_PEQ_MODE_WIRE_MAX
        ));
    }
    Ok(wire)
}

fn decode_zh1_peq_mode_wire(wire: u8) -> Option<u8> {
    (ZH1_PEQ_MODE_WIRE_MIN..=ZH1_PEQ_MODE_WIRE_MAX)
        .contains(&wire)
        .then(|| wire - 1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Zh1ModeRead {
    Slot(u8),
    /// Wire value 0: PEQ off / no active mode (not slot 0, not a cached slot).
    Off,
    /// No valid response from the device.
    Unknown,
}

/// Builds a 63-byte ZH1 MCU passthrough parameter frame (`55 AA 00 EE 39 10 <op> <addr> <len> [data...] <sum8>`).
pub fn build_zh1_passthrough_frame(sub_cmd: u8, addr: u8, values: &[u8]) -> [u8; 63] {
    let mut frame = [0u8; 63];
    frame[0] = ZH1_HEAD_0;
    frame[1] = ZH1_HEAD_1;
    frame[2] = ZH1_APP_VERSION;
    frame[3] = ZH1_CMD_PASSTHROUGH;
    frame[4] = ZH1_DATA_LEN;
    let payload = &mut frame[5..62];
    payload[0] = ZH1_OP_PARAMETER;
    payload[1] = sub_cmd;
    payload[2] = addr;
    let n = values.len().min(53);
    payload[3] = n as u8;
    if sub_cmd == ZH1_PARAM_SET {
        payload[4..4 + n].copy_from_slice(&values[..n]);
    }
    let checksum: u8 = frame[..62].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    frame[62] = checksum;
    frame
}

/// Parses a ZH1 MCU passthrough parameter response frame and returns `(address, values)`.
pub fn parse_zh1_passthrough_frame(raw: &[u8]) -> Option<(u8, Vec<u8>)> {
    let body = if raw.len() >= 64 && raw[0] == REPORT_ID && raw[1] == ZH1_HEAD_0 {
        &raw[1..64]
    } else if raw.len() >= 63 && raw[0] == ZH1_HEAD_0 {
        &raw[..63]
    } else {
        return None;
    };
    if body[0] != ZH1_HEAD_0
        || body[1] != ZH1_HEAD_1
        || body[3] != ZH1_CMD_PASSTHROUGH
        || body[4] != ZH1_DATA_LEN
    {
        return None;
    }
    let expected_sum: u8 = body[..62].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    if body[62] != expected_sum {
        return None;
    }
    let payload = &body[5..62];
    if payload[0] != ZH1_OP_PARAMETER {
        return None;
    }
    let addr = payload[2];
    let len = usize::from(payload[3]).min(53);
    Some((addr, payload[4..4 + len].to_vec()))
}

pub fn validate_fosi_enable_ack(raw: &[u8]) -> Result<(), String> {
    validate_fosi_enable_ack_for(raw, None)
}

/// Validates an official XMOS `0x92` save response (`body[2]` status == 0).
pub fn validate_fosi_save_status(raw: &[u8]) -> Result<(), String> {
    let body = normalize_fosi_report(raw)
        .ok_or_else(|| "Fosi save response is not a 0x77 report".to_string())?;
    if body.len() < 3 || body[1] != CMD_SAVE_EQ_MODE {
        return Err("Fosi save response command mismatch".to_string());
    }
    if body[2] != 0 {
        return Err(format!("Fosi save mode rejected (status={})", body[2]));
    }
    Ok(())
}

/// Official `Ds3Client.setEqEnable` (`0x9D`) replies on Feature Report with payload
/// `[status, enabled, mode]` (i.e. body `[0x77, 0x9D, status, enabled, mode]`). Any
/// stale or non-`0x9D` report must never be treated as a successful EQ toggle.
/// Predicate for polling `0x9D` responses: skip stale ACKs left over from a prior
/// toggle with a different echoed state (or feature snapshot leftovers), while
/// still returning firmware error statuses immediately for diagnostics.
fn fosi_enable_ack_matches(body: &[u8], expected: bool) -> bool {
    body.len() >= 5
        && body[1] == CMD_SET_EQ_ENABLE
        && (body[3] == u8::from(expected) || body[2] != 0)
}

/// Parses a `0x9E` GET EQ enable response (`[0x77, 0x9E, enable, mode]`).
pub fn parse_fosi_enable_status(raw: &[u8]) -> Option<(bool, u8)> {
    let body = normalize_fosi_report(raw)?;
    (body.len() >= 4 && body[1] == CMD_GET_EQ_ENABLE).then(|| (body[2] == 1, body[3]))
}

fn validate_fosi_enable_ack_for(raw: &[u8], expected_enabled: Option<bool>) -> Result<(), String> {
    let Some(body) = normalize_fosi_report(raw) else {
        return Err("Fosi Audio EQ enable response is not a 0x77 XMOS report".to_string());
    };
    if body.len() < 5 || body[1] != CMD_SET_EQ_ENABLE {
        return Err("Fosi Audio EQ enable response command mismatch".to_string());
    }
    if body[2] != 0 {
        return Err(format!(
            "Fosi Audio rejected EQ enable command (status={})",
            body[2]
        ));
    }
    if let Some(expected) = expected_enabled {
        if body[3] != u8::from(expected) {
            return Err(format!(
                "Fosi Audio EQ enable state mismatch (reported={}, expected={})",
                body[3] == 1,
                expected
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
        let model = match_fosi_model(hid)?;
        {
            let mut guard = lock_unpoison(&self.devices);
            let meta = guard.entry(hid.path.to_ascii_lowercase()).or_default();
            meta.model = model;
        }
        let (min_slot, max_slot) = model.default_custom_range();
        let peq_slots: Vec<ExtraControlOption> = (min_slot..=max_slot)
            .map(|slot| {
                ExtraControlOption::i18n_num(
                    i32::from(slot),
                    "peqSlotCustom",
                    (slot - min_slot + 1) as u32,
                    "Custom",
                )
            })
            .collect();

        if model.is_fps_peq() {
            return Some(DriverCapabilities {
                driver_id: self.id().to_string(),
                driver_name: model.display_label().to_string(),
                scheme_label: Some(model.scheme_label().to_string()),
                peq_bands: 10,
                peq_gain_min: -12.0,
                peq_gain_max: 12.0,
                peq_q_max: Some(10.0),
                filter_types: vec![
                    FilterType::PK,
                    FilterType::LSQ,
                    FilterType::HSQ,
                    FilterType::LP,
                    FilterType::HP,
                ],
                has_peq_toggle: true,
                has_global_gain: true,
                global_gain_range_db: Some(model.pre_gain_range_db()),
                instant_commit: true,
                peq_slots,
                ..Default::default()
            });
        }

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: model.display_label().to_string(),
            scheme_label: Some(model.scheme_label().to_string()),
            peq_bands: 8,
            peq_gain_min: -12.0,
            peq_gain_max: 12.0,
            peq_q_max: Some(10.0),
            filter_types: vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ],
            has_peq_toggle: true,
            peq_slots,
            ..Default::default()
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let model = self.meta_for(path).model;
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        let firmware_version = read_fosi_firmware_version(&ch);

        if model.is_fps_peq() {
            let (drc_en, fps_en, eq_en) = read_fosi_fps_module_enable(&ch)
                .ok_or_else(|| "Unable to read Fosi FPS module enable state (0xB6)".to_string())?;
            let reported_slot = read_fosi_fps_eq_mode(&ch)
                .ok_or_else(|| "Unable to read Fosi FPS active EQ mode (0xB8)".to_string())?;
            let meta = self.meta_for(path);
            let active_slot = if is_fosi_custom_mode(reported_slot, model, None) {
                reported_slot
            } else {
                meta.slot
                    .filter(|&s| is_fosi_custom_mode(s, model, None))
                    .unwrap_or(0)
            };

            let (pg_min, pg_max) = model.pre_gain_range_db();
            let global_gain_db = match read_fosi_fps_pre_gain(&ch, active_slot) {
                Some(gain) => gain.clamp(pg_min, pg_max),
                None if model == FosiModel::C3 => 0.0,
                None => {
                    return Err(format!(
                        "Unable to read Fosi FPS pre-gain (0xC7) for mode {active_slot}"
                    ));
                }
            };

            let mut bands = Vec::with_capacity(10);
            for i in 0..10u8 {
                let Some(band) = read_fosi_fps_band(&ch, active_slot, i) else {
                    return Err(
                        "Fosi FPS PEQ readback was incomplete; refusing to report a flat curve"
                            .to_string(),
                    );
                };
                bands.push(band);
                thread::sleep(Duration::from_millis(12));
            }

            // Update cached state only after the full readback succeeded.
            {
                let mut guard = lock_unpoison(&self.devices);
                let meta = guard.entry(path.to_ascii_lowercase()).or_default();
                meta.model = model;
                meta.fps_modules = Some((drc_en, fps_en));
                meta.band_count = Some(10);
                if is_fosi_custom_mode(reported_slot, model, None) {
                    meta.slot = Some(reported_slot);
                }
            }

            return Ok(HardwareState {
                firmware_version,
                peq_slot: active_slot,
                peq_enabled: eq_en != 0,
                global_gain_db,
                bands,
                ..Default::default()
            });
        }

        let fs = read_fosi_sample_rate(&ch)
            .map(|rate| rate as f32)
            .unwrap_or(48_000.0);
        let mode_count = read_fosi_mode_count(&ch, model);

        // Query EQ enable status & active preset mode (0x9E: [0x77, 0x9E, enable, mode]).
        // Use the model's command transport (Feature Report on DS3, Output Report on ZH1/ZH3)
        // with fallback so DS3 firmware that answers 0x9E on Feature Reports stays readable.
        let use_output_9e = model.uses_output_report_commands();
        let (mut peq_enabled, mode_from_enable) = query_fosi_feature(
            &ch,
            &fosi_cmd(CMD_GET_EQ_ENABLE, &[]),
            use_output_9e,
            350,
            |b| b.len() >= 4 && b[1] == CMD_GET_EQ_ENABLE,
        )
        .or_else(|| {
            query_fosi_feature(
                &ch,
                &fosi_cmd(CMD_GET_EQ_ENABLE, &[]),
                !use_output_9e,
                250,
                |b| b.len() >= 4 && b[1] == CMD_GET_EQ_ENABLE,
            )
        })
        .and_then(|raw| parse_fosi_enable_status(&raw))
        .ok_or_else(|| "Fosi EQ enable status (0x9E) read failed".to_string())?;
        let mut reported_mode = Some(mode_from_enable);

        // ZH3 reads active mode via `0x8B [0xFF]`; ZH1 reads via `55 AA` passthrough `PEQ_MODE (0x08)`.
        let mut zh1_mode_off = false;
        match model {
            FosiModel::Zh3 => {
                let mode = read_zh3_current_mode(&ch)
                    .ok_or_else(|| "Fosi ZH3 active mode (0x8B) read failed".to_string())?;
                reported_mode = Some(mode);
            }
            FosiModel::Zh1 => match read_zh1_current_mode(&ch) {
                Zh1ModeRead::Slot(mode) => reported_mode = Some(mode),
                Zh1ModeRead::Off => {
                    zh1_mode_off = true;
                    peq_enabled = false;
                    reported_mode = None;
                }
                Zh1ModeRead::Unknown => {
                    return Err("Fosi ZH1 active mode (PEQ_MODE) read failed".to_string());
                }
            },
            FosiModel::Ds3 | FosiModel::C1 | FosiModel::C3 => {}
        }

        // read_state must stay side-effect free: never switch the active preset
        // while polling. A built-in (non-custom) preset stays selected; readback
        // uses the cached custom slot until the user explicitly picks a slot.
        let meta = self.meta_for(path);
        let effective_mc = mode_count.or(meta.mode_count);
        // `Some(Some(slot))` sets the cached slot, `Some(None)` clears it (ZH1 wire 0),
        // `None` leaves the cached slot untouched (built-in preset stays selected).
        let mut cache_slot_update: Option<Option<u8>> = None;
        let active_slot = if zh1_mode_off {
            cache_slot_update = Some(None);
            resolve_fosi_custom_slot(0, model, effective_mc)
        } else if let Some(mode) =
            reported_mode.filter(|&m| is_fosi_custom_mode(m, model, effective_mc))
        {
            cache_slot_update = Some(Some(mode));
            mode
        } else {
            meta.slot
                .filter(|&s| is_fosi_custom_mode(s, model, effective_mc))
                .unwrap_or_else(|| resolve_fosi_custom_slot(0, model, effective_mc))
        };
        let band_count = fosi_eq_band_count_for_model(
            model,
            active_slot,
            effective_mc,
            firmware_version.as_deref(),
        );

        let mut bands = Vec::with_capacity(band_count as usize);
        for i in 0..band_count {
            let default_band = fosi_default_band(i, band_count);
            let req = fosi_cmd(CMD_GET_EQ_PARAMS, &[active_slot, i]);
            let parsed =
                query_fosi_feature(&ch, &req, model.uses_output_report_commands(), 350, |b| {
                    b.len() >= 21 && b[1] == CMD_GET_EQ_PARAMS && b[2] == active_slot && b[3] == i
                })
                .and_then(|raw| {
                    parse_fosi_band_with_fs_and_slot(
                        &raw,
                        Some(active_slot),
                        i,
                        default_band.freq,
                        fs,
                    )
                });
            let Some(band) = parsed else {
                return Err(format!(
                    "Fosi PEQ readback was incomplete at band {i}; refusing to report a flat curve"
                ));
            };
            bands.push(band);
            thread::sleep(Duration::from_millis(15));
        }

        // Cache updates only after every read succeeded.
        {
            let mut guard = lock_unpoison(&self.devices);
            let meta = guard.entry(path.to_ascii_lowercase()).or_default();
            meta.model = model;
            if let Some(mc) = mode_count {
                meta.mode_count = Some(mc);
            }
            meta.band_count = Some(band_count);
            match cache_slot_update {
                Some(Some(slot)) => meta.slot = Some(slot),
                Some(None) => meta.slot = None,
                None => {}
            }
        }

        Ok(HardwareState {
            firmware_version,
            peq_slot: active_slot,
            peq_enabled,
            bands,
            ..Default::default()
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
        global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let meta = self.meta_for(path);
            let model = meta.model;
            let preset = resolve_fosi_custom_slot(slot, model, meta.mode_count);

            if model.is_fps_peq() {
                Self::set_mode_on_channel(&ch, model, preset)?;
                thread::sleep(Duration::from_millis(20));

                let (pg_min, pg_max) = model.pre_gain_range_db();
                let target_gain = if global_gain_db.is_finite() {
                    global_gain_db.clamp(pg_min, pg_max)
                } else {
                    0.0
                };
                let pre_gain_pkt = encode_fosi_fps_pre_gain(preset, target_gain);
                ch.send_output_payload(REPORT_ID, &pre_gain_pkt, 600)?;
                thread::sleep(Duration::from_millis(15));
                if let Some(read_gain) = read_fosi_fps_pre_gain(&ch, preset) {
                    if !fps_pre_gain_matches(target_gain, read_gain) {
                        return Err(format!(
                            "Fosi FPS pre-gain readback mismatch (wrote {target_gain}, read {read_gain})"
                        ));
                    }
                } else if model != FosiModel::C3 {
                    return Err(format!(
                        "Fosi FPS pre-gain (0xC7) readback failed for mode {preset}"
                    ));
                }

                for (i, band) in bands.iter().take(10).enumerate() {
                    let idx = i as u8;
                    let pkt = encode_fosi_fps_band(idx, band);
                    ch.send_output_payload(REPORT_ID, &pkt, 600)?;
                    thread::sleep(Duration::from_millis(15));
                    let actual = read_fosi_fps_band(&ch, preset, idx).ok_or_else(|| {
                        format!(
                            "Fosi FPS band {idx} (0xBA) readback failed for mode {preset}"
                        )
                    })?;
                    let expected = sanitize_fosi_fps_band(idx, band);
                    if !fps_band_matches(&expected, &actual) {
                        return Err(format!(
                            "Fosi FPS band {idx} readback mismatch (wrote {:?}, read {:?})",
                            expected, actual
                        ));
                    }
                }

                // Only cache the active slot after every write was verified.
                lock_unpoison(&self.devices)
                    .entry(path.to_ascii_lowercase())
                    .or_default()
                    .slot = Some(preset);
                return Ok(());
            }

            let fs = read_fosi_sample_rate(&ch)
                .map(|rate| rate as f32)
                .unwrap_or(48_000.0);

            if model.uses_output_report_commands() {
                let _ = ch.send_output_payload(REPORT_ID, &fosi_cmd(CMD_INIT_MODE_COUNT, &[]), 600);
                thread::sleep(Duration::from_millis(25));
                Self::set_mode_on_channel(&ch, model, preset)?;
                thread::sleep(Duration::from_millis(25));

                let max_bands = usize::from(meta.band_count.unwrap_or(8)).min(8);
                // Only write bands present in the caller's curve; never synthesize flat
                // defaults for missing indices (that would overwrite device bands).
                for (i, band) in bands.iter().take(max_bands).enumerate() {
                    let pkt = encode_fosi_band_with_fs(preset, i as u8, band, fs);
                    ch.send_output_payload(REPORT_ID, &pkt, 600)?;
                    thread::sleep(Duration::from_millis(18));
                }
            } else {
                ch.set_feature_payload(REPORT_ID, &fosi_cmd(CMD_INIT_MODE_COUNT, &[]))?;
                thread::sleep(Duration::from_millis(40));

                ch.set_feature_payload(REPORT_ID, &fosi_cmd(CMD_SET_EQ_MODE, &[preset]))?;
                thread::sleep(Duration::from_millis(25));

                let max_bands = usize::from(meta.band_count.unwrap_or(8)).min(32);
                // Only write bands present in the caller's curve; never synthesize flat
                // defaults for missing indices (that would overwrite device bands 8..31).
                for (i, band) in bands.iter().take(max_bands).enumerate() {
                    let pkt = encode_fosi_band_with_fs(preset, i as u8, band, fs);
                    ch.set_feature_payload(REPORT_ID, &pkt)?;
                    thread::sleep(Duration::from_millis(20));

                    // Per-band commit sequence from DS3 webapp captures (devicePEQ): on DS3
                    // `0x8E` on Output report acts as band apply/commit (no Feature reply).
                    ch.send_output_payload(
                        REPORT_ID,
                        &fosi_cmd(CMD_GET_EQ_PARAMS, &[preset, i as u8]),
                        600,
                    )?;
                    thread::sleep(Duration::from_millis(20));
                }
            }
            lock_unpoison(&self.devices)
                .entry(path.to_ascii_lowercase())
                .or_default()
                .slot = Some(preset);
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot, global_gain_db, bands);
            Err("Fosi HID requires Windows".to_string())
        }
    }

    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let meta = self.meta_for(path);
            let preset = resolve_fosi_custom_slot(slot, meta.model, meta.mode_count);
            if meta.model.is_fps_peq() {
                // Verified against official cc.fosiaudio.com FPS controllers (`_t`/`pt`):
                // FPS band (0xB9) and pre-gain (0xC6) writes apply & persist directly in
                // firmware (official writes are followed by immediate 0xBA/0xC7 readback
                // and NO 0x92 save); only module enable state (0xB5) is applied on toggle.
                return self.set_peq_enabled_on_channel(&ch, path, preset, enabled);
            }
            // DS3 webapp capture sequence (devicePEQ) saves mode `preset` via 0x92 [preset].
            if meta.model == FosiModel::Zh3 {
                // Official ZH3 setSaveEqMode sends 0x92 via Output Report and reads a
                // matching 0x92 Feature response whose byte 2 is status (0 = ok).
                ch.send_output_payload(REPORT_ID, &fosi_cmd(CMD_SAVE_EQ_MODE, &[preset]), 600)?;
                let raw = poll_fosi_feature_matching(&ch, 1500, |b| {
                    b.len() >= 3 && b[1] == CMD_SAVE_EQ_MODE
                })
                .ok_or_else(|| {
                    "Fosi ZH3 save (0x92) timed out without a valid response".to_string()
                })?;
                validate_fosi_save_status(&raw)?;
            } else if meta.model.uses_output_report_commands() {
                ch.send_output_payload(REPORT_ID, &fosi_cmd(CMD_SAVE_EQ_MODE, &[preset]), 600)?;
                let _ = poll_fosi_feature_matching(&ch, 250, |b| {
                    b.len() >= 3 && b[1] == CMD_SAVE_EQ_MODE
                });
            } else {
                ch.set_feature_payload(REPORT_ID, &fosi_cmd(CMD_SAVE_EQ_MODE, &[preset]))?;
            }
            thread::sleep(Duration::from_millis(50));
            self.set_peq_enabled_on_channel(&ch, path, preset, enabled)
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
            self.set_peq_enabled_on_channel(&ch, path, slot, enabled)
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot, enabled);
            Err("Fosi HID requires Windows".to_string())
        }
    }

    fn select_peq_slot(&self, path: &str, slot: u8) -> Result<(), String> {
        let meta = self.meta_for(path);
        if !is_fosi_custom_mode(slot, meta.model, meta.mode_count) {
            return Err(format!("Unsupported Fosi Audio slot {slot}"));
        }
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            Self::set_mode_on_channel(&ch, meta.model, slot)?;
            let settle_ms = match meta.model {
                FosiModel::Zh1 => 60,
                _ => 30,
            };
            thread::sleep(Duration::from_millis(settle_ms));
            lock_unpoison(&self.devices)
                .entry(path.to_ascii_lowercase())
                .or_default()
                .slot = Some(slot);
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot);
            Err("Fosi HID requires Windows".to_string())
        }
    }

    fn refresh_capabilities(&self, path: &str, caps: &mut DriverCapabilities) {
        // Align exposed custom slots with the dynamic `0x91` (`total, predefined`)
        // range used by `is_fosi_custom_mode`, so every listed slot is selectable.
        let meta = self.meta_for(path);
        if let Some((total, predefined)) = meta.mode_count {
            if total > predefined && total <= 64 {
                let end = total.min(predefined.saturating_add(16));
                caps.peq_slots = (predefined..end)
                    .map(|slot| {
                        ExtraControlOption::i18n_num(
                            i32::from(slot),
                            "peqSlotCustom",
                            (slot - predefined + 1) as u32,
                            "Custom",
                        )
                    })
                    .collect();
            }
        }
        // Match the band count `read_state`/`apply_peq_ram` actually use (DS3 32-band
        // custom mode on >=1.4.15 vs static probe 8), so profile refit never truncates 32->8.
        if let Some(n) = meta.band_count.filter(|&n| (8..=32).contains(&n)) {
            caps.peq_bands = n;
        }
    }
}

/// Polls the HID Feature Report until a normalized `0x77` body matches `predicate`
/// or `timeout_ms` elapses. Responses that differ in command/slot/band or in the
/// predicate's expected state fields are skipped. Note that Feature Report is a
/// snapshot: a response byte-identical to an earlier one cannot be distinguished.
#[cfg(windows)]
fn poll_fosi_feature_matching(
    ch: &crate::drivers::win_hid::HidChannel,
    timeout_ms: u64,
    matches: impl Fn(&[u8]) -> bool,
) -> Option<Vec<u8>> {
    let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        let now = std::time::Instant::now();
        if now >= deadline {
            return None;
        }
        if let Ok(raw) = ch.get_feature_report(REPORT_ID) {
            if let Some(body) = normalize_fosi_report(&raw) {
                if matches(body) {
                    return Some(raw);
                }
            }
        }
        let rem = deadline.saturating_duration_since(std::time::Instant::now());
        if rem.is_zero() {
            return None;
        }
        thread::sleep(rem.min(Duration::from_millis(5)));
    }
}

/// Sends one query frame once on the selected transport and polls Feature Report
/// for the matching response. Send transport per command is preserved from the
/// original driver mapping.
#[cfg(windows)]
fn query_fosi_feature(
    ch: &crate::drivers::win_hid::HidChannel,
    pkt: &[u8; 63],
    use_output: bool,
    timeout_ms: u64,
    matches: impl Fn(&[u8]) -> bool,
) -> Option<Vec<u8>> {
    let sent = if use_output {
        ch.send_output_payload(REPORT_ID, pkt, 600).is_ok()
    } else {
        ch.set_feature_payload(REPORT_ID, pkt).is_ok()
    };
    if !sent {
        return None;
    }
    poll_fosi_feature_matching(ch, timeout_ms, matches)
}

#[cfg(windows)]
fn read_fosi_sample_rate(ch: &crate::drivers::win_hid::HidChannel) -> Option<u32> {
    let raw = query_fosi_feature(ch, &fosi_cmd(CMD_GET_SAMPLE_FORMAT, &[]), true, 350, |b| {
        b.len() >= 6 && b[1] == CMD_GET_SAMPLE_FORMAT
    })?;
    let body = normalize_fosi_report(&raw)?;
    let rate = u32::from_le_bytes([body[2], body[3], body[4], body[5]]);
    (8_000..=768_000).contains(&rate).then_some(rate)
}

#[cfg(windows)]
fn read_fosi_firmware_version(ch: &crate::drivers::win_hid::HidChannel) -> Option<String> {
    let raw = query_fosi_feature(
        ch,
        &fosi_cmd(CMD_GET_FIRMWARE_VERSION, &[]),
        true,
        400,
        |b| b.len() >= 5 && b[1] == CMD_GET_FIRMWARE_VERSION,
    )?;
    parse_fosi_firmware_version(&raw)
}

#[cfg(windows)]
fn read_fosi_mode_count(
    ch: &crate::drivers::win_hid::HidChannel,
    model: FosiModel,
) -> Option<(u8, u8)> {
    let raw = query_fosi_feature(
        ch,
        &fosi_cmd(CMD_INIT_MODE_COUNT, &[]),
        model.uses_output_report_commands(),
        400,
        |b| b.len() >= 4 && b[1] == CMD_INIT_MODE_COUNT,
    )?;
    parse_fosi_mode_count(&raw)
}

#[cfg(windows)]
fn read_zh3_current_mode(ch: &crate::drivers::win_hid::HidChannel) -> Option<u8> {
    let raw = query_fosi_feature(ch, &fosi_cmd(CMD_GET_EQ_MODE, &[0xFF]), true, 350, |b| {
        b.len() >= 3 && b[1] == CMD_GET_EQ_MODE
    })?;
    let body = normalize_fosi_report(&raw)?;
    if body.len() >= 3 && body[1] == CMD_GET_EQ_MODE {
        Some(body[2])
    } else {
        None
    }
}

#[cfg(windows)]
fn decode_zh1_peq_mode_frame(raw: &[u8]) -> Option<Zh1ModeRead> {
    let (addr, vals) = parse_zh1_passthrough_frame(raw)?;
    if addr != ZH1_ADDR_PEQ_MODE {
        return None;
    }
    let wire = *vals.first()?;
    Some(match decode_zh1_peq_mode_wire(wire) {
        Some(slot) => Zh1ModeRead::Slot(slot),
        None if wire == 0 => Zh1ModeRead::Off,
        None => Zh1ModeRead::Unknown,
    })
}

#[cfg(windows)]
fn read_zh1_current_mode(ch: &crate::drivers::win_hid::HidChannel) -> Zh1ModeRead {
    let req = build_zh1_passthrough_frame(ZH1_PARAM_GET, ZH1_ADDR_PEQ_MODE, &[0]);
    if ch.send_output_payload(REPORT_ID, &req, 600).is_err() {
        return Zh1ModeRead::Unknown;
    }
    let deadline = std::time::Instant::now() + Duration::from_millis(350);
    while std::time::Instant::now() < deadline {
        let rem = deadline
            .saturating_duration_since(std::time::Instant::now())
            .as_millis()
            .max(1) as u32;
        match ch.read_input_until(rem) {
            Ok(Some(rx)) => {
                if let Some(mode) = decode_zh1_peq_mode_frame(&rx) {
                    return mode;
                }
            }
            Ok(None) => {}
            Err(_) => break,
        }
    }
    if let Ok(raw) = ch.get_feature_report(REPORT_ID) {
        if let Some(mode) = decode_zh1_peq_mode_frame(&raw) {
            return mode;
        }
    }
    Zh1ModeRead::Unknown
}

#[cfg(windows)]
fn read_fosi_fps_module_enable(ch: &crate::drivers::win_hid::HidChannel) -> Option<(u8, u8, u8)> {
    let raw = query_fosi_feature(
        ch,
        &fosi_cmd(CMD_FPS_GET_MODULE_ENABLE, &[]),
        true,
        350,
        |b| b.len() >= 5 && b[1] == CMD_FPS_GET_MODULE_ENABLE,
    )?;
    parse_fosi_fps_module_enable(&raw)
}

#[cfg(windows)]
fn read_fosi_fps_eq_mode(ch: &crate::drivers::win_hid::HidChannel) -> Option<u8> {
    let raw = query_fosi_feature(ch, &fosi_cmd(CMD_FPS_GET_EQ_MODE, &[]), true, 350, |b| {
        b.len() >= 3 && b[1] == CMD_FPS_GET_EQ_MODE
    })?;
    let body = normalize_fosi_report(&raw)?;
    if body.len() >= 3 && body[1] == CMD_FPS_GET_EQ_MODE {
        Some(body[2])
    } else {
        None
    }
}

#[cfg(windows)]
fn read_fosi_fps_band(
    ch: &crate::drivers::win_hid::HidChannel,
    mode: u8,
    index: u8,
) -> Option<PeqBand> {
    let raw = query_fosi_feature(
        ch,
        &fosi_cmd(CMD_FPS_GET_EQ_BAND, &[index, mode]),
        true,
        350,
        |b| b.len() >= 18 && b[1] == CMD_FPS_GET_EQ_BAND && b[2] == index && b[3] == mode,
    )?;
    parse_fosi_fps_band(&raw, index, mode)
}

#[cfg(windows)]
fn read_fosi_fps_pre_gain(ch: &crate::drivers::win_hid::HidChannel, mode: u8) -> Option<f32> {
    let raw = query_fosi_feature(
        ch,
        &fosi_cmd(CMD_FPS_GET_PRE_GAIN, &[mode]),
        true,
        350,
        |b| b.len() >= 7 && b[1] == CMD_FPS_GET_PRE_GAIN && b[2] == mode,
    )?;
    parse_fosi_fps_pre_gain(&raw, mode)
}

pub fn encode_fosi_fps_module_enable(drc_enable: u8, fps_enable: u8, eq_enable: u8) -> [u8; 63] {
    fosi_cmd(
        CMD_FPS_SET_MODULE_ENABLE,
        &[
            u8::from(drc_enable != 0),
            u8::from(fps_enable != 0),
            u8::from(eq_enable != 0),
        ],
    )
}

pub fn parse_fosi_fps_module_enable(raw: &[u8]) -> Option<(u8, u8, u8)> {
    let body = normalize_fosi_report(raw)?;
    if body.len() < 5
        || !matches!(
            body[1],
            CMD_FPS_GET_MODULE_ENABLE | CMD_FPS_SET_MODULE_ENABLE
        )
    {
        return None;
    }
    Some((
        u8::from(body[2] != 0),
        u8::from(body[3] != 0),
        u8::from(body[4] != 0),
    ))
}

pub fn encode_fosi_fps_filter_type(ft: FilterType) -> u8 {
    match ft {
        FilterType::PK => FPS_FT_PEAKING,
        FilterType::LSQ => FPS_FT_LOW_SHELF,
        FilterType::HSQ => FPS_FT_HIGH_SHELF,
        FilterType::LP => FPS_FT_LOW_PASS,
        FilterType::HP => FPS_FT_HIGH_PASS,
    }
}

pub fn decode_fosi_fps_filter_type(code: u8) -> FilterType {
    match code {
        FPS_FT_LOW_SHELF => FilterType::LSQ,
        FPS_FT_HIGH_SHELF => FilterType::HSQ,
        FPS_FT_LOW_PASS => FilterType::LP,
        FPS_FT_HIGH_PASS => FilterType::HP,
        _ => FilterType::PK,
    }
}

fn sanitize_fosi_fps_band(index: u8, band: &PeqBand) -> PeqBand {
    let default_freq = FOSI_FPS_DEFAULT_FREQS_10
        .get(usize::from(index))
        .copied()
        .unwrap_or(1_000.0);
    PeqBand {
        index,
        enabled: band.enabled,
        filter_type: band.filter_type,
        freq: if band.freq.is_finite() {
            band.freq.clamp(20.0, 20_000.0)
        } else {
            default_freq
        },
        q: if band.q.is_finite() {
            band.q.clamp(0.1, 10.0)
        } else {
            FOSI_FPS_DEFAULT_Q
        },
        gain: if band.gain.is_finite() {
            band.gain.clamp(-12.0, 12.0)
        } else {
            0.0
        },
    }
}

pub fn encode_fosi_fps_band(index: u8, band: &PeqBand) -> [u8; 63] {
    let index = index.min(9);
    let band = sanitize_fosi_fps_band(index, band);
    let mut pkt = [0u8; 63];
    pkt[0] = HEADER;
    pkt[1] = CMD_FPS_SET_EQ_BAND;
    pkt[2] = index;
    pkt[3] = u8::from(band.enabled);
    pkt[4] = encode_fosi_fps_filter_type(band.filter_type);
    pkt[5..9].copy_from_slice(&band.freq.to_le_bytes());
    pkt[9..13].copy_from_slice(&band.q.to_le_bytes());
    pkt[13..17].copy_from_slice(&band.gain.to_le_bytes());
    pkt
}

pub fn parse_fosi_fps_band(raw: &[u8], expected_idx: u8, expected_mode: u8) -> Option<PeqBand> {
    let body = normalize_fosi_report(raw)?;
    if body.len() < 18 || body[1] != CMD_FPS_GET_EQ_BAND {
        return None;
    }
    if body[2] != expected_idx || body[3] != expected_mode {
        return None;
    }
    let enabled = body[4] != 0;
    let filter_type = decode_fosi_fps_filter_type(body[5]);
    let freq = f32::from_le_bytes([body[6], body[7], body[8], body[9]]);
    let q = f32::from_le_bytes([body[10], body[11], body[12], body[13]]);
    let gain = f32::from_le_bytes([body[14], body[15], body[16], body[17]]);
    if !freq.is_finite() || !q.is_finite() || !gain.is_finite() || freq < 10.0 {
        // Preserve the reported enabled flag: a disabled band with a malformed
        // float payload must never come back as enabled=true.
        let mut fallback = fosi_fps_default_band(expected_idx);
        fallback.enabled = enabled;
        return Some(fallback);
    }
    Some(PeqBand {
        index: expected_idx,
        enabled,
        filter_type,
        freq: freq.clamp(20.0, 20_000.0),
        gain: gain.clamp(-12.0, 12.0),
        q: q.clamp(0.1, 10.0),
    })
}

fn fps_band_matches(expected: &PeqBand, actual: &PeqBand) -> bool {
    if expected.enabled != actual.enabled {
        return false;
    }
    if !expected.enabled {
        return true;
    }
    expected.filter_type == actual.filter_type
        && (expected.freq - actual.freq).abs() <= 0.5
        && (expected.q - actual.q).abs() <= 0.02
        && (expected.gain - actual.gain).abs() <= 0.02
}

fn fps_pre_gain_matches(expected: f32, actual: f32) -> bool {
    (expected - actual).abs() <= 0.05
}

pub fn encode_fosi_fps_pre_gain(mode: u8, gain_db: f32) -> [u8; 63] {
    let gain_db = if gain_db.is_finite() { gain_db } else { 0.0 };
    let mut pkt = [0u8; 63];
    pkt[0] = HEADER;
    pkt[1] = CMD_FPS_SET_PRE_GAIN;
    pkt[2] = mode;
    pkt[3..7].copy_from_slice(&gain_db.to_le_bytes());
    pkt
}

pub fn parse_fosi_fps_pre_gain(raw: &[u8], expected_mode: u8) -> Option<f32> {
    let body = normalize_fosi_report(raw)?;
    if body.len() < 7
        || !matches!(body[1], CMD_FPS_GET_PRE_GAIN | CMD_FPS_SET_PRE_GAIN)
        || body[2] != expected_mode
    {
        return None;
    }
    let gain = f32::from_le_bytes([body[3], body[4], body[5], body[6]]);
    gain.is_finite().then_some(gain)
}

pub(crate) fn normalize_xmos_77_report(raw: &[u8]) -> Option<&[u8]> {
    if raw.len() >= 2 && raw[0] == REPORT_ID && raw[1] == HEADER {
        Some(&raw[1..])
    } else if raw.first() == Some(&HEADER) {
        Some(raw)
    } else {
        None
    }
}

fn normalize_fosi_report(raw: &[u8]) -> Option<&[u8]> {
    normalize_xmos_77_report(raw)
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
    let gain = band.gain.clamp(-12.0, 12.0);
    if !band.enabled {
        // Official Ds3Client bypasses a band via filterType = 0 (FT_BYPASS). Preserve the
        // band's own freq/Q/gain so re-enabling does not resurrect a hardcoded 1 kHz stub.
        let freq = band.freq.clamp(20.0, 20000.0);
        let q = band.q.clamp(0.1, 10.0);
        pkt[4] = FT_BYPASS;
        pkt[5..9].copy_from_slice(&freq.to_le_bytes());
        pkt[9..13].copy_from_slice(&q.to_le_bytes());
        pkt[13..17].copy_from_slice(&0.0_f32.to_le_bytes());
        pkt[17..21].copy_from_slice(&gain.to_le_bytes());
        return pkt;
    }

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
    parse_fosi_band_with_fs_and_slot(raw, None, expected_idx, fallback_freq, 48_000.0)
}

#[cfg(any(windows, test))]
fn parse_fosi_band_with_fs_and_slot(
    raw: &[u8],
    expected_slot: Option<u8>,
    expected_idx: u8,
    fallback_freq: f32,
    fs: f32,
) -> Option<PeqBand> {
    let body = normalize_fosi_report(raw)?;
    // Readback must ONLY accept GET responses (`0x8E`), never `0x8D` write echoes.
    if body.len() < 21 || body[1] != CMD_GET_EQ_PARAMS || body[3] != expected_idx {
        return None;
    }
    if let Some(slot) = expected_slot {
        if body[2] != slot {
            return None;
        }
    }
    let ftype_code = body[4];
    let freq_raw = f32::from_le_bytes([body[5], body[6], body[7], body[8]]);
    let q_stored = f32::from_le_bytes([body[9], body[10], body[11], body[12]]);
    let gain = f32::from_le_bytes([body[17], body[18], body[19], body[20]]);

    if ftype_code == FT_BYPASS {
        let freq = if freq_raw.is_finite() {
            freq_raw.clamp(20.0, 20000.0)
        } else {
            fallback_freq
        };
        let q = if q_stored.is_finite() {
            q_stored.clamp(0.1, 10.0)
        } else {
            FOSI_DEFAULT_Q
        };
        let gain = if gain.is_finite() {
            gain.clamp(-12.0, 12.0)
        } else {
            0.0
        };
        return Some(PeqBand {
            index: expected_idx,
            enabled: false,
            filter_type: FilterType::PK,
            freq,
            gain,
            q,
        });
    }

    let filter_type = match ftype_code {
        FT_LOW_SHELF => FilterType::LSQ,
        FT_HIGH_SHELF => FilterType::HSQ,
        _ => FilterType::PK,
    };
    if !freq_raw.is_finite() || !q_stored.is_finite() || !gain.is_finite() || freq_raw < 10.0 {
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

    fn mk_hid(pid: u16, product: &str) -> HidDeviceInfo {
        mk_hid_vid(FOSI_VID, pid, product)
    }

    fn mk_hid_vid(vid: u16, pid: u16, product: &str) -> HidDeviceInfo {
        HidDeviceInfo {
            path: format!("hid://fosi-{vid:04x}-{pid:04x}-{product}"),
            transport: crate::drivers::TransportKind::Hid,
            vid,
            pid,
            version: 0,
            manufacturer: Some("Fosi Audio".into()),
            product: Some(product.into()),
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
        }
    }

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
        let mut pkt = encode_fosi_band(DS3_CUSTOM_SLOT_MIN, 3, &band);
        pkt[1] = CMD_GET_EQ_PARAMS;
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
            let mut pkt = encode_fosi_band(DS3_CUSTOM_SLOT_MIN, 1, &band);
            pkt[1] = CMD_GET_EQ_PARAMS;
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
        let caps = drv
            .probe(&mk_hid(0x8751, "Fosi Audio DS3"))
            .expect("Fosi Audio DS3 should match");
        assert_eq!(caps.peq_bands, 8);
        assert_eq!(caps.peq_q_max, Some(10.0));
        assert_eq!(caps.peq_slots.len(), 5);
        assert_eq!(caps.peq_slots[0].value, i32::from(DS3_CUSTOM_SLOT_MIN));
        assert_eq!(caps.peq_slots[4].value, i32::from(DS3_CUSTOM_SLOT_MAX));
    }

    #[test]
    fn fosi_probe_separates_ds3_zh3_zh1_c1_c3_and_excludes_q8_da30_k9_smsl() {
        let drv = FosiDriver::new();

        // DS3 and ZH3 share 0x152A:0x889B — product name cleanly separates them.
        let ds3_caps = drv
            .probe(&mk_hid(FOSI_PID_DS3_ZH3_SHARED, "Fosi Audio DS3"))
            .expect("DS3 UAC2 matches");
        assert_eq!(ds3_caps.driver_name, "Fosi Audio DS3");
        assert_eq!(ds3_caps.peq_slots[0].value, 7);

        let zh3_caps = drv
            .probe(&mk_hid(FOSI_PID_DS3_ZH3_SHARED, "Fosi Audio ZH3"))
            .expect("ZH3 matches");
        assert_eq!(zh3_caps.driver_name, "Fosi Audio ZH3");
        assert_eq!(zh3_caps.peq_bands, 8);
        assert_eq!(zh3_caps.peq_slots.len(), 4);
        assert_eq!(zh3_caps.peq_slots[0].value, 6);

        let zh1_caps = drv
            .probe(&mk_hid(FOSI_PID_ZH1_UAC2, "Fosi Audio ZH1"))
            .expect("ZH1 matches");
        assert_eq!(zh1_caps.driver_name, "Fosi Audio ZH1");
        assert_eq!(zh1_caps.peq_bands, 8);
        assert_eq!(zh1_caps.peq_slots[0].value, 6);

        // C1 matches across both 0x152A and 0x152B with 10-band FPS PEQ & -30..=0 pre-gain
        for (vid, pid, name) in [
            (FOSI_VID, FOSI_PID_C1_UAC1, "Fosi Audio C1"),
            (FOSI_VID_ALT, FOSI_PID_C1_UAC2, "Fosi StepSense C1"),
        ] {
            let c1_caps = drv.probe(&mk_hid_vid(vid, pid, name)).expect(name);
            assert_eq!(c1_caps.driver_name, "Fosi Audio C1");
            assert_eq!(c1_caps.peq_bands, 10);
            assert_eq!(c1_caps.peq_slots.len(), 10);
            assert_eq!(c1_caps.peq_slots[0].value, 0);
            assert!(c1_caps.has_global_gain);
            assert_eq!(c1_caps.global_gain_range_db, Some((-30.0, 0.0)));
            assert!(c1_caps.instant_commit);
            assert_eq!(c1_caps.filter_types.len(), 5);
        }

        // C3 matches across both 0x152A and 0x152B PIDs
        for (vid, pid) in [
            (FOSI_VID, FOSI_PID_C3_UAC1),
            (FOSI_VID, FOSI_PID_C3_UAC2),
            (FOSI_VID, FOSI_PID_C3_7DOT1),
            (FOSI_VID_ALT, FOSI_PID_C3_UAC1_V3),
            (FOSI_VID_ALT, FOSI_PID_C3_7DOT1_V1),
            (FOSI_VID_ALT, FOSI_PID_C3_20C1),
        ] {
            let c3_caps = drv
                .probe(&mk_hid_vid(vid, pid, "Fosi Audio C3"))
                .expect("C3 should match");
            assert_eq!(c3_caps.driver_name, "Fosi Audio C3");
            assert_eq!(c3_caps.peq_bands, 10);
            assert_eq!(c3_caps.peq_slots.len(), 10);
            assert!(c3_caps.instant_commit);
        }

        // Unsupported Fosi models and SMSL must never be mis-matched.
        assert!(drv.probe(&mk_hid(0x8983, "Fosi Audio Q8")).is_none());
        assert!(drv.probe(&mk_hid(0x8992, "Fosi Audio DA30")).is_none());
        assert!(drv.probe(&mk_hid(0x889B, "Fosi Audio K9")).is_none());
        assert!(drv.probe(&mk_hid(0x889B, "SMSL SU-3")).is_none());
    }

    #[test]
    fn fosi_fps_peq_band_pre_gain_and_module_enable_roundtrip() {
        let band = PeqBand {
            index: 4,
            enabled: true,
            filter_type: FilterType::HSQ,
            freq: 6000.0,
            gain: -3.5,
            q: 1.25,
        };
        let tx = encode_fosi_fps_band(4, &band);
        assert_eq!(tx[0], HEADER);
        assert_eq!(tx[1], CMD_FPS_SET_EQ_BAND);
        assert_eq!(tx[2], 4);
        assert_eq!(tx[3], 1);
        assert_eq!(tx[4], FPS_FT_HIGH_SHELF);
        assert!((f32::from_le_bytes(tx[5..9].try_into().unwrap()) - 6000.0).abs() < 0.01);
        assert!((f32::from_le_bytes(tx[9..13].try_into().unwrap()) - 1.25).abs() < 0.001);
        assert!((f32::from_le_bytes(tx[13..17].try_into().unwrap()) + 3.5).abs() < 0.01);

        // Simulate 0xBA Feature Report response (`[0x01, 0x77, 0xBA, band, mode, en, ftype, freq, q, gain]`)
        let mut rx = vec![0u8; 64];
        rx[0] = REPORT_ID;
        rx[1] = HEADER;
        rx[2] = CMD_FPS_GET_EQ_BAND;
        rx[3] = 4;
        rx[4] = 2;
        rx[5] = 1;
        rx[6] = FPS_FT_HIGH_SHELF;
        rx[7..11].copy_from_slice(&6000.0_f32.to_le_bytes());
        rx[11..15].copy_from_slice(&1.25_f32.to_le_bytes());
        rx[15..19].copy_from_slice(&(-3.5_f32).to_le_bytes());
        let parsed = parse_fosi_fps_band(&rx, 4, 2).expect("valid FPS band");
        assert_eq!(parsed.index, 4);
        assert!(parsed.enabled);
        assert_eq!(parsed.filter_type, FilterType::HSQ);
        assert!((parsed.freq - 6000.0).abs() < 0.01);
        assert!((parsed.q - 1.25).abs() < 0.001);
        assert!((parsed.gain + 3.5).abs() < 0.01);
        assert!(parse_fosi_fps_band(&rx, 4, 3).is_none());

        // Pre-gain 0xC6 / 0xC7
        let pg_tx = encode_fosi_fps_pre_gain(2, -4.5);
        assert_eq!(pg_tx[1], CMD_FPS_SET_PRE_GAIN);
        assert_eq!(pg_tx[2], 2);
        let mut pg_rx = vec![REPORT_ID];
        pg_rx.extend_from_slice(&pg_tx);
        pg_rx[2] = CMD_FPS_GET_PRE_GAIN;
        let pg = parse_fosi_fps_pre_gain(&pg_rx, 2).expect("valid pre-gain");
        assert!((pg + 4.5).abs() < 0.001);

        // Module enable 0xB5 / 0xB6 preserves drc & fps switches
        let mod_tx = encode_fosi_fps_module_enable(1, 1, 0);
        assert_eq!(&mod_tx[..5], &[HEADER, CMD_FPS_SET_MODULE_ENABLE, 1, 1, 0]);
        assert_eq!(parse_fosi_fps_module_enable(&mod_tx), Some((1, 1, 0)));
    }

    #[test]
    fn zh1_passthrough_frame_roundtrips_with_checksum() {
        let frame = build_zh1_passthrough_frame(ZH1_PARAM_SET, ZH1_ADDR_PEQ_MODE, &[7]);
        assert_eq!(frame[0], 0x55);
        assert_eq!(frame[1], 0xAA);
        assert_eq!(frame[3], 0xEE);
        assert_eq!(frame[4], 57);
        assert_eq!(frame[5], 0x10);
        assert_eq!(frame[6], 1);
        assert_eq!(frame[7], 8);
        assert_eq!(frame[8], 1);
        assert_eq!(frame[9], 7);

        let (addr, vals) = parse_zh1_passthrough_frame(&frame).expect("valid frame");
        assert_eq!(addr, ZH1_ADDR_PEQ_MODE);
        assert_eq!(vals, vec![7]);

        let mut bad = frame;
        bad[62] ^= 0xFF;
        assert!(parse_zh1_passthrough_frame(&bad).is_none());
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
        let mut pkt = encode_fosi_band(DS3_CUSTOM_SLOT_MIN, 1, &band);
        pkt[1] = CMD_GET_EQ_PARAMS;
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
            parse_fosi_firmware_version(&[
                REPORT_ID,
                HEADER,
                CMD_GET_FIRMWARE_VERSION,
                0x01,
                0x06,
                0x10
            ])
            .as_deref(),
            Some("1.6.10")
        );
        assert_eq!(
            parse_fosi_firmware_version(&[HEADER, CMD_GET_FIRMWARE_VERSION, 0x01, 0x04, 0x15])
                .as_deref(),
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
        assert_eq!(
            fosi_eq_band_count_for_model(FosiModel::Zh3, 6, Some((10, 6)), Some("2.0.0")),
            8
        );

        // Band 31 (0-indexed) roundtrips cleanly for 32-band mode
        let b31 = fosi_default_band(31, 32);
        assert_eq!(b31.freq, 20_000.0);
        assert!((b31.q - 0.71).abs() < 1e-4);
        let mut pkt = encode_fosi_band(DS3_CUSTOM_SLOT_MIN, 31, &b31);
        pkt[1] = CMD_GET_EQ_PARAMS;
        let mut raw = vec![REPORT_ID];
        raw.extend_from_slice(&pkt);
        let parsed = parse_fosi_band(&raw, 31, 20_000.0).unwrap();
        assert_eq!(parsed.index, 31);
        assert_eq!(parsed.freq, 20_000.0);

        // 0x9D status ACK validation
        assert!(validate_fosi_enable_ack(&[REPORT_ID, HEADER, CMD_SET_EQ_ENABLE, 0, 1, 7]).is_ok());
        assert!(
            validate_fosi_enable_ack(&[REPORT_ID, HEADER, CMD_SET_EQ_ENABLE, 1, 0, 7]).is_err()
        );

        // PID acceptance: 0x8751 & 0x88DB accepted; 0x80D5 (UAC1), 0x8750 (Topping), 0x88FA (JDS) rejected
        let drv = FosiDriver::new();
        assert!(drv.probe(&mk_hid(0x8751, "Fosi Audio DS3")).is_some());
        assert!(drv.probe(&mk_hid(0x88DB, "Fosi Audio DS3")).is_some());
        assert!(drv
            .probe(&mk_hid(FOSI_PID_DS3_UAC1, "Fosi Audio DS3"))
            .is_none());
        assert!(drv
            .probe(&mk_hid(FOSI_PID_TOPPING_SHARED, "Fosi Audio DS3"))
            .is_none());
        assert!(drv
            .probe(&mk_hid(FOSI_PID_JDS_ELEMENT_IV, "Fosi Audio DS3"))
            .is_none());
    }

    fn read_response_from_tx(mut pkt: [u8; 63]) -> Vec<u8> {
        pkt[1] = CMD_GET_EQ_PARAMS;
        let mut raw = vec![REPORT_ID];
        raw.extend_from_slice(&pkt);
        raw
    }

    #[test]
    fn fosi_disabled_band_encodes_bypass_and_reads_back_disabled() {
        let band = PeqBand {
            index: 2,
            enabled: false,
            filter_type: FilterType::LSQ,
            freq: 250.0,
            gain: -3.5,
            q: 1.25,
        };
        let pkt = encode_fosi_band(DS3_CUSTOM_SLOT_MIN, 2, &band);
        assert_eq!(pkt[4], FT_BYPASS);
        assert_eq!(f32::from_le_bytes(pkt[5..9].try_into().unwrap()), 250.0);
        assert_eq!(f32::from_le_bytes(pkt[9..13].try_into().unwrap()), 1.25);

        // Simulated hardware 0x8E readback of bypassed band (type=0, freq=250, q=1.25, gain=0).
        let mut hw_rx = vec![
            REPORT_ID,
            HEADER,
            CMD_GET_EQ_PARAMS,
            DS3_CUSTOM_SLOT_MIN,
            2,
            FT_BYPASS,
        ];
        hw_rx.extend_from_slice(&250.0_f32.to_le_bytes());
        hw_rx.extend_from_slice(&1.25_f32.to_le_bytes());
        hw_rx.extend_from_slice(&0.0_f32.to_le_bytes()); // bandwidth slot
        hw_rx.extend_from_slice(&0.0_f32.to_le_bytes()); // gain slot
        let parsed = parse_fosi_band_with_fs_and_slot(
            &hw_rx,
            Some(DS3_CUSTOM_SLOT_MIN),
            2,
            1000.0,
            48_000.0,
        )
        .expect("bypassed band should parse");
        assert!(
            !parsed.enabled,
            "FT_BYPASS must never decode to enabled=true"
        );
        assert!((parsed.freq - 250.0).abs() < 0.01);
        assert!((parsed.q - 1.25).abs() < 0.01);

        // Roundtrip our own disabled encoding via a 0x8E header stays disabled & keeps freq/Q.
        let round = parse_fosi_band(&read_response_from_tx(pkt), 2, 1000.0).unwrap();
        assert!(!round.enabled);
        assert!((round.freq - 250.0).abs() < 0.01);
        assert!((round.q - 1.25).abs() < 0.01);

        // Even a malformed NaN bypass report must not flip enabled to true.
        let mut nan_rx = vec![
            REPORT_ID,
            HEADER,
            CMD_GET_EQ_PARAMS,
            DS3_CUSTOM_SLOT_MIN,
            2,
            FT_BYPASS,
        ];
        nan_rx.extend_from_slice(&f32::NAN.to_le_bytes());
        nan_rx.extend_from_slice(&f32::NAN.to_le_bytes());
        nan_rx.extend_from_slice(&[0u8; 8]);
        let nan_parsed = parse_fosi_band(&nan_rx, 2, 800.0).unwrap();
        assert!(!nan_parsed.enabled);
    }

    #[test]
    fn fosi_band_parser_rejects_write_echoes_and_wrong_slot_or_band() {
        let band = PeqBand {
            index: 5,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 500.0,
            gain: 2.0,
            q: 1.0,
        };
        let write_pkt = encode_fosi_band(DS3_CUSTOM_SLOT_MIN, 5, &band);
        let mut echo = vec![REPORT_ID];
        echo.extend_from_slice(&write_pkt);
        assert!(
            parse_fosi_band(&echo, 5, 1000.0).is_none(),
            "0x8D write echo must never be accepted as band readback"
        );

        let read_rsp = read_response_from_tx(write_pkt);
        assert!(parse_fosi_band_with_fs_and_slot(
            &read_rsp,
            Some(DS3_CUSTOM_SLOT_MIN + 1),
            5,
            1000.0,
            48_000.0
        )
        .is_none());
        assert!(parse_fosi_band(&read_rsp, 4, 1000.0).is_none());
        assert!(parse_fosi_band(&read_rsp, 5, 1000.0).is_some());
    }

    #[test]
    fn fosi_enable_ack_strictly_validates_command_status_and_echo() {
        // Wrong command (e.g. stale 0x8A / 0x8D ACK left in Feature report) must fail.
        assert!(validate_fosi_enable_ack(&[REPORT_ID, HEADER, CMD_SET_EQ_MODE, 0, 1, 7]).is_err());
        assert!(
            validate_fosi_enable_ack(&[REPORT_ID, HEADER, CMD_SET_EQ_PARAMS, 0, 1, 7]).is_err()
        );
        assert!(validate_fosi_enable_ack(&[0x00, 0x77, CMD_SET_EQ_ENABLE, 0]).is_err());
        assert!(validate_fosi_enable_ack(&[0x01, 0x99, CMD_SET_EQ_ENABLE, 0, 1, 0]).is_err());

        let ok_on = [REPORT_ID, HEADER, CMD_SET_EQ_ENABLE, 0, 1, 7];
        assert!(validate_fosi_enable_ack(&ok_on).is_ok());
        assert!(validate_fosi_enable_ack_for(&ok_on, Some(true)).is_ok());
        assert!(validate_fosi_enable_ack_for(&ok_on, Some(false)).is_err());

        let ok_off = [REPORT_ID, HEADER, CMD_SET_EQ_ENABLE, 0, 0, 7];
        assert!(validate_fosi_enable_ack_for(&ok_off, Some(false)).is_ok());
        assert!(validate_fosi_enable_ack_for(&ok_off, Some(true)).is_err());

        // DS3 webapp-capture save sequence (devicePEQ) targets custom slot byte 2.
        let save = fosi_cmd(CMD_SAVE_EQ_MODE, &[DS3_CUSTOM_SLOT_MIN]);
        assert_eq!(save[1], CMD_SAVE_EQ_MODE);
        assert_eq!(save[2], DS3_CUSTOM_SLOT_MIN);

        // Official ZH3 0x92 save status check (`body[2] == 0`).
        assert!(validate_fosi_save_status(&[REPORT_ID, HEADER, CMD_SAVE_EQ_MODE, 0]).is_ok());
        assert!(validate_fosi_save_status(&[REPORT_ID, HEADER, CMD_SAVE_EQ_MODE, 1]).is_err());
        assert!(validate_fosi_save_status(&[REPORT_ID, HEADER, CMD_SET_EQ_MODE, 0]).is_err());

        // Polling predicate ignores stale echoes with the opposite enabled bit.
        assert!(!fosi_enable_ack_matches(&[HEADER, CMD_SET_EQ_ENABLE, 0, 0, 0], true));
        assert!(fosi_enable_ack_matches(&[HEADER, CMD_SET_EQ_ENABLE, 0, 1, 0], true));
        assert!(fosi_enable_ack_matches(&[HEADER, CMD_SET_EQ_ENABLE, 4, 0, 0], true));
        assert!(!fosi_enable_ack_matches(&[HEADER, CMD_SET_EQ_ENABLE, 0, 1], true));
    }

    #[test]
    fn fosi_refresh_capabilities_aligns_dynamic_slots_and_32_band_count() {
        let drv = FosiDriver::new();
        let path = "hid://fosi-ds3-test";
        {
            let mut guard = drv.devices.lock().unwrap();
            let meta = guard.entry(path.to_ascii_lowercase()).or_default();
            meta.model = FosiModel::Ds3;
            meta.mode_count = Some((11, 7)); // custom slots 7..=10 (static default had 7..=11)
            meta.band_count = Some(32);
        }
        let mut caps = DriverCapabilities {
            peq_bands: 8,
            peq_slots: (7..=11)
                .map(|s| ExtraControlOption::i18n_num(s, "peqSlotCustom", (s - 6) as u32, "Custom"))
                .collect(),
            ..Default::default()
        };
        drv.refresh_capabilities(path, &mut caps);

        let values: Vec<i32> = caps.peq_slots.iter().map(|o| o.value).collect();
        assert_eq!(values, vec![7, 8, 9, 10]);
        assert!(caps.peq_slots.iter().all(|o| {
            is_fosi_custom_mode(o.value as u8, FosiModel::Ds3, Some((11, 7)))
        }));
        assert_eq!(caps.peq_bands, 32);

        // Without cached metadata, refresh leaves probe defaults untouched.
        let mut fresh_caps = DriverCapabilities::default();
        drv.refresh_capabilities("hid://unknown", &mut fresh_caps);
        assert_eq!(fresh_caps.peq_bands, 0);
        assert!(fresh_caps.peq_slots.is_empty());
    }

    #[test]
    fn zh1_peq_mode_wire_uses_slot_plus_one_and_wire0_is_not_slot0() {
        for slot in [6u8, 8, 9] {
            let wire = encode_zh1_peq_mode_wire(slot).unwrap();
            assert_eq!(wire, slot + 1);
            assert_eq!(decode_zh1_peq_mode_wire(wire), Some(slot));
        }
        assert_eq!(encode_zh1_peq_mode_wire(0), Ok(1));
        assert_eq!(decode_zh1_peq_mode_wire(0), None);
        assert_eq!(decode_zh1_peq_mode_wire(11), None);
        assert_eq!(decode_zh1_peq_mode_wire(255), None);
        assert!(encode_zh1_peq_mode_wire(10).is_err());
        assert!(encode_zh1_peq_mode_wire(255).is_err());

        let wire = encode_zh1_peq_mode_wire(9).unwrap();
        let frame = build_zh1_passthrough_frame(ZH1_PARAM_SET, ZH1_ADDR_PEQ_MODE, &[wire]);
        let (addr, vals) = parse_zh1_passthrough_frame(&frame).unwrap();
        assert_eq!(addr, ZH1_ADDR_PEQ_MODE);
        assert_eq!(vals, vec![10]);

        let off = build_zh1_passthrough_frame(ZH1_PARAM_SET, ZH1_ADDR_PEQ_MODE, &[0]);
        let (_, vals) = parse_zh1_passthrough_frame(&off).unwrap();
        assert_eq!(vals, vec![0]);
        assert_eq!(decode_zh1_peq_mode_wire(vals[0]), None);
    }

    #[test]
    fn fps_disabled_band_with_nan_never_becomes_enabled() {
        let mut rx = vec![0u8; 64];
        rx[0] = REPORT_ID;
        rx[1] = HEADER;
        rx[2] = CMD_FPS_GET_EQ_BAND;
        rx[3] = 3;
        rx[4] = 0;
        rx[5] = 0; // enabled = false
        rx[6] = FPS_FT_PEAKING;
        rx[7..11].copy_from_slice(&f32::NAN.to_le_bytes());
        rx[11..15].copy_from_slice(&f32::NAN.to_le_bytes());
        rx[15..19].copy_from_slice(&f32::NAN.to_le_bytes());
        let parsed = parse_fosi_fps_band(&rx, 3, 0).expect("disabled malformed band parses");
        assert!(!parsed.enabled);
        assert_eq!(parsed.freq, FOSI_FPS_DEFAULT_FREQS_10[3]);

        rx[5] = 1;
        let parsed = parse_fosi_fps_band(&rx, 3, 0).unwrap();
        assert!(parsed.enabled);

        let nan_band = PeqBand {
            index: 2,
            enabled: true,
            filter_type: FilterType::PK,
            freq: f32::NAN,
            gain: f32::NAN,
            q: f32::NAN,
        };
        let tx = encode_fosi_fps_band(2, &nan_band);
        assert!(f32::from_le_bytes(tx[5..9].try_into().unwrap()).is_finite());
        assert!(f32::from_le_bytes(tx[9..13].try_into().unwrap()).is_finite());
        assert!(f32::from_le_bytes(tx[13..17].try_into().unwrap()).is_finite());
    }

    #[test]
    fn fosi_enable_status_parse_requires_valid_0x9e_response() {
        assert_eq!(
            parse_fosi_enable_status(&[REPORT_ID, HEADER, CMD_GET_EQ_ENABLE, 0, 6]),
            Some((false, 6))
        );
        assert_eq!(
            parse_fosi_enable_status(&[HEADER, CMD_GET_EQ_ENABLE, 1, 9]),
            Some((true, 9))
        );
        assert_eq!(
            parse_fosi_enable_status(&[REPORT_ID, HEADER, CMD_SET_EQ_ENABLE, 0, 1, 6]),
            None
        );
        assert_eq!(
            parse_fosi_enable_status(&[REPORT_ID, HEADER, CMD_GET_EQ_ENABLE, 0]),
            None
        );
    }

    #[test]
    fn fps_readback_comparison_helpers() {
        let expected = PeqBand {
            index: 1,
            enabled: true,
            filter_type: FilterType::LSQ,
            freq: 100.0,
            gain: -3.0,
            q: 0.8,
        };
        let actual = PeqBand {
            freq: 100.2,
            ..expected.clone()
        };
        assert!(fps_band_matches(&expected, &actual));

        let mut wrong_gain = expected.clone();
        wrong_gain.gain = -2.0;
        assert!(!fps_band_matches(&expected, &wrong_gain));

        let mut wrong_enabled = expected.clone();
        wrong_enabled.enabled = false;
        assert!(!fps_band_matches(&expected, &wrong_enabled));

        assert!(fps_pre_gain_matches(-6.0, -6.01));
        assert!(!fps_pre_gain_matches(-6.0, -5.0));
    }
}
