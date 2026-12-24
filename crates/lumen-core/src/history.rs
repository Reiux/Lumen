use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, types::Value, Connection};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const DEFAULT_RETENTION_MAX_AGE_DAYS: i64 = 90;
pub const DEFAULT_RETENTION_MAX_RUNS: usize = 500;

#[derive(Error, Debug)]
pub enum HistoryError {
    #[error("Database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("IO error: {0}")]
    Io(#[from] io::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NewBackupRun {
    pub id: String,
    pub account_email: String,
    pub album_name: String,
    pub source: String,
    pub status: String,
    pub total_count: usize,
    pub total_bytes: u64,
    pub started_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FinishBackupRun {
    pub id: String,
    pub status: String,
    pub uploaded_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
    pub total_bytes: u64,
    pub duration_ms: u64,
    pub finished_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NewBackupItem {
    pub run_id: String,
    pub account_email: String,
    pub file_path: String,
    pub file_name: String,
    pub status: String,
    pub media_key: String,
    pub error_message: String,
    pub skip_reason: String,
    pub album_name: String,
    pub size_bytes: u64,
    pub duration_ms: u64,
    pub timestamp_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackupRunRecord {
    pub id: String,
    pub account_email: String,
    pub album_name: String,
    pub source: String,
    pub status: String,
    pub total_count: usize,
    pub uploaded_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
    pub total_bytes: u64,
    pub duration_ms: u64,
    pub started_at: String,
    pub started_at_ms: i64,
    pub finished_at: String,
    pub finished_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackupItemRecord {
    pub id: i64,
    pub run_id: String,
    pub account_email: String,
    pub file_path: String,
    pub file_name: String,
    pub status: String,
    pub media_key: String,
    pub error_message: String,
    pub skip_reason: String,
    pub album_name: String,
    pub size_bytes: u64,
    pub duration_ms: u64,
    pub timestamp: String,
    pub timestamp_ms: i64,
}

#[derive(Debug, Clone, Default)]
pub struct HistoryQuery {
    pub account_email: Option<String>,
    pub search: Option<String>,
    pub status_filter: Option<String>,
    pub limit: usize,
    pub offset: usize,
}

#[derive(Debug, Clone, Default)]
pub struct BackupHistoryStats {
    pub total_runs: usize,
    pub total_uploaded: u64,
    pub total_skipped: u64,
    pub total_failed: u64,
}

#[derive(Debug, Clone, Default)]
pub struct BackupHistoryPage {
    pub runs: Vec<BackupRunRecord>,
    pub total_runs: usize,
    pub stats: BackupHistoryStats,
}

#[derive(Debug, Clone, Default)]
pub struct BackupRunItemsPage {
    pub items: Vec<BackupItemRecord>,
    pub total_items: usize,
}

pub fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

pub fn epoch_ms_to_iso(ms: i64) -> String {
    if ms <= 0 {
        return String::new();
    }
    match chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms) {
        Some(dt) => dt.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        None => String::new(),
    }
}

fn normalize_account_email(account_email: &str) -> String {
    account_email.trim().to_ascii_lowercase()
}

pub fn escape_like_pattern(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('%');
    for ch in raw.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out.push('%');
    out
}

#[derive(Clone)]
pub struct BackupHistory {
    conn: Arc<Mutex<Connection>>,
}

impl BackupHistory {
    pub fn open(db_path: &Path) -> Result<Self, HistoryError> {
        if let Some(parent) = db_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            crate::config::ensure_private_parent_dir(parent)?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            for suffix in ["", "-wal", "-shm"] {
                let mut p = db_path.as_os_str().to_os_string();
                p.push(suffix);
                let target = std::path::PathBuf::from(p);
                if let Ok(meta) = std::fs::symlink_metadata(&target) {
                    if meta.file_type().is_symlink() {
                        let _ = std::fs::remove_file(&target);
                    }
                }
            }
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create(true).truncate(false);
            opts.mode(0o600);
            opts.custom_flags(libc::O_NOFOLLOW);
            if let Ok(f) = opts.open(db_path) {
                let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600));
            }
        }

        let conn = Connection::open(db_path)?;
        let history = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        history.init_schema()?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for suffix in ["", "-wal", "-shm"] {
                let mut p = db_path.as_os_str().to_os_string();
                p.push(suffix);
                let target = std::path::PathBuf::from(p);
                if target.exists() {
                    let _ = std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600));
                }
            }
        }
        #[cfg(windows)]
        {
            for suffix in ["", "-wal", "-shm"] {
                let mut p = db_path.as_os_str().to_os_string();
                p.push(suffix);
                let target = std::path::PathBuf::from(p);
                if target.exists() {
                    crate::config::restrict_file_permissions_windows(&target)?;
                }
            }
        }

        Ok(history)
    }

    pub fn in_memory() -> Result<Self, HistoryError> {
        let conn = Connection::open_in_memory()?;
        let history = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        history.init_schema()?;
        Ok(history)
    }

    fn init_schema(&self) -> Result<(), HistoryError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(
            "PRAGMA busy_timeout=5000;
             PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA foreign_keys=ON;",
        )?;

        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS backup_runs (
                id TEXT PRIMARY KEY,
                account_email TEXT NOT NULL DEFAULT '',
                album_name TEXT NOT NULL DEFAULT '',
                source TEXT NOT NULL DEFAULT 'manual',
                status TEXT NOT NULL DEFAULT 'RUNNING',
                total_count INTEGER NOT NULL DEFAULT 0,
                uploaded_count INTEGER NOT NULL DEFAULT 0,
                skipped_count INTEGER NOT NULL DEFAULT 0,
                failed_count INTEGER NOT NULL DEFAULT 0,
                total_bytes INTEGER NOT NULL DEFAULT 0,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                started_at INTEGER NOT NULL,
                finished_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_backup_runs_started ON backup_runs(started_at DESC);
            CREATE INDEX IF NOT EXISTS idx_backup_runs_account ON backup_runs(account_email, started_at DESC);

            CREATE TABLE IF NOT EXISTS backup_items (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                run_id TEXT NOT NULL REFERENCES backup_runs(id) ON DELETE CASCADE,
                account_email TEXT NOT NULL DEFAULT '',
                file_path TEXT NOT NULL,
                file_name TEXT NOT NULL,
                status TEXT NOT NULL,
                media_key TEXT NOT NULL DEFAULT '',
                error_message TEXT NOT NULL DEFAULT '',
                skip_reason TEXT NOT NULL DEFAULT '',
                album_name TEXT NOT NULL DEFAULT '',
                size_bytes INTEGER NOT NULL DEFAULT 0,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                timestamp INTEGER NOT NULL,
                problem_dismissed INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_backup_items_run ON backup_items(run_id, id DESC);
            CREATE INDEX IF NOT EXISTS idx_backup_items_status ON backup_items(status, timestamp DESC);
            CREATE INDEX IF NOT EXISTS idx_backup_items_account ON backup_items(account_email, timestamp DESC);",
        )?;

        let has_dismissed_col: i64 = conn.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('backup_items') WHERE name = 'problem_dismissed'",
            [],
            |r| r.get(0),
        )?;
        if has_dismissed_col == 0 {
            conn.execute(
                "ALTER TABLE backup_items ADD COLUMN problem_dismissed INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }

        conn.execute_batch(
            "UPDATE backup_runs
             SET account_email = LOWER(account_email)
             WHERE account_email != LOWER(account_email);
             UPDATE backup_items
             SET account_email = LOWER(account_email)
             WHERE account_email != LOWER(account_email);",
        )?;

        Ok(())
    }

    pub fn start_run(&self, run: &NewBackupRun) -> Result<(), HistoryError> {
        let email = normalize_account_email(&run.account_email);
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO backup_runs (
                id, account_email, album_name, source, status,
                total_count, uploaded_count, skipped_count, failed_count,
                total_bytes, duration_ms, started_at, finished_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, 0, 0, ?7, 0, ?8, 0)",
            params![
                run.id,
                email,
                run.album_name,
                run.source,
                run.status,
                run.total_count as i64,
                run.total_bytes as i64,
                run.started_at_ms,
            ],
        )?;
        Ok(())
    }

    pub fn record_item(&self, item: &NewBackupItem) -> Result<i64, HistoryError> {
        let email = normalize_account_email(&item.account_email);
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO backup_items (
                run_id, account_email, file_path, file_name, status,
                media_key, error_message, skip_reason, album_name,
                size_bytes, duration_ms, timestamp, problem_dismissed
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 0)",
            params![
                item.run_id,
                email,
                item.file_path,
                item.file_name,
                item.status,
                item.media_key,
                item.error_message,
                item.skip_reason,
                item.album_name,
                item.size_bytes as i64,
                item.duration_ms as i64,
                item.timestamp_ms,
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn finish_run(&self, update: &FinishBackupRun) -> Result<(), HistoryError> {
        {
            let conn = self.conn.lock().unwrap();
            conn.execute(
                "UPDATE backup_runs SET
                    status = ?1,
                    uploaded_count = ?2,
                    skipped_count = ?3,
                    failed_count = ?4,
                    total_bytes = ?5,
                    duration_ms = ?6,
                    finished_at = ?7
                 WHERE id = ?8",
                params![
                    update.status,
                    update.uploaded_count as i64,
                    update.skipped_count as i64,
                    update.failed_count as i64,
                    update.total_bytes as i64,
                    update.duration_ms as i64,
                    update.finished_at_ms,
                    update.id,
                ],
            )?;
        }
        let _ = self.prune_retention(DEFAULT_RETENTION_MAX_AGE_DAYS, DEFAULT_RETENTION_MAX_RUNS);
        Ok(())
    }

    pub fn prune_retention(&self, max_age_days: i64, max_runs: usize) -> Result<usize, HistoryError> {
        let conn = self.conn.lock().unwrap();
        let mut deleted = 0usize;

        if max_age_days > 0 {
            let cutoff_ms = now_epoch_ms().saturating_sub(max_age_days.saturating_mul(86_400_000));
            deleted += conn.execute(
                "DELETE FROM backup_runs WHERE started_at < ?1 AND status != 'RUNNING'",
                params![cutoff_ms],
            )?;
        }

        if max_runs > 0 {
            deleted += conn.execute(
                "DELETE FROM backup_runs
                 WHERE status != 'RUNNING'
                   AND id NOT IN (
                       SELECT id FROM backup_runs
                       ORDER BY started_at DESC, rowid DESC
                       LIMIT ?1
                   )",
                params![max_runs as i64],
            )?;
        }

        Ok(deleted)
    }

    pub fn get_run(&self, run_id: &str) -> Result<Option<BackupRunRecord>, HistoryError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, account_email, album_name, source, status,
                    total_count, uploaded_count, skipped_count, failed_count,
                    total_bytes, duration_ms, started_at, finished_at
             FROM backup_runs
             WHERE id = ?1",
        )?;
        let mut rows = stmt.query(params![run_id])?;
        if let Some(row) = rows.next()? {
            Ok(Some(row_to_run(row)?))
        } else {
            Ok(None)
        }
    }

    pub fn query_runs(&self, query: &HistoryQuery) -> Result<BackupHistoryPage, HistoryError> {
        let conn = self.conn.lock().unwrap();

        let mut clauses: Vec<String> = Vec::new();
        let mut bind_values: Vec<Value> = Vec::new();

        if let Some(ref acct) = query.account_email {
            let norm = normalize_account_email(acct);
            if !norm.is_empty() {
                clauses.push(format!("r.account_email = ?{}", bind_values.len() + 1));
                bind_values.push(Value::Text(norm));
            }
        }

        if let Some(ref status) = query.status_filter {
            let norm = status.trim().to_ascii_uppercase();
            if !norm.is_empty() && norm != "ALL" {
                match norm.as_str() {
                    "UPLOADED" => {
                        clauses.push("(r.uploaded_count > 0 OR EXISTS (SELECT 1 FROM backup_items i WHERE i.run_id = r.id AND i.status = 'UPLOADED'))".to_string());
                    }
                    "SKIPPED" => {
                        clauses.push("(r.skipped_count > 0 OR EXISTS (SELECT 1 FROM backup_items i WHERE i.run_id = r.id AND i.status = 'SKIPPED'))".to_string());
                    }
                    "FAILED" => {
                        clauses.push("(r.failed_count > 0 OR r.status = 'FAILED' OR EXISTS (SELECT 1 FROM backup_items i WHERE i.run_id = r.id AND i.status = 'FAILED'))".to_string());
                    }
                    other => {
                        clauses.push(format!("UPPER(r.status) = ?{}", bind_values.len() + 1));
                        bind_values.push(Value::Text(other.to_string()));
                    }
                }
            }
        }

        if let Some(ref search) = query.search {
            let trimmed = search.trim();
            if !trimmed.is_empty() {
                let pat = escape_like_pattern(trimmed);
                let idx = bind_values.len() + 1;
                clauses.push(format!(
                    "(r.id LIKE ?{idx} ESCAPE '\\' \
                      OR r.album_name LIKE ?{idx} ESCAPE '\\' \
                      OR r.account_email LIKE ?{idx} ESCAPE '\\' \
                      OR EXISTS (SELECT 1 FROM backup_items i WHERE i.run_id = r.id AND (i.file_name LIKE ?{idx} ESCAPE '\\' OR i.file_path LIKE ?{idx} ESCAPE '\\' OR i.error_message LIKE ?{idx} ESCAPE '\\')))"
                ));
                bind_values.push(Value::Text(pat));
            }
        }

        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", clauses.join(" AND "))
        };

        let count_sql = format!("SELECT COUNT(*) FROM backup_runs r {}", where_sql);
        let total_runs: i64 = conn.query_row(
            &count_sql,
            rusqlite::params_from_iter(bind_values.iter()),
            |r| r.get(0),
        )?;

        let stats_sql = format!(
            "SELECT COUNT(*),
                    COALESCE(SUM(r.uploaded_count), 0),
                    COALESCE(SUM(r.skipped_count), 0),
                    COALESCE(SUM(r.failed_count), 0)
             FROM backup_runs r {}",
            where_sql
        );
        let stats: BackupHistoryStats = conn.query_row(
            &stats_sql,
            rusqlite::params_from_iter(bind_values.iter()),
            |r| {
                Ok(BackupHistoryStats {
                    total_runs: (r.get::<_, i64>(0)?).max(0) as usize,
                    total_uploaded: (r.get::<_, i64>(1)?).max(0) as u64,
                    total_skipped: (r.get::<_, i64>(2)?).max(0) as u64,
                    total_failed: (r.get::<_, i64>(3)?).max(0) as u64,
                })
            },
        )?;

        let limit = if query.limit == 0 {
            50
        } else {
            query.limit.min(500)
        };
        let mut page_binds = bind_values;
        let limit_idx = page_binds.len() + 1;
        page_binds.push(Value::Integer(limit as i64));
        let offset_idx = page_binds.len() + 1;
        page_binds.push(Value::Integer(i64::try_from(query.offset).unwrap_or(i64::MAX)));

        let select_sql = format!(
            "SELECT r.id, r.account_email, r.album_name, r.source, r.status,
                    r.total_count, r.uploaded_count, r.skipped_count, r.failed_count,
                    r.total_bytes, r.duration_ms, r.started_at, r.finished_at
             FROM backup_runs r
             {}
             ORDER BY r.started_at DESC, r.rowid DESC
             LIMIT ?{} OFFSET ?{}",
            where_sql, limit_idx, offset_idx
        );

        let mut stmt = conn.prepare(&select_sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(page_binds.iter()))?;
        let mut runs = Vec::new();
        while let Some(row) = rows.next()? {
            runs.push(row_to_run(row)?);
        }

        Ok(BackupHistoryPage {
            runs,
            total_runs: total_runs.max(0) as usize,
            stats,
        })
    }

    pub fn query_run_items(
        &self,
        run_id: &str,
        status_filter: Option<&str>,
        search: Option<&str>,
        limit: usize,
        offset: usize,
    ) -> Result<BackupRunItemsPage, HistoryError> {
        let conn = self.conn.lock().unwrap();
        let mut clauses = vec!["run_id = ?1".to_string()];
        let mut bind_values: Vec<Value> = vec![Value::Text(run_id.to_string())];

        if let Some(st) = status_filter {
            let norm = st.trim().to_ascii_uppercase();
            if !norm.is_empty() && norm != "ALL" {
                clauses.push(format!("UPPER(status) = ?{}", bind_values.len() + 1));
                bind_values.push(Value::Text(norm));
            }
        }

        if let Some(q) = search {
            let trimmed = q.trim();
            if !trimmed.is_empty() {
                let pat = escape_like_pattern(trimmed);
                let idx = bind_values.len() + 1;
                clauses.push(format!(
                    "(file_name LIKE ?{idx} ESCAPE '\\' OR file_path LIKE ?{idx} ESCAPE '\\' OR error_message LIKE ?{idx} ESCAPE '\\' OR skip_reason LIKE ?{idx} ESCAPE '\\')"
                ));
                bind_values.push(Value::Text(pat));
            }
        }

        let where_sql = format!("WHERE {}", clauses.join(" AND "));
        let count_sql = format!("SELECT COUNT(*) FROM backup_items {}", where_sql);
        let total_items: i64 = conn.query_row(
            &count_sql,
            rusqlite::params_from_iter(bind_values.iter()),
            |r| r.get(0),
        )?;

        let effective_limit = if limit == 0 { 200 } else { limit.min(2000) };
        let mut page_binds = bind_values;
        let limit_idx = page_binds.len() + 1;
        page_binds.push(Value::Integer(effective_limit as i64));
        let offset_idx = page_binds.len() + 1;
        page_binds.push(Value::Integer(i64::try_from(offset).unwrap_or(i64::MAX)));

        let select_sql = format!(
            "SELECT id, run_id, account_email, file_path, file_name, status,
                    media_key, error_message, skip_reason, album_name,
                    size_bytes, duration_ms, timestamp
             FROM backup_items
             {}
             ORDER BY id ASC
             LIMIT ?{} OFFSET ?{}",
            where_sql, limit_idx, offset_idx
        );
        let mut stmt = conn.prepare(&select_sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(page_binds.iter()))?;
        let mut items = Vec::new();
        while let Some(row) = rows.next()? {
            items.push(row_to_item(row)?);
        }

        Ok(BackupRunItemsPage {
            items,
            total_items: total_items.max(0) as usize,
        })
    }

    pub fn get_failed_items_for_run(&self, run_id: &str) -> Result<Vec<BackupItemRecord>, HistoryError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, run_id, account_email, file_path, file_name, status,
                    media_key, error_message, skip_reason, album_name,
                    size_bytes, duration_ms, timestamp
             FROM backup_items
             WHERE run_id = ?1 AND status = 'FAILED'
             ORDER BY id ASC",
        )?;
        let mut rows = stmt.query(params![run_id])?;
        let mut items = Vec::new();
        while let Some(row) = rows.next()? {
            items.push(row_to_item(row)?);
        }
        Ok(items)
    }

    pub fn query_recent_problems(
        &self,
        account_email: Option<&str>,
        limit: usize,
    ) -> Result<Vec<BackupItemRecord>, HistoryError> {
        let conn = self.conn.lock().unwrap();
        let effective_limit = if limit == 0 { 200 } else { limit.min(2000) };
        let norm = account_email.map(normalize_account_email).unwrap_or_default();

        let (sql, binds): (&str, Vec<Value>) = if !norm.is_empty() {
            (
                "SELECT id, run_id, account_email, file_path, file_name, status,
                        media_key, error_message, skip_reason, album_name,
                        size_bytes, duration_ms, timestamp
                 FROM backup_items
                 WHERE status = 'FAILED' AND problem_dismissed = 0 AND account_email = ?1
                 ORDER BY timestamp DESC, id DESC
                 LIMIT ?2",
                vec![Value::Text(norm), Value::Integer(effective_limit as i64)],
            )
        } else {
            (
                "SELECT id, run_id, account_email, file_path, file_name, status,
                        media_key, error_message, skip_reason, album_name,
                        size_bytes, duration_ms, timestamp
                 FROM backup_items
                 WHERE status = 'FAILED' AND problem_dismissed = 0
                 ORDER BY timestamp DESC, id DESC
                 LIMIT ?1",
                vec![Value::Integer(effective_limit as i64)],
            )
        };

        let mut stmt = conn.prepare(sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(binds.iter()))?;
        let mut items = Vec::new();
        while let Some(row) = rows.next()? {
            items.push(row_to_item(row)?);
        }
        Ok(items)
    }

    pub fn delete_run(&self, run_id: &str) -> Result<bool, HistoryError> {
        let conn = self.conn.lock().unwrap();
        let deleted = conn.execute("DELETE FROM backup_runs WHERE id = ?1", params![run_id])?;
        Ok(deleted > 0)
    }

    pub fn clear_problems(&self, account_email: Option<&str>) -> Result<usize, HistoryError> {
        let conn = self.conn.lock().unwrap();
        let norm = account_email.map(normalize_account_email).unwrap_or_default();
        let updated = if !norm.is_empty() {
            conn.execute(
                "UPDATE backup_items SET problem_dismissed = 1 WHERE status = 'FAILED' AND problem_dismissed = 0 AND account_email = ?1",
                params![norm],
            )?
        } else {
            conn.execute(
                "UPDATE backup_items SET problem_dismissed = 1 WHERE status = 'FAILED' AND problem_dismissed = 0",
                [],
            )?
        };
        Ok(updated)
    }

    pub fn clear_history(&self, account_email: Option<&str>) -> Result<usize, HistoryError> {
        let conn = self.conn.lock().unwrap();
        let norm = account_email.map(normalize_account_email).unwrap_or_default();
        let deleted = if !norm.is_empty() {
            let _ = conn.execute(
                "DELETE FROM backup_items WHERE account_email = ?1",
                params![norm],
            )?;
            conn.execute(
                "DELETE FROM backup_runs WHERE account_email = ?1",
                params![norm],
            )?
        } else {
            let _ = conn.execute("DELETE FROM backup_items", [])?;
            conn.execute("DELETE FROM backup_runs", [])?
        };
        Ok(deleted)
    }

    pub fn cleanup_stale_running_runs(&self) -> Result<usize, HistoryError> {
        let conn = self.conn.lock().unwrap();
        let now = now_epoch_ms();
        let updated = conn.execute(
            "UPDATE backup_runs SET status = 'CANCELLED', finished_at = ?1 WHERE status = 'RUNNING'",
            params![now],
        )?;
        Ok(updated)
    }

    pub fn stats(&self, account_email: Option<&str>) -> Result<BackupHistoryStats, HistoryError> {
        let conn = self.conn.lock().unwrap();
        let norm = account_email.map(normalize_account_email).unwrap_or_default();
        let stats = if !norm.is_empty() {
            conn.query_row(
                "SELECT COUNT(*),
                        COALESCE(SUM(uploaded_count), 0),
                        COALESCE(SUM(skipped_count), 0),
                        COALESCE(SUM(failed_count), 0)
                 FROM backup_runs
                 WHERE account_email = ?1",
                params![norm],
                |r| {
                    Ok(BackupHistoryStats {
                        total_runs: (r.get::<_, i64>(0)?).max(0) as usize,
                        total_uploaded: (r.get::<_, i64>(1)?).max(0) as u64,
                        total_skipped: (r.get::<_, i64>(2)?).max(0) as u64,
                        total_failed: (r.get::<_, i64>(3)?).max(0) as u64,
                    })
                },
            )?
        } else {
            conn.query_row(
                "SELECT COUNT(*),
                        COALESCE(SUM(uploaded_count), 0),
                        COALESCE(SUM(skipped_count), 0),
                        COALESCE(SUM(failed_count), 0)
                 FROM backup_runs",
                [],
                |r| {
                    Ok(BackupHistoryStats {
                        total_runs: (r.get::<_, i64>(0)?).max(0) as usize,
                        total_uploaded: (r.get::<_, i64>(1)?).max(0) as u64,
                        total_skipped: (r.get::<_, i64>(2)?).max(0) as u64,
                        total_failed: (r.get::<_, i64>(3)?).max(0) as u64,
                    })
                },
            )?
        };
        Ok(stats)
    }
}

fn row_to_run(row: &rusqlite::Row<'_>) -> rusqlite::Result<BackupRunRecord> {
    let started_at_ms: i64 = row.get(11)?;
    let finished_at_ms: i64 = row.get(12)?;
    Ok(BackupRunRecord {
        id: row.get(0)?,
        account_email: row.get(1)?,
        album_name: row.get(2)?,
        source: row.get(3)?,
        status: row.get(4)?,
        total_count: (row.get::<_, i64>(5)?).max(0) as usize,
        uploaded_count: (row.get::<_, i64>(6)?).max(0) as usize,
        skipped_count: (row.get::<_, i64>(7)?).max(0) as usize,
        failed_count: (row.get::<_, i64>(8)?).max(0) as usize,
        total_bytes: (row.get::<_, i64>(9)?).max(0) as u64,
        duration_ms: (row.get::<_, i64>(10)?).max(0) as u64,
        started_at: epoch_ms_to_iso(started_at_ms),
        started_at_ms,
        finished_at: epoch_ms_to_iso(finished_at_ms),
        finished_at_ms,
    })
}

fn row_to_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<BackupItemRecord> {
    let timestamp_ms: i64 = row.get(12)?;
    Ok(BackupItemRecord {
        id: row.get(0)?,
        run_id: row.get(1)?,
        account_email: row.get(2)?,
        file_path: row.get(3)?,
        file_name: row.get(4)?,
        status: row.get(5)?,
        media_key: row.get(6)?,
        error_message: row.get(7)?,
        skip_reason: row.get(8)?,
        album_name: row.get(9)?,
        size_bytes: (row.get::<_, i64>(10)?).max(0) as u64,
        duration_ms: (row.get::<_, i64>(11)?).max(0) as u64,
        timestamp: epoch_ms_to_iso(timestamp_ms),
        timestamp_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn sample_run(id: &str, account: &str, album: &str, started_at_ms: i64) -> NewBackupRun {
        NewBackupRun {
            id: id.to_string(),
            account_email: account.to_string(),
            album_name: album.to_string(),
            source: "manual".to_string(),
            status: "RUNNING".to_string(),
            total_count: 2,
            total_bytes: 2048,
            started_at_ms,
        }
    }

    fn sample_item(
        run_id: &str,
        account: &str,
        name: &str,
        status: &str,
        err: &str,
        ts_ms: i64,
    ) -> NewBackupItem {
        NewBackupItem {
            run_id: run_id.to_string(),
            account_email: account.to_string(),
            file_path: format!("/photos/{}", name),
            file_name: name.to_string(),
            status: status.to_string(),
            media_key: if status == "UPLOADED" {
                format!("key_{}", name)
            } else {
                String::new()
            },
            error_message: err.to_string(),
            skip_reason: if status == "SKIPPED" {
                "Already in Google Photos".to_string()
            } else {
                String::new()
            },
            album_name: String::new(),
            size_bytes: 1024,
            duration_ms: 42,
            timestamp_ms: ts_ms,
        }
    }

    #[test]
    fn test_history_crud_and_restart_persistence() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("hash_cache.db");

        // Also open HashCache on the same DB file to verify peaceful coexistence
        let _hash_cache = crate::dedup::HashCache::open(&db_path).unwrap();

        let base_ts = now_epoch_ms();
        {
            let hist = BackupHistory::open(&db_path).unwrap();
            hist.start_run(&sample_run("run-1", "Alice@Example.com", "Summer Trip", base_ts))
                .unwrap();
            hist.record_item(&sample_item(
                "run-1",
                "Alice@Example.com",
                "beach.jpg",
                "UPLOADED",
                "",
                base_ts + 1000,
            ))
            .unwrap();
            hist.record_item(&sample_item(
                "run-1",
                "Alice@Example.com",
                "broken.mov",
                "FAILED",
                "HTTP 500 timeout",
                base_ts + 2000,
            ))
            .unwrap();
            hist.finish_run(&FinishBackupRun {
                id: "run-1".to_string(),
                status: "PARTIAL".to_string(),
                uploaded_count: 1,
                skipped_count: 0,
                failed_count: 1,
                total_bytes: 2048,
                duration_ms: 2000,
                finished_at_ms: base_ts + 2500,
            })
            .unwrap();
        }

        // Re-open on restart
        let hist2 = BackupHistory::open(&db_path).unwrap();
        let page = hist2.query_runs(&HistoryQuery::default()).unwrap();
        assert_eq!(page.total_runs, 1);
        assert_eq!(page.runs[0].id, "run-1");
        assert_eq!(page.runs[0].account_email, "alice@example.com");
        assert_eq!(page.runs[0].status, "PARTIAL");
        assert_eq!(page.runs[0].uploaded_count, 1);
        assert_eq!(page.runs[0].failed_count, 1);
        assert!(!page.runs[0].started_at.is_empty());

        let items = hist2.query_run_items("run-1", None, None, 50, 0).unwrap();
        assert_eq!(items.total_items, 2);

        let failed = hist2.get_failed_items_for_run("run-1").unwrap();
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].file_name, "broken.mov");
    }

    #[test]
    fn test_account_isolation_and_delete_cascade() {
        let hist = BackupHistory::in_memory().unwrap();
        let now = now_epoch_ms();
        hist.start_run(&sample_run("run-a", "alice@example.com", "A", now))
            .unwrap();
        hist.record_item(&sample_item("run-a", "alice@example.com", "a.jpg", "FAILED", "err a", now))
            .unwrap();
        hist.finish_run(&FinishBackupRun {
            id: "run-a".to_string(),
            status: "FAILED".to_string(),
            uploaded_count: 0,
            skipped_count: 0,
            failed_count: 1,
            total_bytes: 1024,
            duration_ms: 10,
            finished_at_ms: now + 10,
        })
        .unwrap();

        hist.start_run(&sample_run("run-b", "bob@example.com", "B", now + 100))
            .unwrap();
        hist.record_item(&sample_item("run-b", "bob@example.com", "b.jpg", "UPLOADED", "", now + 100))
            .unwrap();
        hist.finish_run(&FinishBackupRun {
            id: "run-b".to_string(),
            status: "COMPLETED".to_string(),
            uploaded_count: 1,
            skipped_count: 0,
            failed_count: 0,
            total_bytes: 1024,
            duration_ms: 10,
            finished_at_ms: now + 110,
        })
        .unwrap();

        let alice_page = hist
            .query_runs(&HistoryQuery {
                account_email: Some("ALICE@example.com".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(alice_page.total_runs, 1);
        assert_eq!(alice_page.runs[0].id, "run-a");

        // Deleting Alice's history cascades and leaves Bob intact
        hist.clear_history(Some("alice@example.com")).unwrap();
        assert_eq!(hist.query_runs(&HistoryQuery::default()).unwrap().total_runs, 1);
        assert!(hist.query_recent_problems(Some("alice@example.com"), 50).unwrap().is_empty());

        // Deleting run-b cascades to its items
        assert!(hist.delete_run("run-b").unwrap());
        assert_eq!(
            hist.query_run_items("run-b", None, None, 50, 0).unwrap().total_items,
            0
        );
    }

    #[test]
    fn test_search_like_wildcard_escaping_and_status_filtering() {
        let hist = BackupHistory::in_memory().unwrap();
        let now = now_epoch_ms();

        hist.start_run(&sample_run("run-1", "u@example.com", "100%_Real", now))
            .unwrap();
        hist.record_item(&sample_item("run-1", "u@example.com", "photo_1.jpg", "UPLOADED", "", now))
            .unwrap();
        hist.finish_run(&FinishBackupRun {
            id: "run-1".to_string(),
            status: "COMPLETED".to_string(),
            uploaded_count: 1,
            skipped_count: 0,
            failed_count: 0,
            total_bytes: 1024,
            duration_ms: 10,
            finished_at_ms: now + 1,
        })
        .unwrap();

        hist.start_run(&sample_run("run-2", "u@example.com", "NormalAlbum", now + 10))
            .unwrap();
        hist.record_item(&sample_item("run-2", "u@example.com", "fail.jpg", "FAILED", "bad_net", now + 10))
            .unwrap();
        hist.finish_run(&FinishBackupRun {
            id: "run-2".to_string(),
            status: "FAILED".to_string(),
            uploaded_count: 0,
            skipped_count: 0,
            failed_count: 1,
            total_bytes: 1024,
            duration_ms: 10,
            finished_at_ms: now + 11,
        })
        .unwrap();

        // Literal `%_` must NOT act as wildcard matching "NormalAlbum"
        let res = hist
            .query_runs(&HistoryQuery {
                search: Some("100%_".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(res.total_runs, 1);
        assert_eq!(res.runs[0].id, "run-1");

        // Status filter FAILED only returns run-2
        let failed_runs = hist
            .query_runs(&HistoryQuery {
                status_filter: Some("FAILED".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(failed_runs.total_runs, 1);
        assert_eq!(failed_runs.runs[0].id, "run-2");

        // Search inside items (file_name / error_message)
        let err_search = hist
            .query_runs(&HistoryQuery {
                search: Some("bad_net".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(err_search.total_runs, 1);
        assert_eq!(err_search.runs[0].id, "run-2");
    }

    #[test]
    fn test_retention_pruning_and_stale_running_recovery() {
        let hist = BackupHistory::in_memory().unwrap();
        let now = now_epoch_ms();
        let old_ts = now - (100 * 86_400_000);

        // Old run (> 90 days)
        hist.start_run(&sample_run("run-old", "u@example.com", "Old", old_ts))
            .unwrap();
        hist.record_item(&sample_item("run-old", "u@example.com", "old.jpg", "UPLOADED", "", old_ts))
            .unwrap();
        hist.finish_run(&FinishBackupRun {
            id: "run-old".to_string(),
            status: "COMPLETED".to_string(),
            uploaded_count: 1,
            skipped_count: 0,
            failed_count: 0,
            total_bytes: 1024,
            duration_ms: 5,
            finished_at_ms: old_ts + 5,
        })
        .unwrap();

        // finish_run triggers default pruning (90 days / 500 runs)
        assert!(hist.get_run("run-old").unwrap().is_none());

        // Add 5 runs and prune to max 3
        for i in 0..5 {
            let id = format!("run-{}", i);
            hist.start_run(&sample_run(&id, "u@example.com", "Batch", now + i))
                .unwrap();
            hist.finish_run(&FinishBackupRun {
                id,
                status: "COMPLETED".to_string(),
                uploaded_count: 1,
                skipped_count: 0,
                failed_count: 0,
                total_bytes: 1024,
                duration_ms: 1,
                finished_at_ms: now + i + 1,
            })
            .unwrap();
        }
        hist.prune_retention(90, 3).unwrap();
        let remaining = hist.query_runs(&HistoryQuery::default()).unwrap();
        assert_eq!(remaining.total_runs, 3);
        assert_eq!(remaining.runs[0].id, "run-4");

        // Stale RUNNING run recovery on startup
        hist.start_run(&sample_run("run-crash", "u@example.com", "Crash", now + 100))
            .unwrap();
        assert_eq!(hist.cleanup_stale_running_runs().unwrap(), 1);
        let recovered = hist.get_run("run-crash").unwrap().unwrap();
        assert_eq!(recovered.status, "CANCELLED");
    }

    #[test]
    fn test_clear_problems_hides_from_problems_without_breaking_run_items() {
        let hist = BackupHistory::in_memory().unwrap();
        let now = now_epoch_ms();
        hist.start_run(&sample_run("run-p", "u@example.com", "P", now))
            .unwrap();
        hist.record_item(&sample_item("run-p", "u@example.com", "bad.jpg", "FAILED", "502", now))
            .unwrap();
        hist.finish_run(&FinishBackupRun {
            id: "run-p".to_string(),
            status: "FAILED".to_string(),
            uploaded_count: 0,
            skipped_count: 0,
            failed_count: 1,
            total_bytes: 1024,
            duration_ms: 10,
            finished_at_ms: now + 10,
        })
        .unwrap();

        assert_eq!(hist.query_recent_problems(None, 50).unwrap().len(), 1);
        assert_eq!(hist.clear_problems(None).unwrap(), 1);
        assert!(hist.query_recent_problems(None, 50).unwrap().is_empty());
        // Failed item still accessible for run inspection & retry!
        assert_eq!(hist.get_failed_items_for_run("run-p").unwrap().len(), 1);
    }

    #[test]
    fn test_legacy_mixed_case_emails_normalized_and_offset_clamped() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("legacy_hist.db");
        let now = now_epoch_ms();

        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE backup_runs (
                    id TEXT PRIMARY KEY,
                    account_email TEXT NOT NULL DEFAULT '',
                    album_name TEXT NOT NULL DEFAULT '',
                    source TEXT NOT NULL DEFAULT 'manual',
                    status TEXT NOT NULL DEFAULT 'COMPLETED',
                    total_count INTEGER NOT NULL DEFAULT 1,
                    uploaded_count INTEGER NOT NULL DEFAULT 0,
                    skipped_count INTEGER NOT NULL DEFAULT 0,
                    failed_count INTEGER NOT NULL DEFAULT 1,
                    total_bytes INTEGER NOT NULL DEFAULT 100,
                    duration_ms INTEGER NOT NULL DEFAULT 10,
                    started_at INTEGER NOT NULL,
                    finished_at INTEGER NOT NULL DEFAULT 0
                );
                CREATE TABLE backup_items (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    run_id TEXT NOT NULL REFERENCES backup_runs(id) ON DELETE CASCADE,
                    account_email TEXT NOT NULL DEFAULT '',
                    file_path TEXT NOT NULL,
                    file_name TEXT NOT NULL,
                    status TEXT NOT NULL,
                    media_key TEXT NOT NULL DEFAULT '',
                    error_message TEXT NOT NULL DEFAULT '',
                    skip_reason TEXT NOT NULL DEFAULT '',
                    album_name TEXT NOT NULL DEFAULT '',
                    size_bytes INTEGER NOT NULL DEFAULT 0,
                    duration_ms INTEGER NOT NULL DEFAULT 0,
                    timestamp INTEGER NOT NULL,
                    problem_dismissed INTEGER NOT NULL DEFAULT 0
                );",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO backup_runs (id, account_email, started_at, finished_at) VALUES ('run-mixed', 'Alice@Example.COM', ?1, ?1)",
                params![now],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO backup_items (run_id, account_email, file_path, file_name, status, error_message, timestamp) VALUES ('run-mixed', 'Alice@Example.COM', '/a.jpg', 'a.jpg', 'FAILED', 'oops', ?1)",
                params![now],
            )
            .unwrap();
        }

        let hist = BackupHistory::open(&db_path).unwrap();
        let page = hist
            .query_runs(&HistoryQuery {
                account_email: Some("alice@example.com".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(page.total_runs, 1);
        assert_eq!(page.runs[0].account_email, "alice@example.com");
        assert_eq!(hist.query_recent_problems(Some("ALICE@example.com"), 10).unwrap().len(), 1);
        assert_eq!(hist.stats(Some("alice@example.com")).unwrap().total_runs, 1);

        // Extreme offset must clamp cleanly to i64::MAX without wrapping negative
        let empty_page = hist
            .query_runs(&HistoryQuery {
                offset: usize::MAX,
                ..Default::default()
            })
            .unwrap();
        assert!(empty_page.runs.is_empty());
        assert_eq!(empty_page.total_runs, 1);
    }
}
