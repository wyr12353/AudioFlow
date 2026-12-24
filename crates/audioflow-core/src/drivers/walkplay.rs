use std::collections::{BTreeMap, HashMap, HashSet};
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

/// Dedicated scheme marker for iBasso Family A (DC04 Ultra / Macchiato) which shares Report ID 0x4B
/// and readback layout with WalkPlay, but uses 10-band plaintext `[3]=31` PEQ writes + `[35]` PreAmp
/// plus section-based hardware registers (`0x20` filter/EQ/DRE, `0x30` SPDIF/balance/gain, `0x50` UAC/ampMode).
const IBASSO_SCHEME: u8 = 99;
const IBASSO_A_BALANCE_CENTER: i8 = 3;

#[derive(Debug, Clone, Copy)]
struct IbassoACache {
    filter: u8,
    eq_index: u8,
    dre_status: u8,
    spdif_mode: u8,
    balance_raw: u8,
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
    // §3.1: iBasso DC04U (0x0883/0x0884) & Macchiato (0x0881/0x0882) share VID 0x0661 & Report 0x4B.
    if vid == 0x0661 && matches!(pid, 0x0881..=0x0884) {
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EqBypassStashEntry {
    muted: bool,
    global_gain_db: f32,
    bands: Vec<PeqBand>,
}

/// Current on-disk stash format. Older builds wrote a bare
/// `HashMap<String, EqBypassStashEntry>` with no version marker, which is why
/// legacy flat entries may still carry a stale preamp cut.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EqBypassStashFile {
    version: u32,
    entries: HashMap<String, EqBypassStashEntry>,
}

const EQ_BYPASS_STASH_VERSION: u32 = 2;

fn stash_file_path() -> std::path::PathBuf {
    storage::app_data_dir().join("eq_bypass_stash.json")
}

/// Heals entries written by older builds that cached a stale preamp cut (e.g.
/// -12 dB) next to a flat curve. Entries saved in the current format are never
/// healed, so a deliberate manual preamp on a flat curve is preserved.
fn heal_legacy_stash(map: &mut HashMap<String, EqBypassStashEntry>) {
    for entry in map.values_mut() {
        let gain = sanitize_cached_preamp(entry.global_gain_db, &entry.bands);
        if (gain - entry.global_gain_db).abs() > 0.001 {
            entry.global_gain_db = gain;
        }
    }
}

/// Parses the stash and migrates legacy data. Returns `None` for malformed
/// files so loading does not immediately replace them with an empty map.
fn parse_and_migrate_stash(
    raw: &str,
) -> Option<(HashMap<String, EqBypassStashEntry>, bool)> {
    if let Ok(file) = serde_json::from_str::<EqBypassStashFile>(raw) {
        let mut map = file.entries;
        let needs_save = file.version < EQ_BYPASS_STASH_VERSION;
        if needs_save {
            heal_legacy_stash(&mut map);
        }
        return Some((map, needs_save));
    }

    let mut map = serde_json::from_str::<HashMap<String, EqBypassStashEntry>>(raw).ok()?;
    heal_legacy_stash(&mut map);
    Some((map, true))
}

fn serialize_stash_json(map: &HashMap<String, EqBypassStashEntry>) -> Option<String> {
    serde_json::to_string_pretty(&EqBypassStashFile {
        version: EQ_BYPASS_STASH_VERSION,
        entries: map.clone(),
    })
    .ok()
}

fn load_eq_bypass_stash() -> HashMap<String, EqBypassStashEntry> {
    if cfg!(test) {
        return HashMap::new();
    }
    let path = stash_file_path();
    let Some(raw) = std::fs::read_to_string(&path).ok() else {
        return HashMap::new();
    };
    let Some((map, needs_save)) = parse_and_migrate_stash(&raw) else {
        return HashMap::new();
    };
    if needs_save {
        // Rewrite once in the current format so future launches never touch
        // legitimate manual preamp values on flat curves.
        save_eq_bypass_stash(&map);
    }
    map
}

fn save_eq_bypass_stash(map: &HashMap<String, EqBypassStashEntry>) {
    if cfg!(test) {
        return;
    }
    if let Some(json) = serialize_stash_json(map) {
        let _ = storage::write_atomic(&stash_file_path(), &json);
    }
}

pub struct WalkPlayDriver {
    busy_until: Mutex<HashMap<String, Instant>>,
    ibasso_paths: Mutex<HashSet<String>>,
    ibasso_cache: Mutex<HashMap<String, IbassoACache>>,
    schemes: Mutex<HashMap<String, u8>>,
    /// TANCHJIM SPACE family devices (`Space2Command`: SPACE II / SPACE PRO / SPACE PRO AT):
    /// `0x1D` DAC work mode uses `00 = Class AB, 01 = Class H` (opposite of generic WalkPlay)
    /// and `0x32` DRE switch uses reverse logic (`00 = ON, 01 = OFF`).
    space_paths: Mutex<HashSet<String>>,
    space_pro_paths: Mutex<HashSet<String>>,
    /// All TANCHJIM TTGK devices (`StarGate2Command`): `4B 01 01 00 00` is `CMD_SAVE_REG`, not
    /// an EQ toggle; EQ off writes flat 0 dB PK unity biquads instead.
    tanchjim_ttgk_paths: Mutex<HashSet<String>>,
    /// TANCHJIM DSP M (`3302:129D`): saves via `4B 01 0A 04 00 00 FF FF` (`DSP_M_CMD_SAVE_REG`).
    dsp_m_paths: Mutex<HashSet<String>>,
    tp35_pro_paths: Mutex<HashSet<String>>,
    /// Maps lowercase HID path -> stable device stash key (`vid:pid[:serial]`) so stashed EQ curves
    /// survive app restarts and USB port changes.
    stash_keys: Mutex<HashMap<String, String>>,
    /// Persistent EQ bypass stash: remembers each WalkPlay/TTGK device's active curve and mute state
    /// across restarts so turning EQ OFF writes true flat unity biquads to hardware while keeping the
    /// user's tuned curve preserved for turning EQ back ON later.
    bypass_stash: Mutex<HashMap<String, EqBypassStashEntry>>,
}

impl WalkPlayDriver {
    pub fn new() -> Self {
        Self {
            busy_until: Mutex::new(HashMap::new()),
            ibasso_paths: Mutex::new(HashSet::new()),
            ibasso_cache: Mutex::new(HashMap::new()),
            schemes: Mutex::new(HashMap::new()),
            space_paths: Mutex::new(HashSet::new()),
            space_pro_paths: Mutex::new(HashSet::new()),
            tanchjim_ttgk_paths: Mutex::new(HashSet::new()),
            dsp_m_paths: Mutex::new(HashSet::new()),
            tp35_pro_paths: Mutex::new(HashSet::new()),
            stash_keys: Mutex::new(HashMap::new()),
            bypass_stash: Mutex::new(load_eq_bypass_stash()),
        }
    }

    fn stash_key_for(&self, path: &str) -> String {
        let lower = path.to_ascii_lowercase();
        lock_unpoison(&self.stash_keys)
            .get(&lower)
            .cloned()
            .unwrap_or(lower)
    }

    fn is_ibasso(&self, path: &str) -> bool {
        lock_unpoison(&self.ibasso_paths).contains(&path.to_ascii_lowercase())
    }

    fn is_space(&self, path: &str) -> bool {
        lock_unpoison(&self.space_paths).contains(&path.to_ascii_lowercase())
    }

    fn is_space_pro(&self, path: &str) -> bool {
        lock_unpoison(&self.space_pro_paths).contains(&path.to_ascii_lowercase())
    }

    fn is_tanchjim_ttgk(&self, path: &str) -> bool {
        lock_unpoison(&self.tanchjim_ttgk_paths).contains(&path.to_ascii_lowercase())
    }

    fn is_dsp_m(&self, path: &str) -> bool {
        lock_unpoison(&self.dsp_m_paths).contains(&path.to_ascii_lowercase())
    }

    fn is_tp35_pro(&self, path: &str) -> bool {
        lock_unpoison(&self.tp35_pro_paths).contains(&path.to_ascii_lowercase())
    }

    fn scheme_for(&self, path: &str) -> Option<u8> {
        lock_unpoison(&self.schemes)
            .get(&path.to_ascii_lowercase())
            .copied()
    }

    fn mark_busy(&self, path: &str) {
        lock_unpoison(&self.busy_until).insert(
            path.to_ascii_lowercase(),
            Instant::now() + Duration::from_millis(DAC_SETTLE_MS),
        );
    }

    fn wait_settle(&self, path: &str) {
        let deadline = lock_unpoison(&self.busy_until)
            .get(&path.to_ascii_lowercase())
            .copied();
        if let Some(dl) = deadline {
            let now = Instant::now();
            if dl > now {
                thread::sleep(dl - now);
            }
        }
    }

    #[cfg(windows)]
    fn write_payload(
        ch: &crate::drivers::win_hid::HidChannel,
        payload: &[u8],
    ) -> Result<(), String> {
        let mut tx = [0u8; 64];
        tx[0] = REPORT_ID;
        let n = payload.len().min(63);
        tx[1..1 + n].copy_from_slice(&payload[..n]);
        ch.write_report(&tx, 600)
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
            let mut rx = [0u8; 64];
            let Some(got) = ch.read_report_until(&mut rx, rem)? else {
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
            let mut rx = [0u8; 64];
            let Some(got) = ch.read_report_until(&mut rx, rem)? else {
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
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            if self.is_ibasso(path) {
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
            let scheme = self.scheme_for(path);
            let requested_q_max = if self.is_tanchjim_ttgk(path) {
                TANCHJIM_TTGK_Q_MAX
            } else {
                DEFAULT_Q_MAX
            };
            let pk_only = self.is_space_pro(path);
            let allow_lp_hp = self.is_tp35_pro(path);
            for band in bands {
                let mut band_for_write = band.clone();
                band_for_write.filter_type = constrain_model_filter_type(
                    pk_only,
                    scheme,
                    allow_lp_hp,
                    band_for_write.filter_type,
                );
                let pkt = build_peq_write_packet_for_scheme_with_q_limit(
                    &band_for_write,
                    active_slot,
                    scheme,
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

        let (scheme, bands, has_gain_mode) =
            classify_scheme(hid.vid, hid.pid, hid.product.as_deref());

        let is_ibasso_a = scheme == Some(IBASSO_SCHEME);
        let path_key = hid.path.to_ascii_lowercase();
        let stable_key = match hid.serial.as_deref() {
            Some(s) if !s.trim().is_empty() => {
                format!("{:04x}:{:04x}:{}", hid.vid, hid.pid, s.trim())
            }
            _ => format!("{:04x}:{:04x}", hid.vid, hid.pid),
        };
        lock_unpoison(&self.stash_keys).insert(path_key.clone(), stable_key);
        match scheme {
            Some(value) => {
                lock_unpoison(&self.schemes).insert(path_key.clone(), value);
            }
            None => {
                lock_unpoison(&self.schemes).remove(&path_key);
            }
        }
        if is_ibasso_a {
            lock_unpoison(&self.ibasso_paths).insert(path_key.clone());
        } else {
            lock_unpoison(&self.ibasso_paths).remove(&path_key);
        }

        let prod_upper = hid.product.as_deref().unwrap_or("").to_ascii_uppercase();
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

        if is_space {
            lock_unpoison(&self.space_paths).insert(path_key.clone());
        } else {
            lock_unpoison(&self.space_paths).remove(&path_key);
        }
        if is_space_pro {
            lock_unpoison(&self.space_pro_paths).insert(path_key.clone());
        } else {
            lock_unpoison(&self.space_pro_paths).remove(&path_key);
        }
        if is_dsp_m {
            lock_unpoison(&self.dsp_m_paths).insert(path_key.clone());
        } else {
            lock_unpoison(&self.dsp_m_paths).remove(&path_key);
        }
        if is_tp35_pro {
            lock_unpoison(&self.tp35_pro_paths).insert(path_key.clone());
        } else {
            lock_unpoison(&self.tp35_pro_paths).remove(&path_key);
        }
        if is_tanchjim_ttgk {
            lock_unpoison(&self.tanchjim_ttgk_paths).insert(path_key);
        } else {
            lock_unpoison(&self.tanchjim_ttgk_paths).remove(&path_key);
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
            shelf_q_is_slope: false,
            filter_types,
            supports_ram_preview: true,
            has_peq_toggle: true,
            has_global_gain: true,
            global_gain_range_db: None,
            has_gain_mode: has_gain_mode || is_ibasso_a,
            has_medium_gain: is_ibasso_a,
            has_dac_filter: !is_tanchjim_ttgk || is_space,
            dac_filters: Vec::new(),
            has_dac_work_mode: !is_tanchjim_ttgk || is_space,
            dac_work_mode_labels: None,
            has_dac_balance: !is_tanchjim_ttgk || is_space,
            balance_max: if is_ibasso_a {
                Some(IBASSO_A_BALANCE_CENTER)
            } else {
                None
            },
            has_mic_gain: !is_ibasso_a && !is_tanchjim_ttgk,
            has_led_switch: !is_ibasso_a && !is_tanchjim_ttgk,
            has_dre_switch: is_space || is_ibasso_a,
            has_depop_switch: false,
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
            extra_controls: if is_ibasso_a {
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
            is_software_eq: false,
            write_only: false,
            instant_commit: false,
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

        if self.is_ibasso(path) {
            let key = path.to_ascii_lowercase();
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
            let mut cached = lock_unpoison(&self.ibasso_cache)
                .get(&key)
                .copied()
                .unwrap_or_default();

            let mut dac_filter = None;
            let mut dre_enabled = None;
            if let Ok(r) = Self::query_ibasso_section(&ch, 89, 0x20, 350) {
                cached.filter = r[6];
                cached.eq_index = r[7];
                cached.dre_status = r[8];
                dac_filter = Some(crate::drivers::ibasso::decode_ibasso_filter(r[6]));
                dre_enabled = Some(r[8] != 0);
            }

            let mut gain_mode = None;
            let mut dac_balance = None;
            if let Ok(r) = Self::query_ibasso_section(&ch, 96, 0x30, 350) {
                cached.spdif_mode = r[6];
                cached.balance_raw = r[7];
                cached.gain = r[8];
                dac_balance = Some(decode_ibasso_a_balance(r[7]));
                gain_mode = Some(crate::drivers::ibasso::decode_ibasso_gain(r[8]));
            }

            let mut dac_work_mode = None;
            if let Ok(r) = Self::query_ibasso_section(&ch, 99, 0x50, 350) {
                cached.uac_version = r[6];
                cached.amp_mode = r[7];
                cached.mic_mode = r[8];
                cached.theme = r[9];
                cached.brightness = r[10];
                dac_work_mode = Some(decode_ibasso_a_amp_mode(r[7]));
            }

            lock_unpoison(&self.ibasso_cache).insert(key, cached);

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
            let hw_volume = Self::query_ibasso_section(&ch, 1, 0x10, 350)
                .ok()
                .filter(|r| r.len() >= 7 && r[6] <= 100)
                .map(|r| i32::from(r[6]));

            let mut extra_values = BTreeMap::new();
            if let Some(v) = hw_volume {
                extra_values.insert("hw_volume".to_string(), v);
            }
            extra_values.insert(
                "ibasso_spdif".to_string(),
                i32::from(cached.spdif_mode != 0),
            );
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
                mic_gain_db: None,
                led_enabled: None,
                dre_enabled,
                depop_enabled: None,
                extra_values,
                dual_channel_peq: false,
                bands_right: Vec::new(),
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

        let dac_filter = if caps.has_dac_filter {
            Self::query_with_retry(
                &mut ch,
                path,
                &[READ, CMD_DAC_FILTER, END],
                CMD_DAC_FILTER,
                350,
            )
            .ok()
            .and_then(|rx| decode_dac_filter(rx[4]))
        } else {
            None
        };

        let gain_mode = if caps.has_gain_mode {
            Self::query_with_retry(
                &mut ch,
                path,
                &[READ, CMD_GAIN_MODE, END],
                CMD_GAIN_MODE,
                350,
            )
            .ok()
            .map(|rx| {
                if rx[4] == 1 {
                    GainMode::High
                } else {
                    GainMode::Low
                }
            })
        } else {
            None
        };

        let is_space = self.is_space(path);

        // Generic WalkPlay 0x1D: 0 = Class H, 1 = Class AB (verified on peq.szwalkplay.com & TP35 Pro).
        // TANCHJIM SPACE II/PRO/PRO AT (Space2Command): 0 = Class AB, 1 = Class H.
        let dac_work_mode = if caps.has_dac_work_mode {
            Self::query_with_retry(
                &mut ch,
                path,
                &[READ, CMD_DAC_WORK_MODE, END],
                CMD_DAC_WORK_MODE,
                350,
            )
            .ok()
            .map(|rx| decode_dac_work_mode(rx[4], is_space))
        } else {
            None
        };

        let dac_balance = if caps.has_dac_balance {
            let ch0 = Self::query_with_retry(
                &mut ch,
                path,
                &[READ, CMD_DAC_BALANCE, 0x02, 0x00, END],
                CMD_DAC_BALANCE,
                350,
            )
            .ok();
            let ch1 = Self::query_with_retry(
                &mut ch,
                path,
                &[READ, CMD_DAC_BALANCE, 0x02, 0x01, END],
                CMD_DAC_BALANCE,
                350,
            )
            .ok();
            match (ch0, ch1) {
                (Some(r0), Some(r1)) => {
                    let bal = (r0[6] as i16 - r1[6] as i16).clamp(-127, 127) as i8;
                    Some(bal)
                }
                _ => None,
            }
        } else {
            None
        };

        let mic_gain_db = if caps.has_mic_gain {
            Self::query_with_retry(&mut ch, path, &[READ, CMD_MIC_GAIN, END], CMD_MIC_GAIN, 350)
                .ok()
                .map(|rx| decode_mic_gain(&rx))
        } else {
            None
        };
        let ttgk_adc_gain = if self.is_tanchjim_ttgk(path) {
            Self::query_with_retry(&mut ch, path, &[READ, CMD_MIC_GAIN, END], CMD_MIC_GAIN, 350)
                .ok()
                .map(|rx| decode_ttgk_adc_gain(&rx))
        } else {
            None
        };

        let led_enabled = if caps.has_led_switch {
            Self::query_on_channel(&ch, &[READ, CMD_LED_SWITCH, END], CMD_LED_SWITCH, 220)
                .ok()
                .map(|rx| rx[4] != 0)
        } else {
            None
        };

        let dre_enabled = if caps.has_dre_switch {
            Self::query_on_channel(&ch, &[READ, CMD_DRE, END], CMD_DRE, 220)
                .ok()
                .map(|rx| decode_dre_enabled(rx[4]))
        } else {
            None
        };

        let mut bands = Vec::with_capacity(caps.peq_bands as usize);
        let mut bands_read_complete = true;
        let scheme = self.scheme_for(path);
        for i in 0..caps.peq_bands {
            let fallback = DEFAULT_BAND_FREQS[i as usize % DEFAULT_BAND_FREQS.len()];
            match Self::query_with_retry(
                &mut ch,
                path,
                &[READ, CMD_PEQ_VALUES, 0x00, 0x00, i, END],
                CMD_PEQ_VALUES,
                450,
            ) {
                Ok(rx) => bands.push(parse_peq_band_packet_for_scheme(i, &rx, fallback, scheme)),
                Err(_) => {
                    bands_read_complete = false;
                    bands.push(default_peq_band(i, fallback));
                }
            }
        }
        let pk_only = self.is_space_pro(path);
        let allow_lp_hp = self.is_tp35_pro(path);
        for band in &mut bands {
            band.filter_type =
                constrain_model_filter_type(pk_only, scheme, allow_lp_hp, band.filter_type);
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
            let skey = self.stash_key_for(path);
            let existing = lock_unpoison(&self.bypass_stash).get(&skey).cloned();
            let was_muted = existing.as_ref().map(|e| e.muted).unwrap_or(false);
            let cached = existing.map(|e| (e.global_gain_db, e.bands));
            let mode = if self.is_tanchjim_ttgk(path) {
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

        let peq_enabled = readback.peq_enabled;
        let global_gain_db = readback.global_gain_db;
        let bands = std::mem::take(&mut readback.bands);

        let mut extra_values = BTreeMap::new();
        let volume_cmd = device_volume_command(is_space);
        let volume_max = device_volume_max(is_space);
        if caps
            .extra_controls
            .iter()
            .any(|control| control.key == "hw_volume")
        {
            if let Ok(rx) = Self::query_on_channel(&ch, &[READ, volume_cmd, END], volume_cmd, 200) {
                if rx.len() >= 5 && i32::from(rx[4]) <= volume_max {
                    extra_values.insert("hw_volume".to_string(), i32::from(rx[4]));
                }
            }
        }
        if let Some(value) = ttgk_adc_gain {
            extra_values.insert("ttgk_adc_gain".to_string(), value);
        }
        if mic_gain_db.is_some() {
            if let Ok(rx) = Self::query_with_retry(
                &mut ch,
                path,
                &[READ, CMD_MIC_DENOISE, END],
                CMD_MIC_DENOISE,
                220,
            ) {
                extra_values.insert("walkplay_denoise".to_string(), i32::from(rx[4] != 0));
            }
        }

        Ok(HardwareState {
            firmware_version,
            peq_slot: if peq_slot == 0 { 1 } else { peq_slot },
            peq_enabled,
            global_gain_db,
            bands,
            gain_mode,
            dac_filter,
            dac_work_mode,
            dac_balance,
            mic_gain_db,
            led_enabled,
            dre_enabled,
            depop_enabled: None,
            extra_values,
            dual_channel_peq: false,
            bands_right: Vec::new(),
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
            if self.is_ibasso(path) {
                return None;
            }
            self.wait_settle(path);
            let mut ch = crate::drivers::win_hid::HidChannel::open(path).ok()?;
            let is_space = self.is_space(path);
            let mut patch = HardwareControlsPatch::default();

            if caps.has_dac_filter {
                patch.dac_filter =
                    Self::query_on_channel(&ch, &[READ, CMD_DAC_FILTER, END], CMD_DAC_FILTER, 250)
                        .ok()
                        .and_then(|rx| decode_dac_filter(rx[4]));
            }
            if caps.has_gain_mode {
                patch.gain_mode =
                    Self::query_on_channel(&ch, &[READ, CMD_GAIN_MODE, END], CMD_GAIN_MODE, 250)
                        .ok()
                        .map(|rx| {
                            if rx[4] == 1 {
                                GainMode::High
                            } else {
                                GainMode::Low
                            }
                        });
            }
            if caps.has_dac_work_mode {
                patch.dac_work_mode = Self::query_on_channel(
                    &ch,
                    &[READ, CMD_DAC_WORK_MODE, END],
                    CMD_DAC_WORK_MODE,
                    250,
                )
                .ok()
                .map(|rx| decode_dac_work_mode(rx[4], is_space));
            }
            if caps.has_dac_balance {
                let ch0 = Self::query_on_channel(
                    &ch,
                    &[READ, CMD_DAC_BALANCE, 0x02, 0x00, END],
                    CMD_DAC_BALANCE,
                    250,
                )
                .ok();
                let ch1 = Self::query_on_channel(
                    &ch,
                    &[READ, CMD_DAC_BALANCE, 0x02, 0x01, END],
                    CMD_DAC_BALANCE,
                    250,
                )
                .ok();
                if let (Some(r0), Some(r1)) = (ch0, ch1) {
                    patch.dac_balance = Some((r0[6] as i16 - r1[6] as i16).clamp(-127, 127) as i8);
                }
            }
            if caps.has_mic_gain {
                patch.mic_gain_db =
                    Self::query_on_channel(&ch, &[READ, CMD_MIC_GAIN, END], CMD_MIC_GAIN, 250)
                        .ok()
                        .map(|rx| decode_mic_gain(&rx));
            }
            if caps.has_led_switch {
                patch.led_enabled =
                    Self::query_on_channel(&ch, &[READ, CMD_LED_SWITCH, END], CMD_LED_SWITCH, 250)
                        .ok()
                        .map(|rx| rx[4] != 0);
            }
            if caps.has_dre_switch {
                patch.dre_enabled =
                    Self::query_on_channel(&ch, &[READ, CMD_DRE, END], CMD_DRE, 250)
                        .ok()
                        .map(|rx| decode_dre_enabled(rx[4]));
            }
            if self.is_tanchjim_ttgk(path) {
                if let Ok(rx) = Self::query_with_retry(
                    &mut ch,
                    path,
                    &[READ, CMD_MIC_GAIN, END],
                    CMD_MIC_GAIN,
                    250,
                ) {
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
                let volume_cmd = device_volume_command(is_space);
                if let Ok(rx) =
                    Self::query_with_retry(&mut ch, path, &[READ, volume_cmd, END], volume_cmd, 300)
                {
                    if rx.len() >= 5 && i32::from(rx[4]) <= device_volume_max(is_space) {
                        patch
                            .extra_values
                            .insert("hw_volume".to_string(), i32::from(rx[4]));
                    }
                }
            }
            if patch.mic_gain_db.is_some() {
                if let Ok(rx) = Self::query_with_retry(
                    &mut ch,
                    path,
                    &[READ, CMD_MIC_DENOISE, END],
                    CMD_MIC_DENOISE,
                    250,
                ) {
                    patch
                        .extra_values
                        .insert("walkplay_denoise".to_string(), i32::from(rx[4] != 0));
                }
            }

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
        let target_slot = slot.clamp(7, 9);
        let key = path.to_ascii_lowercase();
        let mut c = lock_unpoison(&self.ibasso_cache)
            .get(&key)
            .copied()
            .unwrap_or_default();
        c.eq_index = target_slot + 1; // 8..=10
        self.wait_settle(path);
        let pkt = build_ibasso_a_sec20(c.filter, c.eq_index, c.dre_status);
        Self::send_only(path, &pkt)?;
        lock_unpoison(&self.ibasso_cache).insert(key, c);
        thread::sleep(Duration::from_millis(40));
        Ok(())
    }

    fn set_peq_enabled(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        if self.is_ibasso(path) {
            let key = path.to_ascii_lowercase();
            let mut c = lock_unpoison(&self.ibasso_cache)
                .get(&key)
                .copied()
                .unwrap_or_default();
            c.eq_index = if enabled {
                if (7..=9).contains(&slot) {
                    slot + 1
                } else {
                    8
                }
            } else {
                0
            };
            self.wait_settle(path);
            let pkt = build_ibasso_a_sec20(c.filter, c.eq_index, c.dre_status);
            Self::send_only(path, &pkt)?;
            lock_unpoison(&self.ibasso_cache).insert(key, c);
            return Ok(());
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
            let key = path.to_ascii_lowercase();
            let mut c = lock_unpoison(&self.ibasso_cache)
                .get(&key)
                .copied()
                .unwrap_or_default();
            c.gain = crate::drivers::ibasso::encode_ibasso_gain(mode);
            self.wait_settle(path);
            let pkt = build_ibasso_a_sec30(c.spdif_mode, c.balance_raw, c.gain);
            Self::send_only(path, &pkt)?;
            lock_unpoison(&self.ibasso_cache).insert(key, c);
            return Ok(());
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
            let key = path.to_ascii_lowercase();
            let mut c = lock_unpoison(&self.ibasso_cache)
                .get(&key)
                .copied()
                .unwrap_or_default();
            c.filter = crate::drivers::ibasso::encode_ibasso_filter(filter);
            self.wait_settle(path);
            let pkt = build_ibasso_a_sec20(c.filter, c.eq_index, c.dre_status);
            Self::send_only(path, &pkt)?;
            lock_unpoison(&self.ibasso_cache).insert(key, c);
            return Ok(());
        }
        self.wait_settle(path);
        let code = encode_dac_filter(filter);
        Self::send_only(path, &[WRITE, CMD_DAC_FILTER, 0x01, code])?;
        self.mark_busy(path);
        Ok(())
    }

    fn set_dac_work_mode(&self, path: &str, mode: DacWorkMode) -> Result<(), String> {
        if self.is_ibasso(path) {
            let key = path.to_ascii_lowercase();
            let mut c = lock_unpoison(&self.ibasso_cache)
                .get(&key)
                .copied()
                .unwrap_or_default();
            c.amp_mode = encode_ibasso_a_amp_mode(mode);
            self.wait_settle(path);
            let pkt =
                build_ibasso_a_sec50(c.uac_version, c.amp_mode, c.mic_mode, c.theme, c.brightness);
            Self::send_only(path, &pkt)?;
            lock_unpoison(&self.ibasso_cache).insert(key, c);
            return Ok(());
        }
        self.wait_settle(path);
        let code = encode_dac_work_mode(mode, self.is_space(path));
        Self::send_only(path, &[WRITE, CMD_DAC_WORK_MODE, 0x01, code])?;
        self.mark_busy(path);
        Ok(())
    }

    fn set_dac_balance(&self, path: &str, balance: i8) -> Result<(), String> {
        if self.is_ibasso(path) {
            let key = path.to_ascii_lowercase();
            let mut c = lock_unpoison(&self.ibasso_cache)
                .get(&key)
                .copied()
                .unwrap_or_default();
            c.balance_raw = encode_ibasso_a_balance(balance);
            self.wait_settle(path);
            let pkt = build_ibasso_a_sec30(c.spdif_mode, c.balance_raw, c.gain);
            Self::send_only(path, &pkt)?;
            lock_unpoison(&self.ibasso_cache).insert(key, c);
            return Ok(());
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
            let key = path.to_ascii_lowercase();
            let mut c = lock_unpoison(&self.ibasso_cache)
                .get(&key)
                .copied()
                .unwrap_or_default();
            c.dre_status = u8::from(enabled);
            self.wait_settle(path);
            let pkt = build_ibasso_a_sec20(c.filter, c.eq_index, c.dre_status);
            Self::send_only(path, &pkt)?;
            lock_unpoison(&self.ibasso_cache).insert(key, c);
            return Ok(());
        }
        if !self.is_space(path) {
            return Err("当前设备不支持硬件 DRE 开关".to_string());
        }
        self.wait_settle(path);
        Self::send_only(path, &[WRITE, CMD_DRE, 0x01, encode_dre_enabled(enabled)])
    }

    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        if self.is_ibasso(path) {
            let map_key = path.to_ascii_lowercase();
            let mut c = lock_unpoison(&self.ibasso_cache)
                .get(&map_key)
                .copied()
                .unwrap_or_default();
            match key {
                "hw_volume" => {
                    let v = value.clamp(0, 100) as u8;
                    self.wait_settle(path);
                    let pkt = build_ibasso_a_sec10(v);
                    return Self::send_only(path, &pkt);
                }
                "ibasso_spdif" => {
                    c.spdif_mode = u8::from(value != 0);
                    self.wait_settle(path);
                    let pkt = build_ibasso_a_sec30(c.spdif_mode, c.balance_raw, c.gain);
                    Self::send_only(path, &pkt)?;
                    lock_unpoison(&self.ibasso_cache).insert(map_key, c);
                    return Ok(());
                }
                "ibasso_mic" => {
                    c.mic_mode = u8::from(value != 0);
                    self.wait_settle(path);
                    let pkt = build_ibasso_a_sec50(
                        c.uac_version,
                        c.amp_mode,
                        c.mic_mode,
                        c.theme,
                        c.brightness,
                    );
                    Self::send_only(path, &pkt)?;
                    lock_unpoison(&self.ibasso_cache).insert(map_key, c);
                    return Ok(());
                }
                _ => return Err(format!("Unsupported iBasso extra control: {key}")),
            }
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

/// iBasso Family A (DC04 Ultra / Macchiato) Report 0x4B section packet builders (verified from ibasso_uac.js).
pub fn build_ibasso_a_read(cmd: u8, section: u8) -> [u8; 5] {
    [READ, 63, 8, cmd, section]
}

pub fn build_ibasso_a_sec10(volume: u8) -> [u8; 7] {
    let v = volume.min(100);
    [WRITE, 63, 8, 1, 16, v, v]
}

pub fn build_ibasso_a_sec20(filter: u8, eq_index: u8, dre_status: u8) -> [u8; 8] {
    [WRITE, 63, 8, 17, 32, filter, eq_index, dre_status]
}

pub fn build_ibasso_a_sec30(spdif_mode: u8, balance_raw: u8, gain: u8) -> [u8; 8] {
    [WRITE, 63, 8, 25, 48, spdif_mode, balance_raw, gain]
}

pub fn build_ibasso_a_sec50(
    uac_version: u8,
    amp_mode: u8,
    mic_mode: u8,
    theme: u8,
    brightness: u8,
) -> [u8; 10] {
    [
        WRITE,
        63,
        8,
        33,
        80,
        uac_version,
        amp_mode,
        mic_mode,
        theme,
        brightness,
    ]
}

pub fn encode_ibasso_a_balance(balance: i8) -> u8 {
    (balance.clamp(-IBASSO_A_BALANCE_CENTER, IBASSO_A_BALANCE_CENTER) + IBASSO_A_BALANCE_CENTER)
        as u8
}

pub fn decode_ibasso_a_balance(raw: u8) -> i8 {
    (raw.min(6) as i8) - IBASSO_A_BALANCE_CENTER
}

pub fn encode_ibasso_a_amp_mode(mode: DacWorkMode) -> u8 {
    match mode {
        DacWorkMode::ClassH => 0,
        DacWorkMode::ClassAB => 1,
    }
}

pub fn decode_ibasso_a_amp_mode(raw: u8) -> DacWorkMode {
    if raw == 1 {
        DacWorkMode::ClassAB
    } else {
        DacWorkMode::ClassH
    }
}

/// Encodes Tanchjim SPACE `CMD_DRE (0x32)` byte (`Space2Command.setDreEnableCommand`):
/// reverse logic — `0x00 = ON`, `0x01 = OFF`.
fn encode_dre_enabled(enabled: bool) -> u8 {
    if enabled {
        0x00
    } else {
        0x01
    }
}

/// Decodes Tanchjim SPACE `CMD_DRE (0x32)` response byte (`Space2Command.getDreEnable`):
/// `0x00 = ON`, `0x01 = OFF`.
fn decode_dre_enabled(byte: u8) -> bool {
    byte == 0x00
}

fn device_volume_command(is_space: bool) -> u8 {
    if is_space {
        CMD_SPACE_VOLUME
    } else {
        CMD_DEVICE_VOLUME
    }
}

fn device_volume_max(is_space: bool) -> i32 {
    if is_space {
        100
    } else {
        60
    }
}

/// Encodes `CMD_DAC_WORK_MODE (0x1D)` byte.
/// - TANCHJIM SPACE II/PRO/PRO AT (`Space2Command.dacOutputModeSettingCommand`): `0 = Class AB, 1 = Class H`
/// - Generic WalkPlay (`peq.szwalkplay.com` / TP35 Pro): `0 = Class H, 1 = Class AB`
fn encode_dac_work_mode(mode: DacWorkMode, is_space: bool) -> u8 {
    match (is_space, mode) {
        (true, DacWorkMode::ClassAB) | (false, DacWorkMode::ClassH) => 0,
        (true, DacWorkMode::ClassH) | (false, DacWorkMode::ClassAB) => 1,
    }
}

/// Decodes `CMD_DAC_WORK_MODE (0x1D)` response byte (`rx[4]`).
fn decode_dac_work_mode(byte: u8, is_space: bool) -> DacWorkMode {
    if is_space {
        if byte == 1 {
            DacWorkMode::ClassH
        } else {
            DacWorkMode::ClassAB
        }
    } else if byte == 1 {
        DacWorkMode::ClassAB
    } else {
        DacWorkMode::ClassH
    }
}

#[derive(Clone, Copy)]
enum EqReadbackMode {
    Tanchjim,
    WalkPlay,
}

struct EqReadback {
    peq_enabled: bool,
    global_gain_db: f32,
    bands: Vec<PeqBand>,
    still_muted: bool,
    new_cache: Option<(f32, Vec<PeqBand>)>,
}

/// True when the bands alone produce a flat response (all disabled, or only
/// zero-gain peak/shelf filters). A flat curve needs no preamp attenuation, so
/// legacy entries/hardware that still carry a negative preamp next to flat
/// bands are stale and get healed.
fn curve_is_flat_for_preamp(bands: &[PeqBand]) -> bool {
    bands.iter().all(|b| {
        !b.enabled
            || (matches!(
                b.filter_type,
                FilterType::PK | FilterType::LSQ | FilterType::HSQ
            ) && b.gain.abs() < 0.05)
    })
}

fn sanitize_cached_preamp(gain_db: f32, bands: &[PeqBand]) -> f32 {
    if curve_is_flat_for_preamp(bands) {
        0.0
    } else {
        gain_db
    }
}

/// Preamp to report when the hardware reads back flat bands. The hardware
/// preamp alone cannot distinguish a stale legacy cut from a deliberate manual
/// preamp on a flat curve, so trust the cached flat entry (0 after legacy
/// healing, or the user's manual value) and fall back to 0 dB.
fn flat_bands_readback_gain(cached: Option<&(f32, Vec<PeqBand>)>) -> f32 {
    match cached {
        Some((cached_gain, cached_bands)) if curve_is_flat_for_preamp(cached_bands) => *cached_gain,
        _ => 0.0,
    }
}

/// Reconciles hardware EQ readback with AudioFlow's curve-level mute state.
/// This function is pure: a readback must never write DAC gain or Flash state.
fn reconcile_eq_readback(
    mode: EqReadbackMode,
    was_muted: bool,
    cached: Option<(f32, Vec<PeqBand>)>,
    hw_slot_enabled: bool,
    read_gain_db: f32,
    read_bands: Vec<PeqBand>,
) -> EqReadback {
    let read_flat = curve_is_flat_for_preamp(&read_bands);
    if !read_flat {
        let new_cache = if read_bands.iter().any(|b| b.enabled) {
            Some((read_gain_db, read_bands.clone()))
        } else {
            None
        };
        return EqReadback {
            peq_enabled: true,
            global_gain_db: read_gain_db,
            bands: read_bands,
            still_muted: false,
            new_cache,
        };
    }

    let gain_db = flat_bands_readback_gain(cached.as_ref());
    if was_muted {
        let (global_gain_db, bands) = cached.unwrap_or((gain_db, read_bands));
        return EqReadback {
            peq_enabled: false,
            global_gain_db,
            bands,
            still_muted: true,
            new_cache: None,
        };
    }

    let cached_was_flat = cached
        .as_ref()
        .is_some_and(|(_, bands)| curve_is_flat_for_preamp(bands));
    if matches!(mode, EqReadbackMode::Tanchjim) && cached_was_flat {
        return EqReadback {
            peq_enabled: true,
            global_gain_db: gain_db,
            bands: read_bands,
            still_muted: false,
            new_cache: None,
        };
    }

    let new_cache = if read_bands.iter().any(|b| b.enabled) {
        Some((gain_db, read_bands.clone()))
    } else {
        None
    };
    let enabled = matches!(mode, EqReadbackMode::WalkPlay) && hw_slot_enabled;
    EqReadback {
        peq_enabled: enabled,
        global_gain_db: gain_db,
        bands: read_bands,
        still_muted: !enabled,
        new_cache,
    }
}

pub fn encode_dac_filter(f: DacFilter) -> u8 {
    match f {
        DacFilter::FastLL => 1,
        DacFilter::FastPC => 2,
        DacFilter::SlowLL => 3,
        DacFilter::SlowPC => 4,
        DacFilter::NonOS => 5,
    }
}

pub fn decode_dac_filter(b: u8) -> Option<DacFilter> {
    match b {
        1 => Some(DacFilter::FastLL),
        2 => Some(DacFilter::FastPC),
        3 => Some(DacFilter::SlowLL),
        4 => Some(DacFilter::SlowPC),
        5 => Some(DacFilter::NonOS),
        _ => None,
    }
}

pub fn encode_filter_type(t: FilterType) -> u8 {
    match t {
        FilterType::LSQ => 1,
        FilterType::PK => 2,
        FilterType::HSQ => 3,
        FilterType::LP => 4,
        FilterType::HP => 5,
    }
}

fn filter_types_for_scheme(scheme: Option<u8>, allow_lp_hp: bool) -> Vec<FilterType> {
    match scheme {
        Some(10) | Some(20) | Some(21) => vec![FilterType::PK],
        Some(11) => vec![
            FilterType::PK,
            FilterType::LSQ,
            FilterType::LP,
            FilterType::HP,
        ],
        Some(16) if allow_lp_hp => vec![
            FilterType::PK,
            FilterType::LSQ,
            FilterType::HSQ,
            FilterType::LP,
            FilterType::HP,
        ],
        Some(13) | Some(15) | Some(16) | Some(17) | Some(18) | Some(19) => {
            vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ]
        }
        _ => vec![
            FilterType::PK,
            FilterType::LSQ,
            FilterType::HSQ,
            FilterType::LP,
            FilterType::HP,
        ],
    }
}

fn constrain_model_filter_type(
    pk_only: bool,
    scheme: Option<u8>,
    allow_lp_hp: bool,
    t: FilterType,
) -> FilterType {
    if pk_only {
        FilterType::PK
    } else if filter_types_for_scheme(scheme, allow_lp_hp).contains(&t) {
        t
    } else {
        FilterType::PK
    }
}

pub fn decode_filter_type(b: u8) -> FilterType {
    match b {
        1 => FilterType::LSQ,
        2 => FilterType::PK,
        3 => FilterType::HSQ,
        4 => FilterType::LP,
        5 => FilterType::HP,
        _ => FilterType::PK,
    }
}

pub fn decode_global_gain(rx: &[u8; 64]) -> f32 {
    let v = rx[5] as i8;
    (v as f32).clamp(-12.0, 12.0)
}

pub fn encode_mic_gain(db: f32) -> (u8, u8) {
    let clamped = db.clamp(-15.0, 15.0);
    let raw: u16 = if (clamped - 15.0).abs() < 0.01 {
        32767
    } else if (clamped + 15.0).abs() < 0.01 {
        32769
    } else {
        let r = (clamped * (32767.0 / 15.0))
            .round()
            .clamp(-32767.0, 32767.0) as i32;
        if r < 0 {
            (r + 65536) as u16
        } else {
            r as u16
        }
    };
    ((raw & 0xFF) as u8, ((raw >> 8) & 0xFF) as u8)
}

fn ttgk_adc_gain_control() -> ExtraControlSpec {
    ExtraControlSpec::slider(
        "ttgk_adc_gain",
        "数字 ADC 增益",
        "Digital ADC Gain",
        TTGK_ADC_GAIN_MIN,
        TTGK_ADC_GAIN_MAX,
        1,
        1.0,
        "dB",
    )
}

fn build_ttgk_adc_gain_payload(value: i32) -> [u8; 5] {
    let raw = value.clamp(TTGK_ADC_GAIN_MIN, TTGK_ADC_GAIN_MAX) as i8 as u8;
    [WRITE, CMD_MIC_GAIN, 0x02, 0x00, raw]
}

fn decode_ttgk_adc_gain(rx: &[u8; 64]) -> i32 {
    i32::from(rx[5] as i8).clamp(TTGK_ADC_GAIN_MIN, TTGK_ADC_GAIN_MAX)
}

pub fn decode_mic_gain(rx: &[u8; 64]) -> f32 {
    let (lo, hi) = if rx[3] == 0x02 {
        (rx[4], rx[5])
    } else {
        (rx[3], rx[4])
    };
    let raw = u16::from_le_bytes([lo, hi]) as i16;
    let db = (raw as f32) * (15.0 / 32767.0);
    ((db * 2.0).round() / 2.0).clamp(-15.0, 15.0)
}

pub fn build_balance_packets(balance: i8) -> ([u8; 7], [u8; 7]) {
    if balance < 0 {
        let att = balance.unsigned_abs().min(127);
        (
            [WRITE, CMD_DAC_BALANCE, 0x04, 0x01, 0x00, att, 0x00],
            [WRITE, CMD_DAC_BALANCE, 0x04, 0x00, 0x00, 0x00, 0x00],
        )
    } else if balance > 0 {
        let att = (balance as u8).min(127);
        (
            [WRITE, CMD_DAC_BALANCE, 0x04, 0x01, 0x00, 0x00, 0x00],
            [WRITE, CMD_DAC_BALANCE, 0x04, 0x00, 0x00, att, 0x00],
        )
    } else {
        (
            [WRITE, CMD_DAC_BALANCE, 0x04, 0x01, 0x00, 0x00, 0x00],
            [WRITE, CMD_DAC_BALANCE, 0x04, 0x00, 0x00, 0x00, 0x00],
        )
    }
}

/// Produces a flat 0 dB PK unity-passthrough copy of `bands` for TANCHJIM SPACE EQ off.
/// Matches official `Space2Command.DEFAULT_EFFECT_EQ`: valid freq/Q + 0 dB PK generates unity
/// Q30 biquad (`b0 = 1.0`) rather than all-zero coefficients, preventing mute on SPACE firmware.
pub fn bypass_peq_bands(bands: &[PeqBand]) -> Vec<PeqBand> {
    bands
        .iter()
        .map(|b| PeqBand {
            index: b.index,
            enabled: true,
            filter_type: FilterType::PK,
            freq: b.freq.clamp(20.0, 20_000.0),
            gain: 0.0,
            q: if b.q >= 0.1 { b.q } else { 0.71 },
        })
        .collect()
}

/// Builds the non-SPACE WalkPlay `set_peq_enabled` payload (excluding Report ID 0x4B).
fn build_set_peq_enabled_payload(slot: u8, enabled: bool) -> [u8; 5] {
    let s = if enabled {
        if slot == 0 {
            1
        } else {
            slot
        }
    } else {
        0x00
    };
    [WRITE, CMD_FLASH_EQ, if enabled { 1 } else { 0 }, s, END]
}

/// Builds the `commit_peq_flash` payload (excluding Report ID 0x4B).
/// Safe persist: NEVER sends 0x05 (ERASE_FLASH) or 0x17 (RESTORE_FACTORY).
fn build_commit_peq_flash_payload(
    is_ibasso: bool,
    is_tanchjim_ttgk: bool,
    is_dsp_m: bool,
    enabled: bool,
) -> &'static [u8] {
    if is_ibasso {
        // §4.1: saveParametricEqualizer -> [0x4B, 1, 1, 4, 0, 0, 2]
        return &[WRITE, CMD_FLASH_EQ, 0x04, 0x00, 0x00, 0x02];
    }
    if is_dsp_m {
        // Official StarGate2Command.DSP_M_CMD_SAVE_REG: 4B 01 0A 04 00 00 FF FF
        return &[WRITE, CMD_TEMP_WRITE, 0x04, 0x00, 0x00, 0xFF, 0xFF];
    }
    if is_tanchjim_ttgk {
        // Official TANCHJIM CMD_SAVE_REG: 4B 01 01 00 00 (all-zero payload)
        return &[WRITE, CMD_FLASH_EQ, 0x00, 0x00, END];
    }
    // WalkPlay CB chips store only a single active EQ bank in Flash (no multi-slot Flash
    // banks; pkt[36] is an app-side eqTag). Per official peq.szwalkplay.com / devicePEQ
    // walkplayHidHandler.js, [WRITE, CMD_FLASH_EQ, 0x01, END] commits RAM to Flash while
    // keeping PEQ enabled, whereas [WRITE, CMD_FLASH_EQ, 0x00, 0x00, END] disables PEQ.
    if enabled {
        &[WRITE, CMD_FLASH_EQ, 0x01, END]
    } else {
        &[WRITE, CMD_FLASH_EQ, 0x00, 0x00, END]
    }
}

/// Official WalkPlay CB `resetDevice` tail after writing a flat 0 dB curve.
/// Kept in one place so the destructive erase/restore pair cannot be emitted by
/// ordinary persistence or live-preview paths.
const WALKPLAY_CB_FACTORY_RESET_PAYLOADS: &[&[u8]] = &[
    &[WRITE, CMD_ERASE_FLASH, END],
    &[WRITE, CMD_RESTORE_FACTORY, END],
    &[WRITE, CMD_TEMP_WRITE, 0x04, 0x00, 0x00, 0xFF, 0xFF, END],
    &[WRITE, CMD_FLASH_EQ, END],
    &[WRITE, CMD_MIC_GAIN, 0x02, 0x80, 0x00],
];

fn scheme11_q_ratio(freq_raw: f64, filter_type: FilterType) -> f64 {
    if !matches!(
        filter_type,
        FilterType::PK | FilterType::LSQ | FilterType::HSQ
    ) {
        return 1.0;
    }
    let x = (freq_raw / SCHEME11_Q_DESIGN_FS).clamp(0.0, 0.5 - 1e-9);
    (std::f64::consts::PI * x).cos()
}

fn scheme11_q_for_write(q: f64, freq_to_send: f64, filter_type: FilterType) -> f64 {
    let ratio = scheme11_q_ratio(freq_to_send, filter_type);
    (q / ratio).clamp(0.1, SCHEME11_WIRE_Q_MAX)
}

fn scheme11_freq_for_write(freq: f32) -> f64 {
    (freq as f64 / SCHEME11_FREQ_FACTOR).clamp(20.0, 20_000.0)
}

fn scheme11_freq_from_read(freq_raw: u16) -> f64 {
    (freq_raw as f64 * SCHEME11_FREQ_FACTOR).clamp(20.0, 20_000.0)
}

pub fn parse_peq_band_packet_for_scheme(
    index: u8,
    rx: &[u8; 64],
    fallback_freq: f32,
    scheme: Option<u8>,
) -> PeqBand {
    let freq_raw = u16::from_le_bytes([rx[28], rx[29]]);
    let q_raw = u16::from_le_bytes([rx[30], rx[31]]);
    let gain_raw = i16::from_le_bytes([rx[32], rx[33]]);
    let filter_type = decode_filter_type(rx[34]);

    if freq_raw == 0xFFFF || freq_raw == 0 || q_raw == 0 {
        return PeqBand {
            filter_type,
            ..default_peq_band(index, fallback_freq)
        };
    }

    let q_stored = (((q_raw as f64 / 256.0) * 100.0).round() / 100.0) as f32;
    let q = if scheme == Some(11) {
        (q_stored as f64 * scheme11_q_ratio(freq_raw as f64, filter_type)) as f32
    } else {
        q_stored
    };
    let freq = if scheme == Some(11) {
        scheme11_freq_from_read(freq_raw) as f32
    } else {
        freq_raw as f32
    };
    let gain = ((gain_raw as f32 / 256.0) * 100.0).round() / 100.0;
    PeqBand {
        index,
        enabled: true,
        filter_type,
        freq: freq.clamp(20.0, 20000.0),
        gain: gain.clamp(-10.0, 10.0),
        q: q.clamp(0.1, 16.0),
    }
}

pub fn compute_walkplay_biquad(freq: f64, gain_db: f64, q: f64, ftype: FilterType) -> [u8; 20] {
    encode_biquad_q30_le(compute_biquad_q30(freq, gain_db, q, ftype, 96_000.0))
}

/// Builds an iBasso Family A (DC04 Ultra / Macchiato) plaintext PEQ payload (excluding Report ID 0x4B).
/// Wire layout with Report ID: `[0]=0x4B [1]=1 [2]=9 [3]=31 [4]=slot [5]=band [28..29]=freq [30..31]=Q*256 [32..33]=gain*256 [34]=type [35]=totalGain`.
pub fn build_ibasso_peq_write_packet(band: &PeqBand, slot: u8, global_gain_db: f32) -> Vec<u8> {
    let mut pkt = vec![0u8; 35]; // payload indices 0..34 map to report bytes 1..35
    pkt[0] = WRITE;
    pkt[1] = CMD_PEQ_VALUES;
    pkt[2] = 31;
    pkt[3] = slot;
    pkt[4] = band.index;

    let freq = band.freq.round().clamp(20.0, 20_000.0) as u16;
    let q_raw = (band.q.clamp(0.1, 16.0) * 256.0).round() as u16;
    let gain_raw = (band.gain.clamp(-12.0, 12.0) * 256.0).round() as i16;
    let ftype = if !band.enabled {
        0u8 // DISABLE
    } else {
        encode_filter_type(band.filter_type)
    };
    let preamp = global_gain_db.round().clamp(-12.0, 12.0) as i8;

    pkt[27..29].copy_from_slice(&freq.to_le_bytes());
    pkt[29..31].copy_from_slice(&q_raw.to_le_bytes());
    pkt[31..33].copy_from_slice(&gain_raw.to_le_bytes());
    pkt[33] = ftype;
    pkt[34] = preamp as u8;
    pkt
}

pub fn parse_ibasso_band_packet(index: u8, rx: &[u8; 64], fallback_freq: f32) -> PeqBand {
    let freq_raw = u16::from_le_bytes([rx[28], rx[29]]);
    let q_raw = u16::from_le_bytes([rx[30], rx[31]]);
    let gain_raw = i16::from_le_bytes([rx[32], rx[33]]);
    let ftype_raw = rx[34];

    if ftype_raw == 0 || freq_raw == 0xFFFF || freq_raw == 0 || q_raw == 0 {
        return default_peq_band(index, fallback_freq);
    }

    let q = ((q_raw as f32 / 256.0) * 100.0).round() / 100.0;
    let gain = ((gain_raw as f32 / 256.0) * 100.0).round() / 100.0;
    PeqBand {
        index,
        enabled: true,
        filter_type: decode_filter_type(ftype_raw),
        freq: (freq_raw as f32).clamp(20.0, 20_000.0),
        gain: gain.clamp(-12.0, 12.0),
        q: q.clamp(0.1, 16.0),
    }
}

pub fn build_peq_write_packet_for_scheme(band: &PeqBand, slot: u8, scheme: Option<u8>) -> Vec<u8> {
    build_peq_write_packet_for_scheme_with_q_limit(band, slot, scheme, DEFAULT_Q_MAX)
}

fn build_peq_write_packet_for_scheme_with_q_limit(
    band: &PeqBand,
    slot: u8,
    scheme: Option<u8>,
    requested_q_max: f64,
) -> Vec<u8> {
    let mut pkt = Vec::with_capacity(37);
    pkt.extend_from_slice(&[WRITE, CMD_PEQ_VALUES, 0x18, 0x00, band.index, 0x00, 0x00]);

    if !band.enabled {
        // Emit unity Q30 passthrough (b0 = 2^30) + valid freq/Q + 0 dB PK instead of all-zero
        // biquads so disabling an individual band never mutes SPACE/TTGK firmware.
        let q_requested = if band.q >= 0.1 {
            band.q.clamp(0.1, requested_q_max as f32)
        } else {
            0.71
        };
        let (freq, q) = if scheme == Some(11) {
            let freq_send = scheme11_freq_for_write(band.freq);
            (
                freq_send.round().clamp(20.0, 20000.0),
                scheme11_q_for_write(q_requested as f64, freq_send, FilterType::PK),
            )
        } else {
            (
                band.freq.round().clamp(20.0, 20000.0) as f64,
                q_requested as f64,
            )
        };
        pkt.extend_from_slice(&encode_biquad_q30_le([1_073_741_824, 0, 0, 0, 0]));
        pkt.extend_from_slice(&(freq as u16).to_le_bytes());
        pkt.extend_from_slice(&((q * 256.0).round() as u16).to_le_bytes());
        pkt.extend_from_slice(&0i16.to_le_bytes());
        pkt.push(encode_filter_type(FilterType::PK));
    } else {
        let gain = band.gain.clamp(-10.0, 10.0);
        let q_requested = band.q.clamp(0.1, requested_q_max as f32) as f64;
        let (freq_send, q_send) = if scheme == Some(11) {
            let freq_send = scheme11_freq_for_write(band.freq);
            (
                freq_send,
                scheme11_q_for_write(q_requested, freq_send, band.filter_type),
            )
        } else {
            (band.freq.round().clamp(20.0, 20000.0) as f64, q_requested)
        };
        let biquad = compute_walkplay_biquad(freq_send, gain as f64, q_send, band.filter_type);
        let freq_wire = freq_send.round().clamp(20.0, 20000.0);
        pkt.extend_from_slice(&biquad);
        pkt.extend_from_slice(&(freq_wire as u16).to_le_bytes());
        pkt.extend_from_slice(&((q_send * 256.0).round() as u16).to_le_bytes());
        pkt.extend_from_slice(&((gain * 256.0).round() as i16).to_le_bytes());
        pkt.push(encode_filter_type(band.filter_type));
    }

    pkt.push(0x00);
    pkt.push(slot);
    pkt.push(END);
    pkt
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_pk_biquad_is_unity() {
        let b = compute_walkplay_biquad(1000.0, 0.0, 0.75, FilterType::PK);
        let b0 = i32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let b1 = i32::from_le_bytes([b[4], b[5], b[6], b[7]]);
        let neg_a1 = i32::from_le_bytes([b[12], b[13], b[14], b[15]]);
        assert_eq!(b0, 1_073_741_824);
        assert_eq!(b1, -neg_a1);
    }

    #[test]
    fn peq_packet_roundtrip_matches_tp35_probe() {
        let mut rx = [0u8; 64];
        rx[28] = 0xE8;
        rx[29] = 0x03;
        rx[30] = 0xC0;
        rx[31] = 0x00;
        rx[32] = 0x00;
        rx[33] = 0x00;
        rx[34] = 0x02;
        let parsed = parse_peq_band_packet_for_scheme(5, &rx, 1000.0, None);
        assert!(parsed.enabled);
        assert_eq!(parsed.freq, 1000.0);
        assert!((parsed.q - 0.75).abs() < 0.01);
        assert!((parsed.gain - 0.0).abs() < 0.01);
        assert_eq!(parsed.filter_type, FilterType::PK);

        let pkt = build_peq_write_packet_for_scheme(&parsed, 1, None);
        assert_eq!(pkt.len(), 37);
        assert_eq!(&pkt[27..34], &[0xE8, 0x03, 0xC0, 0x00, 0x00, 0x00, 0x02]);
    }

    #[test]
    fn scheme11_write_applies_frequency_and_peak_q_compensation() {
        let band = PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 12_000.0,
            gain: 6.0,
            q: 2.0,
        };
        let pkt = build_peq_write_packet_for_scheme(&band, 101, Some(11));
        let wire_freq = u16::from_le_bytes([pkt[27], pkt[28]]);
        let wire_q = u16::from_le_bytes([pkt[29], pkt[30]]) as f64 / 256.0;
        let freq_send = 12_000.0 / SCHEME11_FREQ_FACTOR;
        let ratio = (std::f64::consts::PI * (freq_send / SCHEME11_Q_DESIGN_FS)).cos();
        let expected_q = 2.0 / ratio;

        assert_eq!(wire_freq, 12_276);
        assert!((wire_q - expected_q).abs() < 0.02);
        assert!(wire_q > 2.5);
        assert_eq!(
            &pkt[7..27],
            &compute_walkplay_biquad(freq_send, 6.0, expected_q, FilterType::PK)
        );
    }

    #[test]
    fn tanchjim_q_limit_is_applied_before_scheme11_compensation() {
        let band = PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 12_000.0,
            gain: 6.0,
            q: 8.0,
        };
        let pkt = build_peq_write_packet_for_scheme_with_q_limit(
            &band,
            101,
            Some(11),
            TANCHJIM_TTGK_Q_MAX,
        );
        let wire_q = u16::from_le_bytes([pkt[29], pkt[30]]) as f64 / 256.0;
        let freq_send = 12_000.0 / SCHEME11_FREQ_FACTOR;
        let expected_q = 5.0 / scheme11_q_ratio(freq_send, FilterType::PK);

        assert!((wire_q - expected_q).abs() < 0.02);
        assert!(wire_q > 6.5);
    }

    #[test]
    fn tanchjim_q_limit_also_applies_to_non_compensated_schemes() {
        let band = PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 1_000.0,
            gain: 0.0,
            q: 8.0,
        };
        let pkt =
            build_peq_write_packet_for_scheme_with_q_limit(&band, 1, Some(16), TANCHJIM_TTGK_Q_MAX);
        assert_eq!(u16::from_le_bytes([pkt[29], pkt[30]]), 1_280);
    }

    #[test]
    fn scheme11_lowpass_compensates_frequency_but_not_q() {
        let band = PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::LP,
            freq: 8_000.0,
            gain: 0.0,
            q: 2.0,
        };
        let pkt = build_peq_write_packet_for_scheme(&band, 101, Some(11));
        assert_eq!(u16::from_le_bytes([pkt[27], pkt[28]]), 8_184);
        assert_eq!(u16::from_le_bytes([pkt[29], pkt[30]]), 512);
    }

    #[test]
    fn scheme11_read_undoes_compensation_for_roundtrip() {
        let original = PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 12_000.0,
            gain: 6.0,
            q: 2.0,
        };
        let pkt = build_peq_write_packet_for_scheme(&original, 101, Some(11));
        let mut rx = [0u8; 64];
        rx[0] = REPORT_ID;
        rx[1..1 + pkt.len()].copy_from_slice(&pkt);

        let raw = parse_peq_band_packet_for_scheme(0, &rx, 1_000.0, None);
        assert_eq!(raw.freq, 12_276.0);
        assert!((raw.q - 2.83).abs() < 0.02);

        let corrected = parse_peq_band_packet_for_scheme(0, &rx, 1_000.0, Some(11));
        assert!((corrected.freq - 12_000.0).abs() < 0.5);
        assert!((corrected.q - 2.0).abs() < 0.03);
        assert_eq!(corrected.gain, 6.0);
    }

    #[test]
    fn scheme11_probe_exposes_ls_lp_hp_without_high_shelf() {
        let driver = WalkPlayDriver::new();
        let hid = HidDeviceInfo {
            path: "hid://scheme11_tp13".into(),
            transport: crate::drivers::TransportKind::Hid,
            vid: 0x3302,
            pid: 0x13D4,
            version: 0,
            manufacturer: Some("WalkPlay".into()),
            product: Some("EPZ TP13".into()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0xFF00,
            usage: 1,
            input_report_len: 64,
            output_report_len: 64,
            feature_report_len: 0,
            input_report_ids: vec![REPORT_ID],
            output_report_ids: vec![REPORT_ID],
        };
        let caps = driver.probe(&hid).expect("Scheme 11 probe");
        assert_eq!(caps.peq_bands, 8);
        assert_eq!(
            caps.filter_types,
            vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::LP,
                FilterType::HP
            ]
        );
        assert_eq!(driver.scheme_for(&hid.path), Some(11));
        assert_eq!(caps.peq_q_max, Some(10.0));
        assert!(caps.has_dac_filter);
        assert!(caps.has_dac_work_mode);
        assert!(caps.has_dac_balance);
        assert!(caps.has_mic_gain);
        assert!(caps.has_led_switch);
        assert_eq!(caps.extra_controls.len(), 2);
    }

    #[test]
    fn tanchjim_ttgk_probe_exposes_official_q_limit() {
        let driver = WalkPlayDriver::new();
        let hid = HidDeviceInfo {
            path: "hid://tanchjim_ola_ii".into(),
            transport: crate::drivers::TransportKind::Hid,
            vid: 0x3302,
            pid: 0xC20C,
            version: 0,
            manufacturer: Some("TANCHJIM".into()),
            product: Some("TANCHJIM-OLA II DSP".into()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0xFF00,
            usage: 1,
            input_report_len: 64,
            output_report_len: 64,
            feature_report_len: 0,
            input_report_ids: vec![REPORT_ID],
            output_report_ids: vec![REPORT_ID],
        };
        let caps = driver.probe(&hid).expect("Tanchjim Scheme 11 probe");

        assert_eq!(driver.scheme_for(&hid.path), Some(11));
        assert_eq!(caps.peq_q_max, Some(5.0));
        assert!(driver.is_tanchjim_ttgk(&hid.path));
    }

    #[test]
    fn tanchjim_space_pro_is_peak_only_but_space_pro_at_keeps_full_types() {
        let make_hid = |path: &str, pid: u16, product: &str| HidDeviceInfo {
            path: path.into(),
            transport: crate::drivers::TransportKind::Hid,
            vid: 0x3302,
            pid,
            version: 0,
            manufacturer: Some("TANCHJIM".into()),
            product: Some(product.into()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0xFF00,
            usage: 1,
            input_report_len: 64,
            output_report_len: 64,
            feature_report_len: 0,
            input_report_ids: vec![REPORT_ID],
            output_report_ids: vec![REPORT_ID],
        };
        let driver = WalkPlayDriver::new();
        let pro = make_hid(
            "hid://tanchjim_space_pro",
            TANCHJIM_SPACE_PRO_PID,
            "TANCHJIM-SPACE PRO",
        );
        let pro_at = make_hid(
            "hid://tanchjim_space_pro_at",
            0x4307,
            "TANCHJIM-SPACE PRO AT",
        );
        let stargate = make_hid("hid://tanchjim_stargate_ii", 0x43D4, "TANCHJIM-STARGATE II");

        let pro_caps = driver.probe(&pro).expect("SPACE PRO capabilities");
        let pro_at_caps = driver.probe(&pro_at).expect("SPACE PRO AT capabilities");
        let stargate_caps = driver.probe(&stargate).expect("STARGATE II capabilities");

        assert_eq!(pro_caps.filter_types, vec![FilterType::PK]);
        assert!(driver.is_space_pro(&pro.path));
        assert!(!driver.is_space_pro(&pro_at.path));
        assert_eq!(
            pro_at_caps.filter_types,
            vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ]
        );
        assert!(pro_at_caps.filter_types.contains(&FilterType::LSQ));
        assert_eq!(
            constrain_model_filter_type(true, Some(16), true, FilterType::LSQ),
            FilterType::PK
        );
        assert_eq!(
            constrain_model_filter_type(false, Some(16), false, FilterType::LSQ),
            FilterType::LSQ
        );
        assert!(pro_at_caps.has_dac_filter);
        assert!(pro_at_caps.has_dac_work_mode);
        assert!(pro_at_caps.has_dac_balance);
        assert!(pro_at_caps.has_dre_switch);
        assert!(!pro_at_caps.has_mic_gain);
        assert!(!pro_at_caps.has_led_switch);
        assert_eq!(pro_at_caps.extra_controls.len(), 2);
        assert_eq!(pro_at_caps.extra_controls[0].key, "hw_volume");
        assert_eq!(pro_at_caps.extra_controls[1].key, "ttgk_adc_gain");

        assert!(stargate_caps.has_global_gain);
        assert!(!stargate_caps.has_dac_filter);
        assert!(!stargate_caps.has_dac_work_mode);
        assert!(!stargate_caps.has_dac_balance);
        assert!(!stargate_caps.has_dre_switch);
        assert!(!stargate_caps.has_mic_gain);
        assert!(!stargate_caps.has_led_switch);
        assert_eq!(stargate_caps.extra_controls.len(), 1);
        assert_eq!(stargate_caps.extra_controls[0].key, "ttgk_adc_gain");
    }

    #[test]
    fn mic_gain_encoding_edges() {
        assert_eq!(encode_mic_gain(0.0), (0x00, 0x00));
        assert_eq!(encode_mic_gain(15.0), (0xFF, 0x7F));
        assert_eq!(encode_mic_gain(-15.0), (0x01, 0x80));
        let (lo, hi) = encode_mic_gain(-6.0);
        let mut rx = [0u8; 64];
        rx[3] = 0x02;
        rx[4] = lo;
        rx[5] = hi;
        assert!((decode_mic_gain(&rx) + 6.0).abs() <= 0.5);
    }

    #[test]
    fn tanchjim_ttgk_adc_gain_uses_signed_single_byte() {
        assert_eq!(build_ttgk_adc_gain_payload(-15), [1, 2, 2, 0, 0xF1]);
        assert_eq!(build_ttgk_adc_gain_payload(15), [1, 2, 2, 0, 0x0F]);
        assert_eq!(build_ttgk_adc_gain_payload(99), [1, 2, 2, 0, 0x0F]);

        let mut rx = [0u8; 64];
        rx[5] = 0xF1;
        assert_eq!(decode_ttgk_adc_gain(&rx), -15);
        rx[5] = 10;
        assert_eq!(decode_ttgk_adc_gain(&rx), 10);
        rx[5] = 0x7F;
        assert_eq!(decode_ttgk_adc_gain(&rx), 15);
    }

    #[test]
    fn balance_packet_symmetry() {
        let (l1, l2) = build_balance_packets(-10);
        assert_eq!(l1[3], 0x01);
        assert_eq!(l1[5], 10);
        assert_eq!(l2[5], 0);
        let (r1, r2) = build_balance_packets(12);
        assert_eq!(r1[5], 0);
        assert_eq!(r2[3], 0x00);
        assert_eq!(r2[5], 12);
        let (c1, c2) = build_balance_packets(0);
        assert_eq!((c1[3], c1[4], c1[5]), (0x01, 0x00, 0));
        assert_eq!((c2[3], c2[4], c2[5]), (0x00, 0x00, 0));
    }

    #[test]
    fn walkplay_scheme_classification() {
        assert_eq!(
            classify_scheme(0x3302, 0x43E6, Some("TP35 Pro")),
            (Some(16), 10, true)
        );
        assert_eq!(
            classify_scheme(0x3302, 0x44D1, Some("Octave")),
            (Some(18), 10, true)
        );
        assert_eq!(
            classify_scheme(0x3302, 0x4353, Some("TRUTHEAR KEYX")),
            (Some(15), 8, false)
        );
        assert_eq!(classify_scheme(0x3302, 0x2010, None), (Some(17), 5, false));
        // iBasso Family A (DC04 Ultra / Macchiato) must get 10-band IBASSO_SCHEME, not Scheme 20 or 8-band fallback
        assert_eq!(
            classify_scheme(0x0661, 0x0883, Some("DC04 Ultra")),
            (Some(IBASSO_SCHEME), 10, false)
        );
        assert_eq!(
            classify_scheme(0x0661, 0x0881, Some("Macchiato")),
            (Some(IBASSO_SCHEME), 10, false)
        );
    }

    #[test]
    fn ibasso_plaintext_peq_and_preamp_roundtrip() {
        let band = PeqBand {
            index: 3,
            enabled: true,
            filter_type: FilterType::LSQ,
            freq: 105.0,
            gain: -4.5,
            q: 0.71,
        };
        let payload = build_ibasso_peq_write_packet(&band, 7, -6.0);
        assert_eq!(payload.len(), 35);
        assert_eq!(&payload[0..5], &[WRITE, CMD_PEQ_VALUES, 31, 7, 3]);
        assert_eq!(payload[33], 1); // LSQ
        assert_eq!(payload[34] as i8, -6); // totalGain unscaled i8

        let mut rx = [0u8; 64];
        rx[0] = REPORT_ID;
        rx[1..36].copy_from_slice(&payload);
        let parsed = parse_ibasso_band_packet(3, &rx, 1000.0);
        assert!(parsed.enabled);
        assert_eq!(parsed.filter_type, FilterType::LSQ);
        assert_eq!(parsed.freq, 105.0);
        assert!((parsed.gain + 4.5).abs() < 0.02);
        assert!((parsed.q - 0.71).abs() < 0.02);
        assert_eq!(rx[35] as i8, -6);
    }

    #[test]
    fn bypass_peq_bands_emits_unity_pk_without_silence() {
        assert!(bypass_peq_bands(&[]).is_empty());
        let src = vec![
            PeqBand {
                index: 0,
                enabled: true,
                filter_type: FilterType::LSQ,
                freq: 80.0,
                gain: 3.5,
                q: 0.71,
            },
            PeqBand {
                index: 1,
                enabled: false,
                filter_type: FilterType::HSQ,
                freq: 3200.0,
                gain: -2.25,
                q: 2.4,
            },
        ];
        let bypassed = bypass_peq_bands(&src);
        assert_eq!(bypassed.len(), 2);
        for (a, b) in src.iter().zip(bypassed.iter()) {
            assert!(b.enabled);
            assert_eq!(b.index, a.index);
            assert_eq!(b.filter_type, FilterType::PK);
            assert_eq!(b.freq, a.freq);
            assert_eq!(b.gain, 0.0);
            assert_eq!(b.q, a.q);

            // Verify generated wire frame carries unity Q30 b0 (not all-zero silence) + PK(2)
            let pkt = build_peq_write_packet_for_scheme(b, 1, None);
            let b0 = i32::from_le_bytes([pkt[7], pkt[8], pkt[9], pkt[10]]);
            assert_eq!(b0, 1_073_741_824);
            assert_eq!(pkt[33], 2); // FilterType::PK
        }
    }

    #[test]
    fn space_toggle_without_cached_curve_errors_and_other_walkplay_frames_unchanged() {
        let driver = WalkPlayDriver::new();
        let space_hid = HidDeviceInfo {
            path: r"\\?\hid#vid_3302&pid_4367#space_pro_at".to_string(),
            transport: crate::drivers::TransportKind::Hid,
            vid: 0x3302,
            pid: 0x4367,
            version: 0,
            manufacturer: Some("TANCHJIM".to_string()),
            product: Some("TANCHJIM-SPACE PRO AT".to_string()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0xFF00,
            usage: 0x01,
            input_report_len: 64,
            output_report_len: 64,
            feature_report_len: 0,
            input_report_ids: vec![REPORT_ID],
            output_report_ids: vec![REPORT_ID],
        };
        assert!(driver.probe(&space_hid).is_some());
        assert!(driver.is_space(&space_hid.path));
        let space_caps = driver.probe(&space_hid).expect("SPACE probe");
        let space_volume = space_caps
            .extra_controls
            .iter()
            .find(|control| control.key == "hw_volume")
            .expect("SPACE volume control");
        assert!(matches!(
            space_volume.kind,
            crate::model::ExtraControlKind::Slider {
                min: 0,
                max: 100,
                ..
            }
        ));
        assert_eq!(device_volume_command(true), 0x85);
        assert_eq!(device_volume_max(true), 100);
        assert_eq!(device_volume_command(false), CMD_DEVICE_VOLUME);
        assert_eq!(device_volume_max(false), 60);

        // No curve cached yet -> must return explicit error without touching HID
        let err = driver
            .set_peq_enabled(&space_hid.path, 1, false)
            .expect_err("SPACE toggle before any curve must error");
        assert!(err.contains("TANCHJIM"));
        let reset_err = driver
            .restore_factory_settings(&space_hid.path)
            .expect_err("Factory reset must remain gated to TP35 Pro");
        assert!(reset_err.contains("TP35 Pro"));

        // Non-SPACE WalkPlay device must NOT be marked as space
        let tp35_hid = HidDeviceInfo {
            path: r"\\?\hid#vid_3302&pid_43e6#tp35".to_string(),
            pid: 0x43E6,
            product: Some("TP35 Pro".to_string()),
            ..space_hid.clone()
        };
        let tp35_caps = driver.probe(&tp35_hid).expect("TP35 Pro capabilities");
        assert!(driver.is_tp35_pro(&tp35_hid.path));
        assert!(!driver.is_space(&tp35_hid.path));
        assert!(!driver.is_tanchjim_ttgk(&tp35_hid.path));
        assert_eq!(
            tp35_caps.filter_types,
            vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::HSQ,
                FilterType::LP,
                FilterType::HP
            ]
        );
        assert!(tp35_caps.extra_controls.iter().any(|control| {
            control.key == "restore_factory"
                && matches!(control.kind, crate::model::ExtraControlKind::Action)
        }));

        // Pin non-SPACE WalkPlay set_peq_enabled bytes verbatim
        assert_eq!(
            build_set_peq_enabled_payload(0, true),
            [0x01, 0x01, 0x01, 0x01, 0x00]
        );
        assert_eq!(
            build_set_peq_enabled_payload(3, true),
            [0x01, 0x01, 0x01, 0x03, 0x00]
        );
        assert_eq!(
            build_set_peq_enabled_payload(1, false),
            [0x01, 0x01, 0x00, 0x00, 0x00]
        );

        // Pin commit_peq_flash bytes: Tanchjim TTGK sends CMD_SAVE_REG, DSP M sends DSP_M_CMD_SAVE_REG
        assert_eq!(
            build_commit_peq_flash_payload(false, true, false, true),
            &[0x01, 0x01, 0x00, 0x00, 0x00]
        );
        assert_eq!(
            build_commit_peq_flash_payload(false, true, false, false),
            &[0x01, 0x01, 0x00, 0x00, 0x00]
        );
        assert_eq!(
            build_commit_peq_flash_payload(false, true, true, true),
            &[0x01, 0x0A, 0x04, 0x00, 0x00, 0xFF, 0xFF]
        );
        // Non-SPACE WalkPlay & iBasso unchanged
        assert_eq!(
            build_commit_peq_flash_payload(false, false, false, true),
            &[0x01, 0x01, 0x01, 0x00]
        );
        assert_eq!(
            build_commit_peq_flash_payload(false, false, false, false),
            &[0x01, 0x01, 0x00, 0x00, 0x00]
        );
        assert_eq!(
            build_commit_peq_flash_payload(true, false, false, true),
            &[0x01, 0x01, 0x04, 0x00, 0x00, 0x02]
        );
        let reset_commands: Vec<u8> = WALKPLAY_CB_FACTORY_RESET_PAYLOADS
            .iter()
            .map(|payload| payload[1])
            .collect();
        assert_eq!(
            reset_commands,
            vec![
                CMD_ERASE_FLASH,
                CMD_RESTORE_FACTORY,
                CMD_TEMP_WRITE,
                CMD_FLASH_EQ,
                CMD_MIC_GAIN
            ]
        );
    }

    #[test]
    fn tanchjim_ttgk_lineup_classification_and_dre_reverse_logic() {
        // SPACE PRO AT (0x4307) & SPACE II (0x4381) -> Scheme 16 (10B, high/low gain, DRE)
        assert_eq!(classify_scheme(0x3302, 0x4307, None), (Some(16), 10, true));
        assert_eq!(
            classify_scheme(0x3302, 0x4381, Some("TANCHJIM-SPACE II")),
            (Some(16), 10, true)
        );
        // STARGATE II (0x43D4 / 0xF3D4) -> Scheme 15 (8B)
        assert_eq!(classify_scheme(0x3302, 0x43D4, None), (Some(15), 8, false));
        assert_eq!(classify_scheme(0x3302, 0xF3D4, None), (Some(15), 8, false));
        // Wired TTGK DSP lineup -> Scheme 11 (8B)
        for pid in [0x129D, 0xC20C, 0xC222, 0xC226, 0xC22A, 0xC235, 0xC23C] {
            assert_eq!(classify_scheme(0x3302, pid, None), (Some(11), 8, false));
        }
        // Space2Command DRE reverse logic: 0x00 = ON, 0x01 = OFF
        assert_eq!(encode_dre_enabled(true), 0x00);
        assert_eq!(encode_dre_enabled(false), 0x01);
        assert!(decode_dre_enabled(0x00));
        assert!(!decode_dre_enabled(0x01));
    }

    #[test]
    fn walkplay_scheme_filter_types_match_pinned_constraints() {
        for scheme in [10, 20, 21] {
            assert_eq!(
                filter_types_for_scheme(Some(scheme), false),
                vec![FilterType::PK]
            );
        }
        assert_eq!(
            filter_types_for_scheme(Some(11), false),
            vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::LP,
                FilterType::HP
            ]
        );
        for scheme in [13, 15, 16, 17, 18, 19] {
            assert_eq!(
                filter_types_for_scheme(Some(scheme), false),
                vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ]
            );
            assert_eq!(
                constrain_model_filter_type(false, Some(scheme), false, FilterType::LP),
                FilterType::PK
            );
            assert_eq!(
                constrain_model_filter_type(false, Some(scheme), false, FilterType::HSQ),
                FilterType::HSQ
            );
        }
        assert_eq!(
            constrain_model_filter_type(false, Some(11), false, FilterType::HSQ),
            FilterType::PK
        );
        assert_eq!(
            constrain_model_filter_type(false, Some(11), false, FilterType::LP),
            FilterType::LP
        );
        assert_eq!(
            filter_types_for_scheme(None, false),
            vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::HSQ,
                FilterType::LP,
                FilterType::HP
            ]
        );
        assert_eq!(
            filter_types_for_scheme(Some(16), true),
            vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::HSQ,
                FilterType::LP,
                FilterType::HP
            ]
        );
        assert_eq!(
            constrain_model_filter_type(false, Some(16), true, FilterType::LP),
            FilterType::LP
        );
        assert_eq!(
            constrain_model_filter_type(false, Some(16), true, FilterType::HP),
            FilterType::HP
        );
    }

    #[test]
    fn space_dac_work_mode_matches_official_space2command_and_walkplay_unchanged() {
        // Official Space2Command: 00 = Class AB, 01 = Class H
        assert_eq!(encode_dac_work_mode(DacWorkMode::ClassAB, true), 0);
        assert_eq!(encode_dac_work_mode(DacWorkMode::ClassH, true), 1);
        assert_eq!(decode_dac_work_mode(0, true), DacWorkMode::ClassAB);
        assert_eq!(decode_dac_work_mode(1, true), DacWorkMode::ClassH);

        // Generic WalkPlay / EPZ TP35 Pro: 00 = Class H, 01 = Class AB
        assert_eq!(encode_dac_work_mode(DacWorkMode::ClassH, false), 0);
        assert_eq!(encode_dac_work_mode(DacWorkMode::ClassAB, false), 1);
        assert_eq!(decode_dac_work_mode(0, false), DacWorkMode::ClassH);
        assert_eq!(decode_dac_work_mode(1, false), DacWorkMode::ClassAB);
    }

    #[test]
    fn space_readback_preserves_muted_curve_and_detects_external_changes() {
        let user_bands = vec![PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::LSQ,
            freq: 100.0,
            gain: 4.0,
            q: 0.71,
        }];
        let flat_bands = bypass_peq_bands(&user_bands);

        // Muted in AudioFlow + device reads back flat -> stays OFF and keeps cached curve in UI
        let r = reconcile_eq_readback(
            EqReadbackMode::Tanchjim,
            true,
            Some((-4.0, user_bands.clone())),
            false,
            0.0,
            flat_bands.clone(),
        );
        assert!(!r.peq_enabled);
        assert_eq!(r.global_gain_db, -4.0);
        assert_eq!(r.bands[0].gain, 4.0);
        assert!(r.still_muted);
        assert!(r.new_cache.is_none());

        // External Tanchjim APP applied a non-flat curve -> auto-unmutes and refreshes cache
        let ext_bands = vec![PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 2500.0,
            gain: -3.0,
            q: 1.5,
        }];
        let r = reconcile_eq_readback(
            EqReadbackMode::Tanchjim,
            true,
            Some((-4.0, user_bands.clone())),
            false,
            -2.0,
            ext_bands.clone(),
        );
        assert!(r.peq_enabled);
        assert_eq!(r.global_gain_db, -2.0);
        assert_eq!(r.bands[0].gain, -3.0);
        assert!(!r.still_muted);
        assert!(r.new_cache.is_some());

        // Freshly connected flat SPACE (official app has EQ OFF) -> syncs as OFF & caches flat
        // bands so toggling ON works immediately
        let r = reconcile_eq_readback(
            EqReadbackMode::Tanchjim,
            false,
            None,
            false,
            0.0,
            flat_bands.clone(),
        );
        assert!(!r.peq_enabled);
        assert!(r.still_muted);
        assert!(r.new_cache.is_some());

        // User explicitly toggled ON while still flat -> stays ON across refresh
        let r = reconcile_eq_readback(
            EqReadbackMode::Tanchjim,
            false,
            Some((0.0, flat_bands.clone())),
            false,
            0.0,
            flat_bands.clone(),
        );
        assert!(r.peq_enabled);
        assert!(!r.still_muted);

        // External official app turned EQ OFF (wrote flat) while AudioFlow had a non-flat curve ON -> syncs as OFF
        let r = reconcile_eq_readback(
            EqReadbackMode::Tanchjim,
            false,
            Some((-4.0, user_bands.clone())),
            false,
            0.0,
            flat_bands.clone(),
        );
        assert!(!r.peq_enabled);
        assert!(r.still_muted);

        // Generic WalkPlay (e.g. EPZ TP35 Pro): muted in AudioFlow + restarted with hardware flat
        // (even if hw_slot_enabled reads true) -> stays OFF and restores stashed user curve in UI!
        let w = reconcile_eq_readback(
            EqReadbackMode::WalkPlay,
            true,
            Some((-4.0, user_bands.clone())),
            true,
            0.0,
            flat_bands.clone(),
        );
        assert!(!w.peq_enabled);
        assert!(w.still_muted);
        assert_eq!(w.global_gain_db, -4.0);
        assert_eq!(w.bands[0].gain, 4.0);

        // External WalkPlay app applied a new non-flat curve -> auto-unmutes and loads external curve
        let ext_wp = vec![PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 3000.0,
            gain: -2.5,
            q: 1.4,
        }];
        let w2 = reconcile_eq_readback(
            EqReadbackMode::WalkPlay,
            true,
            Some((-4.0, user_bands)),
            true,
            -1.0,
            ext_wp,
        );
        assert!(w2.peq_enabled);
        assert!(!w2.still_muted);
        assert_eq!(w2.global_gain_db, -1.0);
        assert_eq!(w2.bands[0].gain, -2.5);
    }

    #[test]
    fn ibasso_family_a_hw_register_sections_match_js() {
        assert_eq!(build_ibasso_a_read(89, 0x20), [0x80, 63, 8, 89, 32]);
        assert_eq!(
            build_ibasso_a_sec20(2, 8, 1),
            [0x01, 63, 8, 17, 32, 2, 8, 1]
        );
        assert_eq!(
            build_ibasso_a_sec30(1, 3, 2),
            [0x01, 63, 8, 25, 48, 1, 3, 2]
        );
        assert_eq!(
            build_ibasso_a_sec50(1, 1, 0, 2, 5),
            [0x01, 63, 8, 33, 80, 1, 1, 0, 2, 5]
        );
        assert_eq!(encode_ibasso_a_balance(-3), 0);
        assert_eq!(encode_ibasso_a_balance(0), 3);
        assert_eq!(encode_ibasso_a_balance(3), 6);
        assert_eq!(decode_ibasso_a_balance(0), -3);
        assert_eq!(decode_ibasso_a_balance(3), 0);
        assert_eq!(decode_ibasso_a_balance(6), 3);
        assert_eq!(
            decode_ibasso_a_amp_mode(encode_ibasso_a_amp_mode(DacWorkMode::ClassAB)),
            DacWorkMode::ClassAB
        );
        assert_eq!(
            decode_ibasso_a_amp_mode(encode_ibasso_a_amp_mode(DacWorkMode::ClassH)),
            DacWorkMode::ClassH
        );

        let drv = WalkPlayDriver::new();
        let dc04u = HidDeviceInfo {
            path: "hid://ibasso_dc04u".into(),
            transport: crate::drivers::TransportKind::Hid,
            vid: 0x0661,
            pid: 0x0883,
            version: 0,
            manufacturer: Some("iBasso".into()),
            product: Some("DC04 Ultra".into()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0xFF00,
            usage: 1,
            input_report_len: 64,
            output_report_len: 64,
            feature_report_len: 0,
            input_report_ids: vec![REPORT_ID],
            output_report_ids: vec![REPORT_ID],
        };
        let caps = drv.probe(&dc04u).unwrap();
        assert_eq!(caps.peq_bands, 10);
        assert!(caps.has_peq_toggle);
        assert!(caps.has_gain_mode && caps.has_medium_gain);
        assert!(caps.has_dac_filter && caps.has_dac_work_mode);
        assert!(caps.has_dac_balance && caps.balance_max == Some(3));
        assert!(caps.has_dre_switch);
    }

    #[test]
    fn malformed_and_extreme_packets_decode_safely_without_panics_or_nan() {
        for fill in [0x00u8, 0xFFu8, 0x7Fu8, 0x80u8] {
            let rx = [fill; 64];
            let b = parse_peq_band_packet_for_scheme(0, &rx, 1000.0, None);
            assert!(b.freq.is_finite() && (20.0..=20_000.0).contains(&b.freq));
            assert!(b.gain.is_finite() && (-12.0..=12.0).contains(&b.gain));
            assert!(b.q.is_finite() && (0.1..=16.0).contains(&b.q));

            let ib = parse_ibasso_band_packet(1, &rx, 500.0);
            assert!(ib.freq.is_finite() && (20.0..=20_000.0).contains(&ib.freq));
            assert!(ib.gain.is_finite() && (-12.0..=12.0).contains(&ib.gain));
            assert!(ib.q.is_finite() && (0.1..=16.0).contains(&ib.q));

            assert!(decode_global_gain(&rx).is_finite());
            assert!(decode_mic_gain(&rx).is_finite());
        }
    }

    fn flat_hw_bands() -> Vec<PeqBand> {
        let all_disabled: Vec<PeqBand> = (0..10)
            .map(|i| default_peq_band(i, DEFAULT_BAND_FREQS[i as usize]))
            .collect();
        bypass_peq_bands(&all_disabled)
    }

    #[test]
    fn flat_curves_drop_stale_cached_preamp() {
        let all_disabled: Vec<PeqBand> = (0..10)
            .map(|i| default_peq_band(i, DEFAULT_BAND_FREQS[i as usize]))
            .collect();
        assert_eq!(sanitize_cached_preamp(-12.0, &all_disabled), 0.0);
        assert_eq!(sanitize_cached_preamp(-12.0, &[]), 0.0);

        // Hardware-style flat passthrough bands (enabled 0 dB PK) also carry no cut.
        let flat_pk = bypass_peq_bands(&all_disabled);
        assert_eq!(sanitize_cached_preamp(-12.0, &flat_pk), 0.0);

        // A real boost/cut keeps its cached preamp.
        let mut boosted = flat_pk.clone();
        boosted[2].gain = 3.5;
        assert_eq!(sanitize_cached_preamp(-4.0, &boosted), -4.0);

        // Zero-gain shelves are flat; a shaped shelf is not.
        let mut shelf = flat_pk.clone();
        shelf[0].filter_type = FilterType::LSQ;
        shelf[0].gain = 0.0;
        assert_eq!(sanitize_cached_preamp(-2.0, &shelf), 0.0);
        shelf[0].gain = -2.0;
        assert_eq!(sanitize_cached_preamp(-2.0, &shelf), -2.0);

        // Low/high-pass filters shape the response even without a gain value.
        let mut lowpass = flat_pk;
        lowpass[9].filter_type = FilterType::LP;
        lowpass[9].gain = 0.0;
        assert_eq!(sanitize_cached_preamp(-3.0, &lowpass), -3.0);
    }

    #[test]
    fn legacy_stash_is_migrated_once_and_manual_flat_preamp_survives() {
        let flat_hw = flat_hw_bands();
        let legacy = serde_json::json!({
            "3302:43e6:serial": {
                "muted": true,
                "globalGainDb": -12.0,
                "bands": flat_hw,
            }
        })
        .to_string();
        let (mut map, needs_save) = parse_and_migrate_stash(&legacy).expect("valid legacy stash");
        assert!(needs_save, "legacy stash must be rewritten");
        assert_eq!(map["3302:43e6:serial"].global_gain_db, 0.0);

        // Current-format data is left alone, so a deliberate manual preamp on a
        // flat curve survives reloads.
        map.insert(
            "manual".to_string(),
            EqBypassStashEntry {
                muted: false,
                global_gain_db: -6.0,
                bands: flat_hw,
            },
        );
        let saved = serialize_stash_json(&map).unwrap();
        let (reloaded, needs_save) = parse_and_migrate_stash(&saved).expect("valid current stash");
        assert!(!needs_save);
        assert_eq!(reloaded["3302:43e6:serial"].global_gain_db, 0.0);
        assert_eq!(reloaded["manual"].global_gain_db, -6.0);

        assert!(parse_and_migrate_stash("{broken").is_none());
        assert!(parse_and_migrate_stash(r#"{"version":2,"entries":[]}"#).is_none());
    }

    #[test]
    fn reconcile_clears_stale_preamp_for_flat_stashed_curve() {
        let flat_hw = flat_hw_bands();

        // Hardware still holds the stale -12 dB preamp while the migrated stash
        // says 0 dB: readback reports 0 dB and does not re-pollute the cache.
        let w = reconcile_eq_readback(
            EqReadbackMode::WalkPlay,
            false,
            Some((0.0, flat_hw.clone())),
            true,
            -12.0,
            flat_hw.clone(),
        );
        assert!(w.peq_enabled);
        assert_eq!(w.global_gain_db, 0.0);
        assert_eq!(w.new_cache.as_ref().map(|(g, _)| *g), Some(0.0));

        let w = reconcile_eq_readback(
            EqReadbackMode::WalkPlay,
            true,
            Some((0.0, flat_hw.clone())),
            true,
            -12.0,
            flat_hw.clone(),
        );
        assert!(!w.peq_enabled);
        assert_eq!(w.global_gain_db, 0.0);
        assert!(w.still_muted);

        let s = reconcile_eq_readback(
            EqReadbackMode::Tanchjim,
            true,
            Some((0.0, flat_hw.clone())),
            false,
            -12.0,
            flat_hw.clone(),
        );
        assert!(!s.peq_enabled);
        assert_eq!(s.global_gain_db, 0.0);
        assert!(s.still_muted);

        // Without any trusted cache entry, flat bands with a non-zero hardware
        // preamp fall back to 0 dB instead of resurrecting the stale cut.
        let w = reconcile_eq_readback(
            EqReadbackMode::WalkPlay,
            false,
            None,
            true,
            -12.0,
            flat_hw,
        );
        assert_eq!(w.global_gain_db, 0.0);
    }

    #[test]
    fn manual_preamp_on_flat_curve_is_preserved_by_readback() {
        let flat_hw = flat_hw_bands();

        let w = reconcile_eq_readback(
            EqReadbackMode::WalkPlay,
            false,
            Some((-6.0, flat_hw.clone())),
            true,
            -6.0,
            flat_hw.clone(),
        );
        assert!(w.peq_enabled);
        assert!(!w.still_muted);
        assert_eq!(w.global_gain_db, -6.0);
        assert_eq!(w.new_cache.as_ref().map(|(g, _)| *g), Some(-6.0));

        // PEQ OFF with a manual preamp on a flat curve stays OFF.
        let w = reconcile_eq_readback(
            EqReadbackMode::WalkPlay,
            true,
            Some((-6.0, flat_hw.clone())),
            false,
            0.0,
            flat_hw.clone(),
        );
        assert!(!w.peq_enabled);
        assert!(w.still_muted);
        assert_eq!(w.global_gain_db, -6.0);

        let s = reconcile_eq_readback(
            EqReadbackMode::Tanchjim,
            false,
            Some((-6.0, flat_hw.clone())),
            false,
            -6.0,
            flat_hw.clone(),
        );
        assert!(s.peq_enabled);
        assert!(!s.still_muted);
        assert_eq!(s.global_gain_db, -6.0);

        // A shaped curve keeps the hardware preamp as-is.
        let mut boosted = flat_hw.clone();
        boosted[2].gain = 3.5;
        let w = reconcile_eq_readback(
            EqReadbackMode::WalkPlay,
            false,
            Some((-4.0, boosted.clone())),
            true,
            -4.0,
            boosted.clone(),
        );
        assert!(w.peq_enabled);
        assert_eq!(w.global_gain_db, -4.0);

        // A muted shaped curve is restored into the editor without mutating hardware.
        let w = reconcile_eq_readback(
            EqReadbackMode::WalkPlay,
            true,
            Some((-4.0, boosted.clone())),
            false,
            0.0,
            flat_hw.clone(),
        );
        assert!(!w.peq_enabled);
        assert_eq!(w.global_gain_db, -4.0);
    }
}
