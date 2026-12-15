import { useCallback, useEffect, useRef, useState, type Dispatch, type MutableRefObject, type SetStateAction } from 'react';
import { t, type Lang } from '../i18n';
import { mergeHwControls } from './hardware';
import { HwControlQueue, type HwWriteItem } from './hwQueue';
import { formatUserError, ipc } from './ipc';
import type { HardwareState, UnifiedDevice } from '../types';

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
  clearRamTimer: (endpointId?: string, notifyBackend?: boolean) => void;
  onFullStateReload: () => void;
  showToast: (msg: string) => void;
}

/**
 * Per-endpoint bucketed auto-apply queue for hardware DAC registers (gain, filter, work mode,
 * balance, mic gain, LED/DRE/Depop, and vendor extra controls).
 * Isolates writes per endpoint so switching devices never clobbers an unflushed pending write,
 * while reconciling with backend hardware truth if a partial multi-register write fails.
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

  const sendItemRef = useRef<(item: HwWriteItem<HardwareState>) => Promise<void>>(async () => {});
  const queueRef = useRef<HwControlQueue<HardwareState> | null>(null);
  if (!queueRef.current) {
    queueRef.current = new HwControlQueue<HardwareState>({
      send: (item) => sendItemRef.current(item),
      onSavingChange: setSavingHw,
    });
  }

  sendItemRef.current = async (pending: HwWriteItem<HardwareState>) => {
    const { endpointId: ep, hw: nextHw, ledTurnedOn, reloadsAll } = pending;
    try {
      if (reloadsAll) {
        clearRamTimer(ep, true);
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
        clearRamTimer(ep, true);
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
        if (!queueRef.current?.hasQueuedWrite(ep)) {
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
          if (!queueRef.current?.hasQueuedWrite(ep)) {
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
      if (fallback && selectedIdRef.current === ep && !queueRef.current?.hasQueuedWrite(ep)) {
        const nextDraft = draftHwRef.current
          ? mergeHwControls(draftHwRef.current, fallback)
          : fallback;
        draftHwRef.current = nextDraft;
        setDraftHw(nextDraft);
      }
    }
  };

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

      queueRef.current?.enqueue(
        {
          endpointId: dev.endpointId,
          hw: nextHw,
          ledTurnedOn,
          reloadsAll,
        },
        debounceMs,
      );
    },
    [activeDevice, draftHwRef, setActiveProfileId, setDraftHw],
  );

  const flushImmediatelyIfScheduled = useCallback((endpointId?: string) => {
    if (endpointId) {
      queueRef.current?.flushEndpoint(endpointId);
    } else {
      queueRef.current?.flushAll();
    }
  }, []);

  useEffect(() => () => queueRef.current?.dispose(), []);

  const hasPendingHw = useCallback(
    (endpointId?: string) => Boolean(queueRef.current?.hasPending(endpointId)),
    [],
  );

  return {
    savingHw,
    hasPendingHw,
    applyHwPatchAuto,
    flushImmediatelyIfScheduled,
  };
}
