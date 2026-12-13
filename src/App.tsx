import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { open as openFileDialog, save as saveFileDialog } from '@tauri-apps/plugin-dialog';
import {
  Bookmark,
  BookmarkPlus,
  Check,
  ChevronDown,
  Cpu,
  ExternalLink,
  Info,
  Pencil,
  RefreshCw,
  Sliders,
  Trash2,
  Zap,
} from 'lucide-react';
import { AudioFormatBar } from './components/AudioFormatBar';
import { AutoEqModal } from './components/AutoEqModal';
import { ConfirmModal } from './components/ConfirmModal';
import { HardwarePanel } from './components/HardwarePanel';
import { PeqEditor } from './components/PeqEditor';
import { ProfileModal } from './components/ProfileModal';
import { ScrollArea } from './components/ScrollArea';
import { SettingsPage } from './components/SettingsPage';
import { Sidebar } from './components/Sidebar';
import { SoftEqSetupCard } from './components/SoftEqSetupCard';
import { TitleBar } from './components/TitleBar';
import { formatDeleteProfileMessage, t, type Lang } from './i18n';
import {
  computeCombinedCurve,
  computePerceptualLoudnessDb,
  recommendedPreampDb,
} from './lib/biquad';
import { renderShareCardPng } from './lib/sharePng';
import {
  deviceMatchesProfile,
  formatProfileSummaryParts,
  isHwControlsDirty,
  isPeqDirty,
  mergeHwControls,
  needsTanchjimLibusb0Guide,
} from './lib/hardware';
import type {
  AppSettings,
  AppUpdateProgress,
  AudioFormat,
  AutoEqImportResult,
  AutoEqIndexEntry,
  ConfigBackup,
  CurveOverlayData,
  EqFitResult,
  HardwareState,
  PeqBand,
  PeqSlotSnapshot,
  SceneProfile,
  SoftEqInstallProgress,
  UnifiedDevice,
  UpdateCheckResult,
} from './types';

const DEFAULT_SETTINGS: AppSettings = {
  theme: 'system',
  language: 'zh-CN',
  showSystemAudioBadge: true,
  hideNonHardwareDevices: false,
  rememberWindowBounds: true,
  windowBounds: null,
  startAlwaysOnTop: false,
  closeToTray: true,
  autostart: false,
  startToTray: false,
  trayShowProfiles: true,
  trayShowGain: true,
  trayShowLed: true,
  trayShowFormats: true,
  autoApplyOnConnect: true,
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
  const [savingHw, setSavingHw] = useState(false);
  const [savingFlash, setSavingFlash] = useState(false);
  const [softEqProgress, setSoftEqProgress] = useState<SoftEqInstallProgress | null>(null);
  const [updateInfo, setUpdateInfo] = useState<UpdateCheckResult | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [updateProgress, setUpdateProgress] = useState<AppUpdateProgress | null>(null);
  const [toast, setToast] = useState<string | null>(null);

  const [profileModalOpen, setProfileModalOpen] = useState(false);
  const [editingProfile, setEditingProfile] = useState<SceneProfile | null>(null);
  const [presetsPopoverOpen, setPresetsPopoverOpen] = useState(false);

  // Target curve overlay, deviation view, A/B loudness-matched compare, and share card label
  const [curveOverlay, setCurveOverlay] = useState<CurveOverlayData | null>(null);
  const [targetPresetId, setTargetPresetId] = useState<string>('none');
  const [chartViewMode, setChartViewMode] = useState<'response' | 'deviation'>('response');
  const [abSlot, setAbSlot] = useState<'A' | 'B'>('A');
  const [abOtherSlot, setAbOtherSlot] = useState<PeqSlotSnapshot | null>(null);
  const [loudnessMatch, setLoudnessMatch] = useState(false);
  const [shareCurveLabel, setShareCurveLabel] = useState<string | null>(null);
  const presetsPopoverRef = useRef<HTMLDivElement | null>(null);
  const [view, setView] = useState<'devices' | 'settings'>('devices');
  const [autoEqMode, setAutoEqMode] = useState<'import' | 'export' | null>(null);
  const [autoEqText, setAutoEqText] = useState('');
  const [pendingDeleteProfile, setPendingDeleteProfile] = useState<SceneProfile | null>(null);
  const [pendingConfirm, setPendingConfirm] = useState<
    | { type: 'reset' }
    | { type: 'import'; filePath: string }
    | { type: 'switchDevice'; endpointId: string }
    | null
  >(null);
  const [sidebarCollapsed, setSidebarCollapsed] = useState<boolean>(() => {
    try {
      return localStorage.getItem('audioflow-sidebar') === 'collapsed';
    } catch {
      return false;
    }
  });

  const ramTimerRef = useRef<number | null>(null);
  const toastTimerRef = useRef<number | null>(null);
  const volTimerRef = useRef<number | null>(null);
  const pendingVolRef = useRef<number>(1);
  const settingsRef = useRef<AppSettings>(DEFAULT_SETTINGS);
  const settingsSeqRef = useRef(0);
  const selectedIdRef = useRef<string | null>(null);
  const dirtyRef = useRef(false);
  const busyRef = useRef(false);
  const checkingUpdateRef = useRef(false);
  const lastFocusSyncRef = useRef(0);
  const syncSeqRef = useRef(0);

  const lang: Lang = settings.language;

  useEffect(() => {
    document.documentElement.lang = lang;
  }, [lang]);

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

  const hwDirty = useMemo(() => isHwControlsDirty(committedHw, draftHw), [committedHw, draftHw]);
  const peqDirty = useMemo(() => isPeqDirty(committedHw, draftHw), [committedHw, draftHw]);

  selectedIdRef.current = activeDevice?.endpointId ?? null;
  dirtyRef.current = hwDirty || peqDirty;
  busyRef.current = busy || savingHw || savingFlash;
  settingsRef.current = settings;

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
    return () => el.removeEventListener('toggle', onToggle);
  }, [activeDevice?.endpointId, view]);

  const clearRamTimer = useCallback(() => {
    if (ramTimerRef.current !== null) {
      window.clearTimeout(ramTimerRef.current);
      ramTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    return () => {
      clearRamTimer();
      if (toastTimerRef.current !== null) window.clearTimeout(toastTimerRef.current);
      if (volTimerRef.current !== null) window.clearTimeout(volTimerRef.current);
    };
  }, [clearRamTimer]);

  const showToast = useCallback((msg: string) => {
    setToast(msg);
    if (toastTimerRef.current !== null) window.clearTimeout(toastTimerRef.current);
    toastTimerRef.current = window.setTimeout(() => setToast(null), 2600);
  }, []);

  const resetActiveHardware = useCallback(
    (dev: UnifiedDevice | null) => {
      clearRamTimer();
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
    [clearRamTimer],
  );

  const syncFromBackend = useCallback(
    async (opts: { forceRefresh?: boolean; isInitial?: boolean } = {}) => {
      const { forceRefresh = false, isInitial = false } = opts;
      const seq = ++syncSeqRef.current;
      if (forceRefresh || isInitial) setBusy(true);
      try {
        const [devs, profs, sets] = await Promise.all([
          invoke<UnifiedDevice[]>(forceRefresh ? 'refresh_devices' : 'list_devices'),
          invoke<SceneProfile[]>('list_profiles'),
          isInitial ? invoke<AppSettings>('get_settings') : Promise.resolve(null),
        ]);
        if (seq !== syncSeqRef.current) return;
        setDevices(devs);
        setProfiles(profs);
        const effSettings = sets ?? settingsRef.current;
        if (sets) {
          setSettings(sets);
          setAutoPreamp(sets.autoPreampDefault);
          applyThemeToDocument(sets.theme);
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
          // Background event (e.g. tray gain toggle): only sync hardware if user has no unsaved edits
          if (!dirtyRef.current) {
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
    [resetActiveHardware, showToast],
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
        if (payload.endpointId === selectedIdRef.current && volTimerRef.current === null) {
          setLocalVol(payload.volume);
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
    invoke<UpdateCheckResult | null>('get_cached_update')
      .then((cached) => {
        if (cached) setUpdateInfo(cached);
      })
      .catch(() => {});

    // Silently re-read hardware HID registers when returning from external tools (e.g. browser WalkPlay)
    const onWindowFocus = () => {
      const now = Date.now();
      if (now - lastFocusSyncRef.current < 1500) return;
      if (dirtyRef.current || busyRef.current) return;
      lastFocusSyncRef.current = now;
      const seq = ++syncSeqRef.current;
      invoke<UnifiedDevice[]>('refresh_devices')
        .then((devs) => {
          if (seq !== syncSeqRef.current) return;
          setDevices(devs);
          if (!dirtyRef.current && !busyRef.current) {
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
    };
  }, [syncFromBackend, showToast]);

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

  const scheduleRamPreview = useCallback(
    (endpointId: string, gainDb: number, bands: PeqBand[], instantCommit = false) => {
      clearRamTimer();
      ramTimerRef.current = window.setTimeout(async () => {
        ramTimerRef.current = null;
        try {
          await invoke('apply_peq_ram', {
            endpointId,
            globalGainDb: gainDb,
            bands,
          });
          // Instant-commit devices (RME / miniDSP / JDS / Shanling / BLE·SPP) persist on write:
          // keep committed baseline synced so UI does not falsely show "unsaved" or nag on switch.
          if (instantCommit && selectedIdRef.current === endpointId) {
            const committedBands = structuredClone(bands);
            setCommittedHw((prev) =>
              prev ? { ...prev, globalGainDb: gainDb, bands: committedBands } : prev,
            );
          }
        } catch (e) {
          showToast(String(e));
        }
      }, 160);
    },
    [clearRamTimer, showToast],
  );

  const performSelectDevice = async (endpointId: string, revertUnsavedRam: boolean) => {
    clearRamTimer();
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
      invoke('apply_peq_ram', {
        endpointId: activeDevice.endpointId,
        globalGainDb: committedHw.globalGainDb,
        bands: committedHw.bands,
      }).catch(() => {});
    }
    setSelectedId(endpointId);
    setCurveOverlay(null);
    setTargetPresetId('none');
    setChartViewMode('response');
    setAbSlot('A');
    setAbOtherSlot(null);
    setLoudnessMatch(false);
    setShareCurveLabel(null);
    setActiveProfileId(null);
    const target = devices.find((d) => d.endpointId === endpointId) ?? null;
    resetActiveHardware(target);
    try {
      await invoke('select_device', { endpointId });
    } catch (e) {
      showToast(String(e));
    }
  };

  const handleSelectDevice = async (endpointId: string) => {
    if (endpointId === activeDevice?.endpointId) return;
    if (hwDirty || peqDirty) {
      setPendingConfirm({ type: 'switchDevice', endpointId });
      return;
    }
    await performSelectDevice(endpointId, false);
  };

  const handleFormatChange = async (format: AudioFormat) => {
    if (!activeDevice) return;
    try {
      await invoke('set_audio_format', { endpointId: activeDevice.endpointId, format });
      setDevices((prev) =>
        prev.map((d) =>
          d.endpointId === activeDevice.endpointId ? { ...d, currentFormat: format } : d,
        ),
      );
      setActiveProfileId(null);
      showToast(t(lang, 'toastFormatChanged'));
    } catch (e) {
      showToast(String(e));
    }
  };

  const handleVolumeDrag = (vol: number) => {
    setLocalVol(vol);
    pendingVolRef.current = vol;
    if (!activeDevice) return;
    const ep = activeDevice.endpointId;
    if (volTimerRef.current === null) {
      volTimerRef.current = window.setTimeout(() => {
        volTimerRef.current = null;
        invoke('set_volume', { endpointId: ep, volume: pendingVolRef.current }).catch(() => {});
      }, 50);
    }
  };

  const handleCommitVolume = async (vol: number) => {
    if (!activeDevice) return;
    if (volTimerRef.current !== null) {
      window.clearTimeout(volTimerRef.current);
      volTimerRef.current = null;
    }
    try {
      const applied = await invoke<number>('set_volume', { endpointId: activeDevice.endpointId, volume: vol });
      setLocalVol(applied);
      setDevices((prev) =>
        prev.map((d) => (d.endpointId === activeDevice.endpointId ? { ...d, volume: applied } : d)),
      );
    } catch (e) {
      showToast(String(e));
    }
  };

  const handleToggleMute = async () => {
    if (!activeDevice) return;
    const nextMuted = !activeDevice.muted;
    try {
      await invoke('set_mute', { endpointId: activeDevice.endpointId, muted: nextMuted });
      setDevices((prev) =>
        prev.map((d) =>
          d.endpointId === activeDevice.endpointId ? { ...d, muted: nextMuted } : d,
        ),
      );
    } catch (e) {
      showToast(String(e));
    }
  };

  const handleSetDefault = async () => {
    if (!activeDevice) return;
    try {
      await invoke('set_default_device', { endpointId: activeDevice.endpointId });
      setDevices((prev) =>
        prev.map((d) => ({ ...d, isDefault: d.endpointId === activeDevice.endpointId })),
      );
      showToast(t(lang, 'toastDefaultSet'));
    } catch (e) {
      showToast(String(e));
    }
  };

  // Hardware controls — stage in draftHw, batch-apply changed registers on Save
  const stageHwPatch = (patch: Partial<HardwareState>) => {
    setDraftHw((prev) => (prev ? { ...prev, ...patch } : prev));
    setActiveProfileId(null);
  };

  const handleRevertHwControls = () => {
    if (!committedHw || !draftHw) return;
    setDraftHw(mergeHwControls(draftHw, committedHw));
    showToast(t(lang, 'toastHwReverted'));
  };

  const updateDeviceHardware = useCallback((endpointId: string, hw: HardwareState) => {
    setDevices((prev) =>
      prev.map((d) => (d.endpointId === endpointId ? { ...d, hardware: structuredClone(hw) } : d)),
    );
  }, []);

  const handleSaveHwControls = async () => {
    if (!activeDevice || !draftHw || !committedHw || savingHw || savingFlash) return;
    const ep = activeDevice.endpointId;
    const ledTurnedOn = committedHw.ledEnabled === false && draftHw.ledEnabled === true;
    const reloadsAll = (activeDevice.capabilities?.extraControls ?? []).some(
      (c) =>
        c.reloadsState &&
        (committedHw.extraValues?.[c.key] ?? null) !== (draftHw.extraValues?.[c.key] ?? null),
    );
    if (reloadsAll) {
      clearRamTimer();
    }
    setSavingHw(true);
    try {
      const updated = await invoke<HardwareState>('apply_hardware_controls', {
        endpointId: ep,
        patch: {
          gainMode: draftHw.gainMode,
          dacWorkMode: draftHw.dacWorkMode,
          dacFilter: draftHw.dacFilter,
          dacBalance: draftHw.dacBalance,
          micGainDb: draftHw.micGainDb,
          ledEnabled: draftHw.ledEnabled,
          dreEnabled: draftHw.dreEnabled ?? null,
          depopEnabled: draftHw.depopEnabled ?? null,
          extraValues: draftHw.extraValues ?? {},
        },
      });
      if (selectedIdRef.current !== ep) {
        updateDeviceHardware(ep, updated);
        return;
      }
      if (reloadsAll) {
        clearRamTimer();
        setAbSlot('A');
        setAbOtherSlot(null);
        setLoudnessMatch(false);
        const fresh = structuredClone(updated);
        setCommittedHw(fresh);
        setDraftHw(structuredClone(fresh));
        updateDeviceHardware(ep, fresh);
      } else {
        // Merge ONLY hardware register fields so any unsaved PEQ draft stays intact
        setCommittedHw((prev) => {
          const merged = prev ? mergeHwControls(prev, updated) : updated;
          updateDeviceHardware(ep, merged);
          return merged;
        });
        setDraftHw((prev) => (prev ? mergeHwControls(prev, updated) : updated));
      }
      showToast(t(lang, ledTurnedOn ? 'toastLedEnabledHint' : 'toastHwSaved'));
    } catch (e) {
      showToast(String(e));
    } finally {
      setSavingHw(false);
    }
  };

  // Loudness compensation delta (dB <= 0) when A/B Loudness Match is enabled
  const loudnessCompDb = useMemo(() => {
    if (!loudnessMatch || !draftHw || !abOtherSlot) return 0;
    const curL = computePerceptualLoudnessDb(draftHw.bands, draftHw.globalGainDb);
    const otherL = computePerceptualLoudnessDb(abOtherSlot.bands, abOtherSlot.globalGainDb);
    const targetL = Math.min(curL, otherL);
    return Math.round((targetL - curL) * 10) / 10;
  }, [loudnessMatch, draftHw, abOtherSlot]);

  const effectiveLiveGain = useCallback(
    (rawGain: number, bands: PeqBand[], other: PeqSlotSnapshot | null, matchOn: boolean): number => {
      if (!matchOn || !other) return rawGain;
      const curL = computePerceptualLoudnessDb(bands, rawGain);
      const otherL = computePerceptualLoudnessDb(other.bands, other.globalGainDb);
      const delta = Math.min(0, Math.min(curL, otherL) - curL);
      return Math.max(-12, Math.min(12, Math.round((rawGain + delta) * 10) / 10));
    },
    [],
  );

  const triggerLiveRamPreview = useCallback(
    (
      dev: UnifiedDevice,
      rawGain: number,
      bands: PeqBand[],
      other: PeqSlotSnapshot | null,
      matchOn: boolean,
    ) => {
      if (!dev.capabilities?.supportsRamPreview || !settingsRef.current.peqLiveRamPreview) return;
      const sendGain = effectiveLiveGain(rawGain, bands, other, matchOn);
      scheduleRamPreview(
        dev.endpointId,
        sendGain,
        bands,
        Boolean(dev.capabilities.instantCommit && !matchOn),
      );
    },
    [effectiveLiveGain, scheduleRamPreview],
  );

  // PEQ editing — debounced RAM live preview + true Revert-to-committed + explicit Flash commit
  const applyBandMutation = (nextBands: PeqBand[], explicitGain?: number) => {
    if (!activeDevice || !draftHw) return;
    let nextGain = explicitGain ?? draftHw.globalGainDb;
    if (autoPreamp && explicitGain === undefined) {
      const { maxPositiveDb } = computeCombinedCurve(nextBands);
      nextGain = recommendedPreampDb(maxPositiveDb);
    }
    setDraftHw({ ...draftHw, bands: nextBands, globalGainDb: nextGain });
    setActiveProfileId(null);
    triggerLiveRamPreview(activeDevice, nextGain, nextBands, abOtherSlot, loudnessMatch);
  };

  const handleChangeGlobalGain = (gainDb: number) => {
    if (!activeDevice || !draftHw) return;
    setDraftHw({ ...draftHw, globalGainDb: gainDb });
    setActiveProfileId(null);
    triggerLiveRamPreview(activeDevice, gainDb, draftHw.bands, abOtherSlot, loudnessMatch);
  };

  const handleToggleAutoPreamp = (nextAuto: boolean) => {
    setAutoPreamp(nextAuto);
    if (nextAuto && activeDevice && draftHw) {
      const { maxPositiveDb } = computeCombinedCurve(draftHw.bands);
      const nextGain = recommendedPreampDb(maxPositiveDb);
      if (nextGain !== draftHw.globalGainDb) {
        setDraftHw({ ...draftHw, globalGainDb: nextGain });
        setActiveProfileId(null);
        triggerLiveRamPreview(activeDevice, nextGain, draftHw.bands, abOtherSlot, loudnessMatch);
      }
    }
  };

  const makeFlatSnapshot = (bands: PeqBand[]): PeqSlotSnapshot => ({
    bands: bands.map((b) => ({ ...b, gain: 0, filterType: 'PK' as const, enabled: true })),
    globalGainDb: 0,
  });

  const handleSelectAbSlot = (targetSlot: 'A' | 'B') => {
    if (!activeDevice || !draftHw || targetSlot === abSlot) return;
    const prevActive: PeqSlotSnapshot = {
      bands: structuredClone(draftHw.bands),
      globalGainDb: draftHw.globalGainDb,
    };
    const nextActive = abOtherSlot ?? makeFlatSnapshot(draftHw.bands);
    setAbSlot(targetSlot);
    setAbOtherSlot(prevActive);
    setDraftHw({ ...draftHw, bands: nextActive.bands, globalGainDb: nextActive.globalGainDb });
    triggerLiveRamPreview(
      activeDevice,
      nextActive.globalGainDb,
      nextActive.bands,
      prevActive,
      loudnessMatch,
    );
  };

  const handleCopyAbToOther = () => {
    if (!draftHw) return;
    const snap: PeqSlotSnapshot = {
      bands: structuredClone(draftHw.bands),
      globalGainDb: draftHw.globalGainDb,
    };
    setAbOtherSlot(snap);
    showToast(abSlot === 'A' ? 'A → B' : 'B → A');
  };

  const handleFlatBSlot = () => {
    if (!activeDevice || !draftHw) return;
    const flatSnap = makeFlatSnapshot(draftHw.bands);
    if (abSlot === 'B') {
      setDraftHw({ ...draftHw, bands: flatSnap.bands, globalGainDb: 0 });
      triggerLiveRamPreview(activeDevice, 0, flatSnap.bands, abOtherSlot, loudnessMatch);
    } else {
      setAbOtherSlot(flatSnap);
    }
  };

  const handleToggleLoudnessMatch = (nextOn: boolean) => {
    setLoudnessMatch(nextOn);
    if (!activeDevice || !draftHw) return;
    // Ensure B slot exists (defaults to flat bypass) when turning on loudness matching
    const other = abOtherSlot ?? makeFlatSnapshot(draftHw.bands);
    if (!abOtherSlot) setAbOtherSlot(other);
    triggerLiveRamPreview(activeDevice, draftHw.globalGainDb, draftHw.bands, other, nextOn);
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
      const ov = await invoke<CurveOverlayData>('get_target_curve_overlay', { presetId });
      // Keep any existing measured FR curve when user switches reference targets
      setCurveOverlay((prev) =>
        prev?.measuredDb
          ? { ...ov, measuredDb: prev.measuredDb, measuredLabel: prev.measuredLabel }
          : ov,
      );
    } catch (e) {
      showToast(String(e));
    }
  };

  const handleApplyOnlineAutoEq = async (entry: AutoEqIndexEntry): Promise<boolean> => {
    if (!activeDevice?.capabilities) return false;
    try {
      const res = await invoke<AutoEqImportResult>('fetch_autoeq_profile', {
        relPath: entry.relPath,
        targetBands: activeDevice.capabilities.peqBands,
        gainMin: activeDevice.capabilities.peqGainMin,
        gainMax: activeDevice.capabilities.peqGainMax,
      });
      setShareCurveLabel(`${entry.name} (${entry.source})`);
      await applyImportedResult(res);
      return true;
    } catch (e) {
      showToast(String(e));
      return false;
    }
  };

  const handleApplyFitResult = async (fit: EqFitResult) => {
    if (!activeDevice || !draftHw) return;
    const gain = autoPreamp ? fit.recommendedPreampDb : Math.round(fit.recommendedPreampDb);
    setCurveOverlay(fit.overlay);
    setTargetPresetId('custom');
    setShareCurveLabel(
      fit.overlay.measuredLabel
        ? `${fit.overlay.measuredLabel} → ${fit.overlay.targetLabel}`
        : fit.overlay.targetLabel,
    );
    const needsEnable = !draftHw.peqEnabled;
    setDraftHw({ ...draftHw, bands: fit.bands, globalGainDb: gain, peqEnabled: true });
    setActiveProfileId(null);
    if (needsEnable) {
      try {
        await invoke('set_peq_enabled', { endpointId: activeDevice.endpointId, enabled: true });
        if (committedHw) {
          const nextCommitted = { ...committedHw, peqEnabled: true };
          setCommittedHw(nextCommitted);
          updateDeviceHardware(activeDevice.endpointId, nextCommitted);
        }
      } catch {
        // non-fatal
      }
    }
    triggerLiveRamPreview(activeDevice, gain, fit.bands, abOtherSlot, loudnessMatch);
    showToast(t(lang, 'toastAutoFitApplied'));
  };

  const handleExportSharePng = async () => {
    if (!activeDevice || !draftHw) return;
    try {
      const isDark =
        settings.theme === 'dark' ||
        (settings.theme === 'system' && window.matchMedia('(prefers-color-scheme: dark)').matches);
      const activeProf = profiles.find((p) => p.id === activeProfileId);
      const subtitle =
        shareCurveLabel ??
        activeProf?.name ??
        activeDevice.capabilities?.driverName ??
        'Parametric EQ';
      const pngBytes = await renderShareCardPng({
        deviceName: activeDevice.name,
        subtitle,
        preampDb: draftHw.globalGainDb,
        bands: draftHw.bands,
        overlay: curveOverlay,
        viewMode: chartViewMode,
        theme: isDark ? 'dark' : 'light',
      });
      const safeName = activeDevice.name.replace(/[^\w\-\u4e00-\u9fa5]+/g, '_');
      const picked = await saveFileDialog({
        defaultPath: `${safeName}_PEQ.png`,
        filters: [{ name: 'PNG Image', extensions: ['png'] }],
      });
      if (!picked) return;
      await invoke('save_png_file', { filePath: picked, bytes: Array.from(pngBytes) });
      showToast(t(lang, 'toastPngSaved'));
    } catch (e) {
      showToast(String(e));
    }
  };

  const handleTogglePeqEnabled = async (enabled: boolean) => {
    if (!activeDevice || !draftHw || !committedHw) return;
    const ep = activeDevice.endpointId;
    setDraftHw((prev) => (prev ? { ...prev, peqEnabled: enabled } : prev));
    try {
      await invoke('set_peq_enabled', { endpointId: ep, enabled });
      if (selectedIdRef.current !== ep) return;
      setCommittedHw((prev) => {
        if (!prev) return prev;
        const nextCommitted = { ...prev, peqEnabled: enabled };
        updateDeviceHardware(ep, nextCommitted);
        return nextCommitted;
      });
    } catch (e) {
      // Roll back optimistic toggle on failure only if still viewing the same endpoint
      if (selectedIdRef.current === ep) {
        setDraftHw((prev) => (prev ? { ...prev, peqEnabled: !enabled } : prev));
      }
      showToast(String(e));
    }
  };

  const handleFlatPeq = () => {
    if (!draftHw) return;
    const flat = draftHw.bands.map((b) => ({ ...b, gain: 0, filterType: 'PK' as const, enabled: true }));
    applyBandMutation(flat, 0);
  };

  const handleRevertPeq = async () => {
    if (!activeDevice || !committedHw || !draftHw) return;
    clearRamTimer();
    setLoudnessMatch(false);
    const restoredBands = structuredClone(committedHw.bands);
    const restoredGain = committedHw.globalGainDb;
    setDraftHw((prev) =>
      prev
        ? {
            ...prev,
            peqEnabled: committedHw.peqEnabled,
            globalGainDb: restoredGain,
            bands: restoredBands,
          }
        : prev,
    );
    try {
      if (activeDevice.capabilities?.supportsRamPreview) {
        await invoke('apply_peq_ram', {
          endpointId: activeDevice.endpointId,
          globalGainDb: restoredGain,
          bands: restoredBands,
        });
      }
      showToast(t(lang, 'toastReverted'));
    } catch (e) {
      showToast(String(e));
    }
  };

  const handleSaveFlash = async () => {
    if (!activeDevice || !draftHw || !committedHw || savingFlash || savingHw) return;
    const ep = activeDevice.endpointId;
    const isSoftEq = Boolean(activeDevice.capabilities?.isSoftwareEq);
    const snapEnabled = draftHw.peqEnabled;
    const snapGain = draftHw.globalGainDb;
    const snapBands = structuredClone(draftHw.bands);
    clearRamTimer();
    setSavingFlash(true);
    try {
      await invoke('commit_peq_flash', {
        endpointId: ep,
        enabled: snapEnabled,
        globalGainDb: snapGain,
        bands: snapBands,
      });
      if (selectedIdRef.current !== ep) return;
      // Update ONLY PEQ baseline fields so any unsaved Hardware Controls draft stays intact
      setCommittedHw((prev) => {
        if (!prev) return prev;
        const nextCommitted: HardwareState = {
          ...prev,
          peqEnabled: snapEnabled,
          globalGainDb: snapGain,
          bands: snapBands,
        };
        updateDeviceHardware(ep, nextCommitted);
        return nextCommitted;
      });
      // Clear temporary A/B loudness compensation so UI matches the exact Flash preamp just committed
      setLoudnessMatch(false);
      showToast(isSoftEq ? t(lang, 'toastSoftEqSaved') : t(lang, 'toastSavedFlash'));
    } catch (e) {
      showToast(String(e));
    } finally {
      setSavingFlash(false);
    }
  };

  const applyImportedResult = async (res: AutoEqImportResult) => {
    if (!activeDevice || !draftHw) return;
    const gain = autoPreamp
      ? recommendedPreampDb(computeCombinedCurve(res.bands).maxPositiveDb)
      : Math.round(res.preampDb);
    const needsEnable = !draftHw.peqEnabled;
    setDraftHw({ ...draftHw, bands: res.bands, globalGainDb: gain, peqEnabled: true });
    setActiveProfileId(null);
    if (needsEnable) {
      try {
        await invoke('set_peq_enabled', { endpointId: activeDevice.endpointId, enabled: true });
        if (committedHw) {
          const nextCommitted = { ...committedHw, peqEnabled: true };
          setCommittedHw(nextCommitted);
          updateDeviceHardware(activeDevice.endpointId, nextCommitted);
        }
      } catch {
        // non-fatal; commit_peq_flash will also persist enabled state
      }
    }
    triggerLiveRamPreview(activeDevice, gain, res.bands, abOtherSlot, loudnessMatch);
    showToast(t(lang, 'toastImported'));
  };

  const handleImportAutoEqText = async (text: string): Promise<boolean> => {
    if (!activeDevice?.capabilities) return false;
    try {
      const res = await invoke<AutoEqImportResult>('parse_autoeq_text', {
        text,
        maxBands: activeDevice.capabilities.peqBands,
        gainMin: activeDevice.capabilities.peqGainMin,
        gainMax: activeDevice.capabilities.peqGainMax,
      });
      await applyImportedResult(res);
      return true;
    } catch (e) {
      showToast(String(e));
      return false;
    }
  };

  const handleImportAutoEqFromFile = async () => {
    if (!activeDevice?.capabilities) return;
    let picked: string | null;
    try {
      const result = await openFileDialog({
        multiple: false,
        filters: [{ name: 'AutoEQ / Equalizer APO', extensions: ['txt'] }],
      });
      picked = typeof result === 'string' ? result : null;
    } catch (e) {
      showToast(String(e));
      return;
    }
    if (!picked) return;
    try {
      const res = await invoke<AutoEqImportResult>('import_autoeq_file', {
        filePath: picked,
        maxBands: activeDevice.capabilities.peqBands,
        gainMin: activeDevice.capabilities.peqGainMin,
        gainMax: activeDevice.capabilities.peqGainMax,
      });
      await applyImportedResult(res);
    } catch (e) {
      showToast(String(e));
    }
  };

  const handleOpenExportModal = async () => {
    if (!draftHw) return;
    try {
      const formatted = await invoke<string>('export_autoeq_text', {
        preampDb: draftHw.globalGainDb,
        bands: draftHw.bands,
      });
      setAutoEqText(formatted);
      setAutoEqMode('export');
    } catch (e) {
      showToast(String(e));
    }
  };

  const handleExportToFile = async () => {
    if (!draftHw || !activeDevice) return;
    let outPath: string | null;
    try {
      outPath = await saveFileDialog({
        defaultPath: `${activeDevice.product ?? activeDevice.name}-peq.txt`,
        filters: [{ name: 'Equalizer APO', extensions: ['txt'] }],
      });
    } catch (e) {
      showToast(String(e));
      return;
    }
    if (!outPath) return;
    try {
      await invoke('export_autoeq_file', {
        filePath: outPath,
        preampDb: draftHw.globalGainDb,
        bands: draftHw.bands,
      });
      showToast(t(lang, 'toastExported'));
    } catch (e) {
      showToast(String(e));
    }
  };

  const handleSaveProfile = async (opts: {
    id?: string;
    name: string;
    includeFormat: boolean;
    includeHardware: boolean;
    autoApplyOnConnect: boolean;
    refreshSnapshot: boolean;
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
      audioFormat: shouldRefresh
        ? opts.includeFormat
          ? (activeDevice?.currentFormat ?? null)
          : null
        : (prev?.audioFormat ?? null),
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
      const updated = await invoke<SceneProfile[]>('save_profile', { profile });
      setProfiles(updated);
      if (canSnapshotActive) setActiveProfileId(profile.id);
      showToast(t(lang, 'toastProfileSaved'));
    } catch (e) {
      showToast(String(e));
    }
  };

  const handleApplyProfile = async (profileId: string) => {
    const prof = profiles.find((p) => p.id === profileId);
    clearRamTimer();
    setBusy(true);
    try {
      const updatedDev = await invoke<UnifiedDevice>('apply_profile', {
        profileId,
        deviceKey: activeDevice?.deviceKey ?? null,
      });
      setDevices((prev) =>
        prev.map((d) => (d.endpointId === updatedDev.endpointId ? updatedDev : d)),
      );
      if (updatedDev.endpointId === selectedIdRef.current) {
        resetActiveHardware(updatedDev);
        setActiveProfileId(profileId);
      }
      showToast(`${t(lang, 'toastProfileApplied')}: ${prof?.name ?? ''}`);
    } catch (e) {
      showToast(String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleDeleteProfile = async (profileId: string) => {
    try {
      const updated = await invoke<SceneProfile[]>('delete_profile', { profileId });
      setProfiles(updated);
      if (activeProfileId === profileId) setActiveProfileId(null);
    } catch (e) {
      showToast(String(e));
    }
  };

  const handleUpdateSettings = async (patch: Partial<AppSettings>) => {
    const next = { ...settingsRef.current, ...patch };
    const seq = ++settingsSeqRef.current;
    settingsRef.current = next;
    setSettings(next);
    if (patch.theme) applyThemeToDocument(patch.theme);
    if (patch.autoPreampDefault !== undefined) setAutoPreamp(patch.autoPreampDefault);
    try {
      const saved = await invoke<AppSettings>('update_settings', { settings: next });
      if (seq === settingsSeqRef.current) {
        settingsRef.current = saved;
        setSettings(saved);
      }
    } catch (e) {
      showToast(String(e));
    }
  };

  const handleExportBackup = async () => {
    let outPath: string | null;
    try {
      outPath = await saveFileDialog({
        defaultPath: 'audioflow-backup.json',
        filters: [{ name: 'AudioFlow Backup', extensions: ['json'] }],
      });
    } catch (e) {
      showToast(String(e));
      return;
    }
    if (!outPath) return;
    try {
      await invoke('export_backup_file', { filePath: outPath });
      showToast(t(lang, 'toastBackupExported'));
    } catch (e) {
      showToast(String(e));
    }
  };

  const handlePickImportBackup = async () => {
    let picked: string | null;
    try {
      const result = await openFileDialog({
        multiple: false,
        filters: [{ name: 'AudioFlow Backup', extensions: ['json'] }],
      });
      picked = typeof result === 'string' ? result : null;
    } catch (e) {
      showToast(String(e));
      return;
    }
    if (!picked) return;
    setPendingConfirm({ type: 'import', filePath: picked });
  };

  const handleConfirmImportBackup = async (filePath: string) => {
    try {
      const backup = await invoke<ConfigBackup>('import_backup_file', { filePath });
      settingsSeqRef.current++;
      settingsRef.current = backup.settings;
      setSettings(backup.settings);
      setProfiles(backup.profiles);
      setAutoPreamp(backup.settings.autoPreampDefault);
      applyThemeToDocument(backup.settings.theme);
      showToast(t(backup.settings.language, 'toastBackupImported'));
    } catch (e) {
      showToast(String(e));
    }
  };

  const handleOpenDataDir = async () => {
    try {
      await invoke('open_data_dir');
    } catch (e) {
      showToast(String(e));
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
      await invoke('install_soft_eq');
    } catch (e) {
      setSoftEqProgress({
        stage: 'error',
        downloadedBytes: 0,
        totalBytes: 0,
        percent: null,
        message: String(e),
      });
    }
  };

  const handleCancelSoftEqInstall = async () => {
    try {
      await invoke('cancel_soft_eq_install');
    } catch {
      // ignore
    }
  };

  const handleInstallSoftEqFromFile = async () => {
    let picked: string | null;
    try {
      const result = await openFileDialog({
        multiple: false,
        filters: [{ name: 'Equalizer APO Installer', extensions: ['exe'] }],
      });
      picked = typeof result === 'string' ? result : null;
    } catch (e) {
      showToast(String(e));
      return;
    }
    if (!picked) return;
    setSoftEqProgress({
      stage: 'installing',
      downloadedBytes: 0,
      totalBytes: 0,
      percent: null,
      message: null,
    });
    try {
      await invoke('install_soft_eq_from_file', { filePath: picked });
    } catch (e) {
      setSoftEqProgress({
        stage: 'error',
        downloadedBytes: 0,
        totalBytes: 0,
        percent: null,
        message: String(e),
      });
    }
  };

  const handleOpenSoftEqSelector = async () => {
    try {
      await invoke('open_soft_eq_selector');
    } catch (e) {
      showToast(String(e));
    }
  };

  const handleOpenSoftEqDownloadPage = async () => {
    try {
      await invoke('open_soft_eq_download_page');
    } catch (e) {
      showToast(String(e));
    }
  };

  const handleOpenSoftEqConfigDir = async () => {
    try {
      await invoke('open_soft_eq_config_dir');
    } catch (e) {
      showToast(String(e));
    }
  };

  const handleCheckForUpdates = async (channelOverride?: 'stable' | 'prerelease') => {
    // Ref, not state: `checkingUpdate` is still false within the same tick as a double-click
    if (checkingUpdateRef.current) return;
    checkingUpdateRef.current = true;
    setCheckingUpdate(true);
    setUpdateProgress(null);
    try {
      const res = await invoke<UpdateCheckResult>('check_for_updates', {
        channel: channelOverride ?? settingsRef.current.updateChannel,
      });
      setUpdateInfo(res);
      if (res.hasUpdate) {
        showToast(`${t(settingsRef.current.language, 'aboutUpdateAvailable')} v${res.latestVersion}`);
      } else {
        showToast(`${t(settingsRef.current.language, 'aboutUpToDate')} (v${res.currentVersion})`);
      }
    } catch (e) {
      showToast(String(e));
    } finally {
      checkingUpdateRef.current = false;
      setCheckingUpdate(false);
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
      await invoke('download_and_install_update', {
        assetUrl: updateInfo.assetUrl,
        assetName: updateInfo.assetName,
      });
    } catch (e) {
      setUpdateProgress({
        stage: 'error',
        downloadedBytes: 0,
        totalBytes: 0,
        percent: null,
        message: String(e),
      });
    }
  };

  const handleOpenExternalUrl = async (url: string) => {
    try {
      await invoke('open_external_url', { url });
    } catch (e) {
      showToast(String(e));
    }
  };

  const handleConfirmResetSettings = async () => {
    try {
      const defaults = await invoke<AppSettings>('reset_settings');
      settingsSeqRef.current++;
      settingsRef.current = defaults;
      setSettings(defaults);
      setAutoPreamp(defaults.autoPreampDefault);
      applyThemeToDocument(defaults.theme);
      showToast(t(defaults.language, 'toastSettingsReset'));
    } catch (e) {
      showToast(String(e));
    }
  };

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
      <TitleBar lang={lang} />

      {view === 'settings' ? (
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
            onToggleCollapse={handleToggleSidebar}
            onSelectDevice={handleSelectDevice}
            onRefresh={() => syncFromBackend({ forceRefresh: true })}
            onOpenSettings={() => setView('settings')}
          />

          <main className="workspace-main">
            <ScrollArea className="workspace-scroll" viewportClassName="workspace-inner">
              {!activeDevice ? (
                <div className="card empty-state">
                  <Info size={22} />
                  <div>
                    {hiddenNonHwCount > 0 ? t(lang, 'noHwDevicesFiltered') : t(lang, 'noDevices')}
                  </div>
                </div>
              ) : (
            <div className="workspace-content">
              <header className="workspace-header">
                <div className="workspace-title-group">
                  <h1 className="workspace-title">
                    <span>{activeDevice.name}</span>
                    {activeDevice.capabilities && (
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
                            ? `${t(lang, 'softEqBadge')} · Equalizer APO`
                            : (activeDevice.capabilities.schemeLabel ?? activeDevice.capabilities.driverName)}
                        </span>
                      </span>
                    )}
                  </h1>
                  {subtitleParts.length > 0 && (
                    <div className="workspace-subtitle mono">
                      {subtitleParts.map((part, i) => (
                        <span key={part} style={{ display: 'inline-flex', alignItems: 'center', gap: 10 }}>
                          {i > 0 && <span className="subtitle-sep">/</span>}
                          <span>{part}</span>
                        </span>
                      ))}
                    </div>
                  )}
                </div>

                <div className="header-actions">
                  {activeDevice.isDefault ? (
                    <span className="header-default-badge">
                      <Check size={15} />
                      <span>{t(lang, 'defaultDevice')}</span>
                    </span>
                  ) : (
                    <button type="button" className="btn" onClick={handleSetDefault}>
                      {t(lang, 'setAsDefault')}
                    </button>
                  )}

                  <button
                    type="button"
                    className={`btn header-preset-trigger ${activeProfile ? 'is-active' : ''} ${presetsPopoverOpen ? 'is-open' : ''}`}
                    popoverTarget="af-presets-popover"
                    aria-expanded={presetsPopoverOpen}
                    aria-controls="af-presets-popover"
                  >
                    {activeProfile?.autoApplyOnConnect ? (
                      <Zap size={15} />
                    ) : (
                      <Bookmark size={15} />
                    )}
                    <span className="header-preset-label">
                      {activeProfile ? activeProfile.name : t(lang, 'presetListTitle')}
                    </span>
                    <ChevronDown size={14} className="header-preset-chevron" aria-hidden="true" />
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
                    className="btn"
                    onClick={() => {
                      setEditingProfile(null);
                      setProfileModalOpen(true);
                    }}
                  >
                    <BookmarkPlus size={15} />
                    <span>{t(lang, 'newProfile')}</span>
                  </button>
                </div>
              </header>

              <AudioFormatBar
                lang={lang}
                device={activeDevice}
                localVolume={localVol}
                safeVolumeMaxPercent={
                  settings.safeVolumeLimitEnabled &&
                  activeDevice.capabilities &&
                  !activeDevice.capabilities.isSoftwareEq
                    ? settings.safeVolumeLimitPercent
                    : null
                }
                onChangeFormat={handleFormatChange}
                onChangeVolume={handleVolumeDrag}
                onCommitVolume={handleCommitVolume}
                onToggleMute={handleToggleMute}
              />

              {needsTanchjimLibusb0Guide(activeDevice) && (
                <section className="card soft-eq-card">
                  <div className="soft-eq-card-head">
                    <div className="soft-eq-icon" aria-hidden="true">
                      <Cpu size={18} />
                    </div>
                    <div className="soft-eq-copy">
                      <h2 className="soft-eq-title">{t(lang, 'lunaGuideTitle')}</h2>
                      <p className="soft-eq-desc">{t(lang, 'lunaGuideDesc')}</p>
                    </div>
                  </div>
                  <div className="soft-eq-actions">
                    <button
                      type="button"
                      className="btn btn-primary"
                      onClick={() =>
                        invoke('open_external_url', {
                          url: 'https://tanchjim.com/app-download/',
                        }).catch((e) => showToast(String(e)))
                      }
                    >
                      <ExternalLink size={14} aria-hidden="true" />
                      <span>{t(lang, 'lunaGuideDownloadBtn')}</span>
                    </button>
                    <button
                      type="button"
                      className="btn"
                      disabled={busy}
                      onClick={() => syncFromBackend({ forceRefresh: true })}
                    >
                      <RefreshCw size={14} aria-hidden="true" />
                      <span>{t(lang, 'softEqRecheckBtn')}</span>
                    </button>
                  </div>
                </section>
              )}

              {activeDevice.capabilities && draftHw ? (
                <>
                  {((activeDevice.capabilities.hasGainMode && draftHw.gainMode !== null) ||
                    (activeDevice.capabilities.hasDacWorkMode && draftHw.dacWorkMode !== null) ||
                    (activeDevice.capabilities.hasDacFilter && draftHw.dacFilter !== null) ||
                    (activeDevice.capabilities.hasDacBalance && draftHw.dacBalance !== null) ||
                    (activeDevice.capabilities.hasMicGain && draftHw.micGainDb !== null) ||
                    (activeDevice.capabilities.hasLedSwitch && draftHw.ledEnabled !== null) ||
                    (activeDevice.capabilities.hasDreSwitch &&
                      draftHw.dreEnabled !== null &&
                      draftHw.dreEnabled !== undefined) ||
                    (activeDevice.capabilities.hasDepopSwitch &&
                      draftHw.depopEnabled !== null &&
                      draftHw.depopEnabled !== undefined) ||
                    (activeDevice.capabilities.extraControls ?? []).some(
                      (c) => draftHw.extraValues?.[c.key] !== undefined,
                    )) && (
                    <HardwarePanel
                      lang={lang}
                      caps={activeDevice.capabilities}
                      hw={draftHw}
                      dirty={hwDirty}
                      saving={savingHw}
                      onSetGainMode={(gainMode) => stageHwPatch({ gainMode })}
                      onSetWorkMode={(dacWorkMode) => stageHwPatch({ dacWorkMode })}
                      onSetFilter={(dacFilter) => stageHwPatch({ dacFilter })}
                      onSetBalance={(dacBalance) => stageHwPatch({ dacBalance })}
                      onSetMicGain={(micGainDb) => stageHwPatch({ micGainDb })}
                      onSetLedEnabled={(ledEnabled) => stageHwPatch({ ledEnabled })}
                      onSetDreEnabled={(dreEnabled) => stageHwPatch({ dreEnabled })}
                      onSetDepopEnabled={(depopEnabled) => stageHwPatch({ depopEnabled })}
                      onSetExtraControl={(key, value) => {
                        setDraftHw((prev) =>
                          prev
                            ? {
                                ...prev,
                                extraValues: { ...(prev.extraValues ?? {}), [key]: value },
                              }
                            : prev,
                        );
                        setActiveProfileId(null);
                      }}
                      onRevert={handleRevertHwControls}
                      onSave={handleSaveHwControls}
                    />
                  )}

                  {activeDevice.capabilities.peqBands > 0 && (
                    <PeqEditor
                      lang={lang}
                      caps={activeDevice.capabilities}
                      enabled={draftHw.peqEnabled}
                      globalGainDb={draftHw.globalGainDb}
                      bands={draftHw.bands}
                      autoPreamp={autoPreamp}
                      liveRamPreview={Boolean(
                        activeDevice.capabilities.supportsRamPreview && settings.peqLiveRamPreview,
                      )}
                      dirty={peqDirty}
                      saving={savingFlash}
                      overlay={curveOverlay}
                      targetPresetId={targetPresetId}
                      viewMode={chartViewMode}
                      abSlot={abSlot}
                      loudnessMatch={loudnessMatch}
                      loudnessCompDb={loudnessCompDb}
                      onSelectTargetPreset={handleSelectTargetPreset}
                      onChangeViewMode={setChartViewMode}
                      onSelectAbSlot={handleSelectAbSlot}
                      onCopyAbToOther={handleCopyAbToOther}
                      onFlatBSlot={handleFlatBSlot}
                      onToggleLoudnessMatch={handleToggleLoudnessMatch}
                      onExportSharePng={handleExportSharePng}
                      onToggleEnabled={handleTogglePeqEnabled}
                      onToggleAutoPreamp={handleToggleAutoPreamp}
                      onChangeGlobalGain={handleChangeGlobalGain}
                      onChangeBands={(bands) => applyBandMutation(bands)}
                      onFlat={handleFlatPeq}
                      onRevert={handleRevertPeq}
                      onSaveFlash={handleSaveFlash}
                      onImportAutoEq={() => {
                        setAutoEqText('');
                        setAutoEqMode('import');
                      }}
                      onExportAutoEq={handleOpenExportModal}
                      enhancementsDisabled={Boolean(activeDevice.softEqStatus?.enhancementsDisabled)}
                      onOpenSoftEqSelector={
                        activeDevice.capabilities.isSoftwareEq ? handleOpenSoftEqSelector : undefined
                      }
                    />
                  )}
                </>
              ) : (
                <SoftEqSetupCard
                  lang={lang}
                  status={activeDevice.softEqStatus}
                  progress={softEqProgress}
                  busy={busy}
                  onInstallOnline={handleInstallSoftEq}
                  onCancelInstall={handleCancelSoftEqInstall}
                  onInstallLocal={handleInstallSoftEqFromFile}
                  onOpenDownloadPage={handleOpenSoftEqDownloadPage}
                  onOpenSelector={handleOpenSoftEqSelector}
                  onRecheck={() => {
                    setSoftEqProgress((prev) => (prev?.stage === 'error' ? null : prev));
                    syncFromBackend({ forceRefresh: true });
                  }}
                />
              )}
            </div>
          )}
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

      <AutoEqModal
        lang={lang}
        mode={autoEqMode}
        initialText={autoEqText}
        caps={activeDevice?.capabilities ?? null}
        onClose={() => setAutoEqMode(null)}
        onImportText={handleImportAutoEqText}
        onImportFromFile={handleImportAutoEqFromFile}
        onExportToFile={handleExportToFile}
        onApplyOnlineEntry={handleApplyOnlineAutoEq}
        onApplyFitResult={handleApplyFitResult}
        onNotify={showToast}
      />

      <ConfirmModal
        lang={lang}
        open={pendingDeleteProfile !== null}
        title={t(lang, 'confirmDeleteTitle')}
        message={formatDeleteProfileMessage(lang, pendingDeleteProfile?.name ?? '')}
        onClose={() => setPendingDeleteProfile(null)}
        onConfirm={() => {
          if (pendingDeleteProfile) handleDeleteProfile(pendingDeleteProfile.id);
        }}
      />

      <ConfirmModal
        lang={lang}
        open={pendingConfirm !== null}
        title={
          pendingConfirm?.type === 'import'
            ? t(lang, 'confirmImportTitle')
            : pendingConfirm?.type === 'switchDevice'
              ? t(lang, 'confirmSwitchDeviceTitle')
              : t(lang, 'confirmResetTitle')
        }
        message={
          pendingConfirm?.type === 'import'
            ? t(lang, 'confirmImportMsg')
            : pendingConfirm?.type === 'switchDevice'
              ? t(lang, 'confirmSwitchDeviceMsg')
              : t(lang, 'confirmResetMsg')
        }
        confirmLabel={
          pendingConfirm?.type === 'import'
            ? t(lang, 'importBackupBtn')
            : pendingConfirm?.type === 'switchDevice'
              ? t(lang, 'discardAndSwitch')
              : t(lang, 'resetSettingsBtn')
        }
        danger={pendingConfirm?.type !== 'import'}
        onClose={() => setPendingConfirm(null)}
        onConfirm={() => {
          if (pendingConfirm?.type === 'reset') {
            handleConfirmResetSettings();
          } else if (pendingConfirm?.type === 'import') {
            handleConfirmImportBackup(pendingConfirm.filePath);
          } else if (pendingConfirm?.type === 'switchDevice') {
            performSelectDevice(pendingConfirm.endpointId, true);
          }
        }}
      />

      {toast && (
        <div className="toast" role="status" aria-live="polite">
          {toast}
        </div>
      )}
    </div>
  );
}
