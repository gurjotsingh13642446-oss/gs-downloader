//! Clipboard link detection.
//!
//! The watcher only *offers* a link: nothing is ever downloaded without the user
//! pressing a button. To avoid keeping clipboard contents in memory, the watcher
//! remembers a hash of the last text it saw, not the text itself.

use crate::security::url::{classify_url, parse_user_input, UrlKind};
use crate::source_adapters::generic_platform;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::sync::Mutex;
use url::Url;

const MAX_TEXT_LENGTH: usize = 8192;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DetectedLink {
    pub url: String,
    /// `media` or `direct`.
    pub kind: String,
    pub platform: String,
}

pub fn describe(url: &Url) -> DetectedLink {
    let (kind, platform) = match classify_url(url) {
        UrlKind::DirectFile { .. } => ("direct", "Direct file".to_string()),
        _ => ("media", generic_platform(url.host_str().unwrap_or("")).name),
    };
    DetectedLink {
        url: url.to_string(),
        kind: kind.to_string(),
        platform,
    }
}

/// Returns the first supported link in a piece of clipboard text, if there is one.
pub fn detect(text: &str) -> Option<DetectedLink> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_TEXT_LENGTH {
        return None;
    }
    parse_user_input(trimmed).ok().map(|url| describe(&url))
}

#[derive(Default)]
pub struct ClipboardWatcher {
    last: Mutex<Option<[u8; 32]>>,
}

impl ClipboardWatcher {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns a link only when `text` differs from the previous call, so the same
    /// copied link is offered once.
    pub fn inspect(&self, text: &str) -> Option<DetectedLink> {
        let digest: [u8; 32] = Sha256::digest(text.as_bytes()).into();
        let mut last = self.last.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if last.as_ref() == Some(&digest) {
            return None;
        }
        *last = Some(digest);
        detect(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_supported_links() {
        let link = detect("https://videos.example.com/watch?v=1").unwrap();
        assert_eq!(link.kind, "media");
        assert_eq!(link.platform, "Web media");
        let link = detect("  Look at this: https://files.example.com/archive.zip, nice  ").unwrap();
        assert_eq!(link.kind, "direct");
        assert_eq!(link.url, "https://files.example.com/archive.zip");
        assert!(detect("just some text").is_none());
        assert!(detect("").is_none());
        assert!(detect("file:///etc/passwd").is_none());
        assert!(detect(&"x".repeat(MAX_TEXT_LENGTH + 1)).is_none());
    }

    #[test]
    fn offers_a_link_only_once() {
        let watcher = ClipboardWatcher::new();
        assert!(watcher.inspect("https://example.com/a.zip").is_some());
        assert!(watcher.inspect("https://example.com/a.zip").is_none());
        assert!(watcher.inspect("https://example.com/b.zip").is_some());
        // Text without a link still counts as "seen".
        assert!(watcher.inspect("hello").is_none());
        assert!(watcher.inspect("hello").is_none());
    }
}
