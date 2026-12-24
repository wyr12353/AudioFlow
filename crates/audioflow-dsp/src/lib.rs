use std::f64::consts::TAU;

pub const MAX_BANDS: usize = 32;
pub const MIN_SAMPLE_RATE: f64 = 8_000.0;
pub const MAX_SAMPLE_RATE: f64 = 768_000.0;
pub const MAX_CHANNELS: u32 = 32;

/// Valid Q range for peaking / low-pass / high-pass biquads.
pub const MIN_FILTER_Q: f64 = 0.05;
pub const MAX_FILTER_Q: f64 = 64.0;
/// For shelving filters the user-facing Q field is the RBJ shelf slope.
/// The RBJ shelf formula is only well behaved for slope <= 1: larger slopes
/// drive the denominator poles onto the unit circle (q >= ~5 at +12 dB) and
/// produce an undamped, ever-growing resonance. Clamp shelves to a stable,
/// overshoot-free range and share the same clamp across every backend.
pub const MIN_SHELF_SLOPE: f64 = 0.1;
pub const MAX_SHELF_SLOPE: f64 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum FilterKind {
    Peaking,
    LowShelf,
    HighShelf,
    LowPass,
    HighPass,
}

impl FilterKind {
    fn from_code(code: u32) -> Option<Self> {
        match code {
            0 => Some(Self::Peaking),
            1 => Some(Self::LowShelf),
            2 => Some(Self::HighShelf),
            3 => Some(Self::LowPass),
            4 => Some(Self::HighPass),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct BandSpec {
    pub kind: FilterKind,
    pub enabled: bool,
    pub frequency_hz: f64,
    pub gain_db: f64,
    pub q: f64,
}

/// Normalized RBJ biquad coefficients (`a0` folded into the others).
/// Transfer function: `(b0 + b1 z^-1 + b2 z^-2) / (1 + a1 z^-1 + a2 z^-2)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BiquadCoeffs {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

impl BiquadCoeffs {
    pub const IDENTITY: Self = Self {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    /// Finite coefficients whose denominator `z^2 + a1 z + a2` has both poles
    /// strictly inside the unit circle (Jury test).
    pub fn is_stable(self) -> bool {
        self.b0.is_finite()
            && self.b1.is_finite()
            && self.b2.is_finite()
            && self.a1.is_finite()
            && self.a2.is_finite()
            && self.a2.abs() < 1.0
            && 1.0 + self.a1 + self.a2 > 1.0e-9
            && 1.0 - self.a1 + self.a2 > 1.0e-9
    }

    pub fn is_identity(self) -> bool {
        self.b0 == 1.0
            && self.b1 == 0.0
            && self.b2 == 0.0
            && self.a1 == 0.0
            && self.a2 == 0.0
    }
}

/// Single shared source of RBJ Audio EQ Cookbook biquad coefficients for the
/// Soft EQ real-time DSP (and slope-based shelf backends).
///
/// For `LowShelf` / `HighShelf`, `q` is the shelf slope parameter. It is clamped
/// to `MIN_SHELF_SLOPE..=MAX_SHELF_SLOPE` before evaluating the shelf alpha so
/// the radicand can never reach zero (poles on the unit circle) regardless of
/// gain. Returns `None` for non-finite / degenerate input or an unstable result.
/// Use [`compute_rbj_q_coeffs`] for hardware shelves parameterized by resonant Q.
pub fn compute_rbj_coeffs(
    frequency_hz: f64,
    gain_db: f64,
    q: f64,
    kind: FilterKind,
    sample_rate: f64,
) -> Option<BiquadCoeffs> {
    compute_rbj_impl(frequency_hz, gain_db, q, kind, sample_rate, true)
}

/// RBJ biquad coefficients with **resonant Q** parameterization for shelving
/// filters (`alpha = sin(w0) / (2*Q)`), which is unconditionally stable for any
/// `Q > 0` and matches hardware PEQ chips that take shelf Q directly. Non-shelf
/// kinds are identical to [`compute_rbj_coeffs`].
pub fn compute_rbj_q_coeffs(
    frequency_hz: f64,
    gain_db: f64,
    q: f64,
    kind: FilterKind,
    sample_rate: f64,
) -> Option<BiquadCoeffs> {
    compute_rbj_impl(frequency_hz, gain_db, q, kind, sample_rate, false)
}

fn compute_rbj_impl(
    frequency_hz: f64,
    gain_db: f64,
    q: f64,
    kind: FilterKind,
    sample_rate: f64,
    shelf_uses_slope: bool,
) -> Option<BiquadCoeffs> {
    if !(frequency_hz.is_finite()
        && gain_db.is_finite()
        && q.is_finite()
        && sample_rate.is_finite())
        || frequency_hz <= 0.0
        || q <= 0.0
        || sample_rate <= 0.0
    {
        return None;
    }

    let frequency_hz = frequency_hz.clamp(1.0, sample_rate * 0.49);
    let gain_db = gain_db.clamp(-60.0, 60.0);
    let has_gain = matches!(
        kind,
        FilterKind::Peaking | FilterKind::LowShelf | FilterKind::HighShelf
    );
    if has_gain && gain_db.abs() < 0.0001 {
        return Some(BiquadCoeffs::IDENTITY);
    }

    let shelf = matches!(kind, FilterKind::LowShelf | FilterKind::HighShelf);
    let q = if shelf && shelf_uses_slope {
        q.clamp(MIN_SHELF_SLOPE, MAX_SHELF_SLOPE)
    } else {
        q.clamp(MIN_FILTER_Q, MAX_FILTER_Q)
    };
    let amplitude = 10.0_f64.powf(gain_db / 40.0);
    let w0 = TAU * frequency_hz / sample_rate;
    let sin_w0 = w0.sin();
    let cos_w0 = w0.cos();
    let alpha = sin_w0 / (2.0 * q);

    let (b0, b1, b2, a0, a1, a2) = match kind {
        FilterKind::LowShelf | FilterKind::HighShelf => {
            // Slope mode clamps S <= 1 above, so `inner >= 2` always holds; Q mode
            // uses resonant `alpha` directly and is stable for every Q > 0.
            let shelf_alpha = if shelf_uses_slope {
                let inner = ((amplitude + 1.0 / amplitude) * (1.0 / q - 1.0) + 2.0).max(0.0);
                (sin_w0 / 2.0) * inner.sqrt()
            } else {
                alpha
            };
            let two_sqrt_a_alpha = 2.0 * amplitude.sqrt() * shelf_alpha;
            if kind == FilterKind::LowShelf {
                (
                    amplitude * ((amplitude + 1.0) - (amplitude - 1.0) * cos_w0 + two_sqrt_a_alpha),
                    2.0 * amplitude * ((amplitude - 1.0) - (amplitude + 1.0) * cos_w0),
                    amplitude * ((amplitude + 1.0) - (amplitude - 1.0) * cos_w0 - two_sqrt_a_alpha),
                    (amplitude + 1.0) + (amplitude - 1.0) * cos_w0 + two_sqrt_a_alpha,
                    -2.0 * ((amplitude - 1.0) + (amplitude + 1.0) * cos_w0),
                    (amplitude + 1.0) + (amplitude - 1.0) * cos_w0 - two_sqrt_a_alpha,
                )
            } else {
                (
                    amplitude * ((amplitude + 1.0) + (amplitude - 1.0) * cos_w0 + two_sqrt_a_alpha),
                    -2.0 * amplitude * ((amplitude - 1.0) + (amplitude + 1.0) * cos_w0),
                    amplitude * ((amplitude + 1.0) + (amplitude - 1.0) * cos_w0 - two_sqrt_a_alpha),
                    (amplitude + 1.0) - (amplitude - 1.0) * cos_w0 + two_sqrt_a_alpha,
                    2.0 * ((amplitude - 1.0) - (amplitude + 1.0) * cos_w0),
                    (amplitude + 1.0) - (amplitude - 1.0) * cos_w0 - two_sqrt_a_alpha,
                )
            }
        }
        FilterKind::LowPass => {
            let k = 1.0 - cos_w0;
            (k / 2.0, k, k / 2.0, 1.0 + alpha, -2.0 * cos_w0, 1.0 - alpha)
        }
        FilterKind::HighPass => {
            let k = 1.0 + cos_w0;
            (
                k / 2.0,
                -k,
                k / 2.0,
                1.0 + alpha,
                -2.0 * cos_w0,
                1.0 - alpha,
            )
        }
        FilterKind::Peaking => (
            1.0 + alpha * amplitude,
            -2.0 * cos_w0,
            1.0 - alpha * amplitude,
            1.0 + alpha / amplitude,
            -2.0 * cos_w0,
            1.0 - alpha / amplitude,
        ),
    };

    if !a0.is_finite() || a0.abs() < 1.0e-18 {
        return None;
    }
    let coeffs = BiquadCoeffs {
        b0: b0 / a0,
        b1: b1 / a0,
        b2: b2 / a0,
        a1: a1 / a0,
        a2: a2 / a0,
    };
    coeffs.is_stable().then_some(coeffs)
}

#[derive(Debug, Clone)]
struct ChannelChain {
    coeffs: [BiquadCoeffs; MAX_BANDS],
    count: usize,
    z1: [f64; MAX_BANDS],
    z2: [f64; MAX_BANDS],
}

impl ChannelChain {
    fn new(bands: &[BandSpec], sample_rate: f64) -> Self {
        let mut coeffs = [BiquadCoeffs::IDENTITY; MAX_BANDS];
        let mut count = 0;

        for band in bands.iter().take(MAX_BANDS) {
            let Some(coeff) = compile_band(*band, sample_rate) else {
                continue;
            };
            if let Some(slot) = coeffs.get_mut(count) {
                *slot = coeff;
                count += 1;
            }
        }

        Self {
            coeffs,
            count,
            z1: [0.0; MAX_BANDS],
            z2: [0.0; MAX_BANDS],
        }
    }

    #[inline]
    fn process(&mut self, input: f64) -> f64 {
        let mut sample = input;
        for index in 0..self.count {
            let coeff = self.coeffs[index];
            let output = coeff.b0 * sample + self.z1[index];
            let next_z1 = coeff.b1 * sample - coeff.a1 * output + self.z2[index];
            let next_z2 = coeff.b2 * sample - coeff.a2 * output;
            self.z1[index] = flush_denormal(next_z1);
            self.z2[index] = flush_denormal(next_z2);
            sample = output;
        }
        sample
    }

    fn reset(&mut self) {
        self.z1.fill(0.0);
        self.z2.fill(0.0);
    }
}

#[inline]
fn flush_denormal(value: f64) -> f64 {
    if value.abs() < 1.0e-30 {
        0.0
    } else {
        value
    }
}

fn compile_band(band: BandSpec, sample_rate: f64) -> Option<BiquadCoeffs> {
    if !band.enabled {
        return None;
    }
    let coeffs = compute_rbj_coeffs(
        band.frequency_hz,
        band.gain_db,
        band.q,
        band.kind,
        sample_rate,
    )?;
    (!coeffs.is_identity()).then_some(coeffs)
}

pub struct DspProcessor {
    channels: usize,
    sample_rate: f64,
    global_gain: f64,
    chains: Vec<ChannelChain>,
    bypass: bool,
}

impl DspProcessor {
    pub fn new(
        sample_rate_hz: f64,
        channels: u32,
        global_gain_db: f64,
        left_bands: &[BandSpec],
        right_bands: &[BandSpec],
    ) -> Option<Self> {
        if !sample_rate_hz.is_finite()
            || !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&sample_rate_hz)
            || channels == 0
            || channels > MAX_CHANNELS
        {
            return None;
        }

        // AudioFlow's Soft EQ exposes -60..0 dB preamp; never accept positive
        // or extreme gain from a tampered shared snapshot.
        let gain_db = if global_gain_db.is_finite() {
            global_gain_db.clamp(-60.0, 0.0)
        } else {
            0.0
        };
        let global_gain = 10.0_f64.powf(gain_db / 20.0);
        let dual_channel = !right_bands.is_empty();
        let left = ChannelChain::new(left_bands, sample_rate_hz);
        let right = if dual_channel {
            ChannelChain::new(right_bands, sample_rate_hz)
        } else {
            left.clone()
        };
        let bypass = left.count == 0 && (!dual_channel || right.count == 0) && global_gain == 1.0;
        let chains = (0..channels as usize)
            .map(|channel| {
                if channel == 1 && dual_channel {
                    right.clone()
                } else {
                    left.clone()
                }
            })
            .collect();

        Some(Self {
            channels: channels as usize,
            sample_rate: sample_rate_hz,
            global_gain,
            chains,
            bypass,
        })
    }

    pub fn sample_rate_hz(&self) -> f64 {
        self.sample_rate
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn is_bypass(&self) -> bool {
        self.bypass
    }

    pub fn reset(&mut self) {
        for chain in &mut self.chains {
            chain.reset();
        }
    }

    pub fn process_interleaved(&mut self, input: &[f32], output: &mut [f32]) -> bool {
        if !input.len().is_multiple_of(self.channels) || output.len() != input.len() {
            return false;
        }

        if self.bypass {
            for (destination, source) in output.iter_mut().zip(input.iter()) {
                *destination = if source.is_finite() { *source } else { 0.0 };
            }
            return true;
        }

        for (source_frame, destination_frame) in input
            .chunks_exact(self.channels)
            .zip(output.chunks_exact_mut(self.channels))
        {
            for channel in 0..self.channels {
                destination_frame[channel] =
                    self.process_channel_sample(channel, source_frame[channel]);
            }
        }
        true
    }

    pub fn process_interleaved_in_place(&mut self, buffer: &mut [f32]) -> bool {
        if !buffer.len().is_multiple_of(self.channels) {
            return false;
        }
        if self.bypass {
            return true;
        }

        for frame in buffer.chunks_exact_mut(self.channels) {
            for (channel, sample) in frame.iter_mut().enumerate() {
                *sample = self.process_channel_sample(channel, *sample);
            }
        }
        true
    }

    #[inline]
    fn process_channel_sample(&mut self, channel: usize, source: f32) -> f32 {
        match self.chains.get_mut(channel) {
            Some(chain) => {
                // A single non-finite input sample would latch z1/z2 to NaN
                // forever; reject it instead of poisoning the chain.
                let input = if source.is_finite() {
                    f64::from(source)
                } else {
                    0.0
                };
                let output = chain.process(input * self.global_gain);
                if !output.is_finite() {
                    chain.reset();
                    return 0.0;
                }
                output.clamp(-1.0, 1.0) as f32
            }
            // Defensive: channels are validated in `new`, but never panic on the
            // real-time path if a future caller violates the invariant.
            None => {
                if source.is_finite() {
                    source
                } else {
                    0.0
                }
            }
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AudioFlowDspBand {
    pub filter_type: u32,
    pub enabled: u32,
    pub frequency_hz: f64,
    pub gain_db: f64,
    pub q: f64,
}

fn ffi_band(band: AudioFlowDspBand) -> Option<BandSpec> {
    Some(BandSpec {
        kind: FilterKind::from_code(band.filter_type)?,
        enabled: band.enabled != 0,
        frequency_hz: band.frequency_hz,
        gain_db: band.gain_db,
        q: band.q,
    })
}

#[no_mangle]
#[allow(clippy::missing_safety_doc)]
pub unsafe extern "C" fn audioflow_dsp_create(
    sample_rate_hz: f64,
    channels: u32,
    global_gain_db: f64,
    left_bands: *const AudioFlowDspBand,
    left_count: u32,
    right_bands: *const AudioFlowDspBand,
    right_count: u32,
) -> *mut DspProcessor {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let left_len = left_count as usize;
        let right_len = right_count as usize;
        if left_len > MAX_BANDS
            || right_len > MAX_BANDS
            || (left_len != 0 && left_bands.is_null())
            || (right_len != 0 && right_bands.is_null())
        {
            return std::ptr::null_mut();
        }

        let left_raw = if left_len == 0 {
            &[][..]
        } else {
            std::slice::from_raw_parts(left_bands, left_len)
        };
        let right_raw = if right_len == 0 {
            &[][..]
        } else {
            std::slice::from_raw_parts(right_bands, right_len)
        };

        let mut left = Vec::with_capacity(MAX_BANDS);
        for raw in left_raw.iter().copied().filter_map(ffi_band) {
            left.push(raw);
        }
        let mut right = Vec::with_capacity(MAX_BANDS);
        for raw in right_raw.iter().copied().filter_map(ffi_band) {
            right.push(raw);
        }

        match DspProcessor::new(sample_rate_hz, channels, global_gain_db, &left, &right) {
            Some(processor) => Box::into_raw(Box::new(processor)),
            None => std::ptr::null_mut(),
        }
    }))
    .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
#[allow(clippy::missing_safety_doc)]
pub unsafe extern "C" fn audioflow_dsp_destroy(processor: *mut DspProcessor) {
    if !processor.is_null() {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            drop(Box::from_raw(processor));
        }));
    }
}

#[no_mangle]
#[allow(clippy::missing_safety_doc)]
pub unsafe extern "C" fn audioflow_dsp_reset(processor: *mut DspProcessor) -> u32 {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Some(processor) = processor.as_mut() else {
            return 0;
        };
        processor.reset();
        1
    }))
    .unwrap_or(0)
}

#[no_mangle]
#[allow(clippy::missing_safety_doc)]
pub unsafe extern "C" fn audioflow_dsp_process(
    processor: *mut DspProcessor,
    input: *const f32,
    output: *mut f32,
    frame_count: u32,
) -> u32 {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Some(processor) = processor.as_mut() else {
            return 0;
        };
        if frame_count == 0 {
            return 1;
        }
        if input.is_null() || output.is_null() {
            return 0;
        }
        let Some(sample_count) = (frame_count as usize).checked_mul(processor.channels) else {
            return 0;
        };
        if std::ptr::eq(input, output as *const f32) {
            let buffer = std::slice::from_raw_parts_mut(output, sample_count);
            u32::from(processor.process_interleaved_in_place(buffer))
        } else {
            // Reject partially overlapping buffers: creating two aliasing slices
            // would be undefined behavior in Rust. Exact in-place aliasing is
            // handled above.
            let input_addr = input as usize;
            let output_addr = output as usize;
            let end = output_addr
                .saturating_add(sample_count.saturating_mul(std::mem::size_of::<f32>()));
            if input_addr < end
                && output_addr
                    < input_addr.saturating_add(sample_count * std::mem::size_of::<f32>())
            {
                return 0;
            }
            let input_slice = std::slice::from_raw_parts(input, sample_count);
            let output_slice = std::slice::from_raw_parts_mut(output, sample_count);
            u32::from(processor.process_interleaved(input_slice, output_slice))
        }
    }))
    .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peaking(frequency_hz: f64, gain_db: f64, q: f64) -> BandSpec {
        BandSpec {
            kind: FilterKind::Peaking,
            enabled: true,
            frequency_hz,
            gain_db,
            q,
        }
    }

    fn process_sine(processor: &mut DspProcessor, frequency_hz: f64, amplitude: f32) -> f64 {
        let channels = processor.channels();
        let frames = (processor.sample_rate_hz() as usize).max(48_000);
        let mut input = vec![0.0_f32; frames * channels];
        let mut output = input.clone();
        for frame in 0..frames {
            let phase = TAU * frequency_hz * frame as f64 / processor.sample_rate_hz();
            let sample = (phase.sin() * amplitude as f64) as f32;
            for channel in 0..channels {
                input[frame * channels + channel] = sample;
            }
        }
        assert!(processor.process_interleaved(&input, &mut output));

        let settle_frames = frames / 2;
        let mut energy = 0.0;
        for sample in output
            .iter()
            .skip(settle_frames * channels)
            .step_by(channels)
        {
            energy += (*sample as f64) * (*sample as f64);
        }
        let count = frames - settle_frames;
        (energy / count as f64).sqrt() * std::f64::consts::SQRT_2 / amplitude as f64
    }

    #[test]
    fn bypass_is_bit_exact() {
        let mut processor = DspProcessor::new(48_000.0, 2, 0.0, &[], &[]).unwrap();
        let input: Vec<f32> = (0..2048)
            .map(|index| ((index as f32 * 0.071).sin()).to_bits() as f32)
            .collect();
        let mut output = vec![0.0; input.len()];
        assert!(processor.is_bypass());
        assert!(processor.process_interleaved(&input, &mut output));
        assert!(input
            .iter()
            .zip(output.iter())
            .all(|(left, right)| left.to_bits() == right.to_bits()));
    }

    #[test]
    fn peaking_filter_matches_target_gain() {
        let band = peaking(1_000.0, 6.0, 1.41);
        for sample_rate in [44_100.0, 48_000.0, 96_000.0, 192_000.0] {
            let mut processor =
                DspProcessor::new(sample_rate, 2, 0.0, std::slice::from_ref(&band), &[]).unwrap();
            let gain_at_1k = 20.0 * process_sine(&mut processor, 1_000.0, 0.1).log10();
            let gain_at_100 = 20.0 * process_sine(&mut processor, 100.0, 0.1).log10();
            assert!(
                (gain_at_1k - 6.0).abs() < 0.08,
                "1 kHz gain at {sample_rate}: {gain_at_1k}"
            );
            assert!(
                gain_at_100.abs() < 0.1,
                "100 Hz gain at {sample_rate}: {gain_at_100}"
            );
        }
    }

    #[test]
    fn dual_channel_bands_are_independent() {
        let left = peaking(1_000.0, 6.0, 1.41);
        let right = peaking(1_000.0, -6.0, 1.41);
        let mut processor = DspProcessor::new(48_000.0, 2, 0.0, &[left], &[right]).unwrap();
        let frames = 96_000;
        let mut input = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let sample = (TAU * 1_000.0 * frame as f64 / 48_000.0).sin() as f32 * 0.1;
            input.extend_from_slice(&[sample, sample]);
        }
        let mut output = vec![0.0; input.len()];
        assert!(processor.process_interleaved(&input, &mut output));

        let mut left_energy = 0.0;
        let mut right_energy = 0.0;
        for frame in output[48_000..].as_chunks::<2>().0 {
            left_energy += (frame[0] as f64).powi(2);
            right_energy += (frame[1] as f64).powi(2);
        }
        let left_gain = 10.0 * (left_energy / right_energy).log10();
        assert!(
            (left_gain - 12.0).abs() < 0.15,
            "left/right delta: {left_gain}"
        );
    }

    #[test]
    fn extra_channels_use_the_selected_curve() {
        let band = peaking(1_000.0, 12.0, 1.41);
        let mut processor =
            DspProcessor::new(48_000.0, 6, 0.0, std::slice::from_ref(&band), &[]).unwrap();
        let frames = 48_000;
        let mut input = Vec::with_capacity(frames * 6);
        for frame in 0..frames {
            let sample = (TAU * 1_000.0 * frame as f64 / 48_000.0).sin() as f32 * 0.1;
            input.extend_from_slice(&[0.0, 0.0, sample, 0.0, 0.0, sample]);
        }
        let mut output = vec![0.0; input.len()];
        assert!(processor.process_interleaved(&input, &mut output));
        let input_rms = input[24_000 * 6..]
            .iter()
            .skip(2)
            .step_by(6)
            .map(|sample| (*sample as f64).powi(2))
            .sum::<f64>();
        let output_rms = output[24_000 * 6..]
            .iter()
            .skip(2)
            .step_by(6)
            .map(|sample| (*sample as f64).powi(2))
            .sum::<f64>();
        let gain_db = 10.0 * (output_rms / input_rms).log10();
        assert!(
            (gain_db - 12.0).abs() < 0.2,
            "extra channel gain: {gain_db}"
        );
        for index in (0..frames * 6).filter(|index| index % 6 != 2 && index % 6 != 5) {
            assert_eq!(output[index], 0.0);
        }
    }

    #[test]
    fn global_gain_applies_to_all_channels() {
        let mut processor = DspProcessor::new(48_000.0, 6, -3.0, &[], &[]).unwrap();
        let mut buffer = [0.25_f32; 6];
        assert!(processor.process_interleaved_in_place(&mut buffer));
        let expected = 0.25_f32 * 10.0_f32.powf(-3.0 / 20.0);
        for sample in &buffer {
            assert!((*sample - expected).abs() < 1.0e-6);
        }
    }

    #[test]
    fn in_place_processing_matches_separate_buffers() {
        let band = peaking(1_000.0, 6.0, 1.41);
        let frames = 48_000;
        let mut input = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let sample = (TAU * 1_000.0 * frame as f64 / 48_000.0).sin() as f32 * 0.1;
            input.extend_from_slice(&[sample, sample]);
        }

        let mut separate =
            DspProcessor::new(48_000.0, 2, 0.0, std::slice::from_ref(&band), &[]).unwrap();
        let mut expected = vec![0.0; input.len()];
        assert!(separate.process_interleaved(&input, &mut expected));

        let mut in_place =
            DspProcessor::new(48_000.0, 2, 0.0, std::slice::from_ref(&band), &[]).unwrap();
        let mut actual = input;
        assert!(in_place.process_interleaved_in_place(&mut actual));
        assert_eq!(expected, actual);
    }

    #[test]
    fn invalid_configuration_is_rejected() {
        assert!(DspProcessor::new(0.0, 2, 0.0, &[], &[]).is_none());
        assert!(DspProcessor::new(48_000.0, 0, 0.0, &[], &[]).is_none());
        assert!(DspProcessor::new(48_000.0, MAX_CHANNELS + 1, 0.0, &[], &[]).is_none());
    }

    #[test]
    fn shelf_filters_stay_strictly_stable_across_q_and_gain_ranges() {
        for kind in [FilterKind::LowShelf, FilterKind::HighShelf] {
            for sample_rate in [44_100.0, 48_000.0, 96_000.0, 192_000.0] {
                for gain in [-12.0, -6.0, -0.5, 0.5, 6.0, 12.0] {
                    for q in [0.1, 0.5, 0.707, 1.0, 1.41, 2.0, 8.0, 64.0] {
                        let c = compute_rbj_coeffs(1_000.0, gain, q, kind, sample_rate)
                            .expect("shelf coefficients");
                        assert!(
                            c.is_stable(),
                            "unstable shelf {kind:?} gain={gain} q={q} fs={sample_rate}: {c:?}"
                        );
                        // Both shelf extremes must stay within the requested gain
                        // (no hidden resonant boost above the shelf gain).
                        let low = crate::tests::mag_db(c, 20.0, sample_rate);
                        let high = crate::tests::mag_db(c, 20_000.0, sample_rate);
                        assert!(low.abs() <= 12.05, "low shelf gain {low} at q={q}");
                        assert!(high.abs() <= 12.05, "high shelf gain {high} at q={q}");
                    }
                }
            }
        }
    }

    #[test]
    fn q_parameterized_shelves_are_stable_and_allow_q_above_one() {
        for kind in [FilterKind::LowShelf, FilterKind::HighShelf] {
            for gain in [-12.0_f64, 12.0] {
                for q in [0.2_f64, 0.707, 1.5, 8.0, 64.0] {
                    let c = compute_rbj_q_coeffs(1_000.0, gain, q, kind, 48_000.0)
                        .expect("q-shelf coefficients");
                    assert!(c.is_stable(), "unstable q-shelf q={q}: {c:?}");
                }
            }
            // Resonant Q shelf with Q=4 differs from slope-clamped S<=1 shelf.
            let q_shelf = compute_rbj_q_coeffs(1_000.0, 12.0, 4.0, kind, 48_000.0).unwrap();
            let slope = compute_rbj_coeffs(1_000.0, 12.0, 4.0, kind, 48_000.0).unwrap();
            assert!((q_shelf.b0 - slope.b0).abs() > 1e-4);
        }
    }

    #[test]
    fn shelf_q_is_clamped_to_the_stable_slope_range() {
        let wide = compute_rbj_coeffs(1_000.0, 12.0, 64.0, FilterKind::LowShelf, 96_000.0)
            .expect("shelf coefficients");
        let max = compute_rbj_coeffs(1_000.0, 12.0, MAX_SHELF_SLOPE, FilterKind::LowShelf, 96_000.0)
            .expect("shelf coefficients");
        assert_eq!(wide, max);
    }

    #[test]
    fn non_finite_input_does_not_poison_filter_state() {
        let band = peaking(1_000.0, 6.0, 1.41);
        let mut processor =
            DspProcessor::new(48_000.0, 1, 0.0, std::slice::from_ref(&band), &[]).unwrap();
        let mut buffer = [f32::NAN, 0.25, 0.0, 0.0];
        assert!(processor.process_interleaved_in_place(&mut buffer));
        assert_eq!(buffer[0], 0.0);
        assert!(buffer.iter().all(|sample| sample.is_finite()));
    }

    fn mag_db(c: BiquadCoeffs, frequency: f64, sample_rate: f64) -> f64 {
        let w = TAU * frequency / sample_rate;
        let cos1 = w.cos();
        let sin1 = w.sin();
        let cos2 = (2.0 * w).cos();
        let sin2 = (2.0 * w).sin();
        let num_re = c.b0 + c.b1 * cos1 + c.b2 * cos2;
        let num_im = -(c.b1 * sin1 + c.b2 * sin2);
        let den_re = 1.0 + c.a1 * cos1 + c.a2 * cos2;
        let den_im = -(c.a1 * sin1 + c.a2 * sin2);
        let mag_sq = (num_re * num_re + num_im * num_im)
            / (den_re * den_re + den_im * den_im).max(1e-18);
        10.0 * mag_sq.max(1e-12).log10()
    }
}
