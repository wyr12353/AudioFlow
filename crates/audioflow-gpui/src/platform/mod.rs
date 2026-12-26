pub mod async_wake;
pub mod dwm;
pub mod file_dialog;
pub mod hotkeys;
pub mod hud;
pub mod single_instance;
pub mod tray;

#[derive(Debug, Clone, Copy)]
pub enum ShellCommand {
    ShowMainWindow,
    ToggleMainWindow,
    QuitApp,
}
