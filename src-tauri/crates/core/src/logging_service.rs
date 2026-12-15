//! Local diagnostic logging.
//!
//! Logs stay on the machine: a rotating text file in the application data directory
//! plus a bounded in-memory ring buffer that backs the in-app log viewer. Query strings
//! are stripped from URLs by default so that tokens in links are not written to disk.

use chrono::{SecondsFormat, Utc};
use serde::Serialize;
use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

const MAX_BUFFER_ENTRIES: usize = 2000;
const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    fn as_str(self) -> &'static str {
        match self {
            LogLevel::Debug => "DEBUG",
            LogLevel::Info => "INFO",
            LogLevel::Warn => "WARN",
            LogLevel::Error => "ERROR",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct LogEntry {
    pub timestamp: String,
    pub level: LogLevel,
    pub module: String,
    pub message: String,
}

pub struct LoggingService {
    log_dir: PathBuf,
    log_path: PathBuf,
    file: Mutex<Option<File>>,
    buffer: Mutex<VecDeque<LogEntry>>,
    verbose: AtomicBool,
    redact: AtomicBool,
    writes: AtomicU64,
}

impl LoggingService {
    pub fn new(log_dir: PathBuf) -> Self {
        let log_path = log_dir.join("gs-downloader.log");
        let file = std::fs::create_dir_all(&log_dir)
            .ok()
            .and_then(|_| OpenOptions::new().create(true).append(true).open(&log_path).ok());
        Self {
            log_dir,
            log_path,
            file: Mutex::new(file),
            buffer: Mutex::new(VecDeque::with_capacity(256)),
            verbose: AtomicBool::new(false),
            redact: AtomicBool::new(true),
            writes: AtomicU64::new(0),
        }
    }

    pub fn log_dir(&self) -> &PathBuf {
        &self.log_dir
    }

    pub fn log_path(&self) -> &PathBuf {
        &self.log_path
    }

    pub fn set_verbose(&self, verbose: bool) {
        self.verbose.store(verbose, Ordering::Relaxed);
    }

    pub fn set_redact_urls(&self, redact: bool) {
        self.redact.store(redact, Ordering::Relaxed);
    }

    pub fn log(&self, level: LogLevel, module: &str, message: impl AsRef<str>) {
        if level == LogLevel::Debug && !self.verbose.load(Ordering::Relaxed) {
            return;
        }
        let message = if self.redact.load(Ordering::Relaxed) {
            redact_urls(message.as_ref())
        } else {
            message.as_ref().to_string()
        };
        let entry = LogEntry {
            timestamp: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
            level,
            module: module.to_string(),
            message,
        };

        if let Ok(mut buffer) = self.buffer.lock() {
            if buffer.len() >= MAX_BUFFER_ENTRIES {
                buffer.pop_front();
            }
            buffer.push_back(entry.clone());
        }

        let mut guard = self.file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(file) = guard.as_mut() {
            let line = format!("[{}] {:<5} {}: {}\n", entry.timestamp, entry.level.as_str(), entry.module, entry.message);
            let _ = file.write_all(line.as_bytes());
            let count = self.writes.fetch_add(1, Ordering::Relaxed);
            if count % 200 == 0 {
                let _ = file.flush();
                if let Ok(meta) = file.metadata() {
                    if meta.len() > MAX_LOG_BYTES {
                        drop(guard);
                        self.rotate();
                        return;
                    }
                }
            }
        }
    }

    fn rotate(&self) {
        let mut guard = self.file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = None;
        let previous = self.log_path.with_extension("log.1");
        let _ = std::fs::rename(&self.log_path, previous);
        *guard = OpenOptions::new().create(true).append(true).open(&self.log_path).ok();
    }

    pub fn debug(&self, module: &str, message: impl AsRef<str>) {
        self.log(LogLevel::Debug, module, message);
    }

    pub fn info(&self, module: &str, message: impl AsRef<str>) {
        self.log(LogLevel::Info, module, message);
    }

    pub fn warn(&self, module: &str, message: impl AsRef<str>) {
        self.log(LogLevel::Warn, module, message);
    }

    pub fn error(&self, module: &str, message: impl AsRef<str>) {
        self.log(LogLevel::Error, module, message);
    }

    /// Most recent entries, oldest first, capped at `limit`.
    pub fn recent(&self, limit: usize) -> Vec<LogEntry> {
        let buffer = self.buffer.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let skip = buffer.len().saturating_sub(limit);
        buffer.iter().skip(skip).cloned().collect()
    }

    /// Clears the in-memory buffer. The log file on disk is left untouched so that
    /// diagnostics survive a crash.
    pub fn clear_buffer(&self) {
        self.buffer.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clear();
    }

    pub fn export_text(&self, limit: usize) -> String {
        self.recent(limit)
            .into_iter()
            .map(|e| format!("[{}] {:<5} {}: {}", e.timestamp, e.level.as_str(), e.module, e.message))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Replaces the query string of every URL in `text` with an ellipsis.
pub fn redact_urls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        let head = rest.as_bytes();
        let is_http = head.len() >= 7 && head[..7].eq_ignore_ascii_case(b"http://");
        let is_https = head.len() >= 8 && head[..8].eq_ignore_ascii_case(b"https://");
        if is_http || is_https {
            let end = rest
                .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ')' | ']' | '>' | '`'))
                .unwrap_or(rest.len());
            let token = &rest[..end];
            match token.find('?') {
                Some(q) if q + 1 < token.len() => {
                    out.push_str(&token[..=q]);
                    out.push('…');
                }
                _ => out.push_str(token),
            }
            index += end;
        } else {
            let ch = rest.chars().next().unwrap_or(' ');
            out.push(ch);
            index += ch.len_utf8();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_query_strings_only() {
        let text = "fetching https://example.com/a?token=secret&x=1 and http://b.example/c plus https://d.example/e";
        let redacted = redact_urls(text);
        assert!(!redacted.contains("secret"));
        assert_eq!(redact_urls("“{title}” is not valid"), "“{title}” is not valid");
        assert_eq!(redact_urls("https://a.example/é?x=1 done"), "https://a.example/é?… done");
        assert!(redacted.contains("https://example.com/a?…"));
        assert!(redacted.contains("http://b.example/c"));
        assert!(redacted.contains("https://d.example/e"));
    }

    #[test]
    fn writes_to_file_and_buffer() {
        let dir = tempfile::tempdir().unwrap();
        let logs = LoggingService::new(dir.path().to_path_buf());
        logs.info("test", "hello https://example.com/x?sig=abc");
        logs.debug("test", "not recorded unless verbose");
        let entries = logs.recent(10);
        assert_eq!(entries.len(), 1);
        assert!(entries[0].message.contains("https://example.com/x?…"));
        let file = std::fs::read_to_string(logs.log_path()).unwrap();
        assert!(file.contains("INFO  test: hello"));
        assert!(!file.contains("sig=abc"));

        logs.set_verbose(true);
        logs.debug("test", "now recorded");
        assert_eq!(logs.recent(10).len(), 2);
    }

    #[test]
    fn buffer_is_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let logs = LoggingService::new(dir.path().to_path_buf());
        for i in 0..(MAX_BUFFER_ENTRIES + 50) {
            logs.info("test", format!("entry {i}"));
        }
        let entries = logs.recent(MAX_BUFFER_ENTRIES + 100);
        assert_eq!(entries.len(), MAX_BUFFER_ENTRIES);
        assert!(entries.last().unwrap().message.contains("entry 2049"));
    }
}
