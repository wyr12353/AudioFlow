import { useEffect, useRef, useState } from 'react';
import { Check, Copy, ImageDown, Save } from 'lucide-react';
import { t, type Lang } from '../i18n';
import { renderShareCardPng } from '../lib/sharePng';
import type { CurveOverlayData, PeqBand } from '../types';
import { Modal } from './Modal';
import { ScrollArea } from './ScrollArea';
import { SegmentedControl } from './SegmentedControl';

interface ShareCardModalProps {
  lang: Lang;
  open: boolean;
  deviceName: string;
  initialSubtitle: string;
  initialTheme: 'dark' | 'light';
  preampDb: number;
  bands: PeqBand[];
  overlay: CurveOverlayData | null;
  viewMode: 'response' | 'deviation';
  onClose: () => void;
  onSavePng: (pngBytes: Uint8Array) => Promise<boolean>;
  onNotify: (msg: string) => void;
}

export function ShareCardModal({
  lang,
  open,
  deviceName,
  initialSubtitle,
  initialTheme,
  preampDb,
  bands,
  overlay,
  viewMode,
  onClose,
  onSavePng,
  onNotify,
}: ShareCardModalProps) {
  const [subtitle, setSubtitle] = useState(initialSubtitle);
  const [cardTheme, setCardTheme] = useState<'dark' | 'light'>(initialTheme);
  const [previewUrl, setPreviewUrl] = useState<string | null>(null);
  const [pngBytes, setPngBytes] = useState<Uint8Array | null>(null);
  const [rendering, setRendering] = useState(false);
  const [saving, setSaving] = useState(false);
  const [copiedImg, setCopiedImg] = useState(false);
  const renderSeqRef = useRef(0);
  const urlRef = useRef<string | null>(null);
  const prevOpenRef = useRef(false);
  const lastRenderSigRef = useRef<string | null>(null);
  const copiedTimerRef = useRef<number | null>(null);

  // Sync defaults each time the modal opens
  useEffect(() => {
    if (open) {
      setSubtitle(initialSubtitle);
      setCardTheme(initialTheme);
      setCopiedImg(false);
    }
  }, [open, initialSubtitle, initialTheme]);

  // Render live PNG preview: immediate (0ms) on initial open, light debounce while typing
  useEffect(() => {
    const justOpened = open && !prevOpenRef.current;
    prevOpenRef.current = open;

    if (!open) {
      lastRenderSigRef.current = null;
      // Wait until the <dialog> exit animation finishes before clearing the image (prevents close flash)
      const clearTimer = window.setTimeout(() => {
        if (urlRef.current) {
          URL.revokeObjectURL(urlRef.current);
          urlRef.current = null;
        }
        setPreviewUrl(null);
        setPngBytes(null);
      }, 260);
      return () => window.clearTimeout(clearTimer);
    }

    const effSubtitle = (justOpened ? initialSubtitle : subtitle).trim() || initialSubtitle;
    const effTheme = justOpened ? initialTheme : cardTheme;
    const renderSig = JSON.stringify([
      deviceName,
      effSubtitle,
      preampDb,
      bands,
      overlay,
      viewMode,
      effTheme,
    ]);
    if (!justOpened && lastRenderSigRef.current === renderSig) {
      return;
    }

    const seq = ++renderSeqRef.current;
    setRendering(true);

    const runRender = async () => {
      try {
        const bytes = await renderShareCardPng({
          deviceName,
          subtitle: effSubtitle,
          preampDb,
          bands,
          overlay,
          viewMode,
          theme: effTheme,
        });
        if (seq !== renderSeqRef.current) return;
        lastRenderSigRef.current = renderSig;
        const blob = new Blob([bytes.buffer as ArrayBuffer], { type: 'image/png' });
        const nextUrl = URL.createObjectURL(blob);
        if (urlRef.current) URL.revokeObjectURL(urlRef.current);
        urlRef.current = nextUrl;
        setPngBytes(bytes);
        setPreviewUrl(nextUrl);
      } catch (e) {
        if (seq === renderSeqRef.current) onNotify(String(e));
      } finally {
        if (seq === renderSeqRef.current) setRendering(false);
      }
    };

    if (justOpened) {
      void runRender();
      return;
    }

    const timer = window.setTimeout(() => {
      void runRender();
    }, 90);

    return () => window.clearTimeout(timer);
  }, [
    open,
    deviceName,
    subtitle,
    initialSubtitle,
    initialTheme,
    preampDb,
    bands,
    overlay,
    viewMode,
    cardTheme,
    onNotify,
  ]);

  useEffect(() => {
    return () => {
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
        copiedTimerRef.current = null;
      }
      if (urlRef.current) {
        URL.revokeObjectURL(urlRef.current);
        urlRef.current = null;
      }
    };
  }, []);

  const handleCopyImage = async () => {
    if (!pngBytes) return;
    try {
      const blob = new Blob([pngBytes.buffer as ArrayBuffer], { type: 'image/png' });
      await navigator.clipboard.write([new ClipboardItem({ 'image/png': blob })]);
      setCopiedImg(true);
      onNotify(t(lang, 'toastPngCopied'));
      if (copiedTimerRef.current !== null) window.clearTimeout(copiedTimerRef.current);
      copiedTimerRef.current = window.setTimeout(() => {
        copiedTimerRef.current = null;
        setCopiedImg(false);
      }, 1800);
    } catch (e) {
      onNotify(String(e));
    }
  };

  const handleSave = async () => {
    if (!pngBytes || saving) return;
    setSaving(true);
    try {
      const ok = await onSavePng(pngBytes);
      if (ok) onClose();
    } finally {
      setSaving(false);
    }
  };

  return (
    <Modal
      lang={lang}
      open={open}
      title={t(lang, 'shareModalTitle')}
      icon={<ImageDown size={16} />}
      size="xl"
      onClose={onClose}
    >
      <div className="dialog-body share-modal-body">
        <div className="share-modal-controls">
          <label className="share-modal-subtitle-field">
            <span>{t(lang, 'shareSubtitleLabel')}</span>
            <input
              type="text"
              className="text-input"
              maxLength={80}
              value={subtitle}
              placeholder={initialSubtitle}
              onChange={(e) => setSubtitle(e.target.value)}
            />
          </label>
          <div className="share-modal-theme-field">
            <span>{t(lang, 'shareCardThemeLabel')}</span>
            <SegmentedControl
              ariaLabel={t(lang, 'shareCardThemeLabel')}
              value={cardTheme}
              options={[
                { value: 'dark', label: t(lang, 'themeDark') },
                { value: 'light', label: t(lang, 'themeLight') },
              ]}
              onChange={(v) => setCardTheme(v as 'dark' | 'light')}
            />
          </div>
        </div>

        <ScrollArea className="share-preview-stage" viewportClassName="share-preview-viewport">
          {previewUrl ? (
            <img
              src={previewUrl}
              alt={t(lang, 'shareModalTitle')}
              className={`share-preview-img ${rendering ? 'is-updating' : ''}`}
            />
          ) : (
            <div className="share-preview-placeholder">{t(lang, 'shareRendering')}</div>
          )}
        </ScrollArea>
      </div>

      <div className="dialog-footer dialog-footer-split">
        <button
          type="button"
          className="btn"
          disabled={!pngBytes || rendering}
          onClick={handleCopyImage}
        >
          {copiedImg ? <Check size={14} /> : <Copy size={14} />}
          <span>{copiedImg ? t(lang, 'copied') : t(lang, 'shareCopyImgBtn')}</span>
        </button>

        <div className="dialog-footer-actions">
          <button type="button" className="btn" onClick={onClose}>
            {t(lang, 'close')}
          </button>
          <button
            type="button"
            className="btn btn-primary"
            disabled={!pngBytes || rendering || saving}
            onClick={handleSave}
          >
            <Save size={14} />
            <span>{t(lang, 'shareSavePngBtn')}</span>
          </button>
        </div>
      </div>
    </Modal>
  );
}
