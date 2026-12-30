//! Passive `libusb0` EP0 Vendor Control Transfer driver for Shanling / ONIX / EarFun-OEM A-Gen
//! ComTrue DAC-AMPs (`bmRequestType=0x43/0xC3`, `bRequest=0xA0/0xA1`, `wValue=0`, `wIndex=0x09A0`).
//!
//! Zero bundled `.sys` / zero UAC: reuses the passive `libusb0` Win32 `DeviceIoControl` layer in
//! `tanchjim_luna::win_libusb0`. Only activates when a user already has `libusb0` filtering the
//! device; otherwise the device seamlessly uses Windows Generic Audio + AudioFlow DSP soft EQ.
//!
//! Protocol verified from `EddictPlayer.apk` v2.3.8:
//! - Legacy `C7 A5` 7B + checksum: `UA1` (`20B1:302F`), `UA1 Pro` (`20B1:302E`), `UA2` (`20B1:303F`)
//! - `UA3New` `C7 A3` 5B write / 8B read: `UA3` (`20B1:302B`), `UA2 Plus` (`20B1:3028`),
//!   `UA1 Plus` (`20B1:3027`), `UA1s` (`20B1:301F` + product `"Shanling UA1s"`), `EarFun UA100` (`2FC6:F0C0`)
//! - `UA4` `C7 A3` 7B write / 12B read: `UA4` (`20B1:3026`, `20B1:26B6`), `ONIX Alpha XI1` (`26B6:60C0`)
//! - `UA5` `C7 A3` 5B write / 16B read: `UA5` (`20B1:302D`)

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use crate::drivers::shanling::{
    decode_standard_5filter, encode_standard_5filter, SHANLING_SHARED_PID, SHANLING_XMOS_VID,
};
use crate::drivers::{DacDriver, HidDeviceInfo, TransportKind};
use crate::model::{
    DacFilter, DriverCapabilities, ExtraControlSpec, GainMode, HardwareState, PeqBand,
};
use crate::state::lock_unpoison;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AGenModel {
    Ua1,
    Ua1Pro,
    Ua2,
    Ua1s,
    Ua1Plus,
    Ua2Plus,
    Ua3,
    Ua4,
    OnixXi1,
    Ua5,
    EarFunUa100,
}

impl AGenModel {
    pub fn match_device(vid: u16, pid: u16, product: Option<&str>) -> Option<Self> {
        match (vid, pid) {
            (0x20B1, 0x302F) => Some(Self::Ua1),
            (0x20B1, 0x302E) => Some(Self::Ua1Pro),
            (0x20B1, 0x303F) => Some(Self::Ua2),
            (0x20B1, 0x3027) => Some(Self::Ua1Plus),
            (0x20B1, 0x3028) => Some(Self::Ua2Plus),
            (0x20B1, 0x302B) => Some(Self::Ua3),
            (0x20B1, 0x3026) | (0x20B1, 0x26B6) => Some(Self::Ua4),
            (0x26B6, 0x60C0) => Some(Self::OnixXi1),
            (0x20B1, 0x302D) => Some(Self::Ua5),
            (0x2FC6, 0xF0C0) => Some(Self::EarFunUa100),
            (SHANLING_XMOS_VID, SHANLING_SHARED_PID) => {
                let lc = product.unwrap_or("").trim().to_ascii_lowercase();
                if lc.starts_with("shanling ua1s") {
                    Some(Self::Ua1s)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Name-only fallback used when Windows has not exposed a USB VID/PID for the endpoint.
    pub fn match_device_name(name: &str) -> Option<Self> {
        let lower = name.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return None;
        }
        let tokens: Vec<&str> = lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|s| !s.is_empty())
            .collect();
        let has = |seq: &[&str]| {
            tokens
                .windows(seq.len())
                .any(|window| window.iter().zip(seq).all(|(a, b)| *a == *b))
        };
        if has(&["ua1s"]) || has(&["ua1", "s"]) {
            Some(Self::Ua1s)
        } else if has(&["ua1", "pro"]) {
            Some(Self::Ua1Pro)
        } else if has(&["ua1", "plus"]) {
            Some(Self::Ua1Plus)
        } else if has(&["ua1"]) {
            Some(Self::Ua1)
        } else if has(&["ua2", "plus"]) {
            Some(Self::Ua2Plus)
        } else if has(&["ua2"]) {
            Some(Self::Ua2)
        } else if has(&["ua3"]) {
            Some(Self::Ua3)
        } else if has(&["ua4"]) {
            Some(Self::Ua4)
        } else if has(&["ua5"]) {
            Some(Self::Ua5)
        } else if has(&["ua100"]) {
            Some(Self::EarFunUa100)
        } else if has(&["alpha", "xi1"]) {
            Some(Self::OnixXi1)
        } else {
            None
        }
    }

    /// Primary USB VID/PID for name-based fallback (UA4 primary PID is 0x3026).
    pub fn vid_pid(self) -> (u16, u16) {
        match self {
            Self::Ua1 => (SHANLING_XMOS_VID, 0x302F),
            Self::Ua1Pro => (SHANLING_XMOS_VID, 0x302E),
            Self::Ua2 => (SHANLING_XMOS_VID, 0x303F),
            Self::Ua1s => (SHANLING_XMOS_VID, SHANLING_SHARED_PID),
            Self::Ua1Plus => (SHANLING_XMOS_VID, 0x3027),
            Self::Ua2Plus => (SHANLING_XMOS_VID, 0x3028),
            Self::Ua3 => (SHANLING_XMOS_VID, 0x302B),
            Self::Ua4 => (SHANLING_XMOS_VID, 0x3026),
            Self::OnixXi1 => (0x26B6, 0x60C0),
            Self::Ua5 => (SHANLING_XMOS_VID, 0x302D),
            Self::EarFunUa100 => (0x2FC6, 0xF0C0),
        }
    }

    pub fn display_model(self) -> &'static str {
        match self {
            Self::Ua1 => "Shanling UA1",
            Self::Ua1Pro => "Shanling UA1 Pro",
            Self::Ua2 => "Shanling UA2",
            Self::Ua1s => "Shanling UA1s",
            Self::Ua1Plus => "Shanling UA1 Plus",
            Self::Ua2Plus => "Shanling UA2 Plus",
            Self::Ua3 => "Shanling UA3",
            Self::Ua4 => "Shanling UA4",
            Self::OnixXi1 => "ONIX Alpha XI1",
            Self::Ua5 => "Shanling UA5",
            Self::EarFunUa100 => "EarFun UA100",
        }
    }

    pub fn default_manufacturer(self) -> &'static str {
        match self {
            Self::OnixXi1 => "ONIX",
            Self::EarFunUa100 => "EarFun",
            _ => "Shanling",
        }
    }

    pub fn is_write_only(self) -> bool {
        matches!(self, Self::Ua1 | Self::Ua1Pro)
    }

    pub fn balance_max(self) -> i8 {
        match self {
            Self::Ua1 | Self::Ua1Pro | Self::Ua2 => 20,
            _ => 12,
        }
    }

    /// UA4 / ONIX Alpha XI1 have no hardware VOLUME command (`UA4Manager` has no VOLUME InfoType).
    pub fn has_hw_volume(self) -> bool {
        !matches!(
            self,
            Self::Ua1 | Self::Ua1Pro | Self::Ua2 | Self::Ua4 | Self::OnixXi1
        )
    }
}

/// Validates an A-Gen extra control before touching the device.
pub fn validate_agen_extra_control(model: AGenModel, key: &str) -> Result<(), String> {
    if key != "hw_volume" {
        return Err(format!("Unsupported Shanling A-Gen extra control: {key}"));
    }
    if !model.has_hw_volume() {
        return Err("Hardware volume is not supported on this Shanling model".to_string());
    }
    Ok(())
}

/// Computes `sum(bytes[0..6]) & 0xFF` checksum for Legacy A-Gen (`UA1` / `UA1 Pro` / `UA2`) 7B `C7 A5` frames.
pub fn build_c7a5_frame(b2: u8, b3: u8, b4: u8, b5: u8) -> [u8; 7] {
    let mut f = [0xC7, 0xA5, b2, b3, b4, b5, 0x00];
    let sum = f[..6].iter().fold(0u8, |acc, &x| acc.wrapping_add(x));
    f[6] = sum;
    f
}

pub fn build_agen_gain_frame(model: AGenModel, mode: GainMode) -> Vec<u8> {
    let high = mode == GainMode::High;
    match model {
        AGenModel::Ua1 => {
            build_c7a5_frame(0x02, 0x20, if high { 0x03 } else { 0x02 }, 0x00).to_vec()
        }
        AGenModel::Ua1Pro => {
            build_c7a5_frame(0x02, 0x20, if high { 0x01 } else { 0x02 }, 0x00).to_vec()
        }
        AGenModel::Ua2 => {
            build_c7a5_frame(0x02, 0x14, if high { 0x62 } else { 0x31 }, 0x00).to_vec()
        }
        AGenModel::Ua4 | AGenModel::OnixXi1 => {
            vec![0xC7, 0xA3, 0x03, if high { 1 } else { 0 }, 0, 0, 0]
        }
        _ => vec![0xC7, 0xA3, 0x03, if high { 1 } else { 0 }, 0],
    }
}

pub fn build_agen_filter_frame(model: AGenModel, filter: DacFilter) -> Vec<u8> {
    let idx = encode_standard_5filter(filter);
    match model {
        AGenModel::Ua1 | AGenModel::Ua2 => {
            // UA1 / UA2 shift filter index left by 5 bits (0x00, 0x20, 0x40, 0x60, 0x80)
            build_c7a5_frame(0x01, 0x07, idx << 5, 0x00).to_vec()
        }
        AGenModel::Ua1Pro => {
            // UA1ProControl maps index 1 -> 5
            let v = if idx == 1 { 5 } else { idx };
            build_c7a5_frame(0x01, 0x07, v, 0x00).to_vec()
        }
        AGenModel::Ua4 | AGenModel::OnixXi1 => vec![0xC7, 0xA3, 0x02, idx, 0, 0, 0],
        _ => vec![0xC7, 0xA3, 0x02, idx, 0],
    }
}

pub fn build_agen_balance_frame(model: AGenModel, balance: i8) -> Vec<u8> {
    let max = model.balance_max();
    let b = balance.clamp(-max, max);
    match model {
        // UA1 / UA1 Pro / UA2: C7 A5 03 <R_shift> <L_shift> 00 <sum>
        AGenModel::Ua1 | AGenModel::Ua1Pro | AGenModel::Ua2 => {
            if b < 0 {
                build_c7a5_frame(0x03, 0x00, b.unsigned_abs(), 0x00).to_vec()
            } else {
                build_c7a5_frame(0x03, b as u8, 0x00, 0x00).to_vec()
            }
        }
        // UA4 / ONIX Alpha XI1: cmd 0x0C = Left, cmd 0x0D = Right
        AGenModel::Ua4 | AGenModel::OnixXi1 => {
            if b < 0 {
                vec![0xC7, 0xA3, 0x0C, b.unsigned_abs(), 0, 0, 0]
            } else {
                vec![0xC7, 0xA3, 0x0D, b as u8, 0, 0, 0]
            }
        }
        // UA3New / UA5: C7 A3 04 <left> <right>
        _ => {
            if b < 0 {
                vec![0xC7, 0xA3, 0x04, b.unsigned_abs(), 0]
            } else {
                vec![0xC7, 0xA3, 0x04, 0, b as u8]
            }
        }
    }
}

/// Decodes `UA2` 7-byte readback (`C7 A5 07 ...`) into `(gain, filter, balance)`.
pub fn parse_ua2_state(rx: &[u8]) -> Option<(GainMode, DacFilter, i8)> {
    if rx.len() < 7 {
        return None;
    }
    let gain = if rx[3] == 0x62 {
        GainMode::High
    } else {
        GainMode::Low
    };
    let filter_pos = match rx[4] {
        0x20 => 1,
        0x40 => 2,
        0x60 => 3,
        0x80 | 0xC0 | 0xE0 => 4,
        _ => 0,
    };
    let bal = (-(rx[6] as i8 as i16)).clamp(-20, 20) as i8;
    Some((gain, decode_standard_5filter(filter_pos), bal))
}

/// Decodes `UA3New` (8B) / `UA5` (16B) `C7 A3 F0` readback:
/// `[?, vol, filter, gain, bal_l, bal_r, ...]`.
pub fn parse_ua3new_state(rx: &[u8]) -> Option<(GainMode, DacFilter, i8)> {
    if rx.len() < 6 {
        return None;
    }
    let filter = decode_standard_5filter(rx[2]);
    let gain = if rx[3] != 0 {
        GainMode::High
    } else {
        GainMode::Low
    };
    let bal = (rx[5] as i16 - rx[4] as i16).clamp(-12, 12) as i8;
    Some((gain, filter, bal))
}

/// Decodes `UA4` / `ONIX Alpha XI1` 12-byte `C7 A3 F0` readback:
/// `[?, vol, gain, filter, bal_i8, ...]`.
pub fn parse_ua4_state(rx: &[u8]) -> Option<(GainMode, DacFilter, i8)> {
    if rx.len() < 5 {
        return None;
    }
    let gain = if rx[2] != 0 {
        GainMode::High
    } else {
        GainMode::Low
    };
    let filter = decode_standard_5filter(rx[3]);
    let bal = (rx[4] as i8).clamp(-12, 12);
    Some((gain, filter, bal))
}

pub struct ShanlingAGenDriver {
    models: Mutex<HashMap<String, AGenModel>>,
}

impl ShanlingAGenDriver {
    pub fn new() -> Self {
        Self {
            models: Mutex::new(HashMap::new()),
        }
    }

    fn model_for(&self, path: &str) -> AGenModel {
        lock_unpoison(&self.models)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or(AGenModel::Ua3)
    }
}

impl Default for ShanlingAGenDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl DacDriver for ShanlingAGenDriver {
    fn id(&self) -> &'static str {
        "shanling_agen"
    }

    fn display_name(&self) -> &'static str {
        "Shanling / ONIX A-Gen (libusb0 EP0)"
    }

    fn transport(&self) -> TransportKind {
        TransportKind::LibUsb0
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        let model = AGenModel::match_device(hid.vid, hid.pid, hid.product.as_deref())?;
        lock_unpoison(&self.models).insert(hid.path.to_ascii_lowercase(), model);

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some(format!("{} · EP0 libusb0 (Beta)", model.display_model())),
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
                DacFilter::SlowLL,
                DacFilter::FastPC,
                DacFilter::SlowPC,
                DacFilter::NonOS,
            ],
            has_dac_work_mode: false,
            dac_work_mode_labels: None,
            has_dac_balance: true,
            balance_max: Some(model.balance_max()),
            has_mic_gain: false,
            has_led_switch: false,
            has_dre_switch: false,
            has_depop_switch: false,
            peq_slots: Vec::new(),
            extra_controls: if model.has_hw_volume() {
                vec![ExtraControlSpec::hw_volume(0, 100, 1, 1.0, "")]
            } else {
                Vec::new()
            },
            is_software_eq: false,
            write_only: model.is_write_only(),
            instant_commit: true,
            ..Default::default()
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        use crate::drivers::tanchjim_luna::win_libusb0;

        let model = self.model_for(path);
        let (gain_mode, dac_filter, dac_balance, hw_volume) = match model {
            AGenModel::Ua1 | AGenModel::Ua1Pro => {
                (Some(GainMode::Low), Some(DacFilter::FastLL), Some(0), None)
            }
            AGenModel::Ua2 => {
                let tx = build_c7a5_frame(0x07, 0, 0, 0);
                let rx = win_libusb0::query_raw(path, &tx, 7, 50)?;
                let (g, f, b) = parse_ua2_state(&rx)
                    .ok_or_else(|| format!("Unexpected UA2 EP0 reply: {rx:02X?}"))?;
                (Some(g), Some(f), Some(b), None)
            }
            AGenModel::Ua4 | AGenModel::OnixXi1 => {
                let tx = [0xC7, 0xA3, 0xF0, 0, 0, 0, 0];
                let rx = win_libusb0::query_raw(path, &tx, 12, 50)?;
                let (g, f, b) = parse_ua4_state(&rx)
                    .ok_or_else(|| format!("Unexpected UA4 EP0 reply: {rx:02X?}"))?;
                // No hardware VOLUME command on UA4 / ONIX Alpha XI1.
                (Some(g), Some(f), Some(b), None)
            }
            AGenModel::Ua5 => {
                let tx = [0xC7, 0xA3, 0xF0, 0, 0, 0, 0];
                let rx = win_libusb0::query_raw(path, &tx, 16, 50)?;
                let (g, f, b) = parse_ua3new_state(&rx)
                    .ok_or_else(|| format!("Unexpected UA5 EP0 reply: {rx:02X?}"))?;
                (Some(g), Some(f), Some(b), Some(rx[1].min(100)))
            }
            _ => {
                let tx = [0xC7, 0xA3, 0xF0, 0, 0, 0, 0, 0];
                let rx = win_libusb0::query_raw(path, &tx, 8, 50)?;
                let (g, f, b) = parse_ua3new_state(&rx)
                    .ok_or_else(|| format!("Unexpected UA3New EP0 reply: {rx:02X?}"))?;
                (Some(g), Some(f), Some(b), Some(rx[1].min(100)))
            }
        };

        let mut extra_values = BTreeMap::new();
        if let Some(v) = hw_volume {
            extra_values.insert("hw_volume".to_string(), i32::from(v));
        }

        Ok(HardwareState {
            firmware_version: None,
            peq_slot: 0,
            peq_enabled: false,
            global_gain_db: 0.0,
            bands: Vec::new(),
            gain_mode,
            dac_filter,
            dac_work_mode: None,
            dac_balance,
            mic_gain_db: None,
            led_enabled: None,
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
        Err("Shanling A-Gen libusb0 driver requires Windows".to_string())
    }

    fn apply_peq_ram(&self, _path: &str, _slot: u8, _g: f32, _b: &[PeqBand]) -> Result<(), String> {
        Err("Shanling A-Gen DAC does not support hardware PEQ".to_string())
    }

    fn commit_peq_flash(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("Shanling A-Gen DAC does not support hardware PEQ".to_string())
    }

    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("Shanling A-Gen DAC does not support hardware PEQ".to_string())
    }

    #[cfg(windows)]
    fn set_gain_mode(&self, path: &str, mode: GainMode) -> Result<(), String> {
        let model = self.model_for(path);
        crate::drivers::tanchjim_luna::win_libusb0::send_raw(
            path,
            &build_agen_gain_frame(model, mode),
        )
    }

    #[cfg(windows)]
    fn set_dac_filter(&self, path: &str, filter: DacFilter) -> Result<(), String> {
        let model = self.model_for(path);
        crate::drivers::tanchjim_luna::win_libusb0::send_raw(
            path,
            &build_agen_filter_frame(model, filter),
        )
    }

    #[cfg(windows)]
    fn set_dac_balance(&self, path: &str, balance: i8) -> Result<(), String> {
        let model = self.model_for(path);
        crate::drivers::tanchjim_luna::win_libusb0::send_raw(
            path,
            &build_agen_balance_frame(model, balance),
        )
    }

    #[cfg(windows)]
    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        let model = self.model_for(path);
        validate_agen_extra_control(model, key)?;
        let v = value.clamp(0, 100) as u8;
        crate::drivers::tanchjim_luna::win_libusb0::send_raw(path, &[0xC7, 0xA3, 0x01, v, 0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agen_legacy_c7a5_frames_and_checksums() {
        // UA2 High/Low gain: C7 A5 02 14 62/31 00 <sum>
        let ua2_hi = build_agen_gain_frame(AGenModel::Ua2, GainMode::High);
        assert_eq!(ua2_hi, vec![0xC7, 0xA5, 0x02, 0x14, 0x62, 0x00, 0xE4]);
        let ua2_lo = build_agen_gain_frame(AGenModel::Ua2, GainMode::Low);
        assert_eq!(ua2_lo, vec![0xC7, 0xA5, 0x02, 0x14, 0x31, 0x00, 0xB3]);

        // UA1 vs UA1 Pro gain bytes differ (03/02 vs 01/02)
        assert_eq!(
            build_agen_gain_frame(AGenModel::Ua1, GainMode::High)[4],
            0x03
        );
        assert_eq!(
            build_agen_gain_frame(AGenModel::Ua1Pro, GainMode::High)[4],
            0x01
        );

        // UA1 / UA2 filter shifts left by 5 bits; UA1 Pro maps index 1 -> 5
        assert_eq!(
            build_agen_filter_frame(AGenModel::Ua2, DacFilter::FastPC)[4],
            0x40
        );
        assert_eq!(
            build_agen_filter_frame(AGenModel::Ua1Pro, DacFilter::SlowLL)[4],
            0x05
        );

        // UA2 readback parser
        let (g, f, b) = parse_ua2_state(&[0, 0, 0, 0x62, 0x40, 0, (-4i8) as u8]).unwrap();
        assert_eq!((g, f, b), (GainMode::High, DacFilter::FastPC, 4));
    }

    #[test]
    fn agen_ua3new_and_ua4_frames() {
        assert_eq!(
            build_agen_gain_frame(AGenModel::Ua3, GainMode::High),
            vec![0xC7, 0xA3, 0x03, 1, 0]
        );
        assert_eq!(
            build_agen_balance_frame(AGenModel::Ua3, -5),
            vec![0xC7, 0xA3, 0x04, 5, 0]
        );
        assert_eq!(
            build_agen_balance_frame(AGenModel::Ua4, -6),
            vec![0xC7, 0xA3, 0x0C, 6, 0, 0, 0]
        );
        assert_eq!(
            build_agen_balance_frame(AGenModel::OnixXi1, 4),
            vec![0xC7, 0xA3, 0x0D, 4, 0, 0, 0]
        );

        assert_eq!(
            parse_ua3new_state(&[0, 50, 2, 1, 3, 0, 0, 0]),
            Some((GainMode::High, DacFilter::FastPC, -3))
        );
        assert_eq!(
            parse_ua4_state(&[0, 50, 1, 3, (-7i8) as u8, 0, 0, 0, 0, 0, 0, 0]),
            Some((GainMode::High, DacFilter::SlowPC, -7))
        );
    }

    #[test]
    fn agen_ua4_and_onix_xi1_have_no_hardware_volume() {
        assert!(!AGenModel::Ua4.has_hw_volume());
        assert!(!AGenModel::OnixXi1.has_hw_volume());
        assert!(!AGenModel::Ua1.has_hw_volume());
        assert!(!AGenModel::Ua1Pro.has_hw_volume());
        assert!(!AGenModel::Ua2.has_hw_volume());
        for model in [
            AGenModel::Ua1s,
            AGenModel::Ua1Plus,
            AGenModel::Ua2Plus,
            AGenModel::Ua3,
            AGenModel::Ua5,
            AGenModel::EarFunUa100,
        ] {
            assert!(model.has_hw_volume(), "{model:?} should keep hw_volume");
        }

        // Validation rejects hw_volume for UA4 / ONIX XI1 and unknown keys for all models.
        for model in [AGenModel::Ua4, AGenModel::OnixXi1] {
            assert!(validate_agen_extra_control(model, "hw_volume").is_err());
            assert!(validate_agen_extra_control(model, "other").is_err());
        }
        assert!(validate_agen_extra_control(AGenModel::Ua5, "hw_volume").is_ok());
        assert!(validate_agen_extra_control(AGenModel::Ua3, "hw_volume").is_ok());
        assert!(validate_agen_extra_control(AGenModel::Ua5, "other").is_err());

        let drv = ShanlingAGenDriver::new();
        let make_hid = |vid, pid, product: &str, path: &str| HidDeviceInfo {
            path: path.into(),
            transport: TransportKind::LibUsb0,
            vid,
            pid,
            product: Some(product.into()),
            ..Default::default()
        };
        let ua4 = drv
            .probe(&make_hid(0x20B1, 0x3026, "Shanling UA4", "libusb://ua4"))
            .expect("UA4 probes");
        assert!(ua4.extra_controls.is_empty(), "UA4 has no hw_volume control");
        let xi1 = drv
            .probe(&make_hid(0x26B6, 0x60C0, "ONIX Alpha XI1", "libusb://xi1"))
            .expect("XI1 probes");
        assert!(xi1.extra_controls.is_empty(), "XI1 has no hw_volume control");
        let ua5 = drv
            .probe(&make_hid(0x20B1, 0x302D, "Shanling UA5", "libusb://ua5"))
            .expect("UA5 probes");
        assert_eq!(ua5.extra_controls.len(), 1);
        assert_eq!(ua5.extra_controls[0].key, "hw_volume");
    }

    #[test]
    fn agen_model_matching_respects_shared_vid_pid() {
        assert_eq!(
            AGenModel::match_device(0x20B1, 0x301F, Some("Shanling UA1s")),
            Some(AGenModel::Ua1s)
        );
        assert_eq!(
            AGenModel::match_device(0x20B1, 0x301F, Some("Shanling EH50")),
            None
        );
        assert_eq!(
            AGenModel::match_device(0x20B1, 0x301F, Some("Shanling EH3")),
            None
        );
        assert_eq!(
            AGenModel::match_device(0x2FC6, 0xF0C0, Some("EarFun UA100")),
            Some(AGenModel::EarFunUa100)
        );
        assert_eq!(
            AGenModel::match_device(0x2FC6, 0xF0F0, Some("TANCHJIM-LUNA AT")),
            None
        );
        assert_eq!(
            AGenModel::match_device(0x26B6, 0x60C0, Some("ONIX Alpha XI1")),
            Some(AGenModel::OnixXi1)
        );
    }
}
