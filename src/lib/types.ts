/** Types mirroring the engine's data transfer objects (serde `snake_case`). */

export type ErrorCode =
  | 'invalid_url'
  | 'unsupported_site'
  | 'media_unavailable'
  | 'network'
  | 'rate_limited'
  | 'missing_ffmpeg'
  | 'missing_ytdlp'
  | 'insufficient_disk_space'
  | 'permission_denied'
  | 'invalid_filename'
  | 'destination_unavailable'
  | 'destination_missing'
  | 'conversion_failed'
  | 'corrupt_media'
  | 'download_failed'
  | 'update_failed'
  | 'cancelled'
  | 'file_not_found'
  | 'access_denied'
  | 'invalid_setting'
  | 'database'
  | 'io'
  | 'not_supported'
  | 'busy'
  | 'internal';

export interface AppError {
  code: ErrorCode;
  message: string;
  suggestion?: string;
  details?: string;
}

export interface GeneralSettings {
  start_with_windows: boolean;
  minimize_to_tray: boolean;
  start_minimized: boolean;
  language: string;
  resume_downloads_on_startup: boolean;
  confirm_on_exit_with_active: boolean;
  reduce_motion: boolean;
  reduce_effects: boolean;
}

export interface AppearanceSettings {
  theme: 'dark' | 'light' | 'system';
  accent: 'violet' | 'cyan' | 'blue' | 'emerald' | 'amber' | 'rose';
}

export interface DownloadSettings {
  default_dir: string | null;
  last_used_dir: string | null;
  ask_each_time: boolean;
  default_quality: string;
  default_video_format: string;
  default_audio_format: string;
  default_audio_bitrate: number;
  max_simultaneous: number;
  auto_retries: number;
  speed_limit_kbps: number;
  connections_per_download: number;
  concurrent_fragments: number;
  filename_template: string;
}

export interface MediaSettings {
  ffmpeg_path: string | null;
  ytdlp_path: string | null;
  preferred_video_codec: string;
  embed_metadata: boolean;
  embed_thumbnail: boolean;
  embed_subtitles: boolean;
  subtitle_language: string;
  subtitle_format: string;
}

export interface PrivacySettings {
  clipboard_monitoring: boolean;
  history_retention_days: number;
  verbose_logging: boolean;
  log_full_urls: boolean;
}

export interface NotificationSettings {
  enabled: boolean;
  native: boolean;
  sound: boolean;
  on_start: boolean;
  on_complete: boolean;
  on_failure: boolean;
  on_attention: boolean;
  on_queue_empty: boolean;
}

export interface AppSettings {
  version: number;
  general: GeneralSettings;
  appearance: AppearanceSettings;
  downloads: DownloadSettings;
  media: MediaSettings;
  privacy: PrivacySettings;
  notifications: NotificationSettings;
}

export type FormatKind = 'video' | 'video_only' | 'audio_only' | 'unknown';
export type MediaKind = 'video' | 'audio' | 'file' | 'live';

export interface MediaFormat {
  format_id: string;
  ext: string;
  kind: FormatKind;
  width: number | null;
  height: number | null;
  fps: number | null;
  vcodec: string | null;
  acodec: string | null;
  video_bitrate_kbps: number | null;
  audio_bitrate_kbps: number | null;
  total_bitrate_kbps: number | null;
  filesize: number | null;
  filesize_approx: number | null;
  language: string | null;
  note: string | null;
  protocol: string | null;
  dynamic_range: string | null;
  drm: boolean;
}

export interface QualityOption {
  key: string;
  label: string;
  height: number | null;
  available: boolean;
  estimated_size: number | null;
  size_is_estimate: boolean;
  hdr: boolean;
  fps: number | null;
}

export interface SubtitleTrack {
  language: string;
  name: string | null;
  formats: string[];
  automatic: boolean;
}

export interface MediaInfo {
  source_url: string;
  platform_id: string;
  platform: string;
  kind: MediaKind;
  id: string;
  title: string;
  uploader: string | null;
  duration_seconds: number | null;
  upload_date: string | null;
  description: string | null;
  thumbnail_url: string | null;
  thumbnail_path: string | null;
  webpage_url: string | null;
  max_height: number | null;
  max_resolution_label: string | null;
  formats: MediaFormat[];
  qualities: QualityOption[];
  audio_languages: string[];
  subtitles: SubtitleTrack[];
  auto_captions: SubtitleTrack[];
  file_size: number | null;
  file_name: string | null;
  content_type: string | null;
  is_live: boolean;
  notes: string[];
}

export type SelectionMode = 'best' | 'resolution' | 'audio_only' | 'format' | 'original_file';

export interface FormatSelection {
  mode: SelectionMode;
  height: number | null;
  format_id: string | null;
  container: string;
  video_codec: string;
  audio_format: string;
  audio_bitrate_kbps: number;
  audio_language: string | null;
  allow_reencode: boolean;
}

export interface AdvancedOptions {
  embed_thumbnail: boolean;
  embed_metadata: boolean;
  embed_subtitles: boolean;
  write_subtitles: boolean;
  subtitle_languages: string[];
  subtitle_format: string | null;
}

export interface ResolvedFormat {
  selector: string;
  merge_container: string | null;
  remux_container: string | null;
  recode_container: string | null;
  audio_extraction: { format: string; quality: string | null } | null;
  label: string;
  extension: string;
  estimated_size: number | null;
  size_is_estimate: boolean;
  needs_merge: boolean;
  video_format_id: string | null;
  audio_format_id: string | null;
  expected_video_size: number | null;
  expected_audio_size: number | null;
  resolution: number | null;
  warnings: string[];
}

export type ItemStatus = 'queued' | 'active' | 'paused' | 'completed' | 'failed' | 'cancelled';
export type TransferStage =
  | 'queued'
  | 'connecting'
  | 'downloading'
  | 'processing'
  | 'merging'
  | 'converting'
  | 'embedding'
  | 'finishing'
  | 'paused'
  | 'done';

export interface TransferProgress {
  id: string;
  downloaded_bytes: number;
  total_bytes: number | null;
  percent: number | null;
  speed_bps: number;
  average_bps: number;
  peak_bps: number;
  eta_seconds: number | null;
  connections: number;
  stage: TransferStage;
  detail: string | null;
}

export interface QueueItem {
  id: string;
  kind: 'media' | 'direct';
  url: string;
  title: string;
  thumbnail: string | null;
  platform: string;
  label: string;
  dest_dir: string;
  filename: string | null;
  manual_filename: string | null;
  status: ItemStatus;
  error: AppError | null;
  warning: string | null;
  position: number;
  file_path: string | null;
  file_size: number | null;
  created_at: string;
  updated_at: string;
  progress?: TransferProgress;
}

export interface QueueStats {
  active: number;
  queued: number;
  paused: number;
  completed: number;
  failed: number;
  total: number;
}

export interface NewQueueItem {
  url: string;
  dest_dir?: string | null;
  manual_filename?: string | null;
  info?: MediaInfo | null;
  selection?: FormatSelection | null;
  advanced?: AdvancedOptions | null;
  force_direct?: boolean;
}

export interface HistoryEntry {
  id: string;
  title: string;
  filename: string;
  url: string;
  platform: string;
  kind: string;
  resolution: string | null;
  format: string | null;
  file_size: number | null;
  dest_path: string;
  status: string;
  error_message: string | null;
  duration_seconds: number | null;
  thumbnail: string | null;
  side_files: string[];
  spec: string | null;
  downloaded_at: string;
  file_exists: boolean;
}

export interface HistoryQuery {
  search?: string | null;
  sort?: string;
  format?: string | null;
  status?: string | null;
  limit?: number;
  offset?: number;
}

export interface HistoryPage {
  items: HistoryEntry[];
  total: number;
}

export interface DayStat {
  date: string;
  bytes: number;
  count: number;
}

export interface HistoryStats {
  total_bytes: number;
  completed: number;
  failed: number;
  total: number;
  last_7_days: DayStat[];
}

export interface DestinationInfo {
  path: string;
  exists: boolean;
  is_dir: boolean;
  writable: boolean;
  is_default: boolean;
  is_last_used: boolean;
  free_bytes: number | null;
}

export interface DestinationDefaults {
  default_dir: string;
  suggested_dir: string;
  last_used_dir: string | null;
  effective_dir: string;
  ask_each_time: boolean;
  effective: DestinationInfo;
}

export interface ToolStatus {
  key: string;
  name: string;
  available: boolean;
  version: string | null;
  path: string | null;
  source: string | null;
  error: string | null;
}

export interface DependencyReport {
  ytdlp: ToolStatus;
  ffmpeg: ToolStatus;
  ffprobe: ToolStatus;
  all_ok: boolean;
}

export interface AppInfo {
  name: string;
  version: string;
  identifier: string;
  os: string;
  arch: string;
  data_dir: string;
  cache_dir: string;
  log_path: string;
  database_path: string;
}

export interface UpdateInfo {
  available: boolean;
  current_version: string;
  version: string | null;
  notes: string | null;
  date: string | null;
}

export interface ToolUpdateInfo {
  tool: string;
  current_version: string | null;
  latest_version: string | null;
  update_available: boolean;
  supported: boolean;
}

export interface DetectedLink {
  url: string;
  kind: 'media' | 'direct';
  platform: string;
}

export interface LogEntry {
  timestamp: string;
  level: 'debug' | 'info' | 'warn' | 'error';
  module: string;
  message: string;
}

export type NotificationKind =
  | 'download_started'
  | 'download_completed'
  | 'download_failed'
  | 'attention'
  | 'queue_empty'
  | 'info';

export interface NotificationAction {
  kind: 'open_file' | 'open_folder' | 'view_queue' | 'view_history';
  label: string;
  path: string | null;
}

export interface VideoStream {
  codec: string;
  width: number;
  height: number;
  bitrate_kbps: number | null;
  fps: number | null;
  pix_fmt: string | null;
}

export interface AudioStream {
  codec: string;
  sample_rate: number | null;
  channels: number | null;
  bitrate_kbps: number | null;
}

export interface MediaProbe {
  path: string;
  file_name: string;
  size: number;
  duration_seconds: number | null;
  format_name: string;
  video: VideoStream | null;
  audio: AudioStream | null;
}

export interface ConversionOptions {
  target: string;
  resolution: number | null;
  preset: string;
  audio_bitrate_kbps: number | null;
}

export type PlanMode =
  | 'stream_copy'
  | 'audio_reencode'
  | 'video_reencode'
  | 'video_and_audio_reencode'
  | 'audio_copy'
  | 'audio_encode';

export interface ConversionPlan {
  mode: PlanMode;
  args: string[];
  output_extension: string;
  estimated_size: number | null;
  size_is_estimate: boolean;
  summary: string;
  warnings: string[];
}

export interface ConversionRequest {
  input: string;
  output_dir: string | null;
  options: ConversionOptions;
}

export type JobStatus = 'queued' | 'running' | 'completed' | 'failed' | 'cancelled';

export interface ConversionJob {
  id: string;
  input: string;
  file_name: string;
  target: string;
  output: string | null;
  status: JobStatus;
  progress: number;
  summary: string | null;
  mode: PlanMode | null;
  size: number | null;
  error: AppError | null;
}

export interface SubtitleInfo {
  path: string;
  file_name: string;
  format: string;
  cues: number;
  language: string | null;
  duration_ms: number | null;
  size: number;
}

export interface SubtitleAvailability {
  title: string;
  platform: string;
  subtitles: SubtitleTrack[];
  auto_captions: SubtitleTrack[];
}

export interface Notification {
  id: string;
  kind: NotificationKind;
  title: string;
  body: string;
  item_id: string | null;
  actions: NotificationAction[];
  created_at: string;
}
