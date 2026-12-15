//! Tauri commands: the only way the webview can reach the engine.
//!
//! Every command validates its inputs through the engine's security layer, and every
//! filesystem operation is limited to folders the user has approved (download folders,
//! folders picked in a dialog, and files recorded in the history).

use gs_core::destination_manager::{DestinationInfo, DestinationManager};
use gs_core::download_history::{HistoryEntry, HistoryPage, HistoryQuery, HistoryStats};
use gs_core::download_queue::{media_filename_base, HistorySpec, ItemSpec, NewQueueItem, QueueItem, QueueStats};
use gs_core::error::{AppError, ErrorCode};
use gs_core::format_selector::{resolve_selection, FormatSelection, ResolvedFormat};
use gs_core::logging_service::LogEntry;
use gs_core::media_metadata::MediaInfo;
use gs_core::security::filename::sanitize_filename;
use gs_core::security::url::validate_url;
use gs_core::settings_manager::AppSettings;
use gs_core::subtitle_manager::{self as subtitles, SubtitleAvailability, SubtitleInfo};
use gs_core::tool_updater::ToolUpdateInfo;
use gs_core::tools::DependencyReport;
use gs_core::video_converter::{self as converter, ConversionJob, ConversionOptions, ConversionPlan, ConversionRequest, MediaProbe};
use gs_core::AppCore;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

pub struct AppState {
    pub core: Arc<AppCore>,
}

fn internal(message: &str, err: impl std::fmt::Display) -> AppError {
    AppError::internal(message).with_details(err.to_string())
}

// ---- application and window ----------------------------------------------------------

#[derive(Serialize)]
pub struct AppInfo {
    name: String,
    version: String,
    identifier: String,
    os: String,
    arch: String,
    data_dir: String,
    cache_dir: String,
    log_path: String,
    database_path: String,
}

#[tauri::command]
pub fn app_info(app: AppHandle, state: State<'_, AppState>) -> AppInfo {
    let core = &state.core;
    AppInfo {
        name: "GS Downloader".into(),
        version: app.package_info().version.to_string(),
        identifier: app.config().identifier.clone(),
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        data_dir: core.config.data_dir.display().to_string(),
        cache_dir: core.config.cache_dir.display().to_string(),
        log_path: core.logs.log_path().display().to_string(),
        database_path: core.database_path().display().to_string(),
    }
}

/// Called by the interface once it has finished starting up.
#[tauri::command]
pub fn app_ready(window: tauri::WebviewWindow) {
    let _ = window.show();
    let _ = window.set_focus();
}

#[tauri::command]
pub fn app_quit(app: AppHandle) {
    app.exit(0);
}

#[tauri::command]
pub fn window_minimize(window: tauri::WebviewWindow, state: State<'_, AppState>) -> Result<(), AppError> {
    let result = if state.core.settings.get().general.minimize_to_tray {
        window.hide()
    } else {
        window.minimize()
    };
    result.map_err(|err| internal("The window could not be minimised.", err))
}

#[tauri::command]
pub fn window_toggle_maximize(window: tauri::WebviewWindow) -> Result<(), AppError> {
    let maximized = window.is_maximized().unwrap_or(false);
    let result = if maximized { window.unmaximize() } else { window.maximize() };
    result.map_err(|err| internal("The window could not be resized.", err))
}

#[tauri::command]
pub fn window_close(window: tauri::WebviewWindow) -> Result<(), AppError> {
    window.close().map_err(|err| internal("The window could not be closed.", err))
}

#[tauri::command]
pub fn window_hide(window: tauri::WebviewWindow) -> Result<(), AppError> {
    window.hide().map_err(|err| internal("The window could not be hidden.", err))
}

#[tauri::command]
pub fn open_external_url(app: AppHandle, url: String) -> Result<(), AppError> {
    let parsed = validate_url(&url)?;
    app.opener()
        .open_url(parsed.to_string(), None::<&str>)
        .map_err(|err| internal("The link could not be opened.", err))
}

// ---- settings ------------------------------------------------------------------------

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> AppSettings {
    state.core.settings.get()
}

#[tauri::command]
pub fn update_settings(state: State<'_, AppState>, patch: serde_json::Value) -> Result<AppSettings, AppError> {
    state.core.settings.patch(&patch)
}

#[tauri::command]
pub fn reset_settings(state: State<'_, AppState>) -> Result<AppSettings, AppError> {
    state.core.settings.reset()
}

#[tauri::command]
pub fn set_start_with_windows(app: AppHandle, state: State<'_, AppState>, enabled: bool) -> Result<AppSettings, AppError> {
    use tauri_plugin_autostart::ManagerExt;
    let manager = app.autolaunch();
    let result = if enabled { manager.enable() } else { manager.disable() };
    result.map_err(|err| {
        AppError::new(ErrorCode::Internal, "The Windows startup setting could not be changed.")
            .with_suggestion("Check that GS Downloader is allowed to start with Windows.")
            .with_details(err.to_string())
    })?;
    state.core.settings.update(|settings| settings.general.start_with_windows = enabled)
}

// ---- downloader ----------------------------------------------------------------------

#[tauri::command]
pub async fn analyze_url(state: State<'_, AppState>, url: String, prefer: Option<String>) -> Result<MediaInfo, AppError> {
    let core = state.core.clone();
    let parsed = validate_url(&url)?;
    let adapter = core.adapters.for_url(&parsed, prefer.as_deref());
    let mut info = adapter.fetch_metadata(&parsed, &core.adapter_context()).await?;
    if info.thumbnail_path.is_none() {
        if let Some(thumbnail_url) = info.thumbnail_url.clone() {
            if let Ok(path) = core.thumbnails.fetch(&thumbnail_url).await {
                info.thumbnail_path = Some(path.display().to_string());
            }
        }
    }
    Ok(info)
}

#[tauri::command]
pub fn resolve_format(info: MediaInfo, selection: FormatSelection) -> Result<ResolvedFormat, AppError> {
    resolve_selection(&info, &selection)
}

#[tauri::command]
pub fn preview_filename(
    state: State<'_, AppState>,
    info: MediaInfo,
    selection: FormatSelection,
    manual: Option<String>,
) -> Result<String, AppError> {
    if let Some(manual) = manual.filter(|name| !name.trim().is_empty()) {
        return Ok(sanitize_filename(&manual, "download"));
    }
    let resolved = resolve_selection(&info, &selection)?;
    let template = state.core.settings.get().downloads.filename_template;
    Ok(media_filename_base(&template, &info, &resolved, &selection))
}

// ---- queue ---------------------------------------------------------------------------

#[tauri::command]
pub fn queue_list(state: State<'_, AppState>) -> Vec<QueueItem> {
    state.core.queue.list()
}

#[tauri::command]
pub fn queue_stats(state: State<'_, AppState>) -> QueueStats {
    state.core.queue.stats()
}

#[tauri::command]
pub async fn queue_add(state: State<'_, AppState>, items: Vec<NewQueueItem>) -> Result<Vec<QueueItem>, AppError> {
    if items.is_empty() {
        return Err(AppError::new(ErrorCode::InvalidUrl, "There is nothing to download."));
    }
    if items.len() > 100 {
        return Err(AppError::new(ErrorCode::InvalidSetting, "Add at most 100 downloads at once."));
    }
    state.core.queue.add(items).await
}

#[tauri::command]
pub fn queue_pause(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    state.core.queue.pause(&id)
}

#[tauri::command]
pub fn queue_resume(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    state.core.queue.resume(&id)
}

#[tauri::command]
pub fn queue_cancel(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    state.core.queue.cancel(&id)
}

#[tauri::command]
pub fn queue_retry(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    state.core.queue.retry(&id)
}

#[tauri::command]
pub fn queue_remove(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    state.core.queue.remove(&id)
}

#[tauri::command]
pub fn queue_clear(state: State<'_, AppState>) -> Result<u64, AppError> {
    state.core.queue.clear()
}

#[tauri::command]
pub fn queue_move(state: State<'_, AppState>, id: String, direction: String) -> Result<(), AppError> {
    state.core.queue.move_item(&id, &direction)
}

#[tauri::command]
pub fn queue_pause_all(state: State<'_, AppState>) {
    state.core.queue.pause_all();
}

#[tauri::command]
pub fn queue_resume_all(state: State<'_, AppState>) {
    state.core.queue.resume_all();
}

#[tauri::command]
pub fn queue_cancel_all(state: State<'_, AppState>) {
    state.core.queue.cancel_all();
}

// ---- history -------------------------------------------------------------------------

#[tauri::command]
pub fn history_list(state: State<'_, AppState>, query: HistoryQuery) -> Result<HistoryPage, AppError> {
    state.core.history.list(&query)
}

#[tauri::command]
pub fn history_recent(state: State<'_, AppState>, limit: Option<u32>) -> Result<Vec<HistoryEntry>, AppError> {
    state.core.history.recent(limit.unwrap_or(8).clamp(1, 50))
}

#[tauri::command]
pub fn history_stats(state: State<'_, AppState>) -> Result<HistoryStats, AppError> {
    state.core.history.stats()
}

#[tauri::command]
pub fn history_formats(state: State<'_, AppState>) -> Result<Vec<String>, AppError> {
    state.core.history.formats()
}

#[tauri::command]
pub fn history_remove(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    state.core.history.remove(&id)
}

#[tauri::command]
pub fn history_clear(state: State<'_, AppState>) -> Result<u64, AppError> {
    state.core.history.clear()
}

#[tauri::command]
pub fn history_delete_file(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    state.core.history.delete_file(&id)
}

#[tauri::command]
pub fn history_open_file(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    let entry = state.core.history.get(&id)?;
    if !entry.file_exists {
        return Err(AppError::new(ErrorCode::FileNotFound, "The downloaded file is no longer at its recorded location.")
            .with_suggestion("It may have been moved or deleted. The history entry can still be removed."));
    }
    state.core.platform.open_file(Path::new(&entry.dest_path))
}

#[tauri::command]
pub fn history_open_folder(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    let entry = state.core.history.get(&id)?;
    let path = Path::new(&entry.dest_path);
    if entry.file_exists {
        state.core.platform.reveal_in_folder(path)
    } else {
        match path.parent() {
            Some(parent) if parent.is_dir() => state.core.platform.open_folder(parent),
            _ => Err(AppError::new(ErrorCode::FileNotFound, "The folder no longer exists.")),
        }
    }
}

#[tauri::command]
pub async fn history_download_again(state: State<'_, AppState>, id: String) -> Result<QueueItem, AppError> {
    let core = state.core.clone();
    let entry = core.history.get(&id)?;
    let spec: HistorySpec = serde_json::from_str(entry.spec.as_deref().unwrap_or("{}"))
        .map_err(|_| AppError::new(ErrorCode::InvalidSetting, "This entry cannot be downloaded again."))?;
    let (info, selection, advanced, force_direct) = match spec.spec {
        ItemSpec::Media {
            info,
            selection,
            advanced,
        } => (Some(info), Some(selection), Some(advanced), false),
        ItemSpec::Direct => (None, None, None, true),
    };
    let item = NewQueueItem {
        url: spec.url,
        dest_dir: Some(spec.dest_dir),
        manual_filename: spec.manual_filename,
        info,
        selection,
        advanced,
        force_direct,
    };
    core.queue
        .add(vec![item])
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| AppError::internal("The download could not be queued."))
}

// ---- destinations and files ----------------------------------------------------------

#[derive(Serialize)]
pub struct DestinationDefaults {
    default_dir: String,
    suggested_dir: String,
    last_used_dir: Option<String>,
    effective_dir: String,
    ask_each_time: bool,
    effective: DestinationInfo,
}

#[tauri::command]
pub fn destination_defaults(state: State<'_, AppState>) -> DestinationDefaults {
    let destinations = &state.core.destinations;
    let effective_dir = destinations.effective_dir();
    DestinationDefaults {
        default_dir: destinations.default_dir().display().to_string(),
        suggested_dir: DestinationManager::suggested_dir().display().to_string(),
        last_used_dir: destinations.last_used_dir().map(|dir| dir.display().to_string()),
        effective_dir: effective_dir.display().to_string(),
        ask_each_time: state.core.settings.get().downloads.ask_each_time,
        effective: destinations.describe(&effective_dir),
    }
}

#[tauri::command]
pub fn destination_describe(state: State<'_, AppState>, path: String) -> DestinationInfo {
    state.core.destinations.describe(Path::new(&path))
}

#[tauri::command]
pub fn destination_ensure(state: State<'_, AppState>, path: String, create: bool) -> Result<DestinationInfo, AppError> {
    let dir = PathBuf::from(&path);
    state.core.destinations.ensure_dir(&dir, create)?;
    state.core.destinations.approve(&dir);
    Ok(state.core.destinations.describe(&dir))
}

#[tauri::command]
pub fn destination_set_default(state: State<'_, AppState>, path: String, create: bool) -> Result<DestinationInfo, AppError> {
    let dir = PathBuf::from(&path);
    state.core.destinations.set_default(&dir, create)?;
    state.core.destinations.approve(&dir);
    Ok(state.core.destinations.describe(&dir))
}

#[tauri::command]
pub async fn pick_folder(state: State<'_, AppState>, title: Option<String>, start: Option<String>) -> Result<Option<DestinationInfo>, AppError> {
    let core = state.core.clone();
    let start_dir = start.map(PathBuf::from).unwrap_or_else(|| core.destinations.effective_dir());
    let title = title.unwrap_or_else(|| "Choose a folder".into());
    let picked = tokio::task::spawn_blocking(move || core.platform.pick_folder(&title, Some(&start_dir)))
        .await
        .map_err(|err| internal("The folder picker could not be opened.", err))??;
    let Some(dir) = picked else { return Ok(None) };
    // Choosing a folder in a native dialog is an explicit approval of that folder.
    state.core.destinations.approve(&dir);
    Ok(Some(state.core.destinations.describe(&dir)))
}

#[tauri::command]
pub async fn pick_files(state: State<'_, AppState>, title: Option<String>, extensions: Vec<String>) -> Result<Vec<String>, AppError> {
    let core = state.core.clone();
    let extensions: Vec<String> = extensions
        .into_iter()
        .filter(|ext| !ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric()))
        .take(40)
        .collect();
    let title = title.unwrap_or_else(|| "Select files".into());
    let files = tokio::task::spawn_blocking(move || {
        let refs: Vec<&str> = extensions.iter().map(String::as_str).collect();
        core.platform.pick_files(&title, &refs)
    })
    .await
    .map_err(|err| internal("The file picker could not be opened.", err))??;
    for file in &files {
        if let Some(parent) = file.parent() {
            state.core.destinations.approve(parent);
        }
    }
    Ok(files.iter().map(|path| path.display().to_string()).collect())
}

/// Allows a path only inside approved folders or when the history records it.
fn authorize_path(core: &AppCore, path: &str) -> Result<PathBuf, AppError> {
    let path = PathBuf::from(path);
    if !path.is_absolute() {
        return Err(AppError::new(ErrorCode::AccessDenied, "Only absolute paths can be opened."));
    }
    if core.destinations.is_approved(&path) || core.history.has_path(&path.to_string_lossy())? {
        Ok(path)
    } else {
        Err(AppError::new(
            ErrorCode::AccessDenied,
            "This item is outside the folders GS Downloader is allowed to access.",
        )
        .with_suggestion("Open it from the application that created it."))
    }
}

#[tauri::command]
pub fn open_path(state: State<'_, AppState>, path: String) -> Result<(), AppError> {
    let path = authorize_path(&state.core, &path)?;
    if !path.is_file() {
        return Err(AppError::new(ErrorCode::FileNotFound, "The file no longer exists."));
    }
    state.core.platform.open_file(&path)
}

#[tauri::command]
pub fn reveal_path(state: State<'_, AppState>, path: String) -> Result<(), AppError> {
    let path = authorize_path(&state.core, &path)?;
    if path.is_file() {
        state.core.platform.reveal_in_folder(&path)
    } else if path.is_dir() {
        state.core.platform.open_folder(&path)
    } else {
        Err(AppError::new(ErrorCode::FileNotFound, "The item no longer exists."))
    }
}

#[tauri::command]
pub async fn read_clipboard_text(state: State<'_, AppState>) -> Result<Option<String>, AppError> {
    let core = state.core.clone();
    tokio::task::spawn_blocking(move || core.platform.read_clipboard_text())
        .await
        .map_err(|err| internal("The clipboard could not be read.", err))
}

// ---- converter ----------------------------------------------------------------------

#[tauri::command]
pub async fn converter_probe(state: State<'_, AppState>, path: String) -> Result<MediaProbe, AppError> {
    let path = authorize_path(&state.core, &path)?;
    converter::probe(&state.core.tools, &path).await
}

#[tauri::command]
pub async fn converter_plan(state: State<'_, AppState>, path: String, options: ConversionOptions) -> Result<ConversionPlan, AppError> {
    let path = authorize_path(&state.core, &path)?;
    let probe = converter::probe(&state.core.tools, &path).await?;
    converter::plan(&probe, &options)
}

#[tauri::command]
pub fn converter_submit(state: State<'_, AppState>, items: Vec<ConversionRequest>) -> Result<Vec<ConversionJob>, AppError> {
    for item in &items {
        authorize_path(&state.core, &item.input.to_string_lossy())?;
        if let Some(dir) = &item.output_dir {
            authorize_path(&state.core, &dir.to_string_lossy())?;
        }
    }
    state.core.converter.submit(items)
}

#[tauri::command]
pub fn converter_list(state: State<'_, AppState>) -> Vec<ConversionJob> {
    state.core.converter.list()
}

#[tauri::command]
pub fn converter_cancel(state: State<'_, AppState>, id: String) -> Result<(), AppError> {
    state.core.converter.cancel(&id)
}

#[tauri::command]
pub fn converter_clear(state: State<'_, AppState>) -> usize {
    state.core.converter.clear_finished()
}

/// Registers folders the user dropped onto the window (an explicit approval).
#[tauri::command]
pub fn approve_dropped(state: State<'_, AppState>, paths: Vec<String>) -> Result<usize, AppError> {
    let mut approved = 0;
    for path in paths.iter().take(500) {
        let path = PathBuf::from(path);
        if !path.is_absolute() {
            continue;
        }
        if path.is_dir() {
            state.core.destinations.approve(&path);
            approved += 1;
        } else if let Some(parent) = path.parent().filter(|parent| parent.is_dir()) {
            state.core.destinations.approve(parent);
            approved += 1;
        }
    }
    Ok(approved)
}

// ---- subtitles ----------------------------------------------------------------------

#[tauri::command]
pub async fn subtitles_detect(state: State<'_, AppState>, url: String) -> Result<SubtitleAvailability, AppError> {
    state.core.subtitles.detect(&url).await
}

#[tauri::command]
pub async fn subtitles_download(
    state: State<'_, AppState>,
    url: String,
    dest_dir: String,
    filename_base: String,
    languages: Vec<String>,
    format: Option<String>,
    automatic: bool,
) -> Result<Vec<String>, AppError> {
    let dir = authorize_path(&state.core, &dest_dir)?;
    if languages.len() > 50 {
        return Err(AppError::new(ErrorCode::InvalidSetting, "Select at most 50 subtitle languages."));
    }
    let result = state
        .core
        .subtitles
        .download(&url, &dir, &filename_base, languages, format, automatic)
        .await?;
    Ok(result.files.iter().map(|path| path.display().to_string()).collect())
}

#[tauri::command]
pub fn subtitles_inspect(state: State<'_, AppState>, path: String) -> Result<SubtitleInfo, AppError> {
    subtitles::inspect(&authorize_path(&state.core, &path)?)
}

#[tauri::command]
pub fn subtitles_convert(
    state: State<'_, AppState>,
    paths: Vec<String>,
    target: String,
    output_dir: Option<String>,
) -> Result<Vec<String>, AppError> {
    if paths.is_empty() || paths.len() > 200 {
        return Err(AppError::new(ErrorCode::InvalidSetting, "Select between 1 and 200 subtitle files."));
    }
    let format = gs_core::subtitle_formats::SubtitleFormat::from_extension(&target).ok_or_else(|| {
        AppError::new(ErrorCode::InvalidSetting, "That is not a supported subtitle format.")
            .with_suggestion("Choose SRT, VTT, ASS or SSA.")
    })?;
    let dir = match &output_dir {
        Some(dir) => Some(authorize_path(&state.core, dir)?),
        None => None,
    };
    let mut converted = Vec::new();
    for path in &paths {
        let input = authorize_path(&state.core, path)?;
        converted.push(subtitles::convert_file(&input, format, dir.as_deref())?.display().to_string());
    }
    Ok(converted)
}

#[tauri::command]
pub fn subtitles_rename(state: State<'_, AppState>, path: String, new_name: String) -> Result<String, AppError> {
    let path = authorize_path(&state.core, &path)?;
    Ok(subtitles::rename_file(&path, &new_name)?.display().to_string())
}

#[tauri::command]
pub fn subtitles_attach(
    state: State<'_, AppState>,
    subtitle: String,
    video: String,
    language: Option<String>,
) -> Result<String, AppError> {
    let subtitle = authorize_path(&state.core, &subtitle)?;
    let video = authorize_path(&state.core, &video)?;
    Ok(subtitles::attach_to_video(&subtitle, &video, language.as_deref())?.display().to_string())
}

#[tauri::command]
pub fn subtitles_find_video(state: State<'_, AppState>, subtitle: String, dir: String) -> Result<Option<String>, AppError> {
    let subtitle = authorize_path(&state.core, &subtitle)?;
    let dir = authorize_path(&state.core, &dir)?;
    Ok(subtitles::find_video_for(&subtitle, &dir).map(|path| path.display().to_string()))
}

// ---- yt-dlp updates -----------------------------------------------------------------

#[tauri::command]
pub async fn check_ytdlp_update(state: State<'_, AppState>) -> Result<ToolUpdateInfo, AppError> {
    state.core.tool_updater.check().await
}

/// Downloads, verifies and installs the latest yt-dlp into the user's tools folder.
#[tauri::command]
pub async fn update_ytdlp(app: AppHandle, state: State<'_, AppState>) -> Result<String, AppError> {
    use tauri::Emitter;
    let updater = state.core.tool_updater.clone();
    updater
        .update(move |downloaded, total| {
            let _ = app.emit("tools:update-progress", serde_json::json!({ "downloaded": downloaded, "total": total }));
        })
        .await
}

// ---- system, diagnostics, updates ----------------------------------------------------

#[tauri::command]
pub async fn check_dependencies(state: State<'_, AppState>) -> Result<DependencyReport, AppError> {
    Ok(state.core.tools.check_all().await)
}

#[tauri::command]
pub fn get_logs(state: State<'_, AppState>, limit: Option<usize>) -> Vec<LogEntry> {
    state.core.logs.recent(limit.unwrap_or(500).clamp(1, 2000))
}

#[tauri::command]
pub fn clear_logs(state: State<'_, AppState>) {
    state.core.logs.clear_buffer();
}

#[tauri::command]
pub fn open_log_folder(state: State<'_, AppState>) -> Result<(), AppError> {
    state.core.platform.open_folder(state.core.logs.log_dir())
}

#[tauri::command]
pub fn clear_temp_files(state: State<'_, AppState>) -> Result<u64, AppError> {
    state.core.thumbnails.clear()
}

#[derive(Serialize)]
struct Diagnostics {
    generated_at: String,
    app: AppInfo,
    settings: AppSettings,
    dependencies: DependencyReport,
    queue: QueueStats,
    history: HistoryStats,
    database_ok: bool,
    recent_logs: Vec<LogEntry>,
}

#[tauri::command]
pub async fn export_diagnostics(app: AppHandle, state: State<'_, AppState>) -> Result<String, AppError> {
    let core = state.core.clone();
    let dependencies = core.tools.check_all().await;
    let report = Diagnostics {
        generated_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        app: app_info(app, state.clone()),
        settings: core.settings.get(),
        dependencies,
        queue: core.queue.stats(),
        history: core.history.stats()?,
        database_ok: core.db.integrity_ok()?,
        recent_logs: core.logs.recent(500),
    };
    let json = serde_json::to_vec_pretty(&report)?;
    let folder = core.destinations.effective_dir();
    let folder = if folder.is_dir() { folder } else { core.config.data_dir.clone() };
    let name = format!(
        "gs-downloader-diagnostics-{}.json",
        chrono::Utc::now().format("%Y%m%d-%H%M%S")
    );
    let path = folder.join(name);
    std::fs::write(&path, json).map_err(|err| AppError::from_io(&err, "The diagnostics file could not be written"))?;
    core.logs.info("diagnostics", format!("exported to {}", path.display()));
    Ok(path.display().to_string())
}

#[derive(Serialize)]
pub struct UpdateInfo {
    available: bool,
    current_version: String,
    version: Option<String>,
    notes: Option<String>,
    date: Option<String>,
}

fn update_error(err: impl std::fmt::Display) -> AppError {
    let details = err.to_string();
    if details.contains("endpoints") || details.contains("pubkey") || details.contains("not configured") {
        return AppError::new(ErrorCode::UpdateFailed, "Automatic updates are not configured for this build.")
            .with_suggestion("The publisher must provide an update server and a signing key.")
            .with_details(details);
    }
    AppError::new(ErrorCode::UpdateFailed, "The update check failed.")
        .with_suggestion("Check your internet connection and try again later.")
        .with_details(details)
}

#[tauri::command]
pub async fn check_app_update(app: AppHandle) -> Result<UpdateInfo, AppError> {
    use tauri_plugin_updater::UpdaterExt;
    let current_version = app.package_info().version.to_string();
    let updater = app.updater().map_err(update_error)?;
    match updater.check().await.map_err(update_error)? {
        Some(update) => Ok(UpdateInfo {
            available: true,
            current_version,
            version: Some(update.version.clone()),
            notes: update.body.clone(),
            date: update.date.map(|date| date.to_string()),
        }),
        None => Ok(UpdateInfo {
            available: false,
            current_version,
            version: None,
            notes: None,
            date: None,
        }),
    }
}

/// Downloads, verifies (signature) and installs an update, then restarts the app.
#[tauri::command]
pub async fn install_app_update(app: AppHandle) -> Result<(), AppError> {
    use tauri::Emitter;
    use tauri_plugin_updater::UpdaterExt;
    let updater = app.updater().map_err(update_error)?;
    let Some(update) = updater.check().await.map_err(update_error)? else {
        return Err(AppError::new(ErrorCode::UpdateFailed, "There is no update to install."));
    };
    let progress_app = app.clone();
    let done_app = app.clone();
    let mut downloaded = 0u64;
    update
        .download_and_install(
            move |chunk, total| {
                downloaded += chunk as u64;
                let _ = progress_app.emit(
                    "update:progress",
                    serde_json::json!({ "downloaded": downloaded, "total": total, "done": false }),
                );
            },
            move || {
                let _ = done_app.emit("update:progress", serde_json::json!({ "downloaded": 0, "total": null, "done": true }));
            },
        )
        .await
        .map_err(|err| {
            AppError::new(ErrorCode::UpdateFailed, "The update could not be installed.")
                .with_suggestion("The downloaded update was not applied. Try again, or download the installer manually.")
                .with_details(err.to_string())
        })?;
    app.restart();
}
