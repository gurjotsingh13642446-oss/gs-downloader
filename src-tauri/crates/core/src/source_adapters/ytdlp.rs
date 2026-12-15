//! Adapter for every source the bundled yt-dlp build supports.
//!
//! The adapter is generic: it does not know any specific website. Everything it shows
//! comes from the extractor's own metadata, and a link from an unknown site is handled
//! exactly like one from a well-known site.

use super::{generic_platform, platform_hint, AdapterContext, PlatformInfo, SourceAdapter};
use crate::download::{DownloadContext, DownloadOutcome, MediaDownloadRequest, SubtitleDownloadResult, SubtitleRequest};
use crate::downloader_engine::{self, classify_ytdlp_error};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::media_metadata::{
    audio_languages, derive_qualities, format_upload_date, max_height, resolution_label, truncate_description, FormatKind,
    MediaFormat, MediaInfo, MediaKind, QualityOption, SubtitleTrack,
};
use crate::security::filename::filename_from_url;
use crate::tools::{isolated_command, run_with_timeout, ToolKind};
use futures_util::future::BoxFuture;
use serde_json::Value;
use std::process::Stdio;
use std::time::Duration;
use url::Url;

pub struct YtDlpAdapter;

const METADATA_TIMEOUT: Duration = Duration::from_secs(90);
const DESCRIPTION_CHARS: usize = 600;

const VIDEO_EXTENSIONS: &[&str] = &["mp4", "mkv", "webm", "mov", "avi", "flv", "wmv", "m4v", "mpg", "mpeg", "ts", "3gp", "ogv"];
const AUDIO_EXTENSIONS: &[&str] = &["mp3", "m4a", "wav", "flac", "ogg", "oga", "opus", "aac", "wma", "aiff"];

impl SourceAdapter for YtDlpAdapter {
    fn id(&self) -> &'static str {
        "media"
    }

    fn platform(&self, url: &Url) -> PlatformInfo {
        generic_platform(url.host_str().unwrap_or(""))
    }

    fn fetch_metadata<'a>(&'a self, url: &'a Url, ctx: &'a AdapterContext) -> BoxFuture<'a, AppResult<MediaInfo>> {
        Box::pin(async move { fetch_metadata(url, ctx).await })
    }

    fn download<'a>(&'a self, request: MediaDownloadRequest, ctx: &'a DownloadContext) -> BoxFuture<'a, AppResult<DownloadOutcome>> {
        Box::pin(async move { downloader_engine::download(request, ctx).await })
    }

    fn download_subtitles<'a>(
        &'a self,
        request: SubtitleRequest,
        ctx: &'a AdapterContext,
    ) -> BoxFuture<'a, AppResult<SubtitleDownloadResult>> {
        Box::pin(async move { downloader_engine::download_subtitles(request, ctx).await })
    }
}

/// Asks yt-dlp for a single JSON description of the media behind `url`.
pub async fn fetch_metadata(url: &Url, ctx: &AdapterContext) -> AppResult<MediaInfo> {
    let tool = ctx.tools.path(ToolKind::YtDlp)?;
    let mut cmd = isolated_command(&tool);
    cmd.args([
        "--dump-single-json",
        "--ignore-config",
        "--no-playlist",
        "--no-geo-bypass",
        "--socket-timeout",
        "20",
        "--",
        url.as_str(),
    ])
    .env("PYTHONIOENCODING", "utf-8")
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let output = run_with_timeout(&mut cmd, METADATA_TIMEOUT)
        .await?
        .ok_or_else(|| {
            AppError::new(ErrorCode::Network, "The media source did not respond in time.")
                .with_suggestion("Check your internet connection and try again.")
        })?;
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if !output.status.success() {
        ctx.logs.warn("metadata", format!("yt-dlp metadata failed: {}", stderr.lines().last().unwrap_or("")));
        return Err(classify_ytdlp_error(&stderr, output.status.code()));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut json: Value = serde_json::from_str(stdout.trim())
        .map_err(|err| AppError::internal("The media source returned data that could not be read.").with_details(err.to_string()))?;
    if json.get("_type").and_then(Value::as_str) == Some("playlist") {
        if let Some(entry) = json
            .get("entries")
            .and_then(Value::as_array)
            .and_then(|entries| entries.iter().find(|entry| !entry.is_null()))
        {
            json = entry.clone();
        }
    }
    if !json.is_object() {
        return Err(AppError::unsupported_site());
    }
    parse_media_info(&json, url)
}

fn parse_format(value: &Value) -> Option<MediaFormat> {
    let format_id = value.get("format_id").and_then(Value::as_str)?.to_string();
    let ext = value.get("ext").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
    let vcodec = value.get("vcodec").and_then(Value::as_str);
    let acodec = value.get("acodec").and_then(Value::as_str);
    // Storyboard "images" are navigation aids, not downloadable media.
    if ext == "mhtml" || vcodec.is_some_and(|c| c.starts_with("images")) {
        return None;
    }
    let has_video = vcodec.is_some_and(|c| c != "none");
    let has_audio = acodec.is_some_and(|c| c != "none");
    let kind = match (has_video, has_audio) {
        (true, true) => FormatKind::Video,
        (true, false) => FormatKind::VideoOnly,
        (false, true) => FormatKind::AudioOnly,
        (false, false) => FormatKind::Unknown,
    };
    let number = |key: &str| value.get(key).and_then(Value::as_f64).filter(|n| *n > 0.0);
    let bytes = |key: &str| value.get(key).and_then(Value::as_u64).filter(|n| *n > 0);
    let text = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    Some(MediaFormat {
        format_id,
        ext,
        kind,
        width: value.get("width").and_then(Value::as_u64).map(|w| w as u32),
        height: value.get("height").and_then(Value::as_u64).map(|h| h as u32),
        fps: number("fps"),
        vcodec: vcodec.filter(|c| *c != "none").map(str::to_string),
        acodec: acodec.filter(|c| *c != "none").map(str::to_string),
        video_bitrate_kbps: number("vbr"),
        audio_bitrate_kbps: number("abr"),
        total_bitrate_kbps: number("tbr"),
        filesize: bytes("filesize"),
        filesize_approx: bytes("filesize_approx"),
        language: text("language"),
        note: text("format_note"),
        protocol: text("protocol"),
        dynamic_range: text("dynamic_range"),
        drm: value.get("drm").is_some_and(|drm| !drm.is_null() && *drm != Value::Bool(false)),
    })
}

fn parse_subtitles(value: Option<&Value>, automatic: bool) -> Vec<SubtitleTrack> {
    let Some(Value::Object(map)) = value else {
        return Vec::new();
    };
    let mut tracks: Vec<SubtitleTrack> = map
        .iter()
        .filter_map(|(language, entries)| {
            let entries = entries.as_array()?;
            let formats: Vec<String> = entries
                .iter()
                .filter_map(|entry| entry.get("ext").and_then(Value::as_str).map(|ext| ext.to_ascii_lowercase()))
                .collect();
            // Entries that only exist as JSON (live chat, storyboards) are not subtitles.
            if formats.is_empty() || formats.iter().all(|format| format == "json") {
                return None;
            }
            let name = entries
                .iter()
                .find_map(|entry| entry.get("name").and_then(Value::as_str))
                .map(str::to_string);
            Some(SubtitleTrack {
                language: language.clone(),
                name,
                formats,
                automatic,
            })
        })
        .collect();
    tracks.sort_by(|a, b| a.language.cmp(&b.language));
    tracks
}

fn best_thumbnail(json: &Value) -> Option<String> {
    if let Some(url) = json.get("thumbnail").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        return Some(url.to_string());
    }
    json.get("thumbnails")
        .and_then(Value::as_array)
        .and_then(|list| list.iter().rev().find_map(|t| t.get("url").and_then(Value::as_str)))
        .map(str::to_string)
}

/// Converts yt-dlp's JSON into [`MediaInfo`]. Missing fields stay `None`; nothing is invented.
pub fn parse_media_info(json: &Value, url: &Url) -> AppResult<MediaInfo> {
    let text = |key: &str| {
        json.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let title = text("title")
        .or_else(|| text("fulltitle"))
        .or_else(|| filename_from_url(url))
        .unwrap_or_else(|| url.host_str().unwrap_or("Media").to_string());
    let duration = json.get("duration").and_then(Value::as_f64).filter(|d| *d > 0.0);
    let upload_date = text("upload_date")
        .as_deref()
        .and_then(format_upload_date)
        .or_else(|| {
            json.get("timestamp")
                .and_then(Value::as_i64)
                .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
                .map(|dt| dt.format("%Y-%m-%d").to_string())
        });

    let mut formats: Vec<MediaFormat> = json
        .get("formats")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(parse_format).collect())
        .unwrap_or_default();
    if formats.is_empty() {
        // A plain media file is described by the top-level object itself.
        if let Some(mut single) = parse_format(json) {
            if single.kind == FormatKind::Unknown {
                single.kind = if VIDEO_EXTENSIONS.contains(&single.ext.as_str()) {
                    FormatKind::Video
                } else if AUDIO_EXTENSIONS.contains(&single.ext.as_str()) {
                    FormatKind::AudioOnly
                } else {
                    FormatKind::Unknown
                };
            }
            formats.push(single);
        }
    }

    let is_live = json.get("is_live").and_then(Value::as_bool).unwrap_or(false)
        || matches!(json.get("live_status").and_then(Value::as_str), Some("is_live" | "is_upcoming"));
    let has_drm = json.get("_has_drm").and_then(Value::as_bool).unwrap_or(false) || formats.iter().any(|f| f.drm);
    let kind = if is_live {
        MediaKind::Live
    } else if formats.iter().any(MediaFormat::has_video) {
        MediaKind::Video
    } else if formats.iter().any(MediaFormat::has_audio) {
        MediaKind::Audio
    } else {
        MediaKind::Video
    };

    let host = text("webpage_url")
        .and_then(|page| Url::parse(&page).ok())
        .and_then(|page| page.host_str().map(str::to_string))
        .or_else(|| url.host_str().map(str::to_string))
        .unwrap_or_default();
    let (platform_id, platform) = match platform_hint(&host) {
        Some((id, name)) => (id.to_string(), name.to_string()),
        None => {
            let key = text("extractor_key").or_else(|| text("extractor")).unwrap_or_default();
            if key.is_empty() || key.eq_ignore_ascii_case("generic") {
                ("generic".to_string(), "Web media".to_string())
            } else {
                (key.to_ascii_lowercase(), key)
            }
        }
    };

    let qualities: Vec<QualityOption> = derive_qualities(&formats, duration);
    let top = max_height(&formats);
    let mut notes = Vec::new();
    if is_live {
        notes.push("This is a live stream. Duration and file size are unknown.".to_string());
    }
    if has_drm {
        notes.push("This media is protected and cannot be downloaded.".to_string());
    }

    Ok(MediaInfo {
        source_url: url.to_string(),
        platform_id,
        platform,
        kind,
        id: text("id").unwrap_or_default(),
        title,
        uploader: text("uploader").or_else(|| text("channel")).or_else(|| text("creator")),
        duration_seconds: duration,
        upload_date,
        description: text("description")
            .map(|d| truncate_description(&d, DESCRIPTION_CHARS))
            .filter(|d| !d.is_empty()),
        thumbnail_url: best_thumbnail(json),
        webpage_url: text("webpage_url"),
        max_height: top,
        max_resolution_label: top.map(resolution_label),
        audio_languages: audio_languages(&formats),
        subtitles: parse_subtitles(json.get("subtitles"), false),
        auto_captions: parse_subtitles(json.get("automatic_captions"), true),
        formats,
        qualities,
        is_live,
        notes,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> Value {
        json!({
            "id": "abc123",
            "title": "A Test Video",
            "extractor_key": "ExampleSite",
            "webpage_url": "https://videos.example.com/watch?v=abc123",
            "uploader": "Test Channel",
            "duration": 120.5,
            "upload_date": "20240131",
            "description": "Line one.\nLine two.",
            "thumbnail": "https://videos.example.com/thumb.jpg",
            "is_live": false,
            "formats": [
                {"format_id": "sb0", "ext": "mhtml", "vcodec": "images", "acodec": "none"},
                {"format_id": "137", "ext": "mp4", "vcodec": "avc1.640028", "acodec": "none", "height": 1080, "width": 1920, "fps": 30, "tbr": 4000, "filesize": 60000000, "protocol": "https", "dynamic_range": "SDR"},
                {"format_id": "248", "ext": "webm", "vcodec": "vp09.00.40.08", "acodec": "none", "height": 1080, "tbr": 3500, "filesize_approx": 52000000, "protocol": "https"},
                {"format_id": "136", "ext": "mp4", "vcodec": "avc1.4d401f", "acodec": "none", "height": 720, "tbr": 2000, "protocol": "https"},
                {"format_id": "140", "ext": "m4a", "vcodec": "none", "acodec": "mp4a.40.2", "abr": 128, "filesize": 1900000, "language": "en", "protocol": "https"},
                {"format_id": "251", "ext": "webm", "vcodec": "none", "acodec": "opus", "abr": 160, "filesize": 2300000, "language": "fr", "protocol": "https"},
                {"format_id": "drm", "ext": "mp4", "vcodec": "avc1", "acodec": "mp4a", "height": 2160, "drm": "com.widevine.alpha"}
            ],
            "subtitles": {
                "en": [{"ext": "vtt", "name": "English"}, {"ext": "srt"}],
                "de": [{"ext": "vtt"}],
                "live_chat": [{"ext": "json"}]
            },
            "automatic_captions": {
                "es": [{"ext": "vtt", "name": "Spanish (auto)"}]
            }
        })
    }

    #[test]
    fn parses_metadata_without_inventing_anything() {
        let url = Url::parse("https://videos.example.com/watch?v=abc123").unwrap();
        let info = parse_media_info(&fixture(), &url).unwrap();
        assert_eq!(info.title, "A Test Video");
        assert_eq!(info.uploader.as_deref(), Some("Test Channel"));
        assert_eq!(info.duration_seconds, Some(120.5));
        assert_eq!(info.upload_date.as_deref(), Some("2024-01-31"));
        assert_eq!(info.description.as_deref(), Some("Line one. Line two."));
        assert_eq!(info.thumbnail_url.as_deref(), Some("https://videos.example.com/thumb.jpg"));
        // Unknown hosts fall back to the extractor's own name.
        assert_eq!(info.platform_id, "examplesite");
        assert_eq!(info.platform, "ExampleSite");
        assert_eq!(info.kind, MediaKind::Video);
        assert!(!info.is_live);
        assert_eq!(info.max_height, Some(1080));
        assert_eq!(info.max_resolution_label.as_deref(), Some("1080p (Full HD)"));
        assert_eq!(info.audio_languages, vec!["en", "fr"]);
    }

    #[test]
    fn skips_storyboards_and_marks_drm() {
        let url = Url::parse("https://videos.example.com/watch?v=abc123").unwrap();
        let info = parse_media_info(&fixture(), &url).unwrap();
        assert!(info.formats.iter().all(|f| f.format_id != "sb0"));
        let drm = info.formats.iter().find(|f| f.format_id == "drm").unwrap();
        assert!(drm.drm && !drm.selectable());
        assert!(info.notes.iter().any(|n| n.contains("protected")));
        // The protected 2160p stream is not offered as a quality.
        let keys: Vec<&str> = info.qualities.iter().map(|q| q.key.as_str()).collect();
        assert_eq!(keys, vec!["best", "1080", "720", "audio"]);
    }

    #[test]
    fn parses_subtitle_tracks() {
        let url = Url::parse("https://videos.example.com/watch?v=abc123").unwrap();
        let info = parse_media_info(&fixture(), &url).unwrap();
        let langs: Vec<&str> = info.subtitles.iter().map(|s| s.language.as_str()).collect();
        assert_eq!(langs, vec!["de", "en"]);
        let english = info.subtitles.iter().find(|s| s.language == "en").unwrap();
        assert_eq!(english.formats, vec!["vtt", "srt"]);
        assert_eq!(english.name.as_deref(), Some("English"));
        assert!(!english.automatic);
        assert_eq!(info.auto_captions.len(), 1);
        assert!(info.auto_captions[0].automatic);
    }

    #[test]
    fn a_plain_media_file_is_described_by_the_top_level_object() {
        let url = Url::parse("http://127.0.0.1:8099/gs-test-1080p.mp4").unwrap();
        let json = json!({"id": "gs-test-1080p", "title": "gs-test-1080p", "ext": "mp4", "format_id": "0", "extractor_key": "Generic", "webpage_url": url.as_str(), "url": url.as_str()});
        let info = parse_media_info(&json, &url).unwrap();
        assert_eq!(info.platform_id, "generic");
        assert_eq!(info.platform, "Web media");
        assert_eq!(info.formats.len(), 1);
        assert_eq!(info.formats[0].kind, FormatKind::Video);
        assert!(info.uploader.is_none());
        assert!(info.duration_seconds.is_none());
        assert!(info.upload_date.is_none());
    }

    #[test]
    fn live_streams_are_flagged() {
        let url = Url::parse("https://videos.example.com/live").unwrap();
        let json = json!({"title": "Live now", "is_live": true, "formats": []});
        let info = parse_media_info(&json, &url).unwrap();
        assert!(info.is_live);
        assert_eq!(info.kind, MediaKind::Live);
        assert!(info.notes.iter().any(|n| n.contains("live stream")));
    }
}
