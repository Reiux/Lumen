use std::collections::HashMap;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatugenStatus {
    pub supported: bool,
    pub available: bool,
    pub active_path: Option<String>,
    pub colors: Option<HashMap<String, String>>,
}

#[cfg(target_os = "linux")]
pub mod linux {
    use super::*;
    use std::fs;
    use std::io::Read;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
    use tauri::{AppHandle, Emitter};

    static WATCHER_RUNNING: AtomicBool = AtomicBool::new(false);
    static PREFER_DARK_MODE: AtomicBool = AtomicBool::new(true);

    pub fn set_prefer_dark_mode(prefer_dark: bool) {
        PREFER_DARK_MODE.store(prefer_dark, Ordering::SeqCst);
    }

    pub fn get_prefer_dark_mode() -> bool {
        PREFER_DARK_MODE.load(Ordering::SeqCst)
    }

    pub fn get_candidate_paths() -> Vec<PathBuf> {
        let mut paths = Vec::new();
        if let Ok(env_path) = std::env::var("MATUGEN_COLORS") {
            paths.push(PathBuf::from(env_path));
        }
        if let Ok(env_path) = std::env::var("MATUGEN_PALETTE") {
            paths.push(PathBuf::from(env_path));
        }
        if let Ok(home) = std::env::var("HOME") {
            let h = Path::new(&home);
            paths.push(h.join(".local/state/quickshell/user/generated/colors.json"));
            paths.push(h.join(".local/state/quickshell/user/generated/palette.json"));
            paths.push(h.join(".config/matugen/colors.json"));
            paths.push(h.join(".cache/matugen/colors.json"));
            paths.push(h.join(".local/share/matugen/colors.json"));
            paths.push(h.join(".cache/wal/colors.json"));
            paths.push(h.join(".local/state/quickshell/user/generated/color.txt"));
        }
        paths
    }

    #[allow(dead_code)]
    pub fn find_active_color_source() -> Option<(PathBuf, HashMap<String, String>)> {
        find_active_color_source_for_mode(true)
    }

    pub fn find_active_color_source_for_mode(
        prefer_dark: bool,
    ) -> Option<(PathBuf, HashMap<String, String>)> {
        for p in get_candidate_paths() {
            if p.is_file() {
                if let Some(colors) = parse_color_file_for_mode(&p, prefer_dark) {
                    if !colors.is_empty() {
                        return Some((p, colors));
                    }
                }
            }
        }
        // Fallback: If matugen CLI exists and wallpaper can be found
        if let Some(wallpaper) = find_wallpaper() {
            if let Some(colors) = generate_colors_from_wallpaper_for_mode(&wallpaper, prefer_dark) {
                return Some((wallpaper, colors));
            }
        }
        None
    }

    const MAX_COLOR_FILE_BYTES: u64 = 1024 * 1024; // 1 MiB

    pub(crate) fn is_valid_hex_color(s: &str) -> bool {
        let Some(hex) = s.strip_prefix('#') else {
            return false;
        };
        matches!(hex.len(), 3 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit())
    }

    fn read_file_bounded(path: &Path, max_bytes: u64) -> Option<String> {
        use std::io::Read;
        let meta = fs::metadata(path).ok()?;
        if !meta.is_file() || meta.len() > max_bytes {
            return None;
        }
        let file = fs::File::open(path).ok()?;
        let mut buf = Vec::new();
        file.take(max_bytes + 1).read_to_end(&mut buf).ok()?;
        if buf.len() as u64 > max_bytes {
            return None;
        }
        String::from_utf8(buf).ok()
    }

    #[allow(dead_code)]
    pub fn parse_color_file(path: &Path) -> Option<HashMap<String, String>> {
        parse_color_file_for_mode(path, true)
    }

    pub fn parse_color_file_for_mode(
        path: &Path,
        prefer_dark: bool,
    ) -> Option<HashMap<String, String>> {
        let content = read_file_bounded(path, MAX_COLOR_FILE_BYTES)?;
        if path.extension().and_then(|s| s.to_str()) == Some("txt") {
            let trimmed = content.trim();
            if is_valid_hex_color(trimmed) {
                let mut map = HashMap::new();
                map.insert("seed".to_string(), trimmed.to_string());
                map.insert("primary".to_string(), trimmed.to_string());
                return Some(map);
            }
            return None;
        }

        let val: serde_json::Value = serde_json::from_str(&content).ok()?;
        parse_json_colors_for_mode(&val, prefer_dark)
    }

    #[allow(dead_code)]
    pub fn parse_json_colors(val: &serde_json::Value) -> Option<HashMap<String, String>> {
        parse_json_colors_for_mode(val, true)
    }

    pub fn parse_json_colors_for_mode(
        val: &serde_json::Value,
        prefer_dark: bool,
    ) -> Option<HashMap<String, String>> {
        let mut map = HashMap::new();
        // Case 1: Raw matugen CLI output with { "colors": { "primary": { "default": { "color": "#..." } } } }
        if let Some(colors_obj) = val.get("colors").and_then(|v| v.as_object()) {
            for (key, color_val) in colors_obj {
                if let Some(hex) = extract_hex_from_matugen_node(color_val, prefer_dark) {
                    insert_color_aliases(&mut map, key, &hex);
                }
            }
        } else if let Some(obj) = val.as_object() {
            // Case 2: Flat JSON { "primary": "#...", "surface": "#..." }
            for (key, color_val) in obj {
                if let Some(hex) = color_val.as_str() {
                    let trimmed = hex.trim();
                    if is_valid_hex_color(trimmed) {
                        insert_color_aliases(&mut map, key, trimmed);
                    }
                }
            }
        }

        if map.is_empty() {
            None
        } else {
            Some(map)
        }
    }

    fn extract_hex_from_matugen_node(
        val: &serde_json::Value,
        prefer_dark: bool,
    ) -> Option<String> {
        if let Some(s) = val.as_str() {
            let trimmed = s.trim();
            if is_valid_hex_color(trimmed) {
                return Some(trimmed.to_string());
            }
        }
        let order = if prefer_dark {
            ["dark", "default", "light"]
        } else {
            ["light", "default", "dark"]
        };
        for key in order {
            if let Some(hex) = val
                .get(key)
                .and_then(|v| v.get("color"))
                .and_then(|s| s.as_str())
            {
                let trimmed = hex.trim();
                if is_valid_hex_color(trimmed) {
                    return Some(trimmed.to_string());
                }
            }
        }
        None
    }

    fn insert_color_aliases(map: &mut HashMap<String, String>, raw_key: &str, hex: &str) {
        if !is_valid_hex_color(hex) {
            return;
        }
        let clean_key = raw_key.trim_start_matches("--md-sys-color-").to_lowercase();
        if clean_key.is_empty()
            || clean_key.len() > 64
            || !clean_key
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        {
            return;
        }
        let underscored = clean_key.replace('-', "_");
        let hyphenated = clean_key.replace('_', "-");
        map.insert(underscored, hex.to_string());
        map.insert(hyphenated, hex.to_string());
    }

    pub fn find_wallpaper() -> Option<PathBuf> {
        if let Ok(home) = std::env::var("HOME") {
            let qs_wp = Path::new(&home).join(".local/state/quickshell/user/generated/wallpaper/path.txt");
            if qs_wp.is_file() {
                if let Some(txt) = read_file_bounded(&qs_wp, 4096) {
                    let p = PathBuf::from(txt.trim());
                    if p.is_file() {
                        return Some(p);
                    }
                }
            }
        }
        None
    }

    #[allow(dead_code)]
    pub fn generate_colors_from_wallpaper(wp: &Path) -> Option<HashMap<String, String>> {
        generate_colors_from_wallpaper_for_mode(wp, true)
    }

    const MATUGEN_COMMAND_TIMEOUT: Duration = Duration::from_secs(10);

    pub fn generate_colors_from_wallpaper_for_mode(
        wp: &Path,
        prefer_dark: bool,
    ) -> Option<HashMap<String, String>> {
        let dummy_cfg = tempfile::NamedTempFile::new().ok()?;
        fs::write(dummy_cfg.path(), "[config]\n\n[templates]\n").ok()?;
        let mut child = Command::new("matugen")
            .arg("-c")
            .arg(dummy_cfg.path())
            .args(["image", "-j", "hex", "--dry-run", "--"])
            .arg(wp)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;

        let stdout = child.stdout.take()?;
        let reader_handle = std::thread::spawn(move || -> Option<Vec<u8>> {
            let mut buf = Vec::new();
            stdout
                .take(MAX_COLOR_FILE_BYTES + 1)
                .read_to_end(&mut buf)
                .ok()?;
            if buf.len() as u64 > MAX_COLOR_FILE_BYTES {
                return None;
            }
            Some(buf)
        });

        let deadline = Instant::now() + MATUGEN_COMMAND_TIMEOUT;
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break Some(st),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        tracing::warn!(
                            "matugen timed out after {:?}; terminating subprocess",
                            MATUGEN_COMMAND_TIMEOUT
                        );
                        let _ = child.kill();
                        let _ = child.wait();
                        break None;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
            }
        };

        let Some(status) = status else {
            let _ = reader_handle.join();
            return None;
        };
        let stdout_bytes = reader_handle.join().ok().flatten()?;
        if status.success() {
            let parsed: serde_json::Value = serde_json::from_slice(&stdout_bytes).ok()?;
            return parse_json_colors_for_mode(&parsed, prefer_dark);
        }
        None
    }

    fn collect_watch_dirs() -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = Vec::new();
        let mut push_if_dir = |dir: PathBuf| {
            if dir.is_dir() && !dirs.contains(&dir) {
                dirs.push(dir);
            }
        };

        for p in get_candidate_paths() {
            if let Some(parent) = p.parent() {
                push_if_dir(parent.to_path_buf());
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            let h = Path::new(&home);
            push_if_dir(h.join(".local/state/quickshell/user/generated/wallpaper"));
            push_if_dir(h.join(".local/state/quickshell/user/generated"));
            push_if_dir(h.join(".config/matugen"));
        }
        dirs
    }

    pub fn init_watcher(app_handle: AppHandle) {
        if WATCHER_RUNNING.swap(true, Ordering::SeqCst) {
            return;
        }

        tauri::async_runtime::spawn(async move {
            let watch_dirs = tokio::task::spawn_blocking(collect_watch_dirs)
                .await
                .unwrap_or_default();

            if watch_dirs.is_empty() {
                tracing::info!("No matugen directory found to watch for dynamic theming");
                WATCHER_RUNNING.store(false, Ordering::SeqCst);
                return;
            }

            let (tx, mut rx) = tokio::sync::mpsc::channel::<()>(10);
            let mut watcher = match RecommendedWatcher::new(
                move |res: Result<Event, notify::Error>| {
                    if let Ok(event) = res {
                        if matches!(event.kind, EventKind::Create(_) | EventKind::Modify(_)) {
                            for path in event.paths {
                                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                                if name.ends_with(".json") || name.ends_with(".txt") {
                                    let _ = tx.try_send(());
                                    break;
                                }
                            }
                        }
                    }
                },
                notify::Config::default(),
            ) {
                Ok(w) => w,
                Err(e) => {
                    tracing::warn!("Failed to create Matugen watcher: {}", e);
                    WATCHER_RUNNING.store(false, Ordering::SeqCst);
                    return;
                }
            };

            let mut watched_dirs = Vec::new();
            for dir in &watch_dirs {
                match watcher.watch(dir, RecursiveMode::NonRecursive) {
                    Ok(()) => watched_dirs.push(dir.clone()),
                    Err(e) => {
                        tracing::warn!("Failed to watch Matugen directory {:?}: {}", dir, e);
                    }
                }
            }

            if watched_dirs.is_empty() {
                WATCHER_RUNNING.store(false, Ordering::SeqCst);
                return;
            }

            tracing::info!(
                "Starting Matugen dynamic theme watcher for: {:?}",
                watched_dirs
            );

            // Debounce loop
            while rx.recv().await.is_some() {
                tokio::time::sleep(Duration::from_millis(300)).await;
                while rx.try_recv().is_ok() {}

                if let Some((path, colors)) = tokio::task::spawn_blocking(|| {
                    find_active_color_source_for_mode(get_prefer_dark_mode())
                })
                .await
                .ok()
                .flatten()
                {
                    tracing::info!("Matugen dynamic colors updated from {:?}", path);
                    let _ = app_handle.emit("matugen:colors-changed", &colors);
                }
            }
            WATCHER_RUNNING.store(false, Ordering::SeqCst);
        });
    }
}

#[cfg(not(target_os = "linux"))]
pub mod non_linux {
    use super::*;

    pub fn get_status() -> MatugenStatus {
        MatugenStatus {
            supported: false,
            available: false,
            active_path: None,
            colors: None,
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn test_parse_flat_json_colors() {
        let json_str = r##"{
            "primary": "#CCC1E5",
            "surface": "#141216",
            "primary_container": "#332850"
        }"##;
        let val: serde_json::Value = serde_json::from_str(json_str).unwrap();
        let colors = linux::parse_json_colors(&val).expect("should parse colors");
        assert_eq!(colors.get("primary").unwrap(), "#CCC1E5");
        assert_eq!(colors.get("primary_container").unwrap(), "#332850");
        assert_eq!(colors.get("primary-container").unwrap(), "#332850");
        assert_eq!(colors.get("surface").unwrap(), "#141216");
    }

    #[test]
    fn test_parse_nested_matugen_cli_json() {
        let json_str = r##"{
            "colors": {
                "primary": {
                    "default": { "color": "#112233" },
                    "dark": { "color": "#445566" }
                },
                "surface": {
                    "dark": { "color": "#001122" }
                }
            }
        }"##;
        let val: serde_json::Value = serde_json::from_str(json_str).unwrap();
        let colors = linux::parse_json_colors(&val).expect("should parse colors");
        assert_eq!(colors.get("primary").unwrap(), "#445566");
        assert_eq!(colors.get("surface").unwrap(), "#001122");
    }

    #[test]
    fn test_parse_nested_matugen_cli_json_light_mode() {
        let json_str = r##"{
            "colors": {
                "primary": {
                    "light": { "color": "#AABBCC" },
                    "default": { "color": "#112233" },
                    "dark": { "color": "#445566" }
                },
                "secondary": {
                    "default": { "color": "#778899" },
                    "dark": { "color": "#223344" }
                },
                "surface": {
                    "dark": { "color": "#001122" }
                }
            }
        }"##;
        let val: serde_json::Value = serde_json::from_str(json_str).unwrap();
        let colors = linux::parse_json_colors_for_mode(&val, false).expect("should parse light colors");
        assert_eq!(colors.get("primary").unwrap(), "#AABBCC");
        assert_eq!(colors.get("secondary").unwrap(), "#778899");
        assert_eq!(colors.get("surface").unwrap(), "#001122");
    }

    #[test]
    fn test_hex_color_validation_and_size_cap() {
        assert!(linux::is_valid_hex_color("#abc"));
        assert!(linux::is_valid_hex_color("#112233"));
        assert!(linux::is_valid_hex_color("#112233AA"));
        assert!(!linux::is_valid_hex_color("112233"));
        assert!(!linux::is_valid_hex_color("#12"));
        assert!(!linux::is_valid_hex_color("#1234"));
        assert!(!linux::is_valid_hex_color("#1234567"));
        assert!(!linux::is_valid_hex_color("#gggggg"));
        assert!(!linux::is_valid_hex_color("#fff; background: url(https://evil)"));

        let malicious = serde_json::json!({
            "primary": "#112233; color: red",
            "surface": "#abcdef",
            "bad_len": "#12345"
        });
        let parsed = linux::parse_json_colors(&malicious).unwrap();
        assert!(!parsed.contains_key("primary"));
        assert!(!parsed.contains_key("bad_len"));
        assert_eq!(parsed.get("surface").unwrap(), "#abcdef");

        let dir = tempfile::tempdir().unwrap();
        let oversized = dir.path().join("colors.json");
        let payload = " ".repeat(1024 * 1024 + 64);
        std::fs::write(&oversized, payload).unwrap();
        assert!(linux::parse_color_file(&oversized).is_none());
    }

    #[test]
    fn test_prefer_dark_mode_toggle_for_watcher() {
        let initial = linux::get_prefer_dark_mode();
        linux::set_prefer_dark_mode(false);
        assert!(!linux::get_prefer_dark_mode());
        linux::set_prefer_dark_mode(true);
        assert!(linux::get_prefer_dark_mode());
        linux::set_prefer_dark_mode(initial);
    }

    #[test]
    fn test_rejects_invalid_color_keys() {
        let long_key = "a".repeat(65);
        let json_val = serde_json::json!({
            "primary": "#112233",
            "--md-sys-color-on_surface": "#445566",
            "": "#112233",
            "bad key!": "#112233",
            "bad;css:injection": "#112233",
            "bad.key": "#112233",
            long_key: "#112233",
        });
        let parsed = linux::parse_json_colors(&json_val).unwrap();
        assert_eq!(parsed.get("primary").unwrap(), "#112233");
        assert_eq!(parsed.get("on_surface").unwrap(), "#445566");
        assert_eq!(parsed.get("on-surface").unwrap(), "#445566");
        assert!(!parsed.contains_key(""));
        assert!(!parsed.contains_key("bad key!"));
        assert!(!parsed.contains_key("bad;css:injection"));
        assert!(!parsed.contains_key("bad.key"));
        assert!(!parsed.contains_key(&"a".repeat(65)));
    }
}
