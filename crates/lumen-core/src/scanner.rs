use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use serde::{Deserialize, Serialize};

use crate::config::{strip_windows_verbatim_prefix, MediaFilter, WatchedFolderConfig};

pub const DEFAULT_MAX_SCAN_DEPTH: usize = 10;

pub fn is_raw_photo_extension(path: &Path) -> bool {
    let ext = match path.extension().and_then(|s| s.to_str()) {
        Some(e) => e.to_ascii_lowercase(),
        None => return false,
    };

    matches!(
        ext.as_str(),
        "cr2" | "cr3" | "nef" | "arw" | "orf" | "raf" | "rw2" | "pef" | "sr2" | "dng"
    )
}

pub fn is_photo_extension(path: &Path) -> bool {
    let ext = match path.extension().and_then(|s| s.to_str()) {
        Some(e) => e.to_ascii_lowercase(),
        None => return false,
    };

    matches!(
        ext.as_str(),
        "avif"
            | "bmp"
            | "gif"
            | "heic"
            | "heif"
            | "ico"
            | "jpg"
            | "jpeg"
            | "png"
            | "tif"
            | "tiff"
            | "webp"
            | "cr2"
            | "cr3"
            | "nef"
            | "arw"
            | "orf"
            | "raf"
            | "rw2"
            | "pef"
            | "sr2"
            | "dng"
    )
}

pub fn is_video_extension(path: &Path) -> bool {
    let ext = match path.extension().and_then(|s| s.to_str()) {
        Some(e) => e.to_ascii_lowercase(),
        None => return false,
    };

    matches!(
        ext.as_str(),
        "3gp"
            | "3g2"
            | "asf"
            | "avi"
            | "divx"
            | "m2t"
            | "m2ts"
            | "m4v"
            | "mkv"
            | "mmv"
            | "mod"
            | "mov"
            | "mp4"
            | "mpg"
            | "mpeg"
            | "mts"
            | "tod"
            | "wmv"
            | "ts"
            | "webm"
    )
}

pub fn matches_media_filter(path: &Path, filter: MediaFilter) -> bool {
    match filter {
        MediaFilter::All => true,
        MediaFilter::PhotosOnly => is_photo_extension(path),
        MediaFilter::VideosOnly => is_video_extension(path),
        MediaFilter::SkipRaw => !is_raw_photo_extension(path),
    }
}

pub fn is_supported_by_google_photos(path: &Path) -> bool {
    is_photo_extension(path) || is_video_extension(path)
}

/// Iterative two-pointer glob matcher supporting `*` and `?` (case-insensitive).
/// Guaranteed polynomial/linear resistance against pathological `***...***` patterns (no regex, no recursion).
pub fn matches_glob_pattern(pattern: &str, candidate: &str) -> bool {
    let pat_trimmed = pattern.trim();
    if pat_trimmed.is_empty() {
        return false;
    }

    // Collapse consecutive '*' so pathological `***...***` patterns collapse to a single '*'.
    let mut p: Vec<char> = Vec::with_capacity(pat_trimmed.len());
    for ch in pat_trimmed.to_lowercase().chars() {
        if ch == '*' && p.last() == Some(&'*') {
            continue;
        }
        p.push(ch);
    }

    let s: Vec<char> = candidate.to_lowercase().chars().collect();
    let (mut pi, mut si) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut match_si = 0usize;

    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            match_si = si;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            match_si += 1;
            si = match_si;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }

    pi == p.len()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderFilterRules {
    #[serde(default)]
    pub media_filter: MediaFilter,
    #[serde(default)]
    pub include_extensions: Vec<String>,
    #[serde(default)]
    pub exclude_patterns: Vec<String>,
    #[serde(default)]
    pub min_file_size_bytes: Option<u64>,
    #[serde(default)]
    pub max_file_size_bytes: Option<u64>,
}

impl From<&WatchedFolderConfig> for FolderFilterRules {
    fn from(cfg: &WatchedFolderConfig) -> Self {
        let mut include_extensions = Vec::new();
        let mut seen = HashSet::new();
        for raw in &cfg.include_extensions {
            // Preserve invalid raw entries so unvalidated configs fail closed rather than widening.
            let norm = crate::config::normalize_include_extension(raw)
                .unwrap_or_else(|_| raw.trim().to_ascii_lowercase());
            if seen.insert(norm.clone()) {
                include_extensions.push(norm);
            }
        }
        Self {
            media_filter: cfg.media_filter,
            include_extensions,
            exclude_patterns: cfg.exclude_patterns.clone(),
            min_file_size_bytes: cfg.min_file_size_bytes,
            max_file_size_bytes: cfg.max_file_size_bytes,
        }
    }
}

fn normalized_relative_path(path: &Path, root: &Path) -> Option<String> {
    if let Ok(rel) = path.strip_prefix(root) {
        let s = rel.to_string_lossy().replace('\\', "/");
        if !s.is_empty() {
            return Some(s);
        }
        return None;
    }

    let p_clean = strip_windows_verbatim_prefix(&path.to_string_lossy()).replace('\\', "/");
    let r_clean = strip_windows_verbatim_prefix(&root.to_string_lossy()).replace('\\', "/");
    let p_comps: Vec<&str> = p_clean.split('/').filter(|s| !s.is_empty()).collect();
    let r_comps: Vec<&str> = r_clean.split('/').filter(|s| !s.is_empty()).collect();
    if r_comps.is_empty() || p_comps.len() <= r_comps.len() {
        return None;
    }

    let prefix_matches = p_comps.iter().zip(r_comps.iter()).all(|(a, b)| {
        #[cfg(any(windows, target_os = "macos"))]
        {
            a.to_lowercase() == b.to_lowercase()
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            a == b
        }
    });

    if prefix_matches {
        Some(p_comps[r_comps.len()..].join("/"))
    } else {
        None
    }
}

impl FolderFilterRules {
    pub fn matches_path_without_size(&self, path: &Path, root: Option<&Path>) -> bool {
        if !matches_media_filter(path, self.media_filter) {
            return false;
        }

        if !self.include_extensions.is_empty() {
            let file_ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase());
            let allowed = match file_ext {
                Some(ref ext) => self.include_extensions.iter().any(|entry| {
                    let trimmed = entry.trim();
                    let normalized = trimmed.strip_prefix('.').unwrap_or(trimmed);
                    !normalized.is_empty()
                        && normalized.chars().all(|c| c.is_ascii_alphanumeric())
                        && normalized.eq_ignore_ascii_case(ext)
                }),
                None => false,
            };
            if !allowed {
                return false;
            }
        }

        if self.exclude_patterns.is_empty() {
            return true;
        }

        let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        let rel_or_full = match root {
            Some(r) => normalized_relative_path(path, r),
            None => Some(
                strip_windows_verbatim_prefix(&path.to_string_lossy()).replace('\\', "/"),
            ),
        };

        for raw_pat in &self.exclude_patterns {
            let trimmed = raw_pat.trim();
            if trimmed.is_empty() {
                continue;
            }
            let norm_pat = trimmed.replace('\\', "/");
            if let Some(ref name) = file_name {
                if matches_glob_pattern(&norm_pat, name) {
                    return false;
                }
            }
            if let Some(ref candidate) = rel_or_full {
                if matches_glob_pattern(&norm_pat, candidate)
                    || (!candidate.starts_with('/')
                        && matches_glob_pattern(&norm_pat, &format!("/{candidate}")))
                {
                    return false;
                }
            }
        }

        true
    }

    pub fn matches_file(&self, path: &Path, file_size_bytes: u64, root: Option<&Path>) -> bool {
        if !self.matches_path_without_size(path, root) {
            return false;
        }
        if let Some(min) = self.min_file_size_bytes {
            if file_size_bytes < min {
                return false;
            }
        }
        if let Some(max) = self.max_file_size_bytes {
            if file_size_bytes > max {
                return false;
            }
        }
        true
    }
}

pub fn is_trash_or_hidden_directory(dir_name: &str) -> bool {
    let trimmed = dir_name.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return false;
    }
    if trimmed.starts_with('.') {
        return true;
    }
    let upper = trimmed.to_uppercase();
    upper == "$RECYCLE.BIN"
        || upper == "SYSTEM VOLUME INFORMATION"
        || upper == ".TRASH"
        || upper.starts_with(".TRASH-")
        || upper == "THUMBS.DB"
}

pub fn directory_has_nomedia(dir: &Path) -> bool {
    dir.join(".nomedia").exists()
}

pub fn is_ignored_temp_file(path: &Path) -> bool {
    let file_name = match path.file_name().and_then(|s| s.to_str()) {
        Some(n) => n,
        None => return false,
    };
    if file_name.starts_with('.') || file_name.starts_with("~$") {
        return true;
    }
    let ext = match path.extension().and_then(|s| s.to_str()) {
        Some(e) => e.to_lowercase(),
        None => return false,
    };
    matches!(
        ext.as_str(),
        "tmp" | "part" | "crdownload" | "partial" | "download" | "temp"
    )
}

pub const MAX_EXCLUDE_REGEX_SIZE_BYTES: usize = 1024 * 1024;

pub fn validate_exclude_pattern(pattern: &str) -> Result<(), String> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    if trimmed.len() > 1024 {
        return Err("Exclude pattern must not exceed 1024 characters".to_string());
    }
    regex::RegexBuilder::new(trimmed)
        .case_insensitive(true)
        .size_limit(MAX_EXCLUDE_REGEX_SIZE_BYTES)
        .build()
        .map_err(|e| format!("Invalid regular expression: {}", e))?;
    Ok(())
}

pub fn compile_exclude_regex(pattern: &str) -> Option<regex::Regex> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() || trimmed.len() > 1024 {
        return None;
    }
    regex::RegexBuilder::new(trimmed)
        .case_insensitive(true)
        .size_limit(MAX_EXCLUDE_REGEX_SIZE_BYTES)
        .build()
        .ok()
}

pub fn is_path_excluded_with_regex(
    path: &Path,
    pattern: &str,
    compiled_regex: Option<&regex::Regex>,
) -> bool {
    if pattern.trim().is_empty() {
        return false;
    }
    let Some(re) = compiled_regex else {
        return false;
    };
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    let full_path = path.to_string_lossy();
    re.is_match(&file_name) || re.is_match(&full_path)
}

pub fn is_path_excluded(path: &Path, pattern: &str) -> bool {
    let compiled = compile_exclude_regex(pattern);
    is_path_excluded_with_regex(path, pattern, compiled.as_ref())
}

#[derive(Debug, Clone)]
pub struct ScanProgressEvent {
    pub files_found: usize,
    pub current_directory: String,
    pub is_scanning: bool,
}

#[derive(Debug, Clone)]
pub struct ScanOptions {
    pub recursive: bool,
    pub exclude_pattern: String,
    pub max_depth: usize,
    pub filter_unsupported_files: bool,
    pub folder_rules: Option<FolderFilterRules>,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            recursive: true,
            exclude_pattern: String::new(),
            max_depth: DEFAULT_MAX_SCAN_DEPTH,
            filter_unsupported_files: true,
            folder_rules: None,
        }
    }
}

pub fn scan_directories_incremental<F>(
    paths: &[PathBuf],
    opts: &ScanOptions,
    cancelled: Arc<AtomicBool>,
    mut progress: F,
) -> Result<Vec<PathBuf>, String>
where
    F: FnMut(ScanProgressEvent),
{
    let max_depth = if opts.max_depth == 0 {
        DEFAULT_MAX_SCAN_DEPTH
    } else {
        opts.max_depth
    };

    let mut supported_files = Vec::new();
    let mut seen_files = HashSet::new();
    let mut visited_dirs = HashSet::new();
    let mut last_emit = Instant::now();
    let exclude_regex = compile_exclude_regex(&opts.exclude_pattern);

    for root_path in paths {
        if cancelled.load(Ordering::Relaxed) {
            return Err("scan cancelled".to_string());
        }

        let root_meta = match fs::symlink_metadata(root_path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if root_meta.file_type().is_symlink() {
            continue;
        }

        if !root_meta.is_dir() {
            if !root_meta.is_file() {
                continue;
            }
            if is_ignored_temp_file(root_path) {
                continue;
            }
            if is_path_excluded_with_regex(root_path, &opts.exclude_pattern, exclude_regex.as_ref()) {
                continue;
            }
            if opts.filter_unsupported_files && !is_supported_by_google_photos(root_path) {
                continue;
            }
            if let Some(ref rules) = opts.folder_rules {
                if !rules.matches_file(root_path, root_meta.len(), None) {
                    continue;
                }
            }
            {
                let canon = root_path.canonicalize().unwrap_or_else(|_| root_path.clone());
                if seen_files.insert(canon) {
                    supported_files.push(root_path.clone());

                    // Emit throttled progress for direct file roots too, so
                    // selecting/dropping individual files shows the indexing
                    // screen instead of processing silently.
                    if last_emit.elapsed() >= std::time::Duration::from_millis(150) {
                        last_emit = Instant::now();
                        progress(ScanProgressEvent {
                            files_found: supported_files.len(),
                            current_directory: root_path.to_string_lossy().to_string(),
                            is_scanning: true,
                        });
                    }
                }
            }
            continue;
        }

        let canon_root = match root_path.canonicalize() {
            Ok(r) => r,
            Err(_) => continue,
        };

        let mut stack = VecDeque::new();
        stack.push_back((root_path.clone(), 0usize));

        while let Some((dir, depth)) = stack.pop_back() {
            if cancelled.load(Ordering::Relaxed) {
                return Err("scan cancelled".to_string());
            }

            if depth > max_depth {
                continue;
            }

            let canon_dir = match dir.canonicalize() {
                Ok(d) => d,
                Err(_) => continue,
            };
            if !crate::config::path_starts_with(&canon_dir, &canon_root) {
                continue;
            }
            if !visited_dirs.insert(canon_dir) {
                continue;
            }

            if directory_has_nomedia(&dir) {
                continue;
            }

            if last_emit.elapsed() >= std::time::Duration::from_millis(150) {
                last_emit = Instant::now();
                progress(ScanProgressEvent {
                    files_found: supported_files.len(),
                    current_directory: dir.to_string_lossy().to_string(),
                    is_scanning: true,
                });
            }

            let entries = match fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(_) => continue,
            };

            for entry in entries.flatten() {
                if cancelled.load(Ordering::Relaxed) {
                    return Err("scan cancelled".to_string());
                }

                let path = entry.path();
                let file_name = entry.file_name().to_string_lossy().to_string();

                let file_type = match entry.file_type() {
                    Ok(ft) => ft,
                    Err(_) => continue,
                };

                if file_type.is_symlink() {
                    continue;
                }

                if file_type.is_dir() {
                    if !opts.recursive {
                        continue;
                    }
                    if is_path_excluded_with_regex(&path, &opts.exclude_pattern, exclude_regex.as_ref()) {
                        continue;
                    }
                    if is_trash_or_hidden_directory(&file_name) {
                        continue;
                    }
                    let Ok(canon_child) = path.canonicalize() else {
                        continue;
                    };
                    if !crate::config::path_starts_with(&canon_child, &canon_root) {
                        continue;
                    }
                    stack.push_back((path, depth + 1));
                } else if file_type.is_file() {
                    let meta = match fs::symlink_metadata(&path) {
                        Ok(m) => m,
                        Err(_) => continue,
                    };
                    if !meta.is_file() || meta.file_type().is_symlink() {
                        continue;
                    }
                    if is_ignored_temp_file(&path) {
                        continue;
                    }
                    if is_path_excluded_with_regex(&path, &opts.exclude_pattern, exclude_regex.as_ref()) {
                        continue;
                    }
                    if opts.filter_unsupported_files && !is_supported_by_google_photos(&path) {
                        continue;
                    }
                    if let Some(ref rules) = opts.folder_rules {
                        if !rules.matches_file(&path, meta.len(), Some(root_path)) {
                            continue;
                        }
                    }
                    let Ok(canon) = path.canonicalize() else {
                        continue;
                    };
                    if !crate::config::path_starts_with(&canon, &canon_root) {
                        continue;
                    }
                    if seen_files.insert(canon) {
                        supported_files.push(path);
                    }
                }
            }
        }
    }

    progress(ScanProgressEvent {
        files_found: supported_files.len(),
        current_directory: String::new(),
        is_scanning: false,
    });

    Ok(supported_files)
}

pub fn scan_media_files(
    folder: &Path,
    opts: &ScanOptions,
    cancelled: Arc<AtomicBool>,
) -> Result<Vec<PathBuf>, String> {
    scan_directories_incremental(&[folder.to_path_buf()], opts, cancelled, |_| {})
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_is_supported_by_google_photos() {
        assert!(is_supported_by_google_photos(Path::new("image.jpg")));
        assert!(is_supported_by_google_photos(Path::new("image.HEIC")));
        assert!(is_supported_by_google_photos(Path::new("video.mov")));
        assert!(is_supported_by_google_photos(Path::new("video.mp4")));
        assert!(!is_supported_by_google_photos(Path::new("document.pdf")));
        assert!(!is_supported_by_google_photos(Path::new("archive.zip")));
    }

    #[test]
    fn test_scan_directories() {
        let dir = tempdir().unwrap();
        let sub = dir.path().join("sub");
        fs::create_dir(&sub).unwrap();

        fs::write(dir.path().join("photo1.jpg"), b"data").unwrap();
        fs::write(sub.join("photo2.png"), b"data").unwrap();
        fs::write(dir.path().join("ignored.txt"), b"data").unwrap();

        let cancelled = Arc::new(AtomicBool::new(false));
        let files = scan_directories_incremental(
            &[dir.path().to_path_buf()],
            &ScanOptions::default(),
            cancelled,
            |_| {},
        ).unwrap();

        assert_eq!(files.len(), 2);
    }

    #[test]
    fn test_exclude_pattern_regex_and_filename() {
        let dir = tempdir().unwrap();
        let sub = dir.path().join("sub");
        fs::create_dir(&sub).unwrap();

        fs::write(dir.path().join("photo1.jpg"), b"data").unwrap();
        fs::write(dir.path().join("private_secret.jpg"), b"data").unwrap();
        fs::write(sub.join("photo2.png"), b"data").unwrap();

        let cancelled = Arc::new(AtomicBool::new(false));
        let opts = ScanOptions {
            exclude_pattern: r".*secret.*".to_string(),
            ..Default::default()
        };
        let files = scan_directories_incremental(
            &[dir.path().to_path_buf()],
            &opts,
            cancelled,
            |_| {},
        ).unwrap();

        assert_eq!(files.len(), 2);
        assert!(!files.iter().any(|p| p.to_string_lossy().contains("secret")));
    }

    #[test]
    fn test_direct_file_root_ignores_temp_files() {
        let dir = tempdir().unwrap();
        let valid = dir.path().join("photo1.jpg");
        let hidden_temp = dir.path().join(".hidden.jpg");
        let partial_temp = dir.path().join("photo2.jpg.tmp");
        fs::write(&valid, b"data").unwrap();
        fs::write(&hidden_temp, b"data").unwrap();
        fs::write(&partial_temp, b"data").unwrap();

        let cancelled = Arc::new(AtomicBool::new(false));
        let files = scan_directories_incremental(
            &[valid.clone(), hidden_temp, partial_temp],
            &ScanOptions::default(),
            cancelled,
            |_| {},
        )
        .unwrap();

        assert_eq!(files, vec![valid]);
    }

    #[test]
    fn test_media_filter_extensions() {
        for raw_ext in ["cr2", "CR3", "nef", "arw", "orf", "raf", "rw2", "pef", "sr2", "dng"] {
            let p = PathBuf::from(format!("shot.{}", raw_ext));
            assert!(is_raw_photo_extension(&p));
            assert!(is_photo_extension(&p));
            assert!(!is_video_extension(&p));
            assert!(!matches_media_filter(&p, MediaFilter::SkipRaw));
            assert!(matches_media_filter(&p, MediaFilter::PhotosOnly));
            assert!(!matches_media_filter(&p, MediaFilter::VideosOnly));
            assert!(matches_media_filter(&p, MediaFilter::All));
        }

        let jpg = Path::new("vacation.JPG");
        assert!(!is_raw_photo_extension(jpg));
        assert!(is_photo_extension(jpg));
        assert!(matches_media_filter(jpg, MediaFilter::PhotosOnly));
        assert!(!matches_media_filter(jpg, MediaFilter::VideosOnly));
        assert!(matches_media_filter(jpg, MediaFilter::SkipRaw));

        let mp4 = Path::new("clip.MP4");
        assert!(!is_raw_photo_extension(mp4));
        assert!(!is_photo_extension(mp4));
        assert!(is_video_extension(mp4));
        assert!(!matches_media_filter(mp4, MediaFilter::PhotosOnly));
        assert!(matches_media_filter(mp4, MediaFilter::VideosOnly));
        assert!(matches_media_filter(mp4, MediaFilter::SkipRaw));
    }

    #[test]
    fn test_glob_matcher_and_redos_resistance() {
        assert!(matches_glob_pattern("*.tmp", "cache.TMP"));
        assert!(!matches_glob_pattern("*.tmp", "cache.jpg"));
        assert!(matches_glob_pattern("IMG_202?.*", "img_2026.jpg"));
        assert!(!matches_glob_pattern("IMG_202?.*", "img_20260.jpg"));
        assert!(matches_glob_pattern("*/screenshots/*", "2026/Screenshots/frame.png"));
        assert!(!matches_glob_pattern("*/screenshots/*", "2026/camera/frame.png"));
        assert!(!matches_glob_pattern("   ", "anything.jpg"));

        // Pathological ReDoS-style wildcard pattern must finish nearly instantaneously
        let evil_pattern = format!("{}z", "*".repeat(512));
        let candidate = "a".repeat(2048);
        let start = Instant::now();
        assert!(!matches_glob_pattern(&evil_pattern, &candidate));
        assert!(
            start.elapsed() < std::time::Duration::from_millis(50),
            "glob matching took too long: {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn test_scan_with_folder_rules_size_glob_and_media_filter() {
        let dir = tempdir().unwrap();
        let screenshots = dir.path().join("2026").join("screenshots");
        let camera = dir.path().join("2026").join("camera");
        fs::create_dir_all(&screenshots).unwrap();
        fs::create_dir_all(&camera).unwrap();

        let keep_jpg = camera.join("trip.jpg");
        let tiny_jpg = camera.join("tiny.jpg");
        let huge_jpg = camera.join("huge.jpg");
        let raw_cr2 = camera.join("raw_shot.cr2");
        let video_mp4 = camera.join("clip.mp4");
        let excluded_name = camera.join("IMG_2025.jpg");
        let excluded_dir = screenshots.join("screen.png");

        fs::write(&keep_jpg, vec![b'x'; 500]).unwrap();
        fs::write(&tiny_jpg, vec![b'x'; 10]).unwrap();
        fs::write(&huge_jpg, vec![b'x'; 5000]).unwrap();
        fs::write(&raw_cr2, vec![b'x'; 500]).unwrap();
        fs::write(&video_mp4, vec![b'x'; 500]).unwrap();
        fs::write(&excluded_name, vec![b'x'; 500]).unwrap();
        fs::write(&excluded_dir, vec![b'x'; 500]).unwrap();

        // SkipRaw + globs + size bounds [100, 2000]
        let opts = ScanOptions {
            folder_rules: Some(FolderFilterRules {
                media_filter: MediaFilter::SkipRaw,
                exclude_patterns: vec!["IMG_202?.*".to_string(), "*/screenshots/*".to_string()],
                min_file_size_bytes: Some(100),
                max_file_size_bytes: Some(2000),
                ..Default::default()
            }),
            ..Default::default()
        };

        let mut files = scan_directories_incremental(
            &[dir.path().to_path_buf()],
            &opts,
            Arc::new(AtomicBool::new(false)),
            |_| {},
        )
        .unwrap();
        files.sort();
        let mut expected = vec![keep_jpg.clone(), video_mp4.clone()];
        expected.sort();
        assert_eq!(files, expected);

        // PhotosOnly
        let opts_photos = ScanOptions {
            folder_rules: Some(FolderFilterRules {
                media_filter: MediaFilter::PhotosOnly,
                ..Default::default()
            }),
            ..Default::default()
        };
        let files_photos = scan_directories_incremental(
            &[dir.path().to_path_buf()],
            &opts_photos,
            Arc::new(AtomicBool::new(false)),
            |_| {},
        )
        .unwrap();
        assert!(files_photos.contains(&keep_jpg));
        assert!(files_photos.contains(&raw_cr2));
        assert!(!files_photos.contains(&video_mp4));

        // VideosOnly
        let opts_videos = ScanOptions {
            folder_rules: Some(FolderFilterRules {
                media_filter: MediaFilter::VideosOnly,
                ..Default::default()
            }),
            ..Default::default()
        };
        let files_videos = scan_directories_incremental(
            &[dir.path().to_path_buf()],
            &opts_videos,
            Arc::new(AtomicBool::new(false)),
            |_| {},
        )
        .unwrap();
        assert_eq!(files_videos, vec![video_mp4]);
    }

    #[test]
    fn test_folder_filter_rules_excludes_top_level_screenshots_dir() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let top_screenshots = root.join("screenshots");
        let camera = root.join("camera");
        fs::create_dir_all(&top_screenshots).unwrap();
        fs::create_dir_all(&camera).unwrap();

        let top_ss_img = top_screenshots.join("capture.png");
        let cam_img = camera.join("photo.jpg");
        fs::write(&top_ss_img, vec![b'a'; 200]).unwrap();
        fs::write(&cam_img, vec![b'b'; 200]).unwrap();

        let rules = FolderFilterRules {
            exclude_patterns: vec!["*/screenshots/*".to_string()],
            ..Default::default()
        };

        assert!(!rules.matches_path_without_size(&top_ss_img, Some(root)));
        assert!(rules.matches_path_without_size(&cam_img, Some(root)));
    }

    #[test]
    fn test_exclude_pattern_case_insensitive_and_no_literal_fallback() {
        // Case-insensitive match by default (e.g., Windows uppercase extensions)
        assert!(is_path_excluded(Path::new("/tmp/clip.TS"), r"\.(ts|mkv)$"));
        assert!(is_path_excluded(Path::new("/tmp/movie.MKV"), r"\.(ts|mkv)$"));
        assert!(is_path_excluded(Path::new("/tmp/clip.ts"), r"\.(ts|mkv)$"));

        // Explicit (?-i) keeps case-sensitive matching
        assert!(is_path_excluded(Path::new("/tmp/clip.ts"), r"(?-i)\.(ts)$"));
        assert!(!is_path_excluded(Path::new("/tmp/clip.TS"), r"(?-i)\.(ts)$"));

        // Valid non-matching regex must NOT fall back to literal substring match
        assert!(!is_path_excluded(
            Path::new("/tmp/foo^secret.jpg"),
            "^secret"
        ));
        assert!(is_path_excluded(Path::new("secret_file.jpg"), "^secret"));

        // Invalid regex must NOT fall back to literal substring match
        assert!(!is_path_excluded(
            Path::new("/tmp/[unclosed.jpg"),
            "[unclosed"
        ));
        assert!(compile_exclude_regex("[unclosed").is_none());

        // Passing None as compiled_regex must return false even if pattern appears in path
        assert!(!is_path_excluded_with_regex(
            Path::new("/tmp/literal.jpg"),
            "literal",
            None
        ));
    }

    #[test]
    fn test_folder_filter_rules_include_extensions_and_precedence() {
        let dir = tempdir().unwrap();
        let root = dir.path();

        let cfg = WatchedFolderConfig {
            media_filter: MediaFilter::PhotosOnly,
            include_extensions: vec![
                ".JPG".to_string(),
                "  png ".to_string(),
                "jpg".to_string(),
                ".mp4".to_string(),
            ],
            exclude_patterns: vec!["secret.*".to_string()],
            ..Default::default()
        };
        let rules = FolderFilterRules::from(&cfg);
        assert_eq!(rules.include_extensions, vec!["jpg", "png", "mp4"]);

        let keep_jpg = root.join("keep.JPG");
        let keep_png = root.join("keep.png");
        let skip_heic = root.join("other.heic");
        let skip_no_ext = root.join("README");
        let skip_excluded = root.join("secret.jpg");
        let skip_media_filter = root.join("clip.mp4");

        for p in [
            &keep_jpg,
            &keep_png,
            &skip_heic,
            &skip_no_ext,
            &skip_excluded,
            &skip_media_filter,
        ] {
            fs::write(p, b"data").unwrap();
        }

        // Case-insensitive match passes
        assert!(rules.matches_path_without_size(&keep_jpg, Some(root)));
        assert!(rules.matches_path_without_size(&keep_png, Some(root)));
        // Non-whitelisted extension and no-extension rejected
        assert!(!rules.matches_path_without_size(&skip_heic, Some(root)));
        assert!(!rules.matches_path_without_size(&skip_no_ext, Some(root)));
        // Exclude ALWAYS beats include
        assert!(!rules.matches_path_without_size(&skip_excluded, Some(root)));
        // media_filter runs before include_extensions
        assert!(!rules.matches_path_without_size(&skip_media_filter, Some(root)));

        // Invalid unvalidated entry fails closed instead of widening whitelist
        let bad_rules = FolderFilterRules::from(&WatchedFolderConfig {
            include_extensions: vec!["*.jpg".to_string()],
            ..Default::default()
        });
        assert!(!bad_rules.include_extensions.is_empty());
        assert!(!bad_rules.matches_path_without_size(&keep_jpg, Some(root)));

        // End-to-end scan honors include_extensions + exclude precedence
        let scan_opts = ScanOptions {
            folder_rules: Some(rules),
            filter_unsupported_files: false,
            ..Default::default()
        };
        let mut found = scan_directories_incremental(
            &[root.to_path_buf()],
            &scan_opts,
            Arc::new(AtomicBool::new(false)),
            |_| {},
        )
        .unwrap();
        found.sort();
        let mut expected = vec![keep_jpg, keep_png];
        expected.sort();
        assert_eq!(found, expected);
    }

    #[test]
    fn test_validate_exclude_pattern_matches_compile_case_insensitivity() {
        // With case_insensitive(true), Unicode folding pushes the compiled NFA over
        // MAX_EXCLUDE_REGEX_SIZE_BYTES even if case-sensitive build succeeds.
        let pattern = "(?:\\p{Letter}){250}";
        let compiled = compile_exclude_regex(pattern);
        let validated = validate_exclude_pattern(pattern);
        assert_eq!(
            validated.is_ok(),
            compiled.is_some(),
            "validate_exclude_pattern ({:?}) must match compile_exclude_regex ({})",
            validated,
            compiled.is_some()
        );
    }
}
