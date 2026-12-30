//! Hardware control drivers for legacy non-PEQ FiiO USB DAC-AMPs, automatically fused with
//! AudioFlow Native APO Soft EQ (`peq_bands = 0`):
//!
//! 1. [`FiioKa5Driver`] (`id = "fiio_ka5"`, `TransportKind::LibUsb0`):
//!    - **FiiO KA5** (`0x2972:0x0055`) — ComTrue CT7601 + dual CS43198.
//!    - 7-byte EP0 Vendor Control Transfer (`bmRequestType=0x43/0xC3`, `bRequest=0xA0/0xA1`,
//!      `wIndex=0x09A0`, prefix `0xC7 0xA5`), sharing AudioFlow's passive `libusb0` transport.
//!    - Protocol verified from `FiiOControl_V5.0.0.apk` (`sc_config_default.db`, `builder=0xF009`)
//!      and real-hardware MIT driver `Tommy-Geenexus/usb-dongle-control` (`FiioKa5.kt`).
//!
//! 2. [`FiioXmosLegacyDriver`] (`id = "fiio_xmos_legacy"`, `TransportKind::Hid`):
//!    - **FiiO KA13** (`0x2972:0x0061`, `0x2972:0x0062`), **FiiO Q11** (`0x2972:0x0078`),
//!      and **FiiO KA11** (`0x2972:0x0080`, `0x2972:0x0081`) — XMOS 16-byte HID Output Reports
//!      (Report ID `0x00`, write-only hardware registers).
//!    - Protocol verified from `FiiOControl_V5.0.0.apk` (`sc_config_default.db`, `builder=0xF008`),
//!      official FiiO USB DAC Driver 6.16.0 INF PID catalog, and `Tommy-Geenexus/usb-dongle-control`
//!      (`FiioKa13.kt`).

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use crate::drivers::fiio::format_bcd_version;
use crate::drivers::{DacDriver, HidDeviceInfo, TransportKind};
use crate::model::{
    opt_i18n, opt_lit, DacFilter, DacWorkMode, DriverCapabilities, ExtraControlKind,
    ExtraControlSpec, GainMode, HardwareState, PeqBand,
};
use crate::state::lock_unpoison;

pub const FIIO_VID: u16 = 0x2972;

// ---------------------------------------------------------------------------
// FiiO KA5 — ComTrue CT7601 `C7 A5` EP0 (`libusb0`)
// ---------------------------------------------------------------------------

pub const PID_KA5: u16 = 0x0055;

const KA5_CMD_SET_FILTER: u8 = 0x01;
const KA5_CMD_SET_GAIN: u8 = 0x02;
const KA5_CMD_SET_VOLUME: u8 = 0x04;
const KA5_CMD_SET_BALANCE: u8 = 0x05;
const KA5_CMD_SET_DAC_MODE: u8 = 0x06;
const KA5_CMD_SET_HW_MUTE: u8 = 0x07;
const KA5_CMD_SET_SPDIF: u8 = 0x08;
const KA5_CMD_SET_SCREEN_OFF: u8 = 0x09;
const KA5_CMD_SET_HID_MODE: u8 = 0x0A;
const KA5_CMD_SET_BRIGHTNESS: u8 = 0x0B;
const KA5_CMD_SET_SCREEN_ROTATE: u8 = 0x0C;
const KA5_CMD_SET_VOL_MODE: u8 = 0x0D;

const KA5_CMD_GET_VERSION: u8 = 0xA0;
const KA5_CMD_GET_VOL_BAL: u8 = 0xA2;
const KA5_CMD_GET_FILTER_STATE: u8 = 0xA3;
const KA5_CMD_GET_OTHER_STATE: u8 = 0xA4;

const KA5_BALANCE_MAX: i8 = 12;

/// KA5 60-step hardware volume table (slider `0..=60` -> CS43198 register byte).
const KA5_VOL_60: [u8; 61] = [
    255, 190, 182, 174, 166, 158, 150, 142, 134, 126, 120, 114, 108, 102, 96, 90, 86, 82, 78, 74,
    70, 66, 62, 58, 54, 50, 48, 46, 44, 42, 40, 38, 36, 34, 32, 30, 28, 26, 24, 22, 20, 19, 18, 17,
    16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0,
];

/// KA5 120-step hardware volume table (slider `0..=120` -> CS43198 register byte).
const KA5_VOL_120: [u8; 121] = [
    255, 190, 182, 178, 174, 170, 166, 162, 158, 154, 150, 148, 146, 144, 142, 140, 138, 136, 134,
    132, 130, 128, 126, 124, 122, 120, 118, 116, 114, 112, 110, 108, 106, 104, 102, 100, 98, 96,
    94, 92, 90, 88, 86, 84, 82, 80, 78, 76, 74, 72, 70, 69, 68, 67, 66, 65, 64, 63, 62, 61, 60, 59,
    58, 57, 56, 55, 54, 53, 52, 51, 50, 49, 48, 47, 46, 45, 44, 43, 42, 41, 40, 39, 38, 37, 36, 35,
    34, 33, 32, 31, 30, 29, 28, 27, 26, 25, 24, 23, 22, 21, 20, 19, 18, 17, 16, 15, 14, 13, 12, 11,
    10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0,
];

/// KA5 10-step OLED brightness LUT (display level `1..=10` -> hardware PWM byte).
const KA5_BRIGHTNESS: [u8; 10] = [0, 10, 25, 40, 60, 80, 105, 130, 160, 200];

pub fn match_ka5(vid: u16, pid: u16) -> bool {
    vid == FIIO_VID && pid == PID_KA5
}

pub fn match_ka5_name(name: &str) -> bool {
    let upper = name.trim().to_ascii_uppercase();
    if upper.is_empty() {
        return false;
    }
    let tokens: Vec<&str> = upper
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    tokens.contains(&"KA5") && (tokens.contains(&"FIIO") || tokens.len() <= 2)
}

pub fn build_ka5_cmd(cmd: u8, d0: u8, d1: u8) -> [u8; 7] {
    [0xC7, 0xA5, cmd, d0, d1, 0x00, 0x00]
}

pub fn encode_ka5_filter(f: DacFilter) -> u8 {
    match f {
        DacFilter::FastLL => 0,
        DacFilter::FastPC => 1,
        DacFilter::SlowLL => 2,
        DacFilter::SlowPC => 3,
        DacFilter::NonOS => 4,
    }
}

pub fn decode_ka5_filter(b: u8) -> Option<DacFilter> {
    match b {
        0 => Some(DacFilter::FastLL),
        1 => Some(DacFilter::FastPC),
        2 => Some(DacFilter::SlowLL),
        3 => Some(DacFilter::SlowPC),
        4 => Some(DacFilter::NonOS),
        _ => None,
    }
}

/// KA5 `0x05` balance encoding (`ChannelBalance.kt`):
/// positive (favor Right) -> `(value, 0)`, negative (favor Left) -> `(0, |value|)`.
pub fn encode_ka5_balance(balance: i8) -> (u8, u8) {
    let clamped = balance.clamp(-KA5_BALANCE_MAX, KA5_BALANCE_MAX);
    if clamped > 0 {
        (clamped as u8, 0)
    } else if clamped < 0 {
        (0, clamped.unsigned_abs())
    } else {
        (0, 0)
    }
}

/// KA5 `0xA2` balance decode (`rx[5]` = channelRight, `rx[6]` = channelLeft).
pub fn decode_ka5_balance(ch_right: u8, ch_left: u8) -> i8 {
    if ch_right > 0 && ch_left == 0 {
        (ch_right.min(KA5_BALANCE_MAX as u8)) as i8
    } else if ch_left > 0 && ch_right == 0 {
        -((ch_left.min(KA5_BALANCE_MAX as u8)) as i8)
    } else {
        0
    }
}

pub fn encode_ka5_volume(level: u8, steps_60: bool) -> u8 {
    if steps_60 {
        KA5_VOL_60[(level as usize).min(60)]
    } else {
        KA5_VOL_120[(level as usize).min(120)]
    }
}

pub fn decode_ka5_volume(raw: u8, steps_60: bool) -> Option<u8> {
    let table: &[u8] = if steps_60 {
        &KA5_VOL_60
    } else {
        &KA5_VOL_120
    };
    table.iter().position(|&v| v == raw).map(|idx| idx as u8)
}

pub fn encode_ka5_brightness(level: i32) -> u8 {
    let idx = (level.clamp(1, 10) - 1) as usize;
    KA5_BRIGHTNESS[idx]
}

pub fn decode_ka5_brightness(raw: u8) -> i32 {
    KA5_BRIGHTNESS
        .iter()
        .position(|&v| v == raw)
        .map(|idx| (idx + 1) as i32)
        .unwrap_or(3)
}

pub fn format_ka5_fw_version(raw: u8) -> String {
    let major = raw / 100;
    let minor = raw % 100;
    if raw >= 100 {
        format!("V{major}.{minor:02}")
    } else {
        format!("V0.{raw:02}")
    }
}

pub fn parse_ka5_reply(rx: &[u8], expected_cmd: u8) -> Result<[u8; 7], String> {
    if rx.len() != 7 || (rx[0] != 0xA7 && rx[0] != 0xC7) || rx[1] != 0xA5 || rx[2] != expected_cmd {
        return Err(format!(
            "Unexpected FiiO KA5 EP0 reply for cmd 0x{expected_cmd:02X} ({}B): {:02X?}",
            rx.len(),
            &rx[..rx.len().min(7)]
        ));
    }
    let mut out = [0u8; 7];
    out.copy_from_slice(rx);
    Ok(out)
}

#[cfg(windows)]
fn query_ka5(
    handle: &crate::drivers::tanchjim_luna::win_libusb0::LibUsb0Handle,
    frame: [u8; 7],
) -> Result<[u8; 7], String> {
    use std::thread;
    use std::time::Duration;

    let mut last_err = String::new();
    for attempt in 0..2 {
        if attempt > 0 {
            thread::sleep(Duration::from_millis(30));
        }
        if let Err(e) = handle.vendor_write(&frame) {
            last_err = e;
            continue;
        }
        thread::sleep(Duration::from_millis(50));
        match handle.vendor_read_vec(7) {
            Ok(rx) => match parse_ka5_reply(&rx, frame[2]) {
                Ok(parsed) => return Ok(parsed),
                Err(e) => last_err = e,
            },
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

pub struct FiioKa5Driver {
    /// Cached KA5 volume mode per path: `true` = 60 steps (`id=1`), `false` = 120 steps (`id=0`).
    vol_steps_60: Mutex<HashMap<String, bool>>,
}

impl FiioKa5Driver {
    pub fn new() -> Self {
        Self {
            vol_steps_60: Mutex::new(HashMap::new()),
        }
    }

    fn cached_steps_60(&self, path: &str) -> Option<bool> {
        lock_unpoison(&self.vol_steps_60)
            .get(&path.to_ascii_lowercase())
            .copied()
    }
}

/// Resolves the KA5 60/120-step mode from the version reply, preserving any previously
/// cached mode when the query failed instead of silently assuming 120-step mode.
/// Returns `(detected_this_read, effective_mode)`.
fn ka5_steps_mode(
    version_reply: Option<&[u8; 7]>,
    cached: Option<bool>,
) -> (Option<bool>, Option<bool>) {
    match version_reply {
        Some(rx) => {
            let steps_60 = rx[5] == 1;
            (Some(steps_60), Some(steps_60))
        }
        None => (None, cached),
    }
}

impl Default for FiioKa5Driver {
    fn default() -> Self {
        Self::new()
    }
}

impl DacDriver for FiioKa5Driver {
    fn id(&self) -> &'static str {
        "fiio_ka5"
    }

    fn display_name(&self) -> &'static str {
        "FiiO KA5 (libusb0 EP0)"
    }

    fn transport(&self) -> TransportKind {
        TransportKind::LibUsb0
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if !match_ka5(hid.vid, hid.pid) {
            return None;
        }
        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some("FiiO KA5 · EP0 C7 A5".to_string()),
            peq_bands: 0,
            has_gain_mode: true,
            has_dac_filter: true,
            dac_filters: vec![
                DacFilter::FastLL,
                DacFilter::FastPC,
                DacFilter::SlowLL,
                DacFilter::SlowPC,
                DacFilter::NonOS,
            ],
            has_dac_work_mode: true,
            has_dac_balance: true,
            balance_max: Some(KA5_BALANCE_MAX),
            extra_controls: vec![
                ExtraControlSpec::hw_volume(0, 120, 1, 1.0, ""),
                ExtraControlSpec::select_reloading(
                    "fiio_vol_steps",
                    &[opt_lit(0, "120"), opt_lit(1, "60")],
                ),
                ExtraControlSpec::toggle("fiio_hw_mute"),
                ExtraControlSpec::toggle("fiio_coaxial"),
                ExtraControlSpec::select("fiio_hid_mode", &[opt_lit(0, "A"), opt_lit(1, "B")]),
                ExtraControlSpec::slider("fiio_brightness", 1, 10, 1, 1.0, ""),
                ExtraControlSpec::slider("fiio_screen_off", 0, 60, 1, 1.0, "s"),
                ExtraControlSpec::toggle("fiio_screen_rotation"),
            ],
            is_software_eq: false,
            write_only: false,
            instant_commit: true,
            ..Default::default()
        })
    }

    fn refresh_capabilities(&self, path: &str, caps: &mut DriverCapabilities) {
        let Some(&steps_60) = lock_unpoison(&self.vol_steps_60).get(&path.to_ascii_lowercase())
        else {
            return;
        };
        let new_max = if steps_60 { 60 } else { 120 };
        for ctrl in &mut caps.extra_controls {
            if ctrl.key == "hw_volume" {
                if let ExtraControlKind::Slider { max, .. } = &mut ctrl.kind {
                    *max = new_max;
                }
            }
        }
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        use crate::drivers::tanchjim_luna::win_libusb0::LibUsb0Handle;

        let handle = LibUsb0Handle::open(path)?;
        let mut extra_values = BTreeMap::new();

        let ver_rx = query_ka5(&handle, build_ka5_cmd(KA5_CMD_GET_VERSION, 0, 0)).ok();
        let firmware_version = ver_rx.as_ref().map(|rx| format_ka5_fw_version(rx[3]));
        let (detected_steps_60, effective_steps_60) =
            ka5_steps_mode(ver_rx.as_ref(), self.cached_steps_60(path));
        if let Some(steps_60) = detected_steps_60 {
            lock_unpoison(&self.vol_steps_60).insert(path.to_ascii_lowercase(), steps_60);
            extra_values.insert("fiio_vol_steps".to_string(), i32::from(steps_60));
        }
        if let Some(rx) = ver_rx.as_ref() {
            extra_values.insert("fiio_hid_mode".to_string(), i32::from(rx[6] != 0));
        }

        let vol_bal = query_ka5(&handle, build_ka5_cmd(KA5_CMD_GET_VOL_BAL, 0, 0)).ok();
        let dac_balance = vol_bal.as_ref().map(|rx| decode_ka5_balance(rx[5], rx[6]));
        if let (Some(rx), Some(steps_60)) = (vol_bal.as_ref(), effective_steps_60) {
            if let Some(level) = decode_ka5_volume(rx[4], steps_60) {
                extra_values.insert("hw_volume".to_string(), i32::from(level));
            }
        }

        let flt = query_ka5(&handle, build_ka5_cmd(KA5_CMD_GET_FILTER_STATE, 0, 0))?;
        let dac_filter = decode_ka5_filter(flt[3]);
        let gain_mode = Some(if flt[4] == 1 {
            GainMode::High
        } else {
            GainMode::Low
        });
        let dac_work_mode = Some(if flt[5] == 1 {
            DacWorkMode::ClassH
        } else {
            DacWorkMode::ClassAB
        });
        extra_values.insert("fiio_hw_mute".to_string(), i32::from(flt[6] == 1));

        if let Ok(other) = query_ka5(&handle, build_ka5_cmd(KA5_CMD_GET_OTHER_STATE, 0, 0)) {
            extra_values.insert("fiio_coaxial".to_string(), i32::from(other[3] == 1));
            extra_values.insert("fiio_screen_off".to_string(), i32::from(other[4].min(60)));
            extra_values.insert("fiio_brightness".to_string(), decode_ka5_brightness(other[5]));
            extra_values.insert("fiio_screen_rotation".to_string(), i32::from(other[6] == 1));
        }

        Ok(HardwareState {
            firmware_version,
            gain_mode,
            dac_filter,
            dac_work_mode,
            dac_balance,
            extra_values,
            ..Default::default()
        })
    }

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("FiiO KA5 libusb0 requires Windows".to_string())
    }

    fn apply_peq_ram(
        &self,
        _path: &str,
        _slot: u8,
        _global_gain_db: f32,
        _bands: &[PeqBand],
    ) -> Result<(), String> {
        Err("FiiO KA5 has no hardware PEQ".to_string())
    }

    fn commit_peq_flash(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("FiiO KA5 has no hardware PEQ".to_string())
    }

    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("FiiO KA5 has no hardware PEQ".to_string())
    }

    fn set_gain_mode(&self, path: &str, mode: GainMode) -> Result<(), String> {
        #[cfg(windows)]
        {
            let b = u8::from(mode == GainMode::High);
            crate::drivers::tanchjim_luna::win_libusb0::send_cmd(
                path,
                build_ka5_cmd(KA5_CMD_SET_GAIN, b, 0),
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, mode);
            Err("FiiO KA5 libusb0 requires Windows".to_string())
        }
    }

    fn set_dac_filter(&self, path: &str, filter: DacFilter) -> Result<(), String> {
        #[cfg(windows)]
        {
            crate::drivers::tanchjim_luna::win_libusb0::send_cmd(
                path,
                build_ka5_cmd(KA5_CMD_SET_FILTER, encode_ka5_filter(filter), 0),
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, filter);
            Err("FiiO KA5 libusb0 requires Windows".to_string())
        }
    }

    fn set_dac_work_mode(&self, path: &str, mode: DacWorkMode) -> Result<(), String> {
        #[cfg(windows)]
        {
            let b = u8::from(mode == DacWorkMode::ClassH);
            crate::drivers::tanchjim_luna::win_libusb0::send_cmd(
                path,
                build_ka5_cmd(KA5_CMD_SET_DAC_MODE, b, 0),
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, mode);
            Err("FiiO KA5 libusb0 requires Windows".to_string())
        }
    }

    fn set_dac_balance(&self, path: &str, balance: i8) -> Result<(), String> {
        #[cfg(windows)]
        {
            let (b0, b1) = encode_ka5_balance(balance);
            crate::drivers::tanchjim_luna::win_libusb0::send_cmd(
                path,
                build_ka5_cmd(KA5_CMD_SET_BALANCE, b0, b1),
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, balance);
            Err("FiiO KA5 libusb0 requires Windows".to_string())
        }
    }

    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        #[cfg(windows)]
        {
            let mut vol_steps_update: Option<bool> = None;
            let frame = match key {
                "hw_volume" => {
                    let steps_60 = self.cached_steps_60(path).ok_or_else(|| {
                        "FiiO KA5 volume step mode is unknown; read device state first".to_string()
                    })?;
                    let max = if steps_60 { 60 } else { 120 };
                    let raw = encode_ka5_volume(value.clamp(0, max) as u8, steps_60);
                    build_ka5_cmd(KA5_CMD_SET_VOLUME, raw, 0)
                }
                "fiio_vol_steps" => {
                    let steps_60 = value != 0;
                    vol_steps_update = Some(steps_60);
                    build_ka5_cmd(KA5_CMD_SET_VOL_MODE, u8::from(steps_60), 0)
                }
                "fiio_hw_mute" => build_ka5_cmd(KA5_CMD_SET_HW_MUTE, u8::from(value != 0), 0),
                "fiio_coaxial" => build_ka5_cmd(KA5_CMD_SET_SPDIF, u8::from(value != 0), 0),
                "fiio_hid_mode" => build_ka5_cmd(KA5_CMD_SET_HID_MODE, u8::from(value != 0), 0),
                "fiio_brightness" => {
                    build_ka5_cmd(KA5_CMD_SET_BRIGHTNESS, encode_ka5_brightness(value), 0)
                }
                "fiio_screen_off" => {
                    build_ka5_cmd(KA5_CMD_SET_SCREEN_OFF, value.clamp(0, 60) as u8, 0)
                }
                "fiio_screen_rotation" => {
                    build_ka5_cmd(KA5_CMD_SET_SCREEN_ROTATE, u8::from(value != 0), 0)
                }
                _ => return Err(format!("Unsupported FiiO KA5 extra control: {key}")),
            };
            crate::drivers::tanchjim_luna::win_libusb0::send_cmd(path, frame)?;
            if let Some(steps_60) = vol_steps_update {
                lock_unpoison(&self.vol_steps_60).insert(path.to_ascii_lowercase(), steps_60);
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, key, value);
            Err("FiiO KA5 libusb0 requires Windows".to_string())
        }
    }
}

// ---------------------------------------------------------------------------
// FiiO KA13 / KA11 / Q11 — XMOS 16-byte HID (`builder=0xF008`)
// ---------------------------------------------------------------------------

pub const PID_KA13_ALT: u16 = 0x0061;
pub const PID_KA13: u16 = 0x0062;
pub const PID_Q11: u16 = 0x0078;
pub const PID_KA11_UAC1: u16 = 0x0080;
pub const PID_KA11: u16 = 0x0081;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FiioXmosLegacyModel {
    Ka13,
    Ka11,
    Q11,
}

impl FiioXmosLegacyModel {
    pub fn match_hid(hid: &HidDeviceInfo) -> Option<Self> {
        if hid.vid != FIIO_VID {
            return None;
        }
        let p = hid.product.as_deref().unwrap_or("").to_ascii_uppercase();
        // Never steal newer PEQ-capable models if a test or hub aliases a PID.
        if p.contains("KA17") || p.contains("KA15") || p.contains("QX13") || p.contains("QX11") {
            return None;
        }
        if p.contains("KA13") {
            return Some(Self::Ka13);
        }
        if p.contains("KA11") {
            return Some(Self::Ka11);
        }
        if p.contains("Q11") {
            return Some(Self::Q11);
        }
        match hid.pid {
            PID_KA13_ALT | PID_KA13 => Some(Self::Ka13),
            PID_Q11 => Some(Self::Q11),
            PID_KA11_UAC1 | PID_KA11 => Some(Self::Ka11),
            _ => None,
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Ka13 => "FiiO KA13",
            Self::Ka11 => "FiiO KA11",
            Self::Q11 => "FiiO Q11",
        }
    }

    pub const fn has_spdif(self) -> bool {
        matches!(self, Self::Ka13 | Self::Q11)
    }

    pub const fn has_hw_volume(self) -> bool {
        matches!(self, Self::Ka13 | Self::Ka11)
    }
}

/// True when `hid` belongs to the non-PEQ XMOS 16B HID family (KA13 / KA11 / Q11),
/// used by `FiioDriver::probe` to avoid claiming these devices as PEQ HID units.
pub fn is_fiio_xmos_legacy_hid(hid: &HidDeviceInfo) -> bool {
    FiioXmosLegacyModel::match_hid(hid).is_some()
}

/// CS43131/CS43198 `PCM_PATH_CTL` register values verified in `ka13/feature/Filter.kt`.
pub fn encode_ka13_filter_reg(filter: DacFilter) -> u8 {
    match filter {
        DacFilter::FastLL => 0x02,
        DacFilter::FastPC => 0x42,
        DacFilter::SlowLL => 0x82,
        DacFilter::SlowPC => 0xC2,
        DacFilter::NonOS => 0x22,
    }
}

/// Builds the two 16-byte XMOS HID Output Reports for setting the CS43131 DAC filter.
pub fn build_ka13_filter_packets(filter: DacFilter) -> [[u8; 16]; 2] {
    let reg = encode_ka13_filter_reg(filter);
    [
        [
            0x00, 0x11, 0xA0, 0xA2, 0x02, 0x02, 0x01, reg, 0, 0, 0, 0, 0, 0, 0, 0,
        ],
        [
            0x09, 0x11, 0x80, 0x60, 0x00, 0x00, 0x05, 0x09, 0x00, 0x00, 0x01, reg, 0, 0, 0, 0,
        ],
    ]
}

/// Builds the 16-byte XMOS HID Output Report for LED indicator state (`0=On`, `1=Off Once`, `2=Off Always`).
pub fn build_ka13_indicator_packet(state: i32) -> [u8; 16] {
    let (b0, b1) = match state {
        1 => (0xFEu8, 0x01u8),
        2 => (0xFDu8, 0x02u8),
        _ => (0xFFu8, 0x00u8),
    };
    [0x08, 0x51, b0, b1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
}

/// Builds the 16-byte XMOS HID Output Report for Coaxial / S/PDIF output toggle.
pub fn build_ka13_spdif_packet(enabled: bool) -> [u8; 16] {
    [
        0x0A,
        0x52,
        u8::from(enabled),
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
    ]
}

/// Converts 0..=50 user slider volume (`sc_config_default.db`: `min=0, max=50`) into
/// CS43131 0.5 dB attenuation register (`0 = 0 dB max`, `100 = -50 dB min`).
pub fn encode_ka13_volume_att(level: i32) -> u8 {
    ((50 - level.clamp(0, 50)) * 2) as u8
}

/// Builds the 6-packet XMOS HID Output Report sequence that updates dual CS43131 volume + NVS.
pub fn build_ka13_volume_packets(level: i32) -> [[u8; 16]; 6] {
    let att = encode_ka13_volume_att(level);
    [
        [
            0x0C, 0x11, 0xA0, 0xA2, 0x00, 0x10, 0x01, att, 0, 0, 0, 0, 0, 0, 0, 0,
        ],
        [
            0x0D, 0x11, 0xA0, 0xA2, 0x00, 0x11, 0x01, att, 0, 0, 0, 0, 0, 0, 0, 0,
        ],
        [
            0x06, 0x11, 0x00, 0x62, 0x00, 0x00, 0x05, 0x09, 0x00, 0x02, 0x01, att, 0, 0, 0, 0,
        ],
        [
            0x07, 0x11, 0x00, 0x66, 0x00, 0x00, 0x05, 0x09, 0x00, 0x02, 0x01, att, 0, 0, 0, 0,
        ],
        [
            0x07, 0x11, 0x00, 0x62, 0x00, 0x00, 0x05, 0x09, 0x00, 0x01, 0x01, att, 0, 0, 0, 0,
        ],
        [
            0x08, 0x11, 0x00, 0x66, 0x00, 0x00, 0x05, 0x09, 0x00, 0x01, 0x01, att, 0, 0, 0, 0,
        ],
    ]
}

#[derive(Debug, Clone)]
struct XmosLegacyState {
    model: FiioXmosLegacyModel,
    bcd_version: u16,
    dac_filter: DacFilter,
    indicator: i32,
    spdif: bool,
    hw_volume: i32,
}

pub struct FiioXmosLegacyDriver {
    states: Mutex<HashMap<String, XmosLegacyState>>,
}

impl FiioXmosLegacyDriver {
    pub fn new() -> Self {
        Self {
            states: Mutex::new(HashMap::new()),
        }
    }
}

impl Default for FiioXmosLegacyDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl DacDriver for FiioXmosLegacyDriver {
    fn id(&self) -> &'static str {
        "fiio_xmos_legacy"
    }

    fn display_name(&self) -> &'static str {
        "FiiO XMOS HID (KA13 / KA11 / Q11)"
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if crate::drivers::is_standard_input_hid(hid) {
            return None;
        }
        let model = FiioXmosLegacyModel::match_hid(hid)?;
        // Require a real output HID pipe (>= 16B); a 0 length is not a usable XMOS pipe.
        if hid.output_report_len < 16 {
            return None;
        }
        lock_unpoison(&self.states)
            .entry(hid.path.to_ascii_lowercase())
            .or_insert(XmosLegacyState {
                model,
                bcd_version: hid.version,
                dac_filter: DacFilter::FastLL,
                indicator: 0,
                spdif: false,
                hw_volume: 50,
            });

        let mut extra_controls = Vec::new();
        if model.has_hw_volume() {
            extra_controls.push(ExtraControlSpec::hw_volume(0, 50, 1, 1.0, ""));
        }
        extra_controls.push(ExtraControlSpec::select(
            "fiio_indicator",
            &[
                opt_i18n(0, "optOn", "On"),
                opt_i18n(1, "optOffOnce", "Off Once"),
                opt_i18n(2, "optOffAlways", "Always Off"),
            ],
        ));
        if model.has_spdif() {
            extra_controls.push(ExtraControlSpec::toggle("fiio_coaxial"));
        }

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some(format!("{} · XMOS 16B HID", model.display_name())),
            peq_bands: 0,
            has_dac_filter: true,
            dac_filters: vec![
                DacFilter::FastLL,
                DacFilter::FastPC,
                DacFilter::SlowLL,
                DacFilter::SlowPC,
                DacFilter::NonOS,
            ],
            extra_controls,
            is_software_eq: false,
            write_only: true,
            instant_commit: true,
            ..Default::default()
        })
    }

    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let key = path.to_ascii_lowercase();
        let st = lock_unpoison(&self.states).get(&key).cloned();
        let mut extra_values = BTreeMap::new();
        let (fw, flt) = if let Some(s) = st {
            if s.model.has_hw_volume() {
                extra_values.insert("hw_volume".to_string(), s.hw_volume);
            }
            extra_values.insert("fiio_indicator".to_string(), s.indicator);
            if s.model.has_spdif() {
                extra_values.insert("fiio_coaxial".to_string(), i32::from(s.spdif));
            }
            (format_bcd_version(s.bcd_version), Some(s.dac_filter))
        } else {
            (None, Some(DacFilter::FastLL))
        };
        Ok(HardwareState {
            firmware_version: fw,
            dac_filter: flt,
            extra_values,
            ..Default::default()
        })
    }

    fn apply_peq_ram(
        &self,
        _path: &str,
        _slot: u8,
        _global_gain_db: f32,
        _bands: &[PeqBand],
    ) -> Result<(), String> {
        Err("FiiO KA13 / KA11 / Q11 has no hardware PEQ".to_string())
    }

    fn commit_peq_flash(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("FiiO KA13 / KA11 / Q11 has no hardware PEQ".to_string())
    }

    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("FiiO KA13 / KA11 / Q11 has no hardware PEQ".to_string())
    }

    fn set_dac_filter(&self, path: &str, filter: DacFilter) -> Result<(), String> {
        #[cfg(windows)]
        {
            use std::thread;
            use std::time::Duration;
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            for pkt in build_ka13_filter_packets(filter) {
                ch.send_output_payload(0x00, &pkt, 600)?;
                thread::sleep(Duration::from_millis(20));
            }
            if let Some(st) = lock_unpoison(&self.states).get_mut(&path.to_ascii_lowercase()) {
                st.dac_filter = filter;
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, filter);
            Err("FiiO XMOS HID requires Windows".to_string())
        }
    }

    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        #[cfg(windows)]
        {
            use std::thread;
            use std::time::Duration;
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            match key {
                "hw_volume" => {
                    let level = value.clamp(0, 50);
                    for pkt in build_ka13_volume_packets(level) {
                        ch.send_output_payload(0x00, &pkt, 600)?;
                        thread::sleep(Duration::from_millis(15));
                    }
                    if let Some(st) = lock_unpoison(&self.states).get_mut(&path.to_ascii_lowercase())
                    {
                        st.hw_volume = level;
                    }
                    Ok(())
                }
                "fiio_indicator" => {
                    let v = value.clamp(0, 2);
                    let pkt = build_ka13_indicator_packet(v);
                    ch.send_output_payload(0x00, &pkt, 600)?;
                    if let Some(st) = lock_unpoison(&self.states).get_mut(&path.to_ascii_lowercase())
                    {
                        st.indicator = v;
                    }
                    Ok(())
                }
                "fiio_coaxial" => {
                    let on = value != 0;
                    let pkt = build_ka13_spdif_packet(on);
                    ch.send_output_payload(0x00, &pkt, 600)?;
                    if let Some(st) = lock_unpoison(&self.states).get_mut(&path.to_ascii_lowercase())
                    {
                        st.spdif = on;
                    }
                    Ok(())
                }
                _ => Err(format!("Unsupported FiiO XMOS legacy control: {key}")),
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (path, key, value);
            Err("FiiO XMOS HID requires Windows".to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ka5_codec_and_tables_match_verified_spec() {
        assert!(match_ka5(0x2972, 0x0055));
        assert!(!match_ka5(0x2972, 0x0093));
        assert!(match_ka5_name("FiiO KA5"));
        assert!(match_ka5_name("KA5"));
        assert!(!match_ka5_name("FiiO KA15"));

        // Balance roundtrip (-12..=+12)
        for bal in -KA5_BALANCE_MAX..=KA5_BALANCE_MAX {
            let (r, l) = encode_ka5_balance(bal);
            assert_eq!(decode_ka5_balance(r, l), bal);
        }
        assert_eq!(encode_ka5_balance(6), (6, 0));
        assert_eq!(encode_ka5_balance(-6), (0, 6));

        // 60-step & 120-step volume LUTs are strictly descending and lossless
        for lv in 0..=60u8 {
            assert_eq!(decode_ka5_volume(encode_ka5_volume(lv, true), true), Some(lv));
            if lv > 0 {
                assert!(encode_ka5_volume(lv, true) < encode_ka5_volume(lv - 1, true));
            }
        }
        for lv in 0..=120u8 {
            assert_eq!(
                decode_ka5_volume(encode_ka5_volume(lv, false), false),
                Some(lv)
            );
            if lv > 0 {
                assert!(encode_ka5_volume(lv, false) < encode_ka5_volume(lv - 1, false));
            }
        }

        // Brightness 1..=10 roundtrip
        for b in 1..=10 {
            assert_eq!(decode_ka5_brightness(encode_ka5_brightness(b)), b);
        }

        assert_eq!(format_ka5_fw_version(102), "V1.02");
        assert_eq!(format_ka5_fw_version(99), "V0.99");

        // Reply validation accepts both A7 A5 and C7 A5
        assert!(parse_ka5_reply(&[0xA7, 0xA5, 0xA3, 0, 1, 0, 0], 0xA3).is_ok());
        assert!(parse_ka5_reply(&[0xC7, 0xA5, 0xA3, 0, 1, 0, 0], 0xA3).is_ok());
        assert!(parse_ka5_reply(&[0xA1, 0xA5, 0xA3, 0, 1, 0, 0], 0xA3).is_err());

        // Dynamic 120 <-> 60 volume slider refresh
        let drv = FiioKa5Driver::new();
        let hid = HidDeviceInfo {
            path: "libusb0://ka5".into(),
            transport: TransportKind::LibUsb0,
            vid: 0x2972,
            pid: 0x0055,
            product: Some("FiiO KA5".into()),
            ..Default::default()
        };
        let mut caps = drv.probe(&hid).expect("KA5 must probe");
        assert_eq!(caps.peq_bands, 0);
        assert!(caps.has_gain_mode && caps.has_dac_filter && caps.has_dac_work_mode);
        lock_unpoison(&drv.vol_steps_60).insert(hid.path.to_ascii_lowercase(), true);
        drv.refresh_capabilities(&hid.path, &mut caps);
        let vol = caps
            .extra_controls
            .iter()
            .find(|c| c.key == "hw_volume")
            .unwrap();
        assert!(matches!(vol.kind, ExtraControlKind::Slider { max: 60, .. }));
    }

    #[test]
    fn ka13_ka11_q11_xmos_packets_and_probe() {
        assert_eq!(encode_ka13_filter_reg(DacFilter::FastLL), 0x02);
        assert_eq!(encode_ka13_filter_reg(DacFilter::FastPC), 0x42);
        assert_eq!(encode_ka13_filter_reg(DacFilter::SlowLL), 0x82);
        assert_eq!(encode_ka13_filter_reg(DacFilter::SlowPC), 0xC2);
        assert_eq!(encode_ka13_filter_reg(DacFilter::NonOS), 0x22);

        let fp = build_ka13_filter_packets(DacFilter::NonOS);
        assert_eq!(fp[0][7], 0x22);
        assert_eq!(fp[1][11], 0x22);

        assert_eq!(&build_ka13_indicator_packet(0)[..4], &[0x08, 0x51, 0xFF, 0x00]);
        assert_eq!(&build_ka13_indicator_packet(1)[..4], &[0x08, 0x51, 0xFE, 0x01]);
        assert_eq!(&build_ka13_indicator_packet(2)[..4], &[0x08, 0x51, 0xFD, 0x02]);
        assert_eq!(&build_ka13_spdif_packet(true)[..3], &[0x0A, 0x52, 0x01]);

        assert_eq!(encode_ka13_volume_att(50), 0);
        assert_eq!(encode_ka13_volume_att(0), 100);
        let vp = build_ka13_volume_packets(25);
        assert_eq!(vp[0][7], 50);
        assert_eq!(vp[2][11], 50);
        assert_eq!(vp[5][11], 50);

        let drv = FiioXmosLegacyDriver::new();
        let ka13_hid = HidDeviceInfo {
            path: "hid://ka13".into(),
            transport: TransportKind::Hid,
            vid: 0x2972,
            pid: 0x0062,
            product: Some("FiiO KA13".into()),
            usage_page: 0xFF00,
            output_report_len: 17,
            ..Default::default()
        };
        let caps = drv.probe(&ka13_hid).expect("KA13 must probe");
        assert_eq!(caps.peq_bands, 0);
        assert!(caps.write_only);
        assert!(caps.has_dac_filter);
        assert!(caps.extra_controls.iter().any(|c| c.key == "hw_volume"));
        assert!(caps.extra_controls.iter().any(|c| c.key == "fiio_indicator"));
        assert!(caps.extra_controls.iter().any(|c| c.key == "fiio_coaxial"));

        let q11_hid = HidDeviceInfo {
            pid: 0x0078,
            product: Some("FiiO Q11".into()),
            ..ka13_hid.clone()
        };
        let q11_caps = drv.probe(&q11_hid).expect("Q11 must probe");
        assert!(!q11_caps.extra_controls.iter().any(|c| c.key == "hw_volume"));
        assert!(q11_caps.extra_controls.iter().any(|c| c.key == "fiio_coaxial"));

        let ka11_hid = HidDeviceInfo {
            pid: 0x0081,
            product: Some("FiiO KA11".into()),
            ..ka13_hid.clone()
        };
        let ka11_caps = drv.probe(&ka11_hid).expect("KA11 must probe");
        assert!(ka11_caps.extra_controls.iter().any(|c| c.key == "hw_volume"));
        assert!(!ka11_caps.extra_controls.iter().any(|c| c.key == "fiio_coaxial"));

        // XMOS requires a real >=16-byte output pipe; 0 must also be rejected.
        let mut zero_out = ka13_hid.clone();
        zero_out.output_report_len = 0;
        assert!(drv.probe(&zero_out).is_none());
        let mut short_out = ka13_hid.clone();
        short_out.output_report_len = 8;
        assert!(drv.probe(&short_out).is_none());
    }

    #[test]
    fn ka5_version_query_failure_preserves_cache_and_never_assumes_120_steps() {
        let mut rx_60 = [0u8; 7];
        rx_60[5] = 1;
        let mut rx_120 = [0u8; 7];
        rx_120[5] = 0;

        assert_eq!(ka5_steps_mode(Some(&rx_60), None), (Some(true), Some(true)));
        assert_eq!(
            ka5_steps_mode(Some(&rx_120), Some(true)),
            (Some(false), Some(false))
        );
        // Failed version query: no detected value, preserve prior cache; with no cache the
        // mode stays unknown instead of defaulting to 120-step mode (false).
        assert_eq!(ka5_steps_mode(None, Some(true)), (None, Some(true)));
        assert_eq!(ka5_steps_mode(None, None), (None, None));

        // Cache preserves a previously known mode and is not overwritten on failure.
        let drv = FiioKa5Driver::new();
        let path = "libusb0://ka5";
        assert_eq!(drv.cached_steps_60(path), None);
        lock_unpoison(&drv.vol_steps_60).insert(path.to_string(), true);
        assert_eq!(drv.cached_steps_60(path), Some(true));
        assert_eq!(ka5_steps_mode(None, drv.cached_steps_60(path)), (None, Some(true)));
    }
}
