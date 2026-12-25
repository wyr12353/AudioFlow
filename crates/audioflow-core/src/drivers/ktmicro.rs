use std::collections::HashMap;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use crate::drivers::{DacDriver, HidDeviceInfo};
use crate::model::{
    default_peq_band, DriverCapabilities, ExtraControlSpec, FilterType, HardwareState, PeqBand,
    DEFAULT_BAND_FREQS,
};
use crate::state::lock_unpoison;

/// KT Micro (KT02H20) USB HID driver.
/// Covers: Moondrop Chu II DSP / CDSP / Old Fashioned (`0x35D8:0x0122`),
/// Tanchjim ONE DSP / Bunny DSP / Fission DSP,
/// Kiwi Ears Allegro Mini / Allegro PRO / Chorus / S-Link, JCally JM12 (KT02H20 HIFI Audio).
const KTMICRO_VID: u16 = 0x31B2;
const MOONDROP_VID: u16 = 0x35D8;
const MOONDROP_OLD_FASHIONED_PID: u16 = 0x0122;
const REPORT_ID: u8 = 0x4B;

const CMD_READ: u8 = 0x52;
const CMD_WRITE: u8 = 0x57;
const CMD_COMMIT: u8 = 0x53;

const REG_EQ_SLOT: u8 = 0x24;
const REG_PREGAIN: u8 = 0x66;
const REG_DIGITAL_ADC: u8 = 0x65;
const DIGITAL_ADC_MIN_DB: i32 = -60;
const DIGITAL_ADC_MAX_DB: i32 = 12;
const SLOT_ENABLED: u8 = 0x03;
const SLOT_DISABLED: u8 = 0x02;

#[derive(Debug, Clone, Copy)]
struct KtBandRegs {
    gain_freq: u8,
    q_type: u8,
}

#[derive(Debug, Clone, Copy)]
struct KtModelSpec {
    band_regs: [KtBandRegs; 5],
    compensate_2x: bool,
    supports_shelves: bool,
    /// Only write reg 0x66 when explicitly supported — avoids volume lockouts on devices like Kiwi Ears Allegro Mini.
    write_pregain: bool,
    supports_digital_adc: bool,
    gain_max: f32,
}

const REGS_CONSECUTIVE_26: [KtBandRegs; 5] = [
    KtBandRegs {
        gain_freq: 0x26,
        q_type: 0x27,
    },
    KtBandRegs {
        gain_freq: 0x28,
        q_type: 0x29,
    },
    KtBandRegs {
        gain_freq: 0x2A,
        q_type: 0x2B,
    },
    KtBandRegs {
        gain_freq: 0x2C,
        q_type: 0x2D,
    },
    KtBandRegs {
        gain_freq: 0x2E,
        q_type: 0x2F,
    },
];

// Kiwi Ears Chorus (0x1132, 0x3006): Band4 Q lives at 0x3F (0x3E is a phantom register)
const REGS_KT_1132L: [KtBandRegs; 5] = [
    KtBandRegs {
        gain_freq: 0x35,
        q_type: 0x36,
    },
    KtBandRegs {
        gain_freq: 0x37,
        q_type: 0x38,
    },
    KtBandRegs {
        gain_freq: 0x39,
        q_type: 0x3A,
    },
    KtBandRegs {
        gain_freq: 0x3B,
        q_type: 0x3C,
    },
    KtBandRegs {
        gain_freq: 0x3D,
        q_type: 0x3F,
    },
];

// Kiwi Ears S-Link (0x3016): physical registers stored out of band order
const REGS_KT_3016L: [KtBandRegs; 5] = [
    KtBandRegs {
        gain_freq: 0x37,
        q_type: 0x38,
    },
    KtBandRegs {
        gain_freq: 0x3B,
        q_type: 0x3C,
    },
    KtBandRegs {
        gain_freq: 0x3D,
        q_type: 0x3F,
    },
    KtBandRegs {
        gain_freq: 0x39,
        q_type: 0x3A,
    },
    KtBandRegs {
        gain_freq: 0x35,
        q_type: 0x36,
    },
];

fn match_kt_spec(hid: &HidDeviceInfo) -> KtModelSpec {
    let p = hid.product.as_deref().unwrap_or("").to_ascii_uppercase();
    let is_tanchjim_dsp = hid.vid == KTMICRO_VID
        && (p.contains("TANCHJIM")
            || p.contains("ONE DSP")
            || p.contains("ZERO DSP")
            || p.contains("TANYA DSP")
            || p.contains("BUNNY DSP")
            || p.contains("FISSION")
            || p.contains("FOLA")
            || p.contains("ORIGIN AT")
            || p.contains("EA FORCE")
            || p.contains("DSP S"));
    if (hid.vid == MOONDROP_VID && hid.pid == MOONDROP_OLD_FASHIONED_PID)
        || p.contains("OLD FASHIONED")
    {
        // Moondrop Old Fashioned (0x35D8:0x0122): KT Micro sd protocol, 5B, -12..+3 dB
        return KtModelSpec {
            band_regs: REGS_CONSECUTIVE_26,
            compensate_2x: false,
            supports_shelves: true,
            write_pregain: false,
            supports_digital_adc: false,
            gain_max: 3.0,
        };
    }
    if hid.pid == 0x1132 || hid.pid == 0x3006 {
        return KtModelSpec {
            band_regs: REGS_KT_1132L,
            compensate_2x: false,
            supports_shelves: true,
            write_pregain: false,
            supports_digital_adc: false,
            gain_max: 12.0,
        };
    }
    if hid.pid == 0x3016 {
        return KtModelSpec {
            band_regs: REGS_KT_3016L,
            compensate_2x: false,
            supports_shelves: true,
            write_pregain: false,
            supports_digital_adc: false,
            gain_max: 12.0,
        };
    }

    if p.contains("ONE DSP")
        || (p.contains("TANCHJIM") && p.contains("ONE"))
        || (p.contains("ZERO") && !p.contains("ULTIMA"))
        || p.contains("TANYA")
    {
        // Tanchjim ONE DSP / ZERO DSP / TANYA DSP (APK `DSPProductType`):
        // hardware runs at half clock (write freq / 2, read freq * 2); ZERO ULTIMA is excluded.
        KtModelSpec {
            band_regs: REGS_CONSECUTIVE_26,
            compensate_2x: true,
            supports_shelves: true,
            write_pregain: false,
            supports_digital_adc: is_tanchjim_dsp,
            gain_max: 12.0,
        }
    } else if p.contains("CHU2") || p.contains("CDSP") || p.contains("ALLEGRO") {
        KtModelSpec {
            band_regs: REGS_CONSECUTIVE_26,
            compensate_2x: false,
            supports_shelves: true,
            write_pregain: false,
            supports_digital_adc: false,
            gain_max: 12.0,
        }
    } else if p.contains("BUNNY") || p.contains("FISSION") {
        KtModelSpec {
            band_regs: REGS_CONSECUTIVE_26,
            compensate_2x: false,
            supports_shelves: true,
            write_pregain: true,
            supports_digital_adc: is_tanchjim_dsp,
            gain_max: 12.0,
        }
    } else if p.contains("KT02H20") {
        // JCally JM12 / generic KT02H20: legacy 2x clock frequency compensation, PK-only
        KtModelSpec {
            band_regs: REGS_CONSECUTIVE_26,
            compensate_2x: true,
            supports_shelves: false,
            write_pregain: false,
            supports_digital_adc: false,
            gain_max: 12.0,
        }
    } else {
        KtModelSpec {
            band_regs: REGS_CONSECUTIVE_26,
            compensate_2x: false,
            supports_shelves: true,
            write_pregain: false,
            supports_digital_adc: is_tanchjim_dsp,
            gain_max: 12.0,
        }
    }
}

pub struct KtMicroDriver {
    specs: Mutex<HashMap<String, KtModelSpec>>,
}

impl KtMicroDriver {
    pub fn new() -> Self {
        Self {
            specs: Mutex::new(HashMap::new()),
        }
    }

    fn spec_for(&self, path: &str) -> KtModelSpec {
        lock_unpoison(&self.specs)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or(KtModelSpec {
                band_regs: REGS_CONSECUTIVE_26,
                compensate_2x: false,
                supports_shelves: true,
                write_pregain: false,
                supports_digital_adc: false,
                gain_max: 12.0,
            })
    }

    #[cfg(windows)]
    fn query_reg(
        ch: &crate::drivers::win_hid::HidChannel,
        packet: &[u8; 10],
        timeout_ms: u64,
    ) -> Result<[u8; 10], String> {
        let expect_reg = packet[0];
        let expect_cmd = packet[4];
        ch.send_output_payload(REPORT_ID, packet, 600)?;

        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .max(1) as u32;
            let Some(rx) = ch.read_input_until(rem)? else {
                continue;
            };
            let body = if rx.first() == Some(&REPORT_ID) {
                &rx[1..]
            } else {
                &rx[..]
            };
            if body.len() >= 10 && body[0] == expect_reg && body[4] == expect_cmd {
                let mut out = [0u8; 10];
                out.copy_from_slice(&body[..10]);
                return Ok(out);
            }
        }
        Err(format!(
            "Timeout waiting for KT Micro reg 0x{expect_reg:02X}"
        ))
    }
}

impl DacDriver for KtMicroDriver {
    fn id(&self) -> &'static str {
        "ktmicro"
    }

    fn display_name(&self) -> &'static str {
        "KT Micro"
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if crate::drivers::is_standard_input_hid(hid) {
            return None;
        }
        let is_old_fashioned = (hid.vid == MOONDROP_VID && hid.pid == MOONDROP_OLD_FASHIONED_PID)
            || hid
                .product
                .as_deref()
                .map(|p| p.to_ascii_uppercase().contains("OLD FASHIONED"))
                .unwrap_or(false);
        if hid.vid != KTMICRO_VID && !is_old_fashioned {
            return None;
        }
        let has_4b =
            hid.input_report_ids.contains(&REPORT_ID) && hid.output_report_ids.contains(&REPORT_ID);
        if !has_4b {
            return None;
        }
        let spec = match_kt_spec(hid);
        lock_unpoison(&self.specs).insert(hid.path.to_ascii_lowercase(), spec);

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some("KT02H20 DSP (5B)".to_string()),
            peq_bands: 5,
            peq_gain_min: -12.0,
            peq_gain_max: spec.gain_max,
            peq_q_max: None,
            shelf_q_is_slope: false,
            peq_uses_soft_eq: false,
            filter_types: if spec.supports_shelves {
                vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ]
            } else {
                vec![FilterType::PK]
            },
            // KT Micro commits directly to EEPROM on 0x53; avoid burning flash during live dragging
            supports_ram_preview: false,
            has_peq_toggle: true,
            has_global_gain: spec.write_pregain,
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
            extra_controls: if spec.supports_digital_adc {
                vec![ExtraControlSpec::slider(
                    "kt_adc_gain",
                    "数字 ADC 增益",
                    "Digital ADC Gain",
                    DIGITAL_ADC_MIN_DB,
                    DIGITAL_ADC_MAX_DB,
                    1,
                    1.0,
                    "dB",
                )]
            } else {
                Vec::new()
            },
            is_software_eq: false,
            write_only: false,
            instant_commit: false,
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let spec = self.spec_for(path);
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;

        let slot = Self::query_reg(
            &ch,
            &[REG_EQ_SLOT, 0, 0, 0, CMD_READ, 0, SLOT_ENABLED, 0, 0, 0],
            600,
        )
        .ok()
        .map(|d| d[6])
        .unwrap_or(SLOT_ENABLED);
        let peq_enabled = slot != SLOT_DISABLED;

        let global_gain_db = if spec.write_pregain {
            Self::query_reg(&ch, &[REG_PREGAIN, 0, 0, 0, CMD_READ, 0, 0, 0, 0, 0], 500)
                .ok()
                .map(|d| (d[6] as i8) as f32)
                .unwrap_or(0.0)
        } else {
            0.0
        };

        let mut bands = Vec::with_capacity(5);
        let mut bands_complete = true;
        for (i, regs) in spec.band_regs.iter().enumerate() {
            let fallback = DEFAULT_BAND_FREQS[(i * 2) % DEFAULT_BAND_FREQS.len()];
            let gf = Self::query_reg(
                &ch,
                &[regs.gain_freq, 0, 0, 0, CMD_READ, 0, 0, 0, 0, 0],
                600,
            );
            let qt = Self::query_reg(&ch, &[regs.q_type, 0, 0, 0, CMD_READ, 0, 0, 0, 0, 0], 600);
            match (gf, qt) {
                (Ok(d_gf), Ok(d_qt)) => {
                    bands.push(decode_kt_band(
                        i as u8,
                        &d_gf,
                        &d_qt,
                        spec.compensate_2x,
                        fallback,
                    ));
                }
                _ => {
                    bands_complete = false;
                    bands.push(default_peq_band(i as u8, fallback));
                }
            }
        }
        if !bands_complete {
            return Err(
                "KT Micro PEQ readback was incomplete; refusing to report a flat curve"
                    .to_string(),
            );
        }
        let mut extra_values = std::collections::BTreeMap::new();
        if spec.supports_digital_adc {
            if let Ok(data) = Self::query_reg(
                &ch,
                &[REG_DIGITAL_ADC, 0, 0, 0, CMD_READ, 0, 0, 0, 0, 0],
                500,
            ) {
                extra_values.insert(
                    "kt_adc_gain".to_string(),
                    decode_kt_adc_gain(data[6]),
                );
            }
        }

        Ok(HardwareState {
            firmware_version: None,
            peq_slot: SLOT_ENABLED,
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
            soft_dsp_extras: Default::default(),
        })
    }

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("KT Micro HID requires Windows".to_string())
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

            for (i, regs) in spec.band_regs.iter().enumerate() {
                let Some(band) = bands.get(i) else { break };
                let (pkt_gf, pkt_qt) =
                    build_kt_band_packets(*regs, band, spec.compensate_2x, spec.gain_max);
                ch.send_output_payload(REPORT_ID, &pkt_gf, 600)?;
                thread::sleep(Duration::from_millis(12));
                ch.send_output_payload(REPORT_ID, &pkt_qt, 600)?;
                thread::sleep(Duration::from_millis(12));
            }
            if spec.write_pregain {
                let g = global_gain_db.round().clamp(-12.0, 12.0) as i8;
                ch.send_output_payload(
                    REPORT_ID,
                    &[REG_PREGAIN, 0, 0, 0, CMD_WRITE, 0, g as u8, 0, 0, 0],
                    600,
                )?;
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, global_gain_db, bands);
            Err("KT Micro HID requires Windows".to_string())
        }
    }

    fn commit_peq_flash(&self, path: &str, _slot: u8, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let target = if enabled { SLOT_ENABLED } else { SLOT_DISABLED };
            // Must propagate: sending CMD_COMMIT after a failed slot write would persist the
            // wrong EQ slot state to EEPROM.
            ch.send_output_payload(
                REPORT_ID,
                &[REG_EQ_SLOT, 0, 0, 0, CMD_WRITE, 0, target, 0, 0, 0],
                600,
            )?;
            thread::sleep(Duration::from_millis(20));
            ch.send_output_payload(REPORT_ID, &[0, 0, 0, 0, CMD_COMMIT, 0, 0, 0, 0, 0], 600)?;
            thread::sleep(Duration::from_millis(250));
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, enabled);
            Err("KT Micro HID requires Windows".to_string())
        }
    }

    fn set_peq_enabled(&self, path: &str, _slot: u8, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let target = if enabled { SLOT_ENABLED } else { SLOT_DISABLED };
            ch.send_output_payload(
                REPORT_ID,
                &[REG_EQ_SLOT, 0, 0, 0, CMD_WRITE, 0, target, 0, 0, 0],
                600,
            )
        }
        #[cfg(not(windows))]
        {
            let _ = (path, enabled);
            Err("KT Micro HID requires Windows".to_string())
        }
    }

    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        if key != "kt_adc_gain" {
            return Err(format!("Unsupported KT Micro extra control: {key}"));
        }
        if !self.spec_for(path).supports_digital_adc {
            return Err("Digital ADC gain is not supported by this KT Micro model".to_string());
        }
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            ch.send_output_payload(
                REPORT_ID,
                &[
                    REG_DIGITAL_ADC,
                    0,
                    0,
                    0,
                    CMD_WRITE,
                    0,
                    encode_kt_adc_gain(value),
                    0,
                    0,
                    0,
                ],
                600,
            )?;
            thread::sleep(Duration::from_millis(20));
            ch.send_output_payload(
                REPORT_ID,
                &[0, 0, 0, 0, CMD_COMMIT, 0, 0, 0, 0, 0],
                600,
            )?;
            thread::sleep(Duration::from_millis(150));
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = value;
            Err("KT Micro HID requires Windows".to_string())
        }
    }
}

fn build_kt_band_packets(
    regs: KtBandRegs,
    band: &PeqBand,
    compensate_2x: bool,
    gain_max: f32,
) -> ([u8; 10], [u8; 10]) {
    let freq_val = if compensate_2x {
        band.freq / 2.0
    } else {
        band.freq
    };
    let freq_u16 = freq_val.round().clamp(10.0, 20000.0) as u16;
    let gain_i16 = if band.enabled {
        (band.gain.clamp(-12.0, gain_max) * 10.0).round() as i16
    } else {
        0i16
    };
    let q_u16 = (band.q.clamp(0.1, 16.0) * 1000.0).round() as u16;
    let ftype = match band.filter_type {
        FilterType::LSQ => 3u8,
        FilterType::HSQ => 4u8,
        _ => 0u8,
    };

    let [g_lo, g_hi] = gain_i16.to_le_bytes();
    let [f_lo, f_hi] = freq_u16.to_le_bytes();
    let [q_lo, q_hi] = q_u16.to_le_bytes();

    (
        [
            regs.gain_freq,
            0,
            0,
            0,
            CMD_WRITE,
            0,
            g_lo,
            g_hi,
            f_lo,
            f_hi,
        ],
        [regs.q_type, 0, 0, 0, CMD_WRITE, 0, q_lo, q_hi, ftype, 0],
    )
}

fn encode_kt_adc_gain(db: i32) -> u8 {
    (db.clamp(DIGITAL_ADC_MIN_DB, DIGITAL_ADC_MAX_DB) * 2) as i8 as u8
}

fn decode_kt_adc_gain(raw: u8) -> i32 {
    ((raw as i8) as i32 / 2).clamp(DIGITAL_ADC_MIN_DB, DIGITAL_ADC_MAX_DB)
}

fn decode_kt_band(
    index: u8,
    d_gf: &[u8; 10],
    d_qt: &[u8; 10],
    compensate_2x: bool,
    fallback_freq: f32,
) -> PeqBand {
    let gain = i16::from_le_bytes([d_gf[6], d_gf[7]]) as f32 / 10.0;
    let mut freq = u16::from_le_bytes([d_gf[8], d_gf[9]]) as f32;
    if compensate_2x {
        freq = if freq == 2013.0 { 4025.0 } else { freq * 2.0 };
    }
    let q = u16::from_le_bytes([d_qt[6], d_qt[7]]) as f32 / 1000.0;
    let filter_type = match d_qt[8] {
        3 => FilterType::LSQ,
        4 => FilterType::HSQ,
        _ => FilterType::PK,
    };
    if freq < 10.0 || q < 0.05 {
        return default_peq_band(index, fallback_freq);
    }
    PeqBand {
        index,
        enabled: true,
        filter_type,
        freq: freq.clamp(20.0, 20000.0),
        gain: gain.clamp(-12.0, 12.0),
        q: ((q * 100.0).round() / 100.0).clamp(0.1, 16.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ktmicro_packet_roundtrip_and_2x_comp() {
        let band = PeqBand {
            index: 1,
            enabled: true,
            filter_type: FilterType::LSQ,
            freq: 200.0,
            gain: -3.2,
            q: 0.71,
        };
        let (gf, qt) = build_kt_band_packets(REGS_CONSECUTIVE_26[1], &band, true, 12.0);
        assert_eq!(gf[0], 0x28);
        assert_eq!(qt[0], 0x29);
        assert_eq!(qt[8], 3);
        let decoded = decode_kt_band(1, &gf, &qt, true, 100.0);
        assert_eq!(decoded.freq, 200.0);
        assert!((decoded.gain + 3.2).abs() < 0.05);
        assert!((decoded.q - 0.71).abs() < 0.01);
        assert_eq!(decoded.filter_type, FilterType::LSQ);
    }

    #[test]
    fn ktmicro_2x_readback_preserves_4025hz() {
        let mut gf = [0u8; 10];
        gf[8..10].copy_from_slice(&2013u16.to_le_bytes());
        let mut qt = [0u8; 10];
        qt[6..8].copy_from_slice(&1000u16.to_le_bytes());
        let decoded = decode_kt_band(0, &gf, &qt, true, 100.0);
        assert_eq!(decoded.freq, 4025.0);
        let (packet_gf, _) = build_kt_band_packets(REGS_CONSECUTIVE_26[0], &decoded, true, 12.0);
        assert_eq!(u16::from_le_bytes([packet_gf[8], packet_gf[9]]), 2013);
    }

    #[test]
    fn tanchjim_kt02h20_2x_compensation_matches_apk_dsp_product_type() {
        let mk = |pid: u16, product: &str| HidDeviceInfo {
            path: format!("hid#{pid:04x}"),
            transport: crate::drivers::TransportKind::Hid,
            vid: KTMICRO_VID,
            pid,
            version: 0,
            manufacturer: Some("TANCHJIM".to_string()),
            product: Some(product.to_string()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0xFF00,
            usage: 0x01,
            input_report_len: 11,
            output_report_len: 11,
            feature_report_len: 0,
            input_report_ids: vec![REPORT_ID],
            output_report_ids: vec![REPORT_ID],
        };

        // ONE / ZERO / TANYA -> compensate_2x = true
        assert!(match_kt_spec(&mk(0x0111, "TANCHJIM-ONE")).compensate_2x);
        assert!(match_kt_spec(&mk(0x0111, "ONE DSP")).compensate_2x);
        assert!(match_kt_spec(&mk(0x0111, "TANCHJIM-ZERO")).compensate_2x);
        assert!(match_kt_spec(&mk(0x1113, "TANCHJIM-TANYA")).compensate_2x);
        assert!(match_kt_spec(&mk(0x0111, "TANCHJIM-ONE")).supports_digital_adc);

        // ZERO ULTIMA / BUNNY / FISSION / FOLA / ORIGIN AT / DSP S -> compensate_2x = false
        assert!(!match_kt_spec(&mk(0x0113, "TANCHJIM-ZERO ULTIMA")).compensate_2x);
        assert!(!match_kt_spec(&mk(0x1113, "TANCHJIM-ZERO ULTIMA")).compensate_2x);
        assert!(!match_kt_spec(&mk(0x1112, "TANCHJIM-BUNNY")).compensate_2x);
        assert!(!match_kt_spec(&mk(0x1119, "TANCHJIM-FISSION")).compensate_2x);
        assert!(match_kt_spec(&mk(0x1119, "TANCHJIM-FISSION")).supports_digital_adc);
        assert!(!match_kt_spec(&mk(0x1121, "TANCHJIM-FOLA")).compensate_2x);
        assert!(match_kt_spec(&mk(0x1121, "TANCHJIM-FOLA")).supports_digital_adc);
        assert!(!match_kt_spec(&mk(0x1124, "TANCHJIM-ORIGIN AT")).compensate_2x);
        assert!(!match_kt_spec(&mk(0x0111, "TANCHJIM-DSP S")).compensate_2x);

        // Moondrop Old Fashioned (0x35D8:0x0122) uses KT Micro protocol with -12..+3 dB
        let mut old_f = mk(MOONDROP_OLD_FASHIONED_PID, "Old Fashioned");
        old_f.vid = MOONDROP_VID;
        old_f.manufacturer = Some("MOONDROP".to_string());
        let drv = KtMicroDriver::new();
        let caps = drv
            .probe(&old_f)
            .expect("Old Fashioned should match KtMicroDriver");
        assert_eq!(caps.peq_bands, 5);
        assert_eq!(caps.peq_gain_min, -12.0);
        assert_eq!(caps.peq_gain_max, 3.0);
        assert!(caps.extra_controls.is_empty());

        let one_caps = drv
            .probe(&mk(0x0111, "TANCHJIM-ONE"))
            .expect("Tanchjim ONE should expose digital ADC gain");
        assert_eq!(one_caps.extra_controls.len(), 1);
        assert_eq!(one_caps.extra_controls[0].key, "kt_adc_gain");
        match &one_caps.extra_controls[0].kind {
            crate::model::ExtraControlKind::Slider {
                min,
                max,
                step,
                scale,
                unit,
            } => {
                assert_eq!(*min, -60);
                assert_eq!(*max, 12);
                assert_eq!(*step, 1);
                assert_eq!(*scale, 1.0);
                assert_eq!(unit, "dB");
            }
            _ => panic!("kt_adc_gain must be a slider"),
        }
    }

    #[test]
    fn ktmicro_digital_adc_gain_uses_half_db_register_steps() {
        for db in [-60, -15, -1, 0, 12, 30] {
            let encoded = encode_kt_adc_gain(db);
            assert_eq!(decode_kt_adc_gain(encoded), db.clamp(-60, 12));
        }
        assert_eq!(encode_kt_adc_gain(-60), 0x88);
        assert_eq!(encode_kt_adc_gain(12), 24);
        assert_eq!(decode_kt_adc_gain(0xF0), -8);
    }
}
