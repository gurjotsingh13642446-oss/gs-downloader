//! End-to-end tests for the direct HTTP download engine against a local server.

mod common;

use common::{pattern, Harness, ServerConfig, TestServer};
use gs_core::direct_download_engine::{self as engine, DirectRequest};
use gs_core::download::{CompletedDownload, DownloadOutcome};
use gs_core::error::ErrorCode;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use url::Url;

fn request(server: &TestServer, dir: &Path, connections: u32, retries: u32) -> DirectRequest {
    DirectRequest {
        url: Url::parse(&server.url).unwrap(),
        dest_dir: dir.to_path_buf(),
        filename: None,
        reserved_name: None,
        connections,
        retries,
    }
}

fn completed(outcome: DownloadOutcome) -> CompletedDownload {
    match outcome {
        DownloadOutcome::Completed(download) => download,
        other => panic!("expected a completed download, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn single_stream_download_without_range_support() {
    let body = pattern(300 * 1024);
    let server = TestServer::start(ServerConfig {
        body: Arc::new(body.clone()),
        accept_ranges: false,
        ..Default::default()
    })
    .await;
    let harness = Harness::new();
    let ctx = harness.context("t1");
    let outcome = engine::download(&harness.http_client(), request(&server, harness.dir.path(), 4, 0), &ctx)
        .await
        .unwrap();
    let download = completed(outcome);

    assert_eq!(download.path, harness.dir.path().join("file.bin"));
    assert_eq!(download.size, body.len() as u64);
    assert_eq!(download.format, "bin");
    assert_eq!(std::fs::read(&download.path).unwrap(), body);
    assert!(!harness.dir.path().join("file.bin.part").exists());
    assert!(!harness.dir.path().join("file.bin.gsdl").exists());
    // One probe plus one data request.
    assert_eq!(server.request_count(), 2);

    let progress = harness.sink.events("queue:progress");
    assert!(!progress.is_empty());
    let last = progress.last().unwrap();
    assert_eq!(last["id"], "t1");
    assert_eq!(last["downloaded_bytes"], body.len() as u64);
    assert_eq!(last["percent"], 100.0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn segmented_download_writes_every_byte() {
    let body = pattern(3 * 1024 * 1024);
    let server = TestServer::start(ServerConfig {
        body: Arc::new(body.clone()),
        ..Default::default()
    })
    .await;
    let harness = Harness::new();
    let ctx = harness.context("t2");
    let outcome = engine::download(&harness.http_client(), request(&server, harness.dir.path(), 4, 0), &ctx)
        .await
        .unwrap();
    let download = completed(outcome);

    assert_eq!(std::fs::read(&download.path).unwrap(), body);
    let ranges = server.range_requests();
    // Probe (0-0) plus four disjoint segments that cover the file exactly.
    assert_eq!(ranges.len(), 5);
    let mut segments = ranges[1..].to_vec();
    segments.sort_by_key(|r| r.start);
    assert_eq!(segments[0].start, 0);
    assert_eq!(segments.last().unwrap().end, body.len() as u64 - 1);
    for pair in segments.windows(2) {
        assert_eq!(pair[0].end + 1, pair[1].start);
    }
    let progress = harness.sink.events("queue:progress");
    let most_connections = progress.iter().map(|p| p["connections"].as_u64().unwrap_or(0)).max().unwrap_or(0);
    assert_eq!(most_connections, 4, "four connections should have been active at once");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropped_connection_is_retried_and_resumed() {
    let body = pattern(2 * 1024 * 1024);
    let server = TestServer::start(ServerConfig {
        body: Arc::new(body.clone()),
        cut_after: Some(700 * 1024),
        cut_times: 1,
        ..Default::default()
    })
    .await;
    let harness = Harness::new();
    let ctx = harness.context("t3");
    let outcome = engine::download(&harness.http_client(), request(&server, harness.dir.path(), 1, 3), &ctx)
        .await
        .unwrap();
    let download = completed(outcome);
    assert_eq!(std::fs::read(&download.path).unwrap(), body);

    // The retry continued from where the connection dropped instead of starting over.
    let ranges = server.range_requests();
    assert!(ranges.iter().any(|r| r.start == 700 * 1024), "ranges: {ranges:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn truncated_responses_fail_after_retries_and_keep_partial_files() {
    let body = pattern(300 * 1024);
    let server = TestServer::start(ServerConfig {
        body: Arc::new(body.clone()),
        // Every response stops after 40 KB, which is always short of what was requested.
        cut_after: Some(40 * 1024),
        cut_times: 1000,
        ..Default::default()
    })
    .await;
    let harness = Harness::new();
    let ctx = harness.context("t4");
    let err = engine::download(&harness.http_client(), request(&server, harness.dir.path(), 1, 1), &ctx)
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Network);
    assert!(harness.dir.path().join("file.bin.part").exists());
    assert!(harness.dir.path().join("file.bin.gsdl").exists());
    assert!(!harness.dir.path().join("file.bin").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pause_keeps_state_and_resume_continues() {
    let body = pattern(6 * 1024 * 1024);
    let server = TestServer::start(ServerConfig {
        body: Arc::new(body.clone()),
        chunk_delay: Some(Duration::from_millis(12)),
        ..Default::default()
    })
    .await;
    let harness = Harness::new();
    let dest = harness.dir.path().to_path_buf();

    let ctx = harness.context("t5");
    let pause_flag = ctx.pause_requested.clone();
    let cancel = ctx.cancel.clone();
    let req = request(&server, &dest, 4, 0);
    let client = harness.http_client();
    let task = tokio::spawn(async move { engine::download(&client, req, &ctx).await.unwrap() });
    while server.request_count() < 3 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(120)).await;
    pause_flag.store(true, Ordering::SeqCst);
    cancel.cancel();
    let outcome = task.await.unwrap();
    assert!(matches!(outcome, DownloadOutcome::Paused), "got {outcome:?}");

    let part = dest.join("file.bin.part");
    let state = dest.join("file.bin.gsdl");
    assert!(part.exists() && state.exists());
    let partial_size = std::fs::metadata(&part).unwrap().len();
    assert_eq!(partial_size, body.len() as u64, "the file is preallocated");
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
    let saved_bytes: u64 = saved["segments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["done"].as_u64().unwrap())
        .sum();
    assert!(saved_bytes > 0 && saved_bytes < body.len() as u64, "saved {saved_bytes}");

    // Resume with the name the first run reserved.
    let ctx2 = harness.context("t5");
    let mut req2 = request(&server, &dest, 4, 0);
    req2.reserved_name = Some("file.bin".into());
    let before = server.range_requests().len();
    let outcome = engine::download(&harness.http_client(), req2, &ctx2).await.unwrap();
    let download = completed(outcome);
    assert_eq!(std::fs::read(&download.path).unwrap(), body);
    assert!(!part.exists() && !state.exists());

    // The resumed connections asked for ranges that start after zero (ignoring the
    // one-byte probe request).
    let resumed: Vec<_> = server.range_requests()[before..]
        .iter()
        .copied()
        .filter(|r| !(r.start == 0 && r.end == 0))
        .collect();
    assert!(!resumed.is_empty());
    assert!(resumed.iter().all(|r| r.end > r.start));
    assert!(resumed.iter().any(|r| r.start > 0), "resumed ranges: {resumed:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_removes_partial_files() {
    let body = pattern(4 * 1024 * 1024);
    let server = TestServer::start(ServerConfig {
        body: Arc::new(body.clone()),
        chunk_delay: Some(Duration::from_millis(10)),
        ..Default::default()
    })
    .await;
    let harness = Harness::new();
    let dest = harness.dir.path().to_path_buf();
    let ctx = harness.context("t6");
    let cancel = ctx.cancel.clone();
    let client = harness.http_client();
    let req = request(&server, &dest, 2, 0);
    let task = tokio::spawn(async move { engine::download(&client, req, &ctx).await.unwrap() });
    while server.request_count() < 2 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    cancel.cancel();
    let outcome = task.await.unwrap();
    assert!(matches!(outcome, DownloadOutcome::Cancelled), "got {outcome:?}");
    assert!(!dest.join("file.bin.part").exists());
    assert!(!dest.join("file.bin.gsdl").exists());
    assert!(!dest.join("file.bin").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn server_file_name_is_used_and_sanitised() {
    let server = TestServer::start(ServerConfig {
        body: Arc::new(pattern(2048)),
        disposition: Some("attachment; filename=\"../../evil name.zip\"".into()),
        ..Default::default()
    })
    .await;
    let harness = Harness::new();
    let ctx = harness.context("t7");
    let outcome = engine::download(&harness.http_client(), request(&server, harness.dir.path(), 1, 0), &ctx)
        .await
        .unwrap();
    let download = completed(outcome);
    assert_eq!(download.path, harness.dir.path().join("_.._evil name.zip"));
    assert_eq!(download.format, "zip");
    assert_eq!(ctx.reserved_name().as_deref(), Some("_.._evil name.zip"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn manual_file_name_overrides_the_server() {
    let server = TestServer::start(ServerConfig {
        body: Arc::new(pattern(2048)),
        ..Default::default()
    })
    .await;
    let harness = Harness::new();
    let ctx = harness.context("t8");
    let mut req = request(&server, harness.dir.path(), 1, 0);
    req.filename = Some("My Report: final?.pdf".into());
    let download = completed(engine::download(&harness.http_client(), req, &ctx).await.unwrap());
    assert_eq!(download.path, harness.dir.path().join("My Report_ final_.pdf"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn existing_files_are_never_overwritten() {
    let server = TestServer::start(ServerConfig {
        body: Arc::new(pattern(2048)),
        ..Default::default()
    })
    .await;
    let harness = Harness::new();
    std::fs::write(harness.dir.path().join("file.bin"), b"precious").unwrap();
    let ctx = harness.context("t9");
    let download = completed(
        engine::download(&harness.http_client(), request(&server, harness.dir.path(), 1, 0), &ctx)
            .await
            .unwrap(),
    );
    assert_eq!(download.path, harness.dir.path().join("file (1).bin"));
    assert_eq!(std::fs::read(harness.dir.path().join("file.bin")).unwrap(), b"precious");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_file_reports_not_found() {
    let server = TestServer::start(ServerConfig {
        body: Arc::new(pattern(10)),
        status_override: Some(404),
        ..Default::default()
    })
    .await;
    let harness = Harness::new();
    let ctx = harness.context("t10");
    let err = engine::download(&harness.http_client(), request(&server, harness.dir.path(), 1, 2), &ctx)
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::FileNotFound);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn temporary_server_errors_are_retried() {
    let server = TestServer::start(ServerConfig {
        body: Arc::new(pattern(64 * 1024)),
        fail_first: 2,
        ..Default::default()
    })
    .await;
    let harness = Harness::new();
    let ctx = harness.context("t11");
    let download = completed(
        engine::download(&harness.http_client(), request(&server, harness.dir.path(), 1, 3), &ctx)
            .await
            .unwrap(),
    );
    assert_eq!(std::fs::read(&download.path).unwrap().len(), 64 * 1024);
    assert!(server.request_count() >= 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn falls_back_to_a_single_stream_when_ranges_stop_working() {
    let body = pattern(3 * 1024 * 1024);
    let server = TestServer::start(ServerConfig {
        body: Arc::new(body.clone()),
        // Only the probe and the first segment get a proper 206.
        range_budget: Some(2),
        ..Default::default()
    })
    .await;
    let harness = Harness::new();
    let ctx = harness.context("t12");
    let download = completed(
        engine::download(&harness.http_client(), request(&server, harness.dir.path(), 4, 0), &ctx)
            .await
            .unwrap(),
    );
    assert_eq!(std::fs::read(&download.path).unwrap(), body);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn speed_limit_is_enforced() {
    let server = TestServer::start(ServerConfig {
        body: Arc::new(pattern(400 * 1024)),
        ..Default::default()
    })
    .await;
    let harness = Harness::new();
    // Build the client and context first so that one-time setup does not count as
    // transfer time.
    let ctx = harness.context("t13");
    let client = harness.http_client();
    harness.limiter.set_rate(Some(400_000));
    let started = Instant::now();
    let download = completed(
        engine::download(&client, request(&server, harness.dir.path(), 1, 0), &ctx)
            .await
            .unwrap(),
    );
    let elapsed = started.elapsed();
    assert_eq!(std::fs::read(&download.path).unwrap().len(), 400 * 1024);
    // 400 KB at 400 KB/s, minus the 100 KB burst allowance.
    assert!(elapsed >= Duration::from_millis(650), "400 KB at 400 KB/s took only {elapsed:?}");
    assert!(elapsed < Duration::from_secs(4), "took {elapsed:?}");
}
