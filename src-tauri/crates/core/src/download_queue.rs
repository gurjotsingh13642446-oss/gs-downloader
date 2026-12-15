//! Download queue: persistence, scheduling and control.
//!
//! The queue owns every transfer. Items are stored in SQLite so they survive restarts,
//! a single scheduler starts at most `max_simultaneous` of them, and each running item
//! can be paused, resumed or cancelled independently. The queue never invents
//! progress: it reports what the engines measured.

use crate::destination_manager::DestinationManager;
use crate::download::{CompletedDownload, Control, DownloadContext, DownloadOutcome, MediaDownloadRequest};
use crate::download_history::{HistoryService, NewHistoryEntry};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::events::{emit, names, EventSink};
use crate::format_selector::{resolve_selection, selection_from_defaults, AdvancedOptions, FormatSelection, SelectionMode};
use crate::logging_service::LoggingService;
use crate::media_metadata::{duration_for_filename, MediaInfo, MediaKind};
use crate::notification_service::NotificationService;
use crate::progress::ProgressReporter;
use crate::security::filename::sanitize_filename;
use crate::security::url::validate_url;
use crate::settings_manager::{render_filename_template, FilenameVars, SettingsManager};
use crate::source_adapters::{AdapterContext, AdapterRegistry};
use crate::speed_limiter::SpeedLimiter;
use crate::storage::Database;
use crate::thumbnail_cache::ThumbnailCache;
use crate::tools::ToolResolver;
use crate::types::TransferProgress;
use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Row};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemStatus {
    Queued,
    Active,
    Paused,
    Completed,
    Failed,
    Cancelled,
}

impl ItemStatus {
    fn as_str(self) -> &'static str {
        match self {
            ItemStatus::Queued => "queued",
            ItemStatus::Active => "active",
            ItemStatus::Paused => "paused",
            ItemStatus::Completed => "completed",
            ItemStatus::Failed => "failed",
            ItemStatus::Cancelled => "cancelled",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "active" => ItemStatus::Active,
            "paused" => ItemStatus::Paused,
            "completed" => ItemStatus::Completed,
            "failed" => ItemStatus::Failed,
            "cancelled" => ItemStatus::Cancelled,
            _ => ItemStatus::Queued,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, ItemStatus::Completed | ItemStatus::Failed | ItemStatus::Cancelled)
    }
}

/// Everything needed to run a queue item again ("Download again").
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ItemSpec {
    Media {
        info: MediaInfo,
        selection: FormatSelection,
        advanced: AdvancedOptions,
    },
    Direct,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistorySpec {
    pub url: String,
    pub dest_dir: String,
    pub manual_filename: Option<String>,
    pub spec: ItemSpec,
}

#[derive(Debug, Clone, Serialize)]
pub struct QueueItem {
    pub id: String,
    /// `media` or `direct`.
    pub kind: String,
    pub url: String,
    pub title: String,
    pub thumbnail: Option<String>,
    pub platform: String,
    /// What will be downloaded, e.g. "1080p · MP4 · H.264".
    pub label: String,
    pub dest_dir: String,
    /// File name reserved by the engine (full name for files, base name for media).
    pub filename: Option<String>,
    pub manual_filename: Option<String>,
    pub status: ItemStatus,
    pub error: Option<AppError>,
    /// Set when the file was downloaded but a later step could not be completed.
    pub warning: Option<String>,
    pub position: i64,
    pub file_path: Option<String>,
    pub file_size: Option<u64>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<TransferProgress>,
    #[serde(skip)]
    pub spec: ItemSpec,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewQueueItem {
    pub url: String,
    pub dest_dir: Option<String>,
    pub manual_filename: Option<String>,
    /// Metadata already fetched by the interface; fetched again when absent.
    pub info: Option<MediaInfo>,
    pub selection: Option<FormatSelection>,
    pub advanced: Option<AdvancedOptions>,
    /// Treat the link as a plain file even if it looks like media.
    #[serde(default)]
    pub force_direct: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct QueueStats {
    pub active: usize,
    pub queued: usize,
    pub paused: usize,
    pub completed: usize,
    pub failed: usize,
    pub total: usize,
}

struct ActiveHandle {
    cancel: CancellationToken,
    pause_requested: Arc<AtomicBool>,
    reporter: Arc<ProgressReporter>,
}

struct QueueState {
    items: Vec<QueueItem>,
    active: HashMap<String, ActiveHandle>,
}

pub struct DownloadQueue {
    db: Arc<Database>,
    settings: Arc<SettingsManager>,
    tools: Arc<ToolResolver>,
    events: Arc<dyn EventSink>,
    logs: Arc<LoggingService>,
    notifications: Arc<NotificationService>,
    history: Arc<HistoryService>,
    destinations: Arc<DestinationManager>,
    adapters: Arc<AdapterRegistry>,
    thumbnails: Arc<ThumbnailCache>,
    http: reqwest::Client,
    limiter: Arc<SpeedLimiter>,
    state: Mutex<QueueState>,
    wake: Notify,
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Renders the file name template for a media download (without extension).
pub fn media_filename_base(template: &str, info: &MediaInfo, resolved: &crate::format_selector::ResolvedFormat, selection: &FormatSelection) -> String {
    let quality = match resolved.resolution {
        Some(height) => format!("{height}p"),
        None if selection.mode == SelectionMode::AudioOnly => "audio".to_string(),
        None => "best".to_string(),
    };
    let resolution = info
        .formats
        .iter()
        .find(|format| Some(format.format_id.as_str()) == resolved.video_format_id.as_deref())
        .and_then(|format| Some((format.width?, format.height?)))
        .map(|(width, height)| format!("{width}x{height}"))
        .unwrap_or_else(|| quality.clone());
    let date = info.upload_date.clone().unwrap_or_default();
    let year = date.get(0..4).unwrap_or("").to_string();
    let duration = duration_for_filename(info.duration_seconds);
    let vars = FilenameVars {
        title: &info.title,
        uploader: info.uploader.as_deref().unwrap_or(""),
        date: &date,
        year: &year,
        quality: &quality,
        resolution: &resolution,
        ext: &resolved.extension,
        id: &info.id,
        platform: &info.platform,
        duration: &duration,
    };
    sanitize_filename(&render_filename_template(template, &vars), "download")
}

fn not_found() -> AppError {
    AppError::new(ErrorCode::FileNotFound, "This download is no longer in the queue.")
}

const COLUMNS: &str = "id, kind, url, title, thumbnail, platform, label, dest_dir, filename, manual_filename, spec, status, error_code, error_message, warning, position, file_path, file_size, created_at, updated_at";

impl DownloadQueue {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        db: Arc<Database>,
        settings: Arc<SettingsManager>,
        tools: Arc<ToolResolver>,
        events: Arc<dyn EventSink>,
        logs: Arc<LoggingService>,
        notifications: Arc<NotificationService>,
        history: Arc<HistoryService>,
        destinations: Arc<DestinationManager>,
        adapters: Arc<AdapterRegistry>,
        thumbnails: Arc<ThumbnailCache>,
        http: reqwest::Client,
        limiter: Arc<SpeedLimiter>,
    ) -> Arc<Self> {
        Arc::new(Self {
            db,
            settings,
            tools,
            events,
            logs,
            notifications,
            history,
            destinations,
            adapters,
            thumbnails,
            http,
            limiter,
            state: Mutex::new(QueueState {
                items: Vec::new(),
                active: HashMap::new(),
            }),
            wake: Notify::new(),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, QueueState> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn adapter_context(&self) -> AdapterContext {
        AdapterContext {
            tools: self.tools.clone(),
            http: self.http.clone(),
            logs: self.logs.clone(),
            cache_dir: self.thumbnails.dir().parent().map(PathBuf::from).unwrap_or_default(),
        }
    }

    fn apply_speed_limit(&self) {
        let kbps = self.settings.get().downloads.speed_limit_kbps;
        self.limiter.set_rate((kbps > 0).then_some(kbps * 1024));
    }

    /// Loads persisted items and starts the scheduler.
    pub fn start(self: &Arc<Self>) -> AppResult<usize> {
        self.apply_speed_limit();
        let limiter = self.limiter.clone();
        self.settings.on_change(move |settings| {
            let kbps = settings.downloads.speed_limit_kbps;
            limiter.set_rate((kbps > 0).then_some(kbps * 1024));
        });

        let mut items = self.load_items()?;
        let resume = self.settings.get().general.resume_downloads_on_startup;
        for item in &mut items {
            if matches!(item.status, ItemStatus::Active | ItemStatus::Queued) {
                item.status = if resume { ItemStatus::Queued } else { ItemStatus::Paused };
                self.persist_item(item)?;
            }
        }
        let count = items.len();
        self.lock().items = items;
        self.logs.info("queue", format!("restored {count} queue items"));

        let queue = self.clone();
        tokio::spawn(async move {
            loop {
                let notified = queue.wake.notified();
                queue.schedule_pass();
                notified.await;
            }
        });
        Ok(count)
    }

    // ---- persistence ---------------------------------------------------------------

    fn persist_item(&self, item: &QueueItem) -> AppResult<()> {
        let spec = serde_json::to_string(&item.spec)?;
        let error_code = item
            .error
            .as_ref()
            .and_then(|err| serde_json::to_value(err.code).ok())
            .and_then(|value| value.as_str().map(str::to_string));
        self.db.with(|conn| {
            conn.execute(
                "INSERT INTO queue_items (id, kind, url, title, thumbnail, platform, label, dest_dir, filename, manual_filename, spec, status, error_code, error_message, warning, position, file_path, file_size, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)
                 ON CONFLICT(id) DO UPDATE SET
                    title = excluded.title, thumbnail = excluded.thumbnail, platform = excluded.platform, label = excluded.label,
                    dest_dir = excluded.dest_dir, filename = excluded.filename, manual_filename = excluded.manual_filename,
                    spec = excluded.spec, status = excluded.status, error_code = excluded.error_code, error_message = excluded.error_message, warning = excluded.warning,
                    position = excluded.position, file_path = excluded.file_path, file_size = excluded.file_size, updated_at = excluded.updated_at",
                params![
                    item.id,
                    item.kind,
                    item.url,
                    item.title,
                    item.thumbnail,
                    item.platform,
                    item.label,
                    item.dest_dir,
                    item.filename,
                    item.manual_filename,
                    spec,
                    item.status.as_str(),
                    error_code,
                    item.error.as_ref().map(|err| err.message.clone()),
                    item.warning,
                    item.position,
                    item.file_path,
                    item.file_size.map(|size| size as i64),
                    item.created_at,
                    item.updated_at,
                ],
            )?;
            Ok(())
        })
    }

    fn delete_persisted(&self, id: &str) -> AppResult<()> {
        self.db.with(|conn| {
            conn.execute("DELETE FROM queue_items WHERE id = ?1", [id])?;
            Ok(())
        })
    }

    fn load_items(&self) -> AppResult<Vec<QueueItem>> {
        self.db.with(|conn| {
            let sql = format!("SELECT {COLUMNS} FROM queue_items ORDER BY position ASC, created_at ASC");
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([], |row: &Row<'_>| {
                let spec: String = row.get("spec")?;
                let file_size: Option<i64> = row.get("file_size")?;
                Ok(QueueItem {
                    id: row.get("id")?,
                    kind: row.get("kind")?,
                    url: row.get("url")?,
                    title: row.get("title")?,
                    thumbnail: row.get("thumbnail")?,
                    platform: row.get("platform")?,
                    label: row.get("label")?,
                    dest_dir: row.get("dest_dir")?,
                    filename: row.get("filename")?,
                    manual_filename: row.get("manual_filename")?,
                    status: ItemStatus::parse(&row.get::<_, String>("status")?),
                    error: None,
                    warning: row.get("warning")?,
                    position: row.get("position")?,
                    file_path: row.get("file_path")?,
                    file_size: file_size.map(|size| size.max(0) as u64),
                    created_at: row.get("created_at")?,
                    updated_at: row.get("updated_at")?,
                    progress: None,
                    spec: serde_json::from_str(&spec).unwrap_or(ItemSpec::Direct),
                })
            })?;
            let mut items = Vec::new();
            for row in rows {
                items.push(row?);
            }
            Ok(items)
        })
    }

    // ---- reading -------------------------------------------------------------------

    pub fn list(&self) -> Vec<QueueItem> {
        let state = self.lock();
        state
            .items
            .iter()
            .map(|item| {
                let mut item = item.clone();
                if item.status == ItemStatus::Active {
                    item.progress = state.active.get(&item.id).map(|handle| handle.reporter.snapshot());
                }
                item
            })
            .collect()
    }

    pub fn get(&self, id: &str) -> Option<QueueItem> {
        self.list().into_iter().find(|item| item.id == id)
    }

    pub fn stats(&self) -> QueueStats {
        let state = self.lock();
        let count = |status: ItemStatus| state.items.iter().filter(|item| item.status == status).count();
        QueueStats {
            active: count(ItemStatus::Active),
            queued: count(ItemStatus::Queued),
            paused: count(ItemStatus::Paused),
            completed: count(ItemStatus::Completed),
            failed: count(ItemStatus::Failed),
            total: state.items.len(),
        }
    }

    pub fn active_count(&self) -> usize {
        self.lock().active.len()
    }

    fn emit_item(&self, action: &str, item: Option<&QueueItem>) {
        emit(
            self.events.as_ref(),
            names::QUEUE_ITEM,
            &serde_json::json!({ "action": action, "item": item }),
        );
    }

    // ---- adding --------------------------------------------------------------------

    /// Validates and prepares items (fetching metadata when needed), then queues them.
    pub async fn add(self: &Arc<Self>, new_items: Vec<NewQueueItem>) -> AppResult<Vec<QueueItem>> {
        let mut prepared = Vec::with_capacity(new_items.len());
        for new_item in new_items {
            prepared.push(self.prepare_item(new_item).await?);
        }
        let mut added = Vec::with_capacity(prepared.len());
        {
            let mut state = self.lock();
            let mut position = state.items.iter().map(|item| item.position).max().unwrap_or(-1) + 1;
            for mut item in prepared {
                item.position = position;
                position += 1;
                self.persist_item(&item)?;
                state.items.push(item.clone());
                added.push(item);
            }
        }
        for item in &added {
            self.emit_item("added", Some(item));
        }
        self.wake.notify_one();
        Ok(added)
    }

    async fn prepare_item(&self, new_item: NewQueueItem) -> AppResult<QueueItem> {
        let url = validate_url(&new_item.url)?;
        let adapter = self.adapters.for_url(&url, new_item.force_direct.then_some("direct"));
        let is_direct = adapter.id() == "direct";
        let ctx = self.adapter_context();
        let mut info = match new_item.info {
            Some(info) => info,
            None => adapter.fetch_metadata(&url, &ctx).await?,
        };
        if is_direct && info.kind != MediaKind::File {
            // The user forced "direct file" on a link that looked like media: ask the server.
            if let Some(direct) = self.adapters.by_id("direct") {
                info = direct.fetch_metadata(&url, &ctx).await?;
            }
        }

        let settings = self.settings.get();
        let selection = new_item.selection.unwrap_or_else(|| {
            if is_direct {
                FormatSelection {
                    mode: SelectionMode::OriginalFile,
                    ..Default::default()
                }
            } else {
                selection_from_defaults(
                    &settings.downloads.default_quality,
                    &settings.downloads.default_video_format,
                    &settings.downloads.default_audio_format,
                    &settings.media.preferred_video_codec,
                )
            }
        });
        let resolved = if is_direct {
            resolve_selection(
                &MediaInfo {
                    kind: MediaKind::File,
                    ..Default::default()
                },
                &FormatSelection {
                    mode: SelectionMode::OriginalFile,
                    ..Default::default()
                },
            )?
        } else {
            resolve_selection(&info, &selection)?
        };

        if info.thumbnail_path.is_none() {
            if let Some(thumbnail_url) = info.thumbnail_url.clone() {
                match self.thumbnails.fetch(&thumbnail_url).await {
                    Ok(path) => info.thumbnail_path = Some(path.display().to_string()),
                    Err(err) => self.logs.debug("queue", format!("thumbnail not cached: {err}")),
                }
            }
        }

        let dest_dir = new_item
            .dest_dir
            .map(PathBuf::from)
            .unwrap_or_else(|| self.destinations.effective_dir());
        let timestamp = now();
        let spec = if is_direct {
            ItemSpec::Direct
        } else {
            ItemSpec::Media {
                info: info.clone(),
                selection,
                advanced: new_item.advanced.unwrap_or_default(),
            }
        };
        Ok(QueueItem {
            id: uuid::Uuid::new_v4().to_string(),
            kind: if is_direct { "direct".into() } else { "media".into() },
            url: url.to_string(),
            title: info.title.clone(),
            thumbnail: info.thumbnail_path.clone(),
            platform: info.platform.clone(),
            label: resolved.label,
            dest_dir: dest_dir.display().to_string(),
            filename: None,
            manual_filename: new_item.manual_filename.filter(|name| !name.trim().is_empty()),
            status: ItemStatus::Queued,
            error: None,
            warning: None,
            position: 0,
            file_path: None,
            file_size: info.file_size,
            created_at: timestamp.clone(),
            updated_at: timestamp,
            progress: None,
            spec,
        })
    }

    // ---- control -------------------------------------------------------------------

    /// Pauses an active or queued download. Active downloads stop at the next safe point.
    pub fn pause(&self, id: &str) -> AppResult<()> {
        let mut item = {
            let mut state = self.lock();
            let Some(index) = state.items.iter().position(|item| item.id == id) else {
                return Err(not_found());
            };
            match state.items[index].status {
                ItemStatus::Active => {
                    if let Some(handle) = state.active.get(id) {
                        handle.pause_requested.store(true, Ordering::SeqCst);
                        handle.cancel.cancel();
                    }
                    return Ok(()); // the running task performs the transition
                }
                ItemStatus::Queued => {
                    state.items[index].status = ItemStatus::Paused;
                    state.items[index].updated_at = now();
                    state.items[index].clone()
                }
                _ => return Ok(()),
            }
        };
        item.progress = None;
        self.persist_item(&item)?;
        self.emit_item("updated", Some(&item));
        Ok(())
    }

    /// Resumes a paused download, or re-queues a finished one (`retry`).
    pub fn resume(&self, id: &str) -> AppResult<()> {
        let mut item = {
            let mut state = self.lock();
            let Some(index) = state.items.iter().position(|item| item.id == id) else {
                return Err(not_found());
            };
            if state.items[index].status != ItemStatus::Paused {
                return Ok(());
            }
            state.items[index].status = ItemStatus::Queued;
            state.items[index].error = None;
            state.items[index].updated_at = now();
            state.items[index].clone()
        };
        item.progress = None;
        self.persist_item(&item)?;
        self.emit_item("updated", Some(&item));
        self.wake.notify_one();
        Ok(())
    }

    /// Cancels an active, queued or paused download.
    pub fn cancel(&self, id: &str) -> AppResult<()> {
        let mut item = {
            let mut state = self.lock();
            let Some(index) = state.items.iter().position(|item| item.id == id) else {
                return Err(not_found());
            };
            match state.items[index].status {
                ItemStatus::Active => {
                    if let Some(handle) = state.active.get(id) {
                        handle.pause_requested.store(false, Ordering::SeqCst);
                        handle.cancel.cancel();
                    }
                    return Ok(());
                }
                ItemStatus::Queued | ItemStatus::Paused => {
                    state.items[index].status = ItemStatus::Cancelled;
                    state.items[index].updated_at = now();
                    state.items[index].clone()
                }
                _ => return Ok(()),
            }
        };
        item.progress = None;
        self.persist_item(&item)?;
        self.emit_item("updated", Some(&item));
        Ok(())
    }

    /// Puts a failed, cancelled or paused download back in the queue.
    pub fn retry(&self, id: &str) -> AppResult<()> {
        let mut item = {
            let mut state = self.lock();
            let Some(index) = state.items.iter().position(|item| item.id == id) else {
                return Err(not_found());
            };
            if state.items[index].status == ItemStatus::Active || state.items[index].status == ItemStatus::Queued {
                return Ok(());
            }
            state.items[index].status = ItemStatus::Queued;
            state.items[index].error = None;
            state.items[index].updated_at = now();
            state.items[index].clone()
        };
        item.progress = None;
        self.persist_item(&item)?;
        self.emit_item("updated", Some(&item));
        self.wake.notify_one();
        Ok(())
    }

    /// Removes an item from the queue. Downloaded files are not touched.
    pub fn remove(&self, id: &str) -> AppResult<()> {
        let removed = {
            let mut state = self.lock();
            let Some(index) = state.items.iter().position(|item| item.id == id) else {
                return Err(not_found());
            };
            if state.items[index].status == ItemStatus::Active {
                return Err(AppError::new(ErrorCode::Busy, "This download is still running.")
                    .with_suggestion("Cancel it first, then remove it."));
            }
            state.items.remove(index)
        };
        self.delete_persisted(id)?;
        self.emit_item("removed", Some(&removed));
        Ok(())
    }

    /// Removes every item that is not currently running. Returns how many were removed.
    pub fn clear(&self) -> AppResult<u64> {
        let removed: Vec<String> = {
            let mut state = self.lock();
            let (keep, remove): (Vec<QueueItem>, Vec<QueueItem>) = state
                .items
                .drain(..)
                .partition(|item| item.status == ItemStatus::Active);
            state.items = keep;
            remove.into_iter().map(|item| item.id).collect()
        };
        for id in &removed {
            self.delete_persisted(id)?;
        }
        self.emit_item("cleared", None);
        Ok(removed.len() as u64)
    }

    pub fn pause_all(&self) {
        let ids: Vec<String> = self.lock().items.iter().map(|item| item.id.clone()).collect();
        for id in ids {
            let _ = self.pause(&id);
        }
    }

    pub fn resume_all(&self) {
        let ids: Vec<String> = self.lock().items.iter().map(|item| item.id.clone()).collect();
        for id in ids {
            let _ = self.resume(&id);
        }
    }

    pub fn cancel_all(&self) {
        let ids: Vec<String> = self.lock().items.iter().map(|item| item.id.clone()).collect();
        for id in ids {
            let _ = self.cancel(&id);
        }
    }

    /// Moves an item among the waiting items. `direction` is `up`, `down`, `top` or `bottom`.
    pub fn move_item(&self, id: &str, direction: &str) -> AppResult<()> {
        let changed: Vec<QueueItem> = {
            let mut state = self.lock();
            let movable: Vec<usize> = state
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| item.status != ItemStatus::Active)
                .map(|(index, _)| index)
                .collect();
            let Some(position) = movable.iter().position(|index| state.items[*index].id == id) else {
                return Err(AppError::new(ErrorCode::Busy, "This download cannot be reordered while it is running."));
            };
            let target = match direction {
                "up" => position.saturating_sub(1),
                "down" => (position + 1).min(movable.len() - 1),
                "top" => 0,
                "bottom" => movable.len() - 1,
                _ => return Err(AppError::new(ErrorCode::InvalidSetting, "Unknown move direction.")),
            };
            if target == position {
                return Ok(());
            }
            // Removing and re-inserting keeps the order of the other items (moving to
            // the top does not push the previous top item to the bottom).
            let from = movable[position];
            let to = movable[target];
            let moved = state.items.remove(from);
            state.items.insert(to, moved);
            for (index, item) in state.items.iter_mut().enumerate() {
                item.position = index as i64;
            }
            state.items.clone()
        };
        self.db.with_tx(|tx| {
            for item in &changed {
                tx.execute("UPDATE queue_items SET position = ?1 WHERE id = ?2", params![item.position, item.id])?;
            }
            Ok(())
        })?;
        self.emit_item("reordered", None);
        Ok(())
    }

    // ---- scheduling ----------------------------------------------------------------

    fn schedule_pass(self: &Arc<Self>) {
        loop {
            let item = {
                let mut state = self.lock();
                let max = self.settings.get().downloads.max_simultaneous.max(1) as usize;
                if state.active.len() >= max {
                    return;
                }
                let Some(index) = state.items.iter().position(|item| item.status == ItemStatus::Queued) else {
                    return;
                };
                state.items[index].status = ItemStatus::Active;
                state.items[index].error = None;
                state.items[index].updated_at = now();
                let item = state.items[index].clone();
                let handle = ActiveHandle {
                    cancel: CancellationToken::new(),
                    pause_requested: Arc::new(AtomicBool::new(false)),
                    reporter: ProgressReporter::new(&item.id, self.events.clone()),
                };
                state.active.insert(item.id.clone(), handle);
                item
            };
            let _ = self.persist_item(&item);
            self.emit_item("updated", Some(&item));
            self.notifications.download_started(&item.title);
            let queue = self.clone();
            tokio::spawn(async move { queue.execute(item).await });
        }
    }

    async fn execute(self: Arc<Self>, item: QueueItem) {
        let (cancel, pause_requested, reporter) = {
            let state = self.lock();
            match state.active.get(&item.id) {
                Some(handle) => (handle.cancel.clone(), handle.pause_requested.clone(), handle.reporter.clone()),
                None => return,
            }
        };
        let ctx = DownloadContext::new(
            cancel,
            pause_requested,
            reporter,
            self.limiter.clone(),
            self.tools.clone(),
            self.http.clone(),
            self.logs.clone(),
        );
        let outcome = self.run_item(&item, &ctx).await;
        self.finish(item, &ctx, outcome).await;
    }

    async fn run_item(&self, item: &QueueItem, ctx: &DownloadContext) -> AppResult<DownloadOutcome> {
        let url = validate_url(&item.url)?;
        let dest_dir = PathBuf::from(&item.dest_dir);
        self.destinations.ensure_dir(&dest_dir, false)?;
        self.destinations.remember_used(&dest_dir);

        let settings = self.settings.get();
        let adapter = self.adapters.for_url(&url, Some(item.kind.as_str()));
        let is_direct = item.kind == "direct";
        let mut filename_base = None;
        let (selection, resolved, advanced) = match &item.spec {
            ItemSpec::Direct => {
                let selection = FormatSelection {
                    mode: SelectionMode::OriginalFile,
                    ..Default::default()
                };
                let resolved = resolve_selection(
                    &MediaInfo {
                        kind: MediaKind::File,
                        ..Default::default()
                    },
                    &selection,
                )?;
                (selection, resolved, AdvancedOptions::default())
            }
            ItemSpec::Media {
                info,
                selection,
                advanced,
            } => {
                let resolved = resolve_selection(info, selection)?;
                if item.manual_filename.is_none() {
                    filename_base = Some(media_filename_base(&settings.downloads.filename_template, info, &resolved, selection));
                }
                (selection.clone(), resolved, advanced.clone())
            }
        };

        let connections = if is_direct {
            settings.downloads.connections_per_download
        } else {
            settings.downloads.concurrent_fragments
        };
        // The direct engine shares one global limiter; yt-dlp gets an even share of the cap.
        let speed_limit_bps = if is_direct {
            None
        } else {
            let kbps = settings.downloads.speed_limit_kbps;
            (kbps > 0).then(|| (kbps * 1024 / settings.downloads.max_simultaneous.max(1) as u64).max(16 * 1024))
        };
        let request = MediaDownloadRequest {
            id: item.id.clone(),
            url,
            dest_dir,
            filename_base,
            manual_filename: item.manual_filename.clone(),
            reserved_name: item.filename.clone(),
            selection,
            resolved,
            advanced,
            speed_limit_bps,
            connections,
            retries: settings.downloads.auto_retries,
        };
        adapter.download(request, ctx).await
    }

    async fn finish(self: Arc<Self>, mut item: QueueItem, ctx: &DownloadContext, outcome: AppResult<DownloadOutcome>) {
        if let Some(name) = ctx.reserved_name() {
            item.filename = Some(name);
        }
        let (status, error, completed) = match outcome {
            Ok(DownloadOutcome::Completed(done)) => (ItemStatus::Completed, None, Some(done)),
            Ok(DownloadOutcome::Paused) => (ItemStatus::Paused, None, None),
            Ok(DownloadOutcome::Cancelled) => (ItemStatus::Cancelled, None, None),
            Err(err) => match ctx.control() {
                Control::Paused => (ItemStatus::Paused, None, None),
                Control::Cancelled => (ItemStatus::Cancelled, None, None),
                Control::Running => (ItemStatus::Failed, Some(err), None),
            },
        };
        item.status = status;
        item.error = error;
        item.warning = completed.as_ref().and_then(|done| done.warning.clone());
        item.updated_at = now();
        item.progress = None;
        if let Some(done) = &completed {
            item.file_path = Some(done.path.display().to_string());
            item.file_size = Some(done.size);
            item.label = done.label.clone();
        }

        match status {
            ItemStatus::Completed => {
                if let Some(done) = &completed {
                    self.notifications.download_completed(&item.title, &done.path, &item.id);
                    if let Some(warning) = &done.warning {
                        self.notifications.attention("Downloaded with a warning", warning, Some(item.id.clone()));
                    }
                }
            }
            ItemStatus::Failed => {
                if let Some(err) = &item.error {
                    if err.code == ErrorCode::DestinationMissing {
                        self.notifications.attention("Destination folder missing", &err.message, Some(item.id.clone()));
                    } else {
                        self.notifications.download_failed(&item.title, &err.message, &item.id);
                    }
                }
            }
            _ => {}
        }
        if status.is_terminal() {
            self.record_history(&item, completed.as_ref());
        }

        let busy = {
            let mut state = self.lock();
            state.active.remove(&item.id);
            if let Some(slot) = state.items.iter_mut().find(|existing| existing.id == item.id) {
                *slot = item.clone();
            }
            state
                .items
                .iter()
                .any(|existing| matches!(existing.status, ItemStatus::Active | ItemStatus::Queued))
        };
        if let Err(err) = self.persist_item(&item) {
            self.logs.error("queue", format!("could not persist queue item: {err}"));
        }
        self.emit_item("updated", Some(&item));
        if !busy && status.is_terminal() {
            self.notifications.queue_empty();
        }
        self.wake.notify_one();
    }

    fn record_history(&self, item: &QueueItem, completed: Option<&CompletedDownload>) {
        let duration = match &item.spec {
            ItemSpec::Media { info, .. } => info.duration_seconds,
            ItemSpec::Direct => None,
        };
        let spec = HistorySpec {
            url: item.url.clone(),
            dest_dir: item.dest_dir.clone(),
            manual_filename: item.manual_filename.clone(),
            spec: item.spec.clone(),
        };
        let entry = match completed {
            Some(done) => NewHistoryEntry {
                title: item.title.clone(),
                filename: done
                    .path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| item.title.clone()),
                url: item.url.clone(),
                platform: item.platform.clone(),
                kind: item.kind.clone(),
                resolution: done.resolution.map(|height| format!("{height}p")),
                format: Some(done.format.clone()),
                file_size: Some(done.size),
                dest_path: done.path.display().to_string(),
                status: "completed".into(),
                error_message: done.warning.clone(),
                duration_seconds: duration,
                thumbnail: item.thumbnail.clone(),
                side_files: done.side_files.iter().map(|path| path.display().to_string()).collect(),
                spec: serde_json::to_string(&spec).ok(),
            },
            None => NewHistoryEntry {
                title: item.title.clone(),
                filename: item.filename.clone().unwrap_or_else(|| item.title.clone()),
                url: item.url.clone(),
                platform: item.platform.clone(),
                kind: item.kind.clone(),
                resolution: None,
                format: None,
                file_size: None,
                dest_path: String::new(),
                status: if item.status == ItemStatus::Cancelled { "cancelled".into() } else { "failed".into() },
                error_message: item.error.as_ref().map(|err| err.message.clone()),
                duration_seconds: duration,
                thumbnail: item.thumbnail.clone(),
                side_files: Vec::new(),
                spec: serde_json::to_string(&spec).ok(),
            },
        };
        if let Err(err) = self.history.add(entry) {
            self.logs.error("queue", format!("could not record history: {err}"));
        }
    }
}
