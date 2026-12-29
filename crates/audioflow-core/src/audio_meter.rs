//! Real-time WASAPI Loopback peak meter, clipping detector, and 64-band log-spaced RTA spectrum.
//!
//! Strictly demand-driven: starts only when the caller activates a session (e.g. while viewing
//! the PEQ Studio) and terminates its capture thread immediately on `stop()` or `Drop` so
//! background CPU overhead is zero.

use std::f32::consts::TAU;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};

use crate::state::lock_unpoison;

pub const RTA_BINS: usize = 64;
const FFT_SIZE: usize = 2048;
const MIN_DB: f32 = -60.0;
const RTA_MIN_DB: f32 = -72.0;
const CLIP_THRESHOLD_LINEAR: f32 = 0.9885; // ~ -0.1 dBFS
const CLIP_HOLD_SECS: f32 = 3.0;

#[derive(Debug, Clone, PartialEq)]
pub struct MeterSnapshot {
    pub active: bool,
    pub peak_l_db: f32,
    pub peak_r_db: f32,
    pub clipped_l: bool,
    pub clipped_r: bool,
    /// 64 log-spaced spectrum bins across 20 Hz .. 20 kHz, normalized 0.0..=1.0.
    pub spectrum: [f32; RTA_BINS],
}

impl Default for MeterSnapshot {
    fn default() -> Self {
        Self {
            active: false,
            peak_l_db: MIN_DB,
            peak_r_db: MIN_DB,
            clipped_l: false,
            clipped_r: false,
            spectrum: [0.0; RTA_BINS],
        }
    }
}

struct SharedMeter {
    snapshot: Mutex<MeterSnapshot>,
    rta_enabled: AtomicBool,
    reset_clip: AtomicBool,
}

pub struct AudioMeterEngine {
    shared: Arc<SharedMeter>,
    stop_flag: Option<Arc<AtomicBool>>,
    worker: Option<JoinHandle<()>>,
    active_endpoint: Option<String>,
}

impl Default for AudioMeterEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioMeterEngine {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(SharedMeter {
                snapshot: Mutex::new(MeterSnapshot::default()),
                rta_enabled: AtomicBool::new(false),
                reset_clip: AtomicBool::new(false),
            }),
            stop_flag: None,
            worker: None,
            active_endpoint: None,
        }
    }

    pub fn set_rta_enabled(&self, enabled: bool) {
        self.shared.rta_enabled.store(enabled, Ordering::Release);
        if !enabled {
            lock_unpoison(&self.shared.snapshot).spectrum = [0.0; RTA_BINS];
        }
    }

    pub fn reset_clip_latch(&self) {
        self.shared.reset_clip.store(true, Ordering::Release);
        let mut snap = lock_unpoison(&self.shared.snapshot);
        snap.clipped_l = false;
        snap.clipped_r = false;
    }

    pub fn snapshot(&self) -> MeterSnapshot {
        if self.worker.as_ref().is_some_and(|worker| worker.is_finished()) {
            return MeterSnapshot::default();
        }
        lock_unpoison(&self.shared.snapshot).clone()
    }

    pub fn start(&mut self, endpoint_id: String, rta_enabled: bool) {
        self.shared
            .rta_enabled
            .store(rta_enabled, Ordering::Release);
        if self.active_endpoint.as_deref() == Some(endpoint_id.as_str())
            && self.stop_flag.is_some()
            && self.worker.as_ref().is_some_and(|h| !h.is_finished())
        {
            return;
        }
        self.stop();

        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let shared = Arc::clone(&self.shared);
        let ep = endpoint_id.clone();

        let handle = thread::spawn(move || {
            #[cfg(windows)]
            win_loopback::run_capture(&ep, &stop_bg, &shared);
            #[cfg(not(windows))]
            {
                let _ = (&ep, &stop_bg, &shared);
            }
        });

        self.stop_flag = Some(stop);
        self.worker = Some(handle);
        self.active_endpoint = Some(endpoint_id);
    }

    /// Signals any active capture thread to exit and immediately resets local meter
    /// state **without blocking the caller (UI thread)** on WASAPI/COM teardown.
    pub fn stop(&mut self) {
        let rta_enabled = self.shared.rta_enabled.load(Ordering::Acquire);
        if let Some(flag) = self.stop_flag.take() {
            flag.store(true, Ordering::Release);
        }
        // Detach the dying worker so the UI thread never stalls on `client.Stop()`
        // or the capture sleep tick; isolate state by replacing `self.shared`.
        let _detached = self.worker.take();
        self.active_endpoint = None;
        self.shared = Arc::new(SharedMeter {
            snapshot: Mutex::new(MeterSnapshot::default()),
            rta_enabled: AtomicBool::new(rta_enabled),
            reset_clip: AtomicBool::new(false),
        });
    }

    fn stop_blocking(&mut self) {
        if let Some(flag) = self.stop_flag.take() {
            flag.store(true, Ordering::Release);
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        self.active_endpoint = None;
        *lock_unpoison(&self.shared.snapshot) = MeterSnapshot::default();
    }
}

impl Drop for AudioMeterEngine {
    fn drop(&mut self) {
        self.stop_blocking();
    }
}

#[inline]
fn linear_to_db(peak: f32) -> f32 {
    if peak <= 1e-6 {
        MIN_DB
    } else {
        (20.0 * peak.log10()).clamp(MIN_DB, 0.0)
    }
}

/// Pure-Rust in-place Radix-2 Cooley-Tukey FFT (`len` must be a power of two).
fn fft_in_place(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    debug_assert_eq!(n, im.len());
    debug_assert!(n.is_power_of_two());

    // Bit-reversal permutation
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }

    let mut len = 2usize;
    while len <= n {
        let half = len >> 1;
        let ang = -TAU / (len as f32);
        let (w_len_im, w_len_re) = ang.sin_cos();
        let mut i = 0usize;
        while i < n {
            let mut w_re = 1.0_f32;
            let mut w_im = 0.0_f32;
            for k in 0..half {
                let u_re = re[i + k];
                let u_im = im[i + k];
                let v_re = re[i + k + half] * w_re - im[i + k + half] * w_im;
                let v_im = re[i + k + half] * w_im + im[i + k + half] * w_re;
                re[i + k] = u_re + v_re;
                im[i + k] = u_im + v_im;
                re[i + k + half] = u_re - v_re;
                im[i + k + half] = u_im - v_im;
                let next_re = w_re * w_len_re - w_im * w_len_im;
                let next_im = w_re * w_len_im + w_im * w_len_re;
                w_re = next_re;
                w_im = next_im;
            }
            i += len;
        }
        len <<= 1;
    }
}

fn hann_window() -> &'static [f32; FFT_SIZE] {
    static HANN: OnceLock<[f32; FFT_SIZE]> = OnceLock::new();
    HANN.get_or_init(|| {
        let mut win = [0.0_f32; FFT_SIZE];
        let denom = (FFT_SIZE - 1) as f32;
        for (i, slot) in win.iter_mut().enumerate() {
            *slot = 0.5 * (1.0 - (TAU * (i as f32) / denom).cos());
        }
        win
    })
}

fn rta_bin_ranges(sample_rate: f32) -> [Option<(usize, usize)>; RTA_BINS] {
    let nyquist = (sample_rate * 0.5).max(1000.0);
    let bin_hz = sample_rate / (FFT_SIZE as f32);
    let half = FFT_SIZE / 2;
    let log_min = 20.0_f32.log10();
    let log_max = 20_000.0_f32.log10();

    let mut ranges = [None; RTA_BINS];
    for (i, slot) in ranges.iter_mut().enumerate() {
        let t0 = (i as f32) / (RTA_BINS as f32);
        let t1 = ((i + 1) as f32) / (RTA_BINS as f32);
        let f0 = 10.0_f32.powf(log_min + t0 * (log_max - log_min));
        let f1 = 10.0_f32.powf(log_min + t1 * (log_max - log_min));
        if f0 < nyquist {
            let b0 = ((f0 / bin_hz).floor() as usize).clamp(1, half - 1);
            let b1 = ((f1 / bin_hz).ceil() as usize).clamp(b0 + 1, half);
            *slot = Some((b0, b1));
        }
    }
    ranges
}

/// Computes 64 log-spaced normalized spectrum bins (20 Hz .. 20 kHz) from a mono FFT window
/// using precomputed bin index ranges.
fn compute_log_spectrum_with_ranges(
    samples: &[f32; FFT_SIZE],
    ranges: &[Option<(usize, usize)>; RTA_BINS],
) -> [f32; RTA_BINS] {
    let hann = hann_window();
    let mut re = [0.0_f32; FFT_SIZE];
    let mut im = [0.0_f32; FFT_SIZE];
    for i in 0..FFT_SIZE {
        re[i] = samples[i] * hann[i];
    }
    fft_in_place(&mut re, &mut im);

    // Hann window coherent gain compensation = 2.0 / (N / 2) = 4.0 / N
    let norm = 4.0 / (FFT_SIZE as f32);
    let mut out = [0.0_f32; RTA_BINS];
    for (slot, range) in out.iter_mut().zip(ranges.iter()) {
        let Some((b0, b1)) = *range else {
            continue;
        };
        let mut max_mag_sq = 0.0_f32;
        for b in b0..b1 {
            let mag_sq = re[b] * re[b] + im[b] * im[b];
            if mag_sq > max_mag_sq {
                max_mag_sq = mag_sq;
            }
        }
        let max_mag = max_mag_sq.sqrt() * norm;
        let db = if max_mag <= 1e-6 {
            RTA_MIN_DB
        } else {
            (20.0 * max_mag.log10()).clamp(RTA_MIN_DB, 0.0)
        };
        *slot = ((db - RTA_MIN_DB) / (-RTA_MIN_DB)).clamp(0.0, 1.0);
    }
    out
}

/// Computes 64 log-spaced normalized spectrum bins (20 Hz .. 20 kHz) from a mono FFT window.
#[cfg(test)]
pub(crate) fn compute_log_spectrum(samples: &[f32; FFT_SIZE], sample_rate: f32) -> [f32; RTA_BINS] {
    compute_log_spectrum_with_ranges(samples, &rta_bin_ranges(sample_rate))
}

#[cfg(windows)]
mod win_loopback {
    use std::ptr::null_mut;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    use windows::core::{GUID, PCWSTR};
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::Media::Audio::{
        IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
        WAVEFORMATEXTENSIBLE,
    };
    use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED,
    };

    use crate::drivers::win_hid::utf16_z;
    use crate::state::lock_unpoison;

    use super::{
        compute_log_spectrum_with_ranges, linear_to_db, rta_bin_ranges, SharedMeter,
        CLIP_HOLD_SECS, CLIP_THRESHOLD_LINEAR, FFT_SIZE, MIN_DB, RTA_BINS,
    };

    const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
        GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
    const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;

    struct ComGuard {
        uninit: bool,
    }
    impl ComGuard {
        fn init() -> Result<Self, ()> {
            unsafe {
                let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
                if hr.is_ok() {
                    Ok(Self { uninit: true })
                } else if hr == RPC_E_CHANGED_MODE {
                    Ok(Self { uninit: false })
                } else {
                    Err(())
                }
            }
        }
    }
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.uninit {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn reset_snapshot(shared: &SharedMeter) {
        *lock_unpoison(&shared.snapshot) = super::MeterSnapshot::default();
    }

    pub fn run_capture(endpoint_id: &str, stop: &AtomicBool, shared: &SharedMeter) {
        let Ok(_com) = ComGuard::init() else {
            reset_snapshot(shared);
            return;
        };

        // Reconnect automatically if the endpoint is invalidated (e.g. sample rate / bit depth change).
        while !stop.load(Ordering::Acquire) {
            if !run_capture_session(endpoint_id, stop, shared) {
                reset_snapshot(shared);
                return;
            }
            for _ in 0..12 {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
        reset_snapshot(shared);
    }

    /// Runs a single WASAPI loopback session. Returns `true` if invalidated and worth retrying.
    fn run_capture_session(endpoint_id: &str, stop: &AtomicBool, shared: &SharedMeter) -> bool {
        unsafe {
            let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            else {
                return false;
            };
            let id_w = utf16_z(endpoint_id);
            let Ok(device) = enumerator.GetDevice(PCWSTR(id_w.as_ptr())) else {
                return false;
            };
            let Ok(client): Result<IAudioClient, _> = device.Activate(CLSCTX_ALL, None) else {
                return false;
            };
            let Ok(wf_ptr) = client.GetMixFormat() else {
                return false;
            };
            if wf_ptr.is_null() {
                return false;
            }
            let wf = *wf_ptr;
            let channels = wf.nChannels as usize;
            let block_align = wf.nBlockAlign as usize;
            if channels == 0 || block_align == 0 || !block_align.is_multiple_of(channels) {
                CoTaskMemFree(Some(wf_ptr as *const std::ffi::c_void));
                return false;
            }
            let sample_rate = wf.nSamplesPerSec.max(8_000) as f32;
            let container_bytes = block_align / channels;
            let is_float = if wf.wFormatTag == WAVE_FORMAT_IEEE_FLOAT {
                true
            } else if u32::from(wf.wFormatTag) == WAVE_FORMAT_EXTENSIBLE && wf.cbSize >= 22 {
                let ext = *(wf_ptr as *const WAVEFORMATEXTENSIBLE);
                let sub = std::ptr::addr_of!(ext.SubFormat).read_unaligned();
                sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
            } else {
                false
            };

            let init_res = client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK,
                300_000, // 30 ms buffer
                0,
                wf_ptr,
                None,
            );
            CoTaskMemFree(Some(wf_ptr as *const std::ffi::c_void));
            if init_res.is_err() {
                return false;
            }
            let Ok(capture): Result<IAudioCaptureClient, _> = client.GetService() else {
                return false;
            };
            if client.Start().is_err() {
                return false;
            }

            let bin_ranges = rta_bin_ranges(sample_rate);
            let mut ring = [0.0_f32; FFT_SIZE];
            let mut ring_pos = 0usize;
            let mut smooth_l = MIN_DB;
            let mut smooth_r = MIN_DB;
            let mut smooth_spec = [0.0_f32; RTA_BINS];
            let mut clip_l_at: Option<Instant> = None;
            let mut clip_r_at: Option<Instant> = None;
            let mut last_fft = Instant::now();

            while !stop.load(Ordering::Acquire) {
                if shared.reset_clip.swap(false, Ordering::AcqRel) {
                    clip_l_at = None;
                    clip_r_at = None;
                }

                let mut block_peak_l = 0.0_f32;
                let mut block_peak_r = 0.0_f32;
                let mut saw_audio = false;

                let mut invalidated = false;
                loop {
                    let Ok(pkt_frames) = capture.GetNextPacketSize() else {
                        invalidated = true;
                        break;
                    };
                    if pkt_frames == 0 {
                        break;
                    }
                    let mut data_ptr: *mut u8 = null_mut();
                    let mut num_frames = 0u32;
                    let mut flags = 0u32;
                    if capture
                        .GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
                        .is_err()
                    {
                        invalidated = true;
                        break;
                    }
                    let silent = (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0
                        || data_ptr.is_null();
                    let frames = num_frames as usize;
                    if !silent && frames > 0 {
                        saw_audio = true;
                        let rta_on = shared.rta_enabled.load(Ordering::Relaxed);
                        let Some(byte_len) = frames.checked_mul(block_align) else {
                            let _ = capture.ReleaseBuffer(num_frames);
                            continue;
                        };
                        let bytes = std::slice::from_raw_parts(data_ptr as *const u8, byte_len);
                        let decode: fn(&[u8], usize) -> f32 = match (is_float, container_bytes) {
                            (true, 4) => |b, o| {
                                f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
                            },
                            (false, 1) => |b, o| (b[o] as f32 - 128.0) / 128.0,
                            (false, 2) => |b, o| {
                                f32::from(i16::from_le_bytes([b[o], b[o + 1]])) / 32768.0
                            },
                            (false, 3) => |b, o| {
                                let s = (b[o] as i32)
                                    | ((b[o + 1] as i32) << 8)
                                    | ((b[o + 2] as i8 as i32) << 16);
                                s as f32 / 8_388_608.0
                            },
                            (false, 4) => |b, o| {
                                i32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) as f32
                                    / 2_147_483_648.0
                            },
                            _ => |_, _| 0.0,
                        };
                        for frame in 0..frames {
                            let frame_base = frame * block_align;
                            let l = decode(bytes, frame_base);
                            let r = if channels > 1 {
                                decode(bytes, frame_base + container_bytes)
                            } else {
                                l
                            };
                            block_peak_l = block_peak_l.max(l.abs());
                            block_peak_r = block_peak_r.max(r.abs());
                            if rta_on {
                                ring[ring_pos] = 0.5 * (l + r);
                                ring_pos = (ring_pos + 1) & (FFT_SIZE - 1);
                            }
                        }
                    }
                    let _ = capture.ReleaseBuffer(num_frames);
                }

                let now = Instant::now();
                if block_peak_l >= CLIP_THRESHOLD_LINEAR {
                    clip_l_at = Some(now);
                }
                if block_peak_r >= CLIP_THRESHOLD_LINEAR {
                    clip_r_at = Some(now);
                }
                let clipped_l = clip_l_at
                    .is_some_and(|t| now.duration_since(t).as_secs_f32() < CLIP_HOLD_SECS);
                let clipped_r = clip_r_at
                    .is_some_and(|t| now.duration_since(t).as_secs_f32() < CLIP_HOLD_SECS);

                let db_l = linear_to_db(block_peak_l);
                let db_r = linear_to_db(block_peak_r);
                smooth_l = if db_l >= smooth_l {
                    db_l
                } else {
                    (smooth_l - 1.6).max(db_l)
                };
                smooth_r = if db_r >= smooth_r {
                    db_r
                } else {
                    (smooth_r - 1.6).max(db_r)
                };

                if shared.rta_enabled.load(Ordering::Relaxed)
                    && now.duration_since(last_fft) >= Duration::from_millis(28)
                {
                    last_fft = now;
                    if saw_audio {
                        let mut linear_buf = [0.0_f32; FFT_SIZE];
                        let tail = FFT_SIZE - ring_pos;
                        linear_buf[..tail].copy_from_slice(&ring[ring_pos..]);
                        linear_buf[tail..].copy_from_slice(&ring[..ring_pos]);
                        let fresh = compute_log_spectrum_with_ranges(&linear_buf, &bin_ranges);
                        for i in 0..RTA_BINS {
                            smooth_spec[i] = if fresh[i] >= smooth_spec[i] {
                                smooth_spec[i] * 0.35 + fresh[i] * 0.65
                            } else {
                                (smooth_spec[i] * 0.84).max(fresh[i])
                            };
                        }
                    } else {
                        for s in &mut smooth_spec {
                            *s *= 0.82;
                            if *s < 0.004 {
                                *s = 0.0;
                            }
                        }
                    }
                }

                {
                    let mut snap = lock_unpoison(&shared.snapshot);
                    snap.active = saw_audio || smooth_l > MIN_DB + 0.5 || smooth_r > MIN_DB + 0.5;
                    snap.peak_l_db = smooth_l;
                    snap.peak_r_db = smooth_r;
                    snap.clipped_l = clipped_l;
                    snap.clipped_r = clipped_r;
                    if shared.rta_enabled.load(Ordering::Relaxed) {
                        snap.spectrum = smooth_spec;
                    }
                }

                if invalidated {
                    let _ = client.Stop();
                    return true;
                }

                thread::sleep(Duration::from_millis(16));
            }

            let _ = client.Stop();
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fft_peaks_at_1khz_sine_bin() {
        let sr = 48_000.0_f32;
        let mut buf = [0.0_f32; FFT_SIZE];
        for (i, slot) in buf.iter_mut().enumerate() {
            *slot = (TAU * 1000.0 * (i as f32) / sr).sin();
        }
        let spec = compute_log_spectrum(&buf, sr);
        let (max_idx, max_val) = spec
            .iter()
            .copied()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        // 1 kHz is at log10(1000/20) / log10(20000/20) = 1.69897 / 3.0 = 0.5663 -> bin ~36
        assert!((34..=38).contains(&max_idx), "unexpected peak bin {max_idx}");
        assert!(max_val > 0.85, "expected strong 1 kHz peak, got {max_val}");
        assert!(spec[4] < 0.2 && spec[60] < 0.2);
    }
}
