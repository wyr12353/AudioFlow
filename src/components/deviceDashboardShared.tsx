import { memo, useEffect, useId, useMemo, useRef, useState, type ReactNode } from 'react';
import { AlertTriangle } from 'lucide-react';
import { isChineseLang, t, type Lang } from '../i18n';
import { computeCombinedCurve, freqToNormX, SAMPLE_FREQS } from '../lib/biquad';
import type {
  AudioFormat,
  DacFilter,
  DacWorkMode,
  DeviceImageResult,
  DriverCapabilities,
  GainMode,
  HardwareState,
  SoftEqInstallProgress,
  UnifiedDevice,
} from '../types';
import { SoftEqSetupCard } from './SoftEqSetupCard';

export interface DashboardVisibility {
  format: boolean;
  amp: boolean;
  dacFilter: boolean;
  balance: boolean;
  micGain: boolean;
  peq: boolean;
}

export interface DeviceDashboardProps {
  lang: Lang;
  device: UnifiedDevice;
  hw: HardwareState | null;
  deviceImage: DeviceImageResult | null;
  localVol: number;
  safeVolumeMaxPercent: number | null;
  busy: boolean;
  peqDirty: boolean;
  hwSyncing: boolean;
  visibility?: DashboardVisibility;
  presetsSlot: ReactNode;
  needsLunaGuide: boolean;
  softEqProgress: SoftEqInstallProgress | null;
  onUploadDeviceImage: () => void;
  onResetDeviceImage: () => void;
  onSetDefaultDevice: () => void;
  onChangeFormat: (fmt: AudioFormat) => void;
  onChangeVolume: (val: number) => void;
  onCommitVolume: (val: number) => void;
  onToggleMute: () => void;
  onSetBalance: (balance: number) => void;
  onSetGainMode: (mode: GainMode) => void;
  onSetWorkMode: (mode: DacWorkMode) => void;
  onSetFilter: (filter: DacFilter) => void;
  onSetLedEnabled: (enabled: boolean) => void;
  onSetDreEnabled: (enabled: boolean) => void;
  onSetDepopEnabled: (enabled: boolean) => void;
  onSetMicGain: (db: number) => void;
  onSetExtraControl: (key: string, value: number) => void;
  onCommitExtraControl?: (key: string, value: number) => void;
  onTogglePeqEnabled: (enabled: boolean) => void;
  onOpenPeqConsole: () => void;
  onOpenExternalUrl: (url: string) => void;
  onInstallSoftEq: () => void;
  onCancelSoftEqInstall: () => void;
  onInstallSoftEqFromFile: () => void;
  onOpenSoftEqDownloadPage: () => void;
  onOpenSoftEqSelector: () => void;
  onRecheckSoftEq: () => void;
}

export const FILTERS: {
  value: DacFilter;
  label: string;
  descKey:
    | 'filterDescFastLL'
    | 'filterDescFastPC'
    | 'filterDescSlowLL'
    | 'filterDescSlowPC'
    | 'filterDescNonOS';
}[] = [
  { value: 'FastLL', label: 'FAST-LL', descKey: 'filterDescFastLL' },
  { value: 'FastPC', label: 'FAST-PC', descKey: 'filterDescFastPC' },
  { value: 'SlowLL', label: 'SLOW-LL', descKey: 'filterDescSlowLL' },
  { value: 'SlowPC', label: 'SLOW-PC', descKey: 'filterDescSlowPC' },
  { value: 'NonOS', label: 'NON-OS', descKey: 'filterDescNonOS' },
];

export function formatKey(f: AudioFormat): string {
  return `${f.sampleRate}_${f.bitDepth}_${f.channels}`;
}

export function formatLabel(f: AudioFormat): string {
  const khz = f.sampleRate % 1000 === 0 ? `${f.sampleRate / 1000}` : (f.sampleRate / 1000).toFixed(1);
  return `${f.bitDepth}-bit · ${khz} kHz`;
}

export function formatHexId(n: number | null): string | null {
  return n !== null && n !== 0 ? n.toString(16).toUpperCase().padStart(4, '0') : null;
}

export function formatExtraSliderValue(
  spec: Extract<NonNullable<DriverCapabilities['extraControls']>[number], { kind: 'slider' }>,
  val: number,
): string {
  const unit = spec.unit.trim();
  if (spec.key === 'hw_volume' && !unit && spec.scale === 1) {
    return `${val} / ${spec.max}`;
  }
  const scaled = val * spec.scale;
  return `${scaled > 0 && unit === 'dB' ? '+' : ''}${scaled.toFixed(spec.scale < 1 ? 1 : 0)}${
    unit ? ` ${unit}` : ''
  }`;
}

/** Shared derived state across Immersive and Bento device dashboards. */
export function useDeviceDashboardDerived(
  lang: Lang,
  device: UnifiedDevice,
  hw: HardwareState | null,
  visibility?: DashboardVisibility,
) {
  const showFormat = visibility?.format ?? true;
  const showAmp = visibility?.amp ?? true;
  const showFilter = visibility?.dacFilter ?? true;
  const showBalance = visibility?.balance ?? true;
  const showMic = visibility?.micGain ?? true;
  const showPeq = visibility?.peq ?? true;

  const caps = device.capabilities;
  const currentFormatKey = device.currentFormat ? formatKey(device.currentFormat) : '';

  const formatOptions = useMemo(() => {
    const map = new Map<string, AudioFormat>();
    if (device.currentFormat) {
      map.set(formatKey(device.currentFormat), device.currentFormat);
    }
    for (const f of device.supportedFormats) {
      const k = formatKey(f);
      if (!map.has(k)) map.set(k, f);
    }
    return Array.from(map.values());
  }, [device.currentFormat, device.supportedFormats]);

  const hasBalance = Boolean(showBalance && caps?.hasDacBalance && hw && hw.dacBalance !== null);
  const hasGain = Boolean(showAmp && caps?.hasGainMode && hw && hw.gainMode !== null);
  const hasWorkMode = Boolean(showAmp && caps?.hasDacWorkMode && hw && hw.dacWorkMode !== null);
  const hasLed = Boolean(showAmp && caps?.hasLedSwitch && hw && hw.ledEnabled !== null);
  const hasDre = Boolean(
    showAmp && caps?.hasDreSwitch && hw && hw.dreEnabled !== null && hw.dreEnabled !== undefined,
  );
  const hasDepop = Boolean(
    showAmp &&
      caps?.hasDepopSwitch &&
      hw &&
      hw.depopEnabled !== null &&
      hw.depopEnabled !== undefined,
  );
  const hasFilter = Boolean(showFilter && caps?.hasDacFilter && hw && hw.dacFilter !== null);
  const hasMic = Boolean(showMic && caps?.hasMicGain && hw && hw.micGainDb !== null);
  const hasPeq = Boolean(showPeq && caps && caps.peqBands > 0 && hw);

  const allPresentExtras = useMemo(
    () => (caps?.extraControls ?? []).filter((spec) => hw?.extraValues?.[spec.key] !== undefined),
    [caps?.extraControls, hw?.extraValues],
  );
  const hwVolumeSpec =
    allPresentExtras.find(
      (s): s is Extract<typeof s, { kind: 'slider' }> =>
        s.key === 'hw_volume' && s.kind === 'slider',
    ) ?? null;
  const visibleExtras = useMemo(
    () =>
      showAmp
        ? allPresentExtras
        : allPresentExtras.filter((spec) => spec.key === 'hw_volume'),
    [allPresentExtras, showAmp],
  );

  const balanceVal = hw?.dacBalance ?? 0;
  const balanceLimit = caps?.balanceMax ?? 30;
  const balanceText =
    balanceVal === 0
      ? t(lang, 'balanceCenter')
      : balanceVal < 0
        ? `L +${Math.abs(balanceVal)}`
        : `R +${balanceVal}`;
  const micVal = hw?.micGainDb ?? 0;

  const visibleFilters =
    caps?.dacFilters && caps.dacFilters.length > 0
      ? FILTERS.filter((f) => caps.dacFilters!.includes(f.value))
      : FILTERS;
  const activeFilter: DacFilter = hw?.dacFilter ?? visibleFilters[0]?.value ?? 'FastLL';
  const activeFilterMeta = visibleFilters.find((f) => f.value === activeFilter);

  const gainOptions: { value: GainMode; label: string }[] = caps?.hasMediumGain
    ? [
        { value: 'Low', label: t(lang, 'lowGain') },
        { value: 'Medium', label: t(lang, 'mediumGain') },
        { value: 'High', label: t(lang, 'highGain') },
      ]
    : [
        { value: 'Low', label: t(lang, 'lowGain') },
        { value: 'High', label: t(lang, 'highGain') },
      ];

  const workModeOptions: { value: DacWorkMode; label: string }[] = caps?.dacWorkModeLabels
    ? [
        {
          value: 'ClassAB',
          label: isChineseLang(lang) ? caps.dacWorkModeLabels.abZh : caps.dacWorkModeLabels.abEn,
        },
        {
          value: 'ClassH',
          label: isChineseLang(lang) ? caps.dacWorkModeLabels.hZh : caps.dacWorkModeLabels.hEn,
        },
      ]
    : [
        { value: 'ClassAB', label: 'Class AB' },
        { value: 'ClassH', label: 'Class H' },
      ];

  const activeBandCount = hw
    ? hw.bands.filter((b) => b.enabled && (Math.abs(b.gain) >= 0.05 || b.filterType !== 'PK'))
        .length
    : 0;
  const activeSlotLabel =
    caps?.peqSlots && caps.peqSlots.length > 1 && hw?.peqSlot !== undefined
      ? caps.peqSlots.find((s) => s.value === hw.peqSlot)?.label ?? null
      : null;

  return {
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
  };
}

const WIDE_FREQ_TICKS: readonly { hz: number; label: string }[] = [
  { hz: 32, label: '32' },
  { hz: 64, label: '64' },
  { hz: 125, label: '125' },
  { hz: 250, label: '250' },
  { hz: 500, label: '500' },
  { hz: 1000, label: '1k' },
  { hz: 2000, label: '2k' },
  { hz: 4000, label: '4k' },
  { hz: 8000, label: '8k' },
  { hz: 16000, label: '16k' },
];

/** Live miniature PEQ frequency response curve preview */
export const PeqMiniPreviewChart = memo(function PeqMiniPreviewChart({
  hw,
  caps,
  disabled,
  wide = false,
}: {
  hw: HardwareState;
  caps: DriverCapabilities;
  disabled: boolean;
  wide?: boolean;
}) {
  const uid = useId().replace(/:/g, '');
  const svgRef = useRef<SVGSVGElement | null>(null);
  const [size, setSize] = useState(() => (wide ? { w: 960, h: 152 } : { w: 420, h: 104 }));

  useEffect(() => {
    const el = svgRef.current;
    if (!el || typeof ResizeObserver === 'undefined') return;
    const sync = (rect: DOMRectReadOnly) => {
      const w = Math.round(rect.width);
      const h = Math.round(rect.height);
      if (w > 40 && h > 30) {
        setSize((prev) => (prev.w === w && prev.h === h ? prev : { w, h }));
      }
    };
    sync(el.getBoundingClientRect());
    const ro = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (entry) sync(entry.contentRect);
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const width = size.w;
  const height = size.h;
  const padLeft = wide ? 34 : 12;
  const padRight = wide ? 16 : 12;
  const padTop = wide ? 14 : 12;
  const padBottom = wide ? 24 : 12;
  const plotW = Math.max(40, width - padLeft - padRight);
  const plotH = Math.max(24, height - padTop - padBottom);
  const minDb = Math.min(-12, caps.peqGainMin);
  const maxDb = Math.max(12, caps.peqGainMax);

  const dbToY = (db: number) => {
    const clamped = Math.max(minDb, Math.min(maxDb, db));
    const norm = (clamped - minDb) / (maxDb - minDb);
    return padTop + (1 - norm) * plotH;
  };

  const zeroY = dbToY(0);

  const { linePath, areaPath, points } = useMemo(() => {
    const { totalDb } = computeCombinedCurve(hw.bands, SAMPLE_FREQS);
    const coords = SAMPLE_FREQS.map((freq, i) => {
      const x = padLeft + freqToNormX(freq) * plotW;
      const y = dbToY((totalDb[i] ?? 0) + hw.globalGainDb);
      return [x, y] as const;
    });
    const dLine = coords
      .map(([x, y], i) => `${i === 0 ? 'M' : 'L'} ${x.toFixed(1)} ${y.toFixed(1)}`)
      .join(' ');
    const dArea =
      coords.length > 1
        ? `${dLine} L ${coords[coords.length - 1][0].toFixed(1)} ${zeroY.toFixed(1)} L ${coords[0][0].toFixed(1)} ${zeroY.toFixed(1)} Z`
        : '';

    const pts = hw.bands
      .filter((b) => b.enabled && (Math.abs(b.gain) >= 0.05 || b.filterType !== 'PK'))
      .map((b) => ({
        index: b.index,
        x: padLeft + freqToNormX(b.freq) * plotW,
        y: dbToY(b.gain + hw.globalGainDb),
      }));

    return { linePath: dLine, areaPath: dArea, points: pts };
  }, [hw.bands, hw.globalGainDb, minDb, maxDb, padLeft, padTop, plotW, plotH, zeroY]);

  const strokeGradId = `${uid}-peq-stroke`;
  const fillGradId = `${uid}-peq-fill`;
  const dbTicks = wide ? [maxDb, maxDb / 2, 0, minDb / 2, minDb] : null;

  return (
    <svg
      ref={svgRef}
      viewBox={`0 0 ${width} ${height}`}
      className={`bento-chart-svg peq-mini-svg${disabled ? ' is-dimmed' : ''}`}
      aria-hidden="true"
    >
      <defs>
        <linearGradient
          id={strokeGradId}
          gradientUnits="userSpaceOnUse"
          x1={padLeft}
          y1="0"
          x2={width - padRight}
          y2="0"
        >
          <stop offset="0%" stopColor="var(--accent)" />
          <stop offset="65%" stopColor="#38bdf8" />
          <stop offset="100%" stopColor="var(--ok)" />
        </linearGradient>
        <linearGradient
          id={fillGradId}
          gradientUnits="userSpaceOnUse"
          x1="0"
          y1={padTop}
          x2="0"
          y2={height - padBottom}
        >
          <stop offset="0%" stopColor="var(--accent)" stopOpacity="0.28" />
          <stop offset="100%" stopColor="var(--accent)" stopOpacity="0.0" />
        </linearGradient>
      </defs>
      {dbTicks
        ? dbTicks.map((db) => {
            const y = dbToY(db);
            const showLabel = db === maxDb || db === 0 || db === minDb;
            return (
              <g key={`h-${db}`}>
                <line
                  x1={padLeft}
                  x2={width - padRight}
                  y1={y}
                  y2={y}
                  className={db === 0 ? 'bento-grid-zero' : 'bento-grid-line'}
                />
                {showLabel && (
                  <text
                    x={padLeft - 6}
                    y={y + 3}
                    textAnchor="end"
                    className="bento-axis-svg-label mono"
                  >
                    {db > 0 ? `+${Math.round(db)}` : Math.round(db)}
                  </text>
                )}
              </g>
            );
          })
        : [0.25, 0.5, 0.75].map((r) => (
            <line
              key={`h-${r}`}
              x1={padLeft}
              x2={width - padRight}
              y1={padTop + plotH * r}
              y2={padTop + plotH * r}
              className={r === 0.5 ? 'bento-grid-zero' : 'bento-grid-line'}
            />
          ))}
      {wide
        ? WIDE_FREQ_TICKS.map(({ hz, label }) => {
            const x = padLeft + freqToNormX(hz) * plotW;
            return (
              <g key={`v-${hz}`}>
                <line
                  x1={x}
                  x2={x}
                  y1={padTop}
                  y2={height - padBottom}
                  className="bento-grid-line"
                />
                <text
                  x={x}
                  y={height - 7}
                  textAnchor="middle"
                  className="bento-axis-svg-label mono"
                >
                  {label}
                </text>
              </g>
            );
          })
        : [100, 1000, 10000].map((hz) => {
            const x = padLeft + freqToNormX(hz) * plotW;
            return (
              <line
                key={`v-${hz}`}
                x1={x}
                x2={x}
                y1={padTop}
                y2={height - padBottom}
                className="bento-grid-line"
              />
            );
          })}
      {areaPath && <path d={areaPath} fill={`url(#${fillGradId})`} />}
      {linePath && (
        <path
          d={linePath}
          fill="none"
          stroke={`url(#${strokeGradId})`}
          strokeWidth={wide ? '2.4' : '2.2'}
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      )}
      {points.map((pt) => (
        <g key={pt.index}>
          <circle cx={pt.x} cy={pt.y} r={wide ? 7.5 : 6} fill="var(--accent)" fillOpacity="0.22" />
          <circle
            cx={pt.x}
            cy={pt.y}
            r={wide ? 3.6 : 3}
            fill="#38bdf8"
            stroke="var(--bg-surface)"
            strokeWidth="1.2"
          />
        </g>
      ))}
    </svg>
  );
});

/** Shared Soft EQ Enhancements Warning + Onboarding Card footer for both dashboard layouts. */
export function DashboardSoftEqSection({
  lang,
  device,
  softEqProgress,
  busy,
  onInstallSoftEq,
  onCancelSoftEqInstall,
  onInstallSoftEqFromFile,
  onOpenSoftEqDownloadPage,
  onOpenSoftEqSelector,
  onRecheckSoftEq,
}: Pick<
  DeviceDashboardProps,
  | 'lang'
  | 'device'
  | 'softEqProgress'
  | 'busy'
  | 'onInstallSoftEq'
  | 'onCancelSoftEqInstall'
  | 'onInstallSoftEqFromFile'
  | 'onOpenSoftEqDownloadPage'
  | 'onOpenSoftEqSelector'
  | 'onRecheckSoftEq'
>) {
  const caps = device.capabilities;
  return (
    <>
      {caps?.isSoftwareEq && device.softEqStatus?.enhancementsDisabled && (
        <div className="soft-eq-warn" role="alert">
          <AlertTriangle size={16} aria-hidden="true" style={{ flexShrink: 0 }} />
          <span style={{ flex: 1 }}>{t(lang, 'softEqEnhancementsWarn')}</span>
          <button type="button" className="btn btn-sm" onClick={onOpenSoftEqSelector}>
            {t(lang, 'softEqOpenSelectorBtn')}
          </button>
        </div>
      )}

      {!caps && (
        <SoftEqSetupCard
          lang={lang}
          status={device.softEqStatus}
          progress={softEqProgress}
          busy={busy}
          onInstallOnline={onInstallSoftEq}
          onCancelInstall={onCancelSoftEqInstall}
          onInstallLocal={onInstallSoftEqFromFile}
          onOpenDownloadPage={onOpenSoftEqDownloadPage}
          onOpenSelector={onOpenSoftEqSelector}
          onRecheck={onRecheckSoftEq}
        />
      )}
    </>
  );
}
