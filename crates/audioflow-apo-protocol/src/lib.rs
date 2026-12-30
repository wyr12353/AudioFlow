use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub const PROTOCOL_MAGIC: u32 = 0x5145_4641;
pub const PROTOCOL_VERSION: u32 = 5;
pub const MAX_BANDS: usize = 32;
pub const APO_RUNTIME_REG_PATH: &str = r"SOFTWARE\AudioFlow\ApoProbe\Runtime";
/// Maximum age (seconds) for an APO runtime heartbeat before it is considered stale.
/// The APO writes an immediate heartbeat on startup and refreshes it every 5 seconds.
pub const HEARTBEAT_STALE_SECS: u64 = 15;
/// Small clock-skew tolerance (seconds) when rejecting future-dated heartbeats.
pub const HEARTBEAT_FUTURE_TOLERANCE_SECS: u64 = 2;

/// Returns true when an APO runtime heartbeat timestamp is within the allowed
/// freshness window relative to `now_unix_secs` (rejecting stale and far-future
/// timestamps).
pub fn heartbeat_fresh(heartbeat: Option<u64>, now_unix_secs: u64) -> bool {
    let Some(at) = heartbeat else {
        return false;
    };
    if at > now_unix_secs.saturating_add(HEARTBEAT_FUTURE_TOLERANCE_SECS) {
        return false;
    }
    now_unix_secs.saturating_sub(at) <= HEARTBEAT_STALE_SECS
}

pub fn shared_state_dir() -> PathBuf {
    std::env::var_os("PUBLIC")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Users\Public"))
        .join("Documents")
        .join("AudioFlow")
        .join("Apo")
}

pub fn snapshots_dir() -> PathBuf {
    shared_state_dir().join("snapshots")
}

pub fn irs_dir() -> PathBuf {
    shared_state_dir().join("irs")
}

/// Normalize either a full WASAPI endpoint ID (`{0.0.0.00000000}.{GUID}`) or
/// a bare/braced GUID string into its 32-char lowercase hex identifier.
pub fn compact_endpoint_guid(value: &str) -> Option<String> {
    let tail = value.rsplit('{').next()?;
    let compact: String = tail
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .flat_map(char::to_lowercase)
        .collect();
    (compact.len() == 32).then_some(compact)
}

pub fn snapshot_path(endpoint_guid: &str) -> Option<PathBuf> {
    compact_endpoint_guid(endpoint_guid)
        .map(|compact| snapshots_dir().join(format!("{compact}.bin")))
}

pub fn ir_path(endpoint_guid: &str) -> Option<PathBuf> {
    compact_endpoint_guid(endpoint_guid).map(|compact| irs_dir().join(format!("{compact}.wav")))
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct SharedBand {
    pub filter_type: u32,
    pub enabled: u32,
    pub frequency_hz: f64,
    pub gain_db: f64,
    pub q: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SharedDspOptions {
    /// 0 = off, 1 = soft anti-clipping limiter active (-0.1 dBFS)
    pub limiter_enabled: u32,
    /// 0 = off, 1 = BS2B Default, 2 = Chu Moy, 3 = Jan Meier
    pub crossfeed_mode: u32,
    /// 0 = stereo, 1 = mono sum, 2 = swap L/R
    pub channel_mode: u32,
    /// 0 = off, 1 = ISO-226 dynamic equal-loudness enabled
    pub loudness_enabled: u32,
    /// Soft L/R balance in dB (-12.0..=+12.0; negative attenuates right, positive attenuates left)
    pub balance_db: f64,
    /// Dynamic loudness strength 0.0..=1.0
    pub loudness_strength: f64,
    /// Reference Windows volume 0.0..=1.0 at which loudness boost drops to 0 dB
    pub loudness_ref_volume: f64,
    /// Current Windows endpoint volume 0.0..=1.0 pushed live by AudioFlow
    pub current_volume: f64,
    /// 0 = off, 1 = partitioned FFT WAV convolver enabled
    pub convolver_enabled: u32,
    pub convolver_reserved: u32,
    /// Dry/wet mix 0.0..=1.0 (1.0 = 100% wet)
    pub convolver_mix: f64,
    /// Convolver wet output gain in dB (-24.0..=+24.0)
    pub convolver_gain_db: f64,
    /// 64-bit hash of active IR WAV file so swapping IR forces APO reload
    pub convolver_ir_hash: u64,
}

impl Default for SharedDspOptions {
    fn default() -> Self {
        Self {
            limiter_enabled: 0,
            crossfeed_mode: 0,
            channel_mode: 0,
            loudness_enabled: 0,
            balance_db: 0.0,
            loudness_strength: 0.5,
            loudness_ref_volume: 0.75,
            current_volume: 0.75,
            convolver_enabled: 0,
            convolver_reserved: 0,
            convolver_mix: 1.0,
            convolver_gain_db: 0.0,
            convolver_ir_hash: 0,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SharedEqData {
    pub enabled: u32,
    pub dual_channel: u32,
    pub reserved: [u32; 2],
    pub global_gain_db: f64,
    pub left: [SharedBand; MAX_BANDS],
    pub right: [SharedBand; MAX_BANDS],
    #[serde(default)]
    pub options: SharedDspOptions,
}

impl SharedEqData {
    /// Returns `true` when either the parametric EQ or any Soft DSP enhancement
    /// module is active (mirroring `AudioFlowApo::CreateProcessor` in C++).
    pub fn is_processing_active(&self) -> bool {
        let eq_active = self.enabled != 0;
        let convolver_active =
            self.options.convolver_enabled != 0 && self.options.convolver_ir_hash != 0;
        let extras_active = self.options.limiter_enabled != 0
            || self.options.crossfeed_mode != 0
            || self.options.channel_mode != 0
            || self.options.loudness_enabled != 0
            || convolver_active
            || (self.options.balance_db.is_finite() && self.options.balance_db.abs() > 0.01);
        eq_active || extras_active
    }
}

impl Default for SharedEqData {
    fn default() -> Self {
        Self {
            enabled: 0,
            dual_channel: 0,
            reserved: [0; 2],
            global_gain_db: 0.0,
            left: [SharedBand::default(); MAX_BANDS],
            right: [SharedBand::default(); MAX_BANDS],
            options: SharedDspOptions::default(),
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SharedEqSnapshot {
    pub magic: u32,
    pub version: u32,
    pub generation: u64,
    pub data: SharedEqData,
}

impl SharedEqSnapshot {
    pub const BYTES: usize = std::mem::size_of::<Self>();

    const _LAYOUT: () = assert!(Self::BYTES == 2168);

    pub fn new(generation: u64, data: SharedEqData) -> Self {
        Self {
            magic: PROTOCOL_MAGIC,
            version: PROTOCOL_VERSION,
            generation,
            data,
        }
    }

    pub fn as_bytes(&self) -> [u8; Self::BYTES] {
        let mut bytes = [0_u8; Self::BYTES];
        unsafe {
            std::ptr::copy_nonoverlapping(
                (self as *const Self).cast::<u8>(),
                bytes.as_mut_ptr(),
                Self::BYTES,
            );
        }
        bytes
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != Self::BYTES {
            return None;
        }
        let mut snapshot = std::mem::MaybeUninit::<Self>::uninit();
        unsafe {
            std::ptr::copy_nonoverlapping(
                bytes.as_ptr(),
                snapshot.as_mut_ptr().cast::<u8>(),
                Self::BYTES,
            );
            let snapshot = snapshot.assume_init();
            (snapshot.magic == PROTOCOL_MAGIC && snapshot.version == PROTOCOL_VERSION)
                .then_some(snapshot)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_data(gain: f64) -> SharedEqData {
        let mut data = SharedEqData {
            enabled: 1,
            global_gain_db: -2.0,
            ..SharedEqData::default()
        };
        data.left[0] = SharedBand {
            filter_type: 0,
            enabled: 1,
            frequency_hz: 1_000.0,
            gain_db: gain,
            q: 1.41,
        };
        data
    }

    #[test]
    fn snapshot_round_trips_generation_and_data() {
        let snapshot = SharedEqSnapshot::new(42, sample_data(-4.5));
        let decoded = SharedEqSnapshot::from_bytes(&snapshot.as_bytes()).expect("decoded snapshot");
        assert_eq!(decoded.generation, 42);
        assert_eq!(decoded.data.left[0].gain_db, -4.5);
        assert_eq!(decoded.data.right, [SharedBand::default(); MAX_BANDS]);
    }

    #[test]
    fn snapshot_rejects_wrong_size_and_protocol() {
        assert!(SharedEqSnapshot::from_bytes(&[0; 4]).is_none());
        let mut bytes = SharedEqSnapshot::new(1, sample_data(3.0)).as_bytes();
        bytes[4..8].copy_from_slice(&(PROTOCOL_VERSION + 1).to_le_bytes());
        assert!(SharedEqSnapshot::from_bytes(&bytes).is_none());
    }

    #[test]
    fn processing_active_tracks_eq_and_dsp_extras() {
        let mut data = SharedEqData::default();
        assert!(!data.is_processing_active());

        data.options.limiter_enabled = 1;
        assert!(data.is_processing_active());
        data.options.limiter_enabled = 0;

        data.options.convolver_enabled = 1;
        assert!(!data.is_processing_active(), "convolver requires an IR hash");
        data.options.convolver_ir_hash = 0x1234;
        assert!(data.is_processing_active());
        data.options.convolver_enabled = 0;

        data.options.balance_db = -1.5;
        assert!(data.is_processing_active());
        data.options.balance_db = 0.0;

        data.enabled = 1;
        assert!(data.is_processing_active());
    }
}
