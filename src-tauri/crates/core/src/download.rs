//! Types shared by the download engines and the queue.

use crate::format_selector::{AdvancedOptions, FormatSelection, ResolvedFormat};
use crate::logging_service::LoggingService;
use crate::progress::ProgressReporter;
use crate::speed_limiter::SpeedLimiter;
use crate::tools::ToolResolver;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use url::Url;

/// Everything one download needs, independent of which engine runs it.
#[derive(Debug, Clone)]
pub struct MediaDownloadRequest {
    pub id: String,
    pub url: Url,
    pub dest_dir: PathBuf,
    /// File name without extension, already sanitised. `None` lets the engine derive it.
    pub filename_base: Option<String>,
    /// File name exactly as the user typed it (raw; sanitised by the engine).
    pub manual_filename: Option<String>,
    /// Exact file name (with extension for direct files, without for media) reserved by
    /// the queue for this item. When set, the engine must use it so that a paused
    /// download resumes onto the same files.
    pub reserved_name: Option<String>,
    pub selection: FormatSelection,
    /// The concrete plan for `selection`, built from real metadata.
    pub resolved: ResolvedFormat,
    pub advanced: AdvancedOptions,
    /// Bytes per second for this download, or `None` for unlimited.
    pub speed_limit_bps: Option<u64>,
    /// Direct files: parallel connections. Media: concurrent fragments.
    pub connections: u32,
    pub retries: u32,
}

/// What the user asked the engine to do while it was running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Running,
    Paused,
    Cancelled,
}

/// Runtime services handed to an engine. Cloning is cheap (everything is shared).
#[derive(Clone)]
pub struct DownloadContext {
    pub cancel: CancellationToken,
    /// Set before cancelling to distinguish a pause from a cancellation.
    pub pause_requested: Arc<AtomicBool>,
    pub progress: Arc<ProgressReporter>,
    pub limiter: Arc<SpeedLimiter>,
    pub tools: Arc<ToolResolver>,
    pub http: reqwest::Client,
    pub logs: Arc<LoggingService>,
    /// File name the engine reserved for this download. The queue stores it on the
    /// queue item so that a later resume reuses the same partial files.
    reserved_name: Arc<std::sync::Mutex<Option<String>>>,
}

impl DownloadContext {
    pub fn new(
        cancel: CancellationToken,
        pause_requested: Arc<AtomicBool>,
        progress: Arc<ProgressReporter>,
        limiter: Arc<SpeedLimiter>,
        tools: Arc<ToolResolver>,
        http: reqwest::Client,
        logs: Arc<LoggingService>,
    ) -> Self {
        Self {
            cancel,
            pause_requested,
            progress,
            limiter,
            tools,
            http,
            logs,
            reserved_name: Arc::new(std::sync::Mutex::new(None)),
        }
    }

    pub fn control(&self) -> Control {
        if !self.cancel.is_cancelled() {
            Control::Running
        } else if self.pause_requested.load(Ordering::SeqCst) {
            Control::Paused
        } else {
            Control::Cancelled
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    pub fn set_reserved_name(&self, name: &str) {
        *self.reserved_name.lock().unwrap_or_else(|p| p.into_inner()) = Some(name.to_string());
    }

    pub fn reserved_name(&self) -> Option<String> {
        self.reserved_name.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

/// A finished download.
#[derive(Debug, Clone)]
pub struct CompletedDownload {
    pub path: PathBuf,
    /// Subtitle or thumbnail files saved alongside the main file.
    pub side_files: Vec<PathBuf>,
    pub size: u64,
    pub resolution: Option<u32>,
    /// Container / extension of the finished file.
    pub format: String,
    /// Human-readable description of what was downloaded (e.g. "1080p · MP4").
    pub label: String,
    /// Set when the file was downloaded but a later step (for example embedding
    /// metadata) could not be completed.
    pub warning: Option<String>,
}

#[derive(Debug)]
pub enum DownloadOutcome {
    Completed(CompletedDownload),
    Paused,
    Cancelled,
}

/// A request to fetch subtitle tracks without downloading the media.
#[derive(Debug, Clone)]
pub struct SubtitleRequest {
    pub url: Url,
    pub dest_dir: PathBuf,
    pub filename_base: String,
    pub languages: Vec<String>,
    /// `srt`, `vtt`, `ass`, `ssa`, or `None` for whatever the source provides.
    pub format: Option<String>,
    pub automatic: bool,
}

#[derive(Debug, Clone)]
pub struct SubtitleDownloadResult {
    pub files: Vec<PathBuf>,
}
