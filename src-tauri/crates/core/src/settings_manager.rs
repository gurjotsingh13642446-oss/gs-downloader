//! Persistent application settings.
//!
//! Settings live in SQLite as a single versioned JSON document. The typed
//! [`AppSettings`] struct is the contract with the frontend; every change is validated
//! before it is stored, and changes are broadcast so the shell (tray, autostart,
//! clipboard watcher, theme) can react.

use crate::error::{AppError, AppResult, ErrorCode};
use crate::events::{emit, names, EventSink};
use crate::logging_service::LoggingService;
use crate::storage::Database;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex, RwLock};

const SETTINGS_KEY: &str = "app";

pub const QUALITY_CHOICES: &[&str] = &["best", "2160", "1440", "1080", "720", "480", "360", "240", "144", "audio"];
pub const VIDEO_FORMATS: &[&str] = &["auto", "mp4", "mkv", "webm"];
pub const AUDIO_FORMATS: &[&str] = &["mp3", "m4a", "wav", "flac", "original"];
pub const VIDEO_CODECS: &[&str] = &["auto", "avc", "vp9", "av1", "hevc"];
pub const THEMES: &[&str] = &["dark", "light", "system"];
pub const ACCENTS: &[&str] = &["violet", "cyan", "blue", "emerald", "amber", "rose"];
pub const SUBTITLE_FORMATS: &[&str] = &["srt", "vtt", "ass", "ssa"];
pub const LANGUAGES: &[&str] = &["en"];
pub const FILENAME_TOKENS: &[&str] = &[
    "title", "uploader", "date", "year", "quality", "resolution", "ext", "id", "platform", "duration",
];

pub const MAX_SIMULTANEOUS_RANGE: (u32, u32) = (1, 8);
pub const MAX_RETRIES: u32 = 10;
pub const MAX_CONNECTIONS: u32 = 16;
pub const MAX_FRAGMENTS: u32 = 8;
/// 10 GB/s — a sanity bound, not a real-world limit.
pub const MAX_SPEED_LIMIT_KBPS: u64 = 10_000_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GeneralSettings {
    pub start_with_windows: bool,
    pub minimize_to_tray: bool,
    pub start_minimized: bool,
    pub language: String,
    pub resume_downloads_on_startup: bool,
    pub confirm_on_exit_with_active: bool,
    /// Disables non-essential animation.
    pub reduce_motion: bool,
    /// Disables blur and other costly effects.
    pub reduce_effects: bool,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            start_with_windows: false,
            minimize_to_tray: true,
            start_minimized: false,
            language: "en".into(),
            resume_downloads_on_startup: true,
            confirm_on_exit_with_active: true,
            reduce_motion: false,
            reduce_effects: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppearanceSettings {
    /// `dark` | `light` | `system`
    pub theme: String,
    pub accent: String,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            theme: "dark".into(),
            accent: "violet".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DownloadSettings {
    /// Permanent default folder. `None` means the suggested folder is used.
    pub default_dir: Option<String>,
    /// Folder used for the most recent download.
    pub last_used_dir: Option<String>,
    /// Ask for the destination before every download instead of using the remembered one.
    pub ask_each_time: bool,
    pub default_quality: String,
    pub default_video_format: String,
    pub default_audio_format: String,
    /// 0 = best available.
    pub default_audio_bitrate: u32,
    pub max_simultaneous: u32,
    pub auto_retries: u32,
    /// 0 = unlimited.
    pub speed_limit_kbps: u64,
    pub connections_per_download: u32,
    pub concurrent_fragments: u32,
    pub filename_template: String,
}

impl Default for DownloadSettings {
    fn default() -> Self {
        Self {
            default_dir: None,
            last_used_dir: None,
            ask_each_time: false,
            default_quality: "best".into(),
            default_video_format: "auto".into(),
            default_audio_format: "mp3".into(),
            default_audio_bitrate: 0,
            max_simultaneous: 2,
            auto_retries: 3,
            speed_limit_kbps: 0,
            connections_per_download: 4,
            concurrent_fragments: 3,
            filename_template: "{title}".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MediaSettings {
    /// Custom FFmpeg executable or directory. `None` uses the bundled build.
    pub ffmpeg_path: Option<String>,
    /// Custom yt-dlp executable. `None` uses the bundled build.
    pub ytdlp_path: Option<String>,
    pub preferred_video_codec: String,
    pub embed_metadata: bool,
    pub embed_thumbnail: bool,
    pub embed_subtitles: bool,
    pub subtitle_language: String,
    pub subtitle_format: String,
}

impl Default for MediaSettings {
    fn default() -> Self {
        Self {
            ffmpeg_path: None,
            ytdlp_path: None,
            preferred_video_codec: "auto".into(),
            embed_metadata: true,
            embed_thumbnail: false,
            embed_subtitles: false,
            subtitle_language: "en".into(),
            subtitle_format: "srt".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PrivacySettings {
    /// Disabled by default: reading the clipboard is a privacy decision.
    pub clipboard_monitoring: bool,
    /// 0 = keep history forever.
    pub history_retention_days: u32,
    pub verbose_logging: bool,
    /// When false, query strings are stripped from URLs before they are logged.
    pub log_full_urls: bool,
}

impl Default for PrivacySettings {
    fn default() -> Self {
        Self {
            clipboard_monitoring: false,
            history_retention_days: 0,
            verbose_logging: false,
            log_full_urls: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NotificationSettings {
    pub enabled: bool,
    /// Use the operating system's notification centre.
    pub native: bool,
    pub sound: bool,
    pub on_start: bool,
    pub on_complete: bool,
    pub on_failure: bool,
    pub on_attention: bool,
    pub on_queue_empty: bool,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            native: true,
            sound: false,
            on_start: true,
            on_complete: true,
            on_failure: true,
            on_attention: true,
            on_queue_empty: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppSettings {
    pub version: u32,
    pub general: GeneralSettings,
    pub appearance: AppearanceSettings,
    pub downloads: DownloadSettings,
    pub media: MediaSettings,
    pub privacy: PrivacySettings,
    pub notifications: NotificationSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            version: 1,
            general: GeneralSettings::default(),
            appearance: AppearanceSettings::default(),
            downloads: DownloadSettings::default(),
            media: MediaSettings::default(),
            privacy: PrivacySettings::default(),
            notifications: NotificationSettings::default(),
        }
    }
}

fn invalid(message: impl Into<String>) -> AppError {
    AppError::new(ErrorCode::InvalidSetting, message)
}

fn one_of(label: &str, value: &str, allowed: &[&str]) -> AppResult<()> {
    if allowed.contains(&value) {
        Ok(())
    } else {
        Err(invalid(format!("“{value}” is not a valid {label}.")))
    }
}

impl AppSettings {
    /// Checks every constrained value. Called before anything is persisted.
    pub fn validate(&self) -> AppResult<()> {
        one_of("theme", &self.appearance.theme, THEMES)?;
        one_of("accent colour", &self.appearance.accent, ACCENTS)?;
        one_of("language", &self.general.language, LANGUAGES)?;

        let d = &self.downloads;
        one_of("default quality", &d.default_quality, QUALITY_CHOICES)?;
        one_of("default video format", &d.default_video_format, VIDEO_FORMATS)?;
        one_of("default audio format", &d.default_audio_format, AUDIO_FORMATS)?;
        if d.max_simultaneous < MAX_SIMULTANEOUS_RANGE.0 || d.max_simultaneous > MAX_SIMULTANEOUS_RANGE.1 {
            return Err(invalid(format!(
                "Maximum simultaneous downloads must be between {} and {}.",
                MAX_SIMULTANEOUS_RANGE.0, MAX_SIMULTANEOUS_RANGE.1
            )));
        }
        if d.auto_retries > MAX_RETRIES {
            return Err(invalid(format!("Automatic retries must be {MAX_RETRIES} or fewer.")));
        }
        if d.connections_per_download == 0 || d.connections_per_download > MAX_CONNECTIONS {
            return Err(invalid(format!("Connections per download must be between 1 and {MAX_CONNECTIONS}.")));
        }
        if d.concurrent_fragments == 0 || d.concurrent_fragments > MAX_FRAGMENTS {
            return Err(invalid(format!("Concurrent fragments must be between 1 and {MAX_FRAGMENTS}.")));
        }
        if d.speed_limit_kbps > MAX_SPEED_LIMIT_KBPS {
            return Err(invalid("The speed limit is too large."));
        }
        if d.default_audio_bitrate > 512 {
            return Err(invalid("Audio bitrate must be 512 kbps or lower."));
        }
        for dir in [&d.default_dir, &d.last_used_dir].into_iter().flatten() {
            validate_dir_string(dir)?;
        }
        validate_filename_template(&d.filename_template)?;

        let m = &self.media;
        one_of("preferred video codec", &m.preferred_video_codec, VIDEO_CODECS)?;
        one_of("subtitle format", &m.subtitle_format, SUBTITLE_FORMATS)?;
        validate_language_tag(&m.subtitle_language)?;
        for path in [&m.ffmpeg_path, &m.ytdlp_path].into_iter().flatten() {
            if !Path::new(path).is_absolute() {
                return Err(invalid("Custom tool locations must be absolute paths."));
            }
        }

        if self.privacy.history_retention_days > 3650 {
            return Err(invalid("History retention must be 10 years or less."));
        }
        Ok(())
    }
}

fn validate_dir_string(dir: &str) -> AppResult<()> {
    let path = Path::new(dir);
    if dir.trim().is_empty() || !path.is_absolute() || dir.contains('\0') {
        return Err(invalid("The default download folder must be an absolute path."));
    }
    Ok(())
}

fn validate_language_tag(tag: &str) -> AppResult<()> {
    let valid = !tag.is_empty()
        && tag.len() <= 16
        && tag
            .split('-')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric()));
    if valid {
        Ok(())
    } else {
        Err(invalid(format!("“{tag}” is not a valid language code.")))
    }
}

/// Checks the file name template: balanced tokens, known token names, no path separators.
pub fn validate_filename_template(template: &str) -> AppResult<()> {
    if template.trim().is_empty() {
        return Err(invalid("The file name template cannot be empty."));
    }
    if template.chars().count() > 120 {
        return Err(invalid("The file name template is too long (120 characters maximum)."));
    }
    if template.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|', '\0']) {
        return Err(invalid("The file name template cannot contain path separators or reserved characters."));
    }
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            return Err(invalid("The file name template has an unclosed “{”."));
        };
        let token = &after[..end];
        if !FILENAME_TOKENS.contains(&token) {
            return Err(invalid(format!(
                "Unknown file name token “{{{token}}}”. Available tokens: {}.",
                FILENAME_TOKENS.iter().map(|t| format!("{{{t}}}")).collect::<Vec<_>>().join(", ")
            )));
        }
        rest = &after[end + 1..];
    }
    if template.contains('}') && !template.contains('{') {
        return Err(invalid("The file name template has an unmatched “}”."));
    }
    Ok(())
}

/// Values available to the file name template.
#[derive(Debug, Clone, Default)]
pub struct FilenameVars<'a> {
    pub title: &'a str,
    pub uploader: &'a str,
    /// `YYYY-MM-DD`
    pub date: &'a str,
    pub year: &'a str,
    /// e.g. `1080p`
    pub quality: &'a str,
    /// e.g. `1920x1080`
    pub resolution: &'a str,
    pub ext: &'a str,
    pub id: &'a str,
    pub platform: &'a str,
    /// e.g. `03-25`
    pub duration: &'a str,
}

impl FilenameVars<'_> {
    fn get(&self, token: &str) -> Option<&str> {
        Some(match token {
            "title" => self.title,
            "uploader" => self.uploader,
            "date" => self.date,
            "year" => self.year,
            "quality" => self.quality,
            "resolution" => self.resolution,
            "ext" => self.ext,
            "id" => self.id,
            "platform" => self.platform,
            "duration" => self.duration,
            _ => return None,
        })
    }
}

/// Expands a file name template. Empty tokens collapse and stray separators are tidied
/// so that a missing uploader does not leave ` - ` behind.
pub fn render_filename_template(template: &str, vars: &FilenameVars<'_>) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        match rest[start + 1..].find('}') {
            Some(end) => {
                let token = &rest[start + 1..start + 1 + end];
                out.push_str(vars.get(token).unwrap_or(""));
                rest = &rest[start + end + 2..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);

    let mut cleaned = out.split_whitespace().collect::<Vec<_>>().join(" ");
    loop {
        let trimmed = cleaned
            .trim_start_matches(['-', '_', '·', '|'])
            .trim_end_matches(['-', '_', '·', '|'])
            .trim();
        if trimmed.len() == cleaned.len() {
            break;
        }
        cleaned = trimmed.to_string();
    }
    cleaned
}

/// Recursively merges a JSON patch into `base`. Objects merge key by key; every other
/// value replaces the base.
fn merge(base: &mut Value, patch: Value) {
    match (base, patch) {
        (Value::Object(base_map), Value::Object(patch_map)) => {
            for (key, value) in patch_map {
                match base_map.get_mut(&key) {
                    Some(existing) if existing.is_object() && value.is_object() => merge(existing, value),
                    _ => {
                        base_map.insert(key, value);
                    }
                }
            }
        }
        (slot, value) => *slot = value,
    }
}

/// Collects the dotted paths of every leaf in a JSON object.
fn collect_paths(value: &Value, prefix: &str, out: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                let path = if prefix.is_empty() { key.clone() } else { format!("{prefix}.{key}") };
                collect_paths(child, &path, out);
            }
        }
        _ => {
            out.insert(prefix.to_string());
        }
    }
}

type Listener = Box<dyn Fn(&AppSettings) + Send + Sync>;

pub struct SettingsManager {
    db: Arc<Database>,
    events: Arc<dyn EventSink>,
    logs: Arc<LoggingService>,
    current: RwLock<AppSettings>,
    listeners: Mutex<Vec<Listener>>,
}

impl SettingsManager {
    /// Loads settings from the database, falling back to defaults when nothing is
    /// stored or the stored document cannot be read.
    pub fn load(db: Arc<Database>, events: Arc<dyn EventSink>, logs: Arc<LoggingService>) -> AppResult<Arc<Self>> {
        let stored: Option<String> = db.with(|conn| {
            let mut stmt = conn.prepare("SELECT value FROM settings WHERE key = ?1")?;
            let mut rows = stmt.query([SETTINGS_KEY])?;
            Ok(match rows.next()? {
                Some(row) => Some(row.get(0)?),
                None => None,
            })
        })?;

        let settings = match stored {
            None => AppSettings::default(),
            Some(json) => match serde_json::from_str::<AppSettings>(&json) {
                Ok(parsed) if parsed.validate().is_ok() => parsed,
                Ok(parsed) => {
                    logs.warn(
                        "settings",
                        format!("Stored settings failed validation ({}); using defaults.", parsed.validate().unwrap_err()),
                    );
                    AppSettings::default()
                }
                Err(err) => {
                    logs.warn("settings", format!("Stored settings could not be read ({err}); using defaults."));
                    AppSettings::default()
                }
            },
        };

        let manager = Arc::new(Self {
            db,
            events,
            logs,
            current: RwLock::new(settings),
            listeners: Mutex::new(Vec::new()),
        });
        manager.persist(&manager.get())?;
        Ok(manager)
    }

    pub fn get(&self) -> AppSettings {
        self.current.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    /// Replaces the whole document after validating it.
    pub fn replace(&self, settings: AppSettings) -> AppResult<AppSettings> {
        settings.validate()?;
        self.persist(&settings)?;
        *self.current.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = settings.clone();
        self.notify(&settings);
        Ok(settings)
    }

    /// Applies a partial update, e.g. `{"downloads": {"max_simultaneous": 3}}`.
    pub fn patch(&self, patch: &Value) -> AppResult<AppSettings> {
        let current = self.get();
        let base = serde_json::to_value(&current)?;
        let known = {
            let mut paths = BTreeSet::new();
            collect_paths(&base, "", &mut paths);
            paths
        };
        let mut requested = BTreeSet::new();
        collect_paths(patch, "", &mut requested);
        if let Some(unknown) = requested.iter().find(|path| !known.contains(*path)) {
            return Err(invalid(format!("Unknown setting “{unknown}”.")));
        }

        let mut merged = base;
        merge(&mut merged, patch.clone());
        let next: AppSettings = serde_json::from_value(merged)
            .map_err(|err| invalid(format!("The setting value is not valid: {err}")))?;
        self.replace(next)
    }

    /// Applies a typed mutation.
    pub fn update(&self, f: impl FnOnce(&mut AppSettings)) -> AppResult<AppSettings> {
        let mut next = self.get();
        f(&mut next);
        self.replace(next)
    }

    pub fn reset(&self) -> AppResult<AppSettings> {
        self.replace(AppSettings::default())
    }

    /// Registers a callback invoked after every successful change.
    pub fn on_change(&self, listener: impl Fn(&AppSettings) + Send + Sync + 'static) {
        self.listeners
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(Box::new(listener));
    }

    fn persist(&self, settings: &AppSettings) -> AppResult<()> {
        let json = serde_json::to_string(settings)?;
        self.db.with(|conn| {
            conn.execute(
                "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                [SETTINGS_KEY, json.as_str(), &Utc::now().to_rfc3339()],
            )?;
            Ok(())
        })
    }

    fn notify(&self, settings: &AppSettings) {
        let listeners = self.listeners.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        for listener in listeners.iter() {
            listener(settings);
        }
        emit(self.events.as_ref(), names::SETTINGS_CHANGED, settings);
        self.logs.debug("settings", "settings changed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::NoopSink;
    use serde_json::json;

    fn manager() -> (tempfile::TempDir, Arc<SettingsManager>) {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Database::open(&dir.path().join("data.db")).unwrap());
        let logs = Arc::new(LoggingService::new(dir.path().join("logs")));
        let settings = SettingsManager::load(db, Arc::new(NoopSink), logs).unwrap();
        (dir, settings)
    }

    #[test]
    fn defaults_are_valid() {
        AppSettings::default().validate().unwrap();
        assert_eq!(AppSettings::default().downloads.max_simultaneous, 2);
    }

    #[test]
    fn patch_updates_only_requested_fields() {
        let (_dir, settings) = manager();
        let next = settings.patch(&json!({"downloads": {"max_simultaneous": 4}})).unwrap();
        assert_eq!(next.downloads.max_simultaneous, 4);
        assert_eq!(next.downloads.auto_retries, 3);
        assert_eq!(settings.get().downloads.max_simultaneous, 4);
    }

    #[test]
    fn patch_rejects_unknown_keys_and_bad_values() {
        let (_dir, settings) = manager();
        let err = settings.patch(&json!({"downloads": {"max_simultaneousx": 4}})).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidSetting);
        assert!(err.message.contains("downloads.max_simultaneousx"));

        let err = settings.patch(&json!({"downloads": {"max_simultaneous": 99}})).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidSetting);

        let err = settings.patch(&json!({"appearance": {"theme": "neon"}})).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidSetting);

        let err = settings.patch(&json!({"downloads": {"max_simultaneous": "many"}})).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidSetting);
    }

    #[test]
    fn settings_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data.db");
        let default_dir = dir.path().join("Downloads").to_string_lossy().into_owned();
        let logs = Arc::new(LoggingService::new(dir.path().join("logs")));
        {
            let db = Arc::new(Database::open(&db_path).unwrap());
            let settings = SettingsManager::load(db, Arc::new(NoopSink), logs.clone()).unwrap();
            settings
                .patch(&json!({
                    "appearance": {"theme": "light", "accent": "cyan"},
                    "privacy": {"clipboard_monitoring": true},
                    "downloads": {"speed_limit_kbps": 2048, "default_dir": default_dir}
                }))
                .unwrap();
        }
        let db = Arc::new(Database::open(&db_path).unwrap());
        let settings = SettingsManager::load(db, Arc::new(NoopSink), logs).unwrap();
        let loaded = settings.get();
        assert_eq!(loaded.appearance.theme, "light");
        assert_eq!(loaded.appearance.accent, "cyan");
        assert!(loaded.privacy.clipboard_monitoring);
        assert_eq!(loaded.downloads.speed_limit_kbps, 2048);
        assert_eq!(loaded.downloads.default_dir.as_deref(), Some(default_dir.as_str()));
    }

    #[test]
    fn unreadable_stored_settings_fall_back_to_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Database::open(&dir.path().join("data.db")).unwrap());
        db.with(|conn| {
            conn.execute(
                "INSERT INTO settings (key, value, updated_at) VALUES ('app', '{\"appearance\":{\"theme\":\"neon\"}}', 'now')",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        let logs = Arc::new(LoggingService::new(dir.path().join("logs")));
        let settings = SettingsManager::load(db, Arc::new(NoopSink), logs).unwrap();
        assert_eq!(settings.get().appearance.theme, "dark");
    }

    #[test]
    fn listeners_and_reset() {
        let (_dir, settings) = manager();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        settings.on_change(move |s| sink.lock().unwrap().push(s.appearance.theme.clone()));
        settings.patch(&json!({"appearance": {"theme": "light"}})).unwrap();
        settings.reset().unwrap();
        assert_eq!(*seen.lock().unwrap(), vec!["light".to_string(), "dark".to_string()]);
    }

    #[test]
    fn filename_template_validation() {
        validate_filename_template("{title}").unwrap();
        validate_filename_template("{title} - {uploader} [{quality}]").unwrap();
        assert!(validate_filename_template("").is_err());
        assert!(validate_filename_template("{title").is_err());
        assert!(validate_filename_template("{unknown}").is_err());
        assert!(validate_filename_template("../{title}").is_err());
        assert!(validate_filename_template("C:\\{title}").is_err());
    }

    #[test]
    fn filename_template_rendering() {
        let vars = FilenameVars {
            title: "My Video",
            uploader: "",
            quality: "1080p",
            ..Default::default()
        };
        assert_eq!(render_filename_template("{title}", &vars), "My Video");
        assert_eq!(render_filename_template("{uploader} - {title}", &vars), "My Video");
        assert_eq!(render_filename_template("{title} ({quality})", &vars), "My Video (1080p)");
        assert_eq!(render_filename_template("{title} - {uploader}", &vars), "My Video");
    }
}
