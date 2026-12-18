import { useCallback, useEffect, useMemo, useRef, useState, type Dispatch, type MutableRefObject, type SetStateAction } from 'react';
import { t, type Lang } from '../i18n';
import {
  clampGlobalGainDb,
  computeCombinedCurve,
  computePerceptualLoudnessDb,
  recommendedPreampDb,
} from './biquad';
import { formatUserError, ipc } from './ipc';
import { PeqRamScheduler } from './peqScheduler';
import type {
  AppSettings,
  HardwareState,
  PeqBand,
  PeqSlotSnapshot,
  UnifiedDevice,
} from '../types';

interface UsePeqDraftOptions {
  activeDevice: UnifiedDevice | null;
  draftHw: HardwareState | null;
  committedHw: HardwareState | null;
  peqDirty: boolean;
  autoPreamp: boolean;
  savingHwRef: MutableRefObject<boolean>;
  committedHwRef: MutableRefObject<HardwareState | null>;
  selectedIdRef: MutableRefObject<string | null>;
  settingsRef: MutableRefObject<AppSettings>;
  langRef: MutableRefObject<Lang>;
  setAutoPreamp: Dispatch<SetStateAction<boolean>>;
  setCommittedHw: Dispatch<SetStateAction<HardwareState | null>>;
  setDraftHw: Dispatch<SetStateAction<HardwareState | null>>;
  setActiveProfileId: Dispatch<SetStateAction<string | null>>;
  updateDeviceHardware: (endpointId: string, hw: HardwareState) => void;
  onRequestWriteOnlyConfirm: () => void;
  showToast: (msg: string) => void;
}

const makeFlatSnapshot = (bands: PeqBand[]): PeqSlotSnapshot => ({
  bands: bands.map((b) => ({ ...b, gain: 0, filterType: 'PK' as const, enabled: true })),
  globalGainDb: 0,
});

/**
 * Encapsulates PEQ editing state machine: undo/redo history, debounced live RAM preview
 * (with Flash-commit mutual exclusion), A/B loudness-matched compare, hardware slot switching,
 * curve bypass toggle, revert, and Flash commit (including write-only first-write guard).
 */
export function usePeqDraft({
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
  onRequestWriteOnlyConfirm,
  showToast,
}: UsePeqDraftOptions) {
  const [savingFlash, setSavingFlash] = useState(false);
  const [switchingSlot, setSwitchingSlot] = useState(false);
  const [peqUndoStack, setPeqUndoStack] = useState<PeqSlotSnapshot[]>([]);
  const [peqRedoStack, setPeqRedoStack] = useState<PeqSlotSnapshot[]>([]);
  const [abSlot, setAbSlot] = useState<'A' | 'B'>('A');
  const [abOtherSlot, setAbOtherSlot] = useState<PeqSlotSnapshot | null>(null);
  const [loudnessMatch, setLoudnessMatch] = useState(false);

  const lastUndoPushRef = useRef<number>(0);
  const savingFlashRef = useRef(false);
  const togglingPeqRef = useRef(false);
  const confirmedWriteOnlyRef = useRef<Set<string>>(new Set());

  const ramSchedulerRef = useRef<PeqRamScheduler<PeqBand> | null>(null);
  if (!ramSchedulerRef.current) {
    ramSchedulerRef.current = new PeqRamScheduler<PeqBand>({
      debounceMs: 160,
      isBlocked: () => savingFlashRef.current,
      sendRam: (endpointId, gainDb, bands, generation) =>
        ipc.applyPeqRam(endpointId, gainDb, bands, generation),
      onApplied: ({ endpointId, gainDb, bands, instantCommit }) => {
        if (instantCommit && selectedIdRef.current === endpointId) {
          const cur = committedHwRef.current;
          if (cur) {
            const nextCommitted: HardwareState = {
              ...cur,
              globalGainDb: gainDb,
              bands: structuredClone(bands),
            };
            committedHwRef.current = nextCommitted;
            setCommittedHw(nextCommitted);
            updateDeviceHardware(endpointId, nextCommitted);
          }
        }
      },
      onError: (_endpointId, err) => {
        showToast(formatUserError(err, langRef.current));
      },
      onInvalidateBackend: (endpointId) => {
        ipc.invalidatePeqRam(endpointId).catch(() => {});
      },
    });
  }

  const clearRamTimer = useCallback((endpointId?: string, notifyBackend = true) => {
    const sched = ramSchedulerRef.current;
    if (!sched) return;
    const ep = endpointId ?? selectedIdRef.current;
    if (ep) {
      sched.invalidate(ep, notifyBackend);
    } else {
      sched.invalidateAll(notifyBackend);
    }
  }, [selectedIdRef]);

  useEffect(() => () => ramSchedulerRef.current?.dispose(), []);

  const resetPeqHistory = useCallback(() => {
    clearRamTimer(undefined, false);
    setPeqUndoStack([]);
    setPeqRedoStack([]);
    lastUndoPushRef.current = 0;
  }, [clearRamTimer]);

  const resetAbCompare = useCallback(() => {
    setAbSlot('A');
    setAbOtherSlot(null);
    setLoudnessMatch(false);
  }, []);

  const scheduleRamPreview = useCallback(
    (endpointId: string, gainDb: number, bands: PeqBand[], instantCommit = false) => {
      ramSchedulerRef.current?.schedule(endpointId, gainDb, bands, instantCommit);
    },
    [],
  );

  const loudnessCompDb = useMemo(() => {
    if (!loudnessMatch || !draftHw || !abOtherSlot) return 0;
    const curL = computePerceptualLoudnessDb(draftHw.bands, draftHw.globalGainDb);
    const otherL = computePerceptualLoudnessDb(abOtherSlot.bands, abOtherSlot.globalGainDb);
    const targetL = Math.min(curL, otherL);
    return Math.round((targetL - curL) * 10) / 10;
  }, [loudnessMatch, draftHw, abOtherSlot]);

  const effectiveLiveGain = useCallback(
    (
      rawGain: number,
      bands: PeqBand[],
      other: PeqSlotSnapshot | null,
      matchOn: boolean,
      caps?: UnifiedDevice['capabilities'],
    ): number => {
      if (!matchOn || !other) return rawGain;
      const curL = computePerceptualLoudnessDb(bands, rawGain);
      const otherL = computePerceptualLoudnessDb(other.bands, other.globalGainDb);
      const delta = Math.min(0, Math.min(curL, otherL) - curL);
      return clampGlobalGainDb(Math.round((rawGain + delta) * 10) / 10, caps);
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
      const sendGain = effectiveLiveGain(rawGain, bands, other, matchOn, dev.capabilities);
      scheduleRamPreview(
        dev.endpointId,
        sendGain,
        bands,
        Boolean(dev.capabilities.instantCommit && !matchOn),
      );
    },
    [effectiveLiveGain, scheduleRamPreview, settingsRef],
  );

  const recordPeqHistory = (prevBands: PeqBand[], prevGain: number, coalesce = true) => {
    const now = Date.now();
    if (coalesce && now - lastUndoPushRef.current < 450) {
      lastUndoPushRef.current = now;
      return;
    }
    lastUndoPushRef.current = now;
    const snap: PeqSlotSnapshot = {
      bands: structuredClone(prevBands),
      globalGainDb: prevGain,
    };
    setPeqUndoStack((prev) => [...prev.slice(-39), snap]);
    setPeqRedoStack([]);
  };

  const handleUndoPeq = () => {
    if (!activeDevice || !draftHw || peqUndoStack.length === 0) return;
    const prevSnap = peqUndoStack[peqUndoStack.length - 1];
    const currentSnap: PeqSlotSnapshot = {
      bands: structuredClone(draftHw.bands),
      globalGainDb: draftHw.globalGainDb,
    };
    lastUndoPushRef.current = 0;
    setPeqUndoStack((s) => s.slice(0, -1));
    setPeqRedoStack((s) => [...s.slice(-39), currentSnap]);
    setDraftHw({ ...draftHw, bands: prevSnap.bands, globalGainDb: prevSnap.globalGainDb });
    setActiveProfileId(null);
    triggerLiveRamPreview(
      activeDevice,
      prevSnap.globalGainDb,
      prevSnap.bands,
      abOtherSlot,
      loudnessMatch,
    );
  };

  const handleRedoPeq = () => {
    if (!activeDevice || !draftHw || peqRedoStack.length === 0) return;
    const nextSnap = peqRedoStack[peqRedoStack.length - 1];
    const currentSnap: PeqSlotSnapshot = {
      bands: structuredClone(draftHw.bands),
      globalGainDb: draftHw.globalGainDb,
    };
    lastUndoPushRef.current = 0;
    setPeqRedoStack((s) => s.slice(0, -1));
    setPeqUndoStack((s) => [...s.slice(-39), currentSnap]);
    setDraftHw({ ...draftHw, bands: nextSnap.bands, globalGainDb: nextSnap.globalGainDb });
    setActiveProfileId(null);
    triggerLiveRamPreview(
      activeDevice,
      nextSnap.globalGainDb,
      nextSnap.bands,
      abOtherSlot,
      loudnessMatch,
    );
  };

  const handleSelectPeqSlot = async (slot: number) => {
    if (!activeDevice || switchingSlot || savingFlash || savingHwRef.current) return;
    const ep = activeDevice.endpointId;
    clearRamTimer(ep, true);
    setSwitchingSlot(true);
    try {
      const nextHw = await ipc.selectPeqSlot(ep, slot);
      if (selectedIdRef.current !== ep) return;
      const snap = structuredClone(nextHw);
      setCommittedHw(snap);
      setDraftHw(structuredClone(snap));
      updateDeviceHardware(ep, snap);
      setPeqUndoStack([]);
      setPeqRedoStack([]);
      resetAbCompare();
      setActiveProfileId(null);
      showToast(t(langRef.current, 'toastSlotSwitched'));
    } catch (e) {
      showToast(formatUserError(e, langRef.current));
    } finally {
      setSwitchingSlot(false);
    }
  };

  const applyBandMutation = (nextBands: PeqBand[], explicitGain?: number, coalesce = true) => {
    if (!activeDevice || !draftHw) return;
    recordPeqHistory(draftHw.bands, draftHw.globalGainDb, coalesce);
    let nextGain = explicitGain ?? draftHw.globalGainDb;
    if (autoPreamp && explicitGain === undefined) {
      const { maxPositiveDb } = computeCombinedCurve(nextBands);
      nextGain = recommendedPreampDb(maxPositiveDb, activeDevice.capabilities);
    }
    setDraftHw({ ...draftHw, bands: nextBands, globalGainDb: nextGain });
    setActiveProfileId(null);
    triggerLiveRamPreview(activeDevice, nextGain, nextBands, abOtherSlot, loudnessMatch);
  };

  const handleChangeGlobalGain = (gainDb: number) => {
    if (!activeDevice || !draftHw) return;
    const clampedGain = clampGlobalGainDb(gainDb, activeDevice.capabilities);
    recordPeqHistory(draftHw.bands, draftHw.globalGainDb, true);
    setDraftHw({ ...draftHw, globalGainDb: clampedGain });
    setActiveProfileId(null);
    triggerLiveRamPreview(activeDevice, clampedGain, draftHw.bands, abOtherSlot, loudnessMatch);
  };

  const handleToggleAutoPreamp = (nextAuto: boolean) => {
    setAutoPreamp(nextAuto);
    if (nextAuto && activeDevice && draftHw) {
      const { maxPositiveDb } = computeCombinedCurve(draftHw.bands);
      const nextGain = recommendedPreampDb(maxPositiveDb, activeDevice.capabilities);
      if (nextGain !== draftHw.globalGainDb) {
        setDraftHw({ ...draftHw, globalGainDb: nextGain });
        setActiveProfileId(null);
        triggerLiveRamPreview(activeDevice, nextGain, draftHw.bands, abOtherSlot, loudnessMatch);
      }
    }
  };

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
    const other = abOtherSlot ?? makeFlatSnapshot(draftHw.bands);
    if (!abOtherSlot) setAbOtherSlot(other);
    triggerLiveRamPreview(activeDevice, draftHw.globalGainDb, draftHw.bands, other, nextOn);
  };

  const handleTogglePeqEnabled = async (enabled: boolean) => {
    if (!activeDevice || !draftHw || !committedHw || togglingPeqRef.current) return;
    const ep = activeDevice.endpointId;
    const snapGain = draftHw.globalGainDb;
    const snapBands = structuredClone(draftHw.bands);
    const isWalkplay = activeDevice.capabilities?.driverId === 'walkplay';
    const isSoftEq = Boolean(activeDevice.capabilities?.isSoftwareEq);
    const hadUnsavedCurve = !enabled && peqDirty && !isSoftEq;
    togglingPeqRef.current = true;
    clearRamTimer(ep, true);
    setDraftHw((prev) => (prev ? { ...prev, peqEnabled: enabled } : prev));
    try {
      if (hadUnsavedCurve) {
        await ipc.applyPeqRam(ep, snapGain, snapBands);
      }
      await ipc.setPeqEnabled(ep, enabled);
      if (selectedIdRef.current !== ep) return;
      const cur = committedHwRef.current;
      if (cur) {
        // WalkPlay stashes the RAM curve to eq_bypass_stash.json on bypass; other Flash DACs
        // still need an explicit Save-to-Flash so keep peqDirty intact for them.
        const persistCurve = hadUnsavedCurve && isWalkplay;
        const nextCommitted: HardwareState = persistCurve
          ? { ...cur, peqEnabled: enabled, globalGainDb: snapGain, bands: snapBands }
          : { ...cur, peqEnabled: enabled };
        committedHwRef.current = nextCommitted;
        setCommittedHw(nextCommitted);
        updateDeviceHardware(ep, nextCommitted);
      }
    } catch (e) {
      if (selectedIdRef.current === ep) {
        setDraftHw((prev) => (prev ? { ...prev, peqEnabled: !enabled } : prev));
      }
      showToast(formatUserError(e, langRef.current));
    } finally {
      togglingPeqRef.current = false;
    }
  };

  const handleFlatPeq = () => {
    if (!draftHw) return;
    const flat = draftHw.bands.map((b) => ({
      ...b,
      gain: 0,
      filterType: 'PK' as const,
      enabled: true,
    }));
    applyBandMutation(flat, 0, false);
  };

  const handleRevertPeq = async () => {
    if (!activeDevice || !committedHw || !draftHw) return;
    clearRamTimer(activeDevice.endpointId, true);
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
        await ipc.applyPeqRam(activeDevice.endpointId, restoredGain, restoredBands);
      }
      showToast(t(langRef.current, 'toastReverted'));
    } catch (e) {
      showToast(formatUserError(e, langRef.current));
    }
  };

  const executeSaveFlash = async () => {
    if (!activeDevice || !draftHw || !committedHw || savingFlash || savingHwRef.current) return;
    const ep = activeDevice.endpointId;
    const isSoftEq = Boolean(activeDevice.capabilities?.isSoftwareEq);
    const snapEnabled = draftHw.peqEnabled;
    const snapGain = draftHw.globalGainDb;
    const snapBands = structuredClone(draftHw.bands);
    clearRamTimer(ep, true);
    if (savingFlashRef.current) return;
    savingFlashRef.current = true;
    setSavingFlash(true);
    try {
      await ipc.commitPeqFlash(ep, snapEnabled, snapGain, snapBands);
      if (selectedIdRef.current !== ep) return;
      const cur = committedHwRef.current;
      if (cur) {
        const nextCommitted: HardwareState = {
          ...cur,
          peqEnabled: snapEnabled,
          globalGainDb: snapGain,
          bands: snapBands,
        };
        committedHwRef.current = nextCommitted;
        setCommittedHw(nextCommitted);
        updateDeviceHardware(ep, nextCommitted);
      }
      setLoudnessMatch(false);
      showToast(isSoftEq ? t(langRef.current, 'toastSoftEqSaved') : t(langRef.current, 'toastSavedFlash'));
    } catch (e) {
      showToast(formatUserError(e, langRef.current));
    } finally {
      savingFlashRef.current = false;
      setSavingFlash(false);
    }
  };

  const handleSaveFlash = async () => {
    if (!activeDevice || !draftHw || !committedHw || savingFlash || savingHwRef.current) return;
    if (
      activeDevice.capabilities?.writeOnly &&
      !confirmedWriteOnlyRef.current.has(activeDevice.endpointId)
    ) {
      onRequestWriteOnlyConfirm();
      return;
    }
    await executeSaveFlash();
  };

  const confirmWriteOnlyAndSave = () => {
    if (activeDevice) confirmedWriteOnlyRef.current.add(activeDevice.endpointId);
    void executeSaveFlash();
  };

  return {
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
  };
}
