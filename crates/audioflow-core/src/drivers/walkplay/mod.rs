mod protocol;
mod stash;
#[cfg(test)]
mod tests;

pub use protocol::*;
use stash::*;

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::drivers::{compute_biquad_q30, encode_biquad_q30_le, DacDriver, HidDeviceInfo};
use crate::model::{
    default_peq_band, DacFilter, DacWorkMode, DriverCapabilities, ExtraControlSpec, FilterType,
    GainMode, HardwareControlsPatch, HardwareState, PeqBand, DEFAULT_BAND_FREQS,
};
use crate::state::lock_unpoison;
use crate::storage;

/// All 19 known WalkPlay USB Vendor IDs from community devicePEQ registry
/// (covers EPZ, Tanchjim Space Pro/Stargate II/OLA II, CrinEar Protocol Max, NiceHCK Octave,
/// Truthear KEYX, ddHiFi Memory, Moondrop DAWN PRO 2, JCally JM98MAX, Hi-Max, TTGK OEMs, etc.)
const WALKPLAY_VIDS: &[u16] = &[
    0x0104, 0x011B, 0x011D, 0x0661, 0x0663, 0x0666, 0x0762, 0x0909, 0x0D8C, 0x2FC6, 0x3302, 0x34BE,
    0x35D8, 0x36A7, 0x373B, 0x60C1, 0x60E1, 0xB445, 0xB44D,
];
const REPORT_ID: u8 = 0x4B;
const READ: u8 = 0x80;
const WRITE: u8 = 0x01;
const END: u8 = 0x00;

const CMD_FLASH_EQ: u8 = 0x01;
const CMD_MIC_GAIN: u8 = 0x02;
const CMD_GLOBAL_GAIN: u8 = 0x03;
const CMD_ERASE_FLASH: u8 = 0x05;
const CMD_PEQ_VALUES: u8 = 0x09;
const CMD_TEMP_WRITE: u8 = 0x0A;
const CMD_VERSION: u8 = 0x0C;
const CMD_DAC_FILTER: u8 = 0x11;
const CMD_DAC_BALANCE: u8 = 0x16;
const CMD_LED_SWITCH: u8 = 0x18;
const CMD_GAIN_MODE: u8 = 0x19;
const CMD_MIC_DENOISE: u8 = 0x1B;
const CMD_DAC_WORK_MODE: u8 = 0x1D;
const CMD_RESTORE_FACTORY: u8 = 0x17;
const CMD_DEVICE_VOLUME: u8 = 0x24;
const CMD_DRE: u8 = 0x32;
/// Tanchjim SPACE (`Space2Command.READ_DAC_VOLUME` / `volumeAdjustmentCommand`)
/// uses command 0x85 with a 0..100 level instead of generic WalkPlay 0x24/0..60.
const CMD_SPACE_VOLUME: u8 = 0x85;

/// Codec reconfiguration settle time after DAC_FILTER / GAIN_MODE / DAC_WORK_MODE writes.
/// Prevents silent HID packet drops on CS43198 / SchemeNo16 hardware.
const DAC_SETTLE_MS: u64 = 700;

/// devicePEQ v0.22 SchemeNo11 compensation.
///
/// The pinned release has an internal conflict: `compensation.js` and its dedicated
/// SchemeNo11 regression test derive `cos(pi*f/49152)` from the measured roll-off
/// (0.87 at 8 kHz, 0.72 at 12 kHz, 0.52 at 16 kHz), while `usbDeviceConfig.js`
/// contains `designFs: 96000`. The measured values and tests are used here until
/// real SchemeNo11 hardware validation settles the conflict.
const SCHEME11_FREQ_FACTOR: f64 = 0.9775;
const SCHEME11_Q_DESIGN_FS: f64 = 49_152.0;
const SCHEME11_WIRE_Q_MAX: f64 = 10.0;
const DEFAULT_Q_MAX: f64 = 16.0;
const TANCHJIM_TTGK_Q_MAX: f64 = 5.0;
const TTGK_ADC_GAIN_MIN: i32 = -15;
const TTGK_ADC_GAIN_MAX: i32 = 15;

const SCHEME10_PIDS: &[u16] = &[0x0104, 0x0881, 0x0888];
const SCHEME11_PIDS: &[u16] = &[
    0x0004, 0x00C0, 0x0880, 0x1230, 0x1231, 0x1233, 0x1237, 0x123F, 0x1240, 0x1241, 0x1243, 0x1244,
    0x1245, 0x1248, 0x1249, 0x124A, 0x124B, 0x124C, 0x124D, 0x124E, 0x1251, 0x1261, 0x1262, 0x1264,
    0x1266, 0x1269, 0x126A, 0x126B, 0x126C, 0x126D, 0x126E, 0x126F, 0x1272, 0x1278, 0x127A, 0x127D,
    0x127E, 0x1281, 0x1282, 0x1283, 0x1284, 0x1285, 0x1286, 0x1287, 0x1288, 0x1289, 0x128A, 0x128B,
    0x128C, 0x128D, 0x128E, 0x128F, 0x1292, 0x1293, 0x1294, 0x1295, 0x1296, 0x1297, 0x1298, 0x1299,
    0x129A, 0x129B, 0x129C, 0x129D, 0x129F, 0x12B3, 0x12C0, 0x12C1, 0x12C3, 0x12C4, 0x12C5, 0x12C6,
    0x12C8, 0x12C9, 0x12CA, 0x12CB, 0x12CC, 0x12CD, 0x12CE, 0x12DB, 0x12E9, 0x132B, 0x13A3, 0x13A4,
    0x13A5, 0x13AB, 0x13C0, 0x13C1, 0x13D3, 0x13D4, 0x13D7, 0x13D9, 0x13DC, 0x3302, 0x43C1, 0x43C3,
    0x43D1, 0x43D5, 0x43DC, 0x43E7, 0x51C0, 0x60D2, 0x9121, 0x9123, 0x9124, 0x9125, 0x93C0, 0x93C1,
    0x93D1, 0x98C0, 0x98C1, 0x98C2, 0x98D1, 0x98D2, 0x98D5, 0xA862, 0xC204, 0xC207, 0xC208, 0xC209,
    0xC20A, 0xC20C, 0xC20E, 0xC20F, 0xC211, 0xC212, 0xC213, 0xC214, 0xC215, 0xC217, 0xC222, 0xC226,
    0xC22A, 0xC235, 0xC23C, 0xF806, 0xF807, 0xFF01,
];
const SCHEME13_PIDS: &[u16] = &[
    0x011B, 0x0123, 0x120C, 0x1320, 0x1321, 0x1326, 0x1327, 0x1328, 0x1329, 0x132A, 0x1330, 0x1332,
    0x1333, 0x1334, 0x13A9, 0x13AC, 0x13AE, 0x13AF, 0x13B0, 0x13B1, 0x13B2, 0x13B4, 0x13B6, 0x13B9,
    0x13BA, 0x13BB, 0x13BE, 0x13BF, 0x13DF, 0x23C0, 0x23C1, 0x60C0, 0x60C1, 0x60C3, 0x60C6, 0x60C7,
    0x60C9, 0x60CA, 0x60CB, 0x60D1, 0x60E1, 0xB301, 0xB302,
];
const SCHEME15_PIDS: &[u16] = &[
    0x012A, 0x35D8, 0x39C1, 0x4353, 0x4357, 0x4362, 0x4370, 0x43CB, 0x43D4, 0x43D6, 0x43D9, 0x43DF,
    0x43E2, 0x43E3, 0x43EA, 0x43EB, 0xF3D4,
];
/// Known SchemeNo16 PIDs (includes EPZ TP35 Pro 0x43E6, CrinEar Protocol Max 0x43CC, Tanchjim Space II/Pro/Pro AT, etc.)
const SCHEME16_PIDS: &[u16] = &[
    0x011D, 0x39E0, 0x4301, 0x4302, 0x4304, 0x4305, 0x4306, 0x4307, 0x430D, 0x430E, 0x430F, 0x4311,
    0x4312, 0x4313, 0x4316, 0x4318, 0x4319, 0x431D, 0x4321, 0x4322, 0x4323, 0x4324, 0x4325, 0x4326,
    0x4327, 0x4329, 0x432A, 0x432C, 0x432E, 0x4332, 0x4333, 0x4334, 0x4337, 0x433A, 0x433C, 0x433D,
    0x433F, 0x4342, 0x4343, 0x4344, 0x434A, 0x434B, 0x434C, 0x4351, 0x4352, 0x4355, 0x4358, 0x4359,
    0x435A, 0x435C, 0x435D, 0x435E, 0x4360, 0x4361, 0x4363, 0x4364, 0x4366, 0x4367, 0x4380, 0x4381,
    0x4382, 0x4383, 0x4386, 0x43B1, 0x43B6, 0x43B7, 0x43B8, 0x43BC, 0x43BE, 0x43BF, 0x43C0, 0x43C2,
    0x43C5, 0x43C6, 0x43C7, 0x43C8, 0x43C9, 0x43CA, 0x43CC, 0x43CD, 0x43CF, 0x43D7, 0x43D8, 0x43DA,
    0x43DB, 0x43DE, 0x43E1, 0x43E4, 0x43E6, 0x43E8, 0x43EC, 0x43EF, 0x9201, 0x98D4, 0xEE10, 0xEE20,
    0xF808,
];
const SCHEME17_PIDS: &[u16] = &[
    0x2010, 0x201D, 0x201E, 0x2030, 0x2036, 0x2038, 0x203A, 0x203E, 0x2040, 0x2043, 0x2044, 0x2048,
    0x2049, 0x20E1, 0x20E2, 0x20E3, 0x20E5, 0x20E7, 0x20E8, 0x20EA, 0x20EC, 0x20EE, 0x20EF, 0x20FF,
    0x2DC1,
];
const SCHEME18_PIDS: &[u16] = &[
    0x39A0, 0x39A2, 0x39A3, 0x39C2, 0x39C3, 0x39C4, 0x39C6, 0x39C7, 0x39C8, 0x39C9, 0x39CD, 0x39CE,
    0x39CF, 0x44D1, 0x44D2, 0x44D3, 0x44D6, 0x44D7, 0x44D9,
];
const SCHEME19_PIDS: &[u16] = &[
    0x231E, 0x231F, 0x2320, 0x2321, 0x2323, 0x2326, 0x232B, 0x232C, 0x2334, 0x23E2, 0x23EE,
];
const SCHEME20_PIDS: &[u16] = &[0x0883, 0x1323, 0x13B7];
const SCHEME21_PIDS: &[u16] = &[
    0x08F2, 0x13F2, 0x3DB0, 0x3DC1, 0x3DC4, 0x3DC5, 0x3DC6, 0x3DC7, 0x3DC8, 0x3DC9, 0x3DCA, 0x3DCC,
    0x3DCD,
];

/// Tanchjim SPACE family (10-band TTGK, `Space2Command` + `StarGate2Command`):
/// SPACE PRO AT (0x4307), SPACE PRO (0x4367), SPACE II (0x4381).
const TANCHJIM_SPACE_PIDS: &[u16] = &[0x4307, 0x4367, 0x4381];
const TANCHJIM_SPACE_PRO_PID: u16 = 0x4367;

/// All Tanchjim TTGK USB HID models on VID 0x3302 (`StarGate2Command`):
/// `4B 01 01 00 00` is `CMD_SAVE_REG` (not an EQ toggle); `DSP M` (0x129D) saves via `4B 01 0A 04 00 00 FF FF`.
const TANCHJIM_TTGK_PIDS: &[u16] = &[
    0x129D, 0x4307, 0x434A, 0x4367, 0x4381, 0x43D4, 0xC20C, 0xC222, 0xC226, 0xC22A, 0xC235, 0xC23C,
    0xF3D4,
];
const TANCHJIM_DSP_M_PID: u16 = 0x129D;

/// Dedicated scheme marker for iBasso Family A (DC04 Ultra / Macchiato / D18) which shares Report ID 0x4B
/// and readback layout with WalkPlay, but uses 10-band plaintext `[3]=31` PEQ writes + `[35]` PreAmp
/// plus section-based hardware registers (`0x20` filter/EQ[/DRE], `0x30` SPDIF/balance/[dac_gain]/gain, `0x50` UAC/ampMode/mic).
const IBASSO_SCHEME: u8 = 99;
const IBASSO_A_BALANCE_CENTER: i8 = 3;
const IBASSO_D18_BALANCE_CENTER: i8 = 10;

pub(crate) fn is_ibasso_d18_hid(vid: u16, pid: u16, product: Option<&str>) -> bool {
    if vid != 0x0661 {
        return false;
    }
    if matches!(pid, 0x0885 | 0x0886) {
        return true;
    }
    let prod_upper = product.unwrap_or("").trim().to_ascii_uppercase();
    prod_upper == "D18"
        || prod_upper.starts_with("D18 ")
        || prod_upper.contains("IBASSO D18")
        || prod_upper.contains("CROTALUS")
}

#[derive(Debug, Clone, Copy)]
struct IbassoACache {
    filter: u8,
    eq_index: u8,
    dre_status: u8,
    spdif_mode: u8,
    balance_raw: u8,
    dac_gain: u8,
    gain: u8,
    uac_version: u8,
    amp_mode: u8,
    mic_mode: u8,
    theme: u8,
    brightness: u8,
}

impl Default for IbassoACache {
    fn default() -> Self {
        Self {
            filter: 0,
            eq_index: 8,
            dre_status: 0,
            spdif_mode: 0,
            balance_raw: IBASSO_A_BALANCE_CENTER as u8,
            dac_gain: 0,
            gain: 0,
            uac_version: 0,
            amp_mode: 0,
            mic_mode: 0,
            theme: 0,
            brightness: 0,
        }
    }
}

pub(crate) fn classify_scheme(vid: u16, pid: u16, product: Option<&str>) -> (Option<u8>, u8, bool) {
    // §3.1 + iBassoUAC 2.3.3 APK: iBasso DC04U (0x0883/0x0884), Macchiato (0x0881/0x0882),
    // and D18 (0x0885/0x0886 or "D18"/"D18 HiFi"/"D18 7.1") share VID 0x0661 & Report 0x4B.
    if is_ibasso_d18_hid(vid, pid, product) || (vid == 0x0661 && matches!(pid, 0x0881..=0x0884)) {
        return (Some(IBASSO_SCHEME), 10, false);
    }
    let prod_upper = product.unwrap_or("").to_ascii_uppercase();
    if prod_upper.contains("SPACE PRO")
        || prod_upper.contains("SPACE II")
        || prod_upper.contains("PROTOCOL MAX")
    {
        return (Some(16), 10, true);
    }
    if prod_upper.contains("OCTAVE") {
        return (Some(18), 10, true);
    }
    if prod_upper.contains("STARGATE")
        || prod_upper.contains("DAWN PRO 2")
        || prod_upper.contains("KEYX")
        || prod_upper.contains("MD-QT-042")
    {
        return (Some(15), 8, false);
    }
    // Check SchemeNo16 before SchemeNo11 (0x4302 is shared; Scheme16 on 0x3302 takes priority)
    if (vid == 0x3302 || vid == 0x011D) && SCHEME16_PIDS.contains(&pid) {
        return (Some(16), 10, true);
    }
    if SCHEME18_PIDS.contains(&pid) {
        return (Some(18), 10, true);
    }
    if SCHEME13_PIDS.contains(&pid) {
        return (Some(13), 10, false);
    }
    if SCHEME20_PIDS.contains(&pid) {
        return (Some(20), 10, false);
    }
    if SCHEME15_PIDS.contains(&pid) {
        return (Some(15), 8, false);
    }
    if SCHEME11_PIDS.contains(&pid) {
        return (Some(11), 8, false);
    }
    if SCHEME19_PIDS.contains(&pid) {
        return (Some(19), 6, false);
    }
    if SCHEME17_PIDS.contains(&pid) {
        return (Some(17), 5, false);
    }
    if SCHEME21_PIDS.contains(&pid) {
        return (Some(21), 8, false);
    }
    if SCHEME10_PIDS.contains(&pid) {
        return (Some(10), 8, false);
    }
    (None, 8, false)
}

#[derive(Debug, Clone, Default)]
struct WalkPlayDeviceMeta {
    busy_until: Option<Instant>,
    is_ibasso: bool,
    is_ibasso_d18: bool,
    ibasso_cache: IbassoACache,
    scheme: Option<u8>,
    /// TANCHJIM SPACE family devices (`Space2Command`: SPACE II / SPACE PRO / SPACE PRO AT):
    /// `0x1D` DAC work mode uses `00 = Class AB, 01 = Class H` (opposite of generic WalkPlay)
    /// and `0x32` DRE switch uses reverse logic (`00 = ON, 01 = OFF`).
    is_space: bool,
    is_space_pro: bool,
    /// All TANCHJIM TTGK devices (`StarGate2Command`): `4B 01 01 00 00` is `CMD_SAVE_REG`, not
    /// an EQ toggle; EQ off writes flat 0 dB PK unity biquads instead.
    is_tanchjim_ttgk: bool,
    /// TANCHJIM DSP M (`3302:129D`): saves via `4B 01 0A 04 00 00 FF FF` (`DSP_M_CMD_SAVE_REG`).
    is_dsp_m: bool,
    is_tp35_pro: bool,
    /// Stable device stash key (`vid:pid[:serial]`) so stashed EQ curves survive app restarts
    /// and USB port changes.
    stash_key: Option<String>,
}

pub struct WalkPlayDriver {
    devices: Mutex<HashMap<String, WalkPlayDeviceMeta>>,
    /// Persistent EQ bypass stash: remembers each WalkPlay/TTGK device's active curve and mute state
    /// across restarts so turning EQ OFF writes true flat unity biquads to hardware while keeping the
    /// user's tuned curve preserved for turning EQ back ON later.
    bypass_stash: Mutex<HashMap<String, EqBypassStashEntry>>,
}

impl WalkPlayDriver {
    pub fn new() -> Self {
        Self {
            devices: Mutex::new(HashMap::new()),
            bypass_stash: Mutex::new(load_eq_bypass_stash()),
        }
    }

    fn meta_for(&self, path: &str) -> WalkPlayDeviceMeta {
        lock_unpoison(&self.devices)
            .get(&path.to_ascii_lowercase())
            .cloned()
            .unwrap_or_default()
    }

    fn stash_key_for(&self, path: &str) -> String {
        let lower = path.to_ascii_lowercase();
        lock_unpoison(&self.devices)
            .get(&lower)
            .and_then(|m| m.stash_key.clone())
            .unwrap_or(lower)
    }

    fn is_ibasso(&self, path: &str) -> bool {
        lock_unpoison(&self.devices)
            .get(&path.to_ascii_lowercase())
            .is_some_and(|m| m.is_ibasso)
    }

    fn is_ibasso_d18(&self, path: &str) -> bool {
        lock_unpoison(&self.devices)
            .get(&path.to_ascii_lowercase())
            .is_some_and(|m| m.is_ibasso_d18)
    }

    fn is_space(&self, path: &str) -> bool {
        lock_unpoison(&self.devices)
            .get(&path.to_ascii_lowercase())
            .is_some_and(|m| m.is_space)
    }

    fn is_tanchjim_ttgk(&self, path: &str) -> bool {
        lock_unpoison(&self.devices)
            .get(&path.to_ascii_lowercase())
            .is_some_and(|m| m.is_tanchjim_ttgk)
    }

    fn is_dsp_m(&self, path: &str) -> bool {
        lock_unpoison(&self.devices)
            .get(&path.to_ascii_lowercase())
            .is_some_and(|m| m.is_dsp_m)
    }

    fn is_tp35_pro(&self, path: &str) -> bool {
        lock_unpoison(&self.devices)
            .get(&path.to_ascii_lowercase())
            .is_some_and(|m| m.is_tp35_pro)
    }

    fn mark_busy(&self, path: &str) {
        lock_unpoison(&self.devices)
            .entry(path.to_ascii_lowercase())
            .or_default()
            .busy_until = Some(Instant::now() + Duration::from_millis(DAC_SETTLE_MS));
    }

    fn wait_settle(&self, path: &str) {
        let deadline = lock_unpoison(&self.devices)
            .get(&path.to_ascii_lowercase())
            .and_then(|m| m.busy_until);
        if let Some(dl) = deadline {
            let now = Instant::now();
            if dl > now {
                thread::sleep(dl - now);
            }
        }
    }

    fn update_ibasso_cache<P: AsRef<[u8]>>(
        &self,
        path: &str,
        build: impl FnOnce(&mut IbassoACache) -> P,
    ) -> Result<(), String> {
        let key = path.to_ascii_lowercase();
        let mut c = lock_unpoison(&self.devices)
            .get(&key)
            .map(|m| m.ibasso_cache)
            .unwrap_or_default();
        let pkt = build(&mut c);
        self.wait_settle(path);
        Self::send_only(path, pkt.as_ref())?;
        lock_unpoison(&self.devices)
            .entry(key)
            .or_default()
            .ibasso_cache = c;
        Ok(())
    }

    #[cfg(windows)]
    fn read_walkplay_controls(
        ch: &mut crate::drivers::win_hid::HidChannel,
        path: &str,
        caps: &DriverCapabilities,
        meta: &WalkPlayDeviceMeta,
        retry_primary: bool,
    ) -> HardwareControlsPatch {
        let mut patch = HardwareControlsPatch::default();
        let query_ctrl = |ch: &mut crate::drivers::win_hid::HidChannel,
                          payload: &[u8],
                          cmd: u8,
                          timeout_ms: u64| {
            if retry_primary {
                Self::query_with_retry(ch, path, payload, cmd, timeout_ms)
            } else {
                Self::query_on_channel(ch, payload, cmd, timeout_ms)
            }
        };
        let primary_ms = if retry_primary { 350 } else { 250 };

        if caps.has_dac_filter {
            patch.dac_filter = query_ctrl(ch, &[READ, CMD_DAC_FILTER, END], CMD_DAC_FILTER, primary_ms)
                .ok()
                .and_then(|rx| decode_dac_filter(rx[4]));
        }
        if caps.has_gain_mode {
            patch.gain_mode = query_ctrl(ch, &[READ, CMD_GAIN_MODE, END], CMD_GAIN_MODE, primary_ms)
                .ok()
                .map(|rx| {
                    if rx[4] == 1 {
                        GainMode::High
                    } else {
                        GainMode::Low
                    }
                });
        }
        // Generic WalkPlay 0x1D: 0 = Class H, 1 = Class AB (verified on peq.szwalkplay.com & TP35 Pro).
        // TANCHJIM SPACE II/PRO/PRO AT (Space2Command): 0 = Class AB, 1 = Class H.
        if caps.has_dac_work_mode {
            patch.dac_work_mode =
                query_ctrl(ch, &[READ, CMD_DAC_WORK_MODE, END], CMD_DAC_WORK_MODE, primary_ms)
                    .ok()
                    .map(|rx| decode_dac_work_mode(rx[4], meta.is_space));
        }
        if caps.has_dac_balance {
            let ch0 = query_ctrl(
                ch,
                &[READ, CMD_DAC_BALANCE, 0x02, 0x00, END],
                CMD_DAC_BALANCE,
                primary_ms,
            )
            .ok();
            let ch1 = query_ctrl(
                ch,
                &[READ, CMD_DAC_BALANCE, 0x02, 0x01, END],
                CMD_DAC_BALANCE,
                primary_ms,
            )
            .ok();
            if let (Some(r0), Some(r1)) = (ch0, ch1) {
                patch.dac_balance = Some((r0[6] as i16 - r1[6] as i16).clamp(-127, 127) as i8);
            }
        }
        if caps.has_mic_gain {
            patch.mic_gain_db =
                query_ctrl(ch, &[READ, CMD_MIC_GAIN, END], CMD_MIC_GAIN, primary_ms)
                    .ok()
                    .map(|rx| decode_mic_gain(&rx));
        }
        if caps.has_led_switch {
            let ms = if retry_primary { 220 } else { 250 };
            patch.led_enabled =
                Self::query_on_channel(ch, &[READ, CMD_LED_SWITCH, END], CMD_LED_SWITCH, ms)
                    .ok()
                    .map(|rx| rx[4] != 0);
        }
        if caps.has_dre_switch {
            let ms = if retry_primary { 220 } else { 250 };
            patch.dre_enabled = Self::query_on_channel(ch, &[READ, CMD_DRE, END], CMD_DRE, ms)
                .ok()
                .map(|rx| decode_dre_enabled(rx[4]));
        }
        if meta.is_tanchjim_ttgk {
            let ms = if retry_primary { 350 } else { 250 };
            if let Ok(rx) =
                Self::query_with_retry(ch, path, &[READ, CMD_MIC_GAIN, END], CMD_MIC_GAIN, ms)
            {
                patch
                    .extra_values
                    .insert("ttgk_adc_gain".to_string(), decode_ttgk_adc_gain(&rx));
            }
        }
        if caps
            .extra_controls
            .iter()
            .any(|control| control.key == "hw_volume")
        {
            let volume_cmd = device_volume_command(meta.is_space);
            let vol_res = if retry_primary {
                Self::query_on_channel(ch, &[READ, volume_cmd, END], volume_cmd, 200)
            } else {
                Self::query_with_retry(ch, path, &[READ, volume_cmd, END], volume_cmd, 300)
            };
            if let Ok(rx) = vol_res {
                if rx.len() >= 5 && i32::from(rx[4]) <= device_volume_max(meta.is_space) {
                    patch
                        .extra_values
                        .insert("hw_volume".to_string(), i32::from(rx[4]));
                }
            }
        }
        if patch.mic_gain_db.is_some() {
            let ms = if retry_primary { 220 } else { 250 };
            if let Ok(rx) = Self::query_with_retry(
                ch,
                path,
                &[READ, CMD_MIC_DENOISE, END],
                CMD_MIC_DENOISE,
                ms,
            ) {
                patch
                    .extra_values
                    .insert("walkplay_denoise".to_string(), i32::from(rx[4] != 0));
            }
        }
        patch
    }

    #[cfg(windows)]
    fn write_payload(
        ch: &crate::drivers::win_hid::HidChannel,
        payload: &[u8],
    ) -> Result<(), String> {
        ch.send_output_payload(REPORT_ID, payload, 600)
    }

    #[cfg(windows)]
    fn send_only(path: &str, payload: &[u8]) -> Result<(), String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_payload(&ch, payload)
    }

    #[cfg(windows)]
    fn query_on_channel(
        ch: &crate::drivers::win_hid::HidChannel,
        payload: &[u8],
        expect_cmd: u8,
        timeout_ms: u64,
    ) -> Result<[u8; 64], String> {
        Self::write_payload(ch, payload)?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .max(1) as u32;
            let Some((rx, got)) = ch.read_input_until_fixed64(rem)? else {
                continue;
            };
            if got > 3 && rx[0] == REPORT_ID && rx[1] == READ && rx[2] == expect_cmd {
                return Ok(rx);
            }
        }
        Err(format!(
            "Timeout waiting for WalkPlay CMD 0x{expect_cmd:02X}"
        ))
    }

    #[cfg(windows)]
    fn query_with_retry(
        ch: &mut crate::drivers::win_hid::HidChannel,
        path: &str,
        payload: &[u8],
        expect_cmd: u8,
        timeout_ms: u64,
    ) -> Result<[u8; 64], String> {
        match Self::query_on_channel(ch, payload, expect_cmd, timeout_ms) {
            Ok(rx) => Ok(rx),
            Err(_) => {
                thread::sleep(Duration::from_millis(30));
                if let Ok(fresh) = crate::drivers::win_hid::HidChannel::open(path) {
                    *ch = fresh;
                }
                Self::query_on_channel(ch, payload, expect_cmd, timeout_ms.max(500))
            }
        }
    }

    #[cfg(windows)]
    fn query_ibasso_section(
        ch: &crate::drivers::win_hid::HidChannel,
        cmd: u8,
        section: u8,
        timeout_ms: u64,
    ) -> Result<[u8; 64], String> {
        let pkt = build_ibasso_a_read(cmd, section);
        Self::write_payload(ch, &pkt)?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .max(1) as u32;
            let Some((rx, got)) = ch.read_input_until_fixed64(rem)? else {
                continue;
            };
            if got > 8 && rx[0] == REPORT_ID && rx[5] == section {
                return Ok(rx);
            }
        }
        Err(format!(
            "Timeout waiting for iBasso section 0x{section:02X}"
        ))
    }

    #[cfg(not(windows))]
    fn send_only(_path: &str, _payload: &[u8]) -> Result<(), String> {
        Err("WalkPlay HID requires Windows".to_string())
    }

    fn apply_peq_ram_inner(
        &self,
        path: &str,
        slot: u8,
        global_gain_db: f32,
        bands: &[PeqBand],
        cache_curve: bool,
    ) -> Result<(), String> {
        self.wait_settle(path);
        #[cfg(windows)]
        {
            let meta = self.meta_for(path);
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            if meta.is_ibasso {
                let active_slot = if (7..=9).contains(&slot) { slot } else { 7 };
                let mut mask: u16 = 0;
                for band in bands {
                    if band.index < 10 {
                        mask |= 1u16 << band.index;
                    }
                    let pkt = build_ibasso_peq_write_packet(band, active_slot, global_gain_db);
                    Self::write_payload(&ch, &pkt)?;
                    thread::sleep(Duration::from_millis(16));
                }
                thread::sleep(Duration::from_millis(30));
                let mask_byte = if mask > 0xFF { 0xFF } else { mask as u8 };
                return Self::write_payload(
                    &ch,
                    &[
                        WRITE,
                        CMD_TEMP_WRITE,
                        0x04,
                        active_slot,
                        0x00,
                        mask_byte,
                        mask_byte,
                    ],
                );
            }
            let active_slot = if cache_curve && slot == 0 { 1 } else { slot };
            let requested_q_max = if meta.is_tanchjim_ttgk {
                TANCHJIM_TTGK_Q_MAX
            } else {
                DEFAULT_Q_MAX
            };
            for band in bands {
                let mut band_for_write = band.clone();
                band_for_write.filter_type = constrain_model_filter_type(
                    meta.is_space_pro,
                    meta.scheme,
                    meta.is_tp35_pro,
                    band_for_write.filter_type,
                );
                let pkt = build_peq_write_packet_for_scheme_with_q_limit(
                    &band_for_write,
                    active_slot,
                    meta.scheme,
                    requested_q_max,
                );
                Self::write_payload(&ch, &pkt)?;
                thread::sleep(Duration::from_millis(16));
            }
            thread::sleep(Duration::from_millis(40));
            let g = global_gain_db.round().clamp(-12.0, 12.0) as i8;
            Self::write_payload(&ch, &[WRITE, CMD_GLOBAL_GAIN, 0x02, 0x00, g as u8])?;
            thread::sleep(Duration::from_millis(25));
            // TEMP_WRITE (0x0A): apply registers into active RAM without touching Flash
            let res = Self::write_payload(
                &ch,
                &[WRITE, CMD_TEMP_WRITE, 0x04, 0x00, 0x00, 0xFF, 0xFF, END],
            );
            if res.is_ok() && cache_curve {
                let skey = self.stash_key_for(path);
                if bands.iter().any(|b| b.enabled) {
                    lock_unpoison(&self.bypass_stash).insert(
                        skey,
                        EqBypassStashEntry {
                            muted: false,
                            global_gain_db,
                            bands: bands.to_vec(),
                        },
                    );
                }
            }
            res
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot, global_gain_db, bands, cache_curve);
            Err("WalkPlay HID requires Windows".to_string())
        }
    }
}

impl DacDriver for WalkPlayDriver {
    fn id(&self) -> &'static str {
        "walkplay"
    }

    fn display_name(&self) -> &'static str {
        "WalkPlay"
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if crate::drivers::is_standard_input_hid(hid) {
            return None;
        }
        let has_4b =
            hid.input_report_ids.contains(&REPORT_ID) && hid.output_report_ids.contains(&REPORT_ID);
        let known_vid =
            WALKPLAY_VIDS.contains(&hid.vid) || (hid.vid == 0x2972 && hid.pid == 0x0104); // WalkPlay-SchemeNo10 under FiiO VID
        let is_ttgk = hid
            .manufacturer
            .as_deref()
            .map(|m| m.to_ascii_lowercase().contains("ttgk"))
            .unwrap_or(false);

        if !has_4b || (!known_vid && !is_ttgk) {
            return None;
        }
        let prod_upper = hid.product.as_deref().unwrap_or("").to_ascii_uppercase();
        // Never allow WalkPlay to swallow iBasso Family B (VID 0x2FC6) models (including UAC1 mode).
        if hid.vid == 0x2FC6
            && (matches!(hid.pid, 0xF0B5 | 0xF0B7 | 0xF0B9 | 0x6011 | 0xF124)
                || prod_upper.contains("DC07")
                || prod_upper.contains("DC-ELITE")
                || prod_upper.contains("DC-TONFA")
                || prod_upper.contains("NUNCHAKU"))
        {
            return None;
        }
        let (scheme, bands, has_gain_mode) =
            classify_scheme(hid.vid, hid.pid, hid.product.as_deref());

        let is_ibasso_a = scheme == Some(IBASSO_SCHEME);
        let is_ibasso_d18 = is_ibasso_a && is_ibasso_d18_hid(hid.vid, hid.pid, hid.product.as_deref());
        let path_key = hid.path.to_ascii_lowercase();
        let stable_key = match hid.serial.as_deref() {
            Some(s) if !s.trim().is_empty() => {
                format!("{:04x}:{:04x}:{}", hid.vid, hid.pid, s.trim())
            }
            _ => format!("{:04x}:{:04x}", hid.vid, hid.pid),
        };
        let is_space = !is_ibasso_a
            && ((hid.vid == 0x3302 && TANCHJIM_SPACE_PIDS.contains(&hid.pid))
                || prod_upper.contains("SPACE"));
        let is_space_pro = !is_ibasso_a
            && ((hid.vid == 0x3302 && hid.pid == TANCHJIM_SPACE_PRO_PID)
                || (prod_upper.contains("TANCHJIM")
                    && prod_upper.contains("SPACE PRO")
                    && !prod_upper.contains("SPACE PRO AT")));
        let is_dsp_m = !is_ibasso_a && hid.vid == 0x3302 && hid.pid == TANCHJIM_DSP_M_PID;
        let is_tp35_pro = hid.vid == 0x3302 && hid.pid == 0x43E6;
        let is_tanchjim_ttgk = !is_ibasso_a
            && (is_space
                || (hid.vid == 0x3302 && TANCHJIM_TTGK_PIDS.contains(&hid.pid))
                || prod_upper.contains("TANCHJIM")
                || prod_upper.contains("STARGATE")
                || prod_upper.contains("BUNNY FOR GAMING"));

        {
            let mut guard = lock_unpoison(&self.devices);
            let is_new_d18 = is_ibasso_d18 && !guard.get(&path_key).is_some_and(|m| m.is_ibasso_d18);
            let meta = guard.entry(path_key).or_default();
            meta.scheme = scheme;
            meta.is_ibasso = is_ibasso_a;
            meta.is_ibasso_d18 = is_ibasso_d18;
            if is_new_d18 {
                meta.ibasso_cache.balance_raw = IBASSO_D18_BALANCE_CENTER as u8;
            }
            meta.is_space = is_space;
            meta.is_space_pro = is_space_pro;
            meta.is_dsp_m = is_dsp_m;
            meta.is_tp35_pro = is_tp35_pro;
            meta.is_tanchjim_ttgk = is_tanchjim_ttgk;
            meta.stash_key = Some(stable_key);
        }

        let filter_types = if is_space_pro {
            vec![FilterType::PK]
        } else {
            filter_types_for_scheme(scheme, is_tp35_pro)
        };

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: if is_ibasso_a {
                "iBasso (0x4B PEQ)".to_string()
            } else {
                self.display_name().to_string()
            },
            scheme_label: Some(match scheme {
                Some(IBASSO_SCHEME) if is_ibasso_d18 => "iBasso D18 (10B PEQ)".to_string(),
                Some(IBASSO_SCHEME) => "iBasso Family A (10B PEQ)".to_string(),
                Some(n) => format!("WalkPlay Scheme {n}"),
                None => "WalkPlay HID".to_string(),
            }),
            peq_bands: bands,
            peq_gain_min: if is_ibasso_a { -12.0 } else { -10.0 },
            peq_gain_max: if is_ibasso_a { 12.0 } else { 10.0 },
            peq_q_max: if is_tanchjim_ttgk {
                Some(TANCHJIM_TTGK_Q_MAX as f32)
            } else if scheme == Some(11) {
                Some(SCHEME11_WIRE_Q_MAX as f32)
            } else {
                None
            },
            filter_types,
            supports_ram_preview: true,
            has_peq_toggle: true,
            has_global_gain: true,
            has_gain_mode: has_gain_mode || is_ibasso_a,
            has_medium_gain: is_ibasso_a,
            has_dac_filter: !is_tanchjim_ttgk || is_space,
            has_dac_work_mode: !is_ibasso_d18 && (!is_tanchjim_ttgk || is_space),
            has_dac_balance: !is_tanchjim_ttgk || is_space,
            balance_max: if is_ibasso_d18 {
                Some(IBASSO_D18_BALANCE_CENTER)
            } else if is_ibasso_a {
                Some(IBASSO_A_BALANCE_CENTER)
            } else {
                None
            },
            has_mic_gain: !is_ibasso_a && !is_tanchjim_ttgk,
            has_led_switch: !is_ibasso_a && !is_tanchjim_ttgk,
            has_dre_switch: is_space || (is_ibasso_a && !is_ibasso_d18),
            peq_slots: if is_ibasso_a {
                (0..3)
                    .map(|i| crate::model::ExtraControlOption {
                        value: 7 + i,
                        label: format!("Custom {}", i + 1),
                    })
                    .collect()
            } else {
                Vec::new()
            },
            extra_controls: if is_ibasso_d18 {
                vec![
                    ExtraControlSpec::hw_volume(0, 100, 1, 1.0, ""),
                    ExtraControlSpec::select(
                        "ibasso_dac_gain",
                        "DAC 增益",
                        "DAC Gain",
                        &[(0, "Low"), (1, "High")],
                    ),
                    ExtraControlSpec::toggle("ibasso_mic", "录音输入", "Mic Input"),
                ]
            } else if is_ibasso_a {
                vec![
                    ExtraControlSpec::hw_volume(0, 100, 1, 1.0, ""),
                    ExtraControlSpec::toggle("ibasso_spdif", "SPDIF 同轴输出", "S/PDIF Output"),
                    ExtraControlSpec::toggle("ibasso_mic", "录音输入", "Mic Input"),
                ]
            } else if is_space {
                vec![
                    ExtraControlSpec::hw_volume(0, device_volume_max(is_space), 1, 1.0, ""),
                    ttgk_adc_gain_control(),
                ]
            } else if is_tanchjim_ttgk {
                vec![ttgk_adc_gain_control()]
            } else {
                let mut controls = vec![
                    ExtraControlSpec::hw_volume(0, device_volume_max(is_space), 1, 1.0, ""),
                    ExtraControlSpec::toggle(
                        "walkplay_denoise",
                        "麦克风降噪 (ENC)",
                        "Mic Denoise (ENC)",
                    ),
                ];
                if is_tp35_pro {
                    controls.push(ExtraControlSpec::action(
                        "restore_factory",
                        "恢复出厂设置",
                        "Factory Reset",
                    ));
                }
                controls
            },
            ..Default::default()
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, caps: &DriverCapabilities) -> Result<HardwareState, String> {
        self.wait_settle(path);
        let mut ch = crate::drivers::win_hid::HidChannel::open(path)?;

        let firmware_version =
            Self::query_with_retry(&mut ch, path, &[READ, CMD_VERSION, END], CMD_VERSION, 500)
                .ok()
                .and_then(|rx| {
                    let raw = &rx[4..12];
                    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                    let s = String::from_utf8_lossy(&raw[..end]).trim().to_string();
                    if s.is_empty() {
                        None
                    } else {
                        Some(s)
                    }
                });

        let meta = self.meta_for(path);
        if meta.is_ibasso {
            let key = path.to_ascii_lowercase();
            let is_d18 = meta.is_ibasso_d18;
            let fpga_ver = Self::query_ibasso_section(&ch, 88, 0xF0, 350)
                .ok()
                .map(|r| {
                    let tail = if r[8] == 0 {
                        "30".to_string()
                    } else {
                        format!("{:x}", r[8])
                    };
                    format!("{}.{:02}.{}", r[6], r[7], tail)
                });
            let mut cached = meta.ibasso_cache;

            let mut dac_filter = None;
            let mut dre_enabled = None;
            if let Ok(r) = Self::query_ibasso_section(&ch, 89, 0x20, 350) {
                cached.filter = r[6];
                cached.eq_index = r[7];
                dac_filter = Some(crate::drivers::ibasso::decode_ibasso_filter(r[6]));
                if !is_d18 {
                    cached.dre_status = r[8];
                    dre_enabled = Some(r[8] != 0);
                }
            }

            let mut gain_mode = None;
            let mut dac_balance = None;
            if let Ok(r) = Self::query_ibasso_section(&ch, 96, 0x30, 350) {
                cached.spdif_mode = r[6];
                cached.balance_raw = r[7];
                if is_d18 {
                    cached.dac_gain = r[8];
                    cached.gain = r[9];
                    dac_balance = Some(decode_ibasso_d18_balance(r[7]));
                    gain_mode = Some(crate::drivers::ibasso::decode_ibasso_gain(r[9]));
                } else {
                    cached.gain = r[8];
                    dac_balance = Some(decode_ibasso_a_balance(r[7]));
                    gain_mode = Some(crate::drivers::ibasso::decode_ibasso_gain(r[8]));
                }
            }

            let mut dac_work_mode = None;
            if let Ok(r) = Self::query_ibasso_section(&ch, 99, 0x50, 350) {
                cached.uac_version = r[6];
                cached.amp_mode = r[7];
                cached.mic_mode = r[8];
                cached.theme = r[9];
                if !is_d18 {
                    cached.brightness = r[10];
                    dac_work_mode = Some(decode_ibasso_a_amp_mode(r[7]));
                }
            }

            lock_unpoison(&self.devices)
                .entry(key)
                .or_default()
                .ibasso_cache = cached;

            let peq_enabled = cached.eq_index != 0;
            let slot = if (8..=10).contains(&cached.eq_index) {
                cached.eq_index - 1
            } else {
                7
            };
            let mut global_gain_db = 0.0f32;
            let mut bands = Vec::with_capacity(caps.peq_bands as usize);
            for i in 0..caps.peq_bands {
                let fallback = DEFAULT_BAND_FREQS[i as usize % DEFAULT_BAND_FREQS.len()];
                match Self::query_with_retry(
                    &mut ch,
                    path,
                    &[READ, CMD_PEQ_VALUES, 31, slot, i, END],
                    CMD_PEQ_VALUES,
                    450,
                ) {
                    Ok(rx) => {
                        if i == 0 {
                            global_gain_db = ((rx[35] as i8) as f32).clamp(-12.0, 12.0);
                        }
                        bands.push(parse_ibasso_band_packet(i, &rx, fallback));
                    }
                    Err(error) => {
                        return Err(format!(
                            "WalkPlay iBasso PEQ readback was incomplete at band {i}: {error}"
                        ));
                    }
                }
            }
            let hw_volume = Self::query_ibasso_section(&ch, 66, 0x10, 350)
                .ok()
                .filter(|r| r.len() >= 7 && r[6] <= 100)
                .map(|r| i32::from(r[6]));

            let mut extra_values = BTreeMap::new();
            if let Some(v) = hw_volume {
                extra_values.insert("hw_volume".to_string(), v);
            }
            if is_d18 {
                extra_values.insert(
                    "ibasso_dac_gain".to_string(),
                    i32::from(cached.dac_gain != 0),
                );
            } else {
                extra_values.insert(
                    "ibasso_spdif".to_string(),
                    i32::from(cached.spdif_mode != 0),
                );
            }
            extra_values.insert("ibasso_mic".to_string(), i32::from(cached.mic_mode != 0));
            return Ok(HardwareState {
                firmware_version: fpga_ver.or(firmware_version),
                peq_slot: slot,
                peq_enabled,
                global_gain_db,
                bands,
                gain_mode,
                dac_filter,
                dac_work_mode,
                dac_balance,
                dre_enabled,
                extra_values,
                ..Default::default()
            });
        }

        let peq_slot_read = Self::query_with_retry(
            &mut ch,
            path,
            &[READ, CMD_PEQ_VALUES, END],
            CMD_PEQ_VALUES,
            450,
        )
        .ok()
        .map(|rx| rx[36]);

        let peq_slot = peq_slot_read.unwrap_or(1);
        let peq_enabled = peq_slot != 0;

        let global_gain_read = Self::query_with_retry(
            &mut ch,
            path,
            &[READ, CMD_GLOBAL_GAIN, END],
            CMD_GLOBAL_GAIN,
            350,
        )
        .ok()
        .map(|rx| decode_global_gain(&rx));
        let global_gain_db = global_gain_read.unwrap_or(0.0);

        let controls = Self::read_walkplay_controls(&mut ch, path, caps, &meta, true);

        let mut bands = Vec::with_capacity(caps.peq_bands as usize);
        let mut bands_read_complete = true;
        for i in 0..caps.peq_bands {
            let fallback = DEFAULT_BAND_FREQS[i as usize % DEFAULT_BAND_FREQS.len()];
            match Self::query_with_retry(
                &mut ch,
                path,
                &[READ, CMD_PEQ_VALUES, 0x00, 0x00, i, END],
                CMD_PEQ_VALUES,
                450,
            ) {
                Ok(rx) => bands.push(parse_peq_band_packet_for_scheme(
                    i,
                    &rx,
                    fallback,
                    meta.scheme,
                )),
                Err(_) => {
                    bands_read_complete = false;
                    bands.push(default_peq_band(i, fallback));
                }
            }
        }
        for band in &mut bands {
            band.filter_type = constrain_model_filter_type(
                meta.is_space_pro,
                meta.scheme,
                meta.is_tp35_pro,
                band.filter_type,
            );
        }

        if !bands_read_complete {
            return Err(
                "WalkPlay PEQ readback was incomplete; refusing to report a flat curve"
                    .to_string(),
            );
        }

        let hw_read_complete =
            peq_slot_read.is_some() && global_gain_read.is_some() && bands_read_complete;

        let mut readback = {
            let skey = meta
                .stash_key
                .unwrap_or_else(|| path.to_ascii_lowercase());
            let existing = lock_unpoison(&self.bypass_stash).get(&skey).cloned();
            let was_muted = existing.as_ref().map(|e| e.muted).unwrap_or(false);
            let cached = existing.map(|e| (e.global_gain_db, e.bands));
            let mode = if meta.is_tanchjim_ttgk {
                EqReadbackMode::Tanchjim
            } else {
                EqReadbackMode::WalkPlay
            };
            let mut r = reconcile_eq_readback(
                mode,
                was_muted,
                cached,
                peq_enabled,
                global_gain_db,
                bands,
            );
            if hw_read_complete {
                let mut map = lock_unpoison(&self.bypass_stash);
                let mut changed_disk = false;
                if let Some((cg, cb)) = r.new_cache.take() {
                    let prev_muted = map.get(&skey).map(|e| e.muted);
                    if prev_muted != Some(r.still_muted) {
                        changed_disk = true;
                    }
                    map.insert(
                        skey.clone(),
                        EqBypassStashEntry {
                            muted: r.still_muted,
                            global_gain_db: cg,
                            bands: cb,
                        },
                    );
                } else if let Some(entry) = map.get_mut(&skey) {
                    if entry.muted != r.still_muted {
                        entry.muted = r.still_muted;
                        changed_disk = true;
                    }
                }
                if changed_disk {
                    save_eq_bypass_stash(&map);
                }
            }
            r
        };

        Ok(HardwareState {
            firmware_version,
            peq_slot: if peq_slot == 0 { 1 } else { peq_slot },
            peq_enabled: readback.peq_enabled,
            global_gain_db: readback.global_gain_db,
            bands: std::mem::take(&mut readback.bands),
            gain_mode: controls.gain_mode,
            dac_filter: controls.dac_filter,
            dac_work_mode: controls.dac_work_mode,
            dac_balance: controls.dac_balance,
            mic_gain_db: controls.mic_gain_db,
            led_enabled: controls.led_enabled,
            dre_enabled: controls.dre_enabled,
            extra_values: controls.extra_values,
            ..Default::default()
        })
    }

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("WalkPlay HID requires Windows".to_string())
    }

    fn read_live_controls_snapshot(
        &self,
        path: &str,
        caps: &DriverCapabilities,
    ) -> Option<HardwareControlsPatch> {
        #[cfg(windows)]
        {
            let meta = self.meta_for(path);
            if meta.is_ibasso {
                return None;
            }
            self.wait_settle(path);
            let mut ch = crate::drivers::win_hid::HidChannel::open(path).ok()?;
            let patch = Self::read_walkplay_controls(&mut ch, path, caps, &meta, false);
            let has_controls = patch.gain_mode.is_some()
                || patch.dac_filter.is_some()
                || patch.dac_work_mode.is_some()
                || patch.dac_balance.is_some()
                || patch.mic_gain_db.is_some()
                || patch.led_enabled.is_some()
                || patch.dre_enabled.is_some()
                || !patch.extra_values.is_empty();
            has_controls.then_some(patch)
        }
        #[cfg(not(windows))]
        {
            let _ = (path, caps);
            None
        }
    }

    fn live_sync_interval(&self) -> Duration {
        Duration::from_millis(800)
    }

    fn full_live_sync_interval(&self) -> Option<Duration> {
        Some(Duration::from_millis(5000))
    }

    fn apply_peq_ram(
        &self,
        path: &str,
        slot: u8,
        global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        self.apply_peq_ram_inner(path, slot, global_gain_db, bands, true)
    }

    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        let is_ibasso = self.is_ibasso(path);
        let is_ttgk = self.is_tanchjim_ttgk(path);
        let is_dsp_m = self.is_dsp_m(path);
        // WalkPlay / TTGK silicon has only a single active biquad bank (no independent hardware EQ
        // bypass flag; `4B 01 01` commits RAM to Flash). If committing while EQ is OFF, write flat
        // 0 dB PK unity biquads to hardware RAM before Flash commit while keeping the user's tuned
        // curve safely persisted in `bypass_stash`.
        if !is_ibasso {
            let skey = self.stash_key_for(path);
            if !enabled {
                let flat = lock_unpoison(&self.bypass_stash)
                    .get(&skey)
                    .map(|e| bypass_peq_bands(&e.bands))
                    .unwrap_or_default();
                if !flat.is_empty() {
                    let off_slot = if is_ttgk { slot } else { 0 };
                    self.apply_peq_ram_inner(path, off_slot, 0.0, &flat, false)?;
                    {
                        let mut map = lock_unpoison(&self.bypass_stash);
                        if let Some(entry) = map.get_mut(&skey) {
                            entry.muted = true;
                        }
                        save_eq_bypass_stash(&map);
                    }
                    if is_dsp_m {
                        // `apply_peq_ram_inner` already sent `4B 01 0A 04 00 00 FF FF` (`DSP_M_CMD_SAVE_REG`).
                        return Ok(());
                    }
                    thread::sleep(Duration::from_millis(25));
                }
            } else {
                let mut map = lock_unpoison(&self.bypass_stash);
                if let Some(entry) = map.get_mut(&skey) {
                    entry.muted = false;
                    save_eq_bypass_stash(&map);
                }
            }
        }
        self.wait_settle(path);
        let pkt = build_commit_peq_flash_payload(is_ibasso, is_ttgk, is_dsp_m, enabled);
        Self::send_only(path, pkt)
    }

    fn select_peq_slot(&self, path: &str, slot: u8) -> Result<(), String> {
        if !self.is_ibasso(path) {
            return Err("PEQ slot selection is not supported by this WalkPlay device".to_string());
        }
        let is_d18 = self.is_ibasso_d18(path);
        let target_slot = slot.clamp(7, 9);
        self.update_ibasso_cache(path, |c| {
            c.eq_index = target_slot + 1; // 8..=10
            if is_d18 {
                build_ibasso_d18_sec20(c.filter, c.eq_index)
            } else {
                build_ibasso_a_sec20(c.filter, c.eq_index, c.dre_status)
            }
        })?;
        thread::sleep(Duration::from_millis(40));
        Ok(())
    }

    fn set_peq_enabled(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        if self.is_ibasso(path) {
            let is_d18 = self.is_ibasso_d18(path);
            return self.update_ibasso_cache(path, |c| {
                c.eq_index = if enabled {
                    if (7..=9).contains(&slot) {
                        slot + 1
                    } else {
                        8
                    }
                } else {
                    0
                };
                if is_d18 {
                    build_ibasso_d18_sec20(c.filter, c.eq_index)
                } else {
                    build_ibasso_a_sec20(c.filter, c.eq_index, c.dre_status)
                }
            });
        }
        // WalkPlay / TTGK silicon (EPZ TP35 Pro, Tanchjim SPACE, etc.) stores only a single active
        // biquad bank and `4B 01 01` is `CMD_SAVE_REG` (Flash commit), not a true DSP bypass flag.
        // Turning EQ OFF writes flat 0 dB PK unity biquads + 0 dB preamp to RAM & Flash so the DAC
        // returns to stock un-EQ'd sound immediately and stays flat after restarting/replugging,
        // while persisting the user's tuned curve in `eq_bypass_stash.json` so turning EQ back ON
        // restores the exact curve cleanly.
        let is_ttgk = self.is_tanchjim_ttgk(path);
        let is_dsp_m = self.is_dsp_m(path);
        let skey = self.stash_key_for(path);
        let cached = lock_unpoison(&self.bypass_stash)
            .get(&skey)
            .map(|e| (e.global_gain_db, e.bands.clone()));
        let Some((gain, bands)) = cached else {
            if is_ttgk {
                return Err("TANCHJIM：切换 EQ 开关前需先下发一次曲线".to_string());
            }
            self.wait_settle(path);
            let pkt = build_set_peq_enabled_payload(slot, enabled);
            return Self::send_only(path, &pkt);
        };
        if enabled {
            let on_slot = if slot == 0 { 1 } else { slot };
            self.apply_peq_ram_inner(path, on_slot, gain, &bands, false)?;
        } else {
            let off_slot = if is_ttgk { slot } else { 0 };
            let flat = bypass_peq_bands(&bands);
            self.apply_peq_ram_inner(path, off_slot, 0.0, &flat, false)?;
        }
        {
            let mut map = lock_unpoison(&self.bypass_stash);
            map.insert(
                skey,
                EqBypassStashEntry {
                    muted: !enabled,
                    global_gain_db: gain,
                    bands,
                },
            );
            save_eq_bypass_stash(&map);
        }
        if !is_dsp_m {
            thread::sleep(Duration::from_millis(25));
            let save_pkt = build_commit_peq_flash_payload(false, is_ttgk, false, enabled);
            Self::send_only(path, save_pkt)?;
        }
        Ok(())
    }

    fn set_gain_mode(&self, path: &str, mode: GainMode) -> Result<(), String> {
        if self.is_ibasso(path) {
            let is_d18 = self.is_ibasso_d18(path);
            return self.update_ibasso_cache(path, |c| {
                c.gain = crate::drivers::ibasso::encode_ibasso_gain(mode);
                if is_d18 {
                    build_ibasso_d18_sec30(c.balance_raw, c.dac_gain, c.gain).to_vec()
                } else {
                    build_ibasso_a_sec30(c.spdif_mode, c.balance_raw, c.gain).to_vec()
                }
            });
        }
        let high_gain = mode == GainMode::High;
        self.wait_settle(path);
        Self::send_only(
            path,
            &[WRITE, CMD_GAIN_MODE, 0x01, if high_gain { 1 } else { 0 }],
        )?;
        self.mark_busy(path);
        Ok(())
    }

    fn set_dac_filter(&self, path: &str, filter: DacFilter) -> Result<(), String> {
        if self.is_ibasso(path) {
            let is_d18 = self.is_ibasso_d18(path);
            return self.update_ibasso_cache(path, |c| {
                c.filter = crate::drivers::ibasso::encode_ibasso_filter(filter);
                if is_d18 {
                    build_ibasso_d18_sec20(c.filter, c.eq_index)
                } else {
                    build_ibasso_a_sec20(c.filter, c.eq_index, c.dre_status)
                }
            });
        }
        self.wait_settle(path);
        let code = encode_dac_filter(filter);
        Self::send_only(path, &[WRITE, CMD_DAC_FILTER, 0x01, code])?;
        self.mark_busy(path);
        Ok(())
    }

    fn set_dac_work_mode(&self, path: &str, mode: DacWorkMode) -> Result<(), String> {
        if self.is_ibasso(path) {
            if self.is_ibasso_d18(path) {
                return Err("iBasso D18 does not expose amp work mode control".to_string());
            }
            return self.update_ibasso_cache(path, |c| {
                c.amp_mode = encode_ibasso_a_amp_mode(mode);
                build_ibasso_a_sec50(c.uac_version, c.amp_mode, c.mic_mode, c.theme, c.brightness)
            });
        }
        self.wait_settle(path);
        let code = encode_dac_work_mode(mode, self.is_space(path));
        Self::send_only(path, &[WRITE, CMD_DAC_WORK_MODE, 0x01, code])?;
        self.mark_busy(path);
        Ok(())
    }

    fn set_dac_balance(&self, path: &str, balance: i8) -> Result<(), String> {
        if self.is_ibasso(path) {
            let is_d18 = self.is_ibasso_d18(path);
            return self.update_ibasso_cache(path, |c| {
                if is_d18 {
                    c.balance_raw = encode_ibasso_d18_balance(balance);
                    build_ibasso_d18_sec30(c.balance_raw, c.dac_gain, c.gain).to_vec()
                } else {
                    c.balance_raw = encode_ibasso_a_balance(balance);
                    build_ibasso_a_sec30(c.spdif_mode, c.balance_raw, c.gain).to_vec()
                }
            });
        }
        self.wait_settle(path);
        let (p1, p2) = build_balance_packets(balance);
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            Self::write_payload(&ch, &p1)?;
            thread::sleep(Duration::from_millis(15));
            Self::write_payload(&ch, &p2)
        }
        #[cfg(not(windows))]
        {
            let _ = (path, p1, p2);
            Err("WalkPlay HID requires Windows".to_string())
        }
    }

    fn set_mic_gain(&self, path: &str, gain_db: f32) -> Result<(), String> {
        self.wait_settle(path);
        let (lsb, msb) = encode_mic_gain(gain_db);
        Self::send_only(path, &[WRITE, CMD_MIC_GAIN, 0x02, lsb, msb])
    }

    fn set_led_enabled(&self, path: &str, enabled: bool) -> Result<(), String> {
        self.wait_settle(path);
        Self::send_only(
            path,
            &[WRITE, CMD_LED_SWITCH, 0x01, if enabled { 1 } else { 0 }],
        )
    }

    fn set_dre_enabled(&self, path: &str, enabled: bool) -> Result<(), String> {
        if self.is_ibasso(path) {
            if self.is_ibasso_d18(path) {
                return Err("当前设备不支持硬件 DRE 开关".to_string());
            }
            return self.update_ibasso_cache(path, |c| {
                c.dre_status = u8::from(enabled);
                build_ibasso_a_sec20(c.filter, c.eq_index, c.dre_status)
            });
        }
        if !self.is_space(path) {
            return Err("当前设备不支持硬件 DRE 开关".to_string());
        }
        self.wait_settle(path);
        Self::send_only(path, &[WRITE, CMD_DRE, 0x01, encode_dre_enabled(enabled)])
    }

    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        if self.is_ibasso(path) {
            let is_d18 = self.is_ibasso_d18(path);
            return match key {
                "hw_volume" => {
                    let v = value.clamp(0, 100) as u8;
                    self.wait_settle(path);
                    let pkt = build_ibasso_a_sec10(v);
                    Self::send_only(path, &pkt)
                }
                "ibasso_dac_gain" if is_d18 => self.update_ibasso_cache(path, |c| {
                    c.dac_gain = u8::from(value != 0);
                    build_ibasso_d18_sec30(c.balance_raw, c.dac_gain, c.gain)
                }),
                "ibasso_spdif" if !is_d18 => self.update_ibasso_cache(path, |c| {
                    c.spdif_mode = u8::from(value != 0);
                    build_ibasso_a_sec30(c.spdif_mode, c.balance_raw, c.gain)
                }),
                "ibasso_mic" => self.update_ibasso_cache(path, |c| {
                    c.mic_mode = u8::from(value != 0);
                    if is_d18 {
                        build_ibasso_d18_sec50(c.uac_version, c.amp_mode, c.mic_mode, c.theme)
                            .to_vec()
                    } else {
                        build_ibasso_a_sec50(
                            c.uac_version,
                            c.amp_mode,
                            c.mic_mode,
                            c.theme,
                            c.brightness,
                        )
                        .to_vec()
                    }
                }),
                _ => Err(format!("Unsupported iBasso extra control: {key}")),
            };
        }
        match key {
            "hw_volume" => {
                let is_space = self.is_space(path);
                let v = value.clamp(0, device_volume_max(is_space)) as u8;
                self.wait_settle(path);
                Self::send_only(path, &[WRITE, device_volume_command(is_space), 0x01, v])?;
                if is_space {
                    thread::sleep(Duration::from_millis(20));
                    let save =
                        build_commit_peq_flash_payload(false, true, self.is_dsp_m(path), true);
                    let _ = Self::send_only(path, save);
                }
                Ok(())
            }
            "ttgk_adc_gain" => {
                if !self.is_tanchjim_ttgk(path) {
                    return Err("TTGK ADC gain is only supported by Tanchjim TTGK".to_string());
                }
                self.wait_settle(path);
                Self::send_only(path, &build_ttgk_adc_gain_payload(value))?;
                thread::sleep(Duration::from_millis(20));
                let save = build_commit_peq_flash_payload(false, true, self.is_dsp_m(path), true);
                let _ = Self::send_only(path, save);
                Ok(())
            }
            "walkplay_denoise" => {
                self.wait_settle(path);
                Self::send_only(path, &[WRITE, CMD_MIC_DENOISE, 0x01, u8::from(value != 0)])
            }
            _ => Err(format!("Unsupported WalkPlay extra control: {key}")),
        }
    }

    fn restore_factory_settings(&self, path: &str) -> Result<(), String> {
        if !self.is_tp35_pro(path) {
            return Err("Factory reset is only enabled for EPZ TP35 Pro".to_string());
        }
        self.wait_settle(path);
        let all_disabled: Vec<PeqBand> = (0..10)
            .map(|i| default_peq_band(i, DEFAULT_BAND_FREQS[i as usize]))
            .collect();
        self.apply_peq_ram_inner(path, 1, 0.0, &bypass_peq_bands(&all_disabled), false)?;

        #[cfg(windows)]
        {
            thread::sleep(Duration::from_millis(40));
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let skey = self.stash_key_for(path);
            let mut map = lock_unpoison(&self.bypass_stash);
            if map.remove(&skey).is_some() {
                save_eq_bypass_stash(&map);
            }
            drop(map);
            for payload in WALKPLAY_CB_FACTORY_RESET_PAYLOADS {
                Self::write_payload(&ch, payload)?;
                thread::sleep(Duration::from_millis(50));
            }
            self.mark_busy(path);
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = path;
            Err("WalkPlay HID requires Windows".to_string())
        }
    }
}

