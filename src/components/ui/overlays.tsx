import { useEffect, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { AnimatePresence, motion } from 'framer-motion';
import { AlertTriangle, CheckCircle2, Info, X, XCircle } from 'lucide-react';
import { api } from '../../lib/ipc';
import { useStore } from '../../lib/store';
import { dialogStore, resolveDialog } from '../../stores/dialog';
import { dismissToast, toastStore, type Toast } from '../../stores/notifications';
import { navigate } from '../../stores/ui';
import { Button, cx, IconButton } from './primitives';

export function Modal({
  open,
  onClose,
  title,
  description,
  children,
  footer,
  size = 'md',
}: {
  open: boolean;
  onClose: () => void;
  title: string;
  description?: string;
  children: ReactNode;
  footer?: ReactNode;
  size?: 'sm' | 'md' | 'lg';
}) {
  useEffect(() => {
    if (!open) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [open, onClose]);

  return createPortal(
    <AnimatePresence>
      {open ? (
        <div className="fixed inset-0 z-50 flex items-center justify-center p-6">
          <motion.div
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            transition={{ duration: 0.15 }}
            className="absolute inset-0 bg-black/55"
            onClick={onClose}
          />
          <motion.div
            role="dialog"
            aria-modal="true"
            aria-label={title}
            initial={{ opacity: 0, scale: 0.97, y: 8 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={{ opacity: 0, scale: 0.97, y: 8 }}
            transition={{ duration: 0.18, ease: [0.16, 1, 0.3, 1] }}
            className={cx(
              'gs-card gs-shadow-lg relative z-10 w-full overflow-hidden',
              size === 'sm' ? 'max-w-md' : size === 'lg' ? 'max-w-3xl' : 'max-w-xl',
            )}
          >
            <header className="flex items-start gap-3 border-b border-line px-5 py-4">
              <div className="min-w-0 flex-1">
                <h2 className="text-base font-semibold text-fg">{title}</h2>
                {description ? <p className="mt-1 text-xs leading-relaxed text-fg-2">{description}</p> : null}
              </div>
              <IconButton label="Close" onClick={onClose}>
                <X className="size-4" />
              </IconButton>
            </header>
            <div className="max-h-[70vh] overflow-y-auto px-5 py-4">{children}</div>
            {footer ? (
              <footer className="flex items-center justify-end gap-2 border-t border-line bg-surface-2/50 px-5 py-3">{footer}</footer>
            ) : null}
          </motion.div>
        </div>
      ) : null}
    </AnimatePresence>,
    document.body,
  );
}

/** Global confirmation dialog driven by `confirmDialog()`. */
export function ConfirmDialog() {
  const { request } = useStore(dialogStore);
  return (
    <Modal
      open={request !== null}
      onClose={() => resolveDialog(false)}
      title={request?.title ?? ''}
      size="sm"
      footer={
        <>
          <Button variant="ghost" onClick={() => resolveDialog(false)}>
            {request?.cancelLabel}
          </Button>
          <Button variant={request?.danger ? 'danger' : 'primary'} onClick={() => resolveDialog(true)} autoFocus>
            {request?.confirmLabel}
          </Button>
        </>
      }
    >
      <p className="text-sm leading-relaxed text-fg-2">{request?.body}</p>
    </Modal>
  );
}

const TOAST_ICONS = {
  success: CheckCircle2,
  error: XCircle,
  warning: AlertTriangle,
  info: Info,
} as const;

const TOAST_TONES = {
  success: 'text-success',
  error: 'text-danger',
  warning: 'text-warning',
  info: 'text-info',
} as const;

function runToastAction(toast: Toast, kind: string, path: string | null): void {
  if (kind === 'open_file' && path) void api.openPath(path).catch(() => undefined);
  if (kind === 'open_folder' && path) void api.revealPath(path).catch(() => undefined);
  if (kind === 'view_queue') navigate('queue');
  if (kind === 'view_history') navigate('history');
  dismissToast(toast.id);
}

function ToastCard({ toast }: { toast: Toast }) {
  const Icon = TOAST_ICONS[toast.kind];
  return (
    <motion.div
      layout
      initial={{ opacity: 0, y: 14, scale: 0.98 }}
      animate={{ opacity: 1, y: 0, scale: 1 }}
      exit={{ opacity: 0, y: 8, scale: 0.98 }}
      transition={{ duration: 0.2, ease: [0.16, 1, 0.3, 1] }}
      className="gs-card gs-glass gs-shadow-md pointer-events-auto flex w-88 max-w-[calc(100vw-2rem)] items-start gap-3 p-3.5"
      role="status"
    >
      <Icon className={cx('mt-0.5 size-4 shrink-0', TOAST_TONES[toast.kind])} aria-hidden />
      <div className="min-w-0 flex-1">
        <p className="text-xs font-semibold text-fg">{toast.title}</p>
        {toast.body ? <p className="mt-0.5 line-clamp-2 text-xs leading-relaxed text-fg-2">{toast.body}</p> : null}
        {toast.primary ? (
          <div className="mt-2">
            <Button
              size="sm"
              variant="subtle"
              onClick={() => {
                toast.primary?.run();
                dismissToast(toast.id);
              }}
            >
              {toast.primary.label}
            </Button>
          </div>
        ) : null}
        {toast.actions && toast.actions.length > 0 ? (
          <div className="mt-2 flex flex-wrap gap-1.5">
            {toast.actions.map((action) => (
              <Button key={action.kind} size="sm" variant="subtle" onClick={() => runToastAction(toast, action.kind, action.path)}>
                {action.label}
              </Button>
            ))}
          </div>
        ) : null}
      </div>
      <IconButton size="sm" label="Dismiss" onClick={() => dismissToast(toast.id)}>
        <X className="size-3.5" />
      </IconButton>
    </motion.div>
  );
}

export function ToastViewport() {
  const toasts = useStore(toastStore);
  return createPortal(
    <div className="pointer-events-none fixed bottom-11 left-61 z-40 flex flex-col items-start gap-2">
      <AnimatePresence initial={false}>
        {toasts.map((toast) => (
          <ToastCard key={toast.id} toast={toast} />
        ))}
      </AnimatePresence>
    </div>,
    document.body,
  );
}
