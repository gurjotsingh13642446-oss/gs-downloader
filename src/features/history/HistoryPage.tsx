import { useCallback, useEffect, useRef, useState } from 'react';
import { Copy, Download, ExternalLink, FolderOpen, History as HistoryIcon, Search, Trash2, X } from 'lucide-react';
import { PlatformIcon } from '../../components/shared/PlatformIcon';
import { Thumbnail } from '../../components/shared/Thumbnail';
import { Card } from '../../components/ui/Card';
import { EmptyState } from '../../components/ui/EmptyState';
import { Input, Select } from '../../components/ui/inputs';
import { Modal } from '../../components/ui/overlays';
import { Badge, Button, IconButton, Spinner } from '../../components/ui/primitives';
import { api, errorMessage } from '../../lib/ipc';
import { copyText } from '../../lib/clipboard';
import { formatBytes, formatDateTime } from '../../lib/format';
import { useBackendEvent, useDebouncedValue } from '../../lib/hooks';
import { useStore } from '../../lib/store';
import type { HistoryEntry } from '../../lib/types';
import { confirmDialog } from '../../stores/dialog';
import { pushToast } from '../../stores/notifications';
import { navigate, uiStore } from '../../stores/ui';

const ROW_HEIGHT = 76;
const PAGE_SIZE = 100;

const SORTS = [
  { value: 'date_desc', label: 'Newest first' },
  { value: 'date_asc', label: 'Oldest first' },
  { value: 'name_asc', label: 'Name A–Z' },
  { value: 'name_desc', label: 'Name Z–A' },
  { value: 'size_desc', label: 'Largest first' },
  { value: 'size_asc', label: 'Smallest first' },
];

const STATUSES = [
  { value: 'all', label: 'All statuses' },
  { value: 'completed', label: 'Completed' },
  { value: 'failed', label: 'Failed' },
  { value: 'cancelled', label: 'Cancelled' },
];

function VirtualList({
  items,
  hasMore,
  onEndReached,
  renderRow,
}: {
  items: HistoryEntry[];
  hasMore: boolean;
  onEndReached: () => void;
  renderRow: (entry: HistoryEntry) => React.ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [height, setHeight] = useState(480);

  useEffect(() => {
    const element = ref.current;
    if (!element) return;
    const observer = new ResizeObserver(() => setHeight(element.clientHeight));
    observer.observe(element);
    setHeight(element.clientHeight);
    return () => observer.disconnect();
  }, []);

  const start = Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - 5);
  const end = Math.min(items.length, Math.ceil((scrollTop + height) / ROW_HEIGHT) + 5);

  return (
    <div
      ref={ref}
      onScroll={(event) => {
        const element = event.currentTarget;
        setScrollTop(element.scrollTop);
        if (hasMore && element.scrollTop + element.clientHeight >= element.scrollHeight - 400) onEndReached();
      }}
      className="h-full overflow-y-auto"
    >
      <div style={{ height: items.length * ROW_HEIGHT, position: 'relative' }}>
        {items.slice(start, end).map((entry, index) => (
          <div
            key={entry.id}
            style={{ position: 'absolute', top: (start + index) * ROW_HEIGHT, left: 0, right: 0, height: ROW_HEIGHT }}
          >
            {renderRow(entry)}
          </div>
        ))}
      </div>
    </div>
  );
}

export default function HistoryPage() {
  const { historySearch } = useStore(uiStore);
  const [search, setSearch] = useState(historySearch);
  const [sort, setSort] = useState('date_desc');
  const [format, setFormat] = useState('all');
  const [status, setStatus] = useState('all');
  const [formats, setFormats] = useState<string[]>([]);
  const [items, setItems] = useState<HistoryEntry[]>([]);
  const [total, setTotal] = useState(0);
  const [loading, setLoading] = useState(true);
  const [loadingMore, setLoadingMore] = useState(false);
  const [selected, setSelected] = useState<HistoryEntry | null>(null);
  const debouncedSearch = useDebouncedValue(search, 250);
  const loadingMoreRef = useRef(false);

  // The top-bar search can jump here with a term.
  useEffect(() => {
    setSearch(historySearch);
  }, [historySearch]);

  const fetchPage = useCallback(
    async (offset: number) => {
      const page = await api.historyList({
        search: debouncedSearch.trim() || null,
        sort,
        format: format === 'all' ? null : format,
        status: status === 'all' ? null : status,
        limit: PAGE_SIZE,
        offset,
      });
      return page;
    },
    [debouncedSearch, sort, format, status],
  );

  const reload = useCallback(async () => {
    setLoading(true);
    try {
      const page = await fetchPage(0);
      setItems(page.items);
      setTotal(page.total);
    } catch (cause) {
      pushToast({ kind: 'error', title: 'History could not be loaded', body: errorMessage(cause) });
    } finally {
      setLoading(false);
    }
  }, [fetchPage]);

  useEffect(() => {
    void reload();
  }, [reload]);

  useEffect(() => {
    void api
      .historyFormats()
      .then(setFormats)
      .catch(() => setFormats([]));
  }, [items.length]);

  useBackendEvent('history:changed', () => void reload());

  const loadMore = useCallback(async () => {
    if (loadingMoreRef.current || items.length >= total) return;
    loadingMoreRef.current = true;
    setLoadingMore(true);
    try {
      const page = await fetchPage(items.length);
      setItems((current) => [...current, ...page.items]);
      setTotal(page.total);
    } catch (cause) {
      pushToast({ kind: 'error', title: 'More history could not be loaded', body: errorMessage(cause) });
    } finally {
      loadingMoreRef.current = false;
      setLoadingMore(false);
    }
  }, [fetchPage, items.length, total]);

  const run = (action: () => Promise<unknown>) => {
    void action().catch((cause) => pushToast({ kind: 'error', title: 'That did not work', body: errorMessage(cause) }));
  };

  const clearHistory = async () => {
    const confirmed = await confirmDialog({
      title: 'Clear download history?',
      body: 'Every record is removed. Downloaded files stay on your computer.',
      confirmLabel: 'Clear history',
      danger: true,
    });
    if (confirmed) run(api.historyClear);
  };

  const deleteFile = async (entry: HistoryEntry) => {
    const confirmed = await confirmDialog({
      title: 'Delete the downloaded file?',
      body: `“${entry.filename}” and its side files are permanently deleted from disk. The history entry is kept.`,
      confirmLabel: 'Delete file',
      danger: true,
    });
    if (confirmed) run(() => api.historyDeleteFile(entry.id));
  };

  const renderRow = (entry: HistoryEntry) => (
    <div className="flex h-full items-center gap-3 border-b border-line px-4 transition-colors hover:bg-surface-2/60">
      <Thumbnail path={entry.thumbnail} name={entry.filename} alt="" className="h-11 w-20 shrink-0 rounded-md" />
      <div className="min-w-0 flex-1">
        <p className="truncate text-xs font-semibold text-fg" title={entry.title}>
          {entry.title}
        </p>
        <p className="mt-0.5 flex items-center gap-1.5 truncate text-[11px] text-fg-3">
          <PlatformIcon platform={entry.kind === 'direct' ? 'direct' : entry.platform} className="size-3" />
          <span className="truncate">{entry.filename}</span>
        </p>
      </div>
      <div className="hidden w-28 shrink-0 text-[11px] text-fg-2 xl:block">
        <p>{formatDateTime(entry.downloaded_at)}</p>
        <p className="text-fg-3">{entry.file_size ? formatBytes(entry.file_size) : '—'}</p>
      </div>
      <div className="hidden w-24 shrink-0 text-[11px] text-fg-2 lg:block">
        <p>{entry.resolution ?? '—'}</p>
        <p className="uppercase text-fg-3">{entry.format ?? '—'}</p>
      </div>
      <Badge tone={entry.status === 'completed' ? 'success' : entry.status === 'failed' ? 'danger' : 'neutral'} className="shrink-0">
        {entry.status}
      </Badge>
      <div className="flex shrink-0 items-center gap-0.5">
        <IconButton
          label={entry.file_exists ? 'Open file' : 'File is missing'}
          disabled={!entry.file_exists}
          onClick={() => run(() => api.historyOpenFile(entry.id))}
        >
          <ExternalLink className="size-4" />
        </IconButton>
        <IconButton label="Open containing folder" onClick={() => run(() => api.historyOpenFolder(entry.id))}>
          <FolderOpen className="size-4" />
        </IconButton>
        <IconButton
          label="Copy path"
          onClick={() => {
            void copyText(entry.dest_path).then((ok) =>
              pushToast(ok ? { kind: 'success', title: 'Path copied' } : { kind: 'error', title: 'Could not copy the path' }),
            );
          }}
        >
          <Copy className="size-4" />
        </IconButton>
        <IconButton
          label="Download again"
          onClick={() =>
            run(async () => {
              await api.historyDownloadAgain(entry.id);
              pushToast({ kind: 'success', title: 'Added to queue', body: entry.title });
              navigate('queue');
            })
          }
        >
          <Download className="size-4" />
        </IconButton>
        <IconButton label="Details" onClick={() => setSelected(entry)}>
          <Search className="size-4" />
        </IconButton>
        <IconButton label="Remove from history" tone="danger" onClick={() => run(() => api.historyRemove(entry.id))}>
          <Trash2 className="size-4" />
        </IconButton>
      </div>
    </div>
  );

  return (
    <div className="flex h-[calc(100vh-8.5rem)] min-h-96 flex-col gap-4">
      <Card className="flex flex-wrap items-center gap-3 px-4 py-3">
        <div className="min-w-56 flex-1">
          <Input
            value={search}
            onChange={(event) => setSearch(event.target.value)}
            placeholder="Search title, file name or link"
            leading={<Search className="size-4" />}
            trailing={
              search ? (
                <IconButton size="sm" label="Clear search" onClick={() => setSearch('')}>
                  <X className="size-3.5" />
                </IconButton>
              ) : undefined
            }
            aria-label="Search history"
          />
        </div>
        <Select value={sort} onChange={setSort} options={SORTS} ariaLabel="Sort history" className="w-40" />
        <Select
          value={format}
          onChange={setFormat}
          options={[{ value: 'all', label: 'All formats' }, ...formats.map((entry) => ({ value: entry, label: entry.toUpperCase() }))]}
          ariaLabel="Filter by format"
          className="w-36"
        />
        <Select value={status} onChange={setStatus} options={STATUSES} ariaLabel="Filter by status" className="w-36" />
        <span className="text-xs tabular-nums text-fg-3">
          {total} {total === 1 ? 'entry' : 'entries'}
        </span>
        <Button size="sm" variant="ghost" icon={<Trash2 className="size-3.5" />} onClick={() => void clearHistory()} disabled={total === 0}>
          Clear history
        </Button>
      </Card>

      <Card className="min-h-0 flex-1 overflow-hidden">
        {loading ? (
          <div className="flex h-full items-center justify-center gap-2 text-sm text-fg-3">
            <Spinner /> Loading history…
          </div>
        ) : items.length === 0 ? (
          <EmptyState
            icon={<HistoryIcon className="size-6" />}
            title={total === 0 && !search ? 'No history yet' : 'No matching entries'}
            description={
              total === 0 && !search
                ? 'Finished downloads are recorded here with their file location, format and size.'
                : 'Try a different search term or clear the filters.'
            }
          />
        ) : (
          <div className="flex h-full flex-col">
            <div className="flex-1 min-h-0">
              <VirtualList items={items} hasMore={items.length < total} onEndReached={() => void loadMore()} renderRow={renderRow} />
            </div>
            {loadingMore ? (
              <div className="flex items-center justify-center gap-2 border-t border-line py-2 text-xs text-fg-3">
                <Spinner /> Loading more…
              </div>
            ) : null}
          </div>
        )}
      </Card>

      <Modal
        open={selected !== null}
        onClose={() => setSelected(null)}
        title={selected?.title ?? ''}
        description="Download details"
        footer={
          selected ? (
            <>
              <Button variant="danger" onClick={() => void deleteFile(selected)} disabled={!selected.file_exists}>
                Delete file
              </Button>
              <Button variant="primary" onClick={() => setSelected(null)}>
                Close
              </Button>
            </>
          ) : undefined
        }
      >
        {selected ? (
          <dl className="grid grid-cols-[8rem_1fr] gap-x-4 gap-y-2 text-xs">
            <dt className="text-fg-3">File name</dt>
            <dd className="select-text break-all text-fg">{selected.filename}</dd>
            <dt className="text-fg-3">Location</dt>
            <dd className="select-text break-all text-fg">{selected.dest_path || '—'}</dd>
            <dt className="text-fg-3">Source</dt>
            <dd className="select-text break-all text-fg">{selected.url}</dd>
            <dt className="text-fg-3">Platform</dt>
            <dd className="text-fg">{selected.platform}</dd>
            <dt className="text-fg-3">Downloaded</dt>
            <dd className="text-fg">{formatDateTime(selected.downloaded_at)}</dd>
            <dt className="text-fg-3">Quality</dt>
            <dd className="text-fg">
              {selected.resolution ?? '—'} · {(selected.format ?? '—').toUpperCase()}
            </dd>
            <dt className="text-fg-3">Size</dt>
            <dd className="text-fg">{selected.file_size ? formatBytes(selected.file_size) : '—'}</dd>
            <dt className="text-fg-3">Status</dt>
            <dd className="text-fg">
              {selected.status}
              {selected.error_message ? ` — ${selected.error_message}` : ''}
              {selected.status === 'completed' && !selected.file_exists ? ' (file is no longer at this location)' : ''}
            </dd>
            {selected.side_files.length > 0 ? (
              <>
                <dt className="text-fg-3">Side files</dt>
                <dd className="select-text space-y-1 break-all text-fg">
                  {selected.side_files.map((file) => (
                    <p key={file}>{file}</p>
                  ))}
                </dd>
              </>
            ) : null}
          </dl>
        ) : null}
      </Modal>
    </div>
  );
}
