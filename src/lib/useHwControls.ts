import { useCallback, useEffect, useRef, useState, type Dispatch, type MutableRefObject, type SetStateAction } from 'react';
import { t, type Lang } from '../i18n';
import { mergeHwControls } from './hardware';
import { formatUserError, ipc } from './ipc';
import type { HardwareState, UnifiedDevice } from '../types';

interface PendingHwWrite {
  endpointId: string;
  hw: HardwareState;
  ledTurnedOn: boolean;
  reloadsAll: boolean;
}

interface UseHwControlsOptions {
  activeDevice: UnifiedDevice | null;
  selectedIdRef: MutableRefObject<string | null>;
  draftHwRef: MutableRefObject<HardwareState | null>;
  committedHwRef: MutableRefObject<HardwareState | null>;
  langRef: MutableRefObject<Lang>;
  setDevices: Dispatch<SetStateAction<UnifiedDevice[]>>;
  setCommittedHw: Dispatch<SetStateAction<HardwareState | null>>;
  setDraftHw: Dispatch<SetStateAction<HardwareState | null>>;
  setActiveProfileId: Dispatch<SetStateAction<string | null>>;
  updateDeviceHardware: (endpointId: string, hw: HardwareState) => void;
  clearRamTimer: () => void;
  onFullStateReload: () => void;
  showToast: (msg: string) => void;
}

/**
 * Serialized auto-apply queue for hardware DAC registers (gain, filter, work mode,
 * balance, mic gain, LED/DRE/Depop, and vendor extra controls).
 * Coalesces rapid clicks (40ms) and slider drags (260ms) while reconciling with
 * backend hardware truth if a partial multi-register write fails.
 */
export function useHwControls({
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
  onFullStateReload,
  showToast,
}: UseHwControlsOptions) {
  const [savingHw, setSavingHw] = useState(false);
  const hwAutoTimerRef = useRef<number | null>(null);
  const pendingHwWriteRef = useRef<PendingHwWrite | null>(null);
  const hwFlushInFlightRef = useRef(false);

  const flushPendingHwAuto = useCallback(async () => {
    if (hwFlushInFlightRef.current) return;
    const pending = pendingHwWriteRef.current;
    if (!pending) return;
    pendingHwWriteRef.current = null;
    hwFlushInFlightRef.current = true;
    setSavingHw(true);
    try {
      const { endpointId: ep, hw: nextHw, ledTurnedOn, reloadsAll } = pending;
      if (reloadsAll) {
        clearRamTimer();
      }
      const updated = await ipc.applyHardwareControls(ep, {
        gainMode: nextHw.gainMode,
        dacWorkMode: nextHw.dacWorkMode,
        dacFilter: nextHw.dacFilter,
        dacBalance: nextHw.dacBalance,
        micGainDb: nextHw.micGainDb,
        ledEnabled: nextHw.ledEnabled,
        dreEnabled: nextHw.dreEnabled ?? null,
        depopEnabled: nextHw.depopEnabled ?? null,
        extraValues: nextHw.extraValues ?? {},
      });
      if (selectedIdRef.current !== ep) {
        updateDeviceHardware(ep, updated);
      } else if (reloadsAll) {
        clearRamTimer();
        onFullStateReload();
        const fresh = structuredClone(updated);
        const freshDraft = structuredClone(fresh);
        committedHwRef.current = fresh;
        draftHwRef.current = freshDraft;
        setCommittedHw(fresh);
        setDraftHw(freshDraft);
        updateDeviceHardware(ep, fresh);
      } else {
        const merged = committedHwRef.current
          ? mergeHwControls(committedHwRef.current, updated)
          : updated;
        committedHwRef.current = merged;
        setCommittedHw(merged);
        updateDeviceHardware(ep, merged);
        if (!pendingHwWriteRef.current) {
          const nextDraft = draftHwRef.current
            ? mergeHwControls(draftHwRef.current, updated)
            : updated;
          draftHwRef.current = nextDraft;
          setDraftHw(nextDraft);
        }
      }
      if (ledTurnedOn) {
        showToast(t(langRef.current, 'toastLedEnabledHint'));
      }
    } catch (e) {
      showToast(formatUserError(e, langRef.current));
      const ep = pending.endpointId;
      try {
        const latestDevs = await ipc.listDevices();
        setDevices(latestDevs);
        const latestHw = latestDevs.find((d) => d.endpointId === ep)?.hardware ?? null;
        if (latestHw && selectedIdRef.current === ep) {
          const mergedCommitted = committedHwRef.current
            ? mergeHwControls(committedHwRef.current, latestHw)
            : structuredClone(latestHw);
          committedHwRef.current = mergedCommitted;
          setCommittedHw(mergedCommitted);
          if (!pendingHwWriteRef.current) {
            const mergedDraft = draftHwRef.current
              ? mergeHwControls(draftHwRef.current, latestHw)
              : structuredClone(latestHw);
            draftHwRef.current = mergedDraft;
            setDraftHw(mergedDraft);
          }
          return;
        }
      } catch {
        // fall through to local committed fallback
      }
      const fallback = committedHwRef.current;
      if (fallback && selectedIdRef.current === ep) {
        const nextDraft = draftHwRef.current
          ? mergeHwControls(draftHwRef.current, fallback)
          : fallback;
        draftHwRef.current = nextDraft;
        setDraftHw(nextDraft);
      }
    } finally {
      hwFlushInFlightRef.current = false;
      if (pendingHwWriteRef.current) {
        void flushPendingHwAuto();
      } else {
        setSavingHw(false);
      }
    }
  }, [
    clearRamTimer,
    committedHwRef,
    draftHwRef,
    langRef,
    onFullStateReload,
    selectedIdRef,
    setCommittedHw,
    setDevices,
    setDraftHw,
    showToast,
    updateDeviceHardware,
  ]);

  const applyHwPatchAuto = useCallback(
    (updater: (prev: HardwareState) => HardwareState, debounceMs: number, reloadsAll = false) => {
      const dev = activeDevice;
      const prevHw = draftHwRef.current;
      if (!dev || !prevHw) return;
      const nextHw = updater(prevHw);
      const ledTurnedOn = prevHw.ledEnabled === false && nextHw.ledEnabled === true;
      draftHwRef.current = nextHw;
      setDraftHw(nextHw);
      setActiveProfileId(null);

      const prevQueued = pendingHwWriteRef.current;
      const sameDevice = prevQueued?.endpointId === dev.endpointId;
      pendingHwWriteRef.current = {
        endpointId: dev.endpointId,
        hw: nextHw,
        ledTurnedOn: ledTurnedOn || Boolean(sameDevice && prevQueued?.ledTurnedOn),
        reloadsAll: reloadsAll || Boolean(sameDevice && prevQueued?.reloadsAll),
      };

      if (hwAutoTimerRef.current !== null) {
        window.clearTimeout(hwAutoTimerRef.current);
        hwAutoTimerRef.current = null;
      }
      hwAutoTimerRef.current = window.setTimeout(() => {
        hwAutoTimerRef.current = null;
        void flushPendingHwAuto();
      }, debounceMs);
    },
    [activeDevice, draftHwRef, flushPendingHwAuto, setActiveProfileId, setDraftHw],
  );

  const flushImmediatelyIfScheduled = useCallback(() => {
    if (hwAutoTimerRef.current !== null) {
      window.clearTimeout(hwAutoTimerRef.current);
      hwAutoTimerRef.current = null;
      void flushPendingHwAuto();
    }
  }, [flushPendingHwAuto]);

  useEffect(
    () => () => {
      if (hwAutoTimerRef.current !== null) {
        window.clearTimeout(hwAutoTimerRef.current);
      }
    },
    [],
  );

  const hasPendingHw = useCallback(
    () =>
      pendingHwWriteRef.current !== null ||
      hwFlushInFlightRef.current ||
      hwAutoTimerRef.current !== null,
    [],
  );

  return {
    savingHw,
    hasPendingHw,
    applyHwPatchAuto,
    flushImmediatelyIfScheduled,
  };
}
