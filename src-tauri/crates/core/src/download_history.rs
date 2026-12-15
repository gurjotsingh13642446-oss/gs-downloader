//! Download history.
//!
//! Every finished, failed or cancelled download is recorded in SQLite. Clearing the
//! history only removes records: files on disk are never touched unless the user
//! explicitly asks to delete them.

use crate::error::{AppError, AppResult, ErrorCode};
use crate::events::{emit, names, EventSink};
use crate::logging_service::LoggingService;
use crate::storage::Database;
use chrono::{Duration, Utc};
use rusqlite::types::Type;
use rusqlite::{params, Row};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: String,
    pub title: String,
    pub filename: String,
    pub url: String,
    pub platform: String,
    /// `media` or `direct`.
    pub kind: String,
    pub resolution: Option<String>,
    pub format: Option<String>,
    pub file_size: Option<u64>,
    pub dest_path: String,
    /// `completed`, `failed` or `cancelled`.
    pub status: String,
    pub error_message: Option<String>,
    pub duration_seconds: Option<f64>,
    pub thumbnail: Option<String>,
    pub side_files: Vec<String>,
    /// Serialised download specification, used by “Download again”.
    pub spec: Option<String>,
    pub downloaded_at: String,
    /// Whether the file still exists on disk (checked when the entry is read).
    #[serde(default)]
    pub file_exists: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewHistoryEntry {
    pub title: String,
    pub filename: String,
    pub url: String,
    pub platform: String,
    pub kind: String,
    pub resolution: Option<String>,
    pub format: Option<String>,
    pub file_size: Option<u64>,
    pub dest_path: String,
    pub status: String,
    pub error_message: Option<String>,
    pub duration_seconds: Option<f64>,
    pub thumbnail: Option<String>,
    pub side_files: Vec<String>,
    pub spec: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct HistoryQuery {
    pub search: Option<String>,
    /// `date_desc` | `date_asc` | `name_asc` | `name_desc` | `size_desc` | `size_asc`
    pub sort: String,
    pub format: Option<String>,
    pub status: Option<String>,
    pub limit: u32,
    pub offset: u32,
}

impl Default for HistoryQuery {
    fn default() -> Self {
        Self {
            search: None,
            sort: "date_desc".into(),
            format: None,
            status: None,
            limit: 100,
            offset: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct HistoryPage {
    pub items: Vec<HistoryEntry>,
    pub total: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct DayStat {
    pub date: String,
    pub bytes: u64,
    pub count: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct HistoryStats {
    pub total_bytes: u64,
    pub completed: u64,
    pub failed: u64,
    pub total: u64,
    pub last_7_days: Vec<DayStat>,
}

pub struct HistoryService {
    db: Arc<Database>,
    events: Arc<dyn EventSink>,
    logs: Arc<LoggingService>,
}

fn row_to_entry(row: &Row<'_>) -> rusqlite::Result<HistoryEntry> {
    let side_files: String = row.get("side_files")?;
    let file_size: Option<i64> = row.get("file_size")?;
    Ok(HistoryEntry {
        id: row.get("id")?,
        title: row.get("title")?,
        filename: row.get("filename")?,
        url: row.get("url")?,
        platform: row.get("platform")?,
        kind: row.get("kind")?,
        resolution: row.get("resolution")?,
        format: row.get("format")?,
        file_size: file_size.map(|s| s.max(0) as u64),
        dest_path: row.get("dest_path")?,
        status: row.get("status")?,
        error_message: row.get("error_message")?,
        duration_seconds: row.get("duration_seconds")?,
        thumbnail: row.get("thumbnail")?,
        side_files: serde_json::from_str(&side_files).unwrap_or_default(),
        spec: row.get("spec")?,
        downloaded_at: row.get("downloaded_at")?,
        file_exists: false,
    })
}

const COLUMNS: &str = "id, title, filename, url, platform, kind, resolution, format, file_size, dest_path, status, error_message, duration_seconds, thumbnail, side_files, spec, downloaded_at";

impl HistoryService {
    pub fn new(db: Arc<Database>, events: Arc<dyn EventSink>, logs: Arc<LoggingService>) -> Arc<Self> {
        Arc::new(Self { db, events, logs })
    }

    fn with_existence(mut entry: HistoryEntry) -> HistoryEntry {
        entry.file_exists = entry.status == "completed" && Path::new(&entry.dest_path).is_file();
        entry
    }

    pub fn add(&self, entry: NewHistoryEntry) -> AppResult<HistoryEntry> {
        let id = uuid::Uuid::new_v4().to_string();
        let downloaded_at = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let side_files = serde_json::to_string(&entry.side_files)?;
        self.db.with(|conn| {
            conn.execute(
                "INSERT INTO history (id, title, filename, url, platform, kind, resolution, format, file_size, dest_path, status, error_message, duration_seconds, thumbnail, side_files, spec, downloaded_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
                params![
                    id,
                    entry.title,
                    entry.filename,
                    entry.url,
                    entry.platform,
                    entry.kind,
                    entry.resolution,
                    entry.format,
                    entry.file_size.map(|s| s as i64),
                    entry.dest_path,
                    entry.status,
                    entry.error_message,
                    entry.duration_seconds,
                    entry.thumbnail,
                    side_files,
                    entry.spec,
                    downloaded_at,
                ],
            )?;
            Ok(())
        })?;
        let stored = self.get(&id)?;
        emit(self.events.as_ref(), names::HISTORY_CHANGED, &serde_json::json!({ "action": "added", "id": id }));
        Ok(stored)
    }

    pub fn get(&self, id: &str) -> AppResult<HistoryEntry> {
        let entry = self.db.with(|conn| {
            let sql = format!("SELECT {COLUMNS} FROM history WHERE id = ?1");
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query([id])?;
            match rows.next()? {
                Some(row) => row_to_entry(row).map_err(AppError::from),
                None => Err(AppError::new(ErrorCode::FileNotFound, "This history entry no longer exists.")),
            }
        })?;
        Ok(Self::with_existence(entry))
    }

    pub fn list(&self, query: &HistoryQuery) -> AppResult<HistoryPage> {
        let search = query.search.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(|s| format!("%{}%", s.to_lowercase()));
        let format = query.format.as_deref().map(str::trim).filter(|s| !s.is_empty() && *s != "all").map(str::to_lowercase);
        let status = query.status.as_deref().map(str::trim).filter(|s| !s.is_empty() && *s != "all").map(str::to_string);
        // `rowid` breaks ties between entries recorded in the same millisecond.
        let order = match query.sort.as_str() {
            "date_asc" => "downloaded_at ASC, rowid ASC",
            "name_asc" => "LOWER(filename) ASC, downloaded_at DESC, rowid DESC",
            "name_desc" => "LOWER(filename) DESC, downloaded_at DESC, rowid DESC",
            "size_desc" => "COALESCE(file_size, 0) DESC, downloaded_at DESC, rowid DESC",
            "size_asc" => "COALESCE(file_size, 0) ASC, downloaded_at DESC, rowid DESC",
            _ => "downloaded_at DESC, rowid DESC",
        };
        let limit = query.limit.clamp(1, 500);
        let offset = query.offset;
        self.db.with(|conn| {
            let where_clause = "WHERE (?1 IS NULL OR LOWER(title) LIKE ?1 OR LOWER(filename) LIKE ?1 OR LOWER(url) LIKE ?1)
                                AND (?2 IS NULL OR LOWER(format) = ?2)
                                AND (?3 IS NULL OR status = ?3)";
            let total: i64 = conn.query_row(
                &format!("SELECT COUNT(*) FROM history {where_clause}"),
                params![search, format, status],
                |row| row.get(0),
            )?;
            let sql = format!("SELECT {COLUMNS} FROM history {where_clause} ORDER BY {order} LIMIT ?4 OFFSET ?5");
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params![search, format, status, limit, offset], row_to_entry)?;
            let mut items = Vec::new();
            for row in rows {
                items.push(Self::with_existence(row?));
            }
            Ok(HistoryPage {
                items,
                total: total.max(0) as u64,
            })
        })
    }

    pub fn recent(&self, limit: u32) -> AppResult<Vec<HistoryEntry>> {
        Ok(self
            .list(&HistoryQuery {
                limit,
                ..Default::default()
            })?
            .items)
    }

    pub fn remove(&self, id: &str) -> AppResult<()> {
        let removed = self.db.with(|conn| Ok(conn.execute("DELETE FROM history WHERE id = ?1", [id])?))?;
        if removed == 0 {
            return Err(AppError::new(ErrorCode::FileNotFound, "This history entry no longer exists."));
        }
        emit(self.events.as_ref(), names::HISTORY_CHANGED, &serde_json::json!({ "action": "removed", "id": id }));
        Ok(())
    }

    /// Removes every record. Files on disk are left untouched.
    pub fn clear(&self) -> AppResult<u64> {
        let removed = self.db.with(|conn| Ok(conn.execute("DELETE FROM history", [])?))?;
        self.logs.info("history", format!("cleared {removed} history entries"));
        emit(self.events.as_ref(), names::HISTORY_CHANGED, &serde_json::json!({ "action": "cleared" }));
        Ok(removed as u64)
    }

    /// Deletes the downloaded file (and side files) of one entry. Only ever called on
    /// an explicit request from the user.
    pub fn delete_file(&self, id: &str) -> AppResult<()> {
        let entry = self.get(id)?;
        for path in std::iter::once(&entry.dest_path).chain(entry.side_files.iter()) {
            let path = Path::new(path);
            if path.is_file() {
                std::fs::remove_file(path).map_err(|err| AppError::from_io(&err, "The file could not be deleted"))?;
            }
        }
        self.logs.info("history", format!("deleted file for history entry {id}"));
        Ok(())
    }

    pub fn has_path(&self, path: &str) -> AppResult<bool> {
        self.db.with(|conn| {
            let count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM history
                 WHERE dest_path = ?1
                    OR EXISTS (SELECT 1 FROM json_each(side_files) WHERE json_each.value = ?1)",
                [path],
                |row| row.get(0),
            )?;
            Ok(count > 0)
        })
    }

    pub fn stats(&self) -> AppResult<HistoryStats> {
        let today = Utc::now().date_naive();
        let cutoff = (today - Duration::days(6)).format("%Y-%m-%d").to_string();
        self.db.with(|conn| {
            let (total_bytes, completed, failed, total): (i64, i64, i64, i64) = conn.query_row(
                "SELECT COALESCE(SUM(CASE WHEN status = 'completed' THEN file_size ELSE 0 END), 0),
                        COALESCE(SUM(status = 'completed'), 0),
                        COALESCE(SUM(status = 'failed'), 0),
                        COUNT(*)
                 FROM history",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )?;
            let mut stmt = conn.prepare(
                "SELECT substr(downloaded_at, 1, 10) AS day,
                        COALESCE(SUM(CASE WHEN status = 'completed' THEN file_size ELSE 0 END), 0),
                        COUNT(*)
                 FROM history WHERE substr(downloaded_at, 1, 10) >= ?1
                 GROUP BY day",
            )?;
            let rows = stmt.query_map([&cutoff], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?.max(0) as u64,
                    row.get::<_, i64>(2)?.max(0) as u64,
                ))
            })?;
            let mut by_day = std::collections::HashMap::new();
            for row in rows {
                let (day, bytes, count) = row?;
                by_day.insert(day, (bytes, count));
            }
            let last_7_days = (0..7)
                .rev()
                .map(|offset| {
                    let date = (today - Duration::days(offset)).format("%Y-%m-%d").to_string();
                    let (bytes, count) = by_day.get(&date).copied().unwrap_or((0, 0));
                    DayStat { date, bytes, count }
                })
                .collect();
            Ok(HistoryStats {
                total_bytes: total_bytes.max(0) as u64,
                completed: completed.max(0) as u64,
                failed: failed.max(0) as u64,
                total: total.max(0) as u64,
                last_7_days,
            })
        })
    }

    /// Deletes entries older than `retention_days` (records only).
    pub fn prune(&self, retention_days: u32) -> AppResult<u64> {
        if retention_days == 0 {
            return Ok(0);
        }
        let cutoff = (Utc::now() - Duration::days(retention_days as i64)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let removed = self.db.with(|conn| Ok(conn.execute("DELETE FROM history WHERE downloaded_at < ?1", [&cutoff])?))?;
        if removed > 0 {
            self.logs.info("history", format!("pruned {removed} entries older than {retention_days} days"));
        }
        Ok(removed as u64)
    }

    /// Distinct formats present in the history, for the filter control.
    pub fn formats(&self) -> AppResult<Vec<String>> {
        self.db.with(|conn| {
            let mut stmt = conn.prepare("SELECT DISTINCT format FROM history WHERE format IS NOT NULL AND format <> '' ORDER BY format")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(|err| AppError::from(rusqlite::Error::FromSqlConversionFailure(0, Type::Text, Box::new(err))))?);
            }
            Ok(out)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::NoopSink;

    fn service() -> (tempfile::TempDir, Arc<HistoryService>) {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Database::open(&dir.path().join("data.db")).unwrap());
        let logs = Arc::new(LoggingService::new(dir.path().join("logs")));
        (dir, HistoryService::new(db, Arc::new(NoopSink), logs))
    }

    fn entry(title: &str, status: &str, size: Option<u64>, format: &str) -> NewHistoryEntry {
        NewHistoryEntry {
            title: title.into(),
            filename: format!("{title}.{format}"),
            url: format!("https://example.com/{title}"),
            platform: "Example".into(),
            kind: "media".into(),
            resolution: Some("1080p".into()),
            format: Some(format.into()),
            file_size: size,
            dest_path: format!("/downloads/{title}.{format}"),
            status: status.into(),
            error_message: None,
            duration_seconds: None,
            thumbnail: None,
            side_files: vec![],
            spec: None,
        }
    }

    #[test]
    fn records_are_searchable_sortable_and_filterable() {
        let (_dir, history) = service();
        history.add(entry("Alpha", "completed", Some(300), "mp4")).unwrap();
        history.add(entry("Beta", "failed", None, "mkv")).unwrap();
        history.add(entry("Gamma", "completed", Some(100), "mp4")).unwrap();

        let all = history.list(&HistoryQuery::default()).unwrap();
        assert_eq!(all.total, 3);
        assert_eq!(all.items[0].title, "Gamma", "newest first by default");

        let by_name = history
            .list(&HistoryQuery {
                sort: "name_asc".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(by_name.items[0].title, "Alpha");

        let by_size = history
            .list(&HistoryQuery {
                sort: "size_desc".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(by_size.items[0].title, "Alpha");

        let search = history
            .list(&HistoryQuery {
                search: Some("BET".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(search.total, 1);
        assert_eq!(search.items[0].title, "Beta");

        let mp4 = history
            .list(&HistoryQuery {
                format: Some("MP4".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(mp4.total, 2);

        let failed = history
            .list(&HistoryQuery {
                status: Some("failed".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(failed.total, 1);

        let page = history
            .list(&HistoryQuery {
                limit: 2,
                offset: 1,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(page.items.len(), 2);
        assert_eq!(page.total, 3);
        assert_eq!(history.formats().unwrap(), vec!["mkv", "mp4"]);
    }

    #[test]
    fn clearing_never_deletes_files() {
        let (dir, history) = service();
        let file = dir.path().join("clip.mp4");
        std::fs::write(&file, b"data").unwrap();
        let mut new = entry("Clip", "completed", Some(4), "mp4");
        new.dest_path = file.display().to_string();
        let stored = history.add(new).unwrap();
        assert!(stored.file_exists);

        assert_eq!(history.clear().unwrap(), 1);
        assert!(file.exists());
        assert_eq!(history.list(&HistoryQuery::default()).unwrap().total, 0);
    }

    #[test]
    fn explicit_file_deletion_removes_the_downloaded_file() {
        let (dir, history) = service();
        let file = dir.path().join("clip.mp4");
        let side = dir.path().join("clip.en.srt");
        std::fs::write(&file, b"data").unwrap();
        std::fs::write(&side, b"1").unwrap();
        let mut new = entry("Clip", "completed", Some(4), "mp4");
        new.dest_path = file.display().to_string();
        new.side_files = vec![side.display().to_string()];
        let stored = history.add(new).unwrap();

        history.delete_file(&stored.id).unwrap();
        assert!(!file.exists());
        assert!(!side.exists());
        assert!(history.get(&stored.id).is_ok(), "the record itself stays until removed");
        assert!(!history.get(&stored.id).unwrap().file_exists);
    }

    #[test]
    fn missing_files_are_reported() {
        let (_dir, history) = service();
        let stored = history.add(entry("Gone", "completed", Some(4), "mp4")).unwrap();
        assert!(!stored.file_exists);
        assert!(history.has_path("/downloads/Gone.mp4").unwrap());
        assert!(!history.has_path("/elsewhere.mp4").unwrap());
    }

    #[test]
    fn statistics_summarise_completed_downloads() {
        let (_dir, history) = service();
        history.add(entry("A", "completed", Some(1000), "mp4")).unwrap();
        history.add(entry("B", "completed", Some(2000), "mp4")).unwrap();
        history.add(entry("C", "failed", None, "mp4")).unwrap();
        let stats = history.stats().unwrap();
        assert_eq!(stats.total_bytes, 3000);
        assert_eq!(stats.completed, 2);
        assert_eq!(stats.failed, 1);
        assert_eq!(stats.total, 3);
        assert_eq!(stats.last_7_days.len(), 7);
        assert_eq!(stats.last_7_days.last().unwrap().bytes, 3000);
    }

    #[test]
    fn retention_prunes_old_records_only() {
        let (_dir, history) = service();
        history.add(entry("Recent", "completed", Some(1), "mp4")).unwrap();
        assert_eq!(history.prune(30).unwrap(), 0);
        assert_eq!(history.prune(0).unwrap(), 0);
        assert_eq!(history.list(&HistoryQuery::default()).unwrap().total, 1);
    }
}
