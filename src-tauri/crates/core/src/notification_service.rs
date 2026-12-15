//! Notifications.
//!
//! Every notification is published to the interface (which shows an in-app toast and
//! keeps it in the notification centre) and, when enabled, to the operating system.
//! Preferences decide which events are shown; nothing is ever shown for an event the
//! user turned off.

use crate::events::{emit, names, EventSink};
use crate::logging_service::LoggingService;
use crate::platform::PlatformOps;
use crate::settings_manager::{NotificationSettings, SettingsManager};
use serde::Serialize;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationKind {
    DownloadStarted,
    DownloadCompleted,
    DownloadFailed,
    /// Something needs a decision from the user.
    Attention,
    QueueEmpty,
    Info,
}

#[derive(Debug, Clone, Serialize)]
pub struct NotificationAction {
    /// `open_file` | `open_folder` | `view_queue` | `view_history`
    pub kind: String,
    pub label: String,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Notification {
    pub id: String,
    pub kind: NotificationKind,
    pub title: String,
    pub body: String,
    pub item_id: Option<String>,
    pub actions: Vec<NotificationAction>,
    pub created_at: String,
}

pub struct NotificationService {
    settings: Arc<SettingsManager>,
    events: Arc<dyn EventSink>,
    platform: Arc<dyn PlatformOps>,
    logs: Arc<LoggingService>,
}

impl NotificationService {
    pub fn new(
        settings: Arc<SettingsManager>,
        events: Arc<dyn EventSink>,
        platform: Arc<dyn PlatformOps>,
        logs: Arc<LoggingService>,
    ) -> Arc<Self> {
        Arc::new(Self {
            settings,
            events,
            platform,
            logs,
        })
    }

    fn allowed(settings: &NotificationSettings, kind: NotificationKind) -> bool {
        if !settings.enabled {
            return false;
        }
        match kind {
            NotificationKind::DownloadStarted => settings.on_start,
            NotificationKind::DownloadCompleted => settings.on_complete,
            NotificationKind::DownloadFailed => settings.on_failure,
            NotificationKind::Attention => settings.on_attention,
            NotificationKind::QueueEmpty => settings.on_queue_empty,
            NotificationKind::Info => true,
        }
    }

    pub fn notify(
        &self,
        kind: NotificationKind,
        title: impl Into<String>,
        body: impl Into<String>,
        item_id: Option<String>,
        actions: Vec<NotificationAction>,
    ) {
        let settings = self.settings.get().notifications;
        if !Self::allowed(&settings, kind) {
            return;
        }
        let title = title.into();
        let body = body.into();
        let notification = Notification {
            id: uuid::Uuid::new_v4().to_string(),
            kind,
            title: title.clone(),
            body: body.clone(),
            item_id,
            actions,
            created_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        };
        emit(self.events.as_ref(), names::NOTIFICATION, &notification);
        if settings.native {
            // A failed native notification must never affect the download.
            self.platform.show_native_notification(&title, &body);
        }
        self.logs.debug("notifications", format!("{kind:?}: {title}"));
    }

    pub fn download_started(&self, title: &str) {
        self.notify(NotificationKind::DownloadStarted, "Download started", title, None, Vec::new());
    }

    pub fn download_completed(&self, title: &str, path: &Path, item_id: &str) {
        let actions = vec![
            NotificationAction {
                kind: "open_file".into(),
                label: "Open file".into(),
                path: Some(path.display().to_string()),
            },
            NotificationAction {
                kind: "open_folder".into(),
                label: "Open folder".into(),
                path: Some(path.display().to_string()),
            },
        ];
        self.notify(
            NotificationKind::DownloadCompleted,
            "Download complete",
            title,
            Some(item_id.to_string()),
            actions,
        );
    }

    pub fn download_failed(&self, title: &str, reason: &str, item_id: &str) {
        self.notify(
            NotificationKind::DownloadFailed,
            "Download failed",
            format!("{title} — {reason}"),
            Some(item_id.to_string()),
            vec![NotificationAction {
                kind: "view_queue".into(),
                label: "View queue".into(),
                path: None,
            }],
        );
    }

    pub fn attention(&self, title: &str, body: &str, item_id: Option<String>) {
        self.notify(NotificationKind::Attention, title, body, item_id, Vec::new());
    }

    pub fn queue_empty(&self) {
        self.notify(
            NotificationKind::QueueEmpty,
            "Queue is empty",
            "All downloads have finished.",
            None,
            Vec::new(),
        );
    }

    pub fn info(&self, title: &str, body: &str) {
        self.notify(NotificationKind::Info, title, body, None, Vec::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::AppResult;
    use crate::events::NoopSink;
    use crate::storage::Database;
    use serde_json::Value;
    use std::path::PathBuf;
    use std::sync::Mutex;

    struct Recorder {
        events: Arc<Mutex<Vec<(String, Value)>>>,
        native: Arc<Mutex<Vec<String>>>,
    }

    impl EventSink for Recorder {
        fn emit(&self, event: &str, payload: Value) {
            self.events.lock().unwrap().push((event.to_string(), payload));
        }
    }

    impl PlatformOps for Recorder {
        fn open_file(&self, _path: &Path) -> AppResult<()> {
            Ok(())
        }
        fn reveal_in_folder(&self, _path: &Path) -> AppResult<()> {
            Ok(())
        }
        fn open_folder(&self, _path: &Path) -> AppResult<()> {
            Ok(())
        }
        fn show_native_notification(&self, title: &str, _body: &str) {
            self.native.lock().unwrap().push(title.to_string());
        }
        fn read_clipboard_text(&self) -> Option<String> {
            None
        }
        fn pick_folder(&self, _title: &str, _start_dir: Option<&Path>) -> AppResult<Option<PathBuf>> {
            Ok(None)
        }
        fn pick_files(&self, _title: &str, _extensions: &[&str]) -> AppResult<Vec<PathBuf>> {
            Ok(vec![])
        }
        fn pick_file(&self, _title: &str, _extensions: &[&str]) -> AppResult<Option<PathBuf>> {
            Ok(None)
        }
    }

    #[test]
    fn respects_preferences_and_publishes_events() {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Database::open(&dir.path().join("data.db")).unwrap());
        let logs = Arc::new(LoggingService::new(dir.path().join("logs")));
        let settings = SettingsManager::load(db, Arc::new(NoopSink), logs.clone()).unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let native = Arc::new(Mutex::new(Vec::new()));
        let platform = Arc::new(Recorder {
            events: events.clone(),
            native: native.clone(),
        });
        let service = NotificationService::new(settings.clone(), platform.clone(), platform, logs);

        service.download_started("Clip");
        service.download_completed("Clip", Path::new("/downloads/clip.mp4"), "item-1");
        assert_eq!(events.lock().unwrap().len(), 2);
        assert_eq!(native.lock().unwrap().len(), 2);
        let completed = events.lock().unwrap()[1].1.clone();
        assert_eq!(completed["kind"], "download_completed");
        assert_eq!(completed["actions"][0]["kind"], "open_file");

        settings
            .patch(&serde_json::json!({"notifications": {"on_start": false, "native": false}}))
            .unwrap();
        service.download_started("Clip");
        service.download_failed("Clip", "network error", "item-2");
        assert_eq!(events.lock().unwrap().len(), 3, "start is muted, failure still shown");
        assert_eq!(native.lock().unwrap().len(), 2, "native notifications are off");

        settings.patch(&serde_json::json!({"notifications": {"enabled": false}})).unwrap();
        service.queue_empty();
        assert_eq!(events.lock().unwrap().len(), 3);
    }
}
