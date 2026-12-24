//! USB Serial (CDC-ACM) DAC drivers (P4a):
//! 1. **JDS Labs Element IV** (`0x152A:0x88FA`, 19200 baud, NUL-terminated JSON RPC).
//! 2. **FiiO USB Audio DSP dongle** (`0x1A86:0x55D3` + product name guard, 57600 baud,
//!    FiiO `AA 0A` / `BB 0B` ... `EE` framing).
//!
//! Safety guard (§6.2): Generic USB-UART VID `0x1A86` is NEVER matched by VID alone;
//! FiiO USB Serial strictly requires BOTH `PID == 0x55D3` AND a matching product/vendor string.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use serde_json::{json, Map, Value};

use crate::drivers::serial_io::SerialChannel;
use crate::drivers::{DacDriver, HidDeviceInfo, TransportKind};
use crate::model::{
    default_band_freq, DriverCapabilities, ExtraControlSpec, FilterType, HardwareState, PeqBand,
};
use crate::state::lock_unpoison;

// ── 1. JDS Labs Element IV (0x152A:0x88FA) ────────────────────────────────────

pub const JDS_VID: u16 = 0x152A;
pub const JDS_ELEMENT_IV_PID: u16 = 0x88FA;
const JDS_BAUD: u32 = 19_200;
const JDS_BAND_GAIN_MIN: f32 = -30.0;
const JDS_BAND_GAIN_MAX: f32 = 30.0;
const JDS_PREAMP_MIN: f32 = -30.0;
const JDS_PREAMP_MAX: f32 = 3.0;
const JDS_Q_MAX: f32 = 50.0;
const JDS_SHELF2_Q_MAX: f32 = 3.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JdsFilterLayout {
    TenBandLegacy,
    TwelveBand,
}

#[derive(Debug, Clone)]
pub struct JdsDescribeState {
    pub preamp_db: f32,
    pub bands: Vec<PeqBand>,
    pub layout: JdsFilterLayout,
    pub flattened_section: Value,
    pub output_slot: Option<u8>,
}

const JDS_FILTER_12_ORDER: [&str; 12] = [
    "Lowshelf 1",
    "Lowshelf 2",
    "Peaking 1",
    "Peaking 2",
    "Peaking 3",
    "Peaking 4",
    "Peaking 5",
    "Peaking 6",
    "Peaking 7",
    "Peaking 8",
    "Highshelf 1",
    "Highshelf 2",
];

const JDS_FILTER_10_ORDER: [&str; 10] = [
    "Lowshelf",
    "Peaking 1",
    "Peaking 2",
    "Peaking 3",
    "Peaking 4",
    "Peaking 5",
    "Peaking 6",
    "Peaking 7",
    "Peaking 8",
    "Highshelf",
];

fn flatten_jds_current_values(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            if let Some(current) = map.get("Current") {
                return flatten_jds_current_values(current);
            }
            Value::Object(
                map.iter()
                    .map(|(key, child)| (key.clone(), flatten_jds_current_values(child)))
                    .collect(),
            )
        }
        Value::Array(items) => {
            Value::Array(items.iter().map(flatten_jds_current_values).collect())
        }
        _ => value.clone(),
    }
}

fn jds_q_max_for_slot(slot: usize) -> f32 {
    if matches!(slot, 1 | 10 | 11) {
        JDS_SHELF2_Q_MAX
    } else {
        JDS_Q_MAX
    }
}

pub fn align_jds_12_filters(bands: &[PeqBand]) -> Vec<(String, PeqBand)> {
    let mut slots: [Option<PeqBand>; 12] = std::array::from_fn(|_| None);
    for b in bands {
        let slot = b.index as usize;
        if slot >= 12 || slots[slot].is_some() {
            continue;
        }
        slots[slot] = Some(PeqBand {
            index: b.index,
            enabled: b.enabled,
            filter_type: b.filter_type,
            freq: b.freq.clamp(20.0, 20000.0),
            gain: if b.enabled {
                b.gain.clamp(JDS_BAND_GAIN_MIN, JDS_BAND_GAIN_MAX)
            } else {
                0.0
            },
            q: b.q.clamp(0.1, jds_q_max_for_slot(slot)),
        });
    }

    let mut aligned = Vec::with_capacity(12);
    for (i, &slot_name) in JDS_FILTER_12_ORDER.iter().enumerate().take(2) {
        let band = slots[i].clone().unwrap_or(PeqBand {
            index: i as u8,
            enabled: true,
            filter_type: FilterType::LSQ,
            freq: 80.0,
            gain: 0.0,
            q: 0.707,
        });
        aligned.push((slot_name.to_string(), band));
    }
    for i in 0..8 {
        let slot = 2 + i;
        let band = slots[slot].clone().unwrap_or(PeqBand {
            index: (2 + i) as u8,
            enabled: true,
            filter_type: FilterType::PK,
            freq: default_band_freq(i + 1, 10),
            gain: 0.0,
            q: 0.707,
        });
        aligned.push((JDS_FILTER_12_ORDER[2 + i].to_string(), band));
    }
    for i in 0..2 {
        let slot = 10 + i;
        let band = slots[slot].clone().unwrap_or(PeqBand {
            index: (10 + i) as u8,
            enabled: true,
            filter_type: FilterType::HSQ,
            freq: 10000.0,
            gain: 0.0,
            q: 0.707,
        });
        aligned.push((JDS_FILTER_12_ORDER[10 + i].to_string(), band));
    }
    aligned
}

pub fn align_jds_10_filters(bands: &[PeqBand]) -> Vec<(String, PeqBand)> {
    let compact_source = bands.len() == 10
        && bands
            .iter()
            .enumerate()
            .all(|(position, band)| band.index as usize == position);
    let canonical_slots = [0usize, 2, 3, 4, 5, 6, 7, 8, 9, 10];
    let mut aligned = Vec::with_capacity(10);

    for (position, name) in JDS_FILTER_10_ORDER.iter().enumerate() {
        let source_slot = if compact_source {
            position
        } else {
            canonical_slots[position]
        };
        let source = bands
            .iter()
            .find(|band| band.index as usize == source_slot)
            .cloned()
            .unwrap_or(PeqBand {
                index: source_slot as u8,
                enabled: true,
                filter_type: match position {
                    0 => FilterType::LSQ,
                    9 => FilterType::HSQ,
                    _ => FilterType::PK,
                },
                freq: match position {
                    0 => 80.0,
                    9 => 10_000.0,
                    _ => 1_000.0,
                },
                gain: 0.0,
                q: 0.707,
            });
        let filter_type = match position {
            0 => FilterType::LSQ,
            9 => FilterType::HSQ,
            _ => FilterType::PK,
        };
        let q_max = if matches!(position, 0 | 9) {
            JDS_SHELF2_Q_MAX
        } else {
            JDS_Q_MAX
        };
        aligned.push((
            (*name).to_string(),
            PeqBand {
                index: source_slot as u8,
                filter_type,
                freq: source.freq.clamp(20.0, 20_000.0),
                gain: if source.enabled {
                    source.gain.clamp(JDS_BAND_GAIN_MIN, JDS_BAND_GAIN_MAX)
                } else {
                    0.0
                },
                q: source.q.clamp(0.1, q_max),
                ..source
            },
        ));
    }
    aligned
}

pub fn build_jds_describe_cmd() -> Vec<u8> {
    let mut b = r#"{"Product":"JDS Labs Element IV","Action":"Describe"}"#
        .as_bytes()
        .to_vec();
    b.push(0);
    b
}

pub fn build_jds_output_mode_cmd(slot: u8) -> Vec<u8> {
    let payload = json!({
        "Product": "JDS Labs Element IV",
        "Format Output": true,
        "Action": "Update",
        "Configuration": {
            "General": {
                "Output Mode": if slot == 1 { "RCA" } else { "Headphone" }
            }
        }
    });
    let mut bytes = payload.to_string().into_bytes();
    bytes.push(0);
    bytes
}

pub fn build_jds_update_cmd(
    slot: u8,
    bands: &[PeqBand],
    preamp_db: f32,
    layout: JdsFilterLayout,
    flattened_section: Option<&Value>,
) -> Vec<u8> {
    let aligned = match layout {
        JdsFilterLayout::TenBandLegacy => align_jds_10_filters(bands),
        JdsFilterLayout::TwelveBand => align_jds_12_filters(bands),
    };
    let mut dsp_map = flattened_section
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for name in JDS_FILTER_12_ORDER.iter().chain(JDS_FILTER_10_ORDER.iter()) {
        dsp_map.remove(*name);
    }
    dsp_map.insert(
        "Preamp".to_string(),
        json!({
            "Gain": (preamp_db.clamp(JDS_PREAMP_MIN, JDS_PREAMP_MAX) * 100.0).round() / 100.0,
            "Mode": "MANUAL"
        }),
    );
    for (name, band) in aligned {
        let mut filter_obj = Map::new();
        filter_obj.insert(
            "Gain".to_string(),
            json!((band.gain * 100.0).round() / 100.0),
        );
        filter_obj.insert("Frequency".to_string(), json!(band.freq.round() as i32));
        filter_obj.insert("Q".to_string(), json!((band.q * 1000.0).round() / 1000.0));
        if layout == JdsFilterLayout::TwelveBand {
            let type_str = match band.filter_type {
                FilterType::LSQ => "LOWSHELF",
                FilterType::HSQ => "HIGHSHELF",
                _ => "PEAKING",
            };
            filter_obj.insert("Type".to_string(), json!(type_str));
        }
        dsp_map.insert(name, Value::Object(filter_obj));
    }

    let section = if slot == 1 { "RCA" } else { "Headphone" };
    let mut dsp_root = Map::new();
    dsp_root.insert(section.to_string(), Value::Object(dsp_map));

    let payload = json!({
        "Product": "JDS Labs Element IV",
        "Format Output": true,
        "Action": "Update",
        "Configuration": {
            "DSP": Value::Object(dsp_root)
        }
    });
    let mut bytes = payload.to_string().into_bytes();
    bytes.push(0);
    bytes
}

pub fn parse_jds_describe_state(raw: &str, slot: u8) -> Result<JdsDescribeState, String> {
    let trimmed = raw.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    let root: Value = serde_json::from_str(trimmed)
        .map_err(|e| format!("JDS Labs Describe JSON parse error: {e}"))?;
    let dsp = root
        .get("Configuration")
        .and_then(|c| c.get("DSP"))
        .ok_or_else(|| "JDS Labs Describe missing Configuration.DSP".to_string())?;
    let output_slot = root
        .get("Configuration")
        .and_then(|c| c.get("General"))
        .and_then(|g| g.get("Output Mode"))
        .and_then(|m| m.get("Current"))
        .and_then(Value::as_str)
        .and_then(|mode| match mode {
            "Headphone" => Some(0),
            "RCA" => Some(1),
            _ => None,
        });
    let effective_slot = output_slot.unwrap_or(slot);
    let section = if effective_slot == 1 {
        dsp.get("RCA").or_else(|| dsp.get("Headphone"))
    } else {
        dsp.get("Headphone")
    }
    .ok_or_else(|| "JDS Labs Describe missing DSP section".to_string())?;
    let has_legacy_names =
        section.get("Lowshelf").is_some() || section.get("Highshelf").is_some();
    let layout = if has_legacy_names {
        JdsFilterLayout::TenBandLegacy
    } else {
        JdsFilterLayout::TwelveBand
    };

    let preamp = section
        .get("Preamp")
        .and_then(|p| p.get("Gain"))
        .and_then(|g| g.get("Current"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0) as f32;
    let preamp = preamp.clamp(JDS_PREAMP_MIN, JDS_PREAMP_MAX);

    let parse_filter =
        |idx: u8, name: &str, default_ft: FilterType, default_freq: f32| -> PeqBand {
            let Some(f) = section.get(name) else {
                return PeqBand {
                    index: idx,
                    enabled: false,
                    filter_type: default_ft,
                    freq: default_freq,
                    gain: 0.0,
                    q: 0.707,
                };
            };
            let freq = f
                .get("Frequency")
                .and_then(|x| x.get("Current"))
                .and_then(|v| v.as_f64())
                .unwrap_or(default_freq as f64) as f32;
            let gain = f
                .get("Gain")
                .and_then(|x| x.get("Current"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0) as f32;
            let q = f
                .get("Q")
                .and_then(|x| x.get("Current"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.707) as f32;
            let filter_type = match f
                .get("Type")
                .and_then(|x| x.get("Current"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
            {
                "LOWSHELF" => FilterType::LSQ,
                "HIGHSHELF" => FilterType::HSQ,
                "PEAKING" => FilterType::PK,
                _ => default_ft,
            };
            // JDS has no separate enable flag: disabled bands are written as
            // 0 dB, so infer the state from the stored gain.
            let enabled = gain.abs() > 0.005;
            PeqBand {
                index: idx,
                enabled,
                filter_type,
                freq: freq.clamp(20.0, 20000.0),
                gain: gain.clamp(JDS_BAND_GAIN_MIN, JDS_BAND_GAIN_MAX),
                q: q.clamp(
                    0.1,
                    if layout == JdsFilterLayout::TenBandLegacy
                        && matches!(default_ft, FilterType::LSQ | FilterType::HSQ)
                    {
                        JDS_SHELF2_Q_MAX
                    } else {
                        jds_q_max_for_slot(idx as usize)
                    },
                ),
            }
        };

    let mut bands = Vec::with_capacity(match layout {
        JdsFilterLayout::TenBandLegacy => 10,
        JdsFilterLayout::TwelveBand => 12,
    });
    if layout == JdsFilterLayout::TenBandLegacy {
        bands.push(parse_filter(0, "Lowshelf", FilterType::LSQ, 80.0));
        for i in 0..8 {
            bands.push(parse_filter(
                (1 + i) as u8,
                &format!("Peaking {}", i + 1),
                FilterType::PK,
                default_band_freq(i + 1, 10),
            ));
        }
        bands.push(parse_filter(9, "Highshelf", FilterType::HSQ, 10_000.0));
    } else {
        bands.push(parse_filter(0, "Lowshelf 1", FilterType::LSQ, 80.0));
        bands.push(parse_filter(1, "Lowshelf 2", FilterType::LSQ, 80.0));
        for i in 0..8 {
            bands.push(parse_filter(
                (2 + i) as u8,
                &format!("Peaking {}", i + 1),
                FilterType::PK,
                default_band_freq(i + 1, 10),
            ));
        }
        bands.push(parse_filter(10, "Highshelf 1", FilterType::HSQ, 10_000.0));
        bands.push(parse_filter(11, "Highshelf 2", FilterType::HSQ, 10_000.0));
    }

    Ok(JdsDescribeState {
        preamp_db: preamp,
        bands,
        layout,
        flattened_section: flatten_jds_current_values(section),
        output_slot,
    })
}

fn read_jds_response(ch: &SerialChannel, timeout_ms: u64) -> Result<Vec<u8>, String> {
    ch.read_until_extract(timeout_ms, |buf| {
        buf.iter()
            .position(|&byte| byte == 0)
            .map(|index| (index + 1, buf[..index].to_vec()))
    })
    .map_err(|error| format!("JDS Labs response timeout: {error}"))
}

pub struct JdsLabsElementDriver {
    active_slots: Mutex<HashMap<String, u8>>,
    filter_layouts: Mutex<HashMap<String, JdsFilterLayout>>,
    sections: Mutex<HashMap<String, Value>>,
    saved_peq: Mutex<HashMap<String, (f32, Vec<PeqBand>)>>,
}

impl Default for JdsLabsElementDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl JdsLabsElementDriver {
    pub fn new() -> Self {
        Self {
            active_slots: Mutex::new(HashMap::new()),
            filter_layouts: Mutex::new(HashMap::new()),
            sections: Mutex::new(HashMap::new()),
            saved_peq: Mutex::new(HashMap::new()),
        }
    }

    fn slot_for(&self, path: &str) -> u8 {
        lock_unpoison(&self.active_slots)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or(0)
    }

    fn filter_layout_for(&self, path: &str) -> Option<JdsFilterLayout> {
        lock_unpoison(&self.filter_layouts)
            .get(&path.to_ascii_lowercase())
            .copied()
    }

    fn remember_filter_layout(&self, path: &str, layout: JdsFilterLayout) {
        lock_unpoison(&self.filter_layouts).insert(path.to_ascii_lowercase(), layout);
    }

    fn section_cache_key(path: &str, slot: u8) -> String {
        format!("{}|{slot}", path.to_ascii_lowercase())
    }

    fn section_for(&self, path: &str, slot: u8) -> Option<Value> {
        lock_unpoison(&self.sections)
            .get(&Self::section_cache_key(path, slot))
            .cloned()
    }

    fn remember_describe(&self, path: &str, slot: u8, state: &JdsDescribeState) {
        self.remember_filter_layout(path, state.layout);
        lock_unpoison(&self.sections).insert(
            Self::section_cache_key(path, slot),
            state.flattened_section.clone(),
        );
    }
}

impl DacDriver for JdsLabsElementDriver {
    fn id(&self) -> &'static str {
        "jds_labs"
    }

    fn display_name(&self) -> &'static str {
        "JDS Labs Element IV (USB Serial)"
    }

    fn transport(&self) -> TransportKind {
        TransportKind::Serial
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if hid.transport != TransportKind::Serial
            || hid.vid != JDS_VID
            || hid.pid != JDS_ELEMENT_IV_PID
        {
            return None;
        }
        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some("Element IV · USB Serial JSON".to_string()),
            peq_bands: 12,
            peq_gain_min: JDS_BAND_GAIN_MIN,
            peq_gain_max: JDS_BAND_GAIN_MAX,
            peq_q_max: Some(JDS_Q_MAX),
            shelf_q_is_slope: false,
            filter_types: vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ],
            supports_ram_preview: true,
            has_peq_toggle: true,
            has_global_gain: true,
            global_gain_range_db: Some((JDS_PREAMP_MIN, JDS_PREAMP_MAX)),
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
            extra_controls: vec![ExtraControlSpec::select_reloading(
                "jds_output_slot",
                "EQ 输出通道",
                "EQ Output Channel",
                &[(0, "Headphone"), (1, "RCA")],
            )],
            is_software_eq: false,
            write_only: false,
            instant_commit: true,
        })
    }

    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let requested_slot = self.slot_for(path);
        let ch = SerialChannel::open_path(path, JDS_BAUD)?;
        ch.write_all(&build_jds_describe_cmd())?;
        let resp = read_jds_response(&ch, 3000)?;
        let raw_str = String::from_utf8_lossy(&resp);
        let state = parse_jds_describe_state(&raw_str, requested_slot)?;
        let slot = state.output_slot.unwrap_or(requested_slot);
        if state.output_slot.is_some() {
            lock_unpoison(&self.active_slots).insert(path.to_ascii_lowercase(), slot);
        }
        self.remember_describe(path, slot, &state);
        let global_gain_db = state.preamp_db;
        let bands = state.bands;
        let peq_enabled = bands.iter().any(|b| b.gain.abs() > 0.01) || global_gain_db.abs() > 0.01;
        if peq_enabled {
            lock_unpoison(&self.saved_peq).insert(
                Self::section_cache_key(path, slot),
                (global_gain_db, bands.clone()),
            );
        }
        let mut extra_values = BTreeMap::new();
        extra_values.insert("jds_output_slot".to_string(), i32::from(slot));
        Ok(HardwareState {
            firmware_version: None,
            peq_slot: slot,
            peq_enabled,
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
        })
    }

    fn apply_peq_ram(
        &self,
        path: &str,
        _slot: u8,
        global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        let mut effective_slot = self.slot_for(path);
        let ch = SerialChannel::open_path(path, JDS_BAUD)?;
        let mut layout = self.filter_layout_for(path);
        let mut flattened_section = self.section_for(path, effective_slot);
        if layout.is_none() || flattened_section.is_none() {
            ch.write_all(&build_jds_describe_cmd())?;
            let describe = read_jds_response(&ch, 3000)?;
            let state =
                parse_jds_describe_state(&String::from_utf8_lossy(&describe), effective_slot)?;
            if let Some(hw_slot) = state.output_slot {
                effective_slot = hw_slot;
                lock_unpoison(&self.active_slots).insert(path.to_ascii_lowercase(), hw_slot);
            }
            self.remember_describe(path, effective_slot, &state);
            layout = Some(state.layout);
            flattened_section = Some(state.flattened_section);
        }
        let layout =
            layout.ok_or_else(|| "JDS Labs layout unavailable after Describe".to_string())?;
        ch.write_all(&build_jds_update_cmd(
            effective_slot,
            bands,
            global_gain_db,
            layout,
            flattened_section.as_ref(),
        ))?;
        let resp = read_jds_response(&ch, 3000)?;
        let raw_str = String::from_utf8_lossy(&resp);
        let trimmed = raw_str.trim_matches(|c: char| c == '\0' || c.is_whitespace());
        if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
            if v.get("Status").and_then(|s| s.as_bool()) == Some(false) {
                return Err("JDS Labs Element IV rejected Update command".to_string());
            }
        }
        if bands.iter().any(|b| b.enabled && b.gain.abs() > 0.01) || global_gain_db.abs() > 0.01 {
            lock_unpoison(&self.saved_peq).insert(
                Self::section_cache_key(path, effective_slot),
                (global_gain_db, bands.to_vec()),
            );
        }
        Ok(())
    }

    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        if !enabled {
            return self.set_peq_enabled(path, slot, false);
        }
        Ok(())
    }

    fn set_peq_enabled(&self, path: &str, _slot: u8, enabled: bool) -> Result<(), String> {
        let effective_slot = self.slot_for(path);
        if !enabled {
            let flat: Vec<PeqBand> = JDS_FILTER_12_ORDER
                .iter()
                .enumerate()
                .map(|(i, name)| {
                    let (filter_type, freq) = if name.starts_with("Lowshelf") {
                        (FilterType::LSQ, 80.0)
                    } else if name.starts_with("Highshelf") {
                        (FilterType::HSQ, 10_000.0)
                    } else {
                        (FilterType::PK, 1000.0)
                    };
                    PeqBand {
                        index: i as u8,
                        enabled: false,
                        filter_type,
                        freq,
                        gain: 0.0,
                        q: 0.707,
                    }
                })
                .collect();
            return self.apply_peq_ram(path, effective_slot, 0.0, &flat);
        }
        let cached = lock_unpoison(&self.saved_peq)
            .get(&Self::section_cache_key(path, effective_slot))
            .cloned();
        if let Some((saved_gain, saved_bands)) = cached {
            return self.apply_peq_ram(path, effective_slot, saved_gain, &saved_bands);
        }
        Ok(())
    }

    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        match key {
            "jds_output_slot" => {
                let slot = u8::from(value != 0);
                #[cfg(windows)]
                {
                    let ch = SerialChannel::open_path(path, JDS_BAUD)?;
                    ch.write_all(&build_jds_output_mode_cmd(slot))?;
                    let resp = read_jds_response(&ch, 3000)?;
                    let raw_str = String::from_utf8_lossy(&resp);
                    let trimmed = raw_str.trim_matches(|c: char| c == '\0' || c.is_whitespace());
                    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
                        if v.get("Status").and_then(Value::as_bool) == Some(false) {
                            return Err("JDS Labs Element IV rejected Output Mode update".to_string());
                        }
                    }
                }
                #[cfg(not(windows))]
                {
                    let _ = path;
                    return Err("JDS Labs serial requires Windows".to_string());
                }
                lock_unpoison(&self.active_slots).insert(path.to_ascii_lowercase(), slot);
                Ok(())
            }
            _ => Err(format!("Unsupported JDS Labs extra control: {key}")),
        }
    }
}

// ── 2. FiiO USB Audio DSP Serial Dongle (0x1A86:0x55D3) ───────────────────────

pub const FIIO_SERIAL_VID: u16 = 0x1A86;
pub const FIIO_SERIAL_PID: u16 = 0x55D3;
const FIIO_SERIAL_BAUD: u32 = 57_600;

const FIIO_SET_H1: u8 = 0xAA;
const FIIO_SET_H2: u8 = 0x0A;
const FIIO_GET_H1: u8 = 0xBB;
const FIIO_GET_H2: u8 = 0x0B;
const FIIO_END: u8 = 0xEE;

const CMD_FILTER_PARAMS: u8 = 0x15;
const CMD_PRESET_SWITCH: u8 = 0x16;
const CMD_GLOBAL_GAIN: u8 = 0x17;
const CMD_FILTER_COUNT: u8 = 0x18;
const CMD_SAVE_TO_DEVICE: u8 = 0x19;
const CMD_EQ_SWITCH: u8 = 0x1A;
const FIIO_SERIAL_DISABLED_SLOT: u8 = 11;
const FIIO_SERIAL_BYPASS_SLOT: u8 = 240;
const FIIO_SERIAL_DEFAULT_SLOT: u8 = 160;
const FIIO_SERIAL_Q_MAX: f32 = 10.0;

/// Strict dual-condition match for FiiO USB DSP serial dongle (§6.2):
/// Never claim a generic WCH `0x1A86` USB-UART adapter without `PID 0x55D3` + product hint.
pub fn is_fiio_usb_serial(hid: &HidDeviceInfo) -> bool {
    if hid.transport != TransportKind::Serial
        || hid.vid != FIIO_SERIAL_VID
        || hid.pid != FIIO_SERIAL_PID
    {
        return false;
    }
    let combined = format!(
        "{} {}",
        hid.manufacturer.as_deref().unwrap_or(""),
        hid.product.as_deref().unwrap_or("")
    )
    .to_ascii_uppercase();
    // Require an explicit FiiO-family brand; a generic WCH adapter that merely
    // advertises "AUDIO DSP" must not be claimed.
    combined.contains("FIIO")
        || combined.contains("JADE")
        || combined.contains("SNOWSKY")
}

pub fn build_fiio_serial_packet(h1: u8, h2: u8, cmd: u8, data: &[u8]) -> Vec<u8> {
    let mut pkt = Vec::with_capacity(8 + data.len());
    pkt.extend_from_slice(&[h1, h2, 0x00, 0x00, cmd, data.len() as u8]);
    pkt.extend_from_slice(data);
    pkt.extend_from_slice(&[0x00, FIIO_END]);
    pkt
}

pub fn parse_fiio_serial_gain(hi: u8, lo: u8) -> f32 {
    i16::from_be_bytes([hi, lo]) as f32 / 10.0
}

pub fn encode_fiio_serial_gain(gain_db: f32) -> [u8; 2] {
    ((gain_db.clamp(-12.0, 12.0) * 10.0).round() as i16).to_be_bytes()
}

pub fn build_fiio_serial_band_write(band_idx: u8, band: &PeqBand) -> Vec<u8> {
    let eff_gain = if band.enabled { band.gain } else { 0.0 };
    let [g_hi, g_lo] = encode_fiio_serial_gain(eff_gain);
    let freq = (band.freq.clamp(20.0, 20000.0).round() as u16).to_be_bytes();
    let q = ((band.q.clamp(0.1, FIIO_SERIAL_Q_MAX) * 100.0).round() as u16).to_be_bytes();
    let ft = match band.filter_type {
        FilterType::LSQ => 1u8,
        FilterType::HSQ => 2u8,
        _ => 0u8,
    };
    build_fiio_serial_packet(
        FIIO_SET_H1,
        FIIO_SET_H2,
        CMD_FILTER_PARAMS,
        &[band_idx, g_hi, g_lo, freq[0], freq[1], q[0], q[1], ft],
    )
}

pub fn parse_fiio_serial_band_response(band_idx: u8, resp: &[u8]) -> Option<PeqBand> {
    if resp.len() < 14 {
        return None;
    }
    let gain = parse_fiio_serial_gain(resp[7], resp[8]);
    let freq = u16::from_be_bytes([resp[9], resp[10]]) as f32;
    let q = (u16::from_be_bytes([resp[11], resp[12]]) as f32 / 100.0).clamp(0.1, FIIO_SERIAL_Q_MAX);
    let filter_type = match resp[13] {
        1 => FilterType::LSQ,
        2 => FilterType::HSQ,
        _ => FilterType::PK,
    };
    Some(PeqBand {
        index: band_idx,
        enabled: true,
        filter_type,
        freq: freq.clamp(20.0, 20000.0),
        gain: gain.clamp(-12.0, 12.0),
        q,
    })
}

fn extract_fiio_serial_frame_consumed(
    buf: &[u8],
    expected_cmd: u8,
) -> Option<(usize, Vec<u8>)> {
    let mut i = 0usize;
    while i + 8 <= buf.len() {
        let valid_hdr = (buf[i] == FIIO_GET_H1 && buf[i + 1] == FIIO_GET_H2)
            || (buf[i] == FIIO_SET_H1 && buf[i + 1] == FIIO_SET_H2);
        if !valid_hdr {
            i += 1;
            continue;
        }
        let len = buf[i + 5] as usize;
        let expected = 6 + len + 2;
        if i + expected > buf.len() {
            // A partial candidate header may precede a complete later frame;
            // keep scanning instead of giving up on the whole buffer.
            i += 1;
            continue;
        }
        if buf[i + expected - 1] == FIIO_END && buf[i + 4] == expected_cmd {
            return Some((i + expected, buf[i..i + expected].to_vec()));
        }
        i += 1;
    }
    None
}

fn fiio_serial_exchange(ch: &SerialChannel, tx: &[u8]) -> Result<Vec<u8>, String> {
    let expected_cmd = tx.get(4).copied().unwrap_or(0);
    ch.write_all(tx)?;
    ch.read_until_extract(1500, |buf| {
        extract_fiio_serial_frame_consumed(buf, expected_cmd)
    })
    .map_err(|error| {
        format!("FiiO serial: malformed response for cmd 0x{expected_cmd:02X}: {error}")
    })
}

pub struct FiioSerialDriver;

impl Default for FiioSerialDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl FiioSerialDriver {
    pub fn new() -> Self {
        Self
    }
}

impl DacDriver for FiioSerialDriver {
    fn id(&self) -> &'static str {
        "fiio_serial"
    }

    fn display_name(&self) -> &'static str {
        "FiiO Audio DSP (USB Serial)"
    }

    fn transport(&self) -> TransportKind {
        TransportKind::Serial
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if !is_fiio_usb_serial(hid) {
            return None;
        }
        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some("USB Serial 57600 · 10B PEQ".to_string()),
            peq_bands: 10,
            peq_gain_min: -12.0,
            peq_gain_max: 12.0,
            peq_q_max: Some(FIIO_SERIAL_Q_MAX),
            shelf_q_is_slope: false,
            filter_types: vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ],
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
            peq_slots: (160u8..=169)
                .map(|slot| crate::model::ExtraControlOption {
                    value: i32::from(slot),
                    label: format!("USER {}", slot - 159),
                })
                .collect(),
            extra_controls: Vec::new(),
            is_software_eq: false,
            write_only: false,
            instant_commit: false,
        })
    }

    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let ch = SerialChannel::open_path(path, FIIO_SERIAL_BAUD)?;

        let preset_resp = fiio_serial_exchange(
            &ch,
            &build_fiio_serial_packet(FIIO_GET_H1, FIIO_GET_H2, CMD_PRESET_SWITCH, &[]),
        )?;
        let raw_slot = preset_resp
            .get(6)
            .copied()
            .unwrap_or(FIIO_SERIAL_DEFAULT_SLOT);
        let peq_enabled =
            raw_slot != FIIO_SERIAL_DISABLED_SLOT && raw_slot != FIIO_SERIAL_BYPASS_SLOT;

        let count_resp = fiio_serial_exchange(
            &ch,
            &build_fiio_serial_packet(FIIO_GET_H1, FIIO_GET_H2, CMD_FILTER_COUNT, &[]),
        )?;
        let count = count_resp.get(6).copied().unwrap_or(10).clamp(1, 10) as usize;

        let gain_resp = fiio_serial_exchange(
            &ch,
            &build_fiio_serial_packet(FIIO_GET_H1, FIIO_GET_H2, CMD_GLOBAL_GAIN, &[]),
        )?;
        let global_gain_db = if gain_resp.len() >= 8 {
            parse_fiio_serial_gain(gain_resp[6], gain_resp[7])
        } else {
            0.0
        };

        let mut bands = Vec::with_capacity(count);
        for i in 0..count {
            let b_resp = fiio_serial_exchange(
                &ch,
                &build_fiio_serial_packet(FIIO_GET_H1, FIIO_GET_H2, CMD_FILTER_PARAMS, &[i as u8]),
            )?;
            let band = parse_fiio_serial_band_response(i as u8, &b_resp).unwrap_or(PeqBand {
                index: i as u8,
                enabled: true,
                filter_type: FilterType::PK,
                freq: default_band_freq(i, count),
                gain: 0.0,
                q: 1.0,
            });
            bands.push(band);
        }

        Ok(HardwareState {
            firmware_version: None,
            peq_slot: if raw_slot == FIIO_SERIAL_DISABLED_SLOT
                || raw_slot == FIIO_SERIAL_BYPASS_SLOT
            {
                FIIO_SERIAL_DEFAULT_SLOT
            } else {
                raw_slot
            },
            peq_enabled,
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
        })
    }

    fn apply_peq_ram(
        &self,
        path: &str,
        _slot: u8,
        global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        let ch = SerialChannel::open_path(path, FIIO_SERIAL_BAUD)?;
        let [g_hi, g_lo] = encode_fiio_serial_gain(global_gain_db);
        let _ = fiio_serial_exchange(
            &ch,
            &build_fiio_serial_packet(FIIO_SET_H1, FIIO_SET_H2, CMD_GLOBAL_GAIN, &[g_hi, g_lo]),
        )?;
        for (i, band) in bands.iter().take(10).enumerate() {
            let pkt = build_fiio_serial_band_write(i as u8, band);
            let _ = fiio_serial_exchange(&ch, &pkt)?;
        }
        Ok(())
    }

    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        let raw_slot = if slot == 0 {
            FIIO_SERIAL_DEFAULT_SLOT
        } else {
            slot
        };
        let ch = SerialChannel::open_path(path, FIIO_SERIAL_BAUD)?;
        let _ = fiio_serial_exchange(
            &ch,
            &build_fiio_serial_packet(FIIO_SET_H1, FIIO_SET_H2, CMD_SAVE_TO_DEVICE, &[raw_slot]),
        )?;
        let _ = fiio_serial_exchange(
            &ch,
            &build_fiio_serial_packet(
                FIIO_SET_H1,
                FIIO_SET_H2,
                CMD_EQ_SWITCH,
                &[u8::from(enabled)],
            ),
        )?;
        Ok(())
    }

    fn set_peq_enabled(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        let raw_slot = if slot == 0 {
            FIIO_SERIAL_DEFAULT_SLOT
        } else {
            slot
        };
        let ch = SerialChannel::open_path(path, FIIO_SERIAL_BAUD)?;
        let _ = fiio_serial_exchange(
            &ch,
            &build_fiio_serial_packet(
                FIIO_SET_H1,
                FIIO_SET_H2,
                CMD_EQ_SWITCH,
                &[u8::from(enabled)],
            ),
        )?;
        if enabled {
            let _ = fiio_serial_exchange(
                &ch,
                &build_fiio_serial_packet(FIIO_SET_H1, FIIO_SET_H2, CMD_PRESET_SWITCH, &[raw_slot]),
            )?;
        }
        Ok(())
    }

    fn select_peq_slot(&self, path: &str, slot: u8) -> Result<(), String> {
        let target = if (160u8..=169).contains(&slot) {
            slot
        } else {
            return Err(format!("Unsupported FiiO USB serial slot {slot}"));
        };
        let ch = SerialChannel::open_path(path, FIIO_SERIAL_BAUD)?;
        let _ = fiio_serial_exchange(
            &ch,
            &build_fiio_serial_packet(FIIO_SET_H1, FIIO_SET_H2, CMD_PRESET_SWITCH, &[target]),
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_serial(vid: u16, pid: u16, mfg: &str, prod: &str) -> HidDeviceInfo {
        HidDeviceInfo {
            path: "serial://COM7".to_string(),
            transport: TransportKind::Serial,
            vid,
            pid,
            version: 0,
            manufacturer: Some(mfg.to_string()),
            product: Some(prod.to_string()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0,
            usage: 0,
            input_report_len: 0,
            output_report_len: 0,
            feature_report_len: 0,
            input_report_ids: Vec::new(),
            output_report_ids: Vec::new(),
        }
    }

    #[test]
    fn jds_describe_and_update_json_roundtrip() {
        assert_eq!(JDS_BAUD, 19_200);
        let sample = r#"{
            "Configuration": {
                "DSP": {
                    "Headphone": {
                        "Preamp": { "Gain": { "Current": -3.5 } },
                        "Lowshelf 1": { "Frequency": { "Current": 105 }, "Gain": { "Current": 4.2 }, "Q": { "Current": 0.71 }, "Type": { "Current": "LOWSHELF" } },
                        "Lowshelf 2": { "Frequency": { "Current": 160 }, "Gain": { "Current": 1.5 }, "Q": { "Current": 0.71 }, "Type": { "Current": "LOWSHELF" } },
                        "Peaking 1": { "Frequency": { "Current": 250 }, "Gain": { "Current": -2.0 }, "Q": { "Current": 1.4 }, "Type": { "Current": "PEAKING" } },
                        "Highshelf 1": { "Frequency": { "Current": 8000 }, "Gain": { "Current": 1.5 }, "Q": { "Current": 0.707 }, "Type": { "Current": "HIGHSHELF" } },
                        "Highshelf 2": { "Frequency": { "Current": 12000 }, "Gain": { "Current": 0.5 }, "Q": { "Current": 0.707 }, "Type": { "Current": "HIGHSHELF" } }
                    }
                }
            }
        }"#;
        let state = parse_jds_describe_state(sample, 0).unwrap();
        let preamp = state.preamp_db;
        let bands = state.bands;
        assert!((preamp - (-3.5)).abs() < 0.01);
        assert_eq!(bands.len(), 12);
        assert_eq!(bands[0].filter_type, FilterType::LSQ);
        assert!((bands[0].gain - 4.2).abs() < 0.01);
        assert_eq!(bands[1].filter_type, FilterType::LSQ);
        assert!((bands[1].freq - 160.0).abs() < 0.1);
        assert_eq!(bands[2].filter_type, FilterType::PK);
        assert!((bands[2].freq - 250.0).abs() < 0.1);
        assert_eq!(bands[10].filter_type, FilterType::HSQ);
        assert!((bands[10].freq - 8000.0).abs() < 0.1);
        assert_eq!(bands[11].filter_type, FilterType::HSQ);
        assert!((bands[11].freq - 12000.0).abs() < 0.1);

        let tx = build_jds_update_cmd(
            0,
            &bands,
            preamp,
            JdsFilterLayout::TwelveBand,
            Some(&state.flattened_section),
        );
        assert_eq!(*tx.last().unwrap(), 0);
        let parsed: Value = serde_json::from_slice(&tx[..tx.len() - 1]).unwrap();
        assert_eq!(parsed["Action"], "Update");
        assert_eq!(parsed["Format Output"], true);
        assert_eq!(
            parsed["Configuration"]["DSP"]["Headphone"]["Lowshelf 1"]["Type"],
            "LOWSHELF"
        );
        assert_eq!(
            parsed["Configuration"]["DSP"]["Headphone"]["Peaking 1"]["Frequency"],
            250
        );
        assert_eq!(
            parsed["Configuration"]["DSP"]["Headphone"]["Preamp"]["Mode"],
            "MANUAL"
        );

        let jds_caps = JdsLabsElementDriver::new()
            .probe(&mock_serial(
                JDS_VID,
                JDS_ELEMENT_IV_PID,
                "JDS Labs",
                "Element IV",
            ))
            .expect("Element IV capabilities");
        assert_eq!(jds_caps.peq_gain_min, -30.0);
        assert_eq!(jds_caps.peq_gain_max, 30.0);
        assert_eq!(jds_caps.peq_q_max, Some(50.0));
        assert_eq!(jds_caps.global_gain_range_db, Some((-30.0, 3.0)));
    }

    #[test]
    fn jds_update_preserves_flattened_non_peq_dsp_fields() {
        let sample = r#"{
            "Configuration": {
                "DSP": {
                    "Headphone": {
                        "Preamp": {
                            "Mode": { "Elements": ["AUTO", "MANUAL"], "Current": "AUTO" },
                            "Gain": { "Min": -30, "Max": 3, "Current": -1.5 }
                        },
                        "Crossfeed": {
                            "Enabled": { "Elements": ["OFF", "ON"], "Current": true }
                        },
                        "Loudness": {
                            "Threshold": { "Min": -40, "Max": 0, "Current": -18 }
                        },
                        "Peaking 1": {
                            "Frequency": { "Min": 20, "Max": 20000, "Current": 1000 },
                            "Gain": { "Min": -30, "Max": 30, "Current": 2 },
                            "Q": { "Min": 0.1, "Max": 50, "Current": 1 },
                            "Type": { "Elements": ["PEAKING"], "Current": "PEAKING" }
                        }
                    }
                }
            }
        }"#;
        let state = parse_jds_describe_state(sample, 0).unwrap();

        assert_eq!(state.flattened_section["Crossfeed"]["Enabled"], true);
        assert_eq!(state.flattened_section["Loudness"]["Threshold"], -18);
        assert_eq!(state.flattened_section["Preamp"]["Gain"], -1.5);

        let tx = build_jds_update_cmd(
            0,
            &state.bands,
            state.preamp_db,
            state.layout,
            Some(&state.flattened_section),
        );
        let parsed: Value = serde_json::from_slice(&tx[..tx.len() - 1]).unwrap();
        let headphone = &parsed["Configuration"]["DSP"]["Headphone"];

        assert_eq!(headphone["Crossfeed"]["Enabled"], true);
        assert_eq!(headphone["Loudness"]["Threshold"], -18);
        assert_eq!(headphone["Preamp"]["Gain"], -1.5);
        assert_eq!(headphone["Preamp"]["Mode"], "MANUAL");
        assert_eq!(headphone["Peaking 1"]["Frequency"], 1000);
        assert!(headphone["Peaking 1"].get("Current").is_none());
    }

    #[test]
    fn jds_output_mode_selects_and_updates_the_official_dsp_section() {
        let sample = r#"{
            "Configuration": {
                "General": {
                    "Output Mode": { "Elements": ["Headphone", "RCA"], "Current": "RCA" },
                    "Input Mode": { "Elements": ["USB", "SPDIF"], "Current": "SPDIF" }
                },
                "DSP": {
                    "Headphone": {
                        "Lowshelf 1": { "Frequency": { "Current": 100 }, "Gain": { "Current": 1 }, "Q": { "Current": 0.7 } }
                    },
                    "RCA": {
                        "Lowshelf 1": { "Frequency": { "Current": 700 }, "Gain": { "Current": 2 }, "Q": { "Current": 0.8 } }
                    }
                }
            }
        }"#;
        let state = parse_jds_describe_state(sample, 0).unwrap();

        assert_eq!(state.output_slot, Some(1));
        assert_eq!(state.bands[0].freq, 700.0);

        let tx = build_jds_output_mode_cmd(1);
        assert_eq!(*tx.last().unwrap(), 0);
        let parsed: Value = serde_json::from_slice(&tx[..tx.len() - 1]).unwrap();
        assert_eq!(
            parsed["Configuration"]["General"]["Output Mode"],
            "RCA"
        );
        assert!(parsed["Configuration"].get("DSP").is_none());
        assert_eq!(
            parsed["Action"], "Update",
            "Output Mode must use the official partial General update"
        );
        assert_eq!(*build_jds_output_mode_cmd(0).last().unwrap(), 0);
    }

    #[test]
    fn jds_legacy_ten_band_describe_roundtrips_with_legacy_keys() {
        let sample = r#"{
            "Configuration": {
                "DSP": {
                    "Headphone": {
                        "Preamp": { "Gain": { "Current": -2.0 } },
                        "Lowshelf": { "Frequency": { "Current": 90 }, "Gain": { "Current": 3.0 }, "Q": { "Current": 0.8 } },
                        "Peaking 1": { "Frequency": { "Current": 250 }, "Gain": { "Current": -2.0 }, "Q": { "Current": 1.4 } },
                        "Peaking 8": { "Frequency": { "Current": 9000 }, "Gain": { "Current": 1.5 }, "Q": { "Current": 4.0 } },
                        "Highshelf": { "Frequency": { "Current": 11000 }, "Gain": { "Current": -1.0 }, "Q": { "Current": 0.7 } }
                    }
                }
            }
        }"#;
        let state = parse_jds_describe_state(sample, 0).unwrap();

        assert_eq!(state.layout, JdsFilterLayout::TenBandLegacy);
        assert_eq!(state.bands.len(), 10);
        assert_eq!(state.bands[0].freq, 90.0);
        assert_eq!(state.bands[1].freq, 250.0);
        assert_eq!(state.bands[8].freq, 9000.0);
        assert_eq!(state.bands[9].freq, 11000.0);

        let tx = build_jds_update_cmd(
            0,
            &state.bands,
            state.preamp_db,
            state.layout,
            Some(&state.flattened_section),
        );
        let parsed: Value = serde_json::from_slice(&tx[..tx.len() - 1]).unwrap();
        let headphone = &parsed["Configuration"]["DSP"]["Headphone"];
        assert!(headphone.get("Lowshelf").is_some());
        assert!(headphone.get("Highshelf").is_some());
        assert!(headphone.get("Lowshelf 1").is_none());
        assert!(headphone.get("Highshelf 2").is_none());
        assert_eq!(headphone["Lowshelf"]["Frequency"], 90);
        assert_eq!(headphone["Peaking 1"]["Frequency"], 250);
        assert_eq!(headphone["Peaking 8"]["Frequency"], 9000);
        assert_eq!(headphone["Highshelf"]["Frequency"], 11000);
        // Official JDS Core strips `"Type"` from 10-band legacy Update frames
        assert!(headphone["Lowshelf"].get("Type").is_none());
        assert!(headphone["Peaking 8"].get("Type").is_none());
        assert!(headphone["Highshelf"].get("Type").is_none());
        assert_eq!(headphone["Preamp"]["Gain"], -2.0);
        assert_eq!(headphone["Preamp"]["Mode"], "MANUAL");
    }

    #[test]
    fn jds_legacy_update_selects_canonical_ten_bands_from_twelve_band_ui() {
        let mut bands = Vec::new();
        for i in 0..12u8 {
            bands.push(PeqBand {
                index: i,
                enabled: true,
                filter_type: FilterType::PK,
                freq: 100.0 * f32::from(i + 1),
                gain: 1.0,
                q: 1.0,
            });
        }
        let tx = build_jds_update_cmd(
            0,
            &bands,
            0.0,
            JdsFilterLayout::TenBandLegacy,
            None,
        );
        let parsed: Value = serde_json::from_slice(&tx[..tx.len() - 1]).unwrap();
        let headphone = &parsed["Configuration"]["DSP"]["Headphone"];

        assert_eq!(headphone["Lowshelf"]["Frequency"], 100);
        assert_eq!(headphone["Peaking 1"]["Frequency"], 300);
        assert_eq!(headphone["Peaking 8"]["Frequency"], 1000);
        assert_eq!(headphone["Highshelf"]["Frequency"], 1100);
        assert_eq!(
            headphone.as_object().unwrap().len(),
            11,
            "legacy DSP payload must contain Preamp plus ten filters"
        );
    }

    #[test]
    fn jds_official_core_preserves_slot_types_and_clamps_ranges() {
        let mut bands = Vec::new();
        for i in 0..12u8 {
            bands.push(PeqBand {
                index: i,
                enabled: true,
                filter_type: match i % 3 {
                    0 => FilterType::HSQ,
                    1 => FilterType::LSQ,
                    _ => FilterType::PK,
                },
                freq: 1000.0,
                gain: 40.0,
                q: 60.0,
            });
        }
        let aligned = align_jds_12_filters(&bands);
        assert_eq!(aligned.len(), 12);
        for (i, (name, band)) in aligned.iter().enumerate() {
            assert_eq!(name, JDS_FILTER_12_ORDER[i]);
            assert_eq!(band.index, i as u8);
            assert_eq!(band.filter_type, bands[i].filter_type);
            assert_eq!(band.gain, 30.0);
            let q_max = if matches!(i, 1 | 10 | 11) { 3.0 } else { 50.0 };
            assert_eq!(band.q, q_max);
        }
        let tx = build_jds_update_cmd(0, &bands, 12.0, JdsFilterLayout::TwelveBand, None);
        let parsed: Value = serde_json::from_slice(&tx[..tx.len() - 1]).unwrap();
        assert_eq!(parsed["Format Output"], true);
        assert_eq!(
            parsed["Configuration"]["DSP"]["Headphone"]["Preamp"]["Gain"],
            3.0
        );
        assert_eq!(
            parsed["Configuration"]["DSP"]["Headphone"]["Lowshelf 1"]["Type"],
            "HIGHSHELF"
        );
        assert_eq!(
            parsed["Configuration"]["DSP"]["Headphone"]["Peaking 1"]["Type"],
            "PEAKING"
        );
        assert_eq!(
            parsed["Configuration"]["DSP"]["Headphone"]["Peaking 1"]["Q"],
            50.0
        );
    }

    #[test]
    fn fiio_serial_rejects_generic_ch340_and_encodes_bands_cleanly() {
        let generic_wch = mock_serial(0x1A86, 0x55D3, "wch.cn", "USB-ENHANCED-SERIAL CH343");
        assert!(!is_fiio_usb_serial(&generic_wch));

        let generic_ch340 = mock_serial(0x1A86, 0x7523, "FiiO", "FiiO Audio DSP");
        assert!(!is_fiio_usb_serial(&generic_ch340));

        let real_fiio = mock_serial(0x1A86, 0x55D3, "FiiO", "FiiO Audio DSP");
        assert!(is_fiio_usb_serial(&real_fiio));

        let band = PeqBand {
            index: 3,
            enabled: true,
            filter_type: FilterType::LSQ,
            freq: 1250.0,
            gain: -4.5,
            q: 2.35,
        };
        let pkt = build_fiio_serial_band_write(3, &band);
        assert_eq!(pkt[0], FIIO_SET_H1);
        assert_eq!(pkt[1], FIIO_SET_H2);
        assert_eq!(pkt[4], CMD_FILTER_PARAMS);
        assert_eq!(pkt[5], 8);
        assert_eq!(*pkt.last().unwrap(), FIIO_END);

        let mut echo = pkt.clone();
        echo[0] = FIIO_GET_H1;
        echo[1] = FIIO_GET_H2;
        let decoded = parse_fiio_serial_band_response(3, &echo).unwrap();
        assert!((decoded.freq - 1250.0).abs() < 0.5);
        assert!((decoded.gain - (-4.5)).abs() < 0.05);
        assert!((decoded.q - 2.35).abs() < 0.01);
        assert_eq!(decoded.filter_type, FilterType::LSQ);

        let high_q = PeqBand {
            q: 20.0,
            ..band.clone()
        };
        let clamped = build_fiio_serial_band_write(3, &high_q);
        assert_eq!(u16::from_be_bytes([clamped[11], clamped[12]]), 1000);
        let caps = FiioSerialDriver::new()
            .probe(&real_fiio)
            .expect("FiiO serial capabilities");
        assert_eq!(caps.peq_q_max, Some(10.0));
    }
}
