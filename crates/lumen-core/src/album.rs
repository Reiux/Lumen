use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use serde::{Deserialize, Serialize};
use thiserror::Error;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

pub const ALBUM_BATCH_SIZE: usize = 500;
pub const ALBUM_LIMIT: usize = 20_000;

#[derive(Error, Debug, Clone, PartialEq, Eq)]
pub enum AlbumError {
    #[error("Album not found: key '{0}' does not exist or was deleted (HTTP 404)")]
    NotFound(String),
    #[error("Album operation cancelled")]
    Cancelled,
    #[error("API error during album operation: {0}")]
    Api(String),
    #[error("Invalid album link or key: {0}")]
    InvalidLink(String),
    #[error("IO/Storage error: {0}")]
    Io(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AlbumRegistryEntry {
    #[serde(rename = "album_key")]
    pub album_key: String,
    #[serde(rename = "created_at")]
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default)]
    pub missing_on_remote: bool,
    #[serde(default)]
    pub last_used_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TrackedAlbum {
    pub account_email: String,
    pub name: String,
    pub album_key: String,
    pub created_at: u64,
    pub last_used_at: u64,
    pub missing_on_remote: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAlbum {
    pub id: String,
    pub title: String,
    pub media_items_count: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAlbumsResult {
    pub albums: Vec<RemoteAlbum>,
    pub scope_limited: bool,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AlbumSyncProgress {
    pub folder_path: String,
    pub album_name: String,
    pub phase: String,
    pub scanned_files: usize,
    pub total_files: usize,
    pub matched_cached: usize,
    pub attached_count: usize,
    pub current_file: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AlbumSyncResult {
    pub folder_path: String,
    pub album_name: String,
    pub resolved_album_key: String,
    pub total_scanned: usize,
    pub matched_cached: usize,
    pub unmatched_not_uploaded: usize,
    pub attached_count: usize,
    pub cancelled: bool,
    pub missing_on_remote: bool,
}

pub fn normalize_album_account(account: &str) -> String {
    let trimmed = account.trim().to_lowercase();
    if trimmed.is_empty() {
        "default".to_string()
    } else {
        trimmed
    }
}

pub fn normalize_album_name(name: &str) -> String {
    name.trim().to_lowercase()
}

pub fn is_album_key(input: &str) -> bool {
    let input = input.trim();
    input.len() > 6 && input.starts_with("AF1Qip")
}

pub fn is_album_link(input: &str) -> bool {
    let input = input.trim();
    input.starts_with("http://") || input.starts_with("https://")
}

fn extract_clean_key(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch == '?' || ch == '#' || ch == '/' || ch == '&' || ch.is_whitespace() {
            break;
        }
        out.push(ch);
    }
    out
}

pub fn parse_album_link(input: &str) -> Result<String, AlbumError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(AlbumError::InvalidLink("album link cannot be empty".to_string()));
    }

    if is_album_key(trimmed) {
        let key = extract_clean_key(trimmed);
        if is_album_key(&key) {
            return Ok(key);
        }
    }

    if is_album_link(trimmed) {
        if let Some(idx) = trimmed.find("AF1Qip") {
            let key = extract_clean_key(&trimmed[idx..]);
            if is_album_key(&key) {
                return Ok(key);
            }
            return Err(AlbumError::InvalidLink("malformed album key in URL".to_string()));
        }
        return Err(AlbumError::InvalidLink(
            "invalid Google Photos album link: no AF1Qip album key found".to_string(),
        ));
    }

    Err(AlbumError::InvalidLink("input is not a valid album link or key".to_string()))
}

pub fn is_album_not_found_error(msg: &str) -> bool {
    let lower = msg.to_lowercase();
    lower.contains("not found")
        || lower.contains("not_found")
        || lower.contains("404")
        || lower.contains("deleted")
        || lower.contains("does not exist")
        || lower.contains("invalid album")
}

#[derive(Clone)]
pub struct AlbumRegistry {
    file_path: PathBuf,
    // entries: account -> (normalized_name -> entry)
    entries: Arc<RwLock<HashMap<String, HashMap<String, AlbumRegistryEntry>>>>,
    locks: Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    save_lock: Arc<Mutex<()>>,
}

impl AlbumRegistry {
    pub fn new(file_path: PathBuf) -> Result<Self, AlbumError> {
        let reg = Self {
            file_path,
            entries: Arc::new(RwLock::new(HashMap::new())),
            locks: Arc::new(Mutex::new(HashMap::new())),
            save_lock: Arc::new(Mutex::new(())),
        };
        reg.load()?;
        Ok(reg)
    }

    pub fn in_memory() -> Self {
        Self {
            file_path: PathBuf::new(),
            entries: Arc::new(RwLock::new(HashMap::new())),
            locks: Arc::new(Mutex::new(HashMap::new())),
            save_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn get_name_lock(&self, account: &str, name: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.locks.lock().unwrap();
        let key = format!("{}::{}", normalize_album_account(account), normalize_album_name(name));
        locks.entry(key).or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))).clone()
    }

    fn load(&self) -> Result<(), AlbumError> {
        if self.file_path.as_os_str().is_empty() || !self.file_path.exists() {
            return Ok(());
        }
        let meta = fs::symlink_metadata(&self.file_path).map_err(|e| AlbumError::Io(e.to_string()))?;
        if !meta.is_file() || meta.file_type().is_symlink() {
            return Err(AlbumError::Io("Album registry file is a symlink or not a regular file".to_string()));
        }
        if meta.len() > 10 * 1024 * 1024 {
            return Err(AlbumError::Io("Album registry file exceeds maximum allowed size (10 MB)".to_string()));
        }
        let data = fs::read_to_string(&self.file_path)
            .map_err(|e| AlbumError::Io(e.to_string()))?;
        if data.trim().is_empty() {
            return Ok(());
        }
        let loaded: HashMap<String, HashMap<String, AlbumRegistryEntry>> = serde_json::from_str(&data)
            .map_err(|e| AlbumError::Io(e.to_string()))?;
        let mut entries = self.entries.write().unwrap();
        *entries = loaded;
        Ok(())
    }

    fn save_locked(&self) -> Result<(), AlbumError> {
        if self.file_path.as_os_str().is_empty() {
            return Ok(());
        }
        let _save_guard = self.save_lock.lock().unwrap();
        if let Some(parent) = self.file_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            crate::config::ensure_private_parent_dir(parent)
                .map_err(|e| AlbumError::Io(e.to_string()))?;
        }
        let entries = self.entries.read().unwrap();
        let json = serde_json::to_string_pretty(&*entries)
            .map_err(|e| AlbumError::Io(e.to_string()))?;
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let file_name = self
            .file_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("albums.json");
        let tmp = self
            .file_path
            .with_file_name(format!(".{}.tmp.{}.{}", file_name, std::process::id(), seq));
        {
            use std::io::Write;
            let mut opts = fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
                opts.custom_flags(libc::O_NOFOLLOW);
            }
            let mut f = opts.open(&tmp).map_err(|e| AlbumError::Io(e.to_string()))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
            }
            f.write_all(json.as_bytes()).map_err(|e| AlbumError::Io(e.to_string()))?;
            f.sync_all().map_err(|e| AlbumError::Io(e.to_string()))?;
        }
        #[cfg(windows)]
        if let Err(e) = crate::config::restrict_file_permissions_windows(&tmp) {
            let _ = fs::remove_file(&tmp);
            return Err(AlbumError::Io(e.to_string()));
        }

        if let Err(e) = crate::config::atomic_rename_with_retry(&tmp, &self.file_path) {
            let _ = fs::remove_file(&tmp);
            return Err(AlbumError::Io(e.to_string()));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.file_path, fs::Permissions::from_mode(0o600));
        }
        #[cfg(windows)]
        crate::config::restrict_file_permissions_windows(&self.file_path)
            .map_err(|e| AlbumError::Io(e.to_string()))?;
        Ok(())
    }

    pub fn get(&self, account: &str, name: &str) -> Option<AlbumRegistryEntry> {
        let entries = self.entries.read().unwrap();
        let acct_key = normalize_album_account(account);
        let name_key = normalize_album_name(name);
        entries.get(&acct_key)?.get(&name_key).cloned()
    }

    fn now_secs() -> u64 {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
    }

    fn entry_matches_needle(map_key: &str, entry: &AlbumRegistryEntry, needle: &str, parsed_key: Option<&str>) -> bool {
        let norm_needle = normalize_album_name(needle);
        if entry.album_key == needle {
            return true;
        }
        if let Some(pk) = parsed_key {
            if entry.album_key == pk {
                return true;
            }
        }
        if map_key == norm_needle {
            return true;
        }
        if let Some(ref disp) = entry.display_name {
            if normalize_album_name(disp) == norm_needle {
                return true;
            }
        }
        false
    }

    pub fn find_by_name_or_key(&self, account: &str, name_or_key: &str) -> Option<(String, AlbumRegistryEntry)> {
        let needle = name_or_key.trim();
        if needle.is_empty() {
            return None;
        }
        let acct_key = normalize_album_account(account);
        let parsed_key = parse_album_link(needle).ok();
        let entries = self.entries.read().unwrap();
        let acct_map = entries.get(&acct_key)?;
        for (map_key, entry) in acct_map {
            if Self::entry_matches_needle(map_key, entry, needle, parsed_key.as_deref()) {
                return Some((map_key.clone(), entry.clone()));
            }
        }
        None
    }

    pub fn set(&self, account: &str, name: &str, album_key: &str) -> Result<(), AlbumError> {
        let acct_key = normalize_album_account(account);
        let trimmed_name = name.trim();
        let name_key = normalize_album_name(trimmed_name);
        let now = Self::now_secs();
        let display = if trimmed_name.is_empty() {
            None
        } else {
            Some(trimmed_name.to_string())
        };

        {
            let mut entries = self.entries.write().unwrap();
            let acct_map = entries.entry(acct_key).or_default();
            acct_map.insert(
                name_key,
                AlbumRegistryEntry {
                    album_key: album_key.to_string(),
                    created_at: now,
                    display_name: display,
                    missing_on_remote: false,
                    last_used_at: now,
                },
            );
        }
        self.save_locked()
    }

    pub fn set_nickname(&self, account: &str, album_key: &str, nickname: &str) -> Result<(), AlbumError> {
        let acct_key = normalize_album_account(account);
        let clean_key = album_key.trim().to_string();
        if clean_key.is_empty() {
            return Ok(());
        }
        let clean_nick = nickname.trim();
        let now = Self::now_secs();

        {
            let mut entries = self.entries.write().unwrap();
            let acct_map = entries.entry(acct_key).or_default();
            let prev = acct_map
                .values()
                .find(|e| e.album_key == clean_key)
                .cloned();
            let created_at = prev.as_ref().map(|e| e.created_at).unwrap_or(now);
            let missing_on_remote = prev.as_ref().map(|e| e.missing_on_remote).unwrap_or(false);
            acct_map.retain(|_, entry| entry.album_key != clean_key);
            if !clean_nick.is_empty() {
                let name_key = normalize_album_name(clean_nick);
                acct_map.insert(
                    name_key,
                    AlbumRegistryEntry {
                        album_key: clean_key,
                        created_at,
                        display_name: Some(clean_nick.to_string()),
                        missing_on_remote,
                        last_used_at: now,
                    },
                );
            }
        }
        self.save_locked()
    }

    pub fn list_tracked(&self, account: Option<&str>) -> Vec<TrackedAlbum> {
        let entries = self.entries.read().unwrap();
        let mut out = Vec::new();
        let filter_acct = account
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(normalize_album_account);

        let push_acct = |acct: &str, map: &HashMap<String, AlbumRegistryEntry>, out: &mut Vec<TrackedAlbum>| {
            for (map_key, entry) in map {
                let name = entry
                    .display_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| map_key.clone());
                out.push(TrackedAlbum {
                    account_email: acct.to_string(),
                    name,
                    album_key: entry.album_key.clone(),
                    created_at: entry.created_at,
                    last_used_at: entry.last_used_at,
                    missing_on_remote: entry.missing_on_remote,
                });
            }
        };

        if let Some(ref acct_key) = filter_acct {
            if let Some(acct_map) = entries.get(acct_key) {
                push_acct(acct_key, acct_map, &mut out);
            }
        } else {
            for (acct_key, acct_map) in entries.iter() {
                push_acct(acct_key, acct_map, &mut out);
            }
        }

        out.sort_by(|a, b| {
            b.missing_on_remote
                .cmp(&a.missing_on_remote)
                .then_with(|| b.last_used_at.cmp(&a.last_used_at))
                .then_with(|| b.created_at.cmp(&a.created_at))
                .then_with(|| {
                    a.name
                        .to_lowercase()
                        .cmp(&b.name.to_lowercase())
                        .then_with(|| a.name.cmp(&b.name))
                })
        });
        out
    }

    pub fn upsert_tracked(&self, account: &str, name: &str, album_key: &str) -> Result<TrackedAlbum, AlbumError> {
        let clean_acct = account.trim();
        if clean_acct.is_empty() {
            return Err(AlbumError::InvalidLink("account cannot be empty".to_string()));
        }
        let clean_key = album_key.trim();
        if clean_key.is_empty() {
            return Err(AlbumError::InvalidLink("album key cannot be empty".to_string()));
        }
        let acct_key = normalize_album_account(clean_acct);
        let clean_name = name.trim();
        let display_name = if clean_name.is_empty() {
            clean_key.to_string()
        } else {
            clean_name.to_string()
        };
        let name_key = normalize_album_name(&display_name);
        let now = Self::now_secs();

        let tracked = {
            let mut entries = self.entries.write().unwrap();
            let acct_map = entries.entry(acct_key.clone()).or_default();
            let existing_created = acct_map
                .values()
                .find(|e| e.album_key == clean_key)
                .map(|e| e.created_at)
                .or_else(|| acct_map.get(&name_key).filter(|e| e.album_key == clean_key).map(|e| e.created_at))
                .unwrap_or(now);

            acct_map.retain(|_, entry| entry.album_key != clean_key);
            acct_map.insert(
                name_key,
                AlbumRegistryEntry {
                    album_key: clean_key.to_string(),
                    created_at: existing_created,
                    display_name: Some(display_name.clone()),
                    missing_on_remote: false,
                    last_used_at: now,
                },
            );

            TrackedAlbum {
                account_email: acct_key,
                name: display_name,
                album_key: clean_key.to_string(),
                created_at: existing_created,
                last_used_at: now,
                missing_on_remote: false,
            }
        };

        self.save_locked()?;
        Ok(tracked)
    }

    pub fn mark_missing(&self, account: &str, name_or_key: &str) -> Result<bool, AlbumError> {
        let needle = name_or_key.trim();
        if needle.is_empty() {
            return Ok(false);
        }
        let acct_key = normalize_album_account(account);
        let parsed_key = parse_album_link(needle).ok();
        let now = Self::now_secs();

        let changed = {
            let mut entries = self.entries.write().unwrap();
            let acct_map = entries.entry(acct_key).or_default();
            let mut matched = false;
            for (map_key, entry) in acct_map.iter_mut() {
                if Self::entry_matches_needle(map_key, entry, needle, parsed_key.as_deref()) {
                    entry.missing_on_remote = true;
                    matched = true;
                }
            }
            if !matched {
                if let Some(pk) = parsed_key {
                    let map_key = normalize_album_name(&pk);
                    acct_map.insert(
                        map_key,
                        AlbumRegistryEntry {
                            album_key: pk.clone(),
                            created_at: now,
                            display_name: Some(pk),
                            missing_on_remote: true,
                            last_used_at: now,
                        },
                    );
                    matched = true;
                }
            }
            matched
        };

        if changed {
            self.save_locked()?;
        }
        Ok(changed)
    }

    pub fn mark_used(&self, account: &str, album_key: &str) -> Result<(), AlbumError> {
        let clean_key = album_key.trim();
        if clean_key.is_empty() {
            return Ok(());
        }
        let acct_key = normalize_album_account(account);
        let now = Self::now_secs();
        let mut updated = false;

        {
            let mut entries = self.entries.write().unwrap();
            if let Some(acct_map) = entries.get_mut(&acct_key) {
                for entry in acct_map.values_mut() {
                    if entry.album_key == clean_key {
                        entry.last_used_at = now;
                        entry.missing_on_remote = false;
                        updated = true;
                    }
                }
            }
        }

        if updated {
            self.save_locked()?;
        }
        Ok(())
    }

    pub fn remove_by_key_or_name(&self, account: &str, key_or_name: &str) -> Result<bool, AlbumError> {
        let needle = key_or_name.trim();
        if needle.is_empty() {
            return Ok(false);
        }
        let acct_key = normalize_album_account(account);
        let parsed_key = parse_album_link(needle).ok();

        let removed = {
            let mut entries = self.entries.write().unwrap();
            if let Some(acct_map) = entries.get_mut(&acct_key) {
                let before = acct_map.len();
                acct_map.retain(|map_key, entry| {
                    !Self::entry_matches_needle(map_key, entry, needle, parsed_key.as_deref())
                });
                acct_map.len() != before
            } else {
                false
            }
        };

        if removed {
            self.save_locked()?;
        }
        Ok(removed)
    }

    pub fn relink(
        &self,
        account: &str,
        old_key_or_name: &str,
        new_key_or_link: &str,
        new_nickname: Option<&str>,
    ) -> Result<TrackedAlbum, AlbumError> {
        let clean_acct = account.trim();
        if clean_acct.is_empty() {
            return Err(AlbumError::InvalidLink("account cannot be empty".to_string()));
        }
        let old_needle = old_key_or_name.trim();
        if old_needle.is_empty() {
            return Err(AlbumError::InvalidLink("target album cannot be empty".to_string()));
        }
        let new_key = parse_album_link(new_key_or_link)?;
        let acct_key = normalize_album_account(clean_acct);
        let old_parsed_key = parse_album_link(old_needle).ok();
        let now = Self::now_secs();

        let tracked = {
            let mut entries = self.entries.write().unwrap();
            let acct_map = entries.entry(acct_key.clone()).or_default();

            let mut existing_created: Option<u64> = None;
            let mut existing_display: Option<String> = None;
            let mut keys_to_remove = Vec::new();

            for (map_key, entry) in acct_map.iter() {
                if Self::entry_matches_needle(map_key, entry, old_needle, old_parsed_key.as_deref()) {
                    if existing_created.is_none() {
                        existing_created = Some(entry.created_at);
                    }
                    if existing_display.is_none() {
                        let disp = entry
                            .display_name
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .unwrap_or_else(|| map_key.clone());
                        existing_display = Some(disp);
                    }
                    keys_to_remove.push(map_key.clone());
                }
            }

            for k in keys_to_remove {
                acct_map.remove(&k);
            }

            // Also deduplicate any stale entry already holding the target new_key
            if existing_created.is_none() {
                existing_created = acct_map
                    .values()
                    .find(|e| e.album_key == new_key)
                    .map(|e| e.created_at);
            }
            acct_map.retain(|_, entry| entry.album_key != new_key);

            let final_name = new_nickname
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or(existing_display)
                .unwrap_or_else(|| {
                    if is_album_key(old_needle) || is_album_link(old_needle) {
                        new_key.clone()
                    } else {
                        old_needle.to_string()
                    }
                });
            let created_at = existing_created.unwrap_or(now);
            let final_map_key = normalize_album_name(&final_name);

            acct_map.insert(
                final_map_key,
                AlbumRegistryEntry {
                    album_key: new_key.clone(),
                    created_at,
                    display_name: Some(final_name.clone()),
                    missing_on_remote: false,
                    last_used_at: now,
                },
            );

            TrackedAlbum {
                account_email: acct_key,
                name: final_name,
                album_key: new_key,
                created_at,
                last_used_at: now,
                missing_on_remote: false,
            }
        };

        self.save_locked()?;
        Ok(tracked)
    }

    pub fn delete(&self, account: &str, name: &str) -> Result<(), AlbumError> {
        let acct_key = normalize_album_account(account);
        let name_key = normalize_album_name(name);

        {
            let mut entries = self.entries.write().unwrap();
            if let Some(acct_map) = entries.get_mut(&acct_key) {
                acct_map.remove(&name_key);
            }
        }
        self.save_locked()
    }

    pub fn find_name_by_key(&self, account: &str, key: &str) -> Option<String> {
        let entries = self.entries.read().unwrap();
        let acct_key = normalize_album_account(account);
        let acct_map = entries.get(&acct_key)?;
        for (name, entry) in acct_map {
            if entry.album_key == key {
                return Some(entry.display_name.clone().unwrap_or_else(|| name.clone()));
            }
        }
        None
    }

    pub fn get_all_nicknames(&self, account: &str) -> HashMap<String, String> {
        let entries = self.entries.read().unwrap();
        let acct_key = normalize_album_account(account);
        let mut map = HashMap::new();
        if let Some(acct_map) = entries.get(&acct_key) {
            for (name, entry) in acct_map {
                let label = entry.display_name.clone().unwrap_or_else(|| name.clone());
                map.insert(entry.album_key.clone(), label);
            }
        }
        map
    }
}

#[async_trait::async_trait]
pub trait AlbumApi: Send + Sync {
    async fn create_album(&self, album_name: &str, media_keys: &[String]) -> Result<String, AlbumError>;
    async fn add_media_to_album(&self, album_media_key: &str, media_keys: &[String]) -> Result<(), AlbumError>;
}

pub struct AlbumManager {
    api: Arc<dyn AlbumApi>,
    account_email: String,
    registry: AlbumRegistry,
}

impl AlbumManager {
    pub fn new(api: Arc<dyn AlbumApi>, account_email: impl Into<String>, registry: AlbumRegistry) -> Self {
        Self {
            api,
            account_email: account_email.into(),
            registry,
        }
    }

    pub async fn add_to_album(&self, media_keys: &[String], album_name_or_key: &str) -> Result<Vec<String>, AlbumError> {
        if media_keys.is_empty() {
            return Ok(Vec::new());
        }
        let trimmed = album_name_or_key.trim();
        if trimmed.is_empty() {
            return Err(AlbumError::InvalidLink("album name or key cannot be empty".to_string()));
        }

        // Direct key or link
        if is_album_link(trimmed) || is_album_key(trimmed) {
            let key = parse_album_link(trimmed)?;
            match self.add_media_in_batches(&key, media_keys).await {
                Ok(()) => {
                    let _ = self.registry.mark_used(&self.account_email, &key);
                    return Ok(vec![key]);
                }
                Err(AlbumError::NotFound(_)) => {
                    let _ = self.registry.mark_missing(&self.account_email, &key);
                    return Err(AlbumError::NotFound(key));
                }
                Err(e) => return Err(e),
            }
        }

        self.add_to_album_by_title_chunks(media_keys, trimmed).await
    }

    pub async fn add_to_album_by_name(
        &self,
        album_name: &str,
        media_keys: Vec<String>,
    ) -> Result<String, AlbumError> {
        if media_keys.is_empty() {
            return Ok(String::new());
        }
        let trimmed = album_name.trim();
        if trimmed.is_empty() {
            return Err(AlbumError::InvalidLink("album name cannot be empty".to_string()));
        }
        let created = self.add_to_album_by_title_chunks(&media_keys, trimmed).await?;
        Ok(created.into_iter().next().unwrap_or_default())
    }

    async fn add_to_album_by_title_chunks(
        &self,
        media_keys: &[String],
        album_name: &str,
    ) -> Result<Vec<String>, AlbumError> {
        // Multiple albums if exceeding ALBUM_LIMIT
        let mut all_album_keys = Vec::new();

        for (idx, chunk) in media_keys.chunks(ALBUM_LIMIT).enumerate() {
            let counter = idx + 1;
            let current_name = if media_keys.len() > ALBUM_LIMIT {
                format!("{} ({})", album_name, counter)
            } else {
                album_name.to_string()
            };

            let key = self.get_or_create_and_add(chunk, &current_name).await?;
            all_album_keys.push(key);
        }

        Ok(all_album_keys)
    }

    async fn get_or_create_and_add(&self, media_keys: &[String], album_name: &str) -> Result<String, AlbumError> {
        let lock = self.registry.get_name_lock(&self.account_email, album_name);
        let _guard = lock.lock().await;

        if let Some(entry) = self.registry.get(&self.account_email, album_name) {
            match self.add_media_in_batches(&entry.album_key, media_keys).await {
                Ok(()) => {
                    let _ = self.registry.mark_used(&self.account_email, &entry.album_key);
                    return Ok(entry.album_key);
                }
                Err(AlbumError::NotFound(_k)) => {
                    // Deleted or missing: clear registry and recreate once
                    let _ = self.registry.delete(&self.account_email, album_name);
                    return self.create_and_add_in_batches(media_keys, album_name).await;
                }
                Err(e) => return Err(e),
            }
        }

        self.create_and_add_in_batches(media_keys, album_name).await
    }

    async fn create_and_add_in_batches(&self, media_keys: &[String], album_name: &str) -> Result<String, AlbumError> {
        let first_end = std::cmp::min(ALBUM_BATCH_SIZE, media_keys.len());
        let first_batch = &media_keys[..first_end];

        let album_key = self.api.create_album(album_name, first_batch).await?;
        self.registry.set(&self.account_email, album_name, &album_key)?;

        if media_keys.len() > first_end {
            self.add_media_in_batches(&album_key, &media_keys[first_end..]).await?;
        }

        Ok(album_key)
    }

    async fn add_media_in_batches(&self, album_key: &str, media_keys: &[String]) -> Result<(), AlbumError> {
        for chunk in media_keys.chunks(ALBUM_BATCH_SIZE) {
            self.api.add_media_to_album(album_key, chunk).await?;
        }
        Ok(())
    }

    pub async fn attach_existing_to_album<F>(
        &self,
        media_keys: &[String],
        album_name_or_key: &str,
        cancel: &AtomicBool,
        mut on_batch: F,
    ) -> Result<String, AlbumError>
    where
        F: FnMut(usize),
    {
        if cancel.load(Ordering::Relaxed) {
            return Err(AlbumError::Cancelled);
        }
        let trimmed = album_name_or_key.trim();
        if trimmed.is_empty() {
            return Err(AlbumError::InvalidLink("album name or key cannot be empty".to_string()));
        }

        if media_keys.is_empty() {
            if is_album_link(trimmed) || is_album_key(trimmed) {
                return parse_album_link(trimmed);
            }
            if let Some((_, entry)) = self.registry.find_by_name_or_key(&self.account_email, trimmed) {
                return Ok(entry.album_key);
            }
            return Ok(String::new());
        }

        // Direct key or link: never recreate if 404
        if is_album_link(trimmed) || is_album_key(trimmed) {
            let key = parse_album_link(trimmed)?;
            let mut attached = 0usize;
            for chunk in media_keys.chunks(ALBUM_BATCH_SIZE) {
                if cancel.load(Ordering::Relaxed) {
                    return Err(AlbumError::Cancelled);
                }
                match self.api.add_media_to_album(&key, chunk).await {
                    Ok(()) => {
                        attached += chunk.len();
                        on_batch(attached);
                    }
                    Err(AlbumError::NotFound(_)) => {
                        let _ = self.registry.mark_missing(&self.account_email, &key);
                        return Err(AlbumError::NotFound(key));
                    }
                    Err(e) => return Err(e),
                }
            }
            let _ = self.registry.mark_used(&self.account_email, &key);
            return Ok(key);
        }

        let lock = self.registry.get_name_lock(&self.account_email, trimmed);
        let _guard = lock.lock().await;

        if cancel.load(Ordering::Relaxed) {
            return Err(AlbumError::Cancelled);
        }

        // Already tracked in registry: try add_media_to_album; on 404 mark_missing and NEVER silently recreate!
        if let Some((_, entry)) = self.registry.find_by_name_or_key(&self.account_email, trimmed) {
            let mut attached = 0usize;
            for chunk in media_keys.chunks(ALBUM_BATCH_SIZE) {
                if cancel.load(Ordering::Relaxed) {
                    return Err(AlbumError::Cancelled);
                }
                match self.api.add_media_to_album(&entry.album_key, chunk).await {
                    Ok(()) => {
                        attached += chunk.len();
                        on_batch(attached);
                    }
                    Err(AlbumError::NotFound(_)) => {
                        let _ = self.registry.mark_missing(&self.account_email, &entry.album_key);
                        return Err(AlbumError::NotFound(entry.album_key));
                    }
                    Err(e) => return Err(e),
                }
            }
            let _ = self.registry.mark_used(&self.account_email, &entry.album_key);
            return Ok(entry.album_key);
        }

        // Not yet tracked: create with first batch (up to 500), record in registry, attach remaining batches
        let first_end = std::cmp::min(ALBUM_BATCH_SIZE, media_keys.len());
        let first_batch = &media_keys[..first_end];
        let album_key = self.api.create_album(trimmed, first_batch).await?;
        self.registry.set(&self.account_email, trimmed, &album_key)?;

        let mut attached = first_batch.len();
        on_batch(attached);

        for chunk in media_keys[first_end..].chunks(ALBUM_BATCH_SIZE) {
            if cancel.load(Ordering::Relaxed) {
                return Err(AlbumError::Cancelled);
            }
            match self.api.add_media_to_album(&album_key, chunk).await {
                Ok(()) => {
                    attached += chunk.len();
                    on_batch(attached);
                }
                Err(AlbumError::NotFound(_)) => {
                    let _ = self.registry.mark_missing(&self.account_email, &album_key);
                    return Err(AlbumError::NotFound(album_key));
                }
                Err(e) => return Err(e),
            }
        }

        let _ = self.registry.mark_used(&self.account_email, &album_key);
        Ok(album_key)
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn sync_files_to_album<F>(
    api: Arc<dyn AlbumApi>,
    registry: &AlbumRegistry,
    hash_cache: &crate::dedup::HashCache,
    account_email: &str,
    folder_path: &str,
    files: &[PathBuf],
    album_name_or_key: &str,
    cancel: &AtomicBool,
    mut progress_cb: F,
) -> Result<AlbumSyncResult, AlbumError>
where
    F: FnMut(AlbumSyncProgress) + Send,
{
    let clean_acct = account_email.trim();
    if clean_acct.is_empty() {
        return Err(AlbumError::InvalidLink("account email cannot be empty".to_string()));
    }
    let trimmed_album = album_name_or_key.trim();
    if trimmed_album.is_empty() {
        return Err(AlbumError::InvalidLink("album name or key cannot be empty".to_string()));
    }

    let total_files = files.len();
    let mut matched_cached = 0usize;
    let mut unmatched_not_uploaded = 0usize;
    let mut matched_keys: Vec<String> = Vec::new();
    let mut seen_keys: HashSet<String> = HashSet::new();
    let mut last_emit = Instant::now();

    for (idx, path) in files.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Ok(AlbumSyncResult {
                folder_path: folder_path.to_string(),
                album_name: trimmed_album.to_string(),
                resolved_album_key: String::new(),
                total_scanned: idx,
                matched_cached,
                unmatched_not_uploaded,
                attached_count: 0,
                cancelled: true,
                missing_on_remote: false,
            });
        }

        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();

        let owned_path = path.clone();
        let hash_res = tokio::task::spawn_blocking(move || {
            let meta = fs::symlink_metadata(&owned_path)?;
            if !meta.is_file() || meta.file_type().is_symlink() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "Path is not a regular file",
                ));
            }
            let size = meta.len() as i64;
            let (_raw, sha1_b64) = crate::dedup::calculate_file_sha1(&owned_path)?;
            Ok::<_, std::io::Error>((sha1_b64, size))
        })
        .await
        .map_err(|e| AlbumError::Io(e.to_string()))?;

        match hash_res {
            Ok((sha1_b64, file_size)) => {
                match hash_cache.get_async(clean_acct, &sha1_b64, file_size).await {
                    Ok(Some(media_key)) if !media_key.trim().is_empty() => {
                        matched_cached += 1;
                        if seen_keys.insert(media_key.clone()) {
                            matched_keys.push(media_key);
                        }
                    }
                    _ => {
                        unmatched_not_uploaded += 1;
                    }
                }
            }
            Err(_) => {
                unmatched_not_uploaded += 1;
            }
        }

        if idx == 0 || idx + 1 == total_files || last_emit.elapsed() >= std::time::Duration::from_millis(50) {
            last_emit = Instant::now();
            progress_cb(AlbumSyncProgress {
                folder_path: folder_path.to_string(),
                album_name: trimmed_album.to_string(),
                phase: "hashing".to_string(),
                scanned_files: idx + 1,
                total_files,
                matched_cached,
                attached_count: 0,
                current_file: file_name,
            });
        }
    }

    if cancel.load(Ordering::Relaxed) {
        return Ok(AlbumSyncResult {
            folder_path: folder_path.to_string(),
            album_name: trimmed_album.to_string(),
            resolved_album_key: String::new(),
            total_scanned: total_files,
            matched_cached,
            unmatched_not_uploaded,
            attached_count: 0,
            cancelled: true,
            missing_on_remote: false,
        });
    }

    if matched_keys.is_empty() {
        let resolved_key = if is_album_link(trimmed_album) || is_album_key(trimmed_album) {
            parse_album_link(trimmed_album).unwrap_or_default()
        } else {
            registry
                .find_by_name_or_key(clean_acct, trimmed_album)
                .map(|(_, e)| e.album_key)
                .unwrap_or_default()
        };
        progress_cb(AlbumSyncProgress {
            folder_path: folder_path.to_string(),
            album_name: trimmed_album.to_string(),
            phase: "complete".to_string(),
            scanned_files: total_files,
            total_files,
            matched_cached,
            attached_count: 0,
            current_file: String::new(),
        });
        return Ok(AlbumSyncResult {
            folder_path: folder_path.to_string(),
            album_name: trimmed_album.to_string(),
            resolved_album_key: resolved_key,
            total_scanned: total_files,
            matched_cached,
            unmatched_not_uploaded,
            attached_count: 0,
            cancelled: false,
            missing_on_remote: false,
        });
    }

    progress_cb(AlbumSyncProgress {
        folder_path: folder_path.to_string(),
        album_name: trimmed_album.to_string(),
        phase: "attaching".to_string(),
        scanned_files: total_files,
        total_files,
        matched_cached,
        attached_count: 0,
        current_file: String::new(),
    });

    let mgr = AlbumManager::new(api, clean_acct, registry.clone());
    let total_to_attach = matched_keys.len();
    let folder_owned = folder_path.to_string();
    let album_owned = trimmed_album.to_string();

    match mgr
        .attach_existing_to_album(&matched_keys, trimmed_album, cancel, |attached| {
            progress_cb(AlbumSyncProgress {
                folder_path: folder_owned.clone(),
                album_name: album_owned.clone(),
                phase: "attaching".to_string(),
                scanned_files: total_files,
                total_files,
                matched_cached,
                attached_count: attached,
                current_file: String::new(),
            });
        })
        .await
    {
        Ok(resolved_key) => {
            progress_cb(AlbumSyncProgress {
                folder_path: folder_path.to_string(),
                album_name: trimmed_album.to_string(),
                phase: "complete".to_string(),
                scanned_files: total_files,
                total_files,
                matched_cached,
                attached_count: total_to_attach,
                current_file: String::new(),
            });
            Ok(AlbumSyncResult {
                folder_path: folder_path.to_string(),
                album_name: trimmed_album.to_string(),
                resolved_album_key: resolved_key,
                total_scanned: total_files,
                matched_cached,
                unmatched_not_uploaded,
                attached_count: total_to_attach,
                cancelled: false,
                missing_on_remote: false,
            })
        }
        Err(AlbumError::Cancelled) => Ok(AlbumSyncResult {
            folder_path: folder_path.to_string(),
            album_name: trimmed_album.to_string(),
            resolved_album_key: String::new(),
            total_scanned: total_files,
            matched_cached,
            unmatched_not_uploaded,
            attached_count: 0,
            cancelled: true,
            missing_on_remote: false,
        }),
        Err(AlbumError::NotFound(missing_key)) => {
            let _ = registry.mark_missing(clean_acct, &missing_key);
            Ok(AlbumSyncResult {
                folder_path: folder_path.to_string(),
                album_name: trimmed_album.to_string(),
                resolved_album_key: missing_key,
                total_scanned: total_files,
                matched_cached,
                unmatched_not_uploaded,
                attached_count: 0,
                cancelled: false,
                missing_on_remote: true,
            })
        }
        Err(e) => Err(e),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn sync_folder_to_album<F>(
    api: Arc<dyn AlbumApi>,
    registry: &AlbumRegistry,
    hash_cache: &crate::dedup::HashCache,
    account_email: &str,
    folder_path: &Path,
    album_name_or_key: &str,
    include_subfolders: bool,
    filter_unsupported: bool,
    exclude_pattern: &str,
    cancel: &Arc<AtomicBool>,
    progress_cb: F,
) -> Result<AlbumSyncResult, AlbumError>
where
    F: FnMut(AlbumSyncProgress) + Send,
{
    sync_folder_to_album_with_rules(
        api,
        registry,
        hash_cache,
        account_email,
        folder_path,
        album_name_or_key,
        include_subfolders,
        filter_unsupported,
        exclude_pattern,
        None,
        cancel,
        progress_cb,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn sync_folder_to_album_with_rules<F>(
    api: Arc<dyn AlbumApi>,
    registry: &AlbumRegistry,
    hash_cache: &crate::dedup::HashCache,
    account_email: &str,
    folder_path: &Path,
    album_name_or_key: &str,
    include_subfolders: bool,
    filter_unsupported: bool,
    exclude_pattern: &str,
    folder_rules: Option<crate::scanner::FolderFilterRules>,
    cancel: &Arc<AtomicBool>,
    mut progress_cb: F,
) -> Result<AlbumSyncResult, AlbumError>
where
    F: FnMut(AlbumSyncProgress) + Send,
{
    let folder_str = folder_path.to_string_lossy().to_string();
    let trimmed_album = album_name_or_key.trim().to_string();

    if cancel.load(Ordering::Relaxed) {
        return Ok(AlbumSyncResult {
            folder_path: folder_str,
            album_name: trimmed_album,
            resolved_album_key: String::new(),
            total_scanned: 0,
            matched_cached: 0,
            unmatched_not_uploaded: 0,
            attached_count: 0,
            cancelled: true,
            missing_on_remote: false,
        });
    }

    let meta = fs::symlink_metadata(folder_path).map_err(|e| AlbumError::Io(e.to_string()))?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(AlbumError::Io(format!(
            "'{}' is not an accessible directory",
            folder_str
        )));
    }

    progress_cb(AlbumSyncProgress {
        folder_path: folder_str.clone(),
        album_name: trimmed_album.clone(),
        phase: "scanning".to_string(),
        scanned_files: 0,
        total_files: 0,
        matched_cached: 0,
        attached_count: 0,
        current_file: String::new(),
    });

    let scan_opts = crate::scanner::ScanOptions {
        recursive: include_subfolders,
        filter_unsupported_files: filter_unsupported,
        exclude_pattern: exclude_pattern.to_string(),
        folder_rules,
        ..Default::default()
    };
    let folder_owned = folder_path.to_path_buf();
    let scan_cancel = Arc::clone(cancel);
    let files = tokio::task::spawn_blocking(move || {
        crate::scanner::scan_media_files(&folder_owned, &scan_opts, scan_cancel)
    })
    .await
    .map_err(|e| AlbumError::Io(e.to_string()))?
    .map_err(AlbumError::Io)?;

    if cancel.load(Ordering::Relaxed) {
        return Ok(AlbumSyncResult {
            folder_path: folder_str,
            album_name: trimmed_album,
            resolved_album_key: String::new(),
            total_scanned: 0,
            matched_cached: 0,
            unmatched_not_uploaded: 0,
            attached_count: 0,
            cancelled: true,
            missing_on_remote: false,
        });
    }

    sync_files_to_album(
        api,
        registry,
        hash_cache,
        account_email,
        &folder_str,
        &files,
        &trimmed_album,
        cancel,
        progress_cb,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockAlbumApi {
        created: Mutex<Vec<(String, Vec<String>)>>,
        added: Mutex<Vec<(String, Vec<String>)>>,
        deleted_keys: Mutex<Vec<String>>,
    }

    #[async_trait::async_trait]
    impl AlbumApi for MockAlbumApi {
        async fn create_album(&self, album_name: &str, media_keys: &[String]) -> Result<String, AlbumError> {
            let key = format!("AF1Qip_{}", album_name);
            self.created.lock().unwrap().push((album_name.to_string(), media_keys.to_vec()));
            Ok(key)
        }

        async fn add_media_to_album(&self, album_media_key: &str, media_keys: &[String]) -> Result<(), AlbumError> {
            if self.deleted_keys.lock().unwrap().contains(&album_media_key.to_string()) {
                return Err(AlbumError::NotFound(album_media_key.to_string()));
            }
            self.added.lock().unwrap().push((album_media_key.to_string(), media_keys.to_vec()));
            Ok(())
        }
    }

    #[test]
    fn test_parse_album_link() {
        assert_eq!(
            parse_album_link("AF1QipM47samplekey123").unwrap(),
            "AF1QipM47samplekey123"
        );
        assert_eq!(
            parse_album_link("https://photos.google.com/album/AF1QipP_sample123?authuser=0").unwrap(),
            "AF1QipP_sample123"
        );
        assert!(parse_album_link("https://photos.google.com/u/0/").is_err());
    }

    #[tokio::test]
    async fn test_album_manager_create_and_dedup() {
        let api = Arc::new(MockAlbumApi {
            created: Mutex::new(Vec::new()),
            added: Mutex::new(Vec::new()),
            deleted_keys: Mutex::new(Vec::new()),
        });
        let reg = AlbumRegistry::in_memory();
        let mgr = AlbumManager::new(api.clone(), "test@example.com", reg);

        let keys = vec!["key1".to_string(), "key2".to_string()];
        let album_keys = mgr.add_to_album(&keys, "Vacation 2026").await.unwrap();

        assert_eq!(album_keys.len(), 1);
        let first_key = &album_keys[0];
        assert_eq!(first_key, "AF1Qip_Vacation 2026");

        // Second call with same name should REUSE existing album without creating duplicate
        let more_keys = vec!["key3".to_string()];
        let album_keys_2 = mgr.add_to_album(&more_keys, "Vacation 2026").await.unwrap();
        assert_eq!(album_keys_2[0], *first_key);

        assert_eq!(api.created.lock().unwrap().len(), 1);
        assert_eq!(api.added.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn test_album_manager_recreates_if_not_found() {
        let api = Arc::new(MockAlbumApi {
            created: Mutex::new(Vec::new()),
            added: Mutex::new(Vec::new()),
            deleted_keys: Mutex::new(vec!["AF1Qip_Vacation".to_string()]),
        });
        let reg = AlbumRegistry::in_memory();
        reg.set("test@example.com", "Vacation", "AF1Qip_Vacation").unwrap();

        let mgr = AlbumManager::new(api.clone(), "test@example.com", reg);
        let keys = vec!["key1".to_string()];

        // When existing key is 404/deleted, it deletes from registry and creates once
        let album_keys = mgr.add_to_album(&keys, "Vacation").await.unwrap();
        assert_eq!(album_keys[0], "AF1Qip_Vacation");
        assert_eq!(api.created.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn test_album_registry_concurrent_saves_do_not_collide() {
        let dir = tempfile::tempdir().unwrap();
        let reg_path = dir.path().join("album_registry.json");
        let reg = AlbumRegistry::new(reg_path.clone()).unwrap();

        let mut handles = Vec::new();
        for i in 0..16 {
            let r = reg.clone();
            handles.push(tokio::spawn(async move {
                r.set(
                    "user@example.com",
                    &format!("Album {}", i),
                    &format!("AF1Qip_key_{}", i),
                )
            }));
        }
        for h in handles {
            h.await.unwrap().unwrap();
        }

        let reloaded = AlbumRegistry::new(reg_path).unwrap();
        for i in 0..16 {
            let entry = reloaded.get("user@example.com", &format!("Album {}", i)).unwrap();
            assert_eq!(entry.album_key, format!("AF1Qip_key_{}", i));
        }
    }

    #[test]
    fn test_album_registry_nickname_replaces_stale_preserves_casing_and_clears() {
        let reg = AlbumRegistry::in_memory();
        reg.set_nickname("user@example.com", "AF1Qip_123", "Old Name").unwrap();
        assert_eq!(
            reg.find_name_by_key("user@example.com", "AF1Qip_123").as_deref(),
            Some("Old Name")
        );

        reg.set_nickname("user@example.com", "AF1Qip_123", "Summer Trip 2026").unwrap();
        assert_eq!(
            reg.find_name_by_key("user@example.com", "AF1Qip_123").as_deref(),
            Some("Summer Trip 2026")
        );
        let all = reg.get_all_nicknames("user@example.com");
        assert_eq!(all.len(), 1);
        assert_eq!(all.get("AF1Qip_123").map(String::as_str), Some("Summer Trip 2026"));

        reg.set_nickname("user@example.com", "AF1Qip_123", "").unwrap();
        assert!(reg.find_name_by_key("user@example.com", "AF1Qip_123").is_none());
        assert!(reg.get_all_nicknames("user@example.com").is_empty());
    }

    #[test]
    fn test_album_registry_backward_compat_deserialization() {
        let dir = tempfile::tempdir().unwrap();
        let reg_path = dir.path().join("albums.json");
        let legacy_json = r#"{
            "alice@example.com": {
                "vacation": {
                    "album_key": "AF1Qip_legacy_vac",
                    "created_at": 1700000000,
                    "display_name": "Vacation"
                }
            }
        }"#;
        fs::write(&reg_path, legacy_json).unwrap();

        let reg = AlbumRegistry::new(reg_path).unwrap();
        let listed = reg.list_tracked(Some("Alice@Example.com"));
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "Vacation");
        assert_eq!(listed[0].album_key, "AF1Qip_legacy_vac");
        assert_eq!(listed[0].created_at, 1700000000);
        assert_eq!(listed[0].last_used_at, 0);
        assert!(!listed[0].missing_on_remote);
    }

    #[test]
    fn test_album_registry_account_isolation_missing_relink_and_remove() {
        let reg = AlbumRegistry::in_memory();
        let alice_trip = reg.upsert_tracked("Alice@Example.com", "Road Trip", "AF1Qip_alice_1").unwrap();
        let _bob_trip = reg.upsert_tracked("bob@example.com", "Road Trip", "AF1Qip_bob_1").unwrap();

        assert_eq!(alice_trip.account_email, "alice@example.com");
        assert_eq!(reg.list_tracked(Some("alice@example.com")).len(), 1);
        assert_eq!(reg.list_tracked(Some("bob@example.com")).len(), 1);
        assert_eq!(reg.list_tracked(None).len(), 2);

        // mark_missing on Alice must NOT affect Bob
        assert!(reg.mark_missing("alice@example.com", "AF1Qip_alice_1").unwrap());
        let alice_list = reg.list_tracked(Some("alice@example.com"));
        let bob_list = reg.list_tracked(Some("bob@example.com"));
        assert!(alice_list[0].missing_on_remote);
        assert!(!bob_list[0].missing_on_remote);

        // mark_missing with untracked direct AF1Qip link/key inserts missing entry
        assert!(reg
            .mark_missing(
                "alice@example.com",
                "https://photos.google.com/album/AF1Qip_untracked99?authuser=0"
            )
            .unwrap());
        let alice_list2 = reg.list_tracked(Some("alice@example.com"));
        assert_eq!(alice_list2.len(), 2);
        assert!(alice_list2.iter().all(|a| a.missing_on_remote));

        // relink clears missing_on_remote and preserves nickname when None/empty
        let relinked = reg
            .relink(
                "alice@example.com",
                "Road Trip",
                "https://photos.google.com/album/AF1Qip_alice_new?usp=sharing",
                None,
            )
            .unwrap();
        assert_eq!(relinked.name, "Road Trip");
        assert_eq!(relinked.album_key, "AF1Qip_alice_new");
        assert!(!relinked.missing_on_remote);

        // remove_by_key_or_name is strictly isolated per account
        assert!(reg.remove_by_key_or_name("alice@example.com", "AF1Qip_alice_new").unwrap());
        assert!(!reg.remove_by_key_or_name("bob@example.com", "AF1Qip_alice_new").unwrap());
        assert_eq!(reg.list_tracked(Some("bob@example.com")).len(), 1);
    }

    #[tokio::test]
    async fn test_sync_folder_to_album_matches_only_active_account_and_attaches() {
        let dir = tempfile::tempdir().unwrap();
        let p1 = dir.path().join("img1.jpg");
        let p2 = dir.path().join("img2.jpg");
        let p3 = dir.path().join("img3.jpg");
        fs::write(&p1, b"photo one bytes").unwrap();
        fs::write(&p2, b"photo two bytes").unwrap();
        fs::write(&p3, b"photo three not uploaded").unwrap();

        let (_, h1) = crate::dedup::calculate_file_sha1(&p1).unwrap();
        let (_, h2) = crate::dedup::calculate_file_sha1(&p2).unwrap();
        let (_, h3) = crate::dedup::calculate_file_sha1(&p3).unwrap();

        let cache = crate::dedup::HashCache::in_memory().unwrap();
        // p1 cached for Alice
        cache.put("alice@example.com", &h1, "media_alice_1", fs::metadata(&p1).unwrap().len() as i64, 1).unwrap();
        // p2 cached for Alice AND Bob (must only pick Alice's key, and p3 cached only for Bob must be ignored!)
        cache.put("alice@example.com", &h2, "media_alice_2", fs::metadata(&p2).unwrap().len() as i64, 1).unwrap();
        cache.put("bob@example.com", &h2, "media_bob_2", fs::metadata(&p2).unwrap().len() as i64, 1).unwrap();
        cache.put("bob@example.com", &h3, "media_bob_3", fs::metadata(&p3).unwrap().len() as i64, 1).unwrap();

        let api = Arc::new(MockAlbumApi {
            created: Mutex::new(Vec::new()),
            added: Mutex::new(Vec::new()),
            deleted_keys: Mutex::new(Vec::new()),
        });
        let reg = AlbumRegistry::in_memory();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut events = Vec::new();

        let res = sync_folder_to_album(
            api.clone(),
            &reg,
            &cache,
            "alice@example.com",
            dir.path(),
            "Synced Memories",
            false,
            true,
            "",
            &cancel,
            |ev| events.push(ev),
        )
        .await
        .unwrap();

        assert!(!res.cancelled);
        assert!(!res.missing_on_remote);
        assert_eq!(res.total_scanned, 3);
        assert_eq!(res.matched_cached, 2);
        assert_eq!(res.unmatched_not_uploaded, 1);
        assert_eq!(res.attached_count, 2);
        assert_eq!(res.resolved_album_key, "AF1Qip_Synced Memories");

        let created = api.created.lock().unwrap();
        assert_eq!(created.len(), 1);
        assert_eq!(created[0].0, "Synced Memories");
        assert_eq!(created[0].1.len(), 2);
        assert!(created[0].1.contains(&"media_alice_1".to_string()));
        assert!(created[0].1.contains(&"media_alice_2".to_string()));
        assert!(!created[0].1.contains(&"media_bob_3".to_string()));
        assert!(!events.is_empty());
    }

    #[tokio::test]
    async fn test_sync_folder_to_album_404_marks_missing_and_preserves_hash_cache() {
        let dir = tempfile::tempdir().unwrap();
        let p1 = dir.path().join("img1.jpg");
        fs::write(&p1, b"cached photo bytes").unwrap();
        let (_, h1) = crate::dedup::calculate_file_sha1(&p1).unwrap();
        let size1 = fs::metadata(&p1).unwrap().len() as i64;

        let cache = crate::dedup::HashCache::in_memory().unwrap();
        cache.put("alice@example.com", &h1, "media_alice_1", size1, 1).unwrap();

        let api = Arc::new(MockAlbumApi {
            created: Mutex::new(Vec::new()),
            added: Mutex::new(Vec::new()),
            deleted_keys: Mutex::new(vec!["AF1Qip_deleted_album".to_string()]),
        });
        let reg = AlbumRegistry::in_memory();
        reg.upsert_tracked("alice@example.com", "Old Trip", "AF1Qip_deleted_album").unwrap();

        let cancel = Arc::new(AtomicBool::new(false));
        let res = sync_folder_to_album(
            api.clone(),
            &reg,
            &cache,
            "alice@example.com",
            dir.path(),
            "Old Trip",
            false,
            true,
            "",
            &cancel,
            |_| {},
        )
        .await
        .unwrap();

        assert!(res.missing_on_remote);
        assert!(!res.cancelled);
        assert_eq!(res.attached_count, 0);
        assert_eq!(res.matched_cached, 1);
        // Must NEVER silently recreate a missing tracked album
        assert!(api.created.lock().unwrap().is_empty());
        // Registry marks missing_on_remote = true
        let tracked = reg.list_tracked(Some("alice@example.com"));
        assert_eq!(tracked.len(), 1);
        assert!(tracked[0].missing_on_remote);
        // HashCache remains completely intact
        assert_eq!(
            cache.get("alice@example.com", &h1, size1).unwrap().as_deref(),
            Some("media_alice_1")
        );
    }

    #[tokio::test]
    async fn test_sync_folder_to_album_respects_cancellation() {
        let dir = tempfile::tempdir().unwrap();
        let p1 = dir.path().join("img1.jpg");
        fs::write(&p1, b"photo bytes").unwrap();
        let (_, h1) = crate::dedup::calculate_file_sha1(&p1).unwrap();
        let cache = crate::dedup::HashCache::in_memory().unwrap();
        cache.put("alice@example.com", &h1, "media_alice_1", fs::metadata(&p1).unwrap().len() as i64, 1).unwrap();

        let api = Arc::new(MockAlbumApi {
            created: Mutex::new(Vec::new()),
            added: Mutex::new(Vec::new()),
            deleted_keys: Mutex::new(Vec::new()),
        });
        let reg = AlbumRegistry::in_memory();
        let cancel = Arc::new(AtomicBool::new(true));

        let res = sync_folder_to_album(
            api.clone(),
            &reg,
            &cache,
            "alice@example.com",
            dir.path(),
            "Cancelled Album",
            false,
            true,
            "",
            &cancel,
            |_| {},
        )
        .await
        .unwrap();

        assert!(res.cancelled);
        assert_eq!(res.attached_count, 0);
        assert!(api.created.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_sync_folder_to_album_with_rules_filters_include_and_exclude() {
        let dir = tempfile::tempdir().unwrap();
        let keep = dir.path().join("keep.jpg");
        let skip_png = dir.path().join("skip.png");
        let skip_secret = dir.path().join("secret.jpg");
        let skip_mp4 = dir.path().join("clip.mp4");
        fs::write(&keep, b"keep bytes").unwrap();
        fs::write(&skip_png, b"png bytes").unwrap();
        fs::write(&skip_secret, b"secret bytes").unwrap();
        fs::write(&skip_mp4, b"mp4 bytes").unwrap();

        let cache = crate::dedup::HashCache::in_memory().unwrap();
        for (p, key) in [
            (&keep, "media_keep"),
            (&skip_png, "media_png"),
            (&skip_secret, "media_secret"),
            (&skip_mp4, "media_mp4"),
        ] {
            let (_, hash) = crate::dedup::calculate_file_sha1(p).unwrap();
            let size = fs::metadata(p).unwrap().len() as i64;
            cache
                .put("alice@example.com", &hash, key, size, 1)
                .unwrap();
        }

        let api = Arc::new(MockAlbumApi {
            created: Mutex::new(Vec::new()),
            added: Mutex::new(Vec::new()),
            deleted_keys: Mutex::new(Vec::new()),
        });
        let reg = AlbumRegistry::in_memory();
        let cancel = Arc::new(AtomicBool::new(false));
        let rules = crate::scanner::FolderFilterRules {
            include_extensions: vec![".JPG".to_string()],
            exclude_patterns: vec!["secret.*".to_string()],
            ..Default::default()
        };

        let res = sync_folder_to_album_with_rules(
            api.clone(),
            &reg,
            &cache,
            "alice@example.com",
            dir.path(),
            "Filtered Album",
            false,
            true,
            "",
            Some(rules),
            &cancel,
            |_| {},
        )
        .await
        .unwrap();

        assert_eq!(res.total_scanned, 1);
        assert_eq!(res.matched_cached, 1);
        assert_eq!(res.attached_count, 1);
        let created = api.created.lock().unwrap();
        assert_eq!(created.len(), 1);
        assert_eq!(created[0].1, vec!["media_keep".to_string()]);
    }

    #[tokio::test]
    async fn test_add_to_album_by_name_never_treats_input_as_key_or_link() {
        let api = Arc::new(MockAlbumApi {
            created: Mutex::new(Vec::new()),
            added: Mutex::new(Vec::new()),
            deleted_keys: Mutex::new(Vec::new()),
        });
        let reg = AlbumRegistry::in_memory();
        let mgr = AlbumManager::new(api.clone(), "alice@example.com", reg);

        for tricky_title in [
            "AF1QipN_looks_like_a_real_album_key_1234567890",
            "https://photos.app.goo.gl/AbCdEfGhIjKlMnOp",
        ] {
            let created_key = mgr
                .add_to_album_by_name(tricky_title, vec!["mk1".to_string()])
                .await
                .unwrap();
            assert!(!created_key.is_empty());
        }

        assert!(
            api.added.lock().unwrap().is_empty(),
            "add_to_album_by_name must never call add_media_to_album on a raw key or link"
        );
        let created = api.created.lock().unwrap();
        assert_eq!(created.len(), 2);
        assert_eq!(created[0].0, "AF1QipN_looks_like_a_real_album_key_1234567890");
        assert_eq!(created[1].0, "https://photos.app.goo.gl/AbCdEfGhIjKlMnOp");
    }
}
