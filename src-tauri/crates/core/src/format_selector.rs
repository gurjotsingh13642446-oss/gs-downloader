//! Turns the user's quality choice into a concrete yt-dlp format selector.
//!
//! The selector is always built from the formats the source actually reported. A
//! resolution that does not exist is never offered, protected (DRM) formats can never
//! be selected, and containers that cannot hold the chosen streams fall back to MKV
//! (or an explicit re-encode when the user allowed one) instead of silently changing
//! the video.

use crate::error::{AppError, AppResult, ErrorCode};
use crate::media_metadata::{
    best_audio, best_video, normalize_height, AudioCodec, MediaFormat, MediaInfo, MediaKind,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SelectionMode {
    #[default]
    Best,
    /// A specific vertical resolution, e.g. 1080.
    Resolution,
    AudioOnly,
    /// An explicit format id from the source.
    Format,
    /// A plain file fetched by the direct download engine.
    OriginalFile,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FormatSelection {
    pub mode: SelectionMode,
    pub height: Option<u32>,
    pub format_id: Option<String>,
    /// `auto` | `mp4` | `mkv` | `webm`
    pub container: String,
    /// `auto` | `avc` | `vp9` | `av1` | `hevc`
    pub video_codec: String,
    /// `original` | `mp3` | `m4a` | `wav` | `flac`
    pub audio_format: String,
    /// 0 = best available.
    pub audio_bitrate_kbps: u32,
    pub audio_language: Option<String>,
    /// Allow a re-encode when the chosen container cannot hold the streams as they are.
    pub allow_reencode: bool,
}

impl Default for FormatSelection {
    fn default() -> Self {
        Self {
            mode: SelectionMode::Best,
            height: None,
            format_id: None,
            container: "auto".into(),
            video_codec: "auto".into(),
            audio_format: "original".into(),
            audio_bitrate_kbps: 0,
            audio_language: None,
            allow_reencode: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdvancedOptions {
    pub embed_thumbnail: bool,
    pub embed_metadata: bool,
    pub embed_subtitles: bool,
    /// Also save subtitle files next to the video.
    pub write_subtitles: bool,
    pub subtitle_languages: Vec<String>,
    /// `srt`, `vtt`, `ass`, `ssa` or `None` for the source's own format.
    pub subtitle_format: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AudioExtraction {
    pub format: String,
    /// yt-dlp `--audio-quality` value, or `None` when it does not apply.
    pub quality: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ResolvedFormat {
    /// yt-dlp `-f` selector. Empty for direct files.
    pub selector: String,
    /// `--merge-output-format` for separate video + audio streams.
    pub merge_container: Option<String>,
    /// `--remux-video` for a single stream that already contains audio.
    pub remux_container: Option<String>,
    /// `--recode-video`, only when the user allowed re-encoding.
    pub recode_container: Option<String>,
    pub audio_extraction: Option<AudioExtraction>,
    pub label: String,
    /// Extension the finished file is expected to have.
    pub extension: String,
    pub estimated_size: Option<u64>,
    pub size_is_estimate: bool,
    pub needs_merge: bool,
    pub video_format_id: Option<String>,
    pub audio_format_id: Option<String>,
    pub expected_video_size: Option<u64>,
    pub expected_audio_size: Option<u64>,
    pub resolution: Option<u32>,
    pub warnings: Vec<String>,
    /// False when the source did not identify its streams (a plain file with an unknown
    /// type). Post-processing such as metadata embedding cannot be applied to it.
    pub source_recognised: bool,
}

fn codec_prefixes(family: &str) -> &'static [&'static str] {
    match family {
        "avc" => &["avc1", "h264"],
        "vp9" => &["vp09", "vp9"],
        "av1" => &["av01"],
        "hevc" => &["hev1", "hvc1", "hevc"],
        _ => &[],
    }
}

fn codec_display(family: Option<&str>) -> &'static str {
    match family {
        Some("avc") => "H.264",
        Some("vp9") => "VP9",
        Some("av1") => "AV1",
        Some("hevc") => "HEVC",
        Some("vp8") => "VP8",
        _ => "",
    }
}

fn container_holds_video(container: &str, family: Option<&str>) -> bool {
    match container {
        "mp4" => matches!(family, Some("avc" | "hevc" | "av1")),
        "webm" => matches!(family, Some("vp8" | "vp9" | "av1")),
        _ => true,
    }
}

fn container_holds_audio(container: &str, codec: AudioCodec) -> bool {
    match container {
        "mp4" => matches!(codec, AudioCodec::Aac | AudioCodec::Mp3 | AudioCodec::Ac3 | AudioCodec::Alac),
        "webm" => matches!(codec, AudioCodec::Opus | AudioCodec::Vorbis),
        _ => true,
    }
}

fn audio_selector(language: Option<&str>) -> String {
    match language {
        Some(lang) if is_safe_language_tag(lang) => format!("ba[language={lang}]/ba"),
        _ => "ba".to_string(),
    }
}

/// Language tags are interpolated into a yt-dlp format selector, so only the characters
/// a real tag can contain are accepted.
fn is_safe_language_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= 16
        && tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && tag.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
}

fn extraction_for(sel: &FormatSelection) -> Option<AudioExtraction> {
    let format = sel.audio_format.as_str();
    if format == "original" || format.is_empty() {
        return None;
    }
    let quality = match format {
        "mp3" => Some(if sel.audio_bitrate_kbps > 0 {
            format!("{}K", sel.audio_bitrate_kbps)
        } else {
            "0".to_string() // V0 variable bitrate
        }),
        "m4a" => Some(if sel.audio_bitrate_kbps > 0 {
            format!("{}K", sel.audio_bitrate_kbps)
        } else {
            "5".to_string()
        }),
        // Lossless containers ignore the quality setting.
        _ => None,
    };
    Some(AudioExtraction {
        format: format.to_string(),
        quality,
    })
}

fn audio_size_estimate(sel: &FormatSelection, duration: Option<f64>, source_size: Option<u64>) -> Option<u64> {
    let extraction = extraction_for(sel)?;
    if extraction.format == "original" {
        return source_size;
    }
    let seconds = duration.filter(|d| *d > 0.0)?;
    let kbps = if sel.audio_bitrate_kbps > 0 {
        sel.audio_bitrate_kbps as f64
    } else {
        match extraction.format.as_str() {
            "mp3" => 245.0,
            "m4a" => 192.0,
            "wav" => 1411.0,
            "flac" => 900.0,
            _ => return None,
        }
    };
    Some((kbps * 1000.0 / 8.0 * seconds) as u64)
}

/// Builds the download plan for a selection against real metadata.
pub fn resolve_selection(info: &MediaInfo, sel: &FormatSelection) -> AppResult<ResolvedFormat> {
    if sel.mode == SelectionMode::OriginalFile {
        if info.kind != MediaKind::File {
            return Err(AppError::new(ErrorCode::InvalidSetting, "This source is not a direct file."));
        }
        let extension = info
            .file_name
            .as_deref()
            .and_then(|n| n.rsplit_once('.').map(|(_, ext)| ext.to_string()))
            .unwrap_or_default();
        return Ok(ResolvedFormat {
            selector: String::new(),
            merge_container: None,
            remux_container: None,
            recode_container: None,
            audio_extraction: None,
            label: "Original file".into(),
            extension,
            estimated_size: info.file_size,
            size_is_estimate: false,
            needs_merge: false,
            video_format_id: None,
            audio_format_id: None,
            expected_video_size: info.file_size,
            expected_audio_size: None,
            resolution: None,
            warnings: Vec::new(),
            source_recognised: true,
        });
    }

    let selectable: Vec<&MediaFormat> = info.formats.iter().filter(|f| f.selectable()).collect();
    if selectable.is_empty() {
        return Err(AppError::new(
            ErrorCode::MediaUnavailable,
            "No downloadable formats were found for this media.",
        )
        .with_suggestion("The source may be protected or may not offer downloadable streams."));
    }
    let codec_pref = (sel.video_codec != "auto").then_some(sel.video_codec.as_str());

    // ---- explicit format id --------------------------------------------------------
    if sel.mode == SelectionMode::Format {
        let id = sel
            .format_id
            .as_deref()
            .ok_or_else(|| AppError::new(ErrorCode::InvalidSetting, "No format was selected."))?;
        let format = info
            .formats
            .iter()
            .find(|f| f.format_id == id)
            .ok_or_else(|| AppError::new(ErrorCode::MediaUnavailable, "The selected format is no longer available."))?;
        if !format.selectable() {
            return Err(AppError::new(
                ErrorCode::MediaUnavailable,
                "The selected format is protected and cannot be downloaded.",
            ));
        }
        if !format.has_video() {
            return resolve_audio(info, sel, Some(format));
        }
        let audio = if format.has_audio() {
            None
        } else {
            best_audio(&info.formats, sel.audio_language.as_deref())
        };
        let needs_merge = !format.has_audio();
        let selector = if !needs_merge {
            id.to_string()
        } else {
            match audio {
                // Download exactly the streams whose sizes are shown, then fall back.
                Some(audio) => format!("{id}+{}/{id}+ba/{id}", audio.format_id),
                None => format!("{id}+ba/{id}"),
            }
        };
        return finish_video(info, sel, format, audio, selector, needs_merge, false);
    }

    // ---- audio only ----------------------------------------------------------------
    if sel.mode == SelectionMode::AudioOnly {
        return resolve_audio(info, sel, None);
    }

    // ---- best or a resolution ------------------------------------------------------
    let (video, target_height) = match sel.mode {
        SelectionMode::Resolution => {
            let wanted = sel
                .height
                .map(normalize_height)
                .ok_or_else(|| AppError::new(ErrorCode::InvalidSetting, "No resolution was selected."))?;
            let exact = best_video(&info.formats, Some(wanted), codec_pref)
                .or_else(|| best_video(&info.formats, Some(wanted), None));
            match exact {
                Some(video) => (video, wanted),
                None => {
                    // The source no longer lists that exact height: use the best below it.
                    let below = info
                        .formats
                        .iter()
                        .filter(|f| f.has_video() && f.selectable())
                        .filter_map(|f| f.height.map(normalize_height))
                        .filter(|h| *h < wanted)
                        .max();
                    let height = below.ok_or_else(|| {
                        AppError::new(
                            ErrorCode::MediaUnavailable,
                            format!("No video stream at {wanted}p or below is available."),
                        )
                    })?;
                    let video = best_video(&info.formats, Some(height), None).expect("height was derived from a format");
                    (video, height)
                }
            }
        }
        _ => {
            let video = best_video(&info.formats, None, codec_pref)
                .or_else(|| best_video(&info.formats, None, None))
                // A source that reports a single stream without codec details (a plain
                // media file) is still downloadable as-is.
                .or_else(|| info.formats.iter().find(|f| f.kind == crate::media_metadata::FormatKind::Unknown && f.selectable()))
                .ok_or_else(|| {
                    AppError::new(ErrorCode::MediaUnavailable, "No downloadable video stream was found.")
                        .with_suggestion("If this is an audio-only source, choose “Audio only”.")
                })?;
            (video, video.height.map(normalize_height).unwrap_or(0))
        }
    };

    let audio = if video.has_audio() {
        None
    } else {
        best_audio(&info.formats, sel.audio_language.as_deref())
    };
    let needs_merge = !video.has_audio();
    let ba = audio_selector(sel.audio_language.as_deref());

    // The first choice is the exact pair of streams the plan was built from, so the
    // size shown in the interface is the size that is downloaded. The generic
    // selectors that follow only apply if those streams have disappeared.
    let mut selector_parts: Vec<String> = Vec::new();
    if needs_merge {
        match audio {
            Some(audio) => selector_parts.push(format!("{}+{}", video.format_id, audio.format_id)),
            None => selector_parts.push(format!("{}+ba", video.format_id)),
        }
    } else {
        selector_parts.push(video.format_id.clone());
    }
    let is_best = sel.mode == SelectionMode::Best;
    let push_video = |parts: &mut Vec<String>, height_filter: Option<&str>, codec: Option<&str>| {
        let mut filters = String::new();
        if let Some(h) = height_filter {
            filters.push_str(&format!("[height{h}]"));
        }
        if let Some(prefix) = codec {
            filters.push_str(&format!("[vcodec^={prefix}]"));
        }
        parts.push(format!("bv*{filters}+{ba}"));
        parts.push(format!("b{filters}"));
    };

    if is_best {
        for prefix in codec_pref.map(codec_prefixes).unwrap_or(&[]) {
            push_video(&mut selector_parts, None, Some(prefix));
        }
        push_video(&mut selector_parts, None, None);
    } else {
        let exact = format!("={target_height}");
        let at_most = format!("<={target_height}");
        for prefix in codec_pref.map(codec_prefixes).unwrap_or(&[]) {
            push_video(&mut selector_parts, Some(&exact), Some(prefix));
        }
        push_video(&mut selector_parts, Some(&exact), None);
        push_video(&mut selector_parts, Some(&at_most), None);
    }
    // Last resort so a source that only lists combined streams still downloads.
    selector_parts.push("bv*+ba/b".to_string());

    finish_video(info, sel, video, audio, selector_parts.join("/"), needs_merge, is_best)
}

fn finish_video(
    info: &MediaInfo,
    sel: &FormatSelection,
    video: &MediaFormat,
    audio: Option<&MediaFormat>,
    selector: String,
    needs_merge: bool,
    is_best: bool,
) -> AppResult<ResolvedFormat> {
    let duration = info.duration_seconds;
    let mut warnings = Vec::new();
    let video_family = video.video_codec_family();
    let audio_codec = audio.map(|a| a.audio_codec()).unwrap_or(AudioCodec::Unknown);

    let (expected_video_size, video_est) = video
        .size_estimate(duration)
        .map(|(s, e)| (Some(s), e))
        .unwrap_or((None, false));
    let (expected_audio_size, audio_est) = audio
        .and_then(|a| a.size_estimate(duration))
        .map(|(s, e)| (Some(s), e))
        .unwrap_or((None, false));
    let estimated_size = match (expected_video_size, expected_audio_size) {
        (Some(v), Some(a)) => Some(v + a),
        (Some(v), None) if !needs_merge => Some(v),
        _ => None,
    };

    let mut merge_container = None;
    let mut remux_container = None;
    let mut recode_container = None;
    let mut extension = if needs_merge { "mp4".to_string() } else { video.ext.clone() };

    if sel.container != "auto" && !sel.container.is_empty() {
        let container = sel.container.as_str();
        let video_ok = container_holds_video(container, video_family);
        // When the audio stream is not known yet, yt-dlp decides (and falls back to MKV
        // itself if the container cannot hold it).
        let audio_ok = audio.is_none() || container_holds_audio(container, audio_codec);
        if video_ok && audio_ok {
            extension = container.to_string();
            if needs_merge {
                merge_container = Some(container.to_string());
            } else if video.ext != container {
                remux_container = Some(container.to_string());
            }
        } else if sel.allow_reencode {
            recode_container = Some(container.to_string());
            extension = container.to_string();
            warnings.push(format!(
                "The video will be re-encoded to {}. Encoder quality settings are chosen automatically.",
                container.to_uppercase()
            ));
        } else {
            extension = "mkv".to_string();
            if needs_merge {
                merge_container = Some("mkv".to_string());
            } else if video.ext != "mkv" {
                remux_container = Some("mkv".to_string());
            }
            warnings.push(format!(
                "{} cannot store the selected streams without re-encoding. MKV will be used instead.",
                container.to_uppercase()
            ));
        }
    }

    let resolution = video.height.map(normalize_height);
    let mut label_parts = Vec::new();
    if is_best {
        label_parts.push(match resolution {
            Some(h) if h > 0 => format!("Best available ({h}p)"),
            _ => "Best available".to_string(),
        });
    } else if let Some(h) = resolution {
        label_parts.push(format!("{h}p"));
    }
    // yt-dlp reports "unknown_video" when a server sends no usable content type.
    let extension_label = if !needs_merge && video.ext.starts_with("unknown") {
        "original format".to_string()
    } else {
        extension.to_uppercase()
    };
    label_parts.push(extension_label);
    let codec = codec_display(video_family);
    if !codec.is_empty() {
        label_parts.push(codec.to_string());
    }

    Ok(ResolvedFormat {
        selector,
        merge_container,
        remux_container,
        recode_container,
        audio_extraction: None,
        label: label_parts.join(" · "),
        extension,
        estimated_size,
        size_is_estimate: video_est || audio_est || estimated_size.is_none(),
        needs_merge,
        video_format_id: Some(video.format_id.clone()),
        audio_format_id: audio.map(|a| a.format_id.clone()),
        expected_video_size,
        expected_audio_size,
        resolution,
        warnings,
        source_recognised: video.kind != crate::media_metadata::FormatKind::Unknown,
    })
}

fn resolve_audio(info: &MediaInfo, sel: &FormatSelection, explicit: Option<&MediaFormat>) -> AppResult<ResolvedFormat> {
    let duration = info.duration_seconds;
    let mut warnings = Vec::new();
    let source = explicit.or_else(|| best_audio(&info.formats, sel.audio_language.as_deref()));
    let selector = match explicit {
        Some(format) => format.format_id.clone(),
        None => match source {
            Some(format) => format!("{}/ba/b", format.format_id),
            None => format!("{}/b", audio_selector(sel.audio_language.as_deref())),
        },
    };

    // A stream the extractor could not identify has no separate audio to extract, and
    // FFmpeg-based extraction would fail on it: download the original file instead.
    let unrecognised = source.is_some_and(|format| format.kind == crate::media_metadata::FormatKind::Unknown);
    if unrecognised {
        warnings.push(
            "This source does not expose a separate audio stream, so the file is downloaded as it is.".to_string(),
        );
    }
    let extraction = if unrecognised { None } else { extraction_for(sel) };
    let source_size = source.and_then(|f| f.size_estimate(duration)).map(|(s, _)| s);
    let extension = match &extraction {
        Some(e) => e.format.clone(),
        None => source.map(|f| f.ext.clone()).unwrap_or_else(|| "m4a".to_string()),
    };

    if let Some(e) = &extraction {
        if matches!(e.format.as_str(), "wav" | "flac") {
            let lossless_source = source
                .map(|f| matches!(f.audio_codec(), AudioCodec::Flac | AudioCodec::Pcm))
                .unwrap_or(false);
            if !lossless_source {
                warnings.push(format!(
                    "The source audio is compressed. Converting it to {} makes the file larger but does not improve quality.",
                    e.format.to_uppercase()
                ));
            }
        }
    }

    let estimated_size = if extraction.is_some() {
        audio_size_estimate(sel, duration, source_size)
    } else {
        source_size
    };
    let size_is_estimate = extraction.is_some() || source_size.is_none();
    let mut label = if unrecognised {
        "Original file".to_string()
    } else {
        match &extraction {
        Some(e) => {
            let bitrate = if sel.audio_bitrate_kbps > 0 {
                format!(" ({} kbps)", sel.audio_bitrate_kbps)
            } else if e.format == "mp3" {
                " (V0)".to_string()
            } else {
                String::new()
            };
            format!("Audio only · {}{}", e.format.to_uppercase(), bitrate)
        }
        None => format!("Audio only · {}", extension.to_uppercase()),
        }
    };
    if let Some(lang) = sel.audio_language.as_deref().filter(|l| !l.is_empty()) {
        label.push_str(&format!(" · {lang}"));
    }

    Ok(ResolvedFormat {
        selector,
        merge_container: None,
        remux_container: None,
        recode_container: None,
        audio_extraction: extraction,
        label,
        extension,
        estimated_size,
        size_is_estimate,
        needs_merge: false,
        video_format_id: None,
        audio_format_id: source.map(|f| f.format_id.clone()),
        expected_video_size: None,
        expected_audio_size: source_size,
        resolution: None,
        warnings,
        source_recognised: !unrecognised,
    })
}

/// Builds a selection from the user's default settings.
pub fn selection_from_defaults(quality: &str, video_format: &str, audio_format: &str, codec: &str) -> FormatSelection {
    let mut selection = FormatSelection {
        container: video_format.to_string(),
        video_codec: codec.to_string(),
        audio_format: if quality == "audio" { audio_format.to_string() } else { "original".into() },
        ..Default::default()
    };
    if quality == "audio" {
        selection.mode = SelectionMode::AudioOnly;
    } else if let Ok(height) = quality.parse::<u32>() {
        selection.mode = SelectionMode::Resolution;
        selection.height = Some(height);
    }
    selection
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media_metadata::{derive_qualities, FormatKind};

    fn video(id: &str, height: u32, vcodec: &str, tbr: f64, size: Option<u64>) -> MediaFormat {
        MediaFormat {
            format_id: id.into(),
            ext: "mp4".into(),
            kind: FormatKind::VideoOnly,
            width: None,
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
            protocol: None,
            dynamic_range: Some("SDR".into()),
            drm: false,
        }
    }

    fn progressive(id: &str, height: u32, vcodec: &str, acodec: &str) -> MediaFormat {
        MediaFormat {
            kind: FormatKind::Video,
            acodec: Some(acodec.into()),
            ..video(id, height, vcodec, 1500.0, Some(20_000_000))
        }
    }

    fn audio(id: &str, acodec: &str, abr: f64, size: Option<u64>, lang: Option<&str>) -> MediaFormat {
        MediaFormat {
            format_id: id.into(),
            ext: "m4a".into(),
            kind: FormatKind::AudioOnly,
            width: None,
            height: None,
            fps: None,
            vcodec: None,
            acodec: Some(acodec.into()),
            video_bitrate_kbps: None,
            audio_bitrate_kbps: Some(abr),
            total_bitrate_kbps: Some(abr),
            filesize: size,
            filesize_approx: None,
            language: lang.map(str::to_string),
            note: None,
            protocol: None,
            dynamic_range: None,
            drm: false,
        }
    }

    fn info(formats: Vec<MediaFormat>) -> MediaInfo {
        let mut info = MediaInfo {
            kind: MediaKind::Video,
            duration_seconds: Some(100.0),
            ..Default::default()
        };
        info.qualities = derive_qualities(&formats, info.duration_seconds);
        info.formats = formats;
        info
    }

    #[test]
    fn best_prefers_merging_best_video_and_audio() {
        let info = info(vec![
            video("137", 1080, "avc1.640028", 4000.0, Some(50_000_000)),
            video("248", 1080, "vp09.00.40.08", 4500.0, Some(45_000_000)),
            audio("140", "mp4a.40.2", 128.0, Some(5_000_000), Some("en")),
        ]);
        let resolved = resolve_selection(&info, &FormatSelection::default()).unwrap();
        assert_eq!(resolved.selector, "248+140/bv*+ba/b/bv*+ba/b");
        assert!(resolved.needs_merge);
        assert_eq!(resolved.video_format_id.as_deref(), Some("248"));
        assert_eq!(resolved.audio_format_id.as_deref(), Some("140"));
        assert_eq!(resolved.estimated_size, Some(50_000_000));
        assert_eq!(resolved.extension, "mp4");
        assert_eq!(resolved.resolution, Some(1080));
        assert!(resolved.label.contains("Best available (1080p)"));
    }

    #[test]
    fn best_with_codec_preference_tries_preferred_first() {
        let info = info(vec![
            video("137", 1080, "avc1.640028", 4000.0, None),
            video("248", 1080, "vp09.00.40.08", 4500.0, None),
            audio("140", "mp4a.40.2", 128.0, None, None),
        ]);
        let sel = FormatSelection {
            video_codec: "avc".into(),
            ..Default::default()
        };
        let resolved = resolve_selection(&info, &sel).unwrap();
        assert!(resolved.selector.starts_with("137+140/bv*[vcodec^=avc1]+ba/"));
        assert_eq!(resolved.video_format_id.as_deref(), Some("137"));
        assert_eq!(resolved.label, "Best available (1080p) · MP4 · H.264");
    }

    #[test]
    fn resolution_uses_exact_height_then_falls_back_downward() {
        let info = info(vec![
            video("137", 1080, "avc1", 4000.0, None),
            video("136", 720, "avc1", 2000.0, None),
            audio("140", "mp4a.40.2", 128.0, None, None),
        ]);
        let sel = FormatSelection {
            mode: SelectionMode::Resolution,
            height: Some(720),
            ..Default::default()
        };
        let resolved = resolve_selection(&info, &sel).unwrap();
        assert!(resolved.selector.starts_with("136+140/bv*[height=720]+ba/"));
        assert_eq!(resolved.video_format_id.as_deref(), Some("136"));
        assert_eq!(resolved.resolution, Some(720));

        // 1440p is not available: the best stream below it is used, never a fake 1440p.
        let sel = FormatSelection {
            mode: SelectionMode::Resolution,
            height: Some(1440),
            ..Default::default()
        };
        let resolved = resolve_selection(&info, &sel).unwrap();
        assert_eq!(resolved.resolution, Some(1080));
        assert_eq!(resolved.video_format_id.as_deref(), Some("137"));
    }

    #[test]
    fn resolution_rejects_sources_without_video() {
        let info = info(vec![audio("140", "mp4a.40.2", 128.0, None, None)]);
        let sel = FormatSelection {
            mode: SelectionMode::Resolution,
            height: Some(720),
            ..Default::default()
        };
        let err = resolve_selection(&info, &sel).unwrap_err();
        assert_eq!(err.code, ErrorCode::MediaUnavailable);
    }

    #[test]
    fn audio_only_conversion_estimates_size() {
        let info = info(vec![
            video("137", 1080, "avc1", 4000.0, None),
            audio("140", "mp4a.40.2", 128.0, Some(1_600_000), None),
        ]);
        let sel = FormatSelection {
            mode: SelectionMode::AudioOnly,
            audio_format: "mp3".into(),
            audio_bitrate_kbps: 192,
            ..Default::default()
        };
        let resolved = resolve_selection(&info, &sel).unwrap();
        assert_eq!(resolved.selector, "140/ba/b");
        assert_eq!(resolved.audio_extraction.as_ref().unwrap().format, "mp3");
        assert_eq!(resolved.audio_extraction.as_ref().unwrap().quality.as_deref(), Some("192K"));
        assert_eq!(resolved.extension, "mp3");
        assert_eq!(resolved.estimated_size, Some(2_400_000));
        assert!(resolved.size_is_estimate);
        assert_eq!(resolved.label, "Audio only · MP3 (192 kbps)");
    }

    #[test]
    fn audio_only_original_keeps_source_format_and_size() {
        let info = info(vec![audio("251", "opus", 160.0, Some(2_000_000), Some("en"))]);
        let sel = FormatSelection {
            mode: SelectionMode::AudioOnly,
            audio_language: Some("en".into()),
            ..Default::default()
        };
        let resolved = resolve_selection(&info, &sel).unwrap();
        assert_eq!(resolved.selector, "251/ba/b");
        assert!(resolved.audio_extraction.is_none());
        assert_eq!(resolved.extension, "m4a");
        assert_eq!(resolved.estimated_size, Some(2_000_000));
        assert!(!resolved.size_is_estimate);
    }

    #[test]
    fn lossless_targets_warn_about_lossy_sources() {
        let info = info(vec![audio("140", "mp4a.40.2", 128.0, None, None)]);
        let sel = FormatSelection {
            mode: SelectionMode::AudioOnly,
            audio_format: "flac".into(),
            ..Default::default()
        };
        let resolved = resolve_selection(&info, &sel).unwrap();
        assert_eq!(resolved.warnings.len(), 1);
        assert!(resolved.warnings[0].contains("does not improve quality"));
        assert!(resolved.audio_extraction.unwrap().quality.is_none());
    }

    #[test]
    fn language_tags_cannot_inject_selector_syntax() {
        let info = info(vec![audio("140", "mp4a.40.2", 128.0, None, Some("en"))]);
        let sel = FormatSelection {
            mode: SelectionMode::AudioOnly,
            audio_language: Some("en]/b[height=99999".into()),
            ..Default::default()
        };
        let resolved = resolve_selection(&info, &sel).unwrap();
        assert_eq!(resolved.selector, "ba/b");
    }

    #[test]
    fn webm_container_falls_back_to_mkv_unless_reencode_is_allowed() {
        let info = info(vec![
            video("137", 1080, "avc1.640028", 4000.0, None),
            audio("140", "mp4a.40.2", 128.0, None, None),
        ]);
        let sel = FormatSelection {
            container: "webm".into(),
            ..Default::default()
        };
        let resolved = resolve_selection(&info, &sel).unwrap();
        assert_eq!(resolved.merge_container.as_deref(), Some("mkv"));
        assert_eq!(resolved.extension, "mkv");
        assert!(resolved.warnings[0].contains("WEBM cannot store"));

        let sel = FormatSelection {
            allow_reencode: true,
            ..sel
        };
        let resolved = resolve_selection(&info, &sel).unwrap();
        assert_eq!(resolved.recode_container.as_deref(), Some("webm"));
        assert!(resolved.warnings[0].contains("re-encoded"));
    }

    #[test]
    fn webm_container_is_used_when_streams_fit() {
        let info = info(vec![
            video("248", 1080, "vp09.00.40.08", 4000.0, None),
            audio("251", "opus", 160.0, None, None),
        ]);
        let sel = FormatSelection {
            container: "webm".into(),
            ..Default::default()
        };
        let resolved = resolve_selection(&info, &sel).unwrap();
        assert_eq!(resolved.merge_container.as_deref(), Some("webm"));
        assert_eq!(resolved.extension, "webm");
        assert!(resolved.warnings.is_empty());
    }

    #[test]
    fn progressive_stream_is_remuxed_not_merged() {
        let info = info(vec![progressive("18", 360, "avc1.42001E", "mp4a.40.2")]);
        let sel = FormatSelection {
            container: "mkv".into(),
            ..Default::default()
        };
        let resolved = resolve_selection(&info, &sel).unwrap();
        assert!(!resolved.needs_merge);
        assert!(resolved.merge_container.is_none());
        assert_eq!(resolved.remux_container.as_deref(), Some("mkv"));
        assert_eq!(resolved.estimated_size, Some(20_000_000));
    }

    #[test]
    fn explicit_format_selection() {
        let info = info(vec![
            video("137", 1080, "avc1", 4000.0, None),
            audio("140", "mp4a.40.2", 128.0, None, None),
            audio("251", "opus", 160.0, None, None),
        ]);
        let sel = FormatSelection {
            mode: SelectionMode::Format,
            format_id: Some("137".into()),
            ..Default::default()
        };
        let resolved = resolve_selection(&info, &sel).unwrap();
        // The higher-bitrate Opus stream (251) is the audio that is paired with 137.
        assert_eq!(resolved.selector, "137+251/137+ba/137");

        let sel = FormatSelection {
            mode: SelectionMode::Format,
            format_id: Some("251".into()),
            ..Default::default()
        };
        let resolved = resolve_selection(&info, &sel).unwrap();
        assert_eq!(resolved.selector, "251");
        assert_eq!(resolved.extension, "m4a");

        let sel = FormatSelection {
            mode: SelectionMode::Format,
            format_id: Some("missing".into()),
            ..Default::default()
        };
        assert_eq!(resolve_selection(&info, &sel).unwrap_err().code, ErrorCode::MediaUnavailable);
    }

    #[test]
    fn drm_formats_cannot_be_selected() {
        let mut protected = video("drm", 1080, "avc1", 4000.0, None);
        protected.drm = true;
        let info = info(vec![protected, audio("140", "mp4a.40.2", 128.0, None, None)]);
        let sel = FormatSelection {
            mode: SelectionMode::Format,
            format_id: Some("drm".into()),
            ..Default::default()
        };
        assert_eq!(resolve_selection(&info, &sel).unwrap_err().code, ErrorCode::MediaUnavailable);
        // "Best" finds no selectable video stream at all.
        assert_eq!(resolve_selection(&info, &FormatSelection::default()).unwrap_err().code, ErrorCode::MediaUnavailable);
    }

    #[test]
    fn defaults_map_to_selections() {
        let sel = selection_from_defaults("1080", "mp4", "mp3", "avc");
        assert_eq!(sel.mode, SelectionMode::Resolution);
        assert_eq!(sel.height, Some(1080));
        assert_eq!(sel.container, "mp4");
        let sel = selection_from_defaults("audio", "mp4", "m4a", "auto");
        assert_eq!(sel.mode, SelectionMode::AudioOnly);
        assert_eq!(sel.audio_format, "m4a");
        let sel = selection_from_defaults("best", "auto", "mp3", "auto");
        assert_eq!(sel.mode, SelectionMode::Best);
        assert_eq!(sel.audio_format, "original");
    }
}
