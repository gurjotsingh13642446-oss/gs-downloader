//! Shared HTTP client.
//!
//! One client (and therefore one connection pool) is used by the direct download
//! engine, thumbnail fetcher and tool updater.

use std::time::Duration;

pub const USER_AGENT: &str = concat!("GS-Downloader/", env!("CARGO_PKG_VERSION"));

pub fn build_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::limited(10))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}
