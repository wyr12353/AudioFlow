pub mod airoha;
pub mod fiio;
pub mod fosi;
pub mod hiby;
pub mod ibasso;
pub mod ktmicro;
pub mod moondrop;
pub mod qudelix;
pub mod rme;
pub mod serial_io;
pub mod shanling;
pub mod spp_peq;
pub mod topping;
pub mod usb_serial;
pub mod walkplay;

use std::collections::HashMap;
use std::f64::consts::TAU;
use std::sync::{Arc, Mutex};

use crate::model::{
    DacFilter, DacWorkMode, DriverCapabilities, FilterType, GainMode, HardwareState, PeqBand,
};
use crate::state::lock_unpoison;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransportKind {
    #[default]
    Hid,
    Midi,
    Serial,
    BluetoothSpp,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct HidDeviceInfo {
    pub path: String,
    pub transport: TransportKind,
    pub vid: u16,
    pub pid: u16,
    pub version: u16,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub serial: Option<String>,
    pub container_id: Option<String>,
    pub bt_service_uuid: Option<String>,
    pub usage_page: u16,
    pub usage: u16,
    pub input_report_len: u16,
    pub output_report_len: u16,
    pub feature_report_len: u16,
    pub input_report_ids: Vec<u8>,
    pub output_report_ids: Vec<u8>,
}

/// Unified hardware protocol trait for multi-brand DAC / amp drivers.
/// Adding a new brand requires implementing this trait in a module and registering it in `DriverRegistry::new()`.
pub trait DacDriver: Send + Sync {
    fn id(&self) -> &'static str;
    fn display_name(&self) -> &'static str;
    fn transport(&self) -> TransportKind {
        TransportKind::Hid
    }
    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities>;

    fn read_state(&self, path: &str, caps: &DriverCapabilities) -> Result<HardwareState, String>;
    fn apply_peq_ram(
        &self,
        path: &str,
        slot: u8,
        global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String>;
    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String>;
    fn set_peq_enabled(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String>;

    // Optional hardware register controls (override when supported by the device protocol)
    fn set_gain_mode(&self, _path: &str, _mode: GainMode) -> Result<(), String> {
        Err("Gain mode control is not supported by this device".to_string())
    }
    fn set_dac_filter(&self, _path: &str, _filter: DacFilter) -> Result<(), String> {
        Err("DAC filter control is not supported by this device".to_string())
    }
    fn set_dac_work_mode(&self, _path: &str, _mode: DacWorkMode) -> Result<(), String> {
        Err("DAC work mode control is not supported by this device".to_string())
    }
    fn set_dac_balance(&self, _path: &str, _balance: i8) -> Result<(), String> {
        Err("Channel balance control is not supported by this device".to_string())
    }
    fn set_mic_gain(&self, _path: &str, _gain_db: f32) -> Result<(), String> {
        Err("Mic gain control is not supported by this device".to_string())
    }
    fn set_led_enabled(&self, _path: &str, _enabled: bool) -> Result<(), String> {
        Err("LED indicator control is not supported by this device".to_string())
    }
}

pub struct DriverRegistry {
    drivers: Vec<Arc<dyn DacDriver>>,
    device_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl DriverRegistry {
    pub fn new() -> Self {
        // Order matters when multiple brands share a USB VID:
        // - Moondrop precedes WalkPlay (shares VID 0x3302/0x0762/0x2FC6, matched by exact product name)
        // - Topping precedes Fosi (shares VID 0x152A, matched by PID 0x8750 / model name; both exclude JDS 0x88FA)
        // - FiiO excludes WalkPlay-SchemeNo10 PID 0x0104
        // - iBasso non-PEQ (Family B/C, reportId=0) precedes WalkPlay; iBasso Family A (0x0661:0881..0884, 0x4B) runs in WalkPlay IBASSO_SCHEME
        // - Non-HID transports (MIDI, USB Serial, Bluetooth SPP) are gated by `d.transport() == hid.transport`
        Self {
            drivers: vec![
                // USB HID drivers
                Arc::new(fiio::FiioDriver::new()),
                Arc::new(moondrop::MoondropDriver::new()),
                Arc::new(ktmicro::KtMicroDriver::new()),
                Arc::new(topping::ToppingDriver::new()),
                Arc::new(fosi::FosiDriver::new()),
                Arc::new(shanling::ShanlingDriver::new()),
                Arc::new(ibasso::IbassoDriver::new()),
                Arc::new(airoha::AirohaHidDriver::new()),
                Arc::new(hiby::HibyDriver::new()),
                Arc::new(qudelix::QudelixDriver::new()),
                Arc::new(walkplay::WalkPlayDriver::new()),
                // USB-MIDI driver
                Arc::new(rme::RmeDriver::new()),
                // USB Serial drivers
                Arc::new(usb_serial::JdsLabsElementDriver::new()),
                Arc::new(usb_serial::FiioSerialDriver::new()),
                // Classic Bluetooth SPP drivers
                Arc::new(spp_peq::NothingHeadphoneDriver::new()),
                Arc::new(spp_peq::TanchjimRitaDriver::new()),
                Arc::new(spp_peq::MoondropEdgeDriver::new()),
                Arc::new(spp_peq::EarFunTuneProDriver::new()),
                Arc::new(spp_peq::EdifierSppDriver::new()),
                Arc::new(spp_peq::FiioSppDriver::new()),
            ],
            device_locks: Mutex::new(HashMap::new()),
        }
    }

    pub fn match_device(&self, hid: &HidDeviceInfo) -> Option<(Arc<dyn DacDriver>, DriverCapabilities)> {
        for d in &self.drivers {
            if d.transport() != hid.transport {
                continue;
            }
            if let Some(caps) = d.probe(hid) {
                return Some((Arc::clone(d), caps));
            }
        }
        None
    }

    pub fn by_id(&self, id: &str) -> Option<Arc<dyn DacDriver>> {
        self.drivers.iter().find(|d| d.id() == id).cloned()
    }

    /// Per-device serial lock so HID commands for one USB dongle never interleave.
    pub fn device_lock(&self, hid_path: &str) -> Arc<Mutex<()>> {
        let mut map = lock_unpoison(&self.device_locks);
        map.entry(hid_path.to_ascii_lowercase())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }
}

/// Shared RBJ Audio EQ Cookbook biquad calculator quantized into 2.30 signed fixed-point `[b0, b1, b2, -a1, -a2]`.
/// Used by WalkPlay (96 kHz), Moondrop (96 kHz), and Conexant FreeDSP (44.1/48/96/192 kHz).
pub fn compute_biquad_q30(
    freq: f64,
    gain_db: f64,
    q: f64,
    ftype: FilterType,
    sample_rate: f64,
) -> [i32; 5] {
    const SCALE: f64 = 1_073_741_824.0; // 2^30

    // Degenerate parameters must fall back to a unity passthrough, never to all-zero
    // coefficients: b0 == 0 makes the filter emit silence and would mute the device.
    // Written as `!(x > 0.0)` so NaN inputs are caught too.
    if !(freq > 0.0 && q > 0.0 && sample_rate > 0.0) {
        return [SCALE as i32, 0, 0, 0, 0];
    }

    let a_lin = 10.0_f64.powf(gain_db / 40.0);
    let w0 = (freq * TAU) / sample_rate;
    let sin_w0 = w0.sin();
    let cos_w0 = w0.cos();
    let alpha = sin_w0 / (2.0 * q);

    let (b0, b1, b2, a0, a1, a2) = match ftype {
        FilterType::LSQ => {
            let inner = ((a_lin + 1.0 / a_lin) * (1.0 / q - 1.0) + 2.0).max(0.0);
            let shelf_alpha = (sin_w0 / 2.0) * inner.sqrt();
            let two_sqrt_a_alpha = 2.0 * a_lin.sqrt() * shelf_alpha;
            (
                a_lin * ((a_lin + 1.0) - (a_lin - 1.0) * cos_w0 + two_sqrt_a_alpha),
                2.0 * a_lin * ((a_lin - 1.0) - (a_lin + 1.0) * cos_w0),
                a_lin * ((a_lin + 1.0) - (a_lin - 1.0) * cos_w0 - two_sqrt_a_alpha),
                (a_lin + 1.0) + (a_lin - 1.0) * cos_w0 + two_sqrt_a_alpha,
                -2.0 * ((a_lin - 1.0) + (a_lin + 1.0) * cos_w0),
                (a_lin + 1.0) + (a_lin - 1.0) * cos_w0 - two_sqrt_a_alpha,
            )
        }
        FilterType::HSQ => {
            let inner = ((a_lin + 1.0 / a_lin) * (1.0 / q - 1.0) + 2.0).max(0.0);
            let shelf_alpha = (sin_w0 / 2.0) * inner.sqrt();
            let two_sqrt_a_alpha = 2.0 * a_lin.sqrt() * shelf_alpha;
            (
                a_lin * ((a_lin + 1.0) + (a_lin - 1.0) * cos_w0 + two_sqrt_a_alpha),
                -2.0 * a_lin * ((a_lin - 1.0) + (a_lin + 1.0) * cos_w0),
                a_lin * ((a_lin + 1.0) + (a_lin - 1.0) * cos_w0 - two_sqrt_a_alpha),
                (a_lin + 1.0) - (a_lin - 1.0) * cos_w0 + two_sqrt_a_alpha,
                2.0 * ((a_lin - 1.0) - (a_lin + 1.0) * cos_w0),
                (a_lin + 1.0) - (a_lin - 1.0) * cos_w0 - two_sqrt_a_alpha,
            )
        }
        FilterType::LP => {
            let k = 1.0 - cos_w0;
            (k / 2.0, k, k / 2.0, 1.0 + alpha, -2.0 * cos_w0, 1.0 - alpha)
        }
        FilterType::HP => {
            let k = 1.0 + cos_w0;
            (k / 2.0, -k, k / 2.0, 1.0 + alpha, -2.0 * cos_w0, 1.0 - alpha)
        }
        FilterType::PK => (
            1.0 + alpha * a_lin,
            -2.0 * cos_w0,
            1.0 - alpha * a_lin,
            1.0 + alpha / a_lin,
            -2.0 * cos_w0,
            1.0 - alpha / a_lin,
        ),
    };

    [
        ((b0 / a0) * SCALE).round() as i32,
        ((b1 / a0) * SCALE).round() as i32,
        ((b2 / a0) * SCALE).round() as i32,
        (-((a1 / a0) * SCALE).round()) as i32,
        (-((a2 / a0) * SCALE).round()) as i32,
    ]
}

pub fn encode_biquad_q30_le(coeffs: [i32; 5]) -> [u8; 20] {
    let mut out = [0u8; 20];
    for (idx, v) in coeffs.iter().enumerate() {
        out[idx * 4..idx * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

/// Shared RBJ gain-Q compensation (`Q_realised = Q_requested / A`) used by FiiO QX13/KA17 and Fosi DS3.
pub fn compensate_q_rbj_write(q: f32, gain_db: f32, ftype: FilterType, min_q: f32, max_q: f32) -> f32 {
    if ftype != FilterType::PK || gain_db.abs() < 1e-4 {
        return q.clamp(min_q, max_q);
    }
    let a = 10.0_f32.powf(gain_db.abs() / 40.0);
    (q * a).clamp(min_q, max_q)
}

pub fn decompensate_q_rbj_read(q: f32, gain_db: f32, ftype: FilterType) -> f32 {
    if ftype != FilterType::PK || gain_db.abs() < 1e-4 {
        return q;
    }
    let a = 10.0_f32.powf(gain_db.abs() / 40.0);
    ((q / a) * 100.0).round() / 100.0
}

#[cfg(windows)]
pub fn enumerate_hid_devices() -> Vec<HidDeviceInfo> {
    win_hid::enumerate()
}

#[cfg(not(windows))]
pub fn enumerate_hid_devices() -> Vec<HidDeviceInfo> {
    Vec::new()
}

/// Enumerate all hardware control interfaces across USB HID, USB-MIDI, USB Serial, and Bluetooth SPP.
pub fn enumerate_all_control_devices() -> Vec<HidDeviceInfo> {
    let mut all = enumerate_hid_devices();
    all.extend(rme::enumerate_midi_devices());
    all.extend(serial_io::enumerate_serial_and_spp_devices());
    all
}

#[cfg(windows)]
pub mod win_hid {
    use super::{HidDeviceInfo, TransportKind};
    use std::ffi::{c_void, OsStr};
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{GUID, PCWSTR};
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
        SetupDiGetDeviceInterfaceDetailW, SetupDiGetDevicePropertyW, DIGCF_DEVICEINTERFACE,
        DIGCF_PRESENT, SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
        SP_DEVINFO_DATA,
    };
    use windows::Win32::Devices::HumanInterfaceDevice::{
        HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetFeature, HidD_GetHidGuid,
        HidD_GetManufacturerString, HidD_GetPreparsedData, HidD_GetProductString,
        HidD_GetSerialNumberString, HidD_SetFeature, HidP_GetCaps, HidP_GetValueCaps, HidP_Input,
        HidP_Output, HIDD_ATTRIBUTES, HIDP_CAPS, HIDP_STATUS_SUCCESS, HIDP_VALUE_CAPS,
        PHIDP_PREPARSED_DATA,
    };
    use windows::Win32::Devices::Properties::{DEVPKEY_Device_ContainerId, DEVPROPTYPE};
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_IO_PENDING, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OVERLAPPED,
        FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
    use windows::Win32::System::IO::{CancelIo, GetOverlappedResult, OVERLAPPED};

    pub(crate) fn format_guid(g: &GUID) -> String {
        format!(
            "{{{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}}}",
            g.data1,
            g.data2,
            g.data3,
            g.data4[0],
            g.data4[1],
            g.data4[2],
            g.data4[3],
            g.data4[4],
            g.data4[5],
            g.data4[6],
            g.data4[7],
        )
    }

    pub(crate) fn utf16_z(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    fn read_wide_z(buf: &[u16]) -> Option<String> {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        if len == 0 {
            return None;
        }
        let s = String::from_utf16_lossy(&buf[..len]).trim().to_string();
        if s.is_empty() { None } else { Some(s) }
    }

    unsafe fn collect_report_ids(
        report_type: windows::Win32::Devices::HumanInterfaceDevice::HIDP_REPORT_TYPE,
        count: u16,
        ppd: PHIDP_PREPARSED_DATA,
    ) -> Vec<u8> {
        let mut ids = Vec::new();
        if count == 0 {
            return ids;
        }
        let mut vcaps = vec![HIDP_VALUE_CAPS::default(); count as usize];
        let mut len = count;
        if HidP_GetValueCaps(report_type, vcaps.as_mut_ptr(), &mut len, ppd) == HIDP_STATUS_SUCCESS
        {
            for c in &vcaps[..len as usize] {
                if !ids.contains(&c.ReportID) {
                    ids.push(c.ReportID);
                }
            }
        }
        ids
    }

    pub fn enumerate() -> Vec<HidDeviceInfo> {
        let mut results = Vec::new();
        unsafe {
            let hid_guid = HidD_GetHidGuid();
            let dev_info = match SetupDiGetClassDevsW(
                Some(&hid_guid),
                PCWSTR::null(),
                None,
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            ) {
                Ok(h) => h,
                Err(_) => return results,
            };

            let detail_min = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
            let path_offset = std::mem::offset_of!(SP_DEVICE_INTERFACE_DETAIL_DATA_W, DevicePath);

            let mut idx = 0u32;
            loop {
                let mut if_data = SP_DEVICE_INTERFACE_DATA {
                    cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                    ..Default::default()
                };
                if SetupDiEnumDeviceInterfaces(dev_info, None, &hid_guid, idx, &mut if_data).is_err()
                {
                    break;
                }
                idx += 1;

                let mut req_size = 0u32;
                let _ = SetupDiGetDeviceInterfaceDetailW(
                    dev_info,
                    &if_data,
                    None,
                    0,
                    Some(&mut req_size),
                    None,
                );
                if (req_size as usize) < detail_min {
                    continue;
                }

                let mut detail_buf = vec![0u8; req_size as usize];
                let detail_ptr = detail_buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
                (*detail_ptr).cbSize = detail_min as u32;

                let mut dev_node = SP_DEVINFO_DATA {
                    cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
                    ..Default::default()
                };

                if SetupDiGetDeviceInterfaceDetailW(
                    dev_info,
                    &if_data,
                    Some(detail_ptr),
                    req_size,
                    None,
                    Some(&mut dev_node),
                )
                .is_err()
                {
                    continue;
                }

                let path_ptr = std::ptr::addr_of!((*detail_ptr).DevicePath) as *const u16;
                let max_u16s = (req_size as usize - path_offset) / 2;
                let path_slice = std::slice::from_raw_parts(path_ptr, max_u16s);
                let Some(path) = read_wide_z(path_slice) else {
                    continue;
                };

                let mut prop_type = DEVPROPTYPE::default();
                let mut guid_buf = [0u8; 16];
                let mut prop_req = 0u32;
                let container_id = if SetupDiGetDevicePropertyW(
                    dev_info,
                    &dev_node,
                    &DEVPKEY_Device_ContainerId,
                    &mut prop_type,
                    Some(&mut guid_buf),
                    Some(&mut prop_req),
                    0,
                )
                .is_ok()
                    && prop_req == 16
                {
                    let g = std::ptr::read_unaligned(guid_buf.as_ptr() as *const GUID);
                    Some(format_guid(&g))
                } else {
                    None
                };

                let wide_path = utf16_z(&path);
                let handle = match CreateFileW(
                    PCWSTR(wide_path.as_ptr()),
                    0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    None,
                ) {
                    Ok(h) if h != INVALID_HANDLE_VALUE => h,
                    _ => continue,
                };

                let mut attrs = HIDD_ATTRIBUTES {
                    Size: std::mem::size_of::<HIDD_ATTRIBUTES>() as u32,
                    ..Default::default()
                };
                if !HidD_GetAttributes(handle, &mut attrs).as_bool() {
                    let _ = CloseHandle(handle);
                    continue;
                }

                let mut str_buf = [0u16; 128];
                let str_bytes = (str_buf.len() * 2) as u32;
                let manufacturer = if HidD_GetManufacturerString(
                    handle,
                    str_buf.as_mut_ptr() as *mut _,
                    str_bytes,
                )
                .as_bool()
                {
                    read_wide_z(&str_buf)
                } else {
                    None
                };

                str_buf.fill(0);
                let product = if HidD_GetProductString(
                    handle,
                    str_buf.as_mut_ptr() as *mut _,
                    str_bytes,
                )
                .as_bool()
                {
                    read_wide_z(&str_buf)
                } else {
                    None
                };

                str_buf.fill(0);
                let serial = if HidD_GetSerialNumberString(
                    handle,
                    str_buf.as_mut_ptr() as *mut _,
                    str_bytes,
                )
                .as_bool()
                {
                    read_wide_z(&str_buf)
                } else {
                    None
                };

                let mut ppd = PHIDP_PREPARSED_DATA::default();
                let mut usage_page = 0u16;
                let mut usage = 0u16;
                let mut input_len = 0u16;
                let mut output_len = 0u16;
                let mut feature_len = 0u16;
                let mut in_ids = Vec::new();
                let mut out_ids = Vec::new();

                if HidD_GetPreparsedData(handle, &mut ppd).as_bool() {
                    let mut caps = HIDP_CAPS::default();
                    if HidP_GetCaps(ppd, &mut caps) == HIDP_STATUS_SUCCESS {
                        usage_page = caps.UsagePage;
                        usage = caps.Usage;
                        input_len = caps.InputReportByteLength;
                        output_len = caps.OutputReportByteLength;
                        feature_len = caps.FeatureReportByteLength;
                        in_ids = collect_report_ids(HidP_Input, caps.NumberInputValueCaps, ppd);
                        out_ids = collect_report_ids(HidP_Output, caps.NumberOutputValueCaps, ppd);
                    }
                    let _ = HidD_FreePreparsedData(ppd);
                }

                let _ = CloseHandle(handle);

                results.push(HidDeviceInfo {
                    path,
                    transport: TransportKind::Hid,
                    vid: attrs.VendorID,
                    pid: attrs.ProductID,
                    version: attrs.VersionNumber,
                    manufacturer,
                    product,
                    serial,
                    container_id,
                    bt_service_uuid: None,
                    usage_page,
                    usage,
                    input_report_len: input_len,
                    output_report_len: output_len,
                    feature_report_len: feature_len,
                    input_report_ids: in_ids,
                    output_report_ids: out_ids,
                });
            }

            let _ = SetupDiDestroyDeviceInfoList(dev_info);
        }
        results
    }

    pub struct HidChannel {
        handle: HANDLE,
        pub input_len: usize,
        pub output_len: usize,
        pub feature_len: usize,
    }

    impl HidChannel {
        pub fn open(path: &str) -> Result<Self, String> {
            let wide = utf16_z(path);
            let handle = unsafe {
                CreateFileW(
                    PCWSTR(wide.as_ptr()),
                    (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    None,
                )
            }
            .map_err(|e| format!("Failed to open HID device: {e}"))?;

            if handle == INVALID_HANDLE_VALUE {
                return Err("Invalid HID handle".to_string());
            }

            let (mut input_len, mut output_len, mut feature_len) = (64usize, 64usize, 64usize);
            unsafe {
                let mut ppd = PHIDP_PREPARSED_DATA::default();
                if HidD_GetPreparsedData(handle, &mut ppd).as_bool() {
                    let mut caps = HIDP_CAPS::default();
                    if HidP_GetCaps(ppd, &mut caps) == HIDP_STATUS_SUCCESS {
                        if caps.InputReportByteLength > 0 {
                            input_len = caps.InputReportByteLength as usize;
                        }
                        if caps.OutputReportByteLength > 0 {
                            output_len = caps.OutputReportByteLength as usize;
                        }
                        if caps.FeatureReportByteLength > 0 {
                            feature_len = caps.FeatureReportByteLength as usize;
                        }
                    }
                    let _ = HidD_FreePreparsedData(ppd);
                }
            }

            Ok(Self {
                handle,
                input_len,
                output_len,
                feature_len,
            })
        }

        /// Awaits a pending overlapped I/O request, safely draining kernel cancellation on timeout
        /// before the caller's stack `OVERLAPPED` and data buffer go out of scope.
        unsafe fn finish_overlapped(
            &self,
            io_res: windows::core::Result<()>,
            evt: HANDLE,
            ov: &mut OVERLAPPED,
            transferred: &mut u32,
            timeout_ms: u32,
            op: &str,
        ) -> Result<usize, String> {
            let result = if io_res.is_ok() {
                Ok(*transferred as usize)
            } else {
                let err = GetLastError();
                if err != ERROR_IO_PENDING {
                    Err(format!("HID {op} error: {err:?}"))
                } else if WaitForSingleObject(evt, timeout_ms) != WAIT_OBJECT_0 {
                    let _ = CancelIo(self.handle);
                    // Wait until the kernel finishes cancelling so `ov` and buffer are no longer referenced
                    let _ = GetOverlappedResult(self.handle, ov, transferred, true);
                    Err(format!("HID {op} timed out"))
                } else {
                    GetOverlappedResult(self.handle, ov, transferred, false)
                        .map(|()| *transferred as usize)
                        .map_err(|e| format!("HID {op} overlapped error: {e}"))
                }
            };
            let _ = CloseHandle(evt);
            result
        }

        pub fn write_report(&self, report: &[u8], timeout_ms: u32) -> Result<(), String> {
            unsafe {
                let evt = CreateEventW(None, true, false, PCWSTR::null())
                    .map_err(|e| format!("CreateEventW failed: {e}"))?;
                let mut ov = OVERLAPPED {
                    hEvent: evt,
                    ..Default::default()
                };
                let mut written = 0u32;
                let res = WriteFile(self.handle, Some(report), Some(&mut written), Some(&mut ov));
                self.finish_overlapped(res, evt, &mut ov, &mut written, timeout_ms, "write")
                    .map(|_| ())
            }
        }

        /// Formats `[report_id, payload...]` padded to the HID descriptor's `output_len` and sends it.
        pub fn send_output_payload(
            &self,
            report_id: u8,
            payload: &[u8],
            timeout_ms: u32,
        ) -> Result<(), String> {
            let len = self.output_len.max(payload.len() + 1);
            let mut tx = vec![0u8; len];
            tx[0] = report_id;
            let n = payload.len().min(len - 1);
            tx[1..1 + n].copy_from_slice(&payload[..n]);
            self.write_report(&tx, timeout_ms)
        }

        pub fn read_report(&self, buf: &mut [u8], timeout_ms: u32) -> Result<usize, String> {
            unsafe {
                let evt = CreateEventW(None, true, false, PCWSTR::null())
                    .map_err(|e| format!("CreateEventW failed: {e}"))?;
                let mut ov = OVERLAPPED {
                    hEvent: evt,
                    ..Default::default()
                };
                let mut read_len = 0u32;
                let res = ReadFile(self.handle, Some(buf), Some(&mut read_len), Some(&mut ov));
                self.finish_overlapped(res, evt, &mut ov, &mut read_len, timeout_ms, "read")
            }
        }

        /// Reads one input report sized to the HID descriptor's `input_len`.
        pub fn read_input_vec(&self, timeout_ms: u32) -> Result<Vec<u8>, String> {
            let mut rx = vec![0u8; self.input_len.max(64)];
            let got = self.read_report(&mut rx, timeout_ms)?;
            rx.truncate(got);
            Ok(rx)
        }

        pub fn set_feature_payload(&self, report_id: u8, payload: &[u8]) -> Result<(), String> {
            let len = self.feature_len.max(payload.len() + 1);
            let mut buf = vec![0u8; len];
            buf[0] = report_id;
            let n = payload.len().min(len - 1);
            buf[1..1 + n].copy_from_slice(&payload[..n]);
            let ok = unsafe { HidD_SetFeature(self.handle, buf.as_ptr() as *const c_void, len as u32) };
            if ok.as_bool() {
                Ok(())
            } else {
                Err(format!("HidD_SetFeature failed: {:?}", unsafe { GetLastError() }))
            }
        }

        pub fn get_feature_report(&self, report_id: u8) -> Result<Vec<u8>, String> {
            let len = self.feature_len.max(64);
            let mut buf = vec![0u8; len];
            buf[0] = report_id;
            let ok = unsafe { HidD_GetFeature(self.handle, buf.as_mut_ptr() as *mut c_void, len as u32) };
            if ok.as_bool() {
                Ok(buf)
            } else {
                Err(format!("HidD_GetFeature failed: {:?}", unsafe { GetLastError() }))
            }
        }
    }

    impl Drop for HidChannel {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(test)]
mod registry_tests {
    use super::*;

    fn mock_hid(
        vid: u16,
        pid: u16,
        product: &str,
        in_ids: &[u8],
        out_ids: &[u8],
        report_len: u16,
    ) -> HidDeviceInfo {
        HidDeviceInfo {
            path: format!(r"\\?\hid#vid_{vid:04x}&pid_{pid:04x}#{product}"),
            transport: TransportKind::Hid,
            vid,
            pid,
            version: 0x0100,
            manufacturer: None,
            product: Some(product.to_string()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0xFF00,
            usage: 0x01,
            input_report_len: report_len,
            output_report_len: report_len,
            feature_report_len: report_len,
            input_report_ids: in_ids.to_vec(),
            output_report_ids: out_ids.to_vec(),
        }
    }

    #[test]
    fn degenerate_biquad_inputs_fall_back_to_unity_not_silence() {
        // All-zero coefficients mean b0 == 0, which would mute the DAC. Must stay unity.
        let unity = [1_073_741_824, 0, 0, 0, 0];
        assert_eq!(compute_biquad_q30(0.0, 3.0, 1.0, FilterType::PK, 96_000.0), unity);
        assert_eq!(compute_biquad_q30(1000.0, 3.0, 0.0, FilterType::PK, 96_000.0), unity);
        assert_eq!(compute_biquad_q30(1000.0, 3.0, 1.0, FilterType::PK, 0.0), unity);
        assert_eq!(compute_biquad_q30(-50.0, 3.0, 1.0, FilterType::PK, 96_000.0), unity);
        // NaN must not slip through the guard and produce garbage coefficients
        assert_eq!(compute_biquad_q30(f64::NAN, 3.0, 1.0, FilterType::PK, 96_000.0), unity);
        assert_eq!(compute_biquad_q30(1000.0, 3.0, f64::NAN, FilterType::PK, 96_000.0), unity);
    }

    #[test]
    fn multi_brand_registry_routes_without_vid_collision() {
        let reg = DriverRegistry::new();

        // EPZ TP35 Pro -> WalkPlay Scheme 16 (10 bands, gain mode)
        let (d, c) = reg.match_device(&mock_hid(0x3302, 0x43E6, "TP35 Pro", &[0x4B], &[0x4B], 64)).unwrap();
        assert_eq!(d.id(), "walkplay");
        assert_eq!(c.peq_bands, 10);
        assert!(c.has_gain_mode);

        // FiiO KA17 & JA11 & BTR17 -> FiiO
        let (d, c) = reg.match_device(&mock_hid(0x2972, 0x0081, "FIIO KA17", &[1], &[1], 64)).unwrap();
        assert_eq!(d.id(), "fiio");
        assert_eq!(c.peq_bands, 10);
        let (d, c) = reg.match_device(&mock_hid(0x2972, 0x0082, "JadeAudio JA11", &[2], &[2], 64)).unwrap();
        assert_eq!(d.id(), "fiio");
        assert_eq!(c.peq_bands, 5);
        // WalkPlay-SchemeNo10 under FiiO VID 0x2972 / PID 0x0104 -> WalkPlay
        let (d, _) = reg.match_device(&mock_hid(0x2972, 0x0104, "HiFi Audio", &[0x4B], &[0x4B], 64)).unwrap();
        assert_eq!(d.id(), "walkplay");

        // Moondrop FreeDSP Pro (shares VID 0x3302) -> Moondrop HID, NOT WalkPlay
        let (d, c) = reg.match_device(&mock_hid(0x3302, 0x1234, "FreeDSP Pro", &[0x4B], &[0x4B], 64)).unwrap();
        assert_eq!(d.id(), "moondrop");
        assert_eq!(c.peq_bands, 8);
        assert!(!c.has_global_gain); // device handles pregain

        // Moondrop FreeDSP Conexant -> Moondrop Conexant DSP (9 bands)
        let (d, c) = reg.match_device(&mock_hid(0x3302, 0x1235, "FreeDSP", &[1], &[1], 64)).unwrap();
        assert_eq!(d.id(), "moondrop");
        assert_eq!(c.peq_bands, 9);
        assert!(!c.supports_ram_preview);

        // KT Micro (Chu2 DSP, Tanchjim ONE DSP, Kiwi Ears Chorus) -> KT Micro (5 bands)
        let (d, c) = reg.match_device(&mock_hid(0x31B2, 0x0011, "Chu2 DSP", &[0x4B], &[0x4B], 64)).unwrap();
        assert_eq!(d.id(), "ktmicro");
        assert_eq!(c.peq_bands, 5);
        assert!(!c.supports_ram_preview);
        let (d, _) = reg.match_device(&mock_hid(0x31B2, 0x1132, "Kiwi Ears", &[0x4B], &[0x4B], 64)).unwrap();
        assert_eq!(d.id(), "ktmicro");

        // Shared VID 0x152A: Topping DX1 II -> Topping, Fosi Audio DS3 -> Fosi
        let (d, c) = reg.match_device(&mock_hid(0x152A, 0x8750, "DX1 II", &[0], &[0], 64)).unwrap();
        assert_eq!(d.id(), "topping");
        assert_eq!(c.peq_bands, 11);
        assert!(c.has_gain_mode);
        let (d, c) = reg.match_device(&mock_hid(0x152A, 0x8751, "Fosi Audio DS3", &[1], &[1], 64)).unwrap();
        assert_eq!(d.id(), "fosi");
        assert_eq!(c.peq_bands, 8);

        // Shanling C-Gen (EH50 / P1) -> Shanling (31 bands, Q max 10)
        let (d, c) = reg.match_device(&mock_hid(0x20B1, 0x301F, "Shanling EH50", &[1], &[1], 64)).unwrap();
        assert_eq!(d.id(), "shanling");
        assert_eq!(c.peq_bands, 31);
        assert_eq!(c.peq_q_max, Some(10.0));
        let (d, _) = reg.match_device(&mock_hid(0x2E3C, 0x5745, "Shanling P1", &[1], &[1], 64)).unwrap();
        assert_eq!(d.id(), "shanling");

        // iBasso Family A (DC04 Ultra 0x0661:0x0883) -> WalkPlay IBASSO_SCHEME (10 bands, global gain)
        let (d, c) = reg.match_device(&mock_hid(0x0661, 0x0883, "DC04 Ultra", &[0x4B], &[0x4B], 64)).unwrap();
        assert_eq!(d.id(), "walkplay");
        assert_eq!(c.peq_bands, 10);
        assert!(c.has_global_gain);

        // iBasso Family B/C (DC07 Pro / Macaron) -> iBasso non-PEQ (strictly 0 PEQ bands!)
        let (d, c) = reg.match_device(&mock_hid(0x2FC6, 0xF0B7, "DC07PRO", &[0], &[0], 8)).unwrap();
        assert_eq!(d.id(), "ibasso");
        assert_eq!(c.peq_bands, 0);
        assert!(c.has_dac_filter && c.has_gain_mode);
        let (d, c) = reg.match_device(&mock_hid(0x262A, 0x1A0B, "Macaron", &[0], &[0], 16)).unwrap();
        assert_eq!(d.id(), "ibasso");
        assert_eq!(c.peq_bands, 0);

        // Audeze Maxwell (USB HID Airoha RACE, OUT=6 / IN=7, 62B) -> airoha_hid
        let (d, c) = reg.match_device(&mock_hid(0x3329, 0x4B18, "Audeze Maxwell", &[7], &[6], 62)).unwrap();
        assert_eq!(d.id(), "airoha_hid");
        assert_eq!(c.peq_bands, 10);

        // HiBy FC4 (VID 0x32BB PID 5, usagePage 0xFF32, usage 3, reportId 5, 61B) -> hiby
        let mut hiby_dev = mock_hid(0x32BB, 0x0005, "HiBy FC4", &[5], &[5], 61);
        hiby_dev.usage_page = 0xFF32;
        hiby_dev.usage = 3;
        let (d, c) = reg.match_device(&hiby_dev).unwrap();
        assert_eq!(d.id(), "hiby");
        assert_eq!(c.peq_bands, 10);

        // Qudelix 5K (VID 0x0A12 PID 0x4005, usagePage 0xFF00, TX 8 / RX 9) -> qudelix
        let mut q5k = mock_hid(0x0A12, 0x4005, "Qudelix-5K USB DAC", &[9], &[8], 64);
        q5k.usage_page = 0xFF00;
        let (d, c) = reg.match_device(&q5k).unwrap();
        assert_eq!(d.id(), "qudelix");
        assert_eq!(c.peq_bands, 10);

        // JDS Labs Element IV (0x152A:0x88FA) must NOT be claimed by Topping/Fosi on HID,
        // and MUST match jds_labs on Serial!
        assert!(reg.match_device(&mock_hid(0x152A, 0x88FA, "JDS Labs Element IV", &[0], &[0], 64)).is_none());
        let mut jds_serial = mock_hid(0x152A, 0x88FA, "JDS Labs Element IV", &[], &[], 0);
        jds_serial.transport = TransportKind::Serial;
        let (d, c) = reg.match_device(&jds_serial).unwrap();
        assert_eq!(d.id(), "jds_labs");
        assert_eq!(c.peq_bands, 10);
        assert!(c.instant_commit);

        // Generic WCH 0x1A86:0x55D3 must NOT match; FiiO Audio DSP serial MUST match
        let mut generic_wch = mock_hid(0x1A86, 0x55D3, "USB-ENHANCED-SERIAL CH343", &[], &[], 0);
        generic_wch.transport = TransportKind::Serial;
        assert!(reg.match_device(&generic_wch).is_none());
        let mut fiio_ser = mock_hid(0x1A86, 0x55D3, "FiiO Audio DSP", &[], &[], 0);
        fiio_ser.transport = TransportKind::Serial;
        let (d, c) = reg.match_device(&fiio_ser).unwrap();
        assert_eq!(d.id(), "fiio_serial");
        assert_eq!(c.peq_bands, 10);

        // RME ADI-2 DAC (USB-MIDI) -> rme (instant_commit, 7 bands)
        let mut rme_midi = mock_hid(0x2A39, 0x0071, "ADI-2 DAC (52401234)", &[], &[], 0);
        rme_midi.transport = TransportKind::Midi;
        let (d, c) = reg.match_device(&rme_midi).unwrap();
        assert_eq!(d.id(), "rme");
        assert_eq!(c.peq_bands, 7);
        assert!(c.instant_commit);

        // Bluetooth SPP devices (Rita, Moondrop Edge, EarFun write-only, Edifier write-only, FiiO EH11, Nothing private UUID)
        let make_spp = |name: &str, uuid: &str| {
            let mut h = mock_hid(0, 0, name, &[], &[], 0);
            h.transport = TransportKind::BluetoothSpp;
            h.bt_service_uuid = Some(uuid.to_string());
            h
        };
        let (d, c) = reg.match_device(&make_spp("Tanchjim Rita", serial_io::STANDARD_SPP_UUID)).unwrap();
        assert_eq!(d.id(), "tanchjim_rita");
        assert_eq!(c.peq_bands, 12);
        let (d, c) = reg.match_device(&make_spp("MOONDROP EDGE", serial_io::STANDARD_SPP_UUID)).unwrap();
        assert_eq!(d.id(), "moondrop_edge");
        assert_eq!(c.peq_bands, 5);
        let (d, c) = reg.match_device(&make_spp("EarFun Tune Pro", serial_io::STANDARD_SPP_UUID)).unwrap();
        assert_eq!(d.id(), "earfun_spp");
        assert_eq!(c.peq_bands, 10);
        assert!(c.write_only);
        let (d, c) = reg.match_device(&make_spp("EDIFIER W830NB", serial_io::STANDARD_SPP_UUID)).unwrap();
        assert_eq!(d.id(), "edifier_spp");
        assert_eq!(c.peq_bands, 4);
        assert!(c.write_only);
        let (d, c) = reg.match_device(&make_spp("FiiO EH13", serial_io::STANDARD_SPP_UUID)).unwrap();
        assert_eq!(d.id(), "fiio_spp");
        assert_eq!(c.peq_bands, 10);
        let (d, c) = reg.match_device(&make_spp("Nothing Headphone (1)", serial_io::NOTHING_SPP_UUID)).unwrap();
        assert_eq!(d.id(), "nothing_spp");
        assert_eq!(c.peq_bands, 8);
    }
}
