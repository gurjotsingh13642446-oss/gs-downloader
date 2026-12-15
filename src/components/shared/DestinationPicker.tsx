import { useEffect, useState } from 'react';
import { Folder, FolderPlus, Pencil, Star } from 'lucide-react';
import { api, toAppError } from '../../lib/ipc';
import { formatBytes } from '../../lib/format';
import type { AppError, DestinationInfo } from '../../lib/types';
import { Input } from '../ui/inputs';
import { Button, cx, IconButton } from '../ui/primitives';
import { ErrorNotice } from './ErrorNotice';

/** Shows the full destination path and lets the user change it, create it, or make it the default. */
export function DestinationPicker({
  value,
  onChange,
  label = 'Save to',
  className,
}: {
  value: string;
  onChange: (path: string, info: DestinationInfo) => void;
  label?: string;
  className?: string;
}) {
  const [info, setInfo] = useState<DestinationInfo | null>(null);
  const [error, setError] = useState<AppError | null>(null);
  const [busy, setBusy] = useState(false);
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(value);

  useEffect(() => {
    setDraft(value);
    let cancelled = false;
    void api
      .destinationDescribe(value)
      .then((described) => {
        if (!cancelled) {
          setInfo(described);
          setError(null);
        }
      })
      .catch((cause) => {
        if (!cancelled) setError(toAppError(cause));
      });
    return () => {
      cancelled = true;
    };
  }, [value]);

  const choose = async () => {
    setBusy(true);
    try {
      const picked = await api.pickFolder('Choose a download folder', value);
      if (picked) {
        setInfo(picked);
        setError(null);
        onChange(picked.path, picked);
      }
    } catch (cause) {
      setError(toAppError(cause));
    } finally {
      setBusy(false);
    }
  };

  const create = async () => {
    setBusy(true);
    try {
      const ensured = await api.destinationEnsure(value, true);
      setInfo(ensured);
      setError(null);
      onChange(ensured.path, ensured);
    } catch (cause) {
      setError(toAppError(cause));
    } finally {
      setBusy(false);
    }
  };

  const makeDefault = async () => {
    setBusy(true);
    try {
      const updated = await api.destinationSetDefault(value, false);
      setInfo(updated);
      setError(null);
    } catch (cause) {
      setError(toAppError(cause));
    } finally {
      setBusy(false);
    }
  };

  const applyDraft = () => {
    const path = draft.trim();
    setEditing(false);
    if (path && path !== value) onChange(path, info ?? { path, exists: false, is_dir: false, writable: false, is_default: false, is_last_used: false, free_bytes: null });
  };

  return (
    <div className={cx('rounded-xl border border-line bg-surface-2/60 p-3', className)}>
      <div className="flex items-start gap-3">
        <span className="mt-0.5 flex size-8 shrink-0 items-center justify-center rounded-lg bg-accent/12 text-accent">
          <Folder className="size-4" />
        </span>
        <div className="min-w-0 flex-1">
          <p className="text-[11px] font-medium uppercase tracking-wide text-fg-3">{label}</p>
          {editing ? (
            <div className="mt-1 flex gap-2">
              <Input
                value={draft}
                onChange={(event) => setDraft(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === 'Enter') applyDraft();
                  if (event.key === 'Escape') setEditing(false);
                }}
                aria-label="Destination folder path"
                autoFocus
                spellCheck={false}
              />
              <Button size="sm" variant="primary" onClick={applyDraft}>
                Use
              </Button>
            </div>
          ) : (
            <p className="mt-0.5 select-text truncate text-sm text-fg" title={value}>
              {value}
            </p>
          )}
          <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] text-fg-3">
            {info?.exists && info.writable ? (
              <span>{info.free_bytes !== null && info.free_bytes !== undefined ? `${formatBytes(info.free_bytes)} free` : 'Writable'}</span>
            ) : null}
            {info?.is_default ? <span className="text-accent">Default folder</span> : null}
            {!info?.is_default && info?.is_last_used ? <span>Last used</span> : null}
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-1">
          <IconButton label="Type a folder path" onClick={() => setEditing((current) => !current)}>
            <Pencil className="size-3.5" />
          </IconButton>
          {info?.exists && !info.is_default ? (
            <IconButton label="Set as default folder" onClick={() => void makeDefault()} disabled={busy}>
              <Star className="size-3.5" />
            </IconButton>
          ) : null}
          <Button size="sm" onClick={() => void choose()} loading={busy}>
            Change…
          </Button>
        </div>
      </div>
      {info && !info.exists ? (
        <div className="mt-3 flex items-center justify-between gap-3 rounded-lg border border-warning/25 bg-warning/8 px-3 py-2 text-xs text-warning">
          <span>This folder does not exist yet.</span>
          <Button size="sm" variant="subtle" icon={<FolderPlus className="size-3.5" />} onClick={() => void create()} loading={busy}>
            Create folder
          </Button>
        </div>
      ) : null}
      {info && info.exists && !info.writable ? (
        <p className="mt-2 text-xs text-danger">GS Downloader cannot write to this folder.</p>
      ) : null}
      {error ? <ErrorNotice error={error} compact className="mt-2" /> : null}
    </div>
  );
}
