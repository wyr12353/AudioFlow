use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use crate::drivers::{
    compensate_q_rbj_write, compensate_shelf_q_write, decompensate_q_rbj_read,
    decompensate_shelf_q_read, DacDriver, HidDeviceInfo,
};
use crate::model::{
    default_band_freq, default_peq_band, DacFilter, DriverCapabilities, ExtraControlOption,
    ExtraControlSpec, FilterType, HardwareState, PeqBand,
};
use crate::state::lock_unpoison;

const FIIO_VIDS: &[u16] = &[0x2972, 0x0A12];

const SET_H1: u8 = 0xAA;
const SET_H2: u8 = 0x0A;
const GET_H1: u8 = 0xBB;
const GET_H2: u8 = 0x0B;
const END_BYTE: u8 = 0xEE;

const CMD_VOL_OUTPUT: u8 = 0x02;
const CMD_FILTER_MODE: u8 = 0x04;
const CMD_LED_LIGHT: u8 = 0x06;
const CMD_VOL_BALANCE: u8 = 0x07;
const CMD_FW_VERSION: u8 = 0x0B;
const CMD_FILTER_PARAMS: u8 = 0x15;
const CMD_PRESET_SWITCH: u8 = 0x16;
const CMD_GLOBAL_GAIN: u8 = 0x17;
const CMD_FILTER_COUNT: u8 = 0x18;
const CMD_SAVE_V1: u8 = 0x19;
const CMD_SAVE_V2: u8 = 0x21;

const FIIO_BALANCE_MAX: i8 = 12;

const SLOTS_SINGLE_160: &[u8] = &[160];
const SLOTS_160_162: &[u8] = &[160, 161, 162];
const SLOTS_160_169: &[u8] = &[160, 161, 162, 163, 164, 165, 166, 167, 168, 169];
const SLOTS_7_9: &[u8] = &[7, 8, 9];
const SLOTS_7_16: &[u8] = &[7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
const SLOTS_KA17: &[u8] = &[4, 8, 9];
const SLOTS_JA11: &[u8] = &[3];

#[derive(Debug, Clone, Copy)]
struct FiioModelSpec {
    report_id: u8,
    max_bands: u8,
    writable_slot: u8,
    disabled_slot: u8,
    save_cmd: u8,
    gain_min: f32,
    gain_max: f32,
    q_min: f32,
    q_max: f32,
    has_global_gain: bool,
    supports_lp_hp: bool,
    supports_hsq: bool,
    rbj_q_comp: bool,
    shelf_q_comp: bool,
    user_slots: &'static [u8],
}

impl FiioModelSpec {
    fn max_hw_volume(&self) -> u8 {
        if self.max_bands >= 10 {
            120
        } else {
            60
        }
    }
}

fn match_fiio_spec(product: Option<&str>, hid: &HidDeviceInfo) -> Option<FiioModelSpec> {
    let p = product.unwrap_or("").to_ascii_uppercase();
    let mut spec = if p.contains("JA11") {
        FiioModelSpec {
            report_id: 2,
            max_bands: 5,
            writable_slot: 3,
            disabled_slot: 4,
            save_cmd: CMD_SAVE_V1,
            gain_min: -12.0,
            gain_max: 12.0,
            q_min: 0.1,
            q_max: 8.0,
            has_global_gain: true,
            supports_lp_hp: false,
            supports_hsq: true,
            rbj_q_comp: false,
            shelf_q_comp: false,
            user_slots: SLOTS_JA11,
        }
    } else if p.contains("JIEZI") {
        FiioModelSpec {
            report_id: 2,
            max_bands: 5,
            writable_slot: 160,
            disabled_slot: 240,
            save_cmd: CMD_SAVE_V1,
            gain_min: -12.0,
            gain_max: 12.0,
            q_min: 0.1,
            q_max: 8.0,
            has_global_gain: true,
            supports_lp_hp: true,
            supports_hsq: true,
            rbj_q_comp: false,
            shelf_q_comp: false,
            user_slots: SLOTS_160_162,
        }
    } else if p.contains("ROO") || p.contains("KORA") {
        FiioModelSpec {
            report_id: 7,
            max_bands: 5,
            writable_slot: 160,
            disabled_slot: 240,
            save_cmd: CMD_SAVE_V1,
            gain_min: -12.0,
            gain_max: 12.0,
            q_min: 0.1,
            q_max: 8.0,
            has_global_gain: true,
            supports_lp_hp: false,
            supports_hsq: true,
            rbj_q_comp: false,
            shelf_q_comp: false,
            user_slots: SLOTS_160_169,
        }
    } else if p.contains("KA17") {
        // fiiocontrol.fiio.com: USER1=4, USER2=8, USER3=9, BYPASS=10
        FiioModelSpec {
            report_id: 1,
            max_bands: 10,
            writable_slot: 4,
            disabled_slot: 10,
            save_cmd: CMD_SAVE_V1,
            gain_min: -12.0,
            gain_max: 12.0,
            q_min: 0.1,
            q_max: 8.0,
            has_global_gain: true,
            supports_lp_hp: true,
            supports_hsq: true,
            rbj_q_comp: true,
            shelf_q_comp: false,
            user_slots: SLOTS_KA17,
        }
    } else if p.contains("KA15") {
        // fiiocontrol.fiio.com: USER1=160..162, closeEq=10 (upstream devicePEQ lists 7..9; pending hardware)
        FiioModelSpec {
            report_id: 7,
            max_bands: 10,
            writable_slot: 160,
            disabled_slot: 10,
            save_cmd: CMD_SAVE_V1,
            gain_min: -12.0,
            gain_max: 12.0,
            q_min: 0.1,
            q_max: 8.0,
            has_global_gain: true,
            supports_lp_hp: true,
            supports_hsq: true,
            rbj_q_comp: false,
            shelf_q_comp: false,
            user_slots: SLOTS_160_162,
        }
    } else if p.contains("BTR13")
        || p.contains("BTR15")
        || p.contains("BT11")
        || p.contains("AIR LINK")
    {
        // Conservative upstream slots 7..9 / disabled=11 (official Web lists 160..169 for BT11/Air Link; pending hardware)
        FiioModelSpec {
            report_id: 7,
            max_bands: 10,
            writable_slot: 7,
            disabled_slot: 11,
            save_cmd: CMD_SAVE_V1,
            gain_min: -12.0,
            gain_max: 12.0,
            q_min: 0.1,
            q_max: 8.0,
            has_global_gain: true,
            supports_lp_hp: !p.contains("BTR15"),
            supports_hsq: true,
            rbj_q_comp: false,
            shelf_q_comp: false,
            user_slots: SLOTS_7_9,
        }
    } else if p.contains("BTR17") {
        // Upstream devicePEQ explicitly specifies saveCommandId=0x21 for BTR17
        FiioModelSpec {
            report_id: 7,
            max_bands: 10,
            writable_slot: 160,
            disabled_slot: 240,
            save_cmd: CMD_SAVE_V2,
            gain_min: -24.0,
            gain_max: 12.0,
            q_min: 0.1,
            q_max: 8.0,
            has_global_gain: true,
            supports_lp_hp: true,
            supports_hsq: true,
            rbj_q_comp: false,
            shelf_q_comp: false,
            user_slots: SLOTS_160_169,
        }
    } else if p.contains("BTR19") || p.contains("BTR25") || p.contains("MAGE") {
        // No 0x21 evidence for BTR19/BTR25/MAGE -> conservatively use official Web default CMD_SAVE_V1 (0x19)
        FiioModelSpec {
            report_id: 7,
            max_bands: 10,
            writable_slot: 160,
            disabled_slot: 240,
            save_cmd: CMD_SAVE_V1,
            gain_min: -24.0,
            gain_max: 12.0,
            q_min: 0.1,
            q_max: 8.0,
            has_global_gain: true,
            supports_lp_hp: true,
            supports_hsq: !p.contains("MAGE"),
            rbj_q_comp: false,
            shelf_q_comp: false,
            user_slots: if p.contains("MAGE") {
                SLOTS_160_162
            } else {
                SLOTS_160_169
            },
        }
    } else if p.contains("K19") || p.contains("K17") {
        // K17 / K17 R2R / K19: 31-band, Q 0.4..128, no global gain (`z3e` in fiiocontrol)
        FiioModelSpec {
            report_id: 7,
            max_bands: 31,
            writable_slot: 7,
            disabled_slot: 17,
            save_cmd: CMD_SAVE_V2,
            gain_min: -24.0,
            gain_max: 12.0,
            q_min: 0.4,
            q_max: 128.0,
            has_global_gain: false,
            supports_lp_hp: false,
            supports_hsq: true,
            rbj_q_comp: false,
            shelf_q_comp: false,
            user_slots: SLOTS_7_16,
        }
    } else if p.contains("K15") {
        // Official Web: 160..169, disabled=255 (upstream lists 7..16 / 240; pending hardware)
        FiioModelSpec {
            report_id: 7,
            max_bands: 10,
            writable_slot: 160,
            disabled_slot: 255,
            save_cmd: CMD_SAVE_V1,
            gain_min: -24.0,
            gain_max: 12.0,
            q_min: 0.1,
            q_max: 8.0,
            has_global_gain: true,
            supports_lp_hp: true,
            supports_hsq: true,
            rbj_q_comp: false,
            shelf_q_comp: false,
            user_slots: SLOTS_160_169,
        }
    } else if p.contains("QX13") {
        FiioModelSpec {
            report_id: 7,
            max_bands: 10,
            writable_slot: 160,
            disabled_slot: 240,
            save_cmd: CMD_SAVE_V1,
            gain_min: -24.0,
            gain_max: 12.0,
            q_min: 0.1,
            q_max: 8.0,
            has_global_gain: true,
            supports_lp_hp: true,
            supports_hsq: true,
            rbj_q_comp: true,
            shelf_q_comp: true,
            user_slots: SLOTS_160_169,
        }
    } else if p.contains("TINY A")
        || p.contains("TINY B")
        || p.contains("LS-TC2")
        || p.contains("LS TC2")
        || p == "FIIO DSP AUDIO"
    {
        FiioModelSpec {
            report_id: 7,
            max_bands: 5,
            writable_slot: 160,
            disabled_slot: 240,
            save_cmd: CMD_SAVE_V1,
            gain_min: -12.0,
            gain_max: 12.0,
            q_min: 0.1,
            q_max: 8.0,
            has_global_gain: true,
            supports_lp_hp: p.contains("TINY"),
            supports_hsq: true,
            rbj_q_comp: false,
            shelf_q_comp: false,
            user_slots: if p.contains("TINY") {
                SLOTS_160_162
            } else {
                SLOTS_SINGLE_160
            },
        }
    } else if p.contains("RETRO NANO") {
        // Both official Web (`close_eq_values=[11]`) and upstream devicePEQ (`disabledPresetId=11`) agree
        FiioModelSpec {
            report_id: 7,
            max_bands: 10,
            writable_slot: 160,
            disabled_slot: 11,
            save_cmd: CMD_SAVE_V1,
            gain_min: -12.0,
            gain_max: 12.0,
            q_min: 0.1,
            q_max: 8.0,
            has_global_gain: true,
            supports_lp_hp: true,
            supports_hsq: true,
            rbj_q_comp: false,
            shelf_q_comp: false,
            user_slots: SLOTS_160_162,
        }
    } else if p.contains("TRUSTBLU")
        || p.contains("FG3")
        || p.contains("FX25")
        || p.contains("JD1 GAMING")
        || p.contains("KG13")
    {
        FiioModelSpec {
            report_id: 7,
            max_bands: 10,
            writable_slot: 160,
            disabled_slot: 240,
            save_cmd: CMD_SAVE_V1,
            gain_min: -12.0,
            gain_max: 12.0,
            q_min: 0.1,
            q_max: 8.0,
            has_global_gain: true,
            supports_lp_hp: !p.contains("FX25"),
            supports_hsq: true,
            rbj_q_comp: false,
            shelf_q_comp: false,
            user_slots: if p.contains("TRUSTBLU") {
                SLOTS_160_169
            } else if p.contains("FX25") {
                SLOTS_SINGLE_160
            } else {
                SLOTS_160_162
            },
        }
    } else {
        // Generic FiiO / JadeAudio / Snowsky (Melody, K13, K13 R2R, BR15 R2R, QX11, AIR AMP,
        // OAK NANO, FP3, FX17, JK13, TS13, GAME ENGINE, GAME ENGINE MINI)
        let rid = [7u8, 1u8, 2u8]
            .into_iter()
            .find(|id| hid.output_report_ids.contains(id))?;
        let supports_lp_hp = !(p.contains("FP3") || p.contains("OAK NANO"));
        let user_slots = if p.contains("FP3") || p.contains("OAK NANO") || p.contains("FX17") {
            SLOTS_SINGLE_160
        } else if p.contains("K13")
            || p.contains("BR15")
            || p.contains("JK13")
            || p.contains("TS13")
            || p.contains("QX11")
            || p.contains("AIR AMP")
        {
            SLOTS_160_169
        } else {
            SLOTS_160_162
        };
        FiioModelSpec {
            report_id: rid,
            max_bands: 10,
            writable_slot: 160,
            disabled_slot: 240,
            save_cmd: CMD_SAVE_V1,
            gain_min: -24.0,
            gain_max: 12.0,
            q_min: 0.1,
            q_max: 8.0,
            has_global_gain: true,
            supports_lp_hp,
            supports_hsq: true,
            rbj_q_comp: false,
            shelf_q_comp: false,
            user_slots,
        }
    };

    // Confirm this HID interface actually exposes the target report ID (skips media/consumer interfaces)
    if !hid.output_report_ids.contains(&spec.report_id) {
        spec.report_id = [7u8, 1u8, 2u8]
            .into_iter()
            .find(|id| hid.output_report_ids.contains(id) && hid.input_report_ids.contains(id))?;
    }
    Some(spec)
}

pub struct FiioDriver {
    specs: Mutex<HashMap<String, FiioModelSpec>>,
}

impl FiioDriver {
    pub fn new() -> Self {
        Self {
            specs: Mutex::new(HashMap::new()),
        }
    }

    fn spec_for(&self, path: &str) -> FiioModelSpec {
        lock_unpoison(&self.specs)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or(FiioModelSpec {
                report_id: 7,
                max_bands: 10,
                writable_slot: 160,
                disabled_slot: 240,
                save_cmd: CMD_SAVE_V1,
                gain_min: -24.0,
                gain_max: 12.0,
                q_min: 0.1,
                q_max: 8.0,
                has_global_gain: true,
                supports_lp_hp: true,
                supports_hsq: true,
                rbj_q_comp: false,
                shelf_q_comp: false,
                user_slots: SLOTS_160_162,
            })
    }

    #[cfg(windows)]
    fn query(
        ch: &crate::drivers::win_hid::HidChannel,
        report_id: u8,
        cmd: u8,
        payload: &[u8],
        timeout_ms: u64,
    ) -> Result<Vec<u8>, String> {
        let pkt = build_fiio_packet(false, cmd, payload);
        ch.send_output_payload(report_id, &pkt, 600)?;

        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .max(1) as u32;
            let Some(rx) = ch.read_input_until(rem)? else {
                continue;
            };
            // Win32 input report starts with report_id at rx[0], protocol header at rx[1..]
            let body = if rx.first() == Some(&report_id) {
                &rx[1..]
            } else {
                &rx[..]
            };
            if body.len() >= 8 && body[0] == GET_H1 && body[1] == GET_H2 && body[4] == cmd {
                return Ok(body.to_vec());
            }
        }
        Err(format!("Timeout waiting for FiiO CMD 0x{cmd:02X}"))
    }
}

impl DacDriver for FiioDriver {
    fn id(&self) -> &'static str {
        "fiio"
    }

    fn display_name(&self) -> &'static str {
        "FiiO"
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if crate::drivers::is_standard_input_hid(hid) {
            return None;
        }
        if !FIIO_VIDS.contains(&hid.vid) {
            return None;
        }
        // VID 0x2972 / PID 0x0104 is WalkPlay-SchemeNo10, handled by WalkPlayDriver
        if hid.vid == 0x2972 && hid.pid == 0x0104 {
            return None;
        }
        // VID 0x0A12 (Qualcomm CSR) is shared with Qudelix 5K and generic CSR Bluetooth/USB dongles.
        // Never claim 0x0A12 unless the product/manufacturer explicitly identifies FiiO / JadeAudio / Snowsky.
        if hid.vid == 0x0A12 {
            let p_up = hid.product.as_deref().unwrap_or("").to_ascii_uppercase();
            let m_up = hid
                .manufacturer
                .as_deref()
                .unwrap_or("")
                .to_ascii_uppercase();
            if p_up.contains("QUDELIX") || m_up.contains("QUDELIX") {
                return None;
            }
            let is_fiio_csr = p_up.contains("FIIO")
                || m_up.contains("FIIO")
                || p_up.contains("JADE")
                || p_up.contains("SNOWSKY")
                || p_up.contains("BTR")
                || p_up.contains("BT11")
                || p_up.contains("AIR LINK")
                || p_up.contains("UTWS")
                || p_up.contains("FW5")
                || p_up.contains("FW3");
            if !is_fiio_csr {
                return None;
            }
        }
        let spec = match_fiio_spec(hid.product.as_deref(), hid)?;
        lock_unpoison(&self.specs).insert(hid.path.to_ascii_lowercase(), spec);

        let mut filter_types = vec![FilterType::PK, FilterType::LSQ];
        if spec.supports_hsq {
            filter_types.push(FilterType::HSQ);
        }
        if spec.supports_lp_hp {
            filter_types.push(FilterType::LP);
            filter_types.push(FilterType::HP);
        }

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some(format!("FiiO HID ({}B)", spec.max_bands)),
            peq_bands: spec.max_bands,
            peq_gain_min: spec.gain_min,
            peq_gain_max: spec.gain_max,
            peq_q_max: Some(spec.q_max),
            shelf_q_is_slope: spec.shelf_q_comp,
            filter_types,
            supports_ram_preview: true,
            has_peq_toggle: true,
            has_global_gain: spec.has_global_gain,
            global_gain_range_db: None,
            has_gain_mode: false,
            has_medium_gain: false,
            has_dac_filter: true,
            dac_filters: Vec::new(),
            has_dac_work_mode: false,
            dac_work_mode_labels: None,
            has_dac_balance: true,
            balance_max: Some(FIIO_BALANCE_MAX),
            has_mic_gain: false,
            has_led_switch: true,
            has_dre_switch: false,
            has_depop_switch: false,
            peq_slots: spec
                .user_slots
                .iter()
                .enumerate()
                .map(|(i, &slot)| ExtraControlOption {
                    value: i32::from(slot),
                    label: format!("USER {}", i + 1),
                })
                .collect(),
            extra_controls: vec![ExtraControlSpec::hw_volume(
                0,
                i32::from(spec.max_hw_volume()),
                1,
                1.0,
                "",
            )],
            is_software_eq: false,
            write_only: false,
            instant_commit: false,
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let spec = self.spec_for(path);
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;

        let firmware_version = Self::query(&ch, spec.report_id, CMD_FW_VERSION, &[], 300)
            .ok()
            .and_then(|b| parse_fiio_fw_version(&b));

        let preset_id = Self::query(&ch, spec.report_id, CMD_PRESET_SWITCH, &[], 600)
            .ok()
            .and_then(|b| b.get(6).copied())
            .ok_or_else(|| {
                "FiiO preset readback failed; refusing to guess the active slot".to_string()
            })?;
        let peq_enabled = preset_id != spec.disabled_slot;
        let peq_slot = if peq_enabled {
            preset_id
        } else {
            spec.writable_slot
        };

        let global_gain_db = if spec.has_global_gain {
            let response = Self::query(&ch, spec.report_id, CMD_GLOBAL_GAIN, &[], 500)
                .map_err(|error| format!("FiiO preamp readback failed: {error}"))?;
            if response.len() < 8 {
                return Err("FiiO preamp readback was truncated".to_string());
            }
            decode_fiio_gain(response[6], response[7])
        } else {
            0.0
        };

        let dac_filter = Self::query(&ch, spec.report_id, CMD_FILTER_MODE, &[], 250)
            .ok()
            .and_then(|b| b.get(6).copied())
            .and_then(decode_fiio_filter);

        let dac_balance = Self::query(&ch, spec.report_id, CMD_VOL_BALANCE, &[], 250)
            .ok()
            .filter(|b| b.len() >= 8)
            .map(|b| decode_fiio_balance(b[6], b[7]));

        let led_enabled = Self::query(&ch, spec.report_id, CMD_LED_LIGHT, &[], 250)
            .ok()
            .and_then(|b| b.get(6).copied())
            .map(|v| v != 0);

        let mut extra_values = BTreeMap::new();
        if let Some(vol) = Self::query(&ch, spec.report_id, CMD_VOL_OUTPUT, &[], 250)
            .ok()
            .and_then(|b| b.get(6).copied())
            .filter(|&v| v <= spec.max_hw_volume())
        {
            extra_values.insert("hw_volume".to_string(), i32::from(vol));
        }

        let count = Self::query(&ch, spec.report_id, CMD_FILTER_COUNT, &[], 500)
            .ok()
            .and_then(|b| b.get(6).copied())
            .unwrap_or(caps.peq_bands)
            .min(caps.peq_bands);

        let mut bands = Vec::with_capacity(caps.peq_bands as usize);
        let mut bands_complete = true;
        for i in 0..caps.peq_bands {
            let fallback = default_band_freq(i as usize, caps.peq_bands as usize);
            if i >= count {
                // Devices announce fewer active bands than the capability maximum;
                // the remaining slots are intentionally unused.
                bands.push(default_peq_band(i, fallback));
                continue;
            }
            match Self::query(&ch, spec.report_id, CMD_FILTER_PARAMS, &[i], 500) {
                Ok(body) if body.len() >= 14 => {
                    bands.push(parse_fiio_band_with_spec(i, &body, &spec, fallback));
                }
                _ => {
                    bands_complete = false;
                    bands.push(default_peq_band(i, fallback));
                }
            }
        }
        if !bands_complete {
            return Err(
                "FiiO PEQ readback was incomplete; refusing to report a flat curve".to_string(),
            );
        }

        Ok(HardwareState {
            firmware_version,
            peq_slot,
            peq_enabled,
            global_gain_db,
            bands,
            gain_mode: None,
            dac_filter,
            dac_work_mode: None,
            dac_balance,
            mic_gain_db: None,
            led_enabled,
            dre_enabled: None,
            depop_enabled: None,
            extra_values,
            dual_channel_peq: false,
            bands_right: Vec::new(),
        })
    }

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("FiiO HID requires Windows".to_string())
    }

    fn apply_peq_ram(
        &self,
        path: &str,
        _slot: u8,
        global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        #[cfg(windows)]
        {
            let spec = self.spec_for(path);
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;

            if spec.has_global_gain {
                let g = global_gain_db.clamp(spec.gain_min, spec.gain_max);
                let [g_hi, g_lo] = encode_fiio_gain(g);
                ch.send_output_payload(
                    spec.report_id,
                    &build_fiio_packet(true, CMD_GLOBAL_GAIN, &[g_hi, g_lo]),
                    600,
                )?;
            }

            let count = bands.len().min(spec.max_bands as usize) as u8;
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet(true, CMD_FILTER_COUNT, &[count]),
                600,
            )?;
            thread::sleep(Duration::from_millis(60));

            for (idx, band) in bands.iter().take(count as usize).enumerate() {
                let pkt = build_fiio_band_packet_with_spec(idx as u8, band, &spec);
                ch.send_output_payload(spec.report_id, &pkt, 600)?;
                thread::sleep(Duration::from_millis(12));
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, global_gain_db, bands);
            Err("FiiO HID requires Windows".to_string())
        }
    }

    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let spec = self.spec_for(path);
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let target_slot = if spec.user_slots.contains(&slot) {
                slot
            } else {
                spec.user_slots
                    .first()
                    .copied()
                    .unwrap_or(spec.writable_slot)
            };
            thread::sleep(Duration::from_millis(60));
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet(true, spec.save_cmd, &[target_slot]),
                600,
            )?;
            let active_slot = if enabled {
                target_slot
            } else {
                spec.disabled_slot
            };
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet(true, CMD_PRESET_SWITCH, &[active_slot]),
                600,
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot, enabled);
            Err("FiiO HID requires Windows".to_string())
        }
    }

    fn set_peq_enabled(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let spec = self.spec_for(path);
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let target = if enabled {
                if spec.user_slots.contains(&slot) {
                    slot
                } else {
                    spec.user_slots
                        .first()
                        .copied()
                        .unwrap_or(spec.writable_slot)
                }
            } else {
                spec.disabled_slot
            };
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet(true, CMD_PRESET_SWITCH, &[target]),
                600,
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot, enabled);
            Err("FiiO HID requires Windows".to_string())
        }
    }

    fn select_peq_slot(&self, path: &str, slot: u8) -> Result<(), String> {
        #[cfg(windows)]
        {
            let spec = self.spec_for(path);
            let target = if spec.user_slots.contains(&slot) {
                slot
            } else {
                spec.user_slots
                    .first()
                    .copied()
                    .unwrap_or(spec.writable_slot)
            };
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet(true, CMD_PRESET_SWITCH, &[target]),
                600,
            )?;
            thread::sleep(Duration::from_millis(60));
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot);
            Err("FiiO HID requires Windows".to_string())
        }
    }

    fn set_dac_filter(&self, path: &str, filter: DacFilter) -> Result<(), String> {
        #[cfg(windows)]
        {
            let spec = self.spec_for(path);
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet(true, CMD_FILTER_MODE, &[encode_fiio_filter(filter)]),
                600,
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, filter);
            Err("FiiO HID requires Windows".to_string())
        }
    }

    fn set_dac_balance(&self, path: &str, balance: i8) -> Result<(), String> {
        #[cfg(windows)]
        {
            let spec = self.spec_for(path);
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let [l, r] = encode_fiio_balance(balance);
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet(true, CMD_VOL_BALANCE, &[l, r]),
                600,
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, balance);
            Err("FiiO HID requires Windows".to_string())
        }
    }

    fn set_led_enabled(&self, path: &str, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let spec = self.spec_for(path);
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet(true, CMD_LED_LIGHT, &[u8::from(enabled)]),
                600,
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, enabled);
            Err("FiiO HID requires Windows".to_string())
        }
    }

    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        if key != "hw_volume" {
            return Err(format!("Unsupported FiiO extra control: {key}"));
        }
        #[cfg(windows)]
        {
            let spec = self.spec_for(path);
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let vol = value.clamp(0, i32::from(spec.max_hw_volume())) as u8;
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet(true, CMD_VOL_OUTPUT, &[vol]),
                600,
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, value);
            Err("FiiO HID requires Windows".to_string())
        }
    }
}

/// Dallas/Maxim CRC-8 (reflected polynomial 0x8C), identical to `Z4e` / `IN` on `fiiocontrol.fiio.com`.
pub fn fiio_crc8(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &byte in data {
        crc ^= byte;
        for _ in 0..8 {
            crc = if (crc & 1) != 0 {
                (crc >> 1) ^ 0x8C
            } else {
                crc >> 1
            };
        }
    }
    crc
}

pub fn build_fiio_packet(is_set: bool, cmd: u8, payload: &[u8]) -> Vec<u8> {
    let mut pkt = Vec::with_capacity(payload.len() + 8);
    if is_set {
        pkt.extend_from_slice(&[SET_H1, SET_H2, 0, 0, cmd, payload.len() as u8]);
    } else {
        pkt.extend_from_slice(&[GET_H1, GET_H2, 0, 0, cmd, payload.len() as u8]);
    }
    pkt.extend_from_slice(payload);
    let crc = fiio_crc8(&pkt);
    pkt.extend_from_slice(&[crc, END_BYTE]);
    pkt
}

/// `pQ` enum from `fiiocontrol.fiio.com`: 0=SD_SHARP, 1=SHARP, 2=SD_SLOW, 3=SLOW, 4=NO_OVERSAMPLING.
pub fn encode_fiio_filter(filter: DacFilter) -> u8 {
    match filter {
        DacFilter::FastLL => 0,
        DacFilter::FastPC => 1,
        DacFilter::SlowLL => 2,
        DacFilter::SlowPC => 3,
        DacFilter::NonOS => 4,
    }
}

pub fn decode_fiio_filter(raw: u8) -> Option<DacFilter> {
    match raw {
        0 => Some(DacFilter::FastLL),
        1 => Some(DacFilter::FastPC),
        2 => Some(DacFilter::SlowLL),
        3 => Some(DacFilter::SlowPC),
        4 => Some(DacFilter::NonOS),
        _ => None,
    }
}

pub fn encode_fiio_balance(balance: i8) -> [u8; 2] {
    let clamped = balance.clamp(-FIIO_BALANCE_MAX, FIIO_BALANCE_MAX);
    if clamped > 0 {
        [0, clamped as u8]
    } else if clamped < 0 {
        [clamped.unsigned_abs(), 0]
    } else {
        [0, 0]
    }
}

pub fn decode_fiio_balance(left: u8, right: u8) -> i8 {
    if left == 0 && right > 0 {
        (right.min(FIIO_BALANCE_MAX as u8)) as i8
    } else if left > 0 && right == 0 {
        -((left.min(FIIO_BALANCE_MAX as u8)) as i8)
    } else {
        0
    }
}

pub fn parse_fiio_fw_version(body: &[u8]) -> Option<String> {
    if body.len() < 8 {
        return None;
    }
    let len = body[5] as usize;
    if len == 0 || body.len() < 6 + len {
        return None;
    }
    let slice = &body[6..6 + len];
    if slice.iter().all(|&b| b == 0 || (0x20..=0x7E).contains(&b)) {
        let s = String::from_utf8_lossy(slice)
            .trim_matches(|c: char| c == '\0' || c.is_whitespace())
            .to_string();
        if !s.is_empty() {
            return Some(s);
        }
    }
    match slice {
        [maj, min] => Some(format!("V{maj}.{min}")),
        [maj, min, patch, ..] => Some(format!("V{maj}.{min}.{patch}")),
        _ => None,
    }
}

pub fn encode_fiio_gain(gain_db: f32) -> [u8; 2] {
    let raw = (gain_db * 10.0).round().clamp(-240.0, 120.0) as i16;
    raw.to_be_bytes()
}

pub fn decode_fiio_gain(hi: u8, lo: u8) -> f32 {
    let raw = i16::from_be_bytes([hi, lo]);
    (raw as f32) / 10.0
}

fn build_fiio_band_packet_with_spec(index: u8, band: &PeqBand, spec: &FiioModelSpec) -> Vec<u8> {
    let gain = if band.enabled {
        band.gain.clamp(spec.gain_min, spec.gain_max)
    } else {
        0.0
    };
    let freq = band.freq.round().clamp(20.0, 20000.0) as u16;
    let mut q_eff = if spec.rbj_q_comp {
        compensate_q_rbj_write(
            band.q,
            gain,
            band.filter_type,
            spec.q_min,
            spec.q_max.min(10.0),
        )
    } else {
        band.q.clamp(spec.q_min, spec.q_max)
    };
    if spec.shelf_q_comp
        && matches!(band.filter_type, FilterType::LSQ | FilterType::HSQ)
        && band.enabled
    {
        q_eff = compensate_shelf_q_write(band.q, gain, spec.q_min, spec.q_max);
    }
    let q_raw = (q_eff * 100.0).round() as u16;
    let ftype = if !band.enabled {
        0u8 // Disabled LP/HP must collapse to 0 dB PK so they don't keep filtering audio
    } else {
        match band.filter_type {
            FilterType::LSQ => 1u8,
            FilterType::HSQ if spec.supports_hsq => 2u8,
            FilterType::LP if spec.supports_lp_hp => 4u8,
            FilterType::HP if spec.supports_lp_hp => 5u8,
            _ => 0u8,
        }
    };
    let [g_hi, g_lo] = encode_fiio_gain(gain);
    let [f_hi, f_lo] = freq.to_be_bytes();
    let [q_hi, q_lo] = q_raw.to_be_bytes();
    build_fiio_packet(
        true,
        CMD_FILTER_PARAMS,
        &[index, g_hi, g_lo, f_hi, f_lo, q_hi, q_lo, ftype],
    )
}

#[cfg(test)]
pub fn build_fiio_band_packet(index: u8, band: &PeqBand, rbj_q_comp: bool) -> Vec<u8> {
    let spec = FiioModelSpec {
        report_id: 7,
        max_bands: 10,
        writable_slot: 160,
        disabled_slot: 240,
        save_cmd: CMD_SAVE_V1,
        gain_min: -12.0,
        gain_max: 12.0,
        q_min: 0.1,
        q_max: 16.0,
        has_global_gain: true,
        supports_lp_hp: true,
        supports_hsq: true,
        rbj_q_comp,
        shelf_q_comp: false,
        user_slots: SLOTS_160_162,
    };
    build_fiio_band_packet_with_spec(index, band, &spec)
}

fn parse_fiio_band_with_spec(
    index: u8,
    body: &[u8],
    spec: &FiioModelSpec,
    fallback_freq: f32,
) -> PeqBand {
    let gain = decode_fiio_gain(body[7], body[8]);
    let freq = u16::from_be_bytes([body[9], body[10]]) as f32;
    let q_stored = u16::from_be_bytes([body[11], body[12]]) as f32 / 100.0;
    let filter_type = match body[13] {
        1 => FilterType::LSQ,
        2 => FilterType::HSQ,
        4 => FilterType::LP,
        5 => FilterType::HP,
        _ => FilterType::PK,
    };
    if freq < 10.0 && gain.abs() < 0.01 && q_stored < 0.01 {
        return default_peq_band(index, fallback_freq);
    }
    let q_base = if q_stored < 0.1 { 1.0 } else { q_stored };
    let q = if spec.shelf_q_comp && matches!(filter_type, FilterType::LSQ | FilterType::HSQ) {
        decompensate_shelf_q_read(q_base, gain)
    } else if spec.rbj_q_comp {
        decompensate_q_rbj_read(q_base, gain, filter_type)
    } else {
        q_base
    };
    PeqBand {
        index,
        enabled: true,
        filter_type,
        freq: freq.clamp(20.0, 20000.0),
        gain: gain.clamp(spec.gain_min, spec.gain_max),
        q: q.clamp(spec.q_min, spec.q_max),
    }
}

#[cfg(test)]
pub fn parse_fiio_band(index: u8, body: &[u8], rbj_q_comp: bool, fallback_freq: f32) -> PeqBand {
    let spec = FiioModelSpec {
        report_id: 7,
        max_bands: 10,
        writable_slot: 160,
        disabled_slot: 240,
        save_cmd: CMD_SAVE_V1,
        gain_min: -12.0,
        gain_max: 12.0,
        q_min: 0.1,
        q_max: 16.0,
        has_global_gain: true,
        supports_lp_hp: true,
        supports_hsq: true,
        rbj_q_comp,
        shelf_q_comp: false,
        user_slots: SLOTS_160_162,
    };
    parse_fiio_band_with_spec(index, body, &spec, fallback_freq)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_fiio_hid(product: &str, rids: &[u8]) -> HidDeviceInfo {
        HidDeviceInfo {
            path: format!("hid://fiio_{product}"),
            transport: crate::drivers::TransportKind::Hid,
            vid: 0x2972,
            pid: 0x0001,
            version: 0,
            manufacturer: Some("FiiO".into()),
            product: Some(product.into()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0xFF00,
            usage: 1,
            input_report_len: 64,
            output_report_len: 64,
            feature_report_len: 0,
            input_report_ids: rids.to_vec(),
            output_report_ids: rids.to_vec(),
        }
    }

    #[test]
    fn fiio_gain_and_band_roundtrip() {
        let [hi, lo] = encode_fiio_gain(-4.5);
        assert!((decode_fiio_gain(hi, lo) + 4.5).abs() < 0.01);

        let band = PeqBand {
            index: 2,
            enabled: true,
            filter_type: FilterType::LSQ,
            freq: 105.0,
            gain: 3.5,
            q: 0.71,
        };
        let pkt = build_fiio_band_packet(2, &band, false);
        assert_eq!(pkt[0], SET_H1);
        assert_eq!(pkt[4], CMD_FILTER_PARAMS);
        assert_eq!(pkt[pkt.len() - 2], fiio_crc8(&pkt[..pkt.len() - 2]));
        assert_eq!(*pkt.last().unwrap(), END_BYTE);

        let parsed = parse_fiio_band(2, &pkt, false, 100.0);
        assert_eq!(parsed.filter_type, FilterType::LSQ);
        assert_eq!(parsed.freq, 105.0);
        assert!((parsed.gain - 3.5).abs() < 0.05);
        assert!((parsed.q - 0.71).abs() < 0.02);

        // LP / HP filter encoding (Ge.LOW_PASS=4, Ge.HIGH_PASS=5)
        let hp = PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::HP,
            freq: 35.0,
            gain: 0.0,
            q: 0.71,
        };
        let hp_pkt = build_fiio_band_packet(0, &hp, false);
        assert_eq!(hp_pkt[13], 5);
        assert_eq!(
            parse_fiio_band(0, &hp_pkt, false, 30.0).filter_type,
            FilterType::HP
        );
    }

    #[test]
    fn fiio_hw_controls_and_model_specs_match_webhid() {
        // CRC-8 spot-check against Z4e table (Z4e[1]=94, Z4e[2]=188)
        assert_eq!(fiio_crc8(&[1]), 94);
        assert_eq!(fiio_crc8(&[2]), 188);

        for (raw, flt) in [
            (0, DacFilter::FastLL),
            (1, DacFilter::FastPC),
            (2, DacFilter::SlowLL),
            (3, DacFilter::SlowPC),
            (4, DacFilter::NonOS),
        ] {
            assert_eq!(encode_fiio_filter(flt), raw);
            assert_eq!(decode_fiio_filter(raw), Some(flt));
        }
        assert_eq!(decode_fiio_filter(5), None);

        assert_eq!(encode_fiio_balance(0), [0, 0]);
        assert_eq!(encode_fiio_balance(6), [0, 6]);
        assert_eq!(encode_fiio_balance(-8), [8, 0]);
        assert_eq!(decode_fiio_balance(0, 6), 6);
        assert_eq!(decode_fiio_balance(8, 0), -8);

        let fw_ascii = build_fiio_packet(false, CMD_FW_VERSION, b"1.2.3");
        assert_eq!(parse_fiio_fw_version(&fw_ascii).as_deref(), Some("1.2.3"));
        let fw_bin = build_fiio_packet(false, CMD_FW_VERSION, &[2, 15]);
        assert_eq!(parse_fiio_fw_version(&fw_bin).as_deref(), Some("V2.15"));

        // Model specs verified from fiiocontrol.fiio.com
        let ka15 = match_fiio_spec(Some("FIIO KA15"), &mock_fiio_hid("FIIO KA15", &[7])).unwrap();
        assert_eq!(ka15.writable_slot, 160);
        assert_eq!(ka15.disabled_slot, 10);

        let ka17 = match_fiio_spec(Some("FIIO KA17"), &mock_fiio_hid("FIIO KA17", &[1])).unwrap();
        assert_eq!(ka17.writable_slot, 4);
        assert_eq!(ka17.disabled_slot, 10);
        assert_eq!(ka17.user_slots, &[4, 8, 9]);
        assert!(ka17.rbj_q_comp);

        let k17 =
            match_fiio_spec(Some("FIIO K17 R2R"), &mock_fiio_hid("FIIO K17 R2R", &[7])).unwrap();
        assert_eq!(k17.max_bands, 31);
        assert_eq!(k17.q_max, 128.0);
        assert!(!k17.has_global_gain);
        assert_eq!(k17.gain_min, -24.0);
        assert_eq!(k17.user_slots.len(), 10);
        assert_eq!(k17.user_slots[0], 7);
        assert_eq!(k17.user_slots[9], 16);

        let qx13 = match_fiio_spec(Some("FIIO QX13"), &mock_fiio_hid("FIIO QX13", &[7])).unwrap();
        assert_eq!(qx13.save_cmd, CMD_SAVE_V1);
        assert!(qx13.rbj_q_comp);
        assert!(qx13.shelf_q_comp);
        assert_eq!(qx13.user_slots.len(), 10);

        let k15 = match_fiio_spec(Some("FIIO K15"), &mock_fiio_hid("FIIO K15", &[7])).unwrap();
        assert_eq!(k15.save_cmd, CMD_SAVE_V1);
        assert_eq!(k15.user_slots, SLOTS_160_169);
        assert_eq!(k15.disabled_slot, 255);

        let roo =
            match_fiio_spec(Some("JadeAudio ROO"), &mock_fiio_hid("JadeAudio ROO", &[7])).unwrap();
        assert_eq!(roo.user_slots, SLOTS_160_169);
        assert!(!roo.supports_lp_hp);
        assert!(roo.supports_hsq);

        let drv = FiioDriver::new();
        let caps = drv.probe(&mock_fiio_hid("SNOWSKY Melody", &[7])).unwrap();
        assert!(caps.has_dac_filter);
        assert!(caps.has_dac_balance);
        assert_eq!(caps.balance_max, Some(12));
        assert!(caps.has_led_switch);
        assert_eq!(caps.peq_gain_min, -24.0);
        assert!(caps.filter_types.contains(&FilterType::LP));

        let ls_tc2 = drv.probe(&mock_fiio_hid("FIIO DSP Audio", &[7])).unwrap();
        assert_eq!(ls_tc2.peq_bands, 5);
        assert_eq!(
            ls_tc2.peq_slots.iter().map(|s| s.value).collect::<Vec<_>>(),
            vec![160]
        );
        let ka17_caps = drv.probe(&mock_fiio_hid("FIIO KA17", &[1])).unwrap();
        assert_eq!(
            ka17_caps
                .peq_slots
                .iter()
                .map(|s| s.value)
                .collect::<Vec<_>>(),
            vec![4, 8, 9]
        );

        let mage_caps = drv.probe(&mock_fiio_hid("SNOWSKY MAGE", &[7])).unwrap();
        assert!(!mage_caps.filter_types.contains(&FilterType::HSQ));
        assert!(mage_caps.filter_types.contains(&FilterType::LP));
        assert!(mage_caps.filter_types.contains(&FilterType::HP));
        assert_eq!(
            mage_caps
                .peq_slots
                .iter()
                .map(|s| s.value)
                .collect::<Vec<_>>(),
            vec![160, 161, 162]
        );

        // Retro Nano disabled_slot=11 (confirmed by both official Web & upstream devicePEQ)
        let retro = match_fiio_spec(Some("SNOWSKY RETRO NANO"), &mock_fiio_hid("SNOWSKY RETRO NANO", &[7])).unwrap();
        assert_eq!(retro.disabled_slot, 11);
        assert_eq!(retro.user_slots, SLOTS_160_162);

        // BTR17 uses 0x21 save_cmd; BTR19 / BTR25 / MAGE conservatively use official default 0x19
        let btr17 = match_fiio_spec(Some("FIIO BTR17"), &mock_fiio_hid("FIIO BTR17", &[7])).unwrap();
        assert_eq!(btr17.save_cmd, CMD_SAVE_V2);
        for name in ["FIIO BTR19", "FIIO BTR25", "SNOWSKY MAGE"] {
            let s = match_fiio_spec(Some(name), &mock_fiio_hid(name, &[7])).unwrap();
            assert_eq!(s.save_cmd, CMD_SAVE_V1, "{name} should use CMD_SAVE_V1");
        }

        // SNOWSKY MAGE must fall back unsupported HSQ to PK (0) on write
        let mage_spec = match_fiio_spec(Some("SNOWSKY MAGE"), &mock_fiio_hid("SNOWSKY MAGE", &[7])).unwrap();
        let hsq_band = PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::HSQ,
            freq: 8000.0,
            gain: 2.0,
            q: 0.71,
        };
        let mage_pkt = build_fiio_band_packet_with_spec(0, &hsq_band, &mage_spec);
        assert_eq!(mage_pkt[13], 0, "SNOWSKY MAGE must encode HSQ as PK (0)");

        // K17 / K19 enforce q_min = 0.4 on write and readback
        assert_eq!(k17.q_min, 0.4);
        let low_q_band = PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 1000.0,
            gain: 2.0,
            q: 0.2,
        };
        let k17_pkt = build_fiio_band_packet_with_spec(0, &low_q_band, &k17);
        assert_eq!(u16::from_be_bytes([k17_pkt[11], k17_pkt[12]]), 40);
        let mut low_q_rx = k17_pkt;
        low_q_rx[11..13].copy_from_slice(&20u16.to_be_bytes());
        assert!((parse_fiio_band_with_spec(0, &low_q_rx, &k17, 1000.0).q - 0.4).abs() < 0.001);
    }

    #[test]
    fn fiio_qx13_shelf_q_compensation_roundtrips() {
        let spec = match_fiio_spec(Some("FIIO QX13"), &mock_fiio_hid("FIIO QX13", &[7])).unwrap();
        let band = PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::LSQ,
            freq: 105.0,
            gain: 6.0,
            q: 1.0,
        };
        let pkt = build_fiio_band_packet_with_spec(0, &band, &spec);
        let q_raw = u16::from_be_bytes([pkt[11], pkt[12]]);
        assert_eq!(q_raw, 71);
        let parsed = parse_fiio_band_with_spec(0, &pkt, &spec, 100.0);
        assert!((parsed.q - 1.0).abs() < 0.02, "parsed q {}", parsed.q);

        // Shelf slope semantics cap only LSQ/HSQ; peaking filters keep the full hardware Q range.
        let caps = FiioDriver::new()
            .probe(&mock_fiio_hid("FIIO QX13", &[7]))
            .expect("QX13 caps");
        assert!(caps.uses_shelf_slope());
        assert_eq!(caps.peq_q_max, Some(8.0));
        assert_eq!(caps.q_max_for_filter(FilterType::PK), 8.0);
        assert_eq!(caps.q_max_for_filter(FilterType::LSQ), 1.0);
        assert_eq!(caps.q_max_for_filter(FilterType::HSQ), 1.0);
    }
}
