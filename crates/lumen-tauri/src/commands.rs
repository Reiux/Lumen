//! Tauri commands implementing all Bridge functions

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, Window};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;

use lumen_core::album::{
    parse_album_link, sync_folder_to_album_with_rules as core_sync_folder_to_album_with_rules,
    AlbumRegistry, AlbumSyncResult, TrackedAlbum,
};
use lumen_core::api::{Api, ApiOptions};
use lumen_core::auth::{
    build_google_photos_credential, exchange_embedded_setup_token, generate_android_id,
    looks_like_auth_string, normalize_oauth_token, TokenManager, EMBEDDED_SETUP_AUTH_ENDPOINT,
};
use lumen_core::config::{
    normalize_include_extensions, path_starts_with as core_path_starts_with,
    paths_equal as core_paths_equal, sort_watched_folder_configs_by_specificity,
    strip_windows_verbatim_prefix, validate_folder_rules, ConfigManager, MediaFilter,
    TimestampSource,
};
use lumen_core::dedup::{HashCache, HashCacheSearchResult};
use lumen_core::diagnostics::{DiagnosticsOptions, DiagnosticsReport};
use lumen_core::history::{
    now_epoch_ms, BackupHistory, FinishBackupRun, HistoryQuery, NewBackupItem, NewBackupRun,
};
use lumen_core::livephoto::{classify_upload_work, LivePhotoClassificationOptions};
use lumen_core::net::{create_http_client, validate_proxy_url};
use lumen_core::reclaim::{FreeUpSpaceResult, ReclaimableSpaceScan};
use lumen_core::scanner::{
    scan_directories_incremental, validate_exclude_pattern, FolderFilterRules, ScanOptions,
};
use lumen_core::updater::{
    apply_verified_update, UpdateChecker, VerifiedUpdateArtifact, DEFAULT_RELEASES_URL,
};
use lumen_core::upload::{UploadEngine, UploadEvent, UploadOptions};

use crate::cdp;
use crate::models::*;

#[derive(Clone, Debug)]
pub struct PendingUploadBatch {
    pub files: Vec<String>,
    pub is_watched: bool,
    pub notify_watch_detected: bool,
    pub dry_run_override: Option<bool>,
    pub recursive_override: Option<bool>,
    pub source: &'static str,
    pub account_override: Option<String>,
    pub allow_disabled_watched_folder: bool,
}

#[derive(Clone)]
pub struct AppState {
    pub config_manager: Arc<ConfigManager>,
    pub hash_cache: Option<HashCache>,
    pub backup_history: Option<BackupHistory>,
    pub album_registry: AlbumRegistry,
    pub upload_engine: Arc<UploadEngine>,
    pub logs: Arc<std::sync::RwLock<Vec<LogEntry>>>,
    pub upload_cancel: Arc<AtomicBool>,
    pub upload_pause: Arc<AtomicBool>,
    pub scan_cancel: Arc<AtomicBool>,
    pub review_scan_cancel: Arc<AtomicBool>,
    pub is_uploading: Arc<AtomicBool>,
    pub active_upload_accounts: Arc<std::sync::RwLock<std::collections::HashSet<String>>>,
    pub account_blocked: Arc<std::sync::RwLock<std::collections::HashMap<String, AccountBlockedEvent>>>,
    pub pending_watch_files: Arc<std::sync::Mutex<Vec<PendingUploadBatch>>>,
    pub pending_launch_files: Arc<std::sync::Mutex<Vec<String>>>,
    pub external_files_listener_ready: Arc<AtomicBool>,
    pub watcher: Arc<tokio::sync::Mutex<Option<lumen_core::watcher::FolderWatcher>>>,
    pub inotify_error: Arc<std::sync::RwLock<String>>,
    pub tray_available: Arc<AtomicBool>,
    pub initial_show_done: Arc<AtomicBool>,
    pub start_minimized: Arc<AtomicBool>,
    pub update_checker: Arc<std::sync::Mutex<(String, UpdateChecker)>>,
    pub album_sync_cancel: Arc<AtomicBool>,
    pub is_album_syncing: Arc<AtomicBool>,
    pub update_download_cancel: Arc<AtomicBool>,
    pub is_update_downloading: Arc<AtomicBool>,
    pub is_update_installing: Arc<AtomicBool>,
    pub verified_update: Arc<std::sync::Mutex<Option<VerifiedUpdateArtifact>>>,
    pub run_seq: Arc<std::sync::atomic::AtomicU64>,
    pub log_seq: Arc<std::sync::atomic::AtomicU64>,
}

struct AtomicFlagResetGuard(Arc<AtomicBool>);
impl Drop for AtomicFlagResetGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

struct ActiveUploadAccountsGuard(Arc<std::sync::RwLock<std::collections::HashSet<String>>>);
impl Drop for ActiveUploadAccountsGuard {
    fn drop(&mut self) {
        self.0.write().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

pub(crate) fn media_filter_to_string(filter: MediaFilter) -> String {
    match filter {
        MediaFilter::All => "all".to_string(),
        MediaFilter::PhotosOnly => "photos_only".to_string(),
        MediaFilter::VideosOnly => "videos_only".to_string(),
        MediaFilter::SkipRaw => "skip_raw".to_string(),
    }
}

pub(crate) fn parse_media_filter(raw: &str) -> Result<MediaFilter, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "all" => Ok(MediaFilter::All),
        "photos_only" => Ok(MediaFilter::PhotosOnly),
        "videos_only" => Ok(MediaFilter::VideosOnly),
        "skip_raw" => Ok(MediaFilter::SkipRaw),
        other => Err(format!(
            "Invalid media filter '{}'. Expected one of: all, photos_only, videos_only, skip_raw",
            other
        )),
    }
}

pub(crate) fn timestamp_source_to_string(source: TimestampSource) -> String {
    match source {
        TimestampSource::AutoMetadata => "auto_metadata".to_string(),
        TimestampSource::FilenameOnly => "filename_only".to_string(),
        TimestampSource::FileMtime => "file_mtime".to_string(),
    }
}

pub(crate) fn parse_timestamp_source(raw: &str) -> Result<TimestampSource, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "auto_metadata" => Ok(TimestampSource::AutoMetadata),
        "filename_only" => Ok(TimestampSource::FilenameOnly),
        "file_mtime" => Ok(TimestampSource::FileMtime),
        other => Err(format!(
            "Invalid timestamp source '{}'. Expected one of: auto_metadata, filename_only, file_mtime",
            other
        )),
    }
}

pub(crate) fn core_watched_folder_to_model(
    c: &lumen_core::config::WatchedFolderConfig,
) -> WatchedFolderConfig {
    WatchedFolderConfig {
        path: c.path.clone(),
        account_email: c.account_email.clone(),
        enabled: c.enabled,
        include_subfolders: c.include_subfolders,
        album_mode: c.album_mode.clone(),
        album_name_or_key: c.album_name_or_key.clone(),
        media_filter: media_filter_to_string(c.media_filter),
        include_extensions: c.include_extensions.clone(),
        exclude_patterns: c.exclude_patterns.clone(),
        min_file_size_bytes: c.min_file_size_bytes,
        max_file_size_bytes: c.max_file_size_bytes,
        delete_after_backup: c.delete_after_backup,
    }
}

pub(crate) fn model_watched_folder_to_core(
    c: &WatchedFolderConfig,
) -> Result<lumen_core::config::WatchedFolderConfig, String> {
    Ok(lumen_core::config::WatchedFolderConfig {
        path: c.path.clone(),
        account_email: c.account_email.clone(),
        enabled: c.enabled,
        include_subfolders: c.include_subfolders,
        album_mode: c.album_mode.clone(),
        album_name_or_key: c.album_name_or_key.clone(),
        media_filter: parse_media_filter(&c.media_filter)?,
        include_extensions: c.include_extensions.clone(),
        exclude_patterns: c.exclude_patterns.clone(),
        min_file_size_bytes: c.min_file_size_bytes,
        max_file_size_bytes: c.max_file_size_bytes,
        delete_after_backup: c.delete_after_backup,
    })
}

pub fn build_watcher_folders_with_rules(
    cfg: &lumen_core::config::Config,
) -> std::collections::HashMap<PathBuf, (bool, FolderFilterRules)> {
    let mut folders = std::collections::HashMap::new();
    if cfg.preferences.watch_folders_enabled {
        for c in &cfg.preferences.watched_folder_configs {
            if c.enabled {
                folders.insert(
                    PathBuf::from(&c.path),
                    (c.include_subfolders, FolderFilterRules::from(c)),
                );
            }
        }
    }
    folders
}

pub fn sync_folder_watcher(state: &AppState) {
    let config_manager = state.config_manager.clone();
    let watcher_arc = state.watcher.clone();
    let inotify_error = state.inotify_error.clone();
    tauri::async_runtime::spawn(async move {
        let mut lock = watcher_arc.lock().await;
        if let Some(ref mut w) = *lock {
            let cfg = config_manager.get_config();
            let folders = build_watcher_folders_with_rules(&cfg);
            let filter_unsupported = !cfg.preferences.disable_unsupported_files_filter;
            let exclude_pattern = cfg.preferences.exclude_pattern.clone();
            w.set_filter_options(filter_unsupported, exclude_pattern);
            match w.set_folders_with_rules(folders) {
                Ok(()) => {
                    *inotify_error.write().unwrap_or_else(|e| e.into_inner()) = String::new();
                }
                Err(e) => {
                    tracing::warn!("Folder watcher sync error: {}", e);
                    *inotify_error.write().unwrap_or_else(|e| e.into_inner()) = e;
                }
            }
        }
    });
}

// -------------------------------------------------------------
// Preferences & Config Commands
// -------------------------------------------------------------

#[tauri::command]
pub fn get_settings(state: tauri::State<AppState>) -> Preferences {
    let cfg = state.config_manager.get_config();
    let effective_ts = cfg.preferences.effective_timestamp_source();
    Preferences {
        proxy: cfg.preferences.proxy,
        use_quota: cfg.preferences.use_quota,
        saver: cfg.preferences.saver,
        recursive: cfg.preferences.recursive,
        force_upload: cfg.preferences.force_upload,
        pair_live_photos: cfg.preferences.pair_live_photos,
        skip_incomplete_live_photos: cfg.preferences.skip_incomplete_live_photos,
        update_existing_photos_to_live: cfg.preferences.update_existing_photos_to_live,
        upload_threads: cfg.preferences.upload_threads as u32,
        delete_from_host: cfg.preferences.delete_from_host,
        disable_unsupported_files_filter: cfg.preferences.disable_unsupported_files_filter,
        set_date_from_filename: cfg.preferences.set_date_from_filename,
        exclude_pattern: cfg.preferences.exclude_pattern,
        minimize_to_tray: cfg.preferences.minimize_to_tray,
        launch_on_startup: is_launch_on_startup_active(),
        launch_on_startup_minimized: cfg.preferences.launch_on_startup_minimized,
        notify_on_complete: cfg.preferences.notify_on_complete,
        use_local_hash_cache: cfg.preferences.use_local_hash_cache,
        upload_speed_limit_kbps: cfg.preferences.upload_speed_limit_kbps,
        watch_folders_enabled: cfg.preferences.watch_folders_enabled,
        watched_folders: cfg.preferences.watched_folders,
        watched_folder_configs: cfg
            .preferences
            .watched_folder_configs
            .iter()
            .map(core_watched_folder_to_model)
            .collect(),
        recent_albums: cfg.preferences.recent_albums,
        auto_check_updates: cfg.preferences.auto_check_updates,
        auto_update_interval_hours: cfg.preferences.auto_update_interval_hours.clamp(1, 168),
        last_update_check: cfg.preferences.last_update_check,
        last_seen_version: cfg.preferences.last_seen_version,
        schedule_enabled: cfg.preferences.schedule_enabled,
        schedule_start_hour: cfg.preferences.schedule_start_hour,
        schedule_end_hour: cfg.preferences.schedule_end_hour,
        pause_on_battery: cfg.preferences.pause_on_battery,
        dry_run: cfg.preferences.dry_run,
        locale: cfg.preferences.locale,
        onboarding_completed: cfg.preferences.onboarding_completed,
        timestamp_source: timestamp_source_to_string(effective_ts),
        trash_on_delete: cfg.preferences.trash_on_delete,
        album_name: cfg.preferences.album_name,
        album_auto_mode: cfg.preferences.album_auto_mode,
    }
}

#[tauri::command]
pub fn get_accounts(state: tauri::State<AppState>) -> AccountsState {
    let cfg = state.config_manager.get_config();
    let mut accounts = Vec::new();
    for cred in &cfg.account.credentials {
        if let Some((_, email)) = url::form_urlencoded::parse(cred.as_bytes()).find(|(k, _)| k == "Email") {
            let email_str = email.into_owned();
            if !accounts
                .iter()
                .any(|a: &AccountSummary| a.email.eq_ignore_ascii_case(&email_str))
            {
                accounts.push(AccountSummary {
                    email: email_str,
                    needs_token_binding: credential_needs_token_binding(cred.clone()),
                });
            }
        }
    }

    // Safety net: If selected account is configured and not yet in accounts list, include it
    if !cfg.account.selected.trim().is_empty()
        && !accounts.iter().any(|a| a.email.eq_ignore_ascii_case(&cfg.account.selected))
    {
        accounts.push(AccountSummary {
            email: cfg.account.selected.clone(),
            needs_token_binding: false,
        });
    }

    AccountsState {
        accounts,
        selected: cfg.account.selected,
    }
}

#[tauri::command]
pub fn set_selected(email: String, app: AppHandle, state: tauri::State<AppState>) -> Result<(), String> {
    let res = state.config_manager.update(|cfg| {
        cfg.account.selected = email;
    });
    if res.is_ok() {
        crate::tray::refresh_tray_state(&app);
    }
    res
}

#[tauri::command]
pub fn set_upload_threads(upload_threads: u32, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.upload_threads = upload_threads as usize;
    })
}

#[tauri::command]
pub fn set_saver(saver: bool, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.saver = saver;
        if saver {
            cfg.preferences.use_quota = false;
        }
    })
}

#[tauri::command]
pub fn set_use_quota(use_quota: bool, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.use_quota = use_quota;
        if use_quota {
            cfg.preferences.saver = false;
        }
    })
}

#[tauri::command]
pub fn set_pair_live_photos(pair_live_photos: bool, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.pair_live_photos = pair_live_photos;
    })
}

#[tauri::command]
pub fn set_skip_incomplete_live_photos(
    skip_incomplete_live_photos: bool,
    state: tauri::State<AppState>,
) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.skip_incomplete_live_photos = skip_incomplete_live_photos;
    })
}

#[tauri::command]
pub fn set_update_existing_photos_to_live(
    update_existing_photos_to_live: bool,
    state: tauri::State<AppState>,
) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.update_existing_photos_to_live = update_existing_photos_to_live;
    })
}

#[tauri::command]
pub fn set_delete_from_host(delete_from_host: bool, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.delete_from_host = delete_from_host;
    })
}

#[tauri::command]
pub fn set_trash_on_delete(enabled: bool, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.trash_on_delete = enabled;
    })
}

#[tauri::command]
pub fn get_trash_on_delete(state: tauri::State<AppState>) -> bool {
    state.config_manager.get_config().preferences.trash_on_delete
}

#[tauri::command]
pub fn set_disable_unsupported_files_filter(
    disable_unsupported_files_filter: bool,
    state: tauri::State<AppState>,
) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.disable_unsupported_files_filter = disable_unsupported_files_filter;
    })?;
    sync_folder_watcher(&state);
    Ok(())
}

#[tauri::command]
pub fn set_set_date_from_filename(v: bool, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.set_date_from_filename = v;
        if v {
            cfg.preferences.timestamp_source = TimestampSource::FilenameOnly;
        } else if cfg.preferences.timestamp_source == TimestampSource::FilenameOnly {
            cfg.preferences.timestamp_source = TimestampSource::AutoMetadata;
        }
    })
}

#[tauri::command]
pub fn set_onboarding_completed(
    completed: bool,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.onboarding_completed = completed;
    })
}

#[tauri::command]
pub fn set_timestamp_source(
    source: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let parsed = parse_timestamp_source(&source)?;
    state.config_manager.update(|cfg| {
        cfg.preferences.timestamp_source = parsed;
        cfg.preferences.set_date_from_filename = parsed == TimestampSource::FilenameOnly;
    })
}

#[tauri::command]
pub fn set_exclude_pattern(pattern: String, state: tauri::State<AppState>) -> Result<(), String> {
    let trimmed = pattern.trim();
    validate_exclude_pattern(trimmed)?;
    state.config_manager.update(|cfg| {
        cfg.preferences.exclude_pattern = trimmed.to_string();
    })?;
    sync_folder_watcher(&state);
    Ok(())
}

#[tauri::command]
pub fn get_exclude_pattern(state: tauri::State<AppState>) -> String {
    state.config_manager.get_config().preferences.exclude_pattern
}

#[tauri::command]
pub fn set_minimize_to_tray(v: bool, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.minimize_to_tray = v;
    })
}

#[cfg(target_os = "macos")]
fn escape_xml_entity(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

const STARTUP_APP_NAME: &str = if cfg!(debug_assertions) {
    "Lumen Dev"
} else {
    "Lumen"
};
#[cfg(target_os = "macos")]
const LAUNCH_AGENT_LABEL: &str = if cfg!(debug_assertions) {
    "com.reiux.lumen.dev"
} else {
    "com.reiux.lumen"
};
#[cfg(target_os = "linux")]
const AUTOSTART_DESKTOP_FILENAME: &str = if cfg!(debug_assertions) {
    "lumen-dev.desktop"
} else {
    "lumen.desktop"
};

fn is_launch_on_startup_active() -> bool {
    #[cfg(windows)]
    {
        use winreg::enums::*;
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if let Ok(key) = hkcu.open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Run") {
            if key.get_value::<String, _>(STARTUP_APP_NAME).is_ok() {
                return true;
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            let plist = std::path::PathBuf::from(home)
                .join("Library")
                .join("LaunchAgents")
                .join(format!("{}.plist", LAUNCH_AGENT_LABEL));
            if plist.exists() {
                return true;
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        let xdg = std::env::var("XDG_CONFIG_HOME").ok();
        let home = std::env::var("HOME").ok();
        if let Ok((autostart_dir, _)) =
            resolve_linux_autostart_dir_from_env(xdg.as_deref(), home.as_deref())
        {
            let desktop_file = autostart_dir.join(AUTOSTART_DESKTOP_FILENAME);
            if desktop_file.exists() {
                return true;
            }
        }
    }
    false
}

#[tauri::command]
pub fn get_launch_on_startup(_state: tauri::State<AppState>) -> bool {
    is_launch_on_startup_active()
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn refuse_if_symlink(path: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            Err(format!("Refusing to overwrite symlink at {}", path.display()))
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!(
            "Failed to inspect path {} before writing: {}",
            path.display(),
            e
        )),
    }
}

#[cfg(target_os = "linux")]
fn resolve_linux_autostart_dir_from_env(
    xdg: Option<&str>,
    home: Option<&str>,
) -> Result<(PathBuf, Vec<PathBuf>), String> {
    if let Some(raw_xdg) = xdg.map(str::trim).filter(|s| !s.is_empty()) {
        let base = PathBuf::from(raw_xdg);
        if !base.is_absolute() {
            return Err(
                "XDG_CONFIG_HOME must be an absolute path; refusing to configure Linux autostart"
                    .to_string(),
            );
        }
        let autostart = base.join("autostart");
        return Ok((autostart.clone(), vec![base, autostart]));
    }
    if let Some(raw_home) = home.map(str::trim).filter(|s| !s.is_empty()) {
        let base = PathBuf::from(raw_home);
        if !base.is_absolute() {
            return Err(
                "HOME must be an absolute path; refusing to configure Linux autostart".to_string(),
            );
        }
        let config_dir = base.join(".config");
        let autostart = config_dir.join("autostart");
        return Ok((autostart.clone(), vec![base, config_dir, autostart]));
    }
    Err(
        "Neither XDG_CONFIG_HOME nor HOME is set to an absolute path; cannot configure Linux autostart"
            .to_string(),
    )
}

#[cfg(target_os = "linux")]
fn linux_o_nofollow() -> i32 {
    #[cfg(any(
        target_arch = "aarch64",
        target_arch = "arm",
        target_arch = "powerpc",
        target_arch = "powerpc64",
        target_arch = "m68k"
    ))]
    {
        0x8000
    }
    #[cfg(not(any(
        target_arch = "aarch64",
        target_arch = "arm",
        target_arch = "powerpc",
        target_arch = "powerpc64",
        target_arch = "m68k"
    )))]
    {
        0x20000
    }
}

#[cfg(target_os = "linux")]
fn current_euid() -> u32 {
    extern "C" {
        fn geteuid() -> u32;
    }
    unsafe { geteuid() }
}

#[cfg(target_os = "linux")]
fn verify_and_optionally_create_owned_dirs(
    dirs: &[PathBuf],
    create_missing: bool,
) -> Result<(), String> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let uid = current_euid();
    for dir in dirs {
        match std::fs::symlink_metadata(dir) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(format!(
                        "Refusing to use symlinked autostart ancestor directory {}",
                        dir.display()
                    ));
                }
                if !meta.is_dir() {
                    return Err(format!(
                        "Autostart ancestor path {} is not a directory",
                        dir.display()
                    ));
                }
                if meta.uid() != uid {
                    return Err(format!(
                        "Refusing to use autostart ancestor directory {} not owned by current user",
                        dir.display()
                    ));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if !create_missing {
                    return Ok(());
                }
                match std::fs::create_dir(dir) {
                    Ok(()) => {
                        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
                    }
                    Err(create_err) if create_err.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(create_err) => return Err(create_err.to_string()),
                }
                let meta = std::fs::symlink_metadata(dir).map_err(|err| err.to_string())?;
                if meta.file_type().is_symlink() || !meta.is_dir() || meta.uid() != uid {
                    return Err(format!(
                        "Refusing to use unsafe autostart directory {}",
                        dir.display()
                    ));
                }
            }
            Err(e) => {
                return Err(format!(
                    "Failed to inspect autostart directory {}: {}",
                    dir.display(),
                    e
                ));
            }
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn write_file_atomic_no_follow(path: &Path, content: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let parent = path
        .parent()
        .ok_or_else(|| format!("Target path {} has no parent directory", path.display()))?;
    refuse_if_symlink(path)?;

    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let pid = std::process::id();
    let mut created: Option<(PathBuf, std::fs::File)> = None;
    for _ in 0..32 {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".lumen-autostart-{}-{}.tmp", pid, seq));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(linux_o_nofollow())
            .open(&candidate)
        {
            Ok(file) => {
                created = Some((candidate, file));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    let (tmp_path, mut tmp_file) = created
        .ok_or_else(|| "Failed to allocate unique temporary autostart file".to_string())?;

    let write_res = (|| -> Result<(), String> {
        tmp_file.write_all(content).map_err(|e| e.to_string())?;
        tmp_file.sync_all().map_err(|e| e.to_string())?;
        drop(tmp_file);
        refuse_if_symlink(path)?;
        std::fs::rename(&tmp_path, path).map_err(|e| e.to_string())?;
        Ok(())
    })();

    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn apply_linux_autostart_entry(
    xdg: Option<&str>,
    home: Option<&str>,
    v: bool,
    minimized: bool,
    launch_path_override: Option<&Path>,
) -> Result<(), String> {
    let (autostart_dir, ancestor_dirs) = resolve_linux_autostart_dir_from_env(xdg, home)?;
    verify_and_optionally_create_owned_dirs(&ancestor_dirs, v)?;
    let desktop_file = autostart_dir.join(AUTOSTART_DESKTOP_FILENAME);
    refuse_if_symlink(&desktop_file)?;
    if v {
        let owned_launch_path;
        let launch_path = match launch_path_override {
            Some(p) => p,
            None => {
                owned_launch_path = resolve_linux_launch_path()?;
                &owned_launch_path
            }
        };
        let escaped_exe = launch_path
            .to_string_lossy()
            .chars()
            .filter(|c| !c.is_control())
            .fold(String::new(), |mut acc, c| {
                match c {
                    '\\' => acc.push_str("\\\\"),
                    '"' => acc.push_str("\\\""),
                    '$' => acc.push_str("\\$"),
                    '`' => acc.push_str("\\`"),
                    '%' => acc.push_str("%%"),
                    other => acc.push(other),
                }
                acc
            });
        let exec_line = if minimized {
            format!("\"{}\" --minimized", escaped_exe)
        } else {
            format!("\"{}\"", escaped_exe)
        };
        let desktop_entry = format!(
            "[Desktop Entry]\nType=Application\nName={}\nComment={} Google Photos Backup\nExec={}\nTerminal=false\nCategories=Utility;\n",
            STARTUP_APP_NAME, STARTUP_APP_NAME, exec_line
        );
        write_file_atomic_no_follow(&desktop_file, desktop_entry.as_bytes())?;
    } else {
        match std::fs::symlink_metadata(&desktop_file) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(format!(
                    "Refusing to remove symlink at {}",
                    desktop_file.display()
                ));
            }
            Ok(_) => std::fs::remove_file(&desktop_file).map_err(|e| e.to_string())?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn resolve_linux_launch_path() -> Result<PathBuf, String> {
    if let Some(appimage) = std::env::var("APPIMAGE")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        let p = PathBuf::from(&appimage);
        if p.is_absolute() && p.is_file() {
            return Ok(p);
        }
    }
    std::env::current_exe().map_err(|e| e.to_string())
}

fn apply_launch_on_startup_os(v: bool, minimized: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        use winreg::enums::*;
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (key, _) = hkcu
            .create_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Run")
            .map_err(|e| format!("Failed to open Run registry key: {}", e))?;
        if v {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let exe_str = if minimized {
                format!("\"{}\" --minimized", exe.to_string_lossy())
            } else {
                format!("\"{}\"", exe.to_string_lossy())
            };
            key.set_value(STARTUP_APP_NAME, &exe_str)
                .map_err(|e| format!("Failed to set startup registry entry: {}", e))?;
        } else {
            let _ = key.delete_value(STARTUP_APP_NAME);
        }
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                "HOME environment variable is not set; cannot configure macOS LaunchAgent".to_string()
            })?;
        let launch_agents = std::path::PathBuf::from(&home).join("Library").join("LaunchAgents");
        let plist_path = launch_agents.join(format!("{}.plist", LAUNCH_AGENT_LABEL));
        refuse_if_symlink(&plist_path)?;
        if v {
            std::fs::create_dir_all(&launch_agents).map_err(|e| e.to_string())?;
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let escaped_exe = escape_xml_entity(&exe.to_string_lossy());
            let args_xml = if minimized {
                format!(
                    "        <string>{}</string>\n        <string>--minimized</string>",
                    escaped_exe
                )
            } else {
                format!("        <string>{}</string>", escaped_exe)
            };
            let plist_content = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n    <key>Label</key>\n    <string>{}</string>\n    <key>ProgramArguments</key>\n    <array>\n{}\n    </array>\n    <key>RunAtLoad</key>\n    <true/>\n    <key>ProcessType</key>\n    <string>Interactive</string>\n</dict>\n</plist>",
                LAUNCH_AGENT_LABEL, args_xml
            );
            std::fs::write(&plist_path, plist_content).map_err(|e| e.to_string())?;
        } else if plist_path.exists() {
            std::fs::remove_file(&plist_path).map_err(|e| e.to_string())?;
        }
    }
    #[cfg(target_os = "linux")]
    {
        let xdg = std::env::var("XDG_CONFIG_HOME").ok();
        let home = std::env::var("HOME").ok();
        apply_linux_autostart_entry(xdg.as_deref(), home.as_deref(), v, minimized, None)?;
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = (v, minimized);
    }
    Ok(())
}

#[tauri::command]
pub fn set_launch_on_startup(v: bool, state: tauri::State<AppState>) -> Result<(), String> {
    let minimized = state.config_manager.get_config().preferences.launch_on_startup_minimized;
    apply_launch_on_startup_os(v, minimized)?;
    state.config_manager.update(|cfg| {
        cfg.preferences.launch_on_startup = v;
    })
}

#[tauri::command]
pub fn set_launch_on_startup_minimized(v: bool, state: tauri::State<AppState>) -> Result<(), String> {
    if is_launch_on_startup_active() {
        apply_launch_on_startup_os(true, v)?;
    }
    state.config_manager.update(|cfg| {
        cfg.preferences.launch_on_startup_minimized = v;
    })
}

#[tauri::command]
pub fn set_notify_on_complete(v: bool, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.notify_on_complete = v;
    })
}

#[tauri::command]
pub fn set_use_local_hash_cache(v: bool, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.use_local_hash_cache = v;
    })
}

#[tauri::command]
pub fn set_upload_speed_limit_kbps(v: u32, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.upload_speed_limit_kbps = v;
    })
}

#[tauri::command]
pub fn set_watch_folders_enabled(
    v: bool,
    app: AppHandle,
    state: tauri::State<AppState>,
) -> Result<(), String> {
    let res = state.config_manager.update(|cfg| {
        cfg.preferences.watch_folders_enabled = v;
    });
    if res.is_ok() {
        sync_folder_watcher(&state);
        crate::tray::refresh_tray_state(&app);
    }
    res
}

#[tauri::command]
pub fn set_proxy(proxy: String, state: tauri::State<AppState>) -> Result<(), String> {
    let trimmed = proxy.trim();
    validate_proxy_url(trimmed)?;
    state.config_manager.update(|cfg| {
        cfg.preferences.proxy = trimmed.to_string();
    })
}

#[tauri::command]
pub fn set_recursive(recursive: bool, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.recursive = recursive;
    })
}

#[tauri::command]
pub fn set_force_upload(force_upload: bool, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.force_upload = force_upload;
    })
}

#[tauri::command]
pub fn is_account_risk_acknowledged(_state: tauri::State<AppState>) -> bool {
    true
}

#[tauri::command]
pub fn set_account_risk_acknowledged(_acknowledged: bool, _state: tauri::State<AppState>) -> Result<(), String> {
    Ok(())
}

#[tauri::command]
pub fn set_schedule_enabled(v: bool, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.schedule_enabled = v;
    })
}

#[tauri::command]
pub fn set_schedule_hours(start: u8, end: u8, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.schedule_start_hour = start;
        cfg.preferences.schedule_end_hour = end;
    })
}

#[tauri::command]
pub fn has_battery() -> bool {
    lumen_core::safety::has_battery()
}

#[tauri::command]
pub fn set_pause_on_battery(v: bool, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.pause_on_battery = v;
    })
}

#[tauri::command]
pub fn set_locale(locale: String, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.locale = locale;
    })
}

// -------------------------------------------------------------
// Album Management
// -------------------------------------------------------------

#[tauri::command]
pub fn get_album_name(state: tauri::State<AppState>) -> String {
    state.config_manager.get_config().preferences.album_name
}

#[tauri::command]
pub fn set_album_name(album_name: String, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.album_name = album_name;
    })
}

#[tauri::command]
pub fn get_album_auto_mode(state: tauri::State<AppState>) -> bool {
    state.config_manager.get_config().preferences.album_auto_mode
}

#[tauri::command]
pub fn set_album_auto_mode(auto_mode: bool, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.album_auto_mode = auto_mode;
    })
}

#[tauri::command]
pub fn get_recent_albums(state: tauri::State<AppState>) -> Vec<String> {
    state.config_manager.get_config().preferences.recent_albums
}

#[tauri::command]
pub fn add_recent_album(name: String, state: tauri::State<AppState>) -> Result<(), String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Ok(());
    }
    state.config_manager.update(|cfg| {
        cfg.preferences.recent_albums.retain(|a| a != &name);
        cfg.preferences.recent_albums.insert(0, name);
        if cfg.preferences.recent_albums.len() > 10 {
            cfg.preferences.recent_albums.truncate(10);
        }
    })
}

#[tauri::command]
pub fn remove_recent_album(name: String, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.recent_albums.retain(|a| a != &name);
    })
}

#[tauri::command]
pub fn get_album_nicknames(
    account: String,
    state: tauri::State<'_, AppState>,
) -> std::collections::HashMap<String, String> {
    state.album_registry.get_all_nicknames(&account)
}

#[tauri::command]
pub fn get_album_nickname(
    account: String,
    key: String,
    state: tauri::State<'_, AppState>,
) -> String {
    state.album_registry.find_name_by_key(&account, &key).unwrap_or_default()
}

#[tauri::command]
pub fn set_album_nickname(
    account: String,
    key: String,
    nickname: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    state
        .album_registry
        .set_nickname(&account, &key, &nickname)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_tracked_albums(
    account: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Vec<TrackedAlbum> {
    state.album_registry.list_tracked(account.as_deref())
}

#[tauri::command]
pub fn add_tracked_album(
    account: String,
    name_or_key: String,
    nickname: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<TrackedAlbum, String> {
    let acct = if account.trim().is_empty() {
        state.config_manager.get_config().account.selected
    } else {
        account.trim().to_string()
    };
    if acct.is_empty() {
        return Err("No Google account selected".to_string());
    }
    let key = parse_album_link(&name_or_key).map_err(|e| e.to_string())?;
    let display_name = nickname
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&key)
        .to_string();
    state
        .album_registry
        .upsert_tracked(&acct, &display_name, &key)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn remove_tracked_album(
    account: String,
    key_or_name: String,
    state: tauri::State<'_, AppState>,
) -> Result<bool, String> {
    state
        .album_registry
        .remove_by_key_or_name(&account, &key_or_name)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn relink_album(
    account: String,
    old_key_or_name: String,
    new_key_or_link: String,
    new_nickname: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<TrackedAlbum, String> {
    let acct = if account.trim().is_empty() {
        state.config_manager.get_config().account.selected
    } else {
        account.trim().to_string()
    };
    if acct.is_empty() {
        return Err("No Google account selected".to_string());
    }
    let old_entry_key = state
        .album_registry
        .find_by_name_or_key(&acct, &old_key_or_name)
        .map(|(_, e)| e.album_key);
    let updated = state
        .album_registry
        .relink(&acct, &old_key_or_name, &new_key_or_link, new_nickname.as_deref())
        .map_err(|e| e.to_string())?;

    let old_trimmed = old_key_or_name.trim();
    let old_parsed = parse_album_link(old_trimmed).ok();
    let _ = state.config_manager.update(|cfg| {
        for wf in &mut cfg.preferences.watched_folder_configs {
            let wf_acct = if wf.account_email.trim().is_empty() {
                cfg.account.selected.trim()
            } else {
                wf.account_email.trim()
            };
            if !wf_acct.eq_ignore_ascii_case(&acct) {
                continue;
            }
            let wf_val = wf.album_name_or_key.trim();
            if wf_val.is_empty() {
                continue;
            }
            let wf_parsed = parse_album_link(wf_val).ok();
            let matches_old = wf_val.eq_ignore_ascii_case(old_trimmed)
                || old_entry_key
                    .as_deref()
                    .map(|ok| wf_val == ok || wf_parsed.as_deref() == Some(ok))
                    .unwrap_or(false)
                || old_parsed
                    .as_deref()
                    .map(|op| wf_val == op || wf_parsed.as_deref() == Some(op))
                    .unwrap_or(false);
            if matches_old {
                wf.album_name_or_key = updated.album_key.clone();
            }
        }
    });

    Ok(updated)
}

#[tauri::command]
pub async fn sync_folder_to_album(
    folder_path: String,
    album_name_or_key: String,
    account_email: Option<String>,
    include_subfolders: Option<bool>,
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<AlbumSyncResult, String> {
    if state
        .is_album_syncing
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("An album sync operation is already in progress.".to_string());
    }
    let _guard = AtomicFlagResetGuard(state.is_album_syncing.clone());
    state.album_sync_cancel.store(false, Ordering::SeqCst);

    let trimmed_folder = folder_path.trim().to_string();
    if trimmed_folder.is_empty()
        || trimmed_folder.contains('\0')
        || trimmed_folder.chars().any(|c| c.is_control())
    {
        return Err("Invalid folder path".to_string());
    }
    let folder = PathBuf::from(&trimmed_folder);
    let meta = std::fs::symlink_metadata(&folder)
        .map_err(|_| format!("'{}' is not an accessible directory", trimmed_folder))?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(format!("'{}' is not an accessible directory", trimmed_folder));
    }

    let cfg = state.config_manager.get_config();
    let acct = account_email
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or(cfg.account.selected);
    if acct.is_empty() {
        return Err("No Google account selected".to_string());
    }
    check_account_blocked(&state, &acct)?;

    let Some(ref cache) = state.hash_cache else {
        return Err("Local hash cache is unavailable".to_string());
    };
    let cred = state
        .config_manager
        .get_credential_for_account(Some(&acct))
        .map_err(|e| format!("Could not retrieve credentials for {}: {}", acct, e))?;

    let api_opts = ApiOptions {
        account: acct.clone(),
        proxy: cfg.preferences.proxy,
        saver: cfg.preferences.saver,
        use_quota: cfg.preferences.use_quota,
        speed_limit_kbps: cfg.preferences.upload_speed_limit_kbps,
        custom_endpoint_base: std::env::var("LUMEN_API_ENDPOINT")
            .ok()
            .filter(|s| !s.trim().is_empty()),
    };
    let mut api = Api::new(api_opts, &cred).map_err(|e| e.to_string())?;
    api.set_token_manager(TokenManager::new(&acct));

    let recursive = include_subfolders.unwrap_or(cfg.preferences.recursive);
    let filter_unsupported = !cfg.preferences.disable_unsupported_files_filter;
    let folder_rules =
        find_core_watched_folder_config_for_path_inner(&trimmed_folder, &state, false)
            .as_ref()
            .map(FolderFilterRules::from);

    let cancel_flag = state.album_sync_cancel.clone();
    core_sync_folder_to_album_with_rules(
        Arc::new(api),
        &state.album_registry,
        cache,
        &acct,
        &folder,
        &album_name_or_key,
        recursive,
        filter_unsupported,
        &cfg.preferences.exclude_pattern,
        folder_rules,
        &cancel_flag,
        |progress| {
            let _ = app.emit("album-sync:progress", &progress);
        },
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn cancel_album_sync(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.album_sync_cancel.store(true, Ordering::SeqCst);
    Ok(())
}

// -------------------------------------------------------------
// Watched Folders
// -------------------------------------------------------------

#[tauri::command]
pub fn get_watched_folders(state: tauri::State<AppState>) -> Vec<String> {
    state.config_manager.get_config().preferences.watched_folders
}

#[tauri::command]
pub fn get_watched_folder_configs(state: tauri::State<AppState>) -> Vec<WatchedFolderConfig> {
    state
        .config_manager
        .get_config()
        .preferences
        .watched_folder_configs
        .iter()
        .map(core_watched_folder_to_model)
        .collect()
}

#[tauri::command]
pub fn add_watched_folder(
    folder: String,
    app: AppHandle,
    state: tauri::State<AppState>,
) -> Result<(), String> {
    let folder = folder.trim().to_string();
    if folder.is_empty() {
        return Ok(());
    }
    let p = std::path::Path::new(&folder);
    if !p.is_dir() {
        return Err(format!("'{}' is not an accessible directory", folder));
    }
    let res = state.config_manager.update(|cfg| {
        if !cfg.preferences.watched_folders.contains(&folder) {
            cfg.preferences.watched_folders.push(folder.clone());
        }
        if !cfg.preferences.watched_folder_configs.iter().any(|c| c.path == folder) {
            cfg.preferences.watched_folder_configs.push(lumen_core::config::WatchedFolderConfig {
                path: folder,
                account_email: cfg.account.selected.clone(),
                enabled: true,
                include_subfolders: false,
                album_mode: "none".to_string(),
                album_name_or_key: String::new(),
                ..Default::default()
            });
        }
    });
    if res.is_ok() {
        sync_folder_watcher(&state);
        crate::tray::refresh_tray_state(&app);
    }
    res
}

#[tauri::command]
pub fn add_watched_folder_with_account(
    folder: String,
    account_email: String,
    app: AppHandle,
    state: tauri::State<AppState>,
) -> Result<(), String> {
    let folder = folder.trim().to_string();
    if folder.is_empty() {
        return Ok(());
    }
    let p = std::path::Path::new(&folder);
    if !p.is_dir() {
        return Err(format!("'{}' is not an accessible directory", folder));
    }
    let res = state.config_manager.update(|cfg| {
        if !cfg.preferences.watched_folders.contains(&folder) {
            cfg.preferences.watched_folders.push(folder.clone());
        }
        cfg.preferences.watched_folder_configs.retain(|c| c.path != folder);
        cfg.preferences.watched_folder_configs.push(lumen_core::config::WatchedFolderConfig {
            path: folder,
            account_email,
            enabled: true,
            include_subfolders: false,
            album_mode: "none".to_string(),
            album_name_or_key: String::new(),
            ..Default::default()
        });
    });
    if res.is_ok() {
        sync_folder_watcher(&state);
        crate::tray::refresh_tray_state(&app);
    }
    res
}

#[tauri::command]
pub fn remove_watched_folder(
    folder: String,
    app: AppHandle,
    state: tauri::State<AppState>,
) -> Result<(), String> {
    let folder = folder.trim();
    let res = state.config_manager.update(|cfg| {
        cfg.preferences.watched_folders.retain(|f| f != folder);
        cfg.preferences.watched_folder_configs.retain(|c| c.path != folder);
    });
    if res.is_ok() {
        sync_folder_watcher(&state);
        crate::tray::refresh_tray_state(&app);
    }
    res
}

fn prepare_watched_folder_config_for_save(
    cfg: &WatchedFolderConfig,
) -> Result<lumen_core::config::WatchedFolderConfig, String> {
    let mut core_cfg = model_watched_folder_to_core(cfg)?;
    validate_folder_rules(&core_cfg)?;
    core_cfg.include_extensions = normalize_include_extensions(&core_cfg.include_extensions)?;
    core_cfg.exclude_patterns = core_cfg
        .exclude_patterns
        .into_iter()
        .map(|s| s.trim().to_string())
        .collect();
    Ok(core_cfg)
}

#[tauri::command]
pub fn update_watched_folder_config(
    cfg: WatchedFolderConfig,
    app: AppHandle,
    state: tauri::State<AppState>,
) -> Result<(), String> {
    let core_cfg = prepare_watched_folder_config_for_save(&cfg)?;

    let res = state.config_manager.update(|c| {
        for item in &mut c.preferences.watched_folder_configs {
            if item.path == core_cfg.path {
                item.account_email = core_cfg.account_email.clone();
                item.enabled = core_cfg.enabled;
                item.include_subfolders = core_cfg.include_subfolders;
                item.album_mode = core_cfg.album_mode.clone();
                item.album_name_or_key = core_cfg.album_name_or_key.clone();
                item.media_filter = core_cfg.media_filter;
                item.include_extensions = core_cfg.include_extensions.clone();
                item.exclude_patterns = core_cfg.exclude_patterns.clone();
                item.min_file_size_bytes = core_cfg.min_file_size_bytes;
                item.max_file_size_bytes = core_cfg.max_file_size_bytes;
                item.delete_after_backup = core_cfg.delete_after_backup;
                break;
            }
        }
    });
    if res.is_ok() {
        sync_folder_watcher(&state);
        crate::tray::refresh_tray_state(&app);
    }
    res
}

fn paths_equal(a: &Path, b: &Path) -> bool {
    core_paths_equal(a, b)
}

pub fn path_starts_with_case_insensitive(path: &Path, prefix: &Path) -> bool {
    core_path_starts_with(path, prefix)
}

fn find_core_watched_folder_config_in_slice(
    file_path: &str,
    configs: &[lumen_core::config::WatchedFolderConfig],
    require_enabled: bool,
) -> Option<lumen_core::config::WatchedFolderConfig> {
    let p = Path::new(file_path);
    let mut sorted = configs.to_vec();
    sort_watched_folder_configs_by_specificity(&mut sorted);

    for folder_cfg in sorted {
        let folder_path = Path::new(&folder_cfg.path);
        if path_starts_with_case_insensitive(p, folder_path) {
            let is_exact_folder = paths_equal(p, folder_path);
            if !is_exact_folder && !folder_cfg.include_subfolders {
                if let Some(parent) = p.parent() {
                    if !paths_equal(parent, folder_path) {
                        continue;
                    }
                }
            }
            if require_enabled && !folder_cfg.enabled {
                return None;
            }
            return Some(folder_cfg);
        }
    }
    None
}

fn find_core_watched_folder_config_for_path_inner(
    file_path: &str,
    state: &AppState,
    require_enabled: bool,
) -> Option<lumen_core::config::WatchedFolderConfig> {
    let cfg = state.config_manager.get_config();
    find_core_watched_folder_config_in_slice(
        file_path,
        &cfg.preferences.watched_folder_configs,
        require_enabled,
    )
}

fn find_watched_folder_config_for_path_inner(
    file_path: &str,
    state: &AppState,
    require_enabled: bool,
) -> Option<WatchedFolderConfig> {
    find_core_watched_folder_config_for_path_inner(file_path, state, require_enabled)
        .as_ref()
        .map(core_watched_folder_to_model)
}

pub fn find_watched_folder_config_for_path(
    file_path: &str,
    state: &AppState,
) -> Option<WatchedFolderConfig> {
    find_watched_folder_config_for_path_inner(file_path, state, true)
}

#[tauri::command]
pub fn get_watched_folder_config_for_path(
    file_path: String,
    state: tauri::State<AppState>,
) -> Option<WatchedFolderConfig> {
    find_watched_folder_config_for_path(&file_path, &state)
}

#[tauri::command]
pub async fn count_folder_backlog(
    folder: String,
    state: tauri::State<'_, AppState>,
) -> Result<usize, String> {
    let cfg = state.config_manager.get_config();
    let filter_unsupported = !cfg.preferences.disable_unsupported_files_filter;
    let exclude_pattern = cfg.preferences.exclude_pattern.clone();
    let wf_cfg = cfg
        .preferences
        .watched_folder_configs
        .iter()
        .find(|c| paths_equal(Path::new(&c.path), Path::new(&folder)));
    let recursive = wf_cfg.map(|c| c.include_subfolders).unwrap_or(false);
    let folder_rules = wf_cfg.map(FolderFilterRules::from);

    Ok(tokio::task::spawn_blocking(move || {
        let p = Path::new(&folder);
        if !p.exists() || !p.is_dir() {
            return 0;
        }
        let opts = ScanOptions {
            recursive,
            filter_unsupported_files: filter_unsupported,
            exclude_pattern,
            folder_rules,
            ..Default::default()
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        match scan_directories_incremental(&[p.to_path_buf()], &opts, cancelled, |_| {}) {
            Ok(files) => files.len(),
            Err(_) => 0,
        }
    })
    .await
    .unwrap_or(0))
}

#[tauri::command]
pub fn get_inotify_error(state: tauri::State<AppState>) -> String {
    state
        .inotify_error
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

// -------------------------------------------------------------
// Authentication & Credentials
// -------------------------------------------------------------

fn normalize_account_key(email: &str) -> String {
    email.trim().to_ascii_lowercase()
}

fn clear_account_blocked_for_email(state: &AppState, email: &str) {
    let key = normalize_account_key(email);
    let mut guard = state
        .account_blocked
        .write()
        .unwrap_or_else(|e| e.into_inner());
    if key.is_empty() {
        guard.clear();
    } else {
        guard.remove(&key);
    }
}

fn get_active_account_blocked(state: &AppState, account: &str) -> Option<AccountBlockedEvent> {
    let key = normalize_account_key(account);
    let mut guard = state
        .account_blocked
        .write()
        .unwrap_or_else(|e| e.into_inner());

    let matched_key = if guard.contains_key(&key) {
        key
    } else if !key.is_empty() && guard.contains_key("") {
        String::new()
    } else {
        return None;
    };

    let ev = guard.get(&matched_key)?.clone();
    if ev.reason == "RATE_LIMITED" {
        if let Some(resume_at) = ev.resume_at {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64;
            if now_ms >= resume_at {
                guard.remove(&matched_key);
                return None;
            }
        }
    }
    Some(ev)
}

#[tauri::command]
pub fn get_account_blocked_state(
    email: String,
    state: tauri::State<AppState>,
) -> Option<AccountBlockedEvent> {
    get_active_account_blocked(&state, &email)
}

fn check_account_blocked(state: &AppState, account: &str) -> Result<(), String> {
    let Some(ev) = get_active_account_blocked(state, account) else {
        return Ok(());
    };
    if ev.reason == "RATE_LIMITED" {
        if let Some(resume_at) = ev.resume_at {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64;
            let secs = ((resume_at - now_ms + 999) / 1000).max(1);
            return Err(format!(
                "Uploads are temporarily paused due to Google rate limiting. Try again in {}s.",
                secs
            ));
        }
        return Err("Uploads are temporarily paused due to Google rate limiting.".to_string());
    }
    Err(if ev.reason == "ACCOUNT_RESTRICTED" {
        "Uploads are blocked because this Google account is restricted. Resolve the issue or remove the account to continue.".to_string()
    } else {
        "Uploads are blocked because Google requires you to sign in again.".to_string()
    })
}

fn purge_pending_batches_for_removed_account(
    pending: &mut Vec<PendingUploadBatch>,
    removed_email: &str,
    pre_remove_cfg: &lumen_core::config::Config,
) {
    let target = normalize_account_key(removed_email);
    if target.is_empty() {
        return;
    }
    let removed_selected = normalize_account_key(&pre_remove_cfg.account.selected) == target;
    let bound_removed_folders: Vec<&lumen_core::config::WatchedFolderConfig> = pre_remove_cfg
        .preferences
        .watched_folder_configs
        .iter()
        .filter(|wf| normalize_account_key(&wf.account_email) == target)
        .collect();

    pending.retain_mut(|batch| {
        if let Some(ref acct) = batch.account_override {
            if normalize_account_key(acct) == target {
                return false;
            }
        }
        let has_explicit_override = batch
            .account_override
            .as_deref()
            .map(|a| !normalize_account_key(a).is_empty())
            .unwrap_or(false);

        if batch.is_watched {
            batch.files.retain(|f| {
                if let Some(matched) = find_core_watched_folder_config_in_slice(
                    f,
                    &pre_remove_cfg.preferences.watched_folder_configs,
                    false,
                ) {
                    let matched_acct = normalize_account_key(&matched.account_email);
                    if matched_acct == target {
                        return false;
                    }
                    if matched_acct.is_empty() && !has_explicit_override && removed_selected {
                        return false;
                    }
                } else if bound_removed_folders.iter().any(|wf| {
                    path_starts_with_case_insensitive(Path::new(f), Path::new(&wf.path))
                }) {
                    return false;
                }
                true
            });
            if batch.files.is_empty() {
                return false;
            }
        } else if !has_explicit_override && removed_selected {
            return false;
        }
        true
    });
}

fn clear_account_state_for_removed_account(
    state: &AppState,
    email: &str,
    pre_remove_cfg: &lumen_core::config::Config,
) {
    let target = normalize_account_key(email);
    if target.is_empty() {
        return;
    }
    clear_account_blocked_for_email(state, email);
    {
        let mut pending = state
            .pending_watch_files
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        purge_pending_batches_for_removed_account(&mut pending, email, pre_remove_cfg);
    }
    state.upload_engine.invalidate_account_token(email);

    let is_active_for_removed = state
        .active_upload_accounts
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&target);
    if is_active_for_removed && state.is_uploading.load(Ordering::SeqCst) {
        state.upload_cancel.store(true, Ordering::SeqCst);
        state.scan_cancel.store(true, Ordering::SeqCst);
    }
}

#[tauri::command]
pub fn remove_credentials(
    email: String,
    app: AppHandle,
    state: tauri::State<AppState>,
) -> Result<(), String> {
    let pre_remove_cfg = state.config_manager.get_config();
    let res = state.config_manager.remove_credential(&email);
    if res.is_ok() && !email.trim().is_empty() {
        clear_account_state_for_removed_account(&state, &email, &pre_remove_cfg);
        if let Some(ref hist) = state.backup_history {
            let _ = hist.clear_history(Some(&email));
            let _ = app.emit("history:updated", ());
        }
        sync_folder_watcher(&state);
        crate::tray::refresh_tray_state(&app);
    }
    res
}

async fn exchange_oauth_token_for_credential(
    raw_token: &str,
    proxy: Option<&str>,
) -> Result<(String, String), String> {
    let clean = normalize_oauth_token(raw_token).map_err(|e| e.to_string())?;
    let client = create_http_client(proxy)?;
    let android_id = generate_android_id();
    let exchange = exchange_embedded_setup_token(&client, EMBEDDED_SETUP_AUTH_ENDPOINT, &clean, &android_id)
        .await
        .map_err(|e| e.to_string())?;

    if exchange.email.is_empty() || exchange.email.eq_ignore_ascii_case("unknown@example.com") {
        return Err("Google token exchange returned invalid or missing account email.".to_string());
    }

    let cred = build_google_photos_credential(&exchange.email, &exchange.master_token, &android_id);
    Ok((exchange.email, cred))
}

async fn persist_validated_credential(
    email: String,
    full_credential: String,
    proxy: Option<&str>,
    app: &AppHandle,
    state: &tauri::State<'_, AppState>,
) -> Result<String, String> {
    let custom_endpoint = std::env::var("LUMEN_API_ENDPOINT")
        .ok()
        .filter(|s| !s.trim().is_empty());
    lumen_core::api::validate_google_photos_credential(
        &full_credential,
        proxy,
        custom_endpoint.as_deref(),
    )
    .await
    .map_err(|e| format!("Google Photos authorization (Stage 2) failed: {}", e))?;

    let save_status = state
        .config_manager
        .save_credential(&email, &full_credential)
        .map_err(|e| e.to_string())?;
    clear_account_blocked_for_email(state, &email);
    crate::tray::refresh_tray_state(app);

    if !save_status.keyring_saved {
        let _ = app.emit(
            "log:entry",
            LogEntry {
                id: format!("keyring-warn-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis()),
                timestamp: chrono_iso(),
                level: "WARN".to_string(),
                category: "Auth".to_string(),
                account_email: email.clone(),
                user_message: Some("OS keyring unavailable; saving credentials directly to configuration file with mode 0600 permissions.".to_string()),
                ..Default::default()
            },
        );
    }

    Ok(email)
}

async fn validate_and_add_oauth_token(
    raw_oauth_token: String,
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let raw = raw_oauth_token.trim();
    if raw.is_empty() {
        return Err("Credential input cannot be empty".to_string());
    }
    if looks_like_auth_string(raw) {
        return Err("Browser sign-in returned an unexpected credential string instead of an OAuth token.".to_string());
    }

    let prefs = state.config_manager.get_preferences();
    let proxy = (!prefs.proxy.trim().is_empty()).then_some(prefs.proxy.clone());
    let (email, full_credential) = exchange_oauth_token_for_credential(raw, proxy.as_deref()).await?;
    persist_validated_credential(email, full_credential, proxy.as_deref(), &app, &state).await
}

#[tauri::command]
pub async fn validate_and_add_credentials(
    raw_input: String,
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let raw = raw_input.trim();
    if raw.is_empty() {
        return Err("Credential input cannot be empty".to_string());
    }

    let prefs = state.config_manager.get_preferences();
    let proxy = (!prefs.proxy.trim().is_empty()).then_some(prefs.proxy.clone());

    let (email, full_credential) = if looks_like_auth_string(raw) {
        let params: std::collections::HashMap<String, String> =
            url::form_urlencoded::parse(raw.as_bytes()).into_owned().collect();
        let email = params.get("Email").map(|s| s.trim()).unwrap_or("");
        let token = params.get("Token").map(|s| s.trim()).unwrap_or("");
        if email.is_empty() || email.eq_ignore_ascii_case("unknown@example.com") {
            return Err("Invalid credential format. Email and Token are required.".to_string());
        }
        if token.is_empty() {
            return Err("Invalid credential format. Token is required.".to_string());
        }
        (email.to_string(), raw.to_string())
    } else {
        exchange_oauth_token_for_credential(raw, proxy.as_deref()).await?
    };

    persist_validated_credential(email, full_credential, proxy.as_deref(), &app, &state).await
}

#[tauri::command]
pub async fn add_credentials(
    new_auth_string: String,
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    validate_and_add_credentials(new_auth_string, app, state).await.map(|_| ())
}

#[tauri::command]
pub async fn add_google_account(
    oauth_token: String,
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    validate_and_add_credentials(oauth_token, app, state).await
}

// -------------------------------------------------------------
// Automated In-App WebView Sign-In & Chromium CDP Fallback
// -------------------------------------------------------------

#[tauri::command]
pub async fn start_embedded_sign_in(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let prefs = state.config_manager.get_preferences();
    let proxy = (!prefs.proxy.trim().is_empty()).then_some(prefs.proxy.clone());

    let token = crate::webview_signin::run_webview_sign_in(&app, proxy.as_deref())
        .await
        .map_err(|e| e.to_string())?;

    validate_and_add_oauth_token(token, app, state).await
}

#[tauri::command]
pub async fn start_external_browser_sign_in(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let prefs = state.config_manager.get_config().preferences;
    let proxy = (!prefs.proxy.trim().is_empty()).then_some(prefs.proxy);
    let mut session = cdp::CdpSession::launch(proxy.as_deref())
        .await
        .map_err(|e| e.to_string())?;

    let token = match session.wait_for_google_auth_cookies().await {
        Ok(t) => t,
        Err(e) => {
            session.close_async().await;
            return Err(e.to_string());
        }
    };

    let close_ok = session.close_async().await;
    if !close_ok {
        let _ = app.emit("browser-signin:close-failed", ());
    }

    validate_and_add_oauth_token(token, app, state).await
}

#[tauri::command]
pub async fn start_browser_sign_in(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    start_embedded_sign_in(app, state).await
}

#[tauri::command]
pub async fn start_browser_sign_in_with_options(
    _opts: serde_json::Value,
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    start_embedded_sign_in(app, state).await
}

#[tauri::command]
pub fn cancel_browser_sign_in(app: AppHandle) -> Result<(), String> {
    crate::webview_signin::cancel_active_sign_in(&app);
    cdp::cancel_active_browser();
    Ok(())
}

#[tauri::command]
pub fn was_browser_close_failed() -> bool {
    cdp::was_browser_close_failed()
}

#[tauri::command]
pub fn has_supported_browser() -> bool {
    cdp::find_chromium_browser().is_some()
}

#[tauri::command]
pub fn get_supported_browser_name() -> String {
    cdp::get_supported_browser_name()
}

// -------------------------------------------------------------
// Hash Cache & Deduplication
// -------------------------------------------------------------

#[tauri::command]
pub fn get_hash_cache_count(state: tauri::State<AppState>) -> i64 {
    if let Some(ref cache) = state.hash_cache {
        cache.count(None).unwrap_or(0)
    } else {
        0
    }
}

#[tauri::command]
pub fn clear_hash_cache(state: tauri::State<AppState>) -> Result<i64, String> {
    if let Some(ref cache) = state.hash_cache {
        let count = cache.count(None).unwrap_or(0);
        cache.clear(None).map_err(|e| e.to_string())?;
        Ok(count)
    } else {
        Ok(0)
    }
}

// -------------------------------------------------------------
// Logging & Updates
// -------------------------------------------------------------

#[tauri::command]
pub fn get_log_entries(
    limit: usize,
    level_filter: String,
    state: tauri::State<AppState>,
) -> Vec<LogEntry> {
    let logs = state.logs.read().unwrap_or_else(|e| e.into_inner());
    let filter = level_filter.to_uppercase();
    logs.iter()
        .rev()
        .filter(|e| filter.is_empty() || filter == "ALL" || e.level == filter)
        .take(if limit == 0 { usize::MAX } else { limit })
        .cloned()
        .collect()
}

fn build_problem_logs(logs: &[LogEntry], backup_history: Option<&BackupHistory>) -> Vec<LogEntry> {
    let mut out: Vec<LogEntry> = logs
        .iter()
        .rev()
        .filter(|e| e.level == "WARN" || e.level == "ERROR")
        .cloned()
        .collect();

    if let Some(hist) = backup_history {
        if let Ok(items) = hist.query_recent_problems(None, 200) {
            let mut seen: std::collections::HashSet<(String, String)> = out
                .iter()
                .map(|e| {
                    (
                        e.run_id.clone().unwrap_or_default(),
                        e.file_path.clone().unwrap_or_default(),
                    )
                })
                .collect();
            let mut run_account_cache: std::collections::HashMap<String, String> =
                std::collections::HashMap::new();

            for item in items {
                let key = (item.run_id.clone(), item.file_path.clone());
                if seen.insert(key) {
                    let account_email = if !item.account_email.trim().is_empty() {
                        item.account_email.trim().to_string()
                    } else {
                        run_account_cache
                            .entry(item.run_id.clone())
                            .or_insert_with(|| {
                                hist.get_run(&item.run_id)
                                    .ok()
                                    .flatten()
                                    .map(|r| r.account_email.trim().to_string())
                                    .unwrap_or_default()
                            })
                            .clone()
                    };
                    out.push(LogEntry {
                        id: format!("hist-{}", item.id),
                        timestamp: item.timestamp,
                        level: "ERROR".to_string(),
                        category: "Upload".to_string(),
                        account_email,
                        run_id: Some(item.run_id),
                        file_name: Some(item.file_name),
                        file_path: Some(item.file_path),
                        size_bytes: Some(item.size_bytes),
                        duration_ms: Some(item.duration_ms),
                        outcome: Some("FAILED".to_string()),
                        user_message: if item.error_message.is_empty() {
                            None
                        } else {
                            Some(item.error_message)
                        },
                        ..Default::default()
                    });
                }
            }
        }
    }

    out
}

#[tauri::command]
pub fn get_problem_logs(state: tauri::State<AppState>) -> Vec<LogEntry> {
    let logs = state.logs.read().unwrap_or_else(|e| e.into_inner());
    build_problem_logs(&logs, state.backup_history.as_ref())
}

#[tauri::command]
pub fn clear_log_entries(state: tauri::State<AppState>) {
    state.logs.write().unwrap_or_else(|e| e.into_inner()).clear();
}

#[tauri::command]
pub fn clear_problem_logs(app: AppHandle, state: tauri::State<AppState>) {
    state
        .logs
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|e| e.level != "WARN" && e.level != "ERROR");
    if let Some(ref hist) = state.backup_history {
        let _ = hist.clear_problems(None);
        let _ = app.emit("history:updated", ());
    }
}

#[tauri::command]
pub fn export_logs(format: String, state: tauri::State<AppState>) -> String {
    let logs = state.logs.read().unwrap_or_else(|e| e.into_inner());
    if format.to_lowercase() == "json" {
        serde_json::to_string_pretty(&*logs).unwrap_or_default()
    } else {
        let mut out = String::new();
        for e in logs.iter() {
            out.push_str(&format!("[{}] [{}] [{}]: {}\n", e.timestamp, e.level, e.category, e.user_message.as_deref().unwrap_or("")));
        }
        out
    }
}

fn get_live_update_checker(
    config_manager: &ConfigManager,
    checker_slot: &std::sync::Mutex<(String, UpdateChecker)>,
) -> UpdateChecker {
    let live_proxy = config_manager.get_config().preferences.proxy;
    let mut guard = checker_slot.lock().unwrap_or_else(|e| e.into_inner());
    if guard.0 != live_proxy {
        guard.0 = live_proxy.clone();
        guard.1 = UpdateChecker::with_proxy(live_proxy);
    }
    guard.1.clone()
}

pub async fn run_update_check(
    config_manager: &ConfigManager,
    checker_slot: &std::sync::Mutex<(String, UpdateChecker)>,
    redirect_url: &str,
    manual: bool,
) -> UpdateInfo {
    let last_check = config_manager.get_config().preferences.last_update_check;
    let now_sec = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let should_persist_check =
        manual || last_check == 0 || last_check > now_sec || (now_sec - last_check) >= (12 * 3600);

    let checker = get_live_update_checker(config_manager, checker_slot);
    let current_ver = get_app_version();
    let effective_last_check = if last_check > now_sec { 0 } else { last_check };
    let info = checker
        .check_for_updates(redirect_url, &current_ver, manual, effective_last_check)
        .await;

    if should_persist_check && info.error.is_none() {
        let _ = config_manager.update(|cfg| {
            cfg.preferences.last_update_check = now_sec;
        });
    }

    UpdateInfo {
        current_version: info.current_version,
        latest_version: info.latest_version,
        has_update: info.has_update,
        release_url: info.release_url,
        release_notes: info.release_notes,
        published_at: String::new(),
        checked_at: chrono_iso(),
        error: info.error,
    }
}

#[tauri::command]
pub async fn check_for_updates(manual: bool, state: tauri::State<'_, AppState>) -> Result<UpdateInfo, String> {
    Ok(run_update_check(
        &state.config_manager,
        &state.update_checker,
        DEFAULT_RELEASES_URL,
        manual,
    )
    .await)
}

#[tauri::command]
pub async fn check_for_updates_with_redirect_url(
    redirect_url: String,
    manual: bool,
    state: tauri::State<'_, AppState>,
) -> Result<UpdateInfo, String> {
    Ok(run_update_check(
        &state.config_manager,
        &state.update_checker,
        &redirect_url,
        manual,
    )
    .await)
}

#[tauri::command]
pub fn get_auto_check_updates(state: tauri::State<AppState>) -> bool {
    state.config_manager.get_config().preferences.auto_check_updates
}

#[tauri::command]
pub fn set_auto_check_updates(enabled: bool, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.auto_check_updates = enabled;
    })
}

#[tauri::command]
pub fn get_last_update_check(state: tauri::State<AppState>) -> i64 {
    state.config_manager.get_config().preferences.last_update_check
}

#[tauri::command]
pub fn set_last_update_check(timestamp: i64, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.last_update_check = timestamp;
    })
}

const BUNDLED_RELEASE_NOTES_V2_2_0: &str =
    include_str!("../../../.github/release-notes/v2.2.0.md");
const BUNDLED_RELEASE_NOTES_V2_2_1: &str =
    include_str!("../../../.github/release-notes/v2.2.1.md");

fn trim_trailing_markdown_divider(notes: &str) -> &str {
    let mut s = notes.trim_end();
    while let Some(stripped) = s.strip_suffix("---") {
        if stripped.is_empty() || stripped.ends_with('\n') || stripped.ends_with('\r') {
            s = stripped.trim_end();
        } else {
            break;
        }
    }
    s
}

fn bundled_release_notes_for_tag(tag: &str) -> Option<&'static str> {
    let normalized = tag.trim().trim_start_matches(['v', 'V']);
    if normalized.eq_ignore_ascii_case("2.2.1") || normalized.eq_ignore_ascii_case("2.2.1-dev") {
        Some(trim_trailing_markdown_divider(BUNDLED_RELEASE_NOTES_V2_2_1))
    } else if normalized.eq_ignore_ascii_case("2.2.0") || normalized.eq_ignore_ascii_case("2.2.0-dev") {
        Some(trim_trailing_markdown_divider(BUNDLED_RELEASE_NOTES_V2_2_0))
    } else {
        None
    }
}

#[tauri::command]
pub async fn get_release_notes(
    tag: String,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let checker = get_live_update_checker(&state.config_manager, &state.update_checker);
    if let Ok(notes) = checker.fetch_release_notes(&tag).await {
        if !notes.trim().is_empty() {
            return Ok(notes);
        }
    }
    Ok(bundled_release_notes_for_tag(&tag)
        .unwrap_or_default()
        .to_string())
}

#[tauri::command]
pub fn get_last_seen_version(state: tauri::State<'_, AppState>) -> String {
    state.config_manager.get_config().preferences.last_seen_version
}

#[tauri::command]
pub fn set_last_seen_version(version: String, state: tauri::State<'_, AppState>) -> Result<(), String> {
    let trimmed = version.trim().to_string();
    state.config_manager.update(|cfg| {
        cfg.preferences.last_seen_version = trimmed;
    })
}

#[tauri::command]
pub async fn get_update_release_info(
    tag: String,
    state: tauri::State<'_, AppState>,
) -> Result<UpdateReleaseInfo, String> {
    let checker = get_live_update_checker(&state.config_manager, &state.update_checker);
    let meta = checker.fetch_release_metadata(&tag, None).await?;
    let sha256_preview = meta.expected_sha256.as_ref().map(|h| {
        if h.len() > 20 {
            format!("{}…{}", &h[..12], &h[h.len() - 8..])
        } else {
            h.clone()
        }
    });
    Ok(UpdateReleaseInfo {
        tag: meta.tag,
        release_notes: meta.release_notes,
        published_at: meta.published_at,
        release_url: meta.release_url,
        asset_name: meta.asset_name,
        asset_size: meta.asset_size,
        checksum_available: meta.checksum_available,
        sha256_preview,
        unsupported_reason: meta.unsupported_reason,
    })
}

#[tauri::command]
pub async fn download_update(
    tag: String,
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<DownloadedUpdateInfo, String> {
    if state.is_update_installing.load(Ordering::SeqCst) {
        return Err("An update installation is currently in progress.".to_string());
    }
    if state
        .is_update_downloading
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("An update download is already in progress.".to_string());
    }
    let _guard = AtomicFlagResetGuard(state.is_update_downloading.clone());
    if state.is_update_installing.load(Ordering::SeqCst) {
        return Err("An update installation is currently in progress.".to_string());
    }
    state.update_download_cancel.store(false, Ordering::SeqCst);
    {
        let mut slot = state.verified_update.lock().unwrap_or_else(|e| e.into_inner());
        *slot = None;
    }

    let checker = get_live_update_checker(&state.config_manager, &state.update_checker);
    let meta = checker.fetch_release_metadata(&tag, None).await?;
    let config_path = state.config_manager.get_config_path();
    let updates_dir = config_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join("updates");

    let artifact = checker
        .download_and_verify_update(
            &meta,
            &updates_dir,
            &state.update_download_cancel,
            None,
            true,
            |progress| {
                let _ = app.emit("updater:progress", &progress);
            },
        )
        .await?;

    {
        let mut slot = state.verified_update.lock().unwrap_or_else(|e| e.into_inner());
        *slot = Some(artifact.clone());
    }

    Ok(DownloadedUpdateInfo {
        tag: artifact.tag,
        asset_name: artifact.asset_name,
        sha256: artifact.sha256,
        bytes_downloaded: artifact.bytes_downloaded,
    })
}

#[tauri::command]
pub fn cancel_update_download(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.update_download_cancel.store(true, Ordering::SeqCst);
    Ok(())
}

async fn run_with_cached_verified_update<F, R>(
    verified_update: &std::sync::Mutex<Option<VerifiedUpdateArtifact>>,
    apply_fn: F,
) -> Result<R, String>
where
    F: FnOnce(VerifiedUpdateArtifact) -> Result<R, String> + Send + 'static,
    R: Send + 'static,
{
    let artifact = {
        let slot = verified_update.lock().unwrap_or_else(|e| e.into_inner());
        slot.clone()
            .ok_or_else(|| "No verified update package is ready to install.".to_string())?
    };

    let artifact_for_task = artifact.clone();
    let outcome = tokio::task::spawn_blocking(move || apply_fn(artifact_for_task))
        .await
        .map_err(|e| format!("Install task failed: {}", e))??;

    let mut slot = verified_update.lock().unwrap_or_else(|e| e.into_inner());
    if slot
        .as_ref()
        .map(|a| (a.tag.as_str(), a.sha256.as_str()))
        == Some((artifact.tag.as_str(), artifact.sha256.as_str()))
    {
        *slot = None;
    }
    Ok(outcome)
}

#[tauri::command]
pub async fn install_downloaded_update(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<UpdateInstallResult, String> {
    if state.is_update_downloading.load(Ordering::SeqCst) {
        return Err("An update download is currently in progress.".to_string());
    }
    if state
        .is_update_installing
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("An update installation is already in progress.".to_string());
    }
    let _guard = AtomicFlagResetGuard(state.is_update_installing.clone());
    if state.is_update_downloading.load(Ordering::SeqCst) {
        return Err("An update download is currently in progress.".to_string());
    }

    let outcome =
        run_with_cached_verified_update(&state.verified_update, |a| apply_verified_update(&a))
            .await?;

    if outcome.should_exit {
        let app_clone = app.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(350)).await;
            app_clone.exit(0);
        });
    }

    Ok(UpdateInstallResult {
        action: outcome.action,
        should_exit: outcome.should_exit,
        message: outcome.message,
        target_path: outcome.target_path,
    })
}

#[tauri::command]
pub fn get_app_version() -> String {
    // Dev builds (cargo/tauri debug profile — local machines and CI dev
    // artifacts alike) always report a "-dev" suffix so they're never
    // mistaken for a stable release. Release builds report the plain version.
    if cfg!(debug_assertions) {
        format!("{}-dev", env!("CARGO_PKG_VERSION"))
    } else {
        env!("CARGO_PKG_VERSION").to_string()
    }
}

#[tauri::command]
pub fn is_debug_build() -> bool {
    cfg!(debug_assertions)
}

#[tauri::command]
pub fn is_tray_available(state: tauri::State<AppState>) -> bool {
    state.tray_available.load(Ordering::Relaxed)
}

// -------------------------------------------------------------
// System Dialogs (via tauri-plugin-dialog)
// -------------------------------------------------------------

#[tauri::command]
pub async fn pick_upload_files(app: AppHandle) -> Vec<String> {
    use tokio::sync::oneshot;
    let (tx, rx) = oneshot::channel();
    app.dialog()
        .file()
        .set_title("Select Photos & Videos to Back Up")
        .pick_files(move |paths| {
            let res = paths
                .map(|list| list.into_iter().map(|p| p.to_string()).collect())
                .unwrap_or_default();
            let _ = tx.send(res);
        });
    rx.await.unwrap_or_default()
}

#[tauri::command]
pub async fn pick_upload_folder(app: AppHandle) -> String {
    use tokio::sync::oneshot;
    let (tx, rx) = oneshot::channel();
    app.dialog()
        .file()
        .set_title("Select Folder to Back Up")
        .pick_folder(move |path| {
            let res = path.map(|p| p.to_string()).unwrap_or_default();
            let _ = tx.send(res);
        });
    rx.await.unwrap_or_default()
}

#[tauri::command]
pub async fn pick_watched_folder(app: AppHandle) -> String {
    use tokio::sync::oneshot;
    let (tx, rx) = oneshot::channel();
    app.dialog()
        .file()
        .set_title("Select Folder to Watch")
        .pick_folder(move |path| {
            let res = path.map(|p| p.to_string()).unwrap_or_default();
            let _ = tx.send(res);
        });
    rx.await.unwrap_or_default()
}

// -------------------------------------------------------------
// Upload Orchestration & Events
// -------------------------------------------------------------

fn resolve_delete_policy(
    is_watched: bool,
    effective_dry_run: bool,
    pref_delete_from_host: bool,
    pref_trash_on_delete: bool,
    folder_delete_after_backup: Option<bool>,
) -> (bool, bool) {
    if is_watched {
        let delete = folder_delete_after_backup.unwrap_or(false) && !effective_dry_run;
        (delete, delete)
    } else {
        let delete = pref_delete_from_host && !effective_dry_run;
        (delete, delete && pref_trash_on_delete)
    }
}

fn filter_and_group_watched_files(
    files: Vec<String>,
    configs: &[lumen_core::config::WatchedFolderConfig],
    allow_disabled: bool,
) -> Vec<(Option<lumen_core::config::WatchedFolderConfig>, Vec<String>)> {
    let require_enabled = !allow_disabled;
    let mut group_order: Vec<Option<String>> = Vec::new();
    let mut groups: std::collections::HashMap<
        Option<String>,
        (Option<lumen_core::config::WatchedFolderConfig>, Vec<String>),
    > = std::collections::HashMap::new();

    for f in files {
        let matched = find_core_watched_folder_config_in_slice(&f, configs, require_enabled);
        if require_enabled && matched.is_none() {
            continue;
        }
        let key = matched.as_ref().map(|fc| fc.path.clone());
        if !groups.contains_key(&key) {
            group_order.push(key.clone());
            groups.insert(key.clone(), (matched, Vec::new()));
        }
        if let Some((_, bucket)) = groups.get_mut(&key) {
            bucket.push(f);
        }
    }

    group_order
        .into_iter()
        .filter_map(|k| groups.remove(&k))
        .filter(|(_, bucket)| !bucket.is_empty())
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub fn build_watched_pending_batches(
    files: Vec<String>,
    cfg: &lumen_core::config::Config,
    notify_watch_detected: bool,
    dry_run_override: Option<bool>,
    recursive_override: Option<bool>,
    source: &'static str,
    fallback_account_override: Option<&str>,
    allow_disabled_watched_folder: bool,
) -> Vec<PendingUploadBatch> {
    let grouped = filter_and_group_watched_files(
        files,
        &cfg.preferences.watched_folder_configs,
        allow_disabled_watched_folder,
    );
    grouped
        .into_iter()
        .map(|(folder_cfg, group_files)| {
            let resolved_account = folder_cfg
                .as_ref()
                .map(|fc| fc.account_email.trim())
                .filter(|s| !s.is_empty())
                .or_else(|| fallback_account_override.map(str::trim).filter(|s| !s.is_empty()))
                .or_else(|| Some(cfg.account.selected.trim()).filter(|s| !s.is_empty()))
                .map(str::to_string);
            PendingUploadBatch {
                files: group_files,
                is_watched: true,
                notify_watch_detected,
                dry_run_override,
                recursive_override,
                source,
                account_override: resolved_account,
                allow_disabled_watched_folder,
            }
        })
        .collect()
}

fn pop_next_ready_pending_batch(
    pending: &mut Vec<PendingUploadBatch>,
    cfg: &lumen_core::config::Config,
    watch_allowed: bool,
) -> Option<PendingUploadBatch> {
    if !cfg.preferences.watch_folders_enabled {
        pending.retain(|b| !b.is_watched || b.allow_disabled_watched_folder);
    }
    while let Some(idx) = pending
        .iter()
        .position(|b| !b.is_watched || b.allow_disabled_watched_folder || watch_allowed)
    {
        let mut batch = pending.remove(idx);
        if batch.is_watched && !batch.allow_disabled_watched_folder {
            batch.files.retain(|f| {
                find_core_watched_folder_config_in_slice(
                    f,
                    &cfg.preferences.watched_folder_configs,
                    true,
                )
                .is_some()
            });
            if batch.files.is_empty() {
                tracing::info!(
                    "Folder watcher: dropping queued batch because matched watched folders are disabled"
                );
                continue;
            }
        }
        return Some(batch);
    }
    None
}

pub fn drain_ready_pending_batches(app: &AppHandle, state: &AppState) {
    loop {
        if state.is_uploading.load(Ordering::SeqCst) {
            return;
        }

        let cfg = state.config_manager.get_config();
        let watch_allowed = cfg.preferences.watch_folders_enabled
            && (!cfg.preferences.schedule_enabled
                || lumen_core::safety::is_within_schedule(
                    cfg.preferences.schedule_start_hour,
                    cfg.preferences.schedule_end_hour,
                ))
            && (!cfg.preferences.pause_on_battery || !lumen_core::safety::is_running_on_battery());

        let next_batch = {
            let mut pending = state
                .pending_watch_files
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            pop_next_ready_pending_batch(&mut pending, &cfg, watch_allowed)
        };

        let Some(batch) = next_batch else {
            return;
        };

        match execute_upload_inner_full(
            batch.files,
            app.clone(),
            state.clone(),
            batch.is_watched,
            batch.notify_watch_detected,
            batch.dry_run_override,
            batch.recursive_override,
            batch.source,
            batch.account_override,
            batch.allow_disabled_watched_folder,
        ) {
            Ok(()) => {
                if state.is_uploading.load(Ordering::SeqCst) {
                    return;
                }
            }
            Err(e) => {
                tracing::warn!("Pending upload batch failed to start: {}", e);
                let _ = app.emit("upload:error", e);
            }
        }
    }
}

fn spawn_drain_pending_watch_files(app: AppHandle, state: AppState) {
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        drain_ready_pending_batches(&app, &state);
    });
}

pub fn execute_upload(
    files: Vec<String>,
    app: AppHandle,
    state: AppState,
    is_watched: bool,
    dry_run_override: Option<bool>,
    recursive_override: Option<bool>,
) -> Result<(), String> {
    execute_upload_inner(
        files,
        app,
        state,
        is_watched,
        is_watched,
        dry_run_override,
        recursive_override,
    )
}

pub fn execute_upload_inner(
    files: Vec<String>,
    app: AppHandle,
    state: AppState,
    is_watched: bool,
    notify_watch_detected: bool,
    dry_run_override: Option<bool>,
    recursive_override: Option<bool>,
) -> Result<(), String> {
    let source = if is_watched { "watched" } else { "manual" };
    execute_upload_inner_with_source(
        files,
        app,
        state,
        is_watched,
        notify_watch_detected,
        dry_run_override,
        recursive_override,
        source,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn execute_upload_inner_with_source(
    files: Vec<String>,
    app: AppHandle,
    state: AppState,
    is_watched: bool,
    notify_watch_detected: bool,
    dry_run_override: Option<bool>,
    recursive_override: Option<bool>,
    source: &'static str,
    account_override: Option<String>,
) -> Result<(), String> {
    execute_upload_inner_full(
        files,
        app,
        state,
        is_watched,
        notify_watch_detected,
        dry_run_override,
        recursive_override,
        source,
        account_override,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn execute_upload_inner_full(
    files: Vec<String>,
    app: AppHandle,
    state: AppState,
    is_watched: bool,
    notify_watch_detected: bool,
    dry_run_override: Option<bool>,
    recursive_override: Option<bool>,
    source: &'static str,
    account_override: Option<String>,
    allow_disabled_watched_folder: bool,
) -> Result<(), String> {
    if files.is_empty() {
        return Ok(());
    }

    if state
        .is_uploading
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        let cfg = state.config_manager.get_config();
        let new_batches = if is_watched {
            build_watched_pending_batches(
                files,
                &cfg,
                notify_watch_detected,
                dry_run_override,
                recursive_override,
                source,
                account_override.as_deref(),
                allow_disabled_watched_folder,
            )
        } else {
            let resolved_account = account_override
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    let sel = cfg.account.selected.trim();
                    (!sel.is_empty()).then(|| sel.to_string())
                });
            vec![PendingUploadBatch {
                files,
                is_watched: false,
                notify_watch_detected,
                dry_run_override,
                recursive_override,
                source,
                account_override: resolved_account,
                allow_disabled_watched_folder,
            }]
        };
        if !new_batches.is_empty() {
            let mut pending = state
                .pending_watch_files
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            pending.extend(new_batches);
        }
        if !state.is_uploading.load(Ordering::SeqCst) {
            drain_ready_pending_batches(&app, &state);
        }
        return Ok(());
    }

    let cfg = state.config_manager.get_config();
    let mut files = files;
    let mut matched_folder_cfg: Option<lumen_core::config::WatchedFolderConfig> = None;
    if is_watched {
        let grouped = filter_and_group_watched_files(
            files,
            &cfg.preferences.watched_folder_configs,
            allow_disabled_watched_folder,
        );
        let mut iter = grouped.into_iter();
        let Some((first_cfg, first_files)) = iter.next() else {
            tracing::info!(
                "Folder watcher: skipping batch because no files belong to an enabled watched folder"
            );
            state.is_uploading.store(false, Ordering::SeqCst);
            crate::tray::reset_upload_progress(&app);
            return Ok(());
        };
        matched_folder_cfg = first_cfg;
        files = first_files;

        let remaining: Vec<PendingUploadBatch> = iter
            .map(|(fc, g)| {
                let resolved_account = fc
                    .as_ref()
                    .map(|c| c.account_email.trim())
                    .filter(|s| !s.is_empty())
                    .or_else(|| account_override.as_deref().map(str::trim).filter(|s| !s.is_empty()))
                    .or_else(|| Some(cfg.account.selected.trim()).filter(|s| !s.is_empty()))
                    .map(str::to_string);
                PendingUploadBatch {
                    files: g,
                    is_watched: true,
                    notify_watch_detected,
                    dry_run_override,
                    recursive_override,
                    source,
                    account_override: resolved_account,
                    allow_disabled_watched_folder,
                }
            })
            .collect();
        if !remaining.is_empty() {
            let mut pending = state
                .pending_watch_files
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for (offset, b) in remaining.into_iter().enumerate() {
                let insert_at = offset.min(pending.len());
                pending.insert(insert_at, b);
            }
        }
    }

    state.upload_cancel.store(false, Ordering::SeqCst);
    state.upload_pause.store(false, Ordering::SeqCst);
    state.scan_cancel.store(false, Ordering::SeqCst);

    let mut account = account_override
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| cfg.account.selected.clone());

    let mut album_name = cfg.preferences.album_name.clone();
    let mut album_auto_mode = cfg.preferences.album_auto_mode;
    let mut recursive = recursive_override.unwrap_or(cfg.preferences.recursive);
    let effective_dry_run =
        dry_run_override.unwrap_or(if is_watched { false } else { cfg.preferences.dry_run });
    let (delete_from_host, trash_on_delete) = resolve_delete_policy(
        is_watched,
        effective_dry_run,
        cfg.preferences.delete_from_host,
        cfg.preferences.trash_on_delete,
        matched_folder_cfg.as_ref().map(|fc| fc.delete_after_backup),
    );
    let mut folder_rules: Option<FolderFilterRules> = None;

    if is_watched {
        if let Some(ref folder_cfg) = matched_folder_cfg {
            if !folder_cfg.account_email.is_empty() {
                account = folder_cfg.account_email.clone();
            }
            if folder_cfg.album_mode == "auto" {
                album_auto_mode = true;
                album_name = String::new();
            } else if folder_cfg.album_mode == "custom"
                && !folder_cfg.album_name_or_key.is_empty()
            {
                album_auto_mode = false;
                album_name = folder_cfg.album_name_or_key.clone();
            } else if folder_cfg.album_mode == "none" {
                album_auto_mode = false;
                album_name = String::new();
            }
            recursive = recursive_override.unwrap_or(folder_cfg.include_subfolders);
            folder_rules = Some(FolderFilterRules::from(folder_cfg));
        }
    } else if recursive_override.is_none() {
        // Auto-enable recursion when a folder is selected — but only when
        // the caller did not pass an explicit override (review dialog
        // toggle wins over this heuristic).
        for path in &files {
            if let Ok(m) = std::fs::metadata(path) {
                if m.is_dir() {
                    recursive = true;
                    break;
                }
            }
        }
    }

    if account.is_empty() {
        state.is_uploading.store(false, Ordering::SeqCst);
        crate::tray::reset_upload_progress(&app);
        return Err("No Google account selected for upload".to_string());
    }

    if let Err(msg) = check_account_blocked(&state, &account) {
        state.is_uploading.store(false, Ordering::SeqCst);
        crate::tray::reset_upload_progress(&app);
        return Err(msg);
    }

    state
        .config_manager
        .get_credential_for_account(Some(&account))
        .map_err(|e| {
            state.is_uploading.store(false, Ordering::SeqCst);
            crate::tray::reset_upload_progress(&app);
            format!("Could not retrieve credentials for {}: {}", account, e)
        })?;

    if notify_watch_detected {
        let _ = app.emit(
            "folder-watch:detected",
            serde_json::json!({
                "files": &files,
                "count": files.len(),
            }),
        );
    }

    crate::tray::refresh_tray_state(&app);

    let upload_cancel_flag = state.upload_cancel.clone();
    let scan_cancel_flag = state.scan_cancel.clone();
    let is_uploading_flag = state.is_uploading.clone();
    let active_upload_accounts = state.active_upload_accounts.clone();
    {
        let mut active_accts = active_upload_accounts
            .write()
            .unwrap_or_else(|e| e.into_inner());
        active_accts.clear();
        active_accts.insert(normalize_account_key(&account));
    }
    let active_accounts_guard = ActiveUploadAccountsGuard(active_upload_accounts.clone());
    let notify_on_complete = cfg.preferences.notify_on_complete;
    let backup_history = state.backup_history.clone();
    let config_manager = state.config_manager.clone();
    let upload_engine = state.upload_engine.clone();
    let logs = state.logs.clone();
    let log_seq = state.log_seq.clone();
    let run_id = format!(
        "run-{}-{}",
        now_epoch_ms(),
        state.run_seq.fetch_add(1, Ordering::Relaxed)
    );
    let app_clone = app.clone();
    let state_for_drain = state.clone();

    tokio::spawn(async move {
        let _upload_guard = AtomicFlagResetGuard(is_uploading_flag.clone());
        let _active_accounts_guard = active_accounts_guard;
        // Classify work
        let path_bufs: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
        let scan_opts = ScanOptions {
            recursive,
            filter_unsupported_files: !cfg.preferences.disable_unsupported_files_filter,
            exclude_pattern: cfg.preferences.exclude_pattern.clone(),
            folder_rules,
            ..Default::default()
        };

        // Combine upload_cancel and scan_cancel for scanning loop
        let scan_cancelled = Arc::new(AtomicBool::new(false));
        let scan_cancelled_thread = scan_cancelled.clone();
        let uc = upload_cancel_flag.clone();
        let sc = scan_cancel_flag.clone();
        let cancel_poll = tokio::spawn(async move {
            while !uc.load(Ordering::Relaxed) && !sc.load(Ordering::Relaxed) && !scan_cancelled_thread.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            scan_cancelled_thread.store(true, Ordering::SeqCst);
        });

        let app_for_scan = app_clone.clone();
        let scan_cancelled_blocking = scan_cancelled.clone();
        let live_photo_opts = LivePhotoClassificationOptions {
            enabled: cfg.preferences.pair_live_photos,
            skip_incomplete: cfg.preferences.skip_incomplete_live_photos,
            ignore_apple_metadata: false,
            default_account: account.clone(),
        };

        let scan_classify_result = tokio::task::spawn_blocking(move || {
            let scanned_files = scan_directories_incremental(
                &path_bufs,
                &scan_opts,
                scan_cancelled_blocking,
                move |p| {
                    let _ = app_for_scan.emit("scan:progress", serde_json::json!({
                        "filesFound": p.files_found,
                        "currentDirectory": p.current_directory,
                        "isScanning": p.is_scanning,
                    }));
                },
            )?;
            Ok::<_, String>(classify_upload_work(&scanned_files, &live_photo_opts))
        })
        .await
        .map_err(|e| format!("Scan task failed: {}", e))
        .and_then(|res| res);

        let (mut items, preflight_warnings) = match scan_classify_result {
            Ok(res) => {
                cancel_poll.abort();
                res
            }
            Err(e) => {
                cancel_poll.abort();
                tracing::error!("Scan error: {}", e);
                if e.contains("cancelled") {
                    let _ = app_clone.emit("scan:cancelled", ());
                }
                let _ = app_clone.emit("uploadStop", ());
                drop(_upload_guard);
                crate::tray::reset_upload_progress(&app_clone);
                spawn_drain_pending_watch_files(app_clone.clone(), state_for_drain.clone());
                return;
            }
        };

        // For watched folder triggers, ensure each work item maps to its watched folder's account
        // and drop items whose folder was disabled mid-scan for background watcher batches.
        if is_watched {
            let mut kept_items = Vec::with_capacity(items.len());
            for mut item in items {
                let primary = item.primary_path().to_string_lossy().into_owned();
                let folder_cfg = find_core_watched_folder_config_for_path_inner(
                    &primary,
                    &state,
                    !allow_disabled_watched_folder,
                );
                if !allow_disabled_watched_folder && folder_cfg.is_none() {
                    continue;
                }
                if let Some(folder_cfg) = folder_cfg {
                    if !folder_cfg.account_email.is_empty() {
                        match &mut item {
                            lumen_core::livephoto::UploadWorkItem::Single { account_email, .. } => {
                                *account_email = folder_cfg.account_email;
                            }
                            lumen_core::livephoto::UploadWorkItem::LivePhoto { account_email, .. } => {
                                *account_email = folder_cfg.account_email;
                            }
                        }
                    }
                }
                kept_items.push(item);
            }
            items = kept_items;

            // Re-check per-account block status after per-item reassignment
            let mut blocked_accounts_logged = std::collections::HashSet::new();
            items.retain(|item| {
                let item_account = item.account_email();
                match check_account_blocked(&state, item_account) {
                    Ok(()) => true,
                    Err(msg) => {
                        let key = normalize_account_key(item_account);
                        if blocked_accounts_logged.insert(key) {
                            tracing::warn!(
                                "Skipping watched-folder items for blocked account {}: {}",
                                item_account,
                                msg
                            );
                        }
                        false
                    }
                }
            });
            if items.is_empty() {
                let _ = app_clone.emit("uploadStop", ());
                drop(_active_accounts_guard);
                drop(_upload_guard);
                crate::tray::reset_upload_progress(&app_clone);
                spawn_drain_pending_watch_files(app_clone.clone(), state_for_drain.clone());
                return;
            }
            {
                let mut active_accts = active_upload_accounts
                    .write()
                    .unwrap_or_else(|e| e.into_inner());
                active_accts.clear();
                for item in &items {
                    let key = normalize_account_key(item.account_email());
                    if !key.is_empty() {
                        active_accts.insert(key);
                    }
                }
            }
        }

        let (event_tx, mut event_rx) = tokio::sync::mpsc::channel::<UploadEvent>(100);

        let upload_opts = UploadOptions {
            threads: cfg.preferences.upload_threads,
            saver: cfg.preferences.saver,
            use_quota: cfg.preferences.use_quota,
            recursive,
            force_upload: cfg.preferences.force_upload,
            delete_from_host,
            trash_on_delete,
            pair_live_photos: cfg.preferences.pair_live_photos,
            skip_incomplete_live_photos: cfg.preferences.skip_incomplete_live_photos,
            update_existing_photos_to_live: cfg.preferences.update_existing_photos_to_live,
            ignore_apple_metadata: false,
            set_date_from_filename: cfg.preferences.set_date_from_filename,
            timestamp_source: Some(cfg.preferences.effective_timestamp_source()),
            disable_unsupported_files_filter: cfg.preferences.disable_unsupported_files_filter,
            exclude_pattern: cfg.preferences.exclude_pattern.clone(),
            use_local_hash_cache: cfg.preferences.use_local_hash_cache,
            upload_speed_limit_kbps: cfg.preferences.upload_speed_limit_kbps,
            album_name,
            album_auto_mode,
            custom_endpoint_base: std::env::var("LUMEN_API_ENDPOINT")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            dry_run: effective_dry_run,
            schedule_enabled: cfg.preferences.schedule_enabled,
            schedule_start_hour: cfg.preferences.schedule_start_hour,
            schedule_end_hour: cfg.preferences.schedule_end_hour,
            pause_on_battery: cfg.preferences.pause_on_battery,
        };

        let is_dry_run_batch = upload_opts.dry_run;
        let run_album_label = if upload_opts.album_auto_mode {
            "Auto".to_string()
        } else {
            upload_opts.album_name.clone()
        };

        let config_mgr_for_events = config_manager.clone();
        let engine = upload_engine;

        struct RunSummaryAccum {
            batch_started: bool,
            started_at_ms: i64,
            total_bytes: u64,
            uploaded: usize,
            skipped: usize,
            failed: usize,
        }

        let event_handle = tokio::spawn({
            let app_clone = app_clone.clone();
            let logs = logs.clone();
            let log_seq = log_seq.clone();
            let run_id = run_id.clone();
            let config_mgr_for_events = config_mgr_for_events.clone();
            let account_blocked_slot = state_for_drain.account_blocked.clone();
            let hist_for_events = backup_history.clone();
            let run_account = account.clone();
            let run_album = run_album_label.clone();
            let mut pending_warnings = Some(preflight_warnings);
            async move {
                let mut accum = RunSummaryAccum {
                    batch_started: false,
                    started_at_ms: now_epoch_ms(),
                    total_bytes: 0,
                    uploaded: 0,
                    skipped: 0,
                    failed: 0,
                };
                let mut total_items_count = 0usize;
                let mut completed_items_count = 0usize;
                let mut completed_bytes_sum = 0u64;
                let mut worker_bytes: std::collections::HashMap<usize, u64> =
                    std::collections::HashMap::new();
                let mut last_sample_time = std::time::Instant::now();
                let mut last_sample_bytes = 0u64;
                let mut smoothed_speed_mbps = 0.0f64;
                let mut last_history_emit = std::time::Instant::now();

                while let Some(ev) = event_rx.recv().await {
                    match ev {
                        UploadEvent::BatchStart { total_items, total_bytes } => {
                            accum.batch_started = true;
                            accum.started_at_ms = now_epoch_ms();
                            accum.total_bytes = total_bytes.max(0) as u64;
                            total_items_count = total_items;
                            last_sample_time = std::time::Instant::now();

                            if let Some(ref hist) = hist_for_events {
                                let _ = hist.start_run(&NewBackupRun {
                                    id: run_id.clone(),
                                    account_email: run_account.clone(),
                                    album_name: run_album.clone(),
                                    source: source.to_string(),
                                    status: if is_dry_run_batch { "DRY_RUN" } else { "RUNNING" }
                                        .to_string(),
                                    total_count: total_items,
                                    total_bytes: accum.total_bytes,
                                    started_at_ms: accum.started_at_ms,
                                });
                                let _ = app_clone.emit("history:updated", ());
                                last_history_emit = std::time::Instant::now();
                            }

                            crate::tray::update_upload_progress(&app_clone, 0, total_items, 0.0);
                            crate::tray::refresh_tray_state(&app_clone);

                            let _ = app_clone.emit(
                                "uploadStart",
                                UploadBatchStart {
                                    total: total_items,
                                    total_bytes: total_bytes as u64,
                                    is_dry_run: is_dry_run_batch,
                                },
                            );
                            let _ = app_clone.emit("uploadTotalBytes", total_bytes);
                            if let Some(warnings) = pending_warnings.take() {
                                for w in warnings {
                                    let _ = app_clone.emit(
                                        "uploadWarning",
                                        crate::models::PreflightWarning {
                                            paths: w.paths.into_iter().map(|p| p.to_string_lossy().to_string()).collect(),
                                            code: w.code,
                                            message: w.message,
                                        },
                                    );
                                }
                            }
                        }
                        UploadEvent::FileCompleted(res) => {
                            let file_name = res.path.file_name()
                                .map(|f| f.to_string_lossy().to_string())
                                .unwrap_or_default();
                            let path_str = res.path.to_string_lossy().to_string();
                            let is_error = res.is_error;
                            let skipped = res.skipped;
                            let error_message = if res.error_message.is_empty() { None } else { Some(res.error_message.clone()) };
                            let skip_reason = if res.skip_reason.is_empty() { None } else { Some(res.skip_reason.clone()) };

                            completed_items_count = completed_items_count.saturating_add(1);
                            let size_u64 = res.size_bytes.max(0) as u64;
                            let dur_u64 = res.duration_ms.max(0) as u64;
                            if is_error {
                                accum.failed = accum.failed.saturating_add(1);
                            } else if skipped {
                                accum.skipped = accum.skipped.saturating_add(1);
                            } else {
                                accum.uploaded = accum.uploaded.saturating_add(1);
                                completed_bytes_sum = completed_bytes_sum.saturating_add(size_u64);
                            }

                            let item_account = if res.account_email.is_empty() {
                                run_account.clone()
                            } else {
                                res.account_email.clone()
                            };
                            if let Some(ref hist) = hist_for_events {
                                let item_status = if is_error {
                                    "FAILED"
                                } else if skipped {
                                    "SKIPPED"
                                } else {
                                    "UPLOADED"
                                };
                                let _ = hist.record_item(&NewBackupItem {
                                    run_id: run_id.clone(),
                                    account_email: item_account.clone(),
                                    file_path: path_str.clone(),
                                    file_name: file_name.clone(),
                                    status: item_status.to_string(),
                                    media_key: res.media_key.clone(),
                                    error_message: res.error_message.clone(),
                                    skip_reason: res.skip_reason.clone(),
                                    album_name: run_album.clone(),
                                    size_bytes: size_u64,
                                    duration_ms: dur_u64,
                                    timestamp_ms: now_epoch_ms(),
                                });
                                if last_history_emit.elapsed() >= Duration::from_secs(2) {
                                    let _ = app_clone.emit("history:updated", ());
                                    last_history_emit = std::time::Instant::now();
                                }
                            }

                            crate::tray::update_upload_progress(
                                &app_clone,
                                completed_items_count,
                                total_items_count,
                                smoothed_speed_mbps,
                            );

                            let res_model = crate::models::FileUploadResult {
                                media_key: res.media_key.clone(),
                                is_error: res.is_error,
                                is_live_photo: res.is_live_photo,
                                skipped: res.skipped,
                                skip_code: res.skip_code.clone(),
                                skip_reason: res.skip_reason.clone(),
                                error_message: res.error_message.clone(),
                                path: path_str.clone(),
                                paths: res.paths.iter().map(|p| p.to_string_lossy().to_string()).collect(),
                                duration_ms: Some(dur_u64),
                                size_bytes: Some(size_u64),
                            };
                            let _ = app_clone.emit("FileStatus", &res_model);

                            let log_id = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_millis();
                            let seq = log_seq.fetch_add(1, Ordering::Relaxed);
                            let log_entry = LogEntry {
                                id: format!("log-{}-{}", log_id, seq),
                                timestamp: chrono_iso(),
                                level: if is_error { "ERROR".to_string() } else { "INFO".to_string() },
                                category: "Upload".to_string(),
                                account_email: item_account,
                                run_id: Some(run_id.clone()),
                                file_name: Some(file_name),
                                file_path: Some(path_str),
                                size_bytes: Some(size_u64),
                                duration_ms: Some(dur_u64),
                                outcome: if is_error { Some("FAILED".to_string()) } else if skipped { Some("SKIPPED".to_string()) } else { Some("UPLOADED".to_string()) },
                                user_message: error_message.clone().or_else(|| skip_reason.clone()),
                                ..Default::default()
                            };
                            {
                                let mut log_guard = logs.write().unwrap_or_else(|e| e.into_inner());
                                log_guard.push(log_entry.clone());
                                const MAX_LOGS: usize = 5000;
                                if log_guard.len() > MAX_LOGS {
                                    let excess = log_guard.len() - MAX_LOGS;
                                    log_guard.drain(0..excess);
                                }
                            }
                            let _ = app_clone.emit("log:entry", log_entry);
                        }
                        UploadEvent::ThreadProgress(status) => {
                            let active_bytes = if matches!(status.status.as_str(), "uploading" | "finalizing") {
                                status.bytes_uploaded.max(0) as u64
                            } else {
                                0
                            };
                            worker_bytes.insert(status.worker_id, active_bytes);
                            let in_flight_total: u64 = worker_bytes.values().copied().sum();
                            let total_up = completed_bytes_sum.saturating_add(in_flight_total);
                            let dt = last_sample_time.elapsed().as_secs_f64();
                            if dt >= 0.5 {
                                let delta = total_up.saturating_sub(last_sample_bytes) as f64;
                                let inst_mbps = (delta / (1024.0 * 1024.0)) / dt;
                                smoothed_speed_mbps = if smoothed_speed_mbps <= 0.01 {
                                    inst_mbps
                                } else {
                                    0.6 * smoothed_speed_mbps + 0.4 * inst_mbps
                                };
                                last_sample_time = std::time::Instant::now();
                                last_sample_bytes = total_up;
                                crate::tray::update_upload_progress(
                                    &app_clone,
                                    completed_items_count,
                                    total_items_count,
                                    smoothed_speed_mbps,
                                );
                            }

                            let status_model = crate::models::ThreadStatus {
                                worker_id: status.worker_id,
                                status: status.status,
                                file_path: status.file_path,
                                file_name: status.file_name,
                                message: status.message,
                                bytes_uploaded: status.bytes_uploaded.max(0) as u64,
                                bytes_total: status.bytes_total.max(0) as u64,
                                attempt: status.attempt,
                            };
                            let _ = app_clone.emit("ThreadStatus", status_model);
                        }
                        UploadEvent::AlbumProgress {
                            album_name,
                            items_added,
                            total_items,
                            album_keys,
                            is_complete,
                        } => {
                            let status_model = crate::models::AlbumStatus {
                                album_name: album_name.clone(),
                                items_added,
                                total_items,
                                album_keys,
                                is_complete,
                            };
                            let _ = app_clone.emit("albumProgress", &status_model);
                            if is_complete {
                                let _ = app_clone.emit("albumComplete", &status_model);
                            }
                        }
                        UploadEvent::AlbumError { album_name, error } => {
                            let error_model = crate::models::AlbumError {
                                album_name,
                                error,
                            };
                            let _ = app_clone.emit("albumError", error_model);
                        }
                        UploadEvent::AccountBlocked {
                            reason,
                            email,
                            message,
                            resume_at,
                        } => {
                            let blocked_ev = AccountBlockedEvent {
                                reason,
                                email,
                                message,
                                resume_at,
                            };
                            let key = normalize_account_key(&blocked_ev.email);
                            account_blocked_slot
                                .write()
                                .unwrap_or_else(|e| e.into_inner())
                                .insert(key, blocked_ev.clone());
                            let _ = app_clone.emit("account:blocked", blocked_ev);
                        }
                        UploadEvent::BatchComplete { uploaded, skipped, failed } => {
                            accum.uploaded = uploaded;
                            accum.skipped = skipped;
                            accum.failed = failed;
                            if notify_on_complete {
                                let locale = config_mgr_for_events.get_config().preferences.locale;
                                let (title, body) = format_batch_complete_notification(&locale, uploaded, skipped, failed);
                                let _ = app_clone.notification()
                                    .builder()
                                    .title(title)
                                    .body(body)
                                    .show();
                            }
                        }
                    }
                }
                if let Some(warnings) = pending_warnings.take() {
                    for w in warnings {
                        let _ = app_clone.emit(
                            "uploadWarning",
                            crate::models::PreflightWarning {
                                paths: w.paths.into_iter().map(|p| p.to_string_lossy().to_string()).collect(),
                                code: w.code,
                                message: w.message,
                            },
                        );
                    }
                }
                accum
            }
        });

        let _ = engine.run_upload(items, upload_opts, event_tx).await;
        if let Ok(accum) = event_handle.await {
            if accum.batch_started {
                if let Some(ref hist) = backup_history {
                    let finished_ms = now_epoch_ms();
                    let status = if is_dry_run_batch {
                        "DRY_RUN"
                    } else if upload_cancel_flag.load(Ordering::Relaxed) {
                        "CANCELLED"
                    } else if accum.failed == 0 {
                        "COMPLETED"
                    } else if accum.uploaded == 0 && accum.skipped == 0 && accum.failed > 0 {
                        "FAILED"
                    } else {
                        "PARTIAL"
                    };
                    let _ = hist.finish_run(&FinishBackupRun {
                        id: run_id.clone(),
                        status: status.to_string(),
                        uploaded_count: accum.uploaded,
                        skipped_count: accum.skipped,
                        failed_count: accum.failed,
                        total_bytes: accum.total_bytes,
                        duration_ms: finished_ms.saturating_sub(accum.started_at_ms).max(0) as u64,
                        finished_at_ms: finished_ms,
                    });
                    let _ = app_clone.emit("history:updated", ());
                }
            }
        }

        let _ = app_clone.emit("uploadStop", ());
        drop(_active_accounts_guard);
        drop(_upload_guard);
        crate::tray::reset_upload_progress(&app_clone);

        spawn_drain_pending_watch_files(app_clone.clone(), state_for_drain.clone());
    });

    Ok(())
}

#[tauri::command]
pub async fn start_upload(
    files: Vec<String>,
    dry_run: Option<bool>,
    recursive: Option<bool>,
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    execute_upload_inner(files, app, (*state).clone(), false, false, dry_run, recursive)
}

#[tauri::command]
pub async fn start_watched_folder_upload(
    folder_path: String,
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let trimmed = folder_path.trim().to_string();
    if trimmed.is_empty() {
        return Err("Watched folder path cannot be empty".to_string());
    }
    if !Path::new(&trimmed).is_dir() {
        return Err(format!("'{}' is not an accessible directory", trimmed));
    }
    let recursive_override = find_watched_folder_config_for_path_inner(&trimmed, &state, false)
        .map(|fc| fc.include_subfolders);
    execute_upload_inner_full(
        vec![trimmed],
        app,
        (*state).clone(),
        true,
        false,
        None,
        recursive_override,
        "watched",
        None,
        true,
    )
}

#[tauri::command]
pub fn set_dry_run(v: bool, state: tauri::State<AppState>) -> Result<(), String> {
    state.config_manager.update(|cfg| {
        cfg.preferences.dry_run = v;
    })
}

#[tauri::command]
pub fn cancel_upload(app: AppHandle, state: tauri::State<AppState>) {
    state.upload_cancel.store(true, Ordering::SeqCst);
    state.scan_cancel.store(true, Ordering::SeqCst);
    crate::tray::refresh_tray_state(&app);
}

#[tauri::command]
pub fn pause_upload(app: AppHandle, state: tauri::State<AppState>) {
    state.upload_pause.store(true, Ordering::SeqCst);
    crate::tray::refresh_tray_state(&app);
}

#[tauri::command]
pub fn resume_upload(app: AppHandle, state: tauri::State<AppState>) {
    state.upload_pause.store(false, Ordering::SeqCst);
    crate::tray::refresh_tray_state(&app);
}

#[tauri::command]
pub fn is_upload_paused(state: tauri::State<AppState>) -> bool {
    state.upload_pause.load(Ordering::Relaxed)
}

#[tauri::command]
pub fn cancel_scan(state: tauri::State<AppState>) {
    state.review_scan_cancel.store(true, Ordering::SeqCst);
}

#[tauri::command]
pub async fn scan_for_review(
    files: Vec<String>,
    recursive: Option<bool>,
    state: tauri::State<'_, AppState>,
) -> Result<ReviewSummary, String> {
    let cfg = state.config_manager.get_config();
    state.review_scan_cancel.store(false, Ordering::SeqCst);
    let review_scan_cancel = state.review_scan_cancel.clone();

    tokio::task::spawn_blocking(move || {
        let has_folder = files.iter().any(|f| {
            std::fs::metadata(f)
                .map(|m| m.is_dir())
                .unwrap_or(false)
        });
        let recursive = recursive.unwrap_or(cfg.preferences.recursive || has_folder);
        let path_bufs: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
        let scan_opts = ScanOptions {
            recursive,
            filter_unsupported_files: !cfg.preferences.disable_unsupported_files_filter,
            exclude_pattern: cfg.preferences.exclude_pattern.clone(),
            ..Default::default()
        };

        let scanned_files = scan_directories_incremental(
            &path_bufs,
            &scan_opts,
            review_scan_cancel,
            |_| {},
        )?;

        let live_photo_opts = LivePhotoClassificationOptions {
            enabled: cfg.preferences.pair_live_photos,
            skip_incomplete: cfg.preferences.skip_incomplete_live_photos,
            ignore_apple_metadata: false,
            default_account: cfg.account.selected.clone(),
        };
        let (items, _) = classify_upload_work(&scanned_files, &live_photo_opts);

        let mut review_items = Vec::new();
        let mut total_bytes = 0u64;

        for item in items {
            let p = item.primary_path();
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let path = p.to_string_lossy().to_string();
            let size_bytes: u64 = item
                .all_paths()
                .iter()
                .filter_map(|ap| std::fs::metadata(ap).ok())
                .map(|m| m.len())
                .sum();
            total_bytes += size_bytes;
            review_items.push(ReviewItem {
                name,
                path,
                size_bytes,
            });
        }

        let total_count = review_items.len();
        Ok(ReviewSummary {
            items: review_items,
            total_count,
            total_bytes,
            has_folder,
        })
    })
    .await
    .map_err(|e| format!("Review scan failed: {}", e))?
}

#[tauri::command]
pub fn is_started_minimized(state: tauri::State<AppState>) -> bool {
    state.start_minimized.load(Ordering::Relaxed)
}

#[tauri::command]
pub fn app_ready(window: Window, state: tauri::State<AppState>) {
    state.initial_show_done.store(true, Ordering::SeqCst);
    if state.start_minimized.swap(false, Ordering::SeqCst) {
        let tray_available = state.tray_available.load(Ordering::Relaxed);
        let minimize_to_tray = state
            .config_manager
            .get_config()
            .preferences
            .minimize_to_tray;
        if !(tray_available && minimize_to_tray) {
            let _ = window.show();
            let _ = window.minimize();
        }
        return;
    }
    let _ = window.show();
    let _ = window.set_focus();
}

fn format_batch_complete_notification(
    locale: &str,
    uploaded: usize,
    skipped: usize,
    failed: usize,
) -> (&'static str, String) {
    match locale {
        "id" => (
            "Pencadangan Selesai",
            format!(
                "Selesai: {} dicadangkan, {} dilewati, {} gagal.",
                uploaded, skipped, failed
            ),
        ),
        "ja" => (
            "バックアップ完了",
            format!(
                "完了: {}件成功、{}件スキップ、{}件失敗",
                uploaded, skipped, failed
            ),
        ),
        "es" => (
            "Copia de seguridad completada",
            format!(
                "Terminado: {} completados, {} omitidos, {} fallidos.",
                uploaded, skipped, failed
            ),
        ),
        _ => (
            "Backup Complete",
            format!(
                "Finished: {} completed, {} skipped, {} failed.",
                uploaded, skipped, failed
            ),
        ),
    }
}

fn format_test_notification(locale: &str) -> (&'static str, &'static str) {
    match locale {
        "id" => ("Lumen", "Pencadangan batch selesai (notifikasi uji coba)"),
        "ja" => ("Lumen", "バックアップバッチが完了しました（テスト通知）"),
        "es" => ("Lumen", "Lote de copia completado (notificación de prueba)"),
        _ => ("Lumen", "Backup batch complete (test notification)"),
    }
}

pub fn format_update_available_notification(locale: &str, latest_version: &str) -> (&'static str, String) {
    let ver = latest_version.trim_start_matches(['v', 'V']);
    match locale {
        "id" => (
            "Pembaruan Tersedia",
            format!("Lumen v{} tersedia untuk diunduh.", ver),
        ),
        "ja" => (
            "アップデート利用可能",
            format!("Lumen v{} をダウンロードできます。", ver),
        ),
        "es" => (
            "Actualización disponible",
            format!("Lumen v{} está listo para descargar.", ver),
        ),
        _ => (
            "Update Available",
            format!("Lumen v{} is ready to download.", ver),
        ),
    }
}

pub fn notify_update_available(app: &AppHandle, locale: &str, latest_version: &str) {
    let (title, body) = format_update_available_notification(locale, latest_version);
    let _ = app
        .notification()
        .builder()
        .title(title)
        .body(body)
        .show();
}

#[tauri::command]
pub fn test_notification(
    title: Option<String>,
    body: Option<String>,
    app: AppHandle,
    state: tauri::State<AppState>,
) {
    let cfg = state.config_manager.get_config();
    let (default_title, default_body) = format_test_notification(&cfg.preferences.locale);
    let final_title = title
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| default_title.to_string());
    let final_body = body
        .filter(|b| !b.trim().is_empty())
        .unwrap_or_else(|| default_body.to_string());

    let _ = app
        .notification()
        .builder()
        .title(final_title)
        .body(final_body)
        .show();
}

// -------------------------------------------------------------
// Window & System Runtime Helpers
// -------------------------------------------------------------

#[tauri::command]
pub fn open_url(app: AppHandle, url: String) -> Result<(), String> {
    let trimmed = url.trim();
    let parsed = url::Url::parse(trimmed).map_err(|e| format!("Invalid URL: {}", e))?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err("Only http/https URLs are permitted to be opened".to_string());
    }
    if parsed.host_str().is_none() {
        return Err("URL must specify a valid host".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("URLs containing embedded credentials are not permitted".to_string());
    }
    app.opener().open_url(parsed.as_str(), None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_resizable(window: Window, resizable: bool) -> Result<(), String> {
    window.set_resizable(resizable).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_min_size(window: Window, width: f64, height: f64) -> Result<(), String> {
    window
        .set_min_size(Some(tauri::LogicalSize::new(width, height)))
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn center_window(window: Window) -> Result<(), String> {
    window.center().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_title(window: Window, title: String) -> Result<(), String> {
    window.set_title(&title).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn clipboard_set_text(text: String) -> Result<(), String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    clipboard.set_text(text).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn clipboard_get_text() -> String {
    match arboard::Clipboard::new() {
        Ok(mut clipboard) => clipboard.get_text().unwrap_or_default(),
        Err(e) => {
            tracing::warn!("Failed to access clipboard: {}", e);
            String::new()
        }
    }
}

#[tauri::command]
pub fn open_devtools(app: AppHandle) {
    #[cfg(debug_assertions)]
    if let Some(w) = app.get_webview_window("main") {
        w.open_devtools();
    }
    #[cfg(not(debug_assertions))]
    let _ = app;
}

#[tauri::command]
pub fn toggle_devtools(app: AppHandle) {
    #[cfg(debug_assertions)]
    if let Some(w) = app.get_webview_window("main") {
        if w.is_devtools_open() {
            w.close_devtools();
        } else {
            w.open_devtools();
        }
    }
    #[cfg(not(debug_assertions))]
    let _ = app;
}

#[tauri::command]
pub fn log_frontend(level: String, message: String) {
    println!("[FRONTEND {}] {}", level, message);
}

#[tauri::command]
pub fn get_account_for_path(file_path: String, state: tauri::State<AppState>) -> String {
    if let Some(cfg) = get_watched_folder_config_for_path(file_path, state.clone()) {
        if !cfg.account_email.is_empty() {
            return cfg.account_email;
        }
    }
    state.config_manager.get_config().account.selected
}

#[tauri::command]
pub fn credential_needs_token_binding(auth_string: String) -> bool {
    let pairs: std::collections::HashMap<String, String> = url::form_urlencoded::parse(auth_string.as_bytes())
        .into_owned()
        .collect();
    if let Some(tb) = pairs.get("token_binding_alias") {
        if !tb.is_empty() {
            return false;
        }
    }
    (pairs.get("assertion_jwt").map(|s| !s.is_empty()).unwrap_or(false))
        || (pairs.get("check_tb_upgrade_eligible").map(|s| !s.is_empty()).unwrap_or(false))
}

#[tauri::command]
pub fn add_token_binding_alias_from_adb(_email: String) -> Result<(), String> {
    Err("ADB token binding extraction is not supported in this version. Please sign in with Embedded Setup instead.".to_string())
}

#[tauri::command]
pub async fn get_matugen_status(dark: Option<bool>) -> crate::matugen::MatugenStatus {
    #[cfg(target_os = "linux")]
    {
        let prefer_dark = dark.unwrap_or(true);
        crate::matugen::linux::set_prefer_dark_mode(prefer_dark);
        tokio::task::spawn_blocking(move || {
            if let Some((path, colors)) =
                crate::matugen::linux::find_active_color_source_for_mode(prefer_dark)
            {
                crate::matugen::MatugenStatus {
                    supported: true,
                    available: true,
                    active_path: Some(path.to_string_lossy().to_string()),
                    colors: Some(colors),
                }
            } else {
                let has_cli = std::path::Path::new("/usr/bin/matugen").exists()
                    || std::process::Command::new("which")
                        .arg("matugen")
                        .output()
                        .map(|o| o.status.success())
                        .unwrap_or(false);
                crate::matugen::MatugenStatus {
                    supported: true,
                    available: has_cli,
                    active_path: None,
                    colors: None,
                }
            }
        })
        .await
        .unwrap_or(crate::matugen::MatugenStatus {
            supported: true,
            available: false,
            active_path: None,
            colors: None,
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = dark;
        crate::matugen::non_linux::get_status()
    }
}

#[tauri::command]
pub async fn get_matugen_colors(
    dark: Option<bool>,
) -> Option<std::collections::HashMap<String, String>> {
    #[cfg(target_os = "linux")]
    {
        let prefer_dark = dark.unwrap_or(true);
        crate::matugen::linux::set_prefer_dark_mode(prefer_dark);
        tokio::task::spawn_blocking(move || {
            crate::matugen::linux::find_active_color_source_for_mode(prefer_dark)
                .map(|(_, colors)| colors)
        })
        .await
        .ok()
        .flatten()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = dark;
        None
    }
}

#[tauri::command]
pub async fn reload_matugen_colors(
    dark: Option<bool>,
) -> Option<std::collections::HashMap<String, String>> {
    get_matugen_colors(dark).await
}

fn chrono_iso() -> String {
    let now = std::time::SystemTime::now();
    let dt: chrono::DateTime<chrono::Utc> = now.into();
    dt.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

// -------------------------------------------------------------
// External File / "Send to Lumen" Arg Forwarding
// -------------------------------------------------------------

const MAX_LAUNCH_FILE_PATHS: usize = 5000;

pub fn extract_launch_file_paths(args: &[String], cwd: Option<&Path>) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for raw in args {
        if out.len() >= MAX_LAUNCH_FILE_PATHS {
            break;
        }
        if raw.trim().is_empty() || raw.contains('\0') {
            continue;
        }
        if raw == "--minimized" || raw == "--silent" || raw.starts_with("-psn_") {
            continue;
        }

        let raw_path = Path::new(raw);
        let candidate = if raw_path.is_absolute() {
            raw_path.to_path_buf()
        } else if let Some(base) = cwd {
            base.join(raw_path)
        } else {
            raw_path.to_path_buf()
        };

        let meta = match std::fs::symlink_metadata(&candidate) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.file_type().is_symlink() || (!meta.is_file() && !meta.is_dir()) {
            continue;
        }
        if raw.starts_with('-') && !candidate.exists() {
            continue;
        }

        let resolved = std::fs::canonicalize(&candidate).unwrap_or(candidate);
        let clean = strip_windows_verbatim_prefix(&resolved.to_string_lossy());
        let dedup_key = if cfg!(any(windows, target_os = "macos")) {
            clean.to_lowercase()
        } else {
            clean.clone()
        };
        if seen.insert(dedup_key) {
            out.push(clean);
        }
    }

    out
}

pub fn forward_external_files(app: &AppHandle, paths: Vec<String>) {
    if paths.is_empty() {
        return;
    }

    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }

    let Some(state) = app.try_state::<AppState>() else {
        return;
    };

    let mut pending_guard = state
        .pending_launch_files
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if !state.external_files_listener_ready.load(Ordering::SeqCst) {
        let mut seen: std::collections::HashSet<String> = pending_guard
            .iter()
            .map(|p| {
                if cfg!(any(windows, target_os = "macos")) {
                    p.to_lowercase()
                } else {
                    p.clone()
                }
            })
            .collect();
        for p in paths {
            if pending_guard.len() >= MAX_LAUNCH_FILE_PATHS {
                break;
            }
            let key = if cfg!(any(windows, target_os = "macos")) {
                p.to_lowercase()
            } else {
                p.clone()
            };
            if seen.insert(key) {
                pending_guard.push(p);
            }
        }
    } else {
        drop(pending_guard);
        let _ = app.emit(
            "external-files-opened",
            FilesDroppedEvent {
                files: paths,
                drop_zone: "external".to_string(),
            },
        );
    }
}

#[tauri::command]
pub fn take_pending_launch_files(state: tauri::State<AppState>) -> Vec<String> {
    let mut pending = state
        .pending_launch_files
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    state
        .external_files_listener_ready
        .store(true, Ordering::SeqCst);
    std::mem::take(&mut *pending)
}

// -------------------------------------------------------------
// Safe User-Level OS Context Menu ("Upload with Lumen")
// -------------------------------------------------------------

#[cfg(windows)]
const CONTEXT_MENU_REG_KEY: &str = if cfg!(debug_assertions) {
    "UploadWithLumenDev"
} else {
    "UploadWithLumen"
};
#[cfg(any(windows, target_os = "linux"))]
const CONTEXT_MENU_LABEL: &str = if cfg!(debug_assertions) {
    "Upload with Lumen Dev"
} else {
    "Upload with Lumen"
};
#[cfg(target_os = "linux")]
const CONTEXT_MENU_DESKTOP_FILENAME: &str = if cfg!(debug_assertions) {
    "lumen-dev-send.desktop"
} else {
    "lumen-send.desktop"
};
#[cfg(target_os = "linux")]
const CONTEXT_MENU_ICON_NAME: &str = if cfg!(debug_assertions) {
    "lumen-dev"
} else {
    "lumen"
};

#[cfg(target_os = "linux")]
fn linux_applications_dir() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var("XDG_DATA_HOME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        return Some(PathBuf::from(xdg).join("applications"));
    }
    if let Some(home) = std::env::var("HOME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        return Some(PathBuf::from(home).join(".local").join("share").join("applications"));
    }
    None
}

#[tauri::command]
pub fn is_context_menu_supported() -> bool {
    cfg!(any(windows, target_os = "linux"))
}

#[tauri::command]
pub fn get_context_menu_enabled() -> bool {
    #[cfg(windows)]
    {
        use winreg::enums::*;
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let file_cmd = format!("Software\\Classes\\*\\shell\\{}\\command", CONTEXT_MENU_REG_KEY);
        let dir_cmd = format!(
            "Software\\Classes\\Directory\\shell\\{}\\command",
            CONTEXT_MENU_REG_KEY
        );
        hkcu.open_subkey(&file_cmd).is_ok() && hkcu.open_subkey(&dir_cmd).is_ok()
    }
    #[cfg(target_os = "linux")]
    {
        linux_applications_dir()
            .map(|dir| dir.join(CONTEXT_MENU_DESKTOP_FILENAME).is_file())
            .unwrap_or(false)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        false
    }
}

#[tauri::command]
pub fn set_context_menu_enabled(enabled: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        use winreg::enums::*;
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if enabled {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let exe_str = strip_windows_verbatim_prefix(&exe.to_string_lossy());
            let icon_val = format!("{},0", exe_str);
            let cmd_val = format!("\"{}\" \"%1\"", exe_str);
            for scope in ["*", "Directory"] {
                let shell_path = format!("Software\\Classes\\{}\\shell\\{}", scope, CONTEXT_MENU_REG_KEY);
                let (shell_key, _) = hkcu.create_subkey(&shell_path).map_err(|e| e.to_string())?;
                shell_key
                    .set_value("", &CONTEXT_MENU_LABEL)
                    .map_err(|e| e.to_string())?;
                shell_key
                    .set_value("Icon", &icon_val)
                    .map_err(|e| e.to_string())?;

                let cmd_path = format!("{}\\command", shell_path);
                let (cmd_key, _) = hkcu.create_subkey(&cmd_path).map_err(|e| e.to_string())?;
                cmd_key.set_value("", &cmd_val).map_err(|e| e.to_string())?;
            }
        } else {
            for scope in ["*", "Directory"] {
                let shell_path = format!("Software\\Classes\\{}\\shell\\{}", scope, CONTEXT_MENU_REG_KEY);
                let _ = hkcu.delete_subkey_all(&shell_path);
            }
        }
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        let dir = linux_applications_dir().ok_or_else(|| {
            "Neither XDG_DATA_HOME nor HOME is set; cannot configure desktop context menu"
                .to_string()
        })?;
        let desktop_file = dir.join(CONTEXT_MENU_DESKTOP_FILENAME);
        refuse_if_symlink(&desktop_file)?;
        if enabled {
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let launch_path = resolve_linux_launch_path()?;
            let escaped_exe = launch_path
                .to_string_lossy()
                .chars()
                .filter(|c| !c.is_control())
                .fold(String::new(), |mut acc, c| {
                    match c {
                        '\\' => acc.push_str("\\\\"),
                        '"' => acc.push_str("\\\""),
                        '$' => acc.push_str("\\$"),
                        '`' => acc.push_str("\\`"),
                        '%' => acc.push_str("%%"),
                        other => acc.push(other),
                    }
                    acc
                });
            let desktop_entry = format!(
                "[Desktop Entry]\nType=Application\nName={}\nComment=Upload photos and videos with Lumen\nExec=\"{}\" %F\nIcon={}\nTerminal=false\nNoDisplay=false\nMimeType=image/*;video/*;inode/directory;\nCategories=Utility;Graphics;\n",
                CONTEXT_MENU_LABEL, escaped_exe, CONTEXT_MENU_ICON_NAME
            );
            std::fs::write(&desktop_file, desktop_entry).map_err(|e| e.to_string())?;
        } else if desktop_file.exists() {
            std::fs::remove_file(&desktop_file).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        if enabled {
            Err("Context menu integration is not supported on this platform".to_string())
        } else {
            Ok(())
        }
    }
}

// -------------------------------------------------------------
// Persistent SQLite Backup History Commands
// -------------------------------------------------------------

fn run_record_to_summary(r: lumen_core::history::BackupRunRecord) -> BackupRunSummary {
    BackupRunSummary {
        id: r.id,
        account_email: r.account_email,
        album_name: r.album_name,
        source: r.source,
        status: r.status,
        total_count: r.total_count,
        uploaded_count: r.uploaded_count,
        skipped_count: r.skipped_count,
        failed_count: r.failed_count,
        total_bytes: r.total_bytes,
        duration_ms: r.duration_ms,
        started_at: r.started_at,
        started_at_ms: r.started_at_ms,
        finished_at: r.finished_at,
        finished_at_ms: r.finished_at_ms,
    }
}

fn item_record_to_model(i: lumen_core::history::BackupItemRecord) -> BackupHistoryItem {
    BackupHistoryItem {
        id: i.id,
        run_id: i.run_id,
        account_email: i.account_email,
        file_path: i.file_path,
        file_name: i.file_name,
        status: i.status,
        media_key: i.media_key,
        error_message: i.error_message,
        skip_reason: i.skip_reason,
        album_name: i.album_name,
        size_bytes: i.size_bytes,
        duration_ms: i.duration_ms,
        timestamp: i.timestamp,
        timestamp_ms: i.timestamp_ms,
    }
}

#[tauri::command]
pub async fn get_backup_history(
    limit: Option<usize>,
    offset: Option<usize>,
    search: Option<String>,
    status_filter: Option<String>,
    account_email: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<BackupHistoryResponse, String> {
    let Some(hist) = state.backup_history.clone() else {
        return Ok(BackupHistoryResponse {
            runs: Vec::new(),
            total_runs: 0,
            total_uploaded: 0,
            total_skipped: 0,
            total_failed: 0,
        });
    };

    tokio::task::spawn_blocking(move || {
        let page = hist
            .query_runs(&HistoryQuery {
                account_email,
                search,
                status_filter,
                limit: limit.unwrap_or(50),
                offset: offset.unwrap_or(0),
            })
            .map_err(|e| e.to_string())?;
        Ok(BackupHistoryResponse {
            runs: page.runs.into_iter().map(run_record_to_summary).collect(),
            total_runs: page.total_runs,
            total_uploaded: page.stats.total_uploaded,
            total_skipped: page.stats.total_skipped,
            total_failed: page.stats.total_failed,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_backup_run_items(
    run_id: String,
    status_filter: Option<String>,
    search: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
    state: tauri::State<'_, AppState>,
) -> Result<BackupRunItemsResponse, String> {
    let Some(hist) = state.backup_history.clone() else {
        return Ok(BackupRunItemsResponse {
            items: Vec::new(),
            total_items: 0,
        });
    };

    tokio::task::spawn_blocking(move || {
        let page = hist
            .query_run_items(
                &run_id,
                status_filter.as_deref(),
                search.as_deref(),
                limit.unwrap_or(200),
                offset.unwrap_or(0),
            )
            .map_err(|e| e.to_string())?;
        Ok(BackupRunItemsResponse {
            items: page.items.into_iter().map(item_record_to_model).collect(),
            total_items: page.total_items,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn delete_backup_run(
    run_id: String,
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<bool, String> {
    let Some(hist) = state.backup_history.clone() else {
        return Ok(false);
    };
    let deleted = tokio::task::spawn_blocking(move || hist.delete_run(&run_id))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    if deleted {
        let _ = app.emit("history:updated", ());
    }
    Ok(deleted)
}

#[tauri::command]
pub async fn clear_backup_history(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<usize, String> {
    state.logs.write().unwrap_or_else(|e| e.into_inner()).clear();
    let count = if let Some(hist) = state.backup_history.clone() {
        tokio::task::spawn_blocking(move || hist.clear_history(None))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?
    } else {
        0
    };
    let _ = app.emit("history:updated", ());
    Ok(count)
}

#[tauri::command]
pub fn reveal_in_folder(file_path: String, app: AppHandle) -> Result<(), String> {
    let trimmed = file_path.trim();
    if trimmed.is_empty() || trimmed.contains('\0') || trimmed.chars().any(|c| c.is_control()) {
        return Err("Invalid file path".to_string());
    }
    if trimmed.starts_with("\\\\") || trimmed.starts_with("//") {
        return Err("UNC paths are not allowed".to_string());
    }
    let p = Path::new(trimmed);
    if !p.is_absolute() {
        return Err("File path must be absolute".to_string());
    }
    #[cfg(windows)]
    if p.components().any(|c| {
        matches!(
            c,
            std::path::Component::Prefix(prefix)
                if matches!(
                    prefix.kind(),
                    std::path::Prefix::UNC(..) | std::path::Prefix::VerbatimUNC(..)
                )
        )
    }) {
        return Err("UNC paths are not allowed".to_string());
    }
    if std::fs::symlink_metadata(p).is_ok() {
        return app.opener().reveal_item_in_dir(p).map_err(|e| e.to_string());
    }
    if let Some(parent) = p.parent() {
        if let Ok(parent_meta) = std::fs::symlink_metadata(parent) {
            if parent_meta.is_dir() && !parent_meta.file_type().is_symlink() {
                #[cfg(target_os = "macos")]
                if parent
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.to_ascii_lowercase().ends_with(".app"))
                    .unwrap_or(false)
                {
                    return Err("Refusing to open macOS application bundle".to_string());
                }
                return app
                    .opener()
                    .open_path(parent.to_string_lossy().as_ref(), None::<&str>)
                    .map_err(|e| e.to_string());
            }
        }
    }
    Err("File or parent folder no longer exists on disk".to_string())
}

fn group_retry_run_items_by_account(
    run_meta: Option<&lumen_core::history::BackupRunRecord>,
    failed_items: Vec<lumen_core::history::BackupItemRecord>,
    config_manager: &ConfigManager,
) -> Result<Vec<(String, Vec<String>)>, String> {
    let fallback_account = run_meta
        .map(|r| r.account_email.trim())
        .unwrap_or("");
    let mut order: Vec<String> = Vec::new();
    let mut display_accounts: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    let mut groups: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    let mut seen: std::collections::HashSet<(String, String)> = std::collections::HashSet::new();

    for item in failed_items {
        let trimmed = item.file_path.trim();
        if trimmed.is_empty() || trimmed.contains('\0') || trimmed.chars().any(|c| c.is_control()) {
            continue;
        }
        let p = Path::new(trimmed);
        let Ok(meta) = std::fs::symlink_metadata(p) else {
            continue;
        };
        if !meta.is_file() || meta.file_type().is_symlink() {
            continue;
        }

        let raw_account = if !item.account_email.trim().is_empty() {
            item.account_email.trim()
        } else {
            fallback_account
        };
        if raw_account.is_empty() {
            return Err(
                "Cannot retry failed files: missing account email for one or more history items."
                    .to_string(),
            );
        }
        let validated_account =
            resolve_retry_history_account_override(Some(raw_account.to_string()), config_manager)?
                .ok_or_else(|| {
                    "Cannot retry failed files: missing account email for one or more history items."
                        .to_string()
                })?;

        let acct_key = normalize_account_key(&validated_account);
        let path_key = if cfg!(any(windows, target_os = "macos")) {
            trimmed.to_lowercase()
        } else {
            trimmed.to_string()
        };
        if seen.insert((acct_key.clone(), path_key)) {
            if !groups.contains_key(&acct_key) {
                order.push(acct_key.clone());
                display_accounts.insert(acct_key.clone(), validated_account);
                groups.insert(acct_key.clone(), Vec::new());
            }
            if let Some(bucket) = groups.get_mut(&acct_key) {
                bucket.push(trimmed.to_string());
            }
        }
    }

    if order.is_empty() {
        return Err("No retryable failed files found on disk for this batch".to_string());
    }

    let mut result = Vec::with_capacity(order.len());
    for acct_key in order {
        if let (Some(acct), Some(paths)) =
            (display_accounts.remove(&acct_key), groups.remove(&acct_key))
        {
            result.push((acct, paths));
        }
    }
    Ok(result)
}

#[tauri::command]
pub async fn retry_run_failures(
    run_id: String,
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<usize, String> {
    let Some(hist) = state.backup_history.clone() else {
        return Err("Backup history is unavailable".to_string());
    };

    let run_id_clone = run_id.clone();
    let (run_meta, failed_items) = tokio::task::spawn_blocking(move || {
        let run = hist.get_run(&run_id_clone).map_err(|e| e.to_string())?;
        let items = hist
            .get_failed_items_for_run(&run_id_clone)
            .map_err(|e| e.to_string())?;
        Ok::<_, String>((run, items))
    })
    .await
    .map_err(|e| e.to_string())??;

    let groups =
        group_retry_run_items_by_account(run_meta.as_ref(), failed_items, &state.config_manager)?;
    let total_count: usize = groups.iter().map(|(_, paths)| paths.len()).sum();

    for (account_email, retry_paths) in groups {
        execute_upload_inner_with_source(
            retry_paths,
            app.clone(),
            (*state).clone(),
            false,
            false,
            None,
            None,
            "retry",
            Some(account_email),
        )?;
    }
    Ok(total_count)
}

fn resolve_retry_history_account_override(
    account_email: Option<String>,
    config_manager: &ConfigManager,
) -> Result<Option<String>, String> {
    let Some(acct) = account_email
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };
    config_manager
        .get_credential_for_account(Some(&acct))
        .map_err(|e| format!("Could not retrieve credentials for {}: {}", acct, e))?;
    Ok(Some(acct))
}

#[tauri::command]
pub async fn retry_history_item(
    file_path: String,
    account_email: Option<String>,
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let trimmed = file_path.trim().to_string();
    if trimmed.is_empty() || trimmed.contains('\0') || trimmed.chars().any(|c| c.is_control()) {
        return Err("Invalid file path".to_string());
    }
    let p = Path::new(&trimmed);
    let meta = std::fs::symlink_metadata(p)
        .map_err(|_| "File no longer exists on disk".to_string())?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err("Path is not a regular file on disk".to_string());
    }
    let account_override =
        resolve_retry_history_account_override(account_email, &state.config_manager)?;
    execute_upload_inner_with_source(
        vec![trimmed],
        app,
        (*state).clone(),
        false,
        false,
        None,
        None,
        "retry",
        account_override,
    )
}

// -------------------------------------------------------------
// Reclaimable Space, Hash Cache Inspector, & Diagnostics
// -------------------------------------------------------------

fn validate_non_empty_clean_path(raw: &str, label: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') || trimmed.chars().any(|c| c.is_control()) {
        return Err(format!("Invalid {}", label));
    }
    Ok(trimmed.to_string())
}

fn resolve_required_account_email(raw_email: &str, state: &AppState) -> Result<String, String> {
    let trimmed = raw_email.trim();
    let resolved = if trimmed.is_empty() {
        state.config_manager.get_config().account.selected.trim().to_string()
    } else {
        trimmed.to_string()
    };
    if resolved.is_empty() {
        return Err("No Google account selected".to_string());
    }
    Ok(resolved)
}

fn filter_paths_within_watched_roots(
    paths: &[PathBuf],
    watched_roots: &[PathBuf],
) -> Result<(Vec<PathBuf>, usize, Vec<String>), String> {
    if watched_roots.is_empty() {
        return Err(
            "Folder path is required when no watched folders are configured.".to_string(),
        );
    }

    let mut canon_roots = Vec::new();
    for root in watched_roots {
        if let Ok(meta) = std::fs::symlink_metadata(root) {
            if meta.is_dir() && !meta.file_type().is_symlink() {
                if let Ok(canon) = std::fs::canonicalize(root) {
                    canon_roots.push(canon);
                }
            }
        }
    }

    if canon_roots.is_empty() {
        return Err("No accessible watched folder directories found.".to_string());
    }

    let mut allowed_paths = Vec::new();
    let mut skipped_count = 0usize;
    let mut errors = Vec::new();

    for path in paths {
        let meta = match std::fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(e) => {
                skipped_count += 1;
                errors.push(format!("Skipped '{}': {}", path.display(), e));
                continue;
            }
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            skipped_count += 1;
            errors.push(format!(
                "Skipped '{}': not a regular non-symlink file",
                path.display()
            ));
            continue;
        }
        let canon_p = match std::fs::canonicalize(path) {
            Ok(c) => c,
            Err(e) => {
                skipped_count += 1;
                errors.push(format!("Skipped '{}': {}", path.display(), e));
                continue;
            }
        };
        if canon_roots
            .iter()
            .any(|root| core_path_starts_with(&canon_p, root))
        {
            allowed_paths.push(canon_p);
        } else {
            skipped_count += 1;
            errors.push(format!(
                "Skipped '{}': path is outside configured watched folders",
                path.display()
            ));
        }
    }

    Ok((allowed_paths, skipped_count, errors))
}

#[tauri::command]
pub async fn scan_reclaimable_space(
    folder_path: String,
    account_email: String,
    include_subfolders: bool,
    state: tauri::State<'_, AppState>,
) -> Result<ReclaimableSpaceScan, String> {
    let clean_folder = validate_non_empty_clean_path(&folder_path, "folder path")?;
    let resolved_email = resolve_required_account_email(&account_email, &state)?;
    let Some(cache) = state.hash_cache.clone() else {
        return Err("Local hash cache is unavailable".to_string());
    };

    tokio::task::spawn_blocking(move || {
        lumen_core::reclaim::scan_reclaimable_space(
            Path::new(&clean_folder),
            &resolved_email,
            include_subfolders,
            &cache,
        )
    })
    .await
    .map_err(|e| format!("Reclaimable space scan task failed: {}", e))?
}

fn decode_standard_base64(input: &str) -> Result<Vec<u8>, String> {
    let bytes = input.trim().as_bytes();
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if !bytes.len().is_multiple_of(4) {
        return Err("Invalid base64 length".to_string());
    }
    let val = |b: u8| -> Result<u8, String> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'),
            b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err(format!("Invalid base64 character '{}'", b as char)),
        }
    };
    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    for (idx, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
        let is_last = (idx + 1) * 4 == bytes.len();
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        if chunk[2] == b'=' {
            if !is_last || chunk[3] != b'=' {
                return Err("Invalid base64 padding".to_string());
            }
            out.push((a << 2) | (b >> 4));
        } else if chunk[3] == b'=' {
            if !is_last {
                return Err("Invalid base64 padding".to_string());
            }
            let c = val(chunk[2])?;
            out.push((a << 2) | (b >> 4));
            out.push((b << 4) | (c >> 2));
        } else {
            let c = val(chunk[2])?;
            let d = val(chunk[3])?;
            out.push((a << 2) | (b >> 4));
            out.push((b << 4) | (c >> 2));
            out.push((c << 6) | d);
        }
    }
    Ok(out)
}

fn is_unc_path_str(raw: &str) -> bool {
    if raw.starts_with("\\\\") || raw.starts_with("//") {
        return true;
    }
    #[cfg(windows)]
    {
        return Path::new(raw).components().any(|c| {
            matches!(
                c,
                std::path::Component::Prefix(prefix)
                    if matches!(
                        prefix.kind(),
                        std::path::Prefix::UNC(..) | std::path::Prefix::VerbatimUNC(..)
                    )
            )
        });
    }
    #[cfg(not(windows))]
    false
}

fn is_root_or_top_level_dir(path: &Path) -> bool {
    let stripped = strip_windows_verbatim_prefix(&path.to_string_lossy());
    Path::new(&stripped).components().count() <= 2
}

fn validate_reclaim_allowed_root(raw: &str) -> Result<PathBuf, String> {
    let clean = validate_non_empty_clean_path(raw, "folder path")?;
    if is_unc_path_str(&clean) {
        return Err("UNC paths are not allowed for folder path".to_string());
    }
    let p = PathBuf::from(&clean);
    if !p.is_absolute() {
        return Err("Folder path must be an absolute path".to_string());
    }
    if is_root_or_top_level_dir(&p) {
        return Err(format!(
            "Refusing to operate on filesystem root or top-level system directory '{}'",
            p.display()
        ));
    }
    let meta = std::fs::symlink_metadata(&p)
        .map_err(|e| format!("Failed to inspect allowed root '{}': {}", p.display(), e))?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "Allowed root '{}' cannot be a symbolic link",
            p.display()
        ));
    }
    if !meta.is_dir() {
        return Err(format!("Allowed root '{}' is not a directory", p.display()));
    }
    let canon = std::fs::canonicalize(&p)
        .map_err(|e| format!("Failed to canonicalize allowed root '{}': {}", p.display(), e))?;
    if is_unc_path_str(&canon.to_string_lossy()) || is_root_or_top_level_dir(&canon) {
        return Err(format!(
            "Refusing to operate on filesystem root or top-level system directory '{}'",
            p.display()
        ));
    }
    Ok(p)
}

#[tauri::command]
pub async fn free_up_space(
    paths: Vec<String>,
    account_email: String,
    folder_path: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<FreeUpSpaceResult, String> {
    let resolved_email = resolve_required_account_email(&account_email, &state)?;
    let Some(cache) = state.hash_cache.clone() else {
        return Err("Local hash cache is unavailable".to_string());
    };

    let clean_paths: Vec<PathBuf> = paths
        .iter()
        .map(|p| validate_non_empty_clean_path(p, "file path").map(PathBuf::from))
        .collect::<Result<Vec<_>, _>>()?;

    let allowed_root = match folder_path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Some(validate_reclaim_allowed_root(raw)?),
        None => None,
    };

    let watched_roots: Vec<PathBuf> = if allowed_root.is_none() {
        let roots: Vec<PathBuf> = state
            .config_manager
            .get_config()
            .preferences
            .watched_folder_configs
            .into_iter()
            .map(|c| PathBuf::from(c.path))
            .collect();
        if roots.is_empty() {
            return Err(
                "Folder path is required when no watched folders are configured.".to_string(),
            );
        }
        roots
    } else {
        Vec::new()
    };

    let cfg = state.config_manager.get_config();
    let cred = state
        .config_manager
        .get_credential_for_account(Some(&resolved_email))
        .map_err(|e| format!("Could not retrieve credentials for {}: {}", resolved_email, e))?;

    let api_opts = ApiOptions {
        account: resolved_email.clone(),
        proxy: cfg.preferences.proxy,
        saver: cfg.preferences.saver,
        use_quota: cfg.preferences.use_quota,
        speed_limit_kbps: cfg.preferences.upload_speed_limit_kbps,
        custom_endpoint_base: std::env::var("LUMEN_API_ENDPOINT")
            .ok()
            .filter(|s| !s.trim().is_empty()),
    };
    let mut api = Api::new(api_opts, &cred)
        .map_err(|e| format!("Failed to initialize Google Photos API for {}: {}", resolved_email, e))?;
    api.set_token_manager(TokenManager::new(&resolved_email));

    let handle = tokio::runtime::Handle::current();

    tokio::task::spawn_blocking(move || {
        let verify_remote = |sha1_b64: &str, _media_key: &str| -> Result<bool, String> {
            let sha1_bytes = decode_standard_base64(sha1_b64)
                .map_err(|e| format!("Invalid cached SHA-1 hash '{}': {}", sha1_b64, e))?;
            let media_key = handle
                .block_on(api.find_remote_media_by_hash(&sha1_bytes))
                .map_err(|e| format!("Remote backup verification failed: {}", e))?;
            Ok(media_key.is_some())
        };

        if let Some(root) = allowed_root {
            lumen_core::reclaim::free_up_space_with_remote_verifier(
                &clean_paths,
                &resolved_email,
                &cache,
                Some(&root),
                verify_remote,
            )
        } else {
            let (allowed_paths, pre_skipped, mut pre_errors) =
                filter_paths_within_watched_roots(&clean_paths, &watched_roots)?;
            if allowed_paths.is_empty() {
                return Ok(FreeUpSpaceResult {
                    trashed_count: 0,
                    freed_bytes: 0,
                    skipped_count: pre_skipped,
                    errors: pre_errors,
                });
            }
            let mut res = lumen_core::reclaim::free_up_space_with_remote_verifier(
                &allowed_paths,
                &resolved_email,
                &cache,
                None,
                verify_remote,
            )?;
            res.skipped_count = res.skipped_count.saturating_add(pre_skipped);
            pre_errors.extend(res.errors);
            res.errors = pre_errors;
            Ok(res)
        }
    })
    .await
    .map_err(|e| format!("Free up space task failed: {}", e))?
}

#[tauri::command]
pub async fn search_hash_entries(
    account_email: Option<String>,
    query: String,
    limit: usize,
    offset: usize,
    state: tauri::State<'_, AppState>,
) -> Result<HashCacheSearchResult, String> {
    let resolved_email = account_email
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| state.config_manager.get_config().account.selected.trim().to_string());

    if resolved_email.is_empty() {
        return Ok(HashCacheSearchResult {
            entries: Vec::new(),
            total_count: 0,
        });
    }

    let Some(ref cache) = state.hash_cache else {
        return Ok(HashCacheSearchResult {
            entries: Vec::new(),
            total_count: 0,
        });
    };

    cache
        .search_hash_entries_async(Some(&resolved_email), &query, limit, offset)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_hash_entries(
    account_email: String,
    targets: Vec<String>,
    state: tauri::State<'_, AppState>,
) -> Result<usize, String> {
    let resolved_email = resolve_required_account_email(&account_email, &state)?;
    let Some(ref cache) = state.hash_cache else {
        return Ok(0);
    };

    cache
        .delete_hash_entries_async(&resolved_email, &targets)
        .await
        .map_err(|e| e.to_string())
}

fn has_native_webview_runtime() -> bool {
    #[cfg(target_os = "linux")]
    {
        const WEBKIT_LIBS: &[&str] = &[
            "/usr/lib/libwebkit2gtk-4.1.so.0",
            "/usr/lib/x86_64-linux-gnu/libwebkit2gtk-4.1.so.0",
            "/usr/lib64/libwebkit2gtk-4.1.so.0",
            "/usr/lib/aarch64-linux-gnu/libwebkit2gtk-4.1.so.0",
            "/usr/lib/libwebkit2gtk-4.0.so.37",
            "/usr/lib/x86_64-linux-gnu/libwebkit2gtk-4.0.so.37",
        ];
        WEBKIT_LIBS.iter().any(|p| Path::new(p).exists())
    }
    #[cfg(target_os = "windows")]
    {
        for env_key in ["ProgramFiles(x86)", "ProgramFiles", "LocalAppData"] {
            if let Some(base) = std::env::var_os(env_key) {
                let wv_dir = PathBuf::from(base)
                    .join("Microsoft")
                    .join("EdgeWebView")
                    .join("Application");
                if wv_dir.is_dir() {
                    return true;
                }
            }
        }
        false
    }
    #[cfg(target_os = "macos")]
    {
        Path::new("/System/Library/Frameworks/WebKit.framework").exists()
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        false
    }
}

fn build_browser_diagnostics_summary() -> (bool, String) {
    let browser_path = cdp::find_chromium_browser();
    let browser_name = cdp::get_supported_browser_name();
    let webview_ready = has_native_webview_runtime();

    match (browser_path, webview_ready) {
        (Some(path), true) => (
            true,
            format!(
                "{} detected ({}) and native WebView runtime ready",
                browser_name,
                path.display()
            ),
        ),
        (Some(path), false) => (
            true,
            format!(
                "{} detected ({}); native WebView runtime not found in standard paths",
                browser_name,
                path.display()
            ),
        ),
        (None, true) => (
            true,
            "Native WebView runtime ready (no standalone Chromium binary detected)".to_string(),
        ),
        (None, false) => (
            false,
            "No Chromium-family binary or native WebView runtime detected".to_string(),
        ),
    }
}

#[tauri::command]
pub async fn run_diagnostics(
    state: tauri::State<'_, AppState>,
) -> Result<DiagnosticsReport, String> {
    let browser_summary = tokio::task::spawn_blocking(build_browser_diagnostics_summary)
        .await
        .map_err(|e| format!("Browser diagnostics probe failed: {}", e))?;

    let mut opts = DiagnosticsOptions::new(state.config_manager.clone(), get_app_version());
    opts.browser_summary = Some(browser_summary);
    Ok(lumen_core::diagnostics::run_diagnostics(&opts).await)
}

#[tauri::command]
pub fn format_diagnostics_report(report: DiagnosticsReport) -> Result<String, String> {
    Ok(lumen_core::diagnostics::format_diagnostics_report(&report))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_launch_file_paths_filters_flags_missing_symlinks_and_dedups() {
        let dir = tempfile::tempdir().unwrap();
        let file_a = dir.path().join("photo_a.jpg");
        let file_b = dir.path().join("photo_b.png");
        let sub_dir = dir.path().join("Album");
        std::fs::write(&file_a, b"a").unwrap();
        std::fs::write(&file_b, b"b").unwrap();
        std::fs::create_dir(&sub_dir).unwrap();

        #[cfg(unix)]
        let link_path = {
            let lp = dir.path().join("link.jpg");
            std::os::unix::fs::symlink(&file_a, &lp).unwrap();
            lp
        };

        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut raw_args = vec![
            String::new(),
            "   ".to_string(),
            "--minimized".to_string(),
            "--silent".to_string(),
            "-psn_0_12345".to_string(),
            "--nonexistent-flag".to_string(),
            "photo_a.jpg".to_string(),
            file_a.to_string_lossy().to_string(),
            "missing.jpg".to_string(),
            "Album".to_string(),
            file_b.to_string_lossy().to_string(),
            "bad\0path.jpg".to_string(),
        ];
        #[cfg(unix)]
        raw_args.push(link_path.to_string_lossy().to_string());

        let extracted = extract_launch_file_paths(&raw_args, Some(dir.path()));
        assert_eq!(extracted.len(), 3);
        assert!(extracted.iter().any(|p| p.ends_with("photo_a.jpg")));
        assert!(extracted.iter().any(|p| p.ends_with("Album")));
        assert!(extracted.iter().any(|p| p.ends_with("photo_b.png")));
    }

    #[test]
    fn test_paths_equal_and_starts_with_verbatim_windows_style() {
        let a = Path::new(r"\\?\C:\Users\Rei\Pictures\Camera");
        let b = Path::new(r"C:\Users\Rei\Pictures\Camera\");
        let child = Path::new(r"\\?\C:\Users\Rei\Pictures\Camera\2026\img.jpg");
        let sibling = Path::new(r"C:\Users\Rei\Pictures\Camera2\img.jpg");

        if cfg!(windows) {
            assert!(paths_equal(a, b));
            assert!(path_starts_with_case_insensitive(child, b));
            assert!(!path_starts_with_case_insensitive(sibling, b));
        }

        let clean = strip_windows_verbatim_prefix(r"\\?\C:\Users\Rei\photo.jpg");
        assert_eq!(clean, r"C:\Users\Rei\photo.jpg");
        let clean_unc = strip_windows_verbatim_prefix(r"\\?\UNC\server\share\photo.jpg");
        assert_eq!(clean_unc, r"\\server\share\photo.jpg");
    }

    #[test]
    fn test_media_filter_parse_and_stringify() {
        assert_eq!(parse_media_filter("").unwrap(), MediaFilter::All);
        assert_eq!(parse_media_filter("all").unwrap(), MediaFilter::All);
        assert_eq!(parse_media_filter("PHOTOS_ONLY").unwrap(), MediaFilter::PhotosOnly);
        assert_eq!(parse_media_filter("videos_only").unwrap(), MediaFilter::VideosOnly);
        assert_eq!(parse_media_filter("skip_raw").unwrap(), MediaFilter::SkipRaw);
        assert!(parse_media_filter("raw_only").is_err());

        assert_eq!(media_filter_to_string(MediaFilter::All), "all");
        assert_eq!(media_filter_to_string(MediaFilter::PhotosOnly), "photos_only");
        assert_eq!(media_filter_to_string(MediaFilter::VideosOnly), "videos_only");
        assert_eq!(media_filter_to_string(MediaFilter::SkipRaw), "skip_raw");
    }

    #[test]
    fn test_timestamp_source_parse_and_stringify() {
        assert_eq!(
            parse_timestamp_source("auto_metadata").unwrap(),
            TimestampSource::AutoMetadata
        );
        assert_eq!(
            parse_timestamp_source("filename_only").unwrap(),
            TimestampSource::FilenameOnly
        );
        assert_eq!(
            parse_timestamp_source("FILE_MTIME").unwrap(),
            TimestampSource::FileMtime
        );
        assert!(parse_timestamp_source("").is_err());
        assert!(parse_timestamp_source("exif_only").is_err());

        assert_eq!(
            timestamp_source_to_string(TimestampSource::AutoMetadata),
            "auto_metadata"
        );
        assert_eq!(
            timestamp_source_to_string(TimestampSource::FilenameOnly),
            "filename_only"
        );
        assert_eq!(
            timestamp_source_to_string(TimestampSource::FileMtime),
            "file_mtime"
        );
    }

    #[test]
    fn test_watched_folder_config_roundtrip_and_rule_validation() {
        let core = lumen_core::config::WatchedFolderConfig {
            path: "/photos/Camera".to_string(),
            account_email: "alice@example.com".to_string(),
            enabled: true,
            include_subfolders: true,
            album_mode: "custom".to_string(),
            album_name_or_key: "AF1QipTestKey".to_string(),
            media_filter: MediaFilter::SkipRaw,
            include_extensions: vec!["jpg".to_string(), "png".to_string()],
            exclude_patterns: vec!["*.tmp".to_string(), "*/Screenshots/*".to_string()],
            min_file_size_bytes: Some(1024),
            max_file_size_bytes: Some(10_485_760),
            delete_after_backup: true,
        };

        let model = core_watched_folder_to_model(&core);
        assert_eq!(model.media_filter, "skip_raw");
        assert_eq!(model.include_extensions, vec!["jpg", "png"]);
        assert_eq!(model.exclude_patterns, vec!["*.tmp", "*/Screenshots/*"]);
        assert_eq!(model.min_file_size_bytes, Some(1024));
        assert_eq!(model.max_file_size_bytes, Some(10_485_760));
        assert!(model.delete_after_backup);

        // JSON camelCase roundtrip
        let json = serde_json::to_string(&model).unwrap();
        assert!(json.contains("\"includeExtensions\":[\"jpg\",\"png\"]"));
        let parsed: WatchedFolderConfig = serde_json::from_str(&json).unwrap();
        let back_to_core = model_watched_folder_to_core(&parsed).unwrap();
        assert_eq!(back_to_core, core);
        assert!(validate_folder_rules(&back_to_core).is_ok());

        // Normalization & validation when preparing to save
        let mut raw_ext = model.clone();
        raw_ext.include_extensions = vec![" .JPG ".to_string(), "jpg".to_string(), "Png".to_string()];
        let prepared = prepare_watched_folder_config_for_save(&raw_ext).unwrap();
        assert_eq!(prepared.include_extensions, vec!["jpg", "png"]);

        let mut bad_ext = model.clone();
        bad_ext.include_extensions = vec!["bad ext!".to_string()];
        assert!(prepare_watched_folder_config_for_save(&bad_ext).is_err());

        // Backward compatibility: legacy JSON missing Wave 1/2 fields deserializes with defaults
        let legacy_json = r#"{
            "path": "/photos/Legacy",
            "accountEmail": "alice@example.com",
            "enabled": true,
            "includeSubfolders": false,
            "albumMode": "none",
            "albumNameOrKey": ""
        }"#;
        let legacy_model: WatchedFolderConfig = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(legacy_model.media_filter, "all");
        assert!(legacy_model.include_extensions.is_empty());
        assert!(legacy_model.exclude_patterns.is_empty());
        assert_eq!(legacy_model.min_file_size_bytes, None);
        assert_eq!(legacy_model.max_file_size_bytes, None);
        assert!(!legacy_model.delete_after_backup);

        // Rule validation catches min > max and blank patterns
        let mut bad_range = model.clone();
        bad_range.min_file_size_bytes = Some(5000);
        bad_range.max_file_size_bytes = Some(100);
        let bad_core = model_watched_folder_to_core(&bad_range).unwrap();
        assert!(validate_folder_rules(&bad_core).is_err());

        let mut bad_pattern = model;
        bad_pattern.exclude_patterns = vec!["   ".to_string()];
        let bad_pat_core = model_watched_folder_to_core(&bad_pattern).unwrap();
        assert!(validate_folder_rules(&bad_pat_core).is_err());
    }

    #[test]
    fn test_preferences_backward_compat_deserialization() {
        let minimal_json = r#"{
            "proxy": "",
            "useQuota": false,
            "saver": false,
            "recursive": false,
            "forceUpload": false,
            "pairLivePhotos": false,
            "skipIncompleteLivePhotos": true,
            "updateExistingPhotosToLive": false,
            "uploadThreads": 3,
            "deleteFromHost": false,
            "disableUnsupportedFilesFilter": false,
            "setDateFromFilename": false,
            "excludePattern": "",
            "minimizeToTray": false,
            "launchOnStartup": false,
            "notifyOnComplete": true,
            "useLocalHashCache": true,
            "uploadSpeedLimitKBps": 0,
            "watchFoldersEnabled": false,
            "watchedFolders": [],
            "watchedFolderConfigs": [],
            "recentAlbums": [],
            "autoCheckUpdates": true,
            "lastUpdateCheck": 0,
            "albumName": "",
            "albumAutoMode": false
        }"#;
        let prefs: Preferences = serde_json::from_str(minimal_json).unwrap();
        assert!(!prefs.onboarding_completed);
        assert_eq!(prefs.timestamp_source, "auto_metadata");
        assert!(prefs.trash_on_delete);

        let serialized = serde_json::to_string(&prefs).unwrap();
        assert!(serialized.contains("\"trashOnDelete\":true"));
        let explicit_false_json = serialized.replace("\"trashOnDelete\":true", "\"trashOnDelete\":false");
        let parsed_false: Preferences = serde_json::from_str(&explicit_false_json).unwrap();
        assert!(!parsed_false.trash_on_delete);
    }

    #[test]
    fn test_filter_paths_within_watched_roots_enforces_containment() {
        let dir = tempfile::tempdir().unwrap();
        let watched = dir.path().join("Watched");
        let outside = dir.path().join("Outside");
        std::fs::create_dir_all(&watched).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let in_file = watched.join("ok.jpg");
        let out_file = outside.join("secret.jpg");
        std::fs::write(&in_file, b"ok").unwrap();
        std::fs::write(&out_file, b"secret").unwrap();

        // Empty watched roots must error
        assert!(filter_paths_within_watched_roots(std::slice::from_ref(&in_file), &[]).is_err());

        #[cfg(unix)]
        let sym_file = {
            let s = watched.join("sym.jpg");
            std::os::unix::fs::symlink(&out_file, &s).unwrap();
            s
        };

        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut inputs = vec![in_file.clone(), out_file];
        #[cfg(unix)]
        inputs.push(sym_file);

        let (allowed, skipped, errors) =
            filter_paths_within_watched_roots(&inputs, std::slice::from_ref(&watched)).unwrap();
        assert_eq!(allowed.len(), 1);
        assert_eq!(allowed[0], std::fs::canonicalize(&in_file).unwrap());
        #[cfg(unix)]
        assert_eq!(skipped, 2);
        #[cfg(not(unix))]
        assert_eq!(skipped, 1);
        assert_eq!(errors.len(), skipped);
    }

    #[test]
    fn test_bundled_release_notes_for_tag_matches_v2_2_0_variants() {
        for tag in ["v2.2.0", "2.2.0", "v2.2.0-dev", "2.2.0-dev", " v2.2.0 ", "V2.2.0", "V2.2.0-DEV"] {
            let notes = bundled_release_notes_for_tag(tag)
                .unwrap_or_else(|| panic!("expected bundled notes for tag {tag:?}"));
            assert!(!notes.trim().is_empty());
            assert!(notes.contains("# Lumen 2.2.0"));
            assert!(notes.contains("Guided First-Run Onboarding"));
            assert!(!notes.contains("import from Google Photos"));
            assert!(!notes.trim_end().ends_with("---"));
        }

        for tag in ["v2.2.1", "2.2.1", "v2.2.1-dev", "2.2.1-dev", " v2.2.1 ", "V2.2.1", "V2.2.1-DEV"] {
            let notes = bundled_release_notes_for_tag(tag)
                .unwrap_or_else(|| panic!("expected bundled notes for tag {tag:?}"));
            assert!(!notes.trim().is_empty());
            assert!(notes.contains("# Lumen 2.2.1"));
            assert!(notes.contains("Move manual backups to Trash / Recycle Bin (#39)"));
            assert!(!notes.trim_end().ends_with("---"));
        }

        for other in ["v2.1.0", "v2.1.1", "v2.3.0", "", "   "] {
            assert_eq!(bundled_release_notes_for_tag(other), None);
        }
    }

    #[test]
    fn test_decode_standard_base64() {
        assert_eq!(decode_standard_base64("").unwrap(), b"");
        assert_eq!(decode_standard_base64("Zg==").unwrap(), b"f");
        assert_eq!(decode_standard_base64("Zm8=").unwrap(), b"fo");
        assert_eq!(decode_standard_base64("Zm9v").unwrap(), b"foo");
        assert_eq!(
            decode_standard_base64("qrvM3e7/").unwrap(),
            vec![0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff]
        );
        assert!(decode_standard_base64("abc").is_err());
        assert!(decode_standard_base64("Zg==Zg==").is_err());
        assert!(decode_standard_base64("!!!!").is_err());
    }

    #[test]
    fn test_validate_reclaim_allowed_root_rejects_roots_and_unc() {
        assert!(validate_reclaim_allowed_root("\\\\server\\share\\photos").is_err());
        assert!(validate_reclaim_allowed_root("//server/share/photos").is_err());
        assert!(validate_reclaim_allowed_root("relative/path").is_err());
        #[cfg(unix)]
        {
            assert!(validate_reclaim_allowed_root("/").is_err());
            assert!(validate_reclaim_allowed_root("/home").is_err());
            assert!(validate_reclaim_allowed_root("/tmp").is_err());
            let dir = tempfile::tempdir().unwrap();
            let sub = dir.path().join("Photos");
            std::fs::create_dir_all(&sub).unwrap();
            assert!(validate_reclaim_allowed_root(sub.to_str().unwrap()).is_ok());
        }
    }

    fn make_test_app_state(dir: &Path) -> AppState {
        let keyring = Arc::new(lumen_core::keyring::KeyringStorage::new(Arc::new(
            lumen_core::keyring::MockKeyringProvider::new(),
        )));
        let config_manager = Arc::new(ConfigManager::new(dir.join("config.yaml"), keyring));
        let album_registry = AlbumRegistry::in_memory();
        let upload_cancel = Arc::new(AtomicBool::new(false));
        let upload_pause = Arc::new(AtomicBool::new(false));
        let upload_engine = Arc::new(
            UploadEngine::new(config_manager.clone(), None, album_registry.clone())
                .with_cancelled(upload_cancel.clone())
                .with_paused(upload_pause.clone()),
        );
        AppState {
            config_manager,
            hash_cache: None,
            backup_history: None,
            album_registry,
            upload_engine,
            logs: Arc::new(std::sync::RwLock::new(Vec::new())),
            upload_cancel,
            upload_pause,
            scan_cancel: Arc::new(AtomicBool::new(false)),
            review_scan_cancel: Arc::new(AtomicBool::new(false)),
            is_uploading: Arc::new(AtomicBool::new(false)),
            active_upload_accounts: Arc::new(std::sync::RwLock::new(std::collections::HashSet::new())),
            account_blocked: Arc::new(std::sync::RwLock::new(std::collections::HashMap::new())),
            pending_watch_files: Arc::new(std::sync::Mutex::new(Vec::new())),
            pending_launch_files: Arc::new(std::sync::Mutex::new(Vec::new())),
            external_files_listener_ready: Arc::new(AtomicBool::new(false)),
            watcher: Arc::new(tokio::sync::Mutex::new(None)),
            inotify_error: Arc::new(std::sync::RwLock::new(String::new())),
            tray_available: Arc::new(AtomicBool::new(false)),
            initial_show_done: Arc::new(AtomicBool::new(false)),
            start_minimized: Arc::new(AtomicBool::new(false)),
            update_checker: Arc::new(std::sync::Mutex::new((
                String::new(),
                UpdateChecker::new(),
            ))),
            album_sync_cancel: Arc::new(AtomicBool::new(false)),
            is_album_syncing: Arc::new(AtomicBool::new(false)),
            update_download_cancel: Arc::new(AtomicBool::new(false)),
            is_update_downloading: Arc::new(AtomicBool::new(false)),
            is_update_installing: Arc::new(AtomicBool::new(false)),
            verified_update: Arc::new(std::sync::Mutex::new(None)),
            run_seq: Arc::new(std::sync::atomic::AtomicU64::new(1)),
            log_seq: Arc::new(std::sync::atomic::AtomicU64::new(1)),
        }
    }

    #[test]
    fn test_find_watched_folder_config_prefers_canonical_depth_over_raw_path_length() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("real");
        let child = parent.join("nested");
        std::fs::create_dir_all(&child).unwrap();
        let target = child.join("photo.jpg");
        std::fs::write(&target, b"x").unwrap();

        let padded_parent = format!("{}/./././././././././real", dir.path().display());
        assert!(padded_parent.len() > child.to_string_lossy().len());

        let state = make_test_app_state(dir.path());
        state
            .config_manager
            .update(|cfg| {
                cfg.preferences.watched_folder_configs = vec![
                    lumen_core::config::WatchedFolderConfig {
                        path: padded_parent.clone(),
                        account_email: "parent@example.com".to_string(),
                        enabled: true,
                        include_subfolders: true,
                        ..Default::default()
                    },
                    lumen_core::config::WatchedFolderConfig {
                        path: child.to_string_lossy().to_string(),
                        account_email: "child@example.com".to_string(),
                        enabled: true,
                        include_subfolders: false,
                        ..Default::default()
                    },
                ];
            })
            .unwrap();

        let matched = find_core_watched_folder_config_for_path_inner(
            target.to_str().unwrap(),
            &state,
            true,
        )
        .expect("should match watched folder");
        assert_eq!(matched.account_email, "child@example.com");
    }

    #[test]
    fn test_disabled_child_watched_folder_does_not_fall_back_to_enabled_parent() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("photos");
        let child = parent.join("private");
        std::fs::create_dir_all(&child).unwrap();
        let target = child.join("secret.jpg");
        std::fs::write(&target, b"x").unwrap();

        let state = make_test_app_state(dir.path());
        state
            .config_manager
            .update(|cfg| {
                cfg.preferences.watched_folder_configs = vec![
                    lumen_core::config::WatchedFolderConfig {
                        path: parent.to_string_lossy().to_string(),
                        account_email: "parent@example.com".to_string(),
                        enabled: true,
                        include_subfolders: true,
                        ..Default::default()
                    },
                    lumen_core::config::WatchedFolderConfig {
                        path: child.to_string_lossy().to_string(),
                        account_email: "private@example.com".to_string(),
                        enabled: false,
                        include_subfolders: false,
                        delete_after_backup: true,
                        ..Default::default()
                    },
                ];
            })
            .unwrap();

        let matched = find_core_watched_folder_config_for_path_inner(
            target.to_str().unwrap(),
            &state,
            true,
        );
        assert!(
            matched.is_none(),
            "disabled child folder must not fall back to enabled parent, got {:?}",
            matched
        );
    }

    #[test]
    fn test_resolve_delete_policy_manual_vs_watched() {
        // Manual uploads honor trash_on_delete when delete_from_host is true and not dry_run
        assert_eq!(resolve_delete_policy(false, false, true, true, None), (true, true));
        assert_eq!(resolve_delete_policy(false, false, true, false, None), (true, false));
        assert_eq!(resolve_delete_policy(false, false, false, true, None), (false, false));
        assert_eq!(resolve_delete_policy(false, true, true, true, None), (false, false));

        // Watched uploads strictly use delete_after_backup && !dry_run and ALWAYS trash (never unlink)
        assert_eq!(resolve_delete_policy(true, false, true, false, Some(true)), (true, true));
        assert_eq!(resolve_delete_policy(true, false, true, true, Some(false)), (false, false));
        assert_eq!(resolve_delete_policy(true, true, true, false, Some(true)), (false, false));
        assert_eq!(resolve_delete_policy(true, false, true, false, None), (false, false));
    }

    #[test]
    fn test_filter_and_group_watched_files_drops_disabled_and_separates_folders() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("folder_a");
        let b = dir.path().join("folder_b");
        let c = dir.path().join("folder_c");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::create_dir_all(&c).unwrap();
        let fa = a.join("a.jpg").to_string_lossy().to_string();
        let fb = b.join("b.jpg").to_string_lossy().to_string();
        let fc = c.join("c.jpg").to_string_lossy().to_string();
        let configs = vec![
            lumen_core::config::WatchedFolderConfig {
                path: a.to_string_lossy().to_string(),
                account_email: "a@example.com".to_string(),
                enabled: false,
                delete_after_backup: true,
                ..Default::default()
            },
            lumen_core::config::WatchedFolderConfig {
                path: b.to_string_lossy().to_string(),
                account_email: "b@example.com".to_string(),
                enabled: false,
                delete_after_backup: false,
                ..Default::default()
            },
            lumen_core::config::WatchedFolderConfig {
                path: c.to_string_lossy().to_string(),
                account_email: "c@example.com".to_string(),
                enabled: true,
                delete_after_backup: false,
                ..Default::default()
            },
        ];

        // Background watcher drops both disabled folders instead of collapsing them together
        let bg = filter_and_group_watched_files(
            vec![fa.clone(), fb.clone(), fc.clone()],
            &configs,
            false,
        );
        assert_eq!(bg.len(), 1);
        assert_eq!(
            bg[0].0.as_ref().map(|c| c.account_email.as_str()),
            Some("c@example.com")
        );
        assert_eq!(bg[0].1, vec![fc.clone()]);

        // When only disabled folders are queued, background watcher drops everything
        let bg_disabled_only =
            filter_and_group_watched_files(vec![fa.clone(), fb.clone()], &configs, false);
        assert!(bg_disabled_only.is_empty());

        // Explicit user-initiated start_watched_folder_upload keeps each disabled folder isolated
        let explicit =
            filter_and_group_watched_files(vec![fa.clone(), fb.clone()], &configs, true);
        assert_eq!(explicit.len(), 2);
        assert_eq!(explicit[0].0.as_ref().unwrap().account_email, "a@example.com");
        assert_eq!(explicit[1].0.as_ref().unwrap().account_email, "b@example.com");
    }

    #[test]
    fn test_pop_next_ready_pending_batch_drops_disabled_and_never_cross_contaminates() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("folder_a");
        let b = dir.path().join("folder_b");
        let c = dir.path().join("folder_c");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::create_dir_all(&c).unwrap();
        let fa = a.join("a.jpg").to_string_lossy().to_string();
        let fb = b.join("b.jpg").to_string_lossy().to_string();
        let fc = c.join("c.jpg").to_string_lossy().to_string();

        let mut cfg = lumen_core::config::Config::default();
        cfg.preferences.watch_folders_enabled = true;
        cfg.preferences.watched_folder_configs = vec![
            lumen_core::config::WatchedFolderConfig {
                path: a.to_string_lossy().to_string(),
                account_email: "a@example.com".to_string(),
                enabled: false,
                delete_after_backup: true,
                ..Default::default()
            },
            lumen_core::config::WatchedFolderConfig {
                path: b.to_string_lossy().to_string(),
                account_email: "b@example.com".to_string(),
                enabled: false,
                delete_after_backup: false,
                ..Default::default()
            },
            lumen_core::config::WatchedFolderConfig {
                path: c.to_string_lossy().to_string(),
                account_email: "c@example.com".to_string(),
                enabled: true,
                delete_after_backup: false,
                ..Default::default()
            },
        ];

        let mut pending = vec![
            PendingUploadBatch {
                files: vec![fa.clone(), fb.clone()],
                is_watched: true,
                notify_watch_detected: true,
                dry_run_override: None,
                recursive_override: None,
                source: "watched",
                account_override: None,
                allow_disabled_watched_folder: false,
            },
            PendingUploadBatch {
                files: vec![fa.clone(), fc.clone()],
                is_watched: true,
                notify_watch_detected: true,
                dry_run_override: None,
                recursive_override: None,
                source: "watched",
                account_override: None,
                allow_disabled_watched_folder: false,
            },
        ];

        let next = pop_next_ready_pending_batch(&mut pending, &cfg, true)
            .expect("enabled folder C should still drain");
        assert_eq!(next.files, vec![fc]);
        assert!(pending.is_empty());

        // When global watch_folders_enabled is false, background watched batches are dropped
        // while explicit user-initiated watched-folder uploads are preserved.
        cfg.preferences.watch_folders_enabled = false;
        let mut pending_global_off = vec![
            PendingUploadBatch {
                files: vec![fa.clone()],
                is_watched: true,
                notify_watch_detected: true,
                dry_run_override: None,
                recursive_override: None,
                source: "watched",
                account_override: None,
                allow_disabled_watched_folder: false,
            },
            PendingUploadBatch {
                files: vec![fb.clone()],
                is_watched: true,
                notify_watch_detected: false,
                dry_run_override: None,
                recursive_override: None,
                source: "watched",
                account_override: None,
                allow_disabled_watched_folder: true,
            },
        ];
        let explicit_next = pop_next_ready_pending_batch(&mut pending_global_off, &cfg, false)
            .expect("explicit user-initiated watched folder upload must be preserved");
        assert_eq!(explicit_next.files, vec![fb]);
        assert!(pending_global_off.is_empty());
    }

    #[test]
    fn test_retry_history_account_override_validation() {
        let dir = tempfile::tempdir().unwrap();
        let keyring = Arc::new(lumen_core::keyring::KeyringStorage::new(Arc::new(
            lumen_core::keyring::MockKeyringProvider::new(),
        )));
        let cfg_mgr = ConfigManager::new(dir.path().join("config.yaml"), keyring);
        cfg_mgr
            .save_credential("b@example.com", "Email=b@example.com&Token=fake_tok")
            .unwrap();

        assert_eq!(
            resolve_retry_history_account_override(None, &cfg_mgr).unwrap(),
            None
        );
        assert_eq!(
            resolve_retry_history_account_override(Some("   ".to_string()), &cfg_mgr).unwrap(),
            None
        );
        assert_eq!(
            resolve_retry_history_account_override(Some(" b@example.com ".to_string()), &cfg_mgr)
                .unwrap(),
            Some("b@example.com".to_string())
        );
        assert!(resolve_retry_history_account_override(
            Some("missing@example.com".to_string()),
            &cfg_mgr,
        )
        .is_err());
    }

    #[tokio::test]
    async fn test_run_with_cached_verified_update_preserves_artifact_on_error_and_clears_on_success() {
        let artifact = VerifiedUpdateArtifact {
            tag: "v2.3.0".to_string(),
            asset_name: "Lumen.AppImage".to_string(),
            file_path: PathBuf::from("/tmp/lumen.AppImage"),
            sha256: "abc123".to_string(),
            bytes_downloaded: 42,
        };
        let slot = std::sync::Mutex::new(Some(artifact.clone()));

        let err = run_with_cached_verified_update(&slot, |_| Err::<(), String>("boom".to_string()))
            .await
            .unwrap_err();
        assert_eq!(err, "boom");
        assert_eq!(slot.lock().unwrap().as_ref(), Some(&artifact));

        let ok = run_with_cached_verified_update(&slot, |a| Ok(a.tag)).await.unwrap();
        assert_eq!(ok, "v2.3.0");
        assert!(slot.lock().unwrap().is_none());
    }

    #[cfg(unix)]
    #[test]
    fn test_refuse_if_symlink_fails_closed_on_enotdir() {
        let dir = tempfile::tempdir().unwrap();
        let regular_file = dir.path().join("not_a_dir");
        std::fs::write(&regular_file, b"x").unwrap();
        let bogus_child = regular_file.join("lumen.desktop");
        assert!(
            refuse_if_symlink(&bogus_child).is_err(),
            "refuse_if_symlink must fail closed on non-NotFound errors such as ENOTDIR"
        );
    }

    #[test]
    fn test_account_removal_purges_matching_pending_batches_and_cancels_active_upload() {
        let dir = tempfile::tempdir().unwrap();
        let alice_dir = dir.path().join("alice");
        let bob_dir = dir.path().join("bob");
        let unbound_dir = dir.path().join("unbound");
        std::fs::create_dir_all(&alice_dir).unwrap();
        std::fs::create_dir_all(&bob_dir).unwrap();
        std::fs::create_dir_all(&unbound_dir).unwrap();
        let alice_file = alice_dir.join("a.jpg").to_string_lossy().to_string();
        let bob_file = bob_dir.join("b.jpg").to_string_lossy().to_string();
        let unbound_file = unbound_dir.join("u.jpg").to_string_lossy().to_string();

        let state = make_test_app_state(dir.path());
        state
            .config_manager
            .save_credential("alice@example.com", "Email=alice@example.com&Token=tok_a")
            .unwrap();
        state
            .config_manager
            .save_credential("bob@example.com", "Email=bob@example.com&Token=tok_b")
            .unwrap();
        state
            .config_manager
            .update(|cfg| {
                cfg.account.selected = "alice@example.com".to_string();
                cfg.preferences.watched_folder_configs = vec![
                    lumen_core::config::WatchedFolderConfig {
                        path: alice_dir.to_string_lossy().to_string(),
                        account_email: "alice@example.com".to_string(),
                        enabled: true,
                        ..Default::default()
                    },
                    lumen_core::config::WatchedFolderConfig {
                        path: bob_dir.to_string_lossy().to_string(),
                        account_email: "bob@example.com".to_string(),
                        enabled: true,
                        ..Default::default()
                    },
                    lumen_core::config::WatchedFolderConfig {
                        path: unbound_dir.to_string_lossy().to_string(),
                        account_email: String::new(),
                        enabled: true,
                        ..Default::default()
                    },
                ];
            })
            .unwrap();

        let pre_cfg = state.config_manager.get_config();
        let stamped = build_watched_pending_batches(
            vec![alice_file.clone(), bob_file.clone(), unbound_file.clone()],
            &pre_cfg,
            true,
            None,
            None,
            "watched",
            None,
            false,
        );
        assert_eq!(stamped.len(), 3);
        assert_eq!(stamped[0].account_override.as_deref(), Some("alice@example.com"));
        assert_eq!(stamped[1].account_override.as_deref(), Some("bob@example.com"));
        assert_eq!(stamped[2].account_override.as_deref(), Some("alice@example.com"));

        {
            let mut pending = state.pending_watch_files.lock().unwrap();
            pending.extend(stamped);
            // Mixed legacy watched batch with no explicit override
            pending.push(PendingUploadBatch {
                files: vec![alice_file.clone(), bob_file.clone()],
                is_watched: true,
                notify_watch_detected: true,
                dry_run_override: None,
                recursive_override: None,
                source: "watched",
                account_override: None,
                allow_disabled_watched_folder: false,
            });
            // Manual batch for bob must survive; manual batch with no override (was alice selected) must drop
            pending.push(PendingUploadBatch {
                files: vec![bob_file.clone()],
                is_watched: false,
                notify_watch_detected: false,
                dry_run_override: None,
                recursive_override: None,
                source: "manual",
                account_override: Some("BOB@example.com".to_string()),
                allow_disabled_watched_folder: false,
            });
            pending.push(PendingUploadBatch {
                files: vec![alice_file.clone()],
                is_watched: false,
                notify_watch_detected: false,
                dry_run_override: None,
                recursive_override: None,
                source: "manual",
                account_override: None,
                allow_disabled_watched_folder: false,
            });
        }

        // Simulate active upload for alice
        state.is_uploading.store(true, Ordering::SeqCst);
        state
            .active_upload_accounts
            .write()
            .unwrap()
            .insert("alice@example.com".to_string());

        state
            .config_manager
            .remove_credential("ALICE@example.com")
            .unwrap();
        clear_account_state_for_removed_account(&state, "ALICE@example.com", &pre_cfg);

        assert!(state.upload_cancel.load(Ordering::SeqCst));
        assert!(state.scan_cancel.load(Ordering::SeqCst));

        let remaining = state.pending_watch_files.lock().unwrap().clone();
        assert_eq!(remaining.len(), 3);
        for batch in &remaining {
            assert_eq!(batch.files, vec![bob_file.clone()]);
        }
    }

    #[test]
    fn test_group_retry_run_items_by_account_groups_and_rejects_missing() {
        let dir = tempfile::tempdir().unwrap();
        let f1 = dir.path().join("f1.jpg");
        let f2 = dir.path().join("f2.jpg");
        let f3 = dir.path().join("f3.jpg");
        std::fs::write(&f1, b"1").unwrap();
        std::fs::write(&f2, b"2").unwrap();
        std::fs::write(&f3, b"3").unwrap();

        let keyring = Arc::new(lumen_core::keyring::KeyringStorage::new(Arc::new(
            lumen_core::keyring::MockKeyringProvider::new(),
        )));
        let cfg_mgr = ConfigManager::new(dir.path().join("config.yaml"), keyring);
        cfg_mgr
            .save_credential("alice@example.com", "Email=alice@example.com&Token=tok_a")
            .unwrap();
        cfg_mgr
            .save_credential("bob@example.com", "Email=bob@example.com&Token=tok_b")
            .unwrap();

        let run_meta = lumen_core::history::BackupRunRecord {
            id: "run-1".to_string(),
            account_email: "alice@example.com".to_string(),
            album_name: String::new(),
            source: "watched".to_string(),
            status: "PARTIAL".to_string(),
            total_count: 3,
            uploaded_count: 0,
            skipped_count: 0,
            failed_count: 3,
            total_bytes: 3,
            duration_ms: 10,
            started_at: "2026-01-01T00:00:00Z".to_string(),
            started_at_ms: 100,
            finished_at: "2026-01-01T00:00:01Z".to_string(),
            finished_at_ms: 110,
        };

        let make_item = |id: i64, account: &str, path: &Path| lumen_core::history::BackupItemRecord {
            id,
            run_id: "run-1".to_string(),
            account_email: account.to_string(),
            file_path: path.to_string_lossy().to_string(),
            file_name: path.file_name().unwrap().to_string_lossy().to_string(),
            status: "FAILED".to_string(),
            media_key: String::new(),
            error_message: "boom".to_string(),
            skip_reason: String::new(),
            album_name: String::new(),
            size_bytes: 1,
            duration_ms: 1,
            timestamp: "2026-01-01T00:00:00Z".to_string(),
            timestamp_ms: 100 + id,
        };

        // Multi-account run groups by item.account_email, falling back to run_meta only when empty
        let grouped = group_retry_run_items_by_account(
            Some(&run_meta),
            vec![
                make_item(1, "alice@example.com", &f1),
                make_item(2, "bob@example.com", &f2),
                make_item(3, "", &f3),
            ],
            &cfg_mgr,
        )
        .unwrap();
        assert_eq!(grouped.len(), 2);
        assert_eq!(grouped[0].0, "alice@example.com");
        assert_eq!(
            grouped[0].1,
            vec![f1.to_string_lossy().to_string(), f3.to_string_lossy().to_string()]
        );
        assert_eq!(grouped[1].0, "bob@example.com");
        assert_eq!(grouped[1].1, vec![f2.to_string_lossy().to_string()]);

        // Missing credentials for one account must error instead of falling back to selected
        let err = group_retry_run_items_by_account(
            Some(&run_meta),
            vec![
                make_item(1, "alice@example.com", &f1),
                make_item(2, "ghost@example.com", &f2),
            ],
            &cfg_mgr,
        );
        assert!(err.is_err());

        // Missing account on both item and run_meta must error instead of falling back to selected
        let empty_run = lumen_core::history::BackupRunRecord {
            account_email: String::new(),
            ..run_meta
        };
        let err_empty = group_retry_run_items_by_account(
            Some(&empty_run),
            vec![make_item(1, "", &f1)],
            &cfg_mgr,
        );
        assert!(err_empty.is_err());
    }

    #[test]
    fn test_get_problem_logs_populates_account_email_from_item_and_run_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let hist = BackupHistory::open(&dir.path().join("history.db")).unwrap();
        hist.start_run(&NewBackupRun {
            id: "run-a".to_string(),
            account_email: "runowner@example.com".to_string(),
            album_name: String::new(),
            source: "manual".to_string(),
            status: "FAILED".to_string(),
            total_count: 2,
            total_bytes: 20,
            started_at_ms: 1000,
        })
        .unwrap();
        hist.record_item(&NewBackupItem {
            run_id: "run-a".to_string(),
            account_email: "direct@example.com".to_string(),
            file_path: "/tmp/direct.jpg".to_string(),
            file_name: "direct.jpg".to_string(),
            status: "FAILED".to_string(),
            media_key: String::new(),
            error_message: "err1".to_string(),
            skip_reason: String::new(),
            album_name: String::new(),
            size_bytes: 10,
            duration_ms: 5,
            timestamp_ms: 1001,
        })
        .unwrap();
        hist.record_item(&NewBackupItem {
            run_id: "run-a".to_string(),
            account_email: String::new(),
            file_path: "/tmp/fallback.jpg".to_string(),
            file_name: "fallback.jpg".to_string(),
            status: "FAILED".to_string(),
            media_key: String::new(),
            error_message: "err2".to_string(),
            skip_reason: String::new(),
            album_name: String::new(),
            size_bytes: 10,
            duration_ms: 5,
            timestamp_ms: 1002,
        })
        .unwrap();

        let problems = build_problem_logs(&[], Some(&hist));
        let direct = problems
            .iter()
            .find(|p| p.file_name.as_deref() == Some("direct.jpg"))
            .unwrap();
        let fallback = problems
            .iter()
            .find(|p| p.file_name.as_deref() == Some("fallback.jpg"))
            .unwrap();
        assert_eq!(direct.account_email, "direct@example.com");
        assert_eq!(fallback.account_email, "runowner@example.com");

        let json = serde_json::to_value(direct).unwrap();
        assert_eq!(json.get("accountEmail").and_then(|v| v.as_str()), Some("direct@example.com"));
        let empty_json = serde_json::to_value(LogEntry::default()).unwrap();
        assert!(empty_json.get("accountEmail").is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_linux_autostart_env_validation_symlinks_and_atomic_write() {
        // Missing or relative env vars must error (no CWD fallback)
        assert!(resolve_linux_autostart_dir_from_env(None, None).is_err());
        assert!(resolve_linux_autostart_dir_from_env(Some("  "), Some("")).is_err());
        assert!(resolve_linux_autostart_dir_from_env(Some("rel/xdg"), None).is_err());
        assert!(resolve_linux_autostart_dir_from_env(None, Some("rel/home")).is_err());

        let dir = tempfile::tempdir().unwrap();
        let xdg = dir.path().join("xdg");
        std::fs::create_dir_all(&xdg).unwrap();
        let fake_exe = dir.path().join("lumen-bin");
        std::fs::write(&fake_exe, b"bin").unwrap();

        // Valid atomic write creates desktop entry and leaves no sibling temp file
        apply_linux_autostart_entry(
            Some(xdg.to_str().unwrap()),
            None,
            true,
            true,
            Some(&fake_exe),
        )
        .unwrap();
        let autostart = xdg.join("autostart");
        let desktop_file = autostart.join(AUTOSTART_DESKTOP_FILENAME);
        let content = std::fs::read_to_string(&desktop_file).unwrap();
        assert!(content.contains("--minimized"));
        let names: Vec<_> = std::fs::read_dir(&autostart)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(names, vec![AUTOSTART_DESKTOP_FILENAME]);

        // Disable removes regular desktop entry
        apply_linux_autostart_entry(Some(xdg.to_str().unwrap()), None, false, false, None).unwrap();
        assert!(!desktop_file.exists());

        // Symlinked desktop entry is refused on both enable and disable
        let victim = dir.path().join("victim.txt");
        std::fs::write(&victim, b"keep").unwrap();
        std::os::unix::fs::symlink(&victim, &desktop_file).unwrap();
        assert!(apply_linux_autostart_entry(
            Some(xdg.to_str().unwrap()),
            None,
            true,
            false,
            Some(&fake_exe),
        )
        .is_err());
        assert!(apply_linux_autostart_entry(
            Some(xdg.to_str().unwrap()),
            None,
            false,
            false,
            None,
        )
        .is_err());
        assert_eq!(std::fs::read(&victim).unwrap(), b"keep");

        // Symlinked ancestor dir is refused
        let linked_xdg = dir.path().join("linked_xdg");
        let real_xdg = dir.path().join("real_xdg");
        std::fs::create_dir_all(&real_xdg).unwrap();
        std::os::unix::fs::symlink(&real_xdg, &linked_xdg).unwrap();
        assert!(apply_linux_autostart_entry(
            Some(linked_xdg.to_str().unwrap()),
            None,
            true,
            false,
            Some(&fake_exe),
        )
        .is_err());
    }
}
