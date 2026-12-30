use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use crate::drivers::{
    compensate_q_rbj_write, compensate_shelf_q_write, decompensate_q_rbj_read,
    decompensate_shelf_q_read, DacDriver, HidDeviceInfo,
};
use crate::model::{
    default_band_freq, default_peq_band, opt_i18n, opt_lit, DacFilter, DacWorkMode,
    DriverCapabilities, ExtraControlKind, ExtraControlOption, ExtraControlSpec, FilterType,
    GainMode, HardwareState, PeqBand,
};
use crate::state::lock_unpoison;

const FIIO_VIDS: &[u16] = &[0x2972, 0x0A12];
const FIIO_KA17_PID: u16 = 0x0093;

const SET_H1: u8 = 0xAA;
const SET_H2: u8 = 0x0A;
const GET_H1: u8 = 0xBB;
const GET_H2: u8 = 0x0B;
const END_BYTE: u8 = 0xEE;

/// Hardware & PEQ commands verified from official `FiiOControl_V5.0.0.apk`
/// (`assets/flutter_assets/assets/database/sc_config_default.db`) and real KA17 V2.25 captures.
const CMD_VOL_LIMIT: u8 = 0x01;
const CMD_VOL_OUTPUT: u8 = 0x02;
const CMD_DAC_FILTER: u8 = 0x03;
const CMD_GAIN_MODE: u8 = 0x04;
const CMD_DAC_WORK_MODE: u8 = 0x05;
const CMD_LED_LIGHT: u8 = 0x06;
const CMD_VOL_BALANCE: u8 = 0x07;
const CMD_COAXIAL_SPDIF: u8 = 0x08;
const CMD_FW_VERSION: u8 = 0x0B;
const CMD_VOL_STEPS: u8 = 0x0C;
const CMD_HID_MODE: u8 = 0x0D;
const CMD_BRIGHTNESS: u8 = 0x0E;
const CMD_SCREEN_OFF: u8 = 0x0F;
const CMD_SCREEN_ROTATE: u8 = 0x10;
const CMD_LANGUAGE: u8 = 0x11;
const CMD_MIC_DETECT: u8 = 0x12;
const CMD_SCREEN_THEME: u8 = 0x14;
const CMD_FILTER_PARAMS: u8 = 0x15;
const CMD_PRESET_SWITCH: u8 = 0x16;
const CMD_GLOBAL_GAIN: u8 = 0x17;
const CMD_FILTER_COUNT: u8 = 0x18;
const CMD_SAVE_V1: u8 = 0x19;
const CMD_UAC_VERSION: u8 = 0x20;
const CMD_SAVE_V2: u8 = 0x21;
const CMD_DRE: u8 = 0x32;
const CMD_AUDIO_MODE: u8 = 0x3A;

const FIIO_BALANCE_MAX: i8 = 12;
const KA17_BALANCE_MAX: i8 = 6;

const SLOTS_SINGLE_160: &[u8] = &[160];
const SLOTS_160_162: &[u8] = &[160, 161, 162];
const SLOTS_160_169: &[u8] = &[160, 161, 162, 163, 164, 165, 166, 167, 168, 169];
const SLOTS_7_9: &[u8] = &[7, 8, 9];
const SLOTS_7_16: &[u8] = &[7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
const SLOTS_KA17: &[u8] = &[4, 8, 9];
const SLOTS_JA11: &[u8] = &[3];

/// Hardware control profile verified from `FiiOControl_V5.0.0.apk` (`sc_config_default.db`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FiioHwProfile {
    /// KA17 (`builder=0xF001`): 8-mode ES9069Q filter (`0x03`), Gain (`0x04`), Balance ±6 (`0x07`),
    /// Vol steps 60/120 (`0x0C`), Vol limit (`0x01`), Vol (`0x02`), HID mode A/B/C (`0x0D`),
    /// Brightness 1–5 (`0x0E`), Auto screen off 5–60s (`0x0F`), Screen rotate (`0x10`), Language (`0x11`).
    Ka17,
    /// KA15 (`builder=0x0065`): 5-mode CS43198 filter (`0x03`), Class AB/H (`0x05`), Balance ±12 (`0x07`),
    /// Coaxial (`0x08`), DRE (`0x32`), Vol steps 60/120 (`0x0C`), Vol (`0x02`), Brightness 0–10 (`0x0E`),
    /// Auto screen off presets (`0x0F`), Screen rotate (`0x10`), Language (`0x11`), UAC 1.0/2.0 (`0x20`).
    Ka15,
    /// QX13 (`builder=0x0065`): 7-mode ESS filter (`0x03`), Gain (`0x04`), Balance ±12 (`0x07`),
    /// Coaxial (`0x08`), Vol steps 60/120 (`0x0C`), Vol limit (`0x01`), Vol (`0x02`), HID mode A/B/C (`0x0D`),
    /// Brightness 1–5 (`0x0E`), Auto screen off presets (`0x0F`), Screen rotate (`0x10`), Language (`0x11`),
    /// Theme 1–6 (`0x14`), UAC 1.0/2.0 (`0x20`).
    Qx13,
    /// QX11 (`builder=0x0065`): 8-mode ESS filter (`0x03`, non-sequential values), Gain (`0x04`),
    /// Balance ±12 (`0x07`), Coaxial (`0x08`), Vol steps (`0x0C`), Vol limit (`0x01`), Vol (`0x02`),
    /// Brightness 1–5 (`0x0E`), Auto screen off (`0x0F`), Screen rotate (`0x10`), Language (`0x11`), Theme (`0x14`).
    Qx11,
    /// SNOWSKY MELODY (`builder=0x0065`): 5-mode CS43198 filter (`0x03`), Gain (`0x04`), Class AB/H (`0x05`),
    /// LED (`0x06`), Balance ±12 (`0x07`), Coaxial (`0x08`), Vol steps (`0x0C`), Vol (`0x02`),
    /// HID mode A/B (`0x0D`), Mic detect (`0x12`), UAC 1.0/2.0 (`0x20`), DRE (`0x32`).
    Melody,
    /// SNOWSKY TINY A/B (`builder=0x0065`): LED (`0x06`), Balance ±12 (`0x07`), Vol steps (`0x0C`),
    /// Vol (`0x02`), Mic detect (`0x12`), UAC 1.0/2.0 (`0x20`).
    Tiny,
    /// JadeAudio JIEZI (`builder=0x0065`): Balance ±12 (`0x07`), Vol steps (`0x0C`), Vol (`0x02`),
    /// Mic detect (`0x12`), UAC 1.0/2.0 (`0x20`).
    Jiezi,
    /// JadeAudio JA11 (`builder=0xF002`): Vol 0–60 (`0x02`), Mic detect (`0x12`), UAC 1.0/2.0 (`0x20`).
    Ja11,
    /// SNOWSKY MAGE (`builder=0x0065`): LED (`0x06`), Mic detect (`0x12`), Music/Game mode (`0x3A`).
    Mage,
    /// Fallback for other FiiO HID models (BTR/K/DM/etc.): 5-mode filter (`0x03`), Balance ±12 (`0x07`),
    /// LED (`0x06`), HW volume (`0x02`).
    Generic,
}

impl FiioHwProfile {
    fn has_gain_mode(self) -> bool {
        matches!(self, Self::Ka17 | Self::Qx13 | Self::Qx11 | Self::Melody)
    }

    fn has_standard_5filter(self) -> bool {
        matches!(self, Self::Ka15 | Self::Melody | Self::Generic)
    }

    fn has_ess_filter_extra(self) -> bool {
        matches!(self, Self::Ka17 | Self::Qx13 | Self::Qx11)
    }

    fn has_dac_work_mode(self) -> bool {
        matches!(self, Self::Ka15 | Self::Melody)
    }

    fn has_led_switch(self) -> bool {
        matches!(self, Self::Melody | Self::Tiny | Self::Mage | Self::Generic)
    }

    fn has_dre_switch(self) -> bool {
        matches!(self, Self::Ka15 | Self::Melody)
    }

    fn balance_max(self) -> Option<i8> {
        match self {
            Self::Ka17 => Some(KA17_BALANCE_MAX),
            Self::Ja11 | Self::Mage => None,
            _ => Some(FIIO_BALANCE_MAX),
        }
    }

    fn has_vol_steps(self) -> bool {
        matches!(
            self,
            Self::Ka17
                | Self::Ka15
                | Self::Qx13
                | Self::Qx11
                | Self::Melody
                | Self::Tiny
                | Self::Jiezi
        )
    }

    fn has_vol_limit(self) -> bool {
        matches!(self, Self::Ka17 | Self::Qx13 | Self::Qx11)
    }

    fn has_hw_volume(self) -> bool {
        !matches!(self, Self::Mage)
    }

    fn has_coaxial(self) -> bool {
        matches!(self, Self::Ka15 | Self::Qx13 | Self::Qx11 | Self::Melody)
    }

    fn has_uac_mode(self) -> bool {
        matches!(
            self,
            Self::Ka15 | Self::Qx13 | Self::Melody | Self::Tiny | Self::Jiezi | Self::Ja11
        )
    }

    fn has_hid_mode(self) -> bool {
        matches!(self, Self::Ka17 | Self::Qx13 | Self::Melody)
    }

    fn has_screen_controls(self) -> bool {
        matches!(self, Self::Ka17 | Self::Ka15 | Self::Qx13 | Self::Qx11)
    }

    fn has_theme(self) -> bool {
        matches!(self, Self::Qx13 | Self::Qx11)
    }

    fn has_mic_detect(self) -> bool {
        matches!(
            self,
            Self::Melody | Self::Tiny | Self::Jiezi | Self::Ja11 | Self::Mage
        )
    }

    fn has_audio_mode(self) -> bool {
        matches!(self, Self::Mage)
    }

    fn default_volume_max(self, max_bands: u8) -> u8 {
        match self {
            Self::Qx11 => 120,
            Self::Ka17 | Self::Ka15 | Self::Qx13 | Self::Melody | Self::Tiny | Self::Jiezi
            | Self::Ja11 => 60,
            Self::Mage => 60,
            Self::Generic => {
                if max_bands >= 10 {
                    120
                } else {
                    60
                }
            }
        }
    }

    fn ess_filter_options(self) -> Option<Vec<ExtraControlOption>> {
        match self {
            // KA17 ES9069Q 8 filters (`sc_config_default.db` values 0..=7)
            Self::Ka17 => Some(vec![
                opt_lit(0, "MINI"),
                opt_lit(1, "FAST-R"),
                opt_lit(2, "FAST"),
                opt_lit(3, "MINI-SD"),
                opt_lit(4, "MINI-S"),
                opt_lit(5, "MINI-F"),
                opt_lit(6, "SLOW"),
                opt_lit(7, "FAST-A"),
            ]),
            // QX13 ES9027PRO 7 filters (`sc_config_default.db` values 0..=6)
            Self::Qx13 => Some(vec![
                opt_lit(0, "FAST"),
                opt_lit(1, "MINI-S"),
                opt_lit(2, "MINI-F"),
                opt_lit(3, "SLOW"),
                opt_lit(4, "FAST-R"),
                opt_lit(5, "MINI"),
                opt_lit(6, "FAST-A"),
            ]),
            // QX11 8 filters (`sc_config_default.db` explicit wire values [6,7,2,9,4,3,1,8])
            Self::Qx11 => Some(vec![
                opt_lit(6, "MINI"),
                opt_lit(7, "FAST-R"),
                opt_lit(2, "FAST"),
                opt_lit(9, "MINI-SD"),
                opt_lit(4, "MINI-S"),
                opt_lit(3, "MINI-F"),
                opt_lit(1, "SLOW"),
                opt_lit(8, "FAST-A"),
            ]),
            _ => None,
        }
    }

    fn build_extra_controls(self, vol_max: i32) -> Vec<ExtraControlSpec> {
        let mut out = Vec::new();
        if self.has_hw_volume() {
            out.push(ExtraControlSpec::hw_volume(0, vol_max, 1, 1.0, ""));
        }
        if self.has_vol_limit() {
            let min_limit = if matches!(self, Self::Qx11) { 20 } else { 0 };
            out.push(ExtraControlSpec::slider(
                "fiio_vol_limit",
                min_limit,
                vol_max,
                1,
                1.0,
                "",
            ));
        }
        if self.has_vol_steps() {
            out.push(ExtraControlSpec::select_reloading(
                "fiio_vol_steps",
                &[opt_lit(0, "60"), opt_lit(1, "120")],
            ));
        }
        if let Some(opts) = self.ess_filter_options() {
            out.push(ExtraControlSpec::select("fiio_es_filter", &opts));
        }
        if self.has_coaxial() {
            out.push(ExtraControlSpec::toggle("fiio_coaxial"));
        }
        if self.has_uac_mode() {
            out.push(ExtraControlSpec::select(
                "fiio_uac_mode",
                &[opt_lit(0, "UAC 1.0"), opt_lit(1, "UAC 2.0")],
            ));
        }
        if self.has_hid_mode() {
            let mut opts = vec![opt_lit(0, "A"), opt_lit(1, "B")];
            if !matches!(self, Self::Melody) {
                opts.push(opt_lit(2, "C"));
            }
            out.push(ExtraControlSpec::select("fiio_hid_mode", &opts));
        }
        if self.has_screen_controls() {
            match self {
                Self::Ka15 => {
                    out.push(ExtraControlSpec::slider(
                        "fiio_brightness",
                        0,
                        10,
                        1,
                        1.0,
                        "",
                    ));
                    out.push(ExtraControlSpec::select(
                        "fiio_screen_off",
                        &[
                            opt_lit(0, "15s"),
                            opt_lit(1, "30s"),
                            opt_lit(2, "1m"),
                            opt_lit(3, "2m"),
                            opt_lit(4, "5m"),
                            opt_lit(5, "10m"),
                            opt_lit(6, "30m"),
                        ],
                    ));
                }
                Self::Ka17 => {
                    out.push(ExtraControlSpec::slider(
                        "fiio_brightness",
                        1,
                        5,
                        1,
                        1.0,
                        "",
                    ));
                    out.push(ExtraControlSpec::slider(
                        "fiio_screen_off",
                        5,
                        60,
                        5,
                        1.0,
                        "s",
                    ));
                }
                Self::Qx13 | Self::Qx11 => {
                    out.push(ExtraControlSpec::slider(
                        "fiio_brightness",
                        1,
                        5,
                        1,
                        1.0,
                        "",
                    ));
                    out.push(ExtraControlSpec::select(
                        "fiio_screen_off",
                        &[
                            opt_lit(0, "10s"),
                            opt_lit(1, "20s"),
                            opt_lit(2, "30s"),
                            opt_lit(3, "60s"),
                            opt_lit(4, "90s"),
                            opt_lit(5, "120s"),
                        ],
                    ));
                }
                _ => {}
            }
            out.push(ExtraControlSpec::toggle("fiio_screen_rotation"));
            out.push(ExtraControlSpec::select(
                "fiio_language",
                &[opt_lit(0, "中文"), opt_lit(1, "English")],
            ));
        }
        if self.has_theme() {
            out.push(ExtraControlSpec::select(
                "fiio_theme",
                &[
                    opt_lit(0, "1"),
                    opt_lit(1, "2"),
                    opt_lit(2, "3"),
                    opt_lit(3, "4"),
                    opt_lit(4, "5"),
                    opt_lit(5, "6"),
                ],
            ));
        }
        if self.has_mic_detect() {
            out.push(ExtraControlSpec::toggle("fiio_mic_detect"));
        }
        if self.has_audio_mode() {
            out.push(ExtraControlSpec::select(
                "fiio_audio_mode",
                &[
                    opt_i18n(0, "optMusicMode", "Music"),
                    opt_i18n(1, "optGameMode", "Game"),
                ],
            ));
        }
        out
    }
}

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
    hw_profile: FiioHwProfile,
    bcd_version: u16,
}

const DEFAULT_FIIO_SPEC: FiioModelSpec = FiioModelSpec {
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
    supports_lp_hp: true,
    supports_hsq: true,
    rbj_q_comp: false,
    shelf_q_comp: false,
    user_slots: SLOTS_160_162,
    hw_profile: FiioHwProfile::Generic,
    bcd_version: 0,
};

impl FiioModelSpec {
    fn max_hw_volume(&self, steps_120: Option<bool>) -> u8 {
        if self.hw_profile.has_vol_steps() {
            if let Some(is_120) = steps_120 {
                return if is_120 { 120 } else { 60 };
            }
        }
        self.hw_profile.default_volume_max(self.max_bands)
    }

    fn resolve_user_slot(&self, slot: u8) -> u8 {
        if self.user_slots.contains(&slot) {
            slot
        } else {
            self.user_slots
                .first()
                .copied()
                .unwrap_or(self.writable_slot)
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
            supports_lp_hp: false,
            user_slots: SLOTS_JA11,
            hw_profile: FiioHwProfile::Ja11,
            ..DEFAULT_FIIO_SPEC
        }
    } else if p.contains("JIEZI") {
        FiioModelSpec {
            report_id: 2,
            max_bands: 5,
            hw_profile: FiioHwProfile::Jiezi,
            ..DEFAULT_FIIO_SPEC
        }
    } else if p.contains("ROO") || p.contains("KORA") {
        FiioModelSpec {
            max_bands: 5,
            supports_lp_hp: false,
            user_slots: SLOTS_160_169,
            ..DEFAULT_FIIO_SPEC
        }
    } else if p.contains("KA17") || (hid.vid == 0x2972 && hid.pid == FIIO_KA17_PID) {
        // fiiocontrol.fiio.com + FiiOControl V5.0.0 APK (builder=0xF001):
        // Report ID 1, USER1=4, USER2=8, USER3=9, BYPASS=10
        FiioModelSpec {
            report_id: 1,
            writable_slot: 4,
            disabled_slot: 10,
            rbj_q_comp: true,
            user_slots: SLOTS_KA17,
            hw_profile: FiioHwProfile::Ka17,
            ..DEFAULT_FIIO_SPEC
        }
    } else if p.contains("KA15") {
        // fiiocontrol.fiio.com + FiiOControl V5.0.0 APK (builder=0x0065): USER1..3=160..162, closeEq=10
        FiioModelSpec {
            disabled_slot: 10,
            hw_profile: FiioHwProfile::Ka15,
            ..DEFAULT_FIIO_SPEC
        }
    } else if p.contains("BTR13")
        || p.contains("BTR15")
        || p.contains("BT11")
        || p.contains("AIR LINK")
    {
        // Conservative upstream slots 7..9 / disabled=11 (official Web lists 160..169 for BT11/Air Link; pending hardware)
        FiioModelSpec {
            writable_slot: 7,
            disabled_slot: 11,
            supports_lp_hp: !p.contains("BTR15"),
            user_slots: SLOTS_7_9,
            ..DEFAULT_FIIO_SPEC
        }
    } else if p.contains("BTR17") {
        // Upstream devicePEQ explicitly specifies saveCommandId=0x21 for BTR17
        FiioModelSpec {
            save_cmd: CMD_SAVE_V2,
            gain_min: -24.0,
            user_slots: SLOTS_160_169,
            ..DEFAULT_FIIO_SPEC
        }
    } else if p.contains("BTR19") || p.contains("BTR25") || p.contains("MAGE") {
        // No 0x21 evidence for BTR19/BTR25/MAGE -> conservatively use official Web default CMD_SAVE_V1 (0x19)
        let is_mage = p.contains("MAGE");
        FiioModelSpec {
            gain_min: -24.0,
            supports_hsq: !is_mage,
            user_slots: if is_mage {
                SLOTS_160_162
            } else {
                SLOTS_160_169
            },
            hw_profile: if is_mage {
                FiioHwProfile::Mage
            } else {
                FiioHwProfile::Generic
            },
            ..DEFAULT_FIIO_SPEC
        }
    } else if p.contains("K19") || p.contains("K17") {
        // K17 / K17 R2R / K19: 31-band, Q 0.4..128, no global gain (`z3e` in fiiocontrol)
        FiioModelSpec {
            max_bands: 31,
            writable_slot: 7,
            disabled_slot: 17,
            save_cmd: CMD_SAVE_V2,
            gain_min: -24.0,
            q_min: 0.4,
            q_max: 128.0,
            has_global_gain: false,
            supports_lp_hp: false,
            user_slots: SLOTS_7_16,
            ..DEFAULT_FIIO_SPEC
        }
    } else if p.contains("K15") {
        // Official Web: 160..169, disabled=255 (upstream lists 7..16 / 240; pending hardware)
        FiioModelSpec {
            disabled_slot: 255,
            gain_min: -24.0,
            user_slots: SLOTS_160_169,
            ..DEFAULT_FIIO_SPEC
        }
    } else if p.contains("QX13") {
        FiioModelSpec {
            gain_min: -24.0,
            rbj_q_comp: true,
            shelf_q_comp: true,
            user_slots: SLOTS_160_169,
            hw_profile: FiioHwProfile::Qx13,
            ..DEFAULT_FIIO_SPEC
        }
    } else if p.contains("QX11") {
        FiioModelSpec {
            gain_min: -24.0,
            user_slots: SLOTS_160_169,
            hw_profile: FiioHwProfile::Qx11,
            ..DEFAULT_FIIO_SPEC
        }
    } else if p.contains("MELODY") {
        FiioModelSpec {
            gain_min: -24.0,
            user_slots: SLOTS_160_162,
            hw_profile: FiioHwProfile::Melody,
            ..DEFAULT_FIIO_SPEC
        }
    } else if p.contains("TINY A")
        || p.contains("TINY B")
        || p.contains("LS-TC2")
        || p.contains("LS TC2")
        || p == "FIIO DSP AUDIO"
    {
        let is_tiny = p.contains("TINY");
        FiioModelSpec {
            max_bands: 5,
            supports_lp_hp: is_tiny,
            user_slots: if is_tiny {
                SLOTS_160_162
            } else {
                SLOTS_SINGLE_160
            },
            hw_profile: if is_tiny {
                FiioHwProfile::Tiny
            } else {
                FiioHwProfile::Generic
            },
            ..DEFAULT_FIIO_SPEC
        }
    } else if p.contains("DM15")
        || (hid.vid == 0x2972 && matches!(hid.pid, 0x0153 | 0x0154 | 0x0163 | 0x0164))
    {
        // FiiO DM15 / DM15 R2R (official driver v6.16.0 INF: 2972:0153/0154 & 2972:0163/0164):
        // 10B PEQ, USER1..USER10 = 160..169, disabled = 240.
        FiioModelSpec {
            user_slots: SLOTS_160_169,
            ..DEFAULT_FIIO_SPEC
        }
    } else if p.contains("RETRO NANO") {
        // Both official Web (`close_eq_values=[11]`) and upstream devicePEQ (`disabledPresetId=11`) agree
        FiioModelSpec {
            disabled_slot: 11,
            ..DEFAULT_FIIO_SPEC
        }
    } else if p.contains("TRUSTBLU")
        || p.contains("FG3")
        || p.contains("FX25")
        || p.contains("JD1 GAMING")
        || p.contains("KG13")
    {
        FiioModelSpec {
            supports_lp_hp: !p.contains("FX25"),
            user_slots: if p.contains("TRUSTBLU") {
                SLOTS_160_169
            } else if p.contains("FX25") {
                SLOTS_SINGLE_160
            } else {
                SLOTS_160_162
            },
            ..DEFAULT_FIIO_SPEC
        }
    } else {
        // Generic FiiO / JadeAudio / Snowsky (K13, K13 R2R, BR15 R2R, AIR AMP,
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
            || p.contains("AIR AMP")
        {
            SLOTS_160_169
        } else {
            SLOTS_160_162
        };
        FiioModelSpec {
            report_id: rid,
            gain_min: -24.0,
            supports_lp_hp,
            user_slots,
            ..DEFAULT_FIIO_SPEC
        }
    };

    spec.bcd_version = hid.version;

    // Confirm this HID interface is truly bidirectional and exposes the target report ID
    // on both input and output pipes (skips media/consumer/output-only collections).
    if hid.input_report_len < 8 || hid.output_report_len < 8 {
        return None;
    }
    if !(hid.output_report_ids.contains(&spec.report_id)
        && hid.input_report_ids.contains(&spec.report_id))
    {
        spec.report_id = [7u8, 1u8, 2u8]
            .into_iter()
            .find(|id| hid.output_report_ids.contains(id) && hid.input_report_ids.contains(id))?;
    }
    Some(spec)
}

pub struct FiioDriver {
    specs: Mutex<HashMap<String, FiioModelSpec>>,
    /// Cached `0x0C` volume-step mode (`true` = 120 steps, `false` = 60 steps) per device path
    /// so `refresh_capabilities` keeps `hw_volume` and `fiio_vol_limit` slider bounds accurate.
    vol_steps_120: Mutex<HashMap<String, bool>>,
    seq: AtomicU16,
}

#[cfg(windows)]
#[derive(Clone, Copy)]
struct QueryConfig {
    report_id: u8,
    timeout_ms: u64,
    pacing_ms: u64,
}

impl FiioDriver {
    pub fn new() -> Self {
        Self {
            specs: Mutex::new(HashMap::new()),
            vol_steps_120: Mutex::new(HashMap::new()),
            seq: AtomicU16::new(0),
        }
    }

    fn next_seq(&self) -> u16 {
        self.seq.fetch_add(1, Ordering::Relaxed)
    }

    fn spec_for(&self, path: &str) -> FiioModelSpec {
        lock_unpoison(&self.specs)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or(FiioModelSpec {
                gain_min: -24.0,
                ..DEFAULT_FIIO_SPEC
            })
    }

    fn cached_vol_steps_120(&self, path: &str) -> Option<bool> {
        lock_unpoison(&self.vol_steps_120)
            .get(&path.to_ascii_lowercase())
            .copied()
    }

    #[cfg(windows)]
    fn query_matching(
        &self,
        ch: &crate::drivers::win_hid::HidChannel,
        cfg: QueryConfig,
        cmd: u8,
        payload: &[u8],
        expected_sub: Option<u8>,
    ) -> Result<Vec<u8>, String> {
        if cfg.pacing_ms > 0 {
            thread::sleep(Duration::from_millis(cfg.pacing_ms));
        }
        let pkt = build_fiio_packet_with_seq(false, self.next_seq(), cmd, payload);
        ch.send_output_payload(cfg.report_id, &pkt, 600)?;

        let deadline = Instant::now() + Duration::from_millis(cfg.timeout_ms);
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .max(1) as u32;
            let Some(rx) = ch.read_input_until(rem)? else {
                continue;
            };
            // Win32 input report starts with report_id at rx[0], protocol header at rx[1..]
            let body = if rx.first() == Some(&cfg.report_id) {
                &rx[1..]
            } else {
                &rx[..]
            };
            let sub_ok = expected_sub.is_none_or(|sub| body.get(6) == Some(&sub));
            if body.len() >= 8 && body[0] == GET_H1 && body[1] == GET_H2 && body[4] == cmd && sub_ok
            {
                return Ok(body.to_vec());
            }
        }
        Err(format!("Timeout waiting for FiiO CMD 0x{cmd:02X}"))
    }

    #[cfg(windows)]
    fn query_with_retry(
        &self,
        ch: &crate::drivers::win_hid::HidChannel,
        cfg: QueryConfig,
        cmd: u8,
        payload: &[u8],
        expected_sub: Option<u8>,
        retries: usize,
    ) -> Result<Vec<u8>, String> {
        let mut last_err = String::new();
        for attempt in 0..=retries {
            if attempt > 0 {
                thread::sleep(Duration::from_millis(50));
            }
            match self.query_matching(ch, cfg, cmd, payload, expected_sub) {
                Ok(body) => return Ok(body),
                Err(err) => last_err = err,
            }
        }
        Err(last_err)
    }

    #[cfg(windows)]
    fn query(
        &self,
        ch: &crate::drivers::win_hid::HidChannel,
        report_id: u8,
        cmd: u8,
        payload: &[u8],
        timeout_ms: u64,
    ) -> Result<Vec<u8>, String> {
        self.query_matching(
            ch,
            QueryConfig {
                report_id,
                timeout_ms,
                pacing_ms: 0,
            },
            cmd,
            payload,
            None,
        )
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
        // Legacy non-PEQ XMOS 16B HID dongles (KA13 / KA11 / Q11) are handled by FiioXmosLegacyDriver
        if crate::drivers::fiio_legacy::is_fiio_xmos_legacy_hid(hid) {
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
                || p_up.contains("FW3")
                || p_up.contains("DM15");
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

        let profile = spec.hw_profile;
        let vol_max = i32::from(spec.max_hw_volume(None));
        let balance_max = profile.balance_max();

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some(format!("FiiO HID ({}B)", spec.max_bands)),
            peq_bands: spec.max_bands,
            peq_gain_min: spec.gain_min,
            peq_gain_max: spec.gain_max,
            peq_q_max: Some(spec.q_max),
            shelf_q_is_slope: spec.shelf_q_comp,
            peq_uses_soft_eq: false,
            filter_types,
            supports_ram_preview: true,
            has_peq_toggle: true,
            has_global_gain: spec.has_global_gain,
            has_gain_mode: profile.has_gain_mode(),
            has_dac_filter: profile.has_standard_5filter(),
            dac_filters: if profile.has_standard_5filter() {
                vec![
                    DacFilter::FastLL,
                    DacFilter::FastPC,
                    DacFilter::SlowLL,
                    DacFilter::SlowPC,
                    DacFilter::NonOS,
                ]
            } else {
                Vec::new()
            },
            has_dac_work_mode: profile.has_dac_work_mode(),
            has_dac_balance: balance_max.is_some(),
            balance_max,
            has_led_switch: profile.has_led_switch(),
            has_dre_switch: profile.has_dre_switch(),
            peq_slots: spec
                .user_slots
                .iter()
                .enumerate()
                .map(|(i, &slot)| {
                    ExtraControlOption::i18n_num(
                        i32::from(slot),
                        "peqSlotUser",
                        (i + 1) as u32,
                        "User",
                    )
                })
                .collect(),
            extra_controls: profile.build_extra_controls(vol_max),
            ..Default::default()
        })
    }

    fn refresh_capabilities(&self, path: &str, caps: &mut DriverCapabilities) {
        let Some(steps_120) = self.cached_vol_steps_120(path) else {
            return;
        };
        let new_max = if steps_120 { 120 } else { 60 };
        for ctrl in &mut caps.extra_controls {
            if matches!(ctrl.key.as_str(), "hw_volume" | "fiio_vol_limit") {
                if let ExtraControlKind::Slider { min, max, .. } = &mut ctrl.kind {
                    *max = new_max;
                    if *min > *max {
                        *min = 0;
                    }
                }
            }
        }
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let spec = self.spec_for(path);
        let profile = spec.hw_profile;
        let is_ka17 = profile == FiioHwProfile::Ka17;
        // Official fiiocontrol.fiio.com paces KA17 queries explicitly (`Z3e[200]`) because
        // KA17's MCU drops back-to-back zero-delay bursts; keep a light 15 ms gap + retry.
        let pacing_ms: u64 = if is_ka17 { 15 } else { 0 };
        let core_cfg = QueryConfig {
            report_id: spec.report_id,
            timeout_ms: if is_ka17 { 900 } else { 600 },
            pacing_ms,
        };
        let aux_cfg = QueryConfig {
            report_id: spec.report_id,
            timeout_ms: if is_ka17 { 400 } else { 250 },
            pacing_ms,
        };
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;

        // KA17 reports firmware via USB `bcdDevice` and does not answer CMD_FW_VERSION (0x0B);
        // skipping 0x0B avoids a guaranteed 300 ms timeout + CancelIo at the start of every probe.
        let firmware_version = if is_ka17 {
            format_bcd_version(spec.bcd_version)
        } else {
            self.query(&ch, spec.report_id, CMD_FW_VERSION, &[], 300)
                .ok()
                .and_then(|b| parse_fiio_fw_version(&b))
                .or_else(|| format_bcd_version(spec.bcd_version))
        };

        let preset_id = self
            .query_with_retry(&ch, core_cfg, CMD_PRESET_SWITCH, &[], None, 1)
            .and_then(|b| {
                b.get(6)
                    .copied()
                    .ok_or_else(|| "FiiO preset reply was truncated".to_string())
            })
            .map_err(|error| {
                format!("FiiO preset readback failed ({error}); refusing to guess the active slot")
            })?;
        let peq_enabled = preset_id != spec.disabled_slot;
        let on_user_slot = peq_enabled && spec.user_slots.contains(&preset_id);
        let peq_slot = if peq_enabled {
            preset_id
        } else {
            spec.writable_slot
        };

        let global_gain_db = if spec.has_global_gain {
            match self.query_with_retry(&ch, core_cfg, CMD_GLOBAL_GAIN, &[], None, 1) {
                Ok(response) if response.len() >= 8 => decode_fiio_gain(response[6], response[7]),
                Ok(_) if !on_user_slot => 0.0,
                Ok(_) => return Err("FiiO preamp readback was truncated".to_string()),
                // When PEQ is off (BYPASS) or on a read-only factory preset, keep hardware
                // controls and the PEQ toggle accessible instead of discarding the whole state.
                Err(_) if !on_user_slot => 0.0,
                Err(error) => return Err(format!("FiiO preamp readback failed: {error}")),
            }
        } else {
            0.0
        };

        let mut extra_values = BTreeMap::new();

        let gain_mode = if profile.has_gain_mode() {
            self.query_matching(&ch, aux_cfg, CMD_GAIN_MODE, &[], None)
                .ok()
                .and_then(|b| b.get(6).copied())
                .map(decode_fiio_gain_mode)
        } else {
            None
        };

        let dac_filter = if profile.has_standard_5filter() {
            self.query_matching(&ch, aux_cfg, CMD_DAC_FILTER, &[], None)
                .ok()
                .and_then(|b| b.get(6).copied())
                .and_then(decode_fiio_filter)
        } else {
            if profile.has_ess_filter_extra() {
                if let Some(raw) = self
                    .query_matching(&ch, aux_cfg, CMD_DAC_FILTER, &[], None)
                    .ok()
                    .and_then(|b| b.get(6).copied())
                {
                    extra_values.insert("fiio_es_filter".to_string(), i32::from(raw));
                }
            }
            None
        };

        let dac_work_mode = if profile.has_dac_work_mode() {
            self.query_matching(&ch, aux_cfg, CMD_DAC_WORK_MODE, &[], None)
                .ok()
                .and_then(|b| b.get(6).copied())
                .map(decode_fiio_dac_work_mode)
        } else {
            None
        };

        let dac_balance = if let Some(bal_max) = profile.balance_max() {
            self.query_matching(&ch, aux_cfg, CMD_VOL_BALANCE, &[], None)
                .ok()
                .filter(|b| b.len() >= 8)
                .map(|b| decode_fiio_balance_clamped(b[6], b[7], bal_max))
        } else {
            None
        };

        let led_enabled = if profile.has_led_switch() {
            self.query_matching(&ch, aux_cfg, CMD_LED_LIGHT, &[], None)
                .ok()
                .and_then(|b| b.get(6).copied())
                .map(|v| v != 0)
        } else {
            None
        };

        let dre_enabled = if profile.has_dre_switch() {
            self.query_matching(&ch, aux_cfg, CMD_DRE, &[], None)
                .ok()
                .and_then(|b| b.get(6).copied())
                .map(|v| v != 0)
        } else {
            None
        };

        let mut steps_120 = None;
        if profile.has_vol_steps() {
            if let Some(v) = self
                .query_matching(&ch, aux_cfg, CMD_VOL_STEPS, &[], None)
                .ok()
                .and_then(|b| b.get(6).copied())
            {
                let is_120 = v != 0;
                steps_120 = Some(is_120);
                extra_values.insert("fiio_vol_steps".to_string(), i32::from(is_120));
                lock_unpoison(&self.vol_steps_120).insert(path.to_ascii_lowercase(), is_120);
            }
        }

        let max_vol = spec.max_hw_volume(steps_120);
        if profile.has_hw_volume() {
            if let Some(vol) = self
                .query_matching(&ch, aux_cfg, CMD_VOL_OUTPUT, &[], None)
                .ok()
                .and_then(|b| b.get(6).copied())
                .filter(|&v| v <= max_vol)
            {
                extra_values.insert("hw_volume".to_string(), i32::from(vol));
            }
        }
        if profile.has_vol_limit() {
            if let Some(lim) = self
                .query_matching(&ch, aux_cfg, CMD_VOL_LIMIT, &[], None)
                .ok()
                .and_then(|b| b.get(6).copied())
                .filter(|&v| v <= max_vol)
            {
                extra_values.insert("fiio_vol_limit".to_string(), i32::from(lim));
            }
        }

        let read_byte = |cmd: u8| -> Option<i32> {
            self.query_matching(&ch, aux_cfg, cmd, &[], None)
                .ok()
                .and_then(|b| b.get(6).copied())
                .map(i32::from)
        };
        if profile.has_coaxial() {
            if let Some(v) = read_byte(CMD_COAXIAL_SPDIF) {
                extra_values.insert("fiio_coaxial".to_string(), i32::from(v != 0));
            }
        }
        if profile.has_uac_mode() {
            if let Some(v) = read_byte(CMD_UAC_VERSION) {
                extra_values.insert("fiio_uac_mode".to_string(), i32::from(v != 0));
            }
        }
        if profile.has_hid_mode() {
            if let Some(v) = read_byte(CMD_HID_MODE) {
                extra_values.insert("fiio_hid_mode".to_string(), v);
            }
        }
        if profile.has_screen_controls() {
            if let Some(v) = read_byte(CMD_BRIGHTNESS) {
                extra_values.insert("fiio_brightness".to_string(), v);
            }
            if let Some(v) = read_byte(CMD_SCREEN_OFF) {
                extra_values.insert("fiio_screen_off".to_string(), v);
            }
            if let Some(v) = read_byte(CMD_SCREEN_ROTATE) {
                extra_values.insert("fiio_screen_rotation".to_string(), i32::from(v != 0));
            }
            if let Some(v) = read_byte(CMD_LANGUAGE) {
                extra_values.insert("fiio_language".to_string(), i32::from(v != 0));
            }
        }
        if profile.has_theme() {
            if let Some(v) = read_byte(CMD_SCREEN_THEME) {
                extra_values.insert("fiio_theme".to_string(), v);
            }
        }
        if profile.has_mic_detect() {
            if let Some(v) = read_byte(CMD_MIC_DETECT) {
                extra_values.insert("fiio_mic_detect".to_string(), i32::from(v != 0));
            }
        }
        if profile.has_audio_mode() {
            if let Some(v) = read_byte(CMD_AUDIO_MODE) {
                extra_values.insert("fiio_audio_mode".to_string(), i32::from(v != 0));
            }
        }

        let count = self
            .query_with_retry(&ch, core_cfg, CMD_FILTER_COUNT, &[], None, 1)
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
            match self.query_with_retry(&ch, core_cfg, CMD_FILTER_PARAMS, &[i], Some(i), 1) {
                Ok(body) if body.len() >= 14 => {
                    bands.push(parse_fiio_band_with_spec(i, &body, &spec, fallback));
                }
                _ => {
                    bands_complete = false;
                    bands.push(default_peq_band(i, fallback));
                }
            }
        }
        if !bands_complete && on_user_slot {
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
            gain_mode,
            dac_filter,
            dac_work_mode,
            dac_balance,
            led_enabled,
            dre_enabled,
            extra_values,
            ..Default::default()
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
                    &build_fiio_packet_with_seq(true, self.next_seq(), CMD_GLOBAL_GAIN, &[g_hi, g_lo]),
                    600,
                )?;
            }

            let count = bands.len().min(spec.max_bands as usize) as u8;
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet_with_seq(true, self.next_seq(), CMD_FILTER_COUNT, &[count]),
                600,
            )?;
            thread::sleep(Duration::from_millis(60));

            let band_delay_ms = if spec.hw_profile == FiioHwProfile::Ka17 {
                20
            } else {
                12
            };
            for (idx, band) in bands.iter().take(count as usize).enumerate() {
                let pkt = build_fiio_band_packet_with_spec_seq(
                    idx as u8,
                    band,
                    &spec,
                    self.next_seq(),
                );
                ch.send_output_payload(spec.report_id, &pkt, 600)?;
                thread::sleep(Duration::from_millis(band_delay_ms));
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
            let target_slot = spec.resolve_user_slot(slot);
            thread::sleep(Duration::from_millis(60));
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet_with_seq(true, self.next_seq(), spec.save_cmd, &[target_slot]),
                600,
            )?;
            let active_slot = if enabled {
                target_slot
            } else {
                spec.disabled_slot
            };
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet_with_seq(
                    true,
                    self.next_seq(),
                    CMD_PRESET_SWITCH,
                    &[active_slot],
                ),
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
                spec.resolve_user_slot(slot)
            } else {
                spec.disabled_slot
            };
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet_with_seq(true, self.next_seq(), CMD_PRESET_SWITCH, &[target]),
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
            let target = spec.resolve_user_slot(slot);
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet_with_seq(true, self.next_seq(), CMD_PRESET_SWITCH, &[target]),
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

    fn set_gain_mode(&self, path: &str, mode: GainMode) -> Result<(), String> {
        #[cfg(windows)]
        {
            let spec = self.spec_for(path);
            if !spec.hw_profile.has_gain_mode() {
                return Err("Gain mode is not supported by this FiiO device".to_string());
            }
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet_with_seq(
                    true,
                    self.next_seq(),
                    CMD_GAIN_MODE,
                    &[encode_fiio_gain_mode(mode)],
                ),
                600,
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, mode);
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
                &build_fiio_packet_with_seq(
                    true,
                    self.next_seq(),
                    CMD_DAC_FILTER,
                    &[encode_fiio_filter(filter)],
                ),
                600,
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, filter);
            Err("FiiO HID requires Windows".to_string())
        }
    }

    fn set_dac_work_mode(&self, path: &str, mode: DacWorkMode) -> Result<(), String> {
        #[cfg(windows)]
        {
            let spec = self.spec_for(path);
            if !spec.hw_profile.has_dac_work_mode() {
                return Err("DAC work mode is not supported by this FiiO device".to_string());
            }
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet_with_seq(
                    true,
                    self.next_seq(),
                    CMD_DAC_WORK_MODE,
                    &[encode_fiio_dac_work_mode(mode)],
                ),
                600,
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, mode);
            Err("FiiO HID requires Windows".to_string())
        }
    }

    fn set_dac_balance(&self, path: &str, balance: i8) -> Result<(), String> {
        #[cfg(windows)]
        {
            let spec = self.spec_for(path);
            let bal_max = spec.hw_profile.balance_max().unwrap_or(FIIO_BALANCE_MAX);
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let [b0, b1] = encode_fiio_balance_clamped(balance, bal_max);
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet_with_seq(true, self.next_seq(), CMD_VOL_BALANCE, &[b0, b1]),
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
                &build_fiio_packet_with_seq(
                    true,
                    self.next_seq(),
                    CMD_LED_LIGHT,
                    &[u8::from(enabled)],
                ),
                600,
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, enabled);
            Err("FiiO HID requires Windows".to_string())
        }
    }

    fn set_dre_enabled(&self, path: &str, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let spec = self.spec_for(path);
            if !spec.hw_profile.has_dre_switch() {
                return Err("DRE is not supported by this FiiO device".to_string());
            }
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet_with_seq(true, self.next_seq(), CMD_DRE, &[u8::from(enabled)]),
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
        #[cfg(windows)]
        {
            let spec = self.spec_for(path);
            let max_vol = i32::from(spec.max_hw_volume(self.cached_vol_steps_120(path)));
            let (cmd, byte) = match key {
                "hw_volume" => (CMD_VOL_OUTPUT, value.clamp(0, max_vol) as u8),
                "fiio_vol_limit" => (CMD_VOL_LIMIT, value.clamp(0, max_vol) as u8),
                "fiio_vol_steps" => {
                    let is_120 = value != 0;
                    lock_unpoison(&self.vol_steps_120).insert(path.to_ascii_lowercase(), is_120);
                    (CMD_VOL_STEPS, u8::from(is_120))
                }
                "fiio_es_filter" => (CMD_DAC_FILTER, value.clamp(0, 15) as u8),
                "fiio_coaxial" => (CMD_COAXIAL_SPDIF, u8::from(value != 0)),
                "fiio_uac_mode" => (CMD_UAC_VERSION, u8::from(value != 0)),
                "fiio_hid_mode" => (CMD_HID_MODE, value.clamp(0, 2) as u8),
                "fiio_brightness" => (CMD_BRIGHTNESS, value.clamp(0, 10) as u8),
                "fiio_screen_off" => (CMD_SCREEN_OFF, value.clamp(0, 60) as u8),
                "fiio_screen_rotation" => (CMD_SCREEN_ROTATE, u8::from(value != 0)),
                "fiio_language" => (CMD_LANGUAGE, u8::from(value != 0)),
                "fiio_theme" => (CMD_SCREEN_THEME, value.clamp(0, 5) as u8),
                "fiio_mic_detect" => (CMD_MIC_DETECT, u8::from(value != 0)),
                "fiio_audio_mode" => (CMD_AUDIO_MODE, u8::from(value != 0)),
                _ => return Err(format!("Unsupported FiiO extra control: {key}")),
            };
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            ch.send_output_payload(
                spec.report_id,
                &build_fiio_packet_with_seq(true, self.next_seq(), cmd, &[byte]),
                600,
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, key, value);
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

pub fn build_fiio_packet_with_seq(is_set: bool, seq: u16, cmd: u8, payload: &[u8]) -> Vec<u8> {
    let [seq_hi, seq_lo] = seq.to_be_bytes();
    let mut pkt = Vec::with_capacity(payload.len() + 8);
    if is_set {
        pkt.extend_from_slice(&[SET_H1, SET_H2, seq_hi, seq_lo, cmd, payload.len() as u8]);
    } else {
        pkt.extend_from_slice(&[GET_H1, GET_H2, seq_hi, seq_lo, cmd, payload.len() as u8]);
    }
    pkt.extend_from_slice(payload);
    let crc = fiio_crc8(&pkt);
    pkt.extend_from_slice(&[crc, END_BYTE]);
    pkt
}

pub fn build_fiio_packet(is_set: bool, cmd: u8, payload: &[u8]) -> Vec<u8> {
    build_fiio_packet_with_seq(is_set, 0, cmd, payload)
}

/// FiiO `CMD_GAIN_MODE (0x04)` encoding verified from `FiiOControl_V5.0.0.apk`
/// (`sc_config_default.db` for KA17, QX13, QX11, SNOWSKY MELODY): `0 = High`, `1 = Low`.
pub fn encode_fiio_gain_mode(mode: GainMode) -> u8 {
    match mode {
        GainMode::High => 0,
        GainMode::Low | GainMode::Medium => 1,
    }
}

pub fn decode_fiio_gain_mode(raw: u8) -> GainMode {
    if raw == 0 {
        GainMode::High
    } else {
        GainMode::Low
    }
}

/// FiiO `CMD_DAC_WORK_MODE (0x05)` encoding verified from `FiiOControl_V5.0.0.apk`
/// (`sc_config_default.db` for KA15, SNOWSKY MELODY): `0 = Class AB`, `1 = Class H`.
pub fn encode_fiio_dac_work_mode(mode: DacWorkMode) -> u8 {
    match mode {
        DacWorkMode::ClassAB => 0,
        DacWorkMode::ClassH => 1,
    }
}

pub fn decode_fiio_dac_work_mode(raw: u8) -> DacWorkMode {
    if raw == 1 {
        DacWorkMode::ClassH
    } else {
        DacWorkMode::ClassAB
    }
}

/// Decodes USB `bcdDevice` (e.g. `0x0225` -> `"V2.25"`) as firmware fallback for models
/// such as KA17 that report their firmware revision in the USB device descriptor.
pub fn format_bcd_version(bcd: u16) -> Option<String> {
    if bcd == 0 {
        return None;
    }
    let maj_hi = (bcd >> 12) & 0xF;
    let maj_lo = (bcd >> 8) & 0xF;
    let min_hi = (bcd >> 4) & 0xF;
    let min_lo = bcd & 0xF;
    if maj_hi <= 9 && maj_lo <= 9 && min_hi <= 9 && min_lo <= 9 {
        let major = maj_hi * 10 + maj_lo;
        let minor = min_hi * 10 + min_lo;
        Some(format!("V{major}.{minor:02}"))
    } else {
        None
    }
}

/// `pQ` enum from `fiiocontrol.fiio.com` & CS43198 `0x03` filter map:
/// `0=FastLL, 1=FastPC, 2=SlowLL, 3=SlowPC, 4=NonOS`.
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

pub fn encode_fiio_balance_clamped(balance: i8, max_steps: i8) -> [u8; 2] {
    let clamped = balance.clamp(-max_steps, max_steps);
    if clamped > 0 {
        [0, clamped as u8]
    } else if clamped < 0 {
        [clamped.unsigned_abs(), 0]
    } else {
        [0, 0]
    }
}

pub fn decode_fiio_balance_clamped(byte0: u8, byte1: u8, max_steps: i8) -> i8 {
    if byte0 == 0 && byte1 > 0 {
        (byte1.min(max_steps as u8)) as i8
    } else if byte0 > 0 && byte1 == 0 {
        -((byte0.min(max_steps as u8)) as i8)
    } else {
        0
    }
}

pub fn encode_fiio_balance(balance: i8) -> [u8; 2] {
    encode_fiio_balance_clamped(balance, FIIO_BALANCE_MAX)
}

pub fn decode_fiio_balance(left: u8, right: u8) -> i8 {
    decode_fiio_balance_clamped(left, right, FIIO_BALANCE_MAX)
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

fn build_fiio_band_packet_with_spec_seq(
    index: u8,
    band: &PeqBand,
    spec: &FiioModelSpec,
    seq: u16,
) -> Vec<u8> {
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
    build_fiio_packet_with_seq(
        true,
        seq,
        CMD_FILTER_PARAMS,
        &[index, g_hi, g_lo, f_hi, f_lo, q_hi, q_lo, ftype],
    )
}

#[cfg(test)]
fn build_fiio_band_packet_with_spec(index: u8, band: &PeqBand, spec: &FiioModelSpec) -> Vec<u8> {
    build_fiio_band_packet_with_spec_seq(index, band, spec, 0)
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
        hw_profile: FiioHwProfile::Generic,
        bcd_version: 0,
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
        hw_profile: FiioHwProfile::Generic,
        bcd_version: 0,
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
        let retro = match_fiio_spec(
            Some("SNOWSKY RETRO NANO"),
            &mock_fiio_hid("SNOWSKY RETRO NANO", &[7]),
        )
        .unwrap();
        assert_eq!(retro.disabled_slot, 11);
        assert_eq!(retro.user_slots, SLOTS_160_162);

        // BTR17 uses 0x21 save_cmd; BTR19 / BTR25 / MAGE conservatively use official default 0x19
        let btr17 =
            match_fiio_spec(Some("FIIO BTR17"), &mock_fiio_hid("FIIO BTR17", &[7])).unwrap();
        assert_eq!(btr17.save_cmd, CMD_SAVE_V2);
        for name in ["FIIO BTR19", "FIIO BTR25", "SNOWSKY MAGE"] {
            let s = match_fiio_spec(Some(name), &mock_fiio_hid(name, &[7])).unwrap();
            assert_eq!(s.save_cmd, CMD_SAVE_V1, "{name} should use CMD_SAVE_V1");
        }

        // SNOWSKY MAGE must fall back unsupported HSQ to PK (0) on write
        let mage_spec =
            match_fiio_spec(Some("SNOWSKY MAGE"), &mock_fiio_hid("SNOWSKY MAGE", &[7])).unwrap();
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

        // DM15 / DM15 R2R matches by product name or official INF PIDs (2972:0153/0154/0163/0164)
        for pid in [0x0153u16, 0x0154, 0x0163, 0x0164] {
            let mut h = mock_fiio_hid("DM15 R2R", &[7]);
            h.pid = pid;
            let spec = match_fiio_spec(None, &h).expect("DM15 PID should match");
            assert_eq!(spec.max_bands, 10);
            assert_eq!(spec.user_slots, SLOTS_160_169);
            assert_eq!(spec.disabled_slot, 240);
        }
        let mut dm15_csr = mock_fiio_hid("DM15 R2R", &[7]);
        dm15_csr.vid = 0x0A12;
        dm15_csr.manufacturer = None;
        let dm15_caps = FiioDriver::new()
            .probe(&dm15_csr)
            .expect("DM15 on 0x0A12 should match");
        assert_eq!(dm15_caps.peq_bands, 10);
    }

    #[test]
    fn ka17_and_apk_v5_hardware_profiles_match_official_db_and_real_vectors() {
        // Real KA17 V2.25 wire vectors verified in kosshii01/ka17-hid-balance
        assert_eq!(
            build_fiio_packet_with_seq(false, 0, CMD_FILTER_COUNT, &[]),
            [0xBB, 0x0B, 0x00, 0x00, 0x18, 0x00, 0x15, 0xEE]
        );
        assert_eq!(
            build_fiio_packet_with_seq(false, 2, CMD_VOL_BALANCE, &[]),
            [0xBB, 0x0B, 0x00, 0x02, 0x07, 0x00, 0xAE, 0xEE]
        );
        assert_eq!(
            build_fiio_packet_with_seq(true, 8, CMD_VOL_BALANCE, &[0x00, 0x00]),
            [0xAA, 0x0A, 0x00, 0x08, 0x07, 0x02, 0x00, 0x00, 0xEA, 0xEE]
        );
        assert_eq!(format_bcd_version(0x0225).as_deref(), Some("V2.25"));
        assert_eq!(format_bcd_version(0x0000), None);

        // Gain (0x04) inverted polarity: 0 = High, 1 = Low
        assert_eq!(encode_fiio_gain_mode(GainMode::High), 0);
        assert_eq!(encode_fiio_gain_mode(GainMode::Low), 1);
        assert_eq!(decode_fiio_gain_mode(0), GainMode::High);
        assert_eq!(decode_fiio_gain_mode(1), GainMode::Low);

        // DAC work mode (0x05): 0 = Class AB, 1 = Class H
        assert_eq!(encode_fiio_dac_work_mode(DacWorkMode::ClassAB), 0);
        assert_eq!(encode_fiio_dac_work_mode(DacWorkMode::ClassH), 1);
        assert_eq!(decode_fiio_dac_work_mode(0), DacWorkMode::ClassAB);
        assert_eq!(decode_fiio_dac_work_mode(1), DacWorkMode::ClassH);

        // KA17 balance clamps to ±6; negative = favor Left (byte0 = right attenuation)
        assert_eq!(encode_fiio_balance_clamped(-10, KA17_BALANCE_MAX), [6, 0]);
        assert_eq!(encode_fiio_balance_clamped(10, KA17_BALANCE_MAX), [0, 6]);
        assert_eq!(decode_fiio_balance_clamped(0, 6, KA17_BALANCE_MAX), 6);
        assert_eq!(decode_fiio_balance_clamped(6, 0, KA17_BALANCE_MAX), -6);

        // KA17 (0x2972:0x0093, usage_page=0x0001, usage=0x0000, output_report_len=33) must probe!
        let mut ka17_hid = mock_fiio_hid("FIIO KA17", &[1]);
        ka17_hid.pid = FIIO_KA17_PID;
        ka17_hid.version = 0x0225;
        ka17_hid.usage_page = 0x0001;
        ka17_hid.usage = 0x0000;
        ka17_hid.input_report_len = 33;
        ka17_hid.output_report_len = 33;
        assert!(!crate::drivers::is_standard_input_hid(&ka17_hid));

        // Half-duplex (output-only) KA17 collection must be rejected so we never bind a write-only pipe.
        let mut ka17_out_only = ka17_hid.clone();
        ka17_out_only.input_report_ids.clear();
        assert!(
            FiioDriver::new().probe(&ka17_out_only).is_none(),
            "output-only HID collection without input report ID 1 must not match"
        );

        let drv = FiioDriver::new();
        let mut caps = drv.probe(&ka17_hid).expect("KA17 must probe on 0x0001/0x0000");
        assert!(caps.has_gain_mode);
        assert!(!caps.has_dac_filter); // Uses 8-mode ESS filter extra control instead of 5-mode
        assert!(!caps.has_led_switch);
        assert_eq!(caps.balance_max, Some(6));
        let keys: Vec<&str> = caps.extra_controls.iter().map(|c| c.key.as_str()).collect();
        for expected in [
            "hw_volume",
            "fiio_vol_limit",
            "fiio_vol_steps",
            "fiio_es_filter",
            "fiio_hid_mode",
            "fiio_brightness",
            "fiio_screen_off",
            "fiio_screen_rotation",
            "fiio_language",
        ] {
            assert!(keys.contains(&expected), "KA17 missing extra control {expected}");
        }

        // Dynamic 60 <-> 120 volume max via refresh_capabilities
        lock_unpoison(&drv.vol_steps_120).insert(ka17_hid.path.to_ascii_lowercase(), true);
        drv.refresh_capabilities(&ka17_hid.path, &mut caps);
        let vol_ctrl = caps.extra_controls.iter().find(|c| c.key == "hw_volume").unwrap();
        assert!(matches!(
            vol_ctrl.kind,
            ExtraControlKind::Slider { max: 120, .. }
        ));

        // KA15 exposes 5-mode filter, Class AB/H, DRE, coaxial, UAC, screen controls (no gain/LED)
        let ka15_caps = drv.probe(&mock_fiio_hid("FIIO KA15", &[7])).unwrap();
        assert!(ka15_caps.has_dac_filter);
        assert!(ka15_caps.has_dac_work_mode);
        assert!(ka15_caps.has_dre_switch);
        assert!(!ka15_caps.has_gain_mode);
        assert!(!ka15_caps.has_led_switch);
        assert!(ka15_caps.extra_controls.iter().any(|c| c.key == "fiio_coaxial"));
        assert!(ka15_caps.extra_controls.iter().any(|c| c.key == "fiio_uac_mode"));

        // QX13 exposes 7-mode ESS filter, Gain, Theme, Coaxial, UAC, HID Mode
        let qx13_caps = drv.probe(&mock_fiio_hid("FIIO QX13", &[7])).unwrap();
        assert!(qx13_caps.has_gain_mode);
        assert!(!qx13_caps.has_dac_filter);
        assert!(qx13_caps.extra_controls.iter().any(|c| c.key == "fiio_es_filter"));
        assert!(qx13_caps.extra_controls.iter().any(|c| c.key == "fiio_theme"));
    }
}
