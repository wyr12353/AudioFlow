//! Passive `libusb0` EP0 Vendor Control Transfer driver for Yunji XuanRun (ComTrue CT7601)
//! DAC-AMPs:
//! - YUNJI You Got Me (`0x2FC6:0xF0FB`)
//! - YUNJI 43198 Pro (`0x2FC6:0xF0FC`)
//! - YUNJI 43198 Ultra (`0x2FC6:0xF0FD`)
//!
//! Protocol verified from `com.yunji.setting` v1.7.6 (`XuanRunActivity`) and the MIT-licensed
//! community port `Binbin-miao/yunji-win` (`docs/协议参考.md`, `app/yunji/devices/xuanrun.py`):
//! - USB EP0 Vendor Control Transfer (`bmRequestType=0x43/0xC3`, `bRequest=0xA0/0xA1`,
//!   `wValue=0`, `wIndex=0x09A0`, fixed 7-byte packets) — identical transport to `tanchjim_luna`.
//! - Frame prefix `0xC1 0xA6` (vs `0xC1 0xA5` on Tanchjim LUNA/SPACE).
//! - 60-step hardware volume (`0x04`) using XuanRun's 61-entry nonlinear attenuation table.
//! - ±18 channel balance (`0x05`), 5 digital filters (`0x01`), H/L gain (`0x02`),
//!   LED switch (`0x06`, `0x00=ON`, `0x02=OFF`), and DEPOP switch (`0x07`, `0x00=ON`, `0x01=OFF`).
//! - Hardware has no on-chip PEQ; AudioFlow pairs it with Native APO Soft EQ seamlessly.

use crate::drivers::{DacDriver, HidDeviceInfo, TransportKind};
use crate::model::{
    DacFilter, DriverCapabilities, ExtraControlSpec, GainMode, HardwareState, PeqBand,
};

pub const YUNJI_XUANRUN_VID: u16 = 0x2FC6;
pub const PID_YOU_GOT_ME: u16 = 0xF0FB;
pub const PID_43198_PRO: u16 = 0xF0FC;
pub const PID_43198_ULTRA: u16 = 0xF0FD;

const CMD_SET_FILTER: u8 = 0x01;
const CMD_SET_GAIN: u8 = 0x02;
const CMD_SET_VOLUME: u8 = 0x04;
const CMD_SET_BALANCE: u8 = 0x05;
const CMD_SET_LED: u8 = 0x06;
const CMD_SET_DEPOP: u8 = 0x07;

const CMD_GET_FW_VER: u8 = 0xA0;
const CMD_GET_VOL_BAL: u8 = 0xA2;
const CMD_GET_STATUS: u8 = 0xA3;

const BALANCE_MAX_STEPS: i8 = 18;
const VOLUME_MAX_LEVEL: i32 = 60;

/// XuanRun 61-entry nonlinear hardware volume attenuation table (slider `0..=60` -> register byte).
/// Coarse steps at low volume (`0..7`), fine 2-unit steps above index 15, down to `0x00` (max).
const VOLUME_RAW_BY_LEVEL: [u8; 61] = [
    0xFF, 0xC8, 0xB4, 0xAA, 0xA0, 0x96, 0x8C, 0x82, 122, 116, 110, 106, 102, 98, 94, 90, 88, 86,
    84, 82, 80, 78, 76, 74, 72, 70, 68, 66, 64, 62, 60, 58, 56, 54, 52, 50, 48, 46, 44, 42, 40, 38,
    36, 34, 32, 30, 28, 26, 24, 22, 20, 18, 16, 14, 12, 10, 8, 6, 4, 2, 0,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XuanRunModel {
    YouGotMe,
    Pro43198,
    Ultra43198,
}

impl XuanRunModel {
    pub fn match_device(vid: u16, pid: u16) -> Option<Self> {
        if vid != YUNJI_XUANRUN_VID {
            return None;
        }
        match pid {
            PID_YOU_GOT_ME => Some(Self::YouGotMe),
            PID_43198_PRO => Some(Self::Pro43198),
            PID_43198_ULTRA => Some(Self::Ultra43198),
            _ => None,
        }
    }

    /// Name-only fallback used when Windows has not exposed a USB VID/PID on the audio endpoint.
    /// Requires explicit Yunji branding (`YUNJI` / `云姬`) or the exact `"You Got Me"` string
    /// so unrelated CS43198 dongles never false-match.
    pub fn match_device_name(name: &str) -> Option<Self> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return None;
        }
        let upper = trimmed.to_ascii_uppercase();
        let compact: String = upper
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        let has_yunji_brand = compact.contains("YUNJI") || trimmed.contains("云姬");

        if has_yunji_brand {
            if compact.contains("43198ULTRA") {
                return Some(Self::Ultra43198);
            }
            if compact.contains("43198PRO") {
                return Some(Self::Pro43198);
            }
            if compact.contains("YOUGOTME") || trimmed.contains("一见倾心") {
                return Some(Self::YouGotMe);
            }
        }
        if compact == "YOUGOTME" {
            return Some(Self::YouGotMe);
        }
        None
    }

    pub const fn vid_pid(self) -> (u16, u16) {
        match self {
            Self::YouGotMe => (YUNJI_XUANRUN_VID, PID_YOU_GOT_ME),
            Self::Pro43198 => (YUNJI_XUANRUN_VID, PID_43198_PRO),
            Self::Ultra43198 => (YUNJI_XUANRUN_VID, PID_43198_ULTRA),
        }
    }

    pub const fn display_model(self) -> &'static str {
        match self {
            Self::YouGotMe => "YUNJI You Got Me",
            Self::Pro43198 => "YUNJI 43198 Pro",
            Self::Ultra43198 => "YUNJI 43198 Ultra",
        }
    }
}

pub fn match_xuanrun_model(vid: u16, pid: u16) -> Option<&'static str> {
    XuanRunModel::match_device(vid, pid).map(XuanRunModel::display_model)
}

pub fn build_cmd(cmd: u8, d0: u8, d1: u8) -> [u8; 7] {
    [0xC1, 0xA6, cmd, d0, d1, 0x00, 0x00]
}

pub fn encode_filter(f: DacFilter) -> u8 {
    match f {
        DacFilter::FastLL => 0x00,
        DacFilter::FastPC => 0x01,
        DacFilter::SlowLL => 0x02,
        DacFilter::SlowPC => 0x03,
        DacFilter::NonOS => 0x04,
    }
}

pub fn decode_filter(b: u8) -> Option<DacFilter> {
    match b {
        0x00 => Some(DacFilter::FastLL),
        0x01 => Some(DacFilter::FastPC),
        0x02 => Some(DacFilter::SlowLL),
        0x03 => Some(DacFilter::SlowPC),
        0x04 => Some(DacFilter::NonOS),
        _ => None,
    }
}

pub fn encode_gain(g: GainMode) -> u8 {
    if g == GainMode::High {
        0x01
    } else {
        0x00
    }
}

pub fn decode_gain(b: u8) -> GainMode {
    if b == 0x01 {
        GainMode::High
    } else {
        GainMode::Low
    }
}

/// LED: `0x00` = ON, `0x02` = OFF (matches `XuanRunActivity` and ComTrue CT7601 convention).
pub fn encode_led(enabled: bool) -> u8 {
    if enabled {
        0x00
    } else {
        0x02
    }
}

pub fn decode_led(b: u8) -> bool {
    b == 0x00
}

/// DEPOP: `0x00` = ON, `0x01` = OFF (`XuanRunActivity` uses inverted polarity compared to LUNA).
pub fn encode_depop(enabled: bool) -> u8 {
    if enabled {
        0x00
    } else {
        0x01
    }
}

pub fn decode_depop(b: u8) -> bool {
    b == 0x00
}

/// Encodes signed AudioFlow balance (`-18..=18`, negative = favor left / attenuate right)
/// into `(bal_l, bal_r)` attenuation bytes for `C1 A6 05 <L> <R> 00 00`.
pub fn encode_balance(balance: i8) -> (u8, u8) {
    let clamped = balance.clamp(-BALANCE_MAX_STEPS, BALANCE_MAX_STEPS);
    if clamped < 0 {
        (0, clamped.unsigned_abs())
    } else if clamped > 0 {
        (clamped as u8, 0)
    } else {
        (0, 0)
    }
}

/// Decodes `0xA2` balance bytes (`rx[5]` = L attenuation, `rx[6]` = R attenuation).
pub fn decode_balance(bal_l: u8, bal_r: u8) -> i8 {
    (bal_l as i16 - bal_r as i16).clamp(-BALANCE_MAX_STEPS as i16, BALANCE_MAX_STEPS as i16) as i8
}

pub fn encode_volume_level(level: u8) -> u8 {
    VOLUME_RAW_BY_LEVEL[(level as usize).min(VOLUME_MAX_LEVEL as usize)]
}

pub fn decode_volume_raw(raw: u8) -> Option<u8> {
    VOLUME_RAW_BY_LEVEL
        .iter()
        .position(|candidate| *candidate == raw)
        .map(|level| level as u8)
}

/// Validates a 7-byte XuanRun EP0 reply. Only accepts the `0xA1 0xA6` reply prefix
/// (mirroring `0xA1 0xA5` on LUNA); a `0xC1 0xA6` request echo is not a valid status reply.
pub fn parse_reply_packet(rx: &[u8], expected_cmd: u8) -> Result<[u8; 7], String> {
    if rx.len() != 7 || rx[0] != 0xA1 || rx[1] != 0xA6 || rx[2] != expected_cmd {
        return Err(format!(
            "Unexpected Yunji XuanRun EP0 reply for cmd 0x{expected_cmd:02X} ({}B): {:02X?}",
            rx.len(),
            &rx[..rx.len().min(7)]
        ));
    }
    let mut out = [0u8; 7];
    out.copy_from_slice(rx);
    Ok(out)
}

/// Parses `0xA2` (volume + balance) response: `rx[4]` = volume register, `rx[5]` = L, `rx[6]` = R.
pub fn parse_vol_balance_reply(rx: &[u8; 7]) -> (Option<u8>, i8) {
    (decode_volume_raw(rx[4]), decode_balance(rx[5], rx[6]))
}

/// Parses `0xA3` (status) response: `rx[3]` = filter, `rx[4]` = gain, `rx[5]` = LED, `rx[6]` = DEPOP.
pub fn parse_status_reply(rx: &[u8; 7]) -> (Option<DacFilter>, GainMode, bool, bool) {
    (
        decode_filter(rx[3]),
        decode_gain(rx[4]),
        decode_led(rx[5]),
        decode_depop(rx[6]),
    )
}

#[cfg(windows)]
fn query_xuanrun(
    handle: &crate::drivers::tanchjim_luna::win_libusb0::LibUsb0Handle,
    frame: [u8; 7],
) -> Result<[u8; 7], String> {
    use std::thread;
    use std::time::Duration;

    let mut last_err = String::new();
    for attempt in 0..2 {
        if attempt > 0 {
            thread::sleep(Duration::from_millis(25));
        }
        if let Err(e) = handle.vendor_write(&frame) {
            last_err = e;
            continue;
        }
        thread::sleep(Duration::from_millis(30));
        match handle.vendor_read_vec(7) {
            Ok(rx) => match parse_reply_packet(&rx, frame[2]) {
                Ok(parsed) => return Ok(parsed),
                Err(e) => last_err = e,
            },
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

pub struct YunjiXuanRunDriver;

impl YunjiXuanRunDriver {
    pub fn new() -> Self {
        Self
    }
}

impl Default for YunjiXuanRunDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl DacDriver for YunjiXuanRunDriver {
    fn id(&self) -> &'static str {
        "yunji_xuanrun"
    }

    fn display_name(&self) -> &'static str {
        "Yunji XuanRun (libusb0 EP0)"
    }

    fn transport(&self) -> TransportKind {
        TransportKind::LibUsb0
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        let model = match_xuanrun_model(hid.vid, hid.pid)?;
        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some(format!("{model} · EP0 C1 A6")),
            peq_bands: 0,
            peq_gain_min: 0.0,
            peq_gain_max: 0.0,
            peq_q_max: None,
            shelf_q_is_slope: false,
            peq_uses_soft_eq: false,
            filter_types: Vec::new(),
            supports_ram_preview: false,
            has_peq_toggle: false,
            has_global_gain: false,
            global_gain_range_db: None,
            has_gain_mode: true,
            has_medium_gain: false,
            has_dac_filter: true,
            dac_filters: vec![
                DacFilter::FastLL,
                DacFilter::FastPC,
                DacFilter::SlowLL,
                DacFilter::SlowPC,
                DacFilter::NonOS,
            ],
            has_dac_work_mode: false,
            dac_work_mode_labels: None,
            has_dac_balance: true,
            balance_max: Some(BALANCE_MAX_STEPS),
            has_mic_gain: false,
            has_led_switch: true,
            has_dre_switch: false,
            has_depop_switch: true,
            peq_slots: Vec::new(),
            extra_controls: vec![ExtraControlSpec::hw_volume(0, VOLUME_MAX_LEVEL, 1, 1.0, "")],
            is_software_eq: false,
            write_only: false,
            instant_commit: true,
            ..Default::default()
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        use crate::drivers::tanchjim_luna::win_libusb0::LibUsb0Handle;

        let handle = LibUsb0Handle::open(path)?;

        let firmware_version = query_xuanrun(&handle, build_cmd(CMD_GET_FW_VER, 0, 0))
            .ok()
            .map(|rx| format!("V{}", rx[3]));

        let vol_bal = query_xuanrun(&handle, build_cmd(CMD_GET_VOL_BAL, 0, 0)).ok();
        let mut dac_balance = None;
        let mut extra_values = std::collections::BTreeMap::new();
        if let Some(rx) = vol_bal.as_ref() {
            let (vol, bal) = parse_vol_balance_reply(rx);
            dac_balance = Some(bal);
            if let Some(level) = vol {
                extra_values.insert("hw_volume".to_string(), i32::from(level));
            }
        }

        let status = query_xuanrun(&handle, build_cmd(CMD_GET_STATUS, 0, 0))?;
        let (dac_filter, gain_mode, led_enabled, depop_enabled) = parse_status_reply(&status);

        Ok(HardwareState {
            firmware_version,
            peq_slot: 0,
            peq_enabled: false,
            global_gain_db: 0.0,
            bands: Vec::new(),
            gain_mode: Some(gain_mode),
            dac_filter,
            dac_work_mode: None,
            dac_balance,
            mic_gain_db: None,
            led_enabled: Some(led_enabled),
            dre_enabled: None,
            depop_enabled: Some(depop_enabled),
            extra_values,
            dual_channel_peq: false,
            bands_right: Vec::new(),
            soft_dsp_extras: Default::default(),
        })
    }

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("Yunji XuanRun libusb0 requires Windows".to_string())
    }

    fn apply_peq_ram(
        &self,
        _path: &str,
        _slot: u8,
        _global_gain_db: f32,
        _bands: &[PeqBand],
    ) -> Result<(), String> {
        Err("Yunji XuanRun 43198 series has no hardware PEQ".to_string())
    }

    fn commit_peq_flash(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("Yunji XuanRun 43198 series has no hardware PEQ".to_string())
    }

    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("Yunji XuanRun 43198 series has no hardware PEQ".to_string())
    }

    fn set_gain_mode(&self, path: &str, mode: GainMode) -> Result<(), String> {
        #[cfg(windows)]
        {
            crate::drivers::tanchjim_luna::win_libusb0::send_cmd(
                path,
                build_cmd(CMD_SET_GAIN, encode_gain(mode), 0),
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, mode);
            Err("Yunji XuanRun libusb0 requires Windows".to_string())
        }
    }

    fn set_dac_filter(&self, path: &str, filter: DacFilter) -> Result<(), String> {
        #[cfg(windows)]
        {
            crate::drivers::tanchjim_luna::win_libusb0::send_cmd(
                path,
                build_cmd(CMD_SET_FILTER, encode_filter(filter), 0),
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, filter);
            Err("Yunji XuanRun libusb0 requires Windows".to_string())
        }
    }

    fn set_dac_balance(&self, path: &str, balance: i8) -> Result<(), String> {
        #[cfg(windows)]
        {
            let (l, r) = encode_balance(balance);
            crate::drivers::tanchjim_luna::win_libusb0::send_cmd(
                path,
                build_cmd(CMD_SET_BALANCE, l, r),
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, balance);
            Err("Yunji XuanRun libusb0 requires Windows".to_string())
        }
    }

    fn set_led_enabled(&self, path: &str, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            crate::drivers::tanchjim_luna::win_libusb0::send_cmd(
                path,
                build_cmd(CMD_SET_LED, encode_led(enabled), 0),
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, enabled);
            Err("Yunji XuanRun libusb0 requires Windows".to_string())
        }
    }

    fn set_depop_enabled(&self, path: &str, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            crate::drivers::tanchjim_luna::win_libusb0::send_cmd(
                path,
                build_cmd(CMD_SET_DEPOP, encode_depop(enabled), 0),
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, enabled);
            Err("Yunji XuanRun libusb0 requires Windows".to_string())
        }
    }

    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        if key != "hw_volume" {
            return Err(format!("Unsupported Yunji XuanRun extra control: {key}"));
        }
        #[cfg(windows)]
        {
            let raw = encode_volume_level(value.clamp(0, VOLUME_MAX_LEVEL) as u8);
            crate::drivers::tanchjim_luna::win_libusb0::send_cmd(
                path,
                build_cmd(CMD_SET_VOLUME, raw, 0),
            )
        }
        #[cfg(not(windows))]
        {
            let _ = value;
            Err("Yunji XuanRun libusb0 requires Windows".to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xuanrun_model_matching_by_ids_and_name() {
        assert_eq!(
            match_xuanrun_model(0x2FC6, 0xF0FB),
            Some("YUNJI You Got Me")
        );
        assert_eq!(
            match_xuanrun_model(0x2FC6, 0xF0FC),
            Some("YUNJI 43198 Pro")
        );
        assert_eq!(
            match_xuanrun_model(0x2FC6, 0xF0FD),
            Some("YUNJI 43198 Ultra")
        );
        // Must not claim Tanchjim / iBasso / EarFun devices on shared ComTrue VID 0x2FC6
        assert_eq!(match_xuanrun_model(0x2FC6, 0xF070), None);
        assert_eq!(match_xuanrun_model(0x2FC6, 0xF072), None);
        assert_eq!(match_xuanrun_model(0x2FC6, 0xF0B9), None);
        assert_eq!(match_xuanrun_model(0x2FC6, 0xF0C0), None);

        assert_eq!(
            XuanRunModel::match_device_name("YUNJI43198PRO"),
            Some(XuanRunModel::Pro43198)
        );
        assert_eq!(
            XuanRunModel::match_device_name("耳机 (YUNJI 43198 Pro)"),
            Some(XuanRunModel::Pro43198)
        );
        assert_eq!(
            XuanRunModel::match_device_name("云姬 43198 Pro"),
            Some(XuanRunModel::Pro43198)
        );
        assert_eq!(
            XuanRunModel::match_device_name("YUNJI43198ULTRA"),
            Some(XuanRunModel::Ultra43198)
        );
        assert_eq!(
            XuanRunModel::match_device_name("You Got Me"),
            Some(XuanRunModel::YouGotMe)
        );
        // Unbranded CS43198 dongles must not false-match
        assert_eq!(XuanRunModel::match_device_name("CS43198 Pro DAC"), None);
        assert_eq!(XuanRunModel::match_device_name("Generic 43198 Ultra"), None);
    }

    #[test]
    fn xuanrun_codec_matches_apk_spec() {
        // Filter roundtrip (0..=4)
        for (raw, filter) in [
            (0x00, DacFilter::FastLL),
            (0x01, DacFilter::FastPC),
            (0x02, DacFilter::SlowLL),
            (0x03, DacFilter::SlowPC),
            (0x04, DacFilter::NonOS),
        ] {
            assert_eq!(encode_filter(filter), raw);
            assert_eq!(decode_filter(raw), Some(filter));
        }
        assert_eq!(decode_filter(0x05), None);

        // Gain: 0 = Low, 1 = High
        assert_eq!(
            build_cmd(CMD_SET_GAIN, encode_gain(GainMode::High), 0),
            [0xC1, 0xA6, 0x02, 0x01, 0, 0, 0]
        );
        assert_eq!(decode_gain(0x00), GainMode::Low);
        assert_eq!(decode_gain(0x01), GainMode::High);

        // LED: 0 = ON, 2 = OFF
        assert_eq!(encode_led(true), 0x00);
        assert_eq!(encode_led(false), 0x02);
        assert!(decode_led(0x00));
        assert!(!decode_led(0x02));

        // DEPOP inverted polarity vs LUNA: 0 = ON, 1 = OFF
        assert_eq!(
            build_cmd(CMD_SET_DEPOP, encode_depop(true), 0),
            [0xC1, 0xA6, 0x07, 0x00, 0, 0, 0]
        );
        assert_eq!(
            build_cmd(CMD_SET_DEPOP, encode_depop(false), 0),
            [0xC1, 0xA6, 0x07, 0x01, 0, 0, 0]
        );
        assert!(decode_depop(0x00));
        assert!(!decode_depop(0x01));

        // Balance roundtrip (-18..=+18): negative = favor left (attenuate right)
        for bal in -BALANCE_MAX_STEPS..=BALANCE_MAX_STEPS {
            let (l, r) = encode_balance(bal);
            assert_eq!(decode_balance(l, r), bal);
        }
        assert_eq!(encode_balance(-18), (0, 18));
        assert_eq!(encode_balance(0), (0, 0));
        assert_eq!(encode_balance(18), (18, 0));
        assert_eq!(encode_balance(-30), (0, 18)); // clamped

        // 61-entry volume table strictly monotonic descending and lossless roundtrip
        for level in 0..=60u8 {
            assert_eq!(decode_volume_raw(encode_volume_level(level)), Some(level));
            if level > 0 {
                assert!(encode_volume_level(level) < encode_volume_level(level - 1));
            }
        }
        assert_eq!(encode_volume_level(0), 0xFF);
        assert_eq!(encode_volume_level(1), 0xC8);
        assert_eq!(encode_volume_level(60), 0x00);
        assert_eq!(decode_volume_raw(0xFE), None);
    }

    #[test]
    fn xuanrun_reply_parsers_and_probe_caps() {
        // Accepts A1 A6 (ComTrue reply)
        let a1 = parse_reply_packet(&[0xA1, 0xA6, 0xA2, 0x00, 80, 0, 5], 0xA2).unwrap();
        assert_eq!(parse_vol_balance_reply(&a1), (Some(20), -5));

        let a1_status =
            parse_reply_packet(&[0xA1, 0xA6, 0xA3, 0x04, 0x01, 0x02, 0x00], 0xA3).unwrap();
        assert_eq!(
            parse_status_reply(&a1_status),
            (Some(DacFilter::NonOS), GainMode::High, false, true)
        );

        // Rejects echoed request header (C1 A6, including all-zero status echo), LUNA's A5
        // prefix, mismatched cmd, and truncated replies.
        assert!(parse_reply_packet(&[0xC1, 0xA6, 0xA3, 0x04, 0x01, 0x02, 0x00], 0xA3).is_err());
        assert!(parse_reply_packet(&[0xC1, 0xA6, 0xA3, 0x00, 0x00, 0x00, 0x00], 0xA3).is_err());
        assert!(parse_reply_packet(&[0xA1, 0xA5, 0xA3, 0, 0, 0, 0], 0xA3).is_err());
        assert!(parse_reply_packet(&[0xA1, 0xA6, 0xA2, 0, 0, 0, 0], 0xA3).is_err());
        assert!(parse_reply_packet(&[0xA1, 0xA6, 0xA3, 0], 0xA3).is_err());

        let drv = YunjiXuanRunDriver::new();
        let hid = HidDeviceInfo {
            transport: TransportKind::LibUsb0,
            vid: 0x2FC6,
            pid: 0xF0FC,
            product: Some("YUNJI43198PRO".into()),
            ..Default::default()
        };
        let caps = drv.probe(&hid).expect("43198 Pro must probe");
        assert_eq!(caps.driver_id, "yunji_xuanrun");
        assert_eq!(caps.peq_bands, 0);
        assert!(caps.has_dac_filter);
        assert!(caps.has_gain_mode);
        assert!(caps.has_dac_balance);
        assert_eq!(caps.balance_max, Some(18));
        assert!(caps.has_led_switch);
        assert!(caps.has_depop_switch);
        assert!(!caps.has_dac_work_mode);
        assert!(!caps.has_dre_switch);
        assert_eq!(caps.extra_controls.len(), 1);
        assert_eq!(caps.extra_controls[0].key, "hw_volume");
        assert!(matches!(
            caps.extra_controls[0].kind,
            crate::model::ExtraControlKind::Slider { min: 0, max: 60, .. }
        ));
    }
}
