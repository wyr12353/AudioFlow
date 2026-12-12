import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { open as openFileDialog, save as saveFileDialog } from '@tauri-apps/plugin-dialog';
import { Bookmark, BookmarkPlus, Check, Cpu, Info, Pencil, Trash2, Zap } from 'lucide-react';
import { AudioFormatBar } from './components/AudioFormatBar';
import { AutoEqModal } from './components/AutoEqModal';
import { ConfirmModal } from './components/ConfirmModal';
import { HardwarePanel } from './components/HardwarePanel';
import { PeqEditor } from './components/PeqEditor';
import { ProfileModal } from './components/ProfileModal';
import { ScrollArea } from './components/ScrollArea';
import { SettingsPage } from './components/SettingsPage';
import { Sidebar } from './components/Sidebar';
import { TitleBar } from './components/TitleBar';
import { formatDeleteProfileMessage, t, type Lang } from './i18n';
import { computeCombinedCurve, recommendedPreampDb } from './lib/biquad';
import {
  deviceMatchesProfile,
  formatProfileTooltip,
  isHwControlsDirty,
  isPeqDirty,
  mergeHwControls,
} from './lib/hardware';
import type {
  AppSettings,
  AudioFormat,
  AutoEqImportResult,
  ConfigBackup,
  HardwareState,
  PeqBand,
  SceneProfile,
  UnifiedDevice,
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
  const [toast, setToast] = useState<string | null>(null);

  const [profileModalOpen, setProfileModalOpen] = useState(false);
  const [editingProfile, setEditingProfile] = useState<SceneProfile | null>(null);
  const [view, setView] = useState<'devices' | 'settings'>('devices');
  const [autoEqMode, setAutoEqMode] = useState<'import' | 'export' | null>(null);
  const [autoEqText, setAutoEqText] = useState('');
  const [pendingDeleteProfile, setPendingDeleteProfile] = useState<SceneProfile | null>(null);
  const [pendingConfirm, setPendingConfirm] = useState<
    { type: 'reset' } | { type: 'import'; filePath: string } | null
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

  const lang: Lang = settings.language;

  useEffect(() => {
    document.documentElement.lang = lang;
  }, [lang]);

  const visibleDevices = useMemo(
    () => (settings.hideNonHardwareDevices ? devices.filter((d) => d.capabilities !== null) : devices),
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
  settingsRef.current = settings;

  const deviceProfiles = useMemo(
    () => profiles.filter((p) => deviceMatchesProfile(p, activeDevice?.deviceKey)),
    [profiles, activeDevice?.deviceKey],
  );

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
      if (forceRefresh || isInitial) setBusy(true);
      try {
        const [devs, profs, sets] = await Promise.all([
          invoke<UnifiedDevice[]>(forceRefresh ? 'refresh_devices' : 'list_devices'),
          invoke<SceneProfile[]>('list_profiles'),
          isInitial ? invoke<AppSettings>('get_settings') : Promise.resolve(null),
        ]);
        setDevices(devs);
        setProfiles(profs);
        if (sets) {
          setSettings(sets);
          setAutoPreamp(sets.autoPreampDefault);
          applyThemeToDocument(sets.theme);
        }

        const prevId = selectedIdRef.current;
        const nextDev = devs.find((d) => d.endpointId === prevId) ?? devs[0] ?? null;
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
        showToast(String(e));
      } finally {
        if (forceRefresh || isInitial) setBusy(false);
      }
    },
    [resetActiveHardware, showToast],
  );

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
    return () => {
      unlistenDevices.then((fn) => fn());
      unlistenVolume.then((fn) => fn());
    };
  }, [syncFromBackend]);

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
    (endpointId: string, gainDb: number, bands: PeqBand[]) => {
      clearRamTimer();
      ramTimerRef.current = window.setTimeout(async () => {
        ramTimerRef.current = null;
        try {
          await invoke('apply_peq_ram', {
            endpointId,
            globalGainDb: gainDb,
            bands,
          });
        } catch (e) {
          showToast(String(e));
        }
      }, 160);
    },
    [clearRamTimer, showToast],
  );

  const handleSelectDevice = async (endpointId: string) => {
    if (endpointId === activeDevice?.endpointId) return;
    setSelectedId(endpointId);
    setActiveProfileId(null);
    const target = devices.find((d) => d.endpointId === endpointId) ?? null;
    resetActiveHardware(target);
    await invoke('select_device', { endpointId });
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

  const handleSaveHwControls = async () => {
    if (!activeDevice || !draftHw || !committedHw) return;
    const ledTurnedOn = committedHw.ledEnabled === false && draftHw.ledEnabled === true;
    setSavingHw(true);
    try {
      const updated = await invoke<HardwareState>('apply_hardware_controls', {
        endpointId: activeDevice.endpointId,
        patch: {
          gainMode: draftHw.gainMode,
          dacWorkMode: draftHw.dacWorkMode,
          dacFilter: draftHw.dacFilter,
          dacBalance: draftHw.dacBalance,
          micGainDb: draftHw.micGainDb,
          ledEnabled: draftHw.ledEnabled,
        },
      });
      // Merge ONLY hardware register fields so any unsaved PEQ draft stays intact
      const mergedCommitted = mergeHwControls(committedHw, updated);
      setCommittedHw(mergedCommitted);
      setDraftHw((prev) => (prev ? mergeHwControls(prev, updated) : mergedCommitted));
      setDevices((prev) =>
        prev.map((d) =>
          d.endpointId === activeDevice.endpointId
            ? { ...d, hardware: structuredClone(mergedCommitted) }
            : d,
        ),
      );
      showToast(t(lang, ledTurnedOn ? 'toastLedEnabledHint' : 'toastHwSaved'));
    } catch (e) {
      showToast(String(e));
    } finally {
      setSavingHw(false);
    }
  };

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
    if (activeDevice.capabilities?.supportsRamPreview && settingsRef.current.peqLiveRamPreview) {
      scheduleRamPreview(activeDevice.endpointId, nextGain, nextBands);
    }
  };

  const handleChangeGlobalGain = (gainDb: number) => {
    if (!activeDevice || !draftHw) return;
    setDraftHw({ ...draftHw, globalGainDb: gainDb });
    setActiveProfileId(null);
    if (activeDevice.capabilities?.supportsRamPreview && settingsRef.current.peqLiveRamPreview) {
      scheduleRamPreview(activeDevice.endpointId, gainDb, draftHw.bands);
    }
  };

  const handleToggleAutoPreamp = (nextAuto: boolean) => {
    setAutoPreamp(nextAuto);
    if (nextAuto && activeDevice && draftHw) {
      const { maxPositiveDb } = computeCombinedCurve(draftHw.bands);
      const nextGain = recommendedPreampDb(maxPositiveDb);
      if (nextGain !== draftHw.globalGainDb) {
        setDraftHw({ ...draftHw, globalGainDb: nextGain });
        setActiveProfileId(null);
        if (activeDevice.capabilities?.supportsRamPreview && settingsRef.current.peqLiveRamPreview) {
          scheduleRamPreview(activeDevice.endpointId, nextGain, draftHw.bands);
        }
      }
    }
  };

  const handleTogglePeqEnabled = async (enabled: boolean) => {
    if (!activeDevice || !draftHw || !committedHw) return;
    setDraftHw((prev) => (prev ? { ...prev, peqEnabled: enabled } : prev));
    try {
      await invoke('set_peq_enabled', { endpointId: activeDevice.endpointId, enabled });
      const nextCommitted = { ...committedHw, peqEnabled: enabled };
      setCommittedHw(nextCommitted);
      setDevices((prev) =>
        prev.map((d) =>
          d.endpointId === activeDevice.endpointId
            ? { ...d, hardware: structuredClone(nextCommitted) }
            : d,
        ),
      );
    } catch (e) {
      // Roll back optimistic toggle on failure
      setDraftHw((prev) => (prev ? { ...prev, peqEnabled: !enabled } : prev));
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
    const restoredBands = structuredClone(committedHw.bands);
    const restoredGain = committedHw.globalGainDb;
    setDraftHw({
      ...draftHw,
      peqEnabled: committedHw.peqEnabled,
      globalGainDb: restoredGain,
      bands: restoredBands,
    });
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
    if (!activeDevice || !draftHw || !committedHw) return;
    clearRamTimer();
    setSavingFlash(true);
    try {
      await invoke('commit_peq_flash', {
        endpointId: activeDevice.endpointId,
        enabled: draftHw.peqEnabled,
        globalGainDb: draftHw.globalGainDb,
        bands: draftHw.bands,
      });
      // Update ONLY PEQ baseline fields so any unsaved Hardware Controls draft stays intact
      const nextCommitted: HardwareState = {
        ...committedHw,
        peqEnabled: draftHw.peqEnabled,
        globalGainDb: draftHw.globalGainDb,
        bands: structuredClone(draftHw.bands),
      };
      setCommittedHw(nextCommitted);
      setDevices((prev) =>
        prev.map((d) =>
          d.endpointId === activeDevice.endpointId
            ? { ...d, hardware: structuredClone(nextCommitted) }
            : d,
        ),
      );
      showToast(t(lang, 'toastSavedFlash'));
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
        setCommittedHw((prev) => (prev ? { ...prev, peqEnabled: true } : prev));
      } catch {
        // non-fatal; commit_peq_flash will also persist enabled state
      }
    }
    if (activeDevice.capabilities?.supportsRamPreview && settingsRef.current.peqLiveRamPreview) {
      scheduleRamPreview(activeDevice.endpointId, gain, res.bands);
    }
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
    const picked = await openFileDialog({
      multiple: false,
      filters: [{ name: 'AutoEQ / Equalizer APO', extensions: ['txt'] }],
    });
    if (!picked || typeof picked !== 'string') return;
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
    const outPath = await saveFileDialog({
      defaultPath: `${activeDevice.product ?? activeDevice.name}-peq.txt`,
      filters: [{ name: 'Equalizer APO', extensions: ['txt'] }],
    });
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
    if (!activeDevice) return;
    const prev = opts.id ? profiles.find((p) => p.id === opts.id) : undefined;
    const profile: SceneProfile = {
      id: opts.id ?? `p_${Date.now()}`,
      name: opts.name,
      deviceKey: prev?.deviceKey ?? activeDevice.deviceKey,
      autoApplyOnConnect: opts.autoApplyOnConnect,
      audioFormat: opts.refreshSnapshot
        ? opts.includeFormat
          ? activeDevice.currentFormat
          : null
        : (prev?.audioFormat ?? null),
      hardware: opts.refreshSnapshot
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
            }
          : null
        : (prev?.hardware ?? null),
    };
    try {
      const updated = await invoke<SceneProfile[]>('save_profile', { profile });
      setProfiles(updated);
      setActiveProfileId(profile.id);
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
      if (updatedDev.endpointId === activeDevice?.endpointId) {
        resetActiveHardware(updatedDev);
      }
      setActiveProfileId(profileId);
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
    const outPath = await saveFileDialog({
      defaultPath: 'audioflow-backup.json',
      filters: [{ name: 'AudioFlow Backup', extensions: ['json'] }],
    });
    if (!outPath) return;
    try {
      await invoke('export_backup_file', { filePath: outPath });
      showToast(t(lang, 'toastBackupExported'));
    } catch (e) {
      showToast(String(e));
    }
  };

  const handlePickImportBackup = async () => {
    const picked = await openFileDialog({
      multiple: false,
      filters: [{ name: 'AudioFlow Backup', extensions: ['json'] }],
    });
    if (!picked || typeof picked !== 'string') return;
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
                      <span className="badge badge-hw">
                        <Cpu size={12} />
                        <span>
                          {activeDevice.capabilities.schemeLabel ?? activeDevice.capabilities.driverName}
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
                  {deviceProfiles.length > 0 && (
                    <div className="header-profiles">
                      {deviceProfiles.map((p) => {
                        const isActive = activeProfileId === p.id;
                        return (
                          <div
                            key={p.id}
                            className={`header-profile-chip ${isActive ? 'is-active' : ''}`}
                          >
                            <button
                              type="button"
                              className="header-profile-apply"
                              title={formatProfileTooltip(p, lang)}
                              disabled={busy}
                              onClick={() => handleApplyProfile(p.id)}
                            >
                              {p.autoApplyOnConnect ? <Zap size={13} /> : <Bookmark size={13} />}
                              <span>{p.name}</span>
                            </button>
                            <button
                              type="button"
                              className="header-profile-edit"
                              title={t(lang, 'edit')}
                              aria-label={`${t(lang, 'edit')} ${p.name}`}
                              onClick={() => {
                                setEditingProfile(p);
                                setProfileModalOpen(true);
                              }}
                            >
                              <Pencil size={12} />
                            </button>
                            <button
                              type="button"
                              className="header-profile-del"
                              title={t(lang, 'delete')}
                              aria-label={`${t(lang, 'delete')} ${p.name}`}
                              onClick={() => setPendingDeleteProfile(p)}
                            >
                              <Trash2 size={12} />
                            </button>
                          </div>
                        );
                      })}
                    </div>
                  )}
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
                  settings.safeVolumeLimitEnabled && activeDevice.capabilities
                    ? settings.safeVolumeLimitPercent
                    : null
                }
                onChangeFormat={handleFormatChange}
                onChangeVolume={handleVolumeDrag}
                onCommitVolume={handleCommitVolume}
                onToggleMute={handleToggleMute}
              />

              {activeDevice.capabilities && draftHw ? (
                <>
                  {((activeDevice.capabilities.hasGainMode && draftHw.gainMode !== null) ||
                    (activeDevice.capabilities.hasDacWorkMode && draftHw.dacWorkMode !== null) ||
                    (activeDevice.capabilities.hasDacFilter && draftHw.dacFilter !== null) ||
                    (activeDevice.capabilities.hasDacBalance && draftHw.dacBalance !== null) ||
                    (activeDevice.capabilities.hasMicGain && draftHw.micGainDb !== null) ||
                    (activeDevice.capabilities.hasLedSwitch && draftHw.ledEnabled !== null)) && (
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
                      onRevert={handleRevertHwControls}
                      onSave={handleSaveHwControls}
                    />
                  )}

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
                  />
                </>
              ) : (
                <section className="card empty-state">
                  <div style={{ fontWeight: 600, fontSize: 15, color: 'var(--text-primary)' }}>
                    {t(lang, 'noDriverTitle')}
                  </div>
                  <div style={{ maxWidth: 460 }}>{t(lang, 'noDriverDesc')}</div>
                </section>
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
        onClose={() => setAutoEqMode(null)}
        onImportText={handleImportAutoEqText}
        onImportFromFile={handleImportAutoEqFromFile}
        onExportToFile={handleExportToFile}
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
            : t(lang, 'confirmResetTitle')
        }
        message={
          pendingConfirm?.type === 'import'
            ? t(lang, 'confirmImportMsg')
            : t(lang, 'confirmResetMsg')
        }
        confirmLabel={
          pendingConfirm?.type === 'import'
            ? t(lang, 'importBackupBtn')
            : t(lang, 'resetSettingsBtn')
        }
        danger={pendingConfirm?.type === 'reset'}
        onClose={() => setPendingConfirm(null)}
        onConfirm={() => {
          if (pendingConfirm?.type === 'reset') {
            handleConfirmResetSettings();
          } else if (pendingConfirm?.type === 'import') {
            handleConfirmImportBackup(pendingConfirm.filePath);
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
