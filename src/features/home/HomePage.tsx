import { useCallback, useEffect, useState } from 'react';
import {
  ArrowRight,
  CheckCircle2,
  ClipboardPaste,
  Download,
  FolderOpen,
  HardDriveDownload,
  Sparkles,
  TrendingUp,
} from 'lucide-react';
import { DestinationPicker } from '../../components/shared/DestinationPicker';
import { DownloadRow } from '../../components/shared/DownloadCard';
import { ErrorNotice } from '../../components/shared/ErrorNotice';
import { PlatformIcon } from '../../components/shared/PlatformIcon';
import { Thumbnail } from '../../components/shared/Thumbnail';
import { UrlInput } from '../../components/shared/UrlInput';
import { Card, CardBody, CardHeader } from '../../components/ui/Card';
import { EmptyState } from '../../components/ui/EmptyState';
import { Field, Select } from '../../components/ui/inputs';
import { Modal } from '../../components/ui/overlays';
import { Badge, Button, cx } from '../../components/ui/primitives';
import { api, errorMessage, events, toAppError } from '../../lib/ipc';
import { formatBytes, formatDateTime, formatSpeed } from '../../lib/format';
import { useBackendEvent } from '../../lib/hooks';
import { useStore } from '../../lib/store';
import type { AppError, DestinationDefaults, DestinationInfo, HistoryEntry, HistoryStats, MediaInfo } from '../../lib/types';
import { analysisStore } from '../../stores/analysis';
import { pushToast } from '../../stores/notifications';
import { queueStore, totalSpeed } from '../../stores/queue';
import { settingsStore, updateSettings } from '../../stores/settings';
import { navigate } from '../../stores/ui';

const QUALITY_OPTIONS = [
  { value: 'best', label: 'Best available' },
  { value: '2160', label: '2160p (4K)' },
  { value: '1440', label: '1440p (QHD)' },
  { value: '1080', label: '1080p (Full HD)' },
  { value: '720', label: '720p (HD)' },
  { value: '480', label: '480p' },
  { value: '360', label: '360p' },
  { value: '240', label: '240p' },
  { value: '144', label: '144p' },
  { value: 'audio', label: 'Audio only' },
];

const VIDEO_FORMATS = [
  { value: 'auto', label: 'Automatic' },
  { value: 'mp4', label: 'MP4' },
  { value: 'mkv', label: 'MKV' },
  { value: 'webm', label: 'WebM' },
];

const AUDIO_FORMATS = [
  { value: 'mp3', label: 'MP3' },
  { value: 'm4a', label: 'M4A' },
  { value: 'wav', label: 'WAV' },
  { value: 'flac', label: 'FLAC' },
  { value: 'original', label: 'Original audio' },
];

function StatCard({ icon, label, value, hint }: { icon: React.ReactNode; label: string; value: string; hint?: string }) {
  return (
    <Card className="p-4">
      <div className="flex items-center justify-between">
        <span className="text-xs font-medium text-fg-3">{label}</span>
        <span className="flex size-7 items-center justify-center rounded-lg bg-accent/12 text-accent">{icon}</span>
      </div>
      <p className="mt-2 text-xl font-semibold tabular-nums text-fg">{value}</p>
      {hint ? <p className="mt-0.5 text-[11px] text-fg-3">{hint}</p> : null}
    </Card>
  );
}

function WeekChart({ stats }: { stats: HistoryStats }) {
  const max = Math.max(1, ...stats.last_7_days.map((day) => day.bytes));
  return (
    <div className="mt-3 flex h-16 items-end gap-1.5" aria-label="Downloaded data per day over the last week">
      {stats.last_7_days.map((day) => {
        const height = day.bytes > 0 ? Math.max(8, Math.round((day.bytes / max) * 64)) : 3;
        const label = new Date(`${day.date}T00:00:00`).toLocaleDateString(undefined, { weekday: 'short' });
        return (
          <div key={day.date} className="flex flex-1 flex-col items-center gap-1" title={`${label}: ${formatBytes(day.bytes)}`}>
            <div className="flex h-16 w-full items-end justify-center">
              <div
                className={cx('w-full max-w-6 rounded-t-md transition-[height]', day.bytes > 0 ? 'gs-progress-fill' : 'bg-surface-3')}
                style={{ height }}
              />
            </div>
            <span className="text-[10px] text-fg-3">{label.slice(0, 2)}</span>
          </div>
        );
      })}
    </div>
  );
}

export default function HomePage() {
  const settings = useStore(settingsStore).settings;
  const queue = useStore(queueStore);
  const [url, setUrl] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<AppError | null>(null);
  const [stats, setStats] = useState<HistoryStats | null>(null);
  const [recent, setRecent] = useState<HistoryEntry[]>([]);
  const [dest, setDest] = useState<DestinationDefaults | null>(null);
  const [pendingFile, setPendingFile] = useState<MediaInfo | null>(null);

  const refresh = useCallback(async () => {
    const [historyStats, recentEntries, defaults] = await Promise.all([api.historyStats(), api.historyRecent(6), api.destinationDefaults()]);
    setStats(historyStats);
    setRecent(recentEntries);
    setDest(defaults);
  }, []);

  useEffect(() => {
    void refresh().catch(() => undefined);
  }, [refresh]);
  useBackendEvent(events.historyChanged, () => void refresh().catch(() => undefined));

  const addDirect = async (info: MediaInfo, dir: string) => {
    await api.queueAdd([{ url: info.source_url, dest_dir: dir, info, force_direct: true }]);
    pushToast({ kind: 'success', title: 'Added to queue', body: info.title });
    setUrl('');
    setPendingFile(null);
  };

  const start = async () => {
    const link = url.trim();
    if (!link || busy) return;
    setBusy(true);
    setError(null);
    try {
      const info = await api.analyzeUrl(link);
      if (info.kind === 'file') {
        const defaults = await api.destinationDefaults();
        setDest(defaults);
        if (!defaults.effective.exists || !defaults.effective.writable) {
          setPendingFile(info);
        } else {
          await addDirect(info, defaults.effective_dir);
        }
      } else {
        analysisStore.set({ url: link, info, loading: false, error: null });
        navigate('downloader');
      }
    } catch (cause) {
      setError(toAppError(cause));
    } finally {
      setBusy(false);
    }
  };

  const confirmFolderAndDownload = async () => {
    if (!pendingFile || !dest) return;
    setBusy(true);
    try {
      const ensured = await api.destinationEnsure(dest.effective_dir, true);
      await addDirect(pendingFile, ensured.path);
    } catch (cause) {
      setError(toAppError(cause));
      setPendingFile(null);
    } finally {
      setBusy(false);
    }
  };

  const setQuick = (patch: Record<string, unknown>) => {
    void updateSettings({ downloads: patch }).catch((cause) =>
      pushToast({ kind: 'error', title: 'Setting not saved', body: errorMessage(cause) }),
    );
  };

  const active = queue.items.filter((item) => item.status === 'active' || item.status === 'queued');
  const speed = totalSpeed(queue.progress);
  const firstRun = stats !== null && stats.total === 0 && queue.items.length === 0;
  const successRate = stats && stats.completed + stats.failed > 0 ? Math.round((stats.completed / (stats.completed + stats.failed)) * 100) : null;
  const weekBytes = stats ? stats.last_7_days.reduce((sum, day) => sum + day.bytes, 0) : 0;

  return (
    <div className="space-y-5">
      <Card className="relative overflow-hidden p-6">
        <div className="pointer-events-none absolute -right-24 -top-24 size-72 rounded-full bg-accent/12 blur-3xl" />
        <div className="relative">
          <div className="mb-4 flex items-center gap-2">
            <Badge tone="accent">
              <Sparkles className="size-3" /> Your Media. Your Control.
            </Badge>
          </div>
          <h2 className="text-xl font-semibold tracking-tight text-fg">What would you like to download?</h2>
          <p className="mt-1 text-sm text-fg-2">
            Paste a video, audio or file link. GS Downloader shows you exactly what is available before anything is saved.
          </p>
          <div className="mt-4 flex flex-col gap-3 sm:flex-row">
            <div className="min-w-0 flex-1">
              <UrlInput value={url} onChange={setUrl} onSubmit={() => void start()} loading={busy} autoFocus />
            </div>
            <Button size="lg" variant="primary" icon={<Download className="size-4" />} onClick={() => void start()} loading={busy} disabled={!url.trim()}>
              Download
            </Button>
          </div>
          {error ? <ErrorNotice error={error} className="mt-3" /> : null}
          <p className="mt-3 text-[11px] text-fg-3">
            Downloads start only when you press Download. Nothing is saved without your go-ahead.
          </p>
        </div>
      </Card>

      {firstRun ? (
        <Card>
          <EmptyState
            icon={<ClipboardPaste className="size-6" />}
            title="Welcome to GS Downloader"
            description="Copy a link from your browser, paste it above, choose the quality and the folder, and the download appears in your queue. Finished downloads are listed here and in History."
            action={
              <Button
                variant="primary"
                icon={<ClipboardPaste className="size-4" />}
                onClick={() => {
                  void api
                    .readClipboardText()
                    .then((text) => {
                      if (text) setUrl(text.trim());
                    })
                    .catch(() => undefined);
                }}
              >
                Paste from clipboard
              </Button>
            }
          />
        </Card>
      ) : null}

      <div className="grid grid-cols-2 gap-4 xl:grid-cols-4">
        <StatCard icon={<HardDriveDownload className="size-4" />} label="Total downloaded" value={stats ? formatBytes(stats.total_bytes) : '—'} hint={stats ? `${stats.total} record${stats.total === 1 ? '' : 's'} in history` : undefined} />
        <StatCard icon={<CheckCircle2 className="size-4" />} label="Completed" value={stats ? String(stats.completed) : '—'} hint={successRate !== null ? `${successRate}% success rate` : 'No downloads yet'} />
        <StatCard icon={<Download className="size-4" />} label="Active now" value={String(active.length)} hint={active.length > 0 ? formatSpeed(speed) : 'Queue is idle'} />
        <StatCard icon={<TrendingUp className="size-4" />} label="Last 7 days" value={stats ? formatBytes(weekBytes) : '—'} hint="Completed downloads" />
      </div>

      <div className="grid gap-5 lg:grid-cols-3">
        <div className="space-y-5 lg:col-span-2">
          <Card>
            <CardHeader
              title="Active downloads"
              description={active.length > 0 ? `${active.length} in the queue` : 'Nothing is downloading right now'}
              actions={
                <Button size="sm" variant="ghost" icon={<ArrowRight className="size-3.5" />} onClick={() => navigate('queue')}>
                  Open queue
                </Button>
              }
            />
            {active.length === 0 ? (
              <CardBody>
                <p className="py-4 text-center text-xs text-fg-3">Start a download and it will appear here with live progress.</p>
              </CardBody>
            ) : (
              <div className="divide-y divide-line">
                {active.slice(0, 6).map((item) => (
                  <DownloadRow key={item.id} item={item} progress={queue.progress[item.id]} />
                ))}
              </div>
            )}
          </Card>

          <Card>
            <CardHeader
              title="Recent downloads"
              description="Finished, failed and cancelled downloads"
              actions={
                <Button size="sm" variant="ghost" icon={<ArrowRight className="size-3.5" />} onClick={() => navigate('history')}>
                  View history
                </Button>
              }
            />
            {recent.length === 0 ? (
              <CardBody>
                <p className="py-4 text-center text-xs text-fg-3">Your download history is empty.</p>
              </CardBody>
            ) : (
              <div className="divide-y divide-line">
                {recent.map((entry) => (
                  <div key={entry.id} className="flex items-center gap-3 px-4 py-2.5">
                    <Thumbnail path={entry.thumbnail} name={entry.filename} alt="" className="h-9 w-16 shrink-0 rounded-md" />
                    <div className="min-w-0 flex-1">
                      <p className="truncate text-xs font-medium text-fg">{entry.title}</p>
                      <p className="flex items-center gap-1.5 truncate text-[11px] text-fg-3">
                        <PlatformIcon platform={entry.kind === 'direct' ? 'direct' : entry.platform} className="size-3" />
                        {formatDateTime(entry.downloaded_at)}
                        {entry.file_size ? ` · ${formatBytes(entry.file_size)}` : ''}
                      </p>
                    </div>
                    <Badge tone={entry.status === 'completed' ? 'success' : entry.status === 'failed' ? 'danger' : 'neutral'}>{entry.status}</Badge>
                    {entry.file_exists ? (
                      <Button size="sm" variant="ghost" icon={<FolderOpen className="size-3.5" />} onClick={() => void api.historyOpenFolder(entry.id).catch((cause) => pushToast({ kind: 'error', title: 'Could not open the folder', body: errorMessage(cause) }))}>
                        Folder
                      </Button>
                    ) : null}
                  </div>
                ))}
              </div>
            )}
          </Card>
        </div>

        <div className="space-y-5">
          <Card>
            <CardHeader title="Quick download settings" description="Defaults for new downloads" />
            <CardBody className="space-y-4">
              <Field label="Quality" htmlFor="quick-quality">
                <Select
                  id="quick-quality"
                  value={settings?.downloads.default_quality ?? 'best'}
                  onChange={(value) => setQuick({ default_quality: value })}
                  options={QUALITY_OPTIONS}
                />
              </Field>
              {settings?.downloads.default_quality === 'audio' ? (
                <Field label="Audio format" htmlFor="quick-audio">
                  <Select
                    id="quick-audio"
                    value={settings.downloads.default_audio_format}
                    onChange={(value) => setQuick({ default_audio_format: value })}
                    options={AUDIO_FORMATS}
                  />
                </Field>
              ) : (
                <Field label="Video format" htmlFor="quick-format">
                  <Select
                    id="quick-format"
                    value={settings?.downloads.default_video_format ?? 'auto'}
                    onChange={(value) => setQuick({ default_video_format: value })}
                    options={VIDEO_FORMATS}
                  />
                </Field>
              )}
              {dest ? (
                <DestinationPicker
                  value={dest.effective_dir}
                  onChange={(path: string, info: DestinationInfo) => {
                    setDest((current) => (current ? { ...current, effective_dir: path, effective: info } : current));
                    void api.destinationDefaults().then(setDest).catch(() => undefined);
                  }}
                />
              ) : null}
              <Button variant="ghost" size="sm" className="w-full" onClick={() => navigate('settings')}>
                All download settings
              </Button>
            </CardBody>
          </Card>

          {stats ? (
            <Card>
              <CardHeader title="This week" description="Data downloaded per day" />
              <CardBody>
                <WeekChart stats={stats} />
              </CardBody>
            </Card>
          ) : null}
        </div>
      </div>

      <Modal
        open={pendingFile !== null}
        onClose={() => setPendingFile(null)}
        title="Choose where to save this file"
        description="The folder does not exist yet. Confirm to create it, or pick another location."
        footer={
          <>
            <Button variant="ghost" onClick={() => setPendingFile(null)}>
              Cancel
            </Button>
            <Button variant="primary" onClick={() => void confirmFolderAndDownload()} loading={busy}>
              Create folder and download
            </Button>
          </>
        }
      >
        {pendingFile ? (
          <div className="space-y-4">
            <p className="text-sm text-fg">
              {pendingFile.title}
              {pendingFile.file_size ? <span className="text-fg-3"> · {formatBytes(pendingFile.file_size)}</span> : null}
            </p>
            {dest ? (
              <DestinationPicker
                value={dest.effective_dir}
                onChange={(path, info) => setDest((current) => (current ? { ...current, effective_dir: path, effective: info } : current))}
              />
            ) : null}
          </div>
        ) : null}
      </Modal>
    </div>
  );
}
