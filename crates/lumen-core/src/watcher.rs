use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc;

use crate::scanner::{
    directory_has_nomedia, is_ignored_temp_file, is_path_excluded_with_regex,
    is_supported_by_google_photos, is_trash_or_hidden_directory, FolderFilterRules,
};

const MAX_ZERO_BYTE_CHECKS: usize = 2;
const MAX_UNREADABLE_CHECKS: usize = 5;

#[derive(Debug, Clone)]
struct FileCandidate {
    size: i64,
    mtime: u64,
    checks: usize,
    zero_byte_checks: usize,
    unreadable_checks: usize,
}

#[derive(Debug, Clone)]
struct WatcherFilterOptions {
    filter_unsupported: bool,
    exclude_pattern: String,
    exclude_regex: Option<regex::Regex>,
}

impl Default for WatcherFilterOptions {
    fn default() -> Self {
        Self {
            filter_unsupported: true,
            exclude_pattern: String::new(),
            exclude_regex: None,
        }
    }
}

fn normalize_for_ancestors(path: &Path) -> PathBuf {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| {
        if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
            if let Ok(canon_parent) = fs::canonicalize(parent) {
                return canon_parent.join(name);
            }
        }
        path.to_path_buf()
    });
    PathBuf::from(crate::config::strip_windows_verbatim_prefix(
        &resolved.to_string_lossy(),
    ))
}

fn find_deepest_watched_root<'a>(
    norm_path: &Path,
    norm_configs: &'a [(PathBuf, bool, FolderFilterRules)],
) -> Option<&'a (PathBuf, bool, FolderFilterRules)> {
    norm_configs
        .iter()
        .filter(|(root, _, _)| crate::config::path_starts_with(norm_path, root))
        .max_by_key(|(root, _, _)| root.components().count())
}

fn has_excluded_ancestor_normalized(
    norm_path: &Path,
    matched_root: Option<&PathBuf>,
) -> bool {
    let Some(mut dir) = norm_path.parent() else {
        return false;
    };

    loop {
        if directory_has_nomedia(dir) {
            return true;
        }
        if let Some(root) = matched_root {
            if crate::config::paths_equal(dir, root.as_path()) {
                break;
            }
            if let Some(name) = dir.file_name().and_then(|n| n.to_str()) {
                if is_trash_or_hidden_directory(name) {
                    return true;
                }
            }
        } else {
            break;
        }
        match dir.parent() {
            Some(parent) => dir = parent,
            None => break,
        }
    }

    false
}

#[cfg(test)]
fn has_nomedia_in_ancestors(path: &Path, watched_roots: &[PathBuf]) -> bool {
    let norm_path = normalize_for_ancestors(path);
    let norm_configs: Vec<(PathBuf, bool, FolderFilterRules)> = watched_roots
        .iter()
        .map(|r| (normalize_for_ancestors(r), true, FolderFilterRules::default()))
        .collect();
    let matched = find_deepest_watched_root(&norm_path, &norm_configs).map(|(r, _, _)| r);
    has_excluded_ancestor_normalized(&norm_path, matched)
}

fn should_watch_path_with_configs(
    path: &Path,
    folder_configs: &HashMap<PathBuf, (bool, FolderFilterRules)>,
    filter_unsupported: bool,
    exclude_pattern: &str,
    exclude_regex: Option<&regex::Regex>,
    file_size_bytes: Option<u64>,
) -> bool {
    if is_ignored_temp_file(path) {
        return false;
    }
    if filter_unsupported && !is_supported_by_google_photos(path) {
        return false;
    }
    if !exclude_pattern.trim().is_empty()
        && is_path_excluded_with_regex(path, exclude_pattern, exclude_regex)
    {
        return false;
    }

    let norm_path = normalize_for_ancestors(path);
    let norm_configs: Vec<(PathBuf, bool, FolderFilterRules)> = folder_configs
        .iter()
        .map(|(r, (inc, rules))| (normalize_for_ancestors(r), *inc, rules.clone()))
        .collect();

    let matched = find_deepest_watched_root(&norm_path, &norm_configs);
    if !folder_configs.is_empty() && matched.is_none() {
        return false;
    }
    if let Some((norm_root, include_subfolders, rules)) = matched {
        if !*include_subfolders {
            match norm_path.parent() {
                Some(parent) if crate::config::paths_equal(parent, norm_root) => {}
                _ => return false,
            }
        }
        match file_size_bytes {
            Some(size) => {
                if !rules.matches_file(&norm_path, size, Some(norm_root)) {
                    return false;
                }
            }
            None => {
                if !rules.matches_path_without_size(&norm_path, Some(norm_root)) {
                    return false;
                }
            }
        }
    }

    if has_excluded_ancestor_normalized(&norm_path, matched.map(|(r, _, _)| r)) {
        return false;
    }

    true
}

#[cfg(test)]
fn should_watch_path(
    path: &Path,
    watched_roots: &[PathBuf],
    filter_unsupported: bool,
    exclude_pattern: &str,
) -> bool {
    let compiled = crate::scanner::compile_exclude_regex(exclude_pattern);
    let configs: HashMap<PathBuf, (bool, FolderFilterRules)> = watched_roots
        .iter()
        .cloned()
        .map(|r| (r, (true, FolderFilterRules::default())))
        .collect();
    should_watch_path_with_configs(
        path,
        &configs,
        filter_unsupported,
        exclude_pattern,
        compiled.as_ref(),
        None,
    )
}

pub struct FolderWatcher {
    watcher: Option<RecommendedWatcher>,
    folder_configs: Arc<Mutex<HashMap<PathBuf, (bool, FolderFilterRules)>>>, // dir -> (include_subfolders, rules)
    pending: Arc<Mutex<HashMap<PathBuf, FileCandidate>>>,
    filter_options: Arc<Mutex<WatcherFilterOptions>>,
    last_watch_errors: Arc<Mutex<Vec<String>>>,
    debounce: Duration,
    stop_tx: Option<tokio::sync::broadcast::Sender<()>>,
}

impl Drop for FolderWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

impl FolderWatcher {
    pub fn new(debounce: Duration) -> Self {
        Self {
            watcher: None,
            folder_configs: Arc::new(Mutex::new(HashMap::new())),
            pending: Arc::new(Mutex::new(HashMap::new())),
            filter_options: Arc::new(Mutex::new(WatcherFilterOptions::default())),
            last_watch_errors: Arc::new(Mutex::new(Vec::new())),
            debounce,
            stop_tx: None,
        }
    }

    pub fn last_watch_errors(&self) -> Vec<String> {
        self.last_watch_errors.lock().unwrap().clone()
    }

    pub fn set_filter_options(&self, filter_unsupported: bool, exclude_pattern: String) {
        let exclude_regex = crate::scanner::compile_exclude_regex(&exclude_pattern);
        let mut opts = self.filter_options.lock().unwrap();
        opts.filter_unsupported = filter_unsupported;
        opts.exclude_pattern = exclude_pattern;
        opts.exclude_regex = exclude_regex;
    }

    pub fn start<F>(&mut self, on_new_files: F) -> Result<(), String>
    where
        F: Fn(Vec<PathBuf>) + Send + Sync + 'static,
    {
        self.stop();

        let (tx, mut rx) = mpsc::channel::<PathBuf>(1000);
        let folder_configs = self.folder_configs.clone();
        let cb_roots = self.folder_configs.clone();
        let cb_filters = self.filter_options.clone();

        let mut watcher = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
            if let Ok(event) = res {
                if matches!(event.kind, EventKind::Create(_) | EventKind::Modify(_)) {
                    let configs = cb_roots.lock().unwrap().clone();
                    let filters = cb_filters.lock().unwrap().clone();
                    for path in event.paths {
                        if should_watch_path_with_configs(
                            &path,
                            &configs,
                            filters.filter_unsupported,
                            &filters.exclude_pattern,
                            filters.exclude_regex.as_ref(),
                            None,
                        ) {
                            match tx.try_send(path) {
                                Ok(()) => {}
                                Err(tokio::sync::mpsc::error::TrySendError::Full(dropped)) => {
                                    tracing::warn!(
                                        "Watcher event channel full; dropping event for '{}'",
                                        dropped.display()
                                    );
                                }
                                Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {}
                            }
                        }
                    }
                }
            }
        }).map_err(|e| e.to_string())?;

        // Add monitored folders
        let mut watch_errors = Vec::new();
        let mut watch_successes = 0usize;
        let total_configured;
        {
            let configs = folder_configs.lock().unwrap();
            total_configured = configs.len();
            for (path, (recursive, _rules)) in configs.iter() {
                let mode = if *recursive {
                    RecursiveMode::Recursive
                } else {
                    RecursiveMode::NonRecursive
                };
                match watcher.watch(path, mode) {
                    Ok(()) => watch_successes += 1,
                    Err(e) => {
                        watch_errors.push(format!("Failed to watch '{}': {}", path.display(), e));
                    }
                }
            }
        }
        *self.last_watch_errors.lock().unwrap() = watch_errors.clone();

        if total_configured > 0 && watch_successes == 0 {
            self.stop();
            drop(watcher);
            return Err(watch_errors.join("; "));
        }

        self.watcher = Some(watcher);
        let (stop_tx, mut stop_rx) = tokio::sync::broadcast::channel::<()>(1);
        self.stop_tx = Some(stop_tx);

        let pending = self.pending.clone();
        let loop_roots = self.folder_configs.clone();
        let loop_filters = self.filter_options.clone();
        let debounce = self.debounce;

        // Background loop for debouncing and stability checks
        let debounce_loop = async move {
            let mut ticker = tokio::time::interval(debounce);
            loop {
                tokio::select! {
                    _ = stop_rx.recv() => break,
                    Some(path) = rx.recv() => {
                        let mut p = pending.lock().unwrap();
                        p.entry(path).or_insert(FileCandidate {
                            size: -1,
                            mtime: 0,
                            checks: 0,
                            zero_byte_checks: 0,
                            unreadable_checks: 0,
                        });
                    }
                    _ = ticker.tick() => {
                        let candidates: Vec<(PathBuf, FileCandidate)> = {
                            let p = pending.lock().unwrap();
                            p.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
                        };

                        if candidates.is_empty() {
                            continue;
                        }

                        let configs = loop_roots.lock().unwrap().clone();
                        let filters = loop_filters.lock().unwrap().clone();

                        struct InspectedCandidate {
                            path: PathBuf,
                            size: i64,
                            mtime: u64,
                            readable: bool,
                            remove: bool,
                            zero_byte: bool,
                        }

                        let inspected = tokio::task::spawn_blocking(move || {
                            let mut results = Vec::with_capacity(candidates.len());
                            for (path, cand) in candidates {
                                let metadata = match fs::symlink_metadata(&path) {
                                    Ok(m) => m,
                                    Err(_) => {
                                        results.push(InspectedCandidate {
                                            path,
                                            size: cand.size,
                                            mtime: cand.mtime,
                                            readable: false,
                                            remove: true,
                                            zero_byte: false,
                                        });
                                        continue;
                                    }
                                };

                                if !metadata.is_file() || metadata.file_type().is_symlink() {
                                    results.push(InspectedCandidate {
                                        path,
                                        size: cand.size,
                                        mtime: cand.mtime,
                                        readable: false,
                                        remove: true,
                                        zero_byte: false,
                                    });
                                    continue;
                                }

                                if metadata.len() == 0 {
                                    results.push(InspectedCandidate {
                                        path,
                                        size: cand.size,
                                        mtime: cand.mtime,
                                        readable: false,
                                        remove: false,
                                        zero_byte: true,
                                    });
                                    continue;
                                }

                                if !should_watch_path_with_configs(
                                    &path,
                                    &configs,
                                    filters.filter_unsupported,
                                    &filters.exclude_pattern,
                                    filters.exclude_regex.as_ref(),
                                    Some(metadata.len()),
                                ) {
                                    results.push(InspectedCandidate {
                                        path,
                                        size: cand.size,
                                        mtime: cand.mtime,
                                        readable: false,
                                        remove: true,
                                        zero_byte: false,
                                    });
                                    continue;
                                }

                                if fs::File::open(&path).is_err() {
                                    results.push(InspectedCandidate {
                                        path,
                                        size: cand.size,
                                        mtime: cand.mtime,
                                        readable: false,
                                        remove: false,
                                        zero_byte: false,
                                    });
                                    continue;
                                }

                                let curr_size = metadata.len() as i64;
                                let curr_mtime = metadata
                                    .modified()
                                    .unwrap_or(SystemTime::UNIX_EPOCH)
                                    .duration_since(SystemTime::UNIX_EPOCH)
                                    .unwrap_or_default()
                                    .as_nanos() as u64;

                                results.push(InspectedCandidate {
                                    path,
                                    size: curr_size,
                                    mtime: curr_mtime,
                                    readable: true,
                                    remove: false,
                                    zero_byte: false,
                                });
                            }
                            results
                        })
                        .await
                        .unwrap_or_default();

                        let mut ready = Vec::new();
                        {
                            let mut p = pending.lock().unwrap();
                            for item in inspected {
                                if item.remove {
                                    p.remove(&item.path);
                                    continue;
                                }
                                if item.zero_byte {
                                    let mut drop_zero = false;
                                    if let Some(cand) = p.get_mut(&item.path) {
                                        cand.zero_byte_checks += 1;
                                        if cand.zero_byte_checks >= MAX_ZERO_BYTE_CHECKS {
                                            drop_zero = true;
                                        }
                                    }
                                    if drop_zero {
                                        p.remove(&item.path);
                                    }
                                    continue;
                                }
                                if !item.readable {
                                    let mut drop_unreadable = false;
                                    if let Some(cand) = p.get_mut(&item.path) {
                                        cand.unreadable_checks += 1;
                                        if cand.unreadable_checks >= MAX_UNREADABLE_CHECKS {
                                            drop_unreadable = true;
                                        }
                                    }
                                    if drop_unreadable {
                                        p.remove(&item.path);
                                    }
                                    continue;
                                }

                                let mut is_ready = false;
                                if let Some(cand) = p.get_mut(&item.path) {
                                    cand.zero_byte_checks = 0;
                                    cand.unreadable_checks = 0;
                                    if cand.size == item.size && cand.mtime == item.mtime {
                                        cand.checks += 1;
                                    } else {
                                        cand.size = item.size;
                                        cand.mtime = item.mtime;
                                        cand.checks = 1;
                                    }
                                    if cand.checks >= 2 {
                                        is_ready = true;
                                    }
                                }
                                if is_ready {
                                    p.remove(&item.path);
                                    ready.push(item.path);
                                }
                            }
                        }

                        if !ready.is_empty() {
                            on_new_files(ready);
                        }
                    }
                }
            }
        };

        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(debounce_loop);
        } else {
            std::thread::Builder::new()
                .name("lumen-watcher".to_string())
                .spawn(move || {
                    if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                    {
                        rt.block_on(debounce_loop);
                    }
                })
                .map_err(|e| format!("Failed to spawn watcher background thread: {}", e))?;
        }

        if !watch_errors.is_empty() {
            return Err(watch_errors.join("; "));
        }

        Ok(())
    }

    pub fn add_folder(
        &mut self,
        path: impl Into<PathBuf>,
        include_subfolders: bool,
    ) -> Result<(), String> {
        self.add_folder_with_rules(path, include_subfolders, FolderFilterRules::default())
    }

    pub fn add_folder_with_rules(
        &mut self,
        path: impl Into<PathBuf>,
        include_subfolders: bool,
        rules: FolderFilterRules,
    ) -> Result<(), String> {
        let path = path.into();
        let mut configs = self.folder_configs.lock().unwrap();
        let mut watch_error = None;
        if let Some(ref mut watcher) = self.watcher {
            if configs.contains_key(&path) {
                let _ = watcher.unwatch(&path);
            }
            let mode = if include_subfolders {
                RecursiveMode::Recursive
            } else {
                RecursiveMode::NonRecursive
            };
            if let Err(e) = watcher.watch(&path, mode) {
                watch_error = Some(format!("Failed to watch '{}': {}", path.display(), e));
            }
        }
        configs.insert(path, (include_subfolders, rules));
        if let Some(err) = watch_error {
            let mut errs = self.last_watch_errors.lock().unwrap();
            errs.push(err.clone());
            return Err(err);
        }
        Ok(())
    }

    pub fn set_folders(&mut self, folders: HashMap<PathBuf, bool>) -> Result<(), String> {
        let converted = folders
            .into_iter()
            .map(|(p, rec)| (p, (rec, FolderFilterRules::default())))
            .collect();
        self.set_folders_with_rules(converted)
    }

    pub fn set_folders_with_rules(
        &mut self,
        folders: HashMap<PathBuf, (bool, FolderFilterRules)>,
    ) -> Result<(), String> {
        let mut configs = self.folder_configs.lock().unwrap();
        let mut watch_errors = Vec::new();
        if let Some(ref mut watcher) = self.watcher {
            for p in configs.keys() {
                let _ = watcher.unwatch(p);
            }
            for (p, (recursive, _rules)) in &folders {
                let mode = if *recursive {
                    RecursiveMode::Recursive
                } else {
                    RecursiveMode::NonRecursive
                };
                if let Err(e) = watcher.watch(p, mode) {
                    watch_errors.push(format!("Failed to watch '{}': {}", p.display(), e));
                }
            }
        }
        *configs = folders;
        *self.last_watch_errors.lock().unwrap() = watch_errors.clone();
        if !watch_errors.is_empty() {
            return Err(watch_errors.join("; "));
        }
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
        self.watcher = None;
        if let Ok(mut pending) = self.pending.lock() {
            pending.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_should_watch_path_filters_and_ancestor_nomedia() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("Photos");
        let sub = root.join("Private").join("2026");
        fs::create_dir_all(&sub).unwrap();
        fs::write(root.join("Private").join(".nomedia"), b"").unwrap();

        let nested = sub.join("img.jpg");
        assert!(has_nomedia_in_ancestors(&nested, std::slice::from_ref(&root)));
        assert!(!should_watch_path(&nested, std::slice::from_ref(&root), true, ""));

        let regular = root.join("holiday.raw");
        assert!(!should_watch_path(&regular, std::slice::from_ref(&root), true, ""));
        assert!(should_watch_path(&regular, std::slice::from_ref(&root), false, ""));
        assert!(!should_watch_path(&regular, std::slice::from_ref(&root), false, r"\.raw$"));
    }

    #[test]
    fn test_watcher_per_folder_rules_media_glob_and_size() {
        use crate::config::MediaFilter;

        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("Camera");
        let screenshots = root.join("2026").join("screenshots");
        fs::create_dir_all(&screenshots).unwrap();

        let mut fw = FolderWatcher::new(Duration::from_millis(50));
        fw.add_folder_with_rules(
            root.clone(),
            true,
            FolderFilterRules {
                media_filter: MediaFilter::SkipRaw,
                exclude_patterns: vec![
                    "*.tmp".to_string(),
                    "IMG_202?.*".to_string(),
                    "*/screenshots/*".to_string(),
                ],
                min_file_size_bytes: Some(100),
                max_file_size_bytes: Some(2000),
                ..Default::default()
            },
        )
        .unwrap();

        let configs = fw.folder_configs.lock().unwrap().clone();

        let good_jpg = root.join("trip.jpg");
        let good_mp4 = root.join("clip.mp4");
        let raw_cr2 = root.join("shot.cr2");
        let glob_img = root.join("IMG_2026.jpg");
        let glob_ss = screenshots.join("screen.png");

        // Early path checks (size = None)
        assert!(should_watch_path_with_configs(&good_jpg, &configs, true, "", None, None));
        assert!(should_watch_path_with_configs(&good_mp4, &configs, true, "", None, None));
        assert!(!should_watch_path_with_configs(&raw_cr2, &configs, true, "", None, None));
        assert!(!should_watch_path_with_configs(&glob_img, &configs, true, "", None, None));
        assert!(!should_watch_path_with_configs(&glob_ss, &configs, true, "", None, None));

        // Stability loop checks with actual file sizes
        assert!(should_watch_path_with_configs(&good_jpg, &configs, true, "", None, Some(500)));
        assert!(!should_watch_path_with_configs(&good_jpg, &configs, true, "", None, Some(50)));
        assert!(!should_watch_path_with_configs(&good_jpg, &configs, true, "", None, Some(5000)));
    }

    #[test]
    fn test_watcher_nested_roots_use_deepest_rule_and_media_filters() {
        use crate::config::MediaFilter;

        let tmp = TempDir::new().unwrap();
        let parent_root = tmp.path().join("Media");
        let videos_root = parent_root.join("Videos");
        let photos_root = parent_root.join("Photos");
        fs::create_dir_all(&videos_root).unwrap();
        fs::create_dir_all(&photos_root).unwrap();

        let mut fw = FolderWatcher::new(Duration::from_millis(50));
        // Parent allows everything
        fw.add_folder(parent_root.clone(), true).unwrap();
        // Nested Videos folder allows VideosOnly
        fw.add_folder_with_rules(
            videos_root.clone(),
            true,
            FolderFilterRules {
                media_filter: MediaFilter::VideosOnly,
                ..Default::default()
            },
        )
        .unwrap();
        // Nested Photos folder allows PhotosOnly
        fw.add_folder_with_rules(
            photos_root.clone(),
            false,
            FolderFilterRules {
                media_filter: MediaFilter::PhotosOnly,
                ..Default::default()
            },
        )
        .unwrap();

        let configs = fw.folder_configs.lock().unwrap().clone();

        // Inside parent_root directly: All allowed
        assert!(should_watch_path_with_configs(
            &parent_root.join("a.jpg"),
            &configs,
            true,
            "",
            None,
            Some(100)
        ));
        assert!(should_watch_path_with_configs(
            &parent_root.join("a.mp4"),
            &configs,
            true,
            "",
            None,
            Some(100)
        ));

        // Inside nested videos_root: VideosOnly overrides parent's All
        assert!(!should_watch_path_with_configs(
            &videos_root.join("thumb.jpg"),
            &configs,
            true,
            "",
            None,
            Some(100)
        ));
        assert!(should_watch_path_with_configs(
            &videos_root.join("movie.mp4"),
            &configs,
            true,
            "",
            None,
            Some(100)
        ));

        // Inside nested photos_root (non-recursive): PhotosOnly in top dir, subdirs excluded
        assert!(should_watch_path_with_configs(
            &photos_root.join("shot.jpg"),
            &configs,
            true,
            "",
            None,
            Some(100)
        ));
        assert!(!should_watch_path_with_configs(
            &photos_root.join("clip.mp4"),
            &configs,
            true,
            "",
            None,
            Some(100)
        ));
        assert!(!should_watch_path_with_configs(
            &photos_root.join("sub").join("nested.jpg"),
            &configs,
            true,
            "",
            None,
            Some(100)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn test_watcher_rejects_symlinked_subdir_pointing_outside_root() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("Watched");
        let outside = tmp.path().join("Outside");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let outside_img = outside.join("secret.jpg");
        fs::write(&outside_img, b"secret").unwrap();

        let sym_sub = root.join("linked_out");
        std::os::unix::fs::symlink(&outside, &sym_sub).unwrap();

        let via_symlink = sym_sub.join("secret.jpg");
        assert!(!should_watch_path(
            &via_symlink,
            std::slice::from_ref(&root),
            true,
            ""
        ));
    }

    #[test]
    fn test_watcher_start_tears_down_when_all_folders_fail() {
        let tmp = TempDir::new().unwrap();
        let missing = tmp.path().join("does_not_exist");
        let mut fw = FolderWatcher::new(Duration::from_millis(50));
        fw.add_folder(missing, true).unwrap();

        let err = fw.start(|_| {}).unwrap_err();
        assert!(err.contains("Failed to watch"));
        assert!(fw.watcher.is_none());
        assert!(fw.stop_tx.is_none());
    }

    #[test]
    fn test_watcher_set_filter_options_reuses_case_insensitive_exclude_regex() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("Watched");
        fs::create_dir_all(&root).unwrap();

        let fw = FolderWatcher::new(Duration::from_millis(50));
        fw.set_filter_options(true, r"\.(ts|mkv)$".to_string());
        let opts = fw.filter_options.lock().unwrap().clone();
        assert!(opts.exclude_regex.is_some());
        assert!(!should_watch_path_with_configs(
            &root.join("clip.TS"),
            &HashMap::new(),
            true,
            &opts.exclude_pattern,
            opts.exclude_regex.as_ref(),
            None
        ));
        assert!(!should_watch_path_with_configs(
            &root.join("movie.MKV"),
            &HashMap::new(),
            true,
            &opts.exclude_pattern,
            opts.exclude_regex.as_ref(),
            None
        ));

        // Explicit (?-i) stays case-sensitive
        fw.set_filter_options(true, r"(?-i)\.(ts)$".to_string());
        let opts_cs = fw.filter_options.lock().unwrap().clone();
        assert!(should_watch_path_with_configs(
            &root.join("clip.TS"),
            &HashMap::new(),
            true,
            &opts_cs.exclude_pattern,
            opts_cs.exclude_regex.as_ref(),
            None
        ));

        // Invalid regex must not silently match literal substring
        fw.set_filter_options(true, "[unclosed".to_string());
        let opts_bad = fw.filter_options.lock().unwrap().clone();
        assert!(opts_bad.exclude_regex.is_none());
        assert!(should_watch_path_with_configs(
            &root.join("[unclosed.jpg"),
            &HashMap::new(),
            true,
            &opts_bad.exclude_pattern,
            opts_bad.exclude_regex.as_ref(),
            None
        ));
    }

    #[test]
    fn test_watcher_include_extensions_and_exclude_precedence() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("Watched");
        fs::create_dir_all(&root).unwrap();

        let mut fw = FolderWatcher::new(Duration::from_millis(50));
        fw.add_folder_with_rules(
            root.clone(),
            true,
            FolderFilterRules {
                include_extensions: vec![".JPG".to_string(), "heic".to_string()],
                exclude_patterns: vec!["private_*".to_string()],
                ..Default::default()
            },
        )
        .unwrap();

        let configs = fw.folder_configs.lock().unwrap().clone();
        assert!(should_watch_path_with_configs(
            &root.join("ok.jpg"),
            &configs,
            true,
            "",
            None,
            Some(100)
        ));
        assert!(should_watch_path_with_configs(
            &root.join("ok.HEIC"),
            &configs,
            true,
            "",
            None,
            Some(100)
        ));
        assert!(!should_watch_path_with_configs(
            &root.join("skip.png"),
            &configs,
            true,
            "",
            None,
            Some(100)
        ));
        assert!(!should_watch_path_with_configs(
            &root.join("NOEXT"),
            &configs,
            false,
            "",
            None,
            Some(100)
        ));
        assert!(!should_watch_path_with_configs(
            &root.join("private_shot.jpg"),
            &configs,
            true,
            "",
            None,
            Some(100)
        ));
    }
}
