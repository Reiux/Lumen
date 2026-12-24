#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::env;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use flate2::read::GzDecoder;
use serde::Serialize;
use tar::Archive;
use tauri::{AppHandle, Window};
use tauri_plugin_dialog::DialogExt;

static OPERATION_IN_PROGRESS: AtomicBool = AtomicBool::new(false);
static LAST_INSTALLED_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

struct OperationGuard;

impl OperationGuard {
    fn try_acquire() -> Result<Self, String> {
        if OPERATION_IN_PROGRESS
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("Another setup operation is already in progress.".to_string());
        }
        Ok(Self)
    }
}

impl Drop for OperationGuard {
    fn drop(&mut self) {
        OPERATION_IN_PROGRESS.store(false, Ordering::SeqCst);
    }
}

fn set_last_installed_dir(dir: Option<PathBuf>) {
    if let Ok(mut guard) = LAST_INSTALLED_DIR.lock() {
        *guard = dir;
    }
}

fn get_last_installed_dir() -> Option<PathBuf> {
    LAST_INSTALLED_DIR.lock().ok().and_then(|g| g.clone())
}

const EMBEDDED_PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.tar.gz"));
#[cfg(windows)]
const WINDOWS_NOTIFICATION_ICON_PNG: &[u8] = include_bytes!("../../lumen-tauri/icons/128x128.png");

const IS_DEV_CHANNEL: bool = cfg!(debug_assertions);
const APP_DISPLAY_NAME: &str = if IS_DEV_CHANNEL { "Lumen Dev" } else { "Lumen" };
#[cfg(windows)]
const APP_AUMID: &str = if IS_DEV_CHANNEL { "com.reiux.lumen.dev" } else { "com.reiux.lumen" };
#[cfg(windows)]
const UNINSTALL_REG_KEY_NAME: &str = if IS_DEV_CHANNEL { "LumenDev" } else { "Lumen" };
#[cfg(windows)]
const SHORTCUT_FILENAME: &str = if IS_DEV_CHANNEL { "Lumen Dev.lnk" } else { "Lumen.lnk" };
#[cfg(windows)]
const STARTUP_REG_VALUE_NAME: &str = if IS_DEV_CHANNEL { "Lumen Dev" } else { "Lumen" };
#[cfg(windows)]
const CONTEXT_MENU_REG_KEY_NAME: &str = if IS_DEV_CHANNEL { "UploadWithLumenDev" } else { "UploadWithLumen" };
#[cfg(windows)]
const INSTALL_DIR_NAME_WIN: &str = if IS_DEV_CHANNEL { "Lumen Dev" } else { "Lumen" };
#[cfg(unix)]
const INSTALL_DIR_NAME_UNIX: &str = if IS_DEV_CHANNEL { "Lumen-dev" } else { "Lumen" };
const CONFIG_DIR_NAME: &str = if IS_DEV_CHANNEL { "lumen-dev" } else { "lumen" };
#[cfg(windows)]
const WINDOWS_MAIN_EXE_NAME: &str = if IS_DEV_CHANNEL { "Lumen-dev.exe" } else { "Lumen.exe" };

fn channel_install_dir_name() -> &'static str {
    #[cfg(windows)]
    {
        INSTALL_DIR_NAME_WIN
    }
    #[cfg(not(windows))]
    {
        INSTALL_DIR_NAME_UNIX
    }
}

fn is_dedicated_lumen_folder_name(name: &str) -> bool {
    name.eq_ignore_ascii_case(channel_install_dir_name())
        || name.eq_ignore_ascii_case("lumen")
        || name.eq_ignore_ascii_case("lumen dev")
        || name.eq_ignore_ascii_case("lumen-dev")
        || name.eq_ignore_ascii_case("gotohp")
}

fn ensure_dedicated_install_subdir(selected: &Path) -> PathBuf {
    let raw = selected.to_string_lossy();
    let trimmed = raw.trim().trim_end_matches(['/', '\\']);
    let last_component = trimmed.rsplit(['/', '\\']).next().unwrap_or("");
    if !last_component.is_empty() && is_dedicated_lumen_folder_name(last_component) {
        selected.to_path_buf()
    } else {
        selected.join(channel_install_dir_name())
    }
}

#[derive(Serialize)]
pub struct SetupInfo {
    pub is_uninstall: bool,
    pub is_installed: bool,
    pub is_update: bool,
    pub is_dev: bool,
    pub app_name: String,
    pub installed_version: String,
    pub current_version: String,
    pub default_path: String,
    pub config_path: String,
}

#[derive(Debug, Clone, Default)]
struct InstalledAppInfo {
    dir: PathBuf,
    version: String,
    #[allow(dead_code)]
    is_nsis: bool,
}

fn app_binary_names() -> &'static [&'static str] {
    #[cfg(windows)]
    {
        if IS_DEV_CHANNEL {
            &["Lumen-dev.exe", "lumen-dev.exe"]
        } else {
            &["Lumen.exe", "lumen.exe"]
        }
    }
    #[cfg(not(windows))]
    {
        if IS_DEV_CHANNEL {
            &["Lumen-dev", "lumen-dev", "Lumen", "lumen"]
        } else {
            &["Lumen", "lumen"]
        }
    }
}

fn find_app_binary(dir: &Path) -> Option<PathBuf> {
    app_binary_names()
        .iter()
        .map(|name| dir.join(name))
        .find(|p| p.is_file())
}

fn uninstaller_filename() -> &'static str {
    #[cfg(windows)]
    {
        "uninstall.exe"
    }
    #[cfg(not(windows))]
    {
        "uninstall"
    }
}

fn parse_semver(s: &str) -> (Vec<u32>, Option<String>) {
    let trimmed = s.trim().trim_start_matches(['v', 'V']);
    let without_build = trimmed.split('+').next().unwrap_or("");
    let (core_str, pre) = match without_build.split_once('-') {
        Some((c, p)) => (c, (!p.trim().is_empty()).then(|| p.trim().to_string())),
        None => (without_build, None),
    };
    let mut core: Vec<u32> = core_str
        .split('.')
        .map(|part| part.parse::<u32>().unwrap_or(0))
        .collect();
    while core.len() < 3 {
        core.push(0);
    }
    (core, pre)
}

fn is_older_version(installed: &str, current: &str) -> bool {
    let (inst_core, inst_pre) = parse_semver(installed);
    let (cur_core, cur_pre) = parse_semver(current);
    if inst_core != cur_core {
        return inst_core < cur_core;
    }
    match (inst_pre, cur_pre) {
        (Some(_), None) => true,
        (None, Some(_)) => false,
        (Some(ip), Some(cp)) => ip < cp,
        (None, None) => false,
    }
}

#[cfg(any(windows, test))]
fn extract_exe_path_from_uninstall_string(uninst_str: &str) -> PathBuf {
    let clean = uninst_str.trim().trim_matches('"');
    let exe_part = if let Some(idx) = clean.to_ascii_lowercase().find(".exe") {
        &clean[..idx + 4]
    } else {
        clean
    };
    PathBuf::from(exe_part.trim().trim_matches('"'))
}

#[cfg(windows)]
fn extract_dir_from_reg_key(key: &winreg::RegKey) -> Option<PathBuf> {
    if let Ok(loc) = key.get_value::<String, _>("InstallLocation") {
        let clean = loc.trim().trim_matches('"');
        if !clean.is_empty() {
            let p = PathBuf::from(clean);
            if p.exists() {
                return Some(p);
            }
        }
    }
    if let Ok(uninst_str) = key.get_value::<String, _>("UninstallString") {
        let p = extract_exe_path_from_uninstall_string(&uninst_str);
        if let Some(parent) = p.parent() {
            if parent.exists() {
                return Some(parent.to_path_buf());
            }
        }
    }
    if let Ok(icon) = key.get_value::<String, _>("DisplayIcon") {
        let clean = icon.trim().trim_matches('"');
        let icon_part = clean.split(',').next().unwrap_or(clean).trim().trim_matches('"');
        let p = PathBuf::from(icon_part);
        if let Some(parent) = p.parent() {
            if parent.exists() {
                return Some(parent.to_path_buf());
            }
        }
    }
    None
}

#[cfg(windows)]
fn get_hkcu_modern_install() -> Option<(PathBuf, String)> {
    use winreg::enums::*;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let uninstall_root = hkcu
        .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall")
        .ok()?;
    let app_key = uninstall_root.open_subkey(UNINSTALL_REG_KEY_NAME).ok()?;
    let version = app_key
        .get_value::<String, _>("DisplayVersion")
        .unwrap_or_default();
    let dir = extract_dir_from_reg_key(&app_key)?;
    if !is_safe_dedicated_install_dir(&dir) || check_not_symlink_or_reparse(&dir).is_err() {
        return None;
    }
    let (_, trusted_pf_roots) = get_trusted_program_files_roots();
    if let Ok(canon) = dir.canonicalize() {
        let clean = PathBuf::from(strip_windows_verbatim_prefix(&canon.to_string_lossy()));
        if !is_safe_dedicated_install_dir(&clean)
            || check_not_symlink_or_reparse(&canon).is_err()
            || trusted_pf_roots
                .iter()
                .any(|root| is_under_root_boundary(&clean, Path::new(root)))
        {
            return None;
        }
    } else if trusted_pf_roots
        .iter()
        .any(|root| is_under_root_boundary(&dir, Path::new(root)))
    {
        return None;
    }
    Some((dir, version))
}

#[cfg(windows)]
fn is_modern_v2_dir(candidate: &Path, modern: Option<&(PathBuf, String)>) -> bool {
    if candidate.join("wails.json").is_file() {
        return false;
    }
    if let Some((modern_dir, ver)) = modern {
        if !ver.is_empty() && !is_older_version(ver, "2.0.0") {
            let same_dir = candidate
                .canonicalize()
                .ok()
                .zip(modern_dir.canonicalize().ok())
                .map(|(a, b)| a == b)
                .unwrap_or_else(|| candidate == modern_dir.as_path());
            if same_dir {
                return true;
            }
        }
    }
    false
}

fn get_legacy_nsis_info() -> Option<InstalledAppInfo> {
    // Dev channel is strictly isolated from release installs and must never
    // detect, update, or remove a legacy v1.x NSIS release installation.
    if IS_DEV_CHANNEL {
        return None;
    }

    let current_exe_dir = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .and_then(|d| d.canonicalize().ok());

    #[cfg(windows)]
    {
        use winreg::enums::*;
        use winreg::RegKey;

        let hkcu_modern = get_hkcu_modern_install();
        let (trusted_root_dirs, trusted_roots) = get_trusted_program_files_roots();

        let is_current_dir = |candidate: &Path| -> bool {
            if let Some(ref cur) = current_exe_dir {
                if let Ok(canon) = candidate.canonicalize() {
                    return canon == *cur;
                }
            }
            false
        };

        // 1. Direct scan of OS-verified Program Files folders FIRST (never process env vars)
        for pf_root in &trusted_root_dirs {
            let candidates = [
                pf_root.join("Reiux").join("Lumen"),
                pf_root.join("Lumen"),
                pf_root.join("gotohp"),
            ];
            for candidate in candidates {
                if !candidate.is_dir()
                    || check_not_symlink_or_reparse(&candidate).is_err()
                    || is_modern_v2_dir(&candidate, hkcu_modern.as_ref())
                {
                    continue;
                }
                if let Ok(canon) = candidate.canonicalize() {
                    let clean = PathBuf::from(strip_windows_verbatim_prefix(&canon.to_string_lossy()));
                    if is_modern_v2_dir(&clean, hkcu_modern.as_ref())
                        || is_current_dir(&clean)
                    {
                        continue;
                    }
                    let has_marker = has_legacy_nsis_marker(&clean);
                    if is_exact_legacy_program_files_subpath(&clean.to_string_lossy(), &trusted_roots)
                        && is_verified_legacy_dir_candidate(&clean.to_string_lossy(), &trusted_roots, has_marker)
                    {
                        return Some(InstalledAppInfo {
                            dir: clean,
                            version: "1.0.1".to_string(),
                            is_nsis: true,
                        });
                    }
                }
            }
        }

        // 2a. Scan HKLM and WOW6432Node Uninstall registry keys for legacy Go NSIS installs
        let hklm_hives = [
            "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
            "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
        ];
        let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
        for subpath in hklm_hives {
            if let Ok(uninstall_root) = hklm.open_subkey(subpath) {
                for key_name in uninstall_root.enum_keys().filter_map(|r| r.ok()) {
                    let lower_key = key_name.to_lowercase();
                    let is_legacy_key = lower_key == "reiuxlumen"
                        || lower_key == "reiux lumen"
                        || lower_key == "gotohp"
                        || lower_key == "lumen";

                    if !is_legacy_key {
                        continue;
                    }
                    if let Ok(app_key) = uninstall_root.open_subkey(&key_name) {
                        let version: String = app_key.get_value("DisplayVersion").unwrap_or_default();
                        let found_ver = if version.is_empty() { "1.0.1".to_string() } else { version };
                        if let Some(p) = extract_dir_from_reg_key(&app_key) {
                            if p.is_dir() && check_not_symlink_or_reparse(&p).is_ok() {
                                if let Ok(canon) = p.canonicalize() {
                                    let clean = PathBuf::from(strip_windows_verbatim_prefix(&canon.to_string_lossy()));
                                    let has_marker = has_legacy_nsis_marker(&clean);
                                    if !is_current_dir(&clean)
                                        && !is_modern_v2_dir(&clean, hkcu_modern.as_ref())
                                        && is_exact_legacy_program_files_subpath(&clean.to_string_lossy(), &trusted_roots)
                                        && is_verified_legacy_dir_candidate(&clean.to_string_lossy(), &trusted_roots, has_marker)
                                    {
                                        return Some(InstalledAppInfo {
                                            dir: clean,
                                            version: found_ver,
                                            is_nsis: true,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // 2b. HKCU legacy entries are strictly scoped to user-local LocalAppData paths
        // and never authorize Program Files inspection or elevated deletion.
        if let Some(local_appdata_root) = get_trusted_local_appdata_root() {
            let local_root_str = local_appdata_root.to_string_lossy().to_string();
            let hkcu = RegKey::predef(HKEY_CURRENT_USER);
            if let Ok(uninstall_root) = hkcu.open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall") {
                for key_name in uninstall_root.enum_keys().filter_map(|r| r.ok()) {
                    let lower_key = key_name.to_lowercase();
                    if lower_key != "reiuxlumen" && lower_key != "reiux lumen" && lower_key != "gotohp" {
                        continue;
                    }
                    if let Ok(app_key) = uninstall_root.open_subkey(&key_name) {
                        let version: String = app_key.get_value("DisplayVersion").unwrap_or_default();
                        let found_ver = if version.is_empty() { "1.0.1".to_string() } else { version };
                        if let Some(p) = extract_dir_from_reg_key(&app_key) {
                            if p.is_dir() && check_not_symlink_or_reparse(&p).is_ok() {
                                if let Ok(canon) = p.canonicalize() {
                                    let clean = PathBuf::from(strip_windows_verbatim_prefix(&canon.to_string_lossy()));
                                    let has_marker = has_legacy_nsis_marker(&clean);
                                    if !is_current_dir(&clean)
                                        && !is_modern_v2_dir(&clean, hkcu_modern.as_ref())
                                        && is_verified_user_local_legacy_dir(
                                            &clean.to_string_lossy(),
                                            &local_root_str,
                                            has_marker,
                                        )
                                    {
                                        return Some(InstalledAppInfo {
                                            dir: clean,
                                            version: found_ver,
                                            is_nsis: true,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // 3. Fallback: check OS-verified All-Users Start Menu and Public Desktop shortcuts
        let find_verified_pf_legacy = || -> Option<PathBuf> {
            for pf_root in &trusted_root_dirs {
                for sub in &["Reiux\\Lumen", "Lumen", "gotohp"] {
                    let c = pf_root.join(sub);
                    if !c.is_dir() || check_not_symlink_or_reparse(&c).is_err() {
                        continue;
                    }
                    if let Ok(canon) = c.canonicalize() {
                        let clean = PathBuf::from(strip_windows_verbatim_prefix(&canon.to_string_lossy()));
                        let has_marker = has_legacy_nsis_marker(&clean);
                        if !is_modern_v2_dir(&clean, hkcu_modern.as_ref())
                            && is_exact_legacy_program_files_subpath(&clean.to_string_lossy(), &trusted_roots)
                            && is_verified_legacy_dir_candidate(&clean.to_string_lossy(), &trusted_roots, has_marker)
                        {
                            return Some(clean);
                        }
                    }
                }
            }
            None
        };

        if let Some(pd) = get_trusted_program_data_dir() {
            for lnk_name in &["Lumen.lnk", "gotohp.lnk"] {
                let start_lnk = pd
                    .join("Microsoft")
                    .join("Windows")
                    .join("Start Menu")
                    .join("Programs")
                    .join(lnk_name);
                if is_regular_non_reparse_file(&start_lnk) {
                    if let Some(found_dir) = find_verified_pf_legacy() {
                        return Some(InstalledAppInfo {
                            dir: found_dir,
                            version: "1.0.1".to_string(),
                            is_nsis: true,
                        });
                    }
                }
            }
        }
        if let Some(public_desktop) = get_trusted_public_desktop_dir() {
            for lnk_name in &["Lumen.lnk", "gotohp.lnk"] {
                let desktop_lnk = public_desktop.join(lnk_name);
                if is_regular_non_reparse_file(&desktop_lnk) {
                    if let Some(found_dir) = find_verified_pf_legacy() {
                        return Some(InstalledAppInfo {
                            dir: found_dir,
                            version: "1.0.1".to_string(),
                            is_nsis: true,
                        });
                    }
                }
            }
        }
    }
    let _ = current_exe_dir;
    None
}

fn get_modern_installed_info() -> Option<InstalledAppInfo> {
    get_modern_installed_info_with_opts(is_uninstall_invocation())
}

fn has_any_modern_install_marker(dir: &Path) -> bool {
    if !is_safe_dedicated_install_dir(dir) || check_not_symlink_or_reparse(dir).is_err() {
        return false;
    }
    #[cfg(windows)]
    {
        find_app_binary(dir).is_some()
            || dir.join("lumen-cli.exe").is_file()
            || dir.join("uninstall.exe").is_file()
    }
    #[cfg(not(windows))]
    {
        find_app_binary(dir).is_some()
            || dir.join("lumen-cli").is_file()
            || dir.join("uninstall").is_file()
    }
}

fn get_modern_installed_info_with_opts(include_current_dir: bool) -> Option<InstalledAppInfo> {
    let current_exe_dir = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .and_then(|d| d.canonicalize().ok());

    #[cfg(windows)]
    {
        if let Some((p, version)) = get_hkcu_modern_install() {
            let has_bin = find_app_binary(&p).is_some();
            let has_partial = include_current_dir && has_any_modern_install_marker(&p);
            if has_bin || has_partial {
                if !include_current_dir {
                    if let Some(ref cur) = current_exe_dir {
                        if let Ok(canon) = p.canonicalize() {
                            if canon == *cur {
                                return None;
                            }
                        }
                    }
                }
                return Some(InstalledAppInfo {
                    dir: p,
                    version,
                    is_nsis: false,
                });
            }
        }
    }

    if let Ok(default_dir) = get_default_install_dir() {
        if find_app_binary(&default_dir).is_some()
            || (include_current_dir && has_any_modern_install_marker(&default_dir))
        {
            let mut matches_current = false;
            if let Some(ref cur) = current_exe_dir {
                if let Ok(canon_default) = default_dir.canonicalize() {
                    if canon_default == *cur {
                        matches_current = true;
                    }
                }
            }
            if include_current_dir || !matches_current {
                return Some(InstalledAppInfo {
                    dir: default_dir,
                    version: String::new(),
                    is_nsis: false,
                });
            }
            return None;
        }
    }

    if include_current_dir {
        if let Some(ref cur) = current_exe_dir {
            if has_any_modern_install_marker(cur) {
                return Some(InstalledAppInfo {
                    dir: cur.clone(),
                    version: String::new(),
                    is_nsis: false,
                });
            }
        }
    }
    None
}

fn get_installed_info() -> Option<InstalledAppInfo> {
    get_legacy_nsis_info().or_else(get_modern_installed_info)
}

fn get_installed_dir() -> Option<PathBuf> {
    get_installed_info().map(|info| info.dir)
}

fn check_if_installed(install_dir: &Path) -> bool {
    let current_exe_dir = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .and_then(|d| d.canonicalize().ok());

    if install_dir.is_absolute() && find_app_binary(install_dir).is_some() {
        if let Ok(canon_target) = install_dir.canonicalize() {
            if let Some(ref cur) = current_exe_dir {
                if canon_target != *cur {
                    return true;
                }
            } else {
                return true;
            }
        }
    }
    if let Some(installed) = get_installed_dir() {
        if find_app_binary(&installed).is_some() {
            return true;
        }
    }
    false
}

fn get_config_display_path() -> String {
    #[cfg(windows)]
    {
        if let Ok(appdata) = env::var("APPDATA") {
            return format!("{}\\{}", appdata, CONFIG_DIR_NAME);
        }
        format!("%APPDATA%\\{}", CONFIG_DIR_NAME)
    }
    #[cfg(target_os = "macos")]
    {
        format!("~/Library/Application Support/{}", CONFIG_DIR_NAME)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        format!("~/.config/{}", CONFIG_DIR_NAME)
    }
}

fn is_uninstall_invocation() -> bool {
    let args: Vec<String> = env::args().collect();
    if args.iter().any(|a| a == "--uninstall" || a == "-u") {
        return true;
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(stem) = exe.file_stem() {
            let stem_str = stem.to_string_lossy().to_lowercase();
            if stem_str.contains("uninstall") {
                return true;
            }
        }
    }
    false
}

#[cfg(unix)]
fn default_unix_install_dir_from_home(home: Option<&str>) -> Result<PathBuf, String> {
    let home = home
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .ok_or_else(|| {
            "HOME environment variable is not set. Set HOME or specify an explicit install directory (--dir).".to_string()
        })?;
    let home_path = Path::new(home);
    if !home_path.is_absolute() {
        return Err(format!(
            "HOME environment variable must be an absolute path (got '{}'). Set HOME or specify an explicit install directory (--dir).",
            home
        ));
    }
    Ok(home_path
        .join(".local")
        .join("share")
        .join(INSTALL_DIR_NAME_UNIX))
}

fn get_default_install_dir() -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        if let Some(local_appdata) = get_trusted_local_appdata_root() {
            return Ok(local_appdata
                .join("Programs")
                .join(INSTALL_DIR_NAME_WIN));
        }
        let (roots, _) = get_trusted_program_files_roots();
        if let Some(pf_root) = roots.first() {
            return Ok(pf_root.join(INSTALL_DIR_NAME_WIN));
        }
        Err("LOCALAPPDATA is not set and no verified system Program Files directory was found.".to_string())
    }

    #[cfg(unix)]
    {
        default_unix_install_dir_from_home(env::var("HOME").ok().as_deref())
    }
}

fn installer_app_version() -> String {
    if cfg!(debug_assertions) {
        format!("{}-dev", env!("CARGO_PKG_VERSION"))
    } else {
        env!("CARGO_PKG_VERSION").to_string()
    }
}

#[tauri::command]
fn get_setup_info() -> Result<SetupInfo, String> {
    let is_uninstall = is_uninstall_invocation();
    let current_version = installer_app_version();
    let default_dir = get_default_install_dir()?;
    let legacy_nsis = get_legacy_nsis_info();
    let modern_installed = get_modern_installed_info();
    let default_installed = check_if_installed(&default_dir);

    let is_installed = legacy_nsis.is_some() || modern_installed.is_some() || default_installed;
    let mut is_update = false;
    let mut installed_version = String::new();
    let mut default_path = default_dir.to_string_lossy().to_string();

    if let Some(ref legacy) = legacy_nsis {
        // Legacy NSIS install is always upgraded and migrated to modern per-user Rust install
        is_update = true;
        installed_version = if legacy.version.is_empty() {
            "1.0.1".to_string()
        } else {
            legacy.version.clone()
        };
        default_path = default_dir.to_string_lossy().to_string();
    } else if let Some(ref modern) = modern_installed {
        installed_version = modern.version.clone();
        if modern.version.is_empty() || is_older_version(&modern.version, &current_version) {
            is_update = true;
        }
        default_path = modern.dir.to_string_lossy().to_string();
    }

    let config_path = get_config_display_path();

    Ok(SetupInfo {
        is_uninstall,
        is_installed,
        is_update,
        is_dev: IS_DEV_CHANNEL,
        app_name: APP_DISPLAY_NAME.to_string(),
        installed_version,
        current_version,
        default_path,
        config_path,
    })
}

#[tauri::command]
async fn pick_directory(app: AppHandle) -> Result<Option<String>, String> {
    use tokio::sync::oneshot;
    let (tx, rx) = oneshot::channel();
    app.dialog()
        .file()
        .pick_folder(move |path| {
            let res = path.map(|p| {
                let pb = PathBuf::from(p.to_string());
                ensure_dedicated_install_subdir(&pb)
                    .to_string_lossy()
                    .to_string()
            });
            let _ = tx.send(res);
        });
    Ok(rx.await.unwrap_or(None))
}

fn is_explicit_absolute_path_str(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    (raw.starts_with('/') && !raw.starts_with("//") && !raw.starts_with("/\\"))
        || (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes[2] == b'/' || bytes[2] == b'\\'))
}

fn strip_windows_verbatim_prefix(raw: &str) -> String {
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\").or_else(|| raw.strip_prefix("//?/UNC/")) {
        return format!(r"\\{}", unc);
    }
    if let Some(rest) = raw.strip_prefix(r"\\?\").or_else(|| raw.strip_prefix("//?/")) {
        return rest.to_string();
    }
    raw.to_string()
}

#[cfg(any(windows, test))]
fn normalize_trusted_win_root(root: &str) -> String {
    let cleaned = strip_windows_verbatim_prefix(root).replace('/', "\\").to_lowercase();
    let trimmed = cleaned.trim_end_matches('\\');
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("{}\\", trimmed)
    }
}

#[cfg(any(windows, test))]
fn is_dev_channel_folder_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("lumen dev")
        || name.eq_ignore_ascii_case("lumen-dev")
        || name.eq_ignore_ascii_case("lumendev")
}

#[cfg(any(windows, test))]
fn is_legacy_release_folder_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("lumen") || name.eq_ignore_ascii_case("gotohp")
}

#[cfg(any(windows, test))]
fn is_under_root_boundary(candidate: &Path, root: &Path) -> bool {
    let norm_root = normalize_trusted_win_root(&root.to_string_lossy());
    if norm_root.is_empty() {
        return false;
    }
    let norm_cand = strip_windows_verbatim_prefix(&candidate.to_string_lossy())
        .replace('/', "\\")
        .to_lowercase();
    norm_cand.starts_with(&norm_root)
}

#[cfg(any(windows, test))]
fn legacy_relative_suffix<'a>(normalized_lower_cand: &'a str, trusted_roots: &[String]) -> Option<&'a str> {
    for root in trusted_roots {
        let norm_root = normalize_trusted_win_root(root);
        if !norm_root.is_empty() {
            if let Some(rest) = normalized_lower_cand.strip_prefix(&norm_root) {
                return Some(rest.trim_end_matches('\\'));
            }
        }
    }
    None
}

#[cfg(any(windows, test))]
fn is_exact_legacy_program_files_subpath(canon_str_raw: &str, trusted_roots: &[String]) -> bool {
    let cleaned = strip_windows_verbatim_prefix(canon_str_raw);
    if !is_safe_dedicated_install_dir(Path::new(&cleaned)) {
        return false;
    }
    let normalized = cleaned.replace('/', "\\").to_lowercase();
    matches!(
        legacy_relative_suffix(&normalized, trusted_roots),
        Some("reiux\\lumen") | Some("lumen") | Some("gotohp")
    )
}

#[cfg(any(windows, test))]
fn is_verified_user_local_legacy_dir(
    canon_str_raw: &str,
    local_appdata_root: &str,
    has_legacy_marker: bool,
) -> bool {
    if !has_legacy_marker {
        return false;
    }
    let cleaned = strip_windows_verbatim_prefix(canon_str_raw);
    let cleaned_path = PathBuf::from(&cleaned);
    if !is_safe_dedicated_install_dir(&cleaned_path) {
        return false;
    }
    let normalized = cleaned.replace('/', "\\").to_lowercase();
    let roots = [local_appdata_root.to_string()];
    let Some(rel) = legacy_relative_suffix(&normalized, &roots) else {
        return false;
    };
    let segments: Vec<&str> = rel.split('\\').filter(|s| !s.is_empty()).collect();
    if segments.is_empty()
        || segments
            .iter()
            .any(|seg| *seg == "." || *seg == ".." || is_dev_channel_folder_name(seg))
    {
        return false;
    }
    is_legacy_release_folder_name(segments[segments.len() - 1])
}

#[cfg(any(windows, test))]
fn is_verified_legacy_dir_candidate(
    canon_str_raw: &str,
    trusted_roots: &[String],
    has_legacy_marker: bool,
) -> bool {
    if !has_legacy_marker {
        return false;
    }
    let cleaned = strip_windows_verbatim_prefix(canon_str_raw);
    let cleaned_path = PathBuf::from(&cleaned);
    if !is_safe_dedicated_install_dir(&cleaned_path) {
        return false;
    }
    let normalized = cleaned.replace('/', "\\").to_lowercase();
    let Some(rel) = legacy_relative_suffix(&normalized, trusted_roots) else {
        return false;
    };
    let segments: Vec<&str> = rel.split('\\').filter(|s| !s.is_empty()).collect();
    if segments.is_empty()
        || segments
            .iter()
            .any(|seg| *seg == "." || *seg == ".." || is_dev_channel_folder_name(seg))
    {
        return false;
    }
    is_legacy_release_folder_name(segments[segments.len() - 1])
}

fn normalize_path(path: &Path) -> PathBuf {
    let raw = strip_windows_verbatim_prefix(&path.to_string_lossy());
    let s = raw.replace('\\', "/");
    let bytes = s.as_bytes();
    let has_drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    let has_unc = s.starts_with("//");
    let has_root = !has_drive && s.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    let mut drive_prefix: Option<&str> = None;

    for (i, part) in s.split('/').enumerate() {
        if part.is_empty() || part == "." {
            continue;
        }
        if i == 0 && has_drive {
            drive_prefix = Some(part);
            continue;
        }
        if part == ".." {
            parts.pop();
        } else {
            parts.push(part);
        }
    }

    let res = if let Some(drv) = drive_prefix {
        if parts.is_empty() {
            format!("{}/", drv)
        } else {
            format!("{}/{}", drv, parts.join("/"))
        }
    } else if has_unc {
        format!("//{}", parts.join("/"))
    } else if has_root {
        format!("/{}", parts.join("/"))
    } else {
        parts.join("/")
    };
    PathBuf::from(res)
}

fn is_safe_dedicated_install_dir(dir: &Path) -> bool {
    let orig = dir.to_string_lossy();
    let orig_slashes_upper = orig.replace('\\', "/").to_ascii_uppercase();
    if orig_slashes_upper.starts_with("//./")
        || orig_slashes_upper.starts_with("//?/GLOBALROOT")
        || orig_slashes_upper.starts_with("//?/UNC/")
    {
        return false;
    }

    let raw = strip_windows_verbatim_prefix(&orig);
    if raw.starts_with("\\\\") || raw.starts_with("//") {
        return false;
    }
    if !is_explicit_absolute_path_str(&raw) {
        return false;
    }

    let clean = normalize_path(Path::new(&raw));
    let path_str = clean.to_string_lossy();
    let normalized = path_str.replace('\\', "/");
    let trimmed = normalized.trim_end_matches('/');

    let parts: Vec<&str> = trimmed.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() < 2 {
        // Must have at least a parent/drive and a folder name (cannot be /, C:, or /Lumen)
        return false;
    }

    let folder_name = parts[parts.len() - 1];
    if !is_dedicated_lumen_folder_name(folder_name) {
        return false;
    }

    #[cfg(windows)]
    {
        for var in &["USERPROFILE", "APPDATA", "LOCALAPPDATA", "ProgramFiles", "ProgramFiles(x86)", "SystemRoot"] {
            if let Ok(val) = env::var(var) {
                let norm_val = val.replace('\\', "/");
                if trimmed.eq_ignore_ascii_case(norm_val.trim_end_matches('/')) {
                    return false;
                }
            }
        }
        let (_, trusted_pf_roots) = get_trusted_program_files_roots();
        for pf_root in trusted_pf_roots {
            let norm_pf = pf_root.replace('\\', "/");
            if trimmed.eq_ignore_ascii_case(norm_pf.trim_end_matches('/')) {
                return false;
            }
        }
        let mut sysroots = vec![get_os_windows_dir().to_string_lossy().to_string()];
        if let Ok(sysroot) = env::var("SystemRoot") {
            sysroots.push(sysroot);
        }
        let lower_trimmed = trimmed.to_lowercase();
        for sysroot in sysroots {
            let norm_sr = strip_windows_verbatim_prefix(&sysroot).replace('\\', "/").to_lowercase();
            let sr_trimmed = norm_sr.trim_end_matches('/');
            if !sr_trimmed.is_empty()
                && (lower_trimmed == sr_trimmed || lower_trimmed.starts_with(&format!("{}/", sr_trimmed)))
            {
                return false;
            }
        }
        if let Ok(userprofile) = env::var("USERPROFILE") {
            let norm_up = userprofile.replace('\\', "/");
            let up_trimmed = norm_up.trim_end_matches('/');
            for sub in &["Desktop", "Downloads", "Documents", "Pictures", "Videos", "Music"] {
                let sensitive = format!("{}/{}", up_trimmed, sub);
                if trimmed.eq_ignore_ascii_case(&sensitive) {
                    return false;
                }
            }
        }
    }

    #[cfg(unix)]
    {
        for sys_dir in &[
            "/etc", "/usr", "/bin", "/sbin", "/lib", "/lib64", "/var", "/boot", "/sys", "/proc", "/dev", "/root",
        ] {
            if trimmed == *sys_dir || trimmed.starts_with(&format!("{}/", sys_dir)) {
                return false;
            }
        }
        if let Ok(home) = env::var("HOME") {
            let h = home.trim_end_matches('/');
            if trimmed == h {
                return false;
            }
            for sub in &["Desktop", "Downloads", "Documents", "Pictures", "Videos", "Music"] {
                let sensitive = format!("{}/{}", h, sub);
                if trimmed.eq_ignore_ascii_case(&sensitive) {
                    return false;
                }
            }
        }
    }

    true
}

fn channel_install_dirs(extra_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(d) = extra_dir {
        candidates.push(d.to_path_buf());
    }
    if let Some(m) = get_modern_installed_info_with_opts(true) {
        candidates.push(m.dir);
    }
    if let Ok(default_dir) = get_default_install_dir() {
        candidates.push(default_dir);
    }
    let mut dirs = Vec::new();
    for d in candidates {
        let resolved = d.canonicalize().unwrap_or(d);
        let clean = PathBuf::from(strip_windows_verbatim_prefix(&resolved.to_string_lossy()));
        if !dirs.contains(&clean) {
            dirs.push(clean);
        }
    }
    dirs
}

#[cfg(not(windows))]
fn unix_channel_process_names() -> &'static [&'static str] {
    if IS_DEV_CHANNEL {
        &["Lumen-dev", "lumen-dev"]
    } else {
        &["Lumen", "lumen"]
    }
}

#[cfg(not(windows))]
fn current_unix_uid() -> Option<String> {
    if let Ok(out) = std::process::Command::new("id").arg("-u").output() {
        if out.status.success() {
            let uid = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !uid.is_empty() && uid.chars().all(|c| c.is_ascii_digit()) {
                return Some(uid);
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(meta) = fs::metadata("/proc/self") {
            return Some(meta.uid().to_string());
        }
    }
    None
}

fn is_app_running_in_dir(extra_dir: Option<&Path>) -> bool {
    let current_pid = std::process::id();
    let current_exe_str = env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let cur_clean = current_exe_str.replace('\\', "/").to_lowercase();
    let cur_canon = cur_clean
        .trim_start_matches("//?/")
        .trim_start_matches("\\\\?\\")
        .to_string();

    let install_dirs = channel_install_dirs(extra_dir);

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        const CREATE_NO_WINDOW: u32 = 0x08000000;

        let channel_exes = if IS_DEV_CHANNEL {
            "Lumen-dev.exe|lumen-dev.exe"
        } else {
            "Lumen.exe|lumen.exe"
        };
        let install_dirs_env = install_dirs
            .iter()
            .map(|d| d.to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join("|");

        let ps_module_path = get_system_ps_module_path();
        let script = build_is_app_running_ps_script(&ps_module_path);

        let output = if let Some(ps_path) = get_system_powershell() {
            Command::new(ps_path)
                .env("PSModulePath", &ps_module_path)
                .env("LUMEN_CUR_PID", current_pid.to_string())
                .env("LUMEN_CUR_EXE", &current_exe_str)
                .env("LUMEN_CHANNEL_EXES", channel_exes)
                .env("LUMEN_INSTALL_DIRS", &install_dirs_env)
                .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
        } else {
            return false;
        };

        if let Ok(out) = output {
            let stdout = String::from_utf8_lossy(&out.stdout);
            for line in stdout.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let parts: Vec<&str> = trimmed.split('|').collect();
                if let Ok(pid) = parts[0].parse::<u32>() {
                    if pid == current_pid {
                        continue;
                    }
                    if parts.len() > 1 && !parts[1].trim().is_empty() {
                        let proc_clean = parts[1].trim().replace('\\', "/").to_lowercase();
                        let proc_canon = proc_clean
                            .trim_start_matches("//?/")
                            .trim_start_matches("\\\\?\\")
                            .to_string();
                        if !cur_canon.is_empty() && proc_canon == cur_canon {
                            continue;
                        }
                        return true;
                    }
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        use std::process::Command;
        let Some(uid) = current_unix_uid() else {
            return false;
        };
        let mut names: Vec<&str> = unix_channel_process_names().to_vec();
        names.push("lumen-cli");
        for name in names {
            if let Ok(out) = Command::new("pgrep").args(["-u", &uid, "-x", name]).output() {
                let stdout = String::from_utf8_lossy(&out.stdout);
                for line in stdout.lines() {
                    if let Ok(pid) = line.trim().parse::<u32>() {
                        if pid != current_pid {
                            if let Ok(proc_exe) = std::fs::read_link(format!("/proc/{}/exe", pid)) {
                                let proc_resolved = proc_exe.canonicalize().unwrap_or(proc_exe);
                                let proc_clean = proc_resolved.to_string_lossy().replace('\\', "/").to_lowercase();
                                if !cur_canon.is_empty() && proc_clean == cur_canon {
                                    continue;
                                }
                                if install_dirs.iter().any(|dir| proc_resolved.starts_with(dir)) {
                                    return true;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    false
}

#[tauri::command]
fn is_app_running() -> bool {
    is_app_running_in_dir(None)
}

fn kill_running_app_in_dir(extra_dir: Option<&Path>) -> Result<(), String> {
    let current_pid = std::process::id();
    let install_dirs = channel_install_dirs(extra_dir);

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        const CREATE_NO_WINDOW: u32 = 0x08000000;

        let current_exe_str = env::current_exe()
            .ok()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let channel_exes = if IS_DEV_CHANNEL {
            "Lumen-dev.exe|lumen-dev.exe"
        } else {
            "Lumen.exe|lumen.exe"
        };
        let install_dirs_env = install_dirs
            .iter()
            .map(|d| d.to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join("|");

        let ps_module_path = get_system_ps_module_path();
        let script = build_kill_running_app_ps_script(&ps_module_path);

        if let Some(ps_path) = get_system_powershell() {
            let _ = Command::new(ps_path)
                .env("PSModulePath", &ps_module_path)
                .env("LUMEN_CUR_PID", current_pid.to_string())
                .env("LUMEN_CUR_EXE", &current_exe_str)
                .env("LUMEN_CHANNEL_EXES", channel_exes)
                .env("LUMEN_INSTALL_DIRS", &install_dirs_env)
                .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
        }

        for _ in 0..15 {
            if !is_app_running_in_dir(extra_dir) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
    #[cfg(not(windows))]
    {
        use std::process::Command;
        let Some(uid) = current_unix_uid() else {
            return Ok(());
        };
        let current_exe_clean = env::current_exe()
            .ok()
            .and_then(|p| p.canonicalize().ok().or(Some(p)))
            .map(|p| p.to_string_lossy().replace('\\', "/").to_lowercase())
            .unwrap_or_default();
        let mut target_pids = Vec::new();
        let mut names: Vec<&str> = unix_channel_process_names().to_vec();
        names.push("lumen-cli");
        for name in names {
            if let Ok(out) = Command::new("pgrep").args(["-u", &uid, "-x", name]).output() {
                let stdout = String::from_utf8_lossy(&out.stdout);
                for line in stdout.lines() {
                    if let Ok(pid) = line.trim().parse::<u32>() {
                        if pid != current_pid {
                            if let Ok(proc_exe) = std::fs::read_link(format!("/proc/{}/exe", pid)) {
                                let proc_resolved = proc_exe.canonicalize().unwrap_or(proc_exe);
                                let proc_clean = proc_resolved.to_string_lossy().replace('\\', "/").to_lowercase();
                                if !current_exe_clean.is_empty() && proc_clean == current_exe_clean {
                                    continue;
                                }
                                if install_dirs.iter().any(|dir| proc_resolved.starts_with(dir))
                                    && !target_pids.contains(&pid)
                                {
                                    target_pids.push(pid);
                                }
                            }
                        }
                    }
                }
            }
        }
        if !target_pids.is_empty() {
            for &pid in &target_pids {
                let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).output();
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
            for &pid in &target_pids {
                let _ = Command::new("kill").args(["-KILL", &pid.to_string()]).output();
            }
        }
    }
    Ok(())
}

#[tauri::command]
fn kill_running_app() -> Result<(), String> {
    kill_running_app_in_dir(None)
}

fn check_not_symlink_or_reparse(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "Choose a regular folder instead of a symlink: '{}'.",
                    path.display()
                ));
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
                if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                    return Err(format!(
                        "Choose a regular folder instead of a junction or link: '{}'.",
                        path.display()
                    ));
                }
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!(
            "Could not check the folder '{}': {}",
            path.display(),
            e
        )),
    }
}

#[cfg(any(windows, test))]
fn config_has_launch_minimized(content: &str) -> bool {
    if let Ok(json) = serde_json::from_str::<serde_json::Value>(content) {
        if let Some(val) = json
            .get("preferences")
            .and_then(|p| p.get("launch_on_startup_minimized"))
            .and_then(|v| v.as_bool())
        {
            return val;
        }
    }
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim().trim_matches('"').trim_matches('\'');
            if key == "launch_on_startup_minimized" {
                let val = v.split('#').next().unwrap_or("").trim().trim_end_matches(',');
                return val.eq_ignore_ascii_case("true");
            }
        }
    }
    false
}

#[cfg(any(windows, test))]
fn format_windows_run_command(main_exe: &Path, minimized: bool) -> String {
    if minimized {
        format!("\"{}\" --minimized", main_exe.to_string_lossy())
    } else {
        format!("\"{}\"", main_exe.to_string_lossy())
    }
}

#[cfg(windows)]
fn should_launch_minimized_on_startup(run_key: &winreg::RegKey) -> bool {
    if let Ok(existing) = run_key.get_value::<String, _>(STARTUP_REG_VALUE_NAME) {
        if existing
            .split_whitespace()
            .any(|tok| tok.eq_ignore_ascii_case("--minimized") || tok.eq_ignore_ascii_case("--silent"))
        {
            return true;
        }
    }
    if let Ok(appdata) = env::var("APPDATA") {
        let trimmed = appdata.trim();
        if !trimmed.is_empty() {
            let cfg_path = PathBuf::from(trimmed)
                .join(CONFIG_DIR_NAME)
                .join("lumen.config");
            if let Ok(meta) = fs::symlink_metadata(&cfg_path) {
                if meta.is_file() && !meta.file_type().is_symlink() && meta.len() <= 5 * 1024 * 1024 {
                    if let Ok(content) = fs::read_to_string(&cfg_path) {
                        return config_has_launch_minimized(&content);
                    }
                }
            }
        }
    }
    false
}

fn run_install_sync(
    target_dir: String,
    create_desktop_shortcut: bool,
    launch_on_startup: bool,
    launch_after: bool,
) -> Result<(), String> {
    #[cfg(not(windows))]
    {
        let _ = create_desktop_shortcut;
        let _ = launch_on_startup;
    }
    let raw_dest_path = if target_dir.trim().is_empty() {
        get_default_install_dir()?
    } else {
        PathBuf::from(&target_dir)
    };
    if !is_safe_dedicated_install_dir(&raw_dest_path) {
        return Err(format!(
            "Pick a dedicated Lumen folder instead of '{}'.",
            raw_dest_path.display()
        ));
    }
    check_not_symlink_or_reparse(&raw_dest_path)?;
    fs::create_dir_all(&raw_dest_path)
        .map_err(|e| format!("Could not create the install folder: {}", e))?;
    check_not_symlink_or_reparse(&raw_dest_path)?;

    let canonical_dest = raw_dest_path.canonicalize().map_err(|e| {
        format!(
            "Could not open the install folder '{}': {}",
            raw_dest_path.display(),
            e
        )
    })?;
    if !is_safe_dedicated_install_dir(&canonical_dest) {
        return Err(format!(
            "Pick a dedicated Lumen folder instead of '{}'.",
            canonical_dest.display()
        ));
    }
    let dest_path = PathBuf::from(strip_windows_verbatim_prefix(
        &canonical_dest.to_string_lossy(),
    ));

    // Terminate any running Lumen instances in this channel before unpacking
    let _ = kill_running_app_in_dir(Some(&dest_path));

    #[cfg(windows)]
    {
        if !IS_DEV_CHANNEL {
            remove_legacy_nsis_installation(Some(&dest_path))?;
        }
    }

    // 1. Extract embedded payload securely (preventing Tar Slip and rejecting non-file/non-dir entries)
    let decoder = GzDecoder::new(Cursor::new(EMBEDDED_PAYLOAD));
    let mut archive = Archive::new(decoder);
    for entry in archive.entries().map_err(|e| format!("Could not read the installer files: {}", e))? {
        let mut entry = entry.map_err(|e| format!("An installer file looks damaged: {}", e))?;
        let entry_path = entry.path().map_err(|e| format!("An installer file has an invalid path: {}", e))?.to_path_buf();

        for comp in entry_path.components() {
            match comp {
                std::path::Component::ParentDir | std::path::Component::Prefix(_) | std::path::Component::RootDir => {
                    return Err(format!("Blocked an unsafe file path in the package: {}", entry_path.display()));
                }
                _ => {}
            }
        }

        let entry_type = entry.header().entry_type();
        if !entry_type.is_file() && !entry_type.is_dir() {
            return Err(format!(
                "Blocked an unsupported file type in the package: {}",
                entry_path.display()
            ));
        }

        entry.unpack_in(&dest_path).map_err(|e| format!("Could not unpack {}: {}", entry_path.display(), e))?;
    }

    // Standardize executable name on Windows per channel (Lumen.exe vs Lumen-dev.exe)
    #[cfg(windows)]
    let main_exe = {
        let target = dest_path.join(WINDOWS_MAIN_EXE_NAME);
        if !WINDOWS_MAIN_EXE_NAME.eq_ignore_ascii_case("lumen.exe") {
            let unpacked = if dest_path.join("lumen.exe").is_file() {
                Some(dest_path.join("lumen.exe"))
            } else if dest_path.join("Lumen.exe").is_file() {
                Some(dest_path.join("Lumen.exe"))
            } else {
                None
            };
            if let Some(src) = unpacked {
                if target.exists() {
                    fs::remove_file(&target).map_err(|e| {
                        format!(
                            "Could not replace {}: {}",
                            target.display(),
                            e
                        )
                    })?;
                }
                fs::rename(&src, &target).map_err(|e| {
                    format!(
                        "Could not rename {} to {}: {}",
                        src.display(),
                        target.display(),
                        e
                    )
                })?;
            }
            target
        } else if target.is_file() {
            target
        } else if dest_path.join("lumen.exe").is_file() {
            let src = dest_path.join("lumen.exe");
            fs::rename(&src, &target).map_err(|e| {
                format!(
                    "Could not rename {} to {}: {}",
                    src.display(),
                    target.display(),
                    e
                )
            })?;
            target
        } else {
            target
        }
    };
    #[cfg(not(windows))]
    let main_exe = find_app_binary(&dest_path).unwrap_or_else(|| dest_path.join("lumen"));

    // 2. Copy current installer as uninstaller into install dir
    if let Ok(current_exe) = env::current_exe() {
        let uninstaller_dest = dest_path.join(uninstaller_filename());
        let same_file = current_exe.canonicalize().ok() == uninstaller_dest.canonicalize().ok()
            && uninstaller_dest.exists();
        if !same_file {
            fs::copy(&current_exe, &uninstaller_dest).map_err(|e| {
                format!(
                    "Could not copy the uninstaller to {}: {}",
                    uninstaller_dest.display(),
                    e
                )
            })?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if main_exe.is_file() {
                let _ = fs::set_permissions(&main_exe, fs::Permissions::from_mode(0o755));
            }
            if uninstaller_dest.is_file() {
                let _ = fs::set_permissions(&uninstaller_dest, fs::Permissions::from_mode(0o755));
            }
        }
    }

    // 3. Windows-specific registration: Shortcuts and Registry
    #[cfg(windows)]
    {
        let uninstaller_exe = dest_path.join("uninstall.exe");

        // Start Menu Shortcut
        if let Ok(appdata) = env::var("APPDATA") {
            let start_menu = PathBuf::from(appdata)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs");
            let _ = fs::create_dir_all(&start_menu);
            let lnk_path = start_menu.join(SHORTCUT_FILENAME);
            let _ = create_windows_shortcut(&main_exe, &lnk_path);
        }

        // Desktop Shortcut
        if create_desktop_shortcut {
            if let Ok(userprofile) = env::var("USERPROFILE") {
                let desktop_dir = PathBuf::from(userprofile).join("Desktop");
                let _ = fs::create_dir_all(&desktop_dir);
                let desktop_lnk = desktop_dir.join(SHORTCUT_FILENAME);
                let _ = create_windows_shortcut(&main_exe, &desktop_lnk);
            }
        }

        // Launch on Windows Startup
        if launch_on_startup {
            use winreg::enums::*;
            use winreg::RegKey;
            let hkcu = RegKey::predef(HKEY_CURRENT_USER);
            if let Ok((run_key, _)) = hkcu.create_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Run") {
                let minimized = should_launch_minimized_on_startup(&run_key);
                let exe_str = format_windows_run_command(&main_exe, minimized);
                let _ = run_key.set_value(STARTUP_REG_VALUE_NAME, &exe_str);
            }
        }

        // Register in Windows Settings / Add Remove Programs
        let _ = register_windows_uninstall(&dest_path, &main_exe, &uninstaller_exe);
    }

    set_last_installed_dir(Some(dest_path.clone()));

    // 4. Launch app if requested
    if launch_after
        && main_exe.exists()
        && is_safe_dedicated_install_dir(&dest_path)
        && check_not_symlink_or_reparse(&main_exe).is_ok()
    {
        let _ = spawn_detached_app(&main_exe, &dest_path);
    }

    Ok(())
}

#[tauri::command]
async fn start_install(
    target_dir: String,
    create_desktop_shortcut: bool,
    launch_on_startup: bool,
    launch_after: bool,
) -> Result<(), String> {
    let guard = OperationGuard::try_acquire()?;
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        run_install_sync(
            target_dir,
            create_desktop_shortcut,
            launch_on_startup,
            launch_after,
        )
    })
    .await
    .map_err(|e| format!("Setup task failed: {}", e))?
}

fn validate_path_within_root(root: &Path, target: &Path) -> Result<PathBuf, String> {
    if !is_explicit_absolute_path_str(&strip_windows_verbatim_prefix(&root.to_string_lossy()))
        || !is_explicit_absolute_path_str(&strip_windows_verbatim_prefix(&target.to_string_lossy()))
    {
        return Err(format!(
            "Refusing to operate on non-absolute path '{}' (root '{}').",
            target.display(),
            root.display()
        ));
    }
    check_not_symlink_or_reparse(root)?;

    let clean_root = normalize_path(root);
    let clean_target = normalize_path(target);
    let rel = clean_target.strip_prefix(&clean_root).map_err(|_| {
        format!(
            "Path '{}' escapes trusted root '{}'.",
            target.display(),
            root.display()
        )
    })?;
    if rel.as_os_str().is_empty() {
        return Err(format!(
            "Refusing to delete trusted root directory '{}'.",
            root.display()
        ));
    }
    let mut cur = clean_root.clone();
    for comp in rel.components() {
        match comp {
            std::path::Component::Normal(seg) => {
                cur.push(seg);
                check_not_symlink_or_reparse(&cur)?;
            }
            _ => {
                return Err(format!(
                    "Refusing to operate on unsafe relative component in '{}'.",
                    target.display()
                ));
            }
        }
    }
    if fs::symlink_metadata(root).is_ok() && fs::symlink_metadata(target).is_ok() {
        let canon_root = root.canonicalize().map_err(|e| {
            format!("Could not verify trusted root '{}': {}", root.display(), e)
        })?;
        let canon_target = target.canonicalize().map_err(|e| {
            format!("Could not verify target '{}': {}", target.display(), e)
        })?;
        if !canon_target.starts_with(&canon_root) || canon_target == canon_root {
            return Err(format!(
                "Resolved path '{}' escapes trusted root '{}'.",
                canon_target.display(),
                canon_root.display()
            ));
        }
    }
    Ok(clean_target)
}

fn validate_uninstall_install_dir(
    install_dir: &Path,
    #[cfg_attr(not(windows), allow(unused_variables))]
    forbidden_roots: &[PathBuf],
) -> Result<PathBuf, String> {
    if !is_safe_dedicated_install_dir(install_dir) {
        return Err(format!(
            "Refusing to uninstall from unsafe directory '{}'.",
            install_dir.display()
        ));
    }
    check_not_symlink_or_reparse(install_dir)?;
    if fs::symlink_metadata(install_dir).is_err() {
        return Ok(normalize_path(install_dir));
    }
    let canonical = install_dir.canonicalize().map_err(|e| {
        format!(
            "Could not open the install folder '{}': {}",
            install_dir.display(),
            e
        )
    })?;
    check_not_symlink_or_reparse(&canonical)?;
    let clean = PathBuf::from(strip_windows_verbatim_prefix(&canonical.to_string_lossy()));
    if !is_safe_dedicated_install_dir(&clean) {
        return Err(format!(
            "Refusing to uninstall from unsafe resolved directory '{}'.",
            clean.display()
        ));
    }
    #[cfg(windows)]
    {
        for root in forbidden_roots {
            if is_under_root_boundary(&clean, root) {
                return Err(format!(
                    "Refusing to uninstall per-user install from system directory '{}'.",
                    clean.display()
                ));
            }
        }
    }
    Ok(clean)
}

fn remove_file_safe(path: &Path) -> Result<(), String> {
    check_not_symlink_or_reparse(path)?;
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Could not remove '{}': {}", path.display(), e)),
    }
}

fn remove_config_dir_safe(dir: &Path) -> Result<(), String> {
    check_not_symlink_or_reparse(dir)?;
    let meta = match fs::symlink_metadata(dir) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("Could not inspect '{}': {}", dir.display(), e)),
    };
    if !meta.is_dir() {
        return remove_file_safe(dir);
    }
    let entries = fs::read_dir(dir)
        .map_err(|e| format!("Could not read directory '{}': {}", dir.display(), e))?;
    for entry in entries {
        let entry = entry
            .map_err(|e| format!("Could not enumerate directory '{}': {}", dir.display(), e))?;
        let child_path = entry.path();
        check_not_symlink_or_reparse(&child_path)?;
        let child_meta = fs::symlink_metadata(&child_path)
            .map_err(|e| format!("Could not inspect '{}': {}", child_path.display(), e))?;
        if child_meta.is_dir() {
            remove_config_dir_safe(&child_path)?;
        } else {
            remove_file_safe(&child_path)?;
        }
    }
    check_not_symlink_or_reparse(dir)?;
    match fs::remove_dir(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Could not remove directory '{}': {}", dir.display(), e)),
    }
}

fn run_uninstall_sync(purge_config: bool) -> Result<(), String> {
    set_last_installed_dir(None);

    // 1. Terminate running app instances first so files are not locked
    let _ = kill_running_app();

    let modern_info = get_modern_installed_info_with_opts(true);

    #[cfg(windows)]
    {
        if !IS_DEV_CHANNEL {
            remove_legacy_nsis_installation(modern_info.as_ref().map(|m| m.dir.as_path()))?;
        }
    }

    let install_dir = match modern_info.map(|m| m.dir).or_else(get_installed_dir) {
        Some(dir) => dir,
        None => get_default_install_dir()?,
    };

    #[cfg(windows)]
    let forbidden_roots = get_trusted_program_files_roots().0;
    #[cfg(not(windows))]
    let forbidden_roots: Vec<PathBuf> = Vec::new();
    let validated_install_dir = validate_uninstall_install_dir(&install_dir, &forbidden_roots)?;

    #[cfg(windows)]
    {
        // 2. Remove Start Menu shortcut
        if let Ok(appdata) = env::var("APPDATA") {
            let appdata_path = PathBuf::from(&appdata);
            let start_menu_lnk = appdata_path
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
                .join(SHORTCUT_FILENAME);
            let safe_lnk = validate_path_within_root(&appdata_path, &start_menu_lnk)?;
            remove_file_safe(&safe_lnk)?;
        }

        // 3. Remove Desktop shortcut
        if let Ok(userprofile) = env::var("USERPROFILE") {
            let userprofile_path = PathBuf::from(&userprofile);
            let desktop_lnk = userprofile_path.join("Desktop").join(SHORTCUT_FILENAME);
            let safe_lnk = validate_path_within_root(&userprofile_path, &desktop_lnk)?;
            remove_file_safe(&safe_lnk)?;
        }

        // 4. Remove Run on Startup registry entry
        {
            use winreg::enums::*;
            use winreg::RegKey;
            let hkcu = RegKey::predef(HKEY_CURRENT_USER);
            if let Ok(run_key) = hkcu.open_subkey_with_flags("Software\\Microsoft\\Windows\\CurrentVersion\\Run", KEY_SET_VALUE) {
                let _ = run_key.delete_value(STARTUP_REG_VALUE_NAME);
            }
        }

        // 5. Remove Windows Registry Uninstall key
        let _ = unregister_windows_uninstall();

        // 6. Optional: Purge configuration & local cache (strictly scoped to current channel)
        if purge_config {
            if let Ok(appdata) = env::var("APPDATA") {
                let appdata_path = PathBuf::from(&appdata);
                let channel_config_dir = appdata_path.join(CONFIG_DIR_NAME);
                let safe_cfg = validate_path_within_root(&appdata_path, &channel_config_dir)?;
                remove_config_dir_safe(&safe_cfg)?;
                if !IS_DEV_CHANNEL {
                    let legacy_cap_dir = appdata_path.join("Lumen");
                    let safe_legacy = validate_path_within_root(&appdata_path, &legacy_cap_dir)?;
                    remove_config_dir_safe(&safe_legacy)?;
                }
            }
            if let Ok(userprofile) = env::var("USERPROFILE") {
                let userprofile_path = PathBuf::from(&userprofile);
                let lumen_config_dir = userprofile_path.join(".config").join(CONFIG_DIR_NAME);
                let safe_cfg = validate_path_within_root(&userprofile_path, &lumen_config_dir)?;
                remove_config_dir_safe(&safe_cfg)?;
            }
        }

        // 7. Remove installed files strictly within the validated dedicated install directory
        if fs::symlink_metadata(&validated_install_dir).is_ok() {
            let clean_install_dir = validate_uninstall_install_dir(&validated_install_dir, &forbidden_roots)?;
            let canonical_install_dir = clean_install_dir.canonicalize().map_err(|e| {
                format!(
                    "Could not open the install folder '{}': {}",
                    clean_install_dir.display(),
                    e
                )
            })?;

            let is_running_from_install_dir = if let Ok(current_exe) = env::current_exe() {
                if let Ok(current_dir) = current_exe.parent().unwrap_or(Path::new(".")).canonicalize() {
                    current_dir == canonical_install_dir
                } else {
                    false
                }
            } else {
                false
            };

            if !is_running_from_install_dir {
                // Running as setup installer outside the install dir: delete everything directly!
                remove_file_safe(&clean_install_dir.join(WINDOWS_MAIN_EXE_NAME))?;
                remove_file_safe(&clean_install_dir.join("lumen.exe"))?;
                remove_file_safe(&clean_install_dir.join("lumen-cli.exe"))?;
                remove_file_safe(&clean_install_dir.join("app-icon.png"))?;
                remove_file_safe(&clean_install_dir.join("uninstall.exe"))?;
                let _ = remove_config_dir_safe(&clean_install_dir);
                if clean_install_dir.exists() {
                    schedule_self_deletion(&clean_install_dir, true);
                }
            } else {
                // Running as uninstall.exe inside the install dir:
                // Delete main binaries immediately, then schedule deletion of uninstall.exe and dir
                remove_file_safe(&clean_install_dir.join(WINDOWS_MAIN_EXE_NAME))?;
                remove_file_safe(&clean_install_dir.join("lumen.exe"))?;
                remove_file_safe(&clean_install_dir.join("lumen-cli.exe"))?;
                remove_file_safe(&clean_install_dir.join("app-icon.png"))?;
                schedule_self_deletion(&clean_install_dir, true);
            }
        }
    }

    #[cfg(not(windows))]
    {
        if purge_config {
            if let Ok(home) = env::var("HOME") {
                let home_path = PathBuf::from(&home);
                #[cfg(target_os = "macos")]
                {
                    let mac_config_dir = home_path
                        .join("Library")
                        .join("Application Support")
                        .join(CONFIG_DIR_NAME);
                    let safe_mac = validate_path_within_root(&home_path, &mac_config_dir)?;
                    remove_config_dir_safe(&safe_mac)?;
                }
                let lumen_config_dir = home_path.join(".config").join(CONFIG_DIR_NAME);
                let safe_cfg = validate_path_within_root(&home_path, &lumen_config_dir)?;
                remove_config_dir_safe(&safe_cfg)?;
            }
        }
        if fs::symlink_metadata(&validated_install_dir).is_ok() {
            let clean_install_dir = validate_uninstall_install_dir(&validated_install_dir, &forbidden_roots)?;
            remove_file_safe(&clean_install_dir.join("Lumen"))?;
            remove_file_safe(&clean_install_dir.join("lumen"))?;
            remove_file_safe(&clean_install_dir.join("Lumen-dev"))?;
            remove_file_safe(&clean_install_dir.join("lumen-dev"))?;
            remove_file_safe(&clean_install_dir.join("lumen-cli"))?;
            remove_file_safe(&clean_install_dir.join("uninstall"))?;
            remove_file_safe(&clean_install_dir.join("uninstall.exe"))?;
            let _ = remove_config_dir_safe(&clean_install_dir);
        }
    }

    Ok(())
}

#[tauri::command]
async fn start_uninstall(purge_config: bool) -> Result<(), String> {
    let guard = OperationGuard::try_acquire()?;
    tokio::task::spawn_blocking(move || {
        let _guard = guard;
        run_uninstall_sync(purge_config)
    })
    .await
    .map_err(|e| format!("Uninstall task failed: {}", e))?
}

fn resolve_launch_binary(target_dir: &str) -> Result<(PathBuf, PathBuf), String> {
    let raw_path = PathBuf::from(target_dir);
    if !is_safe_dedicated_install_dir(&raw_path) {
        return Err(
            "Cannot launch from that folder. Choose a valid Lumen install folder.".to_string(),
        );
    }
    check_not_symlink_or_reparse(&raw_path)?;

    let canonical_dest = raw_path.canonicalize().map_err(|_| {
        format!(
            "Could not find {} in '{}'. Try repairing the install.",
            APP_DISPLAY_NAME,
            raw_path.display()
        )
    })?;
    let dest_path = PathBuf::from(strip_windows_verbatim_prefix(
        &canonical_dest.to_string_lossy(),
    ));
    if !is_safe_dedicated_install_dir(&dest_path) {
        return Err(
            "Cannot launch from that folder. Choose a valid Lumen install folder.".to_string(),
        );
    }
    check_not_symlink_or_reparse(&dest_path)?;

    let recorded_dir = get_last_installed_dir()
        .and_then(|p| p.canonicalize().ok())
        .map(|p| PathBuf::from(strip_windows_verbatim_prefix(&p.to_string_lossy())));
    let modern_dir = get_modern_installed_info()
        .and_then(|info| info.dir.canonicalize().ok())
        .map(|p| PathBuf::from(strip_windows_verbatim_prefix(&p.to_string_lossy())));

    let matches_recorded = recorded_dir.as_ref().is_some_and(|d| *d == dest_path);
    let matches_modern = modern_dir.as_ref().is_some_and(|d| *d == dest_path);
    if !matches_recorded && !matches_modern {
        return Err(
            "Cannot launch from that folder. Choose a valid Lumen install folder.".to_string(),
        );
    }

    let main_exe = find_app_binary(&dest_path).ok_or_else(|| {
        format!(
            "Could not find {} in '{}'. Try repairing the install.",
            APP_DISPLAY_NAME,
            dest_path.display()
        )
    })?;
    check_not_symlink_or_reparse(&main_exe)?;

    Ok((dest_path, main_exe))
}

fn spawn_detached_app(main_exe: &Path, work_dir: &Path) -> Result<(), String> {
    let mut cmd = std::process::Command::new(main_exe);
    cmd.current_dir(work_dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x00000008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x00000200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    cmd.spawn()
        .map_err(|e| format!("Could not start {}: {}", APP_DISPLAY_NAME, e))?;
    Ok(())
}

#[tauri::command]
async fn launch_app(target_dir: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let (dest_path, main_exe) = resolve_launch_binary(&target_dir)?;
        spawn_detached_app(&main_exe, &dest_path)
    })
    .await
    .map_err(|e| format!("Could not start {}: {}", APP_DISPLAY_NAME, e))?
}

#[tauri::command]
fn minimize_installer(window: Window) {
    let _ = window.minimize();
}

#[tauri::command]
fn close_installer(window: Window) {
    let _ = window.close();
}

#[tauri::command]
fn start_dragging(window: Window) -> Result<(), String> {
    window.start_dragging().map_err(|e| e.to_string())
}

#[tauri::command]
fn show_window(window: Window) {
    #[cfg(windows)]
    {
        if let Ok(hwnd) = window.hwnd() {
            unsafe {
                use std::ffi::c_void;
                #[link(name = "dwmapi")]
                extern "system" {
                    fn DwmSetWindowAttribute(
                        hwnd: *mut c_void,
                        dwAttribute: u32,
                        pvAttribute: *const c_void,
                        cbAttribute: u32,
                    ) -> i32;
                }
                // DWMWA_WINDOW_CORNER_PREFERENCE = 33, DWMWCP_ROUND = 2
                let preference: u32 = 2;
                let _ = DwmSetWindowAttribute(
                    hwnd.0,
                    33,
                    &preference as *const u32 as *const c_void,
                    std::mem::size_of::<u32>() as u32,
                );
            }
        }
    }
    let _ = window.show();
    let _ = window.set_focus();
}

#[cfg(windows)]
fn get_os_windows_dir() -> PathBuf {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemWindowsDirectoryW(lp_buffer: *mut u16, u_size: u32) -> u32;
    }

    let mut buf = vec![0u16; 260];
    let len = unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) };
    if len > 0 && (len as usize) < buf.len() {
        let dir = PathBuf::from(OsString::from_wide(&buf[..len as usize]));
        if dir.is_dir() {
            return dir;
        }
    } else if len as usize >= buf.len() {
        let mut big = vec![0u16; len as usize + 1];
        let len2 = unsafe { GetSystemWindowsDirectoryW(big.as_mut_ptr(), big.len() as u32) };
        if len2 > 0 && (len2 as usize) < big.len() {
            let dir = PathBuf::from(OsString::from_wide(&big[..len2 as usize]));
            if dir.is_dir() {
                return dir;
            }
        }
    }

    if let Ok(nt) = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
    {
        if let Ok(sr) = nt.get_value::<String, _>("SystemRoot") {
            let p = PathBuf::from(sr);
            if p.is_dir() {
                return p;
            }
        }
    }

    PathBuf::from(r"C:\Windows")
}

#[cfg(windows)]
#[repr(C)]
struct WinGuid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[cfg(windows)]
const FOLDERID_PROGRAM_FILES: WinGuid = WinGuid {
    data1: 0x905e63b6,
    data2: 0xc1bf,
    data3: 0x494e,
    data4: [0xb2, 0x9c, 0x65, 0xb7, 0x32, 0xd3, 0xd2, 0x1a],
};
#[cfg(windows)]
const FOLDERID_PROGRAM_FILES_X86: WinGuid = WinGuid {
    data1: 0x7c5a40ef,
    data2: 0xa0fb,
    data3: 0x4bfc,
    data4: [0x87, 0x4a, 0xc0, 0xf2, 0xe0, 0xb9, 0xfa, 0x8e],
};
#[cfg(windows)]
const FOLDERID_PROGRAM_FILES_X64: WinGuid = WinGuid {
    data1: 0x6d809377,
    data2: 0x6af0,
    data3: 0x444b,
    data4: [0x89, 0x57, 0xa3, 0x77, 0x3f, 0x02, 0x20, 0x0e],
};
#[cfg(windows)]
const FOLDERID_LOCAL_APPDATA: WinGuid = WinGuid {
    data1: 0xf1b32785,
    data2: 0x6fba,
    data3: 0x4fcf,
    data4: [0x9d, 0x55, 0x7b, 0x8e, 0x7f, 0x15, 0x70, 0x91],
};
#[cfg(windows)]
const FOLDERID_PROGRAM_DATA: WinGuid = WinGuid {
    data1: 0x62ab5d82,
    data2: 0xfdc1,
    data3: 0x4dc3,
    data4: [0xa9, 0xdd, 0x07, 0x0d, 0x1d, 0x49, 0x5d, 0x97],
};
#[cfg(windows)]
const FOLDERID_PUBLIC_DESKTOP: WinGuid = WinGuid {
    data1: 0xc4aa340d,
    data2: 0xf20f,
    data3: 0x4863,
    data4: [0xaf, 0xef, 0xf8, 0x7e, 0xf2, 0xe6, 0xba, 0x25],
};

#[cfg(windows)]
fn get_known_folder_path(folder_id: &WinGuid) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    #[link(name = "shell32")]
    extern "system" {
        fn SHGetKnownFolderPath(
            rfid: *const WinGuid,
            dw_flags: u32,
            h_token: *mut std::ffi::c_void,
            ppsz_path: *mut *mut u16,
        ) -> i32;
    }

    #[link(name = "ole32")]
    extern "system" {
        fn CoTaskMemFree(pv: *mut std::ffi::c_void);
    }

    let mut raw_ptr: *mut u16 = std::ptr::null_mut();
    let hr = unsafe { SHGetKnownFolderPath(folder_id, 0, std::ptr::null_mut(), &mut raw_ptr) };
    let result = if hr == 0 && !raw_ptr.is_null() {
        let mut len = 0usize;
        unsafe {
            while *raw_ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(raw_ptr, len);
            let path = PathBuf::from(OsString::from_wide(slice));
            if path.is_dir() && check_not_symlink_or_reparse(&path).is_ok() {
                Some(path)
            } else {
                None
            }
        }
    } else {
        None
    };
    if !raw_ptr.is_null() {
        unsafe { CoTaskMemFree(raw_ptr as *mut std::ffi::c_void) };
    }
    result
}

#[cfg(windows)]
fn get_trusted_local_appdata_root() -> Option<PathBuf> {
    if let Some(dir) = get_known_folder_path(&FOLDERID_LOCAL_APPDATA) {
        return Some(dir);
    }
    let raw = env::var("LOCALAPPDATA").ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() || !is_explicit_absolute_path_str(trimmed) {
        return None;
    }
    let p = PathBuf::from(trimmed);
    if p.is_dir() && check_not_symlink_or_reparse(&p).is_ok() {
        Some(p)
    } else {
        None
    }
}

#[cfg(windows)]
fn get_trusted_program_data_dir() -> Option<PathBuf> {
    if let Some(dir) = get_known_folder_path(&FOLDERID_PROGRAM_DATA) {
        return Some(dir);
    }
    let sys_drive = get_os_windows_dir()
        .to_string_lossy()
        .chars()
        .take(2)
        .collect::<String>();
    if sys_drive.len() == 2 && sys_drive.ends_with(':') {
        let p = PathBuf::from(format!(r"{}\ProgramData", sys_drive));
        if p.is_dir() && check_not_symlink_or_reparse(&p).is_ok() {
            return Some(p);
        }
    }
    None
}

#[cfg(windows)]
fn get_trusted_public_desktop_dir() -> Option<PathBuf> {
    if let Some(dir) = get_known_folder_path(&FOLDERID_PUBLIC_DESKTOP) {
        return Some(dir);
    }
    let sys_drive = get_os_windows_dir()
        .to_string_lossy()
        .chars()
        .take(2)
        .collect::<String>();
    if sys_drive.len() == 2 && sys_drive.ends_with(':') {
        let p = PathBuf::from(format!(r"{}\Users\Public\Desktop", sys_drive));
        if p.is_dir() && check_not_symlink_or_reparse(&p).is_ok() {
            return Some(p);
        }
    }
    None
}

#[cfg(any(windows, test))]
fn build_ps_module_path_from_win_dir(win_dir: &str) -> String {
    let trimmed = strip_windows_verbatim_prefix(win_dir)
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_string();
    format!(r"{}\System32\WindowsPowerShell\v1.0\Modules", trimmed)
}

#[cfg(windows)]
fn get_system_ps_module_path() -> String {
    build_ps_module_path_from_win_dir(&get_os_windows_dir().to_string_lossy())
}

#[cfg(windows)]
fn get_system_powershell() -> Option<PathBuf> {
    let sys_ps = get_os_windows_dir().join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    if sys_ps.is_file() {
        return Some(sys_ps);
    }
    let default_ps = PathBuf::from(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe");
    if default_ps.is_file() {
        return Some(default_ps);
    }
    None
}

#[cfg(windows)]
fn get_trusted_program_files_roots() -> (Vec<PathBuf>, Vec<String>) {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;

    let mut raw_roots: Vec<PathBuf> = Vec::new();
    for folder_id in &[
        &FOLDERID_PROGRAM_FILES,
        &FOLDERID_PROGRAM_FILES_X86,
        &FOLDERID_PROGRAM_FILES_X64,
    ] {
        if let Some(dir) = get_known_folder_path(folder_id) {
            raw_roots.push(dir);
        }
    }
    if let Ok(cv) =
        RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion")
    {
        for key in &["ProgramFilesDir", "ProgramFilesDir (x86)", "ProgramW6432Dir"] {
            if let Ok(val) = cv.get_value::<String, _>(key) {
                if !val.trim().is_empty() {
                    raw_roots.push(PathBuf::from(val));
                }
            }
        }
    }

    let win_dir = get_os_windows_dir();
    let sys_drive = win_dir
        .to_string_lossy()
        .chars()
        .take(2)
        .collect::<String>();
    if sys_drive.len() == 2 && sys_drive.ends_with(':') {
        raw_roots.push(PathBuf::from(format!(r"{}\Program Files", sys_drive)));
        raw_roots.push(PathBuf::from(format!(r"{}\Program Files (x86)", sys_drive)));
    }

    let mut root_dirs: Vec<PathBuf> = Vec::new();
    let mut normalized_roots: Vec<String> = Vec::new();
    for root in raw_roots {
        if check_not_symlink_or_reparse(&root).is_err() {
            continue;
        }
        if let Ok(canon) = root.canonicalize() {
            if check_not_symlink_or_reparse(&canon).is_err() {
                continue;
            }
            let clean = PathBuf::from(strip_windows_verbatim_prefix(&canon.to_string_lossy()));
            let norm = normalize_trusted_win_root(&clean.to_string_lossy());
            if !norm.is_empty() && !normalized_roots.contains(&norm) {
                normalized_roots.push(norm);
                root_dirs.push(clean);
            }
        }
    }
    (root_dirs, normalized_roots)
}

#[cfg(any(windows, test))]
fn is_regular_non_reparse_file(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if !meta.is_file() || meta.file_type().is_symlink() {
                return false;
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
                if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                    return false;
                }
            }
            true
        }
        Err(_) => false,
    }
}

#[cfg(any(windows, test))]
fn has_legacy_nsis_marker(dir: &Path) -> bool {
    is_regular_non_reparse_file(&dir.join("Lumen.exe"))
        || is_regular_non_reparse_file(&dir.join("lumen.exe"))
        || is_regular_non_reparse_file(&dir.join("gotohp.exe"))
        || is_regular_non_reparse_file(&dir.join("Uninstall Lumen.exe"))
}

#[cfg(any(windows, test))]
fn escape_powershell_single_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\r' | '\n' | '\0' => {}
            '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' => {
                out.push(ch);
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(any(windows, test))]
const PS_REMOVE_DIR_SAFE_FN: &str = r#"if (-not ('LumenSafeFs' -as [type])) {
    Microsoft.PowerShell.Utility\Add-Type -Language CSharp -TypeDefinition @'
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

public static class LumenSafeFs {
    private const uint FILE_READ_ATTRIBUTES = 0x0080;
    private const uint FILE_WRITE_ATTRIBUTES = 0x0100;
    private const uint DELETE = 0x00010000;
    private const uint FILE_SHARE_ALL = 0x00000007;
    private const uint OPEN_EXISTING = 3;
    private const uint FILE_FLAG_OPEN_REPARSE_POINT = 0x00200000;
    private const uint FILE_FLAG_BACKUP_SEMANTICS = 0x02000000;
    private const uint FILE_ATTRIBUTE_READONLY = 0x00000001;
    private const uint FILE_ATTRIBUTE_DIRECTORY = 0x00000010;
    private const uint FILE_ATTRIBUTE_REPARSE_POINT = 0x00000400;
    private const int FileBasicInfo = 0;
    private const int FileDispositionInfo = 4;
    private static readonly IntPtr INVALID_HANDLE_VALUE = new IntPtr(-1);

    [StructLayout(LayoutKind.Sequential)]
    private struct FILETIME {
        public uint Low;
        public uint High;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct BY_HANDLE_FILE_INFORMATION {
        public uint FileAttributes;
        public FILETIME CreationTime;
        public FILETIME LastAccessTime;
        public FILETIME LastWriteTime;
        public uint VolumeSerialNumber;
        public uint FileSizeHigh;
        public uint FileSizeLow;
        public uint NumberOfLinks;
        public uint FileIndexHigh;
        public uint FileIndexLow;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct FILE_BASIC_INFO {
        public long CreationTime;
        public long LastAccessTime;
        public long LastWriteTime;
        public long ChangeTime;
        public uint FileAttributes;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct FILE_DISPOSITION_INFO {
        [MarshalAs(UnmanagedType.U1)]
        public bool DeleteFile;
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr CreateFileW(
        string lpFileName,
        uint dwDesiredAccess,
        uint dwShareMode,
        IntPtr lpSecurityAttributes,
        uint dwCreationDisposition,
        uint dwFlagsAndAttributes,
        IntPtr hTemplateFile
    );

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetFileInformationByHandle(
        IntPtr hFile,
        out BY_HANDLE_FILE_INFORMATION lpFileInformation
    );

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern uint GetFinalPathNameByHandleW(
        IntPtr hFile,
        StringBuilder lpszFilePath,
        uint cchFilePath,
        uint dwFlags
    );

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool SetFileInformationByHandle(
        IntPtr hFile,
        int FileInformationClass,
        IntPtr lpFileInformation,
        uint dwBufferSize
    );

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CloseHandle(IntPtr hObject);

    private static bool IsValidHandle(IntPtr h) {
        return h != IntPtr.Zero && h != INVALID_HANDLE_VALUE;
    }

    private static string NormalizeDrivePath(string raw) {
        if (string.IsNullOrWhiteSpace(raw)) return null;
        string s = raw.Replace('/', '\\');
        if (s.StartsWith(@"\\?\UNC\", StringComparison.OrdinalIgnoreCase)) return null;
        if (s.StartsWith(@"\\.\")) return null;
        if (s.StartsWith(@"\\?\")) s = s.Substring(4);
        if (s.StartsWith(@"\\")) return null;
        if (s.Length < 3 || !char.IsLetter(s[0]) || s[1] != ':' || s[2] != '\\') return null;
        return s.Length > 3 ? s.TrimEnd('\\') : s;
    }

    private static string WithTrailingSlash(string normalized) {
        return normalized.EndsWith(@"\") ? normalized : normalized + @"\";
    }

    private static string GetFinalDrivePath(IntPtr handle) {
        StringBuilder sb = new StringBuilder(1024);
        uint len = GetFinalPathNameByHandleW(handle, sb, (uint)sb.Capacity, 0);
        if (len == 0) return null;
        if (len >= sb.Capacity) {
            sb = new StringBuilder((int)len + 1);
            len = GetFinalPathNameByHandleW(handle, sb, (uint)sb.Capacity, 0);
            if (len == 0 || len >= sb.Capacity) return null;
        }
        return NormalizeDrivePath(sb.ToString());
    }

    private static bool InspectNoReparse(string path, bool requireDir, out uint attrs, out string finalPath) {
        attrs = 0;
        finalPath = null;
        uint flags = FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS;
        IntPtr h = CreateFileW(path, FILE_READ_ATTRIBUTES, FILE_SHARE_ALL, IntPtr.Zero, OPEN_EXISTING, flags, IntPtr.Zero);
        if (!IsValidHandle(h)) return false;
        try {
            BY_HANDLE_FILE_INFORMATION info;
            if (!GetFileInformationByHandle(h, out info)) return false;
            attrs = info.FileAttributes;
            if ((attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0) return false;
            if (requireDir && (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0) return false;
            finalPath = GetFinalDrivePath(h);
            return finalPath != null;
        } finally {
            CloseHandle(h);
        }
    }

    private static bool VerifyChainInternal(string path, string trustedRoot, out string canonRootWithSlash, out string canonTarget, out uint targetAttrs) {
        canonRootWithSlash = null;
        canonTarget = null;
        targetAttrs = 0;
        string normRoot = NormalizeDrivePath(trustedRoot);
        string normPath = NormalizeDrivePath(path);
        if (normRoot == null || normPath == null) return false;

        string rootWithSlash = WithTrailingSlash(normRoot);
        if (!normPath.StartsWith(rootWithSlash, StringComparison.OrdinalIgnoreCase)) return false;
        string rel = normPath.Substring(rootWithSlash.Length);
        if (rel.Length == 0) return false;

        string[] segments = rel.Split('\\');
        foreach (string seg in segments) {
            if (seg.Length == 0 || seg == "." || seg == "..") return false;
        }

        uint rootAttrs;
        string canonRoot;
        if (!InspectNoReparse(normRoot, true, out rootAttrs, out canonRoot)) return false;
        canonRootWithSlash = WithTrailingSlash(canonRoot);

        string cur = normRoot;
        for (int i = 0; i < segments.Length; i++) {
            cur = cur.EndsWith(@"\") ? (cur + segments[i]) : (cur + @"\" + segments[i]);
            bool isLast = (i == segments.Length - 1);
            uint stepAttrs;
            string stepFinal;
            if (!InspectNoReparse(cur, !isLast, out stepAttrs, out stepFinal)) return false;
            if (!stepFinal.StartsWith(canonRootWithSlash, StringComparison.OrdinalIgnoreCase)) return false;
            if (isLast) {
                canonTarget = stepFinal;
                targetAttrs = stepAttrs;
            }
        }
        return canonTarget != null;
    }

    public static bool VerifyChainNoReparse(string path, string trustedRoot) {
        string r, t;
        uint a;
        return VerifyChainInternal(path, trustedRoot, out r, out t, out a);
    }

    private static bool ClearReadOnlyAndDeleteHandle(IntPtr h, uint attrs) {
        if ((attrs & FILE_ATTRIBUTE_READONLY) != 0) {
            FILE_BASIC_INFO basic = new FILE_BASIC_INFO();
            basic.FileAttributes = attrs & ~FILE_ATTRIBUTE_READONLY;
            int basicSize = Marshal.SizeOf(typeof(FILE_BASIC_INFO));
            IntPtr pBasic = Marshal.AllocHGlobal(basicSize);
            try {
                Marshal.StructureToPtr(basic, pBasic, false);
                if (!SetFileInformationByHandle(h, FileBasicInfo, pBasic, (uint)basicSize)) return false;
            } finally {
                Marshal.FreeHGlobal(pBasic);
            }
        }
        FILE_DISPOSITION_INFO disp = new FILE_DISPOSITION_INFO();
        disp.DeleteFile = true;
        int dispSize = Marshal.SizeOf(typeof(FILE_DISPOSITION_INFO));
        IntPtr pDisp = Marshal.AllocHGlobal(dispSize);
        try {
            Marshal.StructureToPtr(disp, pDisp, false);
            return SetFileInformationByHandle(h, FileDispositionInfo, pDisp, (uint)dispSize);
        } finally {
            Marshal.FreeHGlobal(pDisp);
        }
    }

    private static bool DeleteEntryByHandle(string entryPath, string canonRootWithSlash, bool expectDir) {
        string normEntry = NormalizeDrivePath(entryPath);
        if (normEntry == null) return false;
        uint flags = FILE_FLAG_OPEN_REPARSE_POINT | (expectDir ? FILE_FLAG_BACKUP_SEMANTICS : 0);
        uint access = FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES | DELETE;
        IntPtr h = CreateFileW(normEntry, access, FILE_SHARE_ALL, IntPtr.Zero, OPEN_EXISTING, flags, IntPtr.Zero);
        if (!IsValidHandle(h)) return false;
        try {
            BY_HANDLE_FILE_INFORMATION info;
            if (!GetFileInformationByHandle(h, out info)) return false;
            if ((info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0) return false;
            bool isDir = (info.FileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
            if (isDir != expectDir) return false;
            string finalPath = GetFinalDrivePath(h);
            if (finalPath == null || !finalPath.StartsWith(canonRootWithSlash, StringComparison.OrdinalIgnoreCase)) return false;
            return ClearReadOnlyAndDeleteHandle(h, info.FileAttributes);
        } finally {
            CloseHandle(h);
        }
    }

    public static bool DeleteVerifiedFile(string path, string trustedRoot) {
        string canonRootWithSlash, canonTarget;
        uint attrs;
        if (!VerifyChainInternal(path, trustedRoot, out canonRootWithSlash, out canonTarget, out attrs)) return false;
        if ((attrs & FILE_ATTRIBUTE_DIRECTORY) != 0) return false;
        return DeleteEntryByHandle(canonTarget, canonRootWithSlash, false);
    }

    public static bool DeleteVerifiedEmptyDir(string path, string trustedRoot) {
        string canonRootWithSlash, canonTarget;
        uint attrs;
        if (!VerifyChainInternal(path, trustedRoot, out canonRootWithSlash, out canonTarget, out attrs)) return false;
        if ((attrs & FILE_ATTRIBUTE_DIRECTORY) == 0) return false;
        return DeleteEntryByHandle(canonTarget, canonRootWithSlash, true);
    }

    private static bool RemoveDirRecursive(string dirPath, string canonRootWithSlash) {
        uint dirAttrs;
        string dirFinal;
        if (!InspectNoReparse(dirPath, true, out dirAttrs, out dirFinal)) return false;
        if (!dirFinal.StartsWith(canonRootWithSlash, StringComparison.OrdinalIgnoreCase)) return false;
        try {
            foreach (string child in Directory.EnumerateFileSystemEntries(dirFinal)) {
                uint childAttrs;
                string childFinal;
                if (!InspectNoReparse(child, false, out childAttrs, out childFinal)) return false;
                if (!childFinal.StartsWith(canonRootWithSlash, StringComparison.OrdinalIgnoreCase)) return false;
                if ((childAttrs & FILE_ATTRIBUTE_DIRECTORY) != 0) {
                    if (!RemoveDirRecursive(childFinal, canonRootWithSlash)) return false;
                } else {
                    if (!DeleteEntryByHandle(childFinal, canonRootWithSlash, false)) return false;
                }
            }
        } catch {
            return false;
        }
        return DeleteEntryByHandle(dirFinal, canonRootWithSlash, true);
    }

    public static bool RemoveTreeSafe(string path, string trustedRoot) {
        string canonRootWithSlash, canonTarget;
        uint attrs;
        if (!VerifyChainInternal(path, trustedRoot, out canonRootWithSlash, out canonTarget, out attrs)) return false;
        if ((attrs & FILE_ATTRIBUTE_DIRECTORY) == 0) {
            return DeleteEntryByHandle(canonTarget, canonRootWithSlash, false);
        }
        return RemoveDirRecursive(canonTarget, canonRootWithSlash);
    }
}
'@
}
function Test-PathNoReparse([string]$Path, [string]$TrustedRoot) {
    return [LumenSafeFs]::VerifyChainNoReparse($Path, $TrustedRoot)
}
function Remove-DirSafe([string]$Path, [string]$TrustedRoot) {
    [void][LumenSafeFs]::RemoveTreeSafe($Path, $TrustedRoot)
}
function Remove-FileNoReparse([string]$Path, [string]$TrustedRoot) {
    [void][LumenSafeFs]::DeleteVerifiedFile($Path, $TrustedRoot)
}
function Remove-EmptyDirNoReparse([string]$Path, [string]$TrustedRoot) {
    [void][LumenSafeFs]::DeleteVerifiedEmptyDir($Path, $TrustedRoot)
}
"#;

#[cfg(any(windows, test))]
fn build_is_app_running_ps_script(ps_module_path: &str) -> String {
    format!(
        "$env:PSModulePath = '{ps_mod}'; \
        $curPid = [int]$env:LUMEN_CUR_PID; \
        $curExe = $env:LUMEN_CUR_EXE; \
        $chanExes = @($env:LUMEN_CHANNEL_EXES -split '\\|' | Microsoft.PowerShell.Core\\Where-Object {{ $_ }}); \
        $instDirs = @($env:LUMEN_INSTALL_DIRS -split '\\|' | Microsoft.PowerShell.Core\\Where-Object {{ $_ }} | Microsoft.PowerShell.Core\\ForEach-Object {{ $_.TrimEnd('\\') + '\\' }}); \
        $procs = CimCmdlets\\Get-CimInstance Win32_Process -Filter \"Name = 'Lumen.exe' or Name = 'lumen.exe' or Name = 'Lumen-dev.exe' or Name = 'lumen-dev.exe' or Name = 'lumen-cli.exe'\" -ErrorAction SilentlyContinue; \
        foreach ($p in $procs) {{ \
            if ($p.ProcessId -eq $curPid -or -not $p.ExecutablePath) {{ continue }} \
            if ($curExe -and $p.ExecutablePath.Equals($curExe, [StringComparison]::OrdinalIgnoreCase)) {{ continue }} \
            $isMain = $false; \
            foreach ($n in $chanExes) {{ \
                if ($p.Name.Equals($n, [StringComparison]::OrdinalIgnoreCase)) {{ $isMain = $true; break }} \
            }} \
            $isChannelCli = $false; \
            if (-not $isMain -and $p.Name.Equals('lumen-cli.exe', [StringComparison]::OrdinalIgnoreCase)) {{ \
                foreach ($dir in $instDirs) {{ \
                    if ($p.ExecutablePath.StartsWith($dir, [StringComparison]::OrdinalIgnoreCase)) {{ $isChannelCli = $true; break }} \
                }} \
            }} \
            if ($isMain -or $isChannelCli) {{ \
                Microsoft.PowerShell.Utility\\Write-Output \"$($p.ProcessId)|$($p.ExecutablePath)\" \
            }} \
        }}",
        ps_mod = escape_powershell_single_quote(ps_module_path),
    )
}

#[cfg(any(windows, test))]
fn build_kill_running_app_ps_script(ps_module_path: &str) -> String {
    format!(
        "$env:PSModulePath = '{ps_mod}'; \
        $curPid = [int]$env:LUMEN_CUR_PID; \
        $curExe = $env:LUMEN_CUR_EXE; \
        $chanExes = @($env:LUMEN_CHANNEL_EXES -split '\\|' | Microsoft.PowerShell.Core\\Where-Object {{ $_ }}); \
        $instDirs = @($env:LUMEN_INSTALL_DIRS -split '\\|' | Microsoft.PowerShell.Core\\Where-Object {{ $_ }} | Microsoft.PowerShell.Core\\ForEach-Object {{ $_.TrimEnd('\\') + '\\' }}); \
        $procs = CimCmdlets\\Get-CimInstance Win32_Process -Filter \"Name = 'Lumen.exe' or Name = 'lumen.exe' or Name = 'Lumen-dev.exe' or Name = 'lumen-dev.exe' or Name = 'lumen-cli.exe'\" -ErrorAction SilentlyContinue; \
        foreach ($p in $procs) {{ \
            if ($p.ProcessId -eq $curPid -or -not $p.ExecutablePath) {{ continue }} \
            if ($curExe -and $p.ExecutablePath.Equals($curExe, [StringComparison]::OrdinalIgnoreCase)) {{ continue }} \
            $isMain = $false; \
            foreach ($n in $chanExes) {{ \
                if ($p.Name.Equals($n, [StringComparison]::OrdinalIgnoreCase)) {{ $isMain = $true; break }} \
            }} \
            $isChannelCli = $false; \
            if (-not $isMain -and $p.Name.Equals('lumen-cli.exe', [StringComparison]::OrdinalIgnoreCase)) {{ \
                foreach ($dir in $instDirs) {{ \
                    if ($p.ExecutablePath.StartsWith($dir, [StringComparison]::OrdinalIgnoreCase)) {{ $isChannelCli = $true; break }} \
                }} \
            }} \
            if ($isMain -or $isChannelCli) {{ \
                try {{ Microsoft.PowerShell.Management\\Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue }} catch {{}} \
            }} \
        }}",
        ps_mod = escape_powershell_single_quote(ps_module_path),
    )
}

#[cfg(any(windows, test))]
fn build_create_shortcut_ps_script(ps_module_path: &str) -> String {
    format!(
        "$env:PSModulePath = '{ps_mod}'; \
        $ws = Microsoft.PowerShell.Utility\\New-Object -ComObject WScript.Shell; \
        $s = $ws.CreateShortcut($env:LUMEN_SHORTCUT_PATH); \
        $s.TargetPath = $env:LUMEN_TARGET_EXE; \
        $s.IconLocation = \"$($env:LUMEN_TARGET_EXE),0\"; \
        $s.Save()",
        ps_mod = escape_powershell_single_quote(ps_module_path),
    )
}

#[cfg(any(windows, test))]
fn build_elevate_script(ps_module_path: &str) -> String {
    format!(
        "$env:PSModulePath = '{ps_mod}'; \
        try {{ \
            $p = Microsoft.PowerShell.Management\\Start-Process -FilePath $env:LUMEN_PS_EXE \
                -WindowStyle Hidden \
                -ArgumentList @('-NoProfile', '-NonInteractive', '-WindowStyle', 'Hidden', '-EncodedCommand', $env:LUMEN_ENCODED_CMD) \
                -Verb RunAs -Wait -PassThru -ErrorAction Stop; \
            if (-not $p) {{ exit 1 }} \
            exit $p.ExitCode \
        }} catch {{ \
            Microsoft.PowerShell.Utility\\Write-Error $_.Exception.Message; \
            exit 1 \
        }}",
        ps_mod = escape_powershell_single_quote(ps_module_path),
    )
}

#[cfg(any(windows, test))]
fn build_legacy_cleanup_script(
    ps_module_path: &str,
    win_dir: &str,
    legacy_entries: &[(String, String)],
    reiux_entries: &[(String, String)],
) -> String {
    let mut entries_ps = String::new();
    for (dir, root) in legacy_entries {
        entries_ps.push_str(&format!(
            "@{{ Path = '{}'; Root = '{}' }}, ",
            escape_powershell_single_quote(dir),
            escape_powershell_single_quote(root),
        ));
    }
    let entries_ps = entries_ps.trim_end_matches(", ");

    let mut reiux_ps = String::new();
    for (reiux_dir, root) in reiux_entries {
        reiux_ps.push_str(&format!(
            "@{{ Path = '{}'; Root = '{}' }}, ",
            escape_powershell_single_quote(reiux_dir),
            escape_powershell_single_quote(root),
        ));
    }
    let reiux_ps = reiux_ps.trim_end_matches(", ");

    format!(
        r#"$env:PSModulePath = '{ps_mod}';
$lumenTmp = $null
$lumenTmpParent = [System.IO.Path]::Combine('{win_dir}', 'Temp')
$origTemp = $env:TEMP
$origTmp = $env:TMP
try {{
    if (-not (Microsoft.PowerShell.Management\Test-Path -LiteralPath $lumenTmpParent)) {{
        throw "System temp directory is missing."
    }}
    $tpAttrs = [System.IO.File]::GetAttributes($lumenTmpParent)
    if (($tpAttrs -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {{
        throw "System temp directory is a reparse point."
    }}
    $lumenTmp = [System.IO.Path]::Combine($lumenTmpParent, ('lumen-clean-' + [System.Guid]::NewGuid().ToString('N')))
    $sec = Microsoft.PowerShell.Utility\New-Object System.Security.AccessControl.DirectorySecurity
    $sec.SetAccessRuleProtection($true, $false)
    $inherit = [System.Security.AccessControl.InheritanceFlags]::ContainerInherit -bor [System.Security.AccessControl.InheritanceFlags]::ObjectInherit
    $prop = [System.Security.AccessControl.PropagationFlags]::None
    $rights = [System.Security.AccessControl.FileSystemRights]::FullControl
    $allow = [System.Security.AccessControl.AccessControlType]::Allow
    foreach ($sidStr in @('S-1-5-18', 'S-1-5-32-544')) {{
        $sid = Microsoft.PowerShell.Utility\New-Object System.Security.Principal.SecurityIdentifier($sidStr)
        $rule = Microsoft.PowerShell.Utility\New-Object System.Security.AccessControl.FileSystemAccessRule($sid, $rights, $inherit, $prop, $allow)
        $sec.AddAccessRule($rule)
    }}
    [void][System.IO.Directory]::CreateDirectory($lumenTmp, $sec)
    $env:TEMP = $lumenTmp
    $env:TMP = $lumenTmp
    {remove_dir_safe_fn}
}} finally {{
    $env:TEMP = $origTemp
    $env:TMP = $origTmp
    if ($lumenTmp -and ('LumenSafeFs' -as [type])) {{
        Remove-DirSafe -Path $lumenTmp -TrustedRoot $lumenTmpParent
    }}
}}

$legacyEntries = @({entries});
foreach ($entry in $legacyEntries) {{
    $d = $entry.Path;
    $root = $entry.Root;
    if ((Microsoft.PowerShell.Management\Test-Path -LiteralPath $d) -and (Test-PathNoReparse -Path $d -TrustedRoot $root)) {{
        $dPrefix = $d.TrimEnd('\') + '\';
        CimCmdlets\Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Microsoft.PowerShell.Core\Where-Object {{ $_.ExecutablePath -and $_.ExecutablePath.StartsWith($dPrefix, [System.StringComparison]::OrdinalIgnoreCase) }} | Microsoft.PowerShell.Core\ForEach-Object {{ Microsoft.PowerShell.Management\Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }};
        for ($i = 0; $i -lt 5; $i++) {{
            Remove-DirSafe -Path $d -TrustedRoot $root;
            if (-not (Microsoft.PowerShell.Management\Test-Path -LiteralPath $d)) {{ break }}
            Microsoft.PowerShell.Utility\Start-Sleep -Milliseconds 400;
        }}
    }}
}}

$reiuxRoots = @({reiux_roots});
foreach ($entry in $reiuxRoots) {{
    if (Microsoft.PowerShell.Management\Test-Path -LiteralPath $entry.Path) {{
        Remove-EmptyDirNoReparse -Path $entry.Path -TrustedRoot $entry.Root;
    }}
}}

$regKeys = @(
    'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\ReiuxLumen',
    'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Reiux Lumen',
    'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Lumen',
    'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\gotohp',
    'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\ReiuxLumen',
    'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Reiux Lumen',
    'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Lumen',
    'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\gotohp'
);
foreach ($reg in $regKeys) {{
    Microsoft.PowerShell.Management\Remove-Item -LiteralPath $reg -Recurse -Force -ErrorAction SilentlyContinue;
}}

$pdata = [Environment]::GetFolderPath('CommonApplicationData');
if ($pdata) {{
    $sm = "$pdata\Microsoft\Windows\Start Menu\Programs";
    $knownLnks = @(
        "$sm\Lumen.lnk",
        "$sm\gotohp.lnk",
        "$sm\Reiux\Lumen.lnk",
        "$sm\Reiux\gotohp.lnk",
        "$sm\Reiux\Uninstall Lumen.lnk",
        "$sm\Lumen\Lumen.lnk",
        "$sm\Lumen\Uninstall Lumen.lnk"
    );
    foreach ($lnk in $knownLnks) {{
        if (Microsoft.PowerShell.Management\Test-Path -LiteralPath $lnk) {{
            Remove-FileNoReparse -Path $lnk -TrustedRoot $pdata;
        }}
    }}
    foreach ($smDir in @("$sm\Reiux", "$sm\Lumen")) {{
        if (Microsoft.PowerShell.Management\Test-Path -LiteralPath $smDir) {{
            Remove-EmptyDirNoReparse -Path $smDir -TrustedRoot $pdata;
        }}
    }}
}}
$pubDesktop = [Environment]::GetFolderPath('CommonDesktopDirectory');
if ($pubDesktop) {{
    foreach ($lnkName in @('Lumen.lnk', 'gotohp.lnk')) {{
        $lnkPath = "$pubDesktop\$lnkName";
        if (Microsoft.PowerShell.Management\Test-Path -LiteralPath $lnkPath) {{
            Remove-FileNoReparse -Path $lnkPath -TrustedRoot $pubDesktop;
        }}
    }}
}}
"#,
        ps_mod = escape_powershell_single_quote(ps_module_path),
        win_dir = escape_powershell_single_quote(win_dir),
        remove_dir_safe_fn = PS_REMOVE_DIR_SAFE_FN,
        entries = entries_ps,
        reiux_roots = reiux_ps,
    )
}

#[cfg(any(windows, test))]
fn build_self_delete_script(ps_module_path: &str) -> String {
    format!(
        "$env:PSModulePath = '{ps_mod}';\n{remove_dir_safe_fn}\
        for ($i = 0; $i -lt 30; $i++) {{ \
            Microsoft.PowerShell.Utility\\Start-Sleep -Seconds 1; \
            if ($env:LUMEN_DELETE_TARGET -and $env:LUMEN_DELETE_ROOT) {{ \
                if ($env:LUMEN_DELETE_IS_DIR -eq '1') {{ \
                    Remove-DirSafe -Path $env:LUMEN_DELETE_TARGET -TrustedRoot $env:LUMEN_DELETE_ROOT; \
                }} else {{ \
                    Remove-FileNoReparse -Path $env:LUMEN_DELETE_TARGET -TrustedRoot $env:LUMEN_DELETE_ROOT; \
                }} \
            }} \
            if ($env:LUMEN_LOCAL_INSTALLER_CACHE -and $env:LUMEN_LOCAL_INSTALLER_ROOT) {{ \
                Remove-DirSafe -Path $env:LUMEN_LOCAL_INSTALLER_CACHE -TrustedRoot $env:LUMEN_LOCAL_INSTALLER_ROOT; \
            }} \
            if (-not $env:LUMEN_DELETE_TARGET -or -not (Microsoft.PowerShell.Management\\Test-Path -LiteralPath $env:LUMEN_DELETE_TARGET)) {{ break }} \
        }}",
        ps_mod = escape_powershell_single_quote(ps_module_path),
        remove_dir_safe_fn = PS_REMOVE_DIR_SAFE_FN,
    )
}

#[cfg(windows)]
fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = if chunk.len() > 1 { chunk[1] } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] } else { 0 };
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(windows)]
fn to_reg_expand_sz(s: &str) -> winreg::RegValue<'static> {
    let mut bytes: Vec<u8> = s
        .encode_utf16()
        .chain(std::iter::once(0u16))
        .flat_map(|u| u.to_le_bytes())
        .collect();
    if bytes.is_empty() {
        bytes.extend_from_slice(&[0, 0]);
    }
    winreg::RegValue {
        bytes: bytes.into(),
        vtype: winreg::enums::REG_EXPAND_SZ,
    }
}

#[cfg(windows)]
fn create_aumid_shortcut_com(target_exe: &Path, shortcut_path: &Path, aumid: &str) -> bool {
    use std::ffi::c_void;

    #[repr(C)]
    #[derive(Copy, Clone)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    #[repr(C)]
    #[derive(Copy, Clone)]
    struct PropertyKey {
        fmtid: Guid,
        pid: u32,
    }

    #[repr(C)]
    struct PropVariant {
        vt: u16,
        w_reserved1: u16,
        w_reserved2: u16,
        w_reserved3: u16,
        data1: *const u16,
        data2: usize,
    }

    #[repr(C)]
    struct IShellLinkWVtbl {
        query_interface:
            unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        get_path: *const c_void,
        get_id_list: *const c_void,
        set_id_list: *const c_void,
        get_description: *const c_void,
        set_description: *const c_void,
        get_working_directory: *const c_void,
        set_working_directory: unsafe extern "system" fn(*mut c_void, *const u16) -> i32,
        get_arguments: *const c_void,
        set_arguments: unsafe extern "system" fn(*mut c_void, *const u16) -> i32,
        get_hotkey: *const c_void,
        set_hotkey: *const c_void,
        get_show_cmd: *const c_void,
        set_show_cmd: *const c_void,
        get_icon_location: *const c_void,
        set_icon_location: unsafe extern "system" fn(*mut c_void, *const u16, i32) -> i32,
        set_relative_path: *const c_void,
        resolve: *const c_void,
        set_path: unsafe extern "system" fn(*mut c_void, *const u16) -> i32,
    }

    #[repr(C)]
    struct IPropertyStoreVtbl {
        query_interface:
            unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        get_count: *const c_void,
        get_at: *const c_void,
        get_value: *const c_void,
        set_value:
            unsafe extern "system" fn(*mut c_void, *const PropertyKey, *const PropVariant) -> i32,
        commit: unsafe extern "system" fn(*mut c_void) -> i32,
    }

    #[repr(C)]
    struct IPersistFileVtbl {
        query_interface:
            unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        get_class_id: *const c_void,
        is_dirty: *const c_void,
        load: *const c_void,
        save: unsafe extern "system" fn(*mut c_void, *const u16, i32) -> i32,
        save_completed: *const c_void,
        get_cur_file: *const c_void,
    }

    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> i32;
        fn CoUninitialize();
        fn CoCreateInstance(
            rclsid: *const Guid,
            p_unk_outer: *mut c_void,
            dw_cls_context: u32,
            riid: *const Guid,
            ppv: *mut *mut c_void,
        ) -> i32;
    }

    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const CLSCTX_INPROC_SERVER: u32 = 0x1;
    const VT_LPWSTR: u16 = 31;

    const CLSID_SHELL_LINK: Guid = Guid {
        data1: 0x00021401,
        data2: 0x0000,
        data3: 0x0000,
        data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };
    const IID_ISHELL_LINK_W: Guid = Guid {
        data1: 0x000214F9,
        data2: 0x0000,
        data3: 0x0000,
        data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };
    const IID_IPROPERTY_STORE: Guid = Guid {
        data1: 0x886D8EEB,
        data2: 0x8CF2,
        data3: 0x4446,
        data4: [0x8D, 0x02, 0xCD, 0xBA, 0x1D, 0xBD, 0xCF, 0x99],
    };
    const IID_IPERSIST_FILE: Guid = Guid {
        data1: 0x0000010B,
        data2: 0x0000,
        data3: 0x0000,
        data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };
    const PKEY_APP_USER_MODEL_ID: PropertyKey = PropertyKey {
        fmtid: Guid {
            data1: 0x9F4C2855,
            data2: 0x9F79,
            data3: 0x4B39,
            data4: [0xA8, 0xD0, 0xE1, 0xD4, 0x2D, 0xE1, 0xD5, 0xF3],
        },
        pid: 5,
    };

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0u16)).collect()
    }

    let target_wide = to_wide(&target_exe.to_string_lossy());
    let workdir_wide = target_exe
        .parent()
        .map(|p| to_wide(&p.to_string_lossy()))
        .unwrap_or_else(|| to_wide("."));
    let shortcut_wide = to_wide(&shortcut_path.to_string_lossy());
    let aumid_wide = to_wide(aumid);
    let empty_wide = to_wide("");

    unsafe {
        let hr_init = CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED);
        let should_uninit = hr_init == 0 || hr_init == 1;

        let mut shell_link: *mut c_void = std::ptr::null_mut();
        let hr = CoCreateInstance(
            &CLSID_SHELL_LINK,
            std::ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_ISHELL_LINK_W,
            &mut shell_link,
        );
        if hr < 0 || shell_link.is_null() {
            if should_uninit {
                CoUninitialize();
            }
            return false;
        }

        let sl_vtbl = &**(shell_link as *mut *const IShellLinkWVtbl);
        let mut ok = (sl_vtbl.set_path)(shell_link, target_wide.as_ptr()) >= 0;
        let _ = (sl_vtbl.set_arguments)(shell_link, empty_wide.as_ptr());
        let _ = (sl_vtbl.set_working_directory)(shell_link, workdir_wide.as_ptr());
        let _ = (sl_vtbl.set_icon_location)(shell_link, target_wide.as_ptr(), 0);

        if ok {
            let mut prop_store: *mut c_void = std::ptr::null_mut();
            if (sl_vtbl.query_interface)(shell_link, &IID_IPROPERTY_STORE, &mut prop_store) >= 0
                && !prop_store.is_null()
            {
                let ps_vtbl = &**(prop_store as *mut *const IPropertyStoreVtbl);
                let pv = PropVariant {
                    vt: VT_LPWSTR,
                    w_reserved1: 0,
                    w_reserved2: 0,
                    w_reserved3: 0,
                    data1: aumid_wide.as_ptr(),
                    data2: 0,
                };
                let hr_set = (ps_vtbl.set_value)(prop_store, &PKEY_APP_USER_MODEL_ID, &pv);
                let hr_commit = if hr_set >= 0 {
                    (ps_vtbl.commit)(prop_store)
                } else {
                    hr_set
                };
                ok = hr_set >= 0 && hr_commit >= 0;
                let _ = (ps_vtbl.release)(prop_store);
            } else {
                ok = false;
            }
        }

        let mut saved = false;
        if ok {
            let mut persist_file: *mut c_void = std::ptr::null_mut();
            if (sl_vtbl.query_interface)(shell_link, &IID_IPERSIST_FILE, &mut persist_file) >= 0
                && !persist_file.is_null()
            {
                let pf_vtbl = &**(persist_file as *mut *const IPersistFileVtbl);
                saved = (pf_vtbl.save)(persist_file, shortcut_wide.as_ptr(), 1) >= 0;
                let _ = (pf_vtbl.release)(persist_file);
            }
        }

        let _ = (sl_vtbl.release)(shell_link);
        if should_uninit {
            CoUninitialize();
        }
        saved
    }
}

#[cfg(windows)]
fn create_windows_shortcut(target_exe: &Path, shortcut_path: &Path) -> Result<(), String> {
    if create_aumid_shortcut_com(target_exe, shortcut_path, APP_AUMID) {
        return Ok(());
    }

    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x08000000;
    let ps_module_path = get_system_ps_module_path();
    let script = build_create_shortcut_ps_script(&ps_module_path);
    let ps_exe = get_system_powershell()
        .ok_or_else(|| "Could not find Windows PowerShell to create a shortcut.".to_string())?;
    let output = Command::new(&ps_exe)
        .creation_flags(CREATE_NO_WINDOW)
        .env("PSModulePath", &ps_module_path)
        .env("LUMEN_SHORTCUT_PATH", shortcut_path)
        .env("LUMEN_TARGET_EXE", target_exe)
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
        .output()
        .map_err(|e| format!("Could not create the shortcut: {}", e))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).to_string());
    }
    Ok(())
}

#[cfg(windows)]
fn register_windows_uninstall(
    install_dir: &Path,
    main_exe: &Path,
    uninstaller_exe: &Path,
) -> Result<(), String> {
    use winreg::enums::*;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let reg_path = format!(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{}",
        UNINSTALL_REG_KEY_NAME
    );
    let (key, _) = hkcu
        .create_subkey(&reg_path)
        .map_err(|e| e.to_string())?;

    key.set_value("DisplayName", &APP_DISPLAY_NAME).map_err(|e| e.to_string())?;
    key.set_value("DisplayVersion", &installer_app_version()).map_err(|e| e.to_string())?;
    key.set_value("Publisher", &"Reiux").map_err(|e| e.to_string())?;
    key.set_value("InstallLocation", &install_dir.to_string_lossy().to_string())
        .map_err(|e| e.to_string())?;
    key.set_value(
        "DisplayIcon",
        &format!("{},0", main_exe.to_string_lossy()),
    )
    .map_err(|e| e.to_string())?;
    key.set_value("UninstallString", &format!("\"{}\"", uninstaller_exe.to_string_lossy()))
        .map_err(|e| e.to_string())?;
    key.set_value("QuietUninstallString", &format!("\"{}\" --silent", uninstaller_exe.to_string_lossy()))
        .map_err(|e| e.to_string())?;
    key.set_value("URLInfoAbout", &"https://github.com/Reiux/Lumen")
        .map_err(|e| e.to_string())?;

    // Register Windows Toast Notification AUMID display name & icon so
    // Windows Action Center shows "Lumen" / "Lumen Dev" + app icon instead of raw AUMID.
    // Sync icon path with lumen-tauri (`%APPDATA%\<CONFIG_DIR_NAME>\app-icon.png`) so
    // installer and app never fight over IconUri and wipe user notification preferences.
    let icon_path = env::var("APPDATA")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(|appdata| PathBuf::from(appdata).join(CONFIG_DIR_NAME))
        .unwrap_or_else(|| install_dir.to_path_buf())
        .join("app-icon.png");
    if let Some(parent) = icon_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&icon_path, WINDOWS_NOTIFICATION_ICON_PNG);
    let icon_path_str = icon_path.to_string_lossy().to_string();

    let aumid_subkey = format!("Software\\Classes\\AppUserModelId\\{}", APP_AUMID);
    let notif_settings_subkey = format!(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings\\{}",
        APP_AUMID
    );
    let needs_cache_reset = match hkcu.open_subkey(&aumid_subkey) {
        Ok(existing) => {
            let vtype_mismatch = existing
                .get_raw_value("DisplayName")
                .map(|v| v.vtype != REG_EXPAND_SZ)
                .unwrap_or(true)
                || existing
                    .get_raw_value("IconUri")
                    .map(|v| v.vtype != REG_EXPAND_SZ)
                    .unwrap_or(true);
            let name_mismatch = existing
                .get_value::<String, _>("DisplayName")
                .map(|v| v != APP_DISPLAY_NAME)
                .unwrap_or(true);
            vtype_mismatch || name_mismatch
        }
        Err(_) => false,
    };

    if needs_cache_reset {
        let _ = hkcu.delete_subkey_all(&aumid_subkey);
        let _ = hkcu.delete_subkey_all(&notif_settings_subkey);
    }
    if let Ok((aumid_key, _)) = hkcu.create_subkey(&aumid_subkey) {
        let _ = aumid_key.set_raw_value("DisplayName", &to_reg_expand_sz(APP_DISPLAY_NAME));
        let _ = aumid_key.set_raw_value("IconUri", &to_reg_expand_sz(&icon_path_str));
        let _ = aumid_key.set_value("IconBackgroundColor", &"FF121316");
    }

    Ok(())
}

#[cfg(windows)]
fn remove_legacy_nsis_installation(modern_dir: Option<&Path>) -> Result<(), String> {
    if IS_DEV_CHANNEL {
        return Ok(());
    }
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use winreg::enums::*;
    use winreg::RegKey;

    const CREATE_NO_WINDOW: u32 = 0x08000000;

    let hkcu_modern = get_hkcu_modern_install();
    let is_protected_modern = |p: &Path| -> bool {
        if is_modern_v2_dir(p, hkcu_modern.as_ref()) {
            return true;
        }
        if let Some(md) = modern_dir {
            let same = p
                .canonicalize()
                .ok()
                .zip(md.canonicalize().ok())
                .map(|(a, b)| a == b)
                .unwrap_or_else(|| p == md);
            if same && !p.join("wails.json").is_file() {
                return true;
            }
        }
        false
    };

    let (trusted_root_dirs, trusted_roots) = get_trusted_program_files_roots();

    let mut legacy_entries: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut push_verified_legacy = |candidate: &Path, pf_root: &Path| {
        if !candidate.is_dir()
            || check_not_symlink_or_reparse(pf_root).is_err()
            || check_not_symlink_or_reparse(candidate).is_err()
            || is_protected_modern(candidate)
        {
            return;
        }
        if let Ok(canon) = candidate.canonicalize() {
            let clean = PathBuf::from(strip_windows_verbatim_prefix(&canon.to_string_lossy()));
            if check_not_symlink_or_reparse(&canon).is_err() || is_protected_modern(&clean) {
                return;
            }
            let has_marker = has_legacy_nsis_marker(&clean);
            let clean_str = clean.to_string_lossy();
            let root_str = pf_root.to_string_lossy();
            let single_root = [root_str.to_string()];
            if is_exact_legacy_program_files_subpath(&clean_str, &single_root)
                && is_verified_legacy_dir_candidate(&clean_str, &trusted_roots, has_marker)
            {
                legacy_entries.push((clean, pf_root.to_path_buf()));
            }
        }
    };

    // 1. Scan OS-verified Program Files folders (SHGetKnownFolderPath / HKLM / system-root derived, never process env vars)
    for pf_root in &trusted_root_dirs {
        let candidates = [
            pf_root.join("Reiux").join("Lumen"),
            pf_root.join("Lumen"),
            pf_root.join("gotohp"),
        ];
        for p in &candidates {
            push_verified_legacy(p, pf_root);
        }
    }

    // 2. Scan HKLM and WOW6432Node Uninstall registry keys ONLY (never HKCU for elevated deletion)
    let hklm_hives = [
        "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
        "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
    ];
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);

    let mut has_hklm_legacy_registry = false;
    for root_path in hklm_hives {
        if let Ok(uninstall_root) = hklm.open_subkey(root_path) {
            for key_name in uninstall_root.enum_keys().filter_map(|r| r.ok()) {
                let lower_key = key_name.to_lowercase();
                if lower_key == "reiuxlumen"
                    || lower_key == "reiux lumen"
                    || lower_key == "gotohp"
                    || lower_key == "lumen"
                {
                    has_hklm_legacy_registry = true;
                    if let Ok(app_key) = uninstall_root.open_subkey(&key_name) {
                        if let Some(p) = extract_dir_from_reg_key(&app_key) {
                            for pf_root in &trusted_root_dirs {
                                let single_root = [pf_root.to_string_lossy().to_string()];
                                if is_exact_legacy_program_files_subpath(&p.to_string_lossy(), &single_root) {
                                    push_verified_legacy(&p, pf_root);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let has_public_desktop_legacy = get_trusted_public_desktop_dir()
        .map(|desktop| {
            is_regular_non_reparse_file(&desktop.join("Lumen.lnk"))
                || is_regular_non_reparse_file(&desktop.join("gotohp.lnk"))
        })
        .unwrap_or(false);
    let has_public_legacy = get_trusted_program_data_dir()
        .map(|common_appdata| {
            let start_menu_programs = common_appdata
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs");
            is_regular_non_reparse_file(&start_menu_programs.join("gotohp.lnk"))
                || is_regular_non_reparse_file(&start_menu_programs.join("Reiux").join("Lumen.lnk"))
                || is_regular_non_reparse_file(&start_menu_programs.join("Lumen.lnk"))
        })
        .unwrap_or(false)
        || has_public_desktop_legacy;

    if legacy_entries.is_empty() && !has_hklm_legacy_registry && !has_public_legacy {
        cleanup_user_legacy_shortcuts_and_hkcu();
        return Ok(());
    }

    legacy_entries.sort();
    legacy_entries.dedup();

    // Build elevated PowerShell script to cleanly uninstall and purge legacy Program Files & HKLM
    let legacy_entry_strs: Vec<(String, String)> = legacy_entries
        .iter()
        .map(|(d, root)| (d.to_string_lossy().to_string(), root.to_string_lossy().to_string()))
        .collect();
    let reiux_entry_strs: Vec<(String, String)> = trusted_root_dirs
        .iter()
        .map(|pf_root| {
            (
                pf_root.join("Reiux").to_string_lossy().to_string(),
                pf_root.to_string_lossy().to_string(),
            )
        })
        .collect();

    let win_dir = get_os_windows_dir();
    let ps_module_path = build_ps_module_path_from_win_dir(&win_dir.to_string_lossy());
    let script = build_legacy_cleanup_script(
        &ps_module_path,
        &win_dir.to_string_lossy(),
        &legacy_entry_strs,
        &reiux_entry_strs,
    );

    // Encode script to UTF-16LE Base64 for PowerShell -EncodedCommand to avoid writing a temp script
    let utf16_bytes: Vec<u8> = script.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let b64_encoded = encode_base64(&utf16_bytes);

    let ps_path = get_system_powershell()
        .ok_or_else(|| "Could not find Windows PowerShell to remove the older install.".to_string())?;
    let elevate_script = build_elevate_script(&ps_module_path);
    let output = Command::new(&ps_path)
        .env("PSModulePath", &ps_module_path)
        .env("LUMEN_PS_EXE", &ps_path)
        .env("LUMEN_ENCODED_CMD", &b64_encoded)
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &elevate_script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Could not ask for administrator permission to remove the older install: {}", e))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let detail = if stderr.is_empty() {
            "Administrator permission was canceled or denied.".to_string()
        } else {
            stderr
        };
        return Err(format!("Could not remove the older Lumen install: {}", detail));
    }

    cleanup_user_legacy_shortcuts_and_hkcu();
    Ok(())
}

#[cfg(windows)]
fn cleanup_user_legacy_shortcuts_and_hkcu() {
    use winreg::enums::*;
    use winreg::RegKey;

    if let Ok(appdata) = env::var("APPDATA") {
        let user_start = PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs");
        let _ = fs::remove_file(user_start.join("gotohp.lnk"));
        let _ = fs::remove_file(user_start.join("Reiux").join("Lumen.lnk"));
        let _ = fs::remove_file(user_start.join("Reiux").join("gotohp.lnk"));
        let _ = fs::remove_dir(user_start.join("Reiux"));
    }
    if let Ok(userprofile) = env::var("USERPROFILE") {
        let user_desktop = PathBuf::from(userprofile).join("Desktop");
        let _ = fs::remove_file(user_desktop.join("gotohp.lnk"));
    }

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(uninstall_root) = hkcu.open_subkey_with_flags("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall", KEY_WRITE) {
        let _ = uninstall_root.delete_subkey_all("ReiuxLumen");
        let _ = uninstall_root.delete_subkey_all("Reiux Lumen");
        let _ = uninstall_root.delete_subkey_all("gotohp");
    }
}

#[cfg(windows)]
fn unregister_windows_uninstall() -> Result<(), String> {
    use winreg::enums::*;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let reg_path = format!(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{}",
        UNINSTALL_REG_KEY_NAME
    );
    let _ = hkcu.delete_subkey_all(&reg_path);
    let aumid_subkey = format!("Software\\Classes\\AppUserModelId\\{}", APP_AUMID);
    let _ = hkcu.delete_subkey_all(&aumid_subkey);
    let _ = hkcu.delete_subkey_all(format!(
        "Software\\Classes\\*\\shell\\{}",
        CONTEXT_MENU_REG_KEY_NAME
    ));
    let _ = hkcu.delete_subkey_all(format!(
        "Software\\Classes\\Directory\\shell\\{}",
        CONTEXT_MENU_REG_KEY_NAME
    ));
    if !IS_DEV_CHANNEL {
        let _ = hkcu.delete_subkey_all("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\ReiuxLumen");
        let _ = hkcu.delete_subkey_all("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\gotohp");
    }

    Ok(())
}

#[cfg(windows)]
fn schedule_self_deletion(install_dir: &Path, delete_dir: bool) {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x08000000;

    if check_not_symlink_or_reparse(install_dir).is_err() {
        return;
    }
    let Some(delete_root) = install_dir.parent() else {
        return;
    };
    let target_path = if delete_dir {
        install_dir.to_path_buf()
    } else {
        let exe = install_dir.join("uninstall.exe");
        if check_not_symlink_or_reparse(&exe).is_err() {
            return;
        }
        exe
    };

    let (local_installer_root, local_installer) = get_trusted_local_appdata_root()
        .map(|l| {
            let cache = l.join("com.reiux.lumen.installer");
            (l, cache)
        })
        .unwrap_or_default();

    let ps_module_path = get_system_ps_module_path();
    let script = build_self_delete_script(&ps_module_path);

    if let Some(ps_path) = get_system_powershell() {
        let _ = Command::new(ps_path)
            .env("PSModulePath", &ps_module_path)
            .env("LUMEN_DELETE_TARGET", &target_path)
            .env("LUMEN_DELETE_ROOT", delete_root)
            .env("LUMEN_DELETE_IS_DIR", if delete_dir { "1" } else { "0" })
            .env("LUMEN_LOCAL_INSTALLER_CACHE", &local_installer)
            .env("LUMEN_LOCAL_INSTALLER_ROOT", &local_installer_root)
            .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

fn main() {
    // Clean up any stale legacy installer cache in Roaming AppData
    #[cfg(windows)]
    {
        if let Ok(appdata) = env::var("APPDATA") {
            let appdata_path = PathBuf::from(&appdata);
            let legacy_roaming = appdata_path.join("com.reiux.lumen.installer");
            if let Ok(safe_dir) = validate_path_within_root(&appdata_path, &legacy_roaming) {
                if safe_dir.exists() {
                    let _ = remove_config_dir_safe(&safe_dir);
                }
            }
        }
    }

    let args: Vec<String> = env::args().collect();
    if args.iter().any(|a| a == "--silent" || a == "-s") && is_uninstall_invocation() {
        let purge_config = args.iter().any(|a| a == "--purge-config" || a == "--purge");
        let exit_code = match run_uninstall_sync(purge_config) {
            Ok(()) => 0,
            Err(err) => {
                eprintln!("Silent uninstall failed: {}", err);
                1
            }
        };
        std::process::exit(exit_code);
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            get_setup_info,
            pick_directory,
            is_app_running,
            kill_running_app,
            start_install,
            start_uninstall,
            launch_app,
            minimize_installer,
            close_installer,
            start_dragging,
            show_window,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Lumen installer");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_safe_dedicated_install_dir() {
        assert!(!is_safe_dedicated_install_dir(Path::new("/")));
        assert!(!is_safe_dedicated_install_dir(Path::new("C:\\")));
        assert!(!is_safe_dedicated_install_dir(Path::new("Lumen")));
        assert!(!is_safe_dedicated_install_dir(Path::new("relative/Lumen")));
        assert!(!is_safe_dedicated_install_dir(Path::new("C:\\Lumen\\..")));
        assert!(!is_safe_dedicated_install_dir(Path::new("/home/user/Downloads")));
        assert!(!is_safe_dedicated_install_dir(Path::new("C:\\Users\\User\\Desktop")));
        assert!(!is_safe_dedicated_install_dir(Path::new("C:\\Users\\User\\Downloads\\Lumen\\..")));
        assert!(!is_safe_dedicated_install_dir(Path::new("/home/user/Desktop/Lumen/..")));
        assert!(is_safe_dedicated_install_dir(Path::new("/home/user/.local/share/Lumen")));
        assert!(is_safe_dedicated_install_dir(Path::new("/home/user/.local/share/Lumen-dev")));
        assert!(is_safe_dedicated_install_dir(Path::new("C:\\Users\\User\\AppData\\Local\\Programs\\Lumen")));
        assert!(is_safe_dedicated_install_dir(Path::new("C:\\Users\\User\\AppData\\Local\\Programs\\Lumen Dev")));
        assert!(is_safe_dedicated_install_dir(Path::new("C:\\Program Files\\Reiux\\Lumen")));
        assert!(is_safe_dedicated_install_dir(Path::new("C:\\Program Files\\Lumen")));
    }

    #[test]
    fn test_normalize_path_preserves_windows_drive_and_root() {
        assert_eq!(normalize_path(Path::new("C:\\Lumen\\..")), PathBuf::from("C:/"));
        assert_eq!(
            normalize_path(Path::new("C:\\Users\\User\\Downloads\\Lumen\\..")),
            PathBuf::from("C:/Users/User/Downloads")
        );
        assert_eq!(normalize_path(Path::new("/home/../Lumen")), PathBuf::from("/Lumen"));
    }

    #[test]
    fn test_is_older_version() {
        assert!(is_older_version("1.0.0", "1.1.0"));
        assert!(is_older_version("v1.0.0", "1.1.0"));
        assert!(is_older_version("1.0.9", "1.1.0"));
        assert!(is_older_version("0.9.0", "1.0.0"));
        assert!(is_older_version("2.1.0-beta.1", "2.1.0"));
        assert!(!is_older_version("2.1.0", "2.1.0-beta.1"));
        assert!(!is_older_version("1.1.0", "1.1.0"));
        assert!(!is_older_version("1.2.0", "1.1.0"));
        assert!(!is_older_version("2.0.0", "1.1.0"));
    }

    #[test]
    fn test_find_app_binary_uses_platform_names() {
        let dir = env::temp_dir().join(format!("lumen_inst_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        assert!(find_app_binary(&dir).is_none());
        let expected = dir.join(app_binary_names()[1]);
        fs::write(&expected, b"bin").unwrap();
        assert_eq!(find_app_binary(&dir).as_deref(), Some(expected.as_path()));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_strip_verbatim_and_verified_legacy_dir_candidate() {
        assert_eq!(
            strip_windows_verbatim_prefix(r"\\?\C:\Program Files\Lumen"),
            r"C:\Program Files\Lumen"
        );
        assert_eq!(
            normalize_path(Path::new(r"\\?\C:\Program Files\Lumen")),
            PathBuf::from("C:/Program Files/Lumen")
        );
        assert!(is_safe_dedicated_install_dir(Path::new(r"\\?\C:\Program Files\Lumen")));
        assert!(!is_safe_dedicated_install_dir(Path::new(r"\\?\C:\Windows\System32")));

        let trusted = vec![
            r"c:\program files\".to_string(),
            r"c:\program files (x86)\".to_string(),
        ];
        assert!(is_verified_legacy_dir_candidate(
            r"\\?\C:\Program Files\Reiux\Lumen",
            &trusted,
            true
        ));
        // Reject spoofed user directory outside trusted OS roots
        assert!(!is_verified_legacy_dir_candidate(
            r"C:\Users\StdUser\FakePF\Lumen",
            &trusted,
            true
        ));
        // Reject directories lacking legacy NSIS markers
        assert!(!is_verified_legacy_dir_candidate(
            r"C:\Program Files\Lumen",
            &trusted,
            false
        ));
        // Reject prefix confusion where root lacks trailing boundary
        assert!(!is_verified_legacy_dir_candidate(
            r"C:\Program Files Evil\Lumen",
            &trusted,
            true
        ));
        // Reject dev-channel folders even when inside trusted roots with markers
        assert!(!is_verified_legacy_dir_candidate(
            r"C:\Program Files\Lumen Dev",
            &trusted,
            true
        ));
        assert!(!is_verified_legacy_dir_candidate(
            r"C:\Program Files\lumen-dev",
            &trusted,
            true
        ));
        assert!(!is_verified_legacy_dir_candidate(
            r"C:\Program Files\Reiux\Lumen Dev",
            &trusted,
            true
        ));
        assert!(!is_verified_legacy_dir_candidate(
            r"C:\Program Files\Reiux\Lumen-dev",
            &trusted,
            true
        ));
    }

    #[test]
    fn test_escape_powershell_single_quote() {
        assert_eq!(escape_powershell_single_quote("C:\\Apps\\Lumen"), "C:\\Apps\\Lumen");
        assert_eq!(escape_powershell_single_quote("O'Reilly"), "O''Reilly");
        assert_eq!(
            escape_powershell_single_quote("a\u{2018}b\u{2019}c\u{201A}d\u{201B}e"),
            "a\u{2018}\u{2018}b\u{2019}\u{2019}c\u{201A}\u{201A}d\u{201B}\u{201B}e"
        );
        assert_eq!(
            escape_powershell_single_quote("line1\r\nline2\0'end"),
            "line1line2''end"
        );
    }

    #[test]
    fn test_is_safe_dedicated_install_dir_rejects_device_and_globalroot() {
        assert!(!is_safe_dedicated_install_dir(Path::new(r"\\.\C:\Program Files\Lumen")));
        assert!(!is_safe_dedicated_install_dir(Path::new("//./C:/Program Files/Lumen")));
        assert!(!is_safe_dedicated_install_dir(Path::new(
            r"\\?\GLOBALROOT\Device\HarddiskVolume1\Program Files\Lumen"
        )));
        assert!(!is_safe_dedicated_install_dir(Path::new(
            "//?/GLOBALROOT/Device/HarddiskVolume1/Program Files/Lumen"
        )));
        assert!(!is_safe_dedicated_install_dir(Path::new(
            r"\\?\GlobalRoot\Device\HarddiskVolume1\Lumen"
        )));
    }

    #[test]
    fn test_is_safe_dedicated_install_dir_rejects_unc_paths() {
        assert!(!is_explicit_absolute_path_str(r"\\attacker\share\Lumen"));
        assert!(!is_explicit_absolute_path_str("//attacker/share/Lumen"));
        assert!(is_explicit_absolute_path_str(r"C:\Program Files\Lumen"));
        assert!(is_explicit_absolute_path_str("C:/Program Files/Lumen"));
        assert!(is_explicit_absolute_path_str("/opt/Lumen"));

        assert!(!is_safe_dedicated_install_dir(Path::new(r"\\attacker\share\Lumen")));
        assert!(!is_safe_dedicated_install_dir(Path::new("//attacker/share/Lumen")));
        assert!(!is_safe_dedicated_install_dir(Path::new(
            r"\\?\UNC\attacker\share\Lumen"
        )));
        assert!(!is_safe_dedicated_install_dir(Path::new(
            "//?/UNC/attacker/share/Lumen"
        )));
    }

    #[test]
    fn test_extract_exe_path_from_uninstall_string_turkish_i() {
        // Turkish capital dotted 'İ' (\u{0130}) expands from 2 bytes to 3 bytes under
        // Unicode .to_lowercase(), which previously panicked when slicing clean[..idx + 4].
        let input = "\"C:\\Users\\\u{0130}stanbul\\AppData\\Local\\Programs\\Lumen\\uninstall.exe\" --silent";
        let extracted = extract_exe_path_from_uninstall_string(input);
        assert_eq!(
            extracted,
            PathBuf::from("C:\\Users\\\u{0130}stanbul\\AppData\\Local\\Programs\\Lumen\\uninstall.exe")
        );

        let upper_ext = "C:\\\u{0130}\u{0130}\u{0130}\\Lumen\\UNINSTALL.EXE /S";
        assert_eq!(
            extract_exe_path_from_uninstall_string(upper_ext),
            PathBuf::from("C:\\\u{0130}\u{0130}\u{0130}\\Lumen\\UNINSTALL.EXE")
        );
    }

    #[test]
    fn test_ensure_dedicated_install_subdir() {
        let base = PathBuf::from("/opt/apps");
        assert_eq!(
            ensure_dedicated_install_subdir(&base),
            base.join(channel_install_dir_name())
        );

        let already_lumen = PathBuf::from("/opt/apps/Lumen");
        assert_eq!(ensure_dedicated_install_subdir(&already_lumen), already_lumen);

        let already_dev = PathBuf::from("/opt/apps/Lumen-dev");
        assert_eq!(ensure_dedicated_install_subdir(&already_dev), already_dev);

        let already_win_dev = PathBuf::from("D:\\Apps\\Lumen Dev");
        assert_eq!(ensure_dedicated_install_subdir(&already_win_dev), already_win_dev);
    }

    #[test]
    fn test_config_has_launch_minimized_and_run_command() {
        assert!(config_has_launch_minimized("preferences:\n  launch_on_startup_minimized: true\n"));
        assert!(config_has_launch_minimized("{\"preferences\":{\"launch_on_startup_minimized\": true}}"));
        assert!(!config_has_launch_minimized("preferences:\n  launch_on_startup_minimized: false\n"));
        assert!(!config_has_launch_minimized("# launch_on_startup_minimized: true\n"));

        let exe = Path::new("C:\\Users\\Rei\\AppData\\Local\\Programs\\Lumen\\Lumen.exe");
        assert_eq!(
            format_windows_run_command(exe, true),
            "\"C:\\Users\\Rei\\AppData\\Local\\Programs\\Lumen\\Lumen.exe\" --minimized"
        );
        assert_eq!(
            format_windows_run_command(exe, false),
            "\"C:\\Users\\Rei\\AppData\\Local\\Programs\\Lumen\\Lumen.exe\""
        );
    }

    #[test]
    fn test_resolve_launch_binary() {
        set_last_installed_dir(None);
        assert!(resolve_launch_binary("/tmp/not-lumen").is_err());

        let base = env::temp_dir().join(format!("lumen_launch_test_{}", std::process::id()));
        let dir = base.join("Lumen");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&dir).unwrap();

        let missing = resolve_launch_binary(&dir.to_string_lossy());
        assert!(missing.is_err());

        let expected = dir.join(app_binary_names()[0]);
        fs::write(&expected, b"bin").unwrap();

        // Arbitrary unrecorded directory must be rejected even if binary exists
        assert!(resolve_launch_binary(&dir.to_string_lossy()).is_err());

        // Recording the install directory allows resolving the binary
        let canon_dir = dir.canonicalize().unwrap();
        set_last_installed_dir(Some(canon_dir.clone()));
        let found = resolve_launch_binary(&dir.to_string_lossy()).unwrap();
        assert_eq!(found.0, canon_dir);
        assert_eq!(found.1, canon_dir.join(app_binary_names()[0]));

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            // Symlinked binary inside recorded install directory must be rejected
            let real_bin = base.join("real_bin");
            fs::write(&real_bin, b"bin").unwrap();
            let _ = fs::remove_file(&expected);
            symlink(&real_bin, &expected).unwrap();
            assert!(resolve_launch_binary(&dir.to_string_lossy()).is_err());

            // Symlinked install directory must be rejected
            let sym_dir = base.join("Lumen-dev");
            symlink(&dir, &sym_dir).unwrap();
            set_last_installed_dir(Some(sym_dir.clone()));
            assert!(resolve_launch_binary(&sym_dir.to_string_lossy()).is_err());
        }

        set_last_installed_dir(None);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_operation_guard_prevents_concurrent_runs() {
        let guard = OperationGuard::try_acquire().expect("first acquire should succeed");
        assert!(OperationGuard::try_acquire().is_err());
        drop(guard);
        let guard2 = OperationGuard::try_acquire().expect("acquire after drop should succeed");
        drop(guard2);
    }

    #[cfg(unix)]
    #[test]
    fn test_remove_safe_helpers_reject_symlinks() {
        use std::os::unix::fs::symlink;

        let base = env::temp_dir().join(format!("lumen_symlink_rm_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let target_dir = base.join("real_target");
        fs::create_dir_all(&target_dir).unwrap();
        let target_file = target_dir.join("keep.txt");
        fs::write(&target_file, b"keep").unwrap();

        let link_dir = base.join("link_dir");
        symlink(&target_dir, &link_dir).unwrap();
        assert!(remove_config_dir_safe(&link_dir).is_err());
        assert!(target_file.exists());

        let link_file = base.join("link_file");
        symlink(&target_file, &link_file).unwrap();
        assert!(remove_file_safe(&link_file).is_err());
        assert!(target_file.exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_remove_file_safe_ignores_not_found() {
        let missing = env::temp_dir().join(format!(
            "lumen_missing_file_test_{}_absent.txt",
            std::process::id()
        ));
        let _ = fs::remove_file(&missing);
        assert_eq!(remove_file_safe(&missing), Ok(()));
    }

    #[cfg(unix)]
    #[test]
    fn test_remove_file_safe_returns_err_on_non_not_found_and_rejects_symlinks() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        struct RestoreDirMode {
            dir: PathBuf,
            mode: u32,
        }

        impl Drop for RestoreDirMode {
            fn drop(&mut self) {
                let _ = fs::set_permissions(&self.dir, fs::Permissions::from_mode(self.mode));
            }
        }

        let base = env::temp_dir().join(format!("lumen_rm_err_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let locked_dir = base.join("locked");
        fs::create_dir_all(&locked_dir).unwrap();
        let locked_file = locked_dir.join("binary");
        fs::write(&locked_file, b"keep").unwrap();

        // Missing file returns Ok(()).
        assert_eq!(remove_file_safe(&base.join("missing")), Ok(()));

        // Symlink is rejected and target stays intact.
        let link_file = base.join("link");
        symlink(&locked_file, &link_file).unwrap();
        assert!(remove_file_safe(&link_file).is_err());
        assert!(locked_file.exists());

        // Read-only parent directory causes a non-NotFound error (PermissionDenied).
        fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o555)).unwrap();
        let restore_guard = RestoreDirMode {
            dir: locked_dir.clone(),
            mode: 0o755,
        };

        let result = remove_file_safe(&locked_file);
        drop(restore_guard);
        assert!(
            result.is_err(),
            "expected remove_file_safe to return Err on non-NotFound error, got {:?}",
            result
        );
        assert!(locked_file.exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn test_default_unix_install_dir_rejects_missing_or_invalid_home() {
        let tmp_str = env::temp_dir().to_string_lossy().to_string();
        for bad in [None, Some(""), Some("   "), Some("relative/home")] {
            let err = default_unix_install_dir_from_home(bad)
                .expect_err("missing/invalid HOME must return Err");
            assert!(
                !err.contains(&tmp_str) && !err.contains("/tmp"),
                "error must not fall back to temp dir: {err}"
            );
            assert!(err.contains("HOME") && err.contains("--dir"), "unexpected error: {err}");
        }
        let ok = default_unix_install_dir_from_home(Some("/home/alice")).unwrap();
        assert_eq!(
            ok,
            PathBuf::from("/home/alice/.local/share").join(INSTALL_DIR_NAME_UNIX)
        );
    }

    #[test]
    fn test_has_legacy_nsis_marker_and_legacy_subpaths() {
        let base = env::temp_dir().join(format!("lumen_legacy_marker_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        // Generic uninstall.exe or bare wails.json must NOT qualify as a legacy Lumen marker.
        fs::write(base.join("uninstall.exe"), b"generic").unwrap();
        assert!(!has_legacy_nsis_marker(&base));
        fs::write(base.join("wails.json"), b"{}").unwrap();
        assert!(!has_legacy_nsis_marker(&base));

        // Symlinked Lumen.exe must NOT qualify.
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let real_bin = base.join("real.exe");
            fs::write(&real_bin, b"exe").unwrap();
            symlink(&real_bin, base.join("Lumen.exe")).unwrap();
            assert!(!has_legacy_nsis_marker(&base));
            fs::remove_file(base.join("Lumen.exe")).unwrap();
        }

        // Lumen/gotohp-specific regular files qualify.
        for marker in ["Lumen.exe", "gotohp.exe", "Uninstall Lumen.exe"] {
            let p = base.join(marker);
            fs::write(&p, b"exe").unwrap();
            assert!(has_legacy_nsis_marker(&base), "expected {marker} to match");
            fs::remove_file(&p).unwrap();
        }
        let _ = fs::remove_dir_all(&base);

        let pf_roots = vec![
            r"c:\program files\".to_string(),
            r"c:\program files (x86)\".to_string(),
        ];
        assert!(is_exact_legacy_program_files_subpath(r"C:\Program Files\Reiux\Lumen", &pf_roots));
        assert!(is_exact_legacy_program_files_subpath(r"C:\Program Files\Lumen", &pf_roots));
        assert!(is_exact_legacy_program_files_subpath(r"C:\Program Files (x86)\gotohp", &pf_roots));
        assert!(!is_exact_legacy_program_files_subpath(r"C:\Program Files\Other\Lumen", &pf_roots));
        assert!(!is_exact_legacy_program_files_subpath(r"C:\Program Files\Lumen Dev", &pf_roots));
        assert!(!is_exact_legacy_program_files_subpath(r"C:\Program Files\lumen-dev", &pf_roots));
        assert!(!is_exact_legacy_program_files_subpath(
            r"C:\Users\alice\AppData\Local\Programs\Lumen",
            &pf_roots
        ));

        let local_root = r"C:\Users\alice\AppData\Local";
        assert!(is_verified_user_local_legacy_dir(
            r"C:\Users\alice\AppData\Local\Programs\Lumen",
            local_root,
            true
        ));
        assert!(is_verified_user_local_legacy_dir(
            r"C:\Users\alice\AppData\Local\gotohp",
            local_root,
            true
        ));
        assert!(!is_verified_user_local_legacy_dir(
            r"C:\Program Files\Lumen",
            local_root,
            true
        ));
        assert!(!is_verified_user_local_legacy_dir(
            r"C:\Users\alice\AppData\Local\Lumen Dev",
            local_root,
            true
        ));
        assert!(!is_verified_user_local_legacy_dir(
            r"C:\Users\alice\AppData\LocalEvil\Lumen",
            local_root,
            true
        ));
        assert!(!is_verified_user_local_legacy_dir(
            r"C:\Users\alice\AppData\Local\Lumen",
            local_root,
            false
        ));
        assert!(!is_verified_legacy_dir_candidate(
            r"C:\Program Files\LumenDev",
            &pf_roots,
            true
        ));
        assert!(is_under_root_boundary(
            Path::new(r"C:\Program Files\Lumen"),
            Path::new(r"C:\Program Files")
        ));
        assert!(!is_under_root_boundary(
            Path::new(r"C:\Program Files Evil\Lumen"),
            Path::new(r"C:\Program Files")
        ));
    }

    #[test]
    fn test_powershell_scripts_hardened() {
        let ps_mod = build_ps_module_path_from_win_dir(r"C:\Windows\");
        assert_eq!(ps_mod, r"C:\Windows\System32\WindowsPowerShell\v1.0\Modules");

        let elevate = build_elevate_script(&ps_mod);
        let cleanup = build_legacy_cleanup_script(
            &ps_mod,
            r"C:\Windows",
            &[(r"C:\Program Files\Reiux\Lumen".to_string(), r"C:\Program Files".to_string())],
            &[(r"C:\Program Files\Reiux".to_string(), r"C:\Program Files".to_string())],
        );
        let running = build_is_app_running_ps_script(&ps_mod);
        let kill = build_kill_running_app_ps_script(&ps_mod);
        let shortcut = build_create_shortcut_ps_script(&ps_mod);
        let self_del = build_self_delete_script(&ps_mod);

        let expected_mod_assign = format!("$env:PSModulePath = '{}';", ps_mod);
        for (name, script) in [
            ("elevate", elevate.as_str()),
            ("cleanup", cleanup.as_str()),
            ("running", running.as_str()),
            ("kill", kill.as_str()),
            ("shortcut", shortcut.as_str()),
            ("self_del", self_del.as_str()),
        ] {
            assert!(
                script.starts_with(&expected_mod_assign),
                "{name} must set explicit PSModulePath at the start"
            );
            assert!(
                !script.contains("-ExecutionPolicy") && !script.contains("Bypass"),
                "{name} must not pass -ExecutionPolicy Bypass"
            );
        }

        // Verify module-qualified cmdlets across scripts
        assert!(elevate.contains(r"Microsoft.PowerShell.Management\Start-Process"));
        assert!(elevate.contains(r"Microsoft.PowerShell.Utility\Write-Error"));
        assert!(cleanup.contains(r"Microsoft.PowerShell.Management\Stop-Process"));
        assert!(cleanup.contains(r"Microsoft.PowerShell.Management\Remove-Item"));
        assert!(cleanup.contains(r"Microsoft.PowerShell.Management\Test-Path"));
        assert!(cleanup.contains(r"CimCmdlets\Get-CimInstance"));
        assert!(cleanup.contains("S-1-5-18") && cleanup.contains("S-1-5-32-544"));
        assert!(!cleanup.contains("HKCU:"));
        assert!(running.contains(r"CimCmdlets\Get-CimInstance"));
        assert!(running.contains(r"Microsoft.PowerShell.Utility\Write-Output"));
        assert!(kill.contains(r"Microsoft.PowerShell.Management\Stop-Process"));
        assert!(shortcut.contains(r"Microsoft.PowerShell.Utility\New-Object"));
        assert!(self_del.contains(r"Microsoft.PowerShell.Management\Test-Path"));
        assert!(self_del.contains("Remove-DirSafe -Path"));
        assert!(self_del.contains("Remove-FileNoReparse -Path"));

        // Ensure no bare unqualified cmdlet calls slipped in
        for (name, script) in [
            ("elevate", elevate.as_str()),
            ("cleanup", cleanup.as_str()),
            ("running", running.as_str()),
            ("kill", kill.as_str()),
            ("shortcut", shortcut.as_str()),
            ("self_del", self_del.as_str()),
        ] {
            for bare in [
                " Stop-Process ",
                " Remove-Item ",
                " Start-Process ",
                " Get-CimInstance ",
                " Test-Path ",
                " Write-Error ",
                " Write-Output ",
                " New-Object ",
                " Add-Type ",
            ] {
                let prefixed = format!("\\{}", bare.trim_start());
                let stripped = script.replace(&prefixed, "");
                assert!(
                    !stripped.contains(bare),
                    "{name} contains unqualified cmdlet {bare:?}"
                );
            }
        }

        // Verify handle-based reparse-point TOCTOU protection in PS_REMOVE_DIR_SAFE_FN
        for required in [
            "FILE_FLAG_OPEN_REPARSE_POINT",
            "FILE_FLAG_BACKUP_SEMANTICS",
            "FILE_ATTRIBUTE_REPARSE_POINT",
            "GetFileInformationByHandle",
            "GetFinalPathNameByHandleW",
            "SetFileInformationByHandle",
            "FileBasicInfo",
            "FileDispositionInfo",
        ] {
            assert!(
                PS_REMOVE_DIR_SAFE_FN.contains(required),
                "PS_REMOVE_DIR_SAFE_FN missing {required}"
            );
        }
        for forbidden in [
            "[IO.File]::SetAttributes",
            "[IO.File]::Delete",
            "[IO.Directory]::Delete",
        ] {
            assert!(
                !PS_REMOVE_DIR_SAFE_FN.contains(forbidden),
                "PS_REMOVE_DIR_SAFE_FN must not use path-based {forbidden}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn test_validate_uninstall_boundaries_and_nested_symlink_rejection() {
        use std::os::unix::fs::symlink;

        let base = env::temp_dir().join(format!("lumen_uninstall_val_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("root");
        let outside = base.join("outside");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let keep_file = outside.join("keep.txt");
        fs::write(&keep_file, b"keep").unwrap();

        // Traversal / root escape rejected
        assert!(validate_path_within_root(&root, &outside.join("keep.txt")).is_err());
        assert!(validate_path_within_root(&root, &root.join("../outside/keep.txt")).is_err());
        assert!(validate_path_within_root(&root, &root).is_err());

        // Symlinked intermediate dir rejected
        symlink(&outside, root.join("link_sub")).unwrap();
        assert!(validate_path_within_root(&root, &root.join("link_sub/keep.txt")).is_err());

        // Valid child inside root accepted
        let cfg_dir = root.join("lumen");
        fs::create_dir_all(&cfg_dir).unwrap();
        assert!(validate_path_within_root(&root, &cfg_dir).is_ok());

        // Nested symlink inside remove_config_dir_safe must be rejected without touching target
        symlink(&keep_file, cfg_dir.join("evil_link")).unwrap();
        assert!(remove_config_dir_safe(&cfg_dir).is_err());
        assert!(keep_file.exists());

        // validate_uninstall_install_dir rejects non-dedicated and symlinked dirs
        assert!(validate_uninstall_install_dir(&root, &[]).is_err());
        let valid_dir = base.join("Lumen");
        fs::create_dir_all(&valid_dir).unwrap();
        assert!(validate_uninstall_install_dir(&valid_dir, &[]).is_ok());
        let sym_lumen = base.join("Lumen-dev");
        symlink(&valid_dir, &sym_lumen).unwrap();
        assert!(validate_uninstall_install_dir(&sym_lumen, &[]).is_err());

        let _ = fs::remove_dir_all(&base);
    }
}
