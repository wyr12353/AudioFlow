use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use crate::drivers::{DacDriver, HidDeviceInfo};
use crate::model::{
    DacFilter, DriverCapabilities, ExtraControlSpec, FilterType, GainMode, HardwareState, PeqBand,
};
use crate::state::lock_unpoison;

/// Topping Tune USB HID driver (`DX1 II`, `DX5 II`, `E50 II`, `D50 III`, `D90 III Discrete`,
/// `Centaurus`, `DX9 Discrete`).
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

#[derive(Debug, Clone, Copy)]
struct ToppingSpec {
    bands: u8,
    has_hw_controls: bool,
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
        || (upper.contains("E50") && !upper.contains("E50 II"))
}

fn match_topping_spec(hid: &HidDeviceInfo) -> Option<ToppingSpec> {
    if hid.vid != TOPPING_VID || hid.pid == 0x88FA {
        return None;
    }
    let p = hid.product.as_deref().unwrap_or("").to_ascii_uppercase();
    if p.contains("FOSI")
        || p.contains("DS3")
        || p.contains("JDS")
        || p.contains("ELEMENT")
        || is_non_peq_topping_model(&p)
    {
        return None;
    }
    if hid.output_report_len < 16 || hid.input_report_len < 16 {
        return None;
    }
    if p.contains("E50 II") {
        return Some(ToppingSpec {
            bands: 10,
            has_hw_controls: false,
            profile_switch: false,
            heartbeat_cmd: CMD_E50II_HEARTBEAT,
            model_label: "Topping E50 II",
        });
    }
    if p.contains("D50 III") {
        return Some(ToppingSpec {
            bands: 10,
            has_hw_controls: false,
            profile_switch: true,
            heartbeat_cmd: CMD_HEARTBEAT,
            model_label: "Topping D50 III",
        });
    }
    if p.contains("D90 III") {
        return Some(ToppingSpec {
            bands: 10,
            has_hw_controls: false,
            profile_switch: true,
            heartbeat_cmd: CMD_HEARTBEAT,
            model_label: "Topping D90 III",
        });
    }
    if p.contains("CENTAURUS") {
        return Some(ToppingSpec {
            bands: 10,
            has_hw_controls: false,
            profile_switch: true,
            heartbeat_cmd: CMD_HEARTBEAT,
            model_label: "Topping Centaurus",
        });
    }
    if p.contains("DX9") {
        return Some(ToppingSpec {
            bands: 10,
            has_hw_controls: false,
            profile_switch: true,
            heartbeat_cmd: CMD_HEARTBEAT,
            model_label: "Topping DX9",
        });
    }
    if p.contains("DX1 II") {
        return Some(ToppingSpec {
            bands: 11,
            has_hw_controls: true,
            profile_switch: true,
            heartbeat_cmd: CMD_HEARTBEAT,
            model_label: "Topping DX1 II",
        });
    }
    if p.contains("DX5 II") {
        return Some(ToppingSpec {
            bands: 11,
            has_hw_controls: false,
            profile_switch: true,
            heartbeat_cmd: CMD_HEARTBEAT,
            model_label: "Topping DX5 II",
        });
    }
    if hid.pid == TOPPING_LEGACY_PID {
        return Some(ToppingSpec {
            bands: 11,
            has_hw_controls: false,
            profile_switch: true,
            heartbeat_cmd: CMD_HEARTBEAT,
            model_label: "Topping HID",
        });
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
            .unwrap_or(ToppingSpec {
                bands: 11,
                has_hw_controls: false,
                profile_switch: true,
                heartbeat_cmd: CMD_HEARTBEAT,
                model_label: "Topping HID",
            })
    }

    #[cfg(windows)]
    fn send_frame(
        ch: &crate::drivers::win_hid::HidChannel,
        cmd: u16,
        data: i32,
        proto: u8,
    ) -> Result<(), String> {
        let frame = build_topping_frame(cmd, data, proto);
        ch.send_output_payload(REPORT_ID, &frame, 600)
    }

    #[cfg(windows)]
    fn send_heartbeat(ch: &crate::drivers::win_hid::HidChannel, spec: &ToppingSpec) {
        let _ = Self::send_frame(ch, spec.heartbeat_cmd, 1, PROTO_WRITE_NACK);
    }

    #[cfg(windows)]
    fn send_and_ack(
        ch: &crate::drivers::win_hid::HidChannel,
        cmd: u16,
        data: i32,
        proto: u8,
        timeout_ms: u64,
    ) -> Result<ToppingFrame, String> {
        Self::send_frame(ch, cmd, data, proto)?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .max(1) as u32;
            let Some(rx) = ch.read_input_until(rem)? else {
                continue;
            };
            let body = if rx.len() >= 16 && rx[0] == REPORT_ID && rx[1] == 0x22 && rx[2] == 0x33 {
                &rx[1..]
            } else {
                &rx[..]
            };
            if let Some(frame) = parse_topping_frame(body) {
                if frame.cmd == cmd {
                    return Ok(frame);
                }
            }
        }
        Err(format!("Timeout waiting for Topping CMD 0x{cmd:04X}"))
    }

    #[cfg(windows)]
    fn switch_eq_and_wait(
        ch: &crate::drivers::win_hid::HidChannel,
        profile: i32,
        expected_enabled: bool,
    ) -> Result<(), String> {
        Self::send_frame(
            ch,
            CMD_SWITCH_MCU_CONFIG,
            profile,
            PROTO_WRITE_NACK,
        )?;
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
            let body = if rx.len() >= 16 && rx[0] == REPORT_ID && rx[1] == 0x22 && rx[2] == 0x33 {
                &rx[1..]
            } else {
                &rx[..]
            };
            let Some(frame) = parse_topping_frame(body) else {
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

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some(format!("{} ({}B PEQ)", spec.model_label, spec.bands)),
            peq_bands: spec.bands,
            peq_gain_min: -12.0,
            peq_gain_max: 12.0,
            peq_q_max: Some(20.0),
            shelf_q_is_slope: false,
            filter_types: vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::HSQ,
                FilterType::LP,
                FilterType::HP,
            ],
            // Full L+R push sends ~110 frames; apply explicitly on Save
            supports_ram_preview: false,
            has_peq_toggle: true,
            has_global_gain: true,
            global_gain_range_db: None,
            has_gain_mode: spec.has_hw_controls,
            has_medium_gain: false,
            // DX1 II exposes full 8-mode DAC filter in `extra_controls` (`dx1_filter`) to avoid truncating modes 5..7.
            has_dac_filter: false,
            dac_filters: Vec::new(),
            has_dac_work_mode: false,
            dac_work_mode_labels: None,
            has_dac_balance: spec.has_hw_controls,
            balance_max: None,
            has_mic_gain: false,
            has_led_switch: false,
            has_dre_switch: false,
            has_depop_switch: false,
            peq_slots: if spec.profile_switch {
                (0..3)
                    .map(|i| crate::model::ExtraControlOption {
                        value: i,
                        label: format!("Profile {}", i + 1),
                    })
                    .collect()
            } else {
                Vec::new()
            },
            extra_controls: if spec.has_hw_controls {
                vec![
                    ExtraControlSpec::select(
                        "dx1_output_route",
                        "输出通道",
                        "Output Route",
                        &[(0, "HP"), (1, "Line"), (2, "Balanced")],
                    ),
                    ExtraControlSpec::select(
                        "dx1_input_switch",
                        "输入源",
                        "Input Source",
                        &[(0, "USB"), (1, "Optical")],
                    ),
                    ExtraControlSpec::select(
                        "dx1_filter",
                        "DAC 滤波器 (8 档)",
                        "DAC Filter (8 Modes)",
                        &[
                            (0, "F1"),
                            (1, "F2"),
                            (2, "F3"),
                            (3, "F4"),
                            (4, "F5"),
                            (5, "F6"),
                            (6, "F7"),
                            (7, "F8"),
                        ],
                    ),
                    ExtraControlSpec::select(
                        "dx1_lineout_mode",
                        "Line Out 模式",
                        "Line Out Mode",
                        &[(0, "Preamp"), (1, "Pure DAC")],
                    ),
                    ExtraControlSpec::select(
                        "dx1_brightness",
                        "屏幕亮度",
                        "Screen Brightness",
                        &[(0, "Low"), (1, "Mid"), (2, "High"), (3, "Auto")],
                    ),
                    ExtraControlSpec::toggle("dx1_auto_standby", "自动待机", "Auto Standby"),
                    ExtraControlSpec::toggle("dx1_mute", "硬件静音", "Hardware Mute"),
                ]
            } else {
                Vec::new()
            },
            is_software_eq: false,
            write_only: false,
            instant_commit: false,
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let spec = self.spec_for(path);
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;

        // Handshake starts the 0x1106 multiframe profile broadcast (never probe 0x9XYY directly — they write!)
        let _ = Self::send_frame(&ch, CMD_CONNECT_STATE, 1, PROTO_WRITE_NACK);
        thread::sleep(Duration::from_millis(80));
        let _ = Self::send_frame(&ch, CMD_AGREEMENT_CFG, 1, PROTO_WRITE_NACK);
        thread::sleep(Duration::from_millis(80));
        let current_cfg_raw =
            Self::send_and_ack(&ch, CMD_CURRENT_CONFIG, 0, PROTO_READ_NACK, 350)
                .ok()
                .map(|f| f.data);
        let live_slot = current_cfg_raw
            .filter(|v| (0..=2).contains(v))
            .map(|v| v as u8)
            .unwrap_or(0);
        let _ = Self::send_frame(&ch, CMD_UPLOAD, 0, PROTO_READ_NACK);

        // Collect at least the live profile from the 0x1106 upload stream, plus passive
        // state broadcasts (DX1 II DAC filter / gain / 0x1204 EQ state) emitted right after connectState.
        let mut configs: Vec<HashMap<u8, u32>> = Vec::new();
        let mut current: HashMap<u8, u32> = HashMap::new();
        let mut header_seen = false;
        let mut expected_profiles = 0usize;
        let mut passive_filter: Option<DacFilter> = None;
        let mut passive_gain: Option<GainMode> = None;
        let mut passive_balance: Option<i8> = None;
        let mut passive_eq_enabled: Option<bool> = None;
        let mut extra_values: BTreeMap<String, i32> = BTreeMap::new();
        if spec.has_hw_controls {
            extra_values.insert("dx1_output_route".to_string(), 0);
            extra_values.insert("dx1_input_switch".to_string(), 0);
            extra_values.insert("dx1_filter".to_string(), 0);
            extra_values.insert("dx1_lineout_mode".to_string(), 0);
            extra_values.insert("dx1_brightness".to_string(), 2);
            extra_values.insert("dx1_auto_standby".to_string(), 1);
            extra_values.insert("dx1_mute".to_string(), 0);
        }

        let deadline = Instant::now() + Duration::from_millis(5500);
        let mut next_hb = Instant::now();
        while Instant::now() < deadline {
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
            let body = if rx.len() >= 16 && rx[0] == REPORT_ID && rx[1] == 0x22 && rx[2] == 0x33 {
                &rx[1..]
            } else {
                &rx[..]
            };
            let Some(frame) = parse_topping_frame(body) else {
                continue;
            };
            if frame.cmd == CMD_MCU_EQ_ENABLE_STATE {
                passive_eq_enabled = Some(decode_topping_eq_enabled(frame.data as u32));
                continue;
            }
            if spec.has_hw_controls {
                match frame.cmd {
                    CMD_DX1_FILTER => {
                        passive_filter = decode_topping_filter(frame.data);
                        extra_values.insert("dx1_filter".to_string(), frame.data.clamp(0, 7));
                        continue;
                    }
                    CMD_HIGH_GAIN => {
                        passive_gain = Some(if frame.data == 1 {
                            GainMode::High
                        } else {
                            GainMode::Low
                        });
                        continue;
                    }
                    CMD_CHANNEL_BAL => {
                        passive_balance = Some(frame.data.clamp(-30, 30) as i8);
                        continue;
                    }
                    CMD_DX1_OUTPUT_ROUTE => {
                        extra_values.insert("dx1_output_route".to_string(), frame.data.clamp(0, 2));
                        continue;
                    }
                    CMD_DX1_INPUT_SWITCH => {
                        extra_values.insert("dx1_input_switch".to_string(), frame.data.clamp(0, 1));
                        continue;
                    }
                    CMD_DX1_LINEOUT_MODE => {
                        extra_values.insert("dx1_lineout_mode".to_string(), frame.data.clamp(0, 1));
                        continue;
                    }
                    CMD_DX1_BRIGHTNESS => {
                        extra_values.insert("dx1_brightness".to_string(), frame.data.clamp(0, 3));
                        continue;
                    }
                    CMD_DX1_AUTO_STANDBY => {
                        // Sent/reported inverted (+!enabled per toppingUsbHidHandler.js)
                        extra_values
                            .insert("dx1_auto_standby".to_string(), i32::from(frame.data == 0));
                        continue;
                    }
                    CMD_DX1_MUTE => {
                        extra_values.insert("dx1_mute".to_string(), i32::from(frame.data != 0));
                        continue;
                    }
                    _ => {}
                }
            }
            if frame.cmd != CMD_UPLOAD {
                continue;
            }
            if frame.total_len == 2 {
                if frame.cur_frame == 0 {
                    let Some(profile_count) = valid_profile_count(frame.data) else {
                        // A malformed upload header cannot be completed; stop
                        // immediately instead of waiting for the 5.5 s deadline.
                        break;
                    };
                    header_seen = true;
                    expected_profiles = profile_count;
                    configs.clear();
                    current.clear();
                }
                continue;
            }
            if frame.total_len < 70 {
                continue;
            }
            if frame.cur_frame == 0 {
                current.clear();
            }
            current.insert(frame.cur_frame, frame.data as u32);
            if usize::from(frame.cur_frame) + 1 == usize::from(frame.total_len)
                && current.len() >= frame.total_len as usize
            {
                configs.push(std::mem::take(&mut current));
                let target_idx = live_slot as usize;
                if (header_seen && expected_profiles > 0 && configs.len() >= expected_profiles)
                    || (!header_seen && !configs.is_empty())
                    || (header_seen && configs.len() > target_idx)
                {
                    break;
                }
            }
        }

        let chosen = configs.get(live_slot as usize).or_else(|| configs.first());
        let Some(words) = chosen else {
            // Reporting a synthetic flat enabled curve would overwrite the
            // user's real EQ on the next save.
            return Err("Topping PEQ readback was incomplete; refusing to report defaults".to_string());
        };
        let enabled = passive_eq_enabled
            .or_else(|| (current_cfg_raw == Some(-1)).then_some(false))
            .or_else(|| words.get(&4).map(|v| *v == 1))
            .ok_or_else(|| "Topping PEQ readback missing enable word".to_string())?;
        let preamp_word = words
            .get(&5)
            .copied()
            .ok_or_else(|| "Topping PEQ readback missing preamp word".to_string())?;
        let preamp = decode_topping_preamp(preamp_word);
        let mut out = Vec::with_capacity(spec.bands as usize);
        for i in 0..spec.bands {
            let base = 8 + i * 3;
            let packed = words
                .get(&base)
                .copied()
                .ok_or_else(|| format!("Topping PEQ readback missing band {i} type/gain word"))?;
            let freq = words
                .get(&(base + 1))
                .copied()
                .ok_or_else(|| format!("Topping PEQ readback missing band {i} freq word"))?;
            let q_raw = words
                .get(&(base + 2))
                .copied()
                .ok_or_else(|| format!("Topping PEQ readback missing band {i} Q word"))?;
            out.push(decode_topping_packed_band(i, packed, freq, q_raw));
        }
        let (peq_enabled, global_gain_db, bands) = (enabled, preamp, out);

        Ok(HardwareState {
            firmware_version: None,
            peq_slot: live_slot,
            peq_enabled,
            global_gain_db,
            bands,
            gain_mode: if spec.has_hw_controls {
                passive_gain.or(Some(GainMode::Low))
            } else {
                None
            },
            dac_filter: passive_filter,
            dac_work_mode: None,
            dac_balance: if spec.has_hw_controls {
                passive_balance.or(Some(0))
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
            let spec = self.spec_for(path);
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;

            if spec.profile_switch && slot <= 2 {
                let live = Self::send_and_ack(&ch, CMD_CURRENT_CONFIG, 0, PROTO_READ_NACK, 350)
                    .ok()
                    .and_then(|f| (0..=2).contains(&f.data).then_some(f.data));
                if live != Some(i32::from(slot)) {
                    Self::send_and_ack(
                        &ch,
                        CMD_SWITCH_MCU_CONFIG,
                        i32::from(slot),
                        PROTO_WRITE_NACK,
                        800,
                    )?;
                    thread::sleep(Duration::from_millis(400));
                    let after =
                        Self::send_and_ack(&ch, CMD_CURRENT_CONFIG, 0, PROTO_READ_NACK, 350)
                            .ok()
                            .and_then(|f| (0..=2).contains(&f.data).then_some(f.data));
                    if after != Some(i32::from(slot)) {
                        return Err(format!(
                            "Topping failed to activate config slot {slot} (active slot {:?})",
                            after
                        ));
                    }
                }
            }
            Self::send_heartbeat(&ch, &spec);

            let preamp_raw = encode_topping_preamp(global_gain_db);
            Self::send_and_ack(&ch, CMD_PREAMP_L, preamp_raw, PROTO_WRITE_NACK, 800)?;
            Self::send_and_ack(&ch, CMD_ENABLE_L, 1, PROTO_WRITE_NACK, 800)?;
            Self::send_and_ack(&ch, CMD_PREAMP_R, preamp_raw, PROTO_WRITE_NACK, 800)?;
            Self::send_and_ack(&ch, CMD_ENABLE_R, 1, PROTO_WRITE_NACK, 800)?;
            Self::send_heartbeat(&ch, &spec);

            for (idx, band) in bands.iter().take(spec.bands as usize).enumerate() {
                let base = 0x9000u16 | (((idx as u16) + 1) << 8);
                let ftype = match band.filter_type {
                    FilterType::LP => 2,
                    FilterType::HP => 3,
                    FilterType::LSQ => 4,
                    FilterType::HSQ => 5,
                    FilterType::PK => 1,
                };
                let freq = band.freq.round().clamp(20.0, 20000.0) as i32;
                let gain_raw = (band.gain.clamp(-12.0, 12.0) * 10.0).round() as i32;
                let q_raw = (band.q.clamp(0.1, 20.0) * 10000.0).round() as i32;
                let en = if band.enabled { 1 } else { 0 };

                for ch_off in [0u16, 5u16] {
                    Self::send_and_ack(&ch, base | (1 + ch_off), ftype, PROTO_WRITE_NACK, 800)?;
                    Self::send_and_ack(&ch, base | (2 + ch_off), freq, PROTO_WRITE_NACK, 800)?;
                    Self::send_and_ack(&ch, base | (3 + ch_off), gain_raw, PROTO_WRITE_NACK, 800)?;
                    Self::send_and_ack(&ch, base | (4 + ch_off), q_raw, PROTO_WRITE_NACK, 800)?;
                    Self::send_and_ack(&ch, base | (5 + ch_off), en, PROTO_WRITE_NACK, 800)?;
                }
                Self::send_heartbeat(&ch, &spec);
            }
            Self::send_and_ack(&ch, CMD_CONFIG_SWITCH, 0, PROTO_WRITE_NACK, 1000)?;
            Self::send_frame(&ch, CMD_EQ_PREVIEW, 1, PROTO_WRITE_NACK)?;
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot, global_gain_db, bands);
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
            let profile = topping_switch_profile(spec.profile_switch, slot, enabled);
            Self::switch_eq_and_wait(&ch, profile, enabled)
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
            let profile = (slot as i32).clamp(0, 2);
            Self::send_and_ack(&ch, CMD_SWITCH_MCU_CONFIG, profile, PROTO_WRITE_NACK, 800)?;
            Self::send_and_ack(&ch, CMD_CONFIG_SWITCH, 0, PROTO_WRITE_NACK, 1000)?;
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
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            Self::send_frame(
                &ch,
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
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            Self::send_and_ack(
                &ch,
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
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            Self::send_and_ack(&ch, CMD_CHANNEL_BAL, balance as i32, PROTO_WRITE_NACK, 800)
                .map(|_| ())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, balance);
            Err("Topping HID requires Windows".to_string())
        }
    }

    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        let (cmd, wire_val) = match key {
            "dx1_output_route" => (CMD_DX1_OUTPUT_ROUTE, value.clamp(0, 2)),
            "dx1_input_switch" => (CMD_DX1_INPUT_SWITCH, value.clamp(0, 1)),
            "dx1_filter" => (CMD_DX1_FILTER, value.clamp(0, 7)),
            "dx1_lineout_mode" => (CMD_DX1_LINEOUT_MODE, value.clamp(0, 1)),
            "dx1_brightness" => (CMD_DX1_BRIGHTNESS, value.clamp(0, 3)),
            // DX1 II autoStandby is inverted on wire (`+!enabled`)
            "dx1_auto_standby" => (CMD_DX1_AUTO_STANDBY, i32::from(value == 0)),
            "dx1_mute" => (CMD_DX1_MUTE, i32::from(value != 0)),
            _ => return Err(format!("Unsupported Topping extra control: {key}")),
        };
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            Self::send_frame(&ch, cmd, wire_val, PROTO_WRITE_NACK)
        }
        #[cfg(not(windows))]
        {
            let _ = (path, cmd, wire_val);
            Err("Topping HID requires Windows".to_string())
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ToppingFrame {
    pub total_len: u8,
    pub cur_frame: u8,
    pub cmd: u16,
    pub data: i32,
}

pub fn build_topping_frame(cmd: u16, data: i32, proto: u8) -> [u8; 15] {
    let mut f = [0u8; 15];
    f[0] = 0x22;
    f[1] = 0x33;
    f[2] = proto;
    f[3] = 1;
    f[4] = 1;
    f[5..7].copy_from_slice(&cmd.to_be_bytes());
    f[7..11].copy_from_slice(&data.to_be_bytes());
    f[13] = 0x66;
    f[14] = 0x77;
    f
}

pub fn parse_topping_frame(buf: &[u8]) -> Option<ToppingFrame> {
    if buf.len() < 15 || buf[0] != 0x22 || buf[1] != 0x33 || buf[13] != 0x66 || buf[14] != 0x77 {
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

pub fn decode_topping_packed_band(index: u8, packed: u32, freq: u32, q_raw: u32) -> PeqBand {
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
        freq: (freq as f32).clamp(20.0, 20000.0),
        gain: gain.clamp(-12.0, 12.0),
        q: ((q_raw as f32 / 10000.0) * 100.0).round().max(10.0) / 100.0,
    }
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
        assert_eq!(&f[11..], &[0x00, 0x00, 0x66, 0x77]);
        let parsed = parse_topping_frame(&f).unwrap();
        assert_eq!(parsed.cmd, CMD_CONFIG_SWITCH);
        assert_eq!(parsed.data, -42);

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
    }
}
