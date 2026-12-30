use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ParamVariant {
    #[default]
    P1,
    Legacy41,
}

impl ParamVariant {
    pub fn report_id(self) -> u8 {
        match self {
            ParamVariant::P1 => REPORT_ID_PARAM,
            ParamVariant::Legacy41 => REPORT_ID_OUT,
        }
    }

    pub fn flag(self) -> u8 {
        match self {
            ParamVariant::P1 => 0x00,
            ParamVariant::Legacy41 => 0x01,
        }
    }
}

pub fn build_param_frame_variant(cmd: u8, value: u8, variant: ParamVariant) -> [u8; PARAM_FRAME_LEN] {
    let mut f = [0u8; PARAM_FRAME_LEN];
    f[1] = PACKET_HEAD0;
    f[2] = PACKET_HEAD1;
    f[3] = PARAM_FRAME_TYPE;
    f[4] = cmd;
    f[5] = value;
    f[6] = variant.flag();
    // 原代码顺序：先在 [0] 仍为 0 时算校验，之后才写入报告 ID ——
    // 等价于校验只覆盖 [1..39]（报告 ID 不参与）。
    f[PARAM_FRAME_LEN - 1] = sys_check_sum(&f[1..PARAM_FRAME_LEN - 1]);
    f[0] = variant.report_id();
    f
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamGroup1 {
    pub volume: u8,
    pub gain_mode: GainMode,
    pub dac_filter: DacFilter,
    pub dac_balance: i8,
}

/// Parses `sendCommand(255, 1)` response (`data[1..=3] == [0xAA, 0x55, 33]`, §2.10).
pub fn parse_param_group1(pkt: &[u8], is_eh50: bool) -> Option<ParamGroup1> {
    if !matches!(demux_in_packet(pkt), Some(ShanlingInPacket::ParamGroup { group: 1 })) {
        return None;
    }
    Some(ParamGroup1 {
        volume: pkt[4].min(100),
        gain_mode: decode_shanling_gain(pkt[5]),
        dac_filter: decode_shanling_filter(pkt[6], is_eh50),
        dac_balance: (pkt[7] as i8).clamp(-12, 12),
    })
}

/// Standard CRC-16/X-25: poly 0x1021, init 0xFFFF, refin=true, refout=true, xorout=0xFFFF.
pub fn crc16_x25(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &b in data {
        crc ^= (b.reverse_bits() as u16) << 8;
        for _ in 0..8 {
            crc = if (crc & 0x8000) != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    0xFFFF ^ crc.reverse_bits()
}

/// Shanling legacy CRC-16: poly 0x1021, init 0x205F, refin=false, refout=false, xorout=0x0000 (§2.3).
pub fn crc16_legacy(data: &[u8]) -> u16 {
    let mut crc: u16 = 0x205F;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            crc = if (crc & 0x8000) != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// Encodes a UTF-8 command (appending `\n`) into one or more 64-byte Shanling HID OUT frames (§2.2).
pub fn build_out_frames(text: &str, msg_type: u8, seq: u16) -> Vec<[u8; FRAME_SIZE]> {
    let mut raw = text.as_bytes().to_vec();
    if !raw.ends_with(b"\n") {
        raw.push(b'\n');
    }
    let total_len = raw.len();
    let seq_wire = if msg_type == MSG_TYPE_GET_GRAPH { 0 } else { seq };
    let mut frames = Vec::new();
    let mut offset = 0usize;

    while offset < total_len {
        let chunk_len = (total_len - offset).min(MAX_CHUNK_LEN);
        let is_last = offset + chunk_len >= total_len;
        let mut frame = [0u8; FRAME_SIZE];

        frame[0] = REPORT_ID_OUT;
        frame[1] = PACKET_HEAD1;
        frame[2] = PACKET_HEAD0;
        frame[3] = DIR_OUT;
        frame[4] = msg_type;
        frame[5] = if is_last { 1 } else { 0 };
        frame[6..8].copy_from_slice(&seq_wire.to_le_bytes());
        frame[8..12].copy_from_slice(&(total_len as i32).to_le_bytes());
        frame[12..16].copy_from_slice(&(offset as i32).to_le_bytes());
        frame[16..18].copy_from_slice(&(chunk_len as u16).to_le_bytes());
        frame[18] = 0x00;
        frame[HEADER_LEN..HEADER_LEN + chunk_len].copy_from_slice(&raw[offset..offset + chunk_len]);

        let crc_pos = HEADER_LEN + chunk_len;
        let crc = if msg_type == MSG_TYPE_SET_NODE {
            crc16_x25(&frame[1..crc_pos])
        } else {
            crc16_legacy(&frame[..crc_pos])
        };
        frame[crc_pos..crc_pos + 2].copy_from_slice(&crc.to_le_bytes());

        frames.push(frame);
        offset += chunk_len;
    }

    frames
}

/// Reassembles 64-byte Shanling HID IN frames (`55 AA 02`, subType `0x91`/`0x92`) per §2.7.
pub struct ShanlingAssembler {
    buf: Vec<u8>,
    session_sub_type: u8,
    active: bool,
    total_len: usize,
    next_offset: usize,
}

impl ShanlingAssembler {
    pub fn new() -> Self {
        Self {
            buf: Vec::new(),
            session_sub_type: 0,
            active: false,
            total_len: 0,
            next_offset: 0,
        }
    }

    fn reset(&mut self) {
        self.buf.clear();
        self.session_sub_type = 0;
        self.active = false;
        self.total_len = 0;
        self.next_offset = 0;
    }

    pub fn feed_packet(&mut self, pkt: &[u8]) -> Option<(u8, Vec<u8>)> {
        if pkt.len() < HEADER_LEN {
            return None;
        }
        if pkt[1] != PACKET_HEAD1 || pkt[2] != PACKET_HEAD0 || pkt[3] != DIR_IN {
            return None;
        }
        let sub_type = pkt[4];
        if sub_type != SUBTYPE_GRAPH_SNAPSHOT && sub_type != SUBTYPE_SET_RESULT {
            return None;
        }

        let is_last = pkt[5];
        let total_len_i32 = i32::from_le_bytes([pkt[8], pkt[9], pkt[10], pkt[11]]);
        let offset_i32 = i32::from_le_bytes([pkt[12], pkt[13], pkt[14], pkt[15]]);
        let chunk_len = u16::from_le_bytes([pkt[16], pkt[17]]) as usize;
        if total_len_i32 < 0 || offset_i32 < 0 {
            self.reset();
            return None;
        }
        let total_len = total_len_i32 as usize;
        let offset = offset_i32 as usize;
        if total_len > MAX_ASSEMBLER_BYTES {
            self.reset();
            return None;
        }

        let new_session = !self.active || offset == 0 || sub_type != self.session_sub_type;
        if new_session {
            // Starting mid-stream (non-zero offset without an active session) cannot be reassembled.
            if offset != 0 {
                self.reset();
                return None;
            }
            self.buf.clear();
            self.active = true;
            self.session_sub_type = sub_type;
            self.total_len = total_len;
            self.next_offset = 0;
        } else if total_len != self.total_len {
            self.reset();
            return None;
        }

        if offset != self.next_offset {
            self.reset();
            return None;
        }

        let avail = pkt.len().saturating_sub(HEADER_LEN);
        if chunk_len > avail || offset.saturating_add(chunk_len) > total_len {
            self.reset();
            return None;
        }
        if chunk_len > 0 {
            self.buf
                .extend_from_slice(&pkt[HEADER_LEN..HEADER_LEN + chunk_len]);
        }
        self.next_offset = offset + chunk_len;

        if is_last == 1 {
            if self.next_offset != self.total_len || self.buf.len() != self.total_len {
                self.reset();
                return None;
            }
            let full = std::mem::take(&mut self.buf);
            self.reset();
            return Some((sub_type, full));
        }
        None
    }
}

pub fn freq_to_hid(freq: f32, min_f: f32, max_f: f32) -> i32 {
    freq.clamp(min_f, max_f).round() as i32
}

pub fn gain_to_hid(gain_db: f32, min_g: f32, max_g: f32) -> i32 {
    (gain_db.clamp(min_g, max_g) * 10.0).round() as i32
}

pub fn q_to_hid(q: f32, min_q: f32, max_q: f32) -> i32 {
    (q.clamp(min_q, max_q) * 100.0).round() as i32
}

pub fn filter_type_to_hid(ft: FilterType) -> u8 {
    match ft {
        FilterType::PK => 0,
        FilterType::LP => 1,
        FilterType::HP => 2,
        FilterType::LSQ => 3,
        FilterType::HSQ => 4,
    }
}

pub fn parse_filter_type_value(v: &Value) -> FilterType {
    if let Some(n) = v.as_i64() {
        return match n {
            0 => FilterType::PK,
            1 => FilterType::LP,
            2 => FilterType::HP,
            3 => FilterType::LSQ,
            4 => FilterType::HSQ,
            _ => FilterType::PK,
        };
    }
    let s = v.as_str().unwrap_or("").to_ascii_uppercase();
    match s.as_str() {
        "PEAKING" | "PK" | "0" => FilterType::PK,
        "LOWPASS" | "LP" | "LPQ" | "1" => FilterType::LP,
        "HIGHPASS" | "HP" | "HPQ" | "2" => FilterType::HP,
        "LOWSHELF" | "LSQ" | "LSC" | "3" => FilterType::LSQ,
        "HIGHSHELF" | "HSQ" | "HSC" | "4" => FilterType::HSQ,
        _ => FilterType::PK,
    }
}

pub(super) fn band_wire_tuple(band: &PeqBand, limits: &EqLimits) -> (u8, u8, i32, i32, i32) {
    let eff_type = if band.enabled {
        band.filter_type
    } else {
        FilterType::PK
    };
    let ftype = filter_type_to_hid(eff_type);
    let freq = freq_to_hid(band.freq, limits.freq_min, limits.freq_max);
    let effective_gain = if !band.enabled || matches!(eff_type, FilterType::LP | FilterType::HP) {
        0.0
    } else {
        band.gain
    };
    let gain = gain_to_hid(effective_gain, limits.gain_min, limits.gain_max);
    let q = q_to_hid(band.q, limits.q_min, limits.q_max);
    (band.index, ftype, gain, freq, q)
}

pub(super) fn format_set_band_command(band: &PeqBand, limits: &EqLimits) -> String {
    let (index, ftype, gain, freq, q) = band_wire_tuple(band, limits);
    format!("SET_NODE ID=uac_peq I={index} T={ftype} G={gain} F={freq} Q={q}")
}

#[cfg(windows)]
pub(super) fn bands_wire_equal(a: &PeqBand, b: &PeqBand, limits: &EqLimits) -> bool {
    band_wire_tuple(a, limits) == band_wire_tuple(b, limits)
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(super) struct SetNodeAck {
    pub(super) ok: bool,
    pub(super) code: i64,
    pub(super) applied: Option<Map<String, Value>>,
    pub(super) detail: Option<String>,
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn parse_set_result(v: &Value) -> SetNodeAck {
    let code = v.get("code").and_then(Value::as_i64).unwrap_or(0);
    let ok = v.get("ok").and_then(Value::as_bool).unwrap_or(code == 0);
    let applied = v.get("applied").and_then(Value::as_object).cloned();
    let detail = v.get("detail").and_then(Value::as_str).map(String::from);
    SetNodeAck {
        ok,
        code,
        applied,
        detail,
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct AppliedExpectation<'a> {
    pub(super) key: &'a str,
    pub(super) value: Option<i64>,
}

fn applied_value_matches(v: &Value, expected: i64) -> bool {
    if let Some(n) = v.as_i64() {
        return n == expected;
    }
    if let Some(b) = v.as_bool() {
        return b == (expected != 0);
    }
    if let Some(s) = v.as_str() {
        if let Ok(n) = s.parse::<i64>() {
            return n == expected;
        }
        return (expected != 0 && s.eq_ignore_ascii_case("true"))
            || (expected == 0 && s.eq_ignore_ascii_case("false"));
    }
    false
}

/// Validates that a successful `SET_RESULT` actually applied the expected key
/// (`I` for a band write, `E` for node enable/disable) and, when requested, the expected value.
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn validate_set_result_applied(
    res: &SetNodeAck,
    expect: Option<AppliedExpectation<'_>>,
) -> Result<(), String> {
    let Some(expect) = expect else {
        return Ok(());
    };
    let Some(applied) = res.applied.as_ref() else {
        return Err(format!(
            "Shanling device acknowledged but returned no `applied` parameters (expected `{}`)",
            expect.key
        ));
    };
    let Some(value) = applied.get(expect.key) else {
        return Err(format!(
            "Shanling device acknowledged but `applied` is missing `{}`",
            expect.key
        ));
    };
    if let Some(expected) = expect.value {
        if !applied_value_matches(value, expected) {
            return Err(format!(
                "Shanling device applied `{}`={} (expected {expected})",
                expect.key, value
            ));
        }
    }
    Ok(())
}

#[cfg(windows)]
pub(super) fn status_code_name(code: i64) -> &'static str {
    match code {
        0 => "CODE_OK",
        1 => "CODE_UNSUPPORTED",
        3 => "CODE_OUT_OF_RANGE",
        7 => "CODE_BUSY_RETRY",
        12 => "CODE_PARAM_INVALID",
        13 => "CODE_NODE_NOT_FOUND",
        127 => "CODE_INTERNAL_ERROR",
        _ => "CODE_UNKNOWN",
    }
}

pub(super) fn parse_range_scaled(range: &Value, scale: f32) -> Option<(f32, f32)> {
    let raw_min = range.get("min")?.as_f64()? as f32;
    let raw_max = range.get("max")?.as_f64()? as f32;
    if raw_max <= raw_min {
        return None;
    }
    // Limits may arrive either quantized (e.g. -120..120 / 10..1000) or already float (-12..12 / 0.1..10).
    let (min, max) = if scale > 1.0 && raw_max > 25.0 {
        (raw_min / scale, raw_max / scale)
    } else {
        (raw_min, raw_max)
    };
    Some((min, max))
}

pub(super) fn parse_limits(snapshot: &Value) -> EqLimits {
    let mut lim = EqLimits::default();
    let Some(limits) = snapshot
        .get("nodeTypes")
        .and_then(|nt| nt.get("eq"))
        .and_then(|eq| eq.get("limits"))
    else {
        return lim;
    };
    if let Some(r) = limits.get("frequency") {
        if let Some((lo, hi)) = parse_range_scaled(r, 1.0) {
            lim.freq_min = lo.clamp(10.0, 20000.0);
            lim.freq_max = hi.clamp(lim.freq_min, 48000.0);
        }
    }
    if let Some(r) = limits.get("gain") {
        if let Some((lo, hi)) = parse_range_scaled(r, 10.0) {
            lim.gain_min = lo.clamp(-24.0, 0.0);
            lim.gain_max = hi.clamp(0.0, 24.0);
        }
    }
    if let Some(r) = limits.get("q") {
        if let Some((lo, hi)) = parse_range_scaled(r, 100.0) {
            lim.q_min = lo.clamp(0.05, 2.0);
            lim.q_max = hi.clamp(1.0, 16.0);
        }
    }
    lim
}

/// Decodes a `PeqGraphData` JSON tree (produced from CBOR) into `HardwareState` + device `EqLimits`.
pub(super) fn parse_graph_snapshot(snapshot: &Value, fallback_band_count: usize) -> (HardwareState, EqLimits) {
    let limits = parse_limits(snapshot);
    let firmware_version = snapshot
        .get("device")
        .and_then(|d| d.get("firmwareVersion"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from);

    let eq_node = snapshot
        .get("nodes")
        .and_then(Value::as_array)
        .and_then(|nodes| {
            nodes
                .iter()
                .find(|n| n.get("id").and_then(Value::as_str) == Some("uac_peq"))
                .or_else(|| {
                    nodes
                        .iter()
                        .find(|n| n.get("type").and_then(Value::as_str) == Some("eq"))
                })
        });

    let peq_enabled = eq_node
        .and_then(|n| n.get("enabled"))
        .and_then(Value::as_bool)
        .or_else(|| snapshot.get("enabled").and_then(Value::as_bool))
        .unwrap_or(true);

    let meta = eq_node.and_then(|n| n.get("meta"));
    let current_mode_id = meta
        .and_then(|m| m.get("currentEqPresetModeId"))
        .and_then(Value::as_str);

    let raw_bands = meta
        .and_then(|m| m.get("eqPresetModes"))
        .and_then(Value::as_array)
        .and_then(|modes| {
            current_mode_id
                .and_then(|id| {
                    modes
                        .iter()
                        .find(|m| m.get("id").and_then(Value::as_str) == Some(id))
                })
                .or_else(|| {
                    modes
                        .iter()
                        .find(|m| m.get("editable").and_then(Value::as_bool) == Some(true))
                })
                .or_else(|| modes.first())
        })
        .and_then(|mode| mode.get("config"))
        .and_then(Value::as_array);

    let total_bands = raw_bands
        .map(|arr| arr.len())
        .filter(|&n| n > 0)
        .unwrap_or(fallback_band_count.max(1));

    let mut bands: Vec<PeqBand> = (0..total_bands)
        .map(|i| default_peq_band(i as u8, default_band_freq(i, total_bands)))
        .collect();

    if let Some(arr) = raw_bands {
        for (pos, item) in arr.iter().enumerate() {
            let idx = item
                .get("index")
                .and_then(Value::as_u64)
                .map(|v| v as usize)
                .unwrap_or(pos);
            if idx >= bands.len() {
                continue;
            }
            let freq_raw = item
                .get("freq")
                .and_then(Value::as_f64)
                .unwrap_or(bands[idx].freq as f64) as f32;
            let gain_raw = item.get("gain").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            let q_raw = item.get("q").and_then(Value::as_f64).unwrap_or(75.0) as f32;
            let filter_type = item
                .get("type")
                .map(parse_filter_type_value)
                .unwrap_or(FilterType::PK);

            // BandConfig values are quantized integers: gain * 10 (0.1 dB), q * 100 (0.01) (§2.5/§2.8)
            let freq = freq_raw.clamp(limits.freq_min, limits.freq_max).round();
            let gain = ((gain_raw / 10.0) * 10.0).round() / 10.0;
            let gain = gain.clamp(limits.gain_min, limits.gain_max);
            let q = ((q_raw / 100.0) * 100.0).round() / 100.0;
            let q = q.clamp(limits.q_min, limits.q_max);

            bands[idx] = PeqBand {
                index: idx as u8,
                enabled: gain.abs() > 0.001 || matches!(filter_type, FilterType::LP | FilterType::HP),
                filter_type,
                freq,
                gain,
                q,
            };
        }
    }

    (
        HardwareState {
            firmware_version,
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
        },
        limits,
    )
}

// ---------------------------------------------------------------------------
// Minimal zero-dependency RFC 8949 CBOR decoder -> serde_json::Value
// ---------------------------------------------------------------------------

pub fn decode_cbor_to_json(bytes: &[u8]) -> Result<Value, String> {
    let mut pos = 0usize;
    decode_cbor_item(bytes, &mut pos, 0)
}

fn read_u8(buf: &[u8], pos: &mut usize) -> Result<u8, String> {
    let b = *buf.get(*pos).ok_or("Unexpected EOF in CBOR stream")?;
    *pos += 1;
    Ok(b)
}

fn read_slice<'a>(buf: &'a [u8], pos: &mut usize, n: usize) -> Result<&'a [u8], String> {
    let end = pos
        .checked_add(n)
        .ok_or("CBOR length overflow")?;
    if end > buf.len() {
        return Err("Unexpected EOF reading CBOR payload".to_string());
    }
    let slice = &buf[*pos..end];
    *pos = end;
    Ok(slice)
}

fn read_cbor_uint(buf: &[u8], pos: &mut usize, ai: u8) -> Result<u64, String> {
    match ai {
        0..=23 => Ok(ai as u64),
        24 => Ok(read_u8(buf, pos)? as u64),
        25 => {
            let s = read_slice(buf, pos, 2)?;
            Ok(u16::from_be_bytes([s[0], s[1]]) as u64)
        }
        26 => {
            let s = read_slice(buf, pos, 4)?;
            Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]) as u64)
        }
        27 => {
            let s = read_slice(buf, pos, 8)?;
            Ok(u64::from_be_bytes([
                s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
            ]))
        }
        _ => Err(format!("Invalid CBOR additional info: {ai}")),
    }
}

fn decode_f16(bits: u16) -> f64 {
    let sign = if (bits & 0x8000) != 0 { -1.0 } else { 1.0 };
    let exp = ((bits >> 10) & 0x1F) as i32;
    let frac = (bits & 0x03FF) as f64;
    if exp == 0 {
        sign * 2.0_f64.powi(-14) * (frac / 1024.0)
    } else if exp == 31 {
        if frac == 0.0 {
            sign * f64::INFINITY
        } else {
            f64::NAN
        }
    } else {
        sign * 2.0_f64.powi(exp - 15) * (1.0 + frac / 1024.0)
    }
}

fn cbor_key_to_string(v: Value) -> String {
    match v {
        Value::String(s) => s,
        other => other.to_string(),
    }
}

fn decode_cbor_item(buf: &[u8], pos: &mut usize, depth: usize) -> Result<Value, String> {
    if depth > MAX_CBOR_DEPTH {
        return Err("CBOR nesting depth exceeded".to_string());
    }
    let head = read_u8(buf, pos)?;
    let major = head >> 5;
    let ai = head & 0x1F;

    match major {
        0 => Ok(Value::Number(Number::from(read_cbor_uint(buf, pos, ai)?))),
        1 => {
            let n = read_cbor_uint(buf, pos, ai)?;
            if n <= i64::MAX as u64 {
                Ok(Value::Number(Number::from(-1i64 - (n as i64))))
            } else {
                Ok(Number::from_f64(-1.0 - (n as f64))
                    .map(Value::Number)
                    .unwrap_or(Value::Null))
            }
        }
        2 => {
            let mut out = Vec::new();
            if ai == 31 {
                while buf.get(*pos) != Some(&0xFF) {
                    let h = read_u8(buf, pos)?;
                    if (h >> 5) != 2 || (h & 0x1F) == 31 {
                        return Err("Invalid indefinite byte string chunk".to_string());
                    }
                    let len = read_cbor_uint(buf, pos, h & 0x1F)? as usize;
                    out.extend_from_slice(read_slice(buf, pos, len)?);
                }
                *pos += 1;
            } else {
                let len = read_cbor_uint(buf, pos, ai)? as usize;
                out.extend_from_slice(read_slice(buf, pos, len)?);
            }
            Ok(Value::Array(
                out.into_iter().map(|b| Value::Number(Number::from(b))).collect(),
            ))
        }
        3 => {
            if ai == 31 {
                let mut s = String::new();
                while buf.get(*pos) != Some(&0xFF) {
                    let h = read_u8(buf, pos)?;
                    if (h >> 5) != 3 || (h & 0x1F) == 31 {
                        return Err("Invalid indefinite text string chunk".to_string());
                    }
                    let len = read_cbor_uint(buf, pos, h & 0x1F)? as usize;
                    let raw = read_slice(buf, pos, len)?;
                    s.push_str(&String::from_utf8_lossy(raw));
                }
                *pos += 1;
                Ok(Value::String(s))
            } else {
                let len = read_cbor_uint(buf, pos, ai)? as usize;
                let raw = read_slice(buf, pos, len)?;
                Ok(Value::String(String::from_utf8_lossy(raw).into_owned()))
            }
        }
        4 => {
            let mut arr = Vec::new();
            if ai == 31 {
                while buf.get(*pos) != Some(&0xFF) {
                    arr.push(decode_cbor_item(buf, pos, depth + 1)?);
                }
                *pos += 1;
            } else {
                let len = read_cbor_uint(buf, pos, ai)? as usize;
                arr.reserve(len.min(256));
                for _ in 0..len {
                    arr.push(decode_cbor_item(buf, pos, depth + 1)?);
                }
            }
            Ok(Value::Array(arr))
        }
        5 => {
            let mut map = Map::new();
            if ai == 31 {
                while buf.get(*pos) != Some(&0xFF) {
                    let k = cbor_key_to_string(decode_cbor_item(buf, pos, depth + 1)?);
                    let v = decode_cbor_item(buf, pos, depth + 1)?;
                    map.insert(k, v);
                }
                *pos += 1;
            } else {
                let len = read_cbor_uint(buf, pos, ai)? as usize;
                for _ in 0..len {
                    let k = cbor_key_to_string(decode_cbor_item(buf, pos, depth + 1)?);
                    let v = decode_cbor_item(buf, pos, depth + 1)?;
                    map.insert(k, v);
                }
            }
            Ok(Value::Object(map))
        }
        6 => {
            // Semantic tag: discard tag value and decode the tagged item
            let _tag = read_cbor_uint(buf, pos, ai)?;
            decode_cbor_item(buf, pos, depth + 1)
        }
        7 => match ai {
            20 => Ok(Value::Bool(false)),
            21 => Ok(Value::Bool(true)),
            22 | 23 => Ok(Value::Null),
            24 => {
                let _simple = read_u8(buf, pos)?;
                Ok(Value::Null)
            }
            25 => {
                let s = read_slice(buf, pos, 2)?;
                let f = decode_f16(u16::from_be_bytes([s[0], s[1]]));
                Ok(Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null))
            }
            26 => {
                let s = read_slice(buf, pos, 4)?;
                let f = f32::from_be_bytes([s[0], s[1], s[2], s[3]]) as f64;
                Ok(Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null))
            }
            27 => {
                let s = read_slice(buf, pos, 8)?;
                let f = f64::from_be_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]);
                Ok(Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null))
            }
            _ => Err(format!("Unsupported CBOR simple/float value: {ai}")),
        },
        _ => unreachable!(),
    }
}

