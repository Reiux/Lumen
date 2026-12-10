//! Lumen CLI
//!
//! A native command-line interface for uploading media to Google Photos.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand, ValueEnum};
use indicatif::{MultiProgress, ProgressBar, ProgressStyle};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tracing_subscriber::EnvFilter;

use lumen_core::album::{
    sync_files_to_album, sync_folder_to_album, AlbumRegistry, AlbumSyncResult, RemoteAlbumsResult,
    TrackedAlbum,
};
use lumen_core::api::{Api, ApiOptions};
use lumen_core::auth::{
    build_google_photos_credential, exchange_embedded_setup_token, generate_android_id,
    looks_like_auth_string, normalize_oauth_token, TokenManager, EMBEDDED_SETUP_AUTH_ENDPOINT,
};
use lumen_core::config::{
    determine_album_registry_path, determine_config_path, determine_hash_cache_path, paths_equal,
    Config, ConfigManager, TimestampSource, WatchedFolderConfig,
};
use lumen_core::dedup::HashCache;
use lumen_core::diagnostics::{
    format_diagnostics_report, redact_sensitive_text, run_diagnostics, DiagnosticsOptions,
    DiagnosticsReport,
};
use lumen_core::history::{
    now_epoch_ms, BackupHistory, FinishBackupRun, NewBackupItem, NewBackupRun,
};
use lumen_core::keyring::KeyringStorage;
use lumen_core::livephoto::{classify_upload_work, LivePhotoClassificationOptions};
use lumen_core::net::create_http_client;
use lumen_core::scanner::{
    scan_directories_incremental, scan_media_files, FolderFilterRules, ScanOptions,
};
use lumen_core::upload::{FileUploadResult, UploadEngine, UploadEvent, UploadOptions};

const CLI_VERSION: &str = if cfg!(debug_assertions) {
    concat!(env!("CARGO_PKG_VERSION"), "-dev")
} else {
    env!("CARGO_PKG_VERSION")
};

#[derive(Parser, Debug)]
#[command(
    name = "lumen-cli",
    about = "Native Google Photos desktop uploader with Material Design 3 and Live Photos support",
    version = CLI_VERSION
)]
pub struct Cli {
    /// Path to configuration file (overrides default config path)
    #[arg(long, global = true)]
    pub config: Option<PathBuf>,

    /// Enable verbose diagnostic logging
    #[arg(short, long, global = true)]
    pub verbose: bool,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Upload files or directories to Google Photos
    Upload(UploadArgs),

    /// Watch directories and automatically back up new media files
    Watch(WatchArgs),

    /// Manage account credentials
    Creds(CredsArgs),

    /// Manage local hash deduplication cache
    Cache(CacheArgs),

    /// Run self-diagnostics checks (DNS, Google endpoints, SHA-1 hasher, keyring, inotify)
    Doctor(DoctorArgs),

    /// List tracked/remote albums and sync folders to albums
    Albums(AlbumsArgs),

    /// Install or uninstall the background watch service
    Service(ServiceArgs),
}

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
#[value(rename_all = "snake_case")]
pub enum CliTimestampSource {
    AutoMetadata,
    FilenameOnly,
    FileMtime,
}

impl From<CliTimestampSource> for TimestampSource {
    fn from(src: CliTimestampSource) -> Self {
        match src {
            CliTimestampSource::AutoMetadata => TimestampSource::AutoMetadata,
            CliTimestampSource::FilenameOnly => TimestampSource::FilenameOnly,
            CliTimestampSource::FileMtime => TimestampSource::FileMtime,
        }
    }
}

#[derive(Args, Debug, Clone)]
pub struct UploadArgs {
    /// Files or directories to upload
    #[arg(required = true)]
    pub paths: Vec<PathBuf>,

    /// Recurse into subdirectories
    #[arg(short = 'r', long, default_missing_value = "true", num_args = 0..=1, require_equals = true)]
    pub recursive: Option<bool>,

    /// Force re-uploading files even if already present in library or cache
    #[arg(short = 'f', long, alias = "force", default_missing_value = "true", num_args = 0..=1, require_equals = true)]
    pub force_upload: Option<bool>,

    /// Use Google Photos Storage Saver quality (free high-quality compression)
    #[arg(short = 's', long, default_missing_value = "true", num_args = 0..=1, require_equals = true)]
    pub saver: Option<bool>,

    /// Number of concurrent upload threads (default from config or 5)
    #[arg(short = 't', long)]
    pub threads: Option<usize>,

    /// Count against Google Drive/Photos storage quota
    #[arg(short = 'u', long, default_missing_value = "true", num_args = 0..=1, require_equals = true)]
    pub use_quota: Option<bool>,

    /// Album name or existing album link/key to add uploaded items to
    #[arg(short = 'a', long)]
    pub album: Option<String>,

    /// Automatically create albums matching each media file's folder name
    #[arg(long)]
    pub album_auto: bool,

    /// Pair matching photos (.heic, .jpg) and videos (.mov) as Live Photos
    #[arg(short = 'p', long, default_missing_value = "true", num_args = 0..=1, require_equals = true)]
    pub pair_live_photos: Option<bool>,

    /// Skip incomplete Live Photos missing their photo or video component
    #[arg(long, default_missing_value = "true", num_args = 0..=1, require_equals = true)]
    pub skip_incomplete_live_photos: Option<bool>,

    /// Update existing still photos in Google Photos into Live Photos if video found
    #[arg(long, default_missing_value = "true", num_args = 0..=1, require_equals = true)]
    pub update_existing_photos_to_live: Option<bool>,

    /// Pair Live Photos strictly by filename stem instead of Apple MakerNote metadata
    #[arg(long)]
    pub ignore_apple_metadata: bool,

    /// Delete local files from computer upon successful upload
    #[arg(short = 'd', long = "delete-from-host", alias = "delete", default_missing_value = "true", num_args = 0..=1, require_equals = true)]
    pub delete_from_host: Option<bool>,

    /// Upload all files regardless of Google Photos supported formats
    #[arg(long = "disable-unsupported-files-filter", alias = "disable-filter", default_missing_value = "true", num_args = 0..=1, require_equals = true)]
    pub disable_unsupported_files_filter: Option<bool>,

    /// Extract capture date from filename instead of file modification time
    #[arg(long = "set-date-from-filename", alias = "date-from-filename", default_missing_value = "true", num_args = 0..=1, require_equals = true)]
    pub set_date_from_filename: Option<bool>,

    /// Capture timestamp extraction source (defaults to config preference)
    #[arg(long = "timestamp-source", value_enum)]
    pub timestamp_source: Option<CliTimestampSource>,

    /// Regular expression pattern of filenames to exclude
    #[arg(short = 'e', long = "exclude-pattern", alias = "exclude")]
    pub exclude_pattern: Option<String>,

    /// Maximum upload bandwidth limit in KB/s (0 = unlimited)
    #[arg(long)]
    pub speed_limit: Option<u32>,

    /// Account email to use (overrides active selected account)
    #[arg(long)]
    pub account: Option<String>,

    /// Custom API endpoint base URL (used for mock server testing)
    #[arg(long, hide = true)]
    pub endpoint_base: Option<String>,

    /// Check files and show what would be uploaded without sending anything
    #[arg(long)]
    pub dry_run: bool,

    /// Emit machine-readable JSON summary to stdout and suppress progress bars
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug, Clone)]
pub struct WatchArgs {
    /// Directories to watch (defaults to watched folders in config if omitted)
    pub paths: Vec<PathBuf>,

    /// Recurse into subdirectories
    #[arg(short = 'r', long, default_missing_value = "true", num_args = 0..=1, require_equals = true)]
    pub recursive: Option<bool>,

    /// Number of concurrent upload threads
    #[arg(short = 't', long)]
    pub threads: Option<usize>,

    /// Use Storage Saver quality
    #[arg(short = 's', long, default_missing_value = "true", num_args = 0..=1, require_equals = true)]
    pub saver: Option<bool>,

    /// Account email to use (overrides active selected account)
    #[arg(long)]
    pub account: Option<String>,

    /// Check files and simulate backup without uploading anything
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Args, Debug)]
pub struct CredsArgs {
    #[command(subcommand)]
    pub command: CredsCommands,
}

#[derive(Subcommand, Debug)]
pub enum CredsCommands {
    /// Add account credentials (oauth_token or key-value credential pair)
    Add {
        /// OAuth token or raw credential string
        credential: String,

        /// Overwrite existing credentials for this account without prompting
        #[arg(short, long)]
        force: bool,
    },

    /// List all configured accounts
    List {
        /// Output account summary as JSON (never includes raw tokens)
        #[arg(long)]
        json: bool,
    },

    /// Set the active account
    Set {
        /// Email of account to make active
        email: String,
    },

    /// Remove an account and its credentials
    Remove {
        /// Email of account to remove
        email: String,
    },
}

#[derive(Args, Debug)]
pub struct CacheArgs {
    #[command(subcommand)]
    pub command: CacheCommands,
}

#[derive(Subcommand, Debug)]
pub enum CacheCommands {
    /// Clear all deduplication cache entries
    Clear,

    /// Show deduplication cache entry count
    Stats,
}

#[derive(Args, Debug, Clone)]
pub struct DoctorArgs {
    /// Output redacted diagnostics report as pretty JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug, Clone)]
pub struct AlbumsArgs {
    #[command(subcommand)]
    pub command: AlbumsCommands,
}

#[derive(Subcommand, Debug, Clone)]
pub enum AlbumsCommands {
    /// List tracked local albums and optionally query remote albums
    List {
        /// Account email to inspect (defaults to active selected account)
        #[arg(long)]
        account: Option<String>,

        /// Also query Google Photos for remote albums
        #[arg(long)]
        remote: bool,

        /// Output album listing as JSON
        #[arg(long)]
        json: bool,
    },

    /// Sync already-uploaded cached media from a local folder into a Google Photos album
    Sync {
        /// Local folder path to scan and sync
        folder: PathBuf,

        /// Target album name, key (AF1Qip...), or Google Photos album URL
        album: String,

        /// Recurse into subdirectories
        #[arg(short = 'r', long, default_missing_value = "true", num_args = 0..=1, require_equals = true)]
        recursive: Option<bool>,

        /// Account email to use (overrides active selected account)
        #[arg(long)]
        account: Option<String>,

        /// Output sync result as JSON
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args, Debug, Clone)]
pub struct ServiceArgs {
    #[command(subcommand)]
    pub command: ServiceCommands,
}

#[derive(Subcommand, Debug, Clone)]
pub enum ServiceCommands {
    /// Install and enable a user-level background watch service
    Install {
        /// Account email to pass to watch mode
        #[arg(long)]
        account: Option<String>,
    },

    /// Disable and remove the user-level background watch service
    Uninstall,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CredsAccountSummary {
    pub email: String,
    pub selected: bool,
    pub needs_token_binding: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CredsListOutput {
    pub selected: String,
    pub accounts: Vec<CredsAccountSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadJsonOutput {
    pub account: String,
    pub dry_run: bool,
    pub uploaded: usize,
    pub skipped: usize,
    pub failed: usize,
    pub results: Vec<FileUploadResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AlbumsListOutput {
    pub account: String,
    pub tracked: Vec<TrackedAlbum>,
    pub remote: Option<RemoteAlbumsResult>,
}

pub async fn main_entry() -> Result<()> {
    let cli = Cli::parse();

    let log_level = if cli.verbose { "debug" } else { "info" };
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(EnvFilter::new(log_level))
        .try_init();

    let config_override = cli.config.clone();
    let config_path = determine_config_path(config_override.as_deref());
    let keyring = Arc::new(KeyringStorage::new_os());
    let config_manager = Arc::new(ConfigManager::new(config_path.clone(), keyring));

    match cli.command {
        Commands::Upload(args) => handle_upload(args, config_manager, &config_path).await,
        Commands::Watch(args) => handle_watch(args, config_manager, &config_path).await,
        Commands::Creds(args) => handle_creds(args, config_manager).await,
        Commands::Cache(args) => handle_cache(args, &config_path),
        Commands::Doctor(args) => handle_doctor(args, config_manager).await,
        Commands::Albums(args) => handle_albums(args, config_manager, &config_path).await,
        Commands::Service(args) => handle_service(args, config_override.as_deref()),
    }
}

fn resolve_account_email(explicit: Option<&str>, cfg: &Config) -> Result<String> {
    if let Some(raw) = explicit {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            bail!("Account email cannot be empty.");
        }
        return Ok(trimmed.to_string());
    }
    let selected = cfg.account.selected.trim();
    if selected.is_empty() {
        bail!("No account selected. Use 'lumen-cli creds add <token>' or specify '--account <email>'.");
    }
    Ok(selected.to_string())
}

pub fn credential_needs_token_binding(auth_string: &str) -> bool {
    let pairs: HashMap<String, String> = url::form_urlencoded::parse(auth_string.as_bytes())
        .into_owned()
        .collect();
    if let Some(tb) = pairs.get("token_binding_alias") {
        if !tb.is_empty() {
            return false;
        }
    }
    pairs.get("assertion_jwt").map(|s| !s.is_empty()).unwrap_or(false)
        || pairs
            .get("check_tb_upgrade_eligible")
            .map(|s| !s.is_empty())
            .unwrap_or(false)
}

pub fn build_creds_list_output(cfg: &Config) -> CredsListOutput {
    let mut accounts: Vec<CredsAccountSummary> = Vec::new();

    for cred in &cfg.account.credentials {
        if let Some((_, email)) = url::form_urlencoded::parse(cred.as_bytes()).find(|(k, _)| k == "Email") {
            let email_str = email.into_owned();
            if !accounts
                .iter()
                .any(|a| a.email.eq_ignore_ascii_case(&email_str))
            {
                let is_selected = email_str.eq_ignore_ascii_case(&cfg.account.selected);
                accounts.push(CredsAccountSummary {
                    email: email_str,
                    selected: is_selected,
                    needs_token_binding: credential_needs_token_binding(cred),
                });
            }
        }
    }

    if !cfg.account.selected.trim().is_empty()
        && !accounts
            .iter()
            .any(|a| a.email.eq_ignore_ascii_case(&cfg.account.selected))
    {
        accounts.push(CredsAccountSummary {
            email: cfg.account.selected.clone(),
            selected: true,
            needs_token_binding: false,
        });
    }

    CredsListOutput {
        selected: cfg.account.selected.clone(),
        accounts,
    }
}

pub fn redact_diagnostics_report(mut report: DiagnosticsReport) -> DiagnosticsReport {
    report.app_version = redact_sensitive_text(&report.app_version);
    report.os = redact_sensitive_text(&report.os);
    report.arch = redact_sensitive_text(&report.arch);
    report.generated_at = redact_sensitive_text(&report.generated_at);
    for check in &mut report.checks {
        check.id = redact_sensitive_text(&check.id);
        check.name = redact_sensitive_text(&check.name);
        check.description = redact_sensitive_text(&check.description);
        check.details = redact_sensitive_text(&check.details);
    }
    report
}

pub async fn handle_upload(
    args: UploadArgs,
    config_manager: Arc<ConfigManager>,
    config_path: &Path,
) -> Result<()> {
    let cfg = config_manager.get_config();
    let json_mode = args.json;

    // Determine account
    let selected_account = resolve_account_email(args.account.as_deref(), &cfg)?;

    // Verify credential exists for account
    if let Err(e) = config_manager.get_credential_for_account(Some(&selected_account)) {
        bail!("No credentials found for account '{}': {}", selected_account, e);
    }

    if !json_mode {
        println!("Starting upload for account: {}", selected_account);
        println!("Scanning files...");
    }

    // Scan paths
    let effective_recursive = args.recursive.unwrap_or(cfg.preferences.recursive);
    let effective_disable_filter = args
        .disable_unsupported_files_filter
        .unwrap_or(cfg.preferences.disable_unsupported_files_filter);
    let effective_pair_live = args
        .pair_live_photos
        .unwrap_or(cfg.preferences.pair_live_photos);
    let effective_skip_incomplete = args
        .skip_incomplete_live_photos
        .unwrap_or(cfg.preferences.skip_incomplete_live_photos);

    let scan_opts = ScanOptions {
        recursive: effective_recursive,
        filter_unsupported_files: !effective_disable_filter,
        exclude_pattern: args
            .exclude_pattern
            .clone()
            .unwrap_or_else(|| cfg.preferences.exclude_pattern.clone()),
        ..Default::default()
    };

    let files = scan_directories_incremental(&args.paths, &scan_opts, Arc::new(AtomicBool::new(false)), |_| {})
        .map_err(|e| anyhow::anyhow!("{}", e))?;

    if files.is_empty() {
        if json_mode {
            let out = UploadJsonOutput {
                account: selected_account,
                dry_run: args.dry_run,
                uploaded: 0,
                skipped: 0,
                failed: 0,
                results: Vec::new(),
            };
            println!("{}", serde_json::to_string_pretty(&out)?);
        } else {
            println!("No media files found to upload.");
        }
        return Ok(());
    }

    if !json_mode {
        println!("Found {} candidate files.", files.len());
    }

    // Live Photo classification
    let live_opts = LivePhotoClassificationOptions {
        enabled: effective_pair_live,
        skip_incomplete: effective_skip_incomplete,
        ignore_apple_metadata: args.ignore_apple_metadata,
        default_account: selected_account.clone(),
    };

    let (work_items, preflight_warnings) = classify_upload_work(&files, &live_opts);

    for w in &preflight_warnings {
        eprintln!("Warning [{}]: {}", w.code, w.message);
    }

    if work_items.is_empty() {
        if json_mode {
            let out = UploadJsonOutput {
                account: selected_account,
                dry_run: args.dry_run,
                uploaded: 0,
                skipped: 0,
                failed: 0,
                results: Vec::new(),
            };
            println!("{}", serde_json::to_string_pretty(&out)?);
        } else {
            println!("No upload work items remaining after classification.");
        }
        return Ok(());
    }

    if !json_mode {
        println!("Queued {} items for upload.", work_items.len());
    }

    // Deduplication Hash Cache setup
    let cache_dir = config_path.parent().unwrap_or_else(|| Path::new("."));
    let db_path = determine_hash_cache_path(cache_dir);
    let hash_cache = match HashCache::open(&db_path) {
        Ok(c) => Some(c),
        Err(e) => {
            eprintln!("Notice: local hash cache unavailable ({}), proceeding without it.", e);
            None
        }
    };
    let backup_history = BackupHistory::open(&db_path).ok();

    // Album Registry setup
    let album_reg_path = determine_album_registry_path(cache_dir);
    let album_registry = AlbumRegistry::new(album_reg_path)
        .unwrap_or_else(|_| AlbumRegistry::in_memory());

    // Resolve timestamp source
    let effective_timestamp_source = if let Some(ts) = args.timestamp_source {
        ts.into()
    } else if let Some(from_filename) = args.set_date_from_filename {
        if from_filename {
            TimestampSource::FilenameOnly
        } else if cfg.preferences.timestamp_source == TimestampSource::FilenameOnly {
            TimestampSource::AutoMetadata
        } else {
            cfg.preferences.effective_timestamp_source()
        }
    } else {
        cfg.preferences.effective_timestamp_source()
    };

    // Upload options
    let threads = args.threads.unwrap_or(cfg.preferences.upload_threads);
    let speed_limit = args.speed_limit.unwrap_or(cfg.preferences.upload_speed_limit_kbps);
    let upload_opts = UploadOptions {
        threads,
        saver: args.saver.unwrap_or(cfg.preferences.saver),
        use_quota: args.use_quota.unwrap_or(cfg.preferences.use_quota),
        recursive: effective_recursive,
        force_upload: args.force_upload.unwrap_or(cfg.preferences.force_upload),
        delete_from_host: args.delete_from_host.unwrap_or(cfg.preferences.delete_from_host),
        trash_on_delete: false,
        pair_live_photos: effective_pair_live,
        skip_incomplete_live_photos: effective_skip_incomplete,
        update_existing_photos_to_live: args
            .update_existing_photos_to_live
            .unwrap_or(cfg.preferences.update_existing_photos_to_live),
        ignore_apple_metadata: args.ignore_apple_metadata,
        set_date_from_filename: args
            .set_date_from_filename
            .unwrap_or(cfg.preferences.set_date_from_filename),
        timestamp_source: Some(effective_timestamp_source),
        disable_unsupported_files_filter: effective_disable_filter,
        exclude_pattern: args.exclude_pattern.unwrap_or(cfg.preferences.exclude_pattern),
        use_local_hash_cache: cfg.preferences.use_local_hash_cache,
        upload_speed_limit_kbps: speed_limit,
        album_name: args.album.unwrap_or_default(),
        album_auto_mode: args.album_auto,
        custom_endpoint_base: args.endpoint_base,
        dry_run: args.dry_run,
        schedule_enabled: cfg.preferences.schedule_enabled,
        schedule_start_hour: cfg.preferences.schedule_start_hour,
        schedule_end_hour: cfg.preferences.schedule_end_hour,
        pause_on_battery: cfg.preferences.pause_on_battery,
    };

    // Terminal progress with indicatif (suppressed completely in --json mode)
    let progress_ui = if json_mode {
        None
    } else {
        let mp = MultiProgress::new();
        let total_bar = mp.add(ProgressBar::new(work_items.len() as u64));
        total_bar.set_style(
            ProgressStyle::default_bar()
                .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} items ({percent}%) {msg}")
                .unwrap()
                .progress_chars("#>-"),
        );
        total_bar.set_message("Uploading...");
        Some((mp, total_bar))
    };

    let cancelled = Arc::new(AtomicBool::new(false));
    let cancel_sig = cancelled.clone();
    let sig_task = tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            eprintln!("\nCancellation requested, stopping active uploads...");
            cancel_sig.store(true, Ordering::SeqCst);
        }
    });

    let engine = UploadEngine::new(config_manager, hash_cache, album_registry)
        .with_cancelled(cancelled.clone());
    let (event_tx, mut event_rx) = mpsc::channel(100);

    let total_items = work_items.len();
    let run_started_ms = now_epoch_ms();
    let cli_run_id = format!("cli-{}-{}", run_started_ms, std::process::id());
    let run_album = if args.album_auto {
        "Auto".to_string()
    } else {
        upload_opts.album_name.clone()
    };
    let hist_for_ev = backup_history.clone();
    let run_id_for_ev = cli_run_id.clone();
    let acct_for_ev = selected_account.clone();
    let album_for_ev = run_album.clone();
    let is_dry_run_cli = upload_opts.dry_run;

    let mp_handle = tokio::spawn(async move {
        let mut thread_bars: HashMap<usize, ProgressBar> = HashMap::new();

        while let Some(event) = event_rx.recv().await {
            match event {
                UploadEvent::BatchStart { total_items, total_bytes } => {
                    if let Some(ref hist) = hist_for_ev {
                        let _ = hist.start_run(&NewBackupRun {
                            id: run_id_for_ev.clone(),
                            account_email: acct_for_ev.clone(),
                            album_name: album_for_ev.clone(),
                            source: "cli".to_string(),
                            status: if is_dry_run_cli { "DRY_RUN" } else { "RUNNING" }.to_string(),
                            total_count: total_items,
                            total_bytes: total_bytes.max(0) as u64,
                            started_at_ms: run_started_ms,
                        });
                    }
                }
                UploadEvent::ThreadProgress(st) => {
                    if let Some((ref mp, _)) = progress_ui {
                        let bar = thread_bars.entry(st.worker_id).or_insert_with(|| {
                            let b = mp.add(ProgressBar::new(100));
                            b.set_style(
                                ProgressStyle::default_bar()
                                    .template("  Thread {prefix}: [{bar:20.yellow/dim}] {msg}")
                                    .unwrap()
                                    .progress_chars("=> "),
                            );
                            b.set_prefix(format!("{}", st.worker_id));
                            b
                        });

                        if st.bytes_total > 0 {
                            let pct = (st.bytes_uploaded * 100) / st.bytes_total;
                            bar.set_position(pct as u64);
                        }
                        bar.set_message(format!("{}: {}", st.status, st.file_name));
                    }
                }
                UploadEvent::FileCompleted(res) => {
                    if let Some(ref hist) = hist_for_ev {
                        let status = if res.is_error {
                            "FAILED"
                        } else if res.skipped {
                            "SKIPPED"
                        } else {
                            "UPLOADED"
                        };
                        let file_name = res
                            .path
                            .file_name()
                            .map(|f| f.to_string_lossy().to_string())
                            .unwrap_or_default();
                        let _ = hist.record_item(&NewBackupItem {
                            run_id: run_id_for_ev.clone(),
                            account_email: if res.account_email.is_empty() {
                                acct_for_ev.clone()
                            } else {
                                res.account_email.clone()
                            },
                            file_path: res.path.to_string_lossy().to_string(),
                            file_name,
                            status: status.to_string(),
                            media_key: res.media_key.clone(),
                            error_message: res.error_message.clone(),
                            skip_reason: res.skip_reason.clone(),
                            album_name: album_for_ev.clone(),
                            size_bytes: res.size_bytes.max(0) as u64,
                            duration_ms: res.duration_ms.max(0) as u64,
                            timestamp_ms: now_epoch_ms(),
                        });
                    }
                    if let Some((_, ref total_bar)) = progress_ui {
                        total_bar.inc(1);
                    }
                }
                UploadEvent::AccountBlocked { email, reason, .. } => {
                    if let Some((_, ref total_bar)) = progress_ui {
                        total_bar.set_message(format!("Account {} BLOCKED ({})", email, reason));
                    }
                }
                UploadEvent::BatchComplete { .. } => {
                    break;
                }
                _ => {}
            }
        }

        for (_, b) in thread_bars {
            b.finish_and_clear();
        }
        if let Some((_, total_bar)) = progress_ui {
            total_bar.finish_with_message("Batch complete");
        }
    });

    let results = engine.run_upload(work_items, upload_opts, event_tx).await
        .map_err(|e| anyhow::anyhow!("{}", e))?;

    sig_task.abort();
    let _ = mp_handle.await;

    // Count & optionally print summary
    let mut uploaded = 0;
    let mut skipped = 0;
    let mut failed = 0;
    let mut total_bytes_done: u64 = 0;

    for r in &results {
        total_bytes_done = total_bytes_done.saturating_add(r.size_bytes.max(0) as u64);
        if r.is_error {
            failed += 1;
            if !json_mode {
                eprintln!("FAILED: {} - {}", r.path.display(), r.error_message);
            }
        } else if r.skipped {
            skipped += 1;
            if !json_mode {
                println!("SKIPPED [{}]: {}", r.skip_code, r.path.display());
            }
        } else {
            uploaded += 1;
            if !json_mode {
                println!("UPLOADED: {} (key: {})", r.path.display(), r.media_key);
            }
        }
    }

    if let Some(ref hist) = backup_history {
        let finished_ms = now_epoch_ms();
        let status = if is_dry_run_cli {
            "DRY_RUN"
        } else if cancelled.load(Ordering::Relaxed) {
            "CANCELLED"
        } else if failed == 0 {
            "COMPLETED"
        } else if uploaded == 0 && skipped == 0 && failed > 0 {
            "FAILED"
        } else {
            "PARTIAL"
        };
        let _ = hist.finish_run(&FinishBackupRun {
            id: cli_run_id,
            status: status.to_string(),
            uploaded_count: uploaded,
            skipped_count: skipped,
            failed_count: failed,
            total_bytes: total_bytes_done,
            duration_ms: finished_ms.saturating_sub(run_started_ms).max(0) as u64,
            finished_at_ms: finished_ms,
        });
    }

    if json_mode {
        let out = UploadJsonOutput {
            account: selected_account,
            dry_run: args.dry_run,
            uploaded,
            skipped,
            failed,
            results,
        };
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        println!("\n=========================================");
        println!("Upload Summary");
        println!("Total Items: {}", total_items);
        println!("Uploaded:    {}", uploaded);
        println!("Skipped:     {}", skipped);
        println!("Failed:      {}", failed);
        println!("=========================================");
    }

    if cancelled.load(Ordering::Relaxed) {
        bail!("Upload cancelled by user.");
    }
    if failed > 0 {
        bail!("{} upload(s) failed.", failed);
    }

    Ok(())
}

pub async fn handle_creds(args: CredsArgs, config_manager: Arc<ConfigManager>) -> Result<()> {
    match args.command {
        CredsCommands::Add { credential, force } => {
            let cred_input = if credential.trim() == "-" {
                use std::io::Read;
                let mut buf = String::new();
                std::io::stdin().read_to_string(&mut buf).context("Failed to read credential from standard input")?;
                buf
            } else {
                credential
            };
            let cred_str = cred_input.trim();
            if cred_str.is_empty() {
                bail!("Credential string cannot be empty.");
            }

            let prefs = config_manager.get_preferences();
            let proxy = (!prefs.proxy.trim().is_empty()).then_some(prefs.proxy.as_str());

            let (email, full_credential) = if looks_like_auth_string(cred_str) {
                let params: HashMap<String, String> = url::form_urlencoded::parse(cred_str.as_bytes())
                    .into_owned()
                    .collect();
                let email = params.get("Email").map(|s| s.trim()).unwrap_or("");
                let token = params.get("Token").map(|s| s.trim()).unwrap_or("");
                if email.is_empty() || email.eq_ignore_ascii_case("unknown@example.com") {
                    bail!("Invalid credential: Valid Google account Email is required in the auth string.");
                }
                if token.is_empty() {
                    bail!("Invalid credential: Token is required in the auth string.");
                }
                (email.to_string(), cred_str.to_string())
            } else {
                let clean_token = normalize_oauth_token(cred_str)
                    .map_err(|e| anyhow::anyhow!("Invalid oauth token: {}", e))?;

                let client = create_http_client(proxy)
                    .map_err(|e| anyhow::anyhow!("Failed to initialize HTTP client: {}", e))?;
                let android_id = generate_android_id();
                let exchange = exchange_embedded_setup_token(
                    &client,
                    EMBEDDED_SETUP_AUTH_ENDPOINT,
                    &clean_token,
                    &android_id,
                )
                .await
                .map_err(|e| anyhow::anyhow!("Token exchange failed: {}. Could not retrieve verified email.", e))?;

                if exchange.email.is_empty() || exchange.email.eq_ignore_ascii_case("unknown@example.com") {
                    bail!("Token exchange returned invalid or empty email.");
                }

                let cred = build_google_photos_credential(&exchange.email, &exchange.master_token, &android_id);
                (exchange.email, cred)
            };

            let custom_endpoint = std::env::var("LUMEN_API_ENDPOINT")
                .ok()
                .filter(|s| !s.trim().is_empty());
            lumen_core::api::validate_google_photos_credential(
                &full_credential,
                proxy,
                custom_endpoint.as_deref(),
            )
            .await
            .map_err(|e| {
                anyhow::anyhow!(
                    "Google Photos authorization (Stage 2) failed for {}: {}",
                    email,
                    e
                )
            })?;

            let in_config = {
                let cfg = config_manager.get_config();
                cfg.account.credentials.iter().any(|cred| {
                    url::form_urlencoded::parse(cred.as_bytes()).find(|(k, _)| k == "Email").is_some_and(|(_, e)| e.eq_ignore_ascii_case(&email))
                }) || cfg.account.selected.trim().eq_ignore_ascii_case(&email)
            };            

            let exists = in_config || config_manager.get_credential_for_account(Some(&email)).is_ok();

            if exists && !force && !confirm_overwrite(&email)? {
                bail!("Aborted: credential for {email} was not overwritten.");
            }

            let save_status = config_manager.save_credential(&email, &full_credential)
                .map_err(|e| anyhow::anyhow!("Failed to save credential: {}", e))?;

            if !save_status.keyring_saved {
                println!("Warning: OS keyring unavailable; saving credentials directly to configuration file with mode 0600 permissions.");
            }

            println!("Successfully added credentials for account: {}", email);
            println!("Active account set to: {}", email);
        }
        CredsCommands::List { json } => {
            let cfg = config_manager.get_config();
            let output = build_creds_list_output(&cfg);

            if json {
                println!("{}", serde_json::to_string_pretty(&output)?);
                return Ok(());
            }

            if output.accounts.is_empty() {
                println!("No accounts configured. Use 'lumen-cli creds add <token>' to add one.");
                return Ok(());
            }

            println!("Configured Accounts ({}):", output.accounts.len());
            for acct in &output.accounts {
                let marker = if acct.selected { "* (active)" } else { "  " };
                if acct.needs_token_binding {
                    println!("{} {} [needs token binding]", marker, acct.email);
                } else {
                    println!("{} {}", marker, acct.email);
                }
            }
        }
        CredsCommands::Set { email } => {
            let trimmed = email.trim();
            if trimmed.is_empty() {
                bail!("Account email cannot be empty.");
            }
            let cfg = config_manager.get_config();
            let mut matched_email: Option<String> = None;
            for cred in &cfg.account.credentials {
                if let Some((_, stored)) = url::form_urlencoded::parse(cred.as_bytes()).find(|(k, _)| k == "Email") {
                    if stored.eq_ignore_ascii_case(trimmed) {
                        matched_email = Some(stored.into_owned());
                        break;
                    }
                }
            }
            if matched_email.is_none() && config_manager.get_credential_for_account(Some(trimmed)).is_ok() {
                matched_email = Some(trimmed.to_string());
            }
            let canonical = matched_email.ok_or_else(|| {
                anyhow::anyhow!(
                    "Account '{}' is not configured. Use 'lumen-cli creds list' to see available accounts.",
                    trimmed
                )
            })?;
            config_manager.update(|c| c.account.selected = canonical.clone())
                .map_err(|e| anyhow::anyhow!("Failed to set active account: {}", e))?;
            println!("Active account set to: {}", canonical);
        }
        CredsCommands::Remove { email } => {
            let trimmed = email.trim();
            let removed = config_manager.remove_credential_if_present(trimmed)
                .map_err(|e| anyhow::anyhow!("Failed to remove account: {}", e))?;
            if removed {
                println!("Successfully removed account: {}", trimmed);
            } else {
                bail!("Account '{}' is not configured. Use 'lumen-cli creds list' to see available accounts.", trimmed);
            }
        }
    }
    Ok(())
}

pub fn handle_cache(args: CacheArgs, config_path: &Path) -> Result<()> {
    let cache_dir = config_path.parent().unwrap_or_else(|| Path::new("."));
    let db_path = determine_hash_cache_path(cache_dir);

    let hash_cache = HashCache::open(&db_path)
        .context("Failed to open hash cache database")?;

    match args.command {
        CacheCommands::Clear => {
            hash_cache.clear(None).context("Failed to clear hash cache")?;
            println!("Deduplication hash cache cleared successfully.");
        }
        CacheCommands::Stats => {
            let total = hash_cache.count(None).unwrap_or(0);
            println!("Hash Cache Statistics:");
            println!("Database path: {}", db_path.display());
            println!("Total entries: {}", total);
        }
    }
    Ok(())
}

pub async fn handle_doctor(
    args: DoctorArgs,
    config_manager: Arc<ConfigManager>,
) -> Result<()> {
    let opts = DiagnosticsOptions::new(config_manager, CLI_VERSION);
    let report = run_diagnostics(&opts).await;

    if args.json {
        let redacted = redact_diagnostics_report(report);
        let json = serde_json::to_string_pretty(&redacted)
            .context("Failed to serialize diagnostics report to JSON")?;
        println!("{}", json);
    } else {
        print!("{}", format_diagnostics_report(&report));
    }

    Ok(())
}

fn find_matching_watched_folder_config<'a>(
    folder: &Path,
    configs: &'a [WatchedFolderConfig],
    account: &str,
) -> Option<&'a WatchedFolderConfig> {
    let norm_target = canonicalize_lossy(folder);
    let mut best: Option<(u8, &'a WatchedFolderConfig)> = None;

    for c in configs {
        let norm_cfg = canonicalize_lossy(Path::new(&c.path));
        if !paths_equal(&norm_cfg, &norm_target) {
            continue;
        }
        let mut score: u8 = 1;
        if c.enabled {
            score += 2;
        }
        if !c.account_email.is_empty() && c.account_email.eq_ignore_ascii_case(account) {
            score += 4;
        }
        if best.map(|(s, _)| score > s).unwrap_or(true) {
            best = Some((score, c));
        }
    }

    best.map(|(_, c)| c)
}

pub async fn handle_albums(
    args: AlbumsArgs,
    config_manager: Arc<ConfigManager>,
    config_path: &Path,
) -> Result<()> {
    let cfg = config_manager.get_config();
    let cache_dir = config_path.parent().unwrap_or_else(|| Path::new("."));
    let album_reg_path = determine_album_registry_path(cache_dir);

    match args.command {
        AlbumsCommands::List {
            account,
            remote,
            json,
        } => {
            let target_account = resolve_account_email(account.as_deref(), &cfg)?;
            let registry = AlbumRegistry::new(album_reg_path)
                .map_err(|e| anyhow::anyhow!("Failed to load album registry: {}", e))?;
            let tracked = registry.list_tracked(Some(&target_account));

            let remote_result = if remote {
                let cred = config_manager
                    .get_credential_for_account(Some(&target_account))
                    .map_err(|e| {
                        anyhow::anyhow!("No credentials found for account '{}': {}", target_account, e)
                    })?;
                let custom_endpoint = std::env::var("LUMEN_API_ENDPOINT")
                    .ok()
                    .filter(|s| !s.trim().is_empty());
                let api_opts = ApiOptions {
                    account: target_account.clone(),
                    proxy: cfg.preferences.proxy.clone(),
                    saver: cfg.preferences.saver,
                    use_quota: cfg.preferences.use_quota,
                    speed_limit_kbps: cfg.preferences.upload_speed_limit_kbps,
                    custom_endpoint_base: custom_endpoint,
                };
                let mut api = Api::new(api_opts, &cred).map_err(|e| anyhow::anyhow!("{}", e))?;
                api.set_token_manager(TokenManager::new(&target_account));
                Some(
                    api.list_albums()
                        .await
                        .map_err(|e| anyhow::anyhow!("Failed to list remote albums: {}", e))?,
                )
            } else {
                None
            };

            if json {
                let out = AlbumsListOutput {
                    account: target_account,
                    tracked,
                    remote: remote_result,
                };
                println!("{}", serde_json::to_string_pretty(&out)?);
                return Ok(());
            }

            println!("Tracked Albums for {} ({}):", target_account, tracked.len());
            if tracked.is_empty() {
                println!("  (none)");
            } else {
                for a in &tracked {
                    if a.missing_on_remote {
                        println!("  - {} ({}) [MISSING ON REMOTE]", a.name, a.album_key);
                    } else {
                        println!("  - {} ({})", a.name, a.album_key);
                    }
                }
            }

            if let Some(rem) = remote_result {
                println!("\nRemote Albums:");
                if rem.scope_limited {
                    println!(
                        "  Scope limited: {}",
                        rem.message.as_deref().unwrap_or(
                            "Remote album listing is not permitted by the current token scope."
                        )
                    );
                } else if rem.albums.is_empty() {
                    println!("  (none)");
                } else {
                    for a in &rem.albums {
                        match a.media_items_count {
                            Some(cnt) => println!("  - {} ({}) [{} items]", a.title, a.id, cnt),
                            None => println!("  - {} ({})", a.title, a.id),
                        }
                    }
                    if let Some(msg) = rem.message {
                        println!("  Note: {}", msg);
                    }
                }
            }
        }
        AlbumsCommands::Sync {
            folder,
            album,
            recursive,
            account,
            json,
        } => {
            let album_trimmed = album.trim();
            if album_trimmed.is_empty() {
                bail!("Album name, key, or link cannot be empty.");
            }
            let target_account = resolve_account_email(account.as_deref(), &cfg)?;
            let cred = config_manager
                .get_credential_for_account(Some(&target_account))
                .map_err(|e| {
                    anyhow::anyhow!("No credentials found for account '{}': {}", target_account, e)
                })?;

            let db_path = determine_hash_cache_path(cache_dir);
            let hash_cache =
                HashCache::open(&db_path).context("Local hash cache is unavailable")?;
            let registry = AlbumRegistry::new(album_reg_path)
                .map_err(|e| anyhow::anyhow!("Failed to load album registry: {}", e))?;

            let matched_folder_cfg = find_matching_watched_folder_config(
                &folder,
                &cfg.preferences.watched_folder_configs,
                &target_account,
            );
            let effective_recursive = recursive.unwrap_or_else(|| {
                matched_folder_cfg
                    .map(|c| c.include_subfolders)
                    .unwrap_or(cfg.preferences.recursive)
            });
            let filter_unsupported = !cfg.preferences.disable_unsupported_files_filter;
            let exclude_pattern = cfg.preferences.exclude_pattern.clone();
            let folder_rules = matched_folder_cfg
                .map(FolderFilterRules::from)
                .filter(|r| *r != FolderFilterRules::default());

            let custom_endpoint = std::env::var("LUMEN_API_ENDPOINT")
                .ok()
                .filter(|s| !s.trim().is_empty());
            let api_opts = ApiOptions {
                account: target_account.clone(),
                proxy: cfg.preferences.proxy.clone(),
                saver: cfg.preferences.saver,
                use_quota: cfg.preferences.use_quota,
                speed_limit_kbps: cfg.preferences.upload_speed_limit_kbps,
                custom_endpoint_base: custom_endpoint,
            };
            let mut api = Api::new(api_opts, &cred).map_err(|e| anyhow::anyhow!("{}", e))?;
            api.set_token_manager(TokenManager::new(&target_account));
            let api_arc = Arc::new(api);

            let cancel = Arc::new(AtomicBool::new(false));
            let cancel_sig = cancel.clone();
            let sig_task = tokio::spawn(async move {
                if tokio::signal::ctrl_c().await.is_ok() {
                    eprintln!("\nCancellation requested, stopping album sync...");
                    cancel_sig.store(true, Ordering::SeqCst);
                }
            });

            let progress_bar = if json {
                None
            } else {
                let pb = ProgressBar::new_spinner();
                pb.set_style(
                    ProgressStyle::default_spinner()
                        .template("{spinner:.green} [{elapsed_precise}] {msg}")
                        .unwrap(),
                );
                pb.set_message(format!("Scanning {}...", folder.display()));
                Some(pb)
            };

            let res: AlbumSyncResult = if let Some(rules) = folder_rules {
                let folder_str = folder.to_string_lossy().to_string();
                let meta = std::fs::symlink_metadata(&folder)
                    .with_context(|| format!("Failed to inspect '{}'", folder.display()))?;
                if !meta.is_dir() || meta.file_type().is_symlink() {
                    sig_task.abort();
                    if let Some(pb) = progress_bar {
                        pb.finish_and_clear();
                    }
                    bail!("'{}' is not an accessible directory", folder.display());
                }

                let scan_opts = ScanOptions {
                    recursive: effective_recursive,
                    filter_unsupported_files: filter_unsupported,
                    exclude_pattern,
                    folder_rules: Some(rules),
                    ..Default::default()
                };
                let folder_owned = folder.clone();
                let scan_cancel = cancel.clone();
                let files = tokio::task::spawn_blocking(move || {
                    scan_media_files(&folder_owned, &scan_opts, scan_cancel)
                })
                .await
                .map_err(|e| anyhow::anyhow!("{}", e))?
                .map_err(|e| anyhow::anyhow!("{}", e))?;

                sync_files_to_album(
                    api_arc,
                    &registry,
                    &hash_cache,
                    &target_account,
                    &folder_str,
                    &files,
                    album_trimmed,
                    &cancel,
                    |p| {
                        if let Some(ref pb) = progress_bar {
                            pb.set_message(format!(
                                "{}: {}/{} scanned, {} matched, {} attached",
                                p.phase,
                                p.scanned_files,
                                p.total_files,
                                p.matched_cached,
                                p.attached_count
                            ));
                            pb.tick();
                        }
                    },
                )
                .await
                .map_err(|e| anyhow::anyhow!("{}", e))?
            } else {
                sync_folder_to_album(
                    api_arc,
                    &registry,
                    &hash_cache,
                    &target_account,
                    &folder,
                    album_trimmed,
                    effective_recursive,
                    filter_unsupported,
                    &exclude_pattern,
                    &cancel,
                    |p| {
                        if let Some(ref pb) = progress_bar {
                            pb.set_message(format!(
                                "{}: {}/{} scanned, {} matched, {} attached",
                                p.phase,
                                p.scanned_files,
                                p.total_files,
                                p.matched_cached,
                                p.attached_count
                            ));
                            pb.tick();
                        }
                    },
                )
                .await
                .map_err(|e| anyhow::anyhow!("{}", e))?
            };

            sig_task.abort();
            if let Some(pb) = progress_bar {
                pb.finish_and_clear();
            }

            if json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!("Album Sync Summary ({}):", target_account);
                println!("  Folder:               {}", res.folder_path);
                println!("  Album:                {}", res.album_name);
                if !res.resolved_album_key.is_empty() {
                    println!("  Resolved Album Key:   {}", res.resolved_album_key);
                }
                println!("  Total Scanned:        {}", res.total_scanned);
                println!("  Matched (Cached):     {}", res.matched_cached);
                println!("  Unmatched (Not Up):   {}", res.unmatched_not_uploaded);
                println!("  Attached Count:       {}", res.attached_count);
                if res.missing_on_remote {
                    eprintln!(
                        "Warning: Target album was not found on Google Photos (HTTP 404) and was marked missing locally."
                    );
                }
            }

            if res.cancelled {
                bail!("Album sync cancelled.");
            }
        }
    }

    Ok(())
}

pub fn handle_service(args: ServiceArgs, config_override: Option<&Path>) -> Result<()> {
    match args.command {
        ServiceCommands::Install { account } => {
            crate::service::handle_service_install(config_override, account.as_deref())
        }
        ServiceCommands::Uninstall => crate::service::handle_service_uninstall(),
    }
}

fn canonicalize_lossy(path: &Path) -> PathBuf {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| {
        if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
            if let Ok(cp) = std::fs::canonicalize(parent) {
                return cp.join(name);
            }
        }
        path.to_path_buf()
    });
    PathBuf::from(lumen_core::config::strip_windows_verbatim_prefix(
        &resolved.to_string_lossy(),
    ))
}

fn watched_folder_matches_file(
    file: &Path,
    folder_path: &Path,
    include_subfolders: bool,
) -> bool {
    let norm_file = canonicalize_lossy(file);
    let norm_folder = canonicalize_lossy(folder_path);

    let file_cmp = if include_subfolders {
        norm_file.as_path()
    } else {
        match norm_file.parent() {
            Some(p) => p,
            None => return false,
        }
    };

    if include_subfolders {
        lumen_core::config::path_starts_with(file_cmp, &norm_folder)
    } else {
        lumen_core::config::paths_equal(file_cmp, &norm_folder)
    }
}

pub async fn handle_watch(
    args: WatchArgs,
    config_manager: Arc<ConfigManager>,
    config_path: &Path,
) -> Result<()> {
    let cfg = config_manager.get_config();

    let selected_account = resolve_account_email(args.account.as_deref(), &cfg)?;

    if let Err(e) = config_manager.get_credential_for_account(Some(&selected_account)) {
        bail!("No credentials found for account '{}': {}", selected_account, e);
    }

    let mut folders_with_rules: HashMap<PathBuf, (bool, FolderFilterRules)> = HashMap::new();
    if !args.paths.is_empty() {
        for p in &args.paths {
            folders_with_rules.insert(
                p.clone(),
                (args.recursive.unwrap_or(true), FolderFilterRules::default()),
            );
        }
    } else if cfg.preferences.watch_folders_enabled && !cfg.preferences.watched_folder_configs.is_empty() {
        for c in &cfg.preferences.watched_folder_configs {
            if c.enabled {
                folders_with_rules.insert(
                    PathBuf::from(&c.path),
                    (c.include_subfolders, FolderFilterRules::from(c)),
                );
            }
        }
    } else if !cfg.preferences.watched_folders.is_empty() {
        for p in &cfg.preferences.watched_folders {
            folders_with_rules.insert(PathBuf::from(p), (true, FolderFilterRules::default()));
        }
    } else {
        bail!("No directories to watch. Provide paths as arguments or configure watched folders.");
    }

    if folders_with_rules.is_empty() {
        bail!("No enabled watched folders found. Enable a folder in configuration or pass paths as arguments.");
    }

    println!("Lumen Watch Mode active for account: {}", selected_account);
    for (dir, (rec, _)) in &folders_with_rules {
        println!("  Watching: {} (recursive: {})", dir.display(), rec);
    }
    if args.dry_run {
        println!("  Mode: DRY RUN (files will only be checked, not uploaded)");
    }
    println!("Press Ctrl+C to stop.\n");

    let cache_dir = config_path.parent().unwrap_or_else(|| Path::new("."));
    let db_path = determine_hash_cache_path(cache_dir);
    let hash_cache = HashCache::open(&db_path).ok();
    let album_reg_path = determine_album_registry_path(cache_dir);
    let album_registry = AlbumRegistry::new(album_reg_path).unwrap_or_else(|_| AlbumRegistry::in_memory());

    let (file_tx, mut file_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<PathBuf>>();

    let mut fw = lumen_core::watcher::FolderWatcher::new(std::time::Duration::from_millis(2000));
    fw.set_filter_options(
        !cfg.preferences.disable_unsupported_files_filter,
        cfg.preferences.exclude_pattern.clone(),
    );
    fw.set_folders_with_rules(folders_with_rules)
        .map_err(|e| anyhow::anyhow!("{}", e))?;
    fw.start(move |ready_files| {
        let _ = file_tx.send(ready_files);
    }).map_err(|e| anyhow::anyhow!("Watcher error: {}", e))?;

    let is_running = Arc::new(AtomicBool::new(true));
    let cancelled = Arc::new(AtomicBool::new(false));
    let stop_notify = Arc::new(tokio::sync::Notify::new());
    let r_sig = is_running.clone();
    let c_sig = cancelled.clone();
    let n_sig = stop_notify.clone();
    let sig_task = tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        println!("\nShutdown signal received. Exiting watch mode...");
        r_sig.store(false, Ordering::SeqCst);
        c_sig.store(true, Ordering::SeqCst);
        n_sig.notify_waiters();
    });

    while is_running.load(Ordering::Relaxed) {
        tokio::select! {
            _ = stop_notify.notified() => break,
            recv = file_rx.recv() => {
                let Some(ready_files) = recv else { break; };
                if ready_files.is_empty() {
                    continue;
                }
                println!("[watch] Detected {} new or modified file(s).", ready_files.len());

                let mut grouped_batches: HashMap<(String, String, bool, bool), Vec<PathBuf>> = HashMap::new();
                if args.paths.is_empty() {
                    let mut folder_cfgs = cfg.preferences.watched_folder_configs.clone();
                    folder_cfgs.sort_by_key(|c| std::cmp::Reverse(canonicalize_lossy(Path::new(&c.path)).components().count()));
                    for file in &ready_files {
                        let matched = if cfg.preferences.watch_folders_enabled && !folder_cfgs.is_empty() {
                            folder_cfgs
                                .iter()
                                .find(|c| c.enabled && watched_folder_matches_file(file, Path::new(&c.path), c.include_subfolders))
                        } else {
                            None
                        };
                        if matched.is_none() {
                            if let Some((legacy_dir, rec)) = cfg.preferences.watched_folders.iter().find_map(|p| {
                                let d = Path::new(p);
                                watched_folder_matches_file(file, d, true).then_some((d, true))
                            }) {
                                let _ = (legacy_dir, rec);
                                grouped_batches
                                    .entry((selected_account.clone(), String::new(), false, false))
                                    .or_default()
                                    .push(file.clone());
                            }
                            continue;
                        }
                        let target_account = if args.account.is_some() {
                            selected_account.clone()
                        } else if let Some(fc) = matched.filter(|fc| !fc.account_email.is_empty()) {
                            fc.account_email.clone()
                        } else {
                            selected_account.clone()
                        };
                        let (album_name, album_auto_mode) = match matched {
                            Some(fc) if fc.album_mode == "auto" => (String::new(), true),
                            Some(fc) if fc.album_mode == "custom" && !fc.album_name_or_key.is_empty() => {
                                (fc.album_name_or_key.clone(), false)
                            }
                            _ => (String::new(), false),
                        };
                        let trash_after_backup = !args.dry_run
                            && matched.map(|fc| fc.delete_after_backup).unwrap_or(false);
                        grouped_batches
                            .entry((target_account, album_name, album_auto_mode, trash_after_backup))
                            .or_default()
                            .push(file.clone());
                    }
                } else {
                    grouped_batches.insert((selected_account.clone(), String::new(), false, false), ready_files);
                }

                for ((batch_account, batch_album, batch_album_auto, batch_trash_after_backup), batch_files) in grouped_batches {
                    if cancelled.load(Ordering::Relaxed) {
                        break;
                    }
                    let live_opts = LivePhotoClassificationOptions {
                        enabled: cfg.preferences.pair_live_photos,
                        skip_incomplete: cfg.preferences.skip_incomplete_live_photos,
                        ignore_apple_metadata: false,
                        default_account: batch_account,
                    };
                    let (work_items, _) = classify_upload_work(&batch_files, &live_opts);

                    let threads = args.threads.unwrap_or(cfg.preferences.upload_threads);
                    let upload_opts = UploadOptions {
                        threads,
                        saver: args.saver.unwrap_or(cfg.preferences.saver),
                        use_quota: cfg.preferences.use_quota,
                        recursive: args.recursive.unwrap_or(cfg.preferences.recursive),
                        force_upload: cfg.preferences.force_upload,
                        delete_from_host: batch_trash_after_backup,
                        trash_on_delete: batch_trash_after_backup,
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
                        album_name: batch_album,
                        album_auto_mode: batch_album_auto,
                        custom_endpoint_base: None,
                        dry_run: args.dry_run,
                        schedule_enabled: cfg.preferences.schedule_enabled,
                        schedule_start_hour: cfg.preferences.schedule_start_hour,
                        schedule_end_hour: cfg.preferences.schedule_end_hour,
                        pause_on_battery: cfg.preferences.pause_on_battery,
                    };

                    let engine = UploadEngine::new(config_manager.clone(), hash_cache.clone(), album_registry.clone())
                        .with_cancelled(cancelled.clone());
                    let (event_tx, mut event_rx) = mpsc::channel(100);

                    let ev_task = tokio::spawn(async move {
                        while let Some(ev) = event_rx.recv().await {
                            match ev {
                                UploadEvent::FileCompleted(res) => {
                                    if res.skipped {
                                        println!("  [skip] {} ({})", res.path.display(), res.skip_reason);
                                    } else if res.is_error {
                                        eprintln!("  [error] {}: {}", res.path.display(), res.error_message);
                                    } else if res.skip_code == "dry-run" {
                                        println!("  [dry-run] {} (would back up)", res.path.display());
                                    } else {
                                        println!("  [done] {}", res.path.display());
                                    }
                                }
                                UploadEvent::BatchComplete { uploaded, skipped, failed } => {
                                    println!("[watch] Batch finished: {} backed up, {} skipped, {} failed.", uploaded, skipped, failed);
                                }
                                _ => {}
                            }
                        }
                    });

                    if let Err(e) = engine.run_upload(work_items, upload_opts, event_tx).await {
                        eprintln!("[watch] Upload error: {}", e);
                    }
                    let _ = ev_task.await;
                }
            }
        }
    }

    sig_task.abort();
    fw.stop();
    Ok(())
}

fn confirm_overwrite(email: &str) -> Result<bool> {
    use std::io::{BufRead, BufReader, IsTerminal, Write};

    let prompt = format!("\nCredential for {email} already exists. Overwrite? [y/N]: ");

    #[cfg(unix)]
    if let Ok(mut tty) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
    {
        write!(tty, "{prompt}")?;
        tty.flush()?;

        let mut input = String::new();
        BufReader::new(tty).read_line(&mut input)?;
        return Ok(matches!(
            input.trim().to_ascii_lowercase().as_str(),
            "y" | "yes"
        ));
    }

    // Fallback for Windows or headless environments without /dev/tty
    if !std::io::stdin().is_terminal() {
        anyhow::bail!(
            "Credential for {email} already exists. Re-run with --force in non-interactive mode."
        );
    }

    eprint!("{prompt}");
    std::io::stderr().flush()?;

    let mut input = String::new();
    std::io::stdin().read_line(&mut input)?;
    Ok(matches!(
        input.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cli_parsing_upload_flags() {
        let args = vec![
            "lumen-cli",
            "upload",
            "/photos",
            "-r",
            "-s",
            "-t",
            "4",
            "-a",
            "Vacation 2026",
            "--speed-limit",
            "1024",
        ];
        let cli = Cli::try_parse_from(args).unwrap();
        match cli.command {
            Commands::Upload(u) => {
                assert_eq!(u.paths, vec![PathBuf::from("/photos")]);
                assert_eq!(u.recursive, Some(true));
                assert_eq!(u.saver, Some(true));
                assert_eq!(u.threads, Some(4));
                assert_eq!(u.album.as_deref(), Some("Vacation 2026"));
                assert_eq!(u.speed_limit, Some(1024));
            }
            _ => panic!("expected Upload command"),
        }
    }

    #[test]
    fn test_cli_parsing_upload_flags_aliases() {
        let args = vec![
            "lumen-cli",
            "upload",
            "/photos",
            "-f",
            "-d",
            "-e",
            "@eaDir",
            "--disable-filter",
            "--date-from-filename",
        ];
        let cli = Cli::try_parse_from(args).unwrap();
        match cli.command {
            Commands::Upload(u) => {
                assert_eq!(u.force_upload, Some(true));
                assert_eq!(u.delete_from_host, Some(true));
                assert_eq!(u.exclude_pattern.as_deref(), Some("@eaDir"));
                assert_eq!(u.disable_unsupported_files_filter, Some(true));
                assert_eq!(u.set_date_from_filename, Some(true));
            }
            _ => panic!("expected Upload command"),
        }
    }

    #[test]
    fn test_cli_parsing_creds_commands() {
        let args = vec!["lumen-cli", "creds", "list"];
        let cli = Cli::try_parse_from(args).unwrap();
        match cli.command {
            Commands::Creds(c) => match c.command {
                CredsCommands::List { json } => assert!(!json),
                _ => panic!("expected List"),
            },
            _ => panic!("expected Creds command"),
        }

        let json_cli = Cli::try_parse_from(["lumen-cli", "creds", "list", "--json"]).unwrap();
        match json_cli.command {
            Commands::Creds(c) => match c.command {
                CredsCommands::List { json } => assert!(json),
                _ => panic!("expected List"),
            },
            _ => panic!("expected Creds command"),
        }
    }

    #[tokio::test]
    async fn test_creds_add_rejects_unknown_email_or_invalid_auth_string() {
        let temp = tempfile::tempdir().unwrap();
        let cfg_path = temp.path().join("lumen.config");
        let cfg_mgr = Arc::new(ConfigManager::new_with_mock_keyring(cfg_path));

        // Test with unknown@example.com
        let args = CredsArgs {
            command: CredsCommands::Add {
                credential: "Email=unknown@example.com&Token=dummy123".to_string(),
                force: true,
            },
        };
        let res = handle_creds(args, cfg_mgr.clone()).await;
        assert!(res.is_err(), "Must reject unknown@example.com");
        let err = res.unwrap_err().to_string();
        assert!(err.contains("Valid Google account Email is required"));

        // Verify config never saved unknown@example.com
        assert_ne!(cfg_mgr.get_config().account.selected, "unknown@example.com");

        // Test with missing Email in auth string
        let args_no_email = CredsArgs {
            command: CredsCommands::Add {
                credential: "Token=dummy123".to_string(),
                force: true,
            },
        };
        let res_no_email = handle_creds(args_no_email, cfg_mgr.clone()).await;
        assert!(res_no_email.is_err(), "Must reject auth string without email");
    }

    #[tokio::test]
    async fn test_creds_add_fails_with_clear_error_on_invalid_oauth_token() {
        let temp = tempfile::tempdir().unwrap();
        let cfg_path = temp.path().join("lumen.config");
        let cfg_mgr = Arc::new(ConfigManager::new_with_mock_keyring(cfg_path));

        // Attempting to add an invalid/fake oauth token must fail token exchange with a clear error
        // and never save "unknown@example.com"
        let args = CredsArgs {
            command: CredsCommands::Add {
                credential: "oauth_token=fake_invalid_token_123456789".to_string(),
                force: true,
            },
        };
        let res = handle_creds(args, cfg_mgr.clone()).await;
        assert!(res.is_err(), "Token exchange must fail on fake token");
        let err = res.unwrap_err().to_string();
        assert!(err.contains("Token exchange failed") || err.contains("Could not retrieve verified email"));

        // Verify nothing was saved as unknown@example.com
        assert_ne!(cfg_mgr.get_config().account.selected, "unknown@example.com");
        assert!(cfg_mgr.get_config().account.credentials.is_empty());
    }

    #[test]
    fn test_creds_add_force_flag_parsing() {
        // Without -> force must be false
        let cli = Cli::try_parse_from(["lumen-cli", "creds", "add", "dummy_token"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Creds(CredsArgs {
                command: CredsCommands::Add { force: false, .. }
            })
        ));

        // With -f -> force must be true
        let cli_short =
            Cli::try_parse_from(["lumen-cli", "creds", "add", "-f", "dummy_token"]).unwrap();
        assert!(matches!(
            cli_short.command,
            Commands::Creds(CredsArgs {
                command: CredsCommands::Add { force: true, .. }
            })
        ));

        // With --force -> force must be true
        let cli_long =
            Cli::try_parse_from(["lumen-cli", "creds", "add", "--force", "dummy_token"]).unwrap();
        assert!(matches!(
            cli_long.command,
            Commands::Creds(CredsArgs {
                command: CredsCommands::Add { force: true, .. }
            })
        ));
    }

    #[tokio::test]
    async fn test_creds_set_rejects_unconfigured_and_canonicalizes_case() {
        let temp = tempfile::tempdir().unwrap();
        let cfg_path = temp.path().join("lumen.config");
        let cfg_mgr = Arc::new(ConfigManager::new_with_mock_keyring(cfg_path));
        cfg_mgr
            .save_credential("Alice@Example.com", "androidId=1&Email=Alice@Example.com&Token=tok1")
            .unwrap();

        let err = handle_creds(
            CredsArgs {
                command: CredsCommands::Set {
                    email: "missing@example.com".to_string(),
                },
            },
            cfg_mgr.clone(),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("is not configured"));

        handle_creds(
            CredsArgs {
                command: CredsCommands::Set {
                    email: "alice@example.com".to_string(),
                },
            },
            cfg_mgr.clone(),
        )
        .await
        .unwrap();
        assert_eq!(cfg_mgr.get_config().account.selected, "Alice@Example.com");
    }

    #[test]
    fn test_cli_parsing_upload_and_watch_false_overrides() {
        let upload_cli = Cli::try_parse_from([
            "lumen-cli",
            "upload",
            "/photos",
            "--skip-incomplete-live-photos=false",
            "--saver=false",
            "-r",
        ])
        .unwrap();
        match upload_cli.command {
            Commands::Upload(u) => {
                assert_eq!(u.skip_incomplete_live_photos, Some(false));
                assert_eq!(u.saver, Some(false));
                assert_eq!(u.recursive, Some(true));
            }
            _ => panic!("expected Upload"),
        }

        // Flag before positional path should not consume positional path as bool value
        let flag_before_path = Cli::try_parse_from(["lumen-cli", "upload", "-r", "/photos"]).unwrap();
        match flag_before_path.command {
            Commands::Upload(u) => {
                assert_eq!(u.recursive, Some(true));
                assert_eq!(u.paths, vec![PathBuf::from("/photos")]);
            }
            _ => panic!("expected Upload"),
        }

        let watch_cli = Cli::try_parse_from([
            "lumen-cli",
            "watch",
            "/photos",
            "-r=false",
        ])
        .unwrap();
        match watch_cli.command {
            Commands::Watch(w) => assert_eq!(w.recursive, Some(false)),
            _ => panic!("expected Watch"),
        }
    }

    #[test]
    fn test_watched_folder_matches_file_respects_include_subfolders() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Photos");
        let sub = root.join("Sub");
        std::fs::create_dir_all(&sub).unwrap();
        let root_file = root.join("a.jpg");
        let nested_file = sub.join("b.jpg");
        std::fs::write(&root_file, b"x").unwrap();
        std::fs::write(&nested_file, b"x").unwrap();

        assert!(watched_folder_matches_file(&root_file, &root, false));
        assert!(!watched_folder_matches_file(&nested_file, &root, false));
        assert!(watched_folder_matches_file(&nested_file, &root, true));
    }

    #[test]
    fn test_cli_parsing_doctor_albums_service_and_json_flags() {
        // doctor --json
        let doc_cli = Cli::try_parse_from(["lumen-cli", "doctor", "--json"]).unwrap();
        match doc_cli.command {
            Commands::Doctor(d) => assert!(d.json),
            _ => panic!("expected Doctor"),
        }

        // albums list --json --account --remote
        let albums_list = Cli::try_parse_from([
            "lumen-cli",
            "albums",
            "list",
            "--json",
            "--account",
            "alice@example.com",
            "--remote",
        ])
        .unwrap();
        match albums_list.command {
            Commands::Albums(a) => match a.command {
                AlbumsCommands::List {
                    account,
                    remote,
                    json,
                } => {
                    assert_eq!(account.as_deref(), Some("alice@example.com"));
                    assert!(remote);
                    assert!(json);
                }
                _ => panic!("expected Albums List"),
            },
            _ => panic!("expected Albums"),
        }

        // albums sync <FOLDER> <ALBUM> --recursive --account --json
        let albums_sync = Cli::try_parse_from([
            "lumen-cli",
            "albums",
            "sync",
            "/photos/trip",
            "Summer 2026",
            "--recursive",
            "--account",
            "alice@example.com",
            "--json",
        ])
        .unwrap();
        match albums_sync.command {
            Commands::Albums(a) => match a.command {
                AlbumsCommands::Sync {
                    folder,
                    album,
                    recursive,
                    account,
                    json,
                } => {
                    assert_eq!(folder, PathBuf::from("/photos/trip"));
                    assert_eq!(album, "Summer 2026");
                    assert_eq!(recursive, Some(true));
                    assert_eq!(account.as_deref(), Some("alice@example.com"));
                    assert!(json);
                }
                _ => panic!("expected Albums Sync"),
            },
            _ => panic!("expected Albums"),
        }

        // upload --json --timestamp-source
        for (raw, expected) in [
            ("auto_metadata", CliTimestampSource::AutoMetadata),
            ("filename_only", CliTimestampSource::FilenameOnly),
            ("file_mtime", CliTimestampSource::FileMtime),
        ] {
            let up = Cli::try_parse_from([
                "lumen-cli",
                "upload",
                "/photos",
                "--json",
                "--timestamp-source",
                raw,
            ])
            .unwrap();
            match up.command {
                Commands::Upload(u) => {
                    assert!(u.json);
                    assert_eq!(u.timestamp_source, Some(expected));
                }
                _ => panic!("expected Upload"),
            }
        }

        // service install [--account] and service uninstall
        let svc_install = Cli::try_parse_from([
            "lumen-cli",
            "service",
            "install",
            "--account",
            "alice@example.com",
        ])
        .unwrap();
        match svc_install.command {
            Commands::Service(s) => match s.command {
                ServiceCommands::Install { account } => {
                    assert_eq!(account.as_deref(), Some("alice@example.com"));
                }
                _ => panic!("expected Install"),
            },
            _ => panic!("expected Service"),
        }

        let svc_uninstall = Cli::try_parse_from(["lumen-cli", "service", "uninstall"]).unwrap();
        match svc_uninstall.command {
            Commands::Service(s) => match s.command {
                ServiceCommands::Uninstall => {}
                _ => panic!("expected Uninstall"),
            },
            _ => panic!("expected Service"),
        }
    }

    #[test]
    fn test_doctor_json_redaction_and_serialization_safety() {
        use lumen_core::diagnostics::{DiagnosticCheckResult, DiagnosticStatus};

        let report = DiagnosticsReport {
            app_version: "2.1.1".to_string(),
            os: "linux".to_string(),
            arch: "x86_64".to_string(),
            generated_at: "2026-12-01T00:00:00Z".to_string(),
            passed_count: 1,
            warning_count: 0,
            failed_count: 1,
            checks: vec![
                DiagnosticCheckResult {
                    id: "account".to_string(),
                    name: "Account Check for alice@example.com".to_string(),
                    description: "Token check".to_string(),
                    status: DiagnosticStatus::Failed,
                    details: concat!(
                        "Authorization: Bearer ya29.SuperSecretToken123 ",
                        "aas_et/AK6SecretMasterToken999 ",
                        "Token=raw_tok&oauth_token=raw_ot ",
                        "SAPISID=cookie_val ",
                        "user alice@example.com at /home/alice/secret and /Users/bob/docs and C:\\Users\\Charlie\\pics"
                    )
                    .to_string(),
                    duration_ms: 12,
                },
            ],
        };

        let redacted = redact_diagnostics_report(report);
        let json = serde_json::to_string_pretty(&redacted).unwrap();

        for secret in [
            "ya29.SuperSecretToken123",
            "AK6SecretMasterToken999",
            "raw_tok",
            "raw_ot",
            "cookie_val",
            "alice@example.com",
            "/home/alice",
            "/Users/bob",
            "C:\\Users\\Charlie",
        ] {
            assert!(!json.contains(secret), "doctor JSON leaked '{}': {}", secret, json);
        }

        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["appVersion"], "2.1.1");
        assert!(parsed["checks"][0]["details"]
            .as_str()
            .unwrap()
            .contains("[redacted]"));
    }

    #[test]
    fn test_creds_list_json_redacts_secrets_and_reports_token_binding() {
        let mut cfg = Config::default();
        cfg.account.selected = "alice@example.com".to_string();
        cfg.account.credentials = vec![
            "androidId=1234&Email=alice@example.com&Token=aas_et/SUPER_SECRET_TOKEN&token_binding_alias=bound123".to_string(),
            "androidId=5678&Email=bob@example.com&Token=aas_et/ANOTHER_SECRET&assertion_jwt=jwt_secret_xyz".to_string(),
        ];

        let out = build_creds_list_output(&cfg);
        assert_eq!(out.selected, "alice@example.com");
        assert_eq!(out.accounts.len(), 2);

        assert_eq!(out.accounts[0].email, "alice@example.com");
        assert!(out.accounts[0].selected);
        assert!(!out.accounts[0].needs_token_binding);

        assert_eq!(out.accounts[1].email, "bob@example.com");
        assert!(!out.accounts[1].selected);
        assert!(out.accounts[1].needs_token_binding);

        let json = serde_json::to_string_pretty(&out).unwrap();
        for forbidden in [
            "SUPER_SECRET_TOKEN",
            "ANOTHER_SECRET",
            "jwt_secret_xyz",
            "bound123",
            "androidId",
            "1234",
            "5678",
        ] {
            assert!(!json.contains(forbidden), "creds JSON leaked '{}': {}", forbidden, json);
        }

        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["selected"], "alice@example.com");
        assert_eq!(parsed["accounts"][0]["needsTokenBinding"], false);
        assert_eq!(parsed["accounts"][1]["needsTokenBinding"], true);
    }

    #[tokio::test]
    async fn test_handle_doctor_with_mock_config() {
        let temp = tempfile::tempdir().unwrap();
        let cfg_path = temp.path().join("lumen.config");
        let cfg_mgr = Arc::new(ConfigManager::new_with_mock_keyring(cfg_path));
        let res = handle_doctor(DoctorArgs { json: true }, cfg_mgr).await;
        assert!(res.is_ok());
    }

    #[tokio::test]
    async fn test_handle_albums_list_and_sync_with_folder_rules() {
        use lumen_core::config::MediaFilter;
        use lumen_core::dedup::calculate_file_sha1;
        use prost::Message;
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;

        Mock::given(method("POST"))
            .and(path("/auth"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Auth=album_bearer\nExpiry=3600\n"))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/v1/albums"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "albums": [
                    { "id": "AF1Qip_remote1", "title": "Remote Album", "mediaItemsCount": 3 }
                ]
            })))
            .mount(&server)
            .await;

        let create_resp = lumen_core::proto::lumen::CreateAlbumResponse {
            field1: Some(lumen_core::proto::lumen::create_album_response::Field1Type {
                album_media_key: "AF1Qip_synced_cli".to_string(),
            }),
            ..Default::default()
        };
        let mut create_bytes = Vec::new();
        create_resp.encode(&mut create_bytes).unwrap();
        Mock::given(method("POST"))
            .and(path("/8386163679468898444"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(create_bytes))
            .mount(&server)
            .await;

        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("lumen.config");
        let cfg_mgr = Arc::new(ConfigManager::new_with_mock_keyring(cfg_path.clone()));
        cfg_mgr
            .save_credential(
                "alice@example.com",
                "androidId=1234&Email=alice@example.com&Token=tok123",
            )
            .unwrap();

        let sync_folder = dir.path().join("WatchSync");
        std::fs::create_dir_all(&sync_folder).unwrap();
        let jpg = sync_folder.join("keep.jpg");
        let mp4 = sync_folder.join("skip_video.mp4");
        std::fs::write(&jpg, b"keep photo bytes").unwrap();
        std::fs::write(&mp4, b"skip video bytes").unwrap();

        // Cache BOTH in HashCache, then configure PhotosOnly rule on WatchSync
        let db_path = determine_hash_cache_path(dir.path());
        let cache = HashCache::open(&db_path).unwrap();
        let (_, h_jpg) = calculate_file_sha1(&jpg).unwrap();
        let (_, h_mp4) = calculate_file_sha1(&mp4).unwrap();
        cache
            .put("alice@example.com", &h_jpg, "media_jpg_1", 16, 1)
            .unwrap();
        cache
            .put("alice@example.com", &h_mp4, "media_mp4_1", 16, 1)
            .unwrap();

        cfg_mgr
            .update(|c| {
                c.preferences.watched_folder_configs.push(WatchedFolderConfig {
                    path: sync_folder.to_string_lossy().to_string(),
                    account_email: "alice@example.com".to_string(),
                    enabled: true,
                    include_subfolders: false,
                    album_mode: "none".to_string(),
                    album_name_or_key: String::new(),
                    media_filter: MediaFilter::PhotosOnly,
                    exclude_patterns: Vec::new(),
                    min_file_size_bytes: None,
                    max_file_size_bytes: None,
                    delete_after_backup: false,
                });
            })
            .unwrap();

        // Point LUMEN_API_ENDPOINT to mock server for this test
        std::env::set_var("LUMEN_API_ENDPOINT", server.uri());

        handle_albums(
            AlbumsArgs {
                command: AlbumsCommands::List {
                    account: None,
                    remote: true,
                    json: true,
                },
            },
            cfg_mgr.clone(),
            &cfg_path,
        )
        .await
        .unwrap();

        handle_albums(
            AlbumsArgs {
                command: AlbumsCommands::Sync {
                    folder: sync_folder,
                    album: "CLI Synced Album".to_string(),
                    recursive: None,
                    account: None,
                    json: true,
                },
            },
            cfg_mgr.clone(),
            &cfg_path,
        )
        .await
        .unwrap();

        std::env::remove_var("LUMEN_API_ENDPOINT");

        let reg = AlbumRegistry::new(determine_album_registry_path(dir.path())).unwrap();
        let tracked = reg.list_tracked(Some("alice@example.com"));
        assert_eq!(tracked.len(), 1);
        assert_eq!(tracked[0].album_key, "AF1Qip_synced_cli");
    }
}
