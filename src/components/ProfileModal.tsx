import { useCallback, useEffect, useState } from 'react';
import { AppWindow, BookmarkPlus, Pencil, Plus, RefreshCw, X } from 'lucide-react';
import { t, type Lang } from '../i18n';
import { formatAudioFormat, formatGainMode } from '../lib/hardware';
import { ipc } from '../lib/ipc';
import type { HardwareState, SceneProfile, UnifiedDevice } from '../types';
import { Modal } from './Modal';
import { ScrollArea } from './ScrollArea';

function normalizeProcessInput(raw: string): string | null {
  const trimmed = raw.trim().replace(/^"+|"+$/g, '').trim();
  if (!trimmed) return null;
  const base = trimmed.split(/[\\/]/).pop()?.trim() ?? '';
  if (!base || base.length > 128 || /[<>:"|?*]/.test(base)) return null;
  const lower = base.toLowerCase();
  const normalized = lower.includes('.') ? lower : `${lower}.exe`;
  return normalized === '.exe' ? null : normalized;
}

interface ProfileModalProps {
  lang: Lang;
  open: boolean;
  device: UnifiedDevice | null;
  draftHw: HardwareState | null;
  existingProfiles: SceneProfile[];
  editingProfile: SceneProfile | null;
  onClose: () => void;
  onSave: (opts: {
    id?: string;
    name: string;
    includeFormat: boolean;
    includeHardware: boolean;
    includeVolume: boolean;
    autoApplyOnConnect: boolean;
    refreshSnapshot: boolean;
    triggerProcesses: string[];
  }) => void;
}

export function ProfileModal({
  lang,
  open,
  device,
  draftHw,
  existingProfiles,
  editingProfile,
  onClose,
  onSave,
}: ProfileModalProps) {
  const [name, setName] = useState('');
  const [targetId, setTargetId] = useState<string>('');
  const [includeFormat, setIncludeFormat] = useState(true);
  const [includeHardware, setIncludeHardware] = useState(true);
  const [includeVolume, setIncludeVolume] = useState(false);
  const [autoApply, setAutoApply] = useState(false);
  const [refreshSnapshot, setRefreshSnapshot] = useState(true);
  const [triggerProcesses, setTriggerProcesses] = useState<string[]>([]);
  const [processDraft, setProcessDraft] = useState('');
  const [runningProcesses, setRunningProcesses] = useState<string[]>([]);
  const [loadingProcs, setLoadingProcs] = useState(false);

  const hasDraftHw = draftHw !== null;

  const refreshRunningApps = useCallback(() => {
    setLoadingProcs(true);
    ipc
      .listRunningProcesses()
      .then((list) => setRunningProcesses(list))
      .catch(() => setRunningProcesses([]))
      .finally(() => setLoadingProcs(false));
  }, []);

  useEffect(() => {
    if (!open) return;
    setProcessDraft('');
    refreshRunningApps();
    if (editingProfile) {
      setName(editingProfile.name);
      setTargetId(editingProfile.id);
      setIncludeFormat(Boolean(editingProfile.audioFormat));
      setIncludeHardware(Boolean(editingProfile.hardware));
      setIncludeVolume(editingProfile.volume !== null && editingProfile.volume !== undefined);
      setAutoApply(editingProfile.autoApplyOnConnect);
      setRefreshSnapshot(false);
      setTriggerProcesses([...(editingProfile.triggerProcesses ?? [])]);
    } else {
      setName('');
      setTargetId('');
      setIncludeFormat(true);
      setIncludeHardware(hasDraftHw);
      setIncludeVolume(false);
      setAutoApply(false);
      setRefreshSnapshot(true);
      setTriggerProcesses([]);
    }
  }, [open, editingProfile, hasDraftHw, refreshRunningApps]);

  const addTriggerProcess = (raw: string) => {
    const norm = normalizeProcessInput(raw);
    if (!norm) return;
    setTriggerProcesses((prev) => (prev.includes(norm) || prev.length >= 20 ? prev : [...prev, norm]));
    setProcessDraft('');
  };

  const removeTriggerProcess = (proc: string) => {
    setTriggerProcesses((prev) => prev.filter((p) => p !== proc));
  };

  const availableRunningApps = runningProcesses.filter(
    (exe) => !triggerProcesses.includes(exe.toLowerCase()),
  );

  const currentVolPct = device ? Math.round(device.volume * 100) : null;

  const previewChips: string[] = [];
  if (includeFormat && device?.currentFormat) {
    previewChips.push(formatAudioFormat(device.currentFormat));
  }
  if (includeVolume && currentVolPct !== null) {
    previewChips.push(`Vol ${currentVolPct}%`);
  }
  if (includeHardware && draftHw) {
    if (draftHw.gainMode) {
      previewChips.push(formatGainMode(draftHw.gainMode, lang));
    }
    if (draftHw.dacWorkMode) {
      previewChips.push(draftHw.dacWorkMode === 'ClassH' ? 'Class H' : 'Class AB');
    }
    if (draftHw.dacFilter) previewChips.push(draftHw.dacFilter);
    if (draftHw.ledEnabled !== null) {
      previewChips.push(`LED ${draftHw.ledEnabled ? t(lang, 'ledOn') : t(lang, 'ledOff')}`);
    }
    if (draftHw.dreEnabled !== null && draftHw.dreEnabled !== undefined) {
      previewChips.push(`DRE ${draftHw.dreEnabled ? t(lang, 'ledOn') : t(lang, 'ledOff')}`);
    }
    if (draftHw.depopEnabled !== null && draftHw.depopEnabled !== undefined) {
      previewChips.push(`DEPOP ${draftHw.depopEnabled ? t(lang, 'ledOn') : t(lang, 'ledOff')}`);
    }
    if (draftHw.dacBalance !== null && draftHw.dacBalance !== 0) {
      previewChips.push(
        draftHw.dacBalance < 0 ? `L +${Math.abs(draftHw.dacBalance)}` : `R +${draftHw.dacBalance}`,
      );
    }
    const extraCount = Object.keys(draftHw.extraValues ?? {}).length;
    if (extraCount > 0) {
      previewChips.push(`+${extraCount} DSP`);
    }
    const activeBands = draftHw.bands.filter(
      (b) => b.enabled && (b.filterType === 'LP' || b.filterType === 'HP' || Math.abs(b.gain) > 0.01),
    ).length;
    previewChips.push(draftHw.peqEnabled ? `PEQ (${activeBands} bands)` : 'PEQ Off');
  }

  return (
    <Modal
      lang={lang}
      open={open}
      title={editingProfile ? t(lang, 'editProfileTitle') : t(lang, 'saveProfileTitle')}
      icon={editingProfile ? <Pencil size={15} /> : <BookmarkPlus size={16} />}
      onClose={onClose}
    >
      <form
        className="dialog-form"
        onSubmit={(e) => {
          e.preventDefault();
          const trimmed = name.trim();
          if (!trimmed) return;
          const pendingNorm = normalizeProcessInput(processDraft);
          const finalTriggers =
            pendingNorm && !triggerProcesses.includes(pendingNorm)
              ? [...triggerProcesses, pendingNorm]
              : triggerProcesses;
          onSave({
            id: targetId || undefined,
            name: trimmed,
            includeFormat,
            includeHardware: includeHardware && hasDraftHw,
            includeVolume: includeVolume && Boolean(device),
            autoApplyOnConnect: autoApply,
            refreshSnapshot: editingProfile ? refreshSnapshot : true,
            triggerProcesses: finalTriggers,
          });
          onClose();
        }}
      >
        <ScrollArea viewportClassName="dialog-body">
          {!editingProfile && existingProfiles.length > 0 && (
            <div className="control-group">
              <label className="control-label" htmlFor="af-profile-target">
                {t(lang, 'overwriteExisting')}
              </label>
              <select
                id="af-profile-target"
                name="profile-target"
                className="af-select"
                style={{ width: '100%' }}
                value={targetId}
                onChange={(e) => {
                  const id = e.target.value;
                  setTargetId(id);
                  const found = existingProfiles.find((p) => p.id === id);
                  if (found) {
                    setName(found.name);
                    setAutoApply(found.autoApplyOnConnect);
                    setIncludeVolume(found.volume !== null && found.volume !== undefined);
                    setTriggerProcesses([...(found.triggerProcesses ?? [])]);
                  }
                }}
              >
                <option value="">{t(lang, 'createNewOption')}</option>
                {existingProfiles.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                  </option>
                ))}
              </select>
            </div>
          )}

          <div className="control-group">
            <label className="control-label" htmlFor="af-profile-name">
              {t(lang, 'profileName')}
            </label>
            <input
              id="af-profile-name"
              name="profile-name"
              className="text-input"
              type="text"
              autoFocus
              required
              placeholder={t(lang, 'profileNamePlaceholder')}
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          </div>

          {editingProfile && (
            <label className="check-row">
              <input
                type="checkbox"
                className="af-checkbox"
                checked={refreshSnapshot}
                onChange={(e) => setRefreshSnapshot(e.target.checked)}
              />
              <span>{t(lang, 'refreshSnapshot')}</span>
            </label>
          )}

          {(!editingProfile || refreshSnapshot) && (
            <>
              <label className="check-row">
                <input
                  type="checkbox"
                  className="af-checkbox"
                  checked={includeFormat}
                  onChange={(e) => setIncludeFormat(e.target.checked)}
                />
                <span>{t(lang, 'includeFormat')}</span>
              </label>

              {hasDraftHw && (
                <label className="check-row">
                  <input
                    type="checkbox"
                    className="af-checkbox"
                    checked={includeHardware}
                    onChange={(e) => setIncludeHardware(e.target.checked)}
                  />
                  <span>
                    {device?.capabilities?.isSoftwareEq
                      ? t(lang, 'includeSoftEq')
                      : t(lang, 'includeHardware')}
                  </span>
                </label>
              )}

              {device && (
                <label className="check-row">
                  <input
                    type="checkbox"
                    className="af-checkbox"
                    checked={includeVolume}
                    onChange={(e) => setIncludeVolume(e.target.checked)}
                  />
                  <span>
                    {t(lang, 'includeVolume')}
                    {currentVolPct !== null ? ` (${currentVolPct}%)` : ''}
                  </span>
                </label>
              )}

              {previewChips.length > 0 && (
                <div className="profile-preview-box">
                  <div className="control-label">{t(lang, 'profilePreviewLabel')}</div>
                  <div className="profile-preview-chips">
                    {previewChips.map((c) => (
                      <span key={c} className="badge badge-hw mono">
                        {c}
                      </span>
                    ))}
                  </div>
                </div>
              )}
            </>
          )}

          <label className="check-row">
            <input
              type="checkbox"
              className="af-checkbox"
              checked={autoApply}
              onChange={(e) => setAutoApply(e.target.checked)}
            />
            <span>{t(lang, 'bindAutoApply')}</span>
          </label>

          <div className="control-group profile-process-box">
            <label className="control-label" htmlFor="af-profile-proc-input">
              <span className="profile-process-label">
                <AppWindow size={13} aria-hidden="true" />
                <span>{t(lang, 'triggerProcessesLabel')}</span>
              </span>
            </label>

            {triggerProcesses.length > 0 && (
              <div className="profile-process-chips">
                {triggerProcesses.map((proc) => (
                  <span key={proc} className="badge badge-hw mono profile-process-chip">
                    <span>{proc}</span>
                    <button
                      type="button"
                      className="profile-process-chip-del"
                      onClick={() => removeTriggerProcess(proc)}
                      aria-label={`${t(lang, 'delete')} ${proc}`}
                    >
                      <X size={11} aria-hidden="true" />
                    </button>
                  </span>
                ))}
              </div>
            )}

            <div className="profile-process-input-row">
              <input
                id="af-profile-proc-input"
                type="text"
                className="text-input mono"
                placeholder={t(lang, 'triggerProcessPlaceholder')}
                value={processDraft}
                onChange={(e) => setProcessDraft(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') {
                    e.preventDefault();
                    addTriggerProcess(processDraft);
                  }
                }}
              />
              <button
                type="button"
                className="btn btn-sm"
                disabled={!normalizeProcessInput(processDraft)}
                onClick={() => addTriggerProcess(processDraft)}
                title={t(lang, 'triggerProcessAdd')}
                aria-label={t(lang, 'triggerProcessAdd')}
              >
                <Plus size={14} aria-hidden="true" />
              </button>
            </div>

            <div className="profile-process-picker-row">
              <select
                className="af-select mono"
                aria-label={t(lang, 'triggerProcessPickRunning')}
                value=""
                onChange={(e) => {
                  if (e.target.value) addTriggerProcess(e.target.value);
                }}
              >
                <option value="">{t(lang, 'triggerProcessPickRunning')}</option>
                {availableRunningApps.map((exe) => (
                  <option key={exe} value={exe}>
                    {exe}
                  </option>
                ))}
              </select>
              <button
                type="button"
                className="btn btn-sm btn-icon"
                disabled={loadingProcs}
                onClick={refreshRunningApps}
                title={t(lang, 'refresh')}
                aria-label={t(lang, 'refresh')}
              >
                <RefreshCw size={13} className={loadingProcs ? 'spin' : undefined} aria-hidden="true" />
              </button>
            </div>
          </div>
        </ScrollArea>

        <div className="dialog-footer">
          <button type="button" className="btn" onClick={onClose}>
            {t(lang, 'cancel')}
          </button>
          <button type="submit" className="btn btn-primary" disabled={!name.trim()}>
            {t(lang, 'save')}
          </button>
        </div>
      </form>
    </Modal>
  );
}
