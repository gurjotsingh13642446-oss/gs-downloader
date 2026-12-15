//! FFmpeg-backed media conversion.
//!
//! The planner decides for every file whether the streams can simply be copied into the
//! requested container (no quality loss, very fast) or whether a re-encode is really
//! needed. Nothing is re-encoded unnecessarily, and estimated output sizes are only
//! reported when they can be calculated from known bitrates.

use crate::error::{AppError, AppResult, ErrorCode};
use crate::events::{emit, names, EventSink};
use crate::logging_service::LoggingService;
use crate::security::filename::{sanitize_filename, unique_path};
use crate::tools::{isolated_command, run_with_timeout, terminate_tree, ToolKind, ToolResolver};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Serialize)]
pub struct VideoStream {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub bitrate_kbps: Option<f64>,
    pub fps: Option<f64>,
    pub pix_fmt: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AudioStream {
    pub codec: String,
    pub sample_rate: Option<u32>,
    pub channels: Option<u32>,
    pub bitrate_kbps: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaProbe {
    pub path: String,
    pub file_name: String,
    pub size: u64,
    pub duration_seconds: Option<f64>,
    pub format_name: String,
    pub video: Option<VideoStream>,
    pub audio: Option<AudioStream>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ConversionOptions {
    /// `mp4` | `mkv` | `webm` | `mov` | `avi` | `mp3` | `wav` | `m4a` | `flac` | `aac`
    pub target: String,
    /// Target height in pixels; `None` keeps the original size.
    pub resolution: Option<u32>,
    /// `high` | `balanced` | `small` — only used when a re-encode is required.
    pub preset: String,
    pub audio_bitrate_kbps: Option<u32>,
}

impl Default for ConversionOptions {
    fn default() -> Self {
        Self {
            target: "mp4".into(),
            resolution: None,
            preset: "balanced".into(),
            audio_bitrate_kbps: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanMode {
    /// Video and audio are copied untouched.
    StreamCopy,
    /// Video is copied; audio is re-encoded for the container.
    AudioReencode,
    /// Video is re-encoded (scaling or an incompatible codec); audio is copied.
    VideoReencode,
    VideoAndAudioReencode,
    /// Audio-only output, copied from the source.
    AudioCopy,
    /// Audio-only output, re-encoded.
    AudioEncode,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConversionPlan {
    pub mode: PlanMode,
    /// FFmpeg arguments between the input and the output path.
    pub args: Vec<String>,
    pub output_extension: String,
    pub estimated_size: Option<u64>,
    pub size_is_estimate: bool,
    pub summary: String,
    pub warnings: Vec<String>,
}

struct VideoTarget {
    ext: &'static str,
    copy_video: &'static [&'static str],
    video_encoder: &'static str,
    copy_audio: &'static [&'static str],
    audio_encoder: &'static str,
}

const VIDEO_TARGETS: &[VideoTarget] = &[
    VideoTarget {
        ext: "mp4",
        copy_video: &["h264", "hevc", "mpeg4", "av1"],
        video_encoder: "libx264",
        copy_audio: &["aac", "mp3", "ac3", "eac3", "alac"],
        audio_encoder: "aac",
    },
    VideoTarget {
        ext: "mkv",
        copy_video: &["*"],
        video_encoder: "libx264",
        copy_audio: &["*"],
        audio_encoder: "aac",
    },
    VideoTarget {
        ext: "webm",
        copy_video: &["vp8", "vp9", "av1"],
        video_encoder: "libvpx-vp9",
        copy_audio: &["opus", "vorbis"],
        audio_encoder: "libopus",
    },
    VideoTarget {
        ext: "mov",
        copy_video: &["h264", "hevc", "mpeg4", "prores"],
        video_encoder: "libx264",
        copy_audio: &["aac", "pcm_s16le", "pcm_s24le", "mp3", "alac"],
        audio_encoder: "aac",
    },
    VideoTarget {
        ext: "avi",
        copy_video: &["mpeg4", "mjpeg", "h264"],
        video_encoder: "libx264",
        copy_audio: &["mp3", "pcm_s16le", "ac3"],
        audio_encoder: "libmp3lame",
    },
];

const AUDIO_TARGETS: &[(&str, &[&str], &str)] = &[
    ("mp3", &["mp3"], "libmp3lame"),
    ("wav", &["pcm_s16le", "pcm_s24le", "pcm_u8", "pcm_f32le"], "pcm_s16le"),
    ("m4a", &["aac", "alac"], "aac"),
    ("flac", &["flac"], "flac"),
    ("aac", &["aac"], "aac"),
];

pub const VIDEO_TARGET_EXTENSIONS: &[&str] = &["mp4", "mkv", "webm", "mov", "avi"];
pub const AUDIO_TARGET_EXTENSIONS: &[&str] = &["mp3", "wav", "m4a", "flac", "aac"];

fn parse_rate(value: &str) -> Option<f64> {
    let (num, den) = value.split_once('/')?;
    let num: f64 = num.parse().ok()?;
    let den: f64 = den.parse().ok()?;
    (den > 0.0 && num > 0.0).then_some(num / den)
}

/// Reads stream information with ffprobe.
pub async fn probe(tools: &ToolResolver, path: &Path) -> AppResult<MediaProbe> {
    let metadata = std::fs::metadata(path).map_err(|err| AppError::from_io(&err, "The file could not be opened"))?;
    if !metadata.is_file() {
        return Err(AppError::new(ErrorCode::CorruptMedia, "This is not a regular file."));
    }
    let tool = tools.path(ToolKind::Ffprobe)?;
    let mut cmd = isolated_command(&tool);
    cmd.args(["-v", "error", "-print_format", "json", "-show_format", "-show_streams"])
        .arg(format!("file:{}", path.display()))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = run_with_timeout(&mut cmd, Duration::from_secs(120))
        .await?
        .ok_or_else(|| AppError::new(ErrorCode::ConversionFailed, "Reading the file took too long."))?;
    if !output.status.success() {
        return Err(AppError::new(
            ErrorCode::CorruptMedia,
            "This file could not be read as a media file.",
        )
        .with_suggestion("Check that the file is a supported, undamaged video or audio file.")
        .with_details(String::from_utf8_lossy(&output.stderr).trim().to_string()));
    }
    let json: Value = serde_json::from_slice(&output.stdout)
        .map_err(|err| AppError::internal("The media information could not be read.").with_details(err.to_string()))?;
    let streams = json.get("streams").and_then(Value::as_array).cloned().unwrap_or_default();
    let number = |stream: &Value, key: &str| stream.get(key).and_then(Value::as_str).and_then(|v| v.parse::<f64>().ok());
    let video = streams
        .iter()
        .find(|stream| stream.get("codec_type").and_then(Value::as_str) == Some("video"))
        .map(|stream| VideoStream {
            codec: stream.get("codec_name").and_then(Value::as_str).unwrap_or("unknown").to_string(),
            width: stream.get("width").and_then(Value::as_u64).unwrap_or(0) as u32,
            height: stream.get("height").and_then(Value::as_u64).unwrap_or(0) as u32,
            bitrate_kbps: number(stream, "bit_rate").map(|v| v / 1000.0),
            fps: stream.get("avg_frame_rate").and_then(Value::as_str).and_then(parse_rate),
            pix_fmt: stream.get("pix_fmt").and_then(Value::as_str).map(str::to_string),
        });
    let audio = streams
        .iter()
        .find(|stream| stream.get("codec_type").and_then(Value::as_str) == Some("audio"))
        .map(|stream| AudioStream {
            codec: stream.get("codec_name").and_then(Value::as_str).unwrap_or("unknown").to_string(),
            sample_rate: stream.get("sample_rate").and_then(Value::as_str).and_then(|v| v.parse().ok()),
            channels: stream.get("channels").and_then(Value::as_u64).map(|v| v as u32),
            bitrate_kbps: number(stream, "bit_rate").map(|v| v / 1000.0),
        });
    let format = json.get("format");
    Ok(MediaProbe {
        path: path.display().to_string(),
        file_name: path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
        size: metadata.len(),
        duration_seconds: format.and_then(|f| number(f, "duration")).filter(|d| *d > 0.0),
        format_name: format
            .and_then(|f| f.get("format_name"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        video,
        audio,
    })
}

fn crf_for(encoder: &str, preset: &str) -> u32 {
    match (encoder, preset) {
        ("libvpx-vp9", "high") => 24,
        ("libvpx-vp9", "small") => 36,
        ("libvpx-vp9", _) => 31,
        (_, "high") => 18,
        (_, "small") => 28,
        _ => 23,
    }
}

fn default_audio_bitrate(encoder: &str) -> u32 {
    match encoder {
        "libopus" => 128,
        "libmp3lame" => 192,
        _ => 192,
    }
}

/// Decides how a file is converted. Pure, so it can be unit-tested and previewed.
pub fn plan(probe: &MediaProbe, options: &ConversionOptions) -> AppResult<ConversionPlan> {
    let target = options.target.to_ascii_lowercase();
    let duration = probe.duration_seconds;
    let bytes_for = |kbps: f64| -> Option<u64> { duration.map(|d| (kbps * 1000.0 / 8.0 * d) as u64) };
    let mut warnings = Vec::new();

    if let Some(video_target) = VIDEO_TARGETS.iter().find(|candidate| candidate.ext == target) {
        let Some(video) = &probe.video else {
            return Err(AppError::new(
                ErrorCode::ConversionFailed,
                "This file has no video stream.",
            )
            .with_suggestion("Choose an audio format to extract the sound."));
        };
        let mut args = vec!["-map".to_string(), "0:v:0".to_string()];
        let mut video_copy = video_target.copy_video.contains(&"*") || video_target.copy_video.contains(&video.codec.as_str());
        let scale = options.resolution.filter(|height| *height > 0 && *height < video.height);
        if scale.is_some() {
            video_copy = false;
        }
        if !video_copy && !(video_target.copy_video.contains(&"*") || video_target.copy_video.contains(&video.codec.as_str())) {
            warnings.push(format!(
                "{} cannot store {} video without re-encoding, so the video is re-encoded.",
                video_target.ext.to_uppercase(),
                video.codec
            ));
        }

        let mut mode = PlanMode::StreamCopy;
        if video_copy {
            args.extend(["-c:v".into(), "copy".into()]);
        } else {
            mode = PlanMode::VideoReencode;
            let encoder = video_target.video_encoder;
            let crf = crf_for(encoder, &options.preset);
            args.extend(["-c:v".into(), encoder.into()]);
            if encoder == "libvpx-vp9" {
                args.extend(["-crf".into(), crf.to_string(), "-b:v".into(), "0".into(), "-deadline".into(), "good".into(), "-cpu-used".into(), "4".into(), "-row-mt".into(), "1".into()]);
            } else {
                args.extend(["-preset".into(), "medium".into(), "-crf".into(), crf.to_string()]);
            }
            args.extend(["-pix_fmt".into(), "yuv420p".into()]);
            if let Some(height) = scale {
                args.extend(["-vf".into(), format!("scale=-2:{height}")]);
            }
        }

        let mut estimated_size = None;
        let mut size_is_estimate = true;
        if let Some(audio) = &probe.audio {
            args.extend(["-map".into(), "0:a:0".into()]);
            let audio_copy = video_target.copy_audio.contains(&"*") || video_target.copy_audio.contains(&audio.codec.as_str());
            if audio_copy {
                args.extend(["-c:a".into(), "copy".into()]);
            } else {
                if mode == PlanMode::StreamCopy {
                    mode = PlanMode::AudioReencode;
                } else {
                    mode = PlanMode::VideoAndAudioReencode;
                }
                let encoder = video_target.audio_encoder;
                let bitrate = options.audio_bitrate_kbps.unwrap_or_else(|| default_audio_bitrate(encoder));
                args.extend(["-c:a".into(), encoder.into(), "-b:a".into(), format!("{bitrate}k")]);
            }
            let video_size = if video_copy { video.bitrate_kbps.and_then(bytes_for) } else { None };
            let audio_size = if audio_copy {
                audio.bitrate_kbps.and_then(bytes_for)
            } else {
                bytes_for(options.audio_bitrate_kbps.unwrap_or_else(|| default_audio_bitrate(video_target.audio_encoder)) as f64)
            };
            estimated_size = match (video_size, audio_size) {
                (Some(v), Some(a)) => Some(v + a),
                _ => None,
            };
        } else if video_copy {
            estimated_size = video.bitrate_kbps.and_then(bytes_for);
        }
        if estimated_size.is_none() {
            size_is_estimate = false;
        }
        args.extend(["-map_metadata".into(), "0".into()]);

        let summary = match mode {
            PlanMode::StreamCopy => format!("Streams are copied into {} — no quality loss.", video_target.ext.to_uppercase()),
            PlanMode::AudioReencode => format!("Video is copied; audio is re-encoded for {}.", video_target.ext.to_uppercase()),
            PlanMode::VideoReencode => format!(
                "Video is re-encoded{}; audio is copied.",
                scale.map(|height| format!(" and scaled to {height}p")).unwrap_or_default()
            ),
            _ => "Video and audio are re-encoded.".to_string(),
        };
        return Ok(ConversionPlan {
            mode,
            args,
            output_extension: video_target.ext.to_string(),
            estimated_size,
            size_is_estimate,
            summary,
            warnings,
        });
    }

    if let Some((ext, copy, encoder)) = AUDIO_TARGETS.iter().find(|(ext, _, _)| *ext == target) {
        let Some(audio) = &probe.audio else {
            return Err(AppError::new(ErrorCode::ConversionFailed, "This file has no audio stream."));
        };
        let audio_copy = copy.contains(&audio.codec.as_str());
        let mut args = vec!["-map".to_string(), "0:a:0".to_string(), "-vn".to_string()];
        let (mode, estimated_size, size_is_estimate) = if audio_copy {
            args.extend(["-c:a".into(), "copy".into()]);
            (PlanMode::AudioCopy, audio.bitrate_kbps.and_then(bytes_for), true)
        } else {
            let bitrate = options.audio_bitrate_kbps.unwrap_or_else(|| default_audio_bitrate(encoder));
            if *encoder == "pcm_s16le" || *encoder == "flac" {
                warnings.push(format!(
                    "The source audio is compressed. {} is lossless, so the file will be larger without sounding better.",
                    ext.to_uppercase()
                ));
            }
            if *encoder != "pcm_s16le" && *encoder != "flac" {
                args.extend(["-c:a".into(), (*encoder).into(), "-b:a".into(), format!("{bitrate}k")]);
            } else {
                args.extend(["-c:a".into(), (*encoder).into()]);
            }
            (PlanMode::AudioEncode, bytes_for(bitrate as f64), true)
        };
        args.extend(["-map_metadata".into(), "0".into()]);
        let summary = if audio_copy {
            format!("Audio is copied into {} — no quality loss.", ext.to_uppercase())
        } else {
            format!("Audio is converted to {}.", ext.to_uppercase())
        };
        return Ok(ConversionPlan {
            mode,
            args,
            output_extension: (*ext).to_string(),
            estimated_size,
            size_is_estimate,
            summary,
            warnings,
        });
    }

    Err(AppError::new(
        ErrorCode::InvalidSetting,
        format!("“{}” is not a supported conversion target.", options.target),
    ))
}

#[derive(Debug, Clone, Deserialize)]
pub struct ConversionRequest {
    pub input: PathBuf,
    pub output_dir: Option<PathBuf>,
    #[serde(default)]
    pub options: ConversionOptions,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConversionResult {
    pub output: PathBuf,
    pub size: u64,
    pub mode: PlanMode,
}

/// Converts one file. `on_progress` receives a percentage (0–100) as FFmpeg reports it.
pub async fn convert(
    tools: &ToolResolver,
    logs: &LoggingService,
    request: &ConversionRequest,
    cancel: CancellationToken,
    mut on_progress: impl FnMut(f64) + Send,
) -> AppResult<ConversionResult> {
    let probe = probe(tools, &request.input).await?;
    let plan = plan(&probe, &request.options)?;
    let output_dir = request
        .output_dir
        .clone()
        .or_else(|| request.input.parent().map(Path::to_path_buf))
        .ok_or_else(|| AppError::new(ErrorCode::DestinationUnavailable, "The output folder could not be determined."))?;
    if !output_dir.is_dir() {
        return Err(AppError::new(
            ErrorCode::DestinationMissing,
            format!("The output folder “{}” does not exist.", output_dir.display()),
        )
        .with_suggestion("Choose an existing folder for the converted files."));
    }
    let stem = request
        .input
        .file_stem()
        .map(|stem| sanitize_filename(&stem.to_string_lossy(), "converted"))
        .unwrap_or_else(|| "converted".into());
    let file_name = format!("{stem}.{}", plan.output_extension);
    let output = unique_path(&output_dir, &file_name);
    let temp = output.with_file_name(format!(
        "{}.gsconv-{}.{}",
        stem,
        uuid::Uuid::new_v4().simple(),
        plan.output_extension
    ));

    let tool = tools.path(ToolKind::Ffmpeg)?;
    let mut cmd = isolated_command(&tool);
    cmd.args(["-hide_banner", "-nostdin", "-y", "-progress", "pipe:1", "-nostats", "-i"])
        .arg(format!("file:{}", request.input.display()))
        .args(&plan.args)
        .arg(format!("file:{}", temp.display()))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    logs.debug("converter", format!("ffmpeg {}", plan.args.join(" ")));
    let mut child = cmd
        .spawn()
        .map_err(|err| AppError::internal("FFmpeg could not be started.").with_details(err.to_string()))?;
    let stdout = child.stdout.take().expect("stdout was piped");
    let stderr = child.stderr.take().expect("stderr was piped");
    // Drain stderr so FFmpeg never blocks on a full pipe.
    let stderr_task = tokio::spawn(async move {
        let mut text = String::new();
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if text.len() < 8192 {
                text.push_str(&line);
                text.push('\n');
            }
        }
        text
    });

    let duration_us = probe.duration_seconds.map(|d| d * 1_000_000.0);
    let mut lines = BufReader::new(stdout).lines();
    let mut cancelled = false;
    loop {
        tokio::select! {
            _ = cancel.cancelled() => {
                cancelled = true;
                terminate_tree(&mut child).await;
                break;
            }
            line = lines.next_line() => {
                match line {
                    Ok(Some(text)) => {
                        if let Some(value) = text.strip_prefix("out_time_us=") {
                            if let (Ok(us), Some(total)) = (value.parse::<f64>(), duration_us) {
                                on_progress((us / total * 100.0).clamp(0.0, 100.0));
                            }
                        }
                    }
                    Ok(None) => break,
                    Err(_) => break,
                }
            }
        }
    }
    let status = child.wait().await.ok();
    let stderr_text = stderr_task.await.unwrap_or_default();
    if cancelled {
        let _ = std::fs::remove_file(&temp);
        return Err(AppError::cancelled());
    }
    if !status.is_some_and(|status| status.success()) {
        let _ = std::fs::remove_file(&temp);
        let detail = stderr_text.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("").to_string();
        return Err(AppError::new(ErrorCode::ConversionFailed, "The conversion failed.")
            .with_suggestion("The file may use a feature the target format does not support. Try MKV, which accepts almost everything.")
            .with_details(detail));
    }
    let size = std::fs::metadata(&temp).map(|meta| meta.len()).unwrap_or(0);
    std::fs::rename(&temp, &output).map_err(|err| AppError::from_io(&err, "The converted file could not be saved"))?;
    on_progress(100.0);
    Ok(ConversionResult {
        output,
        size,
        mode: plan.mode,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConversionJob {
    pub id: String,
    pub input: String,
    pub file_name: String,
    pub target: String,
    pub output: Option<String>,
    pub status: JobStatus,
    pub progress: f64,
    pub summary: Option<String>,
    pub mode: Option<PlanMode>,
    pub size: Option<u64>,
    pub error: Option<AppError>,
}

struct ConverterState {
    jobs: Vec<ConversionJob>,
    requests: HashMap<String, ConversionRequest>,
    cancels: HashMap<String, CancellationToken>,
}

/// Runs conversions one after another and reports their state through events.
pub struct ConverterService {
    tools: Arc<ToolResolver>,
    events: Arc<dyn EventSink>,
    logs: Arc<LoggingService>,
    state: Mutex<ConverterState>,
}

impl ConverterService {
    pub fn new(tools: Arc<ToolResolver>, events: Arc<dyn EventSink>, logs: Arc<LoggingService>) -> Arc<Self> {
        Arc::new(Self {
            tools,
            events,
            logs,
            state: Mutex::new(ConverterState {
                jobs: Vec::new(),
                requests: HashMap::new(),
                cancels: HashMap::new(),
            }),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ConverterState> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn emit_job(&self, job: &ConversionJob) {
        emit(self.events.as_ref(), names::CONVERTER_JOB, &serde_json::json!({ "action": "updated", "job": job }));
    }

    pub fn list(&self) -> Vec<ConversionJob> {
        self.lock().jobs.clone()
    }

    pub fn cancel(&self, id: &str) -> AppResult<()> {
        let mut state = self.lock();
        let Some(job) = state.jobs.iter_mut().find(|job| job.id == id) else {
            return Err(AppError::new(ErrorCode::FileNotFound, "This conversion is no longer listed."));
        };
        match job.status {
            JobStatus::Running => {
                if let Some(token) = state.cancels.get(id) {
                    token.cancel();
                }
            }
            JobStatus::Queued => {
                job.status = JobStatus::Cancelled;
                let job = job.clone();
                state.requests.remove(id);
                drop(state);
                self.emit_job(&job);
            }
            _ => {}
        }
        Ok(())
    }

    pub fn clear_finished(&self) -> usize {
        let mut state = self.lock();
        let before = state.jobs.len();
        state.jobs.retain(|job| matches!(job.status, JobStatus::Queued | JobStatus::Running));
        before - state.jobs.len()
    }

    /// Queues conversions. Files are processed in order, one at a time.
    pub fn submit(self: &Arc<Self>, requests: Vec<ConversionRequest>) -> AppResult<Vec<ConversionJob>> {
        if requests.is_empty() {
            return Err(AppError::new(ErrorCode::InvalidSetting, "Select at least one file to convert."));
        }
        if requests.len() > 200 {
            return Err(AppError::new(ErrorCode::InvalidSetting, "Convert at most 200 files at once."));
        }
        let mut added = Vec::new();
        {
            let mut state = self.lock();
            for request in requests {
                if !request.input.is_file() {
                    return Err(AppError::new(
                        ErrorCode::FileNotFound,
                        format!("“{}” does not exist.", request.input.display()),
                    ));
                }
                if request.output_dir.as_deref().is_some_and(|dir| !dir.is_dir()) {
                    return Err(AppError::new(ErrorCode::DestinationMissing, "The output folder does not exist."));
                }
                let id = uuid::Uuid::new_v4().to_string();
                let job = ConversionJob {
                    id: id.clone(),
                    input: request.input.display().to_string(),
                    file_name: request
                        .input
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    target: request.options.target.to_ascii_lowercase(),
                    output: None,
                    status: JobStatus::Queued,
                    progress: 0.0,
                    summary: None,
                    mode: None,
                    size: None,
                    error: None,
                };
                state.requests.insert(id.clone(), request);
                state.cancels.insert(id, CancellationToken::new());
                state.jobs.push(job.clone());
                added.push(job);
            }
        }
        for job in &added {
            self.emit_job(job);
        }
        let service = self.clone();
        tokio::spawn(async move { service.run().await });
        Ok(added)
    }

    async fn run(self: Arc<Self>) {
        loop {
            let next = {
                let state = self.lock();
                state
                    .jobs
                    .iter()
                    .find(|job| job.status == JobStatus::Queued)
                    .map(|job| (job.id.clone(), state.requests.get(&job.id).cloned(), state.cancels.get(&job.id).cloned()))
            };
            let Some((id, Some(request), Some(cancel))) = next else { return };
            self.update(&id, |job| {
                job.status = JobStatus::Running;
                job.progress = 0.0;
            });

            // Preview the plan first so the interface can say what will happen.
            match probe(&self.tools, &request.input).await {
                Ok(probe) => match plan(&probe, &request.options) {
                    Ok(plan) => {
                        self.update(&id, |job| {
                            job.summary = Some(plan.summary.clone());
                            job.mode = Some(plan.mode);
                        });
                    }
                    Err(err) => {
                        self.finish(&id, JobStatus::Failed, Some(err));
                        continue;
                    }
                },
                Err(err) => {
                    self.finish(&id, JobStatus::Failed, Some(err));
                    continue;
                }
            }

            let progress_id = id.clone();
            let events = self.events.clone();
            let last = Arc::new(Mutex::new(std::time::Instant::now()));
            let result = convert(&self.tools, &self.logs, &request, cancel, move |percent| {
                let mut guard = last.lock().unwrap_or_else(|p| p.into_inner());
                if guard.elapsed() < Duration::from_millis(200) && percent < 100.0 {
                    return;
                }
                *guard = std::time::Instant::now();
                drop(guard);
                emit(events.as_ref(), names::CONVERTER_PROGRESS, &serde_json::json!({ "id": progress_id, "progress": percent }));
            })
            .await;

            match result {
                Ok(done) => {
                    let job = self.update(&id, |job| {
                        job.status = JobStatus::Completed;
                        job.progress = 100.0;
                        job.output = Some(done.output.display().to_string());
                        job.size = Some(done.size);
                        job.mode = Some(done.mode);
                    });
                    if let Some(job) = job {
                        self.emit_job(&job);
                    }
                }
                Err(err) if err.code == ErrorCode::Cancelled => self.finish(&id, JobStatus::Cancelled, None),
                Err(err) => self.finish(&id, JobStatus::Failed, Some(err)),
            }
        }
    }

    fn update(&self, id: &str, change: impl FnOnce(&mut ConversionJob)) -> Option<ConversionJob> {
        let mut state = self.lock();
        let job = state.jobs.iter_mut().find(|job| job.id == id)?;
        change(job);
        let job = job.clone();
        drop(state);
        self.emit_job(&job);
        Some(job)
    }

    fn finish(&self, id: &str, status: JobStatus, error: Option<AppError>) {
        let mut state = self.lock();
        state.requests.remove(id);
        state.cancels.remove(id);
        let Some(job) = state.jobs.iter_mut().find(|job| job.id == id) else {
            return;
        };
        job.status = status;
        job.error = error;
        let job = job.clone();
        drop(state);
        self.emit_job(&job);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(video: Option<(&str, u32)>, audio: Option<&str>) -> MediaProbe {
        MediaProbe {
            path: "/media/clip.mkv".into(),
            file_name: "clip.mkv".into(),
            size: 100_000_000,
            duration_seconds: Some(100.0),
            format_name: "matroska".into(),
            video: video.map(|(codec, height)| VideoStream {
                codec: codec.into(),
                width: height * 16 / 9,
                height,
                bitrate_kbps: Some(4000.0),
                fps: Some(30.0),
                pix_fmt: Some("yuv420p".into()),
            }),
            audio: audio.map(|codec| AudioStream {
                codec: codec.into(),
                sample_rate: Some(48000),
                channels: Some(2),
                bitrate_kbps: Some(160.0),
            }),
        }
    }

    fn options(target: &str) -> ConversionOptions {
        ConversionOptions {
            target: target.into(),
            ..Default::default()
        }
    }

    #[test]
    fn compatible_streams_are_copied() {
        let outcome = plan(&probe(Some(("h264", 1080)), Some("aac")), &options("mp4")).unwrap();
        assert_eq!(outcome.mode, PlanMode::StreamCopy);
        assert!(outcome.args.windows(2).any(|pair| pair == ["-c:v", "copy"]));
        assert!(outcome.args.windows(2).any(|pair| pair == ["-c:a", "copy"]));
        assert_eq!(outcome.output_extension, "mp4");
        // 4000 + 160 kbps for 100 s.
        assert_eq!(outcome.estimated_size, Some(52_000_000));
        assert!(outcome.warnings.is_empty());
    }

    #[test]
    fn only_the_incompatible_stream_is_re_encoded() {
        // H.264 + Opus into MP4: video is copied, audio is re-encoded.
        let outcome = plan(&probe(Some(("h264", 1080)), Some("opus")), &options("mp4")).unwrap();
        assert_eq!(outcome.mode, PlanMode::AudioReencode);
        assert!(outcome.args.windows(2).any(|pair| pair == ["-c:v", "copy"]));
        assert!(outcome.args.windows(2).any(|pair| pair == ["-c:a", "aac"]));
    }

    #[test]
    fn scaling_re_encodes_the_video_only() {
        let mut opts = options("mp4");
        opts.resolution = Some(720);
        let outcome = plan(&probe(Some(("h264", 1080)), Some("aac")), &opts).unwrap();
        assert_eq!(outcome.mode, PlanMode::VideoReencode);
        assert!(outcome.args.windows(2).any(|pair| pair == ["-c:v", "libx264"]));
        assert!(outcome.args.iter().any(|arg| arg == "scale=-2:720"));
        assert!(outcome.args.windows(2).any(|pair| pair == ["-c:a", "copy"]));
        // A re-encoded video has no predictable size.
        assert_eq!(outcome.estimated_size, None);
    }

    #[test]
    fn mkv_accepts_everything() {
        let outcome = plan(&probe(Some(("hevc", 2160)), Some("opus")), &options("mkv")).unwrap();
        assert_eq!(outcome.mode, PlanMode::StreamCopy);
    }

    #[test]
    fn webm_needs_webm_codecs() {
        let outcome = plan(&probe(Some(("h264", 1080)), Some("aac")), &options("webm")).unwrap();
        assert_eq!(outcome.mode, PlanMode::VideoAndAudioReencode);
        assert!(outcome.args.windows(2).any(|pair| pair == ["-c:v", "libvpx-vp9"]));
        assert!(outcome.args.windows(2).any(|pair| pair == ["-c:a", "libopus"]));
        assert_eq!(outcome.warnings.len(), 1);

        let outcome = plan(&probe(Some(("vp9", 1080)), Some("opus")), &options("webm")).unwrap();
        assert_eq!(outcome.mode, PlanMode::StreamCopy);
    }

    #[test]
    fn audio_targets_copy_when_possible() {
        let outcome = plan(&probe(Some(("h264", 1080)), Some("aac")), &options("m4a")).unwrap();
        assert_eq!(outcome.mode, PlanMode::AudioCopy);
        assert!(outcome.args.iter().any(|arg| arg == "-vn"));
        assert_eq!(outcome.estimated_size, Some(2_000_000));

        let outcome = plan(&probe(Some(("h264", 1080)), Some("aac")), &options("mp3")).unwrap();
        assert_eq!(outcome.mode, PlanMode::AudioEncode);
        assert!(outcome.args.windows(2).any(|pair| pair == ["-c:a", "libmp3lame"]));
        assert_eq!(outcome.estimated_size, Some(2_400_000));

        let outcome = plan(&probe(Some(("h264", 1080)), Some("aac")), &options("wav")).unwrap();
        assert_eq!(outcome.warnings.len(), 1, "lossless target from a lossy source warns");
    }

    #[test]
    fn impossible_conversions_are_rejected() {
        let err = plan(&probe(None, Some("aac")), &options("mp4")).unwrap_err();
        assert_eq!(err.code, ErrorCode::ConversionFailed);
        let err = plan(&probe(Some(("h264", 1080)), None), &options("mp3")).unwrap_err();
        assert_eq!(err.code, ErrorCode::ConversionFailed);
        let err = plan(&probe(Some(("h264", 1080)), Some("aac")), &options("ogg")).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidSetting);
    }

    #[test]
    fn parses_frame_rates() {
        assert_eq!(parse_rate("30/1"), Some(30.0));
        assert_eq!(parse_rate("30000/1001").map(|v| (v * 100.0).round() / 100.0), Some(29.97));
        assert_eq!(parse_rate("0/0"), None);
    }
}
