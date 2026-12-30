use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;

use crate::platform::ShellCommand;

#[cfg(windows)]
pub struct SingleInstanceGuard {
    mutex: isize,
    wake_event: isize,
    shutdown: Arc<AtomicBool>,
    listener: Arc<Mutex<Option<JoinHandle<()>>>>,
}

#[cfg(not(windows))]
pub struct SingleInstanceGuard;

#[cfg(windows)]
impl SingleInstanceGuard {
    pub fn acquire_or_signal(start_minimized: bool) -> Option<Self> {
        use windows::core::w;
        use windows::Win32::Foundation::{
            CloseHandle, GetLastError, SetLastError, ERROR_ALREADY_EXISTS, NO_ERROR,
        };
        use windows::Win32::System::Threading::{
            CreateEventW, CreateMutexW, OpenEventW, SetEvent, EVENT_MODIFY_STATE,
            SYNCHRONIZATION_SYNCHRONIZE,
        };
        use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

        const MUTEX_NAME: windows::core::PCWSTR = w!("Local\\AudioFlow_SingleInstance_Mutex");
        const WAKE_EVENT_NAME: windows::core::PCWSTR = w!("Local\\AudioFlow_ShowWindow_Event");

        unsafe {
            // Create/open the wake event before the mutex so a second instance
            // that detects the mutex can always signal the first instance, even
            // if the first instance is still starting up. Request SYNCHRONIZE too
            // so the primary instance can WaitForSingleObject on the handle.
            let wake_event_handle = CreateEventW(None, false, false, WAKE_EVENT_NAME)
                .ok()
                .or_else(|| {
                    OpenEventW(
                        EVENT_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE,
                        false,
                        WAKE_EVENT_NAME,
                    )
                    .ok()
                });

            SetLastError(NO_ERROR);
            let mutex = match CreateMutexW(None, false, MUTEX_NAME) {
                Ok(handle) => handle,
                Err(_) => {
                    if let Some(evt) = wake_event_handle {
                        let _ = CloseHandle(evt);
                    }
                    return None;
                }
            };
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(mutex);
                if !start_minimized {
                    let _ = AllowSetForegroundWindow(ASFW_ANY);
                    let evt = wake_event_handle.or_else(|| {
                        OpenEventW(EVENT_MODIFY_STATE, false, WAKE_EVENT_NAME).ok()
                    });
                    if let Some(evt) = evt {
                        let _ = SetEvent(evt);
                        let _ = CloseHandle(evt);
                    }
                } else if let Some(evt) = wake_event_handle {
                    let _ = CloseHandle(evt);
                }
                return None;
            }
            let wake_event = wake_event_handle
                .map(|h| h.0 as isize)
                .unwrap_or(0);
            Some(Self {
                mutex: mutex.0 as isize,
                wake_event,
                shutdown: Arc::new(AtomicBool::new(false)),
                listener: Arc::new(Mutex::new(None)),
            })
        }
    }

    pub fn is_active(&self) -> bool {
        self.mutex != 0
    }

    pub fn spawn_wake_listener(&self, shell_tx: mpsc::Sender<ShellCommand>) {
        use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
        use windows::Win32::System::Threading::{WaitForSingleObject, INFINITE};

        if self.wake_event == 0 {
            return;
        }
        let wake_event = self.wake_event;
        let shutdown = Arc::clone(&self.shutdown);
        let handle = std::thread::spawn(move || unsafe {
            let evt = HANDLE(wake_event as *mut core::ffi::c_void);
            while WaitForSingleObject(evt, INFINITE) == WAIT_OBJECT_0 {
                if shutdown.load(Ordering::Acquire) {
                    break;
                }
                let _ = shell_tx.send(ShellCommand::ShowMainWindow);
            }
        });
        if let Ok(mut slot) = self.listener.lock() {
            *slot = Some(handle);
        }
    }
}

#[cfg(windows)]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::System::Threading::SetEvent;

        self.shutdown.store(true, Ordering::Release);
        unsafe {
            if self.wake_event != 0 {
                let evt = HANDLE(self.wake_event as *mut core::ffi::c_void);
                let _ = SetEvent(evt);
                if let Ok(mut slot) = self.listener.lock() {
                    if let Some(handle) = slot.take() {
                        let _ = handle.join();
                    }
                }
                let _ = CloseHandle(evt);
            }
            if self.mutex != 0 {
                let _ = CloseHandle(HANDLE(self.mutex as *mut core::ffi::c_void));
            }
        }
    }
}

#[cfg(not(windows))]
impl SingleInstanceGuard {
    pub fn acquire_or_signal(_start_minimized: bool) -> Option<Self> {
        Some(Self)
    }
    pub fn is_active(&self) -> bool {
        false
    }
    pub fn spawn_wake_listener(&self, _shell_tx: mpsc::Sender<ShellCommand>) {}
}
