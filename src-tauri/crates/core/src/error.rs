//! Typed, user-facing errors.
//!
//! Every failure that can reach the UI is an [`AppError`]: a stable machine-readable
//! [`ErrorCode`], a plain-language message, an optional actionable suggestion and an
//! optional technical detail. Raw stack traces never reach the interface; details are
//! kept for the local diagnostic log only.

use serde::Serialize;
use std::fmt;
use std::io;

/// Stable error identifiers shared with the frontend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidUrl,
    UnsupportedSite,
    MediaUnavailable,
    Network,
    RateLimited,
    MissingFfmpeg,
    MissingYtDlp,
    InsufficientDiskSpace,
    PermissionDenied,
    InvalidFilename,
    DestinationUnavailable,
    DestinationMissing,
    ConversionFailed,
    CorruptMedia,
    DownloadFailed,
    UpdateFailed,
    Cancelled,
    FileNotFound,
    AccessDenied,
    InvalidSetting,
    Database,
    Io,
    NotSupported,
    /// The item is busy (for example, a download that is still running).
    Busy,
    Internal,
}

/// A failure with a user-facing message, an optional suggestion and optional technical details.
#[derive(Debug, Clone, Serialize)]
pub struct AppError {
    pub code: ErrorCode,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

impl AppError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            suggestion: None,
            details: None,
        }
    }

    pub fn with_suggestion(mut self, suggestion: impl Into<String>) -> Self {
        self.suggestion = Some(suggestion.into());
        self
    }

    pub fn with_details(mut self, details: impl Into<String>) -> Self {
        self.details = Some(details.into());
        self
    }

    pub fn invalid_url(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidUrl, message).with_suggestion(
            "Check the address and try again. Only public http:// and https:// links are supported.",
        )
    }

    pub fn unsupported_site() -> Self {
        Self::new(ErrorCode::UnsupportedSite, "This link is not a supported media source.")
            .with_suggestion("Try a direct file link, or open the link in a browser and copy the media's own address.")
    }

    pub fn network(details: impl Into<String>) -> Self {
        Self::new(ErrorCode::Network, "The network connection failed.")
            .with_suggestion("Check your internet connection and try again.")
            .with_details(details)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Internal, message).with_suggestion(
            "If this keeps happening, export diagnostics from Settings → Advanced and report the problem.",
        )
    }

    pub fn not_supported(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotSupported, message)
    }

    pub fn cancelled() -> Self {
        Self::new(ErrorCode::Cancelled, "The operation was cancelled.")
    }

    /// Maps an I/O failure to a message that says what the user can do about it.
    pub fn from_io(err: &io::Error, context: &str) -> Self {
        let (code, suggestion) = match err.kind() {
            io::ErrorKind::PermissionDenied => (
                ErrorCode::PermissionDenied,
                "Choose a different folder, or check that GS Downloader is allowed to write there.",
            ),
            io::ErrorKind::NotFound => (
                ErrorCode::FileNotFound,
                "The file or folder no longer exists. It may have been moved or deleted.",
            ),
            io::ErrorKind::AlreadyExists => (
                ErrorCode::DestinationUnavailable,
                "A file with this name already exists. Choose a different file name.",
            ),
            io::ErrorKind::StorageFull => (
                ErrorCode::InsufficientDiskSpace,
                "Free up disk space or choose a different drive, then try again.",
            ),
            _ => (
                ErrorCode::Io,
                "Check that the location is available and try again.",
            ),
        };
        Self::new(code, format!("{context}."))
            .with_suggestion(suggestion)
            .with_details(err.to_string())
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({:?})", self.message, self.code)
    }
}

impl std::error::Error for AppError {}

impl From<io::Error> for AppError {
    fn from(err: io::Error) -> Self {
        Self::from_io(&err, "A file operation failed")
    }
}

impl From<rusqlite::Error> for AppError {
    fn from(err: rusqlite::Error) -> Self {
        Self::new(ErrorCode::Database, "The local database could not complete the request.")
            .with_suggestion("Restart GS Downloader. If the problem persists, export diagnostics from Settings → Advanced.")
            .with_details(err.to_string())
    }
}

impl From<serde_json::Error> for AppError {
    fn from(err: serde_json::Error) -> Self {
        Self::internal("Stored data could not be processed.").with_details(err.to_string())
    }
}

impl From<url::ParseError> for AppError {
    fn from(err: url::ParseError) -> Self {
        Self::invalid_url("The link is not a valid URL.").with_details(err.to_string())
    }
}

impl From<reqwest::Error> for AppError {
    fn from(err: reqwest::Error) -> Self {
        if let Some(status) = err.status() {
            if status.as_u16() == 429 {
                return Self::new(ErrorCode::RateLimited, "The server is rate limiting requests.")
                    .with_suggestion("Wait a few minutes before trying again.")
                    .with_details(format!("HTTP {status}"));
            }
            if status.is_server_error() {
                return Self::new(ErrorCode::Network, "The server reported a temporary error.")
                    .with_suggestion("This is usually temporary. Try again in a moment.")
                    .with_details(format!("HTTP {status}"));
            }
        }
        if err.is_timeout() {
            return Self::network("The request timed out.");
        }
        if err.is_connect() {
            return Self::network(format!("Could not connect: {err}"));
        }
        Self::network(err.to_string())
    }
}

pub type AppResult<T> = Result<T, AppError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn io_permission_errors_are_actionable() {
        let err = AppError::from_io(&io::Error::from(io::ErrorKind::PermissionDenied), "Could not save the file");
        assert_eq!(err.code, ErrorCode::PermissionDenied);
        assert!(err.suggestion.is_some());
        assert!(err.message.starts_with("Could not save the file"));
    }

    #[test]
    fn serializes_without_null_optional_fields() {
        let json = serde_json::to_value(AppError::invalid_url("bad")).unwrap();
        assert_eq!(json["code"], "invalid_url");
        assert!(json.get("details").is_none());
    }
}
