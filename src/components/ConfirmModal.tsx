import { AlertTriangle } from 'lucide-react';
import { t, type Lang } from '../i18n';
import { Modal } from './Modal';

interface ConfirmModalProps {
  lang: Lang;
  open: boolean;
  title: string;
  message: string;
  confirmLabel?: string;
  danger?: boolean;
  onClose: () => void;
  onConfirm: () => void;
}

export function ConfirmModal({
  lang,
  open,
  title,
  message,
  confirmLabel,
  danger = true,
  onClose,
  onConfirm,
}: ConfirmModalProps) {
  return (
    <Modal
      lang={lang}
      open={open}
      title={title}
      icon={<AlertTriangle size={16} />}
      dangerIcon={danger}
      size="sm"
      onClose={onClose}
    >
      <div className="dialog-body">
        <p style={{ margin: 0, color: 'var(--text-secondary)', fontSize: '14px' }}>{message}</p>
      </div>

      <div className="dialog-footer">
        <button
          type="button"
          className={`btn ${danger ? 'btn-danger-solid' : 'btn-primary'}`}
          onClick={() => {
            onConfirm();
            onClose();
          }}
        >
          {confirmLabel ?? t(lang, 'delete')}
        </button>
        <button type="button" className="btn" autoFocus onClick={onClose}>
          {t(lang, 'cancel')}
        </button>
      </div>
    </Modal>
  );
}
