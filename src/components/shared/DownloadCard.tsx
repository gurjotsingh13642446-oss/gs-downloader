import { useState } from 'react';
import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  Copy,
  ExternalLink,
  Folder,
  FolderOpen,
  Loader2,
  Pause,
  Play,
  RotateCcw,
  Trash2,
  X,
} from 'lucide-react';
import { api, errorMessage } from '../../lib/ipc';
import { copyText } from '../../lib/clipboard';
import { fileName, formatBytes, formatEta, formatPercent, formatSpeed, stageLabel, statusLabel } from '../../lib/format';
import type { ItemStatus, QueueItem, TransferProgress } from '../../lib/types';
import { pushToast } from '../../stores/notifications';
import { Badge, cx, IconButton, Progress } from '../ui/primitives';
import { ErrorNotice } from './ErrorNotice';
import { PlatformIcon } from './PlatformIcon';
import { Thumbnail } from './Thumbnail';

const STATUS_TONE: Record<ItemStatus, 'neutral' | 'accent' | 'success' | 'warning' | 'danger'> = {
  queued: 'neutral',
  active: 'accent',
  paused: 'warning',
  completed: 'success',
  failed: 'danger',
  cancelled: 'neutral',
};

export function DownloadCard({
  item,
  progress,
  canMoveUp,
  canMoveDown,
}: {
  item: QueueItem;
  progress?: TransferProgress;
  canMoveUp: boolean;
  canMoveDown: boolean;
}) {
  const [busy, setBusy] = useState<string | null>(null);
  const run = (key: string, action: () => Promise<unknown>) => {
    setBusy(key);
    action()
      .catch((cause) => pushToast({ kind: 'error', title: 'That did not work', body: errorMessage(cause) }))
      .finally(() => setBusy(null));
  };

  const displayName = item.file_path ? fileName(item.file_path) : item.title;
  const downloaded = progress?.downloaded_bytes ?? (item.status === 'completed' ? item.file_size ?? 0 : 0);
  const total = progress?.total_bytes ?? item.file_size;
  const percent = progress?.percent ?? (item.status === 'completed' ? 100 : null);
  const isRunning = item.status === 'active';
  const copyPath = () => {
    if (!item.file_path) return;
    void copyText(item.file_path).then((ok) =>
      pushToast(ok ? { kind: 'success', title: 'Path copied', body: item.file_path ?? undefined } : { kind: 'error', title: 'Could not copy the path' }),
    );
  };

  return (
    <article className="gs-card overflow-hidden transition-colors hover:border-line-strong">
      <div className="flex gap-4 p-4">
        <Thumbnail path={item.thumbnail} name={displayName} alt="" className="h-17 w-30 shrink-0 rounded-lg" />
        <div className="min-w-0 flex-1">
          <div className="flex items-start justify-between gap-3">
            <div className="min-w-0">
              <h3 className="select-text truncate text-sm font-semibold text-fg" title={displayName}>
                {displayName}
              </h3>
              <p className="mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-xs text-fg-3">
                <span className="inline-flex items-center gap-1">
                  <PlatformIcon platform={item.kind === 'direct' ? 'direct' : item.platform} className="size-3" />
                  {item.platform}
                </span>
                {item.label ? <span>· {item.label}</span> : null}
              </p>
            </div>
            <Badge tone={STATUS_TONE[item.status]} className="shrink-0">
              {isRunning ? <Loader2 className="size-3 animate-spin" /> : null}
              {isRunning && progress ? stageLabel(progress.stage) : statusLabel(item.status)}
            </Badge>
          </div>

          <div className="mt-3">
            <Progress
              value={percent}
              indeterminate={isRunning && percent === null}
              tone={item.status === 'failed' ? 'danger' : item.status === 'completed' ? 'success' : 'accent'}
            />
            <div className="mt-1.5 flex flex-wrap items-center justify-between gap-x-4 gap-y-1 text-[11px] text-fg-2">
              <span className="tabular-nums">
                {percent !== null ? <span className="font-medium text-fg">{formatPercent(percent)}</span> : null}
                {percent !== null ? ' · ' : ''}
                {formatBytes(downloaded)}
                {total ? ` / ${formatBytes(total)}` : item.status === 'active' ? ' / unknown size' : ''}
              </span>
              {isRunning && progress ? (
                <span className="tabular-nums">
                  {formatSpeed(progress.speed_bps)}
                  {progress.eta_seconds !== null ? ` · ${formatEta(progress.eta_seconds)} left` : ''}
                  {progress.connections > 0 ? ` · ${progress.connections} connection${progress.connections === 1 ? '' : 's'}` : ''}
                </span>
              ) : null}
              {isRunning && progress?.detail ? <span className="w-full text-fg-3">{progress.detail}</span> : null}
            </div>
          </div>

          {item.error ? <ErrorNotice error={item.error} compact className="mt-3" /> : null}
          {item.warning ? (
            <p className="mt-3 flex items-start gap-2 rounded-[10px] border border-warning/25 bg-warning/8 px-2.5 py-2 text-xs text-warning">
              <AlertTriangle className="mt-0.5 size-3.5 shrink-0" aria-hidden />
              <span>{item.warning}</span>
            </p>
          ) : null}

          <div className="mt-3 flex items-center justify-between gap-3">
            <p className="flex min-w-0 items-center gap-1.5 text-[11px] text-fg-3" title={item.file_path ?? item.dest_dir}>
              <Folder className="size-3 shrink-0" />
              <span className="truncate">{item.file_path ?? item.dest_dir}</span>
            </p>
            <div className="flex shrink-0 items-center gap-0.5">
              {item.status === 'active' ? (
                <IconButton label="Pause" onClick={() => run('pause', () => api.queuePause(item.id))} disabled={busy !== null}>
                  <Pause className="size-4" />
                </IconButton>
              ) : null}
              {item.status === 'paused' ? (
                <IconButton label="Resume" onClick={() => run('resume', () => api.queueResume(item.id))} disabled={busy !== null}>
                  <Play className="size-4" />
                </IconButton>
              ) : null}
              {item.status === 'failed' || item.status === 'cancelled' ? (
                <IconButton label="Retry" onClick={() => run('retry', () => api.queueRetry(item.id))} disabled={busy !== null}>
                  <RotateCcw className="size-4" />
                </IconButton>
              ) : null}
              {item.status === 'active' || item.status === 'queued' || item.status === 'paused' ? (
                <IconButton label="Cancel" tone="danger" onClick={() => run('cancel', () => api.queueCancel(item.id))} disabled={busy !== null}>
                  <X className="size-4" />
                </IconButton>
              ) : null}
              {item.status === 'completed' && item.file_path ? (
                <>
                  <IconButton label={item.kind === 'direct' ? 'Open file' : 'Open video'} onClick={() => run('open', () => api.openPath(item.file_path as string))} disabled={busy !== null}>
                    <ExternalLink className="size-4" />
                  </IconButton>
                  <IconButton label="Open containing folder" onClick={() => run('folder', () => api.revealPath(item.file_path as string))} disabled={busy !== null}>
                    <FolderOpen className="size-4" />
                  </IconButton>
                  <IconButton label="Copy full file path" onClick={copyPath}>
                    <Copy className="size-4" />
                  </IconButton>
                </>
              ) : null}
              {item.status !== 'active' ? (
                <>
                  {item.status === 'queued' || item.status === 'paused' ? (
                    <>
                      <IconButton label="Move up" onClick={() => run('up', () => api.queueMove(item.id, 'up'))} disabled={!canMoveUp || busy !== null}>
                        <ArrowUp className="size-4" />
                      </IconButton>
                      <IconButton label="Move down" onClick={() => run('down', () => api.queueMove(item.id, 'down'))} disabled={!canMoveDown || busy !== null}>
                        <ArrowDown className="size-4" />
                      </IconButton>
                    </>
                  ) : null}
                  <IconButton label="Remove from queue" tone="danger" onClick={() => run('remove', () => api.queueRemove(item.id))} disabled={busy !== null}>
                    <Trash2 className="size-4" />
                  </IconButton>
                </>
              ) : null}
            </div>
          </div>
        </div>
      </div>
    </article>
  );
}

/** Compact row used on the home page. */
export function DownloadRow({ item, progress }: { item: QueueItem; progress?: TransferProgress }) {
  const displayName = item.file_path ? fileName(item.file_path) : item.title;
  const percent = progress?.percent ?? (item.status === 'completed' ? 100 : null);
  return (
    <div className="flex items-center gap-3 px-4 py-2.5">
      <Thumbnail path={item.thumbnail} name={displayName} alt="" className="h-9 w-16 shrink-0 rounded-md" />
      <div className="min-w-0 flex-1">
        <p className="truncate text-xs font-medium text-fg">{displayName}</p>
        <p className="truncate text-[11px] text-fg-3">
          {item.label || item.platform}
          {item.status === 'active' && progress ? ` · ${formatSpeed(progress.speed_bps)}` : ''}
        </p>
      </div>
      <div className="w-28 shrink-0">
        <Progress value={percent} indeterminate={item.status === 'active' && percent === null} tone={item.status === 'completed' ? 'success' : 'accent'} />
      </div>
      <span className={cx('w-14 shrink-0 text-right text-[11px] tabular-nums', item.status === 'completed' ? 'text-success' : 'text-fg-2')}>
        {item.status === 'completed' ? 'Done' : percent !== null ? formatPercent(percent) : statusLabel(item.status)}
      </span>
    </div>
  );
}
