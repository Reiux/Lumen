#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use serde::{Deserialize, Serialize};

use crate::config::{path_starts_with, strip_windows_verbatim_prefix};
use crate::dedup::{calculate_file_sha1, HashCache};
use crate::scanner::{
    directory_has_nomedia, is_trash_or_hidden_directory, DEFAULT_MAX_SCAN_DEPTH,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReclaimableFile {
    pub path: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub sha1_b64: String,
    pub media_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReclaimableSpaceScan {
    pub folder_path: String,
    pub account_email: String,
    pub files: Vec<ReclaimableFile>,
    pub total_bytes: u64,
    pub skipped_unverified: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FreeUpSpaceResult {
    pub trashed_count: usize,
    pub freed_bytes: u64,
    pub skipped_count: usize,
    pub errors: Vec<String>,
}

fn clean_trash_path(canon_path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(strip_windows_verbatim_prefix(&canon_path.to_string_lossy()))
    }
    #[cfg(not(windows))]
    {
        let _ = strip_windows_verbatim_prefix;
        canon_path.to_path_buf()
    }
}

pub fn scan_reclaimable_space(
    folder_path: &Path,
    account_email: &str,
    include_subfolders: bool,
    hash_cache: &HashCache,
) -> Result<ReclaimableSpaceScan, String> {
    let email = account_email.trim().to_ascii_lowercase();
    if email.is_empty() {
        return Err("Account email cannot be empty".to_string());
    }

    let root_meta = fs::symlink_metadata(folder_path)
        .map_err(|e| format!("Failed to inspect folder '{}': {}", folder_path.display(), e))?;
    if root_meta.file_type().is_symlink() {
        return Err(format!(
            "Target folder '{}' cannot be a symbolic link",
            folder_path.display()
        ));
    }
    if !root_meta.is_dir() {
        return Err(format!(
            "Target path '{}' is not a directory",
            folder_path.display()
        ));
    }

    let canon_root = fs::canonicalize(folder_path)
        .map_err(|e| format!("Failed to canonicalize '{}': {}", folder_path.display(), e))?;

    let mut files = Vec::new();
    let mut total_bytes = 0u64;
    let mut skipped_unverified = 0usize;
    let mut visited_dirs = HashSet::new();
    let mut seen_files = HashSet::new();
    let mut stack = VecDeque::new();
    stack.push_back((canon_root.clone(), 0usize));

    while let Some((dir, depth)) = stack.pop_back() {
        if depth > DEFAULT_MAX_SCAN_DEPTH {
            continue;
        }

        let canon_dir = match fs::canonicalize(&dir) {
            Ok(c) => c,
            Err(_) => continue,
        };
        if !path_starts_with(&canon_dir, &canon_root) {
            continue;
        }
        if !visited_dirs.insert(canon_dir.clone()) {
            continue;
        }
        if directory_has_nomedia(&canon_dir) {
            continue;
        }

        let entries = match fs::read_dir(&canon_dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };

        for entry in entries.flatten() {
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
                if !include_subfolders || is_trash_or_hidden_directory(&file_name) {
                    continue;
                }
                if let Ok(canon_sub) = fs::canonicalize(&path) {
                    if path_starts_with(&canon_sub, &canon_root) {
                        stack.push_back((canon_sub, depth + 1));
                    }
                }
            } else if file_type.is_file() {
                let meta = match fs::symlink_metadata(&path) {
                    Ok(m) => m,
                    Err(_) => continue,
                };
                if !meta.is_file() || meta.file_type().is_symlink() {
                    continue;
                }

                let canon_file = match fs::canonicalize(&path) {
                    Ok(c) => c,
                    Err(_) => continue,
                };
                if !path_starts_with(&canon_file, &canon_root) {
                    continue;
                }
                if !seen_files.insert(canon_file.clone()) {
                    continue;
                }

                let size_u64 = meta.len();
                let Ok(size_i64) = i64::try_from(size_u64) else {
                    skipped_unverified += 1;
                    continue;
                };

                let Ok((_, sha1_b64)) = calculate_file_sha1(&canon_file) else {
                    skipped_unverified += 1;
                    continue;
                };

                match hash_cache.get(&email, &sha1_b64, size_i64) {
                    Ok(Some(media_key)) => {
                        total_bytes = total_bytes.saturating_add(size_u64);
                        files.push(ReclaimableFile {
                            path: clean_trash_path(&canon_file).to_string_lossy().to_string(),
                            file_name,
                            size_bytes: size_u64,
                            sha1_b64,
                            media_key,
                        });
                    }
                    _ => {
                        skipped_unverified += 1;
                    }
                }
            }
        }
    }

    files.sort_by(|a, b| a.path.cmp(&b.path));

    Ok(ReclaimableSpaceScan {
        folder_path: folder_path.to_string_lossy().to_string(),
        account_email: email,
        files,
        total_bytes,
        skipped_unverified,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileSnapshot {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

impl FileSnapshot {
    fn from_metadata(meta: &fs::Metadata) -> Self {
        Self {
            len: meta.len(),
            modified: meta.modified().ok(),
            #[cfg(unix)]
            dev: meta.dev(),
            #[cfg(unix)]
            ino: meta.ino(),
        }
    }
}

pub fn free_up_space(
    paths: &[PathBuf],
    account_email: &str,
    hash_cache: &HashCache,
    allowed_root: Option<&Path>,
) -> Result<FreeUpSpaceResult, String> {
    free_up_space_with_remote_verifier(
        paths,
        account_email,
        hash_cache,
        allowed_root,
        |_, _| Ok(true),
    )
}

pub fn free_up_space_with_remote_verifier<V>(
    paths: &[PathBuf],
    account_email: &str,
    hash_cache: &HashCache,
    allowed_root: Option<&Path>,
    verify_remote: V,
) -> Result<FreeUpSpaceResult, String>
where
    V: FnMut(&str, &str) -> Result<bool, String>,
{
    free_up_space_with_verifier_and_trasher(
        paths,
        account_email,
        hash_cache,
        allowed_root,
        verify_remote,
        |verified| {
            trash::delete(verified)
                .map_err(|e| format!("Failed to move '{}' to Trash: {}", verified.display(), e))
        },
    )
}

#[cfg(test)]
fn free_up_space_with_trasher<F>(
    paths: &[PathBuf],
    account_email: &str,
    hash_cache: &HashCache,
    allowed_root: Option<&Path>,
    trasher: F,
) -> Result<FreeUpSpaceResult, String>
where
    F: FnMut(&Path) -> Result<(), String>,
{
    free_up_space_with_verifier_and_trasher(
        paths,
        account_email,
        hash_cache,
        allowed_root,
        |_, _| Ok(true),
        trasher,
    )
}

fn free_up_space_with_verifier_and_trasher<V, F>(
    paths: &[PathBuf],
    account_email: &str,
    hash_cache: &HashCache,
    allowed_root: Option<&Path>,
    mut verify_remote: V,
    mut trasher: F,
) -> Result<FreeUpSpaceResult, String>
where
    V: FnMut(&str, &str) -> Result<bool, String>,
    F: FnMut(&Path) -> Result<(), String>,
{
    let email = account_email.trim().to_ascii_lowercase();
    if email.is_empty() {
        return Err("Account email cannot be empty".to_string());
    }

    let canon_root = match allowed_root {
        Some(root) => {
            let root_meta = fs::symlink_metadata(root).map_err(|e| {
                format!(
                    "Failed to inspect allowed root '{}': {}",
                    root.display(),
                    e
                )
            })?;
            if root_meta.file_type().is_symlink() {
                return Err(format!(
                    "Allowed root '{}' cannot be a symbolic link",
                    root.display()
                ));
            }
            if !root_meta.is_dir() {
                return Err(format!(
                    "Allowed root '{}' is not a directory",
                    root.display()
                ));
            }
            Some(fs::canonicalize(root).map_err(|e| {
                format!(
                    "Failed to canonicalize allowed root '{}': {}",
                    root.display(),
                    e
                )
            })?)
        }
        None => None,
    };

    let mut seen_canon = HashSet::new();
    let mut trashed_count = 0usize;
    let mut freed_bytes = 0u64;
    let mut skipped_count = 0usize;
    let mut errors = Vec::new();

    for path in paths {
        let meta = match fs::symlink_metadata(path) {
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

        let canon_p = match fs::canonicalize(path) {
            Ok(c) => c,
            Err(e) => {
                skipped_count += 1;
                errors.push(format!("Skipped '{}': {}", path.display(), e));
                continue;
            }
        };

        if !seen_canon.insert(canon_p.clone()) {
            continue;
        }

        if let Some(ref root) = canon_root {
            if !path_starts_with(&canon_p, root) {
                skipped_count += 1;
                errors.push(format!(
                    "Skipped '{}': path is outside allowed folder '{}'",
                    path.display(),
                    root.display()
                ));
                continue;
            }
        }

        let pre_meta = match fs::symlink_metadata(&canon_p) {
            Ok(m) if m.is_file() && !m.file_type().is_symlink() => m,
            Ok(_) => {
                skipped_count += 1;
                errors.push(format!(
                    "Skipped '{}': not a regular non-symlink file",
                    path.display()
                ));
                continue;
            }
            Err(e) => {
                skipped_count += 1;
                errors.push(format!("Skipped '{}': {}", path.display(), e));
                continue;
            }
        };
        let pre_snap = FileSnapshot::from_metadata(&pre_meta);
        let size_u64 = pre_snap.len;
        let Ok(size_i64) = i64::try_from(size_u64) else {
            skipped_count += 1;
            errors.push(format!("Skipped '{}': file size exceeds i64 range", path.display()));
            continue;
        };

        let (_, sha1_b64) = match calculate_file_sha1(&canon_p) {
            Ok(h) => h,
            Err(e) => {
                skipped_count += 1;
                errors.push(format!("Skipped '{}': hash failed ({})", path.display(), e));
                continue;
            }
        };

        let cached_media_key = match hash_cache.get(&email, &sha1_b64, size_i64) {
            Ok(Some(key)) => key,
            Ok(None) => {
                skipped_count += 1;
                errors.push(format!(
                    "Skipped '{}': not verified in backup cache for '{}'",
                    path.display(),
                    email
                ));
                continue;
            }
            Err(e) => {
                skipped_count += 1;
                errors.push(format!(
                    "Skipped '{}': cache lookup error ({})",
                    path.display(),
                    e
                ));
                continue;
            }
        };

        match verify_remote(&sha1_b64, &cached_media_key) {
            Ok(true) => {}
            Ok(false) => {
                skipped_count += 1;
                errors.push(format!(
                    "Skipped '{}': media item '{}' not found on Google Photos",
                    path.display(),
                    cached_media_key
                ));
                continue;
            }
            Err(e) => {
                skipped_count += 1;
                errors.push(format!(
                    "Skipped '{}': remote verification failed ({})",
                    path.display(),
                    e
                ));
                continue;
            }
        }

        // Re-verify immediately before trashing to eliminate batch-wide TOCTOU window
        let post_meta = match fs::symlink_metadata(&canon_p) {
            Ok(m) if m.is_file() && !m.file_type().is_symlink() => m,
            _ => {
                skipped_count += 1;
                errors.push(format!(
                    "Skipped '{}': file changed or became inaccessible during verification",
                    path.display()
                ));
                continue;
            }
        };
        if FileSnapshot::from_metadata(&post_meta) != pre_snap {
            skipped_count += 1;
            errors.push(format!(
                "Skipped '{}': file changed or became inaccessible during verification",
                path.display()
            ));
            continue;
        }

        let target = clean_trash_path(&canon_p);
        match trasher(&target) {
            Ok(()) => {
                trashed_count += 1;
                freed_bytes = freed_bytes.saturating_add(size_u64);
            }
            Err(err) => {
                skipped_count += 1;
                errors.push(err);
            }
        }
    }

    Ok(FreeUpSpaceResult {
        trashed_count,
        freed_bytes,
        skipped_count,
        errors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use tempfile::tempdir;

    #[test]
    fn test_scan_reclaimable_space_isolation_and_filters() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("Photos");
        let sub = root.join("2026");
        let hidden = root.join(".hidden");
        let nomedia_dir = root.join("private");
        fs::create_dir_all(&sub).unwrap();
        fs::create_dir_all(&hidden).unwrap();
        fs::create_dir_all(&nomedia_dir).unwrap();
        fs::write(nomedia_dir.join(".nomedia"), b"").unwrap();

        let f_backed_1 = root.join("a.jpg");
        let f_backed_2 = sub.join("b.jpg");
        let f_unverified = root.join("local_only.jpg");
        let f_other_acc = root.join("bob_only.jpg");
        let f_hidden = hidden.join("h.jpg");
        let f_nomedia = nomedia_dir.join("p.jpg");

        fs::write(&f_backed_1, b"backed_1_bytes").unwrap();
        fs::write(&f_backed_2, b"backed_2_bytes_longer").unwrap();
        fs::write(&f_unverified, b"unverified_bytes").unwrap();
        fs::write(&f_other_acc, b"bob_bytes").unwrap();
        fs::write(&f_hidden, b"hidden_bytes").unwrap();
        fs::write(&f_nomedia, b"nomedia_bytes").unwrap();

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&f_backed_1, root.join("link.jpg")).unwrap();
        }

        let cache = HashCache::in_memory().unwrap();
        let (_, h1) = calculate_file_sha1(&f_backed_1).unwrap();
        let (_, h2) = calculate_file_sha1(&f_backed_2).unwrap();
        let (_, h_bob) = calculate_file_sha1(&f_other_acc).unwrap();
        let (_, h_hid) = calculate_file_sha1(&f_hidden).unwrap();

        cache
            .put_with_path("alice@example.com", &h1, "mk1", 14, 1, &f_backed_1.to_string_lossy())
            .unwrap();
        cache
            .put_with_path("alice@example.com", &h2, "mk2", 21, 1, &f_backed_2.to_string_lossy())
            .unwrap();
        cache
            .put_with_path("alice@example.com", &h_hid, "mk_hid", 12, 1, &f_hidden.to_string_lossy())
            .unwrap();
        cache
            .put_with_path("bob@example.com", &h_bob, "mk_bob", 9, 1, &f_other_acc.to_string_lossy())
            .unwrap();

        // Empty account rejected
        assert!(scan_reclaimable_space(&root, "  ", true, &cache).is_err());

        // Recursive scan for Alice: finds f_backed_1 + f_backed_2, skips f_unverified & f_other_acc (counted as unverified), skips symlink, .hidden, .nomedia
        let scan_rec = scan_reclaimable_space(&root, "Alice@Example.com", true, &cache).unwrap();
        assert_eq!(scan_rec.files.len(), 2);
        assert_eq!(scan_rec.total_bytes, 14 + 21);
        assert_eq!(scan_rec.skipped_unverified, 2);

        // Non-recursive scan for Alice: finds only f_backed_1
        let scan_non_rec = scan_reclaimable_space(&root, "alice@example.com", false, &cache).unwrap();
        assert_eq!(scan_non_rec.files.len(), 1);
        assert_eq!(scan_non_rec.total_bytes, 14);
        assert_eq!(scan_non_rec.skipped_unverified, 2);

        // Bob only sees Bob's backed up file
        let scan_bob = scan_reclaimable_space(&root, "bob@example.com", true, &cache).unwrap();
        assert_eq!(scan_bob.files.len(), 1);
        assert_eq!(scan_bob.total_bytes, 9);
        assert_eq!(scan_bob.skipped_unverified, 3);
    }

    #[test]
    fn test_free_up_space_toctou_symlink_and_root_containment() {
        let dir = tempdir().unwrap();
        let allowed = dir.path().join("Allowed");
        let outside = dir.path().join("Outside");
        fs::create_dir_all(&allowed).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let ok_file = allowed.join("ok.jpg");
        let tampered_file = allowed.join("tampered.jpg");
        let outside_file = outside.join("secret.jpg");

        fs::write(&ok_file, b"verified_payload").unwrap();
        fs::write(&tampered_file, b"original_payload").unwrap();
        fs::write(&outside_file, b"outside_verified").unwrap();

        let cache = HashCache::in_memory().unwrap();
        let (_, h_ok) = calculate_file_sha1(&ok_file).unwrap();
        let (_, h_tampered) = calculate_file_sha1(&tampered_file).unwrap();
        let (_, h_outside) = calculate_file_sha1(&outside_file).unwrap();

        cache.put("alice@example.com", &h_ok, "mk_ok", 16, 1).unwrap();
        cache.put("alice@example.com", &h_tampered, "mk_tamp", 16, 1).unwrap();
        cache.put("alice@example.com", &h_outside, "mk_out", 16, 1).unwrap();

        // Simulate local file modification after backup (must fail TOCTOU re-verification!)
        fs::write(&tampered_file, b"modified_payload").unwrap();

        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut inputs = vec![
            ok_file.clone(),
            ok_file.clone(), // duplicate should be deduplicated
            tampered_file.clone(),
            outside_file.clone(),
            allowed.join("missing.jpg"),
        ];

        #[cfg(unix)]
        let symlink_path = {
            let s = allowed.join("sym.jpg");
            std::os::unix::fs::symlink(&ok_file, &s).unwrap();
            inputs.push(s.clone());
            s
        };

        let trashed: RefCell<Vec<PathBuf>> = RefCell::new(Vec::new());
        let res = free_up_space_with_trasher(
            &inputs,
            "alice@example.com",
            &cache,
            Some(&allowed),
            |target| {
                trashed.borrow_mut().push(target.to_path_buf());
                Ok(())
            },
        )
        .unwrap();

        assert_eq!(res.trashed_count, 1);
        assert_eq!(res.freed_bytes, 16);
        // tampered + outside + missing (+ symlink on unix)
        #[cfg(unix)]
        {
            assert_eq!(res.skipped_count, 4);
            let _ = symlink_path;
        }
        #[cfg(not(unix))]
        assert_eq!(res.skipped_count, 3);

        let trashed_list = trashed.borrow();
        assert_eq!(trashed_list.len(), 1);
        assert_eq!(
            fs::canonicalize(&trashed_list[0]).unwrap(),
            fs::canonicalize(&ok_file).unwrap()
        );

        // Wrong account cannot trash ok_file
        let res_bob = free_up_space_with_trasher(
            &[ok_file],
            "bob@example.com",
            &cache,
            Some(&allowed),
            |_| panic!("trasher must not be called for unverified account"),
        )
        .unwrap();
        assert_eq!(res_bob.trashed_count, 0);
        assert_eq!(res_bob.skipped_count, 1);
    }

    #[test]
    fn test_free_up_space_trasher_failure_reports_zero_freed() {
        let dir = tempdir().unwrap();
        let f = dir.path().join("photo.jpg");
        fs::write(&f, b"12345").unwrap();
        let (_, h) = calculate_file_sha1(&f).unwrap();
        let cache = HashCache::in_memory().unwrap();
        cache.put("alice@example.com", &h, "mk", 5, 1).unwrap();

        let res = free_up_space_with_trasher(
            &[f],
            "alice@example.com",
            &cache,
            None,
            |_| Err("trash backend unavailable".to_string()),
        )
        .unwrap();

        assert_eq!(res.trashed_count, 0);
        assert_eq!(res.freed_bytes, 0);
        assert_eq!(res.skipped_count, 1);
        assert!(res.errors.iter().any(|e| e.contains("trash backend unavailable")));
    }

    #[test]
    fn test_free_up_space_remote_verifier_rejections() {
        let dir = tempdir().unwrap();
        let f_missing_remote = dir.path().join("missing_remote.jpg");
        let f_err_remote = dir.path().join("err_remote.jpg");
        fs::write(&f_missing_remote, b"payload_missing").unwrap();
        fs::write(&f_err_remote, b"payload_err_1234").unwrap();

        let (_, h_missing) = calculate_file_sha1(&f_missing_remote).unwrap();
        let (_, h_err) = calculate_file_sha1(&f_err_remote).unwrap();
        let cache = HashCache::in_memory().unwrap();
        cache.put("alice@example.com", &h_missing, "mk_missing", 15, 1).unwrap();
        cache.put("alice@example.com", &h_err, "mk_err", 16, 1).unwrap();

        let res_missing = free_up_space_with_remote_verifier(
            std::slice::from_ref(&f_missing_remote),
            "alice@example.com",
            &cache,
            None,
            |sha1, mk| {
                assert_eq!(sha1, h_missing);
                assert_eq!(mk, "mk_missing");
                Ok(false)
            },
        )
        .unwrap();
        assert_eq!(res_missing.trashed_count, 0);
        assert_eq!(res_missing.freed_bytes, 0);
        assert_eq!(res_missing.skipped_count, 1);
        assert!(res_missing.errors.iter().any(|e| e.contains("not found on Google Photos")));
        assert!(f_missing_remote.exists());

        let res_err = free_up_space_with_remote_verifier(
            std::slice::from_ref(&f_err_remote),
            "alice@example.com",
            &cache,
            None,
            |_, _| Err("network timeout".to_string()),
        )
        .unwrap();
        assert_eq!(res_err.trashed_count, 0);
        assert_eq!(res_err.freed_bytes, 0);
        assert_eq!(res_err.skipped_count, 1);
        assert!(res_err.errors.iter().any(|e| e.contains("network timeout")));
        assert!(f_err_remote.exists());
    }

    #[test]
    fn test_free_up_space_partial_trash_failure_tallies_accurately() {
        let dir = tempdir().unwrap();
        let f1 = dir.path().join("first.jpg");
        let f2 = dir.path().join("second.jpg");
        fs::write(&f1, b"1234567890").unwrap(); // 10 bytes
        fs::write(&f2, b"12345").unwrap(); // 5 bytes

        let (_, h1) = calculate_file_sha1(&f1).unwrap();
        let (_, h2) = calculate_file_sha1(&f2).unwrap();
        let cache = HashCache::in_memory().unwrap();
        cache.put("alice@example.com", &h1, "mk1", 10, 1).unwrap();
        cache.put("alice@example.com", &h2, "mk2", 5, 1).unwrap();

        let res = free_up_space_with_trasher(
            &[f1.clone(), f2.clone()],
            "alice@example.com",
            &cache,
            None,
            |target| {
                if target.file_name().and_then(|n| n.to_str()) == Some("second.jpg") {
                    Err("disk full in trash".to_string())
                } else {
                    Ok(())
                }
            },
        )
        .unwrap();

        assert_eq!(res.trashed_count, 1);
        assert_eq!(res.freed_bytes, 10);
        assert_eq!(res.skipped_count, 1);
        assert_eq!(res.errors.len(), 1);
        assert!(res.errors[0].contains("disk full in trash"));
    }
}
