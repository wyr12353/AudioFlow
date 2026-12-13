import { RotateCcw, Save, SlidersHorizontal } from 'lucide-react';
import { t, type Lang } from '../i18n';
import type { DacFilter, DacWorkMode, DriverCapabilities, GainMode, HardwareState } from '../types';
import { RangeSlider } from './RangeSlider';
import { SegmentedControl } from './SegmentedControl';

interface HardwarePanelProps {
  lang: Lang;
  caps: DriverCapabilities;
  hw: HardwareState;
  dirty: boolean;
  saving: boolean;
  onSetGainMode: (mode: GainMode) => void;
  onSetWorkMode: (mode: DacWorkMode) => void;
  onSetFilter: (filter: DacFilter) => void;
  onSetBalance: (balance: number) => void;
  onSetMicGain: (db: number) => void;
  onSetLedEnabled: (enabled: boolean) => void;
  onSetDreEnabled: (enabled: boolean) => void;
  onSetDepopEnabled: (enabled: boolean) => void;
  onSetExtraControl: (key: string, value: number) => void;
  onRevert: () => void;
  onSave: () => void;
}

const FILTERS: {
  value: DacFilter;
  label: string;
  descKey: 'filterDescFastLL' | 'filterDescFastPC' | 'filterDescSlowLL' | 'filterDescSlowPC' | 'filterDescNonOS';
}[] = [
  { value: 'FastLL', label: 'FAST-LL', descKey: 'filterDescFastLL' },
  { value: 'FastPC', label: 'FAST-PC', descKey: 'filterDescFastPC' },
  { value: 'SlowLL', label: 'SLOW-LL', descKey: 'filterDescSlowLL' },
  { value: 'SlowPC', label: 'SLOW-PC', descKey: 'filterDescSlowPC' },
  { value: 'NonOS', label: 'NON-OS', descKey: 'filterDescNonOS' },
];

export function HardwarePanel({
  lang,
  caps,
  hw,
  dirty,
  saving,
  onSetGainMode,
  onSetWorkMode,
  onSetFilter,
  onSetBalance,
  onSetMicGain,
  onSetLedEnabled,
  onSetDreEnabled,
  onSetDepopEnabled,
  onSetExtraControl,
  onRevert,
  onSave,
}: HardwarePanelProps) {
  const balanceVal = hw.dacBalance ?? 0;
  const balanceLimit = caps.balanceMax ?? 30;
  const micVal = hw.micGainDb ?? 0;
  const visibleFilters =
    caps.dacFilters && caps.dacFilters.length > 0
      ? FILTERS.filter((f) => caps.dacFilters!.includes(f.value))
      : FILTERS;
  const activeFilterMeta = visibleFilters.find((f) => f.value === hw.dacFilter);
  const gainOptions: { value: GainMode; label: string }[] = caps.hasMediumGain
    ? [
        { value: 'Low', label: t(lang, 'lowGain') },
        { value: 'Medium', label: t(lang, 'mediumGain') },
        { value: 'High', label: t(lang, 'highGain') },
      ]
    : [
        { value: 'Low', label: t(lang, 'lowGain') },
        { value: 'High', label: t(lang, 'highGain') },
      ];

  const workModeOptions: { value: DacWorkMode; label: string }[] = caps.dacWorkModeLabels
    ? [
        {
          value: 'ClassAB',
          label: lang === 'zh-CN' ? caps.dacWorkModeLabels.abZh : caps.dacWorkModeLabels.abEn,
        },
        {
          value: 'ClassH',
          label: lang === 'zh-CN' ? caps.dacWorkModeLabels.hZh : caps.dacWorkModeLabels.hEn,
        },
      ]
    : [
        { value: 'ClassAB', label: 'Class AB' },
        { value: 'ClassH', label: 'Class H' },
      ];

  const visibleExtras = (caps.extraControls ?? []).filter(
    (spec) => hw.extraValues?.[spec.key] !== undefined,
  );

  const balanceText =
    balanceVal === 0
      ? t(lang, 'balanceCenter')
      : balanceVal < 0
        ? `L +${Math.abs(balanceVal)}`
        : `R +${balanceVal}`;

  return (
    <section className="card">
      <div className="card-header">
        <div className="peq-toolbar-group">
          <h2 className="card-title">
            <SlidersHorizontal size={16} />
            <span>{t(lang, 'hardwareTitle')}</span>
          </h2>
          <span className={`badge ${saving ? 'badge-warn' : dirty ? 'badge-warn' : 'badge-ok'}`}>
            {(dirty || saving) && <span className="dirty-dot" />}
            <span>{saving ? t(lang, 'hwSaving') : dirty ? t(lang, 'hwUnsaved') : t(lang, 'hwSynced')}</span>
          </span>
        </div>

        <div className="peq-toolbar-group">
          <button
            type="button"
            className="btn btn-sm"
            disabled={!dirty || saving}
            onClick={onRevert}
          >
            <RotateCcw size={14} />
            <span>{t(lang, 'revert')}</span>
          </button>
          <button
            type="button"
            className={`btn btn-sm ${dirty ? 'btn-primary' : ''}`}
            disabled={!dirty || saving}
            onClick={onSave}
          >
            <Save size={14} />
            <span>{t(lang, 'saveToFlash')}</span>
          </button>
        </div>
      </div>

      <div className="hw-grid">
        {caps.hasGainMode && hw.gainMode !== null && (
          <div className="control-group">
            <span className="control-label">{t(lang, 'gainMode')}</span>
            <SegmentedControl
              ariaLabel={t(lang, 'gainMode')}
              value={hw.gainMode}
              disabled={saving}
              options={gainOptions}
              onChange={onSetGainMode}
            />
          </div>
        )}

        {caps.hasDacWorkMode && hw.dacWorkMode !== null && (
          <div className="control-group">
            <span className="control-label">{t(lang, 'dacWorkMode')}</span>
            <SegmentedControl
              ariaLabel={t(lang, 'dacWorkMode')}
              value={hw.dacWorkMode}
              disabled={saving}
              options={workModeOptions}
              onChange={onSetWorkMode}
            />
          </div>
        )}

        {caps.hasDacFilter && hw.dacFilter !== null && (
          <div className="control-group hw-filter-row">
            <div className="control-label">
              <span>{t(lang, 'dacFilter')}</span>
              {activeFilterMeta && (
                <span style={{ color: 'var(--text-muted)', fontWeight: 400 }}>
                  {t(lang, activeFilterMeta.descKey)}
                </span>
              )}
            </div>
            <SegmentedControl
              ariaLabel={t(lang, 'dacFilter')}
              value={hw.dacFilter}
              disabled={saving}
              mono
              options={visibleFilters.map((f) => ({ value: f.value, label: f.label }))}
              onChange={onSetFilter}
            />
          </div>
        )}

        {caps.hasLedSwitch && hw.ledEnabled !== null && (
          <div className="control-group" title={t(lang, 'ledEnableTooltip')}>
            <span className="control-label">{t(lang, 'ledIndicator')}</span>
            <SegmentedControl
              ariaLabel={t(lang, 'ledIndicator')}
              value={hw.ledEnabled ? 'on' : 'off'}
              disabled={saving}
              options={[
                { value: 'off', label: t(lang, 'ledOff') },
                { value: 'on', label: t(lang, 'ledOn') },
              ]}
              onChange={(v) => onSetLedEnabled(v === 'on')}
            />
          </div>
        )}

        {caps.hasDreSwitch && hw.dreEnabled !== null && hw.dreEnabled !== undefined && (
          <div className="control-group" title={t(lang, 'dreTooltip')}>
            <span className="control-label">{t(lang, 'dreSwitch')}</span>
            <SegmentedControl
              ariaLabel={t(lang, 'dreSwitch')}
              value={hw.dreEnabled ? 'on' : 'off'}
              disabled={saving}
              options={[
                { value: 'off', label: t(lang, 'ledOff') },
                { value: 'on', label: t(lang, 'ledOn') },
              ]}
              onChange={(v) => onSetDreEnabled(v === 'on')}
            />
          </div>
        )}

        {caps.hasDepopSwitch && hw.depopEnabled !== null && hw.depopEnabled !== undefined && (
          <div className="control-group" title={t(lang, 'depopTooltip')}>
            <span className="control-label">{t(lang, 'depopSwitch')}</span>
            <SegmentedControl
              ariaLabel={t(lang, 'depopSwitch')}
              value={hw.depopEnabled ? 'on' : 'off'}
              disabled={saving}
              options={[
                { value: 'off', label: t(lang, 'ledOff') },
                { value: 'on', label: t(lang, 'ledOn') },
              ]}
              onChange={(v) => onSetDepopEnabled(v === 'on')}
            />
          </div>
        )}

        {caps.hasDacBalance && hw.dacBalance !== null && (
          <div className="control-group">
            <label className="control-label" htmlFor="af-balance-slider">
              <span>{t(lang, 'balance')}</span>
              <button
                type="button"
                className="btn btn-ghost mono"
                style={{ height: 20, padding: '0 6px', fontSize: 12, color: 'var(--text-primary)' }}
                disabled={saving}
                onClick={() => onSetBalance(0)}
              >
                {balanceText}
              </button>
            </label>
            <div className="control-row-36">
              <RangeSlider
                id="af-balance-slider"
                min={-balanceLimit}
                max={balanceLimit}
                step={1}
                value={balanceVal}
                disabled={saving}
                valueText={balanceText}
                onChange={(v) => onSetBalance(balanceLimit <= 12 ? v : Math.abs(v) <= 1 ? 0 : v)}
              />
            </div>
          </div>
        )}

        {caps.hasMicGain && hw.micGainDb !== null && (
          <div className="control-group">
            <label className="control-label" htmlFor="af-mic-slider">
              <span>{t(lang, 'micGain')}</span>
              <button
                type="button"
                className="btn btn-ghost mono"
                style={{ height: 20, padding: '0 6px', fontSize: 12, color: 'var(--text-primary)' }}
                disabled={saving}
                onClick={() => onSetMicGain(0)}
              >
                {micVal > 0 ? `+${micVal.toFixed(1)}` : micVal.toFixed(1)} dB
              </button>
            </label>
            <div className="control-row-36">
              <RangeSlider
                id="af-mic-slider"
                min={-15}
                max={15}
                step={0.5}
                value={micVal}
                disabled={saving}
                valueText={`${micVal} dB`}
                onChange={onSetMicGain}
              />
            </div>
          </div>
        )}

        {visibleExtras.map((spec) => {
          const val = hw.extraValues![spec.key];
          const label = lang === 'zh-CN' ? spec.labelZh : spec.labelEn;
          if (spec.kind === 'toggle') {
            return (
              <div key={spec.key} className="control-group">
                <span className="control-label">{label}</span>
                <SegmentedControl
                  ariaLabel={label}
                  value={val !== 0 ? 'on' : 'off'}
                  disabled={saving}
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
            const wide = spec.options.length >= 5;
            return (
              <div key={spec.key} className={`control-group${wide ? ' hw-filter-row' : ''}`}>
                <span className="control-label">{label}</span>
                <SegmentedControl
                  ariaLabel={label}
                  value={String(val)}
                  disabled={saving}
                  mono={wide}
                  options={spec.options.map((o) => ({ value: String(o.value), label: o.label }))}
                  onChange={(v) => onSetExtraControl(spec.key, Number(v))}
                />
              </div>
            );
          }
          const scaled = val * spec.scale;
          const display = `${scaled > 0 && spec.unit === 'dB' ? '+' : ''}${scaled.toFixed(
            spec.scale < 1 ? 1 : 0,
          )}${spec.unit ? ` ${spec.unit}` : ''}`;
          return (
            <div key={spec.key} className="control-group">
              <label className="control-label" htmlFor={`af-extra-${spec.key}`}>
                <span>{label}</span>
                <span className="mono" style={{ fontSize: 12, color: 'var(--text-primary)' }}>
                  {display}
                </span>
              </label>
              <div className="control-row-36">
                <RangeSlider
                  id={`af-extra-${spec.key}`}
                  min={spec.min}
                  max={spec.max}
                  step={spec.step}
                  value={val}
                  disabled={saving}
                  valueText={display}
                  onChange={(v) => onSetExtraControl(spec.key, v)}
                />
              </div>
            </div>
          );
        })}
      </div>
    </section>
  );
}
