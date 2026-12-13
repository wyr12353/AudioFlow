use crate::model::AudioFormat;

#[derive(Debug, Clone)]
pub struct WinAudioEndpoint {
    pub id: String,
    pub name: String,
    pub container_id: Option<String>,
    pub is_default: bool,
    pub volume: f32,
    pub muted: bool,
    pub current_format: Option<AudioFormat>,
    pub supported_formats: Vec<AudioFormat>,
}

#[cfg(windows)]
pub use win_impl::{
    enumerate_render_endpoints, set_default_endpoint, set_device_format, set_endpoint_mute,
    set_endpoint_volume, AUDIOFLOW_EVENT_CONTEXT, PKEY_AUDIO_ENGINE_DEVICE_FORMAT,
    PKEY_DEVICE_FRIENDLY_NAME,
};

#[cfg(not(windows))]
pub fn enumerate_render_endpoints() -> Result<Vec<WinAudioEndpoint>, String> {
    Ok(Vec::new())
}
#[cfg(not(windows))]
pub fn set_device_format(_endpoint_id: &str, _format: AudioFormat) -> Result<(), String> {
    Err("Windows Core Audio required".to_string())
}
#[cfg(not(windows))]
pub fn set_default_endpoint(_endpoint_id: &str) -> Result<(), String> {
    Err("Windows Core Audio required".to_string())
}
#[cfg(not(windows))]
pub fn set_endpoint_volume(_endpoint_id: &str, _volume: f32) -> Result<(), String> {
    Err("Windows Core Audio required".to_string())
}
#[cfg(not(windows))]
pub fn set_endpoint_mute(_endpoint_id: &str, _muted: bool) -> Result<(), String> {
    Err("Windows Core Audio required".to_string())
}

#[cfg(windows)]
mod win_impl {
    use super::WinAudioEndpoint;
    use crate::drivers::win_hid::{format_guid, utf16_z};
    use crate::model::AudioFormat;
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use windows::core::{GUID, HRESULT, PCWSTR};
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eCommunications, eConsole, eMultimedia, eRender, ERole, IAudioClient, IMMDevice,
        IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_SHAREMODE_EXCLUSIVE, DEVICE_STATE_ACTIVE,
        WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0,
    };
    use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_APARTMENTTHREADED, STGM_READ,
    };
    use windows::Win32::System::Variant::{VT_BLOB, VT_CLSID, VT_LPWSTR};
    use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, PROPERTYKEY};

    pub const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };
    const PKEY_DEVICE_CONTAINER_ID: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c),
        pid: 2,
    };
    pub const PKEY_AUDIO_ENGINE_DEVICE_FORMAT: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xf19f064d_082c_4e27_bc73_6882a1bb8e4c),
        pid: 0,
    };
    const KSDATAFORMAT_SUBTYPE_PCM: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
    const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    const IID_POLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
    /// Identifies volume/mute changes initiated by AudioFlow itself so our OS callback ignores self-echoes.
    pub const AUDIOFLOW_EVENT_CONTEXT: GUID =
        GUID::from_u128(0xaf10_4f00_7a3c_4b9e_9d21_6e8c_0a51_2345);

    const SAMPLE_RATES: &[u32] = &[
        44_100, 48_000, 88_200, 96_000, 176_400, 192_000, 352_800, 384_000,
    ];
    const BIT_DEPTHS: &[u16] = &[16, 24, 32];

    #[repr(C)]
    struct IPolicyConfigRaw {
        vtbl: *const IPolicyConfigVtbl,
    }

    #[repr(C)]
    struct IPolicyConfigVtbl {
        query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        get_mix_format: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut *mut WAVEFORMATEX) -> HRESULT,
        get_device_format: unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *mut *mut WAVEFORMATEX) -> HRESULT,
        reset_device_format: unsafe extern "system" fn(*mut c_void, PCWSTR) -> HRESULT,
        set_device_format: unsafe extern "system" fn(*mut c_void, PCWSTR, *const WAVEFORMATEX, *const WAVEFORMATEX) -> HRESULT,
        get_processing_period: unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *mut i64, *mut i64) -> HRESULT,
        set_processing_period: unsafe extern "system" fn(*mut c_void, PCWSTR, *const i64) -> HRESULT,
        get_share_mode: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut c_void) -> HRESULT,
        set_share_mode: unsafe extern "system" fn(*mut c_void, PCWSTR, *const c_void) -> HRESULT,
        get_property_value: unsafe extern "system" fn(*mut c_void, PCWSTR, *const PROPERTYKEY, *mut c_void) -> HRESULT,
        set_property_value: unsafe extern "system" fn(*mut c_void, PCWSTR, *const PROPERTYKEY, *const c_void) -> HRESULT,
        set_default_endpoint: unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> HRESULT,
        set_endpoint_visibility: unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT,
    }

    struct PolicyConfigHandle(*mut IPolicyConfigRaw);

    impl PolicyConfigHandle {
        unsafe fn create() -> Result<Self, String> {
            let unk: windows::core::IUnknown =
                CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL)
                    .map_err(|e| format!("CoCreateInstance PolicyConfig failed: {e}"))?;
            let mut raw: *mut c_void = null_mut();
            let hr = (windows::core::Interface::vtable(&unk).QueryInterface)(
                windows::core::Interface::as_raw(&unk),
                &IID_POLICY_CONFIG,
                &mut raw,
            );
            if hr.is_err() || raw.is_null() {
                return Err(format!("QueryInterface IPolicyConfig failed: 0x{:08X}", hr.0));
            }
            Ok(Self(raw as *mut IPolicyConfigRaw))
        }
    }

    impl Drop for PolicyConfigHandle {
        fn drop(&mut self) {
            unsafe {
                if !self.0.is_null() {
                    ((*(*self.0).vtbl).release)(self.0 as *mut c_void);
                }
            }
        }
    }

    /// RAII COM apartment guard. Must be declared BEFORE any COM interface locals so Rust drops
    /// all COM objects prior to `CoUninitialize()`.
    struct ComGuard {
        should_uninit: bool,
    }

    impl ComGuard {
        fn init() -> Result<Self, String> {
            unsafe {
                let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                if hr.is_ok() {
                    // S_OK or S_FALSE: MSDN requires a paired CoUninitialize().
                    Ok(Self {
                        should_uninit: true,
                    })
                } else if hr == RPC_E_CHANGED_MODE {
                    // Thread already initialized in another apartment; must NOT call CoUninitialize().
                    Ok(Self {
                        should_uninit: false,
                    })
                } else {
                    Err(format!("CoInitializeEx failed: 0x{:08X}", hr.0))
                }
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe { CoUninitialize() };
            }
        }
    }

    unsafe fn prop_string(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
        let pv = store.GetValue(key).ok()?;
        let raw = &pv.as_raw().Anonymous.Anonymous;
        if raw.vt == VT_LPWSTR.0 {
            let p = raw.Anonymous.pwszVal;
            if !p.is_null() {
                return PCWSTR(p).to_string().ok();
            }
        } else if raw.vt == VT_CLSID.0 {
            let p = raw.Anonymous.puuid;
            if !p.is_null() {
                return Some(format_guid(&*(p as *const GUID)));
            }
        }
        None
    }

    unsafe fn prop_device_format(store: &IPropertyStore) -> Option<AudioFormat> {
        let pv = store.GetValue(&PKEY_AUDIO_ENGINE_DEVICE_FORMAT).ok()?;
        let raw = &pv.as_raw().Anonymous.Anonymous;
        if raw.vt != VT_BLOB.0 {
            return None;
        }
        let blob = raw.Anonymous.blob;
        if blob.cbSize < std::mem::size_of::<WAVEFORMATEX>() as u32 || blob.pBlobData.is_null() {
            return None;
        }
        let wfx = std::ptr::read_unaligned(blob.pBlobData as *const WAVEFORMATEX);
        let valid_bits = if wfx.wFormatTag as u32 == WAVE_FORMAT_EXTENSIBLE
            && blob.cbSize >= std::mem::size_of::<WAVEFORMATEXTENSIBLE>() as u32
        {
            let ext = std::ptr::read_unaligned(blob.pBlobData as *const WAVEFORMATEXTENSIBLE);
            let vb = ext.Samples.wValidBitsPerSample;
            if vb > 0 { vb } else { wfx.wBitsPerSample }
        } else {
            wfx.wBitsPerSample
        };
        Some(AudioFormat {
            channels: wfx.nChannels,
            bit_depth: valid_bits,
            sample_rate: wfx.nSamplesPerSec,
        })
    }

    fn make_pcm_extensible(channels: u16, bit_depth: u16, sample_rate: u32) -> WAVEFORMATEXTENSIBLE {
        let block_align = channels * (bit_depth / 8);
        WAVEFORMATEXTENSIBLE {
            Format: WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
                nChannels: channels,
                nSamplesPerSec: sample_rate,
                nAvgBytesPerSec: sample_rate * (block_align as u32),
                nBlockAlign: block_align,
                wBitsPerSample: bit_depth,
                cbSize: 22,
            },
            Samples: WAVEFORMATEXTENSIBLE_0 {
                wValidBitsPerSample: bit_depth,
            },
            dwChannelMask: match channels {
                1 => 0x04,    // FC
                2 => 0x03,    // FL | FR
                4 => 0x33,    // FL | FR | BL | BR
                6 => 0x3F,    // 5.1
                8 => 0x63F,   // 7.1
                _ => (1u32 << channels.min(18)).saturating_sub(1),
            },
            SubFormat: KSDATAFORMAT_SUBTYPE_PCM,
        }
    }

    unsafe fn get_device_by_id(_com: &ComGuard, id: &str) -> Result<IMMDevice, String> {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| format!("MMDeviceEnumerator failed: {e}"))?;
        let wide = utf16_z(id);
        enumerator
            .GetDevice(PCWSTR(wide.as_ptr()))
            .map_err(|e| format!("GetDevice failed: {e}"))
    }

    pub fn enumerate_render_endpoints() -> Result<Vec<WinAudioEndpoint>, String> {
        let _com = ComGuard::init()?;
        let mut out = Vec::new();
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|e| format!("MMDeviceEnumerator failed: {e}"))?;

            let default_id = enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .ok()
                .and_then(|d| {
                    let p = d.GetId().ok()?;
                    let s = p.to_string().ok();
                    CoTaskMemFree(Some(p.as_ptr() as *const _));
                    s
                })
                .unwrap_or_default();

            let collection = enumerator
                .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
                .map_err(|e| format!("EnumAudioEndpoints failed: {e}"))?;
            let count = collection.GetCount().unwrap_or(0);

            for i in 0..count {
                let Ok(dev) = collection.Item(i) else { continue };
                let Ok(id_pwstr) = dev.GetId() else { continue };
                let id = id_pwstr.to_string().unwrap_or_default();
                CoTaskMemFree(Some(id_pwstr.as_ptr() as *const _));
                if id.is_empty() {
                    continue;
                }

                let store = dev.OpenPropertyStore(STGM_READ).ok();
                let name = store
                    .as_ref()
                    .and_then(|s| prop_string(s, &PKEY_DEVICE_FRIENDLY_NAME))
                    .unwrap_or_else(|| "Audio Output".to_string());
                let container_id = store
                    .as_ref()
                    .and_then(|s| prop_string(s, &PKEY_DEVICE_CONTAINER_ID))
                    .map(|s| s.to_ascii_lowercase());
                let mut current_format = store.as_ref().and_then(|s| prop_device_format(s));

                let (volume, muted) = dev
                    .Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
                    .ok()
                    .map(|v| {
                        let vol = v.GetMasterVolumeLevelScalar().unwrap_or(1.0);
                        let mute = v.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                        (vol, mute)
                    })
                    .unwrap_or((1.0, false));

                let mut supported_formats = Vec::new();
                if let Ok(client) = dev.Activate::<IAudioClient>(CLSCTX_ALL, None) {
                    if current_format.is_none() {
                        if let Ok(mix_ptr) = client.GetMixFormat() {
                            if !mix_ptr.is_null() {
                                let mf = *mix_ptr;
                                current_format = Some(AudioFormat {
                                    channels: mf.nChannels,
                                    bit_depth: mf.wBitsPerSample,
                                    sample_rate: mf.nSamplesPerSec,
                                });
                                CoTaskMemFree(Some(mix_ptr as *const _));
                            }
                        }
                    }

                    let ch = current_format.map(|f| f.channels).unwrap_or(2).max(1);
                    for &bits in BIT_DEPTHS {
                        for &rate in SAMPLE_RATES {
                            let fmt = make_pcm_extensible(ch, bits, rate);
                            let hr = client.IsFormatSupported(
                                AUDCLNT_SHAREMODE_EXCLUSIVE,
                                &fmt.Format as *const WAVEFORMATEX,
                                None,
                            );
                            if hr.is_ok() {
                                supported_formats.push(AudioFormat {
                                    channels: ch,
                                    bit_depth: bits,
                                    sample_rate: rate,
                                });
                            }
                        }
                    }
                }

                out.push(WinAudioEndpoint {
                    is_default: id.eq_ignore_ascii_case(&default_id),
                    id,
                    name,
                    container_id,
                    volume,
                    muted,
                    current_format,
                    supported_formats,
                });
            }
        }
        Ok(out)
    }

    pub fn set_device_format(endpoint_id: &str, format: AudioFormat) -> Result<(), String> {
        let _com = ComGuard::init()?;
        unsafe {
            let dev = get_device_by_id(&_com, endpoint_id)?;
            let client: IAudioClient = dev
                .Activate(CLSCTX_ALL, None)
                .map_err(|e| format!("Activate IAudioClient failed: {e}"))?;

            let ch = format.channels.max(1);
            let target_ext = make_pcm_extensible(ch, format.bit_depth, format.sample_rate);
            let chk = client.IsFormatSupported(
                AUDCLNT_SHAREMODE_EXCLUSIVE,
                &target_ext.Format as *const WAVEFORMATEX,
                None,
            );
            if chk.is_err() {
                return Err(format!(
                    "Device does not support {}-bit / {} Hz",
                    format.bit_depth, format.sample_rate
                ));
            }

            let policy = PolicyConfigHandle::create()?;
            let wide_id = utf16_z(endpoint_id);

            let mut mix_ptr: *mut WAVEFORMATEX = null_mut();
            let hr_mix = ((*(*policy.0).vtbl).get_mix_format)(
                policy.0 as *mut c_void,
                PCWSTR(wide_id.as_ptr()),
                &mut mix_ptr,
            );
            if hr_mix.is_err() || mix_ptr.is_null() {
                return Err(format!("PolicyConfig::GetMixFormat failed: 0x{:08X}", hr_mix.0));
            }

            (*mix_ptr).nSamplesPerSec = format.sample_rate;
            (*mix_ptr).nAvgBytesPerSec = format.sample_rate * ((*mix_ptr).nBlockAlign as u32);

            let hr_set = ((*(*policy.0).vtbl).set_device_format)(
                policy.0 as *mut c_void,
                PCWSTR(wide_id.as_ptr()),
                &target_ext.Format as *const WAVEFORMATEX,
                mix_ptr as *const WAVEFORMATEX,
            );
            CoTaskMemFree(Some(mix_ptr as *const _));

            if hr_set.is_err() {
                return Err(format!("PolicyConfig::SetDeviceFormat failed: 0x{:08X}", hr_set.0));
            }
            Ok(())
        }
    }

    pub fn set_default_endpoint(endpoint_id: &str) -> Result<(), String> {
        let _com = ComGuard::init()?;
        unsafe {
            let policy = PolicyConfigHandle::create()?;
            let wide_id = utf16_z(endpoint_id);
            for role in [eConsole, eMultimedia, eCommunications] {
                let hr = ((*(*policy.0).vtbl).set_default_endpoint)(
                    policy.0 as *mut c_void,
                    PCWSTR(wide_id.as_ptr()),
                    role,
                );
                if hr.is_err() {
                    return Err(format!("SetDefaultEndpoint failed: 0x{:08X}", hr.0));
                }
            }
            Ok(())
        }
    }

    pub fn set_endpoint_volume(endpoint_id: &str, volume: f32) -> Result<(), String> {
        let _com = ComGuard::init()?;
        unsafe {
            let dev = get_device_by_id(&_com, endpoint_id)?;
            let vol: IAudioEndpointVolume = dev
                .Activate(CLSCTX_ALL, None)
                .map_err(|e| format!("Activate IAudioEndpointVolume failed: {e}"))?;
            vol.SetMasterVolumeLevelScalar(volume.clamp(0.0, 1.0), &AUDIOFLOW_EVENT_CONTEXT)
                .map_err(|e| format!("SetMasterVolumeLevelScalar failed: {e}"))
        }
    }

    pub fn set_endpoint_mute(endpoint_id: &str, muted: bool) -> Result<(), String> {
        let _com = ComGuard::init()?;
        unsafe {
            let dev = get_device_by_id(&_com, endpoint_id)?;
            let vol: IAudioEndpointVolume = dev
                .Activate(CLSCTX_ALL, None)
                .map_err(|e| format!("Activate IAudioEndpointVolume failed: {e}"))?;
            vol.SetMute(muted, &AUDIOFLOW_EVENT_CONTEXT)
                .map_err(|e| format!("SetMute failed: {e}"))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn com_guard_balanced_repeated_enumeration() {
            // Run on a dedicated fresh thread so CoInitializeEx/CoUninitialize balance is exercised cleanly
            std::thread::spawn(|| {
                for _ in 0..3 {
                    let eps = enumerate_render_endpoints().expect("enumerate_render_endpoints");
                    assert!(eps.iter().all(|e| !e.id.is_empty()));
                }
            })
            .join()
            .expect("worker thread panicked");
        }
    }
}
