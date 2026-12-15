//! Subtitle management: detection, download, conversion, renaming and attaching.
//!
//! File operations work on subtitle files the user selected (or that were downloaded
//! into an approved folder). Conversion is implemented in Rust, so it does not depend
//! on FFmpeg and never touches the video.

use crate::download::{SubtitleDownloadResult, SubtitleRequest};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::logging_service::LoggingService;
use crate::media_metadata::SubtitleTrack;
use crate::security::filename::{sanitize_filename, split_extension, unique_path};
use crate::security::url::validate_url;
use crate::source_adapters::{AdapterContext, AdapterRegistry};
use crate::subtitle_formats::{self, SubtitleFormat};
use crate::tools::ToolResolver;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const SUBTITLE_EXTENSIONS: &[&str] = &["srt", "vtt", "ass", "ssa"];
pub const VIDEO_EXTENSIONS: &[&str] = &["mp4", "mkv", "webm", "mov", "avi", "flv", "wmv", "m4v", "mpg", "mpeg", "ts"];

#[derive(Debug, Clone, Serialize)]
pub struct SubtitleInfo {
    pub path: String,
    pub file_name: String,
    pub format: String,
    pub cues: usize,
    pub language: Option<String>,
    pub duration_ms: Option<u64>,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SubtitleAvailability {
    pub title: String,
    pub platform: String,
    pub subtitles: Vec<SubtitleTrack>,
    pub auto_captions: Vec<SubtitleTrack>,
}

fn file_name_of(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

fn format_of(path: &Path) -> AppResult<SubtitleFormat> {
    let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or("");
    SubtitleFormat::from_extension(extension).ok_or_else(|| {
        AppError::new(ErrorCode::InvalidFilename, "This is not a supported subtitle file.")
            .with_suggestion("Supported subtitle formats are SRT, VTT, ASS and SSA.")
    })
}

fn parse_error(message: String) -> AppError {
    AppError::new(ErrorCode::CorruptMedia, "The subtitle file could not be read.")
        .with_suggestion("Check that the file is a valid subtitle file.")
        .with_details(message)
}

fn read_text(path: &Path) -> AppResult<String> {
    let bytes = std::fs::read(path).map_err(|err| AppError::from_io(&err, "The subtitle file could not be read"))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Reads a subtitle file and reports its format, cue count and guessed language.
pub fn inspect(path: &Path) -> AppResult<SubtitleInfo> {
    let format = format_of(path)?;
    let doc = subtitle_formats::parse(&read_text(path)?, format).map_err(parse_error)?;
    let file_name = file_name_of(path);
    Ok(SubtitleInfo {
        path: path.display().to_string(),
        file_name: file_name.clone(),
        format: format.extension().to_string(),
        cues: doc.cues.len(),
        language: guess_language(&file_name),
        duration_ms: doc.cues.iter().map(|cue| cue.end_ms).max(),
        size: std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0),
    })
}

fn output_dir_for(input: &Path, output_dir: Option<&Path>) -> AppResult<PathBuf> {
    let dir = output_dir
        .map(Path::to_path_buf)
        .or_else(|| input.parent().map(Path::to_path_buf))
        .ok_or_else(|| AppError::new(ErrorCode::DestinationUnavailable, "The output folder could not be determined."))?;
    if !dir.is_dir() {
        return Err(AppError::new(
            ErrorCode::DestinationMissing,
            format!("The folder “{}” does not exist.", dir.display()),
        )
        .with_suggestion("Choose an existing folder."));
    }
    Ok(dir)
}

fn stem_of(path: &Path) -> String {
    path.file_stem()
        .map(|stem| sanitize_filename(&stem.to_string_lossy(), "subtitle"))
        .unwrap_or_else(|| "subtitle".into())
}

/// Converts a subtitle file to another format. The result is a new file; the original
/// is left untouched.
pub fn convert_file(input: &Path, target: SubtitleFormat, output_dir: Option<&Path>) -> AppResult<PathBuf> {
    let source = format_of(input)?;
    let doc = subtitle_formats::parse(&read_text(input)?, source).map_err(parse_error)?;
    let text = subtitle_formats::write(&doc, target);
    let dir = output_dir_for(input, output_dir)?;
    let path = unique_path(&dir, &format!("{}.{}", stem_of(input), target.extension()));
    std::fs::write(&path, text).map_err(|err| AppError::from_io(&err, "The converted subtitle could not be saved"))?;
    Ok(path)
}

/// Renames a subtitle file inside its folder. The extension is kept when the new name
/// has none. Existing files are never overwritten.
pub fn rename_file(path: &Path, new_name: &str) -> AppResult<PathBuf> {
    let dir = path
        .parent()
        .ok_or_else(|| AppError::new(ErrorCode::DestinationUnavailable, "The file's folder could not be determined."))?;
    let mut name = sanitize_filename(new_name.trim(), "subtitle");
    if split_extension(&name).1.is_empty() {
        if let Some(extension) = path.extension().and_then(|ext| ext.to_str()) {
            name = format!("{name}.{extension}");
        }
    }
    let target = unique_path(dir, &name);
    std::fs::rename(path, &target).map_err(|err| AppError::from_io(&err, "The subtitle could not be renamed"))?;
    Ok(target)
}

fn is_language_tag(value: &str) -> bool {
    let value = value.trim();
    let parts: Vec<&str> = value.split('-').collect();
    !value.is_empty()
        && value.len() <= 8
        && parts.iter().all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric()))
        && parts[0].len() <= 3
}

/// Copies a subtitle next to a video, named after the video (optionally with a language
/// suffix), which is how most players find it automatically.
pub fn attach_to_video(subtitle: &Path, video: &Path, language: Option<&str>) -> AppResult<PathBuf> {
    if !video.is_file() {
        return Err(AppError::new(ErrorCode::FileNotFound, "The video file could not be found."));
    }
    let dir = video
        .parent()
        .ok_or_else(|| AppError::new(ErrorCode::DestinationUnavailable, "The video's folder could not be determined."))?;
    let extension = subtitle
        .extension()
        .and_then(|ext| ext.to_str())
        .filter(|ext| SUBTITLE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
        .ok_or_else(|| AppError::new(ErrorCode::InvalidFilename, "This is not a supported subtitle file."))?;
    let stem = video
        .file_stem()
        .map(|stem| sanitize_filename(&stem.to_string_lossy(), "video"))
        .unwrap_or_else(|| "video".into());
    let language = match language.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) if is_language_tag(value) => Some(value),
        Some(_) => {
            return Err(AppError::new(ErrorCode::InvalidFilename, "That is not a valid language code.")
                .with_suggestion("Use a code such as en, pt-BR or fra."));
        }
        None => None,
    };
    let name = match language {
        Some(language) => format!("{stem}.{language}.{extension}"),
        None => format!("{stem}.{extension}"),
    };
    let target = unique_path(dir, &name);
    std::fs::copy(subtitle, &target).map_err(|err| AppError::from_io(&err, "The subtitle could not be copied next to the video"))?;
    Ok(target)
}

/// Finds a video in `dir` that a subtitle file belongs to (`movie.en.srt` → `movie.mp4`).
pub fn find_video_for(subtitle: &Path, dir: &Path) -> Option<PathBuf> {
    let stem = subtitle.file_stem()?.to_str()?;
    let base = stem.rsplit_once('.').map(|(base, _)| base).unwrap_or(stem);
    for candidate in [stem, base] {
        for extension in VIDEO_EXTENSIONS {
            let path = dir.join(format!("{candidate}.{extension}"));
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

/// Guesses the language suffix of a file name such as `movie.en.srt` or `movie.pt-BR.srt`.
pub fn guess_language(file_name: &str) -> Option<String> {
    let stem = file_name.rsplit_once('.')?.0;
    let candidate = stem.rsplit_once('.')?.1;
    let lower = candidate.to_ascii_lowercase();
    let short = lower.len() == 2 || lower.len() == 3;
    let tagged = lower.len() == 5 && lower.as_bytes()[2] == b'-';
    let looks_like_language = (short && lower.chars().all(|c| c.is_ascii_alphabetic()))
        || (tagged && is_language_tag(&lower));
    looks_like_language.then(|| candidate.to_string())
}

/// Detects and downloads subtitles from media sources.
pub struct SubtitleService {
    adapters: Arc<AdapterRegistry>,
    tools: Arc<ToolResolver>,
    http: reqwest::Client,
    logs: Arc<LoggingService>,
    cache_dir: PathBuf,
}

impl SubtitleService {
    pub fn new(
        adapters: Arc<AdapterRegistry>,
        tools: Arc<ToolResolver>,
        http: reqwest::Client,
        logs: Arc<LoggingService>,
        cache_dir: PathBuf,
    ) -> Arc<Self> {
        Arc::new(Self {
            adapters,
            tools,
            http,
            logs,
            cache_dir,
        })
    }

    fn context(&self) -> AdapterContext {
        AdapterContext {
            tools: self.tools.clone(),
            http: self.http.clone(),
            logs: self.logs.clone(),
            cache_dir: self.cache_dir.clone(),
        }
    }

    pub async fn detect(&self, url: &str) -> AppResult<SubtitleAvailability> {
        let parsed = validate_url(url)?;
        let adapter = self.adapters.for_url(&parsed, Some("media"));
        let info = adapter.fetch_metadata(&parsed, &self.context()).await?;
        Ok(SubtitleAvailability {
            title: info.title,
            platform: info.platform,
            subtitles: info.subtitles,
            auto_captions: info.auto_captions,
        })
    }

    pub async fn download(
        &self,
        url: &str,
        dest_dir: &Path,
        filename_base: &str,
        languages: Vec<String>,
        format: Option<String>,
        automatic: bool,
    ) -> AppResult<SubtitleDownloadResult> {
        let parsed = validate_url(url)?;
        if !dest_dir.is_dir() {
            return Err(AppError::new(
                ErrorCode::DestinationMissing,
                format!("The folder “{}” does not exist.", dest_dir.display()),
            )
            .with_suggestion("Choose an existing folder for the subtitle files."));
        }
        let format = format
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| SUBTITLE_EXTENSIONS.contains(&value.as_str()));
        let adapter = self.adapters.for_url(&parsed, Some("media"));
        adapter
            .download_subtitles(
                SubtitleRequest {
                    url: parsed,
                    dest_dir: dest_dir.to_path_buf(),
                    filename_base: sanitize_filename(filename_base, "subtitles"),
                    languages,
                    format,
                    automatic,
                },
                &self.context(),
            )
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, content: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, content).unwrap();
        path
    }

    const SRT: &str = "1\n00:00:01,000 --> 00:00:02,000\nHello\n";

    #[test]
    fn inspects_and_converts() {
        let dir = tempfile::tempdir().unwrap();
        let srt = write(dir.path(), "movie.en.srt", SRT);
        let info = inspect(&srt).unwrap();
        assert_eq!(info.format, "srt");
        assert_eq!(info.cues, 1);
        assert_eq!(info.language.as_deref(), Some("en"));
        assert_eq!(info.duration_ms, Some(2000));

        let vtt = convert_file(&srt, SubtitleFormat::Vtt, None).unwrap();
        assert_eq!(vtt, dir.path().join("movie.en.vtt"));
        assert!(std::fs::read_to_string(&vtt).unwrap().starts_with("WEBVTT"));
        assert!(srt.exists(), "the original file is kept");

        // A second conversion never overwrites the first result.
        let again = convert_file(&srt, SubtitleFormat::Vtt, None).unwrap();
        assert_eq!(again, dir.path().join("movie.en (1).vtt"));
    }

    #[test]
    fn rejects_unsupported_and_broken_files() {
        let dir = tempfile::tempdir().unwrap();
        let other = write(dir.path(), "notes.txt", "hello");
        assert_eq!(inspect(&other).unwrap_err().code, ErrorCode::InvalidFilename);
        let broken = write(dir.path(), "broken.srt", "this is not a subtitle");
        assert_eq!(inspect(&broken).unwrap_err().code, ErrorCode::CorruptMedia);
        let missing = dir.path().join("missing.srt");
        assert!(convert_file(&missing, SubtitleFormat::Vtt, None).is_err());
    }

    #[test]
    fn renames_safely() {
        let dir = tempfile::tempdir().unwrap();
        let srt = write(dir.path(), "movie.en.srt", SRT);
        let renamed = rename_file(&srt, "../escape").unwrap();
        assert_eq!(renamed, dir.path().join("_escape.srt"), "path separators are removed and the extension kept");
        let explicit = rename_file(&renamed, "film.pt-BR.vtt").unwrap();
        assert_eq!(explicit, dir.path().join("film.pt-BR.vtt"));
        assert!(!renamed.exists());
    }

    #[test]
    fn attaches_next_to_the_video() {
        let dir = tempfile::tempdir().unwrap();
        let srt = write(dir.path(), "subtitles.srt", SRT);
        let video = write(dir.path(), "My Movie.mp4", "x");
        let attached = attach_to_video(&srt, &video, Some("en")).unwrap();
        assert_eq!(attached, dir.path().join("My Movie.en.srt"));
        assert!(srt.exists(), "the original subtitle is copied, not moved");

        let attached = attach_to_video(&srt, &video, Some("en")).unwrap();
        assert_eq!(attached, dir.path().join("My Movie.en (1).srt"));

        let no_language = attach_to_video(&srt, &video, None).unwrap();
        assert_eq!(no_language, dir.path().join("My Movie.srt"));

        assert_eq!(attach_to_video(&srt, &dir.path().join("missing.mp4"), None).unwrap_err().code, ErrorCode::FileNotFound);
        assert_eq!(attach_to_video(&srt, &video, Some("../../x")).unwrap_err().code, ErrorCode::InvalidFilename);
    }

    #[test]
    fn finds_the_matching_video() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "movie.mp4", "x");
        assert_eq!(find_video_for(&dir.path().join("movie.en.srt"), dir.path()), Some(dir.path().join("movie.mp4")));
        assert_eq!(find_video_for(&dir.path().join("movie.srt"), dir.path()), Some(dir.path().join("movie.mp4")));
        assert_eq!(find_video_for(&dir.path().join("other.srt"), dir.path()), None);
    }

    #[test]
    fn guesses_language_suffixes() {
        assert_eq!(guess_language("movie.en.srt").as_deref(), Some("en"));
        assert_eq!(guess_language("movie.pt-BR.srt").as_deref(), Some("pt-BR"));
        assert_eq!(guess_language("movie.srt"), None);
        assert_eq!(guess_language("movie.1080p.srt"), None);
        assert_eq!(guess_language("srt"), None);
    }
}
