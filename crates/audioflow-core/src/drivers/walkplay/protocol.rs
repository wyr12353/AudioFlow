use super::*;

/// iBasso Family A (DC04 Ultra / Macchiato) Report 0x4B section packet builders (verified from ibasso_uac.js).
pub fn build_ibasso_a_read(cmd: u8, section: u8) -> [u8; 5] {
    [READ, 63, 8, cmd, section]
}

pub fn build_ibasso_a_sec10(volume: u8) -> [u8; 7] {
    let v = volume.min(100);
    [WRITE, 63, 8, 1, 16, v, v]
}

pub fn build_ibasso_a_sec20(filter: u8, eq_index: u8, dre_status: u8) -> [u8; 8] {
    [WRITE, 63, 8, 17, 32, filter, eq_index, dre_status]
}

/// iBasso D18 (`D18DeviceController`): section `0x20` omits DRE (byte 8 is always 0).
pub fn build_ibasso_d18_sec20(filter: u8, eq_index: u8) -> [u8; 8] {
    [WRITE, 63, 8, 17, 32, filter, eq_index, 0]
}

pub fn build_ibasso_a_sec30(spdif_mode: u8, balance_raw: u8, gain: u8) -> [u8; 8] {
    [WRITE, 63, 8, 25, 48, spdif_mode, balance_raw, gain]
}

/// iBasso D18 (`D18DeviceController`): section `0x30` carries dual gain (`dac_gain` at byte 8,
/// 3-level AMP `gain` at byte 9) and sets byte 6 to 0 (no S/PDIF).
pub fn build_ibasso_d18_sec30(balance_raw: u8, dac_gain: u8, gain: u8) -> [u8; 9] {
    [WRITE, 63, 8, 25, 48, 0, balance_raw, dac_gain, gain]
}

pub fn build_ibasso_a_sec50(
    uac_version: u8,
    amp_mode: u8,
    mic_mode: u8,
    theme: u8,
    brightness: u8,
) -> [u8; 10] {
    [
        WRITE,
        63,
        8,
        33,
        80,
        uac_version,
        amp_mode,
        mic_mode,
        theme,
        brightness,
    ]
}

/// iBasso D18 (`D18DeviceController`): section `0x50` writes `[uac, amp_mode, mic_mode, theme]`.
pub fn build_ibasso_d18_sec50(
    uac_version: u8,
    amp_mode: u8,
    mic_mode: u8,
    theme: u8,
) -> [u8; 9] {
    [WRITE, 63, 8, 33, 80, uac_version, amp_mode, mic_mode, theme]
}

pub fn encode_ibasso_a_balance(balance: i8) -> u8 {
    (balance.clamp(-IBASSO_A_BALANCE_CENTER, IBASSO_A_BALANCE_CENTER) + IBASSO_A_BALANCE_CENTER)
        as u8
}

pub fn decode_ibasso_a_balance(raw: u8) -> i8 {
    (raw.min(6) as i8) - IBASSO_A_BALANCE_CENTER
}

/// iBasso D18 (`D18Fragment`): L/R balance range is `-10..=+10`, encoded as `balance + 10` (`0..=20`).
pub fn encode_ibasso_d18_balance(balance: i8) -> u8 {
    (balance.clamp(-IBASSO_D18_BALANCE_CENTER, IBASSO_D18_BALANCE_CENTER)
        + IBASSO_D18_BALANCE_CENTER) as u8
}

pub fn decode_ibasso_d18_balance(raw: u8) -> i8 {
    (raw.min((IBASSO_D18_BALANCE_CENTER * 2) as u8) as i8) - IBASSO_D18_BALANCE_CENTER
}

pub fn encode_ibasso_a_amp_mode(mode: DacWorkMode) -> u8 {
    match mode {
        DacWorkMode::ClassH => 0,
        DacWorkMode::ClassAB => 1,
    }
}

pub fn decode_ibasso_a_amp_mode(raw: u8) -> DacWorkMode {
    if raw == 1 {
        DacWorkMode::ClassAB
    } else {
        DacWorkMode::ClassH
    }
}

/// Encodes Tanchjim SPACE `CMD_DRE (0x32)` byte (`Space2Command.setDreEnableCommand`):
/// reverse logic — `0x00 = ON`, `0x01 = OFF`.
pub(super) fn encode_dre_enabled(enabled: bool) -> u8 {
    if enabled {
        0x00
    } else {
        0x01
    }
}

/// Decodes Tanchjim SPACE `CMD_DRE (0x32)` response byte (`Space2Command.getDreEnable`):
/// `0x00 = ON`, `0x01 = OFF`.
pub(super) fn decode_dre_enabled(byte: u8) -> bool {
    byte == 0x00
}

pub(super) fn device_volume_command(is_space: bool) -> u8 {
    if is_space {
        CMD_SPACE_VOLUME
    } else {
        CMD_DEVICE_VOLUME
    }
}

pub(super) fn device_volume_max(is_space: bool) -> i32 {
    if is_space {
        100
    } else {
        60
    }
}

/// Encodes `CMD_DAC_WORK_MODE (0x1D)` byte.
/// - TANCHJIM SPACE II/PRO/PRO AT (`Space2Command.dacOutputModeSettingCommand`): `0 = Class AB, 1 = Class H`
/// - Generic WalkPlay (`peq.szwalkplay.com` / TP35 Pro): `0 = Class H, 1 = Class AB`
pub(super) fn encode_dac_work_mode(mode: DacWorkMode, is_space: bool) -> u8 {
    match (is_space, mode) {
        (true, DacWorkMode::ClassAB) | (false, DacWorkMode::ClassH) => 0,
        (true, DacWorkMode::ClassH) | (false, DacWorkMode::ClassAB) => 1,
    }
}

/// Decodes `CMD_DAC_WORK_MODE (0x1D)` response byte (`rx[4]`).
pub(super) fn decode_dac_work_mode(byte: u8, is_space: bool) -> DacWorkMode {
    if is_space {
        if byte == 1 {
            DacWorkMode::ClassH
        } else {
            DacWorkMode::ClassAB
        }
    } else if byte == 1 {
        DacWorkMode::ClassAB
    } else {
        DacWorkMode::ClassH
    }
}

#[derive(Clone, Copy)]
pub(super) enum EqReadbackMode {
    Tanchjim,
    WalkPlay,
}

pub(super) struct EqReadback {
    pub(super) peq_enabled: bool,
    pub(super) global_gain_db: f32,
    pub(super) bands: Vec<PeqBand>,
    pub(super) still_muted: bool,
    pub(super) new_cache: Option<(f32, Vec<PeqBand>)>,
}

/// True when the bands alone produce a flat response (all disabled, or only
/// zero-gain peak/shelf filters). A flat curve needs no preamp attenuation, so
/// legacy entries/hardware that still carry a negative preamp next to flat
/// bands are stale and get healed.
pub(super) fn curve_is_flat_for_preamp(bands: &[PeqBand]) -> bool {
    bands.iter().all(|b| {
        !b.enabled
            || (matches!(
                b.filter_type,
                FilterType::PK | FilterType::LSQ | FilterType::HSQ
            ) && b.gain.abs() < 0.05)
    })
}

pub(super) fn sanitize_cached_preamp(gain_db: f32, bands: &[PeqBand]) -> f32 {
    if curve_is_flat_for_preamp(bands) {
        0.0
    } else {
        gain_db
    }
}

/// Preamp to report when the hardware reads back flat bands. The hardware
/// preamp alone cannot distinguish a stale legacy cut from a deliberate manual
/// preamp on a flat curve, so trust the cached flat entry (0 after legacy
/// healing, or the user's manual value) and fall back to 0 dB.
pub(super) fn flat_bands_readback_gain(cached: Option<&(f32, Vec<PeqBand>)>) -> f32 {
    match cached {
        Some((cached_gain, cached_bands)) if curve_is_flat_for_preamp(cached_bands) => *cached_gain,
        _ => 0.0,
    }
}

/// Reconciles hardware EQ readback with AudioFlow's curve-level mute state.
/// This function is pure: a readback must never write DAC gain or Flash state.
pub(super) fn reconcile_eq_readback(
    mode: EqReadbackMode,
    was_muted: bool,
    cached: Option<(f32, Vec<PeqBand>)>,
    hw_slot_enabled: bool,
    read_gain_db: f32,
    read_bands: Vec<PeqBand>,
) -> EqReadback {
    let read_flat = curve_is_flat_for_preamp(&read_bands);
    if !read_flat {
        let new_cache = if read_bands.iter().any(|b| b.enabled) {
            Some((read_gain_db, read_bands.clone()))
        } else {
            None
        };
        return EqReadback {
            peq_enabled: true,
            global_gain_db: read_gain_db,
            bands: read_bands,
            still_muted: false,
            new_cache,
        };
    }

    let gain_db = flat_bands_readback_gain(cached.as_ref());
    if was_muted {
        let (global_gain_db, bands) = cached.unwrap_or((gain_db, read_bands));
        return EqReadback {
            peq_enabled: false,
            global_gain_db,
            bands,
            still_muted: true,
            new_cache: None,
        };
    }

    let cached_was_flat = cached
        .as_ref()
        .is_some_and(|(_, bands)| curve_is_flat_for_preamp(bands));
    if matches!(mode, EqReadbackMode::Tanchjim) && cached_was_flat {
        return EqReadback {
            peq_enabled: true,
            global_gain_db: gain_db,
            bands: read_bands,
            still_muted: false,
            new_cache: None,
        };
    }

    let new_cache = if read_bands.iter().any(|b| b.enabled) {
        Some((gain_db, read_bands.clone()))
    } else {
        None
    };
    let enabled = matches!(mode, EqReadbackMode::WalkPlay) && hw_slot_enabled;
    EqReadback {
        peq_enabled: enabled,
        global_gain_db: gain_db,
        bands: read_bands,
        still_muted: !enabled,
        new_cache,
    }
}

pub fn encode_dac_filter(f: DacFilter) -> u8 {
    match f {
        DacFilter::FastLL => 1,
        DacFilter::FastPC => 2,
        DacFilter::SlowLL => 3,
        DacFilter::SlowPC => 4,
        DacFilter::NonOS => 5,
    }
}

pub fn decode_dac_filter(b: u8) -> Option<DacFilter> {
    match b {
        1 => Some(DacFilter::FastLL),
        2 => Some(DacFilter::FastPC),
        3 => Some(DacFilter::SlowLL),
        4 => Some(DacFilter::SlowPC),
        5 => Some(DacFilter::NonOS),
        _ => None,
    }
}

pub fn encode_filter_type(t: FilterType) -> u8 {
    match t {
        FilterType::LSQ => 1,
        FilterType::PK => 2,
        FilterType::HSQ => 3,
        FilterType::LP => 4,
        FilterType::HP => 5,
    }
}

pub(super) fn filter_types_for_scheme(scheme: Option<u8>, allow_lp_hp: bool) -> Vec<FilterType> {
    match scheme {
        Some(10) | Some(20) | Some(21) => vec![FilterType::PK],
        Some(11) => vec![
            FilterType::PK,
            FilterType::LSQ,
            FilterType::LP,
            FilterType::HP,
        ],
        Some(16) if allow_lp_hp => vec![
            FilterType::PK,
            FilterType::LSQ,
            FilterType::HSQ,
            FilterType::LP,
            FilterType::HP,
        ],
        Some(13) | Some(15) | Some(16) | Some(17) | Some(18) | Some(19) => {
            vec![FilterType::PK, FilterType::LSQ, FilterType::HSQ]
        }
        _ => vec![
            FilterType::PK,
            FilterType::LSQ,
            FilterType::HSQ,
            FilterType::LP,
            FilterType::HP,
        ],
    }
}

pub(super) fn constrain_model_filter_type(
    pk_only: bool,
    scheme: Option<u8>,
    allow_lp_hp: bool,
    t: FilterType,
) -> FilterType {
    if pk_only {
        FilterType::PK
    } else if filter_types_for_scheme(scheme, allow_lp_hp).contains(&t) {
        t
    } else {
        FilterType::PK
    }
}

pub fn decode_filter_type(b: u8) -> FilterType {
    match b {
        1 => FilterType::LSQ,
        2 => FilterType::PK,
        3 => FilterType::HSQ,
        4 => FilterType::LP,
        5 => FilterType::HP,
        _ => FilterType::PK,
    }
}

pub fn decode_global_gain(rx: &[u8; 64]) -> f32 {
    let v = rx[5] as i8;
    (v as f32).clamp(-12.0, 12.0)
}

pub fn encode_mic_gain(db: f32) -> (u8, u8) {
    let clamped = db.clamp(-15.0, 15.0);
    let raw: u16 = if (clamped - 15.0).abs() < 0.01 {
        32767
    } else if (clamped + 15.0).abs() < 0.01 {
        32769
    } else {
        let r = (clamped * (32767.0 / 15.0))
            .round()
            .clamp(-32767.0, 32767.0) as i32;
        if r < 0 {
            (r + 65536) as u16
        } else {
            r as u16
        }
    };
    ((raw & 0xFF) as u8, ((raw >> 8) & 0xFF) as u8)
}

pub(super) fn ttgk_adc_gain_control() -> ExtraControlSpec {
    ExtraControlSpec::slider(
        "ttgk_adc_gain",
        "数字 ADC 增益",
        "Digital ADC Gain",
        TTGK_ADC_GAIN_MIN,
        TTGK_ADC_GAIN_MAX,
        1,
        1.0,
        "dB",
    )
}

pub(super) fn build_ttgk_adc_gain_payload(value: i32) -> [u8; 5] {
    let raw = value.clamp(TTGK_ADC_GAIN_MIN, TTGK_ADC_GAIN_MAX) as i8 as u8;
    [WRITE, CMD_MIC_GAIN, 0x02, 0x00, raw]
}

pub(super) fn decode_ttgk_adc_gain(rx: &[u8; 64]) -> i32 {
    i32::from(rx[5] as i8).clamp(TTGK_ADC_GAIN_MIN, TTGK_ADC_GAIN_MAX)
}

pub fn decode_mic_gain(rx: &[u8; 64]) -> f32 {
    let (lo, hi) = if rx[3] == 0x02 {
        (rx[4], rx[5])
    } else {
        (rx[3], rx[4])
    };
    let raw = u16::from_le_bytes([lo, hi]) as i16;
    let db = (raw as f32) * (15.0 / 32767.0);
    ((db * 2.0).round() / 2.0).clamp(-15.0, 15.0)
}

pub fn build_balance_packets(balance: i8) -> ([u8; 7], [u8; 7]) {
    if balance < 0 {
        let att = balance.unsigned_abs().min(127);
        (
            [WRITE, CMD_DAC_BALANCE, 0x04, 0x01, 0x00, att, 0x00],
            [WRITE, CMD_DAC_BALANCE, 0x04, 0x00, 0x00, 0x00, 0x00],
        )
    } else if balance > 0 {
        let att = (balance as u8).min(127);
        (
            [WRITE, CMD_DAC_BALANCE, 0x04, 0x01, 0x00, 0x00, 0x00],
            [WRITE, CMD_DAC_BALANCE, 0x04, 0x00, 0x00, att, 0x00],
        )
    } else {
        (
            [WRITE, CMD_DAC_BALANCE, 0x04, 0x01, 0x00, 0x00, 0x00],
            [WRITE, CMD_DAC_BALANCE, 0x04, 0x00, 0x00, 0x00, 0x00],
        )
    }
}

/// Produces a flat 0 dB PK unity-passthrough copy of `bands` for TANCHJIM SPACE EQ off.
/// Matches official `Space2Command.DEFAULT_EFFECT_EQ`: valid freq/Q + 0 dB PK generates unity
/// Q30 biquad (`b0 = 1.0`) rather than all-zero coefficients, preventing mute on SPACE firmware.
pub fn bypass_peq_bands(bands: &[PeqBand]) -> Vec<PeqBand> {
    bands
        .iter()
        .map(|b| PeqBand {
            index: b.index,
            enabled: true,
            filter_type: FilterType::PK,
            freq: b.freq.clamp(20.0, 20_000.0),
            gain: 0.0,
            q: if b.q >= 0.1 { b.q } else { 0.71 },
        })
        .collect()
}

/// Builds the non-SPACE WalkPlay `set_peq_enabled` payload (excluding Report ID 0x4B).
pub(super) fn build_set_peq_enabled_payload(slot: u8, enabled: bool) -> [u8; 5] {
    let s = if enabled {
        if slot == 0 {
            1
        } else {
            slot
        }
    } else {
        0x00
    };
    [WRITE, CMD_FLASH_EQ, if enabled { 1 } else { 0 }, s, END]
}

/// Builds the `commit_peq_flash` payload (excluding Report ID 0x4B).
/// Safe persist: NEVER sends 0x05 (ERASE_FLASH) or 0x17 (RESTORE_FACTORY).
pub(super) fn build_commit_peq_flash_payload(
    is_ibasso: bool,
    is_tanchjim_ttgk: bool,
    is_dsp_m: bool,
    enabled: bool,
) -> &'static [u8] {
    if is_ibasso {
        // §4.1: saveParametricEqualizer -> [0x4B, 1, 1, 4, 0, 0, 2]
        return &[WRITE, CMD_FLASH_EQ, 0x04, 0x00, 0x00, 0x02];
    }
    if is_dsp_m {
        // Official StarGate2Command.DSP_M_CMD_SAVE_REG: 4B 01 0A 04 00 00 FF FF
        return &[WRITE, CMD_TEMP_WRITE, 0x04, 0x00, 0x00, 0xFF, 0xFF];
    }
    if is_tanchjim_ttgk {
        // Official TANCHJIM CMD_SAVE_REG: 4B 01 01 00 00 (all-zero payload)
        return &[WRITE, CMD_FLASH_EQ, 0x00, 0x00, END];
    }
    // WalkPlay CB chips store only a single active EQ bank in Flash (no multi-slot Flash
    // banks; pkt[36] is an app-side eqTag). Per official peq.szwalkplay.com / devicePEQ
    // walkplayHidHandler.js, [WRITE, CMD_FLASH_EQ, 0x01, END] commits RAM to Flash while
    // keeping PEQ enabled, whereas [WRITE, CMD_FLASH_EQ, 0x00, 0x00, END] disables PEQ.
    if enabled {
        &[WRITE, CMD_FLASH_EQ, 0x01, END]
    } else {
        &[WRITE, CMD_FLASH_EQ, 0x00, 0x00, END]
    }
}

/// Official WalkPlay CB `resetDevice` tail after writing a flat 0 dB curve.
/// Kept in one place so the destructive erase/restore pair cannot be emitted by
/// ordinary persistence or live-preview paths.
pub(super) const WALKPLAY_CB_FACTORY_RESET_PAYLOADS: &[&[u8]] = &[
    &[WRITE, CMD_ERASE_FLASH, END],
    &[WRITE, CMD_RESTORE_FACTORY, END],
    &[WRITE, CMD_TEMP_WRITE, 0x04, 0x00, 0x00, 0xFF, 0xFF, END],
    &[WRITE, CMD_FLASH_EQ, END],
    &[WRITE, CMD_MIC_GAIN, 0x02, 0x80, 0x00],
];

pub(super) fn scheme11_q_ratio(freq_raw: f64, filter_type: FilterType) -> f64 {
    if !matches!(
        filter_type,
        FilterType::PK | FilterType::LSQ | FilterType::HSQ
    ) {
        return 1.0;
    }
    let x = (freq_raw / SCHEME11_Q_DESIGN_FS).clamp(0.0, 0.5 - 1e-9);
    (std::f64::consts::PI * x).cos()
}

pub(super) fn scheme11_q_for_write(q: f64, freq_to_send: f64, filter_type: FilterType) -> f64 {
    let ratio = scheme11_q_ratio(freq_to_send, filter_type);
    (q / ratio).clamp(0.1, SCHEME11_WIRE_Q_MAX)
}

pub(super) fn scheme11_freq_for_write(freq: f32) -> f64 {
    (freq as f64 / SCHEME11_FREQ_FACTOR).clamp(20.0, 20_000.0)
}

pub(super) fn scheme11_freq_from_read(freq_raw: u16) -> f64 {
    (freq_raw as f64 * SCHEME11_FREQ_FACTOR).clamp(20.0, 20_000.0)
}

pub fn parse_peq_band_packet_for_scheme(
    index: u8,
    rx: &[u8; 64],
    fallback_freq: f32,
    scheme: Option<u8>,
) -> PeqBand {
    let freq_raw = u16::from_le_bytes([rx[28], rx[29]]);
    let q_raw = u16::from_le_bytes([rx[30], rx[31]]);
    let gain_raw = i16::from_le_bytes([rx[32], rx[33]]);
    let filter_type = decode_filter_type(rx[34]);

    if freq_raw == 0xFFFF || freq_raw == 0 || q_raw == 0 {
        return PeqBand {
            filter_type,
            ..default_peq_band(index, fallback_freq)
        };
    }

    let q_stored = (((q_raw as f64 / 256.0) * 100.0).round() / 100.0) as f32;
    let q = if scheme == Some(11) {
        (q_stored as f64 * scheme11_q_ratio(freq_raw as f64, filter_type)) as f32
    } else {
        q_stored
    };
    let freq = if scheme == Some(11) {
        scheme11_freq_from_read(freq_raw) as f32
    } else {
        freq_raw as f32
    };
    let gain = ((gain_raw as f32 / 256.0) * 100.0).round() / 100.0;
    PeqBand {
        index,
        enabled: true,
        filter_type,
        freq: freq.clamp(20.0, 20000.0),
        gain: gain.clamp(-10.0, 10.0),
        q: q.clamp(0.1, 16.0),
    }
}

pub fn compute_walkplay_biquad(freq: f64, gain_db: f64, q: f64, ftype: FilterType) -> [u8; 20] {
    encode_biquad_q30_le(compute_biquad_q30(freq, gain_db, q, ftype, 96_000.0))
}

/// Builds an iBasso Family A (DC04 Ultra / Macchiato) plaintext PEQ payload (excluding Report ID 0x4B).
/// Wire layout with Report ID: `[0]=0x4B [1]=1 [2]=9 [3]=31 [4]=slot [5]=band [28..29]=freq [30..31]=Q*256 [32..33]=gain*256 [34]=type [35]=totalGain`.
pub fn build_ibasso_peq_write_packet(band: &PeqBand, slot: u8, global_gain_db: f32) -> Vec<u8> {
    let mut pkt = vec![0u8; 35]; // payload indices 0..34 map to report bytes 1..35
    pkt[0] = WRITE;
    pkt[1] = CMD_PEQ_VALUES;
    pkt[2] = 31;
    pkt[3] = slot;
    pkt[4] = band.index;

    let freq = band.freq.round().clamp(20.0, 20_000.0) as u16;
    let q_raw = (band.q.clamp(0.1, 16.0) * 256.0).round() as u16;
    let gain_raw = (band.gain.clamp(-12.0, 12.0) * 256.0).round() as i16;
    let ftype = if !band.enabled {
        0u8 // DISABLE
    } else {
        encode_filter_type(band.filter_type)
    };
    let preamp = global_gain_db.round().clamp(-12.0, 12.0) as i8;

    pkt[27..29].copy_from_slice(&freq.to_le_bytes());
    pkt[29..31].copy_from_slice(&q_raw.to_le_bytes());
    pkt[31..33].copy_from_slice(&gain_raw.to_le_bytes());
    pkt[33] = ftype;
    pkt[34] = preamp as u8;
    pkt
}

pub fn parse_ibasso_band_packet(index: u8, rx: &[u8; 64], fallback_freq: f32) -> PeqBand {
    let freq_raw = u16::from_le_bytes([rx[28], rx[29]]);
    let q_raw = u16::from_le_bytes([rx[30], rx[31]]);
    let gain_raw = i16::from_le_bytes([rx[32], rx[33]]);
    let ftype_raw = rx[34];

    if ftype_raw == 0 || freq_raw == 0xFFFF || freq_raw == 0 || q_raw == 0 {
        return default_peq_band(index, fallback_freq);
    }

    let q = ((q_raw as f32 / 256.0) * 100.0).round() / 100.0;
    let gain = ((gain_raw as f32 / 256.0) * 100.0).round() / 100.0;
    PeqBand {
        index,
        enabled: true,
        filter_type: decode_filter_type(ftype_raw),
        freq: (freq_raw as f32).clamp(20.0, 20_000.0),
        gain: gain.clamp(-12.0, 12.0),
        q: q.clamp(0.1, 16.0),
    }
}

pub fn build_peq_write_packet_for_scheme(band: &PeqBand, slot: u8, scheme: Option<u8>) -> Vec<u8> {
    build_peq_write_packet_for_scheme_with_q_limit(band, slot, scheme, DEFAULT_Q_MAX)
}

pub(super) fn build_peq_write_packet_for_scheme_with_q_limit(
    band: &PeqBand,
    slot: u8,
    scheme: Option<u8>,
    requested_q_max: f64,
) -> Vec<u8> {
    let mut pkt = Vec::with_capacity(37);
    pkt.extend_from_slice(&[WRITE, CMD_PEQ_VALUES, 0x18, 0x00, band.index, 0x00, 0x00]);

    if !band.enabled {
        // Emit unity Q30 passthrough (b0 = 2^30) + valid freq/Q + 0 dB PK instead of all-zero
        // biquads so disabling an individual band never mutes SPACE/TTGK firmware.
        let q_requested = if band.q >= 0.1 {
            band.q.clamp(0.1, requested_q_max as f32)
        } else {
            0.71
        };
        let (freq, q) = if scheme == Some(11) {
            let freq_send = scheme11_freq_for_write(band.freq);
            (
                freq_send.round().clamp(20.0, 20000.0),
                scheme11_q_for_write(q_requested as f64, freq_send, FilterType::PK),
            )
        } else {
            (
                band.freq.round().clamp(20.0, 20000.0) as f64,
                q_requested as f64,
            )
        };
        pkt.extend_from_slice(&encode_biquad_q30_le([1_073_741_824, 0, 0, 0, 0]));
        pkt.extend_from_slice(&(freq as u16).to_le_bytes());
        pkt.extend_from_slice(&((q * 256.0).round() as u16).to_le_bytes());
        pkt.extend_from_slice(&0i16.to_le_bytes());
        pkt.push(encode_filter_type(FilterType::PK));
    } else {
        let gain = band.gain.clamp(-10.0, 10.0);
        let q_requested = band.q.clamp(0.1, requested_q_max as f32) as f64;
        let (freq_send, q_send) = if scheme == Some(11) {
            let freq_send = scheme11_freq_for_write(band.freq);
            (
                freq_send,
                scheme11_q_for_write(q_requested, freq_send, band.filter_type),
            )
        } else {
            (band.freq.round().clamp(20.0, 20000.0) as f64, q_requested)
        };
        let biquad = compute_walkplay_biquad(freq_send, gain as f64, q_send, band.filter_type);
        let freq_wire = freq_send.round().clamp(20.0, 20000.0);
        pkt.extend_from_slice(&biquad);
        pkt.extend_from_slice(&(freq_wire as u16).to_le_bytes());
        pkt.extend_from_slice(&((q_send * 256.0).round() as u16).to_le_bytes());
        pkt.extend_from_slice(&((gain * 256.0).round() as i16).to_le_bytes());
        pkt.push(encode_filter_type(band.filter_type));
    }

    pkt.push(0x00);
    pkt.push(slot);
    pkt.push(END);
    pkt
}

