import { useEffect, useState } from 'react';
import { BookmarkPlus, Pencil } from 'lucide-react';
import { t, type Lang } from '../i18n';
import { formatAudioFormat, formatGainMode } from '../lib/hardware';
import type { HardwareState, SceneProfile, UnifiedDevice } from '../types';
import { Modal } from './Modal';
import { ScrollArea } from './ScrollArea';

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

  const hasDraftHw = draftHw !== null;

  useEffect(() => {
    if (!open) return;
    if (editingProfile) {
      setName(editingProfile.name);
      setTargetId(editingProfile.id);
      setIncludeFormat(Boolean(editingProfile.audioFormat));
      setIncludeHardware(Boolean(editingProfile.hardware));
      setIncludeVolume(editingProfile.volume !== null && editingProfile.volume !== undefined);
      setAutoApply(editingProfile.autoApplyOnConnect);
      setRefreshSnapshot(false);
    } else {
      setName('');
      setTargetId('');
      setIncludeFormat(true);
      setIncludeHardware(hasDraftHw);
      setIncludeVolume(false);
      setAutoApply(false);
      setRefreshSnapshot(true);
    }
  }, [open, editingProfile, hasDraftHw]);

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
          onSave({
            id: targetId || undefined,
            name: trimmed,
            includeFormat,
            includeHardware: includeHardware && hasDraftHw,
            includeVolume: includeVolume && Boolean(device),
            autoApplyOnConnect: autoApply,
            refreshSnapshot: editingProfile ? refreshSnapshot : true,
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
