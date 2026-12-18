pub mod dwm;
pub mod single_instance;
pub mod tray;

#[derive(Debug, Clone, Copy)]
pub enum ShellCommand {
    ShowMainWindow,
    QuitApp,
}
