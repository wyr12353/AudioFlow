mod events;
mod hw_actions;
mod peq_actions;
mod profile_actions;
mod shortcuts;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use audioflow_core::audio_meter::AudioMeterEngine;
use audioflow_core::autoeq_online::{self, AutoEqIndexEntry, AutoEqSyncResult};
use audioflow_core::biquad::{
    clamp_global_gain_db, compute_combined_curve_at, compute_perceptual_loudness_db_at,
    recommended_preamp_db, DEFAULT_SAMPLE_RATE as DEFAULT_EQ_SAMPLE_RATE,
};
use audioflow_core::device_db;
use audioflow_core::device_images;
use audioflow_core::diagnostics;
use audioflow_core::eq_fit::{self, CurveOverlayData, EqFitRequest, EqFitResult};
use audioflow_core::events::CoreEvent;
use audioflow_core::model::{
    effective_system_volume_with_cap, AppDiagnostics, AppSettings, AppUpdateProgress, AudioFormat,
    FilterType, GainMode, HardwareControlsPatch, HardwareSnapshot, HardwareState, HeadphonePreset,
    HotkeyBinding, PeqBand, SavedTargetCurve, SavedThemeImage, SceneProfile, SoftDspExtras,
    SoftEqEngineStatus, SoftEqInstallProgress, UnifiedDevice, UpdateCheckResult,
};
use audioflow_core::share_card::{self, ShareCardOptions, ShareCardViewMode};
use audioflow_core::test_tone::{TestToneEngine, TestToneMode};
use audioflow_core::{lock_unpoison, process_watcher, storage, updater, AppState};
use gpui_kit::base::{
    Presence, ScrollbarEntrance, ScrollbarMotion, ScrollbarStyles, ScrollbarTheme, Transition,
};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::scroll::ScrollbarMode;
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::anim::{css_ease, ease_out, AnimState};
use crate::backdrop_blur;
use crate::i18n::{t, t_fmt, t_refresh_success};
use crate::platform::{dwm, file_dialog};
use crate::schedulers::{
    apply_settings_atomic, persist_latest_settings, rollback_staged_settings,
    stage_settings_update, HwWriteCoordinator, PeqRamCoordinator, VolumeWriteCoordinator,
    HW_SLIDER_DEBOUNCE, PEQ_RAM_DEBOUNCE, VOLUME_DEBOUNCE,
};
use crate::theme::AppPalette;
use crate::views::widgets::{device_matches_profile, is_peq_dirty};
use crate::views::{
    dashboard_bento, dashboard_immersive, modals, peq_editor, settings_page, sidebar, title_bar,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivePage {
    Device,
    Peq,
    Settings,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopoverSlot {
    Format,
    Profiles,
    Headphones,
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

pub struct AudioFlowApp {
    pub state: Arc<AppState>,
    pub(crate) root_focus: FocusHandle,
    pub(crate) modal_focus: FocusHandle,
    modal_focus_pending: bool,
    modal_restore_focus_pending: bool,
    pub(crate) root_focus_pending: bool,
    pub(crate) reveal_window_pending: bool,
    allow_quit: Arc<AtomicBool>,
    pub devices: Vec<UnifiedDevice>,
    pub selected_endpoint_id: Option<String>,
    pub settings: AppSettings,
    pub(crate) last_persisted_settings: AppSettings,
    pub profiles: Vec<SceneProfile>,
    pub headphones: Vec<HeadphonePreset>,
    pub soft_eq_status: SoftEqEngineStatus,
    pub soft_eq_progress: Option<SoftEqInstallProgress>,
    pub soft_eq_last_error: Option<String>,
    pub latest_update: Option<UpdateCheckResult>,
    pub update_progress: Option<AppUpdateProgress>,
    pub diagnostics_cache: Option<AppDiagnostics>,
    diagnostics_refresh_seq: u64,

    pub active_page: ActivePage,
    pub settings_section: SettingsSection,
    pub active_modal: ActiveModal,
    pub modal_closing: bool,
    pub modal_progress: f32,
    modal_gen: u64,
    pub format_menu_open: bool,
    pub profiles_menu_open: bool,
    pub headphones_menu_open: bool,
    pub target_menu_open: bool,
    pub eq_preset_menu_open: bool,
    pub band_type_menu_idx: Option<usize>,
    pub band_node_context_menu: Option<(usize, f32, f32)>,
    pub rendered_band_node_context_menu: Option<(usize, f32, f32)>,
    pub device_context_menu: Option<DeviceContextMenu>,
    pub settings_menu_open: Option<&'static str>,
    pub rendered_popover: Option<PopoverSlot>,
    pub rendered_device_context_menu: Option<DeviceContextMenu>,
    popover_gen: u64,
    pub popover_progress: f32,
    pub sidebar_collapsed: bool,
    pub hero_media_hovered: bool,
    pub pinned_on_top: bool,
    pub backdrop_active: bool,
    pub busy: bool,
    pub data_operation_busy: bool,
    pub format_saving: bool,
    pub default_device_saving: bool,
    pub profile_applying: bool,
    pub profile_io_busy: bool,
    pending_profile_apply: Option<(String, Option<String>)>,
    pending_theme_after_ripple: Option<String>,
    apply_profile_after_peq_save: Option<(String, Option<String>)>,
    profile_after_ram_restore: Option<(String, Option<String>)>,
    pub libusb0_busy: bool,
    pub checking_updates: bool,
    splash_started_at: Instant,
    splash_transition_started: Option<Instant>,
    splash_done: bool,
    pub hw_saving: bool,
    pub peq_saving: bool,
    quit_after_peq_save: bool,
    restore_ram_after_save: bool,
    quit_flushing_settings: bool,
    pub peq_saved_until: Option<std::time::Instant>,
    pub switching_slot: bool,
    pub peq_toggling_enabled: bool,
    external_sync_inflight: bool,
    last_focus_sync: Option<Instant>,
    window_visible: bool,
    window_active: bool,
    soft_eq_activation_attempted: HashSet<String>,
    volume_dragging: bool,
    volume_drag_seq: u64,
    volume_drag_last_change: Option<Instant>,
    volume_drag_timer_active: bool,
    deferred_external_volume: Option<(String, f32, bool)>,
    pub toast: Option<ToastBanner>,
    toast_seq: u64,
    pub anim: AnimState,
    pub hero_backdrop_view: Entity<dashboard_immersive::HeroBackdropView>,
    pub hero_backdrop_bounds: Rc<Cell<Bounds<Pixels>>>,

    // PEQ working state
    pub committed_hw: Option<HardwareState>,
    pub draft_hw: Option<HardwareState>,
    pub selected_band_idx: usize,
    pub dragging_band_idx: Option<usize>,
    pub(crate) peq_wheel_last_edit: Option<(usize, PeqChannelEdit, AbSlot, Instant)>,
    pub(crate) soft_dsp_seq: u64,
    pub(crate) soft_dsp_pending: Option<(String, audioflow_core::model::SoftDspExtras)>,
    pub(crate) soft_dsp_timer_active: bool,
    pub editing_band_cell: Option<(usize, BandCellField)>,
    pub band_cell_input: Entity<InputState>,
    pub auto_preamp: bool,
    pub undo_stack: Vec<PeqSlotSnapshot>,
    pub redo_stack: Vec<PeqSlotSnapshot>,
    pub ab_slot: AbSlot,
    pub ab_other: Option<PeqSlotSnapshot>,
    pub(crate) ab_other_undo: Vec<PeqSlotSnapshot>,
    pub(crate) ab_other_redo: Vec<PeqSlotSnapshot>,
    pub loudness_match: bool,
    pub target_preset_id: String,
    pub peq_view_mode: PeqViewMode,
    pub overlay: Option<CurveOverlayData>,
    pub active_profile_id: Option<String>,
    pub peq_channel_edit: PeqChannelEdit,
    pub solo_band_idx: Option<usize>,
    pub rta_enabled: bool,
    pub audio_meter: AudioMeterEngine,
    pub peq_meter_view: Entity<peq_editor::PeqMeterBarView>,
    pub peq_rta_view: Entity<peq_editor::PeqRtaOverlayView>,
    pub meter_poll_active: bool,
    pub custom_targets: Vec<SavedTargetCurve>,

    // Test tone engine
    pub test_tone: TestToneEngine,
    pub test_tone_open: bool,
    pub test_tone_mode: TestToneMode,
    pub test_tone_freq: f32,
    pub test_tone_level_db: f32,

    // Modal state + text inputs
    pub autoeq_tab: AutoEqImportTab,
    pub autoeq_smart_refit: bool,
    pub autoeq_search_input: Entity<InputState>,
    pub autoeq_paste_input: Entity<TextareaState>,
    pub autoeq_results: Vec<AutoEqIndexEntry>,
    pub autoeq_sync_info: Option<AutoEqSyncResult>,
    pub autoeq_syncing: bool,
    pub autoeq_applying_path: Option<String>,
    pub autoeq_pasting: bool,
    autoeq_search_seq: u64,
    pub autoeq_export_text: String,
    pub fit_measured_input: Entity<TextareaState>,
    pub fit_measured_csv: String,
    pub fit_measured_label: String,
    pub fit_target_preset: String,
    pub fit_target_input: Entity<TextareaState>,
    pub fit_target_csv: String,
    pub fit_target_label: String,
    pub fit_max_hz: u32,
    pub fit_result: Option<EqFitResult>,
    pub fit_running: bool,

    pub profile_name_input: Entity<InputState>,
    pub profile_proc_input: Entity<InputState>,
    pub profile_overwrite_id: Option<String>,
    pub profile_overwrite_menu_open: bool,
    pub profile_include_format: bool,
    pub profile_include_hardware: bool,
    pub profile_include_volume: bool,
    pub profile_auto_apply: bool,
    pub profile_refresh_snapshot: bool,
    pub profile_processes: Vec<String>,
    pub profile_foreground_only: bool,
    pub profile_hotkey: Option<HotkeyBinding>,
    pub running_processes: Vec<String>,
    process_list_refresh_seq: u64,
    pub recording_hotkey: Option<HotkeyRecordTarget>,
    pub hotkey_conflicts: HashMap<String, String>,

    pub share_subtitle_input: Entity<InputState>,
    pub share_curve_label: Option<String>,
    pub share_preview_img: Option<Arc<RenderImage>>,
    pub share_prev_preview_img: Option<Arc<RenderImage>>,
    pub share_preview_seq: u64,
    pub share_card_dark: bool,
    pub share_copying: bool,
    pub share_card_saving: bool,
    pub share_rendering: bool,

    pub settings_search_input: Entity<InputState>,
    pub device_alias_input: Entity<InputState>,
    pub settings_query: String,

    // Headphone preset editor modal state
    pub hp_name_input: Entity<InputState>,
    pub hp_form_factor: String,
    pub hp_safe_cap_enabled: bool,
    pub hp_safe_cap_percent: u8,
    pub hp_recommended_gain: Option<GainMode>,
    pub hp_capture_current_peq: bool,

    // Community device inspector & hardware verifier state
    pub inspector_reports: Vec<diagnostics::InspectedDeviceReport>,
    pub inspector_busy: bool,
    pub custom_db_status: device_db::CustomDeviceDbStatus,
    pub custom_db_reloading: bool,
    pub verify_report: Option<diagnostics::HardwareVerificationReport>,
    pub verify_error: Option<String>,
    pub verify_busy: bool,
    pub(crate) verify_seq: u64,
    pub verify_manual_gain: bool,
    pub verify_manual_filter: bool,
    pub verify_manual_peq: bool,
    pub verify_manual_led: bool,

    // Resolved per-device references into the shared image library
    pub device_image_paths: HashMap<String, Option<String>>,
    // Shared custom image library (`theme_images/index.json`) + cached resolved paths
    pub theme_images: Vec<SavedThemeImage>,
    pub theme_image_paths: HashMap<String, PathBuf>,
    pub image_manager_target: Option<String>,

    // Schedulers
    pub peq_ram: Arc<PeqRamCoordinator>,
    pub hw_queue: Arc<HwWriteCoordinator>,
    pub volume_queue: Arc<VolumeWriteCoordinator>,
    _subscriptions: Vec<Subscription>,
}

pub(super) fn revert_hw_patch_fields(
    hardware: &mut HardwareState,
    patch: &HardwareControlsPatch,
    actual: &HardwareState,
) {
    if patch.gain_mode.is_some() {
        hardware.gain_mode = actual.gain_mode;
    }
    if patch.dac_work_mode.is_some() {
        hardware.dac_work_mode = actual.dac_work_mode;
    }
    if patch.dac_filter.is_some() {
        hardware.dac_filter = actual.dac_filter;
    }
    if patch.dac_balance.is_some() {
        hardware.dac_balance = actual.dac_balance;
    }
    if patch.mic_gain_db.is_some() {
        hardware.mic_gain_db = actual.mic_gain_db;
    }
    if patch.led_enabled.is_some() {
        hardware.led_enabled = actual.led_enabled;
    }
    if patch.dre_enabled.is_some() {
        hardware.dre_enabled = actual.dre_enabled;
    }
    if patch.depop_enabled.is_some() {
        hardware.depop_enabled = actual.depop_enabled;
    }
    for key in patch.extra_values.keys() {
        if let Some(value) = actual.extra_values.get(key) {
            hardware.extra_values.insert(key.clone(), *value);
        } else {
            hardware.extra_values.remove(key);
        }
    }
}

pub(super) fn sync_hw_non_peq_fields(target: &mut HardwareState, actual: &HardwareState) {
    target.gain_mode = actual.gain_mode;
    target.dac_work_mode = actual.dac_work_mode;
    target.dac_filter = actual.dac_filter;
    target.dac_balance = actual.dac_balance;
    target.mic_gain_db = actual.mic_gain_db;
    target.led_enabled = actual.led_enabled;
    target.dre_enabled = actual.dre_enabled;
    target.depop_enabled = actual.depop_enabled;
    target.extra_values = actual.extra_values.clone();
    target.soft_dsp_extras = actual.soft_dsp_extras;
}

pub(super) fn peq_sync_matches(current: &HardwareState, actual: &HardwareState) -> bool {
    audioflow_core::state::peq_states_match_for_sync(current, actual)
}

pub(super) fn hardware_sync_matches(current: &HardwareState, actual: &HardwareState) -> bool {
    audioflow_core::state::hardware_states_match_for_sync(current, actual)
}

impl AudioFlowApp {
    pub fn new(
        state: Arc<AppState>,
        allow_quit: Arc<AtomicBool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let settings = lock_unpoison(&state.settings).clone();
        let devices = lock_unpoison(&state.devices).clone();
        let profiles = lock_unpoison(&state.profiles).clone();
        let headphones = lock_unpoison(&state.headphones).clone();
        let soft_eq_status = audioflow_core::native_apo::engine_status();
        let latest_update = lock_unpoison(&state.latest_update).clone();
        let selected_endpoint_id = devices
            .iter()
            .find(|d| d.is_default)
            .or_else(|| devices.first())
            .map(|d| d.endpoint_id.clone());

        let initial_hw = selected_endpoint_id
            .as_deref()
            .and_then(|id| devices.iter().find(|d| d.endpoint_id == id))
            .and_then(|d| d.hardware.clone());
        let root_focus = cx.focus_handle();
        // Focused programmatically when a modal opens; excluded from Tab stops
        // so Tab cycles only through interactive controls inside the group.
        let modal_focus = cx.focus_handle().tab_stop(false);

        let lang = settings.language.clone();
        let autoeq_search_input = cx
            .new(|cx| InputState::new(window, cx).placeholder(t(&lang, "autoEqSearchPlaceholder")));
        let autoeq_paste_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Preamp: -4.0 dB\nFilter 1: ON PK Fc 105 Hz Gain 3.5 dB Q 0.71")
        });
        let fit_measured_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("frequency,raw\n20,0.0\n1000,0.0\n20000,-3.0")
        });
        let fit_target_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("frequency,target\n20,4.0\n1000,0.0\n20000,-2.0")
        });
        let fit_measured_sub = cx.subscribe(
            &fit_measured_input,
            |this: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let val = this.fit_measured_input.read(cx).value().to_string();
                    if val != this.fit_measured_csv {
                        this.fit_measured_csv = val;
                        this.fit_result = None;
                        cx.notify();
                    }
                }
            },
        );
        let fit_target_sub = cx.subscribe(
            &fit_target_input,
            |this: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let val = this.fit_target_input.read(cx).value().to_string();
                    if val != this.fit_target_csv {
                        this.fit_target_csv = val;
                        this.fit_result = None;
                        cx.notify();
                    }
                }
            },
        );
        let profile_name_input = cx
            .new(|cx| InputState::new(window, cx).placeholder(t(&lang, "profileNamePlaceholder")));
        let profile_proc_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t(&lang, "triggerProcessPlaceholder"))
        });
        let profile_name_sub = cx.subscribe(
            &profile_name_input,
            |this: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) && !this.modal_closing {
                    if let ActiveModal::Profile { editing_id } = this.active_modal.clone() {
                        this.save_current_profile(editing_id, cx);
                    }
                }
            },
        );
        let profile_proc_sub = cx.subscribe_in(
            &profile_proc_input,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) && !this.modal_closing {
                    this.add_profile_process_from_input(window, cx);
                }
            },
        );
        let settings_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t(&lang, "settingsSearchPlaceholder"))
        });
        let device_alias_input = cx
            .new(|cx| InputState::new(window, cx).placeholder(t(&lang, "deviceAliasPlaceholder")));
        let hp_name_input = cx
            .new(|cx| InputState::new(window, cx).placeholder(t(&lang, "hpNamePlaceholder")));
        let hp_name_sub = cx.subscribe(
            &hp_name_input,
            |this: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) && !this.modal_closing {
                    if let ActiveModal::HeadphonePreset { editing_id } = this.active_modal.clone() {
                        this.save_headphone_preset(editing_id, cx);
                    }
                }
            },
        );
        let device_alias_sub = cx.subscribe_in(
            &device_alias_input,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) && !this.modal_closing {
                    if let ActiveModal::EditDeviceAlias { device_key, .. } =
                        this.active_modal.clone()
                    {
                        this.save_device_alias(device_key, window, cx);
                    }
                }
            },
        );
        let settings_search_subscription = cx.subscribe(
            &settings_search_input,
            |this: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = this.settings_search_input.read(cx).value().to_string();
                    this.set_settings_query(query, cx);
                }
            },
        );
        let autoeq_search_subscription = cx.subscribe(
            &autoeq_search_input,
            |this: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.refresh_autoeq_search(cx);
                }
            },
        );
        let band_cell_input = cx.new(|cx| InputState::new(window, cx));
        let band_cell_sub = cx.subscribe_in(
            &band_cell_input,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    this.commit_band_cell_edit(true, window, cx);
                }
                InputEvent::Blur => {
                    this.commit_band_cell_edit(false, window, cx);
                }
                _ => {}
            },
        );
        let share_subtitle_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Parametric EQ"));
        let share_sub_subscription = cx.subscribe(
            &share_subtitle_input,
            |this: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change)
                    && matches!(this.active_modal, ActiveModal::ShareCard)
                {
                    this.refresh_share_card_preview(cx);
                }
            },
        );

        let auto_preamp = settings.auto_preamp_default;
        let pinned_on_top = settings.start_always_on_top;
        let share_card_dark = Self::is_dark_mode(&settings.theme);
        let sidebar_collapsed_init = settings.sidebar_collapsed_default;
        let skip_splash_init = settings.skip_splash;
        let loudness_match_init = settings.peq_loudness_match_default;
        let rta_init = settings.peq_rta_default;

        Self::sync_gpui_theme(&settings.theme, &settings.accent_color, window, cx);
        let startup_material = if skip_splash_init {
            settings.chrome_material.as_str()
        } else {
            "acrylic"
        };
        let backdrop_active =
            dwm::apply_window_material(window, &settings.theme, startup_material, cx);

        let autoeq_results = {
            let idx = lock_unpoison(&state.autoeq_index);
            autoeq_online::search_entries(&idx, "", 40)
        };

        let appearance_sub = cx.observe_window_appearance(window, |this, window, cx| {
            if this.settings.theme == "system" {
                audioflow_core::storage::invalidate_windows_dark_theme_cache();
                Self::sync_gpui_theme(
                    &this.settings.theme,
                    &this.settings.accent_color,
                    window,
                    cx,
                );
                let material = if this.splash_done {
                    this.settings.chrome_material.as_str()
                } else {
                    "acrylic"
                };
                this.backdrop_active =
                    dwm::apply_window_material(window, &this.settings.theme, material, cx);
                this.share_card_dark = Self::is_dark_mode(&this.settings.theme);
                cx.notify();
            }
        });
        let focus_sync_sub = cx.observe_window_activation(window, |this, window, cx| {
            this.window_active = window.is_window_active();
            if window.is_window_active() {
                this.maybe_activate_soft_eq_silent();
                this.sync_from_external_tools(cx);
            } else if this.recording_hotkey.take().is_some() {
                // Alt-Tab away while recording: cancel instead of capturing the
                // next key pressed in another application.
                cx.notify();
            }
        });
        let visibility_sub = cx.observe_window_visibility(window, |this, visibility, _, cx| {
            let visible = visibility.is_visible();
            this.window_visible = visible;
            this.state.set_live_sync_window_visible(visible);
            if visible {
                this.audio_meter.set_rta_enabled(this.rta_enabled);
                this.sync_audio_meter_for_active(cx);
            } else {
                this.audio_meter.stop();
                this.clear_meter_views(cx);
            }
        });

        let self_entity = cx.entity();
        let self_weak = self_entity.downgrade();
        let peq_meter_view = cx.new(|_| peq_editor::PeqMeterBarView::new(self_weak.clone()));
        let peq_rta_view = cx.new(|_| peq_editor::PeqRtaOverlayView::new(self_weak));
        let hero_backdrop_view =
            cx.new(|cx| dashboard_immersive::HeroBackdropView::new(self_entity, cx));
        let hero_backdrop_bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));

        let mut app = Self {
            state: Arc::clone(&state),
            root_focus,
            allow_quit,
            devices,
            selected_endpoint_id,
            last_persisted_settings: settings.clone(),
            settings,
            profiles,
            headphones,
            soft_eq_status,
            soft_eq_progress: None,
            soft_eq_last_error: None,
            latest_update,
            update_progress: None,
            diagnostics_cache: None,
            diagnostics_refresh_seq: 0,
            active_page: ActivePage::Device,
            settings_section: SettingsSection::Appearance,
            active_modal: ActiveModal::None,
            modal_closing: false,
            modal_progress: 0.0,
            modal_gen: 0,
            modal_focus,
            modal_focus_pending: false,
            modal_restore_focus_pending: false,
            root_focus_pending: false,
            reveal_window_pending: false,
            format_menu_open: false,
            profiles_menu_open: false,
            headphones_menu_open: false,
            target_menu_open: false,
            eq_preset_menu_open: false,
            band_type_menu_idx: None,
            band_node_context_menu: None,
            rendered_band_node_context_menu: None,
            device_context_menu: None,
            settings_menu_open: None,
            rendered_popover: None,
            rendered_device_context_menu: None,
            popover_gen: 0,
            popover_progress: 0.0,
            sidebar_collapsed: sidebar_collapsed_init,
            hero_media_hovered: false,
            pinned_on_top,
            backdrop_active,
            busy: false,
            data_operation_busy: false,
            format_saving: false,
            default_device_saving: false,
            profile_applying: false,
            profile_io_busy: false,
            pending_profile_apply: None,
            pending_theme_after_ripple: None,
            apply_profile_after_peq_save: None,
            profile_after_ram_restore: None,
            libusb0_busy: false,
            checking_updates: false,
            splash_started_at: Instant::now(),
            splash_transition_started: None,
            splash_done: skip_splash_init,
            hw_saving: false,
            peq_saving: false,
            quit_after_peq_save: false,
            restore_ram_after_save: false,
            quit_flushing_settings: false,
            peq_saved_until: None,
            switching_slot: false,
            peq_toggling_enabled: false,
            external_sync_inflight: false,
            last_focus_sync: None,
            window_visible: !state.start_minimized,
            window_active: !state.start_minimized,
            soft_eq_activation_attempted: HashSet::new(),
            volume_dragging: false,
            volume_drag_seq: 0,
            volume_drag_last_change: None,
            volume_drag_timer_active: false,
            deferred_external_volume: None,
            toast: None,
            toast_seq: 0,
            anim: AnimState::new(),
            hero_backdrop_view,
            hero_backdrop_bounds,
            committed_hw: initial_hw.clone(),
            draft_hw: initial_hw.clone(),
            selected_band_idx: 0,
            dragging_band_idx: None,
            peq_wheel_last_edit: None,
            soft_dsp_seq: 0,
            soft_dsp_pending: None,
            soft_dsp_timer_active: false,
            editing_band_cell: None,
            band_cell_input,
            auto_preamp,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            ab_slot: AbSlot::A,
            ab_other: None,
            ab_other_undo: Vec::new(),
            ab_other_redo: Vec::new(),
            loudness_match: loudness_match_init,
            target_preset_id: "none".into(),
            peq_view_mode: PeqViewMode::Response,
            overlay: None,
            active_profile_id: None,
            peq_channel_edit: if initial_hw.as_ref().is_some_and(|h| h.dual_channel_peq) {
                PeqChannelEdit::Left
            } else {
                PeqChannelEdit::Linked
            },
            solo_band_idx: None,
            rta_enabled: rta_init,
            audio_meter: AudioMeterEngine::new(),
            peq_meter_view,
            peq_rta_view,
            meter_poll_active: false,
            custom_targets: storage::load_custom_targets(),
            test_tone: TestToneEngine::new(),
            test_tone_open: false,
            test_tone_mode: TestToneMode::Sine,
            test_tone_freq: 1000.0,
            test_tone_level_db: -24.0,
            autoeq_tab: AutoEqImportTab::Online,
            autoeq_smart_refit: true,
            autoeq_search_input,
            autoeq_paste_input,
            autoeq_results,
            autoeq_sync_info: None,
            autoeq_syncing: false,
            autoeq_applying_path: None,
            autoeq_pasting: false,
            autoeq_search_seq: 0,
            autoeq_export_text: String::new(),
            fit_measured_input,
            fit_measured_csv: String::new(),
            fit_measured_label: String::new(),
            fit_target_preset: "harman_ie_2019".into(),
            fit_target_input,
            fit_target_csv: String::new(),
            fit_target_label: String::new(),
            fit_max_hz: 10_000,
            fit_result: None,
            fit_running: false,
            profile_name_input,
            profile_proc_input,
            profile_overwrite_id: None,
            profile_overwrite_menu_open: false,
            profile_include_format: true,
            profile_include_hardware: true,
            profile_include_volume: false,
            profile_auto_apply: false,
            profile_refresh_snapshot: true,
            profile_processes: Vec::new(),
            profile_foreground_only: false,
            profile_hotkey: None,
            running_processes: Vec::new(),
            process_list_refresh_seq: 0,
            recording_hotkey: None,
            hotkey_conflicts: HashMap::new(),
            share_subtitle_input,
            share_curve_label: None,
            share_preview_img: None,
            share_prev_preview_img: None,
            share_preview_seq: 0,
            share_card_dark,
            share_copying: false,
            share_card_saving: false,
            share_rendering: false,
            settings_search_input,
            device_alias_input,
            settings_query: String::new(),
            hp_name_input,
            hp_form_factor: "iem".to_string(),
            hp_safe_cap_enabled: false,
            hp_safe_cap_percent: 60,
            hp_recommended_gain: None,
            hp_capture_current_peq: true,
            inspector_reports: Vec::new(),
            inspector_busy: false,
            custom_db_status: device_db::custom_device_db_status(),
            custom_db_reloading: false,
            verify_report: None,
            verify_error: None,
            verify_busy: false,
            verify_seq: 0,
            verify_manual_gain: false,
            verify_manual_filter: false,
            verify_manual_peq: false,
            verify_manual_led: false,
            device_image_paths: HashMap::new(),
            theme_images: Vec::new(),
            theme_image_paths: HashMap::new(),
            image_manager_target: None,
            peq_ram: Arc::new(PeqRamCoordinator::default()),
            hw_queue: Arc::new(HwWriteCoordinator::default()),
            volume_queue: Arc::new(VolumeWriteCoordinator::default()),
            _subscriptions: vec![
                settings_search_subscription,
                device_alias_sub,
                hp_name_sub,
                autoeq_search_subscription,
                fit_measured_sub,
                fit_target_sub,
                profile_name_sub,
                profile_proc_sub,
                band_cell_sub,
                share_sub_subscription,
                appearance_sub,
                focus_sync_sub,
                visibility_sub,
            ],
        };

        let _ = device_images::cleanup_orphaned_theme_files();
        app.reload_theme_images_cache();
        app.migrate_unified_image_storage();
        app.apply_default_target_preset();
        app.audio_meter.set_rta_enabled(app.rta_enabled);
        app.refresh_all_device_images_silent();
        app.subscribe_core_events(cx);
        if app.splash_done {
            let notices = std::mem::take(&mut *lock_unpoison(&app.state.startup_notices));
            if !notices.is_empty() {
                app.notify(notices.join(" "), true, cx);
            }
        }
        if !app.splash_done {
            cx.spawn_in(window, async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let keep_running =
                    this.update_in(cx, |this, window, cx| this.tick_splash(window, cx));
                if !matches!(keep_running, Ok(true)) {
                    break;
                }
            })
            .detach();
        }
        app.root_focus.focus(window, cx);
        app
    }

    fn tick_splash(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.splash_done {
            return false;
        }
        cx.notify();
        let now = Instant::now();
        let reduce_motion = cx.reduce_motion();
        if let Some(started) = self.splash_transition_started {
            if reduce_motion
                || now.duration_since(started) >= Duration::from_millis(SPLASH_TRANSITION_MS)
            {
                self.finish_splash(window, cx);
                return false;
            }
            return true;
        }

        let elapsed = now.duration_since(self.splash_started_at);
        let scan_done = self.state.startup_scan_complete.load(Ordering::Acquire);
        let timed_out = !scan_done && elapsed >= Duration::from_millis(SPLASH_MAX_WAIT_MS);
        if (scan_done || timed_out)
            && (reduce_motion || elapsed >= Duration::from_millis(SPLASH_LOGO_ANIMATION_MS))
        {
            if timed_out {
                audioflow_core::logger::record(
                    "WARN",
                    "app",
                    "startup device scan exceeded splash timeout; entering main window while scan completes in background",
                );
            }
            if reduce_motion {
                self.finish_splash(window, cx);
                return false;
            }
            self.splash_transition_started = Some(now);
            cx.notify();
        }
        true
    }

    fn finish_splash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.splash_done = true;
        self.splash_transition_started = None;
        self.backdrop_active = dwm::apply_window_material(
            window,
            &self.settings.theme,
            &self.settings.chrome_material,
            cx,
        );
        let notices = std::mem::take(&mut *lock_unpoison(&self.state.startup_notices));
        if !notices.is_empty() {
            self.notify(notices.join(" "), true, cx);
        }
        cx.notify();
    }

    fn splash_logo_state(&self, reduce_motion: bool) -> (f32, f32) {
        splash_logo_animation(self.splash_started_at.elapsed(), reduce_motion)
    }

    fn splash_transition_layers(&self, reduce_motion: bool) -> (f32, f32, f32) {
        let Some(started) = self.splash_transition_started else {
            return (0.0, 0.0, 1.0);
        };
        if reduce_motion {
            (1.0, 1.0, 0.0)
        } else {
            splash_transition_layers_at(started.elapsed())
        }
    }

    pub fn is_dark_mode(theme_pref: &str) -> bool {
        match theme_pref {
            "light" => false,
            "dark" => true,
            _ => storage::is_windows_dark_theme(),
        }
    }

    pub fn sync_gpui_theme(
        theme_pref: &str,
        accent_color: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        audioflow_core::storage::invalidate_windows_dark_theme_cache();
        let mode = if Self::is_dark_mode(theme_pref) {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        Theme::change(mode, Some(window), cx);
        let pal = AppPalette::resolve_with_accent(theme_pref, "none", accent_color, false);
        let (sb_thumb, sb_thumb_hover, sb_thumb_active): (Hsla, Hsla, Hsla) = if pal.dark {
            (
                rgba(0xffffff42).into(),
                rgba(0xffffff6c).into(),
                rgba(0xffffff94).into(),
            )
        } else {
            (
                rgba(0x0f172a36).into(),
                rgba(0x0f172a5c).into(),
                rgba(0x0f172a82).into(),
            )
        };
        Theme::update(cx, |theme| {
            theme.focus_ring = false;
            theme.radius = px(crate::theme::RADIUS_CONTROL);
            theme.colors.ring = pal.accent.opacity(0.65);
            theme.colors.input = if pal.dark {
                pal.border_subtle
            } else {
                pal.border_strong
            };
            theme.colors.border = pal.border_subtle;
            theme.colors.background = pal.bg_surface;
            theme.colors.foreground = pal.text_primary;
            theme.colors.muted_foreground = pal.text_muted;
            theme.colors.caret = pal.accent;
            theme.colors.selection = pal.accent_soft;
            theme.colors.primary = pal.accent;
            theme.colors.accent = pal.accent_soft;
            theme.colors.accent_foreground = pal.accent;
            theme.scrollbar_mode = ScrollbarMode::Scrolling;
            theme.colors.scrollbar = transparent_black();
            theme.colors.scrollbar_thumb = sb_thumb;
            theme.colors.scrollbar_thumb_hover = sb_thumb_hover;
        });
        gpui_kit::base::Theme::global_mut(cx).scrollbar = ScrollbarTheme::new()
            .with_mode(ScrollbarMode::Scrolling)
            .with_motion(
                ScrollbarMotion::default()
                    .with_idle(Duration::from_millis(1050))
                    .with_enter(Duration::from_millis(110))
                    .with_exit(Duration::from_millis(220))
                    .with_expand(Duration::from_millis(90))
                    .with_entrance(ScrollbarEntrance::Fade)
                    .with_thumb_hover_entrance(ScrollbarEntrance::Fade),
            )
            .with_styles(
                ScrollbarStyles::default()
                    .track(|style| style.bg(transparent_black()).width(px(12.0)))
                    .track_hover(|style| style.bg(transparent_black()).width(px(12.0)))
                    .track_active(|style| style.bg(transparent_black()).width(px(12.0)))
                    .thumb(|style| {
                        style
                            .bg(sb_thumb)
                            .width(px(4.5))
                            .inset(px(3.0))
                            .radius(px(999.0))
                            .min_length(px(36.0))
                    })
                    .thumb_hover(|style| {
                        style
                            .bg(sb_thumb_hover)
                            .width(px(6.5))
                            .inset(px(2.5))
                            .radius(px(999.0))
                    })
                    .thumb_active(|style| {
                        style
                            .bg(sb_thumb_active)
                            .width(px(7.0))
                            .inset(px(2.5))
                            .radius(px(999.0))
                    }),
            );
        cx.refresh_windows();
    }

    pub fn palette(&self) -> AppPalette {
        AppPalette::resolve_with_accent(
            &self.settings.theme,
            &self.settings.chrome_material,
            &self.settings.accent_color,
            self.backdrop_active,
        )
    }

    /// Effective theme taking any mid-retraction theme switch into account so rapid
    /// clicks always alternate predictably and the title-bar icon reacts immediately.
    pub fn effective_theme(&self) -> &str {
        self.pending_theme_after_ripple
            .as_deref()
            .unwrap_or(&self.settings.theme)
    }

    /// Switches theme with a true frame-to-frame GPU circular reveal originating
    /// from `origin` (defaults to the title-bar theme button area). Captures the
    /// live window client frame before applying the new theme so the old UI is
    /// seamlessly revealed into the new UI with zero blank solid-color flash.
    ///
    /// Rapid clicks while a reveal is already in flight smoothly reverse/retarget
    /// the single active circle instead of capturing a mid-transition screenshot,
    /// preventing frozen nested rings.
    pub fn switch_theme_with_ripple(
        &mut self,
        next_theme: String,
        origin: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let live_dark = Self::is_dark_mode(&self.settings.theme);
        let new_dark = Self::is_dark_mode(&next_theme);
        let (accent, _, _, _) =
            crate::theme::accent_tokens(&self.settings.accent_color, new_dark);

        // If a reveal circle is already mid-flight, smoothly retract (back to the
        // captured old frame) or resume expanding (to the live new theme) without
        // ever calling PrintWindow on a partially revealed frame.
        if new_dark != live_dark && self.anim.retarget_theme_ripple(0.0, accent) {
            self.pending_theme_after_ripple = Some(next_theme);
            cx.notify();
            return;
        }
        if new_dark == live_dark && self.anim.retarget_theme_ripple(1.0, accent) {
            self.pending_theme_after_ripple = None;
            if self.settings.theme != next_theme {
                self.update_settings_with(|s| s.theme = next_theme, window, cx);
            } else {
                cx.notify();
            }
            return;
        }

        self.pending_theme_after_ripple = None;
        if live_dark != new_dark {
            let old_pal = self.palette();
            let vp = window.viewport_size();
            let vp_w = f32::from(vp.width).max(1.0);
            let vp_h = f32::from(vp.height).max(1.0);
            let (ox, oy) = origin
                .map(|p| (f32::from(p.x).clamp(0.0, vp_w), f32::from(p.y).clamp(0.0, vp_h)))
                .unwrap_or(((vp_w - 172.0).max(0.0), 18.0));
            let old_frame = if cx.reduce_motion() {
                None
            } else {
                dwm::window_hwnd_raw(window).and_then(dwm::capture_window_client_snapshot)
            };
            self.anim.trigger_theme_ripple(
                ox,
                oy,
                old_pal.bg_canvas,
                accent,
                old_frame,
                (vp_w, vp_h),
            );
        }
        self.update_settings_with(|s| s.theme = next_theme, window, cx);
    }

    pub fn lang(&self) -> &str {
        &self.settings.language
    }

    pub fn sync_input_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.settings.language.clone();
        self.autoeq_search_input.update(cx, |s, cx| {
            s.set_placeholder(t(&lang, "autoEqSearchPlaceholder"), window, cx);
        });
        self.profile_name_input.update(cx, |s, cx| {
            s.set_placeholder(t(&lang, "profileNamePlaceholder"), window, cx);
        });
        self.profile_proc_input.update(cx, |s, cx| {
            s.set_placeholder(t(&lang, "triggerProcessPlaceholder"), window, cx);
        });
        self.settings_search_input.update(cx, |s, cx| {
            s.set_placeholder(t(&lang, "settingsSearchPlaceholder"), window, cx);
        });
        self.device_alias_input.update(cx, |s, cx| {
            s.set_placeholder(t(&lang, "deviceAliasPlaceholder"), window, cx);
        });
        self.hp_name_input.update(cx, |s, cx| {
            s.set_placeholder(t(&lang, "hpNamePlaceholder"), window, cx);
        });
    }

    pub fn device_display_name(&self, dev: &UnifiedDevice) -> String {
        self.settings
            .device_aliases
            .get(&dev.device_key)
            .filter(|s| !s.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| dev.name.clone())
    }

    pub fn apply_default_target_preset(&mut self) {
        let preset_id = self.settings.peq_default_target_preset.clone();
        self.target_preset_id = preset_id.clone();
        if preset_id == "none" {
            self.overlay = None;
            self.peq_view_mode = PeqViewMode::Response;
        } else if let Some(saved_id) = preset_id.strip_prefix("saved:") {
            if let Some(saved) = self.custom_targets.iter().find(|t| t.id == saved_id) {
                self.overlay = eq_fit::custom_target_overlay(&saved.name, &saved.csv).ok();
            } else {
                self.target_preset_id = "none".into();
                self.overlay = None;
            }
        } else {
            self.overlay = Some(eq_fit::builtin_target_overlay(&preset_id));
        }
    }

    pub fn set_settings_query(&mut self, query: String, cx: &mut Context<Self>) {
        // Keep the user's current section while searching; the settings page
        // renders a unified cross-section result list, so silently switching
        // the selected section on every keystroke is unnecessary and jarring.
        self.settings_query = query;
        cx.notify();
    }

    pub fn active_headphone_for(&self, dev: &UnifiedDevice) -> Option<&HeadphonePreset> {
        let id = self.settings.active_headphone_ids.get(&dev.device_key)?;
        self.headphones.iter().find(|h| h.id == *id)
    }

    pub fn active_safe_volume_cap_percent(&self, dev: &UnifiedDevice) -> Option<u8> {
        if let Some(hp_cap) = self
            .active_headphone_for(dev)
            .and_then(|hp| hp.safe_volume_limit_percent)
        {
            return Some(hp_cap.clamp(20, 100));
        }
        if dev.is_hardware_dac() && self.settings.safe_volume_limit_enabled {
            return Some(self.settings.safe_volume_limit_percent.clamp(20, 100));
        }
        None
    }

    pub fn active_device(&self) -> Option<&UnifiedDevice> {
        let id = self.selected_endpoint_id.as_deref()?;
        self.devices.iter().find(|d| d.endpoint_id == id)
    }

    /// Endpoint mix sample rate used by the DSP/APO, for accurate EQ curves.
    pub fn active_sample_rate(&self) -> f64 {
        self.active_device()
            .and_then(|device| device.current_format)
            .map(|format| format.sample_rate as f64)
            .filter(|rate| rate.is_finite() && *rate > 0.0)
            .unwrap_or(DEFAULT_EQ_SAMPLE_RATE)
    }

    pub fn visible_devices(&self) -> Vec<&UnifiedDevice> {
        let filtered: Vec<&UnifiedDevice> = self
            .devices
            .iter()
            .filter(|d| {
                let explicitly_hidden = self.settings.hidden_device_keys.contains(&d.device_key);
                if explicitly_hidden {
                    return false;
                }
                !self.settings.hide_non_hardware_devices
                    || d.is_hardware_dac()
                    || d.is_default
                    || self.selected_endpoint_id.as_deref() == Some(d.endpoint_id.as_str())
            })
            .collect();
        if filtered.is_empty() && !self.devices.is_empty() {
            // Keep at least the default/first device accessible if user hid everything.
            self.devices
                .iter()
                .find(|d| d.is_default)
                .or_else(|| self.devices.first())
                .into_iter()
                .collect()
        } else {
            filtered
        }
    }

    pub fn is_peq_dirty(&self) -> bool {
        let dirty = is_peq_dirty(self.committed_hw.as_ref(), self.draft_hw.as_ref());
        self.state
            .peq_edit_dirty
            .store(dirty || self.solo_band_idx.is_some(), Ordering::Release);
        dirty
    }

    pub fn loudness_comp_db(&self) -> f32 {
        if !self.loudness_match {
            return 0.0;
        }
        let (Some(draft), Some(other)) = (&self.draft_hw, &self.ab_other) else {
            return 0.0;
        };
        let sample_rate = self.active_sample_rate();
        let shelf_slope = self
            .active_device()
            .and_then(|d| d.capabilities.as_ref())
            .is_some_and(|c| c.uses_shelf_slope());
        let cur_l = compute_perceptual_loudness_db_at(
            &draft.bands,
            draft.global_gain_db,
            sample_rate,
            shelf_slope,
        );
        let oth_l = compute_perceptual_loudness_db_at(
            &other.bands,
            other.global_gain_db,
            sample_rate,
            shelf_slope,
        );
        let delta = (cur_l.min(oth_l) - cur_l).min(0.0);
        ((delta * 10.0).round() / 10.0) as f32
    }

    pub fn notify(&mut self, text: impl Into<String>, is_error: bool, cx: &mut Context<Self>) {
        self.toast_seq += 1;
        let seq = self.toast_seq;
        let text = text.into();
        let ttl_ms = if is_error { 5200 } else { 3600 };
        self.toast = Some(ToastBanner {
            text,
            is_error,
            seq,
            dismissing: false,
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(ttl_ms))
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(banner) = &mut this.toast {
                    if banner.seq == seq && !banner.dismissing {
                        banner.dismissing = true;
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub fn dismiss_toast(&mut self, cx: &mut Context<Self>) {
        if let Some(banner) = &mut self.toast {
            if !banner.dismissing {
                banner.dismissing = true;
                cx.notify();
            }
        }
    }

    pub fn is_active_modal_device_bound(&self) -> bool {
        matches!(
            self.active_modal,
            ActiveModal::AutoEq(_)
                | ActiveModal::ShareCard
                | ActiveModal::Profile { .. }
                | ActiveModal::HardwareVerify { .. }
                | ActiveModal::ConfirmWriteOnlyCommit
                | ActiveModal::ConfirmFactoryReset { .. }
                | ActiveModal::ConfirmSwitchDevice { .. }
                | ActiveModal::ConfirmQuitUnsavedPeq
        )
    }

    pub fn clear_popovers_silent(&mut self) {
        self.format_menu_open = false;
        self.profiles_menu_open = false;
        self.headphones_menu_open = false;
        self.target_menu_open = false;
        self.eq_preset_menu_open = false;
        self.band_type_menu_idx = None;
        self.band_node_context_menu = None;
        self.rendered_band_node_context_menu = None;
        self.device_context_menu = None;
        self.settings_menu_open = None;
        self.rendered_popover = None;
        self.rendered_device_context_menu = None;
    }

    pub fn reset_device_scoped_animations(&self) {
        self.anim.reset_matching(
            |k| {
                k.starts_with("bento-")
                    || k.starts_with("imm-")
                    || k.starts_with("extra-")
                    || k.starts_with("soft-dsp-")
                    || k == "hero-photo-actions"
            },
            true,
        );
    }

    pub fn open_popover_slot(&self) -> Option<PopoverSlot> {
        if self.format_menu_open {
            Some(PopoverSlot::Format)
        } else if self.profiles_menu_open {
            Some(PopoverSlot::Profiles)
        } else if self.headphones_menu_open {
            Some(PopoverSlot::Headphones)
        } else if self.target_menu_open {
            Some(PopoverSlot::Target)
        } else if self.eq_preset_menu_open {
            Some(PopoverSlot::EqPreset)
        } else if let Some(idx) = self.band_type_menu_idx {
            Some(PopoverSlot::BandType(idx))
        } else if let Some((idx, _, _)) = self.band_node_context_menu {
            Some(PopoverSlot::BandNodeContext(idx))
        } else if self.device_context_menu.is_some() {
            Some(PopoverSlot::DeviceContext)
        } else {
            self.settings_menu_open.map(PopoverSlot::Settings)
        }
    }

    pub fn any_popover_open(&self) -> bool {
        self.open_popover_slot().is_some()
    }

    pub fn close_all_popovers(&mut self, cx: &mut Context<Self>) {
        if self.any_popover_open() {
            self.format_menu_open = false;
            self.profiles_menu_open = false;
            self.headphones_menu_open = false;
            self.target_menu_open = false;
            self.eq_preset_menu_open = false;
            self.band_type_menu_idx = None;
            self.band_node_context_menu = None;
            self.device_context_menu = None;
            self.settings_menu_open = None;
            cx.notify();
        }
    }

    pub fn open_modal(&mut self, modal: ActiveModal, cx: &mut Context<Self>) {
        self.clear_popovers_silent();
        self.recording_hotkey = None;
        self.editing_band_cell = None;
        self.dragging_band_idx = None;
        self.profile_overwrite_menu_open = false;
        self.hero_media_hovered = false;
        self.active_modal = modal;
        self.modal_closing = false;
        self.modal_gen = self.modal_gen.wrapping_add(1);
        self.modal_focus_pending = true;
        self.modal_restore_focus_pending = false;
        cx.notify();
    }

    pub fn open_device_context_menu(
        &mut self,
        endpoint_id: String,
        x: f32,
        y: f32,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_all_popovers(cx);
        self.device_context_menu = Some(DeviceContextMenu {
            endpoint_id,
            x: (x + 4.0).max(8.0),
            y: (y + 4.0).max(crate::theme::CONTROL_HEIGHT + 4.0),
        });
        cx.notify();
    }

    pub fn close_modal(&mut self, cx: &mut Context<Self>) {
        self.recording_hotkey = None;
        self.profile_overwrite_menu_open = false;
        if matches!(self.active_modal, ActiveModal::None) || self.modal_closing {
            return;
        }
        self.modal_closing = true;
        self.modal_restore_focus_pending = true;
        cx.notify();
    }

    pub fn navigate_to(&mut self, page: ActivePage, cx: &mut Context<Self>) {
        self.recording_hotkey = None;
        if self.active_page != page {
            let prev_page = self.active_page;
            self.close_all_popovers(cx);
            self.editing_band_cell = None;
            self.dragging_band_idx = None;
            self.hero_media_hovered = false;
            if page != ActivePage::Peq {
                self.test_tone.stop();
                self.test_tone_open = false;
                if self.solo_band_idx.take().is_some() {
                    self.schedule_live_ram_preview(cx);
                }
                self.audio_meter.stop();
                self.clear_meter_views(cx);
            }
            if page == ActivePage::Settings {
                self.refresh_diagnostics(cx);
            }
            if prev_page == ActivePage::Settings && page != ActivePage::Settings {
                self.root_focus_pending = true;
                // Snap sidebar width spring so returning from Settings never replays stale motion.
                self.anim.reset_matching(|k| k == "sidebar-width", false);
            }
            self.active_page = page;
            if page == ActivePage::Peq {
                self.audio_meter.set_rta_enabled(self.rta_enabled);
                self.sync_audio_meter_for_active(cx);
            }
            cx.notify();
        }
    }

    pub(crate) fn clear_meter_views(&self, cx: &mut Context<Self>) {
        self.peq_meter_view.update(cx, |v, cx| v.clear(cx));
        self.peq_rta_view.update(cx, |v, cx| v.clear(cx));
    }

    pub fn sync_audio_meter_for_active(&mut self, cx: &mut Context<Self>) {
        if self.active_page != ActivePage::Peq || !self.window_visible {
            self.audio_meter.stop();
            self.clear_meter_views(cx);
            return;
        }
        let Some(ep_id) = self.selected_endpoint_id.clone() else {
            self.audio_meter.stop();
            self.clear_meter_views(cx);
            return;
        };
        self.audio_meter.start(ep_id, self.rta_enabled);
        if self.meter_poll_active {
            return;
        }
        self.meter_poll_active = true;
        cx.spawn(async move |this, cx| {
            let mut gr_tick: u8 = 0;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                let poll_info = this
                    .update(cx, |this, cx| {
                        if this.active_page != ActivePage::Peq
                            || !this.window_visible
                            || this.selected_endpoint_id.is_none()
                        {
                            this.audio_meter.stop();
                            this.clear_meter_views(cx);
                            this.meter_poll_active = false;
                            return None;
                        }
                        // Notify ONLY the leaf meter and RTA entities — never `AudioFlowApp` —
                        // so 30 FPS music playback does zero root-app re-renders.
                        let snapshot = this.audio_meter.snapshot();
                        this.peq_meter_view
                            .update(cx, |v, cx| v.update_snapshot(&snapshot, cx));
                        if this.rta_enabled {
                            this.peq_rta_view
                                .update(cx, |v, cx| v.update_spectrum(snapshot.spectrum, cx));
                        }
                        let gr_ep = this.active_device().and_then(|d| {
                            let limiter_on = this
                                .draft_hw
                                .as_ref()
                                .is_some_and(|h| h.peq_enabled && h.soft_dsp_extras.limiter_enabled);
                            if d.uses_soft_eq_peq() && limiter_on {
                                Some(d.endpoint_id.clone())
                            } else {
                                None
                            }
                        });
                        if gr_ep.is_none() {
                            this.peq_meter_view
                                .update(cx, |v, cx| v.update_limiter_gr_mdb(0, cx));
                        }
                        Some(gr_ep)
                    })
                    .unwrap_or(None);
                let Some(gr_ep) = poll_info else {
                    break;
                };
                gr_tick = gr_tick.wrapping_add(1);
                if gr_tick.is_multiple_of(8) {
                    if let Some(ep_id) = gr_ep {
                        let gr_mdb = cx
                            .background_executor()
                            .spawn(async move {
                                audioflow_core::native_apo::read_endpoint_limiter_gr_mdb(&ep_id)
                            })
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            if this.active_page == ActivePage::Peq {
                                this.peq_meter_view
                                    .update(cx, |v, cx| v.update_limiter_gr_mdb(gr_mdb, cx));
                            }
                        });
                    }
                }
            }
        })
        .detach();
    }

    pub fn active_peq_bands<'a>(&self, hw: &'a HardwareState) -> &'a [PeqBand] {
        if hw.dual_channel_peq
            && self.peq_channel_edit == PeqChannelEdit::Right
            && !hw.bands_right.is_empty()
        {
            &hw.bands_right
        } else {
            &hw.bands
        }
    }

    pub fn active_peq_bands_cloned(&self) -> Option<Vec<PeqBand>> {
        self.draft_hw
            .as_ref()
            .map(|hw| self.active_peq_bands(hw).to_vec())
    }

    pub fn refresh_diagnostics(&mut self, cx: &mut Context<Self>) {
        self.diagnostics_refresh_seq = self.diagnostics_refresh_seq.wrapping_add(1);
        let refresh_seq = self.diagnostics_refresh_seq;
        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let cache = cx
                .background_executor()
                .spawn(async move { diagnostics::build_diagnostics(&state) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.diagnostics_refresh_seq == refresh_seq {
                    this.diagnostics_cache = Some(cache);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn matching_profiles_for_active(&self) -> Vec<SceneProfile> {
        let dk = self.active_device().map(|d| d.device_key.as_str());
        self.profiles
            .iter()
            .filter(|p| device_matches_profile(p, dk))
            .cloned()
            .collect()
    }
}

impl Render for AudioFlowApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.anim.begin_frame();
        let reduce_motion = cx.reduce_motion();
        self.anim.set_reduce_motion(reduce_motion);

        // Poll active theme ripple BEFORE resolving `self.palette()` so that when a
        // retracting circle finishes closing back to radius 0, the pending theme commits
        // in the exact same frame with zero 1-frame flash.
        let mut active_theme_ripple = self.anim.active_theme_ripple();
        if let Some((ref ripple, _)) = active_theme_ripple {
            let vp = window.viewport_size();
            let vp_w = f32::from(vp.width).max(1.0);
            let vp_h = f32::from(vp.height).max(1.0);
            if (vp_w - ripple.captured_viewport.0).abs() > 2.0
                || (vp_h - ripple.captured_viewport.1).abs() > 2.0
            {
                self.anim.cancel_theme_ripple();
                active_theme_ripple = None;
            }
        }
        for retired_img in self.anim.take_retired_theme_images() {
            let _ = window.drop_image(retired_img);
        }
        if active_theme_ripple.is_none() {
            if let Some(pending) = self.pending_theme_after_ripple.take() {
                self.update_settings_with(|s| s.theme = pending, window, cx);
            }
        }

        if self.reveal_window_pending {
            self.reveal_window_pending = false;
            if let Some(hwnd) = dwm::window_hwnd_raw(window) {
                dwm::show_and_focus_window(hwnd);
            }
            cx.activate(true);
            window.activate_window();
        }

        let modal_open = !matches!(self.active_modal, ActiveModal::None) && !self.modal_closing;
        let modal_presence = Presence::new(
            ElementId::from(("modal-presence", self.modal_gen as usize)),
            modal_open,
        )
        .transition(Transition::new(Duration::from_millis(if reduce_motion {
            0
        } else if modal_open {
            200
        } else {
            180
        })))
        .sample(window, cx);
        self.modal_progress = modal_presence.progress;
        if !modal_presence.should_render() && self.modal_closing {
            self.active_modal = ActiveModal::None;
            self.modal_closing = false;
        }
        // Modal focus scope: auto-focus the primary text input when present,
        // otherwise focus the dialog frame, and restore window focus after close.
        if modal_open && self.modal_focus_pending {
            self.modal_focus_pending = false;
            match &self.active_modal {
                ActiveModal::Profile { .. } => {
                    self.profile_name_input
                        .update(cx, |input, cx| input.focus(window, cx));
                }
                ActiveModal::EditDeviceAlias { .. } => {
                    self.device_alias_input
                        .update(cx, |input, cx| input.focus(window, cx));
                }
                ActiveModal::HeadphonePreset { .. } => {
                    self.hp_name_input
                        .update(cx, |input, cx| input.focus(window, cx));
                }
                ActiveModal::AutoEq(AutoEqModalMode::Import)
                    if self.autoeq_tab == AutoEqImportTab::Online =>
                {
                    self.autoeq_search_input
                        .update(cx, |input, cx| input.focus(window, cx));
                }
                ActiveModal::ShareCard => {
                    self.share_subtitle_input
                        .update(cx, |input, cx| input.focus(window, cx));
                }
                _ => {
                    self.modal_focus.focus(window, cx);
                }
            }
        }
        if matches!(self.active_modal, ActiveModal::None) && self.modal_restore_focus_pending {
            self.modal_restore_focus_pending = false;
            self.root_focus.focus(window, cx);
        }
        if self.root_focus_pending {
            self.root_focus_pending = false;
            if matches!(self.active_modal, ActiveModal::None) && self.editing_band_cell.is_none() {
                self.root_focus.focus(window, cx);
            }
        }

        let current_popover = self.open_popover_slot();
        if let Some(slot) = current_popover {
            if self.rendered_popover != Some(slot) {
                self.rendered_popover = Some(slot);
                self.popover_gen = self.popover_gen.wrapping_add(1);
            }
            if slot == PopoverSlot::DeviceContext {
                self.rendered_device_context_menu = self.device_context_menu.clone();
            }
            if matches!(slot, PopoverSlot::BandNodeContext(_)) {
                self.rendered_band_node_context_menu = self.band_node_context_menu;
            }
        }
        let popover_presence = Presence::new(
            ElementId::from(("popover-presence", self.popover_gen as usize)),
            current_popover.is_some(),
        )
        .transition(Transition::new(Duration::from_millis(if reduce_motion {
            0
        } else if current_popover.is_some() {
            180
        } else {
            150
        })))
        .sample(window, cx);
        self.popover_progress = popover_presence.progress;
        if !popover_presence.should_render() && current_popover.is_none() {
            self.rendered_popover = None;
            self.rendered_device_context_menu = None;
            self.rendered_band_node_context_menu = None;
        }

        let toast_visible = self.toast.as_ref().is_some_and(|t| !t.dismissing);
        let toast_key = self.toast.as_ref().map(|t| t.seq).unwrap_or(0) as usize;
        let toast_presence = Presence::new(
            ElementId::from(("toast-presence", toast_key)),
            toast_visible,
        )
        .transition(Transition::new(Duration::from_millis(if reduce_motion {
            0
        } else if toast_visible {
            220
        } else {
            180
        })))
        .sample(window, cx);
        if !toast_presence.should_render() && !toast_visible {
            self.toast = None;
        }

        let pal = self.palette();
        let body = match self.active_page {
            ActivePage::Settings => settings_page::render(self, &pal, window, cx),
            ActivePage::Peq => peq_editor::render(self, &pal, window, cx),
            ActivePage::Device => {
                if self.settings.dashboard_layout == "bento" {
                    dashboard_bento::render(self, &pal, window, cx)
                } else {
                    dashboard_immersive::render(self, &pal, window, cx)
                }
            }
        };

        let mut root = div()
            .relative()
            .track_focus(&self.root_focus)
            .flex()
            .flex_col()
            .size_full()
            .bg(if pal.translucent {
                transparent_black()
            } else {
                pal.bg_chrome
            })
            .text_color(pal.text_primary)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                this.handle_key_down(ev, window, cx);
            }))
            .child(title_bar::render(self, &pal, window, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_hidden()
                    .when(self.active_page == ActivePage::Device, |el| {
                        el.child(sidebar::render(self, &pal, window, cx))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .h_full()
                            .when(self.active_page == ActivePage::Device, |el| {
                                el.bg(pal.workspace_bg)
                            })
                            .overflow_hidden()
                            .child(div().size_full().child(body)),
                    ),
            );

        if self.any_popover_open() {
            root = root.child(
                deferred(
                    div()
                        .id("popover-dismiss-backdrop")
                        .absolute()
                        .inset_0()
                        .block_mouse_except_scroll()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.close_all_popovers(cx);
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, _, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.close_all_popovers(cx);
                            }),
                        )
                        .on_mouse_up(MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_scroll(cx.listener(|this, _, _, cx| {
                            this.close_all_popovers(cx);
                        })),
                )
                .with_priority(1),
            );
        }

        if let Some(menu) = crate::views::device_context_menu::render(self, &pal, cx) {
            root = root.child(menu);
        }

        if let Some(menu) = peq_editor::render_band_node_context_menu(self, &pal, cx) {
            root = root.child(menu);
        }

        if let Some(modal_el) = modals::render_active_modal(self, &pal, window, cx) {
            root = root.child(modal_el);
        }

        if let Some(toast) = &self.toast {
            let tp = toast_presence.progress.clamp(0.0, 1.0);
            if toast_presence.should_render() && tp > 0.005 {
                let modal_visible = !matches!(self.active_modal, ActiveModal::None);
                let offset_y = (1.0 - tp) * 14.0;
                let (glaze, border, fg, icon) = if toast.is_error {
                    let glaze: Hsla = if pal.dark {
                        rgba(0x2d1519d6).into()
                    } else {
                        rgba(0xfff1f2e6).into()
                    };
                    (
                        glaze,
                        pal.danger,
                        pal.danger,
                        gpui_kit::assets::IconName::CircleAlert,
                    )
                } else {
                    (
                        pal.popover_bg,
                        pal.border_strong,
                        pal.text_primary,
                        gpui_kit::assets::IconName::CircleCheck,
                    )
                };
                let icon_color = if toast.is_error { pal.danger } else { pal.ok };
                let toast_box = crate::views::widgets::frosted_surface_box(
                    &pal,
                    crate::theme::RADIUS_POPOVER,
                    glaze,
                    border,
                )
                .id("app-toast-banner")
                .cursor_pointer()
                .occlude()
                .absolute()
                .right(px(22.0))
                .max_w(px(420.0))
                .when(modal_visible, |el| {
                    el.top(px(crate::theme::CONTROL_HEIGHT + 12.0 - offset_y))
                })
                .when(!modal_visible, |el| el.bottom(px(18.0 - offset_y)))
                .when(tp < 0.999, |el| el.opacity(tp))
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.dismiss_toast(cx);
                }))
                .child(
                    div()
                        .relative()
                        .px(px(14.0))
                        .py(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(crate::views::widgets::lucide_icon(icon, 16.0, icon_color))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_color(fg)
                                .text_size(px(crate::theme::FONT_SUB))
                                .line_height(px(crate::theme::LINE_BODY))
                                .font_weight(FontWeight::MEDIUM)
                                .child(toast.text.clone()),
                        )
                        .child(crate::views::widgets::lucide_icon(
                            gpui_kit::assets::IconName::X,
                            13.0,
                            pal.text_muted,
                        )),
                );
                root = root.child(deferred(toast_box).with_priority(20));
            }
        }

        if let Some((ripple, p)) = active_theme_ripple {
            let has_snapshot = ripple.old_frame.is_some();
            let top_inset = if has_snapshot || !pal.translucent {
                0.0
            } else {
                crate::theme::CONTROL_HEIGHT
            };
            let ripple_overlay = canvas(
                |bounds, _, _| bounds,
                move |bounds, _, window, _| {
                    let w = f32::from(bounds.size.width).max(1.0);
                    let h = f32::from(bounds.size.height).max(1.0);
                    let ox = ripple.origin_x - f32::from(bounds.origin.x);
                    let oy = ripple.origin_y - f32::from(bounds.origin.y);
                    let max_r = ox.max(w - ox).hypot(oy.max(h - oy)) + 16.0;
                    let r = (p * max_r).max(0.5);
                    let center = point(
                        px(f32::from(bounds.origin.x) + ox),
                        px(f32::from(bounds.origin.y) + oy),
                    );

                    if let Some(old_frame) = ripple.old_frame.as_ref() {
                        // True view-transition circular reveal: renders the captured previous
                        // frame outside radius `r` and discards pixels inside `r` on the GPU
                        // with a 2px anti-aliased edge, smoothly unveiling the live new theme.
                        let _ = window.paint_image_with_circle_hole(
                            bounds,
                            center,
                            px(r),
                            px(2.0),
                            old_frame.clone(),
                            0,
                        );
                    } else {
                        // Graceful fallback if window capture is unavailable: soft translucent
                        // veil that never blanks out the UI.
                        let fade = (1.0 - p).clamp(0.0, 1.0);
                        let bw = max_r;
                        let outer_r = r + bw;
                        let mask_bounds = Bounds::new(
                            point(center.x - px(outer_r), center.y - px(outer_r)),
                            size(px(outer_r * 2.0), px(outer_r * 2.0)),
                        );
                        window.paint_quad(quad(
                            mask_bounds,
                            px(outer_r),
                            transparent_black(),
                            px(bw),
                            ripple.old_bg.opacity(fade * 0.45),
                            BorderStyle::Solid,
                        ));
                    }

                    // Subtle luminous frontier ring riding the expanding/retracting boundary.
                    let ring_in = (p / 0.06).clamp(0.0, 1.0);
                    let ring_out = (1.0 - p).clamp(0.0, 1.0).powf(1.35);
                    let ring_alpha = ring_in * ring_out * 0.28;
                    if ring_alpha > 0.005 {
                        let edge_bounds = Bounds::new(
                            point(center.x - px(r), center.y - px(r)),
                            size(px(r * 2.0), px(r * 2.0)),
                        );
                        window.paint_quad(quad(
                            edge_bounds,
                            px(r),
                            transparent_black(),
                            px(1.5),
                            ripple.accent.opacity(ring_alpha),
                            BorderStyle::Solid,
                        ));
                    }
                },
            )
            .size_full();
            root = root.child(
                deferred(
                    div()
                        .absolute()
                        .top(px(top_inset))
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .overflow_hidden()
                        .child(ripple_overlay),
                )
                .with_priority(30),
            );
        }

        let reduce_motion = cx.reduce_motion();
        let (backdrop_opacity, content_opacity, logo_opacity) = if self.splash_done {
            (0.0, 1.0, 0.0)
        } else {
            self.splash_transition_layers(reduce_motion)
        };
        let mut frame = div().relative().size_full();
        if !self.splash_done && backdrop_opacity > 0.001 {
            frame = frame.child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(pal.bg_canvas)
                    .opacity(backdrop_opacity),
            );
        }
        frame = frame.child(root.opacity(content_opacity));

        if !self.splash_done {
            let (icon_opacity, icon_scale) = self.splash_logo_state(reduce_motion);
            let icon_size = 108.0 * icon_scale;
            let icon_radius = 26.0 * icon_scale;
            let icon = backdrop_blur::app_icon_image(cx).map(|icon_img| {
                div()
                    .w(px(icon_size))
                    .h(px(icon_size))
                    .rounded(px(icon_radius))
                    .overflow_hidden()
                    .shadow_lg()
                    .child(
                        canvas(
                            |bounds, _, _| bounds,
                            move |bounds, _, window, _| {
                                let _ = window.paint_image(
                                    bounds,
                                    bounds,
                                    Corners::all(px(icon_radius)),
                                    icon_img.clone(),
                                    0,
                                    false,
                                );
                            },
                        )
                        .size_full(),
                    )
                    .opacity(icon_opacity)
            });
            let splash = div()
                .id("startup-splash")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .when(logo_opacity < 0.999, |el| el.opacity(logo_opacity))
                .when_some(icon, |el, icon| el.child(icon));
            frame = frame.child(deferred(splash).with_priority(100));
        }

        if self.anim.has_active() {
            window.request_animation_frame_clean();
        }

        frame
    }
}

const SPLASH_LOGO_ANIMATION_MS: u64 = 720;
const SPLASH_MAX_WAIT_MS: u64 = 4_000;
const SPLASH_LOGO_FADE_MS: u64 = 140;
const SPLASH_BACKDROP_FADE_MS: u64 = 220;
const SPLASH_CONTENT_FADE_MS: u64 = 220;
const SPLASH_TRANSITION_MS: u64 = SPLASH_BACKDROP_FADE_MS + SPLASH_CONTENT_FADE_MS;

fn splash_transition_layers_at(elapsed: Duration) -> (f32, f32, f32) {
    let backdrop_progress =
        (elapsed.as_secs_f32() / (SPLASH_BACKDROP_FADE_MS as f32 / 1000.0)).clamp(0.0, 1.0);
    let content_elapsed = elapsed.saturating_sub(Duration::from_millis(SPLASH_BACKDROP_FADE_MS));
    let content_progress =
        (content_elapsed.as_secs_f32() / (SPLASH_CONTENT_FADE_MS as f32 / 1000.0)).clamp(0.0, 1.0);
    let content_opacity = css_ease(content_progress);
    let logo_progress =
        (elapsed.as_secs_f32() / (SPLASH_LOGO_FADE_MS as f32 / 1000.0)).clamp(0.0, 1.0);
    (
        css_ease(backdrop_progress),
        content_opacity,
        1.0 - css_ease(logo_progress),
    )
}

fn splash_logo_animation(elapsed: Duration, reduce_motion: bool) -> (f32, f32) {
    if reduce_motion {
        return (1.0, 1.0);
    }

    const KEYFRAMES: [(f32, f32, f32); 4] = [
        (0.0, 0.0, 0.90),
        (0.50, 1.0, 1.012),
        (0.76, 1.0, 0.997),
        (1.0, 1.0, 1.0),
    ];

    let progress =
        (elapsed.as_secs_f32() / (SPLASH_LOGO_ANIMATION_MS as f32 / 1000.0)).clamp(0.0, 1.0);
    for frames in KEYFRAMES.windows(2) {
        let (from, to) = (frames[0], frames[1]);
        if progress <= to.0 {
            let local = ((progress - from.0) / (to.0 - from.0)).clamp(0.0, 1.0);
            let eased = ease_out(local);
            return (
                from.1 + (to.1 - from.1) * eased,
                from.2 + (to.2 - from.2) * eased,
            );
        }
    }
    (1.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::{
        peq_sync_matches, revert_hw_patch_fields, splash_logo_animation,
        splash_transition_layers_at, sync_hw_non_peq_fields, SettingsSection,
        SPLASH_BACKDROP_FADE_MS, SPLASH_CONTENT_FADE_MS, SPLASH_LOGO_ANIMATION_MS,
        SPLASH_LOGO_FADE_MS, SPLASH_TRANSITION_MS,
    };
    use audioflow_core::model::{
        DacFilter, FilterType, GainMode, HardwareControlsPatch, HardwareState, PeqBand,
    };
    use std::time::Duration;

    fn hardware_state() -> HardwareState {
        serde_json::from_value(serde_json::json!({
            "firmwareVersion": null,
            "peqSlot": 0,
            "peqEnabled": true,
            "globalGainDb": -2.0,
            "bands": []
        }))
        .unwrap()
    }

    #[test]
    fn failed_hardware_patch_restores_only_requested_fields() {
        let mut draft = hardware_state();
        draft.gain_mode = Some(GainMode::High);
        draft.dac_filter = Some(DacFilter::SlowLL);
        draft.global_gain_db = -4.0;
        draft.extra_values.insert("slot".into(), 9);

        let mut actual = hardware_state();
        actual.gain_mode = Some(GainMode::Medium);
        actual.dac_filter = Some(DacFilter::FastLL);
        actual.global_gain_db = -7.0;

        let patch = HardwareControlsPatch {
            gain_mode: Some(GainMode::High),
            dac_filter: Some(DacFilter::SlowLL),
            extra_values: [("slot".to_string(), 9)].into_iter().collect(),
            ..Default::default()
        };
        revert_hw_patch_fields(&mut draft, &patch, &actual);

        assert_eq!(draft.gain_mode, Some(GainMode::Medium));
        assert_eq!(draft.dac_filter, Some(DacFilter::FastLL));
        assert!(!draft.extra_values.contains_key("slot"));
        assert_eq!(draft.global_gain_db, -4.0);
        assert!(draft.peq_enabled);
    }

    #[test]
    fn successful_control_write_preserves_an_unsaved_peq_draft() {
        let mut draft = hardware_state();
        draft.dac_filter = Some(DacFilter::SlowPC);
        draft.global_gain_db = -5.5;
        draft.peq_enabled = false;
        let mut actual = hardware_state();
        actual.gain_mode = Some(GainMode::High);
        actual.dac_filter = Some(DacFilter::FastPC);
        actual.global_gain_db = 0.0;
        actual.peq_enabled = true;

        sync_hw_non_peq_fields(&mut draft, &actual);
        assert_eq!(draft.dac_filter, Some(DacFilter::FastPC));
        assert_eq!(draft.gain_mode, Some(GainMode::High));
        assert_eq!(draft.global_gain_db, -5.5);
        assert!(!draft.peq_enabled);
    }

    #[test]
    fn peq_sync_detects_right_channel_and_dual_mode_changes() {
        let base = hardware_state();
        let mut actual = base.clone();
        actual.dual_channel_peq = true;
        actual.bands_right.push(PeqBand {
            index: 0,
            enabled: true,
            filter_type: FilterType::PK,
            freq: 1_000.0,
            gain: 2.0,
            q: 1.0,
        });
        assert!(!peq_sync_matches(&base, &actual));

        let mut same = actual.clone();
        assert!(peq_sync_matches(&actual, &same));
        same.bands_right[0].gain = 3.0;
        assert!(!peq_sync_matches(&actual, &same));
    }

    #[test]
    fn settings_search_matches_sections_by_terms() {
        assert!(SettingsSection::Audio.matches_query("safe volume", "en-US"));
        assert!(SettingsSection::Appearance.matches_query("bento theme", "en-US"));
        assert!(SettingsSection::Backup.matches_query("restore", "en-US"));
        assert!(SettingsSection::Audio.matches_query("音量", "zh-CN"));
        assert!(SettingsSection::Audio.matches_query("device alias", "en-US"));
        assert!(!SettingsSection::Appearance.matches_query("device alias", "en-US"));
        assert!(SettingsSection::Controls.matches_query("global hotkey", "en-US"));
        assert!(!SettingsSection::Tray.matches_query("global hotkey", "en-US"));
        assert!(!SettingsSection::Tray.matches_query("diagnostics", "en-US"));
        assert!(SettingsSection::Updates.matches_query("", "en-US"));
    }

    #[test]
    fn splash_logo_uses_zcode_pop_keyframes() {
        for (progress, expected_opacity, expected_scale) in [
            (0.0, 0.0, 0.90),
            (0.50, 1.0, 1.012),
            (0.76, 1.0, 0.997),
            (1.0, 1.0, 1.0),
        ] {
            let elapsed =
                Duration::from_millis((SPLASH_LOGO_ANIMATION_MS as f32 * progress) as u64);
            let (opacity, scale) = splash_logo_animation(elapsed, false);
            assert!((opacity - expected_opacity).abs() < 0.001);
            assert!((scale - expected_scale).abs() < 0.001);
        }

        let after = Duration::from_millis(SPLASH_LOGO_ANIMATION_MS);
        assert_eq!(splash_logo_animation(after, false), (1.0, 1.0));
        assert_eq!(splash_logo_animation(Duration::ZERO, true), (1.0, 1.0));
    }

    #[test]
    fn splash_transition_reveals_dark_backdrop_before_main_content() {
        assert_eq!(splash_transition_layers_at(Duration::ZERO), (0.0, 0.0, 1.0));
        let dark_ready =
            splash_transition_layers_at(Duration::from_millis(SPLASH_BACKDROP_FADE_MS));
        assert_eq!(dark_ready, (1.0, 0.0, 0.0));

        let logo_gone = splash_transition_layers_at(Duration::from_millis(SPLASH_LOGO_FADE_MS));
        assert_eq!(logo_gone.1, 0.0);
        assert_eq!(logo_gone.2, 0.0);

        let content_midpoint = splash_transition_layers_at(Duration::from_millis(
            SPLASH_BACKDROP_FADE_MS + SPLASH_CONTENT_FADE_MS / 2,
        ));
        assert_eq!(content_midpoint.0, 1.0);
        assert!(content_midpoint.1 > 0.75 && content_midpoint.1 < 0.85);
        assert_eq!(content_midpoint.2, 0.0);

        assert_eq!(
            splash_transition_layers_at(Duration::from_millis(SPLASH_TRANSITION_MS)),
            (1.0, 1.0, 0.0)
        );
        assert_eq!(
            splash_transition_layers_at(Duration::from_millis(SPLASH_TRANSITION_MS + 100)),
            (1.0, 1.0, 0.0)
        );
    }
}
