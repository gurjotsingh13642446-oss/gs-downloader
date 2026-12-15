//! Tests for the yt-dlp updater against a local server.

mod common;

use common::{pattern, Harness, ServerConfig, TestServer};
use gs_core::error::ErrorCode;
use gs_core::tool_updater::ToolUpdater;
use sha2::{Digest, Sha256};
use std::sync::Arc;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `scheme://host:port` of a test server URL.
fn origin(url: &str) -> String {
    url.split('/').take(3).collect::<Vec<_>>().join("/")
}

fn updater(harness: &Harness, files: &TestServer, latest_url: &str) -> Arc<ToolUpdater> {
    let tools = Arc::new(gs_core::tools::ToolResolver::new(
        harness.dir.path().join("exe"),
        Some(harness.dir.path().join("user-tools")),
        harness.logs.clone(),
    ));
    ToolUpdater::with_urls(harness.http_client(), tools, harness.logs.clone(), latest_url, &origin(&files.url))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reads_the_latest_version_and_verifies_the_download() {
    let harness = Harness::new();
    let binary = pattern(64 * 1024);
    let digest = hex(&Sha256::digest(&binary));
    let sums = format!("{digest}  yt-dlp.exe\n0000  yt-dlp\n");
    let files = TestServer::start(ServerConfig {
        body: Arc::new(binary.clone()),
        path: "/2026.12.12/yt-dlp.exe".into(),
        extra: vec![("/2026.12.12/SHA2-256SUMS".into(), Arc::new(sums.into_bytes()))],
        ..Default::default()
    })
    .await;
    let latest = TestServer::start(ServerConfig {
        redirect_to: Some("https://github.com/yt-dlp/yt-dlp/releases/tag/2026.12.12".into()),
        ..Default::default()
    })
    .await;
    let updater = updater(&harness, &files, &format!("{}/latest", origin(&latest.url)));

    assert_eq!(updater.latest_version().await.unwrap(), "2026.12.12");
    let info = updater.check().await.unwrap();
    assert_eq!(info.latest_version.as_deref(), Some("2026.12.12"));
       // A machine may already have yt-dlp installed (CI puts it on PATH), so the flag
    // is checked against whatever version was found instead of assuming none.
    assert_eq!(info.update_available, info.current_version.as_deref() != Some("2026.12.12"));
    assert_eq!(info.supported, cfg!(windows));

    let mut progress = Vec::new();
    let bytes = updater
        .download_verified("2026.12.12", "yt-dlp.exe", |downloaded, total| progress.push((downloaded, total)))
        .await
        .unwrap();
    assert_eq!(bytes, binary);
      // Installing is a Windows-only operation.
    #[cfg(not(windows))]
    {
        let err = updater.update(|_, _| {}).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::NotSupported);
    }
    // On Windows the verified bytes really land in the user tools folder.
    #[cfg(windows)]
    {
        let tag = updater.update(|_, _| {}).await.unwrap();
        assert_eq!(tag, "2026.12.12");
        let installed = harness.dir.path().join("user-tools").join("yt-dlp.exe");
        assert_eq!(std::fs::read(&installed).unwrap(), binary);
    }
    // Installing is a Windows-only operation.
    let err = updater.update(|_, _| {}).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::NotSupported);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refuses_a_download_that_does_not_match_the_checksum() {
    let harness = Harness::new();
    let sums = format!("{}  yt-dlp.exe\n", "0".repeat(64));
    let files = TestServer::start(ServerConfig {
        body: Arc::new(pattern(4096)),
        path: "/2026.12.12/yt-dlp.exe".into(),
        extra: vec![("/2026.12.12/SHA2-256SUMS".into(), Arc::new(sums.into_bytes()))],
        ..Default::default()
    })
    .await;
    let updater = updater(&harness, &files, "http://127.0.0.1:1/latest");
    let err = updater.download_verified("2026.12.12", "yt-dlp.exe", |_, _| {}).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::UpdateFailed);
    assert!(err.message.contains("did not match"), "{}", err.message);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refuses_when_the_checksum_file_is_missing() {
    let harness = Harness::new();
    let files = TestServer::start(ServerConfig {
        body: Arc::new(pattern(1024)),
        path: "/2026.12.12/yt-dlp.exe".into(),
        ..Default::default()
    })
    .await;
    let updater = updater(&harness, &files, "http://127.0.0.1:1/latest");
    let err = updater.download_verified("2026.12.12", "yt-dlp.exe", |_, _| {}).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::UpdateFailed);
    assert!(err.message.contains("checksum"), "{}", err.message);
}
