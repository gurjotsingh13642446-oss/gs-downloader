import { useMemo, useState } from 'react';
import { Inbox, Pause, Play, Trash2, X } from 'lucide-react';
import { DownloadCard } from '../../components/shared/DownloadCard';
import { Card } from '../../components/ui/Card';
import { EmptyState } from '../../components/ui/EmptyState';
import { Segmented, Slider } from '../../components/ui/inputs';
import { Button } from '../../components/ui/primitives';
import { api, errorMessage } from '../../lib/ipc';
import { useStore } from '../../lib/store';
import type { QueueItem } from '../../lib/types';
import { confirmDialog } from '../../stores/dialog';
import { pushToast } from '../../stores/notifications';
import { queueStore } from '../../stores/queue';
import { settingsStore, updateSettings } from '../../stores/settings';
import { navigate } from '../../stores/ui';

type Filter = 'all' | 'running' | 'paused' | 'finished';

const FILTERS: Array<{ value: Filter; label: string }> = [
  { value: 'all', label: 'All' },
  { value: 'running', label: 'Running' },
  { value: 'paused', label: 'Paused' },
  { value: 'finished', label: 'Finished' },
];

function matches(item: QueueItem, filter: Filter): boolean {
  switch (filter) {
    case 'running':
      return item.status === 'active' || item.status === 'queued';
    case 'paused':
      return item.status === 'paused';
    case 'finished':
      return item.status === 'completed' || item.status === 'failed' || item.status === 'cancelled';
    default:
      return true;
  }
}

export default function QueuePage() {
  const { items, progress } = useStore(queueStore);
  const settings = useStore(settingsStore).settings;
  const [filter, setFilter] = useState<Filter>('all');

  const visible = useMemo(() => items.filter((item) => matches(item, filter)), [items, filter]);
  const movable = useMemo(() => items.filter((item) => item.status !== 'active'), [items]);
  const running = items.some((item) => item.status === 'active' || item.status === 'queued');
  const paused = items.some((item) => item.status === 'paused');
  const hasFinished = items.some((item) => item.status === 'completed' || item.status === 'failed' || item.status === 'cancelled');

  const run = (action: () => Promise<unknown>) => {
    void action().catch((cause) => pushToast({ kind: 'error', title: 'That did not work', body: errorMessage(cause) }));
  };

  const cancelAll = async () => {
    const confirmed = await confirmDialog({
      title: 'Cancel all downloads?',
      body: 'Active downloads are stopped and their partial files are removed. This cannot be undone.',
      confirmLabel: 'Cancel all',
      danger: true,
    });
    if (confirmed) run(api.queueCancelAll);
  };

  const clearFinished = async () => {
    const confirmed = await confirmDialog({
      title: 'Clear the queue?',
      body: 'Finished, failed and cancelled entries are removed from the queue. Downloaded files are not deleted.',
      confirmLabel: 'Clear queue',
    });
    if (confirmed) run(api.queueClear);
  };

  const setMax = (value: number) => {
    void updateSettings({ downloads: { max_simultaneous: value } }).catch((cause) =>
      pushToast({ kind: 'error', title: 'Setting not saved', body: errorMessage(cause) }),
    );
  };

  return (
    <div className="space-y-4">
      <Card className="flex flex-wrap items-center justify-between gap-4 px-4 py-3">
        <Segmented value={filter} onChange={setFilter} options={FILTERS} ariaLabel="Filter queue" />
        <div className="flex flex-wrap items-center gap-2">
          <div className="mr-2 flex items-center gap-3">
            <span className="text-xs text-fg-2">Simultaneous</span>
            <div className="w-28">
              <Slider
                ariaLabel="Maximum simultaneous downloads"
                value={settings?.downloads.max_simultaneous ?? 2}
                min={1}
                max={8}
                onChange={setMax}
              />
            </div>
            <span className="w-4 text-xs font-semibold tabular-nums text-fg">{settings?.downloads.max_simultaneous ?? 2}</span>
          </div>
          <Button size="sm" icon={<Pause className="size-3.5" />} onClick={() => run(api.queuePauseAll)} disabled={!running}>
            Pause all
          </Button>
          <Button size="sm" icon={<Play className="size-3.5" />} onClick={() => run(api.queueResumeAll)} disabled={!paused}>
            Resume all
          </Button>
          <Button size="sm" variant="danger" icon={<X className="size-3.5" />} onClick={() => void cancelAll()} disabled={!running}>
            Cancel all
          </Button>
          <Button size="sm" variant="ghost" icon={<Trash2 className="size-3.5" />} onClick={() => void clearFinished()} disabled={!hasFinished}>
            Clear
          </Button>
        </div>
      </Card>

      {visible.length === 0 ? (
        <Card>
          <EmptyState
            icon={<Inbox className="size-6" />}
            title={items.length === 0 ? 'The queue is empty' : 'Nothing matches this filter'}
            description={
              items.length === 0
                ? 'Downloads you start appear here with live progress, speed and estimated time remaining.'
                : 'Switch to “All” to see every entry.'
            }
            action={
              items.length === 0 ? (
                <Button variant="primary" onClick={() => navigate('home')}>
                  Start a download
                </Button>
              ) : undefined
            }
          />
        </Card>
      ) : (
        <div className="space-y-3">
          {visible.map((item) => {
            const index = movable.findIndex((entry) => entry.id === item.id);
            return (
              <DownloadCard
                key={item.id}
                item={item}
                progress={progress[item.id]}
                canMoveUp={index > 0}
                canMoveDown={index >= 0 && index < movable.length - 1}
              />
            );
          })}
        </div>
      )}
    </div>
  );
}
