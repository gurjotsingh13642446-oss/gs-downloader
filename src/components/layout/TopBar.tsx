import { useEffect, useRef, useState } from 'react';
import {
  AlertTriangle,
  Bell,
  CheckCircle2,
  Copy,
  Info,
  Minus,
  Search,
  Settings,
  Square,
  X,
  XCircle,
} from 'lucide-react';
import { api, events, onEvent } from '../../lib/ipc';
import { formatDateTime, formatSpeed } from '../../lib/format';
import { useStore } from '../../lib/store';
import type { HistoryEntry, Notification, NotificationAction } from '../../lib/types';
import { confirmDialog } from '../../stores/dialog';
import { clearNotifications, markNotificationsRead, notificationsStore } from '../../stores/notifications';
import { queueStore, totalSpeed } from '../../stores/queue';
import { navigate, uiStore, type PageId } from '../../stores/ui';
import { cx, IconButton } from '../ui/primitives';

const PAGE_TITLES: Record<PageId, { title: string; subtitle: string }> = {
  home: { title: 'Home', subtitle: 'Your media, your control.' },
  downloader: { title: 'Downloader', subtitle: 'Inspect a link and choose exactly what to download.' },
  queue: { title: 'Download Queue', subtitle: 'Manage active, queued and finished downloads.' },
  history: { title: 'History', subtitle: 'Everything you have downloaded.' },
  converter: { title: 'Video Converter', subtitle: 'Convert local media with FFmpeg.' },
  subtitles: { title: 'Subtitles', subtitle: 'Download, convert and organise subtitle files.' },
  settings: { title: 'Settings', subtitle: 'Preferences, privacy and diagnostics.' },
  about: { title: 'About', subtitle: 'Version information and credits.' },
};

function runAction(action: NotificationAction): void {
  if (action.kind === 'open_file' && action.path) void api.openPath(action.path).catch(() => undefined);
  if (action.kind === 'open_folder' && action.path) void api.revealPath(action.path).catch(() => undefined);
  if (action.kind === 'view_queue') navigate('queue');
  if (action.kind === 'view_history') navigate('history');
}

function NotificationIcon({ kind }: { kind: Notification['kind'] }) {
  switch (kind) {
    case 'download_completed':
      return <CheckCircle2 className="size-4 text-success" />;
    case 'download_failed':
      return <XCircle className="size-4 text-danger" />;
    case 'attention':
      return <AlertTriangle className="size-4 text-warning" />;
    default:
      return <Info className="size-4 text-info" />;
  }
}

function SearchBox() {
  const { search } = useStore(uiStore);
  const [results, setResults] = useState<HistoryEntry[]>([]);
  const [open, setOpen] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const boxRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k') {
        event.preventDefault();
        inputRef.current?.focus();
      }
    };
    const onClick = (event: MouseEvent) => {
      if (boxRef.current && !boxRef.current.contains(event.target as Node)) setOpen(false);
    };
    window.addEventListener('keydown', onKey);
    window.addEventListener('mousedown', onClick);
    return () => {
      window.removeEventListener('keydown', onKey);
      window.removeEventListener('mousedown', onClick);
    };
  }, []);

  useEffect(() => {
    const term = search.trim();
    if (term.length < 2) {
      setResults([]);
      return;
    }
    const timer = window.setTimeout(() => {
      void api
        .historyList({ search: term, limit: 6 })
        .then((page) => {
          setResults(page.items);
          setOpen(true);
        })
        .catch(() => setResults([]));
    }, 220);
    return () => window.clearTimeout(timer);
  }, [search]);

  return (
    <div ref={boxRef} className="relative w-full max-w-md">
      <Search className="pointer-events-none absolute left-3 top-1/2 size-4 -translate-y-1/2 text-fg-3" />
      <input
        ref={inputRef}
        type="search"
        value={search}
        placeholder="Search downloads"
        aria-label="Search downloads"
        onChange={(event) => uiStore.set((state) => ({ ...state, search: event.target.value }))}
        onFocus={() => results.length > 0 && setOpen(true)}
        onKeyDown={(event) => {
          if (event.key === 'Enter' && search.trim()) {
            setOpen(false);
            navigate('history', { historySearch: search.trim() });
          }
          if (event.key === 'Escape') setOpen(false);
        }}
        className="h-9 w-full rounded-[10px] border border-line bg-surface-2 pl-9 pr-12 text-sm text-fg placeholder:text-fg-3 transition-colors hover:border-line-strong focus:border-accent focus:bg-surface focus:outline-none"
      />
      <span className="pointer-events-none absolute right-2.5 top-1/2 hidden -translate-y-1/2 rounded border border-line px-1.5 py-0.5 text-[10px] text-fg-3 sm:block">
        Ctrl K
      </span>
      {open && results.length > 0 ? (
        <div className="gs-card gs-shadow-md absolute left-0 right-0 top-11 z-30 overflow-hidden">
          <ul className="max-h-80 overflow-y-auto py-1">
            {results.map((entry) => (
              <li key={entry.id}>
                <button
                  type="button"
                  onClick={() => {
                    setOpen(false);
                    navigate('history', { historySearch: entry.title });
                  }}
                  className="flex w-full items-start gap-2.5 px-3 py-2 text-left transition-colors hover:bg-surface-2"
                >
                  <span className="mt-1 size-1.5 shrink-0 rounded-full bg-accent" />
                  <span className="min-w-0">
                    <span className="block truncate text-xs font-medium text-fg">{entry.title}</span>
                    <span className="block truncate text-[11px] text-fg-3">
                      {entry.platform} · {formatDateTime(entry.downloaded_at)}
                    </span>
                  </span>
                </button>
              </li>
            ))}
          </ul>
          <button
            type="button"
            onClick={() => {
              setOpen(false);
              navigate('history', { historySearch: search.trim() });
            }}
            className="w-full border-t border-line px-3 py-2 text-left text-[11px] font-medium text-accent hover:bg-surface-2"
          >
            Show all results for “{search.trim()}”
          </button>
        </div>
      ) : null}
    </div>
  );
}

function NotificationBell() {
  const { items, unread } = useStore(notificationsStore);
  const [open, setOpen] = useState(false);
  const panelRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const onClick = (event: MouseEvent) => {
      if (panelRef.current && !panelRef.current.contains(event.target as Node)) setOpen(false);
    };
    window.addEventListener('mousedown', onClick);
    return () => window.removeEventListener('mousedown', onClick);
  }, []);

  return (
    <div ref={panelRef} className="relative">
      <IconButton
        label="Notifications"
        onClick={() => {
          setOpen((current) => !current);
          markNotificationsRead();
        }}
      >
        <Bell className="size-4" />
        {unread > 0 ? (
          <span className="absolute right-1 top-1 flex min-w-4 items-center justify-center rounded-full bg-accent px-1 text-[9px] font-semibold text-white">
            {unread > 9 ? '9+' : unread}
          </span>
        ) : null}
      </IconButton>
      {open ? (
        <div className="gs-card gs-shadow-md absolute right-0 top-10 z-30 w-96 overflow-hidden">
          <div className="flex items-center justify-between border-b border-line px-4 py-2.5">
            <h3 className="text-xs font-semibold text-fg">Notifications</h3>
            <button type="button" onClick={() => clearNotifications()} className="text-[11px] text-fg-3 hover:text-fg">
              Clear
            </button>
          </div>
          {items.length === 0 ? (
            <p className="px-4 py-8 text-center text-xs text-fg-3">Nothing here yet.</p>
          ) : (
            <ul className="max-h-96 overflow-y-auto">
              {items.slice(0, 30).map((notification) => (
                <li key={notification.id} className="border-b border-line px-4 py-3 last:border-b-0">
                  <div className="flex items-start gap-2.5">
                    <span className="mt-0.5 shrink-0">
                      <NotificationIcon kind={notification.kind} />
                    </span>
                    <div className="min-w-0 flex-1">
                      <p className="text-xs font-medium text-fg">{notification.title}</p>
                      <p className="mt-0.5 line-clamp-2 text-[11px] leading-relaxed text-fg-2">{notification.body}</p>
                      <p className="mt-1 text-[10px] text-fg-3">{formatDateTime(notification.created_at)}</p>
                      {notification.actions.length > 0 ? (
                        <div className="mt-2 flex flex-wrap gap-2">
                          {notification.actions.map((action) => (
                            <button
                              key={action.kind}
                              type="button"
                              onClick={() => {
                                runAction(action);
                                setOpen(false);
                              }}
                              className="text-[11px] font-medium text-accent hover:underline"
                            >
                              {action.label}
                            </button>
                          ))}
                        </div>
                      ) : null}
                    </div>
                  </div>
                </li>
              ))}
            </ul>
          )}
        </div>
      ) : null}
    </div>
  );
}

function WindowControls() {
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    const onResize = () => setMaximized(window.outerWidth >= window.screen.availWidth - 8 && window.outerHeight >= window.screen.availHeight - 8);
    onResize();
    window.addEventListener('resize', onResize);
    return () => window.removeEventListener('resize', onResize);
  }, []);
  const call = (action: () => Promise<void>) => () => void action().catch(() => undefined);
  return (
    <div className="ml-1 flex items-center">
      <button type="button" aria-label="Minimize" title="Minimize" onClick={call(api.windowMinimize)} className="flex h-8 w-11 items-center justify-center text-fg-2 transition-colors hover:bg-surface-3 hover:text-fg">
        <Minus className="size-3.5" />
      </button>
      <button type="button" aria-label={maximized ? 'Restore' : 'Maximize'} title={maximized ? 'Restore' : 'Maximize'} onClick={call(api.windowToggleMaximize)} className="flex h-8 w-11 items-center justify-center text-fg-2 transition-colors hover:bg-surface-3 hover:text-fg">
        {maximized ? <Copy className="size-3 rotate-180" /> : <Square className="size-3" />}
      </button>
      <button type="button" aria-label="Close" title="Close" onClick={call(api.windowClose)} className="flex h-8 w-11 items-center justify-center text-fg-2 transition-colors hover:bg-danger hover:text-white">
        <X className="size-4" />
      </button>
    </div>
  );
}

export function TopBar() {
  const { page } = useStore(uiStore);
  const queue = useStore(queueStore);
  const active = queue.items.filter((item) => item.status === 'active').length;
  const speed = totalSpeed(queue.progress);
  const meta = PAGE_TITLES[page];

  return (
    <header
      data-tauri-drag-region
      onDoubleClick={(event) => {
        if ((event.target as HTMLElement).hasAttribute('data-tauri-drag-region')) void api.windowToggleMaximize();
      }}
      className="flex h-16 shrink-0 items-center gap-4 border-b border-line bg-surface/60 px-4"
    >
      <div data-tauri-drag-region className="min-w-0 flex-1">
        <h1 className="truncate text-base font-semibold text-fg">{meta.title}</h1>
        <p className="truncate text-xs text-fg-3">{meta.subtitle}</p>
      </div>
      <SearchBox />
      <button
        type="button"
        onClick={() => navigate('queue')}
        className={cx(
          'hidden h-8 items-center gap-2 rounded-full border px-3 text-xs font-medium transition-colors lg:inline-flex',
          active > 0 ? 'border-accent/30 bg-accent/12 text-accent' : 'border-line bg-surface-2 text-fg-3 hover:text-fg',
        )}
      >
        <span className={cx('size-1.5 rounded-full', active > 0 ? 'animate-pulse bg-accent-2' : 'bg-fg-3/50')} />
        {active > 0 ? `${active} active · ${formatSpeed(speed)}` : 'No active downloads'}
      </button>
      <NotificationBell />
      <IconButton label="Settings" onClick={() => navigate('settings')}>
        <Settings className="size-4" />
      </IconButton>
      <WindowControls />
    </header>
  );
}

export function useQuitConfirmation(): void {
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    void onEvent(events.confirmQuit, () => {
      void confirmDialog({
        title: 'Downloads are still running',
        body: 'Quitting GS Downloader stops them. You can keep the application running in the notification area instead.',
        confirmLabel: 'Quit anyway',
        cancelLabel: 'Keep downloading',
        danger: true,
      }).then((quit) => {
        if (quit) void api.appQuit().catch(() => undefined);
      });
    }).then((stop) => {
      unlisten = stop;
    });
    return () => unlisten?.();
  }, []);
}
