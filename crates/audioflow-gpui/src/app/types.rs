use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivePage {
    Device,
    Peq,
    Settings,
}

impl ActivePage {
    pub fn transition_dir_to(self, target: Self) -> crate::anim::PageTransitionDir {
        use crate::anim::PageTransitionDir;
        match (self, target) {
            (Self::Device, Self::Peq | Self::Settings) | (Self::Peq, Self::Settings) => {
                PageTransitionDir::Forward
            }
            (Self::Peq | Self::Settings, Self::Device) | (Self::Settings, Self::Peq) => {
                PageTransitionDir::Backward
            }
            _ => PageTransitionDir::Forward,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsSubPage {
    SupportedDrivers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsSection {
    Appearance,
    General,
    Controls,
    Audio,
    Backup,
    Updates,
    Diagnostics,
}

impl SettingsSection {
    /// Visual order in the Settings sidebar navigation rail.
    pub fn nav_index(self) -> usize {
        match self {
            Self::Appearance => 0,
            Self::General => 1,
            Self::Controls => 2,
            Self::Audio => 3,
            Self::Backup => 4,
            Self::Diagnostics => 5,
            Self::Updates => 6,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoEqModalMode {
    Import,
    Export,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoEqImportTab {
    Online,
    Paste,
    Fit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeqViewMode {
    Response,
    Deviation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbSlot {
    A,
    B,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeqChannelEdit {
    Linked,
    Left,
    Right,
}

#[derive(Debug, Clone)]
pub struct PeqSlotSnapshot {
    pub bands: Vec<PeqBand>,
    pub dual_channel_peq: bool,
    pub bands_right: Vec<PeqBand>,
    pub global_gain_db: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BandCellField {
    Freq,
    Gain,
    Q,
}

#[derive(Debug, Clone)]
pub enum ActiveModal {
    None,
    AutoEq(AutoEqModalMode),
    Profile {
        editing_id: Option<String>,
    },
    ShareCard,
    ConfirmDeleteProfile {
        id: String,
        name: String,
    },
    ConfirmDeleteThemeImage {
        id: String,
        name: String,
    },
    ConfirmResetSettings,
    ConfirmUninstallSoftEqEngine,
    ConfirmUninstallLibusb0 {
        vid: u16,
        pid: u16,
        container_id: Option<String>,
    },
    ConfirmSwitchDevice {
        endpoint_id: String,
    },
    ConfirmApplyProfileWithUnsavedPeq {
        profile_id: String,
        device_key: Option<String>,
    },
    ConfirmWriteOnlyCommit,
    ConfirmFactoryReset {
        endpoint_id: String,
        device_name: String,
    },
    ConfirmImportBackup {
        path: PathBuf,
    },
    ConfirmQuitUnsavedPeq,
    EditDeviceAlias {
        device_key: String,
        original_name: String,
    },
    DevicePhotoPicker,
    HeadphonePreset {
        editing_id: Option<String>,
    },
    ConfirmDeleteHeadphone {
        id: String,
        name: String,
    },
    DeviceInspector,
    HardwareVerify {
        endpoint_id: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyRecordTarget {
    CycleDefaultOutput,
    TogglePeq,
    CycleGainMode,
    ToggleMute,
    VolumeUp,
    VolumeDown,
    ToggleWindow,
    ProfileDraft,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PresetPopoverTab {
    #[default]
    Scenes,
    Headphones,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopoverSlot {
    Format,
    Profiles,
    Target,
    EqPreset,
    PeqMore,
    BandType(usize),
    BandNodeContext(usize),
    DeviceContext,
    Settings(&'static str),
}

#[derive(Debug, Clone)]
pub struct DeviceContextMenu {
    pub endpoint_id: String,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone)]
pub struct ToastBanner {
    pub text: String,
    pub is_error: bool,
    pub seq: u64,
    pub dismissing: bool,
}

/// Tab group index shared by the modal backdrop and the keyboard focus trap.
pub(crate) const MODAL_TAB_GROUP: isize = 9_973;

