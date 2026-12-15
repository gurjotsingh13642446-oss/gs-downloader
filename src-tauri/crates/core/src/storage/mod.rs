//! SQLite persistence: connection handling and schema migrations.
//!
//! One connection guarded by a mutex serves every repository. The engine's queries are
//! small and short-lived, so a single writer keeps ordering guarantees simple (queue
//! reordering, for example, is transactional) without any locking surprises.

use crate::error::AppResult;
use rusqlite::{Connection, Transaction};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Ordered schema versions. Each entry is applied once, inside a transaction.
const MIGRATIONS: &[&str] = &[V1, V2, V3];

const V1: &str = r#"
CREATE TABLE settings (
    key        TEXT PRIMARY KEY,
    value      TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE queue_items (
    id            TEXT PRIMARY KEY,
    kind          TEXT NOT NULL,
    url           TEXT NOT NULL,
    title         TEXT NOT NULL,
    thumbnail     TEXT,
    platform      TEXT NOT NULL DEFAULT '',
    label         TEXT NOT NULL DEFAULT '',
    dest_dir      TEXT NOT NULL,
    filename      TEXT,
    spec          TEXT NOT NULL,
    status        TEXT NOT NULL,
    error_code    TEXT,
    error_message TEXT,
    position      INTEGER NOT NULL,
    file_path     TEXT,
    file_size     INTEGER,
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL
);
CREATE INDEX idx_queue_position ON queue_items(position);
CREATE INDEX idx_queue_status ON queue_items(status);

CREATE TABLE history (
    id               TEXT PRIMARY KEY,
    title            TEXT NOT NULL,
    filename         TEXT NOT NULL,
    url              TEXT NOT NULL,
    platform         TEXT NOT NULL DEFAULT '',
    kind             TEXT NOT NULL,
    resolution       TEXT,
    format           TEXT,
    file_size        INTEGER,
    dest_path        TEXT NOT NULL,
    status           TEXT NOT NULL,
    error_message    TEXT,
    duration_seconds REAL,
    thumbnail        TEXT,
    side_files       TEXT NOT NULL DEFAULT '[]',
    spec             TEXT,
    downloaded_at    TEXT NOT NULL
);
CREATE INDEX idx_history_date ON history(downloaded_at DESC);
CREATE INDEX idx_history_status ON history(status);
CREATE INDEX idx_history_format ON history(format);

CREATE TABLE meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
"#;

const V2: &str = r#"
ALTER TABLE queue_items ADD COLUMN manual_filename TEXT;
"#;

const V3: &str = r#"
ALTER TABLE queue_items ADD COLUMN warning TEXT;
"#;

pub struct Database {
    conn: Mutex<Connection>,
    path: Option<PathBuf>,
}

impl Database {
    /// Opens (creating if needed) the database file at `path` and applies migrations.
    pub fn open(path: &Path) -> AppResult<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        Self::init(conn, Some(path.to_path_buf()))
    }

    /// In-memory database for tests and dry runs.
    pub fn open_in_memory() -> AppResult<Self> {
        Self::init(Connection::open_in_memory()?, None)
    }

    fn init(conn: Connection, path: Option<PathBuf>) -> AppResult<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        let db = Self {
            conn: Mutex::new(conn),
            path,
        };
        db.migrate()?;
        Ok(db)
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Runs `f` with the shared connection. The lock is never held across an `.await`.
    pub fn with<T>(&self, f: impl FnOnce(&Connection) -> AppResult<T>) -> AppResult<T> {
        let guard = self.conn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&guard)
    }

    /// Runs `f` inside a transaction, committing on success and rolling back on error.
    pub fn with_tx<T>(&self, f: impl FnOnce(&Transaction<'_>) -> AppResult<T>) -> AppResult<T> {
        let mut guard = self.conn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let tx = guard.transaction()?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    fn migrate(&self) -> AppResult<()> {
        self.with(|conn| {
            let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
            for (index, sql) in MIGRATIONS.iter().enumerate() {
                let target = index as i64 + 1;
                if version < target {
                    conn.execute_batch(&format!("BEGIN; {sql} PRAGMA user_version = {target}; COMMIT;"))?;
                }
            }
            Ok(())
        })
    }

    pub fn schema_version(&self) -> AppResult<i64> {
        self.with(|conn| Ok(conn.query_row("PRAGMA user_version", [], |row| row.get(0))?))
    }

    pub fn get_meta(&self, key: &str) -> AppResult<Option<String>> {
        self.with(|conn| {
            let mut stmt = conn.prepare("SELECT value FROM meta WHERE key = ?1")?;
            let mut rows = stmt.query([key])?;
            Ok(match rows.next()? {
                Some(row) => Some(row.get(0)?),
                None => None,
            })
        })
    }

    pub fn set_meta(&self, key: &str, value: &str) -> AppResult<()> {
        self.with(|conn| {
            conn.execute(
                "INSERT INTO meta (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [key, value],
            )?;
            Ok(())
        })
    }

    /// Runs `PRAGMA integrity_check`; used by the diagnostics export.
    pub fn integrity_ok(&self) -> AppResult<bool> {
        self.with(|conn| {
            let result: String = conn.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
            Ok(result == "ok")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_apply_once_and_are_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/data.db");
        {
            let db = Database::open(&path).unwrap();
            assert_eq!(db.schema_version().unwrap(), MIGRATIONS.len() as i64);
            db.with(|conn| {
                conn.execute("INSERT INTO meta (key, value) VALUES ('k', 'v')", [])?;
                Ok(())
            })
            .unwrap();
        }
        let db = Database::open(&path).unwrap();
        assert_eq!(db.schema_version().unwrap(), MIGRATIONS.len() as i64);
        assert_eq!(db.get_meta("k").unwrap().as_deref(), Some("v"));
        assert!(db.integrity_ok().unwrap());
    }

    #[test]
    fn transactions_roll_back_on_error() {
        let db = Database::open_in_memory().unwrap();
        let outcome: AppResult<()> = db.with_tx(|tx| {
            tx.execute("INSERT INTO meta (key, value) VALUES ('a', '1')", [])?;
            Err(crate::error::AppError::internal("boom"))
        });
        assert!(outcome.is_err());
        assert_eq!(db.get_meta("a").unwrap(), None);
    }
}
