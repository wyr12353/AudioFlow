use std::collections::HashMap;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use crate::drivers::{DacDriver, HidDeviceInfo};
use crate::model::{
    default_peq_band, DriverCapabilities, ExtraControlOption, FilterType, HardwareState, PeqBand,
};
use crate::state::lock_unpoison;

/// SMSL Web-Based 32-Band Precision PEQ USB HID driver (`SU-3`, `D150`).
///
/// Protocol verified directly from official `https://www.smsl-audio.com/peq/` JS:
/// - Report ID `0x01`, sync byte `0x77`, 63-byte payload.
/// - VID `0x20B1` (`PID 0x0016 / 0x0017 / 0x0018`) or shared XMOS VID `0x152A:0x889B`
///   strictly guarded by SMSL / SU-3 / D150 product/manufacturer strings (never claiming Fosi).
/// - Output Report (`sendReport`) requests + Input Report (`inputreport`) responses with
///   Feature Report (`receiveFeatureReport`) fallback.
/// - Dynamic band count (`0xB4` GET / `0xB3` SET: `8 / 16 / 24 / 32` bands), gain `[-24, +12]` dB,
///   Q `[0.1, 12.0]`, filter types `PK (2)`, `LSQ (9)`, `HSQ (10)`, `LPF (3)`, `HPF (4)`.
const SMSL_XMOS_VID: u16 = 0x20B1;
const SMSL_EQ_ONLY_PIDS: &[u16] = &[0x0016, 0x0017, 0x0018];
const SMSL_SHARED_VID: u16 = 0x152A;
const SMSL_STATUS_PID: u16 = 0x889B;

const REPORT_ID: u8 = 0x01;
const SYNC: u8 = 0x77;

const CMD_SET_EQ_MODE: u8 = 0x8A;
const CMD_GET_EQ_MODE: u8 = 0x8B;
const CMD_SET_EQ_PARAMS: u8 = 0x8D;
const CMD_GET_EQ_PARAMS: u8 = 0x8E;
const CMD_GET_EQ_MODE_COUNT: u8 = 0x91;
const CMD_SAVE_EQ_MODE: u8 = 0x92;
const CMD_SET_EQ_ENABLE: u8 = 0x9D;
const CMD_GET_EQ_ENABLE: u8 = 0x9E;
const CMD_GET_FIRMWARE_VERSION: u8 = 0xA6;
const CMD_SET_EQ_BAND_COUNT: u8 = 0xB3;
const CMD_GET_EQ_BAND_COUNT: u8 = 0xB4;

const FT_BYPASS: u8 = 0;
const FT_PEAKING: u8 = 2;
const FT_LOW_PASS: u8 = 3;
const FT_HIGH_PASS: u8 = 4;
const FT_LOW_SHELF: u8 = 9;
const FT_HIGH_SHELF: u8 = 10;

const SMSL_DEFAULT_USER_SLOT_MIN: u8 = 6;
const SMSL_DEFAULT_USER_SLOT_MAX: u8 = 9;
const SMSL_MAX_BANDS: usize = 32;
const SMSL_GAIN_MIN: f32 = -24.0;
const SMSL_GAIN_MAX: f32 = 12.0;
const SMSL_Q_MIN: f32 = 0.1;
const SMSL_Q_MAX: f32 = 12.0;

const SMSL_DEFAULT_FREQS_32: [f32; 32] = [
    20.0, 25.0, 31.5, 40.0, 50.0, 63.0, 80.0, 100.0, 125.0, 160.0, 200.0, 250.0, 315.0, 400.0,
    500.0, 630.0, 800.0, 1000.0, 1250.0, 1600.0, 2000.0, 2500.0, 3150.0, 4000.0, 5000.0, 6300.0,
    8000.0, 10000.0, 12500.0, 16000.0, 18000.0, 20000.0,
];

#[derive(Debug, Clone, Copy, Default)]
struct SmslDeviceMeta {
    slot: Option<u8>,
    mode_count: Option<(u8, u8)>,
    band_count: Option<u8>,
}

pub struct SmslDriver {
    devices: Mutex<HashMap<String, SmslDeviceMeta>>,
}

impl SmslDriver {
    pub fn new() -> Self {
        Self {
            devices: Mutex::new(HashMap::new()),
        }
    }

    fn meta_for(&self, path: &str) -> SmslDeviceMeta {
        lock_unpoison(&self.devices)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or_default()
    }
}

fn is_smsl_branded(hid: &HidDeviceInfo) -> bool {
    let combined = format!(
        "{} {}",
        hid.manufacturer.as_deref().unwrap_or(""),
        hid.product.as_deref().unwrap_or("")
    )
    .to_ascii_uppercase();
    if combined.contains("FOSI")
        || combined.contains("DS3")
        || combined.contains("ZH3")
        || combined.contains("ZH1")
        || combined.contains("TOPPING")
    {
        return false;
    }
    combined.contains("SMSL")
        || combined.contains("S.M.S.L")
        || combined.contains("SU-3")
        || combined.contains("SU 3")
        || combined.contains("SU3")
        || combined.contains("D150")
}

pub fn match_smsl_label(hid: &HidDeviceInfo) -> Option<&'static str> {
    if crate::drivers::is_standard_input_hid(hid) {
        return None;
    }
    if hid.output_report_len < 63
        || (!hid.output_report_ids.is_empty() && !hid.output_report_ids.contains(&REPORT_ID))
    {
        return None;
    }
    let matches_vid_pid = (hid.vid == SMSL_XMOS_VID && SMSL_EQ_ONLY_PIDS.contains(&hid.pid))
        || (hid.vid == SMSL_SHARED_VID && hid.pid == SMSL_STATUS_PID && is_smsl_branded(hid));
    if !matches_vid_pid {
        return None;
    }
    let prod = hid.product.as_deref().unwrap_or("").to_ascii_uppercase();
    if prod.contains("SU-3") || prod.contains("SU 3") || prod.contains("SU3") {
        Some("SMSL SU-3")
    } else if prod.contains("D150") {
        Some("SMSL D150")
    } else {
        Some("SMSL PEQ")
    }
}

fn smsl_cmd(cmd: u8, args: &[u8]) -> [u8; 63] {
    crate::drivers::fosi::build_xmos_77_cmd(cmd, args)
}

fn normalize_smsl_report(raw: &[u8]) -> Option<&[u8]> {
    crate::drivers::fosi::normalize_xmos_77_report(raw)
}

pub fn select_smsl_band_tier(bands: &[PeqBand], current_count: Option<u8>) -> u8 {
    let highest_enabled = bands
        .iter()
        .enumerate()
        .take(SMSL_MAX_BANDS)
        .filter(|(_, b)| b.enabled)
        .map(|(i, _)| (i + 1) as u8)
        .max()
        .unwrap_or(0);
    let min_needed = highest_enabled.max(current_count.unwrap_or(0).min(32));
    for tier in [8u8, 16, 24, 32] {
        if min_needed <= tier {
            return tier;
        }
    }
    32
}

/// Disabled default slot used to pad SMSL readback to the full 32-band UI grid.
fn smsl_disabled_default_band(index: u8) -> PeqBand {
    let freq = SMSL_DEFAULT_FREQS_32
        .get(usize::from(index))
        .copied()
        .unwrap_or(1000.0);
    PeqBand {
        index,
        enabled: false,
        filter_type: FilterType::PK,
        freq,
        gain: 0.0,
        q: 0.75,
    }
}

/// Reads only the hardware's active tier (`8/16/24/32` bands) from the device, then
/// exposes the full 32-band grid to the editor with disabled defaults. Enabling a band
/// beyond the current tier makes `select_smsl_band_tier` raise the tier on Save so
/// `0xB3` actually switches the device; padded bands stay unwritten until then.
fn pad_smsl_bands_to_full(mut bands: Vec<PeqBand>, active_band_count: u8) -> Vec<PeqBand> {
    let start = usize::from(active_band_count).min(SMSL_MAX_BANDS);
    for i in start..SMSL_MAX_BANDS {
        bands.push(smsl_disabled_default_band(i as u8));
    }
    bands.truncate(SMSL_MAX_BANDS);
    bands
}

fn is_smsl_user_mode(mode: u8, mode_count: Option<(u8, u8)>) -> bool {
    if let Some((total, preset_count)) = mode_count {
        if total > preset_count {
            return mode >= preset_count && mode < total;
        }
    }
    (SMSL_DEFAULT_USER_SLOT_MIN..=SMSL_DEFAULT_USER_SLOT_MAX).contains(&mode)
}

fn resolve_smsl_user_slot(slot: u8, mode_count: Option<(u8, u8)>) -> u8 {
    if is_smsl_user_mode(slot, mode_count) {
        return slot;
    }
    if let Some((total, preset_count)) = mode_count {
        if total > preset_count {
            return preset_count;
        }
    }
    SMSL_DEFAULT_USER_SLOT_MIN
}

pub fn encode_smsl_band(mode: u8, index: u8, band: &PeqBand) -> [u8; 63] {
    let mut pkt = [0u8; 63];
    pkt[0] = SYNC;
    pkt[1] = CMD_SET_EQ_PARAMS;
    pkt[2] = mode;
    pkt[3] = index;
    let freq = band.freq.clamp(20.0, 20000.0);
    let q = band.q.clamp(SMSL_Q_MIN, SMSL_Q_MAX);
    let gain = band.gain.clamp(SMSL_GAIN_MIN, SMSL_GAIN_MAX);
    // Official eq-interface.js / setEqParams always writes bandwidth = freq / q at
    // byte 13 and keeps the band's gain value even when bypassed (`typeCode = 0`).
    let bw = freq / q;
    let type_code = if !band.enabled {
        FT_BYPASS
    } else {
        match band.filter_type {
            FilterType::LSQ => FT_LOW_SHELF,
            FilterType::HSQ => FT_HIGH_SHELF,
            FilterType::LP => FT_LOW_PASS,
            FilterType::HP => FT_HIGH_PASS,
            FilterType::PK => FT_PEAKING,
        }
    };
    pkt[4] = type_code;
    pkt[5..9].copy_from_slice(&freq.to_le_bytes());
    pkt[9..13].copy_from_slice(&q.to_le_bytes());
    pkt[13..17].copy_from_slice(&bw.to_le_bytes());
    pkt[17..21].copy_from_slice(&gain.to_le_bytes());
    pkt
}

pub fn parse_smsl_band(raw: &[u8], expected_idx: u8, fallback_freq: f32) -> Option<PeqBand> {
    parse_smsl_band_for_slot(raw, None, expected_idx, fallback_freq)
}

pub fn parse_smsl_band_for_slot(
    raw: &[u8],
    expected_slot: Option<u8>,
    expected_idx: u8,
    fallback_freq: f32,
) -> Option<PeqBand> {
    let body = normalize_smsl_report(raw)?;
    if body.len() < 21 || body[1] != CMD_GET_EQ_PARAMS || body[3] != expected_idx {
        return None;
    }
    if let Some(slot) = expected_slot {
        if body[2] != slot {
            return None;
        }
    }
    let type_code = body[4];
    let freq = f32::from_le_bytes([body[5], body[6], body[7], body[8]]);
    let q = f32::from_le_bytes([body[9], body[10], body[11], body[12]]);
    let gain = f32::from_le_bytes([body[17], body[18], body[19], body[20]]);

    if type_code == FT_BYPASS {
        // Official `_handleCmd8E`: `enabled = typeCode !== 0` and gain/freq/q are
        // preserved from the report rather than zeroed when bypassed.
        let freq = if freq.is_finite() {
            freq.clamp(20.0, 20000.0)
        } else {
            fallback_freq
        };
        let q = if q.is_finite() {
            q.clamp(SMSL_Q_MIN, SMSL_Q_MAX)
        } else {
            1.4
        };
        let gain = if gain.is_finite() {
            gain.clamp(SMSL_GAIN_MIN, SMSL_GAIN_MAX)
        } else {
            0.0
        };
        return Some(PeqBand {
            index: expected_idx,
            enabled: false,
            filter_type: FilterType::PK,
            freq,
            gain,
            q,
        });
    }
    if !freq.is_finite() || !q.is_finite() || !gain.is_finite() || freq < 10.0 {
        return Some(default_peq_band(expected_idx, fallback_freq));
    }
    let filter_type = match type_code {
        FT_LOW_SHELF => FilterType::LSQ,
        FT_HIGH_SHELF => FilterType::HSQ,
        FT_LOW_PASS => FilterType::LP,
        FT_HIGH_PASS => FilterType::HP,
        _ => FilterType::PK,
    };
    Some(PeqBand {
        index: expected_idx,
        enabled: true,
        filter_type,
        freq: freq.clamp(20.0, 20000.0),
        gain: gain.clamp(SMSL_GAIN_MIN, SMSL_GAIN_MAX),
        q: q.clamp(SMSL_Q_MIN, SMSL_Q_MAX),
    })
}

pub fn parse_smsl_band_count(raw: &[u8]) -> Option<u8> {
    let body = normalize_smsl_report(raw)?;
    if body.len() < 3 || body[1] != CMD_GET_EQ_BAND_COUNT {
        return None;
    }
    matches!(body[2], 8 | 16 | 24 | 32).then_some(body[2])
}

fn parse_smsl_eq_enable(raw: &[u8]) -> Option<bool> {
    let body = normalize_smsl_report(raw)?;
    (body.len() >= 3 && body[1] == CMD_GET_EQ_ENABLE).then(|| body[2] == 1)
}

fn parse_smsl_active_mode(raw: &[u8]) -> Option<u8> {
    let body = normalize_smsl_report(raw)?;
    (body.len() >= 3 && body[1] == CMD_GET_EQ_MODE).then(|| body[2])
}

struct SmslReadDecision {
    peq_enabled: bool,
    active_slot: u8,
    /// `Some(slot)` updates the cached slot; `None` keeps the existing cache.
    cache_slot: Option<u8>,
}

fn decide_smsl_read_state(
    eq_enable: Option<bool>,
    reported_mode: Option<u8>,
    cached_slot: Option<u8>,
    mode_count: Option<(u8, u8)>,
) -> Result<SmslReadDecision, String> {
    let peq_enabled =
        eq_enable.ok_or_else(|| "SMSL EQ enable status (0x9E) read failed".to_string())?;
    let mode =
        reported_mode.ok_or_else(|| "SMSL active EQ mode (0x8B) read failed".to_string())?;
    if is_smsl_user_mode(mode, mode_count) {
        Ok(SmslReadDecision {
            peq_enabled,
            active_slot: mode,
            cache_slot: Some(mode),
        })
    } else {
        // Built-in preset selected: read back the cached custom slot without switching.
        let slot = cached_slot
            .filter(|&s| is_smsl_user_mode(s, mode_count))
            .unwrap_or_else(|| resolve_smsl_user_slot(0, mode_count));
        Ok(SmslReadDecision {
            peq_enabled,
            active_slot: slot,
            cache_slot: None,
        })
    }
}

fn smsl_band_matches(expected: &PeqBand, actual: &PeqBand) -> bool {
    if expected.enabled != actual.enabled {
        return false;
    }
    if !expected.enabled {
        return true;
    }
    if expected.filter_type != actual.filter_type {
        return false;
    }
    let freq = expected.freq.clamp(20.0, 20_000.0);
    let q = expected.q.clamp(SMSL_Q_MIN, SMSL_Q_MAX);
    let gain = expected.gain.clamp(SMSL_GAIN_MIN, SMSL_GAIN_MAX);
    (freq - actual.freq).abs() <= 0.5
        && (q - actual.q).abs() <= 0.02
        && (gain - actual.gain).abs() <= 0.02
}

fn smsl_mode_body_matches(body: &[u8], target: u8) -> bool {
    body.len() >= 3 && body[1] == CMD_GET_EQ_MODE && body[2] == target
}

/// Whether a normalized `0x9D` response body (`[0x77, cmd, status, enabled, ...]`)
/// belongs to the current toggle request. Stale `0x9D` packets from a previous
/// toggle (or the 160 ms static Feature snapshot) carrying an older `enabled`
/// state are skipped until the deadline instead of failing the new toggle.
fn smsl_enable_ack_matches(body: &[u8], expected: bool) -> bool {
    body.len() >= 4
        && body[1] == CMD_SET_EQ_ENABLE
        && (body[3] == u8::from(expected) || body[2] != 0)
}

/// Same matching rule for `0xB3` band-count ACKs: ignore stale ACKs for a different tier.
fn smsl_band_count_ack_matches(body: &[u8], target_count: u8) -> bool {
    body.len() >= 4
        && body[1] == CMD_SET_EQ_BAND_COUNT
        && (body[3] == target_count || body[2] != 0)
}

/// Validates an XMOS `0x77` command ACK (`0x92`, `0x9D`, `0xB3`) whose byte 2 is the
/// status code, returning the status byte on match or an error on mismatch.
pub fn validate_smsl_ack(raw: &[u8], expected_cmd: u8) -> Result<u8, String> {
    let body =
        normalize_smsl_report(raw).ok_or_else(|| "SMSL ACK is not a 0x77 report".to_string())?;
    if body.len() < 3 || body[1] != expected_cmd {
        return Err(format!(
            "SMSL ACK command mismatch (expected 0x{expected_cmd:02X})"
        ));
    }
    Ok(body[2])
}

#[cfg(windows)]
fn query_smsl_matching(
    ch: &crate::drivers::win_hid::HidChannel,
    pkt: &[u8; 63],
    timeout_ms: u64,
    matches: impl Fn(&[u8]) -> bool,
) -> Result<Option<Vec<u8>>, String> {
    ch.send_output_payload(REPORT_ID, pkt, 600)?;
    poll_smsl_matching(ch, timeout_ms, matches)
}

/// Polls Input Reports (with a one-time Feature Report fallback at 160 ms, matching
/// the official SMSL `CommandQueue`) for a response satisfying `matches`.
#[cfg(windows)]
fn poll_smsl_matching(
    ch: &crate::drivers::win_hid::HidChannel,
    timeout_ms: u64,
    matches: impl Fn(&[u8]) -> bool,
) -> Result<Option<Vec<u8>>, String> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let feature_fallback_at = Instant::now() + Duration::from_millis(160);
    let mut tried_feature = false;
    while Instant::now() < deadline {
        let rem = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .clamp(1, 80) as u32;
        // Propagate real HID I/O errors (e.g. unplug) immediately instead of busy-spinning
        // on a dead handle for up to `timeout_ms`; normal timeouts arrive as `Ok(None)`.
        if let Some(rx) = ch.read_input_until(rem)? {
            if let Some(body) = normalize_smsl_report(&rx) {
                if matches(body) {
                    return Ok(Some(rx));
                }
            }
        }
        if !tried_feature && Instant::now() >= feature_fallback_at {
            tried_feature = true;
            if let Ok(raw) = ch.get_feature_report(REPORT_ID) {
                if let Some(body) = normalize_smsl_report(&raw) {
                    if matches(body) {
                        return Ok(Some(raw));
                    }
                }
            }
        }
    }
    Ok(None)
}

#[cfg(windows)]
fn query_smsl(
    ch: &crate::drivers::win_hid::HidChannel,
    pkt: &[u8; 63],
    expected_cmd: u8,
    timeout_ms: u64,
) -> Option<Vec<u8>> {
    query_smsl_matching(ch, pkt, timeout_ms, |body| {
        body.len() >= 2 && body[1] == expected_cmd
    })
    .ok()
    .flatten()
}

/// Switches the active mode via `0x8A` and confirms the device reports the
/// target mode through `0x8B` readback before returning success.
#[cfg(windows)]
fn set_smsl_mode_verified(
    ch: &crate::drivers::win_hid::HidChannel,
    preset: u8,
) -> Result<(), String> {
    ch.send_output_payload(REPORT_ID, &smsl_cmd(CMD_SET_EQ_MODE, &[preset]), 600)?;
    let deadline = Instant::now() + Duration::from_millis(800);
    loop {
        let matched = query_smsl_matching(
            ch,
            &smsl_cmd(CMD_GET_EQ_MODE, &[0xFF]),
            250,
            |body| smsl_mode_body_matches(body, preset),
        )?;
        if matched.is_some() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    Err(format!(
        "SMSL mode switch to {preset} could not be verified via 0x8B readback"
    ))
}

/// Reads back one band via `0x8E` for write verification.
#[cfg(windows)]
fn read_smsl_band_for_verification(
    ch: &crate::drivers::win_hid::HidChannel,
    preset: u8,
    index: u8,
    fallback_freq: f32,
) -> Result<PeqBand, String> {
    let raw = query_smsl_matching(
        ch,
        &smsl_cmd(CMD_GET_EQ_PARAMS, &[preset, index]),
        400,
        |body| {
            body.len() >= 21
                && body[1] == CMD_GET_EQ_PARAMS
                && body[2] == preset
                && body[3] == index
        },
    )?
    .ok_or_else(|| format!("SMSL band {index} (0x8E) readback timed out for mode {preset}"))?;
    parse_smsl_band_for_slot(&raw, Some(preset), index, fallback_freq)
        .ok_or_else(|| format!("SMSL band {index} (0x8E) readback was malformed for mode {preset}"))
}

impl DacDriver for SmslDriver {
    fn id(&self) -> &'static str {
        "smsl"
    }

    fn display_name(&self) -> &'static str {
        "SMSL"
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        let label = match_smsl_label(hid)?;
        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: label.to_string(),
            scheme_label: Some("SMSL WebHID PEQ (32B)".to_string()),
            peq_bands: 32,
            peq_gain_min: SMSL_GAIN_MIN,
            peq_gain_max: SMSL_GAIN_MAX,
            peq_q_max: Some(SMSL_Q_MAX),
            filter_types: vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::HSQ,
                FilterType::LP,
                FilterType::HP,
            ],
            has_peq_toggle: true,
            peq_slots: (SMSL_DEFAULT_USER_SLOT_MIN..=SMSL_DEFAULT_USER_SLOT_MAX)
                .map(|slot| {
                    ExtraControlOption::i18n_num(
                        i32::from(slot),
                        "peqSlotCustom",
                        (slot - SMSL_DEFAULT_USER_SLOT_MIN + 1) as u32,
                        "Custom",
                    )
                })
                .collect(),
            ..Default::default()
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;

        let firmware_version = query_smsl(
            &ch,
            &smsl_cmd(CMD_GET_FIRMWARE_VERSION, &[]),
            CMD_GET_FIRMWARE_VERSION,
            400,
        )
        .and_then(|raw| crate::drivers::fosi::parse_fosi_firmware_version(&raw));

        let mode_count = query_smsl(
            &ch,
            &smsl_cmd(CMD_GET_EQ_MODE_COUNT, &[]),
            CMD_GET_EQ_MODE_COUNT,
            500,
        )
        .and_then(|raw| {
            let b = normalize_smsl_report(&raw)?;
            (b.len() >= 4 && b[1] == CMD_GET_EQ_MODE_COUNT).then_some((b[2], b[3]))
        });

        let band_count = query_smsl(
            &ch,
            &smsl_cmd(CMD_GET_EQ_BAND_COUNT, &[]),
            CMD_GET_EQ_BAND_COUNT,
            400,
        )
        .and_then(|raw| parse_smsl_band_count(&raw))
        .unwrap_or(32);

        let eq_enable = query_smsl(
            &ch,
            &smsl_cmd(CMD_GET_EQ_ENABLE, &[]),
            CMD_GET_EQ_ENABLE,
            400,
        )
        .and_then(|raw| parse_smsl_eq_enable(&raw));

        let reported_mode = query_smsl(
            &ch,
            &smsl_cmd(CMD_GET_EQ_MODE, &[0xFF]),
            CMD_GET_EQ_MODE,
            500,
        )
        .and_then(|raw| parse_smsl_active_mode(&raw));

        let meta = self.meta_for(path);
        let effective_mc = mode_count.or(meta.mode_count);
        let decision = decide_smsl_read_state(eq_enable, reported_mode, meta.slot, effective_mc)?;
        let active_slot = decision.active_slot;

        let mut bands = Vec::with_capacity(SMSL_MAX_BANDS);
        for i in 0..band_count {
            let fallback_freq = SMSL_DEFAULT_FREQS_32
                .get(usize::from(i))
                .copied()
                .unwrap_or(1000.0);
            let raw = query_smsl_matching(
                &ch,
                &smsl_cmd(CMD_GET_EQ_PARAMS, &[active_slot, i]),
                400,
                |body| {
                    body.len() >= 21
                        && body[1] == CMD_GET_EQ_PARAMS
                        && body[2] == active_slot
                        && body[3] == i
                },
            )?;
            let Some(band) = raw
                .and_then(|rx| parse_smsl_band_for_slot(&rx, Some(active_slot), i, fallback_freq))
            else {
                return Err(format!(
                    "SMSL PEQ readback was incomplete at band {i}; refusing to report a flat curve"
                ));
            };
            bands.push(band);
            thread::sleep(Duration::from_millis(12));
        }
        let bands = pad_smsl_bands_to_full(bands, band_count);

        // Cache updates only after every read succeeded.
        {
            let mut guard = lock_unpoison(&self.devices);
            let meta = guard.entry(path.to_ascii_lowercase()).or_default();
            if let Some(mc) = mode_count {
                meta.mode_count = Some(mc);
            }
            meta.band_count = Some(band_count);
            if let Some(slot) = decision.cache_slot {
                meta.slot = Some(slot);
            }
        }

        Ok(HardwareState {
            firmware_version,
            peq_slot: active_slot,
            peq_enabled: decision.peq_enabled,
            bands,
            ..Default::default()
        })
    }

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("SMSL HID requires Windows".to_string())
    }

    fn apply_peq_ram(
        &self,
        path: &str,
        slot: u8,
        _global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let meta = self.meta_for(path);
            let preset = resolve_smsl_user_slot(slot, meta.mode_count);
            let target_count = select_smsl_band_tier(bands, meta.band_count);
            if meta.band_count != Some(target_count) {
                ch.send_output_payload(
                    REPORT_ID,
                    &smsl_cmd(CMD_SET_EQ_BAND_COUNT, &[target_count]),
                    600,
                )?;
                // Official setEqBandCount expects `0xB3` ACK `[status, bandCount]`
                // (timeout 1200 ms). Only status == 0 and matching count succeed.
                let raw = poll_smsl_matching(&ch, 1200, |b| {
                    smsl_band_count_ack_matches(b, target_count)
                })?
                .ok_or_else(|| "SMSL band count switch (0xB3) timed out".to_string())?;
                let status = validate_smsl_ack(&raw, CMD_SET_EQ_BAND_COUNT)?;
                let actual = normalize_smsl_report(&raw).map(|b| b[3]).unwrap_or(0);
                if status != 0 || actual != target_count {
                    return Err(format!(
                        "SMSL band count switch rejected (status={status}, reported={actual}, requested={target_count})"
                    ));
                }
                thread::sleep(Duration::from_millis(50));
            }
            set_smsl_mode_verified(&ch, preset)?;

            for i in 0..target_count {
                let fallback_freq = SMSL_DEFAULT_FREQS_32
                    .get(usize::from(i))
                    .copied()
                    .unwrap_or(1000.0);
                let band = bands
                    .get(usize::from(i))
                    .cloned()
                    .unwrap_or_else(|| smsl_disabled_default_band(i));
                let pkt = encode_smsl_band(preset, i, &band);
                ch.send_output_payload(REPORT_ID, &pkt, 600)?;
                thread::sleep(Duration::from_millis(15));
                let actual =
                    read_smsl_band_for_verification(&ch, preset, i, fallback_freq)?;
                if !smsl_band_matches(&band, &actual) {
                    return Err(format!(
                        "SMSL band {i} readback mismatch after write (mode {preset})"
                    ));
                }
            }
            // Only cache the active slot/band count after every write was verified.
            {
                let mut guard = lock_unpoison(&self.devices);
                let entry = guard.entry(path.to_ascii_lowercase()).or_default();
                entry.slot = Some(preset);
                entry.band_count = Some(target_count);
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot, bands);
            Err("SMSL HID requires Windows".to_string())
        }
    }

    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let meta = self.meta_for(path);
            let preset = resolve_smsl_user_slot(slot, meta.mode_count);
            // Official setAndSaveEqMode (`0x92 [mode]`) expects status byte at body[2]
            // (0 = success) with timeout 8000 ms.
            let raw =
                query_smsl_matching(&ch, &smsl_cmd(CMD_SAVE_EQ_MODE, &[preset]), 8000, |b| {
                    b.len() >= 3 && b[1] == CMD_SAVE_EQ_MODE
                })?
                .ok_or_else(|| "SMSL EQ save (0x92) timed out".to_string())?;
            let status = validate_smsl_ack(&raw, CMD_SAVE_EQ_MODE)?;
            if status != 0 {
                return Err(format!(
                    "SMSL EQ save rejected by firmware (status={status})"
                ));
            }
            thread::sleep(Duration::from_millis(30));
            self.set_peq_enabled(path, preset, enabled)
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot, enabled);
            Err("SMSL HID requires Windows".to_string())
        }
    }

    fn set_peq_enabled(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            ch.send_output_payload(
                REPORT_ID,
                &smsl_cmd(CMD_SET_EQ_ENABLE, &[u8::from(enabled)]),
                600,
            )?;
            // Official setEqEnable expects `0x9D` ACK `[status, enabled]` within 1000 ms.
            let raw = poll_smsl_matching(&ch, 1000, |b| smsl_enable_ack_matches(b, enabled))?
                .ok_or_else(|| "SMSL EQ enable (0x9D) timed out".to_string())?;
            let status = validate_smsl_ack(&raw, CMD_SET_EQ_ENABLE)?;
            if status != 0 {
                return Err(format!("SMSL EQ enable rejected (status={status})"));
            }
            let reported_enabled = normalize_smsl_report(&raw)
                .map(|b| b[3] == 1)
                .unwrap_or(enabled);
            if reported_enabled != enabled {
                return Err(format!(
                    "SMSL EQ enable state mismatch (reported={reported_enabled}, expected={enabled})"
                ));
            }
            if enabled {
                let meta = self.meta_for(path);
                let preset = resolve_smsl_user_slot(slot, meta.mode_count);
                set_smsl_mode_verified(&ch, preset)?;
                lock_unpoison(&self.devices)
                    .entry(path.to_ascii_lowercase())
                    .or_default()
                    .slot = Some(preset);
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot, enabled);
            Err("SMSL HID requires Windows".to_string())
        }
    }

    fn select_peq_slot(&self, path: &str, slot: u8) -> Result<(), String> {
        let meta = self.meta_for(path);
        if !is_smsl_user_mode(slot, meta.mode_count) {
            return Err(format!("Unsupported SMSL slot {slot}"));
        }
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            set_smsl_mode_verified(&ch, slot)?;
            lock_unpoison(&self.devices)
                .entry(path.to_ascii_lowercase())
                .or_default()
                .slot = Some(slot);
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot);
            Err("SMSL HID requires Windows".to_string())
        }
    }

    fn refresh_capabilities(&self, path: &str, caps: &mut DriverCapabilities) {
        let Some((total, preset_count)) = self.meta_for(path).mode_count else {
            return;
        };
        if total > preset_count && total <= 64 {
            let end = total.min(preset_count.saturating_add(16));
            caps.peq_slots = (preset_count..end)
                .map(|slot| {
                    ExtraControlOption::i18n_num(
                        i32::from(slot),
                        "peqSlotCustom",
                        (slot - preset_count + 1) as u32,
                        "Custom",
                    )
                })
                .collect();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_hid(vid: u16, pid: u16, mfr: &str, prod: &str) -> HidDeviceInfo {
        HidDeviceInfo {
            path: format!("hid://smsl-{vid:04x}-{pid:04x}"),
            transport: crate::drivers::TransportKind::Hid,
            vid,
            pid,
            version: 0,
            manufacturer: Some(mfr.into()),
            product: Some(prod.into()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0xFF00,
            usage: 1,
            input_report_len: 63,
            output_report_len: 63,
            feature_report_len: 63,
            input_report_ids: vec![REPORT_ID],
            output_report_ids: vec![REPORT_ID],
        }
    }

    #[test]
    fn smsl_probe_matches_su3_and_d150_without_claiming_fosi() {
        let drv = SmslDriver::new();
        let su3 = drv
            .probe(&mk_hid(SMSL_XMOS_VID, 0x0016, "SMSL", "SMSL SU-3"))
            .expect("SMSL SU-3 on 20B1:0016 should match");
        assert_eq!(su3.driver_name, "SMSL SU-3");
        assert_eq!(su3.peq_bands, 32);
        assert_eq!(su3.peq_gain_min, -24.0);
        assert_eq!(su3.peq_gain_max, 12.0);
        assert_eq!(su3.peq_q_max, Some(12.0));

        let d150 = drv
            .probe(&mk_hid(
                SMSL_SHARED_VID,
                SMSL_STATUS_PID,
                "SMSL",
                "SMSL D150",
            ))
            .expect("SMSL D150 on 152A:889B should match");
        assert_eq!(d150.driver_name, "SMSL D150");

        // Must never claim Fosi DS3/ZH3 on shared 152A:889B
        assert!(drv
            .probe(&mk_hid(
                SMSL_SHARED_VID,
                SMSL_STATUS_PID,
                "Fosi Audio",
                "Fosi Audio DS3"
            ))
            .is_none());
        assert!(drv
            .probe(&mk_hid(
                SMSL_SHARED_VID,
                SMSL_STATUS_PID,
                "Fosi Audio",
                "Fosi Audio ZH3"
            ))
            .is_none());
    }

    #[test]
    fn smsl_band_encode_decode_roundtrips_all_filter_types() {
        for (idx, ft, gain) in [
            (0u8, FilterType::PK, -18.5),
            (5u8, FilterType::LSQ, 6.0),
            (12u8, FilterType::HSQ, -4.25),
            (20u8, FilterType::LP, 0.0),
            (31u8, FilterType::HP, 0.0),
        ] {
            let band = PeqBand {
                index: idx,
                enabled: true,
                filter_type: ft,
                freq: 1200.0,
                gain,
                q: 2.5,
            };
            let mut pkt = encode_smsl_band(6, idx, &band);
            pkt[1] = CMD_GET_EQ_PARAMS;
            let mut raw = vec![REPORT_ID];
            raw.extend_from_slice(&pkt);
            let parsed = parse_smsl_band(&raw, idx, 1000.0).unwrap();
            assert_eq!(parsed.index, idx);
            assert!(parsed.enabled);
            assert_eq!(parsed.filter_type, ft);
            assert!((parsed.freq - 1200.0).abs() < 0.01);
            assert!((parsed.gain - gain).abs() < 0.01);
            assert!((parsed.q - 2.5).abs() < 0.01);
        }

        // Disabled band encodes FT_BYPASS (0)
        let off = PeqBand {
            index: 2,
            enabled: false,
            filter_type: FilterType::PK,
            freq: 500.0,
            gain: 3.0,
            q: 1.0,
        };
        let mut pkt = encode_smsl_band(6, 2, &off);
        assert_eq!(pkt[4], FT_BYPASS);
        assert_eq!(f32::from_le_bytes(pkt[13..17].try_into().unwrap()), 500.0); // bw = freq / q
        assert_eq!(f32::from_le_bytes(pkt[17..21].try_into().unwrap()), 3.0); // gain preserved
        pkt[1] = CMD_GET_EQ_PARAMS;
        let parsed = parse_smsl_band(&pkt, 2, 500.0).unwrap();
        assert!(!parsed.enabled);
        assert_eq!(parsed.gain, 3.0);

        // Dynamic band count parsing & tier selection
        assert_eq!(
            parse_smsl_band_count(&[REPORT_ID, SYNC, CMD_GET_EQ_BAND_COUNT, 32]),
            Some(32)
        );
        assert_eq!(
            parse_smsl_band_count(&[SYNC, CMD_GET_EQ_BAND_COUNT, 16]),
            Some(16)
        );
        assert_eq!(
            parse_smsl_band_count(&[SYNC, CMD_GET_EQ_BAND_COUNT, 12]),
            None
        );
        let ten_enabled: Vec<PeqBand> = (0..10).map(|i| default_peq_band(i, 1000.0)).collect();
        assert_eq!(select_smsl_band_tier(&ten_enabled, Some(8)), 16);
        assert_eq!(select_smsl_band_tier(&ten_enabled, Some(32)), 32);
        assert!(parse_smsl_band_for_slot(&pkt, Some(6), 2, 500.0).is_some());
        assert!(parse_smsl_band_for_slot(&pkt, Some(7), 2, 500.0).is_none());
    }

    #[test]
    fn smsl_padding_enables_band_tier_growth_from_32_band_grid() {
        let actual: Vec<PeqBand> = (0..8)
            .map(|i| default_peq_band(i, SMSL_DEFAULT_FREQS_32[i as usize]))
            .collect();
        let padded = pad_smsl_bands_to_full(actual, 8);
        assert_eq!(padded.len(), 32);
        assert_eq!(padded[8].index, 8);
        assert!(!padded[8].enabled);
        assert_eq!(padded[8].filter_type, FilterType::PK);
        assert!(!padded[31].enabled);
        assert_eq!(padded[31].freq, 20_000.0);

        // Current tier is preserved when only its own bands are active.
        assert_eq!(select_smsl_band_tier(&padded, Some(8)), 8);
        // Enabling a higher padded band raises the required hardware tier.
        let mut grown = padded.clone();
        grown[19].enabled = true;
        assert_eq!(select_smsl_band_tier(&grown, Some(8)), 24);
        grown[31].enabled = true;
        assert_eq!(select_smsl_band_tier(&grown, Some(8)), 32);
        // Tier never silently shrinks below the active device tier.
        assert_eq!(select_smsl_band_tier(&padded, Some(32)), 32);
    }

    #[test]
    fn smsl_refresh_capabilities_uses_dynamic_mode_count_slots() {
        let drv = SmslDriver::new();
        let hid = mk_hid(SMSL_XMOS_VID, 0x0016, "SMSL", "SMSL SU-3");
        let mut caps = drv.probe(&hid).unwrap();
        assert_eq!(caps.peq_slots.len(), 4);
        assert_eq!(caps.peq_slots[0].value, 6);

        lock_unpoison(&drv.devices)
            .entry(hid.path.to_ascii_lowercase())
            .or_default()
            .mode_count = Some((12, 4));
        drv.refresh_capabilities(&hid.path, &mut caps);
        assert_eq!(caps.peq_slots.len(), 8);
        assert_eq!(caps.peq_slots[0].value, 4);
        assert_eq!(caps.peq_slots[0].label, "Custom 1");
        assert_eq!(caps.peq_slots[7].value, 11);
        assert_eq!(caps.peq_slots[7].label, "Custom 8");

        // Implausible mode_count must not replace the static slot list.
        lock_unpoison(&drv.devices)
            .entry(hid.path.to_ascii_lowercase())
            .or_default()
            .mode_count = Some((200, 4));
        drv.refresh_capabilities(&hid.path, &mut caps);
        assert_eq!(caps.peq_slots.len(), 8);
        assert_eq!(caps.peq_slots[0].value, 4);
    }

    #[test]
    fn smsl_ack_validation_matches_official_status_byte() {
        // Official _handleCmd92 / _handleCmd9D / _handleCmdB3 read body[2] as status.
        assert_eq!(
            validate_smsl_ack(&[REPORT_ID, SYNC, CMD_SAVE_EQ_MODE, 0], CMD_SAVE_EQ_MODE),
            Ok(0)
        );
        assert_eq!(
            validate_smsl_ack(&[REPORT_ID, SYNC, CMD_SAVE_EQ_MODE, 2], CMD_SAVE_EQ_MODE),
            Ok(2)
        );
        assert!(
            validate_smsl_ack(&[REPORT_ID, SYNC, CMD_SET_EQ_MODE, 0], CMD_SAVE_EQ_MODE).is_err()
        );
        assert!(validate_smsl_ack(&[REPORT_ID, SYNC, CMD_SAVE_EQ_MODE], CMD_SAVE_EQ_MODE).is_err());
        assert!(validate_smsl_ack(&[0x99, 0x00, 0x00], CMD_SAVE_EQ_MODE).is_err());

        // NaN freq on a bypassed band must still decode enabled=false (never resurrect).
        let mut rx = vec![REPORT_ID, SYNC, CMD_GET_EQ_PARAMS, 6, 0, FT_BYPASS];
        rx.extend_from_slice(&f32::NAN.to_le_bytes());
        rx.extend_from_slice(&1.0_f32.to_le_bytes());
        rx.extend_from_slice(&[0u8; 4]);
        rx.extend_from_slice(&(-6.0_f32).to_le_bytes());
        let band = parse_smsl_band_for_slot(&rx, Some(6), 0, 1000.0).unwrap();
        assert!(!band.enabled);
        assert_eq!(band.gain, -6.0);

        // Toggle / tier ACK matching skips stale ACKs with a different echoed state.
        assert!(!smsl_enable_ack_matches(&[0x77, CMD_SET_EQ_ENABLE, 0, 0], true));
        assert!(smsl_enable_ack_matches(&[0x77, CMD_SET_EQ_ENABLE, 0, 1], true));
        assert!(smsl_enable_ack_matches(&[0x77, CMD_SET_EQ_ENABLE, 3, 0], true));
        assert!(!smsl_enable_ack_matches(&[0x77, CMD_SET_EQ_ENABLE, 0], true));
        assert!(!smsl_band_count_ack_matches(
            &[0x77, CMD_SET_EQ_BAND_COUNT, 0, 16],
            32
        ));
        assert!(smsl_band_count_ack_matches(
            &[0x77, CMD_SET_EQ_BAND_COUNT, 0, 32],
            32
        ));
    }

    #[test]
    fn smsl_read_state_requires_0x9e_and_0x8b_responses() {
        assert!(decide_smsl_read_state(None, Some(6), Some(7), None).is_err());
        assert!(decide_smsl_read_state(Some(true), None, Some(7), None).is_err());

        let d = decide_smsl_read_state(Some(false), Some(6), Some(7), None).unwrap();
        assert!(!d.peq_enabled);
        assert_eq!(d.active_slot, 6);
        assert_eq!(d.cache_slot, Some(6));

        // Built-in preset keeps the cached custom slot without overwriting it.
        let d = decide_smsl_read_state(Some(true), Some(0), Some(7), None).unwrap();
        assert!(d.peq_enabled);
        assert_eq!(d.active_slot, 7);
        assert_eq!(d.cache_slot, None);

        // Missing/invalid cache falls back to the default custom slot.
        let d = decide_smsl_read_state(Some(true), Some(0), None, None).unwrap();
        assert_eq!(d.active_slot, SMSL_DEFAULT_USER_SLOT_MIN);

        assert_eq!(
            parse_smsl_eq_enable(&[REPORT_ID, SYNC, CMD_GET_EQ_ENABLE, 0]),
            Some(false)
        );
        assert_eq!(
            parse_smsl_eq_enable(&[REPORT_ID, SYNC, CMD_GET_EQ_ENABLE, 1]),
            Some(true)
        );
        assert_eq!(
            parse_smsl_eq_enable(&[REPORT_ID, SYNC, CMD_SET_EQ_ENABLE, 1]),
            None
        );
        assert_eq!(
            parse_smsl_eq_enable(&[REPORT_ID, SYNC, CMD_GET_EQ_ENABLE]),
            None
        );
        assert_eq!(
            parse_smsl_active_mode(&[REPORT_ID, SYNC, CMD_GET_EQ_MODE, 6]),
            Some(6)
        );
        assert_eq!(
            parse_smsl_active_mode(&[REPORT_ID, SYNC, CMD_SET_EQ_MODE, 6]),
            None
        );
    }

    #[test]
    fn smsl_write_verification_helpers() {
        let band = PeqBand {
            index: 2,
            enabled: true,
            filter_type: FilterType::HSQ,
            freq: 1000.0,
            gain: -4.0,
            q: 1.5,
        };
        let close = PeqBand {
            freq: 1000.2,
            gain: -4.01,
            q: 1.51,
            ..band.clone()
        };
        assert!(smsl_band_matches(&band, &close));

        let wrong_gain = PeqBand {
            gain: -3.0,
            ..band.clone()
        };
        assert!(!smsl_band_matches(&band, &wrong_gain));

        let wrong_enabled = PeqBand {
            enabled: false,
            ..band.clone()
        };
        assert!(!smsl_band_matches(&band, &wrong_enabled));

        // Bypassed bands compare enabled state and preserved params, not filter type.
        let off = PeqBand {
            index: 1,
            enabled: false,
            filter_type: FilterType::LSQ,
            freq: 500.0,
            gain: 2.0,
            q: 1.0,
        };
        let off_read = PeqBand {
            filter_type: FilterType::PK,
            ..off.clone()
        };
        assert!(smsl_band_matches(&off, &off_read));

        assert!(smsl_mode_body_matches(&[SYNC, CMD_GET_EQ_MODE, 6], 6));
        assert!(!smsl_mode_body_matches(&[SYNC, CMD_GET_EQ_MODE, 7], 6));
        assert!(!smsl_mode_body_matches(&[SYNC, CMD_SET_EQ_MODE, 6], 6));
        assert!(!smsl_mode_body_matches(&[SYNC, CMD_GET_EQ_MODE], 6));
    }
}
