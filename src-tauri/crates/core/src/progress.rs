//! Real-time progress reporting for a single transfer.
//!
//! The reporter measures speed from the byte counts it is given (nothing is
//! interpolated or simulated), keeps the peak, and publishes at most four snapshots
//! per second so a fast download cannot flood the UI.

use crate::events::{emit, names, EventSink};
use crate::types::{SpeedMeter, TransferProgress, TransferStage};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

const MIN_EMIT_INTERVAL: Duration = Duration::from_millis(250);

struct ReporterState {
    meter: SpeedMeter,
    started: Instant,
    /// Bytes already on disk when the current run began (resume).
    base_bytes: u64,
    /// Bytes transferred during the current run.
    downloaded: u64,
    total: Option<u64>,
    stage: TransferStage,
    detail: Option<String>,
    connections: u32,
    /// Latest instantaneous speed from the meter.
    speed: u64,
    peak: u64,
    last_emit: Option<Instant>,
    dirty: bool,
}

pub struct ProgressReporter {
    id: String,
    sink: Arc<dyn EventSink>,
    state: Mutex<ReporterState>,
    /// Lets a throttled snapshot be published later without keeping the reporter alive.
    weak_self: Weak<ProgressReporter>,
}

impl ProgressReporter {
    pub fn new(id: impl Into<String>, sink: Arc<dyn EventSink>) -> Arc<Self> {
        Arc::new_cyclic(|weak| Self {
            id: id.into(),
            sink,
            weak_self: weak.clone(),
            state: Mutex::new(ReporterState {
                meter: SpeedMeter::new(3.0),
                started: Instant::now(),
                base_bytes: 0,
                downloaded: 0,
                total: None,
                stage: TransferStage::Queued,
                detail: None,
                connections: 0,
                speed: 0,
                peak: 0,
                last_emit: None,
                dirty: false,
            }),
        })
    }

    /// Starts a new run (a fresh download or a resume), resetting speed measurement.
    pub fn start_run(&self, base_bytes: u64) {
        let mut state = self.lock();
        state.meter.reset();
        state.started = Instant::now();
        state.base_bytes = base_bytes;
        state.downloaded = 0;
        state.speed = 0;
        state.peak = 0;
        state.last_emit = None;
    }

    /// Records progress. `downloaded` is the number of bytes transferred in this run;
    /// `total` is the overall size when the server or extractor reported it.
    pub fn report(&self, downloaded: u64, total: Option<u64>, connections: u32) {
        let mut state = self.lock();
        state.downloaded = downloaded;
        state.total = total;
        state.connections = connections;
        state.speed = state.meter.tick(downloaded);
        let now = Instant::now();
        let due = state.last_emit.is_none_or(|last| now.duration_since(last) >= MIN_EMIT_INTERVAL);
        if due {
            self.publish(&mut state, now);
            return;
        }
        // Throttled: schedule a trailing publish so the last values always reach the UI.
        let already_pending = state.dirty;
        state.dirty = true;
        drop(state);
        if !already_pending {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                let weak = self.weak_self.clone();
                handle.spawn(async move {
                    tokio::time::sleep(MIN_EMIT_INTERVAL).await;
                    if let Some(reporter) = weak.upgrade() {
                        reporter.flush();
                    }
                });
            }
        }
    }

    fn flush(&self) {
        let mut state = self.lock();
        if state.dirty {
            let now = Instant::now();
            self.publish(&mut state, now);
        }
    }

    /// Changes the stage (always published immediately) and optionally the detail text.
    pub fn set_stage(&self, stage: TransferStage, detail: Option<String>) {
        let mut state = self.lock();
        state.stage = stage;
        state.detail = detail;
        let now = Instant::now();
        self.publish(&mut state, now);
    }

    /// Publishes the final state for this run.
    pub fn finish(&self, stage: TransferStage, detail: Option<String>) {
        let mut state = self.lock();
        state.stage = stage;
        state.detail = detail;
        state.speed = 0;
        let now = Instant::now();
        self.publish(&mut state, now);
    }

    pub fn snapshot(&self) -> TransferProgress {
        let state = self.lock();
        self.build(&state)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ReporterState> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn build(&self, state: &ReporterState) -> TransferProgress {
        let overall = state.base_bytes + state.downloaded;
        let elapsed = state.started.elapsed().as_secs_f64();
        let average = if elapsed > 0.0 { (state.downloaded as f64 / elapsed) as u64 } else { 0 };
        let speed = state.speed;
        let remaining = state.total.map(|t| t.saturating_sub(overall));
        TransferProgress {
            id: self.id.clone(),
            downloaded_bytes: overall,
            total_bytes: state.total,
            percent: state.total.filter(|t| *t > 0).map(|t| (overall as f64 / t as f64 * 100.0).clamp(0.0, 100.0)),
            speed_bps: speed,
            average_bps: average,
            peak_bps: state.peak,
            eta_seconds: match (remaining, speed) {
                (Some(remaining), speed) if speed > 0 => Some(remaining / speed),
                _ => None,
            },
            connections: state.connections,
            stage: state.stage,
            detail: state.detail.clone(),
        }
    }

    fn publish(&self, state: &mut ReporterState, now: Instant) {
        let snapshot = self.build(state);
        state.peak = state.peak.max(snapshot.speed_bps);
        state.last_emit = Some(now);
        state.dirty = false;
        emit(self.sink.as_ref(), names::QUEUE_PROGRESS, &snapshot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    struct Recorder(Mutex<Vec<(String, Value)>>);

    impl EventSink for Recorder {
        fn emit(&self, event: &str, payload: Value) {
            self.0.lock().unwrap().push((event.to_string(), payload));
        }
    }

    #[test]
    fn reports_real_progress_and_throttles() {
        let recorder = Arc::new(Recorder(Mutex::new(Vec::new())));
        let reporter = ProgressReporter::new("item-1", recorder.clone());
        reporter.start_run(0);
        reporter.set_stage(TransferStage::Downloading, None);
        for i in 1..=100u64 {
            reporter.report(i * 10_000, Some(1_000_000), 4);
        }
        let events = recorder.0.lock().unwrap();
        // One stage event plus at most one progress event per 250 ms window.
        assert!(events.len() < 10, "too many events: {}", events.len());
        let last = events.last().unwrap().1.clone();
        assert_eq!(last["id"], "item-1");
        assert_eq!(last["stage"], "downloading");
        let snapshot = reporter.snapshot();
        assert_eq!(snapshot.downloaded_bytes, 1_000_000);
        assert_eq!(snapshot.percent, Some(100.0));
        assert_eq!(snapshot.connections, 4);
    }

    #[tokio::test]
    async fn throttled_progress_is_published_after_the_interval() {
        let recorder = Arc::new(Recorder(Mutex::new(Vec::new())));
        let reporter = ProgressReporter::new("item-4", recorder.clone());
        reporter.start_run(0);
        reporter.report(10_000, Some(1_000_000), 1);
        reporter.report(20_000, Some(1_000_000), 1);
        tokio::time::sleep(Duration::from_millis(400)).await;
        let events = recorder.0.lock().unwrap();
        assert!(events.len() >= 2, "expected a trailing event, got {}", events.len());
        let last = events.last().unwrap().1.clone();
        assert_eq!(last["downloaded_bytes"], 20_000);
    }

    #[test]
    fn resume_offsets_are_included() {
        let recorder = Arc::new(Recorder(Mutex::new(Vec::new())));
        let reporter = ProgressReporter::new("item-2", recorder.clone());
        reporter.start_run(400_000);
        reporter.report(100_000, Some(1_000_000), 1);
        let snapshot = reporter.snapshot();
        assert_eq!(snapshot.downloaded_bytes, 500_000);
        assert_eq!(snapshot.percent, Some(50.0));
        assert!(snapshot.average_bps > 0);
    }

    #[test]
    fn unknown_total_has_no_percentage() {
        let recorder = Arc::new(Recorder(Mutex::new(Vec::new())));
        let reporter = ProgressReporter::new("item-3", recorder);
        reporter.start_run(0);
        reporter.report(1234, None, 1);
        let snapshot = reporter.snapshot();
        assert_eq!(snapshot.percent, None);
        assert_eq!(snapshot.eta_seconds, None);
    }
}
