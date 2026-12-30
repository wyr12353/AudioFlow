//! Windows BLE GATT transport (`TransportKind::BluetoothBle`) backed by WinRT
//! (`Windows.Devices.Bluetooth.GenericAttributeProfile`) via the existing `windows` crate.
//!
//! Enumeration queries only Windows-paired BLE devices matching known audio device names
//! (zero active BLE radio scanning, zero blocking GATT connects during enumeration).

use super::{HidDeviceInfo, TransportKind};

pub const BLE_PATH_PREFIX: &str = "ble://";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BleWriteMode {
    PreferWithResponse,
    PreferWithoutResponse,
}

/// Strips the `ble://` transport prefix to yield the raw WinRT `DeviceInformation.Id`.
pub fn ble_path_to_id(path: &str) -> Option<&str> {
    path.strip_prefix(BLE_PATH_PREFIX)
        .filter(|id| !id.is_empty())
}

/// Parses a standard hyphenated 128-bit UUID (`xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`)
/// into `(data1, data2, data3, data4)` suitable for `windows::core::GUID::from_values`.
pub fn parse_ble_uuid_parts(uuid: &str) -> Result<(u32, u16, u16, [u8; 8]), String> {
    let parts: Vec<&str> = uuid.trim().split('-').collect();
    if parts.len() != 5
        || parts[0].len() != 8
        || parts[1].len() != 4
        || parts[2].len() != 4
        || parts[3].len() != 4
        || parts[4].len() != 12
    {
        return Err(format!("Invalid BLE UUID: {uuid}"));
    }
    let d1 = u32::from_str_radix(parts[0], 16).map_err(|_| format!("Invalid BLE UUID: {uuid}"))?;
    let d2 = u16::from_str_radix(parts[1], 16).map_err(|_| format!("Invalid BLE UUID: {uuid}"))?;
    let d3 = u16::from_str_radix(parts[2], 16).map_err(|_| format!("Invalid BLE UUID: {uuid}"))?;
    let d4_hi =
        u16::from_str_radix(parts[3], 16).map_err(|_| format!("Invalid BLE UUID: {uuid}"))?;
    let d4_lo =
        u64::from_str_radix(parts[4], 16).map_err(|_| format!("Invalid BLE UUID: {uuid}"))?;
    let [b0, b1] = d4_hi.to_be_bytes();
    let lo = d4_lo.to_be_bytes();
    Ok((d1, d2, d3, [b0, b1, lo[2], lo[3], lo[4], lo[5], lo[6], lo[7]]))
}

/// Fast paired-device name filter so enumeration never exposes unrelated BLE mice/keyboards.
pub fn is_known_ble_audio_name(name: &str) -> bool {
    let lc = name.trim().to_ascii_lowercase();
    if lc.is_empty() {
        return false;
    }
    lc.contains("qudelix")
        || (lc.contains("fiio") && (lc.contains("eh11") || lc.contains("eh13")))
        || lc.contains("maxwell")
        || lc.contains("audeze")
        || lc == "audio_ble"
        || lc.contains("-ble")
        || lc.contains("with ble")
        || lc.contains("walkplay")
}

/// Enumerates paired Windows BLE devices matching known BLE audio protocols.
#[cfg(windows)]
pub fn enumerate_ble_devices() -> Vec<HidDeviceInfo> {
    win_impl::enumerate_ble_devices()
}

#[cfg(not(windows))]
pub fn enumerate_ble_devices() -> Vec<HidDeviceInfo> {
    Vec::new()
}

#[cfg(windows)]
pub use win_impl::BleChannel;

#[cfg(windows)]
mod win_impl {
    use super::*;
    use std::sync::mpsc::{self, Receiver};
    use std::sync::Once;
    use std::time::{Duration, Instant};
    use windows::core::{GUID, HSTRING};
    use windows_core::RuntimeType;
    use windows_future::{AsyncStatus, IAsyncOperation};
    use windows::Devices::Bluetooth::BluetoothLEDevice;
    use windows::Devices::Bluetooth::GenericAttributeProfile::{
        GattCharacteristic, GattCharacteristicProperties,
        GattClientCharacteristicConfigurationDescriptorValue, GattCommunicationStatus,
        GattDeviceService, GattValueChangedEventArgs, GattWriteOption,
    };
    use windows::Devices::Enumeration::DeviceInformation;
    use windows::Foundation::TypedEventHandler;
    use windows::Storage::Streams::{DataReader, DataWriter};
    use windows::Win32::System::Com::CoIncrementMTAUsage;

    /// Pins the process-wide COM MTA alive for the lifetime of the process.
    /// `windows-rs` caches WinRT activation factories in process-global statics (`FactoryCache`);
    /// calling `CoInitializeEx(MTA)` + `CoUninitialize()` per call tears down the MTA when the
    /// refcount hits 0, leaving dangling factory pointers that crash with `STATUS_ACCESS_VIOLATION`
    /// on the next WinRT call. `CoIncrementMTAUsage()` keeps the implicit MTA alive safely from
    /// any thread (including STA threads) without changing the caller's apartment.
    fn ensure_winrt_mta() {
        static MTA_ONCE: Once = Once::new();
        MTA_ONCE.call_once(|| unsafe {
            let _ = CoIncrementMTAUsage();
        });
    }

    /// Upper bounds for blocking WinRT GATT operations. Without these, a disconnected
    /// or wedged BLE device can block the caller for tens of seconds inside WinRT.
    pub(super) const BLE_ENUM_TIMEOUT_MS: u64 = 3_000;
    pub(super) const BLE_OPEN_TIMEOUT_MS: u64 = 3_000;
    pub(super) const BLE_GATT_DISCOVERY_TIMEOUT_MS: u64 = 2_000;
    pub(super) const BLE_CCCD_TIMEOUT_MS: u64 = 2_000;
    pub(super) const BLE_WRITE_TIMEOUT_MS: u64 = 3_000;
    /// Polling cadence while an `IAsyncOperation` is still `Started`.
    pub(super) const BLE_ASYNC_POLL_INTERVAL_MS: u64 = 10;

    /// Awaits a WinRT `IAsyncOperation` with a hard wall-clock deadline.
    pub(super) fn await_winrt_operation<T>(
        op: &IAsyncOperation<T>,
        timeout_ms: u64,
        label: &str,
    ) -> Result<T, String>
    where
        T: RuntimeType + 'static,
    {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            let status = op
                .Status()
                .map_err(|e| format!("BLE {label} status failed: {e}"))?;
            if status == AsyncStatus::Completed {
                return op
                    .GetResults()
                    .map_err(|e| format!("BLE {label} failed: {e}"));
            }
            if status == AsyncStatus::Canceled {
                return match op.ErrorCode().ok() {
                    Some(code) => Err(format!(
                        "BLE {label} was canceled (HRESULT 0x{:08X})",
                        code.0 as u32
                    )),
                    None => Err(format!("BLE {label} was canceled")),
                };
            }
            if status == AsyncStatus::Error {
                let code = op
                    .ErrorCode()
                    .map_err(|e| format!("BLE {label} error code failed: {e}"))?;
                return Err(format!(
                    "BLE {label} failed (HRESULT 0x{:08X})",
                    code.0 as u32
                ));
            }
            let now = Instant::now();
            if now >= deadline {
                let _ = op.Cancel();
                return Err(format!("BLE {label} timed out after {timeout_ms} ms"));
            }
            let rem = deadline.saturating_duration_since(now);
            std::thread::sleep(rem.min(Duration::from_millis(BLE_ASYNC_POLL_INTERVAL_MS)));
        }
    }

    fn uuid_to_guid(uuid: &str) -> Result<GUID, String> {
        let (d1, d2, d3, d4) = parse_ble_uuid_parts(uuid)?;
        Ok(GUID::from_values(d1, d2, d3, d4))
    }

    pub fn enumerate_ble_devices() -> Vec<HidDeviceInfo> {
        ensure_winrt_mta();
        let Ok(selector) = BluetoothLEDevice::GetDeviceSelectorFromPairingState(true) else {
            return Vec::new();
        };
        let Ok(op) = DeviceInformation::FindAllAsyncAqsFilter(&selector) else {
            return Vec::new();
        };
        let Ok(collection) =
            await_winrt_operation(&op, BLE_ENUM_TIMEOUT_MS, "device enumeration")
        else {
            return Vec::new();
        };
        let Ok(count) = collection.Size() else {
            return Vec::new();
        };

        let mut out = Vec::new();
        for i in 0..count {
            let Ok(info) = collection.GetAt(i) else {
                continue;
            };
            let name = info.Name().map(|s| s.to_string()).unwrap_or_default();
            if !is_known_ble_audio_name(&name) {
                continue;
            }
            let Ok(id) = info.Id().map(|s| s.to_string()) else {
                continue;
            };
            if id.is_empty() {
                continue;
            }
            out.push(HidDeviceInfo {
                path: format!("{BLE_PATH_PREFIX}{id}"),
                transport: TransportKind::BluetoothBle,
                vid: 0,
                pid: 0,
                version: 0,
                manufacturer: None,
                product: Some(name.trim().to_string()),
                serial: None,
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

    pub struct BleChannel {
        device: BluetoothLEDevice,
        service: GattDeviceService,
        tx_char: GattCharacteristic,
        tx_props: GattCharacteristicProperties,
        rx_char: Option<GattCharacteristic>,
        /// WinRT `ValueChanged` event registration cookie (raw `i64` in windows 0.62).
        rx_token: Option<i64>,
        rx_stream: Receiver<Vec<u8>>,
        pending: std::sync::Mutex<Vec<u8>>,
    }

    impl BleChannel {
        pub fn open(
            ble_path: &str,
            service_uuid: &str,
            tx_uuid: &str,
            rx_uuid: &str,
        ) -> Result<Self, String> {
            Self::open_multi(ble_path, &[service_uuid], &[tx_uuid], &[rx_uuid], true)
        }

        pub fn open_multi(
            ble_path: &str,
            service_uuids: &[&str],
            tx_uuids: &[&str],
            rx_uuids: &[&str],
            require_rx: bool,
        ) -> Result<Self, String> {
            ensure_winrt_mta();
            let id = ble_path_to_id(ble_path)
                .ok_or_else(|| format!("Invalid BLE device path: {ble_path}"))?;
            let open_op = BluetoothLEDevice::FromIdAsync(&HSTRING::from(id))
                .map_err(|e| format!("BLE FromIdAsync failed: {e}"))?;
            let device = await_winrt_operation(&open_op, BLE_OPEN_TIMEOUT_MS, "device open")?;

            let discovery_deadline =
                Instant::now() + Duration::from_millis(BLE_GATT_DISCOVERY_TIMEOUT_MS * 2);
            let remaining_ms = || {
                discovery_deadline
                    .saturating_duration_since(Instant::now())
                    .as_millis() as u64
            };
            let mut found_service = None;
            for &svc_str in service_uuids {
                let rem = remaining_ms();
                if rem == 0 {
                    break;
                }
                let svc_guid = match uuid_to_guid(svc_str) {
                    Ok(guid) => guid,
                    Err(e) => {
                        let _ = device.Close();
                        return Err(e);
                    }
                };
                let Ok(op) = device.GetGattServicesForUuidAsync(svc_guid) else {
                    continue;
                };
                let Ok(res) = await_winrt_operation(
                    &op,
                    rem.min(BLE_GATT_DISCOVERY_TIMEOUT_MS),
                    "service discovery",
                ) else {
                    continue;
                };
                if res.Status().ok() != Some(GattCommunicationStatus::Success) {
                    continue;
                }
                if let Ok(svcs) = res.Services() {
                    if svcs.Size().unwrap_or(0) > 0 {
                        if let Ok(svc) = svcs.GetAt(0) {
                            found_service = Some(svc);
                            break;
                        }
                    }
                }
            }
            let service = found_service.ok_or_else(|| {
                let _ = device.Close();
                "BLE GATT service not found (device may be out of range or disconnected)"
                    .to_string()
            })?;

            let find_char = |uuids: &[&str]| -> Option<GattCharacteristic> {
                for &u in uuids {
                    let rem = remaining_ms();
                    if rem == 0 {
                        break;
                    }
                    let Ok(guid) = uuid_to_guid(u) else {
                        continue;
                    };
                    let Ok(op) = service.GetCharacteristicsForUuidAsync(guid) else {
                        continue;
                    };
                    let Ok(res) = await_winrt_operation(
                        &op,
                        rem.min(BLE_GATT_DISCOVERY_TIMEOUT_MS),
                        "characteristic discovery",
                    ) else {
                        continue;
                    };
                    if res.Status().ok() != Some(GattCommunicationStatus::Success) {
                        continue;
                    }
                    if let Ok(chars) = res.Characteristics() {
                        if chars.Size().unwrap_or(0) > 0 {
                            if let Ok(ch) = chars.GetAt(0) {
                                return Some(ch);
                            }
                        }
                    }
                }
                None
            };

            let Some(tx_char) = find_char(tx_uuids) else {
                let _ = service.Close();
                let _ = device.Close();
                return Err("BLE GATT TX characteristic not found".to_string());
            };

            let rx_char = find_char(rx_uuids);
            if require_rx && rx_char.is_none() {
                let _ = service.Close();
                let _ = device.Close();
                return Err("BLE GATT RX characteristic not found".to_string());
            }

            const RX_QUEUE_CAPACITY: usize = 256;
            let (sender, rx_stream) = mpsc::sync_channel::<Vec<u8>>(RX_QUEUE_CAPACITY);
            let mut rx_token = None;
            if let Some(ref rx) = rx_char {
                let handler =
                    TypedEventHandler::<GattCharacteristic, GattValueChangedEventArgs>::new(
                        move |_sender, args| {
                            if let Some(args) = args.as_ref() {
                                if let Ok(buf) = args.CharacteristicValue() {
                                    if let Ok(reader) = DataReader::FromBuffer(&buf) {
                                        if let Ok(len) = reader.UnconsumedBufferLength() {
                                            let mut bytes = vec![0u8; len as usize];
                                            if reader.ReadBytes(&mut bytes).is_ok() {
                                                let _ = sender.try_send(bytes);
                                            }
                                        }
                                    }
                                }
                            }
                            Ok(())
                        },
                    );

                let token = match rx.ValueChanged(&handler) {
                    Ok(t) => t,
                    Err(e) => {
                        let _ = service.Close();
                        let _ = device.Close();
                        return Err(format!("BLE ValueChanged subscribe failed: {e}"));
                    }
                };
                rx_token = Some(token);

                let props = rx
                    .CharacteristicProperties()
                    .unwrap_or(GattCharacteristicProperties::None);
                let cccd = if (props & GattCharacteristicProperties::Notify)
                    != GattCharacteristicProperties::None
                {
                    GattClientCharacteristicConfigurationDescriptorValue::Notify
                } else if (props & GattCharacteristicProperties::Indicate)
                    != GattCharacteristicProperties::None
                {
                    GattClientCharacteristicConfigurationDescriptorValue::Indicate
                } else {
                    GattClientCharacteristicConfigurationDescriptorValue::Notify
                };

                let cccd_res = rx
                    .WriteClientCharacteristicConfigurationDescriptorAsync(cccd)
                    .map_err(|e| format!("BLE CCCD write failed: {e}"))
                    .and_then(|op| await_winrt_operation(&op, BLE_CCCD_TIMEOUT_MS, "CCCD write"));
                match cccd_res {
                    Ok(status) if status == GattCommunicationStatus::Success || !require_rx => {}
                    Ok(status) => {
                        let _ = rx.RemoveValueChanged(token);
                        let _ = service.Close();
                        let _ = device.Close();
                        return Err(format!("BLE notification enable failed ({status:?})"));
                    }
                    Err(e) if require_rx => {
                        let _ = rx.RemoveValueChanged(token);
                        let _ = service.Close();
                        let _ = device.Close();
                        return Err(e);
                    }
                    Err(_) => {}
                }
            }

            let tx_props = tx_char
                .CharacteristicProperties()
                .unwrap_or(GattCharacteristicProperties::None);

            Ok(Self {
                device,
                service,
                tx_char,
                tx_props,
                rx_char,
                rx_token,
                rx_stream,
                pending: std::sync::Mutex::new(Vec::new()),
            })
        }

        pub fn write(&self, data: &[u8], mode: BleWriteMode) -> Result<(), String> {
            let writer =
                DataWriter::new().map_err(|e| format!("BLE DataWriter init failed: {e}"))?;
            writer
                .WriteBytes(data)
                .map_err(|e| format!("BLE WriteBytes failed: {e}"))?;
            let buf = writer
                .DetachBuffer()
                .map_err(|e| format!("BLE DetachBuffer failed: {e}"))?;

            let props = self.tx_props;
            let has_with_rsp =
                (props & GattCharacteristicProperties::Write) != GattCharacteristicProperties::None;
            let has_no_rsp = (props & GattCharacteristicProperties::WriteWithoutResponse)
                != GattCharacteristicProperties::None;

            let option = match mode {
                BleWriteMode::PreferWithResponse => {
                    if has_with_rsp || !has_no_rsp {
                        GattWriteOption::WriteWithResponse
                    } else {
                        GattWriteOption::WriteWithoutResponse
                    }
                }
                BleWriteMode::PreferWithoutResponse => {
                    if has_no_rsp {
                        GattWriteOption::WriteWithoutResponse
                    } else {
                        GattWriteOption::WriteWithResponse
                    }
                }
            };

            let write_op = self
                .tx_char
                .WriteValueWithOptionAsync(&buf, option)
                .map_err(|e| format!("BLE write failed: {e}"))?;
            let status = await_winrt_operation(&write_op, BLE_WRITE_TIMEOUT_MS, "write")
                .map_err(|e| format!("BLE write wait failed: {e}"))?;
            if status != GattCommunicationStatus::Success {
                return Err(format!("BLE write rejected ({status:?})"));
            }
            Ok(())
        }

        pub fn drain_rx(&self) {
            while self.rx_stream.try_recv().is_ok() {}
            self.pending
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clear();
        }

        pub fn read_chunk(&self, timeout_ms: u64) -> Option<Vec<u8>> {
            self.rx_stream
                .recv_timeout(Duration::from_millis(timeout_ms))
                .ok()
        }

        pub fn read_until_pred<F>(&self, timeout_ms: u64, mut pred: F) -> Result<Vec<u8>, String>
        where
            F: FnMut(&[u8]) -> bool,
        {
            let deadline = Instant::now() + Duration::from_millis(timeout_ms);
            let mut acc = Vec::new();
            while Instant::now() < deadline {
                let rem = deadline.saturating_duration_since(Instant::now());
                match self.rx_stream.recv_timeout(rem) {
                    Ok(chunk) => {
                        acc.extend_from_slice(&chunk);
                        if pred(&acc) {
                            return Ok(acc);
                        }
                    }
                    Err(_) => break,
                }
            }
            if pred(&acc) {
                Ok(acc)
            } else {
                Err(format!(
                    "BLE response timeout ({} bytes received)",
                    acc.len()
                ))
            }
        }

        /// Reads until `extract` returns `(consumed_bytes, value)`, retaining
        /// trailing BLE notification bytes for the next request.
        pub fn read_until_extract<T, F>(&self, timeout_ms: u64, mut extract: F) -> Result<T, String>
        where
            F: FnMut(&[u8]) -> Option<(usize, T)>,
        {
            let deadline = Instant::now() + Duration::from_millis(timeout_ms);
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
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    let received = self
                        .pending
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .len();
                    return Err(format!(
                        "BLE response timeout ({received} bytes received)"
                    ));
                }
                let chunk = self
                    .rx_stream
                    .recv_timeout(remaining)
                    .map_err(|_| "BLE response timeout".to_string())?;
                self.pending
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .extend_from_slice(&chunk);
            }
        }
    }

    impl Drop for BleChannel {
        fn drop(&mut self) {
            if let (Some(rx), Some(token)) = (&self.rx_char, self.rx_token) {
                let _ = rx.RemoveValueChanged(token);
            }
            let _ = self.service.Close();
            let _ = self.device.Close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_ble_uuid_parts_decodes_standard_128bit_uuids() {
        let (d1, d2, d3, d4) = parse_ble_uuid_parts("00001100-d102-11e1-9b23-00025b00a5a5").unwrap();
        assert_eq!(d1, 0x0000_1100);
        assert_eq!(d2, 0xD102);
        assert_eq!(d3, 0x11E1);
        assert_eq!(d4, [0x9B, 0x23, 0x00, 0x02, 0x5B, 0x00, 0xA5, 0xA5]);

        assert!(parse_ble_uuid_parts("not-a-uuid").is_err());
        assert_eq!(ble_path_to_id("ble://BluetoothLE#abc"), Some("BluetoothLE#abc"));
        assert_eq!(ble_path_to_id("\\\\?\\hid#foo"), None);
    }

    #[test]
    fn known_ble_audio_name_filter_keeps_verified_devices_and_ignores_peripherals() {
        assert!(is_known_ble_audio_name("Qudelix-5K"));
        assert!(is_known_ble_audio_name("FIIO EH13"));
        assert!(is_known_ble_audio_name("Audeze Maxwell"));
        assert!(is_known_ble_audio_name("Audio_BLE"));
        assert!(is_known_ble_audio_name("CB1300-BLE"));
        assert!(!is_known_ble_audio_name("MX Master 3S"));
        assert!(!is_known_ble_audio_name("Keychron K2"));
        assert!(!is_known_ble_audio_name("FIIO BTR17"));
    }

    #[cfg(windows)]
    #[test]
    fn repeated_ble_enumeration_interleaved_with_sta_audio_does_not_crash() {
        for _ in 0..3 {
            let _ = crate::audio_win::enumerate_render_endpoints();
            let _ = enumerate_ble_devices();
        }
    }
}
