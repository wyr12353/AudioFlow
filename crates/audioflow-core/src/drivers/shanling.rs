use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Mutex;
#[cfg(windows)]
use std::thread;
#[cfg(windows)]
use std::time::{Duration, Instant};

use serde_json::{Map, Number, Value};

use crate::drivers::{DacDriver, HidDeviceInfo};
use crate::model::{
    default_band_freq, default_peq_band, DacFilter, DacWorkMode, DriverCapabilities,
    ExtraControlSpec, FilterType, GainMode, HardwareState, PeqBand, WorkModeLabels,
};
use crate::state::lock_unpoison;

// Shanling C-Gen (EH50 / P1) HID protocol constants (see reverse-engineering/protocols/shanling/SHANLING_PROTOCOL.md §2–§3).
// Never touch the firmware upgrade channel (HidUpdateProtocol, INPUT_REPORT_ID = 2).
const REPORT_ID_OUT: u8 = 0x01;
const REPORT_ID_PARAM: u8 = 0x03;
const PACKET_HEAD1: u8 = 0x55;
const PACKET_HEAD0: u8 = 0xAA;
const DIR_OUT: u8 = 0x01;
const DIR_IN: u8 = 0x02;
const PARAM_FRAME_TYPE: u8 = 0x10;
const PARAM_FRAME_LEN: usize = 41;

const PARAM_CMD_VOLUME: u8 = 1;
const PARAM_CMD_GAIN: u8 = 2;
const PARAM_CMD_FILTER: u8 = 3;
const PARAM_CMD_BALANCE: u8 = 4;
const PARAM_CMD_LED: u8 = 21;
const PARAM_CMD_READ: u8 = 255;

const MSG_TYPE_SET_NODE: u8 = 17;
const MSG_TYPE_GET_GRAPH: u8 = 18;

const SUBTYPE_GRAPH_SNAPSHOT: u8 = 0x91; // 145
const SUBTYPE_SET_RESULT: u8 = 0x92; // 146

const FRAME_SIZE: usize = 64;
const HEADER_LEN: usize = 19;
const MAX_CHUNK_LEN: usize = 43; // 19 + 43 + 2 (CRC16) == 64
const MAX_ASSEMBLER_BYTES: usize = 256 * 1024;
const MAX_CBOR_DEPTH: usize = 32;

const DEFAULT_BAND_COUNT: u8 = 31;
const DEFAULT_GAIN_MIN: f32 = -12.0;
const DEFAULT_GAIN_MAX: f32 = 12.0;
const DEFAULT_Q_MAX: f32 = 10.0;

#[cfg(windows)]
const CODE_BUSY_RETRY: i64 = 7;
#[cfg(windows)]
const MAX_BUSY_RETRIES: usize = 3;

/// Dedicated P1-only VID:PIDs (`P1UsbController.scanTargetDevice`).
/// Note: shared XMOS `20B1:301F` is used by 10+ Shanling/ONIX models (`EH50`, `YBA P1`,
/// `EH3`, `H0`, `H2`, `H5`, `H7`, `ONIX XP1`, `ONIX XP10`, `EH2`, `UA1s`) and MUST be
/// gated by USB product name so C-Gen never hijacks B-Gen / A-Gen / OTA-only models.
const DEDICATED_P1_VID_PIDS: &[(u16, u16)] = &[
    (0x2E3C, 0x5745),
    (0x2E3C, 0x5746),
];
pub const SHANLING_XMOS_VID: u16 = 0x20B1;
pub const SHANLING_SHARED_PID: u16 = 0x301F;

#[derive(Debug, Clone)]
struct EqLimits {
    freq_min: f32,
    freq_max: f32,
    gain_min: f32,
    gain_max: f32,
    q_min: f32,
    q_max: f32,
}

impl Default for EqLimits {
    fn default() -> Self {
        Self {
            freq_min: 20.0,
            freq_max: 20_000.0,
            gain_min: DEFAULT_GAIN_MIN,
            gain_max: DEFAULT_GAIN_MAX,
            q_min: 0.1,
            q_max: DEFAULT_Q_MAX,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct DeviceCache {
    is_eh50: bool,
    output_mode: u8,
    limits: EqLimits,
    peq_enabled: Option<bool>,
    bands: Vec<PeqBand>,
}

pub struct ShanlingDriver {
    seq: AtomicU16,
    cache: Mutex<HashMap<String, DeviceCache>>,
}

impl ShanlingDriver {
    pub fn new() -> Self {
        Self {
            seq: AtomicU16::new(1),
            cache: Mutex::new(HashMap::new()),
        }
    }

    fn next_seq(&self) -> u16 {
        let s = self.seq.fetch_add(1, Ordering::Relaxed);
        if s == 0 {
            self.seq.fetch_add(1, Ordering::Relaxed)
        } else {
            s
        }
    }

    #[cfg(windows)]
    fn write_param_command(
        ch: &crate::drivers::win_hid::HidChannel,
        cmd: u8,
        value: u8,
    ) -> Result<(), String> {
        let frame = build_param_frame(cmd, value);
        let len = ch.output_len.max(PARAM_FRAME_LEN);
        if len == PARAM_FRAME_LEN {
            ch.write_report(&frame, 1500)
        } else {
            let mut padded = vec![0u8; len];
            padded[..PARAM_FRAME_LEN].copy_from_slice(&frame);
            ch.write_report(&padded, 1500)
        }
    }

    #[cfg(windows)]
    fn query_param_group(
        ch: &crate::drivers::win_hid::HidChannel,
        group: u8,
        timeout_ms: u64,
    ) -> Result<Vec<u8>, String> {
        Self::write_param_command(ch, PARAM_CMD_READ, group)?;
        let expected_type = 32u8.saturating_add(group);
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            let remain = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(25, 200) as u32;
            match ch.read_input_vec(remain) {
                Ok(pkt) => {
                    if let Some(ShanlingInPacket::ParamGroup { group: g, .. }) =
                        demux_in_packet(&pkt)
                    {
                        if 32u8.saturating_add(g) == expected_type {
                            return Ok(pkt);
                        }
                    }
                }
                Err(_) => continue,
            }
        }
        Err(format!("Timed out reading Shanling param group {group}"))
    }

    #[cfg(windows)]
    fn write_text_frames(
        &self,
        ch: &crate::drivers::win_hid::HidChannel,
        text: &str,
        msg_type: u8,
    ) -> Result<(), String> {
        let seq = if msg_type == MSG_TYPE_GET_GRAPH {
            0
        } else {
            self.next_seq()
        };
        let frames = build_out_frames(text, msg_type, seq);
        for frame in &frames {
            let len = ch.output_len.max(FRAME_SIZE);
            if len == FRAME_SIZE {
                ch.write_report(frame, 1500)?;
            } else {
                let mut padded = vec![0u8; len];
                padded[..FRAME_SIZE].copy_from_slice(frame);
                ch.write_report(&padded, 1500)?;
            }
            if frames.len() > 1 {
                thread::sleep(Duration::from_millis(4));
            }
        }
        Ok(())
    }

    #[cfg(windows)]
    fn read_cbor_response(
        ch: &crate::drivers::win_hid::HidChannel,
        expected_sub_type: u8,
        timeout_ms: u64,
    ) -> Result<Value, String> {
        let mut assembler = ShanlingAssembler::new();
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            let remain = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(25, 250) as u32;
            match ch.read_input_vec(remain) {
                Ok(pkt) => {
                    if let Some((sub_type, payload)) = assembler.feed_packet(&pkt) {
                        if sub_type == expected_sub_type {
                            return decode_cbor_to_json(&payload);
                        }
                    }
                }
                Err(_) => continue,
            }
        }
        Err(format!(
            "Timed out waiting for Shanling HID response (subType 0x{expected_sub_type:02X})"
        ))
    }

    /// Sends one `SET_NODE` command serially, awaits `SET_RESULT` (0x92), verifies `ok` & `applied`,
    /// and retries up to 3 times on `CODE_BUSY_RETRY` (7) per §2.9.
    #[cfg(windows)]
    fn send_set_node_checked(
        &self,
        ch: &crate::drivers::win_hid::HidChannel,
        cmd: &str,
        expect_applied_key: Option<&str>,
    ) -> Result<(), String> {
        for attempt in 0..=MAX_BUSY_RETRIES {
            self.write_text_frames(ch, cmd, MSG_TYPE_SET_NODE)?;
            match Self::read_cbor_response(ch, SUBTYPE_SET_RESULT, 900) {
                Ok(val) => {
                    let res = parse_set_result(&val);
                    if res.ok {
                        if let Some(key) = expect_applied_key {
                            if let Some(applied) = res.applied {
                                if applied.is_empty() {
                                    return Err(format!(
                                        "Shanling device acknowledged `{cmd}` but applied no parameters (expected `{key}`)"
                                    ));
                                }
                            }
                        }
                        return Ok(());
                    }
                    if res.code == CODE_BUSY_RETRY && attempt < MAX_BUSY_RETRIES {
                        thread::sleep(Duration::from_millis(45));
                        continue;
                    }
                    return Err(format!(
                        "Shanling `{cmd}` rejected: {} (code {}){}",
                        status_code_name(res.code),
                        res.code,
                        res.detail
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .map(|d| format!(" — {d}"))
                            .unwrap_or_default()
                    ));
                }
                Err(_) => {
                    // Per §2.9: ACK timeout logs/moves on instead of deadlocking subsequent commands
                    if attempt == 0 {
                        return Ok(());
                    }
                }
            }
        }
        Err(format!("Shanling `{cmd}` failed after busy retries"))
    }
}

impl DacDriver for ShanlingDriver {
    fn id(&self) -> &'static str {
        "shanling"
    }

    fn display_name(&self) -> &'static str {
        "Shanling (P1 / EH50)"
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        // Ignore standard keyboard/mouse (0x01) and consumer media-key (0x0C) HID collections.
        if matches!(hid.usage_page, 0x0001 | 0x000C) {
            return None;
        }
        // Control interface uses 64-byte HID reports (allow 0 when descriptor caps are unavailable in unit tests).
        if hid.output_report_len > 0 && hid.output_report_len < FRAME_SIZE as u16 {
            return None;
        }

        let product_lc = hid.product.as_deref().unwrap_or("").to_ascii_lowercase();
        let is_eh50 = product_lc.starts_with("shanling eh50");
        let is_yba_p1 = product_lc.starts_with("yba p1");
        let is_dedicated_p1 = DEDICATED_P1_VID_PIDS.contains(&(hid.vid, hid.pid));
        let is_shared_cgen =
            hid.vid == SHANLING_XMOS_VID && hid.pid == SHANLING_SHARED_PID && (is_eh50 || is_yba_p1);
        if !is_dedicated_p1 && !is_shared_cgen {
            return None;
        }

        let label = if is_eh50 {
            "Shanling EH50 (31B PEQ + HW · Beta)".to_string()
        } else {
            "Shanling P1 HID (31B PEQ + HW · Beta)".to_string()
        };

        // Order must follow the device index, not the enum order — see `encode_shanling_filter`.
        let dac_filters = if is_eh50 {
            vec![
                DacFilter::FastLL,
                DacFilter::SlowLL,
                DacFilter::FastPC,
                DacFilter::SlowPC,
            ]
        } else {
            vec![DacFilter::NonOS, DacFilter::FastLL]
        };

        lock_unpoison(&self.cache)
            .entry(hid.path.to_ascii_lowercase())
            .or_default()
            .is_eh50 = is_eh50;

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some(label),
            peq_bands: DEFAULT_BAND_COUNT,
            peq_gain_min: DEFAULT_GAIN_MIN,
            peq_gain_max: DEFAULT_GAIN_MAX,
            peq_q_max: Some(DEFAULT_Q_MAX),
            shelf_q_is_slope: false,
            peq_uses_soft_eq: false,
            filter_types: vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::HSQ,
                FilterType::LP,
                FilterType::HP,
            ],
            supports_ram_preview: true,
            has_peq_toggle: true,
            has_global_gain: false,
            global_gain_range_db: None,
            has_gain_mode: true,
            has_medium_gain: true,
            has_dac_filter: true,
            dac_filters,
            has_dac_work_mode: false,
            dac_work_mode_labels: None,
            has_dac_balance: true,
            balance_max: Some(12),
            has_mic_gain: false,
            has_led_switch: true,
            has_dre_switch: false,
            has_depop_switch: false,
            peq_slots: Vec::new(),
            extra_controls: vec![ExtraControlSpec::hw_volume(0, 100, 1, 1.0, "")],
            is_software_eq: false,
            write_only: false,
            instant_commit: true,
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        let key = path.to_ascii_lowercase();
        let is_eh50 = lock_unpoison(&self.cache)
            .get(&key)
            .map(|c| c.is_eh50)
            .unwrap_or_else(|| {
                caps.scheme_label
                    .as_deref()
                    .map(|s| s.contains("EH50"))
                    .unwrap_or(false)
            });

        self.write_text_frames(&ch, "GET_GRAPH GRP=all META=1 EDGE=1", MSG_TYPE_GET_GRAPH)?;
        let snapshot = Self::read_cbor_response(&ch, SUBTYPE_GRAPH_SNAPSHOT, 2200)?;
        let (mut hw, limits) = parse_graph_snapshot(&snapshot, caps.peq_bands as usize);

        // §2.10: Query binary parameter groups (group 3 = outputMode, group 1 = vol/gain/filter/bal, group 2 = LED)
        let output_mode = Self::query_param_group(&ch, 3, 400)
            .ok()
            .and_then(|pkt| pkt.get(4).copied())
            .unwrap_or(0);

        if let Ok(g1) = Self::query_param_group(&ch, 1, 450) {
            if let Some(p1) = parse_param_group1(&g1, is_eh50) {
                // EH50 gain gating: only headphone output (outputMode == 0) allows gain adjustment
                hw.gain_mode = if is_eh50 && output_mode != 0 {
                    None
                } else {
                    Some(p1.gain_mode)
                };
                hw.dac_filter = Some(p1.dac_filter);
                hw.dac_balance = Some(p1.dac_balance);
                hw.extra_values.insert("hw_volume".to_string(), i32::from(p1.volume));
            }
        }

        if let Ok(g2) = Self::query_param_group(&ch, 2, 400) {
            if let Some(&led_byte) = g2.get(6) {
                hw.led_enabled = Some(led_byte != 0);
            }
        }

        lock_unpoison(&self.cache).insert(
            key,
            DeviceCache {
                is_eh50,
                output_mode,
                limits,
                peq_enabled: Some(hw.peq_enabled),
                bands: hw.bands.clone(),
            },
        );
        Ok(hw)
    }

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("Shanling HID requires Windows".to_string())
    }

    #[cfg(windows)]
    fn apply_peq_ram(
        &self,
        path: &str,
        _slot: u8,
        _global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        let key = path.to_ascii_lowercase();
        let (limits, prev_bands) = {
            let guard = lock_unpoison(&self.cache);
            match guard.get(&key) {
                Some(c) => (c.limits.clone(), c.bands.clone()),
                None => (EqLimits::default(), Vec::new()),
            }
        };

        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        let mut next_cached = if prev_bands.len() == bands.len() {
            prev_bands.clone()
        } else {
            bands.to_vec()
        };

        for (idx, band) in bands.iter().enumerate() {
            let changed = prev_bands
                .get(idx)
                .map(|old| !bands_wire_equal(old, band, &limits))
                .unwrap_or(true);
            if !changed {
                continue;
            }
            let cmd = format_set_band_command(band, &limits);
            self.send_set_node_checked(&ch, &cmd, Some("I"))?;
            if let Some(slot_ref) = next_cached.get_mut(idx) {
                *slot_ref = band.clone();
            }
        }

        let mut guard = lock_unpoison(&self.cache);
        let entry = guard.entry(key).or_default();
        entry.bands = next_cached;
        Ok(())
    }

    #[cfg(not(windows))]
    fn apply_peq_ram(
        &self,
        _path: &str,
        _slot: u8,
        _global_gain_db: f32,
        _bands: &[PeqBand],
    ) -> Result<(), String> {
        Err("Shanling HID requires Windows".to_string())
    }

    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        // §2.9: P1/EH50 has no separate SAVE/COMMIT command; each SET_NODE applies & persists.
        // Only issue the node enable toggle if it differs from the cached device state.
        let cached_enabled = lock_unpoison(&self.cache)
            .get(&path.to_ascii_lowercase())
            .and_then(|c| c.peq_enabled);
        if cached_enabled != Some(enabled) {
            self.set_peq_enabled(path, slot, enabled)?;
        }
        Ok(())
    }

    #[cfg(windows)]
    fn set_peq_enabled(&self, path: &str, _slot: u8, enabled: bool) -> Result<(), String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        let cmd = format!("SET_NODE ID=uac_peq E={}", if enabled { 1 } else { 0 });
        self.send_set_node_checked(&ch, &cmd, Some("E"))?;
        let mut guard = lock_unpoison(&self.cache);
        let entry = guard.entry(path.to_ascii_lowercase()).or_default();
        entry.peq_enabled = Some(enabled);
        Ok(())
    }

    #[cfg(not(windows))]
    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("Shanling HID requires Windows".to_string())
    }

    #[cfg(windows)]
    fn set_gain_mode(&self, path: &str, mode: GainMode) -> Result<(), String> {
        let (is_eh50, output_mode) = lock_unpoison(&self.cache)
            .get(&path.to_ascii_lowercase())
            .map(|c| (c.is_eh50, c.output_mode))
            .unwrap_or((false, 0));
        if is_eh50 && output_mode != 0 {
            return Err("EH50 gain adjustment is only available in Headphone Output mode".to_string());
        }
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_param_command(&ch, PARAM_CMD_GAIN, encode_shanling_gain(mode))
    }

    #[cfg(windows)]
    fn set_dac_filter(&self, path: &str, filter: DacFilter) -> Result<(), String> {
        let is_eh50 = lock_unpoison(&self.cache)
            .get(&path.to_ascii_lowercase())
            .map(|c| c.is_eh50)
            .unwrap_or(true);
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_param_command(&ch, PARAM_CMD_FILTER, encode_shanling_filter(filter, is_eh50))
    }

    #[cfg(windows)]
    fn set_dac_balance(&self, path: &str, balance: i8) -> Result<(), String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        let clamped = balance.clamp(-12, 12);
        Self::write_param_command(&ch, PARAM_CMD_BALANCE, clamped as u8)
    }

    #[cfg(windows)]
    fn set_led_enabled(&self, path: &str, enabled: bool) -> Result<(), String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_param_command(&ch, PARAM_CMD_LED, if enabled { 1 } else { 0 })
    }

    #[cfg(windows)]
    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        if key != "hw_volume" {
            return Err(format!("Unsupported Shanling extra control: {key}"));
        }
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_param_command(&ch, PARAM_CMD_VOLUME, value.clamp(0, 100) as u8)
    }
}

/// One's-complement checksum (`sys_check_sum` in §2.3 & §2.10): `~(Σ bytes) & 0xFF`.
pub fn sys_check_sum(bytes: &[u8]) -> u8 {
    !bytes.iter().fold(0u8, |acc, &b| acc.wrapping_add(b))
}

/// Builds a 41-byte Shanling binary parameter command frame (`P1UsbController.sendCommand`, §2.10).
/// Checksum covers `buf[1..40]` (Report ID `0x03` is written to `buf[0]` after computing checksum).
/// P1 / EH50 变体的参数帧（保持原签名，等价于 `build_param_frame_variant(.., P1)`）。
pub fn build_param_frame(cmd: u8, value: u8) -> [u8; PARAM_FRAME_LEN] {
    build_param_frame_variant(cmd, value, ParamVariant::P1)
}

#[derive(Debug, PartialEq, Eq)]
pub enum ShanlingInPacket {
    Ready,
    PeqFrame { sub_type: u8 },
    ParamGroup { group: u8 },
}

/// Classifies Shanling IN HID packets by `data[1..=2]` sync bytes (§2.7 / §2.10) so the PEQ CBOR
/// assembler and parameter reader silently ignore each other's frames.
pub fn demux_in_packet(pkt: &[u8]) -> Option<ShanlingInPacket> {
    if pkt.len() < 4 {
        return None;
    }
    match (pkt[1], pkt[2]) {
        (0x00, 0x00) => Some(ShanlingInPacket::Ready),
        (PACKET_HEAD1, PACKET_HEAD0)
            if pkt[3] == DIR_IN
                && pkt.len() >= HEADER_LEN
                && matches!(pkt[4], SUBTYPE_GRAPH_SNAPSHOT | SUBTYPE_SET_RESULT) =>
        {
            Some(ShanlingInPacket::PeqFrame { sub_type: pkt[4] })
        }
        (PACKET_HEAD0, PACKET_HEAD1) if (32..=36).contains(&pkt[3]) && pkt.len() >= 8 => {
            Some(ShanlingInPacket::ParamGroup { group: pkt[3] - 32 })
        }
        _ => None,
    }
}

pub fn encode_shanling_gain(mode: GainMode) -> u8 {
    match mode {
        GainMode::Low => 0,
        GainMode::Medium => 1,
        GainMode::High => 2,
    }
}

pub fn decode_shanling_gain(raw: u8) -> GainMode {
    match raw {
        1 => GainMode::Medium,
        2 => GainMode::High,
        _ => GainMode::Low,
    }
}

/// EH50 filter index -> name, resolved from the APK string table (§2.10):
///
/// | idx | `eh50_filter*` resource | DacFilter | 理由 |
/// |-----|-------------------------|-----------|------|
/// | 0 | `Minimum phase Fast` | `FastLL` | minimum phase = 无预振铃 = Low Latency |
/// | 1 | `Minimum phase Slow` | `SlowLL` | 同上 |
/// | 2 | `Linear phase Fast`  | `FastPC` | 线性相位 = 群延迟恒定 = Phase Comp |
/// | 3 | `Linear phase Slow`  | `SlowPC` | 同上 |
///
/// 顺序按**设备索引**排，不是枚举声明顺序 —— 最小相位在前，线性相位在后。
/// `LL == 最小相位` 的配对是依据 AudioFlow 自己的文案
/// （"Low Latency" / "Phase Comp"，见 `src/i18n.ts`）推断的，`[未实机验证]`。
pub fn encode_shanling_filter(filter: DacFilter, is_eh50: bool) -> u8 {
    if is_eh50 {
        match filter {
            DacFilter::FastLL => 0,
            DacFilter::SlowLL => 1,
            DacFilter::FastPC => 2,
            // EH50 has no NOS mode; fall back to the linear-phase slow entry.
            DacFilter::SlowPC | DacFilter::NonOS => 3,
        }
    } else {
        match filter {
            DacFilter::NonOS => 0,
            _ => 1,
        }
    }
}

pub fn decode_shanling_filter(raw: u8, is_eh50: bool) -> DacFilter {
    if is_eh50 {
        match raw {
            0 => DacFilter::FastLL,
            1 => DacFilter::SlowLL,
            2 => DacFilter::FastPC,
            _ => DacFilter::SlowPC,
        }
    } else if raw == 0 {
        DacFilter::NonOS
    } else {
        DacFilter::FastLL
    }
}

/// B-Gen (`EH3` / `H0` / `H2` / `H5` / `H7` / `ONIX XP1` / `ONIX XP10`) 8-byte `C7 A3` protocol.
///
/// Verified from `EH3Manager` / `H0Manager` / `H7Manager` (`setInfoType`, `getInfoType`, `usbCallBack`):
/// ```text
/// Query group 1: C7 A3 F0 00 00 00 00 00  -> 8B reply: C7 F0 <vol> <filter> <gain> <bal_l> <bal_r> <extra>
/// Query version: C7 A3 05 00 00 00 00 00  -> 8B reply
/// Write param:   C7 A3 <cmd> <val> 00 00 00 00
/// Write balance: C7 A3 04 <left_steps> <right_steps> 00 00 00
/// ```
/// Write commands: `1`=volume, `2`=filter, `3`=gain, `4`=balance.
pub const BGEN_HEAD0: u8 = 0xC7;
pub const BGEN_HEAD1: u8 = 0xA3;
pub const BGEN_CMD_VOLUME: u8 = 0x01;
pub const BGEN_CMD_FILTER: u8 = 0x02;
pub const BGEN_CMD_GAIN: u8 = 0x03;
pub const BGEN_CMD_BALANCE: u8 = 0x04;
pub const BGEN_CMD_QUERY_G1: u8 = 0xF0;

pub fn build_bgen_query(cmd: u8) -> [u8; 8] {
    [BGEN_HEAD0, BGEN_HEAD1, cmd, 0, 0, 0, 0, 0]
}

pub fn build_bgen_write(cmd: u8, value: u8) -> [u8; 8] {
    [BGEN_HEAD0, BGEN_HEAD1, cmd, value, 0, 0, 0, 0]
}

/// Encodes AudioFlow signed balance (`-12..=12`, negative = favor left, positive = favor right)
/// into `C7 A3 04 <left> <right> 00 00 00` (`EH3Manager`/`H7Manager` `setInfoType(4, ...)`).
pub fn build_bgen_balance(balance: i8) -> [u8; 8] {
    let b = balance.clamp(-12, 12);
    let (left, right) = if b < 0 {
        (b.unsigned_abs(), 0)
    } else {
        (0, b as u8)
    };
    [BGEN_HEAD0, BGEN_HEAD1, BGEN_CMD_BALANCE, left, right, 0, 0, 0]
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BGenGroup1 {
    pub volume: u8,
    pub filter_idx: u8,
    pub gain_raw: u8,
    pub balance: i8,
}

/// Parses an 8-byte `C7 F0` reply (accepting either raw 8B or Windows HID 9B with leading Report ID `0x00`).
pub fn parse_bgen_group1(pkt: &[u8]) -> Option<BGenGroup1> {
    let payload = if pkt.len() >= 8 && pkt[0] == BGEN_HEAD0 && pkt[1] == BGEN_CMD_QUERY_G1 {
        &pkt[..8]
    } else if pkt.len() >= 9 && pkt[0] == 0x00 && pkt[1] == BGEN_HEAD0 && pkt[2] == BGEN_CMD_QUERY_G1 {
        &pkt[1..9]
    } else {
        return None;
    };
    let bal_l = payload[5] as i16;
    let bal_r = payload[6] as i16;
    let balance = (bal_r - bal_l).clamp(-12, 12) as i8;
    Some(BGenGroup1 {
        volume: payload[2],
        filter_idx: payload[3],
        gain_raw: payload[4],
        balance,
    })
}

/// Maps standard 5-filter CS/AKM/ESS index (`0..=4`) to `DacFilter`.
pub fn encode_standard_5filter(filter: DacFilter) -> u8 {
    match filter {
        DacFilter::FastLL => 0,
        DacFilter::SlowLL => 1,
        DacFilter::FastPC => 2,
        DacFilter::SlowPC => 3,
        DacFilter::NonOS => 4,
    }
}

pub fn decode_standard_5filter(idx: u8) -> DacFilter {
    match idx {
        0 => DacFilter::FastLL,
        1 => DacFilter::SlowLL,
        2 => DacFilter::FastPC,
        3 => DacFilter::SlowPC,
        _ => DacFilter::NonOS,
    }
}

fn standard_5filters() -> Vec<DacFilter> {
    vec![
        DacFilter::FastLL,
        DacFilter::SlowLL,
        DacFilter::FastPC,
        DacFilter::SlowPC,
        DacFilter::NonOS,
    ]
}

// ── Shanling Legacy41 HID Driver (UA6 / UA6 II / UA7 / ONIX Beta XI2 / UA1 II) ───────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Legacy41Model {
    Ua6,
    Ua6II,
    Ua7,
    OnixXi2,
    Ua1II,
}

impl Legacy41Model {
    pub fn from_vid_pid(vid: u16, pid: u16) -> Option<Self> {
        match (vid, pid) {
            (0x20B1, 0x303A) => Some(Self::Ua6),
            (0x20B1, 0x3039) => Some(Self::Ua6II),
            (0x20B1, 0x3021) => Some(Self::Ua7),
            (0x26B6, 0x60C1) => Some(Self::OnixXi2),
            (0x20B1, 0x3033) => Some(Self::Ua1II),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ua6 => "Shanling UA6 (HID 41B · HW · Beta)",
            Self::Ua6II => "Shanling UA6 II (HID 41B · HW · Beta)",
            Self::Ua7 => "Shanling UA7 (HID 41B · HW · Beta)",
            Self::OnixXi2 => "ONIX Beta XI2 (HID 41B · HW · Beta)",
            Self::Ua1II => "Shanling UA1 II (HID 41B · HW · Beta)",
        }
    }

    /// True if model supports `cmd=10` (UA6/UA6 II Dual/Single DAC) or `cmd=11` (UA7/XI2 Tube/Transistor).
    pub fn has_work_mode(self) -> bool {
        !matches!(self, Self::Ua1II)
    }

    /// Command byte for `dac_work_mode` (`10` = Dual/Single DAC on UA6/II; `11` = Transistor/Tube on UA7/XI2).
    pub fn work_mode_cmd(self) -> Option<u8> {
        match self {
            Self::Ua6 | Self::Ua6II => Some(10),
            Self::Ua7 | Self::OnixXi2 => Some(11),
            Self::Ua1II => None,
        }
    }

    pub fn has_dre(self) -> bool {
        matches!(self, Self::Ua7 | Self::OnixXi2)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Legacy41Group3 {
    pub work_mode: Option<DacWorkMode>,
    pub dre_enabled: Option<bool>,
}

/// Parses Legacy41 `sendCommand(255, 3)` reply (`pkt[3] == 0x23`):
/// - UA6: `pkt[5] > 0` => Dual DAC (`ClassH`), else Single (`ClassAB`)
/// - UA6 II: `pkt[4] > 0` => Dual DAC (`ClassH`), else Single (`ClassAB`)
/// - UA7 / ONIX XI2: `pkt[6] == 1` => Transistor (`ClassH`), `0` => Tube (`ClassAB`); `pkt[7] == 1` => DRE ON
pub fn parse_legacy41_group3(pkt: &[u8], model: Legacy41Model) -> Option<Legacy41Group3> {
    if !matches!(demux_in_packet(pkt), Some(ShanlingInPacket::ParamGroup { group: 3 })) {
        return None;
    }
    match model {
        Legacy41Model::Ua6 => Some(Legacy41Group3 {
            work_mode: Some(if pkt[5] > 0 { DacWorkMode::ClassH } else { DacWorkMode::ClassAB }),
            dre_enabled: None,
        }),
        Legacy41Model::Ua6II => Some(Legacy41Group3 {
            work_mode: Some(if pkt[4] > 0 { DacWorkMode::ClassH } else { DacWorkMode::ClassAB }),
            dre_enabled: None,
        }),
        Legacy41Model::Ua7 | Legacy41Model::OnixXi2 => Some(Legacy41Group3 {
            work_mode: Some(if pkt[6] == 1 { DacWorkMode::ClassH } else { DacWorkMode::ClassAB }),
            dre_enabled: Some(pkt[7] == 1),
        }),
        Legacy41Model::Ua1II => Some(Legacy41Group3 {
            work_mode: None,
            dre_enabled: None,
        }),
    }
}

pub struct ShanlingLegacy41Driver {
    models: Mutex<HashMap<String, Legacy41Model>>,
}

impl ShanlingLegacy41Driver {
    pub fn new() -> Self {
        Self {
            models: Mutex::new(HashMap::new()),
        }
    }

    fn model_for(&self, path: &str) -> Legacy41Model {
        lock_unpoison(&self.models)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or(Legacy41Model::Ua6)
    }

    #[cfg(windows)]
    fn write_cmd(ch: &crate::drivers::win_hid::HidChannel, cmd: u8, val: u8) -> Result<(), String> {
        let frame = build_param_frame_variant(cmd, val, ParamVariant::Legacy41);
        let len = ch.output_len.max(PARAM_FRAME_LEN);
        let mut buf = vec![0u8; len];
        buf[..PARAM_FRAME_LEN].copy_from_slice(&frame);
        ch.write_report(&buf, 300)
    }

    #[cfg(windows)]
    fn query_group(
        ch: &crate::drivers::win_hid::HidChannel,
        group: u8,
        timeout: Duration,
    ) -> Result<Vec<u8>, String> {
        Self::write_cmd(ch, PARAM_CMD_READ, group)?;
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(15, 80) as u32;
            match ch.read_input_vec(rem) {
                Ok(pkt) => {
                    if matches!(demux_in_packet(&pkt), Some(ShanlingInPacket::ParamGroup { group: g }) if g == group)
                    {
                        return Ok(pkt);
                    }
                }
                Err(_) => continue,
            }
        }
        Err(format!("Timeout waiting for Shanling Legacy41 group {group}"))
    }
}

impl Default for ShanlingLegacy41Driver {
    fn default() -> Self {
        Self::new()
    }
}

impl DacDriver for ShanlingLegacy41Driver {
    fn id(&self) -> &'static str {
        "shanling_legacy41"
    }

    fn display_name(&self) -> &'static str {
        "Shanling / ONIX (HID 41B)"
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if matches!(hid.usage_page, 0x0001 | 0x000C) {
            return None;
        }
        let model = Legacy41Model::from_vid_pid(hid.vid, hid.pid)?;
        if hid.output_report_len > 0 && hid.output_report_len < PARAM_FRAME_LEN as u16 {
            return None;
        }
        if !hid.output_report_ids.is_empty() && !hid.output_report_ids.contains(&REPORT_ID_OUT) {
            return None;
        }

        lock_unpoison(&self.models).insert(hid.path.to_ascii_lowercase(), model);

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some(model.label().to_string()),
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
            dac_filters: standard_5filters(),
            has_dac_work_mode: model.has_work_mode(),
            dac_work_mode_labels: match model {
                Legacy41Model::Ua6 | Legacy41Model::Ua6II => {
                    Some(WorkModeLabels::new("单 DAC", "Single DAC", "双 DAC", "Dual DAC"))
                }
                Legacy41Model::Ua7 | Legacy41Model::OnixXi2 => Some(WorkModeLabels::new(
                    "电子管 (Tube)",
                    "Tube",
                    "晶体管 (Transistor)",
                    "Transistor",
                )),
                Legacy41Model::Ua1II => None,
            },
            has_dac_balance: true,
            balance_max: Some(12),
            has_mic_gain: false,
            has_led_switch: false,
            has_dre_switch: model.has_dre(),
            has_depop_switch: false,
            peq_slots: Vec::new(),
            extra_controls: vec![ExtraControlSpec::hw_volume(0, 100, 1, 1.0, "")],
            is_software_eq: false,
            write_only: false,
            instant_commit: true,
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let model = self.model_for(path);
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;

        let firmware_version = Self::query_group(&ch, 0, Duration::from_millis(300))
            .ok()
            .filter(|p| p.len() >= 7)
            .map(|p| format!("V{}.{}.{}", p[4], p[5], p[6]));

        let g1 = Self::query_group(&ch, 1, Duration::from_millis(400))?;
        let hw_volume = g1[4].min(100);
        let gain_mode = Some(if g1[5] > 0 { GainMode::High } else { GainMode::Low });
        let dac_filter = Some(decode_standard_5filter(g1[6]));
        let dac_balance = Some((g1[7] as i8).clamp(-12, 12));

        let (dac_work_mode, dre_enabled) = if model.has_work_mode() || model.has_dre() {
            Self::query_group(&ch, 3, Duration::from_millis(300))
                .ok()
                .and_then(|p| parse_legacy41_group3(&p, model))
                .map(|g3| (g3.work_mode, g3.dre_enabled))
                .unwrap_or((None, None))
        } else {
            (None, None)
        };

        let mut extra_values = BTreeMap::new();
        extra_values.insert("hw_volume".to_string(), i32::from(hw_volume));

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
            led_enabled: None,
            dre_enabled,
            depop_enabled: None,
            extra_values,
            dual_channel_peq: false,
            bands_right: Vec::new(),
            soft_dsp_extras: Default::default(),
        })
    }

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("Shanling Legacy41 HID requires Windows".to_string())
    }

    fn apply_peq_ram(&self, _path: &str, _slot: u8, _g: f32, _b: &[PeqBand]) -> Result<(), String> {
        Err("This Shanling DAC does not support hardware PEQ".to_string())
    }

    fn commit_peq_flash(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("This Shanling DAC does not support hardware PEQ".to_string())
    }

    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("This Shanling DAC does not support hardware PEQ".to_string())
    }

    #[cfg(windows)]
    fn set_gain_mode(&self, path: &str, mode: GainMode) -> Result<(), String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_cmd(&ch, PARAM_CMD_GAIN, if mode == GainMode::High { 1 } else { 0 })
    }

    #[cfg(windows)]
    fn set_dac_filter(&self, path: &str, filter: DacFilter) -> Result<(), String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_cmd(&ch, PARAM_CMD_FILTER, encode_standard_5filter(filter))
    }

    #[cfg(windows)]
    fn set_dac_work_mode(&self, path: &str, mode: DacWorkMode) -> Result<(), String> {
        let model = self.model_for(path);
        let cmd = model
            .work_mode_cmd()
            .ok_or_else(|| "DAC work mode not supported by this model".to_string())?;
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_cmd(&ch, cmd, if mode == DacWorkMode::ClassH { 1 } else { 0 })
    }

    #[cfg(windows)]
    fn set_dac_balance(&self, path: &str, balance: i8) -> Result<(), String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_cmd(&ch, PARAM_CMD_BALANCE, balance.clamp(-12, 12) as u8)
    }

    #[cfg(windows)]
    fn set_dre_enabled(&self, path: &str, enabled: bool) -> Result<(), String> {
        let model = self.model_for(path);
        if !model.has_dre() {
            return Err("DRE switch is not supported by this model".to_string());
        }
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_cmd(&ch, 21, if enabled { 1 } else { 0 })
    }

    #[cfg(windows)]
    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        if key != "hw_volume" {
            return Err(format!("Unsupported Shanling Legacy41 extra control: {key}"));
        }
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_cmd(&ch, PARAM_CMD_VOLUME, value.clamp(0, 100) as u8)
    }
}

// ── Shanling B-Gen HID Driver (EH3 / H0 / H2 / H5 / H7 / ONIX XP1 / XP10) ────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BGenModel {
    Eh3,
    H0,
    H2,
    H5,
    H7,
    OnixXp1,
    OnixXp10,
}

impl BGenModel {
    pub fn from_vid_pid_product(vid: u16, pid: u16, product: &str) -> Option<Self> {
        if vid != SHANLING_XMOS_VID || pid != SHANLING_SHARED_PID {
            return None;
        }
        let lc = product.trim().to_ascii_lowercase();
        if lc.starts_with("shanling eh3") {
            Some(Self::Eh3)
        } else if lc.starts_with("shanling h0") {
            Some(Self::H0)
        } else if lc.starts_with("shanling h2") {
            Some(Self::H2)
        } else if lc.starts_with("shanling h5") {
            Some(Self::H5)
        } else if lc.starts_with("shanling h7") {
            Some(Self::H7)
        } else if lc.starts_with("onix xp10") {
            Some(Self::OnixXp10)
        } else if lc.starts_with("onix xp1") {
            Some(Self::OnixXp1)
        } else {
            None
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Eh3 => "Shanling EH3 (C7 A3 HID · HW · Beta)",
            Self::H0 => "Shanling H0 (C7 A3 HID · HW · Beta)",
            Self::H2 => "Shanling H2 (C7 A3 HID · HW · Beta)",
            Self::H5 => "Shanling H5 (C7 A3 HID · HW · Beta)",
            Self::H7 => "Shanling H7 (C7 A3 HID · HW · Beta)",
            Self::OnixXp1 => "ONIX XP1 (C7 A3 HID · HW · Beta)",
            Self::OnixXp10 => "ONIX XP10 (C7 A3 HID · HW · Beta)",
        }
    }

    pub fn has_medium_gain(self) -> bool {
        !matches!(self, Self::H2)
    }
}

pub struct ShanlingBGenDriver {
    models: Mutex<HashMap<String, BGenModel>>,
}

impl ShanlingBGenDriver {
    pub fn new() -> Self {
        Self {
            models: Mutex::new(HashMap::new()),
        }
    }

    fn model_for(&self, path: &str) -> BGenModel {
        lock_unpoison(&self.models)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or(BGenModel::Eh3)
    }

    #[cfg(windows)]
    fn write_bgen(ch: &crate::drivers::win_hid::HidChannel, frame: [u8; 8]) -> Result<(), String> {
        ch.send_output_payload(0x00, &frame, 300)
    }
}

impl Default for ShanlingBGenDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl DacDriver for ShanlingBGenDriver {
    fn id(&self) -> &'static str {
        "shanling_bgen"
    }

    fn display_name(&self) -> &'static str {
        "Shanling / ONIX B-Gen (HID C7 A3)"
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if matches!(hid.usage_page, 0x0001 | 0x000C) {
            return None;
        }
        let product = hid.product.as_deref()?;
        let model = BGenModel::from_vid_pid_product(hid.vid, hid.pid, product)?;
        if hid.output_report_len > 0 && hid.output_report_len < 8 {
            return None;
        }

        lock_unpoison(&self.models).insert(hid.path.to_ascii_lowercase(), model);

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some(model.label().to_string()),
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
            has_medium_gain: model.has_medium_gain(),
            has_dac_filter: true,
            dac_filters: standard_5filters(),
            has_dac_work_mode: false,
            dac_work_mode_labels: None,
            has_dac_balance: true,
            balance_max: Some(12),
            has_mic_gain: false,
            has_led_switch: false,
            has_dre_switch: false,
            has_depop_switch: false,
            peq_slots: Vec::new(),
            extra_controls: vec![ExtraControlSpec::hw_volume(0, 100, 1, 1.0, "")],
            is_software_eq: false,
            write_only: false,
            instant_commit: true,
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let model = self.model_for(path);
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;

        Self::write_bgen(&ch, build_bgen_query(BGEN_CMD_QUERY_G1))?;
        let deadline = Instant::now() + Duration::from_millis(400);
        let mut g1 = None;
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(15, 80) as u32;
            match ch.read_input_vec(rem) {
                Ok(pkt) => {
                    if let Some(parsed) = parse_bgen_group1(&pkt) {
                        g1 = Some(parsed);
                        break;
                    }
                }
                Err(_) => continue,
            }
        }
        let g1 = g1.ok_or_else(|| "Timeout waiting for Shanling B-Gen C7 F0 reply".to_string())?;
        let gain_mode = if model.has_medium_gain() {
            decode_shanling_gain(g1.gain_raw)
        } else if g1.gain_raw > 0 {
            GainMode::High
        } else {
            GainMode::Low
        };

        let mut extra_values = BTreeMap::new();
        extra_values.insert("hw_volume".to_string(), i32::from(g1.volume.min(100)));

        Ok(HardwareState {
            firmware_version: None,
            peq_slot: 0,
            peq_enabled: false,
            global_gain_db: 0.0,
            bands: Vec::new(),
            gain_mode: Some(gain_mode),
            dac_filter: Some(decode_standard_5filter(g1.filter_idx)),
            dac_work_mode: None,
            dac_balance: Some(g1.balance),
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
        Err("Shanling B-Gen HID requires Windows".to_string())
    }

    fn apply_peq_ram(&self, _path: &str, _slot: u8, _g: f32, _b: &[PeqBand]) -> Result<(), String> {
        Err("This Shanling B-Gen DAC does not support hardware PEQ".to_string())
    }

    fn commit_peq_flash(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("This Shanling B-Gen DAC does not support hardware PEQ".to_string())
    }

    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("This Shanling B-Gen DAC does not support hardware PEQ".to_string())
    }

    #[cfg(windows)]
    fn set_gain_mode(&self, path: &str, mode: GainMode) -> Result<(), String> {
        let model = self.model_for(path);
        let val = if model.has_medium_gain() {
            encode_shanling_gain(mode)
        } else if mode == GainMode::High {
            1
        } else {
            0
        };
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_bgen(&ch, build_bgen_write(BGEN_CMD_GAIN, val))
    }

    #[cfg(windows)]
    fn set_dac_filter(&self, path: &str, filter: DacFilter) -> Result<(), String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_bgen(&ch, build_bgen_write(BGEN_CMD_FILTER, encode_standard_5filter(filter)))
    }

    #[cfg(windows)]
    fn set_dac_balance(&self, path: &str, balance: i8) -> Result<(), String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_bgen(&ch, build_bgen_balance(balance))
    }

    #[cfg(windows)]
    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        if key != "hw_volume" {
            return Err(format!("Unsupported Shanling B-Gen extra control: {key}"));
        }
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_bgen(&ch, build_bgen_write(BGEN_CMD_VOLUME, value.clamp(0, 100) as u8))
    }
}

/// 41 字节参数帧的两个变体。骨架与校验完全相同，只有两个常量不同：
///
/// | 变体 | `[0]` 报告 ID | `[6]` 标志 | 使用方 |
/// |---|---|---|---|
/// | `P1` | `0x03` | `0x00` | `P1UsbController` / EH50 |
/// | `Legacy41` | `0x01` | `0x01` | `UA6Activity` / `Xi2Activity` / `Eh1Activity` / `Eh2Activity` / `UA1SecActivity` |
///
/// 来源：五类的 `sys_control_command` 反编译 —— 结构逐条相同
/// （`allocate(41)` / `put(0)` / HEAD0 / HEAD1 / `put(16)` / cmd / value / flag /
/// 33×0 / `sys_check_sum(buf,40)` / `put(0, report_id)`），差异仅在末两个常量。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ParamVariant {
    #[default]
    P1,
    Legacy41,
}

impl ParamVariant {
    pub fn report_id(self) -> u8 {
        match self {
            ParamVariant::P1 => REPORT_ID_PARAM,
            ParamVariant::Legacy41 => REPORT_ID_OUT,
        }
    }

    pub fn flag(self) -> u8 {
        match self {
            ParamVariant::P1 => 0x00,
            ParamVariant::Legacy41 => 0x01,
        }
    }
}

pub fn build_param_frame_variant(cmd: u8, value: u8, variant: ParamVariant) -> [u8; PARAM_FRAME_LEN] {
    let mut f = [0u8; PARAM_FRAME_LEN];
    f[1] = PACKET_HEAD0;
    f[2] = PACKET_HEAD1;
    f[3] = PARAM_FRAME_TYPE;
    f[4] = cmd;
    f[5] = value;
    f[6] = variant.flag();
    // 原代码顺序：先在 [0] 仍为 0 时算校验，之后才写入报告 ID ——
    // 等价于校验只覆盖 [1..39]（报告 ID 不参与）。
    f[PARAM_FRAME_LEN - 1] = sys_check_sum(&f[1..PARAM_FRAME_LEN - 1]);
    f[0] = variant.report_id();
    f
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamGroup1 {
    pub volume: u8,
    pub gain_mode: GainMode,
    pub dac_filter: DacFilter,
    pub dac_balance: i8,
}

/// Parses `sendCommand(255, 1)` response (`data[1..=3] == [0xAA, 0x55, 33]`, §2.10).
pub fn parse_param_group1(pkt: &[u8], is_eh50: bool) -> Option<ParamGroup1> {
    if !matches!(demux_in_packet(pkt), Some(ShanlingInPacket::ParamGroup { group: 1 })) {
        return None;
    }
    Some(ParamGroup1 {
        volume: pkt[4].min(100),
        gain_mode: decode_shanling_gain(pkt[5]),
        dac_filter: decode_shanling_filter(pkt[6], is_eh50),
        dac_balance: (pkt[7] as i8).clamp(-12, 12),
    })
}

/// Standard CRC-16/X-25: poly 0x1021, init 0xFFFF, refin=true, refout=true, xorout=0xFFFF.
pub fn crc16_x25(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &b in data {
        crc ^= (b.reverse_bits() as u16) << 8;
        for _ in 0..8 {
            crc = if (crc & 0x8000) != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    0xFFFF ^ crc.reverse_bits()
}

/// Shanling legacy CRC-16: poly 0x1021, init 0x205F, refin=false, refout=false, xorout=0x0000 (§2.3).
pub fn crc16_legacy(data: &[u8]) -> u16 {
    let mut crc: u16 = 0x205F;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            crc = if (crc & 0x8000) != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// Encodes a UTF-8 command (appending `\n`) into one or more 64-byte Shanling HID OUT frames (§2.2).
pub fn build_out_frames(text: &str, msg_type: u8, seq: u16) -> Vec<[u8; FRAME_SIZE]> {
    let mut raw = text.as_bytes().to_vec();
    if !raw.ends_with(b"\n") {
        raw.push(b'\n');
    }
    let total_len = raw.len();
    let seq_wire = if msg_type == MSG_TYPE_GET_GRAPH { 0 } else { seq };
    let mut frames = Vec::new();
    let mut offset = 0usize;

    while offset < total_len {
        let chunk_len = (total_len - offset).min(MAX_CHUNK_LEN);
        let is_last = offset + chunk_len >= total_len;
        let mut frame = [0u8; FRAME_SIZE];

        frame[0] = REPORT_ID_OUT;
        frame[1] = PACKET_HEAD1;
        frame[2] = PACKET_HEAD0;
        frame[3] = DIR_OUT;
        frame[4] = msg_type;
        frame[5] = if is_last { 1 } else { 0 };
        frame[6..8].copy_from_slice(&seq_wire.to_le_bytes());
        frame[8..12].copy_from_slice(&(total_len as i32).to_le_bytes());
        frame[12..16].copy_from_slice(&(offset as i32).to_le_bytes());
        frame[16..18].copy_from_slice(&(chunk_len as u16).to_le_bytes());
        frame[18] = 0x00;
        frame[HEADER_LEN..HEADER_LEN + chunk_len].copy_from_slice(&raw[offset..offset + chunk_len]);

        let crc_pos = HEADER_LEN + chunk_len;
        let crc = if msg_type == MSG_TYPE_SET_NODE {
            crc16_x25(&frame[1..crc_pos])
        } else {
            crc16_legacy(&frame[..crc_pos])
        };
        frame[crc_pos..crc_pos + 2].copy_from_slice(&crc.to_le_bytes());

        frames.push(frame);
        offset += chunk_len;
    }

    frames
}

/// Reassembles 64-byte Shanling HID IN frames (`55 AA 02`, subType `0x91`/`0x92`) per §2.7.
pub struct ShanlingAssembler {
    buf: Vec<u8>,
    session_sub_type: u8,
    active: bool,
}

impl ShanlingAssembler {
    pub fn new() -> Self {
        Self {
            buf: Vec::new(),
            session_sub_type: 0,
            active: false,
        }
    }

    pub fn feed_packet(&mut self, pkt: &[u8]) -> Option<(u8, Vec<u8>)> {
        if pkt.len() < HEADER_LEN {
            return None;
        }
        if pkt[1] != PACKET_HEAD1 || pkt[2] != PACKET_HEAD0 || pkt[3] != DIR_IN {
            return None;
        }
        let sub_type = pkt[4];
        if sub_type != SUBTYPE_GRAPH_SNAPSHOT && sub_type != SUBTYPE_SET_RESULT {
            return None;
        }

        let is_last = pkt[5];
        let offset = i32::from_le_bytes([pkt[12], pkt[13], pkt[14], pkt[15]]);
        let chunk_len = u16::from_le_bytes([pkt[16], pkt[17]]) as usize;

        if self.active && (offset == 0 || sub_type != self.session_sub_type) {
            self.buf.clear();
        }
        self.active = true;
        self.session_sub_type = sub_type;

        let n = chunk_len.min(pkt.len().saturating_sub(HEADER_LEN));
        if n > 0 && self.buf.len().saturating_add(n) <= MAX_ASSEMBLER_BYTES {
            self.buf.extend_from_slice(&pkt[HEADER_LEN..HEADER_LEN + n]);
        }

        if is_last == 1 {
            self.active = false;
            let full = std::mem::take(&mut self.buf);
            return Some((sub_type, full));
        }
        None
    }
}

pub fn freq_to_hid(freq: f32, min_f: f32, max_f: f32) -> i32 {
    freq.clamp(min_f, max_f).round() as i32
}

pub fn gain_to_hid(gain_db: f32, min_g: f32, max_g: f32) -> i32 {
    (gain_db.clamp(min_g, max_g) * 10.0).round() as i32
}

pub fn q_to_hid(q: f32, min_q: f32, max_q: f32) -> i32 {
    (q.clamp(min_q, max_q) * 100.0).round() as i32
}

pub fn filter_type_to_hid(ft: FilterType) -> u8 {
    match ft {
        FilterType::PK => 0,
        FilterType::LP => 1,
        FilterType::HP => 2,
        FilterType::LSQ => 3,
        FilterType::HSQ => 4,
    }
}

pub fn parse_filter_type_value(v: &Value) -> FilterType {
    if let Some(n) = v.as_i64() {
        return match n {
            0 => FilterType::PK,
            1 => FilterType::LP,
            2 => FilterType::HP,
            3 => FilterType::LSQ,
            4 => FilterType::HSQ,
            _ => FilterType::PK,
        };
    }
    let s = v.as_str().unwrap_or("").to_ascii_uppercase();
    match s.as_str() {
        "PEAKING" | "PK" | "0" => FilterType::PK,
        "LOWPASS" | "LP" | "LPQ" | "1" => FilterType::LP,
        "HIGHPASS" | "HP" | "HPQ" | "2" => FilterType::HP,
        "LOWSHELF" | "LSQ" | "LSC" | "3" => FilterType::LSQ,
        "HIGHSHELF" | "HSQ" | "HSC" | "4" => FilterType::HSQ,
        _ => FilterType::PK,
    }
}

fn band_wire_tuple(band: &PeqBand, limits: &EqLimits) -> (u8, u8, i32, i32, i32) {
    let eff_type = if band.enabled {
        band.filter_type
    } else {
        FilterType::PK
    };
    let ftype = filter_type_to_hid(eff_type);
    let freq = freq_to_hid(band.freq, limits.freq_min, limits.freq_max);
    let effective_gain = if !band.enabled || matches!(eff_type, FilterType::LP | FilterType::HP) {
        0.0
    } else {
        band.gain
    };
    let gain = gain_to_hid(effective_gain, limits.gain_min, limits.gain_max);
    let q = q_to_hid(band.q, limits.q_min, limits.q_max);
    (band.index, ftype, gain, freq, q)
}

fn format_set_band_command(band: &PeqBand, limits: &EqLimits) -> String {
    let (index, ftype, gain, freq, q) = band_wire_tuple(band, limits);
    format!("SET_NODE ID=uac_peq I={index} T={ftype} G={gain} F={freq} Q={q}")
}

#[cfg(windows)]
fn bands_wire_equal(a: &PeqBand, b: &PeqBand, limits: &EqLimits) -> bool {
    band_wire_tuple(a, limits) == band_wire_tuple(b, limits)
}

#[cfg_attr(not(windows), allow(dead_code))]
struct SetNodeAck {
    ok: bool,
    code: i64,
    applied: Option<Map<String, Value>>,
    detail: Option<String>,
}

#[cfg_attr(not(windows), allow(dead_code))]
fn parse_set_result(v: &Value) -> SetNodeAck {
    let code = v.get("code").and_then(Value::as_i64).unwrap_or(0);
    let ok = v.get("ok").and_then(Value::as_bool).unwrap_or(code == 0);
    let applied = v.get("applied").and_then(Value::as_object).cloned();
    let detail = v.get("detail").and_then(Value::as_str).map(String::from);
    SetNodeAck {
        ok,
        code,
        applied,
        detail,
    }
}

#[cfg(windows)]
fn status_code_name(code: i64) -> &'static str {
    match code {
        0 => "CODE_OK",
        1 => "CODE_UNSUPPORTED",
        3 => "CODE_OUT_OF_RANGE",
        7 => "CODE_BUSY_RETRY",
        12 => "CODE_PARAM_INVALID",
        13 => "CODE_NODE_NOT_FOUND",
        127 => "CODE_INTERNAL_ERROR",
        _ => "CODE_UNKNOWN",
    }
}

fn parse_range_scaled(range: &Value, scale: f32) -> Option<(f32, f32)> {
    let raw_min = range.get("min")?.as_f64()? as f32;
    let raw_max = range.get("max")?.as_f64()? as f32;
    if raw_max <= raw_min {
        return None;
    }
    // Limits may arrive either quantized (e.g. -120..120 / 10..1000) or already float (-12..12 / 0.1..10).
    let (min, max) = if scale > 1.0 && raw_max > 25.0 {
        (raw_min / scale, raw_max / scale)
    } else {
        (raw_min, raw_max)
    };
    Some((min, max))
}

fn parse_limits(snapshot: &Value) -> EqLimits {
    let mut lim = EqLimits::default();
    let Some(limits) = snapshot
        .get("nodeTypes")
        .and_then(|nt| nt.get("eq"))
        .and_then(|eq| eq.get("limits"))
    else {
        return lim;
    };
    if let Some(r) = limits.get("frequency") {
        if let Some((lo, hi)) = parse_range_scaled(r, 1.0) {
            lim.freq_min = lo.clamp(10.0, 20000.0);
            lim.freq_max = hi.clamp(lim.freq_min, 48000.0);
        }
    }
    if let Some(r) = limits.get("gain") {
        if let Some((lo, hi)) = parse_range_scaled(r, 10.0) {
            lim.gain_min = lo.clamp(-24.0, 0.0);
            lim.gain_max = hi.clamp(0.0, 24.0);
        }
    }
    if let Some(r) = limits.get("q") {
        if let Some((lo, hi)) = parse_range_scaled(r, 100.0) {
            lim.q_min = lo.clamp(0.05, 2.0);
            lim.q_max = hi.clamp(1.0, 16.0);
        }
    }
    lim
}

/// Decodes a `PeqGraphData` JSON tree (produced from CBOR) into `HardwareState` + device `EqLimits`.
fn parse_graph_snapshot(snapshot: &Value, fallback_band_count: usize) -> (HardwareState, EqLimits) {
    let limits = parse_limits(snapshot);
    let firmware_version = snapshot
        .get("device")
        .and_then(|d| d.get("firmwareVersion"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from);

    let eq_node = snapshot
        .get("nodes")
        .and_then(Value::as_array)
        .and_then(|nodes| {
            nodes
                .iter()
                .find(|n| n.get("id").and_then(Value::as_str) == Some("uac_peq"))
                .or_else(|| {
                    nodes
                        .iter()
                        .find(|n| n.get("type").and_then(Value::as_str) == Some("eq"))
                })
        });

    let peq_enabled = eq_node
        .and_then(|n| n.get("enabled"))
        .and_then(Value::as_bool)
        .or_else(|| snapshot.get("enabled").and_then(Value::as_bool))
        .unwrap_or(true);

    let meta = eq_node.and_then(|n| n.get("meta"));
    let current_mode_id = meta
        .and_then(|m| m.get("currentEqPresetModeId"))
        .and_then(Value::as_str);

    let raw_bands = meta
        .and_then(|m| m.get("eqPresetModes"))
        .and_then(Value::as_array)
        .and_then(|modes| {
            current_mode_id
                .and_then(|id| {
                    modes
                        .iter()
                        .find(|m| m.get("id").and_then(Value::as_str) == Some(id))
                })
                .or_else(|| {
                    modes
                        .iter()
                        .find(|m| m.get("editable").and_then(Value::as_bool) == Some(true))
                })
                .or_else(|| modes.first())
        })
        .and_then(|mode| mode.get("config"))
        .and_then(Value::as_array);

    let total_bands = raw_bands
        .map(|arr| arr.len())
        .filter(|&n| n > 0)
        .unwrap_or(fallback_band_count.max(1));

    let mut bands: Vec<PeqBand> = (0..total_bands)
        .map(|i| default_peq_band(i as u8, default_band_freq(i, total_bands)))
        .collect();

    if let Some(arr) = raw_bands {
        for (pos, item) in arr.iter().enumerate() {
            let idx = item
                .get("index")
                .and_then(Value::as_u64)
                .map(|v| v as usize)
                .unwrap_or(pos);
            if idx >= bands.len() {
                continue;
            }
            let freq_raw = item
                .get("freq")
                .and_then(Value::as_f64)
                .unwrap_or(bands[idx].freq as f64) as f32;
            let gain_raw = item.get("gain").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            let q_raw = item.get("q").and_then(Value::as_f64).unwrap_or(75.0) as f32;
            let filter_type = item
                .get("type")
                .map(parse_filter_type_value)
                .unwrap_or(FilterType::PK);

            // BandConfig values are quantized integers: gain * 10 (0.1 dB), q * 100 (0.01) (§2.5/§2.8)
            let freq = freq_raw.clamp(limits.freq_min, limits.freq_max).round();
            let gain = ((gain_raw / 10.0) * 10.0).round() / 10.0;
            let gain = gain.clamp(limits.gain_min, limits.gain_max);
            let q = ((q_raw / 100.0) * 100.0).round() / 100.0;
            let q = q.clamp(limits.q_min, limits.q_max);

            bands[idx] = PeqBand {
                index: idx as u8,
                enabled: gain.abs() > 0.001 || matches!(filter_type, FilterType::LP | FilterType::HP),
                filter_type,
                freq,
                gain,
                q,
            };
        }
    }

    (
        HardwareState {
            firmware_version,
            peq_slot: 0,
            peq_enabled,
            global_gain_db: 0.0,
            bands,
            gain_mode: None,
            dac_filter: None,
            dac_work_mode: None,
            dac_balance: None,
            mic_gain_db: None,
            led_enabled: None,
            dre_enabled: None,
            depop_enabled: None,
            extra_values: Default::default(),
            dual_channel_peq: false,
            bands_right: Vec::new(),
            soft_dsp_extras: Default::default(),
        },
        limits,
    )
}

// ---------------------------------------------------------------------------
// Minimal zero-dependency RFC 8949 CBOR decoder -> serde_json::Value
// ---------------------------------------------------------------------------

pub fn decode_cbor_to_json(bytes: &[u8]) -> Result<Value, String> {
    let mut pos = 0usize;
    decode_cbor_item(bytes, &mut pos, 0)
}

fn read_u8(buf: &[u8], pos: &mut usize) -> Result<u8, String> {
    let b = *buf.get(*pos).ok_or("Unexpected EOF in CBOR stream")?;
    *pos += 1;
    Ok(b)
}

fn read_slice<'a>(buf: &'a [u8], pos: &mut usize, n: usize) -> Result<&'a [u8], String> {
    let end = pos
        .checked_add(n)
        .ok_or("CBOR length overflow")?;
    if end > buf.len() {
        return Err("Unexpected EOF reading CBOR payload".to_string());
    }
    let slice = &buf[*pos..end];
    *pos = end;
    Ok(slice)
}

fn read_cbor_uint(buf: &[u8], pos: &mut usize, ai: u8) -> Result<u64, String> {
    match ai {
        0..=23 => Ok(ai as u64),
        24 => Ok(read_u8(buf, pos)? as u64),
        25 => {
            let s = read_slice(buf, pos, 2)?;
            Ok(u16::from_be_bytes([s[0], s[1]]) as u64)
        }
        26 => {
            let s = read_slice(buf, pos, 4)?;
            Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]) as u64)
        }
        27 => {
            let s = read_slice(buf, pos, 8)?;
            Ok(u64::from_be_bytes([
                s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
            ]))
        }
        _ => Err(format!("Invalid CBOR additional info: {ai}")),
    }
}

fn decode_f16(bits: u16) -> f64 {
    let sign = if (bits & 0x8000) != 0 { -1.0 } else { 1.0 };
    let exp = ((bits >> 10) & 0x1F) as i32;
    let frac = (bits & 0x03FF) as f64;
    if exp == 0 {
        sign * 2.0_f64.powi(-14) * (frac / 1024.0)
    } else if exp == 31 {
        if frac == 0.0 {
            sign * f64::INFINITY
        } else {
            f64::NAN
        }
    } else {
        sign * 2.0_f64.powi(exp - 15) * (1.0 + frac / 1024.0)
    }
}

fn cbor_key_to_string(v: Value) -> String {
    match v {
        Value::String(s) => s,
        other => other.to_string(),
    }
}

fn decode_cbor_item(buf: &[u8], pos: &mut usize, depth: usize) -> Result<Value, String> {
    if depth > MAX_CBOR_DEPTH {
        return Err("CBOR nesting depth exceeded".to_string());
    }
    let head = read_u8(buf, pos)?;
    let major = head >> 5;
    let ai = head & 0x1F;

    match major {
        0 => Ok(Value::Number(Number::from(read_cbor_uint(buf, pos, ai)?))),
        1 => {
            let n = read_cbor_uint(buf, pos, ai)?;
            if n <= i64::MAX as u64 {
                Ok(Value::Number(Number::from(-1i64 - (n as i64))))
            } else {
                Ok(Number::from_f64(-1.0 - (n as f64))
                    .map(Value::Number)
                    .unwrap_or(Value::Null))
            }
        }
        2 => {
            let mut out = Vec::new();
            if ai == 31 {
                while buf.get(*pos) != Some(&0xFF) {
                    let h = read_u8(buf, pos)?;
                    if (h >> 5) != 2 || (h & 0x1F) == 31 {
                        return Err("Invalid indefinite byte string chunk".to_string());
                    }
                    let len = read_cbor_uint(buf, pos, h & 0x1F)? as usize;
                    out.extend_from_slice(read_slice(buf, pos, len)?);
                }
                *pos += 1;
            } else {
                let len = read_cbor_uint(buf, pos, ai)? as usize;
                out.extend_from_slice(read_slice(buf, pos, len)?);
            }
            Ok(Value::Array(
                out.into_iter().map(|b| Value::Number(Number::from(b))).collect(),
            ))
        }
        3 => {
            if ai == 31 {
                let mut s = String::new();
                while buf.get(*pos) != Some(&0xFF) {
                    let h = read_u8(buf, pos)?;
                    if (h >> 5) != 3 || (h & 0x1F) == 31 {
                        return Err("Invalid indefinite text string chunk".to_string());
                    }
                    let len = read_cbor_uint(buf, pos, h & 0x1F)? as usize;
                    let raw = read_slice(buf, pos, len)?;
                    s.push_str(&String::from_utf8_lossy(raw));
                }
                *pos += 1;
                Ok(Value::String(s))
            } else {
                let len = read_cbor_uint(buf, pos, ai)? as usize;
                let raw = read_slice(buf, pos, len)?;
                Ok(Value::String(String::from_utf8_lossy(raw).into_owned()))
            }
        }
        4 => {
            let mut arr = Vec::new();
            if ai == 31 {
                while buf.get(*pos) != Some(&0xFF) {
                    arr.push(decode_cbor_item(buf, pos, depth + 1)?);
                }
                *pos += 1;
            } else {
                let len = read_cbor_uint(buf, pos, ai)? as usize;
                arr.reserve(len.min(256));
                for _ in 0..len {
                    arr.push(decode_cbor_item(buf, pos, depth + 1)?);
                }
            }
            Ok(Value::Array(arr))
        }
        5 => {
            let mut map = Map::new();
            if ai == 31 {
                while buf.get(*pos) != Some(&0xFF) {
                    let k = cbor_key_to_string(decode_cbor_item(buf, pos, depth + 1)?);
                    let v = decode_cbor_item(buf, pos, depth + 1)?;
                    map.insert(k, v);
                }
                *pos += 1;
            } else {
                let len = read_cbor_uint(buf, pos, ai)? as usize;
                for _ in 0..len {
                    let k = cbor_key_to_string(decode_cbor_item(buf, pos, depth + 1)?);
                    let v = decode_cbor_item(buf, pos, depth + 1)?;
                    map.insert(k, v);
                }
            }
            Ok(Value::Object(map))
        }
        6 => {
            // Semantic tag: discard tag value and decode the tagged item
            let _tag = read_cbor_uint(buf, pos, ai)?;
            decode_cbor_item(buf, pos, depth + 1)
        }
        7 => match ai {
            20 => Ok(Value::Bool(false)),
            21 => Ok(Value::Bool(true)),
            22 | 23 => Ok(Value::Null),
            24 => {
                let _simple = read_u8(buf, pos)?;
                Ok(Value::Null)
            }
            25 => {
                let s = read_slice(buf, pos, 2)?;
                let f = decode_f16(u16::from_be_bytes([s[0], s[1]]));
                Ok(Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null))
            }
            26 => {
                let s = read_slice(buf, pos, 4)?;
                let f = f32::from_be_bytes([s[0], s[1], s[2], s[3]]) as f64;
                Ok(Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null))
            }
            27 => {
                let s = read_slice(buf, pos, 8)?;
                let f = f64::from_be_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]);
                Ok(Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null))
            }
            _ => Err(format!("Unsupported CBOR simple/float value: {ai}")),
        },
        _ => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_cbor_uint(out: &mut Vec<u8>, major: u8, n: u64) {
        let m = major << 5;
        if n < 24 {
            out.push(m | (n as u8));
        } else if n <= u8::MAX as u64 {
            out.push(m | 24);
            out.push(n as u8);
        } else if n <= u16::MAX as u64 {
            out.push(m | 25);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        } else {
            out.push(m | 26);
            out.extend_from_slice(&(n as u32).to_be_bytes());
        }
    }

    fn encode_cbor_int(out: &mut Vec<u8>, n: i64) {
        if n >= 0 {
            encode_cbor_uint(out, 0, n as u64);
        } else {
            encode_cbor_uint(out, 1, (-1 - n) as u64);
        }
    }

    fn encode_cbor_str(out: &mut Vec<u8>, s: &str) {
        encode_cbor_uint(out, 3, s.len() as u64);
        out.extend_from_slice(s.as_bytes());
    }

    #[test]
    fn crc16_x25_and_legacy_match_spec() {
        // Standard RFC / CRC catalogue check value for CRC-16/X-25
        assert_eq!(crc16_x25(b"123456789"), 0x906E);
        // Legacy uses init 0x205F without bit-reversal or final XOR
        let leg = crc16_legacy(b"123456789");
        assert_ne!(leg, 0x906E);
        assert_eq!(crc16_legacy(&[]), 0x205F);
    }

    #[test]
    fn out_frames_chunk_at_43_bytes_and_set_crc_variants() {
        // GET_GRAPH: single chunk, seq forced to 0, legacy CRC covering buf[0..crc_pos)
        let get_frames = build_out_frames("GET_GRAPH GRP=all META=1 EDGE=1", MSG_TYPE_GET_GRAPH, 42);
        assert_eq!(get_frames.len(), 1);
        let f = &get_frames[0];
        assert_eq!(&f[0..6], &[0x01, 0x55, 0xAA, 0x01, 18, 1]);
        assert_eq!(u16::from_le_bytes([f[6], f[7]]), 0); // type 18 forces seq = 0
        let expected_len = "GET_GRAPH GRP=all META=1 EDGE=1\n".len();
        assert_eq!(i32::from_le_bytes([f[8], f[9], f[10], f[11]]) as usize, expected_len);
        assert_eq!(u16::from_le_bytes([f[16], f[17]]) as usize, expected_len);
        let crc_pos = HEADER_LEN + expected_len;
        let expected_crc = crc16_legacy(&f[..crc_pos]);
        assert_eq!(u16::from_le_bytes([f[crc_pos], f[crc_pos + 1]]), expected_crc);

        // SET_NODE > 43 bytes: must split into 2 chunks with X.25 CRC covering buf[1..crc_pos)
        let long_cmd = "SET_NODE ID=uac_peq I=12 T=0 G=-35 F=12500 Q=1000";
        assert!(long_cmd.len() + 1 > MAX_CHUNK_LEN);
        let set_frames = build_out_frames(long_cmd, MSG_TYPE_SET_NODE, 7);
        assert_eq!(set_frames.len(), 2);
        assert_eq!(set_frames[0][5], 0); // isLast = 0
        assert_eq!(set_frames[1][5], 1); // isLast = 1
        assert_eq!(u16::from_le_bytes([set_frames[0][6], set_frames[0][7]]), 7);
        assert_eq!(u16::from_le_bytes([set_frames[0][16], set_frames[0][17]]) as usize, 43);
        let c0 = crc16_x25(&set_frames[0][1..HEADER_LEN + 43]);
        assert_eq!(u16::from_le_bytes([set_frames[0][62], set_frames[0][63]]), c0);
        let rem = (long_cmd.len() + 1) - 43;
        assert_eq!(i32::from_le_bytes([set_frames[1][12], set_frames[1][13], set_frames[1][14], set_frames[1][15]]) as usize, 43);
        assert_eq!(u16::from_le_bytes([set_frames[1][16], set_frames[1][17]]) as usize, rem);
    }

    #[test]
    fn in_assembler_reassembles_multichunk_and_resets_sessions() {
        let mut asm = ShanlingAssembler::new();
        // Noise / wrong direction packet ignored
        assert!(asm.feed_packet(&[0x01, 0x55, 0xAA, 0x01, 0x91, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0xAA]).is_none());

        let mut p1 = [0u8; FRAME_SIZE];
        p1[1] = 0x55;
        p1[2] = 0xAA;
        p1[3] = DIR_IN;
        p1[4] = SUBTYPE_GRAPH_SNAPSHOT;
        p1[5] = 0;
        p1[8..12].copy_from_slice(&6i32.to_le_bytes());
        p1[12..16].copy_from_slice(&0i32.to_le_bytes());
        p1[16..18].copy_from_slice(&3u16.to_le_bytes());
        p1[19..22].copy_from_slice(b"abc");
        assert!(asm.feed_packet(&p1).is_none());

        let mut p2 = [0u8; FRAME_SIZE];
        p2[1] = 0x55;
        p2[2] = 0xAA;
        p2[3] = DIR_IN;
        p2[4] = SUBTYPE_GRAPH_SNAPSHOT;
        p2[5] = 1;
        p2[8..12].copy_from_slice(&6i32.to_le_bytes());
        p2[12..16].copy_from_slice(&3i32.to_le_bytes());
        p2[16..18].copy_from_slice(&3u16.to_le_bytes());
        p2[19..22].copy_from_slice(b"def");
        let (sub, full) = asm.feed_packet(&p2).expect("assembled packet");
        assert_eq!(sub, SUBTYPE_GRAPH_SNAPSHOT);
        assert_eq!(full, b"abcdef");
    }

    #[test]
    fn cbor_decoder_and_graph_snapshot_parse_eh50_payload() {
        // Build a CBOR map matching PeqGraphData:
        // { "device": { "firmwareVersion": "1.2.3" },
        //   "nodes": [ { "id": "uac_peq", "type": "eq", "enabled": true,
        //                "meta": { "currentEqPresetModeId": "custom",
        //                          "eqPresetModes": [ { "id": "custom", "editable": true,
        //                            "config": [ { "index": 0, "type": "LOWSHELF", "freq": 105, "gain": 35, "q": 71 },
        //                                        { "index": 1, "type": "PEAKING", "freq": 1000, "gain": -25, "q": 150 } ] } ] } } ] }
        let mut cbor = Vec::new();
        encode_cbor_uint(&mut cbor, 5, 2); // root map (2 keys)
        encode_cbor_str(&mut cbor, "device");
        encode_cbor_uint(&mut cbor, 5, 1);
        encode_cbor_str(&mut cbor, "firmwareVersion");
        encode_cbor_str(&mut cbor, "1.2.3");

        encode_cbor_str(&mut cbor, "nodes");
        encode_cbor_uint(&mut cbor, 4, 1); // 1 node
        encode_cbor_uint(&mut cbor, 5, 4);
        encode_cbor_str(&mut cbor, "id");
        encode_cbor_str(&mut cbor, "uac_peq");
        encode_cbor_str(&mut cbor, "type");
        encode_cbor_str(&mut cbor, "eq");
        encode_cbor_str(&mut cbor, "enabled");
        cbor.push(0xF5); // true
        encode_cbor_str(&mut cbor, "meta");
        encode_cbor_uint(&mut cbor, 5, 2);
        encode_cbor_str(&mut cbor, "currentEqPresetModeId");
        encode_cbor_str(&mut cbor, "custom");
        encode_cbor_str(&mut cbor, "eqPresetModes");
        encode_cbor_uint(&mut cbor, 4, 1);
        encode_cbor_uint(&mut cbor, 5, 3);
        encode_cbor_str(&mut cbor, "id");
        encode_cbor_str(&mut cbor, "custom");
        encode_cbor_str(&mut cbor, "editable");
        cbor.push(0xF5);
        encode_cbor_str(&mut cbor, "config");
        encode_cbor_uint(&mut cbor, 4, 2); // 2 bands

        // Band 0
        encode_cbor_uint(&mut cbor, 5, 5);
        encode_cbor_str(&mut cbor, "index");
        encode_cbor_int(&mut cbor, 0);
        encode_cbor_str(&mut cbor, "type");
        encode_cbor_str(&mut cbor, "LOWSHELF");
        encode_cbor_str(&mut cbor, "freq");
        encode_cbor_int(&mut cbor, 105);
        encode_cbor_str(&mut cbor, "gain");
        encode_cbor_int(&mut cbor, 35);
        encode_cbor_str(&mut cbor, "q");
        encode_cbor_int(&mut cbor, 71);

        // Band 1
        encode_cbor_uint(&mut cbor, 5, 5);
        encode_cbor_str(&mut cbor, "index");
        encode_cbor_int(&mut cbor, 1);
        encode_cbor_str(&mut cbor, "type");
        encode_cbor_str(&mut cbor, "PEAKING");
        encode_cbor_str(&mut cbor, "freq");
        encode_cbor_int(&mut cbor, 1000);
        encode_cbor_str(&mut cbor, "gain");
        encode_cbor_int(&mut cbor, -25);
        encode_cbor_str(&mut cbor, "q");
        encode_cbor_int(&mut cbor, 150);

        let val = decode_cbor_to_json(&cbor).expect("CBOR decode");
        let (hw, _lim) = parse_graph_snapshot(&val, 31);
        assert_eq!(hw.firmware_version.as_deref(), Some("1.2.3"));
        assert!(hw.peq_enabled);
        assert_eq!(hw.bands.len(), 2);
        assert_eq!(hw.bands[0].filter_type, FilterType::LSQ);
        assert_eq!(hw.bands[0].freq, 105.0);
        assert!((hw.bands[0].gain - 3.5).abs() < 0.01);
        assert!((hw.bands[0].q - 0.71).abs() < 0.01);
        assert_eq!(hw.bands[1].filter_type, FilterType::PK);
        assert!((hw.bands[1].gain + 2.5).abs() < 0.01);
        assert!((hw.bands[1].q - 1.50).abs() < 0.01);

        // Verify quantization clamping (Q max = 10.0)
        let lim = EqLimits::default();
        assert_eq!(q_to_hid(16.0, lim.q_min, lim.q_max), 1000);
        assert_eq!(gain_to_hid(-15.0, lim.gain_min, lim.gain_max), -120);
        let cmd = format_set_band_command(&hw.bands[1], &lim);
        assert_eq!(cmd, "SET_NODE ID=uac_peq I=1 T=0 G=-25 F=1000 Q=150");
    }

    #[test]
    fn probe_matches_p1_eh50_and_skips_media_keys() {
        let drv = ShanlingDriver::new();
        let make_hid = |vid, pid, product: Option<&str>, usage_page, out_len| HidDeviceInfo {
            path: "hid://test".into(),
            transport: crate::drivers::TransportKind::Hid,
            vid,
            pid,
            version: 0,
            manufacturer: Some("Shanling".into()),
            product: product.map(String::from),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page,
            usage: 1,
            input_report_len: out_len,
            output_report_len: out_len,
            feature_report_len: 0,
            input_report_ids: vec![0x01],
            output_report_ids: vec![0x01],
        };

        let caps = drv
            .probe(&make_hid(0x20B1, 0x301F, Some("Shanling EH50"), 0xFF00, 64))
            .expect("EH50 should match");
        assert_eq!(caps.driver_id, "shanling");
        assert_eq!(caps.peq_bands, 31);
        assert_eq!(caps.peq_q_max, Some(10.0));
        assert!(caps.has_gain_mode);
        assert!(caps.has_medium_gain);
        assert!(caps.has_dac_filter);
        assert_eq!(caps.dac_filters.len(), 4);
        // Device index order is Min-Fast, Min-Slow, Lin-Fast, Lin-Slow (see `encode_shanling_filter`).
        assert_eq!(
            caps.dac_filters,
            vec![
                DacFilter::FastLL,
                DacFilter::SlowLL,
                DacFilter::FastPC,
                DacFilter::SlowPC
            ]
        );
        assert_eq!(caps.balance_max, Some(12));
        assert!(caps.has_led_switch);

        let p1_caps = drv
            .probe(&make_hid(0x2E3C, 0x5745, Some("Shanling P1"), 0xFF00, 64))
            .expect("P1 should match");
        assert_eq!(p1_caps.dac_filters, vec![DacFilter::NonOS, DacFilter::FastLL]);
        // Consumer control media keys must NOT match
        assert!(drv
            .probe(&make_hid(0x20B1, 0x301F, Some("Shanling EH50"), 0x000C, 64))
            .is_none());
        // Unrelated XMOS device on 0x20B1 must NOT match
        assert!(drv
            .probe(&make_hid(0x20B1, 0x3026, Some("Shanling UA3"), 0xFF00, 64))
            .is_none());
    }

    #[test]
    fn param_frame_checksum_and_in_demux_match_spec() {
        // sendCommand(2, 1) -> Medium gain; checksum covers buf[1..40] (excludes Report ID 0x03)
        let frame = build_param_frame(PARAM_CMD_GAIN, encode_shanling_gain(GainMode::Medium));
        assert_eq!(frame.len(), 41);
        assert_eq!(&frame[0..6], &[0x03, 0xAA, 0x55, 0x10, 0x02, 0x01]);
        let expected_sum = !(0xAAu8
            .wrapping_add(0x55)
            .wrapping_add(0x10)
            .wrapping_add(0x02)
            .wrapping_add(0x01));
        assert_eq!(frame[40], expected_sum);

        // Negative balance (-6) encoded as two's-complement byte 0xFA
        let bal_frame = build_param_frame(PARAM_CMD_BALANCE, (-6i8) as u8);
        assert_eq!(bal_frame[5], 0xFA);

        // Demux all 3 IN packet kinds cleanly
        assert_eq!(demux_in_packet(&[0x03, 0x00, 0x00, 0x01]), Some(ShanlingInPacket::Ready));
        let mut peq_pkt = [0u8; 64];
        peq_pkt[1] = 0x55;
        peq_pkt[2] = 0xAA;
        peq_pkt[3] = DIR_IN;
        peq_pkt[4] = SUBTYPE_SET_RESULT;
        assert_eq!(
            demux_in_packet(&peq_pkt),
            Some(ShanlingInPacket::PeqFrame {
                sub_type: SUBTYPE_SET_RESULT
            })
        );

        let mut g1_pkt = [0u8; 41];
        g1_pkt[0] = 0x03;
        g1_pkt[1] = 0xAA;
        g1_pkt[2] = 0x55;
        g1_pkt[3] = 33; // 32 + group 1
        g1_pkt[4] = 65; // volume 65
        g1_pkt[5] = 1; // Medium gain
        g1_pkt[6] = 2; // EH50 filter index 2 (Linear phase Fast) -> FastPC
        g1_pkt[7] = (-5i8) as u8; // balance -5
        assert_eq!(
            demux_in_packet(&g1_pkt),
            Some(ShanlingInPacket::ParamGroup { group: 1 })
        );
        let parsed = parse_param_group1(&g1_pkt, true).expect("group 1 parsed");
        assert_eq!(parsed.volume, 65);
        assert_eq!(parsed.gain_mode, GainMode::Medium);
        assert_eq!(parsed.dac_filter, DacFilter::FastPC);
        assert_eq!(parsed.dac_balance, -5);
    }

    #[test]
    fn param_frame_variants_differ_only_in_report_id_and_flag() {
        let p1 = build_param_frame_variant(PARAM_CMD_GAIN, 2, ParamVariant::P1);
        let legacy = build_param_frame_variant(PARAM_CMD_GAIN, 2, ParamVariant::Legacy41);
        // 骨架完全一致
        assert_eq!(p1[1..6], legacy[1..6]);
        assert_eq!(p1[7..40], legacy[7..40]);
        // 只差两个常量
        assert_eq!(p1[0], 0x03);
        assert_eq!(p1[6], 0x00);
        assert_eq!(legacy[0], 0x01);
        assert_eq!(legacy[6], 0x01);
        // 校验覆盖 [1..39]，即报告 ID 不参与、但标志位 [6] 参与
        assert_eq!(p1[40], sys_check_sum(&p1[1..40]));
        assert_eq!(legacy[40], sys_check_sum(&legacy[1..40]));
        assert_ne!(
            p1[40], legacy[40],
            "标志位 [6] 参与校验，因此两个变体的校验值必然不同"
        );
        // 旧签名等价于 P1 变体
        assert_eq!(build_param_frame(PARAM_CMD_GAIN, 2), p1);
    }

    #[test]
    fn bgen_packets_and_legacy41_dispatch_match_eddict_bytecode() {
        // B-Gen 8-byte C7 A3 frames (EH3Manager / H0Manager / H7Manager)
        assert_eq!(
            build_bgen_query(BGEN_CMD_QUERY_G1),
            [0xC7, 0xA3, 0xF0, 0x00, 0x00, 0x00, 0x00, 0x00]
        );
        assert_eq!(
            build_bgen_write(BGEN_CMD_GAIN, 2),
            [0xC7, 0xA3, 0x03, 0x02, 0x00, 0x00, 0x00, 0x00]
        );
        assert_eq!(
            build_bgen_balance(-5),
            [0xC7, 0xA3, 0x04, 5, 0, 0, 0, 0]
        );
        assert_eq!(
            build_bgen_balance(7),
            [0xC7, 0xA3, 0x04, 0, 7, 0, 0, 0]
        );

        // Parse raw 8-byte and HID Report-0 9-byte C7 F0 replies
        let raw_g1 = [0xC7, 0xF0, 48, 2, 1, 0, 4, 0];
        let parsed = parse_bgen_group1(&raw_g1).expect("raw C7 F0");
        assert_eq!(parsed.volume, 48);
        assert_eq!(parsed.filter_idx, 2);
        assert_eq!(parsed.gain_raw, 1);
        assert_eq!(parsed.balance, 4);

        let hid_g1 = [0x00, 0xC7, 0xF0, 60, 4, 2, 6, 0, 0];
        let parsed_hid = parse_bgen_group1(&hid_g1).expect("hid report-0 C7 F0");
        assert_eq!(parsed_hid.balance, -6);
        assert_eq!(parse_bgen_group1(&[0xC7, 0xF1, 0, 0, 0, 0, 0, 0]), None);

        // Legacy41 group 3 parsing across UA6 / UA6 II / UA7 / ONIX XI2
        let ua6_g3 = [0x01, 0xAA, 0x55, 35, 0, 1, 0, 0, 0];
        assert_eq!(
            parse_legacy41_group3(&ua6_g3, Legacy41Model::Ua6),
            Some(Legacy41Group3 { work_mode: Some(DacWorkMode::ClassH), dre_enabled: None })
        );
        let ua6ii_g3 = [0x01, 0xAA, 0x55, 35, 1, 0, 0, 0, 0];
        assert_eq!(
            parse_legacy41_group3(&ua6ii_g3, Legacy41Model::Ua6II),
            Some(Legacy41Group3 { work_mode: Some(DacWorkMode::ClassH), dre_enabled: None })
        );
        let xi2_g3 = [0x01, 0xAA, 0x55, 35, 0, 0, 1, 1, 0];
        assert_eq!(
            parse_legacy41_group3(&xi2_g3, Legacy41Model::OnixXi2),
            Some(Legacy41Group3 { work_mode: Some(DacWorkMode::ClassH), dre_enabled: Some(true) })
        );

        // Shared 20B1:301F strict disambiguation (no collisions!)
        assert_eq!(BGenModel::from_vid_pid_product(0x20B1, 0x301F, "Shanling EH3"), Some(BGenModel::Eh3));
        assert_eq!(BGenModel::from_vid_pid_product(0x20B1, 0x301F, "Shanling H2"), Some(BGenModel::H2));
        assert_eq!(BGenModel::from_vid_pid_product(0x20B1, 0x301F, "ONIX XP10"), Some(BGenModel::OnixXp10));
        assert_eq!(BGenModel::from_vid_pid_product(0x20B1, 0x301F, "ONIX XP1"), Some(BGenModel::OnixXp1));
        assert_eq!(BGenModel::from_vid_pid_product(0x20B1, 0x301F, "Shanling EH50"), None);
        assert_eq!(BGenModel::from_vid_pid_product(0x20B1, 0x301F, "Shanling EH2"), None);
        assert_eq!(BGenModel::from_vid_pid_product(0x20B1, 0x301F, "Shanling UA1s"), None);
    }

    #[test]
    fn eh50_filter_index_order_matches_apk_strings() {
        // Ground truth (resolved from resources.arsc):
        //   0 Minimum phase Fast, 1 Minimum phase Slow,
        //   2 Linear phase Fast,  3 Linear phase Slow
        let expected = [
            (DacFilter::FastLL, 0u8),
            (DacFilter::SlowLL, 1),
            (DacFilter::FastPC, 2),
            (DacFilter::SlowPC, 3),
        ];
        for (filter, idx) in expected {
            assert_eq!(
                encode_shanling_filter(filter, true),
                idx,
                "{filter:?} must map to EH50 index {idx}"
            );
            assert_eq!(
                decode_shanling_filter(idx, true),
                filter,
                "EH50 index {idx} must decode to {filter:?}"
            );
        }
        // Round-trip for every enum value (EH50 has no NOS; it collapses to one entry).
        for filter in [
            DacFilter::FastLL,
            DacFilter::SlowLL,
            DacFilter::FastPC,
            DacFilter::SlowPC,
            DacFilter::NonOS,
        ] {
            let idx = encode_shanling_filter(filter, true);
            assert!(idx <= 3);
            let back = decode_shanling_filter(idx, true);
            assert_eq!(encode_shanling_filter(back, true), idx);
        }
        // P1-family (non-EH50) only exposes NOS / oversampling.
        assert_eq!(encode_shanling_filter(DacFilter::NonOS, false), 0);
        assert_eq!(encode_shanling_filter(DacFilter::FastLL, false), 1);
        assert_eq!(decode_shanling_filter(0, false), DacFilter::NonOS);
    }
}
