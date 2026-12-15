//! Media metadata model shared by the source adapters and the user interface.
//!
//! Nothing in here is ever invented: fields are `None` when the source did not report
//! them, and sizes are flagged as estimates unless the source provided an exact value.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Standard vertical resolutions, highest first.
pub const STANDARD_HEIGHTS: &[u32] = &[4320, 2880, 2160, 1440, 1080, 720, 480, 360, 240, 144];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormatKind {
    /// Video with an audio track (progressive).
    Video,
    /// Video stream only; audio must be merged separately.
    VideoOnly,
    /// Audio stream only.
    AudioOnly,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaFormat {
    pub format_id: String,
    pub ext: String,
    pub kind: FormatKind,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    pub video_bitrate_kbps: Option<f64>,
    pub audio_bitrate_kbps: Option<f64>,
    pub total_bitrate_kbps: Option<f64>,
    pub filesize: Option<u64>,
    pub filesize_approx: Option<u64>,
    pub language: Option<String>,
    pub note: Option<String>,
    pub protocol: Option<String>,
    pub dynamic_range: Option<String>,
    /// Protected formats are listed for completeness but can never be selected.
    pub drm: bool,
}

impl MediaFormat {
    pub fn has_video(&self) -> bool {
        matches!(self.kind, FormatKind::Video | FormatKind::VideoOnly)
    }

    pub fn has_audio(&self) -> bool {
        matches!(self.kind, FormatKind::Video | FormatKind::AudioOnly)
    }

    pub fn selectable(&self) -> bool {
        !self.drm
    }

    /// Returns the size in bytes and whether it is an estimate.
    pub fn size_estimate(&self, duration: Option<f64>) -> Option<(u64, bool)> {
        if let Some(size) = self.filesize {
            return Some((size, false));
        }
        if let Some(size) = self.filesize_approx {
            return Some((size, true));
        }
        let bitrate = self.total_bitrate_kbps.or_else(|| match self.kind {
            FormatKind::AudioOnly => self.audio_bitrate_kbps,
            FormatKind::VideoOnly => self.video_bitrate_kbps,
            _ => None,
        })?;
        let seconds = duration.filter(|d| *d > 0.0)?;
        Some((((bitrate * 1000.0 / 8.0) * seconds) as u64, true))
    }

    /// Ranking key for video streams: frame rate, then codec in the order yt-dlp
    /// prefers (AV1, VP9, HEVC, H.264, VP8), then bitrate and size.
    ///
    /// Codec comes before bitrate on purpose. The highest-bitrate stream at a
    /// resolution is usually the oldest, least efficient codec, and it can be larger
    /// than a higher resolution encoded with a modern one.
    fn video_rank(&self) -> (u64, u64, u64, u64) {
        let codec = match self.video_codec_family() {
            Some("av1") => 5,
            Some("vp9") => 4,
            Some("hevc") => 3,
            Some("avc") => 2,
            Some("vp8") => 1,
            _ => 0,
        };
        let bitrate = self
            .total_bitrate_kbps
            .or(self.video_bitrate_kbps)
            .or(self.audio_bitrate_kbps)
            .unwrap_or(0.0);
        (
            self.fps.map(|fps| (fps * 10.0) as u64).unwrap_or(0),
            codec,
            bitrate as u64,
            self.filesize.or(self.filesize_approx).unwrap_or(0),
        )
    }

    fn audio_rank(&self) -> (u64, u64) {
        let bitrate = self.total_bitrate_kbps.or(self.audio_bitrate_kbps).unwrap_or(0.0);
        (bitrate as u64, self.filesize.or(self.filesize_approx).unwrap_or(0))
    }

    /// Ranking key used to pick the "best" stream of a group.
    fn rank(&self) -> (u64, u64, u64, u64) {
        if self.has_video() {
            self.video_rank()
        } else {
            let (bitrate, size) = self.audio_rank();
            (0, 0, bitrate, size)
        }
    }

    pub fn video_codec_family(&self) -> Option<&'static str> {
        codec_family(self.vcodec.as_deref())
    }

    pub fn audio_codec_family(&self) -> Option<&'static str> {
        codec_family(self.acodec.as_deref())
    }

    pub fn audio_codec(&self) -> AudioCodec {
        classify_audio_codec(self.acodec.as_deref())
    }
}

/// Audio codec families that matter for container compatibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioCodec {
    Aac,
    Mp3,
    Opus,
    Vorbis,
    Flac,
    Pcm,
    Ac3,
    Alac,
    Unknown,
}

pub fn classify_audio_codec(codec: Option<&str>) -> AudioCodec {
    let Some(codec) = codec else { return AudioCodec::Unknown };
    let codec = codec.to_ascii_lowercase();
    if codec.is_empty() || codec == "none" {
        return AudioCodec::Unknown;
    }
    if codec.starts_with("mp4a") || codec.starts_with("aac") {
        AudioCodec::Aac
    } else if codec.starts_with("mp3") || codec.starts_with("mpeg") || codec == "mp2" {
        AudioCodec::Mp3
    } else if codec.starts_with("opus") {
        AudioCodec::Opus
    } else if codec.starts_with("vorbis") {
        AudioCodec::Vorbis
    } else if codec.starts_with("flac") {
        AudioCodec::Flac
    } else if codec.starts_with("pcm") || codec.starts_with("s16") || codec.starts_with("s24") || codec.starts_with("f32") {
        AudioCodec::Pcm
    } else if codec.starts_with("ac-3") || codec.starts_with("ac3") || codec.starts_with("eac3") || codec.starts_with("ec-3") {
        AudioCodec::Ac3
    } else if codec.starts_with("alac") {
        AudioCodec::Alac
    } else {
        AudioCodec::Unknown
    }
}

/// Maps a codec name reported by an extractor to a family (`avc`, `vp9`, `av1`, `hevc`).
pub fn codec_family(codec: Option<&str>) -> Option<&'static str> {
    let codec = codec?.to_ascii_lowercase();
    if codec == "none" || codec.is_empty() {
        return None;
    }
    if codec.starts_with("avc") || codec.starts_with("h264") || codec.starts_with("x264") {
        Some("avc")
    } else if codec.starts_with("hev") || codec.starts_with("hvc") || codec.starts_with("h265") || codec.starts_with("x265") {
        Some("hevc")
    } else if codec.starts_with("av01") || codec.starts_with("av1") {
        Some("av1")
    } else if codec.starts_with("vp09") || codec.starts_with("vp9") {
        Some("vp9")
    } else if codec.starts_with("vp8") {
        Some("vp8")
    } else {
        None
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QualityOption {
    /// `best`, a height such as `1080`, or `audio`.
    pub key: String,
    pub label: String,
    pub height: Option<u32>,
    pub available: bool,
    pub estimated_size: Option<u64>,
    pub size_is_estimate: bool,
    pub hdr: bool,
    pub fps: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubtitleTrack {
    /// Language code as reported by the source (e.g. `en`, `en-US`, `a.en`).
    pub language: String,
    pub name: Option<String>,
    pub formats: Vec<String>,
    pub automatic: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    #[default]
    Video,
    Audio,
    /// A plain downloadable file.
    File,
    Live,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MediaInfo {
    pub source_url: String,
    /// Stable identifier of the source platform (`youtube`, `vimeo`, `generic`, `direct`, …).
    pub platform_id: String,
    /// Display name of the platform.
    pub platform: String,
    pub kind: MediaKind,
    pub id: String,
    pub title: String,
    pub uploader: Option<String>,
    pub duration_seconds: Option<f64>,
    /// `YYYY-MM-DD` when known.
    pub upload_date: Option<String>,
    pub description: Option<String>,
    pub thumbnail_url: Option<String>,
    /// Local cached copy of the thumbnail, if one was fetched.
    pub thumbnail_path: Option<String>,
    pub webpage_url: Option<String>,
    pub max_height: Option<u32>,
    pub max_resolution_label: Option<String>,
    pub formats: Vec<MediaFormat>,
    pub qualities: Vec<QualityOption>,
    pub audio_languages: Vec<String>,
    pub subtitles: Vec<SubtitleTrack>,
    pub auto_captions: Vec<SubtitleTrack>,
    /// Exact size for direct files.
    pub file_size: Option<u64>,
    pub file_name: Option<String>,
    pub content_type: Option<String>,
    pub is_live: bool,
    /// Informational notes for the user interface (never errors).
    pub notes: Vec<String>,
}

/// Snaps near-standard heights (e.g. 1088) to their standard value.
pub fn normalize_height(height: u32) -> u32 {
    for &standard in STANDARD_HEIGHTS {
        if height > standard && height <= standard + 16 {
            return standard;
        }
    }
    height
}

pub fn resolution_label(height: u32) -> String {
    match height {
        4320 => "4320p (8K)".into(),
        2880 => "2880p (5K)".into(),
        2160 => "2160p (4K)".into(),
        1440 => "1440p (QHD)".into(),
        1080 => "1080p (Full HD)".into(),
        720 => "720p (HD)".into(),
        other => format!("{other}p"),
    }
}

pub fn max_height(formats: &[MediaFormat]) -> Option<u32> {
    formats
        .iter()
        .filter(|f| f.has_video() && f.selectable())
        .filter_map(|f| f.height.map(normalize_height))
        .max()
}

/// Best audio-only stream, optionally restricted to a language.
pub fn best_audio<'a>(formats: &'a [MediaFormat], language: Option<&str>) -> Option<&'a MediaFormat> {
    formats
        .iter()
        .filter(|f| f.kind == FormatKind::AudioOnly && f.selectable())
        .filter(|f| match language {
            Some(lang) => f
                .language
                .as_deref()
                .is_some_and(|l| language_matches(l, lang)),
            None => true,
        })
        .max_by_key(|f| f.rank())
}

/// Best video stream for a height (`None` = any height).
pub fn best_video<'a>(formats: &'a [MediaFormat], height: Option<u32>, codec: Option<&str>) -> Option<&'a MediaFormat> {
    formats
        .iter()
        .filter(|f| f.has_video() && f.selectable())
        .filter(|f| height.is_none_or(|h| f.height.map(normalize_height) == Some(h)))
        .filter(|f| match codec {
            Some(codec) => f.video_codec_family() == Some(codec),
            None => true,
        })
        .max_by_key(|f| f.rank())
}

pub fn language_matches(actual: &str, wanted: &str) -> bool {
    let actual = actual.to_ascii_lowercase();
    let wanted = wanted.to_ascii_lowercase();
    actual == wanted
        || actual.starts_with(&format!("{wanted}-"))
        || wanted.starts_with(&format!("{actual}-"))
        || actual.split('.').next() == Some(wanted.as_str())
}

pub fn audio_languages(formats: &[MediaFormat]) -> Vec<String> {
    let mut langs: Vec<String> = formats
        .iter()
        .filter(|f| f.kind == FormatKind::AudioOnly && f.selectable())
        .filter_map(|f| f.language.clone())
        .collect();
    langs.sort();
    langs.dedup();
    langs
}

fn combined_size(video: &MediaFormat, audio: Option<&MediaFormat>, duration: Option<f64>) -> Option<(u64, bool)> {
    if video.has_audio() {
        return video.size_estimate(duration);
    }
    let (video_size, video_est) = video.size_estimate(duration)?;
    match audio.and_then(|a| a.size_estimate(duration)) {
        Some((audio_size, audio_est)) => Some((video_size + audio_size, video_est || audio_est)),
        None => Some((video_size, true)),
    }
}

/// Builds the list of qualities that genuinely exist for these formats.
pub fn derive_qualities(formats: &[MediaFormat], duration: Option<f64>) -> Vec<QualityOption> {
    let mut by_height: BTreeMap<u32, Vec<&MediaFormat>> = BTreeMap::new();
    for format in formats.iter().filter(|f| f.has_video() && f.selectable()) {
        if let Some(height) = format.height.map(normalize_height) {
            by_height.entry(height).or_default().push(format);
        }
    }
    let audio = best_audio(formats, None);
    let mut out = Vec::new();

    let build = |group: &[&MediaFormat], key: String, label: String, height: Option<u32>| {
        let best = group.iter().copied().max_by_key(|f| f.rank());
        let (estimated_size, size_is_estimate) = best
            .and_then(|b| combined_size(b, audio, duration))
            .map(|(s, e)| (Some(s), e))
            .unwrap_or((None, false));
        QualityOption {
            key,
            label,
            height,
            available: best.is_some(),
            estimated_size,
            size_is_estimate,
            hdr: best.is_some_and(|b| b.dynamic_range.as_deref().is_some_and(|r| !r.eq_ignore_ascii_case("SDR"))),
            fps: best.and_then(|b| b.fps),
        }
    };

    if let Some((&top, group)) = by_height.iter().next_back() {
        out.push(build(
            group,
            "best".into(),
            format!("Best available ({})", resolution_label(top)),
            Some(top),
        ));
    }
    for (&height, group) in by_height.iter().rev() {
        out.push(build(group, height.to_string(), resolution_label(height), Some(height)));
    }
    // A source that reports one stream without a resolution (a plain media file) still
    // has a "best" option.
    if !out.iter().any(|option| option.key == "best") {
        if let Some(best) = formats
            .iter()
            .filter(|format| format.selectable() && format.kind != FormatKind::AudioOnly)
            .max_by_key(|format| format.rank())
        {
            let (size, estimate) = best.size_estimate(duration).map(|(s, e)| (Some(s), e)).unwrap_or((None, false));
            out.insert(
                0,
                QualityOption {
                    key: "best".into(),
                    label: "Best available".into(),
                    height: None,
                    available: true,
                    estimated_size: size,
                    size_is_estimate: estimate,
                    hdr: false,
                    fps: best.fps,
                },
            );
        }
    }
    match audio {
        Some(audio) => {
            let (size, estimate) = audio.size_estimate(duration).map(|(s, e)| (Some(s), e)).unwrap_or((None, false));
            out.push(QualityOption {
                key: "audio".into(),
                label: "Audio only".into(),
                height: None,
                available: true,
                estimated_size: size,
                size_is_estimate: estimate,
                hdr: false,
                fps: None,
            });
        }
        // No separate audio stream: audio can still be extracted from a stream that has one.
        None => {
            if let Some(source) = formats
                .iter()
                .filter(|format| format.selectable() && format.has_audio())
                .max_by_key(|format| format.rank())
            {
                let (size, estimate) = source.size_estimate(duration).map(|(s, e)| (Some(s), e)).unwrap_or((None, false));
                out.push(QualityOption {
                    key: "audio".into(),
                    label: "Audio only".into(),
                    height: None,
                    available: true,
                    estimated_size: size,
                    size_is_estimate: estimate,
                    hdr: false,
                    fps: None,
                });
            }
        }
    }
    out
}

/// Converts yt-dlp's `YYYYMMDD` upload date to `YYYY-MM-DD`.
pub fn format_upload_date(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    if digits.len() == 8 {
        Some(format!("{}-{}-{}", &digits[0..4], &digits[4..6], &digits[6..8]))
    } else if raw.contains('-') && raw.len() >= 10 {
        Some(raw[..10].to_string())
    } else {
        None
    }
}

/// Trims a description to `max_chars` characters on a word boundary.
pub fn truncate_description(text: &str, max_chars: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        return collapsed;
    }
    let mut out: String = collapsed.chars().take(max_chars).collect();
    if let Some(space) = out.rfind(' ') {
        out.truncate(space);
    }
    out.push('…');
    out
}

/// Formats a duration as `MM-SS` or `H-MM-SS` for file names.
pub fn duration_for_filename(seconds: Option<f64>) -> String {
    let Some(seconds) = seconds.filter(|s| *s >= 0.0) else {
        return String::new();
    };
    let total = seconds.round() as u64;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        format!("{h}-{m:02}-{s:02}")
    } else {
        format!("{m:02}-{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(id: &str, height: u32, vcodec: &str, tbr: f64, size: Option<u64>) -> MediaFormat {
        MediaFormat {
            format_id: id.into(),
            ext: "mp4".into(),
            kind: FormatKind::VideoOnly,
            width: Some(height * 16 / 9),
            height: Some(height),
            fps: Some(30.0),
            vcodec: Some(vcodec.into()),
            acodec: None,
            video_bitrate_kbps: Some(tbr),
            audio_bitrate_kbps: None,
            total_bitrate_kbps: Some(tbr),
            filesize: size,
            filesize_approx: None,
            language: None,
            note: None,
            protocol: Some("https".into()),
            dynamic_range: Some("SDR".into()),
            drm: false,
        }
    }

    fn audio(id: &str, abr: f64, size: Option<u64>, lang: Option<&str>) -> MediaFormat {
        MediaFormat {
            format_id: id.into(),
            ext: "m4a".into(),
            kind: FormatKind::AudioOnly,
            width: None,
            height: None,
            fps: None,
            vcodec: None,
            acodec: Some("mp4a.40.2".into()),
            video_bitrate_kbps: None,
            audio_bitrate_kbps: Some(abr),
            total_bitrate_kbps: Some(abr),
            filesize: size,
            filesize_approx: None,
            language: lang.map(str::to_string),
            note: None,
            protocol: Some("https".into()),
            dynamic_range: None,
            drm: false,
        }
    }

    #[test]
    fn derives_only_available_qualities() {
        let formats = vec![
            video("137", 1080, "avc1.640028", 4000.0, Some(50_000_000)),
            video("248", 1080, "vp9", 3000.0, Some(40_000_000)),
            video("136", 720, "avc1.4d401f", 2000.0, Some(25_000_000)),
            video("135", 480, "avc1.4d401e", 1000.0, None),
            audio("140", 128.0, Some(5_000_000), Some("en")),
        ];
        let qualities = derive_qualities(&formats, Some(100.0));
        let keys: Vec<&str> = qualities.iter().map(|q| q.key.as_str()).collect();
        assert_eq!(keys, vec!["best", "1080", "720", "480", "audio"]);
        assert_eq!(qualities[0].height, Some(1080));
        // VP9 (40 MB) is preferred over the higher-bitrate H.264 stream (50 MB).
        assert_eq!(qualities[0].estimated_size, Some(45_000_000));
        assert!(!qualities[0].size_is_estimate);
        assert_eq!(qualities[1].label, "1080p (Full HD)");
        // 480p has no size but a bitrate: estimated from bitrate × duration.
        assert!(qualities[3].size_is_estimate);
        assert!(qualities[3].estimated_size.unwrap() > 10_000_000);
        assert_eq!(qualities[4].estimated_size, Some(5_000_000));
    }

    #[test]
    fn a_single_stream_without_resolution_still_offers_best_and_audio() {
        let mut single = video("0", 1080, "avc1", 1500.0, Some(20_000_000));
        single.height = None;
        single.width = None;
        single.kind = FormatKind::Video;
        single.acodec = Some("mp4a.40.2".into());
        let qualities = derive_qualities(&[single], Some(100.0));
        let keys: Vec<&str> = qualities.iter().map(|quality| quality.key.as_str()).collect();
        assert_eq!(keys, vec!["best", "audio"]);
        assert_eq!(qualities[0].estimated_size, Some(20_000_000));
        assert!(qualities[0].height.is_none());
    }

    #[test]
    fn prefers_efficient_codecs_over_raw_bitrate() {
        // A bulky 4K H.264 stream next to a compact 8K AV1 stream.
        let mut bulky = video("h264-4k", 2160, "avc1.640033", 45_000.0, None);
        bulky.fps = Some(30.0);
        let mut compact = video("av1-8k", 4320, "av01.0.12M.08", 24_000.0, None);
        compact.fps = Some(30.0);
        assert!(compact.video_rank() > bulky.video_rank());
        assert_eq!(best_video(&[bulky.clone(), compact.clone()], Some(2160), None).unwrap().format_id, "h264-4k");
        assert_eq!(best_video(&[bulky, compact], None, None).unwrap().format_id, "av1-8k");
    }

    #[test]
    fn drm_formats_are_never_offered() {
        let mut protected = video("drm", 2160, "avc1", 20000.0, Some(1));
        protected.drm = true;
        let formats = vec![protected, video("137", 1080, "avc1", 4000.0, Some(10))];
        assert_eq!(max_height(&formats), Some(1080));
        let keys: Vec<String> = derive_qualities(&formats, None).into_iter().map(|q| q.key).collect();
        assert!(!keys.contains(&"2160".to_string()));
        assert!(best_video(&formats, Some(2160), None).is_none());
    }

    #[test]
    fn snaps_near_standard_heights() {
        assert_eq!(normalize_height(1088), 1080);
        assert_eq!(normalize_height(1080), 1080);
        assert_eq!(normalize_height(540), 540);
        assert_eq!(normalize_height(4320), 4320);
    }

    #[test]
    fn picks_best_streams() {
        let formats = vec![
            video("a", 1080, "avc1", 4000.0, None),
            video("b", 1080, "vp9", 4500.0, None),
            audio("x", 96.0, None, Some("en")),
            audio("y", 160.0, None, Some("en-US")),
            audio("z", 128.0, None, Some("fr")),
        ];
        assert_eq!(best_video(&formats, Some(1080), None).unwrap().format_id, "b");
        assert_eq!(best_video(&formats, Some(1080), Some("avc")).unwrap().format_id, "a");
        assert_eq!(best_audio(&formats, None).unwrap().format_id, "y");
        assert_eq!(best_audio(&formats, Some("fr")).unwrap().format_id, "z");
        assert_eq!(best_audio(&formats, Some("en")).unwrap().format_id, "y");
        assert_eq!(audio_languages(&formats), vec!["en", "en-US", "fr"]);
    }

    #[test]
    fn helpers() {
        assert_eq!(format_upload_date("20240131").as_deref(), Some("2024-01-31"));
        assert_eq!(format_upload_date("2024-01-31T10:00:00Z").as_deref(), Some("2024-01-31"));
        assert_eq!(format_upload_date("unknown"), None);
        assert_eq!(truncate_description("a  b\nc", 10), "a b c");
        assert_eq!(truncate_description("one two three four", 10), "one two…");
        assert_eq!(duration_for_filename(Some(75.0)), "01-15");
        assert_eq!(duration_for_filename(Some(3725.0)), "1-02-05");
        assert_eq!(duration_for_filename(None), "");
        assert_eq!(codec_family(Some("avc1.640028")), Some("avc"));
        assert_eq!(codec_family(Some("vp09.00.40.08")), Some("vp9"));
        assert_eq!(codec_family(Some("av01.0.09M.08")), Some("av1"));
        assert_eq!(codec_family(Some("none")), None);
    }

    #[test]
    fn classifies_audio_codecs() {
        assert_eq!(classify_audio_codec(Some("mp4a.40.2")), AudioCodec::Aac);
        assert_eq!(classify_audio_codec(Some("opus")), AudioCodec::Opus);
        assert_eq!(classify_audio_codec(Some("vorbis")), AudioCodec::Vorbis);
        assert_eq!(classify_audio_codec(Some("mp3")), AudioCodec::Mp3);
        assert_eq!(classify_audio_codec(Some("flac")), AudioCodec::Flac);
        assert_eq!(classify_audio_codec(Some("pcm_s16le")), AudioCodec::Pcm);
        assert_eq!(classify_audio_codec(Some("ac-3")), AudioCodec::Ac3);
        assert_eq!(classify_audio_codec(Some("none")), AudioCodec::Unknown);
        assert_eq!(classify_audio_codec(None), AudioCodec::Unknown);
    }
}
