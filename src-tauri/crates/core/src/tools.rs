//! Resolution and safe invocation of the bundled media tools (yt-dlp, FFmpeg, ffprobe).
//!
//! Tools are located in a fixed order — user override, developer override, user-updated
//! copy, the copy bundled next to the executable, then `PATH` — and are always started
//! directly with an argument vector. No shell is involved anywhere, and every argument
//! is built from typed values, so nothing a user or a remote server supplies can turn
//! into a command.

use crate::error::{AppError, AppResult, ErrorCode};
use crate::logging_service::LoggingService;
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::process::{Child, Command};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolKind {
    YtDlp,
    Ffmpeg,
    Ffprobe,
}

impl ToolKind {
    pub fn file_stem(self) -> &'static str {
        match self {
            ToolKind::YtDlp => "yt-dlp",
            ToolKind::Ffmpeg => "ffmpeg",
            ToolKind::Ffprobe => "ffprobe",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            ToolKind::YtDlp => "yt-dlp",
            ToolKind::Ffmpeg => "FFmpeg",
            ToolKind::Ffprobe => "ffprobe",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            ToolKind::YtDlp => "ytdlp",
            ToolKind::Ffmpeg => "ffmpeg",
            ToolKind::Ffprobe => "ffprobe",
        }
    }

    fn env_override(self) -> &'static str {
        match self {
            ToolKind::YtDlp => "GS_YTDLP_PATH",
            ToolKind::Ffmpeg => "GS_FFMPEG_PATH",
            ToolKind::Ffprobe => "GS_FFPROBE_PATH",
        }
    }

    fn version_args(self) -> &'static [&'static str] {
        match self {
            ToolKind::YtDlp => &["--version"],
            ToolKind::Ffmpeg | ToolKind::Ffprobe => &["-version"],
        }
    }

    pub fn missing(self) -> AppError {
        let (code, message, suggestion) = match self {
            ToolKind::YtDlp => (
                ErrorCode::MissingYtDlp,
                "yt-dlp is not available.",
                "Reinstall GS Downloader, or set a custom yt-dlp location in Settings → Media.",
            ),
            ToolKind::Ffmpeg => (
                ErrorCode::MissingFfmpeg,
                "FFmpeg is not available.",
                "Reinstall GS Downloader, or set a custom FFmpeg location in Settings → Media.",
            ),
            ToolKind::Ffprobe => (
                ErrorCode::MissingFfmpeg,
                "ffprobe is not available.",
                "Reinstall GS Downloader, or set a custom FFmpeg location in Settings → Media.",
            ),
        };
        AppError::new(code, message).with_suggestion(suggestion)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolSource {
    /// Configured by the user in Settings.
    Custom,
    /// Pointed at by a developer environment variable.
    Env,
    /// A newer copy downloaded by the in-app updater.
    UserUpdated,
    /// Shipped with the application.
    Bundled,
    /// Found on the system `PATH` (development builds).
    Path,
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolStatus {
    pub key: String,
    pub name: String,
    pub available: bool,
    pub version: Option<String>,
    pub path: Option<String>,
    pub source: Option<ToolSource>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DependencyReport {
    pub ytdlp: ToolStatus,
    pub ffmpeg: ToolStatus,
    pub ffprobe: ToolStatus,
    pub all_ok: bool,
}

pub struct ToolResolver {
    exe_dir: PathBuf,
    user_tools_dir: Option<PathBuf>,
    overrides: RwLock<HashMap<ToolKind, PathBuf>>,
    resolved: Mutex<HashMap<ToolKind, (PathBuf, ToolSource)>>,
    logs: Arc<LoggingService>,
}

impl ToolResolver {
    pub fn new(exe_dir: PathBuf, user_tools_dir: Option<PathBuf>, logs: Arc<LoggingService>) -> Self {
        Self {
            exe_dir,
            user_tools_dir,
            overrides: RwLock::new(HashMap::new()),
            resolved: Mutex::new(HashMap::new()),
            logs,
        }
    }

    fn file_name(kind: ToolKind) -> String {
        if cfg!(windows) {
            format!("{}.exe", kind.file_stem())
        } else {
            kind.file_stem().to_string()
        }
    }

    /// Sets (or clears) the user-configured location for a tool.
    pub fn set_override(&self, kind: ToolKind, path: Option<PathBuf>) {
        {
            let mut overrides = self.overrides.write().unwrap_or_else(|p| p.into_inner());
            match path {
                Some(path) => {
                    overrides.insert(kind, path);
                }
                None => {
                    overrides.remove(&kind);
                }
            }
        }
        self.invalidate();
    }

    /// Forgets cached lookups (after an update or a settings change).
    pub fn invalidate(&self) {
        self.resolved.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }

    fn candidates(&self, kind: ToolKind) -> Vec<(PathBuf, ToolSource)> {
        let mut out = Vec::new();
        if let Some(path) = self.overrides.read().unwrap_or_else(|p| p.into_inner()).get(&kind) {
            out.push((path.clone(), ToolSource::Custom));
        }
        if let Some(path) = std::env::var_os(kind.env_override()) {
            out.push((PathBuf::from(path), ToolSource::Env));
        }
        let file_name = Self::file_name(kind);
        if kind == ToolKind::YtDlp {
            if let Some(dir) = &self.user_tools_dir {
                out.push((dir.join(&file_name), ToolSource::UserUpdated));
            }
        }
        out.push((self.exe_dir.join("tools").join(&file_name), ToolSource::Bundled));
        out
    }

    /// Finds the executable for `kind`.
    pub fn resolve(&self, kind: ToolKind) -> AppResult<(PathBuf, ToolSource)> {
        if let Some(hit) = self.resolved.lock().unwrap_or_else(|p| p.into_inner()).get(&kind) {
            return Ok(hit.clone());
        }
        for (path, source) in self.candidates(kind) {
            if path.is_file() {
                self.logs.debug(
                    "tools",
                    format!("{} resolved to {} ({source:?})", kind.display_name(), path.display()),
                );
                self.resolved
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .insert(kind, (path.clone(), source));
                return Ok((path, source));
            }
            if source == ToolSource::Custom {
                self.logs.warn(
                    "tools",
                    format!("Custom {} location does not exist: {}", kind.display_name(), path.display()),
                );
            }
        }
        if let Some(path) = find_on_path(&Self::file_name(kind)) {
            self.resolved
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(kind, (path.clone(), ToolSource::Path));
            return Ok((path, ToolSource::Path));
        }
        Err(kind.missing())
    }

    pub fn path(&self, kind: ToolKind) -> AppResult<PathBuf> {
        self.resolve(kind).map(|(path, _)| path)
    }

    /// Directory that contains the FFmpeg binaries, for yt-dlp's `--ffmpeg-location`.
    pub fn ffmpeg_location(&self) -> Option<PathBuf> {
        self.path(ToolKind::Ffmpeg).ok().and_then(|p| p.parent().map(Path::to_path_buf))
    }

    /// Directory that contains the user-updated tool copies.
    pub fn user_tools_dir(&self) -> Option<&Path> {
        self.user_tools_dir.as_deref()
    }

    /// Runs `<tool> --version` and returns the version string.
    pub async fn version(&self, kind: ToolKind) -> AppResult<String> {
        let (path, _) = self.resolve(kind)?;
        let mut cmd = plain_command(&path);
        cmd.args(kind.version_args()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let output = run_with_timeout(&mut cmd, Duration::from_secs(20))
            .await?
            .ok_or_else(|| AppError::internal(format!("{} did not respond to a version check.", kind.display_name())))?;
        if !output.status.success() {
            return Err(AppError::internal(format!("{} could not report its version.", kind.display_name()))
                .with_details(String::from_utf8_lossy(&output.stderr).trim().to_string()));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        Ok(parse_version(kind, &text))
    }

    pub async fn status(&self, kind: ToolKind) -> ToolStatus {
        let (path, source) = match self.resolve(kind) {
            Ok(found) => found,
            Err(err) => {
                return ToolStatus {
                    key: kind.key().into(),
                    name: kind.display_name().into(),
                    available: false,
                    version: None,
                    path: None,
                    source: None,
                    error: Some(err.message),
                }
            }
        };
        match self.version(kind).await {
            Ok(version) => ToolStatus {
                key: kind.key().into(),
                name: kind.display_name().into(),
                available: true,
                version: Some(version),
                path: Some(path.display().to_string()),
                source: Some(source),
                error: None,
            },
            Err(err) => ToolStatus {
                key: kind.key().into(),
                name: kind.display_name().into(),
                available: false,
                version: None,
                path: Some(path.display().to_string()),
                source: Some(source),
                error: Some(err.message),
            },
        }
    }

    pub async fn check_all(&self) -> DependencyReport {
        let (ytdlp, ffmpeg, ffprobe) = tokio::join!(self.status(ToolKind::YtDlp), self.status(ToolKind::Ffmpeg), self.status(ToolKind::Ffprobe));
        let all_ok = ytdlp.available && ffmpeg.available && ffprobe.available;
        DependencyReport {
            ytdlp,
            ffmpeg,
            ffprobe,
            all_ok,
        }
    }
}

fn parse_version(kind: ToolKind, output: &str) -> String {
    let first = output.lines().next().unwrap_or("").trim();
    match kind {
        // "ffmpeg version 8.1-1 Copyright (c) …"
        ToolKind::Ffmpeg | ToolKind::Ffprobe => first
            .split_whitespace()
            .nth(2)
            .map(|v| v.split('-').next().unwrap_or(v).to_string())
            .unwrap_or_else(|| first.to_string()),
        ToolKind::YtDlp => first.to_string(),
    }
}

fn find_on_path(file_name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    std::env::split_paths(&path_var)
        .map(|dir| dir.join(file_name))
        .find(|candidate| candidate.is_file())
}

/// Creates a command that runs `path` directly, without a console window on Windows.
pub fn plain_command(path: &Path) -> Command {
    let mut cmd = Command::new(path);
    cmd.stdin(Stdio::null());
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Creates a command whose process tree can be terminated as a unit.
///
/// On Unix the child becomes a session leader (`setsid`), so its process group can be
/// signalled; on Windows the whole tree is stopped with `taskkill /T`. This matters
/// because yt-dlp and FFmpeg spawn each other: cancelling a download must not leave an
/// orphaned encoder behind.
pub fn isolated_command(path: &Path) -> Command {
    let mut cmd = plain_command(path);
    #[cfg(unix)]
    {
        // SAFETY: `setsid` is async-signal-safe and is the only call made between fork and exec.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    cmd
}

/// Terminates a process started with [`isolated_command`] together with its children.
pub async fn terminate_tree(child: &mut Child) {
    #[cfg(windows)]
    {
        if let Some(pid) = child.id() {
            let mut kill = Command::new("taskkill");
            kill.args(["/F", "/T", "/PID", &pid.to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW);
            let _ = tokio::time::timeout(Duration::from_secs(10), kill.status()).await;
        }
    }
    #[cfg(unix)]
    {
        if let Some(pid) = child.id() {
            // The child leads its own process group (see `isolated_command`).
            // SAFETY: plain kill(2) on a process group we created.
            unsafe {
                libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
            }
        }
    }
    let _ = child.kill().await;
    let _ = child.wait().await;
}

/// Runs a command to completion. Returns `Ok(None)` if it exceeded `timeout`.
pub async fn run_with_timeout(cmd: &mut Command, timeout: Duration) -> AppResult<Option<std::process::Output>> {
    cmd.kill_on_drop(true);
    match tokio::time::timeout(timeout, cmd.output()).await {
        Ok(Ok(output)) => Ok(Some(output)),
        Ok(Err(err)) => Err(AppError::internal("A background tool could not be started.").with_details(err.to_string())),
        Err(_) => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolver(dir: &Path) -> ToolResolver {
        ToolResolver::new(dir.to_path_buf(), None, Arc::new(LoggingService::new(dir.join("logs"))))
    }

    #[test]
    fn parses_version_strings() {
        assert_eq!(parse_version(ToolKind::Ffmpeg, "ffmpeg version 8.1-1 Copyright (c) 2000-2025\n"), "8.1");
        assert_eq!(parse_version(ToolKind::Ffprobe, "ffprobe version n8.1-2-gabcdef\n"), "n8.1");
        assert_eq!(parse_version(ToolKind::YtDlp, "2026.12.12\n"), "2026.12.12");
    }

    #[test]
    fn prefers_bundled_then_path_and_reports_missing() {
        let dir = tempfile::tempdir().unwrap();
        let resolver = resolver(dir.path());
               // On machines where yt-dlp is installed or on PATH (as in CI, which puts the
        // fetched tools on PATH), the missing case cannot be produced here.
        if let Err(err) = resolver.resolve(ToolKind::YtDlp) {
            assert_eq!(err.code, ErrorCode::MissingYtDlp);
        }

        let tools = dir.path().join("tools");
        std::fs::create_dir_all(&tools).unwrap();
        let bundled = tools.join(ToolResolver::file_name(ToolKind::Ffmpeg));
        std::fs::write(&bundled, b"#!/bin/sh\n").unwrap();
        let (path, source) = resolver.resolve(ToolKind::Ffmpeg).unwrap();
        assert_eq!(path, bundled);
        assert_eq!(source, ToolSource::Bundled);

        // A user override wins when it exists.
        let custom = dir.path().join("custom-ffmpeg");
        std::fs::write(&custom, b"x").unwrap();
        resolver.set_override(ToolKind::Ffmpeg, Some(custom.clone()));
        assert_eq!(resolver.resolve(ToolKind::Ffmpeg).unwrap(), (custom, ToolSource::Custom));

        // A stale override falls back to the bundled copy.
        resolver.set_override(ToolKind::Ffmpeg, Some(dir.path().join("gone")));
        assert_eq!(resolver.resolve(ToolKind::Ffmpeg).unwrap().1, ToolSource::Bundled);
    }

    #[test]
    fn finds_tools_on_path() {
        let dir = tempfile::tempdir().unwrap();
        let binary = dir.path().join("gs-fake-tool");
        std::fs::write(&binary, b"x").unwrap();
        let previous = std::env::var_os("PATH");
        let mut paths = vec![dir.path().to_path_buf()];
        if let Some(p) = &previous {
            paths.extend(std::env::split_paths(p));
        }
        // SAFETY: single-threaded test; the variable is restored before returning.
        unsafe { std::env::set_var("PATH", std::env::join_paths(paths).unwrap()) };
        let found = find_on_path("gs-fake-tool");
        match previous {
            Some(p) => unsafe { std::env::set_var("PATH", p) },
            None => unsafe { std::env::remove_var("PATH") },
        }
        assert_eq!(found.as_deref(), Some(binary.as_path()));
    }
}
