import { useEffect, useId, useRef, type ReactNode } from 'react';
import { X } from 'lucide-react';
import { t, type Lang } from '../i18n';

interface ModalProps {
  lang: Lang;
  open: boolean;
  title: string;
  icon: ReactNode;
  dangerIcon?: boolean;
  size?: 'sm' | 'md' | 'wide' | 'xl';
  onClose: () => void;
  children: ReactNode;
}

export function Modal({
  lang,
  open,
  title,
  icon,
  dangerIcon = false,
  size = 'md',
  onClose,
  children,
}: ModalProps) {
  const ref = useRef<HTMLDialogElement | null>(null);
  const titleId = useId();

  useEffect(() => {
    const dlg = ref.current;
    if (!dlg) return;
    if (open && !dlg.open) {
      dlg.showModal();
    } else if (!open && dlg.open) {
      dlg.close();
    }
  }, [open]);

  const sizeClass =
    size === 'xl'
      ? 'af-dialog af-dialog-xl'
      : size === 'wide'
        ? 'af-dialog af-dialog-wide'
        : size === 'sm'
          ? 'af-dialog af-dialog-sm'
          : 'af-dialog';

  return (
    <dialog
      ref={ref}
      className={sizeClass}
      aria-labelledby={titleId}
      {...({ closedby: 'any' } as Record<string, string>)}
      onClose={(e) => {
        // Reset returnValue so stale values never leak across re-opens
        e.currentTarget.returnValue = '';
        onClose();
      }}
    >
      <div className="dialog-shell">
        <div className="dialog-header">
          <div className="dialog-title-row">
            <span className={`dialog-title-icon ${dangerIcon ? 'is-danger' : ''}`} aria-hidden="true">
              {icon}
            </span>
            <h1 id={titleId}>{title}</h1>
          </div>
          <button
            type="button"
            className="btn btn-ghost btn-icon"
            aria-label={t(lang, 'close')}
            onClick={() => ref.current?.close()}
          >
            <X size={16} />
          </button>
        </div>
        {children}
      </div>
    </dialog>
  );
}
