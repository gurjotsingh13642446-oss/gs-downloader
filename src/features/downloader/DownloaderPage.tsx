import { useEffect, useState } from 'react';
import { Download, FileDown, Loader2, Search, Sparkles } from 'lucide-react';
import { DestinationPicker } from '../../components/shared/DestinationPicker';
import { ErrorNotice } from '../../components/shared/ErrorNotice';
import { UrlInput } from '../../components/shared/UrlInput';
import { Card, CardBody, CardHeader } from '../../components/ui/Card';
import { EmptyState } from '../../components/ui/EmptyState';
import { Field, Input } from '../../components/ui/inputs';
import { Badge, Button } from '../../components/ui/primitives';
import { api, errorMessage, toAppError } from '../../lib/ipc';
import { formatBytes } from '../../lib/format';
import { useStore } from '../../lib/store';
import type { AdvancedOptions, AppError, DestinationInfo, FormatSelection, MediaInfo, ResolvedFormat } from '../../lib/types';
import { analysisStore } from '../../stores/analysis';
import { pushToast } from '../../stores/notifications';
import { currentSettings } from '../../stores/settings';
import { navigate } from '../../stores/ui';
import { FormatOptions } from './FormatOptions';
import { MediaSummary } from './MediaSummary';

function defaultSelection(info: MediaInfo): FormatSelection {
  const settings = currentSettings();
  const quality = settings.downloads.default_quality;
  const base: FormatSelection = {
    mode: 'best',
    height: null,
    format_id: null,
    container: settings.downloads.default_video_format,
    video_codec: settings.media.preferred_video_codec,
    audio_format: 'original',
    audio_bitrate_kbps: settings.downloads.default_audio_bitrate,
    audio_language: null,
    allow_reencode: false,
  };
  if (info.kind === 'file') return { ...base, mode: 'original_file', container: 'auto', video_codec: 'auto' };
  if (quality === 'audio') return { ...base, mode: 'audio_only', audio_format: settings.downloads.default_audio_format };
  if (/^\d+$/.test(quality)) return { ...base, mode: 'resolution', height: Number(quality) };
  return base;
}

function defaultAdvanced(): AdvancedOptions {
  const media = currentSettings().media;
  return {
    embed_thumbnail: media.embed_thumbnail,
    embed_metadata: media.embed_metadata,
    embed_subtitles: media.embed_subtitles,
    write_subtitles: false,
    subtitle_languages: media.embed_subtitles ? [media.subtitle_language] : [],
    subtitle_format: media.subtitle_format,
  };
}

export default function DownloaderPage() {
  const analysis = useStore(analysisStore);
  const info = analysis.info;
  const [url, setUrl] = useState(analysis.url);
  const [selection, setSelection] = useState<FormatSelection | null>(info ? defaultSelection(info) : null);
  const [advanced, setAdvanced] = useState<AdvancedOptions>(defaultAdvanced);
  const [manualName, setManualName] = useState('');
  const [resolved, setResolved] = useState<ResolvedFormat | null>(null);
  const [preview, setPreview] = useState('');
  const [dest, setDest] = useState('');
  const [destInfo, setDestInfo] = useState<DestinationInfo | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<AppError | null>(null);

  useEffect(() => {
    void api
      .destinationDefaults()
      .then((defaults) => {
        setDest(defaults.effective_dir);
        setDestInfo(defaults.effective);
      })
      .catch(() => undefined);
  }, []);

  // A newly analysed link starts from the user's defaults.
  useEffect(() => {
    if (info) {
      setSelection(defaultSelection(info));
      setAdvanced(defaultAdvanced());
      setManualName('');
    }
  }, [info]);

  useEffect(() => {
    if (!info || !selection) {
      setResolved(null);
      return;
    }
    let cancelled = false;
    void api
      .resolveFormat(info, selection)
      .then((result) => {
        if (!cancelled) setResolved(result);
      })
      .catch((cause) => {
        if (!cancelled) {
          setResolved(null);
          setError(toAppError(cause));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [info, selection]);

  useEffect(() => {
    if (!info || !selection) return;
    let cancelled = false;
    void api
      .previewFilename(info, selection, manualName)
      .then((name) => {
        if (!cancelled) setPreview(name);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [info, selection, manualName]);

  const analyze = async (prefer?: 'media' | 'direct') => {
    const link = url.trim();
    if (!link || busy) return;
    setBusy(true);
    setError(null);
    analysisStore.set({ url: link, info: null, loading: true, error: null });
    try {
      const result = await api.analyzeUrl(link, prefer);
      analysisStore.set({ url: link, info: result, loading: false, error: null });
    } catch (cause) {
      const appError = toAppError(cause);
      setError(appError);
      analysisStore.set({ url: link, info: null, loading: false, error: appError });
    } finally {
      setBusy(false);
    }
  };

  const addToQueue = async () => {
    if (!info || !selection || !dest) return;
    setBusy(true);
    setError(null);
    try {
      const ensured = await api.destinationEnsure(dest, false);
      setDestInfo(ensured);
      await api.queueAdd([
        {
          url: info.source_url,
          dest_dir: dest,
          info,
          selection,
          advanced,
          manual_filename: manualName.trim() || null,
          force_direct: info.kind === 'file',
        },
      ]);
      pushToast({ kind: 'success', title: 'Added to queue', body: info.title });
      navigate('queue');
    } catch (cause) {
      setError(toAppError(cause));
    } finally {
      setBusy(false);
    }
  };

  const isFile = info?.kind === 'file';

  return (
    <div className="space-y-5">
      <Card className="p-4">
        <div className="flex flex-col gap-3 sm:flex-row">
          <div className="min-w-0 flex-1">
            <UrlInput
              value={url}
              onChange={setUrl}
              onSubmit={() => void analyze()}
              loading={busy}
              size="md"
              placeholder="Paste a video, audio or file link"
            />
          </div>
          <Button variant="primary" icon={<Search className="size-4" />} onClick={() => void analyze()} loading={busy} disabled={!url.trim()}>
            Inspect link
          </Button>
        </div>
        {error && !info ? <ErrorNotice error={error} className="mt-3" /> : null}
      </Card>

      {!info ? (
        <Card>
          {analysis.loading ? (
            <div className="flex flex-col items-center justify-center gap-3 px-6 py-16">
              <Loader2 className="size-6 animate-spin text-accent" />
              <p className="text-sm text-fg-2">Reading the link…</p>
              <p className="text-xs text-fg-3">Fetching metadata, formats and thumbnail.</p>
            </div>
          ) : (
            <EmptyState
              icon={<Sparkles className="size-6" />}
              title="Inspect a link to see what is available"
              description="GS Downloader lists the real resolutions, formats and estimated sizes the source offers. You choose the quality and the destination before anything is downloaded."
            />
          )}
        </Card>
      ) : (
        <>
          <Card className="p-5">
            <MediaSummary info={info} />
          </Card>

          {isFile ? (
            <Card>
              <CardHeader
                title="Direct file"
                description="This link points to a file. It is downloaded as-is, with resume support when the server allows it."
                icon={<FileDown className="size-4" />}
                actions={
                  <Button size="sm" variant="ghost" onClick={() => void analyze('media')} loading={busy}>
                    Try the media extractor
                  </Button>
                }
              />
              <CardBody className="space-y-2 text-xs text-fg-2">
                {info.file_name ? <p className="select-text">File name: {info.file_name}</p> : null}
                {info.file_size ? <p>Size: {formatBytes(info.file_size)}</p> : <p>Size: unknown until the download starts</p>}
                {info.content_type ? <p>Type: {info.content_type}</p> : null}
              </CardBody>
            </Card>
          ) : (
            <Card>
              <CardHeader title="Format and quality" description="Only options the source really offers are shown." />
              <CardBody>
                {selection ? (
                  <FormatOptions info={info} selection={selection} onChange={setSelection} advanced={advanced} onAdvancedChange={setAdvanced} />
                ) : null}
              </CardBody>
            </Card>
          )}

          <Card>
            <CardHeader title="Destination" description="The full path is shown. Existing files are never overwritten." />
            <CardBody className="space-y-4">
              {dest ? (
                <DestinationPicker
                  value={dest}
                  onChange={(path, described) => {
                    setDest(path);
                    setDestInfo(described);
                  }}
                />
              ) : null}
              {!isFile ? (
                <Field label="File name (optional)" htmlFor="manual-name" hint={`Leave empty to use “${preview || 'the title'}”. The extension is added automatically.`}>
                  <Input id="manual-name" value={manualName} onChange={(event) => setManualName(event.target.value)} placeholder={preview} spellCheck={false} />
                </Field>
              ) : null}
              {resolved ? (
                <div className="flex flex-wrap items-center gap-2 rounded-xl border border-line bg-surface-2/60 px-3 py-2.5 text-xs">
                  <Badge tone="accent">{resolved.label}</Badge>
                  <span className="text-fg-2">
                    {resolved.estimated_size
                      ? `${resolved.size_is_estimate ? 'Estimated size ≈ ' : 'Size '}${formatBytes(resolved.estimated_size)}`
                      : 'Size unknown until the download starts'}
                  </span>
                  {resolved.warnings.map((warning) => (
                    <span key={warning} className="w-full text-warning">
                      {warning}
                    </span>
                  ))}
                </div>
              ) : null}
              {error ? <ErrorNotice error={error} /> : null}
              <div className="flex items-center justify-end gap-2">
                <Button variant="ghost" onClick={() => navigate('home')}>
                  Cancel
                </Button>
                <Button
                  variant="primary"
                  size="lg"
                  icon={<Download className="size-4" />}
                  onClick={() => void addToQueue()}
                  loading={busy}
                  disabled={!destInfo?.exists || !destInfo.writable}
                  title={destInfo && !destInfo.exists ? 'Create the destination folder first' : undefined}
                >
                  Add to queue
                </Button>
              </div>
            </CardBody>
          </Card>
        </>
      )}
    </div>
  );
}

export function describeSelectionError(error: unknown): string {
  return errorMessage(error);
}
