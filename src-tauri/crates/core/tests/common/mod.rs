//! A tiny HTTP/1.1 test server with full control over ranges, failures and pacing.
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Clone)]
pub struct ServerConfig {
    pub body: Arc<Vec<u8>>,
    /// Path of the main resource the server exposes.
    pub path: String,
    /// Additional resources as `(path, body)`.
    pub extra: Vec<(String, Arc<Vec<u8>>)>,
    /// When set, every request is answered with a redirect to this location.
    pub redirect_to: Option<String>,
    pub accept_ranges: bool,
    pub disposition: Option<String>,
    pub content_type: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// Close the connection after this many body bytes.
    pub cut_after: Option<u64>,
    /// How many data responses to cut before sending the rest.
    pub cut_times: u32,
    /// Answer this many initial requests with 503.
    pub fail_first: u32,
    /// Let this many initial requests succeed before failing starts.
    pub fail_skip: u32,
    /// Serve this many range requests with 206; later range requests get the whole file.
    pub range_budget: Option<u32>,
    pub chunk_size: usize,
    pub chunk_delay: Option<Duration>,
    pub status_override: Option<u16>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            body: Arc::new(Vec::new()),
            path: "/file.bin".into(),
            extra: Vec::new(),
            redirect_to: None,
            accept_ranges: true,
            disposition: None,
            content_type: Some("application/octet-stream".into()),
            etag: Some("\"v1\"".into()),
            last_modified: Some("Wed, 21 Oct 2025 07:28:00 GMT".into()),
            cut_after: None,
            cut_times: 1,
            fail_first: 0,
            fail_skip: 0,
            range_budget: None,
            chunk_size: 64 * 1024,
            chunk_delay: None,
            status_override: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeRequest {
    pub start: u64,
    pub end: u64,
}

pub struct TestServer {
    pub url: String,
    pub requests: Arc<AtomicUsize>,
    pub ranges: Arc<Mutex<Vec<RangeRequest>>>,
    data_requests: Arc<AtomicUsize>,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
}

impl TestServer {
    pub async fn start(config: ServerConfig) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(AtomicUsize::new(0));
        let data_requests = Arc::new(AtomicUsize::new(0));
        let ranges = Arc::new(Mutex::new(Vec::new()));
        let (shutdown_tx, mut shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let url = format!("http://{addr}{}", config.path);
        let state = Arc::new(config);
        let (req_counter, range_log) = (requests.clone(), ranges.clone());
        let data_counter = data_requests.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    accepted = listener.accept() => {
                        let Ok((socket, _)) = accepted else { break };
                        let state = state.clone();
                        let counter = req_counter.clone();
                        let log = range_log.clone();
                        let data_counter = data_counter.clone();
                        tokio::spawn(async move { handle(socket, state, counter, data_counter, log).await });
                    }
                }
            }
        });
        Self {
            url,
            requests,
            ranges,
            data_requests,
            shutdown: Some(shutdown_tx),
        }
    }

    pub fn request_count(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }

    pub fn range_requests(&self) -> Vec<RangeRequest> {
        self.ranges.lock().unwrap().clone()
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

async fn handle(
    mut socket: tokio::net::TcpStream,
    config: Arc<ServerConfig>,
    counter: Arc<AtomicUsize>,
    data_counter: Arc<AtomicUsize>,
    ranges: Arc<Mutex<Vec<RangeRequest>>>,
) {
    let mut head = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let Ok(n) = socket.read(&mut buf).await else { return };
        if n == 0 {
            return;
        }
        head.extend_from_slice(&buf[..n]);
        if head.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
        if head.len() > 64 * 1024 {
            return;
        }
    }
    let text = String::from_utf8_lossy(&head).to_string();
    let mut lines = text.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let method = request_line.split_whitespace().next().unwrap_or("GET").to_string();
    let request_path = request_line.split_whitespace().nth(1).unwrap_or("").to_string();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    if let Some(location) = &config.redirect_to {
        let response = format!("HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        let _ = socket.write_all(response.as_bytes()).await;
        return;
    }
    let body: &Arc<Vec<u8>> = if request_path == config.path {
        &config.body
    } else {
        match config.extra.iter().find(|(path, _)| *path == request_path) {
            Some((_, body)) => body,
            None => {
                let _ = socket.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                return;
            }
        }
    };
    let number = counter.fetch_add(1, Ordering::SeqCst) + 1;
    // Without this, Nagle's algorithm and delayed ACKs add ~40 ms stalls on loopback.
    let _ = socket.set_nodelay(true);
    let is_probe = headers.get("range").is_some_and(|range| range.trim() == "bytes=0-0");
    let data_number = if is_probe { 0 } else { data_counter.fetch_add(1, Ordering::SeqCst) + 1 };
    let len = body.len() as u64;
    let mut status = 200u16;
    let mut reason = "OK";
    let mut range: Option<(u64, u64)> = None;
    let mut body: &[u8] = body.as_slice();

    if let Some(override_status) = config.status_override {
        status = override_status;
        reason = "Error";
        body = &[];
    } else if number as u32 > config.fail_skip && number as u32 <= config.fail_skip + config.fail_first {
        status = 503;
        reason = "Service Unavailable";
        body = &[];
    } else if let Some(range_header) = headers.get("range").cloned() {
        let parsed = parse_range(&range_header, len);
        let budget_left = config.range_budget.is_none_or(|budget| number as u32 <= budget);
        match parsed {
            Some((start, end)) if config.accept_ranges && budget_left => {
                ranges.lock().unwrap().push(RangeRequest { start, end });
                if start >= len {
                    status = 416;
                    reason = "Range Not Satisfiable";
                    body = &[];
                } else {
                    status = 206;
                    reason = "Partial Content";
                    range = Some((start, end));
                    body = &body[start as usize..=end.min(len - 1) as usize];
                }
            }
            // Ranges unsupported (or budget exhausted): send the whole file.
            _ => {}
        }
    }

    let mut response = format!("HTTP/1.1 {status} {reason}\r\n");
    response.push_str("Accept-Ranges: bytes\r\n");
    response.push_str("Connection: close\r\n");
    if let Some(content_type) = &config.content_type {
        response.push_str(&format!("Content-Type: {content_type}\r\n"));
    }
    if let Some(disposition) = &config.disposition {
        response.push_str(&format!("Content-Disposition: {disposition}\r\n"));
    }
    if let Some(etag) = &config.etag {
        response.push_str(&format!("ETag: {etag}\r\n"));
    }
    if let Some(last_modified) = &config.last_modified {
        response.push_str(&format!("Last-Modified: {last_modified}\r\n"));
    }
    match range {
        Some((start, end)) => response.push_str(&format!("Content-Range: bytes {start}-{end}/{len}\r\n")),
        None if status == 416 => response.push_str(&format!("Content-Range: bytes */{len}\r\n")),
        None => {}
    }
    response.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    if socket.write_all(response.as_bytes()).await.is_err() {
        return;
    }
    if method == "HEAD" || status >= 400 {
        return;
    }

    let cut = if config.cut_after.is_some() && data_number > 0 && data_number as u32 <= config.cut_times {
        config.cut_after
    } else {
        None
    };
    let mut sent = 0u64;
    for chunk in body.chunks(config.chunk_size.max(1)) {
        if let Some(cut) = cut {
            if sent >= cut {
                return; // drop the connection mid-body
            }
            let allowed = ((cut - sent) as usize).min(chunk.len());
            if socket.write_all(&chunk[..allowed]).await.is_err() {
                return;
            }
            sent += allowed as u64;
            continue;
        }
        if socket.write_all(chunk).await.is_err() {
            return;
        }
        sent += chunk.len() as u64;
        if let Some(delay) = config.chunk_delay {
            tokio::time::sleep(delay).await;
        }
    }
    let _ = socket.flush().await;
}

fn parse_range(header: &str, len: u64) -> Option<(u64, u64)> {
    let spec = header.trim().strip_prefix("bytes=")?;
    let (start, end) = spec.split_once('-')?;
    let start: u64 = start.parse().ok()?;
    let end = if end.is_empty() { len.saturating_sub(1) } else { end.parse().ok()? };
    Some((start, end.min(len.saturating_sub(1))))
}

/// Deterministic pseudo-random content.
pub fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| ((i * 31 + (i >> 8) * 17 + 7) % 251) as u8).collect()
}

pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::limited(5))
        .build()
        .unwrap()
}

/// Records every emitted event.
pub struct Recorder(pub Mutex<Vec<(String, serde_json::Value)>>);

impl Recorder {
    pub fn new() -> Arc<Self> {
        Arc::new(Self(Mutex::new(Vec::new())))
    }

    pub fn events(&self, name: &str) -> Vec<serde_json::Value> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|(event, _)| event == name)
            .map(|(_, payload)| payload.clone())
            .collect()
    }
}

impl gs_core::events::EventSink for Recorder {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        self.0.lock().unwrap().push((event.to_string(), payload));
    }
}

pub struct Harness {
    pub dir: tempfile::TempDir,
    pub logs: Arc<gs_core::logging_service::LoggingService>,
    pub sink: Arc<Recorder>,
    pub limiter: Arc<gs_core::speed_limiter::SpeedLimiter>,
}

impl Harness {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let logs = Arc::new(gs_core::logging_service::LoggingService::new(dir.path().join("logs")));
        Self {
            dir,
            logs,
            sink: Recorder::new(),
            limiter: Arc::new(gs_core::speed_limiter::SpeedLimiter::new()),
        }
    }

    pub fn http_client(&self) -> reqwest::Client {
        http_client()
    }

    pub fn context(&self, id: &str) -> gs_core::download::DownloadContext {
        let tools = Arc::new(gs_core::tools::ToolResolver::new(
            self.dir.path().join("exe"),
            None,
            self.logs.clone(),
        ));
        gs_core::download::DownloadContext::new(
            tokio_util::sync::CancellationToken::new(),
            Arc::new(std::sync::atomic::AtomicBool::new(false)),
            gs_core::progress::ProgressReporter::new(id, self.sink.clone()),
            self.limiter.clone(),
            tools,
            http_client(),
            self.logs.clone(),
        )
    }
}

pub static UNUSED: AtomicU64 = AtomicU64::new(0);
