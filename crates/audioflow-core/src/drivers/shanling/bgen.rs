use super::*;

// ── Shanling B-Gen HID Driver (EH3 / H0 / H2 / H5 / H7 / ONIX XP1 / XP10) ────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BGenModel {
    Eh3,
    H0,
    H2,
    H5,
    H7,
    OnixXp1,
    OnixXp10,
}

impl BGenModel {
    pub fn from_vid_pid_product(vid: u16, pid: u16, product: &str) -> Option<Self> {
        if vid != SHANLING_XMOS_VID || pid != SHANLING_SHARED_PID {
            return None;
        }
        let lc = product.trim().to_ascii_lowercase();
        if lc.starts_with("shanling eh3") {
            Some(Self::Eh3)
        } else if lc.starts_with("shanling h0") {
            Some(Self::H0)
        } else if lc.starts_with("shanling h2") {
            Some(Self::H2)
        } else if lc.starts_with("shanling h5") {
            Some(Self::H5)
        } else if lc.starts_with("shanling h7") {
            Some(Self::H7)
        } else if lc.starts_with("onix xp10") {
            Some(Self::OnixXp10)
        } else if lc.starts_with("onix xp1") {
            Some(Self::OnixXp1)
        } else {
            None
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Eh3 => "Shanling EH3 (C7 A3 HID · HW · Beta)",
            Self::H0 => "Shanling H0 (C7 A3 HID · HW · Beta)",
            Self::H2 => "Shanling H2 (C7 A3 HID · HW · Beta)",
            Self::H5 => "Shanling H5 (C7 A3 HID · HW · Beta)",
            Self::H7 => "Shanling H7 (C7 A3 HID · HW · Beta)",
            Self::OnixXp1 => "ONIX XP1 (C7 A3 HID · HW · Beta)",
            Self::OnixXp10 => "ONIX XP10 (C7 A3 HID · HW · Beta)",
        }
    }

    pub fn has_medium_gain(self) -> bool {
        !matches!(self, Self::H2)
    }
}

pub struct ShanlingBGenDriver {
    models: Mutex<HashMap<String, BGenModel>>,
}

impl ShanlingBGenDriver {
    pub fn new() -> Self {
        Self {
            models: Mutex::new(HashMap::new()),
        }
    }

    fn model_for(&self, path: &str) -> BGenModel {
        lock_unpoison(&self.models)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or(BGenModel::Eh3)
    }

    #[cfg(windows)]
    fn write_bgen(ch: &crate::drivers::win_hid::HidChannel, frame: [u8; 8]) -> Result<(), String> {
        ch.send_output_payload(0x00, &frame, 300)
    }
}

impl Default for ShanlingBGenDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl DacDriver for ShanlingBGenDriver {
    fn id(&self) -> &'static str {
        "shanling_bgen"
    }

    fn display_name(&self) -> &'static str {
        "Shanling / ONIX B-Gen (HID C7 A3)"
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if matches!(hid.usage_page, 0x0001 | 0x000C) {
            return None;
        }
        let product = hid.product.as_deref()?;
        let model = BGenModel::from_vid_pid_product(hid.vid, hid.pid, product)?;
        if hid.output_report_len > 0 && hid.output_report_len < 8 {
            return None;
        }

        lock_unpoison(&self.models).insert(hid.path.to_ascii_lowercase(), model);

        Some(DriverCapabilities {
            driver_id: self.id().to_string(),
            driver_name: self.display_name().to_string(),
            scheme_label: Some(model.label().to_string()),
            peq_bands: 0,
            peq_gain_min: 0.0,
            peq_gain_max: 0.0,
            peq_q_max: None,
            shelf_q_is_slope: false,
            peq_uses_soft_eq: false,
            filter_types: Vec::new(),
            supports_ram_preview: false,
            has_peq_toggle: false,
            has_global_gain: false,
            global_gain_range_db: None,
            has_gain_mode: true,
            has_medium_gain: model.has_medium_gain(),
            has_dac_filter: true,
            dac_filters: standard_5filters(),
            has_dac_work_mode: false,
            dac_work_mode_labels: None,
            has_dac_balance: true,
            balance_max: Some(12),
            has_mic_gain: false,
            has_led_switch: false,
            has_dre_switch: false,
            has_depop_switch: false,
            peq_slots: Vec::new(),
            extra_controls: vec![ExtraControlSpec::hw_volume(0, 100, 1, 1.0, "")],
            is_software_eq: false,
            write_only: false,
            instant_commit: true,
            ..Default::default()
        })
    }

    #[cfg(windows)]
    fn read_state(&self, path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        let model = self.model_for(path);
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;

        Self::write_bgen(&ch, build_bgen_query(BGEN_CMD_QUERY_G1))?;
        let deadline = Instant::now() + Duration::from_millis(400);
        let mut g1 = None;
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(15, 80) as u32;
            match ch.read_input_vec(rem) {
                Ok(pkt) => {
                    if let Some(parsed) = parse_bgen_group1(&pkt) {
                        g1 = Some(parsed);
                        break;
                    }
                }
                Err(_) => continue,
            }
        }
        let g1 = g1.ok_or_else(|| "Timeout waiting for Shanling B-Gen C7 F0 reply".to_string())?;
        let gain_mode = if model.has_medium_gain() {
            decode_shanling_gain(g1.gain_raw)
        } else if g1.gain_raw > 0 {
            GainMode::High
        } else {
            GainMode::Low
        };

        let mut extra_values = BTreeMap::new();
        extra_values.insert("hw_volume".to_string(), i32::from(g1.volume.min(100)));

        Ok(HardwareState {
            firmware_version: None,
            peq_slot: 0,
            peq_enabled: false,
            global_gain_db: 0.0,
            bands: Vec::new(),
            gain_mode: Some(gain_mode),
            dac_filter: Some(decode_standard_5filter(g1.filter_idx)),
            dac_work_mode: None,
            dac_balance: Some(g1.balance),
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
        Err("Shanling B-Gen HID requires Windows".to_string())
    }

    fn apply_peq_ram(&self, _path: &str, _slot: u8, _g: f32, _b: &[PeqBand]) -> Result<(), String> {
        Err("This Shanling B-Gen DAC does not support hardware PEQ".to_string())
    }

    fn commit_peq_flash(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("This Shanling B-Gen DAC does not support hardware PEQ".to_string())
    }

    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("This Shanling B-Gen DAC does not support hardware PEQ".to_string())
    }

    #[cfg(windows)]
    fn set_gain_mode(&self, path: &str, mode: GainMode) -> Result<(), String> {
        let model = self.model_for(path);
        let val = if model.has_medium_gain() {
            encode_shanling_gain(mode)
        } else if mode == GainMode::High {
            1
        } else {
            0
        };
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_bgen(&ch, build_bgen_write(BGEN_CMD_GAIN, val))
    }

    #[cfg(windows)]
    fn set_dac_filter(&self, path: &str, filter: DacFilter) -> Result<(), String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_bgen(
            &ch,
            build_bgen_write(BGEN_CMD_FILTER, encode_standard_5filter(filter)),
        )
    }

    #[cfg(windows)]
    fn set_dac_balance(&self, path: &str, balance: i8) -> Result<(), String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_bgen(&ch, build_bgen_balance(balance))
    }

    #[cfg(windows)]
    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        if key != "hw_volume" {
            return Err(format!("Unsupported Shanling B-Gen extra control: {key}"));
        }
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_bgen(
            &ch,
            build_bgen_write(BGEN_CMD_VOLUME, value.clamp(0, 100) as u8),
        )
    }
}
