import { t, type Lang } from '../i18n';
import type { AudioFormat, GainMode, HardwareState, SceneProfile, UnifiedDevice } from '../types';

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
  if ((committed.dreEnabled ?? null) !== (draft.dreEnabled ?? null)) return true;
  if ((committed.depopEnabled ?? null) !== (draft.depopEnabled ?? null)) return true;
  if (Math.abs((committed.micGainDb ?? 0) - (draft.micGainDb ?? 0)) > 0.05) return true;
  const ce = committed.extraValues ?? {};
  const de = draft.extraValues ?? {};
  const keys = new Set([...Object.keys(ce), ...Object.keys(de)]);
  for (const k of keys) {
    if (ce[k] !== de[k]) return true;
  }
  return false;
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
    dreEnabled: src.dreEnabled ?? null,
    depopEnabled: src.depopEnabled ?? null,
    extraValues: { ...(src.extraValues ?? {}) },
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
    if (p.hardware.dreEnabled !== null && p.hardware.dreEnabled !== undefined) {
      parts.push(`DRE ${p.hardware.dreEnabled ? t(lang, 'ledOn') : t(lang, 'ledOff')}`);
    }
    if (p.hardware.depopEnabled !== null && p.hardware.depopEnabled !== undefined) {
      parts.push(`DEPOP ${p.hardware.depopEnabled ? t(lang, 'ledOn') : t(lang, 'ledOff')}`);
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

/** True when a Tanchjim LUNA / LUNA AT / SPACE dongle is connected without libusb0 filter access. */
export function needsTanchjimLibusb0Guide(dev: UnifiedDevice): boolean {
  if (dev.capabilities && !dev.capabilities.isSoftwareEq) return false;
  if (dev.vid === 0x2fc6 && (dev.pid === 0xf0f0 || dev.pid === 0xf072 || dev.pid === 0xf070)) {
    return true;
  }
  const u = dev.name.toUpperCase();
  if (!u.includes('TANCHJIM')) return false;
  if (u.includes('LUNA') && !u.includes('LUNA II') && !u.includes('LUNA2')) return true;
  return (
    u.includes('SPACE') &&
    !u.includes('SPACE II') &&
    !u.includes('SPACE2') &&
    !u.includes('SPACE PRO') &&
    !u.includes('SPACE LITE')
  );
}
