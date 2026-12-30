use std::fs;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use audioflow_apo_protocol::{
    compact_endpoint_guid, heartbeat_fresh, snapshot_path, SharedEqSnapshot, APO_RUNTIME_REG_PATH,
    PROTOCOL_VERSION,
};

const STARTUP_VALUE_NAME: &str = "AudioFlowApoHost";
const MAX_HOLD_MILLISECONDS: u64 = 300_000;

#[cfg(windows)]
mod windows_runtime {
    use super::*;
    use windows::core::w;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE};

    pub fn signal_running_host() -> Result<(), String> {
        unsafe {
            match OpenEventW(
                EVENT_MODIFY_STATE,
                false,
                w!("Local\\AudioFlow.ApoHost.Stop"),
            ) {
                Ok(event) => {
                    let result = SetEvent(event).map_err(|error| format!("stop host: {error}"));
                    let _ = CloseHandle(event);
                    result?;
                    for _ in 0..100 {
                        match OpenEventW(
                            EVENT_MODIFY_STATE,
                            false,
                            w!("Local\\AudioFlow.ApoHost.Stop"),
                        ) {
                            Ok(event) => {
                                let _ = CloseHandle(event);
                                thread::sleep(Duration::from_millis(20));
                            }
                            Err(error)
                                if error.code()
                                    == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND
                                        .to_hresult() =>
                            {
                                return Ok(());
                            }
                            Err(error) => {
                                return Err(format!("verify host shutdown: {error}"));
                            }
                        }
                    }
                    Err("AudioFlow APO host did not stop within two seconds".to_string())
                }
                Err(error)
                    if error.code()
                        == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND.to_hresult() =>
                {
                    Ok(())
                }
                Err(error) => Err(format!("open host stop event: {error}")),
            }
        }
    }

}

fn uninstall_startup() -> Result<(), String> {
    let status = Command::new("reg.exe")
        .args([
            "delete",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            STARTUP_VALUE_NAME,
            "/f",
        ])
        .status()
        .map_err(|error| error.to_string())?;
    #[cfg(windows)]
    windows_runtime::signal_running_host()?;
    if status.success() || status.code() == Some(1) {
        Ok(())
    } else {
        Err(format!(
            "reg delete failed with exit code {:?}",
            status.code()
        ))
    }
}

fn dump_mapping(endpoint_guid: &str) -> Result<(), String> {
    let path =
        snapshot_path(endpoint_guid).ok_or_else(|| "invalid APO endpoint GUID".to_string())?;
    let bytes = fs::read(path).map_err(|error| format!("read APO snapshot: {error}"))?;
    let snapshot = SharedEqSnapshot::from_bytes(&bytes)
        .ok_or_else(|| "APO snapshot is invalid or uses another protocol".to_string())?;
    println!(
        "{}",
        serde_json::json!({
            "generation": snapshot.generation,
            "data": snapshot.data
        })
    );
    Ok(())
}

fn probe_endpoint(endpoint_id: &str) -> Result<(), String> {
    // Keep the silent probe stream active while polling for APO readiness so a
    // cold-started audiodg cannot tear down the graph before initialization,
    // and require heartbeat + engine_ready + matching protocol version so a
    // stale older APO DLL still loaded in audiodg cannot pass verification.
    let mut last = (false, false, false);
    let ready = probe_audio_graph_until(endpoint_id, Duration::from_millis(6200), || {
        let heartbeat = endpoint_heartbeat_fresh(endpoint_id);
        let engine_ready = endpoint_engine_ready(endpoint_id);
        let protocol_ok = endpoint_protocol_matches(endpoint_id);
        last = (heartbeat, engine_ready, protocol_ok);
        heartbeat && engine_ready && protocol_ok
    })?;
    if ready {
        return Ok(());
    }
    Err(format!(
        "AudioFlow DSP was bound but the APO did not initialize (heartbeat={}, engine_ready={}, protocol_ok={})",
        last.0, last.1, last.2
    ))
}

fn probe_audio_graph(endpoint_id: &str, hold: Duration) -> Result<(), String> {
    let hold = if hold.is_zero() {
        Duration::from_millis(500)
    } else {
        hold
    };
    probe_audio_graph_until(endpoint_id, hold, || false).map(|_| ())
}

fn probe_audio_graph_until(
    endpoint_id: &str,
    max_hold: Duration,
    mut is_done: impl FnMut() -> bool,
) -> Result<bool, String> {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Media::Audio::{
            IAudioClient, IAudioRenderClient, IMMDeviceEnumerator, MMDeviceEnumerator,
            AUDCLNT_SHAREMODE_SHARED,
        };
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
            COINIT_MULTITHREADED,
        };

        unsafe {
            let initialized = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let result = (|| -> Result<bool, String> {
                let enumerator: IMMDeviceEnumerator =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                        .map_err(|error| format!("MMDeviceEnumerator failed: {error}"))?;
                let wide = endpoint_id
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect::<Vec<_>>();
                let device = enumerator
                    .GetDevice(PCWSTR(wide.as_ptr()))
                    .map_err(|error| format!("GetDevice failed: {error}"))?;
                let client: IAudioClient = device
                    .Activate(CLSCTX_ALL, None)
                    .map_err(|error| format!("Activate IAudioClient failed: {error}"))?;
                let format = client
                    .GetMixFormat()
                    .map_err(|error| format!("GetMixFormat failed: {error}"))?;
                if format.is_null() {
                    return Err("GetMixFormat returned null".to_string());
                }
                let block_align = (*format).nBlockAlign as usize;
                let initialization =
                    client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 1_000_000, 0, format, None);
                CoTaskMemFree(Some(format.cast()));
                initialization
                    .map_err(|error| format!("IAudioClient::Initialize failed: {error}"))?;
                let buffer_frames = client
                    .GetBufferSize()
                    .map_err(|error| format!("GetBufferSize failed: {error}"))?;
                if buffer_frames > 0 && block_align > 0 {
                    let render: IAudioRenderClient = client.GetService().map_err(|error| {
                        format!("GetService(IAudioRenderClient) failed: {error}")
                    })?;
                    let buffer = render.GetBuffer(buffer_frames).map_err(|error| {
                        format!("IAudioRenderClient::GetBuffer failed: {error}")
                    })?;
                    if !buffer.is_null() {
                        std::ptr::write_bytes(
                            buffer,
                            0,
                            (buffer_frames as usize).saturating_mul(block_align),
                        );
                    }
                    render.ReleaseBuffer(buffer_frames, 0).map_err(|error| {
                        format!("IAudioRenderClient::ReleaseBuffer failed: {error}")
                    })?;
                }
                client
                    .Start()
                    .map_err(|error| format!("IAudioClient::Start failed: {error}"))?;
                let start = Instant::now();
                let deadline = start.checked_add(max_hold);
                let mut satisfied = false;
                loop {
                    if is_done() {
                        satisfied = true;
                        break;
                    }
                    let remaining = match deadline {
                        Some(deadline) => deadline.saturating_duration_since(Instant::now()),
                        None => max_hold.saturating_sub(start.elapsed()),
                    };
                    if remaining.is_zero() {
                        break;
                    }
                    thread::sleep(remaining.min(Duration::from_millis(100)));
                }
                let _ = client.Stop();
                Ok(satisfied)
            })();
            if initialized {
                CoUninitialize();
            }
            result
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (endpoint_id, max_hold, is_done);
        Err("WASAPI probing is only available on Windows".to_string())
    }
}

fn endpoint_heartbeat_fresh(endpoint_id: &str) -> bool {
    #[cfg(windows)]
    {
        let Some(compact) = compact_endpoint_guid(endpoint_id) else {
            return false;
        };
        let Some(heartbeat) = runtime_qword(&format!("Endpoint.{compact}.Heartbeat")) else {
            return false;
        };
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        heartbeat_fresh(Some(heartbeat), now)
    }
    #[cfg(not(windows))]
    {
        let _ = endpoint_id;
        false
    }
}

fn hold_duration_from_millis(milliseconds: u64) -> Duration {
    Duration::from_millis(milliseconds.min(MAX_HOLD_MILLISECONDS))
}

fn endpoint_engine_ready(endpoint_id: &str) -> bool {
    #[cfg(windows)]
    {
        let Some(compact) = compact_endpoint_guid(endpoint_id) else {
            return false;
        };
        runtime_dword(&format!("Endpoint.{compact}.EngineReady")) == Some(1)
    }
    #[cfg(not(windows))]
    {
        let _ = endpoint_id;
        false
    }
}

fn protocol_version_matches(version: Option<u32>) -> bool {
    version == Some(PROTOCOL_VERSION)
}

fn endpoint_protocol_matches(endpoint_id: &str) -> bool {
    #[cfg(windows)]
    {
        let Some(compact) = compact_endpoint_guid(endpoint_id) else {
            return false;
        };
        protocol_version_matches(runtime_dword(&format!(
            "Endpoint.{compact}.ProtocolVersion"
        )))
    }
    #[cfg(not(windows))]
    {
        let _ = endpoint_id;
        false
    }
}

#[cfg(windows)]
fn runtime_reg_value<T: Default>(
    value_name: &str,
    flags: windows::Win32::System::Registry::REG_ROUTINE_FLAGS,
) -> Option<T> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE};

    let key: Vec<u16> = APO_RUNTIME_REG_PATH
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let name: Vec<u16> = value_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut value = T::default();
    let mut size = std::mem::size_of::<T>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            flags,
            None,
            Some((&mut value as *mut T).cast()),
            Some(&mut size),
        )
    };
    (status == ERROR_SUCCESS).then_some(value)
}

#[cfg(windows)]
fn runtime_qword(value_name: &str) -> Option<u64> {
    runtime_reg_value(value_name, windows::Win32::System::Registry::RRF_RT_QWORD)
}

#[cfg(windows)]
fn runtime_dword(value_name: &str) -> Option<u32> {
    runtime_reg_value(
        value_name,
        windows::Win32::System::Registry::RRF_RT_REG_DWORD,
    )
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let first = arguments.next();
    let result = match first.as_deref() {
        Some("--uninstall-startup") => uninstall_startup(),
        Some("--stop-running") => {
            #[cfg(windows)]
            {
                windows_runtime::signal_running_host()
            }
            #[cfg(not(windows))]
            {
                Ok(())
            }
        }
        Some("--dump") => arguments
            .next()
            .ok_or_else(|| "--dump requires an endpoint GUID".to_string())
            .and_then(|endpoint_guid| dump_mapping(&endpoint_guid)),
        Some("--probe-endpoint") => arguments
            .next()
            .ok_or_else(|| "--probe-endpoint requires an endpoint ID".to_string())
            .and_then(|endpoint_id| probe_endpoint(&endpoint_id)),
        Some("--hold-endpoint") => (|| {
            let endpoint_id = arguments
                .next()
                .ok_or_else(|| "--hold-endpoint requires an endpoint ID".to_string())?;
            let milliseconds = arguments
                .next()
                .ok_or_else(|| "--hold-endpoint requires milliseconds".to_string())?
                .parse::<u64>()
                .map_err(|error| error.to_string())?;
            probe_audio_graph(&endpoint_id, hold_duration_from_millis(milliseconds))
        })(),
        None | Some("--help") => {
            eprintln!(
                "usage: audioflow-apo-host \
                 <--uninstall-startup|--stop-running|--dump <guid>|\
                 --probe-endpoint <id>|--hold-endpoint <id> <ms>>"
            );
            Ok(())
        }
        Some(other) => Err(format!("unknown argument: {other}")),
    };
    if let Err(error) = result {
        eprintln!("audioflow-apo-host: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heartbeat_window_and_endpoint_id_parsing() {
        let stale = audioflow_apo_protocol::HEARTBEAT_STALE_SECS;
        assert!(heartbeat_fresh(Some(100), 100 + stale));
        assert!(!heartbeat_fresh(Some(100), 100 + stale + 1));
        assert!(!heartbeat_fresh(None, 100));
        assert!(heartbeat_fresh(Some(102), 100));
        assert!(!heartbeat_fresh(Some(103), 100));
        assert!(!heartbeat_fresh(Some(u64::MAX), 100));
        let endpoint = "{0.0.0.00000000}.{EE4B0538-6E62-4EEB-BB22-B1DA3CAF8F37}";
        assert_eq!(
            compact_endpoint_guid(endpoint).as_deref(),
            Some("ee4b05386e624eebbb22b1da3caf8f37")
        );
        assert_eq!(
            compact_endpoint_guid("{ee4b0538-6e62-4eeb-bb22-b1da3caf8f37}").as_deref(),
            Some("ee4b05386e624eebbb22b1da3caf8f37")
        );
        assert!(compact_endpoint_guid("not-an-endpoint").is_none());
        assert!(protocol_version_matches(Some(PROTOCOL_VERSION)));
        assert!(!protocol_version_matches(Some(PROTOCOL_VERSION - 1)));
        assert!(!protocol_version_matches(None));
    }

    #[test]
    fn hold_duration_is_capped_to_bound() {
        assert_eq!(
            hold_duration_from_millis(500),
            Duration::from_millis(500)
        );
        assert_eq!(
            hold_duration_from_millis(MAX_HOLD_MILLISECONDS),
            Duration::from_millis(MAX_HOLD_MILLISECONDS)
        );
        assert_eq!(
            hold_duration_from_millis(u64::MAX),
            Duration::from_millis(MAX_HOLD_MILLISECONDS)
        );
    }
}
