use std::thread;
use std::time::Duration;

use crate::drivers::{
    compensate_q_rbj_write, decompensate_q_rbj_read, DacDriver, HidDeviceInfo,
};
use crate::model::{
    default_peq_band, DriverCapabilities, FilterType, HardwareState, PeqBand, DEFAULT_BAND_FREQS,
};

/// Fosi Audio USB HID driver (e.g. Fosi Audio DS3).
/// Protocol uses 63-byte payloads with 0x77 header on Report ID 0x01 via HID Feature Reports + Output Reports.
const FOSI_VID: u16 = 0x152A;
const REPORT_ID: u8 = 0x01;
const HEADER: u8 = 0x77;
const CUSTOM_SLOT_1: u8 = 7;

const CMD_SET_EQ_MODE: u8 = 0x8A;
const CMD_SET_EQ_PARAMS: u8 = 0x8D;
const CMD_GET_EQ_PARAMS: u8 = 0x8E;
const CMD_INIT_MODE_COUNT: u8 = 0x91;
const CMD_SAVE_EQ_MODE: u8 = 0x92;
const CMD_SET_EQ_ENABLE: u8 = 0x9D;
const CMD_GET_EQ_ENABLE: u8 = 0x9E;

const FT_BYPASS: u8 = 0;
const FT_PEAKING: u8 = 2;
const FT_LOW_SHELF: u8 = 9;
const FT_HIGH_SHELF: u8 = 10;

pub struct FosiDriver;

impl FosiDriver {
    pub fn new() -> Self {
        Self
    }
}

impl DacDriver for FosiDriver {
    fn id(&self) -> &'static str {
        "fosi"
    }

    fn display_name(&self) -> &'static str {
        "Fosi Audio"
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if crate::drivers::is_standard_input_hid(hid) {
            return None;
        }
        if hid.vid != FOSI_VID || hid.pid == 0x88FA {
            return None;
        }
        let p = hid.product.as_deref().unwrap_or("").to_ascii_uppercase();
        if !p.contains("FOSI") && !p.contains("DS3") {
            return None;
        }
        if !hid.output_report_ids.contains(&REPORT_ID) && hid.feature_report_len < 22 {
            return None;
        }

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some("Fosi Audio HID (8B)".to_string()),
            peq_bands: 8,
            peq_gain_min: -12.0,
            peq_gain_max: 12.0,
            peq_q_max: None,
            filter_types: vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ],
            supports_ram_preview: false,
            has_peq_toggle: true,
            has_global_gain: false,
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
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;

        // Query EQ enable status (0x9E)
        let peq_enabled = {
            let mut req = [0u8; 63];
            req[0] = HEADER;
            req[1] = CMD_GET_EQ_ENABLE;
            let _ = ch.send_output_payload(REPORT_ID, &req, 600);
            ch.get_feature_report(REPORT_ID)
                .ok()
                .and_then(|raw| {
                    let b = normalize_fosi_report(&raw)?;
                    (b.len() >= 4 && b[1] == CMD_GET_EQ_ENABLE).then_some(b[2] == 1)
                })
                .unwrap_or(true)
        };

        // Select Custom 1 preset before reading bands
        let mut sel = [0u8; 63];
        sel[0] = HEADER;
        sel[1] = CMD_SET_EQ_MODE;
        sel[2] = CUSTOM_SLOT_1;
        let _ = ch.set_feature_payload(REPORT_ID, &sel);

        let mut bands = Vec::with_capacity(caps.peq_bands as usize);
        for i in 0..caps.peq_bands {
            let fallback = DEFAULT_BAND_FREQS[i as usize % DEFAULT_BAND_FREQS.len()];
            let mut req = [0u8; 63];
            req[0] = HEADER;
            req[1] = CMD_GET_EQ_PARAMS;
            req[2] = CUSTOM_SLOT_1;
            req[3] = i;
            if ch.set_feature_payload(REPORT_ID, &req).is_ok() {
                if let Ok(raw) = ch.get_feature_report(REPORT_ID) {
                    if let Some(band) = parse_fosi_band(&raw, i, fallback) {
                        bands.push(band);
                        thread::sleep(Duration::from_millis(15));
                        continue;
                    }
                }
            }
            bands.push(default_peq_band(i, fallback));
        }

        Ok(HardwareState {
            firmware_version: None,
            peq_slot: CUSTOM_SLOT_1,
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
        })
    }

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("Fosi HID requires Windows".to_string())
    }

    fn apply_peq_ram(
        &self,
        path: &str,
        slot: u8,
        _global_gain_db: f32,
        bands: &[PeqBand],
    ) -> Result<(), String> {
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let preset = if slot == 0 { CUSTOM_SLOT_1 } else { slot };

            let mut init = [0u8; 63];
            init[0] = HEADER;
            init[1] = CMD_INIT_MODE_COUNT;
            ch.set_feature_payload(REPORT_ID, &init)?;
            thread::sleep(Duration::from_millis(40));

            let mut mode = [0u8; 63];
            mode[0] = HEADER;
            mode[1] = CMD_SET_EQ_MODE;
            mode[2] = preset;
            ch.set_feature_payload(REPORT_ID, &mode)?;
            thread::sleep(Duration::from_millis(25));

            for (i, band) in bands.iter().take(8).enumerate() {
                let pkt = encode_fosi_band(preset, i as u8, band);
                ch.set_feature_payload(REPORT_ID, &pkt)?;
                thread::sleep(Duration::from_millis(18));

                // Per-band commit uses CMD_GET_EQ_PARAMS on output report
                let mut commit = [0u8; 63];
                commit[0] = HEADER;
                commit[1] = CMD_GET_EQ_PARAMS;
                commit[2] = preset;
                commit[3] = i as u8;
                ch.send_output_payload(REPORT_ID, &commit, 600)?;
                thread::sleep(Duration::from_millis(18));
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot, bands);
            Err("Fosi HID requires Windows".to_string())
        }
    }

    fn commit_peq_flash(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let preset = if slot == 0 { CUSTOM_SLOT_1 } else { slot };
            let mut save = [0u8; 63];
            save[0] = HEADER;
            save[1] = CMD_SAVE_EQ_MODE;
            save[2] = preset;
            ch.set_feature_payload(REPORT_ID, &save)?;
            thread::sleep(Duration::from_millis(40));
            drop(ch);
            self.set_peq_enabled(path, preset, enabled)
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot, enabled);
            Err("Fosi HID requires Windows".to_string())
        }
    }

    fn set_peq_enabled(&self, path: &str, slot: u8, enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let ch = crate::drivers::win_hid::HidChannel::open(path)?;
            let mut en = [0u8; 63];
            en[0] = HEADER;
            en[1] = CMD_SET_EQ_ENABLE;
            en[2] = if enabled { 1 } else { 0 };
            ch.send_output_payload(REPORT_ID, &en, 600)?;
            thread::sleep(Duration::from_millis(25));
            if enabled {
                let mut mode = [0u8; 63];
                mode[0] = HEADER;
                mode[1] = CMD_SET_EQ_MODE;
                mode[2] = if slot == 0 { CUSTOM_SLOT_1 } else { slot };
                let _ = ch.set_feature_payload(REPORT_ID, &mode);
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (path, slot, enabled);
            Err("Fosi HID requires Windows".to_string())
        }
    }
}

fn normalize_fosi_report(raw: &[u8]) -> Option<&[u8]> {
    if raw.len() >= 2 && raw[0] == REPORT_ID && raw[1] == HEADER {
        Some(&raw[1..])
    } else if raw.first() == Some(&HEADER) {
        Some(raw)
    } else {
        None
    }
}

pub fn encode_fosi_band(preset: u8, index: u8, band: &PeqBand) -> [u8; 63] {
    let mut pkt = [0u8; 63];
    pkt[0] = HEADER;
    pkt[1] = CMD_SET_EQ_PARAMS;
    pkt[2] = preset;
    pkt[3] = index;
    if !band.enabled {
        pkt[4] = FT_PEAKING;
        pkt[5..9].copy_from_slice(&1000.0_f32.to_le_bytes());
        pkt[9..13].copy_from_slice(&1.0_f32.to_le_bytes());
        pkt[13..17].copy_from_slice(&0.0_f32.to_le_bytes());
        pkt[17..21].copy_from_slice(&0.0_f32.to_le_bytes());
        return pkt;
    }

    let gain = band.gain.clamp(-12.0, 12.0);
    let freq = band.freq.clamp(20.0, 20000.0);
    let q = compensate_q_rbj_write(band.q, gain, band.filter_type, 0.1, 10.0);
    pkt[4] = match band.filter_type {
        FilterType::LSQ => FT_LOW_SHELF,
        FilterType::HSQ => FT_HIGH_SHELF,
        _ => FT_PEAKING,
    };
    pkt[5..9].copy_from_slice(&freq.to_le_bytes());
    pkt[9..13].copy_from_slice(&q.to_le_bytes());
    pkt[13..17].copy_from_slice(&0.0_f32.to_le_bytes());
    pkt[17..21].copy_from_slice(&gain.to_le_bytes());
    pkt
}

pub fn parse_fosi_band(raw: &[u8], expected_idx: u8, fallback_freq: f32) -> Option<PeqBand> {
    let body = normalize_fosi_report(raw)?;
    if body.len() < 21 || body[3] != expected_idx {
        return None;
    }
    let ftype_code = body[4];
    let freq = f32::from_le_bytes([body[5], body[6], body[7], body[8]]);
    let q_stored = f32::from_le_bytes([body[9], body[10], body[11], body[12]]);
    let gain = f32::from_le_bytes([body[17], body[18], body[19], body[20]]);
    let filter_type = match ftype_code {
        FT_LOW_SHELF => FilterType::LSQ,
        FT_HIGH_SHELF => FilterType::HSQ,
        _ => FilterType::PK,
    };

    if ftype_code == FT_BYPASS || !freq.is_finite() || freq < 10.0 {
        return Some(default_peq_band(expected_idx, fallback_freq));
    }
    let q = decompensate_q_rbj_read(q_stored.clamp(0.1, 16.0), gain, filter_type);
    Some(PeqBand {
        index: expected_idx,
        enabled: true,
        filter_type,
        freq: freq.clamp(20.0, 20000.0),
        gain: gain.clamp(-12.0, 12.0),
        q: q.clamp(0.1, 16.0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fosi_float32_band_roundtrip() {
        let band = PeqBand {
            index: 3,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 1000.0,
            gain: 6.0,
            q: 1.5,
        };
        let pkt = encode_fosi_band(CUSTOM_SLOT_1, 3, &band);
        let mut raw = vec![REPORT_ID];
        raw.extend_from_slice(&pkt);
        let parsed = parse_fosi_band(&raw, 3, 1000.0).unwrap();
        assert_eq!(parsed.freq, 1000.0);
        assert!((parsed.gain - 6.0).abs() < 0.01);
        assert!((parsed.q - 1.5).abs() < 0.02);
    }
}
