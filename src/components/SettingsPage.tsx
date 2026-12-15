import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react';
import {
  Activity,
  AlertTriangle,
  ArrowLeft,
  Bookmark,
  Check,
  Code2,
  Copy,
  Cpu,
  Database,
  Download,
  ExternalLink,
  FolderOpen,
  GitBranch,
  Headphones,
  History,
  Info,
  Palette,
  Pencil,
  RefreshCw,
  RotateCcw,
  Search,
  Shield,
  Sliders,
  SlidersHorizontal,
  Star,
  Trash2,
  Upload,
  Wrench,
  X,
  Zap,
} from 'lucide-react';
import appIcon from '../assets/icon.png';
import {
  formatSearchResultCount,
  isChineseLang,
  LANGUAGE_OPTIONS,
  t,
  type I18nKey,
  type Lang,
} from '../i18n';
import { formatAudioFormat, formatProfileTooltip } from '../lib/hardware';
import { ipc } from '../lib/ipc';
import type {
  AppDiagnostics,
  AppSettings,
  AppUpdateProgress,
  SceneProfile,
  SoftEqEngineStatus,
  SoftEqInstallProgress,
  UnifiedDevice,
  UpdateCheckResult,
} from '../types';
import { RangeSlider } from './RangeSlider';
import { ScrollArea } from './ScrollArea';
import { SegmentedControl } from './SegmentedControl';

export type SettingsSectionId =
  | 'appearance'
  | 'general'
  | 'audio'
  | 'data'
  | 'diagnostics'
  | 'about';

interface SettingsPageProps {
  settings: AppSettings;
  devices: UnifiedDevice[];
  profiles: SceneProfile[];
  busy: boolean;
  onBack: () => void;
  onUpdateSettings: (patch: Partial<AppSettings>) => void;
  onEditProfile: (profile: SceneProfile) => void;
  onDeleteProfile: (profile: SceneProfile) => void;
  onExportBackup: () => void;
  onImportBackup: () => void;
  onOpenDataDir: () => void;
  onRequestResetSettings: () => void;
  onRescanDevices: () => Promise<void>;
  onNotify: (msg: string) => void;
  softEqProgress: SoftEqInstallProgress | null;
  onInstallSoftEq: () => void;
  onCancelSoftEqInstall: () => void;
  onInstallSoftEqFromFile: () => void;
  onOpenSoftEqSelector: () => void;
  onOpenSoftEqConfigDir: () => void;
  onOpenSoftEqDownloadPage: () => void;
  updateInfo: UpdateCheckResult | null;
  checkingUpdate: boolean;
  updateProgress: AppUpdateProgress | null;
  onCheckForUpdates: (channel?: 'stable' | 'prerelease') => void;
  onDownloadAndInstallUpdate: () => void;
  onOpenExternalUrl: (url: string) => void;
}

interface SearchableSettingItem {
  id: string;
  section: SettingsSectionId;
  groupKey: I18nKey;
  titleKey: I18nKey;
  descKey?: I18nKey;
  keywords: string;
  render: () => ReactNode;
}

const SECTIONS: {
  id: SettingsSectionId;
  labelKey: I18nKey;
  descKey: I18nKey;
  icon: typeof Palette;
}[] = [
  { id: 'appearance', labelKey: 'secAppearance', descKey: 'secAppearanceDesc', icon: Palette },
  { id: 'general', labelKey: 'secGeneral', descKey: 'secGeneralDesc', icon: SlidersHorizontal },
  { id: 'audio', labelKey: 'secAudio', descKey: 'secAudioDesc', icon: Headphones },
  { id: 'data', labelKey: 'secData', descKey: 'secDataDesc', icon: Database },
  { id: 'diagnostics', labelKey: 'secDiagnostics', descKey: 'secDiagnosticsDesc', icon: Activity },
  { id: 'about', labelKey: 'secAbout', descKey: 'secAboutDesc', icon: Info },
];

export function SettingsPage({
  settings,
  devices,
  profiles,
  busy,
  onBack,
  onUpdateSettings,
  onEditProfile,
  onDeleteProfile,
  onExportBackup,
  onImportBackup,
  onOpenDataDir,
  onRequestResetSettings,
  onRescanDevices,
  onNotify,
  softEqProgress,
  onInstallSoftEq,
  onCancelSoftEqInstall,
  onInstallSoftEqFromFile,
  onOpenSoftEqSelector,
  onOpenSoftEqConfigDir,
  onOpenSoftEqDownloadPage,
  updateInfo,
  checkingUpdate,
  updateProgress,
  onCheckForUpdates,
  onDownloadAndInstallUpdate,
  onOpenExternalUrl,
}: SettingsPageProps) {
  const lang: Lang = settings.language;
  const [activeSection, setActiveSection] = useState<SettingsSectionId>('appearance');
  const [searchQuery, setSearchQuery] = useState('');
  const [diagnostics, setDiagnostics] = useState<AppDiagnostics | null>(null);
  const [softEqEngine, setSoftEqEngine] = useState<SoftEqEngineStatus | null>(null);
  const [copiedDiag, setCopiedDiag] = useState(false);
  const [safeVolDraft, setSafeVolDraft] = useState(settings.safeVolumeLimitPercent);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const copiedTimerRef = useRef<number | null>(null);

  useEffect(() => {
    setSafeVolDraft(settings.safeVolumeLimitPercent);
  }, [settings.safeVolumeLimitPercent]);

  useEffect(
    () => () => {
      if (copiedTimerRef.current !== null) window.clearTimeout(copiedTimerRef.current);
    },
    [],
  );

  const loadDiagnostics = () => {
    ipc.getDiagnostics().then(setDiagnostics).catch(() => {});
    ipc.getSoftEqStatus().then(setSoftEqEngine).catch(() => {});
  };

  // Structural signature so volume/mute ticks never trigger redundant backend diagnostic IPCs
  const deviceDiagSignature = useMemo(
    () =>
      devices
        .map(
          (d) =>
            `${d.endpointId}:${d.capabilities?.driverId ?? ''}:${d.softEqStatus?.endpointEnabled ? 1 : 0}`,
        )
        .join('|'),
    [devices],
  );

  // Only refresh diagnostics on terminal Soft EQ stages (avoid firing IPC on every download tick)
  const softEqTerminalStage =
    softEqProgress?.stage === 'done' ||
    softEqProgress?.stage === 'error' ||
    softEqProgress?.stage === 'canceled'
      ? softEqProgress.stage
      : null;

  useEffect(() => {
    loadDiagnostics();
  }, [deviceDiagSignature, softEqTerminalStage]);

  // Global Escape returns to device view (unless user is inside search box or an open modal)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      if (e.isComposing || e.keyCode === 229) return;
      if (document.querySelector('dialog[open]')) return;
      if (document.activeElement === searchInputRef.current && searchQuery) {
        return;
      }
      e.preventDefault();
      onBack();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [onBack, searchQuery]);

  const deviceNameByKey = useMemo(() => {
    const map = new Map<string, string>();
    for (const d of devices) map.set(d.deviceKey, d.name);
    return map;
  }, [devices]);

  const handleCopyDiagnostics = async () => {
    const diag = diagnostics ?? (await ipc.getDiagnostics().catch(() => null));
    if (!diag) return;
    const lines: string[] = [
      `AudioFlow v${diag.appVersion}`,
      `DataDir: ${diag.dataDir}`,
      `SingleInstance: ${diag.singleInstanceActive}`,
      `Devices (${diag.devices.length}):`,
      ...diag.devices.map((d) => {
        const vidPid =
          d.vid !== null && d.pid !== null
            ? `${d.vid.toString(16).toUpperCase().padStart(4, '0')}:${d.pid.toString(16).toUpperCase().padStart(4, '0')}`
            : '-';
        const fmt = d.currentFormat ? formatAudioFormat(d.currentFormat, ' / ') : '-';
        const drv = d.capabilities
          ? `${d.capabilities.driverName} (${d.capabilities.schemeLabel ?? d.capabilities.driverId})`
          : 'Windows Universal';
        const fw = d.hardware?.firmwareVersion ?? '-';
        return `  - ${d.name} | default=${d.isDefault} | drv=${drv} | id=${vidPid} | fw=${fw} | fmt=${fmt}`;
      }),
      ...(diag.recentLogs && diag.recentLogs.length > 0
        ? [`Recent Logs (${diag.recentLogs.length}):`, ...diag.recentLogs.map((l) => `  ${l}`)]
        : []),
    ];
    try {
      await navigator.clipboard.writeText(lines.join('\n'));
      setCopiedDiag(true);
      onNotify(t(lang, 'toastDiagCopied'));
      if (copiedTimerRef.current !== null) window.clearTimeout(copiedTimerRef.current);
      copiedTimerRef.current = window.setTimeout(() => {
        copiedTimerRef.current = null;
        setCopiedDiag(false);
      }, 1800);
    } catch {
      // ignore clipboard errors
    }
  };

  const renderSwitchRow = (
    titleKey: I18nKey,
    descKey: I18nKey | null,
    checked: boolean,
    onChange: (checked: boolean) => void,
  ) => (
    <label className="setting-row is-clickable">
      <div className="setting-text">
        <div className="setting-title">{t(lang, titleKey)}</div>
        {descKey && <div className="setting-desc">{t(lang, descKey)}</div>}
      </div>
      <input
        type="checkbox"
        role="switch"
        className="af-switch"
        checked={checked}
        onChange={(e) => onChange(e.target.checked)}
      />
    </label>
  );

  const searchableItems: SearchableSettingItem[] = [
    // Appearance
    {
      id: 'theme',
      section: 'appearance',
      groupKey: 'groupVisual',
      titleKey: 'themeLabel',
      descKey: 'themeDesc',
      keywords: 'theme dark light system 主题 深色 浅色 暗黑 外观',
      render: () => (
        <div className="setting-row">
          <div className="setting-text">
            <div className="setting-title">{t(lang, 'themeLabel')}</div>
          </div>
          <SegmentedControl
            ariaLabel={t(lang, 'themeLabel')}
            value={settings.theme}
            options={[
              { value: 'system', label: t(lang, 'themeSystem') },
              { value: 'light', label: t(lang, 'themeLight') },
              { value: 'dark', label: t(lang, 'themeDark') },
            ]}
            onChange={(theme) => onUpdateSettings({ theme })}
          />
        </div>
      ),
    },
    {
      id: 'dashboard-layout',
      section: 'appearance',
      groupKey: 'groupVisual',
      titleKey: 'dashboardLayoutLabel',
      descKey: 'dashboardLayoutDesc',
      keywords: 'layout style bento card immersive hero 布局 样式 卡片 沉浸 视图',
      render: () => (
        <div className="setting-row">
          <div className="setting-text">
            <div className="setting-title">{t(lang, 'dashboardLayoutLabel')}</div>
          </div>
          <SegmentedControl
            ariaLabel={t(lang, 'dashboardLayoutLabel')}
            value={settings.dashboardLayout}
            options={[
              { value: 'immersive', label: t(lang, 'dashboardLayoutImmersive') },
              { value: 'bento', label: t(lang, 'dashboardLayoutBento') },
            ]}
            onChange={(dashboardLayout) => onUpdateSettings({ dashboardLayout })}
          />
        </div>
      ),
    },
    {
      id: 'chrome-material',
      section: 'appearance',
      groupKey: 'groupVisual',
      titleKey: 'chromeMaterialLabel',
      descKey: 'chromeMaterialDesc',
      keywords: 'mica acrylic tabbed material glass blur titlebar sidebar 材质 云母 亚克力 透明 毛玻璃 标题栏 侧边栏',
      render: () => (
        <div className="setting-row">
          <div className="setting-text">
            <div className="setting-title">{t(lang, 'chromeMaterialLabel')}</div>
            <div className="setting-desc">{t(lang, 'chromeMaterialDesc')}</div>
          </div>
          <SegmentedControl
            ariaLabel={t(lang, 'chromeMaterialLabel')}
            value={settings.chromeMaterial}
            options={[
              { value: 'none', label: t(lang, 'chromeMaterialNone') },
              { value: 'mica', label: t(lang, 'chromeMaterialMica') },
              { value: 'tabbed', label: t(lang, 'chromeMaterialTabbed') },
              { value: 'acrylic', label: t(lang, 'chromeMaterialAcrylic') },
            ]}
            onChange={(chromeMaterial) => onUpdateSettings({ chromeMaterial })}
          />
        </div>
      ),
    },
    {
      id: 'language',
      section: 'appearance',
      groupKey: 'groupVisual',
      titleKey: 'langLabel',
      descKey: 'langDesc',
      keywords:
        'language english chinese traditional japanese korean german french spanish 语言 简体 繁体 繁體 英文 日语 韩语 德语 法语 西班牙语 日本語 한국어 deutsch français español',
      render: () => (
        <div className="setting-row">
          <div className="setting-text">
            <div className="setting-title">{t(lang, 'langLabel')}</div>
          </div>
          <select
            className="af-select settings-lang-select"
            aria-label={t(lang, 'langLabel')}
            value={settings.language}
            onChange={(e) => onUpdateSettings({ language: e.target.value as Lang })}
          >
            {LANGUAGE_OPTIONS.map((opt) => (
              <option key={opt.value} value={opt.value}>
                {opt.label}
              </option>
            ))}
          </select>
        </div>
      ),
    },
    {
      id: 'show-sys-badge',
      section: 'appearance',
      groupKey: 'groupSidebarWindow',
      titleKey: 'showSysBadgeLabel',
      descKey: 'showSysBadgeDesc',
      keywords: 'system audio badge tag sidebar 系统音频 标签 侧边栏',
      render: () =>
        renderSwitchRow('showSysBadgeLabel', null, settings.showSystemAudioBadge, (v) =>
          onUpdateSettings({ showSystemAudioBadge: v }),
        ),
    },
    {
      id: 'hide-non-hw',
      section: 'appearance',
      groupKey: 'groupSidebarWindow',
      titleKey: 'hideNonHwLabel',
      descKey: 'hideNonHwDesc',
      keywords: 'hide filter hardware dac only sidebar 仅显示 隐藏 声卡 解码耳放',
      render: () =>
        renderSwitchRow('hideNonHwLabel', null, settings.hideNonHardwareDevices, (v) =>
          onUpdateSettings({ hideNonHardwareDevices: v }),
        ),
    },
    {
      id: 'remember-bounds',
      section: 'appearance',
      groupKey: 'groupSidebarWindow',
      titleKey: 'rememberBoundsLabel',
      descKey: 'rememberBoundsDesc',
      keywords: 'window size position bounds memory 窗口 大小 位置 记住',
      render: () =>
        renderSwitchRow('rememberBoundsLabel', null, settings.rememberWindowBounds, (v) =>
          onUpdateSettings({ rememberWindowBounds: v }),
        ),
    },
    {
      id: 'start-pin',
      section: 'appearance',
      groupKey: 'groupSidebarWindow',
      titleKey: 'startPinLabel',
      descKey: 'startPinDesc',
      keywords: 'always on top pin window startup 置顶 窗口',
      render: () =>
        renderSwitchRow('startPinLabel', null, settings.startAlwaysOnTop, (v) =>
          onUpdateSettings({ startAlwaysOnTop: v }),
        ),
    },
    {
      id: 'dash-show-format',
      section: 'appearance',
      groupKey: 'groupDashboardDisplay',
      titleKey: 'dashShowFormatLabel',
      keywords: 'dashboard hide show format sample rate bit depth pcm 主界面 隐藏 显示 采样率 位深',
      render: () =>
        renderSwitchRow('dashShowFormatLabel', null, settings.dashboardShowFormat, (v) =>
          onUpdateSettings({ dashboardShowFormat: v }),
        ),
    },
    {
      id: 'dash-show-amp',
      section: 'appearance',
      groupKey: 'groupDashboardDisplay',
      titleKey: 'dashShowAmpLabel',
      keywords: 'dashboard hide show gain amp led dre depop global gain 主界面 隐藏 显示 推力 功放 指示灯 增益',
      render: () =>
        renderSwitchRow('dashShowAmpLabel', null, settings.dashboardShowAmp, (v) =>
          onUpdateSettings({ dashboardShowAmp: v }),
        ),
    },
    {
      id: 'dash-show-filter',
      section: 'appearance',
      groupKey: 'groupDashboardDisplay',
      titleKey: 'dashShowFilterLabel',
      keywords: 'dashboard hide show dac digital filter 主界面 隐藏 显示 数字滤波',
      render: () =>
        renderSwitchRow('dashShowFilterLabel', null, settings.dashboardShowDacFilter, (v) =>
          onUpdateSettings({ dashboardShowDacFilter: v }),
        ),
    },
    {
      id: 'dash-show-balance',
      section: 'appearance',
      groupKey: 'groupDashboardDisplay',
      titleKey: 'dashShowBalanceLabel',
      keywords: 'dashboard hide show channel balance left right 主界面 隐藏 显示 左右 声道 平衡',
      render: () =>
        renderSwitchRow('dashShowBalanceLabel', null, settings.dashboardShowBalance, (v) =>
          onUpdateSettings({ dashboardShowBalance: v }),
        ),
    },
    {
      id: 'dash-show-mic',
      section: 'appearance',
      groupKey: 'groupDashboardDisplay',
      titleKey: 'dashShowMicLabel',
      keywords: 'dashboard hide show mic microphone gain 主界面 隐藏 显示 麦克风 增益',
      render: () =>
        renderSwitchRow('dashShowMicLabel', null, settings.dashboardShowMicGain, (v) =>
          onUpdateSettings({ dashboardShowMicGain: v }),
        ),
    },
    {
      id: 'dash-show-peq',
      section: 'appearance',
      groupKey: 'groupDashboardDisplay',
      titleKey: 'dashShowPeqLabel',
      keywords: 'dashboard hide show peq eq equalizer 主界面 隐藏 显示 均衡器 调音',
      render: () =>
        renderSwitchRow('dashShowPeqLabel', null, settings.dashboardShowPeq, (v) =>
          onUpdateSettings({ dashboardShowPeq: v }),
        ),
    },

    // General & Tray
    {
      id: 'autostart',
      section: 'general',
      groupKey: 'groupStartup',
      titleKey: 'autostartLabel',
      descKey: 'autostartDesc',
      keywords: 'autostart startup boot windows login 开机 自启 启动',
      render: () =>
        renderSwitchRow('autostartLabel', null, settings.autostart, (v) =>
          onUpdateSettings({ autostart: v }),
        ),
    },
    {
      id: 'start-to-tray',
      section: 'general',
      groupKey: 'groupStartup',
      titleKey: 'startToTrayLabel',
      descKey: 'startToTrayDesc',
      keywords: 'silent minimized tray launch 静默 最小化 托盘 启动',
      render: () =>
        renderSwitchRow('startToTrayLabel', null, settings.startToTray, (v) =>
          onUpdateSettings({ startToTray: v }),
        ),
    },
    {
      id: 'close-action',
      section: 'general',
      groupKey: 'groupStartup',
      titleKey: 'closeActionLabel',
      descKey: 'closeActionDesc',
      keywords: 'close exit quit tray minimize 关闭 退出 最小化 托盘',
      render: () => (
        <div className="setting-row">
          <div className="setting-text">
            <div className="setting-title">{t(lang, 'closeActionLabel')}</div>
          </div>
          <SegmentedControl
            ariaLabel={t(lang, 'closeActionLabel')}
            value={settings.closeToTray ? 'tray' : 'exit'}
            options={[
              { value: 'tray', label: t(lang, 'closeActionTray') },
              { value: 'exit', label: t(lang, 'closeActionExit') },
            ]}
            onChange={(v) => onUpdateSettings({ closeToTray: v === 'tray' })}
          />
        </div>
      ),
    },
    {
      id: 'tray-profiles',
      section: 'general',
      groupKey: 'groupTrayMenu',
      titleKey: 'trayProfilesLabel',
      descKey: 'trayProfilesDesc',
      keywords: 'tray menu profiles 托盘 菜单 预设',
      render: () =>
        renderSwitchRow('trayProfilesLabel', null, settings.trayShowProfiles, (v) =>
          onUpdateSettings({ trayShowProfiles: v }),
        ),
    },
    {
      id: 'tray-gain',
      section: 'general',
      groupKey: 'groupTrayMenu',
      titleKey: 'trayGainLabel',
      descKey: 'trayGainDesc',
      keywords: 'tray menu gain high low 托盘 菜单 增益 推力',
      render: () =>
        renderSwitchRow('trayGainLabel', null, settings.trayShowGain, (v) =>
          onUpdateSettings({ trayShowGain: v }),
        ),
    },
    {
      id: 'tray-led',
      section: 'general',
      groupKey: 'groupTrayMenu',
      titleKey: 'trayLedLabel',
      descKey: 'trayLedDesc',
      keywords: 'tray menu led indicator light 托盘 菜单 指示灯 灯光',
      render: () =>
        renderSwitchRow('trayLedLabel', null, settings.trayShowLed, (v) =>
          onUpdateSettings({ trayShowLed: v }),
        ),
    },
    {
      id: 'tray-formats',
      section: 'general',
      groupKey: 'groupTrayMenu',
      titleKey: 'trayFormatsLabel',
      descKey: 'trayFormatsDesc',
      keywords: 'tray menu sample rate bit depth pcm 托盘 菜单 采样率 位深',
      render: () =>
        renderSwitchRow('trayFormatsLabel', null, settings.trayShowFormats, (v) =>
          onUpdateSettings({ trayShowFormats: v }),
        ),
    },

    // Audio & Hardware
    {
      id: 'auto-apply',
      section: 'audio',
      groupKey: 'groupPlugAutomation',
      titleKey: 'autoApplyLabel',
      descKey: 'autoApplyDesc',
      keywords: 'plug hotplug auto apply profile preset 插入 自动 应用 预设',
      render: () =>
        renderSwitchRow('autoApplyLabel', null, settings.autoApplyOnConnect, (v) =>
          onUpdateSettings({ autoApplyOnConnect: v }),
        ),
    },
    {
      id: 'auto-switch-by-process',
      section: 'audio',
      groupKey: 'groupPlugAutomation',
      titleKey: 'autoSwitchProcessLabel',
      keywords: 'process app game auto switch restore eq profile exe 进程 应用 游戏 自动 切换 恢复 预设',
      render: () =>
        renderSwitchRow('autoSwitchProcessLabel', null, settings.autoSwitchByProcess, (v) =>
          onUpdateSettings({ autoSwitchByProcess: v }),
        ),
    },
    {
      id: 'auto-default-dac',
      section: 'audio',
      groupKey: 'groupPlugAutomation',
      titleKey: 'autoDefaultDacLabel',
      descKey: 'autoDefaultDacDesc',
      keywords: 'plug default output device dac switch 自动 切换 输出设备 小尾巴',
      render: () =>
        renderSwitchRow(
          'autoDefaultDacLabel',
          null,
          settings.autoSwitchDefaultOnDacConnect,
          (v) => onUpdateSettings({ autoSwitchDefaultOnDacConnect: v }),
        ),
    },
    {
      id: 'auto-preamp',
      section: 'audio',
      groupKey: 'groupPeqSafety',
      titleKey: 'autoPreampDefLabel',
      descKey: 'autoPreampDefDesc',
      keywords: 'preamp clipping eq auto 前级 防削波 均衡器',
      render: () =>
        renderSwitchRow('autoPreampDefLabel', 'autoPreampDefDesc', settings.autoPreampDefault, (v) =>
          onUpdateSettings({ autoPreampDefault: v }),
        ),
    },
    {
      id: 'peq-live-preview',
      section: 'audio',
      groupKey: 'groupPeqSafety',
      titleKey: 'peqLivePreviewLabel',
      descKey: 'peqLivePreviewDesc',
      keywords: 'peq eq ram live preview drag 实时 预览 拖动 均衡器',
      render: () =>
        renderSwitchRow(
          'peqLivePreviewLabel',
          'peqLivePreviewDesc',
          settings.peqLiveRamPreview,
          (v) => onUpdateSettings({ peqLiveRamPreview: v }),
        ),
    },
    {
      id: 'safe-volume',
      section: 'audio',
      groupKey: 'groupPeqSafety',
      titleKey: 'safeVolLabel',
      descKey: 'safeVolDesc',
      keywords: 'safe volume limit cap protection ear 防炸耳 安全 音量 上限 保护',
      render: () => (
        <div className="setting-stack">
          <label className="setting-row is-clickable">
            <div className="setting-text">
              <div className="setting-title">
                <Shield size={14} aria-hidden="true" style={{ color: 'var(--accent)' }} />
                <span>{t(lang, 'safeVolLabel')}</span>
              </div>
              <div className="setting-desc">{t(lang, 'safeVolDesc')}</div>
            </div>
            <input
              type="checkbox"
              role="switch"
              className="af-switch"
              checked={settings.safeVolumeLimitEnabled}
              onChange={(e) => onUpdateSettings({ safeVolumeLimitEnabled: e.target.checked })}
            />
          </label>
          {settings.safeVolumeLimitEnabled && (
            <div className="setting-subrow">
              <label className="setting-subrow-label" htmlFor="af-safe-vol-cap">
                {t(lang, 'safeVolCeilingLabel')}
              </label>
              <div className="setting-subrow-slider">
                <RangeSlider
                  id="af-safe-vol-cap"
                  min={20}
                  max={100}
                  step={5}
                  value={safeVolDraft}
                  valueText={`${safeVolDraft}%`}
                  onChange={setSafeVolDraft}
                  onCommit={(v) => onUpdateSettings({ safeVolumeLimitPercent: v })}
                />
                <span className="volume-value mono">{safeVolDraft}%</span>
              </div>
            </div>
          )}
        </div>
      ),
    },
    {
      id: 'soft-eq-engine',
      section: 'audio',
      groupKey: 'groupSoftEqEngine',
      titleKey: 'softEqEngineLabel',
      descKey: 'softEqEngineDesc',
      keywords: 'equalizer apo soft eq software engine 软 均衡器 引擎 下载 安装 勾选器',
      render: () => {
        const installed = softEqEngine?.installed ?? false;
        const working =
          softEqProgress !== null &&
          (softEqProgress.stage === 'downloading' ||
            softEqProgress.stage === 'installing' ||
            softEqProgress.stage === 'selecting');
        const isDet =
          softEqProgress?.stage === 'downloading' &&
          softEqProgress.percent !== null &&
          softEqProgress.totalBytes > 0;
        const stageText =
          softEqProgress?.stage === 'downloading'
            ? t(lang, 'softEqStageDownloading')
            : softEqProgress?.stage === 'installing'
              ? t(lang, 'softEqStageInstalling')
              : softEqProgress?.stage === 'selecting'
                ? t(lang, 'softEqStageSelecting')
                : null;
        return (
          <div className="setting-stack">
            <div className="setting-text">
              <div className="setting-title">
                <Sliders size={14} aria-hidden="true" style={{ color: 'var(--soft-eq)' }} />
                <span>{t(lang, 'softEqEngineLabel')}</span>
                <span className={`badge ${installed ? 'badge-ok' : 'badge-sys'}`}>
                  {installed ? t(lang, 'softEqInstalledBadge') : t(lang, 'softEqNotInstalledBadge')}
                </span>
              </div>
              <div className="setting-desc">{t(lang, 'softEqEngineDesc')}</div>
              {installed && softEqEngine?.configPath && (
                <div className="setting-path mono">{softEqEngine.configPath}</div>
              )}
            </div>
            <div className="soft-eq-settings-actions">
              {installed ? (
                <>
                  <button
                    type="button"
                    className="btn btn-sm btn-primary"
                    disabled={working}
                    onClick={onOpenSoftEqSelector}
                  >
                    <Wrench size={13} aria-hidden="true" />
                    <span>{t(lang, 'openDeviceSelector')}</span>
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm"
                    disabled={working}
                    onClick={onOpenSoftEqConfigDir}
                  >
                    <FolderOpen size={13} aria-hidden="true" />
                    <span>{t(lang, 'softEqOpenConfigDirBtn')}</span>
                  </button>
                </>
              ) : (
                <>
                  <button
                    type="button"
                    className="btn btn-sm btn-primary"
                    disabled={working}
                    onClick={onInstallSoftEq}
                  >
                    <Download size={13} aria-hidden="true" />
                    <span>{t(lang, 'softEqInstallBtn')}</span>
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm"
                    disabled={working}
                    onClick={onInstallSoftEqFromFile}
                  >
                    <FolderOpen size={13} aria-hidden="true" />
                    <span>{t(lang, 'softEqLocalBtn')}</span>
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm"
                    disabled={working}
                    onClick={onOpenSoftEqDownloadPage}
                  >
                    <ExternalLink size={13} aria-hidden="true" />
                    <span>{t(lang, 'softEqBrowserBtn')}</span>
                  </button>
                </>
              )}
            </div>
            {working && stageText && (
              <div className="soft-eq-progress-box">
                <div className="soft-eq-progress-meta">
                  <span>{stageText}</span>
                  <div style={{ display: 'inline-flex', alignItems: 'center', gap: 10, flexShrink: 0 }}>
                    {isDet && <span className="mono">{softEqProgress.percent}%</span>}
                    {softEqProgress.stage === 'downloading' && (
                      <button type="button" className="btn btn-sm" onClick={onCancelSoftEqInstall}>
                        <X size={13} aria-hidden="true" />
                        <span>{t(lang, 'softEqCancelBtn')}</span>
                      </button>
                    )}
                  </div>
                </div>
                <progress
                  className="af-progress"
                  aria-label={stageText}
                  max={100}
                  value={isDet ? (softEqProgress.percent ?? 0) : undefined}
                />
              </div>
            )}
          </div>
        );
      },
    },

    // Data & Backup actions
    {
      id: 'export-backup',
      section: 'data',
      groupKey: 'groupBackupReset',
      titleKey: 'exportBackupLabel',
      descKey: 'exportBackupDesc',
      keywords: 'export backup json config 导出 备份 配置',
      render: () => (
        <div className="setting-row">
          <div className="setting-text">
            <div className="setting-title">{t(lang, 'exportBackupLabel')}</div>
          </div>
          <button type="button" className="btn btn-sm" onClick={onExportBackup}>
            <Upload size={14} aria-hidden="true" />
            <span>{t(lang, 'exportBackupBtn')}</span>
          </button>
        </div>
      ),
    },
    {
      id: 'import-backup',
      section: 'data',
      groupKey: 'groupBackupReset',
      titleKey: 'importBackupLabel',
      descKey: 'importBackupDesc',
      keywords: 'import restore backup json 导入 恢复 备份',
      render: () => (
        <div className="setting-row">
          <div className="setting-text">
            <div className="setting-title">{t(lang, 'importBackupLabel')}</div>
          </div>
          <button type="button" className="btn btn-sm" onClick={onImportBackup}>
            <Download size={14} aria-hidden="true" />
            <span>{t(lang, 'importBackupBtn')}</span>
          </button>
        </div>
      ),
    },
    {
      id: 'open-data-dir',
      section: 'data',
      groupKey: 'groupBackupReset',
      titleKey: 'openDataDirLabel',
      descKey: 'openDataDirDesc',
      keywords: 'folder directory appdata path 目录 文件夹 路径',
      render: () => (
        <div className="setting-row">
          <div className="setting-text">
            <div className="setting-title">{t(lang, 'openDataDirLabel')}</div>
            {diagnostics?.dataDir && (
              <div className="setting-path mono" title={diagnostics.dataDir}>
                {diagnostics.dataDir}
              </div>
            )}
          </div>
          <button type="button" className="btn btn-sm" onClick={onOpenDataDir}>
            <FolderOpen size={14} aria-hidden="true" />
            <span>{t(lang, 'openDataDirBtn')}</span>
          </button>
        </div>
      ),
    },
    {
      id: 'reset-settings',
      section: 'data',
      groupKey: 'groupBackupReset',
      titleKey: 'resetSettingsLabel',
      descKey: 'resetSettingsDesc',
      keywords: 'reset default factory 重置 恢复 默认',
      render: () => (
        <div className="setting-row">
          <div className="setting-text">
            <div className="setting-title">{t(lang, 'resetSettingsLabel')}</div>
            <div className="setting-desc">{t(lang, 'resetSettingsDesc')}</div>
          </div>
          <button type="button" className="btn btn-sm btn-danger-outline" onClick={onRequestResetSettings}>
            <RotateCcw size={14} aria-hidden="true" />
            <span>{t(lang, 'resetSettingsBtn')}</span>
          </button>
        </div>
      ),
    },
    {
      id: 'auto-check-updates',
      section: 'about',
      groupKey: 'aboutGroupUpdate',
      titleKey: 'aboutAutoCheckLabel',
      descKey: 'aboutAutoCheckDesc',
      keywords: 'update auto check version github 自动 检查 更新 版本',
      render: () =>
        renderSwitchRow('aboutAutoCheckLabel', null, settings.autoCheckUpdates, (v) =>
          onUpdateSettings({ autoCheckUpdates: v }),
        ),
    },
    {
      id: 'update-channel',
      section: 'about',
      groupKey: 'aboutGroupUpdate',
      titleKey: 'aboutChannelLabel',
      descKey: 'aboutChannelDesc',
      keywords: 'update channel stable beta prerelease 更新 渠道 正式版 测试版',
      render: () => (
        <div className="setting-row">
          <div className="setting-text">
            <div className="setting-title">{t(lang, 'aboutChannelLabel')}</div>
          </div>
          <select
            className="af-select about-channel-select"
            aria-label={t(lang, 'aboutChannelLabel')}
            value={settings.updateChannel}
            onChange={(e) =>
              onUpdateSettings({
                updateChannel: e.target.value === 'prerelease' ? 'prerelease' : 'stable',
              })
            }
          >
            <option value="stable">{t(lang, 'aboutChannelStable')}</option>
            <option value="prerelease">{t(lang, 'aboutChannelBeta')}</option>
          </select>
        </div>
      ),
    },
  ];

  const normalizedQuery = searchQuery.trim().toLowerCase();
  const isSearching = normalizedQuery.length > 0;

  // Deliberately NOT memoized: every `render` closure in `searchableItems` captures live
  // state (softEqEngine, softEqProgress, callbacks). Memoizing the filtered list would freeze
  // those closures and leave search results showing stale install progress / badges.
  const matchedItems = isSearching
    ? searchableItems.filter((item) => {
        const title = t(lang, item.titleKey).toLowerCase();
        const desc = item.descKey ? t(lang, item.descKey).toLowerCase() : '';
        const secMeta = SECTIONS.find((s) => s.id === item.section);
        const secLabel = secMeta ? t(lang, secMeta.labelKey).toLowerCase() : '';
        return (
          title.includes(normalizedQuery) ||
          desc.includes(normalizedQuery) ||
          secLabel.includes(normalizedQuery) ||
          item.keywords.toLowerCase().includes(normalizedQuery)
        );
      })
    : [];

  const activeMeta = SECTIONS.find((s) => s.id === activeSection) ?? SECTIONS[0];

  const renderSectionGroups = (sectionId: SettingsSectionId) => {
    const items = searchableItems.filter((i) => i.section === sectionId);
    const groups: { groupKey: I18nKey; items: SearchableSettingItem[] }[] = [];
    for (const item of items) {
      let grp = groups.find((g) => g.groupKey === item.groupKey);
      if (!grp) {
        grp = { groupKey: item.groupKey, items: [] };
        groups.push(grp);
      }
      grp.items.push(item);
    }

    return groups.map((grp) => (
      <section key={grp.groupKey} className="card settings-card">
        <h2 className="settings-group-title">{t(lang, grp.groupKey)}</h2>
        <div className="settings-rows">
          {grp.items.map((item) => (
            <div key={item.id} className="settings-row-slot">
              {item.render()}
            </div>
          ))}
        </div>
      </section>
    ));
  };

  return (
    <div className="settings-shell">
      <aside className="settings-sidebar">
        <button type="button" className="settings-back-btn" onClick={onBack}>
          <ArrowLeft size={16} aria-hidden="true" />
          <span>{t(lang, 'settingsBack')}</span>
        </button>

        <div className="settings-search-wrap">
          <label htmlFor="af-settings-search" className="visually-hidden">
            {t(lang, 'settingsSearchLabel')}
          </label>
          <Search size={14} className="settings-search-icon" aria-hidden="true" />
          <input
            ref={searchInputRef}
            id="af-settings-search"
            type="search"
            className="settings-search-input"
            placeholder={t(lang, 'settingsSearchPlaceholder')}
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing || e.keyCode === 229) return;
              if (e.key === 'Escape' && searchQuery) {
                e.preventDefault();
                e.stopPropagation();
                setSearchQuery('');
              } else if (e.key === 'Enter') {
                e.preventDefault();
              }
            }}
          />
          {searchQuery && (
            <button
              type="button"
              className="settings-search-clear"
              aria-label={t(lang, 'settingsSearchClear')}
              onClick={() => {
                setSearchQuery('');
                searchInputRef.current?.focus();
              }}
            >
              <X size={13} aria-hidden="true" />
            </button>
          )}
        </div>

        <nav className="settings-nav" aria-label={t(lang, 'settingsNavLabel')}>
          {SECTIONS.map((sec) => {
            const Icon = sec.icon;
            const isCurrent = !isSearching && activeSection === sec.id;
            return (
              <button
                key={sec.id}
                type="button"
                className={`settings-nav-item ${isCurrent ? 'active' : ''}`}
                aria-current={isCurrent ? 'page' : undefined}
                onClick={() => {
                  setSearchQuery('');
                  setActiveSection(sec.id);
                }}
              >
                <Icon size={16} strokeWidth={1.85} aria-hidden="true" />
                <span>{t(lang, sec.labelKey)}</span>
                {sec.id === 'about' && updateInfo?.hasUpdate && (
                  <span className="settings-nav-update-dot" aria-hidden="true" />
                )}
              </button>
            );
          })}
        </nav>
      </aside>

      <main className="settings-main">
        <ScrollArea className="workspace-scroll" viewportClassName="settings-content-inner">
          <div className="settings-container">
            {isSearching ? (
              <>
                <header className="settings-page-header">
                  <h1 className="settings-page-title">{t(lang, 'settingsSearchResults')}</h1>
                  <p className="settings-page-desc" aria-live="polite">
                    {matchedItems.length > 0
                      ? formatSearchResultCount(lang, matchedItems.length)
                      : t(lang, 'settingsSearchEmpty')}
                  </p>
                </header>

                {matchedItems.length > 0 ? (
                  <section className="card settings-card">
                    <div className="settings-rows">
                      {matchedItems.map((item) => {
                        const secMeta = SECTIONS.find((s) => s.id === item.section);
                        return (
                          <div key={item.id} className="settings-row-slot">
                            {secMeta && (
                              <div className="settings-search-crumb">
                                <span className="badge badge-sys">{t(lang, secMeta.labelKey)}</span>
                              </div>
                            )}
                            {item.render()}
                          </div>
                        );
                      })}
                    </div>
                  </section>
                ) : (
                  <section className="card empty-state">
                    <Search size={20} aria-hidden="true" />
                    <div>{t(lang, 'settingsSearchEmpty')}</div>
                  </section>
                )}
              </>
            ) : (
              <>
                <header className="settings-page-header">
                  <h1 className="settings-page-title">{t(lang, activeMeta.labelKey)}</h1>
                </header>

                {(activeSection === 'appearance' ||
                  activeSection === 'general' ||
                  activeSection === 'audio') &&
                  renderSectionGroups(activeSection)}

                {activeSection === 'data' && (
                  <>
                    <section className="card settings-card">
                      <h2 className="settings-group-title">{t(lang, 'groupProfilesMgr')}</h2>
                      {profiles.length === 0 ? (
                        <div className="settings-empty-inline">{t(lang, 'noProfilesYet')}</div>
                      ) : (
                        <div className="settings-profiles-list">
                          {profiles.map((p) => {
                            const boundLabel = p.deviceKey
                              ? (deviceNameByKey.get(p.deviceKey) ?? p.deviceKey)
                              : t(lang, 'profileGlobalDevice');
                            return (
                              <div key={p.id} className="settings-profile-row">
                                <div className="settings-profile-info">
                                  <div className="settings-profile-name">
                                    {p.autoApplyOnConnect ? (
                                      <Zap size={14} aria-hidden="true" style={{ color: 'var(--accent)' }} />
                                    ) : (
                                      <Bookmark size={14} aria-hidden="true" style={{ color: 'var(--text-muted)' }} />
                                    )}
                                    <span>{p.name}</span>
                                    {p.autoApplyOnConnect && (
                                      <span className="badge badge-hw">{t(lang, 'profileAutoTag')}</span>
                                    )}
                                  </div>
                                  <div className="settings-profile-meta mono">
                                    {boundLabel} · {formatProfileTooltip(p, lang)}
                                  </div>
                                </div>
                                <div className="settings-profile-actions">
                                  <button
                                    type="button"
                                    className="btn btn-sm btn-ghost"
                                    aria-label={`${t(lang, 'edit')} ${p.name}`}
                                    onClick={() => onEditProfile(p)}
                                  >
                                    <Pencil size={14} aria-hidden="true" />
                                    <span>{t(lang, 'edit')}</span>
                                  </button>
                                  <button
                                    type="button"
                                    className="btn btn-sm btn-ghost"
                                    aria-label={`${t(lang, 'delete')} ${p.name}`}
                                    onClick={() => onDeleteProfile(p)}
                                  >
                                    <Trash2 size={14} aria-hidden="true" />
                                  </button>
                                </div>
                              </div>
                            );
                          })}
                        </div>
                      )}
                    </section>
                    {renderSectionGroups('data')}
                  </>
                )}

                {activeSection === 'diagnostics' && (
                  <>
                    <section className="card settings-card">
                      <div className="settings-card-toolbar">
                        <h2 className="settings-group-title">{t(lang, 'groupConnectedDevices')}</h2>
                        <div className="peq-toolbar-group">
                          <button
                            type="button"
                            className="btn btn-sm"
                            disabled={busy}
                            onClick={async () => {
                              await onRescanDevices();
                              loadDiagnostics();
                            }}
                          >
                            <RefreshCw size={13} aria-hidden="true" />
                            <span>{t(lang, 'diagRefreshBtn')}</span>
                          </button>
                          <button type="button" className="btn btn-sm btn-primary" onClick={handleCopyDiagnostics}>
                            {copiedDiag ? <Check size={13} aria-hidden="true" /> : <Copy size={13} aria-hidden="true" />}
                            <span>{copiedDiag ? t(lang, 'copied') : t(lang, 'diagCopyBtn')}</span>
                          </button>
                        </div>
                      </div>

                      <div className="diag-table-wrap">
                        <table className="diag-table">
                          <caption className="visually-hidden">{t(lang, 'groupConnectedDevices')}</caption>
                          <thead>
                            <tr>
                              <th scope="col">{t(lang, 'diagColDevice')}</th>
                              <th scope="col">{t(lang, 'diagColDriver')}</th>
                              <th scope="col">{t(lang, 'diagColIds')}</th>
                              <th scope="col">{t(lang, 'diagColFw')}</th>
                              <th scope="col">{t(lang, 'diagColFormat')}</th>
                            </tr>
                          </thead>
                          <tbody>
                            {(diagnostics?.devices ?? devices).map((d) => {
                              const ids =
                                d.vid !== null && d.pid !== null
                                  ? `${d.vid.toString(16).toUpperCase().padStart(4, '0')}:${d.pid
                                      .toString(16)
                                      .toUpperCase()
                                      .padStart(4, '0')}`
                                  : '—';
                              return (
                                <tr key={d.endpointId}>
                                  <td>
                                    <div className="diag-dev-name">{d.name}</div>
                                  </td>
                                  <td>
                                    {d.capabilities ? (
                                      <span
                                        className={`badge ${d.capabilities.isSoftwareEq ? 'badge-soft-eq' : 'badge-hw'}`}
                                      >
                                        {d.capabilities.schemeLabel ?? d.capabilities.driverName}
                                      </span>
                                    ) : (
                                      <span className="badge badge-sys">{t(lang, 'diagNoHw')}</span>
                                    )}
                                  </td>
                                  <td className="mono">{ids}</td>
                                  <td className="mono">{d.hardware?.firmwareVersion ?? '—'}</td>
                                  <td className="mono">
                                    {d.currentFormat ? formatAudioFormat(d.currentFormat, ' / ') : '—'}
                                  </td>
                                </tr>
                              );
                            })}
                          </tbody>
                        </table>
                      </div>
                    </section>

                    <section className="card settings-card">
                      <h2 className="settings-group-title">{t(lang, 'groupSupportedBrands')}</h2>
                      <div className="drivers-grid">
                        {(diagnostics?.supportedDrivers ?? []).map((drv) => (
                          <div key={drv.id} className="driver-info-card">
                            <div className="driver-info-head">
                              <Cpu size={14} aria-hidden="true" style={{ color: 'var(--accent)' }} />
                              <strong>{drv.name}</strong>
                            </div>
                            <div className="driver-info-proto mono">{drv.protocol}</div>
                            <div className="driver-info-brands">
                              {isChineseLang(lang) ? drv.brandsZh : drv.brandsEn}
                            </div>
                          </div>
                        ))}
                      </div>
                    </section>
                  </>
                )}

                {activeSection === 'about' && (() => {
                  const versionText = diagnostics?.appVersion ?? __APP_VERSION__;
                  const isDownloadingUpdate =
                    updateProgress !== null &&
                    (updateProgress.stage === 'downloading' || updateProgress.stage === 'launching');
                  const isUpdateDet =
                    updateProgress?.stage === 'downloading' &&
                    updateProgress.percent !== null &&
                    updateProgress.totalBytes > 0;
                  const updateStageLabel =
                    updateProgress?.stage === 'launching'
                      ? t(lang, 'aboutUpdatingLaunching')
                      : t(lang, 'aboutUpdatingDownloading');
                  return (
                    <div className="about-page">
                      <div className="about-hero-centered">
                        <img
                          src={appIcon}
                          alt="AudioFlow"
                          className="about-logo-lg"
                          width={74}
                          height={74}
                        />
                        <div className="about-title">AudioFlow</div>
                        <div className="about-pills">
                          <span className="about-ver-pill mono">v{versionText}</span>
                          <span className="about-license-pill mono">GPL-3.0</span>
                        </div>
                        <p className="about-tagline-centered">{t(lang, 'aboutTaglineShort')}</p>

                        <div className="about-update-cta">
                          {updateInfo?.hasUpdate ? (
                            <>
                              <button
                                type="button"
                                className="btn btn-primary about-pill-btn"
                                disabled={isDownloadingUpdate}
                                onClick={onDownloadAndInstallUpdate}
                              >
                                <Download size={15} aria-hidden="true" />
                                <span>
                                  {t(lang, 'aboutDownloadUpdate')} v{updateInfo.latestVersion}
                                </span>
                              </button>
                              <button
                                type="button"
                                className="btn about-pill-btn"
                                disabled={isDownloadingUpdate}
                                onClick={() => onOpenExternalUrl(updateInfo.releaseUrl)}
                              >
                                <ExternalLink size={14} aria-hidden="true" />
                                <span>{t(lang, 'aboutViewRelease')}</span>
                              </button>
                            </>
                          ) : (
                            <button
                              type="button"
                              className="btn about-pill-btn"
                              disabled={checkingUpdate || isDownloadingUpdate}
                              onClick={() => onCheckForUpdates()}
                            >
                              <RefreshCw
                                size={15}
                                aria-hidden="true"
                                className={checkingUpdate ? 'is-spinning' : undefined}
                              />
                              <span>
                                {checkingUpdate
                                  ? t(lang, 'aboutCheckingUpdate')
                                  : t(lang, 'aboutCheckUpdate')}
                              </span>
                            </button>
                          )}
                        </div>

                        {updateInfo && !updateInfo.hasUpdate && !checkingUpdate && !isDownloadingUpdate && (
                          <div className="about-status-hint" role="status">
                            <Check size={14} aria-hidden="true" />
                            <span>
                              {t(lang, 'aboutUpToDate')} (v{updateInfo.currentVersion})
                            </span>
                          </div>
                        )}

                        {isDownloadingUpdate && (
                          <div className="soft-eq-progress-box about-progress-wrap">
                            <div className="soft-eq-progress-meta">
                              <span>{updateStageLabel}</span>
                              {isUpdateDet && (
                                <span className="mono">
                                  {(updateProgress.downloadedBytes / (1024 * 1024)).toFixed(1)} /{' '}
                                  {(updateProgress.totalBytes / (1024 * 1024)).toFixed(1)} MB (
                                  {updateProgress.percent}%)
                                </span>
                              )}
                            </div>
                            <progress
                              className="af-progress"
                              aria-label={updateStageLabel}
                              max={100}
                              value={isUpdateDet ? (updateProgress.percent ?? 0) : undefined}
                            />
                          </div>
                        )}

                        {updateProgress?.stage === 'error' && (
                          <div className="soft-eq-warn about-progress-wrap" role="alert">
                            <AlertTriangle size={15} aria-hidden="true" />
                            <span>
                              {t(lang, 'aboutUpdateFailed')}: {updateProgress.message}
                            </span>
                          </div>
                        )}
                      </div>

                      <div className="about-group">
                        <div className="about-section-label">{t(lang, 'aboutGroupUpdate')}</div>
                        <section className="card about-card">
                          <label className="about-row is-clickable">
                            <div className="about-row-left">
                              <span className="about-row-icon" aria-hidden="true">
                                <History size={16} />
                              </span>
                              <div className="about-row-text">
                                <div className="about-row-title">{t(lang, 'aboutAutoCheckLabel')}</div>
                              </div>
                            </div>
                            <input
                              type="checkbox"
                              role="switch"
                              className="af-switch"
                              checked={settings.autoCheckUpdates}
                              onChange={(e) =>
                                onUpdateSettings({ autoCheckUpdates: e.target.checked })
                              }
                            />
                          </label>

                          <div className="about-row">
                            <div className="about-row-left">
                              <span className="about-row-icon" aria-hidden="true">
                                <GitBranch size={16} />
                              </span>
                              <div className="about-row-text">
                                <div className="about-row-title">{t(lang, 'aboutChannelLabel')}</div>
                              </div>
                            </div>
                            <select
                              className="af-select about-channel-select"
                              aria-label={t(lang, 'aboutChannelLabel')}
                              value={settings.updateChannel}
                              onChange={(e) => {
                                const next =
                                  e.target.value === 'prerelease' ? 'prerelease' : 'stable';
                                onUpdateSettings({ updateChannel: next });
                              }}
                            >
                              <option value="stable">{t(lang, 'aboutChannelStable')}</option>
                              <option value="prerelease">{t(lang, 'aboutChannelBeta')}</option>
                            </select>
                          </div>
                        </section>
                      </div>

                      <div className="about-group">
                        <div className="about-section-label">{t(lang, 'aboutGroupMore')}</div>
                        <section className="card about-card">
                          <button
                            type="button"
                            className="about-row about-row-btn"
                            onClick={() =>
                              onOpenExternalUrl('https://github.com/wyr12353/AudioFlow')
                            }
                          >
                            <div className="about-row-left">
                              <span
                                className="about-row-icon about-row-icon-star"
                                aria-hidden="true"
                              >
                                <Star size={16} />
                              </span>
                              <div className="about-row-text">
                                <div className="about-row-title">{t(lang, 'aboutStarLabel')}</div>
                                <div className="about-row-sub">{t(lang, 'aboutStarDesc')}</div>
                              </div>
                            </div>
                            <ExternalLink
                              size={16}
                              className="about-row-ext"
                              aria-hidden="true"
                            />
                          </button>
                          <button
                            type="button"
                            className="about-row about-row-btn"
                            onClick={() =>
                              onOpenExternalUrl('https://github.com/wyr12353/AudioFlow')
                            }
                          >
                            <div className="about-row-left">
                              <span className="about-row-icon" aria-hidden="true">
                                <Code2 size={16} />
                              </span>
                              <div className="about-row-text">
                                <div className="about-row-title">{t(lang, 'aboutProjectLabel')}</div>
                                <div className="about-row-sub mono">
                                  github.com/wyr12353/AudioFlow
                                </div>
                              </div>
                            </div>
                            <ExternalLink
                              size={16}
                              className="about-row-ext"
                              aria-hidden="true"
                            />
                          </button>
                        </section>
                      </div>
                    </div>
                  );
                })()}
              </>
            )}
          </div>
        </ScrollArea>
      </main>
    </div>
  );
}
