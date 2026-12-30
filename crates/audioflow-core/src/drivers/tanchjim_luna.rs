//! Passive `libusb0` EP0 Vendor Control Transfer driver for Tanchjim ComTrue DAC-AMPs:
//! - TANCHJIM-SPACE (`0x2FC6:0xF070`)
//! - TANCHJIM-LUNA (`0x2FC6:0xF072`)
//! - TANCHJIM-LUNA AT (`0x2FC6:0xF0F0`)
//!
//! Protocol verified from `TanchjimSoftware.exe` v1.0.3.1 (`DACAMPDevice`, `0x140071520`–`0x14007276A`)
//! and `com.tanchjim.android` v2.5.8.1 (`LUNACommand` + `UsbConnectProvider`).
//!
//! Zero bundled `.sys` / zero UAC: only talks to devices already exposed by an installed
//! `libusb0.sys` UpperFilter (e.g. from official TanchjimSoftware) via Win32 `DeviceIoControl`.
//! Devices without the filter cleanly fall back to Windows Generic Audio + AudioFlow DSP soft EQ.

use crate::drivers::{DacDriver, HidDeviceInfo, TransportKind};
use crate::model::{
    DacFilter, DacWorkMode, DriverCapabilities, ExtraControlSpec, GainMode, HardwareState, PeqBand,
};

pub const TANCHJIM_COMTRUE_VID: u16 = 0x2FC6;
pub const PID_SPACE: u16 = 0xF070;
pub const PID_LUNA: u16 = 0xF072;
pub const PID_LUNA_AT: u16 = 0xF0F0;

const CMD_SET_FILTER: u8 = 0x01;
const CMD_SET_GAIN: u8 = 0x02;
const CMD_SET_VOLUME: u8 = 0x04;
const CMD_SET_BALANCE: u8 = 0x05;
const CMD_SET_LED: u8 = 0x06;
const CMD_SET_DEPOP: u8 = 0x07;
const CMD_SET_DAC_MODE: u8 = 0x08;
const CMD_SET_DRE: u8 = 0x09;

const CMD_GET_FW_VER: u8 = 0xA0;
const CMD_GET_VOL_BAL: u8 = 0xA2;
const CMD_GET_FGLD: u8 = 0xA3;
const CMD_GET_DAC_DRE: u8 = 0xA4;

const BALANCE_MAX_STEPS: i8 = 30;
const VOLUME_MAX_LEVEL: i32 = 60;

const VOLUME_RAW_BY_LEVEL: [u8; 61] = [
    0xFF, 0xDC, 0xC8, 0xBE, 0xB6, 0xAE, 0xA6, 0x9E, 0x96, 0x90, 0x8A, 0x84, 0x7E, 0x78, 0x72, 0x6E,
    0x6C, 0x6A, 0x68, 0x66, 0x64, 0x63, 0x62, 0x61, 0x60, 0x5F, 0x5E, 0x5D, 0x5C, 0x5B, 0x5A, 0x59,
    0x58, 0x57, 0x56, 0x55, 0x54, 0x53, 0x52, 0x51, 0x50, 0x4E, 0x4C, 0x4A, 0x48, 0x46, 0x44, 0x40,
    0x3C, 0x38, 0x34, 0x30, 0x2C, 0x28, 0x24, 0x1E, 0x18, 0x12, 0x0C, 0x06, 0x00,
];

pub fn match_luna_model(vid: u16, pid: u16) -> Option<&'static str> {
    if vid != TANCHJIM_COMTRUE_VID {
        return None;
    }
    match pid {
        PID_SPACE => Some("TANCHJIM-SPACE"),
        PID_LUNA => Some("TANCHJIM-LUNA"),
        PID_LUNA_AT => Some("TANCHJIM-LUNA AT"),
        _ => None,
    }
}

pub fn build_cmd(cmd: u8, d0: u8, d1: u8) -> [u8; 7] {
    [0xC1, 0xA5, cmd, d0, d1, 0x00, 0x00]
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

pub fn encode_dac_mode(m: DacWorkMode) -> u8 {
    if m == DacWorkMode::ClassH {
        0x01
    } else {
        0x00
    }
}

pub fn decode_dac_mode(b: u8) -> DacWorkMode {
    if b == 0x01 {
        DacWorkMode::ClassH
    } else {
        DacWorkMode::ClassAB
    }
}

/// LED: `0x00` = ON, `0x02` = OFF (verified in `LUNACommand.getLedData`).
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

/// DEPOP: `0x01` = ON, `0x00` = OFF (`LUNACommand.hardwareDEPOPSwitchSettingCommand`).
pub fn encode_depop(enabled: bool) -> u8 {
    if enabled {
        0x01
    } else {
        0x00
    }
}

pub fn decode_depop(b: u8) -> bool {
    b == 0x01
}

/// DRE uses inverted logic: `0x00` = ON, `0x01` = OFF (`LUNACommand.changeDreEnable/getDreEnable`).
pub fn encode_dre(enabled: bool) -> u8 {
    if enabled {
        0x00
    } else {
        0x01
    }
}

pub fn decode_dre(b: u8) -> bool {
    b == 0x00
}

/// Encodes signed AudioFlow balance (`-30..=30`, negative = favor left / attenuate right)
/// into `(bal_l, bal_r)` attenuation bytes for `C1 A5 05 <L> <R> 00 00`.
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

/// Decodes `A1 A5 A2` balance bytes (`rx[5]` = L attenuation, `rx[6]` = R attenuation).
pub fn decode_balance(bal_l: u8, bal_r: u8) -> i8 {
    (bal_l as i16 - bal_r as i16).clamp(-BALANCE_MAX_STEPS as i16, BALANCE_MAX_STEPS as i16) as i8
}

/// Parses the `0xA2` readback payload: `rx[3]` is not the volume table byte;
/// `rx[4]` = volume register, `rx[5]` = L attenuation, `rx[6]` = R attenuation.
pub fn parse_vol_balance_reply(rx: &[u8; 7]) -> (Option<u8>, i8) {
    (
        decode_volume_raw(rx[4]),
        decode_balance(rx[5], rx[6]),
    )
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

/// Passive enumeration of `libusb0`-filtered Tanchjim LUNA/SPACE devices.
#[cfg(windows)]
pub fn enumerate_libusb0_devices() -> Vec<HidDeviceInfo> {
    win_libusb0::enumerate()
}

#[cfg(not(windows))]
pub fn enumerate_libusb0_devices() -> Vec<HidDeviceInfo> {
    Vec::new()
}

#[cfg(windows)]
pub(crate) mod win_libusb0 {
    use super::*;
    use crate::drivers::win_hid::utf16_z;
    use std::ffi::c_void;
    use std::thread;
    use std::time::Duration;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::IO::DeviceIoControl;

    // Exact libusb-win32 IOCTLs verified from shipped `libusb0.dll` disassembly (`0x180004AA8`).
    const LIBUSB_IOCTL_GET_DESCRIPTOR: u32 = 0x0022_2024;
    const LIBUSB_IOCTL_VENDOR_WRITE: u32 = 0x0022_2030;
    const LIBUSB_IOCTL_VENDOR_READ: u32 = 0x0022_2034;

    const USB_DT_DEVICE: u32 = 0x01;
    const USB_DT_STRING: u32 = 0x03;

    // Tanchjim ComTrue EP0 parameters (`DACAMPDevice` & `UsbConnectProvider`):
    // OUT: bmRequestType=0x43 (type=2 Vendor, recipient=3 Other), bRequest=0xA0, wValue=0, wIndex=0x09A0
    // IN:  bmRequestType=0xC3 (type=2 Vendor, recipient=3 Other), bRequest=0xA1, wValue=0, wIndex=0x09A0
    const REQ_TYPE_VENDOR: u32 = 2;
    const REQ_RECIP_OTHER: u32 = 3;
    const BREQUEST_WRITE: u32 = 0xA0;
    const BREQUEST_READ: u32 = 0xA1;
    const WINDEX_TANCHJIM: u32 = 0x09A0;

    /// Packed 24-byte `libusb_request` header matching `libusb0.sys` ABI.
    fn pack_u32x6(fields: [u32; 6]) -> [u8; 24] {
        let mut out = [0u8; 24];
        for (i, v) in fields.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        out
    }

    pub struct LibUsb0Handle(HANDLE);

    impl LibUsb0Handle {
        pub fn open(path: &str) -> Result<Self, String> {
            let wide = utf16_z(path);
            let h = unsafe {
                CreateFileW(
                    PCWSTR(wide.as_ptr()),
                    (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    None,
                )
            }
            .map_err(|e| format!("Failed to open libusb0 device {path}: {e}"))?;
            if h == INVALID_HANDLE_VALUE {
                return Err(format!("Invalid libusb0 handle for {path}"));
            }
            Ok(Self(h))
        }

        fn get_descriptor(
            &self,
            desc_type: u32,
            index: u32,
            lang_id: u32,
            out: &mut [u8],
        ) -> Option<usize> {
            // libusb_request.descriptor layout: [timeout, type, index, language_id, recipient, 0]
            let req = pack_u32x6([1000, desc_type, index, lang_id, 0, 0]);
            let mut returned = 0u32;
            let ok = unsafe {
                DeviceIoControl(
                    self.0,
                    LIBUSB_IOCTL_GET_DESCRIPTOR,
                    Some(req.as_ptr() as *const c_void),
                    req.len() as u32,
                    Some(out.as_mut_ptr() as *mut c_void),
                    out.len() as u32,
                    Some(&mut returned),
                    None,
                )
            };
            if ok.is_ok() && returned > 0 {
                Some(returned as usize)
            } else {
                None
            }
        }

        fn get_string(&self, idx: u8) -> Option<String> {
            if idx == 0 {
                return None;
            }
            let mut buf = [0u8; 256];
            let n = self.get_descriptor(USB_DT_STRING, idx as u32, 0x0409, &mut buf)?;
            if n < 4 || buf[1] != USB_DT_STRING as u8 {
                return None;
            }
            let byte_len = (buf[0] as usize).min(n);
            if byte_len < 2 {
                return None;
            }
            let units: Vec<u16> = buf[2..byte_len]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            let s = String::from_utf16_lossy(&units).trim().to_string();
            if s.is_empty() {
                None
            } else {
                Some(s)
            }
        }

        pub fn vendor_write_slice(&self, frame: &[u8]) -> Result<(), String> {
            // libusb_request.vendor layout: [timeout, type, recipient, request, value, index] + payload
            let hdr = pack_u32x6([
                5000,
                REQ_TYPE_VENDOR,
                REQ_RECIP_OTHER,
                BREQUEST_WRITE,
                0,
                WINDEX_TANCHJIM,
            ]);
            let total = 24 + frame.len();
            let mut stack_buf = [0u8; 64];
            let mut heap_buf;
            let in_buf: &[u8] = if total <= stack_buf.len() {
                stack_buf[..24].copy_from_slice(&hdr);
                stack_buf[24..total].copy_from_slice(frame);
                &stack_buf[..total]
            } else {
                heap_buf = Vec::with_capacity(total);
                heap_buf.extend_from_slice(&hdr);
                heap_buf.extend_from_slice(frame);
                &heap_buf
            };
            let mut returned = 0u32;
            unsafe {
                DeviceIoControl(
                    self.0,
                    LIBUSB_IOCTL_VENDOR_WRITE,
                    Some(in_buf.as_ptr() as *const c_void),
                    in_buf.len() as u32,
                    None,
                    0,
                    Some(&mut returned),
                    None,
                )
            }
            .map_err(|e| format!("libusb0 EP0 write failed: {e}"))
        }

        pub fn vendor_read_vec(&self, rx_len: usize) -> Result<Vec<u8>, String> {
            let hdr = pack_u32x6([
                2000,
                REQ_TYPE_VENDOR,
                REQ_RECIP_OTHER,
                BREQUEST_READ,
                0,
                WINDEX_TANCHJIM,
            ]);
            let mut rx = vec![0u8; rx_len];
            let mut returned = 0u32;
            unsafe {
                DeviceIoControl(
                    self.0,
                    LIBUSB_IOCTL_VENDOR_READ,
                    Some(hdr.as_ptr() as *const c_void),
                    hdr.len() as u32,
                    Some(rx.as_mut_ptr() as *mut c_void),
                    rx.len() as u32,
                    Some(&mut returned),
                    None,
                )
            }
            .map_err(|e| format!("libusb0 EP0 read failed: {e}"))?;
            rx.truncate(returned as usize);
            Ok(rx)
        }

        pub fn vendor_write(&self, frame: &[u8; 7]) -> Result<(), String> {
            self.vendor_write_slice(frame)
        }

        pub fn vendor_query(&self, frame: &[u8; 7]) -> Result<[u8; 7], String> {
            self.vendor_write(frame)?;
            // Official DACAMPDevice waits 50ms (`Sleep(0x32)`) before EP0 IN readback.
            thread::sleep(Duration::from_millis(50));
            let rx = self.vendor_read_vec(7)?;
            if rx.len() != 7 || rx[0] != 0xA1 || rx[1] != 0xA5 || rx[2] != frame[2] {
                return Err(format!(
                    "Unexpected LUNA EP0 reply for cmd 0x{:02X} ({}B): {:02X?}",
                    frame[2],
                    rx.len(),
                    &rx[..rx.len().min(7)]
                ));
            }
            let mut out = [0u8; 7];
            out.copy_from_slice(&rx);
            Ok(out)
        }
    }

    impl Drop for LibUsb0Handle {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    pub fn enumerate() -> Vec<HidDeviceInfo> {
        let mut out = Vec::new();
        // ponytail: scan first 64 libusb0 slots (<0.5ms on Windows); raise to 255 only if users run >64 filtered USB devices.
        for idx in 1..=64u32 {
            let path = format!("\\\\.\\libusb0-{idx:04}");
            let Ok(h) = LibUsb0Handle::open(&path) else {
                continue;
            };
            let mut desc = [0u8; 18];
            let Some(n) = h.get_descriptor(USB_DT_DEVICE, 0, 0, &mut desc) else {
                continue;
            };
            if n < 18 || desc[1] != USB_DT_DEVICE as u8 {
                continue;
            }
            let vid = u16::from_le_bytes([desc[8], desc[9]]);
            let pid = u16::from_le_bytes([desc[10], desc[11]]);
            let raw_product = h.get_string(desc[15]);
            let (fallback_mfr, fallback_name) = if let Some(name) = match_luna_model(vid, pid) {
                ("TANCHJIM", name)
            } else if let Some(m) = crate::drivers::shanling_agen::AGenModel::match_device(
                vid,
                pid,
                raw_product.as_deref(),
            ) {
                (m.default_manufacturer(), m.display_model())
            } else if let Some(name) =
                crate::drivers::yunji_xuanrun::match_xuanrun_model(vid, pid)
            {
                ("YUNJI", name)
            } else if crate::drivers::fiio_legacy::match_ka5(vid, pid) {
                ("FiiO", "FiiO KA5")
            } else {
                continue;
            };
            let version = u16::from_le_bytes([desc[12], desc[13]]);
            let manufacturer = h
                .get_string(desc[14])
                .or_else(|| Some(fallback_mfr.to_string()));
            let product = raw_product.or_else(|| Some(fallback_name.to_string()));
            let serial = h.get_string(desc[16]);
            out.push(HidDeviceInfo {
                path,
                transport: TransportKind::LibUsb0,
                vid,
                pid,
                version,
                manufacturer,
                product,
                serial,
                container_id: None,
                bt_service_uuid: None,
                usage_page: 0,
                usage: 0,
                input_report_len: 0,
                output_report_len: 0,
                feature_report_len: 0,
                input_report_ids: Vec::new(),
                output_report_ids: Vec::new(),
            });
        }
        out
    }

    pub fn send_cmd(path: &str, frame: [u8; 7]) -> Result<(), String> {
        let h = LibUsb0Handle::open(path)?;
        h.vendor_write(&frame)
    }

    pub fn send_raw(path: &str, payload: &[u8]) -> Result<(), String> {
        let h = LibUsb0Handle::open(path)?;
        h.vendor_write_slice(payload)
    }

    pub fn query_raw(
        path: &str,
        tx: &[u8],
        rx_len: usize,
        delay_ms: u64,
    ) -> Result<Vec<u8>, String> {
        let h = LibUsb0Handle::open(path)?;
        h.vendor_write_slice(tx)?;
        if delay_ms > 0 {
            thread::sleep(Duration::from_millis(delay_ms));
        }
        h.vendor_read_vec(rx_len)
    }
}

pub struct TanchjimLunaDriver;

impl TanchjimLunaDriver {
    pub fn new() -> Self {
        Self
    }
}

impl Default for TanchjimLunaDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl DacDriver for TanchjimLunaDriver {
    fn id(&self) -> &'static str {
        "tanchjim_luna"
    }

    fn display_name(&self) -> &'static str {
        "Tanchjim LUNA / SPACE (libusb0 EP0)"
    }

    fn transport(&self) -> TransportKind {
        TransportKind::LibUsb0
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        let model = match_luna_model(hid.vid, hid.pid)?;
        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some(format!("{model} · EP0 C1 A5")),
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
            has_dac_work_mode: true,
            dac_work_mode_labels: None,
            has_dac_balance: true,
            balance_max: Some(BALANCE_MAX_STEPS),
            has_mic_gain: false,
            has_led_switch: true,
            has_dre_switch: true,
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
        // Reuse a single libusb0 device handle across all 4 queries instead of
        // opening and closing the kernel device 4 separate times.
        let handle = win_libusb0::LibUsb0Handle::open(path)?;
        let query = |cmd: [u8; 7]| handle.vendor_query(&cmd);

        let firmware_version = query(build_cmd(CMD_GET_FW_VER, 0, 0))
            .ok()
            .map(|rx| format!("V{}", rx[3]));

        let vol_bal = query(build_cmd(CMD_GET_VOL_BAL, 0, 0))
            .ok()
            .map(|rx| parse_vol_balance_reply(&rx));
        let dac_balance = vol_bal.map(|(_, bal)| bal);
        let mut extra_values = std::collections::BTreeMap::new();
        if let Some(level) = vol_bal.and_then(|(lvl, _)| lvl) {
            extra_values.insert("hw_volume".to_string(), i32::from(level));
        }

        let fgld = query(build_cmd(CMD_GET_FGLD, 0, 0))?;
        let dac_filter = decode_filter(fgld[3]);
        let gain_mode = Some(decode_gain(fgld[4]));
        let led_enabled = Some(decode_led(fgld[5]));
        let depop_enabled = Some(decode_depop(fgld[6]));

        let (dac_work_mode, dre_enabled) = match query(build_cmd(CMD_GET_DAC_DRE, 0, 0)) {
            Ok(rx) => (Some(decode_dac_mode(rx[3])), Some(decode_dre(rx[4]))),
            Err(_) => (None, None),
        };

        Ok(HardwareState {
            firmware_version,
            peq_slot: 0,
            peq_enabled: false,
            global_gain_db: 0.0,
            bands: Vec::new(),
            gain_mode,
            dac_filter,
            dac_work_mode,
            dac_balance,
            mic_gain_db: None,
            led_enabled,
            dre_enabled,
            depop_enabled,
            extra_values,
            dual_channel_peq: false,
            bands_right: Vec::new(),
            soft_dsp_extras: Default::default(),
        })
    }

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("Tanchjim LUNA libusb0 requires Windows".to_string())
    }

    fn apply_peq_ram(
        &self,
        _path: &str,
        _slot: u8,
        _global_gain_db: f32,
        _bands: &[PeqBand],
    ) -> Result<(), String> {
        Err("Tanchjim LUNA / SPACE has no hardware PEQ".to_string())
    }

    fn commit_peq_flash(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("Tanchjim LUNA / SPACE has no hardware PEQ".to_string())
    }

    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("Tanchjim LUNA / SPACE has no hardware PEQ".to_string())
    }

    fn set_gain_mode(&self, path: &str, mode: GainMode) -> Result<(), String> {
        #[cfg(windows)]
        {
            win_libusb0::send_cmd(path, build_cmd(CMD_SET_GAIN, encode_gain(mode), 0))
        }
        #[cfg(not(windows))]
        {
            let _ = (path, mode);
            Err("Tanchjim LUNA libusb0 requires Windows".to_string())
        }
    }

    fn set_dac_filter(&self, path: &str, filter: DacFilter) -> Result<(), String> {
        #[cfg(windows)]
        {
            win_libusb0::send_cmd(path, build_cmd(CMD_SET_FILTER, encode_filter(filter), 0))
        }
        #[cfg(not(windows))]
        {
            let _ = (path, filter);
            Err("Tanchjim LUNA libusb0 requires Windows".to_string())
        }
    }

    fn set_dac_work_mode(&self, path: &str, mode: DacWorkMode) -> Result<(), String> {
        #[cfg(windows)]
        {
            win_libusb0::send_cmd(path, build_cmd(CMD_SET_DAC_MODE, encode_dac_mode(mode), 0))
        }
        #[cfg(not(windows))]
        {
            let _ = (path, mode);
            Err("Tanchjim LUNA libusb0 requires Windows".to_string())
        }
    }

    fn set_dac_balance(&self, path: &str, balance: i8) -> Result<(), String> {
        #[cfg(windows)]
        {
            let (l, r) = encode_balance(balance);
            win_libusb0::send_cmd(path, build_cmd(CMD_SET_BALANCE, l, r))
        }
        #[cfg(not(windows))]
        {
            let _ = (path, balance);
            Err("Tanchjim LUNA libusb0 requires Windows".to_string())
        }
    }

    fn set_led_enabled(&self, path: &str, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            win_libusb0::send_cmd(path, build_cmd(CMD_SET_LED, encode_led(enabled), 0))
        }
        #[cfg(not(windows))]
        {
            let _ = (path, enabled);
            Err("Tanchjim LUNA libusb0 requires Windows".to_string())
        }
    }

    fn set_dre_enabled(&self, path: &str, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            win_libusb0::send_cmd(path, build_cmd(CMD_SET_DRE, encode_dre(enabled), 0))
        }
        #[cfg(not(windows))]
        {
            let _ = (path, enabled);
            Err("Tanchjim LUNA libusb0 requires Windows".to_string())
        }
    }

    fn set_depop_enabled(&self, path: &str, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            win_libusb0::send_cmd(path, build_cmd(CMD_SET_DEPOP, encode_depop(enabled), 0))
        }
        #[cfg(not(windows))]
        {
            let _ = (path, enabled);
            Err("Tanchjim LUNA libusb0 requires Windows".to_string())
        }
    }

    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        if key != "hw_volume" {
            return Err(format!("Unsupported Tanchjim LUNA extra control: {key}"));
        }
        #[cfg(windows)]
        {
            let raw = encode_volume_level(value.clamp(0, VOLUME_MAX_LEVEL) as u8);
            win_libusb0::send_cmd(path, build_cmd(CMD_SET_VOLUME, raw, 0))
        }
        #[cfg(not(windows))]
        {
            let _ = value;
            Err("Tanchjim LUNA libusb0 requires Windows".to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luna_at_and_family_codec_matches_pc_and_apk() {
        assert_eq!(match_luna_model(0x2FC6, 0xF0F0), Some("TANCHJIM-LUNA AT"));
        assert_eq!(match_luna_model(0x2FC6, 0xF072), Some("TANCHJIM-LUNA"));
        assert_eq!(match_luna_model(0x2FC6, 0xF070), Some("TANCHJIM-SPACE"));
        assert_eq!(match_luna_model(0x2FC6, 0xF0B9), None); // iBasso Nunchaku

        // DRE inverted polarity: 0x00 = ON, 0x01 = OFF
        assert_eq!(
            build_cmd(CMD_SET_DRE, encode_dre(true), 0),
            [0xC1, 0xA5, 0x09, 0x00, 0, 0, 0]
        );
        assert_eq!(
            build_cmd(CMD_SET_DRE, encode_dre(false), 0),
            [0xC1, 0xA5, 0x09, 0x01, 0, 0, 0]
        );
        assert!(decode_dre(0x00));
        assert!(!decode_dre(0x01));

        // DEPOP normal polarity: 0x01 = ON, 0x00 = OFF
        assert_eq!(
            build_cmd(CMD_SET_DEPOP, encode_depop(true), 0),
            [0xC1, 0xA5, 0x07, 0x01, 0, 0, 0]
        );
        assert!(decode_depop(0x01));
        assert!(!decode_depop(0x00));

        // LED: 0x00 = ON, 0x02 = OFF
        assert_eq!(encode_led(true), 0x00);
        assert_eq!(encode_led(false), 0x02);
        assert!(decode_led(0x00));
        assert!(!decode_led(0x02));

        // Balance roundtrip: negative = favor left (attenuate right), positive = favor right (attenuate left)
        let (l, r) = encode_balance(-12);
        assert_eq!((l, r), (0, 12));
        assert_eq!(decode_balance(l, r), -12);
        let (l2, r2) = encode_balance(8);
        assert_eq!((l2, r2), (8, 0));
        assert_eq!(decode_balance(l2, r2), 8);

        for level in 0..=60u8 {
            assert_eq!(decode_volume_raw(encode_volume_level(level)), Some(level));
        }
        assert_eq!(encode_volume_level(0), 0xFF);
        assert_eq!(encode_volume_level(60), 0x00);
        assert_eq!(
            build_cmd(CMD_SET_VOLUME, encode_volume_level(60), 0),
            [0xC1, 0xA5, 0x04, 0x00, 0, 0, 0]
        );
        assert_eq!(decode_volume_raw(0xFE), None);
    }

    #[test]
    fn luna_vol_balance_reply_uses_rx4_volume_and_rx5_rx6_balance() {
        // Round-trip every balance step through encode -> A1 A5 A2 readback layout.
        for bal in -BALANCE_MAX_STEPS..=BALANCE_MAX_STEPS {
            let (l, r) = encode_balance(bal);
            for level in [0u8, 1, 30, 60] {
                let raw = encode_volume_level(level);
                // rx[3] deliberately holds a non-table byte; volume must come from rx[4].
                let rx = [0xA1, 0xA5, 0xA2, 0xFE, raw, l, r];
                let (vol, decoded) = parse_vol_balance_reply(&rx);
                assert_eq!(vol, Some(level), "balance {bal} level {level}");
                assert_eq!(decoded, bal, "balance {bal} level {level}");
            }
        }

        // Counterexample: valid table byte in rx[3] must NOT be treated as volume.
        let raw = encode_volume_level(42);
        let rx = [0xA1, 0xA5, 0xA2, raw, 0xFE, 0, 0];
        assert_eq!(parse_vol_balance_reply(&rx).0, None);
        // Valid volume in rx[4] with non-table rx[3] still decodes.
        let rx = [0xA1, 0xA5, 0xA2, 0xFE, raw, 12, 0];
        assert_eq!(parse_vol_balance_reply(&rx), (Some(42), 12));
        let rx = [0xA1, 0xA5, 0xA2, 0xFE, raw, 0, 12];
        assert_eq!(parse_vol_balance_reply(&rx), (Some(42), -12));
    }
}
