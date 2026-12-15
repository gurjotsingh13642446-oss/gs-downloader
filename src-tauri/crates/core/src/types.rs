//! Shared transfer types.

use serde::{Deserialize, Serialize};

/// What the engine is currently doing with a transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TransferStage {
    #[default]
    Queued,
    Connecting,
    Downloading,
    /// yt-dlp / FFmpeg post-processing (merge, remux, metadata, thumbnail, subtitles).
    Processing,
    Merging,
    Converting,
    Embedding,
    Finishing,
    Paused,
    Done,
}

impl TransferStage {
    pub fn label(self) -> &'static str {
        match self {
            TransferStage::Queued => "Queued",
            TransferStage::Connecting => "Connecting",
            TransferStage::Downloading => "Downloading",
            TransferStage::Processing => "Processing",
            TransferStage::Merging => "Merging streams",
            TransferStage::Converting => "Converting",
            TransferStage::Embedding => "Embedding",
            TransferStage::Finishing => "Finishing",
            TransferStage::Paused => "Paused",
            TransferStage::Done => "Completed",
        }
    }
}

/// Real-time statistics for one transfer. Every field is measured, never estimated
/// for display: `total_bytes` is `None` when the server or extractor did not report it.
#[derive(Debug, Clone, Default, Serialize)]
pub struct TransferProgress {
    pub id: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    /// 0.0–100.0 when the total size is known.
    pub percent: Option<f64>,
    /// Instantaneous speed in bytes per second (sliding window).
    pub speed_bps: u64,
    /// downloaded_bytes / elapsed since the transfer started.
    pub average_bps: u64,
    /// Highest instantaneous speed observed for this transfer.
    pub peak_bps: u64,
    pub eta_seconds: Option<u64>,
    /// Number of parallel connections / fragments currently in use.
    pub connections: u32,
    pub stage: TransferStage,
    /// Short human-readable detail, e.g. "Video stream 1 of 2".
    pub detail: Option<String>,
}

impl TransferProgress {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            ..Default::default()
        }
    }
}

/// Bytes per second computed over a sliding window.
///
/// The meter is fed cumulative byte counts. A decreasing count (the transfer restarted
/// or was resumed under a new counter) restarts the window, so idle time and counter
/// resets are never mistaken for throughput.
#[derive(Debug)]
pub struct SpeedMeter {
    samples: std::collections::VecDeque<(std::time::Instant, u64)>,
    window_secs: f64,
}

impl SpeedMeter {
    pub fn new(window_secs: f64) -> Self {
        Self {
            samples: std::collections::VecDeque::new(),
            window_secs,
        }
    }

    /// Records the cumulative byte count and returns the current speed in bytes/second.
    pub fn tick(&mut self, total: u64) -> u64 {
        let now = std::time::Instant::now();
        if self.samples.back().is_some_and(|(_, last)| total < *last) {
            self.samples.clear();
        }
        self.samples.push_back((now, total));
        let cutoff = now - std::time::Duration::from_secs_f64(self.window_secs);
        // Keep the newest sample at or before the cutoff as the window's starting point.
        while self.samples.len() > 2 && self.samples[1].0 <= cutoff {
            self.samples.pop_front();
        }
        let Some((first_time, first_total)) = self.samples.front().copied() else {
            return 0;
        };
        let span = now.duration_since(first_time).as_secs_f64();
        if span <= 0.0 {
            0
        } else {
            ((total.saturating_sub(first_total)) as f64 / span) as u64
        }
    }

    /// Call when the transfer stops so that a later restart does not count idle time.
    pub fn reset(&mut self) {
        self.samples.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_meter_reports_zero_without_samples() {
        let mut meter = SpeedMeter::new(3.0);
        assert_eq!(meter.tick(0), 0);
    }

    #[test]
    fn speed_meter_averages_over_the_window() {
        let mut meter = SpeedMeter::new(3.0);
        meter.tick(0);
        std::thread::sleep(std::time::Duration::from_millis(120));
        let speed = meter.tick(120_000);
        assert!(speed > 200_000 && speed < 2_000_000, "unexpected speed {speed}");
    }

    #[test]
    fn speed_meter_ignores_counter_resets() {
        let mut meter = SpeedMeter::new(3.0);
        meter.tick(500_000);
        std::thread::sleep(std::time::Duration::from_millis(50));
        let speed = meter.tick(100);
        assert_eq!(speed, 0);
    }
}
