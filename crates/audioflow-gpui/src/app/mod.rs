mod events;
mod hw_actions;
mod peq_actions;
mod profile_actions;
mod shortcuts;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use audioflow_core::audio_meter::{AudioMeterEngine, MeterSnapshot};
use audioflow_core::autoeq_online::{self, AutoEqIndexEntry, AutoEqSyncResult};
use audioflow_core::biquad::{
    clamp_global_gain_db, compute_combined_curve, compute_perceptual_loudness_db,
    recommended_preamp_db,
};
use audioflow_core::device_images;
use audioflow_core::diagnostics;
use audioflow_core::eq_fit::{self, CurveOverlayData, EqFitRequest, EqFitResult};
use audioflow_core::events::CoreEvent;
use audioflow_core::model::{
    effective_system_volume, AppDiagnostics, AppSettings, AppUpdateProgress, AudioFormat,
    FilterType, HardwareControlsPatch, HardwareSnapshot, HardwareState, HotkeyBinding, PeqBand,
    SavedTargetCurve, SavedThemeImage, SceneProfile, SoftEqEngineStatus, SoftEqInstallProgress,
    UnifiedDevice, UpdateCheckResult,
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
    toast_window,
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
                "secBackup",
                "backup export import restore data folder reset settings json 备份 导出 导入 恢复 数据 文件夹 重置",
            ),
            Self::Updates => (
                "secUpdates",
                "updates update check channel prerelease stable install version 更新 检查 安装 版本",
            ),
            Self::Diagnostics => (
                "secDiagnostics",
                "diagnostics logs report devices drivers copy debug 诊断 日志 报告 设备 驱动 复制",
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
    Profile { editing_id: Option<String> },
    ShareCard,
    ConfirmDeleteProfile { id: String, name: String },
    ConfirmDeleteThemeImage { id: String, name: String },
    ConfirmResetSettings,
    ConfirmSwitchDevice { endpoint_id: String },
    ConfirmApplyProfileWithUnsavedPeq { profile_id: String, device_key: Option<String> },
    ConfirmWriteOnlyCommit,
    ConfirmFactoryReset { endpoint_id: String, device_name: String },
    ConfirmImportBackup { path: PathBuf },
    ConfirmQuitUnsavedPeq,
    EditDeviceAlias { device_key: String, original_name: String },
    UpdateProgress,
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
    Target,
    EqPreset,
    BandType(usize),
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

pub struct AudioFlowApp {
    pub state: Arc<AppState>,
    allow_quit: Arc<AtomicBool>,
    pub devices: Vec<UnifiedDevice>,
    pub selected_endpoint_id: Option<String>,
    pub settings: AppSettings,
    pub profiles: Vec<SceneProfile>,
    pub soft_eq_status: SoftEqEngineStatus,
    pub soft_eq_progress: Option<SoftEqInstallProgress>,
    pub latest_update: Option<UpdateCheckResult>,
    pub update_progress: Option<AppUpdateProgress>,
    pub diagnostics_cache: Option<AppDiagnostics>,

    pub active_page: ActivePage,
    pub settings_section: SettingsSection,
    pub active_modal: ActiveModal,
    pub modal_closing: bool,
    pub modal_progress: f32,
    pub format_menu_open: bool,
    pub profiles_menu_open: bool,
    pub target_menu_open: bool,
    pub eq_preset_menu_open: bool,
    pub band_type_menu_idx: Option<usize>,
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
    pub overlay_blur_snapshot: Option<Arc<RenderImage>>,
    overlay_blur_attempted: bool,
    pub busy: bool,
    pub data_operation_busy: bool,
    profile_applying: bool,
    pending_profile_apply: Option<(String, Option<String>)>,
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
    volume_dragging: bool,
    volume_drag_seq: u64,
    volume_drag_last_change: Option<Instant>,
    volume_drag_timer_active: bool,
    deferred_external_volume: Option<(String, f32, bool)>,
    pub toast: Option<ToastBanner>,
    toast_seq: u64,
    toast_window: Option<AnyWindowHandle>,
    main_window: Option<AnyWindowHandle>,
    pub anim: AnimState,

    // PEQ working state
    pub committed_hw: Option<HardwareState>,
    pub draft_hw: Option<HardwareState>,
    pub selected_band_idx: usize,
    pub dragging_band_idx: Option<usize>,
    pub editing_band_cell: Option<(usize, BandCellField)>,
    pub band_cell_input: Entity<InputState>,
    pub auto_preamp: bool,
    pub undo_stack: Vec<PeqSlotSnapshot>,
    pub redo_stack: Vec<PeqSlotSnapshot>,
    pub ab_slot: AbSlot,
    pub ab_other: Option<PeqSlotSnapshot>,
    pub loudness_match: bool,
    pub target_preset_id: String,
    pub peq_view_mode: PeqViewMode,
    pub overlay: Option<CurveOverlayData>,
    pub active_profile_id: Option<String>,
    pub peq_channel_edit: PeqChannelEdit,
    pub solo_band_idx: Option<usize>,
    pub rta_enabled: bool,
    pub audio_meter: AudioMeterEngine,
    pub meter_snapshot: MeterSnapshot,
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
    pub autoeq_search_input: Entity<InputState>,
    pub autoeq_paste_input: Entity<TextareaState>,
    pub autoeq_results: Vec<AutoEqIndexEntry>,
    pub autoeq_sync_info: Option<AutoEqSyncResult>,
    pub autoeq_syncing: bool,
    pub autoeq_applying_path: Option<String>,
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

        let lang = settings.language.clone();
        let autoeq_search_input = cx
            .new(|cx| InputState::new(window, cx).placeholder(t(&lang, "autoEqSearchPlaceholder")));
        let autoeq_paste_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Preamp: -4.0 dB\nFilter 1: ON PK Fc 105 Hz Gain 3.5 dB Q 0.71")
        });
        let fit_measured_input = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder("frequency,raw\n20,0.0\n1000,0.0\n20000,-3.0")
        });
        let fit_target_input = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder("frequency,target\n20,4.0\n1000,0.0\n20000,-2.0")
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
                if matches!(event, InputEvent::PressEnter { .. }) {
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
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.add_profile_process_from_input(window, cx);
                }
            },
        );
        let settings_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t(&lang, "settingsSearchPlaceholder"))
        });
        let device_alias_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t(&lang, "deviceAliasPlaceholder"))
        });
        let device_alias_sub = cx.subscribe_in(
            &device_alias_input,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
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
        let band_cell_sub = cx.subscribe(
            &band_cell_input,
            |this: &mut Self, _, event: &InputEvent, cx| match event {
                InputEvent::PressEnter { .. } | InputEvent::Blur => {
                    this.commit_band_cell_edit(cx);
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
                Self::sync_gpui_theme(&this.settings.theme, &this.settings.accent_color, window, cx);
                let material = if this.splash_done {
                    this.settings.chrome_material.as_str()
                } else {
                    "acrylic"
                };
                this.backdrop_active = dwm::apply_window_material(
                    window,
                    &this.settings.theme,
                    material,
                    cx,
                );
                this.share_card_dark = Self::is_dark_mode(&this.settings.theme);
                cx.notify();
            }
        });
        let focus_sync_sub = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.sync_from_external_tools(cx);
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
                this.meter_snapshot = MeterSnapshot::default();
            }
        });

        let mut app = Self {
            state: Arc::clone(&state),
            allow_quit,
            devices,
            selected_endpoint_id,
            settings,
            profiles,
            soft_eq_status,
            soft_eq_progress: None,
            latest_update,
            update_progress: None,
            diagnostics_cache: None,
            active_page: ActivePage::Device,
            settings_section: SettingsSection::Appearance,
            active_modal: ActiveModal::None,
            modal_closing: false,
            modal_progress: 0.0,
            format_menu_open: false,
            profiles_menu_open: false,
            target_menu_open: false,
            eq_preset_menu_open: false,
            band_type_menu_idx: None,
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
            overlay_blur_snapshot: None,
            overlay_blur_attempted: false,
            busy: false,
            data_operation_busy: false,
            profile_applying: false,
            pending_profile_apply: None,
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
            volume_dragging: false,
            volume_drag_seq: 0,
            volume_drag_last_change: None,
            volume_drag_timer_active: false,
            deferred_external_volume: None,
            toast: None,
            toast_seq: 0,
            toast_window: None,
            main_window: None,
            anim: AnimState::new(),
            committed_hw: initial_hw.clone(),
            draft_hw: initial_hw.clone(),
            selected_band_idx: 0,
            dragging_band_idx: None,
            editing_band_cell: None,
            band_cell_input,
            auto_preamp,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            ab_slot: AbSlot::A,
            ab_other: None,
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
            meter_snapshot: MeterSnapshot::default(),
            meter_poll_active: false,
            custom_targets: storage::load_custom_targets(),
            test_tone: TestToneEngine::new(),
            test_tone_open: false,
            test_tone_mode: TestToneMode::Sine,
            test_tone_freq: 1000.0,
            test_tone_level_db: -24.0,
            autoeq_tab: AutoEqImportTab::Online,
            autoeq_search_input,
            autoeq_paste_input,
            autoeq_results,
            autoeq_sync_info: None,
            autoeq_syncing: false,
            autoeq_applying_path: None,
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
                || now.duration_since(started)
                    >= Duration::from_millis(SPLASH_TRANSITION_MS)
            {
                self.finish_splash(window, cx);
                return false;
            }
            return true;
        }

        if self
            .state
            .startup_scan_complete
            .load(Ordering::Acquire)
            && (reduce_motion
                || now.duration_since(self.splash_started_at)
                    >= Duration::from_millis(SPLASH_LOGO_ANIMATION_MS))
        {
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
        self.settings_query = query;
        let normalized = self.settings_query.trim().to_lowercase();
        let lang = self.settings.language.clone();
        if !normalized.is_empty() && !self.settings_section.matches_query(&normalized, &lang) {
            if let Some(section) = [
                SettingsSection::Appearance,
                SettingsSection::Tray,
                SettingsSection::Audio,
                SettingsSection::Backup,
                SettingsSection::Updates,
                SettingsSection::Diagnostics,
            ]
            .into_iter()
            .find(|section| section.matches_query(&normalized, &lang))
            {
                self.settings_section = section;
                if section == SettingsSection::Diagnostics {
                    self.refresh_diagnostics();
                }
            }
        }
        cx.notify();
    }

    pub fn active_device(&self) -> Option<&UnifiedDevice> {
        let id = self.selected_endpoint_id.as_deref()?;
        self.devices.iter().find(|d| d.endpoint_id == id)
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
        let cur_l = compute_perceptual_loudness_db(&draft.bands, draft.global_gain_db);
        let oth_l = compute_perceptual_loudness_db(&other.bands, other.global_gain_db);
        let delta = (cur_l.min(oth_l) - cur_l).min(0.0);
        ((delta * 10.0).round() / 10.0) as f32
    }

    pub fn notify(&mut self, text: impl Into<String>, is_error: bool, cx: &mut Context<Self>) {
        self.toast_seq += 1;
        let seq = self.toast_seq;
        let text = text.into();
        self.toast = Some(ToastBanner {
            text: text.clone(),
            is_error,
            seq,
            dismissing: false,
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(3800))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.toast.as_ref().is_some_and(|banner| banner.seq == seq) {
                    this.close_toast_window(cx);
                    this.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn close_toast_window(&mut self, cx: &mut Context<Self>) {
        if let Some(window) = self.toast_window.take() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    }

    #[allow(dead_code)]
    fn open_toast_window(
        &mut self,
        text: String,
        is_error: bool,
        seq: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(main_window) = self.main_window.or_else(|| cx.active_window()) else {
            return;
        };
        let Ok(Some((bounds, scale))) = main_window.update(cx, |_, window, _| {
            Some((window.bounds(), window.scale_factor()))
        }) else {
            return;
        };
        let palette = self.palette();
        let (logical_width, logical_height) = toast_window::window_size(&text);
        let width = logical_width * scale;
        let height = logical_height * scale;
        let x = f32::from(bounds.origin.x) + f32::from(bounds.size.width)
            - width
            - 22.0 * scale;
        let y = f32::from(bounds.origin.y) + f32::from(bounds.size.height)
            - height
            - 18.0 * scale;
        audioflow_core::logger::record(
            "INFO",
            "toast",
            &format!(
                "native acrylic geometry origin=({:.1},{:.1}) size={:.1}x{:.1} scale={:.2}",
                x, y, width, height, scale
            ),
        );
        let theme = if palette.dark { "dark" } else { "light" };
        let material = "none";
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(x), px(y)),
                size(px(width), px(height)),
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some("AudioFlow Toast".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            focus: false,
            show: true,
            kind: WindowKind::Normal,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            app_id: Some("com.audioflow.toast".into()),
            window_background: dwm::initial_background_for_material(material),
            ..Default::default()
        };
        let task = gpui_kit::open_window(options, cx, move |window, cx| {
            let view = cx.new(|_| toast_window::ToastWindow::new(text, is_error, palette));
            let _ = dwm::apply_window_material(window, theme, material, cx);
            view
        });
        cx.spawn(async move |this, cx| {
            match task.await {
                Ok((handle, _view)) => {
                    let _ = this.update(cx, |this, cx| {
                        if this.toast_seq == seq {
                            this.toast_window = Some(handle);
                            cx.notify();
                        } else {
                            let _ = handle.update(cx, |_, window, _| window.remove_window());
                        }
                    });
                }
                Err(error) => {
                    audioflow_core::logger::record(
                        "WARN",
                        "toast",
                        &format!("native acrylic toast window failed: {error}"),
                    );
                }
            }
        })
        .detach();
    }

    pub fn bind_main_window(&mut self, window: AnyWindowHandle) {
        self.main_window = Some(window);
    }

    pub fn open_popover_slot(&self) -> Option<PopoverSlot> {
        if self.format_menu_open {
            Some(PopoverSlot::Format)
        } else if self.profiles_menu_open {
            Some(PopoverSlot::Profiles)
        } else if self.target_menu_open {
            Some(PopoverSlot::Target)
        } else if self.eq_preset_menu_open {
            Some(PopoverSlot::EqPreset)
        } else if let Some(idx) = self.band_type_menu_idx {
            Some(PopoverSlot::BandType(idx))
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
            self.target_menu_open = false;
            self.eq_preset_menu_open = false;
            self.band_type_menu_idx = None;
            self.device_context_menu = None;
            self.settings_menu_open = None;
            cx.notify();
        }
    }

    pub fn open_modal(&mut self, modal: ActiveModal, cx: &mut Context<Self>) {
        self.format_menu_open = false;
        self.profiles_menu_open = false;
        self.target_menu_open = false;
        self.eq_preset_menu_open = false;
        self.band_type_menu_idx = None;
        self.device_context_menu = None;
        self.settings_menu_open = None;
        self.rendered_popover = None;
        self.active_modal = modal;
        self.modal_closing = false;
        cx.notify();
    }

    pub fn open_device_context_menu(
        &mut self,
        endpoint_id: String,
        x: f32,
        y: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_all_popovers(cx);
        let viewport = window.viewport_size();
        self.device_context_menu = Some(DeviceContextMenu {
            endpoint_id,
            x: (x + 6.0).clamp(8.0, (f32::from(viewport.width) - 244.0).max(8.0)),
            y: y.clamp(44.0, (f32::from(viewport.height) - 292.0).max(44.0)),
        });
        cx.notify();
    }

    pub fn close_modal(&mut self, cx: &mut Context<Self>) {
        self.recording_hotkey = None;
        if matches!(self.active_modal, ActiveModal::None) || self.modal_closing {
            return;
        }
        if matches!(self.active_modal, ActiveModal::UpdateProgress) {
            let can_dismiss = self
                .update_progress
                .as_ref()
                .is_none_or(|progress| progress.stage == "error");
            if !can_dismiss {
                return;
            }
        }
        self.modal_closing = true;
        cx.notify();
    }


    pub fn navigate_to(&mut self, page: ActivePage, cx: &mut Context<Self>) {
        self.recording_hotkey = None;
        if self.active_page != page {
            self.close_all_popovers(cx);
            if page != ActivePage::Peq {
                self.test_tone.stop();
                if self.solo_band_idx.take().is_some() {
                    self.schedule_live_ram_preview(cx);
                }
                self.audio_meter.stop();
                self.meter_snapshot = MeterSnapshot::default();
            }
            if page == ActivePage::Settings {
                self.refresh_diagnostics();
            }
            self.active_page = page;
            if page == ActivePage::Peq {
                self.audio_meter.set_rta_enabled(self.rta_enabled);
                self.sync_audio_meter_for_active(cx);
            }
            cx.notify();
        }
    }

    pub fn sync_audio_meter_for_active(&mut self, cx: &mut Context<Self>) {
        if self.active_page != ActivePage::Peq || !self.window_visible {
            self.audio_meter.stop();
            self.meter_snapshot = MeterSnapshot::default();
            return;
        }
        let Some(ep_id) = self.selected_endpoint_id.clone() else {
            self.audio_meter.stop();
            self.meter_snapshot = MeterSnapshot::default();
            return;
        };
        self.audio_meter.start(ep_id, self.rta_enabled);
        if self.meter_poll_active {
            return;
        }
        self.meter_poll_active = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(33))
                .await;
            let keep_going = this
                .update(cx, |this, cx| {
                    if this.active_page != ActivePage::Peq
                        || !this.window_visible
                        || this.selected_endpoint_id.is_none()
                    {
                        this.audio_meter.stop();
                        this.meter_snapshot = MeterSnapshot::default();
                        this.meter_poll_active = false;
                        return false;
                    }
                    this.meter_snapshot = this.audio_meter.snapshot();
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !keep_going {
                break;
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

    pub fn refresh_diagnostics(&mut self) {
        self.diagnostics_cache = Some(diagnostics::build_diagnostics(&self.state));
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
        self.anim.set_reduce_motion(cx.reduce_motion());

        let modal_open = !matches!(self.active_modal, ActiveModal::None) && !self.modal_closing;
        let modal_presence = Presence::new("modal-presence", modal_open)
            .transition(Transition::new(Duration::from_millis(if modal_open {
                200
            } else {
                180
            })))
            .sample(window, cx);
        self.modal_progress = modal_presence.progress;
        if !modal_presence.should_render() && self.modal_closing {
            // Keep `update_progress` while the modal fades out so the error
            // state stays on screen; clear it once the modal is fully closed.
            if matches!(self.active_modal, ActiveModal::UpdateProgress) {
                self.update_progress = None;
            }
            self.active_modal = ActiveModal::None;
            self.modal_closing = false;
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
        }
        let popover_presence = Presence::new(
            ElementId::from(("popover-presence", self.popover_gen as usize)),
            current_popover.is_some(),
        )
        .transition(Transition::new(Duration::from_millis(
            if current_popover.is_some() { 180 } else { 150 },
        )))
        .sample(window, cx);
        self.popover_progress = popover_presence.progress;
        if !popover_presence.should_render() && current_popover.is_none() {
            self.rendered_popover = None;
            self.rendered_device_context_menu = None;
        }

        let toast_visible = self.toast.as_ref().is_some_and(|t| !t.dismissing);
        let toast_presence = Presence::new("toast-presence", toast_visible)
            .transition(Transition::new(Duration::from_millis(if toast_visible {
                240
            } else {
                200
            })))
            .sample(window, cx);

        let pal = self.palette();
        let overlay_open = self.any_popover_open()
            || self.rendered_popover.is_some()
            || !matches!(self.active_modal, ActiveModal::None);
        if overlay_open && !self.overlay_blur_attempted {
            self.overlay_blur_attempted = true;
            self.overlay_blur_snapshot =
                backdrop_blur::capture_window_client_blur(window, pal.dark, cx);
        } else if !overlay_open && (self.overlay_blur_snapshot.is_some() || self.overlay_blur_attempted) {
            self.overlay_blur_snapshot = None;
            self.overlay_blur_attempted = false;
        }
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

        if let Some(modal_el) = modals::render_active_modal(self, &pal, window, cx) {
            root = root.child(modal_el);
        }

        if self.toast_window.is_none() {
            if let Some(toast) = &self.toast {
                let tp = toast_presence.progress.clamp(0.0, 1.0);
                if toast_presence.should_render() && tp > 0.005 {
                let offset_y = (1.0 - tp) * 14.0;
                let (fallback_bg, border, fg) = if toast.is_error {
                    let err_fallback: Hsla = if pal.dark {
                        rgb(0x2d1519).into()
                    } else {
                        rgb(0xfff1f2).into()
                    };
                    (err_fallback, pal.danger, pal.danger)
                } else {
                    let solid_fallback: Hsla = if pal.dark {
                        rgb(0x1d212b).into()
                    } else {
                        rgb(0xffffff).into()
                    };
                    (solid_fallback, pal.border_strong, pal.text_primary)
                };
                let toast_el = div()
                    .absolute()
                    .bottom(px(18.0 - offset_y))
                    .right(px(22.0))
                    .max_w(px(440.0))
                    .rounded(px(crate::theme::RADIUS_POPOVER))
                    .overflow_hidden()
                    .bg(fallback_bg)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .when(tp < 0.999, |el| el.opacity(tp))
                    .child(
                        div()
                            .relative()
                            .px(px(16.0))
                            .py(px(12.0))
                            .text_color(fg)
                            .text_size(px(crate::theme::FONT_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .child(toast.text.clone()),
                    );
                    root = root.child(deferred(toast_el).with_priority(20));
                }
            }
        }

        if let Some((ripple, p)) = self.anim.active_theme_ripple() {
            let fade = (1.0 - p).clamp(0.0, 1.0);
            let ripple_overlay = canvas(
                |bounds, _, _| bounds,
                move |bounds, _, window, _| {
                    let w = f32::from(bounds.size.width).max(1.0);
                    let h = f32::from(bounds.size.height).max(1.0);
                    let ox = ripple.origin_x;
                    let oy = ripple.origin_y;
                    let max_r = ox.max(w - ox).hypot(oy.max(h - oy)) + 8.0;
                    let r = (p * max_r).max(0.5);
                    let bw = max_r;
                    let outer_r = r + bw;

                    // Inverted circular reveal mask: transparent inside radius `r` reveals the
                    // live new theme while the outer ring covers the un-revealed region in the
                    // previous theme's background color, expanding smoothly from click origin.
                    let mask_bounds = Bounds::new(
                        point(px(ox - outer_r), px(oy - outer_r)),
                        size(px(outer_r * 2.0), px(outer_r * 2.0)),
                    );
                    window.paint_quad(quad(
                        mask_bounds,
                        px(outer_r),
                        transparent_black(),
                        px(bw),
                        ripple.old_bg,
                        BorderStyle::Solid,
                    ));

                    // Crisp subtle frontier edge ring along the expanding reveal circle
                    let edge_bounds = Bounds::new(
                        point(px(ox - r), px(oy - r)),
                        size(px(r * 2.0), px(r * 2.0)),
                    );
                    window.paint_quad(quad(
                        edge_bounds,
                        px(r),
                        transparent_black(),
                        px(1.5),
                        ripple.accent.opacity(fade * 0.35),
                        BorderStyle::Solid,
                    ));
                },
            )
            .size_full();
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .overflow_hidden()
                    .child(ripple_overlay),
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
            window.request_animation_frame();
        }

        frame
    }
}

const SPLASH_LOGO_ANIMATION_MS: u64 = 720;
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
        let dark_ready = splash_transition_layers_at(Duration::from_millis(
            SPLASH_BACKDROP_FADE_MS,
        ));
        assert_eq!(dark_ready, (1.0, 0.0, 0.0));

        let logo_gone = splash_transition_layers_at(Duration::from_millis(
            SPLASH_LOGO_FADE_MS,
        ));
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
