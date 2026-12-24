use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use serde::{Deserialize, Serialize};

use crate::keyring::{KeyringStorage, MockKeyringProvider};

static CONFIG_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn strip_windows_verbatim_prefix(raw: &str) -> String {
    if let Some(unc) = raw
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| raw.strip_prefix("//?/UNC/"))
    {
        return format!(r"\\{}", unc);
    }
    if let Some(rest) = raw
        .strip_prefix(r"\\?\")
        .or_else(|| raw.strip_prefix("//?/"))
    {
        return rest.to_string();
    }
    raw.to_string()
}

pub fn canonicalize_lossy(path: &Path) -> PathBuf {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| {
        if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
            if let Ok(cp) = fs::canonicalize(parent) {
                return cp.join(name);
            }
        }
        path.to_path_buf()
    });
    PathBuf::from(strip_windows_verbatim_prefix(&resolved.to_string_lossy()))
}

pub fn paths_equal(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        let a_str = strip_windows_verbatim_prefix(&a.to_string_lossy())
            .to_lowercase()
            .replace('/', "\\");
        let b_str = strip_windows_verbatim_prefix(&b.to_string_lossy())
            .to_lowercase()
            .replace('/', "\\");
        let a_trim = a_str.trim_end_matches('\\');
        let b_trim = b_str.trim_end_matches('\\');
        if a_trim.is_empty() && b_trim.is_empty() {
            a_str == b_str
        } else {
            a_trim == b_trim
        }
    }
    #[cfg(target_os = "macos")]
    {
        let a_str = a.to_string_lossy().to_lowercase();
        let b_str = b.to_string_lossy().to_lowercase();
        let a_trim = a_str.trim_end_matches('/');
        let b_trim = b_str.trim_end_matches('/');
        if a_trim.is_empty() && b_trim.is_empty() {
            a_str == b_str
        } else {
            a_trim == b_trim
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let a_str = a.to_string_lossy();
        let b_str = b.to_string_lossy();
        let a_trim = a_str.trim_end_matches('/');
        let b_trim = b_str.trim_end_matches('/');
        if a_trim.is_empty() && b_trim.is_empty() {
            a_str == b_str
        } else {
            a_trim == b_trim
        }
    }
}

pub fn path_starts_with(path: &Path, prefix: &Path) -> bool {
    #[cfg(windows)]
    {
        let p_str = strip_windows_verbatim_prefix(&path.to_string_lossy())
            .to_lowercase()
            .replace('/', "\\");
        let pref_str = strip_windows_verbatim_prefix(&prefix.to_string_lossy())
            .to_lowercase()
            .replace('/', "\\");
        let p_trimmed = p_str.trim_end_matches('\\');
        let pref_trimmed = pref_str.trim_end_matches('\\');
        if pref_trimmed.is_empty() {
            return false;
        }
        if p_trimmed == pref_trimmed {
            return true;
        }
        if let Some(rem) = p_str.strip_prefix(pref_trimmed) {
            return rem.starts_with('\\');
        }
        false
    }
    #[cfg(target_os = "macos")]
    {
        let p_str = path.to_string_lossy().to_lowercase();
        let pref_str = prefix.to_string_lossy().to_lowercase();
        let p_trimmed = p_str.trim_end_matches('/');
        let pref_trimmed = pref_str.trim_end_matches('/');
        if pref_trimmed.is_empty() {
            return pref_str == "/" && p_str.starts_with('/');
        }
        if p_trimmed == pref_trimmed {
            return true;
        }
        if let Some(rem) = p_str.strip_prefix(pref_trimmed) {
            return rem.starts_with('/');
        }
        false
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        path.starts_with(prefix)
    }
}

pub(crate) fn atomic_rename_with_retry(src: &Path, dst: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        const DELAYS_MS: [u64; 5] = [15, 30, 60, 100, 150];
        let mut last_err = None;
        for (idx, delay) in std::iter::once(0u64)
            .chain(DELAYS_MS.iter().copied())
            .enumerate()
        {
            if delay > 0 {
                std::thread::sleep(std::time::Duration::from_millis(delay));
            }
            match fs::rename(src, dst) {
                Ok(()) => return Ok(()),
                Err(e)
                    if e.kind() == std::io::ErrorKind::PermissionDenied
                        && idx < DELAYS_MS.len() =>
                {
                    last_err = Some(e);
                }
                Err(e) => return Err(e),
            }
        }
        Err(last_err.unwrap_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::PermissionDenied, "rename failed")
        }))
    }
    #[cfg(not(windows))]
    {
        fs::rename(src, dst)
    }
}

#[cfg(windows)]
pub(crate) fn restrict_file_permissions_windows(path: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let user = std::env::var("USERNAME").unwrap_or_default();
    let user = user.trim();
    if user.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "USERNAME environment variable is empty; cannot restrict file ACLs",
        ));
    }
    let sys_root = std::env::var_os("SystemRoot").ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "SystemRoot environment variable is not set; cannot locate icacls.exe",
        )
    })?;
    let icacls = PathBuf::from(sys_root).join("System32").join("icacls.exe");
    let icacls_meta = fs::symlink_metadata(&icacls)?;
    if !icacls_meta.is_file() || icacls_meta.file_type().is_symlink() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "System32 icacls.exe is missing or not a regular file",
        ));
    }
    let principal = match std::env::var("USERDOMAIN") {
        Ok(domain) if !domain.trim().is_empty() => format!("{}\\{}", domain.trim(), user),
        _ => user.to_string(),
    };
    let grant = format!("{}:(F)", principal);
    let status = std::process::Command::new(&icacls)
        .arg(path)
        .args(["/inheritance:r", "/grant:r", &grant])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()?;
    if !status.success() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("icacls failed for {} with status {}", path.display(), status),
        ));
    }
    Ok(())
}

pub(crate) fn ensure_private_parent_dir(parent: &Path) -> std::io::Result<()> {
    if parent.as_os_str().is_empty() {
        return Ok(());
    }
    let existed = match fs::symlink_metadata(parent) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("Refusing to use symlinked directory: {}", parent.display()),
                ));
            }
            if !meta.is_dir() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("Parent path is not a directory: {}", parent.display()),
                ));
            }
            true
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    fs::create_dir_all(parent)?;
    let meta = fs::symlink_metadata(parent)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("Refusing to use symlinked or non-directory parent: {}", parent.display()),
        ));
    }
    let is_app_dir = parent
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| n == CONFIG_DIR_NAME)
        .unwrap_or(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let current_uid = unsafe { libc::geteuid() };
        let mode = meta.permissions().mode() & 0o777;
        if meta.uid() == current_uid {
            if !existed || is_app_dir || (mode & 0o077 != 0) {
                fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
            }
            let after_mode = fs::symlink_metadata(parent)?.permissions().mode() & 0o777;
            if after_mode & 0o022 != 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!(
                        "Directory {} remains group/world-writable (mode {:o})",
                        parent.display(),
                        after_mode
                    ),
                ));
            }
        } else if mode & 0o022 != 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!(
                    "Directory {} is not owned by current user and is group/world-writable (mode {:o})",
                    parent.display(),
                    mode
                ),
            ));
        }
    }
    #[cfg(windows)]
    {
        if !existed || is_app_dir {
            restrict_file_permissions_windows(parent)?;
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (existed, is_app_dir);
    }
    Ok(())
}

fn secure_copy_file(src: &Path, dst: &Path) -> std::io::Result<()> {
    let meta = fs::symlink_metadata(src)?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Source path is not a regular file",
        ));
    }
    if meta.len() > 5 * 1024 * 1024 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Source file exceeds maximum allowed size (5 MB)",
        ));
    }
    let bytes = fs::read(src)?;
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        opts.mode(0o600);
        opts.custom_flags(libc::O_NOFOLLOW);
        let mut f = opts.open(dst)?;
        let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
        use std::io::Write;
        f.write_all(&bytes)?;
        f.sync_all()?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        use std::io::Write;
        let mut f = opts.open(dst)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
        drop(f);
        #[cfg(windows)]
        if let Err(e) = restrict_file_permissions_windows(dst) {
            let _ = fs::remove_file(dst);
            return Err(e);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum MediaFilter {
    #[default]
    All,
    PhotosOnly,
    VideosOnly,
    SkipRaw,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum TimestampSource {
    #[default]
    AutoMetadata,
    FilenameOnly,
    FileMtime,
}

pub const MAX_FOLDER_EXCLUDE_PATTERNS: usize = 32;
pub const MAX_FOLDER_EXCLUDE_PATTERN_LEN: usize = 256;
pub const MAX_FOLDER_INCLUDE_EXTENSIONS: usize = 32;
pub const MAX_FOLDER_INCLUDE_EXTENSION_LEN: usize = 16;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct WatchedFolderConfig {
    #[serde(default)]
    pub path: String,
    #[serde(default, rename = "account_email")]
    pub account_email: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, rename = "include_subfolders")]
    pub include_subfolders: bool,
    #[serde(default, rename = "album_mode")]
    pub album_mode: String, // "none", "auto", "custom"
    #[serde(default, rename = "album_name_or_key")]
    pub album_name_or_key: String,
    #[serde(default, rename = "media_filter")]
    pub media_filter: MediaFilter,
    #[serde(default, rename = "include_extensions")]
    pub include_extensions: Vec<String>,
    #[serde(default, rename = "exclude_patterns")]
    pub exclude_patterns: Vec<String>,
    #[serde(default, rename = "min_file_size_bytes")]
    pub min_file_size_bytes: Option<u64>,
    #[serde(default, rename = "max_file_size_bytes")]
    pub max_file_size_bytes: Option<u64>,
    #[serde(default, rename = "delete_after_backup")]
    pub delete_after_backup: bool,
}

pub fn normalize_include_extension(raw: &str) -> Result<String, String> {
    if raw.contains('\0') {
        return Err("Include extension contains an invalid NUL byte".to_string());
    }
    let trimmed = raw.trim();
    let without_dot = trimmed.strip_prefix('.').unwrap_or(trimmed);
    if without_dot.is_empty() {
        return Err("Include extension must not be empty".to_string());
    }
    if without_dot.len() > MAX_FOLDER_INCLUDE_EXTENSION_LEN {
        return Err(format!(
            "Include extension '{}' exceeds maximum length of {} characters",
            without_dot, MAX_FOLDER_INCLUDE_EXTENSION_LEN
        ));
    }
    if !without_dot.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(format!(
            "Include extension '{}' must contain only ASCII letters and digits",
            trimmed
        ));
    }
    Ok(without_dot.to_ascii_lowercase())
}

pub fn normalize_include_extensions(raws: &[String]) -> Result<Vec<String>, String> {
    let mut out = Vec::with_capacity(raws.len().min(MAX_FOLDER_INCLUDE_EXTENSIONS));
    let mut seen = std::collections::HashSet::new();
    for (idx, raw) in raws.iter().enumerate() {
        let norm = normalize_include_extension(raw)
            .map_err(|e| format!("Include extension #{}: {}", idx + 1, e))?;
        if seen.insert(norm.clone()) {
            if out.len() >= MAX_FOLDER_INCLUDE_EXTENSIONS {
                return Err(format!(
                    "Too many include extensions; maximum allowed is {}",
                    MAX_FOLDER_INCLUDE_EXTENSIONS
                ));
            }
            out.push(norm);
        }
    }
    Ok(out)
}

pub fn sort_watched_folder_configs_by_specificity(configs: &mut [WatchedFolderConfig]) {
    configs.sort_by(|a, b| {
        let a_depth = canonicalize_lossy(Path::new(&a.path)).components().count();
        let b_depth = canonicalize_lossy(Path::new(&b.path)).components().count();
        b_depth
            .cmp(&a_depth)
            .then_with(|| b.path.len().cmp(&a.path.len()))
            .then_with(|| a.path.cmp(&b.path))
    });
}

pub fn validate_folder_rules(cfg: &WatchedFolderConfig) -> Result<(), String> {
    if cfg.include_extensions.len() > MAX_FOLDER_INCLUDE_EXTENSIONS {
        return Err(format!(
            "Too many include extensions ({}); maximum allowed is {}",
            cfg.include_extensions.len(),
            MAX_FOLDER_INCLUDE_EXTENSIONS
        ));
    }
    normalize_include_extensions(&cfg.include_extensions)?;
    if cfg.exclude_patterns.len() > MAX_FOLDER_EXCLUDE_PATTERNS {
        return Err(format!(
            "Too many exclude patterns ({}); maximum allowed is {}",
            cfg.exclude_patterns.len(),
            MAX_FOLDER_EXCLUDE_PATTERNS
        ));
    }
    for (idx, raw) in cfg.exclude_patterns.iter().enumerate() {
        if raw.contains('\0') {
            return Err(format!(
                "Exclude pattern #{} contains an invalid NUL byte",
                idx + 1
            ));
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(format!("Exclude pattern #{} must not be empty", idx + 1));
        }
        if trimmed.chars().count() > MAX_FOLDER_EXCLUDE_PATTERN_LEN {
            return Err(format!(
                "Exclude pattern #{} exceeds maximum length of {} characters",
                idx + 1,
                MAX_FOLDER_EXCLUDE_PATTERN_LEN
            ));
        }
    }
    if let (Some(min), Some(max)) = (cfg.min_file_size_bytes, cfg.max_file_size_bytes) {
        if min > max {
            return Err(format!(
                "Minimum file size ({}) cannot exceed maximum file size ({})",
                min, max
            ));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Preferences {
    #[serde(default)]
    pub proxy: String,
    #[serde(default, rename = "use_quota")]
    pub use_quota: bool,
    #[serde(default)]
    pub saver: bool,
    #[serde(default)]
    pub recursive: bool,
    #[serde(default, rename = "force_upload")]
    pub force_upload: bool,
    #[serde(default, rename = "pair_live_photos")]
    pub pair_live_photos: bool,
    #[serde(default = "default_true", rename = "skip_incomplete_live_photos")]
    pub skip_incomplete_live_photos: bool,
    #[serde(default, rename = "update_existing_photos_to_live")]
    pub update_existing_photos_to_live: bool,
    #[serde(default = "default_threads", rename = "upload_threads")]
    pub upload_threads: usize,
    #[serde(default, rename = "delete_from_host")]
    pub delete_from_host: bool,
    #[serde(default = "default_true", rename = "trash_on_delete")]
    pub trash_on_delete: bool,
    #[serde(default, rename = "disable_unsupported_files_filter")]
    pub disable_unsupported_files_filter: bool,
    #[serde(default, rename = "set_date_from_filename")]
    pub set_date_from_filename: bool,
    #[serde(default, rename = "exclude_pattern")]
    pub exclude_pattern: String,
    #[serde(default, rename = "minimize_to_tray")]
    pub minimize_to_tray: bool,
    #[serde(default, rename = "launch_on_startup")]
    pub launch_on_startup: bool,
    #[serde(default, rename = "launch_on_startup_minimized")]
    pub launch_on_startup_minimized: bool,
    #[serde(default = "default_true", rename = "notify_on_complete")]
    pub notify_on_complete: bool,
    #[serde(default = "default_true", rename = "use_local_hash_cache")]
    pub use_local_hash_cache: bool,
    #[serde(default, rename = "upload_speed_limit_kbps")]
    pub upload_speed_limit_kbps: u32,
    #[serde(default, rename = "watch_folders_enabled")]
    pub watch_folders_enabled: bool,
    #[serde(default, rename = "watched_folders")]
    pub watched_folders: Vec<String>,
    #[serde(default, rename = "watched_folder_configs")]
    pub watched_folder_configs: Vec<WatchedFolderConfig>,
    #[serde(default, rename = "recent_albums")]
    pub recent_albums: Vec<String>,
    #[serde(default = "default_true", rename = "auto_check_updates")]
    pub auto_check_updates: bool,
    #[serde(default = "default_auto_update_interval_hours", rename = "auto_update_interval_hours")]
    pub auto_update_interval_hours: u32,
    #[serde(default, rename = "last_update_check", deserialize_with = "deserialize_last_update_check")]
    pub last_update_check: i64,
    #[serde(default, rename = "last_seen_version")]
    pub last_seen_version: String,
    #[serde(default, rename = "schedule_enabled")]
    pub schedule_enabled: bool,
    #[serde(default = "default_schedule_start", rename = "schedule_start_hour")]
    pub schedule_start_hour: u8,
    #[serde(default = "default_schedule_end", rename = "schedule_end_hour")]
    pub schedule_end_hour: u8,
    #[serde(default, rename = "pause_on_battery")]
    pub pause_on_battery: bool,
    #[serde(default, rename = "dry_run")]
    pub dry_run: bool,
    #[serde(default = "default_locale", rename = "locale")]
    pub locale: String,
    #[serde(default, rename = "onboarding_completed")]
    pub onboarding_completed: bool,
    #[serde(default, rename = "timestamp_source")]
    pub timestamp_source: TimestampSource,
    #[serde(default, skip_serializing)]
    pub album_name: String,
    #[serde(default, skip_serializing)]
    pub album_auto_mode: bool,
}

impl Preferences {
    pub fn effective_timestamp_source(&self) -> TimestampSource {
        if self.timestamp_source == TimestampSource::AutoMetadata && self.set_date_from_filename {
            TimestampSource::FilenameOnly
        } else {
            self.timestamp_source
        }
    }
}

fn default_locale() -> String {
    "en".to_string()
}

fn default_auto_update_interval_hours() -> u32 {
    6
}

fn deserialize_last_update_check<'de, D>(deserializer: D) -> Result<i64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct LastUpdateCheckVisitor;

    impl<'de> serde::de::Visitor<'de> for LastUpdateCheckVisitor {
        type Value = i64;

        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            formatter.write_str("an integer timestamp or a string timestamp")
        }

        fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(v)
        }

        fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(v as i64)
        }

        fn visit_str<E>(self, v: &str) -> Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(v.parse::<i64>().unwrap_or(0))
        }

        fn visit_string<E>(self, v: String) -> Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(v.parse::<i64>().unwrap_or(0))
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(0)
        }

        fn visit_none<E>(self) -> Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Ok(0)
        }
    }

    deserializer.deserialize_any(LastUpdateCheckVisitor)
}

fn default_true() -> bool {
    true
}

fn default_threads() -> usize {
    3
}

fn default_schedule_start() -> u8 {
    1
}

fn default_schedule_end() -> u8 {
    7
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            proxy: String::new(),
            use_quota: false,
            saver: false,
            recursive: false,
            force_upload: false,
            pair_live_photos: false,
            skip_incomplete_live_photos: true,
            update_existing_photos_to_live: false,
            upload_threads: 3,
            delete_from_host: false,
            trash_on_delete: true,
            disable_unsupported_files_filter: false,
            set_date_from_filename: false,
            exclude_pattern: String::new(),
            minimize_to_tray: false,
            launch_on_startup: false,
            launch_on_startup_minimized: false,
            notify_on_complete: true,
            use_local_hash_cache: true,
            upload_speed_limit_kbps: 0,
            watch_folders_enabled: false,
            watched_folders: Vec::new(),
            watched_folder_configs: Vec::new(),
            recent_albums: Vec::new(),
            auto_check_updates: true,
            auto_update_interval_hours: default_auto_update_interval_hours(),
            last_update_check: 0,
            last_seen_version: String::new(),
            schedule_enabled: false,
            schedule_start_hour: 1,
            schedule_end_hour: 7,
            pause_on_battery: false,
            dry_run: false,
            locale: default_locale(),
            onboarding_completed: false,
            timestamp_source: TimestampSource::default(),
            album_name: String::new(),
            album_auto_mode: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct AccountConfig {
    #[serde(default)]
    pub credentials: Vec<String>,
    #[serde(default)]
    pub selected: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct Config {
    #[serde(default)]
    pub account: AccountConfig,
    #[serde(default)]
    pub preferences: Preferences,
}

/// Legacy flat config format for backward compatibility with older gotohp.config
#[derive(Debug, Clone, Serialize, Deserialize)]
struct LegacyFlatConfig {
    #[serde(default)]
    pub credentials: Vec<String>,
    #[serde(default)]
    pub selected: String,
    #[serde(default)]
    pub proxy: String,
    #[serde(default, rename = "use_quota")]
    pub use_quota: bool,
    #[serde(default)]
    pub saver: bool,
    #[serde(default)]
    pub recursive: bool,
    #[serde(default, rename = "force_upload")]
    pub force_upload: bool,
    #[serde(default, rename = "pair_live_photos")]
    pub pair_live_photos: bool,
    #[serde(default = "default_true", rename = "skip_incomplete_live_photos")]
    pub skip_incomplete_live_photos: bool,
    #[serde(default, rename = "update_existing_photos_to_live")]
    pub update_existing_photos_to_live: bool,
    #[serde(default = "default_threads", rename = "upload_threads")]
    pub upload_threads: usize,
    #[serde(default, rename = "delete_from_host")]
    pub delete_from_host: bool,
    #[serde(default, rename = "disable_unsupported_files_filter")]
    pub disable_unsupported_files_filter: bool,
    #[serde(default, rename = "set_date_from_filename")]
    pub set_date_from_filename: bool,
    #[serde(default, rename = "exclude_pattern")]
    pub exclude_pattern: String,
}

impl LegacyFlatConfig {
    #[allow(clippy::wrong_self_convention)]
    fn to_config(self) -> Config {
        Config {
            account: AccountConfig {
                credentials: self.credentials,
                selected: self.selected,
            },
            preferences: Preferences {
                proxy: self.proxy,
                use_quota: self.use_quota,
                saver: self.saver,
                recursive: self.recursive,
                force_upload: self.force_upload,
                pair_live_photos: self.pair_live_photos,
                skip_incomplete_live_photos: self.skip_incomplete_live_photos,
                update_existing_photos_to_live: self.update_existing_photos_to_live,
                upload_threads: self.upload_threads,
                delete_from_host: self.delete_from_host,
                disable_unsupported_files_filter: self.disable_unsupported_files_filter,
                set_date_from_filename: self.set_date_from_filename,
                timestamp_source: if self.set_date_from_filename {
                    TimestampSource::FilenameOnly
                } else {
                    TimestampSource::AutoMetadata
                },
                exclude_pattern: self.exclude_pattern,
                ..Default::default()
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SaveCredentialResult {
    pub keyring_saved: bool,
    pub fallback_saved: bool,
}

fn corrupt_backup_path(config_path: &Path) -> PathBuf {
    let mut base_os = config_path.as_os_str().to_os_string();
    base_os.push(".corrupt");
    let base_path = PathBuf::from(&base_os);
    if !base_path.exists() {
        return base_path;
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let seq = CONFIG_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut ts_os = base_os.clone();
    ts_os.push(format!(".{}", ts));
    let ts_path = PathBuf::from(ts_os);
    if !ts_path.exists() {
        return ts_path;
    }
    base_os.push(format!(".{}.{}", ts, seq));
    PathBuf::from(base_os)
}

pub struct ConfigManager {
    config: RwLock<Config>,
    config_path: RwLock<PathBuf>,
    keyring: Arc<KeyringStorage>,
    load_failed_error: RwLock<Option<String>>,
}

static GLOBAL_CONFIG_MANAGER: OnceLock<ConfigManager> = OnceLock::new();

impl ConfigManager {
    pub fn new(config_path: PathBuf, keyring: Arc<KeyringStorage>) -> Self {
        let mut load_failed_error = None;
        let config = match Self::load_from_path(&config_path) {
            Ok(cfg) => cfg,
            Err(err) => {
                tracing::error!("Failed to load config from {:?}: {}", config_path, err);
                let path_absent = matches!(
                    fs::symlink_metadata(&config_path),
                    Err(ref e) if e.kind() == std::io::ErrorKind::NotFound
                );
                if !path_absent {
                    if config_path.is_file() {
                        let bak_path = corrupt_backup_path(&config_path);
                        let _ = secure_copy_file(&config_path, &bak_path);
                    }
                    load_failed_error = Some(err);
                }
                Config::default()
            }
        };
        Self {
            config: RwLock::new(config),
            config_path: RwLock::new(config_path),
            keyring,
            load_failed_error: RwLock::new(load_failed_error),
        }
    }

    pub fn load_error(&self) -> Option<String> {
        self.load_failed_error.read().unwrap().clone()
    }

    pub fn new_with_mock_keyring(config_path: PathBuf) -> Self {
        Self::new(config_path, Arc::new(KeyringStorage::new(Arc::new(MockKeyringProvider::new()))))
    }

    pub fn global() -> &'static ConfigManager {
        GLOBAL_CONFIG_MANAGER.get_or_init(|| {
            let path = determine_config_path(None);
            ConfigManager::new(path, Arc::new(KeyringStorage::new_os()))
        })
    }

    pub fn get_config(&self) -> Config {
        self.config.read().unwrap().clone()
    }

    pub fn get_preferences(&self) -> Preferences {
        self.config.read().unwrap().preferences.clone()
    }

    pub fn get_config_path(&self) -> PathBuf {
        self.config_path.read().unwrap().clone()
    }

    pub fn keyring(&self) -> &Arc<KeyringStorage> {
        &self.keyring
    }

    pub fn update<F>(&self, f: F) -> Result<(), String>
    where
        F: FnOnce(&mut Config),
    {
        let mut cfg = self.config.write().unwrap();
        if let Some(ref load_err) = *self.load_failed_error.read().unwrap() {
            return Err(format!(
                "Refusing to overwrite unreadable or corrupt configuration file: {}",
                load_err
            ));
        }
        let mut next_cfg = cfg.clone();
        f(&mut next_cfg);
        let path = self.config_path.read().unwrap().clone();
        Self::save_to_path(&next_cfg, &path)?;
        *cfg = next_cfg;
        Ok(())
    }

    pub fn load_from_path(path: &Path) -> Result<Config, String> {
        if !path.exists() {
            return Ok(Config::default());
        }
        let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        if !meta.is_file() || meta.file_type().is_symlink() {
            return Err("Config file is a symlink or not a regular file".to_string());
        }
        if meta.len() > 5 * 1024 * 1024 {
            return Err("Config file exceeds maximum allowed size (5 MB)".to_string());
        }
        let content = fs::read_to_string(path).map_err(|e| e.to_string())?;
        if content.trim().is_empty() {
            return Ok(Config::default());
        }

        const LEGACY_FLAT_KEYS: &[&str] = &[
            "credentials",
            "selected",
            "proxy",
            "use_quota",
            "saver",
            "recursive",
            "force_upload",
            "pair_live_photos",
            "skip_incomplete_live_photos",
            "update_existing_photos_to_live",
            "upload_threads",
            "delete_from_host",
            "disable_unsupported_files_filter",
            "set_date_from_filename",
            "exclude_pattern",
        ];

        // Parse into generic YAML value (also covers JSON) to detect legacy flat format vs nested format
        if let Ok(val) = serde_yaml::from_str::<serde_yaml::Value>(&content) {
            match val {
                serde_yaml::Value::Null => return Ok(Config::default()),
                serde_yaml::Value::Mapping(ref map) => {
                    if map.is_empty() {
                        return Ok(Config::default());
                    }
                    let account_key = serde_yaml::Value::String("account".to_string());
                    let preferences_key = serde_yaml::Value::String("preferences".to_string());
                    let has_account = map.contains_key(&account_key);
                    let has_preferences = map.contains_key(&preferences_key);

                    if has_account || has_preferences {
                        let has_explicit_timestamp_source = map
                            .get(&preferences_key)
                            .and_then(|v| v.as_mapping())
                            .map(|prefs_map| {
                                prefs_map.contains_key(serde_yaml::Value::String(
                                    "timestamp_source".to_string(),
                                ))
                            })
                            .unwrap_or(false);
                        let mut cfg = serde_yaml::from_value::<Config>(val).map_err(|e| {
                            format!("Configuration file is corrupted: {}", e)
                        })?;
                        if !has_explicit_timestamp_source && cfg.preferences.set_date_from_filename {
                            cfg.preferences.timestamp_source = TimestampSource::FilenameOnly;
                        }
                        return Ok(cfg);
                    }

                    let has_legacy_key = LEGACY_FLAT_KEYS.iter().any(|k| {
                        map.contains_key(serde_yaml::Value::String((*k).to_string()))
                    });
                    if has_legacy_key {
                        let flat = serde_yaml::from_value::<LegacyFlatConfig>(val).map_err(|e| {
                            format!("Legacy configuration file is corrupted: {}", e)
                        })?;
                        return Ok(flat.to_config());
                    }

                    return Err("Configuration file contains unrecognized top-level keys".to_string());
                }
                _ => {
                    return Err("Configuration file is corrupted or unrecognized YAML/JSON".to_string());
                }
            }
        }

        // Try JSON format fallback if YAML parser rejected syntax (e.g. tabs)
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&content) {
            if let Some(obj) = val.as_object() {
                if obj.is_empty() {
                    return Ok(Config::default());
                }
                if obj.contains_key("account") || obj.contains_key("preferences") {
                    let has_explicit_timestamp_source = obj
                        .get("preferences")
                        .and_then(|v| v.as_object())
                        .map(|prefs_obj| prefs_obj.contains_key("timestamp_source"))
                        .unwrap_or(false);
                    let mut cfg = serde_json::from_value::<Config>(val).map_err(|e| {
                        format!("Configuration JSON is corrupted: {}", e)
                    })?;
                    if !has_explicit_timestamp_source && cfg.preferences.set_date_from_filename {
                        cfg.preferences.timestamp_source = TimestampSource::FilenameOnly;
                    }
                    return Ok(cfg);
                }
                let has_legacy_key = LEGACY_FLAT_KEYS.iter().any(|k| obj.contains_key(*k));
                if has_legacy_key {
                    let flat = serde_json::from_value::<LegacyFlatConfig>(val).map_err(|e| {
                        format!("Legacy configuration JSON is corrupted: {}", e)
                    })?;
                    return Ok(flat.to_config());
                }
            }
        }

        Err("Configuration file is corrupted or unrecognized YAML/JSON".to_string())
    }

    pub fn save_to_path(config: &Config, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            ensure_private_parent_dir(parent).map_err(|e| e.to_string())?;
        }

        let yaml = serde_yaml::to_string(config).map_err(|e| e.to_string())?;
        let seq = CONFIG_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("config.yaml");
        let temp_path = path.with_file_name(format!(".{}.tmp.{}.{}", file_name, std::process::id(), seq));

        let write_res = (|| -> Result<(), String> {
            use std::io::Write;
            let mut opts = fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
                opts.custom_flags(libc::O_NOFOLLOW);
            }
            let mut f = opts.open(&temp_path).map_err(|e| e.to_string())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                f.set_permissions(fs::Permissions::from_mode(0o600))
                    .map_err(|e| e.to_string())?;
            }
            f.write_all(yaml.as_bytes()).map_err(|e| e.to_string())?;
            f.sync_all().map_err(|e| e.to_string())?;
            Ok(())
        })();
        if let Err(e) = write_res {
            let _ = fs::remove_file(&temp_path);
            return Err(e);
        }

        #[cfg(windows)]
        if let Err(e) = restrict_file_permissions_windows(&temp_path) {
            let _ = fs::remove_file(&temp_path);
            return Err(e.to_string());
        }

        if let Err(e) = atomic_rename_with_retry(&temp_path, path) {
            let _ = fs::remove_file(&temp_path);
            return Err(e.to_string());
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))
                .map_err(|e| e.to_string())?;
        }

        #[cfg(windows)]
        restrict_file_permissions_windows(path).map_err(|e| e.to_string())?;

        Ok(())
    }

    pub fn get_credential_for_account(&self, email_opt: Option<&str>) -> Result<String, String> {
        let email = match email_opt {
            Some(e) if !e.trim().is_empty() => e.trim().to_string(),
            _ => {
                let cfg = self.config.read().unwrap();
                cfg.account.selected.clone()
            }
        };

        if email.is_empty() {
            return Err("no account email specified or selected".to_string());
        }

        // 1. Check OS keyring first. A live keyring entry is authoritative over any
        //    plaintext disk fallback `Token=` (save_credential deletes stale keyring entries
        //    and fails closed if deletion fails when falling back to disk).
        let keyring_err = match self.keyring.get_credential(&email) {
            Ok(Some(cred)) if !cred.trim().is_empty() => return Ok(cred),
            Ok(_) => None,
            Err(e) => Some(e),
        };

        // 2. Fall back to an explicit disk credential (one that still carries a Token)
        //    only when the OS keyring returns Ok(None)/empty or Err(_).
        let mut found_sanitized_without_token = false;
        let fallback_cred = {
            let cfg = self.config.read().unwrap();
            let mut found = None;
            for cred in &cfg.account.credentials {
                let params: std::collections::HashMap<String, String> =
                    url::form_urlencoded::parse(cred.as_bytes()).into_owned().collect();
                if let Some(parsed_email) = params.get("Email") {
                    if parsed_email.eq_ignore_ascii_case(&email) {
                        if params.get("Token").map(|t| !t.trim().is_empty()).unwrap_or(false) {
                            found = Some(cred.clone());
                            break;
                        }
                        found_sanitized_without_token = true;
                    }
                }
            }
            found
        };
        if let Some(cred) = fallback_cred {
            return Ok(cred);
        }

        if found_sanitized_without_token {
            if let Some(err) = keyring_err {
                return Err(format!(
                    "OS keyring unavailable for {}: {} (please unlock your keyring or sign in again)",
                    email, err
                ));
            }
            return Err(format!(
                "Keyring has no stored token for {} (session keyring may have been cleared); please sign in again",
                email
            ));
        }

        Err(format!("no credentials found for account: {}", email))
    }

    pub fn save_credential(&self, email: &str, credential: &str) -> Result<SaveCredentialResult, String> {
        let email = email.trim();
        if email.is_empty() {
            return Err("email cannot be empty".to_string());
        }
        if let Some(ref load_err) = *self.load_failed_error.read().unwrap() {
            return Err(format!(
                "Refusing to modify credentials while configuration file is unreadable or corrupt: {}",
                load_err
            ));
        }

        // Snapshot prior keyring value so we can roll back if writing lumen.config fails.
        let prior_keyring = self.keyring.get_credential(email);

        // Try saving to keyring; if keyring storage fails, delete any stale entry
        // so an older keyring token cannot shadow the fallback credential on disk.
        let keyring_result = self.keyring.store_credential(email, credential);
        let keyring_saved = keyring_result.is_ok();
        let should_backup_in_file = !keyring_saved;
        if let Err(ref store_err) = keyring_result {
            if let Err(del_err) = self.keyring.delete_credential(email) {
                match &prior_keyring {
                    Ok(Some(_)) => {
                        return Err(format!(
                            "Failed to store credential in OS keyring ({}) and failed to delete stale keyring entry for '{}': {}",
                            store_err, email, del_err
                        ));
                    }
                    Ok(None) => {
                        if !matches!(self.keyring.get_credential(email), Ok(None)) {
                            return Err(format!(
                                "Failed to store credential in OS keyring ({}) and could not confirm no stale keyring entry exists for '{}': {}",
                                store_err, email, del_err
                            ));
                        }
                    }
                    Err(get_err) => {
                        tracing::warn!(
                            "OS keyring unavailable while falling back to disk for '{}' (lookup: {}, store: {}, delete: {}); live keyring entry will take precedence once available",
                            email,
                            get_err,
                            store_err,
                            del_err
                        );
                    }
                }
            }
        }

        let update_res = self.update(|cfg| {
            cfg.account.selected = email.to_string();
            // Remove existing entry for same email if present
            cfg.account.credentials.retain(|c| {
                if let Some((_, e)) = url::form_urlencoded::parse(c.as_bytes()).find(|(k, _)| k == "Email") {
                    !e.eq_ignore_ascii_case(email)
                } else {
                    true
                }
            });
            if should_backup_in_file {
                cfg.account.credentials.push(credential.to_string());
            } else {
                let sanitized: String = url::form_urlencoded::parse(credential.as_bytes())
                    .filter(|(k, _)| k != "Token")
                    .fold(url::form_urlencoded::Serializer::new(String::new()), |mut ser, (k, v)| {
                        ser.append_pair(&k, &v);
                        ser
                    })
                    .finish();
                cfg.account.credentials.push(sanitized);
            }
        });
        if let Err(err) = update_res {
            if keyring_saved {
                match prior_keyring {
                    Ok(Some(prev)) => {
                        let _ = self.keyring.store_credential(email, &prev);
                    }
                    Ok(None) | Err(_) => {
                        let _ = self.keyring.delete_credential(email);
                    }
                }
            }
            return Err(err);
        }

        Ok(SaveCredentialResult {
            keyring_saved,
            fallback_saved: should_backup_in_file,
        })
    }

    pub fn remove_credential(&self, email: &str) -> Result<(), String> {
        let _ = self.remove_credential_if_present(email)?;
        Ok(())
    }

    pub fn remove_credential_if_present(&self, email: &str) -> Result<bool, String> {
        let email = email.trim();
        if let Some(ref load_err) = *self.load_failed_error.read().unwrap() {
            return Err(format!(
                "Refusing to modify credentials while configuration file is unreadable or corrupt: {}",
                load_err
            ));
        }
        let (had_selected, has_fallback_token) = {
            let cfg = self.config.read().unwrap();
            let selected = cfg.account.selected.eq_ignore_ascii_case(email);
            let mut matched_entry = false;
            let mut fallback_token = false;
            for c in &cfg.account.credentials {
                let is_match = url::form_urlencoded::parse(c.as_bytes())
                    .find(|(k, _)| k == "Email")
                    .map(|(_, e)| e.eq_ignore_ascii_case(email))
                    .unwrap_or(false);
                if is_match {
                    matched_entry = true;
                    if url::form_urlencoded::parse(c.as_bytes())
                        .any(|(k, v)| k == "Token" && !v.trim().is_empty())
                    {
                        fallback_token = true;
                    }
                }
            }
            (selected || matched_entry, fallback_token)
        };
        match self.keyring.get_credential(email) {
            Ok(Some(_)) => {
                self.keyring.delete_credential(email).map_err(|e| {
                    format!(
                        "Failed to delete credential from OS keyring for '{}': {}",
                        email, e
                    )
                })?;
            }
            Ok(None) => {
                if !had_selected {
                    return Ok(false);
                }
            }
            Err(get_err) => {
                if !had_selected {
                    return Ok(false);
                }
                if has_fallback_token {
                    tracing::warn!(
                        "OS keyring unavailable while removing fallback credential for '{}': {}",
                        email,
                        get_err
                    );
                    let _ = self.keyring.delete_credential(email);
                } else {
                    self.keyring.delete_credential(email).map_err(|del_err| {
                        format!(
                            "Failed to delete credential from OS keyring for '{}': {} (lookup error: {})",
                            email, del_err, get_err
                        )
                    })?;
                }
            }
        }

        self.update(|cfg| {
            cfg.account.credentials.retain(|c| {
                if let Some((_, e)) = url::form_urlencoded::parse(c.as_bytes()).find(|(k, _)| k == "Email") {
                    !e.eq_ignore_ascii_case(email)
                } else {
                    true
                }
            });
            if cfg.account.selected.eq_ignore_ascii_case(email) {
                cfg.account.selected = cfg.account.credentials.first().and_then(|c| {
                    url::form_urlencoded::parse(c.as_bytes())
                        .find(|(k, _)| k == "Email")
                        .map(|(_, v)| v.into_owned())
                }).unwrap_or_default();
            }
            for wf in &mut cfg.preferences.watched_folder_configs {
                if wf.account_email.eq_ignore_ascii_case(email) {
                    wf.account_email.clear();
                    wf.enabled = false;
                }
            }
            if cfg.account.selected.is_empty() {
                cfg.preferences.watch_folders_enabled = false;
            }
        })?;

        Ok(true)
    }
}

pub const CONFIG_DIR_NAME: &str = if cfg!(debug_assertions) {
    "lumen-dev"
} else {
    "lumen"
};

pub fn get_user_config_dir() -> PathBuf {
    if let Some(proj_dirs) = directories::BaseDirs::new() {
        proj_dirs.config_dir().to_path_buf()
    } else {
        PathBuf::from(".")
    }
}

pub fn determine_config_path(override_path: Option<&Path>) -> PathBuf {
    if let Some(p) = override_path {
        return p.to_path_buf();
    }

    // 1. Check next to executable (portable mode)
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if let Some(p) = existing_local_config(dir) {
                return p;
            }
        }
    }

    // 2. User config directory: separate dev (`lumen-dev`) and release (`lumen`) directories
    let user_config = get_user_config_dir();
    let lumen_dir = user_config.join(CONFIG_DIR_NAME);
    let lumen_config = lumen_dir.join("lumen.config");

    if lumen_config.exists() {
        return lumen_config;
    }

    // 3. Migration check: legacy gotohp directory (release channel only; never touch release/gotohp from dev builds)
    if !cfg!(debug_assertions) {
        let legacy_dir = user_config.join("gotohp");
        let legacy_config = legacy_dir.join("gotohp.config");

        if legacy_config.exists() {
            let legacy_meta = fs::symlink_metadata(&legacy_config).ok();
            if let Some(m) = legacy_meta {
                if m.is_file()
                    && !m.file_type().is_symlink()
                    && ensure_private_parent_dir(&lumen_dir).is_ok()
                    && secure_copy_file(&legacy_config, &lumen_config).is_ok()
                {
                    for (legacy_name, target_name) in [
                        ("hash_cache.db", "hash_cache.db"),
                        ("hashes.db", "hashes.db"),
                        ("album_registry.json", "album_registry.json"),
                        ("albums.json", "albums.json"),
                    ] {
                        let legacy_file = legacy_dir.join(legacy_name);
                        let target_file = lumen_dir.join(target_name);
                        if !target_file.exists() {
                            let _ = secure_copy_file(&legacy_file, &target_file);
                        }
                    }
                    return lumen_config;
                }
            }
            return legacy_config;
        }
    }

    lumen_config
}

fn existing_local_config(dir: &Path) -> Option<PathBuf> {
    let env_portable = std::env::var("LUMEN_PORTABLE")
        .map(|v| v.trim() == "1")
        .unwrap_or(false);
    existing_local_config_with_env(dir, env_portable)
}

fn existing_local_config_with_env(dir: &Path, env_portable: bool) -> Option<PathBuf> {
    let dir_meta = fs::symlink_metadata(dir).ok()?;
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let current_uid = unsafe { libc::geteuid() };
        if dir_meta.uid() != current_uid || (dir_meta.permissions().mode() & 0o022 != 0) {
            return None;
        }
    }
    let marker = dir.join(".lumen-portable");
    let has_marker = fs::symlink_metadata(&marker)
        .map(|m| m.is_file() && !m.file_type().is_symlink())
        .unwrap_or(false);
    if !has_marker && !env_portable {
        return None;
    }
    for name in ["lumen.config", "gotohp.config"] {
        let candidate = dir.join(name);
        match fs::symlink_metadata(&candidate) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return None;
                }
                if meta.is_file() {
                    return Some(candidate);
                }
            }
            Err(_) => continue,
        }
    }
    None
}

pub fn determine_hash_cache_path(base_dir: &Path) -> PathBuf {
    let standard = base_dir.join("hash_cache.db");
    if standard.exists() {
        return standard;
    }
    let alternate = base_dir.join("hashes.db");
    if alternate.exists() {
        return alternate;
    }
    standard
}

pub fn determine_album_registry_path(base_dir: &Path) -> PathBuf {
    let standard = base_dir.join("album_registry.json");
    if standard.exists() {
        return standard;
    }
    let alternate = base_dir.join("albums.json");
    if alternate.exists() {
        return alternate;
    }
    standard
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_config_save_and_load() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("lumen.config");

        let mut config = Config::default();
        config.account.selected = "test@example.com".to_string();
        config.preferences.upload_threads = 5;
        config.preferences.saver = true;

        ConfigManager::save_to_path(&config, &path).unwrap();
        let loaded = ConfigManager::load_from_path(&path).unwrap();

        assert_eq!(loaded.account.selected, "test@example.com");
        assert_eq!(loaded.preferences.upload_threads, 5);
        assert!(loaded.preferences.saver);
    }

    #[test]
    fn test_legacy_flat_config_migration() {
        let yaml = r#"
selected: "legacy@example.com"
upload_threads: 4
saver: true
force_upload: true
"#;
        let dir = tempdir().unwrap();
        let path = dir.path().join("gotohp.config");
        fs::write(&path, yaml).unwrap();

        let loaded = ConfigManager::load_from_path(&path).unwrap();
        assert_eq!(loaded.account.selected, "legacy@example.com");
        assert_eq!(loaded.preferences.upload_threads, 4);
        assert!(loaded.preferences.saver);
        assert!(loaded.preferences.force_upload);
    }

    #[test]
    fn test_config_manager_credentials() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("lumen.config");
        let mgr = ConfigManager::new_with_mock_keyring(path);

        let email = "alpha@example.com";
        let cred = "androidId=1234&Email=alpha@example.com&Token=secret_token";

        mgr.save_credential(email, cred).unwrap();
        assert_eq!(mgr.get_config().account.selected, email);

        let retrieved = mgr.get_credential_for_account(Some(email)).unwrap();
        assert_eq!(retrieved, cred);

        let retrieved_default = mgr.get_credential_for_account(None).unwrap();
        assert_eq!(retrieved_default, cred);

        mgr.remove_credential(email).unwrap();
        assert!(mgr.get_credential_for_account(Some(email)).is_err());
    }

    #[test]
    fn test_keyring_fallback_0600_permissions_and_storage() {
        use crate::keyring::{FailingKeyringProvider, KeyringStorage};

        let dir = tempdir().unwrap();
        let path = dir.path().join("lumen.config");
        let failing_keyring = Arc::new(KeyringStorage::new(Arc::new(FailingKeyringProvider)));
        let mgr = ConfigManager::new(path.clone(), failing_keyring);

        let email = "fallback@example.com";
        let cred = "androidId=5678&Email=fallback@example.com&Token=fallback_secret";

        let result = mgr.save_credential(email, cred).unwrap();
        assert!(!result.keyring_saved, "Keyring should not have been used");
        assert!(result.fallback_saved, "Fallback storage should have been used");

        // Verify content written to file
        let file_content = fs::read_to_string(&path).unwrap();
        assert!(file_content.contains("fallback_secret"), "Config file must contain fallback credential");
        assert!(file_content.contains("fallback@example.com"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let meta = fs::metadata(&path).unwrap();
            let mode = meta.permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "Config file must be mode 0600 (-rw-------)");
        }

        // Test retrieval from fallback file
        let retrieved = mgr.get_credential_for_account(Some(email)).unwrap();
        assert_eq!(retrieved, cred);
    }

    #[test]
    fn test_determine_cache_and_album_paths() {
        let dir = tempdir().unwrap();
        let path = dir.path();

        // Default when neither exists
        assert_eq!(determine_hash_cache_path(path), path.join("hash_cache.db"));
        assert_eq!(determine_album_registry_path(path), path.join("album_registry.json"));

        // If hashes.db exists, it should fall back to it
        fs::write(path.join("hashes.db"), b"").unwrap();
        fs::write(path.join("albums.json"), b"").unwrap();
        assert_eq!(determine_hash_cache_path(path), path.join("hashes.db"));
        assert_eq!(determine_album_registry_path(path), path.join("albums.json"));

        // If hash_cache.db exists, it takes precedence
        fs::write(path.join("hash_cache.db"), b"").unwrap();
        fs::write(path.join("album_registry.json"), b"").unwrap();
        assert_eq!(determine_hash_cache_path(path), path.join("hash_cache.db"));
        assert_eq!(determine_album_registry_path(path), path.join("album_registry.json"));
    }

    #[test]
    fn test_go_yaml_config_with_string_last_update_check() {
        let yaml_str = r#"
account:
  credentials:
    - "Email=test%40gmail.com&Token=secret_token"
  selected: "test@gmail.com"
preferences:
  proxy: ""
  use_quota: false
  saver: true
  recursive: true
  force_upload: false
  upload_threads: 4
  auto_check_updates: true
  last_update_check: "2026-11-08T12:34:56Z"
"#;
        let cfg: Config = serde_yaml::from_str(yaml_str).expect("Failed to deserialize Go config");
        assert_eq!(cfg.account.selected, "test@gmail.com");
        assert_eq!(cfg.preferences.upload_threads, 4);
        assert!(cfg.preferences.saver);
        assert_eq!(cfg.preferences.last_update_check, 0);
    }

    #[test]
    fn test_corrupt_config_returns_err_and_preserves_backup() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("lumen.config");
        fs::write(&path, ":::not valid yaml or json [[[").unwrap();

        assert!(ConfigManager::load_from_path(&path).is_err());

        let mgr = ConfigManager::new_with_mock_keyring(path.clone());
        let mut bak = path.as_os_str().to_os_string();
        bak.push(".corrupt");
        let bak_path = PathBuf::from(bak);
        assert!(bak_path.exists(), "corrupt config backup should be preserved");
        assert_eq!(mgr.get_config().account.selected, "");
    }

    #[test]
    fn test_get_credential_rejects_stripped_tokenless_fallback_when_keyring_empty() {
        use crate::keyring::{KeyringStorage, MockKeyringProvider};

        let dir = tempdir().unwrap();
        let path = dir.path().join("lumen.config");
        let keyring = Arc::new(KeyringStorage::new(Arc::new(MockKeyringProvider::new())));
        let mgr = ConfigManager::new(path, keyring.clone());

        let email = "lost@example.com";
        let cred = "androidId=9999&Email=lost@example.com&Token=secret_master_token";
        mgr.save_credential(email, cred).unwrap();

        // Simulate OS session keyring cleared (e.g. reboot on keyutils)
        keyring.delete_credential(email).unwrap();

        let err = mgr.get_credential_for_account(Some(email)).unwrap_err();
        assert!(
            err.contains("Keyring has no stored token") || err.contains("OS keyring unavailable"),
            "unexpected error: {}",
            err
        );
    }

    #[test]
    fn test_backward_compatible_config_extensions_yaml_and_json() {
        let legacy_yaml = r#"
account:
  selected: "user@example.com"
preferences:
  saver: true
  set_date_from_filename: true
  watched_folder_configs:
    - path: "/tmp/photos"
      account_email: "user@example.com"
      enabled: true
      include_subfolders: true
      album_mode: "none"
      album_name_or_key: ""
"#;
        let dir = tempdir().unwrap();
        let yaml_path = dir.path().join("legacy.yaml");
        fs::write(&yaml_path, legacy_yaml).unwrap();
        let loaded = ConfigManager::load_from_path(&yaml_path).unwrap();
        assert!(!loaded.preferences.onboarding_completed);
        assert_eq!(loaded.preferences.timestamp_source, TimestampSource::FilenameOnly);
        assert_eq!(loaded.preferences.effective_timestamp_source(), TimestampSource::FilenameOnly);
        assert_eq!(loaded.preferences.watched_folder_configs.len(), 1);
        let wf = &loaded.preferences.watched_folder_configs[0];
        assert_eq!(wf.media_filter, MediaFilter::All);
        assert!(wf.exclude_patterns.is_empty());
        assert_eq!(wf.min_file_size_bytes, None);
        assert_eq!(wf.max_file_size_bytes, None);
        assert!(!wf.delete_after_backup);

        // JSON with explicit new fields
        let json_cfg = r#"{
            "account": { "selected": "user@example.com" },
            "preferences": {
                "onboarding_completed": true,
                "timestamp_source": "file_mtime",
                "set_date_from_filename": true,
                "watched_folder_configs": [
                    {
                        "path": "/tmp/vids",
                        "media_filter": "videos_only",
                        "exclude_patterns": ["*.tmp", "*/screenshots/*"],
                        "min_file_size_bytes": 1024,
                        "max_file_size_bytes": 1048576,
                        "delete_after_backup": true
                    }
                ]
            }
        }"#;
        let json_path = dir.path().join("modern.json");
        fs::write(&json_path, json_cfg).unwrap();
        let loaded_json = ConfigManager::load_from_path(&json_path).unwrap();
        assert!(loaded_json.preferences.onboarding_completed);
        assert_eq!(loaded_json.preferences.timestamp_source, TimestampSource::FileMtime);
        assert_eq!(loaded_json.preferences.effective_timestamp_source(), TimestampSource::FileMtime);
        let wf2 = &loaded_json.preferences.watched_folder_configs[0];
        assert_eq!(wf2.media_filter, MediaFilter::VideosOnly);
        assert_eq!(wf2.exclude_patterns, vec!["*.tmp", "*/screenshots/*"]);
        assert_eq!(wf2.min_file_size_bytes, Some(1024));
        assert_eq!(wf2.max_file_size_bytes, Some(1048576));
        assert!(wf2.delete_after_backup);

        // Direct serde_yaml deserialization without load_from_path still honors effective_timestamp_source
        let direct: Config = serde_yaml::from_str(legacy_yaml).unwrap();
        assert_eq!(direct.preferences.effective_timestamp_source(), TimestampSource::FilenameOnly);
    }

    #[test]
    fn test_validate_folder_rules_edge_cases() {
        let mut cfg = WatchedFolderConfig::default();
        assert!(validate_folder_rules(&cfg).is_ok());

        // Valid rules
        cfg.exclude_patterns = vec!["*.tmp".to_string(), "*/screenshots/*".to_string()];
        cfg.min_file_size_bytes = Some(100);
        cfg.max_file_size_bytes = Some(100);
        assert!(validate_folder_rules(&cfg).is_ok());

        // Min > Max rejected
        cfg.min_file_size_bytes = Some(200);
        cfg.max_file_size_bytes = Some(100);
        assert!(validate_folder_rules(&cfg).is_err());
        cfg.min_file_size_bytes = None;
        cfg.max_file_size_bytes = None;

        // Empty / whitespace pattern rejected
        cfg.exclude_patterns = vec!["   ".to_string()];
        assert!(validate_folder_rules(&cfg).is_err());

        // NUL byte rejected
        cfg.exclude_patterns = vec!["foo\0bar".to_string()];
        assert!(validate_folder_rules(&cfg).is_err());

        // Oversized pattern (> 256 chars) rejected
        cfg.exclude_patterns = vec!["a".repeat(MAX_FOLDER_EXCLUDE_PATTERN_LEN + 1)];
        assert!(validate_folder_rules(&cfg).is_err());

        // Max length (256 chars) accepted
        cfg.exclude_patterns = vec!["a".repeat(MAX_FOLDER_EXCLUDE_PATTERN_LEN)];
        assert!(validate_folder_rules(&cfg).is_ok());

        // Too many patterns (> 32) rejected
        cfg.exclude_patterns = (0..=MAX_FOLDER_EXCLUDE_PATTERNS)
            .map(|i| format!("pat_{}.tmp", i))
            .collect();
        assert!(validate_folder_rules(&cfg).is_err());

        // Exactly 32 accepted
        cfg.exclude_patterns.pop();
        assert!(validate_folder_rules(&cfg).is_ok());
    }

    #[test]
    fn test_secure_copy_file_rejects_oversized_file() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("huge.bin");
        let dst = dir.path().join("huge.copy");
        let f = fs::File::create(&src).unwrap();
        f.set_len(5 * 1024 * 1024 + 1).unwrap();

        let err = secure_copy_file(&src, &dst).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        assert!(!dst.exists());
    }

    #[test]
    fn test_preferences_trash_on_delete_defaults_and_serde() {
        assert!(Preferences::default().trash_on_delete);

        // Legacy YAML omitting trash_on_delete deserializes as true
        let legacy_yaml = "preferences:\n  delete_from_host: false\n";
        let cfg: Config = serde_yaml::from_str(legacy_yaml).unwrap();
        assert!(cfg.preferences.trash_on_delete);

        // Explicit false persists
        let explicit_false = "preferences:\n  trash_on_delete: false\n";
        let cfg_false: Config = serde_yaml::from_str(explicit_false).unwrap();
        assert!(!cfg_false.preferences.trash_on_delete);
    }

    #[test]
    fn test_include_extensions_normalization_and_validation() {
        assert_eq!(normalize_include_extension("  .JPG ").unwrap(), "jpg");
        assert_eq!(normalize_include_extension("heic").unwrap(), "heic");
        assert_eq!(normalize_include_extension("3gp").unwrap(), "3gp");
        assert_eq!(
            normalize_include_extension(&"a".repeat(MAX_FOLDER_INCLUDE_EXTENSION_LEN)).unwrap(),
            "a".repeat(MAX_FOLDER_INCLUDE_EXTENSION_LEN)
        );

        for invalid in [
            "",
            "   ",
            ".",
            "..jpg",
            ".jpg.",
            "*.jpg",
            "jp?",
            "a/b",
            "a\\b",
            "j p g",
            "jpg\0",
            "café",
        ] {
            assert!(
                normalize_include_extension(invalid).is_err(),
                "expected '{}' to be rejected",
                invalid
            );
        }
        assert!(normalize_include_extension(&"a".repeat(MAX_FOLDER_INCLUDE_EXTENSION_LEN + 1)).is_err());

        // Deduplicates preserving first-seen order
        let deduped = normalize_include_extensions(&[
            ".JPG".to_string(),
            "png".to_string(),
            "  jpg ".to_string(),
            ".HEIC".to_string(),
            "PNG".to_string(),
        ])
        .unwrap();
        assert_eq!(deduped, vec!["jpg", "png", "heic"]);

        // 32 unique + 1 duplicate still normalizes to 32 unique entries
        let mut with_dup: Vec<String> = (0..MAX_FOLDER_INCLUDE_EXTENSIONS)
            .map(|i| format!("e{}", i))
            .collect();
        with_dup.push("E0".to_string());
        assert_eq!(
            normalize_include_extensions(&with_dup).unwrap().len(),
            MAX_FOLDER_INCLUDE_EXTENSIONS
        );

        // 33 unique rejected by normalize_include_extensions
        let mut too_many_unique: Vec<String> = (0..=MAX_FOLDER_INCLUDE_EXTENSIONS)
            .map(|i| format!("e{}", i))
            .collect();
        assert!(normalize_include_extensions(&too_many_unique).is_err());

        // validate_folder_rules rejects > 32 raw entries and invalid entries
        let mut cfg = WatchedFolderConfig {
            include_extensions: too_many_unique.clone(),
            ..Default::default()
        };
        assert!(validate_folder_rules(&cfg).is_err());
        too_many_unique.pop();
        cfg.include_extensions = too_many_unique;
        assert!(validate_folder_rules(&cfg).is_ok());

        cfg.include_extensions = vec!["*.jpg".to_string()];
        assert!(validate_folder_rules(&cfg).is_err());

        // Legacy YAML without include_extensions defaults to empty vec
        let legacy_yaml = "preferences:\n  watched_folder_configs:\n    - path: /tmp/cam\n";
        let loaded: Config = serde_yaml::from_str(legacy_yaml).unwrap();
        assert!(loaded.preferences.watched_folder_configs[0]
            .include_extensions
            .is_empty());
    }

    #[test]
    fn test_sort_watched_folder_configs_by_specificity() {
        let dir = tempdir().unwrap();
        let shallow_long = dir.path().join("very_long_shallow_directory_name");
        let deep = dir.path().join("a").join("b").join("c").join("d");
        let sibling_a = dir.path().join("a").join("b").join("x");
        let sibling_b = dir.path().join("a").join("b").join("yy");
        let sibling_c = dir.path().join("a").join("b").join("z");
        fs::create_dir_all(&shallow_long).unwrap();
        fs::create_dir_all(&deep).unwrap();
        fs::create_dir_all(&sibling_a).unwrap();
        fs::create_dir_all(&sibling_b).unwrap();
        fs::create_dir_all(&sibling_c).unwrap();

        let mk = |p: &Path| WatchedFolderConfig {
            path: p.to_string_lossy().to_string(),
            ..Default::default()
        };

        let mut configs = vec![
            mk(&shallow_long),
            mk(&sibling_c),
            mk(&deep),
            mk(&sibling_a),
            mk(&sibling_b),
        ];
        sort_watched_folder_configs_by_specificity(&mut configs);

        let ordered: Vec<&str> = configs.iter().map(|c| c.path.as_str()).collect();
        let expected_deep = deep.to_string_lossy().to_string();
        let expected_sib_b = sibling_b.to_string_lossy().to_string();
        let expected_sib_a = sibling_a.to_string_lossy().to_string();
        let expected_sib_c = sibling_c.to_string_lossy().to_string();
        let expected_shallow = shallow_long.to_string_lossy().to_string();
        assert_eq!(
            ordered,
            vec![
                expected_deep.as_str(),
                expected_sib_b.as_str(),
                expected_sib_a.as_str(),
                expected_sib_c.as_str(),
                expected_shallow.as_str(),
            ]
        );
    }

    #[test]
    fn test_corrupt_config_update_refused_and_timestamped_backup_created() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("lumen.config");
        let existing_bak = PathBuf::from(format!("{}.corrupt", path.display()));
        fs::write(&existing_bak, "older corrupt backup").unwrap();
        fs::write(&path, ":::newer corrupt payload").unwrap();

        let mgr = ConfigManager::new_with_mock_keyring(path.clone());
        let err = mgr.update(|cfg| cfg.preferences.upload_threads = 9);
        assert!(err.is_err(), "update() must refuse to overwrite failed config");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            ":::newer corrupt payload",
            "original corrupt config file must remain intact"
        );
        assert_eq!(
            fs::read_to_string(&existing_bak).unwrap(),
            "older corrupt backup",
            "pre-existing .corrupt backup must not be overwritten"
        );

        let timestamped_backups: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                name.starts_with("lumen.config.corrupt.")
            })
            .collect();
        assert!(
            !timestamped_backups.is_empty(),
            "expected timestamped .corrupt.* backup for newer corrupt file"
        );
    }

    #[test]
    fn test_remove_credential_if_present_propagates_keyring_delete_error() {
        use crate::keyring::KeyringProvider;
        use std::sync::Mutex;

        struct DeleteFailKeyring {
            store: Mutex<std::collections::HashMap<String, String>>,
        }
        impl KeyringProvider for DeleteFailKeyring {
            fn set(&self, _service: &str, key: &str, value: &str) -> Result<(), String> {
                self.store
                    .lock()
                    .unwrap()
                    .insert(key.to_string(), value.to_string());
                Ok(())
            }
            fn get(&self, _service: &str, key: &str) -> Result<Option<String>, String> {
                Ok(self.store.lock().unwrap().get(key).cloned())
            }
            fn delete(&self, _service: &str, _key: &str) -> Result<(), String> {
                Err("keyring locked".to_string())
            }
        }

        let dir = tempdir().unwrap();
        let path = dir.path().join("lumen.config");
        let keyring = Arc::new(KeyringStorage::new(Arc::new(DeleteFailKeyring {
            store: Mutex::new(std::collections::HashMap::new()),
        })));
        let mgr = ConfigManager::new(path, keyring.clone());
        let email = "locked@example.com";
        let cred = "androidId=1&Email=locked@example.com&Token=live_secret";
        mgr.save_credential(email, cred).unwrap();

        let err = mgr.remove_credential_if_present(email);
        assert!(
            err.is_err(),
            "failing OS keyring delete for existing entry must return Err"
        );
        assert_eq!(
            mgr.get_config().account.selected,
            email,
            "config entry must remain intact when keyring delete fails"
        );
        assert_eq!(
            keyring.get_credential(email).unwrap().as_deref(),
            Some(cred)
        );
    }

    #[test]
    fn test_save_credential_rolls_back_keyring_on_config_update_failure() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("lumen.config");
        let keyring = Arc::new(KeyringStorage::new(Arc::new(MockKeyringProvider::new())));
        let mgr = ConfigManager::new(path.clone(), keyring.clone());

        let email = "alice@example.com";
        let old_cred = "androidId=1&Email=alice@example.com&Token=old_tok";
        let new_cred = "androidId=1&Email=alice@example.com&Token=new_tok";
        mgr.save_credential(email, old_cred).unwrap();

        // Replace config path with a non-empty directory so atomic_rename fails deterministically
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        fs::write(path.join("blocker"), b"x").unwrap();

        // Overwriting existing account must roll back to old_cred
        assert!(mgr.save_credential(email, new_cred).is_err());
        assert_eq!(
            keyring.get_credential(email).unwrap().as_deref(),
            Some(old_cred),
            "keyring must roll back to prior credential on config write failure"
        );

        // Saving brand-new account must delete newly stored keyring entry on failure
        let bob = "bob@example.com";
        let bob_cred = "androidId=2&Email=bob@example.com&Token=bob_tok";
        assert!(mgr.save_credential(bob, bob_cred).is_err());
        assert_eq!(
            keyring.get_credential(bob).unwrap(),
            None,
            "newly written keyring entry must be rolled back on config write failure"
        );
    }

    #[test]
    fn test_remove_fallback_credential_succeeds_when_keyring_unavailable() {
        use crate::keyring::FailingKeyringProvider;

        let dir = tempdir().unwrap();
        let path = dir.path().join("lumen.config");
        let keyring = Arc::new(KeyringStorage::new(Arc::new(FailingKeyringProvider)));
        let mgr = ConfigManager::new(path, keyring);

        let email = "fallback_rm@example.com";
        let cred = "androidId=9&Email=fallback_rm@example.com&Token=disk_secret";
        let saved = mgr.save_credential(email, cred).unwrap();
        assert!(saved.fallback_saved);

        assert!(mgr.remove_credential_if_present(email).unwrap());
        assert_eq!(mgr.get_config().account.selected, "");
        assert!(!mgr.remove_credential_if_present("missing@example.com").unwrap());
    }

    #[test]
    fn test_remove_credential_disables_bound_watched_folders_when_other_account_remains() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("lumen.config");
        let mgr = ConfigManager::new_with_mock_keyring(path);

        mgr.save_credential("alice@example.com", "androidId=1&Email=alice@example.com&Token=t1")
            .unwrap();
        mgr.save_credential("bob@example.com", "androidId=2&Email=bob@example.com&Token=t2")
            .unwrap();
        mgr.update(|cfg| {
            cfg.preferences.watched_folder_configs.push(WatchedFolderConfig {
                path: "/photos/alice".to_string(),
                account_email: "alice@example.com".to_string(),
                enabled: true,
                ..Default::default()
            });
            cfg.preferences.watched_folder_configs.push(WatchedFolderConfig {
                path: "/photos/bob".to_string(),
                account_email: "bob@example.com".to_string(),
                enabled: true,
                ..Default::default()
            });
        })
        .unwrap();

        mgr.remove_credential("alice@example.com").unwrap();
        let cfg = mgr.get_config();
        assert_eq!(cfg.account.selected, "bob@example.com");
        let alice_wf = cfg
            .preferences
            .watched_folder_configs
            .iter()
            .find(|wf| wf.path == "/photos/alice")
            .unwrap();
        assert!(!alice_wf.enabled, "removed account's watched folder must be disabled");
        assert!(alice_wf.account_email.is_empty());
        let bob_wf = cfg
            .preferences
            .watched_folder_configs
            .iter()
            .find(|wf| wf.path == "/photos/bob")
            .unwrap();
        assert!(bob_wf.enabled, "surviving account's watched folder must stay enabled");
        assert_eq!(bob_wf.account_email, "bob@example.com");
    }

    #[test]
    fn test_save_credential_fails_closed_when_stale_keyring_entry_cannot_be_deleted() {
        use crate::keyring::KeyringProvider;
        use std::sync::Mutex;

        struct StoreAndDeleteFailKeyring {
            store: Mutex<std::collections::HashMap<String, String>>,
        }
        impl KeyringProvider for StoreAndDeleteFailKeyring {
            fn set(&self, _service: &str, _key: &str, _value: &str) -> Result<(), String> {
                Err("write denied".to_string())
            }
            fn get(&self, _service: &str, key: &str) -> Result<Option<String>, String> {
                Ok(self.store.lock().unwrap().get(key).cloned())
            }
            fn delete(&self, _service: &str, _key: &str) -> Result<(), String> {
                Err("delete denied".to_string())
            }
        }

        let dir = tempdir().unwrap();
        let path = dir.path().join("lumen.config");
        let provider = Arc::new(StoreAndDeleteFailKeyring {
            store: Mutex::new(std::collections::HashMap::from([(
                format!("{}alice@example.com", crate::keyring::KEYRING_ACCOUNT_PREFIX),
                "androidId=1&Email=alice@example.com&Token=stale_token".to_string(),
            )])),
        });
        let keyring = Arc::new(KeyringStorage::new(provider));
        let mgr = ConfigManager::new(path.clone(), keyring);

        let err = mgr.save_credential(
            "alice@example.com",
            "androidId=1&Email=alice@example.com&Token=new_token",
        );
        assert!(
            err.is_err(),
            "must fail closed when keyring store fails and stale entry cannot be deleted"
        );
        if path.exists() {
            assert!(!fs::read_to_string(&path).unwrap().contains("new_token"));
        }
    }

    #[test]
    fn test_get_credential_prefers_live_keyring_over_disk_token_and_falls_back_when_absent_or_error() {
        use crate::keyring::{FailingKeyringProvider, KeyringProvider};
        use std::sync::atomic::AtomicBool;
        use std::sync::Mutex;

        struct ToggleUnavailableKeyring {
            unavailable: AtomicBool,
            store: Mutex<std::collections::HashMap<String, String>>,
        }
        impl KeyringProvider for ToggleUnavailableKeyring {
            fn set(&self, _service: &str, key: &str, value: &str) -> Result<(), String> {
                if self.unavailable.load(Ordering::SeqCst) {
                    return Err("daemon offline".to_string());
                }
                self.store.lock().unwrap().insert(key.to_string(), value.to_string());
                Ok(())
            }
            fn get(&self, _service: &str, key: &str) -> Result<Option<String>, String> {
                if self.unavailable.load(Ordering::SeqCst) {
                    return Err("daemon offline".to_string());
                }
                Ok(self.store.lock().unwrap().get(key).cloned())
            }
            fn delete(&self, _service: &str, key: &str) -> Result<(), String> {
                if self.unavailable.load(Ordering::SeqCst) {
                    return Err("daemon offline".to_string());
                }
                self.store.lock().unwrap().remove(key);
                Ok(())
            }
        }

        let dir = tempdir().unwrap();
        let path = dir.path().join("lumen.config");
        let keyring_key = format!("{}alice@example.com", crate::keyring::KEYRING_ACCOUNT_PREFIX);
        let provider = Arc::new(ToggleUnavailableKeyring {
            unavailable: AtomicBool::new(false),
            store: Mutex::new(std::collections::HashMap::from([(
                keyring_key.clone(),
                "androidId=1&Email=alice@example.com&Token=live_keyring_token".to_string(),
            )])),
        });
        let mgr = ConfigManager::new(path.clone(), Arc::new(KeyringStorage::new(provider.clone())));
        mgr.update(|cfg| {
            cfg.account.selected = "alice@example.com".to_string();
            cfg.account.credentials.push(
                "androidId=1&Email=alice@example.com&Token=tampered_disk_token".to_string(),
            );
        })
        .unwrap();

        // (a) When OS keyring has a live entry AND lumen.config has a tampered plaintext Token=, keyring wins
        let live_cred = mgr.get_credential_for_account(Some("alice@example.com")).unwrap();
        assert!(
            live_cred.contains("live_keyring_token"),
            "expected live keyring credential to take precedence, got {}",
            live_cred
        );

        // (b1) When OS keyring returns Ok(None), disk fallback works cleanly
        provider.store.lock().unwrap().remove(&keyring_key);
        let fallback_none = mgr.get_credential_for_account(Some("alice@example.com")).unwrap();
        assert!(
            fallback_none.contains("tampered_disk_token"),
            "expected disk fallback when keyring returns Ok(None), got {}",
            fallback_none
        );

        // (b2) When OS keyring returns Err(_), disk fallback works cleanly
        provider.store.lock().unwrap().insert(
            keyring_key,
            "androidId=1&Email=alice@example.com&Token=live_keyring_token".to_string(),
        );
        provider.unavailable.store(true, Ordering::SeqCst);
        let fallback_err = mgr.get_credential_for_account(Some("alice@example.com")).unwrap();
        assert!(
            fallback_err.contains("tampered_disk_token"),
            "expected disk fallback when keyring returns Err, got {}",
            fallback_err
        );

        // Also confirm with FailingKeyringProvider reading the same config file
        let failing_mgr = ConfigManager::new(
            path,
            Arc::new(KeyringStorage::new(Arc::new(FailingKeyringProvider))),
        );
        let fallback_failing = failing_mgr
            .get_credential_for_account(Some("alice@example.com"))
            .unwrap();
        assert!(
            fallback_failing.contains("tampered_disk_token"),
            "expected disk fallback with FailingKeyringProvider, got {}",
            fallback_failing
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_ensure_private_parent_dir_rejects_symlink_and_tightens_mode() {
        use std::os::unix::fs::PermissionsExt;

        let base = tempdir().unwrap();
        let real_dir = base.path().join("real");
        fs::create_dir(&real_dir).unwrap();
        fs::set_permissions(&real_dir, fs::Permissions::from_mode(0o777)).unwrap();

        ensure_private_parent_dir(&real_dir).unwrap();
        let mode = fs::symlink_metadata(&real_dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "pre-existing user-owned writable dir must be tightened to 0o700");

        let sym_dir = base.path().join("sym");
        std::os::unix::fs::symlink(&real_dir, &sym_dir).unwrap();
        assert!(
            ensure_private_parent_dir(&sym_dir).is_err(),
            "ensure_private_parent_dir must reject symlinked parent directory"
        );
    }

    #[test]
    fn test_portable_config_requires_opt_in_and_safe_dir() {
        let dir = tempdir().unwrap();
        let cfg = dir.path().join("lumen.config");
        fs::write(&cfg, "account:\n  selected: ''\n").unwrap();

        // Without opt-in marker, portable discovery must return None
        assert_eq!(existing_local_config(dir.path()), None);

        // With explicit marker on safe private dir, portable discovery succeeds
        let marker = dir.path().join(".lumen-portable");
        fs::write(&marker, b"").unwrap();
        assert_eq!(existing_local_config(dir.path()), Some(cfg.clone()));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            // Group/world-writable portable dir rejected
            fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o775)).unwrap();
            assert_eq!(existing_local_config(dir.path()), None);
            fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();

            // Symlinked portable dir rejected
            let parent = tempdir().unwrap();
            let sym_dir = parent.path().join("portable_link");
            std::os::unix::fs::symlink(dir.path(), &sym_dir).unwrap();
            assert_eq!(existing_local_config(&sym_dir), None);

            // Symlinked config file rejected
            let real_cfg = dir.path().join("real.config");
            fs::write(&real_cfg, b"x").unwrap();
            fs::remove_file(&cfg).unwrap();
            std::os::unix::fs::symlink(&real_cfg, &cfg).unwrap();
            assert_eq!(existing_local_config(dir.path()), None);
        }
    }
}
