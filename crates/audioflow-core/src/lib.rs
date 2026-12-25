pub mod audio_meter;
pub mod audio_win;
pub mod autoeq_online;
pub mod biquad;
pub mod device_db;
pub mod device_images;
pub mod diagnostics;
#[allow(clippy::new_without_default)]
pub mod drivers;
pub mod eq_fit;
pub mod eq_presets;
pub mod events;
pub mod hotplug;
pub mod hud_render;
pub mod libusb0_driver;
pub mod logger;
pub mod model;
pub mod native_apo;
pub mod process_watcher;
mod render_common;
pub mod share_card;
pub mod soft_eq;
pub mod state;
pub mod storage;
pub mod test_tone;
pub mod updater;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

pub use events::{CoreEvent, EventHub};
pub use state::{lock_unpoison, AppState};
