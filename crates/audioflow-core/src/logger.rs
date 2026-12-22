use std::collections::VecDeque;
#[cfg(not(test))]
use std::fs::{self, OpenOptions};
#[cfg(not(test))]
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(not(test))]
use crate::storage;

const MAX_RING_ENTRIES: usize = 80;
#[cfg(not(test))]
const MAX_LOG_FILE_BYTES: u64 = 256 * 1024;

static RING: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();
#[cfg(not(test))]
static FILE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn ring() -> &'static Mutex<VecDeque<String>> {
    RING.get_or_init(|| Mutex::new(VecDeque::with_capacity(MAX_RING_ENTRIES)))
}

fn format_timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}")
}

pub fn record(level: &str, scope: &str, message: &str) {
    let clean_msg = message.replace(['\r', '\n'], " ");
    let line = format!("[{}] [{}] [{}] {}", format_timestamp(), level, scope, clean_msg);

    {
        let mut guard = crate::state::lock_unpoison(ring());
        if guard.len() >= MAX_RING_ENTRIES {
            guard.pop_front();
        }
        guard.push_back(line.clone());
    }

    #[cfg(not(test))]
    {
        let _file_guard = crate::state::lock_unpoison(FILE_LOCK.get_or_init(|| Mutex::new(())));
        let path = storage::app_data_dir().join("audioflow.log");
        if let Ok(meta) = fs::metadata(&path) {
            if meta.len() >= MAX_LOG_FILE_BYTES {
                let rotated = storage::app_data_dir().join("audioflow.log.old");
                if fs::rename(&path, &rotated).is_err() {
                    // Another process/editor may hold the old file open. Truncate
                    // the active log instead of letting it grow without bound.
                    let _ = OpenOptions::new().write(true).truncate(true).open(&path);
                }
            }
        }
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(file, "{line}");
        }
    }
}

pub fn error(scope: &str, message: &str) {
    record("ERROR", scope, message);
}

pub fn info(scope: &str, message: &str) {
    record("INFO", scope, message);
}

pub fn recent_entries(limit: usize) -> Vec<String> {
    let guard = crate::state::lock_unpoison(ring());
    let skip = guard.len().saturating_sub(limit);
    guard.iter().skip(skip).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_buffer_retains_latest_entries_bounded() {
        for i in 0..10 {
            record("INFO", "test", &format!("entry-{i}"));
        }
        let recent = recent_entries(5);
        assert_eq!(recent.len(), 5);
        assert!(recent.last().unwrap().contains("entry-9"));
    }
}
