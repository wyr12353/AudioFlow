import { memo, type ReactNode } from 'react';
import {
  ArrowUpRight,
  Check,
  Cpu,
  ExternalLink,
  ImagePlus,
  RotateCcw,
  Sliders,
  Volume2,
  VolumeX,
  Zap,
} from 'lucide-react';
import { isChineseLang, t } from '../i18n';
import type { DriverCapabilities } from '../types';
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

export const DeviceImmersiveDashboard = memo(function DeviceImmersiveDashboard({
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
    hasFilter,
    hasMic,
    hasPeq,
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
  const metaGroups: string[] = [];
  if (vidHex && pidHex) {
    metaGroups.push(`VID:${vidHex} · PID:${pidHex}`);
  } else if (vidHex) {
    metaGroups.push(`VID:${vidHex}`);
  }
  if (hw?.firmwareVersion) metaGroups.push(`FW v${hw.firmwareVersion}`);
  if (device.manufacturer) metaGroups.push(device.manufacturer);

  const toggleExtras = visibleExtras.filter((s) => s.kind === 'toggle');
  const rowExtras = visibleExtras.filter((s) => s.kind !== 'toggle' && s !== hwVolumeSpec);

  const toggleItems: { key: string; label: string; title?: string; control: ReactNode }[] = [];
  if (hasGain && hw && hw.gainMode !== null) {
    toggleItems.push({
      key: 'gain',
      label: t(lang, 'gainMode'),
      control: (
        <SegmentedControl
          ariaLabel={t(lang, 'gainMode')}
          value={hw.gainMode}
          options={gainOptions}
          onChange={onSetGainMode}
        />
      ),
    });
  }
  if (hasWorkMode && hw && hw.dacWorkMode !== null) {
    toggleItems.push({
      key: 'workMode',
      label: t(lang, 'dacWorkMode'),
      control: (
        <SegmentedControl
          ariaLabel={t(lang, 'dacWorkMode')}
          value={hw.dacWorkMode}
          options={workModeOptions}
          onChange={onSetWorkMode}
        />
      ),
    });
  }
  if (hasLed && hw && hw.ledEnabled !== null) {
    toggleItems.push({
      key: 'led',
      label: t(lang, 'ledIndicator'),
      title: t(lang, 'ledEnableTooltip'),
      control: (
        <SegmentedControl
          ariaLabel={t(lang, 'ledIndicator')}
          value={hw.ledEnabled ? 'on' : 'off'}
          options={[
            { value: 'off', label: t(lang, 'ledOff') },
            { value: 'on', label: t(lang, 'ledOn') },
          ]}
          onChange={(v) => onSetLedEnabled(v === 'on')}
        />
      ),
    });
  }
  if (hasDre && hw && hw.dreEnabled !== null && hw.dreEnabled !== undefined) {
    toggleItems.push({
      key: 'dre',
      label: t(lang, 'dreSwitch'),
      title: t(lang, 'dreTooltip'),
      control: (
        <SegmentedControl
          ariaLabel={t(lang, 'dreSwitch')}
          value={hw.dreEnabled ? 'on' : 'off'}
          options={[
            { value: 'off', label: t(lang, 'ledOff') },
            { value: 'on', label: t(lang, 'ledOn') },
          ]}
          onChange={(v) => onSetDreEnabled(v === 'on')}
        />
      ),
    });
  }
  if (hasDepop && hw && hw.depopEnabled !== null && hw.depopEnabled !== undefined) {
    toggleItems.push({
      key: 'depop',
      label: t(lang, 'depopSwitch'),
      title: t(lang, 'depopTooltip'),
      control: (
        <SegmentedControl
          ariaLabel={t(lang, 'depopSwitch')}
          value={hw.depopEnabled ? 'on' : 'off'}
          options={[
            { value: 'off', label: t(lang, 'ledOff') },
            { value: 'on', label: t(lang, 'ledOn') },
          ]}
          onChange={(v) => onSetDepopEnabled(v === 'on')}
        />
      ),
    });
  }
  for (const spec of toggleExtras) {
    const val = hw?.extraValues?.[spec.key] ?? 0;
    const label = isChineseLang(lang) ? spec.labelZh : spec.labelEn;
    toggleItems.push({
      key: `extra-${spec.key}`,
      label,
      control: (
        <SegmentedControl
          ariaLabel={label}
          value={val !== 0 ? 'on' : 'off'}
          options={[
            { value: 'off', label: t(lang, 'ledOff') },
            { value: 'on', label: t(lang, 'ledOn') },
          ]}
          onChange={(v) => onSetExtraControl(spec.key, v === 'on' ? 1 : 0)}
        />
      ),
    });
  }

  const hasHwCard =
    Boolean(hw) &&
    (toggleItems.length > 0 ||
      hasFilter ||
      Boolean(hwVolumeSpec) ||
      hasBalance ||
      hasMic ||
      rowExtras.length > 0);

  const renderRowExtra = (spec: NonNullable<DriverCapabilities['extraControls']>[number]) => {
    const val = hw?.extraValues?.[spec.key] ?? 0;
    const label = isChineseLang(lang) ? spec.labelZh : spec.labelEn;
    if (spec.kind === 'select') {
      return (
        <div key={spec.key} className="immersive-param-row is-filter-row">
          <div className="immersive-param-head">
            <span className="immersive-param-title">{label}</span>
          </div>
          <div className="immersive-filter-pills">
            <SegmentedControl
              ariaLabel={label}
              value={String(val)}
              mono={spec.options.length >= 4}
              options={spec.options.map((o) => ({ value: String(o.value), label: o.label }))}
              onChange={(v) => onSetExtraControl(spec.key, Number(v))}
            />
          </div>
        </div>
      );
    }
    if (spec.kind === 'slider') {
      const display = formatExtraSliderValue(spec, val);
      return (
        <div key={spec.key} className="immersive-param-row is-slider-row">
          <label className="immersive-param-label" htmlFor={`af-imm-extra-${spec.key}`}>
            {label}
          </label>
          <div className="immersive-slider-control">
            <RangeSlider
              id={`af-imm-extra-${spec.key}`}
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
            <span className="immersive-slider-val mono">{display}</span>
          </div>
        </div>
      );
    }
    return null;
  };

  return (
    <div className="immersive-dashboard">
      {/* Full-Bleed Atmospheric Hero Showcase */}
      <section className={`immersive-hero${deviceImage?.dataUrl ? ' has-photo' : ''}`}>
        <div className="immersive-hero-backdrop" aria-hidden="true">
          {deviceImage?.dataUrl ? (
            <img
              src={deviceImage.dataUrl}
              alt=""
              className="immersive-hero-img"
              draggable={false}
            />
          ) : (
            <DeviceArtwork device={device} variant="immersive" />
          )}
        </div>

        <div className="immersive-hero-overlay">
          <div className="immersive-hero-top">
            <div className="immersive-hero-identity">
              <h1 className="workspace-title immersive-device-name">{device.name}</h1>

              <div className="hero-badges-row">
                {caps ? (
                  <span
                    className={`badge immersive-pill ${caps.isSoftwareEq ? 'badge-soft-eq' : 'badge-hw'}`}
                  >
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
                  <span className="badge immersive-pill badge-sys">{t(lang, 'systemAudio')}</span>
                )}

                {device.isDefault ? (
                  <span className="badge immersive-pill badge-ok">
                    <Check size={12} aria-hidden="true" />
                    <span>{t(lang, 'defaultDevice')}</span>
                  </span>
                ) : (
                  <button
                    type="button"
                    className="btn btn-sm hero-set-default-btn immersive-glass-btn"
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

              {metaGroups.length > 0 && (
                <div className="immersive-meta-line mono">
                  {metaGroups.map((part, i) => (
                    <span key={`${part}-${i}`} className="hero-meta-item">
                      {i > 0 && <span className="immersive-meta-sep">/</span>}
                      <span>{part}</span>
                    </span>
                  ))}
                </div>
              )}
            </div>

            {presetsSlot && <div className="immersive-hero-actions">{presetsSlot}</div>}
          </div>

          <div className="hero-media-actions immersive-photo-actions">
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
      </section>

      {/* Main Content Column */}
      <div className="immersive-body">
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

        {/* Slim Format & Volume Utility Strip */}
        <section className="immersive-utility-bar">
          {showFormat && (
            <div className="immersive-util-format">
              <label className="immersive-util-label" htmlFor="af-immersive-format-select">
                {t(lang, 'formatLabel')}
              </label>
              <select
                id="af-immersive-format-select"
                className="af-select immersive-format-select mono"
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

          <div className="immersive-util-volume">
            <span className="immersive-util-label">{t(lang, 'volumeLabel')}</span>
            {safeVolumeMaxPercent !== null && (
              <span className="badge badge-warn mono">
                {t(lang, 'safeVolumeChip')} {safeVolumeMaxPercent}%
              </span>
            )}
            <button
              type="button"
              className={`btn btn-icon btn-ghost immersive-mute-btn${device.muted ? ' is-muted-btn' : ''}`}
              onClick={onToggleMute}
              aria-label={device.muted ? t(lang, 'unmute') : t(lang, 'mute')}
              title={device.muted ? t(lang, 'unmute') : t(lang, 'mute')}
            >
              {device.muted ? <VolumeX size={16} /> : <Volume2 size={16} />}
            </button>
            <div className="immersive-util-slider-wrap volume-slider-track-wrap">
              <RangeSlider
                id="af-immersive-volume-slider"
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
            <span className={`immersive-util-vol-val mono${device.muted ? ' is-muted' : ''}`}>
              {device.muted ? '—' : `${volPercent}%`}
            </span>
          </div>
        </section>

        {/* Unified Hardware Chip Parameters Card */}
        {hasHwCard && hw && (
          <section className="card immersive-hw-card">
            <div className="immersive-card-header">
              <h2 className="card-title">{t(lang, 'hardwareTitle')}</h2>
            </div>

            {toggleItems.length > 0 && (
              <div
                className="immersive-toggle-grid"
                data-cols={Math.min(toggleItems.length, 3)}
              >
                {toggleItems.map((item) => (
                  <div
                    key={item.key}
                    className={`immersive-toggle-item${item.key === 'led' ? ' is-led-row' : ''}`}
                    title={item.title}
                  >
                    <span className="immersive-toggle-label">{item.label}</span>
                    {item.control}
                  </div>
                ))}
              </div>
            )}

            {hasFilter && (
              <div className="immersive-param-row is-filter-row">
                <div className="immersive-param-head">
                  <span className="immersive-param-title">{t(lang, 'dacFilter')}</span>
                  {activeFilterMeta && (
                    <span className="immersive-param-desc">
                      {t(lang, activeFilterMeta.descKey)}
                    </span>
                  )}
                </div>
                <div className="immersive-filter-pills">
                  <SegmentedControl
                    ariaLabel={t(lang, 'dacFilter')}
                    value={activeFilter}
                    mono
                    options={visibleFilters.map((f) => ({ value: f.value, label: f.label }))}
                    onChange={onSetFilter}
                  />
                </div>
              </div>
            )}

            {hwVolumeSpec && renderRowExtra(hwVolumeSpec)}

            {hasBalance && (
              <div className="immersive-param-row is-slider-row">
                <label className="immersive-param-label" htmlFor="af-immersive-balance-slider">
                  {t(lang, 'balance')}
                </label>
                <div className="immersive-slider-control">
                  <span className="bento-axis-tag mono">L</span>
                  <div className="immersive-balance-slider-track">
                    <RangeSlider
                      id="af-immersive-balance-slider"
                      min={-balanceLimit}
                      max={balanceLimit}
                      step={1}
                      value={balanceVal}
                      valueText={balanceText}
                      onChange={onSetBalance}
                    />
                  </div>
                  <span className="bento-axis-tag mono">R</span>
                  <button
                    type="button"
                    className="btn btn-ghost mono immersive-slider-val"
                    onClick={() => onSetBalance(0)}
                    title={t(lang, 'balanceCenter')}
                  >
                    {balanceText}
                  </button>
                </div>
              </div>
            )}

            {hasMic && (
              <div className="immersive-param-row is-slider-row">
                <label className="immersive-param-label" htmlFor="af-immersive-mic-slider">
                  {t(lang, 'micGain')}
                </label>
                <div className="immersive-slider-control">
                  <RangeSlider
                    id="af-immersive-mic-slider"
                    min={-15}
                    max={15}
                    step={0.5}
                    value={micVal}
                    valueText={`${micVal} dB`}
                    onChange={onSetMicGain}
                  />
                  <button
                    type="button"
                    className="btn btn-ghost mono immersive-slider-val is-accent"
                    onClick={() => onSetMicGain(0)}
                  >
                    {micVal > 0 ? `+${micVal.toFixed(1)}` : micVal.toFixed(1)} dB
                  </button>
                </div>
              </div>
            )}

            {rowExtras.map(renderRowExtra)}
          </section>
        )}

        {/* PEQ Tuning Preview Card */}
        {hasPeq && caps && hw && (
          <section className="card immersive-peq-card">
            <div className="immersive-card-header">
              <div className="bento-card-title-group">
                <h2 className="card-title">
                  <Sliders size={17} aria-hidden="true" />
                  <span>{t(lang, 'peqTitle')}</span>
                </h2>
                {peqDirty && (
                  <span className="badge badge-warn" title={t(lang, 'unsavedPeq')}>
                    <span className="dirty-dot" />
                    <span>{t(lang, 'bentoUnsavedShort')}</span>
                  </span>
                )}
              </div>

              <div className="bento-peq-header-actions">
                {caps.hasPeqToggle && (
                  <label className="toggle-label bento-eq-switch" title={t(lang, 'peqEnabled')}>
                    <input
                      type="checkbox"
                      role="switch"
                      className="af-switch"
                      checked={hw.peqEnabled}
                      onChange={(e) => onTogglePeqEnabled(e.target.checked)}
                    />
                  </label>
                )}
                <button
                  type="button"
                  className="btn btn-sm immersive-peq-open-btn"
                  onClick={onOpenPeqConsole}
                >
                  <span>{t(lang, 'bentoOpenPeqConsole')}</span>
                  <ArrowUpRight size={15} aria-hidden="true" />
                </button>
              </div>
            </div>

            <button
              type="button"
              className="bento-chart-frame bento-peq-preview-btn immersive-peq-preview"
              onClick={onOpenPeqConsole}
              aria-label={t(lang, 'bentoOpenPeqConsole')}
            >
              <PeqMiniPreviewChart hw={hw} caps={caps} disabled={!hw.peqEnabled} wide />
              <div className="bento-peq-overlay-meta mono">
                <span>
                  {hw.peqEnabled
                    ? `${activeBandCount}/${hw.bands.length} ${t(lang, 'bentoBandsActive')}`
                    : t(lang, 'bentoPeqBypassed')}
                </span>
                {caps.hasGlobalGain && (
                  <span>
                    Preamp{' '}
                    {hw.globalGainDb > 0
                      ? `+${hw.globalGainDb.toFixed(1)}`
                      : hw.globalGainDb.toFixed(1)}{' '}
                    dB
                  </span>
                )}
                {activeSlotLabel && <span>{activeSlotLabel}</span>}
              </div>
            </button>
          </section>
        )}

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
    </div>
  );
});
