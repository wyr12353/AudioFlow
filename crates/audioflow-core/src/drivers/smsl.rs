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
        .take(32)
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
    if !band.enabled {
        pkt[4] = FT_BYPASS;
        pkt[5..9].copy_from_slice(&band.freq.clamp(20.0, 20000.0).to_le_bytes());
        pkt[9..13].copy_from_slice(&band.q.clamp(SMSL_Q_MIN, SMSL_Q_MAX).to_le_bytes());
        pkt[13..17].copy_from_slice(&0.0_f32.to_le_bytes());
        pkt[17..21].copy_from_slice(&0.0_f32.to_le_bytes());
        return pkt;
    }

    let type_code = match band.filter_type {
        FilterType::LSQ => FT_LOW_SHELF,
        FilterType::HSQ => FT_HIGH_SHELF,
        FilterType::LP => FT_LOW_PASS,
        FilterType::HP => FT_HIGH_PASS,
        FilterType::PK => FT_PEAKING,
    };
    let freq = band.freq.clamp(20.0, 20000.0);
    let q = band.q.clamp(SMSL_Q_MIN, SMSL_Q_MAX);
    let gain = band.gain.clamp(SMSL_GAIN_MIN, SMSL_GAIN_MAX);
    pkt[4] = type_code;
    pkt[5..9].copy_from_slice(&freq.to_le_bytes());
    pkt[9..13].copy_from_slice(&q.to_le_bytes());
    pkt[13..17].copy_from_slice(&0.0_f32.to_le_bytes());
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

    if !freq.is_finite() || !q.is_finite() || !gain.is_finite() || freq < 10.0 {
        return Some(default_peq_band(expected_idx, fallback_freq));
    }
    if type_code == FT_BYPASS {
        return Some(PeqBand {
            index: expected_idx,
            enabled: false,
            filter_type: FilterType::PK,
            freq: freq.clamp(20.0, 20000.0),
            gain: 0.0,
            q: q.clamp(SMSL_Q_MIN, SMSL_Q_MAX),
        });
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

#[cfg(windows)]
fn query_smsl_matching(
    ch: &crate::drivers::win_hid::HidChannel,
    pkt: &[u8; 63],
    timeout_ms: u64,
    matches: impl Fn(&[u8]) -> bool,
) -> Result<Option<Vec<u8>>, String> {
    ch.send_output_payload(REPORT_ID, pkt, 600)?;
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let feature_fallback_at = Instant::now() + Duration::from_millis(160);
    let mut tried_feature = false;
    while Instant::now() < deadline {
        let rem = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .clamp(1, 80) as u32;
        if let Ok(Some(rx)) = ch.read_input_until(rem) {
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
                .map(|slot| ExtraControlOption {
                    value: i32::from(slot),
                    label: format!("Custom {}", slot - SMSL_DEFAULT_USER_SLOT_MIN + 1),
                })
                .collect(),
            ..Default::default()
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;

        let firmware_version = query_smsl(&ch, &smsl_cmd(CMD_GET_FIRMWARE_VERSION, &[]), CMD_GET_FIRMWARE_VERSION, 400)
            .and_then(|raw| crate::drivers::fosi::parse_fosi_firmware_version(&raw));

        let mode_count = query_smsl(&ch, &smsl_cmd(CMD_GET_EQ_MODE_COUNT, &[]), CMD_GET_EQ_MODE_COUNT, 500)
            .and_then(|raw| {
                let b = normalize_smsl_report(&raw)?;
                (b.len() >= 4 && b[1] == CMD_GET_EQ_MODE_COUNT).then_some((b[2], b[3]))
            });

        let band_count = query_smsl(&ch, &smsl_cmd(CMD_GET_EQ_BAND_COUNT, &[]), CMD_GET_EQ_BAND_COUNT, 400)
            .and_then(|raw| parse_smsl_band_count(&raw))
            .unwrap_or(32);

        let peq_enabled = query_smsl(&ch, &smsl_cmd(CMD_GET_EQ_ENABLE, &[]), CMD_GET_EQ_ENABLE, 400)
            .and_then(|raw| {
                let b = normalize_smsl_report(&raw)?;
                (b.len() >= 3 && b[1] == CMD_GET_EQ_ENABLE).then_some(b[2] == 1)
            })
            .unwrap_or(true);

        let reported_mode = query_smsl(&ch, &smsl_cmd(CMD_GET_EQ_MODE, &[0xFF]), CMD_GET_EQ_MODE, 500)
            .and_then(|raw| {
                let b = normalize_smsl_report(&raw)?;
                (b.len() >= 3 && b[1] == CMD_GET_EQ_MODE).then_some(b[2])
            });

        let active_slot = {
            let mut guard = lock_unpoison(&self.devices);
            let meta = guard.entry(path.to_ascii_lowercase()).or_default();
            if let Some(mc) = mode_count {
                meta.mode_count = Some(mc);
            }
            let effective_mc = meta.mode_count;
            meta.band_count = Some(band_count);
            if let Some(mode) = reported_mode.filter(|&m| is_smsl_user_mode(m, effective_mc)) {
                meta.slot = Some(mode);
                mode
            } else {
                meta.slot
                    .filter(|&s| is_smsl_user_mode(s, effective_mc))
                    .unwrap_or_else(|| resolve_smsl_user_slot(0, effective_mc))
            }
        };

        let mut bands = Vec::with_capacity(usize::from(band_count));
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
            let Some(band) = raw.and_then(|rx| {
                parse_smsl_band_for_slot(&rx, Some(active_slot), i, fallback_freq)
            }) else {
                return Err(format!(
                    "SMSL PEQ readback was incomplete at band {i}; refusing to report a flat curve"
                ));
            };
            bands.push(band);
            thread::sleep(Duration::from_millis(12));
        }

        Ok(HardwareState {
            firmware_version,
            peq_slot: active_slot,
            peq_enabled,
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
                thread::sleep(Duration::from_millis(30));
            }
            ch.send_output_payload(REPORT_ID, &smsl_cmd(CMD_SET_EQ_MODE, &[preset]), 600)?;
            thread::sleep(Duration::from_millis(25));

            for i in 0..target_count {
                let fallback_freq = SMSL_DEFAULT_FREQS_32
                    .get(usize::from(i))
                    .copied()
                    .unwrap_or(1000.0);
                let pkt = if let Some(band) = bands.get(usize::from(i)) {
                    encode_smsl_band(preset, i, band)
                } else {
                    let off = PeqBand {
                        index: i,
                        enabled: false,
                        filter_type: FilterType::PK,
                        freq: fallback_freq,
                        gain: 0.0,
                        q: 0.71,
                    };
                    encode_smsl_band(preset, i, &off)
                };
                ch.send_output_payload(REPORT_ID, &pkt, 600)?;
                thread::sleep(Duration::from_millis(15));
            }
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
            let _ = query_smsl_matching(
                &ch,
                &smsl_cmd(CMD_SAVE_EQ_MODE, &[preset]),
                1500,
                |b| b.len() >= 2 && b[1] == CMD_SAVE_EQ_MODE,
            )?;
            thread::sleep(Duration::from_millis(30));
            ch.send_output_payload(
                REPORT_ID,
                &smsl_cmd(CMD_SET_EQ_ENABLE, &[u8::from(enabled)]),
                600,
            )?;
            thread::sleep(Duration::from_millis(20));
            Ok(())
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
            thread::sleep(Duration::from_millis(20));
            if enabled {
                let meta = self.meta_for(path);
                let preset = resolve_smsl_user_slot(slot, meta.mode_count);
                ch.send_output_payload(
                    REPORT_ID,
                    &smsl_cmd(CMD_SET_EQ_MODE, &[preset]),
                    600,
                )?;
                thread::sleep(Duration::from_millis(20));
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
            ch.send_output_payload(REPORT_ID, &smsl_cmd(CMD_SET_EQ_MODE, &[slot]), 600)?;
            thread::sleep(Duration::from_millis(25));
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
            .probe(&mk_hid(SMSL_SHARED_VID, SMSL_STATUS_PID, "SMSL", "SMSL D150"))
            .expect("SMSL D150 on 152A:889B should match");
        assert_eq!(d150.driver_name, "SMSL D150");

        // Must never claim Fosi DS3/ZH3 on shared 152A:889B
        assert!(drv
            .probe(&mk_hid(SMSL_SHARED_VID, SMSL_STATUS_PID, "Fosi Audio", "Fosi Audio DS3"))
            .is_none());
        assert!(drv
            .probe(&mk_hid(SMSL_SHARED_VID, SMSL_STATUS_PID, "Fosi Audio", "Fosi Audio ZH3"))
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
        pkt[1] = CMD_GET_EQ_PARAMS;
        let parsed = parse_smsl_band(&pkt, 2, 500.0).unwrap();
        assert!(!parsed.enabled);
        assert_eq!(parsed.gain, 0.0);

        // Dynamic band count parsing & tier selection
        assert_eq!(parse_smsl_band_count(&[REPORT_ID, SYNC, CMD_GET_EQ_BAND_COUNT, 32]), Some(32));
        assert_eq!(parse_smsl_band_count(&[SYNC, CMD_GET_EQ_BAND_COUNT, 16]), Some(16));
        assert_eq!(parse_smsl_band_count(&[SYNC, CMD_GET_EQ_BAND_COUNT, 12]), None);
        let ten_enabled: Vec<PeqBand> = (0..10).map(|i| default_peq_band(i, 1000.0)).collect();
        assert_eq!(select_smsl_band_tier(&ten_enabled, Some(8)), 16);
        assert_eq!(select_smsl_band_tier(&ten_enabled, Some(32)), 32);
        assert!(parse_smsl_band_for_slot(&pkt, Some(6), 2, 500.0).is_some());
        assert!(parse_smsl_band_for_slot(&pkt, Some(7), 2, 500.0).is_none());
    }
}
