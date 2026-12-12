import { useEffect, useRef, useState } from 'react';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { Copy, Minus, Pin, Square, X } from 'lucide-react';
import { t, type Lang } from '../i18n';

interface TitleBarProps {
  lang: Lang;
}

export function TitleBar({ lang }: TitleBarProps) {
  const [maximized, setMaximized] = useState(false);
  const [pinned, setPinned] = useState(false);
  const resizeRafRef = useRef<number | null>(null);

  useEffect(() => {
    const win = getCurrentWindow();
    win.isMaximized().then(setMaximized).catch(() => {});
    win.isAlwaysOnTop().then(setPinned).catch(() => {});
    const unlistenPromise = win.onResized(() => {
      if (resizeRafRef.current !== null) return;
      resizeRafRef.current = requestAnimationFrame(() => {
        resizeRafRef.current = null;
        win.isMaximized().then(setMaximized).catch(() => {});
      });
    });
    return () => {
      if (resizeRafRef.current !== null) cancelAnimationFrame(resizeRafRef.current);
      unlistenPromise.then((fn) => fn());
    };
  }, []);

  const handleTogglePin = () => {
    const next = !pinned;
    setPinned(next);
    getCurrentWindow().setAlwaysOnTop(next).catch(() => setPinned(!next));
  };

  const handleMinimize = () => {
    getCurrentWindow().minimize().catch(() => {});
  };

  const handleToggleMaximize = () => {
    const win = getCurrentWindow();
    win
      .toggleMaximize()
      .then(() => win.isMaximized().then(setMaximized))
      .catch(() => {});
  };

  const handleClose = () => {
    getCurrentWindow().close().catch(() => {});
  };

  const pinLabel = pinned ? t(lang, 'unpinWindow') : t(lang, 'pinWindow');
  const maxLabel = maximized ? t(lang, 'restore') : t(lang, 'maximize');

  return (
    <header className="titlebar">
      <div
        className="titlebar-drag-fill"
        data-tauri-drag-region
        onDoubleClick={handleToggleMaximize}
      />

      <div className="titlebar-controls">
        <button
          type="button"
          className={`titlebar-btn ${pinned ? 'is-pinned' : ''}`}
          title={pinLabel}
          aria-label={pinLabel}
          aria-pressed={pinned}
          onClick={handleTogglePin}
        >
          <Pin size={13} strokeWidth={1.9} />
        </button>
        <button
          type="button"
          className="titlebar-btn"
          title={t(lang, 'minimize')}
          aria-label={t(lang, 'minimize')}
          onClick={handleMinimize}
        >
          <Minus size={14} strokeWidth={1.8} />
        </button>
        <button
          type="button"
          className="titlebar-btn"
          title={maxLabel}
          aria-label={maxLabel}
          onClick={handleToggleMaximize}
        >
          {maximized ? <Copy size={12} strokeWidth={1.8} /> : <Square size={12} strokeWidth={1.8} />}
        </button>
        <button
          type="button"
          className="titlebar-btn titlebar-btn-close"
          title={t(lang, 'close')}
          aria-label={t(lang, 'close')}
          onClick={handleClose}
        >
          <X size={14} strokeWidth={1.8} />
        </button>
      </div>
    </header>
  );
}
