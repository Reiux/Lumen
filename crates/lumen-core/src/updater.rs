use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const DEFAULT_RELEASES_URL: &str = "https://github.com/Reiux/Lumen/releases/latest";
pub const UPDATE_THROTTLE_DURATION: Duration = Duration::from_secs(12 * 3600); // 12 hours
pub const MAX_UPDATE_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024; // 512 MiB
static UPDATE_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct UpdateInfo {
    #[serde(rename = "currentVersion")]
    pub current_version: String,
    #[serde(rename = "latestVersion")]
    pub latest_version: String,
    #[serde(rename = "hasUpdate")]
    pub has_update: bool,
    #[serde(rename = "releaseUrl")]
    pub release_url: String,
    #[serde(rename = "releaseNotes")]
    pub release_notes: String,
    #[serde(rename = "checkedAt")]
    pub checked_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone)]
struct CacheEntry {
    etag: String,
    info: UpdateInfo,
}

#[derive(Clone)]
pub struct UpdateChecker {
    client: reqwest::Client,
    cache: Arc<RwLock<HashMap<String, CacheEntry>>>,
    proxy_override: Option<String>,
}

impl Default for UpdateChecker {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitHubReleaseAsset {
    pub name: String,
    #[serde(alias = "browser_download_url")]
    pub browser_download_url: String,
    pub size: u64,
    #[serde(default)]
    pub digest: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateReleaseMetadata {
    pub tag: String,
    pub release_notes: String,
    pub published_at: String,
    pub release_url: String,
    pub asset_name: Option<String>,
    pub asset_download_url: Option<String>,
    pub asset_size: u64,
    pub expected_sha256: Option<String>,
    pub checksum_available: bool,
    pub unsupported_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDownloadProgress {
    pub tag: String,
    pub asset_name: String,
    pub phase: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: f64,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VerifiedUpdateArtifact {
    pub tag: String,
    pub asset_name: String,
    pub file_path: PathBuf,
    pub sha256: String,
    pub bytes_downloaded: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateApplyOutcome {
    pub action: String,
    pub should_exit: bool,
    pub message: String,
    pub target_path: String,
}

fn is_trusted_github_lumen_url(u: &url::Url) -> bool {
    u.scheme() == "https"
        && u.host_str() == Some("github.com")
        && u.port().is_none()
        && u.username().is_empty()
        && u.password().is_none()
        && u.path().to_ascii_lowercase().starts_with("/reiux/lumen/")
}

pub fn is_trusted_github_api_url(u: &url::Url) -> bool {
    u.scheme() == "https"
        && u.host_str() == Some("api.github.com")
        && u.port().is_none()
        && u.username().is_empty()
        && u.password().is_none()
        && u.path().to_ascii_lowercase().starts_with("/repos/reiux/lumen/releases/")
}

pub fn is_trusted_release_download_url(u: &url::Url) -> bool {
    if u.scheme() != "https" || u.port().is_some() || !u.username().is_empty() || u.password().is_some() {
        return false;
    }
    match u.host_str() {
        Some("github.com") => u
            .path()
            .to_ascii_lowercase()
            .starts_with("/reiux/lumen/releases/download/"),
        Some("objects.githubusercontent.com")
        | Some("release-assets.githubusercontent.com")
        | Some("github-releases.githubusercontent.com") => true,
        _ => false,
    }
}

pub fn validate_release_asset_filename(name: &str) -> Result<&str, String> {
    if name.is_empty() || name.trim() != name {
        return Err("Invalid release asset filename: empty or whitespace".to_string());
    }
    if name.starts_with('.') {
        return Err("Invalid release asset filename: leading dot not allowed".to_string());
    }
    if name.contains('/') || name.contains('\\') || name.contains("..") || name.contains('\0') {
        return Err("Invalid release asset filename: path traversal or separator not allowed".to_string());
    }
    if name.chars().any(|c| c.is_control()) {
        return Err("Invalid release asset filename: control character not allowed".to_string());
    }
    Ok(name)
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn parse_github_digest(digest: &str) -> Option<String> {
    let trimmed = digest.trim();
    let hex = trimmed
        .strip_prefix("sha256:")
        .or_else(|| trimmed.strip_prefix("SHA256:"))?;
    let hex = hex.trim();
    is_valid_sha256_hex(hex).then(|| hex.to_ascii_lowercase())
}

pub fn parse_sha256sums(content: &str, target_filename: &str) -> Option<String> {
    let target = target_filename.trim();
    if target.is_empty() {
        return None;
    }
    let non_empty_lines: Vec<&str> = content
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();

    if non_empty_lines.len() == 1 {
        let single = non_empty_lines[0];
        if !single.contains(char::is_whitespace) && is_valid_sha256_hex(single) {
            return Some(single.to_ascii_lowercase());
        }
    }

    for line in non_empty_lines {
        let Some(ws_idx) = line.find(char::is_whitespace) else {
            continue;
        };
        let hash_part = &line[..ws_idx];
        if !is_valid_sha256_hex(hash_part) {
            continue;
        }
        let rest = line[ws_idx..].trim_start();
        let file_part = rest
            .strip_prefix('*')
            .unwrap_or(rest)
            .strip_prefix("./")
            .unwrap_or_else(|| rest.strip_prefix('*').unwrap_or(rest));
        if file_part == target {
            return Some(hash_part.to_ascii_lowercase());
        }
    }
    None
}

pub fn select_platform_asset<'a>(
    assets: &'a [GitHubReleaseAsset],
    os: &str,
    arch: &str,
    is_appimage: bool,
    prefer_deb: bool,
) -> Option<&'a GitHubReleaseAsset> {
    let is_excluded = |name_lower: &str| {
        name_lower.contains("lumen-cli")
            || name_lower.starts_with("sha256sums")
            || name_lower.ends_with(".sha256")
            || name_lower.ends_with(".sha256sum")
            || name_lower.ends_with(".sig")
            || name_lower.ends_with(".asc")
    };

    let find_suffix = |suffix_lower: &str| -> Option<&'a GitHubReleaseAsset> {
        assets.iter().find(|a| {
            let lower = a.name.to_ascii_lowercase();
            !is_excluded(&lower) && lower.ends_with(suffix_lower)
        })
    };

    let os_lower = os.to_ascii_lowercase();
    let arch_lower = arch.to_ascii_lowercase();

    match (os_lower.as_str(), arch_lower.as_str()) {
        ("windows", "x86_64") => find_suffix("_windows_x64-setup.exe"),
        ("windows", "aarch64") => find_suffix("_windows_arm64-setup.exe"),
        ("macos", _) => find_suffix("_macos_universal.dmg").or_else(|| find_suffix(".dmg")),
        ("linux", "x86_64") => {
            if is_appimage {
                find_suffix("_linux_x64.appimage")
            } else if prefer_deb {
                find_suffix("_linux_x64.deb").or_else(|| find_suffix("_linux_x64.appimage"))
            } else {
                find_suffix("_linux_x64.appimage").or_else(|| find_suffix("_linux_x64.deb"))
            }
        }
        ("linux", "aarch64") => {
            if is_appimage {
                find_suffix("_linux_arm64.appimage")
            } else if prefer_deb {
                find_suffix("_linux_arm64.deb").or_else(|| find_suffix("_linux_arm64.appimage"))
            } else {
                find_suffix("_linux_arm64.appimage").or_else(|| find_suffix("_linux_arm64.deb"))
            }
        }
        _ => None,
    }
}

fn encode_release_tag_path_segment(tag: &str) -> String {
    let mut out = String::with_capacity(tag.len());
    for b in tag.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

impl UpdateChecker {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        Self {
            client,
            cache: Arc::new(RwLock::new(HashMap::new())),
            proxy_override: None,
        }
    }

    pub fn with_proxy(proxy: impl Into<String>) -> Self {
        let mut checker = Self::new();
        checker.proxy_override = Some(proxy.into());
        checker
    }

    pub fn with_proxy_override(&self, proxy: Option<String>) -> Self {
        Self {
            client: self.client.clone(),
            cache: self.cache.clone(),
            proxy_override: proxy,
        }
    }

    fn effective_proxy(&self) -> String {
        if let Some(ref p) = self.proxy_override {
            p.clone()
        } else {
            crate::config::ConfigManager::global().get_preferences().proxy
        }
    }

    fn resolve_proxy(&self, explicit_proxy: Option<&str>) -> String {
        if let Some(p) = explicit_proxy {
            p.to_string()
        } else {
            self.effective_proxy()
        }
    }

    pub async fn check_for_updates(
        &self,
        redirect_url: &str,
        current_version: &str,
        manual: bool,
        last_check: i64,
    ) -> UpdateInfo {
        self.check_for_updates_inner(redirect_url, current_version, manual, last_check, true, None)
            .await
    }

    pub async fn check_for_updates_with_proxy(
        &self,
        redirect_url: &str,
        current_version: &str,
        manual: bool,
        last_check: i64,
        proxy: Option<&str>,
    ) -> UpdateInfo {
        self.check_for_updates_inner(redirect_url, current_version, manual, last_check, true, proxy)
            .await
    }

    async fn check_for_updates_inner(
        &self,
        redirect_url: &str,
        current_version: &str,
        manual: bool,
        last_check: i64,
        enforce_trusted_origin: bool,
        explicit_proxy: Option<&str>,
    ) -> UpdateInfo {
        let now_sec = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;

        if enforce_trusted_origin {
            if let Ok(parsed) = url::Url::parse(redirect_url) {
                if !is_trusted_github_lumen_url(&parsed) {
                    return UpdateInfo {
                        current_version: current_version.to_string(),
                        has_update: false,
                        error: Some("Untrusted update redirect URL origin".to_string()),
                        ..Default::default()
                    };
                }
            } else {
                return UpdateInfo {
                    current_version: current_version.to_string(),
                    has_update: false,
                    error: Some("Invalid update URL format".to_string()),
                    ..Default::default()
                };
            }
        }

        if !manual && last_check > 0 && (now_sec - last_check) < (12 * 3600) {
            return UpdateInfo {
                current_version: current_version.to_string(),
                has_update: false,
                checked_at: now_sec.to_string(),
                ..Default::default()
            };
        }

        let cached_entry = self
            .cache
            .read()
            .ok()
            .and_then(|c| c.get(redirect_url).cloned());

        let configured_proxy = self.resolve_proxy(explicit_proxy);
        let active_client = if !configured_proxy.trim().is_empty() {
            match crate::net::create_http_client(Some(&configured_proxy)) {
                Ok(c) => c,
                Err(e) => {
                    return UpdateInfo {
                        current_version: current_version.to_string(),
                        error: Some(format!("Invalid proxy configuration: {}", e)),
                        checked_at: now_sec.to_string(),
                        ..Default::default()
                    };
                }
            }
        } else {
            self.client.clone()
        };

        let mut req = active_client
            .get(redirect_url)
            .header("User-Agent", format!("Lumen-Desktop/{}", current_version));

        if let Some(entry) = &cached_entry {
            req = req.header("If-None-Match", &entry.etag);
        }

        let resp = match req.send().await {
            Ok(r) => r,
            Err(_e) => {
                return UpdateInfo {
                    current_version: current_version.to_string(),
                    error: Some("Unable to reach GitHub. Please check your internet connection.".to_string()),
                    checked_at: now_sec.to_string(),
                    ..Default::default()
                };
            }
        };

        let status = resp.status();

        if status == reqwest::StatusCode::NOT_MODIFIED {
            if let Some(entry) = cached_entry {
                let mut info = entry.info;
                info.current_version = current_version.to_string();
                info.has_update = !info.latest_version.is_empty()
                    && is_version_newer(&info.latest_version, current_version);
                info.error = None;
                info.checked_at = now_sec.to_string();
                return info;
            }
            return UpdateInfo {
                current_version: current_version.to_string(),
                has_update: false,
                checked_at: now_sec.to_string(),
                ..Default::default()
            };
        }

        let response_etag = resp
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);

        if status == reqwest::StatusCode::FORBIDDEN || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            let msg = parse_rate_limit_message(&resp);
            return UpdateInfo {
                current_version: current_version.to_string(),
                error: Some(msg),
                checked_at: now_sec.to_string(),
                ..Default::default()
            };
        }

        if status.is_redirection() {
            if let Some(loc_header) = resp.headers().get("location") {
                if let Ok(loc) = loc_header.to_str() {
                    let resolved = url::Url::parse(redirect_url).and_then(|base| base.join(loc));
                    let Ok(resolved_url) = resolved else {
                        return UpdateInfo {
                            current_version: current_version.to_string(),
                            error: Some("Untrusted redirect location origin in update response".to_string()),
                            checked_at: now_sec.to_string(),
                            ..Default::default()
                        };
                    };

                    let is_safe_redirect = !enforce_trusted_origin
                        || is_trusted_github_lumen_url(&resolved_url);

                    if !is_safe_redirect {
                        return UpdateInfo {
                            current_version: current_version.to_string(),
                            error: Some("Untrusted redirect location origin in update response".to_string()),
                            checked_at: now_sec.to_string(),
                            ..Default::default()
                        };
                    }

                    let full_url = resolved_url.to_string();
                    if let Some(tag) = extract_tag_from_location(&full_url) {
                        let has_update = is_version_newer(&tag, current_version);
                        let info = UpdateInfo {
                            current_version: current_version.to_string(),
                            latest_version: tag,
                            has_update,
                            release_url: full_url,
                            checked_at: now_sec.to_string(),
                            ..Default::default()
                        };
                        self.store_cache_entry(redirect_url, response_etag.as_deref(), &info);
                        return info;
                    }
                }
            }
        }

        // Direct response fallback (e.g. for mock server tests)
        if status.is_success() {
            #[derive(Deserialize)]
            struct DirectRelease {
                tag_name: String,
                html_url: Option<String>,
            }
            if let Ok(body_bytes) = crate::net::read_response_bytes_bounded(resp, 512 * 1024).await {
                if let Ok(rel) = serde_json::from_slice::<DirectRelease>(&body_bytes) {
                    let has_update = is_version_newer(&rel.tag_name, current_version);
                    let safe_release_url = rel
                        .html_url
                        .filter(|url_str| {
                            if !enforce_trusted_origin {
                                return true;
                            }
                            url::Url::parse(url_str)
                                .map(|u| is_trusted_github_lumen_url(&u))
                                .unwrap_or(false)
                        })
                        .unwrap_or_else(|| redirect_url.to_string());
                    let info = UpdateInfo {
                        current_version: current_version.to_string(),
                        latest_version: rel.tag_name,
                        has_update,
                        release_url: safe_release_url,
                        checked_at: now_sec.to_string(),
                        ..Default::default()
                    };
                    self.store_cache_entry(redirect_url, response_etag.as_deref(), &info);
                    return info;
                }
            }
        }

        UpdateInfo {
            current_version: current_version.to_string(),
            error: Some("Could not parse release from GitHub redirect.".to_string()),
            checked_at: now_sec.to_string(),
            ..Default::default()
        }
    }

    fn store_cache_entry(&self, redirect_url: &str, etag: Option<&str>, info: &UpdateInfo) {
        if let Some(etag_val) = etag {
            if let Ok(mut c) = self.cache.write() {
                c.insert(
                    redirect_url.to_string(),
                    CacheEntry {
                        etag: etag_val.to_string(),
                        info: info.clone(),
                    },
                );
            }
        }
    }

    pub async fn fetch_release_notes(&self, tag: &str) -> Result<String, String> {
        self.fetch_release_notes_with_proxy(tag, None).await
    }

    pub async fn fetch_release_notes_with_proxy(
        &self,
        tag: &str,
        proxy: Option<&str>,
    ) -> Result<String, String> {
        let trimmed = tag.trim().trim_start_matches(['v', 'V']);
        if trimmed.is_empty() {
            return Err("Empty release tag".to_string());
        }
        let clean_tag = format!("v{}", trimmed);
        if !clean_tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
        {
            return Err("Invalid release tag characters".to_string());
        }
        let encoded_tag = encode_release_tag_path_segment(&clean_tag);

        let configured_proxy = self.resolve_proxy(proxy);
        let client = if !configured_proxy.trim().is_empty() {
            crate::net::create_http_client(Some(&configured_proxy))
                .map_err(|e| format!("Invalid proxy configuration: {}", e))?
        } else {
            self.client.clone()
        };

        let api_url = format!(
            "https://api.github.com/repos/Reiux/Lumen/releases/tags/{}",
            encoded_tag
        );
        let resp = client
            .get(&api_url)
            .header("User-Agent", "Lumen-Desktop")
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            .map_err(|e| crate::net::format_reqwest_error(&e))?;

        if !resp.status().is_success() {
            return Err(format!("GitHub API returned HTTP {}", resp.status()));
        }

        #[derive(Deserialize)]
        struct GitHubRelease {
            body: Option<String>,
        }
        let body_bytes = crate::net::read_response_bytes_bounded(resp, 512 * 1024)
            .await
            .map_err(|e| e.to_string())?;
        let parsed: GitHubRelease =
            serde_json::from_slice(&body_bytes).map_err(|e| e.to_string())?;
        Ok(parsed.body.unwrap_or_default().trim().to_string())
    }

    fn build_download_client(&self, proxy: Option<&str>, timeout: Duration) -> Result<reqwest::Client, String> {
        let configured_proxy = self.resolve_proxy(proxy);
        let mut builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(15))
            .timeout(timeout);
        if !configured_proxy.trim().is_empty() {
            crate::net::validate_proxy_url(&configured_proxy)?;
            let proxy_obj = reqwest::Proxy::all(configured_proxy.trim()).map_err(|e| e.to_string())?;
            builder = builder.proxy(proxy_obj);
        }
        builder.build().map_err(|e| e.to_string())
    }

    async fn get_with_trusted_redirects(
        client: &reqwest::Client,
        initial_url: &str,
        enforce_trusted_origin: bool,
        user_agent: &str,
    ) -> Result<reqwest::Response, String> {
        let initial_parsed = url::Url::parse(initial_url)
            .map_err(|e| format!("Invalid download URL: {}", e))?;
        if enforce_trusted_origin && !is_trusted_release_download_url(&initial_parsed) {
            return Err("Untrusted release download URL origin".to_string());
        }

        let mut current = initial_parsed.clone();
        for _hop in 0..=5 {
            let resp = client
                .get(current.as_str())
                .header("User-Agent", user_agent)
                .send()
                .await
                .map_err(|e| crate::net::format_reqwest_error(&e))?;

            if resp.status().is_redirection() {
                let loc = resp
                    .headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| "Redirect response missing Location header".to_string())?;
                let next_url = current
                    .join(loc)
                    .map_err(|e| format!("Invalid redirect Location URL: {}", e))?;

                let trusted = if enforce_trusted_origin {
                    is_trusted_release_download_url(&next_url)
                } else {
                    is_trusted_release_download_url(&next_url)
                        || (matches!(next_url.host_str(), Some("127.0.0.1" | "localhost"))
                            && next_url.port() == initial_parsed.port())
                };
                if !trusted {
                    return Err("Untrusted redirect URL origin during update download".to_string());
                }
                current = next_url;
                continue;
            }

            if !resp.status().is_success() {
                return Err(format!("Download failed with HTTP {}", resp.status()));
            }
            return Ok(resp);
        }

        Err("Too many redirects while downloading update".to_string())
    }

    pub async fn fetch_release_metadata(
        &self,
        tag: &str,
        proxy: Option<&str>,
    ) -> Result<UpdateReleaseMetadata, String> {
        let trimmed = tag.trim().trim_start_matches(['v', 'V']);
        if trimmed.is_empty() {
            return Err("Empty release tag".to_string());
        }
        let clean_tag = format!("v{}", trimmed);
        if clean_tag.contains("..")
            || !clean_tag
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
        {
            return Err("Invalid release tag characters".to_string());
        }
        let encoded_tag = encode_release_tag_path_segment(&clean_tag);
        let api_url = format!(
            "https://api.github.com/repos/Reiux/Lumen/releases/tags/{}",
            encoded_tag
        );
        self.fetch_release_metadata_inner(&api_url, &clean_tag, proxy, true)
            .await
    }

    async fn fetch_release_metadata_inner(
        &self,
        api_url: &str,
        tag: &str,
        proxy: Option<&str>,
        enforce_trusted_origin: bool,
    ) -> Result<UpdateReleaseMetadata, String> {
        let parsed_api = url::Url::parse(api_url)
            .map_err(|e| format!("Invalid GitHub API URL: {}", e))?;
        if enforce_trusted_origin && !is_trusted_github_api_url(&parsed_api) {
            return Err("Untrusted GitHub API origin".to_string());
        }

        let client = self.build_download_client(proxy, Duration::from_secs(20))?;
        let resp = client
            .get(parsed_api.as_str())
            .header("User-Agent", "Lumen-Desktop")
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            .map_err(|e| crate::net::format_reqwest_error(&e))?;

        if resp.status() == reqwest::StatusCode::FORBIDDEN
            || resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS
        {
            return Err(parse_rate_limit_message(&resp));
        }
        if !resp.status().is_success() {
            return Err(format!("GitHub API returned HTTP {}", resp.status()));
        }

        #[derive(Deserialize)]
        struct ApiReleaseResponse {
            #[serde(default)]
            tag_name: String,
            #[serde(default)]
            body: Option<String>,
            #[serde(default)]
            published_at: Option<String>,
            #[serde(default)]
            html_url: Option<String>,
            #[serde(default)]
            assets: Vec<GitHubReleaseAsset>,
        }

        let body_bytes = crate::net::read_response_bytes_bounded(resp, 512 * 1024)
            .await
            .map_err(|e| e.to_string())?;
        let rel: ApiReleaseResponse =
            serde_json::from_slice(&body_bytes).map_err(|e| format!("Invalid release JSON: {}", e))?;

        let resolved_tag = if rel.tag_name.trim().is_empty() {
            tag.to_string()
        } else {
            rel.tag_name.trim().to_string()
        };
        let release_notes = rel.body.unwrap_or_default().trim().to_string();
        let published_at = rel.published_at.unwrap_or_default();
        let fallback_release_url = format!(
            "https://github.com/Reiux/Lumen/releases/tag/{}",
            encode_release_tag_path_segment(&resolved_tag)
        );
        let release_url = rel
            .html_url
            .filter(|u| {
                !enforce_trusted_origin
                    || url::Url::parse(u)
                        .map(|p| is_trusted_github_lumen_url(&p))
                        .unwrap_or(false)
            })
            .unwrap_or(fallback_release_url);

        let is_appimage = std::env::var_os("APPIMAGE")
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        let prefer_deb = cfg!(target_os = "linux")
            && !is_appimage
            && std::env::current_exe()
                .ok()
                .map(|p| p.starts_with("/usr/"))
                .unwrap_or(false);

        let Some(selected) = select_platform_asset(
            &rel.assets,
            std::env::consts::OS,
            std::env::consts::ARCH,
            is_appimage,
            prefer_deb,
        ) else {
            return Ok(UpdateReleaseMetadata {
                tag: resolved_tag,
                release_notes,
                published_at,
                release_url,
                asset_name: None,
                asset_download_url: None,
                asset_size: 0,
                expected_sha256: None,
                checksum_available: false,
                unsupported_reason: Some(format!(
                    "No prebuilt update package is available for {} ({}). Please download manually from GitHub.",
                    std::env::consts::OS,
                    std::env::consts::ARCH
                )),
            });
        };

        validate_release_asset_filename(&selected.name)?;
        if enforce_trusted_origin {
            let dl_parsed = url::Url::parse(&selected.browser_download_url)
                .map_err(|e| format!("Invalid asset download URL: {}", e))?;
            if !is_trusted_release_download_url(&dl_parsed) {
                return Err("Untrusted release asset download URL".to_string());
            }
        }

        // Resolve SHA-256 in priority order:
        // 1. SHA256SUMS.txt or SHA256SUMS asset
        // 2. <asset_name>.sha256 asset
        // 3. GitHub API native asset.digest
        let mut expected_sha256: Option<String> = None;

        if let Some(sums_asset) = rel.assets.iter().find(|a| {
            let n = a.name.as_str();
            n.eq_ignore_ascii_case("SHA256SUMS.txt") || n.eq_ignore_ascii_case("SHA256SUMS")
        }) {
            if let Ok(resp) = Self::get_with_trusted_redirects(
                &client,
                &sums_asset.browser_download_url,
                enforce_trusted_origin,
                "Lumen-Desktop",
            )
            .await
            {
                if let Ok(bytes) = crate::net::read_response_bytes_bounded(resp, 256 * 1024).await {
                    let text = String::from_utf8_lossy(&bytes);
                    expected_sha256 = parse_sha256sums(&text, &selected.name);
                }
            }
        }

        if expected_sha256.is_none() {
            let sidecar_name = format!("{}.sha256", selected.name);
            if let Some(sidecar_asset) = rel.assets.iter().find(|a| a.name == sidecar_name) {
                if let Ok(resp) = Self::get_with_trusted_redirects(
                    &client,
                    &sidecar_asset.browser_download_url,
                    enforce_trusted_origin,
                    "Lumen-Desktop",
                )
                .await
                {
                    if let Ok(bytes) = crate::net::read_response_bytes_bounded(resp, 4 * 1024).await {
                        let text = String::from_utf8_lossy(&bytes);
                        expected_sha256 = parse_sha256sums(&text, &selected.name);
                    }
                }
            }
        }

        if expected_sha256.is_none() {
            expected_sha256 = selected.digest.as_deref().and_then(parse_github_digest);
        }

        let checksum_available = expected_sha256.is_some();
        let unsupported_reason = if checksum_available {
            None
        } else {
            Some("No SHA-256 checksum was published for this release. Please download manually from GitHub.".to_string())
        };

        Ok(UpdateReleaseMetadata {
            tag: resolved_tag,
            release_notes,
            published_at,
            release_url,
            asset_name: Some(selected.name.clone()),
            asset_download_url: Some(selected.browser_download_url.clone()),
            asset_size: selected.size,
            expected_sha256,
            checksum_available,
            unsupported_reason,
        })
    }

    pub async fn download_and_verify_update<F>(
        &self,
        meta: &UpdateReleaseMetadata,
        updates_dir: &Path,
        cancel: &AtomicBool,
        proxy: Option<&str>,
        enforce_trusted_origin: bool,
        mut on_progress: F,
    ) -> Result<VerifiedUpdateArtifact, String>
    where
        F: FnMut(UpdateDownloadProgress),
    {
        if cancel.load(Ordering::Relaxed) {
            return Err("Update download cancelled".to_string());
        }
        if !meta.checksum_available {
            return Err(meta
                .unsupported_reason
                .clone()
                .unwrap_or_else(|| "Missing SHA-256 checksum; refusing unverified update download".to_string()));
        }
        let expected_sha256 = meta
            .expected_sha256
            .as_deref()
            .map(str::trim)
            .filter(|h| is_valid_sha256_hex(h))
            .map(str::to_ascii_lowercase)
            .ok_or_else(|| "Missing or invalid expected SHA-256 checksum".to_string())?;
        let asset_name = meta
            .asset_name
            .as_deref()
            .ok_or_else(|| "Release metadata is missing an asset filename".to_string())?;
        validate_release_asset_filename(asset_name)?;
        let download_url = meta
            .asset_download_url
            .as_deref()
            .ok_or_else(|| "Release metadata is missing an asset download URL".to_string())?;

        let client = self.build_download_client(proxy, Duration::from_secs(300))?;
        let resp = Self::get_with_trusted_redirects(
            &client,
            download_url,
            enforce_trusted_origin,
            "Lumen-Desktop",
        )
        .await?;

        let content_len = resp.content_length().unwrap_or(0);
        if content_len > MAX_UPDATE_DOWNLOAD_BYTES {
            return Err(format!(
                "Update package size ({} bytes) exceeds maximum allowed limit ({} bytes)",
                content_len, MAX_UPDATE_DOWNLOAD_BYTES
            ));
        }
        let total_bytes = if content_len > 0 { content_len } else { meta.asset_size };

        crate::config::ensure_private_parent_dir(updates_dir).map_err(|e| e.to_string())?;

        struct TempPartGuard {
            path: PathBuf,
            armed: bool,
        }
        impl Drop for TempPartGuard {
            fn drop(&mut self) {
                if self.armed {
                    let _ = fs::remove_file(&self.path);
                }
            }
        }

        let seq = UPDATE_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let part_path = updates_dir.join(format!(".{}.part.{}.{}", asset_name, std::process::id(), seq));
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
            opts.custom_flags(libc::O_NOFOLLOW);
        }
        let mut part_file = opts
            .open(&part_path)
            .map_err(|e| format!("Failed to create temporary update file: {}", e))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = part_file.set_permissions(fs::Permissions::from_mode(0o600));
        }
        #[cfg(windows)]
        crate::config::restrict_file_permissions_windows(&part_path)
            .map_err(|e| format!("Failed to restrict temporary update file ACLs: {}", e))?;

        let mut guard = TempPartGuard {
            path: part_path.clone(),
            armed: true,
        };

        let mut hasher = Sha256::new();
        let mut downloaded_bytes: u64 = 0;
        let mut last_emit = Instant::now();
        let mut stream = resp.bytes_stream();

        on_progress(UpdateDownloadProgress {
            tag: meta.tag.clone(),
            asset_name: asset_name.to_string(),
            phase: "downloading".to_string(),
            downloaded_bytes: 0,
            total_bytes,
            percent: 0.0,
            message: Some("Downloading update...".to_string()),
        });

        while let Some(chunk_res) = stream.next().await {
            if cancel.load(Ordering::Relaxed) {
                drop(part_file);
                return Err("Update download cancelled".to_string());
            }
            let chunk = chunk_res.map_err(|e| crate::net::format_reqwest_error(&e))?;
            let next_len = downloaded_bytes.saturating_add(chunk.len() as u64);
            if next_len > MAX_UPDATE_DOWNLOAD_BYTES {
                drop(part_file);
                return Err(format!(
                    "Update download exceeded maximum allowed size ({} bytes)",
                    MAX_UPDATE_DOWNLOAD_BYTES
                ));
            }
            hasher.update(&chunk);
            part_file
                .write_all(&chunk)
                .map_err(|e| format!("Failed to write update file: {}", e))?;
            downloaded_bytes = next_len;

            if last_emit.elapsed() >= Duration::from_millis(80) {
                last_emit = Instant::now();
                let pct = if total_bytes > 0 {
                    ((downloaded_bytes as f64 / total_bytes as f64) * 100.0).min(100.0)
                } else {
                    0.0
                };
                on_progress(UpdateDownloadProgress {
                    tag: meta.tag.clone(),
                    asset_name: asset_name.to_string(),
                    phase: "downloading".to_string(),
                    downloaded_bytes,
                    total_bytes,
                    percent: pct,
                    message: None,
                });
            }
        }

        if cancel.load(Ordering::Relaxed) {
            drop(part_file);
            return Err("Update download cancelled".to_string());
        }

        on_progress(UpdateDownloadProgress {
            tag: meta.tag.clone(),
            asset_name: asset_name.to_string(),
            phase: "verifying".to_string(),
            downloaded_bytes,
            total_bytes: total_bytes.max(downloaded_bytes),
            percent: 100.0,
            message: Some("Verifying SHA-256 checksum...".to_string()),
        });

        part_file
            .flush()
            .and_then(|_| part_file.sync_all())
            .map_err(|e| format!("Failed to flush update file: {}", e))?;
        drop(part_file);

        let digest_bytes = hasher.finalize();
        let actual_hex = digest_bytes
            .iter()
            .map(|b| format!("{:02x}", b))
            .collect::<String>();

        if actual_hex != expected_sha256 {
            return Err(format!(
                "SHA-256 checksum mismatch for {} (expected {}, got {})",
                asset_name, expected_sha256, actual_hex
            ));
        }

        let final_path = updates_dir.join(asset_name);
        crate::config::atomic_rename_with_retry(&part_path, &final_path)
            .map_err(|e| format!("Failed to finalize verified update file: {}", e))?;
        guard.armed = false;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&final_path, fs::Permissions::from_mode(0o600));
        }
        #[cfg(windows)]
        if let Err(e) = crate::config::restrict_file_permissions_windows(&final_path) {
            let _ = fs::remove_file(&final_path);
            return Err(format!("Failed to restrict verified update file ACLs: {}", e));
        }

        on_progress(UpdateDownloadProgress {
            tag: meta.tag.clone(),
            asset_name: asset_name.to_string(),
            phase: "verified".to_string(),
            downloaded_bytes,
            total_bytes: total_bytes.max(downloaded_bytes),
            percent: 100.0,
            message: Some("Checksum verified.".to_string()),
        });

        Ok(VerifiedUpdateArtifact {
            tag: meta.tag.clone(),
            asset_name: asset_name.to_string(),
            file_path: final_path,
            sha256: actual_hex,
            bytes_downloaded: downloaded_bytes,
        })
    }
}

fn verify_file_handle_sha256(file: &mut fs::File, expected_hex: &str) -> Result<String, String> {
    use std::io::{Seek, SeekFrom};
    let expected = expected_hex.trim().to_ascii_lowercase();
    if !is_valid_sha256_hex(&expected) {
        return Err("Invalid expected SHA-256 hex digest".to_string());
    }
    let fd_meta = file
        .metadata()
        .map_err(|e| format!("Cannot inspect opened update file: {}", e))?;
    if !fd_meta.is_file() {
        return Err("Update artifact is not a regular file".to_string());
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|e| format!("Failed to rewind downloaded update file: {}", e))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("Failed to read downloaded update file: {}", e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let actual_hex = hasher
        .finalize()
        .iter()
        .map(|b| format!("{:02x}", b))
        .collect::<String>();
    if actual_hex != expected {
        return Err(format!(
            "SHA-256 verification failed before install (expected {}, got {})",
            expected, actual_hex
        ));
    }
    Ok(actual_hex)
}

pub fn verify_file_sha256(path: &Path, expected_hex: &str) -> Result<String, String> {
    let expected = expected_hex.trim().to_ascii_lowercase();
    if !is_valid_sha256_hex(&expected) {
        return Err("Invalid expected SHA-256 hex digest".to_string());
    }
    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("Cannot inspect downloaded update file: {}", e))?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err("Update artifact path is a symlink or not a regular file".to_string());
    }
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = opts
        .open(path)
        .map_err(|e| format!("Cannot open downloaded update file: {}", e))?;
    verify_file_handle_sha256(&mut file, &expected)
}

#[cfg(target_os = "linux")]
fn reveal_folder_xdg(dir: &Path) {
    use std::process::{Command, Stdio};
    let _ = Command::new("xdg-open")
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

pub fn apply_verified_update(artifact: &VerifiedUpdateArtifact) -> Result<UpdateApplyOutcome, String> {
    validate_release_asset_filename(&artifact.asset_name)?;
    if artifact.file_path.file_name() != Some(std::ffi::OsStr::new(&artifact.asset_name)) {
        return Err("Update artifact file path does not match asset filename".to_string());
    }
    verify_file_sha256(&artifact.file_path, &artifact.sha256)?;

    #[cfg(not(windows))]
    let target_str = artifact.file_path.to_string_lossy().to_string();

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use std::process::{Command, Stdio};
        const FILE_SHARE_READ: u32 = 0x0000_0001;

        let is_exe = artifact
            .file_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("exe"))
            .unwrap_or(false);
        if !is_exe {
            return Err("Refusing to execute non-.exe update artifact on Windows".to_string());
        }

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let rand_suffix: u64 = rand::random();
        let stage_dir = std::env::temp_dir().join(format!(
            "lumen-update-{}-{}-{:016x}",
            std::process::id(),
            nanos,
            rand_suffix
        ));
        fs::create_dir(&stage_dir)
            .map_err(|e| format!("Failed to create private update staging directory: {}", e))?;
        if let Err(e) = crate::config::restrict_file_permissions_windows(&stage_dir) {
            let _ = fs::remove_dir_all(&stage_dir);
            return Err(format!(
                "Failed to restrict private update staging directory ACLs: {}",
                e
            ));
        }

        let staged_exe = stage_dir.join(&artifact.asset_name);
        let stage_res = (|| -> Result<(), String> {
            let src_meta = fs::symlink_metadata(&artifact.file_path)
                .map_err(|e| format!("Cannot inspect update artifact: {}", e))?;
            if !src_meta.is_file() || src_meta.file_type().is_symlink() {
                return Err("Update artifact is a symlink or not a regular file".to_string());
            }
            let mut src = fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(&artifact.file_path)
                .map_err(|e| format!("Failed to open update artifact: {}", e))?;
            let mut dst = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .share_mode(0)
                .open(&staged_exe)
                .map_err(|e| format!("Failed to create staged update installer: {}", e))?;
            std::io::copy(&mut src, &mut dst)
                .map_err(|e| format!("Failed to stage update installer: {}", e))?;
            dst.sync_all()
                .map_err(|e| format!("Failed to flush staged update installer: {}", e))?;
            verify_file_handle_sha256(&mut dst, &artifact.sha256)?;
            drop(dst);
            crate::config::restrict_file_permissions_windows(&staged_exe)
                .map_err(|e| format!("Failed to restrict staged installer ACLs: {}", e))?;
            Ok(())
        })();
        if let Err(e) = stage_res {
            let _ = fs::remove_dir_all(&stage_dir);
            return Err(e);
        }

        if let Err(e) = Command::new(&staged_exe)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            let _ = fs::remove_dir_all(&stage_dir);
            return Err(format!("Failed to launch update installer: {}", e));
        }
        Ok(UpdateApplyOutcome {
            action: "installer_launched".to_string(),
            should_exit: true,
            message: "Installer launched. Lumen will now close to complete the update.".to_string(),
            target_path: staged_exe.to_string_lossy().to_string(),
        })
    }

    #[cfg(target_os = "macos")]
    {
        use std::process::{Command, Stdio};
        let is_dmg = artifact
            .file_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("dmg"))
            .unwrap_or(false);
        if !is_dmg {
            return Err("Refusing to open non-.dmg update artifact on macOS".to_string());
        }
        Command::new("open")
            .arg(&artifact.file_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Failed to open update package: {}", e))?;
        Ok(UpdateApplyOutcome {
            action: "opened_package".to_string(),
            should_exit: false,
            message: "Opened the disk image. Drag Lumen.app to Applications to finish updating.".to_string(),
            target_path: target_str,
        })
    }

    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        use std::process::{Command, Stdio};

        let ext_lower = artifact
            .file_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        let lower_name = artifact.asset_name.to_ascii_lowercase();
        if ext_lower == "appimage" && lower_name.ends_with(".appimage") {
            if let Some(appimage_env) = std::env::var_os("APPIMAGE").filter(|v| !v.is_empty()) {
                let appimage_path = PathBuf::from(&appimage_env);
                if appimage_path.is_absolute() {
                    if let Ok(meta) = fs::symlink_metadata(&appimage_path) {
                        if meta.is_file() && !meta.file_type().is_symlink() {
                            if let Some(parent_dir) = appimage_path.parent() {
                                let current_uid = unsafe { libc::geteuid() };
                                let parent_safe = fs::symlink_metadata(parent_dir)
                                    .map(|pm| {
                                        use std::os::unix::fs::MetadataExt;
                                        !pm.file_type().is_symlink()
                                            && pm.is_dir()
                                            && (pm.uid() == current_uid || pm.uid() == 0)
                                            && (pm.permissions().mode() & 0o022 == 0)
                                    })
                                    .unwrap_or(false);
                                if parent_safe {
                                    let nanos = SystemTime::now()
                                        .duration_since(UNIX_EPOCH)
                                        .unwrap_or_default()
                                        .as_nanos();
                                    let rand_suffix: u64 = rand::random();
                                    let staged_path = parent_dir.join(format!(
                                        ".lumen-update.{}.{}.{:016x}.AppImage",
                                        std::process::id(),
                                        nanos,
                                        rand_suffix
                                    ));
                                    let copy_res = (|| -> Result<(), String> {
                                        use std::os::unix::fs::OpenOptionsExt;
                                        let mut src_opts = fs::OpenOptions::new();
                                        src_opts.read(true).custom_flags(libc::O_NOFOLLOW);
                                        let mut src = src_opts
                                            .open(&artifact.file_path)
                                            .map_err(|e| e.to_string())?;
                                        if !src.metadata().map_err(|e| e.to_string())?.is_file() {
                                            return Err(
                                                "Update artifact is not a regular file".to_string()
                                            );
                                        }
                                        let mut opts = fs::OpenOptions::new();
                                        opts.read(true)
                                            .write(true)
                                            .create_new(true)
                                            .mode(0o700)
                                            .custom_flags(libc::O_NOFOLLOW);
                                        let mut dst =
                                            opts.open(&staged_path).map_err(|e| e.to_string())?;
                                        std::io::copy(&mut src, &mut dst)
                                            .map_err(|e| e.to_string())?;
                                        dst.sync_all().map_err(|e| e.to_string())?;
                                        dst.set_permissions(fs::Permissions::from_mode(0o700))
                                            .map_err(|e| e.to_string())?;
                                        verify_file_handle_sha256(&mut dst, &artifact.sha256)?;
                                        drop(dst);
                                        fs::rename(&staged_path, &appimage_path)
                                            .map_err(|e| e.to_string())?;
                                        Ok(())
                                    })();

                                    match copy_res {
                                        Ok(()) => {
                                            Command::new(&appimage_path)
                                                .stdin(Stdio::null())
                                                .stdout(Stdio::null())
                                                .stderr(Stdio::null())
                                                .spawn()
                                                .map_err(|e| {
                                                    format!(
                                                        "Updated AppImage, but failed to relaunch: {}",
                                                        e
                                                    )
                                                })?;
                                            return Ok(UpdateApplyOutcome {
                                                action: "restarting".to_string(),
                                                should_exit: true,
                                                message: "Update applied. Restarting Lumen...".to_string(),
                                                target_path: appimage_path.to_string_lossy().to_string(),
                                            });
                                        }
                                        Err(_) => {
                                            let _ = fs::remove_file(&staged_path);
                                            // Fall through cleanly to reveal folder
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if let Some(parent) = artifact.file_path.parent() {
                reveal_folder_xdg(parent);
            }
            return Ok(UpdateApplyOutcome {
                action: "revealed_in_folder".to_string(),
                should_exit: false,
                message: "Verified AppImage downloaded. Replace your current AppImage with the downloaded file.".to_string(),
                target_path: target_str,
            });
        }

        if ext_lower == "deb" && lower_name.ends_with(".deb") {
            let opened = Command::new("xdg-open")
                .arg(&artifact.file_path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .is_ok();
            if !opened {
                if let Some(parent) = artifact.file_path.parent() {
                    reveal_folder_xdg(parent);
                }
            }
            return Ok(UpdateApplyOutcome {
                action: "opened_package".to_string(),
                should_exit: false,
                message: "Opened the verified .deb package in your software installer.".to_string(),
                target_path: target_str,
            });
        }

        if let Some(parent) = artifact.file_path.parent() {
            reveal_folder_xdg(parent);
        }
        Ok(UpdateApplyOutcome {
            action: "revealed_in_folder".to_string(),
            should_exit: false,
            message: "Verified update package downloaded.".to_string(),
            target_path: target_str,
        })
    }

    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        Ok(UpdateApplyOutcome {
            action: "revealed_in_folder".to_string(),
            should_exit: false,
            message: "Verified update package downloaded.".to_string(),
            target_path: target_str,
        })
    }
}

pub fn extract_tag_from_location(loc: &str) -> Option<String> {
    let idx = loc.find("/tag/")?;
    let mut tag = &loc[idx + "/tag/".len()..];
    if let Some(end) = tag.find(['?', '#']) {
        tag = &tag[..end];
    }
    let trimmed = tag.trim_matches('/');
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn parse_semver_parts(raw: &str) -> (Vec<u64>, Option<String>) {
    let s = raw.trim().trim_start_matches(['v', 'V']);
    let without_build = s.split('+').next().unwrap_or("");
    let (core_str, pre_str) = match without_build.split_once('-') {
        Some((core, pre)) => (core, (!pre.trim().is_empty()).then(|| pre.trim().to_string())),
        None => (without_build, None),
    };
    let mut core: Vec<u64> = core_str
        .split('.')
        .map(|part| part.parse::<u64>().unwrap_or(0))
        .collect();
    while core.len() < 3 {
        core.push(0);
    }
    (core, pre_str)
}

fn compare_prerelease(latest_pre: &str, current_pre: &str) -> std::cmp::Ordering {
    let mut l_parts = latest_pre.split('.');
    let mut c_parts = current_pre.split('.');
    loop {
        match (l_parts.next(), c_parts.next()) {
            (Some(l), Some(c)) => {
                let ord = match (l.parse::<u64>(), c.parse::<u64>()) {
                    (Ok(ln), Ok(cn)) => ln.cmp(&cn),
                    (Ok(_), Err(_)) => std::cmp::Ordering::Less,
                    (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
                    (Err(_), Err(_)) => l.cmp(c),
                };
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (None, None) => return std::cmp::Ordering::Equal,
        }
    }
}

pub fn is_version_newer(latest: &str, current: &str) -> bool {
    let (mut latest_core, latest_pre) = parse_semver_parts(latest);
    let (mut current_core, current_pre) = parse_semver_parts(current);
    let max_len = latest_core.len().max(current_core.len());
    latest_core.resize(max_len, 0);
    current_core.resize(max_len, 0);
    if latest_core != current_core {
        return latest_core > current_core;
    }
    match (latest_pre, current_pre) {
        (None, Some(_)) => true,
        (Some(_), None) => false,
        (Some(lp), Some(cp)) => compare_prerelease(&lp, &cp) == std::cmp::Ordering::Greater,
        (None, None) => false,
    }
}

fn parse_rate_limit_message(resp: &reqwest::Response) -> String {
    if let Some(reset) = resp.headers().get("X-RateLimit-Reset").and_then(|v| v.to_str().ok()) {
        if let Ok(epoch) = reset.parse::<i64>() {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
            let diff = epoch.saturating_sub(now);
            let mins = std::cmp::max(1, diff.saturating_add(59) / 60);
            return format!("GitHub is limiting requests right now. Try again in {} minutes.", mins);
        }
    }
    if let Some(retry) = resp.headers().get("Retry-After").and_then(|v| v.to_str().ok()) {
        if let Ok(secs) = retry.parse::<i64>() {
            let mins = std::cmp::max(1, secs.saturating_add(59) / 60);
            return format!("GitHub is limiting requests right now. Try again in {} minutes.", mins);
        }
    }
    "GitHub is limiting requests right now. Try again in 60 minutes.".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_tag_from_location() {
        assert_eq!(
            extract_tag_from_location("https://github.com/Reiux/Lumen/releases/tag/v1.2.0"),
            Some("v1.2.0".to_string())
        );
        assert_eq!(
            extract_tag_from_location("/Reiux/Lumen/releases/tag/v0.11.0?query=1"),
            Some("v0.11.0".to_string())
        );
    }

    #[test]
    fn test_is_version_newer() {
        assert!(is_version_newer("v1.1.0", "v1.0.0"));
        assert!(is_version_newer("v2.0.0", "v1.9.9"));
        assert!(!is_version_newer("v1.0.0", "v1.0.0"));
        assert!(!is_version_newer("v0.9.0", "v1.0.0"));
        assert!(!is_version_newer("v2.1.0-beta.1", "2.1.0"));
        assert!(is_version_newer("v2.1.0", "2.1.0-beta.1"));
        assert!(is_version_newer("v2.1.1-rc.1", "2.1.0"));
    }

    #[tokio::test]
    async fn test_etag_304_preserves_cached_update_info() {
        use wiremock::matchers::{header, method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/Reiux/Lumen/releases/latest"))
            .and(header("If-None-Match", "\"v2-etag\""))
            .respond_with(ResponseTemplate::new(304))
            .expect(2)
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/Reiux/Lumen/releases/latest"))
            .respond_with(
                ResponseTemplate::new(302)
                    .insert_header("ETag", "\"v2-etag\"")
                    .insert_header(
                        "Location",
                        "https://github.com/Reiux/Lumen/releases/tag/v2.5.0",
                    ),
            )
            .up_to_n_times(1)
            .mount(&server)
            .await;

        let checker = UpdateChecker::new();
        let url = format!("{}/Reiux/Lumen/releases/latest", server.uri());

        let first = checker
            .check_for_updates_inner(&url, "2.0.0", true, 0, false, None)
            .await;
        assert!(first.has_update);
        assert_eq!(first.latest_version, "v2.5.0");

        let second = checker
            .check_for_updates_inner(&url, "2.0.0", true, 0, false, None)
            .await;
        assert!(second.has_update);
        assert_eq!(second.latest_version, "v2.5.0");
        assert_eq!(
            second.release_url,
            "https://github.com/Reiux/Lumen/releases/tag/v2.5.0"
        );

        let third = checker
            .check_for_updates_inner(&url, "2.5.0", true, 0, false, None)
            .await;
        assert!(!third.has_update);
    }

    #[test]
    fn test_trusted_url_and_filename_allowlist() {
        assert!(is_trusted_github_api_url(
            &url::Url::parse("https://api.github.com/repos/Reiux/Lumen/releases/tags/v2.1.1").unwrap()
        ));
        assert!(!is_trusted_github_api_url(
            &url::Url::parse("https://api.github.com/repos/evil/Lumen/releases/tags/v2.1.1").unwrap()
        ));
        assert!(!is_trusted_github_api_url(
            &url::Url::parse("http://api.github.com/repos/Reiux/Lumen/releases/tags/v2.1.1").unwrap()
        ));

        assert!(is_trusted_release_download_url(
            &url::Url::parse("https://github.com/Reiux/Lumen/releases/download/v2.1.1/lumen_2.1.1_windows_x64-setup.exe").unwrap()
        ));
        assert!(is_trusted_release_download_url(
            &url::Url::parse("https://objects.githubusercontent.com/github-production-release-asset-2e65be/abc").unwrap()
        ));
        assert!(is_trusted_release_download_url(
            &url::Url::parse("https://release-assets.githubusercontent.com/github-production-release-asset/123").unwrap()
        ));
        assert!(is_trusted_release_download_url(
            &url::Url::parse("https://github-releases.githubusercontent.com/123/456").unwrap()
        ));

        // Reject HTTP, arbitrary hosts, userinfo, non-Lumen GitHub repos, raw.githubusercontent.com
        assert!(!is_trusted_release_download_url(
            &url::Url::parse("http://github.com/Reiux/Lumen/releases/download/v2.1.1/a.exe").unwrap()
        ));
        assert!(!is_trusted_release_download_url(
            &url::Url::parse("https://evil.example.com/lumen.exe").unwrap()
        ));
        assert!(!is_trusted_release_download_url(
            &url::Url::parse("https://user:pass@objects.githubusercontent.com/a").unwrap()
        ));
        assert!(!is_trusted_release_download_url(
            &url::Url::parse("https://github.com/OtherOrg/Lumen/releases/download/v2.1.1/a.exe").unwrap()
        ));
        assert!(!is_trusted_release_download_url(
            &url::Url::parse("https://raw.githubusercontent.com/Reiux/Lumen/main/a.exe").unwrap()
        ));

        // Filename traversal validation
        assert!(validate_release_asset_filename("lumen_2.1.1_linux_x64.AppImage").is_ok());
        assert!(validate_release_asset_filename("").is_err());
        assert!(validate_release_asset_filename("../evil.exe").is_err());
        assert!(validate_release_asset_filename("dir/evil.exe").is_err());
        assert!(validate_release_asset_filename("dir\\evil.exe").is_err());
        assert!(validate_release_asset_filename(".hidden").is_err());
        assert!(validate_release_asset_filename("bad\0name.exe").is_err());
    }

    #[test]
    fn test_select_platform_asset() {
        let mk = |name: &str| GitHubReleaseAsset {
            name: name.to_string(),
            browser_download_url: format!("https://github.com/Reiux/Lumen/releases/download/v2.1.1/{}", name),
            size: 1000,
            digest: None,
        };
        let assets = vec![
            mk("SHA256SUMS.txt"),
            mk("lumen-cli_2.1.1_windows_x64.exe"),
            mk("lumen-cli_2.1.1_windows_arm64.exe"),
            mk("lumen-cli_2.1.1_linux_x64"),
            mk("lumen-cli_2.1.1_macos_universal"),
            mk("lumen_2.1.1_windows_x64.exe"),
            mk("lumen_2.1.1_windows_x64-setup.exe"),
            mk("lumen_2.1.1_windows_arm64-setup.exe"),
            mk("lumen_2.1.1_macos_universal.dmg"),
            mk("lumen_2.1.1_macos_universal.zip"),
            mk("lumen_2.1.1_linux_x64.AppImage"),
            mk("lumen_2.1.1_linux_x64.deb"),
            mk("lumen_2.1.1_linux_arm64.AppImage"),
            mk("lumen_2.1.1_linux_arm64.deb"),
        ];

        assert_eq!(
            select_platform_asset(&assets, "windows", "x86_64", false, false).map(|a| a.name.as_str()),
            Some("lumen_2.1.1_windows_x64-setup.exe")
        );
        assert_eq!(
            select_platform_asset(&assets, "windows", "aarch64", false, false).map(|a| a.name.as_str()),
            Some("lumen_2.1.1_windows_arm64-setup.exe")
        );
        assert_eq!(
            select_platform_asset(&assets, "macos", "aarch64", false, false).map(|a| a.name.as_str()),
            Some("lumen_2.1.1_macos_universal.dmg")
        );
        assert_eq!(
            select_platform_asset(&assets, "linux", "x86_64", true, false).map(|a| a.name.as_str()),
            Some("lumen_2.1.1_linux_x64.AppImage")
        );
        assert_eq!(
            select_platform_asset(&assets, "linux", "x86_64", false, true).map(|a| a.name.as_str()),
            Some("lumen_2.1.1_linux_x64.deb")
        );
        assert_eq!(
            select_platform_asset(&assets, "linux", "aarch64", false, false).map(|a| a.name.as_str()),
            Some("lumen_2.1.1_linux_arm64.AppImage")
        );
        assert_eq!(
            select_platform_asset(&assets, "linux", "aarch64", false, true).map(|a| a.name.as_str()),
            Some("lumen_2.1.1_linux_arm64.deb")
        );
    }

    #[test]
    fn test_parse_sha256sums_formats_and_validation() {
        let h1 = "A".repeat(64);
        let h2 = "0123456789abcdef".repeat(4);
        let h3 = "fedcba9876543210".repeat(4);

        let sums = format!(
            "# comment\n{h1}  lumen_2.1.1_windows_x64-setup.exe\n{h2} *lumen_2.1.1_linux_x64.AppImage\n{h3} ./lumen_2.1.1_macos_universal.dmg\nnot_hex_at_all  bad.bin\n"
        );
        assert_eq!(
            parse_sha256sums(&sums, "lumen_2.1.1_windows_x64-setup.exe"),
            Some("a".repeat(64))
        );
        assert_eq!(
            parse_sha256sums(&sums, "lumen_2.1.1_linux_x64.AppImage"),
            Some(h2.clone())
        );
        assert_eq!(
            parse_sha256sums(&sums, "lumen_2.1.1_macos_universal.dmg"),
            Some(h3)
        );
        assert_eq!(parse_sha256sums(&sums, "bad.bin"), None);
        assert_eq!(parse_sha256sums(&sums, "missing.exe"), None);

        // Single hash .sha256 file
        assert_eq!(
            parse_sha256sums(&format!("  {}  \n", h2.to_uppercase()), "anything.AppImage"),
            Some(h2.clone())
        );
        assert_eq!(parse_sha256sums("short_invalid_hex\n", "anything.AppImage"), None);

        // GitHub digest helper
        assert_eq!(parse_github_digest(&format!("sha256:{}", h2.to_uppercase())), Some(h2));
        assert_eq!(parse_github_digest("md5:1234"), None);
    }

    fn sha256_hex(data: &[u8]) -> String {
        let mut h = Sha256::new();
        h.update(data);
        h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
    }

    #[tokio::test]
    async fn test_download_and_verify_update_happy_path() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        let payload = b"verified-installer-binary-payload-bytes-123456";
        let expected_hash = sha256_hex(payload);

        Mock::given(method("GET"))
            .and(path("/download/lumen_2.2.0_linux_x64.AppImage"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(payload.as_slice()))
            .mount(&server)
            .await;

        let dir = tempfile::tempdir().unwrap();
        let updates_dir = dir.path().join("updates");
        let checker = UpdateChecker::new();
        let meta = UpdateReleaseMetadata {
            tag: "v2.2.0".to_string(),
            release_notes: "Notes".to_string(),
            published_at: "2026-12-01T00:00:00Z".to_string(),
            release_url: "https://github.com/Reiux/Lumen/releases/tag/v2.2.0".to_string(),
            asset_name: Some("lumen_2.2.0_linux_x64.AppImage".to_string()),
            asset_download_url: Some(format!("{}/download/lumen_2.2.0_linux_x64.AppImage", server.uri())),
            asset_size: payload.len() as u64,
            expected_sha256: Some(expected_hash.clone()),
            checksum_available: true,
            unsupported_reason: None,
        };

        let cancel = AtomicBool::new(false);
        let mut phases = Vec::new();
        let artifact = checker
            .download_and_verify_update(&meta, &updates_dir, &cancel, None, false, |p| {
                phases.push(p.phase);
            })
            .await
            .unwrap();

        assert_eq!(artifact.sha256, expected_hash);
        assert_eq!(artifact.bytes_downloaded, payload.len() as u64);
        assert!(artifact.file_path.exists());
        assert_eq!(verify_file_sha256(&artifact.file_path, &expected_hash).unwrap(), expected_hash);
        assert!(phases.contains(&"downloading".to_string()));
        assert!(phases.contains(&"verifying".to_string()));
        assert!(phases.contains(&"verified".to_string()));
        // No leftover .part files
        let entries: Vec<_> = fs::read_dir(&updates_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(entries, vec!["lumen_2.2.0_linux_x64.AppImage".to_string()]);
    }

    #[tokio::test]
    async fn test_download_and_verify_update_checksum_mismatch_deletes_part() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        let payload = b"corrupted-or-tampered-bytes";
        let wrong_hash = "0".repeat(64);

        Mock::given(method("GET"))
            .and(path("/download/lumen_2.2.0.exe"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(payload.as_slice()))
            .mount(&server)
            .await;

        let dir = tempfile::tempdir().unwrap();
        let updates_dir = dir.path().join("updates");
        let checker = UpdateChecker::new();
        let meta = UpdateReleaseMetadata {
            tag: "v2.2.0".to_string(),
            release_notes: String::new(),
            published_at: String::new(),
            release_url: String::new(),
            asset_name: Some("lumen_2.2.0.exe".to_string()),
            asset_download_url: Some(format!("{}/download/lumen_2.2.0.exe", server.uri())),
            asset_size: payload.len() as u64,
            expected_sha256: Some(wrong_hash),
            checksum_available: true,
            unsupported_reason: None,
        };

        let cancel = AtomicBool::new(false);
        let err = checker
            .download_and_verify_update(&meta, &updates_dir, &cancel, None, false, |_| {})
            .await
            .unwrap_err();
        assert!(err.contains("SHA-256 checksum mismatch"));
        assert!(!updates_dir.join("lumen_2.2.0.exe").exists());
        let leftover: Vec<_> = fs::read_dir(&updates_dir).unwrap().collect();
        assert!(leftover.is_empty(), "temp .part file must be deleted on mismatch");
    }

    #[tokio::test]
    async fn test_download_and_verify_update_refuses_missing_checksum() {
        let dir = tempfile::tempdir().unwrap();
        let checker = UpdateChecker::new();
        let meta = UpdateReleaseMetadata {
            tag: "v2.2.0".to_string(),
            release_notes: String::new(),
            published_at: String::new(),
            release_url: String::new(),
            asset_name: Some("lumen_2.2.0.exe".to_string()),
            asset_download_url: Some("https://github.com/Reiux/Lumen/releases/download/v2.2.0/lumen_2.2.0.exe".to_string()),
            asset_size: 100,
            expected_sha256: None,
            checksum_available: false,
            unsupported_reason: Some("No SHA-256 checksum published".to_string()),
        };

        let cancel = AtomicBool::new(false);
        let err = checker
            .download_and_verify_update(&meta, dir.path(), &cancel, None, true, |_| {})
            .await
            .unwrap_err();
        assert!(err.contains("No SHA-256 checksum"));
    }

    #[tokio::test]
    async fn test_download_and_verify_update_cancellation_deletes_part() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        let payload = vec![b'A'; 1024 * 64];
        let expected_hash = sha256_hex(&payload);

        Mock::given(method("GET"))
            .and(path("/download/lumen_2.2.0.dmg"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(payload.clone()))
            .mount(&server)
            .await;

        let dir = tempfile::tempdir().unwrap();
        let updates_dir = dir.path().join("updates");
        let checker = UpdateChecker::new();
        let meta = UpdateReleaseMetadata {
            tag: "v2.2.0".to_string(),
            release_notes: String::new(),
            published_at: String::new(),
            release_url: String::new(),
            asset_name: Some("lumen_2.2.0.dmg".to_string()),
            asset_download_url: Some(format!("{}/download/lumen_2.2.0.dmg", server.uri())),
            asset_size: payload.len() as u64,
            expected_sha256: Some(expected_hash),
            checksum_available: true,
            unsupported_reason: None,
        };

        let cancel = AtomicBool::new(false);
        let err = checker
            .download_and_verify_update(&meta, &updates_dir, &cancel, None, false, |p| {
                if p.phase == "downloading" {
                    cancel.store(true, Ordering::SeqCst);
                }
            })
            .await
            .unwrap_err();
        assert!(err.contains("cancelled"));
        let leftover: Vec<_> = fs::read_dir(&updates_dir).unwrap().collect();
        assert!(leftover.is_empty(), "temp .part file must be deleted on cancel");
    }

    #[tokio::test]
    async fn test_download_and_verify_update_rejects_untrusted_redirect() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/download/lumen_2.2.0.exe"))
            .respond_with(
                ResponseTemplate::new(302)
                    .insert_header("Location", "https://evil.example.com/payload.exe"),
            )
            .mount(&server)
            .await;

        let dir = tempfile::tempdir().unwrap();
        let checker = UpdateChecker::new();
        let meta = UpdateReleaseMetadata {
            tag: "v2.2.0".to_string(),
            release_notes: String::new(),
            published_at: String::new(),
            release_url: String::new(),
            asset_name: Some("lumen_2.2.0.exe".to_string()),
            asset_download_url: Some(format!("{}/download/lumen_2.2.0.exe", server.uri())),
            asset_size: 100,
            expected_sha256: Some("a".repeat(64)),
            checksum_available: true,
            unsupported_reason: None,
        };

        let cancel = AtomicBool::new(false);
        let err = checker
            .download_and_verify_update(&meta, dir.path(), &cancel, None, false, |_| {})
            .await
            .unwrap_err();
        assert!(err.contains("Untrusted redirect"));
    }

    #[tokio::test]
    async fn test_fetch_release_metadata_resolves_sha256_and_digest_fallback() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        let expected_hash = "b".repeat(64);
        let asset_name = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("windows", "x86_64") => "lumen_2.2.0_windows_x64-setup.exe",
            ("windows", "aarch64") => "lumen_2.2.0_windows_arm64-setup.exe",
            ("macos", _) => "lumen_2.2.0_macos_universal.dmg",
            ("linux", "aarch64") => "lumen_2.2.0_linux_arm64.AppImage",
            _ => "lumen_2.2.0_linux_x64.AppImage",
        };

        Mock::given(method("GET"))
            .and(path("/assets/SHA256SUMS.txt"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_string(format!("{}  {}\n", expected_hash, asset_name)),
            )
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/repos/Reiux/Lumen/releases/tags/v2.2.0"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "tag_name": "v2.2.0",
                "body": "Release notes here",
                "published_at": "2026-12-01T00:00:00Z",
                "html_url": "https://github.com/Reiux/Lumen/releases/tag/v2.2.0",
                "assets": [
                    {
                        "name": asset_name,
                        "browser_download_url": format!("{}/assets/{}", server.uri(), asset_name),
                        "size": 12345
                    },
                    {
                        "name": "SHA256SUMS.txt",
                        "browser_download_url": format!("{}/assets/SHA256SUMS.txt", server.uri()),
                        "size": 120
                    }
                ]
            })))
            .mount(&server)
            .await;

        let checker = UpdateChecker::new();
        let meta = checker
            .fetch_release_metadata_inner(
                &format!("{}/repos/Reiux/Lumen/releases/tags/v2.2.0", server.uri()),
                "v2.2.0",
                None,
                false,
            )
            .await
            .unwrap();
        assert!(meta.checksum_available);
        assert_eq!(meta.expected_sha256.as_deref(), Some(expected_hash.as_str()));
        assert_eq!(meta.asset_name.as_deref(), Some(asset_name));
        assert_eq!(meta.release_notes, "Release notes here");
    }

    #[test]
    fn test_apply_verified_update_rejects_mismatched_filename_and_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("actual_name.AppImage");
        let payload = b"update-binary";
        fs::write(&file_path, payload).unwrap();
        let hash = sha256_hex(payload);

        let mismatched = VerifiedUpdateArtifact {
            tag: "v2.2.0".to_string(),
            asset_name: "different_name.AppImage".to_string(),
            file_path: file_path.clone(),
            sha256: hash.clone(),
            bytes_downloaded: payload.len() as u64,
        };
        let err = apply_verified_update(&mismatched).unwrap_err();
        assert!(err.contains("does not match asset filename"));

        #[cfg(unix)]
        {
            let link_path = dir.path().join("link.AppImage");
            std::os::unix::fs::symlink(&file_path, &link_path).unwrap();
            let sym_err = verify_file_sha256(&link_path, &hash).unwrap_err();
            assert!(sym_err.contains("symlink"));
        }
    }
}
