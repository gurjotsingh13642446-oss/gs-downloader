import { useCallback, useEffect, useRef, useState } from 'react';
import { CheckCircle2, Film, FolderOpen, Loader2, Play, Plus, Trash2, X, XCircle } from 'lucide-react';
import { ErrorNotice } from '../../components/shared/ErrorNotice';
import { Card, CardBody, CardHeader } from '../../components/ui/Card';
import { EmptyState } from '../../components/ui/EmptyState';
import { Field, Select } from '../../components/ui/inputs';
import { Badge, Button, IconButton, Progress } from '../../components/ui/primitives';
import { api, errorMessage, events, toAppError } from '../../lib/ipc';
import { fileName, formatBytes, formatDuration } from '../../lib/format';
import { useBackendEvent } from '../../lib/hooks';
import type { AppError, ConversionJob, ConversionOptions, ConversionPlan, MediaProbe } from '../../lib/types';
import { pushToast } from '../../stores/notifications';

const MEDIA_EXTENSIONS = [
  'mp4', 'mkv', 'webm', 'mov', 'avi', 'flv', 'wmv', 'm4v', 'mpg', 'mpeg', 'ts', '3gp', 'ogv',
  'mp3', 'wav', 'm4a', 'flac', 'aac', 'ogg', 'opus', 'wma',
];

const VIDEO_TARGETS = [
  { value: 'mp4', label: 'MP4' },
  { value: 'mkv', label: 'MKV' },
  { value: 'webm', label: 'WebM' },
  { value: 'mov', label: 'MOV' },
  { value: 'avi', label: 'AVI' },
];

const AUDIO_TARGETS = [
  { value: 'mp3', label: 'MP3' },
  { value: 'wav', label: 'WAV' },
  { value: 'm4a', label: 'M4A' },
  { value: 'flac', label: 'FLAC' },
  { value: 'aac', label: 'AAC' },
];

const PRESETS = [
  { value: 'high', label: 'High quality' },
  { value: 'balanced', label: 'Balanced' },
  { value: 'small', label: 'Small file' },
];

const RESOLUTIONS = [
  { value: '', label: 'Keep original' },
  { value: '2160', label: '2160p' },
  { value: '1440', label: '1440p' },
  { value: '1080', label: '1080p' },
  { value: '720', label: '720p' },
  { value: '480', label: '480p' },
  { value: '360', label: '360p' },
];

const BITRATES = [
  { value: '', label: 'Default' },
  { value: '96', label: '96 kbps' },
  { value: '128', label: '128 kbps' },
  { value: '192', label: '192 kbps' },
  { value: '256', label: '256 kbps' },
  { value: '320', label: '320 kbps' },
];

interface SourceFile {
  path: string;
  probe: MediaProbe | null;
  error: AppError | null;
  target: string;
  plan: ConversionPlan | null;
  planError: AppError | null;
}

function describeProbe(probe: MediaProbe): string {
  const parts: string[] = [];
  if (probe.video) parts.push(`${probe.video.width}×${probe.video.height} ${probe.video.codec}`);
  if (probe.audio) parts.push(probe.audio.codec);
  return parts.join(' · ');
}

function defaultTarget(probe: MediaProbe): string {
  const extension = probe.file_name.split('.').pop()?.toLowerCase() ?? '';
  if (!probe.video) return AUDIO_TARGETS.some((target) => target.value === extension) ? extension : 'mp3';
  return VIDEO_TARGETS.some((target) => target.value === extension) ? extension : 'mp4';
}

export default function ConverterPage() {
  const [files, setFiles] = useState<SourceFile[]>([]);
  const [preset, setPreset] = useState('balanced');
  const [resolution, setResolution] = useState('');
  const [bitrate, setBitrate] = useState('');
  const [outputDir, setOutputDir] = useState('');
  const [jobs, setJobs] = useState<ConversionJob[]>([]);
  const [busy, setBusy] = useState(false);
  const filesRef = useRef(files);
  filesRef.current = files;

  const optionsFor = useCallback(
    (target: string): ConversionOptions => ({
      target,
      resolution: resolution ? Number(resolution) : null,
      preset,
      audio_bitrate_kbps: bitrate ? Number(bitrate) : null,
    }),
    [resolution, preset, bitrate],
  );

  // Recompute the plan for every file when its target or a shared option changes.
  const planKey = `${files.map((file) => `${file.path}|${file.target}`).join(',')}|${resolution}|${preset}|${bitrate}`;
  useEffect(() => {
    let cancelled = false;
    const current = filesRef.current;
    if (current.length === 0) return;
    void Promise.all(
      current.map(async (file) => {
        if (!file.probe) return file;
        try {
          return { ...file, plan: await api.converterPlan(file.path, optionsFor(file.target)), planError: null };
        } catch (cause) {
          return { ...file, plan: null, planError: toAppError(cause) };
        }
      }),
    ).then((updated) => {
      if (!cancelled) setFiles(updated);
    });
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [planKey, optionsFor]);

  useEffect(() => {
    void api
      .converterList()
      .then(setJobs)
      .catch(() => undefined);
  }, []);

  useBackendEvent<{ job: ConversionJob }>(events.converterJob, ({ job }) => {
    setJobs((current) => (current.some((entry) => entry.id === job.id) ? current.map((entry) => (entry.id === job.id ? job : entry)) : [...current, job]));
  });
  useBackendEvent<{ id: string; progress: number }>(events.converterProgress, ({ id, progress }) => {
    setJobs((current) => current.map((job) => (job.id === id ? { ...job, progress } : job)));
  });

  const addPaths = useCallback(async (paths: string[]) => {
    const supported = paths.filter((path) => MEDIA_EXTENSIONS.includes(path.split('.').pop()?.toLowerCase() ?? ''));
    if (supported.length === 0) {
      pushToast({ kind: 'warning', title: 'No supported media files', body: 'Add video or audio files.' });
      return;
    }
    setBusy(true);
    const added: SourceFile[] = [];
    for (const path of supported) {
      if (filesRef.current.some((file) => file.path === path) || added.some((file) => file.path === path)) continue;
      try {
        const probe = await api.converterProbe(path);
        added.push({ path, probe, error: null, target: defaultTarget(probe), plan: null, planError: null });
      } catch (cause) {
        added.push({ path, probe: null, error: toAppError(cause), target: 'mp4', plan: null, planError: null });
      }
    }
    setFiles((current) => [...current, ...added]);
    setBusy(false);
  }, []);

  useBackendEvent<{ paths: string[] }>(events.dragDrop, (payload) => {
    void api
      .approveDropped(payload.paths)
      .then(() => addPaths(payload.paths))
      .catch((cause) => pushToast({ kind: 'error', title: 'Files could not be added', body: errorMessage(cause) }));
  });

  const pick = async () => {
    try {
      const picked = await api.pickFiles('Select media files to convert', MEDIA_EXTENSIONS);
      await addPaths(picked);
    } catch (cause) {
      pushToast({ kind: 'error', title: 'Files could not be added', body: errorMessage(cause) });
    }
  };

  const start = async () => {
    const ready = files.filter((file) => file.probe && file.plan);
    if (ready.length === 0) return;
    try {
      await api.converterSubmit(ready.map((file) => ({ input: file.path, output_dir: outputDir || null, options: optionsFor(file.target) })));
      const paths = new Set(ready.map((file) => file.path));
      setFiles((current) => current.filter((file) => !paths.has(file.path)));
      pushToast({ kind: 'info', title: 'Conversion started', body: `${ready.length} file${ready.length === 1 ? '' : 's'} queued` });
    } catch (cause) {
      pushToast({ kind: 'error', title: 'Conversion could not be started', body: errorMessage(cause) });
    }
  };

  const run = (action: () => Promise<unknown>) => {
    void action().catch((cause) => pushToast({ kind: 'error', title: 'That did not work', body: errorMessage(cause) }));
  };
  const ready = files.filter((file) => file.probe && file.plan).length;
  const finished = jobs.some((job) => job.status === 'completed' || job.status === 'failed' || job.status === 'cancelled');

  return (
    <div className="space-y-5">
      <Card>
        <CardHeader
          title="Source files"
          description="Add files you own or have permission to process. Dropping files onto the window works too."
          icon={<Film className="size-4" />}
          actions={
            <Button size="sm" icon={<Plus className="size-3.5" />} onClick={() => void pick()} loading={busy}>
              Add files
            </Button>
          }
        />
        {files.length === 0 ? (
          <EmptyState
            icon={<Film className="size-6" />}
            title="No files selected"
            description="Choose video or audio files. GS Downloader copies the streams when the target format allows it, and only re-encodes when it has to."
          />
        ) : (
          <div className="divide-y divide-line">
            {files.map((file) => (
              <div key={file.path} className="flex flex-col gap-3 px-5 py-3.5 lg:flex-row lg:items-center">
                <div className="min-w-0 flex-1">
                  <p className="truncate text-sm font-medium text-fg" title={file.path}>
                    {fileName(file.path)}
                  </p>
                  {file.probe ? (
                    <p className="mt-0.5 text-xs text-fg-3">
                      {describeProbe(file.probe)} · {formatDuration(file.probe.duration_seconds)} · {formatBytes(file.probe.size)}
                    </p>
                  ) : null}
                  {file.error ? <ErrorNotice error={file.error} compact className="mt-2" /> : null}
                  {file.plan ? (
                    <p className="mt-1.5 text-xs text-fg-2">
                      {file.plan.summary}
                      {file.plan.estimated_size ? ` Estimated size ${file.plan.size_is_estimate ? '≈ ' : ''}${formatBytes(file.plan.estimated_size)}.` : ''}
                    </p>
                  ) : null}
                  {file.plan?.warnings.map((warning) => (
                    <p key={warning} className="mt-1 text-xs text-warning">
                      {warning}
                    </p>
                  ))}
                  {file.planError ? <ErrorNotice error={file.planError} compact className="mt-2" /> : null}
                </div>
                <div className="flex shrink-0 items-center gap-2">
                  <Select
                    value={file.target}
                    ariaLabel={`Target format for ${fileName(file.path)}`}
                    onChange={(target) => setFiles((current) => current.map((entry) => (entry.path === file.path ? { ...entry, target } : entry)))}
                    options={file.probe?.video ? VIDEO_TARGETS : AUDIO_TARGETS}
                    className="w-28"
                  />
                  <IconButton
                    label="Remove"
                    tone="danger"
                    onClick={() => setFiles((current) => current.filter((entry) => entry.path !== file.path))}
                  >
                    <Trash2 className="size-4" />
                  </IconButton>
                </div>
              </div>
            ))}
          </div>
        )}
      </Card>

      <Card>
        <CardHeader title="Options" description="Applied to every file. The plan above shows what each conversion will do." />
        <CardBody className="grid gap-4 md:grid-cols-2 lg:grid-cols-4">
          <Field label="Resolution" hint="Only used when the video is re-encoded.">
            <Select value={resolution} onChange={setResolution} options={RESOLUTIONS} ariaLabel="Resolution" />
          </Field>
          <Field label="Quality" hint="Used only for re-encoded video.">
            <Select value={preset} onChange={setPreset} options={PRESETS} ariaLabel="Quality preset" />
          </Field>
          <Field label="Audio bitrate" hint="Used only when audio is re-encoded.">
            <Select value={bitrate} onChange={setBitrate} options={BITRATES} ariaLabel="Audio bitrate" />
          </Field>
          <div className="md:col-span-2 lg:col-span-1">
            <p className="mb-1.5 text-xs font-medium text-fg-2">Output folder</p>
            <p className="text-[11px] leading-relaxed text-fg-3">
              {outputDir ? outputDir : 'Each file is saved next to its source.'}
            </p>
            <div className="mt-2 flex gap-2">
              <Button
                size="sm"
                onClick={() => {
                  void api
                    .pickFolder('Choose an output folder')
                    .then((picked) => {
                      if (picked) setOutputDir(picked.path);
                    })
                    .catch((cause) => pushToast({ kind: 'error', title: 'Folder could not be chosen', body: errorMessage(cause) }));
                }}
              >
                Choose…
              </Button>
              {outputDir ? (
                <Button size="sm" variant="ghost" onClick={() => setOutputDir('')}>
                  Use source folder
                </Button>
              ) : null}
            </div>
          </div>
        </CardBody>
        <CardBody className="flex items-center justify-end gap-2 border-t border-line">
          <Button variant="ghost" onClick={() => setFiles([])} disabled={files.length === 0}>
            Clear list
          </Button>
          <Button variant="primary" icon={<Play className="size-4" />} onClick={() => void start()} disabled={ready === 0}>
            Convert {ready > 0 ? `(${ready})` : ''}
          </Button>
        </CardBody>
      </Card>

      {jobs.length > 0 ? (
        <Card>
          <CardHeader
            title="Conversions"
            description="Files are converted one after another"
            actions={
              <Button size="sm" variant="ghost" onClick={() =>
                run(async () => {
                  await api.converterClear();
                  setJobs(await api.converterList());
                })}
              disabled={!finished}>
                Clear finished
              </Button>
            }
          />
          <div className="divide-y divide-line">
            {jobs.map((job) => (
              <div key={job.id} className="px-5 py-3.5">
                <div className="flex items-start justify-between gap-3">
                  <div className="min-w-0">
                    <p className="truncate text-sm font-medium text-fg">
                      {job.file_name} <span className="text-fg-3">→ {job.target.toUpperCase()}</span>
                    </p>
                    {job.summary ? <p className="mt-0.5 text-xs text-fg-3">{job.summary}</p> : null}
                  </div>
                  <Badge tone={job.status === 'completed' ? 'success' : job.status === 'failed' ? 'danger' : job.status === 'running' ? 'accent' : 'neutral'}>
                    {job.status === 'running' ? <Loader2 className="size-3 animate-spin" /> : job.status === 'completed' ? <CheckCircle2 className="size-3" /> : job.status === 'failed' ? <XCircle className="size-3" /> : null}
                    {job.status}
                  </Badge>
                </div>
                <div className="mt-2">
                  <Progress value={job.progress} indeterminate={job.status === 'running' && job.progress === 0} tone={job.status === 'failed' ? 'danger' : job.status === 'completed' ? 'success' : 'accent'} />
                </div>
                <div className="mt-2 flex items-center justify-between gap-3">
                  <p className="min-w-0 truncate text-[11px] text-fg-3" title={job.output ?? undefined}>
                    {job.output ? `${job.output}${job.size ? ` · ${formatBytes(job.size)}` : ''}` : job.status === 'queued' ? 'Waiting' : ''}
                  </p>
                  <div className="flex shrink-0 items-center gap-0.5">
                    {job.status === 'queued' || job.status === 'running' ? (
                      <IconButton label="Cancel conversion" tone="danger" onClick={() => run(() => api.converterCancel(job.id))}>
                        <X className="size-4" />
                      </IconButton>
                    ) : null}
                    {job.status === 'completed' && job.output ? (
                      <>
                        <IconButton label="Open file" onClick={() => run(() => api.openPath(job.output as string))}>
                          <Film className="size-4" />
                        </IconButton>
                        <IconButton label="Open containing folder" onClick={() => run(() => api.revealPath(job.output as string))}>
                          <FolderOpen className="size-4" />
                        </IconButton>
                      </>
                    ) : null}
                  </div>
                </div>
                {job.error ? <ErrorNotice error={job.error} compact className="mt-2" /> : null}
              </div>
            ))}
          </div>
        </Card>
      ) : null}

    </div>
  );
}
