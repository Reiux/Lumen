//! Chromium DevTools Protocol (CDP) client for automated Google Sign-In

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use anyhow::{bail, Context, Result};
#[cfg(not(unix))]
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use tokio::time::sleep;
#[cfg(not(unix))]
use tokio_tungstenite::connect_async;
#[cfg(not(unix))]
use tokio_tungstenite::tungstenite::Message;

struct ActiveBrowserSession {
    session_id: u64,
    pid: u32,
    user_data_dir: PathBuf,
    cancelled: Arc<AtomicBool>,
}

static BROWSER_CLOSE_FAILED: AtomicBool = AtomicBool::new(false);
static ACTIVE_BROWSER_SESSION: std::sync::Mutex<Option<ActiveBrowserSession>> =
    std::sync::Mutex::new(None);
static NEXT_SESSION_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
static CDP_LAUNCH_LOCK: LazyLock<tokio::sync::Mutex<()>> =
    LazyLock::new(|| tokio::sync::Mutex::new(()));

fn kill_pid_quiet(pid: u32) -> bool {
    if pid == 0 {
        return true;
    }
    #[cfg(unix)]
    {
        let pgid = format!("-{}", pid);
        let term_ok = Command::new("kill")
            .args(["-TERM", &pgid])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        std::thread::sleep(Duration::from_millis(50));
        let kill_ok = Command::new("kill")
            .args(["-KILL", &pgid])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        term_ok || kill_ok
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        let taskkill = std::env::var_os("SystemRoot")
            .map(|root| PathBuf::from(root).join("System32").join("taskkill.exe"))
            .filter(|p| p.is_file())
            .unwrap_or_else(|| PathBuf::from("taskkill.exe"));
        Command::new(taskkill)
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
}

pub fn cancel_active_browser() {
    let session = ACTIVE_BROWSER_SESSION
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some(session) = session {
        session.cancelled.store(true, Ordering::SeqCst);
        std::thread::spawn(move || {
            let _ = kill_pid_quiet(session.pid);
            let _ = fs::remove_dir_all(&session.user_data_dir);
        });
    }
}

pub fn set_browser_close_failed(failed: bool) {
    BROWSER_CLOSE_FAILED.store(failed, Ordering::SeqCst);
}

pub fn was_browser_close_failed() -> bool {
    BROWSER_CLOSE_FAILED.load(Ordering::SeqCst)
}

pub fn find_chromium_browser() -> Option<PathBuf> {
    let mut candidates: Vec<String> = Vec::new();

    if cfg!(windows) {
        if let Some(local) = std::env::var("LOCALAPPDATA")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            candidates.push(format!("{}\\Google\\Chrome\\Application\\chrome.exe", local));
            candidates.push(format!("{}\\BraveSoftware\\Brave-Browser\\Application\\brave.exe", local));
            candidates.push(format!("{}\\Microsoft\\Edge\\Application\\msedge.exe", local));
        }
        for pf_var in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(pf) = std::env::var(pf_var)
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
            {
                candidates.push(format!("{}\\Google\\Chrome\\Application\\chrome.exe", pf));
                candidates.push(format!("{}\\BraveSoftware\\Brave-Browser\\Application\\brave.exe", pf));
                candidates.push(format!("{}\\Microsoft\\Edge\\Application\\msedge.exe", pf));
            }
        }
        for fallback in [
            "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
            "C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe",
            "C:\\Program Files\\BraveSoftware\\Brave-Browser\\Application\\brave.exe",
            "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
            "C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe",
            "chrome.exe",
            "brave.exe",
            "msedge.exe",
        ] {
            if !candidates.iter().any(|c| c.eq_ignore_ascii_case(fallback)) {
                candidates.push(fallback.to_string());
            }
        }
    } else if cfg!(target_os = "macos") {
        candidates.extend(
            [
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
                "/Applications/Chromium.app/Contents/MacOS/Chromium",
                "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
                "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            ]
            .into_iter()
            .map(String::from),
        );
        if let Some(home) = std::env::var("HOME")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            candidates.push(format!("{}/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", home));
            candidates.push(format!("{}/Applications/Chromium.app/Contents/MacOS/Chromium", home));
            candidates.push(format!("{}/Applications/Brave Browser.app/Contents/MacOS/Brave Browser", home));
            candidates.push(format!("{}/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge", home));
        }
        candidates.extend(["google-chrome", "chromium", "brave"].into_iter().map(String::from));
    } else {
        candidates.extend(
            [
                "google-chrome-stable",
                "google-chrome",
                "chromium",
                "chromium-browser",
                "brave-origin",
                "brave-browser",
                "brave-bin",
                "brave",
                "brave-beta",
                "brave-nightly",
                "microsoft-edge-stable",
                "com.brave.Browser",
                "org.chromium.Chromium",
                "com.google.Chrome",
                "com.microsoft.Edge",
                "/var/lib/flatpak/exports/bin/com.brave.Browser",
                "/var/lib/flatpak/exports/bin/org.chromium.Chromium",
                "/var/lib/flatpak/exports/bin/com.google.Chrome",
                "/var/lib/flatpak/exports/bin/com.microsoft.Edge",
            ]
            .into_iter()
            .map(String::from),
        );
        if let Some(home) = std::env::var("HOME")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            candidates.push(format!("{}/.local/share/flatpak/exports/bin/com.brave.Browser", home));
            candidates.push(format!("{}/.local/share/flatpak/exports/bin/org.chromium.Chromium", home));
            candidates.push(format!("{}/.local/share/flatpak/exports/bin/com.google.Chrome", home));
            candidates.push(format!("{}/.local/share/flatpak/exports/bin/com.microsoft.Edge", home));
        }
        candidates.extend(
            [
                "/usr/bin/google-chrome-stable",
                "/usr/bin/chromium",
                "/usr/bin/chromium-browser",
                "/usr/bin/brave-origin",
                "/opt/brave-origin-bin/brave-origin",
                "/usr/bin/brave-browser",
                "/usr/bin/brave-bin",
                "/usr/bin/brave",
                "/usr/bin/brave-beta",
                "/usr/bin/brave-nightly",
            ]
            .into_iter()
            .map(String::from),
        );
    }

    for candidate in &candidates {
        let p = Path::new(candidate);
        if p.is_absolute() && is_executable_file(p) {
            return Some(p.to_path_buf());
        }
        if !p.is_absolute() {
            if let Ok(which) = which_browser(candidate) {
                return Some(which);
            }
        }
    }
    None
}

pub fn get_supported_browser_name() -> String {
    if let Some(path) = find_chromium_browser() {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_lowercase();
        if name.contains("brave") {
            return "Brave".to_string();
        } else if name.contains("edge") {
            return "Microsoft Edge".to_string();
        } else if name.contains("chromium") {
            return "Chromium".to_string();
        } else {
            return "Google Chrome".to_string();
        }
    }
    "Google Chrome".to_string()
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn which_browser(name: &str) -> Result<PathBuf> {
    if name.contains('/') || name.contains('\\') || name.contains("..") {
        bail!("invalid browser executable name");
    }
    if let Some(path_env) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_env) {
            if dir.as_os_str().is_empty() {
                continue;
            }
            let candidate = dir.join(name);
            if is_executable_file(&candidate) {
                return Ok(candidate);
            }
        }
    }
    bail!("not found")
}

fn format_chromium_proxy_arg(proxy: Option<&str>) -> Result<Option<String>> {
    let Some(raw) = proxy.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    lumen_core::net::validate_proxy_url(raw).map_err(|e| anyhow::anyhow!(e))?;
    let parsed = url::Url::parse(raw).context("Invalid proxy URL")?;
    let host = parsed
        .host_str()
        .filter(|h| !h.is_empty())
        .context("Proxy URL must specify a valid host")?;
    let port = parsed
        .port_or_known_default()
        .context("Proxy URL must specify a valid port")?;
    Ok(Some(format!(
        "--proxy-server={}://{}:{}",
        parsed.scheme(),
        host,
        port
    )))
}

fn terminate_browser_tree(child: &mut Child) -> bool {
    let pid = child.id();
    let already_exited = matches!(child.try_wait(), Ok(Some(_)));

    #[cfg(unix)]
    {
        let pgid = format!("-{}", pid);
        let _ = Command::new("kill").args(["-TERM", &pgid]).output();
        if !already_exited {
            for _ in 0..6 {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let _ = Command::new("kill").args(["-KILL", &pgid]).output();
        let mut success = true;
        if !matches!(child.try_wait(), Ok(Some(_))) {
            if let Err(e) = child.kill() {
                tracing::warn!("Failed to terminate browser process: {}", e);
                success = false;
            }
        }
        let _ = child.wait();
        success
    }

    #[cfg(windows)]
    {
        let mut success = kill_pid_quiet(pid);
        if !already_exited && !matches!(child.try_wait(), Ok(Some(_))) {
            if let Err(e) = child.kill() {
                tracing::warn!("Failed to terminate browser process: {}", e);
                success = false;
            } else {
                success = true;
            }
        }
        let _ = child.wait();
        already_exited || success
    }
}

#[derive(Serialize)]
struct CdpRequest {
    id: u64,
    method: &'static str,
}

#[derive(Deserialize)]
struct CdpCookie {
    name: String,
    value: String,
    domain: String,
    #[serde(default)]
    secure: bool,
}

pub(crate) fn is_google_auth_cookie_domain(domain: &str) -> bool {
    let trimmed = domain.trim().trim_matches('.').to_ascii_lowercase();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_whitespace()) {
        return false;
    }
    trimmed == "google.com" || trimmed.ends_with(".google.com")
}

fn extract_google_auth_cookie(cookies: &[CdpCookie]) -> Option<String> {
    for c in cookies {
        if c.secure
            && is_google_auth_cookie_domain(&c.domain)
            && c.name.eq_ignore_ascii_case("oauth_token")
            && !c.value.trim().is_empty()
        {
            return Some(c.value.clone());
        }
    }
    None
}

#[derive(Deserialize)]
struct StorageGetCookiesResult {
    cookies: Vec<CdpCookie>,
}

#[derive(Deserialize)]
struct CdpResponse {
    id: Option<u64>,
    result: Option<StorageGetCookiesResult>,
}

async fn terminate_child_async(mut child: Child) {
    let _ = tokio::task::spawn_blocking(move || {
        let _ = terminate_browser_tree(&mut child);
    })
    .await;
}

const EMBEDDED_SETUP_URL: &str = "https://accounts.google.com/embedded/setup/v2/android";

fn build_chromium_launch_args(user_data_dir: &Path, proxy_arg: Option<&str>) -> Vec<String> {
    let mut args = vec![
        format!("--user-data-dir={}", user_data_dir.display()),
    ];
    #[cfg(unix)]
    {
        args.push("--remote-debugging-pipe".to_string());
    }
    #[cfg(not(unix))]
    {
        args.push("--remote-debugging-address=127.0.0.1".to_string());
        args.push("--remote-debugging-port=0".to_string());
    }
    args.push("--no-first-run".to_string());
    args.push("--no-default-browser-check".to_string());
    if let Some(arg) = proxy_arg {
        args.push(arg.to_string());
    }
    args.push(EMBEDDED_SETUP_URL.to_string());
    args
}

#[cfg(any(unix, test))]
const MAX_CDP_FRAME_BYTES: usize = 16 * 1024 * 1024;

#[cfg(any(unix, test))]
fn write_cdp_pipe_frame<W: std::io::Write>(writer: &mut W, json: &str) -> Result<()> {
    if json.as_bytes().contains(&0) {
        bail!("CDP pipe frame must not contain embedded NUL bytes");
    }
    writer
        .write_all(json.as_bytes())
        .context("Failed to write CDP request frame")?;
    writer
        .write_all(&[0u8])
        .context("Failed to write CDP frame terminator")?;
    writer.flush().context("Failed to flush CDP pipe")?;
    Ok(())
}

#[cfg(any(unix, test))]
#[derive(Default)]
struct CdpPipeDecoder {
    buf: Vec<u8>,
    ready: std::collections::VecDeque<String>,
}

#[cfg(any(unix, test))]
impl CdpPipeDecoder {
    fn push_chunk(&mut self, chunk: &[u8]) -> Result<()> {
        let mut rest = chunk;
        while let Some(pos) = rest.iter().position(|&b| b == 0) {
            let segment = &rest[..pos];
            if self.buf.len().saturating_add(segment.len()) > MAX_CDP_FRAME_BYTES {
                bail!("CDP pipe frame exceeded maximum allowed size");
            }
            let frame_bytes = if self.buf.is_empty() {
                segment.to_vec()
            } else {
                let mut combined = std::mem::take(&mut self.buf);
                combined.extend_from_slice(segment);
                combined
            };
            if !frame_bytes.is_empty() {
                let msg = String::from_utf8(frame_bytes)
                    .context("CDP pipe frame contained invalid UTF-8")?;
                self.ready.push_back(msg);
            }
            rest = &rest[pos + 1..];
        }
        if !rest.is_empty() {
            if self.buf.len().saturating_add(rest.len()) > MAX_CDP_FRAME_BYTES {
                bail!("CDP pipe frame exceeded maximum allowed size");
            }
            self.buf.extend_from_slice(rest);
        }
        Ok(())
    }

    fn read_next_frame<R: std::io::Read>(&mut self, reader: &mut R) -> Result<Option<String>> {
        if let Some(msg) = self.ready.pop_front() {
            return Ok(Some(msg));
        }
        let mut chunk = [0u8; 4096];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => {
                    if self.buf.is_empty() {
                        return Ok(None);
                    }
                    bail!("Truncated CDP pipe frame at EOF");
                }
                Ok(n) => {
                    self.push_chunk(&chunk[..n])?;
                    if let Some(msg) = self.ready.pop_front() {
                        return Ok(Some(msg));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e).context("Failed reading from CDP pipe"),
            }
        }
    }
}

#[cfg(unix)]
mod unix_pipe {
    use std::ffi::c_int;
    use std::fs::File;
    use std::os::fd::{AsRawFd, FromRawFd, RawFd};

    use anyhow::{Context, Result};

    const F_DUPFD: c_int = 0;
    const F_GETFD: c_int = 1;
    const F_SETFD: c_int = 2;
    const FD_CLOEXEC: c_int = 1;

    extern "C" {
        fn pipe(fds: *mut c_int) -> c_int;
        fn dup2(oldfd: c_int, newfd: c_int) -> c_int;
        fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
        fn close(fd: c_int) -> c_int;
    }

    fn set_cloexec(fd: RawFd) -> std::io::Result<()> {
        let flags = unsafe { fcntl(fd, F_GETFD) };
        if flags < 0 {
            return Err(std::io::Error::last_os_error());
        }
        if unsafe { fcntl(fd, F_SETFD, flags | FD_CLOEXEC) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    pub(super) fn create_cloexec_pipe() -> Result<(File, File)> {
        let mut fds = [0 as c_int; 2];
        if unsafe { pipe(fds.as_mut_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error()).context("Failed to create OS pipe for CDP");
        }
        let read_end = unsafe { File::from_raw_fd(fds[0]) };
        let write_end = unsafe { File::from_raw_fd(fds[1]) };
        set_cloexec(read_end.as_raw_fd()).context("Failed to set FD_CLOEXEC on CDP pipe read end")?;
        set_cloexec(write_end.as_raw_fd()).context("Failed to set FD_CLOEXEC on CDP pipe write end")?;
        Ok((read_end, write_end))
    }

    /// Move `file` to an fd >= 5 so `dup2` onto Chromium's fixed pipe fds (3 and 4)
    /// can never collide with each other and always clears `FD_CLOEXEC`.
    fn ensure_fd_at_least_5(file: File) -> Result<File> {
        let raw = file.as_raw_fd();
        if raw >= 5 {
            return Ok(file);
        }
        let duped = unsafe { fcntl(raw, F_DUPFD, 5 as c_int) };
        if duped < 0 {
            return Err(std::io::Error::last_os_error())
                .context("Failed to relocate CDP pipe fd above fd 4");
        }
        let moved = unsafe { File::from_raw_fd(duped) };
        set_cloexec(moved.as_raw_fd()).context("Failed to set FD_CLOEXEC on relocated CDP pipe fd")?;
        Ok(moved)
    }

    pub(super) struct CdpPipeFds {
        pub(super) parent_write: File,
        pub(super) parent_read: File,
        pub(super) child_read: File,
        pub(super) child_write: File,
    }

    impl CdpPipeFds {
        pub(super) fn create() -> Result<Self> {
            let (child_read, parent_write) = create_cloexec_pipe()?;
            let (parent_read, child_write) = create_cloexec_pipe()?;
            let child_read = ensure_fd_at_least_5(child_read)?;
            let child_write = ensure_fd_at_least_5(child_write)?;
            Ok(Self {
                parent_write,
                parent_read,
                child_read,
                child_write,
            })
        }
    }

    /// Async-signal-safe helper called in `pre_exec` to bind parent->browser to fd 3
    /// and browser->parent to fd 4. Because both source fds are guaranteed >= 5,
    /// `dup2` has `oldfd != newfd` and POSIX clears `FD_CLOEXEC` on fds 3 and 4.
    pub(super) fn install_child_cdp_fds(
        child_read_fd: RawFd,
        child_write_fd: RawFd,
    ) -> std::io::Result<()> {
        if unsafe { dup2(child_read_fd, 3) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        if unsafe { dup2(child_write_fd, 4) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        if child_read_fd != 3 && child_read_fd != 4 {
            unsafe {
                let _ = close(child_read_fd);
            }
        }
        if child_write_fd != 3 && child_write_fd != 4 && child_write_fd != child_read_fd {
            unsafe {
                let _ = close(child_write_fd);
            }
        }
        Ok(())
    }
}

pub struct CdpSession {
    session_id: u64,
    child: Option<Child>,
    user_data_dir: tempfile::TempDir,
    #[cfg(unix)]
    pipe_writer: Arc<std::sync::Mutex<Option<std::fs::File>>>,
    #[cfg(unix)]
    pipe_reader: Option<std::fs::File>,
    #[cfg(not(unix))]
    ws_url: String,
    cancelled: Arc<AtomicBool>,
    closed: bool,
}

#[allow(dead_code)]
pub type ActiveSession = Arc<Mutex<Option<Child>>>;

impl CdpSession {
    pub async fn launch(proxy: Option<&str>) -> Result<Self> {
        let _launch_guard = CDP_LAUNCH_LOCK.lock().await;
        let proxy_arg = format_chromium_proxy_arg(proxy)?;
        let browser_path = find_chromium_browser()
            .context("No supported Chromium or Google Chrome browser found on this system.")?;

        let user_data_dir =
            tempfile::tempdir().context("Failed to create temporary browser profile")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(user_data_dir.path(), fs::Permissions::from_mode(0o700));
        }

        // Ensure any still-live prior browser process from an earlier sign-in is terminated before launching a new one
        let prev_session = ACTIVE_BROWSER_SESSION
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(prev) = prev_session {
            prev.cancelled.store(true, Ordering::SeqCst);
            let _ = tokio::task::spawn_blocking(move || {
                let _ = kill_pid_quiet(prev.pid);
                let _ = fs::remove_dir_all(&prev.user_data_dir);
            })
            .await;
        }

        BROWSER_CLOSE_FAILED.store(false, Ordering::SeqCst);
        let cancelled = Arc::new(AtomicBool::new(false));

        let mut cmd = Command::new(&browser_path);
        for arg in build_chromium_launch_args(user_data_dir.path(), proxy_arg.as_deref()) {
            cmd.arg(arg);
        }

        #[cfg(unix)]
        let pipe_fds = {
            use std::os::fd::AsRawFd;
            use std::os::unix::process::CommandExt;

            let fds = unix_pipe::CdpPipeFds::create()?;
            let child_read_fd = fds.child_read.as_raw_fd();
            let child_write_fd = fds.child_write.as_raw_fd();
            cmd.process_group(0);
            unsafe {
                cmd.pre_exec(move || {
                    unix_pipe::install_child_cdp_fds(child_read_fd, child_write_fd)
                });
            }
            fds
        };

        let mut child = cmd.spawn().context("Failed to spawn browser process")?;

        #[cfg(unix)]
        let (parent_write, parent_read) = {
            drop(pipe_fds.child_read);
            drop(pipe_fds.child_write);
            (pipe_fds.parent_write, pipe_fds.parent_read)
        };

        let session_id = NEXT_SESSION_ID.fetch_add(1, Ordering::SeqCst);
        *ACTIVE_BROWSER_SESSION
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(ActiveBrowserSession {
            session_id,
            pid: child.id(),
            user_data_dir: user_data_dir.path().to_path_buf(),
            cancelled: Arc::clone(&cancelled),
        });

        let clear_session = |sid: u64| {
            let mut guard = ACTIVE_BROWSER_SESSION
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if guard.as_ref().map(|s| s.session_id) == Some(sid) {
                *guard = None;
            }
        };

        #[cfg(unix)]
        {
            if cancelled.load(Ordering::SeqCst) {
                clear_session(session_id);
                drop(parent_write);
                drop(parent_read);
                terminate_child_async(child).await;
                bail!("Browser sign-in was cancelled by user.");
            }
            if let Ok(Some(status)) = child.try_wait() {
                clear_session(session_id);
                drop(parent_write);
                drop(parent_read);
                terminate_child_async(child).await;
                bail!(
                    "Browser exited before remote debugging pipe became ready (exit status: {}).",
                    status
                );
            }

            Ok(Self {
                session_id,
                child: Some(child),
                user_data_dir,
                pipe_writer: Arc::new(std::sync::Mutex::new(Some(parent_write))),
                pipe_reader: Some(parent_read),
                cancelled,
                closed: false,
            })
        }

        #[cfg(not(unix))]
        {
            let port_file = user_data_dir.path().join("DevToolsActivePort");
            let mut port_content = String::new();
            for _ in 0..40 {
                if cancelled.load(Ordering::SeqCst) {
                    clear_session(session_id);
                    terminate_child_async(child).await;
                    bail!("Browser sign-in was cancelled by user.");
                }
                if let Ok(Some(status)) = child.try_wait() {
                    clear_session(session_id);
                    terminate_child_async(child).await;
                    bail!(
                        "Browser exited before remote debugging became ready (exit status: {}).",
                        status
                    );
                }
                if port_file.exists() {
                    if let Ok(c) = fs::read_to_string(&port_file) {
                        if c.lines().count() >= 2
                            && !c.lines().nth(1).unwrap_or("").trim().is_empty()
                        {
                            port_content = c;
                            break;
                        }
                    }
                }
                sleep(Duration::from_millis(250)).await;
            }

            if port_content.is_empty() {
                clear_session(session_id);
                terminate_child_async(child).await;
                bail!("Timed out waiting for Chromium remote debugging port to become active.");
            }

            let lines: Vec<&str> = port_content.lines().collect();
            if lines.len() < 2 {
                clear_session(session_id);
                terminate_child_async(child).await;
                bail!("Invalid DevToolsActivePort file format from browser");
            }

            let port_str = lines[0].trim();
            let port: u16 = match port_str.parse() {
                Ok(p) => p,
                Err(e) => {
                    clear_session(session_id);
                    terminate_child_async(child).await;
                    return Err(e).context("Invalid DevToolsActivePort: port is not a valid number");
                }
            };
            let ws_path = lines[1].trim();
            let clean_ws_path = if ws_path.starts_with('/') {
                ws_path.to_string()
            } else {
                format!("/{}", ws_path)
            };
            let ws_url = format!("ws://127.0.0.1:{}{}", port, clean_ws_path);

            Ok(Self {
                session_id,
                child: Some(child),
                user_data_dir,
                ws_url,
                cancelled,
                closed: false,
            })
        }
    }

    #[cfg(unix)]
    pub async fn wait_for_google_auth_cookies(&mut self) -> Result<String> {
        let mut reader = self
            .pipe_reader
            .take()
            .context("CDP pipe reader was already consumed")?;
        let (frame_tx, mut frame_rx) = tokio::sync::mpsc::channel::<Result<Option<String>>>(64);
        std::thread::spawn(move || {
            let mut decoder = CdpPipeDecoder::default();
            loop {
                let next = decoder.read_next_frame(&mut reader);
                let stop = matches!(next, Ok(None) | Err(_));
                if frame_tx.blocking_send(next).is_err() || stop {
                    break;
                }
            }
        });

        let mut req_id: u64 = 0;

        for _ in 0..180 {
            if self.cancelled.load(Ordering::SeqCst) {
                let _ = self.close_async().await;
                bail!("Browser sign-in was cancelled by user.");
            }

            if let Some(ref mut child) = self.child {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        bail!(
                            "Browser was closed early before sign-in completed (exit status: {})",
                            status
                        );
                    }
                    Ok(None) => {}
                    Err(e) => {
                        tracing::debug!("Error polling browser child status: {}", e);
                    }
                }
            }

            req_id += 1;
            let req = serde_json::to_string(&CdpRequest {
                id: req_id,
                method: "Storage.getCookies",
            })?;

            let writer_slot = Arc::clone(&self.pipe_writer);
            let write_res = tokio::time::timeout(
                Duration::from_secs(5),
                tokio::task::spawn_blocking(move || {
                    let mut guard = writer_slot.lock().unwrap_or_else(|e| e.into_inner());
                    let Some(file) = guard.as_mut() else {
                        bail!("Browser connection was closed before sign-in completed");
                    };
                    write_cdp_pipe_frame(file, &req)
                }),
            )
            .await;

            match write_res {
                Ok(Ok(Ok(()))) => {}
                Ok(Ok(Err(_))) | Ok(Err(_)) | Err(_) => {
                    bail!("Browser connection was closed before sign-in completed");
                }
            }

            let read_deadline = tokio::time::Instant::now() + Duration::from_millis(800);
            loop {
                let remaining = read_deadline.saturating_duration_since(tokio::time::Instant::now());
                if remaining.is_zero() {
                    break;
                }
                match tokio::time::timeout(remaining, frame_rx.recv()).await {
                    Ok(Some(Ok(Some(text)))) => {
                        if let Ok(resp) = serde_json::from_str::<CdpResponse>(&text) {
                            if resp.id == Some(req_id) {
                                if let Some(res) = resp.result {
                                    if let Some(tok) = extract_google_auth_cookie(&res.cookies) {
                                        return Ok(tok);
                                    }
                                }
                                break;
                            }
                        }
                    }
                    Ok(Some(Ok(None))) | Ok(Some(Err(_))) | Ok(None) => {
                        bail!("Browser connection was closed before sign-in completed");
                    }
                    Err(_) => break,
                }
            }

            sleep(Duration::from_millis(1000)).await;
        }

        bail!("Browser sign-in timed out. Please try again or paste the oauth_token manually.")
    }

    #[cfg(not(unix))]
    pub async fn wait_for_google_auth_cookies(&mut self) -> Result<String> {
        let (mut ws_stream, _) = tokio::time::timeout(
            Duration::from_secs(15),
            connect_async(&self.ws_url),
        )
        .await
        .context("Timed out connecting to Chromium CDP WebSocket")?
        .context("Failed to connect to Chromium CDP WebSocket")?;

        let mut req_id: u64 = 0;

        for _ in 0..180 {
            if self.cancelled.load(Ordering::SeqCst) {
                let _ = self.close_async().await;
                bail!("Browser sign-in was cancelled by user.");
            }

            // Check if user closed the browser early
            if let Some(ref mut child) = self.child {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        bail!(
                            "Browser was closed early before sign-in completed (exit status: {})",
                            status
                        );
                    }
                    Ok(None) => {}
                    Err(e) => {
                        tracing::debug!("Error polling browser child status: {}", e);
                    }
                }
            }

            // Query cookies with a monotonically increasing request ID
            req_id += 1;
            let req = serde_json::to_string(&CdpRequest {
                id: req_id,
                method: "Storage.getCookies",
            })?;

            if ws_stream.send(Message::Text(req.into())).await.is_err() {
                bail!("Browser connection was closed before sign-in completed");
            }

            // Read frames until we receive the response matching `req_id` (or Close/timeout)
            let read_deadline = tokio::time::Instant::now() + Duration::from_millis(800);
            loop {
                let remaining = read_deadline.saturating_duration_since(tokio::time::Instant::now());
                if remaining.is_zero() {
                    break;
                }
                match tokio::time::timeout(remaining, ws_stream.next()).await {
                    Ok(Some(Ok(Message::Text(text)))) => {
                        if let Ok(resp) = serde_json::from_str::<CdpResponse>(&text) {
                            if resp.id == Some(req_id) {
                                if let Some(res) = resp.result {
                                    if let Some(tok) = extract_google_auth_cookie(&res.cookies) {
                                        return Ok(tok);
                                    }
                                }
                                break;
                            }
                        }
                    }
                    Ok(Some(Ok(Message::Ping(payload)))) => {
                        let _ = ws_stream.send(Message::Pong(payload)).await;
                    }
                    Ok(Some(Ok(Message::Close(_)))) | Ok(None) | Ok(Some(Err(_))) => {
                        bail!("Browser connection was closed before sign-in completed");
                    }
                    Ok(Some(Ok(_))) => {}
                    Err(_) => break,
                }
            }

            sleep(Duration::from_millis(1000)).await;
        }

        bail!("Browser sign-in timed out. Please try again or paste the oauth_token manually.")
    }

    pub async fn close_async(&mut self) -> bool {
        if self.closed {
            return true;
        }
        self.closed = true;
        #[cfg(unix)]
        {
            let _ = self
                .pipe_writer
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            let _ = self.pipe_reader.take();
        }
        {
            let mut guard = ACTIVE_BROWSER_SESSION
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if guard.as_ref().map(|s| s.session_id) == Some(self.session_id) {
                *guard = None;
            }
        }
        let child = self.child.take();
        let dir_path = self.user_data_dir.path().to_path_buf();
        let success = tokio::task::spawn_blocking(move || {
            let ok = child
                .map(|mut c| terminate_browser_tree(&mut c))
                .unwrap_or(true);
            let _ = fs::remove_dir_all(&dir_path);
            ok
        })
        .await
        .unwrap_or(false);
        if !success {
            set_browser_close_failed(true);
        }
        success
    }

    pub fn close(&mut self) -> bool {
        if self.closed {
            return true;
        }
        self.closed = true;
        #[cfg(unix)]
        {
            let _ = self
                .pipe_writer
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            let _ = self.pipe_reader.take();
        }
        {
            let mut guard = ACTIVE_BROWSER_SESSION
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if guard.as_ref().map(|s| s.session_id) == Some(self.session_id) {
                *guard = None;
            }
        }
        let success = self
            .child
            .take()
            .map(|mut c| terminate_browser_tree(&mut c))
            .unwrap_or(true);
        let _ = fs::remove_dir_all(self.user_data_dir.path());
        if !success {
            set_browser_close_failed(true);
        }
        success
    }
}

impl Drop for CdpSession {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_find_chromium_browser_detection() {
        let browser = find_chromium_browser();
        assert!(browser.is_some(), "Expected a Chromium-compatible browser to be detected");
        let name = get_supported_browser_name();
        assert!(!name.is_empty());
        println!("Detected browser: {:?} ({})", browser, name);
    }

    #[test]
    fn test_cancel_active_browser_safe_when_idle() {
        cancel_active_browser();
        assert!(ACTIVE_BROWSER_SESSION
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_none());

        let dir = tempfile::tempdir().unwrap();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        *ACTIVE_BROWSER_SESSION
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(ActiveBrowserSession {
            session_id: 999_999,
            pid: 0,
            user_data_dir: dir.path().to_path_buf(),
            cancelled: Arc::clone(&cancel_flag),
        });

        cancel_active_browser();
        assert!(cancel_flag.load(Ordering::SeqCst));
        assert!(ACTIVE_BROWSER_SESSION
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_none());
    }

    #[test]
    fn test_format_chromium_proxy_arg() {
        assert_eq!(format_chromium_proxy_arg(None).unwrap(), None);
        assert_eq!(format_chromium_proxy_arg(Some("  ")).unwrap(), None);
        assert_eq!(
            format_chromium_proxy_arg(Some("http://127.0.0.1:7890")).unwrap().as_deref(),
            Some("--proxy-server=http://127.0.0.1:7890")
        );
        assert_eq!(
            format_chromium_proxy_arg(Some("https://proxy.example.com:8443")).unwrap().as_deref(),
            Some("--proxy-server=https://proxy.example.com:8443")
        );
        assert!(format_chromium_proxy_arg(Some("socks5://127.0.0.1:1080")).is_err());
        assert!(format_chromium_proxy_arg(Some("ftp://127.0.0.1:21")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn test_is_executable_file_checks_exec_bit() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("fake-browser");
        fs::write(&file, b"#!/bin/sh\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!is_executable_file(&file));

        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(is_executable_file(&file));
    }

    #[test]
    fn test_google_auth_cookie_domain_and_extraction() {
        assert!(is_google_auth_cookie_domain(".google.com"));
        assert!(is_google_auth_cookie_domain("google.com"));
        assert!(is_google_auth_cookie_domain("accounts.google.com"));
        assert!(is_google_auth_cookie_domain("ACCOUNTS.GOOGLE.COM."));

        assert!(!is_google_auth_cookie_domain("evilgoogle.com"));
        assert!(!is_google_auth_cookie_domain("google.com.attacker.org"));
        assert!(!is_google_auth_cookie_domain("accounts-google.com"));
        assert!(!is_google_auth_cookie_domain(""));

        let cookies = vec![
            CdpCookie {
                name: "oauth_token".to_string(),
                value: "phish-token".to_string(),
                domain: "evilgoogle.com".to_string(),
                secure: true,
            },
            CdpCookie {
                name: "oauth_token".to_string(),
                value: "insecure-token".to_string(),
                domain: ".google.com".to_string(),
                secure: false,
            },
            CdpCookie {
                name: "token".to_string(),
                value: "non-oauth-cookie".to_string(),
                domain: "accounts.google.com".to_string(),
                secure: true,
            },
        ];
        assert_eq!(extract_google_auth_cookie(&cookies), None);

        let valid = vec![
            CdpCookie {
                name: "oauth_token".to_string(),
                value: "phish-token".to_string(),
                domain: "google.com.attacker.org".to_string(),
                secure: true,
            },
            CdpCookie {
                name: "oauth_token".to_string(),
                value: "oauth2_4/valid_token".to_string(),
                domain: ".google.com".to_string(),
                secure: true,
            },
        ];
        assert_eq!(
            extract_google_auth_cookie(&valid).as_deref(),
            Some("oauth2_4/valid_token")
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_unix_launch_args_use_remote_debugging_pipe_only() {
        let dir = tempfile::tempdir().unwrap();
        let args = build_chromium_launch_args(dir.path(), Some("--proxy-server=http://127.0.0.1:7890"));
        assert!(args.iter().any(|a| a == "--remote-debugging-pipe"));
        assert!(!args.iter().any(|a| a.starts_with("--remote-debugging-port")));
        assert!(!args.iter().any(|a| a.starts_with("--remote-debugging-address")));
        assert!(args.iter().any(|a| a == "--proxy-server=http://127.0.0.1:7890"));
        assert_eq!(args.last().map(String::as_str), Some(EMBEDDED_SETUP_URL));
    }

    #[test]
    fn test_cdp_pipe_framing_partial_multi_message_and_eof() {
        // Request framing appends a single NUL delimiter and rejects embedded NUL bytes
        let mut out = Vec::new();
        let req_json = serde_json::to_string(&CdpRequest {
            id: 7,
            method: "Storage.getCookies",
        })
        .unwrap();
        write_cdp_pipe_frame(&mut out, &req_json).unwrap();
        assert_eq!(out, format!("{}\0", req_json).into_bytes());
        assert!(write_cdp_pipe_frame(&mut out, "{\"bad\":\"\0\"}").is_err());

        // Partial reads across chunk boundaries + multi-message single chunk + EOF
        let msg1 = r#"{"id":1,"result":{"cookies":[]}}"#;
        let msg2 = r#"{"id":2,"result":{"cookies":[{"name":"oauth_token","value":"oauth2_4/tok","domain":".google.com","secure":true}]}}"#;
        let stream = format!("{}\0{}\0", msg1, msg2);
        let bytes = stream.as_bytes();
        let split1 = 10;
        let split2 = bytes.len() - 5;
        struct ChunkedReader<'a> {
            chunks: Vec<&'a [u8]>,
            idx: usize,
        }
        impl std::io::Read for ChunkedReader<'_> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.idx >= self.chunks.len() {
                    return Ok(0);
                }
                let c = self.chunks[self.idx];
                self.idx += 1;
                let n = c.len().min(buf.len());
                buf[..n].copy_from_slice(&c[..n]);
                Ok(n)
            }
        }

        let mut reader = ChunkedReader {
            chunks: vec![&bytes[..split1], &bytes[split1..split2], &bytes[split2..]],
            idx: 0,
        };
        let mut decoder = CdpPipeDecoder::default();
        let f1 = decoder.read_next_frame(&mut reader).unwrap().unwrap();
        let f2 = decoder.read_next_frame(&mut reader).unwrap().unwrap();
        assert_eq!(f1, msg1);
        assert_eq!(f2, msg2);
        let parsed: CdpResponse = serde_json::from_str(&f2).unwrap();
        assert_eq!(parsed.id, Some(2));
        assert_eq!(
            extract_google_auth_cookie(&parsed.result.unwrap().cookies).as_deref(),
            Some("oauth2_4/tok")
        );
        assert_eq!(decoder.read_next_frame(&mut reader).unwrap(), None);

        // Truncated non-empty trailing frame at EOF must return Err
        let mut trunc_reader = std::io::Cursor::new(b"{\"id\":3".to_vec());
        let mut trunc_decoder = CdpPipeDecoder::default();
        assert!(trunc_decoder.read_next_frame(&mut trunc_reader).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn test_cdp_os_pipe_roundtrip_and_eof_on_close() {
        let (mut r, mut w) = unix_pipe::create_cloexec_pipe().unwrap();
        let req_json = serde_json::to_string(&CdpRequest {
            id: 1,
            method: "Storage.getCookies",
        })
        .unwrap();
        write_cdp_pipe_frame(&mut w, &req_json).unwrap();
        drop(w);

        let mut decoder = CdpPipeDecoder::default();
        assert_eq!(decoder.read_next_frame(&mut r).unwrap(), Some(req_json));
        assert_eq!(decoder.read_next_frame(&mut r).unwrap(), None);
    }
}
