//! Media download engine: drives yt-dlp and turns its output into structured progress.
//!
//! yt-dlp is started directly (never through a shell) with an argument vector built from
//! typed values. Its progress is requested as JSON lines with a private prefix so the
//! engine never has to parse human-readable output, and the output template is an
//! absolute path with a sanitised base name, which keeps writes inside the folder the
//! user chose.

use crate::download::{CompletedDownload, Control, DownloadContext, DownloadOutcome, MediaDownloadRequest, SubtitleDownloadResult, SubtitleRequest};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::format_selector::ResolvedFormat;
use crate::reservation::{choose_and_reserve, Reservation};
use crate::security::filename::sanitize_filename;
use crate::security::path::is_within;
use crate::source_adapters::AdapterContext;
use crate::tools::{isolated_command, run_with_timeout, terminate_tree, ToolKind};
use crate::types::TransferStage;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;

const PROGRESS_PREFIX: &str = "@GSJ|";
const POSTPROCESS_PREFIX: &str = "@GSPP|";
const FILE_PREFIX: &str = "@GSFILE|";

const KNOWN_MEDIA_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "webm", "mov", "avi", "flv", "wmv", "m4v", "mpg", "mpeg", "ts", "mp3", "m4a", "wav", "flac", "ogg", "opus", "aac",
];

/// One progress report from yt-dlp.
#[derive(Debug, Clone, PartialEq)]
pub struct YtProgress {
    pub status: String,
    pub downloaded_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub total_bytes_estimate: Option<u64>,
    pub speed: Option<f64>,
    pub eta: Option<f64>,
}

/// Parses a `@GSJ|{json}` progress line.
pub fn parse_progress_line(line: &str) -> Option<YtProgress> {
    let json = line.strip_prefix(PROGRESS_PREFIX)?;
    let value: Value = serde_json::from_str(json).ok()?;
    Some(YtProgress {
        status: value.get("status")?.as_str()?.to_string(),
        downloaded_bytes: value.get("downloaded_bytes").and_then(Value::as_u64),
        total_bytes: value.get("total_bytes").and_then(Value::as_u64),
        total_bytes_estimate: value.get("total_bytes_estimate").and_then(Value::as_u64),
        speed: value.get("speed").and_then(Value::as_f64),
        eta: value.get("eta").and_then(Value::as_f64),
    })
}

/// Subtitle language patterns are passed to yt-dlp; only tag characters are allowed.
pub fn is_safe_sub_language(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= 24
        && tag.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '*' | '_'))
        && tag.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
}

fn is_subtitle_format(format: &str) -> bool {
    matches!(format, "srt" | "vtt" | "ass" | "ssa")
}

/// Builds the yt-dlp argument vector for a download. Pure, so it can be unit-tested.
pub fn build_download_args(
    request: &MediaDownloadRequest,
    resolved: &ResolvedFormat,
    ffmpeg_location: Option<&Path>,
    output_template: &str,
) -> Vec<String> {
    let mut args: Vec<String> = [
        "--newline",
        "--no-color",
        "--ignore-config",
        "--no-playlist",
        "--no-geo-bypass",
        "--no-simulate",
        "--continue",
        "--no-overwrites",
        "--windows-filenames",
        "--socket-timeout",
        "20",
        "--progress",
        "--progress-template",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    args.push(format!("download:{PROGRESS_PREFIX}%(progress)j"));
    args.push("--progress-template".into());
    args.push(format!("postprocess:{POSTPROCESS_PREFIX}%(progress)j"));
    args.push("--print".into());
    args.push(format!("after_move:{FILE_PREFIX}%(filepath)s"));

    let retries = request.retries.to_string();
    args.push("--retries".into());
    args.push(retries.clone());
    args.push("--fragment-retries".into());
    args.push(retries);
    args.push("--concurrent-fragments".into());
    args.push(request.connections.clamp(1, 8).to_string());

    if let Some(limit) = request.speed_limit_bps.filter(|l| *l > 0) {
        args.push("--ratelimit".into());
        args.push(limit.to_string());
    }
    if let Some(dir) = ffmpeg_location {
        args.push("--ffmpeg-location".into());
        args.push(dir.display().to_string());
    }
    if !resolved.selector.is_empty() {
        args.push("-f".into());
        args.push(resolved.selector.clone());
    }
    if let Some(container) = &resolved.merge_container {
        args.push("--merge-output-format".into());
        args.push(container.clone());
    }
    if let Some(container) = &resolved.remux_container {
        args.push("--remux-video".into());
        args.push(container.clone());
    }
    if let Some(container) = &resolved.recode_container {
        args.push("--recode-video".into());
        args.push(container.clone());
    }
    if let Some(extraction) = &resolved.audio_extraction {
        args.push("-x".into());
        args.push("--audio-format".into());
        args.push(extraction.format.clone());
        if let Some(quality) = &extraction.quality {
            args.push("--audio-quality".into());
            args.push(quality.clone());
        }
    }

    let advanced = &request.advanced;
    // Embedding needs FFmpeg to recognise the container; an unidentified stream is
    // left untouched instead of failing after a successful download.
    let can_embed = resolved.source_recognised;
    if advanced.embed_thumbnail && can_embed {
        args.push("--embed-thumbnail".into());
    }
    if advanced.embed_metadata && can_embed {
        args.push("--embed-metadata".into());
    }
    let languages: Vec<String> = advanced
        .subtitle_languages
        .iter()
        .filter(|l| is_safe_sub_language(l))
        .cloned()
        .collect();
    if (advanced.write_subtitles || advanced.embed_subtitles) && can_embed && !languages.is_empty() {
        if advanced.write_subtitles {
            args.push("--write-subs".into());
        }
        if advanced.embed_subtitles {
            args.push("--embed-subs".into());
        }
        args.push("--sub-langs".into());
        args.push(languages.join(","));
        if let Some(format) = advanced.subtitle_format.as_deref().filter(|f| is_subtitle_format(f)) {
            args.push("--convert-subs".into());
            args.push(format.to_string());
        }
    }

    args.push("-o".into());
    args.push(output_template.to_string());
    // Everything after `--` is a positional argument, never an option.
    args.push("--".into());
    args.push(request.url.to_string());
    args
}

fn strip_media_extension(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext)) if KNOWN_MEDIA_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()) && !stem.is_empty() => stem.to_string(),
        _ => name.to_string(),
    }
}

fn output_template(dest_dir: &Path, base: &str) -> String {
    // `%%` is a literal percent sign in a yt-dlp output template.
    dest_dir
        .join(format!("{}.%(ext)s", base.replace('%', "%%")))
        .to_string_lossy()
        .into_owned()
}

fn base_taken(dir: &Path, base: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else { return false };
    let prefix = format!("{base}.");
    entries
        .flatten()
        .any(|entry| entry.file_name().to_string_lossy().starts_with(&prefix) || entry.file_name() == std::ffi::OsStr::new(base))
}

/// Reports whether any file belonging to a candidate base name already exists.
fn base_taken_path(dir: &Path, path: &Path) -> bool {
    path.file_name().and_then(|name| name.to_str()).is_some_and(|name| base_taken(dir, name))
}

/// Combines the progress of separate video and audio streams into one overall figure.
struct StreamTracker {
    expected_total: Option<u64>,
    completed: u64,
    index: u32,
    streams: u32,
    finished: u32,
}

impl StreamTracker {
    fn new(resolved: &ResolvedFormat) -> Self {
        let expected_total = match (resolved.expected_video_size, resolved.expected_audio_size) {
            (Some(video), Some(audio)) if resolved.needs_merge => Some(video + audio),
            (Some(video), _) if !resolved.needs_merge => Some(video),
            _ => None,
        };
        Self {
            expected_total,
            completed: 0,
            index: 0,
            streams: if resolved.needs_merge { 2 } else { 1 },
            finished: 0,
        }
    }

    /// True once every stream has been downloaded (post-processing may still follow).
    fn all_finished(&self) -> bool {
        self.streams > 0 && self.finished >= self.streams
    }

    fn on_progress(&mut self, progress: &YtProgress) -> Option<(u64, Option<u64>, Option<String>)> {
        match progress.status.as_str() {
            "downloading" => {
                let downloaded = self.completed + progress.downloaded_bytes.unwrap_or(0);
                let total = self
                    .expected_total
                    .or_else(|| progress.total_bytes.or(progress.total_bytes_estimate).map(|t| self.completed + t));
                let detail = (self.streams > 1).then(|| {
                    format!(
                        "{} stream {} of {}",
                        if self.index == 0 { "Video" } else { "Audio" },
                        self.index + 1,
                        self.streams
                    )
                });
                Some((downloaded, total, detail))
            }
            "finished" => {
                self.completed += progress.downloaded_bytes.or(progress.total_bytes).unwrap_or(0);
                self.index += 1;
                self.finished += 1;
                Some((self.completed, self.expected_total, None))
            }
            _ => None,
        }
    }
}

struct ProcessState {
    tracker: StreamTracker,
    final_path: Option<PathBuf>,
    error: Option<String>,
    stage: TransferStage,
    detail: Option<String>,
    fragments: u32,
}

fn stage_for_postprocessor(name: &str) -> (TransferStage, &'static str) {
    match name {
        "Merger" => (TransferStage::Merging, "Merging video and audio"),
        "ExtractAudio" => (TransferStage::Converting, "Extracting audio"),
        "VideoRemuxer" | "VideoConvertor" => (TransferStage::Converting, "Changing container"),
        "Metadata" | "EmbedThumbnail" | "EmbedSubtitle" | "SubtitlesConvertor" => (TransferStage::Embedding, "Embedding metadata"),
        "MoveFiles" => (TransferStage::Finishing, "Finishing"),
        _ => (TransferStage::Processing, "Processing"),
    }
}

fn set_stage(state: &mut ProcessState, ctx: &DownloadContext, stage: TransferStage, detail: Option<String>) {
    if state.stage != stage || state.detail != detail {
        state.stage = stage;
        state.detail = detail.clone();
        ctx.progress.set_stage(stage, detail);
    }
}

fn handle_line(is_stdout: bool, text: &str, state: &mut ProcessState, dest_dir: &Path, ctx: &DownloadContext) {
    let line = text.trim_end_matches(['\r', '\n']);
    if is_stdout {
        if let Some(progress) = parse_progress_line(line) {
            if let Some((downloaded, total, detail)) = state.tracker.on_progress(&progress) {
                set_stage(state, ctx, TransferStage::Downloading, detail);
                ctx.progress.report(downloaded, total, state.fragments);
            }
        } else if let Some(path) = line.strip_prefix(FILE_PREFIX) {
            let candidate = PathBuf::from(path);
            // Only accept a path inside the destination the user chose.
            if is_within(dest_dir, &candidate) {
                state.final_path = Some(candidate);
            } else {
                ctx.logs.warn("media", format!("ignoring unexpected output path: {path}"));
            }
        } else if !line.trim().is_empty() {
            ctx.logs.debug("media", line);
        }
        return;
    }

    if let Some(json) = line.strip_prefix(POSTPROCESS_PREFIX) {
        if let Ok(value) = serde_json::from_str::<Value>(json) {
            let name = value.get("postprocessor").and_then(Value::as_str).unwrap_or("");
            if value.get("status").and_then(Value::as_str) == Some("started") {
                let (stage, detail) = stage_for_postprocessor(name);
                set_stage(state, ctx, stage, Some(detail.to_string()));
            }
        }
    } else if let Some(rest) = line.strip_prefix("ERROR:") {
        state.error = Some(rest.trim().to_string());
        ctx.logs.warn("media", line);
    } else if !line.trim().is_empty() {
        ctx.logs.debug("media", line);
    }
}

fn spawn_line_reader<R>(reader: BufReader<R>, tx: mpsc::Sender<(bool, String)>, is_stdout: bool)
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut lines = reader.lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if tx.send((is_stdout, line)).await.is_err() {
                break;
            }
        }
    });
}

fn is_partial_name(name: &str) -> bool {
    name.ends_with(".part") || name.ends_with(".ytdl") || name.ends_with(".temp") || name.ends_with(".gsdl")
}

fn modified_since(path: &Path, since: SystemTime) -> bool {
    path.metadata()
        .and_then(|m| m.modified())
        .map(|modified| modified >= since - Duration::from_secs(2))
        .unwrap_or(false)
}

fn find_outputs(dest_dir: &Path, base: &str, since: SystemTime) -> Vec<PathBuf> {
    let prefix = format!("{base}.");
    let Ok(entries) = std::fs::read_dir(dest_dir) else { return Vec::new() };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .filter(|path| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|name| name.starts_with(&prefix) && !is_partial_name(name))
        })
        .filter(|path| modified_since(path, since))
        .collect();
    files.sort();
    files
}

fn remove_partials(dest_dir: &Path, base: &str) {
    let prefix = format!("{base}.");
    if let Ok(entries) = std::fs::read_dir(dest_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(&prefix) && is_partial_name(&name) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

/// Downloads media with yt-dlp into `request.dest_dir`.
pub async fn download(request: MediaDownloadRequest, ctx: &DownloadContext) -> AppResult<DownloadOutcome> {
    let tool = ctx.tools.path(ToolKind::YtDlp)?;
    // Choosing and reserving the base name is one atomic step (see `reservation`).
    let (base, _reservation) = match &request.reserved_name {
        Some(reserved) => {
            let base = sanitize_filename(reserved, "download");
            let reservation = Reservation::acquire(request.dest_dir.join(&base));
            (base, reservation)
        }
        None => {
            let wanted = request
                .filename_base
                .clone()
                .or_else(|| request.manual_filename.clone().map(|m| strip_media_extension(&sanitize_filename(&m, "download"))))
                .unwrap_or_else(|| "download".to_string());
            let base = sanitize_filename(&wanted, "download");
            let dir = request.dest_dir.clone();
            choose_and_reserve(&request.dest_dir, &base, move |path: &Path| base_taken_path(&dir, path))
        }
    };
    ctx.set_reserved_name(&base);

    let template = output_template(&request.dest_dir, &base);
    let args = build_download_args(&request, &request.resolved, ctx.tools.ffmpeg_location().as_deref(), &template);
    ctx.logs.debug("media", format!("yt-dlp {}", args.join(" ")));
    ctx.progress.set_stage(TransferStage::Connecting, None);

    let mut cmd = isolated_command(&tool);
    cmd.args(&args)
        .env("PYTHONIOENCODING", "utf-8")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|err| AppError::internal("The downloader could not be started.").with_details(err.to_string()))?;
    let stdout = child.stdout.take().expect("stdout was piped");
    let stderr = child.stderr.take().expect("stderr was piped");
    let (tx, mut rx) = mpsc::channel::<(bool, String)>(512);
    spawn_line_reader(BufReader::new(stdout), tx.clone(), true);
    spawn_line_reader(BufReader::new(stderr), tx, false);

    let started = SystemTime::now();
    let mut state = ProcessState {
        tracker: StreamTracker::new(&request.resolved),
        final_path: None,
        error: None,
        stage: TransferStage::Connecting,
        detail: None,
        fragments: request.connections.clamp(1, 8),
    };
    let mut cancelled = false;
    loop {
        tokio::select! {
            biased;
            _ = ctx.cancel.cancelled() => {
                cancelled = true;
                terminate_tree(&mut child).await;
                break;
            }
            line = rx.recv() => match line {
                None => break,
                Some((is_stdout, text)) => handle_line(is_stdout, &text, &mut state, &request.dest_dir, ctx),
            },
        }
    }
    let status = child.wait().await.ok();

    if cancelled {
        return match ctx.control() {
            Control::Cancelled => {
                remove_partials(&request.dest_dir, &base);
                Ok(DownloadOutcome::Cancelled)
            }
            _ => {
                ctx.progress.set_stage(TransferStage::Paused, None);
                Ok(DownloadOutcome::Paused)
            }
        };
    }

    if !status.is_some_and(|s| s.success()) {
        let code = status.and_then(|s| s.code());
        let message = state.error.clone().unwrap_or_default();
        ctx.logs.error("media", format!("yt-dlp exited with {code:?}: {message}"));
        if state.tracker.all_finished() {
            // Everything was downloaded; only a post-processing step failed. Keep the
            // file and report the problem as a warning instead of losing the download.
            if let Some(path) = pick_main_output(find_outputs(&request.dest_dir, &base, started), &request.resolved.extension) {
                let size = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
                let format = path.extension().and_then(|ext| ext.to_str()).unwrap_or("").to_ascii_lowercase();
                let warning = format!(
                    "The file was downloaded, but a later step failed: {}",
                    classify_ytdlp_error(&message, code).message
                );
                ctx.progress.set_stage(TransferStage::Done, None);
                return Ok(DownloadOutcome::Completed(CompletedDownload {
                    path,
                    side_files: Vec::new(),
                    size,
                    resolution: request.resolved.resolution,
                    format,
                    label: request.resolved.label.clone(),
                    warning: Some(warning),
                }));
            }
        }
        return Err(classify_ytdlp_error(&message, code));
    }

    let outputs = find_outputs(&request.dest_dir, &base, started);
    let Some(path) = state
        .final_path
        .filter(|p| p.is_file())
        .or_else(|| pick_main_output(outputs.clone(), &request.resolved.extension))
    else {
        return Err(AppError::new(
            ErrorCode::DownloadFailed,
            "The download finished but the output file could not be found.",
        )
        .with_details(format!("destination: {}", request.dest_dir.display())));
    };
    let side_files: Vec<PathBuf> = outputs.into_iter().filter(|p| *p != path).collect();
    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let format = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    ctx.progress.set_stage(TransferStage::Done, None);
    Ok(DownloadOutcome::Completed(CompletedDownload {
        path,
        side_files,
        size,
        resolution: request.resolved.resolution,
        format,
        label: request.resolved.label.clone(),
        warning: None,
    }))
}

/// Picks the finished file that matches the expected extension, or the newest one.
fn pick_main_output(outputs: Vec<PathBuf>, expected_extension: &str) -> Option<PathBuf> {
    let expected = expected_extension.to_ascii_lowercase();
    outputs
        .iter()
        .find(|path| path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case(&expected)))
        .or_else(|| outputs.last())
        .cloned()
}

/// Downloads subtitle tracks without downloading the media.
pub async fn download_subtitles(request: SubtitleRequest, ctx: &AdapterContext) -> AppResult<SubtitleDownloadResult> {
    let languages: Vec<String> = request.languages.iter().filter(|l| is_safe_sub_language(l)).cloned().collect();
    if languages.is_empty() {
        return Err(AppError::new(ErrorCode::InvalidSetting, "Select at least one subtitle language."));
    }
    let tool = ctx.tools.path(ToolKind::YtDlp)?;
    let base = sanitize_filename(&request.filename_base, "subtitles");
    let template = output_template(&request.dest_dir, &base);
    let mut args: Vec<String> = [
        "--newline",
        "--no-color",
        "--ignore-config",
        "--no-playlist",
        "--no-geo-bypass",
        "--skip-download",
        "--socket-timeout",
        "20",
        "--windows-filenames",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    args.push(if request.automatic { "--write-auto-subs".into() } else { "--write-subs".into() });
    args.push("--sub-langs".into());
    args.push(languages.join(","));
    if let Some(format) = request.format.as_deref().filter(|f| is_subtitle_format(f)) {
        args.push("--convert-subs".into());
        args.push(format.to_string());
    }
    if let Some(dir) = ctx.tools.ffmpeg_location() {
        args.push("--ffmpeg-location".into());
        args.push(dir.display().to_string());
    }
    args.push("-o".into());
    args.push(template);
    args.push("--".into());
    args.push(request.url.to_string());

    let started = SystemTime::now();
    let mut cmd = isolated_command(&tool);
    cmd.args(&args).env("PYTHONIOENCODING", "utf-8").stdout(Stdio::piped()).stderr(Stdio::piped());
    let output = run_with_timeout(&mut cmd, Duration::from_secs(180))
        .await?
        .ok_or_else(|| AppError::new(ErrorCode::Network, "The subtitle download did not finish in time."))?;
    if !output.status.success() {
        return Err(classify_ytdlp_error(&String::from_utf8_lossy(&output.stderr), output.status.code()));
    }
    let files: Vec<PathBuf> = find_outputs(&request.dest_dir, &base, started)
        .into_iter()
        .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| is_subtitle_format(&e.to_ascii_lowercase())))
        .collect();
    if files.is_empty() {
        return Err(AppError::new(
            ErrorCode::MediaUnavailable,
            "No subtitles were available for the selected languages.",
        )
        .with_suggestion("Try another language, or enable automatic captions if the source offers them."));
    }
    Ok(SubtitleDownloadResult { files })
}

/// Turns a yt-dlp error line into a clear, actionable message.
pub fn classify_ytdlp_error(stderr: &str, exit_code: Option<i32>) -> AppError {
    let raw = stderr
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with("ERROR:"))
        .map(|line| line.trim_start().trim_start_matches("ERROR:").trim())
        .unwrap_or_else(|| stderr.lines().last().unwrap_or("").trim());
    // Drop the "[extractor] id:" prefix yt-dlp adds; it is noise for users.
    let message = match (raw.find("] "), raw.starts_with('[')) {
        (Some(pos), true) => raw[pos + 2..].trim(),
        _ => raw,
    };
    let lower = message.to_ascii_lowercase();
    let details = format!("yt-dlp exit {exit_code:?}: {message}");

    if lower.contains("unsupported url") || lower.contains("no suitable extractor") {
        return AppError::unsupported_site().with_details(details);
    }
    if lower.contains("drm") {
        return AppError::new(ErrorCode::MediaUnavailable, "This media is protected by DRM and cannot be downloaded.")
            .with_details(details);
    }
    if ["private", "sign in", "login", "members-only", "members only", "join this channel", "purchase", "payment", "paid", "premium", "age-restricted", "confirm your age"]
        .iter()
        .any(|needle| lower.contains(needle))
    {
        return AppError::new(
            ErrorCode::MediaUnavailable,
            "This media is private, requires sign-in or a purchase, and cannot be downloaded.",
        )
        .with_suggestion("GS Downloader only downloads publicly accessible media you have the right to access.")
        .with_details(details);
    }
    if lower.contains("not available in your country") || lower.contains("geo") && lower.contains("not available") {
        return AppError::new(ErrorCode::MediaUnavailable, "This media is not available in your region.")
            .with_suggestion("GS Downloader does not bypass regional restrictions.")
            .with_details(details);
    }
    if lower.contains("postprocessing") && lower.contains("invalid argument") {
        return AppError::new(
            ErrorCode::ConversionFailed,
            "The downloaded file could not be processed (audio extraction or embedding failed).",
        )
        .with_suggestion("Download the original file instead, or convert it later in the Video Converter.")
        .with_details(details);
    }
    if lower.contains("requested format") {
        return AppError::new(ErrorCode::MediaUnavailable, "The selected quality is not available for this media.")
            .with_suggestion("Choose “Best available” or pick another quality.")
            .with_details(details);
    }
    if lower.contains("http error 429") || lower.contains("too many requests") || lower.contains("rate limit") {
        return AppError::new(ErrorCode::RateLimited, "The media source is rate limiting requests.")
            .with_suggestion("Wait a few minutes before trying again.")
            .with_details(details);
    }
    if lower.contains("no space left") || lower.contains("disk full") {
        return AppError::new(ErrorCode::InsufficientDiskSpace, "There is not enough free space on the destination drive.")
            .with_suggestion("Free up disk space or choose a different drive, then try again.")
            .with_details(details);
    }
    if lower.contains("permission denied") || lower.contains("access denied") {
        return AppError::new(ErrorCode::PermissionDenied, "The download could not be written to the destination folder.")
            .with_suggestion("Choose a different folder, or check that GS Downloader is allowed to write there.")
            .with_details(details);
    }
    // "Not found" is checked before the network patterns: yt-dlp reports a missing
    // page as "Unable to download webpage: HTTP Error 404".
    if ["unavailable", "not available", "has been removed", "no video formats found", "not found", "http error 404", "http error 410", "unable to extract"]
        .iter()
        .any(|needle| lower.contains(needle))
    {
        return AppError::new(ErrorCode::MediaUnavailable, "The media is unavailable.")
            .with_suggestion("Check that the link is public and still valid.")
            .with_details(details);
    }
    if ["timed out", "timeout", "connection", "network", "resolve", "getaddrinfo", "urlopen error", "ssl", "certificate", "temporary failure", "name or service not known", "incomplete read", "remote end closed", "http error 5", "unable to download", "read timed out"]
        .iter()
        .any(|needle| lower.contains(needle))
    {
        return AppError::network(details);
    }
    if message.is_empty() {
        return AppError::new(ErrorCode::DownloadFailed, "The download failed for an unknown reason.")
            .with_suggestion("Try again. If it keeps failing, export diagnostics from Settings → Advanced.")
            .with_details(details);
    }
    AppError::new(ErrorCode::DownloadFailed, message.to_string())
        .with_suggestion("Try another quality, or check that the link is public.")
        .with_details(details)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format_selector::{AdvancedOptions, FormatSelection};
    use url::Url;

    fn request(url: &str) -> MediaDownloadRequest {
        MediaDownloadRequest {
            id: "id".into(),
            url: Url::parse(url).unwrap(),
            dest_dir: PathBuf::from("/downloads"),
            filename_base: Some("Clip".into()),
            manual_filename: None,
            reserved_name: None,
            selection: FormatSelection::default(),
            resolved: ResolvedFormat {
                selector: "bv*+ba/b".into(),
                merge_container: None,
                remux_container: None,
                recode_container: None,
                audio_extraction: None,
                label: "Best".into(),
                extension: "mp4".into(),
                estimated_size: None,
                size_is_estimate: false,
                needs_merge: true,
                video_format_id: None,
                audio_format_id: None,
                expected_video_size: Some(100),
                expected_audio_size: Some(20),
                resolution: Some(1080),
                warnings: vec![],
                source_recognised: true,
            },
            advanced: AdvancedOptions::default(),
            speed_limit_bps: None,
            connections: 3,
            retries: 4,
        }
    }

    #[test]
    fn parses_progress_lines() {
        let line = r#"@GSJ|{"status": "downloading", "downloaded_bytes": 1024, "total_bytes": 4096, "speed": 512.5, "eta": 6}"#;
        let progress = parse_progress_line(line).unwrap();
        assert_eq!(progress.status, "downloading");
        assert_eq!(progress.downloaded_bytes, Some(1024));
        assert_eq!(progress.total_bytes, Some(4096));
        assert_eq!(progress.speed, Some(512.5));
        assert_eq!(progress.eta, Some(6.0));
        assert!(parse_progress_line("[download] 50%").is_none());
        assert!(parse_progress_line("@GSJ|not json").is_none());
    }

    #[test]
    fn arguments_are_safe_and_complete() {
        let args = build_download_args(&request("https://example.com/watch?v=1"), &request("https://example.com/v").resolved, None, "/downloads/Clip.%(ext)s");
        let joined = args.join(" ");
        assert!(joined.contains("--ignore-config"));
        assert!(joined.contains("--no-geo-bypass"));
        assert!(joined.contains("--no-playlist"));
        assert!(joined.contains("-f bv*+ba/b"));
        assert!(joined.contains("--concurrent-fragments 3"));
        assert!(joined.contains("--retries 4"));
        assert!(joined.contains("-o /downloads/Clip.%(ext)s"));
        // The URL is positional and comes last.
        assert_eq!(args[args.len() - 2], "--");
        assert_eq!(args.last().unwrap(), "https://example.com/watch?v=1");
        // No shell metacharacters are ever split into separate arguments.
        assert!(args.iter().all(|a| !a.contains('\0')));
    }

    #[test]
    fn a_url_that_looks_like_an_option_stays_positional() {
        let args = build_download_args(&request("https://example.com/-o/evil"), &request("https://example.com/v").resolved, None, "/d/a.%(ext)s");
        let dash = args.iter().rposition(|a| a == "--").unwrap();
        assert_eq!(args[dash + 1], "https://example.com/-o/evil");
    }

    #[test]
    fn speed_limit_and_ffmpeg_location_are_passed() {
        let mut req = request("https://example.com/v");
        req.speed_limit_bps = Some(500_000);
        let args = build_download_args(&req, &req.resolved.clone(), Some(Path::new("/opt/ffmpeg")), "/d/a.%(ext)s");
        let joined = args.join(" ");
        assert!(joined.contains("--ratelimit 500000"));
        assert!(joined.contains("--ffmpeg-location /opt/ffmpeg"));
    }

    #[test]
    fn subtitle_options_reject_unsafe_languages() {
        let mut req = request("https://example.com/v");
        req.advanced = AdvancedOptions {
            write_subtitles: true,
            subtitle_languages: vec!["en".into(), "en-US".into(), "--exec=evil".into(), "a b".into()],
            subtitle_format: Some("srt".into()),
            ..Default::default()
        };
        let args = build_download_args(&req, &req.resolved.clone(), None, "/d/a.%(ext)s");
        let joined = args.join(" ");
        assert!(joined.contains("--write-subs"));
        assert!(joined.contains("--sub-langs en,en-US"));
        assert!(joined.contains("--convert-subs srt"));
        assert!(!joined.contains("evil"));
    }

    #[test]
    fn output_template_escapes_percent_signs() {
               // The separator is platform-native ("/" on Unix, "\" on Windows).
        let expected = Path::new("/d").join("100%% pure.%(ext)s").to_string_lossy().into_owned();
        assert_eq!(output_template(Path::new("/d"), "100% pure"), expected);
    }

    #[test]
    fn strips_known_media_extensions_from_manual_names() {
        assert_eq!(strip_media_extension("My Clip.mp4"), "My Clip");
        assert_eq!(strip_media_extension("My Clip.MP3"), "My Clip");
        assert_eq!(strip_media_extension("archive.tar.gz"), "archive.tar.gz");
        assert_eq!(strip_media_extension("noext"), "noext");
    }

    #[test]
    fn reserves_a_free_base_name() {
        let dir = tempfile::tempdir().unwrap();
        let pick = |base: &str| choose_and_reserve(dir.path(), base, |path| base_taken_path(dir.path(), path)).0;
        let (first, first_guard) = choose_and_reserve(dir.path(), "Clip", |path| base_taken_path(dir.path(), path));
        assert_eq!(first, "Clip");
        assert_eq!(pick("Clip"), "Clip (1)", "the running download holds the base name");
        drop(first_guard);
        std::fs::write(dir.path().join("Clip.mp4.part"), b"x").unwrap();
        assert_eq!(pick("Clip"), "Clip (1)");
        std::fs::write(dir.path().join("Clip (1).webm"), b"x").unwrap();
        assert_eq!(pick("Clip"), "Clip (2)");
    }

    #[test]
    fn tracker_combines_two_streams() {
        let resolved = request("https://x").resolved;
        let mut tracker = StreamTracker::new(&resolved);
        let (downloaded, total, detail) = tracker
            .on_progress(&YtProgress {
                status: "downloading".into(),
                downloaded_bytes: Some(40),
                total_bytes: Some(100),
                total_bytes_estimate: None,
                speed: None,
                eta: None,
            })
            .unwrap();
        assert_eq!((downloaded, total), (40, Some(120)));
        assert_eq!(detail.as_deref(), Some("Video stream 1 of 2"));
        tracker.on_progress(&YtProgress {
            status: "finished".into(),
            downloaded_bytes: Some(100),
            total_bytes: Some(100),
            total_bytes_estimate: None,
            speed: None,
            eta: None,
        });
        let (downloaded, total, detail) = tracker
            .on_progress(&YtProgress {
                status: "downloading".into(),
                downloaded_bytes: Some(5),
                total_bytes: Some(20),
                total_bytes_estimate: None,
                speed: None,
                eta: None,
            })
            .unwrap();
        assert_eq!((downloaded, total), (105, Some(120)));
        assert_eq!(detail.as_deref(), Some("Audio stream 2 of 2"));
    }

    #[test]
    fn classifies_errors() {
        let cases = [
            ("ERROR: Unsupported URL: https://example.com/", ErrorCode::UnsupportedSite),
            ("ERROR: [youtube] abc: Private video. Sign in if you've been granted access", ErrorCode::MediaUnavailable),
            ("ERROR: [youtube] abc: Video unavailable. This video is not available in your country", ErrorCode::MediaUnavailable),
            ("ERROR: [generic] The requested site is protected by DRM", ErrorCode::MediaUnavailable),
            ("ERROR: [youtube] abc: Video unavailable", ErrorCode::MediaUnavailable),
            ("ERROR: [generic] video: Unable to download webpage: HTTP Error 404: not found (caused by <HTTPError 404: not found>)", ErrorCode::MediaUnavailable),
            ("ERROR: unable to download video data: <urlopen error [Errno 111] Connection refused>", ErrorCode::Network),
            ("ERROR: unable to download video data: HTTP Error 429: Too Many Requests", ErrorCode::RateLimited),
            ("ERROR: unable to download webpage: <urlopen error [Errno -2] Name or service not known>", ErrorCode::Network),
            ("ERROR: The read operation timed out", ErrorCode::Network),
            ("ERROR: [Errno 28] No space left on device", ErrorCode::InsufficientDiskSpace),
            ("ERROR: [Errno 13] Permission denied: '/x/y.mp4'", ErrorCode::PermissionDenied),
            ("ERROR: [youtube] abc: Requested format is not available", ErrorCode::MediaUnavailable),
            ("ERROR: Something entirely new happened", ErrorCode::DownloadFailed),
        ];
        for (stderr, code) in cases {
            let err = classify_ytdlp_error(stderr, Some(1));
            assert_eq!(err.code, code, "{stderr}");
            assert!(err.details.is_some());
        }
        let err = classify_ytdlp_error("ERROR: [youtube] abc: Private video. Sign in", Some(1));
        assert!(!err.message.contains("[youtube]"), "extractor prefix should be stripped: {}", err.message);
        assert!(!err.message.contains("Sign in"), "the raw message should not leak: {}", err.message);
    }
}
