mod bgen;
mod legacy41;
mod protocol;
#[cfg(test)]
mod tests;

pub use bgen::*;
pub use legacy41::*;
pub use protocol::*;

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
const DEDICATED_P1_VID_PIDS: &[(u16, u16)] = &[(0x2E3C, 0x5745), (0x2E3C, 0x5746)];
pub const SHANLING_XMOS_VID: u16 = 0x20B1;
pub const SHANLING_SHARED_PID: u16 = 0x301F;

#[derive(Debug, Clone)]
pub(super) struct EqLimits {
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
        let is_shared_cgen = hid.vid == SHANLING_XMOS_VID
            && hid.pid == SHANLING_SHARED_PID
            && (is_eh50 || is_yba_p1);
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
            ..Default::default()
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
                hw.extra_values
                    .insert("hw_volume".to_string(), i32::from(p1.volume));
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
            return Err(
                "EH50 gain adjustment is only available in Headphone Output mode".to_string(),
            );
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
        Self::write_param_command(
            &ch,
            PARAM_CMD_FILTER,
            encode_shanling_filter(filter, is_eh50),
        )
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
    [
        BGEN_HEAD0,
        BGEN_HEAD1,
        BGEN_CMD_BALANCE,
        left,
        right,
        0,
        0,
        0,
    ]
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
    } else if pkt.len() >= 9
        && pkt[0] == 0x00
        && pkt[1] == BGEN_HEAD0
        && pkt[2] == BGEN_CMD_QUERY_G1
    {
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

pub(super) fn standard_5filters() -> Vec<DacFilter> {
    vec![
        DacFilter::FastLL,
        DacFilter::SlowLL,
        DacFilter::FastPC,
        DacFilter::SlowPC,
        DacFilter::NonOS,
    ]
}
