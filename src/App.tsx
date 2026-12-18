import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { flushSync } from 'react-dom';
import { listen } from '@tauri-apps/api/event';
import {
  AppWindow,
  ArrowLeft,
  Bookmark,
  BookmarkPlus,
  Check,
  ChevronDown,
  Cpu,
  Info,
  Pencil,
  Sliders,
  Trash2,
  Zap,
} from 'lucide-react';
import { ConfirmModal } from './components/ConfirmModal';
import { DeviceImmersiveDashboard } from './components/DeviceImmersiveDashboard';
import { ProfileModal } from './components/ProfileModal';
import { ScrollArea } from './components/ScrollArea';
import { Sidebar } from './components/Sidebar';
import { toast } from 'sonner';
import { TitleBar } from './components/TitleBar';
import { Toaster } from './components/Toaster';
import { ensureLocaleLoaded, formatDeleteProfileMessage, isChineseLang, t, type Lang } from './i18n';

const SettingsPage = lazy(() =>
  import('./components/SettingsPage').then((m) => ({ default: m.SettingsPage })),
);
const PeqEditor = lazy(() =>
  import('./components/PeqEditor').then((m) => ({ default: m.PeqEditor })),
);
const DeviceBentoDashboard = lazy(() =>
  import('./components/DeviceBentoDashboard').then((m) => ({ default: m.DeviceBentoDashboard })),
);
const AutoEqModal = lazy(() =>
  import('./components/AutoEqModal').then((m) => ({ default: m.AutoEqModal })),
);
const ShareCardModal = lazy(() =>
  import('./components/ShareCardModal').then((m) => ({ default: m.ShareCardModal })),
);
import {
  clampGlobalGainDb,
  computeCombinedCurve,
  recommendedPreampDb,
} from './lib/biquad';
import {
  deviceMatchesProfile,
  formatProfileSummaryParts,
  isPeqDirty,
  needsTanchjimLibusb0Guide,
} from './lib/hardware';
import { formatUserError, ipc } from './lib/ipc';
import { SettingsPersistenceQueue } from './lib/settingsQueue';
import { useHwControls } from './lib/useHwControls';
import { usePeqDraft } from './lib/usePeqDraft';
import type {
  AppSettings,
  AppUpdateProgress,
  AudioFormat,
  AutoEqImportResult,
  AutoEqIndexEntry,
  CurveOverlayData,
  DacFilter,
  DacWorkMode,
  DeviceImageResult,
  EqFitResult,
  GainMode,
  HardwareState,
  PeqBand,
  ProcessSwitchEvent,
  SceneProfile,
  SoftEqInstallProgress,
  UnifiedDevice,
  UpdateCheckResult,
} from './types';

/** Volume/mute notification echoed from Windows while a local drag commit is in flight. */
type ExternalVolumeEvent = { endpointId: string; volume: number };

const DEFAULT_SETTINGS: AppSettings = {
  theme: 'system',
  language: 'zh-CN',
  dashboardLayout: 'immersive',
  chromeMaterial: 'none',
  showSystemAudioBadge: true,
  hideNonHardwareDevices: false,
  rememberWindowBounds: true,
  windowBounds: null,
  startAlwaysOnTop: false,
  dashboardShowFormat: true,
  dashboardShowAmp: true,
  dashboardShowDacFilter: true,
  dashboardShowBalance: true,
  dashboardShowMicGain: true,
  dashboardShowPeq: true,
  closeToTray: true,
  autostart: false,
  startToTray: false,
  trayShowProfiles: true,
  trayShowGain: true,
  trayShowLed: true,
  trayShowFormats: true,
  autoApplyOnConnect: true,
  autoSwitchByProcess: true,
  autoSwitchDefaultOnDacConnect: false,
  autoPreampDefault: true,
  safeVolumeLimitEnabled: false,
  safeVolumeLimitPercent: 60,
  peqLiveRamPreview: true,
  autoCheckUpdates: true,
  updateChannel: 'stable',
};

function applyThemeToDocument(theme: AppSettings['theme']) {
  const meta = document.querySelector<HTMLMetaElement>('meta[name="color-scheme"]');
  if (meta) {
    meta.content = theme === 'system' ? 'light dark' : theme;
  }
  try {
    if (theme === 'system') {
      localStorage.removeItem('audioflow-theme');
    } else {
      localStorage.setItem('audioflow-theme', theme);
    }
  } catch {
    // ignore storage errors
  }
}

function applyChromeMaterialToDocument(material: AppSettings['chromeMaterial']) {
  document.documentElement.dataset.chromeMaterial = material;
  try {
    if (material === 'none') {
      localStorage.removeItem('audioflow-chrome-material');
    } else {
      localStorage.setItem('audioflow-chrome-material', material);
    }
  } catch {
    // ignore storage errors
  }
}

/** Stable callback wrapper: preserves function identity across re-renders (for React.memo) while always reading the latest closure. */
function useStableCallback<T extends (...args: never[]) => unknown>(fn: T): T {
  const ref = useRef(fn);
  ref.current = fn;
  return useCallback(((...args: Parameters<T>) => ref.current(...args)) as T, []);
}

/** Date.now() alone collides when two profiles are saved within the same millisecond. */
function newProfileId(): string {
  const rand = Math.random().toString(36).slice(2, 8);
  return `p_${Date.now().toString(36)}_${rand}`;
}

export function App() {
  const [devices, setDevices] = useState<UnifiedDevice[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [profiles, setProfiles] = useState<SceneProfile[]>([]);
  const [activeProfileId, setActiveProfileId] = useState<string | null>(null);
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);

  const [localVol, setLocalVol] = useState<number>(1);
  const [committedHw, setCommittedHw] = useState<HardwareState | null>(null);
  const [draftHw, setDraftHw] = useState<HardwareState | null>(null);
  const [autoPreamp, setAutoPreamp] = useState(true);
  const [busy, setBusy] = useState(false);
  const [softEqProgress, setSoftEqProgress] = useState<SoftEqInstallProgress | null>(null);
  const [updateInfo, setUpdateInfo] = useState<UpdateCheckResult | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [updateProgress, setUpdateProgress] = useState<AppUpdateProgress | null>(null);
  const showToast = useCallback((msg: string) => {
    toast(msg);
  }, []);

  const [profileModalOpen, setProfileModalOpen] = useState(false);
  const [editingProfile, setEditingProfile] = useState<SceneProfile | null>(null);
  const [presetsPopoverOpen, setPresetsPopoverOpen] = useState(false);

  // Target curve overlay, deviation view, and share card label
  const [curveOverlay, setCurveOverlay] = useState<CurveOverlayData | null>(null);
  const [targetPresetId, setTargetPresetId] = useState<string>('none');
  const [chartViewMode, setChartViewMode] = useState<'response' | 'deviation'>('response');
  const [shareCurveLabel, setShareCurveLabel] = useState<string | null>(null);
  const presetsPopoverRef = useRef<HTMLDivElement | null>(null);
  const [view, setView] = useState<'devices' | 'peq' | 'settings'>('devices');
  const [deviceImages, setDeviceImages] = useState<Record<string, DeviceImageResult>>({});
  const [autoEqMode, setAutoEqMode] = useState<'import' | 'export' | null>(null);
  const [autoEqText, setAutoEqText] = useState('');
  const [shareModalOpen, setShareModalOpen] = useState(false);
  const [pendingDeleteProfile, setPendingDeleteProfile] = useState<SceneProfile | null>(null);
  const [pendingConfirm, setPendingConfirm] = useState<
    | { type: 'reset' }
    | { type: 'import'; fileToken: string }
    | { type: 'switchDevice'; endpointId: string }
    | { type: 'writeOnlyCommit' }
    | null
  >(null);
  const [sidebarCollapsed, setSidebarCollapsed] = useState<boolean>(() => {
    try {
      return localStorage.getItem('audioflow-sidebar') === 'collapsed';
    } catch {
      return false;
    }
  });

  const draftHwRef = useRef<HardwareState | null>(null);
  const committedHwRef = useRef<HardwareState | null>(null);
  const volTimerRef = useRef<number | null>(null);
  const volSettleTimerRef = useRef<number | null>(null);
  const pendingVolRef = useRef<number>(1);
  const isDraggingVolRef = useRef(false);
  const deferredExternalVolRef = useRef<ExternalVolumeEvent | null>(null);
  const settingsRef = useRef<AppSettings>(DEFAULT_SETTINGS);
  const langRef = useRef<Lang>('zh-CN');
  const selectedIdRef = useRef<string | null>(null);
  const dirtyRef = useRef(false);
  const busyRef = useRef(false);
  const savingHwRef = useRef(false);
  const checkingUpdateRef = useRef(false);
  const fetchedImageKeysRef = useRef<Set<string>>(new Set());
  const lastFocusSyncRef = useRef(0);
  const syncSeqRef = useRef(0);
  const themeTransitionSeqRef = useRef(0);
  const lastDeleteProfileRef = useRef<SceneProfile | null>(null);
  const lastConfirmRef = useRef<typeof pendingConfirm>(null);
  const [, setLocaleVersion] = useState(0);
  const [autoEqMounted, setAutoEqMounted] = useState(false);
  const [shareMounted, setShareMounted] = useState(false);

  if (pendingDeleteProfile !== null) lastDeleteProfileRef.current = pendingDeleteProfile;
  if (pendingConfirm !== null) lastConfirmRef.current = pendingConfirm;

  const lang: Lang = settings.language;
  langRef.current = lang;

  useEffect(() => {
    document.documentElement.lang = lang;
    let active = true;
    void ensureLocaleLoaded(lang).then((loaded) => {
      if (active && loaded) setLocaleVersion((v) => v + 1);
    });
    return () => {
      active = false;
    };
  }, [lang]);

  useEffect(() => {
    if (autoEqMode !== null) setAutoEqMounted(true);
  }, [autoEqMode]);

  useEffect(() => {
    if (shareModalOpen) setShareMounted(true);
  }, [shareModalOpen]);

  const visibleDevices = useMemo(
    () =>
      settings.hideNonHardwareDevices
        ? devices.filter((d) => d.capabilities !== null && !d.capabilities.isSoftwareEq)
        : devices,
    [devices, settings.hideNonHardwareDevices],
  );
  const hiddenNonHwCount = devices.length - visibleDevices.length;

  const activeDevice = useMemo(
    () => visibleDevices.find((d) => d.endpointId === selectedId) ?? visibleDevices[0] ?? null,
    [visibleDevices, selectedId],
  );

  const peqDirty = useMemo(() => isPeqDirty(committedHw, draftHw), [committedHw, draftHw]);

  const updateDeviceHardware = useCallback((endpointId: string, hw: HardwareState) => {
    setDevices((prev) =>
      prev.map((d) => (d.endpointId === endpointId ? { ...d, hardware: structuredClone(hw) } : d)),
    );
  }, []);

  const showError = useCallback(
    (err: unknown) => {
      showToast(formatUserError(err, langRef.current));
    },
    [showToast],
  );

  const applySettingsSideEffects = useCallback((next: AppSettings, prev?: AppSettings) => {
    settingsRef.current = next;
    applyThemeToDocument(next.theme);
    applyChromeMaterialToDocument(next.chromeMaterial ?? 'none');
    if (!prev || prev.autoPreampDefault !== next.autoPreampDefault) {
      setAutoPreamp(next.autoPreampDefault);
    }
  }, []);

  const settingsQueueRef = useRef<SettingsPersistenceQueue<AppSettings> | null>(null);
  if (!settingsQueueRef.current) {
    settingsQueueRef.current = new SettingsPersistenceQueue<AppSettings>({
      initial: DEFAULT_SETTINGS,
      persist: (next) => ipc.updateSettings(next),
      onStateChange: (next) => {
        const prev = settingsRef.current;
        applySettingsSideEffects(next, prev);
        setSettings(next);
      },
      onError: (err) => {
        showToast(formatUserError(err, langRef.current));
      },
    });
  }

  const {
    savingFlash,
    switchingSlot,
    peqUndoStack,
    peqRedoStack,
    abSlot,
    abOtherSlot,
    loudnessMatch,
    loudnessCompDb,
    clearRamTimer,
    recordPeqHistory,
    resetPeqHistory,
    resetAbCompare,
    triggerLiveRamPreview,
    handleUndoPeq,
    handleRedoPeq,
    handleSelectPeqSlot,
    applyBandMutation,
    handleChangeGlobalGain,
    handleToggleAutoPreamp,
    handleSelectAbSlot,
    handleCopyAbToOther,
    handleFlatBSlot,
    handleToggleLoudnessMatch,
    handleTogglePeqEnabled,
    handleFlatPeq,
    handleRevertPeq,
    handleSaveFlash,
    confirmWriteOnlyAndSave,
  } = usePeqDraft({
    activeDevice,
    draftHw,
    committedHw,
    peqDirty,
    autoPreamp,
    savingHwRef,
    committedHwRef,
    selectedIdRef,
    settingsRef,
    langRef,
    setAutoPreamp,
    setCommittedHw,
    setDraftHw,
    setActiveProfileId,
    updateDeviceHardware,
    onRequestWriteOnlyConfirm: () => setPendingConfirm({ type: 'writeOnlyCommit' }),
    showToast,
  });

  const { savingHw, hasPendingHw, applyHwPatchAuto, flushImmediatelyIfScheduled } = useHwControls({
    activeDevice,
    selectedIdRef,
    draftHwRef,
    committedHwRef,
    langRef,
    setDevices,
    setCommittedHw,
    setDraftHw,
    setActiveProfileId,
    updateDeviceHardware,
    clearRamTimer,
    onFullStateReload: resetAbCompare,
    showToast,
  });

  selectedIdRef.current = activeDevice?.endpointId ?? null;
  draftHwRef.current = draftHw;
  committedHwRef.current = committedHw;
  dirtyRef.current = peqDirty;
  savingHwRef.current = savingHw;
  busyRef.current = busy || savingHw || savingFlash;
  settingsRef.current = settings;

  // Auto-return to device overview if current device disappears or has no PEQ while inside PEQ console
  useEffect(() => {
    if (view === 'peq' && (!activeDevice || !activeDevice.capabilities || activeDevice.capabilities.peqBands <= 0 || !draftHw)) {
      setView('devices');
    }
  }, [view, activeDevice, draftHw]);

  // Lazily check local custom device photo whenever the active device changes (falls back to built-in SVG artwork)
  const activeDeviceKey = activeDevice?.deviceKey ?? null;
  const activeDeviceVid = activeDevice?.vid ?? null;
  const activeDevicePid = activeDevice?.pid ?? null;
  const activeDeviceName = activeDevice?.name ?? '';
  useEffect(() => {
    if (!activeDeviceKey || fetchedImageKeysRef.current.has(activeDeviceKey)) return;
    let cancelled = false;
    ipc
      .getDeviceImage(activeDeviceVid, activeDevicePid, activeDeviceName)
      .then((res) => {
        if (!cancelled) {
          fetchedImageKeysRef.current.add(activeDeviceKey);
          setDeviceImages((prev) => ({ ...prev, [activeDeviceKey]: res }));
        }
      })
      .catch(() => {
        if (!cancelled) {
          fetchedImageKeysRef.current.add(activeDeviceKey);
          setDeviceImages((prev) => ({
            ...prev,
            [activeDeviceKey]: { dataUrl: null, source: 'fallback' },
          }));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [activeDeviceKey, activeDeviceVid, activeDevicePid, activeDeviceName]);

  const deviceProfiles = useMemo(
    () => profiles.filter((p) => deviceMatchesProfile(p, activeDevice?.deviceKey)),
    [profiles, activeDevice?.deviceKey],
  );
  const activeProfile = useMemo(
    () => deviceProfiles.find((p) => p.id === activeProfileId) ?? null,
    [deviceProfiles, activeProfileId],
  );

  const hidePresetsPopover = useCallback(() => {
    const el = presetsPopoverRef.current;
    if (el && el.matches(':popover-open')) {
      el.hidePopover();
    }
  }, []);

  useEffect(() => {
    const el = presetsPopoverRef.current;
    if (!el) return;
    const onToggle = (e: Event) => {
      const te = e as ToggleEvent;
      setPresetsPopoverOpen(te.newState === 'open');
    };
    el.addEventListener('toggle', onToggle);
    return () => {
      el.removeEventListener('toggle', onToggle);
      setPresetsPopoverOpen(false);
    };
  }, [activeDevice?.endpointId, view, settings.dashboardLayout]);

  useEffect(() => {
    return () => {
      if (volTimerRef.current !== null) window.clearTimeout(volTimerRef.current);
      if (volSettleTimerRef.current !== null) window.clearTimeout(volSettleTimerRef.current);
    };
  }, []);

  const resetActiveHardware = useCallback(
    (dev: UnifiedDevice | null) => {
      resetPeqHistory();
      if (volTimerRef.current !== null) {
        window.clearTimeout(volTimerRef.current);
        volTimerRef.current = null;
      }
      if (volSettleTimerRef.current !== null) {
        window.clearTimeout(volSettleTimerRef.current);
        volSettleTimerRef.current = null;
      }
      isDraggingVolRef.current = false;
      deferredExternalVolRef.current = null;
      if (!dev) {
        setCommittedHw(null);
        setDraftHw(null);
        return;
      }
      setLocalVol(dev.volume);
      const snap = dev.hardware ? structuredClone(dev.hardware) : null;
      setCommittedHw(snap);
      setDraftHw(snap ? structuredClone(snap) : null);
    },
    [resetPeqHistory],
  );

  const syncFromBackend = useCallback(
    async (opts: { forceRefresh?: boolean; isInitial?: boolean } = {}) => {
      const { forceRefresh = false, isInitial = false } = opts;
      const seq = ++syncSeqRef.current;
      if (forceRefresh || isInitial) setBusy(true);
      try {
        const [devs, profs, sets] = await Promise.all([
          forceRefresh ? ipc.refreshDevices() : ipc.listDevices(),
          ipc.listProfiles(),
          isInitial ? ipc.getSettings() : Promise.resolve(null),
        ]);
        if (seq !== syncSeqRef.current) return;
        setDevices(devs);
        setProfiles(profs);
        const effSettings = sets ?? settingsRef.current;
        if (sets) {
          settingsQueueRef.current?.hydrate(sets);
        }

        const filtered = effSettings.hideNonHardwareDevices
          ? devs.filter((d) => d.capabilities !== null && !d.capabilities.isSoftwareEq)
          : devs;
        const prevId = selectedIdRef.current;
        const nextDev = filtered.find((d) => d.endpointId === prevId) ?? filtered[0] ?? null;
        const nextId = nextDev?.endpointId ?? null;
        setSelectedId(nextId);

        const endpointChanged = nextId !== prevId;
        if (isInitial || forceRefresh || endpointChanged) {
          resetActiveHardware(nextDev);
          if (endpointChanged) setActiveProfileId(null);
        } else if (nextDev) {
          setLocalVol(nextDev.volume);
          // Background event (e.g. tray gain toggle): only sync hardware if user has no unsaved or pending edits
          if (!dirtyRef.current && !busyRef.current && !hasPendingHw()) {
            const snap = nextDev.hardware ? structuredClone(nextDev.hardware) : null;
            setCommittedHw(snap);
            setDraftHw(snap ? structuredClone(snap) : null);
          }
        }
      } catch (e) {
        if (seq === syncSeqRef.current) showToast(String(e));
      } finally {
        if ((forceRefresh || isInitial) && seq === syncSeqRef.current) setBusy(false);
      }
    },
    [hasPendingHw, resetActiveHardware, showToast],
  );

  // Re-sync draft hardware if toggling `hideNonHardwareDevices` changes which device is visible
  useEffect(() => {
    if (!activeDevice) {
      if (selectedId !== null) {
        setSelectedId(null);
        resetActiveHardware(null);
      }
      return;
    }
    if (selectedId !== activeDevice.endpointId) {
      setSelectedId(activeDevice.endpointId);
      resetActiveHardware(activeDevice);
      setActiveProfileId(null);
    }
  }, [activeDevice, selectedId, resetActiveHardware]);

  useEffect(() => {
    syncFromBackend({ isInitial: true });
    const unlistenDevices = listen('devices-changed', () => {
      syncFromBackend();
    });
    const unlistenVolume = listen<{ endpointId: string; volume: number; muted: boolean }>(
      'volume-changed',
      ({ payload }) => {
        setDevices((prev) =>
          prev.map((d) =>
            d.endpointId === payload.endpointId
              ? { ...d, volume: payload.volume, muted: payload.muted }
              : d,
          ),
        );
        if (payload.endpointId === selectedIdRef.current) {
          if (!isDraggingVolRef.current && volTimerRef.current === null) {
            deferredExternalVolRef.current = null;
            setLocalVol(payload.volume);
          } else {
            deferredExternalVolRef.current = {
              endpointId: payload.endpointId,
              volume: payload.volume,
            };
          }
        }
      },
    );
    const unlistenSoftEq = listen<SoftEqInstallProgress>('soft-eq-install-progress', ({ payload }) => {
      if (payload.stage === 'done') {
        setSoftEqProgress(null);
        showToast(t(settingsRef.current.language, 'toastSoftEqReady'));
        syncFromBackend({ forceRefresh: false });
      } else if (payload.stage === 'canceled') {
        setSoftEqProgress(null);
        showToast(t(settingsRef.current.language, 'toastSoftEqCanceled'));
      } else {
        setSoftEqProgress(payload);
      }
    });
    const unlistenUpdate = listen<UpdateCheckResult>('update-available', ({ payload }) => {
      setUpdateInfo(payload);
    });
    const unlistenUpdateProgress = listen<AppUpdateProgress>('app-update-progress', ({ payload }) => {
      setUpdateProgress(payload);
    });
    const unlistenProcessSwitch = listen<ProcessSwitchEvent>(
      'process-profile-switched',
      ({ payload }) => {
        if (payload.endpointId === selectedIdRef.current) {
          setActiveProfileId(payload.profileId ?? null);
        }
        const curLang = settingsRef.current.language;
        if (payload.restored) {
          showToast(
            `${payload.processName} · ${
              payload.profileName
                ? `${t(curLang, 'toastProcessRestoredProfile')} ${payload.profileName}`
                : t(curLang, 'toastProcessRestored')
            }`,
          );
        } else if (payload.profileName) {
          showToast(
            `${payload.processName} → ${payload.profileName}`,
          );
        }
      },
    );
    ipc
      .getCachedUpdate()
      .then((cached) => {
        if (cached) setUpdateInfo(cached);
      })
      .catch(() => {});

    // Silently re-read hardware HID registers when returning from external tools (e.g. browser WalkPlay)
    const onWindowFocus = () => {
      const now = Date.now();
      if (now - lastFocusSyncRef.current < 1500) return;
      if (dirtyRef.current || busyRef.current || hasPendingHw()) return;
      lastFocusSyncRef.current = now;
      const seq = ++syncSeqRef.current;
      ipc
        .refreshDevices()
        .then((devs) => {
          if (seq !== syncSeqRef.current) return;
          setDevices(devs);
          if (!dirtyRef.current && !busyRef.current && !hasPendingHw()) {
            const filtered = settingsRef.current.hideNonHardwareDevices
              ? devs.filter((d) => d.capabilities !== null && !d.capabilities.isSoftwareEq)
              : devs;
            const cur =
              filtered.find((d) => d.endpointId === selectedIdRef.current) ?? filtered[0] ?? null;
            if (cur) {
              setLocalVol(cur.volume);
              const snap = cur.hardware ? structuredClone(cur.hardware) : null;
              setCommittedHw(snap);
              setDraftHw(snap ? structuredClone(snap) : null);
            }
          }
        })
        .catch(() => {});
    };
    window.addEventListener('focus', onWindowFocus);

    return () => {
      window.removeEventListener('focus', onWindowFocus);
      unlistenDevices.then((fn) => fn());
      unlistenVolume.then((fn) => fn());
      unlistenSoftEq.then((fn) => fn());
      unlistenUpdate.then((fn) => fn());
      unlistenUpdateProgress.then((fn) => fn());
      unlistenProcessSwitch.then((fn) => fn());
    };
  }, [hasPendingHw, syncFromBackend, showToast]);

  const handleToggleSidebar = () => {
    setSidebarCollapsed((prev) => {
      const next = !prev;
      try {
        localStorage.setItem('audioflow-sidebar', next ? 'collapsed' : 'expanded');
      } catch {
        // ignore
      }
      return next;
    });
  };

  const performSelectDevice = async (endpointId: string, revertUnsavedRam: boolean) => {
    const prevEndpointId = activeDevice?.endpointId;
    clearRamTimer(prevEndpointId, true);
    flushImmediatelyIfScheduled(prevEndpointId);
    if (volTimerRef.current !== null) {
      window.clearTimeout(volTimerRef.current);
      volTimerRef.current = null;
    }
    if (
      revertUnsavedRam &&
      activeDevice &&
      committedHw &&
      peqDirty &&
      activeDevice.capabilities?.supportsRamPreview &&
      !activeDevice.capabilities?.writeOnly
    ) {
      ipc
        .applyPeqRam(activeDevice.endpointId, committedHw.globalGainDb, committedHw.bands)
        .catch(() => {});
    }
    setSelectedId(endpointId);
    setCurveOverlay(null);
    setTargetPresetId('none');
    setChartViewMode('response');
    resetAbCompare();
    setShareCurveLabel(null);
    setActiveProfileId(null);
    const target = devices.find((d) => d.endpointId === endpointId) ?? null;
    resetActiveHardware(target);
    try {
      await ipc.selectDevice(endpointId);
    } catch (e) {
      showError(e);
    }
  };

  const handleSelectDevice = async (endpointId: string) => {
    if (endpointId === activeDevice?.endpointId) return;
    if (peqDirty) {
      setPendingConfirm({ type: 'switchDevice', endpointId });
      return;
    }
    await performSelectDevice(endpointId, false);
  };

  const handleFormatChange = async (format: AudioFormat) => {
    if (!activeDevice) return;
    try {
      await ipc.setAudioFormat(activeDevice.endpointId, format);
      setDevices((prev) =>
        prev.map((d) =>
          d.endpointId === activeDevice.endpointId ? { ...d, currentFormat: format } : d,
        ),
      );
      setActiveProfileId(null);
      showToast(t(lang, 'toastFormatChanged'));
    } catch (e) {
      showError(e);
    }
  };

  /**
   * Atomically takes the deferred external volume event (if any).
   * Kept in a callback so reads are not control-flow-narrowed to `null` by the
   * `deferredExternalVolRef.current = null` assignments that precede each await.
   */
  const takeDeferredExternalVol = useCallback((): ExternalVolumeEvent | null => {
    const pending = deferredExternalVolRef.current;
    deferredExternalVolRef.current = null;
    return pending;
  }, []);

  const handleVolumeDrag = (vol: number) => {
    if (!activeDevice) return;
    const ep = activeDevice.endpointId;
    isDraggingVolRef.current = true;
    setLocalVol(vol);
    pendingVolRef.current = vol;
    if (volSettleTimerRef.current !== null) {
      window.clearTimeout(volSettleTimerRef.current);
    }
    // Safety net: if slider drag ends without an explicit commit callback, reconcile any external change
    volSettleTimerRef.current = window.setTimeout(() => {
      volSettleTimerRef.current = null;
      isDraggingVolRef.current = false;
      const ext = takeDeferredExternalVol();
      if (ext && ext.endpointId === selectedIdRef.current) {
        setLocalVol(ext.volume);
      }
    }, 350);

    if (volTimerRef.current === null) {
      volTimerRef.current = window.setTimeout(() => {
        volTimerRef.current = null;
        if (selectedIdRef.current !== ep) return;
        ipc.setVolume(ep, pendingVolRef.current).catch(() => {});
      }, 50);
    }
  };

  const handleCommitVolume = async (vol: number) => {
    if (!activeDevice) return;
    const ep = activeDevice.endpointId;
    if (volTimerRef.current !== null) {
      window.clearTimeout(volTimerRef.current);
      volTimerRef.current = null;
    }
    if (volSettleTimerRef.current !== null) {
      window.clearTimeout(volSettleTimerRef.current);
      volSettleTimerRef.current = null;
    }
    isDraggingVolRef.current = false;
    deferredExternalVolRef.current = null;
    try {
      const applied = await ipc.setVolume(ep, vol);
      setDevices((prev) => prev.map((d) => (d.endpointId === ep ? { ...d, volume: applied } : d)));
      if (selectedIdRef.current === ep) {
        const ext = takeDeferredExternalVol();
        setLocalVol(ext && ext.endpointId === ep ? ext.volume : applied);
      }
      if (!activeDevice.muted && applied > 0.001) {
        ipc.playVolumeChime(ep).catch(() => {});
      }
    } catch (e) {
      showError(e);
      const ext = takeDeferredExternalVol();
      if (ext && ext.endpointId === selectedIdRef.current) {
        setLocalVol(ext.volume);
      }
    }
  };

  const handleToggleMute = async () => {
    if (!activeDevice) return;
    const nextMuted = !activeDevice.muted;
    try {
      await ipc.setMute(activeDevice.endpointId, nextMuted);
      setDevices((prev) =>
        prev.map((d) =>
          d.endpointId === activeDevice.endpointId ? { ...d, muted: nextMuted } : d,
        ),
      );
    } catch (e) {
      showError(e);
    }
  };

  const handleSetDefault = async () => {
    if (!activeDevice) return;
    try {
      await ipc.setDefaultDevice(activeDevice.endpointId);
      setDevices((prev) =>
        prev.map((d) => ({ ...d, isDefault: d.endpointId === activeDevice.endpointId })),
      );
      showToast(t(lang, 'toastDefaultSet'));
    } catch (e) {
      showError(e);
    }
  };

  const handleUploadDeviceImage = async () => {
    if (!activeDevice) return;
    const target = activeDevice;
    try {
      const picked = await ipc.pickAuthorizedFile('custom_device_image');
      if (!picked) return;
      const res = await ipc.setCustomDeviceImage(target.vid, target.pid, target.name, picked.token);
      setDeviceImages((prev) => ({ ...prev, [target.deviceKey]: res }));
      showToast(t(langRef.current, 'toastDevicePhotoUpdated'));
    } catch (e) {
      showError(e);
    }
  };

  const handleResetDeviceImage = async () => {
    if (!activeDevice) return;
    try {
      const res = await ipc.clearCustomDeviceImage(
        activeDevice.vid,
        activeDevice.pid,
        activeDevice.name,
      );
      setDeviceImages((prev) => ({ ...prev, [activeDevice.deviceKey]: res }));
      showToast(t(lang, 'toastDevicePhotoReset'));
    } catch (e) {
      showError(e);
    }
  };

  const handleSelectTargetPreset = async (presetId: string) => {
    setTargetPresetId(presetId);
    if (presetId === 'none') {
      setCurveOverlay(null);
      setChartViewMode('response');
      return;
    }
    if (presetId === 'custom') return;
    try {
      const ov = await ipc.getTargetCurveOverlay(presetId);
      // Keep any existing measured FR curve when user switches reference targets
      setCurveOverlay((prev) =>
        prev?.measuredDb
          ? { ...ov, measuredDb: prev.measuredDb, measuredLabel: prev.measuredLabel }
          : ov,
      );
    } catch (e) {
      showError(e);
    }
  };

  const handleApplyOnlineAutoEq = async (entry: AutoEqIndexEntry): Promise<boolean> => {
    const targetDev = activeDevice;
    const caps = targetDev?.capabilities;
    if (!targetDev || !caps) return false;
    const targetBands = draftHwRef.current?.bands.length || caps.peqBands;
    try {
      const res = await ipc.fetchAutoEqProfile(
        entry.relPath,
        targetBands,
        caps.peqGainMin,
        caps.peqGainMax,
      );
      if (selectedIdRef.current !== targetDev.endpointId) return false;
      setShareCurveLabel(`${entry.name} (${entry.source})`);
      await applyImportedResult(res, targetDev);
      return true;
    } catch (e) {
      showError(e);
      return false;
    }
  };

  const handleApplyFitResult = async (fit: EqFitResult) => {
    const curDraft = draftHwRef.current;
    if (!activeDevice || !curDraft) return;
    const targetDev = activeDevice;
    const ep = targetDev.endpointId;
    const gain = clampGlobalGainDb(
      autoPreamp ? fit.recommendedPreampDb : Math.round(fit.recommendedPreampDb),
      targetDev.capabilities,
    );
    const needsEnable = !curDraft.peqEnabled;
    let enabledAfter = curDraft.peqEnabled;
    if (needsEnable) {
      try {
        await ipc.setPeqEnabled(ep, true);
        enabledAfter = true;
        if (selectedIdRef.current === ep && committedHwRef.current) {
          const nextCommitted = { ...committedHwRef.current, peqEnabled: true };
          committedHwRef.current = nextCommitted;
          setCommittedHw(nextCommitted);
          updateDeviceHardware(ep, nextCommitted);
        }
      } catch (e) {
        showError(e);
        return;
      }
    }
    if (selectedIdRef.current !== ep) return;
    const latestDraft = draftHwRef.current ?? curDraft;
    recordPeqHistory(latestDraft.bands, latestDraft.globalGainDb, false);
    setCurveOverlay(fit.overlay);
    setTargetPresetId('custom');
    setShareCurveLabel(
      fit.overlay.measuredLabel
        ? `${fit.overlay.measuredLabel} → ${fit.overlay.targetLabel}`
        : fit.overlay.targetLabel,
    );
    const nextDraft = {
      ...latestDraft,
      bands: fit.bands,
      globalGainDb: gain,
      peqEnabled: enabledAfter,
    };
    draftHwRef.current = nextDraft;
    setDraftHw(nextDraft);
    setActiveProfileId(null);
    triggerLiveRamPreview(targetDev, gain, fit.bands, abOtherSlot, loudnessMatch);
    showToast(t(langRef.current, 'toastAutoFitApplied'));
  };

  const handleExportSharePng = () => {
    if (!activeDevice || !draftHw) return;
    setShareModalOpen(true);
  };

  const handleSaveShareCardPng = async (pngBytes: Uint8Array): Promise<boolean> => {
    if (!activeDevice) return false;
    try {
      const safeName = activeDevice.name.replace(/[^\w\-\u4e00-\u9fa5]+/g, '_');
      const picked = await ipc.pickAuthorizedFile('save_share_png', `${safeName}_PEQ.png`);
      if (!picked) return false;
      await ipc.savePngFile(picked.token, pngBytes);
      showToast(t(lang, 'toastPngSaved'));
      return true;
    } catch (e) {
      showError(e);
      return false;
    }
  };

  const applyImportedResult = async (res: AutoEqImportResult, targetDev = activeDevice) => {
    const curDraft = draftHwRef.current;
    if (!targetDev || !curDraft || selectedIdRef.current !== targetDev.endpointId) return;
    const ep = targetDev.endpointId;
    const gain = clampGlobalGainDb(
      autoPreamp
        ? recommendedPreampDb(
            computeCombinedCurve(res.bands).maxPositiveDb,
            targetDev.capabilities,
          )
        : Math.round(res.preampDb),
      targetDev.capabilities,
    );
    const needsEnable = !curDraft.peqEnabled;
    let enabledAfter = curDraft.peqEnabled;
    if (needsEnable) {
      try {
        await ipc.setPeqEnabled(ep, true);
        enabledAfter = true;
        if (selectedIdRef.current === ep && committedHwRef.current) {
          const nextCommitted = { ...committedHwRef.current, peqEnabled: true };
          committedHwRef.current = nextCommitted;
          setCommittedHw(nextCommitted);
          updateDeviceHardware(ep, nextCommitted);
        }
      } catch (e) {
        showError(e);
        return;
      }
    }
    if (selectedIdRef.current !== ep) return;
    const latestDraft = draftHwRef.current ?? curDraft;
    recordPeqHistory(latestDraft.bands, latestDraft.globalGainDb, false);
    const nextDraft = {
      ...latestDraft,
      bands: res.bands,
      globalGainDb: gain,
      peqEnabled: enabledAfter,
    };
    draftHwRef.current = nextDraft;
    setDraftHw(nextDraft);
    setActiveProfileId(null);
    triggerLiveRamPreview(targetDev, gain, res.bands, abOtherSlot, loudnessMatch);
    showToast(t(langRef.current, 'toastImported'));
  };

  const handleImportAutoEqText = async (text: string): Promise<boolean> => {
    const targetDev = activeDevice;
    const caps = targetDev?.capabilities;
    if (!targetDev || !caps) return false;
    const targetBands = draftHwRef.current?.bands.length || caps.peqBands;
    try {
      const res = await ipc.parseAutoEqText(
        text,
        targetBands,
        caps.peqGainMin,
        caps.peqGainMax,
      );
      if (selectedIdRef.current !== targetDev.endpointId) return false;
      await applyImportedResult(res, targetDev);
      return true;
    } catch (e) {
      showError(e);
      return false;
    }
  };

  const handleImportAutoEqFromFile = async () => {
    const targetDev = activeDevice;
    const caps = targetDev?.capabilities;
    if (!targetDev || !caps) return;
    let fileToken: string | null;
    try {
      const picked = await ipc.pickAuthorizedFile('import_autoeq');
      fileToken = picked?.token ?? null;
    } catch (e) {
      showError(e);
      return;
    }
    if (!fileToken || selectedIdRef.current !== targetDev.endpointId) return;
    try {
      const targetBands = draftHwRef.current?.bands.length || caps.peqBands;
      const res = await ipc.importAutoEqFile(
        fileToken,
        targetBands,
        caps.peqGainMin,
        caps.peqGainMax,
      );
      if (selectedIdRef.current !== targetDev.endpointId) return;
      await applyImportedResult(res, targetDev);
    } catch (e) {
      showError(e);
    }
  };

  const handleOpenExportModal = async () => {
    if (!draftHw) return;
    try {
      const formatted = await ipc.exportAutoEqText(draftHw.globalGainDb, draftHw.bands);
      setAutoEqText(formatted);
      setAutoEqMode('export');
    } catch (e) {
      showError(e);
    }
  };

  const handleExportToFile = async () => {
    if (!draftHw || !activeDevice) return;
    let fileToken: string | null;
    try {
      const picked = await ipc.pickAuthorizedFile(
        'export_autoeq',
        `${activeDevice.product ?? activeDevice.name}-peq.txt`,
      );
      fileToken = picked?.token ?? null;
    } catch (e) {
      showError(e);
      return;
    }
    if (!fileToken) return;
    try {
      await ipc.exportAutoEqFile(fileToken, draftHw.globalGainDb, draftHw.bands);
      showToast(t(lang, 'toastExported'));
    } catch (e) {
      showError(e);
    }
  };

  const handleSaveProfile = async (opts: {
    id?: string;
    name: string;
    includeFormat: boolean;
    includeHardware: boolean;
    includeVolume: boolean;
    autoApplyOnConnect: boolean;
    refreshSnapshot: boolean;
    triggerProcesses: string[];
  }) => {
    const prev = opts.id ? profiles.find((p) => p.id === opts.id) : undefined;
    if (!prev && !activeDevice) return;
    const canSnapshotActive =
      Boolean(activeDevice) &&
      (!prev || !prev.deviceKey || prev.deviceKey === activeDevice?.deviceKey);
    const shouldRefresh = opts.refreshSnapshot && canSnapshotActive;
    const profile: SceneProfile = {
      id: opts.id ?? newProfileId(),
      name: opts.name,
      deviceKey: prev?.deviceKey ?? activeDevice?.deviceKey ?? null,
      autoApplyOnConnect: opts.autoApplyOnConnect,
      triggerProcesses: opts.triggerProcesses,
      audioFormat: shouldRefresh
        ? opts.includeFormat
          ? (activeDevice?.currentFormat ?? null)
          : null
        : (prev?.audioFormat ?? null),
      volume: shouldRefresh
        ? opts.includeVolume && activeDevice
          ? Math.max(0, Math.min(1, activeDevice.volume))
          : null
        : (prev?.volume ?? null),
      hardware: shouldRefresh
        ? opts.includeHardware && draftHw
          ? {
              peqEnabled: draftHw.peqEnabled,
              globalGainDb: draftHw.globalGainDb,
              bands: structuredClone(draftHw.bands),
              gainMode: draftHw.gainMode,
              dacFilter: draftHw.dacFilter,
              dacWorkMode: draftHw.dacWorkMode,
              dacBalance: draftHw.dacBalance,
              micGainDb: draftHw.micGainDb,
              ledEnabled: draftHw.ledEnabled,
              dreEnabled: draftHw.dreEnabled ?? null,
              depopEnabled: draftHw.depopEnabled ?? null,
              extraValues: { ...(draftHw.extraValues ?? {}) },
            }
          : null
        : (prev?.hardware ?? null),
    };
    try {
      const updated = await ipc.saveProfile(profile);
      setProfiles(updated);
      if (canSnapshotActive) setActiveProfileId(profile.id);
      showToast(t(lang, 'toastProfileSaved'));
    } catch (e) {
      showError(e);
    }
  };

  const handleApplyProfile = async (profileId: string) => {
    const prof = profiles.find((p) => p.id === profileId);
    clearRamTimer(activeDevice?.endpointId, true);
    setBusy(true);
    try {
      const { device: updatedDev, skippedParts } = await ipc.applyProfile(
        profileId,
        activeDevice?.deviceKey ?? null,
      );
      setDevices((prev) =>
        prev.map((d) => (d.endpointId === updatedDev.endpointId ? updatedDev : d)),
      );
      if (updatedDev.endpointId === selectedIdRef.current) {
        resetActiveHardware(updatedDev);
        setActiveProfileId(profileId);
      }
      if (skippedParts.length > 0) {
        const labels = skippedParts.map((part) => {
          if (part === 'hardware') return t(lang, 'hardwareTitle');
          if (part === 'peq') return 'PEQ';
          return part;
        });
        const suffix = isChineseLang(lang)
          ? `（当前设备不支持，已跳过：${labels.join('、')}）`
          : ` (skipped unsupported: ${labels.join(', ')})`;
        showToast(`${t(lang, 'toastProfileApplied')}: ${prof?.name ?? ''}${suffix}`);
      } else {
        showToast(`${t(lang, 'toastProfileApplied')}: ${prof?.name ?? ''}`);
      }
    } catch (e) {
      showError(e);
    } finally {
      setBusy(false);
    }
  };

  const handleDeleteProfile = async (profileId: string) => {
    try {
      const updated = await ipc.deleteProfile(profileId);
      setProfiles(updated);
      if (activeProfileId === profileId) setActiveProfileId(null);
    } catch (e) {
      showError(e);
    }
  };

  const handleUpdateSettings = (patch: Partial<AppSettings>) => {
    settingsQueueRef.current?.enqueue(patch);
  };

  const handleAnimatedThemeToggle = (
    theme: 'light' | 'dark',
    origin?: { x: number; y: number },
  ) => {
    const prefersReducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    const doc = document as Document & {
      startViewTransition?: (cb: () => void) => {
        ready: Promise<void>;
        finished: Promise<void>;
      };
    };

    if (!origin || prefersReducedMotion || !doc.startViewTransition) {
      handleUpdateSettings({ theme });
      return;
    }

    const queue = settingsQueueRef.current;
    if (!queue) {
      handleUpdateSettings({ theme });
      return;
    }

    const transSeq = ++themeTransitionSeqRef.current;
    const endRadius = Math.hypot(
      Math.max(origin.x, window.innerWidth - origin.x),
      Math.max(origin.y, window.innerHeight - origin.y),
    );

    const root = document.documentElement;
    root.classList.add('is-theme-transitioning');

    const transition = doc.startViewTransition(() => {
      flushSync(() => {
        queue.enqueue({ theme }, { deferPersist: true });
      });
    });

    let persistPromise: Promise<void> | null = null;

    transition.ready
      .then(() => {
        root.animate(
          {
            clipPath: [
              `circle(0px at ${origin.x}px ${origin.y}px)`,
              `circle(${endRadius}px at ${origin.x}px ${origin.y}px)`,
            ],
          },
          {
            duration: 460,
            easing: 'cubic-bezier(0.22, 1, 0.36, 1)',
            pseudoElement: '::view-transition-new(root)',
          },
        );
        // Flip native Win32 DWM backdrop behind the opaque transition snapshots via the same rollback queue
        persistPromise = queue.flush();
      })
      .catch(() => {
        // Fallback if transition was skipped (e.g. rapid re-click)
        persistPromise = queue.flush();
      });

    transition.finished.finally(() => {
      const done = persistPromise ?? queue.flush();
      void done.finally(() => {
        if (transSeq === themeTransitionSeqRef.current) {
          root.classList.remove('is-theme-transitioning');
        }
      });
    });
  };

  const handleExportBackup = async () => {
    let fileToken: string | null;
    try {
      const picked = await ipc.pickAuthorizedFile('export_backup', 'audioflow-backup.json');
      fileToken = picked?.token ?? null;
    } catch (e) {
      showError(e);
      return;
    }
    if (!fileToken) return;
    try {
      await ipc.exportBackupFile(fileToken);
      showToast(t(lang, 'toastBackupExported'));
    } catch (e) {
      showError(e);
    }
  };

  const handlePickImportBackup = async () => {
    let fileToken: string | null;
    try {
      const picked = await ipc.pickAuthorizedFile('import_backup');
      fileToken = picked?.token ?? null;
    } catch (e) {
      showError(e);
      return;
    }
    if (!fileToken) return;
    setPendingConfirm({ type: 'import', fileToken });
  };

  const handleConfirmImportBackup = async (fileToken: string) => {
    try {
      const backup = await ipc.importBackupFile(fileToken);
      settingsQueueRef.current?.hydrate(backup.settings);
      setProfiles(backup.profiles);
      showToast(t(backup.settings.language, 'toastBackupImported'));
    } catch (e) {
      showError(e);
      // Re-sync authoritative backend settings & profiles so UI can never drift after a failed restore
      try {
        const [authoritativeSettings, authoritativeProfiles] = await Promise.all([
          ipc.getSettings(),
          ipc.listProfiles(),
        ]);
        settingsQueueRef.current?.hydrate(authoritativeSettings);
        setProfiles(authoritativeProfiles);
      } catch {
        // ignore secondary refresh error
      }
    }
  };

  const handleOpenDataDir = async () => {
    try {
      await ipc.openDataDir();
    } catch (e) {
      showError(e);
    }
  };

  const handleInstallSoftEq = async () => {
    setSoftEqProgress({
      stage: 'downloading',
      downloadedBytes: 0,
      totalBytes: 0,
      percent: null,
      message: null,
    });
    try {
      await ipc.installSoftEq();
    } catch (e) {
      setSoftEqProgress({
        stage: 'error',
        downloadedBytes: 0,
        totalBytes: 0,
        percent: null,
        message: formatUserError(e, langRef.current),
      });
    }
  };

  const handleCancelSoftEqInstall = async () => {
    try {
      await ipc.cancelSoftEqInstall();
    } catch {
      // ignore
    }
  };

  const handleInstallSoftEqFromFile = async () => {
    let fileToken: string | null;
    try {
      const picked = await ipc.pickAuthorizedFile('install_soft_eq');
      fileToken = picked?.token ?? null;
    } catch (e) {
      showError(e);
      return;
    }
    if (!fileToken) return;
    setSoftEqProgress({
      stage: 'installing',
      downloadedBytes: 0,
      totalBytes: 0,
      percent: null,
      message: null,
    });
    try {
      await ipc.installSoftEqFromFile(fileToken);
    } catch (e) {
      setSoftEqProgress({
        stage: 'error',
        downloadedBytes: 0,
        totalBytes: 0,
        percent: null,
        message: formatUserError(e, langRef.current),
      });
    }
  };

  const handleOpenSoftEqSelector = async () => {
    try {
      await ipc.openSoftEqSelector();
    } catch (e) {
      showError(e);
    }
  };

  const handleOpenSoftEqDownloadPage = async () => {
    try {
      await ipc.openSoftEqDownloadPage();
    } catch (e) {
      showError(e);
    }
  };

  const handleOpenSoftEqConfigDir = async () => {
    try {
      await ipc.openSoftEqConfigDir();
    } catch (e) {
      showError(e);
    }
  };

  const handleCheckForUpdates = async (channelOverride?: 'stable' | 'prerelease') => {
    if (checkingUpdateRef.current) return;
    checkingUpdateRef.current = true;
    setCheckingUpdate(true);
    setUpdateProgress(null);
    try {
      const res = await ipc.checkForUpdates(channelOverride ?? settingsRef.current.updateChannel);
      setUpdateInfo(res);
      if (res.hasUpdate) {
        showToast(`${t(settingsRef.current.language, 'aboutUpdateAvailable')} v${res.latestVersion}`);
      } else {
        showToast(`${t(settingsRef.current.language, 'aboutUpToDate')} (v${res.currentVersion})`);
      }
    } catch (e) {
      showError(e);
    } finally {
      checkingUpdateRef.current = false;
      setCheckingUpdate(false);
    }
  };

  const handleOpenExternalUrl = async (url: string) => {
    try {
      await ipc.openExternalUrl(url);
    } catch (e) {
      showError(e);
    }
  };

  const handleDownloadAndInstallUpdate = async () => {
    if (!updateInfo?.assetUrl || !updateInfo.assetName) {
      if (updateInfo?.releaseUrl) {
        await handleOpenExternalUrl(updateInfo.releaseUrl);
      }
      return;
    }
    setUpdateProgress({
      stage: 'downloading',
      downloadedBytes: 0,
      totalBytes: updateInfo.assetSize,
      percent: 0,
      message: null,
    });
    try {
      await ipc.downloadAndInstallUpdate(updateInfo.assetUrl, updateInfo.assetName);
    } catch (e) {
      setUpdateProgress({
        stage: 'error',
        downloadedBytes: 0,
        totalBytes: 0,
        percent: null,
        message: formatUserError(e, langRef.current),
      });
    }
  };

  const handleConfirmResetSettings = async () => {
    try {
      const defaults = await ipc.resetSettings();
      settingsQueueRef.current?.hydrate(defaults);
      showToast(t(defaults.language, 'toastSettingsReset'));
    } catch (e) {
      showError(e);
    }
  };

  // Memoized stable callbacks so dragging volume (`localVol`) never re-renders Sidebar / dashboards / PeqEditor
  const onToggleSidebarStable = useStableCallback(handleToggleSidebar);
  const onSelectDeviceStable = useStableCallback(handleSelectDevice);
  const onRefreshStable = useStableCallback(() => syncFromBackend({ forceRefresh: true }));
  const onOpenSettingsStable = useStableCallback(() => setView('settings'));

  const onSetGainModeStable = useStableCallback((gainMode: GainMode) =>
    applyHwPatchAuto((prev) => ({ ...prev, gainMode }), 40),
  );
  const onSetWorkModeStable = useStableCallback((dacWorkMode: DacWorkMode) =>
    applyHwPatchAuto((prev) => ({ ...prev, dacWorkMode }), 40),
  );
  const onSetFilterStable = useStableCallback((dacFilter: DacFilter) =>
    applyHwPatchAuto((prev) => ({ ...prev, dacFilter }), 40),
  );
  const onSetBalanceStable = useStableCallback((dacBalance: number) =>
    applyHwPatchAuto((prev) => ({ ...prev, dacBalance }), 260),
  );
  const onSetMicGainStable = useStableCallback((micGainDb: number) =>
    applyHwPatchAuto((prev) => ({ ...prev, micGainDb }), 260),
  );
  const onSetLedEnabledStable = useStableCallback((ledEnabled: boolean) =>
    applyHwPatchAuto((prev) => ({ ...prev, ledEnabled }), 40),
  );
  const onSetDreEnabledStable = useStableCallback((dreEnabled: boolean) =>
    applyHwPatchAuto((prev) => ({ ...prev, dreEnabled }), 40),
  );
  const onSetDepopEnabledStable = useStableCallback((depopEnabled: boolean) =>
    applyHwPatchAuto((prev) => ({ ...prev, depopEnabled }), 40),
  );
  const onSetExtraControlStable = useStableCallback((key: string, value: number) => {
    const spec = activeDevice?.capabilities?.extraControls?.find((c) => c.key === key);
    const debounceMs = key === 'hw_volume' ? 90 : spec?.kind === 'slider' ? 260 : 40;
    applyHwPatchAuto(
      (prev) => ({
        ...prev,
        extraValues: { ...(prev.extraValues ?? {}), [key]: value },
      }),
      debounceMs,
      Boolean(spec?.reloadsState),
    );
  });
  const onCommitExtraControlStable = useStableCallback((key: string, value: number) => {
    const dev = activeDevice;
    if (!dev) return;
    const spec = dev.capabilities?.extraControls?.find((c) => c.key === key);
    if (key !== 'hw_volume' || !spec || spec.kind !== 'slider') return;
    applyHwPatchAuto(
      (prev) => ({
        ...prev,
        extraValues: { ...(prev.extraValues ?? {}), [key]: value },
      }),
      0,
      false,
    );
    if (!dev.muted && value > spec.min) {
      const ep = dev.endpointId;
      window.setTimeout(() => {
        if (selectedIdRef.current === ep) {
          ipc.playVolumeChime(ep).catch(() => {});
        }
      }, 90);
    }
  });
  const onUploadDeviceImageStable = useStableCallback(handleUploadDeviceImage);
  const onResetDeviceImageStable = useStableCallback(handleResetDeviceImage);
  const onSetDefaultStable = useStableCallback(handleSetDefault);
  const onChangeFormatStable = useStableCallback(handleFormatChange);
  const onChangeVolumeStable = useStableCallback(handleVolumeDrag);
  const onCommitVolumeStable = useStableCallback(handleCommitVolume);
  const onToggleMuteStable = useStableCallback(handleToggleMute);
  const onOpenPeqConsoleStable = useStableCallback(() => setView('peq'));
  const onOpenExternalUrlStable = useStableCallback(handleOpenExternalUrl);
  const onInstallSoftEqStable = useStableCallback(handleInstallSoftEq);
  const onCancelSoftEqInstallStable = useStableCallback(handleCancelSoftEqInstall);
  const onInstallSoftEqFromFileStable = useStableCallback(handleInstallSoftEqFromFile);
  const onOpenSoftEqDownloadPageStable = useStableCallback(handleOpenSoftEqDownloadPage);
  const onRecheckSoftEqStable = useStableCallback(() => {
    setSoftEqProgress((prev) => (prev?.stage === 'error' ? null : prev));
    syncFromBackend({ forceRefresh: true });
  });

  const onSelectPeqSlotStable = useStableCallback(handleSelectPeqSlot);
  const onUndoPeqStable = useStableCallback(handleUndoPeq);
  const onRedoPeqStable = useStableCallback(handleRedoPeq);
  const onSelectTargetPresetStable = useStableCallback(handleSelectTargetPreset);
  const onSelectAbSlotStable = useStableCallback(handleSelectAbSlot);
  const onCopyAbToOtherStable = useStableCallback(handleCopyAbToOther);
  const onFlatBSlotStable = useStableCallback(handleFlatBSlot);
  const onToggleLoudnessMatchStable = useStableCallback(handleToggleLoudnessMatch);
  const onExportSharePngStable = useStableCallback(handleExportSharePng);
  const onTogglePeqEnabledStable = useStableCallback(handleTogglePeqEnabled);
  const onToggleAutoPreampStable = useStableCallback(handleToggleAutoPreamp);
  const onChangeGlobalGainStable = useStableCallback(handleChangeGlobalGain);
  const onChangeBandsStable = useStableCallback((bands: PeqBand[]) => applyBandMutation(bands));
  const onFlatPeqStable = useStableCallback(handleFlatPeq);
  const onRevertPeqStable = useStableCallback(handleRevertPeq);
  const onSaveFlashStable = useStableCallback(handleSaveFlash);
  const onImportAutoEqStable = useStableCallback(() => {
    setAutoEqText('');
    setAutoEqMode('import');
  });
  const onExportAutoEqStable = useStableCallback(handleOpenExportModal);
  const onOpenSoftEqSelectorStable = useStableCallback(handleOpenSoftEqSelector);

  const subtitleParts: string[] = [];
  if (activeDevice?.vid !== null && activeDevice?.vid !== undefined && activeDevice.pid !== null) {
    subtitleParts.push(
      `VID:${activeDevice.vid.toString(16).toUpperCase().padStart(4, '0')} · PID:${activeDevice.pid.toString(16).toUpperCase().padStart(4, '0')}`,
    );
  }
  if (draftHw?.firmwareVersion) subtitleParts.push(`FW v${draftHw.firmwareVersion}`);
  if (activeDevice?.manufacturer) subtitleParts.push(activeDevice.manufacturer);

  return (
    <div className="app-frame">
      <TitleBar
        lang={lang}
        theme={settings.theme}
        onToggleTheme={handleAnimatedThemeToggle}
      />

      {view === 'settings' ? (
        <Suspense fallback={null}>
          <SettingsPage
            settings={settings}
            devices={devices}
            profiles={profiles}
            busy={busy}
            onBack={() => setView('devices')}
            onUpdateSettings={handleUpdateSettings}
            onEditProfile={(p) => {
              setEditingProfile(p);
              setProfileModalOpen(true);
            }}
            onDeleteProfile={(p) => setPendingDeleteProfile(p)}
            onExportBackup={handleExportBackup}
            onImportBackup={handlePickImportBackup}
            onOpenDataDir={handleOpenDataDir}
            onRequestResetSettings={() => setPendingConfirm({ type: 'reset' })}
            onRescanDevices={() => syncFromBackend({ forceRefresh: true })}
            onNotify={showToast}
            softEqProgress={softEqProgress}
            onInstallSoftEq={handleInstallSoftEq}
            onCancelSoftEqInstall={handleCancelSoftEqInstall}
            onInstallSoftEqFromFile={handleInstallSoftEqFromFile}
            onOpenSoftEqSelector={handleOpenSoftEqSelector}
            onOpenSoftEqConfigDir={handleOpenSoftEqConfigDir}
            onOpenSoftEqDownloadPage={handleOpenSoftEqDownloadPage}
            updateInfo={updateInfo}
            checkingUpdate={checkingUpdate}
            updateProgress={updateProgress}
            onCheckForUpdates={handleCheckForUpdates}
            onDownloadAndInstallUpdate={handleDownloadAndInstallUpdate}
            onOpenExternalUrl={handleOpenExternalUrl}
          />
        </Suspense>
      ) : view === 'peq' && activeDevice && activeDevice.capabilities && draftHw ? (
        <div className="peq-console-shell">
          <header className="peq-console-topbar">
            <div className="peq-console-topbar-left">
              <button
                type="button"
                className="btn btn-sm peq-console-back-btn"
                onClick={() => setView('devices')}
              >
                <ArrowLeft size={15} aria-hidden="true" />
                <span>{t(lang, 'settingsBack')}</span>
              </button>
              <div className="peq-console-device-id">
                <span className="peq-console-device-name">{activeDevice.name}</span>
                <span
                  className={`badge ${activeDevice.capabilities.isSoftwareEq ? 'badge-soft-eq' : 'badge-hw'}`}
                >
                  {activeDevice.capabilities.isSoftwareEq ? (
                    <Sliders size={12} aria-hidden="true" />
                  ) : (
                    <Cpu size={12} aria-hidden="true" />
                  )}
                  <span>
                    {activeDevice.capabilities.isSoftwareEq
                      ? t(lang, 'softEqBadge')
                      : (activeDevice.capabilities.schemeLabel ?? activeDevice.capabilities.driverName)}
                  </span>
                </span>
              </div>
            </div>
            {subtitleParts.length > 0 && (
              <div className="peq-console-meta mono">{subtitleParts.join(' · ')}</div>
            )}
          </header>

          <ScrollArea className="peq-console-scroll" viewportClassName="peq-console-inner">
            <div className="peq-console-container">
              <Suspense fallback={null}>
                <PeqEditor
                  lang={lang}
                  endpointId={activeDevice.endpointId}
                  caps={activeDevice.capabilities}
                  peqSlot={draftHw.peqSlot}
                  switchingSlot={switchingSlot}
                  enabled={draftHw.peqEnabled}
                  globalGainDb={draftHw.globalGainDb}
                  bands={draftHw.bands}
                  autoPreamp={autoPreamp}
                  liveRamPreview={Boolean(
                    activeDevice.capabilities.supportsRamPreview && settings.peqLiveRamPreview,
                  )}
                  dirty={peqDirty}
                  saving={savingFlash}
                  canUndo={peqUndoStack.length > 0}
                  canRedo={peqRedoStack.length > 0}
                  overlay={curveOverlay}
                  targetPresetId={targetPresetId}
                  viewMode={chartViewMode}
                  abSlot={abSlot}
                  loudnessMatch={loudnessMatch}
                  loudnessCompDb={loudnessCompDb}
                  onSelectPeqSlot={onSelectPeqSlotStable}
                  onUndo={onUndoPeqStable}
                  onRedo={onRedoPeqStable}
                  onSelectTargetPreset={onSelectTargetPresetStable}
                  onChangeViewMode={setChartViewMode}
                  onSelectAbSlot={onSelectAbSlotStable}
                  onCopyAbToOther={onCopyAbToOtherStable}
                  onFlatBSlot={onFlatBSlotStable}
                  onToggleLoudnessMatch={onToggleLoudnessMatchStable}
                  onExportSharePng={onExportSharePngStable}
                  onToggleEnabled={onTogglePeqEnabledStable}
                  onToggleAutoPreamp={onToggleAutoPreampStable}
                  onChangeGlobalGain={onChangeGlobalGainStable}
                  onChangeBands={onChangeBandsStable}
                  onFlat={onFlatPeqStable}
                  onRevert={onRevertPeqStable}
                  onSaveFlash={onSaveFlashStable}
                  onImportAutoEq={onImportAutoEqStable}
                  onExportAutoEq={onExportAutoEqStable}
                  onNotify={showToast}
                  enhancementsDisabled={Boolean(activeDevice.softEqStatus?.enhancementsDisabled)}
                  onOpenSoftEqSelector={
                    activeDevice.capabilities.isSoftwareEq
                      ? onOpenSoftEqSelectorStable
                      : undefined
                  }
                />
              </Suspense>
            </div>
          </ScrollArea>
        </div>
      ) : (
        <div className="app-shell">
          <Sidebar
            lang={lang}
            collapsed={sidebarCollapsed}
            devices={visibleDevices}
            selectedEndpointId={activeDevice?.endpointId ?? null}
            showSystemAudioBadge={settings.showSystemAudioBadge}
            hiddenNonHwCount={hiddenNonHwCount}
            hasUpdate={Boolean(updateInfo?.hasUpdate)}
            busy={busy}
            onToggleCollapse={onToggleSidebarStable}
            onSelectDevice={onSelectDeviceStable}
            onRefresh={onRefreshStable}
            onOpenSettings={onOpenSettingsStable}
          />

          <main className="workspace-main">
            <ScrollArea
              className="workspace-scroll"
              viewportClassName={
                settings.dashboardLayout === 'immersive' && activeDevice
                  ? 'workspace-inner is-immersive'
                  : 'workspace-inner'
              }
            >
              {!activeDevice ? (
                <div className="card empty-state">
                  <Info size={22} />
                  <div>
                    {hiddenNonHwCount > 0 ? t(lang, 'noHwDevicesFiltered') : t(lang, 'noDevices')}
                  </div>
                </div>
              ) : (() => {
                const DashboardView =
                  settings.dashboardLayout === 'immersive'
                    ? DeviceImmersiveDashboard
                    : DeviceBentoDashboard;
                return (
                  <div
                    className={
                      settings.dashboardLayout === 'immersive'
                        ? 'workspace-content is-immersive'
                        : 'workspace-content'
                    }
                  >
                    <Suspense fallback={null}>
                      <DashboardView
                    lang={lang}
                    device={activeDevice}
                    hw={draftHw}
                    deviceImage={deviceImages[activeDevice.deviceKey] ?? null}
                    localVol={localVol}
                    safeVolumeMaxPercent={
                      settings.safeVolumeLimitEnabled &&
                      activeDevice.capabilities &&
                      !activeDevice.capabilities.isSoftwareEq
                        ? settings.safeVolumeLimitPercent
                        : null
                    }
                    busy={busy}
                    peqDirty={peqDirty}
                    hwSyncing={savingHw}
                    visibility={{
                      format: settings.dashboardShowFormat,
                      amp: settings.dashboardShowAmp,
                      dacFilter: settings.dashboardShowDacFilter,
                      balance: settings.dashboardShowBalance,
                      micGain: settings.dashboardShowMicGain,
                      peq: settings.dashboardShowPeq,
                    }}
                    needsLunaGuide={needsTanchjimLibusb0Guide(activeDevice)}
                    softEqProgress={softEqProgress}
                    presetsSlot={
                      <>
                        <button
                          type="button"
                          className={`btn btn-sm header-preset-trigger ${activeProfile ? 'is-active' : ''} ${presetsPopoverOpen ? 'is-open' : ''}`}
                          popoverTarget="af-presets-popover"
                          aria-expanded={presetsPopoverOpen}
                          aria-controls="af-presets-popover"
                        >
                          {activeProfile?.autoApplyOnConnect ? (
                            <Zap size={14} />
                          ) : (
                            <Bookmark size={14} />
                          )}
                          <span className="header-preset-label">
                            {activeProfile ? activeProfile.name : t(lang, 'presetListTitle')}
                          </span>
                          <ChevronDown size={13} className="header-preset-chevron" aria-hidden="true" />
                        </button>

                        <div
                          id="af-presets-popover"
                          ref={presetsPopoverRef}
                          popover="auto"
                          className="presets-popover"
                        >
                          <div className="presets-popover-header">
                            <span className="presets-popover-title">
                              <Bookmark size={14} />
                              <span>{t(lang, 'presetListTitle')}</span>
                            </span>
                            <span className="badge badge-sys mono">{deviceProfiles.length}</span>
                          </div>

                          {deviceProfiles.length === 0 ? (
                            <div className="presets-popover-empty">
                              <p>{t(lang, 'presetEmptyHint')}</p>
                              <button
                                type="button"
                                className="btn btn-sm btn-primary"
                                onClick={() => {
                                  hidePresetsPopover();
                                  setEditingProfile(null);
                                  setProfileModalOpen(true);
                                }}
                              >
                                <BookmarkPlus size={14} />
                                <span>{t(lang, 'newProfile')}</span>
                              </button>
                            </div>
                          ) : (
                            <div className="preset-list">
                              {deviceProfiles.map((p) => {
                                const isActive = activeProfileId === p.id;
                                const summaryParts = formatProfileSummaryParts(p, lang);
                                return (
                                  <div key={p.id} className={`preset-row ${isActive ? 'is-active' : ''}`}>
                                    <div className="preset-row-info">
                                      <div className="preset-row-title-line">
                                        <span className="preset-row-name">{p.name}</span>
                                        {isActive && (
                                          <span className="badge badge-hw">{t(lang, 'presetActive')}</span>
                                        )}
                                        {p.autoApplyOnConnect && (
                                          <span className="badge badge-ok">
                                            <Zap size={12} />
                                            <span>{t(lang, 'presetAutoBadge')}</span>
                                          </span>
                                        )}
                                        {p.triggerProcesses && p.triggerProcesses.length > 0 && (
                                          <span className="badge badge-sys mono">
                                            <AppWindow size={12} />
                                            <span>
                                              {p.triggerProcesses.length === 1
                                                ? p.triggerProcesses[0]
                                                : `${p.triggerProcesses[0]} +${p.triggerProcesses.length - 1}`}
                                            </span>
                                          </span>
                                        )}
                                      </div>
                                      {summaryParts.length > 0 && (
                                        <div className="preset-row-meta mono">
                                          {summaryParts.join(' · ')}
                                        </div>
                                      )}
                                    </div>
                                    <div className="preset-row-actions">
                                      <button
                                        type="button"
                                        className={`btn btn-sm ${isActive ? 'btn-primary' : ''}`}
                                        disabled={busy}
                                        onClick={() => {
                                          hidePresetsPopover();
                                          handleApplyProfile(p.id);
                                        }}
                                      >
                                        <Check size={14} />
                                        <span>{isActive ? t(lang, 'presetActive') : t(lang, 'presetApply')}</span>
                                      </button>
                                      <button
                                        type="button"
                                        className="btn btn-sm"
                                        onClick={() => {
                                          hidePresetsPopover();
                                          setEditingProfile(p);
                                          setProfileModalOpen(true);
                                        }}
                                      >
                                        <Pencil size={13} />
                                        <span>{t(lang, 'edit')}</span>
                                      </button>
                                      <button
                                        type="button"
                                        className="btn btn-sm preset-btn-del"
                                        onClick={() => {
                                          hidePresetsPopover();
                                          setPendingDeleteProfile(p);
                                        }}
                                      >
                                        <Trash2 size={13} />
                                        <span>{t(lang, 'delete')}</span>
                                      </button>
                                    </div>
                                  </div>
                                );
                              })}
                            </div>
                          )}
                        </div>

                        <button
                          type="button"
                          className="btn btn-sm"
                          onClick={() => {
                            setEditingProfile(null);
                            setProfileModalOpen(true);
                          }}
                        >
                          <BookmarkPlus size={14} />
                          <span>{t(lang, 'newProfile')}</span>
                        </button>
                      </>
                    }
                    onUploadDeviceImage={onUploadDeviceImageStable}
                    onResetDeviceImage={onResetDeviceImageStable}
                    onSetDefaultDevice={onSetDefaultStable}
                    onChangeFormat={onChangeFormatStable}
                    onChangeVolume={onChangeVolumeStable}
                    onCommitVolume={onCommitVolumeStable}
                    onToggleMute={onToggleMuteStable}
                    onSetBalance={onSetBalanceStable}
                    onSetGainMode={onSetGainModeStable}
                    onSetWorkMode={onSetWorkModeStable}
                    onSetFilter={onSetFilterStable}
                    onSetLedEnabled={onSetLedEnabledStable}
                    onSetDreEnabled={onSetDreEnabledStable}
                    onSetDepopEnabled={onSetDepopEnabledStable}
                    onSetMicGain={onSetMicGainStable}
                    onSetExtraControl={onSetExtraControlStable}
                    onCommitExtraControl={onCommitExtraControlStable}
                    onTogglePeqEnabled={onTogglePeqEnabledStable}
                    onOpenPeqConsole={onOpenPeqConsoleStable}
                    onOpenExternalUrl={onOpenExternalUrlStable}
                    onInstallSoftEq={onInstallSoftEqStable}
                    onCancelSoftEqInstall={onCancelSoftEqInstallStable}
                    onInstallSoftEqFromFile={onInstallSoftEqFromFileStable}
                    onOpenSoftEqDownloadPage={onOpenSoftEqDownloadPageStable}
                    onOpenSoftEqSelector={onOpenSoftEqSelectorStable}
                    onRecheckSoftEq={onRecheckSoftEqStable}
                  />
                    </Suspense>
                  </div>
                );
              })()}
            </ScrollArea>
          </main>
        </div>
      )}

      <ProfileModal
        lang={lang}
        open={profileModalOpen}
        device={activeDevice}
        draftHw={draftHw}
        existingProfiles={deviceProfiles}
        editingProfile={editingProfile}
        onClose={() => {
          setProfileModalOpen(false);
          setEditingProfile(null);
        }}
        onSave={handleSaveProfile}
      />

      {autoEqMounted && (
        <Suspense fallback={null}>
          <AutoEqModal
            lang={lang}
            mode={autoEqMode}
            initialText={autoEqText}
            caps={activeDevice?.capabilities ?? null}
            bandCount={draftHw?.bands.length ?? activeDevice?.capabilities?.peqBands ?? 0}
            onClose={() => setAutoEqMode(null)}
            onImportText={handleImportAutoEqText}
            onImportFromFile={handleImportAutoEqFromFile}
            onExportToFile={handleExportToFile}
            onApplyOnlineEntry={handleApplyOnlineAutoEq}
            onApplyFitResult={handleApplyFitResult}
            onNotify={showToast}
          />
        </Suspense>
      )}

      {shareMounted && activeDevice && draftHw && (
        <Suspense fallback={null}>
          <ShareCardModal
            lang={lang}
            open={shareModalOpen}
            deviceName={activeDevice.name}
            initialSubtitle={
              shareCurveLabel ??
              activeProfile?.name ??
              activeDevice.capabilities?.driverName ??
              'Parametric EQ'
            }
            initialTheme={
              settings.theme === 'dark' ||
              (settings.theme === 'system' &&
                window.matchMedia('(prefers-color-scheme: dark)').matches)
                ? 'dark'
                : 'light'
            }
            preampDb={draftHw.globalGainDb}
            bands={draftHw.bands}
            overlay={curveOverlay}
            viewMode={chartViewMode}
            onClose={() => setShareModalOpen(false)}
            onSavePng={handleSaveShareCardPng}
            onNotify={showToast}
          />
        </Suspense>
      )}

      <ConfirmModal
        lang={lang}
        open={pendingDeleteProfile !== null}
        title={t(lang, 'confirmDeleteTitle')}
        message={formatDeleteProfileMessage(
          lang,
          (pendingDeleteProfile ?? lastDeleteProfileRef.current)?.name ?? '',
        )}
        onClose={() => setPendingDeleteProfile(null)}
        onConfirm={() => {
          if (pendingDeleteProfile) handleDeleteProfile(pendingDeleteProfile.id);
        }}
      />

      {(() => {
        const displayConfirm = pendingConfirm ?? lastConfirmRef.current;
        return (
          <ConfirmModal
            lang={lang}
            open={pendingConfirm !== null}
            title={
              displayConfirm?.type === 'import'
                ? t(lang, 'confirmImportTitle')
                : displayConfirm?.type === 'switchDevice'
                  ? t(lang, 'confirmSwitchDeviceTitle')
                  : displayConfirm?.type === 'writeOnlyCommit'
                    ? t(lang, 'confirmWriteOnlyTitle')
                    : t(lang, 'confirmResetTitle')
            }
            message={
              displayConfirm?.type === 'import'
                ? t(lang, 'confirmImportMsg')
                : displayConfirm?.type === 'switchDevice'
                  ? t(lang, 'confirmSwitchDeviceMsg')
                  : displayConfirm?.type === 'writeOnlyCommit'
                    ? t(lang, 'confirmWriteOnlyMsg')
                    : t(lang, 'confirmResetMsg')
            }
            confirmLabel={
              displayConfirm?.type === 'import'
                ? t(lang, 'importBackupBtn')
                : displayConfirm?.type === 'switchDevice'
                  ? t(lang, 'discardAndSwitch')
                  : displayConfirm?.type === 'writeOnlyCommit'
                    ? t(lang, 'confirmWriteOnlyBtn')
                    : t(lang, 'resetSettingsBtn')
            }
            danger={displayConfirm?.type !== 'import'}
            onClose={() => setPendingConfirm(null)}
            onConfirm={() => {
              if (pendingConfirm?.type === 'reset') {
                handleConfirmResetSettings();
              } else if (pendingConfirm?.type === 'import') {
                handleConfirmImportBackup(pendingConfirm.fileToken);
              } else if (pendingConfirm?.type === 'switchDevice') {
                performSelectDevice(pendingConfirm.endpointId, true);
              } else if (pendingConfirm?.type === 'writeOnlyCommit') {
                confirmWriteOnlyAndSave();
              }
            }}
          />
        );
      })()}

      <Toaster theme={settings.theme} />
    </div>
  );
}
