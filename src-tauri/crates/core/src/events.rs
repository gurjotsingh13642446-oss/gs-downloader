//! Event plumbing between the engine and the desktop shell.
//!
//! The engine never talks to Tauri directly. It publishes JSON payloads through an
//! [`EventSink`]; the desktop shell forwards them to the webview as events and the
//! tests record them.

use serde::Serialize;
use serde_json::Value;

/// Event names. Keep in sync with `src/lib/events.ts`.
pub mod names {
    pub const QUEUE_ITEM: &str = "queue:item";
    pub const QUEUE_PROGRESS: &str = "queue:progress";
    pub const HISTORY_CHANGED: &str = "history:changed";
    pub const NOTIFICATION: &str = "notification:new";
    pub const CLIPBOARD_URL: &str = "clipboard:url";
    pub const CONVERTER_JOB: &str = "converter:job";
    pub const CONVERTER_PROGRESS: &str = "converter:progress";
    pub const SETTINGS_CHANGED: &str = "settings:changed";
    pub const UPDATE_PROGRESS: &str = "update:progress";
    pub const NAVIGATE: &str = "app:navigate";
    pub const TOOLS_CHANGED: &str = "tools:changed";
}

/// Receives engine events. Implementations must be cheap and non-blocking.
pub trait EventSink: Send + Sync {
    fn emit(&self, event: &str, payload: Value);
}

/// Drops every event. Useful for tests and headless use.
pub struct NoopSink;

impl EventSink for NoopSink {
    fn emit(&self, _event: &str, _payload: Value) {}
}

/// Serializes `payload` and hands it to the sink. Serialization failures are ignored:
/// a malformed event must never break an in-flight download.
pub fn emit<T: Serialize>(sink: &dyn EventSink, event: &str, payload: &T) {
    if let Ok(value) = serde_json::to_value(payload) {
        sink.emit(event, value);
    }
}
