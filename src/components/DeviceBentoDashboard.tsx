import { memo, useId, useMemo } from 'react';
import {
  Activity,
  ArrowUpRight,
  Check,
  Cpu,
  ExternalLink,
  ImagePlus,
  Power,
  RotateCcw,
  Sliders,
  SlidersHorizontal,
  Volume2,
  VolumeX,
  Zap,
} from 'lucide-react';
import { isChineseLang, t } from '../i18n';
import type { DacFilter, DriverCapabilities } from '../types';
import { DeviceArtwork } from './DeviceArtwork';
import {
  DashboardSoftEqSection,
  formatExtraSliderValue,
  formatHexId,
  formatKey,
  formatLabel,
  PeqMiniPreviewChart,
  useDeviceDashboardDerived,
  type DeviceDashboardProps,
} from './deviceDashboardShared';
import { RangeSlider } from './RangeSlider';
import { SegmentedControl } from './SegmentedControl';

/**
 * Physically accurate time-domain impulse response curves h(t) for the 5 CS43198 / WalkPlay
 * DAC digital filters (FAST-LL, FAST-PC, SLOW-LL, SLOW-PC, NON-OS).
 * Rendered with Catmull-Rom cubic Bezier interpolation over a fixed sample count so every
 * peak/trough is oscilloscope-smooth and CSS `transition: d` morphs seamlessly across modes.
 */
const DAC_SVG_W = 420;
const DAC_SVG_H = 132;
const DAC_PAD_LEFT = 30;
const DAC_PAD_RIGHT = 12;
const DAC_PAD_TOP = 10;
const DAC_PAD_BOTTOM = 20;
const DAC_Y_MIN = -0.8;
const DAC_Y_MAX = 1.2;
const DAC_X_MAX = 600;
const DAC_Y_TICKS = [1.2, 0.8, 0.4, 0, -0.4, -0.8] as const;
const DAC_X_TICKS = [0, 100, 200, 300, 400, 500, 600] as const;

function dacValToY(v: number): number {
  const norm = (v - DAC_Y_MIN) / (DAC_Y_MAX - DAC_Y_MIN);
  return DAC_PAD_TOP + (1 - norm) * (DAC_SVG_H - DAC_PAD_TOP - DAC_PAD_BOTTOM);
}

function dacSampleToX(sample: number): number {
  const norm = sample / DAC_X_MAX;
  return DAC_PAD_LEFT + norm * (DAC_SVG_W - DAC_PAD_LEFT - DAC_PAD_RIGHT);
}

const DAC_ZERO_Y = dacValToY(0);

function sinc(x: number): number {
  if (Math.abs(x) < 1e-5) return 1;
  const px = Math.PI * x;
  return Math.sin(px) / px;
}

function sampleFilterImpulse(filter: DacFilter, sample: number): number {
  switch (filter) {
    case 'FastLL': {
      // Steep minimum-phase: zero pre-ringing, peak ~+0.98 near 62, trough ~-0.50 near 82, smooth post-ringing tail
      const t0 = 42;
      if (sample <= t0) return 0;
      const s = sample - t0;
      const period = 34;
      const onset = 1 - Math.exp(-Math.pow(s / 11, 2));
      return 1.38 * onset * Math.sin((2 * Math.PI * s) / period) * Math.exp(-s / 64);
    }
    case 'FastPC': {
      // Steep linear-phase (phase-compensated): symmetric pre- & post-ringing around sample 220
      const d = sample - 220;
      return 0.98 * sinc(d / 16) * Math.exp(-Math.pow(d / 110, 2));
    }
    case 'SlowLL': {
      // Slow minimum-phase: zero pre-ringing, smooth peak + single quick dip then settles
      const t0 = 42;
      if (sample <= t0) return 0;
      const s = sample - t0;
      const period = 36;
      const onset = 1 - Math.exp(-Math.pow(s / 11, 2));
      return 1.72 * onset * Math.sin((2 * Math.PI * s) / period) * Math.exp(-s / 24);
    }
    case 'SlowPC': {
      // Slow linear-phase: crisp symmetric pulse with minimal single pre/post dip
      const d = sample - 220;
      return 0.98 * sinc(d / 16) * Math.exp(-Math.pow(d / 36, 2));
    }
    case 'NonOS': {
      // Non-oversampling: broad smooth analog-like bell pulse with virtually zero ringing
      const d = sample - 230;
      return 0.92 * Math.exp(-Math.pow(d / 34, 2)) - 0.05 * Math.exp(-Math.pow((d - 64) / 24, 2));
    }
  }
}

/** Converts uniformly sampled (x, y) coordinates into a smooth Catmull-Rom cubic Bezier SVG path. */
function buildSmoothImpulsePath(filter: DacFilter): { line: string; area: string } {
  const N = 160;
  const pts: [number, number][] = [];
  for (let i = 0; i < N; i++) {
    const s = (i / (N - 1)) * DAC_X_MAX;
    pts.push([dacSampleToX(s), dacValToY(sampleFilterImpulse(filter, s))]);
  }

  const segs: string[] = [`M ${pts[0][0].toFixed(1)} ${pts[0][1].toFixed(1)}`];
  for (let i = 0; i < pts.length - 1; i++) {
    const p0 = pts[Math.max(0, i - 1)];
    const p1 = pts[i];
    const p2 = pts[i + 1];
    const p3 = pts[Math.min(pts.length - 1, i + 2)];
    const c1x = p1[0] + (p2[0] - p0[0]) / 6;
    const c1y = p1[1] + (p2[1] - p0[1]) / 6;
    const c2x = p2[0] - (p3[0] - p1[0]) / 6;
    const c2y = p2[1] - (p3[1] - p1[1]) / 6;
    segs.push(
      `C ${c1x.toFixed(1)} ${c1y.toFixed(1)} ${c2x.toFixed(1)} ${c2y.toFixed(1)} ${p2[0].toFixed(1)} ${p2[1].toFixed(1)}`,
    );
  }

  const line = segs.join(' ');
  const xEnd = dacSampleToX(DAC_X_MAX).toFixed(1);
  const xStart = dacSampleToX(0).toFixed(1);
  const yZero = DAC_ZERO_Y.toFixed(1);
  const area = `${line} L ${xEnd} ${yZero} L ${xStart} ${yZero} Z`;
  return { line, area };
}

const FILTER_IMPULSE_PATHS: Record<DacFilter, { line: string; area: string }> = {
  FastLL: buildSmoothImpulsePath('FastLL'),
  FastPC: buildSmoothImpulsePath('FastPC'),
  SlowLL: buildSmoothImpulsePath('SlowLL'),
  SlowPC: buildSmoothImpulsePath('SlowPC'),
  NonOS: buildSmoothImpulsePath('NonOS'),
};

/** 240-degree circular arc volume gauge */
const VolumeArcGauge = memo(function VolumeArcGauge({
  percent,
  muted,
}: {
  percent: number;
  muted: boolean;
}) {
  const r = 24;
  const cx = 30;
  const cy = 30;
  // 240° sweep (from 150° to 390°)
  const circumference = 2 * Math.PI * r;
  const arcLen = circumference * (240 / 360);
  const clamped = Math.max(0, Math.min(100, percent));
  const filled = muted ? 0 : (arcLen * clamped) / 100;

  return (
    <div className={`volume-arc-gauge${muted ? ' is-muted' : ''}`} aria-hidden="true">
      <svg viewBox="0 0 60 60" className="volume-arc-svg">
        <circle
          cx={cx}
          cy={cy}
          r={r}
          fill="none"
          className="volume-arc-track"
          strokeWidth="4.5"
          strokeLinecap="round"
          strokeDasharray={`${arcLen} ${circumference}`}
          transform={`rotate(150 ${cx} ${cy})`}
        />
        <circle
          cx={cx}
          cy={cy}
          r={r}
          fill="none"
          className="volume-arc-fill"
          strokeWidth="4.5"
          strokeLinecap="round"
          strokeDasharray={`${filled} ${circumference}`}
          transform={`rotate(150 ${cx} ${cy})`}
        />
      </svg>
      <span className="volume-arc-text mono">{muted ? '—' : `${clamped}%`}</span>
    </div>
  );
});

export const DeviceBentoDashboard = memo(function DeviceBentoDashboard({
  lang,
  device,
  hw,
  deviceImage,
  localVol,
  safeVolumeMaxPercent,
  busy,
  peqDirty,
  hwSyncing,
  visibility,
  presetsSlot,
  needsLunaGuide,
  softEqProgress,
  onUploadDeviceImage,
  onResetDeviceImage,
  onSetDefaultDevice,
  onChangeFormat,
  onChangeVolume,
  onCommitVolume,
  onToggleMute,
  onSetBalance,
  onSetGainMode,
  onSetWorkMode,
  onSetFilter,
  onSetLedEnabled,
  onSetDreEnabled,
  onSetDepopEnabled,
  onSetMicGain,
  onSetExtraControl,
  onCommitExtraControl,
  onTogglePeqEnabled,
  onOpenPeqConsole,
  onOpenExternalUrl,
  onInstallSoftEq,
  onCancelSoftEqInstall,
  onInstallSoftEqFromFile,
  onOpenSoftEqDownloadPage,
  onOpenSoftEqSelector,
  onRecheckSoftEq,
}: DeviceDashboardProps) {
  const filterGradId = `${useId().replace(/:/g, '')}-dac-filter-fill`;
  const {
    caps,
    showFormat,
    showPeq,
    currentFormatKey,
    formatOptions,
    hasBalance,
    hasGain,
    hasWorkMode,
    hasLed,
    hasDre,
    hasDepop,
    hasFilter: hasFilterCard,
    hasMic,
    hasPeq: hasPeqCard,
    visibleExtras,
    hwVolumeSpec,
    balanceVal,
    balanceLimit,
    balanceText,
    micVal,
    visibleFilters,
    activeFilter,
    activeFilterMeta,
    gainOptions,
    workModeOptions,
    activeBandCount,
    activeSlotLabel,
  } = useDeviceDashboardDerived(lang, device, hw, visibility);
  const volPercent = Math.round(localVol * 100);

  const vidHex = formatHexId(device.vid);
  const pidHex = formatHexId(device.pid);
  const metaParts: string[] = [];
  if (vidHex) metaParts.push(`VID:${vidHex}`);
  if (pidHex) metaParts.push(`PID:${pidHex}`);
  if (hw?.firmwareVersion) metaParts.push(`FW ${hw.firmwareVersion}`);
  if (device.manufacturer) metaParts.push(device.manufacturer);

  const nonVolExtras = useMemo(
    () => (hwVolumeSpec ? visibleExtras.filter((s) => s !== hwVolumeSpec) : visibleExtras),
    [visibleExtras, hwVolumeSpec],
  );

  const inlineExtras = nonVolExtras.length <= 2 ? nonVolExtras : [];
  const overflowExtras = nonVolExtras.length > 2 ? nonVolExtras : [];

  const hasPowerCard =
    hasGain || hasWorkMode || hasLed || hasDre || hasDepop || inlineExtras.length > 0;

  // Build ordered primary Bento card keys so we know if the trailing card sits alone on a row
  const primaryCardKeys: ('volume' | 'power' | 'filter' | 'peq')[] = ['volume'];
  if (hasPowerCard) primaryCardKeys.push('power');
  if (hasFilterCard) primaryCardKeys.push('filter');
  if (hasPeqCard || hasMic) primaryCardKeys.push('peq');

  const spanLastCard = primaryCardKeys.length % 2 === 1;
  const lastPrimaryKey = primaryCardKeys[primaryCardKeys.length - 1];
  const filterImpulse = FILTER_IMPULSE_PATHS[activeFilter] ?? FILTER_IMPULSE_PATHS.FastLL;

  const renderExtraControl = (spec: NonNullable<DriverCapabilities['extraControls']>[number]) => {
    const val = hw?.extraValues?.[spec.key] ?? 0;
    const label = isChineseLang(lang) ? spec.labelZh : spec.labelEn;
    if (spec.kind === 'toggle') {
      return (
        <div key={spec.key} className="bento-inline-row">
          <span className="bento-row-label">{label}</span>
          <SegmentedControl
            ariaLabel={label}
            value={val !== 0 ? 'on' : 'off'}
            options={[
              { value: 'off', label: t(lang, 'ledOff') },
              { value: 'on', label: t(lang, 'ledOn') },
            ]}
            onChange={(v) => onSetExtraControl(spec.key, v === 'on' ? 1 : 0)}
          />
        </div>
      );
    }
    if (spec.kind === 'select') {
      return (
        <div key={spec.key} className="control-group">
          <span className="control-label">{label}</span>
          <SegmentedControl
            ariaLabel={label}
            value={String(val)}
            mono={spec.options.length >= 4}
            options={spec.options.map((o) => ({ value: String(o.value), label: o.label }))}
            onChange={(v) => onSetExtraControl(spec.key, Number(v))}
          />
        </div>
      );
    }
    const display = formatExtraSliderValue(spec, val);
    return (
      <div key={spec.key} className="control-group">
        <label className="control-label" htmlFor={`af-bento-extra-${spec.key}`}>
          <span>{label}</span>
          <span className="mono" style={{ color: 'var(--text-primary)' }}>
            {display}
          </span>
        </label>
        <div className="control-row-36">
          <RangeSlider
            id={`af-bento-extra-${spec.key}`}
            min={spec.min}
            max={spec.max}
            step={spec.step}
            value={val}
            valueText={display}
            onChange={(v) => onSetExtraControl(spec.key, v)}
            onCommit={
              onCommitExtraControl ? (v) => onCommitExtraControl(spec.key, v) : undefined
            }
          />
        </div>
      </div>
    );
  };

  return (
    <div className="bento-dashboard">
      {/* Top Hero Device Card */}
      <section className="card hero-card">
        <div className="hero-media">
          {deviceImage?.dataUrl ? (
            <img
              src={deviceImage.dataUrl}
              alt={device.name}
              className="hero-media-img"
              draggable={false}
            />
          ) : (
            <DeviceArtwork device={device} />
          )}
          <div className="hero-media-actions">
            <button
              type="button"
              className="hero-media-btn"
              onClick={onUploadDeviceImage}
              title={t(lang, 'devicePhotoUpload')}
            >
              <ImagePlus size={13} aria-hidden="true" />
              <span>{t(lang, 'devicePhotoUpload')}</span>
            </button>
            {deviceImage?.source === 'custom' && (
              <button
                type="button"
                className="hero-media-btn is-icon-only"
                onClick={onResetDeviceImage}
                title={t(lang, 'devicePhotoReset')}
                aria-label={t(lang, 'devicePhotoReset')}
              >
                <RotateCcw size={13} aria-hidden="true" />
              </button>
            )}
          </div>
        </div>

        <div className="hero-info">
          <div className="hero-title-block">
            <h1 className="workspace-title hero-device-name">{device.name}</h1>
            <div className="hero-badges-row">
              {caps ? (
                <span className={`badge ${caps.isSoftwareEq ? 'badge-soft-eq' : 'badge-hw'}`}>
                  {caps.isSoftwareEq ? (
                    <Sliders size={12} aria-hidden="true" />
                  ) : (
                    <Cpu size={12} aria-hidden="true" />
                  )}
                  <span>
                    {caps.isSoftwareEq
                      ? `${t(lang, 'softEqBadge')} · Equalizer APO`
                      : (caps.schemeLabel ?? caps.driverName)}
                  </span>
                </span>
              ) : (
                <span className="badge badge-sys">{t(lang, 'systemAudio')}</span>
              )}

              {device.isDefault ? (
                <span className="badge badge-ok">
                  <Check size={12} aria-hidden="true" />
                  <span>{t(lang, 'defaultDevice')}</span>
                </span>
              ) : (
                <button
                  type="button"
                  className="btn btn-sm hero-set-default-btn"
                  onClick={onSetDefaultDevice}
                >
                  <Zap size={13} aria-hidden="true" />
                  <span>{t(lang, 'setAsDefault')}</span>
                </button>
              )}

              {hwSyncing && (
                <span className="badge badge-transient badge-warn">
                  <span className="dirty-dot" />
                  <span>{t(lang, 'hwSaving')}</span>
                </span>
              )}
            </div>

            {metaParts.length > 0 && (
              <div className="hero-meta-line mono">
                {metaParts.map((part, i) => (
                  <span key={`${part}-${i}`} className="hero-meta-item">
                    {i > 0 && <span className="subtitle-sep">·</span>}
                    <span>{part}</span>
                  </span>
                ))}
              </div>
            )}
          </div>

          {presetsSlot && <div className="hero-presets-row">{presetsSlot}</div>}

          {showFormat && (
            <div className="hero-format-group">
              <label className="control-label" htmlFor="af-hero-format-select">
                {t(lang, 'formatLabel')}
              </label>
              <select
                id="af-hero-format-select"
                className="af-select hero-format-select mono"
                value={currentFormatKey}
                disabled={formatOptions.length === 0}
                onChange={(e) => {
                  const chosen = formatOptions.find((f) => formatKey(f) === e.target.value);
                  if (chosen) onChangeFormat(chosen);
                }}
              >
                {formatOptions.map((f) => (
                  <option key={formatKey(f)} value={formatKey(f)}>
                    {formatLabel(f)}
                  </option>
                ))}
              </select>
            </div>
          )}
        </div>
      </section>

      {/* Tanchjim LUNA AT libusb0 Driver Guide */}
      {needsLunaGuide && (
        <section className="card soft-eq-card" role="region" aria-label={t(lang, 'lunaGuideTitle')}>
          <div className="soft-eq-card-head">
            <div className="soft-eq-icon" aria-hidden="true">
              <Cpu size={18} />
            </div>
            <div className="soft-eq-copy">
              <h2 className="soft-eq-title">{t(lang, 'lunaGuideTitle')}</h2>
              <p className="soft-eq-desc">{t(lang, 'lunaGuideDesc')}</p>
            </div>
          </div>
          <div className="soft-eq-actions">
            <button
              type="button"
              className="btn btn-sm btn-primary"
              onClick={() => onOpenExternalUrl('https://tanchjim.com/app-download/')}
            >
              <ExternalLink size={14} aria-hidden="true" />
              <span>{t(lang, 'lunaGuideDownloadBtn')}</span>
            </button>
            <button
              type="button"
              className="btn btn-sm"
              disabled={busy}
              onClick={onRecheckSoftEq}
            >
              <RotateCcw size={14} aria-hidden="true" />
              <span>{t(lang, 'softEqRecheckBtn')}</span>
            </button>
          </div>
        </section>
      )}

      {/* Adaptive 2x2 Bento Grid */}
      <div className="bento-grid">
        {/* Card 1: Volume & Channel Balance */}
        <section
          className={`card bento-card${spanLastCard && lastPrimaryKey === 'volume' ? ' bento-span-2' : ''}`}
        >
          <div className="bento-card-header">
            <h2 className="card-title">
              <Volume2 size={17} aria-hidden="true" />
              <span>{hasBalance ? t(lang, 'bentoVolumeBalance') : t(lang, 'volumeLabel')}</span>
            </h2>
            {safeVolumeMaxPercent !== null && (
              <span className="badge badge-warn mono">
                {t(lang, 'safeVolumeChip')} {safeVolumeMaxPercent}%
              </span>
            )}
          </div>

          <div className="bento-card-body">
            <div className="bento-volume-hero">
              <button
                type="button"
                className={`btn btn-icon btn-ghost bento-mute-btn${device.muted ? ' is-muted-btn' : ''}`}
                onClick={onToggleMute}
                aria-label={device.muted ? t(lang, 'unmute') : t(lang, 'mute')}
                title={device.muted ? t(lang, 'unmute') : t(lang, 'mute')}
              >
                {device.muted ? <VolumeX size={18} /> : <Volume2 size={18} />}
              </button>
              <div className="volume-slider-track-wrap">
                <RangeSlider
                  id="af-bento-volume-slider"
                  min={0}
                  max={1}
                  step={0.01}
                  value={localVol}
                  disabled={device.muted}
                  valueText={`${volPercent}%`}
                  onChange={(v) =>
                    onChangeVolume(
                      safeVolumeMaxPercent !== null
                        ? Math.min(v, safeVolumeMaxPercent / 100)
                        : v,
                    )
                  }
                  onCommit={(v) =>
                    onCommitVolume(
                      safeVolumeMaxPercent !== null
                        ? Math.min(v, safeVolumeMaxPercent / 100)
                        : v,
                    )
                  }
                />
                {safeVolumeMaxPercent !== null && (
                  <span
                    className="volume-safe-cap-marker"
                    style={{ left: `${safeVolumeMaxPercent}%` }}
                    aria-hidden="true"
                  />
                )}
              </div>
              <VolumeArcGauge percent={volPercent} muted={device.muted} />
            </div>

            {hwVolumeSpec && hw && (() => {
              const hwVolVal = hw.extraValues?.[hwVolumeSpec.key] ?? hwVolumeSpec.min;
              const hwVolLabel = isChineseLang(lang) ? hwVolumeSpec.labelZh : hwVolumeSpec.labelEn;
              const hwVolDisplay = formatExtraSliderValue(hwVolumeSpec, hwVolVal);
              return (
                <div className="control-group bento-balance-group">
                  <label className="control-label" htmlFor="af-bento-hw-volume-slider">
                    <span>{hwVolLabel}</span>
                    <span className="mono" style={{ color: 'var(--text-primary)' }}>
                      {hwVolDisplay}
                    </span>
                  </label>
                  <div className="bento-balance-slider-wrap">
                    <RangeSlider
                      id="af-bento-hw-volume-slider"
                      min={hwVolumeSpec.min}
                      max={hwVolumeSpec.max}
                      step={hwVolumeSpec.step}
                      value={hwVolVal}
                      valueText={hwVolDisplay}
                      onChange={(v) => onSetExtraControl(hwVolumeSpec.key, v)}
                      onCommit={
                        onCommitExtraControl
                          ? (v) => onCommitExtraControl(hwVolumeSpec.key, v)
                          : undefined
                      }
                    />
                  </div>
                </div>
              );
            })()}

            {hasBalance && (
              <div className="control-group bento-balance-group">
                <label className="control-label" htmlFor="af-bento-balance-slider">
                  <span>{t(lang, 'balance')}</span>
                  <button
                    type="button"
                    className="btn btn-ghost mono bento-value-reset"
                    onClick={() => onSetBalance(0)}
                    title={t(lang, 'balanceCenter')}
                  >
                    {balanceText}
                  </button>
                </label>
                <div className="bento-balance-slider-wrap">
                  <span className="bento-axis-tag mono">L</span>
                  <RangeSlider
                    id="af-bento-balance-slider"
                    min={-balanceLimit}
                    max={balanceLimit}
                    step={1}
                    value={balanceVal}
                    valueText={balanceText}
                    onChange={onSetBalance}
                  />
                  <span className="bento-axis-tag mono">R</span>
                </div>
              </div>
            )}
          </div>
        </section>

        {/* Card 2: Power & Amp Controls */}
        {hasPowerCard && hw && (
          <section
            className={`card bento-card${spanLastCard && lastPrimaryKey === 'power' ? ' bento-span-2' : ''}`}
          >
            <div className="bento-card-header">
              <h2 className="card-title">
                <Power size={17} aria-hidden="true" />
                <span>{t(lang, 'bentoPowerAmp')}</span>
              </h2>
            </div>

            <div className="bento-card-body bento-power-list">
              {hasGain && hw.gainMode !== null && (
                <div className="bento-inline-row">
                  <span className="bento-row-label">{t(lang, 'gainMode')}</span>
                  <SegmentedControl
                    ariaLabel={t(lang, 'gainMode')}
                    value={hw.gainMode}
                    options={gainOptions}
                    onChange={onSetGainMode}
                  />
                </div>
              )}

              {hasWorkMode && hw.dacWorkMode !== null && (
                <div className="bento-inline-row">
                  <span className="bento-row-label">{t(lang, 'dacWorkMode')}</span>
                  <SegmentedControl
                    ariaLabel={t(lang, 'dacWorkMode')}
                    value={hw.dacWorkMode}
                    options={workModeOptions}
                    onChange={onSetWorkMode}
                  />
                </div>
              )}

              {hasLed && hw.ledEnabled !== null && (
                <div className="bento-inline-row is-led-row" title={t(lang, 'ledEnableTooltip')}>
                  <span className="bento-row-label">{t(lang, 'ledIndicator')}</span>
                  <SegmentedControl
                    ariaLabel={t(lang, 'ledIndicator')}
                    value={hw.ledEnabled ? 'on' : 'off'}
                    options={[
                      { value: 'off', label: t(lang, 'ledOff') },
                      { value: 'on', label: t(lang, 'ledOn') },
                    ]}
                    onChange={(v) => onSetLedEnabled(v === 'on')}
                  />
                </div>
              )}

              {hasDre && hw.dreEnabled !== null && hw.dreEnabled !== undefined && (
                <div className="bento-inline-row" title={t(lang, 'dreTooltip')}>
                  <span className="bento-row-label">{t(lang, 'dreSwitch')}</span>
                  <SegmentedControl
                    ariaLabel={t(lang, 'dreSwitch')}
                    value={hw.dreEnabled ? 'on' : 'off'}
                    options={[
                      { value: 'off', label: t(lang, 'ledOff') },
                      { value: 'on', label: t(lang, 'ledOn') },
                    ]}
                    onChange={(v) => onSetDreEnabled(v === 'on')}
                  />
                </div>
              )}

              {hasDepop && hw.depopEnabled !== null && hw.depopEnabled !== undefined && (
                <div className="bento-inline-row" title={t(lang, 'depopTooltip')}>
                  <span className="bento-row-label">{t(lang, 'depopSwitch')}</span>
                  <SegmentedControl
                    ariaLabel={t(lang, 'depopSwitch')}
                    value={hw.depopEnabled ? 'on' : 'off'}
                    options={[
                      { value: 'off', label: t(lang, 'ledOff') },
                      { value: 'on', label: t(lang, 'ledOn') },
                    ]}
                    onChange={(v) => onSetDepopEnabled(v === 'on')}
                  />
                </div>
              )}

              {inlineExtras.map(renderExtraControl)}
            </div>
          </section>
        )}

        {/* Card 3: DAC Digital Filter with Animated Roll-Off Curve */}
        {hasFilterCard && hw && (
          <section
            className={`card bento-card${spanLastCard && lastPrimaryKey === 'filter' ? ' bento-span-2' : ''}`}
          >
            <div className="bento-card-header">
              <h2 className="card-title">
                <Activity size={17} aria-hidden="true" />
                <span>{t(lang, 'dacFilter')}</span>
              </h2>
              {activeFilterMeta && (
                <span className="bento-filter-desc">{t(lang, activeFilterMeta.descKey)}</span>
              )}
            </div>

            <div className="bento-card-body bento-filter-body">
              <div className="bento-chart-frame bento-filter-chart-frame">
                <svg
                  viewBox={`0 0 ${DAC_SVG_W} ${DAC_SVG_H}`}
                  className="bento-chart-svg dac-filter-svg"
                  aria-hidden="true"
                >
                  <defs>
                    <linearGradient
                      id={filterGradId}
                      gradientUnits="userSpaceOnUse"
                      x1="0"
                      y1={DAC_PAD_TOP}
                      x2="0"
                      y2={DAC_SVG_H - DAC_PAD_BOTTOM}
                    >
                      <stop offset="0%" stopColor="var(--accent)" stopOpacity="0.28" />
                      <stop offset="60%" stopColor="var(--accent)" stopOpacity="0.06" />
                      <stop offset="100%" stopColor="var(--accent)" stopOpacity="0.16" />
                    </linearGradient>
                  </defs>
                  {DAC_Y_TICKS.map((val) => {
                    const y = dacValToY(val);
                    return (
                      <g key={`fh-${val}`}>
                        <line
                          x1={DAC_PAD_LEFT}
                          x2={DAC_SVG_W - DAC_PAD_RIGHT}
                          y1={y}
                          y2={y}
                          className={val === 0 ? 'bento-grid-zero' : 'bento-grid-line'}
                        />
                        <text
                          x={DAC_PAD_LEFT - 5}
                          y={y + 3}
                          textAnchor="end"
                          className="bento-axis-svg-label mono"
                        >
                          {val === 0 ? '0' : val.toFixed(1)}
                        </text>
                      </g>
                    );
                  })}
                  {DAC_X_TICKS.map((tick) => {
                    const x = dacSampleToX(tick);
                    return (
                      <g key={`fv-${tick}`}>
                        {tick > 0 && tick < DAC_X_MAX && (
                          <line
                            x1={x}
                            x2={x}
                            y1={DAC_PAD_TOP}
                            y2={DAC_SVG_H - DAC_PAD_BOTTOM}
                            className="bento-grid-line is-dashed"
                          />
                        )}
                        <text
                          x={x}
                          y={DAC_SVG_H - 5}
                          textAnchor={tick === 0 ? 'start' : tick === DAC_X_MAX ? 'end' : 'middle'}
                          className="bento-axis-svg-label mono"
                        >
                          {tick}
                        </text>
                      </g>
                    );
                  })}
                  <path
                    className="dac-filter-area"
                    d={filterImpulse.area}
                    fill={`url(#${filterGradId})`}
                  />
                  <path
                    className="dac-filter-line"
                    d={filterImpulse.line}
                    fill="none"
                    stroke="var(--accent)"
                    strokeWidth="2"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                  />
                </svg>
              </div>

              <div className="bento-filter-pills">
                <SegmentedControl
                  ariaLabel={t(lang, 'dacFilter')}
                  value={activeFilter}
                  mono
                  options={visibleFilters.map((f) => ({ value: f.value, label: f.label }))}
                  onChange={onSetFilter}
                />
              </div>
            </div>
          </section>
        )}

        {/* Card 4: PEQ Tuning Preview & Microphone Gain */}
        {(hasPeqCard || hasMic) && hw && (
          <section
            className={`card bento-card bento-peq-card${spanLastCard && lastPrimaryKey === 'peq' ? ' bento-span-2' : ''}`}
          >
            <div className="bento-card-header">
              <div className="bento-card-title-group">
                <h2 className="card-title">
                  <Sliders size={17} aria-hidden="true" />
                  <span>{hasMic ? t(lang, 'bentoPeqMic') : t(lang, 'peqTitle')}</span>
                </h2>
                {hasPeqCard && peqDirty && (
                  <span className="badge badge-warn" title={t(lang, 'unsavedPeq')}>
                    <span className="dirty-dot" />
                    <span>{t(lang, 'bentoUnsavedShort')}</span>
                  </span>
                )}
              </div>

              <div className="bento-peq-header-actions">
                {hasPeqCard && caps?.hasPeqToggle && (
                  <label
                    className="toggle-label bento-eq-switch"
                    title={t(lang, 'peqEnabled')}
                  >
                    <input
                      type="checkbox"
                      role="switch"
                      className="af-switch"
                      checked={hw.peqEnabled}
                      onChange={(e) => onTogglePeqEnabled(e.target.checked)}
                    />
                  </label>
                )}
                {hasPeqCard && (
                  <button
                    type="button"
                    className="btn btn-icon btn-ghost bento-peq-enter-btn"
                    onClick={onOpenPeqConsole}
                    title={t(lang, 'bentoOpenPeqConsole')}
                    aria-label={t(lang, 'bentoOpenPeqConsole')}
                  >
                    <ArrowUpRight size={17} aria-hidden="true" />
                  </button>
                )}
              </div>
            </div>

            <div className="bento-card-body bento-peq-body">
              {hasPeqCard && caps && (
                <button
                  type="button"
                  className="bento-chart-frame bento-peq-preview-btn"
                  onClick={onOpenPeqConsole}
                  aria-label={t(lang, 'bentoOpenPeqConsole')}
                >
                  <PeqMiniPreviewChart hw={hw} caps={caps} disabled={!hw.peqEnabled} />
                  <div className="bento-peq-overlay-meta mono">
                    <span>
                      {hw.peqEnabled
                        ? `${activeBandCount}/${hw.bands.length} ${t(lang, 'bentoBandsActive')}`
                        : t(lang, 'bentoPeqBypassed')}
                    </span>
                    {caps.hasGlobalGain && (
                      <span>
                        Preamp {hw.globalGainDb > 0 ? `+${hw.globalGainDb.toFixed(1)}` : hw.globalGainDb.toFixed(1)} dB
                      </span>
                    )}
                    {activeSlotLabel && <span>{activeSlotLabel}</span>}
                  </div>
                </button>
              )}

              {hasMic && (
                <div className="control-group bento-mic-group">
                  <label className="control-label" htmlFor="af-bento-mic-slider">
                    <span>{t(lang, 'micGain')}</span>
                    <button
                      type="button"
                      className="btn btn-ghost mono bento-value-reset"
                      onClick={() => onSetMicGain(0)}
                    >
                      {micVal > 0 ? `+${micVal.toFixed(1)}` : micVal.toFixed(1)} dB
                    </button>
                  </label>
                  <div className="control-row-36">
                    <RangeSlider
                      id="af-bento-mic-slider"
                      min={-15}
                      max={15}
                      step={0.5}
                      value={micVal}
                      valueText={`${micVal} dB`}
                      onChange={onSetMicGain}
                    />
                  </div>
                </div>
              )}
            </div>
          </section>
        )}

        {/* Overflow Extra Hardware Controls (for flagship DACs with 3+ vendor-specific registers) */}
        {overflowExtras.length > 0 && hw && (
          <section className="card bento-card bento-span-2">
            <div className="bento-card-header">
              <h2 className="card-title">
                <SlidersHorizontal size={17} aria-hidden="true" />
                <span>{t(lang, 'bentoMoreHardware')}</span>
              </h2>
            </div>
            <div className="bento-extra-grid">{overflowExtras.map(renderExtraControl)}</div>
          </section>
        )}
      </div>

      {showPeq && (
        <DashboardSoftEqSection
          lang={lang}
          device={device}
          softEqProgress={softEqProgress}
          busy={busy}
          onInstallSoftEq={onInstallSoftEq}
          onCancelSoftEqInstall={onCancelSoftEqInstall}
          onInstallSoftEqFromFile={onInstallSoftEqFromFile}
          onOpenSoftEqDownloadPage={onOpenSoftEqDownloadPage}
          onOpenSoftEqSelector={onOpenSoftEqSelector}
          onRecheckSoftEq={onRecheckSoftEq}
        />
      )}
    </div>
  );
});
