use serde::{Deserialize, Serialize};

pub const PROTOCOL_MAGIC: u32 = 0x5145_4641;
pub const PROTOCOL_VERSION: u32 = 2;
pub const MAX_BANDS: usize = 10;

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
pub struct SharedEqData {
    pub enabled: u32,
    pub dual_channel: u32,
    pub reserved: [u32; 2],
    pub global_gain_db: f64,
    pub left: [SharedBand; MAX_BANDS],
    pub right: [SharedBand; MAX_BANDS],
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
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveConfig {
    pub endpoint_guid: String,
    pub sequence: u64,
    pub data: SharedEqData,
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

    const _LAYOUT: () = assert!(Self::BYTES == 680);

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
        let decoded =
            SharedEqSnapshot::from_bytes(&snapshot.as_bytes()).expect("decoded snapshot");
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
}
