import { AlertCircle } from 'lucide-react';
import type { AppError } from '../../lib/types';
import { cx } from '../ui/primitives';

export function ErrorNotice({ error, compact = false, className }: { error: AppError; compact?: boolean; className?: string }) {
  return (
    <div
      role="alert"
      className={cx(
        'flex items-start gap-2.5 rounded-[10px] border border-danger/25 bg-danger/8 text-danger',
        compact ? 'px-2.5 py-2 text-xs' : 'px-3.5 py-3 text-sm',
        className,
      )}
    >
      <AlertCircle className={cx('shrink-0', compact ? 'mt-0.5 size-3.5' : 'mt-0.5 size-4')} aria-hidden />
      <div className="min-w-0">
        <p className="font-medium leading-snug">{error.message}</p>
        {error.suggestion ? <p className="mt-0.5 text-fg-2 leading-relaxed">{error.suggestion}</p> : null}
      </div>
    </div>
  );
}
