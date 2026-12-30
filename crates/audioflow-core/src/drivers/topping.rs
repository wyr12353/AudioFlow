use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use crate::drivers::{DacDriver, HidDeviceInfo};
use crate::model::{
    opt_i18n, opt_lit, DacFilter, DriverCapabilities, ExtraControlOption, ExtraControlSpec,
    FilterType, GainMode, HardwareState, PeqBand,
};
use crate::state::lock_unpoison;

/// Topping Tune USB HID driver (`DX1 II`, `DX5 II`, `E50 II`, `D50 III`, `D90 III Discrete`,
/// `Centaurus`, `DX9 Discrete`, `D900`).
/// Shares VID 0x152A with Fosi Audio and non-PEQ Topping XMOS DACs (e.g. `E70 VELVET`),
/// so non-PEQ models are explicitly excluded even if they share PID 0x8750.
const TOPPING_VID: u16 = 0x152A;
const TOPPING_LEGACY_PID: u16 = 0x8750;
const REPORT_ID: u8 = 0x00;

const PROTO_READ_NACK: u8 = 16;
const PROTO_WRITE_NACK: u8 = 32;

const CMD_CONNECT_STATE: u16 = 0x1101;
const CMD_UPLOAD: u16 = 0x1106;
const CMD_SWITCH_MCU_CONFIG: u16 = 0x110E;
const CMD_EQ_PREVIEW: u16 = 0x111B;
const CMD_HEARTBEAT: u16 = 0x111A;
const CMD_E50II_HEARTBEAT: u16 = 0x7136;
const CMD_D900_MUTE: u16 = 0x7103;
const CMD_D900_OUTPUT_TYPE: u16 = 0x7105;
const CMD_D900_GET_SETTINGS: u16 = 0x710C;
const CMD_D900_OUTPUT_LEVEL: u16 = 0x7117;
const CMD_D900_POLARITY: u16 = 0x711D;
const CMD_D900_PEQ_STATE: u16 = 0x7132;
const CMD_D900_HEARTBEAT: u16 = 0x7134;
const CMD_AGREEMENT_CFG: u16 = 0x1120;
const CMD_CURRENT_CONFIG: u16 = 0x1206;
const CMD_MCU_EQ_ENABLE_STATE: u16 = 0x1204;
const CMD_DX1_MUTE: u16 = 0x7200;
const CMD_DX1_FILTER: u16 = 0x7300;
const CMD_DX1_OUTPUT_ROUTE: u16 = 0x7400;
const CMD_HIGH_GAIN: u16 = 0x7500;
const CMD_DX1_AUTO_STANDBY: u16 = 0x7900;
const CMD_DX1_BRIGHTNESS: u16 = 0x7A00;
const CMD_DX1_INPUT_SWITCH: u16 = 0x7B00;
const CMD_DX1_LINEOUT_MODE: u16 = 0x8101;
const CMD_CHANNEL_BAL: u16 = 0x8108;
const CMD_PREAMP_L: u16 = 0x9C01;
const CMD_ENABLE_L: u16 = 0x9C02;
const CMD_PREAMP_R: u16 = 0x9C03;
const CMD_ENABLE_R: u16 = 0x9C04;
const CMD_CONFIG_SWITCH: u16 = 0x9E01;

const D900_SETTINGS_WORDS: usize = 51;

#[derive(Debug, Clone, Copy)]
struct ToppingSpec {
    bands: u8,
    max_slots: u8,
    q_max: f32,
    freq_max: f32,
    has_hw_controls: bool,
    is_d900: bool,
    profile_switch: bool,
    heartbeat_cmd: u16,
    model_label: &'static str,
}

fn is_non_peq_topping_model(upper: &str) -> bool {
    upper.contains("E70")
        || upper.contains("E30")
        || upper.contains("D10")
        || upper.contains("D30")
        || upper.contains("DX3")
        || upper.contains("D70")
        || upper.contains("D90SE")
        || upper.contains("D90LE")
        || upper.contains("L50")
        || (upper.contains("E50") && !upper.contains("E50 II"))
}

fn is_d900_product(upper: &str) -> bool {
    let compact: String = upper
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '_' | '\t'))
        .collect();
    compact == "D900"
        || compact.ends_with("D900")
        || upper
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|token| token == "D900")
}

const DEFAULT_TOPPING_SPEC: ToppingSpec = ToppingSpec {
    bands: 11,
    max_slots: 3,
    q_max: 20.0,
    freq_max: 20_000.0,
    has_hw_controls: false,
    is_d900: false,
    profile_switch: true,
    heartbeat_cmd: CMD_HEARTBEAT,
    model_label: "Topping HID",
};

#[cfg(windows)]
fn strip_topping_report_prefix(rx: &[u8]) -> &[u8] {
    if rx.len() >= 16 && rx[0] == REPORT_ID && rx[1] == 0x22 && rx[2] == 0x33 {
        &rx[1..]
    } else {
        rx
    }
}

fn match_topping_spec(hid: &HidDeviceInfo) -> Option<ToppingSpec> {
    if hid.vid != TOPPING_VID || hid.pid == 0x88FA {
        return None;
    }
    let p = hid.product.as_deref().unwrap_or("").to_ascii_uppercase();
    if p.contains("FOSI")
        || p.contains("STEPSENSE")
        || p.contains("DS3")
        || p.contains("ZH3")
        || p.contains("ZH1")
        || p.contains("SMSL")
        || p.contains("SU-3")
        || p.contains("SU3")
        || p.contains("D150")
        || p.contains("JDS")
        || p.contains("ELEMENT")
        || is_non_peq_topping_model(&p)
    {
        return None;
    }
    if hid.output_report_len < 16 || hid.input_report_len < 16 {
        return None;
    }
    if is_d900_product(&p) {
        return Some(ToppingSpec {
            bands: 10,
            max_slots: 10,
            q_max: 15.0,
            freq_max: 22_000.0,
            is_d900: true,
            heartbeat_cmd: CMD_D900_HEARTBEAT,
            model_label: "Topping D900",
            ..DEFAULT_TOPPING_SPEC
        });
    }
    if p.contains("E50 II") {
        return Some(ToppingSpec {
            bands: 10,
            profile_switch: false,
            heartbeat_cmd: CMD_E50II_HEARTBEAT,
            model_label: "Topping E50 II",
            ..DEFAULT_TOPPING_SPEC
        });
    }
    if p.contains("D50 III") {
        return Some(ToppingSpec {
            bands: 10,
            model_label: "Topping D50 III",
            ..DEFAULT_TOPPING_SPEC
        });
    }
    if p.contains("D90 III") {
        return Some(ToppingSpec {
            bands: 10,
            model_label: "Topping D90 III",
            ..DEFAULT_TOPPING_SPEC
        });
    }
    if p.contains("CENTAURUS") {
        return Some(ToppingSpec {
            bands: 10,
            model_label: "Topping Centaurus",
            ..DEFAULT_TOPPING_SPEC
        });
    }
    if p.contains("DX9") {
        return Some(ToppingSpec {
            bands: 10,
            model_label: "Topping DX9",
            ..DEFAULT_TOPPING_SPEC
        });
    }
    if p.contains("DX1 II") {
        return Some(ToppingSpec {
            has_hw_controls: true,
            model_label: "Topping DX1 II",
            ..DEFAULT_TOPPING_SPEC
        });
    }
    if p.contains("DX5 II") {
        return Some(ToppingSpec {
            model_label: "Topping DX5 II",
            ..DEFAULT_TOPPING_SPEC
        });
    }
    if hid.pid == TOPPING_LEGACY_PID {
        return Some(DEFAULT_TOPPING_SPEC);
    }
    None
}

pub struct ToppingDriver {
    specs: Mutex<HashMap<String, ToppingSpec>>,
}

impl ToppingDriver {
    pub fn new() -> Self {
        Self {
            specs: Mutex::new(HashMap::new()),
        }
    }

    fn spec_for(&self, path: &str) -> ToppingSpec {
        lock_unpoison(&self.specs)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or(DEFAULT_TOPPING_SPEC)
    }

    #[cfg(windows)]
    fn send_frame_for(
        ch: &crate::drivers::win_hid::HidChannel,
        spec: &ToppingSpec,
        cmd: u16,
        data: i32,
        proto: u8,
    ) -> Result<(), String> {
        let cur_frame = if spec.is_d900 { 0 } else { 1 };
        let frame = build_topping_frame_ex(cmd, data, proto, 1, cur_frame);
        ch.send_output_payload(REPORT_ID, &frame, 600)
    }

    #[cfg(windows)]
    fn send_heartbeat(ch: &crate::drivers::win_hid::HidChannel, spec: &ToppingSpec) {
        let _ = Self::send_frame_for(ch, spec, spec.heartbeat_cmd, 1, PROTO_WRITE_NACK);
    }

    #[cfg(windows)]
    fn send_and_ack(
        ch: &crate::drivers::win_hid::HidChannel,
        spec: &ToppingSpec,
        cmd: u16,
        data: i32,
        proto: u8,
        timeout_ms: u64,
    ) -> Result<ToppingFrame, String> {
        Self::send_and_ack_stashing(ch, spec, cmd, data, proto, timeout_ms, None)
    }

    /// `send_and_ack` that preserves interleaved `0x1106` upload frames into
    /// `upload_stash` instead of dropping them when `read_state` is listening.
    #[cfg(windows)]
    fn send_and_ack_stashing(
        ch: &crate::drivers::win_hid::HidChannel,
        spec: &ToppingSpec,
        cmd: u16,
        data: i32,
        proto: u8,
        timeout_ms: u64,
        mut upload_stash: Option<&mut VecDeque<ToppingFrame>>,
    ) -> Result<ToppingFrame, String> {
        Self::send_frame_for(ch, spec, cmd, data, proto)?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .max(1) as u32;
            let Some(rx) = ch.read_input_until(rem)? else {
                continue;
            };
            let Some(frame) = parse_topping_frame(strip_topping_report_prefix(&rx)) else {
                continue;
            };
            if frame.cmd == cmd {
                return Ok(frame);
            }
            if frame.cmd == CMD_UPLOAD {
                if let Some(stash) = upload_stash.as_deref_mut() {
                    // Bound memory if the device streams continuously on an unacked command.
                    if stash.len() < 1024 {
                        stash.push_back(frame);
                    }
                }
            }
        }
        Err(format!("Timeout waiting for Topping CMD 0x{cmd:04X}"))
    }

    #[cfg(windows)]
    fn switch_eq_and_wait(
        ch: &crate::drivers::win_hid::HidChannel,
        spec: &ToppingSpec,
        profile: i32,
        expected_enabled: bool,
    ) -> Result<(), String> {
        Self::send_frame_for(ch, spec, CMD_SWITCH_MCU_CONFIG, profile, PROTO_WRITE_NACK)?;
        let deadline = Instant::now() + Duration::from_millis(1500);
        let mut command_ack = false;
        let mut last_reported = None;
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .max(1) as u32;
            let Some(rx) = ch.read_input_until(rem)? else {
                continue;
            };
            let Some(frame) = parse_topping_frame(strip_topping_report_prefix(&rx)) else {
                continue;
            };
            if frame.cmd == CMD_SWITCH_MCU_CONFIG {
                command_ack = true;
            }
            if frame.cmd == CMD_MCU_EQ_ENABLE_STATE {
                let reported = decode_topping_eq_enabled(frame.data as u32);
                last_reported = Some(reported);
                if reported == expected_enabled {
                    return Ok(());
                }
            }
        }
        // When the command itself was ACKed and no contradicting 0x1204 arrived (e.g. re-saving
        // the already active profile or E50 II where 0x110E does not broadcast a state transition),
        // treat the passive 0x1204 confirmation as best-effort matching upstream toppingUsbHidHandler.js.
        if command_ack && last_reported.is_none() {
            return Ok(());
        }
        Err(format!(
            "Timeout waiting for Topping 0x1204 EQ state={expected_enabled} \
             (last={last_reported:?}, switch_ack={command_ack})"
        ))
    }

    #[cfg(windows)]
    fn write_band_channels(
        ch: &crate::drivers::win_hid::HidChannel,
        spec: &ToppingSpec,
        idx: usize,
        left: Option<ToppingWireBand>,
        right: Option<ToppingWireBand>,
    ) -> Result<(), String> {
        for (ch_off, band) in [(0u16, left), (5u16, right)] {
            let Some(band) = band else {
                continue;
            };
            for (cmd, value) in topping_band_channel_commands(idx, &band, ch_off) {
                Self::send_and_ack(ch, spec, cmd, value, PROTO_WRITE_NACK, 800)?;
            }
        }
        Ok(())
    }

    /// Shared PEQ RAM writer. `right_bands == None` is a single-channel edit: only the
    /// left channel commands (`ch_off = 0`) are sent so the device's independent right
    /// channel is preserved. `Some` writes both channels independently.
    #[cfg(windows)]
    fn write_peq_channels(
        &self,
        path: &str,
        slot: u8,
        global_gain_db: f32,
        left_bands: &[PeqBand],
        right_bands: Option<&[PeqBand]>,
    ) -> Result<(), String> {
        let spec = self.spec_for(path);
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        let max_slot = spec.max_slots.saturating_sub(1);

        if spec.is_d900 {
            let target_slot = slot.min(max_slot);
            Self::send_frame_for(
                &ch,
                &spec,
                CMD_SWITCH_MCU_CONFIG,
                i32::from(target_slot),
                PROTO_WRITE_NACK,
            )?;
            thread::sleep(Duration::from_millis(120));
        } else if spec.profile_switch && slot <= max_slot {
            let live =
                Self::send_and_ack(&ch, &spec, CMD_CURRENT_CONFIG, 0, PROTO_READ_NACK, 350)
                    .ok()
                    .and_then(|f| decode_topping_current_config_slot(f.data, max_slot));
            if live != Some(slot) {
                Self::send_and_ack(
                    &ch,
                    &spec,
                    CMD_SWITCH_MCU_CONFIG,
                    i32::from(slot),
                    PROTO_WRITE_NACK,
                    800,
                )?;
                thread::sleep(Duration::from_millis(400));
                let after =
                    Self::send_and_ack(&ch, &spec, CMD_CURRENT_CONFIG, 0, PROTO_READ_NACK, 350)
                        .ok()
                        .and_then(|f| decode_topping_current_config_slot(f.data, max_slot));
                if after != Some(slot) {
                    return Err(format!(
                        "Topping failed to activate config slot {slot} (active slot {:?})",
                        after
                    ));
                }
            }
        }
        Self::send_heartbeat(&ch, &spec);

        let preamp_raw = encode_topping_preamp(global_gain_db);
        Self::send_and_ack(&ch, &spec, CMD_PREAMP_L, preamp_raw, PROTO_WRITE_NACK, 800)?;
        Self::send_and_ack(&ch, &spec, CMD_ENABLE_L, 1, PROTO_WRITE_NACK, 800)?;
        Self::send_and_ack(&ch, &spec, CMD_PREAMP_R, preamp_raw, PROTO_WRITE_NACK, 800)?;
        Self::send_and_ack(&ch, &spec, CMD_ENABLE_R, 1, PROTO_WRITE_NACK, 800)?;
        Self::send_heartbeat(&ch, &spec);

        for idx in 0..usize::from(spec.bands) {
            let left_wire = left_bands
                .get(idx)
                .map(|band| topping_wire_band(band, &spec))
                .unwrap_or_else(default_topping_wire_band);
            // Missing right bands are skipped (not overwritten with a default) so the
            // device keeps its existing right-channel filter.
            let right_wire = right_bands
                .and_then(|bands| bands.get(idx))
                .map(|band| topping_wire_band(band, &spec));
            Self::write_band_channels(&ch, &spec, idx, Some(left_wire), right_wire)?;
            Self::send_heartbeat(&ch, &spec);
        }
        if spec.is_d900 {
            // D900 firmware expects an 11th reserved flat disabled band (`idx = 10`)
            // per official `home.toppingaudio.com` Module 89988.
            let reserved = default_topping_wire_band();
            let right_reserved = right_bands.map(|_| reserved);
            Self::write_band_channels(&ch, &spec, 10, Some(reserved), right_reserved)?;
            Self::send_heartbeat(&ch, &spec);
            Self::send_and_ack(&ch, &spec, CMD_CONFIG_SWITCH, 0, PROTO_WRITE_NACK, 1000)?;
        } else {
            Self::send_and_ack(&ch, &spec, CMD_CONFIG_SWITCH, 0, PROTO_WRITE_NACK, 1000)?;
            Self::send_frame_for(&ch, &spec, CMD_EQ_PREVIEW, 1, PROTO_WRITE_NACK)?;
        }
        Ok(())
    }
}

impl DacDriver for ToppingDriver {
    fn id(&self) -> &'static str {
        "topping"
    }

    fn display_name(&self) -> &'static str {
        "Topping"
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if crate::drivers::is_standard_input_hid(hid) {
            return None;
        }
        let spec = match_topping_spec(hid)?;
        lock_unpoison(&self.specs).insert(hid.path.to_ascii_lowercase(), spec);

        let extra_controls = if spec.has_hw_controls {
            vec![
                ExtraControlSpec::select(
                    "dx1_output_route",
                    &[
                        opt_i18n(0, "optHeadphone", "Headphone"),
                        opt_i18n(1, "optLineOut", "Line Out"),
                        opt_i18n(2, "optBalanced", "Balanced"),
                    ],
                ),
                ExtraControlSpec::select(
                    "dx1_input_switch",
                    &[opt_lit(0, "USB"), opt_i18n(1, "optOptical", "Optical")],
                ),
                ExtraControlSpec::select(
                    "dx1_filter",
                    &[
                        opt_lit(0, "F1"),
                        opt_lit(1, "F2"),
                        opt_lit(2, "F3"),
                        opt_lit(3, "F4"),
                        opt_lit(4, "F5"),
                        opt_lit(5, "F6"),
                        opt_lit(6, "F7"),
                        opt_lit(7, "F8"),
                    ],
                ),
                ExtraControlSpec::select(
                    "dx1_lineout_mode",
                    &[
                        opt_i18n(0, "optPreamp", "Preamp"),
                        opt_i18n(1, "optPureDac", "Pure DAC"),
                    ],
                ),
                ExtraControlSpec::select(
                    "dx1_brightness",
                    &[
                        opt_i18n(0, "optLow", "Low"),
                        opt_i18n(1, "optMid", "Mid"),
                        opt_i18n(2, "optHigh", "High"),
                        opt_i18n(3, "optAuto", "Auto"),
                    ],
                ),
                ExtraControlSpec::toggle("dx1_auto_standby"),
                ExtraControlSpec::toggle("dx1_mute"),
            ]
        } else if spec.is_d900 {
            vec![
                ExtraControlSpec::select(
                    "d900_output_type",
                    &[
                        opt_lit(0, "DAC"),
                        opt_i18n(1, "optPreamp", "Preamp"),
                        opt_i18n(2, "optAll", "All"),
                    ],
                ),
                ExtraControlSpec::select(
                    "d900_output_level",
                    &[opt_lit(0, "4V"), opt_lit(1, "5V")],
                ),
                ExtraControlSpec::select(
                    "d900_polarity",
                    &[
                        opt_i18n(0, "optStandard", "Standard"),
                        opt_i18n(1, "optReverse", "Reverse"),
                    ],
                ),
                ExtraControlSpec::toggle("d900_mute"),
            ]
        } else {
            Vec::new()
        };

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some(format!("{} ({}B PEQ)", spec.model_label, spec.bands)),
            peq_bands: spec.bands,
            peq_gain_min: -12.0,
            peq_gain_max: 12.0,
            peq_q_max: Some(spec.q_max),
            filter_types: vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::HSQ,
                FilterType::LP,
                FilterType::HP,
            ],
            // Full L+R push sends ~110 frames; apply explicitly on Save
            has_peq_toggle: true,
            has_global_gain: true,
            has_gain_mode: spec.has_hw_controls,
            // DX1 II exposes full 8-mode DAC filter in `extra_controls` (`dx1_filter`) to avoid truncating modes 5..7.
            has_dac_balance: spec.has_hw_controls,
            peq_slots: if spec.profile_switch {
                (0..i32::from(spec.max_slots))
                    .map(|i| {
                        ExtraControlOption::i18n_num(i, "peqSlotProfile", (i + 1) as u32, "Profile")
                    })
                    .collect()
            } else {
                Vec::new()
            },
            extra_controls,
            ..Default::default()
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let spec = self.spec_for(path);
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;

        // Handshake starts the 0x1106 multiframe profile broadcast (never probe 0x9XYY directly — they write!)
        let connect_data = if spec.is_d900 { 2 } else { 1 };
        let _ = Self::send_frame_for(
            &ch,
            &spec,
            CMD_CONNECT_STATE,
            connect_data,
            PROTO_WRITE_NACK,
        );
        thread::sleep(Duration::from_millis(80));
        let _ = Self::send_frame_for(&ch, &spec, CMD_AGREEMENT_CFG, 1, PROTO_WRITE_NACK);
        thread::sleep(Duration::from_millis(80));

        let mut d900_settings: Option<D900Settings> = None;
        let mut d900_settings_buf: BTreeMap<u8, u32> = BTreeMap::new();
        let mut current_cfg_raw: Option<i32> = None;
        let mut live_slot: Option<u8> = None;
        let max_slot = spec.max_slots.saturating_sub(1);
        // Frames captured while `send_and_ack` awaits `0x1206` must not be lost: upstream
        // warns that `connectState` restarts the 0x1106 broadcast ~0.17 s later.
        let mut upload_inbox: VecDeque<ToppingFrame> = VecDeque::new();

        if spec.is_d900 {
            let _ = Self::send_frame_for(&ch, &spec, CMD_D900_GET_SETTINGS, 0, PROTO_READ_NACK);
            thread::sleep(Duration::from_millis(30));
        } else {
            let current_cfg = Self::send_and_ack_stashing(
                &ch,
                &spec,
                CMD_CURRENT_CONFIG,
                0,
                PROTO_READ_NACK,
                350,
                Some(&mut upload_inbox),
            )
            .map_err(|error| {
                format!(
                    "Topping active profile readback failed ({error}); refusing to assume profile 0"
                )
            })?;
            current_cfg_raw = Some(current_cfg.data);
            if current_cfg.data == -1 {
                // `-1` means global PEQ is currently disabled; read profile 0 so
                // controls and the PEQ toggle remain usable.
                live_slot = Some(0);
            } else {
                live_slot = decode_topping_current_config_slot(current_cfg.data, max_slot);
                if live_slot.is_none() {
                    return Err(format!(
                        "Topping active profile readback returned invalid slot {}",
                        current_cfg.data
                    ));
                }
            }
        }
        let _ = Self::send_frame_for(&ch, &spec, CMD_UPLOAD, 0, PROTO_READ_NACK);

        // Collect the exact live profile from the 0x1106 upload stream (indexed by true
        // profile ordinal), plus passive state broadcasts (DX1 II controls / 0x1204 / D900 0x710C).
        let mut upload = ToppingUploadAssembler::default();
        let mut dx1_passive = Dx1PassiveState::default();
        let mut passive_eq_enabled: Option<bool> = None;
        let mut extra_values: BTreeMap<String, i32> = BTreeMap::new();

        let deadline = Instant::now() + Duration::from_millis(5500);
        let mut next_hb = Instant::now();
        while Instant::now() < deadline {
            if let Some(stashed) = upload_inbox.pop_front() {
                upload.feed(stashed);
                if upload.malformed_header {
                    break;
                }
                if let Some(slot) = live_slot {
                    if upload.profile(slot).is_some() && (!spec.is_d900 || d900_settings.is_some())
                    {
                        break;
                    }
                }
                continue;
            }
            if Instant::now() >= next_hb {
                Self::send_heartbeat(&ch, &spec);
                next_hb = Instant::now() + Duration::from_millis(900);
            }
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let wait = (deadline - now).min(next_hb.saturating_duration_since(now));
            let rem = wait.as_millis().max(1) as u32;
            let rx = match ch.read_input_vec(rem) {
                Ok(rx) => rx,
                Err(err) if err.contains("timed out") => continue,
                Err(_) => break,
            };
            let Some(frame) = parse_topping_frame(strip_topping_report_prefix(&rx)) else {
                continue;
            };
            if frame.cmd == CMD_MCU_EQ_ENABLE_STATE {
                passive_eq_enabled = Some(decode_topping_eq_enabled(frame.data as u32));
                continue;
            }
            if spec.is_d900 && frame.cmd == CMD_D900_GET_SETTINGS {
                if let Some(parsed) = ingest_d900_settings_frame(&mut d900_settings_buf, frame) {
                    let slot = parsed.peq_index.min(max_slot);
                    live_slot = Some(slot);
                    extra_values.insert("d900_output_type".to_string(), parsed.output_type);
                    extra_values.insert("d900_output_level".to_string(), parsed.output_level);
                    extra_values.insert("d900_polarity".to_string(), parsed.polarity);
                    extra_values.insert("d900_mute".to_string(), i32::from(parsed.muted));
                    d900_settings = Some(parsed);
                    if upload.profile(slot).is_some() {
                        break;
                    }
                }
                continue;
            }
            if spec.has_hw_controls
                && ingest_dx1_passive_frame(&mut dx1_passive, &mut extra_values, frame)
            {
                continue;
            }
            if frame.cmd != CMD_UPLOAD {
                continue;
            }
            upload.feed(frame);
            if upload.malformed_header {
                // A malformed upload header cannot be completed; stop
                // immediately instead of waiting for the 5.5 s deadline.
                break;
            }
            if let Some(slot) = live_slot {
                if upload.profile(slot).is_some() && (!spec.is_d900 || d900_settings.is_some()) {
                    break;
                }
            }
        }

        // Never substitute profile 0 (or another positional slot) for `live_slot`: doing so
        // would label a different profile's curve as the live profile and overwrite `live_slot`
        // on the next Save.
        let live_slot = live_slot.ok_or_else(|| {
            "Topping active profile is unknown; refusing to assume profile 0".to_string()
        })?;
        let Some(words) = upload.profile(live_slot) else {
            return Err(format!(
                "Topping PEQ readback did not capture live profile {live_slot}; refusing to substitute another profile or report defaults"
            ));
        };
        let enabled = d900_settings
            .map(|s| s.peq_enabled)
            .or(passive_eq_enabled)
            .or_else(|| (current_cfg_raw == Some(-1)).then_some(false))
            .or_else(|| words.get(&4).map(|v| *v == 1))
            .ok_or_else(|| "Topping PEQ readback missing enable word".to_string())?;
        let preamp_word = words
            .get(&5)
            .copied()
            .ok_or_else(|| "Topping PEQ readback missing preamp word".to_string())?;
        let preamp = decode_topping_preamp(preamp_word);
        let (bands, bands_right_raw) =
            decode_topping_profile_bands(words, spec.bands, spec.freq_max, spec.q_max)?;
        let dual_channel_peq = bands != bands_right_raw;
        let bands_right = if dual_channel_peq {
            bands_right_raw
        } else {
            Vec::new()
        };
        let (peq_enabled, global_gain_db) = (enabled, preamp);

        Ok(HardwareState {
            peq_slot: live_slot,
            peq_enabled,
            global_gain_db,
            bands,
            dual_channel_peq,
            bands_right,
            gain_mode: if spec.has_hw_controls {
                dx1_passive.gain_mode
            } else {
                None
            },
            dac_filter: dx1_passive.filter,
            dac_balance: if spec.has_hw_controls {
                dx1_passive.balance
            } else {
                None
            },
            extra_values,
            ..Default::default()
        })
    }

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("Topping HID requires Windows".to_string())
    }

    fn apply_peq_ram(
        &self,
        path: &str,
        slot: u8,
        global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        #[cfg(windows)]
        {
            // Stereo-linked edit: Topping stores L and R independently, so write
            // `bands` to both channels so the right channel never goes stale.
            self.write_peq_channels(path, slot, global_gain_db, bands, Some(bands))
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot, global_gain_db, bands);
            Err("Topping HID requires Windows".to_string())
        }
    }

    fn apply_dual_peq_ram(
        &self,
        path: &str,
        slot: u8,
        global_gain_db: f32,
        left_bands: &[PeqBand],
        right_bands: &[PeqBand],
    ) -> Result<(), String> {
        #[cfg(windows)]
        {
            self.write_peq_channels(
                path,
                slot,
                global_gain_db,
                left_bands,
                Some(right_bands),
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot, global_gain_db, left_bands, right_bands);
            Err("Topping HID requires Windows".to_string())
        }
    }

    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        self.set_peq_enabled(path, slot, enabled)
    }

    fn set_peq_enabled(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let spec = self.spec_for(path);
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            if spec.is_d900 {
                if enabled {
                    let target = i32::from(slot.min(spec.max_slots.saturating_sub(1)));
                    Self::send_frame_for(
                        &ch,
                        &spec,
                        CMD_SWITCH_MCU_CONFIG,
                        target,
                        PROTO_WRITE_NACK,
                    )?;
                    thread::sleep(Duration::from_millis(60));
                }
                Self::send_frame_for(
                    &ch,
                    &spec,
                    CMD_D900_PEQ_STATE,
                    i32::from(enabled),
                    PROTO_WRITE_NACK,
                )?;
                thread::sleep(Duration::from_millis(60));
                return Ok(());
            }
            let profile = topping_switch_profile(spec.profile_switch, slot, enabled);
            Self::switch_eq_and_wait(&ch, &spec, profile, enabled)
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot, enabled);
            Err("Topping HID requires Windows".to_string())
        }
    }

    fn select_peq_slot(&self, path: &str, slot: u8) -> Result<(), String> {
        #[cfg(windows)]
        {
            let spec = self.spec_for(path);
            if !spec.profile_switch {
                return Err("This Topping model does not support profile switching".to_string());
            }
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let max_slot = i32::from(spec.max_slots.saturating_sub(1));
            let profile = i32::from(slot).clamp(0, max_slot);
            if spec.is_d900 {
                Self::send_frame_for(&ch, &spec, CMD_SWITCH_MCU_CONFIG, profile, PROTO_WRITE_NACK)?;
                thread::sleep(Duration::from_millis(100));
                Self::send_and_ack(&ch, &spec, CMD_CONFIG_SWITCH, 0, PROTO_WRITE_NACK, 1000)?;
                thread::sleep(Duration::from_millis(60));
                return Ok(());
            }
            Self::send_and_ack(
                &ch,
                &spec,
                CMD_SWITCH_MCU_CONFIG,
                profile,
                PROTO_WRITE_NACK,
                800,
            )?;
            Self::send_and_ack(&ch, &spec, CMD_CONFIG_SWITCH, 0, PROTO_WRITE_NACK, 1000)?;
            thread::sleep(Duration::from_millis(60));
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot);
            Err("Topping HID requires Windows".to_string())
        }
    }

    fn set_dac_filter(&self, path: &str, filter: DacFilter) -> Result<(), String> {
        #[cfg(windows)]
        {
            let spec = self.spec_for(path);
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            Self::send_frame_for(
                &ch,
                &spec,
                CMD_DX1_FILTER,
                encode_topping_filter(filter),
                PROTO_WRITE_NACK,
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, filter);
            Err("Topping HID requires Windows".to_string())
        }
    }

    fn set_gain_mode(&self, path: &str, mode: GainMode) -> Result<(), String> {
        let high_gain = mode == GainMode::High;
        #[cfg(windows)]
        {
            let spec = self.spec_for(path);
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            Self::send_and_ack(
                &ch,
                &spec,
                CMD_HIGH_GAIN,
                if high_gain { 1 } else { 0 },
                PROTO_WRITE_NACK,
                800,
            )
            .map(|_| ())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, high_gain);
            Err("Topping HID requires Windows".to_string())
        }
    }

    fn set_dac_balance(&self, path: &str, balance: i8) -> Result<(), String> {
        #[cfg(windows)]
        {
            let spec = self.spec_for(path);
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            Self::send_and_ack(
                &ch,
                &spec,
                CMD_CHANNEL_BAL,
                balance as i32,
                PROTO_WRITE_NACK,
                800,
            )
            .map(|_| ())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, balance);
            Err("Topping HID requires Windows".to_string())
        }
    }

    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        let spec = self.spec_for(path);
        let (cmd, wire_val) = match key {
            "dx1_output_route" if spec.has_hw_controls => (CMD_DX1_OUTPUT_ROUTE, value.clamp(0, 2)),
            "dx1_input_switch" if spec.has_hw_controls => (CMD_DX1_INPUT_SWITCH, value.clamp(0, 1)),
            "dx1_filter" if spec.has_hw_controls => (CMD_DX1_FILTER, value.clamp(0, 7)),
            "dx1_lineout_mode" if spec.has_hw_controls => (CMD_DX1_LINEOUT_MODE, value.clamp(0, 1)),
            "dx1_brightness" if spec.has_hw_controls => (CMD_DX1_BRIGHTNESS, value.clamp(0, 3)),
            // DX1 II autoStandby is inverted on wire (`+!enabled`)
            "dx1_auto_standby" if spec.has_hw_controls => {
                (CMD_DX1_AUTO_STANDBY, i32::from(value == 0))
            }
            "dx1_mute" if spec.has_hw_controls => (CMD_DX1_MUTE, i32::from(value != 0)),
            "d900_output_type" if spec.is_d900 => (CMD_D900_OUTPUT_TYPE, value.clamp(0, 2)),
            "d900_output_level" if spec.is_d900 => (CMD_D900_OUTPUT_LEVEL, value.clamp(0, 1)),
            "d900_polarity" if spec.is_d900 => (CMD_D900_POLARITY, value.clamp(0, 1)),
            "d900_mute" if spec.is_d900 => (CMD_D900_MUTE, i32::from(value != 0)),
            _ => return Err(format!("Unsupported Topping extra control: {key}")),
        };
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            Self::send_frame_for(&ch, &spec, cmd, wire_val, PROTO_WRITE_NACK)
        }
        #[cfg(not(windows))]
        {
            let _ = (path, cmd, wire_val);
            Err("Topping HID requires Windows".to_string())
        }
    }
}

#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ToppingWireBand {
    ftype: i32,
    freq: i32,
    gain_raw: i32,
    q_raw: i32,
    enabled: i32,
}

#[cfg(any(windows, test))]
fn default_topping_wire_band() -> ToppingWireBand {
    ToppingWireBand {
        ftype: 1,
        freq: 1000,
        gain_raw: 0,
        q_raw: 7070,
        enabled: 0,
    }
}

#[cfg(any(windows, test))]
fn topping_wire_band(band: &PeqBand, spec: &ToppingSpec) -> ToppingWireBand {
    ToppingWireBand {
        ftype: match band.filter_type {
            FilterType::LP => 2,
            FilterType::HP => 3,
            FilterType::LSQ => 4,
            FilterType::HSQ => 5,
            FilterType::PK => 1,
        },
        freq: band.freq.round().clamp(20.0, spec.freq_max) as i32,
        gain_raw: (band.gain.clamp(-12.0, 12.0) * 10.0).round() as i32,
        q_raw: (band.q.clamp(0.1, spec.q_max) * 10000.0).round() as i32,
        enabled: i32::from(band.enabled),
    }
}

/// The 5 per-band commands for one channel. `ch_off = 0` targets the left channel
/// (subcommands +1..+5) and `ch_off = 5` targets the right channel (+6..+10).
#[cfg(any(windows, test))]
fn topping_band_channel_commands(
    idx: usize,
    band: &ToppingWireBand,
    ch_off: u16,
) -> [(u16, i32); 5] {
    let base = 0x9000u16 | (((idx as u16) + 1) << 8);
    [
        (base | (1 + ch_off), band.ftype),
        (base | (2 + ch_off), band.freq),
        (base | (3 + ch_off), band.gain_raw),
        (base | (4 + ch_off), band.q_raw),
        (base | (5 + ch_off), band.enabled),
    ]
}

#[derive(Debug, Clone, Copy)]
pub struct ToppingFrame {
    pub total_len: u8,
    pub cur_frame: u8,
    pub cmd: u16,
    pub data: i32,
}

/// DX1 II passive state collected strictly from received `0x7xxx` broadcasts.
/// Missing broadcasts stay `None` / absent from `extra_values` instead of being
/// guessed as defaults and shown as real hardware values.
#[cfg(any(windows, test))]
#[derive(Default)]
struct Dx1PassiveState {
    filter: Option<DacFilter>,
    gain_mode: Option<GainMode>,
    balance: Option<i8>,
}

#[cfg(any(windows, test))]
fn ingest_dx1_passive_frame(
    state: &mut Dx1PassiveState,
    extra_values: &mut BTreeMap<String, i32>,
    frame: ToppingFrame,
) -> bool {
    match frame.cmd {
        CMD_DX1_FILTER => {
            state.filter = decode_topping_filter(frame.data);
            extra_values.insert("dx1_filter".to_string(), frame.data.clamp(0, 7));
        }
        CMD_HIGH_GAIN => {
            state.gain_mode = Some(if frame.data == 1 {
                GainMode::High
            } else {
                GainMode::Low
            });
        }
        CMD_CHANNEL_BAL => {
            state.balance = Some(frame.data.clamp(-30, 30) as i8);
        }
        CMD_DX1_OUTPUT_ROUTE => {
            extra_values.insert("dx1_output_route".to_string(), frame.data.clamp(0, 2));
        }
        CMD_DX1_INPUT_SWITCH => {
            extra_values.insert("dx1_input_switch".to_string(), frame.data.clamp(0, 1));
        }
        CMD_DX1_LINEOUT_MODE => {
            extra_values.insert("dx1_lineout_mode".to_string(), frame.data.clamp(0, 1));
        }
        CMD_DX1_BRIGHTNESS => {
            extra_values.insert("dx1_brightness".to_string(), frame.data.clamp(0, 3));
        }
        CMD_DX1_AUTO_STANDBY => {
            // Sent/reported inverted (+!enabled per toppingUsbHidHandler.js)
            extra_values.insert("dx1_auto_standby".to_string(), i32::from(frame.data == 0));
        }
        CMD_DX1_MUTE => {
            extra_values.insert("dx1_mute".to_string(), i32::from(frame.data != 0));
        }
        _ => return false,
    }
    true
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct D900Settings {
    pub muted: bool,
    pub output_type: i32,
    pub output_level: i32,
    pub polarity: i32,
    pub peq_enabled: bool,
    pub peq_index: u8,
}

/// Ingests one `0x710C` frame into the 51-word assembly buffer, rejecting out-of-range
/// `cur_frame` indices so stray packets cannot trigger a premature or broken parse.
#[cfg(any(windows, test))]
fn ingest_d900_settings_frame(
    buf: &mut BTreeMap<u8, u32>,
    frame: ToppingFrame,
) -> Option<D900Settings> {
    if usize::from(frame.total_len) != D900_SETTINGS_WORDS
        || usize::from(frame.cur_frame) >= D900_SETTINGS_WORDS
    {
        return None;
    }
    if frame.cur_frame == 0 {
        buf.clear();
    }
    buf.insert(frame.cur_frame, frame.data as u32);
    if buf.len() < D900_SETTINGS_WORDS {
        return None;
    }
    let words: Vec<u32> = (0..D900_SETTINGS_WORDS as u8)
        .filter_map(|k| buf.get(&k).copied())
        .collect();
    parse_d900_settings(&words)
}

/// Parses Topping D900's 51-word `0x710C` settings snapshot (`home.toppingaudio.com` Module 89988).
pub fn parse_d900_settings(words: &[u32]) -> Option<D900Settings> {
    if words.len() != D900_SETTINGS_WORDS {
        return None;
    }
    if words[10] > 1
        || words[12] > 3
        || words[13] > 1
        || words[31] > 1
        || words[47] > 1
        || words[48] > 9
    {
        return None;
    }
    Some(D900Settings {
        muted: words[10] != 0,
        output_type: (words[12] as i32).clamp(0, 2),
        output_level: i32::from(words[13] != 0),
        polarity: i32::from(words[31] != 0),
        peq_enabled: words[47] != 0,
        peq_index: (words[48] as u8).min(9),
    })
}

pub fn build_topping_frame(cmd: u16, data: i32, proto: u8) -> [u8; 15] {
    build_topping_frame_ex(cmd, data, proto, 1, 1)
}

pub fn build_topping_frame_ex(
    cmd: u16,
    data: i32,
    proto: u8,
    total_len: u8,
    cur_frame: u8,
) -> [u8; 15] {
    let mut f = [0u8; 15];
    f[0] = 0x22;
    f[1] = 0x33;
    f[2] = proto;
    f[3] = total_len;
    f[4] = cur_frame;
    f[5..7].copy_from_slice(&cmd.to_be_bytes());
    f[7..11].copy_from_slice(&data.to_be_bytes());
    f[13] = 0x66;
    f[14] = 0x77;
    f
}

/// CRC-16/MODBUS (reflected poly 0xA001, init 0xFFFF) used by Topping frames.
/// Covers body bytes `[2..=10]` (protocol type, frame len/index, cmd, data).
pub fn topping_crc16_modbus(data: &[u8]) -> u16 {
    crate::drivers::crc16_modbus(data)
}

pub fn parse_topping_frame(buf: &[u8]) -> Option<ToppingFrame> {
    if buf.len() < 15 || buf[0] != 0x22 || buf[1] != 0x33 || buf[13] != 0x66 || buf[14] != 0x77 {
        return None;
    }
    // Received frames carry the device-computed CRC in bytes 11..12 (big-endian).
    // Transmit frames keep 00 00 and are never parsed as received data.
    let expected_crc = u16::from_be_bytes([buf[11], buf[12]]);
    if expected_crc != topping_crc16_modbus(&buf[2..=10]) {
        return None;
    }
    Some(ToppingFrame {
        total_len: buf[3],
        cur_frame: buf[4],
        cmd: u16::from_be_bytes([buf[5], buf[6]]),
        data: i32::from_be_bytes([buf[7], buf[8], buf[9], buf[10]]),
    })
}

/// The upload header carries the profile count in a signed 32-bit field. A
/// negative or absurd value must not be converted to a huge `usize`, which
/// would make the read loop wait for the full deadline on every poll.
fn valid_profile_count(value: i32) -> Option<usize> {
    usize::try_from(value)
        .ok()
        .filter(|count| (1..=32).contains(count))
}

/// Assembles the repeating `0x1106` broadcast into profiles keyed by their TRUE
/// ordinal within the upload pass (not by arrival-vector position).
///
/// Safety rules:
/// - A 2-frame header (`total_len == 2`, `cur_frame == 0`) starts a fresh pass with
///   `data` profile count; `cur_frame == 1` metadata frame is ignored. A newer header
///   resets any partial pass (device re-sends header when `connectState` restarts).
/// - Only `cur_frame == 0` opens a collectable profile block and a new ordinal.
/// - Duplicate identical frames are ignored; a different frame with `cur_frame <= last`
///   discards the current block and waits for the next `cur_frame == 0` instead of
///   merging leftover words into a hybrid curve or shifting ordinals.
/// - Missed-start blocks consume their true ordinal slot (header passes) so subsequent
///   profiles never slide into earlier slots.
/// - A profile is stored only if all `0..total_len` words are present.
/// - `profile(slot)` never falls back to another ordinal. Headerless complete cycles
///   (legacy fallback) are only ever exposed as slot 0.
#[derive(Default)]
struct ToppingUploadAssembler {
    header_seen: bool,
    expected_profiles: usize,
    next_ordinal: usize,
    profile_open: bool,
    last_cur_frame: Option<u8>,
    last_frame_data: Option<i32>,
    last_completed_frame: Option<(u8, i32)>,
    active_ordinal: Option<usize>,
    skipping_block: bool,
    skipping_valid: bool,
    skipping_expected: Option<u8>,
    current: BTreeMap<u8, u32>,
    profiles: BTreeMap<usize, BTreeMap<u8, u32>>,
    headerless_profile: Option<BTreeMap<u8, u32>>,
    malformed_header: bool,
}

impl ToppingUploadAssembler {
    fn reset_pass(&mut self, count: usize) {
        self.header_seen = true;
        self.expected_profiles = count;
        self.next_ordinal = 0;
        self.profile_open = false;
        self.last_cur_frame = None;
        self.last_frame_data = None;
        self.last_completed_frame = None;
        self.active_ordinal = None;
        self.skipping_block = false;
        self.skipping_valid = false;
        self.skipping_expected = None;
        self.current.clear();
        self.profiles.clear();
        self.headerless_profile = None;
        self.malformed_header = false;
    }

    fn open_profile_block(&mut self, first: ToppingFrame) {
        self.profile_open = true;
        self.last_cur_frame = Some(first.cur_frame);
        self.last_frame_data = Some(first.data);
        self.last_completed_frame = None;
        self.current.clear();
        self.skipping_block = false;
        self.skipping_valid = false;
        self.skipping_expected = None;
        self.active_ordinal = if self.header_seen {
            let ord = self.next_ordinal;
            self.next_ordinal += 1;
            Some(ord)
        } else {
            None
        };
        self.current.insert(first.cur_frame, first.data as u32);
    }

    fn start_skipping(&mut self, cur_frame: u8, total_len: u8, consume_ordinal_on_end: bool) {
        self.skipping_block = true;
        self.skipping_valid = consume_ordinal_on_end;
        self.skipping_expected = consume_ordinal_on_end
            .then(|| cur_frame.checked_add(1))
            .flatten();
        if consume_ordinal_on_end && usize::from(cur_frame) + 1 == usize::from(total_len) {
            self.finish_skipped_block();
        }
    }

    fn finish_skipped_block(&mut self) {
        // A skipped stream that reached its last frame was a missed-start profile;
        // reserve its true ordinal slot so later profiles never slide.
        if self.header_seen {
            self.next_ordinal += 1;
        }
        self.skipping_block = false;
        self.skipping_valid = false;
        self.skipping_expected = None;
    }

    fn continue_skipping(&mut self, frame: ToppingFrame) {
        if !self.skipping_valid {
            return;
        }
        if self.skipping_expected == Some(frame.cur_frame) {
            self.skipping_expected = frame.cur_frame.checked_add(1);
            if usize::from(frame.cur_frame) + 1 == usize::from(frame.total_len) {
                self.finish_skipped_block();
            }
        } else {
            // Gap/duplicate inside the ignored stream: not a clean missed-start profile,
            // so do not consume an ordinal; keep waiting for the next cur_frame == 0.
            self.skipping_valid = false;
            self.skipping_expected = None;
        }
    }

    fn discard_open_block(&mut self, skipped_cur_frame: u8, total_len: u8) {
        self.profile_open = false;
        self.last_cur_frame = None;
        self.last_frame_data = None;
        self.active_ordinal = None;
        self.current.clear();
        // A stray final frame (`cur_frame == total_len - 1`) must not consume an
        // extra ordinal, whereas a clean missed-start next profile (`cur_frame < total_len - 1`)
        // that completes sequentially consumes its true ordinal slot.
        let can_consume_next = usize::from(skipped_cur_frame) + 1 < usize::from(total_len);
        self.start_skipping(skipped_cur_frame, total_len, can_consume_next);
    }

    fn feed(&mut self, frame: ToppingFrame) {
        if frame.cmd != CMD_UPLOAD {
            return;
        }
        if frame.total_len == 2 {
            if frame.cur_frame == 0 {
                if let Some(count) = valid_profile_count(frame.data) {
                    self.reset_pass(count);
                } else {
                    self.malformed_header = true;
                }
            }
            return;
        }
        if frame.total_len < 70 || usize::from(frame.cur_frame) >= usize::from(frame.total_len) {
            return;
        }

        if frame.cur_frame == 0 {
            // A repeated frame 0 with identical data is a duplicate; a new block only
            // starts when the frame actually differs (or no block is open).
            if self.profile_open
                && self.last_cur_frame == Some(0)
                && self.last_frame_data == Some(frame.data)
            {
                return;
            }
            self.open_profile_block(frame);
        } else if !self.profile_open {
            if self.last_completed_frame == Some((frame.cur_frame, frame.data)) {
                return;
            }
            if self.skipping_block {
                self.continue_skipping(frame);
                return;
            }
            // Mid-stream join: never collect partial data into a profile; wait for the
            // next `cur_frame == 0`. A clean missed-start block that reaches its last
            // frame consumes its true ordinal slot so later profiles never slide.
            self.start_skipping(frame.cur_frame, frame.total_len, true);
            return;
        } else {
            if self.last_cur_frame == Some(frame.cur_frame)
                && self.last_frame_data == Some(frame.data)
            {
                return;
            }
            if self.last_cur_frame.is_some_and(|last| frame.cur_frame <= last) {
                self.discard_open_block(frame.cur_frame, frame.total_len);
                return;
            }
            self.current.insert(frame.cur_frame, frame.data as u32);
            self.last_cur_frame = Some(frame.cur_frame);
            self.last_frame_data = Some(frame.data);
        }

        if usize::from(frame.cur_frame) + 1 != usize::from(frame.total_len) {
            return;
        }

        // All keys inserted are strictly `< total_len` and unique, so `len() == total_len`
        // proves the exact set `0..total_len` is present; missed starts miss word 0.
        if self.current.len() == usize::from(frame.total_len) {
            if self.header_seen {
                if let Some(ord) = self.active_ordinal {
                    if ord < self.expected_profiles {
                        self.profiles.insert(ord, std::mem::take(&mut self.current));
                    }
                }
            } else if self.headerless_profile.is_none() {
                self.headerless_profile = Some(std::mem::take(&mut self.current));
            }
        }
        self.profile_open = false;
        self.last_cur_frame = None;
        self.last_frame_data = None;
        self.last_completed_frame = Some((frame.cur_frame, frame.data));
        self.active_ordinal = None;
        self.skipping_block = false;
        self.skipping_valid = false;
        self.skipping_expected = None;
        self.current.clear();
    }

    fn profile(&self, slot: u8) -> Option<&BTreeMap<u8, u32>> {
        if self.header_seen {
            self.profiles.get(&usize::from(slot))
        } else if slot == 0 {
            self.headerless_profile.as_ref()
        } else {
            None
        }
    }
}

pub fn encode_topping_preamp(db: f32) -> i32 {
    let g = db.clamp(-12.0, 12.0) as f64;
    (33_554_432.0 * 10.0_f64.powf(g / 20.0)).round() as i32
}

pub fn decode_topping_preamp(raw: u32) -> f32 {
    if raw == 0 {
        return 0.0;
    }
    let db = 20.0 * ((raw as f64) / 33_554_432.0).log10();
    ((db * 10.0).round() / 10.0).clamp(-12.0, 12.0) as f32
}

fn decode_topping_eq_enabled(raw: u32) -> bool {
    if raw & 4 != 0 {
        raw & 2 != 0
    } else {
        raw & 1 != 0
    }
}

fn topping_switch_profile(can_switch_profile: bool, slot: u8, enabled: bool) -> i32 {
    if !enabled {
        -1
    } else if !can_switch_profile {
        0
    } else {
        i32::from(slot).clamp(0, 2)
    }
}

fn decode_topping_current_config_slot(raw: i32, max_slot: u8) -> Option<u8> {
    (0..=i32::from(max_slot))
        .contains(&raw)
        .then_some(raw as u8)
}

pub fn decode_topping_packed_band(index: u8, packed: u32, freq: u32, q_raw: u32) -> PeqBand {
    decode_topping_packed_band_with_limits(index, packed, freq, q_raw, 20_000.0, 20.0)
}

pub fn decode_topping_packed_band_with_limits(
    index: u8,
    packed: u32,
    freq: u32,
    q_raw: u32,
    freq_max: f32,
    q_max: f32,
) -> PeqBand {
    let enabled = (packed & 0xFF) == 1;
    let filter_type = match (packed >> 8) & 0xFF {
        2 => FilterType::LP,
        3 => FilterType::HP,
        4 => FilterType::LSQ,
        5 => FilterType::HSQ,
        _ => FilterType::PK,
    };
    let gain = (((packed >> 16) & 0xFF) as u8 as i8) as f32 / 10.0;
    PeqBand {
        index,
        enabled,
        filter_type,
        freq: (freq as f32).clamp(20.0, freq_max),
        gain: gain.clamp(-12.0, 12.0),
        q: (((q_raw as f32 / 10000.0) * 100.0).round().max(10.0) / 100.0).clamp(0.1, q_max),
    }
}

/// Decodes one channel of a `0x1106` profile: left bands start at word 8, right
/// bands at word 41 (11 bands x 3 words each; models with 10 bands still use the
/// same 41-word right offset per the verified Topping layout).
#[cfg(any(windows, test))]
fn decode_topping_profile_bands(
    words: &BTreeMap<u8, u32>,
    band_count: u8,
    freq_max: f32,
    q_max: f32,
) -> Result<(Vec<PeqBand>, Vec<PeqBand>), String> {
    let decode_channel = |offset: u8, channel: &str| -> Result<Vec<PeqBand>, String> {
        let mut out = Vec::with_capacity(band_count as usize);
        for i in 0..band_count {
            let base = offset + i * 3;
            let packed = words
                .get(&base)
                .copied()
                .ok_or_else(|| {
                    format!("Topping PEQ readback missing {channel} band {i} type/gain word")
                })?;
            let freq = words.get(&(base + 1)).copied().ok_or_else(|| {
                format!("Topping PEQ readback missing {channel} band {i} freq word")
            })?;
            let q_raw = words.get(&(base + 2)).copied().ok_or_else(|| {
                format!("Topping PEQ readback missing {channel} band {i} Q word")
            })?;
            out.push(decode_topping_packed_band_with_limits(
                i, packed, freq, q_raw, freq_max, q_max,
            ));
        }
        Ok(out)
    };
    let left = decode_channel(8, "left")?;
    let right = decode_channel(41, "right")?;
    Ok((left, right))
}

pub fn encode_topping_filter(filter: DacFilter) -> i32 {
    match filter {
        DacFilter::FastPC => 0,
        DacFilter::SlowPC => 1,
        DacFilter::FastLL => 2,
        DacFilter::SlowLL => 3,
        DacFilter::NonOS => 4,
    }
}

pub fn decode_topping_filter(raw: i32) -> Option<DacFilter> {
    match raw {
        0 => Some(DacFilter::FastPC),
        1 => Some(DacFilter::SlowPC),
        2 => Some(DacFilter::FastLL),
        3 => Some(DacFilter::SlowLL),
        4 => Some(DacFilter::NonOS),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_topping_crc(mut frame: [u8; 15]) -> [u8; 15] {
        let crc = topping_crc16_modbus(&frame[2..=10]);
        frame[11..13].copy_from_slice(&crc.to_be_bytes());
        frame
    }

    fn mk_topping(pid: u16, product: &str) -> HidDeviceInfo {
        HidDeviceInfo {
            path: format!("hid://topping_{product}"),
            transport: crate::drivers::TransportKind::Hid,
            vid: TOPPING_VID,
            pid,
            version: 0,
            manufacturer: Some("TOPPING".into()),
            product: Some(product.into()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0xFF00,
            usage: 1,
            input_report_len: 64,
            output_report_len: 64,
            feature_report_len: 0,
            input_report_ids: vec![0],
            output_report_ids: vec![0],
        }
    }

    #[test]
    fn profile_count_rejects_negative_and_oversized_values() {
        assert_eq!(valid_profile_count(1), Some(1));
        assert_eq!(valid_profile_count(3), Some(3));
        assert_eq!(valid_profile_count(0), None);
        assert_eq!(valid_profile_count(-1), None);
        assert_eq!(valid_profile_count(33), None);
    }

    #[test]
    fn topping_frame_and_preamp_roundtrip() {
        let f = build_topping_frame(CMD_CONFIG_SWITCH, -42, PROTO_WRITE_NACK);
        assert_eq!(f.len(), 15);
        assert_eq!(&f[..7], &[0x22, 0x33, PROTO_WRITE_NACK, 1, 1, 0x9E, 0x01]);
        // TX keeps the CRC bytes zero; a received frame must carry the real CRC.
        assert_eq!(&f[11..], &[0x00, 0x00, 0x66, 0x77]);
        assert!(parse_topping_frame(&f).is_none());
        let rx = with_topping_crc(f);
        let parsed = parse_topping_frame(&rx).unwrap();
        assert_eq!(parsed.cmd, CMD_CONFIG_SWITCH);
        assert_eq!(parsed.data, -42);

        // CRC-16/MODBUS covers bytes 2..=10 and is big-endian at 11..12.
        assert_eq!(
            topping_crc16_modbus(b"123456789"),
            0x4B37,
            "CRC-16/MODBUS catalogue check value"
        );
        let mut bad_crc = rx;
        bad_crc[12] ^= 0xFF;
        assert!(parse_topping_frame(&bad_crc).is_none());
        assert!(parse_topping_frame(&rx[..14]).is_none());

        let raw = encode_topping_preamp(-3.5) as u32;
        assert!((decode_topping_preamp(raw) + 3.5).abs() < 0.15);

        // packed: enabled=1, HSQ=5, gain=-2.5 (-25 -> 0xE7)
        let packed = 1u32 | (5u32 << 8) | (((-25i8) as u8 as u32) << 16);
        let band = decode_topping_packed_band(0, packed, 6000, 7100);
        assert!(band.enabled);
        assert_eq!(band.filter_type, FilterType::HSQ);
        assert_eq!(band.freq, 6000.0);
        assert!((band.gain + 2.5).abs() < 0.05);
        assert!((band.q - 0.71).abs() < 0.01);
    }

    #[test]
    fn topping_eq_selector_and_passive_state_match_official_workflow() {
        assert!(!decode_topping_eq_enabled(0x00));
        assert!(decode_topping_eq_enabled(0x01));
        assert!(decode_topping_eq_enabled(0xC1));
        assert!(!decode_topping_eq_enabled(0xC0));
        assert!(!decode_topping_eq_enabled(0x04));
        assert!(decode_topping_eq_enabled(0x06));

        assert_eq!(topping_switch_profile(true, 2, true), 2);
        assert_eq!(topping_switch_profile(true, 9, true), 2);
        assert_eq!(topping_switch_profile(true, 2, false), -1);
        assert_eq!(topping_switch_profile(false, 2, true), 0);
        assert_eq!(topping_switch_profile(false, 2, false), -1);
    }

    #[test]
    fn topping_tune_models_match_and_e70_velvet_is_excluded() {
        let drv = ToppingDriver::new();

        for (name, expected_bands) in [
            ("D50 III", 10),
            ("D90 III Discrete", 10),
            ("Centaurus", 10),
            ("DX9 Discrete", 10),
            ("E50 II", 10),
            ("DX5 II", 11),
            ("DX1 II", 11),
        ] {
            let caps = drv.probe(&mk_topping(0x8750, name)).expect(name);
            assert_eq!(caps.peq_bands, expected_bands, "{name}");
            assert_eq!(caps.has_gain_mode, name == "DX1 II");
            assert_eq!(
                caps.extra_controls.iter().any(|c| c.key == "dx1_filter"),
                name == "DX1 II"
            );
            if name == "DX1 II" {
                assert_eq!(caps.extra_controls.len(), 7);
            }
        }

        // Pure non-PEQ Topping DACs must NEVER be claimed even on shared PID 0x8750
        for excluded in [
            "E70 VELVET",
            "E70",
            "E30 II",
            "D10 Balanced",
            "DX3 Pro+",
            "E50",
        ] {
            assert!(
                drv.probe(&mk_topping(0x8750, excluded)).is_none(),
                "{excluded} must not match Topping PEQ driver"
            );
        }

        let e50ii = match_topping_spec(&mk_topping(0x8750, "E50 II")).unwrap();
        assert_eq!(e50ii.bands, 10);
        assert!(!e50ii.profile_switch);
        assert_eq!(e50ii.heartbeat_cmd, CMD_E50II_HEARTBEAT);
        let dx1 = match_topping_spec(&mk_topping(0x8750, "DX1 II")).unwrap();
        assert_eq!(dx1.heartbeat_cmd, CMD_HEARTBEAT);

        // Topping D900: 10-band PEQ, 10 profiles, Q<=15, 0x7134 heartbeat, 4 extra controls
        let d900_caps = drv
            .probe(&mk_topping(0x8750, "TOPPING D900"))
            .expect("Topping D900 should match");
        assert_eq!(d900_caps.peq_bands, 10);
        assert_eq!(d900_caps.peq_q_max, Some(15.0));
        assert_eq!(d900_caps.peq_slots.len(), 10);
        assert_eq!(d900_caps.peq_slots[9].value, 9);
        assert_eq!(d900_caps.extra_controls.len(), 4);
        assert!(d900_caps
            .extra_controls
            .iter()
            .any(|c| c.key == "d900_output_type"));
        let d900_spec = match_topping_spec(&mk_topping(0x8750, "D900")).unwrap();
        assert!(d900_spec.is_d900);
        assert_eq!(d900_spec.heartbeat_cmd, CMD_D900_HEARTBEAT);
        assert!(
            match_topping_spec(&mk_topping(0x8750, "TOPPING D900 DAC"))
                .unwrap()
                .is_d900
        );
        assert!(
            !match_topping_spec(&mk_topping(0x8750, "D90 III"))
                .unwrap()
                .is_d900
        );

        // D900 readback preserves 20..=22000 Hz and clamps Q to 15.0
        let packed_hi = 1u32 | (1u32 << 8);
        let d900_band = decode_topping_packed_band_with_limits(
            0,
            packed_hi,
            21_500,
            180_000,
            d900_spec.freq_max,
            d900_spec.q_max,
        );
        assert_eq!(d900_band.freq, 21_500.0);
        assert_eq!(d900_band.q, 15.0);

        // D900 51-word ingest rejects out-of-range cur_frame
        let mut buf = BTreeMap::new();
        assert!(ingest_d900_settings_frame(
            &mut buf,
            ToppingFrame {
                total_len: D900_SETTINGS_WORDS as u8,
                cur_frame: 99,
                cmd: CMD_D900_GET_SETTINGS,
                data: 1,
            }
        )
        .is_none());
        assert!(buf.is_empty());

        // D900 single-frame layout uses cur_frame = 0
        let d900_hb = build_topping_frame_ex(CMD_D900_HEARTBEAT, 1, PROTO_WRITE_NACK, 1, 0);
        let parsed_hb = parse_topping_frame(&with_topping_crc(d900_hb)).unwrap();
        assert_eq!(parsed_hb.total_len, 1);
        assert_eq!(parsed_hb.cur_frame, 0);
        assert_eq!(parsed_hb.cmd, CMD_D900_HEARTBEAT);
        assert_eq!(parsed_hb.data, 1);

        // D900 51-word 0x710C settings parser
        let mut words = [0u32; D900_SETTINGS_WORDS];
        words[10] = 1; // muted
        words[12] = 2; // output = All
        words[13] = 1; // 5V
        words[31] = 1; // reverse polarity
        words[47] = 1; // peqEnabled
        words[48] = 7; // peqIndex = 7 (Profile 8)
        let parsed = parse_d900_settings(&words).expect("valid D900 settings");
        assert_eq!(
            parsed,
            D900Settings {
                muted: true,
                output_type: 2,
                output_level: 1,
                polarity: 1,
                peq_enabled: true,
                peq_index: 7,
            }
        );
        words[48] = 10; // out of range
        assert!(parse_d900_settings(&words).is_none());
    }

    fn upload_frame(total_len: u8, cur_frame: u8, data: i32) -> ToppingFrame {
        ToppingFrame {
            total_len,
            cur_frame,
            cmd: CMD_UPLOAD,
            data,
        }
    }

    fn feed_full_profile(u: &mut ToppingUploadAssembler, total_len: u8, tag: u32, skip_first: u8) {
        for idx in skip_first..total_len {
            u.feed(upload_frame(total_len, idx, (tag + u32::from(idx)) as i32));
        }
    }

    #[test]
    fn topping_upload_two_frame_header_keeps_profile_ordinals_exact() {
        let mut u = ToppingUploadAssembler::default();
        u.feed(upload_frame(2, 0, 3));
        u.feed(upload_frame(2, 1, 0x1234)); // header metadata frame must be ignored
        assert!(u.header_seen && u.expected_profiles == 3);

        feed_full_profile(&mut u, 70, 1000, 0);
        feed_full_profile(&mut u, 70, 2000, 0);
        feed_full_profile(&mut u, 70, 3000, 0);

        assert_eq!(u.profile(0).unwrap()[&0], 1000);
        assert_eq!(u.profile(1).unwrap()[&0], 2000);
        assert_eq!(u.profile(2).unwrap()[&0], 3000);
        assert!(u.profile(3).is_none());
    }

    #[test]
    fn topping_upload_incomplete_middle_profile_never_shifts_later_ordinals() {
        let mut u = ToppingUploadAssembler::default();
        u.feed(upload_frame(2, 0, 3));
        feed_full_profile(&mut u, 70, 1000, 0);
        // Drop words 1..=4 of profile 1 (USB burst loss), then finish profile 1.
        feed_full_profile(&mut u, 70, 2000, 5);
        feed_full_profile(&mut u, 70, 3000, 0);

        assert_eq!(u.profile(0).unwrap()[&0], 1000);
        assert!(
            u.profile(1).is_none(),
            "profile 1 had dropped words so it must not be returned"
        );
        assert_eq!(
            u.profile(2).unwrap()[&0],
            3000,
            "profile 2 must keep ordinal 2 instead of sliding into slot 1"
        );
    }

    #[test]
    fn topping_upload_missing_tail_then_missing_start_never_makes_hybrid_curve() {
        let mut u = ToppingUploadAssembler::default();
        u.feed(upload_frame(2, 0, 3));
        // Profile 0 loses its final word (cur_frame 69): block stays open with keys 0..=68.
        for idx in 0..69u8 {
            u.feed(upload_frame(70, idx, (1000 + u32::from(idx)) as i32));
        }
        // Profile 1 also loses its first word: first arriving frame is cur_frame 1.
        feed_full_profile(&mut u, 70, 2000, 1);
        // Next complete profile 2 arrives cleanly.
        feed_full_profile(&mut u, 70, 3000, 0);

        assert!(u.profile(0).is_none(), "profile 0 lost tail; must not form hybrid with block 1");
        assert!(u.profile(1).is_none(), "profile 1 lost word 0 and must be skipped, not shifted");
        assert_eq!(u.profile(2).unwrap()[&0], 3000);
        assert_eq!(u.profile(2).unwrap()[&69], 3069);
    }

    #[test]
    fn topping_upload_live_slot_guard_never_substitutes_profile_0() {
        // Simulate frames captured into upload_inbox while `send_and_ack(CMD_CURRENT_CONFIG)`
        // runs for a device whose live profile is slot 2.
        let mut inbox = VecDeque::new();
        inbox.push_back(upload_frame(2, 0, 3));
        for idx in 0..70u8 {
            inbox.push_back(upload_frame(70, idx, 1000 + i32::from(idx)));
        }

        let live_slot: u8 = 2;
        let mut u = ToppingUploadAssembler::default();
        while let Some(f) = inbox.pop_front() {
            u.feed(f);
            // The read loop breaks ONLY when live_slot's own profile is present.
            assert!(u.profile(live_slot).is_none() || u.profile(live_slot).unwrap()[&0] >= 2000);
        }
        assert!(u.profile(live_slot).is_none());
        assert!(u.profile(0).is_some()); // profile 0 present but must never substitute slot 2

        // Profile 2 arrives from the HID loop afterwards -> exact slot 2 data selected.
        feed_full_profile(&mut u, 70, 2000, 0); // arrives as profile 1
        assert!(u.profile(live_slot).is_none());
        feed_full_profile(&mut u, 70, 3000, 0); // arrives as profile 2
        assert_eq!(u.profile(live_slot).unwrap()[&0], 3000);
    }

    #[test]
    fn topping_upload_header_restart_and_headerless_safety_rules() {
        let mut u = ToppingUploadAssembler::default();
        // Headerless mid-join must not produce a profile.
        feed_full_profile(&mut u, 70, 1000, 10);
        assert!(u.profile(0).is_none());

        // Headerless complete cycle maps ONLY to slot 0.
        feed_full_profile(&mut u, 70, 1500, 0);
        assert!(u.profile(0).is_some());
        assert!(u.profile(1).is_none());

        // Restarting connectState emits a fresh header, discarding stale partial pass.
        u.feed(upload_frame(2, 0, 2));
        feed_full_profile(&mut u, 70, 1111, 0);
        u.feed(upload_frame(2, 0, 2)); // restarted pass header before profile 0 finished
        feed_full_profile(&mut u, 70, 7777, 0);
        assert_eq!(u.profile(0).unwrap()[&0], 7777);
        assert!(u.profile(1).is_none());

        // Malformed header signals abort.
        u.feed(upload_frame(2, 0, -1));
        assert!(u.malformed_header);
        u.feed(upload_frame(2, 0, 2));
        assert!(!u.malformed_header);
    }

    #[test]
    fn topping_upload_duplicate_and_out_of_order_frames_never_shift_profiles() {
        // Duplicate identical frames (including frame 0) are ignored and do not consume
        // extra ordinals.
        let mut u = ToppingUploadAssembler::default();
        u.feed(upload_frame(2, 0, 2));
        for idx in 0..70u8 {
            u.feed(upload_frame(70, idx, (1000 + u32::from(idx)) as i32));
            if idx == 0 || idx == 5 {
                u.feed(upload_frame(70, idx, (1000 + u32::from(idx)) as i32));
            }
        }
        feed_full_profile(&mut u, 70, 2000, 0);
        assert_eq!(u.profile(0).unwrap()[&0], 1000);
        assert_eq!(u.profile(0).unwrap()[&69], 1069);
        assert_eq!(u.profile(1).unwrap()[&0], 2000);
        assert!(u.profile(2).is_none());

        // A different frame with a lower index discards the current block and waits for
        // the next cur_frame == 0; it must not open a new ordinal or merge words.
        let mut u = ToppingUploadAssembler::default();
        u.feed(upload_frame(2, 0, 3));
        for idx in 0..4u8 {
            u.feed(upload_frame(70, idx, (1000 + u32::from(idx)) as i32));
        }
        u.feed(upload_frame(70, 2, 9999)); // out-of-order different frame
        for idx in 4..70u8 {
            u.feed(upload_frame(70, idx, (1000 + u32::from(idx)) as i32));
        }
        feed_full_profile(&mut u, 70, 2000, 0);
        assert!(u.profile(0).is_none(), "discarded block must not be stored");
        assert_eq!(
            u.profile(1).unwrap()[&0],
            2000,
            "next cur_frame==0 keeps the next ordinal without cross-slot shift"
        );
        assert_eq!(u.profile(1).unwrap()[&69], 2069);

        // A frame-0 restart with different data opens a fresh block/ordinal.
        let mut u = ToppingUploadAssembler::default();
        u.feed(upload_frame(2, 0, 2));
        u.feed(upload_frame(70, 0, 111));
        u.feed(upload_frame(70, 1, 112));
        feed_full_profile(&mut u, 70, 2000, 0); // new cur_frame==0 with different data
        assert_eq!(u.profile(1).unwrap()[&0], 2000);
    }

    #[test]
    fn topping_live_slot_rejects_missing_or_invalid_0x1206_reply() {
        assert_eq!(decode_topping_current_config_slot(0, 2), Some(0));
        assert_eq!(decode_topping_current_config_slot(2, 2), Some(2));
        assert_eq!(decode_topping_current_config_slot(-1, 2), None);
        assert_eq!(decode_topping_current_config_slot(3, 2), None);
        assert_eq!(decode_topping_current_config_slot(9, 9), Some(9));
    }

    #[test]
    fn topping_dx1_passive_state_stays_unknown_until_frames_arrive() {
        let mut state = Dx1PassiveState::default();
        let mut extras = BTreeMap::new();
        assert!(state.filter.is_none());
        assert!(state.gain_mode.is_none());
        assert!(state.balance.is_none());
        assert!(extras.is_empty());

        let frame = |cmd, data| ToppingFrame {
            total_len: 1,
            cur_frame: 1,
            cmd,
            data,
        };
        assert!(ingest_dx1_passive_frame(
            &mut state,
            &mut extras,
            frame(CMD_DX1_FILTER, 4)
        ));
        assert!(ingest_dx1_passive_frame(
            &mut state,
            &mut extras,
            frame(CMD_HIGH_GAIN, 1)
        ));
        assert!(ingest_dx1_passive_frame(
            &mut state,
            &mut extras,
            frame(CMD_CHANNEL_BAL, -3)
        ));
        assert!(ingest_dx1_passive_frame(
            &mut state,
            &mut extras,
            frame(CMD_DX1_AUTO_STANDBY, 0)
        ));
        assert_eq!(state.filter, Some(DacFilter::NonOS));
        assert_eq!(state.gain_mode, Some(GainMode::High));
        assert_eq!(state.balance, Some(-3));
        assert_eq!(extras.get("dx1_filter"), Some(&4));
        assert_eq!(extras.get("dx1_auto_standby"), Some(&1));
        // Unrelated command is not consumed by the DX1 passive handler.
        assert!(!ingest_dx1_passive_frame(
            &mut state,
            &mut extras,
            frame(CMD_UPLOAD, 0)
        ));
    }

    #[test]
    fn topping_profile_decodes_independent_left_and_right_bands() {
        let spec = match_topping_spec(&mk_topping(0x8750, "DX1 II")).unwrap();
        let caps = ToppingDriver::new()
            .probe(&mk_topping(0x8750, "DX1 II"))
            .unwrap();
        assert!(caps.supports_dual_channel_peq());
        let mut words = BTreeMap::new();
        // Left band 0: PK +2.0 dB @ 100 Hz, Q 0.70, enabled.
        words.insert(8, 1u32 | (1u32 << 8) | (20u32 << 16));
        words.insert(9, 100);
        words.insert(10, 7000);
        // Right band 0: HSQ -3.5 dB @ 8000 Hz, Q 1.20, enabled.
        words.insert(41, 1u32 | (5u32 << 8) | (((-35i8) as u8 as u32) << 16));
        words.insert(42, 8000);
        words.insert(43, 12000);
        for i in 1..spec.bands {
            let lb = 8 + i * 3;
            let rb = 41 + i * 3;
            words.insert(lb, 0);
            words.insert(lb + 1, 1000);
            words.insert(lb + 2, 7070);
            words.insert(rb, 0);
            words.insert(rb + 1, 1000);
            words.insert(rb + 2, 7070);
        }
        let (left, right) =
            decode_topping_profile_bands(&words, spec.bands, spec.freq_max, spec.q_max).unwrap();
        assert_eq!(left.len(), 11);
        assert_eq!(right.len(), 11);
        assert_eq!(left[0].filter_type, FilterType::PK);
        assert!((left[0].gain - 2.0).abs() < 0.01);
        assert_eq!(left[0].freq, 100.0);
        assert_eq!(right[0].filter_type, FilterType::HSQ);
        assert!((right[0].gain + 3.5).abs() < 0.01);
        assert_eq!(right[0].freq, 8000.0);
        assert!((right[0].q - 1.2).abs() < 0.01);
        assert_ne!(left[0], right[0]);

        // Missing right-channel words must fail instead of defaulting.
        words.remove(&43);
        assert!(decode_topping_profile_bands(&words, spec.bands, spec.freq_max, spec.q_max).is_err());
    }

    #[test]
    fn topping_band_channel_commands_isolate_left_and_right() {
        let spec = match_topping_spec(&mk_topping(0x8750, "DX5 II")).unwrap();
        let left_band = PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 120.0,
            gain: 2.5,
            q: 0.8,
        };
        let right_band = PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::HSQ,
            freq: 9000.0,
            gain: -4.0,
            q: 1.1,
        };
        let left_wire = topping_wire_band(&left_band, &spec);
        let right_wire = topping_wire_band(&right_band, &spec);
        assert_ne!(left_wire, right_wire);

        let left_cmds = topping_band_channel_commands(2, &left_wire, 0);
        let right_cmds = topping_band_channel_commands(2, &right_wire, 5);
        // Band index 2 base = 0x9000 | (3 << 8) = 0x9300.
        assert_eq!(
            left_cmds.iter().map(|(cmd, _)| *cmd).collect::<Vec<_>>(),
            vec![0x9301, 0x9302, 0x9303, 0x9304, 0x9305]
        );
        assert_eq!(
            right_cmds.iter().map(|(cmd, _)| *cmd).collect::<Vec<_>>(),
            vec![0x9306, 0x9307, 0x9308, 0x9309, 0x930A]
        );
        assert_eq!(left_cmds[0].1, 1);
        assert_eq!(left_cmds[1].1, 120);
        assert_eq!(left_cmds[2].1, 25);
        assert_eq!(left_cmds[4].1, 1);
        assert_eq!(right_cmds[0].1, 5);
        assert_eq!(right_cmds[1].1, 9000);
        assert_eq!(right_cmds[2].1, -40);
        assert_eq!(right_cmds[3].1, 11000);
        assert_eq!(right_cmds[4].1, 1);
    }
}
