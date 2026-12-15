//! Desktop integration the engine needs but must not implement itself.
//!
//! Opening files, revealing folders, native notifications, clipboard reads and native
//! dialogs are provided by the desktop shell (Tauri plugins on Windows) through this
//! trait, which keeps the engine testable and free of GUI dependencies.

use crate::error::AppResult;
use std::path::{Path, PathBuf};

pub trait PlatformOps: Send + Sync {
    /// Opens a file with the operating system's default handler (ShellExecute on Windows).
    fn open_file(&self, path: &Path) -> AppResult<()>;

    /// Opens the containing folder with the file selected.
    fn reveal_in_folder(&self, path: &Path) -> AppResult<()>;

    /// Opens a folder in the system file manager.
    fn open_folder(&self, path: &Path) -> AppResult<()>;

    /// Shows a native desktop notification. Failures are non-fatal.
    fn show_native_notification(&self, title: &str, body: &str);

    /// Returns the current clipboard text, if it is text.
    fn read_clipboard_text(&self) -> Option<String>;

    /// Shows a native folder picker. `Ok(None)` means the user cancelled.
    fn pick_folder(&self, title: &str, start_dir: Option<&Path>) -> AppResult<Option<PathBuf>>;

    /// Shows a native multi-file picker restricted to the given extensions (without dots).
    fn pick_files(&self, title: &str, extensions: &[&str]) -> AppResult<Vec<PathBuf>>;

    /// Shows a native single-file picker restricted to the given extensions (without dots).
    fn pick_file(&self, title: &str, extensions: &[&str]) -> AppResult<Option<PathBuf>>;
}
