//! End-to-end tests for the download queue against a local HTTP server.

mod common;

use common::{pattern, http_client, Harness, Recorder, ServerConfig, TestServer};
use gs_core::destination_manager::DestinationManager;
use gs_core::download_history::HistoryService;
use gs_core::download_queue::{DownloadQueue, ItemStatus, NewQueueItem, QueueItem};
use gs_core::error::AppResult;
use gs_core::logging_service::LoggingService;
use gs_core::notification_service::NotificationService;
use gs_core::platform::PlatformOps;
use gs_core::settings_manager::SettingsManager;
use gs_core::source_adapters::AdapterRegistry;
use gs_core::speed_limiter::SpeedLimiter;
use gs_core::storage::Database;
use gs_core::thumbnail_cache::ThumbnailCache;
use gs_core::tools::ToolResolver;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
struct FakePlatform {
    native: Mutex<Vec<String>>,
}

impl PlatformOps for FakePlatform {
    fn open_file(&self, _path: &Path) -> AppResult<()> {
        Ok(())
    }
    fn reveal_in_folder(&self, _path: &Path) -> AppResult<()> {
        Ok(())
    }
    fn open_folder(&self, _path: &Path) -> AppResult<()> {
        Ok(())
    }
    fn show_native_notification(&self, title: &str, _body: &str) {
        self.native.lock().unwrap().push(title.to_string());
    }
    fn read_clipboard_text(&self) -> Option<String> {
        None
    }
    fn pick_folder(&self, _title: &str, _start_dir: Option<&Path>) -> AppResult<Option<PathBuf>> {
        Ok(None)
    }
    fn pick_files(&self, _title: &str, _extensions: &[&str]) -> AppResult<Vec<PathBuf>> {
        Ok(Vec::new())
    }
    fn pick_file(&self, _title: &str, _extensions: &[&str]) -> AppResult<Option<PathBuf>> {
        Ok(None)
    }
}

struct QueueHarness {
    dir: tempfile::TempDir,
    queue: Arc<DownloadQueue>,
    history: Arc<HistoryService>,
    settings: Arc<SettingsManager>,
    sink: Arc<Recorder>,
    platform: Arc<FakePlatform>,
    downloads: PathBuf,
}

impl QueueHarness {
    fn new() -> Self {
        let harness = Harness::new();
        let dir = harness.dir;
        let sink = harness.sink;
        let downloads = dir.path().join("downloads");
        std::fs::create_dir_all(&downloads).unwrap();
        let db = Arc::new(Database::open(&dir.path().join("data.db")).unwrap());
        let logs = Arc::new(LoggingService::new(dir.path().join("logs")));
        let event_sink: Arc<dyn gs_core::events::EventSink> = sink.clone();
        let settings = SettingsManager::load(db.clone(), event_sink.clone(), logs.clone()).unwrap();
        let history = HistoryService::new(db.clone(), event_sink.clone(), logs.clone());
        let destinations = DestinationManager::new(settings.clone());
        let platform = Arc::new(FakePlatform::default());
        let notifications = NotificationService::new(settings.clone(), event_sink.clone(), platform.clone(), logs.clone());
        let tools = Arc::new(ToolResolver::new(dir.path().join("exe"), None, logs.clone()));
        let thumbnails = ThumbnailCache::new(dir.path().join("cache/thumbnails"), http_client());
        let queue = DownloadQueue::new(
            db,
            settings.clone(),
            tools,
            event_sink,
            logs,
            notifications,
            history.clone(),
            destinations,
            Arc::new(AdapterRegistry::new()),
            thumbnails,
            http_client(),
            Arc::new(SpeedLimiter::new()),
        );
        Self {
            dir,
            queue,
            history,
            settings,
            sink,
            platform,
            downloads,
        }
    }

    fn item(&self, url: &str) -> NewQueueItem {
        NewQueueItem {
            url: url.to_string(),
            dest_dir: Some(self.downloads.display().to_string()),
            manual_filename: None,
            info: None,
            selection: None,
            advanced: None,
            force_direct: false,
        }
    }

    async fn wait_for(&self, id: &str, status: ItemStatus) -> QueueItem {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(item) = self.queue.get(id) {
                if item.status == status {
                    return item;
                }
            }
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for {status:?}; items: {:?}",
                self.queue.list().iter().map(|i| (i.id.clone(), i.status, i.error.clone(), i.progress.clone())).collect::<Vec<_>>()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Highest number of simultaneously active items, according to the emitted events.
    fn peak_concurrency(&self) -> usize {
        let mut active: HashMap<String, bool> = HashMap::new();
        let mut peak = 0;
        for event in self.sink.events("queue:item") {
            let Some(item) = event.get("item").filter(|item| !item.is_null()) else {
                continue;
            };
            let id = item["id"].as_str().unwrap_or_default().to_string();
            match item["status"].as_str() {
                Some("active") => {
                    active.insert(id, true);
                    peak = peak.max(active.len());
                }
                Some(_) => {
                    active.remove(&id);
                }
                None => {}
            }
        }
        peak
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn downloads_run_through_the_scheduler_with_a_concurrency_limit() {
    let body = pattern(512 * 1024);
    let server = TestServer::start(ServerConfig {
        body: Arc::new(body.clone()),
        chunk_delay: Some(Duration::from_millis(40)),
        ..Default::default()
    })
    .await;
    let harness = QueueHarness::new();
    harness
        .settings
        .patch(&serde_json::json!({"downloads": {"max_simultaneous": 2}}))
        .unwrap();
    harness.queue.start().unwrap();

    let items = harness
        .queue
        .add((0..4).map(|_| harness.item(&server.url)).collect())
        .await
        .unwrap();
    assert_eq!(items.len(), 4);
    for item in &items {
        assert_eq!(item.kind, "direct");
        assert_eq!(item.title, "file.bin");
        // The scheduler may already have picked the first items up.
        assert!(matches!(item.status, ItemStatus::Queued | ItemStatus::Active));
    }

    for item in &items {
        let done = harness.wait_for(&item.id, ItemStatus::Completed).await;
        assert_eq!(done.file_size, Some(body.len() as u64));
        let path = PathBuf::from(done.file_path.unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), body);
    }

    // Four files with the same name were saved without overwriting each other.
    for name in ["file.bin", "file (1).bin", "file (2).bin", "file (3).bin"] {
        assert!(harness.downloads.join(name).is_file(), "{name} is missing");
    }
    let peak = harness.peak_concurrency();
    assert_eq!(peak, 2, "the limit of two simultaneous downloads must be reached and respected");

    let stats = harness.queue.stats();
    assert_eq!((stats.active, stats.queued, stats.completed, stats.total), (0, 0, 4, 4));
    assert_eq!(harness.history.list(&Default::default()).unwrap().total, 4);

    let notifications = harness.sink.events("notification:new");
    assert_eq!(notifications.iter().filter(|n| n["kind"] == "download_started").count(), 4);
    assert_eq!(notifications.iter().filter(|n| n["kind"] == "download_completed").count(), 4);
    assert_eq!(notifications.iter().filter(|n| n["kind"] == "queue_empty").count(), 1);
    assert_eq!(harness.platform.native.lock().unwrap().len(), 9);

    // Clearing removes the entries but never the downloaded files.
    assert_eq!(harness.queue.clear().unwrap(), 4);
    assert!(harness.queue.list().is_empty());
    assert!(harness.downloads.join("file.bin").is_file());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pause_resume_and_cancel() {
    let body = pattern(2 * 1024 * 1024);
    let server = TestServer::start(ServerConfig {
        body: Arc::new(body.clone()),
        chunk_delay: Some(Duration::from_millis(60)),
        ..Default::default()
    })
    .await;
    let harness = QueueHarness::new();
    harness.queue.start().unwrap();

    let item = harness.queue.add(vec![harness.item(&server.url)]).await.unwrap().remove(0);
    harness.wait_for(&item.id, ItemStatus::Active).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    harness.queue.pause(&item.id).unwrap();
    let paused = harness.wait_for(&item.id, ItemStatus::Paused).await;
    assert!(paused.filename.is_some(), "the reserved name is stored for resuming");
    assert!(harness.downloads.join("file.bin.part").exists());
    assert!(harness.downloads.join("file.bin.gsdl").exists());
    assert!(!harness.downloads.join("file.bin").exists());

    harness.queue.resume(&item.id).unwrap();
    let done = harness.wait_for(&item.id, ItemStatus::Completed).await;
    assert_eq!(std::fs::read(done.file_path.unwrap()).unwrap(), body);
    assert!(!harness.downloads.join("file.bin.part").exists());

    let second = harness.queue.add(vec![harness.item(&server.url)]).await.unwrap().remove(0);
    harness.wait_for(&second.id, ItemStatus::Active).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    harness.queue.cancel(&second.id).unwrap();
    let cancelled = harness.wait_for(&second.id, ItemStatus::Cancelled).await;
    assert!(cancelled.file_path.is_none());
    assert!(!harness.downloads.join("file (1).bin.part").exists());
    let history = harness.history.list(&Default::default()).unwrap();
    assert_eq!(history.total, 2);
    assert!(history.items.iter().any(|entry| entry.status == "cancelled"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_downloads_report_the_error_and_can_be_retried() {
    let server = TestServer::start(ServerConfig {
        body: Arc::new(pattern(64 * 1024)),
        // The first request (metadata when the item is added) succeeds; the download
        // itself then hits a server error.
        fail_skip: 1,
        fail_first: 1,
        ..Default::default()
    })
    .await;
    let harness = QueueHarness::new();
    harness
        .settings
        .patch(&serde_json::json!({"downloads": {"auto_retries": 0}}))
        .unwrap();
    harness.queue.start().unwrap();

    let item = harness.queue.add(vec![harness.item(&server.url)]).await.unwrap().remove(0);
    let failed = harness.wait_for(&item.id, ItemStatus::Failed).await;
    let error = failed.error.expect("a failure carries an error");
    assert_eq!(error.code, gs_core::error::ErrorCode::Network);
    assert!(error.suggestion.is_some());
    assert_eq!(harness.history.list(&Default::default()).unwrap().items[0].status, "failed");

    harness.queue.retry(&item.id).unwrap();
    let done = harness.wait_for(&item.id, ItemStatus::Completed).await;
    assert!(done.error.is_none());
    assert!(harness.downloads.join("file.bin").is_file());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queue_survives_a_restart() {
    let body = pattern(128 * 1024);
    let server = TestServer::start(ServerConfig {
        body: Arc::new(body.clone()),
        ..Default::default()
    })
    .await;
    let harness = QueueHarness::new();
    // Queue items without a running scheduler, then "restart" with a fresh queue.
    let items = harness
        .queue
        .add(vec![harness.item(&server.url), harness.item(&server.url)])
        .await
        .unwrap();
    assert_eq!(harness.queue.stats().queued, 2);
    drop(harness.queue);

    let event_sink: Arc<dyn gs_core::events::EventSink> = harness.sink.clone();
    let db = Arc::new(Database::open(&harness.dir.path().join("data.db")).unwrap());
    let logs = Arc::new(LoggingService::new(harness.dir.path().join("logs")));
    let settings = SettingsManager::load(db.clone(), event_sink.clone(), logs.clone()).unwrap();
    let history = HistoryService::new(db.clone(), event_sink.clone(), logs.clone());
    let destinations = DestinationManager::new(settings.clone());
    let platform: Arc<dyn PlatformOps> = Arc::new(FakePlatform::default());
    let notifications = NotificationService::new(settings.clone(), event_sink.clone(), platform, logs.clone());
    let tools = Arc::new(ToolResolver::new(harness.dir.path().join("exe"), None, logs.clone()));
    let thumbnails = ThumbnailCache::new(harness.dir.path().join("cache/thumbnails"), http_client());
    let queue = DownloadQueue::new(
        db,
        settings,
        tools,
        event_sink,
        logs,
        notifications,
        history,
        destinations,
        Arc::new(AdapterRegistry::new()),
        thumbnails,
        http_client(),
        Arc::new(SpeedLimiter::new()),
    );
    assert_eq!(queue.start().unwrap(), 2, "both items are restored");

    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while queue.stats().completed < 2 {
        assert!(
            std::time::Instant::now() < deadline,
            "restored downloads did not finish; items: {:?}",
            queue.list().iter().map(|i| (i.id.clone(), i.status, i.error.clone(), i.progress.clone())).collect::<Vec<_>>()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let restored: Vec<String> = queue.list().into_iter().map(|item| item.id).collect();
    for item in &items {
        assert!(restored.contains(&item.id));
    }
    assert_eq!(std::fs::read(harness.downloads.join("file.bin")).unwrap(), body);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn items_can_be_reordered_and_removed() {
    let harness = QueueHarness::new();
    let items = harness
        .queue
        .add((0..3).map(|_| harness.item("https://example.invalid/a.bin")).collect())
        .await;
    // The unreachable host cannot be probed, so nothing is queued: add by hand instead.
    assert!(items.is_err());

    let server_url = "http://127.0.0.1:1/file.bin";
    let added = harness
        .queue
        .add(vec![harness.item(server_url), harness.item(server_url), harness.item(server_url)])
        .await;
    assert!(added.is_err(), "no server is listening on port 1");

    // Reordering and removal work on the persisted rows even without a scheduler.
    let db = Arc::new(Database::open(&harness.dir.path().join("data.db")).unwrap());
    let logs = Arc::new(LoggingService::new(harness.dir.path().join("logs")));
    let event_sink: Arc<dyn gs_core::events::EventSink> = harness.sink.clone();
    let settings = SettingsManager::load(db.clone(), event_sink.clone(), logs.clone()).unwrap();
    let history = HistoryService::new(db.clone(), event_sink.clone(), logs.clone());
    let destinations = DestinationManager::new(settings.clone());
    let platform: Arc<dyn PlatformOps> = Arc::new(FakePlatform::default());
    let notifications = NotificationService::new(settings.clone(), event_sink.clone(), platform, logs.clone());
    let tools = Arc::new(ToolResolver::new(harness.dir.path().join("exe"), None, logs.clone()));
    let thumbnails = ThumbnailCache::new(harness.dir.path().join("cache/thumbnails"), http_client());
    let queue = DownloadQueue::new(
        db,
        settings,
        tools,
        event_sink,
        logs,
        notifications,
        history,
        destinations,
        Arc::new(AdapterRegistry::new()),
        thumbnails,
        http_client(),
        Arc::new(SpeedLimiter::new()),
    );
    let before: Vec<String> = queue.list().into_iter().map(|item| item.id).collect();
    assert!(before.is_empty(), "nothing could be queued against an unreachable server");

    // Exercise ordering directly through the public API on a server that is up.
    let server = TestServer::start(ServerConfig {
        body: Arc::new(pattern(1024)),
        ..Default::default()
    })
    .await;
    let added = queue
        .add(vec![harness.item(&server.url), harness.item(&server.url), harness.item(&server.url)])
        .await
        .unwrap();
    let ids: Vec<String> = added.iter().map(|item| item.id.clone()).collect();
    queue.move_item(&ids[2], "top").unwrap();
    let order: Vec<String> = queue.list().into_iter().map(|item| item.id).collect();
    assert_eq!(order, vec![ids[2].clone(), ids[0].clone(), ids[1].clone()]);
    queue.move_item(&ids[2], "down").unwrap();
    let order: Vec<String> = queue.list().into_iter().map(|item| item.id).collect();
    assert_eq!(order, vec![ids[0].clone(), ids[2].clone(), ids[1].clone()]);
    queue.move_item(&ids[1], "bottom").unwrap();
    let order: Vec<String> = queue.list().into_iter().map(|item| item.id).collect();
    assert_eq!(order, vec![ids[0].clone(), ids[2].clone(), ids[1].clone()]);

    queue.remove(&ids[0]).unwrap();
    assert_eq!(queue.list().len(), 2);
    assert!(queue.remove("missing").is_err());
}
