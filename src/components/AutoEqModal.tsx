import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import {
  Check,
  Copy,
  Download,
  FileText,
  Globe,
  RefreshCw,
  Search,
  Sparkles,
  Upload,
} from 'lucide-react';
import { t, type Lang } from '../i18n';
import { ipc } from '../lib/ipc';
import type {
  AutoEqIndexEntry,
  AutoEqSyncResult,
  DriverCapabilities,
  EqFitResult,
} from '../types';
import { Modal } from './Modal';
import { ScrollArea } from './ScrollArea';

interface AutoEqModalProps {
  lang: Lang;
  mode: 'import' | 'export' | null;
  initialText: string;
  caps: DriverCapabilities | null;
  onClose: () => void;
  onImportText: (text: string) => Promise<boolean>;
  onImportFromFile: () => void;
  onExportToFile: () => void;
  onApplyOnlineEntry: (entry: AutoEqIndexEntry) => Promise<boolean>;
  onApplyFitResult: (fit: EqFitResult) => void;
  onNotify: (msg: string) => void;
}

type ImportTab = 'online' | 'paste' | 'fit';

export function AutoEqModal({
  lang,
  mode,
  initialText,
  caps,
  onClose,
  onImportText,
  onImportFromFile,
  onExportToFile,
  onApplyOnlineEntry,
  onApplyFitResult,
  onNotify,
}: AutoEqModalProps) {
  const idPrefix = useId();
  const [activeTab, setActiveTab] = useState<ImportTab>('online');
  const [text, setText] = useState('');
  const [copied, setCopied] = useState(false);
  const copiedTimerRef = useRef<number | null>(null);

  // Online AutoEQ library state
  const [query, setQuery] = useState('');
  const queryRef = useRef('');
  const searchSeqRef = useRef(0);
  queryRef.current = query;
  const [results, setResults] = useState<AutoEqIndexEntry[]>([]);
  const [syncInfo, setSyncInfo] = useState<AutoEqSyncResult | null>(null);
  const [syncing, setSyncing] = useState(false);
  const [syncError, setSyncError] = useState<string | null>(null);
  const [applyingPath, setApplyingPath] = useState<string | null>(null);
  const [importingText, setImportingText] = useState(false);
  const lastModeRef = useRef<'import' | 'export'>('import');
  if (mode !== null) {
    lastModeRef.current = mode;
  }
  const displayMode = mode ?? lastModeRef.current;

  // Auto-Fit FR state
  const [measuredCsv, setMeasuredCsv] = useState('');
  const [measuredLabel, setMeasuredLabel] = useState('');
  const [targetPreset, setTargetPreset] = useState('harman_ie_2019');
  const [customTargetCsv, setCustomTargetCsv] = useState('');
  const [customTargetLabel, setCustomTargetLabel] = useState('');
  const [fitMaxHz, setFitMaxHz] = useState(10000);
  const [fitting, setFitting] = useState(false);
  const [fitError, setFitError] = useState<string | null>(null);
  const [fitResult, setFitResult] = useState<EqFitResult | null>(null);
  const fitSeqRef = useRef(0);
  const skipNextSearchRef = useRef(false);
  const tablistRef = useRef<HTMLDivElement | null>(null);
  const [indicator, setIndicator] = useState<{ left: number; width: number; ready: boolean; animated: boolean }>({
    left: 0,
    width: 0,
    ready: false,
    animated: false,
  });
  const indicatorReadyRef = useRef(false);

  const measureTabIndicator = useCallback((animate: boolean) => {
    const list = tablistRef.current;
    if (!list) return;
    const activeEl = list.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]');
    if (!activeEl) return;
    const width = Math.max(0, activeEl.offsetWidth - 16);
    if (width === 0) return;
    const left = activeEl.offsetLeft + 8;
    const shouldAnimate = animate && indicatorReadyRef.current;
    indicatorReadyRef.current = true;
    setIndicator((prev) =>
      prev.left === left && prev.width === width && prev.ready
        ? prev
        : { left, width, ready: true, animated: shouldAnimate },
    );
  }, []);

  useEffect(() => {
    if (mode !== 'import') {
      indicatorReadyRef.current = false;
      setIndicator((prev) => (prev.ready ? { ...prev, ready: false, animated: false } : prev));
    }
  }, [mode]);

  useLayoutEffect(() => {
    if (mode !== 'import') return;
    measureTabIndicator(true);
    const raf = indicatorReadyRef.current
      ? 0
      : requestAnimationFrame(() => measureTabIndicator(false));
    const list = tablistRef.current;
    if (!list || typeof ResizeObserver === 'undefined') {
      return () => {
        if (raf) cancelAnimationFrame(raf);
      };
    }
    const ro = new ResizeObserver(() => measureTabIndicator(false));
    ro.observe(list);
    return () => {
      if (raf) cancelAnimationFrame(raf);
      ro.disconnect();
    };
  }, [mode, activeTab, lang, measureTabIndicator]);

  // Invalidate stale Auto-Fit result whenever target device capabilities change
  useEffect(() => {
    fitSeqRef.current++;
    setFitResult(null);
    setFitError(null);
  }, [caps?.driverId, caps?.peqBands, caps?.peqGainMin, caps?.peqGainMax, caps?.peqQMax]);

  const runSearch = useCallback(async (q: string) => {
    const seq = ++searchSeqRef.current;
    try {
      const items = await ipc.searchAutoEqIndex(q, 50);
      if (seq === searchSeqRef.current) setResults(items);
    } catch {
      if (seq === searchSeqRef.current) setResults([]);
    }
  }, []);

  const syncOnlineIndex = useCallback(
    async (force: boolean) => {
      setSyncing(true);
      setSyncError(null);
      try {
        const res = await ipc.syncAutoEqIndex(force);
        setSyncInfo(res);
        await runSearch(queryRef.current);
        if (force) {
          onNotify(res.updated ? t(lang, 'toastAutoEqSynced') : t(lang, 'toastAutoEqUpToDate'));
        }
      } catch (e) {
        setSyncError(String(e));
      } finally {
        setSyncing(false);
      }
    },
    [lang, onNotify, runSearch],
  );

  useEffect(() => {
    if (!mode) {
      setApplyingPath(null);
      setImportingText(false);
      return;
    }
    setText(mode === 'export' ? initialText : '');
    setCopied(false);
    if (mode === 'import') {
      setFitError(null);
      setSyncError(null);
      skipNextSearchRef.current = true;
      // Load cached index immediately (or sync once if empty / stale > 7 days)
      syncOnlineIndex(false);
    }
  }, [mode, initialText]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    if (mode !== 'import' || activeTab !== 'online') return;
    if (skipNextSearchRef.current) {
      skipNextSearchRef.current = false;
      return;
    }
    const timer = window.setTimeout(() => {
      runSearch(query);
    }, 80);
    return () => window.clearTimeout(timer);
  }, [mode, activeTab, query, runSearch]);

  useEffect(
    () => () => {
      if (copiedTimerRef.current !== null) window.clearTimeout(copiedTimerRef.current);
    },
    [],
  );

  const handleCopy = async () => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      if (copiedTimerRef.current !== null) window.clearTimeout(copiedTimerRef.current);
      copiedTimerRef.current = window.setTimeout(() => {
        copiedTimerRef.current = null;
        setCopied(false);
      }, 1800);
    } catch {
      // ignore clipboard errors
    }
  };

  const handlePickFrFile = async (kind: 'measured' | 'target') => {
    try {
      const selected = await openDialog({
        multiple: false,
        filters: [{ name: 'Frequency Response (CSV / TXT)', extensions: ['csv', 'txt'] }],
      });
      if (!selected || Array.isArray(selected)) return;
      const content = await ipc.readTextFile(selected);
      const baseName = selected.split(/[\\/]/).pop()?.replace(/\.(csv|txt)$/i, '') ?? '';
      if (kind === 'measured') {
        setMeasuredCsv(content);
        if (baseName) setMeasuredLabel(baseName);
        setFitResult(null);
      } else {
        setCustomTargetCsv(content);
        if (baseName) setCustomTargetLabel(baseName);
        setFitResult(null);
      }
    } catch (e) {
      setFitError(String(e));
    }
  };

  const handleRunAutoFit = async () => {
    if (!caps || !measuredCsv.trim()) return;
    const seq = ++fitSeqRef.current;
    setFitting(true);
    setFitError(null);
    try {
      const allowShelves =
        caps.filterTypes.includes('LSQ') || caps.filterTypes.includes('HSQ');
      const res = await ipc.fitPeqFromFr({
          measuredCsv,
          measuredLabel: measuredLabel.trim() || null,
          targetPreset,
          targetCsv: targetPreset === 'custom' ? customTargetCsv : null,
          targetLabel: targetPreset === 'custom' ? customTargetLabel.trim() || null : null,
          maxBands: caps.peqBands,
          gainMin: caps.peqGainMin,
          gainMax: caps.peqGainMax,
          qMax: caps.peqQMax ?? 10.0,
          allowShelves,
          fitMinHz: 20,
          fitMaxHz,
      });
      if (seq === fitSeqRef.current) setFitResult(res);
    } catch (e) {
      if (seq === fitSeqRef.current) {
        setFitError(String(e));
        setFitResult(null);
      }
    } finally {
      if (seq === fitSeqRef.current) setFitting(false);
    }
  };

  const tabIdOnline = `${idPrefix}-tab-online`;
  const tabIdPaste = `${idPrefix}-tab-paste`;
  const tabIdFit = `${idPrefix}-tab-fit`;

  return (
    <Modal
      lang={lang}
      open={mode !== null}
      title={displayMode === 'export' ? t(lang, 'exportAutoEqTitle') : t(lang, 'importAutoEqTitle')}
      icon={displayMode === 'export' ? <Upload size={16} /> : <Download size={16} />}
      size="wide"
      onClose={onClose}
    >
      {displayMode === 'import' ? (
        <>
          {/* Accessible tablist following modern-web-guidance `tabs` pattern */}
          <div
            ref={tablistRef}
            className="af-tablist"
            role="tablist"
            aria-label={t(lang, 'importAutoEqTitle')}
            {...({ focusgroup: 'tablist nomemory' } as Record<string, string>)}
          >
            <button
              type="button"
              id={tabIdOnline}
              role="tab"
              className="af-tab"
              aria-selected={activeTab === 'online'}
              {...(activeTab === 'online' ? ({ focusgroupstart: '' } as Record<string, string>) : {})}
              onClick={() => setActiveTab('online')}
            >
              <Globe size={14} aria-hidden="true" />
              <span>{t(lang, 'autoEqTabOnline')}</span>
            </button>
            <button
              type="button"
              id={tabIdPaste}
              role="tab"
              className="af-tab"
              aria-selected={activeTab === 'paste'}
              {...(activeTab === 'paste' ? ({ focusgroupstart: '' } as Record<string, string>) : {})}
              onClick={() => setActiveTab('paste')}
            >
              <FileText size={14} aria-hidden="true" />
              <span>{t(lang, 'autoEqTabPaste')}</span>
            </button>
            <button
              type="button"
              id={tabIdFit}
              role="tab"
              className="af-tab"
              aria-selected={activeTab === 'fit'}
              {...(activeTab === 'fit' ? ({ focusgroupstart: '' } as Record<string, string>) : {})}
              onClick={() => setActiveTab('fit')}
            >
              <Sparkles size={14} aria-hidden="true" />
              <span>{t(lang, 'autoEqTabFit')}</span>
            </button>
            {indicator.ready && (
              <span
                className={`af-tab-indicator${indicator.animated ? ' is-animated' : ''}`}
                style={{
                  transform: `translateX(${indicator.left}px)`,
                  width: `${indicator.width}px`,
                }}
                aria-hidden="true"
              />
            )}
          </div>

          {/* Tab Panel 1: Online AutoEQ Library */}
          <div role="tabpanel" aria-labelledby={tabIdOnline} hidden={activeTab !== 'online'}>
            <div className="dialog-body autoeq-tabpanel-body autoeq-online-body">
              <div className="autoeq-search-row">
                <div className="autoeq-search-wrap">
                  <Search size={14} className="autoeq-search-icon" aria-hidden="true" />
                  <input
                    type="search"
                    className="text-input autoeq-search-input"
                    placeholder={t(lang, 'autoEqSearchPlaceholder')}
                    value={query}
                    onChange={(e) => setQuery(e.target.value)}
                  />
                </div>
                <button
                  type="button"
                  className="btn btn-sm"
                  disabled={syncing}
                  onClick={() => syncOnlineIndex(true)}
                >
                  <RefreshCw size={13} className={syncing ? 'is-spinning' : ''} />
                  <span>{syncing ? t(lang, 'autoEqSyncing') : t(lang, 'autoEqSyncBtn')}</span>
                </button>
              </div>

              <div className="autoeq-meta-row">
                <span>
                  {syncInfo && syncInfo.count > 0
                    ? `${t(lang, 'autoEqCacheCount')}: ${syncInfo.count.toLocaleString()}`
                    : t(lang, 'autoEqNoCache')}
                </span>
                {syncError && <span className="autoeq-err-text">{syncError}</span>}
              </div>

              <ScrollArea className="autoeq-results-list">
                {results.length === 0 ? (
                  <div className="autoeq-empty">
                    {syncing ? t(lang, 'autoEqSyncing') : t(lang, 'autoEqNoMatches')}
                  </div>
                ) : (
                  results.map((entry) => {
                    const isBusy = applyingPath === entry.relPath;
                    return (
                      <div key={entry.relPath} className="autoeq-result-row">
                        <div className="autoeq-result-info">
                          <div className="autoeq-result-name">{entry.name}</div>
                          <div className="autoeq-result-sub">
                            <span className="autoeq-ff-tag">{entry.formFactor}</span>
                            <span>{entry.source}</span>
                          </div>
                        </div>
                        <button
                          type="button"
                          className="btn btn-sm btn-primary"
                          disabled={applyingPath !== null}
                          onClick={async () => {
                            setApplyingPath(entry.relPath);
                            try {
                              const ok = await onApplyOnlineEntry(entry);
                              if (ok) onClose();
                            } finally {
                              setApplyingPath(null);
                            }
                          }}
                        >
                          {isBusy ? t(lang, 'autoEqFetching') : t(lang, 'autoEqApply')}
                        </button>
                      </div>
                    );
                  })
                )}
              </ScrollArea>
            </div>

            <div className="dialog-footer">
              <button type="button" className="btn" onClick={onClose}>
                {t(lang, 'close')}
              </button>
            </div>
          </div>

          {/* Tab Panel 2: Paste / Local File */}
          <div role="tabpanel" aria-labelledby={tabIdPaste} hidden={activeTab !== 'paste'}>
            <div className="dialog-body autoeq-tabpanel-body autoeq-paste-body">
              <div className="setting-desc" style={{ marginTop: 0 }}>
                {t(lang, 'importAutoEqHint')}
              </div>
              <textarea
                name="autoeq-text"
                className="af-textarea mono"
                rows={10}
                spellCheck={false}
                placeholder={
                  'Preamp: -4.2 dB\nFilter 1: ON LSC Fc 105 Hz Gain 4.0 dB Q 0.71\nFilter 2: ON PK Fc 1000 Hz Gain -2.0 dB Q 1.50'
                }
                value={text}
                onChange={(e) => setText(e.target.value)}
              />
            </div>

            <div className="dialog-footer dialog-footer-split">
              <button
                type="button"
                className="btn"
                onClick={() => {
                  onClose();
                  onImportFromFile();
                }}
              >
                <FileText size={14} />
                <span>{t(lang, 'chooseTxtFile')}</span>
              </button>
              <div className="dialog-footer-actions">
                <button type="button" className="btn" onClick={onClose}>
                  {t(lang, 'cancel')}
                </button>
                <button
                  type="button"
                  className="btn btn-primary"
                  disabled={!text.trim() || importingText}
                  onClick={async () => {
                    if (importingText) return;
                    setImportingText(true);
                    try {
                      const ok = await onImportText(text);
                      if (ok) onClose();
                    } finally {
                      setImportingText(false);
                    }
                  }}
                >
                  <Download size={14} />
                  <span>{t(lang, 'applyImport')}</span>
                </button>
              </div>
            </div>
          </div>

          {/* Tab Panel 3: Auto-Fit from Measured FR CSV/TXT */}
          <div role="tabpanel" aria-labelledby={tabIdFit} hidden={activeTab !== 'fit'}>
            <ScrollArea
              className="autoeq-tabpanel-body autoeq-fit-scroll"
              viewportClassName="autofit-body"
            >
              <div className="autofit-row-head">
                <span className="setting-title">{t(lang, 'autoFitMeasuredLabel')}</span>
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() => handlePickFrFile('measured')}
                >
                  <FileText size={13} />
                  <span>{t(lang, 'autoFitLoadCsv')}</span>
                </button>
              </div>
              <textarea
                className="af-textarea mono"
                rows={4}
                spellCheck={false}
                placeholder={'frequency,raw\n20.0,82.1\n50.0,84.5\n1000.0,80.0\n3000.0,87.4'}
                value={measuredCsv}
                onChange={(e) => {
                  setMeasuredCsv(e.target.value);
                  setFitResult(null);
                }}
              />

              <div className="autofit-controls-row">
                <label className="autofit-field">
                  <span>{t(lang, 'autoFitTargetLabel')}</span>
                  <select
                    className="af-select af-select-compact"
                    value={targetPreset}
                    onChange={(e) => {
                      setTargetPreset(e.target.value);
                      setFitResult(null);
                    }}
                  >
                    <option value="harman_ie_2019">{t(lang, 'targetHarmanIe')}</option>
                    <option value="harman_oe_2018">{t(lang, 'targetHarmanOe')}</option>
                    <option value="ief_neutral_2023">{t(lang, 'targetIefNeutral')}</option>
                    <option value="flat">{t(lang, 'targetFlat')}</option>
                    <option value="custom">{t(lang, 'autoFitTargetCustom')}</option>
                  </select>
                </label>

                <label className="autofit-field">
                  <span>{t(lang, 'autoFitRangeLabel')}</span>
                  <select
                    className="af-select af-select-compact mono"
                    value={fitMaxHz}
                    onChange={(e) => {
                      setFitMaxHz(Number(e.target.value));
                      setFitResult(null);
                    }}
                  >
                    <option value={6000}>6 kHz</option>
                    <option value={8000}>8 kHz</option>
                    <option value={10000}>10 kHz</option>
                    <option value={16000}>16 kHz</option>
                  </select>
                </label>
              </div>

              {targetPreset === 'custom' && (
                <>
                  <div className="autofit-row-head">
                    <span className="setting-title">{t(lang, 'autoFitTargetCustom')}</span>
                    <button
                      type="button"
                      className="btn btn-sm"
                      onClick={() => handlePickFrFile('target')}
                    >
                      <FileText size={13} />
                      <span>{t(lang, 'autoFitLoadCsv')}</span>
                    </button>
                  </div>
                  <textarea
                    className="af-textarea mono"
                    rows={3}
                    spellCheck={false}
                    placeholder="frequency,target"
                    value={customTargetCsv}
                    onChange={(e) => {
                      setCustomTargetCsv(e.target.value);
                      setFitResult(null);
                    }}
                  />
                </>
              )}

              {fitError && <div className="autoeq-err-text">{fitError}</div>}

              {fitResult && (
                <div className="autofit-summary">
                  <div className="autofit-summary-stats mono">
                    <span>
                      {t(lang, 'autoFitRmseSummary')}: {fitResult.rmseBeforeDb.toFixed(2)} dB →{' '}
                      <strong>{fitResult.rmseAfterDb.toFixed(2)} dB</strong>
                    </span>
                    <span>
                      Preamp: {fitResult.recommendedPreampDb.toFixed(1)} dB ·{' '}
                      {fitResult.bands.filter((b) => b.enabled).length} Bands
                    </span>
                  </div>
                </div>
              )}
            </ScrollArea>

            <div className="dialog-footer dialog-footer-split">
              <button
                type="button"
                className="btn"
                disabled={
                  fitting ||
                  !measuredCsv.trim() ||
                  (targetPreset === 'custom' && !customTargetCsv.trim())
                }
                onClick={handleRunAutoFit}
              >
                <Sparkles size={14} />
                <span>{fitting ? t(lang, 'autoFitRunning') : t(lang, 'autoFitRunBtn')}</span>
              </button>
              <div className="dialog-footer-actions">
                <button type="button" className="btn" onClick={onClose}>
                  {t(lang, 'cancel')}
                </button>
                <button
                  type="button"
                  className="btn btn-primary"
                  disabled={!fitResult}
                  onClick={() => {
                    if (!fitResult) return;
                    onApplyFitResult(fitResult);
                    onClose();
                  }}
                >
                  <Check size={14} />
                  <span>{t(lang, 'autoFitApplyBtn')}</span>
                </button>
              </div>
            </div>
          </div>
        </>
      ) : (
        <>
          <div className="dialog-body">
            <div className="setting-desc" style={{ marginTop: 0 }}>
              {t(lang, 'exportAutoEqHint')}
            </div>
            <textarea
              name="autoeq-text"
              className="af-textarea mono"
              rows={11}
              readOnly
              autoFocus
              spellCheck={false}
              value={text}
            />
          </div>

          <div className="dialog-footer dialog-footer-split">
            <button type="button" className="btn" onClick={handleCopy}>
              {copied ? <Check size={14} /> : <Copy size={14} />}
              <span>{copied ? t(lang, 'copied') : t(lang, 'copyText')}</span>
            </button>
            <div className="dialog-footer-actions">
              <button type="button" className="btn" onClick={onClose}>
                {t(lang, 'close')}
              </button>
              <button
                type="button"
                className="btn btn-primary"
                onClick={() => {
                  onClose();
                  onExportToFile();
                }}
              >
                <Upload size={14} />
                <span>{t(lang, 'saveTxtFile')}</span>
              </button>
            </div>
          </div>
        </>
      )}
    </Modal>
  );
}
