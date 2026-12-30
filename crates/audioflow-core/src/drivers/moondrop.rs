use std::collections::HashMap;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use crate::drivers::{compute_biquad_q30, encode_biquad_q30_le, DacDriver, HidDeviceInfo};
use crate::model::{
    default_band_freq, default_peq_band, DacFilter, DacWorkMode, DriverCapabilities,
    ExtraControlSpec, FilterType, GainMode, HardwareState, PeqBand, DEFAULT_BAND_FREQS,
};
use crate::state::lock_unpoison;

// Sub-protocol A: Moondrop HID 0x4B (VID 0x35D8 + legacy product-name matches)
// Covers biquad models (FreeDSP Pro/Mini, DAWN PRO2, MOONRIVER 3, Rays/AG Rays, Marigold,
// Echo A, DHA15, E.S. combo, POSITION, ddHiFi BLUE ROSE, Deco Audio System, INN Deco75-DH Audio)
// and plaintext models (MM3A 8B, Gaming Maestro 10B, GM01 Pro 10B, Echo-BP 32B).
const MOONDROP_VID: u16 = 0x35D8;
const MD_REPORT_ID: u8 = 0x4B;
const MD_WRITE: u8 = 0x01;
const MD_READ: u8 = 0x80;
const MD_CMD_SAVE_FLASH: u8 = 0x01;
const MD_CMD_DAC_OFFSET: u8 = 0x03;
const MD_CMD_OFFSET_SAVE: u8 = 0x04;
const MD_CMD_UPDATE_EQ: u8 = 0x09;
const MD_CMD_APPLY_BAND: u8 = 0x0A;
const MD_CMD_VERSION: u8 = 0x0C;
const MD_CMD_DAC_FILTER: u8 = 0x11;
const MD_CMD_BALANCE: u8 = 0x16;
const MD_CMD_LED_SWITCH: u8 = 0x18;
const MD_CMD_GAIN: u8 = 0x19;
const MD_CMD_DAC_MODE: u8 = 0x1D;
const MD_CMD_PRE_GAIN: u8 = 0x23;
const MD_CMD_EQ_COMMIT: u8 = 0x60;

// Sub-protocol B: Conexant Freeman DSP HID 0x01 (Moondrop FreeDSP, Moondrop ECHO-B)
const CX_REPORT_ID: u8 = 0x01;
const CX_MAGIC: u32 = 0x00B3_07B0;
const CX_PKT_SAVE: u32 = 220;
const CX_PKT_MODE: u32 = 90;
const CX_SAMPLE_RATES: &[(u32, f64)] = &[
    (0x04, 44_100.0),
    (0x05, 48_000.0),
    (0x06, 96_000.0),
    (0x07, 192_000.0),
];
const CX_FIXED_FREQS: [f32; 9] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MoondropVariant {
    Hid4b {
        gain_min: i8,
        gain_max: i8,
        peq_index: u8,
        supports_shelves: bool,
        device_handles_pregain: bool,
    },
    /// Plaintext 0x4B (`Im` / `Mm` classes from hub.moondroplab.tech):
    /// MM3A (8B), Gaming Maestro (10B), GM01 Pro (10B), Echo-BP (32B, offset=20, commit=0x60).
    Plain4b {
        bands: u8,
        peq_index: u8,
        payload_offset: u8,
        commit_cmd: Option<u8>,
        pre_gain_min: i8,
        pre_gain_max: i8,
        save_offset_on_flash: bool,
    },
    Conexant,
}

fn match_moondrop_variant(product: Option<&str>, hid: &HidDeviceInfo) -> Option<MoondropVariant> {
    // Reuse the catalog normalizer directly so driver routing and `device-db`
    // rules cannot drift on punctuation/hyphen variants ("Echo BP" == "ECHO-BP").
    let norm = crate::device_db::normalize_match_text(product.unwrap_or(""));

    // Conexant Freeman DSP models (exact product names from devicePEQ usbDeviceConfig.js)
    if norm == "freedsp" || norm == "echo b" {
        if hid.output_report_ids.contains(&CX_REPORT_ID) || hid.output_report_len >= 61 {
            return Some(MoondropVariant::Conexant);
        }
        return None;
    }

    // Moondrop HID 0x4B models (distinct from WalkPlay SchemeNo15 DAWN PRO 2 which has a space before '2',
    // and distinct from Old Fashioned 0x35D8:0x0122 which uses KT Micro sd protocol in ktmicro.rs)
    let is_4b = hid.input_report_ids.contains(&MD_REPORT_ID)
        && hid.output_report_ids.contains(&MD_REPORT_ID);
    if !is_4b {
        return None;
    }

    // Exact VID 0x35D8 PID table verified from hub.moondroplab.tech (`Iv` + `Sv = 13784`)
    if hid.vid == MOONDROP_VID {
        match hid.pid {
            0x0122 => return None, // Old Fashioned -> KtMicroDriver
            0x011B => {
                // Rays (`supportPreGain: false`)
                return Some(MoondropVariant::Hid4b {
                    gain_min: -12,
                    gain_max: 12,
                    peq_index: 7,
                    supports_shelves: false,
                    device_handles_pregain: true,
                });
            }
            0x011E => {
                // AG Rays (`supportPreGain: true`, shelves disabled)
                return Some(MoondropVariant::Hid4b {
                    gain_min: -12,
                    gain_max: 12,
                    peq_index: 7,
                    supports_shelves: false,
                    device_handles_pregain: false,
                });
            }
            0x011C => {
                return Some(MoondropVariant::Hid4b {
                    gain_min: -6,
                    gain_max: 6,
                    peq_index: 7,
                    supports_shelves: false,
                    device_handles_pregain: false,
                });
            }
            0x98D3 | 0x43DA => {
                return Some(MoondropVariant::Hid4b {
                    gain_min: -12,
                    gain_max: 12,
                    peq_index: 7,
                    supports_shelves: true,
                    device_handles_pregain: true,
                });
            }
            0x011D | 0x0120 | 0x012A | 0x012B | 0x98D4 => {
                return Some(MoondropVariant::Hid4b {
                    gain_min: -12,
                    gain_max: 12,
                    peq_index: 7,
                    supports_shelves: true,
                    device_handles_pregain: false,
                });
            }
            0x98D5 => {
                // E.S. combo
                return Some(MoondropVariant::Hid4b {
                    gain_min: -12,
                    gain_max: 12,
                    peq_index: 4,
                    supports_shelves: false,
                    device_handles_pregain: false,
                });
            }
            0x0123 => {
                // POSITION
                return Some(MoondropVariant::Hid4b {
                    gain_min: -12,
                    gain_max: 12,
                    peq_index: 7,
                    supports_shelves: false,
                    device_handles_pregain: false,
                });
            }
            0x0131 => {
                // ddHiFi BLUE ROSE
                return Some(MoondropVariant::Hid4b {
                    gain_min: -15,
                    gain_max: 12,
                    peq_index: 0,
                    supports_shelves: true,
                    device_handles_pregain: false,
                });
            }
            0x012E => {
                // MM3A (Im class: 8B plaintext)
                return Some(MoondropVariant::Plain4b {
                    bands: 8,
                    peq_index: 63,
                    payload_offset: 0,
                    commit_cmd: None,
                    pre_gain_min: -12,
                    pre_gain_max: 12,
                    save_offset_on_flash: false,
                });
            }
            0x012D | 0x0133 => {
                // Gaming Maestro (0x012D) / GM01 Pro (0x0133) (Mm class: 10B plaintext)
                return Some(MoondropVariant::Plain4b {
                    bands: 10,
                    peq_index: 99,
                    payload_offset: 0,
                    commit_cmd: None,
                    pre_gain_min: -12,
                    pre_gain_max: 12,
                    save_offset_on_flash: true,
                });
            }
            0x0F05 => {
                // Echo-BP (uo extends Mm: 32B plaintext, payload_offset=20, commit=0x60, preGain -80..0)
                return Some(MoondropVariant::Plain4b {
                    bands: 32,
                    peq_index: 0,
                    payload_offset: 20,
                    commit_cmd: Some(MD_CMD_EQ_COMMIT),
                    pre_gain_min: -80,
                    pre_gain_max: 0,
                    save_offset_on_flash: true,
                });
            }
            _ => {}
        }
    }

    if norm.contains("freedsp pro") || norm.contains("moonriver 3") {
        Some(MoondropVariant::Hid4b {
            gain_min: -12,
            gain_max: 12,
            peq_index: 7,
            supports_shelves: true,
            device_handles_pregain: true,
        })
    } else if norm == "rays" {
        Some(MoondropVariant::Hid4b {
            gain_min: -12,
            gain_max: 12,
            peq_index: 7,
            supports_shelves: false,
            device_handles_pregain: true,
        })
    } else if norm == "ag rays" {
        Some(MoondropVariant::Hid4b {
            gain_min: -12,
            gain_max: 12,
            peq_index: 7,
            supports_shelves: false,
            device_handles_pregain: false,
        })
    } else if norm.contains("marigold") {
        Some(MoondropVariant::Hid4b {
            gain_min: -6,
            gain_max: 6,
            peq_index: 7,
            supports_shelves: false,
            device_handles_pregain: false,
        })
    } else if norm == "echo a" || norm == "position" {
        Some(MoondropVariant::Hid4b {
            gain_min: -12,
            gain_max: 12,
            peq_index: 7,
            supports_shelves: false,
            device_handles_pregain: false,
        })
    } else if norm == "e s combo" {
        Some(MoondropVariant::Hid4b {
            gain_min: -12,
            gain_max: 12,
            peq_index: 4,
            supports_shelves: false,
            device_handles_pregain: false,
        })
    } else if norm.contains("blue rose") {
        Some(MoondropVariant::Hid4b {
            gain_min: -15,
            gain_max: 12,
            peq_index: 0,
            supports_shelves: true,
            device_handles_pregain: false,
        })
    } else if norm == "mm3a" {
        Some(MoondropVariant::Plain4b {
            bands: 8,
            peq_index: 63,
            payload_offset: 0,
            commit_cmd: None,
            pre_gain_min: -12,
            pre_gain_max: 12,
            save_offset_on_flash: false,
        })
    } else if norm == "gaming maestro" || norm == "gm01 pro" {
        Some(MoondropVariant::Plain4b {
            bands: 10,
            peq_index: 99,
            payload_offset: 0,
            commit_cmd: None,
            pre_gain_min: -12,
            pre_gain_max: 12,
            save_offset_on_flash: true,
        })
    } else if norm == "echo bp" {
        Some(MoondropVariant::Plain4b {
            bands: 32,
            peq_index: 0,
            payload_offset: 20,
            commit_cmd: Some(MD_CMD_EQ_COMMIT),
            pre_gain_min: -80,
            pre_gain_max: 0,
            save_offset_on_flash: true,
        })
    } else if norm.contains("freedsp mini")
        || norm == "dawn pro2"
        || norm == "dha15"
        || norm == "deco audio system"
        || norm == "inn deco75 dh audio"
        || norm == "ddhifi dsp iem memory"
    {
        Some(MoondropVariant::Hid4b {
            gain_min: -12,
            gain_max: 12,
            peq_index: 7,
            supports_shelves: true,
            device_handles_pregain: false,
        })
    } else {
        None
    }
}

fn plain4b_preamp_query() -> [u8; 3] {
    [MD_READ, MD_CMD_PRE_GAIN, 0]
}

fn collect_moondrop_bands<F, P>(
    indices: impl Iterator<Item = u8>,
    mut fallback: impl FnMut(u8) -> f32,
    mut query: F,
    mut parse: P,
) -> Result<Vec<PeqBand>, String>
where
    F: FnMut(u8) -> Result<[u8; 64], String>,
    P: FnMut(u8, &[u8; 64], f32) -> PeqBand,
{
    let mut bands = Vec::new();
    for i in indices {
        let fb = fallback(i);
        let rx = query(i).map_err(|error| {
            format!("Moondrop PEQ readback was incomplete at band {i}: {error}")
        })?;
        bands.push(parse(i, &rx, fb));
    }
    Ok(bands)
}

pub struct MoondropDriver {
    variants: Mutex<HashMap<String, MoondropVariant>>,
}

impl MoondropDriver {
    pub fn new() -> Self {
        Self {
            variants: Mutex::new(HashMap::new()),
        }
    }

    fn variant_for(&self, path: &str) -> MoondropVariant {
        lock_unpoison(&self.variants)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or(MoondropVariant::Hid4b {
                gain_min: -12,
                gain_max: 12,
                peq_index: 7,
                supports_shelves: true,
                device_handles_pregain: false,
            })
    }

    #[cfg(windows)]
    fn query_4b(
        ch: &crate::drivers::win_hid::HidChannel,
        payload: &[u8],
        expect_cmd: u8,
        timeout_ms: u64,
    ) -> Result<[u8; 64], String> {
        ch.send_output_payload(MD_REPORT_ID, payload, 600)?;

        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .max(1) as u32;
            let Some((rx, got)) = ch.read_input_until_fixed64(rem)? else {
                continue;
            };
            if got > 3 && rx[0] == MD_REPORT_ID && rx[1] == MD_READ && rx[2] == expect_cmd {
                return Ok(rx);
            }
        }
        Err(format!(
            "Timeout waiting for Moondrop CMD 0x{expect_cmd:02X}"
        ))
    }
}

impl DacDriver for MoondropDriver {
    fn id(&self) -> &'static str {
        "moondrop"
    }

    fn display_name(&self) -> &'static str {
        "Moondrop"
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if crate::drivers::is_standard_input_hid(hid) {
            return None;
        }
        let variant = match_moondrop_variant(hid.product.as_deref(), hid)?;
        lock_unpoison(&self.variants).insert(hid.path.to_ascii_lowercase(), variant);

        match variant {
            MoondropVariant::Hid4b {
                gain_min,
                gain_max,
                supports_shelves,
                device_handles_pregain,
                ..
            } => Some(DriverCapabilities {
                driver_id: self.id().to_string(),
                driver_name: self.display_name().to_string(),
                scheme_label: Some("Moondrop HID".to_string()),
                peq_bands: 8,
                peq_gain_min: gain_min as f32,
                peq_gain_max: gain_max as f32,
                peq_q_max: None,
                shelf_q_is_slope: false,
                peq_uses_soft_eq: false,
                filter_types: if supports_shelves {
                    vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ]
                } else {
                    vec![FilterType::PK]
                },
                supports_ram_preview: true,
                has_peq_toggle: false,
                has_global_gain: !device_handles_pregain,
                global_gain_range_db: None,
                has_gain_mode: true,
                has_medium_gain: false,
                has_dac_filter: true,
                dac_filters: Vec::new(),
                has_dac_work_mode: true,
                dac_work_mode_labels: None,
                has_dac_balance: true,
                balance_max: None,
                has_mic_gain: false,
                has_led_switch: true,
                has_dre_switch: false,
                has_depop_switch: false,
                peq_slots: Vec::new(),
                extra_controls: vec![ExtraControlSpec::slider(
                    "moondrop_global_gain",
                    -300,
                    60,
                    5,
                    0.1,
                    " dB",
                )],
                is_software_eq: false,
                write_only: false,
                instant_commit: false,
                ..Default::default()
            }),
            MoondropVariant::Plain4b {
                bands,
                pre_gain_min,
                pre_gain_max,
                ..
            } => Some(DriverCapabilities {
                driver_id: self.id().to_string(),
                driver_name: self.display_name().to_string(),
                scheme_label: Some(format!("Moondrop Plain HID ({bands}B)")),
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
                has_peq_toggle: false,
                has_global_gain: true,
                global_gain_range_db: Some((pre_gain_min as f32, pre_gain_max as f32)),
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
            }),
            MoondropVariant::Conexant => Some(DriverCapabilities {
                driver_id: self.id().to_string(),
                driver_name: self.display_name().to_string(),
                scheme_label: Some("Moondrop Conexant DSP".to_string()),
                peq_bands: 9,
                peq_gain_min: -12.0,
                peq_gain_max: 12.0,
                peq_q_max: None,
                shelf_q_is_slope: false,
                peq_uses_soft_eq: false,
                filter_types: vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ],
                supports_ram_preview: false,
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
                write_only: true,
                instant_commit: false,
                ..Default::default()
            }),
        }
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, caps: &DriverCapabilities) -> Result<HardwareState, String> {
        match self.variant_for(path) {
            MoondropVariant::Conexant => {
                // Conexant Freeman DSP is write-only; return clean flat 9-band baseline
                let bands = CX_FIXED_FREQS
                    .iter()
                    .enumerate()
                    .map(|(i, &f)| PeqBand {
                        index: i as u8,
                        enabled: true,
                        filter_type: FilterType::PK,
                        freq: f,
                        gain: 0.0,
                        q: 1.0,
                    })
                    .collect();
                Ok(HardwareState {
                    firmware_version: None,
                    peq_slot: 0,
                    peq_enabled: true,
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
            MoondropVariant::Plain4b {
                bands: band_count,
                peq_index,
                payload_offset,
                ..
            } => {
                let ch = crate::drivers::win_hid::HidChannel::open(path)?;
                let firmware_version =
                    Self::query_4b(&ch, &[MD_READ, MD_CMD_VERSION], MD_CMD_VERSION, 450)
                        .ok()
                        .map(|rx| format!("{}.{}.{}", rx[4], rx[5], rx[6]));

                let global_gain_db =
                    Self::query_4b(&ch, &plain4b_preamp_query(), MD_CMD_PRE_GAIN, 400)
                        .map(|rx| {
                            let raw = i16::from_le_bytes([rx[4], rx[5]]);
                            ((raw as f32 / 256.0) * 10.0).round() / 10.0
                        })
                        .map_err(|error| format!("Moondrop preamp readback failed: {error}"))?;

                let count = band_count.min(caps.peq_bands);
                let bands = collect_moondrop_bands(
                    0..count,
                    |i| default_band_freq(i as usize, count as usize),
                    |i| {
                        Self::query_4b(
                            &ch,
                            &[MD_READ, MD_CMD_UPDATE_EQ, 2, 0, i],
                            MD_CMD_UPDATE_EQ,
                            450,
                        )
                    },
                    |i, rx, fallback| parse_moondrop_plain_band(i, rx, payload_offset, fallback),
                )?;

                Ok(HardwareState {
                    firmware_version,
                    peq_slot: peq_index,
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
            MoondropVariant::Hid4b {
                gain_min,
                gain_max,
                peq_index,
                ..
            } => {
                let ch = crate::drivers::win_hid::HidChannel::open(path)?;

                let firmware_version =
                    Self::query_4b(&ch, &[MD_READ, MD_CMD_VERSION], MD_CMD_VERSION, 450)
                        .ok()
                        .map(|rx| format!("{}.{}.{}", rx[4], rx[5], rx[6]));

                let global_gain_db =
                    Self::query_4b(&ch, &[MD_READ, MD_CMD_PRE_GAIN, 0], MD_CMD_PRE_GAIN, 300)
                        .map(|rx| decode_moondrop_q8_8_db(rx[4], rx[5]))
                        .map_err(|error| format!("Moondrop preamp readback failed: {error}"))?;

                let mut extra_values = std::collections::BTreeMap::new();
                if let Ok(rx) = Self::query_4b(
                    &ch,
                    &[MD_READ, MD_CMD_DAC_OFFSET, 0],
                    MD_CMD_DAC_OFFSET,
                    300,
                ) {
                    let dac_offset_db = decode_moondrop_q8_8_db(rx[4], rx[5]);
                    let dac_offset_tenths = ((dac_offset_db * 10.0).round() as i32).clamp(-300, 60);
                    extra_values.insert("moondrop_global_gain".to_string(), dac_offset_tenths);
                }

                let gain_mode = Self::query_4b(&ch, &[MD_READ, MD_CMD_GAIN, 0], MD_CMD_GAIN, 350)
                    .ok()
                    .map(|rx| {
                        if rx[4] == 1 {
                            GainMode::High
                        } else {
                            GainMode::Low
                        }
                    });

                let dac_work_mode =
                    Self::query_4b(&ch, &[MD_READ, MD_CMD_DAC_MODE, 0], MD_CMD_DAC_MODE, 350)
                        .ok()
                        .map(|rx| {
                            if rx[4] == 1 {
                                DacWorkMode::ClassAB
                            } else {
                                DacWorkMode::ClassH
                            }
                        });

                let dac_filter = Self::query_4b(
                    &ch,
                    &[MD_READ, MD_CMD_DAC_FILTER, 0],
                    MD_CMD_DAC_FILTER,
                    350,
                )
                .ok()
                .and_then(|rx| crate::drivers::walkplay::decode_dac_filter(rx[4]));

                let dac_balance = {
                    let c0 =
                        Self::query_4b(&ch, &[MD_READ, MD_CMD_BALANCE, 0, 0], MD_CMD_BALANCE, 350)
                            .ok();
                    let c1 =
                        Self::query_4b(&ch, &[MD_READ, MD_CMD_BALANCE, 0, 1], MD_CMD_BALANCE, 350)
                            .ok();
                    match (c0, c1) {
                        (Some(r0), Some(r1)) => {
                            Some((r0[6] as i16 - r1[6] as i16).clamp(-127, 127) as i8)
                        }
                        _ => None,
                    }
                };

                let led_enabled = Self::query_4b(
                    &ch,
                    &[MD_READ, MD_CMD_LED_SWITCH, 0],
                    MD_CMD_LED_SWITCH,
                    220,
                )
                .ok()
                .map(|rx| rx[4] != 0);

                let bands = collect_moondrop_bands(
                    0..caps.peq_bands,
                    |i| DEFAULT_BAND_FREQS[i as usize % DEFAULT_BAND_FREQS.len()],
                    |i| {
                        Self::query_4b(
                            &ch,
                            &[MD_READ, MD_CMD_UPDATE_EQ, 0x18, 0x00, i, 0x00],
                            MD_CMD_UPDATE_EQ,
                            450,
                        )
                    },
                    |i, rx, fallback| {
                        parse_moondrop_band_clamped(
                            i,
                            rx,
                            gain_min as f32,
                            gain_max as f32,
                            fallback,
                        )
                    },
                )?;

                Ok(HardwareState {
                    firmware_version,
                    peq_slot: peq_index,
                    peq_enabled: true,
                    global_gain_db,
                    bands,
                    gain_mode,
                    dac_filter,
                    dac_work_mode,
                    dac_balance,
                    mic_gain_db: None,
                    led_enabled,
                    dre_enabled: None,
                    depop_enabled: None,
                    extra_values,
                    dual_channel_peq: false,
                    bands_right: Vec::new(),
                    soft_dsp_extras: Default::default(),
                })
            }
        }
    }

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("Moondrop HID requires Windows".to_string())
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
            match self.variant_for(path) {
                MoondropVariant::Conexant => {
                    let ch = crate::drivers::win_hid::HidChannel::open(path)?;
                    for (i, band) in bands.iter().take(CX_FIXED_FREQS.len()).enumerate() {
                        let band_num = (i + 1) as u32;
                        let eff_gain = if band.enabled { band.gain } else { 0.0 };
                        let cfg = build_conexant_config_packet(band_num, band, eff_gain);
                        ch.send_output_payload(CX_REPORT_ID, &cfg, 600)?;
                        thread::sleep(Duration::from_millis(15));

                        for &(sr_idx, sr_hz) in CX_SAMPLE_RATES {
                            let bq = build_conexant_biquad_packet(
                                sr_idx, band_num, band, eff_gain, sr_hz,
                            );
                            ch.send_output_payload(CX_REPORT_ID, &bq, 600)?;
                            thread::sleep(Duration::from_millis(15));
                        }
                    }
                    Ok(())
                }
                MoondropVariant::Plain4b {
                    bands: band_count,
                    payload_offset,
                    commit_cmd,
                    pre_gain_min,
                    pre_gain_max,
                    ..
                } => {
                    let ch = crate::drivers::win_hid::HidChannel::open(path)?;
                    for (i, band) in bands.iter().take(band_count as usize).enumerate() {
                        let pkt = build_moondrop_plain_band_packet(i as u8, band, payload_offset);
                        ch.send_output_payload(MD_REPORT_ID, &pkt, 600)?;
                        thread::sleep(Duration::from_millis(20));
                    }
                    if let Some(cmd) = commit_cmd {
                        ch.send_output_payload(MD_REPORT_ID, &[MD_WRITE, cmd, 0], 600)?;
                        thread::sleep(Duration::from_millis(20));
                    }
                    let raw = (global_gain_db.clamp(pre_gain_min as f32, pre_gain_max as f32)
                        * 256.0)
                        .round() as i16;
                    let [lo, hi] = raw.to_le_bytes();
                    ch.send_output_payload(
                        MD_REPORT_ID,
                        &[MD_WRITE, MD_CMD_PRE_GAIN, 2, lo, hi],
                        600,
                    )?;
                    Ok(())
                }
                MoondropVariant::Hid4b {
                    gain_min,
                    gain_max,
                    peq_index,
                    device_handles_pregain,
                    ..
                } => {
                    let ch = crate::drivers::win_hid::HidChannel::open(path)?;
                    for (i, band) in bands.iter().take(8).enumerate() {
                        let pkt = build_moondrop_band_packet_ext(
                            i as u8,
                            band,
                            peq_index,
                            gain_min as f32,
                            gain_max as f32,
                        );
                        ch.send_output_payload(MD_REPORT_ID, &pkt, 600)?;
                        thread::sleep(Duration::from_millis(12));
                        let apply = [MD_WRITE, MD_CMD_APPLY_BAND, i as u8, 0, 255, 255, 255];
                        ch.send_output_payload(MD_REPORT_ID, &apply, 600)?;
                        thread::sleep(Duration::from_millis(12));
                    }
                    if !device_handles_pregain {
                        let [lo, hi] = encode_moondrop_q8_8_db(global_gain_db.clamp(-12.0, 12.0));
                        ch.send_output_payload(
                            MD_REPORT_ID,
                            &[MD_WRITE, MD_CMD_PRE_GAIN, 0, lo, hi],
                            600,
                        )?;
                    }
                    Ok(())
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (path, global_gain_db, bands);
            Err("Moondrop HID requires Windows".to_string())
        }
    }

    fn commit_peq_flash(&self, path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            match self.variant_for(path) {
                MoondropVariant::Conexant => {
                    let mode_pkt = pack_conexant_packet(CX_PKT_MODE, &[90, 0]);
                    ch.send_output_payload(CX_REPORT_ID, &mode_pkt, 600)
                }
                MoondropVariant::Plain4b {
                    save_offset_on_flash,
                    ..
                } => {
                    ch.send_output_payload(MD_REPORT_ID, &[MD_WRITE, MD_CMD_SAVE_FLASH, 0], 600)?;
                    if save_offset_on_flash {
                        thread::sleep(Duration::from_millis(40));
                        ch.send_output_payload(
                            MD_REPORT_ID,
                            &[MD_WRITE, MD_CMD_OFFSET_SAVE, 0],
                            600,
                        )?;
                    }
                    Ok(())
                }
                MoondropVariant::Hid4b { .. } => {
                    ch.send_output_payload(MD_REPORT_ID, &[MD_WRITE, MD_CMD_SAVE_FLASH, 0], 600)?;
                    thread::sleep(Duration::from_millis(35));
                    ch.send_output_payload(MD_REPORT_ID, &[MD_WRITE, MD_CMD_OFFSET_SAVE, 0], 600)
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = path;
            Err("Moondrop HID requires Windows".to_string())
        }
    }

    fn set_peq_enabled(&self, path: &str, _slot: u8, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            if let MoondropVariant::Conexant = self.variant_for(path) {
                if !enabled {
                    let ch = crate::drivers::win_hid::HidChannel::open(path)?;
                    let mode_pkt = pack_conexant_packet(CX_PKT_MODE, &[90, 0]);
                    return ch.send_output_payload(CX_REPORT_ID, &mode_pkt, 600);
                }
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, enabled);
            Ok(())
        }
    }

    fn set_gain_mode(&self, path: &str, mode: GainMode) -> Result<(), String> {
        let high_gain = mode == GainMode::High;
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            ch.send_output_payload(
                MD_REPORT_ID,
                &[MD_WRITE, MD_CMD_GAIN, 1, if high_gain { 1 } else { 0 }],
                600,
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, high_gain);
            Err("Moondrop HID requires Windows".to_string())
        }
    }

    fn set_dac_filter(&self, path: &str, filter: DacFilter) -> Result<(), String> {
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let code = crate::drivers::walkplay::encode_dac_filter(filter);
            ch.send_output_payload(MD_REPORT_ID, &[MD_WRITE, MD_CMD_DAC_FILTER, 1, code], 600)
        }
        #[cfg(not(windows))]
        {
            let _ = (path, filter);
            Err("Moondrop HID requires Windows".to_string())
        }
    }

    fn set_dac_work_mode(&self, path: &str, mode: DacWorkMode) -> Result<(), String> {
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let code = match mode {
                DacWorkMode::ClassH => 0u8,
                DacWorkMode::ClassAB => 1u8,
            };
            ch.send_output_payload(MD_REPORT_ID, &[MD_WRITE, MD_CMD_DAC_MODE, 1, code], 600)
        }
        #[cfg(not(windows))]
        {
            let _ = (path, mode);
            Err("Moondrop HID requires Windows".to_string())
        }
    }

    fn set_dac_balance(&self, path: &str, balance: i8) -> Result<(), String> {
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let (att_l, att_r) = if balance < 0 {
                (0u8, balance.unsigned_abs().min(127))
            } else {
                ((balance as u8).min(127), 0u8)
            };
            ch.send_output_payload(
                MD_REPORT_ID,
                &[MD_WRITE, MD_CMD_BALANCE, 0, 0, 0, att_l, 0],
                600,
            )?;
            thread::sleep(Duration::from_millis(12));
            ch.send_output_payload(
                MD_REPORT_ID,
                &[MD_WRITE, MD_CMD_BALANCE, 0, 1, 0, att_r, 0],
                600,
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, balance);
            Err("Moondrop HID requires Windows".to_string())
        }
    }

    fn set_led_enabled(&self, path: &str, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            ch.send_output_payload(
                MD_REPORT_ID,
                &[MD_WRITE, MD_CMD_LED_SWITCH, 1, if enabled { 1 } else { 0 }],
                600,
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, enabled);
            Err("Moondrop HID requires Windows".to_string())
        }
    }

    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        if key != "moondrop_global_gain" {
            return Err(format!(
                "Extra control '{key}' is not supported by Moondrop"
            ));
        }
        let db = (value.clamp(-300, 60) as f32) * 0.1;
        let [lo, hi] = encode_moondrop_q8_8_db(db);
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            // Official Moondrop Hid4b firmware applies SUB_DAC_OFFSET (0x03) without sending an ACK,
            // followed by SUB_SAVE_OFFSET_TO_FLASH (0x04) to persist across reconnects.
            ch.send_output_payload(MD_REPORT_ID, &[MD_WRITE, MD_CMD_DAC_OFFSET, 0, lo, hi], 600)?;
            thread::sleep(Duration::from_millis(25));
            ch.send_output_payload(MD_REPORT_ID, &[MD_WRITE, MD_CMD_OFFSET_SAVE, 0], 600)
        }
        #[cfg(not(windows))]
        {
            let _ = (path, lo, hi);
            Err("Moondrop HID requires Windows".to_string())
        }
    }
}

pub fn encode_moondrop_q8_8_db(db: f32) -> [u8; 2] {
    let raw = (db.clamp(-80.0, 12.0) * 256.0).round() as i16;
    raw.to_le_bytes()
}

pub fn decode_moondrop_q8_8_db(lo: u8, hi: u8) -> f32 {
    let raw = i16::from_le_bytes([lo, hi]);
    ((raw as f32 / 256.0) * 10.0).round() / 10.0
}

fn build_moondrop_band_packet_ext(
    index: u8,
    band: &PeqBand,
    peq_index: u8,
    gain_min: f32,
    gain_max: f32,
) -> [u8; 63] {
    let mut pkt = [0u8; 63];
    pkt[0] = MD_WRITE;
    pkt[1] = MD_CMD_UPDATE_EQ;
    pkt[2] = 0x18;
    pkt[4] = index;

    let freq = band.freq.round().clamp(20.0, 20000.0);
    let q = band.q.clamp(0.1, 16.0);
    let gain = if band.enabled {
        band.gain.clamp(gain_min, gain_max)
    } else {
        0.0
    };
    let biquad = encode_biquad_q30_le(compute_biquad_q30(
        freq as f64,
        gain as f64,
        q as f64,
        band.filter_type,
        96_000.0,
    ));
    pkt[7..27].copy_from_slice(&biquad);
    pkt[27..29].copy_from_slice(&(freq as u16).to_le_bytes());
    pkt[29..31].copy_from_slice(&((q * 256.0).round() as u16).to_le_bytes());
    pkt[31..33].copy_from_slice(&((gain * 256.0).round() as i16).to_le_bytes());
    pkt[33] = encode_moondrop_filter_type(band.filter_type);
    pkt[35] = peq_index;
    pkt
}

#[cfg(test)]
pub fn build_moondrop_band_packet(index: u8, band: &PeqBand) -> [u8; 63] {
    build_moondrop_band_packet_ext(index, band, 7, -12.0, 12.0)
}

fn encode_moondrop_filter_type(ft: FilterType) -> u8 {
    match ft {
        FilterType::LSQ => 1,
        FilterType::HSQ => 3,
        FilterType::LP => 4,
        FilterType::HP => 5,
        FilterType::PK => 2,
    }
}

fn decode_moondrop_filter_type(raw: u8) -> FilterType {
    match raw {
        1 => FilterType::LSQ,
        3 => FilterType::HSQ,
        4 => FilterType::LP,
        5 => FilterType::HP,
        _ => FilterType::PK,
    }
}

/// Plaintext 0x4B band write packet (`Im` / `Mm` classes on hub.moondroplab.tech:
/// MM3A, Gaming Maestro, GM01 Pro, Echo-BP).
pub fn build_moondrop_plain_band_packet(index: u8, band: &PeqBand, payload_offset: u8) -> [u8; 63] {
    let mut pkt = [0u8; 63];
    let off = payload_offset as usize;
    pkt[0] = MD_WRITE;
    pkt[1] = MD_CMD_UPDATE_EQ;
    pkt[2] = (11 + off) as u8;
    pkt[3] = 0;
    pkt[4] = index;
    pkt[5] = 0;
    pkt[6] = 0;

    let freq = band.freq.round().clamp(20.0, 20000.0) as u16;
    let q = (band.q.clamp(0.1, 16.0) * 256.0).round() as i16;
    let gain = if band.enabled {
        (band.gain.clamp(-12.0, 12.0) * 256.0).round() as i16
    } else {
        0i16
    };
    let base = 7 + off;
    pkt[base..base + 2].copy_from_slice(&freq.to_le_bytes());
    pkt[base + 2..base + 4].copy_from_slice(&q.to_le_bytes());
    pkt[base + 4..base + 6].copy_from_slice(&gain.to_le_bytes());
    let eff_type = if band.enabled {
        band.filter_type
    } else {
        FilterType::PK
    };
    pkt[base + 6] = encode_moondrop_filter_type(eff_type);
    pkt
}

pub fn parse_moondrop_plain_band(
    index: u8,
    rx: &[u8; 64],
    payload_offset: u8,
    fallback_freq: f32,
) -> PeqBand {
    // rx[0] = report_id 0x4B; WebHID READ_PAYLOAD = 7 -> rx[8 + offset]
    let base = 8 + payload_offset as usize;
    if base + 7 > rx.len() {
        return default_peq_band(index, fallback_freq);
    }
    let freq = u16::from_le_bytes([rx[base], rx[base + 1]]) as f32;
    let q_raw = i16::from_le_bytes([rx[base + 2], rx[base + 3]]);
    let gain_raw = i16::from_le_bytes([rx[base + 4], rx[base + 5]]);
    let filter_type = decode_moondrop_filter_type(rx[base + 6]);
    if freq <= 10.0 || freq >= 24000.0 || q_raw <= 0 {
        return default_peq_band(index, fallback_freq);
    }
    PeqBand {
        index,
        enabled: true,
        filter_type,
        freq: freq.clamp(20.0, 20000.0),
        gain: (((gain_raw as f32 / 256.0) * 100.0).round() / 100.0).clamp(-12.0, 12.0),
        q: (((q_raw as f32 / 256.0) * 100.0).round() / 100.0).clamp(0.1, 16.0),
    }
}

fn parse_moondrop_band_clamped(
    index: u8,
    rx: &[u8; 64],
    gain_min: f32,
    gain_max: f32,
    fallback_freq: f32,
) -> PeqBand {
    // rx[0] = report_id 0x4B; offsets +1 vs WebHID stripped view
    let freq = u16::from_le_bytes([rx[28], rx[29]]) as f32;
    let q_raw = i16::from_le_bytes([rx[30], rx[31]]);
    let gain_raw = i16::from_le_bytes([rx[32], rx[33]]);
    let filter_type = decode_moondrop_filter_type(rx[34]);
    if freq <= 10.0 || freq >= 24000.0 || q_raw <= 0 {
        return default_peq_band(index, fallback_freq);
    }
    PeqBand {
        index,
        enabled: true,
        filter_type,
        freq: freq.clamp(20.0, 20000.0),
        gain: (((gain_raw as f32 / 256.0) * 100.0).round() / 100.0).clamp(gain_min, gain_max),
        q: (((q_raw as f32 / 256.0) * 100.0).round() / 100.0).clamp(0.1, 16.0),
    }
}

#[cfg(test)]
pub fn parse_moondrop_band(index: u8, rx: &[u8; 64], fallback_freq: f32) -> PeqBand {
    parse_moondrop_band_clamped(index, rx, -12.0, 12.0, fallback_freq)
}

pub fn pack_conexant_packet(packet_id: u32, words: &[u32]) -> [u8; 61] {
    let mut pkt = [0u8; 61];
    pkt[0] = 1;
    pkt[1] = 1;
    pkt[2] = 0;
    let packed = (words.len() as u32) | ((packet_id & 0xFFF) << 16);
    pkt[3..7].copy_from_slice(&packed.to_le_bytes());
    pkt[7..11].copy_from_slice(&CX_MAGIC.to_le_bytes());
    for (i, &w) in words.iter().enumerate() {
        let off = 11 + i * 4;
        if off + 4 <= pkt.len() {
            pkt[off..off + 4].copy_from_slice(&w.to_le_bytes());
        }
    }
    pkt
}

fn build_conexant_config_packet(band_num: u32, band: &PeqBand, eff_gain: f32) -> [u8; 61] {
    let ftype = match band.filter_type {
        FilterType::LSQ => 1u32,
        FilterType::HSQ => 2u32,
        _ => 0u32,
    };
    pack_conexant_packet(
        CX_PKT_SAVE,
        &[
            0,
            band_num,
            band.freq.round().clamp(20.0, 20000.0) as u32,
            (band.q.clamp(0.1, 16.0) * 256.0).round() as u32,
            ftype,
            ((eff_gain.clamp(-12.0, 12.0) * 256.0).round() as i32) as u32,
        ],
    )
}

fn build_conexant_biquad_packet(
    sr_idx: u32,
    band_num: u32,
    band: &PeqBand,
    eff_gain: f32,
    sample_rate: f64,
) -> [u8; 61] {
    let c = compute_biquad_q30(
        band.freq as f64,
        eff_gain as f64,
        band.q as f64,
        band.filter_type,
        sample_rate,
    );
    pack_conexant_packet(
        CX_PKT_SAVE,
        &[
            sr_idx,
            band_num,
            3,
            c[0] as u32,
            c[1] as u32,
            c[2] as u32,
            c[3] as u32,
            c[4] as u32,
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moondrop_plain_preamp_query_and_incomplete_band_reads_fail() {
        assert_eq!(
            plain4b_preamp_query(),
            [MD_READ, MD_CMD_PRE_GAIN, 0],
            "Plain4b preamp query must include LEN=0"
        );

        let err = collect_moondrop_bands(
            0..3u8,
            |_| 1000.0,
            |i| {
                if i == 1 {
                    Err("timeout".to_string())
                } else {
                    Ok([0u8; 64])
                }
            },
            |i, _rx, fallback| default_peq_band(i, fallback),
        )
        .expect_err("any failed band must return Err instead of a synthetic curve");
        assert!(err.contains("incomplete"), "unexpected error: {err}");

        let complete = collect_moondrop_bands(
            0..3u8,
            |_| 1000.0,
            |_| Ok([0u8; 64]),
            |i, _rx, fallback| default_peq_band(i, fallback),
        )
        .expect("all bands succeeded");
        assert_eq!(complete.len(), 3);
    }

    #[test]
    fn moondrop_and_conexant_packet_layout() {
        let band = PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::HSQ,
            freq: 8000.0,
            gain: -2.5,
            q: 0.71,
        };
        let pkt = build_moondrop_band_packet(0, &band);
        assert_eq!(pkt[33], 3);
        assert_eq!(pkt[35], 7);
        let mut rx = [0u8; 64];
        rx[0] = MD_REPORT_ID;
        rx[1..64].copy_from_slice(&pkt);
        let parsed = parse_moondrop_band(0, &rx, 1000.0);
        assert_eq!(parsed.filter_type, FilterType::HSQ);
        assert_eq!(parsed.freq, 8000.0);
        assert!((parsed.gain + 2.5).abs() < 0.02);

        let cx = pack_conexant_packet(CX_PKT_MODE, &[90, 0]);
        assert_eq!(&cx[0..3], &[1, 1, 0]);
        assert_eq!(u32::from_le_bytes([cx[7], cx[8], cx[9], cx[10]]), CX_MAGIC);

        // Plaintext 0x4B roundtrip (MM3A offset=0 and Echo-BP offset=20)
        for off in [0u8, 20u8] {
            let plain_band = PeqBand {
                index: 3,
                enabled: true,
                filter_type: FilterType::LP,
                freq: 6400.0,
                gain: -4.25,
                q: 1.41,
            };
            let plain_pkt = build_moondrop_plain_band_packet(3, &plain_band, off);
            assert_eq!(plain_pkt[2], 11 + off);
            let mut plain_rx = [0u8; 64];
            plain_rx[0] = MD_REPORT_ID;
            plain_rx[1..64].copy_from_slice(&plain_pkt);
            let got = parse_moondrop_plain_band(3, &plain_rx, off, 1000.0);
            assert_eq!(got.filter_type, FilterType::LP);
            assert_eq!(got.freq, 6400.0);
            assert!((got.gain + 4.25).abs() < 0.02);
            assert!((got.q - 1.41).abs() < 0.02);
        }
    }

    #[test]
    fn moondrop_new_webhid_models_and_old_fashioned_exclusion() {
        let mk = |pid: u16, name: &str| HidDeviceInfo {
            path: format!("hid://md_{pid:04x}"),
            transport: crate::drivers::TransportKind::Hid,
            vid: MOONDROP_VID,
            pid,
            version: 0,
            manufacturer: Some("MOONDROP".into()),
            product: Some(name.into()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0xFF00,
            usage: 1,
            input_report_len: 64,
            output_report_len: 64,
            feature_report_len: 0,
            input_report_ids: vec![MD_REPORT_ID],
            output_report_ids: vec![MD_REPORT_ID],
        };
        let drv = MoondropDriver::new();

        // Old Fashioned (0x35D8:0x0122) MUST NOT match MoondropDriver (handled by KtMicroDriver)
        assert!(drv.probe(&mk(0x0122, "Old Fashioned")).is_none());

        let es = drv.probe(&mk(0x98D5, "E.S. combo")).unwrap();
        assert_eq!(es.peq_bands, 8);
        assert_eq!(es.filter_types, vec![FilterType::PK]);

        let pos = drv.probe(&mk(0x0123, "POSITION")).unwrap();
        assert_eq!(pos.peq_bands, 8);
        assert_eq!(pos.filter_types, vec![FilterType::PK]);

        let br = drv.probe(&mk(0x0131, "ddHiFi BLUE ROSE")).unwrap();
        assert_eq!(br.peq_gain_min, -15.0);
        assert_eq!(br.peq_gain_max, 12.0);

        let mm3a = drv.probe(&mk(0x012E, "MM3A")).unwrap();
        assert_eq!(mm3a.peq_bands, 8);
        assert_eq!(mm3a.global_gain_range_db, Some((-12.0, 12.0)));
        assert!(!mm3a.write_only);

        let gm = drv.probe(&mk(0x012D, "Gaming Maestro")).unwrap();
        assert_eq!(gm.peq_bands, 10);

        let gm01 = drv.probe(&mk(0x0133, "GM01 Pro")).unwrap();
        assert_eq!(gm01.peq_bands, 10);

        let bp = drv.probe(&mk(0x0F05, "Echo-BP")).unwrap();
        assert_eq!(bp.peq_bands, 32);
        assert_eq!(
            bp.global_gain_range_db,
            Some((-80.0, 0.0)),
            "official uo.config declares preGainMin=-80, preGainMax=0"
        );

        // FreeDSP Mini exposes global gain DAC offset (-30.0..+6.0 dB) + pre-gain
        let mini = drv.probe(&mk(0x98D4, "FreeDSP Mini")).unwrap();
        assert!(mini.has_global_gain);
        assert_eq!(mini.extra_controls.len(), 1);
        assert_eq!(mini.extra_controls[0].key, "moondrop_global_gain");

        // AG Rays supports pre-gain (unlike Rays)
        let ag_rays = drv.probe(&mk(0x011E, "AG Rays")).unwrap();
        assert!(ag_rays.has_global_gain);
        let rays = drv.probe(&mk(0x011B, "Rays")).unwrap();
        assert!(!rays.has_global_gain);

        // Normalized product matching agrees with device-db `product_exact` / `product_any`
        // rules even on non-Moondrop VIDs (punctuation/space variants must not fall to WalkPlay).
        for (product, expected_bands) in [
            ("Echo BP", 32u8),
            ("Echo-BP", 32),
            ("Echo B", 9),
            ("E S COMBO", 8),
            ("INN DECO75 DH AUDIO", 8),
            ("DDHIFI DSP IEM MEMORY", 8),
            ("DAWN PRO2", 8),
        ] {
            let mut h = mk(0x9999, product);
            h.vid = 0x3302;
            let caps = drv
                .probe(&h)
                .unwrap_or_else(|| panic!("{product} should match Moondrop via normalized name"));
            assert_eq!(caps.peq_bands, expected_bands, "product {product}");
        }

        // Q8.8 global gain roundtrip (including -17.0 dB requested by FreeDSP Mini users)
        for db in [-30.0f32, -17.0, -14.5, 0.0, 6.0] {
            let [lo, hi] = encode_moondrop_q8_8_db(db);
            assert!((decode_moondrop_q8_8_db(lo, hi) - db).abs() < 0.05);
        }
    }
}
