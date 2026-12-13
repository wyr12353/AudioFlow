import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  AlertTriangle,
  Copy,
  Download,
  ImageDown,
  Info,
  RotateCcw,
  Save,
  Sliders,
  Upload,
  Wrench,
} from 'lucide-react';
import { t, type Lang } from '../i18n';
import {
  computeCombinedCurve,
  computeDeviationCurve,
  computeSingleBandCurve,
  freqToNormX,
  normXToFreq,
  recommendedPreampDb,
  SAMPLE_FREQS,
} from '../lib/biquad';
import type { CurveOverlayData, DriverCapabilities, FilterType, PeqBand } from '../types';
import { RangeSlider } from './RangeSlider';

interface PeqEditorProps {
  lang: Lang;
  caps: DriverCapabilities;
  enabled: boolean;
  globalGainDb: number;
  bands: PeqBand[];
  autoPreamp: boolean;
  liveRamPreview: boolean;
  dirty: boolean;
  saving: boolean;
  overlay: CurveOverlayData | null;
  targetPresetId: string;
  viewMode: 'response' | 'deviation';
  abSlot: 'A' | 'B';
  loudnessMatch: boolean;
  loudnessCompDb: number;
  onSelectTargetPreset: (presetId: string) => void;
  onChangeViewMode: (mode: 'response' | 'deviation') => void;
  onSelectAbSlot: (slot: 'A' | 'B') => void;
  onCopyAbToOther: () => void;
  onFlatBSlot: () => void;
  onToggleLoudnessMatch: (enabled: boolean) => void;
  onExportSharePng: () => void;
  onToggleEnabled: (enabled: boolean) => void;
  onToggleAutoPreamp: (auto: boolean) => void;
  onChangeGlobalGain: (db: number) => void;
  onChangeBands: (bands: PeqBand[]) => void;
  onFlat: () => void;
  onRevert: () => void;
  onSaveFlash: () => void;
  onImportAutoEq: () => void;
  onExportAutoEq: () => void;
  enhancementsDisabled?: boolean;
  onOpenSoftEqSelector?: () => void;
}

interface NumericInputProps {
  value: number;
  min: number;
  max: number;
  step: number;
  decimals: number;
  disabled?: boolean;
  ariaLabel: string;
  onCommit: (value: number) => void;
}

function formatNum(value: number, decimals: number): string {
  return decimals === 0 ? String(Math.round(value)) : String(Number(value.toFixed(decimals)));
}

/** Deferred-commit numeric input: lets users type freely (e.g. "-3.5", "500") and clamps on blur/Enter. */
function NumericInput({
  value,
  min,
  max,
  step,
  decimals,
  disabled,
  ariaLabel,
  onCommit,
}: NumericInputProps) {
  const [focused, setFocused] = useState(false);
  const [draft, setDraft] = useState(() => formatNum(value, decimals));
  // Escape must discard the edit, but blur() runs synchronously with the pre-update
  // closure, so the flag tells the ensuing commit to no-op.
  const cancelRef = useRef(false);

  const commit = (raw: string) => {
    if (cancelRef.current) {
      cancelRef.current = false;
      return;
    }
    const parsed = Number(raw.trim().replace(',', '.'));
    if (!Number.isFinite(parsed)) {
      setDraft(formatNum(value, decimals));
      return;
    }
    const clamped = Math.max(min, Math.min(max, parsed));
    const rounded = decimals === 0 ? Math.round(clamped) : Number(clamped.toFixed(decimals));
    setDraft(formatNum(rounded, decimals));
    if (Math.abs(rounded - value) > 1e-4) onCommit(rounded);
  };

  return (
    <input
      type="text"
      inputMode={decimals === 0 ? 'numeric' : 'decimal'}
      className="num-input"
      disabled={disabled}
      aria-label={ariaLabel}
      spellCheck={false}
      value={focused ? draft : formatNum(value, decimals)}
      onFocus={(e) => {
        cancelRef.current = false;
        setFocused(true);
        setDraft(formatNum(value, decimals));
        e.currentTarget.select();
      }}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={() => {
        setFocused(false);
        commit(draft);
      }}
      onKeyDown={(e) => {
        if (e.nativeEvent.isComposing) return;
        if (e.key === 'Enter') {
          e.preventDefault();
          commit(draft);
          cancelRef.current = true;
          e.currentTarget.blur();
        } else if (e.key === 'Escape') {
          e.preventDefault();
          cancelRef.current = true;
          setDraft(formatNum(value, decimals));
          e.currentTarget.blur();
        } else if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
          e.preventDefault();
          const cur = Number(draft.trim().replace(',', '.'));
          const base = Number.isFinite(cur) ? cur : value;
          const next = Math.max(min, Math.min(max, base + (e.key === 'ArrowUp' ? step : -step)));
          const rounded = decimals === 0 ? Math.round(next) : Number(next.toFixed(decimals));
          setDraft(formatNum(rounded, decimals));
          // Skip no-op commits at the clamp boundary so we don't trigger a redundant RAM preview
          if (Math.abs(rounded - value) > 1e-4) onCommit(rounded);
        }
      }}
    />
  );
}

const SVG_W = 820;
const SVG_H = 242;
const PAD_L = 44;
const PAD_R = 18;
const PAD_T = 18;
const PAD_B = 28;
const PLOT_W = SVG_W - PAD_L - PAD_R;
const PLOT_H = SVG_H - PAD_T - PAD_B;
const DB_RANGE = 12;

const GRID_FREQS = [20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000];
const GRID_DBS = [12, 6, 0, -6, -12];

function dbToY(db: number): number {
  const clamped = Math.max(-DB_RANGE, Math.min(DB_RANGE, db));
  return PAD_T + ((DB_RANGE - clamped) / (2 * DB_RANGE)) * PLOT_H;
}

function yToDb(y: number, minGain: number, maxGain: number): number {
  const norm = (y - PAD_T) / PLOT_H;
  const db = DB_RANGE - norm * (2 * DB_RANGE);
  return Math.round(Math.max(minGain, Math.min(maxGain, db)) * 4) / 4;
}

function freqToX(freq: number): number {
  return PAD_L + freqToNormX(freq) * PLOT_W;
}

function buildPath(freqs: readonly number[], dbs: number[]): string {
  return freqs
    .map((f, i) => `${i === 0 ? 'M' : 'L'}${freqToX(f).toFixed(1)},${dbToY(dbs[i]).toFixed(1)}`)
    .join(' ');
}

export function PeqEditor({
  lang,
  caps,
  enabled,
  globalGainDb,
  bands,
  autoPreamp,
  liveRamPreview,
  dirty,
  saving,
  overlay,
  targetPresetId,
  viewMode,
  abSlot,
  loudnessMatch,
  loudnessCompDb,
  onSelectTargetPreset,
  onChangeViewMode,
  onSelectAbSlot,
  onCopyAbToOther,
  onFlatBSlot,
  onToggleLoudnessMatch,
  onExportSharePng,
  onToggleEnabled,
  onToggleAutoPreamp,
  onChangeGlobalGain,
  onChangeBands,
  onFlat,
  onRevert,
  onSaveFlash,
  onImportAutoEq,
  onExportAutoEq,
  enhancementsDisabled = false,
  onOpenSoftEqSelector,
}: PeqEditorProps) {
  const [selectedIdx, setSelectedIdx] = useState<number>(0);
  const [draggingIdx, setDraggingIdx] = useState<number | null>(null);
  const draggingRef = useRef<number | null>(null);
  const svgRef = useRef<SVGSVGElement | null>(null);

  const safeSelectedIdx = selectedIdx < bands.length ? selectedIdx : 0;

  const { totalDb, maxPositiveDb } = useMemo(() => computeCombinedCurve(bands), [bands]);
  const selectedBand = bands[safeSelectedIdx] ?? bands[0];
  const draggingBand = draggingIdx !== null ? bands[draggingIdx] : null;
  const selectedCurve = useMemo(
    () => (selectedBand ? computeSingleBandCurve(selectedBand) : []),
    [selectedBand],
  );

  const deviationData = useMemo(
    () =>
      overlay ? computeDeviationCurve(totalDb, overlay.targetDb, overlay.measuredDb) : null,
    [overlay, totalDb],
  );

  const totalPath = useMemo(() => buildPath(SAMPLE_FREQS, totalDb), [totalDb]);
  const targetPath = useMemo(
    () => (overlay ? buildPath(SAMPLE_FREQS, overlay.targetDb) : ''),
    [overlay],
  );
  const rawMeasuredPath = useMemo(
    () => (overlay?.measuredDb ? buildPath(SAMPLE_FREQS, overlay.measuredDb) : ''),
    [overlay],
  );
  const eqdMeasuredPath = useMemo(
    () => (deviationData?.eqdDb ? buildPath(SAMPLE_FREQS, deviationData.eqdDb) : ''),
    [deviationData],
  );
  const deviationPath = useMemo(
    () => (deviationData ? buildPath(SAMPLE_FREQS, deviationData.deviationDb) : ''),
    [deviationData],
  );
  const showDeviation = viewMode === 'deviation' && deviationData !== null;
  const selectedAreaPath = useMemo(() => {
    if (selectedCurve.length === 0) return '';
    const line = buildPath(SAMPLE_FREQS, selectedCurve);
    const y0 = dbToY(0).toFixed(1);
    return `${line} L${freqToX(20000).toFixed(1)},${y0} L${freqToX(20).toFixed(1)},${y0} Z`;
  }, [selectedCurve]);

  const isAlreadyFlat = useMemo(
    () =>
      Math.abs(globalGainDb) < 0.01 &&
      bands.every((b) => Math.abs(b.gain) < 0.01 && b.filterType === 'PK'),
    [bands, globalGainDb],
  );

  const peqDisabled = caps.hasPeqToggle && !enabled;

  const updateBand = useCallback(
    (idx: number, patch: Partial<PeqBand>) => {
      if (peqDisabled) return;
      const next = bands.map((b, i) => (i === idx ? { ...b, ...patch } : b));
      onChangeBands(next);
    },
    [bands, onChangeBands, peqDisabled],
  );

  const maxQ = caps.peqQMax ?? 16;

  // Keep latest bands/updateBand in a ref so the native non-passive wheel listener never re-binds
  const wheelCtxRef = useRef({ bands, updateBand, maxQ, peqDisabled });
  wheelCtxRef.current = { bands, updateBand, maxQ, peqDisabled };

  useEffect(() => {
    const svg = svgRef.current;
    if (!svg) return;
    const onWheel = (e: WheelEvent) => {
      const { bands: curBands, updateBand: applyUpdate, maxQ: qLimit, peqDisabled: locked } = wheelCtxRef.current;
      if (locked) return;
      const nodeEl = (e.target as Element | null)?.closest<SVGGElement>('[data-band-idx]');
      if (!nodeEl) return;
      const idx = Number(nodeEl.dataset.bandIdx);
      const b = curBands[idx];
      if (!Number.isInteger(idx) || !b) return;
      e.preventDefault();
      const delta = e.deltaY < 0 ? 0.1 : -0.1;
      const nextQ = Math.round(Math.max(0.1, Math.min(qLimit, b.q + delta)) * 100) / 100;
      applyUpdate(idx, { q: nextQ });
    };
    svg.addEventListener('wheel', onWheel, { passive: false });
    return () => svg.removeEventListener('wheel', onWheel);
  }, []);

  const endDrag = () => {
    draggingRef.current = null;
    setDraggingIdx(null);
  };

  useEffect(() => {
    if (peqDisabled) endDrag();
  }, [peqDisabled]);

  const handleSvgPointerMove = (e: React.PointerEvent<SVGSVGElement>) => {
    if (peqDisabled) return;
    const idx = draggingRef.current;
    if (idx === null || !svgRef.current) return;
    const rect = svgRef.current.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return;
    const xSvg = ((e.clientX - rect.left) / rect.width) * SVG_W;
    const ySvg = ((e.clientY - rect.top) / rect.height) * SVG_H;

    const normX = (xSvg - PAD_L) / PLOT_W;
    const freq = normXToFreq(normX);
    const gain = yToDb(ySvg, caps.peqGainMin, caps.peqGainMax);
    const b = bands[idx];
    if (!b) return;
    updateBand(idx, {
      enabled: true,
      freq,
      gain: b.filterType === 'LP' || b.filterType === 'HP' ? 0 : gain,
    });
  };

  const suggestedPreamp = recommendedPreampDb(maxPositiveDb);

  return (
    <section className="card">
      <div className="peq-toolbar">
        <div className="peq-toolbar-group">
          <h2 className="card-title">
            <Sliders size={16} />
            <span>{t(lang, 'peqTitle')}</span>
          </h2>
          {caps.hasPeqToggle && (
            <label className="toggle-label">
              <input
                type="checkbox"
                role="switch"
                className="af-switch"
                checked={enabled}
                onChange={(e) => onToggleEnabled(e.target.checked)}
              />
              <span>{t(lang, 'peqEnabled')}</span>
            </label>
          )}
          <span className={`badge ${dirty ? 'badge-warn' : 'badge-ok'}`}>
            {dirty && <span className="dirty-dot" />}
            <span>
              {dirty
                ? liveRamPreview
                  ? caps.isSoftwareEq
                    ? t(lang, 'unsavedSoftEqLive')
                    : t(lang, 'unsavedRam')
                  : t(lang, 'unsavedPeq')
                : caps.isSoftwareEq
                  ? t(lang, 'savedSoftEq')
                  : t(lang, 'savedFlash')}
            </span>
          </span>
        </div>

        <div className="peq-toolbar-group">
          <button type="button" className="btn btn-sm" disabled={peqDisabled || saving} onClick={onImportAutoEq}>
            <Upload size={14} />
            <span>{t(lang, 'importAutoEq')}</span>
          </button>
          <button type="button" className="btn btn-sm" onClick={onExportAutoEq}>
            <Download size={14} />
            <span>{t(lang, 'exportAutoEq')}</span>
          </button>
          <button type="button" className="btn btn-sm" onClick={onExportSharePng}>
            <ImageDown size={14} />
            <span>{t(lang, 'sharePngBtn')}</span>
          </button>
          <button
            type="button"
            className="btn btn-sm"
            disabled={peqDisabled || (!caps.writeOnly && isAlreadyFlat) || saving}
            onClick={onFlat}
          >
            {t(lang, 'flat')}
          </button>
          {!caps.writeOnly && (
            <button type="button" className="btn btn-sm" disabled={peqDisabled || !dirty || saving} onClick={onRevert}>
              <RotateCcw size={14} />
              <span>{t(lang, 'revert')}</span>
            </button>
          )}
          <button
            type="button"
            className={`btn btn-sm ${(dirty || caps.writeOnly) && !peqDisabled ? 'btn-primary' : ''}`}
            disabled={peqDisabled || (!dirty && !caps.writeOnly) || saving}
            onClick={onSaveFlash}
          >
            <Save size={14} />
            <span>{caps.isSoftwareEq ? t(lang, 'saveSoftEq') : t(lang, 'saveToFlash')}</span>
          </button>
        </div>
      </div>

      {caps.writeOnly && (
        <div className="soft-eq-notice">
          <div className="soft-eq-notice-text">
            <Info size={14} aria-hidden="true" />
            <span>{t(lang, 'writeOnlyEqHint')}</span>
          </div>
        </div>
      )}

      {caps.isSoftwareEq && (
        <div className="soft-eq-notice">
          <div className="soft-eq-notice-text">
            <Info size={14} aria-hidden="true" />
            <span>{t(lang, 'softEqSharedHint')}</span>
          </div>
          {onOpenSoftEqSelector && (
            <button type="button" className="btn btn-sm" onClick={onOpenSoftEqSelector}>
              <Wrench size={13} aria-hidden="true" />
              <span>{t(lang, 'openDeviceSelector')}</span>
            </button>
          )}
        </div>
      )}

      {caps.isSoftwareEq && enhancementsDisabled && (
        <div className="soft-eq-warn" role="alert">
          <AlertTriangle size={15} aria-hidden="true" />
          <span>{t(lang, 'softEqEnhancementsWarn')}</span>
        </div>
      )}

      <div
        className={`peq-body ${peqDisabled ? 'is-disabled' : ''}`}
        inert={peqDisabled || undefined}
        aria-disabled={peqDisabled || undefined}
      >
      {caps.hasGlobalGain && (
        <div className="peq-preamp-bar">
          <div
            className={`peq-preamp-manual ${autoPreamp ? 'is-locked' : ''}`}
            title={autoPreamp ? t(lang, 'preampLockedHint') : undefined}
          >
            <label htmlFor="af-preamp-slider" style={{ fontSize: 13.5, fontWeight: 500, lineHeight: 1 }}>
              {t(lang, 'preamp')}
            </label>
            <div className="peq-preamp-slider">
              <RangeSlider
                id="af-preamp-slider"
                min={-12}
                max={12}
                step={0.5}
                value={globalGainDb}
                disabled={autoPreamp}
                valueText={`${globalGainDb.toFixed(1)} dB`}
                onChange={onChangeGlobalGain}
              />
            </div>
            <span className="mono" style={{ fontSize: 13.5, minWidth: 62, lineHeight: 1 }}>
              {globalGainDb > 0 ? `+${globalGainDb.toFixed(1)}` : globalGainDb.toFixed(1)} dB
            </span>
          </div>
          <label className="toggle-label">
            <input
              type="checkbox"
              role="switch"
              className="af-switch"
              checked={autoPreamp}
              onChange={(e) => onToggleAutoPreamp(e.target.checked)}
            />
            <span>{t(lang, 'autoPreamp')}</span>
          </label>
          <span
            className="mono"
            style={{
              marginLeft: 'auto',
              fontSize: 12.5,
              lineHeight: 1,
              color: maxPositiveDb + globalGainDb > 0.1 ? 'var(--warn)' : 'var(--text-secondary)',
            }}
          >
            {t(lang, 'peak')}: +{maxPositiveDb.toFixed(1)} dB
            {!autoPreamp && suggestedPreamp < globalGainDb ? ` (→ ${suggestedPreamp} dB)` : ''}
          </span>
        </div>
      )}

      {/* A/B Compare + Loudness Match + Target Overlay / Deviation bar */}
      <div className="peq-tools-bar">
        <div className="peq-tools-group">
          <span className="peq-tools-label">{t(lang, 'abCompareLabel')}</span>
          <div className="peq-mini-seg" role="group" aria-label={t(lang, 'abCompareLabel')}>
            <button
              type="button"
              className={abSlot === 'A' ? 'active' : ''}
              aria-pressed={abSlot === 'A'}
              onClick={() => onSelectAbSlot('A')}
            >
              A
            </button>
            <button
              type="button"
              className={abSlot === 'B' ? 'active' : ''}
              aria-pressed={abSlot === 'B'}
              onClick={() => onSelectAbSlot('B')}
            >
              B
            </button>
          </div>
          <button
            type="button"
            className="btn btn-sm btn-ghost-subtle"
            title={t(lang, 'abCopyToOther')}
            onClick={onCopyAbToOther}
          >
            <Copy size={12} />
            <span>{abSlot === 'A' ? 'A→B' : 'B→A'}</span>
          </button>
          <button type="button" className="btn btn-sm btn-ghost-subtle" onClick={onFlatBSlot}>
            {t(lang, 'abLoadFlatB')}
          </button>
          <label className="toggle-label peq-tools-toggle">
            <input
              type="checkbox"
              role="switch"
              className="af-switch"
              checked={loudnessMatch}
              onChange={(e) => onToggleLoudnessMatch(e.target.checked)}
            />
            <span>{t(lang, 'loudnessMatch')}</span>
          </label>
          {loudnessMatch && Math.abs(loudnessCompDb) >= 0.05 && (
            <span className="peq-comp-pill mono">
              {t(lang, 'loudnessOffsetPrefix')} {loudnessCompDb > 0 ? `+${loudnessCompDb.toFixed(1)}` : loudnessCompDb.toFixed(1)} dB
            </span>
          )}
        </div>

        <div className="peq-tools-group">
          <select
            className="af-select af-select-compact"
            aria-label={t(lang, 'autoFitTargetLabel')}
            value={targetPresetId}
            onChange={(e) => onSelectTargetPreset(e.target.value)}
          >
            <option value="none">{t(lang, 'targetNone')}</option>
            <option value="harman_ie_2019">{t(lang, 'targetHarmanIe')}</option>
            <option value="harman_oe_2018">{t(lang, 'targetHarmanOe')}</option>
            <option value="ief_neutral_2023">{t(lang, 'targetIefNeutral')}</option>
            <option value="flat">{t(lang, 'targetFlat')}</option>
            {targetPresetId === 'custom' && overlay && (
              <option value="custom">
                {overlay.measuredLabel
                  ? `${overlay.measuredLabel} → ${overlay.targetLabel}`
                  : `${t(lang, 'targetCustomLoaded')} (${overlay.targetLabel})`}
              </option>
            )}
          </select>

          {overlay && (
            <>
              <div className="peq-mini-seg" role="group">
                <button
                  type="button"
                  className={viewMode === 'response' ? 'active' : ''}
                  aria-pressed={viewMode === 'response'}
                  onClick={() => onChangeViewMode('response')}
                >
                  {t(lang, 'chartViewResponse')}
                </button>
                <button
                  type="button"
                  className={viewMode === 'deviation' ? 'active' : ''}
                  aria-pressed={viewMode === 'deviation'}
                  onClick={() => onChangeViewMode('deviation')}
                >
                  {t(lang, 'chartViewDeviation')}
                </button>
              </div>
              {deviationData && (
                <span className="peq-rmse-pill mono">
                  RMSE {deviationData.rmseDb.toFixed(2)} dB
                </span>
              )}
            </>
          )}
        </div>
      </div>

      <div className="peq-svg-wrap">
        {draggingBand && (
          <div className="peq-drag-hud mono" aria-live="off">
            <span>#{draggingBand.index + 1}</span>
            <span>{draggingBand.filterType}</span>
            <span>{Math.round(draggingBand.freq)} Hz</span>
            <span>
              {draggingBand.gain > 0 ? `+${draggingBand.gain.toFixed(2)}` : draggingBand.gain.toFixed(2)} dB
            </span>
            <span>Q {draggingBand.q.toFixed(2)}</span>
          </div>
        )}

        <svg
          ref={svgRef}
          className="peq-svg"
          viewBox={`0 0 ${SVG_W} ${SVG_H}`}
          onPointerMove={handleSvgPointerMove}
          onPointerUp={endDrag}
          onPointerCancel={endDrag}
          onPointerLeave={endDrag}
        >
          {/* Vertical log-frequency grid */}
          {GRID_FREQS.map((f) => {
            const x = freqToX(f);
            const label = f >= 1000 ? `${f / 1000}k` : String(f);
            return (
              <g key={f}>
                <line
                  x1={x}
                  y1={PAD_T}
                  x2={x}
                  y2={SVG_H - PAD_B}
                  stroke="var(--border-subtle)"
                  strokeWidth={1}
                />
                <text
                  x={x}
                  y={SVG_H - 9}
                  textAnchor="middle"
                  fill="var(--text-muted)"
                  fontSize="11.5"
                  className="mono"
                >
                  {label}
                </text>
              </g>
            );
          })}

          {/* Horizontal dB grid */}
          {GRID_DBS.map((db) => {
            const y = dbToY(db);
            return (
              <g key={db}>
                <line
                  x1={PAD_L}
                  y1={y}
                  x2={SVG_W - PAD_R}
                  y2={y}
                  stroke={db === 0 ? 'var(--border-strong)' : 'var(--border-subtle)'}
                  strokeWidth={db === 0 ? 1.25 : 1}
                  strokeDasharray={db === 0 ? undefined : '3 3'}
                />
                <text
                  x={PAD_L - 8}
                  y={y}
                  dominantBaseline="central"
                  textAnchor="end"
                  fill="var(--text-muted)"
                  fontSize="11.5"
                  className="mono"
                >
                  {db > 0 ? `+${db}` : db}
                </text>
              </g>
            );
          })}

          {/* Response view vs Deviation view curves */}
          {showDeviation ? (
            <>
              {/* ±1 dB tolerance band around 0 dB */}
              <rect
                x={PAD_L}
                y={dbToY(1)}
                width={PLOT_W}
                height={dbToY(-1) - dbToY(1)}
                fill="var(--ok-soft)"
                opacity={0.7}
              />
              <path
                d={deviationPath}
                fill="none"
                stroke="var(--ok)"
                strokeWidth={2.4}
                strokeLinejoin="round"
                strokeLinecap="round"
              />
            </>
          ) : (
            <>
              {/* Selected band subtle fill */}
              {selectedAreaPath && <path d={selectedAreaPath} fill="var(--accent-fill)" />}

              {/* Optional raw measured FR curve */}
              {rawMeasuredPath && (
                <path
                  d={rawMeasuredPath}
                  fill="none"
                  stroke="var(--text-muted)"
                  strokeWidth={1.5}
                  strokeDasharray="5 4"
                  opacity={0.85}
                />
              )}

              {/* Optional target curve */}
              {targetPath && (
                <path
                  d={targetPath}
                  fill="none"
                  stroke="var(--warn)"
                  strokeWidth={1.7}
                  strokeDasharray="6 4"
                />
              )}

              {/* Optional EQ'd measured FR curve */}
              {eqdMeasuredPath && (
                <path
                  d={eqdMeasuredPath}
                  fill="none"
                  stroke="var(--ok)"
                  strokeWidth={2.1}
                  strokeLinejoin="round"
                  strokeLinecap="round"
                />
              )}

              {/* Combined EQ response curve */}
              <path
                d={totalPath}
                fill="none"
                stroke="var(--accent)"
                strokeWidth={2.2}
                strokeLinejoin="round"
                strokeLinecap="round"
              />
            </>
          )}

          {/* Interactive band control nodes */}
          {!showDeviation && bands.map((b, idx) => {
            const cx = freqToX(b.freq);
            const cy = dbToY(b.filterType === 'LP' || b.filterType === 'HP' ? 0 : b.gain);
            const isSel = idx === safeSelectedIdx;
            return (
              <g
                key={b.index}
                data-band-idx={idx}
                style={{ cursor: peqDisabled ? 'default' : draggingIdx === idx ? 'grabbing' : 'grab' }}
                onPointerDown={(e) => {
                  if (peqDisabled) return;
                  e.currentTarget.setPointerCapture(e.pointerId);
                  setSelectedIdx(idx);
                  draggingRef.current = idx;
                  setDraggingIdx(idx);
                }}
                onDoubleClick={() => updateBand(idx, { gain: 0 })}
              >
                <circle
                  cx={cx}
                  cy={cy}
                  r={isSel ? 13 : 11}
                  fill={isSel ? 'var(--accent)' : 'var(--bg-surface)'}
                  stroke={b.enabled ? 'var(--accent)' : 'var(--border-strong)'}
                  strokeWidth={isSel ? 2.2 : 1.6}
                  opacity={b.enabled ? 1 : 0.55}
                />
                <text
                  x={cx}
                  y={cy}
                  dy="0.5px"
                  dominantBaseline="central"
                  textAnchor="middle"
                  fontSize="11"
                  fontWeight={600}
                  className="mono"
                  fill={isSel ? 'var(--accent-contrast)' : 'var(--text-primary)'}
                  pointerEvents="none"
                >
                  {idx + 1}
                </text>
              </g>
            );
          })}
        </svg>
        <div className="peq-svg-footer">
          <div className="peq-legend">
            {showDeviation ? (
              <span className="peq-legend-item">
                <i className="swatch swatch-ok" />
                <span>{t(lang, 'legendDeviation')}</span>
              </span>
            ) : (
              <>
                <span className="peq-legend-item">
                  <i className="swatch swatch-accent" />
                  <span>{t(lang, 'legendEq')}</span>
                </span>
                {overlay && (
                  <span className="peq-legend-item">
                    <i className="swatch swatch-warn dashed" />
                    <span>{overlay.targetLabel}</span>
                  </span>
                )}
                {overlay?.measuredDb && (
                  <>
                    <span className="peq-legend-item">
                      <i className="swatch swatch-muted dashed" />
                      <span>{overlay.measuredLabel ?? t(lang, 'legendRaw')}</span>
                    </span>
                    <span className="peq-legend-item">
                      <i className="swatch swatch-ok" />
                      <span>{t(lang, 'legendEqd')}</span>
                    </span>
                  </>
                )}
              </>
            )}
          </div>
          <div className="peq-svg-hint">{t(lang, 'dragHint')}</div>
        </div>
      </div>

      {/* Precision band table */}
      <table className="peq-bands-table">
        <thead>
          <tr>
            <th className="col-center" style={{ width: 64 }}>{t(lang, 'band')}</th>
            <th className="col-center" style={{ width: 64 }}>{t(lang, 'enable')}</th>
            <th style={{ width: 112 }}>{t(lang, 'type')}</th>
            <th className="col-right">{t(lang, 'freq')}</th>
            <th className="col-right">{t(lang, 'gain')}</th>
            <th className="col-right">{t(lang, 'qFactor')}</th>
          </tr>
        </thead>
        <tbody>
          {bands.map((b, idx) => (
            <tr
              key={b.index}
              className={`${idx === safeSelectedIdx ? 'selected-band' : ''} ${!b.enabled ? 'disabled-band' : ''}`}
              onClick={() => setSelectedIdx(idx)}
            >
              <td className="col-center">
                <span
                  className="band-index-pill mono"
                  style={{ cursor: 'pointer' }}
                  onDoubleClick={() => updateBand(idx, { gain: 0 })}
                >
                  {idx + 1}
                </span>
              </td>
              <td className="col-center">
                <input
                  type="checkbox"
                  className="af-checkbox"
                  checked={b.enabled}
                  aria-label={`Band ${idx + 1}`}
                  onChange={(e) => updateBand(idx, { enabled: e.target.checked })}
                />
              </td>
              <td>
                <select
                  name={`band-${idx}-type`}
                  aria-label={`Band ${idx + 1} ${t(lang, 'type')}`}
                  className="af-select af-select-compact mono"
                  value={b.filterType}
                  onChange={(e) => {
                    const ft = e.target.value as FilterType;
                    updateBand(idx, {
                      filterType: ft,
                      gain: ft === 'LP' || ft === 'HP' ? 0 : b.gain,
                    });
                  }}
                >
                  {caps.filterTypes.map((ft) => (
                    <option key={ft} value={ft}>
                      {ft}
                    </option>
                  ))}
                </select>
              </td>
              <td className="col-right">
                <NumericInput
                  value={b.freq}
                  min={20}
                  max={20000}
                  step={10}
                  decimals={0}
                  ariaLabel={`Band ${idx + 1} ${t(lang, 'freq')}`}
                  onCommit={(freq) => updateBand(idx, { freq })}
                />
              </td>
              <td className="col-right">
                <NumericInput
                  value={b.gain}
                  min={caps.peqGainMin}
                  max={caps.peqGainMax}
                  step={0.25}
                  decimals={2}
                  disabled={b.filterType === 'LP' || b.filterType === 'HP'}
                  ariaLabel={`Band ${idx + 1} ${t(lang, 'gain')}`}
                  onCommit={(gain) => updateBand(idx, { gain })}
                />
              </td>
              <td className="col-right">
                <NumericInput
                  value={b.q}
                  min={0.1}
                  max={maxQ}
                  step={0.05}
                  decimals={2}
                  ariaLabel={`Band ${idx + 1} ${t(lang, 'qFactor')}`}
                  onCommit={(q) => updateBand(idx, { q })}
                />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      </div>
    </section>
  );
}
