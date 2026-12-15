import { useEffect, useState, type ReactNode } from 'react';
import {
  Bell,
  Download,
  Gauge,
  Monitor,
  Palette,
  ShieldCheck,
  Sliders,
  Wrench,
  type LucideIcon,
} from 'lucide-react';
import { DestinationPicker } from '../../components/shared/DestinationPicker';
import { ErrorNotice } from '../../components/shared/ErrorNotice';
import { Card, CardBody, CardHeader } from '../../components/ui/Card';
import { Field, Input, Segmented, Select, Slider, Switch } from '../../components/ui/inputs';
import { Button, cx } from '../../components/ui/primitives';
import { api, errorMessage, toAppError } from '../../lib/ipc';
import { FEATURES } from '../../lib/features';
import { useStore } from '../../lib/store';
import type { AppError, AppSettings, DestinationDefaults } from '../../lib/types';
import { confirmDialog } from '../../stores/dialog';
import { pushToast } from '../../stores/notifications';
import { applyAppearance, settingsStore } from '../../stores/settings';
import { AdvancedSection } from './AdvancedSection';

type SectionId = 'general' | 'appearance' | 'downloads' | 'media' | 'notifications' | 'privacy' | 'advanced';

const SECTIONS: Array<{ id: SectionId; label: string; icon: LucideIcon }> = [
  { id: 'general', label: 'General', icon: Sliders },
  { id: 'appearance', label: 'Appearance', icon: Palette },
  { id: 'downloads', label: 'Downloads', icon: Download },
  { id: 'media', label: 'Media', icon: Gauge },
  { id: 'notifications', label: 'Notifications', icon: Bell },
  { id: 'privacy', label: 'Privacy', icon: ShieldCheck },
  { id: 'advanced', label: 'Advanced', icon: Wrench },
];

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

const BITRATES = [
  { value: '0', label: 'Best available' },
  { value: '128', label: '128 kbps' },
  { value: '192', label: '192 kbps' },
  { value: '256', label: '256 kbps' },
  { value: '320', label: '320 kbps' },
];

const SPEED_PRESETS = [
  { value: '0', label: 'Unlimited' },
  { value: '256', label: '256 KB/s' },
  { value: '1024', label: '1 MB/s' },
  { value: '5120', label: '5 MB/s' },
  { value: '10240', label: '10 MB/s' },
  { value: '25600', label: '25 MB/s' },
  { value: '51200', label: '50 MB/s' },
  { value: 'custom', label: 'Custom…' },
];

const CODECS = [
  { value: 'auto', label: 'Best available' },
  { value: 'avc', label: 'H.264' },
  { value: 'vp9', label: 'VP9' },
  { value: 'av1', label: 'AV1' },
  { value: 'hevc', label: 'HEVC' },
];

const SUBTITLE_FORMATS = [
  { value: 'srt', label: 'SRT' },
  { value: 'vtt', label: 'WebVTT' },
  { value: 'ass', label: 'ASS' },
  { value: 'ssa', label: 'SSA' },
];

const RETENTION = [
  { value: '0', label: 'Keep forever' },
  { value: '30', label: '30 days' },
  { value: '90', label: '90 days' },
  { value: '365', label: '1 year' },
];

const TOKENS = ['{title}', '{uploader}', '{date}', '{year}', '{quality}', '{resolution}', '{ext}', '{id}', '{platform}', '{duration}'];

const ACCENTS: Array<{ id: AppSettings['appearance']['accent']; label: string; color: string }> = [
  { id: 'violet', label: 'Violet', color: '#7c5cff' },
  { id: 'cyan', label: 'Cyan', color: '#22b8e6' },
  { id: 'blue', label: 'Blue', color: '#4f7cff' },
  { id: 'emerald', label: 'Emerald', color: '#2fbf8f' },
  { id: 'amber', label: 'Amber', color: '#f5a524' },
  { id: 'rose', label: 'Rose', color: '#fb5c8a' },
];

function Row({ title, description, children }: { title: string; description?: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-3 py-3.5 first:pt-0 last:pb-0 sm:flex-row sm:items-center sm:justify-between">
      <div className="min-w-0">
        <p className="text-sm text-fg">{title}</p>
        {description ? <p className="mt-0.5 text-xs leading-relaxed text-fg-3">{description}</p> : null}
      </div>
      <div className="shrink-0 sm:w-64">{children}</div>
    </div>
  );
}

export default function SettingsPage() {
  const settings = useStore(settingsStore).settings;
  const [section, setSection] = useState<SectionId>('general');
  const [error, setError] = useState<AppError | null>(null);
  const [dest, setDest] = useState<DestinationDefaults | null>(null);
  const [customSpeed, setCustomSpeed] = useState(false);

  useEffect(() => {
    void api
      .destinationDefaults()
      .then(setDest)
      .catch(() => undefined);
  }, []);

  if (!settings) return null;

  const save = (patch: unknown) => {
    setError(null);
    void api
      .updateSettings(patch)
      .then((updated) => {
        settingsStore.set({ settings: updated });
        applyAppearance(updated);
      })
      .catch((cause) => setError(toAppError(cause)));
  };

  const toggleStartWithWindows = (enabled: boolean) => {
    setError(null);
    void api
      .setStartWithWindows(enabled)
      .then((updated) => settingsStore.set({ settings: updated }))
      .catch((cause) => setError(toAppError(cause)));
  };

  const speedValue = customSpeed || !SPEED_PRESETS.some((preset) => preset.value === String(settings.downloads.speed_limit_kbps) && preset.value !== 'custom')
    ? 'custom'
    : String(settings.downloads.speed_limit_kbps);

  const clearHistory = async () => {
    const confirmed = await confirmDialog({
      title: 'Clear download history?',
      body: 'Every record is removed. Downloaded files stay on your computer.',
      confirmLabel: 'Clear history',
      danger: true,
    });
    if (!confirmed) return;
    try {
      const removed = await api.historyClear();
      pushToast({ kind: 'success', title: `History cleared`, body: `${removed} record${removed === 1 ? '' : 's'} removed` });
    } catch (cause) {
      pushToast({ kind: 'error', title: 'History could not be cleared', body: errorMessage(cause) });
    }
  };

  const clearTemp = async () => {
    try {
      const removed = await api.clearTempFiles();
      pushToast({ kind: 'success', title: 'Temporary files cleared', body: `${removed} cached file${removed === 1 ? '' : 's'} removed` });
    } catch (cause) {
      pushToast({ kind: 'error', title: 'Temporary files could not be cleared', body: errorMessage(cause) });
    }
  };

  const pickTool = async (key: 'ffmpeg_path' | 'ytdlp_path', title: string) => {
    try {
      const files = await api.pickFiles(title, ['exe']);
      if (files[0]) save({ media: { [key]: files[0] } });
    } catch (cause) {
      setError(toAppError(cause));
    }
  };

  return (
    <div className="flex flex-col gap-5 lg:flex-row">
      <nav className="flex shrink-0 gap-1 overflow-x-auto lg:w-48 lg:flex-col" aria-label="Settings sections">
        {SECTIONS.map((entry) => {
          const Icon = entry.icon;
          const active = entry.id === section;
          return (
            <button
              key={entry.id}
              type="button"
              onClick={() => {
                setSection(entry.id);
                setError(null);
              }}
              aria-current={active ? 'true' : undefined}
              className={cx(
                'flex shrink-0 items-center gap-2.5 rounded-[10px] px-3 py-2 text-left text-[13px] font-medium transition-colors',
                active ? 'bg-accent/14 text-fg' : 'text-fg-2 hover:bg-surface-2 hover:text-fg',
              )}
            >
              <Icon className={cx('size-4', active ? 'text-accent' : 'text-fg-3')} />
              {entry.label}
            </button>
          );
        })}
      </nav>

      <div className="min-w-0 flex-1 space-y-4">
        {error ? <ErrorNotice error={error} /> : null}

        {section === 'general' ? (
          <Card>
            <CardHeader title="General" description="Startup, window and accessibility behaviour" icon={<Sliders className="size-4" />} />
            <CardBody className="divide-y divide-line">
              <Row title="Start with Windows" description="Launch GS Downloader when you sign in.">
                <Switch label="Start with Windows" checked={settings.general.start_with_windows} onChange={toggleStartWithWindows} />
              </Row>
              <Row title="Minimize to tray" description="Minimizing hides the window; it stays available in the notification area.">
                <Switch label="Minimize to tray" checked={settings.general.minimize_to_tray} onChange={(checked) => save({ general: { minimize_to_tray: checked } })} />
              </Row>
              <Row title="Start minimized" description="When the application starts, stay in the notification area.">
                <Switch label="Start minimized" checked={settings.general.start_minimized} onChange={(checked) => save({ general: { start_minimized: checked } })} />
              </Row>
              <Row title="Resume unfinished downloads" description="Continue queued downloads after a restart.">
                <Switch label="Resume unfinished downloads" checked={settings.general.resume_downloads_on_startup} onChange={(checked) => save({ general: { resume_downloads_on_startup: checked } })} />
              </Row>
              <Row title="Confirm before quitting" description="Ask before closing while downloads are running.">
                <Switch label="Confirm before quitting" checked={settings.general.confirm_on_exit_with_active} onChange={(checked) => save({ general: { confirm_on_exit_with_active: checked } })} />
              </Row>
              <Row title="Reduce motion" description="Turn off non-essential animation.">
                <Switch label="Reduce motion" checked={settings.general.reduce_motion} onChange={(checked) => save({ general: { reduce_motion: checked } })} />
              </Row>
              <Row title="Reduce effects" description="Turn off blur and background gradients to save resources.">
                <Switch label="Reduce effects" checked={settings.general.reduce_effects} onChange={(checked) => save({ general: { reduce_effects: checked } })} />
              </Row>
              <Row title="Language" description="English is the only language currently available.">
                <p className="text-sm text-fg-2 sm:text-right">English</p>
              </Row>
            </CardBody>
          </Card>
        ) : null}

        {section === 'appearance' ? (
          <Card>
            <CardHeader title="Appearance" description="Theme and accent colour" icon={<Palette className="size-4" />} />
            <CardBody className="divide-y divide-line">
              <Row title="Theme" description="Follow the system setting or pick one.">
                <Segmented
                  value={settings.appearance.theme}
                  onChange={(value) => save({ appearance: { theme: value } })}
                  ariaLabel="Theme"
                  options={[
                    { value: 'dark', label: 'Dark' },
                    { value: 'light', label: 'Light' },
                    { value: 'system', label: 'System', icon: <Monitor className="size-3.5" /> },
                  ]}
                />
              </Row>
              <Row title="Accent colour" description="Used for highlights, progress and selection.">
                <div className="flex flex-wrap gap-2 sm:justify-end">
                  {ACCENTS.map((accent) => (
                    <button
                      key={accent.id}
                      type="button"
                      aria-label={accent.label}
                      title={accent.label}
                      onClick={() => save({ appearance: { accent: accent.id } })}
                      className={cx(
                        'size-7 rounded-full border-2 transition-transform',
                        settings.appearance.accent === accent.id ? 'scale-110 border-fg' : 'border-transparent hover:scale-105',
                      )}
                      style={{ background: accent.color }}
                    />
                  ))}
                </div>
              </Row>
            </CardBody>
          </Card>
        ) : null}

        {section === 'downloads' ? (
          <div className="space-y-4">
            <Card>
              <CardHeader title="Destination" description="Where downloads are saved" icon={<Download className="size-4" />} />
              <CardBody className="space-y-4">
                {dest ? (
                  <DestinationPicker
                    label="Default folder"
                    value={dest.default_dir}
                    onChange={() => {
                      void api
                        .destinationDefaults()
                        .then(setDest)
                        .catch(() => undefined);
                    }}
                  />
                ) : null}
                <p className="text-xs leading-relaxed text-fg-3">
                  Suggested on first run: <span className="select-text text-fg-2">{dest?.suggested_dir}</span>. The folder used for the most recent download is remembered and offered next time.
                </p>
                <Switch
                  label="Ask where to save every time"
                  description="Show the destination picker before each download."
                  checked={settings.downloads.ask_each_time}
                  onChange={(checked) => save({ downloads: { ask_each_time: checked } })}
                />
              </CardBody>
            </Card>

            <Card>
              <CardHeader title="Defaults" description="Applied to new downloads; you can still change them per download" />
              <CardBody className="divide-y divide-line">
                <Row title="Quality">
                  <Select value={settings.downloads.default_quality} onChange={(value) => save({ downloads: { default_quality: value } })} options={QUALITY_OPTIONS} ariaLabel="Default quality" />
                </Row>
                <Row title="Video format">
                  <Select value={settings.downloads.default_video_format} onChange={(value) => save({ downloads: { default_video_format: value } })} options={VIDEO_FORMATS} ariaLabel="Default video format" />
                </Row>
                <Row title="Audio format" description="Used for audio-only downloads.">
                  <Select value={settings.downloads.default_audio_format} onChange={(value) => save({ downloads: { default_audio_format: value } })} options={AUDIO_FORMATS} ariaLabel="Default audio format" />
                </Row>
                <Row title="Audio bitrate">
                  <Select value={String(settings.downloads.default_audio_bitrate)} onChange={(value) => save({ downloads: { default_audio_bitrate: Number(value) } })} options={BITRATES} ariaLabel="Default audio bitrate" />
                </Row>
                <Row title="File name template" description="Tokens are replaced with real metadata.">
                  <div className="space-y-2">
                    <Input
                      value={settings.downloads.filename_template}
                      onChange={(event) => save({ downloads: { filename_template: event.target.value } })}
                      aria-label="File name template"
                      spellCheck={false}
                    />
                    <div className="flex flex-wrap gap-1">
                      {TOKENS.map((token) => (
                        <button
                          key={token}
                          type="button"
                          onClick={() => save({ downloads: { filename_template: `${settings.downloads.filename_template}${token}` } })}
                          className="rounded border border-line bg-surface-2 px-1.5 py-0.5 text-[10px] text-fg-2 hover:border-line-strong hover:text-fg"
                        >
                          {token}
                        </button>
                      ))}
                    </div>
                  </div>
                </Row>
              </CardBody>
            </Card>

            <Card>
              <CardHeader title="Performance" description="Concurrency, retries and speed" />
              <CardBody className="divide-y divide-line">
                <Row title="Maximum simultaneous downloads" description={`${settings.downloads.max_simultaneous} at a time`}>
                  <Slider ariaLabel="Maximum simultaneous downloads" value={settings.downloads.max_simultaneous} min={1} max={8} onChange={(value) => save({ downloads: { max_simultaneous: value } })} />
                </Row>
                <Row title="Automatic retries" description={`${settings.downloads.auto_retries} attempts after a temporary failure`}>
                  <Slider ariaLabel="Automatic retries" value={settings.downloads.auto_retries} min={0} max={10} onChange={(value) => save({ downloads: { auto_retries: value } })} />
                </Row>
                <Row title="Speed limit" description="Applies to all downloads together.">
                  <div className="space-y-2">
                    <Select
                      value={speedValue}
                      onChange={(value) => {
                        if (value === 'custom') {
                          setCustomSpeed(true);
                        } else {
                          setCustomSpeed(false);
                          save({ downloads: { speed_limit_kbps: Number(value) } });
                        }
                      }}
                      options={SPEED_PRESETS}
                      ariaLabel="Speed limit"
                    />
                    {speedValue === 'custom' ? (
                      <Input
                        type="number"
                        min={1}
                        value={settings.downloads.speed_limit_kbps || ''}
                        placeholder="KB per second"
                        aria-label="Custom speed limit in KB per second"
                        onChange={(event) => save({ downloads: { speed_limit_kbps: Math.max(0, Number(event.target.value) || 0) } })}
                      />
                    ) : null}
                  </div>
                </Row>
                <Row title="Connections per file" description={`${settings.downloads.connections_per_download} parallel connections for direct downloads`}>
                  <Slider ariaLabel="Connections per download" value={settings.downloads.connections_per_download} min={1} max={16} onChange={(value) => save({ downloads: { connections_per_download: value } })} />
                </Row>
                <Row title="Concurrent fragments" description={`${settings.downloads.concurrent_fragments} for streamed media`}>
                  <Slider ariaLabel="Concurrent fragments" value={settings.downloads.concurrent_fragments} min={1} max={8} onChange={(value) => save({ downloads: { concurrent_fragments: value } })} />
                </Row>
              </CardBody>
            </Card>
          </div>
        ) : null}

        {section === 'media' ? (
          <Card>
            <CardHeader title="Media" description="Tools and embedding defaults" icon={<Gauge className="size-4" />} />
            <CardBody className="divide-y divide-line">
              <Row title="FFmpeg location" description="Leave empty to use the bundled build.">
                <div className="flex gap-2">
                  <Input
                    value={settings.media.ffmpeg_path ?? ''}
                    placeholder="Bundled"
                    aria-label="Custom FFmpeg location"
                    onChange={(event) => save({ media: { ffmpeg_path: event.target.value.trim() || null } })}
                    spellCheck={false}
                  />
                  <Button size="sm" onClick={() => void pickTool('ffmpeg_path', 'Select ffmpeg.exe')}>
                    Browse
                  </Button>
                </div>
              </Row>
              <Row title="yt-dlp location" description="Leave empty to use the bundled build.">
                <div className="flex gap-2">
                  <Input
                    value={settings.media.ytdlp_path ?? ''}
                    placeholder="Bundled"
                    aria-label="Custom yt-dlp location"
                    onChange={(event) => save({ media: { ytdlp_path: event.target.value.trim() || null } })}
                    spellCheck={false}
                  />
                  <Button size="sm" onClick={() => void pickTool('ytdlp_path', 'Select yt-dlp.exe')}>
                    Browse
                  </Button>
                </div>
              </Row>
              <Row title="Preferred video codec">
                <Select value={settings.media.preferred_video_codec} onChange={(value) => save({ media: { preferred_video_codec: value } })} options={CODECS} ariaLabel="Preferred video codec" />
              </Row>
              <Row title="Embed metadata by default">
                <Switch label="Embed metadata by default" checked={settings.media.embed_metadata} onChange={(checked) => save({ media: { embed_metadata: checked } })} />
              </Row>
              <Row title="Embed thumbnail by default">
                <Switch label="Embed thumbnail by default" checked={settings.media.embed_thumbnail} onChange={(checked) => save({ media: { embed_thumbnail: checked } })} />
              </Row>
              <Row title="Embed subtitles by default">
                <Switch label="Embed subtitles by default" checked={settings.media.embed_subtitles} onChange={(checked) => save({ media: { embed_subtitles: checked } })} />
              </Row>
              <Row title="Subtitle language" description="Language code used when embedding subtitles.">
                <Input value={settings.media.subtitle_language} aria-label="Subtitle language" onChange={(event) => save({ media: { subtitle_language: event.target.value } })} spellCheck={false} />
              </Row>
              <Row title="Subtitle format">
                <Select value={settings.media.subtitle_format} onChange={(value) => save({ media: { subtitle_format: value } })} options={SUBTITLE_FORMATS} ariaLabel="Subtitle format" />
              </Row>
            </CardBody>
          </Card>
        ) : null}

        {section === 'notifications' ? (
          <Card>
            <CardHeader title="Notifications" description="What you are told, and how" icon={<Bell className="size-4" />} />
            <CardBody className="divide-y divide-line">
              <Row title="Show notifications">
                <Switch label="Show notifications" checked={settings.notifications.enabled} onChange={(checked) => save({ notifications: { enabled: checked } })} />
              </Row>
              <Row title="Windows notifications" description="Use the system notification centre when the window is in the background.">
                <Switch label="Windows notifications" checked={settings.notifications.native} disabled={!settings.notifications.enabled} onChange={(checked) => save({ notifications: { native: checked } })} />
              </Row>
              <Row title="Sound" description="Play a short chime with notifications.">
                <Switch label="Sound" checked={settings.notifications.sound} disabled={!settings.notifications.enabled} onChange={(checked) => save({ notifications: { sound: checked } })} />
              </Row>
              <Row title="Download started">
                <Switch label="Download started" checked={settings.notifications.on_start} disabled={!settings.notifications.enabled} onChange={(checked) => save({ notifications: { on_start: checked } })} />
              </Row>
              <Row title="Download completed">
                <Switch label="Download completed" checked={settings.notifications.on_complete} disabled={!settings.notifications.enabled} onChange={(checked) => save({ notifications: { on_complete: checked } })} />
              </Row>
              <Row title="Download failed">
                <Switch label="Download failed" checked={settings.notifications.on_failure} disabled={!settings.notifications.enabled} onChange={(checked) => save({ notifications: { on_failure: checked } })} />
              </Row>
              <Row title="Needs attention" description="For example, a missing destination folder.">
                <Switch label="Needs attention" checked={settings.notifications.on_attention} disabled={!settings.notifications.enabled} onChange={(checked) => save({ notifications: { on_attention: checked } })} />
              </Row>
              <Row title="Queue becomes empty">
                <Switch label="Queue becomes empty" checked={settings.notifications.on_queue_empty} disabled={!settings.notifications.enabled} onChange={(checked) => save({ notifications: { on_queue_empty: checked } })} />
              </Row>
            </CardBody>
          </Card>
        ) : null}

        {section === 'privacy' ? (
          <Card>
            <CardHeader title="Privacy" description="What stays on this computer" icon={<ShieldCheck className="size-4" />} />
            <CardBody className="divide-y divide-line">
              {FEATURES.clipboardMonitoring ? (
                <Row title="Clipboard monitoring" description="Offer a quick download when a supported link is copied. Off by default.">
                  <Switch label="Clipboard monitoring" checked={settings.privacy.clipboard_monitoring} onChange={(checked) => save({ privacy: { clipboard_monitoring: checked } })} />
                </Row>
              ) : null}
              <Row title="Keep history" description="Old records are removed automatically.">
                <Select value={String(settings.privacy.history_retention_days)} onChange={(value) => save({ privacy: { history_retention_days: Number(value) } })} options={RETENTION} ariaLabel="History retention" />
              </Row>
              <Row title="Verbose logging" description="Write more detail to the local log file.">
                <Switch label="Verbose logging" checked={settings.privacy.verbose_logging} onChange={(checked) => save({ privacy: { verbose_logging: checked } })} />
              </Row>
              <Row title="Log full links" description="Off: query strings (which may contain tokens) are stripped from logs.">
                <Switch label="Log full links" checked={settings.privacy.log_full_urls} onChange={(checked) => save({ privacy: { log_full_urls: checked } })} />
              </Row>
              <Row title="Clear history" description="Removes records only; files are not deleted.">
                <Button size="sm" variant="danger" onClick={() => void clearHistory()}>
                  Clear history
                </Button>
              </Row>
              <Row title="Clear temporary files" description="Deletes cached thumbnails.">
                <Button size="sm" onClick={() => void clearTemp()}>
                  Clear temporary files
                </Button>
              </Row>
              <div className="pt-3">
                <p className="text-xs leading-relaxed text-fg-3">
                  GS Downloader does not upload your download history, contains no analytics, and only contacts the internet to fetch metadata, download files and check for updates.
                </p>
              </div>
            </CardBody>
          </Card>
        ) : null}

        {section === 'advanced' ? <AdvancedSection /> : null}
      </div>
    </div>
  );
}

export function FieldLabel({ children }: { children: ReactNode }) {
  return <Field label={String(children)}>{null}</Field>;
}
