//! End-to-end tests for the yt-dlp media engine against a local server.
//!
//! They need a yt-dlp executable; set `GS_TEST_YTDLP` to its path. The tests are
//! skipped when it is not set.

mod common;

use common::{Harness, ServerConfig, TestServer};
use gs_core::download::DownloadOutcome;
use gs_core::downloader_engine;
use gs_core::format_selector::{resolve_selection, AdvancedOptions, FormatSelection, SelectionMode};
use gs_core::media_metadata::MediaKind;
use gs_core::security::url::validate_url;
use gs_core::source_adapters::{ytdlp::YtDlpAdapter, AdapterContext, SourceAdapter};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use url::Url;

fn ytdlp() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("GS_TEST_YTDLP")?);
    if !path.is_file() {
        return None;
    }
    // Every tool resolver in this process (including the download context's) finds it.
    std::env::set_var("GS_YTDLP_PATH", &path);
    Some(path)
}

fn single_stream() -> gs_core::media_metadata::MediaFormat {
    gs_core::media_metadata::MediaFormat {
        format_id: "0".into(),
        ext: "mp4".into(),
        kind: gs_core::media_metadata::FormatKind::Video,
        width: None,
        height: None,
        fps: None,
        vcodec: None,
        acodec: None,
        video_bitrate_kbps: None,
        audio_bitrate_kbps: None,
        total_bitrate_kbps: None,
        filesize: None,
        filesize_approx: None,
        language: None,
        note: None,
        protocol: None,
        dynamic_range: None,
        drm: false,
    }
}

fn make_clip(path: &Path) -> Vec<u8> {
    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner", "-loglevel", "error", "-y",
            "-f", "lavfi", "-i", "testsrc2=size=320x240:rate=24",
            "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100",
            "-t", "2", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p",
            "-c:a", "aac", "-b:a", "96k",
        ])
        .arg(path)
        .status()
        .expect("ffmpeg runs");
    assert!(status.success());
    std::fs::read(path).unwrap()
}

fn adapter_context(harness: &Harness) -> AdapterContext {
    let mut resolver = gs_core::tools::ToolResolver::new(harness.dir.path().join("exe"), None, harness.logs.clone());
    resolver.set_override(gs_core::tools::ToolKind::YtDlp, ytdlp());
    let tools = Arc::new(resolver);
    AdapterContext {
        tools,
        http: harness.http_client(),
        logs: harness.logs.clone(),
        cache_dir: harness.dir.path().join("cache"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reads_metadata_and_downloads_media() {
    let Some(_) = ytdlp() else { return };
    let harness = Harness::new();
    let clip = harness.dir.path().join("source.mp4");
    let body = make_clip(&clip);
    let server = TestServer::start(ServerConfig {
        body: Arc::new(body.clone()),
        path: "/video.mp4".into(),
        content_type: Some("video/mp4".into()),
        ..Default::default()
    })
    .await;

    let adapter = YtDlpAdapter;
    let url = validate_url(&server.url).unwrap();
    let info = adapter.fetch_metadata(&url, &adapter_context(&harness)).await.unwrap();
    assert_eq!(info.kind, MediaKind::Video);
    assert_eq!(info.title, "video");
    assert_eq!(info.platform_id, "generic");
    assert!(!info.formats.is_empty());
    assert!(info.qualities.iter().any(|quality| quality.key == "best"));

    let resolved = resolve_selection(&info, &FormatSelection::default()).unwrap();
    let dest = harness.dir.path().join("downloads");
    std::fs::create_dir_all(&dest).unwrap();
    let ctx = harness.context("media-1");
    let request = gs_core::download::MediaDownloadRequest {
        id: "media-1".into(),
        url: url.clone(),
        dest_dir: dest.clone(),
        filename_base: Some("My Clip".into()),
        manual_filename: None,
        reserved_name: None,
        selection: FormatSelection::default(),
        resolved: resolved.clone(),
        advanced: AdvancedOptions::default(),
        speed_limit_bps: None,
        connections: 1,
        retries: 1,
    };
    let outcome = downloader_engine::download(request, &ctx).await.unwrap();
    let done = match outcome {
        DownloadOutcome::Completed(done) => done,
        other => panic!("expected completion, got {other:?}"),
    };
    assert_eq!(done.path, dest.join("My Clip.mp4"));
    assert_eq!(done.size, body.len() as u64);
    assert_eq!(std::fs::read(&done.path).unwrap(), body);
    assert_eq!(ctx.reserved_name().as_deref(), Some("My Clip"));

    let progress = harness.sink.events("queue:progress");
    assert!(progress.iter().any(|event| event["stage"] == "downloading"));
    assert_eq!(progress.last().unwrap()["stage"], "done");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn extracts_audio_with_ffmpeg() {
    let Some(_) = ytdlp() else { return };
    let harness = Harness::new();
    let clip = harness.dir.path().join("source.mp4");
    let body = make_clip(&clip);
    let server = TestServer::start(ServerConfig {
        body: Arc::new(body),
        path: "/video.mp4".into(),
        content_type: Some("video/mp4".into()),
        ..Default::default()
    })
    .await;
    let adapter = YtDlpAdapter;
    let url = validate_url(&server.url).unwrap();
    let info = adapter.fetch_metadata(&url, &adapter_context(&harness)).await.unwrap();
    let selection = FormatSelection {
        mode: SelectionMode::AudioOnly,
        audio_format: "mp3".into(),
        audio_bitrate_kbps: 128,
        ..Default::default()
    };
    let resolved = resolve_selection(&info, &selection).unwrap();
    let dest = harness.dir.path().join("downloads");
    std::fs::create_dir_all(&dest).unwrap();
    let ctx = harness.context("media-2");
    let request = gs_core::download::MediaDownloadRequest {
        id: "media-2".into(),
        url,
        dest_dir: dest.clone(),
        filename_base: Some("Audio".into()),
        manual_filename: None,
        reserved_name: None,
        selection,
        resolved,
        advanced: AdvancedOptions::default(),
        speed_limit_bps: None,
        connections: 1,
        retries: 1,
    };
    let outcome = downloader_engine::download(request, &ctx).await.unwrap();
    let done = match outcome {
        DownloadOutcome::Completed(done) => done,
        other => panic!("expected completion, got {other:?}"),
    };
    assert_eq!(done.path, dest.join("Audio.mp3"));
    assert!(done.size > 1000);
    // The extraction ran through FFmpeg: the file is real MP3 audio.
    let probe = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "stream=codec_type,codec_name", "-of", "csv=p=0"])
        .arg(&done.path)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&probe.stdout);
    assert!(text.contains("mp3,audio"), "unexpected streams: {text}");
    assert!(!text.contains("video"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unsupported_links_report_a_clear_error() {
    let Some(_) = ytdlp() else { return };
    let harness = Harness::new();
    let server = TestServer::start(ServerConfig {
        body: Arc::new(b"<html><body>not media</body></html>".to_vec()),
        path: "/page".into(),
        content_type: Some("text/html".into()),
        ..Default::default()
    })
    .await;
    let adapter = YtDlpAdapter;
    let url = Url::parse(&server.url).unwrap();
    let err = adapter.fetch_metadata(&url, &adapter_context(&harness)).await.unwrap_err();
    assert!(
        matches!(err.code, gs_core::error::ErrorCode::UnsupportedSite | gs_core::error::ErrorCode::MediaUnavailable),
        "unexpected error: {err:?}"
    );
    assert!(err.suggestion.is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn subtitles_are_reported_when_the_source_has_none() {
    let Some(_) = ytdlp() else { return };
    let harness = Harness::new();
    let clip = harness.dir.path().join("source.mp4");
    let body = make_clip(&clip);
    let server = TestServer::start(ServerConfig {
        body: Arc::new(body),
        path: "/video.mp4".into(),
        content_type: Some("video/mp4".into()),
        ..Default::default()
    })
    .await;
    let adapter = YtDlpAdapter;
    let dest = harness.dir.path().join("subs");
    std::fs::create_dir_all(&dest).unwrap();
    let err = adapter
        .download_subtitles(
            gs_core::download::SubtitleRequest {
                url: Url::parse(&server.url).unwrap(),
                dest_dir: dest,
                filename_base: "video".into(),
                languages: vec!["en".into()],
                format: Some("srt".into()),
                automatic: false,
            },
            &adapter_context(&harness),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, gs_core::error::ErrorCode::MediaUnavailable);
    // Nothing may be left behind in the destination.
    assert_eq!(std::fs::read_dir(harness.dir.path().join("subs")).unwrap().count(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pausing_keeps_the_partial_file_and_resuming_finishes() {
    let Some(_) = ytdlp() else { return };
    let harness = Harness::new();
    let clip = harness.dir.path().join("source.mp4");
    let body = make_clip(&clip);
    let padded = body.iter().copied().cycle().take(body.len() * 40).collect::<Vec<u8>>();
    let server = TestServer::start(ServerConfig {
        body: Arc::new(padded.clone()),
        path: "/video.mp4".into(),
        content_type: Some("video/mp4".into()),
        chunk_size: 16 * 1024,
        chunk_delay: Some(Duration::from_millis(20)),
        ..Default::default()
    })
    .await;
    let url = validate_url(&server.url).unwrap();
    let dest = harness.dir.path().join("downloads");
    std::fs::create_dir_all(&dest).unwrap();
    let resolved = resolve_selection(
        &gs_core::media_metadata::MediaInfo {
            kind: MediaKind::Video,
            formats: vec![single_stream()],
            ..Default::default()
        },
        &FormatSelection::default(),
    )
    .unwrap();
    let make_request = |reserved: Option<String>| gs_core::download::MediaDownloadRequest {
        id: "media-3".into(),
        url: url.clone(),
        dest_dir: dest.clone(),
        filename_base: Some("Big".into()),
        manual_filename: None,
        reserved_name: reserved,
        selection: FormatSelection::default(),
        resolved: resolved.clone(),
        advanced: AdvancedOptions::default(),
        speed_limit_bps: None,
        connections: 1,
        retries: 0,
    };

    let ctx = harness.context("media-3");
    let cancel = ctx.cancel.clone();
    let pause = ctx.pause_requested.clone();
    let request = make_request(None);
    let task = tokio::spawn(async move { downloader_engine::download(request, &ctx).await.unwrap() });
    // Wait until yt-dlp has started writing, then pause.
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while !dest.join("Big.mp4.part").exists() {
        assert!(std::time::Instant::now() < deadline, "download did not start");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(120)).await;
    pause.store(true, std::sync::atomic::Ordering::SeqCst);
    cancel.cancel();
    assert!(matches!(task.await.unwrap(), DownloadOutcome::Paused));
    assert!(dest.join("Big.mp4.part").exists());
    assert!(!dest.join("Big.mp4").exists());

    let ctx2 = harness.context("media-3");
    let outcome = downloader_engine::download(make_request(Some("Big".into())), &ctx2).await.unwrap();
    let done = match outcome {
        DownloadOutcome::Completed(done) => done,
        other => panic!("expected completion, got {other:?}"),
    };
    assert_eq!(done.size, padded.len() as u64);
    assert!(!dest.join("Big.mp4.part").exists());
}
