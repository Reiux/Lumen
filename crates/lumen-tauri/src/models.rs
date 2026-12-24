//! Models and JSON shapes matching Go Wails backend exactly

#![allow(dead_code)]

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Preferences {
    pub proxy: String,
    pub use_quota: bool,
    pub saver: bool,
    pub recursive: bool,
    pub force_upload: bool,
    pub pair_live_photos: bool,
    pub skip_incomplete_live_photos: bool,
    pub update_existing_photos_to_live: bool,
    pub upload_threads: u32,
    pub delete_from_host: bool,
    pub disable_unsupported_files_filter: bool,
    pub set_date_from_filename: bool,
    pub exclude_pattern: String,
    pub minimize_to_tray: bool,
    pub launch_on_startup: bool,
    #[serde(default)]
    pub launch_on_startup_minimized: bool,
    pub notify_on_complete: bool,
    pub use_local_hash_cache: bool,
    #[serde(rename = "uploadSpeedLimitKBps")]
    pub upload_speed_limit_kbps: u32,
    pub watch_folders_enabled: bool,
    pub watched_folders: Vec<String>,
    pub watched_folder_configs: Vec<WatchedFolderConfig>,
    pub recent_albums: Vec<String>,
    pub auto_check_updates: bool,
    #[serde(default = "default_auto_update_interval_hours")]
    pub auto_update_interval_hours: u32,
    pub last_update_check: i64,
    #[serde(default)]
    pub last_seen_version: String,
    #[serde(default)]
    pub schedule_enabled: bool,
    #[serde(default = "default_sched_start")]
    pub schedule_start_hour: u8,
    #[serde(default = "default_sched_end")]
    pub schedule_end_hour: u8,
    #[serde(default)]
    pub pause_on_battery: bool,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default = "default_locale")]
    pub locale: String,
    #[serde(default)]
    pub onboarding_completed: bool,
    #[serde(default = "default_timestamp_source")]
    pub timestamp_source: String,
    #[serde(default = "default_true")]
    pub trash_on_delete: bool,
    pub album_name: String,
    pub album_auto_mode: bool,
}

fn default_true() -> bool { true }
fn default_locale() -> String { "en".to_string() }
fn default_sched_start() -> u8 { 1 }
fn default_sched_end() -> u8 { 7 }
fn default_auto_update_interval_hours() -> u32 { 6 }
fn default_timestamp_source() -> String { "auto_metadata".to_string() }
fn default_media_filter() -> String { "all".to_string() }

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AccountSummary {
    pub email: String,
    pub needs_token_binding: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AccountsState {
    pub accounts: Vec<AccountSummary>,
    pub selected: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchedFolderConfig {
    pub path: String,
    pub account_email: String,
    pub enabled: bool,
    pub include_subfolders: bool,
    pub album_mode: String,
    pub album_name_or_key: String,
    #[serde(default = "default_media_filter")]
    pub media_filter: String,
    #[serde(default)]
    pub include_extensions: Vec<String>,
    #[serde(default)]
    pub exclude_patterns: Vec<String>,
    #[serde(default)]
    pub min_file_size_bytes: Option<u64>,
    #[serde(default)]
    pub max_file_size_bytes: Option<u64>,
    #[serde(default)]
    pub delete_after_backup: bool,
}

impl Default for WatchedFolderConfig {
    fn default() -> Self {
        Self {
            path: String::new(),
            account_email: String::new(),
            enabled: false,
            include_subfolders: false,
            album_mode: String::new(),
            album_name_or_key: String::new(),
            media_filter: default_media_filter(),
            include_extensions: Vec::new(),
            exclude_patterns: Vec::new(),
            min_file_size_bytes: None,
            max_file_size_bytes: None,
            delete_after_backup: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_url: String,
    pub release_notes: String,
    pub published_at: String,
    pub checked_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub id: String,
    pub timestamp: String,
    pub level: String,
    pub category: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub account_email: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggested_action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewItem {
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewSummary {
    pub items: Vec<ReviewItem>,
    pub total_count: usize,
    pub total_bytes: u64,
    /// True when the reviewed selection contains at least one folder path.
    /// Used by the review dialog to decide whether to show the
    /// "include subfolders" toggle.
    #[serde(default)]
    pub has_folder: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct UploadBatchStart {
    pub total: usize,
    pub total_bytes: u64,
    #[serde(default)]
    pub is_dry_run: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct PreflightWarning {
    pub paths: Vec<String>,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ThreadStatus {
    #[serde(rename = "WorkerID")]
    pub worker_id: usize,
    pub status: String,
    pub file_path: String,
    pub file_name: String,
    pub message: String,
    pub bytes_uploaded: u64,
    pub bytes_total: u64,
    pub attempt: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "PascalCase")]
pub struct FileUploadResult {
    pub media_key: String,
    pub is_error: bool,
    pub is_live_photo: bool,
    pub skipped: bool,
    pub skip_code: String,
    pub skip_reason: String,
    pub error_message: String,
    pub path: String,
    pub paths: Vec<String>,
    #[serde(rename = "DurationMs", skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(rename = "SizeBytes", skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct AlbumStatus {
    pub album_name: String,
    pub items_added: usize,
    pub total_items: usize,
    pub album_keys: Vec<String>,
    pub is_complete: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct AlbumError {
    pub album_name: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountBlockedEvent {
    pub reason: String,
    pub email: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgressEvent {
    pub files_found: usize,
    pub current_directory: String,
    pub is_scanning: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesDroppedEvent {
    pub files: Vec<String>,
    pub drop_zone: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupRunSummary {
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupHistoryResponse {
    pub runs: Vec<BackupRunSummary>,
    pub total_runs: usize,
    pub total_uploaded: u64,
    pub total_skipped: u64,
    pub total_failed: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupHistoryItem {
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupRunItemsResponse {
    pub items: Vec<BackupHistoryItem>,
    pub total_items: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateReleaseInfo {
    pub tag: String,
    pub release_notes: String,
    pub published_at: String,
    pub release_url: String,
    pub asset_name: Option<String>,
    pub asset_size: u64,
    pub checksum_available: bool,
    pub sha256_preview: Option<String>,
    pub unsupported_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadedUpdateInfo {
    pub tag: String,
    pub asset_name: String,
    pub sha256: String,
    pub bytes_downloaded: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInstallResult {
    pub action: String,
    pub should_exit: bool,
    pub message: String,
    pub target_path: String,
}
