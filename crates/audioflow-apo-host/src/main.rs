use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, SystemTime};

use audioflow_apo_protocol::{LiveConfig, SharedEqData, SharedEqSnapshot};

const STARTUP_VALUE_NAME: &str = "AudioFlowApoHost";
const MAX_PROFILES_BYTES: u64 = 4 * 1024 * 1024;
const MAX_LIVE_BYTES: u64 = 64 * 1024;

#[cfg(windows)]
mod windows_runtime {
    use super::*;
    use windows::core::w;
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, SetLastError, ERROR_ALREADY_EXISTS, HANDLE, NO_ERROR,
    };
    use windows::Win32::Storage::FileSystem::{
        FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
        FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
    };
    use windows::Win32::System::Threading::{
        CreateEventW, CreateMutexW, OpenEventW, SetEvent, EVENT_MODIFY_STATE,
    };

    pub struct HostInstance {
        mutex: isize,
        stop_event: isize,
    }

    impl HostInstance {
        pub fn acquire() -> Result<Option<Self>, String> {
            unsafe {
                SetLastError(NO_ERROR);
                let mutex = CreateMutexW(None, false, w!("Local\\AudioFlow.ApoHost.Mutex"))
                    .map_err(|error| format!("create host mutex: {error}"))?;
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let _ = CloseHandle(mutex);
                    return Ok(None);
                }
                let stop_event =
                    match CreateEventW(None, true, false, w!("Local\\AudioFlow.ApoHost.Stop")) {
                        Ok(event) => event,
                        Err(error) => {
                            let _ = CloseHandle(mutex);
                            return Err(format!("create host stop event: {error}"));
                        }
                    };
                Ok(Some(Self {
                    mutex: mutex.0 as isize,
                    stop_event: stop_event.0 as isize,
                }))
            }
        }

        pub fn stop_event(&self) -> isize {
            self.stop_event
        }
    }

    impl Drop for HostInstance {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(HANDLE(self.stop_event as *mut core::ffi::c_void));
                let _ = CloseHandle(HANDLE(self.mutex as *mut core::ffi::c_void));
            }
        }
    }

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

    pub fn stop_requested(event: isize, timeout_ms: u32) -> bool {
        use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
        use windows::Win32::System::Threading::WaitForSingleObject;

        if event == 0 {
            thread::sleep(Duration::from_millis(u64::from(timeout_ms)));
            return false;
        }
        unsafe {
            WaitForSingleObject(HANDLE(event as *mut core::ffi::c_void), timeout_ms)
                == WAIT_OBJECT_0
        }
    }

    pub struct DirectoryWatcher {
        handle: isize,
    }

    impl DirectoryWatcher {
        pub fn new(directory: &Path) -> Self {
            use std::os::windows::ffi::OsStrExt;
            use windows::core::PCWSTR;

            let wide = directory
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect::<Vec<_>>();
            let handle = unsafe {
                FindFirstChangeNotificationW(
                    PCWSTR(wide.as_ptr()),
                    true,
                    FILE_NOTIFY_CHANGE_FILE_NAME
                        | FILE_NOTIFY_CHANGE_LAST_WRITE
                        | FILE_NOTIFY_CHANGE_SIZE,
                )
            }
            .map(|handle| handle.0 as isize)
            .unwrap_or(0);
            Self { handle }
        }

        pub fn wait(&mut self, stop_event: isize, timeout_ms: u32) -> bool {
            use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
            use windows::Win32::System::Threading::WaitForMultipleObjects;

            if self.handle == 0 {
                return stop_requested(stop_event, timeout_ms);
            }
            let handles = [
                HANDLE(stop_event as *mut core::ffi::c_void),
                HANDLE(self.handle as *mut core::ffi::c_void),
            ];
            let result = unsafe { WaitForMultipleObjects(&handles, false, timeout_ms) };
            if result == WAIT_OBJECT_0 {
                return true;
            }
            if result.0 == WAIT_OBJECT_0.0 + 1 {
                unsafe {
                    let _ =
                        FindNextChangeNotification(HANDLE(self.handle as *mut core::ffi::c_void));
                }
                thread::sleep(Duration::from_millis(10));
                return false;
            }
            false
        }

        pub fn is_active(&self) -> bool {
            self.handle != 0
        }
    }

    impl Drop for DirectoryWatcher {
        fn drop(&mut self) {
            if self.handle != 0 {
                unsafe {
                    let _ =
                        FindCloseChangeNotification(HANDLE(self.handle as *mut core::ffi::c_void));
                }
            }
        }
    }
}

fn state_dir() -> PathBuf {
    std::env::var_os("PUBLIC")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Users\Public"))
        .join("Documents")
        .join("AudioFlow")
        .join("Apo")
}

fn profiles_path() -> PathBuf {
    state_dir().join("profiles.json")
}

fn live_path() -> PathBuf {
    state_dir().join("live.json")
}

fn snapshots_dir() -> PathBuf {
    state_dir().join("snapshots")
}

fn snapshot_path(endpoint_guid: &str) -> Option<PathBuf> {
    let compact = endpoint_guid
        .chars()
        .filter(|character| character.is_ascii_hexdigit())
        .flat_map(char::to_lowercase)
        .collect::<String>();
    (compact.len() == 32).then(|| snapshots_dir().join(format!("{compact}.bin")))
}

fn snapshot_generation() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let millis = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0);
    (millis << 12) | (COUNTER.fetch_add(1, Ordering::Relaxed) & 0x0fff)
}

fn write_snapshot(endpoint_guid: &str, data: SharedEqData) -> Result<(), String> {
    let path =
        snapshot_path(endpoint_guid).ok_or_else(|| "invalid APO endpoint GUID".to_string())?;
    let parent = path
        .parent()
        .ok_or_else(|| "invalid APO snapshot path".to_string())?;
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let stage = parent.join(format!(
        ".{}.{}.stage",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("snapshot"),
        std::process::id()
    ));
    let generation = snapshot_generation();
    let snapshot = SharedEqSnapshot::new(generation, data);
    fs::write(&stage, snapshot.as_bytes()).map_err(|error| error.to_string())?;
    fs::rename(&stage, &path).map_err(|error| {
        let _ = fs::remove_file(&stage);
        error.to_string()
    })
}

#[derive(PartialEq)]
enum FileState {
    Missing,
    Unreadable {
        modified: Option<SystemTime>,
        len: u64,
    },
    Text {
        modified: Option<SystemTime>,
        len: u64,
        content: String,
    },
}

impl FileState {
    fn stamp(&self) -> Option<(Option<SystemTime>, u64)> {
        match self {
            Self::Unreadable { modified, len } | Self::Text { modified, len, .. } => {
                Some((*modified, *len))
            }
            Self::Missing => None,
        }
    }

    fn modified(&self) -> Option<SystemTime> {
        match self {
            Self::Missing => None,
            Self::Unreadable { modified, .. } | Self::Text { modified, .. } => *modified,
        }
    }
}

enum Change {
    Unchanged,
    Missing,
    Unreadable,
    Text(String),
}

fn read_if_changed(path: &Path, limit: u64, previous: &mut FileState) -> Change {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if matches!(previous, FileState::Missing) {
                return Change::Unchanged;
            }
            *previous = FileState::Missing;
            return Change::Missing;
        }
        Err(_) => {
            *previous = FileState::Unreadable {
                modified: None,
                len: 0,
            };
            return Change::Unreadable;
        }
    };
    let modified = metadata.modified().ok();
    let len = metadata.len();
    if previous.stamp() == Some((modified, len)) {
        return Change::Unchanged;
    }
    if len > limit {
        *previous = FileState::Unreadable { modified, len };
        return Change::Unreadable;
    }
    match fs::read_to_string(path) {
        Ok(content) => {
            *previous = FileState::Text {
                modified,
                len,
                content: content.clone(),
            };
            Change::Text(content)
        }
        Err(_) => {
            *previous = FileState::Unreadable { modified, len };
            Change::Unreadable
        }
    }
}

fn install_startup() -> Result<(), String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let task_command = format!("\"{}\"", executable.display());
    let status = Command::new("reg.exe")
        .args([
            "add",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            STARTUP_VALUE_NAME,
            "/t",
            "REG_SZ",
            "/d",
            &task_command,
            "/f",
        ])
        .status()
        .map_err(|error| error.to_string())?;
    if !status.success() {
        return Err(format!("reg add failed with exit code {:?}", status.code()));
    }
    Command::new(&executable)
        .spawn()
        .map_err(|error| error.to_string())?;
    Ok(())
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
    probe_audio_graph(endpoint_id, Duration::ZERO)?;
    for _ in 0..30 {
        if endpoint_heartbeat_fresh(endpoint_id) && endpoint_child_ok(endpoint_id) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err("AudioFlow DSP was bound but the APO did not initialize".to_string())
}

fn probe_audio_graph(endpoint_id: &str, hold: Duration) -> Result<(), String> {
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
            let result = (|| -> Result<(), String> {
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
                thread::sleep(if hold.is_zero() {
                    Duration::from_millis(500)
                } else {
                    hold
                });
                let _ = client.Stop();
                Ok(())
            })();
            if initialized {
                CoUninitialize();
            }
            result
        }
    }
    #[cfg(not(windows))]
    {
        let _ = endpoint_id;
        Err("WASAPI probing is only available on Windows".to_string())
    }
}

fn endpoint_heartbeat_fresh(endpoint_id: &str) -> bool {
    #[cfg(windows)]
    {
        let Some(guid) = endpoint_id.rsplit('{').next() else {
            return false;
        };
        let guid = format!("{{{guid}");
        let compact = guid
            .chars()
            .filter(|character| character.is_ascii_hexdigit())
            .flat_map(char::to_lowercase)
            .collect::<String>();
        let Some(heartbeat) = runtime_qword(&format!("Endpoint.{compact}.Heartbeat")) else {
            return false;
        };
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        now.saturating_sub(heartbeat) <= 5
    }
    #[cfg(not(windows))]
    {
        let _ = endpoint_id;
        false
    }
}

fn endpoint_child_ok(endpoint_id: &str) -> bool {
    #[cfg(windows)]
    {
        let Some(guid) = endpoint_id.rsplit('{').next() else {
            return false;
        };
        let guid = format!("{{{guid}");
        let compact = guid
            .chars()
            .filter(|character| character.is_ascii_hexdigit())
            .flat_map(char::to_lowercase)
            .collect::<String>();
        runtime_dword(&format!("Endpoint.{compact}.ChildOk")) != Some(0)
    }
    #[cfg(not(windows))]
    {
        let _ = endpoint_id;
        false
    }
}

#[cfg(windows)]
fn runtime_qword(value_name: &str) -> Option<u64> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_QWORD};

    let key = "SOFTWARE\\AudioFlow\\ApoProbe\\Runtime"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let name = value_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let mut value = 0_u64;
    let mut size = std::mem::size_of::<u64>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_QWORD,
            None,
            Some((&mut value as *mut u64).cast()),
            Some(&mut size),
        )
    };
    (status == ERROR_SUCCESS).then_some(value)
}

#[cfg(windows)]
fn runtime_dword(value_name: &str) -> Option<u32> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};

    let key = "SOFTWARE\\AudioFlow\\ApoProbe\\Runtime"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let name = value_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let mut value = 0_u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    (status == ERROR_SUCCESS).then_some(value)
}

struct Host {
    profiles: HashMap<String, SharedEqData>,
    profiles_state: FileState,
    live_state: FileState,
}

impl Host {
    fn new() -> Self {
        Self {
            profiles: HashMap::new(),
            profiles_state: FileState::Missing,
            live_state: FileState::Missing,
        }
    }

    fn publish(&mut self, endpoint_guid: &str, data: SharedEqData) {
        if let Err(error) = write_snapshot(endpoint_guid, data) {
            eprintln!("write snapshot for {endpoint_guid}: {error}");
        }
    }

    fn replace_profiles(&mut self, profiles: HashMap<String, SharedEqData>) {
        let stale = self
            .profiles
            .keys()
            .filter(|endpoint_guid| !profiles.contains_key(*endpoint_guid))
            .cloned()
            .collect::<Vec<_>>();
        self.profiles = profiles.clone();
        for (endpoint_guid, data) in &profiles {
            self.publish(endpoint_guid, *data);
        }
        for endpoint_guid in stale {
            self.publish(&endpoint_guid, SharedEqData::default());
        }
    }

    fn apply_profiles(&mut self, content: Option<&str>) {
        let profiles: HashMap<String, SharedEqData> = match content {
            Some(content) => match serde_json::from_str(content) {
                Ok(profiles) => profiles,
                Err(error) => {
                    eprintln!("invalid profiles.json: {error}");
                    return;
                }
            },
            None => HashMap::new(),
        };
        self.replace_profiles(profiles);
    }

    fn apply_live(&mut self, change: Change) {
        match change {
            Change::Text(content) => match serde_json::from_str::<LiveConfig>(&content) {
                Ok(live) => self.publish(&live.endpoint_guid, live.data),
                Err(error) => {
                    eprintln!("invalid live.json: {error}");
                    let profiles = self.profiles.clone();
                    self.replace_profiles(profiles);
                }
            },
            Change::Missing => {
                let profiles = self.profiles.clone();
                self.replace_profiles(profiles);
            }
            Change::Unreadable => {
                let profiles = self.profiles.clone();
                self.replace_profiles(profiles);
            }
            Change::Unchanged => {}
        }
    }

    fn poll(&mut self) {
        let profiles_path = profiles_path();
        let live_path = live_path();
        let profiles_change =
            read_if_changed(&profiles_path, MAX_PROFILES_BYTES, &mut self.profiles_state);
        let live_change = read_if_changed(&live_path, MAX_LIVE_BYTES, &mut self.live_state);
        let profiles_changed = !matches!(profiles_change, Change::Unchanged);
        let live_changed = !matches!(live_change, Change::Unchanged);
        if !profiles_changed && !live_changed {
            return;
        }

        let profiles_time = self.profiles_state.modified();
        let live_time = self.live_state.modified();
        let reset_live = matches!(&live_change, Change::Missing | Change::Unreadable);
        let profiles_first = profiles_changed && reset_live
            || live_changed && (!profiles_changed || profiles_time < live_time);
        if profiles_first {
            apply_profiles_change(self, profiles_change);
            apply_live_change(self, live_change);
        } else {
            apply_live_change(self, live_change);
            apply_profiles_change(self, profiles_change);
        }
    }

    fn run(&mut self, duration: Option<Duration>, stop_event: isize) {
        let deadline = duration.map(|value| SystemTime::now() + value);
        #[cfg(windows)]
        let mut watcher = windows_runtime::DirectoryWatcher::new(&state_dir());
        loop {
            self.poll();
            if deadline.is_some_and(|deadline| SystemTime::now() >= deadline) {
                break;
            }
            #[cfg(windows)]
            {
                if !watcher.is_active() {
                    watcher = windows_runtime::DirectoryWatcher::new(&state_dir());
                }
                if watcher.wait(stop_event, 1_000) {
                    break;
                }
            }
            #[cfg(not(windows))]
            let _ = stop_event;
        }
    }
}

fn apply_profiles_change(host: &mut Host, change: Change) {
    match change {
        Change::Text(content) => host.apply_profiles(Some(&content)),
        Change::Missing => host.apply_profiles(None),
        Change::Unchanged | Change::Unreadable => {}
    }
}

fn apply_live_change(host: &mut Host, change: Change) {
    host.apply_live(change);
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let first = arguments.next();
    let result = match first.as_deref() {
        Some("--install-startup") => install_startup(),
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
            probe_audio_graph(&endpoint_id, Duration::from_millis(milliseconds))
        })(),
        Some("--run-for-ms") => arguments
            .next()
            .ok_or_else(|| "--run-for-ms requires milliseconds".to_string())
            .and_then(|milliseconds| {
                milliseconds
                    .parse::<u64>()
                    .map_err(|error| error.to_string())
            })
            .and_then(|milliseconds| run_host(Some(Duration::from_millis(milliseconds)))),
        _ => run_host(None),
    };
    if let Err(error) = result {
        eprintln!("audioflow-apo-host: {error}");
        std::process::exit(1);
    }
}

fn run_host(duration: Option<Duration>) -> Result<(), String> {
    #[cfg(windows)]
    {
        let Some(instance) = windows_runtime::HostInstance::acquire()? else {
            return Ok(());
        };
        let mut host = Host::new();
        host.run(duration, instance.stop_event());
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let mut host = Host::new();
        host.run(duration, 0);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_file_cache_reads_only_new_atomic_replacements() {
        let directory =
            std::env::temp_dir().join(format!("audioflow-apo-host-test-{}", std::process::id()));
        fs::create_dir_all(&directory).expect("test directory");
        let path = directory.join("profiles.json");
        let mut state = FileState::Missing;

        assert!(matches!(
            read_if_changed(&path, 1024, &mut state),
            Change::Unchanged
        ));
        fs::write(&path, b"first").expect("initial file");
        assert!(matches!(
            read_if_changed(&path, 1024, &mut state),
            Change::Text(content) if content == "first"
        ));
        assert!(matches!(
            read_if_changed(&path, 1024, &mut state),
            Change::Unchanged
        ));

        thread::sleep(Duration::from_millis(2));
        let stage = directory.join("profiles.stage");
        fs::write(&stage, b"other").expect("staged replacement");
        fs::rename(&stage, &path).expect("atomic replacement");
        assert!(matches!(
            read_if_changed(&path, 1024, &mut state),
            Change::Text(content) if content == "other"
        ));
        thread::sleep(Duration::from_millis(2));
        fs::write(&stage, b"too-big-for-limit").expect("staged oversized replacement");
        fs::rename(&stage, &path).expect("oversized atomic replacement");
        assert!(matches!(
            read_if_changed(&path, 3, &mut state),
            Change::Unreadable
        ));

        fs::remove_file(&path).expect("remove test file");
        assert!(matches!(
            read_if_changed(&path, 1024, &mut state),
            Change::Missing
        ));
        fs::remove_dir_all(directory).expect("cleanup");
    }
}
