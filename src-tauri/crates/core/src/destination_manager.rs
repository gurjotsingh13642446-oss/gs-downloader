//! Download destination management.
//!
//! Downloads never go to a hidden folder: the user chooses a folder (or confirms the
//! remembered one), sees the full path, and a missing folder is only created after
//! explicit confirmation. The manager also decides which paths the application is
//! allowed to open or delete: the download folders and anything the user picked in a
//! native dialog during this session.

use crate::error::{AppError, AppResult, ErrorCode};
use crate::security::path::{available_space, ensure_absolute, is_within};
use crate::settings_manager::SettingsManager;
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const SUGGESTED_FOLDER_NAME: &str = "GS Downloader";

#[derive(Debug, Clone, Serialize)]
pub struct DestinationInfo {
    pub path: String,
    pub exists: bool,
    pub is_dir: bool,
    pub writable: bool,
    pub is_default: bool,
    pub is_last_used: bool,
    pub free_bytes: Option<u64>,
}

pub struct DestinationManager {
    settings: Arc<SettingsManager>,
    session_dirs: Mutex<HashSet<PathBuf>>,
}

impl DestinationManager {
    pub fn new(settings: Arc<SettingsManager>) -> Arc<Self> {
        Arc::new(Self {
            settings,
            session_dirs: Mutex::new(HashSet::new()),
        })
    }

    /// The folder suggested on first run: `~/Downloads/GS Downloader`.
    pub fn suggested_dir() -> PathBuf {
        let base = dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join(SUGGESTED_FOLDER_NAME)
    }

    pub fn default_dir(&self) -> PathBuf {
        self.settings
            .get()
            .downloads
            .default_dir
            .map(PathBuf::from)
            .unwrap_or_else(Self::suggested_dir)
    }

    pub fn last_used_dir(&self) -> Option<PathBuf> {
        self.settings.get().downloads.last_used_dir.map(PathBuf::from)
    }

    /// The folder a new download goes to unless the user picks another one.
    pub fn effective_dir(&self) -> PathBuf {
        self.last_used_dir().unwrap_or_else(|| self.default_dir())
    }

    pub fn describe(&self, dir: &Path) -> DestinationInfo {
        let exists = dir.exists();
        let is_dir = dir.is_dir();
        let writable = is_dir && is_writable(dir);
        DestinationInfo {
            path: dir.display().to_string(),
            exists,
            is_dir,
            writable,
            is_default: dir == self.default_dir(),
            is_last_used: self.last_used_dir().as_deref() == Some(dir),
            free_bytes: if is_dir { available_space(dir) } else { None },
        }
    }

    /// Makes sure `dir` exists and is writable.
    ///
    /// A missing folder is only created when `create_if_missing` is true, which the
    /// user interface sets after asking for confirmation.
    pub fn ensure_dir(&self, dir: &Path, create_if_missing: bool) -> AppResult<()> {
        ensure_absolute(dir)?;
        if dir.exists() {
            if !dir.is_dir() {
                return Err(AppError::new(
                    ErrorCode::DestinationUnavailable,
                    "The destination is a file, not a folder.",
                )
                .with_suggestion("Choose a different folder."));
            }
        } else if create_if_missing {
            std::fs::create_dir_all(dir).map_err(|err| {
                AppError::from_io(&err, &format!("The folder “{}” could not be created", dir.display()))
            })?;
        } else {
            return Err(AppError::new(
                ErrorCode::DestinationMissing,
                format!("The folder “{}” does not exist.", dir.display()),
            )
            .with_suggestion("Create the folder or choose a different location."));
        }
        if !is_writable(dir) {
            return Err(AppError::new(
                ErrorCode::PermissionDenied,
                format!("GS Downloader cannot write to “{}”.", dir.display()),
            )
            .with_suggestion("Choose a different folder, or check the folder's permissions."));
        }
        Ok(())
    }

    pub fn set_default(&self, dir: &Path, create_if_missing: bool) -> AppResult<()> {
        self.ensure_dir(dir, create_if_missing)?;
        let path = dir.display().to_string();
        self.settings.update(|s| s.downloads.default_dir = Some(path)).map(|_| ())
    }

    /// Remembers the folder of a download that just started.
    pub fn remember_used(&self, dir: &Path) {
        let path = dir.display().to_string();
        if self.last_used_dir().as_deref() == Some(dir) {
            return;
        }
        if let Err(err) = self.settings.update(|s| s.downloads.last_used_dir = Some(path)) {
            // Remembering is a convenience; a failure must not break a download.
            let _ = err;
        }
    }

    /// Marks a folder the user picked in a native dialog as usable for this session.
    pub fn approve(&self, dir: &Path) {
        self.session_dirs.lock().unwrap_or_else(|p| p.into_inner()).insert(dir.to_path_buf());
    }

    /// True when `path` lies inside one of the download folders or an approved folder.
    pub fn is_approved(&self, path: &Path) -> bool {
        let mut roots = vec![self.default_dir(), Self::suggested_dir()];
        if let Some(last) = self.last_used_dir() {
            roots.push(last);
        }
        roots.extend(self.session_dirs.lock().unwrap_or_else(|p| p.into_inner()).iter().cloned());
        roots.iter().any(|root| is_within(root, path))
    }

    /// Rejects paths outside the approved folders. Callers additionally allow paths
    /// recorded in the download history.
    pub fn authorize(&self, path: &Path) -> AppResult<()> {
        if self.is_approved(path) {
            Ok(())
        } else {
            Err(AppError::new(
                ErrorCode::AccessDenied,
                "This file is outside the folders GS Downloader is allowed to access.",
            )
            .with_suggestion("Open it from the application that created it."))
        }
    }

    /// Checks that there is room for `bytes` in the drive that holds `dir`.
    pub fn check_space(&self, dir: &Path, bytes: u64) -> AppResult<()> {
        let Some(free) = available_space(dir) else {
            return Ok(());
        };
        const MARGIN: u64 = 16 * 1024 * 1024;
        if free < bytes.saturating_add(MARGIN) {
            return Err(AppError::new(
                ErrorCode::InsufficientDiskSpace,
                "There is not enough free space on the destination drive.",
            )
            .with_suggestion("Free up disk space or choose a different drive, then try again.")
            .with_details(format!("required {bytes} bytes, available {free} bytes")));
        }
        Ok(())
    }
}

/// Probes write access by creating and removing a small temporary file.
fn is_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".gs-write-test-{}", uuid::Uuid::new_v4().simple()));
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::NoopSink;
    use crate::logging_service::LoggingService;
    use crate::storage::Database;

    fn manager() -> (tempfile::TempDir, Arc<DestinationManager>) {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Database::open(&dir.path().join("data.db")).unwrap());
        let logs = Arc::new(LoggingService::new(dir.path().join("logs")));
        let settings = SettingsManager::load(db, Arc::new(NoopSink), logs).unwrap();
        (dir, DestinationManager::new(settings))
    }

    #[test]
    fn suggested_folder_is_under_downloads() {
        let suggested = DestinationManager::suggested_dir();
        assert!(suggested.ends_with(SUGGESTED_FOLDER_NAME));
        assert!(suggested.is_absolute());
    }

    #[test]
    fn missing_folders_need_confirmation() {
        let (dir, destinations) = manager();
        let target = dir.path().join("new/place");
        let err = destinations.ensure_dir(&target, false).unwrap_err();
        assert_eq!(err.code, ErrorCode::DestinationMissing);
        assert!(!target.exists());

        destinations.ensure_dir(&target, true).unwrap();
        assert!(target.is_dir());
        assert!(destinations.describe(&target).writable);
    }

    #[test]
    fn relative_and_file_destinations_are_rejected() {
        let (dir, destinations) = manager();
        assert_eq!(destinations.ensure_dir(Path::new("relative"), true).unwrap_err().code, ErrorCode::DestinationUnavailable);
        let file = dir.path().join("a-file");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(destinations.ensure_dir(&file, true).unwrap_err().code, ErrorCode::DestinationUnavailable);
    }

    #[test]
    fn default_and_last_used_folders_are_tracked_and_authorised() {
        let (dir, destinations) = manager();
        let folder = dir.path().join("Media");
        destinations.set_default(&folder, true).unwrap();
        assert_eq!(destinations.default_dir(), folder);
        assert_eq!(destinations.last_used_dir(), None);
        assert_eq!(destinations.effective_dir(), folder);

        let other = dir.path().join("Other");
        std::fs::create_dir_all(&other).unwrap();
        destinations.remember_used(&other);
        assert_eq!(destinations.effective_dir(), other);

        assert!(destinations.is_approved(&folder.join("clip.mp4")));
        assert!(destinations.is_approved(&other.join("sub/clip.mp4")));
        assert!(!destinations.is_approved(&dir.path().join("elsewhere/clip.mp4")));
        assert_eq!(destinations.authorize(&dir.path().join("elsewhere")).unwrap_err().code, ErrorCode::AccessDenied);

        destinations.approve(&dir.path().join("elsewhere"));
        assert!(destinations.is_approved(&dir.path().join("elsewhere/clip.mp4")));
    }

    #[test]
    fn space_check_allows_small_downloads() {
        let (dir, destinations) = manager();
        assert!(destinations.check_space(dir.path(), 1024).is_ok());
    }
}
