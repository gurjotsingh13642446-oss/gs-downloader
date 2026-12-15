//! Local thumbnail cache.
//!
//! Thumbnails are fetched by the application and stored in the cache directory instead
//! of being loaded by the webview from third-party servers. That keeps the content
//! security policy tight, avoids leaking the user's address to every site a link came
//! from, and lets history entries keep their thumbnail offline.

use crate::error::{AppError, AppResult, ErrorCode};
use crate::security::url::validate_url;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const MAX_THUMBNAIL_BYTES: usize = 8 * 1024 * 1024;
const ALLOWED_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "avif"];

pub struct ThumbnailCache {
    dir: PathBuf,
    http: reqwest::Client,
}

impl ThumbnailCache {
    pub fn new(dir: PathBuf, http: reqwest::Client) -> Arc<Self> {
        let _ = std::fs::create_dir_all(&dir);
        Arc::new(Self { dir, http })
    }

    pub fn dir(&self) -> &PathBuf {
        &self.dir
    }

    fn key(url: &str) -> String {
        let digest = Sha256::digest(url.as_bytes());
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn find(&self, key: &str) -> Option<PathBuf> {
        ALLOWED_EXTENSIONS
            .iter()
            .map(|ext| self.dir.join(format!("{key}.{ext}")))
            .find(|path| path.is_file())
    }

    /// Returns the cached file for `url`, downloading it if necessary.
    pub async fn fetch(&self, url: &str) -> AppResult<PathBuf> {
        let parsed = validate_url(url)?;
        let key = Self::key(parsed.as_str());
        if let Some(existing) = self.find(&key) {
            return Ok(existing);
        }
        let response = self
            .http
            .get(parsed)
            .timeout(Duration::from_secs(15))
            .send()
            .await
            .map_err(AppError::from)?;
        if !response.status().is_success() {
            return Err(AppError::new(ErrorCode::MediaUnavailable, "The thumbnail could not be downloaded."));
        }
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !content_type.starts_with("image/") {
            return Err(AppError::new(ErrorCode::MediaUnavailable, "The thumbnail address did not return an image."));
        }
        let extension = crate::security::filename::extension_for_content_type(&content_type)
            .filter(|ext| ALLOWED_EXTENSIONS.contains(ext))
            .unwrap_or("jpg");
        let bytes = response.bytes().await.map_err(AppError::from)?;
        if bytes.is_empty() || bytes.len() > MAX_THUMBNAIL_BYTES {
            return Err(AppError::new(ErrorCode::MediaUnavailable, "The thumbnail is empty or too large."));
        }
        let final_path = self.dir.join(format!("{key}.{extension}"));
        let temp_path = self.dir.join(format!("{key}.tmp"));
        std::fs::write(&temp_path, &bytes).map_err(|err| AppError::from_io(&err, "The thumbnail could not be saved"))?;
        std::fs::rename(&temp_path, &final_path).map_err(|err| AppError::from_io(&err, "The thumbnail could not be saved"))?;
        Ok(final_path)
    }

    /// Removes every cached thumbnail.
    pub fn clear(&self) -> AppResult<u64> {
        let mut removed = 0u64;
        if let Ok(entries) = std::fs::read_dir(&self.dir) {
            for entry in entries.flatten() {
                if entry.path().is_file() && std::fs::remove_file(entry.path()).is_ok() {
                    removed += 1;
                }
            }
        }
        Ok(removed)
    }

    pub fn size_bytes(&self) -> u64 {
        std::fs::read_dir(&self.dir)
            .map(|entries| {
                entries
                    .flatten()
                    .filter_map(|entry| entry.metadata().ok())
                    .map(|meta| meta.len())
                    .sum()
            })
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_stable_and_url_specific() {
        let a = ThumbnailCache::key("https://example.com/a.jpg");
        let b = ThumbnailCache::key("https://example.com/a.jpg");
        let c = ThumbnailCache::key("https://example.com/b.jpg");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.len(), 64);
    }

    #[tokio::test]
    async fn rejects_non_http_urls() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ThumbnailCache::new(dir.path().to_path_buf(), reqwest::Client::new());
        assert!(cache.fetch("file:///etc/passwd").await.is_err());
        assert!(cache.fetch("javascript:alert(1)").await.is_err());
    }

    #[test]
    fn clearing_removes_cached_files() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ThumbnailCache::new(dir.path().to_path_buf(), reqwest::Client::new());
        std::fs::write(dir.path().join("abc.jpg"), b"x").unwrap();
        assert_eq!(cache.size_bytes(), 1);
        assert_eq!(cache.clear().unwrap(), 1);
        assert_eq!(cache.size_bytes(), 0);
    }
}
