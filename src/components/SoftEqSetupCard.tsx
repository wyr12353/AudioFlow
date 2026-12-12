import {
  AlertTriangle,
  Download,
  ExternalLink,
  FolderOpen,
  RefreshCw,
  Sliders,
  Wrench,
  X,
} from 'lucide-react';
import { t, type Lang } from '../i18n';
import type { SoftEqDeviceStatus, SoftEqInstallProgress } from '../types';

interface SoftEqSetupCardProps {
  lang: Lang;
  status: SoftEqDeviceStatus | null;
  progress: SoftEqInstallProgress | null;
  busy: boolean;
  onInstallOnline: () => void;
  onCancelInstall: () => void;
  onInstallLocal: () => void;
  onOpenDownloadPage: () => void;
  onOpenSelector: () => void;
  onRecheck: () => void;
}

function formatMb(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function SoftEqSetupCard({
  lang,
  status,
  progress,
  busy,
  onInstallOnline,
  onCancelInstall,
  onInstallLocal,
  onOpenDownloadPage,
  onOpenSelector,
  onRecheck,
}: SoftEqSetupCardProps) {
  const engineInstalled = status?.engineInstalled ?? false;
  const isWorking =
    progress !== null &&
    (progress.stage === 'downloading' ||
      progress.stage === 'installing' ||
      progress.stage === 'selecting');

  const stageLabel = (() => {
    if (!progress) return null;
    if (progress.stage === 'downloading') return t(lang, 'softEqStageDownloading');
    if (progress.stage === 'installing') return t(lang, 'softEqStageInstalling');
    if (progress.stage === 'selecting') return t(lang, 'softEqStageSelecting');
    if (progress.stage === 'error') return t(lang, 'softEqStageError');
    return null;
  })();

  const isDeterminate =
    progress?.stage === 'downloading' &&
    progress.percent !== null &&
    progress.totalBytes > 0;

  return (
    <section className="card soft-eq-card">
      <div className="soft-eq-card-head">
        <div className="soft-eq-icon" aria-hidden="true">
          {engineInstalled ? <Wrench size={18} /> : <Sliders size={18} />}
        </div>
        <div className="soft-eq-copy">
          <h2 className="soft-eq-title">
            {engineInstalled ? t(lang, 'softEqSetupEnableTitle') : t(lang, 'softEqSetupInstallTitle')}
          </h2>
          <p className="soft-eq-desc">
            {engineInstalled ? t(lang, 'softEqSetupEnableDesc') : t(lang, 'softEqSetupInstallDesc')}
          </p>
        </div>
      </div>

      {isWorking && stageLabel && (
        <div className="soft-eq-progress-box">
          <div className="soft-eq-progress-meta">
            <span>{stageLabel}</span>
            <div style={{ display: 'inline-flex', alignItems: 'center', gap: 10, flexShrink: 0 }}>
              {isDeterminate && (
                <span className="mono">
                  {formatMb(progress.downloadedBytes)} / {formatMb(progress.totalBytes)} ({progress.percent}%)
                </span>
              )}
              {progress.stage === 'downloading' && (
                <button type="button" className="btn btn-sm" onClick={onCancelInstall}>
                  <X size={13} aria-hidden="true" />
                  <span>{t(lang, 'softEqCancelBtn')}</span>
                </button>
              )}
            </div>
          </div>
          <progress
            className="af-progress"
            aria-label={stageLabel}
            max={100}
            value={isDeterminate ? (progress.percent ?? 0) : undefined}
          />
        </div>
      )}

      {progress?.stage === 'error' && (
        <div className="soft-eq-warn" role="alert">
          <AlertTriangle size={15} aria-hidden="true" />
          <span>
            {t(lang, 'softEqStageError')}: {progress.message}
          </span>
        </div>
      )}

      <div className="soft-eq-actions">
        {engineInstalled ? (
          <>
            <button
              type="button"
              className="btn btn-primary"
              disabled={isWorking || busy}
              onClick={onOpenSelector}
            >
              <Wrench size={15} aria-hidden="true" />
              <span>{t(lang, 'softEqOpenSelectorBtn')}</span>
            </button>
            <button
              type="button"
              className="btn"
              disabled={isWorking || busy}
              onClick={onRecheck}
            >
              <RefreshCw size={14} aria-hidden="true" />
              <span>{t(lang, 'softEqRecheckBtn')}</span>
            </button>
          </>
        ) : (
          <>
            <button
              type="button"
              className="btn btn-primary"
              disabled={isWorking}
              onClick={onInstallOnline}
            >
              <Download size={15} aria-hidden="true" />
              <span>{t(lang, 'softEqInstallBtn')}</span>
            </button>
            <button
              type="button"
              className="btn"
              disabled={isWorking}
              onClick={onInstallLocal}
            >
              <FolderOpen size={14} aria-hidden="true" />
              <span>{t(lang, 'softEqLocalBtn')}</span>
            </button>
            <button
              type="button"
              className="btn"
              disabled={isWorking}
              onClick={onOpenDownloadPage}
            >
              <ExternalLink size={14} aria-hidden="true" />
              <span>{t(lang, 'softEqBrowserBtn')}</span>
            </button>
          </>
        )}
      </div>

      {!engineInstalled && (
        <p className="soft-eq-footnote">{t(lang, 'softEqInstallTempHint')}</p>
      )}
    </section>
  );
}
