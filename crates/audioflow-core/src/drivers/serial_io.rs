//! Native Win32 USB Serial & Classic Bluetooth SPP transport layer.
//!
//! - Uses `SetupDiGetClassDevsW(&GUID_DEVINTERFACE_COMPORT)` to enumerate present
//!   COM ports and cleanly separate:
//!   - **USB Serial** (`TransportKind::Serial`): `USB\VID_xxxx&PID_xxxx` hardware IDs.
//!   - **Classic Bluetooth SPP** (`TransportKind::BluetoothSpp`): `BTHENUM\{<uuid>}`
//!     service nodes, resolving the paired Bluetooth device name via
//!     `HKLM\SYSTEM\CurrentControlSet\Services\BTHPORT\Parameters\Devices\<mac>\Name`.
//! - **Never persists COM port numbers** for Bluetooth SPP: `HidDeviceInfo.path`
//!   stores a logical `btspp://<uuid>/<device_name>` URI and resolves the live
//!   `COMx` port dynamically at open time.

use super::{HidDeviceInfo, TransportKind};

pub const STANDARD_SPP_UUID: &str = "00001101-0000-1000-8000-00805f9b34fb";
pub const NOTHING_SPP_UUID: &str = "aeac4a03-dff5-498f-843a-34487cf133eb";
pub const GAIA_SPP_UUID: &str = "00001107-d102-11e1-9b23-00025b00a5a5";

/// DCB bitfield mask covering all flow control, DTR/RTS, parity, null-stripping,
/// error-char replacement, and abort-on-error bits so binary 8N1 serial framing
/// never inherits stale settings from previous COM port users.
const DCB_RESET_MASK: u32 = 0x7FFF;

/// Applies serial line settings to a DCB bitfield: clears all inherited line-control
/// flags, then enables binary mode (0x0001), DTR_CONTROL_ENABLE (0x0010), and
/// RTS_CONTROL_ENABLE (0x1000).
pub(crate) fn configure_serial_dcb_bits(bits: u32) -> u32 {
    (bits & !DCB_RESET_MASK) | 0x0001 | 0x0010 | 0x1000
}

// ── Pure Instance-ID / Hardware-ID Parsers ────────────────────────────────────

/// Extract `(vid, pid)` from a Windows USB device instance ID or hardware ID
/// (e.g. `USB\VID_152A&PID_88FA&MI_02\...` -> `(0x152A, 0x88FA)`).
pub fn parse_vid_pid(id: &str) -> Option<(u16, u16)> {
    let up = id.to_ascii_uppercase();
    let v_pos = up.find("VID_")?;
    let p_pos = up.find("PID_")?;
    let v_hex = up.get(v_pos + 4..v_pos + 8)?;
    let p_hex = up.get(p_pos + 4..p_pos + 8)?;
    let vid = u16::from_str_radix(v_hex, 16).ok()?;
    let pid = u16::from_str_radix(p_hex, 16).ok()?;
    Some((vid, pid))
}

/// Extract normalized lowercase Bluetooth SPP Service Class UUID from a `BTHENUM`
/// instance ID or hardware ID.
pub fn parse_bthenum_uuid(id: &str) -> Option<String> {
    let up = id.to_ascii_uppercase();
    if !up.contains("BTHENUM") {
        return None;
    }
    let open = id.find('{')?;
    let close = id[open + 1..].find('}')? + open + 1;
    let uuid = id[open + 1..close].trim().to_ascii_lowercase();
    if uuid.len() == 36 {
        Some(uuid)
    } else {
        None
    }
}

/// Extract the 12-hex-digit Bluetooth device MAC address from a `BTHENUM` instance ID.
/// Skips all-zero placeholder addresses (incoming server COM ports).
pub fn parse_bthenum_mac(instance_id: &str) -> Option<String> {
    let after_slash = instance_id.rsplit('\\').next()?;
    for seg in after_slash.split(&['&', '_'][..]) {
        if seg.len() == 12 && seg.bytes().all(|b| b.is_ascii_hexdigit()) {
            let lower = seg.to_ascii_lowercase();
            if lower != "000000000000" {
                return Some(lower);
            }
        }
    }
    None
}

/// Strip trailing `" (COM12)"` suffix from a Windows COM friendly name.
pub fn strip_com_suffix(friendly: &str) -> String {
    let trimmed = friendly.trim();
    if let Some(open) = trimmed.rfind("(COM") {
        if trimmed.ends_with(')') {
            return trimmed[..open].trim().to_string();
        }
    }
    trimmed.to_string()
}

/// Decode a Windows registry string value. BTHPORT stores the paired device
/// `Name` as `REG_BINARY` containing UTF-16LE, not UTF-8; decoding it as UTF-8
/// truncates ASCII names at the second byte (the high zero byte).
fn decode_utf16_reg_value(bytes: &[u8]) -> Option<String> {
    let even_len = bytes.len() & !1;
    let wide: Vec<u16> = bytes[..even_len]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|chunk| u16::from_le_bytes(*chunk))
        .take_while(|&unit| unit != 0)
        .collect();
    let text = String::from_utf16_lossy(&wide).trim().to_string();
    (!text.is_empty()).then_some(text)
}

// ── Win32 Implementation ──────────────────────────────────────────────────────

#[cfg(windows)]
mod win_impl {
    use super::*;
    use crate::drivers::win_hid::{format_guid, utf16_z};
    use std::time::{Duration, Instant};
    use windows::core::{GUID, PCWSTR};
    use windows::Win32::Devices::Communication::{
        GetCommState, PurgeComm, SetCommState, SetCommTimeouts, COMMTIMEOUTS, DCB, NOPARITY,
        ONESTOPBIT, PURGE_RXABORT, PURGE_RXCLEAR, PURGE_TXABORT, PURGE_TXCLEAR,
    };
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
        SetupDiGetDeviceInstanceIdW, SetupDiGetDevicePropertyW, SetupDiGetDeviceRegistryPropertyW,
        SetupDiOpenDevRegKey, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, DIREG_DEV, HDEVINFO,
        SETUP_DI_REGISTRY_PROPERTY, SPDRP_DEVICEDESC, SPDRP_FRIENDLYNAME, SPDRP_HARDWAREID,
        SPDRP_MFG, SP_DEVINFO_DATA,
    };
    use windows::Win32::Devices::Properties::{DEVPKEY_Device_ContainerId, DEVPROPTYPE};
    use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_NONE, OPEN_EXISTING,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
        REG_VALUE_TYPE,
    };

    const GUID_DEVINTERFACE_COMPORT: GUID =
        GUID::from_u128(0x86e0d1e0_8089_11d0_9ce4_08003e301f73);
    const DICS_FLAG_GLOBAL: u32 = 0x0000_0001;

    fn utf16z_slice_to_string(buf: &[u16]) -> String {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..len]).trim().to_string()
    }

    fn read_dev_reg_string(
        dev_info: HDEVINFO,
        dev_data: &SP_DEVINFO_DATA,
        prop: SETUP_DI_REGISTRY_PROPERTY,
    ) -> Option<String> {
        let mut buf = vec![0u8; 1024];
        let mut required = 0u32;
        let ok = unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                dev_info,
                dev_data,
                prop,
                None,
                Some(&mut buf),
                Some(&mut required),
            )
        };
        if ok.is_err() || required < 2 {
            return None;
        }
        let u16_len = (required as usize).min(buf.len()) / 2;
        let wide: Vec<u16> = buf[..u16_len * 2]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        let parts: Vec<String> = wide
            .split(|&c| c == 0)
            .filter(|s| !s.is_empty())
            .map(String::from_utf16_lossy)
            .collect();
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(";"))
        }
    }

    fn read_port_name(dev_info: HDEVINFO, dev_data: &SP_DEVINFO_DATA) -> Option<String> {
        let hkey = unsafe {
            SetupDiOpenDevRegKey(
                dev_info,
                dev_data,
                DICS_FLAG_GLOBAL,
                0,
                DIREG_DEV,
                KEY_READ.0,
            )
        }
        .ok()?;
        let val_name = utf16_z("PortName");
        let mut reg_type = REG_VALUE_TYPE(0);
        let mut buf = vec![0u8; 128];
        let mut len = buf.len() as u32;
        let res = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(val_name.as_ptr()),
                None,
                Some(&mut reg_type),
                Some(buf.as_mut_ptr()),
                Some(&mut len),
            )
        };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if res.is_err() || len < 2 {
            return None;
        }
        let wide: Vec<u16> = buf[..(len as usize).min(buf.len())]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        let port = utf16z_slice_to_string(&wide);
        if port.to_ascii_uppercase().starts_with("COM") {
            Some(port)
        } else {
            None
        }
    }

    fn lookup_bt_device_name(mac_lower: &str) -> Option<String> {
        let subkey = format!(
            "SYSTEM\\CurrentControlSet\\Services\\BTHPORT\\Parameters\\Devices\\{mac_lower}"
        );
        let wide_key = utf16_z(&subkey);
        let mut hkey = HKEY::default();
        if unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(wide_key.as_ptr()),
                Some(0),
                KEY_READ,
                &mut hkey,
            )
        }
        .is_err()
        {
            return None;
        }
        let val_name = utf16_z("Name");
        let mut reg_type = REG_VALUE_TYPE(0);
        let mut buf = vec![0u8; 256];
        let mut len = buf.len() as u32;
        let res = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(val_name.as_ptr()),
                None,
                Some(&mut reg_type),
                Some(buf.as_mut_ptr()),
                Some(&mut len),
            )
        };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if res.is_err() || len == 0 {
            return None;
        }
        let slice = &buf[..(len as usize).min(buf.len())];
        decode_utf16_reg_value(slice)
    }

    #[derive(Debug, Clone)]
    struct RawComEntry {
        port_name: String,
        instance_id: String,
        hardware_ids: String,
        friendly_name: String,
        manufacturer: Option<String>,
        container_id: Option<String>,
        bt_uuid: Option<String>,
        bt_device_name: Option<String>,
    }

    fn scan_com_ports() -> Vec<RawComEntry> {
        let Ok(dev_info) = (unsafe {
            SetupDiGetClassDevsW(
                Some(&GUID_DEVINTERFACE_COMPORT),
                PCWSTR::null(),
                None,
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            )
        }) else {
            return Vec::new();
        };

        let mut out = Vec::new();
        let mut idx = 0u32;
        loop {
            let mut dev_data = SP_DEVINFO_DATA {
                cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            if unsafe { SetupDiEnumDeviceInfo(dev_info, idx, &mut dev_data) }.is_err() {
                break;
            }
            idx += 1;

            let Some(port_name) = read_port_name(dev_info, &dev_data) else {
                continue;
            };

            let mut inst_buf = vec![0u16; 512];
            let mut req = 0u32;
            let instance_id = if unsafe {
                SetupDiGetDeviceInstanceIdW(
                    dev_info,
                    &dev_data,
                    Some(&mut inst_buf),
                    Some(&mut req),
                )
            }
            .is_ok()
            {
                utf16z_slice_to_string(&inst_buf)
            } else {
                String::new()
            };

            let hardware_ids =
                read_dev_reg_string(dev_info, &dev_data, SPDRP_HARDWAREID).unwrap_or_default();
            let friendly_name = read_dev_reg_string(dev_info, &dev_data, SPDRP_FRIENDLYNAME)
                .or_else(|| read_dev_reg_string(dev_info, &dev_data, SPDRP_DEVICEDESC))
                .unwrap_or_else(|| port_name.clone());
            let manufacturer = read_dev_reg_string(dev_info, &dev_data, SPDRP_MFG);

            let mut prop_type = DEVPROPTYPE::default();
            let mut guid_buf = [0u8; 16];
            let mut prop_req = 0u32;
            let container_id = if unsafe {
                SetupDiGetDevicePropertyW(
                    dev_info,
                    &dev_data,
                    &DEVPKEY_Device_ContainerId,
                    &mut prop_type,
                    Some(&mut guid_buf),
                    Some(&mut prop_req),
                    0,
                )
            }
            .is_ok()
                && prop_req == 16
            {
                let g = unsafe { std::ptr::read_unaligned(guid_buf.as_ptr() as *const GUID) };
                Some(format_guid(&g))
            } else {
                None
            };

            let bt_uuid =
                parse_bthenum_uuid(&instance_id).or_else(|| parse_bthenum_uuid(&hardware_ids));
            let bt_device_name = if bt_uuid.is_some() {
                parse_bthenum_mac(&instance_id).and_then(|mac| lookup_bt_device_name(&mac))
            } else {
                None
            };

            out.push(RawComEntry {
                port_name,
                instance_id,
                hardware_ids,
                friendly_name,
                manufacturer,
                container_id,
                bt_uuid,
                bt_device_name,
            });
        }

        unsafe {
            let _ = SetupDiDestroyDeviceInfoList(dev_info);
        }
        out
    }

    pub fn enumerate_serial_and_spp_devices() -> Vec<HidDeviceInfo> {
        let mut results = Vec::new();
        for entry in scan_com_ports() {
            if let Some(uuid) = entry.bt_uuid {
                let Some(bt_name) = entry.bt_device_name else {
                    continue;
                };
                // Logical URI — NEVER persist the volatile COM port number
                let logical_path = format!("btspp://{uuid}/{bt_name}");
                results.push(HidDeviceInfo {
                    path: logical_path,
                    transport: TransportKind::BluetoothSpp,
                    vid: 0,
                    pid: 0,
                    version: 0,
                    manufacturer: entry.manufacturer,
                    product: Some(bt_name),
                    serial: None,
                    container_id: entry.container_id,
                    bt_service_uuid: Some(uuid),
                    usage_page: 0,
                    usage: 0,
                    input_report_len: 0,
                    output_report_len: 0,
                    feature_report_len: 0,
                    input_report_ids: Vec::new(),
                    output_report_ids: Vec::new(),
                });
            } else if let Some((vid, pid)) =
                parse_vid_pid(&entry.instance_id).or_else(|| parse_vid_pid(&entry.hardware_ids))
            {
                let product = strip_com_suffix(&entry.friendly_name);
                results.push(HidDeviceInfo {
                    path: format!("serial://{}", entry.port_name),
                    transport: TransportKind::Serial,
                    vid,
                    pid,
                    version: 0,
                    manufacturer: entry.manufacturer,
                    product: Some(product),
                    serial: None,
                    container_id: entry.container_id,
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
        }
        results
    }

    /// Resolve a live `COMx` port name from a `serial://COMx` or `btspp://<uuid>/<name>` path.
    /// Bluetooth SPP paths ALWAYS re-query SetupAPI by `(uuid, bt_name)` dynamically.
    pub fn resolve_com_port_from_path(path: &str) -> Result<String, String> {
        if let Some(com) = path.strip_prefix("serial://") {
            if !com.is_empty() {
                return Ok(com.to_string());
            }
        }
        if let Some(rest) = path.strip_prefix("btspp://") {
            let (uuid, name) = rest
                .split_once('/')
                .ok_or_else(|| format!("Invalid btspp URI: {path}"))?;
            let target_uuid = uuid.to_ascii_lowercase();
            let target_name = name.to_ascii_lowercase();
            for entry in scan_com_ports() {
                if entry.bt_uuid.as_deref() == Some(target_uuid.as_str()) {
                    if let Some(ref bt_name) = entry.bt_device_name {
                        if bt_name.to_ascii_lowercase() == target_name {
                            return Ok(entry.port_name);
                        }
                    }
                }
            }
            return Err(format!(
                "Bluetooth SPP port not found for '{name}' (UUID {target_uuid})"
            ));
        }
        Err(format!("Unsupported serial/SPP path: {path}"))
    }

    pub struct SerialChannel {
        handle: HANDLE,
        pending: std::sync::Mutex<Vec<u8>>,
    }

    impl Drop for SerialChannel {
        fn drop(&mut self) {
            if !self.handle.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.handle);
                }
            }
        }
    }

    impl SerialChannel {
        pub fn open_path(path: &str, baud_rate: u32) -> Result<Self, String> {
            let com_port = resolve_com_port_from_path(path)?;
            Self::open_port(&com_port, baud_rate)
        }

        pub fn open_port(com_port: &str, baud_rate: u32) -> Result<Self, String> {
            let dev_path = format!("\\\\.\\{com_port}");
            let wide = utf16_z(&dev_path);
            let handle = unsafe {
                CreateFileW(
                    PCWSTR(wide.as_ptr()),
                    GENERIC_READ.0 | GENERIC_WRITE.0,
                    FILE_SHARE_NONE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    None,
                )
            }
            .map_err(|e| format!("Failed to open {com_port}: {e}"))?;

            let mut dcb = DCB {
                DCBlength: std::mem::size_of::<DCB>() as u32,
                ..Default::default()
            };
            unsafe {
                // A failed timeout setup leaves ReadFile with zero timeouts,
                // which blocks forever while holding the device lock; fail the
                // open instead of hanging the live-sync thread.
                if let Err(error) = GetCommState(handle, &mut dcb) {
                    let _ = CloseHandle(handle);
                    return Err(format!("GetCommState failed for {com_port}: {error}"));
                }
                dcb.BaudRate = baud_rate;
                dcb.ByteSize = 8;
                dcb.Parity = NOPARITY;
                dcb.StopBits = ONESTOPBIT;
                // Binary mode + DTR/RTS enabled, with all flow-control bits cleared (0x034C + 0x3030).
                dcb._bitfield = configure_serial_dcb_bits(dcb._bitfield);
                if let Err(error) = SetCommState(handle, &dcb) {
                    let _ = CloseHandle(handle);
                    return Err(format!("SetCommState failed for {com_port}: {error}"));
                }
                let timeouts = COMMTIMEOUTS {
                    ReadIntervalTimeout: 40,
                    ReadTotalTimeoutMultiplier: 0,
                    ReadTotalTimeoutConstant: 80,
                    WriteTotalTimeoutMultiplier: 0,
                    WriteTotalTimeoutConstant: 500,
                };
                if let Err(error) = SetCommTimeouts(handle, &timeouts) {
                    let _ = CloseHandle(handle);
                    return Err(format!("SetCommTimeouts failed for {com_port}: {error}"));
                }
                let _ = PurgeComm(
                    handle,
                    PURGE_RXCLEAR | PURGE_TXCLEAR | PURGE_RXABORT | PURGE_TXABORT,
                );
            }

            Ok(Self {
                handle,
                pending: std::sync::Mutex::new(Vec::new()),
            })
        }

        pub fn write_all(&self, data: &[u8]) -> Result<(), String> {
            let mut offset = 0usize;
            while offset < data.len() {
                let mut written = 0u32;
                unsafe {
                    WriteFile(self.handle, Some(&data[offset..]), Some(&mut written), None)
                }
                .map_err(|e| format!("Serial WriteFile failed: {e}"))?;
                if written == 0 {
                    return Err("Serial WriteFile wrote 0 bytes".to_string());
                }
                offset += written as usize;
            }
            Ok(())
        }

        pub fn read_chunk(&self, buf: &mut [u8]) -> Result<usize, String> {
            let mut read = 0u32;
            unsafe { ReadFile(self.handle, Some(buf), Some(&mut read), None) }
                .map_err(|e| format!("Serial ReadFile failed: {e}"))?;
            Ok(read as usize)
        }

        pub fn read_until(&self, terminator: u8, timeout_ms: u64) -> Result<Vec<u8>, String> {
            self.read_until_pred(timeout_ms, |buf| buf.contains(&terminator))
        }

        pub fn read_until_pred<F>(&self, timeout_ms: u64, mut predicate: F) -> Result<Vec<u8>, String>
        where
            F: FnMut(&[u8]) -> bool,
        {
            let deadline = Instant::now() + Duration::from_millis(timeout_ms);
            let mut out = Vec::new();
            let mut chunk = [0u8; 512];
            while Instant::now() < deadline {
                let n = self.read_chunk(&mut chunk)?;
                if n > 0 {
                    out.extend_from_slice(&chunk[..n]);
                    if predicate(&out) {
                        return Ok(out);
                    }
                }
            }
            Err(format!(
                "Serial read timed out after {timeout_ms}ms ({} bytes received)",
                out.len()
            ))
        }

        /// Reads until `extract` returns `(consumed_bytes, value)`, preserving
        /// any trailing bytes for the next request instead of discarding them.
        pub fn read_until_extract<T, F>(&self, timeout_ms: u64, mut extract: F) -> Result<T, String>
        where
            F: FnMut(&[u8]) -> Option<(usize, T)>,
        {
            let deadline = Instant::now() + Duration::from_millis(timeout_ms);
            let mut chunk = [0u8; 512];
            loop {
                {
                    let mut pending = self
                        .pending
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    if let Some((consumed, value)) = extract(&pending) {
                        let consumed = consumed.min(pending.len());
                        pending.drain(..consumed);
                        return Ok(value);
                    }
                }
                if Instant::now() >= deadline {
                    let received = self
                        .pending
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .len();
                    return Err(format!(
                        "Serial read timed out after {timeout_ms}ms ({received} bytes received)"
                    ));
                }
                let n = self.read_chunk(&mut chunk)?;
                if n > 0 {
                    self.pending
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .extend_from_slice(&chunk[..n]);
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod win_impl {
    use super::*;
    pub fn enumerate_serial_and_spp_devices() -> Vec<HidDeviceInfo> {
        Vec::new()
    }
    pub struct SerialChannel;
    impl SerialChannel {
        pub fn open_path(_path: &str, _baud_rate: u32) -> Result<Self, String> {
            Err("Serial/SPP transport is only supported on Windows".to_string())
        }
        pub fn write_all(&self, _data: &[u8]) -> Result<(), String> {
            Err("Serial/SPP transport is only supported on Windows".to_string())
        }
        pub fn read_until(&self, _terminator: u8, _timeout_ms: u64) -> Result<Vec<u8>, String> {
            Err("Serial/SPP transport is only supported on Windows".to_string())
        }
        pub fn read_until_pred<F>(&self, _timeout_ms: u64, _predicate: F) -> Result<Vec<u8>, String>
        where
            F: FnMut(&[u8]) -> bool,
        {
            Err("Serial/SPP transport is only supported on Windows".to_string())
        }

        pub fn read_until_extract<T, F>(
            &self,
            _timeout_ms: u64,
            _extract: F,
        ) -> Result<T, String>
        where
            F: FnMut(&[u8]) -> Option<(usize, T)>,
        {
            Err("Serial/SPP transport is only supported on Windows".to_string())
        }
    }
}

pub use win_impl::{enumerate_serial_and_spp_devices, SerialChannel};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_dcb_bitfield_disables_flow_control_and_keeps_binary_dtr_rts() {
        let out = configure_serial_dcb_bits(0xFFFF_FFFF);
        assert_eq!(out & 0x034C, 0, "all flow-control bits must be cleared");
        assert_eq!(out & 0x3030, 0x0010 | 0x1000, "DTR/RTS enabled");
        assert_eq!(out & 0x0001, 0x0001, "binary mode preserved");
        assert_eq!(out & 0x8000, 0x8000, "unrelated bits preserved");
        assert_eq!(configure_serial_dcb_bits(0), 0x0001 | 0x0010 | 0x1000);
    }

    #[test]
    fn parse_vid_pid_handles_standard_usb_instance_ids() {
        assert_eq!(
            parse_vid_pid(r"USB\VID_152A&PID_88FA&MI_02\6&1A2B3C4D&0&0002"),
            Some((0x152A, 0x88FA))
        );
        assert_eq!(
            parse_vid_pid(r"usb\vid_1a86&pid_55d3\5&123456"),
            Some((0x1A86, 0x55D3))
        );
        assert_eq!(
            parse_vid_pid(r"BTHENUM\{00001101-0000-1000-8000-00805f9b34fb}"),
            None
        );
    }

    #[test]
    fn parse_bthenum_uuid_and_mac_extracts_standard_and_nothing_uuids() {
        let std_id = r"BTHENUM\{00001101-0000-1000-8000-00805F9B34FB}_LOCALMFG&0002\7&1234&0&AABBCCDDEEFF_C00000000";
        assert_eq!(parse_bthenum_uuid(std_id).as_deref(), Some(STANDARD_SPP_UUID));
        assert_eq!(parse_bthenum_mac(std_id).as_deref(), Some("aabbccddeeff"));

        let nothing_id = r"BTHENUM\{AEAC4A03-DFF5-498F-843A-34487CF133EB}_VID&0002054C\8&9988&0&112233445566_C00000000";
        assert_eq!(parse_bthenum_uuid(nothing_id).as_deref(), Some(NOTHING_SPP_UUID));
        assert_eq!(parse_bthenum_mac(nothing_id).as_deref(), Some("112233445566"));

        let incoming = r"BTHENUM\{00001101-0000-1000-8000-00805F9B34FB}_LOCALMFG&0000\7&1234&0&000000000000_00000001";
        assert_eq!(parse_bthenum_mac(incoming), None);
    }

    #[test]
    fn strip_com_suffix_cleans_friendly_names() {
        assert_eq!(strip_com_suffix("JDS Labs Element IV (COM7)"), "JDS Labs Element IV");
        assert_eq!(strip_com_suffix("Plain Name"), "Plain Name");
    }

    #[test]
    fn bthport_name_decodes_utf16le_binary() {
        let bytes: Vec<u8> = "Tanchjim Rita"
            .encode_utf16()
            .flat_map(|unit| unit.to_le_bytes())
            .collect();
        assert_eq!(
            decode_utf16_reg_value(&bytes).as_deref(),
            Some("Tanchjim Rita")
        );
        assert_eq!(decode_utf16_reg_value(&[0, 0]).as_deref(), None);

        let mut odd = bytes;
        odd.push(0xFF);
        assert_eq!(
            decode_utf16_reg_value(&odd).as_deref(),
            Some("Tanchjim Rita")
        );
    }
}
