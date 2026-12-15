import { useState } from 'react';
import { Check, ChevronDown, ChevronUp, SlidersHorizontal } from 'lucide-react';
import { Field, Select, Switch } from '../../components/ui/inputs';
import { Button, cx } from '../../components/ui/primitives';
import { formatBytes } from '../../lib/format';
import type { AdvancedOptions, FormatSelection, MediaInfo } from '../../lib/types';

const CONTAINERS = [
  { value: 'auto', label: 'Automatic (recommended)' },
  { value: 'mp4', label: 'MP4' },
  { value: 'mkv', label: 'MKV' },
  { value: 'webm', label: 'WebM' },
];

const CODECS = [
  { value: 'auto', label: 'Best available' },
  { value: 'avc', label: 'H.264' },
  { value: 'vp9', label: 'VP9' },
  { value: 'av1', label: 'AV1' },
  { value: 'hevc', label: 'HEVC' },
];

const AUDIO_FORMATS = [
  { value: 'original', label: 'Original audio (no conversion)' },
  { value: 'mp3', label: 'MP3' },
  { value: 'm4a', label: 'M4A (AAC)' },
  { value: 'wav', label: 'WAV' },
  { value: 'flac', label: 'FLAC' },
];

const BITRATES = [
  { value: '0', label: 'Best available' },
  { value: '96', label: '96 kbps' },
  { value: '128', label: '128 kbps' },
  { value: '192', label: '192 kbps' },
  { value: '256', label: '256 kbps' },
  { value: '320', label: '320 kbps' },
];

const SUBTITLE_FORMATS = [
  { value: 'srt', label: 'SRT' },
  { value: 'vtt', label: 'WebVTT' },
  { value: 'ass', label: 'ASS' },
  { value: 'ssa', label: 'SSA' },
];

export function FormatOptions({
  info,
  selection,
  onChange,
  advanced,
  onAdvancedChange,
}: {
  info: MediaInfo;
  selection: FormatSelection;
  onChange: (selection: FormatSelection) => void;
  advanced: AdvancedOptions;
  onAdvancedChange: (advanced: AdvancedOptions) => void;
}) {
  const [showAdvanced, setShowAdvanced] = useState(false);
  const isAudio = selection.mode === 'audio_only';
  const patch = (partial: Partial<FormatSelection>) => onChange({ ...selection, ...partial });
  const patchAdvanced = (partial: Partial<AdvancedOptions>) => onAdvancedChange({ ...advanced, ...partial });

  const selectQuality = (key: string) => {
    if (key === 'best') patch({ mode: 'best', height: null });
    else if (key === 'audio') patch({ mode: 'audio_only', height: null });
    else patch({ mode: 'resolution', height: Number(key) });
  };

  const isSelected = (key: string) =>
    (selection.mode === 'best' && key === 'best') ||
    (selection.mode === 'audio_only' && key === 'audio') ||
    (selection.mode === 'resolution' && String(selection.height) === key);

  const subtitleTracks = [...info.subtitles, ...info.auto_captions];
  const wantsSubtitles = advanced.write_subtitles || advanced.embed_subtitles;
  const toggleLanguage = (language: string) => {
    const next = advanced.subtitle_languages.includes(language)
      ? advanced.subtitle_languages.filter((entry) => entry !== language)
      : [...advanced.subtitle_languages, language];
    patchAdvanced({ subtitle_languages: next });
  };

  return (
    <div className="space-y-5">
      <div>
        <p className="mb-2 text-xs font-medium text-fg-2">Quality</p>
        <div className="grid grid-cols-2 gap-2 sm:grid-cols-3">
          {info.qualities.map((quality) => (
            <button
              key={quality.key}
              type="button"
              onClick={() => selectQuality(quality.key)}
              aria-pressed={isSelected(quality.key)}
              className={cx(
                'flex items-center justify-between gap-2 rounded-xl border px-3 py-2.5 text-left transition-colors',
                isSelected(quality.key) ? 'border-accent bg-accent/12' : 'border-line bg-surface-2 hover:border-line-strong',
              )}
            >
              <span className="min-w-0">
                <span className="block truncate text-xs font-semibold text-fg">{quality.label}</span>
                <span className="block text-[11px] text-fg-3">
                  {quality.estimated_size
                    ? `${quality.size_is_estimate ? '≈ ' : ''}${formatBytes(quality.estimated_size)}`
                    : 'Size unknown'}
                  {quality.hdr ? ' · HDR' : ''}
                </span>
              </span>
              {isSelected(quality.key) ? <Check className="size-4 shrink-0 text-accent" /> : null}
            </button>
          ))}
        </div>
      </div>

      {isAudio ? (
        <div className="grid gap-4 sm:grid-cols-2">
          <Field label="Audio format" htmlFor="audio-format">
            <Select id="audio-format" value={selection.audio_format} onChange={(value) => patch({ audio_format: value })} options={AUDIO_FORMATS} />
          </Field>
          {selection.audio_format === 'mp3' || selection.audio_format === 'm4a' ? (
            <Field label="Bitrate" htmlFor="audio-bitrate">
              <Select id="audio-bitrate" value={String(selection.audio_bitrate_kbps)} onChange={(value) => patch({ audio_bitrate_kbps: Number(value) })} options={BITRATES} />
            </Field>
          ) : null}
        </div>
      ) : (
        <div className="grid gap-4 sm:grid-cols-2">
          <Field label="Container" htmlFor="container">
            <Select id="container" value={selection.container} onChange={(value) => patch({ container: value })} options={CONTAINERS} />
          </Field>
          <Field label="Preferred video codec" htmlFor="codec">
            <Select id="codec" value={selection.video_codec} onChange={(value) => patch({ video_codec: value })} options={CODECS} />
          </Field>
        </div>
      )}

      {info.audio_languages.length > 0 ? (
        <Field label="Audio language" htmlFor="audio-language" className="max-w-xs">
          <Select
            id="audio-language"
            value={selection.audio_language ?? ''}
            onChange={(value) => patch({ audio_language: value || null })}
            options={[{ value: '', label: 'Default' }, ...info.audio_languages.map((language) => ({ value: language, label: language }))]}
          />
        </Field>
      ) : null}

      <div>
        <Button variant="ghost" size="sm" icon={<SlidersHorizontal className="size-3.5" />} onClick={() => setShowAdvanced((value) => !value)} className="-ml-3">
          Advanced options
          {showAdvanced ? <ChevronUp className="size-3.5" /> : <ChevronDown className="size-3.5" />}
        </Button>
        {showAdvanced ? (
          <div className="mt-3 space-y-4 rounded-xl border border-line bg-surface-2/50 p-4">
            {!isAudio && selection.container !== 'auto' ? (
              <Switch
                label="Allow re-encoding for the chosen container"
                description="Off: the streams are copied untouched, and MKV is used when the container cannot hold them."
                checked={selection.allow_reencode}
                onChange={(checked) => patch({ allow_reencode: checked })}
              />
            ) : null}
            <Switch label="Embed thumbnail" description="Adds the cover image to the file." checked={advanced.embed_thumbnail} onChange={(checked) => patchAdvanced({ embed_thumbnail: checked })} />
            <Switch label="Embed metadata" description="Title, creator and date inside the file." checked={advanced.embed_metadata} onChange={(checked) => patchAdvanced({ embed_metadata: checked })} />
            {subtitleTracks.length > 0 ? (
              <>
                <Switch label="Embed subtitles" description="Muxes the selected tracks into the video." checked={advanced.embed_subtitles} onChange={(checked) => patchAdvanced({ embed_subtitles: checked })} />
                <Switch label="Save subtitle files" description="Also keeps .srt/.vtt files next to the video." checked={advanced.write_subtitles} onChange={(checked) => patchAdvanced({ write_subtitles: checked })} />
                {wantsSubtitles ? (
                  <div className="space-y-3">
                    <div>
                      <p className="mb-1.5 text-xs font-medium text-fg-2">Subtitle languages</p>
                      <div className="flex flex-wrap gap-1.5">
                        {subtitleTracks.map((track) => {
                          const active = advanced.subtitle_languages.includes(track.language);
                          return (
                            <button
                              key={`${track.automatic ? 'auto' : 'sub'}-${track.language}`}
                              type="button"
                              onClick={() => toggleLanguage(track.language)}
                              aria-pressed={active}
                              className={cx(
                                'rounded-full border px-2.5 py-1 text-[11px] font-medium transition-colors',
                                active ? 'border-accent bg-accent/14 text-accent' : 'border-line bg-surface text-fg-2 hover:border-line-strong',
                              )}
                            >
                              {track.name ?? track.language}
                              {track.automatic ? ' (auto)' : ''}
                            </button>
                          );
                        })}
                      </div>
                    </div>
                    <Field label="Subtitle format" htmlFor="subtitle-format" className="max-w-xs">
                      <Select
                        id="subtitle-format"
                        value={advanced.subtitle_format ?? 'srt'}
                        onChange={(value) => patchAdvanced({ subtitle_format: value })}
                        options={SUBTITLE_FORMATS}
                      />
                    </Field>
                  </div>
                ) : null}
              </>
            ) : (
              <p className="text-xs text-fg-3">This source does not list any subtitles.</p>
            )}
          </div>
        ) : null}
      </div>
    </div>
  );
}
