//! Source adapters.
//!
//! An adapter knows how to read metadata from one kind of source and how to download
//! from it. The application never special-cases a platform: a URL is routed to an
//! adapter, and adding a new kind of source means adding an adapter here.
//!
//! Two adapters ship: [`ytdlp::YtDlpAdapter`] (any source the bundled yt-dlp build
//! supports) and [`direct::DirectFileAdapter`] (plain HTTP files).

pub mod direct;
pub mod ytdlp;

use crate::download::{DownloadContext, DownloadOutcome, MediaDownloadRequest, SubtitleDownloadResult, SubtitleRequest};
use crate::error::AppResult;
use crate::logging_service::LoggingService;
use crate::media_metadata::MediaInfo;
use crate::security::url::{classify_url, UrlKind};
use crate::tools::ToolResolver;
use futures_util::future::BoxFuture;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use url::Url;

/// Display information for a source. Purely cosmetic: no logic may depend on it.
#[derive(Debug, Clone, Serialize)]
pub struct PlatformInfo {
    pub id: String,
    pub name: String,
}

/// Host suffix → display name. Used only to label a link before metadata arrives.
const PLATFORM_HINTS: &[(&str, &str, &str)] = &[
    ("youtube.com", "youtube", "YouTube"),
    ("youtu.be", "youtube", "YouTube"),
    ("vimeo.com", "vimeo", "Vimeo"),
    ("dailymotion.com", "dailymotion", "Dailymotion"),
    ("twitch.tv", "twitch", "Twitch"),
    ("tiktok.com", "tiktok", "TikTok"),
    ("instagram.com", "instagram", "Instagram"),
    ("facebook.com", "facebook", "Facebook"),
    ("fb.watch", "facebook", "Facebook"),
    ("twitter.com", "x", "X"),
    ("x.com", "x", "X"),
    ("reddit.com", "reddit", "Reddit"),
    ("soundcloud.com", "soundcloud", "SoundCloud"),
    ("bandcamp.com", "bandcamp", "Bandcamp"),
    ("mixcloud.com", "mixcloud", "Mixcloud"),
    ("archive.org", "archive", "Internet Archive"),
    ("bilibili.com", "bilibili", "Bilibili"),
    ("nicovideo.jp", "niconico", "Niconico"),
    ("odysee.com", "odysee", "Odysee"),
    ("rumble.com", "rumble", "Rumble"),
    ("kick.com", "kick", "Kick"),
    ("streamable.com", "streamable", "Streamable"),
    ("ted.com", "ted", "TED"),
    ("pbs.org", "pbs", "PBS"),
    ("bbc.co.uk", "bbc", "BBC"),
    ("nytimes.com", "nytimes", "The New York Times"),
];

pub fn platform_hint(host: &str) -> Option<(&'static str, &'static str)> {
    let host = host.trim_start_matches("www.").to_ascii_lowercase();
    PLATFORM_HINTS
        .iter()
        .find(|(suffix, _, _)| host == *suffix || host.ends_with(&format!(".{suffix}")))
        .map(|(_, id, name)| (*id, *name))
}

/// Display name for a link whose platform is not otherwise known.
pub fn generic_platform(host: &str) -> PlatformInfo {
    match platform_hint(host) {
        Some((id, name)) => PlatformInfo {
            id: id.into(),
            name: name.into(),
        },
        None => PlatformInfo {
            id: "generic".into(),
            name: "Web media".into(),
        },
    }
}

/// Services an adapter may use while reading metadata.
pub struct AdapterContext {
    pub tools: Arc<ToolResolver>,
    pub http: reqwest::Client,
    pub logs: Arc<LoggingService>,
    pub cache_dir: PathBuf,
}

pub trait SourceAdapter: Send + Sync {
    fn id(&self) -> &'static str;

    fn platform(&self, url: &Url) -> PlatformInfo;

    fn fetch_metadata<'a>(&'a self, url: &'a Url, ctx: &'a AdapterContext) -> BoxFuture<'a, AppResult<MediaInfo>>;

    fn download<'a>(&'a self, request: MediaDownloadRequest, ctx: &'a DownloadContext) -> BoxFuture<'a, AppResult<DownloadOutcome>>;

    fn download_subtitles<'a>(
        &'a self,
        request: SubtitleRequest,
        ctx: &'a AdapterContext,
    ) -> BoxFuture<'a, AppResult<SubtitleDownloadResult>>;
}

pub struct AdapterRegistry {
    adapters: Vec<Arc<dyn SourceAdapter>>,
}

impl Default for AdapterRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl AdapterRegistry {
    pub fn new() -> Self {
        Self {
            adapters: vec![Arc::new(direct::DirectFileAdapter), Arc::new(ytdlp::YtDlpAdapter)],
        }
    }

    pub fn by_id(&self, id: &str) -> Option<Arc<dyn SourceAdapter>> {
        self.adapters.iter().find(|a| a.id() == id).cloned()
    }

    /// Chooses the adapter for a URL. `prefer` (`"direct"` or `"media"`) overrides the
    /// automatic classification when the user picked a mode explicitly.
    pub fn for_url(&self, url: &Url, prefer: Option<&str>) -> Arc<dyn SourceAdapter> {
        let id = match prefer {
            Some("direct") => "direct",
            Some("media") => "media",
            _ => match classify_url(url) {
                UrlKind::DirectFile { .. } => "direct",
                UrlKind::Webpage | UrlKind::Media => "media",
            },
        };
        self.by_id(id)
            .or_else(|| self.by_id("media"))
            .expect("the media adapter is always registered")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hints_match_whole_host_suffixes_only() {
        assert_eq!(platform_hint("www.youtube.com"), Some(("youtube", "YouTube")));
        assert_eq!(platform_hint("m.youtube.com"), Some(("youtube", "YouTube")));
        assert_eq!(platform_hint("notyoutube.com"), None);
        assert_eq!(platform_hint("youtube.com.evil.example"), None);
        assert_eq!(generic_platform("example.org").id, "generic");
    }

    #[test]
    fn routes_urls_to_adapters() {
        let registry = AdapterRegistry::new();
        let direct = Url::parse("https://example.com/file.zip").unwrap();
        let media = Url::parse("https://example.com/watch?v=1").unwrap();
        assert_eq!(registry.for_url(&direct, None).id(), "direct");
        assert_eq!(registry.for_url(&media, None).id(), "media");
        assert_eq!(registry.for_url(&direct, Some("media")).id(), "media");
        assert_eq!(registry.for_url(&media, Some("direct")).id(), "direct");
    }
}
