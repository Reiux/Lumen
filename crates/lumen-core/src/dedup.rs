use std::io::{self, Read};
use std::path::Path;
use std::sync::{Arc, Mutex};
use rusqlite::{params, params_from_iter, Connection};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use thiserror::Error;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HashCacheEntry {
    pub account_email: String,
    pub sha1_b64: String,
    pub media_key: String,
    pub file_size: i64,
    pub mtime: i64,
    pub created_at: i64,
    pub file_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HashCacheSearchResult {
    pub entries: Vec<HashCacheEntry>,
    pub total_count: i64,
}

#[derive(Error, Debug)]
pub enum DedupError {
    #[error("Database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("IO error: {0}")]
    Io(#[from] io::Error),
}

pub fn calculate_file_sha1(path: &Path) -> io::Result<(Vec<u8>, String)> {
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Path is not a regular file"));
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = opts.open(path)?;
    let fd_meta = file.metadata()?;
    if !fd_meta.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Path is not a regular file"));
    }
    let mut hasher = Sha1::new();
    let mut buffer = [0u8; 64 * 1024];

    loop {
        let bytes_read = file.read(&mut buffer)?;
        if bytes_read == 0 {
            break;
        }
        hasher.update(&buffer[..bytes_read]);
    }

    let hash_bytes = hasher.finalize().to_vec();
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&hash_bytes);
    Ok((hash_bytes, b64))
}

fn normalize_account_email(account_email: &str) -> String {
    account_email.trim().to_ascii_lowercase()
}

fn escape_like_pattern(q: &str) -> String {
    let mut out = String::with_capacity(q.len());
    for ch in q.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

#[derive(Clone)]
pub struct HashCache {
    conn: Arc<Mutex<Connection>>,
}

impl HashCache {
    pub fn open(db_path: &Path) -> Result<Self, DedupError> {
        if let Some(parent) = db_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            crate::config::ensure_private_parent_dir(parent)?;
        }
        for suffix in ["", "-wal", "-shm"] {
            let mut p = db_path.as_os_str().to_os_string();
            p.push(suffix);
            let target = std::path::PathBuf::from(p);
            match std::fs::symlink_metadata(&target) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(DedupError::Io(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            format!("Refusing to open symlinked database path: {}", target.display()),
                        )));
                    }
                    if !meta.is_file() {
                        return Err(DedupError::Io(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            format!("Database path is not a regular file: {}", target.display()),
                        )));
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(DedupError::Io(e)),
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create(true).truncate(false);
            opts.mode(0o600);
            opts.custom_flags(libc::O_NOFOLLOW);
            let f = opts.open(db_path)?;
            if !f.metadata()?.is_file() {
                return Err(DedupError::Io(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("Database path is not a regular file: {}", db_path.display()),
                )));
            }
            f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        let conn = Connection::open(db_path)?;
        let cache = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        cache.init_schema()?;
        for suffix in ["", "-wal", "-shm"] {
            let mut p = db_path.as_os_str().to_os_string();
            p.push(suffix);
            let target = std::path::PathBuf::from(p);
            match std::fs::symlink_metadata(&target) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() || !meta.is_file() {
                        return Err(DedupError::Io(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            format!("Database path is a symlink or not a regular file: {}", target.display()),
                        )));
                    }
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600))?;
                    }
                    #[cfg(windows)]
                    {
                        crate::config::restrict_file_permissions_windows(&target)?;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(DedupError::Io(e)),
            }
        }
        Ok(cache)
    }

    pub fn in_memory() -> Result<Self, DedupError> {
        let conn = Connection::open_in_memory()?;
        let cache = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        cache.init_schema()?;
        Ok(cache)
    }

    fn init_schema(&self) -> Result<(), DedupError> {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute_batch("PRAGMA busy_timeout=5000; PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;");

        // Check for table migration
        let has_acc_col: i64 = conn.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('file_hashes') WHERE name = 'account_email'",
            [],
            |r| r.get(0),
        )?;

        if has_acc_col == 0 {
            let table_exists: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='file_hashes'",
                [],
                |r| r.get(0),
            )?;
            if table_exists > 0 {
                conn.execute("DROP TABLE IF EXISTS file_hashes", [])?;
            }
        }

        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS file_hashes (
                account_email TEXT NOT NULL DEFAULT '',
                sha1_b64 TEXT NOT NULL,
                media_key TEXT NOT NULL,
                file_size INTEGER NOT NULL,
                mtime INTEGER NOT NULL,
                created_at INTEGER NOT NULL,
                file_path TEXT NOT NULL DEFAULT '',
                PRIMARY KEY (account_email, sha1_b64, file_size)
            );
            CREATE INDEX IF NOT EXISTS idx_file_hashes_acc ON file_hashes(account_email);
            CREATE TABLE IF NOT EXISTS upload_sessions (
                account_email TEXT NOT NULL,
                sha1_b64 TEXT NOT NULL,
                file_size INTEGER NOT NULL,
                upload_token TEXT NOT NULL,
                updated_at INTEGER NOT NULL,
                PRIMARY KEY (account_email, sha1_b64, file_size)
            );",
        )?;

        let has_file_path_col: i64 = conn.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('file_hashes') WHERE name = 'file_path'",
            [],
            |r| r.get(0),
        )?;
        if has_file_path_col == 0 {
            conn.execute(
                "ALTER TABLE file_hashes ADD COLUMN file_path TEXT NOT NULL DEFAULT ''",
                [],
            )?;
        }

        // Normalize any legacy mixed-case account_email rows to lowercase so indexed
        // equality queries (`account_email = ?`) find them without `LOWER(account_email)`.
        conn.execute_batch(
            "UPDATE OR IGNORE file_hashes
             SET account_email = LOWER(account_email)
             WHERE account_email != LOWER(account_email);
             DELETE FROM file_hashes
             WHERE account_email != LOWER(account_email);
             UPDATE OR IGNORE upload_sessions
             SET account_email = LOWER(account_email)
             WHERE account_email != LOWER(account_email);
             DELETE FROM upload_sessions
             WHERE account_email != LOWER(account_email);",
        )?;

        Ok(())
    }

    pub fn get(&self, account_email: &str, sha1_b64: &str, file_size: i64) -> Result<Option<String>, DedupError> {
        let email = normalize_account_email(account_email);
        if email.is_empty() || sha1_b64.is_empty() {
            return Ok(None);
        }
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT media_key FROM file_hashes WHERE account_email = ?1 AND sha1_b64 = ?2 AND file_size = ?3"
        )?;
        let mut rows = stmt.query(params![email, sha1_b64, file_size])?;
        if let Some(row) = rows.next()? {
            let key: String = row.get(0)?;
            Ok(Some(key))
        } else {
            Ok(None)
        }
    }

    pub fn put(&self, account_email: &str, sha1_b64: &str, media_key: &str, file_size: i64, mtime: i64) -> Result<(), DedupError> {
        self.put_with_path(account_email, sha1_b64, media_key, file_size, mtime, "")
    }

    pub fn put_with_path(
        &self,
        account_email: &str,
        sha1_b64: &str,
        media_key: &str,
        file_size: i64,
        mtime: i64,
        file_path: &str,
    ) -> Result<(), DedupError> {
        let email = normalize_account_email(account_email);
        if email.is_empty() || sha1_b64.is_empty() || media_key.is_empty() {
            return Ok(());
        }
        let conn = self.conn.lock().unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;

        conn.execute(
            "INSERT INTO file_hashes (account_email, sha1_b64, media_key, file_size, mtime, created_at, file_path)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(account_email, sha1_b64, file_size) DO UPDATE SET
                media_key = excluded.media_key,
                mtime = excluded.mtime,
                created_at = excluded.created_at,
                file_path = CASE WHEN excluded.file_path != '' THEN excluded.file_path ELSE file_hashes.file_path END;",
            params![email, sha1_b64, media_key, file_size, mtime, now, file_path],
        )?;
        Ok(())
    }

    pub fn search_hash_entries(
        &self,
        account: Option<&str>,
        query: &str,
        limit: usize,
        offset: usize,
    ) -> Result<HashCacheSearchResult, DedupError> {
        let account_filter = match account {
            Some(raw) => {
                let norm = normalize_account_email(raw);
                if norm.is_empty() {
                    return Ok(HashCacheSearchResult {
                        entries: Vec::new(),
                        total_count: 0,
                    });
                }
                Some(norm)
            }
            None => None,
        };

        let clamped_limit = limit.clamp(1, 500) as i64;
        let offset_i64 = i64::try_from(offset).unwrap_or(i64::MAX);
        let trimmed_q = query.trim();

        // SQLite LOWER() / LIKE only fold ASCII A-Z; stream and fold in Rust for non-ASCII queries.
        if !trimmed_q.is_empty() && !trimmed_q.is_ascii() {
            let needle = trimmed_q.to_lowercase();
            let (where_clause, bind_values): (&str, Vec<rusqlite::types::Value>) = match account_filter {
                Some(ref acc) => (
                    "WHERE account_email = ?",
                    vec![rusqlite::types::Value::Text(acc.clone())],
                ),
                None => ("", Vec::new()),
            };
            let select_sql = format!(
                "SELECT account_email, sha1_b64, media_key, file_size, mtime, created_at, file_path
                 FROM file_hashes {}
                 ORDER BY created_at DESC, rowid DESC",
                where_clause
            );
            let conn = self.conn.lock().unwrap();
            let mut stmt = conn.prepare(&select_sql)?;
            let mut rows = stmt.query(params_from_iter(bind_values))?;
            let max_entries = clamped_limit as usize;
            let mut total_count = 0i64;
            let mut entries = Vec::new();
            while let Some(row) = rows.next()? {
                let sha1_b64: String = row.get(1)?;
                let media_key: String = row.get(2)?;
                let file_path: String = row.get(6)?;
                if file_path.to_lowercase().contains(&needle)
                    || sha1_b64.to_lowercase().contains(&needle)
                    || media_key.to_lowercase().contains(&needle)
                {
                    let match_idx = total_count;
                    total_count += 1;
                    if match_idx >= offset_i64 && entries.len() < max_entries {
                        entries.push(HashCacheEntry {
                            account_email: row.get(0)?,
                            sha1_b64,
                            media_key,
                            file_size: row.get(3)?,
                            mtime: row.get(4)?,
                            created_at: row.get(5)?,
                            file_path,
                        });
                    }
                }
            }
            return Ok(HashCacheSearchResult {
                entries,
                total_count,
            });
        }

        let like_pattern = if trimmed_q.is_empty() {
            None
        } else {
            Some(format!("%{}%", escape_like_pattern(&trimmed_q.to_lowercase())))
        };

        let mut conditions: Vec<&'static str> = Vec::new();
        let mut bind_values: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(ref acc) = account_filter {
            conditions.push("account_email = ?");
            bind_values.push(rusqlite::types::Value::Text(acc.clone()));
        }
        if let Some(ref pat) = like_pattern {
            conditions.push(
                "(LOWER(file_path) LIKE ? ESCAPE '\\' OR LOWER(sha1_b64) LIKE ? ESCAPE '\\' OR LOWER(media_key) LIKE ? ESCAPE '\\')",
            );
            bind_values.push(rusqlite::types::Value::Text(pat.clone()));
            bind_values.push(rusqlite::types::Value::Text(pat.clone()));
            bind_values.push(rusqlite::types::Value::Text(pat.clone()));
        }

        let where_clause = if conditions.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", conditions.join(" AND "))
        };

        let conn = self.conn.lock().unwrap();
        let count_sql = format!("SELECT COUNT(*) FROM file_hashes {}", where_clause);
        let total_count: i64 = conn.query_row(
            &count_sql,
            params_from_iter(bind_values.iter().cloned()),
            |r| r.get(0),
        )?;

        let select_sql = format!(
            "SELECT account_email, sha1_b64, media_key, file_size, mtime, created_at, file_path
             FROM file_hashes {}
             ORDER BY created_at DESC, rowid DESC
             LIMIT ? OFFSET ?",
            where_clause
        );
        bind_values.push(rusqlite::types::Value::Integer(clamped_limit));
        bind_values.push(rusqlite::types::Value::Integer(offset_i64));

        let mut stmt = conn.prepare(&select_sql)?;
        let mut rows = stmt.query(params_from_iter(bind_values))?;
        let mut entries = Vec::new();
        while let Some(row) = rows.next()? {
            entries.push(HashCacheEntry {
                account_email: row.get(0)?,
                sha1_b64: row.get(1)?,
                media_key: row.get(2)?,
                file_size: row.get(3)?,
                mtime: row.get(4)?,
                created_at: row.get(5)?,
                file_path: row.get(6)?,
            });
        }

        Ok(HashCacheSearchResult {
            entries,
            total_count,
        })
    }

    pub fn delete_hash_entries(
        &self,
        account: &str,
        paths_or_hashes: &[String],
    ) -> Result<usize, DedupError> {
        let email = normalize_account_email(account);
        if email.is_empty() || paths_or_hashes.is_empty() {
            return Ok(0);
        }

        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let mut total_deleted = 0usize;
        let mut deleted_tuples: Vec<(String, String, i64)> = Vec::new();

        {
            let mut select_stmt = tx.prepare(
                "SELECT account_email, sha1_b64, file_size FROM file_hashes
                 WHERE account_email = ?1 AND (sha1_b64 = ?2 OR file_path = ?2)",
            )?;
            let mut del_hash_stmt = tx.prepare(
                "DELETE FROM file_hashes
                 WHERE account_email = ?1 AND (sha1_b64 = ?2 OR file_path = ?2)",
            )?;

            for raw_key in paths_or_hashes {
                if raw_key.trim().is_empty() {
                    continue;
                }
                let mut rows = select_stmt.query(params![email, raw_key])?;
                while let Some(row) = rows.next()? {
                    deleted_tuples.push((row.get(0)?, row.get(1)?, row.get(2)?));
                }
                drop(rows);
                total_deleted += del_hash_stmt.execute(params![email, raw_key])?;
            }
        }

        if !deleted_tuples.is_empty() {
            let mut del_sess_stmt = tx.prepare(
                "DELETE FROM upload_sessions
                 WHERE account_email = ?1 AND sha1_b64 = ?2 AND file_size = ?3",
            )?;
            for (acc, sha1, size) in deleted_tuples {
                let _ = del_sess_stmt.execute(params![normalize_account_email(&acc), sha1, size])?;
            }
        }

        tx.commit()?;
        Ok(total_deleted)
    }

    pub fn count(&self, account_email: Option<&str>) -> Result<i64, DedupError> {
        let conn = self.conn.lock().unwrap();
        let count: i64 = match account_email.map(normalize_account_email) {
            Some(ref email) if !email.is_empty() => {
                conn.query_row(
                    "SELECT COUNT(*) FROM file_hashes WHERE account_email = ?1",
                    params![email],
                    |r| r.get(0),
                )?
            }
            _ => {
                conn.query_row("SELECT COUNT(*) FROM file_hashes", [], |r| r.get(0))?
            }
        };
        Ok(count)
    }

    pub fn clear(&self, account_email: Option<&str>) -> Result<usize, DedupError> {
        let conn = self.conn.lock().unwrap();
        let rows = match account_email.map(normalize_account_email) {
            Some(ref email) if !email.is_empty() => {
                let deleted = conn.execute(
                    "DELETE FROM file_hashes WHERE account_email = ?1",
                    params![email],
                )?;
                let _ = conn.execute(
                    "DELETE FROM upload_sessions WHERE account_email = ?1",
                    params![email],
                )?;
                deleted
            }
            _ => {
                let deleted = conn.execute("DELETE FROM file_hashes", [])?;
                let _ = conn.execute("DELETE FROM upload_sessions", [])?;
                deleted
            }
        };
        let _ = conn.execute("VACUUM", []);
        Ok(rows)
    }

    pub fn save_upload_session(&self, account_email: &str, sha1_b64: &str, file_size: i64, token: &str) -> Result<(), DedupError> {
        let email = normalize_account_email(account_email);
        let conn = self.conn.lock().unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        conn.execute(
            "INSERT OR REPLACE INTO upload_sessions (account_email, sha1_b64, file_size, upload_token, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![email, sha1_b64, file_size, token, now],
        )?;
        Ok(())
    }

    pub fn get_upload_session(&self, account_email: &str, sha1_b64: &str, file_size: i64) -> Result<Option<String>, DedupError> {
        let email = normalize_account_email(account_email);
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT upload_token FROM upload_sessions WHERE account_email = ?1 AND sha1_b64 = ?2 AND file_size = ?3"
        )?;
        let mut rows = stmt.query(params![email, sha1_b64, file_size])?;
        if let Some(row) = rows.next()? {
            let tok: String = row.get(0)?;
            Ok(Some(tok))
        } else {
            Ok(None)
        }
    }

    pub fn remove_upload_session(&self, account_email: &str, sha1_b64: &str, file_size: i64) -> Result<(), DedupError> {
        let email = normalize_account_email(account_email);
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM upload_sessions WHERE account_email = ?1 AND sha1_b64 = ?2 AND file_size = ?3",
            params![email, sha1_b64, file_size],
        )?;
        Ok(())
    }

    pub async fn get_async(&self, account_email: &str, sha1_b64: &str, file_size: i64) -> Result<Option<String>, DedupError> {
        let cache = self.clone();
        let email = account_email.to_string();
        let sha1 = sha1_b64.to_string();
        tokio::task::spawn_blocking(move || cache.get(&email, &sha1, file_size))
            .await
            .map_err(|e| DedupError::Io(std::io::Error::other(e.to_string())))?
    }

    pub async fn put_async(&self, account_email: &str, sha1_b64: &str, media_key: &str, file_size: i64, mtime: i64) -> Result<(), DedupError> {
        self.put_with_path_async(account_email, sha1_b64, media_key, file_size, mtime, "").await
    }

    pub async fn put_with_path_async(
        &self,
        account_email: &str,
        sha1_b64: &str,
        media_key: &str,
        file_size: i64,
        mtime: i64,
        file_path: &str,
    ) -> Result<(), DedupError> {
        let cache = self.clone();
        let email = account_email.to_string();
        let sha1 = sha1_b64.to_string();
        let key = media_key.to_string();
        let path = file_path.to_string();
        tokio::task::spawn_blocking(move || cache.put_with_path(&email, &sha1, &key, file_size, mtime, &path))
            .await
            .map_err(|e| DedupError::Io(std::io::Error::other(e.to_string())))?
    }

    pub async fn search_hash_entries_async(
        &self,
        account: Option<&str>,
        query: &str,
        limit: usize,
        offset: usize,
    ) -> Result<HashCacheSearchResult, DedupError> {
        let cache = self.clone();
        let acc = account.map(str::to_string);
        let q = query.to_string();
        tokio::task::spawn_blocking(move || cache.search_hash_entries(acc.as_deref(), &q, limit, offset))
            .await
            .map_err(|e| DedupError::Io(std::io::Error::other(e.to_string())))?
    }

    pub async fn delete_hash_entries_async(
        &self,
        account: &str,
        paths_or_hashes: &[String],
    ) -> Result<usize, DedupError> {
        let cache = self.clone();
        let acc = account.to_string();
        let keys = paths_or_hashes.to_vec();
        tokio::task::spawn_blocking(move || cache.delete_hash_entries(&acc, &keys))
            .await
            .map_err(|e| DedupError::Io(std::io::Error::other(e.to_string())))?
    }

    pub async fn save_upload_session_async(&self, account_email: &str, sha1_b64: &str, file_size: i64, token: &str) -> Result<(), DedupError> {
        let cache = self.clone();
        let email = account_email.to_string();
        let sha1 = sha1_b64.to_string();
        let tok = token.to_string();
        tokio::task::spawn_blocking(move || cache.save_upload_session(&email, &sha1, file_size, &tok))
            .await
            .map_err(|e| DedupError::Io(std::io::Error::other(e.to_string())))?
    }

    pub async fn get_upload_session_async(&self, account_email: &str, sha1_b64: &str, file_size: i64) -> Result<Option<String>, DedupError> {
        let cache = self.clone();
        let email = account_email.to_string();
        let sha1 = sha1_b64.to_string();
        tokio::task::spawn_blocking(move || cache.get_upload_session(&email, &sha1, file_size))
            .await
            .map_err(|e| DedupError::Io(std::io::Error::other(e.to_string())))?
    }

    pub async fn remove_upload_session_async(&self, account_email: &str, sha1_b64: &str, file_size: i64) -> Result<(), DedupError> {
        let cache = self.clone();
        let email = account_email.to_string();
        let sha1 = sha1_b64.to_string();
        tokio::task::spawn_blocking(move || cache.remove_upload_session(&email, &sha1, file_size))
            .await
            .map_err(|e| DedupError::Io(std::io::Error::other(e.to_string())))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hash_cache_crud() {
        let cache = HashCache::in_memory().unwrap();
        let email1 = "alice@example.com";
        let email2 = "bob@example.com";
        let hash = "da39a3ee5e6b4b0d3255bfef95601890afd80709";
        let size = 1024;

        assert_eq!(cache.get(email1, hash, size).unwrap(), None);

        cache.put(email1, hash, "media_key_1", size, 12345).unwrap();
        assert_eq!(cache.get(email1, hash, size).unwrap(), Some("media_key_1".to_string()));

        // Different account should not see it (per-account isolation!)
        assert_eq!(cache.get(email2, hash, size).unwrap(), None);

        // Put for email2
        cache.put(email2, hash, "media_key_2", size, 12345).unwrap();
        assert_eq!(cache.get(email2, hash, size).unwrap(), Some("media_key_2".to_string()));

        assert_eq!(cache.count(Some(email1)).unwrap(), 1);
        assert_eq!(cache.count(None).unwrap(), 2);

        // Clear email1
        cache.clear(Some(email1)).unwrap();
        assert_eq!(cache.get(email1, hash, size).unwrap(), None);
        assert_eq!(cache.get(email2, hash, size).unwrap(), Some("media_key_2".to_string()));
    }

    #[test]
    fn test_hash_cache_migration_preserves_rows_and_adds_file_path() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("legacy_hashes.db");

        // Create pre-migration schema without file_path column
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE file_hashes (
                    account_email TEXT NOT NULL DEFAULT '',
                    sha1_b64 TEXT NOT NULL,
                    media_key TEXT NOT NULL,
                    file_size INTEGER NOT NULL,
                    mtime INTEGER NOT NULL,
                    created_at INTEGER NOT NULL,
                    PRIMARY KEY (account_email, sha1_b64, file_size)
                );
                INSERT INTO file_hashes (account_email, sha1_b64, media_key, file_size, mtime, created_at)
                VALUES ('alice@example.com', 'hash_old', 'key_old', 42, 100, 200);",
            )
            .unwrap();
        }

        let cache = HashCache::open(&db_path).unwrap();
        assert_eq!(cache.get("alice@example.com", "hash_old", 42).unwrap(), Some("key_old".to_string()));

        let res = cache.search_hash_entries(Some("alice@example.com"), "", 50, 0).unwrap();
        assert_eq!(res.total_count, 1);
        assert_eq!(res.entries[0].file_path, "");

        // Updating with put() preserves non-empty file_path once set
        cache.put_with_path("alice@example.com", "hash_old", "key_old", 42, 101, "/photos/old.jpg").unwrap();
        cache.put("alice@example.com", "hash_old", "key_old_2", 42, 102).unwrap();
        let res2 = cache.search_hash_entries(Some("alice@example.com"), "old.jpg", 50, 0).unwrap();
        assert_eq!(res2.total_count, 1);
        assert_eq!(res2.entries[0].media_key, "key_old_2");
        assert_eq!(res2.entries[0].file_path, "/photos/old.jpg");
    }

    #[test]
    fn test_search_and_delete_hash_entries_isolation_and_like_escaping() {
        let cache = HashCache::in_memory().unwrap();
        cache.put_with_path("Alice@Example.com", "h1%", "mk_100%_real", 100, 10, "/photos/100%_real.jpg").unwrap();
        cache.put_with_path("alice@example.com", "h2_", "mk_other", 200, 20, "/photos/under_score.jpg").unwrap();
        cache.put_with_path("alice@example.com", "h3", "mk_plain", 300, 30, "/photos/plain.jpg").unwrap();
        cache.put_with_path("bob@example.com", "h1%", "mk_bob", 100, 10, "/photos/100%_real.jpg").unwrap();

        // Save upload sessions to verify cleanup on delete
        cache.save_upload_session("alice@example.com", "h1%", 100, "tok_alice_1").unwrap();
        cache.save_upload_session("bob@example.com", "h1%", 100, "tok_bob_1").unwrap();

        // LIKE escaping: "100%" must only match literal "100%", not "1000" or all entries
        let res_pct = cache.search_hash_entries(Some("ALICE@example.com"), "100%", 50, 0).unwrap();
        assert_eq!(res_pct.total_count, 1);
        assert_eq!(res_pct.entries[0].sha1_b64, "h1%");

        // LIKE escaping: "_" must match literal "_", not single-char wildcard
        let res_under = cache.search_hash_entries(Some("alice@example.com"), "under_score", 50, 0).unwrap();
        assert_eq!(res_under.total_count, 1);
        assert_eq!(res_under.entries[0].sha1_b64, "h2_");

        // Empty Some("") account returns 0 (never falls back to all accounts)
        let res_empty_acc = cache.search_hash_entries(Some("   "), "", 50, 0).unwrap();
        assert_eq!(res_empty_acc.total_count, 0);
        assert!(res_empty_acc.entries.is_empty());

        // Pagination & limit clamping
        let res_page = cache.search_hash_entries(Some("alice@example.com"), "", 2, 1).unwrap();
        assert_eq!(res_page.total_count, 3);
        assert_eq!(res_page.entries.len(), 2);

        // Delete by hash and by file_path for Alice only; Bob's identical hash & session must stay intact
        let deleted = cache
            .delete_hash_entries(
                "Alice@Example.com",
                &[
                    "h1%".to_string(),
                    "/photos/under_score.jpg".to_string(),
                    "".to_string(), // must be ignored safely
                ],
            )
            .unwrap();
        assert_eq!(deleted, 2);

        assert_eq!(cache.count(Some("alice@example.com")).unwrap(), 1);
        assert_eq!(cache.count(Some("bob@example.com")).unwrap(), 1);
        assert_eq!(cache.get_upload_session("alice@example.com", "h1%", 100).unwrap(), None);
        assert_eq!(cache.get_upload_session("bob@example.com", "h1%", 100).unwrap(), Some("tok_bob_1".to_string()));

        // Empty account delete is a no-op
        assert_eq!(cache.delete_hash_entries("", &["h1%".to_string()]).unwrap(), 0);
        assert_eq!(cache.count(Some("bob@example.com")).unwrap(), 1);
    }

    #[test]
    fn test_legacy_mixed_case_emails_normalized_with_pk_conflict_safety() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("mixed_case.db");

        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE file_hashes (
                    account_email TEXT NOT NULL DEFAULT '',
                    sha1_b64 TEXT NOT NULL,
                    media_key TEXT NOT NULL,
                    file_size INTEGER NOT NULL,
                    mtime INTEGER NOT NULL,
                    created_at INTEGER NOT NULL,
                    file_path TEXT NOT NULL DEFAULT '',
                    PRIMARY KEY (account_email, sha1_b64, file_size)
                );
                CREATE TABLE upload_sessions (
                    account_email TEXT NOT NULL,
                    sha1_b64 TEXT NOT NULL,
                    file_size INTEGER NOT NULL,
                    upload_token TEXT NOT NULL,
                    updated_at INTEGER NOT NULL,
                    PRIMARY KEY (account_email, sha1_b64, file_size)
                );
                INSERT INTO file_hashes VALUES ('Alice@Example.com', 'h1', 'mk_mixed', 100, 1, 1, '/a.jpg');
                INSERT INTO file_hashes VALUES ('alice@example.com', 'h1', 'mk_lower', 100, 2, 2, '/a.jpg');
                INSERT INTO file_hashes VALUES ('Bob@Example.com', 'h2', 'mk_bob', 200, 1, 1, '/b.jpg');
                INSERT INTO upload_sessions VALUES ('Bob@Example.com', 'h2', 200, 'tok_bob', 1);",
            )
            .unwrap();
        }

        let cache = HashCache::open(&db_path).unwrap();
        assert_eq!(cache.get("alice@example.com", "h1", 100).unwrap(), Some("mk_lower".to_string()));
        assert_eq!(cache.count(Some("alice@example.com")).unwrap(), 1);
        assert_eq!(cache.get("BOB@example.com", "h2", 200).unwrap(), Some("mk_bob".to_string()));
        assert_eq!(cache.get_upload_session("bob@example.com", "h2", 200).unwrap(), Some("tok_bob".to_string()));
    }

    #[test]
    fn test_search_hash_entries_non_ascii_case_insensitive() {
        let cache = HashCache::in_memory().unwrap();
        cache
            .put_with_path("alice@example.com", "h_cafe", "mk_cafe", 100, 1, "/photos/CAFÉ_été.jpg")
            .unwrap();
        cache
            .put_with_path("alice@example.com", "h_cyr", "mk_cyr", 100, 2, "/photos/Привет.png")
            .unwrap();
        cache
            .put_with_path("alice@example.com", "h_pct", "mk_pct", 100, 3, "/photos/café_100%.jpg")
            .unwrap();

        for q in ["CAFÉ", "café", "ПРИВЕТ", "привет"] {
            let res = cache.search_hash_entries(Some("alice@example.com"), q, 50, 0).unwrap();
            let expected = if q.eq_ignore_ascii_case("CAFÉ") || q.to_lowercase() == "café" {
                2
            } else {
                1
            };
            assert_eq!(res.total_count, expected, "query '{}' failed", q);
        }

        // Literal '%' in non-ASCII query must not act as wildcard
        let pct = cache.search_hash_entries(Some("alice@example.com"), "café_100%", 50, 0).unwrap();
        assert_eq!(pct.total_count, 1);
        assert_eq!(pct.entries[0].sha1_b64, "h_pct");
    }

    #[cfg(unix)]
    #[test]
    fn test_hash_cache_open_rejects_symlinked_db_and_sidecars() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("victim.db");
        fs_write_empty(&target);

        for suffix in ["", "-wal", "-shm"] {
            let sub = tempfile::tempdir().unwrap();
            let db_path = sub.path().join("hashes.db");
            let mut link_os = db_path.as_os_str().to_os_string();
            link_os.push(suffix);
            let link_path = std::path::PathBuf::from(link_os);
            std::os::unix::fs::symlink(&target, &link_path).unwrap();

            let res = HashCache::open(&db_path);
            assert!(
                res.is_err(),
                "expected HashCache::open to reject symlinked path for suffix '{}'",
                suffix
            );
            assert!(
                std::fs::symlink_metadata(&link_path)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false),
                "symlink for suffix '{}' must be rejected without silently unlinking it",
                suffix
            );
        }
    }

    #[cfg(unix)]
    fn fs_write_empty(path: &Path) {
        std::fs::write(path, b"").unwrap();
    }
}
