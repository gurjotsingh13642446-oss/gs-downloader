import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type {
  AppError,
  AppInfo,
  AppSettings,
  ConversionJob,
  ConversionOptions,
  ConversionPlan,
  ConversionRequest,
  MediaProbe,
  DependencyReport,
  DestinationDefaults,
  DestinationInfo,
  FormatSelection,
  HistoryEntry,
  HistoryPage,
  HistoryQuery,
  HistoryStats,
  LogEntry,
  MediaInfo,
  NewQueueItem,
  Notification,
  QueueItem,
  QueueStats,
  ResolvedFormat,
  SubtitleAvailability,
  SubtitleInfo,
  ToolUpdateInfo,
  UpdateInfo,
} from './types';

/** Every backend command, typed. Errors are always `AppError`. */
export const api = {
  // application and window
  appInfo: () => invoke<AppInfo>('app_info'),
  appReady: () => invoke<void>('app_ready'),
  appQuit: () => invoke<void>('app_quit'),
  windowMinimize: () => invoke<void>('window_minimize'),
  windowToggleMaximize: () => invoke<void>('window_toggle_maximize'),
  windowClose: () => invoke<void>('window_close'),
  windowHide: () => invoke<void>('window_hide'),
  openExternalUrl: (url: string) => invoke<void>('open_external_url', { url }),

  // settings
  getSettings: () => invoke<AppSettings>('get_settings'),
  updateSettings: (patch: unknown) => invoke<AppSettings>('update_settings', { patch }),
  resetSettings: () => invoke<AppSettings>('reset_settings'),
  setStartWithWindows: (enabled: boolean) => invoke<AppSettings>('set_start_with_windows', { enabled }),

  // downloader
  analyzeUrl: (url: string, prefer?: 'media' | 'direct') => invoke<MediaInfo>('analyze_url', { url, prefer }),
  resolveFormat: (info: MediaInfo, selection: FormatSelection) => invoke<ResolvedFormat>('resolve_format', { info, selection }),
  previewFilename: (info: MediaInfo, selection: FormatSelection, manual?: string) =>
    invoke<string>('preview_filename', { info, selection, manual }),

  // queue
  queueList: () => invoke<QueueItem[]>('queue_list'),
  queueStats: () => invoke<QueueStats>('queue_stats'),
  queueAdd: (items: NewQueueItem[]) => invoke<QueueItem[]>('queue_add', { items }),
  queuePause: (id: string) => invoke<void>('queue_pause', { id }),
  queueResume: (id: string) => invoke<void>('queue_resume', { id }),
  queueCancel: (id: string) => invoke<void>('queue_cancel', { id }),
  queueRetry: (id: string) => invoke<void>('queue_retry', { id }),
  queueRemove: (id: string) => invoke<void>('queue_remove', { id }),
  queueClear: () => invoke<number>('queue_clear'),
  queueMove: (id: string, direction: 'up' | 'down' | 'top' | 'bottom') => invoke<void>('queue_move', { id, direction }),
  queuePauseAll: () => invoke<void>('queue_pause_all'),
  queueResumeAll: () => invoke<void>('queue_resume_all'),
  queueCancelAll: () => invoke<void>('queue_cancel_all'),

  // history
  historyList: (query: HistoryQuery) => invoke<HistoryPage>('history_list', { query }),
  historyRecent: (limit?: number) => invoke<HistoryEntry[]>('history_recent', { limit }),
  historyStats: () => invoke<HistoryStats>('history_stats'),
  historyFormats: () => invoke<string[]>('history_formats'),
  historyRemove: (id: string) => invoke<void>('history_remove', { id }),
  historyClear: () => invoke<number>('history_clear'),
  historyDeleteFile: (id: string) => invoke<void>('history_delete_file', { id }),
  historyOpenFile: (id: string) => invoke<void>('history_open_file', { id }),
  historyOpenFolder: (id: string) => invoke<void>('history_open_folder', { id }),
  historyDownloadAgain: (id: string) => invoke<QueueItem>('history_download_again', { id }),

  // destinations and files
  destinationDefaults: () => invoke<DestinationDefaults>('destination_defaults'),
  destinationDescribe: (path: string) => invoke<DestinationInfo>('destination_describe', { path }),
  destinationEnsure: (path: string, create: boolean) => invoke<DestinationInfo>('destination_ensure', { path, create }),
  destinationSetDefault: (path: string, create: boolean) => invoke<DestinationInfo>('destination_set_default', { path, create }),
  pickFolder: (title?: string, start?: string) => invoke<DestinationInfo | null>('pick_folder', { title, start }),
  pickFiles: (title: string, extensions: string[]) => invoke<string[]>('pick_files', { title, extensions }),
  openPath: (path: string) => invoke<void>('open_path', { path }),
  revealPath: (path: string) => invoke<void>('reveal_path', { path }),
  readClipboardText: () => invoke<string | null>('read_clipboard_text'),

  // converter
  converterProbe: (path: string) => invoke<MediaProbe>('converter_probe', { path }),
  converterPlan: (path: string, options: ConversionOptions) => invoke<ConversionPlan>('converter_plan', { path, options }),
  converterSubmit: (items: ConversionRequest[]) => invoke<ConversionJob[]>('converter_submit', { items }),
  converterList: () => invoke<ConversionJob[]>('converter_list'),
  converterCancel: (id: string) => invoke<void>('converter_cancel', { id }),
  converterClear: () => invoke<number>('converter_clear'),
  approveDropped: (paths: string[]) => invoke<number>('approve_dropped', { paths }),

  // subtitles
  subtitlesDetect: (url: string) => invoke<SubtitleAvailability>('subtitles_detect', { url }),
  subtitlesDownload: (request: {
    url: string;
    destDir: string;
    filenameBase: string;
    languages: string[];
    format: string | null;
    automatic: boolean;
  }) => invoke<string[]>('subtitles_download', request),
  subtitlesInspect: (path: string) => invoke<SubtitleInfo>('subtitles_inspect', { path }),
  subtitlesConvert: (paths: string[], target: string, outputDir: string | null) =>
    invoke<string[]>('subtitles_convert', { paths, target, outputDir }),
  subtitlesRename: (path: string, newName: string) => invoke<string>('subtitles_rename', { path, newName }),
  subtitlesAttach: (subtitle: string, video: string, language: string | null) =>
    invoke<string>('subtitles_attach', { subtitle, video, language }),
  subtitlesFindVideo: (subtitle: string, dir: string) => invoke<string | null>('subtitles_find_video', { subtitle, dir }),

  // yt-dlp updates
  checkYtdlpUpdate: () => invoke<ToolUpdateInfo>('check_ytdlp_update'),
  updateYtdlp: () => invoke<string>('update_ytdlp'),

  // system
  checkDependencies: () => invoke<DependencyReport>('check_dependencies'),
  getLogs: (limit?: number) => invoke<LogEntry[]>('get_logs', { limit }),
  clearLogs: () => invoke<void>('clear_logs'),
  openLogFolder: () => invoke<void>('open_log_folder'),
  clearTempFiles: () => invoke<number>('clear_temp_files'),
  exportDiagnostics: () => invoke<string>('export_diagnostics'),
  checkAppUpdate: () => invoke<UpdateInfo>('check_app_update'),
  installAppUpdate: () => invoke<void>('install_app_update'),
};

export function onEvent<T>(name: string, handler: (payload: T) => void): Promise<UnlistenFn> {
  return listen<T>(name, (event) => handler(event.payload));
}

/** Event names emitted by the engine. */
export const events = {
  queueItem: 'queue:item',
  queueProgress: 'queue:progress',
  historyChanged: 'history:changed',
  notification: 'notification:new',
  settingsChanged: 'settings:changed',
  updateProgress: 'update:progress',
  confirmQuit: 'app:confirm-quit',
  converterJob: 'converter:job',
  converterProgress: 'converter:progress',
  dragDrop: 'tauri://drag-drop',
  clipboardUrl: 'clipboard:url',
  toolsUpdateProgress: 'tools:update-progress',
} as const;

export function isAppError(value: unknown): value is AppError {
  return (
    typeof value === 'object' &&
    value !== null &&
    'code' in value &&
    'message' in value &&
    typeof (value as { message: unknown }).message === 'string'
  );
}

/** Turns anything thrown by a command into a readable message. */
export function errorMessage(error: unknown): string {
  if (isAppError(error)) return error.suggestion ? `${error.message} ${error.suggestion}` : error.message;
  if (error instanceof Error) return error.message;
  return String(error);
}

export function toAppError(error: unknown): AppError {
  if (isAppError(error)) return error;
  return { code: 'internal', message: error instanceof Error ? error.message : String(error) };
}

export type { Notification };
