//! Direct HTTP download engine for plain files.
//!
//! Features: redirect following, server-side file name detection, range requests,
//! resumable and segmented downloads (several connections writing at different offsets
//! of one preallocated file), retries with exponential backoff, stall detection and a
//! shared speed limit. A small JSON state file next to the `.part` file lets a paused
//! or interrupted download continue exactly where it stopped; the file is only renamed
//! to its final name once every byte is on disk.

use crate::download::{CompletedDownload, Control, DownloadContext, DownloadOutcome};
use crate::error::{AppError, AppResult, ErrorCode};
use crate::security::filename::{
    extension_for_content_type, filename_from_content_disposition, filename_from_url, path_taken, sanitize_filename,
    split_extension,
};
use crate::reservation::{choose_and_reserve, Reservation};
use crate::security::path::{available_space, safe_join};
use crate::types::TransferStage;
use futures_util::StreamExt;
use reqwest::header::{CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG, IF_RANGE, LAST_MODIFIED, RANGE};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use url::Url;

/// Files smaller than this are fetched in a single stream.
const MIN_SEGMENTED_SIZE: u64 = 2 * 1024 * 1024;
const MIN_SEGMENT_SIZE: u64 = 512 * 1024;
const MAX_SEGMENTS: u32 = 16;
const STALL_TIMEOUT: Duration = Duration::from_secs(60);
const FREE_SPACE_MARGIN: u64 = 16 * 1024 * 1024;
const WRITE_BUFFER: usize = 128 * 1024;

/// What the server says about a file, learned with a one-byte range request.
#[derive(Debug, Clone)]
pub struct DirectProbe {
    pub final_url: Url,
    /// Raw name from `Content-Disposition`, if present (not yet sanitised).
    pub filename: Option<String>,
    pub content_length: Option<u64>,
    pub accept_ranges: bool,
    pub content_type: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DirectRequest {
    pub url: Url,
    pub dest_dir: PathBuf,
    /// Manual file name override (raw; sanitised by the engine).
    pub filename: Option<String>,
    /// Exact name reserved by an earlier run of this download (resume).
    pub reserved_name: Option<String>,
    pub connections: u32,
    pub retries: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SegmentState {
    start: u64,
    /// Exclusive end. `u64::MAX` means "open-ended" (size unknown).
    end: u64,
    done: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DirectState {
    version: u32,
    url: String,
    total: Option<u64>,
    etag: Option<String>,
    last_modified: Option<String>,
    segments: Vec<SegmentState>,
}

fn header_str(headers: &reqwest::header::HeaderMap, name: reqwest::header::HeaderName) -> Option<String> {
    headers.get(name)?.to_str().ok().map(str::to_string)
}

fn status_error(status: u16) -> AppError {
    match status {
        401 | 403 => AppError::new(ErrorCode::MediaUnavailable, "The server refused access to this file.")
            .with_suggestion("The link may be private or may have expired."),
        404 | 410 => AppError::new(ErrorCode::FileNotFound, "The file is not available at this address.")
            .with_suggestion("Check that the link is still valid."),
        429 => AppError::new(ErrorCode::RateLimited, "The server is rate limiting requests.")
            .with_suggestion("Wait a few minutes before trying again.")
            .with_details(format!("HTTP {status}")),
        408 | 500..=599 => AppError::new(ErrorCode::Network, "The server reported a temporary error.")
            .with_suggestion("This is usually temporary. Try again in a moment.")
            .with_details(format!("HTTP {status}")),
        other => AppError::new(ErrorCode::DownloadFailed, format!("The server returned an unexpected response (HTTP {other}).")),
    }
}

fn is_retryable(err: &AppError) -> bool {
    matches!(err.code, ErrorCode::Network | ErrorCode::RateLimited)
}

/// Parses `bytes 0-0/12345` and returns the total size.
fn parse_content_range_total(value: &str) -> Option<u64> {
    let total = value.trim().rsplit('/').next()?;
    total.parse().ok()
}

/// Parses the first byte position of `bytes 100-199/12345`.
fn parse_content_range_start(value: &str) -> Option<u64> {
    let range = value.trim().strip_prefix("bytes")?.trim_start().split('-').next()?;
    range.parse().ok()
}

/// Asks the server about a file without downloading it.
pub async fn probe(http: &reqwest::Client, url: &Url) -> AppResult<DirectProbe> {
    let response = http
        .get(url.clone())
        .header(RANGE, "bytes=0-0")
        .send()
        .await
        .map_err(AppError::from)?;
    let status = response.status().as_u16();
    let final_url = response.url().clone();
    let headers = response.headers().clone();
    // The body (at most a few bytes, or a full response we do not want) is dropped here.
    drop(response);

    let (content_length, accept_ranges) = match status {
        200 => (header_str(&headers, CONTENT_LENGTH).and_then(|v| v.parse().ok()), false),
        // A 206 whose total is `*` means the size is unknown; do not fall back to the
        // one-byte Content-Length.
        206 => (header_str(&headers, CONTENT_RANGE).as_deref().and_then(parse_content_range_total), true),
        416 => (Some(0), true),
        _ => return Err(status_error(status)),
    };

    Ok(DirectProbe {
        final_url,
        filename: header_str(&headers, CONTENT_DISPOSITION).as_deref().and_then(filename_from_content_disposition),
        content_length,
        accept_ranges,
        content_type: header_str(&headers, CONTENT_TYPE),
        etag: header_str(&headers, ETAG),
        last_modified: header_str(&headers, LAST_MODIFIED),
    })
}

/// Probes the server, retrying temporary failures with exponential backoff.
async fn probe_with_retries(http: &reqwest::Client, url: &Url, retries: u32, ctx: &DownloadContext) -> AppResult<DirectProbe> {
    let mut attempt = 0u32;
    loop {
        match probe(http, url).await {
            Ok(probe) => return Ok(probe),
            Err(err) => {
                if !is_retryable(&err) || attempt >= retries {
                    return Err(err);
                }
                attempt += 1;
                ctx.logs.warn("direct", format!("probe failed ({}); retry {attempt} of {retries}", err.message));
                tokio::select! {
                    _ = ctx.cancel.cancelled() => return Err(AppError::cancelled()),
                    _ = tokio::time::sleep(backoff(attempt)) => {}
                }
            }
        }
    }
}

fn plan_segments(total: Option<u64>, accept_ranges: bool, connections: u32) -> Vec<SegmentState> {
    let Some(total) = total.filter(|t| *t > 0) else {
        return vec![SegmentState {
            start: 0,
            end: u64::MAX,
            done: 0,
        }];
    };
    let count = if accept_ranges && total >= MIN_SEGMENTED_SIZE {
        (connections.clamp(1, MAX_SEGMENTS) as u64).min(total / MIN_SEGMENT_SIZE).max(1)
    } else {
        1
    };
    (0..count)
        .map(|i| SegmentState {
            start: total * i / count,
            end: total * (i + 1) / count,
            done: 0,
        })
        .collect()
}

struct Shared {
    file: Arc<File>,
    total: Option<u64>,
    starts: Vec<u64>,
    ends: Vec<u64>,
    done: Vec<AtomicU64>,
    final_url: Url,
    validator: Option<String>,
    state_path: PathBuf,
    state_url: String,
    etag: Option<String>,
    last_modified: Option<String>,
}

impl Shared {
    fn downloaded(&self) -> u64 {
        self.done.iter().map(|d| d.load(Ordering::Relaxed)).sum()
    }

    /// Number of connections that still have data to transfer.
    fn connections(&self) -> u32 {
        (0..self.starts.len())
            .filter(|index| self.segment_done(*index) < self.ends[*index] - self.starts[*index])
            .count() as u32
    }

    fn segment_done(&self, index: usize) -> u64 {
        self.done[index].load(Ordering::Relaxed)
    }

    fn snapshot(&self) -> Vec<SegmentState> {
        (0..self.starts.len())
            .map(|i| SegmentState {
                start: self.starts[i],
                end: self.ends[i],
                done: self.segment_done(i),
            })
            .collect()
    }

    fn save_state(&self, logs: &crate::logging_service::LoggingService) {
        let state = DirectState {
            version: 1,
            url: self.state_url.clone(),
            total: self.total,
            etag: self.etag.clone(),
            last_modified: self.last_modified.clone(),
            segments: self.snapshot(),
        };
        let Ok(json) = serde_json::to_vec(&state) else { return };
        let temp = self.state_path.with_extension("gsdl.tmp");
        // The state file is a few hundred bytes; a synchronous write keeps it atomic
        // with the rename and never blocks for long.
        if let Err(err) = std::fs::write(&temp, &json).and_then(|_| std::fs::rename(&temp, &self.state_path)) {
            // Losing the state file only costs a restart of the download later.
            let _ = std::fs::remove_file(&temp);
            logs.warn("direct", format!("could not save resume state: {err}"));
        }
    }
}

fn build_shared(
    file: &Arc<File>,
    total: Option<u64>,
    segments: &[SegmentState],
    probe: &DirectProbe,
    url: &Url,
    state_path: &Path,
) -> Arc<Shared> {
    Arc::new(Shared {
        file: file.clone(),
        total,
        starts: segments.iter().map(|s| s.start).collect(),
        ends: segments.iter().map(|s| s.end).collect(),
        done: segments.iter().map(|s| AtomicU64::new(s.done)).collect(),
        final_url: probe.final_url.clone(),
        validator: probe.etag.clone().or_else(|| probe.last_modified.clone()),
        state_path: state_path.to_path_buf(),
        state_url: url.to_string(),
        etag: probe.etag.clone(),
        last_modified: probe.last_modified.clone(),
    })
}

fn load_state(path: &Path) -> Option<DirectState> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn backoff(attempt: u32) -> Duration {
    let base = 500u64.saturating_mul(1u64 << attempt.min(5)).min(15_000);
    let jitter = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0) % 250) as u64;
    Duration::from_millis(base + jitter)
}

#[cfg(unix)]
fn write_all_at(file: &File, mut buf: &[u8], mut offset: u64) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    while !buf.is_empty() {
        let written = file.write_at(buf, offset)?;
        if written == 0 {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "failed to write to the download file"));
        }
        buf = &buf[written..];
        offset += written as u64;
    }
    Ok(())
}

#[cfg(windows)]
fn write_all_at(file: &File, mut buf: &[u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let written = file.seek_write(buf, offset)?;
        if written == 0 {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "failed to write to the download file"));
        }
        buf = &buf[written..];
        offset += written as u64;
    }
    Ok(())
}

enum SegmentError {
    /// The remote file changed or the server stopped honouring ranges: start over.
    Stale,
    Fatal(AppError),
}

/// Downloads a file into `dest_dir`.
///
/// Returns as soon as the transfer completes, is paused, or is cancelled. On pause and
/// on failure the partial file and its state are kept so the download can continue.
pub async fn download(http: &reqwest::Client, request: DirectRequest, ctx: &DownloadContext) -> AppResult<DownloadOutcome> {
    ctx.progress.set_stage(TransferStage::Connecting, None);
    let probe = probe_with_retries(http, &request.url, request.retries, ctx).await?;
    let total = probe.content_length;

    // Choosing the name and reserving it is one atomic step, so two downloads that
    // start at the same moment can never write to the same file.
    let (name, _reservation) = match (&request.reserved_name, &request.filename) {
        (Some(reserved), _) => {
            let name = sanitize_filename(reserved, "download");
            let path = safe_join(&request.dest_dir, &name)?;
            let reservation = Reservation::acquire(path);
            (name, reservation)
        }
        (None, Some(manual)) => {
            let base = sanitize_filename(manual, "download");
            choose_and_reserve(&request.dest_dir, &base, path_taken)
        }
        (None, None) => {
            let raw = probe
                .filename
                .clone()
                .or_else(|| filename_from_url(&probe.final_url))
                .unwrap_or_else(|| "download".to_string());
            let mut base = sanitize_filename(&raw, "download");
            if split_extension(&base).1.is_empty() {
                if let Some(ext) = probe.content_type.as_deref().and_then(extension_for_content_type) {
                    base = format!("{base}.{ext}");
                }
            }
            choose_and_reserve(&request.dest_dir, &base, path_taken)
        }
    };
    ctx.set_reserved_name(&name);

    let final_path = safe_join(&request.dest_dir, &name)?;
    let part_path = final_path.with_file_name(format!("{name}.part"));
    let state_path = final_path.with_file_name(format!("{name}.gsdl"));

    if let (Some(total), Some(free)) = (total, available_space(&request.dest_dir)) {
        if free < total.saturating_add(FREE_SPACE_MARGIN) {
            return Err(AppError::new(
                ErrorCode::InsufficientDiskSpace,
                "There is not enough free space on the destination drive.",
            )
            .with_suggestion("Free up disk space or choose a different drive, then try again.")
            .with_details(format!("required {total} bytes, available {free} bytes")));
        }
    }

    // Resume only when the size matches and the server can prove the file has not changed.
    let validator = probe.etag.clone().or_else(|| probe.last_modified.clone());
    let resumable = load_state(&state_path)
        .filter(|state| {
            state.version == 1
                && state.url == request.url.as_str()
                && state.total == total
                // A stream of unknown length cannot be resumed safely.
                && total.is_some()
                && validator.is_some()
                && state.etag == probe.etag
                && state.last_modified == probe.last_modified
                && state.segments.iter().all(|s| s.start <= s.end && s.start + s.done <= s.end)
                && total.is_none_or(|t| state.segments.iter().all(|s| s.end <= t))
        })
        .filter(|_| part_path.exists());

    let (mut segments, resumed) = match resumable {
        Some(state) => (state.segments, true),
        None => (plan_segments(total, probe.accept_ranges, request.connections), false),
    };
    if resumed {
        ctx.logs.info("direct", format!("resuming {name} from {}", part_path.display()));
    }

    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(!resumed)
        .open(&part_path)
        .map_err(|err| AppError::from_io(&err, "The download file could not be created"))?;
    if !resumed {
        if let Some(total) = total {
            // Preallocate so that every connection can write at its own offset.
            let _ = file.set_len(total);
        }
    }
    let file = Arc::new(file);

    let mut allow_ranges = probe.accept_ranges;
    let mut shared = build_shared(&file, total, &segments, &probe, &request.url, &state_path);
    ctx.progress.start_run(shared.downloaded());

    let control = loop {
        match run_segments(shared.clone(), request.retries, ctx).await {
            Ok(control) => break control,
            Err(SegmentError::Fatal(err)) => {
                shared.save_state(ctx.logs.as_ref());
                return Err(err);
            }
            Err(SegmentError::Stale) => {
                if !allow_ranges {
                    let _ = std::fs::remove_file(&state_path);
                    return Err(AppError::new(
                        ErrorCode::DownloadFailed,
                        "The file changed on the server while it was being downloaded.",
                    )
                    .with_suggestion("Start the download again to fetch the current version."));
                }
                // The server stopped honouring ranges: fall back to a single stream.
                allow_ranges = false;
                ctx.logs.warn("direct", "ranges are no longer honoured by the server; restarting as a single stream");
                segments = plan_segments(total, false, request.connections);
                if let Some(total) = total {
                    let file = file.clone();
                    let _ = tokio::task::spawn_blocking(move || file.set_len(total)).await;
                }
                shared = build_shared(&file, total, &segments, &probe, &request.url, &state_path);
                ctx.progress.start_run(0);
            }
        }
    };

    match control {
        Control::Running => {
            // Everything is on disk: flush, then move into place.
            let file = shared.file.clone();
            let synced = tokio::task::spawn_blocking(move || file.sync_all())
                .await
                .map_err(|err| AppError::internal("The download could not be finalised.").with_details(err.to_string()))?;
            synced.map_err(|err| AppError::from_io(&err, "The download could not be written to disk"))?;
            if final_path.exists() {
                return Err(AppError::new(
                    ErrorCode::DestinationUnavailable,
                    "A file with this name appeared while the download was running.",
                )
                .with_suggestion("The download was kept as a partial file. Retry to save it under a new name."));
            }
            std::fs::rename(&part_path, &final_path).map_err(|err| AppError::from_io(&err, "The finished download could not be saved"))?;
            let _ = std::fs::remove_file(&state_path);
            let size = std::fs::metadata(&final_path).map(|m| m.len()).unwrap_or(0);
            let format = split_extension(&name).1.to_ascii_lowercase();
            ctx.progress.set_stage(TransferStage::Done, None);
            Ok(DownloadOutcome::Completed(CompletedDownload {
                path: final_path,
                side_files: Vec::new(),
                size,
                resolution: None,
                format,
                label: "Direct file".into(),
                warning: None,
            }))
        }
        Control::Paused => {
            shared.save_state(ctx.logs.as_ref());
            ctx.progress.set_stage(TransferStage::Paused, None);
            Ok(DownloadOutcome::Paused)
        }
        Control::Cancelled => {
            let _ = std::fs::remove_file(&part_path);
            let _ = std::fs::remove_file(&state_path);
            Ok(DownloadOutcome::Cancelled)
        }
    }
}

async fn run_segments(shared: Arc<Shared>, retries: u32, ctx: &DownloadContext) -> Result<Control, SegmentError> {
    let mut set = tokio::task::JoinSet::new();
    for index in 0..shared.starts.len() {
        if shared.segment_done(index) >= shared.ends[index] - shared.starts[index] {
            continue;
        }
        let shared = shared.clone();
        let ctx = ctx.clone();
        set.spawn(async move { fetch_segment(index, shared, ctx, retries).await });
    }
    if set.is_empty() {
        return Ok(Control::Running);
    }

    let mut save_tick = tokio::time::interval(Duration::from_secs(2));
    save_tick.tick().await; // the first tick completes immediately
    loop {
        tokio::select! {
            _ = ctx.cancel.cancelled() => {
                set.abort_all();
                while set.join_next().await.is_some() {}
                return Ok(ctx.control());
            }
            _ = save_tick.tick() => shared.save_state(ctx.logs.as_ref()),
            joined = set.join_next() => {
                match joined {
                    None => return Ok(Control::Running),
                    Some(Ok(Ok(()))) => {}
                    Some(Ok(Err(err))) => {
                        set.abort_all();
                        while set.join_next().await.is_some() {}
                        return Err(err);
                    }
                    Some(Err(join_err)) => {
                        set.abort_all();
                        return Err(SegmentError::Fatal(
                            AppError::internal("A download connection ended unexpectedly.").with_details(join_err.to_string()),
                        ));
                    }
                }
            }
        }
    }
}

async fn fetch_segment(index: usize, shared: Arc<Shared>, ctx: DownloadContext, retries: u32) -> Result<(), SegmentError> {
    let mut attempt = 0u32;
    loop {
        if ctx.is_cancelled() {
            return Ok(());
        }
        let done = shared.segment_done(index);
        match stream_segment(index, done, &shared, &ctx).await {
            Ok(()) => return Ok(()),
            Err(SegmentError::Stale) => return Err(SegmentError::Stale),
            Err(SegmentError::Fatal(err)) => {
                if !is_retryable(&err) || attempt >= retries {
                    return Err(SegmentError::Fatal(err));
                }
                attempt += 1;
                ctx.logs.warn(
                    "direct",
                    format!("connection {index} failed ({}); retry {attempt} of {retries}", err.message),
                );
                tokio::select! {
                    _ = ctx.cancel.cancelled() => return Ok(()),
                    _ = tokio::time::sleep(backoff(attempt)) => {}
                }
                // A stream of unknown length cannot be resumed: start it again from zero.
                if shared.total.is_none() {
                    shared.done[index].store(0, Ordering::Relaxed);
                    let file = shared.file.clone();
                    let _ = tokio::task::spawn_blocking(move || file.set_len(0)).await;
                    ctx.progress.start_run(0);
                }
            }
        }
    }
}

async fn stream_segment(index: usize, done: u64, shared: &Arc<Shared>, ctx: &DownloadContext) -> Result<(), SegmentError> {
    let start = shared.starts[index];
    let end = shared.ends[index];
    let open_ended = end == u64::MAX;
    let from = start + done;
    if !open_ended && from >= end {
        return Ok(());
    }

    let mut request = ctx.http.get(shared.final_url.clone());
    let ranged = !open_ended && shared.total.is_some();
    if ranged {
        request = request.header(RANGE, format!("bytes={from}-{}", end - 1));
        if from > 0 {
            if let Some(validator) = &shared.validator {
                request = request.header(IF_RANGE, validator);
            }
        }
    }
    let response = request.send().await.map_err(|err| SegmentError::Fatal(AppError::from(err)))?;
    let status = response.status().as_u16();
    match status {
        206 => {
            let content_range = header_str(response.headers(), CONTENT_RANGE).unwrap_or_default();
            if parse_content_range_start(&content_range) != Some(from) {
                return Err(SegmentError::Stale);
            }
        }
        200 => {
            // The server ignored the range: either the file changed or ranges are unsupported.
            if ranged && (from > 0 || shared.starts.len() > 1) {
                return Err(SegmentError::Stale);
            }
        }
        416 => return Err(SegmentError::Stale),
        _ => return Err(SegmentError::Fatal(status_error(status))),
    }

    ctx.progress.report(shared.downloaded(), shared.total, shared.connections());
    let mut stream = response.bytes_stream();
    let mut offset = from;
    let mut buffer: Vec<u8> = Vec::with_capacity(WRITE_BUFFER);
    let result = loop {
        let next = tokio::select! {
            _ = ctx.cancel.cancelled() => break Ok(()),
            item = tokio::time::timeout(STALL_TIMEOUT, stream.next()) => item,
        };
        let chunk = match next {
            Err(_) => break Err(SegmentError::Fatal(AppError::network("The transfer stalled for too long."))),
            Ok(None) => break Ok(()),
            Ok(Some(Err(err))) => break Err(SegmentError::Fatal(AppError::from(err))),
            Ok(Some(Ok(bytes))) => bytes,
        };
        if chunk.is_empty() {
            continue;
        }
        ctx.limiter.acquire(chunk.len() as u64).await;

        let mut slice: &[u8] = &chunk;
        if !open_ended && offset + slice.len() as u64 > end {
            slice = &slice[..(end - offset) as usize];
        }
        buffer.extend_from_slice(slice);
        if buffer.len() >= WRITE_BUFFER || (!open_ended && offset + buffer.len() as u64 >= end) {
            if let Err(err) = flush_buffer(shared, ctx, index, &mut buffer, &mut offset).await {
                break Err(SegmentError::Fatal(err));
            }
        }
    };

    let flushed = match result {
        Ok(()) => flush_buffer(shared, ctx, index, &mut buffer, &mut offset).await,
        Err(err) => {
            // Keep what has been received so the retry can continue from it.
            let _ = flush_buffer(shared, ctx, index, &mut buffer, &mut offset).await;
            return Err(err);
        }
    };
    if let Err(err) = flushed {
        return Err(SegmentError::Fatal(err));
    }
    if !open_ended && offset < end && !ctx.is_cancelled() {
        return Err(SegmentError::Fatal(
            AppError::network("The connection closed before the file was fully received.").with_details(format!(
                "segment {index}: received {} of {} bytes",
                offset - start,
                end - start
            )),
        ));
    }
    Ok(())
}

async fn flush_buffer(
    shared: &Arc<Shared>,
    ctx: &DownloadContext,
    index: usize,
    buffer: &mut Vec<u8>,
    offset: &mut u64,
) -> AppResult<()> {
    if buffer.is_empty() {
        return Ok(());
    }
    let data = std::mem::take(buffer);
    let file = shared.file.clone();
    let at = *offset;
    let written = tokio::task::spawn_blocking(move || {
        write_all_at(&file, &data, at)?;
        Ok::<usize, io::Error>(data.len())
    })
    .await
    .map_err(|err| AppError::internal("The download could not be written to disk.").with_details(err.to_string()))?
    .map_err(|err| AppError::from_io(&err, "The download could not be written to disk"))?;
    *offset += written as u64;
    shared.done[index].store(*offset - shared.starts[index], Ordering::Relaxed);
    ctx.progress.report(shared.downloaded(), shared.total, shared.connections());
    Ok(())
}

/// Removes the partial file and resume state of a direct download.
pub fn discard_partial(dest_dir: &Path, name: &str) {
    let _ = std::fs::remove_file(dest_dir.join(format!("{name}.part")));
    let _ = std::fs::remove_file(dest_dir.join(format!("{name}.gsdl")));
}

/// Lists the partial files that belong to a reserved name (used by the queue on cancel).
pub fn partial_files(dest_dir: &Path, name: &str) -> [PathBuf; 2] {
    [
        dest_dir.join(format!("{name}.part")),
        dest_dir.join(format!("{name}.gsdl")),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans_segments() {
        let total = 10 * 1024 * 1024;
        let segments = plan_segments(Some(total), true, 4);
        assert_eq!(segments.len(), 4);
        assert_eq!(segments[0].start, 0);
        assert_eq!(segments[3].end, total);
        for pair in segments.windows(2) {
            assert_eq!(pair[0].end, pair[1].start);
        }
        // Contiguous, complete coverage.
        let covered: u64 = segments.iter().map(|s| s.end - s.start).sum();
        assert_eq!(covered, total);

        assert_eq!(plan_segments(Some(total), false, 4).len(), 1);
        assert_eq!(plan_segments(Some(1000), true, 4).len(), 1);
        assert_eq!(plan_segments(None, true, 4)[0].end, u64::MAX);
    }

    #[test]
    fn parses_content_range() {
        assert_eq!(parse_content_range_total("bytes 0-0/12345"), Some(12345));
        assert_eq!(parse_content_range_start("bytes 100-199/12345"), Some(100));
        assert_eq!(parse_content_range_total("bytes 0-0/*"), None);
    }

    #[test]
    fn names_avoid_existing_files_and_other_reservations() {
        let dir = tempfile::tempdir().unwrap();
        let (first, _first_guard) = choose_and_reserve(dir.path(), "clip.mp4", path_taken);
        assert_eq!(first, "clip.mp4");
        let (second, _second_guard) = choose_and_reserve(dir.path(), "clip.mp4", path_taken);
        assert_eq!(second, "clip (1).mp4", "the first download holds the name even before its file exists");
        drop(_first_guard);
        drop(_second_guard);
        std::fs::write(dir.path().join("clip.mp4"), b"x").unwrap();
        let (third, _third_guard) = choose_and_reserve(dir.path(), "clip.mp4", path_taken);
        assert_eq!(third, "clip (1).mp4");
        std::fs::write(dir.path().join("clip (1).mp4.part"), b"x").unwrap();
        let (fourth, _fourth_guard) = choose_and_reserve(dir.path(), "clip.mp4", path_taken);
        assert_eq!(fourth, "clip (2).mp4");
        let (plain, _plain_guard) = choose_and_reserve(dir.path(), "notes", path_taken);
        assert_eq!(plain, "notes");
    }
}
