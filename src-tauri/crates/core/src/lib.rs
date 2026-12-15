//! GS Downloader local processing engine.
//!
//! This crate contains everything the application does on the machine: URL and file
//! name validation, the media extractor adapter (yt-dlp), the direct HTTP download
//! engine, the download queue, history, destination management, the FFmpeg converter,
//! subtitle handling, settings and logging. It has no dependency on the GUI framework;
//! the desktop shell wires it to Tauri through [`events::EventSink`] and
//! [`platform::PlatformOps`].

pub mod clipboard_service;
pub mod destination_manager;
pub mod direct_download_engine;
pub mod download;
pub mod download_history;
pub mod download_queue;
pub mod downloader_engine;
pub mod error;
pub mod events;
pub mod format_selector;
pub mod http_client;
pub mod logging_service;
pub mod media_metadata;
pub mod notification_service;
pub mod platform;
pub mod progress;
pub mod reservation;
pub mod security;
pub mod settings_manager;
pub mod source_adapters;
pub mod speed_limiter;
pub mod storage;
pub mod subtitle_formats;
pub mod subtitle_manager;
pub mod thumbnail_cache;
pub mod tool_updater;
pub mod tools;
pub mod types;
pub mod video_converter;

use crate::destination_manager::DestinationManager;
use crate::download_history::HistoryService;
use crate::download_queue::DownloadQueue;
use crate::error::AppResult;
use crate::events::EventSink;
use crate::http_client::build_http_client;
use crate::logging_service::LoggingService;
use crate::notification_service::NotificationService;
use crate::platform::PlatformOps;
use crate::settings_manager::SettingsManager;
use crate::source_adapters::{AdapterContext, AdapterRegistry};
use crate::speed_limiter::SpeedLimiter;
use crate::storage::Database;
use crate::subtitle_manager::SubtitleService;
use crate::thumbnail_cache::ThumbnailCache;
use crate::tool_updater::ToolUpdater;
use crate::tools::{ToolKind, ToolResolver};
use crate::video_converter::ConverterService;
use std::path::PathBuf;
use std::sync::Arc;

/// Directories the engine works in.
#[derive(Debug, Clone)]
pub struct CoreConfig {
    /// Application data: database and logs.
    pub data_dir: PathBuf,
    /// Cache: thumbnails and temporary files.
    pub cache_dir: PathBuf,
    /// Directory of the executable; bundled tools live in `tools` next to it.
    pub exe_dir: PathBuf,
    /// Writable directory for user-updated tool copies.
    pub user_tools_dir: Option<PathBuf>,
}

/// The engine, wired together. The desktop shell creates one and passes it to commands.
pub struct AppCore {
    pub config: CoreConfig,
    pub db: Arc<Database>,
    pub logs: Arc<LoggingService>,
    pub settings: Arc<SettingsManager>,
    pub tools: Arc<ToolResolver>,
    pub events: Arc<dyn EventSink>,
    pub platform: Arc<dyn PlatformOps>,
    pub destinations: Arc<DestinationManager>,
    pub history: Arc<HistoryService>,
    pub notifications: Arc<NotificationService>,
    pub thumbnails: Arc<ThumbnailCache>,
    pub adapters: Arc<AdapterRegistry>,
    pub queue: Arc<DownloadQueue>,
    pub converter: Arc<ConverterService>,
    pub subtitles: Arc<SubtitleService>,
    pub tool_updater: Arc<ToolUpdater>,
    pub http: reqwest::Client,
    pub limiter: Arc<SpeedLimiter>,
}

impl AppCore {
    pub fn new(config: CoreConfig, events: Arc<dyn EventSink>, platform: Arc<dyn PlatformOps>) -> AppResult<Arc<Self>> {
        std::fs::create_dir_all(&config.data_dir)?;
        std::fs::create_dir_all(&config.cache_dir)?;
        let db = Arc::new(Database::open(&config.data_dir.join("gs-downloader.db"))?);
        let logs = Arc::new(LoggingService::new(config.data_dir.join("logs")));
        let settings = SettingsManager::load(db.clone(), events.clone(), logs.clone())?;

        let tools = Arc::new(ToolResolver::new(
            config.exe_dir.clone(),
            config.user_tools_dir.clone(),
            logs.clone(),
        ));
        apply_settings_to_runtime(&settings.get(), &logs, &tools);
        {
            let logs = logs.clone();
            let tools = tools.clone();
            settings.on_change(move |settings| apply_settings_to_runtime(settings, &logs, &tools));
        }

        let http = build_http_client();
        let destinations = DestinationManager::new(settings.clone());
        let history = HistoryService::new(db.clone(), events.clone(), logs.clone());
        let notifications = NotificationService::new(settings.clone(), events.clone(), platform.clone(), logs.clone());
        let thumbnails = ThumbnailCache::new(config.cache_dir.join("thumbnails"), http.clone());
        let adapters = Arc::new(AdapterRegistry::new());
        let limiter = Arc::new(SpeedLimiter::new());
        let queue = DownloadQueue::new(
            db.clone(),
            settings.clone(),
            tools.clone(),
            events.clone(),
            logs.clone(),
            notifications.clone(),
            history.clone(),
            destinations.clone(),
            adapters.clone(),
            thumbnails.clone(),
            http.clone(),
            limiter.clone(),
        );

        let converter = ConverterService::new(tools.clone(), events.clone(), logs.clone());
        let subtitles = SubtitleService::new(
            adapters.clone(),
            tools.clone(),
            http.clone(),
            logs.clone(),
            config.cache_dir.clone(),
        );

        let tool_updater = ToolUpdater::new(http.clone(), tools.clone(), logs.clone());

        let retention = settings.get().privacy.history_retention_days;
        if retention > 0 {
            let _ = history.prune(retention);
        }
        logs.info("app", format!("GS Downloader {} starting", env!("CARGO_PKG_VERSION")));

        Ok(Arc::new(Self {
            config,
            db,
            logs,
            settings,
            tools,
            events,
            platform,
            destinations,
            history,
            notifications,
            thumbnails,
            adapters,
            queue,
            converter,
            subtitles,
            tool_updater,
            http,
            limiter,
        }))
    }

    /// Restores the queue and starts the scheduler.
    pub fn start(self: &Arc<Self>) -> AppResult<()> {
        self.queue.start()?;
        Ok(())
    }

    pub fn adapter_context(&self) -> AdapterContext {
        AdapterContext {
            tools: self.tools.clone(),
            http: self.http.clone(),
            logs: self.logs.clone(),
            cache_dir: self.config.cache_dir.clone(),
        }
    }

    pub fn database_path(&self) -> PathBuf {
        self.config.data_dir.join("gs-downloader.db")
    }
}

fn apply_settings_to_runtime(settings: &crate::settings_manager::AppSettings, logs: &LoggingService, tools: &ToolResolver) {
    logs.set_verbose(settings.privacy.verbose_logging);
    logs.set_redact_urls(!settings.privacy.log_full_urls);
    tools.set_override(ToolKind::Ffmpeg, settings.media.ffmpeg_path.as_deref().map(PathBuf::from));
    tools.set_override(ToolKind::YtDlp, settings.media.ytdlp_path.as_deref().map(PathBuf::from));
}
