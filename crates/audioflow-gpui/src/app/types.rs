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
pub enum SettingsSection {
    Appearance,
    Tray,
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
            Self::Tray => 1,
            Self::Controls => 2,
            Self::Audio => 3,
            Self::Backup => 4,
            Self::Diagnostics => 5,
            Self::Updates => 6,
        }
    }

    pub fn matches_query(self, query: &str, lang: &str) -> bool {
        if query.trim().is_empty() {
            return true;
        }
        let (label_key, keywords) = match self {
            Self::Appearance => {
                (
                    "secAppearance",
                    "appearance theme dark light accent color wallpaper background image photo layout bento immersive material mica acrylic language hide non-hardware window bounds always on top pin sidebar collapsed splash 外观 主题 强调色 配色 壁纸 背景 图片 主题图片 布局 材质 语言 窗口 置顶 侧边栏 启动 动画",
                )
            }
            Self::Tray => {
                (
                    "secStartupTray",
                    "tray close hide autostart startup login start minimize profiles gain led sample rate format 托盘 关闭 自启 启动 最小化 配置 增益 采样率",
                )
            }
            Self::Controls => {
                (
                    "secControls",
                    "global hotkey shortcut volume step toggle window hud overlay duration 快捷键 热键 音量 步进 窗口 悬浮 提示 时长",
                )
            }
            Self::Audio => {
                (
                    "secAudio",
                    "audio device alias rename hidden show connect process game switch default output live ram preview safe volume cap limit peq chime live sync target curve loudness match rta spectrum 音频 设备 别名 重命名 隐藏 显示 自动 连接 进程 游戏 切换 默认 输出 预览 安全 音量 上限 提示音 实时 同步 目标曲线 响度 频谱",
                )
            }
            Self::Backup => (
                "secData",
                "backup export import restore data folder reset settings json profiles headphones iem preset library 备份 导出 导入 恢复 数据 文件夹 重置 预设 耳机 耳机库 调音库",
            ),
            Self::Updates => (
                "secAbout",
                "updates update check channel prerelease stable install version 更新 检查 安装 版本",
            ),
            Self::Diagnostics => (
                "secDiagnostics",
                "diagnostics logs report devices drivers copy debug probe inspector verify verifier hardware custom_device_db vid pid hid ble 诊断 日志 报告 设备 驱动 复制 探测 探测仪 验证 验证器 实机 自定义",
            ),
        };
        let localized = t(lang, label_key).to_lowercase();
        query
            .split_whitespace()
            .all(|term| keywords.contains(term) || localized.contains(term))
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

