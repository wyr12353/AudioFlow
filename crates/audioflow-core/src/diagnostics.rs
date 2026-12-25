use std::time::Instant;

use crate::drivers::{HidDeviceInfo, TransportKind};
use crate::logger;
use crate::model::{AppDiagnostics, DriverBrandInfo, UnifiedDevice};
use crate::state::{hardware_states_match_for_sync, lock_unpoison, AppState};
use crate::storage;

fn find_ascii_case_insensitive(hay: &str, needle: &str) -> Option<usize> {
    let hay = hay.as_bytes();
    let needle = needle.as_bytes();
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&index| {
        hay[index..index + needle.len()].eq_ignore_ascii_case(needle)
    })
}

fn is_guid_bytes(bytes: &[u8]) -> bool {
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                *byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

fn redact_guids(line: String) -> String {
    let bytes = line.as_bytes();
    let mut output = String::with_capacity(line.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'{'
            && index + 38 <= bytes.len()
            && bytes[index + 37] == b'}'
            && is_guid_bytes(&bytes[index + 1..index + 37])
        {
            output.push_str("{guid}");
            index += 38;
            continue;
        }
        if index + 36 <= bytes.len() && is_guid_bytes(&bytes[index..index + 36]) {
            output.push_str("<guid>");
            index += 36;
            continue;
        }
        let character = line[index..].chars().next().unwrap_or('\0');
        output.push(character);
        index += character.len_utf8();
    }
    output
}

fn redact_device_paths(mut line: String) -> String {
    const PATTERNS: [&str; 3] = ["\\\\?\\", "USB\\", "HID\\"];
    let mut offset = 0usize;
    while offset < line.len() {
        let next = PATTERNS
            .iter()
            .filter_map(|pattern| {
                find_ascii_case_insensitive(&line[offset..], pattern)
                    .map(|relative| (offset + relative, pattern.len()))
            })
            .min_by_key(|(index, _)| *index);
        let Some((start, pattern_len)) = next else {
            break;
        };
        let rest = &line[start..];
        let end = start
            + rest
                .find(|character: char| {
                    character.is_whitespace() || character == '"' || character == '\''
                })
                .map(|length| length.max(pattern_len))
                .unwrap_or(rest.len());
        if end > start {
            line.replace_range(start..end, "<device-path>");
        }
        offset = start + "<device-path>".len();
        if offset >= line.len() {
            break;
        }
    }
    line
}

fn redact_user_profile_paths(mut line: String) -> String {
    const MARKERS: [&str; 2] = ["\\users\\", "/users/"];
    let mut search_from = 0usize;
    while search_from < line.len() {
        let found = MARKERS
            .iter()
            .filter_map(|marker| {
                find_ascii_case_insensitive(&line[search_from..], marker)
                    .map(|relative| search_from + relative + marker.len())
            })
            .min();
        let Some(after_marker) = found else {
            break;
        };
        if after_marker >= line.len() {
            break;
        }
        // Malformed or escaped paths can contain repeated separators. Skip
        // them so the username is still found and no slice lands mid-char.
        let rest = &line[after_marker..];
        let name_start =
            after_marker + (rest.len() - rest.trim_start_matches(['\\', '/']).len());
        if name_start >= line.len() {
            break;
        }
        let name_end = line[name_start..]
            .find(|character: char| {
                character == '\\'
                    || character == '/'
                    || character.is_whitespace()
                    || character == '"'
                    || character == '\''
            })
            .map(|length| name_start + length)
            .unwrap_or(line.len());
        let advance = if line[name_start..name_end].is_empty() {
            name_start + line[name_start..].chars().next().map_or(1, char::len_utf8)
        } else if &line[name_start..name_end] == "<user>" {
            name_start + 6
        } else {
            line.replace_range(name_start..name_end, "<user>");
            name_start + 6
        };
        search_from = advance;
    }
    line
}

fn sanitize_log_line(line: &str) -> String {
    let line = redact_guids(line.to_string());
    let line = redact_device_paths(line);
    redact_user_profile_paths(line)
}

pub fn diagnostics_report_json(diagnostics: &AppDiagnostics) -> String {
    let mut report = diagnostics.clone();
    let mut sensitive = vec![report.data_dir.clone()];
    for device in &report.devices {
        sensitive.extend(
            [
                device.device_key.clone(),
                device.endpoint_id.clone(),
                device.serial.clone().unwrap_or_default(),
                device.hid_path.clone().unwrap_or_default(),
            ]
            .into_iter()
            .filter(|value| value.len() >= 4),
        );
    }
    sensitive.sort_by_key(|value| std::cmp::Reverse(value.len()));
    sensitive.dedup();

    for line in &mut report.recent_logs {
        for secret in &sensitive {
            *line = line.replace(secret, "<redacted>");
        }
        *line = sanitize_log_line(line);
    }
    report.data_dir = "<user data directory>".to_string();
    for device in &mut report.devices {
        device.device_key = "<redacted>".to_string();
        device.endpoint_id = "<redacted>".to_string();
        device.serial = None;
        device.hid_path = None;
    }
    serde_json::to_string_pretty(&report).unwrap_or_default()
}

pub fn build_diagnostics(state: &AppState) -> AppDiagnostics {
    let devices = lock_unpoison(&state.devices).clone();
    let supported_drivers = vec![
        DriverBrandInfo {
            id: "walkplay".into(),
            name: "WalkPlay (19 VIDs / 10 Schemes)".into(),
            brands_zh: "EPZ (TP35 Pro 等)、天使吉米 (SPACE II / SPACE PRO / SPACE PRO AT / STARGATE II / OLA II / PINTO / BUNNY Gaming / DSP+ / RITA DSP / DSP M)、CrinEar (Protocol Max)、NICEHCK (Octave)、水月雨 (DAWN PRO 2)、Truthear (KEYX)、ddHiFi、JCally、Hi-Max / TTGK".into(),
            brands_en: "EPZ (TP35 Pro), Tanchjim (SPACE II / SPACE PRO / SPACE PRO AT / STARGATE II / OLA II / PINTO / BUNNY Gaming / DSP+ / RITA DSP / DSP M), CrinEar (Protocol Max), NICEHCK (Octave), Moondrop (DAWN PRO 2), Truthear (KEYX), ddHiFi, JCally, Hi-Max / TTGK".into(),
            protocol: "USB HID 0x4B · 5–10B PEQ + HW + DRE + LED".into(),
        },
        DriverBrandInfo {
            id: "tanchjim_luna".into(),
            name: "Tanchjim LUNA / SPACE (libusb0 EP0)".into(),
            brands_zh: "天使吉米 LUNA AT「银之剑」 / LUNA / SPACE（内置 WHQL 签名 libusb0 过滤驱动一键安装，支持滤波 / 增益 / Class AB·H / 平衡 / LED / DRE / DEPOP）".into(),
            brands_en: "Tanchjim LUNA AT / LUNA / SPACE (built-in WHQL-signed libusb0 filter driver with one-click setup: Filter / Gain / Class AB·H / Balance / LED / DRE / DEPOP)".into(),
            protocol: "USB EP0 Vendor Control (libusb0) · HW Only".into(),
        },
        DriverBrandInfo {
            id: "fiio".into(),
            name: "FiiO / JadeAudio / Snowsky".into(),
            brands_zh: "飞傲 KA15 / KA17 / QX13 / QX11 / BTR13 / BTR17 / K13 R2R / K15 / K17 / K19、翡声 JA11 / JIEZI、雪漫天 Melody / Tiny".into(),
            brands_en: "FiiO KA15 / KA17 / QX13 / QX11 / BTR13 / BTR17 / K13 R2R / K15 / K17 / K19, JadeAudio JA11 / JIEZI, Snowsky Melody / Tiny".into(),
            protocol: "USB HID · 5–31B PEQ + HW".into(),
        },
        DriverBrandInfo {
            id: "moondrop".into(),
            name: "Moondrop (HID 0x4B & Conexant)".into(),
            brands_zh: "水月雨 FreeDSP Pro / Mini / DAWN PRO2 / MOONRIVER 3 / Rays / Marigold / Echo A / FreeDSP / ECHO-B".into(),
            brands_en: "Moondrop FreeDSP Pro / Mini / DAWN PRO2 / MOONRIVER 3 / Rays / Marigold / Echo A / FreeDSP / ECHO-B".into(),
            protocol: "USB HID 0x4B & 0x01 · 8–32B PEQ + HW + LED".into(),
        },
        DriverBrandInfo {
            id: "ktmicro".into(),
            name: "KT Micro (KT02H20)".into(),
            brands_zh: "水月雨 Chu II DSP / CDSP、天使吉米 ONE / ZERO / ZERO ULTIMA / TANYA / BUNNY / FISSION / FOLA / EA FORCE / NORA / ORIGIN AT / DSP S、Kiwi Ears Allegro / Chorus / S-Link、JCally JM12".into(),
            brands_en: "Moondrop Chu II DSP / CDSP, Tanchjim ONE / ZERO / ZERO ULTIMA / TANYA / BUNNY / FISSION / FOLA / EA FORCE / NORA / ORIGIN AT / DSP S, Kiwi Ears Allegro / Chorus / S-Link, JCally JM12".into(),
            protocol: "USB HID 0x4B (VID 31B2) · 5B PEQ".into(),
        },
        DriverBrandInfo {
            id: "topping".into(),
            name: "Topping".into(),
            brands_zh: "拓品 DX1 II (11段 + 路由/8滤波/亮度/增益/平衡)、DX5 II (11段)、E50 II / D50 III / D90 III Discrete / Centaurus / DX9 Discrete (10段)".into(),
            brands_en: "Topping DX1 II (11B + Route/8-Filter/Brightness/Gain/Balance), DX5 II (11B), E50 II / D50 III / D90 III Discrete / Centaurus / DX9 Discrete (10B)".into(),
            protocol: "USB HID 0x00 (VID 152A) · 10–11B PEQ".into(),
        },
        DriverBrandInfo {
            id: "fosi".into(),
            name: "Fosi Audio".into(),
            brands_zh: "弗西音频 DS3 等 HID 协议解码耳放".into(),
            brands_en: "Fosi Audio DS3 and compatible HID DACs".into(),
            protocol: "USB HID Feature 0x01 (VID 152A) · 8 / 32B PEQ".into(),
        },
        DriverBrandInfo {
            id: "shanling".into(),
            name: "Shanling / ONIX / YBA".into(),
            brands_zh: "C 代 31段PEQ+硬件 (EH50 / YBA P1)；Legacy41 HID 硬件控制 (UA6 / UA6 II / UA7 / ONIX Beta XI2 / UA1 II)；B 代 HID 硬件控制 (EH3 / H0 / H2 / H5 / H7 / ONIX XP1 / XP10)；蓝牙 GAIA 5–10段GEQ+硬件 (UP2 / UP4 / UP4(22) / UP5 / UP6 / MW200 / BA1 / ONIX BT10)；A 代内置 libusb0 硬件控制 (UA1 / UA1 Pro / UA1s / UA1 Plus / UA2 / UA2 Plus / UA3 / UA4 / ONIX Alpha XI1 / UA5 / EarFun UA100)".into(),
            brands_en: "C-Gen 31B PEQ+HW (EH50 / YBA P1); Legacy41 HID HW (UA6 / UA6 II / UA7 / ONIX Beta XI2 / UA1 II); B-Gen HID HW (EH3 / H0 / H2 / H5 / H7 / ONIX XP1 / XP10); Bluetooth GAIA 5–10B GEQ+HW (UP2 / UP4 / UP4(22) / UP5 / UP6 / MW200 / BA1 / ONIX BT10); A-Gen built-in libusb0 HW (UA1 / UA1 Pro / UA1s / UA1 Plus / UA2 / UA2 Plus / UA3 / UA4 / ONIX Alpha XI1 / UA5 / EarFun UA100)".into(),
            protocol: "USB HID (CBOR/41B/C7A3) · BT GAIA · Built-in libusb0".into(),
        },
        DriverBrandInfo {
            id: "ibasso".into(),
            name: "iBasso (Family A / B / C)".into(),
            brands_zh: "艾巴索 DC04 Ultra / Macchiato (10段 PEQ + PreAmp)；Nunchaku / DC-Tonfa R2R / DC07 Pro / DC-Elite / Macaron / DC04 Pro (硬件滤波/增益/平衡)".into(),
            brands_en: "iBasso DC04 Ultra / Macchiato (10B PEQ + PreAmp); Nunchaku / DC-Tonfa R2R / DC07 Pro / DC-Elite / Macaron / DC04 Pro (HW Filter/Gain/Balance)".into(),
            protocol: "USB HID 0x4B / 0x00 · 10B PEQ or HW Only".into(),
        },
        DriverBrandInfo {
            id: "rme".into(),
            name: "RME ADI-2 (USB-MIDI)".into(),
            brands_zh: "RME ADI-2 DAC / Pro / 2/4 Pro SE（多输出口 / Crossfeed / Loudness / 6档滤波 / 5+2段 PEQ，即时持久化）".into(),
            brands_en: "RME ADI-2 DAC / Pro / 2/4 Pro SE (Multi-Out / Crossfeed / Loudness / 6-Filter / 5+2B PEQ, instant persist)".into(),
            protocol: "USB-MIDI SysEx · 5+2B PEQ + Full DSP Controls".into(),
        },
        DriverBrandInfo {
            id: "airoha_hid".into(),
            name: "Audeze / AKG (Airoha RACE HID)".into(),
            brands_zh: "Audeze Maxwell、AKG N9 Hybrid（USB 接收器 HID 62B RACE 协议）".into(),
            brands_en: "Audeze Maxwell, AKG N9 Hybrid (USB HID 62B Airoha RACE)".into(),
            protocol: "USB HID OUT=0x06/IN=0x07 · 10B PEQ".into(),
        },
        DriverBrandInfo {
            id: "hiby".into(),
            name: "HiBy FC Series".into(),
            brands_zh: "海贝 FC3 / FC4 / FC5 / FC6 等 USB HID 协议小尾巴（写后 30ms 回读校验）".into(),
            brands_en: "HiBy FC3 / FC4 / FC5 / FC6 USB HID dongles (30ms settle + readback verify)".into(),
            protocol: "USB HID 0xFF32 Report 5 · 10B PEQ".into(),
        },
        DriverBrandInfo {
            id: "qudelix".into(),
            name: "Qudelix 5K / T71".into(),
            brands_zh: "Qudelix 5K / 5K+ (10段) / T71 (20段)，动态探测 Report 长度防掉线".into(),
            brands_en: "Qudelix 5K / 5K+ (10B) / T71 (20B), dynamic report length probe".into(),
            protocol: "USB HID 0xFF00 Report 8/9 · 10–20B PEQ".into(),
        },
        DriverBrandInfo {
            id: "minidsp".into(),
            name: "miniDSP (2x4 HD / Flex)".into(),
            brands_zh: "miniDSP 2x4 HD / DDRC-24 / Flex / Flex DL（10段浮点 Biquad + 4预设槽 / 输入源 / Dirac Live / 总静音）".into(),
            brands_en: "miniDSP 2x4 HD / DDRC-24 / Flex / Flex DL (10B float Biquad + 4 Presets / Source / Dirac Live / Mute)".into(),
            protocol: "USB HID 0x00 (VID 2752) · 10B Biquad + DSP".into(),
        },
        DriverBrandInfo {
            id: "usb_serial".into(),
            name: "USB Serial (JDS Labs / FiiO DSP)".into(),
            brands_zh: "JDS Labs Element IV (12段 JSON RPC)、飞傲 USB DSP 串口小尾巴 (0x1A86:0x55D3)".into(),
            brands_en: "JDS Labs Element IV (12B JSON RPC), FiiO USB DSP serial dongle (0x1A86:0x55D3)".into(),
            protocol: "USB Serial CDC-ACM · 12B / 10B PEQ".into(),
        },
        DriverBrandInfo {
            id: "bluetooth_spp".into(),
            name: "Bluetooth SPP Headphones".into(),
            brands_zh: "天使吉米 RITA / RITA AT / 初音版 (12段) / SOVA (9段) / REVO (8段) / MINO 系列 (10段) / ECHO (5段 GAIA)、水月雨 Edge (5段)、飞傲 EH11/EH13 (10段)、Nothing Headphone (1) (8段槽5)、EarFun Tune Pro (只写10段)、漫步者 W830NB (只写4段)".into(),
            brands_en: "Tanchjim RITA / RITA AT / Miku (12B) / SOVA (9B) / REVO (8B) / MINO series (10B) / ECHO (5B GAIA), Moondrop Edge (5B), FiiO EH11/EH13 (10B), Nothing Headphone (1) (8B Slot 5), EarFun Tune Pro (WO 10B), Edifier W830NB (WO 4B)".into(),
            protocol: "Classic Bluetooth SPP · Dynamic COM Lookup".into(),
        },
        DriverBrandInfo {
            id: "bluetooth_ble".into(),
            name: "Bluetooth LE GATT (WinRT)".into(),
            brands_zh: "Qudelix 5K / T71 无线 (10–20段)、飞傲 EH11/EH13 BLE (10段)、Audeze Maxwell 蓝牙 (10段)、WalkPlay BLE 小尾巴 (只写8段 + 滤波/增益/ENC)".into(),
            brands_en: "Qudelix 5K / T71 BLE (10–20B), FiiO EH11/EH13 BLE (10B), Audeze Maxwell BLE (10B), WalkPlay BLE dongles (WO 8B + Filter/Gain/ENC)".into(),
            protocol: "Windows WinRT BLE GATT · Zero 3rd-Party Driver".into(),
        },
        DriverBrandInfo {
            id: "audioflow_apo".into(),
            name: "AudioFlow DSP (Soft EQ)".into(),
            brands_zh: "所有无硬件 EQ 的 Windows 播放设备（自研 AudioFlow APO、默认 10 段/最高 32 段 PEQ、实时平滑切换）".into(),
            brands_en: "Windows playback endpoints without hardware EQ (native AudioFlow APO, 10–32-band PEQ, smoothed live updates)".into(),
            protocol: "AudioFlow APO · 10–32B PEQ (Shared Mode)".into(),
        },
    ];

    AppDiagnostics {
        app_version: crate::APP_VERSION.to_string(),
        data_dir: storage::app_data_dir().display().to_string(),
        single_instance_active: state.single_instance_active,
        supported_drivers,
        devices,
        recent_logs: logger::recent_entries(40),
    }
}

#[derive(Debug, Clone)]
pub struct InspectedControlInterface {
    pub transport: String,
    pub vid: u16,
    pub pid: u16,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub usage_page: u16,
    pub usage: u16,
    pub input_report_len: u16,
    pub output_report_len: u16,
    pub feature_report_len: u16,
    pub input_report_ids: Vec<u8>,
    pub output_report_ids: Vec<u8>,
    pub bt_service_uuid: Option<String>,
    pub matched_driver: Option<String>,
    pub protocol_hint: String,
}

#[derive(Debug, Clone)]
pub struct InspectedDeviceReport {
    pub device_name: String,
    pub vid_pid: Option<String>,
    pub matched_driver: Option<String>,
    pub peq_bands: u8,
    pub interfaces: Vec<InspectedControlInterface>,
    pub protocol_hint: String,
}

fn transport_label(t: TransportKind) -> &'static str {
    match t {
        TransportKind::Hid => "USB HID",
        TransportKind::Midi => "USB-MIDI",
        TransportKind::Serial => "USB Serial",
        TransportKind::BluetoothSpp => "Bluetooth SPP",
        TransportKind::BluetoothBle => "Bluetooth BLE",
        TransportKind::LibUsb0 => "libusb0 EP0",
    }
}

fn guess_protocol_hint(h: &HidDeviceInfo, matched: Option<&str>) -> String {
    if let Some(drv) = matched {
        return format!("Matched driver: {drv}");
    }
    let has_4b = h.output_report_ids.contains(&0x4B) || h.input_report_ids.contains(&0x4B);
    match h.transport {
        TransportKind::Hid => {
            if has_4b {
                "Likely WalkPlay / Moondrop / KT Micro (HID 0x4B)".to_string()
            } else if h.vid == 0x2972 {
                "Likely FiiO / JadeAudio / Snowsky HID".to_string()
            } else if h.vid == 0x152A {
                "Likely Topping / Fosi / XMOS HID".to_string()
            } else if h.vid == 0x20B1 || h.vid == 0x2E3C || h.vid == 0x26B6 {
                "Likely Shanling / ONIX HID".to_string()
            } else if h.vid == 0x32BB || h.vid == 0x22E1 {
                "Likely HiBy HID".to_string()
            } else if h.vid == 0x3329 || h.vid == 0x0ECB {
                "Likely Airoha RACE HID".to_string()
            } else if h.usage_page >= 0xFF00 {
                format!("Vendor-defined HID (0x{:04X}, out={}B)", h.usage_page, h.output_report_len)
            } else {
                "Standard HID / unknown vendor protocol".to_string()
            }
        }
        TransportKind::LibUsb0 => "USB EP0 Vendor Control (Tanchjim ComTrue / Shanling A-Gen)".to_string(),
        TransportKind::Midi => "USB-MIDI SysEx (RME ADI-2 / MIDI DSP)".to_string(),
        TransportKind::Serial => "USB CDC-ACM Serial (JDS Labs / FiiO Serial)".to_string(),
        TransportKind::BluetoothSpp => "Classic Bluetooth SPP (GAIA / FiiO / Tanchjim / Nothing)".to_string(),
        TransportKind::BluetoothBle => "Bluetooth LE GATT (Qudelix / FiiO / Airoha / WalkPlay)".to_string(),
    }
}

/// Safe read-only descriptor inspector for all connected audio endpoints and their
/// associated HID/BLE/SPP/Serial/MIDI/libusb0 control interfaces.
pub fn inspect_connected_devices(state: &AppState) -> Vec<InspectedDeviceReport> {
    let devices: Vec<UnifiedDevice> = lock_unpoison(&state.devices).clone();
    let containers = crate::audio_win::enumerate_render_endpoint_containers();
    let all_ctrl = crate::drivers::enumerate_all_control_devices_for_containers(containers.as_ref());

    let mut reports = Vec::with_capacity(devices.len());
    for dev in &devices {
        let mut matched_ifaces = Vec::new();
        for h in &all_ctrl {
            let same_container = dev.container_id.as_deref().is_some()
                && h.container_id.as_deref() == dev.container_id.as_deref();
            let same_vid_pid = dev.vid.is_some()
                && dev.pid.is_some()
                && h.vid == dev.vid.unwrap_or(0)
                && h.pid == dev.pid.unwrap_or(0)
                && h.vid != 0;
            let same_pnp = dev
                .usb_pnp
                .as_ref()
                .is_some_and(|p| p.vid == h.vid && p.pid == h.pid && h.vid != 0);
            let same_path = dev
                .hid_path
                .as_deref()
                .is_some_and(|p| p.eq_ignore_ascii_case(&h.path));
            if same_container || same_vid_pid || same_pnp || same_path {
                let matched_drv = state
                    .registry
                    .match_device(h)
                    .map(|(drv, _)| drv.id().to_string());
                let hint = guess_protocol_hint(h, matched_drv.as_deref());
                matched_ifaces.push(InspectedControlInterface {
                    transport: transport_label(h.transport).to_string(),
                    vid: h.vid,
                    pid: h.pid,
                    manufacturer: h.manufacturer.clone(),
                    product: h.product.clone(),
                    usage_page: h.usage_page,
                    usage: h.usage,
                    input_report_len: h.input_report_len,
                    output_report_len: h.output_report_len,
                    feature_report_len: h.feature_report_len,
                    input_report_ids: h.input_report_ids.clone(),
                    output_report_ids: h.output_report_ids.clone(),
                    bt_service_uuid: h.bt_service_uuid.clone(),
                    matched_driver: matched_drv,
                    protocol_hint: hint,
                });
            }
        }
        let vid_pid = match (dev.vid, dev.pid) {
            (Some(v), Some(p)) => Some(format!("{v:04X}:{p:04X}")),
            _ => dev
                .usb_pnp
                .as_ref()
                .map(|p| format!("{:04X}:{:04X}", p.vid, p.pid)),
        };
        let matched_driver = dev
            .capabilities
            .as_ref()
            .filter(|c| !c.is_software_eq)
            .map(|c| c.driver_id.clone());
        let protocol_hint = matched_ifaces
            .first()
            .map(|i| i.protocol_hint.clone())
            .unwrap_or_else(|| {
                if let Some(ref pnp) = dev.usb_pnp {
                    if matches!(pnp.vid, 0x2FC6 | 0x20B1 | 0x26B6) {
                        "USB audio device (may need built-in libusb0 EP0 filter)".to_string()
                    } else {
                        "No vendor HID/BLE/SPP control interface exposed".to_string()
                    }
                } else {
                    "System / Bluetooth endpoint without matched control channel".to_string()
                }
            });
        reports.push(InspectedDeviceReport {
            device_name: dev.name.clone(),
            vid_pid,
            matched_driver,
            peq_bands: dev.capabilities.as_ref().map_or(0, |c| c.peq_bands),
            interfaces: matched_ifaces,
            protocol_hint,
        });
    }
    reports
}

fn sanitize_markdown_cell(text: &str) -> String {
    let cleaned = sanitize_log_line(text);
    cleaned
        .replace(['\r', '\n'], " ")
        .replace('|', "\\|")
}

/// Formats a sanitized GitHub `device-request.yml`-compatible Markdown report.
pub fn format_device_request_markdown(report: &InspectedDeviceReport) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let safe_name = sanitize_markdown_cell(&report.device_name).replace('`', "'");
    let _ = writeln!(out, "### AudioFlow Device Inspection Report");
    let _ = writeln!(out, "- **AudioFlow Version**: `{}`", crate::APP_VERSION);
    let _ = writeln!(out, "- **Device Name**: `{safe_name}`");
    let _ = writeln!(
        out,
        "- **USB VID:PID**: `{}`",
        report.vid_pid.as_deref().unwrap_or("N/A")
    );
    let _ = writeln!(
        out,
        "- **Matched Driver**: `{}`",
        report.matched_driver.as_deref().unwrap_or("None")
    );
    let _ = writeln!(
        out,
        "- **Protocol Hint**: {}",
        sanitize_markdown_cell(&report.protocol_hint)
    );
    if !report.interfaces.is_empty() {
        let _ = writeln!(out, "\n#### Control Interfaces ({})", report.interfaces.len());
        let _ = writeln!(
            out,
            "| Transport | VID:PID | UsagePage:Usage | In/Out/Feat (B) | Report IDs (Out) | Hint |"
        );
        let _ = writeln!(out, "|---|---|---|---|---|---|");
        for iface in &report.interfaces {
            let rids = if iface.output_report_ids.is_empty() {
                "—".to_string()
            } else {
                iface
                    .output_report_ids
                    .iter()
                    .map(|r| format!("0x{r:02X}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let _ = writeln!(
                out,
                "| {} | `{:04X}:{:04X}` | `0x{:04X}:0x{:04X}` | `{}/{}/{}` | {} | {} |",
                sanitize_markdown_cell(&iface.transport),
                iface.vid,
                iface.pid,
                iface.usage_page,
                iface.usage,
                iface.input_report_len,
                iface.output_report_len,
                iface.feature_report_len,
                rids,
                sanitize_markdown_cell(&iface.protocol_hint)
            );
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyCheckStatus {
    Pass,
    Fail,
    Skip,
}

#[derive(Debug, Clone)]
pub struct HardwareVerifyCheck {
    pub name: String,
    pub status: VerifyCheckStatus,
    pub duration_ms: u64,
    pub detail: String,
}

#[derive(Debug, Clone)]
pub struct HardwareVerificationReport {
    pub device_name: String,
    pub vid_pid: String,
    pub driver_id: String,
    pub firmware_version: Option<String>,
    pub checks: Vec<HardwareVerifyCheck>,
}

/// Runs a safe, non-destructive verification suite against a connected hardware DAC:
/// descriptor/capabilities, double state-readback consistency, live control snapshot,
/// and non-destructive RAM roundtrip (zero flash wear, zero audible disruption).
pub fn run_hardware_verification(
    state: &AppState,
    endpoint_id: &str,
) -> Result<HardwareVerificationReport, String> {
    let (_topology, endpoint_lock) = state.device_io.begin_endpoint(endpoint_id);
    let _endpoint_guard = lock_unpoison(&endpoint_lock);
    let dev = lock_unpoison(&state.devices)
        .iter()
        .find(|d| d.endpoint_id == endpoint_id)
        .cloned()
        .ok_or_else(|| "Device not found".to_string())?;
    let resolved = state.resolve_driver(endpoint_id)?;
    let lock = state.registry.device_lock(&resolved.hid_path);
    let _g = lock_unpoison(&lock);

    let vid_pid = match (dev.vid, dev.pid) {
        (Some(v), Some(p)) => format!("{v:04X}:{p:04X}"),
        _ => "N/A".to_string(),
    };
    let mut checks = Vec::new();
    let mut fw_version = dev
        .hardware
        .as_ref()
        .and_then(|h| h.firmware_version.clone());
    let mut fresh_hw_state: Option<crate::model::HardwareState> = None;

    // 1. Descriptor & capabilities check
    checks.push(HardwareVerifyCheck {
        name: "Driver & Capabilities".to_string(),
        status: VerifyCheckStatus::Pass,
        duration_ms: 0,
        detail: format!(
            "driver={} peq_bands={} ram_preview={} instant_commit={} write_only={}",
            resolved.caps.driver_id,
            resolved.caps.peq_bands,
            resolved.caps.supports_ram_preview,
            resolved.caps.instant_commit,
            resolved.caps.write_only
        ),
    });

    // 2. State readback consistency (two back-to-back reads)
    if resolved.caps.write_only {
        checks.push(HardwareVerifyCheck {
            name: "State Readback Consistency".to_string(),
            status: VerifyCheckStatus::Skip,
            duration_ms: 0,
            detail: "Driver is write-only".to_string(),
        });
    } else {
        let t0 = Instant::now();
        match resolved.driver.read_state(&resolved.hid_path, &resolved.caps) {
            Ok(first) => {
                if first.firmware_version.is_some() {
                    fw_version = first.firmware_version.clone();
                }
                match resolved.driver.read_state(&resolved.hid_path, &resolved.caps) {
                    Ok(second) => {
                        let ms = t0.elapsed().as_millis() as u64;
                        let consistent = hardware_states_match_for_sync(&first, &second);
                        checks.push(HardwareVerifyCheck {
                            name: "State Readback Consistency".to_string(),
                            status: if consistent {
                                VerifyCheckStatus::Pass
                            } else {
                                VerifyCheckStatus::Fail
                            },
                            duration_ms: ms,
                            detail: if consistent {
                                format!(
                                    "2x read_state matched (slot={} bands={} enabled={})",
                                    first.peq_slot,
                                    first.bands.len(),
                                    first.peq_enabled
                                )
                            } else {
                                "Two consecutive read_state snapshots differed".to_string()
                            },
                        });
                        if consistent {
                            fresh_hw_state = Some(second);
                        }
                    }
                    Err(e) => {
                        checks.push(HardwareVerifyCheck {
                            name: "State Readback Consistency".to_string(),
                            status: VerifyCheckStatus::Fail,
                            duration_ms: t0.elapsed().as_millis() as u64,
                            detail: format!(
                                "2nd read_state failed: {}",
                                sanitize_log_line(&e)
                            ),
                        });
                    }
                }
            }
            Err(e) => {
                checks.push(HardwareVerifyCheck {
                    name: "State Readback Consistency".to_string(),
                    status: VerifyCheckStatus::Fail,
                    duration_ms: t0.elapsed().as_millis() as u64,
                    detail: format!("read_state failed: {}", sanitize_log_line(&e)),
                });
            }
        }
    }

    // 3. Fast live controls snapshot
    if resolved.caps.write_only {
        checks.push(HardwareVerifyCheck {
            name: "Live Controls Snapshot".to_string(),
            status: VerifyCheckStatus::Skip,
            duration_ms: 0,
            detail: "Driver is write-only".to_string(),
        });
    } else {
        let t0 = Instant::now();
        let snap = resolved
            .driver
            .read_live_controls_snapshot(&resolved.hid_path, &resolved.caps);
        let ms = t0.elapsed().as_millis() as u64;
        checks.push(HardwareVerifyCheck {
            name: "Live Controls Snapshot".to_string(),
            status: if snap.is_some() {
                VerifyCheckStatus::Pass
            } else {
                VerifyCheckStatus::Fail
            },
            duration_ms: ms,
            detail: if let Some(patch) = snap {
                format!(
                    "gain={:?} filter={:?} work={:?} extras={}",
                    patch.gain_mode,
                    patch.dac_filter,
                    patch.dac_work_mode,
                    patch.extra_values.len()
                )
            } else {
                "read_live_controls_snapshot returned None".to_string()
            },
        });
    }

    // 4. Non-destructive PEQ RAM roundtrip (re-applies fresh live curve without flash wear).
    //    Strictly skipped on `instant_commit` DACs (whose RAM writes commit straight to
    //    flash/EEPROM) and when PEQ is currently OFF (avoiding un-bypassing stashed EQ).
    if resolved.caps.peq_bands > 0
        && !resolved.caps.uses_soft_eq_peq()
        && resolved.caps.supports_ram_preview
        && !resolved.caps.instant_commit
        && !resolved.caps.write_only
    {
        if let Some(hw) = fresh_hw_state.as_ref() {
            if !hw.peq_enabled {
                checks.push(HardwareVerifyCheck {
                    name: "Safe PEQ RAM Write (No Flash Wear)".to_string(),
                    status: VerifyCheckStatus::Skip,
                    duration_ms: 0,
                    detail: "Skipped while PEQ is disabled (avoids altering bypass state)"
                        .to_string(),
                });
            } else {
                let t0 = Instant::now();
                let res = if hw.dual_channel_peq
                    && !hw.bands_right.is_empty()
                    && resolved.caps.supports_dual_channel_peq()
                {
                    resolved.driver.apply_dual_peq_ram(
                        &resolved.hid_path,
                        hw.peq_slot,
                        hw.global_gain_db,
                        &hw.bands,
                        &hw.bands_right,
                    )
                } else {
                    resolved.driver.apply_peq_ram(
                        &resolved.hid_path,
                        hw.peq_slot,
                        hw.global_gain_db,
                        &hw.bands,
                    )
                };
                let ms = t0.elapsed().as_millis() as u64;
                checks.push(HardwareVerifyCheck {
                    name: "Safe PEQ RAM Write (No Flash Wear)".to_string(),
                    status: if res.is_ok() {
                        VerifyCheckStatus::Pass
                    } else {
                        VerifyCheckStatus::Fail
                    },
                    duration_ms: ms,
                    detail: match res {
                        Ok(()) => format!("Re-applied {} bands to RAM cleanly", hw.bands.len()),
                        Err(e) => format!("RAM write failed: {}", sanitize_log_line(&e)),
                    },
                });
            }
        } else {
            checks.push(HardwareVerifyCheck {
                name: "Safe PEQ RAM Write (No Flash Wear)".to_string(),
                status: VerifyCheckStatus::Skip,
                duration_ms: 0,
                detail: "Skipped (no consistent fresh read_state baseline)".to_string(),
            });
        }
    } else {
        checks.push(HardwareVerifyCheck {
            name: "Safe PEQ RAM Write (No Flash Wear)".to_string(),
            status: VerifyCheckStatus::Skip,
            duration_ms: 0,
            detail: "Skipped (0-band / Soft EQ / instant-commit / write-only / no RAM preview)"
                .to_string(),
        });
    }

    Ok(HardwareVerificationReport {
        device_name: dev.name,
        vid_pid,
        driver_id: resolved.caps.driver_id,
        firmware_version: fw_version,
        checks,
    })
}

/// Formats a GitHub `hardware-verification.yml`-ready Markdown report including manual checklists.
pub fn format_hardware_verification_markdown(
    report: &HardwareVerificationReport,
    manual_gain_ok: bool,
    manual_filter_ok: bool,
    manual_peq_ok: bool,
    manual_led_ok: bool,
) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let safe_name = sanitize_markdown_cell(&report.device_name).replace('`', "'");
    let _ = writeln!(out, "### AudioFlow Hardware Verification Report");
    let _ = writeln!(out, "- **AudioFlow Version**: `{}`", crate::APP_VERSION);
    let _ = writeln!(out, "- **Device**: `{safe_name}` (`{}`)", report.vid_pid);
    let _ = writeln!(out, "- **Driver**: `{}`", report.driver_id);
    if let Some(ref fw) = report.firmware_version {
        let safe_fw = sanitize_markdown_cell(fw).replace('`', "'");
        let _ = writeln!(out, "- **Firmware**: `{safe_fw}`");
    }
    let _ = writeln!(out, "\n#### Automated Checks");
    let _ = writeln!(out, "| Check | Status | Latency | Detail |");
    let _ = writeln!(out, "|---|---|---|---|");
    for c in &report.checks {
        let st = match c.status {
            VerifyCheckStatus::Pass => "PASS",
            VerifyCheckStatus::Fail => "FAIL",
            VerifyCheckStatus::Skip => "SKIP",
        };
        let _ = writeln!(
            out,
            "| {} | **{}** | {} ms | {} |",
            sanitize_markdown_cell(&c.name),
            st,
            c.duration_ms,
            sanitize_markdown_cell(&c.detail)
        );
    }
    let _ = writeln!(out, "\n#### Manual Hardware Confirmation");
    let _ = writeln!(out, "- [{}] Gain mode / Amp switch audible & synced", if manual_gain_ok { "x" } else { " " });
    let _ = writeln!(out, "- [{}] DAC filter / extra hardware controls respond", if manual_filter_ok { "x" } else { " " });
    let _ = writeln!(out, "- [{}] PEQ curve adjustment & toggle audible", if manual_peq_ok { "x" } else { " " });
    let _ = writeln!(out, "- [{}] LED / display switch responds", if manual_led_ok { "x" } else { " " });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AppDiagnostics, DeviceArtworkKind, UnifiedDevice};

    #[test]
    fn log_sanitizer_redacts_paths_and_guids_of_removed_devices() {
        let line = r#"probe \\?\hid#vid_1234&pid_5678#serial-998877 C:\Users\alice\AppData\Local\AudioFlow {11111111-1111-1111-1111-111111111111}"#;
        let sanitized = sanitize_log_line(line);
        assert!(!sanitized.contains("serial-998877"));
        assert!(!sanitized.contains("alice"));
        assert!(!sanitized.contains("11111111-1111"));
        assert!(sanitized.contains("<device-path>"));
        assert!(sanitized.contains("<user>"));
        assert!(sanitized.contains("{guid}"));
    }

    #[test]
    fn log_sanitizer_handles_malformed_user_paths() {
        // Doubled separators (escaped logs) must still redact the user name.
        assert!(!sanitize_log_line(r"C:\\Users\\alice\\AppData").contains("alice"));
        // Empty user segment and a trailing marker must not panic or slice
        // past the end of the line.
        assert!(!sanitize_log_line(r"C:\Users\\secret").contains("secret"));
        let _ = sanitize_log_line(r"C:\Users\\");
        let _ = sanitize_log_line(r"C:\Users\");
    }

    #[test]
    fn log_sanitizer_covers_case_slashes_bare_guids_and_usb_paths() {
        let line = "path=c:/USERS/Bob/AppData id=11111111-1111-1111-1111-111111111111 dev=USB\\VID_1234&PID_5678\\SER99";
        let sanitized = sanitize_log_line(line);
        assert!(!sanitized.contains("Bob"), "{sanitized}");
        assert!(!sanitized.contains("11111111-1111"), "{sanitized}");
        assert!(!sanitized.contains("SER99"), "{sanitized}");
        assert!(sanitized.contains("<user>"), "{sanitized}");
        assert!(sanitized.contains("<guid>"), "{sanitized}");
        assert!(sanitized.contains("<device-path>"), "{sanitized}");
    }

    #[test]
    fn support_copy_removes_device_identifiers_and_user_paths_from_logs() {
        let serial = "DAC-SERIAL-8472";
        let endpoint = r"\\?\SWD#MMDEVAPI#{private-endpoint}";
        let hid_path = r"\\?\hid#vid_1234&pid_5678#instance-998877";
        let data_dir = r"C:\Users\private-owner\AppData\Roaming\AudioFlow";
        let diagnostics = AppDiagnostics {
            app_version: "0.5.0".into(),
            data_dir: data_dir.into(),
            single_instance_active: false,
            supported_drivers: Vec::new(),
            devices: vec![UnifiedDevice {
                device_key: format!("1234:5678:{serial}"),
                endpoint_id: endpoint.into(),
                name: "Test DAC".into(),
                is_default: true,
                volume: 0.5,
                muted: false,
                volume_known: true,
                current_format: None,
                supported_formats: Vec::new(),
                vid: Some(0x1234),
                pid: Some(0x5678),
                manufacturer: None,
                product: Some("Test DAC".into()),
                serial: Some(serial.into()),
                hid_path: Some(hid_path.into()),
                capabilities: None,
                hardware: None,
                soft_eq_status: None,
                art_kind: DeviceArtworkKind::Unknown,
                legacy_image_name: None,
                usb_pnp: None,
                container_id: None,
            }],
            recent_logs: vec![format!(
                "read failed endpoint={endpoint} hid={hid_path} config={data_dir}"
            )],
        };

        let report = diagnostics_report_json(&diagnostics);
        assert!(!report.contains(serial));
        assert!(!report.contains(endpoint));
        assert!(!report.contains(hid_path));
        assert!(!report.contains(data_dir));
        assert!(report.contains("<redacted>"));
        assert!(report.contains("Test DAC"));
        assert_eq!(
            diagnostics.devices[0].serial.as_deref(),
            Some("DAC-SERIAL-8472")
        );
    }
}
