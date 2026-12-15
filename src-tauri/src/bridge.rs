//! Glue between the engine and Tauri: events go to the webview, desktop integration
//! (opening files, native notifications, clipboard, dialogs) comes from plugins.

use gs_core::error::{AppError, AppResult};
use gs_core::events::{names, EventSink};
use gs_core::platform::PlatformOps;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;

type QueueListener = Box<dyn Fn() + Send + Sync>;

pub struct TauriBridge {
    app: AppHandle,
    queue_listener: Mutex<Option<QueueListener>>,
}

impl TauriBridge {
    pub fn new(app: AppHandle) -> Arc<Self> {
        Arc::new(Self {
            app,
            queue_listener: Mutex::new(None),
        })
    }

    /// Registers a callback invoked whenever the queue changes (used by the tray).
    pub fn on_queue_change(&self, listener: impl Fn() + Send + Sync + 'static) {
        *self.queue_listener.lock().unwrap_or_else(|p| p.into_inner()) = Some(Box::new(listener));
    }
}

impl EventSink for TauriBridge {
    fn emit(&self, event: &str, payload: Value) {
        let _ = self.app.emit(event, payload);
        if event == names::QUEUE_ITEM {
            let listener = self.queue_listener.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(listener) = listener.as_ref() {
                listener();
            }
        }
    }
}

fn open_error(err: impl std::fmt::Display) -> AppError {
    AppError::new(gs_core::error::ErrorCode::Io, "Windows could not open this item.")
        .with_suggestion("The file may have been moved, or no application is associated with it.")
        .with_details(err.to_string())
}

impl PlatformOps for TauriBridge {
    fn open_file(&self, path: &Path) -> AppResult<()> {
        self.app
            .opener()
            .open_path(path.to_string_lossy().to_string(), None::<&str>)
            .map_err(open_error)
    }

    fn reveal_in_folder(&self, path: &Path) -> AppResult<()> {
        self.app.opener().reveal_item_in_dir(path).map_err(open_error)
    }

    fn open_folder(&self, path: &Path) -> AppResult<()> {
        self.app
            .opener()
            .open_path(path.to_string_lossy().to_string(), None::<&str>)
            .map_err(open_error)
    }

    fn show_native_notification(&self, title: &str, body: &str) {
        let _ = self.app.notification().builder().title(title).body(body).show();
    }

    fn read_clipboard_text(&self) -> Option<String> {
        self.app.clipboard().read_text().ok().filter(|text| !text.trim().is_empty())
    }

    fn pick_folder(&self, title: &str, start_dir: Option<&Path>) -> AppResult<Option<PathBuf>> {
        let mut dialog = self.app.dialog().file().set_title(title);
        if let Some(dir) = start_dir.filter(|dir| dir.is_dir()) {
            dialog = dialog.set_directory(dir);
        }
        Ok(dialog.blocking_pick_folder().and_then(|path| path.into_path().ok()))
    }

    fn pick_files(&self, title: &str, extensions: &[&str]) -> AppResult<Vec<PathBuf>> {
        let dialog = self
            .app
            .dialog()
            .file()
            .set_title(title)
            .add_filter("Supported files", extensions);
        Ok(dialog
            .blocking_pick_files()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|path| path.into_path().ok())
            .collect())
    }

    fn pick_file(&self, title: &str, extensions: &[&str]) -> AppResult<Option<PathBuf>> {
        let dialog = self
            .app
            .dialog()
            .file()
            .set_title(title)
            .add_filter("Supported files", extensions);
        Ok(dialog.blocking_pick_file().and_then(|path| path.into_path().ok()))
    }
}
