//! Low-latency uniform partitioned overlap-save FFT convolver with built-in RIFF/WAV
//! impulse response (IR) loader and gain-invariant sample-rate resampling.
//!
//! Real-time safety:
//! - All FFT tables, frequency-domain delay lines (FDL), and scratch buffers are
//!   allocated once when constructing [`PartitionedConvolver`] on the control thread.
//! - [`PartitionedConvolver::process_stereo`] performs zero heap allocations, zero locks,
//!   and flushes denormals to zero.

use std::f64::consts::PI;

pub const BLOCK_SIZE: usize = 256;
const FFT_SIZE: usize = BLOCK_SIZE * 2; // 512
pub const MAX_IR_BYTES: usize = 8 * 1024 * 1024;
/// Up to ~2.73 seconds at 48 kHz (covers 65,536-tap AutoEQ FIRs, HeSuVi HRIRs, and REW IRs).
pub const MAX_IR_SAMPLES_PER_CH: usize = 131_072;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WavIrInfo {
    pub sample_rate: u32,
    pub channels: u16,
    pub frames: usize,
    pub bits_per_sample: u16,
}

#[derive(Debug, Clone)]
pub struct WavImpulse {
    pub info: WavIrInfo,
    pub left: Vec<f64>,
    pub right: Vec<f64>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Complex {
    re: f64,
    im: f64,
}

impl Complex {
    #[inline]
    fn add(self, o: Self) -> Self {
        Self {
            re: self.re + o.re,
            im: self.im + o.im,
        }
    }
    #[inline]
    fn sub(self, o: Self) -> Self {
        Self {
            re: self.re - o.re,
            im: self.im - o.im,
        }
    }
    #[inline]
    fn mul(self, o: Self) -> Self {
        Self {
            re: self.re * o.re - self.im * o.im,
            im: self.re * o.im + self.im * o.re,
        }
    }
    #[inline]
    fn mac(&mut self, a: Self, b: Self) {
        self.re += a.re * b.re - a.im * b.im;
        self.im += a.re * b.im + a.im * b.re;
    }
}

/// Precomputed bit-reversal and twiddle factors for fixed `FFT_SIZE = 512`.
struct FftPlan {
    bit_rev: [usize; FFT_SIZE],
    twiddles_fwd: Vec<Complex>,
    twiddles_inv: Vec<Complex>,
}

impl FftPlan {
    fn new() -> Self {
        let log2_n = FFT_SIZE.trailing_zeros();
        let mut bit_rev = [0usize; FFT_SIZE];
        for (i, slot) in bit_rev.iter_mut().enumerate() {
            *slot = i.reverse_bits() >> (usize::BITS - log2_n);
        }
        // Store twiddles stage by stage: len = 2, 4, ..., FFT_SIZE (total FFT_SIZE - 1 entries).
        let mut twiddles_fwd = Vec::with_capacity(FFT_SIZE);
        let mut twiddles_inv = Vec::with_capacity(FFT_SIZE);
        let mut half = 1usize;
        while half < FFT_SIZE {
            let step = PI / half as f64;
            for j in 0..half {
                let angle = step * j as f64;
                let (s, c) = angle.sin_cos();
                twiddles_fwd.push(Complex { re: c, im: -s });
                twiddles_inv.push(Complex { re: c, im: s });
            }
            half <<= 1;
        }
        Self {
            bit_rev,
            twiddles_fwd,
            twiddles_inv,
        }
    }

    #[inline]
    fn transform(&self, buf: &mut [Complex; FFT_SIZE], inverse: bool) {
        for (i, &j) in self.bit_rev.iter().enumerate() {
            if i < j {
                buf.swap(i, j);
            }
        }
        let twiddles = if inverse {
            &self.twiddles_inv
        } else {
            &self.twiddles_fwd
        };
        let mut tw_base = 0usize;
        let mut half = 1usize;
        while half < FFT_SIZE {
            let step = half << 1;
            let mut k = 0usize;
            while k < FFT_SIZE {
                for j in 0..half {
                    let w = twiddles[tw_base + j];
                    let u = buf[k + j];
                    let v = buf[k + j + half].mul(w);
                    buf[k + j] = u.add(v);
                    buf[k + j + half] = u.sub(v);
                }
                k += step;
            }
            tw_base += half;
            half = step;
        }
        if inverse {
            let scale = 1.0 / FFT_SIZE as f64;
            for c in buf.iter_mut() {
                c.re *= scale;
                c.im *= scale;
            }
        }
    }
}

/// Parse a RIFF/WAVE impulse response file into stereo `f64` vectors (`left`, `right`).
/// Supports 16/24/32-bit signed integer PCM, 32/64-bit IEEE float, and `WAVE_FORMAT_EXTENSIBLE`.
pub fn parse_wav_ir(bytes: &[u8]) -> Result<WavImpulse, String> {
    if bytes.len() < 44 {
        return Err("WAV file is too small".to_string());
    }
    if bytes.len() > MAX_IR_BYTES {
        return Err(format!(
            "WAV IR exceeds maximum size ({} MB)",
            MAX_IR_BYTES / (1024 * 1024)
        ));
    }
    if &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("File is not a valid RIFF/WAVE audio file".to_string());
    }

    let mut fmt_tag: u16 = 0;
    let mut channels: u16 = 0;
    let mut sample_rate: u32 = 0;
    let mut bits_per_sample: u16 = 0;
    let mut block_align: u16 = 0;
    let mut has_fmt = false;
    let mut data_slice: Option<&[u8]> = None;

    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let chunk_size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        pos += 8;
        if pos + chunk_size > bytes.len() {
            // Allow slightly truncated final data chunk if header length overshoots EOF.
            if id == b"data" && pos < bytes.len() {
                data_slice = Some(&bytes[pos..]);
                break;
            }
            return Err("WAV chunk extends past end of file".to_string());
        }
        let chunk = &bytes[pos..pos + chunk_size];
        if id == b"fmt " {
            if chunk.len() < 16 {
                return Err("WAV fmt chunk is truncated".to_string());
            }
            fmt_tag = u16::from_le_bytes([chunk[0], chunk[1]]);
            channels = u16::from_le_bytes([chunk[2], chunk[3]]);
            sample_rate = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
            block_align = u16::from_le_bytes([chunk[12], chunk[13]]);
            bits_per_sample = u16::from_le_bytes([chunk[14], chunk[15]]);
            if fmt_tag == 0xFFFE {
                // WAVE_FORMAT_EXTENSIBLE: subformat GUID starts at offset 24 (first u16 is tag).
                if chunk.len() < 40 {
                    return Err("WAV extensible fmt chunk is truncated".to_string());
                }
                fmt_tag = u16::from_le_bytes([chunk[24], chunk[25]]);
            }
            has_fmt = true;
        } else if id == b"data" {
            data_slice = Some(chunk);
        }
        pos += chunk_size + (chunk_size & 1);
    }

    if !has_fmt {
        return Err("WAV file is missing fmt chunk".to_string());
    }
    let data = data_slice.ok_or_else(|| "WAV file is missing data chunk".to_string())?;
    if channels == 0 || channels > 8 {
        return Err(format!("Unsupported WAV channel count: {channels}"));
    }
    if !(8_000..=768_000).contains(&sample_rate) {
        return Err(format!("Unsupported WAV sample rate: {sample_rate} Hz"));
    }
    let bytes_per_sample = (bits_per_sample / 8) as usize;
    let expected_align = (channels as usize).saturating_mul(bytes_per_sample);
    if bytes_per_sample == 0 || (block_align as usize) < expected_align {
        return Err(format!(
            "Invalid WAV bit depth/block alignment ({bits_per_sample}-bit)"
        ));
    }
    let is_float = match (fmt_tag, bits_per_sample) {
        (1, 16 | 24 | 32) => false,
        (3, 32 | 64) => true,
        _ => {
            return Err(format!(
                "Unsupported WAV format (tag={fmt_tag}, {bits_per_sample}-bit); use 16/24/32-bit PCM or 32/64-bit IEEE float"
            ));
        }
    };

    let frame_stride = block_align as usize;
    let total_frames = data.len() / frame_stride;
    if total_frames == 0 {
        return Err("WAV IR contains zero audio frames".to_string());
    }
    let frames = total_frames.min(MAX_IR_SAMPLES_PER_CH);
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);

    let decode = |sample_bytes: &[u8]| -> f64 {
        let v = if is_float {
            match bits_per_sample {
                32 => f64::from(f32::from_le_bytes(sample_bytes[..4].try_into().unwrap())),
                64 => f64::from_le_bytes(sample_bytes[..8].try_into().unwrap()),
                _ => 0.0,
            }
        } else {
            match bits_per_sample {
                16 => f64::from(i16::from_le_bytes([sample_bytes[0], sample_bytes[1]])) / 32768.0,
                24 => {
                    let raw = (i32::from(sample_bytes[0]))
                        | (i32::from(sample_bytes[1]) << 8)
                        | (i32::from(sample_bytes[2] as i8) << 16);
                    f64::from(raw) / 8_388_608.0
                }
                32 => {
                    f64::from(i32::from_le_bytes(sample_bytes[..4].try_into().unwrap()))
                        / 2_147_483_648.0
                }
                _ => 0.0,
            }
        };
        if v.is_finite() { v } else { 0.0 }
    };

    for i in 0..frames {
        let frame_start = i * frame_stride;
        let l = decode(&data[frame_start..frame_start + bytes_per_sample]);
        let r = if channels >= 2 {
            let r_start = frame_start + bytes_per_sample;
            decode(&data[r_start..r_start + bytes_per_sample])
        } else {
            l
        };
        left.push(l);
        right.push(r);
    }

    // Trim trailing silence so padded IR files don't waste FFT partitions.
    let trim_len = left
        .iter()
        .zip(right.iter())
        .rposition(|(&l, &r)| l.abs() > 1e-9 || r.abs() > 1e-9)
        .map(|idx| idx + 1)
        .unwrap_or(1);
    left.truncate(trim_len);
    right.truncate(trim_len);

    Ok(WavImpulse {
        info: WavIrInfo {
            sample_rate,
            channels,
            frames: trim_len,
            bits_per_sample,
        },
        left,
        right,
    })
}

/// Validates raw WAV bytes and returns concise IR metadata without building FFT partitions.
pub fn validate_wav_ir(bytes: &[u8]) -> Result<WavIrInfo, String> {
    parse_wav_ir(bytes).map(|imp| imp.info)
}

/// Resamples a discrete impulse response to `dst_rate` using Catmull-Rom cubic interpolation
/// and applies `src_rate / dst_rate` gain scaling so discrete convolution DC/passband gain
/// remains invariant across sample rates.
fn resample_ir_channel(samples: &[f64], src_rate: u32, dst_rate: f64) -> Vec<f64> {
    if samples.is_empty() {
        return vec![1.0];
    }
    let src_f = f64::from(src_rate);
    if (src_f - dst_rate).abs() < 0.5 {
        return samples.to_vec();
    }
    let ratio = dst_rate / src_f;
    let out_len = ((samples.len() as f64) * ratio)
        .round()
        .clamp(1.0, MAX_IR_SAMPLES_PER_CH as f64) as usize;
    let gain_scale = src_f / dst_rate;
    let mut out = Vec::with_capacity(out_len);
    let sample_at = |idx: isize| -> f64 {
        if idx < 0 || (idx as usize) >= samples.len() {
            0.0
        } else {
            samples[idx as usize]
        }
    };
    for i in 0..out_len {
        let pos = (i as f64) / ratio;
        let idx = pos.floor() as isize;
        let t = pos - (idx as f64);
        let p0 = sample_at(idx - 1);
        let p1 = sample_at(idx);
        let p2 = sample_at(idx + 1);
        let p3 = sample_at(idx + 2);
        // Catmull-Rom spline
        let t2 = t * t;
        let t3 = t2 * t;
        let val = 0.5
            * ((2.0 * p1)
                + (-p0 + p2) * t
                + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
                + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3);
        out.push(if val.is_finite() {
            val * gain_scale
        } else {
            0.0
        });
    }
    out
}

struct ChannelConvolver {
    partitions_h: Vec<[Complex; FFT_SIZE]>,
    fdl: Vec<[Complex; FFT_SIZE]>,
    fdl_head: usize,
    in_prev: [f64; BLOCK_SIZE],
    in_curr: [f64; BLOCK_SIZE],
    out_buf: [f64; BLOCK_SIZE],
    fft_work: [Complex; FFT_SIZE],
    accum: [Complex; FFT_SIZE],
}

impl ChannelConvolver {
    fn new(ir: &[f64], plan: &FftPlan) -> Self {
        let num_partitions = ir.len().div_ceil(BLOCK_SIZE).max(1);
        let mut partitions_h = Vec::with_capacity(num_partitions);
        for p in 0..num_partitions {
            let mut h_fft = [Complex::default(); FFT_SIZE];
            let start = p * BLOCK_SIZE;
            let end = (start + BLOCK_SIZE).min(ir.len());
            for (slot, &sample) in h_fft[..end - start].iter_mut().zip(&ir[start..end]) {
                slot.re = sample;
            }
            plan.transform(&mut h_fft, false);
            partitions_h.push(h_fft);
        }
        Self {
            fdl: vec![[Complex::default(); FFT_SIZE]; num_partitions],
            partitions_h,
            fdl_head: 0,
            in_prev: [0.0; BLOCK_SIZE],
            in_curr: [0.0; BLOCK_SIZE],
            out_buf: [0.0; BLOCK_SIZE],
            fft_work: [Complex::default(); FFT_SIZE],
            accum: [Complex::default(); FFT_SIZE],
        }
    }

    fn reset(&mut self) {
        for slot in &mut self.fdl {
            slot.fill(Complex::default());
        }
        self.fdl_head = 0;
        self.in_prev.fill(0.0);
        self.in_curr.fill(0.0);
        self.out_buf.fill(0.0);
    }

    /// Runs one overlap-save FFT block on `[in_prev, in_curr]` and populates `out_buf`.
    fn process_block(&mut self, plan: &FftPlan) {
        for (dst, &src) in self.fft_work[..BLOCK_SIZE]
            .iter_mut()
            .zip(self.in_prev.iter())
        {
            *dst = Complex { re: src, im: 0.0 };
        }
        for (dst, &src) in self.fft_work[BLOCK_SIZE..]
            .iter_mut()
            .zip(self.in_curr.iter())
        {
            *dst = Complex { re: src, im: 0.0 };
        }
        plan.transform(&mut self.fft_work, false);
        self.fdl[self.fdl_head] = self.fft_work;

        self.accum.fill(Complex::default());
        let num_p = self.partitions_h.len();
        let mut idx = self.fdl_head;
        for h in &self.partitions_h {
            let x = &self.fdl[idx];
            for (acc, (&xv, &hv)) in self.accum.iter_mut().zip(x.iter().zip(h.iter())) {
                acc.mac(xv, hv);
            }
            idx = if idx == 0 { num_p - 1 } else { idx - 1 };
        }

        plan.transform(&mut self.accum, true);
        for (dst, src) in self.out_buf.iter_mut().zip(&self.accum[BLOCK_SIZE..]) {
            let v = if src.re.is_finite() && src.re.abs() >= 1.0e-30 {
                src.re
            } else {
                0.0
            };
            *dst = v;
        }

        self.fdl_head = (self.fdl_head + 1) % num_p;
        self.in_prev = self.in_curr;
    }
}

pub struct PartitionedConvolver {
    plan: FftPlan,
    left: ChannelConvolver,
    right: ChannelConvolver,
    /// Dry delay line matching the 1-block (`BLOCK_SIZE`) overlap-save latency so
    /// dry/wet blending is phase-aligned with zero comb filtering.
    dry_delay_l: [f64; BLOCK_SIZE],
    dry_delay_r: [f64; BLOCK_SIZE],
    pos: usize,
    wet_gain: f64,
    dry_gain: f64,
}

impl PartitionedConvolver {
    pub fn from_wav_bytes(
        wav_bytes: &[u8],
        sample_rate_hz: f64,
        mix: f64,
        gain_db: f64,
    ) -> Result<Self, String> {
        let imp = parse_wav_ir(wav_bytes)?;
        let left_ir = resample_ir_channel(&imp.left, imp.info.sample_rate, sample_rate_hz);
        let right_ir = if imp.info.channels >= 2 {
            resample_ir_channel(&imp.right, imp.info.sample_rate, sample_rate_hz)
        } else {
            left_ir.clone()
        };
        Ok(Self::from_impulse(&left_ir, &right_ir, mix, gain_db))
    }

    pub fn from_impulse(left_ir: &[f64], right_ir: &[f64], mix: f64, gain_db: f64) -> Self {
        let mix = if mix.is_finite() {
            mix.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let gain_db = if gain_db.is_finite() {
            gain_db.clamp(-24.0, 24.0)
        } else {
            0.0
        };
        let wet_scale = 10.0_f64.powf(gain_db / 20.0);
        let plan = FftPlan::new();
        let left = ChannelConvolver::new(left_ir, &plan);
        let right = ChannelConvolver::new(right_ir, &plan);
        Self {
            plan,
            left,
            right,
            dry_delay_l: [0.0; BLOCK_SIZE],
            dry_delay_r: [0.0; BLOCK_SIZE],
            pos: 0,
            wet_gain: mix * wet_scale,
            dry_gain: 1.0 - mix,
        }
    }

    pub fn reset(&mut self) {
        self.left.reset();
        self.right.reset();
        self.dry_delay_l.fill(0.0);
        self.dry_delay_r.fill(0.0);
        self.pos = 0;
    }

    #[inline]
    pub fn process_stereo(&mut self, in_l: f64, in_r: f64) -> (f64, f64) {
        let idx = self.pos;
        let wet_l = self.left.out_buf[idx];
        let wet_r = self.right.out_buf[idx];
        let dry_l = self.dry_delay_l[idx];
        let dry_r = self.dry_delay_r[idx];

        self.left.in_curr[idx] = in_l;
        self.right.in_curr[idx] = in_r;
        self.dry_delay_l[idx] = in_l;
        self.dry_delay_r[idx] = in_r;
        self.pos = idx + 1;

        if self.pos == BLOCK_SIZE {
            self.left.process_block(&self.plan);
            self.right.process_block(&self.plan);
            self.pos = 0;
        }

        (
            dry_l * self.dry_gain + wet_l * self.wet_gain,
            dry_r * self.dry_gain + wet_r * self.wet_gain,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_wav_f32(sample_rate: u32, channels: u16, interleaved: &[f32]) -> Vec<u8> {
        let data_bytes = (interleaved.len() * 4) as u32;
        let riff_size = 36 + data_bytes;
        let block_align = channels * 4;
        let byte_rate = sample_rate * u32::from(block_align);
        let mut out = Vec::with_capacity(44 + data_bytes as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&riff_size.to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&byte_rate.to_le_bytes());
        out.extend_from_slice(&block_align.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        for &s in interleaved {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }

    fn encode_wav_pcm16(sample_rate: u32, channels: u16, interleaved: &[i16]) -> Vec<u8> {
        let data_bytes = (interleaved.len() * 2) as u32;
        let riff_size = 36 + data_bytes;
        let block_align = channels * 2;
        let byte_rate = sample_rate * u32::from(block_align);
        let mut out = Vec::with_capacity(44 + data_bytes as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&riff_size.to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&byte_rate.to_le_bytes());
        out.extend_from_slice(&block_align.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        for &s in interleaved {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }

    #[test]
    fn fft_roundtrip_is_exact() {
        let plan = FftPlan::new();
        let mut buf = [Complex::default(); FFT_SIZE];
        for (i, c) in buf.iter_mut().enumerate() {
            c.re = ((i as f64) * 0.13).sin();
            c.im = ((i as f64) * 0.07).cos();
        }
        let orig = buf;
        plan.transform(&mut buf, false);
        plan.transform(&mut buf, true);
        for (a, b) in orig.iter().zip(buf.iter()) {
            assert!((a.re - b.re).abs() < 1e-12);
            assert!((a.im - b.im).abs() < 1e-12);
        }
    }

    #[test]
    fn multi_partition_convolver_matches_direct_time_domain_convolution() {
        // 700-tap IR spans 3 partitions (256 + 256 + 188) to exercise the FDL ring buffer.
        let ir_l: Vec<f64> = (0..700)
            .map(|k| (-0.006 * k as f64).exp() * (0.23 * k as f64).cos() * 0.1)
            .collect();
        let ir_r: Vec<f64> = (0..700)
            .map(|k| (-0.008 * k as f64).exp() * (0.17 * k as f64).sin() * 0.1)
            .collect();
        let mut conv = PartitionedConvolver::from_impulse(&ir_l, &ir_r, 1.0, 0.0);

        let n = 1600usize;
        let x_l: Vec<f64> = (0..n).map(|i| (0.11 * i as f64).sin()).collect();
        let x_r: Vec<f64> = (0..n).map(|i| (0.19 * i as f64).cos()).collect();

        let mut out_l = Vec::with_capacity(n);
        let mut out_r = Vec::with_capacity(n);
        for i in 0..n {
            let (yl, yr) = conv.process_stereo(x_l[i], x_r[i]);
            out_l.push(yl);
            out_r.push(yr);
        }

        // Output is delayed by exactly BLOCK_SIZE samples.
        for i in 0..(n - BLOCK_SIZE) {
            let mut ref_l = 0.0;
            let mut ref_r = 0.0;
            let k_max = ir_l.len().min(i + 1);
            for k in 0..k_max {
                ref_l += ir_l[k] * x_l[i - k];
                ref_r += ir_r[k] * x_r[i - k];
            }
            assert!(
                (out_l[i + BLOCK_SIZE] - ref_l).abs() < 1e-10,
                "L mismatch at {i}: got {} expected {ref_l}",
                out_l[i + BLOCK_SIZE]
            );
            assert!(
                (out_r[i + BLOCK_SIZE] - ref_r).abs() < 1e-10,
                "R mismatch at {i}: got {} expected {ref_r}",
                out_r[i + BLOCK_SIZE]
            );
        }
    }

    #[test]
    fn wav_parser_and_resampler_preserve_stereo_and_dc_gain() {
        let wav = encode_wav_f32(48_000, 2, &[1.0, 0.0, 0.0, -0.5]);
        let parsed = parse_wav_ir(&wav).expect("f32 stereo wav");
        assert_eq!(parsed.info.sample_rate, 48_000);
        assert_eq!(parsed.info.channels, 2);
        assert_eq!(parsed.info.frames, 2);
        assert!((parsed.left[0] - 1.0).abs() < 1e-6);
        assert!((parsed.right[1] + 0.5).abs() < 1e-6);

        let pcm = encode_wav_pcm16(44_100, 1, &[16384, 8192, 0, 0]);
        let parsed_pcm = parse_wav_ir(&pcm).expect("pcm16 mono wav");
        assert_eq!(parsed_pcm.info.frames, 2); // trailing zeros trimmed
        assert!((parsed_pcm.left[0] - 0.5).abs() < 1e-4);
        assert_eq!(parsed_pcm.left, parsed_pcm.right);

        // Resampling a smooth impulse from 44.1 kHz to 96 kHz preserves DC gain (~sum).
        let smooth: Vec<f64> = (0..64)
            .map(|i| {
                let x = (i as f64 - 31.5) / 8.0;
                (-0.5 * x * x).exp()
            })
            .collect();
        let orig_sum: f64 = smooth.iter().sum();
        let resampled = resample_ir_channel(&smooth, 44_100, 96_000.0);
        let new_sum: f64 = resampled.iter().sum();
        assert!(
            ((new_sum - orig_sum) / orig_sum).abs() < 0.02,
            "DC gain drifted: orig={orig_sum}, resampled={new_sum}"
        );
    }

    #[test]
    fn dry_wet_mix_is_phase_aligned() {
        let mut conv = PartitionedConvolver::from_impulse(&[1.0], &[1.0], 0.5, 0.0);
        let mut out = Vec::new();
        for i in 0..600 {
            let x = (0.2 * i as f64).sin();
            out.push(conv.process_stereo(x, x).0);
        }
        // With unit impulse + 50% dry/wet and matched dry delay, output equals delayed input.
        for (i, &val) in out.iter().enumerate().skip(BLOCK_SIZE) {
            let expected = (0.2 * (i - BLOCK_SIZE) as f64).sin();
            assert!((val - expected).abs() < 1e-10, "mismatch at {i}");
        }
    }
}
