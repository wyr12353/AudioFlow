pub mod airoha;
pub mod ble_io;
pub mod ble_peq;
pub mod fiio;
pub mod fiio_legacy;
pub mod fosi;
pub mod hiby;
pub mod ibasso;
pub mod ktmicro;
pub mod minidsp;
pub mod moondrop;
pub mod qudelix;
pub mod rme;
pub mod serial_io;
pub mod shanling;
pub mod shanling_agen;
pub mod shanling_gaia;
pub mod smsl;
pub mod spp_peq;
pub mod tanchjim_luna;
pub mod topping;
pub mod usb_serial;
pub mod walkplay;
pub mod yunji_xuanrun;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use crate::model::{
    DacFilter, DacWorkMode, DriverCapabilities, FilterType, GainMode, HardwareControlsPatch,
    HardwareState, PeqBand,
};
use crate::state::lock_unpoison;

/// Shared CRC-16/MODBUS (init `0xFFFF`, reflected polynomial `0xA001`) used by
/// Topping HID and Nothing SPP framing.
pub(crate) fn crc16_modbus(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &b in data {
        crc ^= u16::from(b);
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xA001;
            } else {
                crc >>= 1;
            }
        }
    }
    crc
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransportKind {
    #[default]
    Hid,
    Midi,
    Serial,
    BluetoothSpp,
    BluetoothBle,
    LibUsb0,
}

#[derive(Debug, Clone, Default)]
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
    /// Reads low-cost live controls for background synchronization. The default
    /// falls back to the driver's full readback so every readable adapter participates.
    fn read_live_controls_snapshot(
        &self,
        path: &str,
        caps: &DriverCapabilities,
    ) -> Option<HardwareControlsPatch> {
        if caps.write_only {
            return None;
        }
        let state = self.read_state(path, caps).ok()?;
        Some(HardwareControlsPatch {
            gain_mode: state.gain_mode,
            dac_work_mode: state.dac_work_mode,
            dac_filter: state.dac_filter,
            dac_balance: state.dac_balance,
            mic_gain_db: state.mic_gain_db,
            led_enabled: state.led_enabled,
            dre_enabled: state.dre_enabled,
            depop_enabled: state.depop_enabled,
            extra_values: state.extra_values,
        })
    }

    /// Poll cadence for live control synchronization. Slower transports are
    /// intentionally throttled so background reads never monopolize the link.
    fn live_sync_interval(&self) -> std::time::Duration {
        if self.transport() == TransportKind::Hid {
            std::time::Duration::from_millis(1800)
        } else {
            std::time::Duration::from_millis(4500)
        }
    }

    /// Full state (including PEQ bands and all extras). Drivers with a cheap
    /// control-only query can keep controls fast while using a slower full scan.
    fn full_live_sync_interval(&self) -> Option<std::time::Duration> {
        Some(self.live_sync_interval())
    }
    fn apply_peq_ram(
        &self,
        path: &str,
        slot: u8,
        global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String>;
    /// Applies independent Left & Right PEQ filter banks on devices that support Dual EQ.
    /// Single-channel drivers inherit the default stereo-linked fallback.
    fn apply_dual_peq_ram(
        &self,
        path: &str,
        slot: u8,
        global_gain_db: f32,
        left_bands: &[PeqBand],
        _right_bands: &[PeqBand],
    ) -> Result<(), String> {
        self.apply_peq_ram(path, slot, global_gain_db, left_bands)
    }
    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String>;
    fn set_peq_enabled(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String>;
    fn select_peq_slot(&self, _path: &str, _slot: u8) -> Result<(), String> {
        Err("PEQ slot selection is not supported by this device".to_string())
    }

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
    fn set_dre_enabled(&self, _path: &str, _enabled: bool) -> Result<(), String> {
        Err("DRE control is not supported by this device".to_string())
    }
    fn set_depop_enabled(&self, _path: &str, _enabled: bool) -> Result<(), String> {
        Err("DEPOP control is not supported by this device".to_string())
    }
    fn set_extra_control(&self, _path: &str, key: &str, _value: i32) -> Result<(), String> {
        Err(format!(
            "Extra control '{key}' is not supported by this device"
        ))
    }
    /// Optional post-read capability refresh using metadata cached by `read_state`
    /// (must not perform extra device I/O). Called by the device refresh flow after
    /// probing/reading so dynamic capabilities such as SMSL user slots stay accurate.
    fn refresh_capabilities(&self, _path: &str, _caps: &mut DriverCapabilities) {}

    fn restore_factory_settings(&self, _path: &str) -> Result<(), String> {
        Err("Factory reset is not supported by this device".to_string())
    }
}

pub struct DriverRegistry {
    drivers: Vec<Arc<dyn DacDriver>>,
    device_locks: Mutex<HashMap<String, Weak<Mutex<()>>>>,
}

/// Returns true for standard OS input HID collections that must never be claimed as vendor DAC
/// control pipes:
/// - Generic Desktop (`0x0001`) standard input usages (mouse `0x02`, joystick `0x04`, gamepad
///   `0x05`, keyboard `0x06`, keypad `0x07`, system power `0x80`, etc.). Note: FiiO KA17 exposes
///   its 32-byte bidirectional HID control interface (`MI_04&COL01`, Report ID `0x01`) on
///   `usage_page = 0x0001, usage = 0x0000` (Undefined), so `usage == 0x0000` with an `>= 8B`
///   output/feature report is allowed through to driver probing.
/// - Pure Consumer Control (`0x000C`) media/volume keys with no >=8B vendor output/feature pipe.
///
/// Note: Many TTGK / WalkPlay / Moondrop / KT02H20 USB DACs (including EPZ TP35 Pro, Tanchjim
/// SPACE PRO, etc.) expose a SINGLE HID collection on `usage_page = 0x000C` that carries their
/// 64-byte bidirectional vendor reports (`Report ID 0x4B`) alongside inline media buttons. Those
/// collections have `output_report_len >= 8` (64 bytes) and must NOT be rejected.
pub(crate) fn is_standard_input_hid_caps(
    usage_page: u16,
    usage: u16,
    output_report_len: u16,
    feature_report_len: u16,
) -> bool {
    match usage_page {
        0x0001 => usage != 0x0000 || (output_report_len < 8 && feature_report_len < 8),
        0x000C => output_report_len < 8 && feature_report_len < 8,
        _ => false,
    }
}

pub fn is_standard_input_hid(hid: &HidDeviceInfo) -> bool {
    is_standard_input_hid_caps(
        hid.usage_page,
        hid.usage,
        hid.output_report_len,
        hid.feature_report_len,
    )
}

impl DriverRegistry {
    pub fn new() -> Self {
        // Order matters when multiple brands share a USB VID:
        // - Moondrop precedes WalkPlay (shares VID 0x3302/0x0762/0x2FC6, matched by exact product name)
        // - Topping -> SMSL -> Fosi on VID 0x152A (all exclude JDS 0x88FA; SMSL/Fosi disambiguate 152A:889B by brand/model)
        // - SMSL (20B1:0016..0018) precedes Shanling (20B1:301F/303A) on VID 0x20B1
        // - FiiO excludes WalkPlay-SchemeNo10 PID 0x0104
        // - iBasso non-PEQ (Family B/C, reportId=0) precedes WalkPlay; iBasso Family A (0x0661:0881..0886, 0x4B) runs in WalkPlay IBASSO_SCHEME
        // - Non-HID transports (MIDI, USB Serial, Bluetooth SPP) are gated by `d.transport() == hid.transport`
        Self {
            drivers: vec![
                // USB HID drivers
                Arc::new(fiio::FiioDriver::new()),
                Arc::new(fiio_legacy::FiioXmosLegacyDriver::new()),
                Arc::new(moondrop::MoondropDriver::new()),
                Arc::new(ktmicro::KtMicroDriver::new()),
                Arc::new(topping::ToppingDriver::new()),
                Arc::new(smsl::SmslDriver::new()),
                Arc::new(fosi::FosiDriver::new()),
                Arc::new(shanling::ShanlingDriver::new()),
                Arc::new(shanling::ShanlingLegacy41Driver::new()),
                Arc::new(shanling::ShanlingBGenDriver::new()),
                Arc::new(ibasso::IbassoDriver::new()),
                Arc::new(airoha::AirohaHidDriver::new()),
                Arc::new(hiby::HibyDriver::new()),
                Arc::new(qudelix::QudelixDriver::new()),
                Arc::new(minidsp::MiniDspDriver::new()),
                Arc::new(walkplay::WalkPlayDriver::new()),
                // USB-MIDI driver
                Arc::new(rme::RmeDriver::new()),
                // USB Serial drivers
                Arc::new(usb_serial::JdsLabsElementDriver::new()),
                Arc::new(usb_serial::FiioSerialDriver::new()),
                // Classic Bluetooth SPP drivers
                Arc::new(spp_peq::NothingHeadphoneDriver::new()),
                Arc::new(spp_peq::TanchjimRitaDriver::new()),
                Arc::new(spp_peq::TanchjimMinoDriver::new()),
                Arc::new(spp_peq::TanchjimEchoDriver::new()),
                Arc::new(spp_peq::MoondropEdgeDriver::new()),
                Arc::new(spp_peq::EarFunTuneProDriver::new()),
                Arc::new(spp_peq::EdifierSppDriver::new()),
                Arc::new(spp_peq::FiioSppDriver::new()),
                Arc::new(shanling_gaia::ShanlingGaiaDriver::new()),
                // Bluetooth Low Energy (BLE GATT) drivers
                Arc::new(ble_peq::QudelixBleDriver::new()),
                Arc::new(ble_peq::FiioBleDriver::new()),
                Arc::new(ble_peq::AirohaBleDriver::new()),
                Arc::new(ble_peq::WalkPlayBleDriver::new()),
                // libusb0 EP0 filter drivers (Vendor Control Transfer via bundled WHQL-signed libusb-win32)
                Arc::new(tanchjim_luna::TanchjimLunaDriver::new()),
                Arc::new(shanling_agen::ShanlingAGenDriver::new()),
                Arc::new(yunji_xuanrun::YunjiXuanRunDriver::new()),
                Arc::new(fiio_legacy::FiioKa5Driver::new()),
            ],
            device_locks: Mutex::new(HashMap::new()),
        }
    }

    pub fn match_device(
        &self,
        hid: &HidDeviceInfo,
    ) -> Option<(Arc<dyn DacDriver>, DriverCapabilities)> {
        if hid.transport == TransportKind::Hid && is_standard_input_hid(hid) {
            return None;
        }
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
        let key = hid_path.to_ascii_lowercase();
        if let Some(existing) = map.get(&key).and_then(Weak::upgrade) {
            return existing;
        }
        map.retain(|_, lock| lock.strong_count() > 0);
        let lock = Arc::new(Mutex::new(()));
        map.insert(key, Arc::downgrade(&lock));
        lock
    }
}

/// Shared RBJ Audio EQ Cookbook biquad calculator returning normalized `[b0/a0, b1/a0, b2/a0, -a1/a0, -a2/a0]`.
/// Hardware shelves use the resonant-Q parameterization (`PeqBand::q` is Q), matching
/// the UI curve and every raw-Q driver protocol. Pass `shelf_slope = true` via
/// [`compute_rbj_biquad_f64_mode`] only for dashboards whose `q` is an RBJ slope S
/// (Soft EQ / FiiO `shelf_q_comp` models).
/// Degenerate, NaN/Inf, or >= Nyquist inputs always return unity passthrough `[1, 0, 0, 0, 0]` (never silence).
pub fn compute_rbj_biquad_f64(
    freq: f64,
    gain_db: f64,
    q: f64,
    ftype: FilterType,
    sample_rate: f64,
) -> [f64; 5] {
    compute_rbj_biquad_f64_mode(freq, gain_db, q, ftype, sample_rate, false)
}

pub fn compute_rbj_biquad_f64_mode(
    freq: f64,
    gain_db: f64,
    q: f64,
    ftype: FilterType,
    sample_rate: f64,
    shelf_slope: bool,
) -> [f64; 5] {
    if !(freq.is_finite()
        && gain_db.is_finite()
        && q.is_finite()
        && sample_rate.is_finite()
        && freq > 0.0
        && sample_rate > 0.0
        && freq < sample_rate * 0.499
        && q > 0.0)
    {
        return [1.0, 0.0, 0.0, 0.0, 0.0];
    }

    let kind = match ftype {
        FilterType::PK => audioflow_dsp::FilterKind::Peaking,
        FilterType::LSQ => audioflow_dsp::FilterKind::LowShelf,
        FilterType::HSQ => audioflow_dsp::FilterKind::HighShelf,
        FilterType::LP => audioflow_dsp::FilterKind::LowPass,
        FilterType::HP => audioflow_dsp::FilterKind::HighPass,
    };
    let coeffs = if shelf_slope {
        audioflow_dsp::compute_rbj_coeffs(freq, gain_db, q, kind, sample_rate)
    } else {
        audioflow_dsp::compute_rbj_q_coeffs(freq, gain_db, q, kind, sample_rate)
    }
    .unwrap_or(audioflow_dsp::BiquadCoeffs::IDENTITY);
    [coeffs.b0, coeffs.b1, coeffs.b2, -coeffs.a1, -coeffs.a2]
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
    let c = compute_rbj_biquad_f64(freq, gain_db, q, ftype, sample_rate);
    let q30 =
        |v: f64| -> i32 { (v * SCALE).round().clamp(i32::MIN as f64, i32::MAX as f64) as i32 };
    [q30(c[0]), q30(c[1]), q30(c[2]), q30(c[3]), q30(c[4])]
}

pub fn encode_biquad_q30_le(coeffs: [i32; 5]) -> [u8; 20] {
    let mut out = [0u8; 20];
    for (idx, v) in coeffs.iter().enumerate() {
        out[idx * 4..idx * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

/// Shared RBJ gain-Q compensation (`Q_realised = Q_requested / A`) used by FiiO QX13/KA17 and Fosi DS3.
pub fn compensate_q_rbj_write(
    q: f32,
    gain_db: f32,
    ftype: FilterType,
    min_q: f32,
    max_q: f32,
) -> f32 {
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

pub fn compensate_shelf_q_write(q: f32, gain_db: f32, min_q: f32, max_q: f32) -> f32 {
    if !q.is_finite() || q <= 0.0 {
        return min_q;
    }
    if !gain_db.is_finite() || gain_db.abs() < 1e-4 {
        return q.clamp(min_q, max_q);
    }
    // Use the same stable slope clamp as the shared DSP coefficient function.
    let slope = f64::from(q).clamp(
        audioflow_dsp::MIN_SHELF_SLOPE,
        audioflow_dsp::MAX_SHELF_SLOPE,
    );
    let a = 10.0_f64.powf(f64::from(gain_db.abs()) / 40.0);
    let radicand = (a + 1.0 / a) * (1.0 / slope - 1.0) + 2.0;
    if !radicand.is_finite() || radicand <= 0.0 {
        return max_q;
    }
    (1.0 / radicand.sqrt() as f32).clamp(min_q, max_q)
}

pub fn decompensate_shelf_q_read(q_stored: f32, gain_db: f32) -> f32 {
    if !q_stored.is_finite() || q_stored <= 0.0 || !gain_db.is_finite() || gain_db.abs() < 1e-4 {
        return q_stored;
    }
    let a = 10.0_f32.powf(gain_db.abs() / 40.0);
    let denom = 1.0 + (1.0 / (q_stored * q_stored) - 2.0) / (a + 1.0 / a);
    if !denom.is_finite() || denom <= 0.0 {
        return q_stored;
    }
    (1.0 / denom).clamp(
        audioflow_dsp::MIN_SHELF_SLOPE as f32,
        audioflow_dsp::MAX_SHELF_SLOPE as f32,
    )
}

fn shelf_dir(gain_db: f32, ftype: FilterType) -> Option<f64> {
    if !gain_db.is_finite() {
        return None;
    }
    let a = 10.0_f64.powf(f64::from(gain_db.abs()) / 40.0);
    let m = a.sqrt();
    match ftype {
        FilterType::LSQ => Some(m),
        FilterType::HSQ => Some(1.0 / m),
        _ => None,
    }
}

pub fn compensate_shelf_freq_write(freq: f32, gain_db: f32, ftype: FilterType, fs: f32) -> f32 {
    if !freq.is_finite() || freq <= 0.0 || !fs.is_finite() || fs <= 0.0 {
        return freq;
    }
    let Some(dir) = shelf_dir(gain_db, ftype) else {
        return freq;
    };
    let f = f64::from(freq);
    let rate = f64::from(fs);
    let stored = if f >= rate / 2.0 {
        f / dir
    } else {
        let warped = (std::f64::consts::PI * f / rate).tan();
        (rate / std::f64::consts::PI) * (warped / dir).atan()
    };
    stored.clamp(20.0, 20000.0) as f32
}

pub fn decompensate_shelf_freq_read(freq: f32, gain_db: f32, ftype: FilterType, fs: f32) -> f32 {
    if !freq.is_finite() || freq <= 0.0 || !fs.is_finite() || fs <= 0.0 {
        return freq;
    }
    let Some(dir) = shelf_dir(gain_db, ftype) else {
        return freq;
    };
    let f = f64::from(freq);
    let rate = f64::from(fs);
    let realised = if f >= rate / 2.0 {
        f * dir
    } else {
        let warped = (std::f64::consts::PI * f / rate).tan();
        (rate / std::f64::consts::PI) * (warped * dir).atan()
    };
    realised as f32
}

pub fn enumerate_hid_devices_filtered(
    allowed_containers: Option<&std::collections::HashSet<String>>,
) -> Vec<HidDeviceInfo> {
    #[cfg(windows)]
    {
        win_hid::enumerate_filtered(allowed_containers)
    }
    #[cfg(not(windows))]
    {
        let _ = allowed_containers;
        Vec::new()
    }
}

/// Parallel control-device enumeration; when `allowed_containers` is provided from
/// active Windows audio endpoints, unrelated USB HID peripherals (mice, keyboards, RGB)
/// are skipped before calling `CreateFileW` or USB string descriptor IOCTLs.
pub fn enumerate_all_control_devices_for_containers(
    allowed_containers: Option<&std::collections::HashSet<String>>,
) -> Vec<HidDeviceInfo> {
    std::thread::scope(|scope| {
        let h_hid = scope.spawn(move || enumerate_hid_devices_filtered(allowed_containers));
        let h_ble = scope.spawn(ble_io::enumerate_ble_devices);
        let h_other = scope.spawn(|| {
            let mut v = rme::enumerate_midi_devices();
            v.extend(serial_io::enumerate_serial_and_spp_devices());
            v.extend(tanchjim_luna::enumerate_libusb0_devices());
            v
        });
        let mut all = h_hid.join().unwrap_or_default();
        all.extend(h_other.join().unwrap_or_default());
        all.extend(h_ble.join().unwrap_or_default());
        all
    })
}

#[cfg(windows)]
pub mod win_hid {
    use super::{HidDeviceInfo, TransportKind};
    use std::collections::HashMap;
    use std::ffi::{c_void, OsStr};
    use std::os::windows::ffi::OsStrExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{mpsc, Mutex, OnceLock};
    use std::time::{Duration, Instant};
    use windows::core::{GUID, PCWSTR};
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
        SetupDiGetDeviceInterfaceDetailW, SetupDiGetDevicePropertyW, DIGCF_DEVICEINTERFACE,
        DIGCF_PRESENT, SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
        SP_DEVINFO_DATA,
    };
    use windows::Win32::Devices::HumanInterfaceDevice::{
        HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetHidGuid, HidD_GetManufacturerString,
        HidD_GetPreparsedData, HidD_GetProductString, HidD_GetSerialNumberString, HidP_GetCaps,
        HidP_GetValueCaps, HidP_Input, HidP_Output, HIDD_ATTRIBUTES, HIDP_CAPS,
        HIDP_STATUS_SUCCESS, HIDP_VALUE_CAPS, PHIDP_PREPARSED_DATA,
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
    use windows::Win32::System::IO::{
        CancelIo, DeviceIoControl, GetOverlappedResult, OVERLAPPED,
    };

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
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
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

    type HidStringTriple = (Option<String>, Option<String>, Option<String>);
    type HidStringCacheKey = (u16, u16, String);
    type HidStringCacheMap = HashMap<HidStringCacheKey, HidStringCacheEntry>;

    enum HidStringCacheEntry {
        Ready(HidStringTriple),
        InFlight(u64),
        TimedOut { at: Instant, generation: u64 },
    }

    static HID_STRING_QUERY_GENERATION: AtomicU64 = AtomicU64::new(1);

    fn hid_string_query_timeout(
        cache: &mut HidStringCacheMap,
        key: &HidStringCacheKey,
        generation: u64,
    ) {
        if matches!(cache.get(key), Some(HidStringCacheEntry::InFlight(g)) if *g == generation) {
            cache.insert(
                key.clone(),
                HidStringCacheEntry::TimedOut {
                    at: Instant::now(),
                    generation,
                },
            );
        }
    }

    fn commit_hid_string_query_result(
        cache: &mut HidStringCacheMap,
        key: &HidStringCacheKey,
        generation: u64,
        result: Option<HidStringTriple>,
    ) -> HidStringTriple {
        let matches_gen = matches!(
            cache.get(key),
            Some(HidStringCacheEntry::InFlight(g)) | Some(HidStringCacheEntry::TimedOut { generation: g, .. })
                if *g == generation
        );
        let strings = match result {
            Some(triple) => triple,
            None => {
                if matches_gen {
                    cache.remove(key);
                }
                return (None, None, None);
            }
        };
        if matches_gen {
            if strings == (None, None, None) {
                cache.insert(
                    key.clone(),
                    HidStringCacheEntry::TimedOut {
                        at: Instant::now(),
                        generation,
                    },
                );
            } else {
                cache.insert(key.clone(), HidStringCacheEntry::Ready(strings.clone()));
            }
        }
        strings
    }

    const HID_STRING_QUERY_TIMEOUT: Duration = Duration::from_millis(350);
    const HID_STRING_RETRY_COOLDOWN: Duration = Duration::from_secs(60);
    const LOCAL_COMPUTER_CONTAINER_GUID: &str = "{00000000-0000-0000-ffff-ffffffffffff}";

    fn hid_string_cache() -> &'static Mutex<HidStringCacheMap> {
        static CACHE: OnceLock<Mutex<HidStringCacheMap>> = OnceLock::new();
        CACHE.get_or_init(|| Mutex::new(HashMap::new()))
    }

    fn hid_string_cache_key(
        path: &str,
        vid: u16,
        pid: u16,
        container_id: Option<&str>,
    ) -> HidStringCacheKey {
        let scope = container_id
            .filter(|cid| {
                !cid.is_empty()
                    && !cid.eq_ignore_ascii_case(LOCAL_COMPUTER_CONTAINER_GUID)
                    && !cid.eq_ignore_ascii_case(crate::libusb0_driver::NULL_CONTAINER_GUID)
            })
            .map(|cid| cid.to_ascii_lowercase())
            .unwrap_or_else(|| path.to_ascii_lowercase());
        (vid, pid, scope)
    }

    /// Queries USB Manufacturer/Product/Serial descriptors with a bounded wait.
    ///
    /// Windows `hidclass.sys` executes `IOCTL_HID_GET_*_STRING` synchronously on USB EP0 even
    /// when the handle uses `FILE_FLAG_OVERLAPPED`, so a stalled USB audio device firmware can
    /// block the calling thread for tens of seconds or indefinitely. Running the query in a
    /// single-flight cached worker guarantees enumeration never hangs and never leaks extra
    /// threads across repeated collections (`col01`/`col02`) or hotplug scans.
    fn query_hid_strings_bounded(
        path: &str,
        vid: u16,
        pid: u16,
        container_id: Option<&str>,
    ) -> HidStringTriple {
        let key = hid_string_cache_key(path, vid, pid, container_id);
        let generation = {
            let mut cache = crate::state::lock_unpoison(hid_string_cache());
            match cache.get(&key) {
                Some(HidStringCacheEntry::Ready(strings)) => return strings.clone(),
                Some(HidStringCacheEntry::InFlight(_)) => return (None, None, None),
                Some(HidStringCacheEntry::TimedOut { at, .. })
                    if at.elapsed() < HID_STRING_RETRY_COOLDOWN =>
                {
                    return (None, None, None);
                }
                _ => {}
            }
            let generation = HID_STRING_QUERY_GENERATION.fetch_add(1, Ordering::Relaxed);
            cache.insert(key.clone(), HidStringCacheEntry::InFlight(generation));
            generation
        };

        let (tx, rx) = mpsc::channel::<HidStringTriple>();
        let worker_path = path.to_string();
        let worker_key = key.clone();
        let worker_generation = generation;
        let spawn_res = std::thread::Builder::new()
            .name("hid-str-query".into())
            .spawn(move || {
                let result = unsafe {
                    let wide_path = utf16_z(&worker_path);
                    match CreateFileW(
                        PCWSTR(wide_path.as_ptr()),
                        0,
                        FILE_SHARE_READ | FILE_SHARE_WRITE,
                        None,
                        OPEN_EXISTING,
                        FILE_ATTRIBUTE_NORMAL,
                        None,
                    ) {
                        Ok(handle) if handle != INVALID_HANDLE_VALUE => {
                            let mut str_buf = [0u16; 128];
                            let str_bytes = (str_buf.len() * 2) as u32;
                            let manufacturer = if HidD_GetManufacturerString(
                                handle,
                                str_buf.as_mut_ptr() as *mut _,
                                str_bytes,
                            ) {
                                read_wide_z(&str_buf)
                            } else {
                                None
                            };

                            str_buf.fill(0);
                            let product = if HidD_GetProductString(
                                handle,
                                str_buf.as_mut_ptr() as *mut _,
                                str_bytes,
                            ) {
                                read_wide_z(&str_buf)
                            } else {
                                None
                            };

                            str_buf.fill(0);
                            let serial = if HidD_GetSerialNumberString(
                                handle,
                                str_buf.as_mut_ptr() as *mut _,
                                str_bytes,
                            ) {
                                read_wide_z(&str_buf)
                            } else {
                                None
                            };

                            let _ = CloseHandle(handle);
                            Some((manufacturer, product, serial))
                        }
                        _ => None,
                    }
                };

                let send_value = {
                    let mut cache = crate::state::lock_unpoison(hid_string_cache());
                    commit_hid_string_query_result(
                        &mut cache,
                        &worker_key,
                        worker_generation,
                        result,
                    )
                };
                let _ = tx.send(send_value);
            });

        if spawn_res.is_err() {
            let mut cache = crate::state::lock_unpoison(hid_string_cache());
            cache.remove(&key);
            return (None, None, None);
        }

        match rx.recv_timeout(HID_STRING_QUERY_TIMEOUT) {
            Ok(strings) => strings,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                {
                    let mut cache = crate::state::lock_unpoison(hid_string_cache());
                    hid_string_query_timeout(&mut cache, &key, generation);
                }
                crate::logger::record(
                    "WARN",
                    "hid",
                    &format!(
                        "HID USB string descriptor query timed out (>{}ms) for {:04x}:{:04x}; continuing without USB strings",
                        HID_STRING_QUERY_TIMEOUT.as_millis(),
                        vid,
                        pid
                    ),
                );
                (None, None, None)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let mut cache = crate::state::lock_unpoison(hid_string_cache());
                hid_string_query_timeout(&mut cache, &key, generation);
                (None, None, None)
            }
        }
    }

    pub fn enumerate_filtered(
        allowed_containers: Option<&std::collections::HashSet<String>>,
    ) -> Vec<HidDeviceInfo> {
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
                if SetupDiEnumDeviceInterfaces(dev_info, None, &hid_guid, idx, &mut if_data)
                    .is_err()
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

                let mut detail_buf = vec![0u32; (req_size as usize).div_ceil(4)];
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

                if let (Some(allowed), Some(cid)) = (allowed_containers, container_id.as_deref()) {
                    if !allowed.contains(cid) {
                        continue;
                    }
                }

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
                if !HidD_GetAttributes(handle, &mut attrs) {
                    let _ = CloseHandle(handle);
                    continue;
                }

                let mut ppd = PHIDP_PREPARSED_DATA::default();
                let mut usage_page = 0u16;
                let mut usage = 0u16;
                let mut input_len = 0u16;
                let mut output_len = 0u16;
                let mut feature_len = 0u16;
                let mut in_ids = Vec::new();
                let mut out_ids = Vec::new();

                if HidD_GetPreparsedData(handle, &mut ppd) {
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

                // Skip Generic Desktop standard inputs (keyboard/mouse) and pure input-only
                // Consumer media keys before issuing USB EP0 string descriptor queries,
                // while keeping vendor-report collections (e.g. FiiO KA17 0x0001/0x0000 33B).
                if super::is_standard_input_hid_caps(usage_page, usage, output_len, feature_len) {
                    continue;
                }

                let (manufacturer, product, serial) = query_hid_strings_bounded(
                    &path,
                    attrs.VendorID,
                    attrs.ProductID,
                    container_id.as_deref(),
                );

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

    enum OverlappedErr {
        TimedOut,
        Other(String),
    }

    /// Default upper bound for HID feature-report IOCTLs so a wedged device firmware
    /// cannot hold the per-device lock indefinitely.
    const HID_FEATURE_TIMEOUT_MS: u32 = 600;

    // CTL_CODE(DeviceType, Function, Method, Access) from winioctl.h.
    // `hidclass.h` defines:
    //   HID_IN_CTL_CODE(id)  = CTL_CODE(FILE_DEVICE_KEYBOARD, id, METHOD_IN_DIRECT, FILE_ANY_ACCESS)
    //   HID_OUT_CTL_CODE(id) = CTL_CODE(FILE_DEVICE_KEYBOARD, id, METHOD_OUT_DIRECT, FILE_ANY_ACCESS)
    //   IOCTL_HID_SET_FEATURE = HID_IN_CTL_CODE(100)
    //   IOCTL_HID_GET_FEATURE = HID_OUT_CTL_CODE(100)
    const FILE_DEVICE_KEYBOARD: u32 = 0x0000_000B;
    const METHOD_IN_DIRECT: u32 = 1;
    const METHOD_OUT_DIRECT: u32 = 2;
    const FILE_ANY_ACCESS: u32 = 0;

    const fn ctl_code(device_type: u32, function: u32, method: u32, access: u32) -> u32 {
        (device_type << 16) | (access << 14) | (function << 2) | method
    }

    const IOCTL_HID_SET_FEATURE: u32 =
        ctl_code(FILE_DEVICE_KEYBOARD, 100, METHOD_IN_DIRECT, FILE_ANY_ACCESS);
    const IOCTL_HID_GET_FEATURE: u32 = ctl_code(
        FILE_DEVICE_KEYBOARD,
        100,
        METHOD_OUT_DIRECT,
        FILE_ANY_ACCESS,
    );

    fn validate_hid_write_len(written: usize, expected: usize) -> Result<(), String> {
        if written == expected {
            Ok(())
        } else {
            Err(format!(
                "HID write incomplete: wrote {written} of {expected} bytes"
            ))
        }
    }

    /// Validates the byte count reported for `IOCTL_HID_GET_FEATURE`.
    ///
    /// HID stacks are inconsistent about `IoStatus.Information` for this
    /// `METHOD_OUT_DIRECT` IOCTL: some leave it at 0, multi-report-ID descriptors
    /// report the specific report ID's length (<= max `FeatureReportByteLength`),
    /// and some report `expected - 1` (excluding the report ID). Only counts
    /// exceeding the buffer are rejected.
    fn validate_hid_feature_get_len(got: usize, expected: usize) -> Result<(), String> {
        if got == 0 || (2..=expected).contains(&got) || (expected <= 1 && got == expected) {
            Ok(())
        } else {
            Err(format!(
                "HID feature get invalid length: got {got} of {expected} bytes"
            ))
        }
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
                if HidD_GetPreparsedData(handle, &mut ppd) {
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
            event: HANDLE,
            io_res: windows::core::Result<()>,
            ov: &mut OVERLAPPED,
            transferred: &mut u32,
            timeout_ms: u32,
            op: &str,
        ) -> Result<usize, OverlappedErr> {
            if io_res.is_ok() {
                // On synchronous completion of a `FILE_FLAG_OVERLAPPED` handle, Windows may
                // leave `lpNumberOfBytesTransferred` at 0 and record the actual count in
                // `OVERLAPPED.InternalHigh`; query `GetOverlappedResult` to recover it.
                if *transferred == 0 {
                    let _ = GetOverlappedResult(self.handle, ov, transferred, false);
                }
                Ok(*transferred as usize)
            } else {
                let err = GetLastError();
                if err != ERROR_IO_PENDING {
                    Err(OverlappedErr::Other(format!("HID {op} error: {err:?}")))
                } else if WaitForSingleObject(event, timeout_ms) != WAIT_OBJECT_0 {
                    let _ = CancelIo(self.handle);
                    // Wait until the kernel finishes cancelling so `ov` and buffer are no longer referenced
                    let _ = GetOverlappedResult(self.handle, ov, transferred, true);
                    Err(OverlappedErr::TimedOut)
                } else {
                    GetOverlappedResult(self.handle, ov, transferred, false)
                        .map(|()| *transferred as usize)
                        .map_err(|e| {
                            OverlappedErr::Other(format!("HID {op} overlapped error: {e}"))
                        })
                }
            }
        }

        /// Executes an overlapped Win32 I/O call with a dedicated per-operation event
        /// and guaranteed `CancelIo` drain on timeout.
        unsafe fn run_overlapped<F>(
            &self,
            timeout_ms: u32,
            op: &str,
            issue_io: F,
        ) -> Result<usize, OverlappedErr>
        where
            F: FnOnce(&mut u32, &mut OVERLAPPED) -> windows::core::Result<()>,
        {
            let event = match CreateEventW(None, true, false, PCWSTR::null()) {
                Ok(event) => event,
                Err(e) => {
                    return Err(OverlappedErr::Other(format!("CreateEventW failed: {e}")))
                }
            };
            let mut ov = OVERLAPPED {
                hEvent: event,
                ..Default::default()
            };
            let mut transferred = 0u32;
            let res = issue_io(&mut transferred, &mut ov);
            let result =
                self.finish_overlapped(event, res, &mut ov, &mut transferred, timeout_ms, op);
            let _ = CloseHandle(event);
            result
        }

        /// Runs a HID IOCTL on the overlapped handle with a bounded wait.
        unsafe fn device_io_control_overlapped(
            &self,
            ioctl: u32,
            input: Option<&[u8]>,
            mut output: Option<&mut [u8]>,
            timeout_ms: u32,
            op: &str,
        ) -> Result<usize, OverlappedErr> {
            let (out_ptr, out_len) = match output.as_mut() {
                Some(buf) => (Some(buf.as_mut_ptr() as *mut c_void), buf.len() as u32),
                None => (None, 0),
            };
            self.run_overlapped(timeout_ms, op, |transferred, ov| {
                DeviceIoControl(
                    self.handle,
                    ioctl,
                    input.map(|b| b.as_ptr() as *const c_void),
                    input.map_or(0, |b| b.len() as u32),
                    out_ptr,
                    out_len,
                    Some(transferred),
                    Some(ov),
                )
            })
        }

        pub fn write_report(&self, report: &[u8], timeout_ms: u32) -> Result<(), String> {
            let result = unsafe {
                self.run_overlapped(timeout_ms, "write", |written, ov| {
                    WriteFile(self.handle, Some(report), Some(written), Some(ov))
                })
            };
            match result {
                Ok(written) => validate_hid_write_len(written, report.len()),
                Err(OverlappedErr::TimedOut) => Err("HID write timed out".to_string()),
                Err(OverlappedErr::Other(msg)) => Err(msg),
            }
        }

        /// Formats `[report_id, payload...]` padded to the HID descriptor's `output_len` and sends it.
        /// Uses a stack buffer fast path for standard <=65-byte HID reports to avoid heap allocations.
        pub fn send_output_payload(
            &self,
            report_id: u8,
            payload: &[u8],
            timeout_ms: u32,
        ) -> Result<(), String> {
            let len = self.output_len.max(payload.len() + 1);
            if len <= 65 {
                let mut tx = [0u8; 65];
                tx[0] = report_id;
                let n = payload.len().min(len - 1);
                tx[1..1 + n].copy_from_slice(&payload[..n]);
                self.write_report(&tx[..len], timeout_ms)
            } else {
                let mut tx = vec![0u8; len];
                tx[0] = report_id;
                let n = payload.len().min(len - 1);
                tx[1..1 + n].copy_from_slice(&payload[..n]);
                self.write_report(&tx, timeout_ms)
            }
        }

        fn read_report_inner(
            &self,
            buf: &mut [u8],
            timeout_ms: u32,
        ) -> Result<usize, OverlappedErr> {
            unsafe {
                self.run_overlapped(timeout_ms, "read", |read_len, ov| {
                    ReadFile(self.handle, Some(buf), Some(read_len), Some(ov))
                })
            }
        }

        pub fn read_report(&self, buf: &mut [u8], timeout_ms: u32) -> Result<usize, String> {
            match self.read_report_inner(buf, timeout_ms) {
                Ok(n) => Ok(n),
                Err(OverlappedErr::TimedOut) => Err("HID read timed out".to_string()),
                Err(OverlappedErr::Other(msg)) => Err(msg),
            }
        }

        /// Reads one input report sized to the HID descriptor's `input_len`.
        pub fn read_input_vec(&self, timeout_ms: u32) -> Result<Vec<u8>, String> {
            let mut rx = vec![0u8; self.input_len.max(64)];
            let got = self.read_report(&mut rx, timeout_ms)?;
            rx.truncate(got);
            Ok(rx)
        }

        /// Like `read_report`, but a normal no-data timeout is `Ok(None)` so
        /// query loops keep polling until their own deadline instead of
        /// failing on the first silent interval.
        pub fn read_report_until(
            &self,
            buf: &mut [u8],
            timeout_ms: u32,
        ) -> Result<Option<usize>, String> {
            match self.read_report_inner(buf, timeout_ms) {
                Ok(got) => Ok(Some(got)),
                Err(OverlappedErr::TimedOut) => Ok(None),
                Err(OverlappedErr::Other(error)) => Err(error),
            }
        }

        /// Reads one input report sized to `input_len` into a fixed 64-byte slice
        /// (handling descriptors whose `InputReportByteLength` is 64 or 65 without
        /// failing with `ERROR_INVALID_USER_BUFFER` or allocating per poll).
        pub fn read_input_until_fixed64(
            &self,
            timeout_ms: u32,
        ) -> Result<Option<([u8; 64], usize)>, String> {
            let req_len = self.input_len.max(64);
            if req_len <= 65 {
                let mut raw = [0u8; 65];
                let Some(got) = self.read_report_until(&mut raw[..req_len], timeout_ms)? else {
                    return Ok(None);
                };
                let mut out = [0u8; 64];
                let n = got.min(64);
                out[..n].copy_from_slice(&raw[..n]);
                Ok(Some((out, n)))
            } else {
                let Some(vec) = self.read_input_until(timeout_ms)? else {
                    return Ok(None);
                };
                let mut out = [0u8; 64];
                let n = vec.len().min(64);
                out[..n].copy_from_slice(&vec[..n]);
                Ok(Some((out, n)))
            }
        }

        /// Vec variant of `read_report_until`.
        pub fn read_input_until(&self, timeout_ms: u32) -> Result<Option<Vec<u8>>, String> {
            let mut rx = vec![0u8; self.input_len.max(1)];
            let Some(got) = self.read_report_until(&mut rx, timeout_ms)? else {
                return Ok(None);
            };
            rx.truncate(got);
            Ok(Some(rx))
        }

        pub fn set_feature_payload(&self, report_id: u8, payload: &[u8]) -> Result<(), String> {
            self.set_feature_payload_with_timeout(report_id, payload, HID_FEATURE_TIMEOUT_MS)
        }

        /// Overlapped `IOCTL_HID_SET_FEATURE` with an explicit timeout. The input buffer
        /// is the full feature report (`[report_id, payload...]`) padded to `feature_len`.
        pub fn set_feature_payload_with_timeout(
            &self,
            report_id: u8,
            payload: &[u8],
            timeout_ms: u32,
        ) -> Result<(), String> {
            let len = self.feature_len.max(payload.len() + 1);
            let n = payload.len().min(len - 1);
            let res = if len <= 65 {
                let mut buf = [0u8; 65];
                buf[0] = report_id;
                buf[1..1 + n].copy_from_slice(&payload[..n]);
                unsafe {
                    self.device_io_control_overlapped(
                        IOCTL_HID_SET_FEATURE,
                        Some(&buf[..len]),
                        None,
                        timeout_ms,
                        "feature set",
                    )
                }
            } else {
                let mut buf = vec![0u8; len];
                buf[0] = report_id;
                buf[1..1 + n].copy_from_slice(&payload[..n]);
                unsafe {
                    self.device_io_control_overlapped(
                        IOCTL_HID_SET_FEATURE,
                        Some(&buf),
                        None,
                        timeout_ms,
                        "feature set",
                    )
                }
            };
            match res {
                Ok(_) => Ok(()),
                Err(OverlappedErr::TimedOut) => Err(format!(
                    "HID feature set timed out after {timeout_ms} ms"
                )),
                Err(OverlappedErr::Other(msg)) => Err(msg),
            }
        }

        pub fn get_feature_report(&self, report_id: u8) -> Result<Vec<u8>, String> {
            self.get_feature_report_with_timeout(report_id, HID_FEATURE_TIMEOUT_MS)
        }

        /// Overlapped `IOCTL_HID_GET_FEATURE` with an explicit timeout. Mirrors
        /// `HidD_GetFeature` (`METHOD_OUT_DIRECT`): `lpInBuffer` is `None` and the
        /// report ID is passed in `buf[0]` of the output buffer.
        pub fn get_feature_report_with_timeout(
            &self,
            report_id: u8,
            timeout_ms: u32,
        ) -> Result<Vec<u8>, String> {
            let len = self.feature_len.max(1);
            let mut buf = vec![0u8; len];
            buf[0] = report_id;
            let got = match unsafe {
                self.device_io_control_overlapped(
                    IOCTL_HID_GET_FEATURE,
                    None,
                    Some(&mut buf),
                    timeout_ms,
                    "feature get",
                )
            } {
                Ok(got) => got,
                Err(OverlappedErr::TimedOut) => {
                    return Err(format!(
                        "HID feature get timed out after {timeout_ms} ms"
                    ))
                }
                Err(OverlappedErr::Other(msg)) => return Err(msg),
            };
            validate_hid_feature_get_len(got, len)?;
            Ok(buf)
        }
    }

    impl Drop for HidChannel {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }

    #[cfg(test)]
    mod hid_string_cache_tests {
        use super::*;

        fn key() -> HidStringCacheKey {
            (0x1234, 0x5678, "scope".to_string())
        }

        fn strings() -> HidStringTriple {
            (Some("M".into()), Some("P".into()), Some("S".into()))
        }

        #[test]
        fn timeout_sets_timed_out_and_late_worker_cannot_overwrite_new_query() {
            let mut cache = HidStringCacheMap::new();
            let k = key();
            cache.insert(k.clone(), HidStringCacheEntry::InFlight(1));
            hid_string_query_timeout(&mut cache, &k, 1);
            assert!(matches!(
                cache.get(&k),
                Some(HidStringCacheEntry::TimedOut { generation: 1, .. })
            ));

            // A late valid result from the same timed-out generation promotes to Ready
            // so product-name-matched devices recover immediately instead of staying broken for 60s.
            let _ = commit_hid_string_query_result(&mut cache, &k, 1, Some(strings()));
            assert!(matches!(
                cache.get(&k),
                Some(HidStringCacheEntry::Ready(_))
            ));

            // A new query starts with generation 2; stale generation 1 must not overwrite it.
            cache.insert(k.clone(), HidStringCacheEntry::InFlight(2));
            let _ = commit_hid_string_query_result(&mut cache, &k, 1, Some(strings()));
            assert!(matches!(
                cache.get(&k),
                Some(HidStringCacheEntry::InFlight(2))
            ));

            // The active generation commits normally.
            let _ = commit_hid_string_query_result(&mut cache, &k, 2, Some(strings()));
            assert!(matches!(
                cache.get(&k),
                Some(HidStringCacheEntry::Ready(_))
            ));
        }

        #[test]
        fn timeout_only_transitions_matching_inflight_generation() {
            let mut cache = HidStringCacheMap::new();
            let k = key();
            cache.insert(k.clone(), HidStringCacheEntry::InFlight(7));
            hid_string_query_timeout(&mut cache, &k, 6);
            assert!(matches!(
                cache.get(&k),
                Some(HidStringCacheEntry::InFlight(7))
            ));
            hid_string_query_timeout(&mut cache, &k, 7);
            assert!(matches!(
                cache.get(&k),
                Some(HidStringCacheEntry::TimedOut { generation: 7, .. })
            ));
        }

        #[test]
        fn hid_write_length_must_equal_report_len() {
            assert!(validate_hid_write_len(64, 64).is_ok());
            assert!(validate_hid_write_len(63, 64).is_err());
            assert!(validate_hid_write_len(0, 64).is_err());
        }

        #[test]
        fn hid_feature_ioctl_codes_match_sdk_hidclass_definitions() {
            // CTL_CODE(11, 100, METHOD_IN_DIRECT=1, FILE_ANY_ACCESS=0)
            assert_eq!(IOCTL_HID_SET_FEATURE, 0x000B_0191);
            // CTL_CODE(11, 100, METHOD_OUT_DIRECT=2, FILE_ANY_ACCESS=0)
            assert_eq!(IOCTL_HID_GET_FEATURE, 0x000B_0192);
        }

        #[test]
        fn hid_feature_default_timeout_is_bounded() {
            assert!((100..=5_000).contains(&HID_FEATURE_TIMEOUT_MS));
        }

        #[test]
        fn hid_feature_get_len_accepts_stack_variants_and_rejects_short_counts() {
            assert!(validate_hid_feature_get_len(0, 64).is_ok());
            assert!(validate_hid_feature_get_len(64, 64).is_ok());
            assert!(validate_hid_feature_get_len(63, 64).is_ok());
            assert!(validate_hid_feature_get_len(1, 64).is_err());
            assert!(validate_hid_feature_get_len(65, 64).is_err());
        }
    }
}

#[cfg(test)]
mod registry_tests {
    use super::*;

    #[test]
    fn released_device_locks_are_not_retained_after_hotplug() {
        let registry = DriverRegistry::new();
        let first = registry.device_lock(r"\?\hid#test&instance");
        let same = registry.device_lock(r"\?\HID#TEST&INSTANCE");
        assert!(Arc::ptr_eq(&first, &same));
        drop(first);
        drop(same);

        let replacement = registry.device_lock(r"\?\hid#test&instance");
        assert_eq!(Arc::strong_count(&replacement), 1);
        assert_eq!(registry.device_locks.lock().unwrap().len(), 1);
    }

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
        assert_eq!(
            compute_biquad_q30(0.0, 3.0, 1.0, FilterType::PK, 96_000.0),
            unity
        );
        assert_eq!(
            compute_biquad_q30(1000.0, 3.0, 0.0, FilterType::PK, 96_000.0),
            unity
        );
        assert_eq!(
            compute_biquad_q30(1000.0, 3.0, 1.0, FilterType::PK, 0.0),
            unity
        );
        assert_eq!(
            compute_biquad_q30(-50.0, 3.0, 1.0, FilterType::PK, 96_000.0),
            unity
        );
        // NaN must not slip through the guard and produce garbage coefficients
        assert_eq!(
            compute_biquad_q30(f64::NAN, 3.0, 1.0, FilterType::PK, 96_000.0),
            unity
        );
        assert_eq!(
            compute_biquad_q30(1000.0, 3.0, f64::NAN, FilterType::PK, 96_000.0),
            unity
        );
    }

    #[test]
    fn shelf_compensation_roundtrips_q_and_prewarped_frequency() {
        let q_sent = compensate_shelf_q_write(1.0, 6.0, 0.1, 10.0);
        assert!((q_sent - 0.70710677).abs() < 0.001);
        assert!((decompensate_shelf_q_read(q_sent, 6.0) - 1.0).abs() < 0.001);

        let stored_low = compensate_shelf_freq_write(10_000.0, 12.0, FilterType::LSQ, 48_000.0);
        assert!(stored_low < 10_000.0);
        assert!(
            (decompensate_shelf_freq_read(stored_low, 12.0, FilterType::LSQ, 48_000.0) - 10_000.0)
                .abs()
                < 0.5
        );

        let stored_high = compensate_shelf_freq_write(10_000.0, 12.0, FilterType::HSQ, 48_000.0);
        assert!(stored_high > 10_000.0);
        assert!(
            (decompensate_shelf_freq_read(stored_high, 12.0, FilterType::HSQ, 48_000.0) - 10_000.0)
                .abs()
                < 0.5
        );

        assert_eq!(
            compensate_shelf_freq_write(1000.0, 9.0, FilterType::PK, 48_000.0),
            1000.0
        );

        // Slopes above 1.0 are clamped to the stable RBJ shelf asymptote (Qs = 0.707)
        // instead of driving radicand -> 0 and hardware Q -> infinity.
        assert!(
            (compensate_shelf_q_write(6.0, 12.0, 0.1, 10.0) - std::f32::consts::FRAC_1_SQRT_2)
                .abs()
                < 0.001
        );
        assert!(
            (compensate_shelf_q_write(2.5, -24.0, 0.1, 10.0) - std::f32::consts::FRAC_1_SQRT_2)
                .abs()
                < 0.001
        );
        assert_eq!(compensate_shelf_q_write(f32::NAN, 12.0, 0.1, 10.0), 0.1);
        assert!((decompensate_shelf_q_read(10.0, 12.0) - 1.0).abs() < 0.001);
        assert_eq!(
            compensate_shelf_freq_write(1000.0, f32::NAN, FilterType::LSQ, 48_000.0),
            1000.0
        );
    }

    #[test]
    fn shelf_biquad_coefficients_are_stable_even_at_extreme_q() {
        for ftype in [FilterType::LSQ, FilterType::HSQ] {
            for gain in [-24.0, -12.0, -3.0, 3.0, 12.0, 24.0] {
                for q in [0.1, 1.0, 8.0, 64.0] {
                    for fs in [44_100.0, 48_000.0, 96_000.0] {
                        let c = compute_rbj_biquad_f64(1_000.0, gain, q, ftype, fs);
                        // c = [b0, b1, b2, -a1, -a2] and must always be finite.
                        assert!(c.iter().all(|v| v.is_finite()), "{ftype:?} {gain} {q} {fs}");
                        // Stable denominator: |a2| < 1, 1 + a1 + a2 > 0, 1 - a1 + a2 > 0.
                        let (a1, a2) = (-c[3], -c[4]);
                        assert!(
                            a2.abs() < 1.0,
                            "unstable {ftype:?} {gain} {q} {fs}: a2={a2}"
                        );
                        assert!(1.0 + a1 + a2 > 1e-9);
                        assert!(1.0 - a1 + a2 > 1e-9);
                    }
                }
            }
        }
    }

    #[test]
    fn hardware_shelf_coefficients_follow_the_selected_shelf_mode() {
        let to_array = |c: audioflow_dsp::BiquadCoeffs| [c.b0, c.b1, c.b2, -c.a1, -c.a2];
        for (ftype, kind) in [
            (FilterType::LSQ, audioflow_dsp::FilterKind::LowShelf),
            (FilterType::HSQ, audioflow_dsp::FilterKind::HighShelf),
        ] {
            let q_mode = to_array(
                audioflow_dsp::compute_rbj_q_coeffs(1_000.0, 6.0, 2.0, kind, 48_000.0).unwrap(),
            );
            let slope_mode = to_array(
                audioflow_dsp::compute_rbj_coeffs(1_000.0, 6.0, 2.0, kind, 48_000.0).unwrap(),
            );
            // Hardware coefficient writers default to resonant Q, matching the UI curve.
            let default = compute_rbj_biquad_f64(1_000.0, 6.0, 2.0, ftype, 48_000.0);
            assert_eq!(default, q_mode);
            assert!((default[0] - slope_mode[0]).abs() > 1e-4);
            let slope = compute_rbj_biquad_f64_mode(1_000.0, 6.0, 2.0, ftype, 48_000.0, true);
            assert_eq!(slope, slope_mode);
        }
    }

    #[test]
    fn multi_brand_registry_routes_without_vid_collision() {
        let reg = DriverRegistry::new();

        // EPZ TP35 Pro -> WalkPlay Scheme 16 (10 bands, gain mode)
        let (d, c) = reg
            .match_device(&mock_hid(0x3302, 0x43E6, "TP35 Pro", &[0x4B], &[0x4B], 64))
            .unwrap();
        assert_eq!(d.id(), "walkplay");
        assert_eq!(c.peq_bands, 10);
        assert!(c.has_gain_mode);

        // FiiO KA17 & JA11 & BTR17 -> FiiO
        let (d, c) = reg
            .match_device(&mock_hid(0x2972, 0x0081, "FIIO KA17", &[1], &[1], 64))
            .unwrap();
        assert_eq!(d.id(), "fiio");
        assert_eq!(c.peq_bands, 10);
        let (d, c) = reg
            .match_device(&mock_hid(0x2972, 0x0082, "JadeAudio JA11", &[2], &[2], 64))
            .unwrap();
        assert_eq!(d.id(), "fiio");
        assert_eq!(c.peq_bands, 5);
        // WalkPlay-SchemeNo10 under FiiO VID 0x2972 / PID 0x0104 -> WalkPlay
        let (d, _) = reg
            .match_device(&mock_hid(
                0x2972,
                0x0104,
                "HiFi Audio",
                &[0x4B],
                &[0x4B],
                64,
            ))
            .unwrap();
        assert_eq!(d.id(), "walkplay");

        // Moondrop FreeDSP Pro (shares VID 0x3302) -> Moondrop HID, NOT WalkPlay
        let (d, c) = reg
            .match_device(&mock_hid(
                0x3302,
                0x1234,
                "FreeDSP Pro",
                &[0x4B],
                &[0x4B],
                64,
            ))
            .unwrap();
        assert_eq!(d.id(), "moondrop");
        assert_eq!(c.peq_bands, 8);
        assert!(!c.has_global_gain); // device handles pregain

        // Moondrop FreeDSP Conexant -> Moondrop Conexant DSP (9 bands)
        let (d, c) = reg
            .match_device(&mock_hid(0x3302, 0x1235, "FreeDSP", &[1], &[1], 64))
            .unwrap();
        assert_eq!(d.id(), "moondrop");
        assert_eq!(c.peq_bands, 9);
        assert!(!c.supports_ram_preview);

        // Moondrop VID 0x35D8 new WebHID models: Old Fashioned -> ktmicro (-12..+3 dB),
        // Echo-BP -> moondrop Plain4b (32B), ddHiFi BLUE ROSE -> moondrop Hid4b (-15..+12 dB)
        let (d, c) = reg
            .match_device(&mock_hid(
                0x35D8,
                0x0122,
                "Old Fashioned",
                &[0x4B],
                &[0x4B],
                64,
            ))
            .unwrap();
        assert_eq!(d.id(), "ktmicro");
        assert_eq!(c.peq_bands, 5);
        assert_eq!(c.peq_gain_max, 3.0);
        let (d, c) = reg
            .match_device(&mock_hid(0x35D8, 0x0F05, "Echo-BP", &[0x4B], &[0x4B], 64))
            .unwrap();
        assert_eq!(d.id(), "moondrop");
        assert_eq!(c.peq_bands, 32);
        let (d, c) = reg
            .match_device(&mock_hid(
                0x35D8,
                0x0131,
                "ddHiFi BLUE ROSE",
                &[0x4B],
                &[0x4B],
                64,
            ))
            .unwrap();
        assert_eq!(d.id(), "moondrop");
        assert_eq!(c.peq_gain_min, -15.0);

        // KT Micro (Chu2 DSP, Tanchjim ONE DSP, Kiwi Ears Chorus) -> KT Micro (5 bands)
        let (d, c) = reg
            .match_device(&mock_hid(0x31B2, 0x0011, "Chu2 DSP", &[0x4B], &[0x4B], 64))
            .unwrap();
        assert_eq!(d.id(), "ktmicro");
        assert_eq!(c.peq_bands, 5);
        assert!(!c.supports_ram_preview);
        let (d, _) = reg
            .match_device(&mock_hid(0x31B2, 0x1132, "Kiwi Ears", &[0x4B], &[0x4B], 64))
            .unwrap();
        assert_eq!(d.id(), "ktmicro");

        // Shared VID 0x152A: Topping DX1 II -> Topping, Fosi Audio DS3 -> Fosi
        let (d, c) = reg
            .match_device(&mock_hid(0x152A, 0x8750, "DX1 II", &[0], &[0], 64))
            .unwrap();
        assert_eq!(d.id(), "topping");
        assert_eq!(c.peq_bands, 11);
        assert!(c.has_gain_mode);
        let (d, c) = reg
            .match_device(&mock_hid(0x152A, 0x8751, "Fosi Audio DS3", &[1], &[1], 64))
            .unwrap();
        assert_eq!(d.id(), "fosi");
        assert_eq!(c.peq_bands, 8);

        // Shanling C-Gen (EH50 / YBA P1 / dedicated P1) -> Shanling (31 bands, Q max 10)
        let (d, c) = reg
            .match_device(&mock_hid(0x20B1, 0x301F, "Shanling EH50", &[1], &[1], 64))
            .unwrap();
        assert_eq!(d.id(), "shanling");
        assert_eq!(c.peq_bands, 31);
        assert_eq!(c.peq_q_max, Some(10.0));
        let (d, _) = reg
            .match_device(&mock_hid(0x20B1, 0x301F, "YBA P1", &[1], &[1], 64))
            .unwrap();
        assert_eq!(d.id(), "shanling");
        let (d, _) = reg
            .match_device(&mock_hid(0x2E3C, 0x5745, "Shanling P1", &[1], &[1], 64))
            .unwrap();
        assert_eq!(d.id(), "shanling");

        // Shared 20B1:301F collision safety: B-Gen routes to shanling_bgen, OTA-only EH2 & A-Gen UA1s do NOT match HID
        let (d, c) = reg
            .match_device(&mock_hid(0x20B1, 0x301F, "Shanling EH3", &[0], &[0], 8))
            .unwrap();
        assert_eq!(d.id(), "shanling_bgen");
        assert_eq!(c.peq_bands, 0);
        assert!(c.has_medium_gain);
        let (d, c) = reg
            .match_device(&mock_hid(0x20B1, 0x301F, "Shanling H2", &[0], &[0], 8))
            .unwrap();
        assert_eq!(d.id(), "shanling_bgen");
        assert!(!c.has_medium_gain);
        assert!(reg
            .match_device(&mock_hid(0x20B1, 0x301F, "Shanling EH2", &[1], &[1], 64))
            .is_none());
        assert!(reg
            .match_device(&mock_hid(0x20B1, 0x301F, "Shanling UA1s", &[1], &[1], 64))
            .is_none());

        // Shanling Legacy41 HID (UA6 / UA6 II / UA7 / ONIX Beta XI2 / UA1 II)
        let (d, c) = reg
            .match_device(&mock_hid(0x20B1, 0x303A, "Shanling UA6", &[1], &[1], 41))
            .unwrap();
        assert_eq!(d.id(), "shanling_legacy41");
        assert_eq!(c.peq_bands, 0);
        assert!(c.has_dac_work_mode && !c.has_dre_switch);
        let (d, c) = reg
            .match_device(&mock_hid(0x26B6, 0x60C1, "ONIX XI2", &[1], &[1], 41))
            .unwrap();
        assert_eq!(d.id(), "shanling_legacy41");
        assert!(c.has_dac_work_mode && c.has_dre_switch);

        // Shanling Bluetooth Classic GAIA (UP4 5B, UP6 10B)
        let mut up6 = mock_hid(0, 0, "Shanling UP6", &[], &[], 0);
        up6.transport = TransportKind::BluetoothSpp;
        up6.bt_service_uuid = Some(serial_io::GAIA_SPP_UUID.to_string());
        let (d, c) = reg.match_device(&up6).unwrap();
        assert_eq!(d.id(), "shanling_gaia");
        assert_eq!(c.peq_bands, 10);
        assert!(c.has_dac_work_mode && c.has_dac_balance);
        assert_eq!(c.balance_max, Some(6));

        // Shanling A-Gen passive libusb0 (UA4, UA1s, EarFun UA100) without colliding with Tanchjim LUNA
        let mut ua4 = mock_hid(0x20B1, 0x3026, "Shanling UA4", &[], &[], 0);
        ua4.transport = TransportKind::LibUsb0;
        let (d, c) = reg.match_device(&ua4).unwrap();
        assert_eq!(d.id(), "shanling_agen");
        assert_eq!(c.peq_bands, 0);
        assert!(!c.write_only);
        let mut ua100 = mock_hid(0x2FC6, 0xF0C0, "EarFun UA100", &[], &[], 0);
        ua100.transport = TransportKind::LibUsb0;
        let (d, _) = reg.match_device(&ua100).unwrap();
        assert_eq!(d.id(), "shanling_agen");

        // Yunji XuanRun passive libusb0 (43198 Pro / Ultra / You Got Me) on shared VID 0x2FC6
        let mut yj_pro = mock_hid(0x2FC6, 0xF0FC, "YUNJI43198PRO", &[], &[], 0);
        yj_pro.transport = TransportKind::LibUsb0;
        let (d, c) = reg.match_device(&yj_pro).unwrap();
        assert_eq!(d.id(), "yunji_xuanrun");
        assert_eq!(c.peq_bands, 0);
        assert_eq!(c.balance_max, Some(18));
        assert!(c.has_dac_filter && c.has_gain_mode && c.has_led_switch && c.has_depop_switch);
        assert!(!c.has_dac_work_mode && !c.has_dre_switch);

        // FiiO KA5 passive libusb0 EP0 (0x2972:0x0055) + KA13/KA11/Q11 XMOS 16B HID (0-PEQ + Soft EQ)
        let mut ka5 = mock_hid(0x2972, 0x0055, "FiiO KA5", &[], &[], 0);
        ka5.transport = TransportKind::LibUsb0;
        let (d, c) = reg.match_device(&ka5).unwrap();
        assert_eq!(d.id(), "fiio_ka5");
        assert_eq!(c.peq_bands, 0);
        assert!(!c.write_only);
        assert!(c.has_gain_mode && c.has_dac_filter && c.has_dac_work_mode);

        let mut ka13 = mock_hid(0x2972, 0x0062, "FiiO KA13", &[0], &[0], 17);
        ka13.usage_page = 0xFF00;
        let (d, c) = reg.match_device(&ka13).unwrap();
        assert_eq!(d.id(), "fiio_xmos_legacy");
        assert_eq!(c.peq_bands, 0);
        assert!(c.write_only);
        assert!(c.has_dac_filter);

        // iBasso Family A (DC04 Ultra 0x0661:0x0883) -> WalkPlay IBASSO_SCHEME (10 bands, global gain)
        let (d, c) = reg
            .match_device(&mock_hid(
                0x0661,
                0x0883,
                "DC04 Ultra",
                &[0x4B],
                &[0x4B],
                64,
            ))
            .unwrap();
        assert_eq!(d.id(), "walkplay");
        assert_eq!(c.peq_bands, 10);
        assert!(c.has_global_gain);

        // iBasso Family B/C (DC07 Pro / Macaron) -> iBasso non-PEQ (strictly 0 PEQ bands!)
        let (d, c) = reg
            .match_device(&mock_hid(0x2FC6, 0xF0B7, "DC07PRO", &[0], &[0], 8))
            .unwrap();
        assert_eq!(d.id(), "ibasso");
        assert_eq!(c.peq_bands, 0);
        assert!(c.has_dac_filter && c.has_gain_mode);
        let (d, c) = reg
            .match_device(&mock_hid(0x262A, 0x1A0B, "Macaron", &[0], &[0], 16))
            .unwrap();
        assert_eq!(d.id(), "ibasso");
        assert_eq!(c.peq_bands, 0);

        // Audeze Maxwell (USB HID Airoha RACE, OUT=6 / IN=7, 62B) -> airoha_hid
        let (d, c) = reg
            .match_device(&mock_hid(0x3329, 0x4B18, "Audeze Maxwell", &[7], &[6], 62))
            .unwrap();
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
        assert!(reg
            .match_device(&mock_hid(
                0x152A,
                0x88FA,
                "JDS Labs Element IV",
                &[0],
                &[0],
                64
            ))
            .is_none());
        let mut jds_serial = mock_hid(0x152A, 0x88FA, "JDS Labs Element IV", &[], &[], 0);
        jds_serial.transport = TransportKind::Serial;
        let (d, c) = reg.match_device(&jds_serial).unwrap();
        assert_eq!(d.id(), "jds_labs");
        assert_eq!(c.peq_bands, 12);
        assert!(c.instant_commit);

        // SMSL SU-3 (20B1:0016) & D150 (152A:889B) vs Fosi DS3 / ZH3 / ZH1 / C1 / C3 & Topping D900
        let mut smsl_su3 = mock_hid(0x20B1, 0x0016, "SMSL SU-3", &[1], &[1], 63);
        smsl_su3.manufacturer = Some("SMSL".into());
        let (d, c) = reg.match_device(&smsl_su3).unwrap();
        assert_eq!(d.id(), "smsl");
        assert_eq!(c.peq_bands, 32);

        let mut smsl_d150 = mock_hid(0x152A, 0x889B, "SMSL D150", &[1], &[1], 63);
        smsl_d150.manufacturer = Some("SMSL".into());
        let (d, _) = reg.match_device(&smsl_d150).unwrap();
        assert_eq!(d.id(), "smsl");

        let mut fosi_zh3 = mock_hid(0x152A, 0x889B, "Fosi Audio ZH3", &[1], &[1], 63);
        fosi_zh3.feature_report_len = 63;
        let (d, c) = reg.match_device(&fosi_zh3).unwrap();
        assert_eq!(d.id(), "fosi");
        assert_eq!(c.peq_bands, 8);

        let mut fosi_c1 = mock_hid(0x152B, 0x26C1, "Fosi Audio C1", &[1], &[1], 63);
        fosi_c1.feature_report_len = 63;
        let (d, c) = reg.match_device(&fosi_c1).unwrap();
        assert_eq!(d.id(), "fosi");
        assert_eq!(c.peq_bands, 10);

        let (d, c) = reg
            .match_device(&mock_hid(0x152A, 0x8750, "TOPPING D900", &[0], &[0], 64))
            .unwrap();
        assert_eq!(d.id(), "topping");
        assert_eq!(c.peq_bands, 10);
        assert_eq!(c.peq_slots.len(), 10);

        let (d, c) = reg
            .match_device(&mock_hid(0x2972, 0x0153, "FIIO DM15 R2R", &[7], &[7], 64))
            .unwrap();
        assert_eq!(d.id(), "fiio");
        assert_eq!(c.peq_bands, 10);

        let mut dm15_ser = mock_hid(0x1A86, 0x55D3, "DM15 R2R", &[], &[], 0);
        dm15_ser.manufacturer = Some("wch.cn".into());
        dm15_ser.transport = TransportKind::Serial;
        let (d, _) = reg.match_device(&dm15_ser).unwrap();
        assert_eq!(d.id(), "fiio_serial");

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
        let (d, c) = reg
            .match_device(&make_spp("Tanchjim Rita", serial_io::STANDARD_SPP_UUID))
            .unwrap();
        assert_eq!(d.id(), "tanchjim_rita");
        assert_eq!(c.peq_bands, 12);
        let (d, c) = reg
            .match_device(&make_spp("TANCHJIM-ECHO", serial_io::STANDARD_SPP_UUID))
            .unwrap();
        assert_eq!(d.id(), "tanchjim_echo");
        assert_eq!(c.peq_bands, 5);
        assert!(c.has_peq_toggle);
        let (d, c) = reg
            .match_device(&make_spp("MOONDROP EDGE", serial_io::STANDARD_SPP_UUID))
            .unwrap();
        assert_eq!(d.id(), "moondrop_edge");
        assert_eq!(c.peq_bands, 5);
        let (d, c) = reg
            .match_device(&make_spp("EarFun Tune Pro", serial_io::STANDARD_SPP_UUID))
            .unwrap();
        assert_eq!(d.id(), "earfun_spp");
        assert_eq!(c.peq_bands, 10);
        assert!(c.write_only);
        let (d, c) = reg
            .match_device(&make_spp("EDIFIER W830NB", serial_io::STANDARD_SPP_UUID))
            .unwrap();
        assert_eq!(d.id(), "edifier_spp");
        assert_eq!(c.peq_bands, 4);
        assert!(c.write_only);
        let (d, c) = reg
            .match_device(&make_spp("FiiO EH13", serial_io::STANDARD_SPP_UUID))
            .unwrap();
        assert_eq!(d.id(), "fiio_spp");
        assert_eq!(c.peq_bands, 10);
        let (d, c) = reg
            .match_device(&make_spp(
                "Nothing Headphone (1)",
                serial_io::NOTHING_SPP_UUID,
            ))
            .unwrap();
        assert_eq!(d.id(), "nothing_spp");
        assert_eq!(c.peq_bands, 8);

        // Topping Tune desktop models (D50 III / D90 III Discrete / Centaurus) match;
        // non-PEQ Topping DACs (E70 VELVET / E70 / D90SE) must be rejected even on PID 0x8750.
        for name in ["D50 III", "D90 III Discrete", "Centaurus", "DX9 Discrete"] {
            let (d, c) = reg
                .match_device(&mock_hid(0x152A, 0x8750, name, &[0], &[0], 64))
                .unwrap();
            assert_eq!(d.id(), "topping");
            assert_eq!(c.peq_bands, 10);
        }
        assert!(reg
            .match_device(&mock_hid(0x152A, 0x8750, "E70 VELVET", &[0], &[0], 64))
            .is_none());

        // miniDSP 2x4 HD & Flex (VID 0x2752, Report ID 0, 64B) -> minidsp
        let (d, c) = reg
            .match_device(&mock_hid(0x2752, 0x0011, "miniDSP 2x4HD", &[0], &[0], 64))
            .unwrap();
        assert_eq!(d.id(), "minidsp");
        assert_eq!(c.peq_bands, 10);
        let (d, c) = reg
            .match_device(&mock_hid(0x2752, 0x0044, "miniDSP Flex", &[0], &[0], 64))
            .unwrap();
        assert_eq!(d.id(), "minidsp");
        assert_eq!(c.peq_bands, 10);

        // Bluetooth LE GATT devices (Qudelix 5K, FiiO EH13, Audeze Maxwell, WalkPlay BLE)
        let make_ble = |name: &str| {
            let mut h = mock_hid(0, 0, name, &[], &[], 0);
            h.path = format!("ble://BluetoothLE#{name}");
            h.transport = TransportKind::BluetoothBle;
            h
        };
        let (d, c) = reg.match_device(&make_ble("Qudelix-5K")).unwrap();
        assert_eq!(d.id(), "qudelix_ble");
        assert_eq!(c.peq_bands, 10);
        let (d, c) = reg.match_device(&make_ble("FIIO EH13")).unwrap();
        assert_eq!(d.id(), "fiio_ble");
        assert_eq!(c.peq_bands, 10);
        let (d, c) = reg.match_device(&make_ble("Audeze Maxwell")).unwrap();
        assert_eq!(d.id(), "airoha_ble");
        assert_eq!(c.peq_bands, 10);
        let (d, c) = reg.match_device(&make_ble("Audio_BLE")).unwrap();
        assert_eq!(d.id(), "walkplay_ble");
        assert_eq!(c.peq_bands, 8);
        assert!(c.write_only);
    }

    #[test]
    fn all_hid_drivers_reject_keyboard_and_consumer_media_keys() {
        let reg = DriverRegistry::new();
        let samples = [
            mock_hid(0x3302, 0x43E6, "TP35 Pro", &[0x4B], &[0x4B], 64),
            mock_hid(0x2972, 0x0081, "FIIO KA17", &[1], &[1], 64),
            mock_hid(0x3302, 0x1234, "FreeDSP Pro", &[0x4B], &[0x4B], 64),
            mock_hid(0x31B2, 0x0011, "Chu2 DSP", &[0x4B], &[0x4B], 64),
            mock_hid(0x152A, 0x8750, "DX1 II", &[0], &[0], 64),
            mock_hid(0x152A, 0x8751, "Fosi Audio DS3", &[1], &[1], 64),
            mock_hid(0x20B1, 0x301F, "Shanling EH50", &[1], &[1], 64),
            mock_hid(0x20B1, 0x303A, "Shanling UA6", &[1], &[1], 41),
            mock_hid(0x20B1, 0x301F, "Shanling EH3", &[0], &[0], 8),
            mock_hid(0x2FC6, 0xF0B7, "DC07PRO", &[0], &[0], 8),
            mock_hid(0x3329, 0x4B18, "Audeze Maxwell", &[7], &[6], 62),
            mock_hid(0x32BB, 0x0005, "HiBy FC4", &[5], &[5], 61),
            mock_hid(0x0A12, 0x4005, "Qudelix-5K USB DAC", &[9], &[8], 64),
            mock_hid(0x2752, 0x0011, "miniDSP 2x4HD", &[0], &[0], 64),
        ];

        for base in samples {
            // 1. Generic Desktop (0x0001: keyboard/mouse) is unconditionally rejected
            let mut kbd = base.clone();
            kbd.usage_page = 0x0001;
            assert!(
                reg.match_device(&kbd).is_none(),
                "registry must reject {:?} on usage_page 0x0001",
                kbd.product
            );
            for drv in &reg.drivers {
                if drv.transport() == TransportKind::Hid {
                    assert!(
                        drv.probe(&kbd).is_none(),
                        "driver {} must reject {:?} on usage_page 0x0001",
                        drv.id(),
                        kbd.product
                    );
                }
            }

            // 2. Pure Consumer Control (0x000C input-only media/volume keys: no >=8B output/feature)
            let mut media = base.clone();
            media.usage_page = 0x000C;
            media.input_report_len = 2;
            media.output_report_len = 0;
            media.feature_report_len = 0;
            media.input_report_ids = vec![1];
            media.output_report_ids = Vec::new();
            assert!(
                reg.match_device(&media).is_none(),
                "registry must reject {:?} pure consumer media-key collection",
                media.product
            );
            for drv in &reg.drivers {
                if drv.transport() == TransportKind::Hid {
                    assert!(
                        drv.probe(&media).is_none(),
                        "driver {} must reject {:?} pure consumer media-key collection",
                        drv.id(),
                        media.product
                    );
                }
            }
        }

        // 3. Real EPZ TP35 Pro / TTGK composite HID collection: UsagePage 0x000C WITH 64-byte
        //    bidirectional vendor report 0x4B/0x54 MUST match WalkPlay Scheme 16!
        let mut tp35_real = mock_hid(0x3302, 0x43E6, "TP35 Pro", &[0x4B, 0x54], &[0x4B, 0x54], 64);
        tp35_real.usage_page = 0x000C;
        tp35_real.usage = 0x0001;
        let (drv, caps) = reg
            .match_device(&tp35_real)
            .expect("TP35 Pro composite 0x000C+0x4B HID must match WalkPlay");
        assert_eq!(drv.id(), "walkplay");
        assert_eq!(caps.peq_bands, 10);
        assert_eq!(caps.scheme_label.as_deref(), Some("WalkPlay Scheme 16"));
    }

    #[test]
    fn write_only_drivers_require_confirmed_save_not_live_preview() {
        let reg = DriverRegistry::new();

        let mut earfun = mock_hid(0, 0, "EarFun Tune Pro", &[], &[], 0);
        earfun.transport = TransportKind::BluetoothSpp;
        earfun.bt_service_uuid = Some(serial_io::STANDARD_SPP_UUID.into());
        let mut edifier = mock_hid(0, 0, "EDIFIER W830NB", &[], &[], 0);
        edifier.transport = TransportKind::BluetoothSpp;
        edifier.bt_service_uuid = Some(serial_io::STANDARD_SPP_UUID.into());

        let mut wp_ble = mock_hid(0, 0, "Audio_BLE", &[], &[], 0);
        wp_ble.path = "ble://BluetoothLE#Audio_BLE".into();
        wp_ble.transport = TransportKind::BluetoothBle;

        // Every one of these must expose a Save button (`!instant_commit`) and skip
        // live drag preview so `ConfirmWriteOnlyCommit` guards hardware writes.
        for hid in [
            earfun,
            edifier,
            mock_hid(0x2752, 0x0011, "miniDSP 2x4HD", &[0], &[0], 64),
            mock_hid(0x2752, 0x0044, "miniDSP Flex", &[0], &[0], 64),
        ] {
            let (drv, caps) = reg.match_device(&hid).expect("driver should match");
            assert!(caps.write_only, "{} must stay write_only", drv.id());
            assert!(
                !caps.supports_ram_preview && !caps.can_live_preview_peq(),
                "{} write-only PEQ must not advertise RAM preview",
                drv.id()
            );
            assert!(
                !caps.instant_commit,
                "{} write-only PEQ must show Save button for confirmation",
                drv.id()
            );
        }

        // WalkPlay BLE also writes on confirmed Save (`!instant_commit`).
        let (_, wp_caps) = reg.match_device(&wp_ble).expect("WalkPlay BLE matches");
        assert!(wp_caps.write_only);
        assert!(!wp_caps.can_live_preview_peq());
        assert!(!wp_caps.instant_commit);

        // Moondrop Conexant (write-only RAM baseline, has Save button): keep verified flags.
        let (_, cx_caps) = reg
            .match_device(&mock_hid(0x3302, 0x1235, "FreeDSP", &[1], &[1], 64))
            .expect("Conexant matches");
        assert!(cx_caps.write_only && !cx_caps.can_live_preview_peq() && !cx_caps.instant_commit);

        // Readable RAM-capable SPP drivers keep instant RAM preview behavior.
        let mut rita = mock_hid(0, 0, "Tanchjim Rita", &[], &[], 0);
        rita.transport = TransportKind::BluetoothSpp;
        rita.bt_service_uuid = Some(serial_io::STANDARD_SPP_UUID.into());
        let (_, rita_caps) = reg.match_device(&rita).expect("RITA matches");
        assert!(rita_caps.can_live_preview_peq() && rita_caps.instant_commit);

        // Pure capability truth table for `can_live_preview_peq`.
        let mut caps = DriverCapabilities::default();
        for supports in [false, true] {
            for write_only in [false, true] {
                caps.supports_ram_preview = supports;
                caps.write_only = write_only;
                assert_eq!(caps.can_live_preview_peq(), supports && !write_only);
            }
        }
    }
}
