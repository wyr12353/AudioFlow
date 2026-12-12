import { t, type Lang } from '../i18n';
import type { AudioFormat, GainMode, HardwareState, SceneProfile } from '../types';

export function formatGainMode(mode: GainMode, lang: Lang): string {
  return mode === 'High' ? t(lang, 'highGain') : mode === 'Medium' ? t(lang, 'mediumGain') : t(lang, 'lowGain');
}

export function formatAudioFormat(f: AudioFormat, sep = ' · '): string {
  const khz = f.sampleRate % 1000 === 0 ? String(f.sampleRate / 1000) : (f.sampleRate / 1000).toFixed(1);
  return `${f.bitDepth}-bit${sep}${khz} kHz`;
}

export function isHwControlsDirty(committed: HardwareState | null, draft: HardwareState | null): boolean {
  if (!committed || !draft) return false;
  if (committed.gainMode !== draft.gainMode) return true;
  if (committed.dacWorkMode !== draft.dacWorkMode) return true;
  if (committed.dacFilter !== draft.dacFilter) return true;
  if (committed.dacBalance !== draft.dacBalance) return true;
  if (committed.ledEnabled !== draft.ledEnabled) return true;
  return Math.abs((committed.micGainDb ?? 0) - (draft.micGainDb ?? 0)) > 0.05;
}

export function isPeqDirty(committed: HardwareState | null, draft: HardwareState | null): boolean {
  if (!committed || !draft) return false;
  if (committed.peqEnabled !== draft.peqEnabled) return true;
  if (Math.abs(committed.globalGainDb - draft.globalGainDb) > 0.05) return true;
  if (committed.bands.length !== draft.bands.length) return true;
  for (let i = 0; i < draft.bands.length; i++) {
    const a = committed.bands[i];
    const b = draft.bands[i];
    if (
      a.enabled !== b.enabled ||
      a.filterType !== b.filterType ||
      Math.round(a.freq) !== Math.round(b.freq) ||
      Math.abs(a.gain - b.gain) > 0.02 ||
      Math.abs(a.q - b.q) > 0.02
    ) {
      return true;
    }
  }
  return false;
}

export function mergeHwControls(base: HardwareState, src: HardwareState): HardwareState {
  return {
    ...base,
    gainMode: src.gainMode,
    dacWorkMode: src.dacWorkMode,
    dacFilter: src.dacFilter,
    dacBalance: src.dacBalance,
    micGainDb: src.micGainDb,
    ledEnabled: src.ledEnabled,
  };
}

export function deviceMatchesProfile(profile: SceneProfile, deviceKey: string | null | undefined): boolean {
  return !profile.deviceKey || !deviceKey || profile.deviceKey === deviceKey;
}

export function formatProfileSummaryParts(p: SceneProfile, lang: Lang): string[] {
  const parts: string[] = [];
  if (p.audioFormat) parts.push(formatAudioFormat(p.audioFormat, ' · '));
  if (p.hardware) {
    if (p.hardware.gainMode) {
      parts.push(formatGainMode(p.hardware.gainMode, lang));
    }
    if (p.hardware.dacWorkMode) {
      parts.push(p.hardware.dacWorkMode === 'ClassH' ? 'Class H' : 'Class AB');
    }
    if (p.hardware.dacFilter) parts.push(p.hardware.dacFilter);
    if (p.hardware.ledEnabled !== null && p.hardware.ledEnabled !== undefined) {
      parts.push(`LED ${p.hardware.ledEnabled ? t(lang, 'ledOn') : t(lang, 'ledOff')}`);
    }
    parts.push(p.hardware.peqEnabled ? 'PEQ ON' : 'PEQ OFF');
  }
  return parts;
}

export function formatProfileTooltip(p: SceneProfile, lang: Lang): string {
  const parts = [p.name, ...formatProfileSummaryParts(p, lang)];
  if (p.autoApplyOnConnect) parts.push(t(lang, 'bindAutoApply'));
  return parts.join(' · ');
}
