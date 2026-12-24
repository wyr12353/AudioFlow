use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
#[cfg(windows)]
use std::time::{Duration, Instant};

use crate::drivers::{DacDriver, HidDeviceInfo};
use crate::model::{
    DacFilter, DacWorkMode, DriverCapabilities, ExtraControlSpec, GainMode, HardwareState, PeqBand,
    WorkModeLabels,
};
use crate::state::lock_unpoison;

/// iBasso non-PEQ HID driver covering Family B (8-byte short commands, Report ID 0) and
/// Family C (16-byte dual-DAC register writes, Report ID 0).
/// Note: iBasso Family A (DC04 Ultra / Macchiato, Report ID 0x4B, 10-band PEQ) is handled via
/// `walkplay.rs` (`IBASSO_SCHEME`) per docs/IMPLEMENTATION_HANDOVER.md §3.1 & §4.1.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IbassoFamily {
    /// 8-byte short command protocol: Nunchaku, DC-Tonfa R2R, DC07 Pro, DC-Elite (VID 0x2FC6)
    FamilyB {
        has_gain_mode: bool,
        has_medium_gain: bool,
        has_balance: bool,
        has_work_mode: bool,
        sharp_only_filters: bool,
    },
    /// 16-byte dual-chip register protocol: Macaron, DC04 Pro (VID 0x262A)
    FamilyC { has_fpga_version: bool },
}

#[derive(Debug, Clone, Default)]
struct IbassoCache {
    family: Option<IbassoFamily>,
    volume: u8,
    filter: u8,
    spdif_mode: u8,
    hp_filter: u8,
    balance: u8,
    gain: u8,
    screen_rotation: u8,
    key_control: u8,
    screen_time: u8,
    work_mode: u8,
}

/// Family C dual-DAC hardware register lookup tables (from official `ibasso.cn/uac` JS).
pub const FAMILY_C_GAIN_VALUES: [u8; 3] = [0, 32, 49];
pub const FAMILY_C_FILTER_VALUES: [u8; 5] = [66, 130, 2, 194, 34];
pub const FAMILY_C_OUTPUT_VALUES: [u8; 2] = [28, 30];
/// Official iBasso Web controller Family C (`we.VOLUME_TABLE`) attenuates the
/// hardware register as UI volume increases: index 0 -> 255, index 100 -> 0.
pub const FAMILY_C_VOLUME_TABLE: [u8; 101] = [
    255, 155, 150, 145, 140, 135, 130, 125, 120, 115, 110, 109, 108, 107, 106, 105, 104, 103, 102,
    101, 100, 99, 98, 97, 96, 95, 94, 93, 92, 91, 90, 88, 86, 84, 82, 80, 78, 76, 74, 72, 70, 68,
    66, 64, 62, 60, 58, 56, 54, 52, 50, 49, 48, 47, 46, 45, 44, 43, 42, 41, 40, 39, 38, 37, 36, 35,
    34, 33, 32, 31, 30, 29, 28, 27, 26, 25, 24, 23, 22, 21, 20, 19, 18, 17, 16, 15, 14, 13, 12, 11,
    10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0,
];

pub fn match_ibasso_non_peq(vid: u16, pid: u16) -> Option<(&'static str, IbassoFamily)> {
    match (vid, pid) {
        // Family B (8-byte short commands, Report ID 0)
        (0x2FC6, 0xF0B9) => Some((
            "iBasso Nunchaku",
            IbassoFamily::FamilyB {
                has_gain_mode: true,
                has_medium_gain: false,
                has_balance: true,
                has_work_mode: true,
                sharp_only_filters: false,
            },
        )),
        (0x2FC6, 0x6011) => Some((
            "iBasso DC-Tonfa R2R",
            IbassoFamily::FamilyB {
                has_gain_mode: true,
                has_medium_gain: false,
                has_balance: true,
                has_work_mode: false,
                sharp_only_filters: false,
            },
        )),
        (0x2FC6, 0xF0B7) => Some((
            "iBasso DC07 Pro",
            IbassoFamily::FamilyB {
                has_gain_mode: true,
                has_medium_gain: true,
                has_balance: true,
                has_work_mode: false,
                sharp_only_filters: false,
            },
        )),
        (0x2FC6, 0xF0B5) => Some((
            "iBasso DC-Elite",
            IbassoFamily::FamilyB {
                has_gain_mode: false,
                has_medium_gain: false,
                has_balance: false,
                has_work_mode: false,
                sharp_only_filters: true,
            },
        )),
        // Family C (16-byte dual-chip registers, Report ID 0)
        (0x262A, 0x1A0B) => Some((
            "iBasso Macaron",
            IbassoFamily::FamilyC {
                has_fpga_version: false,
            },
        )),
        (0x262A, 0x187F) => Some((
            "iBasso DC04 Pro",
            IbassoFamily::FamilyC {
                has_fpga_version: true,
            },
        )),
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
        Err(format!(
            "Timeout waiting for iBasso Family B cmd 0x{expect_cmd:02X}"
        ))
    }

    #[cfg(windows)]
    fn query_dc04pro_fpga(ch: &crate::drivers::win_hid::HidChannel) -> Option<String> {
        let req = build_dc04pro_fpga_read();
        ch.send_output_payload(0x00, &req, 400).ok()?;
        let deadline = Instant::now() + Duration::from_millis(350);
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(20, 120) as u32;
            let Ok(rx) = ch.read_input_vec(rem) else {
                continue;
            };
            let body = if rx.len() > 16 && rx[0] == 0x00 {
                &rx[1..]
            } else {
                &rx[..]
            };
            if body.len() >= 7 && body[0] == 88 {
                return Some(format!("1.{:02X}", body[6]));
            }
        }
        None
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
        if crate::drivers::is_standard_input_hid(hid) || hid.output_report_len < 8 {
            return None;
        }
        let (model_label, family) = match_ibasso_non_peq(hid.vid, hid.pid)?;
        {
            let mut guard = lock_unpoison(&self.cache);
            let entry = guard.entry(hid.path.to_ascii_lowercase()).or_default();
            if entry.family != Some(family) {
                entry.family = Some(family);
                if matches!(family, IbassoFamily::FamilyC { .. }) {
                    entry.volume = 50;
                    entry.balance = 10;
                }
            }
        }

        let (
            has_gain_mode,
            has_medium_gain,
            has_dac_balance,
            balance_max,
            has_dac_work_mode,
            dac_filters,
        ) = match family {
            IbassoFamily::FamilyB {
                has_gain_mode,
                has_medium_gain,
                has_balance,
                has_work_mode,
                sharp_only_filters,
            } => (
                has_gain_mode,
                has_medium_gain,
                has_balance,
                if has_balance { Some(20) } else { None },
                has_work_mode,
                if sharp_only_filters {
                    vec![DacFilter::FastPC, DacFilter::SlowPC]
                } else {
                    Vec::new()
                },
            ),
            IbassoFamily::FamilyC { .. } => (true, true, true, Some(10), true, Vec::new()),
        };

        let (dac_work_mode_labels, extra_controls) = match (hid.vid, hid.pid) {
            (0x2FC6, 0xF0B9) => (
                Some(WorkModeLabels::new(
                    "Class AB",
                    "Class AB",
                    "电子管模式",
                    "Tube Mode",
                )),
                vec![
                    ExtraControlSpec::hw_volume(0, 100, 1, 1.0, ""),
                    ExtraControlSpec::toggle("ibasso_hp_filter", "高通滤波 (HPF)", "HP Filter"),
                ],
            ),
            (0x2FC6, 0x6011) => (None, vec![ExtraControlSpec::hw_volume(0, 100, 1, 1.0, "")]),
            (0x2FC6, 0xF0B7) => (
                None,
                vec![
                    ExtraControlSpec::hw_volume(0, 100, 1, 1.0, ""),
                    ExtraControlSpec::toggle("ibasso_hp_filter", "高通滤波 (HPF)", "HP Filter"),
                    ExtraControlSpec::toggle("ibasso_spdif", "SPDIF 同轴输出", "S/PDIF Output"),
                ],
            ),
            (0x2FC6, 0xF0B5) => (
                None,
                vec![ExtraControlSpec::select(
                    "ibasso_dsd_filter",
                    "DSD 滤波器",
                    "DSD Filter",
                    &[(0, "DSD Low"), (1, "DSD Mid"), (2, "DSD High")],
                )],
            ),
            (0x262A, _) => (
                Some(WorkModeLabels::new(
                    "标准输出",
                    "Normal",
                    "Boost 高功率",
                    "Boost",
                )),
                vec![ExtraControlSpec::hw_volume(0, 100, 1, 1.0, "")],
            ),
            _ => (None, Vec::new()),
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
            shelf_q_is_slope: false,
            filter_types: Vec::new(),
            supports_ram_preview: false,
            has_peq_toggle: false,
            has_global_gain: false,
            global_gain_range_db: None,
            has_gain_mode,
            has_medium_gain,
            has_dac_filter: true,
            dac_filters,
            has_dac_work_mode,
            dac_work_mode_labels,
            has_dac_balance,
            balance_max,
            has_mic_gain: false,
            has_led_switch: false,
            has_dre_switch: false,
            has_depop_switch: false,
            peq_slots: Vec::new(),
            extra_controls,
            is_software_eq: false,
            write_only: matches!(family, IbassoFamily::FamilyC { .. }),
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
                has_gain_mode: true,
                has_medium_gain: false,
                has_balance: true,
                has_work_mode: false,
                sharp_only_filters: false,
            });

        match family {
            IbassoFamily::FamilyB {
                has_gain_mode,
                has_balance,
                has_work_mode,
                ..
            } => {
                let ch = crate::drivers::win_hid::HidChannel::open(path)?;
                let fw = Self::query_family_b(&ch, &build_family_b_read(0x58, 0xF1), 0x58, 300)
                    .ok()
                    .map(|r| format!("{}.{}.{:02X}", r[4], r[5], r[6]));

                let (filter_raw, dac_filter, hp_filter) =
                    Self::query_family_b(&ch, &build_family_b_read(0x59, 0x21), 0x59, 300)
                        .ok()
                        .map(|r| (r[4], decode_ibasso_filter(r[4]), r[5]))
                        .unwrap_or((0, DacFilter::FastPC, 0));

                let hw_volume = if has_gain_mode || has_balance {
                    Self::query_family_b(&ch, &build_family_b_read(0x42, 0x11), 0x42, 300)
                        .ok()
                        .map(|r| r[4].min(100))
                } else {
                    None
                };

                let (spdif_mode, balance_raw, gain_raw) = if has_gain_mode || has_balance {
                    Self::query_family_b(&ch, &build_family_b_read(0x60, 0x31), 0x60, 300)
                        .ok()
                        .map(|r| (r[4], r[5], r[6]))
                        .unwrap_or((0, 0, 0))
                } else {
                    (0, 0, 0)
                };

                let (screen_rotation, key_control, screen_time, work_mode_raw, dac_work_mode) =
                    if has_work_mode {
                        match Self::query_family_b(&ch, &build_family_b_read(0x61, 0x41), 0x61, 300)
                        {
                            Ok(r) => (
                                r[4],
                                r[5],
                                r[6],
                                r[7],
                                Some(decode_nunchaku_work_mode(r[7])),
                            ),
                            Err(_) => (0, 0, 0, 0, Some(DacWorkMode::ClassAB)),
                        }
                    } else {
                        (0, 0, 0, 0, None)
                    };

                {
                    let mut guard = lock_unpoison(&self.cache);
                    let e = guard.entry(key).or_default();
                    e.family = Some(family);
                    e.filter = filter_raw;
                    e.spdif_mode = spdif_mode;
                    e.hp_filter = hp_filter;
                    e.balance = balance_raw;
                    e.gain = gain_raw;
                    e.screen_rotation = screen_rotation;
                    e.key_control = key_control;
                    e.screen_time = screen_time;
                    e.work_mode = work_mode_raw;
                }

                let mut extra_values = BTreeMap::new();
                for spec in &_caps.extra_controls {
                    match spec.key.as_str() {
                        "hw_volume" => {
                            if let Some(v) = hw_volume {
                                extra_values.insert(spec.key.clone(), i32::from(v));
                            }
                        }
                        "ibasso_hp_filter" => {
                            extra_values.insert(spec.key.clone(), i32::from(hp_filter != 0));
                        }
                        "ibasso_dsd_filter" => {
                            extra_values.insert(spec.key.clone(), i32::from(hp_filter.min(2)));
                        }
                        "ibasso_spdif" => {
                            extra_values.insert(spec.key.clone(), i32::from(spdif_mode != 0));
                        }
                        _ => {}
                    }
                }

                Ok(HardwareState {
                    firmware_version: fw,
                    peq_slot: 0,
                    peq_enabled: false,
                    global_gain_db: 0.0,
                    bands: Vec::new(),
                    gain_mode: if has_gain_mode {
                        Some(decode_ibasso_gain(gain_raw))
                    } else {
                        None
                    },
                    dac_filter: Some(dac_filter),
                    dac_work_mode,
                    dac_balance: if has_balance {
                        Some((balance_raw as i8).clamp(-20, 20))
                    } else {
                        None
                    },
                    mic_gain_db: None,
                    led_enabled: None,
                    dre_enabled: None,
                    depop_enabled: None,
                    extra_values,
                    dual_channel_peq: false,
                    bands_right: Vec::new(),
                })
            }
            IbassoFamily::FamilyC { has_fpga_version } => {
                let firmware_version = if has_fpga_version {
                    crate::drivers::win_hid::HidChannel::open(path)
                        .ok()
                        .and_then(|ch| Self::query_dc04pro_fpga(&ch))
                } else {
                    None
                };
                let cached = lock_unpoison(&self.cache)
                    .get(&key)
                    .cloned()
                    .unwrap_or_default();
                let cached_balance = if cached.balance <= 20 {
                    cached.balance as i8 - 10
                } else {
                    0
                };
                let cached_volume = if cached.volume <= 100 {
                    cached.volume
                } else {
                    50
                };
                let mut extra_values = BTreeMap::new();
                extra_values.insert("hw_volume".to_string(), i32::from(cached_volume));
                Ok(HardwareState {
                    firmware_version,
                    peq_slot: 0,
                    peq_enabled: false,
                    global_gain_db: 0.0,
                    bands: Vec::new(),
                    gain_mode: Some(GainMode::Low),
                    dac_filter: Some(DacFilter::FastPC),
                    dac_work_mode: Some(DacWorkMode::ClassAB),
                    dac_balance: Some(cached_balance),
                    mic_gain_db: None,
                    led_enabled: None,
                    dre_enabled: None,
                    depop_enabled: None,
                    extra_values,
                    dual_channel_peq: false,
                    bands_right: Vec::new(),
                })
            }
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
        let entry = lock_unpoison(&self.cache)
            .get(&key)
            .cloned()
            .unwrap_or_default();
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        let g = encode_ibasso_gain(mode);
        match entry.family.unwrap_or(IbassoFamily::FamilyB {
            has_gain_mode: true,
            has_medium_gain: false,
            has_balance: true,
            has_work_mode: false,
            sharp_only_filters: false,
        }) {
            IbassoFamily::FamilyB { .. } => {
                let pkt = build_family_b_spdif_bal_gain(entry.spdif_mode, entry.balance, g);
                ch.send_output_payload(0x00, &pkt, 500)?;
                lock_unpoison(&self.cache).entry(key).or_default().gain = g;
                Ok(())
            }
            IbassoFamily::FamilyC { .. } => {
                let val = FAMILY_C_GAIN_VALUES[(g as usize).min(2)];
                ch.send_output_payload(0x00, &build_family_c_reg(21, 96, 8, 0, 0, 0, val), 500)?;
                ch.send_output_payload(0x00, &build_family_c_reg(22, 98, 8, 0, 0, 0, val), 500)
            }
        }
    }

    #[cfg(windows)]
    fn set_dac_filter(&self, path: &str, filter: DacFilter) -> Result<(), String> {
        let key = path.to_ascii_lowercase();
        let entry = lock_unpoison(&self.cache)
            .get(&key)
            .cloned()
            .unwrap_or_default();
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        let f = encode_ibasso_filter(filter);
        match entry.family.unwrap_or(IbassoFamily::FamilyB {
            has_gain_mode: true,
            has_medium_gain: false,
            has_balance: true,
            has_work_mode: false,
            sharp_only_filters: false,
        }) {
            IbassoFamily::FamilyB { .. } => {
                let pkt = build_family_b_filter(f, entry.hp_filter);
                ch.send_output_payload(0x00, &pkt, 500)?;
                lock_unpoison(&self.cache).entry(key).or_default().filter = f;
                Ok(())
            }
            IbassoFamily::FamilyC { .. } => {
                let val = FAMILY_C_FILTER_VALUES[(f as usize).min(4)];
                ch.send_output_payload(0x00, &build_family_c_reg(17, 96, 9, 0, 0, 0, val), 500)?;
                ch.send_output_payload(0x00, &build_family_c_reg(18, 98, 9, 0, 0, 0, val), 500)
            }
        }
    }

    #[cfg(windows)]
    fn set_dac_work_mode(&self, path: &str, mode: DacWorkMode) -> Result<(), String> {
        let key = path.to_ascii_lowercase();
        let entry = lock_unpoison(&self.cache)
            .get(&key)
            .cloned()
            .unwrap_or_default();
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        match entry.family {
            Some(IbassoFamily::FamilyB {
                has_work_mode: true,
                ..
            }) => {
                let wm = encode_nunchaku_work_mode(mode);
                let pkt = build_nunchaku_screen_work_mode(
                    entry.screen_rotation,
                    entry.key_control,
                    entry.screen_time,
                    wm,
                );
                ch.send_output_payload(0x00, &pkt, 500)?;
                lock_unpoison(&self.cache).entry(key).or_default().work_mode = wm;
                Ok(())
            }
            Some(IbassoFamily::FamilyC { .. }) => {
                let val = FAMILY_C_OUTPUT_VALUES[usize::from(mode == DacWorkMode::ClassH)];
                ch.send_output_payload(0x00, &build_family_c_reg(23, 96, 11, 0, 0, 0, val), 500)?;
                ch.send_output_payload(0x00, &build_family_c_reg(24, 98, 11, 0, 0, 0, val), 500)
            }
            _ => Err("This iBasso model does not support DAC work mode switching".to_string()),
        }
    }

    #[cfg(windows)]
    fn set_dac_balance(&self, path: &str, balance: i8) -> Result<(), String> {
        let key = path.to_ascii_lowercase();
        let entry = lock_unpoison(&self.cache)
            .get(&key)
            .cloned()
            .unwrap_or_default();
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        match entry.family {
            Some(IbassoFamily::FamilyB {
                has_balance: true, ..
            }) => {
                let bal = balance.clamp(-20, 20) as u8;
                let pkt = build_family_b_spdif_bal_gain(entry.spdif_mode, bal, entry.gain);
                ch.send_output_payload(0x00, &pkt, 500)?;
                lock_unpoison(&self.cache).entry(key).or_default().balance = bal;
                Ok(())
            }
            Some(IbassoFamily::FamilyC { .. }) => {
                let bal = balance.clamp(-10, 10);
                let volume = if entry.volume <= 100 {
                    entry.volume
                } else {
                    50
                };
                let (left, right) = family_c_channel_hw(volume, bal);
                write_family_c_channel_volumes(&ch, left, right)?;
                lock_unpoison(&self.cache).entry(key).or_default().balance = (bal + 10) as u8;
                Ok(())
            }
            _ => Err("This iBasso model does not support channel balance".to_string()),
        }
    }

    #[cfg(windows)]
    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        let map_key = path.to_ascii_lowercase();
        let entry = lock_unpoison(&self.cache)
            .get(&map_key)
            .cloned()
            .unwrap_or_default();
        let Some(family) = entry.family else {
            return Err("Extra controls are not supported on this iBasso model".to_string());
        };
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        if key == "hw_volume" && matches!(family, IbassoFamily::FamilyC { .. }) {
            let volume = value.clamp(0, 100) as u8;
            let raw_balance = if entry.balance <= 20 {
                entry.balance
            } else {
                10
            };
            let (left, right) = family_c_channel_hw(volume, raw_balance as i8 - 10);
            write_family_c_channel_volumes(&ch, left, right)?;
            lock_unpoison(&self.cache)
                .entry(map_key)
                .or_default()
                .volume = volume;
            return Ok(());
        }
        let IbassoFamily::FamilyB {
            has_gain_mode,
            has_balance,
            ..
        } = family
        else {
            return Err("Extra controls are not supported on this iBasso model".to_string());
        };
        match key {
            "hw_volume" => {
                if !has_gain_mode && !has_balance {
                    return Err("Hardware volume is not supported on this iBasso model".to_string());
                }
                let v = value.clamp(0, 100) as u8;
                let pkt = build_family_b_volume(v);
                ch.send_output_payload(0x00, &pkt, 500)
            }
            "ibasso_hp_filter" => {
                let hp = u8::from(value != 0);
                let pkt = build_family_b_filter(entry.filter, hp);
                ch.send_output_payload(0x00, &pkt, 500)?;
                lock_unpoison(&self.cache)
                    .entry(map_key)
                    .or_default()
                    .hp_filter = hp;
                Ok(())
            }
            "ibasso_dsd_filter" => {
                let dsd = (value.clamp(0, 2)) as u8;
                let pkt = build_family_b_filter(entry.filter, dsd);
                ch.send_output_payload(0x00, &pkt, 500)?;
                lock_unpoison(&self.cache)
                    .entry(map_key)
                    .or_default()
                    .hp_filter = dsd;
                Ok(())
            }
            "ibasso_spdif" => {
                let spdif = u8::from(value != 0);
                let pkt = build_family_b_spdif_bal_gain(spdif, entry.balance, entry.gain);
                ch.send_output_payload(0x00, &pkt, 500)?;
                lock_unpoison(&self.cache)
                    .entry(map_key)
                    .or_default()
                    .spdif_mode = spdif;
                Ok(())
            }
            _ => Err(format!("Unsupported iBasso extra control: {key}")),
        }
    }
}

pub fn build_family_b_read(cmd: u8, sub: u8) -> [u8; 8] {
    [cmd, sub, 0xFFu8.wrapping_sub(sub), 0, 0, 0, 0, 0]
}

pub fn build_family_b_volume(volume: u8) -> [u8; 8] {
    let v = volume.min(100);
    [1, 16, 239, v, v, 0, 0, 0]
}

pub fn build_family_b_filter(filter: u8, hp_filter: u8) -> [u8; 8] {
    [17, 32, 223, 0, filter, hp_filter, 0, 0]
}

pub fn build_family_b_spdif_bal_gain(spdif: u8, balance: u8, gain: u8) -> [u8; 8] {
    [25, 48, 207, 0, spdif, balance, gain, 0]
}

pub fn build_nunchaku_screen_work_mode(rot: u8, key: u8, time: u8, work_mode: u8) -> [u8; 8] {
    [25, 64, 191, 0, rot, key, time, work_mode]
}

pub fn build_dc04pro_fpga_read() -> [u8; 16] {
    let mut u = [0u8; 16];
    u[0] = 88;
    u[1] = 18;
    u[2] = 220;
    u[3] = 44;
    u[4] = 4;
    u[5] = 0;
    u[6] = 1;
    u
}

pub fn encode_nunchaku_work_mode(mode: DacWorkMode) -> u8 {
    // Nunchaku: 0 = Class AB, 1 = Tube (mapped to ClassH toggle slot)
    match mode {
        DacWorkMode::ClassAB => 0,
        DacWorkMode::ClassH => 1,
    }
}

pub fn decode_nunchaku_work_mode(raw: u8) -> DacWorkMode {
    if raw == 1 {
        DacWorkMode::ClassH
    } else {
        DacWorkMode::ClassAB
    }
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

pub fn build_family_c_reg2(cmd: u8, chip: u8, r4: u8, r5: u8, val: u8) -> [u8; 16] {
    let mut u = [0u8; 16];
    u[0] = cmd;
    u[1] = 17;
    u[2] = 160;
    u[3] = chip;
    u[4] = r4;
    u[5] = r5;
    u[6] = 1;
    u[7] = val;
    u
}

/// Mirrors `we.computeChannelHw` from the official iBasso Web controller.
pub fn family_c_channel_hw(volume: u8, balance: i8) -> (u8, u8) {
    let base = FAMILY_C_VOLUME_TABLE[usize::from(volume.min(100))];
    let delta = i16::from(balance.clamp(-10, 10));
    let mut left = i16::from(base);
    let mut right = i16::from(base);
    if delta > 0 {
        right = (right - delta).max(0);
    } else if delta < 0 {
        left = (left + delta).max(0);
    }
    (left as u8, right as u8)
}

#[cfg(windows)]
fn write_family_c_channel_volumes(
    ch: &crate::drivers::win_hid::HidChannel,
    left: u8,
    right: u8,
) -> Result<(), String> {
    ch.send_output_payload(0x00, &build_family_c_reg(1, 96, 9, 0, 1, 0, left), 500)?;
    ch.send_output_payload(0x00, &build_family_c_reg(2, 96, 9, 0, 2, 0, left), 500)?;
    ch.send_output_payload(0x00, &build_family_c_reg(9, 96, 7, 0, 0, 0, left), 500)?;
    ch.send_output_payload(0x00, &build_family_c_reg(10, 96, 7, 0, 1, 0, left), 500)?;
    ch.send_output_payload(0x00, &build_family_c_reg2(19, 162, 0, 16, left), 500)?;
    ch.send_output_payload(0x00, &build_family_c_reg(3, 98, 9, 0, 1, 0, right), 500)?;
    ch.send_output_payload(0x00, &build_family_c_reg(4, 98, 9, 0, 2, 0, right), 500)?;
    ch.send_output_payload(0x00, &build_family_c_reg(11, 98, 7, 0, 0, 0, right), 500)?;
    ch.send_output_payload(0x00, &build_family_c_reg(12, 98, 7, 0, 1, 0, right), 500)?;
    ch.send_output_payload(0x00, &build_family_c_reg2(20, 162, 0, 17, right), 500)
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
        assert_eq!(
            build_family_b_read(0x59, 0x21),
            [89, 33, 222, 0, 0, 0, 0, 0]
        );
        assert_eq!(
            build_family_b_read(0x60, 0x31),
            [96, 49, 206, 0, 0, 0, 0, 0]
        );
        assert_eq!(
            build_family_b_read(0x61, 0x41),
            [97, 65, 190, 0, 0, 0, 0, 0]
        );
        assert_eq!(build_family_b_filter(2, 1), [17, 32, 223, 0, 2, 1, 0, 0]);
        assert_eq!(
            build_family_b_spdif_bal_gain(0, 5, 2),
            [25, 48, 207, 0, 0, 5, 2, 0]
        );
        assert_eq!(
            build_nunchaku_screen_work_mode(1, 0, 2, 1),
            [25, 64, 191, 0, 1, 0, 2, 1]
        );
        assert_eq!(
            decode_nunchaku_work_mode(encode_nunchaku_work_mode(DacWorkMode::ClassH)),
            DacWorkMode::ClassH
        );

        let c_gain = build_family_c_reg(21, 96, 8, 0, 0, 0, FAMILY_C_GAIN_VALUES[2]);
        assert_eq!(&c_gain[0..12], &[21, 17, 136, 96, 0, 0, 5, 8, 0, 0, 0, 49]);
        let c_flt = build_family_c_reg(17, 96, 9, 0, 0, 0, FAMILY_C_FILTER_VALUES[0]);
        assert_eq!(c_flt[11], 66);
        let c_out = build_family_c_reg(23, 96, 11, 0, 0, 0, FAMILY_C_OUTPUT_VALUES[1]);
        assert_eq!(&c_out[0..12], &[23, 17, 136, 96, 0, 0, 5, 11, 0, 0, 0, 30]);
        assert_eq!(
            &build_family_c_reg2(19, 162, 0, 16, 200)[0..8],
            &[19, 17, 160, 162, 0, 16, 1, 200]
        );
        assert_eq!(family_c_channel_hw(0, 0), (255, 255));
        assert_eq!(family_c_channel_hw(50, 0), (50, 50));
        assert_eq!(family_c_channel_hw(50, 10), (50, 40));
        assert_eq!(family_c_channel_hw(50, -10), (40, 50));
        assert_eq!(family_c_channel_hw(100, 10), (0, 0));
        assert_eq!(&build_dc04pro_fpga_read()[..7], &[88, 18, 220, 44, 4, 0, 1]);
    }

    #[test]
    fn ibasso_non_peq_models_report_exact_caps() {
        let drv = IbassoDriver::new();
        let mk = |vid: u16, pid: u16| HidDeviceInfo {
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

        // Nunchaku: Tube/Class AB work mode + 2-level gain + balance
        let nun = drv.probe(&mk(0x2FC6, 0xF0B9)).unwrap();
        assert_eq!(nun.peq_bands, 0);
        assert!(nun.has_dac_work_mode && nun.has_gain_mode && nun.has_dac_balance);

        // DC-Elite: filter-only (FastPC / SlowPC), no gain/balance
        let elite = drv.probe(&mk(0x2FC6, 0xF0B5)).unwrap();
        assert_eq!(elite.peq_bands, 0);
        assert!(elite.has_dac_filter && !elite.has_gain_mode && !elite.has_dac_balance);
        assert_eq!(
            elite.dac_filters,
            vec![DacFilter::FastPC, DacFilter::SlowPC]
        );

        // DC07 Pro: 3-level gain + balance + filter
        let dc07p = drv.probe(&mk(0x2FC6, 0xF0B7)).unwrap();
        assert!(dc07p.has_gain_mode && dc07p.has_medium_gain && dc07p.has_dac_balance);

        // Macaron & DC04 Pro: outputMode -> dac_work_mode + 3-level gain
        for pid in [0x1A0B, 0x187F] {
            let c = drv.probe(&mk(0x262A, pid)).unwrap();
            assert_eq!(c.peq_bands, 0);
            assert!(c.has_dac_work_mode && c.has_gain_mode && c.has_medium_gain);
            assert!(c.has_dac_balance);
            assert_eq!(c.balance_max, Some(10));
            let volume = c
                .extra_controls
                .iter()
                .find(|control| control.key == "hw_volume")
                .expect("Family C hardware volume");
            assert!(matches!(
                volume.kind,
                crate::model::ExtraControlKind::Slider {
                    min: 0,
                    max: 100,
                    ..
                }
            ));
        }
    }

    #[test]
    fn family_b_volume_packet_clamps_to_100() {
        assert_eq!(build_family_b_volume(0), [1, 16, 239, 0, 0, 0, 0, 0]);
        assert_eq!(build_family_b_volume(65), [1, 16, 239, 65, 65, 0, 0, 0]);
        assert_eq!(build_family_b_volume(180), [1, 16, 239, 100, 100, 0, 0, 0]);
    }

    #[test]
    fn family_c_balance_preserves_left_and_right_offsets() {
        // Family C CS43131 attenuation register: smaller byte = louder; balance -5 lowers left reg, +5 lowers right reg
        let (l_left, r_left) = family_c_channel_hw(60, -5);
        let (l_center, r_center) = family_c_channel_hw(60, 0);
        let (l_right, r_right) = family_c_channel_hw(60, 5);
        assert!(l_left < l_center);
        assert_eq!(r_left, r_center);
        assert!(r_right < r_center);
        assert_eq!(l_right, l_center);
    }
}
