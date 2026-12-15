import { useEffect, useState } from 'react';
import { CheckCircle2, Download, FileText, FolderOpen, RefreshCw, ScrollText, ShieldAlert, Wrench, XCircle } from 'lucide-react';
import { Card, CardBody, CardHeader } from '../../components/ui/Card';
import { Modal } from '../../components/ui/overlays';
import { Badge, Button, cx, Spinner } from '../../components/ui/primitives';
import { api, errorMessage, events, toAppError } from '../../lib/ipc';
import { useBackendEvent } from '../../lib/hooks';
import { useStore } from '../../lib/store';
import type { AppError, LogEntry, ToolStatus, ToolUpdateInfo, UpdateInfo } from '../../lib/types';
import { appStore, refreshDependencies } from '../../stores/app';
import { confirmDialog } from '../../stores/dialog';
import { pushToast } from '../../stores/notifications';
import { resetSettings } from '../../stores/settings';

function ToolRow({ tool }: { tool: ToolStatus }) {
  return (
    <div className="flex items-start justify-between gap-4 py-2.5 first:pt-0 last:pb-0">
      <div className="min-w-0">
        <p className="flex items-center gap-2 text-sm font-medium text-fg">
          {tool.available ? <CheckCircle2 className="size-4 text-success" /> : <XCircle className="size-4 text-danger" />}
          {tool.name}
        </p>
        <p className="mt-0.5 select-text break-all text-[11px] text-fg-3">{tool.path ?? tool.error ?? 'Not found'}</p>
      </div>
      <div className="flex shrink-0 items-center gap-2">
        {tool.version ? <span className="text-xs tabular-nums text-fg-2">{tool.version}</span> : null}
        {tool.source ? <Badge tone="neutral">{tool.source.replace('_', ' ')}</Badge> : null}
      </div>
    </div>
  );
}

const LEVEL_TONE: Record<LogEntry['level'], string> = {
  debug: 'text-fg-3',
  info: 'text-info',
  warn: 'text-warning',
  error: 'text-danger',
};

export function AdvancedSection() {
  const { info, dependencies } = useStore(appStore);
  const [checking, setChecking] = useState(false);
  const [update, setUpdate] = useState<UpdateInfo | null>(null);
  const [updateError, setUpdateError] = useState<AppError | null>(null);
  const [installing, setInstalling] = useState(false);
  const [progress, setProgress] = useState<{ downloaded: number; total: number | null } | null>(null);
  const [logsOpen, setLogsOpen] = useState(false);
  const [logs, setLogs] = useState<LogEntry[]>([]);
  const [ytdlp, setYtdlp] = useState<ToolUpdateInfo | null>(null);
  const [checkingYtdlp, setCheckingYtdlp] = useState(false);
  const [updatingYtdlp, setUpdatingYtdlp] = useState(false);
  const [ytdlpProgress, setYtdlpProgress] = useState<{ downloaded: number; total: number | null } | null>(null);
  const [ytdlpError, setYtdlpError] = useState<string | null>(null);

  useEffect(() => {
    if (!dependencies) {
      setChecking(true);
      void refreshDependencies()
        .catch(() => undefined)
        .finally(() => setChecking(false));
    }
  }, [dependencies]);

  useBackendEvent<{ downloaded: number; total: number | null; done: boolean }>(events.updateProgress, (payload) => {
    setProgress(payload.done ? null : { downloaded: payload.downloaded, total: payload.total });
  });

  const check = async () => {
    setChecking(true);
    try {
      await refreshDependencies();
    } catch (cause) {
      pushToast({ kind: 'error', title: 'Dependency check failed', body: errorMessage(cause) });
    } finally {
      setChecking(false);
    }
  };

  const checkUpdate = async () => {
    setUpdateError(null);
    try {
      setUpdate(await api.checkAppUpdate());
    } catch (cause) {
      setUpdate(null);
      setUpdateError(toAppError(cause));
    }
  };

  const install = async () => {
    const confirmed = await confirmDialog({
      title: 'Install the update?',
      body: 'GS Downloader downloads the update, verifies its signature, installs it and restarts. Your settings and history are preserved.',
      confirmLabel: 'Install and restart',
    });
    if (!confirmed) return;
    setInstalling(true);
    try {
      await api.installAppUpdate();
    } catch (cause) {
      setUpdateError(toAppError(cause));
      setInstalling(false);
    }
  };

  useBackendEvent<{ downloaded: number; total: number | null }>(events.toolsUpdateProgress, (payload) => {
    setYtdlpProgress(payload);
  });

  const checkYtdlp = async () => {
    setCheckingYtdlp(true);
    setYtdlpError(null);
    try {
      setYtdlp(await api.checkYtdlpUpdate());
    } catch (cause) {
      setYtdlp(null);
      setYtdlpError(errorMessage(cause));
    } finally {
      setCheckingYtdlp(false);
    }
  };

  const installYtdlp = async () => {
    setUpdatingYtdlp(true);
    setYtdlpError(null);
    try {
      const version = await api.updateYtdlp();
      pushToast({ kind: 'success', title: `yt-dlp updated to ${version}` });
      await refreshDependencies();
      setYtdlp((current) => (current ? { ...current, current_version: version, update_available: false } : current));
    } catch (cause) {
      setYtdlpError(errorMessage(cause));
    } finally {
      setUpdatingYtdlp(false);
      setYtdlpProgress(null);
    }
  };

  const openLogs = async () => {
    setLogsOpen(true);
    try {
      setLogs(await api.getLogs(500));
    } catch (cause) {
      pushToast({ kind: 'error', title: 'Logs could not be read', body: errorMessage(cause) });
    }
  };

  const exportDiagnostics = async () => {
    try {
      const path = await api.exportDiagnostics();
      pushToast({ kind: 'success', title: 'Diagnostics exported', body: path });
    } catch (cause) {
      pushToast({ kind: 'error', title: 'Diagnostics could not be exported', body: errorMessage(cause) });
    }
  };

  const reset = async () => {
    const confirmed = await confirmDialog({
      title: 'Reset all settings?',
      body: 'Every preference returns to its default. Downloads and history are not affected.',
      confirmLabel: 'Reset settings',
      danger: true,
    });
    if (!confirmed) return;
    try {
      await resetSettings();
      pushToast({ kind: 'success', title: 'Settings reset' });
    } catch (cause) {
      pushToast({ kind: 'error', title: 'Settings could not be reset', body: errorMessage(cause) });
    }
  };

  return (
    <div className="space-y-4">
      <Card>
        <CardHeader
          title="Dependencies"
          description="The media tools bundled with GS Downloader"
          icon={<Wrench className="size-4" />}
          actions={
            <Button size="sm" icon={<RefreshCw className={cx('size-3.5', checking && 'animate-spin')} />} onClick={() => void check()} disabled={checking}>
              Check
            </Button>
          }
        />
        <CardBody>
          {dependencies ? (
            <div className="divide-y divide-line">
              <ToolRow tool={dependencies.ytdlp} />
              <ToolRow tool={dependencies.ffmpeg} />
              <ToolRow tool={dependencies.ffprobe} />
            </div>
          ) : (
            <p className="flex items-center gap-2 text-xs text-fg-3">
              <Spinner /> Checking…
            </p>
          )}
        </CardBody>
      </Card>

      <Card>
        <CardHeader
          title="yt-dlp"
          description="The media extractor bundled with GS Downloader"
          icon={<Download className="size-4" />}
        />
        <CardBody className="space-y-3">
          <div className="flex flex-wrap items-center gap-2">
            <Button size="sm" onClick={() => void checkYtdlp()} disabled={checkingYtdlp}>
              Check for yt-dlp updates
            </Button>
            {ytdlp?.update_available && ytdlp.supported ? (
              <Button size="sm" variant="primary" onClick={() => void installYtdlp()} loading={updatingYtdlp}>
                Update to {ytdlp.latest_version}
              </Button>
            ) : null}
            {ytdlp && !ytdlp.update_available ? <span className="text-xs text-fg-2">yt-dlp is up to date ({ytdlp.current_version}).</span> : null}
            {ytdlp && !ytdlp.supported ? <span className="text-xs text-fg-2">Updating is only available in the Windows build.</span> : null}
          </div>
          {ytdlpProgress ? (
            <p className="text-xs tabular-nums text-fg-2">
              Downloading yt-dlp… {Math.round(ytdlpProgress.downloaded / 1024 / 1024)} MB
              {ytdlpProgress.total ? ` of ${Math.round(ytdlpProgress.total / 1024 / 1024)} MB` : ''}
            </p>
          ) : null}
          {ytdlpError ? <p className="text-xs text-danger">{ytdlpError}</p> : null}
          <p className="text-[11px] leading-relaxed text-fg-3">
            The update is downloaded from the official yt-dlp release and installed only when its SHA-256 matches the checksum published with that release.
          </p>
        </CardBody>
      </Card>

      <Card>
        <CardHeader title="Application updates" description={info ? `Installed version ${info.version}` : undefined} icon={<Download className="size-4" />} />
        <CardBody className="space-y-3">
          <div className="flex flex-wrap items-center gap-2">
            <Button size="sm" onClick={() => void checkUpdate()}>
              Check for updates
            </Button>
            {update?.available ? (
              <Button size="sm" variant="primary" onClick={() => void install()} loading={installing}>
                Install version {update.version}
              </Button>
            ) : null}
            {update && !update.available ? <span className="text-xs text-fg-2">You are running the latest version.</span> : null}
          </div>
          {progress ? (
            <p className="text-xs tabular-nums text-fg-2">
              Downloading update… {Math.round(progress.downloaded / 1024 / 1024)} MB
              {progress.total ? ` of ${Math.round(progress.total / 1024 / 1024)} MB` : ''}
            </p>
          ) : null}
          {update?.notes ? <p className="whitespace-pre-line text-xs leading-relaxed text-fg-2">{update.notes}</p> : null}
          {updateError ? (
            <p className="flex items-start gap-2 rounded-lg border border-warning/25 bg-warning/8 px-3 py-2 text-xs text-warning">
              <ShieldAlert className="mt-0.5 size-3.5 shrink-0" />
              <span>
                {updateError.message}
                {updateError.suggestion ? ` ${updateError.suggestion}` : ''}
              </span>
            </p>
          ) : null}
          <p className="text-[11px] leading-relaxed text-fg-3">
            Updates are only installed after their signature has been verified. Unverified downloads are never executed.
          </p>
        </CardBody>
      </Card>

      <Card>
        <CardHeader title="Diagnostics" description="Logs stay on this computer" icon={<ScrollText className="size-4" />} />
        <CardBody className="space-y-3">
          <div className="flex flex-wrap gap-2">
            <Button size="sm" icon={<ScrollText className="size-3.5" />} onClick={() => void openLogs()}>
              View logs
            </Button>
            <Button size="sm" icon={<FolderOpen className="size-3.5" />} onClick={() => void api.openLogFolder().catch((cause) => pushToast({ kind: 'error', title: 'Could not open the folder', body: errorMessage(cause) }))}>
              Open log folder
            </Button>
            <Button size="sm" icon={<FileText className="size-3.5" />} onClick={() => void exportDiagnostics()}>
              Export diagnostics
            </Button>
          </div>
          {info ? (
            <dl className="grid grid-cols-[7rem_1fr] gap-x-3 gap-y-1 text-[11px]">
              <dt className="text-fg-3">Data folder</dt>
              <dd className="select-text break-all text-fg-2">{info.data_dir}</dd>
              <dt className="text-fg-3">Database</dt>
              <dd className="select-text break-all text-fg-2">{info.database_path}</dd>
              <dt className="text-fg-3">Cache folder</dt>
              <dd className="select-text break-all text-fg-2">{info.cache_dir}</dd>
            </dl>
          ) : null}
          <div className="pt-1">
            <Button size="sm" variant="danger" onClick={() => void reset()}>
              Reset all settings
            </Button>
          </div>
        </CardBody>
      </Card>

      <Modal
        open={logsOpen}
        onClose={() => setLogsOpen(false)}
        title="Application log"
        description="Recent entries. Links are shown without their query strings."
        size="lg"
        footer={
          <>
            <Button
              variant="ghost"
              onClick={() => {
                void api.clearLogs();
                setLogs([]);
              }}
            >
              Clear view
            </Button>
            <Button variant="primary" onClick={() => setLogsOpen(false)}>
              Close
            </Button>
          </>
        }
      >
        {logs.length === 0 ? (
          <p className="py-6 text-center text-xs text-fg-3">No log entries.</p>
        ) : (
          <pre className="select-text whitespace-pre-wrap break-words font-mono text-[11px] leading-relaxed text-fg-2">
            {logs.map((entry) => (
              <span key={`${entry.timestamp}-${entry.module}-${entry.message}`} className="block">
                <span className="text-fg-3">{entry.timestamp.slice(11, 23)} </span>
                <span className={LEVEL_TONE[entry.level]}>{entry.level.toUpperCase().padEnd(5)} </span>
                <span className="text-fg-3">{entry.module}: </span>
                {entry.message}
              </span>
            ))}
          </pre>
        )}
      </Modal>
    </div>
  );
}
