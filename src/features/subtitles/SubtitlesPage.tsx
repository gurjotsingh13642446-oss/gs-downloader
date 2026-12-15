import { useCallback, useEffect, useRef, useState } from 'react';
import { Captions, Download, FileText, FolderOpen, Link2, Pencil, Plus, Search, Trash2 } from 'lucide-react';
import { DestinationPicker } from '../../components/shared/DestinationPicker';
import { ErrorNotice } from '../../components/shared/ErrorNotice';
import { UrlInput } from '../../components/shared/UrlInput';
import { Card, CardBody, CardHeader } from '../../components/ui/Card';
import { EmptyState } from '../../components/ui/EmptyState';
import { Field, Input, Segmented, Select, Switch } from '../../components/ui/inputs';
import { Button, cx, IconButton } from '../../components/ui/primitives';
import { api, errorMessage, events, toAppError } from '../../lib/ipc';
import { fileName, formatBytes } from '../../lib/format';
import { useBackendEvent } from '../../lib/hooks';
import type { AppError, DestinationInfo, SubtitleAvailability, SubtitleInfo, SubtitleTrack } from '../../lib/types';
import { pushToast } from '../../stores/notifications';

const SUBTITLE_EXTENSIONS = ['srt', 'vtt', 'ass', 'ssa'];
const VIDEO_EXTENSIONS = ['mp4', 'mkv', 'webm', 'mov', 'avi', 'flv', 'wmv', 'm4v', 'mpg', 'mpeg', 'ts'];
const FORMATS = [
  { value: 'srt', label: 'SRT' },
  { value: 'vtt', label: 'WebVTT' },
  { value: 'ass', label: 'ASS' },
  { value: 'ssa', label: 'SSA' },
];

type Tab = 'download' | 'convert' | 'organise';

function folderOf(path: string): string {
  const index = Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\'));
  return index > 0 ? path.slice(0, index) : path;
}

function TrackChips({ tracks, selected, onToggle }: { tracks: SubtitleTrack[]; selected: string[]; onToggle: (language: string) => void }) {
  if (tracks.length === 0) return <p className="text-xs text-fg-3">None listed by this source.</p>;
  return (
    <div className="flex flex-wrap gap-1.5">
      {tracks.map((track) => {
        const active = selected.includes(track.language);
        return (
          <button
            key={track.language}
            type="button"
            aria-pressed={active}
            onClick={() => onToggle(track.language)}
            className={cx(
              'rounded-full border px-2.5 py-1 text-[11px] font-medium transition-colors',
              active ? 'border-accent bg-accent/14 text-accent' : 'border-line bg-surface text-fg-2 hover:border-line-strong',
            )}
          >
            {track.name ?? track.language}
            <span className="ml-1 text-fg-3">{track.language}</span>
          </button>
        );
      })}
    </div>
  );
}

export default function SubtitlesPage() {
  const [tab, setTab] = useState<Tab>('download');
  const [files, setFiles] = useState<SubtitleInfo[]>([]);
  const filesRef = useRef(files);
  filesRef.current = files;

  // download
  const [url, setUrl] = useState('');
  const [availability, setAvailability] = useState<SubtitleAvailability | null>(null);
  const [languages, setLanguages] = useState<string[]>([]);
  const [automatic, setAutomatic] = useState(false);
  const [format, setFormat] = useState('srt');
  const [baseName, setBaseName] = useState('');
  const [dest, setDest] = useState('');
  const [destInfo, setDestInfo] = useState<DestinationInfo | null>(null);
  const [downloaded, setDownloaded] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<AppError | null>(null);

  // convert
  const [target, setTarget] = useState('vtt');
  const [outputDir, setOutputDir] = useState('');
  const [converted, setConverted] = useState<string[]>([]);

  // organise
  const [renaming, setRenaming] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState('');
  const [attachLanguage, setAttachLanguage] = useState('en');
  const [matches, setMatches] = useState<Record<string, string | null>>({});

  useEffect(() => {
    void api
      .destinationDefaults()
      .then((defaults) => {
        setDest(defaults.effective_dir);
        setDestInfo(defaults.effective);
      })
      .catch(() => undefined);
  }, []);

  const addPaths = useCallback(async (paths: string[]) => {
    const supported = paths.filter((path) => SUBTITLE_EXTENSIONS.includes(path.split('.').pop()?.toLowerCase() ?? ''));
    if (supported.length === 0) {
      pushToast({ kind: 'warning', title: 'No subtitle files', body: 'Supported formats are SRT, VTT, ASS and SSA.' });
      return;
    }
    const added: SubtitleInfo[] = [];
    for (const path of supported) {
      if (filesRef.current.some((file) => file.path === path) || added.some((file) => file.path === path)) continue;
      try {
        added.push(await api.subtitlesInspect(path));
      } catch (cause) {
        pushToast({ kind: 'error', title: `${fileName(path)} could not be read`, body: errorMessage(cause) });
      }
    }
    if (added.length > 0) setFiles((current) => [...current, ...added]);
  }, []);

  useBackendEvent<{ paths: string[] }>(events.dragDrop, (payload) => {
    void api
      .approveDropped(payload.paths)
      .then(() => addPaths(payload.paths))
      .catch((cause) => pushToast({ kind: 'error', title: 'Files could not be added', body: errorMessage(cause) }));
  });

  const pickSubtitles = async () => {
    try {
      await addPaths(await api.pickFiles('Select subtitle files', SUBTITLE_EXTENSIONS));
    } catch (cause) {
      pushToast({ kind: 'error', title: 'Files could not be added', body: errorMessage(cause) });
    }
  };

  const detect = async () => {
    if (!url.trim() || busy) return;
    setBusy(true);
    setError(null);
    setDownloaded([]);
    try {
      const found = await api.subtitlesDetect(url.trim());
      setAvailability(found);
      setBaseName(found.title);
      const manual = found.subtitles.length > 0;
      setAutomatic(!manual && found.auto_captions.length > 0);
      setLanguages([]);
    } catch (cause) {
      setAvailability(null);
      setError(toAppError(cause));
    } finally {
      setBusy(false);
    }
  };

  const download = async () => {
    if (!availability || languages.length === 0 || !dest) return;
    setBusy(true);
    setError(null);
    try {
      const ensured = await api.destinationEnsure(dest, false);
      setDestInfo(ensured);
      const files = await api.subtitlesDownload({
        url: url.trim(),
        destDir: dest,
        filenameBase: baseName.trim() || availability.title,
        languages,
        format,
        automatic,
      });
      setDownloaded(files);
      pushToast({ kind: 'success', title: 'Subtitles downloaded', body: `${files.length} file${files.length === 1 ? '' : 's'}` });
    } catch (cause) {
      setError(toAppError(cause));
    } finally {
      setBusy(false);
    }
  };

  const convert = async () => {
    if (files.length === 0) return;
    setBusy(true);
    setError(null);
    try {
      const results = await api.subtitlesConvert(
        files.map((file) => file.path),
        target,
        outputDir || null,
      );
      setConverted(results);
      pushToast({ kind: 'success', title: 'Subtitles converted', body: `${results.length} file${results.length === 1 ? '' : 's'}` });
    } catch (cause) {
      setError(toAppError(cause));
    } finally {
      setBusy(false);
    }
  };

  const run = (action: () => Promise<unknown>) => {
    void action().catch((cause) => pushToast({ kind: 'error', title: 'That did not work', body: errorMessage(cause) }));
  };

  const toggleLanguage = (language: string) => {
    setLanguages((current) => (current.includes(language) ? current.filter((entry) => entry !== language) : [...current, language]));
  };

  const tracks = availability ? (automatic ? availability.auto_captions : availability.subtitles) : [];

  return (
    <div className="space-y-5">
      <Segmented
        value={tab}
        onChange={setTab}
        ariaLabel="Subtitle tools"
        options={[
          { value: 'download', label: 'Download', icon: <Download className="size-3.5" /> },
          { value: 'convert', label: 'Convert', icon: <FileText className="size-3.5" /> },
          { value: 'organise', label: 'Organise', icon: <Captions className="size-3.5" /> },
        ]}
      />

      {error ? <ErrorNotice error={error} /> : null}

      {tab === 'download' ? (
        <>
          <Card className="p-4">
            <div className="flex flex-col gap-3 sm:flex-row">
              <div className="min-w-0 flex-1">
                <UrlInput value={url} onChange={setUrl} onSubmit={() => void detect()} loading={busy} size="md" placeholder="Paste a media link" />
              </div>
              <Button variant="primary" icon={<Search className="size-4" />} onClick={() => void detect()} loading={busy} disabled={!url.trim()}>
                Find subtitles
              </Button>
            </div>
          </Card>

          {availability ? (
            <Card>
              <CardHeader title={availability.title} description={`${availability.platform} · choose the tracks to download`} icon={<Captions className="size-4" />} />
              <CardBody className="space-y-4">
                {availability.subtitles.length === 0 && availability.auto_captions.length === 0 ? (
                  <p className="text-sm text-fg-2">This source does not list any subtitles.</p>
                ) : (
                  <>
                    {availability.auto_captions.length > 0 ? (
                      <Switch
                        label="Use automatic captions"
                        description="Automatic captions are generated by the source and may contain errors."
                        checked={automatic}
                        onChange={(checked) => {
                          setAutomatic(checked);
                          setLanguages([]);
                        }}
                      />
                    ) : null}
                    <div>
                      <p className="mb-1.5 text-xs font-medium text-fg-2">Languages</p>
                      <TrackChips tracks={tracks} selected={languages} onToggle={toggleLanguage} />
                    </div>
                    <div className="grid gap-4 sm:grid-cols-2">
                      <Field label="Format">
                        <Select value={format} onChange={setFormat} options={FORMATS} ariaLabel="Subtitle format" />
                      </Field>
                      <Field label="File name" hint="The language and extension are added automatically.">
                        <Input value={baseName} onChange={(event) => setBaseName(event.target.value)} aria-label="File name" spellCheck={false} />
                      </Field>
                    </div>
                  </>
                )}
                {dest ? (
                  <DestinationPicker
                    value={dest}
                    onChange={(path, info) => {
                      setDest(path);
                      setDestInfo(info);
                    }}
                  />
                ) : null}
                <div className="flex justify-end">
                  <Button
                    variant="primary"
                    icon={<Download className="size-4" />}
                    onClick={() => void download()}
                    loading={busy}
                    disabled={languages.length === 0 || !destInfo?.exists || !destInfo.writable}
                  >
                    Download subtitles
                  </Button>
                </div>
                {downloaded.length > 0 ? (
                  <div className="rounded-xl border border-line bg-surface-2/60 p-3">
                    <p className="mb-2 text-xs font-medium text-fg-2">Downloaded</p>
                    <ul className="space-y-1">
                      {downloaded.map((path) => (
                        <li key={path} className="flex items-center justify-between gap-2 text-xs text-fg">
                          <span className="select-text truncate">{path}</span>
                          <IconButton label="Open containing folder" onClick={() => run(() => api.revealPath(path))}>
                            <FolderOpen className="size-4" />
                          </IconButton>
                        </li>
                      ))}
                    </ul>
                  </div>
                ) : null}
              </CardBody>
            </Card>
          ) : (
            <Card>
              <EmptyState
                icon={<Captions className="size-6" />}
                title="Find subtitles for a video"
                description="Paste a media link to see which subtitle tracks and automatic captions the source offers, then download the ones you need."
              />
            </Card>
          )}
        </>
      ) : null}

      {tab !== 'download' ? (
        <Card>
          <CardHeader
            title="Subtitle files"
            description="Add files from your computer, or drop them onto the window"
            actions={
              <Button size="sm" icon={<Plus className="size-3.5" />} onClick={() => void pickSubtitles()}>
                Add files
              </Button>
            }
          />
          {files.length === 0 ? (
            <EmptyState icon={<FileText className="size-6" />} title="No subtitle files" description="Supported formats: SRT, WebVTT, ASS and SSA." />
          ) : (
            <div className="divide-y divide-line">
              {files.map((file) => (
                <div key={file.path} className="flex flex-col gap-3 px-5 py-3.5 lg:flex-row lg:items-center">
                  <div className="min-w-0 flex-1">
                    {renaming === file.path ? (
                      <div className="flex gap-2">
                        <Input
                          value={renameDraft}
                          onChange={(event) => setRenameDraft(event.target.value)}
                          aria-label="New file name"
                          autoFocus
                          spellCheck={false}
                          onKeyDown={(event) => {
                            if (event.key === 'Enter') {
                              run(async () => {
                                const renamed = await api.subtitlesRename(file.path, renameDraft);
                                setFiles((current) => current.map((entry) => (entry.path === file.path ? { ...entry, path: renamed, file_name: fileName(renamed) } : entry)));
                                setRenaming(null);
                              });
                            }
                            if (event.key === 'Escape') setRenaming(null);
                          }}
                        />
                        <Button
                          size="sm"
                          variant="primary"
                          onClick={() =>
                            run(async () => {
                              const renamed = await api.subtitlesRename(file.path, renameDraft);
                              setFiles((current) => current.map((entry) => (entry.path === file.path ? { ...entry, path: renamed, file_name: fileName(renamed) } : entry)));
                              setRenaming(null);
                            })
                          }
                        >
                          Save
                        </Button>
                      </div>
                    ) : (
                      <p className="select-text truncate text-sm font-medium text-fg" title={file.path}>
                        {file.file_name}
                      </p>
                    )}
                    <p className="mt-0.5 text-xs text-fg-3">
                      {file.format.toUpperCase()} · {file.cues} cue{file.cues === 1 ? '' : 's'} · {formatBytes(file.size)}
                      {file.language ? ` · ${file.language}` : ''}
                    </p>
                    {tab === 'organise' && file.path in matches ? (
                      <p className="mt-1 text-xs text-fg-2">
                        {matches[file.path] ? `Matching video: ${fileName(matches[file.path] as string)}` : 'No video with a matching name in this folder.'}
                      </p>
                    ) : null}
                  </div>
                  {tab === 'organise' ? (
                    <div className="flex shrink-0 flex-wrap items-center gap-2">
                      <Input value={attachLanguage} onChange={(event) => setAttachLanguage(event.target.value)} aria-label="Language code" className="w-20" spellCheck={false} />
                      <Button
                        size="sm"
                        icon={<Link2 className="size-3.5" />}
                        onClick={() =>
                          run(async () => {
                            const [video] = await api.pickFiles('Select the video to attach the subtitle to', VIDEO_EXTENSIONS);
                            if (!video) return;
                            const attached = await api.subtitlesAttach(file.path, video, attachLanguage.trim() || null);
                            pushToast({ kind: 'success', title: 'Subtitle saved next to the video', body: attached });
                          })
                        }
                      >
                        Attach to video
                      </Button>
                      <Button
                        size="sm"
                        variant="ghost"
                        onClick={() =>
                          run(async () => {
                            const match = await api.subtitlesFindVideo(file.path, folderOf(file.path));
                            setMatches((current) => ({ ...current, [file.path]: match }));
                          })
                        }
                      >
                        Find video
                      </Button>
                      <IconButton
                        label="Rename"
                        onClick={() => {
                          setRenaming(file.path);
                          setRenameDraft(file.file_name);
                        }}
                      >
                        <Pencil className="size-4" />
                      </IconButton>
                    </div>
                  ) : null}
                  <IconButton label="Remove from list" tone="danger" onClick={() => setFiles((current) => current.filter((entry) => entry.path !== file.path))}>
                    <Trash2 className="size-4" />
                  </IconButton>
                </div>
              ))}
            </div>
          )}
        </Card>
      ) : null}

      {tab === 'convert' && files.length > 0 ? (
        <Card>
          <CardHeader title="Convert" description="The original files are kept; converted copies are saved next to them or in the folder you choose." />
          <CardBody className="grid gap-4 sm:grid-cols-2">
            <Field label="Target format">
              <Select value={target} onChange={setTarget} options={FORMATS} ariaLabel="Target format" />
            </Field>
            <div>
              <p className="mb-1.5 text-xs font-medium text-fg-2">Output folder</p>
              <p className="truncate text-[11px] text-fg-3">{outputDir || 'Same folder as the source file'}</p>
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
            <div className="sm:col-span-2 flex justify-end">
              <Button variant="primary" onClick={() => void convert()} loading={busy}>
                Convert {files.length} file{files.length === 1 ? '' : 's'}
              </Button>
            </div>
            {converted.length > 0 ? (
              <div className="sm:col-span-2 rounded-xl border border-line bg-surface-2/60 p-3">
                <p className="mb-2 text-xs font-medium text-fg-2">Converted</p>
                <ul className="space-y-1">
                  {converted.map((path) => (
                    <li key={path} className="flex items-center justify-between gap-2 text-xs text-fg">
                      <span className="select-text truncate">{path}</span>
                      <IconButton label="Open containing folder" onClick={() => run(() => api.revealPath(path))}>
                        <FolderOpen className="size-4" />
                      </IconButton>
                    </li>
                  ))}
                </ul>
              </div>
            ) : null}
          </CardBody>
        </Card>
      ) : null}
    </div>
  );
}
