//! miniDSP 2x4 HD / DDRC-24 / Flex USB HID driver (`VID 0x2752`, Report ID `0x00`, 64B frames).
//!
//! Protocol verified against open-source `mrene/minidsp-rs` (`protocol/src/{packet,commands,eeprom}.rs`
//! and `protocol/src/device/{m2x4hd,flex,probe}.rs`):
//! - Frame: `[len = payload.len() + 1, payload..., checksum = sum(bytes) & 0xFF]` padded to 64B.
//! - Hardware ID (`0x31`) + EEPROM DSP version (`0x05 @ 0xFFA1`) selects 96 kHz (2x4 HD / Flex)
//!   vs 48 kHz (DDRC-24 / Flex Dirac).
//! - Stereo 10-band input PEQ (`PEQ_1_1..10 = 8280 + i*5`, `PEQ_2_1..10 = 8330 + i*5`) using
//!   IEEE-754 f32 LE biquad coefficients `[b0, b1, b2, -a1, -a2]` (`CMD 0x30`), bypass (`CMD 0x19`),
//!   and stereo input gain (`D_GAIN_1_0 = 26`, `D_GAIN_2_0 = 27`, `CMD 0x13` / `CMD 0x14`).

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
#[cfg(windows)]
use std::time::{Duration, Instant};

use crate::drivers::{compute_rbj_biquad_f64, DacDriver, HidDeviceInfo};
use crate::model::{
    default_band_freq, default_peq_band, opt_i18n, opt_lit, DriverCapabilities, ExtraControlOption,
    ExtraControlSpec, FilterType, HardwareState, PeqBand,
};
use crate::state::lock_unpoison;

pub const MINIDSP_VID: u16 = 0x2752;
const REPORT_ID: u8 = 0x00;
const NUM_BANDS: u8 = 10;

// 2x4 HD / Flex symbol addresses (verified from minidsp-rs codegen)
const ADDR_IN1_GAIN: u16 = 26;
const ADDR_IN2_GAIN: u16 = 27;
const ADDR_PEQ_IN1_BASE: u16 = 8280;
const ADDR_PEQ_IN2_BASE: u16 = 8330;
// DDRC-24 / Flex DL symbol addresses (minidsp-rs `device/{ddrc24,flexdl}.rs`)
const ADDR_DDRC_IN1_GAIN: u16 = 34;
const ADDR_DDRC_IN2_GAIN: u16 = 138;
const ADDR_DDRC_PEQ_IN1_BASE: u16 = 46;
const ADDR_DDRC_PEQ_IN2_BASE: u16 = 150;
const PEQ_STRIDE: u16 = 5;

// EEPROM addresses (`protocol/src/eeprom.rs`)
const EEPROM_DSP_VERSION: u16 = 0xFFA1;
const EEPROM_PRESET: u16 = 0xFFD8;

// Commands (`protocol/src/commands.rs`)
const CMD_READ_MEMORY: u8 = 0x05;
const CMD_WRITE_DSP: u8 = 0x13;
const CMD_READ_FLOATS: u8 = 0x14;
const CMD_SET_MUTE: u8 = 0x17;
const CMD_BIQUAD_BYPASS: u8 = 0x19;
const CMD_SET_CONFIG: u8 = 0x25;
const CMD_WRITE_BIQUAD: u8 = 0x30;
const CMD_READ_HW_ID: u8 = 0x31;
const CMD_SET_SOURCE: u8 = 0x34;
const CMD_DIRAC_BYPASS: u8 = 0x3F;
const CMD_SET_VOLUME: u8 = 0x42;

#[derive(Debug, Clone, Copy, PartialEq)]
struct MiniDspMeta {
    sample_rate_hz: f64,
    in1_gain: u16,
    in2_gain: u16,
    peq_in1_base: u16,
    peq_in2_base: u16,
}

impl MiniDspMeta {
    fn hd_flex() -> Self {
        Self {
            sample_rate_hz: 96_000.0,
            in1_gain: ADDR_IN1_GAIN,
            in2_gain: ADDR_IN2_GAIN,
            peq_in1_base: ADDR_PEQ_IN1_BASE,
            peq_in2_base: ADDR_PEQ_IN2_BASE,
        }
    }

    fn ddrc_flex_dl() -> Self {
        Self {
            sample_rate_hz: 48_000.0,
            in1_gain: ADDR_DDRC_IN1_GAIN,
            in2_gain: ADDR_DDRC_IN2_GAIN,
            peq_in1_base: ADDR_DDRC_PEQ_IN1_BASE,
            peq_in2_base: ADDR_DDRC_PEQ_IN2_BASE,
        }
    }
}

impl Default for MiniDspMeta {
    fn default() -> Self {
        Self::hd_flex()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MiniDspExpect {
    /// Unary writes answer with an empty ACK.
    EmptyAck,
    /// Query commands answer with a frame whose first payload byte is the command id.
    Cmd(u8),
    /// `SetConfig` answers with `ConfigChanged` (`0xAB`) on hardware, or an empty ACK on mocks.
    EmptyAckOrConfigChanged,
}

const RESP_CONFIG_CHANGED: u8 = 0xAB;

/// Classifies one unframed miniDSP reply against the expected response kind.
fn classify_minidsp_response(unframed: &[u8], expect: MiniDspExpect) -> Option<Vec<u8>> {
    match expect {
        MiniDspExpect::EmptyAck => unframed.is_empty().then(Vec::new),
        MiniDspExpect::Cmd(cmd) => {
            (unframed.first() == Some(&cmd)).then(|| unframed.to_vec())
        }
        MiniDspExpect::EmptyAckOrConfigChanged => {
            if unframed.is_empty() || unframed.first() == Some(&RESP_CONFIG_CHANGED) {
                Some(unframed.to_vec())
            } else {
                None
            }
        }
    }
}

pub struct MiniDspDriver {
    meta: Mutex<HashMap<String, MiniDspMeta>>,
}

impl MiniDspDriver {
    pub fn new() -> Self {
        Self {
            meta: Mutex::new(HashMap::new()),
        }
    }

    fn meta_for(&self, path: &str) -> MiniDspMeta {
        lock_unpoison(&self.meta)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or_default()
    }

    #[cfg(windows)]
    fn exchange(
        ch: &crate::drivers::win_hid::HidChannel,
        payload: &[u8],
        expect: MiniDspExpect,
        timeout_ms: u64,
    ) -> Result<Vec<u8>, String> {
        let framed = minidsp_frame(payload);
        ch.send_output_payload(REPORT_ID, &framed, 600)?;

        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(20, 150) as u32;
            let Some(rx) = ch.read_input_until(rem)? else {
                continue;
            };
            let Some(unframed) = minidsp_unframe(&rx) else {
                continue;
            };
            if let Some(matched) = classify_minidsp_response(unframed, expect) {
                return Ok(matched);
            }
        }
        Err(format!(
            "miniDSP HID timeout waiting for response {expect:?}"
        ))
    }
}

impl Default for MiniDspDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl DacDriver for MiniDspDriver {
    fn id(&self) -> &'static str {
        "minidsp"
    }

    fn display_name(&self) -> &'static str {
        "miniDSP"
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if crate::drivers::is_standard_input_hid(hid) {
            return None;
        }
        if hid.vid != MINIDSP_VID {
            return None;
        }
        if hid.output_report_len < 64 || hid.input_report_len < 64 {
            return None;
        }

        let prod_up = hid.product.as_deref().unwrap_or("").to_ascii_uppercase();
        let label = if prod_up.contains("FLEX") {
            "miniDSP Flex (10B Biquad)"
        } else if prod_up.contains("DDRC") {
            "miniDSP DDRC-24 (10B Biquad)"
        } else if prod_up.contains("2X4") {
            "miniDSP 2x4 HD (10B Biquad)"
        } else {
            "miniDSP HID (10B Biquad)"
        };

        let is_ddrc_family = prod_up.contains("DDRC")
            || prod_up.contains("DIRAC")
            || prod_up.contains("FLEX DL")
            || prod_up.contains("FLEXDL");
        let init_meta = if is_ddrc_family {
            MiniDspMeta::ddrc_flex_dl()
        } else {
            MiniDspMeta::hd_flex()
        };
        lock_unpoison(&self.meta).insert(hid.path.to_ascii_lowercase(), init_meta);

        let is_flex = prod_up.contains("FLEX");
        let flex_sources = [
            opt_i18n(0, "optAnalog", "Analog"),
            opt_lit(1, "TOSLINK"),
            opt_lit(2, "S/PDIF"),
            opt_lit(3, "USB"),
            opt_i18n(4, "optBluetooth", "Bluetooth"),
        ];
        let std_sources = [
            opt_i18n(0, "optAnalog", "Analog"),
            opt_lit(1, "TOSLINK"),
            opt_lit(2, "USB"),
        ];
        let source_opts: &[ExtraControlOption] = if is_flex { &flex_sources } else { &std_sources };
        let mut extra_controls = vec![
            ExtraControlSpec::hw_volume(-255, 0, 1, 0.5, " dB"),
            ExtraControlSpec::select_reloading(
                "minidsp_preset",
                &[
                    ExtraControlOption::i18n_num(0, "optPreset", 1, "Preset"),
                    ExtraControlOption::i18n_num(1, "optPreset", 2, "Preset"),
                    ExtraControlOption::i18n_num(2, "optPreset", 3, "Preset"),
                    ExtraControlOption::i18n_num(3, "optPreset", 4, "Preset"),
                ],
            ),
            ExtraControlSpec::select("minidsp_source", source_opts),
            ExtraControlSpec::toggle("minidsp_mute"),
        ];
        if is_flex || prod_up.contains("DDRC") || prod_up.contains("DIRAC") {
            extra_controls.push(ExtraControlSpec::toggle("minidsp_dirac"));
        }

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some(label.to_string()),
            peq_bands: NUM_BANDS,
            peq_gain_min: -12.0,
            peq_gain_max: 12.0,
            peq_q_max: Some(20.0),
            shelf_q_is_slope: false,
            peq_uses_soft_eq: false,
            filter_types: vec![
                FilterType::PK,
                FilterType::LSQ,
                FilterType::HSQ,
                FilterType::LP,
                FilterType::HP,
            ],
            // Writes persist straight into the active preset: never preview on drag;
            // apply once through the confirmed write-only Save flow.
            supports_ram_preview: false,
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
            extra_controls,
            is_software_eq: false,
            // miniDSP stores raw biquad floats in DSP RAM without freq/Q metadata
            write_only: true,
            instant_commit: false,
            ..Default::default()
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;

        let (fw_str, hw_id) = Self::exchange(
            &ch,
            &[CMD_READ_HW_ID],
            MiniDspExpect::Cmd(CMD_READ_HW_ID),
            450,
        )
        .ok()
        .filter(|r| r.len() >= 4)
        .map(|r| {
            (
                Some(format!("FW {}.{} (HW {})", r[1], r[2], r[3])),
                Some(r[3]),
            )
        })
        .unwrap_or((None, None));

        let dsp_ver = Self::exchange(
            &ch,
            &build_read_memory(EEPROM_DSP_VERSION, 1),
            MiniDspExpect::Cmd(CMD_READ_MEMORY),
            350,
        )
        .ok()
        .and_then(|r| r.get(3).copied());

        let mut meta = self.meta_for(path);
        if let (Some(hw), Some(ver)) = (hw_id, dsp_ver) {
            meta = resolve_minidsp_meta(hw, ver);
            lock_unpoison(&self.meta).insert(path.to_ascii_lowercase(), meta);
        }

        // MasterStatus block: 0xFFD8 (preset), 0xFFD9 (source), 0xFFDA (vol), 0xFFDB (mute), 0xFFE0 (dirac bypass)
        let mut extra_values = BTreeMap::new();
        let peq_slot = match Self::exchange(
            &ch,
            &build_read_memory(EEPROM_PRESET, 9),
            MiniDspExpect::Cmd(CMD_READ_MEMORY),
            400,
        ) {
            Ok(r) if r.len() >= 12 => {
                let preset = r[3].min(3);
                extra_values.insert("hw_volume".to_string(), -i32::from(r[5]));
                extra_values.insert("minidsp_preset".to_string(), i32::from(preset));
                extra_values.insert("minidsp_source".to_string(), i32::from(r[4]));
                extra_values.insert("minidsp_mute".to_string(), i32::from(r[6] == 1));
                if caps.extra_controls.iter().any(|c| c.key == "minidsp_dirac") {
                    // 0xFFE0 == 0 means Dirac Live active, 1 means bypassed
                    extra_values.insert("minidsp_dirac".to_string(), i32::from(r[11] == 0));
                }
                preset
            }
            _ => {
                extra_values.insert("minidsp_preset".to_string(), 0);
                extra_values.insert("minidsp_source".to_string(), 2);
                extra_values.insert("minidsp_mute".to_string(), 0);
                0
            }
        };

        let global_gain_db = Self::exchange(
            &ch,
            &build_read_floats(meta.in1_gain, 1),
            MiniDspExpect::Cmd(CMD_READ_FLOATS),
            350,
        )
        .ok()
        .and_then(|r| {
            if r.len() >= 7 {
                let g = f32::from_le_bytes([r[3], r[4], r[5], r[6]]);
                if g.is_finite() {
                    Some(((g * 10.0).round() / 10.0).clamp(-12.0, 12.0))
                } else {
                    None
                }
            } else {
                None
            }
        })
        .unwrap_or(0.0);

        let bands = (0..caps.peq_bands)
            .map(|i| default_peq_band(i, default_band_freq(i as usize, caps.peq_bands as usize)))
            .collect();

        Ok(HardwareState {
            firmware_version: fw_str,
            peq_slot,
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
            extra_values,
            dual_channel_peq: false,
            bands_right: Vec::new(),
            soft_dsp_extras: Default::default(),
        })
    }

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("miniDSP HID requires Windows".to_string())
    }

    fn apply_peq_ram(
        &self,
        path: &str,
        slot: u8,
        global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        self.apply_dual_peq_ram(path, slot, global_gain_db, bands, bands)
    }

    fn apply_dual_peq_ram(
        &self,
        path: &str,
        _slot: u8,
        global_gain_db: f32,
        left_bands: &[PeqBand],
        right_bands: &[PeqBand],
    ) -> Result<(), String> {
        #[cfg(windows)]
        {
            let meta = self.meta_for(path);
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;

            let g = global_gain_db.clamp(-12.0, 12.0);
            Self::exchange(
                &ch,
                &build_write_f32(meta.in1_gain, g),
                MiniDspExpect::EmptyAck,
                400,
            )?;
            Self::exchange(
                &ch,
                &build_write_f32(meta.in2_gain, g),
                MiniDspExpect::EmptyAck,
                400,
            )?;

            for (base, chan_bands) in [
                (meta.peq_in1_base, left_bands),
                (meta.peq_in2_base, right_bands),
            ] {
                for i in 0..NUM_BANDS as usize {
                    let (coeffs, bypassed) = match chan_bands.get(i) {
                        Some(b) if b.enabled => (
                            compute_minidsp_biquad(
                                b.freq as f64,
                                b.gain.clamp(-12.0, 12.0) as f64,
                                b.q.clamp(0.1, 20.0) as f64,
                                b.filter_type,
                                meta.sample_rate_hz,
                            ),
                            false,
                        ),
                        _ => ([1.0f32, 0.0, 0.0, 0.0, 0.0], true),
                    };
                    let addr = base + (i as u16) * PEQ_STRIDE;
                    Self::exchange(
                        &ch,
                        &build_write_biquad(addr, coeffs),
                        MiniDspExpect::EmptyAck,
                        400,
                    )?;
                    Self::exchange(
                        &ch,
                        &build_biquad_bypass(addr, bypassed),
                        MiniDspExpect::EmptyAck,
                        400,
                    )?;
                }
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, global_gain_db, left_bands, right_bands);
            Err("miniDSP HID requires Windows".to_string())
        }
    }

    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        // miniDSP writes take effect immediately in active preset RAM/Flash;
        // still apply bypass when saving/applying a disabled profile.
        if !enabled {
            return self.set_peq_enabled(path, slot, false);
        }
        Ok(())
    }

    fn set_peq_enabled(&self, path: &str, _slot: u8, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let meta = self.meta_for(path);
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let bypassed = !enabled;
            for i in 0..NUM_BANDS as u16 {
                for base in [meta.peq_in1_base, meta.peq_in2_base] {
                    let addr = base + i * PEQ_STRIDE;
                    Self::exchange(
                        &ch,
                        &build_biquad_bypass(addr, bypassed),
                        MiniDspExpect::EmptyAck,
                        400,
                    )?;
                }
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, enabled);
            Err("miniDSP HID requires Windows".to_string())
        }
    }

    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        let payload: Vec<u8> = match key {
            "hw_volume" => vec![CMD_SET_VOLUME, value.saturating_neg().clamp(0, 255) as u8],
            // SetConfig { config, reset: false } — NEVER send reset=1 (factory wipes slot!)
            "minidsp_preset" => vec![CMD_SET_CONFIG, (value.clamp(0, 3)) as u8, 0x00],
            "minidsp_source" => vec![CMD_SET_SOURCE, (value.clamp(0, 6)) as u8],
            "minidsp_mute" => vec![CMD_SET_MUTE, u8::from(value != 0)],
            // DiracBypass: 0 = Dirac active, 1 = bypassed
            "minidsp_dirac" => vec![CMD_DIRAC_BYPASS, u8::from(value == 0)],
            _ => return Err(format!("Unsupported miniDSP extra control: {key}")),
        };
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let expect = if key == "minidsp_preset" {
                MiniDspExpect::EmptyAckOrConfigChanged
            } else {
                MiniDspExpect::EmptyAck
            };
            Self::exchange(&ch, &payload, expect, 600).map(|_| ())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, payload);
            Err("miniDSP HID requires Windows".to_string())
        }
    }
}

/// Resolves DSP sample rate and symbol addresses from `(hw_id, dsp_version)` per
/// `minidsp-rs/protocol/src/device/probe.rs` (`(10,101)` = DDRC-24, `(27,105)` = Flex DL).
fn resolve_minidsp_meta(hw_id: u8, dsp_version: u8) -> MiniDspMeta {
    match (hw_id, dsp_version) {
        (10, 100) | (27, 100) => MiniDspMeta::hd_flex(), // 2x4 HD, Flex (non-Dirac)
        (10, 101) | (27, 101) | (27, 105) => MiniDspMeta::ddrc_flex_dl(), // DDRC-24, Flex DL (Dirac)
        _ => MiniDspMeta::hd_flex(),
    }
}

/// Resolves internal DSP sample rate from `(hw_id, dsp_version)` per `minidsp-rs/protocol/src/device/probe.rs`.
pub fn resolve_minidsp_sample_rate(hw_id: u8, dsp_version: u8) -> f64 {
    resolve_minidsp_meta(hw_id, dsp_version).sample_rate_hz
}

/// Frames a miniDSP command: `[len = payload.len() + 1, payload..., checksum]`.
pub fn minidsp_frame(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 2);
    out.push((payload.len() + 1) as u8);
    out.extend_from_slice(payload);
    let csum = (out.iter().map(|&b| b as u32).sum::<u32>() & 0xFF) as u8;
    out.push(csum);
    out
}

/// Extracts payload from a miniDSP HID input report (stripping optional leading Report ID `0x00`)
/// and verifies the trailing additive checksum byte.
pub fn minidsp_unframe(rx: &[u8]) -> Option<&[u8]> {
    let body = if rx.first() == Some(&REPORT_ID) {
        &rx[1..]
    } else {
        rx
    };
    let len = *body.first()? as usize;
    // `len` covers the length byte, payload and trailing checksum byte: full frame is `len + 1` bytes.
    if len == 0 || body.len() < len + 1 {
        return None;
    }
    let expected_csum = (body[..len].iter().map(|&b| b as u32).sum::<u32>() & 0xFF) as u8;
    if body[len] != expected_csum {
        return None;
    }
    Some(&body[1..len])
}

pub fn build_read_memory(addr: u16, size: u8) -> [u8; 4] {
    let [hi, lo] = addr.to_be_bytes();
    [CMD_READ_MEMORY, hi, lo, size]
}

pub fn build_read_floats(addr: u16, count: u8) -> [u8; 4] {
    let [hi, lo] = addr.to_be_bytes();
    [CMD_READ_FLOATS, hi, lo, count]
}

pub fn build_write_f32(addr: u16, val: f32) -> [u8; 7] {
    let [hi, lo] = (0x8000 | (addr & 0x7FFF)).to_be_bytes();
    let fb = val.to_le_bytes();
    [CMD_WRITE_DSP, hi, lo, fb[0], fb[1], fb[2], fb[3]]
}

pub fn build_biquad_bypass(addr: u16, bypassed: bool) -> [u8; 3] {
    let encoded = if bypassed {
        0x8000 | (addr & 0x7FFF)
    } else {
        addr & 0x7FFF
    };
    let [hi, lo] = encoded.to_be_bytes();
    [CMD_BIQUAD_BYPASS, hi, lo]
}

/// Encodes `CMD 0x30 WriteBiquad`: `[0x30, addr|0x8000 (BE), 0x00, 0x00, 5 × f32 LE]`.
pub fn build_write_biquad(addr: u16, coeffs: [f32; 5]) -> [u8; 25] {
    let mut out = [0u8; 25];
    out[0] = CMD_WRITE_BIQUAD;
    out[1..3].copy_from_slice(&(0x8000 | (addr & 0x7FFF)).to_be_bytes());
    out[3] = 0;
    out[4] = 0;
    for (idx, c) in coeffs.iter().enumerate() {
        out[5 + idx * 4..9 + idx * 4].copy_from_slice(&c.to_le_bytes());
    }
    out
}

/// RBJ Audio EQ Cookbook floating-point biquad `[b0/a0, b1/a0, b2/a0, -(a1/a0), -(a2/a0)]`
/// matching miniDSP SHARC sign convention (inverted a1, a2).
pub fn compute_minidsp_biquad(
    freq: f64,
    gain_db: f64,
    q: f64,
    ftype: FilterType,
    sample_rate: f64,
) -> [f32; 5] {
    let c = compute_rbj_biquad_f64(freq, gain_db, q, ftype, sample_rate);
    [
        c[0] as f32,
        c[1] as f32,
        c[2] as f32,
        c[3] as f32,
        c[4] as f32,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minidsp_framing_matches_minidsp_rs_test_vectors() {
        // Exact vector from minidsp-rs/protocol/src/packet.rs::test::frame_test
        let framed = minidsp_frame(&[0x05, 0xFF, 0xDA, 0x02]);
        assert_eq!(framed, vec![5, 0x05, 0xFF, 0xDA, 0x02, 229]);

        // Valid checksum = (0x03 + 0x01 + 0x02) & 0xFF = 0x06.
        assert_eq!(
            minidsp_unframe(&[0x03, 0x01, 0x02, 0x06, 0xFF]),
            Some(&[0x01, 0x02][..])
        );
        // Length must cover the checksum byte too (`len + 1` total bytes), and bad checksum is rejected.
        assert_eq!(minidsp_unframe(&[0x03, 0x01, 0x02, 0x06]), Some(&[0x01, 0x02][..]));
        assert_eq!(minidsp_unframe(&[0x03, 0x01, 0x02, 0xFF]), None);
        assert_eq!(minidsp_unframe(&[0x03, 0x01, 0x02]), None);
        assert_eq!(minidsp_unframe(&[0x00, 0x03, 0x01, 0x02, 0x06, 0xFF]), Some(&[0x01, 0x02][..]));
        assert_eq!(minidsp_unframe(&[]), None);
    }

    #[test]
    fn minidsp_response_classification_accepts_config_changed_and_empty_ack() {
        assert_eq!(
            classify_minidsp_response(&[], MiniDspExpect::EmptyAck),
            Some(Vec::new())
        );
        assert_eq!(
            classify_minidsp_response(&[0x05], MiniDspExpect::EmptyAck),
            None
        );
        assert_eq!(
            classify_minidsp_response(&[0x31, 1, 2, 10], MiniDspExpect::Cmd(0x31)),
            Some(vec![0x31, 1, 2, 10])
        );
        assert_eq!(
            classify_minidsp_response(&[0x14, 0, 26], MiniDspExpect::Cmd(0x31)),
            None
        );
        // SetConfig: ConfigChanged (0xAB) must be accepted instead of timing out.
        assert_eq!(
            classify_minidsp_response(&[0xAB], MiniDspExpect::EmptyAckOrConfigChanged),
            Some(vec![0xAB])
        );
        assert_eq!(
            classify_minidsp_response(&[], MiniDspExpect::EmptyAckOrConfigChanged),
            Some(Vec::new())
        );
        assert_eq!(
            classify_minidsp_response(&[0x05], MiniDspExpect::EmptyAckOrConfigChanged),
            None
        );
    }

    #[test]
    fn minidsp_meta_address_table_matches_models() {
        let cases = [
            // (hw_id, dsp_version, sr, in1, in2, peq1, peq2)
            (10, 100, 96_000.0, 26, 27, 8280, 8330), // 2x4 HD
            (10, 101, 48_000.0, 34, 138, 46, 150),   // DDRC-24
            (27, 100, 96_000.0, 26, 27, 8280, 8330), // Flex
            (27, 105, 48_000.0, 34, 138, 46, 150),   // Flex DL
        ];
        for (hw, ver, sr, in1, in2, peq1, peq2) in cases {
            let meta = resolve_minidsp_meta(hw, ver);
            assert_eq!(meta.sample_rate_hz, sr, "sr for ({hw},{ver})");
            assert_eq!(meta.in1_gain, in1, "in1 for ({hw},{ver})");
            assert_eq!(meta.in2_gain, in2, "in2 for ({hw},{ver})");
            assert_eq!(meta.peq_in1_base, peq1, "peq1 for ({hw},{ver})");
            assert_eq!(meta.peq_in2_base, peq2, "peq2 for ({hw},{ver})");
            assert_eq!(resolve_minidsp_sample_rate(hw, ver), sr);
        }
        assert_eq!(MiniDspMeta::default(), MiniDspMeta::hd_flex());
    }

    #[test]
    fn minidsp_probe_rejects_short_report_either_direction() {
        let drv = MiniDspDriver::new();
        let mut hid = HidDeviceInfo {
            path: "hid://minidsp_short".into(),
            transport: crate::drivers::TransportKind::Hid,
            vid: MINIDSP_VID,
            pid: 0x0044,
            version: 0,
            manufacturer: Some("miniDSP".into()),
            product: Some("miniDSP Flex".into()),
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
        };
        assert!(drv.probe(&hid).is_some());
        hid.input_report_len = 63;
        assert!(drv.probe(&hid).is_none());
        hid.input_report_len = 64;
        hid.output_report_len = 63;
        assert!(drv.probe(&hid).is_none());
    }

    #[test]
    fn minidsp_probe_initializes_meta_from_product_name() {
        let drv = MiniDspDriver::new();
        let make = |product: &str| HidDeviceInfo {
            path: format!("hid://{product}"),
            transport: crate::drivers::TransportKind::Hid,
            vid: MINIDSP_VID,
            pid: 0x0044,
            version: 0,
            manufacturer: Some("miniDSP".into()),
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
        };
        for (product, expected) in [
            ("miniDSP 2x4 HD", MiniDspMeta::hd_flex()),
            ("miniDSP Flex", MiniDspMeta::hd_flex()),
            ("miniDSP DDRC-24", MiniDspMeta::ddrc_flex_dl()),
            ("miniDSP Flex DL", MiniDspMeta::ddrc_flex_dl()),
        ] {
            let hid = make(product);
            assert!(drv.probe(&hid).is_some(), "{product} should probe");
            assert_eq!(drv.meta_for(&hid.path), expected, "{product} meta");
        }
    }

    #[test]
    fn minidsp_biquad_write_bypass_and_probe() {
        // Unity 0 dB peaking filter produces [1, 0, 0, ...] gain=1
        let unity = compute_minidsp_biquad(1000.0, 0.0, 1.0, FilterType::PK, 96_000.0);
        assert!((unity[0] - 1.0).abs() < 1e-5);
        assert!((unity[1] + unity[3]).abs() < 1e-5);
        assert!((unity[2] + unity[4]).abs() < 1e-5);

        // Degenerate freq -> safe unity passthrough
        assert_eq!(
            compute_minidsp_biquad(0.0, 6.0, 1.0, FilterType::PK, 96_000.0),
            [1.0, 0.0, 0.0, 0.0, 0.0]
        );

        let pkt = build_write_biquad(ADDR_PEQ_IN1_BASE, unity);
        assert_eq!(pkt[0], CMD_WRITE_BIQUAD);
        assert_eq!(u16::from_be_bytes([pkt[1], pkt[2]]), 0x8000 | 8280);
        assert_eq!(&pkt[3..5], &[0x00, 0x00]);
        assert_eq!(
            f32::from_le_bytes([pkt[5], pkt[6], pkt[7], pkt[8]]),
            unity[0]
        );

        assert_eq!(build_biquad_bypass(8280, true), [0x19, 0xA0, 0x58]);
        assert_eq!(build_biquad_bypass(8280, false), [0x19, 0x20, 0x58]);

        assert_eq!(resolve_minidsp_sample_rate(10, 100), 96_000.0);
        assert_eq!(resolve_minidsp_sample_rate(10, 101), 48_000.0);
        assert_eq!(resolve_minidsp_sample_rate(27, 100), 96_000.0);
        assert_eq!(resolve_minidsp_sample_rate(27, 105), 48_000.0);

        let drv = MiniDspDriver::new();
        let hid = HidDeviceInfo {
            path: "hid://minidsp_flex".into(),
            transport: crate::drivers::TransportKind::Hid,
            vid: MINIDSP_VID,
            pid: 0x0044,
            version: 0,
            manufacturer: Some("miniDSP".into()),
            product: Some("miniDSP Flex".into()),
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
        };
        let caps = drv.probe(&hid).expect("miniDSP Flex should match");
        assert_eq!(caps.peq_bands, 10);
        assert!(caps.write_only);
        assert!(!caps.instant_commit);
        assert!(!caps.supports_ram_preview);
        assert!(!caps.can_live_preview_peq());
        assert!(caps.has_global_gain);
    }

    #[test]
    fn minidsp_volume_attenuation_handles_i32_min_without_overflow() {
        let atten = |v: i32| v.saturating_neg().clamp(0, 255) as u8;
        assert_eq!(atten(0), 0);
        assert_eq!(atten(-40), 40);
        assert_eq!(atten(-255), 255);
        assert_eq!(atten(i32::MIN), 255);
        assert_eq!(atten(15), 0);
    }
}
