use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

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
    FilterType, HardwareControlsPatch, HardwareSnapshot, HardwareState, PeqBand, SceneProfile,
    SoftEqEngineStatus, SoftEqInstallProgress, UnifiedDevice, UpdateCheckResult,
};
use audioflow_core::share_card::{self, ShareCardOptions, ShareCardViewMode};
use audioflow_core::soft_eq;
use audioflow_core::test_tone::{TestToneEngine, TestToneMode};
use audioflow_core::{lock_unpoison, process_watcher, storage, updater, AppState};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::anim::{AnimState, Easing};
use crate::backdrop_blur;
use crate::i18n::{t, t_fmt, t_refresh_success};
use crate::platform::{dwm, file_dialog};
use crate::schedulers::{
    apply_settings_atomic, HwWriteCoordinator, PeqRamCoordinator,
    VolumeWriteCoordinator, HW_SLIDER_DEBOUNCE, PEQ_RAM_DEBOUNCE, VOLUME_DEBOUNCE,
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
                    "appearance theme dark light layout bento immersive material mica acrylic language hide non-hardware window bounds always on top pin 外观 主题 布局 材质 语言 窗口 置顶",
                )
            }
            Self::Tray => {
                (
                    "secTray",
                    "tray close hide autostart startup login start minimize profiles gain led sample rate format 托盘 关闭 自启 启动 最小化 配置 增益 采样率",
                )
            }
            Self::Audio => {
                (
                    "secAudio",
                    "audio auto apply connect process game switch default output live ram preview safe volume cap limit peq 音频 自动 连接 进程 游戏 切换 默认 输出 预览 安全 音量 上限",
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

#[derive(Debug, Clone)]
pub struct PeqSlotSnapshot {
    pub bands: Vec<PeqBand>,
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
    ConfirmResetSettings,
    ConfirmSwitchDevice { endpoint_id: String },
    ConfirmWriteOnlyCommit,
    ConfirmImportBackup { path: PathBuf },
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
    pub format_menu_open: bool,
    pub profiles_menu_open: bool,
    pub target_menu_open: bool,
    pub band_type_menu_idx: Option<usize>,
    pub settings_menu_open: Option<&'static str>,
    pub sidebar_collapsed: bool,
    pub hero_media_hovered: bool,
    pub pinned_on_top: bool,
    pub backdrop_active: bool,
    pub overlay_blur_snapshot: Option<Arc<RenderImage>>,
    pub toast_blur_snapshot: Option<Arc<RenderImage>>,
    pub busy: bool,
    pub checking_updates: bool,
    splash_started_at: Instant,
    splash_exit_started: Option<Instant>,
    splash_done: bool,
    pub hw_saving: bool,
    pub peq_saving: bool,
    pub peq_saved_until: Option<std::time::Instant>,
    pub switching_slot: bool,
    pub peq_toggling_enabled: bool,
    external_sync_inflight: bool,
    last_focus_sync: Option<Instant>,
    volume_dragging: bool,
    volume_drag_seq: u64,
    volume_drag_last_change: Option<Instant>,
    volume_drag_timer_active: bool,
    deferred_external_volume: Option<(String, f32, bool)>,
    pub toast: Option<ToastBanner>,
    toast_seq: u64,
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
    autoeq_search_seq: u64,
    pub autoeq_export_text: String,
    pub fit_measured_csv: String,
    pub fit_measured_label: String,
    pub fit_target_preset: String,
    pub fit_target_csv: String,
    pub fit_target_label: String,
    pub fit_max_hz: u32,
    pub fit_result: Option<EqFitResult>,
    pub fit_running: bool,

    pub profile_name_input: Entity<InputState>,
    pub profile_proc_input: Entity<InputState>,
    pub profile_include_format: bool,
    pub profile_include_hardware: bool,
    pub profile_include_volume: bool,
    pub profile_auto_apply: bool,
    pub profile_refresh_snapshot: bool,
    pub profile_processes: Vec<String>,
    pub running_processes: Vec<String>,

    pub share_subtitle_input: Entity<InputState>,
    pub share_preview_img: Option<Arc<RenderImage>>,
    pub share_prev_preview_img: Option<Arc<RenderImage>>,
    pub share_preview_seq: u64,
    pub share_card_dark: bool,
    pub share_copying: bool,
    pub share_card_saving: bool,
    pub share_rendering: bool,

    pub settings_search_input: Entity<InputState>,
    pub settings_query: String,

    // Custom device images loaded into memory for preview badges
    pub device_image_paths: HashMap<String, Option<String>>,

    // Schedulers
    pub peq_ram: Arc<PeqRamCoordinator>,
    pub hw_queue: Arc<HwWriteCoordinator>,
    pub volume_queue: Arc<VolumeWriteCoordinator>,
    _subscriptions: Vec<Subscription>,
}

fn revert_hw_patch_fields(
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

fn sync_hw_non_peq_fields(target: &mut HardwareState, actual: &HardwareState) {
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

fn peq_sync_matches(current: &HardwareState, actual: &HardwareState) -> bool {
    current.peq_slot == actual.peq_slot
        && current.peq_enabled == actual.peq_enabled
        && (current.global_gain_db - actual.global_gain_db).abs() <= 0.05
        && current.bands.len() == actual.bands.len()
        && current.bands.iter().zip(&actual.bands).all(|(a, b)| {
            a.index == b.index
                && a.enabled == b.enabled
                && a.filter_type == b.filter_type
                && (a.freq - b.freq).abs() <= 0.5
                && (a.gain - b.gain).abs() <= 0.05
                && (a.q - b.q).abs() <= 0.02
        })
}

fn hardware_sync_matches(current: &HardwareState, actual: &HardwareState) -> bool {
    let mic_matches = match (current.mic_gain_db, actual.mic_gain_db) {
        (Some(a), Some(b)) => (a - b).abs() < 0.05,
        (None, None) => true,
        _ => false,
    };
    peq_sync_matches(current, actual)
        && current.gain_mode == actual.gain_mode
        && current.dac_filter == actual.dac_filter
        && current.dac_work_mode == actual.dac_work_mode
        && current.dac_balance == actual.dac_balance
        && mic_matches
        && current.led_enabled == actual.led_enabled
        && current.dre_enabled == actual.dre_enabled
        && current.depop_enabled == actual.depop_enabled
        && current.extra_values == actual.extra_values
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
        let soft_eq_status = soft_eq::detect_engine_status();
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
            .new(|cx| InputState::new(window, cx).placeholder(t(&lang, "autoeqSearchPlaceholder")));
        let autoeq_paste_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Preamp: -4.0 dB\nFilter 1: ON PK Fc 105 Hz Gain 3.5 dB Q 0.71")
        });
        let profile_name_input = cx
            .new(|cx| InputState::new(window, cx).placeholder(t(&lang, "profileNamePlaceholder")));
        let profile_proc_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t(&lang, "triggerProcessPlaceholder"))
        });
        let settings_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t(&lang, "settingsSearchPlaceholder"))
        });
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

        Self::sync_gpui_theme(&settings.theme, window, cx);
        let backdrop_active =
            dwm::apply_window_material(window, &settings.theme, &settings.chrome_material, cx);

        let autoeq_results = {
            let idx = lock_unpoison(&state.autoeq_index);
            autoeq_online::search_entries(&idx, "", 40)
        };

        let appearance_sub = cx.observe_window_appearance(window, |this, window, cx| {
            if this.settings.theme == "system" {
                Self::sync_gpui_theme(&this.settings.theme, window, cx);
                this.backdrop_active = dwm::apply_window_material(
                    window,
                    &this.settings.theme,
                    &this.settings.chrome_material,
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
        let visibility_sub = cx.observe_window_visibility(window, |this, visibility, _, _| {
            this.state
                .set_live_sync_window_visible(visibility.is_visible());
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
            format_menu_open: false,
            profiles_menu_open: false,
            target_menu_open: false,
            band_type_menu_idx: None,
            settings_menu_open: None,
            sidebar_collapsed: false,
            hero_media_hovered: false,
            pinned_on_top,
            backdrop_active,
            overlay_blur_snapshot: None,
            toast_blur_snapshot: None,
            busy: false,
            checking_updates: false,
            splash_started_at: Instant::now(),
            splash_exit_started: None,
            splash_done: false,
            hw_saving: false,
            peq_saving: false,
            peq_saved_until: None,
            switching_slot: false,
            peq_toggling_enabled: false,
            external_sync_inflight: false,
            last_focus_sync: None,
            volume_dragging: false,
            volume_drag_seq: 0,
            volume_drag_last_change: None,
            volume_drag_timer_active: false,
            deferred_external_volume: None,
            toast: None,
            toast_seq: 0,
            anim: AnimState::new(),
            committed_hw: initial_hw.clone(),
            draft_hw: initial_hw,
            selected_band_idx: 0,
            dragging_band_idx: None,
            editing_band_cell: None,
            band_cell_input,
            auto_preamp,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            ab_slot: AbSlot::A,
            ab_other: None,
            loudness_match: true,
            target_preset_id: "none".into(),
            peq_view_mode: PeqViewMode::Response,
            overlay: None,
            active_profile_id: None,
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
            autoeq_search_seq: 0,
            autoeq_export_text: String::new(),
            fit_measured_csv: String::new(),
            fit_measured_label: String::new(),
            fit_target_preset: "harman_ie_2019".into(),
            fit_target_csv: String::new(),
            fit_target_label: String::new(),
            fit_max_hz: 10_000,
            fit_result: None,
            fit_running: false,
            profile_name_input,
            profile_proc_input,
            profile_include_format: true,
            profile_include_hardware: true,
            profile_include_volume: false,
            profile_auto_apply: false,
            profile_refresh_snapshot: true,
            profile_processes: Vec::new(),
            running_processes: Vec::new(),
            share_subtitle_input,
            share_preview_img: None,
            share_prev_preview_img: None,
            share_preview_seq: 0,
            share_card_dark,
            share_copying: false,
            share_card_saving: false,
            share_rendering: false,
            settings_search_input,
            settings_query: String::new(),
            device_image_paths: HashMap::new(),
            peq_ram: Arc::new(PeqRamCoordinator::default()),
            hw_queue: Arc::new(HwWriteCoordinator::default()),
            volume_queue: Arc::new(VolumeWriteCoordinator::default()),
            _subscriptions: vec![
                settings_search_subscription,
                autoeq_search_subscription,
                band_cell_sub,
                share_sub_subscription,
                appearance_sub,
                focus_sync_sub,
                visibility_sub,
            ],
        };

        app.load_device_image_for_active(cx);
        app.subscribe_core_events(cx);
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            let keep_running = this.update(cx, |this, cx| this.tick_splash(cx));
            if !matches!(keep_running, Ok(true)) {
                break;
            }
        })
        .detach();
        app
    }

    fn tick_splash(&mut self, cx: &mut Context<Self>) -> bool {
        if self.splash_done {
            return false;
        }
        cx.notify();
        let now = Instant::now();
        if self.splash_exit_started.is_none()
            && self
                .state
                .startup_scan_complete
                .load(Ordering::Acquire)
            && now.duration_since(self.splash_started_at) >= Duration::from_millis(650)
        {
            self.splash_exit_started = Some(now);
            cx.notify();
        }
        if self
            .splash_exit_started
            .is_some_and(|exit| now.duration_since(exit) >= Duration::from_millis(520))
        {
            self.splash_done = true;
            cx.notify();
            return false;
        }
        true
    }

    fn splash_opacities(&self) -> (f32, f32) {
        let intro = (self.splash_started_at.elapsed().as_secs_f32() / 0.30).clamp(0.0, 1.0);
        let Some(exit) = self.splash_exit_started else {
            return (1.0, intro);
        };
        let elapsed = exit.elapsed().as_secs_f32();
        let icon = (1.0 - elapsed / 0.22).clamp(0.0, 1.0);
        let overlay = (1.0 - ((elapsed - 0.22) / 0.30).max(0.0)).clamp(0.0, 1.0);
        (overlay, icon)
    }

    pub fn is_dark_mode(theme_pref: &str) -> bool {
        match theme_pref {
            "light" => false,
            "dark" => true,
            _ => storage::is_windows_dark_theme(),
        }
    }

    pub fn sync_gpui_theme(theme_pref: &str, window: &mut Window, cx: &mut App) {
        let mode = if Self::is_dark_mode(theme_pref) {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        Theme::change(mode, Some(window), cx);
        let pal = AppPalette::resolve(theme_pref, "none", false);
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
        });
    }

    pub fn palette(&self) -> AppPalette {
        AppPalette::resolve(
            &self.settings.theme,
            &self.settings.chrome_material,
            self.backdrop_active,
        )
    }

    pub fn lang(&self) -> &str {
        &self.settings.language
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
        self.devices
            .iter()
            .filter(|d| {
                !self.settings.hide_non_hardware_devices
                    || d.is_hardware_dac()
                    || d.is_default
                    || self.selected_endpoint_id.as_deref() == Some(d.endpoint_id.as_str())
            })
            .collect()
    }

    pub fn is_peq_dirty(&self) -> bool {
        is_peq_dirty(self.committed_hw.as_ref(), self.draft_hw.as_ref())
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
        let was_visible = self.toast.is_some();
        self.toast = Some(ToastBanner {
            text: text.into(),
            is_error,
            seq,
            dismissing: false,
        });
        if was_visible {
            self.anim.animate_to("toast-enter", 1.0, 220, Easing::EaseOut);
        } else {
            self.anim
                .trigger_from_to("toast-enter", 0.0, 1.0, 260, Easing::EaseOut);
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(3800))
                .await;
            let mut started_exit = false;
            let _ = this.update(cx, |this, cx| {
                if let Some(b) = &mut this.toast {
                    if b.seq == seq && !b.dismissing {
                        b.dismissing = true;
                        this.anim
                            .animate_to("toast-enter", 0.0, 240, Easing::EaseOut);
                        started_exit = true;
                        cx.notify();
                    }
                }
            });
            if !started_exit {
                return;
            }
            cx.background_executor()
                .timer(Duration::from_millis(260))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this
                    .toast
                    .as_ref()
                    .is_some_and(|b| b.seq == seq && b.dismissing)
                {
                    this.toast = None;
                    this.toast_blur_snapshot = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn any_popover_open(&self) -> bool {
        self.format_menu_open
            || self.profiles_menu_open
            || self.target_menu_open
            || self.band_type_menu_idx.is_some()
            || self.settings_menu_open.is_some()
    }

    pub fn close_all_popovers(&mut self, cx: &mut Context<Self>) {
        if self.any_popover_open() {
            self.format_menu_open = false;
            self.profiles_menu_open = false;
            self.target_menu_open = false;
            self.band_type_menu_idx = None;
            self.settings_menu_open = None;
            cx.notify();
        }
    }

    pub fn open_modal(&mut self, modal: ActiveModal, cx: &mut Context<Self>) {
        self.format_menu_open = false;
        self.profiles_menu_open = false;
        self.target_menu_open = false;
        self.band_type_menu_idx = None;
        self.settings_menu_open = None;
        self.active_modal = modal;
        self.anim.trigger_enter("modal-enter", 200);
        cx.notify();
    }

    fn subscribe_core_events(&self, cx: &mut Context<Self>) {
        let rx = self.state.events.subscribe();
        let poll_state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| loop {
            let mut batch = Vec::new();
            while let Ok(ev) = rx.try_recv() {
                batch.push(ev);
            }
            if !batch.is_empty() {
                let _ = this.update(cx, |this, cx| {
                    for ev in batch {
                        this.handle_core_event(ev, cx);
                    }
                    cx.notify();
                });
            }
            let empty_boot = lock_unpoison(&poll_state.devices).is_empty();
            cx.background_executor()
                .timer(Duration::from_millis(if empty_boot { 15 } else { 40 }))
                .await;
        })
        .detach();
    }

    fn handle_core_event(&mut self, ev: CoreEvent, cx: &mut Context<Self>) {
        match ev {
            CoreEvent::DevicesChanged => {
                self.sync_from_core();
            }
            CoreEvent::VolumeChanged {
                endpoint_id,
                volume,
                muted,
            } => {
                let is_selected =
                    self.selected_endpoint_id.as_deref() == Some(endpoint_id.as_str());
                if is_selected && self.volume_dragging {
                    self.deferred_external_volume = Some((endpoint_id, volume, muted));
                } else if let Some(dev) = self
                    .devices
                    .iter_mut()
                    .find(|d| d.endpoint_id == endpoint_id)
                {
                    dev.volume = volume;
                    dev.muted = muted;
                }
            }
            CoreEvent::HardwareSynced {
                endpoint_id,
                hardware,
                full,
            } => {
                if self.hw_queue.has_pending_for(&endpoint_id)
                    || self.peq_ram.has_pending_for(&endpoint_id)
                    || (self.selected_endpoint_id.as_deref() == Some(endpoint_id.as_str())
                        && (self.volume_dragging
                            || self.editing_band_cell.is_some()
                            || self.dragging_band_idx.is_some()))
                {
                    return;
                }
                let current = lock_unpoison(&self.state.devices)
                    .iter()
                    .find(|device| device.endpoint_id == endpoint_id)
                    .and_then(|device| device.hardware.clone());
                if current
                    .as_ref()
                    .is_some_and(|current| !hardware_sync_matches(current, &hardware))
                {
                    return;
                }
                if let Some(device) = self
                    .devices
                    .iter_mut()
                    .find(|device| device.endpoint_id == endpoint_id)
                {
                    device.hardware = Some(hardware.clone());
                }
                if self.selected_endpoint_id.as_deref() == Some(endpoint_id.as_str()) {
                    let replace_peq = full && !self.is_peq_dirty();
                    if replace_peq {
                        let peq_changed = self
                            .draft_hw
                            .as_ref()
                            .is_none_or(|draft| !peq_sync_matches(draft, &hardware));
                        self.committed_hw = Some(hardware.clone());
                        self.draft_hw = Some(hardware);
                        self.selected_band_idx = self.selected_band_idx.min(
                            self.draft_hw
                                .as_ref()
                                .map_or(0, |hw| hw.bands.len().saturating_sub(1)),
                        );
                        if peq_changed {
                            self.undo_stack.clear();
                            self.redo_stack.clear();
                            self.ab_other = None;
                        }
                    } else {
                        if let Some(committed) = self.committed_hw.as_mut() {
                            sync_hw_non_peq_fields(committed, &hardware);
                        }
                        if let Some(draft) = self.draft_hw.as_mut() {
                            sync_hw_non_peq_fields(draft, &hardware);
                        }
                    }
                }
            }
            CoreEvent::ProcessProfileSwitched(evt) => {
                self.sync_from_core();
                let msg = if evt.restored {
                    t_fmt(
                        self.lang(),
                        "toastProcessRestored",
                        &[("{process}", &evt.process_name)],
                    )
                } else {
                    t_fmt(
                        self.lang(),
                        "toastProcessSwitched",
                        &[
                            ("{process}", &evt.process_name),
                            ("{profile}", evt.profile_name.as_deref().unwrap_or("")),
                        ],
                    )
                };
                self.notify(msg, false, cx);
            }
            CoreEvent::UpdateAvailable(res) => {
                self.latest_update = Some(res);
            }
            CoreEvent::UpdateProgress(prog) => {
                self.update_progress = Some(prog);
            }
            CoreEvent::SoftEqProgress(prog) => {
                let finished = matches!(prog.stage.as_str(), "done" | "error" | "canceled");
                let stage = prog.stage.clone();
                let message = prog.message.clone();
                self.soft_eq_progress = if finished { None } else { Some(prog) };
                if finished {
                    self.soft_eq_status = soft_eq::detect_engine_status();
                    match stage.as_str() {
                        "done" => {
                            let text = t(self.lang(), "toastSoftEqReady");
                            self.notify(text, false, cx);
                        }
                        "canceled" => {
                            let text = t(self.lang(), "toastSoftEqCanceled");
                            self.notify(text, false, cx);
                        }
                        "error" => self.notify(
                            message.unwrap_or_else(|| "Equalizer APO setup failed".to_string()),
                            true,
                            cx,
                        ),
                        _ => {}
                    }
                }
            }
            CoreEvent::TrayMenuChanged => {}
        }
    }

    pub fn sync_from_core(&mut self) {
        let next_devices = lock_unpoison(&self.state.devices).clone();
        let next_profiles = lock_unpoison(&self.state.profiles).clone();
        let prev_sel = self.selected_endpoint_id.clone();
        let removed_endpoints: Vec<String> = self
            .devices
            .iter()
            .filter(|device| {
                !next_devices
                    .iter()
                    .any(|next| next.endpoint_id == device.endpoint_id)
            })
            .map(|device| device.endpoint_id.clone())
            .collect();

        self.devices = next_devices;
        self.profiles = next_profiles;
        for endpoint_id in removed_endpoints {
            self.volume_queue.invalidate(&endpoint_id);
            self.peq_ram.invalidate(&endpoint_id, Some(&self.state));
            self.hw_queue.invalidate(&endpoint_id);
        }

        let valid_sel = prev_sel
            .as_deref()
            .is_some_and(|id| self.devices.iter().any(|d| d.endpoint_id == id));
        if !valid_sel {
            self.selected_endpoint_id = self
                .devices
                .iter()
                .find(|d| d.is_default)
                .or_else(|| self.devices.first())
                .map(|d| d.endpoint_id.clone());
            *lock_unpoison(&self.state.selected_endpoint) = self.selected_endpoint_id.clone();
            self.reset_peq_draft_from_active();
        } else if !self.is_peq_dirty() {
            if let Some(hw) = self.active_device().and_then(|d| d.hardware.clone()) {
                self.committed_hw = Some(hw.clone());
                self.draft_hw = Some(hw);
            }
        }
        self.soft_eq_status = soft_eq::detect_engine_status();
    }

    pub fn reset_peq_draft_from_active(&mut self) {
        let hw = self.active_device().and_then(|d| d.hardware.clone());
        self.committed_hw = hw.clone();
        self.draft_hw = hw;
        self.selected_band_idx = 0;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.ab_slot = AbSlot::A;
        self.ab_other = None;
        self.volume_dragging = false;
        self.volume_drag_seq = self.volume_drag_seq.wrapping_add(1);
        self.volume_drag_last_change = None;
        self.volume_drag_timer_active = false;
        self.deferred_external_volume = None;
        self.test_tone.stop();
        self.test_tone_open = false;
    }

    pub fn select_device(&mut self, endpoint_id: String, cx: &mut Context<Self>) {
        if self.selected_endpoint_id.as_deref() == Some(endpoint_id.as_str()) {
            if self.active_page == ActivePage::Settings {
                self.active_page = ActivePage::Device;
                cx.notify();
            }
            return;
        }
        if self.is_peq_dirty() {
            self.open_modal(ActiveModal::ConfirmSwitchDevice { endpoint_id }, cx);
            return;
        }
        self.perform_select_device(endpoint_id, false, cx);
    }

    pub fn perform_select_device(
        &mut self,
        endpoint_id: String,
        revert_unsaved_ram: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(old_id) = self.selected_endpoint_id.clone() {
            self.peq_ram.invalidate(&old_id, Some(&self.state));
            if revert_unsaved_ram {
                if let (Some(dev), Some(committed)) =
                    (self.active_device().cloned(), self.committed_hw.clone())
                {
                    if dev
                        .capabilities
                        .as_ref()
                        .is_some_and(|c| c.supports_ram_preview && !c.write_only)
                    {
                        let state = Arc::clone(&self.state);
                        std::thread::spawn(move || {
                            let _ = state.apply_peq_ram(
                                &old_id,
                                committed.global_gain_db,
                                &committed.bands,
                                None,
                            );
                        });
                    }
                }
            }
        }
        self.selected_endpoint_id = Some(endpoint_id.clone());
        *lock_unpoison(&self.state.selected_endpoint) = Some(endpoint_id);
        self.active_page = ActivePage::Device;
        self.active_profile_id = None;
        self.overlay = None;
        self.target_preset_id = "none".into();
        self.peq_view_mode = PeqViewMode::Response;
        self.editing_band_cell = None;
        self.dragging_band_idx = None;
        self.format_menu_open = false;
        self.profiles_menu_open = false;
        self.target_menu_open = false;
        self.band_type_menu_idx = None;
        self.settings_menu_open = None;
        self.reset_peq_draft_from_active();
        self.load_device_image_for_active(cx);
        cx.notify();
    }

    pub fn load_device_image_for_active(&mut self, cx: &mut Context<Self>) {
        let Some(dev) = self.active_device() else {
            return;
        };
        let key = device_images::device_image_key(dev.vid, dev.pid, &dev.name);
        if self.device_image_paths.contains_key(&key) {
            return;
        }
        let res = device_images::resolve_device_image(dev.vid, dev.pid, &dev.name);
        self.device_image_paths.insert(key, res.path);
        cx.notify();
    }

    pub fn active_device_image_path(&self) -> Option<PathBuf> {
        let dev = self.active_device()?;
        let key = device_images::device_image_key(dev.vid, dev.pid, &dev.name);
        self.device_image_paths
            .get(&key)
            .and_then(|opt| opt.as_ref())
            .map(PathBuf::from)
    }

    pub fn upload_custom_device_image(&mut self, cx: &mut Context<Self>) {
        let Some(dev) = self.active_device().cloned() else {
            return;
        };
        let dialog = rfd::FileDialog::new()
            .add_filter("Image", &["png", "jpg", "jpeg", "webp"])
            .set_title(t(self.lang(), "devicePhotoUpload"));
        file_dialog::pick_file(cx, dialog, move |this, src, cx| {
            match device_images::save_custom_device_image(dev.vid, dev.pid, &dev.name, &src) {
                Ok(res) => {
                    let key = device_images::device_image_key(dev.vid, dev.pid, &dev.name);
                    this.device_image_paths.insert(key, res.path);
                    let message = t(this.lang(), "devicePhotoUpload");
                    this.notify(message, false, cx);
                }
                Err(e) => this.notify(e, true, cx),
            }
        });
    }

    pub fn reset_custom_device_image(&mut self, cx: &mut Context<Self>) {
        let Some(dev) = self.active_device().cloned() else {
            return;
        };
        let res = device_images::clear_custom_device_image(dev.vid, dev.pid, &dev.name);
        let key = device_images::device_image_key(dev.vid, dev.pid, &dev.name);
        self.device_image_paths.insert(key, res.path);
        cx.notify();
    }

    fn hardware_sync_is_blocked(&self) -> bool {
        self.is_peq_dirty()
            || self.busy
            || self.hw_saving
            || self.peq_saving
            || self.switching_slot
            || self.peq_toggling_enabled
            || self.volume_dragging
            || self.editing_band_cell.is_some()
            || self.dragging_band_idx.is_some()
            || self.hw_queue.has_pending()
            || self.peq_ram.has_pending()
    }

    /// Port of the v0.5 window-focus reconciliation: when the user returns
    /// from another control surface (for example the browser WalkPlay page),
    /// re-read every connected device's hardware state in the background.
    pub fn sync_from_external_tools(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        if self
            .last_focus_sync
            .is_some_and(|last| now.duration_since(last) < Duration::from_millis(1500))
        {
            return;
        }
        if self.external_sync_inflight || self.hardware_sync_is_blocked() {
            return;
        }
        self.last_focus_sync = Some(now);
        self.external_sync_inflight = true;

        let state = Arc::clone(&self.state);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(state.refresh_devices_internal(true));
        });
        cx.spawn(async move |this, cx| {
            let res = loop {
                match rx.try_recv() {
                    Ok(res) => break res,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        break Err("Device sync worker terminated unexpectedly".to_string());
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(25))
                            .await;
                    }
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.external_sync_inflight = false;
                match res {
                    Ok(_) => {
                        if !this.hardware_sync_is_blocked() {
                            this.sync_from_core();
                            this.state.events.emit(CoreEvent::TrayMenuChanged);
                            cx.notify();
                        }
                    }
                    Err(error) => {
                        audioflow_core::logger::record(
                            "WARN",
                            "external-sync",
                            &format!("focus refresh failed: {error}"),
                        );
                    }
                }
            });
        })
        .detach();
    }

    pub fn refresh_devices(&mut self, cx: &mut Context<Self>) {
        self.anim.trigger_refresh_spin();
        if self.busy {
            cx.notify();
            return;
        }
        self.busy = true;
        cx.notify();
        let state = Arc::clone(&self.state);
        let (tx, rx) = std::sync::mpsc::channel();
        // Run USB/HID/WASAPI/WinRT BLE probing on a dedicated OS thread (matching startup scan)
        // so Windows COM apartment state never collides with GPUI's background executor pool.
        std::thread::spawn(move || {
            let res = state.refresh_devices_internal(true);
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let res = loop {
                match rx.try_recv() {
                    Ok(r) => break r,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        break Err("Device refresh worker terminated unexpectedly".into());
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(25))
                            .await;
                    }
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match res {
                    Ok(devs) => {
                        let count = devs.len();
                        this.sync_from_core();
                        if this.active_page == ActivePage::Settings {
                            this.refresh_diagnostics();
                        }
                        this.state.events.emit(CoreEvent::TrayMenuChanged);
                        this.notify(t_refresh_success(this.lang(), count), false, cx);
                    }
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn set_default_device(&mut self, endpoint_id: String, cx: &mut Context<Self>) {
        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let ep = endpoint_id.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    state.set_default_output(&ep)?;
                    state.events.emit(CoreEvent::TrayMenuChanged);
                    Ok::<(), String>(())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(()) => {
                        this.sync_from_core();
                        this.notify(t(this.lang(), "toastDefaultSet"), false, cx);
                    }
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn set_audio_format(
        &mut self,
        endpoint_id: String,
        format: AudioFormat,
        cx: &mut Context<Self>,
    ) {
        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let ep = endpoint_id.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    state.set_device_format(&ep, format)?;
                    state.events.emit(CoreEvent::TrayMenuChanged);
                    Ok::<(), String>(())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(()) => {
                        this.sync_from_core();
                        this.notify(t(this.lang(), "toastFormatChanged"), false, cx);
                    }
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ensure_volume_drag_timeout(&mut self, cx: &mut Context<Self>) {
        if self.volume_drag_timer_active {
            return;
        }
        self.volume_drag_timer_active = true;
        let drag_seq = self.volume_drag_seq;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let keep_running = this.update(cx, |this, cx| {
                if this.volume_drag_seq != drag_seq {
                    return false;
                }
                if !this.volume_dragging {
                    this.volume_drag_timer_active = false;
                    return false;
                }
                if this.volume_drag_last_change.is_some_and(|last| {
                    last.elapsed() < Duration::from_millis(350)
                }) {
                    return true;
                }
                this.volume_dragging = false;
                this.volume_drag_last_change = None;
                this.volume_drag_timer_active = false;
                if let Some((endpoint_id, volume, muted)) =
                    this.deferred_external_volume.take()
                {
                    if this.selected_endpoint_id.as_deref() == Some(endpoint_id.as_str()) {
                        if let Some(device) = this
                            .devices
                            .iter_mut()
                            .find(|device| device.endpoint_id == endpoint_id)
                        {
                            device.volume = volume;
                            device.muted = muted;
                        }
                    }
                }
                cx.notify();
                false
            });
            if !matches!(keep_running, Ok(true)) {
                break;
            }
        })
        .detach();
    }

    pub fn set_volume(&mut self, endpoint_id: String, raw_vol: f32, cx: &mut Context<Self>) {
        let Some((muted, is_hardware_dac)) = self
            .devices
            .iter()
            .find(|device| device.endpoint_id == endpoint_id)
            .map(|device| (device.muted, device.is_hardware_dac()))
        else {
            return;
        };
        if !self.volume_dragging {
            self.volume_drag_seq = self.volume_drag_seq.wrapping_add(1);
        }
        self.volume_dragging = true;
        self.volume_drag_last_change = Some(Instant::now());
        let volume = effective_system_volume(raw_vol, is_hardware_dac, &self.settings);
        self.schedule_audio_write(endpoint_id, volume, muted, cx);
        self.ensure_volume_drag_timeout(cx);
    }

    pub fn commit_volume(&mut self, endpoint_id: String, raw_vol: f32, cx: &mut Context<Self>) {
        let Some((muted, is_hardware_dac)) = self
            .devices
            .iter()
            .find(|device| device.endpoint_id == endpoint_id)
            .map(|device| (device.muted, device.is_hardware_dac()))
        else {
            return;
        };
        self.volume_dragging = false;
        self.volume_drag_seq = self.volume_drag_seq.wrapping_add(1);
        self.volume_drag_last_change = None;
        self.volume_drag_timer_active = false;
        self.deferred_external_volume = None;
        let volume = effective_system_volume(raw_vol, is_hardware_dac, &self.settings);
        self.schedule_audio_write(endpoint_id.clone(), volume, muted, cx);
        if !muted && volume > 0.001 {
            std::thread::spawn(move || {
                audioflow_core::audio_win::play_volume_chime(&endpoint_id);
            });
        }
    }

    pub fn toggle_mute(&mut self, endpoint_id: String, cx: &mut Context<Self>) {
        let Some((volume, muted)) = self
            .devices
            .iter()
            .find(|device| device.endpoint_id == endpoint_id)
            .map(|device| (device.volume, !device.muted))
        else {
            return;
        };
        self.schedule_audio_write(endpoint_id, volume, muted, cx);
    }

    fn schedule_audio_write(
        &mut self,
        endpoint_id: String,
        volume: f32,
        muted: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(device) = self
            .devices
            .iter_mut()
            .find(|device| device.endpoint_id == endpoint_id)
        {
            device.volume = volume;
            device.muted = muted;
        }
        let (_, spawn_worker) = self.volume_queue.schedule(&endpoint_id, volume, muted);
        cx.notify();
        if !spawn_worker {
            return;
        }

        let queue = Arc::clone(&self.volume_queue);
        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let mut immediate = true;
            loop {
                let Some(next) = queue.try_take_next(&endpoint_id) else {
                    if !queue.keep_worker_alive(&endpoint_id) {
                        break;
                    }
                    continue;
                };
                if immediate {
                    immediate = false;
                } else {
                    cx.background_executor().timer(VOLUME_DEBOUNCE).await;
                }
                let st = Arc::clone(&state);
                let ep = next.endpoint_id.clone();
                let res = cx
                    .background_executor()
                    .spawn(async move {
                        st.set_endpoint_audio_state(&ep, next.volume, next.muted)
                    })
                    .await;
                let (still_current, _) = queue.finish(&endpoint_id, next.generation);
                let _ = this.update(cx, |this, cx| {
                    if still_current {
                        match res {
                            Ok((volume, muted)) => {
                                if let Some(device) = this
                                    .devices
                                    .iter_mut()
                                    .find(|device| device.endpoint_id == next.endpoint_id)
                                {
                                    device.volume = volume;
                                    device.muted = muted;
                                }
                            }
                            Err(error) => {
                                this.notify(error, true, cx);
                                this.sync_from_core();
                            }
                        }
                    }
                    cx.notify();
                });
                if !queue.keep_worker_alive(&endpoint_id) {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn enforce_safe_volume_limit(&mut self, cx: &mut Context<Self>) {
        let candidates: Vec<(String, f32, bool)> = self
            .devices
            .iter()
            .filter(|device| device.is_hardware_dac())
            .filter_map(|device| {
                let limited = effective_system_volume(device.volume, true, &self.settings);
                ((device.volume - limited).abs() >= 0.0001)
                    .then(|| (device.endpoint_id.clone(), limited, device.muted))
            })
            .collect();
        for (endpoint_id, volume, muted) in candidates {
            self.schedule_audio_write(endpoint_id, volume, muted, cx);
        }
    }

    pub fn apply_hw_patch(
        &mut self,
        patch: HardwareControlsPatch,
        led_turned_on: bool,
        reloads_all: bool,
        debounce: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(ep_id) = self.selected_endpoint_id.clone() else {
            return;
        };
        // Optimistic update on draft & committed non-PEQ fields
        let apply_opt = |hw: &mut HardwareState, p: &HardwareControlsPatch| {
            if let Some(v) = p.gain_mode {
                hw.gain_mode = Some(v);
            }
            if let Some(v) = p.dac_work_mode {
                hw.dac_work_mode = Some(v);
            }
            if let Some(v) = p.dac_filter {
                hw.dac_filter = Some(v);
            }
            if let Some(v) = p.dac_balance {
                hw.dac_balance = Some(v);
            }
            if let Some(v) = p.mic_gain_db {
                hw.mic_gain_db = Some(v);
            }
            if let Some(v) = p.led_enabled {
                hw.led_enabled = Some(v);
            }
            if let Some(v) = p.dre_enabled {
                hw.dre_enabled = Some(v);
            }
            if let Some(v) = p.depop_enabled {
                hw.depop_enabled = Some(v);
            }
            for (k, &v) in &p.extra_values {
                hw.extra_values.insert(k.clone(), v);
            }
        };
        if let Some(hw) = self.draft_hw.as_mut() {
            apply_opt(hw, &patch);
        }
        if let Some(hw) = self.committed_hw.as_mut() {
            apply_opt(hw, &patch);
        }
        self.active_profile_id = None;
        let (_, spawn_worker) =
            self.hw_queue
                .enqueue(ep_id.clone(), patch, led_turned_on, reloads_all, debounce);
        cx.notify();
        if !spawn_worker {
            return;
        }

        let hw_queue = Arc::clone(&self.hw_queue);
        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            loop {
                let Some(next) = hw_queue.try_take_next(&ep_id) else {
                    if !hw_queue.keep_worker_alive(&ep_id) {
                        break;
                    }
                    continue;
                };
                if next.debounce {
                    cx.background_executor().timer(HW_SLIDER_DEBOUNCE).await;
                }
                let _ = this.update(cx, |this, cx| {
                    this.hw_saving = true;
                    cx.notify();
                });
                let st = Arc::clone(&state);
                let item = next.clone();
                let res = cx
                    .background_executor()
                    .spawn(async move {
                        let hw = st.apply_hardware_patch(&item.endpoint_id, &item.patch)?;
                        st.events.emit(CoreEvent::TrayMenuChanged);
                        Ok::<HardwareState, String>(hw)
                    })
                    .await;
                let (still_current, has_more) = hw_queue.finish(&ep_id, next.generation());
                let _ = this.update(cx, |this, cx| {
                    if !has_more {
                        this.hw_saving = false;
                    }
                    if still_current {
                        match res {
                            Ok(hw) => {
                                if this.selected_endpoint_id.as_deref()
                                    == Some(next.endpoint_id.as_str())
                                {
                                    if next.reloads_all {
                                        this.committed_hw = Some(hw.clone());
                                        this.draft_hw = Some(hw);
                                    } else {
                                        this.committed_hw = Some(hw.clone());
                                        if let Some(draft) = this.draft_hw.as_mut() {
                                            sync_hw_non_peq_fields(draft, &hw);
                                        }
                                    }
                                }
                                if next.led_turned_on {
                                    let hint = t(this.lang(), "toastLedEnabledHint");
                                    this.notify(hint, false, cx);
                                }
                                this.sync_from_core();
                            }
                            Err(e) => {
                                if this.selected_endpoint_id.as_deref()
                                    == Some(next.endpoint_id.as_str())
                                {
                                    let actual = this
                                        .active_device()
                                        .and_then(|device| device.hardware.clone());
                                    if let Some(actual) = actual {
                                        if let Some(hw) = this.committed_hw.as_mut() {
                                            revert_hw_patch_fields(hw, &next.patch, &actual);
                                        }
                                        if let Some(hw) = this.draft_hw.as_mut() {
                                            revert_hw_patch_fields(hw, &next.patch, &actual);
                                        }
                                    }
                                }
                                this.sync_from_core();
                                this.notify(e, true, cx);
                            }
                        }
                    }
                    cx.notify();
                });
                if !hw_queue.keep_worker_alive(&ep_id) {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn record_peq_history(&mut self) {
        if let Some(hw) = &self.draft_hw {
            self.undo_stack.push(PeqSlotSnapshot {
                bands: hw.bands.clone(),
                global_gain_db: hw.global_gain_db,
            });
            if self.undo_stack.len() > 60 {
                self.undo_stack.remove(0);
            }
            self.redo_stack.clear();
        }
    }

    pub fn is_peq_locked(&self) -> bool {
        self.active_device()
            .and_then(|d| d.capabilities.as_ref())
            .is_some_and(|c| c.has_peq_toggle)
            && self.draft_hw.as_ref().is_some_and(|h| !h.peq_enabled)
    }

    pub fn update_peq_bands(
        &mut self,
        next_bands: Vec<PeqBand>,
        explicit_gain: Option<f32>,
        push_history: bool,
        cx: &mut Context<Self>,
    ) {
        if self.is_peq_locked() {
            return;
        }
        let caps = self.active_device().and_then(|d| d.capabilities.clone());
        if push_history {
            self.record_peq_history();
        }
        let Some(draft) = self.draft_hw.as_mut() else {
            return;
        };
        let mut next_gain = explicit_gain.unwrap_or(draft.global_gain_db);
        if self.auto_preamp && explicit_gain.is_none() {
            let combined = compute_combined_curve(&next_bands);
            next_gain = recommended_preamp_db(combined.max_positive_db, caps.as_ref());
        } else {
            next_gain = clamp_global_gain_db(next_gain, caps.as_ref());
        }
        draft.bands = next_bands;
        draft.global_gain_db = next_gain;
        self.active_profile_id = None;
        self.schedule_live_ram_preview(cx);
        cx.notify();
    }

    pub fn update_global_gain(&mut self, gain_db: f32, cx: &mut Context<Self>) {
        let caps = self.active_device().and_then(|d| d.capabilities.clone());
        let clamped = clamp_global_gain_db(gain_db, caps.as_ref());
        if let Some(draft) = self.draft_hw.as_mut() {
            draft.global_gain_db = clamped;
        }
        self.active_profile_id = None;
        self.schedule_live_ram_preview(cx);
        cx.notify();
    }

    pub fn toggle_auto_preamp(&mut self, next_auto: bool, cx: &mut Context<Self>) {
        self.auto_preamp = next_auto;
        if next_auto {
            let caps = self.active_device().and_then(|d| d.capabilities.clone());
            if let Some(draft) = self.draft_hw.as_mut() {
                let combined = compute_combined_curve(&draft.bands);
                let rec = recommended_preamp_db(combined.max_positive_db, caps.as_ref());
                if (rec - draft.global_gain_db).abs() > 0.01 {
                    draft.global_gain_db = rec;
                    self.schedule_live_ram_preview(cx);
                }
            }
        }
        cx.notify();
    }

    pub fn schedule_live_ram_preview(&mut self, cx: &mut Context<Self>) {
        if !self.settings.peq_live_ram_preview {
            return;
        }
        let Some(dev) = self.active_device().cloned() else {
            return;
        };
        let Some(caps) = dev.capabilities.as_ref() else {
            return;
        };
        if !caps.supports_ram_preview {
            return;
        }
        let Some(draft) = self.draft_hw.clone() else {
            return;
        };
        let comp = self.loudness_comp_db();
        let effective_gain = clamp_global_gain_db(draft.global_gain_db + comp, Some(caps));
        let ep_id = dev.endpoint_id.clone();
        let instant_commit = caps.instant_commit;
        let (_, _, spawn_worker) = self.peq_ram.schedule(
            &ep_id,
            effective_gain,
            draft.bands,
            instant_commit,
        );
        if !spawn_worker {
            return;
        }

        let coord = Arc::clone(&self.peq_ram);
        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            loop {
                let Some(next) = coord.try_take_next(&ep_id) else {
                    if !coord.keep_worker_alive(&ep_id) {
                        break;
                    }
                    continue;
                };
                cx.background_executor().timer(PEQ_RAM_DEBOUNCE).await;
                let st = Arc::clone(&state);
                let ep = next.endpoint_id.clone();
                let gain = next.global_gain_db;
                let bands = next.bands.clone();
                let gen = next.generation;
                let res = cx
                    .background_executor()
                    .spawn(async move { st.apply_peq_ram(&ep, gain, &bands, Some(gen)) })
                    .await;
                let (still_current, _) = coord.finish(&ep_id, gen, next.epoch);
                let _ = this.update(cx, |this, cx| {
                    match res {
                        Ok(true) if still_current && next.instant_commit => {
                            if let Some(c) = this.committed_hw.as_mut() {
                                c.global_gain_db = next.global_gain_db;
                                c.bands = next.bands.clone();
                            }
                        }
                        Err(e) if still_current => this.notify(e, true, cx),
                        _ => {}
                    }
                    cx.notify();
                });
                if !coord.keep_worker_alive(&ep_id) {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn start_band_cell_edit(
        &mut self,
        idx: usize,
        field: BandCellField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(band) = self.draft_hw.as_ref().and_then(|h| h.bands.get(idx)) else {
            return;
        };
        let initial = match field {
            BandCellField::Freq => format!("{}", band.freq.round() as u32),
            BandCellField::Gain => {
                if band.gain.abs() < 0.005 {
                    "0".to_string()
                } else {
                    format!("{:.2}", band.gain)
                }
            }
            BandCellField::Q => format!("{:.2}", band.q),
        };
        self.selected_band_idx = idx;
        self.editing_band_cell = Some((idx, field));
        self.band_cell_input.update(cx, |s, cx| {
            s.set_value(initial, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    pub fn commit_band_cell_edit(&mut self, cx: &mut Context<Self>) {
        let Some((idx, field)) = self.editing_band_cell.take() else {
            return;
        };
        let raw = self
            .band_cell_input
            .read(cx)
            .value()
            .trim()
            .replace(',', ".");
        let Ok(parsed) = raw.parse::<f32>() else {
            cx.notify();
            return;
        };
        if !parsed.is_finite() {
            cx.notify();
            return;
        }
        let Some(caps) = self.active_device().and_then(|d| d.capabilities.clone()) else {
            cx.notify();
            return;
        };
        let Some(mut next) = self.draft_hw.as_ref().map(|h| h.bands.clone()) else {
            cx.notify();
            return;
        };
        let Some(band) = next.get_mut(idx) else {
            cx.notify();
            return;
        };
        let q_max = caps.peq_q_max.unwrap_or(16.0);
        match field {
            BandCellField::Freq => {
                band.freq = parsed.round().clamp(20.0, 20_000.0);
            }
            BandCellField::Gain => {
                if !matches!(band.filter_type, FilterType::LP | FilterType::HP) {
                    band.enabled = true;
                    band.gain = ((parsed * 100.0).round() / 100.0)
                        .clamp(caps.peq_gain_min, caps.peq_gain_max);
                }
            }
            BandCellField::Q => {
                band.q = ((parsed * 100.0).round() / 100.0).clamp(0.1, q_max);
            }
        }
        self.update_peq_bands(next, None, true, cx);
    }

    pub fn cancel_band_cell_edit(&mut self, cx: &mut Context<Self>) {
        if self.editing_band_cell.take().is_some() {
            cx.notify();
        }
    }

    pub fn save_peq_flash(&mut self, cx: &mut Context<Self>) {
        if self.peq_saving || self.switching_slot || self.peq_toggling_enabled {
            return;
        }
        let Some(dev) = self.active_device().cloned() else {
            return;
        };
        if dev.capabilities.as_ref().is_some_and(|c| c.write_only) {
            self.open_modal(ActiveModal::ConfirmWriteOnlyCommit, cx);
            return;
        }
        self.commit_peq_flash_confirmed(cx);
    }

    pub fn commit_peq_flash_confirmed(&mut self, cx: &mut Context<Self>) {
        if self.peq_saving || self.switching_slot || self.peq_toggling_enabled {
            return;
        }
        let Some(dev) = self.active_device().cloned() else {
            return;
        };
        let Some(draft) = self.draft_hw.clone() else {
            return;
        };
        let saved_snapshot = draft.clone();
        let saved_endpoint_id = dev.endpoint_id.clone();
        self.peq_ram.invalidate(&dev.endpoint_id, Some(&self.state));
        self.peq_saving = true;
        cx.notify();

        let state = Arc::clone(&self.state);
        cx.spawn(async move |this, cx| {
            let ep = dev.endpoint_id.clone();
            let gain = draft.global_gain_db;
            let bands = draft.bands.clone();
            let enabled = draft.peq_enabled;
            let res = cx
                .background_executor()
                .spawn(async move {
                    state.commit_peq_flash(&ep, enabled, gain, bands)?;
                    state.events.emit(CoreEvent::TrayMenuChanged);
                    Ok::<(), String>(())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.peq_saving = false;
                match res {
                    Ok(()) => {
                        if this.selected_endpoint_id.as_deref()
                            == Some(saved_endpoint_id.as_str())
                        {
                            this.committed_hw = Some(saved_snapshot);
                        }
                        this.peq_saved_until =
                            Some(std::time::Instant::now() + Duration::from_secs(3));
                        this.notify(t(this.lang(), "savedFlash"), false, cx);
                    }
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = this.update(cx, |this, cx| {
                if this
                    .peq_saved_until
                    .is_some_and(|u| std::time::Instant::now() >= u)
                {
                    this.peq_saved_until = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn toggle_peq_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.peq_saving || self.switching_slot || self.peq_toggling_enabled {
            return;
        }
        let Some(ep_id) = self.selected_endpoint_id.clone() else {
            return;
        };
        let previous_enabled = self
            .active_device()
            .and_then(|device| device.hardware.as_ref())
            .map(|hardware| hardware.peq_enabled)
            .unwrap_or(!enabled);
        self.peq_ram.invalidate(&ep_id, Some(&self.state));
        if let Some(d) = self.draft_hw.as_mut() {
            d.peq_enabled = enabled;
        }
        if let Some(c) = self.committed_hw.as_mut() {
            c.peq_enabled = enabled;
        }
        self.peq_toggling_enabled = true;
        cx.notify();

        let state = Arc::clone(&self.state);
        let target_endpoint_id = ep_id.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { state.set_peq_enabled(&ep_id, enabled) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.peq_toggling_enabled = false;
                if let Err(e) = res {
                    this.sync_from_core();
                    if this.selected_endpoint_id.as_deref()
                        == Some(target_endpoint_id.as_str())
                    {
                        let actual = this
                            .active_device()
                            .and_then(|device| device.hardware.as_ref())
                            .map(|hardware| hardware.peq_enabled)
                            .unwrap_or(previous_enabled);
                        if let Some(draft) = this.draft_hw.as_mut() {
                            draft.peq_enabled = actual;
                        }
                        if let Some(committed) = this.committed_hw.as_mut() {
                            committed.peq_enabled = actual;
                        }
                    }
                    this.notify(e, true, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn select_peq_slot(&mut self, slot: u8, cx: &mut Context<Self>) {
        if self.peq_saving || self.switching_slot || self.peq_toggling_enabled {
            return;
        }
        let Some(ep_id) = self.selected_endpoint_id.clone() else {
            return;
        };
        if self
            .draft_hw
            .as_ref()
            .is_some_and(|draft| draft.peq_slot == slot)
        {
            return;
        }
        self.peq_ram.invalidate(&ep_id, Some(&self.state));
        self.switching_slot = true;
        cx.notify();

        let state = Arc::clone(&self.state);
        let target_endpoint_id = ep_id.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { state.select_peq_slot(&ep_id, slot) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.switching_slot = false;
                match res {
                    Ok(hw) => {
                        if this.selected_endpoint_id.as_deref()
                            == Some(target_endpoint_id.as_str())
                        {
                            this.committed_hw = Some(hw.clone());
                            this.draft_hw = Some(hw);
                            this.undo_stack.clear();
                            this.redo_stack.clear();
                            this.sync_from_core();
                        }
                        this.notify(t(this.lang(), "toastSlotSwitched"), false, cx);
                    }
                    Err(e) => {
                        if this.selected_endpoint_id.as_deref()
                            == Some(target_endpoint_id.as_str())
                        {
                            this.reset_peq_draft_from_active();
                        }
                        this.notify(e, true, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn peq_undo(&mut self, cx: &mut Context<Self>) {
        let Some(prev) = self.undo_stack.pop() else {
            return;
        };
        if let Some(cur) = &self.draft_hw {
            self.redo_stack.push(PeqSlotSnapshot {
                bands: cur.bands.clone(),
                global_gain_db: cur.global_gain_db,
            });
        }
        if let Some(d) = self.draft_hw.as_mut() {
            d.bands = prev.bands;
            d.global_gain_db = prev.global_gain_db;
        }
        self.schedule_live_ram_preview(cx);
        cx.notify();
    }

    pub fn peq_redo(&mut self, cx: &mut Context<Self>) {
        let Some(next) = self.redo_stack.pop() else {
            return;
        };
        if let Some(cur) = &self.draft_hw {
            self.undo_stack.push(PeqSlotSnapshot {
                bands: cur.bands.clone(),
                global_gain_db: cur.global_gain_db,
            });
        }
        if let Some(d) = self.draft_hw.as_mut() {
            d.bands = next.bands;
            d.global_gain_db = next.global_gain_db;
        }
        self.schedule_live_ram_preview(cx);
        cx.notify();
    }

    pub fn peq_flat(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.draft_hw.clone() else {
            return;
        };
        let flat_bands: Vec<PeqBand> = draft
            .bands
            .into_iter()
            .map(|mut b| {
                b.gain = 0.0;
                b.enabled = false;
                b.filter_type = FilterType::PK;
                b
            })
            .collect();
        self.update_peq_bands(flat_bands, Some(0.0), true, cx);
    }

    pub fn peq_revert(&mut self, cx: &mut Context<Self>) {
        let Some(committed) = self.committed_hw.clone() else {
            return;
        };
        self.record_peq_history();
        self.draft_hw = Some(committed);
        self.schedule_live_ram_preview(cx);
        self.notify(t(self.lang(), "toastReverted"), false, cx);
        cx.notify();
    }

    pub fn peq_sort_by_freq(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.draft_hw.clone() else {
            return;
        };
        let mut bands = draft.bands;
        bands.sort_by(|a, b| a.freq.total_cmp(&b.freq));
        for (i, b) in bands.iter_mut().enumerate() {
            b.index = i as u8;
        }
        self.update_peq_bands(bands, None, true, cx);
    }

    pub fn select_ab_slot(&mut self, target: AbSlot, cx: &mut Context<Self>) {
        if target == self.ab_slot {
            return;
        }
        let Some(cur) = self.draft_hw.clone() else {
            return;
        };
        let cur_snap = PeqSlotSnapshot {
            bands: cur.bands.clone(),
            global_gain_db: cur.global_gain_db,
        };
        let next_snap = self.ab_other.take().unwrap_or_else(|| PeqSlotSnapshot {
            bands: cur
                .bands
                .iter()
                .map(|b| PeqBand {
                    gain: 0.0,
                    enabled: false,
                    ..b.clone()
                })
                .collect(),
            global_gain_db: 0.0,
        });
        self.ab_other = Some(cur_snap);
        self.ab_slot = target;
        if let Some(d) = self.draft_hw.as_mut() {
            d.bands = next_snap.bands;
            d.global_gain_db = next_snap.global_gain_db;
        }
        self.schedule_live_ram_preview(cx);
        cx.notify();
    }

    pub fn copy_ab_to_other(&mut self, cx: &mut Context<Self>) {
        if let Some(cur) = &self.draft_hw {
            self.ab_other = Some(PeqSlotSnapshot {
                bands: cur.bands.clone(),
                global_gain_db: cur.global_gain_db,
            });
            self.notify(t(self.lang(), "toastCopiedToOtherSlot"), false, cx);
        }
    }

    pub fn flat_b_slot(&mut self, cx: &mut Context<Self>) {
        let Some(cur) = &self.draft_hw else {
            return;
        };
        let flat = PeqSlotSnapshot {
            bands: cur
                .bands
                .iter()
                .map(|b| PeqBand {
                    gain: 0.0,
                    enabled: false,
                    ..b.clone()
                })
                .collect(),
            global_gain_db: 0.0,
        };
        if self.ab_slot == AbSlot::A {
            self.ab_other = Some(flat);
        } else {
            self.update_peq_bands(flat.bands, Some(0.0), true, cx);
        }
        cx.notify();
    }

    pub fn select_target_preset(&mut self, preset_id: String, cx: &mut Context<Self>) {
        self.target_preset_id = preset_id.clone();
        if preset_id == "none" {
            self.overlay = None;
            self.peq_view_mode = PeqViewMode::Response;
        } else {
            self.overlay = Some(eq_fit::builtin_target_overlay(&preset_id));
        }
        cx.notify();
    }

    pub fn create_cut_band_at_sweep_freq(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.draft_hw.clone() else {
            return;
        };
        let freq = self.test_tone_freq.round().clamp(20.0, 20_000.0);
        let mut bands = draft.bands;
        let target_idx = bands
            .iter()
            .position(|b| !b.enabled || b.gain.abs() < 0.05)
            .unwrap_or(self.selected_band_idx.min(bands.len().saturating_sub(1)));
        if let Some(b) = bands.get_mut(target_idx) {
            b.enabled = true;
            b.filter_type = FilterType::PK;
            b.freq = freq;
            b.gain = -3.0;
            b.q = 3.0;
            self.selected_band_idx = target_idx;
            self.update_peq_bands(bands, None, true, cx);
            self.notify(
                format!(
                    "Band #{} → {} Hz (-3.0 dB, Q 3.0)",
                    target_idx + 1,
                    freq as u32
                ),
                false,
                cx,
            );
        }
    }

    pub fn update_settings_with(
        &mut self,
        f: impl FnOnce(&mut AppSettings),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut next = self.settings.clone();
        f(&mut next);
        match apply_settings_atomic(&self.state, next) {
            Ok(saved) => {
                let theme_changed = saved.theme != self.settings.theme
                    || saved.chrome_material != self.settings.chrome_material;
                self.settings = saved;
                self.enforce_safe_volume_limit(cx);
                if theme_changed {
                    Self::sync_gpui_theme(&self.settings.theme, window, cx);
                    self.backdrop_active = dwm::apply_window_material(
                        window,
                        &self.settings.theme,
                        &self.settings.chrome_material,
                        cx,
                    );
                    self.share_card_dark = Self::is_dark_mode(&self.settings.theme);
                }
                cx.notify();
            }
            Err(e) => self.notify(e, true, cx),
        }
    }

    pub fn open_autoeq_modal(
        &mut self,
        mode: AutoEqModalMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if mode == AutoEqModalMode::Export {
            if let Some(draft) = &self.draft_hw {
                self.autoeq_export_text =
                    storage::export_autoeq_txt(draft.global_gain_db, &draft.bands);
            }
        } else {
            self.autoeq_tab = AutoEqImportTab::Online;
            self.autoeq_search_input
                .update(cx, |s, cx| s.set_value("", window, cx));
            {
                let idx = lock_unpoison(&self.state.autoeq_index);
                self.autoeq_results = autoeq_online::search_entries(&idx, "", 40);
            }
            if self.autoeq_results.is_empty() && !self.autoeq_syncing {
                self.sync_autoeq_online(false, cx);
            }
        }
        self.open_modal(ActiveModal::AutoEq(mode), cx);
    }

    pub fn sync_autoeq_online(&mut self, force: bool, cx: &mut Context<Self>) {
        if self.autoeq_syncing {
            return;
        }
        self.autoeq_syncing = true;
        cx.notify();
        let state = Arc::clone(&self.state);
        let q = self.autoeq_search_input.read(cx).value().to_string();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let (sync_res, entries) =
                        autoeq_online::sync_index(audioflow_core::APP_VERSION, force)?;
                    let hits = autoeq_online::search_entries(&entries, &q, 40);
                    *lock_unpoison(&state.autoeq_index) = entries;
                    Ok::<(Vec<AutoEqIndexEntry>, AutoEqSyncResult), String>((hits, sync_res))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.autoeq_syncing = false;
                match res {
                    Ok((hits, info)) => {
                        this.autoeq_results = hits;
                        this.autoeq_sync_info = Some(info);
                    }
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn refresh_autoeq_search(&mut self, cx: &mut Context<Self>) {
        self.autoeq_search_seq = self.autoeq_search_seq.wrapping_add(1);
        let seq = self.autoeq_search_seq;
        let query = self.autoeq_search_input.read(cx).value().to_string();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.autoeq_search_seq != seq {
                    return;
                }
                let idx = lock_unpoison(&this.state.autoeq_index);
                this.autoeq_results = autoeq_online::search_entries(&idx, &query, 50);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn apply_online_autoeq(&mut self, entry: AutoEqIndexEntry, cx: &mut Context<Self>) {
        let Some(dev) = self.active_device().cloned() else {
            return;
        };
        let band_count = self
            .draft_hw
            .as_ref()
            .map(|h| h.bands.len())
            .filter(|&n| n > 0)
            .or_else(|| dev.capabilities.as_ref().map(|c| c.peq_bands as usize))
            .unwrap_or(10);
        let gain_min = dev
            .capabilities
            .as_ref()
            .map(|c| c.peq_gain_min)
            .unwrap_or(-12.0);
        let gain_max = dev
            .capabilities
            .as_ref()
            .map(|c| c.peq_gain_max)
            .unwrap_or(12.0);

        cx.spawn(async move |this, cx| {
            let path = entry.rel_path.clone();
            let name = entry.name.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    let txt =
                        autoeq_online::fetch_profile_text(&path, audioflow_core::APP_VERSION)?;
                    storage::parse_autoeq_txt(&txt, band_count, gain_min, gain_max)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(parsed) => {
                        this.update_peq_bands(parsed.bands, Some(parsed.preamp_db), true, cx);
                        this.active_modal = ActiveModal::None;
                        this.notify(format!("AutoEQ: {name}"), false, cx);
                    }
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn apply_pasted_autoeq(&mut self, cx: &mut Context<Self>) {
        let raw = self.autoeq_paste_input.read(cx).value().to_string();
        self.apply_autoeq_text_str(&raw, cx);
    }

    pub fn apply_autoeq_text_str(&mut self, raw: &str, cx: &mut Context<Self>) {
        let caps = self.active_device().and_then(|d| d.capabilities.clone());
        let band_count = self
            .draft_hw
            .as_ref()
            .map(|h| h.bands.len())
            .filter(|&n| n > 0)
            .or_else(|| caps.as_ref().map(|c| c.peq_bands as usize))
            .unwrap_or(10);
        let gain_min = caps.as_ref().map(|c| c.peq_gain_min).unwrap_or(-12.0);
        let gain_max = caps.as_ref().map(|c| c.peq_gain_max).unwrap_or(12.0);
        match storage::parse_autoeq_txt(raw, band_count, gain_min, gain_max) {
            Ok(parsed) => {
                self.update_peq_bands(parsed.bands, Some(parsed.preamp_db), true, cx);
                self.active_modal = ActiveModal::None;
                self.notify(t(self.lang(), "toastAutoEqImported"), false, cx);
            }
            Err(e) => self.notify(e, true, cx),
        }
    }

    pub fn run_fr_autofit(&mut self, cx: &mut Context<Self>) {
        if self.fit_measured_csv.trim().is_empty() {
            self.notify("Please pick a measured FR CSV file first", true, cx);
            return;
        }
        let custom_target = self.fit_target_preset == "custom";
        if custom_target && self.fit_target_csv.trim().is_empty() {
            self.notify("Please pick a custom target curve first", true, cx);
            return;
        }
        let caps = self.active_device().and_then(|d| d.capabilities.clone());
        let band_count = self
            .draft_hw
            .as_ref()
            .map(|h| h.bands.len())
            .filter(|&n| n > 0)
            .or_else(|| caps.as_ref().map(|c| c.peq_bands as usize))
            .unwrap_or(10);
        let gain_min = caps.as_ref().map(|c| c.peq_gain_min).unwrap_or(-12.0);
        let gain_max = caps.as_ref().map(|c| c.peq_gain_max).unwrap_or(12.0);
        let q_max = caps.as_ref().and_then(|c| c.peq_q_max).unwrap_or(10.0);
        let allow_shelves = caps.as_ref().is_some_and(|c| {
            c.filter_types.contains(&FilterType::LSQ) || c.filter_types.contains(&FilterType::HSQ)
        });
        let req = EqFitRequest {
            measured_csv: self.fit_measured_csv.clone(),
            measured_label: if self.fit_measured_label.is_empty() {
                None
            } else {
                Some(self.fit_measured_label.clone())
            },
            target_preset: self.fit_target_preset.clone(),
            target_csv: custom_target.then(|| self.fit_target_csv.clone()),
            target_label: custom_target.then(|| {
                if self.fit_target_label.is_empty() {
                    "custom-target".to_string()
                } else {
                    self.fit_target_label.clone()
                }
            }),
            max_bands: band_count.min(32) as u8,
            gain_min,
            gain_max,
            q_max,
            allow_shelves,
            fit_min_hz: Some(20.0),
            fit_max_hz: Some(self.fit_max_hz as f32),
        };

        self.fit_running = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { eq_fit::fit_peq_from_fr(&req) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.fit_running = false;
                match res {
                    Ok(fit) => this.fit_result = Some(fit),
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn refresh_running_processes(&mut self, cx: &mut Context<Self>) {
        let mut procs: Vec<String> = process_watcher::enumerate_running_processes()
            .into_iter()
            .collect();
        procs.sort();
        self.running_processes = procs;
        cx.notify();
    }

    pub fn open_profile_modal(
        &mut self,
        editing: Option<&SceneProfile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.refresh_running_processes(cx);
        if let Some(p) = editing {
            let name = p.name.clone();
            self.profile_name_input
                .update(cx, |s, cx| s.set_value(name, window, cx));
            self.profile_include_format = p.audio_format.is_some();
            self.profile_include_hardware = p.hardware.is_some();
            self.profile_include_volume = p.volume.is_some();
            self.profile_auto_apply = p.auto_apply_on_connect;
            self.profile_refresh_snapshot = false;
            self.profile_processes = p.trigger_processes.clone();
            self.open_modal(
                ActiveModal::Profile {
                    editing_id: Some(p.id.clone()),
                },
                cx,
            );
        } else {
            self.profile_name_input
                .update(cx, |s, cx| s.set_value("", window, cx));
            self.profile_include_format = true;
            self.profile_include_hardware = self.draft_hw.is_some();
            self.profile_include_volume = false;
            self.profile_auto_apply = false;
            self.profile_refresh_snapshot = true;
            self.profile_processes.clear();
            self.open_modal(ActiveModal::Profile { editing_id: None }, cx);
        }
        self.profile_proc_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    pub fn open_share_card_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let default_sub = self
            .active_profile_id
            .as_deref()
            .and_then(|id| self.profiles.iter().find(|p| p.id == id))
            .map(|p| p.name.clone())
            .or_else(|| {
                self.active_device()
                    .and_then(|d| d.capabilities.as_ref())
                    .map(|c| c.driver_name.clone())
            })
            .unwrap_or_else(|| "Parametric EQ".to_string());
        self.share_card_dark = Self::is_dark_mode(&self.settings.theme);
        self.share_preview_img = None;
        self.share_prev_preview_img = None;
        self.share_subtitle_input
            .update(cx, |s, cx| s.set_value(default_sub, window, cx));
        self.open_modal(ActiveModal::ShareCard, cx);
        self.refresh_share_card_preview(cx);
    }

    pub fn refresh_share_card_preview(&mut self, cx: &mut Context<Self>) {
        let Some(dev) = self.active_device().cloned() else {
            return;
        };
        let Some(draft) = self.draft_hw.clone() else {
            return;
        };
        self.share_preview_seq += 1;
        let seq = self.share_preview_seq;
        let sub_raw = self
            .share_subtitle_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let subtitle = if sub_raw.is_empty() {
            dev.capabilities
                .as_ref()
                .map(|c| format!("{} · {}-Band PEQ", c.driver_name, draft.bands.len()))
                .unwrap_or_else(|| format!("{}-Band PEQ", draft.bands.len()))
        } else {
            sub_raw
        };
        let opts = ShareCardOptions {
            device_name: dev.name,
            subtitle,
            preamp_db: draft.global_gain_db,
            bands: draft.bands,
            overlay: self.overlay.clone(),
            view_mode: match self.peq_view_mode {
                PeqViewMode::Response => ShareCardViewMode::Response,
                PeqViewMode::Deviation => ShareCardViewMode::Deviation,
            },
            dark: self.share_card_dark,
        };
        self.share_rendering = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { share_card::render_share_card_png(&opts) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.share_preview_seq == seq {
                    this.share_rendering = false;
                    if let Ok(bytes) = res {
                        if let Ok(decoded) = Image::from_bytes(ImageFormat::Png, bytes)
                            .to_image_data(cx.svg_renderer())
                        {
                            this.share_prev_preview_img = this.share_preview_img.replace(decoded);
                            this.anim.trigger_enter("share-card-fade", 280);
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn import_backup_from_path(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let res = storage::read_text_file_bounded(&path.display().to_string(), 2 * 1024 * 1024)
            .and_then(|txt| storage::parse_backup_json(&txt))
            .and_then(|backup| self.state.import_backup(backup));
        match res {
            Ok(backup) => {
                self.settings = backup.settings;
                self.profiles = backup.profiles;
                self.active_profile_id = None;
                Self::sync_gpui_theme(&self.settings.theme, window, cx);
                self.backdrop_active = dwm::apply_window_material(
                    window,
                    &self.settings.theme,
                    &self.settings.chrome_material,
                    cx,
                );
                self.share_card_dark = Self::is_dark_mode(&self.settings.theme);
                self.enforce_safe_volume_limit(cx);
                self.state.events.emit(CoreEvent::TrayMenuChanged);
                self.notify(t(self.lang(), "toastBackupImported"), false, cx);
            }
            Err(e) => self.notify(e, true, cx),
        }
        cx.notify();
    }

    pub fn save_current_profile(&mut self, editing_id: Option<String>, cx: &mut Context<Self>) {
        let name = self.profile_name_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.notify(t(self.lang(), "profileNamePlaceholder"), true, cx);
            return;
        }
        let dev = self.active_device().cloned();
        let existing = editing_id
            .as_deref()
            .and_then(|id| self.profiles.iter().find(|p| p.id == id).cloned());
        if dev.is_none() && existing.is_none() {
            self.notify("No connected audio device", true, cx);
            return;
        }

        let is_new = editing_id.is_none();
        let id = editing_id.unwrap_or_else(|| {
            format!(
                "prof-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0)
            )
        });
        let active_device_key = dev.as_ref().map(|device| device.device_key.clone());
        let can_snapshot_active = dev.is_some()
            && existing.as_ref().is_none_or(|profile| {
                profile
                    .device_key
                    .as_deref()
                    .is_none_or(|key| Some(key) == active_device_key.as_deref())
            });
        let device_key = if can_snapshot_active {
            active_device_key
        } else {
            existing
                .as_ref()
                .and_then(|profile| profile.device_key.clone())
        };
        let should_refresh = (is_new || self.profile_refresh_snapshot) && can_snapshot_active;
        let audio_format = if should_refresh {
            if self.profile_include_format {
                dev.as_ref().and_then(|device| device.current_format)
            } else {
                None
            }
        } else {
            existing.as_ref().and_then(|profile| profile.audio_format)
        };
        let hardware = if should_refresh {
            if self.profile_include_hardware {
                self.draft_hw.as_ref().map(HardwareSnapshot::from)
            } else {
                None
            }
        } else {
            existing
                .as_ref()
                .and_then(|profile| profile.hardware.clone())
        };
        let volume = if should_refresh {
            if self.profile_include_volume {
                dev.as_ref().map(|device| device.volume)
            } else {
                None
            }
        } else {
            existing.as_ref().and_then(|profile| profile.volume)
        };

        let prof = SceneProfile {
            id: id.clone(),
            name,
            device_key,
            auto_apply_on_connect: self.profile_auto_apply,
            trigger_processes: process_watcher::sanitize_trigger_processes(
                self.profile_processes.clone(),
            ),
            audio_format,
            volume,
            hardware,
        };

        match self.state.save_profile(prof) {
            Ok(profiles) => {
                self.profiles = profiles;
                if can_snapshot_active {
                    self.active_profile_id = Some(id);
                }
                self.active_modal = ActiveModal::None;
                self.state.events.emit(CoreEvent::TrayMenuChanged);
                self.notify(t(self.lang(), "toastProfileSaved"), false, cx);
            }
            Err(e) => self.notify(e, true, cx),
        }
        cx.notify();
    }

    pub fn apply_profile(&mut self, profile_id: String, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let dk = self.active_device().map(|d| d.device_key.clone());
        let state = Arc::clone(&self.state);
        self.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let pid = profile_id.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    let r = state.apply_profile_internal(&pid, dk.as_deref())?;
                    state.notify_manual_profile_apply(&r.device.device_key);
                    state.events.emit(CoreEvent::TrayMenuChanged);
                    Ok::<_, String>(r)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match res {
                    Ok(r) => {
                        let applied_endpoint = r.device.endpoint_id.clone();
                        this.sync_from_core();
                        if this.selected_endpoint_id.as_deref() == Some(applied_endpoint.as_str()) {
                            this.active_profile_id = Some(profile_id);
                            if let Some(hw) = r.device.hardware {
                                this.committed_hw = Some(hw.clone());
                                this.draft_hw = Some(hw);
                            }
                        }
                        this.notify(t(this.lang(), "toastProfileApplied"), false, cx);
                    }
                    Err(e) => this.notify(e, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn delete_profile(&mut self, id: String, cx: &mut Context<Self>) {
        match self.state.delete_profile(&id) {
            Ok(profiles) => {
                self.profiles = profiles;
                if self.active_profile_id.as_deref() == Some(id.as_str()) {
                    self.active_profile_id = None;
                }
                self.active_modal = ActiveModal::None;
                self.state.events.emit(CoreEvent::TrayMenuChanged);
                self.notify(t(self.lang(), "toastProfileDeleted"), false, cx);
            }
            Err(e) => self.notify(e, true, cx),
        }
        cx.notify();
    }

    pub fn copy_share_card_png(&mut self, cx: &mut Context<Self>) {
        if self.share_copying {
            return;
        }
        let Some(dev) = self.active_device().cloned() else {
            return;
        };
        let Some(draft) = self.draft_hw.clone() else {
            return;
        };
        let sub_raw = self
            .share_subtitle_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let subtitle = if sub_raw.is_empty() {
            dev.capabilities
                .as_ref()
                .map(|c| format!("{} · {}-Band PEQ", c.driver_name, draft.bands.len()))
                .unwrap_or_else(|| format!("{}-Band PEQ", draft.bands.len()))
        } else {
            sub_raw
        };
        let opts = ShareCardOptions {
            device_name: dev.name,
            subtitle,
            preamp_db: draft.global_gain_db,
            bands: draft.bands,
            overlay: self.overlay.clone(),
            view_mode: match self.peq_view_mode {
                PeqViewMode::Response => ShareCardViewMode::Response,
                PeqViewMode::Deviation => ShareCardViewMode::Deviation,
            },
            dark: self.share_card_dark,
        };
        self.share_copying = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { share_card::render_share_card_png(&opts) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.share_copying = false;
                match res {
                    Ok(bytes) => {
                        let image = Image::from_bytes(ImageFormat::Png, bytes);
                        cx.write_to_clipboard(ClipboardItem::new_image(&image));
                        this.notify(t(this.lang(), "toastPngCopied"), false, cx);
                    }
                    Err(error) => this.notify(error, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn save_share_card_png(&mut self, cx: &mut Context<Self>) {
        let Some(dev) = self.active_device().cloned() else {
            return;
        };
        let Some(draft) = self.draft_hw.clone() else {
            return;
        };
        let default_name = format!(
            "AudioFlow-{}.png",
            dev.name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                })
                .collect::<String>()
        );
        let sub_raw = self
            .share_subtitle_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let subtitle = if sub_raw.is_empty() {
            dev.capabilities
                .as_ref()
                .map(|c| format!("{} · {}-Band PEQ", c.driver_name, draft.bands.len()))
                .unwrap_or_else(|| format!("{}-Band PEQ", draft.bands.len()))
        } else {
            sub_raw
        };
        let opts = ShareCardOptions {
            device_name: dev.name,
            subtitle,
            preamp_db: draft.global_gain_db,
            bands: draft.bands,
            overlay: self.overlay.clone(),
            view_mode: match self.peq_view_mode {
                PeqViewMode::Response => ShareCardViewMode::Response,
                PeqViewMode::Deviation => ShareCardViewMode::Deviation,
            },
            dark: self.share_card_dark,
        };
        let dialog = rfd::FileDialog::new()
            .add_filter("PNG Image", &["png"])
            .set_file_name(&default_name);
        file_dialog::save_file(cx, dialog, move |this, path, cx| {
            this.share_card_saving = true;
            cx.notify();

            cx.spawn(async move |this, cx| {
                let res = cx
                    .background_executor()
                    .spawn(async move {
                        let bytes = share_card::render_share_card_png(&opts)?;
                        storage::write_bytes_atomic(&path, &bytes)
                            .map_err(|e| format!("Failed to write PNG: {e}"))?;
                        Ok::<String, String>(path.display().to_string())
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.share_card_saving = false;
                    match res {
                        Ok(p) => {
                            this.active_modal = ActiveModal::None;
                            this.notify(format!("Saved PNG: {p}"), false, cx);
                        }
                        Err(e) => this.notify(e, true, cx),
                    }
                    cx.notify();
                });
            })
            .detach();
        });
    }

    pub fn install_soft_eq(&mut self, cx: &mut Context<Self>) {
        if self.state.soft_eq_installing.swap(true, Ordering::SeqCst) {
            return;
        }
        self.state.soft_eq_cancel.store(false, Ordering::SeqCst);
        let state = Arc::clone(&self.state);
        std::thread::spawn(move || {
            let emit = |stage: &str, dl: u64, total: u64, msg: Option<String>| {
                let pct = dl
                    .saturating_mul(100)
                    .checked_div(total)
                    .map(|p| p.min(100) as u8);
                state
                    .events
                    .emit(CoreEvent::SoftEqProgress(SoftEqInstallProgress {
                        stage: stage.into(),
                        downloaded_bytes: dl,
                        total_bytes: total,
                        percent: pct,
                        message: msg,
                    }));
            };
            let res = (|| -> Result<(), String> {
                let dest = soft_eq::temp_installer_path();
                emit("downloading", 0, 0, None);
                let mut last_emit = std::time::Instant::now()
                    .checked_sub(Duration::from_secs(1))
                    .unwrap_or_else(std::time::Instant::now);
                soft_eq::download_installer(&dest, &state.soft_eq_cancel, |dl, tot| {
                    if dl == 0
                        || (tot > 0 && dl >= tot)
                        || last_emit.elapsed() >= Duration::from_millis(120)
                    {
                        last_emit = std::time::Instant::now();
                        emit("downloading", dl, tot, None);
                    }
                })?;
                if state.soft_eq_cancel.load(Ordering::SeqCst) {
                    soft_eq::cleanup_temp_installer(&dest);
                    return Err(soft_eq::DOWNLOAD_CANCELED_ERR.to_string());
                }
                state.complete_soft_eq_install(Some(&dest), true)
            })();
            state.soft_eq_installing.store(false, Ordering::SeqCst);
            state.soft_eq_cancel.store(false, Ordering::SeqCst);
            match res {
                Ok(()) => {
                    emit("done", 0, 0, None);
                }
                Err(e) => {
                    if e == soft_eq::DOWNLOAD_CANCELED_ERR {
                        emit("canceled", 0, 0, None);
                    } else {
                        emit("error", 0, 0, Some(e));
                    }
                }
            }
        });
        cx.notify();
    }

    pub fn install_soft_eq_from_file(&mut self, installer_path: PathBuf, cx: &mut Context<Self>) {
        if self.state.soft_eq_installing.swap(true, Ordering::SeqCst) {
            let text = "Equalizer APO setup is already in progress";
            self.notify(text, true, cx);
            return;
        }
        self.state.soft_eq_cancel.store(false, Ordering::SeqCst);
        let state = Arc::clone(&self.state);
        std::thread::spawn(move || {
            let emit = |stage: &str, message: Option<String>| {
                state
                    .events
                    .emit(CoreEvent::SoftEqProgress(SoftEqInstallProgress {
                        stage: stage.into(),
                        downloaded_bytes: 0,
                        total_bytes: 0,
                        percent: None,
                        message,
                    }));
            };
            let res = soft_eq::validate_pe_installer(&installer_path)
                .and_then(|()| state.complete_soft_eq_install(Some(&installer_path), false));
            state.soft_eq_installing.store(false, Ordering::SeqCst);
            match res {
                Ok(()) => emit("done", None),
                Err(error) => emit("error", Some(error)),
            }
        });
        cx.notify();
    }

    pub fn open_soft_eq_selector(&mut self, cx: &mut Context<Self>) {
        if self.state.soft_eq_installing.swap(true, Ordering::SeqCst) {
            let text = "Equalizer APO setup is already in progress";
            self.notify(text, true, cx);
            return;
        }
        let state = Arc::clone(&self.state);
        std::thread::spawn(move || {
            let res = state.launch_soft_eq_selector();
            state.soft_eq_installing.store(false, Ordering::SeqCst);
            match res {
                Ok(()) => state
                    .events
                    .emit(CoreEvent::SoftEqProgress(SoftEqInstallProgress {
                        stage: "done".into(),
                        downloaded_bytes: 0,
                        total_bytes: 0,
                        percent: None,
                        message: None,
                    })),
                Err(error) => state
                    .events
                    .emit(CoreEvent::SoftEqProgress(SoftEqInstallProgress {
                        stage: "error".into(),
                        downloaded_bytes: 0,
                        total_bytes: 0,
                        percent: None,
                        message: Some(error),
                    })),
            }
        });
        cx.notify();
    }

    pub fn check_updates_now(&mut self, cx: &mut Context<Self>) {
        if self.checking_updates {
            return;
        }
        self.checking_updates = true;
        self.anim.trigger_refresh_spin();
        self.notify(t(self.lang(), "aboutCheckingUpdate"), false, cx);

        let state = Arc::clone(&self.state);
        let channel = self.settings.update_channel.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let r = updater::check_for_updates(audioflow_core::APP_VERSION, &channel)?;
                    *lock_unpoison(&state.latest_update) = Some(r.clone());
                    Ok::<UpdateCheckResult, String>(r)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.checking_updates = false;
                match res {
                    Ok(r) => {
                        let msg = if r.has_update {
                            format!(
                                "{} v{}",
                                t(this.lang(), "aboutUpdateAvailable"),
                                r.latest_version
                            )
                        } else {
                            format!(
                                "{} (v{})",
                                t(this.lang(), "aboutUpToDate"),
                                audioflow_core::APP_VERSION
                            )
                        };
                        this.latest_update = Some(r);
                        this.notify(msg, false, cx);
                    }
                    Err(e) => {
                        this.notify(
                            format!("{}: {e}", t(this.lang(), "aboutUpdateFailed")),
                            true,
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn download_and_install_update(&mut self, cx: &mut Context<Self>) {
        let Some(upd) = self.latest_update.clone() else {
            return;
        };
        let Some(url) = upd.asset_url else {
            return;
        };
        if self.state.app_updating.swap(true, Ordering::SeqCst) {
            return;
        }
        let state = Arc::clone(&self.state);
        let allow_quit = Arc::clone(&self.allow_quit);
        let sha_url = upd.checksum_url;
        let asset = upd
            .asset_name
            .unwrap_or_else(|| "AudioFlow-setup.exe".into());
        cx.spawn(async move |this, cx| {
            let state_for_task = Arc::clone(&state);
            let res = cx
                .background_executor()
                .spawn(async move {
                    let emit = |stage: &str, dl: u64, total: u64, msg: Option<String>| {
                        let pct = dl
                            .saturating_mul(100)
                            .checked_div(total)
                            .map(|p| p.min(100) as u8);
                        state_for_task
                            .events
                            .emit(CoreEvent::UpdateProgress(AppUpdateProgress {
                                stage: stage.into(),
                                downloaded_bytes: dl,
                                total_bytes: total,
                                percent: pct,
                                message: msg,
                            }));
                    };
                    let res = (|| -> Result<(), String> {
                        let dest = updater::update_temp_path(&asset);
                        emit("downloading", 0, 0, None);
                        let mut last_emit = std::time::Instant::now()
                            .checked_sub(Duration::from_secs(1))
                            .unwrap_or_else(std::time::Instant::now);
                        updater::download_update_installer(
                            &url,
                            &dest,
                            audioflow_core::APP_VERSION,
                            |dl, tot| {
                                if dl == 0
                                    || (tot > 0 && dl >= tot)
                                    || last_emit.elapsed() >= Duration::from_millis(120)
                                {
                                    last_emit = std::time::Instant::now();
                                    emit("downloading", dl, tot, None);
                                }
                            },
                        )?;
                        updater::verify_update_checksum(
                            &dest,
                            &asset,
                            sha_url.as_deref(),
                            audioflow_core::APP_VERSION,
                        )?;
                        emit("launching", 0, 0, None);
                        updater::launch_update_installer(&dest)?;
                        Ok(())
                    })();
                    if let Err(ref error) = res {
                        emit("error", 0, 0, Some(error.clone()));
                    }
                    res
                })
                .await;
            let succeeded = res.is_ok();
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(()) => {
                        this.notify(
                            "Update installer launched. AudioFlow will close to finish installing.",
                            false,
                            cx,
                        );
                    }
                    Err(error) => {
                        this.state.app_updating.store(false, Ordering::SeqCst);
                        this.notify(error, true, cx);
                    }
                }
                cx.notify();
            });
            if succeeded {
                cx.background_executor()
                    .timer(Duration::from_millis(450))
                    .await;
                allow_quit.store(true, Ordering::Release);
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.notify();
    }

    pub fn navigate_to(&mut self, page: ActivePage, cx: &mut Context<Self>) {
        if self.active_page != page {
            self.close_all_popovers(cx);
            if page != ActivePage::Peq {
                self.test_tone.stop();
            }
            if page == ActivePage::Settings {
                self.refresh_diagnostics();
            }
            self.active_page = page;
            cx.notify();
        }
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
        let pal = self.palette();
        let overlay_open =
            self.any_popover_open() || !matches!(self.active_modal, ActiveModal::None);
        if overlay_open && self.overlay_blur_snapshot.is_none() {
            self.overlay_blur_snapshot =
                backdrop_blur::capture_window_client_blur(window, pal.dark, cx);
        } else if !overlay_open && self.overlay_blur_snapshot.is_some() {
            self.overlay_blur_snapshot = None;
        }
        if self.toast.is_some() && self.toast_blur_snapshot.is_none() {
            self.toast_blur_snapshot =
                backdrop_blur::capture_window_client_blur(window, pal.dark, cx);
        } else if self.toast.is_none() && self.toast_blur_snapshot.is_some() {
            self.toast_blur_snapshot = None;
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
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if !this.splash_done {
                    return;
                }
                let peq_locked = this
                    .active_device()
                    .and_then(|d| d.capabilities.as_ref())
                    .is_some_and(|c| c.has_peq_toggle)
                    && this.draft_hw.as_ref().is_some_and(|h| !h.peq_enabled);
                if this.active_page == ActivePage::Peq && !peq_locked && ev.keystroke.modifiers.control {
                    match ev.keystroke.key.as_str() {
                        "z" => this.peq_undo(cx),
                        "y" => this.peq_redo(cx),
                        _ => {}
                    }
                }
                if ev.keystroke.key == "escape" {
                    if this.editing_band_cell.is_some() {
                        this.cancel_band_cell_edit(cx);
                    } else if !matches!(this.active_modal, ActiveModal::None) {
                        this.active_modal = ActiveModal::None;
                    } else if this.any_popover_open() {
                        this.close_all_popovers(cx);
                    } else if this.active_page == ActivePage::Settings {
                        this.navigate_to(ActivePage::Device, cx);
                    }
                    cx.notify();
                }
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
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.close_all_popovers(cx);
                            }),
                        )
                        .on_mouse_up(MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        }),
                )
                .with_priority(1),
            );
        }

        if let Some(modal_el) = modals::render_active_modal(self, &pal, window, cx) {
            root = root.child(modal_el);
        }

        if let Some(toast) = &self.toast {
            let tp = self.anim.enter_progress("toast-enter").clamp(0.0, 1.0);
            if tp > 0.005 {
                let offset_y = (1.0 - tp) * 14.0;
                let (glaze, fallback_bg, border, fg) = if toast.is_error {
                    let err_glaze: Hsla = if pal.dark {
                        rgba(0x2d1519c4).into()
                    } else {
                        rgba(0xfff1f2d6).into()
                    };
                    let err_fallback: Hsla = if pal.dark {
                        rgb(0x2d1519).into()
                    } else {
                        rgb(0xfff1f2).into()
                    };
                    (err_glaze, err_fallback, pal.danger, pal.danger)
                } else {
                    let solid_fallback: Hsla = if pal.dark {
                        rgb(0x1d212b).into()
                    } else {
                        rgb(0xffffff).into()
                    };
                    (
                        pal.popover_bg,
                        solid_fallback,
                        pal.border_strong,
                        pal.text_primary,
                    )
                };
                let toast_blur = self.toast_blur_snapshot.clone();
                let toast_el = div()
                    .absolute()
                    .bottom(px(18.0 - offset_y))
                    .right(px(22.0))
                    .max_w(px(440.0))
                    .rounded(px(crate::theme::RADIUS_POPOVER))
                    .overflow_hidden()
                    .when(toast_blur.is_none(), |el| el.bg(fallback_bg))
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .when(tp < 0.999, |el| el.opacity(tp))
                    .when_some(toast_blur, |el, snapshot| {
                        el.child(
                            div().absolute().inset_0().child(
                                canvas(
                                    |bounds, _, _| bounds,
                                    move |toast_bounds, _, window, _| {
                                        let r = px(crate::theme::RADIUS_POPOVER);
                                        let radii = Corners::all(r);
                                        let viewport =
                                            Bounds::new(Point::default(), window.viewport_size());
                                        let img_bounds =
                                            backdrop_blur::padded_image_bounds(viewport, &snapshot);
                                        let _ = window.paint_image(
                                            toast_bounds,
                                            img_bounds,
                                            radii,
                                            snapshot.clone(),
                                            0,
                                            false,
                                        );
                                        window.paint_quad(
                                            fill(toast_bounds, glaze).corner_radii(r),
                                        );
                                    },
                                )
                                .size_full(),
                            ),
                        )
                    })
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

        if !self.splash_done {
            let (overlay_opacity, icon_opacity) = self.splash_opacities();
            let icon = backdrop_blur::app_icon_image(cx).map(|icon_img| {
                div()
                    .w(px(108.0))
                    .h(px(108.0))
                    .rounded(px(26.0))
                    .overflow_hidden()
                    .shadow_lg()
                    .child(
                        canvas(
                            |bounds, _, _| bounds,
                            move |bounds, _, window, _| {
                                let _ = window.paint_image(
                                    bounds,
                                    bounds,
                                    Corners::all(px(26.0)),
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
                .bg(pal.bg_canvas.opacity(overlay_opacity))
                .flex()
                .items_center()
                .justify_center()
                .when_some(icon, |el, icon| el.child(icon));
            root = root.child(deferred(splash).with_priority(100));
        }

        if self.anim.has_active() {
            window.request_animation_frame();
        }

        root
    }
}

#[cfg(test)]
mod tests {
    use super::{revert_hw_patch_fields, sync_hw_non_peq_fields, SettingsSection};
    use audioflow_core::model::{
        DacFilter, GainMode, HardwareControlsPatch, HardwareState,
    };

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
    fn settings_search_matches_sections_by_terms() {
        assert!(SettingsSection::Audio.matches_query("safe volume", "en-US"));
        assert!(SettingsSection::Appearance.matches_query("bento theme", "en-US"));
        assert!(SettingsSection::Backup.matches_query("restore", "en-US"));
        assert!(SettingsSection::Audio.matches_query("音量", "zh-CN"));
        assert!(!SettingsSection::Tray.matches_query("diagnostics", "en-US"));
        assert!(SettingsSection::Updates.matches_query("", "en-US"));
    }
}
