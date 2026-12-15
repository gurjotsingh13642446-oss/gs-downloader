//! End-to-end tests for the FFmpeg converter against the system FFmpeg.
//! They are skipped when ffmpeg or ffprobe is not available.

use gs_core::logging_service::LoggingService;
use gs_core::tools::{ToolKind, ToolResolver};
use gs_core::video_converter::{self, ConversionOptions, ConversionRequest, ConverterService, JobStatus, PlanMode};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

fn tools(dir: &Path) -> Option<Arc<ToolResolver>> {
    let logs = Arc::new(LoggingService::new(dir.join("logs")));
    let resolver = ToolResolver::new(dir.join("exe"), None, logs);
    resolver.resolve(ToolKind::Ffmpeg).ok()?;
    resolver.resolve(ToolKind::Ffprobe).ok()?;
    Some(Arc::new(resolver))
}

/// Creates a small test clip with a video and an audio stream.
fn make_clip(path: &Path, seconds: u32, size: &str) {
    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            &format!("testsrc2=size={size}:rate=24"),
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=44100",
            "-t",
            &seconds.to_string(),
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "96k",
        ])
        .arg(path)
        .status()
        .expect("ffmpeg runs");
    assert!(status.success(), "could not create the test clip");
}

fn request(input: &Path, target: &str) -> ConversionRequest {
    ConversionRequest {
        input: input.to_path_buf(),
        output_dir: None,
        options: ConversionOptions {
            target: target.into(),
            ..Default::default()
        },
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn copies_streams_when_the_container_allows_it() {
    let dir = tempfile::tempdir().unwrap();
    let Some(tools) = tools(dir.path()) else { return };
    let clip = dir.path().join("clip.mp4");
    make_clip(&clip, 1, "320x240");

    let probe = video_converter::probe(&tools, &clip).await.unwrap();
    assert_eq!(probe.video.as_ref().unwrap().codec, "h264");
    assert_eq!(probe.video.as_ref().unwrap().height, 240);
    assert_eq!(probe.audio.as_ref().unwrap().codec, "aac");
    assert!(probe.duration_seconds.unwrap() > 0.5);

    let plan = video_converter::plan(&probe, &request(&clip, "mkv").options).unwrap();
    assert_eq!(plan.mode, PlanMode::StreamCopy);

    let result = video_converter::convert(&tools, &LoggingService::new(dir.path().join("logs")), &request(&clip, "mkv"), CancellationToken::new(), |_| {})
        .await
        .unwrap();
    assert_eq!(result.output, dir.path().join("clip.mkv"));
    assert_eq!(result.mode, PlanMode::StreamCopy);
    assert!(result.size > 0);
    let converted = video_converter::probe(&tools, &result.output).await.unwrap();
    assert_eq!(converted.video.unwrap().codec, "h264");
    assert_eq!(converted.audio.unwrap().codec, "aac");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn extracts_audio_and_scales_video() {
    let dir = tempfile::tempdir().unwrap();
    let Some(tools) = tools(dir.path()) else { return };
    let logs = LoggingService::new(dir.path().join("logs"));
    let clip = dir.path().join("clip.mp4");
    make_clip(&clip, 1, "320x240");

    let audio = video_converter::convert(&tools, &logs, &request(&clip, "mp3"), CancellationToken::new(), |_| {})
        .await
        .unwrap();
    assert_eq!(audio.output, dir.path().join("clip.mp3"));
    assert_eq!(audio.mode, PlanMode::AudioEncode);
    let probe = video_converter::probe(&tools, &audio.output).await.unwrap();
    assert!(probe.video.is_none());
    assert_eq!(probe.audio.unwrap().codec, "mp3");

    let mut scaled = request(&clip, "mp4");
    scaled.options.resolution = Some(120);
    let mut seen = 0.0f64;
    let video = video_converter::convert(&tools, &logs, &scaled, CancellationToken::new(), |percent| seen = seen.max(percent))
        .await
        .unwrap();
    assert_eq!(video.mode, PlanMode::VideoReencode);
    let probe = video_converter::probe(&tools, &video.output).await.unwrap();
    let stream = probe.video.unwrap();
    assert_eq!(stream.height, 120);
    assert_eq!(stream.codec, "h264");
    assert!(seen > 0.0, "progress should have been reported");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rejects_files_that_are_not_media() {
    let dir = tempfile::tempdir().unwrap();
    let Some(tools) = tools(dir.path()) else { return };
    let text = dir.path().join("notes.txt");
    std::fs::write(&text, b"this is not a video").unwrap();
    let err = video_converter::probe(&tools, &text).await.unwrap_err();
    assert_eq!(err.code, gs_core::error::ErrorCode::CorruptMedia);
    assert!(err.suggestion.is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_removes_the_partial_file() {
    let dir = tempfile::tempdir().unwrap();
    let Some(tools) = tools(dir.path()) else { return };
    let clip = dir.path().join("long.mp4");
    make_clip(&clip, 20, "1280x720");
    let cancel = CancellationToken::new();
    let token = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(250)).await;
        token.cancel();
    });
    let err = video_converter::convert(
        &tools,
        &LoggingService::new(dir.path().join("logs")),
        &request(&clip, "webm"),
        cancel,
        |_| {},
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, gs_core::error::ErrorCode::Cancelled);
    assert!(!dir.path().join("long.webm").exists());
    let leftovers: Vec<PathBuf> = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.file_name().unwrap().to_string_lossy().contains("gsconv"))
        .collect();
    assert!(leftovers.is_empty(), "temporary files left behind: {leftovers:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn batch_conversion_reports_each_job() {
    let dir = tempfile::tempdir().unwrap();
    let Some(tools) = tools(dir.path()) else { return };
    let logs = Arc::new(LoggingService::new(dir.path().join("logs")));
    let service = ConverterService::new(tools, Arc::new(gs_core::events::NoopSink), logs);
    let first = dir.path().join("a.mp4");
    let second = dir.path().join("b.mp4");
    make_clip(&first, 1, "320x240");
    make_clip(&second, 1, "320x240");
    let out = dir.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    let mut requests = vec![request(&first, "mkv"), request(&second, "mp3")];
    for entry in &mut requests {
        entry.output_dir = Some(out.clone());
    }
    let jobs = service.submit(requests).unwrap();
    assert_eq!(jobs.len(), 2);

    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        let list = service.list();
        if list.iter().all(|job| job.status == JobStatus::Completed) {
            assert_eq!(list[0].output.as_deref(), Some(out.join("a.mkv").to_str().unwrap()));
            assert_eq!(list[1].output.as_deref(), Some(out.join("b.mp3").to_str().unwrap()));
            assert!(list.iter().all(|job| job.progress == 100.0));
            break;
        }
        assert!(std::time::Instant::now() < deadline, "jobs did not finish: {list:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(service.clear_finished(), 2);
    assert!(service.list().is_empty());
}
