use std::collections::HashMap;
use std::sync::Mutex;
#[cfg(windows)]
use std::time::{Duration, Instant};

use crate::drivers::{DacDriver, HidDeviceInfo};
use crate::model::{DacFilter, DriverCapabilities, GainMode, HardwareState, PeqBand};
use crate::state::lock_unpoison;

/// iBasso non-PEQ HID driver covering Family B (8-byte short commands, Report ID 0) and
/// Family C (16-byte dual-DAC register writes, Report ID 0).
/// Note: iBasso Family A (DC04 Ultra / Macchiato, Report ID 0x4B, 10-band PEQ) is handled via
/// `walkplay.rs` (`IBASSO_SCHEME`) per docs/IMPLEMENTATION_HANDOVER.md §3.1 & §4.1.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IbassoFamily {
    /// 8-byte short command protocol: Nunchaku, DC-Tonfa R2R, DC07 Pro, DC-Elite (VID 0x2FC6)
    FamilyB { has_medium_gain: bool },
    /// 16-byte dual-chip register protocol: Macaron, DC04 Pro (VID 0x262A)
    FamilyC,
}

#[derive(Debug, Clone, Default)]
struct IbassoCache {
    family: Option<IbassoFamily>,
    spdif_mode: u8,
    hp_filter: u8,
    balance: u8,
    gain: u8,
}

/// Family C dual-DAC hardware register lookup tables (from official `ibasso.cn/uac` JS).
pub const FAMILY_C_GAIN_VALUES: [u8; 3] = [0, 32, 49];
pub const FAMILY_C_FILTER_VALUES: [u8; 5] = [66, 130, 2, 194, 34];

pub fn match_ibasso_non_peq(vid: u16, pid: u16) -> Option<(&'static str, IbassoFamily)> {
    match (vid, pid) {
        // Family B (8-byte short commands, Report ID 0)
        (0x2FC6, 0xF0B9) => Some(("iBasso Nunchaku", IbassoFamily::FamilyB { has_medium_gain: false })),
        (0x2FC6, 0x6011) => Some(("iBasso DC-Tonfa R2R", IbassoFamily::FamilyB { has_medium_gain: false })),
        (0x2FC6, 0xF0B7) => Some(("iBasso DC07 Pro", IbassoFamily::FamilyB { has_medium_gain: true })),
        (0x2FC6, 0xF0B5) => Some(("iBasso DC-Elite", IbassoFamily::FamilyB { has_medium_gain: false })),
        // Family C (16-byte dual-chip registers, Report ID 0)
        (0x262A, 0x1A0B) => Some(("iBasso Macaron", IbassoFamily::FamilyC)),
        (0x262A, 0x187F) => Some(("iBasso DC04 Pro", IbassoFamily::FamilyC)),
        _ => None,
    }
}

pub struct IbassoDriver {
    cache: Mutex<HashMap<String, IbassoCache>>,
}

impl IbassoDriver {
    pub fn new() -> Self {
        Self {
            cache: Mutex::new(HashMap::new()),
        }
    }

    #[cfg(windows)]
    fn query_family_b(
        ch: &crate::drivers::win_hid::HidChannel,
        cmd: &[u8; 8],
        expect_cmd: u8,
        timeout_ms: u64,
    ) -> Result<[u8; 8], String> {
        ch.send_output_payload(0x00, cmd, 500)?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(20, 150) as u32;
            let Ok(rx) = ch.read_input_vec(rem) else {
                continue;
            };
            let body = if rx.len() > 8 && rx[0] == 0x00 {
                &rx[1..]
            } else {
                &rx[..]
            };
            if body.len() >= 8 && (body[0] == expect_cmd || (body[0] == 0 && body[1] != 0)) {
                let mut out = [0u8; 8];
                out.copy_from_slice(&body[..8]);
                return Ok(out);
            }
        }
        Err(format!("Timeout waiting for iBasso Family B cmd 0x{expect_cmd:02X}"))
    }
}

impl DacDriver for IbassoDriver {
    fn id(&self) -> &'static str {
        "ibasso"
    }

    fn display_name(&self) -> &'static str {
        "iBasso"
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        // Ignore consumer media keys / keyboard interfaces
        if matches!(hid.usage_page, 0x0001 | 0x000C) {
            return None;
        }
        let (model_label, family) = match_ibasso_non_peq(hid.vid, hid.pid)?;
        lock_unpoison(&self.cache)
            .entry(hid.path.to_ascii_lowercase())
            .or_default()
            .family = Some(family);

        let (has_medium_gain, has_dac_balance, balance_max) = match family {
            IbassoFamily::FamilyB { has_medium_gain } => (has_medium_gain, true, Some(20)),
            IbassoFamily::FamilyC => (true, false, None),
        };

        // §4.1 & §5 (P2b): None of these 6 models have hardware PEQ -> peq_bands MUST be 0.
        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some(format!("{model_label} (HW Only)")),
            peq_bands: 0,
            peq_gain_min: 0.0,
            peq_gain_max: 0.0,
            peq_q_max: None,
            filter_types: Vec::new(),
            supports_ram_preview: false,
            has_peq_toggle: false,
            has_global_gain: false,
            has_gain_mode: true,
            has_medium_gain,
            has_dac_filter: true,
            dac_filters: Vec::new(),
            has_dac_work_mode: false,
            has_dac_balance,
            balance_max,
            has_mic_gain: false,
            has_led_switch: false,
            is_software_eq: false,
            write_only: matches!(family, IbassoFamily::FamilyC),
            instant_commit: true,
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let key = path.to_ascii_lowercase();
        let family = lock_unpoison(&self.cache)
            .get(&key)
            .and_then(|c| c.family)
            .unwrap_or(IbassoFamily::FamilyB {
                has_medium_gain: false,
            });

        match family {
            IbassoFamily::FamilyB { .. } => {
                let ch = crate::drivers::win_hid::HidChannel::open(path)?;
                let fw = Self::query_family_b(&ch, &build_family_b_read(0x58, 0xF1), 0x58, 300)
                    .ok()
                    .map(|r| format!("{}.{}.{:02X}", r[4], r[5], r[6]));

                let (dac_filter, hp_filter) =
                    Self::query_family_b(&ch, &build_family_b_read(0x59, 0x21), 0x59, 300)
                        .ok()
                        .map(|r| (decode_ibasso_filter(r[4]), r[5]))
                        .unwrap_or((DacFilter::FastPC, 0));

                let (spdif_mode, balance_raw, gain_raw) =
                    Self::query_family_b(&ch, &build_family_b_read(0x60, 0x31), 0x60, 300)
                        .ok()
                        .map(|r| (r[4], r[5], r[6]))
                        .unwrap_or((0, 0, 0));

                {
                    let mut guard = lock_unpoison(&self.cache);
                    let e = guard.entry(key).or_default();
                    e.family = Some(family);
                    e.spdif_mode = spdif_mode;
                    e.hp_filter = hp_filter;
                    e.balance = balance_raw;
                    e.gain = gain_raw;
                }

                Ok(HardwareState {
                    firmware_version: fw,
                    peq_slot: 0,
                    peq_enabled: false,
                    global_gain_db: 0.0,
                    bands: Vec::new(),
                    gain_mode: Some(decode_ibasso_gain(gain_raw)),
                    dac_filter: Some(dac_filter),
                    dac_work_mode: None,
                    dac_balance: Some((balance_raw as i8).clamp(-20, 20)),
                    mic_gain_db: None,
                    led_enabled: None,
                })
            }
            IbassoFamily::FamilyC => Ok(HardwareState {
                firmware_version: None,
                peq_slot: 0,
                peq_enabled: false,
                global_gain_db: 0.0,
                bands: Vec::new(),
                gain_mode: Some(GainMode::Low),
                dac_filter: Some(DacFilter::FastPC),
                dac_work_mode: None,
                dac_balance: None,
                mic_gain_db: None,
                led_enabled: None,
            }),
        }
    }

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("iBasso HID requires Windows".to_string())
    }

    fn apply_peq_ram(
        &self,
        _path: &str,
        _slot: u8,
        _global_gain_db: f32,
        _bands: &[PeqBand],
    ) -> Result<(), String> {
        Err("This iBasso model does not support hardware PEQ".to_string())
    }

    fn commit_peq_flash(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("This iBasso model does not support hardware PEQ".to_string())
    }

    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("This iBasso model does not support hardware PEQ".to_string())
    }

    #[cfg(windows)]
    fn set_gain_mode(&self, path: &str, mode: GainMode) -> Result<(), String> {
        let key = path.to_ascii_lowercase();
        let entry = lock_unpoison(&self.cache).get(&key).cloned().unwrap_or_default();
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        let g = encode_ibasso_gain(mode);
        match entry.family.unwrap_or(IbassoFamily::FamilyB { has_medium_gain: false }) {
            IbassoFamily::FamilyB { .. } => {
                let pkt = build_family_b_spdif_bal_gain(entry.spdif_mode, entry.balance, g);
                ch.send_output_payload(0x00, &pkt, 500)?;
                lock_unpoison(&self.cache).entry(key).or_default().gain = g;
                Ok(())
            }
            IbassoFamily::FamilyC => {
                let val = FAMILY_C_GAIN_VALUES[(g as usize).min(2)];
                ch.send_output_payload(0x00, &build_family_c_reg(21, 96, 8, 0, 0, 0, val), 500)?;
                ch.send_output_payload(0x00, &build_family_c_reg(22, 98, 8, 0, 0, 0, val), 500)
            }
        }
    }

    #[cfg(windows)]
    fn set_dac_filter(&self, path: &str, filter: DacFilter) -> Result<(), String> {
        let key = path.to_ascii_lowercase();
        let entry = lock_unpoison(&self.cache).get(&key).cloned().unwrap_or_default();
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        let f = encode_ibasso_filter(filter);
        match entry.family.unwrap_or(IbassoFamily::FamilyB { has_medium_gain: false }) {
            IbassoFamily::FamilyB { .. } => {
                let pkt = build_family_b_filter(f, entry.hp_filter);
                ch.send_output_payload(0x00, &pkt, 500)
            }
            IbassoFamily::FamilyC => {
                let val = FAMILY_C_FILTER_VALUES[(f as usize).min(4)];
                ch.send_output_payload(0x00, &build_family_c_reg(17, 96, 9, 0, 0, 0, val), 500)?;
                ch.send_output_payload(0x00, &build_family_c_reg(18, 98, 9, 0, 0, 0, val), 500)
            }
        }
    }

    #[cfg(windows)]
    fn set_dac_balance(&self, path: &str, balance: i8) -> Result<(), String> {
        let key = path.to_ascii_lowercase();
        let entry = lock_unpoison(&self.cache).get(&key).cloned().unwrap_or_default();
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        let bal = balance.clamp(-20, 20) as u8;
        let pkt = build_family_b_spdif_bal_gain(entry.spdif_mode, bal, entry.gain);
        ch.send_output_payload(0x00, &pkt, 500)?;
        lock_unpoison(&self.cache).entry(key).or_default().balance = bal;
        Ok(())
    }
}

pub fn build_family_b_read(cmd: u8, sub: u8) -> [u8; 8] {
    [cmd, sub, 0xFFu8.wrapping_sub(sub), 0, 0, 0, 0, 0]
}

pub fn build_family_b_filter(filter: u8, hp_filter: u8) -> [u8; 8] {
    [17, 32, 223, 0, filter, hp_filter, 0, 0]
}

pub fn build_family_b_spdif_bal_gain(spdif: u8, balance: u8, gain: u8) -> [u8; 8] {
    [25, 48, 207, 0, spdif, balance, gain, 0]
}

pub fn build_family_c_reg(cmd: u8, chip: u8, r7: u8, r8: u8, r9: u8, r10: u8, val: u8) -> [u8; 16] {
    let mut u = [0u8; 16];
    u[0] = cmd;
    u[1] = 17;
    u[2] = 136;
    u[3] = chip;
    u[6] = 5;
    u[7] = r7;
    u[8] = r8;
    u[9] = r9;
    u[10] = r10;
    u[11] = val;
    u
}

pub fn encode_ibasso_gain(mode: GainMode) -> u8 {
    match mode {
        GainMode::Low => 0,
        GainMode::Medium => 1,
        GainMode::High => 2,
    }
}

pub fn decode_ibasso_gain(raw: u8) -> GainMode {
    match raw {
        1 => GainMode::Medium,
        2 => GainMode::High,
        _ => GainMode::Low,
    }
}

/// Phase-compensated / low-latency 5-filter mapping verified from `ibasso_uac.js` (§2.5).
pub fn encode_ibasso_filter(f: DacFilter) -> u8 {
    match f {
        DacFilter::FastPC => 0,
        DacFilter::SlowPC => 1,
        DacFilter::FastLL => 2,
        DacFilter::SlowLL => 3,
        DacFilter::NonOS => 4,
    }
}

pub fn decode_ibasso_filter(raw: u8) -> DacFilter {
    match raw {
        0 => DacFilter::FastPC,
        1 => DacFilter::SlowPC,
        2 => DacFilter::FastLL,
        3 => DacFilter::SlowLL,
        _ => DacFilter::NonOS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ibasso_family_b_and_c_packets_match_js() {
        assert_eq!(build_family_b_read(0x59, 0x21), [89, 33, 222, 0, 0, 0, 0, 0]);
        assert_eq!(build_family_b_read(0x60, 0x31), [96, 49, 206, 0, 0, 0, 0, 0]);
        assert_eq!(build_family_b_filter(2, 0), [17, 32, 223, 0, 2, 0, 0, 0]);
        assert_eq!(build_family_b_spdif_bal_gain(0, 5, 2), [25, 48, 207, 0, 0, 5, 2, 0]);

        let c_gain = build_family_c_reg(21, 96, 8, 0, 0, 0, FAMILY_C_GAIN_VALUES[2]);
        assert_eq!(&c_gain[0..12], &[21, 17, 136, 96, 0, 0, 5, 8, 0, 0, 0, 49]);
        let c_flt = build_family_c_reg(17, 96, 9, 0, 0, 0, FAMILY_C_FILTER_VALUES[0]);
        assert_eq!(c_flt[11], 66);
    }

    #[test]
    fn ibasso_non_peq_models_report_zero_peq_bands() {
        let drv = IbassoDriver::new();
        for (vid, pid) in [
            (0x2FC6, 0xF0B7),
            (0x2FC6, 0xF0B9),
            (0x2FC6, 0xF0B5),
            (0x2FC6, 0x6011),
            (0x262A, 0x1A0B),
            (0x262A, 0x187F),
        ] {
            let hid = HidDeviceInfo {
                path: format!("hid://{vid:04x}_{pid:04x}"),
                transport: crate::drivers::TransportKind::Hid,
                vid,
                pid,
                version: 0,
                manufacturer: Some("iBasso".into()),
                product: None,
                serial: None,
                container_id: None,
                bt_service_uuid: None,
                usage_page: 0xFF00,
                usage: 1,
                input_report_len: 16,
                output_report_len: 16,
                feature_report_len: 0,
                input_report_ids: vec![0],
                output_report_ids: vec![0],
            };
            let caps = drv.probe(&hid).expect("iBasso non-PEQ should match");
            assert_eq!(caps.peq_bands, 0);
            assert!(caps.has_gain_mode);
            assert!(caps.has_dac_filter);
        }
    }
}
