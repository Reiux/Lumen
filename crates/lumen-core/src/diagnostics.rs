use std::fs::OpenOptions;
use std::io::Write;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::path::Path;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use chrono::{SecondsFormat, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};

use crate::config::ConfigManager;
use crate::dedup::calculate_file_sha1;
use crate::net::{create_http_client, format_reqwest_error};

pub const DEFAULT_AUTH_PROBE_URL: &str = "https://android.clients.google.com/auth";
pub const DEFAULT_SCOTTY_PROBE_URL: &str = "https://photos.google.com/_/upload/uploadmedia/interactive";
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const HASHER_BENCHMARK_BYTES: usize = 1024 * 1024; // 1 MiB

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticStatus {
    Passed,
    Warning,
    Failed,
    NotApplicable,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticCheckResult {
    pub id: String,
    pub name: String,
    pub description: String,
    pub status: DiagnosticStatus,
    pub details: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticsReport {
    pub app_version: String,
    pub os: String,
    pub arch: String,
    pub generated_at: String,
    pub checks: Vec<DiagnosticCheckResult>,
    pub passed_count: usize,
    pub warning_count: usize,
    pub failed_count: usize,
}

#[derive(Clone)]
pub struct DiagnosticsOptions {
    pub config_manager: Arc<ConfigManager>,
    pub app_version: String,
    pub browser_summary: Option<(bool, String)>,
    pub auth_endpoint_override: Option<String>,
    pub scotty_endpoint_override: Option<String>,
    pub skip_network_dns_override: Option<Vec<String>>,
}

impl DiagnosticsOptions {
    pub fn new(config_manager: Arc<ConfigManager>, app_version: impl Into<String>) -> Self {
        Self {
            config_manager,
            app_version: app_version.into(),
            browser_summary: None,
            auth_endpoint_override: None,
            scotty_endpoint_override: None,
            skip_network_dns_override: None,
        }
    }
}

static AUTH_HEADER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(Authorization)\s*:\s*(?:Bearer\s+|Basic\s+)?[^\r\n,;]+").unwrap()
});
static BEARER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bBearer\s+[A-Za-z0-9._\-+/=]{6,}").unwrap()
});
static GOOGLE_TOKEN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:oauth2_4|aas_et)/[A-Za-z0-9._\-+/=]+|ya29\.[A-Za-z0-9._\-+/=]+|1//[A-Za-z0-9._\-+/=]+").unwrap()
});
static COOKIE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(__Secure-[A-Za-z0-9_-]+|__Host-[A-Za-z0-9_-]+|SAPISID|APISID|HSID|SSID|SID|NID|LSID|SIDCC)\s*=\s*[^\s;&,\x22']+").unwrap()
});
static KV_SECRET_EQ_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(Token|oauth_token|access_token|refresh_token|id_token|Auth|password|passwd|secret|api_key)\s*=\s*[^\s&;,\x22']+").unwrap()
});
static KV_SECRET_COLON_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(oauth_token|access_token|refresh_token|id_token|password|passwd|secret|api_key)\s*:\s*[^\s,;]+").unwrap()
});
static URL_USERINFO_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(https?|socks[45]h?)://[^/\s@]+@").unwrap()
});
static EMAIL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b[A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}\b").unwrap()
});
static LINUX_HOME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"/home/[^/\s:;\x22']+").unwrap()
});
static MAC_USERS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"/Users/[^/\s:;\x22']+").unwrap()
});
static WIN_USERS_BS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)([A-Za-z]:\\Users\\)[^\\/\s:;\x22']+").unwrap()
});
static WIN_USERS_FS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)([A-Za-z]:/Users/)[^\\/\s:;\x22']+").unwrap()
});

/// Redacts OAuth/Google tokens, secrets, cookies, Authorization headers, email addresses,
/// and OS user home directory paths from diagnostic strings before display or export.
pub fn redact_sensitive_text(input: &str) -> String {
    let s = AUTH_HEADER_RE.replace_all(input, "$1: [redacted]");
    let s = BEARER_RE.replace_all(&s, "Bearer [redacted]");
    let s = GOOGLE_TOKEN_RE.replace_all(&s, "[redacted-token]");
    let s = COOKIE_RE.replace_all(&s, "$1=[redacted]");
    let s = KV_SECRET_EQ_RE.replace_all(&s, "$1=[redacted]");
    let s = KV_SECRET_COLON_RE.replace_all(&s, "$1: [redacted]");
    let s = URL_USERINFO_RE.replace_all(&s, "$1://[redacted]@");
    let s = EMAIL_RE.replace_all(&s, "[redacted-email]");
    let s = LINUX_HOME_RE.replace_all(&s, "/home/[redacted]");
    let s = MAC_USERS_RE.replace_all(&s, "/Users/[redacted]");
    let s = WIN_USERS_BS_RE.replace_all(&s, "${1}[redacted]");
    let s = WIN_USERS_FS_RE.replace_all(&s, "${1}[redacted]");
    s.into_owned()
}

fn status_label(status: DiagnosticStatus) -> &'static str {
    match status {
        DiagnosticStatus::Passed => "PASS",
        DiagnosticStatus::Warning => "WARN",
        DiagnosticStatus::Failed => "FAIL",
        DiagnosticStatus::NotApplicable => "N/A",
    }
}

/// Formats a `DiagnosticsReport` as a human-readable, redacted plain-text summary.
pub fn format_diagnostics_report(report: &DiagnosticsReport) -> String {
    let mut out = String::new();
    out.push_str("Lumen Diagnostics Report\n");
    out.push_str(&format!(
        "Version: {} | Platform: {}/{}\n",
        redact_sensitive_text(&report.app_version),
        redact_sensitive_text(&report.os),
        redact_sensitive_text(&report.arch),
    ));
    out.push_str(&format!(
        "Generated: {}\n",
        redact_sensitive_text(&report.generated_at)
    ));
    out.push_str(&format!(
        "Summary: {} passed, {} warning, {} failed\n\n",
        report.passed_count, report.warning_count, report.failed_count
    ));

    for check in &report.checks {
        out.push_str(&format!(
            "[{}] {} ({}) - {} ms\n",
            status_label(check.status),
            redact_sensitive_text(&check.name),
            redact_sensitive_text(&check.id),
            check.duration_ms
        ));
        let desc = redact_sensitive_text(&check.description);
        if !desc.is_empty() {
            out.push_str(&format!("  Description: {}\n", desc));
        }
        let details = redact_sensitive_text(&check.details);
        if !details.is_empty() {
            out.push_str(&format!("  Details: {}\n", details));
        }
    }

    redact_sensitive_text(&out)
}

/// Evaluates Linux `/proc/sys/fs/inotify/max_user_watches` value.
pub fn evaluate_inotify_limit(raw: &str) -> (DiagnosticStatus, String) {
    match raw.trim().parse::<u64>() {
        Ok(watches) if watches >= 65536 => (
            DiagnosticStatus::Passed,
            format!("max_user_watches = {} (sufficient for folder watching)", watches),
        ),
        Ok(watches) => (
            DiagnosticStatus::Warning,
            format!(
                "max_user_watches = {} (< 65536); large watched folders may miss events. Raise fs.inotify.max_user_watches via sysctl.",
                watches
            ),
        ),
        Err(_) => (
            DiagnosticStatus::Warning,
            "Unable to parse /proc/sys/fs/inotify/max_user_watches".to_string(),
        ),
    }
}

fn validate_probe_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let parsed = url::Url::parse(trimmed).map_err(|e| format!("Invalid probe URL: {}", e))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Probe URL must not contain embedded credentials".to_string());
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| "Probe URL is missing a host".to_string())?;
    let is_loopback = matches!(host, "127.0.0.1" | "localhost" | "[::1]");
    match parsed.scheme() {
        "https" => Ok(trimmed.to_string()),
        "http" if is_loopback => Ok(trimmed.to_string()),
        _ => Err("Probe URL must use https:// (or http:// on loopback for testing)".to_string()),
    }
}

async fn run_dns_check(opts: &DiagnosticsOptions) -> DiagnosticCheckResult {
    let start = Instant::now();
    let hosts: Vec<String> = match &opts.skip_network_dns_override {
        Some(list) if list.is_empty() => {
            return DiagnosticCheckResult {
                id: "dns".to_string(),
                name: "DNS Resolution".to_string(),
                description: "Verify DNS resolution for Google authentication and upload hosts".to_string(),
                status: DiagnosticStatus::NotApplicable,
                details: "Skipped by test override".to_string(),
                duration_ms: start.elapsed().as_millis() as u64,
            };
        }
        Some(list) => list.clone(),
        None => vec![
            "android.clients.google.com:443".to_string(),
            "photos.google.com:443".to_string(),
        ],
    };

    let mut summaries = Vec::new();
    let mut failures = Vec::new();

    for host in hosts {
        let target = if host.contains(':') {
            host.clone()
        } else {
            format!("{}:443", host)
        };
        let lookup_res =
            tokio::time::timeout(PROBE_TIMEOUT, tokio::net::lookup_host(target)).await;
        match lookup_res {
            Ok(Ok(addrs)) => {
                let count = addrs.count();
                if count == 0 {
                    failures.push(format!("{}: no addresses returned", host));
                } else {
                    summaries.push(format!("{} ({} addr)", host, count));
                }
            }
            Ok(Err(e)) => {
                failures.push(format!("{}: {}", host, e));
            }
            Err(_) => {
                failures.push(format!("{}: timed out after 5s", host));
            }
        }
    }

    let duration_ms = start.elapsed().as_millis() as u64;
    if failures.is_empty() {
        DiagnosticCheckResult {
            id: "dns".to_string(),
            name: "DNS Resolution".to_string(),
            description: "Verify DNS resolution for Google authentication and upload hosts".to_string(),
            status: DiagnosticStatus::Passed,
            details: format!("Resolved {} in {} ms", summaries.join(", "), duration_ms),
            duration_ms,
        }
    } else {
        DiagnosticCheckResult {
            id: "dns".to_string(),
            name: "DNS Resolution".to_string(),
            description: "Verify DNS resolution for Google authentication and upload hosts".to_string(),
            status: DiagnosticStatus::Failed,
            details: format!("DNS lookup failed: {}", failures.join("; ")),
            duration_ms,
        }
    }
}

async fn run_http_head_probe(
    id: &str,
    name: &str,
    description: &str,
    url: &str,
    proxy: &str,
) -> DiagnosticCheckResult {
    let start = Instant::now();
    let validated = match validate_probe_url(url) {
        Ok(u) => u,
        Err(err) => {
            return DiagnosticCheckResult {
                id: id.to_string(),
                name: name.to_string(),
                description: description.to_string(),
                status: DiagnosticStatus::Failed,
                details: err,
                duration_ms: start.elapsed().as_millis() as u64,
            };
        }
    };

    let client = match create_http_client(if proxy.trim().is_empty() { None } else { Some(proxy) }) {
        Ok(c) => c,
        Err(err) => {
            return DiagnosticCheckResult {
                id: id.to_string(),
                name: name.to_string(),
                description: description.to_string(),
                status: DiagnosticStatus::Failed,
                details: redact_sensitive_text(&format!("HTTP client init failed: {}", err)),
                duration_ms: start.elapsed().as_millis() as u64,
            };
        }
    };

    let req_fut = client.head(&validated).timeout(PROBE_TIMEOUT).send();
    let (status, details) = match tokio::time::timeout(PROBE_TIMEOUT, req_fut).await {
        Ok(Ok(resp)) => {
            let code = resp.status().as_u16();
            let elapsed = start.elapsed().as_millis() as u64;
            if code >= 500 {
                (
                    DiagnosticStatus::Warning,
                    format!("Endpoint responded with HTTP {} in {} ms", code, elapsed),
                )
            } else {
                (
                    DiagnosticStatus::Passed,
                    format!("Reachable (HTTP {}) in {} ms", code, elapsed),
                )
            }
        }
        Ok(Err(e)) => (
            DiagnosticStatus::Failed,
            redact_sensitive_text(&format!("Request failed: {}", format_reqwest_error(&e))),
        ),
        Err(_) => (
            DiagnosticStatus::Failed,
            "Probe timed out after 5000 ms".to_string(),
        ),
    };

    DiagnosticCheckResult {
        id: id.to_string(),
        name: name.to_string(),
        description: description.to_string(),
        status,
        details,
        duration_ms: start.elapsed().as_millis() as u64,
    }
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn run_hasher_check_sync() -> DiagnosticCheckResult {
    let start = Instant::now();
    let id = "hasher".to_string();
    let name = "SHA-1 Disk Hash Benchmark".to_string();
    let description = "Benchmark local disk write and SHA-1 hashing throughput".to_string();

    let temp_name = format!(
        "lumen-diag-sha1-{}-{:016x}.bin",
        std::process::id(),
        rand::random::<u64>()
    );
    let temp_path = std::env::temp_dir().join(temp_name);

    let mut open_opts = OpenOptions::new();
    open_opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open_opts.mode(0o600);
        open_opts.custom_flags(libc::O_NOFOLLOW);
    }

    let mut file = match open_opts.open(&temp_path) {
        Ok(f) => f,
        Err(e) => {
            return DiagnosticCheckResult {
                id,
                name,
                description,
                status: DiagnosticStatus::Failed,
                details: redact_sensitive_text(&format!("Failed to create benchmark temp file: {}", e)),
                duration_ms: start.elapsed().as_millis() as u64,
            };
        }
    };
    let _guard = TempFileGuard(temp_path.clone());

    let mut payload = vec![0u8; HASHER_BENCHMARK_BYTES];
    for (idx, byte) in payload.iter_mut().enumerate() {
        *byte = ((idx.wrapping_mul(31)).wrapping_add(17) & 0xFF) as u8;
    }
    let expected_sha1 = Sha1::digest(&payload).to_vec();

    if let Err(e) = file.write_all(&payload).and_then(|_| file.sync_all()) {
        return DiagnosticCheckResult {
            id,
            name,
            description,
            status: DiagnosticStatus::Failed,
            details: redact_sensitive_text(&format!("Failed writing benchmark payload: {}", e)),
            duration_ms: start.elapsed().as_millis() as u64,
        };
    }
    drop(file);

    let hash_start = Instant::now();
    match calculate_file_sha1(&temp_path) {
        Ok((digest, _b64)) => {
            if digest != expected_sha1 {
                return DiagnosticCheckResult {
                    id,
                    name,
                    description,
                    status: DiagnosticStatus::Failed,
                    details: "SHA-1 digest verification mismatch on benchmark file".to_string(),
                    duration_ms: start.elapsed().as_millis() as u64,
                };
            }
            let hash_elapsed = hash_start.elapsed();
            let secs = hash_elapsed.as_secs_f64().max(0.000_001);
            let mb_per_sec = (HASHER_BENCHMARK_BYTES as f64 / (1024.0 * 1024.0)) / secs;
            let duration_ms = start.elapsed().as_millis() as u64;
            DiagnosticCheckResult {
                id,
                name,
                description,
                status: DiagnosticStatus::Passed,
                details: format!(
                    "Hashed 1.00 MiB in {} ms ({:.1} MB/s)",
                    hash_elapsed.as_millis(),
                    mb_per_sec
                ),
                duration_ms,
            }
        }
        Err(e) => DiagnosticCheckResult {
            id,
            name,
            description,
            status: DiagnosticStatus::Failed,
            details: redact_sensitive_text(&format!("SHA-1 benchmark failed: {}", e)),
            duration_ms: start.elapsed().as_millis() as u64,
        },
    }
}

struct KeyringProbeGuard<'a> {
    keyring: &'a crate::keyring::KeyringStorage,
    account_key: String,
}

impl Drop for KeyringProbeGuard<'_> {
    fn drop(&mut self) {
        let _ = self.keyring.delete_credential(&self.account_key);
    }
}

fn run_keyring_check_sync(config_manager: &ConfigManager) -> DiagnosticCheckResult {
    let start = Instant::now();
    let id = "keyring".to_string();
    let name = "OS Keyring Read/Write".to_string();
    let description = "Verify OS keyring credential storage read, write, and delete".to_string();

    let probe_account = format!("__lumen_diag_probe_{:016x}__", rand::random::<u64>());
    let probe_value = "lumen_diagnostics_probe_ok";
    let keyring = config_manager.keyring();
    let _guard = KeyringProbeGuard {
        keyring,
        account_key: probe_account.clone(),
    };

    if let Err(e) = keyring.store_credential(&probe_account, probe_value) {
        return DiagnosticCheckResult {
            id,
            name,
            description,
            status: DiagnosticStatus::Warning,
            details: redact_sensitive_text(&format!(
                "OS keyring unavailable ({}); credentials fall back to local 0600 config",
                e
            )),
            duration_ms: start.elapsed().as_millis() as u64,
        };
    }

    match keyring.get_credential(&probe_account) {
        Ok(Some(val)) if val == probe_value => {}
        Ok(Some(_)) => {
            return DiagnosticCheckResult {
                id,
                name,
                description,
                status: DiagnosticStatus::Failed,
                details: "OS keyring read-back value did not match probe value".to_string(),
                duration_ms: start.elapsed().as_millis() as u64,
            };
        }
        Ok(None) => {
            return DiagnosticCheckResult {
                id,
                name,
                description,
                status: DiagnosticStatus::Failed,
                details: "OS keyring write succeeded, but probe entry was not returned on read".to_string(),
                duration_ms: start.elapsed().as_millis() as u64,
            };
        }
        Err(e) => {
            return DiagnosticCheckResult {
                id,
                name,
                description,
                status: DiagnosticStatus::Failed,
                details: redact_sensitive_text(&format!("OS keyring read failed: {}", e)),
                duration_ms: start.elapsed().as_millis() as u64,
            };
        }
    }

    if let Err(e) = keyring.delete_credential(&probe_account) {
        return DiagnosticCheckResult {
            id,
            name,
            description,
            status: DiagnosticStatus::Failed,
            details: redact_sensitive_text(&format!("OS keyring cleanup delete failed: {}", e)),
            duration_ms: start.elapsed().as_millis() as u64,
        };
    }

    match keyring.get_credential(&probe_account) {
        Ok(None) => DiagnosticCheckResult {
            id,
            name,
            description,
            status: DiagnosticStatus::Passed,
            details: "OS keyring write, read-verify, and delete roundtrip succeeded".to_string(),
            duration_ms: start.elapsed().as_millis() as u64,
        },
        Ok(Some(_)) => DiagnosticCheckResult {
            id,
            name,
            description,
            status: DiagnosticStatus::Failed,
            details: "OS keyring probe entry remained present after deletion".to_string(),
            duration_ms: start.elapsed().as_millis() as u64,
        },
        Err(e) => DiagnosticCheckResult {
            id,
            name,
            description,
            status: DiagnosticStatus::Failed,
            details: redact_sensitive_text(&format!("OS keyring post-delete verify failed: {}", e)),
            duration_ms: start.elapsed().as_millis() as u64,
        },
    }
}

fn find_executable_in_path(names: &[&str]) -> Option<String> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for name in names {
            let candidate = dir.join(name);
            if let Ok(meta) = std::fs::metadata(&candidate) {
                if meta.is_file() {
                    return Some((*name).to_string());
                }
            }
        }
    }
    None
}

fn detect_browser_or_webview_sync() -> (bool, String) {
    #[cfg(target_os = "linux")]
    {
        const BROWSER_NAMES: &[&str] = &[
            "chromium",
            "chromium-browser",
            "google-chrome",
            "google-chrome-stable",
            "microsoft-edge",
            "brave-browser",
            "brave",
        ];
        const ABS_BROWSERS: &[(&str, &str)] = &[
            ("/usr/bin/chromium", "chromium"),
            ("/usr/bin/chromium-browser", "chromium-browser"),
            ("/usr/bin/google-chrome", "google-chrome"),
            ("/usr/bin/google-chrome-stable", "google-chrome-stable"),
            ("/usr/bin/brave", "brave"),
            ("/opt/google/chrome/chrome", "google-chrome"),
            (
                "/var/lib/flatpak/exports/bin/org.chromium.Chromium",
                "org.chromium.Chromium (Flatpak)",
            ),
            (
                "/var/lib/flatpak/exports/bin/com.google.Chrome",
                "com.google.Chrome (Flatpak)",
            ),
        ];
        const WEBKIT_LIBS: &[&str] = &[
            "/usr/lib/libwebkit2gtk-4.1.so.0",
            "/usr/lib/x86_64-linux-gnu/libwebkit2gtk-4.1.so.0",
            "/usr/lib64/libwebkit2gtk-4.1.so.0",
            "/usr/lib/aarch64-linux-gnu/libwebkit2gtk-4.1.so.0",
            "/usr/lib/libwebkit2gtk-4.0.so.37",
            "/usr/lib/x86_64-linux-gnu/libwebkit2gtk-4.0.so.37",
        ];

        let browser = find_executable_in_path(BROWSER_NAMES).or_else(|| {
            ABS_BROWSERS
                .iter()
                .find(|(p, _)| Path::new(p).is_file())
                .map(|(_, label)| (*label).to_string())
        });
        let has_webkit = WEBKIT_LIBS.iter().any(|p| Path::new(p).exists());

        match (browser, has_webkit) {
            (Some(b), true) => (
                true,
                format!("Chromium-family browser ({}) and WebKitGTK runtime detected", b),
            ),
            (Some(b), false) => (
                true,
                format!("Chromium-family browser ({}) detected", b),
            ),
            (None, true) => (
                true,
                "WebKitGTK runtime detected (no standalone Chromium binary in PATH)".to_string(),
            ),
            (None, false) => (
                false,
                "No Chromium/Chrome binary or WebKitGTK runtime detected; interactive Google sign-in may require installing Chromium or WebKitGTK".to_string(),
            ),
        }
    }

    #[cfg(target_os = "windows")]
    {
        let mut candidates: Vec<PathBuf> = Vec::new();
        for env_key in ["ProgramFiles(x86)", "ProgramFiles", "LocalAppData"] {
            if let Some(base) = std::env::var_os(env_key) {
                let b = PathBuf::from(base);
                candidates.push(b.join("Microsoft").join("EdgeWebView").join("Application"));
                candidates.push(b.join("Microsoft").join("Edge").join("Application").join("msedge.exe"));
                candidates.push(b.join("Google").join("Chrome").join("Application").join("chrome.exe"));
                candidates.push(b.join("BraveSoftware").join("Brave-Browser").join("Application").join("brave.exe"));
            }
        }
        let webview2_found = candidates
            .iter()
            .any(|p| p.ends_with("Application") && p.is_dir());
        let browser_found = candidates
            .iter()
            .any(|p| p.extension().is_some() && p.is_file());

        if webview2_found && browser_found {
            (true, "Microsoft Edge WebView2 runtime and Chromium-family browser detected".to_string())
        } else if webview2_found {
            (true, "Microsoft Edge WebView2 runtime detected".to_string())
        } else if browser_found {
            (true, "Chromium-family browser detected".to_string())
        } else if find_executable_in_path(&["msedge.exe", "chrome.exe", "brave.exe"]).is_some() {
            (true, "Chromium-family browser detected in PATH".to_string())
        } else {
            (
                false,
                "WebView2 runtime and Chromium/Edge/Chrome binaries were not found in standard Windows locations".to_string(),
            )
        }
    }

    #[cfg(target_os = "macos")]
    {
        let has_wkwebview = Path::new("/System/Library/Frameworks/WebKit.framework").exists();
        let has_chrome = [
            "/Applications/Google Chrome.app",
            "/Applications/Chromium.app",
            "/Applications/Microsoft Edge.app",
            "/Applications/Brave Browser.app",
        ]
        .iter()
        .any(|p| Path::new(p).exists());

        match (has_wkwebview, has_chrome) {
            (true, true) => (true, "macOS WKWebView framework and Chromium-family browser detected".to_string()),
            (true, false) => (true, "macOS WKWebView framework available".to_string()),
            (false, true) => (true, "Chromium-family browser detected".to_string()),
            (false, false) => (false, "Neither WKWebView nor a Chromium-family browser was detected".to_string()),
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        let _ = find_executable_in_path(&["chromium"]);
        (false, "Browser/WebView detection is not implemented for this OS".to_string())
    }
}

fn run_browser_check_sync(override_summary: Option<(bool, String)>) -> DiagnosticCheckResult {
    let start = Instant::now();
    let (ready, details) = match override_summary {
        Some((r, msg)) => (r, redact_sensitive_text(&msg)),
        None => detect_browser_or_webview_sync(),
    };

    DiagnosticCheckResult {
        id: "browser".to_string(),
        name: "Chromium / WebView Readiness".to_string(),
        description: "Check availability of Chromium or native OS WebView runtime for interactive sign-in".to_string(),
        status: if ready {
            DiagnosticStatus::Passed
        } else {
            DiagnosticStatus::Warning
        },
        details,
        duration_ms: start.elapsed().as_millis() as u64,
    }
}

fn run_inotify_check_sync() -> DiagnosticCheckResult {
    let start = Instant::now();
    let id = "inotify".to_string();
    let name = "Linux inotify Watch Limit".to_string();
    let description = "Check Linux kernel inotify max_user_watches limit for folder watching".to_string();

    #[cfg(target_os = "linux")]
    {
        use std::io::Read;
        let path = Path::new("/proc/sys/fs/inotify/max_user_watches");
        let mut buf = String::new();
        let (status, details) = match std::fs::File::open(path) {
            Ok(f) => match f.take(128).read_to_string(&mut buf) {
                Ok(_) => evaluate_inotify_limit(&buf),
                Err(e) => (
                    DiagnosticStatus::Warning,
                    redact_sensitive_text(&format!("Failed to read max_user_watches: {}", e)),
                ),
            },
            Err(e) => (
                DiagnosticStatus::Warning,
                redact_sensitive_text(&format!("Unable to open max_user_watches: {}", e)),
            ),
        };
        DiagnosticCheckResult {
            id,
            name,
            description,
            status,
            details,
            duration_ms: start.elapsed().as_millis() as u64,
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        DiagnosticCheckResult {
            id,
            name,
            description,
            status: DiagnosticStatus::NotApplicable,
            details: "Not applicable on this operating system".to_string(),
            duration_ms: start.elapsed().as_millis() as u64,
        }
    }
}

fn run_account_check_sync(config_manager: &ConfigManager) -> DiagnosticCheckResult {
    let start = Instant::now();
    let id = "account".to_string();
    let name = "Active Account Token Status".to_string();
    let description = "Inspect active account credential presence and structural token binding".to_string();

    let cfg = config_manager.get_config();
    let selected = cfg.account.selected.trim().to_string();
    if selected.is_empty() {
        return DiagnosticCheckResult {
            id,
            name,
            description,
            status: DiagnosticStatus::Warning,
            details: "No active account selected; sign in to enable cloud backup".to_string(),
            duration_ms: start.elapsed().as_millis() as u64,
        };
    }

    let in_keyring = matches!(
        config_manager.keyring().get_credential(&selected),
        Ok(Some(ref c)) if !c.trim().is_empty()
    );

    match config_manager.get_credential_for_account(Some(&selected)) {
        Ok(cred) => {
            let params: std::collections::HashMap<String, String> =
                url::form_urlencoded::parse(cred.as_bytes()).into_owned().collect();

            let token_val = params
                .get("Token")
                .or_else(|| params.get("oauth_token"))
                .map(|s| s.trim())
                .unwrap_or("");
            let has_token = !token_val.is_empty();
            let has_android_id = params
                .get("androidId")
                .is_some_and(|v| !v.trim().is_empty());
            let email_matches = params
                .get("Email")
                .is_some_and(|e| e.trim().eq_ignore_ascii_case(&selected));

            if !has_token {
                return DiagnosticCheckResult {
                    id,
                    name,
                    description,
                    status: DiagnosticStatus::Failed,
                    details: "Active account credential is missing a Token parameter; please sign in again".to_string(),
                    duration_ms: start.elapsed().as_millis() as u64,
                };
            }

            let token_kind = if token_val.starts_with("aas_et/") {
                "aas_et master token"
            } else if token_val.starts_with("oauth2_4/") {
                "oauth2_4 token"
            } else {
                "non-empty token"
            };
            let storage_kind = if in_keyring {
                "OS keyring"
            } else {
                "config fallback"
            };
            let binding_state = if has_android_id && email_matches {
                "bound (androidId + email verified)"
            } else if has_android_id {
                "androidId present"
            } else {
                "missing androidId binding"
            };

            let status = if in_keyring && has_android_id {
                DiagnosticStatus::Passed
            } else {
                DiagnosticStatus::Warning
            };

            DiagnosticCheckResult {
                id,
                name,
                description,
                status,
                details: format!(
                    "Active account credential present in {} ({}, {})",
                    storage_kind, token_kind, binding_state
                ),
                duration_ms: start.elapsed().as_millis() as u64,
            }
        }
        Err(e) => DiagnosticCheckResult {
            id,
            name,
            description,
            status: DiagnosticStatus::Failed,
            details: redact_sensitive_text(&format!("Credential lookup failed: {}", e)),
            duration_ms: start.elapsed().as_millis() as u64,
        },
    }
}

/// Runs the 8-check Lumen self-diagnostics suite asynchronously and returns a redacted report.
pub async fn run_diagnostics(opts: &DiagnosticsOptions) -> DiagnosticsReport {
    let proxy = opts.config_manager.get_preferences().proxy;
    let auth_url = opts
        .auth_endpoint_override
        .as_deref()
        .unwrap_or(DEFAULT_AUTH_PROBE_URL)
        .to_string();
    let scotty_url = opts
        .scotty_endpoint_override
        .as_deref()
        .unwrap_or(DEFAULT_SCOTTY_PROBE_URL)
        .to_string();

    let cfg_for_keyring = opts.config_manager.clone();
    let cfg_for_account = opts.config_manager.clone();
    let browser_override = opts.browser_summary.clone();

    let dns_fut = run_dns_check(opts);
    let auth_fut = run_http_head_probe(
        "auth",
        "Google Auth Endpoint",
        "Check connectivity to Google authentication endpoint",
        &auth_url,
        &proxy,
    );
    let scotty_fut = run_http_head_probe(
        "scotty",
        "Scotty Upload Gateway",
        "Check connectivity to Google Photos Scotty upload gateway",
        &scotty_url,
        &proxy,
    );
    let hasher_fut = tokio::task::spawn_blocking(run_hasher_check_sync);
    let keyring_fut = tokio::task::spawn_blocking(move || run_keyring_check_sync(&cfg_for_keyring));
    let browser_fut = tokio::task::spawn_blocking(move || run_browser_check_sync(browser_override));
    let inotify_fut = tokio::task::spawn_blocking(run_inotify_check_sync);
    let account_fut = tokio::task::spawn_blocking(move || run_account_check_sync(&cfg_for_account));

    let (dns_res, auth_res, scotty_res, hasher_res, keyring_res, browser_res, inotify_res, account_res) =
        tokio::join!(
            dns_fut,
            auth_fut,
            scotty_fut,
            hasher_fut,
            keyring_fut,
            browser_fut,
            inotify_fut,
            account_fut
        );

    let unwrap_blocking = |id: &str, name: &str, desc: &str, r: Result<DiagnosticCheckResult, tokio::task::JoinError>| -> DiagnosticCheckResult {
        match r {
            Ok(mut c) => {
                c.details = redact_sensitive_text(&c.details);
                c
            }
            Err(e) => DiagnosticCheckResult {
                id: id.to_string(),
                name: name.to_string(),
                description: desc.to_string(),
                status: DiagnosticStatus::Failed,
                details: redact_sensitive_text(&format!("Diagnostic task panicked: {}", e)),
                duration_ms: 0,
            },
        }
    };

    let checks = vec![
        DiagnosticCheckResult {
            details: redact_sensitive_text(&dns_res.details),
            ..dns_res
        },
        DiagnosticCheckResult {
            details: redact_sensitive_text(&auth_res.details),
            ..auth_res
        },
        DiagnosticCheckResult {
            details: redact_sensitive_text(&scotty_res.details),
            ..scotty_res
        },
        unwrap_blocking(
            "hasher",
            "SHA-1 Disk Hash Benchmark",
            "Benchmark local disk write and SHA-1 hashing throughput",
            hasher_res,
        ),
        unwrap_blocking(
            "keyring",
            "OS Keyring Read/Write",
            "Verify OS keyring credential storage read, write, and delete",
            keyring_res,
        ),
        unwrap_blocking(
            "browser",
            "Chromium / WebView Readiness",
            "Check availability of Chromium or native OS WebView runtime for interactive sign-in",
            browser_res,
        ),
        unwrap_blocking(
            "inotify",
            "Linux inotify Watch Limit",
            "Check Linux kernel inotify max_user_watches limit for folder watching",
            inotify_res,
        ),
        unwrap_blocking(
            "account",
            "Active Account Token Status",
            "Inspect active account credential presence and structural token binding",
            account_res,
        ),
    ];

    let passed_count = checks
        .iter()
        .filter(|c| c.status == DiagnosticStatus::Passed)
        .count();
    let warning_count = checks
        .iter()
        .filter(|c| c.status == DiagnosticStatus::Warning)
        .count();
    let failed_count = checks
        .iter()
        .filter(|c| c.status == DiagnosticStatus::Failed)
        .count();

    DiagnosticsReport {
        app_version: opts.app_version.clone(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        generated_at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        checks,
        passed_count,
        warning_count,
        failed_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keyring::{FailingKeyringProvider, KeyringStorage, MockKeyringProvider};
    use tempfile::tempdir;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn test_run_diagnostics_end_to_end_with_wiremock_and_mock_keyring() {
        let server = MockServer::start().await;
        Mock::given(method("HEAD"))
            .and(path("/auth"))
            .respond_with(ResponseTemplate::new(405))
            .mount(&server)
            .await;
        Mock::given(method("HEAD"))
            .and(path("/upload"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;

        let dir = tempdir().unwrap();
        let cfg_path = dir.path().join("lumen.config");
        let mock_provider = Arc::new(MockKeyringProvider::new());
        let keyring = Arc::new(KeyringStorage::new(mock_provider));
        let cfg_mgr = Arc::new(ConfigManager::new(cfg_path, keyring.clone()));

        let secret_token = "aas_et/AK6SecretMasterTokenValue1234567890";
        cfg_mgr
            .save_credential(
                "alice@example.com",
                &format!("androidId=1234567890abcdef&Email=alice@example.com&Token={}", secret_token),
            )
            .unwrap();

        let mut opts = DiagnosticsOptions::new(cfg_mgr.clone(), "2.1.1");
        opts.browser_summary = Some((true, "Mock Chromium ready".to_string()));
        opts.auth_endpoint_override = Some(format!("{}/auth", server.uri()));
        opts.scotty_endpoint_override = Some(format!("{}/upload", server.uri()));
        opts.skip_network_dns_override = Some(vec![]);

        let report = run_diagnostics(&opts).await;
        assert_eq!(report.app_version, "2.1.1");
        assert_eq!(report.checks.len(), 8);

        let by_id = |id: &str| report.checks.iter().find(|c| c.id == id).unwrap();
        assert_eq!(by_id("dns").status, DiagnosticStatus::NotApplicable);
        assert_eq!(by_id("auth").status, DiagnosticStatus::Passed);
        assert_eq!(by_id("scotty").status, DiagnosticStatus::Passed);
        assert_eq!(by_id("hasher").status, DiagnosticStatus::Passed);
        assert_eq!(by_id("keyring").status, DiagnosticStatus::Passed);
        assert_eq!(by_id("browser").status, DiagnosticStatus::Passed);
        assert_eq!(by_id("account").status, DiagnosticStatus::Passed);

        #[cfg(not(target_os = "linux"))]
        assert_eq!(by_id("inotify").status, DiagnosticStatus::NotApplicable);

        // Verify JSON serialization matches frontend camelCase / snake_case contract
        let json_val = serde_json::to_value(&report).unwrap();
        assert!(json_val.get("appVersion").is_some());
        assert!(json_val.get("generatedAt").is_some());
        assert!(json_val.get("passedCount").is_some());
        assert!(json_val.get("warningCount").is_some());
        assert!(json_val.get("failedCount").is_some());
        assert_eq!(json_val["checks"][1]["status"], "passed");
        assert!(json_val["checks"][1].get("durationMs").is_some());

        // Verify NO secrets or email leaked anywhere in the serialized report or formatted text
        let formatted = format_diagnostics_report(&report);
        assert!(!formatted.contains(secret_token));
        assert!(!formatted.contains("AK6SecretMasterTokenValue1234567890"));
        assert!(!formatted.contains("alice@example.com"));
        assert!(!serde_json::to_string(&report).unwrap().contains(secret_token));
    }

    #[tokio::test]
    async fn test_run_diagnostics_with_failing_keyring_and_no_account() {
        let dir = tempdir().unwrap();
        let cfg_path = dir.path().join("lumen.config");
        let keyring = Arc::new(KeyringStorage::new(Arc::new(FailingKeyringProvider)));
        let cfg_mgr = Arc::new(ConfigManager::new(cfg_path, keyring));

        let mut opts = DiagnosticsOptions::new(cfg_mgr, "2.1.1");
        opts.browser_summary = Some((false, "Missing WebView".to_string()));
        opts.auth_endpoint_override = Some("http://example.com/auth".to_string()); // rejected non-loopback http
        opts.scotty_endpoint_override = Some("file:///etc/passwd".to_string()); // rejected scheme
        opts.skip_network_dns_override = Some(vec![]);

        let report = run_diagnostics(&opts).await;
        let by_id = |id: &str| report.checks.iter().find(|c| c.id == id).unwrap();

        assert_eq!(by_id("auth").status, DiagnosticStatus::Failed);
        assert_eq!(by_id("scotty").status, DiagnosticStatus::Failed);
        assert_eq!(by_id("keyring").status, DiagnosticStatus::Warning);
        assert_eq!(by_id("browser").status, DiagnosticStatus::Warning);
        assert_eq!(by_id("account").status, DiagnosticStatus::Warning);
    }

    #[test]
    fn test_evaluate_inotify_limit() {
        let (s_low, d_low) = evaluate_inotify_limit("8192\n");
        assert_eq!(s_low, DiagnosticStatus::Warning);
        assert!(d_low.contains("fs.inotify.max_user_watches"));

        let (s_edge, _) = evaluate_inotify_limit("65536");
        assert_eq!(s_edge, DiagnosticStatus::Passed);

        let (s_ok, _) = evaluate_inotify_limit("524288\n");
        assert_eq!(s_ok, DiagnosticStatus::Passed);

        let (s_bad, _) = evaluate_inotify_limit("not-a-number");
        assert_eq!(s_bad, DiagnosticStatus::Warning);
    }

    #[test]
    fn test_redact_sensitive_text_and_format_report() {
        let raw = concat!(
            "Authorization: Bearer ya29.a0AfH6SMBxSecretToken12345\n",
            "oauth2_4/0AX4XfWhSecretOauthCode ",
            "aas_et/AK6MasterSecret999 ",
            "1//0gRefreshTokenXYZ ",
            "Cookie: __Secure-1PSID=cookie_secret_1; SAPISID=sapi_secret_2; SID=sid_secret_3; ",
            "Token=tok_val&oauth_token=ot_val&access_token=at_val&refresh_token=rt_val&password=hunter2&secret=topsec ",
            "User alice.smith+test@private-domain.com failed on ",
            "/home/alice/Pictures/vacation.jpg and /Users/bob/Desktop/img.png and C:\\Users\\Charlie\\Photos\\a.jpg"
        );

        let redacted = redact_sensitive_text(raw);
        for forbidden in [
            "ya29.a0AfH6SMBxSecretToken12345",
            "0AX4XfWhSecretOauthCode",
            "AK6MasterSecret999",
            "0gRefreshTokenXYZ",
            "cookie_secret_1",
            "sapi_secret_2",
            "sid_secret_3",
            "tok_val",
            "ot_val",
            "at_val",
            "rt_val",
            "hunter2",
            "topsec",
            "alice.smith+test@private-domain.com",
            "/home/alice",
            "/Users/bob",
            "C:\\Users\\Charlie",
        ] {
            assert!(
                !redacted.contains(forbidden),
                "redacted text leaked '{}': {}",
                forbidden,
                redacted
            );
        }

        assert!(redacted.contains("/home/[redacted]/Pictures/vacation.jpg"));
        assert!(redacted.contains("/Users/[redacted]/Desktop/img.png"));
        assert!(redacted.contains("C:\\Users\\[redacted]\\Photos\\a.jpg"));
        assert!(redacted.contains("[redacted-email]"));
        assert!(redacted.contains("[redacted-token]"));

        // Also test format_diagnostics_report redacts fields inside DiagnosticsReport
        let report = DiagnosticsReport {
            app_version: "2.1.1".to_string(),
            os: "linux".to_string(),
            arch: "x86_64".to_string(),
            generated_at: "2026-12-01T00:00:00Z".to_string(),
            passed_count: 1,
            warning_count: 0,
            failed_count: 0,
            checks: vec![DiagnosticCheckResult {
                id: "account".to_string(),
                name: "Active Account".to_string(),
                description: "Token check for user@example.com".to_string(),
                status: DiagnosticStatus::Passed,
                details: "Authorization: Bearer secret_bearer_xyz at /home/rei/secret".to_string(),
                duration_ms: 5,
            }],
        };

        let formatted = format_diagnostics_report(&report);
        assert!(!formatted.contains("user@example.com"));
        assert!(!formatted.contains("secret_bearer_xyz"));
        assert!(!formatted.contains("/home/rei"));
        assert!(formatted.contains("Lumen Diagnostics Report"));
        assert!(formatted.contains("[PASS] Active Account (account) - 5 ms"));
    }

    #[test]
    fn test_redact_url_userinfo() {
        let raw = "Proxy error via http://alice:SuperSecret!@10.0.0.5:8080 and socks5h://bob@example.com:1080/path";
        let redacted = redact_sensitive_text(raw);
        assert!(!redacted.contains("alice"));
        assert!(!redacted.contains("SuperSecret!"));
        assert!(!redacted.contains("bob@"));
        assert!(redacted.contains("http://[redacted]@10.0.0.5:8080"));
        assert!(redacted.contains("socks5h://[redacted]@example.com:1080/path"));
    }
}
