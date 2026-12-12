import { useEffect, useRef, useState } from 'react';
import { Check, Copy, Download, FileText, Upload } from 'lucide-react';
import { t, type Lang } from '../i18n';
import { Modal } from './Modal';

interface AutoEqModalProps {
  lang: Lang;
  mode: 'import' | 'export' | null;
  initialText: string;
  onClose: () => void;
  onImportText: (text: string) => Promise<boolean>;
  onImportFromFile: () => void;
  onExportToFile: () => void;
}

export function AutoEqModal({
  lang,
  mode,
  initialText,
  onClose,
  onImportText,
  onImportFromFile,
  onExportToFile,
}: AutoEqModalProps) {
  const [text, setText] = useState('');
  const [copied, setCopied] = useState(false);
  const copiedTimerRef = useRef<number | null>(null);

  useEffect(() => {
    if (!mode) return;
    setText(mode === 'export' ? initialText : '');
    setCopied(false);
  }, [mode, initialText]);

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

  return (
    <Modal
      lang={lang}
      open={mode !== null}
      title={mode === 'export' ? t(lang, 'exportAutoEqTitle') : t(lang, 'importAutoEqTitle')}
      icon={mode === 'export' ? <Download size={16} /> : <Upload size={16} />}
      size="wide"
      onClose={onClose}
    >
      <div className="dialog-body">
        <div className="setting-desc" style={{ marginTop: 0 }}>
          {mode === 'export' ? t(lang, 'exportAutoEqHint') : t(lang, 'importAutoEqHint')}
        </div>
        <textarea
          name="autoeq-text"
          className="af-textarea mono"
          rows={11}
          readOnly={mode === 'export'}
          autoFocus
          spellCheck={false}
          placeholder={
            mode === 'import'
              ? 'Preamp: -4.2 dB\nFilter 1: ON LSC Fc 105 Hz Gain 4.0 dB Q 0.71\nFilter 2: ON PK Fc 1000 Hz Gain -2.0 dB Q 1.50'
              : ''
          }
          value={text}
          onChange={(e) => setText(e.target.value)}
        />
      </div>

      <div className="dialog-footer dialog-footer-split">
        {mode === 'import' ? (
          <>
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
                disabled={!text.trim()}
                onClick={async () => {
                  const ok = await onImportText(text);
                  if (ok) onClose();
                }}
              >
                <Upload size={14} />
                <span>{t(lang, 'applyImport')}</span>
              </button>
            </div>
          </>
        ) : (
          <>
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
                <Download size={14} />
                <span>{t(lang, 'saveTxtFile')}</span>
              </button>
            </div>
          </>
        )}
      </div>
    </Modal>
  );
}
