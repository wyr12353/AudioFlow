use crate::model::AudioFormat;

#[derive(Debug, Clone)]
pub struct WinAudioEndpoint {
    pub id: String,
    pub name: String,
    pub container_id: Option<String>,
    pub form_factor: Option<u32>,
    pub is_default: bool,
    pub volume: f32,
    pub muted: bool,
    /// False when `IAudioEndpointVolume` could not be activated/read during this
    /// poll. Callers must not interpret the fallback value as a real level.
    pub volume_known: bool,
    pub current_format: Option<AudioFormat>,
    pub supported_formats: Vec<AudioFormat>,
}

#[cfg(windows)]
pub use win_impl::{
    enumerate_render_endpoint_containers, enumerate_render_endpoints, invalidate_format_cache,
    play_volume_chime, set_default_endpoint, set_device_format, set_endpoint_mute,
    set_endpoint_volume, AUDIOFLOW_EVENT_CONTEXT, PKEY_AUDIO_ENGINE_DEVICE_FORMAT,
    PKEY_DEVICE_FRIENDLY_NAME,
};

#[cfg(not(windows))]
pub fn invalidate_format_cache(_endpoint_id: Option<&str>) {}

#[cfg(not(windows))]
pub fn enumerate_render_endpoints() -> Result<Vec<WinAudioEndpoint>, String> {
    Ok(Vec::new())
}
#[cfg(not(windows))]
pub fn enumerate_render_endpoint_containers() -> Option<std::collections::HashSet<String>> {
    None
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
#[cfg(not(windows))]
pub fn play_volume_chime(_endpoint_id: &str) {}

#[cfg(windows)]
mod win_impl {
    use super::WinAudioEndpoint;
    use crate::drivers::win_hid::{format_guid, utf16_z};
    use crate::model::AudioFormat;
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;
    use windows::core::{w, GUID, HRESULT, PCWSTR};
    use windows::Win32::Foundation::{PROPERTYKEY, RPC_E_CHANGED_MODE};
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eCommunications, eConsole, eMultimedia, eRender, ERole, IAudioClient, IAudioRenderClient,
        IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, PlaySoundW,
        AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_SHAREMODE_SHARED, DEVICE_STATE_ACTIVE, SND_ALIAS,
        SND_ASYNC, SND_NODEFAULT, SND_SYSTEM, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
        WAVEFORMATEXTENSIBLE_0,
    };
    use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_APARTMENTTHREADED, STGM_READ,
    };
    use windows::Win32::System::Variant::{VT_BLOB, VT_CLSID, VT_LPWSTR, VT_UI4};
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;

    pub const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };
    const PKEY_DEVICE_CONTAINER_ID: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c),
        pid: 2,
    };
    const PKEY_AUDIO_ENDPOINT_FORM_FACTOR: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e),
        pid: 0,
    };
    pub const PKEY_AUDIO_ENGINE_DEVICE_FORMAT: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xf19f064d_082c_4e27_bc73_6882a1bb8e4c),
        pid: 0,
    };
    const KSDATAFORMAT_SUBTYPE_PCM: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
    const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
        GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
    const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    const IID_POLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
    /// Identifies volume/mute changes initiated by AudioFlow itself so our OS callback ignores self-echoes.
    pub const AUDIOFLOW_EVENT_CONTEXT: GUID =
        GUID::from_u128(0xaf10_4f00_7a3c_4b9e_9d21_6e8c_0a51_2345);

    const SAMPLE_RATES: &[u32] = &[
        44_100, 48_000, 88_200, 96_000, 176_400, 192_000, 352_800, 384_000,
    ];
    const BIT_DEPTHS: &[u16] = &[16, 24, 32];

    type FormatCacheMap = HashMap<(String, u16), Vec<AudioFormat>>;

    fn format_cache() -> &'static Mutex<FormatCacheMap> {
        static CACHE: OnceLock<Mutex<FormatCacheMap>> = OnceLock::new();
        CACHE.get_or_init(|| Mutex::new(HashMap::new()))
    }

    /// Invalidates cached `supported_formats` for one endpoint (e.g. on format change / unplug)
    /// or all endpoints (`None`, e.g. on explicit user refresh).
    pub fn invalidate_format_cache(endpoint_id: Option<&str>) {
        if let Ok(mut map) = format_cache().lock() {
            match endpoint_id {
                Some(id) => map.retain(|(k, _), _| !k.eq_ignore_ascii_case(id)),
                None => map.clear(),
            }
        }
    }

    #[repr(C)]
    struct IPolicyConfigRaw {
        vtbl: *const IPolicyConfigVtbl,
    }

    #[repr(C)]
    struct IPolicyConfigVtbl {
        query_interface:
            unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        get_mix_format:
            unsafe extern "system" fn(*mut c_void, PCWSTR, *mut *mut WAVEFORMATEX) -> HRESULT,
        get_device_format:
            unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *mut *mut WAVEFORMATEX) -> HRESULT,
        reset_device_format: unsafe extern "system" fn(*mut c_void, PCWSTR) -> HRESULT,
        set_device_format: unsafe extern "system" fn(
            *mut c_void,
            PCWSTR,
            *const WAVEFORMATEX,
            *const WAVEFORMATEX,
        ) -> HRESULT,
        get_processing_period:
            unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *mut i64, *mut i64) -> HRESULT,
        set_processing_period:
            unsafe extern "system" fn(*mut c_void, PCWSTR, *const i64) -> HRESULT,
        get_share_mode: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut c_void) -> HRESULT,
        set_share_mode: unsafe extern "system" fn(*mut c_void, PCWSTR, *const c_void) -> HRESULT,
        get_property_value: unsafe extern "system" fn(
            *mut c_void,
            PCWSTR,
            *const PROPERTYKEY,
            *mut c_void,
        ) -> HRESULT,
        set_property_value: unsafe extern "system" fn(
            *mut c_void,
            PCWSTR,
            *const PROPERTYKEY,
            *const c_void,
        ) -> HRESULT,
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
                return Err(format!(
                    "QueryInterface IPolicyConfig failed: 0x{:08X}",
                    hr.0
                ));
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
        let raw = &pv.Anonymous.Anonymous;
        if raw.vt == VT_LPWSTR {
            let p = raw.Anonymous.pwszVal;
            if !p.is_null() {
                return p.to_string().ok();
            }
        } else if raw.vt == VT_CLSID {
            let p = raw.Anonymous.puuid;
            if !p.is_null() {
                return Some(format_guid(&*(p as *const GUID)));
            }
        }
        None
    }

    unsafe fn prop_u32(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<u32> {
        let pv = store.GetValue(key).ok()?;
        let raw = &pv.Anonymous.Anonymous;
        if raw.vt == VT_UI4 {
            Some(raw.Anonymous.ulVal)
        } else {
            None
        }
    }

    unsafe fn prop_device_format(store: &IPropertyStore) -> Option<AudioFormat> {
        let pv = store.GetValue(&PKEY_AUDIO_ENGINE_DEVICE_FORMAT).ok()?;
        let raw = &pv.Anonymous.Anonymous;
        if raw.vt != VT_BLOB {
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
            if vb > 0 {
                vb
            } else {
                wfx.wBitsPerSample
            }
        } else {
            wfx.wBitsPerSample
        };
        Some(AudioFormat {
            channels: wfx.nChannels,
            bit_depth: valid_bits,
            sample_rate: wfx.nSamplesPerSec,
        })
    }

    fn make_pcm_extensible(
        channels: u16,
        bit_depth: u16,
        sample_rate: u32,
    ) -> WAVEFORMATEXTENSIBLE {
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
                1 => 0x04,  // FC
                2 => 0x03,  // FL | FR
                4 => 0x33,  // FL | FR | BL | BR
                6 => 0x3F,  // 5.1
                8 => 0x63F, // 7.1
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

    fn probe_single_endpoint(
        dev: &IMMDevice,
        id: String,
        default_id: &str,
    ) -> WinAudioEndpoint {
        unsafe {
            let store = dev.OpenPropertyStore(STGM_READ).ok();
            let name = store
                .as_ref()
                .and_then(|s| prop_string(s, &PKEY_DEVICE_FRIENDLY_NAME))
                .unwrap_or_else(|| "Audio Output".to_string());
            let container_id = store
                .as_ref()
                .and_then(|s| prop_string(s, &PKEY_DEVICE_CONTAINER_ID))
                .map(|s| s.to_ascii_lowercase());
            let form_factor = store
                .as_ref()
                .and_then(|s| prop_u32(s, &PKEY_AUDIO_ENDPOINT_FORM_FACTOR));
            let mut current_format = store.as_ref().and_then(|s| prop_device_format(s));

            let (volume, muted, volume_known) = dev
                .Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
                .ok()
                .and_then(|v| {
                    let vol = v.GetMasterVolumeLevelScalar().ok()?;
                    let mute = v.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                    Some((vol, mute, true))
                })
                .unwrap_or((1.0, false, false));

            let mut supported_formats = Vec::new();
            let cached_fmts = current_format.and_then(|cf| {
                let ch = cf.channels.max(1);
                format_cache()
                    .lock()
                    .ok()?
                    .get(&(id.to_ascii_lowercase(), ch))
                    .cloned()
            });
            if let Some(fmts) = cached_fmts {
                supported_formats = fmts;
            } else if let Ok(client) = dev.Activate::<IAudioClient>(CLSCTX_ALL, None) {
                if current_format.is_none() {
                    if let Ok(mix_ptr) = client.GetMixFormat() {
                        if !mix_ptr.is_null() {
                            let _mix_guard = CoTaskMemGuard(mix_ptr);
                            let mf = *mix_ptr;
                            current_format = Some(AudioFormat {
                                channels: mf.nChannels,
                                bit_depth: mf.wBitsPerSample,
                                sample_rate: mf.nSamplesPerSec,
                            });
                        }
                    }
                }

                let ch = current_format.map(|f| f.channels).unwrap_or(2).max(1);
                let cache_key = (id.to_ascii_lowercase(), ch);
                if let Some(fmts) = format_cache()
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&cache_key).cloned())
                {
                    supported_formats = fmts;
                } else {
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
                    if !supported_formats.is_empty() {
                        if let Ok(mut map) = format_cache().lock() {
                            map.insert(cache_key, supported_formats.clone());
                        }
                    }
                }
            }

            WinAudioEndpoint {
                is_default: id.eq_ignore_ascii_case(default_id),
                id,
                name,
                container_id,
                form_factor,
                volume,
                muted,
                volume_known,
                current_format,
                supported_formats,
            }
        }
    }

    /// Fast ~2ms lookup of active render endpoints' PnP ContainerIds so HID enumeration
    /// can skip unrelated USB mice/keyboards/RGB controllers before opening device handles.
    /// Returns `None` only when endpoint enumeration itself fails; individual endpoints
    /// without a readable ContainerId are skipped instead of disabling the filter.
    pub fn enumerate_render_endpoint_containers() -> Option<std::collections::HashSet<String>> {
        let _com = ComGuard::init().ok()?;
        let mut containers = std::collections::HashSet::new();
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let collection = enumerator
                .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
                .ok()?;
            let count = collection.GetCount().unwrap_or(0);
            for i in 0..count {
                let Ok(dev) = collection.Item(i) else {
                    continue;
                };
                let Ok(store) = dev.OpenPropertyStore(STGM_READ) else {
                    continue;
                };
                let Some(cid) = prop_string(&store, &PKEY_DEVICE_CONTAINER_ID) else {
                    continue;
                };
                containers.insert(cid.to_ascii_lowercase());
            }
        }
        Some(containers)
    }

    pub fn enumerate_render_endpoints() -> Result<Vec<WinAudioEndpoint>, String> {
        let _com = ComGuard::init()?;
        let (default_id, devices) = unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|e| format!("MMDeviceEnumerator failed: {e}"))?;

            let default_id = enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .ok()
                .and_then(|d| {
                    let p = d.GetId().ok()?;
                    let _guard = CoTaskMemGuard(p.as_ptr());
                    p.to_string().ok()
                })
                .unwrap_or_default();

            let collection = enumerator
                .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
                .map_err(|e| format!("EnumAudioEndpoints failed: {e}"))?;
            let count = collection.GetCount().unwrap_or(0);
            let mut devices = Vec::with_capacity(count as usize);

            for i in 0..count {
                let Ok(dev) = collection.Item(i) else {
                    continue;
                };
                let Ok(id_pwstr) = dev.GetId() else { continue };
                let _id_guard = CoTaskMemGuard(id_pwstr.as_ptr());
                let id = id_pwstr.to_string().unwrap_or_default();
                if !id.is_empty() {
                    devices.push((id, dev));
                }
            }
            (default_id, devices)
        };

        // Fast path: when only 1 endpoint exists or every endpoint already has a
        // warm format cache entry, reuse the IMMDevice handles on this thread
        // without spawning N OS threads + N COM initializations.
        let cold_count = {
            let cache = format_cache().lock().ok();
            devices
                .iter()
                .filter(|(id, _)| {
                    !cache
                        .as_ref()
                        .is_some_and(|map| map.keys().any(|(cached_id, _)| cached_id == id))
                })
                .count()
        };

        if cold_count <= 1 {
            let mut out = Vec::with_capacity(devices.len());
            for (id, dev) in devices {
                out.push(probe_single_endpoint(&dev, id, &default_id));
            }
            return Ok(out);
        }

        // Cold multi-endpoint path: probe concurrently so 24x WASAPI
        // IsFormatSupported kernel calls overlap across devices.
        let ids: Vec<String> = devices.into_iter().map(|(id, _)| id).collect();
        let out = std::thread::scope(|scope| {
            let handles: Vec<_> = ids
                .into_iter()
                .map(|id| {
                    let def = default_id.as_str();
                    scope.spawn(move || {
                        let com = ComGuard::init().ok()?;
                        let dev = unsafe { get_device_by_id(&com, &id) }.ok()?;
                        Some(probe_single_endpoint(&dev, id, def))
                    })
                })
                .collect();
            handles
                .into_iter()
                .filter_map(|h| h.join().ok().flatten())
                .collect()
        });
        Ok(out)
    }

    fn validate_mix_channels(mix_channels: u16, target_channels: u16) -> Result<(), String> {
        if mix_channels != target_channels {
            return Err(format!(
                "Current mix format has {mix_channels} channel(s), but the target format requires {target_channels}; channel count cannot be changed by SetDeviceFormat"
            ));
        }
        Ok(())
    }

    pub fn set_device_format(endpoint_id: &str, format: AudioFormat) -> Result<(), String> {
        if !(1..=8).contains(&format.channels)
            || !matches!(format.bit_depth, 16 | 24 | 32)
            || !(8_000..=768_000).contains(&format.sample_rate)
        {
            return Err(format!(
                "Invalid audio format: {} channels, {}-bit, {} Hz",
                format.channels, format.bit_depth, format.sample_rate
            ));
        }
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
                return Err(format!(
                    "PolicyConfig::GetMixFormat failed: 0x{:08X}",
                    hr_mix.0
                ));
            }
            let _mix_guard = CoTaskMemGuard(mix_ptr);

            // The current mix format supplies the channel layout/mask that
            // SetDeviceFormat preserves; only sample rate and average byte rate
            // follow the target format. Refuse a channel-count mismatch instead
            // of silently passing an old channel layout to the new target.
            validate_mix_channels((*mix_ptr).nChannels, format.channels)?;
            (*mix_ptr).nSamplesPerSec = format.sample_rate;
            (*mix_ptr).nAvgBytesPerSec = format.sample_rate * ((*mix_ptr).nBlockAlign as u32);

            // IPolicyConfig::SetDeviceFormat(pszDeviceName, pEndpointFormat, pMixFormat):
            // arg 2 is the desired hardware endpoint format, arg 3 is the engine mix format.
            let hr_set = ((*(*policy.0).vtbl).set_device_format)(
                policy.0 as *mut c_void,
                PCWSTR(wide_id.as_ptr()),
                &target_ext.Format as *const WAVEFORMATEX,
                mix_ptr as *const WAVEFORMATEX,
            );

            if hr_set.is_err() {
                return Err(format!(
                    "PolicyConfig::SetDeviceFormat failed: 0x{:08X}",
                    hr_set.0
                ));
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

    static CHIME_GEN: AtomicU64 = AtomicU64::new(0);

    struct CoTaskMemGuard<T>(*mut T);
    impl<T> Drop for CoTaskMemGuard<T> {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CoTaskMemFree(Some(self.0 as *const c_void)) };
            }
        }
    }

    fn wasapi_chime_lock() -> &'static Mutex<()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
    }

    /// Plays a brief Windows-style volume test chime on the target endpoint without blocking.
    /// Uses the authentic Windows `SystemDefault` sound when targeting the default output device,
    /// and falls back to a soft WASAPI chime directly on `endpoint_id` for non-default outputs.
    pub fn play_volume_chime(endpoint_id: &str) {
        let gen = CHIME_GEN.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
        let target_id = endpoint_id.to_string();
        std::thread::spawn(move || {
            let Ok(com) = ComGuard::init() else {
                return;
            };
            let is_default = unsafe {
                CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .ok()
                    .and_then(|en| en.GetDefaultAudioEndpoint(eRender, eConsole).ok())
                    .and_then(|def| {
                        let pw = def.GetId().ok()?;
                        let _guard = CoTaskMemGuard(pw.0);
                        pw.to_string().ok()
                    })
                    .map(|def_id| def_id.eq_ignore_ascii_case(&target_id))
                    .unwrap_or(false)
            };

            if is_default {
                let played = unsafe {
                    PlaySoundW(
                        w!("SystemDefault"),
                        None,
                        SND_ALIAS | SND_ASYNC | SND_NODEFAULT | SND_SYSTEM,
                    )
                    .as_bool()
                };
                if played {
                    return;
                }
            }

            let _guard = match wasapi_chime_lock().lock() {
                Ok(g) => g,
                Err(e) => e.into_inner(),
            };
            // If another chime request arrived while waiting for the lock, skip this stale chime
            if CHIME_GEN.load(Ordering::SeqCst) != gen {
                return;
            }
            let _ = play_wasapi_chime_on_endpoint(&com, &target_id, gen);
        });
    }

    fn play_wasapi_chime_on_endpoint(
        com: &ComGuard,
        endpoint_id: &str,
        gen: u64,
    ) -> Result<(), String> {
        const WAVE_FORMAT_PCM: u16 = 1;
        const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;

        unsafe {
            let dev = get_device_by_id(com, endpoint_id)?;
            let client: IAudioClient = dev
                .Activate(CLSCTX_ALL, None)
                .map_err(|e| format!("Activate IAudioClient failed: {e}"))?;
            let mix_ptr = client
                .GetMixFormat()
                .map_err(|e| format!("GetMixFormat failed: {e}"))?;
            if mix_ptr.is_null() {
                return Err("GetMixFormat returned null".to_string());
            }
            let _mix_guard = CoTaskMemGuard(mix_ptr);
            let wf = &*mix_ptr;

            let sample_rate = wf.nSamplesPerSec.max(8_000);
            let channels = wf.nChannels.max(1) as usize;
            let bits = wf.wBitsPerSample;

            let sub_format = if wf.wFormatTag == WAVE_FORMAT_EXTENSIBLE as u16 && wf.cbSize >= 22 {
                let ext_ptr = mix_ptr as *const WAVEFORMATEXTENSIBLE;
                Some(std::ptr::addr_of!((*ext_ptr).SubFormat).read_unaligned())
            } else {
                None
            };

            let is_float = wf.wFormatTag == WAVE_FORMAT_IEEE_FLOAT
                || sub_format == Some(KSDATAFORMAT_SUBTYPE_IEEE_FLOAT);
            let is_pcm16 = !is_float
                && bits == 16
                && (wf.wFormatTag == WAVE_FORMAT_PCM
                    || sub_format == Some(KSDATAFORMAT_SUBTYPE_PCM));

            if (!is_float || bits != 32) && !is_pcm16 {
                return Err("Unsupported mix format for chime".to_string());
            }

            // 260 ms shared-mode buffer (in 100-ns ticks)
            let duration_ms: u64 = 185;
            let hns_buf: i64 = 2_600_000;
            client
                .Initialize(AUDCLNT_SHAREMODE_SHARED, 0, hns_buf, 0, mix_ptr, None)
                .map_err(|e| format!("IAudioClient::Initialize failed: {e}"))?;

            let buf_frames = client
                .GetBufferSize()
                .map_err(|e| format!("GetBufferSize failed: {e}"))?
                as usize;
            let total_frames = ((sample_rate as u64 * duration_ms) / 1000) as usize;
            let frames = total_frames.min(buf_frames);
            if frames == 0 {
                return Ok(());
            }
            let total_samples = frames
                .checked_mul(channels)
                .ok_or_else(|| "WASAPI buffer size overflow".to_string())?;

            let render: IAudioRenderClient = client
                .GetService()
                .map_err(|e| format!("GetService IAudioRenderClient failed: {e}"))?;
            let dst = render
                .GetBuffer(frames as u32)
                .map_err(|e| format!("GetBuffer failed: {e}"))?;
            if dst.is_null() {
                return Err("IAudioRenderClient::GetBuffer returned null".to_string());
            }

            let sr = sample_rate as f32;
            let attack_s = 0.008_f32;
            let release_start = (frames as f32 / sr) - 0.025_f32;
            let total_s = frames as f32 / sr;
            let two_pi = std::f32::consts::TAU;

            if is_float {
                let aligned = (dst as usize).is_multiple_of(std::mem::align_of::<f32>());
                let out_ptr = dst as *mut f32;
                let mut slice = if aligned {
                    Some(std::slice::from_raw_parts_mut(out_ptr, total_samples))
                } else {
                    None
                };
                for i in 0..frames {
                    let sample =
                        synth_chime_sample(i, sr, attack_s, release_start, total_s, two_pi);
                    let base = i * channels;
                    if let Some(ref mut row) = slice {
                        row[base..base + channels].fill(sample);
                    } else {
                        for ch in 0..channels {
                            out_ptr.add(base + ch).write_unaligned(sample);
                        }
                    }
                }
            } else {
                let aligned = (dst as usize).is_multiple_of(std::mem::align_of::<i16>());
                let out_ptr = dst as *mut i16;
                let mut slice = if aligned {
                    Some(std::slice::from_raw_parts_mut(out_ptr, total_samples))
                } else {
                    None
                };
                for i in 0..frames {
                    let sample =
                        synth_chime_sample(i, sr, attack_s, release_start, total_s, two_pi);
                    let s16 = (sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                    let base = i * channels;
                    if let Some(ref mut row) = slice {
                        row[base..base + channels].fill(s16);
                    } else {
                        for ch in 0..channels {
                            out_ptr.add(base + ch).write_unaligned(s16);
                        }
                    }
                }
            }

            render
                .ReleaseBuffer(frames as u32, 0)
                .map_err(|e| format!("ReleaseBuffer failed: {e}"))?;
            client
                .Start()
                .map_err(|e| format!("IAudioClient::Start failed: {e}"))?;

            // Wait for playback to finish unless superseded by a newer chime request
            let mut waited_ms: u64 = 0;
            let wait_target = duration_ms + 35;
            while waited_ms < wait_target {
                if CHIME_GEN.load(Ordering::SeqCst) != gen {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
                waited_ms += 20;
            }
            let _ = client.Stop();
            Ok(())
        }
    }

    #[inline]
    fn synth_chime_sample(
        i: usize,
        sr: f32,
        attack_s: f32,
        release_start: f32,
        total_s: f32,
        two_pi: f32,
    ) -> f32 {
        let t = i as f32 / sr;
        let atk = if t < attack_s {
            0.5 * (1.0 - (std::f32::consts::PI * t / attack_s).cos())
        } else {
            1.0
        };
        let rel = if t > release_start {
            let u = ((t - release_start) / (total_s - release_start).max(0.001)).clamp(0.0, 1.0);
            0.5 * (1.0 + (std::f32::consts::PI * u).cos())
        } else {
            1.0
        };
        let decay = (-t * 16.0).exp();
        let env = atk * rel * decay * 0.20;
        // Warm Windows-like soft bell chime (D5 + subtle A5 overtone)
        env * (0.76 * (two_pi * 587.33 * t).sin()
            + 0.24 * (two_pi * 880.0 * t).sin() * (-t * 10.0).exp())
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

        #[test]
        fn mix_format_channel_mismatch_is_rejected() {
            assert!(validate_mix_channels(2, 2).is_ok());
            let err = validate_mix_channels(2, 6).expect_err("channel mismatch must fail");
            assert!(err.contains("2 channel"), "{err}");
            assert!(err.contains("6"), "{err}");
        }
    }
}
