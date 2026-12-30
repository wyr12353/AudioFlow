use std::collections::HashMap;
use std::sync::Mutex;
#[cfg(windows)]
use std::thread;
#[cfg(windows)]
use std::time::{Duration, Instant};

use crate::drivers::{DacDriver, HidDeviceInfo};
use crate::model::{
    default_band_freq, default_peq_band, DriverCapabilities, FilterType, HardwareState, PeqBand,
};
use crate::state::lock_unpoison;

// Qudelix 5K / 5K+ / T71 USB HID driver (docs/IMPLEMENTATION_HANDOVER.md §4.4).
// CRITICAL SAFETY RULE (§4.4): Never hardcode 64-byte report length; always use the HID
// descriptor's probed output report length so a mis-framed packet never drops 5K off the USB bus.

const QUDELIX_USAGE_PAGE: u16 = 0xFF00;
pub const REPORT_ID_TX_PRIMARY: u8 = 8;
pub const REPORT_ID_TX_FALLBACK: u8 = 7;
pub const REPORT_ID_RX_PRIMARY: u8 = 9;
pub const REPORT_ID_RX_LEGACY: u8 = 1;

pub(crate) const CMD_REQ_INIT_DATA: u16 = 0x0100;
pub(crate) const CMD_REQ_DEV_STATUS: u16 = 0x0110;
pub(crate) const CMD_REQ_DEV_CONFIG: u16 = 0x0120;
pub(crate) const CMD_REQ_EQ_PRESET: u16 = 0x0123;
pub const CMD_RSP_EQ_PRESET: u16 = 0x0128;

pub const CMD_SET_EQ_ENABLE: u16 = 0x0700;
pub const CMD_SET_EQ_TYPE: u16 = 0x0701;
pub const CMD_SET_EQ_PREGAIN: u16 = 0x0703;
pub const CMD_SAVE_EQ_PRESET: u16 = 0x0708;
pub const CMD_LOAD_EQ_PRESET: u16 = 0x0709;
pub const CMD_SET_EQ_BAND_PARAM: u16 = 0x070F;

pub(crate) const GROUP_USR: u8 = 0;
pub(crate) const CH_MASK_BOTH: u8 = 0x03;
pub(crate) const GAIN_SCALE: f32 = 10.0;
const Q_SCALE: f32 = 1024.0;

#[derive(Debug, Clone, Copy)]
struct QudelixEndpointCfg {
    tx_report_id: u8,
    tx_report_len: usize,
    bands: u8,
}

pub struct QudelixDriver {
    endpoints: Mutex<HashMap<String, QudelixEndpointCfg>>,
}

impl QudelixDriver {
    pub fn new() -> Self {
        Self {
            endpoints: Mutex::new(HashMap::new()),
        }
    }

    fn cfg_for(&self, path: &str) -> Result<QudelixEndpointCfg, String> {
        lock_unpoison(&self.endpoints)
            .get(&path.to_ascii_lowercase())
            .copied()
            .ok_or_else(|| "Qudelix HID report descriptor was not probed".to_string())
    }

    #[cfg(windows)]
    fn send_cmd(
        ch: &crate::drivers::win_hid::HidChannel,
        cfg: QudelixEndpointCfg,
        cmd_id: u16,
        data: &[u8],
    ) -> Result<(), String> {
        // Strict descriptor-length guard (§4.4)
        let exact_len = ch.output_len;
        if exact_len < 8 || exact_len != cfg.tx_report_len {
            return Err(format!(
                "Qudelix HID output report size mismatch (descriptor={exact_len}, probed={})",
                cfg.tx_report_len
            ));
        }
        let report = build_qudelix_tx_report(cfg.tx_report_id, exact_len, cmd_id, data)?;
        ch.write_report(&report, 600)?;
        thread::sleep(Duration::from_millis(15));
        Ok(())
    }
}

impl DacDriver for QudelixDriver {
    fn id(&self) -> &'static str {
        "qudelix"
    }

    fn display_name(&self) -> &'static str {
        "Qudelix"
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if hid.usage_page != QUDELIX_USAGE_PAGE {
            return None;
        }
        let prod_lc = hid.product.as_deref().unwrap_or("").to_ascii_lowercase();
        let mfg_lc = hid
            .manufacturer
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();
        if !prod_lc.contains("qudelix") && !mfg_lc.contains("qudelix") {
            return None;
        }
        // Must have a verified non-zero output report length & valid TX report ID (8 or 7)
        if hid.output_report_len < 8 {
            return None;
        }
        let tx_report_id = if hid.output_report_ids.contains(&REPORT_ID_TX_PRIMARY) {
            REPORT_ID_TX_PRIMARY
        } else if hid.output_report_ids.contains(&REPORT_ID_TX_FALLBACK) {
            REPORT_ID_TX_FALLBACK
        } else if hid.output_report_ids.is_empty() {
            REPORT_ID_TX_PRIMARY
        } else {
            return None;
        };

        let is_t71 = prod_lc.contains("t71");
        let bands = if is_t71 { 20u8 } else { 10u8 };
        lock_unpoison(&self.endpoints).insert(
            hid.path.to_ascii_lowercase(),
            QudelixEndpointCfg {
                tx_report_id,
                tx_report_len: hid.output_report_len as usize,
                bands,
            },
        );

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some(if is_t71 {
                "Qudelix T71 HID (20B PEQ)".to_string()
            } else {
                "Qudelix 5K HID (10B PEQ)".to_string()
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
    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let cfg = self.cfg_for(path)?;
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;

        // Exact Qudelix init sequence from q5K-chrome-plugin.js (§4.4)
        Self::send_cmd(&ch, cfg, CMD_REQ_INIT_DATA, &[])?;
        Self::send_cmd(&ch, cfg, CMD_REQ_DEV_CONFIG, &[0x3C])?;
        Self::send_cmd(&ch, cfg, CMD_REQ_DEV_CONFIG, &[0xC0])?;
        Self::send_cmd(&ch, cfg, CMD_REQ_DEV_STATUS, &[0x04])?;
        Self::send_cmd(&ch, cfg, CMD_REQ_EQ_PRESET, &[0x03])?;

        let mut assembler = QudelixPresetAssembler::for_bands(cfg.bands as usize);
        let deadline = Instant::now() + Duration::from_millis(1600);
        let mut preset_buf = None;
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(25, 200) as u32;
            let Some(rx) = ch.read_input_until(rem)? else {
                continue;
            };
            if let Some(full) = assembler.feed_report(&rx) {
                preset_buf = Some(full);
                break;
            }
        }
        let Some(preset_buf) = preset_buf else {
            return Err("Qudelix preset read timed out or was incomplete".to_string());
        };

        let (global_gain_db, mut bands) =
            parse_user_eq_preset_v3_bands(&preset_buf, cfg.bands as usize);

        while bands.len() < cfg.bands as usize {
            let idx = bands.len();
            bands.push(default_peq_band(
                idx as u8,
                default_band_freq(idx, cfg.bands as usize),
            ));
        }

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
        Err("Qudelix HID requires Windows".to_string())
    }

    #[cfg(windows)]
    fn apply_peq_ram(
        &self,
        path: &str,
        _slot: u8,
        global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        let cfg = self.cfg_for(path)?;
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::send_cmd(&ch, cfg, CMD_SET_EQ_ENABLE, &[GROUP_USR, 1])?;
        Self::send_cmd(&ch, cfg, CMD_SET_EQ_TYPE, &[GROUP_USR, 1])?; // 1 = PEQ

        let pregain_scaled = (global_gain_db.clamp(-12.0, 12.0) * GAIN_SCALE).round() as i16;
        let [pg_hi, pg_lo] = pregain_scaled.to_be_bytes();
        Self::send_cmd(
            &ch,
            cfg,
            CMD_SET_EQ_PREGAIN,
            &[GROUP_USR, CH_MASK_BOTH, 0, pg_hi, pg_lo],
        )?;

        for band in bands.iter().take(cfg.bands as usize) {
            let payload = encode_qudelix_band_param(band);
            Self::send_cmd(&ch, cfg, CMD_SET_EQ_BAND_PARAM, &payload)?;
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
        Err("Qudelix HID requires Windows".to_string())
    }

    #[cfg(windows)]
    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        let cfg = self.cfg_for(path)?;
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::send_cmd(
            &ch,
            cfg,
            CMD_SET_EQ_ENABLE,
            &[GROUP_USR, if enabled { 1 } else { 0 }],
        )?;
        Self::send_cmd(&ch, cfg, CMD_SAVE_EQ_PRESET, &[slot])
    }

    #[cfg(not(windows))]
    fn commit_peq_flash(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("Qudelix HID requires Windows".to_string())
    }

    #[cfg(windows)]
    fn set_peq_enabled(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        let cfg = self.cfg_for(path)?;
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::send_cmd(
            &ch,
            cfg,
            CMD_SET_EQ_ENABLE,
            &[GROUP_USR, if enabled { 1 } else { 0 }],
        )?;
        if enabled {
            let _ = Self::send_cmd(&ch, cfg, CMD_LOAD_EQ_PRESET, &[slot]);
        }
        Ok(())
    }

    #[cfg(not(windows))]
    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("Qudelix HID requires Windows".to_string())
    }
}

/// Builds a Qudelix TX HID report `[report_id, payload_len+1, 0x80, cmd_hi, cmd_lo, data...]`
/// sized strictly to `total_report_len` (including the leading Report ID byte).
pub fn build_qudelix_tx_report(
    report_id: u8,
    total_report_len: usize,
    cmd_id: u16,
    data: &[u8],
) -> Result<Vec<u8>, String> {
    let needed = 1 + 4 + data.len();
    if total_report_len < needed {
        return Err(format!(
            "Qudelix payload ({needed}B) exceeds HID report length ({total_report_len}B)"
        ));
    }
    let mut rep = vec![0u8; total_report_len];
    rep[0] = report_id;
    rep[1] = (2 + data.len() + 1) as u8; // +1 for 0x80 flag
    rep[2] = 0x80;
    rep[3..5].copy_from_slice(&cmd_id.to_be_bytes());
    rep[5..5 + data.len()].copy_from_slice(data);
    Ok(rep)
}

pub fn encode_qudelix_filter(ft: FilterType, enabled: bool) -> u8 {
    if !enabled {
        return 0; // Bypass
    }
    match ft {
        FilterType::LP => 1,
        FilterType::HP => 2,
        FilterType::LSQ => 3,
        FilterType::HSQ => 4,
        FilterType::PK => 5,
    }
}

pub fn decode_qudelix_filter(raw: u8) -> (FilterType, bool) {
    match raw {
        0 => (FilterType::PK, false),
        1 => (FilterType::LP, true),
        2 => (FilterType::HP, true),
        3 => (FilterType::LSQ, true),
        4 => (FilterType::HSQ, true),
        _ => (FilterType::PK, true),
    }
}

/// Encodes `SetEqBandParam (0x070F)` 10-byte payload:
/// `[group, ch_mask, band, filter, freq_hi, freq_lo, gain_hi, gain_lo, q_hi, q_lo]`
/// where `gain` is scaled ×10, `Q` ×1024, `freq` raw Hz (all big-endian i16).
pub fn encode_qudelix_band_param(band: &PeqBand) -> [u8; 10] {
    let filter = encode_qudelix_filter(band.filter_type, band.enabled);
    let freq = band.freq.clamp(20.0, 20_000.0).round() as u16;
    let gain = (band.gain.clamp(-12.0, 12.0) * GAIN_SCALE).round() as i16;
    // Qudelix V3 preset bitstream stores Q in 14 bits (max 16383 = 15.999); clamping at 15.99 avoids 14-bit wrap at 16.0.
    let q = (band.q.clamp(0.1, 15.99) * Q_SCALE).round() as i16;
    let [f_hi, f_lo] = freq.to_be_bytes();
    let [g_hi, g_lo] = gain.to_be_bytes();
    let [q_hi, q_lo] = q.to_be_bytes();
    [
        GROUP_USR,
        CH_MASK_BOTH,
        band.index,
        filter,
        f_hi,
        f_lo,
        g_hi,
        g_lo,
        q_hi,
        q_lo,
    ]
}

const PRESET_BUF_LEN: usize = 256;

/// Reassembles segmented `RspEqPreset (0x0128)` packets into the V3 preset bitstream
/// (at least 88 bytes for 5K/5K+ 10-band, at least 168 bytes for T71 20-band).
pub struct QudelixPresetAssembler {
    buf: [u8; PRESET_BUF_LEN],
    total_pkts: u8,
    received: u16,
    covered: [u64; PRESET_BUF_LEN / 64],
    expected_bytes: usize,
}

impl QudelixPresetAssembler {
    pub fn new(expected_bytes: usize) -> Self {
        Self {
            buf: [0u8; PRESET_BUF_LEN],
            total_pkts: 0,
            received: 0,
            covered: [0u64; PRESET_BUF_LEN / 64],
            expected_bytes: expected_bytes.clamp(1, PRESET_BUF_LEN),
        }
    }

    pub fn for_bands(bands: usize) -> Self {
        Self::new(if bands >= 20 { 168 } else { 88 })
    }

    fn reset(&mut self) {
        self.buf = [0u8; PRESET_BUF_LEN];
        self.total_pkts = 0;
        self.received = 0;
        self.covered = [0u64; PRESET_BUF_LEN / 64];
    }

    fn mark_covered(&mut self, start: usize, end: usize) {
        for byte in start..end {
            self.covered[byte / 64] |= 1u64 << (byte % 64);
        }
    }

    fn covered_prefix(&self) -> usize {
        let mut len = 0usize;
        for byte in 0..PRESET_BUF_LEN {
            if (self.covered[byte / 64] & (1u64 << (byte % 64))) == 0 {
                break;
            }
            len += 1;
        }
        len
    }

    pub fn feed_report(&mut self, rx: &[u8]) -> Option<Vec<u8>> {
        if rx.len() < 4 {
            return None;
        }
        let body = if rx[0] == REPORT_ID_RX_PRIMARY || rx[0] == REPORT_ID_RX_LEGACY {
            &rx[1..]
        } else {
            rx
        };
        if body.len() < 3 {
            return None;
        }
        let len = body[0] as usize;
        let cmd_id = u16::from_be_bytes([body[1], body[2]]);
        if cmd_id != CMD_RSP_EQ_PRESET || len < 2 || body.len() < len + 1 {
            return None;
        }
        let d = &body[3..len + 1];
        if d.len() < 7 || d[0] != GROUP_USR {
            return None;
        }
        let total_pkts = d[1] >> 4;
        let pkt_idx = d[1] & 0x0F;
        if total_pkts == 0 || pkt_idx == 0 || pkt_idx > total_pkts {
            return None;
        }
        let offset = u16::from_be_bytes([d[4], d[5]]) as usize;
        let chunk = &d[6..];
        let end = offset.checked_add(chunk.len())?;
        if end > PRESET_BUF_LEN {
            return None;
        }
        if self.total_pkts != 0 && self.total_pkts != total_pkts {
            // A fresh transfer with a different packet count must reset instead of
            // permanently wedging the assembler.
            self.reset();
        }
        self.total_pkts = total_pkts;
        self.buf[offset..end].copy_from_slice(chunk);
        self.mark_covered(offset, end);
        self.received |= 1u16 << (pkt_idx - 1);

        let full_mask = (1u16 << total_pkts) - 1;
        if self.received == full_mask {
            let prefix = self.covered_prefix();
            if prefix >= self.expected_bytes {
                let out = self.buf[..prefix].to_vec();
                self.reset();
                return Some(out);
            }
        }
        None
    }
}

fn read_bits_lsb(buf: &[u8], bit_offset: usize, num_bits: usize) -> u32 {
    let mut val = 0u32;
    for i in 0..num_bits {
        let byte_idx = (bit_offset + i) >> 3;
        let bit_idx = (bit_offset + i) & 7;
        if let Some(&b) = buf.get(byte_idx) {
            if ((b >> bit_idx) & 1) != 0 {
                val |= 1u32 << i;
            }
        }
    }
    val
}

fn sign_extend_10(v: u32) -> i32 {
    ((v as i32) << 22) >> 22
}

/// Decodes Qudelix 5K (10-band) or T71 (20-band) V3 packed LSB-first user-EQ preset bitstream.
/// When `target_bands == 20` and `buf.len() >= 168`, decodes all 20 bands; otherwise decodes 10 bands.
pub fn parse_user_eq_preset_v3_bands(buf: &[u8], target_bands: usize) -> (f32, Vec<PeqBand>) {
    let band_count = if target_bands >= 20 && buf.len() >= 168 {
        20
    } else {
        10
    };
    let mut off = 0usize;
    let mut take = |n: usize| -> u32 {
        let v = read_bits_lsb(buf, off, n);
        off += n;
        v
    };

    let _ = take(1 + 14 + 11 + 6); // header fields
    let pre_gain0 = (take(16) as i16) as f32 / GAIN_SCALE;
    let _ = take(16); // ch1 pre-gain

    let mut freqs_ch0 = Vec::with_capacity(band_count);
    for _ in 0..band_count {
        freqs_ch0.push(take(16) as u16);
    }
    for _ in 0..band_count {
        let _ = take(16); // ch1 freqs
    }

    let mut bands = Vec::with_capacity(band_count);
    for (b, &freq_raw) in freqs_ch0.iter().enumerate() {
        let type_raw = take(4) as u8;
        let gain_raw = take(10);
        let q_raw = take(14);
        let _ = take(4); // reserved

        let (filter_type, enabled) = decode_qudelix_filter(type_raw);
        let freq = if freq_raw >= 20 {
            (freq_raw as f32).clamp(20.0, 20_000.0)
        } else {
            default_band_freq(b, band_count)
        };
        let gain = (sign_extend_10(gain_raw) as f32 / GAIN_SCALE).clamp(-12.0, 12.0);
        let q = if q_raw > 0 {
            (((q_raw as f32 / Q_SCALE) * 100.0).round() / 100.0).clamp(0.1, 16.0)
        } else {
            1.0
        };
        bands.push(PeqBand {
            index: b as u8,
            enabled,
            filter_type,
            freq,
            gain,
            q,
        });
    }
    // Truncated or short payloads must still yield exactly `target_bands` slots: the caller
    // pairs this with `caps.peq_bands`, so a mismatch would misalign the editor table and
    // make dirty-diffing / "copy to free band" operate on a short vector.
    let target = target_bands.max(1);
    bands.truncate(target);
    while bands.len() < target {
        let idx = bands.len();
        bands.push(default_peq_band(idx as u8, default_band_freq(idx, target)));
    }

    (pre_gain0.clamp(-12.0, 12.0), bands)
}

/// Decodes Qudelix 5K V3 packed LSB-first 10-band user-EQ preset bitstream (`qudelixUsbHidHandler.js`).
#[cfg(test)]
pub fn parse_user_eq_preset_v3(buf: &[u8]) -> (f32, Vec<PeqBand>) {
    parse_user_eq_preset_v3_bands(buf, 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_bits_lsb(buf: &mut [u8], bit_offset: usize, num_bits: usize, val: u32) {
        for i in 0..num_bits {
            if ((val >> i) & 1) != 0 {
                let byte_idx = (bit_offset + i) >> 3;
                let bit_idx = (bit_offset + i) & 7;
                buf[byte_idx] |= 1u8 << bit_idx;
            }
        }
    }

    fn preset_frame(pkt_idx: u8, total_pkts: u8, offset: usize, chunk: &[u8]) -> Vec<u8> {
        let mut d = vec![GROUP_USR, (total_pkts << 4) | (pkt_idx & 0x0F), 0, 0];
        d.extend_from_slice(&(offset as u16).to_be_bytes());
        d.extend_from_slice(chunk);
        let len = (2 + d.len()) as u8;
        let mut rep = vec![
            REPORT_ID_RX_PRIMARY,
            len,
            (CMD_RSP_EQ_PRESET >> 8) as u8,
            CMD_RSP_EQ_PRESET as u8,
        ];
        rep.extend_from_slice(&d);
        rep
    }

    #[test]
    fn qudelix_assembler_reassembles_out_of_order_and_resets() {
        let data: Vec<u8> = (0..88u16).map(|i| (i as u8).wrapping_mul(3)).collect();
        let mut asm = QudelixPresetAssembler::new(88);

        // Out-of-order fragments must not complete until the missing one arrives.
        assert!(asm
            .feed_report(&preset_frame(3, 3, 64, &data[64..88]))
            .is_none());
        assert!(asm
            .feed_report(&preset_frame(1, 3, 0, &data[0..32]))
            .is_none());
        let full = asm
            .feed_report(&preset_frame(2, 3, 32, &data[32..64]))
            .expect("all fragments received");
        assert_eq!(full, data);

        // After completion the assembler resets: a duplicate old fragment starts a new transfer.
        assert!(asm
            .feed_report(&preset_frame(1, 3, 0, &data[0..32]))
            .is_none());
    }

    #[test]
    fn qudelix_assembler_rejects_missing_duplicate_and_bad_frames() {
        let data: Vec<u8> = (0..88u16).map(|i| (i as u8).wrapping_add(1)).collect();
        let mut asm = QudelixPresetAssembler::new(88);

        // Missing fragment: 1 and 3 arrive, 2 never does.
        assert!(asm
            .feed_report(&preset_frame(1, 3, 0, &data[0..32]))
            .is_none());
        assert!(asm
            .feed_report(&preset_frame(3, 3, 64, &data[64..88]))
            .is_none());

        // Duplicate retransmission is idempotent and must not complete early.
        assert!(asm
            .feed_report(&preset_frame(1, 3, 0, &data[0..32]))
            .is_none());

        // Bad frames: total=0, pkt_idx=0, pkt_idx>total, offset overflow, wrong cmd.
        assert!(asm
            .feed_report(&preset_frame(1, 0, 0, &data[0..8]))
            .is_none());
        assert!(asm
            .feed_report(&preset_frame(0, 3, 0, &data[0..8]))
            .is_none());
        assert!(asm
            .feed_report(&preset_frame(4, 3, 0, &data[0..8]))
            .is_none());
        assert!(asm
            .feed_report(&preset_frame(2, 3, 250, &data[0..16]))
            .is_none());
        let mut wrong_cmd = preset_frame(2, 3, 32, &data[32..64]);
        wrong_cmd[2] = 0x02;
        assert!(asm.feed_report(&wrong_cmd).is_none());

        // The missing valid fragment still completes the original transfer.
        let full = asm
            .feed_report(&preset_frame(2, 3, 32, &data[32..64]))
            .expect("valid transfer completes despite bad/duplicate frames");
        assert_eq!(full, data);
    }

    #[test]
    fn qudelix_assembler_enforces_expected_length_for_5k_and_t71() {
        // Full fragment mask but covered bytes only 64 < 88 must not complete.
        let data: Vec<u8> = (0..88u16).map(|i| i as u8).collect();
        let mut short = QudelixPresetAssembler::new(88);
        assert!(short
            .feed_report(&preset_frame(1, 2, 0, &data[0..32]))
            .is_none());
        assert!(short
            .feed_report(&preset_frame(2, 2, 32, &data[32..64]))
            .is_none());

        // T71 requires 168 bytes: 88 covered with all packets is still incomplete.
        let t71: Vec<u8> = (0..168u16).map(|i| (i as u8).wrapping_mul(5)).collect();
        let mut t71_short = QudelixPresetAssembler::new(168);
        assert!(t71_short
            .feed_report(&preset_frame(1, 2, 0, &t71[0..44]))
            .is_none());
        assert!(t71_short
            .feed_report(&preset_frame(2, 2, 44, &t71[44..88]))
            .is_none());

        let mut t71_asm = QudelixPresetAssembler::new(168);
        assert!(t71_asm
            .feed_report(&preset_frame(2, 4, 48, &t71[48..96]))
            .is_none());
        assert!(t71_asm
            .feed_report(&preset_frame(4, 4, 144, &t71[144..168]))
            .is_none());
        assert!(t71_asm
            .feed_report(&preset_frame(1, 4, 0, &t71[0..48]))
            .is_none());
        let full = t71_asm
            .feed_report(&preset_frame(3, 4, 96, &t71[96..144]))
            .expect("T71 168-byte preset completes");
        assert_eq!(full.len(), 168);
        assert_eq!(full, t71);
    }

    #[test]
    fn qudelix_tx_framing_band_param_and_v3_bitstream() {
        let band = PeqBand {
            index: 2,
            enabled: true,
            filter_type: FilterType::LSQ,
            freq: 105.0,
            gain: -3.5,
            q: 0.75,
        };
        let p = encode_qudelix_band_param(&band);
        assert_eq!(p[0..4], [GROUP_USR, CH_MASK_BOTH, 2, 3]);
        assert_eq!(u16::from_be_bytes([p[4], p[5]]), 105);
        assert_eq!(i16::from_be_bytes([p[6], p[7]]), -35); // gain * 10
        assert_eq!(i16::from_be_bytes([p[8], p[9]]), 768); // 0.75 * 1024

        // Dynamic report length respected (e.g. 65 bytes including Report ID)
        let rep =
            build_qudelix_tx_report(REPORT_ID_TX_PRIMARY, 65, CMD_SET_EQ_BAND_PARAM, &p).unwrap();
        assert_eq!(rep.len(), 65);
        assert_eq!(rep[0..5], [8, 13, 0x80, 0x07, 0x0F]);
        // Must refuse undersized report length
        assert!(
            build_qudelix_tx_report(REPORT_ID_TX_PRIMARY, 8, CMD_SET_EQ_BAND_PARAM, &p).is_err()
        );

        // Encode V3 preset bitstream and verify decode roundtrip
        let mut bits = [0u8; 88];
        let mut off = 32usize; // skip header
        write_bits_lsb(&mut bits, off, 16, (-45i16 as u16) as u32); // -4.5 dB pregain
        off += 32; // ch0 + ch1 pregain
        write_bits_lsb(&mut bits, off, 16, 105); // band 0 freq = 105 Hz
        off += 16 * 20; // 2 ch * 10 bands
        write_bits_lsb(&mut bits, off, 4, 3); // LSQ
        write_bits_lsb(&mut bits, off + 4, 10, ((-35i32) & 0x3FF) as u32); // -3.5 dB
        write_bits_lsb(&mut bits, off + 14, 14, 768); // Q = 0.75

        let (pregain, bands) = parse_user_eq_preset_v3(&bits);
        assert!((pregain + 4.5).abs() < 0.01);
        assert_eq!(bands.len(), 10);
        assert!(bands[0].enabled);
        assert_eq!(bands[0].filter_type, FilterType::LSQ);
        assert_eq!(bands[0].freq, 105.0);
        assert!((bands[0].gain + 3.5).abs() < 0.05);
        assert!((bands[0].q - 0.75).abs() < 0.01);

        // Encode 20-band T71 V3 bitstream (168 bytes) and verify band 19 decodes properly
        let mut t71 = [0u8; 168];
        let mut t_off = 32usize;
        write_bits_lsb(&mut t71, t_off, 16, (-20i16 as u16) as u32); // -2.0 dB
        t_off += 32;
        write_bits_lsb(&mut t71, t_off + 19 * 16, 16, 12_000); // band 19 freq = 12 kHz
        t_off += 16 * 40; // 2 ch * 20 bands
        let b19_off = t_off + 19 * 32;
        write_bits_lsb(&mut t71, b19_off, 4, 4); // HSQ
        write_bits_lsb(&mut t71, b19_off + 4, 10, 25); // +2.5 dB
        write_bits_lsb(&mut t71, b19_off + 14, 14, 1024); // Q = 1.0
        let (t_pg, t_bands) = parse_user_eq_preset_v3_bands(&t71, 20);
        assert!((t_pg + 2.0).abs() < 0.01);
        assert_eq!(t_bands.len(), 20);
        assert_eq!(t_bands[19].filter_type, FilterType::HSQ);
        assert_eq!(t_bands[19].freq, 12_000.0);
        assert!((t_bands[19].gain - 2.5).abs() < 0.05);
    }

    #[test]
    fn qudelix_probe_detects_5k_and_t71_report_sizes() {
        let drv = QudelixDriver::new();
        let make = |product: &str, out_len: u16| HidDeviceInfo {
            path: format!("hid://{product}"),
            transport: crate::drivers::TransportKind::Hid,
            vid: 0x0A12,
            pid: 0x0001,
            version: 0,
            manufacturer: Some("Qudelix".into()),
            product: Some(product.into()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: QUDELIX_USAGE_PAGE,
            usage: 1,
            input_report_len: out_len,
            output_report_len: out_len,
            feature_report_len: 0,
            input_report_ids: vec![9],
            output_report_ids: vec![8],
        };
        assert_eq!(
            drv.probe(&make("Qudelix-5K USB DAC", 65))
                .unwrap()
                .peq_bands,
            10
        );
        assert_eq!(drv.probe(&make("Qudelix-T71", 65)).unwrap().peq_bands, 20);
        // Zero output_report_len must NOT match (safety guard)
        assert!(drv.probe(&make("Qudelix-5K USB DAC", 0)).is_none());
    }

    #[test]
    fn malformed_and_truncated_v3_payloads_stay_finite_and_bounded() {
        for buf in [
            vec![],
            vec![0u8; 3],
            vec![0xFFu8; 12],
            vec![0xFFu8; 256],
            vec![0x00u8; 256],
        ] {
            let (pg, bands) = parse_user_eq_preset_v3_bands(&buf, 20);
            assert!(pg.is_finite());
            assert_eq!(bands.len(), 20);
            for b in bands {
                assert!(b.freq.is_finite() && (20.0..=20_000.0).contains(&b.freq));
                assert!(b.gain.is_finite() && (-12.0..=12.0).contains(&b.gain));
                assert!(b.q.is_finite() && (0.1..=16.0).contains(&b.q));
            }
        }
    }
}
