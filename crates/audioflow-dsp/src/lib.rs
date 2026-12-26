pub mod convolver;

use std::cell::UnsafeCell;
use std::f64::consts::TAU;
use std::sync::atomic::{AtomicU32, Ordering};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum CrossfeedMode {
    Off = 0,
    Default = 1,
    ChuMoy = 2,
    JanMeier = 3,
}

impl CrossfeedMode {
    pub fn from_code(code: u32) -> Self {
        match code {
            1 => Self::Default,
            2 => Self::ChuMoy,
            3 => Self::JanMeier,
            _ => Self::Off,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum ChannelMode {
    Stereo = 0,
    Mono = 1,
    Swap = 2,
}

impl ChannelMode {
    pub fn from_code(code: u32) -> Self {
        match code {
            1 => Self::Mono,
            2 => Self::Swap,
            _ => Self::Stereo,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DspOptions {
    pub limiter_enabled: bool,
    pub crossfeed_mode: CrossfeedMode,
    pub channel_mode: ChannelMode,
    pub loudness_enabled: bool,
    pub balance_db: f64,
    pub loudness_strength: f64,
    pub loudness_ref_volume: f64,
    pub current_volume: f64,
}

impl Default for DspOptions {
    fn default() -> Self {
        Self {
            limiter_enabled: false,
            crossfeed_mode: CrossfeedMode::Off,
            channel_mode: ChannelMode::Stereo,
            loudness_enabled: false,
            balance_db: 0.0,
            loudness_strength: 0.5,
            loudness_ref_volume: 0.75,
            current_volume: 0.75,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Bs2bCrossfeed {
    active: bool,
    pole: f64,
    one_minus_pole: f64,
    cross_dc: f64,
    lp_l: f64,
    lp_r: f64,
}

impl Bs2bCrossfeed {
    fn new(mode: CrossfeedMode, sample_rate: f64) -> Self {
        let (fcut, feed_db) = match mode {
            CrossfeedMode::Off => {
                return Self {
                    active: false,
                    pole: 0.0,
                    one_minus_pole: 1.0,
                    cross_dc: 0.0,
                    lp_l: 0.0,
                    lp_r: 0.0,
                };
            }
            CrossfeedMode::Default => (700.0, 4.5),
            CrossfeedMode::ChuMoy => (700.0, 6.0),
            CrossfeedMode::JanMeier => (650.0, 9.5),
        };
        let pole = (-TAU * fcut / sample_rate).exp().clamp(0.0, 0.9999);
        let g = 10.0_f64.powf(-feed_db / 20.0);
        let cross_dc = g / (1.0 + g);
        Self {
            active: true,
            pole,
            one_minus_pole: 1.0 - pole,
            cross_dc,
            lp_l: 0.0,
            lp_r: 0.0,
        }
    }

    #[inline]
    fn process_stereo(&mut self, l: f64, r: f64) -> (f64, f64) {
        if !self.active {
            return (l, r);
        }
        self.lp_l = flush_denormal(self.one_minus_pole * l + self.pole * self.lp_l);
        self.lp_r = flush_denormal(self.one_minus_pole * r + self.pole * self.lp_r);
        let diff = self.cross_dc * (self.lp_r - self.lp_l);
        (l + diff, r - diff)
    }

    fn reset(&mut self) {
        self.lp_l = 0.0;
        self.lp_r = 0.0;
    }
}

#[derive(Debug, Clone, Copy)]
struct SoftLimiter {
    enabled: bool,
    threshold: f64,
    attack_coeff: f64,
    release_coeff: f64,
    gain: f64,
}

impl SoftLimiter {
    const THRESHOLD: f64 = 0.988_553_094_656_938_9; // -0.1 dBFS

    fn new(enabled: bool, sample_rate: f64) -> Self {
        let attack_coeff = (1.0 - (-1.0 / (sample_rate * 0.0002)).exp()).clamp(0.001, 1.0);
        let release_coeff = (1.0 - (-1.0 / (sample_rate * 0.080)).exp()).clamp(0.00001, 1.0);
        Self {
            enabled,
            threshold: Self::THRESHOLD,
            attack_coeff,
            release_coeff,
            gain: 1.0,
        }
    }

    #[inline]
    fn step_gain(&mut self, frame_peak: f64) -> f64 {
        if !self.enabled {
            return 1.0;
        }
        if !frame_peak.is_finite() {
            return 0.0;
        }
        let target = if frame_peak > self.threshold {
            self.threshold / frame_peak
        } else {
            1.0
        };
        let coeff = if target < self.gain {
            self.attack_coeff
        } else {
            self.release_coeff
        };
        self.gain += (target - self.gain) * coeff;
        if self.gain > 0.99999 {
            self.gain = 1.0;
        }
        self.gain
    }

    #[inline]
    fn soft_ceiling(sample: f64) -> f64 {
        if !sample.is_finite() {
            return 0.0;
        }
        let abs = sample.abs();
        if abs <= Self::THRESHOLD {
            return sample;
        }
        let headroom = 1.0 - Self::THRESHOLD;
        let excess = (abs - Self::THRESHOLD) / headroom;
        let limited = Self::THRESHOLD + headroom * excess.tanh();
        limited.copysign(sample)
    }

    fn reset(&mut self) {
        self.gain = 1.0;
    }
}

fn build_loudness_bands(options: &DspOptions) -> ([BandSpec; 2], usize) {
    let default = BandSpec {
        kind: FilterKind::LowShelf,
        enabled: false,
        frequency_hz: 85.0,
        gain_db: 0.0,
        q: 0.65,
    };
    if !options.loudness_enabled {
        return ([default; 2], 0);
    }
    let strength = if options.loudness_strength.is_finite() {
        options.loudness_strength.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let ref_vol = if options.loudness_ref_volume.is_finite() {
        options.loudness_ref_volume.clamp(0.10, 1.0)
    } else {
        0.75
    };
    let cur_vol = if options.current_volume.is_finite() {
        options.current_volume.clamp(0.02, 1.0)
    } else {
        ref_vol
    };
    if strength <= 0.001 || cur_vol >= ref_vol {
        return ([default; 2], 0);
    }
    let attenuation_db = (20.0 * (ref_vol / cur_vol).log10()).clamp(0.0, 24.0);
    if attenuation_db < 0.25 {
        return ([default; 2], 0);
    }
    let factor = (attenuation_db / 24.0) * strength;
    let low_gain = (9.0 * factor).clamp(0.0, 9.0);
    let high_gain = (3.0 * factor).clamp(0.0, 3.0);
    (
        [
            BandSpec {
                kind: FilterKind::LowShelf,
                enabled: low_gain >= 0.05,
                frequency_hz: 85.0,
                gain_db: low_gain,
                q: 0.65,
            },
            BandSpec {
                kind: FilterKind::HighShelf,
                enabled: high_gain >= 0.05,
                frequency_hz: 9_500.0,
                gain_db: high_gain,
                q: 0.70,
            },
        ],
        2,
    )
}

#[derive(Debug, Clone)]
struct ChannelChain {
    coeffs: [BiquadCoeffs; MAX_BANDS + 2],
    count: usize,
    z1: [f64; MAX_BANDS + 2],
    z2: [f64; MAX_BANDS + 2],
}

impl ChannelChain {
    fn new(bands: &[BandSpec], extra_bands: &[BandSpec], sample_rate: f64) -> Self {
        let mut coeffs = [BiquadCoeffs::IDENTITY; MAX_BANDS + 2];
        let mut count = 0;

        for band in bands.iter().take(MAX_BANDS).chain(extra_bands.iter()) {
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
            z1: [0.0; MAX_BANDS + 2],
            z2: [0.0; MAX_BANDS + 2],
        }
    }

    #[inline]
    fn process(&mut self, input: f64) -> f64 {
        let mut sample = input;
        let count = self.count;
        for ((coeff, z1), z2) in self.coeffs[..count]
            .iter()
            .zip(&mut self.z1[..count])
            .zip(&mut self.z2[..count])
        {
            let output = coeff.b0 * sample + *z1;
            let next_z1 = coeff.b1 * sample - coeff.a1 * output + *z2;
            let next_z2 = coeff.b2 * sample - coeff.a2 * output;
            *z1 = flush_denormal(next_z1);
            *z2 = flush_denormal(next_z2);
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

struct DspState {
    global_gain: f64,
    balance_left: f64,
    balance_right: f64,
    channel_mode: ChannelMode,
    crossfeed: Bs2bCrossfeed,
    convolver: Option<Box<convolver::PartitionedConvolver>>,
    limiter: SoftLimiter,
    loudness_active: bool,
    chains: Vec<ChannelChain>,
}

/// Real-time audio DSP processor.
///
/// Mutable audio-thread state lives inside `UnsafeCell<DspState>` so the APO
/// control thread can concurrently read/reset `peak_gr_mdb` via `&DspProcessor`
/// without creating a conflicting `&mut DspProcessor` alias during
/// `audioflow_dsp_process` or `audioflow_dsp_reset`.
pub struct DspProcessor {
    channels: usize,
    sample_rate: f64,
    bypass: bool,
    peak_gr_mdb: AtomicU32,
    state: UnsafeCell<DspState>,
}

impl DspProcessor {
    pub fn new(
        sample_rate_hz: f64,
        channels: u32,
        global_gain_db: f64,
        left_bands: &[BandSpec],
        right_bands: &[BandSpec],
    ) -> Option<Self> {
        Self::new_with_options(
            sample_rate_hz,
            channels,
            global_gain_db,
            left_bands,
            right_bands,
            DspOptions::default(),
        )
    }

    pub fn new_with_options(
        sample_rate_hz: f64,
        channels: u32,
        global_gain_db: f64,
        left_bands: &[BandSpec],
        right_bands: &[BandSpec],
        options: DspOptions,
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

        let bal_db = if options.balance_db.is_finite() {
            options.balance_db.clamp(-12.0, 12.0)
        } else {
            0.0
        };
        let (balance_left, balance_right) = if bal_db < -0.01 {
            (1.0, 10.0_f64.powf(bal_db / 20.0))
        } else if bal_db > 0.01 {
            (10.0_f64.powf(-bal_db / 20.0), 1.0)
        } else {
            (1.0, 1.0)
        };

        let (loudness_buf, loudness_len) = build_loudness_bands(&options);
        let loudness_slice = &loudness_buf[..loudness_len];
        let dual_channel = !right_bands.is_empty();
        let left = ChannelChain::new(left_bands, loudness_slice, sample_rate_hz);
        let right = if dual_channel {
            ChannelChain::new(right_bands, loudness_slice, sample_rate_hz)
        } else {
            left.clone()
        };
        let crossfeed = if channels >= 2 {
            Bs2bCrossfeed::new(options.crossfeed_mode, sample_rate_hz)
        } else {
            Bs2bCrossfeed::new(CrossfeedMode::Off, sample_rate_hz)
        };
        let limiter = SoftLimiter::new(options.limiter_enabled, sample_rate_hz);
        let bypass = left.count == 0
            && (!dual_channel || right.count == 0)
            && global_gain == 1.0
            && balance_left == 1.0
            && balance_right == 1.0
            && options.channel_mode == ChannelMode::Stereo
            && !crossfeed.active
            && !limiter.enabled;
        let chains = (0..channels as usize)
            .map(|channel| {
                if channel == 1 && dual_channel {
                    right.clone()
                } else {
                    left.clone()
                }
            })
            .collect();

        let loudness_active = loudness_len > 0;
        Some(Self {
            channels: channels as usize,
            sample_rate: sample_rate_hz,
            bypass,
            peak_gr_mdb: AtomicU32::new(0),
            state: UnsafeCell::new(DspState {
                global_gain,
                balance_left,
                balance_right,
                channel_mode: options.channel_mode,
                crossfeed,
                convolver: None,
                limiter,
                loudness_active,
                chains,
            }),
        })
    }

    /// Attaches a WAV impulse response partitioned FFT convolver to this processor
    /// (must be called on the control thread before handing the processor to the RT thread).
    pub fn attach_convolver_wav(
        &mut self,
        wav_bytes: &[u8],
        mix: f64,
        gain_db: f64,
    ) -> Result<(), String> {
        let conv =
            convolver::PartitionedConvolver::from_wav_bytes(wav_bytes, self.sample_rate, mix, gain_db)?;
        self.state.get_mut().convolver = Some(Box::new(conv));
        self.bypass = false;
        Ok(())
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

    /// Reads and resets the peak limiter gain reduction in milli-dB (1000 = 1.0 dB).
    pub fn take_peak_gr_mdb(&self) -> u32 {
        self.peak_gr_mdb.swap(0, Ordering::AcqRel)
    }

    pub fn reset(&mut self) {
        self.state.get_mut().reset();
    }

    /// Resets filter/limiter state from the single RT audio thread without creating
    /// `&mut DspProcessor` across `peak_gr_mdb`.
    unsafe fn reset_from_rt(&self) {
        (*self.state.get()).reset();
    }

    pub fn process_interleaved(&mut self, input: &[f32], output: &mut [f32]) -> bool {
        // SAFETY: `&mut self` guarantees exclusive access to `self.state`.
        unsafe { self.process_interleaved_from_rt(input, output) }
    }

    unsafe fn process_interleaved_from_rt(&self, input: &[f32], output: &mut [f32]) -> bool {
        if !input.len().is_multiple_of(self.channels) || output.len() != input.len() {
            return false;
        }

        if self.bypass {
            for (destination, source) in output.iter_mut().zip(input.iter()) {
                *destination = if source.is_finite() { *source } else { 0.0 };
            }
            return true;
        }

        let state = &mut *self.state.get();
        let mut frame_buf = [0.0_f64; MAX_CHANNELS as usize];
        let ch = self.channels;
        let mut block_min_gain = 1.0_f64;
        for (source_frame, destination_frame) in input
            .chunks_exact(ch)
            .zip(output.chunks_exact_mut(ch))
        {
            for (slot, &src) in frame_buf[..ch].iter_mut().zip(source_frame.iter()) {
                *slot = if src.is_finite() { f64::from(src) } else { 0.0 };
            }
            state.process_frame(&mut frame_buf[..ch], &mut block_min_gain);
            for (dst, &val) in destination_frame.iter_mut().zip(frame_buf[..ch].iter()) {
                *dst = if val.is_finite() {
                    val.clamp(-1.0, 1.0) as f32
                } else {
                    0.0
                };
            }
        }
        if block_min_gain < 0.9995 {
            let gr_db = (-20.0 * block_min_gain.max(1e-6).log10()).clamp(0.0, 60.0);
            let gr_mdb = (gr_db * 1000.0).round() as u32;
            self.peak_gr_mdb.fetch_max(gr_mdb, Ordering::Relaxed);
        }
        true
    }

    pub fn process_interleaved_in_place(&mut self, buffer: &mut [f32]) -> bool {
        // SAFETY: `&mut self` guarantees exclusive access to `self.state`.
        unsafe { self.process_interleaved_in_place_from_rt(buffer) }
    }

    unsafe fn process_interleaved_in_place_from_rt(&self, buffer: &mut [f32]) -> bool {
        if !buffer.len().is_multiple_of(self.channels) {
            return false;
        }
        if self.bypass {
            for sample in buffer.iter_mut() {
                if !sample.is_finite() {
                    *sample = 0.0;
                }
            }
            return true;
        }

        let state = &mut *self.state.get();
        let mut frame_buf = [0.0_f64; MAX_CHANNELS as usize];
        let ch = self.channels;
        let mut block_min_gain = 1.0_f64;
        for frame in buffer.chunks_exact_mut(ch) {
            for (slot, &src) in frame_buf[..ch].iter_mut().zip(frame.iter()) {
                *slot = if src.is_finite() { f64::from(src) } else { 0.0 };
            }
            state.process_frame(&mut frame_buf[..ch], &mut block_min_gain);
            for (dst, &val) in frame.iter_mut().zip(frame_buf[..ch].iter()) {
                *dst = if val.is_finite() {
                    val.clamp(-1.0, 1.0) as f32
                } else {
                    0.0
                };
            }
        }
        if block_min_gain < 0.9995 {
            let gr_db = (-20.0 * block_min_gain.max(1e-6).log10()).clamp(0.0, 60.0);
            let gr_mdb = (gr_db * 1000.0).round() as u32;
            self.peak_gr_mdb.fetch_max(gr_mdb, Ordering::Relaxed);
        }
        true
    }
}

impl DspState {
    fn reset(&mut self) {
        for chain in &mut self.chains {
            chain.reset();
        }
        self.crossfeed.reset();
        if let Some(conv) = self.convolver.as_mut() {
            conv.reset();
        }
        self.limiter.reset();
    }

    #[inline]
    fn process_frame(&mut self, frame: &mut [f64], block_min_gain: &mut f64) {
        // 1. Preamp + per-channel biquad EQ (+ dynamic loudness shelves)
        for (chain, sample) in self.chains.iter_mut().zip(frame.iter_mut()) {
            let input = if sample.is_finite() { *sample } else { 0.0 };
            let out = chain.process(input * self.global_gain);
            if !out.is_finite() {
                chain.reset();
                *sample = 0.0;
            } else {
                *sample = out;
            }
        }
        // 2. Stereo channel routing, crossfeed, and attenuation-only L/R balance
        if frame.len() >= 2 {
            match self.channel_mode {
                ChannelMode::Stereo => {}
                ChannelMode::Mono => {
                    let mono = 0.5 * (frame[0] + frame[1]);
                    frame[0] = mono;
                    frame[1] = mono;
                }
                ChannelMode::Swap => {
                    frame.swap(0, 1);
                }
            }
            if self.crossfeed.active {
                let (l, r) = self.crossfeed.process_stereo(frame[0], frame[1]);
                frame[0] = l;
                frame[1] = r;
            }
            frame[0] *= self.balance_left;
            frame[1] *= self.balance_right;
            if let Some(conv) = self.convolver.as_mut() {
                let (l, r) = conv.process_stereo(frame[0], frame[1]);
                frame[0] = l;
                frame[1] = r;
            }
        } else if frame.len() == 1 {
            if let Some(conv) = self.convolver.as_mut() {
                frame[0] = conv.process_stereo(frame[0], frame[0]).0;
            }
        }
        // 3. Soft anti-clipping limiter (stereo-linked across channels), or transparent
        //    soft ceiling when dynamic loudness boosts bass/treble with limiter off.
        if self.limiter.enabled {
            let mut peak = 0.0_f64;
            for &s in frame.iter() {
                if s.is_finite() {
                    peak = peak.max(s.abs());
                } else {
                    peak = f64::INFINITY;
                }
            }
            let gain = self.limiter.step_gain(peak);
            if gain < *block_min_gain {
                *block_min_gain = gain;
            }
            for s in frame.iter_mut() {
                *s = SoftLimiter::soft_ceiling(*s * gain);
            }
        } else if self.loudness_active {
            for s in frame.iter_mut() {
                *s = SoftLimiter::soft_ceiling(*s);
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

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AudioFlowDspOptions {
    pub limiter_enabled: u32,
    pub crossfeed_mode: u32,
    pub channel_mode: u32,
    pub loudness_enabled: u32,
    pub balance_db: f64,
    pub loudness_strength: f64,
    pub loudness_ref_volume: f64,
    pub current_volume: f64,
}

fn ffi_options(raw: Option<AudioFlowDspOptions>) -> DspOptions {
    let Some(opt) = raw else {
        return DspOptions::default();
    };
    DspOptions {
        limiter_enabled: opt.limiter_enabled != 0,
        crossfeed_mode: CrossfeedMode::from_code(opt.crossfeed_mode),
        channel_mode: ChannelMode::from_code(opt.channel_mode),
        loudness_enabled: opt.loudness_enabled != 0,
        balance_db: opt.balance_db,
        loudness_strength: opt.loudness_strength,
        loudness_ref_volume: opt.loudness_ref_volume,
        current_volume: opt.current_volume,
    }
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
    audioflow_dsp_create_v2(
        sample_rate_hz,
        channels,
        global_gain_db,
        left_bands,
        left_count,
        right_bands,
        right_count,
        std::ptr::null(),
    )
}

#[no_mangle]
#[allow(clippy::missing_safety_doc)]
pub unsafe extern "C" fn audioflow_dsp_create_v2(
    sample_rate_hz: f64,
    channels: u32,
    global_gain_db: f64,
    left_bands: *const AudioFlowDspBand,
    left_count: u32,
    right_bands: *const AudioFlowDspBand,
    right_count: u32,
    options: *const AudioFlowDspOptions,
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

        let default_band = BandSpec {
            kind: FilterKind::Peaking,
            enabled: false,
            frequency_hz: 1_000.0,
            gain_db: 0.0,
            q: 1.0,
        };
        let mut left = [default_band; MAX_BANDS];
        let mut left_valid = 0;
        for raw in left_raw.iter().copied().filter_map(ffi_band) {
            left[left_valid] = raw;
            left_valid += 1;
        }
        let mut right = [default_band; MAX_BANDS];
        let mut right_valid = 0;
        for raw in right_raw.iter().copied().filter_map(ffi_band) {
            right[right_valid] = raw;
            right_valid += 1;
        }
        let opts = if options.is_null() {
            DspOptions::default()
        } else {
            ffi_options(Some(*options))
        };

        match DspProcessor::new_with_options(
            sample_rate_hz,
            channels,
            global_gain_db,
            &left[..left_valid],
            &right[..right_valid],
            opts,
        ) {
            Some(processor) => Box::into_raw(Box::new(processor)),
            None => std::ptr::null_mut(),
        }
    }))
    .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
#[allow(clippy::missing_safety_doc)]
pub unsafe extern "C" fn audioflow_dsp_attach_convolver_wav(
    processor: *mut DspProcessor,
    wav_bytes: *const u8,
    wav_len: usize,
    mix: f64,
    gain_db: f64,
) -> u32 {
    if processor.is_null() || wav_bytes.is_null() || wav_len == 0 || wav_len > convolver::MAX_IR_BYTES
    {
        return 0;
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let proc_ref = &mut *processor;
        let slice = std::slice::from_raw_parts(wav_bytes, wav_len);
        u32::from(proc_ref.attach_convolver_wav(slice, mix, gain_db).is_ok())
    }))
    .unwrap_or(0)
}

#[no_mangle]
#[allow(clippy::missing_safety_doc)]
pub unsafe extern "C" fn audioflow_dsp_take_peak_gr_mdb(processor: *mut DspProcessor) -> u32 {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Some(processor) = processor.as_ref() else {
            return 0;
        };
        processor.take_peak_gr_mdb()
    }))
    .unwrap_or(0)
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
        let Some(processor) = processor.as_ref() else {
            return 0;
        };
        processor.reset_from_rt();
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
        let Some(processor) = processor.as_ref() else {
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
            u32::from(processor.process_interleaved_in_place_from_rt(buffer))
        } else {
            // Reject partially overlapping buffers: creating two aliasing slices
            // would be undefined behavior in Rust. Exact in-place aliasing is
            // handled above.
            let Some(byte_len) = sample_count.checked_mul(std::mem::size_of::<f32>()) else {
                return 0;
            };
            let input_addr = input as usize;
            let output_addr = output as usize;
            if input_addr < output_addr.saturating_add(byte_len)
                && output_addr < input_addr.saturating_add(byte_len)
            {
                return 0;
            }
            let input_slice = std::slice::from_raw_parts(input, sample_count);
            let output_slice = std::slice::from_raw_parts_mut(output, sample_count);
            u32::from(processor.process_interleaved_from_rt(input_slice, output_slice))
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
            .map(|index| (index as f32 * 0.071).sin())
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

    #[test]
    fn soft_limiter_prevents_hard_clipping_and_reports_gr() {
        let band = peaking(1_000.0, 12.0, 1.41);
        let opts = DspOptions {
            limiter_enabled: true,
            ..DspOptions::default()
        };
        let mut proc = DspProcessor::new_with_options(
            48_000.0,
            2,
            0.0,
            std::slice::from_ref(&band),
            &[],
            opts,
        )
        .unwrap();
        let frames = 4_800;
        let mut buf = Vec::with_capacity(frames * 2);
        for f in 0..frames {
            let s = (TAU * 1_000.0 * f as f64 / 48_000.0).sin() as f32 * 0.7;
            buf.extend_from_slice(&[s, s]);
        }
        assert!(proc.process_interleaved_in_place(&mut buf));
        assert!(buf.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
        assert!(proc.take_peak_gr_mdb() > 500, "limiter should report >0.5 dB GR");
        assert_eq!(proc.take_peak_gr_mdb(), 0, "peak GR resets after read");
    }

    #[test]
    fn crossfeed_preserves_mono_flat_and_feeds_hard_left_to_right() {
        let opts = DspOptions {
            crossfeed_mode: CrossfeedMode::Default,
            ..DspOptions::default()
        };
        let mut proc = DspProcessor::new_with_options(48_000.0, 2, 0.0, &[], &[], opts).unwrap();
        let frames = 4_800;
        let mut mono = Vec::with_capacity(frames * 2);
        for f in 0..frames {
            let s = (TAU * 200.0 * f as f64 / 48_000.0).sin() as f32 * 0.3;
            mono.extend_from_slice(&[s, s]);
        }
        let mut out = vec![0.0; mono.len()];
        assert!(proc.process_interleaved(&mono, &mut out));
        for (a, b) in mono.iter().zip(out.iter()) {
            assert!((a - b).abs() < 1e-5, "mono signal must stay flat");
        }

        proc.reset();
        let mut hard_left = Vec::with_capacity(frames * 2);
        for f in 0..frames {
            let s = (TAU * 100.0 * f as f64 / 48_000.0).sin() as f32 * 0.5;
            hard_left.extend_from_slice(&[s, 0.0]);
        }
        assert!(proc.process_interleaved_in_place(&mut hard_left));
        let right_peak = hard_left[2400..]
            .iter()
            .skip(1)
            .step_by(2)
            .fold(0.0_f32, |acc, &v| acc.max(v.abs()));
        assert!(right_peak > 0.10, "low-freq left must crossfeed into right: {right_peak}");
    }

    #[test]
    fn soft_balance_and_dynamic_loudness_behave_as_expected() {
        let opts = DspOptions {
            balance_db: -6.0,
            channel_mode: ChannelMode::Stereo,
            ..DspOptions::default()
        };
        let mut proc = DspProcessor::new_with_options(48_000.0, 2, 0.0, &[], &[], opts).unwrap();
        let mut buf = [0.5_f32, 0.5_f32];
        assert!(proc.process_interleaved_in_place(&mut buf));
        assert!((buf[0] - 0.5).abs() < 1e-5);
        assert!((buf[1] - 0.5 * 10.0_f32.powf(-6.0 / 20.0)).abs() < 1e-4);

        let loud_opts = DspOptions {
            loudness_enabled: true,
            loudness_strength: 1.0,
            loudness_ref_volume: 0.8,
            current_volume: 0.2,
            ..DspOptions::default()
        };
        let mut loud = DspProcessor::new_with_options(48_000.0, 2, 0.0, &[], &[], loud_opts).unwrap();
        let gain_50hz = 20.0 * process_sine(&mut loud, 50.0, 0.05).log10();
        let gain_1khz = 20.0 * process_sine(&mut loud, 1_000.0, 0.05).log10();
        assert!(gain_50hz > gain_1khz + 2.0, "dynamic loudness should boost bass at low volume: 50Hz={gain_50hz} 1kHz={gain_1khz}");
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
