//! Global token-bucket rate limiter shared by all direct downloads.
//!
//! A single bucket enforces the *total* speed limit across every connection of every
//! active download, so raising the number of connections never exceeds the user's cap.

use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::time::sleep;

#[derive(Debug)]
struct State {
    /// Bytes per second, or `None` for unlimited.
    rate: Option<u64>,
    tokens: f64,
    last_refill: Instant,
}

#[derive(Debug)]
pub struct SpeedLimiter {
    state: Mutex<State>,
}

impl Default for SpeedLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl SpeedLimiter {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(State {
                rate: None,
                tokens: 0.0,
                last_refill: Instant::now(),
            }),
        }
    }

    /// Sets the limit in bytes per second. `None` or `Some(0)` means unlimited.
    pub fn set_rate(&self, bytes_per_sec: Option<u64>) {
        let mut state = self.lock();
        state.rate = bytes_per_sec.filter(|r| *r > 0);
        state.tokens = 0.0;
        state.last_refill = Instant::now();
    }

    pub fn rate(&self) -> Option<u64> {
        self.lock().rate
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Waits until `bytes` tokens are available, then consumes them.
    ///
    /// Callers should request modest amounts (one network chunk) so that a pause or a
    /// limit change takes effect promptly.
    pub async fn acquire(&self, bytes: u64) {
        let wait = {
            let mut state = self.lock();
            let Some(rate) = state.rate else { return };
            let now = Instant::now();
            let elapsed = now.saturating_duration_since(state.last_refill).as_secs_f64();
            // A burst of a quarter second keeps throughput smooth without allowing spikes.
            let burst = (rate as f64 * 0.25).max(64.0 * 1024.0);
            state.tokens = (state.tokens + elapsed * rate as f64).min(burst);
            let needed = bytes as f64;
            if state.tokens >= needed {
                state.tokens -= needed;
                return;
            }
            let wait_secs = (needed - state.tokens) / rate as f64;
            state.tokens = 0.0;
            // Reserve the tokens by moving the refill clock forward.
            state.last_refill = (now + Duration::from_secs_f64(wait_secs)).max(state.last_refill);
            wait_secs
        };
        if wait > 0.0 {
            sleep(Duration::from_secs_f64(wait)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn unlimited_does_not_wait() {
        let limiter = SpeedLimiter::new();
        let start = Instant::now();
        limiter.acquire(50 * 1024 * 1024).await;
        assert!(start.elapsed() < Duration::from_millis(50));
    }

    #[tokio::test]
    async fn limited_transfer_is_throttled() {
        let limiter = SpeedLimiter::new();
        limiter.set_rate(Some(200_000)); // 200 KB/s
        let start = Instant::now();
        // First 64 KB fits in the burst, the next 200 KB must take about one second.
        limiter.acquire(64 * 1024).await;
        limiter.acquire(200_000).await;
        let elapsed = start.elapsed();
        assert!(elapsed >= Duration::from_millis(850), "elapsed {elapsed:?}");
        assert!(elapsed < Duration::from_millis(1600), "elapsed {elapsed:?}");
    }

    #[tokio::test]
    async fn changing_the_limit_takes_effect_immediately() {
        let limiter = SpeedLimiter::new();
        limiter.set_rate(Some(1_000));
        assert_eq!(limiter.rate(), Some(1_000));
        limiter.set_rate(None);
        assert_eq!(limiter.rate(), None);
        let start = Instant::now();
        limiter.acquire(10 * 1024 * 1024).await;
        assert!(start.elapsed() < Duration::from_millis(50));
    }
}
