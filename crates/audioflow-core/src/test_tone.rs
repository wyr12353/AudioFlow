use std::f64::consts::TAU;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};

const MIN_LEVEL_DB: f32 = -48.0;
const MAX_LEVEL_DB: f32 = -6.0;
const RAMP_SEC: f32 = 0.045;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum TestToneMode {
    Sine = 0,
    Pink = 1,
    Left = 2,
    Right = 3,
    Phase = 4,
}

impl TestToneMode {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Pink,
            2 => Self::Left,
            3 => Self::Right,
            4 => Self::Phase,
            _ => Self::Sine,
        }
    }
}

struct SharedParams {
    playing: AtomicBool,
    playback_epoch: AtomicU64,
    mode: AtomicU8,
    freq_hz_bits: AtomicU32,
    level_linear_bits: AtomicU32,
}

fn db_to_linear(db: f32) -> f32 {
    let clamped = if db.is_finite() {
        db.clamp(MIN_LEVEL_DB, MAX_LEVEL_DB)
    } else {
        MIN_LEVEL_DB
    };
    10.0_f32.powf(clamped / 20.0)
}

/// Selects the output device index by WASAPI endpoint ID.
///
/// When a target endpoint was explicitly requested, it must be present: we never
/// silently fall back to the Windows default output. Only when no target is set
/// do we pick the default endpoint (if it appears in the enumerated list).
fn select_output_device_index(
    endpoint_ids: &[Option<String>],
    target_endpoint_id: Option<&str>,
    default_endpoint_id: Option<&str>,
) -> Result<Option<usize>, String> {
    match target_endpoint_id {
        Some(target) => endpoint_ids
            .iter()
            .position(|id| {
                id.as_deref()
                    .is_some_and(|id| id.eq_ignore_ascii_case(target))
            })
            .map(Some)
            .ok_or_else(|| {
                format!("Selected output device is no longer available: {target}")
            }),
        None => Ok(default_endpoint_id.and_then(|default_id| {
            endpoint_ids.iter().position(|id| {
                id.as_deref()
                    .is_some_and(|id| id.eq_ignore_ascii_case(default_id))
            })
        })),
    }
}

fn mark_stream_failed(params: &SharedParams, stream_broken: &AtomicBool) {
    params.playing.store(false, Ordering::Release);
    stream_broken.store(true, Ordering::Release);
}

fn consume_stream_broken(stream_broken: &AtomicBool) -> bool {
    stream_broken.swap(false, Ordering::AcqRel)
}

fn generate_pink_buffer(sample_rate: u32, seconds: usize) -> Vec<f32> {
    let len = (sample_rate as usize * seconds).max(1);
    let mut data = vec![0.0_f32; len];

    // Deterministic xorshift64 PRNG so pink noise has zero external crate deps
    let mut rng: u64 = 0x5EED_CAFE_1234_5678;
    let mut next_white = || -> f64 {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        ((rng >> 11) as f64 / ((1u64 << 53) as f64)) * 2.0 - 1.0
    };

    // Paul Kellet's refined 7-stage pink noise filter
    let (mut b0, mut b1, mut b2, mut b3, mut b4, mut b5, mut b6) =
        (0.0_f64, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    let mut peak = 1e-6_f64;

    for sample in &mut data {
        let white = next_white();
        b0 = 0.99886 * b0 + white * 0.0555179;
        b1 = 0.99332 * b1 + white * 0.0750759;
        b2 = 0.96900 * b2 + white * 0.1538520;
        b3 = 0.86650 * b3 + white * 0.3104856;
        b4 = 0.55000 * b4 + white * 0.5329522;
        b5 = -0.7616 * b5 - white * 0.0168980;
        let pink = b0 + b1 + b2 + b3 + b4 + b5 + b6 + white * 0.5362;
        b6 = white * 0.115926;
        *sample = pink as f32;
        peak = peak.max(pink.abs());
    }

    let norm = (0.89 / peak) as f32;
    for s in &mut data {
        *s *= norm;
    }

    let fade = (len / 16).min(512);
    for i in 0..fade {
        let t = i as f32 / fade as f32;
        let end_idx = len - fade + i;
        data[end_idx] = data[end_idx] * (1.0 - t) + data[i] * t;
    }

    data
}

#[derive(Clone, Copy)]
struct BlockParams {
    playing: bool,
    target_gain: f32,
    target_freq: f64,
    mode: TestToneMode,
}

impl BlockParams {
    fn snapshot(params: &SharedParams) -> Self {
        let playing = params.playing.load(Ordering::Relaxed);
        let raw_gain = f32::from_bits(params.level_linear_bits.load(Ordering::Relaxed));
        let target_gain = if playing && raw_gain.is_finite() {
            raw_gain.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let raw_freq = f32::from_bits(params.freq_hz_bits.load(Ordering::Relaxed));
        let target_freq = if raw_freq.is_finite() {
            raw_freq.clamp(20.0, 20_000.0) as f64
        } else {
            1_000.0
        };
        let mode = TestToneMode::from_u8(params.mode.load(Ordering::Relaxed));
        Self {
            playing,
            target_gain,
            target_freq,
            mode,
        }
    }
}

struct SynthState {
    sample_rate: f64,
    gain_step: f32,
    freq_coeff: f64,
    phase: f64,
    current_freq: f64,
    current_gain: f32,
    pink_buf: Vec<f32>,
    pink_idx: usize,
}

impl SynthState {
    fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(8000);
        let sr_f64 = sr as f64;
        Self {
            sample_rate: sr_f64,
            // 45 ms linear ramp step to prevent clicks and ear-damaging bursts
            gain_step: 1.0 / (sr as f32 * RAMP_SEC).max(1.0),
            // Smooth frequency glide (~15 ms time constant)
            freq_coeff: 1.0 - (-1.0 / (sr_f64 * 0.015)).exp(),
            phase: 0.0,
            current_freq: 1000.0,
            current_gain: 0.0,
            pink_buf: generate_pink_buffer(sr, 4),
            pink_idx: 0,
        }
    }

    #[inline]
    fn next_stereo(&mut self, block: BlockParams) -> (f32, f32) {
        if !self.current_freq.is_finite() {
            self.current_freq = 1_000.0;
        }
        if !self.phase.is_finite() {
            self.phase = 0.0;
        }
        if !self.current_gain.is_finite() {
            self.current_gain = 0.0;
        }

        if (block.target_gain - self.current_gain).abs() <= self.gain_step {
            self.current_gain = block.target_gain;
        } else if block.target_gain > self.current_gain {
            self.current_gain += self.gain_step;
        } else {
            self.current_gain -= self.gain_step;
        }

        if self.current_gain <= 1e-6 && !block.playing {
            return (0.0, 0.0);
        }

        self.current_freq += (block.target_freq - self.current_freq) * self.freq_coeff;

        let (l, r) = match block.mode {
            TestToneMode::Sine => {
                let s = (self.phase).sin() as f32;
                self.phase = (self.phase + TAU * self.current_freq / self.sample_rate) % TAU;
                (s, s)
            }
            TestToneMode::Pink | TestToneMode::Left | TestToneMode::Right | TestToneMode::Phase => {
                let p = self.pink_buf[self.pink_idx];
                self.pink_idx = (self.pink_idx + 1) % self.pink_buf.len();
                match block.mode {
                    TestToneMode::Pink => (p, p),
                    TestToneMode::Left => (p, 0.0),
                    TestToneMode::Right => (0.0, p),
                    TestToneMode::Phase => (p, -p),
                    TestToneMode::Sine => unreachable!(),
                }
            }
        };

        let (l, r) = (l * self.current_gain, r * self.current_gain);
        if l.is_finite() && r.is_finite() {
            (l, r)
        } else {
            self.phase = 0.0;
            (0.0, 0.0)
        }
    }
}

pub struct TestToneEngine {
    params: Arc<SharedParams>,
    stream: Arc<Mutex<Option<Stream>>>,
    stream_broken: Arc<AtomicBool>,
    preferred_endpoint_id: Option<String>,
}

impl Default for TestToneEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TestToneEngine {
    pub fn new() -> Self {
        Self {
            params: Arc::new(SharedParams {
                playing: AtomicBool::new(false),
                playback_epoch: AtomicU64::new(0),
                mode: AtomicU8::new(TestToneMode::Sine as u8),
                freq_hz_bits: AtomicU32::new(1000.0_f32.to_bits()),
                level_linear_bits: AtomicU32::new(db_to_linear(-24.0).to_bits()),
            }),
            stream: Arc::new(Mutex::new(None)),
            stream_broken: Arc::new(AtomicBool::new(false)),
            preferred_endpoint_id: None,
        }
    }

    /// Routes the test tone to the selected WASAPI endpoint instead of always
    /// using the Windows default output. CPAL 0.18 exposes the raw IMMDevice ID
    /// through `DeviceTrait::id()` (`DeviceId::id()`), so matching by endpoint ID
    /// is exact and unambiguous even when friendly names collide.
    pub fn set_output_device(&mut self, endpoint_id: Option<String>) {
        if self.preferred_endpoint_id == endpoint_id {
            return;
        }
        self.preferred_endpoint_id = endpoint_id;
        self.params.playing.store(false, Ordering::Relaxed);
        self.params.playback_epoch.fetch_add(1, Ordering::SeqCst);
        self.stream_broken.store(false, Ordering::Release);
        if let Some(stream) = crate::state::lock_unpoison(&self.stream).take() {
            let _ = stream.pause();
            drop(stream);
        }
    }

    pub fn is_playing(&self) -> bool {
        self.params.playing.load(Ordering::Relaxed)
    }

    fn ensure_stream(&mut self) -> Result<(), String> {
        if consume_stream_broken(&self.stream_broken) {
            if let Some(stream) = crate::state::lock_unpoison(&self.stream).take() {
                let _ = stream.pause();
                drop(stream);
            }
        } else if crate::state::lock_unpoison(&self.stream).is_some() {
            return Ok(());
        }
        let host = cpal::default_host();
        let device = if self.preferred_endpoint_id.is_none() {
            host.default_output_device()
                .ok_or_else(|| "No audio output device found".to_string())?
        } else {
            let devices: Vec<_> = host
                .output_devices()
                .map_err(|e| format!("Failed to enumerate audio output devices: {e}"))?
                .collect();
            let endpoint_ids: Vec<Option<String>> = devices
                .iter()
                .map(|device| device.id().ok().map(|id| id.id().to_string()))
                .collect();
            let default_device = host.default_output_device();
            let default_endpoint_id = default_device
                .as_ref()
                .and_then(|device| device.id().ok())
                .map(|id| id.id().to_string());
            match select_output_device_index(
                &endpoint_ids,
                self.preferred_endpoint_id.as_deref(),
                default_endpoint_id.as_deref(),
            )? {
                Some(index) => devices
                    .into_iter()
                    .nth(index)
                    .ok_or_else(|| "No audio output device found".to_string())?,
                None => default_device.ok_or_else(|| "No audio output device found".to_string())?,
            }
        };
        let supported = device
            .default_output_config()
            .map_err(|e| format!("Failed to query output config: {e}"))?;
        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let channels = config.channels.max(1) as usize;
        let sample_rate = config.sample_rate;
        let params = Arc::clone(&self.params);
        let mut synth = SynthState::new(sample_rate);

        let err_params = Arc::clone(&self.params);
        let err_broken = Arc::clone(&self.stream_broken);
        let err_fn = move |err| {
            mark_stream_failed(&err_params, &err_broken);
            crate::logger::record("WARN", "test_tone", &format!("audio stream error: {err}"));
        };

        let stream = match sample_format {
            SampleFormat::F32 => device
                .build_output_stream(
                    config,
                    move |data: &mut [f32], _| {
                        let block = BlockParams::snapshot(&params);
                        for frame in data.chunks_mut(channels) {
                            let (l, r) = synth.next_stereo(block);
                            frame[0] = l;
                            if channels > 1 {
                                frame[1] = r;
                            }
                            for extra in frame.iter_mut().skip(2) {
                                *extra = 0.0;
                            }
                        }
                    },
                    err_fn,
                    None,
                )
                .map_err(|e| format!("Failed to open F32 audio stream: {e}"))?,
            SampleFormat::I16 => device
                .build_output_stream(
                    config,
                    move |data: &mut [i16], _| {
                        let block = BlockParams::snapshot(&params);
                        for frame in data.chunks_mut(channels) {
                            let (l, r) = synth.next_stereo(block);
                            frame[0] = (l.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                            if channels > 1 {
                                frame[1] = (r.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                            }
                            for extra in frame.iter_mut().skip(2) {
                                *extra = 0;
                            }
                        }
                    },
                    err_fn,
                    None,
                )
                .map_err(|e| format!("Failed to open I16 audio stream: {e}"))?,
            SampleFormat::U16 => device
                .build_output_stream(
                    config,
                    move |data: &mut [u16], _| {
                        let block = BlockParams::snapshot(&params);
                        for frame in data.chunks_mut(channels) {
                            let (l, r) = synth.next_stereo(block);
                            frame[0] = ((l.clamp(-1.0, 1.0) * 0.5 + 0.5) * u16::MAX as f32) as u16;
                            if channels > 1 {
                                frame[1] =
                                    ((r.clamp(-1.0, 1.0) * 0.5 + 0.5) * u16::MAX as f32) as u16;
                            }
                            for extra in frame.iter_mut().skip(2) {
                                *extra = u16::MAX / 2;
                            }
                        }
                    },
                    err_fn,
                    None,
                )
                .map_err(|e| format!("Failed to open U16 audio stream: {e}"))?,
            other => {
                return Err(format!("Unsupported audio output sample format: {other:?}"));
            }
        };

        stream
            .play()
            .map_err(|e| format!("Failed to start audio stream: {e}"))?;
        *crate::state::lock_unpoison(&self.stream) = Some(stream);
        Ok(())
    }

    pub fn start(&mut self, mode: TestToneMode, freq_hz: f32, level_db: f32) -> Result<(), String> {
        self.params.playback_epoch.fetch_add(1, Ordering::SeqCst);
        let freq = if freq_hz.is_finite() {
            freq_hz.clamp(20.0, 20_000.0)
        } else {
            1_000.0
        };
        let level = if level_db.is_finite() {
            level_db.clamp(MIN_LEVEL_DB, MAX_LEVEL_DB)
        } else {
            -24.0
        };
        self.params.mode.store(mode as u8, Ordering::Relaxed);
        self.params
            .freq_hz_bits
            .store(freq.to_bits(), Ordering::Relaxed);
        self.params
            .level_linear_bits
            .store(db_to_linear(level).to_bits(), Ordering::Relaxed);
        self.ensure_stream()?;
        self.params.playing.store(true, Ordering::Relaxed);
        Ok(())
    }

    pub fn set_frequency(&mut self, freq_hz: f32) {
        if !freq_hz.is_finite() {
            return;
        }
        let freq = freq_hz.clamp(20.0, 20_000.0);
        self.params
            .freq_hz_bits
            .store(freq.to_bits(), Ordering::Relaxed);
    }

    pub fn set_level_db(&mut self, level_db: f32) {
        if !level_db.is_finite() {
            return;
        }
        let level = level_db.clamp(MIN_LEVEL_DB, MAX_LEVEL_DB);
        self.params
            .level_linear_bits
            .store(db_to_linear(level).to_bits(), Ordering::Relaxed);
    }

    pub fn set_mode(&mut self, mode: TestToneMode) {
        self.params.mode.store(mode as u8, Ordering::Relaxed);
    }

    pub fn stop(&mut self) {
        let was_playing = self.params.playing.swap(false, Ordering::AcqRel);
        if !was_playing && crate::state::lock_unpoison(&self.stream).is_none() {
            return;
        }
        let epoch = self.params.playback_epoch.fetch_add(1, Ordering::SeqCst) + 1;
        let stream = Arc::clone(&self.stream);
        let params = Arc::clone(&self.params);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            let mut stream = crate::state::lock_unpoison(&stream);
            if !params.playing.load(Ordering::Relaxed)
                && params.playback_epoch.load(Ordering::SeqCst) == epoch
            {
                stream.take();
            }
        });
    }

    pub fn release_stream(&mut self) {
        self.params.playing.store(false, Ordering::Relaxed);
        crate::state::lock_unpoison(&self.stream).take();
    }
}

impl Drop for TestToneEngine {
    fn drop(&mut self) {
        self.release_stream();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_finite_gain_and_frequency_never_reach_the_synth() {
        assert!(db_to_linear(f32::NAN).is_finite());
        let params = SharedParams {
            playing: AtomicBool::new(true),
            playback_epoch: AtomicU64::new(1),
            mode: AtomicU8::new(TestToneMode::Sine as u8),
            freq_hz_bits: AtomicU32::new(f32::NAN.to_bits()),
            level_linear_bits: AtomicU32::new(f32::NAN.to_bits()),
        };
        let mut synth = SynthState::new(48_000);
        let block = BlockParams::snapshot(&params);
        for _ in 0..128 {
            let (left, right) = synth.next_stereo(block);
            assert!(left.is_finite() && right.is_finite());
        }
        assert!(synth.current_freq.is_finite());
        assert!(synth.phase.is_finite());
    }

    #[test]
    fn output_device_selection_matches_endpoint_id_and_never_falls_back_for_missing_target() {
        let ids = vec![
            Some("endpoint-a".to_string()),
            None,
            Some("Endpoint-B".to_string()),
        ];
        assert_eq!(
            select_output_device_index(&ids, Some("endpoint-b"), None).unwrap(),
            Some(2)
        );
        let err = select_output_device_index(&ids, Some("endpoint-missing"), Some("endpoint-a"))
            .expect_err("explicit target must not fall back to default");
        assert!(err.contains("endpoint-missing"), "{err}");

        assert_eq!(
            select_output_device_index(&ids, None, Some("ENDPOINT-A")).unwrap(),
            Some(0)
        );
        assert_eq!(
            select_output_device_index(&ids, None, Some("missing-default")).unwrap(),
            None
        );
        assert_eq!(select_output_device_index(&ids, None, None).unwrap(), None);
        assert!(select_output_device_index(&[], Some("endpoint-a"), None).is_err());
    }

    #[test]
    fn stream_failure_marks_broken_and_clears_playing_once() {
        let params = SharedParams {
            playing: AtomicBool::new(true),
            playback_epoch: AtomicU64::new(1),
            mode: AtomicU8::new(TestToneMode::Sine as u8),
            freq_hz_bits: AtomicU32::new(1000.0_f32.to_bits()),
            level_linear_bits: AtomicU32::new(db_to_linear(-24.0).to_bits()),
        };
        let broken = AtomicBool::new(false);
        mark_stream_failed(&params, &broken);
        assert!(!params.playing.load(Ordering::Acquire));
        assert!(broken.load(Ordering::Acquire));
        assert!(consume_stream_broken(&broken));
        assert!(!consume_stream_broken(&broken));
    }
}
