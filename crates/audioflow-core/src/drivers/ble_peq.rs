//! Verified Bluetooth Low Energy (BLE GATT) DAC & headphone drivers built on `ble_io`:
//!
//! 1. **Qudelix 5K / 5K+ / T71 BLE (`qudelix_ble`)** — GAIA-over-BLE (`00001100-d102-11e1-9b23-00025b00a5a5`),
//!    verified from `FrankieMa77/qudelix` (`BLETransport.swift` & `GaiaFraming.swift`), reusing
//!    `qudelix.rs` V3 preset bitstream parser and band parameter encoder.
//! 2. **FiiO BLE (`fiio_ble`, EH11 / EH13)** — FiiO `F1 10` protocol over GATT
//!    (`00001100-04a5-1000-1000-40ed981a04a5`), verified from `jeromeof/devicePEQ` (`fiioBleHandler.js`),
//!    reusing `spp_peq.rs` `F1 10` codecs + EQ toggle (`03 01` / `13 01`).
//! 3. **Airoha BLE (`airoha_ble`, Audeze Maxwell)** — Airoha 10-band PEQ over GATT
//!    (`5052494d-2dab-0341-6972-6f6861424c45`), verified from `jeromeof/devicePEQ` (`airohaBleHandler.js`).
//! 4. **WalkPlay BLE (`walkplay_ble`, WalkPlay/TTGK BLE dongles)** — 64B `0x4B` tunnel over GATT
//!    (`0xFF12` / `0xAB00`, `0xAB02` / `0xFF20`), verified from `jeromeof/devicePEQ` (`walkplayBleHandler.js`),
//!    reusing `walkplay.rs` biquad/band encoder with BLE-safe commit (`0x0A` + `0x04`, never `0x05`/`0x17`).

use std::collections::HashMap;
use std::sync::Mutex;
#[cfg(windows)]
use std::thread;
#[cfg(windows)]
use std::time::{Duration, Instant};

#[cfg(windows)]
use crate::drivers::ble_io::{BleChannel, BleWriteMode};
use crate::drivers::{qudelix, spp_peq, walkplay, DacDriver, HidDeviceInfo, TransportKind};
use crate::model::{
    default_band_freq, default_peq_band, DacFilter, DriverCapabilities, ExtraControlSpec,
    FilterType, GainMode, HardwareState, PeqBand,
};
use crate::state::lock_unpoison;

// ============================================================================
// 1. Qudelix 5K / 5K+ / T71 BLE (`qudelix_ble`)
// ============================================================================

pub const QUDELIX_BLE_SERVICE: &str = "00001100-d102-11e1-9b23-00025b00a5a5";
pub const QUDELIX_BLE_TX_CHAR: &str = "00001101-d102-11e1-9b23-00025b00a5a5";
pub const QUDELIX_BLE_RX_CHAR: &str = "00001102-d102-11e1-9b23-00025b00a5a5";

pub const QUDELIX_GAIA_VENDOR_PRIMARY: u16 = 0xF001;
pub const QUDELIX_GAIA_VENDOR_MK2: u16 = 0xF003;

/// Encodes a Qudelix BLE GAIA command frame: `[vendor_hi, vendor_lo, cmd_hi, cmd_lo, data...]`.
pub fn build_qudelix_ble_frame(vendor: u16, cmd_id: u16, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + data.len());
    out.extend_from_slice(&vendor.to_be_bytes());
    out.extend_from_slice(&cmd_id.to_be_bytes());
    out.extend_from_slice(data);
    out
}

/// Decodes a Qudelix BLE GAIA response frame `[vendor_hi, vendor_lo, cmd_hi, cmd_lo, status, payload...]`
/// into `(prefixed_hid_like_report, status)` suitable for `qudelix::QudelixPresetAssembler::feed_report`.
pub fn decode_qudelix_ble_frame(raw: &[u8]) -> Option<(u16, Vec<u8>, u8)> {
    if raw.len() < 5 {
        return None;
    }
    let vendor = u16::from_be_bytes([raw[0], raw[1]]);
    if vendor != QUDELIX_GAIA_VENDOR_PRIMARY && vendor != QUDELIX_GAIA_VENDOR_MK2 {
        return None;
    }
    let status = raw[4];
    let payload = &raw[5..];
    if payload.len() + 2 > 0xFF {
        return None;
    }
    // Prepend REPORT_ID_RX_PRIMARY so QudelixPresetAssembler::feed_report never mistakes a length
    // byte of 1 or 9 for a HID Report ID.
    let mut rep = Vec::with_capacity(4 + payload.len());
    rep.push(qudelix::REPORT_ID_RX_PRIMARY);
    rep.push((payload.len() + 2) as u8);
    rep.push(raw[2] & 0x7F);
    rep.push(raw[3]);
    rep.extend_from_slice(payload);
    Some((vendor, rep, status))
}

pub struct QudelixBleDriver {
    vendors: Mutex<HashMap<String, u16>>,
    band_counts: Mutex<HashMap<String, u8>>,
}

impl QudelixBleDriver {
    pub fn new() -> Self {
        Self {
            vendors: Mutex::new(HashMap::new()),
            band_counts: Mutex::new(HashMap::new()),
        }
    }

    #[cfg(windows)]
    fn band_count_for(&self, path: &str) -> usize {
        lock_unpoison(&self.band_counts)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or(10) as usize
    }

    #[cfg(windows)]
    fn send_cmd(ch: &BleChannel, vendor: u16, cmd_id: u16, data: &[u8]) -> Result<(), String> {
        let frame = build_qudelix_ble_frame(vendor, cmd_id, data);
        ch.write(&frame, BleWriteMode::PreferWithResponse)?;
        thread::sleep(Duration::from_millis(20));
        Ok(())
    }

    #[cfg(windows)]
    fn vendor_for(&self, path: &str, ch: &BleChannel) -> u16 {
        let key = path.to_ascii_lowercase();
        if let Some(&cached) = lock_unpoison(&self.vendors).get(&key) {
            return cached;
        }
        ch.drain_rx();
        for &candidate in &[QUDELIX_GAIA_VENDOR_PRIMARY, QUDELIX_GAIA_VENDOR_MK2] {
            if Self::send_cmd(ch, candidate, qudelix::CMD_REQ_INIT_DATA, &[]).is_ok() {
                if let Some(raw) = ch.read_chunk(250) {
                    if let Some((v, _, status)) = decode_qudelix_ble_frame(&raw) {
                        if status == 0 {
                            lock_unpoison(&self.vendors).insert(key, v);
                            return v;
                        }
                    }
                }
            }
        }
        QUDELIX_GAIA_VENDOR_PRIMARY
    }
}

impl DacDriver for QudelixBleDriver {
    fn id(&self) -> &'static str {
        "qudelix_ble"
    }

    fn display_name(&self) -> &'static str {
        "Qudelix (BLE)"
    }

    fn transport(&self) -> TransportKind {
        TransportKind::BluetoothBle
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if hid.transport != TransportKind::BluetoothBle {
            return None;
        }
        let prod_lc = hid.product.as_deref().unwrap_or("").to_ascii_lowercase();
        if !prod_lc.contains("qudelix") {
            return None;
        }
        let is_t71 = prod_lc.contains("t71");
        let bands = if is_t71 { 20u8 } else { 10u8 };
        lock_unpoison(&self.band_counts).insert(hid.path.to_ascii_lowercase(), bands);
        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some(if is_t71 {
                "Qudelix T71 BLE GATT (20B PEQ)".to_string()
            } else {
                "Qudelix 5K BLE GATT (10B PEQ)".to_string()
            }),
            peq_bands: bands,
            peq_gain_min: -12.0,
            peq_gain_max: 12.0,
            peq_q_max: None,
            shelf_q_is_slope: false,
            peq_uses_soft_eq: false,
            filter_types: vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::HSQ,
                FilterType::LP,
                FilterType::HP,
            ],
            supports_ram_preview: true,
            has_peq_toggle: true,
            has_global_gain: true,
            global_gain_range_db: None,
            has_gain_mode: false,
            has_medium_gain: false,
            has_dac_filter: false,
            dac_filters: Vec::new(),
            has_dac_work_mode: false,
            dac_work_mode_labels: None,
            has_dac_balance: false,
            balance_max: None,
            has_mic_gain: false,
            has_led_switch: false,
            has_dre_switch: false,
            has_depop_switch: false,
            peq_slots: Vec::new(),
            extra_controls: Vec::new(),
            is_software_eq: false,
            write_only: false,
            instant_commit: false,
            ..Default::default()
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let ch = BleChannel::open(
            path,
            QUDELIX_BLE_SERVICE,
            QUDELIX_BLE_TX_CHAR,
            QUDELIX_BLE_RX_CHAR,
        )?;
        let vendor = self.vendor_for(path, &ch);
        let _ = Self::send_cmd(&ch, vendor, qudelix::CMD_REQ_DEV_CONFIG, &[0x3C]);
        let _ = Self::send_cmd(&ch, vendor, qudelix::CMD_REQ_DEV_CONFIG, &[0xC0]);
        let _ = Self::send_cmd(&ch, vendor, qudelix::CMD_REQ_DEV_STATUS, &[0x04]);
        Self::send_cmd(&ch, vendor, qudelix::CMD_REQ_EQ_PRESET, &[0x03])?;

        let target = caps.peq_bands as usize;
        let mut assembler = qudelix::QudelixPresetAssembler::for_bands(target);
        let deadline = Instant::now() + Duration::from_millis(2400);
        let mut preset_buf = None;
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(25, 250) as u64;
            let Some(raw) = ch.read_chunk(rem) else {
                continue;
            };
            if let Some((_, rep, status)) = decode_qudelix_ble_frame(&raw) {
                if status != 0 {
                    continue;
                }
                if let Some(full) = assembler.feed_report(&rep) {
                    preset_buf = Some(full);
                    break;
                }
            }
        }
        let Some(preset_buf) = preset_buf else {
            return Err("Qudelix BLE preset read timed out or was incomplete".to_string());
        };

        let (global_gain_db, bands) =
            qudelix::parse_user_eq_preset_v3_bands(&preset_buf, target);

        Ok(HardwareState {
            firmware_version: None,
            peq_slot: 0,
            peq_enabled: true,
            global_gain_db,
            bands,
            gain_mode: None,
            dac_filter: None,
            dac_work_mode: None,
            dac_balance: None,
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

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("Qudelix BLE requires Windows".to_string())
    }

    #[cfg(windows)]
    fn apply_peq_ram(
        &self,
        path: &str,
        _slot: u8,
        global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        let ch = BleChannel::open(
            path,
            QUDELIX_BLE_SERVICE,
            QUDELIX_BLE_TX_CHAR,
            QUDELIX_BLE_RX_CHAR,
        )?;
        let vendor = self.vendor_for(path, &ch);
        Self::send_cmd(
            &ch,
            vendor,
            qudelix::CMD_SET_EQ_ENABLE,
            &[qudelix::GROUP_USR, 1],
        )?;
        Self::send_cmd(
            &ch,
            vendor,
            qudelix::CMD_SET_EQ_TYPE,
            &[qudelix::GROUP_USR, 1],
        )?;

        let pregain_scaled =
            (global_gain_db.clamp(-12.0, 12.0) * qudelix::GAIN_SCALE).round() as i16;
        let [pg_hi, pg_lo] = pregain_scaled.to_be_bytes();
        Self::send_cmd(
            &ch,
            vendor,
            qudelix::CMD_SET_EQ_PREGAIN,
            &[qudelix::GROUP_USR, qudelix::CH_MASK_BOTH, 0, pg_hi, pg_lo],
        )?;

        let max_bands = self.band_count_for(path);
        for band in bands.iter().take(max_bands) {
            let payload = qudelix::encode_qudelix_band_param(band);
            Self::send_cmd(&ch, vendor, qudelix::CMD_SET_EQ_BAND_PARAM, &payload)?;
        }
        Ok(())
    }

    #[cfg(not(windows))]
    fn apply_peq_ram(
        &self,
        _path: &str,
        _slot: u8,
        _global_gain_db: f32,
        _bands: &[PeqBand],
    ) -> Result<(), String> {
        Err("Qudelix BLE requires Windows".to_string())
    }

    #[cfg(windows)]
    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        let ch = BleChannel::open(
            path,
            QUDELIX_BLE_SERVICE,
            QUDELIX_BLE_TX_CHAR,
            QUDELIX_BLE_RX_CHAR,
        )?;
        let vendor = self.vendor_for(path, &ch);
        Self::send_cmd(
            &ch,
            vendor,
            qudelix::CMD_SET_EQ_ENABLE,
            &[qudelix::GROUP_USR, if enabled { 1 } else { 0 }],
        )?;
        Self::send_cmd(&ch, vendor, qudelix::CMD_SAVE_EQ_PRESET, &[slot])
    }

    #[cfg(not(windows))]
    fn commit_peq_flash(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("Qudelix BLE requires Windows".to_string())
    }

    #[cfg(windows)]
    fn set_peq_enabled(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        let ch = BleChannel::open(
            path,
            QUDELIX_BLE_SERVICE,
            QUDELIX_BLE_TX_CHAR,
            QUDELIX_BLE_RX_CHAR,
        )?;
        let vendor = self.vendor_for(path, &ch);
        Self::send_cmd(
            &ch,
            vendor,
            qudelix::CMD_SET_EQ_ENABLE,
            &[qudelix::GROUP_USR, if enabled { 1 } else { 0 }],
        )?;
        if enabled {
            let _ = Self::send_cmd(&ch, vendor, qudelix::CMD_LOAD_EQ_PRESET, &[slot]);
        }
        Ok(())
    }

    #[cfg(not(windows))]
    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("Qudelix BLE requires Windows".to_string())
    }
}

// ============================================================================
// 2. FiiO BLE (`fiio_ble`: EH11 / EH13)
// ============================================================================

pub const FIIO_BLE_SERVICE: &str = "00001100-04a5-1000-1000-40ed981a04a5";
pub const FIIO_BLE_TX_CHAR: &str = "00001101-04a5-1000-1000-40ed981a04a5";
pub const FIIO_BLE_RX_CHAR: &str = "00001102-04a5-1000-1000-40ed981a04a5";

/// Builds the FiiO BLE EQ enable query (`F1 10 00 08 03 01 01 FF`).
pub fn build_fiio_ble_eq_enabled_query() -> Vec<u8> {
    spp_peq::build_fiio_spp_packet(0x03, 0x01, &[0x01])
}

/// Builds the FiiO BLE EQ enable setter (`F1 10 00 09 13 01 01 <0|1> FF`).
pub fn build_fiio_ble_eq_enabled_set(enabled: bool) -> Vec<u8> {
    spp_peq::build_fiio_spp_packet(0x13, 0x01, &[0x01, if enabled { 1 } else { 0 }])
}

fn extract_fiio_ble_frame_consumed(
    buf: &[u8],
    expect_cmd1: u8,
    expect_cmd2: u8,
) -> Option<(usize, Vec<u8>)> {
    let mut i = 0;
    while i + 6 <= buf.len() {
        if buf[i] == 0xF1 && buf[i + 1] == 0x10 {
            let total_len = u16::from_be_bytes([buf[i + 2], buf[i + 3]]) as usize;
            if total_len >= 7 && i + total_len <= buf.len() && buf[i + total_len - 1] == 0xFF {
                if buf[i + 4] == expect_cmd1 && buf[i + 5] == expect_cmd2 {
                    return Some((i + total_len, buf[i..i + total_len].to_vec()));
                }
                i += total_len;
                continue;
            }
        }
        i += 1;
    }
    None
}

/// Extracts the first complete `F1 10 ... FF` frame matching `(cmd1, cmd2)` from a byte buffer.
pub fn extract_fiio_ble_frame(buf: &[u8], expect_cmd1: u8, expect_cmd2: u8) -> Option<Vec<u8>> {
    extract_fiio_ble_frame_consumed(buf, expect_cmd1, expect_cmd2).map(|(_, frame)| frame)
}

pub struct FiioBleDriver;

impl FiioBleDriver {
    pub fn new() -> Self {
        Self
    }
}

impl DacDriver for FiioBleDriver {
    fn id(&self) -> &'static str {
        "fiio_ble"
    }

    fn display_name(&self) -> &'static str {
        "FiiO (BLE)"
    }

    fn transport(&self) -> TransportKind {
        TransportKind::BluetoothBle
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if hid.transport != TransportKind::BluetoothBle {
            return None;
        }
        let up = hid.product.as_deref().unwrap_or("").to_ascii_uppercase();
        if !(up.contains("FIIO") && (up.contains("EH11") || up.contains("EH13"))) {
            return None;
        }
        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some("FiiO BLE GATT (10B PEQ)".to_string()),
            peq_bands: 10,
            peq_gain_min: -20.0,
            peq_gain_max: 20.0,
            peq_q_max: Some(10.0),
            shelf_q_is_slope: false,
            peq_uses_soft_eq: false,
            filter_types: vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ],
            supports_ram_preview: true,
            has_peq_toggle: true,
            has_global_gain: false,
            global_gain_range_db: None,
            has_gain_mode: false,
            has_medium_gain: false,
            has_dac_filter: false,
            dac_filters: Vec::new(),
            has_dac_work_mode: false,
            dac_work_mode_labels: None,
            has_dac_balance: false,
            balance_max: None,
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

    #[cfg(windows)]
    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let ch = BleChannel::open(path, FIIO_BLE_SERVICE, FIIO_BLE_TX_CHAR, FIIO_BLE_RX_CHAR)?;
        // Best-effort handshake (EH11/EH13 firmware init)
        let _ = ch.write(
            &spp_peq::build_fiio_spp_packet(0x00, 0x02, &[0x01]),
            BleWriteMode::PreferWithResponse,
        );
        thread::sleep(Duration::from_millis(40));

        // Query EQ bands (0x03 0x0D [0x01, 0x00, 0x09])
        ch.drain_rx();
        let req = spp_peq::build_fiio_spp_packet(0x03, 0x0D, &[0x01, 0x00, 0x09]);
        ch.write(&req, BleWriteMode::PreferWithResponse)?;
        let frame =
            ch.read_until_extract(2500, |buf| extract_fiio_ble_frame_consumed(buf, 0x03, 0x0D))?;
        let bands = spp_peq::parse_fiio_spp_eq_response(&frame)?;

        // Query EQ enabled toggle (0x03 0x01 [0x01])
        let peq_enabled = if ch
            .write(
                &build_fiio_ble_eq_enabled_query(),
                BleWriteMode::PreferWithResponse,
            )
            .is_ok()
        {
            ch.read_until_extract(900, |buf| extract_fiio_ble_frame_consumed(buf, 0x03, 0x01))
                .ok()
                .and_then(|f| f.get(7).copied())
                .map(|v| v == 1)
                .unwrap_or(true)
        } else {
            true
        };

        Ok(HardwareState {
            firmware_version: None,
            peq_slot: 0,
            peq_enabled,
            global_gain_db: 0.0,
            bands,
            gain_mode: None,
            dac_filter: None,
            dac_work_mode: None,
            dac_balance: None,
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

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("FiiO BLE requires Windows".to_string())
    }

    #[cfg(windows)]
    fn apply_peq_ram(
        &self,
        path: &str,
        _slot: u8,
        _global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        let ch = BleChannel::open(path, FIIO_BLE_SERVICE, FIIO_BLE_TX_CHAR, FIIO_BLE_RX_CHAR)?;
        for (i, band) in bands.iter().take(10).enumerate() {
            let pkt = spp_peq::build_fiio_spp_band_write(i as u8, band);
            ch.write(&pkt, BleWriteMode::PreferWithResponse)?;
            thread::sleep(Duration::from_millis(45));
        }
        Ok(())
    }

    #[cfg(not(windows))]
    fn apply_peq_ram(
        &self,
        _path: &str,
        _slot: u8,
        _global_gain_db: f32,
        _bands: &[PeqBand],
    ) -> Result<(), String> {
        Err("FiiO BLE requires Windows".to_string())
    }

    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        self.set_peq_enabled(path, slot, enabled)
    }

    #[cfg(windows)]
    fn set_peq_enabled(&self, path: &str, _slot: u8, enabled: bool) -> Result<(), String> {
        let ch = BleChannel::open(path, FIIO_BLE_SERVICE, FIIO_BLE_TX_CHAR, FIIO_BLE_RX_CHAR)?;
        ch.write(
            &build_fiio_ble_eq_enabled_set(enabled),
            BleWriteMode::PreferWithResponse,
        )
    }

    #[cfg(not(windows))]
    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("FiiO BLE requires Windows".to_string())
    }
}

// ============================================================================
// 3. Airoha BLE (`airoha_ble`: Audeze Maxwell)
// ============================================================================

pub const AIROHA_BLE_SERVICE: &str = "5052494d-2dab-0341-6972-6f6861424c45";
pub const AIROHA_BLE_TX_CHAR: &str = "43484152-2dab-3241-6972-6f6861424c45";
pub const AIROHA_BLE_RX_CHAR: &str = "43484152-2dab-3141-6972-6f6861424c45";

const AIROHA_BLE_NUM_BANDS: usize = 10;
const AIROHA_BLE_RSP_LEN: usize = 193;

/// Builds Airoha BLE preset read packet (`05 5A 06 00 00 0A <slot> EF E8 03`).
pub fn build_airoha_ble_read(slot: u8) -> [u8; 10] {
    [
        0x05,
        0x5A,
        0x06,
        0x00,
        0x00,
        0x0A,
        slot.min(3),
        0xEF,
        0xE8,
        0x03,
    ]
}

/// Builds Airoha BLE 193-byte 10-band PEQ write packet (`05 5A BD 00 01 0A 00 EF 01 00 00 00 00 ...`).
pub fn build_airoha_ble_write(bands: &[PeqBand]) -> Vec<u8> {
    let mut out = Vec::with_capacity(AIROHA_BLE_RSP_LEN);
    out.extend_from_slice(&[
        0x05, 0x5A, 0xBD, 0x00, 0x01, 0x0A, 0x00, 0xEF, 0x01, 0x00, 0x00, 0x00, 0x00,
    ]);
    for i in 0..AIROHA_BLE_NUM_BANDS {
        let (ftype, freq_hz, gain_db, q_val) = match bands.get(i) {
            Some(b) if b.enabled => {
                let ft = match b.filter_type {
                    FilterType::LSQ => 3u8,
                    FilterType::HSQ => 4u8,
                    _ => 2u8,
                };
                (
                    ft,
                    b.freq.clamp(20.0, 20_000.0),
                    b.gain.clamp(-12.0, 12.0),
                    b.q.clamp(0.1, 16.0),
                )
            }
            Some(b) => (2u8, b.freq.clamp(20.0, 20_000.0), 0.0, b.q.clamp(0.1, 16.0)),
            None => (2u8, default_band_freq(i, AIROHA_BLE_NUM_BANDS), 0.0, 1.0),
        };
        out.push(0x01);
        out.push(ftype);
        out.extend_from_slice(&((freq_hz * 100.0).round() as u32).to_le_bytes());
        out.extend_from_slice(&((gain_db * 100.0).round() as i32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // bandwidth unused
        out.extend_from_slice(&((q_val * 100.0).round() as u32).to_le_bytes());
    }
    out
}

fn parse_airoha_ble_response_consumed(buf: &[u8]) -> Option<(usize, (bool, Vec<PeqBand>))> {
    let start = buf.windows(3).position(|w| w == [0x05, 0x5B, 0xBD])?;
    if buf.len() - start < AIROHA_BLE_RSP_LEN {
        return None;
    }
    let parsed = parse_airoha_ble_response(&buf[start..])?;
    Some((start + AIROHA_BLE_RSP_LEN, parsed))
}

/// Parses an Airoha BLE 193-byte `05 5B BD` PEQ response into `(eq_enabled, bands)`.
pub fn parse_airoha_ble_response(buf: &[u8]) -> Option<(bool, Vec<PeqBand>)> {
    let start = buf.windows(3).position(|w| w == [0x05, 0x5B, 0xBD])?;
    let data = &buf[start..];
    if data.len() < AIROHA_BLE_RSP_LEN {
        return None;
    }
    let num_bands = (data[5] as usize).min(AIROHA_BLE_NUM_BANDS);
    let eq_enabled = data[8] == 1;
    let mut bands = Vec::with_capacity(AIROHA_BLE_NUM_BANDS);
    for i in 0..num_bands {
        let off = 13 + i * 18;
        let ftype = match data[off + 1] {
            3 => FilterType::LSQ,
            4 => FilterType::HSQ,
            _ => FilterType::PK,
        };
        let freq_raw =
            u32::from_le_bytes([data[off + 2], data[off + 3], data[off + 4], data[off + 5]]);
        let gain_raw =
            i32::from_le_bytes([data[off + 6], data[off + 7], data[off + 8], data[off + 9]]);
        let q_raw = u32::from_le_bytes([
            data[off + 14],
            data[off + 15],
            data[off + 16],
            data[off + 17],
        ]);
        let freq = if freq_raw >= 2000 {
            (freq_raw as f32 / 100.0).clamp(20.0, 20_000.0)
        } else {
            default_band_freq(i, AIROHA_BLE_NUM_BANDS)
        };
        let gain = (gain_raw as f32 / 100.0).clamp(-12.0, 12.0);
        let q = if q_raw >= 10 {
            (q_raw as f32 / 100.0).clamp(0.1, 16.0)
        } else {
            1.0
        };
        bands.push(PeqBand {
            index: i as u8,
            enabled: true,
            filter_type: ftype,
            freq,
            gain,
            q,
        });
    }
    while bands.len() < AIROHA_BLE_NUM_BANDS {
        let idx = bands.len();
        bands.push(default_peq_band(
            idx as u8,
            default_band_freq(idx, AIROHA_BLE_NUM_BANDS),
        ));
    }
    Some((eq_enabled, bands))
}

pub struct AirohaBleDriver;

impl AirohaBleDriver {
    pub fn new() -> Self {
        Self
    }
}

impl DacDriver for AirohaBleDriver {
    fn id(&self) -> &'static str {
        "airoha_ble"
    }

    fn display_name(&self) -> &'static str {
        "Audeze / Airoha (BLE)"
    }

    fn transport(&self) -> TransportKind {
        TransportKind::BluetoothBle
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if hid.transport != TransportKind::BluetoothBle {
            return None;
        }
        let up = hid.product.as_deref().unwrap_or("").to_ascii_uppercase();
        if !(up.contains("MAXWELL") || up.contains("AUDEZE")) {
            return None;
        }
        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some("Airoha BLE GATT (10B PEQ)".to_string()),
            peq_bands: 10,
            peq_gain_min: -12.0,
            peq_gain_max: 12.0,
            peq_q_max: None,
            shelf_q_is_slope: false,
            peq_uses_soft_eq: false,
            filter_types: vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ],
            supports_ram_preview: true,
            has_peq_toggle: false,
            has_global_gain: false,
            global_gain_range_db: None,
            has_gain_mode: false,
            has_medium_gain: false,
            has_dac_filter: false,
            dac_filters: Vec::new(),
            has_dac_work_mode: false,
            dac_work_mode_labels: None,
            has_dac_balance: false,
            balance_max: None,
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

    #[cfg(windows)]
    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let ch = BleChannel::open(
            path,
            AIROHA_BLE_SERVICE,
            AIROHA_BLE_TX_CHAR,
            AIROHA_BLE_RX_CHAR,
        )?;
        ch.drain_rx();
        ch.write(
            &build_airoha_ble_read(0),
            BleWriteMode::PreferWithoutResponse,
        )?;
        let (peq_enabled, bands) =
            ch.read_until_extract(4000, parse_airoha_ble_response_consumed)?;
        Ok(HardwareState {
            firmware_version: None,
            peq_slot: 0,
            peq_enabled,
            global_gain_db: 0.0,
            bands,
            gain_mode: None,
            dac_filter: None,
            dac_work_mode: None,
            dac_balance: None,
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

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("Airoha BLE requires Windows".to_string())
    }

    #[cfg(windows)]
    fn apply_peq_ram(
        &self,
        path: &str,
        _slot: u8,
        _global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        let ch = BleChannel::open(
            path,
            AIROHA_BLE_SERVICE,
            AIROHA_BLE_TX_CHAR,
            AIROHA_BLE_RX_CHAR,
        )?;
        let pkt = build_airoha_ble_write(bands);
        ch.write(&pkt, BleWriteMode::PreferWithoutResponse)
    }

    #[cfg(not(windows))]
    fn apply_peq_ram(
        &self,
        _path: &str,
        _slot: u8,
        _global_gain_db: f32,
        _bands: &[PeqBand],
    ) -> Result<(), String> {
        Err("Airoha BLE requires Windows".to_string())
    }

    fn commit_peq_flash(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Ok(())
    }

    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("Airoha BLE does not expose a separate EQ enable toggle".to_string())
    }
}

// ============================================================================
// 4. WalkPlay BLE (`walkplay_ble`: WalkPlay / TTGK BLE dongles)
// ============================================================================

pub const WALKPLAY_BLE_SERVICES: &[&str] = &[
    "0000ff12-0000-1000-8000-00805f9b34fb",
    "0000ab00-0000-1000-8000-00805f9b34fb",
];
pub const WALKPLAY_BLE_DATA_CHARS: &[&str] = &[
    "0000ab02-0000-1000-8000-00805f9b34fb",
    "0000ff20-0000-1000-8000-00805f9b34fb",
];
pub const WALKPLAY_BLE_NOTIFY_CHARS: &[&str] = &[
    "0000ab02-0000-1000-8000-00805f9b34fb",
    "0000ff20-0000-1000-8000-00805f9b34fb",
    "0000ab01-0000-1000-8000-00805f9b34fb",
];

const WP_BLE_REPORT_ID: u8 = 0x4B;
const WP_BLE_WRITE: u8 = 0x01;
const WP_BLE_READ: u8 = 0x80;
const WP_BLE_FRAME_LEN: usize = 64;
const WP_BLE_EQ_GROUP_PAYLOAD: usize = 58;
const WP_BLE_DEFAULT_SLOT: u8 = 101;

/// Builds a 64-byte zero-padded WalkPlay BLE frame `[0x4B, dir, cmd, len=payload.len()+2, payload...]`.
pub fn build_walkplay_ble_frame(direction: u8, cmd: u8, payload: &[u8]) -> Vec<u8> {
    let total = (payload.len() + 6).max(WP_BLE_FRAME_LEN);
    let mut frame = vec![0u8; total];
    frame[0] = WP_BLE_REPORT_ID;
    frame[1] = direction;
    frame[2] = cmd;
    frame[3] = ((payload.len() + 2) & 0xFF) as u8;
    frame[4..4 + payload.len()].copy_from_slice(payload);
    frame
}

/// Builds the 64B WalkPlay BLE PEQ band write frame (`cmd=0x09`, 58B zero-padded payload).
pub fn build_walkplay_ble_band_write_for_scheme(
    band: &PeqBand,
    slot: u8,
    scheme: Option<u8>,
) -> Vec<u8> {
    let usb_pkt = walkplay::build_peq_write_packet_for_scheme(band, slot, scheme);
    let mut payload = vec![0u8; WP_BLE_EQ_GROUP_PAYLOAD];
    let src = usb_pkt.get(3..).unwrap_or(&[]);
    let copy_len = src.len().min(WP_BLE_EQ_GROUP_PAYLOAD);
    payload[..copy_len].copy_from_slice(&src[..copy_len]);
    build_walkplay_ble_frame(WP_BLE_WRITE, 0x09, &payload)
}

/// Builds WalkPlay BLE global gain write frame (`cmd=0x03`, `[0x00, gain_i8]`).
pub fn build_walkplay_ble_global_gain(gain_db: f32) -> Vec<u8> {
    let g = gain_db.round().clamp(-12.0, 12.0) as i8;
    build_walkplay_ble_frame(WP_BLE_WRITE, 0x03, &[0x00, g as u8])
}

/// Builds WalkPlay BLE safe apply (`0x0A [0]`) and save (`0x04 [0]`) frames.
/// NEVER emits USB `0x05` (ERASE_FLASH on BLE) or `0x17` (RESTORE_FACTORY on BLE).
pub fn build_walkplay_ble_apply() -> Vec<u8> {
    build_walkplay_ble_frame(WP_BLE_WRITE, 0x0A, &[0x00])
}

pub fn build_walkplay_ble_save() -> Vec<u8> {
    build_walkplay_ble_frame(WP_BLE_WRITE, 0x04, &[0x00])
}

/// Builds WalkPlay BLE DAC filter write (`cmd=0x11`, 0-based `0..=4`, unlike USB's 1-based `1..=5`).
pub fn build_walkplay_ble_dac_filter(filter: DacFilter) -> Vec<u8> {
    let code = match filter {
        DacFilter::FastLL => 0u8,
        DacFilter::FastPC => 1,
        DacFilter::SlowLL => 2,
        DacFilter::SlowPC => 3,
        DacFilter::NonOS => 4,
    };
    build_walkplay_ble_frame(WP_BLE_WRITE, 0x11, &[code])
}

/// Builds WalkPlay BLE gain mode write (`cmd=0x18`, `0 = Low`, `2 = High`).
pub fn build_walkplay_ble_gain_mode(mode: GainMode) -> Vec<u8> {
    let raw = match mode {
        GainMode::Low => 0u8,
        GainMode::Medium | GainMode::High => 2u8,
    };
    build_walkplay_ble_frame(WP_BLE_WRITE, 0x18, &[raw])
}

/// Builds WalkPlay BLE mic gain write (`cmd=0x02`, same raw register as USB).
pub fn build_walkplay_ble_mic_gain(gain_db: f32) -> Vec<u8> {
    let (lo, hi) = walkplay::encode_mic_gain(gain_db);
    build_walkplay_ble_frame(WP_BLE_WRITE, 0x02, &[lo, hi])
}

/// Builds WalkPlay BLE mic denoise / ENC write (`cmd=0x31`, inverted: `0 = On, 1 = Off`).
pub fn build_walkplay_ble_denoise(enabled: bool) -> Vec<u8> {
    build_walkplay_ble_frame(WP_BLE_WRITE, 0x31, &[u8::from(!enabled)])
}

/// Parses WalkPlay BLE `CHIP_ID` response (`cmd == 0x27 || 0x0E`) -> `(vid, pid)`.
pub fn parse_walkplay_ble_chip_id(frame: &[u8]) -> Option<(u16, u16)> {
    if frame.len() < 8 || frame[0] != WP_BLE_REPORT_ID || (frame[2] != 0x27 && frame[2] != 0x0E) {
        return None;
    }
    let vid = u16::from_le_bytes([frame[4], frame[5]]);
    let pid = u16::from_le_bytes([frame[6], frame[7]]);
    if vid == 0 && pid == 0 {
        return None;
    }
    Some((vid, pid))
}

pub struct WalkPlayBleDriver {
    schemes: Mutex<HashMap<String, u8>>,
}

impl WalkPlayBleDriver {
    pub fn new() -> Self {
        Self {
            schemes: Mutex::new(HashMap::new()),
        }
    }

    #[cfg(windows)]
    fn open_channel(path: &str) -> Result<BleChannel, String> {
        BleChannel::open_multi(
            path,
            WALKPLAY_BLE_SERVICES,
            WALKPLAY_BLE_DATA_CHARS,
            WALKPLAY_BLE_NOTIFY_CHARS,
            false,
        )
    }
}

impl DacDriver for WalkPlayBleDriver {
    fn id(&self) -> &'static str {
        "walkplay_ble"
    }

    fn display_name(&self) -> &'static str {
        "WalkPlay (BLE)"
    }

    fn transport(&self) -> TransportKind {
        TransportKind::BluetoothBle
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if hid.transport != TransportKind::BluetoothBle {
            return None;
        }
        let up = hid
            .product
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_ascii_uppercase();
        if !(up == "AUDIO_BLE"
            || up.contains("-BLE")
            || up.contains("WITH BLE")
            || up.contains("WALKPLAY"))
        {
            return None;
        }
        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some("WalkPlay BLE GATT (8B PEQ, Write-Only)".to_string()),
            peq_bands: 8,
            peq_gain_min: -10.0,
            peq_gain_max: 10.0,
            peq_q_max: None,
            shelf_q_is_slope: false,
            peq_uses_soft_eq: false,
            filter_types: vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ],
            supports_ram_preview: false,
            has_peq_toggle: false,
            has_global_gain: true,
            global_gain_range_db: None,
            has_gain_mode: true,
            has_medium_gain: false,
            has_dac_filter: true,
            dac_filters: vec![
                DacFilter::FastLL,
                DacFilter::FastPC,
                DacFilter::SlowLL,
                DacFilter::SlowPC,
                DacFilter::NonOS,
            ],
            has_dac_work_mode: false,
            dac_work_mode_labels: None,
            has_dac_balance: false,
            balance_max: None,
            has_mic_gain: true,
            has_led_switch: false,
            has_dre_switch: false,
            has_depop_switch: false,
            peq_slots: Vec::new(),
            extra_controls: vec![ExtraControlSpec::toggle("walkplay_denoise")],
            is_software_eq: false,
            // WalkPlay BLE bridge drops band index on 0x09 reads & caches extras;
            // only writes are reliable per walkplayBleHandler.js FINDINGS.md.
            write_only: true,
            instant_commit: false,
            ..Default::default()
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, caps: &DriverCapabilities) -> Result<HardwareState, String> {
        // Verify GATT connectivity & opportunistically probe CHIP_ID (0x0E -> 0x27)
        let ch = Self::open_channel(path)?;
        let chip_req = build_walkplay_ble_frame(WP_BLE_READ, 0x0E, &[0, 0, 0, 0]);
        let mut fw_hint = None;
        let mut detected_scheme = None;
        for _ in 0..2 {
            ch.drain_rx();
            if ch
                .write(&chip_req, BleWriteMode::PreferWithResponse)
                .is_ok()
            {
                if let Some(rsp) = ch.read_chunk(350) {
                    if let Some((vid, pid)) = parse_walkplay_ble_chip_id(&rsp) {
                        fw_hint = Some(format!("BLE {vid:04X}:{pid:04X}"));
                        detected_scheme = walkplay::classify_scheme(vid, pid, None).0;
                        break;
                    }
                }
            }
        }
        if let Some(scheme) = detected_scheme {
            lock_unpoison(&self.schemes).insert(path.to_ascii_lowercase(), scheme);
        }
        let target = caps.peq_bands as usize;
        let bands = (0..target)
            .map(|i| default_peq_band(i as u8, default_band_freq(i, target)))
            .collect();
        Ok(HardwareState {
            firmware_version: fw_hint,
            peq_slot: WP_BLE_DEFAULT_SLOT,
            peq_enabled: true,
            global_gain_db: 0.0,
            bands,
            gain_mode: Some(GainMode::Low),
            dac_filter: Some(DacFilter::FastLL),
            dac_work_mode: None,
            dac_balance: None,
            mic_gain_db: Some(0.0),
            led_enabled: None,
            dre_enabled: None,
            depop_enabled: None,
            extra_values: [("walkplay_denoise".to_string(), 0)].into_iter().collect(),
            dual_channel_peq: false,
            bands_right: Vec::new(),
            soft_dsp_extras: Default::default(),
        })
    }

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("WalkPlay BLE requires Windows".to_string())
    }

    #[cfg(windows)]
    fn apply_peq_ram(
        &self,
        path: &str,
        slot: u8,
        global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        let ch = Self::open_channel(path)?;
        let effective_slot = if slot == 0 { WP_BLE_DEFAULT_SLOT } else { slot };
        let scheme = lock_unpoison(&self.schemes)
            .get(&path.to_ascii_lowercase())
            .copied();
        ch.write(
            &build_walkplay_ble_global_gain(global_gain_db),
            BleWriteMode::PreferWithResponse,
        )?;
        thread::sleep(Duration::from_millis(25));
        for band in bands.iter().take(8) {
            let frame = build_walkplay_ble_band_write_for_scheme(band, effective_slot, scheme);
            ch.write(&frame, BleWriteMode::PreferWithResponse)?;
            thread::sleep(Duration::from_millis(30));
        }
        ch.write(
            &build_walkplay_ble_apply(),
            BleWriteMode::PreferWithResponse,
        )
    }

    #[cfg(not(windows))]
    fn apply_peq_ram(
        &self,
        _path: &str,
        _slot: u8,
        _global_gain_db: f32,
        _bands: &[PeqBand],
    ) -> Result<(), String> {
        Err("WalkPlay BLE requires Windows".to_string())
    }

    #[cfg(windows)]
    fn commit_peq_flash(&self, path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        let ch = Self::open_channel(path)?;
        ch.write(
            &build_walkplay_ble_apply(),
            BleWriteMode::PreferWithResponse,
        )?;
        thread::sleep(Duration::from_millis(25));
        ch.write(&build_walkplay_ble_save(), BleWriteMode::PreferWithResponse)
    }

    #[cfg(not(windows))]
    fn commit_peq_flash(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("WalkPlay BLE requires Windows".to_string())
    }

    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("WalkPlay BLE does not support separate PEQ disable".to_string())
    }

    #[cfg(windows)]
    fn set_dac_filter(&self, path: &str, filter: DacFilter) -> Result<(), String> {
        let ch = Self::open_channel(path)?;
        ch.write(
            &build_walkplay_ble_dac_filter(filter),
            BleWriteMode::PreferWithResponse,
        )
    }

    #[cfg(windows)]
    fn set_gain_mode(&self, path: &str, mode: GainMode) -> Result<(), String> {
        let ch = Self::open_channel(path)?;
        ch.write(
            &build_walkplay_ble_gain_mode(mode),
            BleWriteMode::PreferWithResponse,
        )
    }

    #[cfg(windows)]
    fn set_mic_gain(&self, path: &str, gain_db: f32) -> Result<(), String> {
        let ch = Self::open_channel(path)?;
        ch.write(
            &build_walkplay_ble_mic_gain(gain_db),
            BleWriteMode::PreferWithResponse,
        )
    }

    #[cfg(windows)]
    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        match key {
            "walkplay_denoise" => {
                let ch = Self::open_channel(path)?;
                ch.write(
                    &build_walkplay_ble_denoise(value != 0),
                    BleWriteMode::PreferWithResponse,
                )
            }
            _ => Err(format!("Unsupported WalkPlay BLE extra control: {key}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qudelix_ble_frame_roundtrip_and_vendor_check() {
        let tx = build_qudelix_ble_frame(QUDELIX_GAIA_VENDOR_PRIMARY, 0x070F, &[0, 3, 2]);
        assert_eq!(tx, vec![0xF0, 0x01, 0x07, 0x0F, 0x00, 0x03, 0x02]);

        // Simulated GAIA response for RspEqPreset (0x0128) with status=0 and 7-byte payload
        let raw_rx = [
            0xF0, 0x01, 0x81, 0x28, 0x00, 0x00, 0x11, 0x00, 0x00, 0x00, 0x00, 0xAA,
        ];
        let (vendor, rep, status) = decode_qudelix_ble_frame(&raw_rx).unwrap();
        assert_eq!(vendor, 0xF001);
        assert_eq!(status, 0);
        assert_eq!(rep[0], qudelix::REPORT_ID_RX_PRIMARY);
        assert_eq!(rep[1], 9); // payload(7) + 2 — specifically tests the len==9 collision guard!
        assert_eq!(rep[2], 0x01);
        assert_eq!(rep[3], 0x28);
        assert_eq!(rep[4], 0x00);

        // Unknown vendor rejected
        assert!(decode_qudelix_ble_frame(&[0x12, 0x34, 0x01, 0x28, 0x00]).is_none());
    }

    #[test]
    fn fiio_ble_toggle_and_frame_extractor() {
        assert_eq!(
            build_fiio_ble_eq_enabled_query(),
            vec![0xF1, 0x10, 0x00, 0x08, 0x03, 0x01, 0x01, 0xFF]
        );
        assert_eq!(
            build_fiio_ble_eq_enabled_set(true),
            vec![0xF1, 0x10, 0x00, 0x09, 0x13, 0x01, 0x01, 0x01, 0xFF]
        );
        assert_eq!(
            build_fiio_ble_eq_enabled_set(false),
            vec![0xF1, 0x10, 0x00, 0x09, 0x13, 0x01, 0x01, 0x00, 0xFF]
        );

        let stream = [
            0x00, 0xAA, 0xF1, 0x10, 0x00, 0x09, 0x03, 0x01, 0x01, 0x01, 0xFF,
        ];
        let f = extract_fiio_ble_frame(&stream, 0x03, 0x01).unwrap();
        assert_eq!(f[7], 0x01);
    }

    #[test]
    fn airoha_ble_read_write_and_parse_roundtrip() {
        let rd = build_airoha_ble_read(2);
        assert_eq!(
            rd,
            [0x05, 0x5A, 0x06, 0x00, 0x00, 0x0A, 0x02, 0xEF, 0xE8, 0x03]
        );

        let bands = vec![
            PeqBand {
                index: 0,
                enabled: true,
                filter_type: FilterType::LSQ,
                freq: 85.0,
                gain: 3.5,
                q: 0.71,
            },
            PeqBand {
                index: 1,
                enabled: true,
                filter_type: FilterType::PK,
                freq: 3200.0,
                gain: -4.25,
                q: 2.4,
            },
        ];
        let wr = build_airoha_ble_write(&bands);
        assert_eq!(wr.len(), 193);
        assert_eq!(&wr[0..3], &[0x05, 0x5A, 0xBD]);

        // Mirror response header 05 5A -> 05 5B and verify parser roundtrip
        let mut rsp = wr.clone();
        rsp[1] = 0x5B;
        let (enabled, parsed) = parse_airoha_ble_response(&rsp).unwrap();
        assert!(enabled);
        assert_eq!(parsed.len(), 10);
        assert_eq!(parsed[0].filter_type, FilterType::LSQ);
        assert!((parsed[0].freq - 85.0).abs() < 0.02);
        assert!((parsed[0].gain - 3.5).abs() < 0.02);
        assert!((parsed[0].q - 0.71).abs() < 0.02);
        assert_eq!(parsed[1].filter_type, FilterType::PK);
        assert!((parsed[1].freq - 3200.0).abs() < 0.02);
        assert!((parsed[1].gain - (-4.25)).abs() < 0.02);
    }

    #[test]
    fn walkplay_ble_framing_and_safety_codes() {
        let band = PeqBand {
            index: 3,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 1000.0,
            gain: 2.0,
            q: 1.41,
        };
        let frame = build_walkplay_ble_band_write_for_scheme(&band, 101, None);
        assert_eq!(frame.len(), 64);
        assert_eq!(&frame[0..4], &[0x4B, 0x01, 0x09, 60]); // 58 + 2 = 60
        assert_eq!(frame[5], 3); // band index preserved at payload[1]

        let apply = build_walkplay_ble_apply();
        assert_eq!(&apply[0..5], &[0x4B, 0x01, 0x0A, 3, 0]);
        let save = build_walkplay_ble_save();
        assert_eq!(&save[0..5], &[0x4B, 0x01, 0x04, 3, 0]);

        // Filter is 0-based on BLE (FAST-PC = 1, unlike USB's 2)
        let flt = build_walkplay_ble_dac_filter(DacFilter::FastPC);
        assert_eq!(&flt[0..5], &[0x4B, 0x01, 0x11, 3, 1]);

        // Gain uses 0x18 (0=Low, 2=High), never USB 0x19
        let hi = build_walkplay_ble_gain_mode(GainMode::High);
        assert_eq!(&hi[0..5], &[0x4B, 0x01, 0x18, 3, 2]);

        // Mic denoise uses 0x31 inverted (0=On, 1=Off)
        assert_eq!(
            &build_walkplay_ble_denoise(true)[0..5],
            &[0x4B, 0x01, 0x31, 3, 0]
        );
        assert_eq!(
            &build_walkplay_ble_denoise(false)[0..5],
            &[0x4B, 0x01, 0x31, 3, 1]
        );

        // CHIP_ID parser (0x3302:0xB301 CB1300-BLE)
        let mut chip = [0u8; 64];
        chip[0] = 0x4B;
        chip[1] = 0x80;
        chip[2] = 0x27;
        chip[3] = 6;
        chip[4..6].copy_from_slice(&0x3302u16.to_le_bytes());
        chip[6..8].copy_from_slice(&0xB301u16.to_le_bytes());
        assert_eq!(parse_walkplay_ble_chip_id(&chip), Some((0x3302, 0xB301)));
    }

    #[test]
    fn walkplay_ble_mic_gain_matches_usb_encoding() {
        for gain in [-15.0f32, -6.0, -1.0, 0.0, 3.0, 15.0] {
            let frame = build_walkplay_ble_mic_gain(gain);
            let (lo, hi) = walkplay::encode_mic_gain(gain);
            assert_eq!(&frame[0..4], &[0x4B, 0x01, 0x02, 4]);
            assert_eq!((frame[4], frame[5]), (lo, hi), "gain {gain} dB");
        }

        // Negative and +3 dB values must match USB's raw 16-bit encoding, not clamp(0..30)*256.
        let (neg_lo, neg_hi) = walkplay::encode_mic_gain(-6.0);
        let neg = build_walkplay_ble_mic_gain(-6.0);
        assert_eq!((neg[4], neg[5]), (neg_lo, neg_hi));
        let (p3_lo, p3_hi) = walkplay::encode_mic_gain(3.0);
        let plus3 = build_walkplay_ble_mic_gain(3.0);
        assert_eq!((plus3[4], plus3[5]), (p3_lo, p3_hi));
    }

    #[test]
    fn walkplay_ble_scheme11_forwards_frequency_and_q_compensation() {
        let band = PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 12_000.0,
            gain: 6.0,
            q: 2.0,
        };
        let frame = build_walkplay_ble_band_write_for_scheme(&band, 101, Some(11));
        assert_eq!(frame.len(), 64);
        assert_eq!(u16::from_le_bytes([frame[28], frame[29]]), 12_276);
        let q_sent = u16::from_le_bytes([frame[30], frame[31]]) as f64 / 256.0;
        assert!(q_sent > 2.5 && q_sent < 3.0);
    }
}
