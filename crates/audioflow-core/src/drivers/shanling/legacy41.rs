use super::*;

// ── Shanling Legacy41 HID Driver (UA6 / UA6 II / UA7 / ONIX Beta XI2 / UA1 II) ───────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Legacy41Model {
    Ua6,
    Ua6II,
    Ua7,
    OnixXi2,
    Ua1II,
}

impl Legacy41Model {
    pub fn from_vid_pid(vid: u16, pid: u16) -> Option<Self> {
        match (vid, pid) {
            (0x20B1, 0x303A) => Some(Self::Ua6),
            (0x20B1, 0x3039) => Some(Self::Ua6II),
            (0x20B1, 0x3021) => Some(Self::Ua7),
            (0x26B6, 0x60C1) => Some(Self::OnixXi2),
            (0x20B1, 0x3033) => Some(Self::Ua1II),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ua6 => "Shanling UA6 (HID 41B · HW · Beta)",
            Self::Ua6II => "Shanling UA6 II (HID 41B · HW · Beta)",
            Self::Ua7 => "Shanling UA7 (HID 41B · HW · Beta)",
            Self::OnixXi2 => "ONIX Beta XI2 (HID 41B · HW · Beta)",
            Self::Ua1II => "Shanling UA1 II (HID 41B · HW · Beta)",
        }
    }

    /// True if model supports `cmd=10` (UA6/UA6 II Dual/Single DAC) or `cmd=11` (UA7/XI2 Tube/Transistor).
    pub fn has_work_mode(self) -> bool {
        !matches!(self, Self::Ua1II)
    }

    /// Command byte for `dac_work_mode` (`10` = Dual/Single DAC on UA6/II; `11` = Transistor/Tube on UA7/XI2).
    pub fn work_mode_cmd(self) -> Option<u8> {
        match self {
            Self::Ua6 | Self::Ua6II => Some(10),
            Self::Ua7 | Self::OnixXi2 => Some(11),
            Self::Ua1II => None,
        }
    }

    pub fn has_dre(self) -> bool {
        matches!(self, Self::Ua7 | Self::OnixXi2)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Legacy41Group3 {
    pub work_mode: Option<DacWorkMode>,
    pub dre_enabled: Option<bool>,
}

/// Parses Legacy41 `sendCommand(255, 3)` reply (`pkt[3] == 0x23`):
/// - UA6: `pkt[5] > 0` => Dual DAC (`ClassH`), else Single (`ClassAB`)
/// - UA6 II: `pkt[4] > 0` => Dual DAC (`ClassH`), else Single (`ClassAB`)
/// - UA7 / ONIX XI2: `pkt[6] == 1` => Transistor (`ClassH`), `0` => Tube (`ClassAB`); `pkt[7] == 1` => DRE ON
pub fn parse_legacy41_group3(pkt: &[u8], model: Legacy41Model) -> Option<Legacy41Group3> {
    if !matches!(
        demux_in_packet(pkt),
        Some(ShanlingInPacket::ParamGroup { group: 3 })
    ) {
        return None;
    }
    match model {
        Legacy41Model::Ua6 => Some(Legacy41Group3 {
            work_mode: Some(if pkt[5] > 0 {
                DacWorkMode::ClassH
            } else {
                DacWorkMode::ClassAB
            }),
            dre_enabled: None,
        }),
        Legacy41Model::Ua6II => Some(Legacy41Group3 {
            work_mode: Some(if pkt[4] > 0 {
                DacWorkMode::ClassH
            } else {
                DacWorkMode::ClassAB
            }),
            dre_enabled: None,
        }),
        Legacy41Model::Ua7 | Legacy41Model::OnixXi2 => Some(Legacy41Group3 {
            work_mode: Some(if pkt[6] == 1 {
                DacWorkMode::ClassH
            } else {
                DacWorkMode::ClassAB
            }),
            dre_enabled: Some(pkt[7] == 1),
        }),
        Legacy41Model::Ua1II => Some(Legacy41Group3 {
            work_mode: None,
            dre_enabled: None,
        }),
    }
}

pub struct ShanlingLegacy41Driver {
    models: Mutex<HashMap<String, Legacy41Model>>,
}

impl ShanlingLegacy41Driver {
    pub fn new() -> Self {
        Self {
            models: Mutex::new(HashMap::new()),
        }
    }

    fn model_for(&self, path: &str) -> Legacy41Model {
        lock_unpoison(&self.models)
            .get(&path.to_ascii_lowercase())
            .copied()
            .unwrap_or(Legacy41Model::Ua6)
    }

    #[cfg(windows)]
    fn write_cmd(ch: &crate::drivers::win_hid::HidChannel, cmd: u8, val: u8) -> Result<(), String> {
        let frame = build_param_frame_variant(cmd, val, ParamVariant::Legacy41);
        let len = ch.output_len.max(PARAM_FRAME_LEN);
        let mut buf = vec![0u8; len];
        buf[..PARAM_FRAME_LEN].copy_from_slice(&frame);
        ch.write_report(&buf, 300)
    }

    #[cfg(windows)]
    fn query_group(
        ch: &crate::drivers::win_hid::HidChannel,
        group: u8,
        timeout: Duration,
    ) -> Result<Vec<u8>, String> {
        Self::write_cmd(ch, PARAM_CMD_READ, group)?;
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(15, 80) as u32;
            match ch.read_input_vec(rem) {
                Ok(pkt) => {
                    if matches!(demux_in_packet(&pkt), Some(ShanlingInPacket::ParamGroup { group: g }) if g == group)
                    {
                        return Ok(pkt);
                    }
                }
                Err(_) => continue,
            }
        }
        Err(format!(
            "Timeout waiting for Shanling Legacy41 group {group}"
        ))
    }
}

impl Default for ShanlingLegacy41Driver {
    fn default() -> Self {
        Self::new()
    }
}

impl DacDriver for ShanlingLegacy41Driver {
    fn id(&self) -> &'static str {
        "shanling_legacy41"
    }

    fn display_name(&self) -> &'static str {
        "Shanling / ONIX (HID 41B)"
    }

    fn probe(&self, hid: &HidDeviceInfo) -> Option<DriverCapabilities> {
        if matches!(hid.usage_page, 0x0001 | 0x000C) {
            return None;
        }
        let model = Legacy41Model::from_vid_pid(hid.vid, hid.pid)?;
        if hid.output_report_len > 0 && hid.output_report_len < PARAM_FRAME_LEN as u16 {
            return None;
        }
        if !hid.output_report_ids.is_empty() && !hid.output_report_ids.contains(&REPORT_ID_OUT) {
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
            has_medium_gain: false,
            has_dac_filter: true,
            dac_filters: standard_5filters(),
            has_dac_work_mode: model.has_work_mode(),
            dac_work_mode_labels: match model {
                Legacy41Model::Ua6 | Legacy41Model::Ua6II => {
                    Some(WorkModeLabels::new("workModeSingleDac", "workModeDualDac"))
                }
                Legacy41Model::Ua7 | Legacy41Model::OnixXi2 => {
                    Some(WorkModeLabels::new("workModeTube", "workModeTransistor"))
                }
                Legacy41Model::Ua1II => None,
            },
            has_dac_balance: true,
            balance_max: Some(12),
            has_mic_gain: false,
            has_led_switch: false,
            has_dre_switch: model.has_dre(),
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

        let firmware_version = Self::query_group(&ch, 0, Duration::from_millis(300))
            .ok()
            .filter(|p| p.len() >= 7)
            .map(|p| format!("V{}.{}.{}", p[4], p[5], p[6]));

        let g1 = Self::query_group(&ch, 1, Duration::from_millis(400))?;
        let hw_volume = g1[4].min(100);
        let gain_mode = Some(if g1[5] > 0 {
            GainMode::High
        } else {
            GainMode::Low
        });
        let dac_filter = Some(decode_standard_5filter(g1[6]));
        let dac_balance = Some((g1[7] as i8).clamp(-12, 12));

        let (dac_work_mode, dre_enabled) = if model.has_work_mode() || model.has_dre() {
            Self::query_group(&ch, 3, Duration::from_millis(300))
                .ok()
                .and_then(|p| parse_legacy41_group3(&p, model))
                .map(|g3| (g3.work_mode, g3.dre_enabled))
                .unwrap_or((None, None))
        } else {
            (None, None)
        };

        let mut extra_values = BTreeMap::new();
        extra_values.insert("hw_volume".to_string(), i32::from(hw_volume));

        Ok(HardwareState {
            firmware_version,
            peq_slot: 0,
            peq_enabled: false,
            global_gain_db: 0.0,
            bands: Vec::new(),
            gain_mode,
            dac_filter,
            dac_work_mode,
            dac_balance,
            mic_gain_db: None,
            led_enabled: None,
            dre_enabled,
            depop_enabled: None,
            extra_values,
            dual_channel_peq: false,
            bands_right: Vec::new(),
            soft_dsp_extras: Default::default(),
        })
    }

    #[cfg(not(windows))]
    fn read_state(&self, _path: &str, _caps: &DriverCapabilities) -> Result<HardwareState, String> {
        Err("Shanling Legacy41 HID requires Windows".to_string())
    }

    fn apply_peq_ram(&self, _path: &str, _slot: u8, _g: f32, _b: &[PeqBand]) -> Result<(), String> {
        Err("This Shanling DAC does not support hardware PEQ".to_string())
    }

    fn commit_peq_flash(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("This Shanling DAC does not support hardware PEQ".to_string())
    }

    fn set_peq_enabled(&self, _path: &str, _slot: u8, _enabled: bool) -> Result<(), String> {
        Err("This Shanling DAC does not support hardware PEQ".to_string())
    }

    #[cfg(windows)]
    fn set_gain_mode(&self, path: &str, mode: GainMode) -> Result<(), String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_cmd(
            &ch,
            PARAM_CMD_GAIN,
            if mode == GainMode::High { 1 } else { 0 },
        )
    }

    #[cfg(windows)]
    fn set_dac_filter(&self, path: &str, filter: DacFilter) -> Result<(), String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_cmd(&ch, PARAM_CMD_FILTER, encode_standard_5filter(filter))
    }

    #[cfg(windows)]
    fn set_dac_work_mode(&self, path: &str, mode: DacWorkMode) -> Result<(), String> {
        let model = self.model_for(path);
        let cmd = model
            .work_mode_cmd()
            .ok_or_else(|| "DAC work mode not supported by this model".to_string())?;
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_cmd(&ch, cmd, if mode == DacWorkMode::ClassH { 1 } else { 0 })
    }

    #[cfg(windows)]
    fn set_dac_balance(&self, path: &str, balance: i8) -> Result<(), String> {
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_cmd(&ch, PARAM_CMD_BALANCE, balance.clamp(-12, 12) as u8)
    }

    #[cfg(windows)]
    fn set_dre_enabled(&self, path: &str, enabled: bool) -> Result<(), String> {
        let model = self.model_for(path);
        if !model.has_dre() {
            return Err("DRE switch is not supported by this model".to_string());
        }
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_cmd(&ch, 21, if enabled { 1 } else { 0 })
    }

    #[cfg(windows)]
    fn set_extra_control(&self, path: &str, key: &str, value: i32) -> Result<(), String> {
        if key != "hw_volume" {
            return Err(format!(
                "Unsupported Shanling Legacy41 extra control: {key}"
            ));
        }
        let ch = crate::drivers::win_hid::HidChannel::open(path)?;
        Self::write_cmd(&ch, PARAM_CMD_VOLUME, value.clamp(0, 100) as u8)
    }
}
