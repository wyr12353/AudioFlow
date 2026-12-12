use std::collections::HashMap;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use crate::drivers::{compute_biquad_q30, encode_biquad_q30_le, DacDriver, HidDeviceInfo};
use crate::model::{
    default_peq_band, DacFilter, DacWorkMode, DriverCapabilities, FilterType, GainMode,
    HardwareState, PeqBand, DEFAULT_BAND_FREQS,
};
use crate::state::lock_unpoison;

/// All 19 known WalkPlay USB Vendor IDs from community devicePEQ registry
/// (covers EPZ, Tanchjim Space Pro/Stargate II/OLA II, CrinEar Protocol Max, NiceHCK Octave,
/// Truthear KEYX, ddHiFi Memory, Moondrop DAWN PRO 2, JCally JM98MAX, Hi-Max, TTGK OEMs, etc.)
const WALKPLAY_VIDS: &[u16] = &[
    0x0104, 0x011B, 0x011D, 0x0661, 0x0663, 0x0666, 0x0762, 0x0909, 0x0D8C, 0x2FC6, 0x3302,
    0x34BE, 0x35D8, 0x36A7, 0x373B, 0x60C1, 0x60E1, 0xB445, 0xB44D,
];
const REPORT_ID: u8 = 0x4B;
const READ: u8 = 0x80;
const WRITE: u8 = 0x01;
const END: u8 = 0x00;

const CMD_FLASH_EQ: u8 = 0x01;
const CMD_MIC_GAIN: u8 = 0x02;
const CMD_GLOBAL_GAIN: u8 = 0x03;
const CMD_PEQ_VALUES: u8 = 0x09;
const CMD_TEMP_WRITE: u8 = 0x0A;
const CMD_VERSION: u8 = 0x0C;
const CMD_DAC_FILTER: u8 = 0x11;
const CMD_DAC_BALANCE: u8 = 0x16;
const CMD_LED_SWITCH: u8 = 0x18;
const CMD_GAIN_MODE: u8 = 0x19;
const CMD_DAC_WORK_MODE: u8 = 0x1D;

/// Codec reconfiguration settle time after DAC_FILTER / GAIN_MODE / DAC_WORK_MODE writes.
/// Prevents silent HID packet drops on CS43198 / SchemeNo16 hardware.
const DAC_SETTLE_MS: u64 = 700;

const SCHEME10_PIDS: &[u16] = &[0x0104, 0x0881, 0x0888];
const SCHEME11_PIDS: &[u16] = &[
    0x0004, 0x00C0, 0x0880, 0x1230, 0x1231, 0x1233, 0x1237, 0x123F, 0x1240, 0x1241, 0x1243,
    0x1244, 0x1245, 0x1248, 0x1249, 0x124A, 0x124B, 0x124C, 0x124D, 0x124E, 0x1251, 0x1261,
    0x1262, 0x1264, 0x1266, 0x1269, 0x126A, 0x126B, 0x126C, 0x126D, 0x126E, 0x126F, 0x1272,
    0x1278, 0x127A, 0x127D, 0x127E, 0x1281, 0x1282, 0x1283, 0x1284, 0x1285, 0x1286, 0x1287,
    0x1288, 0x1289, 0x128A, 0x128B, 0x128C, 0x128D, 0x128E, 0x128F, 0x1292, 0x1293, 0x1294,
    0x1295, 0x1296, 0x1297, 0x1298, 0x1299, 0x129A, 0x129B, 0x129C, 0x129D, 0x129F, 0x12B3,
    0x12C0, 0x12C1, 0x12C3, 0x12C4, 0x12C5, 0x12C6, 0x12C8, 0x12C9, 0x12CA, 0x12CB, 0x12CC,
    0x12CD, 0x12CE, 0x12DB, 0x12E9, 0x132B, 0x13A3, 0x13A4, 0x13A5, 0x13AB, 0x13C0, 0x13C1,
    0x13D3, 0x13D4, 0x13D7, 0x13D9, 0x13DC, 0x3302, 0x43C1, 0x43C3, 0x43D1, 0x43D5, 0x43DC,
    0x43E7, 0x51C0, 0x60D2, 0x9121, 0x9123, 0x9124, 0x9125, 0x93C0, 0x93C1, 0x93D1, 0x98C0,
    0x98C1, 0x98C2, 0x98D1, 0x98D2, 0x98D5, 0xA862, 0xC204, 0xC207, 0xC208, 0xC209, 0xC20A,
    0xC20C, 0xC20E, 0xC20F, 0xC211, 0xC212, 0xC213, 0xC214, 0xC215, 0xC217, 0xF806, 0xF807,
    0xFF01,
];
const SCHEME13_PIDS: &[u16] = &[
    0x011B, 0x0123, 0x120C, 0x1320, 0x1321, 0x1326, 0x1327, 0x1328, 0x1329, 0x132A, 0x1330,
    0x1332, 0x1333, 0x1334, 0x13A9, 0x13AC, 0x13AE, 0x13AF, 0x13B0, 0x13B1, 0x13B2, 0x13B4,
    0x13B6, 0x13B9, 0x13BA, 0x13BB, 0x13BE, 0x13BF, 0x13DF, 0x23C0, 0x23C1, 0x60C0, 0x60C1,
    0x60C3, 0x60C6, 0x60C7, 0x60C9, 0x60CA, 0x60CB, 0x60D1, 0x60E1, 0xB301, 0xB302,
];
const SCHEME15_PIDS: &[u16] = &[
    0x012A, 0x35D8, 0x39C1, 0x4353, 0x4357, 0x4362, 0x4370, 0x43CB, 0x43D6, 0x43D9, 0x43DF,
    0x43E2, 0x43E3, 0x43EA, 0x43EB,
];
/// Known SchemeNo16 PIDs (includes EPZ TP35 Pro 0x43E6, CrinEar Protocol Max 0x43CC, Tanchjim Space Pro, etc.)
const SCHEME16_PIDS: &[u16] = &[
    0x011D, 0x39E0, 0x4301, 0x4302, 0x4304, 0x4305, 0x4306, 0x430D, 0x430E, 0x430F, 0x4311,
    0x4312, 0x4313, 0x4316, 0x4318, 0x4319, 0x431D, 0x4321, 0x4322, 0x4323, 0x4324, 0x4325,
    0x4326, 0x4327, 0x4329, 0x432A, 0x432C, 0x432E, 0x4332, 0x4333, 0x4334, 0x4337, 0x433A,
    0x433C, 0x433D, 0x433F, 0x4342, 0x4343, 0x4344, 0x434A, 0x434B, 0x434C, 0x4351, 0x4352,
    0x4355, 0x4358, 0x4359, 0x435A, 0x435C, 0x435D, 0x435E, 0x4360, 0x4361, 0x4363, 0x4364,
    0x4366, 0x4367, 0x4380, 0x4381, 0x4382, 0x4383, 0x4386, 0x43B1, 0x43B6, 0x43B7, 0x43B8,
    0x43BC, 0x43BE, 0x43BF, 0x43C0, 0x43C2, 0x43C5, 0x43C6, 0x43C7, 0x43C8, 0x43C9, 0x43CA,
    0x43CC, 0x43CD, 0x43CF, 0x43D7, 0x43D8, 0x43DA, 0x43DB, 0x43DE, 0x43E1, 0x43E4, 0x43E6,
    0x43E8, 0x43EC, 0x43EF, 0x9201, 0x98D4, 0xEE10, 0xEE20, 0xF808,
];
const SCHEME17_PIDS: &[u16] = &[
    0x2010, 0x201D, 0x201E, 0x2030, 0x2036, 0x2038, 0x203A, 0x203E, 0x2040, 0x2043, 0x2044,
    0x2048, 0x2049, 0x20E1, 0x20E2, 0x20E3, 0x20E5, 0x20E7, 0x20E8, 0x20EA, 0x20EC, 0x20EE,
    0x20EF, 0x20FF, 0x2DC1,
];
const SCHEME18_PIDS: &[u16] = &[
    0x39A0, 0x39A2, 0x39A3, 0x39C2, 0x39C3, 0x39C4, 0x39C6, 0x39C7, 0x39C8, 0x39C9, 0x39CD,
    0x39CE, 0x39CF, 0x44D1, 0x44D2, 0x44D3, 0x44D6, 0x44D7, 0x44D9,
];
const SCHEME19_PIDS: &[u16] = &[
    0x231E, 0x231F, 0x2320, 0x2321, 0x2323, 0x2326, 0x232B, 0x232C, 0x2334, 0x23E2, 0x23EE,
];
const SCHEME20_PIDS: &[u16] = &[0x0883, 0x1323, 0x13B7];
const SCHEME21_PIDS: &[u16] = &[
    0x08F2, 0x13F2, 0x3DB0, 0x3DC1, 0x3DC4, 0x3DC5, 0x3DC6, 0x3DC7, 0x3DC8, 0x3DC9, 0x3DCA,
    0x3DCC, 0x3DCD,
];

/// Dedicated scheme marker for iBasso Family A (DC04 Ultra / Macchiato) which shares Report ID 0x4B
/// and readback layout with WalkPlay, but uses 10-band plaintext `[3]=31` PEQ writes + `[35]` PreAmp.
const IBASSO_SCHEME: u8 = 99;

fn classify_scheme(vid: u16, pid: u16, product: Option<&str>) -> (Option<u8>, u8, bool) {
    // §3.1: iBasso DC04U (0x0883/0x0884) & Macchiato (0x0881/0x0882) share VID 0x0661 & Report 0x4B.
    if vid == 0x0661 && matches!(pid, 0x0881..=0x0884) {
        return (Some(IBASSO_SCHEME), 10, false);
    }
    let prod_upper = product.unwrap_or("").to_ascii_uppercase();
    if prod_upper.contains("SPACE PRO") || prod_upper.contains("PROTOCOL MAX") {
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

pub struct WalkPlayDriver {
    busy_until: Mutex<HashMap<String, Instant>>,
    ibasso_paths: Mutex<std::collections::HashSet<String>>,
}

impl WalkPlayDriver {
    pub fn new() -> Self {
        Self {
            busy_until: Mutex::new(HashMap::new()),
            ibasso_paths: Mutex::new(std::collections::HashSet::new()),
        }
    }

    fn is_ibasso(&self, path: &str) -> bool {
        lock_unpoison(&self.ibasso_paths).contains(&path.to_ascii_lowercase())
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
    fn write_payload(ch: &crate::drivers::win_hid::HidChannel, payload: &[u8]) -> Result<(), String> {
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
            let got = ch.read_report(&mut rx, rem)?;
            if got > 3 && rx[0] == REPORT_ID && rx[1] == READ && rx[2] == expect_cmd {
                return Ok(rx);
            }
        }
        Err(format!("Timeout waiting for WalkPlay CMD 0x{expect_cmd:02X}"))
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

    #[cfg(not(windows))]
    fn send_only(_path: &str, _payload: &[u8]) -> Result<(), String> {
        Err("WalkPlay HID requires Windows".to_string())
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
        let has_4b = hid.input_report_ids.contains(&REPORT_ID)
            && hid.output_report_ids.contains(&REPORT_ID);
        let known_vid = WALKPLAY_VIDS.contains(&hid.vid)
            || (hid.vid == 0x2972 && hid.pid == 0x0104); // WalkPlay-SchemeNo10 under FiiO VID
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
        if is_ibasso_a {
            lock_unpoison(&self.ibasso_paths).insert(hid.path.to_ascii_lowercase());
        } else {
            lock_unpoison(&self.ibasso_paths).remove(&hid.path.to_ascii_lowercase());
        }

        let filter_types = match scheme {
            Some(10) | Some(20) | Some(21) => vec![FilterType::PK],
            Some(11) => vec![FilterType::PK, FilterType::LSQ, FilterType::LP],
            _ => vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::HSQ,
                FilterType::LP,
                FilterType::HP,
            ],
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
            peq_q_max: None,
            filter_types,
            supports_ram_preview: true,
            has_peq_toggle: !is_ibasso_a,
            has_global_gain: true,
            has_gain_mode,
            has_medium_gain: false,
            has_dac_filter: !is_ibasso_a,
            dac_filters: Vec::new(),
            has_dac_work_mode: !is_ibasso_a,
            has_dac_balance: !is_ibasso_a,
            balance_max: None,
            has_mic_gain: !is_ibasso_a,
            has_led_switch: !is_ibasso_a,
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
                    if s.is_empty() { None } else { Some(s) }
                });

        if self.is_ibasso(path) {
            let slot = 7u8;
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
                    Err(_) => bands.push(default_peq_band(i, fallback)),
                }
            }
            return Ok(HardwareState {
                firmware_version,
                peq_slot: slot,
                peq_enabled: true,
                global_gain_db,
                bands,
                gain_mode: None,
                dac_filter: None,
                dac_work_mode: None,
                dac_balance: None,
                mic_gain_db: None,
                led_enabled: None,
            });
        }

        let peq_slot = Self::query_with_retry(
            &mut ch,
            path,
            &[READ, CMD_PEQ_VALUES, END],
            CMD_PEQ_VALUES,
            450,
        )
        .ok()
        .map(|rx| rx[36])
        .unwrap_or(1);

        let peq_enabled = peq_slot != 0;

        let global_gain_db = Self::query_with_retry(
            &mut ch,
            path,
            &[READ, CMD_GLOBAL_GAIN, END],
            CMD_GLOBAL_GAIN,
            350,
        )
        .ok()
        .map(|rx| decode_global_gain(&rx))
        .unwrap_or(0.0);

        let dac_filter = Self::query_with_retry(
            &mut ch,
            path,
            &[READ, CMD_DAC_FILTER, END],
            CMD_DAC_FILTER,
            350,
        )
        .ok()
        .and_then(|rx| decode_dac_filter(rx[4]));

        let gain_mode = if caps.has_gain_mode {
            Self::query_with_retry(&mut ch, path, &[READ, CMD_GAIN_MODE, END], CMD_GAIN_MODE, 350)
                .ok()
                .map(|rx| if rx[4] == 1 { GainMode::High } else { GainMode::Low })
        } else {
            None
        };

        // Official WalkPlay / TTGK 0x1D mapping (verified on peq.szwalkplay.com & live TP35 Pro):
        // 0 = Class H, 1 = Class AB
        let dac_work_mode = Self::query_with_retry(
            &mut ch,
            path,
            &[READ, CMD_DAC_WORK_MODE, END],
            CMD_DAC_WORK_MODE,
            350,
        )
        .ok()
        .map(|rx| {
            if rx[4] == 1 {
                DacWorkMode::ClassAB
            } else {
                DacWorkMode::ClassH
            }
        });

        let dac_balance = {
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
        };

        let mic_gain_db =
            Self::query_with_retry(&mut ch, path, &[READ, CMD_MIC_GAIN, END], CMD_MIC_GAIN, 350)
                .ok()
                .map(|rx| decode_mic_gain(&rx));

        let led_enabled =
            Self::query_on_channel(&ch, &[READ, CMD_LED_SWITCH, END], CMD_LED_SWITCH, 220)
                .ok()
                .map(|rx| rx[4] != 0);

        let mut bands = Vec::with_capacity(caps.peq_bands as usize);
        for i in 0..caps.peq_bands {
            let fallback = DEFAULT_BAND_FREQS[i as usize % DEFAULT_BAND_FREQS.len()];
            match Self::query_with_retry(
                &mut ch,
                path,
                &[READ, CMD_PEQ_VALUES, 0x00, 0x00, i, END],
                CMD_PEQ_VALUES,
                450,
            ) {
                Ok(rx) => bands.push(parse_peq_band_packet(i, &rx, fallback)),
                Err(_) => bands.push(default_peq_band(i, fallback)),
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
        })
    }

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("WalkPlay HID requires Windows".to_string())
    }

    fn apply_peq_ram(
        &self,
        path: &str,
        slot: u8,
        global_gain_db: f32,
        bands: &[PeqBand],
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
                    &[WRITE, CMD_TEMP_WRITE, 0x04, active_slot, 0x00, mask_byte, mask_byte],
                );
            }
            let active_slot = if slot == 0 { 1 } else { slot };
            for band in bands {
                let pkt = build_peq_write_packet(band, active_slot);
                Self::write_payload(&ch, &pkt)?;
                thread::sleep(Duration::from_millis(16));
            }
            thread::sleep(Duration::from_millis(40));
            let g = global_gain_db.round().clamp(-12.0, 12.0) as i8;
            Self::write_payload(&ch, &[WRITE, CMD_GLOBAL_GAIN, 0x02, 0x00, g as u8])?;
            thread::sleep(Duration::from_millis(25));
            // TEMP_WRITE (0x0A): apply registers into active RAM without touching Flash
            Self::write_payload(&ch, &[WRITE, CMD_TEMP_WRITE, 0x04, 0x00, 0x00, 0xFF, 0xFF, END])
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot, global_gain_db, bands);
            Err("WalkPlay HID requires Windows".to_string())
        }
    }

    fn commit_peq_flash(&self, path: &str, _slot: u8, enabled: bool) -> Result<(), String> {
        self.wait_settle(path);
        if self.is_ibasso(path) {
            // §4.1: saveParametricEqualizer -> [0x4B, 1, 1, 4, 0, 0, 2]
            return Self::send_only(path, &[WRITE, CMD_FLASH_EQ, 0x04, 0x00, 0x00, 0x02]);
        }
        // Safe persist: NEVER send 0x05 (ERASE_FLASH) or 0x17 (RESTORE_FACTORY).
        // WalkPlay CB chips store only a single active EQ bank in Flash (no multi-slot Flash
        // banks; pkt[36] is an app-side eqTag). Per official peq.szwalkplay.com / devicePEQ
        // walkplayHidHandler.js, [WRITE, CMD_FLASH_EQ, 0x01, END] commits RAM to Flash while
        // keeping PEQ enabled, whereas [WRITE, CMD_FLASH_EQ, 0x00, 0x00, END] disables PEQ.
        if enabled {
            Self::send_only(path, &[WRITE, CMD_FLASH_EQ, 0x01, END])
        } else {
            Self::send_only(path, &[WRITE, CMD_FLASH_EQ, 0x00, 0x00, END])
        }
    }

    fn set_peq_enabled(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        self.wait_settle(path);
        let s = if enabled { if slot == 0 { 1 } else { slot } } else { 0x00 };
        Self::send_only(path, &[WRITE, CMD_FLASH_EQ, if enabled { 1 } else { 0 }, s, END])
    }

    fn set_gain_mode(&self, path: &str, mode: GainMode) -> Result<(), String> {
        let high_gain = mode == GainMode::High;
        self.wait_settle(path);
        Self::send_only(path, &[WRITE, CMD_GAIN_MODE, 0x01, if high_gain { 1 } else { 0 }])?;
        self.mark_busy(path);
        Ok(())
    }

    fn set_dac_filter(&self, path: &str, filter: DacFilter) -> Result<(), String> {
        self.wait_settle(path);
        let code = encode_dac_filter(filter);
        Self::send_only(path, &[WRITE, CMD_DAC_FILTER, 0x01, code])?;
        self.mark_busy(path);
        Ok(())
    }

    fn set_dac_work_mode(&self, path: &str, mode: DacWorkMode) -> Result<(), String> {
        self.wait_settle(path);
        let code = match mode {
            DacWorkMode::ClassH => 0u8,
            DacWorkMode::ClassAB => 1u8,
        };
        Self::send_only(path, &[WRITE, CMD_DAC_WORK_MODE, 0x01, code])?;
        self.mark_busy(path);
        Ok(())
    }

    fn set_dac_balance(&self, path: &str, balance: i8) -> Result<(), String> {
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
        Self::send_only(path, &[WRITE, CMD_LED_SWITCH, 0x01, if enabled { 1 } else { 0 }])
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
        let r = (clamped * (32767.0 / 15.0)).round().clamp(-32767.0, 32767.0) as i32;
        if r < 0 {
            (r + 65536) as u16
        } else {
            r as u16
        }
    };
    ((raw & 0xFF) as u8, ((raw >> 8) & 0xFF) as u8)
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
            [WRITE, CMD_DAC_BALANCE, 0x04, 0x00, 0x01, 0x00, 0x00],
            [WRITE, CMD_DAC_BALANCE, 0x04, 0x00, 0x00, 0x00, 0x00],
        )
    }
}

pub fn parse_peq_band_packet(index: u8, rx: &[u8; 64], fallback_freq: f32) -> PeqBand {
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

    let q = ((q_raw as f32 / 256.0) * 100.0).round() / 100.0;
    let gain = ((gain_raw as f32 / 256.0) * 100.0).round() / 100.0;
    PeqBand {
        index,
        enabled: true,
        filter_type,
        freq: (freq_raw as f32).clamp(20.0, 20000.0),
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

pub fn build_peq_write_packet(band: &PeqBand, slot: u8) -> Vec<u8> {
    let mut pkt = Vec::with_capacity(37);
    pkt.extend_from_slice(&[WRITE, CMD_PEQ_VALUES, 0x18, 0x00, band.index, 0x00, 0x00]);

    if !band.enabled {
        pkt.extend_from_slice(&[0u8; 20]);
        pkt.extend_from_slice(&0u16.to_le_bytes());
        pkt.extend_from_slice(&0u16.to_le_bytes());
        pkt.extend_from_slice(&0i16.to_le_bytes());
        pkt.push(encode_filter_type(FilterType::PK));
    } else {
        let freq = band.freq.round().clamp(20.0, 20000.0);
        let q = band.q.clamp(0.1, 16.0);
        let gain = band.gain.clamp(-10.0, 10.0);
        let biquad = compute_walkplay_biquad(freq as f64, gain as f64, q as f64, band.filter_type);
        pkt.extend_from_slice(&biquad);
        pkt.extend_from_slice(&(freq as u16).to_le_bytes());
        pkt.extend_from_slice(&((q * 256.0).round() as u16).to_le_bytes());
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
        let parsed = parse_peq_band_packet(5, &rx, 1000.0);
        assert!(parsed.enabled);
        assert_eq!(parsed.freq, 1000.0);
        assert!((parsed.q - 0.75).abs() < 0.01);
        assert!((parsed.gain - 0.0).abs() < 0.01);
        assert_eq!(parsed.filter_type, FilterType::PK);

        let pkt = build_peq_write_packet(&parsed, 1);
        assert_eq!(pkt.len(), 37);
        assert_eq!(&pkt[27..34], &[0xE8, 0x03, 0xC0, 0x00, 0x00, 0x00, 0x02]);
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
    fn balance_packet_symmetry() {
        let (l1, l2) = build_balance_packets(-10);
        assert_eq!(l1[3], 0x01);
        assert_eq!(l1[5], 10);
        assert_eq!(l2[5], 0);
        let (r1, r2) = build_balance_packets(12);
        assert_eq!(r1[5], 0);
        assert_eq!(r2[3], 0x00);
        assert_eq!(r2[5], 12);
    }

    #[test]
    fn walkplay_scheme_classification() {
        assert_eq!(classify_scheme(0x3302, 0x43E6, Some("TP35 Pro")), (Some(16), 10, true));
        assert_eq!(classify_scheme(0x3302, 0x44D1, Some("Octave")), (Some(18), 10, true));
        assert_eq!(classify_scheme(0x3302, 0x4353, Some("TRUTHEAR KEYX")), (Some(15), 8, false));
        assert_eq!(classify_scheme(0x3302, 0x2010, None), (Some(17), 5, false));
        // iBasso Family A (DC04 Ultra / Macchiato) must get 10-band IBASSO_SCHEME, not Scheme 20 or 8-band fallback
        assert_eq!(classify_scheme(0x0661, 0x0883, Some("DC04 Ultra")), (Some(IBASSO_SCHEME), 10, false));
        assert_eq!(classify_scheme(0x0661, 0x0881, Some("Macchiato")), (Some(IBASSO_SCHEME), 10, false));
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
}
