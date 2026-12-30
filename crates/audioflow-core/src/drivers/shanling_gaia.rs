//! Classic Bluetooth Qualcomm GAIA v2 (RFCOMM/SPP) driver for Shanling / ONIX BT DAC-AMPs:
//! - 5-band GEQ (±12 dB): `Shanling UP2`, `Shanling UP4`, `Shanling UP4(22)`
//! - 10-band GEQ (±12 dB): `Shanling UP5`, `Shanling UP6`, `Shanling MW200`, `Shanling BA1`, `ONIX BT10`
//!
//! Protocol verified from `EddictPlayer.apk` (`BREDRProvider$UUIDs`, `GaiaPacketBREDR`,
//! `EQGaiaManager`, `FilterGaiaManager`, `AmyEQFragment`, `AmyAudioFragment`,
//! `AmyFilterFragment`, `UP4GainActivity`).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use crate::drivers::serial_io::{SerialChannel, GAIA_SPP_UUID, STANDARD_SPP_UUID};
use crate::drivers::shanling::{decode_standard_5filter, encode_standard_5filter};
use crate::drivers::{DacDriver, HidDeviceInfo, TransportKind};
use crate::model::{
    DacFilter, DacWorkMode, DriverCapabilities, FilterType, GainMode, HardwareState, PeqBand,
    WorkModeLabels,
};
use crate::state::lock_unpoison;

const GAIA_SOF: u8 = 0xFF;
const GAIA_VERSION_V1: u8 = 0x01;
const GAIA_VENDOR_CSR: u16 = 0x000A;
const GAIA_ACK_MASK: u16 = 0x8000;
const GAIA_STATUS_SUCCESS: u8 = 0x00;
const GAIA_BAUD: u32 = 115_200;

// Qualcomm GAIA v2 commands verified from EddictPlayer
const CMD_SET_DUAL_DAC: u16 = 0x0102;
const CMD_GET_DUAL_DAC: u16 = 0x0182;
const CMD_SET_FILTER: u16 = 0x020B;
const CMD_GET_FILTER: u16 = 0x028B;
const CMD_SET_GAIN: u16 = 0x020C;
const CMD_GET_GAIN: u16 = 0x028C;
const CMD_SET_BALANCE: u16 = 0x020D;
const CMD_GET_BALANCE: u16 = 0x028D;
const CMD_SET_EQ_CONTROL: u16 = 0x0214;
const CMD_SET_EQ_PARAM: u16 = 0x021A;
const CMD_GET_EQ_PARAM: u16 = 0x029A;
const CMD_SET_USER_EQ: u16 = 0x0220;
const CMD_GET_USER_EQ: u16 = 0x02A0;

const USER_EQ_BANK: u8 = 0x01;
const PARAM_TYPE_GAIN: u8 = 0x02; // ParameterType.GAIN.ordinal() == 2

pub const GAIA_5BAND_FREQS: [f32; 5] = [63.0, 250.0, 1000.0, 4000.0, 16000.0];
pub const GAIA_10BAND_FREQS: [f32; 10] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GaiaModel {
    Up2,
    Up4,
    Up5,
    Up6,
    Mw200,
    Ba1,
    OnixBt10,
}

impl GaiaModel {
    pub fn from_bt_name(name: &str) -> Option<Self> {
        let up = name.trim().to_ascii_uppercase();
        if up.contains("UP6") && up.contains("SHANLING") {
            Some(Self::Up6)
        } else if up.contains("UP5") && up.contains("SHANLING") {
            Some(Self::Up5)
        } else if up.contains("UP4") && up.contains("SHANLING") {
            Some(Self::Up4)
        } else if up.contains("UP2") && up.contains("SHANLING") {
            Some(Self::Up2)
        } else if up.contains("MW200") && up.contains("SHANLING") {
            Some(Self::Mw200)
        } else if up.contains("BA1") && up.contains("SHANLING") {
            Some(Self::Ba1)
        } else if up.contains("BT10") && (up.contains("ONIX") || up.contains("SHANLING")) {
            Some(Self::OnixBt10)
        } else {
            None
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Up2 => "Shanling UP2 (GAIA · 5B GEQ + HW · Beta)",
            Self::Up4 => "Shanling UP4 (GAIA · 5B GEQ + HW · Beta)",
            Self::Up5 => "Shanling UP5 (GAIA · 10B GEQ + HW · Beta)",
            Self::Up6 => "Shanling UP6 (GAIA · 10B GEQ + HW · Beta)",
            Self::Mw200 => "Shanling MW200 (GAIA · 10B GEQ + HW · Beta)",
            Self::Ba1 => "Shanling BA1 (GAIA · 10B GEQ + HW · Beta)",
            Self::OnixBt10 => "ONIX BT10 (GAIA · 10B GEQ + HW · Beta)",
        }
    }

    pub fn band_freqs(self) -> &'static [f32] {
        match self {
            Self::Up2 | Self::Up4 => &GAIA_5BAND_FREQS,
            Self::Up5 | Self::Up6 | Self::Mw200 | Self::Ba1 | Self::OnixBt10 => &GAIA_10BAND_FREQS,
        }
    }

    /// `AmyAudioFragment` (UP5 / UP6) uses 0-based filter index; `AmyFilterFragment` (all others) uses 1-based.
    pub fn filter_one_based(self) -> bool {
        !matches!(self, Self::Up5 | Self::Up6)
    }

    pub fn has_gain(self) -> bool {
        matches!(self, Self::Up4 | Self::Up5 | Self::Up6)
    }

    /// UP4 & UP6 use `UP4GainActivity` (3 levels: `1=Low, 2=High/Mid, 3=Turbo/Dual`); UP5 uses 2 levels (`0=Low, 1=High`).
    pub fn gain_three_level_one_based(self) -> bool {
        matches!(self, Self::Up4 | Self::Up6)
    }

    pub fn has_dual_dac(self) -> bool {
        matches!(self, Self::Up5 | Self::Up6)
    }

    pub fn balance_max(self) -> Option<i8> {
        match self {
            Self::Up5 => Some(10),
            Self::Up6 => Some(6),
            _ => None,
        }
    }
}

/// Builds a Qualcomm GAIA v2 BR/EDR frame (`GaiaPacketBREDR.buildBytes`, no checksum).
pub fn build_gaia_packet(cmd: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len());
    out.push(GAIA_SOF);
    out.push(GAIA_VERSION_V1);
    out.push(0x00); // flags: no checksum
    out.push(payload.len() as u8);
    out.extend_from_slice(&GAIA_VENDOR_CSR.to_be_bytes());
    out.extend_from_slice(&cmd.to_be_bytes());
    out.extend_from_slice(payload);
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GaiaAck {
    pub cmd: u16,
    pub status: u8,
    pub data: Vec<u8>,
}

fn parse_gaia_ack_consumed_where(
    buf: &[u8],
    expected_cmd: u16,
    mut accept: impl FnMut(&GaiaAck) -> bool,
) -> Option<(usize, GaiaAck)> {
    let target = expected_cmd | GAIA_ACK_MASK;
    let mut i = 0usize;
    while i + 8 <= buf.len() {
        if buf[i] != GAIA_SOF || buf[i + 1] != GAIA_VERSION_V1 {
            i += 1;
            continue;
        }
        let vendor = u16::from_be_bytes([buf[i + 4], buf[i + 5]]);
        if vendor != GAIA_VENDOR_CSR {
            i += 1;
            continue;
        }
        let flags = buf[i + 2];
        let payload_len = buf[i + 3] as usize;
        let has_checksum = (flags & 0x01) != 0;
        let frame_len = 8 + payload_len + usize::from(has_checksum);
        if i + frame_len > buf.len() {
            break;
        }
        if has_checksum {
            // APK `GaiaPacketBREDR.buildBytes`: XOR of SOF..payload (excludes only checksum byte).
            let expected = buf[i..i + frame_len - 1]
                .iter()
                .fold(0u8, |acc, &b| acc ^ b);
            if buf[i + frame_len - 1] != expected {
                i += 1;
                continue;
            }
        }
        let cmd = u16::from_be_bytes([buf[i + 6], buf[i + 7]]);
        if cmd == target && payload_len >= 1 {
            let status = buf[i + 8];
            let data = buf[i + 9..i + 8 + payload_len].to_vec();
            let ack = GaiaAck { cmd, status, data };
            if accept(&ack) {
                return Some((i + frame_len, ack));
            }
            i += frame_len;
            continue;
        }
        i += frame_len;
    }
    None
}

fn parse_gaia_ack_consumed(buf: &[u8], expected_cmd: u16) -> Option<(usize, GaiaAck)> {
    parse_gaia_ack_consumed_where(buf, expected_cmd, |_| true)
}

/// Extracts all GAIA v2 ACK packets matching `expected_cmd` (or any ACK if `None`) from a byte stream.
pub fn parse_gaia_ack(buf: &[u8], expected_cmd: u16) -> Option<GaiaAck> {
    parse_gaia_ack_consumed(buf, expected_cmd).map(|(_, ack)| ack)
}

/// Extracts a `GET_EQ_PARAM` ACK whose payload matches `expected_bank` and `expected_param_id`.
/// Late ACKs for a previous band are skipped instead of being decoded as the next band.
fn parse_gaia_eq_param_ack_consumed(
    buf: &[u8],
    expected_bank: u8,
    expected_param_id: u8,
) -> Option<(usize, GaiaAck)> {
    parse_gaia_ack_consumed_where(buf, CMD_GET_EQ_PARAM, |ack| {
        parse_gaia_eq_param_ack(ack, expected_bank, expected_param_id).is_some()
    })
}

/// Decodes a `GET_EQ_PARAM` ACK only when its bank/param_id match the requested band.
pub fn parse_gaia_eq_param_ack(
    ack: &GaiaAck,
    expected_bank: u8,
    expected_param_id: u8,
) -> Option<f32> {
    if ack.cmd != (CMD_GET_EQ_PARAM | GAIA_ACK_MASK)
        || ack.status != GAIA_STATUS_SUCCESS
        || ack.data.len() < 4
        || ack.data[0] != expected_bank
        || ack.data[1] != expected_param_id
    {
        return None;
    }
    Some(decode_gaia_gain_db(ack.data[2], ack.data[3]))
}

/// Encodes gain in dB (`-12.0..=12.0`) to GAIA 1/60 dB signed big-endian `i16`.
pub fn encode_gaia_gain_db(gain_db: f32) -> [u8; 2] {
    let raw = (gain_db.clamp(-12.0, 12.0) * 60.0)
        .round()
        .clamp(-720.0, 720.0) as i16;
    raw.to_be_bytes()
}

pub fn decode_gaia_gain_db(hi: u8, lo: u8) -> f32 {
    let raw = i16::from_be_bytes([hi, lo]);
    (raw as f32 / 60.0).clamp(-12.0, 12.0)
}

/// Encodes channel balance for GAIA `0x020D` (`AmyAudioFragment`):
/// - UP6 (`-6..=6`): `val + 6` (`0..=12`, center = 6)
/// - UP5 (`-10..=10`): `0` = center, `1..=10` = L1..L10 (`-1..-10`), `11..=20` = R1..R10 (`+1..+10`)
pub fn encode_gaia_balance(balance: i8, is_up6: bool) -> u8 {
    if is_up6 {
        (balance.clamp(-6, 6) + 6) as u8
    } else {
        let b = balance.clamp(-10, 10);
        if b == 0 {
            0
        } else if b < 0 {
            b.unsigned_abs()
        } else {
            (b + 10) as u8
        }
    }
}

pub fn decode_gaia_balance(raw: u8, is_up6: bool) -> i8 {
    if is_up6 {
        (raw.min(12) as i8) - 6
    } else if raw == 0 {
        0
    } else if raw <= 10 {
        -(raw as i8)
    } else if raw <= 20 {
        (raw - 10) as i8
    } else {
        0
    }
}

fn flat_bands(freqs: &[f32]) -> Vec<PeqBand> {
    freqs
        .iter()
        .enumerate()
        .map(|(i, &freq)| PeqBand {
            index: i as u8,
            enabled: true,
            filter_type: FilterType::PK,
            freq,
            gain: 0.0,
            q: 1.41,
        })
        .collect()
}

#[derive(Default)]
struct GaiaCache {
    model: Option<GaiaModel>,
    bands: Vec<PeqBand>,
    peq_enabled: bool,
}

pub struct ShanlingGaiaDriver {
    cache: Mutex<HashMap<String, GaiaCache>>,
}

impl ShanlingGaiaDriver {
    pub fn new() -> Self {
        Self {
            cache: Mutex::new(HashMap::new()),
        }
    }

    fn model_for(&self, path: &str) -> GaiaModel {
        lock_unpoison(&self.cache)
            .get(&path.to_ascii_lowercase())
            .and_then(|c| c.model)
            .unwrap_or(GaiaModel::Up5)
    }

    fn exchange(
        ch: &SerialChannel,
        cmd: u16,
        payload: &[u8],
        timeout: Duration,
    ) -> Result<GaiaAck, String> {
        let pkt = build_gaia_packet(cmd, payload);
        ch.write_all(&pkt)?;
        ch.read_until_extract(timeout.as_millis() as u64, |buf| {
            parse_gaia_ack_consumed(buf, cmd)
        })
        .map_err(|_| format!("GAIA timeout waiting for ACK 0x{:04X}", cmd | GAIA_ACK_MASK))
    }

    fn exchange_ok(
        ch: &SerialChannel,
        cmd: u16,
        payload: &[u8],
        timeout: Duration,
    ) -> Result<GaiaAck, String> {
        let ack = Self::exchange(ch, cmd, payload, timeout)?;
        if ack.status != GAIA_STATUS_SUCCESS {
            return Err(format!(
                "GAIA command 0x{cmd:04X} rejected (status=0x{:02X})",
                ack.status
            ));
        }
        Ok(ack)
    }

    fn exchange_eq_param(
        ch: &SerialChannel,
        bank: u8,
        param_id: u8,
        timeout: Duration,
    ) -> Result<GaiaAck, String> {
        let pkt = build_gaia_packet(CMD_GET_EQ_PARAM, &[bank, param_id]);
        ch.write_all(&pkt)?;
        ch.read_until_extract(timeout.as_millis() as u64, |buf| {
            parse_gaia_eq_param_ack_consumed(buf, bank, param_id)
        })
        .map_err(|_| {
            format!(
                "GAIA timeout waiting for ACK 0x{:04X} (bank {bank}, param 0x{param_id:02X})",
                CMD_GET_EQ_PARAM | GAIA_ACK_MASK
            )
        })
    }
}

impl Default for ShanlingGaiaDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl DacDriver for ShanlingGaiaDriver {
    fn id(&self) -> &'static str {
        "shanling_gaia"
    }

    fn display_name(&self) -> &'static str {
        "Shanling / ONIX Bluetooth (GAIA)"
    }

    fn transport(&self) -> TransportKind {
        TransportKind::BluetoothSpp
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if hid.transport != TransportKind::BluetoothSpp {
            return None;
        }
        let uuid_ok = hid
            .bt_service_uuid
            .as_deref()
            .map(|u| {
                u.eq_ignore_ascii_case(GAIA_SPP_UUID) || u.eq_ignore_ascii_case(STANDARD_SPP_UUID)
            })
            .unwrap_or(false);
        if !uuid_ok {
            return None;
        }
        let product = hid.product.as_deref()?;
        let model = GaiaModel::from_bt_name(product)?;
        let freqs = model.band_freqs();

        {
            let mut guard = lock_unpoison(&self.cache);
            let entry = guard.entry(hid.path.to_ascii_lowercase()).or_default();
            entry.model = Some(model);
            if entry.bands.len() != freqs.len() {
                entry.bands = flat_bands(freqs);
            }
        }

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some(model.label().to_string()),
            peq_bands: freqs.len() as u8,
            peq_gain_min: -12.0,
            peq_gain_max: 12.0,
            peq_q_max: Some(2.0),
            shelf_q_is_slope: false,
            peq_uses_soft_eq: false,
            filter_types: vec![FilterType::PK],
            supports_ram_preview: true,
            has_peq_toggle: true,
            has_global_gain: false,
            global_gain_range_db: None,
            has_gain_mode: model.has_gain(),
            has_medium_gain: model.gain_three_level_one_based(),
            has_dac_filter: true,
            dac_filters: vec![
                DacFilter::FastLL,
                DacFilter::SlowLL,
                DacFilter::FastPC,
                DacFilter::SlowPC,
                DacFilter::NonOS,
            ],
            has_dac_work_mode: model.has_dual_dac(),
            dac_work_mode_labels: if model.has_dual_dac() {
                Some(WorkModeLabels::new("workModeSingleDac", "workModeDualDac"))
            } else {
                None
            },
            has_dac_balance: model.balance_max().is_some(),
            balance_max: model.balance_max(),
            has_mic_gain: false,
            has_led_switch: false,
            has_dre_switch: false,
            has_depop_switch: false,
            peq_slots: Vec::new(),
            extra_controls: Vec::new(),
            is_software_eq: false,
            write_only: false,
            instant_commit: true,
            ..Default::default()
        })
    }

    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let model = self.model_for(path);
        let freqs = model.band_freqs();
        let ch = SerialChannel::open_path(path, GAIA_BAUD)?;

        let peq_enabled = Self::exchange(&ch, CMD_GET_USER_EQ, &[], Duration::from_millis(350))
            .ok()
            .filter(|a| a.status == GAIA_STATUS_SUCCESS && !a.data.is_empty())
            .map(|a| a.data[0] != 0)
            .unwrap_or_else(|| {
                lock_unpoison(&self.cache)
                    .get(&path.to_ascii_lowercase())
                    .map(|c| c.peq_enabled)
                    .unwrap_or(false)
            });

        let cached_bands = lock_unpoison(&self.cache)
            .get(&path.to_ascii_lowercase())
            .map(|c| c.bands.clone())
            .filter(|b| b.len() == freqs.len())
            .unwrap_or_else(|| flat_bands(freqs));

        let mut bands = cached_bands;
        for (idx, band) in bands.iter_mut().enumerate() {
            let param_id = (((idx as u8) + 1) << 4) | PARAM_TYPE_GAIN;
            if let Ok(ack) = Self::exchange_eq_param(
                &ch,
                USER_EQ_BANK,
                param_id,
                Duration::from_millis(250),
            ) {
                // ACK payload: [status, bank, param_id, gain_hi, gain_lo] -> data[2..4]
                if let Some(gain) = parse_gaia_eq_param_ack(&ack, USER_EQ_BANK, param_id) {
                    band.gain = gain;
                }
            }
        }

        let dac_filter = Self::exchange(&ch, CMD_GET_FILTER, &[], Duration::from_millis(250))
            .ok()
            .filter(|a| a.status == GAIA_STATUS_SUCCESS && !a.data.is_empty())
            .map(|a| {
                let raw = a.data[0];
                let idx = if model.filter_one_based() {
                    raw.saturating_sub(1)
                } else {
                    raw
                };
                decode_standard_5filter(idx)
            });

        let gain_mode = if model.has_gain() {
            Self::exchange(&ch, CMD_GET_GAIN, &[], Duration::from_millis(250))
                .ok()
                .filter(|a| a.status == GAIA_STATUS_SUCCESS && !a.data.is_empty())
                .map(|a| {
                    if model.gain_three_level_one_based() {
                        match a.data[0] {
                            2 => GainMode::Medium,
                            3 => GainMode::High,
                            _ => GainMode::Low,
                        }
                    } else if a.data[0] != 0 {
                        GainMode::High
                    } else {
                        GainMode::Low
                    }
                })
        } else {
            None
        };

        let dac_work_mode = if model.has_dual_dac() {
            Self::exchange(&ch, CMD_GET_DUAL_DAC, &[], Duration::from_millis(250))
                .ok()
                .filter(|a| a.status == GAIA_STATUS_SUCCESS && !a.data.is_empty())
                .map(|a| {
                    if a.data[0] != 0 {
                        DacWorkMode::ClassH
                    } else {
                        DacWorkMode::ClassAB
                    }
                })
        } else {
            None
        };

        let dac_balance = if model.balance_max().is_some() {
            Self::exchange(&ch, CMD_GET_BALANCE, &[], Duration::from_millis(250))
                .ok()
                .filter(|a| a.status == GAIA_STATUS_SUCCESS && !a.data.is_empty())
                .map(|a| decode_gaia_balance(a.data[0], model == GaiaModel::Up6))
        } else {
            None
        };

        {
            let mut guard = lock_unpoison(&self.cache);
            let entry = guard.entry(path.to_ascii_lowercase()).or_default();
            entry.bands = bands.clone();
            entry.peq_enabled = peq_enabled;
        }

        Ok(HardwareState {
            firmware_version: None,
            peq_slot: 0,
            peq_enabled,
            global_gain_db: 0.0,
            bands,
            gain_mode,
            dac_filter,
            dac_work_mode,
            dac_balance,
            mic_gain_db: None,
            led_enabled: None,
            dre_enabled: None,
            depop_enabled: None,
            extra_values: Default::default(),
            dual_channel_peq: false,
            bands_right: Vec::new(),
            soft_dsp_extras: Default::default(),
        })
    }

    fn apply_peq_ram(
        &self,
        path: &str,
        _slot: u8,
        _global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        let model = self.model_for(path);
        let freqs = model.band_freqs();
        let ch = SerialChannel::open_path(path, GAIA_BAUD)?;

        // Select custom User EQ bank (preset 1)
        Self::exchange_ok(
            &ch,
            CMD_SET_EQ_CONTROL,
            &[USER_EQ_BANK],
            Duration::from_millis(250),
        )?;

        let mut stored = flat_bands(freqs);
        for (idx, dst) in stored.iter_mut().enumerate() {
            let eff_gain = bands
                .get(idx)
                .map(|b| {
                    if b.enabled {
                        b.gain.clamp(-12.0, 12.0)
                    } else {
                        0.0
                    }
                })
                .unwrap_or(0.0);
            dst.gain = eff_gain;
            let [hi, lo] = encode_gaia_gain_db(eff_gain);
            let param_id = (((idx as u8) + 1) << 4) | PARAM_TYPE_GAIN;
            let payload = [USER_EQ_BANK, param_id, hi, lo, 0x00];
            Self::exchange_ok(&ch, CMD_SET_EQ_PARAM, &payload, Duration::from_millis(200))?;
        }

        // Enable user EQ after updating bands
        Self::exchange_ok(&ch, CMD_SET_USER_EQ, &[1], Duration::from_millis(250))?;

        let mut guard = lock_unpoison(&self.cache);
        let entry = guard.entry(path.to_ascii_lowercase()).or_default();
        entry.bands = stored;
        entry.peq_enabled = true;
        Ok(())
    }

    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        self.set_peq_enabled(path, slot, enabled)
    }

    fn set_peq_enabled(&self, path: &str, _slot: u8, enabled: bool) -> Result<(), String> {
        let ch = SerialChannel::open_path(path, GAIA_BAUD)?;
        Self::exchange_ok(
            &ch,
            CMD_SET_USER_EQ,
            &[if enabled { 1 } else { 0 }],
            Duration::from_millis(300),
        )?;
        lock_unpoison(&self.cache)
            .entry(path.to_ascii_lowercase())
            .or_default()
            .peq_enabled = enabled;
        Ok(())
    }

    fn set_gain_mode(&self, path: &str, mode: GainMode) -> Result<(), String> {
        let model = self.model_for(path);
        if !model.has_gain() {
            return Err("Gain control is not supported by this Shanling BT model".to_string());
        }
        let val = if model.gain_three_level_one_based() {
            match mode {
                GainMode::Low => 1,
                GainMode::Medium => 2,
                GainMode::High => 3,
            }
        } else if mode == GainMode::High {
            1
        } else {
            0
        };
        let ch = SerialChannel::open_path(path, GAIA_BAUD)?;
        Self::exchange_ok(&ch, CMD_SET_GAIN, &[val], Duration::from_millis(300))?;
        Ok(())
    }

    fn set_dac_filter(&self, path: &str, filter: DacFilter) -> Result<(), String> {
        let model = self.model_for(path);
        let base = encode_standard_5filter(filter);
        let val = if model.filter_one_based() {
            base + 1
        } else {
            base
        };
        let ch = SerialChannel::open_path(path, GAIA_BAUD)?;
        Self::exchange_ok(&ch, CMD_SET_FILTER, &[val], Duration::from_millis(300))?;
        Ok(())
    }

    fn set_dac_work_mode(&self, path: &str, mode: DacWorkMode) -> Result<(), String> {
        let model = self.model_for(path);
        if !model.has_dual_dac() {
            return Err("Dual DAC switch is not supported by this Shanling BT model".to_string());
        }
        let val = if mode == DacWorkMode::ClassH { 1 } else { 0 };
        let ch = SerialChannel::open_path(path, GAIA_BAUD)?;
        Self::exchange_ok(&ch, CMD_SET_DUAL_DAC, &[val], Duration::from_millis(300))?;
        Ok(())
    }

    fn set_dac_balance(&self, path: &str, balance: i8) -> Result<(), String> {
        let model = self.model_for(path);
        if model.balance_max().is_none() {
            return Err("Balance control is not supported by this Shanling BT model".to_string());
        }
        let val = encode_gaia_balance(balance, model == GaiaModel::Up6);
        let ch = SerialChannel::open_path(path, GAIA_BAUD)?;
        Self::exchange_ok(&ch, CMD_SET_BALANCE, &[val], Duration::from_millis(300))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaia_packet_build_and_ack_parse() {
        let pkt = build_gaia_packet(CMD_SET_EQ_PARAM, &[0x01, 0x12, 0x01, 0x68, 0x00]);
        assert_eq!(
            pkt,
            vec![0xFF, 0x01, 0x00, 0x05, 0x00, 0x0A, 0x02, 0x1A, 0x01, 0x12, 0x01, 0x68, 0x00]
        );

        // Stream with leading noise + valid GET_EQ_PARAM ACK (0x829A) returning +6.0 dB (360 = 0x0168)
        let mut rx = vec![0x00, 0xAA, 0xFF, 0x01, 0x00, 0x05, 0x00, 0x0A, 0x82, 0x9A];
        rx.extend_from_slice(&[0x00, 0x01, 0x12, 0x01, 0x68]);
        let ack = parse_gaia_ack(&rx, CMD_GET_EQ_PARAM).expect("ack parsed");
        assert_eq!(ack.status, GAIA_STATUS_SUCCESS);
        assert_eq!(ack.data, vec![0x01, 0x12, 0x01, 0x68]);
        assert!((decode_gaia_gain_db(ack.data[2], ack.data[3]) - 6.0).abs() < 1e-3);
    }

    fn gaia_ack_frame(cmd: u16, payload: &[u8], checksum: bool) -> Vec<u8> {
        let mut out = vec![
            GAIA_SOF,
            GAIA_VERSION_V1,
            u8::from(checksum),
            payload.len() as u8,
        ];
        out.extend_from_slice(&GAIA_VENDOR_CSR.to_be_bytes());
        out.extend_from_slice(&(cmd | GAIA_ACK_MASK).to_be_bytes());
        out.extend_from_slice(payload);
        if checksum {
            let xor = out.iter().fold(0u8, |acc, &b| acc ^ b);
            out.push(xor);
        }
        out
    }

    #[test]
    fn gaia_eq_param_ack_requires_matching_bank_and_param_id() {
        // Late ACK for band 1 (param 0x12, +6 dB) followed by correct ACK for band 2 (param 0x22, -3 dB).
        let late = gaia_ack_frame(CMD_GET_EQ_PARAM, &[0x00, USER_EQ_BANK, 0x12, 0x01, 0x68], false);
        let current = gaia_ack_frame(
            CMD_GET_EQ_PARAM,
            &[0x00, USER_EQ_BANK, 0x22, 0xFF, 0x4C],
            false,
        );
        let mut stream = late.clone();
        stream.extend_from_slice(&current);

        let (consumed, ack) =
            parse_gaia_eq_param_ack_consumed(&stream, USER_EQ_BANK, 0x22).expect("current ack");
        assert_eq!(consumed, stream.len());
        assert_eq!(ack.data, vec![USER_EQ_BANK, 0x22, 0xFF, 0x4C]);
        assert!((parse_gaia_eq_param_ack(&ack, USER_EQ_BANK, 0x22).unwrap() + 3.0).abs() < 1e-3);
        // A late ACK must not decode as the next band.
        assert!(parse_gaia_eq_param_ack(&ack, USER_EQ_BANK, 0x12).is_none());
        assert!(parse_gaia_eq_param_ack(&ack, 0x02, 0x22).is_none());

        let late_ack = parse_gaia_ack(&late, CMD_GET_EQ_PARAM).unwrap();
        assert!(parse_gaia_eq_param_ack(&late_ack, USER_EQ_BANK, 0x22).is_none());
        // Wrong status is rejected too.
        let err_ack = GaiaAck {
            cmd: CMD_GET_EQ_PARAM | GAIA_ACK_MASK,
            status: 0x01,
            data: vec![USER_EQ_BANK, 0x22, 0x00, 0x00],
        };
        assert!(parse_gaia_eq_param_ack(&err_ack, USER_EQ_BANK, 0x22).is_none());
    }

    #[test]
    fn gaia_ack_checksum_xor_is_validated_when_flag_set() {
        let payload = [0x00, USER_EQ_BANK, 0x12, 0x01, 0x68];
        let framed = gaia_ack_frame(CMD_GET_EQ_PARAM, &payload, true);
        let ack = parse_gaia_ack(&framed, CMD_GET_EQ_PARAM).expect("valid checksum ack");
        assert_eq!(ack.status, 0x00);
        assert_eq!(ack.data, vec![USER_EQ_BANK, 0x12, 0x01, 0x68]);

        let mut bad = framed.clone();
        let last = bad.len() - 1;
        bad[last] ^= 0xFF;
        assert!(parse_gaia_ack(&bad, CMD_GET_EQ_PARAM).is_none());
    }

    #[test]
    fn gaia_gain_and_balance_codecs() {
        assert_eq!(encode_gaia_gain_db(12.0), 720i16.to_be_bytes());
        assert_eq!(encode_gaia_gain_db(-12.0), (-720i16).to_be_bytes());
        assert_eq!(encode_gaia_gain_db(0.0), [0x00, 0x00]);
        assert!((decode_gaia_gain_db(0xFD, 0x30) - (-12.0)).abs() < 1e-3);

        // UP5 balance (-10..=10): 0 -> 0, -4 -> 4, +4 -> 14
        assert_eq!(encode_gaia_balance(0, false), 0);
        assert_eq!(encode_gaia_balance(-4, false), 4);
        assert_eq!(encode_gaia_balance(4, false), 14);
        assert_eq!(decode_gaia_balance(0, false), 0);
        assert_eq!(decode_gaia_balance(4, false), -4);
        assert_eq!(decode_gaia_balance(14, false), 4);

        // UP6 balance (-6..=6): -6 -> 0, 0 -> 6, +6 -> 12
        assert_eq!(encode_gaia_balance(-6, true), 0);
        assert_eq!(encode_gaia_balance(0, true), 6);
        assert_eq!(encode_gaia_balance(6, true), 12);
        assert_eq!(decode_gaia_balance(0, true), -6);
        assert_eq!(decode_gaia_balance(6, true), 0);
        assert_eq!(decode_gaia_balance(12, true), 6);
    }

    #[test]
    fn gaia_model_matching() {
        assert_eq!(
            GaiaModel::from_bt_name("Shanling UP4(22)"),
            Some(GaiaModel::Up4)
        );
        assert_eq!(
            GaiaModel::from_bt_name("Shanling UP5"),
            Some(GaiaModel::Up5)
        );
        assert_eq!(
            GaiaModel::from_bt_name("Shanling UP6"),
            Some(GaiaModel::Up6)
        );
        assert_eq!(
            GaiaModel::from_bt_name("Shanling MW200"),
            Some(GaiaModel::Mw200)
        );
        assert_eq!(
            GaiaModel::from_bt_name("Shanling BA1"),
            Some(GaiaModel::Ba1)
        );
        assert_eq!(
            GaiaModel::from_bt_name("ONIX BT10"),
            Some(GaiaModel::OnixBt10)
        );
        assert_eq!(GaiaModel::from_bt_name("Sony WH-1000XM5"), None);
    }
}
