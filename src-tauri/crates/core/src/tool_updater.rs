//! Updates the yt-dlp copy used by the application.
//!
//! The official GitHub release is downloaded into the user's application data folder
//! and only installed when its SHA-256 matches the checksum published with the same
//! release. An unverified download is never written to disk as a tool.

use crate::error::{AppError, AppResult, ErrorCode};
use crate::logging_service::LoggingService;
use crate::tools::{ToolKind, ToolResolver};
use futures_util::StreamExt;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::Arc;

const LATEST_RELEASE_URL: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest";
const MAX_DOWNLOAD_BYTES: u64 = 100 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct ToolUpdateInfo {
    pub tool: String,
    pub current_version: Option<String>,
    pub latest_version: Option<String>,
    pub update_available: bool,
    /// False on platforms where the application cannot replace its own tool copy.
    pub supported: bool,
}

pub struct ToolUpdater {
    http: reqwest::Client,
    /// A client that does not follow redirects, used to read the "latest" redirect.
    http_plain: reqwest::Client,
    tools: Arc<ToolResolver>,
    logs: Arc<LoggingService>,
    latest_url: String,
    download_base: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Finds the SHA-256 of `file_name` in a `SHA2-256SUMS` document.
pub fn parse_checksum(sums: &str, file_name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        (name == file_name).then(|| hash.to_ascii_lowercase())
    })
}

impl ToolUpdater {
    pub fn new(http: reqwest::Client, tools: Arc<ToolResolver>, logs: Arc<LoggingService>) -> Arc<Self> {
        Self::with_urls(http, tools, logs, LATEST_RELEASE_URL, "https://github.com/yt-dlp/yt-dlp/releases/download")
    }

    pub fn with_urls(http: reqwest::Client, tools: Arc<ToolResolver>, logs: Arc<LoggingService>, latest_url: &str, download_base: &str) -> Arc<Self> {
        let http_plain = reqwest::Client::builder()
            .user_agent(crate::http_client::USER_AGENT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Arc::new(Self {
            http,
            http_plain,
            tools,
            logs,
            latest_url: latest_url.to_string(),
            download_base: download_base.trim_end_matches('/').to_string(),
        })
    }

    /// Reads the tag of the latest release from the redirect of the "latest" URL.
    pub async fn latest_version(&self) -> AppResult<String> {
        let response = self.http_plain.get(&self.latest_url).send().await.map_err(AppError::from)?;
        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("");
        let tag = location
            .rsplit('/')
            .next()
            .filter(|tag| !tag.is_empty() && *tag != "latest" && !tag.contains('?'))
            .ok_or_else(|| {
                AppError::new(ErrorCode::UpdateFailed, "The latest yt-dlp release could not be determined.")
                    .with_suggestion("Check your internet connection and try again.")
            })?;
        Ok(tag.to_string())
    }

    pub async fn check(&self) -> AppResult<ToolUpdateInfo> {
        let current = self.tools.version(ToolKind::YtDlp).await.ok();
        let latest = self.latest_version().await?;
        Ok(ToolUpdateInfo {
            tool: "yt-dlp".into(),
            update_available: current.as_deref() != Some(latest.as_str()),
            current_version: current,
            latest_version: Some(latest),
            supported: cfg!(windows),
        })
    }

    /// Downloads `file_name` from a release and verifies it against the release's
    /// checksum file. Returns the verified bytes and the tag.
    pub async fn download_verified(
        &self,
        tag: &str,
        file_name: &str,
        mut on_progress: impl FnMut(u64, Option<u64>) + Send,
    ) -> AppResult<Vec<u8>> {
        let base = format!("{}/{tag}", self.download_base);
        let sums = self.http.get(format!("{base}/SHA2-256SUMS")).send().await.map_err(AppError::from)?;
        if !sums.status().is_success() {
            return Err(AppError::new(
                ErrorCode::UpdateFailed,
                "The official checksum file for this yt-dlp release could not be downloaded.",
            )
            .with_suggestion("The update was not installed. Try again later.")
            .with_details(format!("HTTP {}", sums.status())));
        }
        let sums_text = sums.text().await.map_err(AppError::from)?;
        let expected = parse_checksum(&sums_text, file_name).ok_or_else(|| {
            AppError::new(
                ErrorCode::UpdateFailed,
                "The official checksum file does not list this download, so it cannot be verified.",
            )
            .with_suggestion("The update was not installed.")
        })?;

        let response = self.http.get(format!("{base}/{file_name}")).send().await.map_err(AppError::from)?;
        if !response.status().is_success() {
            return Err(AppError::new(ErrorCode::UpdateFailed, "The yt-dlp update could not be downloaded.")
                .with_details(format!("HTTP {}", response.status())));
        }
        let total = response.content_length();
        if total.is_some_and(|total| total > MAX_DOWNLOAD_BYTES) {
            return Err(AppError::new(ErrorCode::UpdateFailed, "The yt-dlp update is unexpectedly large and was not installed."));
        }
        let mut hasher = Sha256::new();
        let mut bytes: Vec<u8> = Vec::with_capacity(total.unwrap_or(32 * 1024 * 1024) as usize);
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(AppError::from)?;
            hasher.update(&chunk);
            bytes.extend_from_slice(&chunk);
            if bytes.len() as u64 > MAX_DOWNLOAD_BYTES {
                return Err(AppError::new(ErrorCode::UpdateFailed, "The yt-dlp update is unexpectedly large and was not installed."));
            }
            on_progress(bytes.len() as u64, total);
        }
        let digest = hex(&hasher.finalize());
        if digest != expected {
            return Err(AppError::new(
                ErrorCode::UpdateFailed,
                "The downloaded yt-dlp update did not match the official checksum and was discarded.",
            )
            .with_suggestion("Nothing was changed. Try again later, or reinstall the application.")
            .with_details(format!("expected {expected}, got {digest}")));
        }
        Ok(bytes)
    }

    /// Downloads, verifies and installs the latest yt-dlp into the user tools folder.
    pub async fn update(&self, on_progress: impl FnMut(u64, Option<u64>) + Send) -> AppResult<String> {
        if !cfg!(windows) {
            return Err(AppError::not_supported(
                "Updating yt-dlp is only available in the Windows build. On other systems, update yt-dlp with your package manager.",
            ));
        }
        let dir: PathBuf = self
            .tools
            .user_tools_dir()
            .map(|dir| dir.to_path_buf())
            .ok_or_else(|| AppError::new(ErrorCode::UpdateFailed, "The tools folder is not configured."))?;
        let tag = self.latest_version().await?;
        let bytes = self.download_verified(&tag, "yt-dlp.exe", on_progress).await?;
        std::fs::create_dir_all(&dir).map_err(|err| AppError::from_io(&err, "The tools folder could not be created"))?;
        let temp = dir.join("yt-dlp.exe.new");
        let target = dir.join("yt-dlp.exe");
        std::fs::write(&temp, &bytes).map_err(|err| AppError::from_io(&err, "The yt-dlp update could not be saved"))?;
        std::fs::rename(&temp, &target).map_err(|err| AppError::from_io(&err, "The yt-dlp update could not be installed"))?;
        self.tools.invalidate();
        self.logs.info("tools", format!("yt-dlp updated to {tag}"));
        Ok(tag)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_checksums() {
        let sums = "64dc23fcd1838b1c085d20b4e60c63add7d8847f93348f58f28dc91ddf9a07cf  yt-dlp\n4ecf269cf8d492df9a1e5c8b52658a2b531bb18cb7739045229707fa3d8c76b6  yt-dlp.exe\n";
        assert_eq!(
            parse_checksum(sums, "yt-dlp.exe").as_deref(),
            Some("4ecf269cf8d492df9a1e5c8b52658a2b531bb18cb7739045229707fa3d8c76b6")
        );
        assert_eq!(parse_checksum(sums, "yt-dlp_x86_64"), None);
        assert_eq!(parse_checksum("abc  *yt-dlp.exe", "yt-dlp.exe").as_deref(), Some("abc"));
    }

    #[test]
    fn hex_encodes_lowercase() {
        assert_eq!(hex(&[0x00, 0x0f, 0xff]), "000fff");
    }
}
