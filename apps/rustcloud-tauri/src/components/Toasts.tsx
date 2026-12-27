import { ErrorIcon, InfoIcon, XIcon } from './Icons';
import type { ToastItem } from '../types';

interface ToastsProps {
  items: ToastItem[];
  onDismiss: (id: number) => void;
}

export function Toasts({ items, onDismiss }: ToastsProps) {
  if (items.length === 0) return null;

  return (
    <div className="toasts" aria-live="assertive">
      {items.map((toast) => (
        <div key={toast.id} className={`toast ${toast.kind}`} role="alert">
          <span className="toast-icon">
            {toast.kind === 'error' ? <ErrorIcon size={17} /> : <InfoIcon size={17} />}
          </span>
          <span className="toast-text">{toast.text}</span>
          <button
            type="button"
            className="toast-close"
            aria-label="Закрыть уведомление"
            title="Закрыть"
            onClick={() => onDismiss(toast.id)}
          >
            <XIcon size={14} />
          </button>
        </div>
      ))}
    </div>
  );
}
