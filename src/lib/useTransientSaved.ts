import { useCallback, useEffect, useRef, useState } from 'react';

export interface StatusBadgeState {
  variant: 'warn' | 'ok';
  label: string;
  leaving: boolean;
  swapSeq: number;
}

export interface StatusBadgeLabels {
  saving: string;
  dirty: string;
  saved: string;
}

interface InternalBadge {
  phase: 'hidden' | 'saving' | 'dirty' | 'saved' | 'leaving';
  variant: 'warn' | 'ok';
  label: string;
  swapSeq: number;
}

const HIDDEN_BADGE: InternalBadge = {
  phase: 'hidden',
  variant: 'warn',
  label: '',
  swapSeq: 0,
};

/**
 * Deterministic status badge state machine for PEQ / hardware feedback.
 * Avoids circular effect feedback loops: all transitions are driven strictly by
 * external inputs (`endpointId`, `saving`, `dirty`) and explicit timer callbacks.
 */
export function useStatusBadge(
  endpointId: string,
  saving: boolean,
  dirty: boolean,
  labels: StatusBadgeLabels,
  holdMs = 2200,
  fadeMs = 170,
): StatusBadgeState | null {
  const [badge, setBadge] = useState<InternalBadge>(HIDDEN_BADGE);

  const prevEndpointRef = useRef(endpointId);
  const prevSavingRef = useRef(saving);
  const prevDirtyRef = useRef(dirty);
  const holdTimerRef = useRef<number | null>(null);
  const fadeTimerRef = useRef<number | null>(null);

  const clearTimers = useCallback(() => {
    if (holdTimerRef.current !== null) {
      window.clearTimeout(holdTimerRef.current);
      holdTimerRef.current = null;
    }
    if (fadeTimerRef.current !== null) {
      window.clearTimeout(fadeTimerRef.current);
      fadeTimerRef.current = null;
    }
  }, []);

  const scheduleFadeOut = useCallback(() => {
    if (fadeTimerRef.current !== null) window.clearTimeout(fadeTimerRef.current);
    setBadge((prev) => (prev.phase === 'hidden' ? prev : { ...prev, phase: 'leaving' }));
    fadeTimerRef.current = window.setTimeout(() => {
      fadeTimerRef.current = null;
      setBadge(HIDDEN_BADGE);
    }, fadeMs);
  }, [fadeMs]);

  useEffect(() => {
    if (prevEndpointRef.current !== endpointId) {
      prevEndpointRef.current = endpointId;
      prevSavingRef.current = saving;
      prevDirtyRef.current = dirty;
      clearTimers();
      if (saving) {
        setBadge({ phase: 'saving', variant: 'warn', label: labels.saving, swapSeq: 0 });
      } else if (dirty) {
        setBadge({ phase: 'dirty', variant: 'warn', label: labels.dirty, swapSeq: 0 });
      } else {
        setBadge(HIDDEN_BADGE);
      }
      return;
    }

    const wasSaving = prevSavingRef.current;
    const wasDirty = prevDirtyRef.current;
    prevSavingRef.current = saving;
    prevDirtyRef.current = dirty;

    if (saving) {
      clearTimers();
      setBadge((prev) => ({
        phase: 'saving',
        variant: 'warn',
        label: labels.saving,
        swapSeq: prev.phase !== 'hidden' && prev.variant !== 'warn' ? prev.swapSeq + 1 : prev.swapSeq,
      }));
      return;
    }

    if (dirty) {
      clearTimers();
      setBadge((prev) => ({
        phase: 'dirty',
        variant: 'warn',
        label: labels.dirty,
        swapSeq: prev.phase !== 'hidden' && prev.variant !== 'warn' ? prev.swapSeq + 1 : prev.swapSeq,
      }));
      return;
    }

    // Just finished saving cleanly -> show transient "saved" confirmation then fade out
    if (wasSaving) {
      clearTimers();
      setBadge((prev) => ({
        phase: 'saved',
        variant: 'ok',
        label: labels.saved,
        swapSeq: prev.phase !== 'hidden' && prev.variant !== 'ok' ? prev.swapSeq + 1 : prev.swapSeq,
      }));
      holdTimerRef.current = window.setTimeout(() => {
        holdTimerRef.current = null;
        scheduleFadeOut();
      }, holdMs);
      return;
    }

    // Neither saving nor dirty nor newly saved: if we were showing dirty, fade out cleanly
    if (wasDirty) {
      scheduleFadeOut();
    }
  }, [endpointId, saving, dirty, labels.saving, labels.dirty, labels.saved, holdMs, fadeMs, clearTimers, scheduleFadeOut]);

  // Keep visible label localized if user changes language while badge is displayed
  useEffect(() => {
    setBadge((prev) => {
      if (prev.phase === 'saving' && prev.label !== labels.saving) {
        return { ...prev, label: labels.saving };
      }
      if (prev.phase === 'dirty' && prev.label !== labels.dirty) {
        return { ...prev, label: labels.dirty };
      }
      if (prev.phase === 'saved' && prev.label !== labels.saved) {
        return { ...prev, label: labels.saved };
      }
      return prev;
    });
  }, [labels.saving, labels.dirty, labels.saved]);

  useEffect(() => clearTimers, [clearTimers]);

  if (badge.phase === 'hidden') return null;
  return {
    variant: badge.variant,
    label: badge.label,
    leaving: badge.phase === 'leaving',
    swapSeq: badge.swapSeq,
  };
}
