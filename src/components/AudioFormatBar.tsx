import { Shield, Volume2, VolumeX } from 'lucide-react';
import { t, type Lang } from '../i18n';
import { formatAudioFormat } from '../lib/hardware';
import type { AudioFormat, UnifiedDevice } from '../types';
import { RangeSlider } from './RangeSlider';

interface AudioFormatBarProps {
  lang: Lang;
  device: UnifiedDevice;
  localVolume: number;
  safeVolumeMaxPercent: number | null;
  onChangeFormat: (fmt: AudioFormat) => void;
  onChangeVolume: (vol: number) => void;
  onCommitVolume: (vol: number) => void;
  onToggleMute: () => void;
}

function formatKey(f: AudioFormat): string {
  return `${f.channels}:${f.bitDepth}:${f.sampleRate}`;
}

export function AudioFormatBar({
  lang,
  device,
  localVolume,
  safeVolumeMaxPercent,
  onChangeFormat,
  onChangeVolume,
  onCommitVolume,
  onToggleMute,
}: AudioFormatBarProps) {
  const currentKey = device.currentFormat ? formatKey(device.currentFormat) : '';
  const volPercent = Math.round(localVolume * 100);
  const muteLabel = device.muted ? t(lang, 'unmute') : t(lang, 'mute');
  const clampPercent = (v: number) =>
    safeVolumeMaxPercent !== null ? Math.min(v, safeVolumeMaxPercent) : v;

  return (
    <section className="card">
      <div className="audio-bar-grid">
        <div className="control-group">
          <label className="control-label" htmlFor="af-format-select">
            {t(lang, 'formatLabel')}
          </label>
          <select
            id="af-format-select"
            name="audio-format"
            className="af-select mono"
            value={currentKey}
            disabled={device.supportedFormats.length === 0}
            onChange={(e) => {
              const target = device.supportedFormats.find((f) => formatKey(f) === e.target.value);
              if (target) onChangeFormat(target);
            }}
          >
            {device.currentFormat &&
              !device.supportedFormats.some((f) => formatKey(f) === currentKey) && (
                <option value={currentKey}>{formatAudioFormat(device.currentFormat)}</option>
              )}
            {device.supportedFormats.map((f) => (
              <option key={formatKey(f)} value={formatKey(f)}>
                {formatAudioFormat(f)}
              </option>
            ))}
          </select>
        </div>

        <div className="control-group">
          <label className="control-label" htmlFor="af-master-volume">
            <span>{t(lang, 'volumeLabel')}</span>
            {safeVolumeMaxPercent !== null && (
              <span className={`badge ${volPercent >= safeVolumeMaxPercent ? 'badge-warn' : 'badge-hw'} mono`}>
                <Shield size={11} aria-hidden="true" />
                <span>
                  {t(lang, 'safeVolumeChip')} {safeVolumeMaxPercent}%
                </span>
              </span>
            )}
          </label>
          <div className="volume-row">
            <button
              type="button"
              className="btn btn-ghost btn-icon"
              title={muteLabel}
              aria-label={muteLabel}
              aria-pressed={device.muted}
              onClick={onToggleMute}
            >
              {device.muted || volPercent === 0 ? <VolumeX size={17} /> : <Volume2 size={17} />}
            </button>
            <RangeSlider
              id="af-master-volume"
              min={0}
              max={100}
              step={1}
              value={volPercent}
              valueText={`${volPercent}%`}
              onChange={(v) => onChangeVolume(clampPercent(v) / 100)}
              onCommit={(v) => onCommitVolume(clampPercent(v) / 100)}
            />
            <span className="volume-value mono">{volPercent}%</span>
          </div>
        </div>
      </div>
    </section>
  );
}
