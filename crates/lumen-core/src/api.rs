use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use prost::Message;
use thiserror::Error;

use crate::album::{AlbumApi, AlbumError, RemoteAlbum, RemoteAlbumsResult};
use crate::auth::{TokenManager, GOOGLE_PHOTOS_PACKAGE};
use crate::net::{create_http_client, format_reqwest_error, GlobalRateLimiter};
use crate::proto::lumen::*;

pub const DEFAULT_PHOTOS_DATA_BASE: &str = "https://photosdata-pa.googleapis.com/6439526531001121323";
pub const DEFAULT_PHOTOS_UPLOAD_BASE: &str = "https://photos.googleapis.com";
pub const DEFAULT_PHOTOS_LIBRARY_BASE: &str = "https://photoslibrary.googleapis.com";
pub const DEFAULT_AUTH_BASE: &str = "https://android.clients.google.com";

pub const LIVE_PHOTO_RESULT_ITEM_MASK_BASE64: &str = "CnsKAggBEAEaAggBIgIIASoQCgIIARICCAEaAggBIgIIATICCAGCAQIIAYoBAggBmgECCAGiAQIIAaoBCggBKgIgATICCAHKAQIIAfIBBggBEgIIAfoBAggBggICCAGKAgQKAggBkgIGCAESAggBogICCAGqAgC6AgDCAgAQASpiCAESKggBEhIIARoGCAESAggBIgQIASIAKAEiBggBEgIQASoGCAESAggBMAE4ARoWCAESDAgBGgIIASICCAEoARoCCAEwASIKCAESBggBEgIIASoOCgQIATABEgYIARICCAE6AggBQgIIAUoKCAESAggBGgISAFoSEgIIARoCCAEiCAgBEgQIARACYgIIAXISEgIIARoCCAEiCAgBEgQIARACeggKAggBIgIIAYoBBAoCCAGSAQQIARABqgECCgA=";

#[derive(Error, Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    #[error("Authentication error: {0}")]
    Auth(String),
    #[error("API request failed with HTTP {status}: {body}")]
    HttpStatus { status: u16, body: String },
    #[error("Protobuf error: {0}")]
    Protobuf(String),
    #[error("IO error: {0}")]
    Io(String),
    #[error("Invalid Scotty finalize token")]
    InvalidScottyToken,
    #[error("Album not found: {0}")]
    AlbumNotFound(String),
    #[error("Network error: {0}")]
    Network(String),
}

impl From<ApiError> for AlbumError {
    fn from(err: ApiError) -> Self {
        match err {
            ApiError::AlbumNotFound(k) => AlbumError::NotFound(k),
            ApiError::HttpStatus { status: 404, body } => {
                AlbumError::NotFound(body)
            }
            _ => AlbumError::Api(err.to_string()),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ApiOptions {
    pub account: String,
    pub proxy: String,
    pub saver: bool,
    pub use_quota: bool,
    pub speed_limit_kbps: u32,
    pub custom_endpoint_base: Option<String>,
}

pub struct Api {
    pub model: String,
    pub make: String,
    pub android_api_version: i64,
    pub client_version_code: i64,
    pub user_agent: String,
    pub language: String,
    pub account_email: String,
    pub auth_data: String,
    pub saver: bool,
    pub use_quota: bool,
    client: reqwest::Client,
    rate_limiter: GlobalRateLimiter,
    token_manager: Option<TokenManager>,
    custom_endpoint_base: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ScottyFinalizeToken {
    pub raw: Vec<u8>,
}

impl ScottyFinalizeToken {
    pub fn parse(raw: &[u8]) -> Result<Self, ApiError> {
        // Validate that raw bytes contain field 1 (varint 2) and field 2 (bytes)
        let token = CommitToken::decode(raw).map_err(|e| ApiError::Protobuf(e.to_string()))?;
        if token.field1 != 2 || token.field2.is_empty() {
            return Err(ApiError::InvalidScottyToken);
        }
        Ok(Self { raw: raw.to_vec() })
    }

    pub fn to_commit_token(&self) -> Result<CommitToken, ApiError> {
        CommitToken::decode(&self.raw[..]).map_err(|e| ApiError::Protobuf(e.to_string()))
    }
}

const MAX_ERROR_BODY_BYTES: usize = 4096;

fn truncate_error_body(bytes: &[u8]) -> String {
    let s = String::from_utf8_lossy(bytes);
    if s.len() <= MAX_ERROR_BODY_BYTES {
        return s.into_owned();
    }
    let mut end = MAX_ERROR_BODY_BYTES;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

pub fn validate_custom_endpoint_url(base: &str, release_mode: bool) -> Result<String, ApiError> {
    let trimmed = base.trim().to_string();
    let parsed = url::Url::parse(&trimmed).map_err(|e| {
        ApiError::Network(format!("Invalid custom endpoint URL: {}", e))
    })?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(ApiError::Network(
            "Custom endpoint URL must not contain embedded credentials".to_string(),
        ));
    }
    let host = parsed.host_str().ok_or_else(|| {
        ApiError::Network("Custom endpoint URL is missing a host".to_string())
    })?;
    let is_loopback = matches!(host, "127.0.0.1" | "localhost" | "[::1]");
    if release_mode && !is_loopback {
        return Err(ApiError::Network(
            "Custom endpoint URL is restricted to loopback addresses in release builds".to_string(),
        ));
    }
    match parsed.scheme() {
        "https" => {}
        "http" if is_loopback => {}
        _ => {
            return Err(ApiError::Network(
                "Custom endpoint URL must use https:// (or http:// on loopback for testing)".to_string(),
            ));
        }
    }
    Ok(trimmed)
}

impl Api {
    pub fn new(opts: ApiOptions, credentials: &str) -> Result<Self, ApiError> {
        let client = create_http_client(if opts.proxy.is_empty() { None } else { Some(&opts.proxy) })
            .map_err(ApiError::Network)?;
        Self::new_with_client(opts, credentials, client)
    }

    pub fn new_with_client(
        opts: ApiOptions,
        credentials: &str,
        client: reqwest::Client,
    ) -> Result<Self, ApiError> {
        let custom_endpoint_base = match opts.custom_endpoint_base {
            Some(ref base) if !base.trim().is_empty() => {
                Some(validate_custom_endpoint_url(base, !cfg!(debug_assertions))?)
            }
            _ => None,
        };

        let auth_data = credentials.trim().to_string();
        if auth_data.is_empty() && custom_endpoint_base.is_none() {
            return Err(ApiError::Auth("Credentials cannot be empty".to_string()));
        }

        let mut email = opts.account.clone();
        if email.is_empty() {
            if let Some((_, e)) = url::form_urlencoded::parse(credentials.as_bytes()).find(|(k, _)| k == "Email") {
                email = e.into_owned();
            }
        }

        let mut api = Self {
            model: "Pixel XL".to_string(),
            make: "Google".to_string(),
            android_api_version: 28,
            client_version_code: 49029607,
            user_agent: String::new(),
            language: "en_US".to_string(),
            account_email: email,
            auth_data,
            saver: opts.saver,
            use_quota: opts.use_quota,
            client,
            rate_limiter: GlobalRateLimiter::new((opts.speed_limit_kbps as u64) * 1024),
            token_manager: None,
            custom_endpoint_base,
        };

        api.apply_device_profile();
        Ok(api)
    }

    pub fn set_token_manager(&mut self, tm: TokenManager) {
        self.token_manager = Some(tm);
    }

    pub fn set_rate_limiter(&mut self, limiter: GlobalRateLimiter) {
        self.rate_limiter = limiter;
    }

    fn invalidate_token_if_unauthorized(&self, status: u16, failed_token: &str) {
        if matches!(status, 401 | 403) {
            if let Some(ref tm) = self.token_manager {
                tm.invalidate_if_matches(failed_token);
            }
        }
    }

    fn apply_device_profile(&mut self) {
        if self.use_quota {
            self.model = "Pixel 8".to_string();
            self.android_api_version = 34;
            self.user_agent = format!(
                "com.google.android.apps.photos/{} (Linux; U; Android 14; {}; {}; Build/UD1A.230803.041; Cronet/127.0.6510.5) (gzip)",
                self.client_version_code, self.language, self.model
            );
        } else if self.saver {
            self.model = "Pixel 2".to_string();
            self.android_api_version = 28;
            self.user_agent = format!(
                "com.google.android.apps.photos/{} (Linux; U; Android 9; {}; {}; Build/PQ2A.190205.001; Cronet/127.0.6510.5) (gzip)",
                self.client_version_code, self.language, self.model
            );
        } else {
            self.model = "Pixel XL".to_string();
            self.android_api_version = 28;
            self.user_agent = format!(
                "com.google.android.apps.photos/{} (Linux; U; Android 9; {}; {}; Build/PQ2A.190205.001; Cronet/127.0.6510.5) (gzip)",
                self.client_version_code, self.language, self.model
            );
        }
    }

    pub async fn bearer_token(&self) -> Result<String, ApiError> {
        if let Some(ref tm) = self.token_manager {
            if tm.is_revoked() {
                return Err(ApiError::Auth("Account token was revoked".to_string()));
            }
            if let Some(cached) = tm.get_cached_token() {
                return Ok(cached);
            }
        }

        let _refresh_guard = match self.token_manager {
            Some(ref tm) => Some(tm.refresh_lock().lock().await),
            None => None,
        };

        if let Some(ref tm) = self.token_manager {
            if tm.is_revoked() {
                return Err(ApiError::Auth("Account token was revoked".to_string()));
            }
            if let Some(cached) = tm.get_cached_token() {
                return Ok(cached);
            }
        }

        // Fetch fresh bearer token
        let token_url = match &self.custom_endpoint_base {
            Some(base) => format!("{}/auth", base.trim_end_matches('/')),
            None => format!("{}/auth", DEFAULT_AUTH_BASE),
        };

        let mut form_params: Vec<(String, String)> = url::form_urlencoded::parse(self.auth_data.as_bytes())
            .into_owned()
            .collect();
        form_params.retain(|(k, _)| {
            k != "it_caveat_types"
                && k != "assertion_jwt"
                && k != "token_binding_alias"
                && k != "app"
                && k != "callerPkg"
        });
        form_params.push(("app".to_string(), GOOGLE_PHOTOS_PACKAGE.to_string()));
        form_params.push(("callerPkg".to_string(), GOOGLE_PHOTOS_PACKAGE.to_string()));

        let raw_device_id = form_params
            .iter()
            .find(|(k, _)| k == "androidId")
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| "1234567890abcdef".to_string());
        let device_id: String = raw_device_id
            .chars()
            .filter(|c| c.is_ascii_hexdigit())
            .collect();
        let device_id = if device_id.is_empty() {
            "1234567890abcdef".to_string()
        } else {
            device_id
        };

        let resp = self
            .client
            .post(&token_url)
            .header("Accept-Encoding", "gzip")
            .header("app", GOOGLE_PHOTOS_PACKAGE)
            .header("Connection", "Keep-Alive")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .header("device", device_id)
            .header("User-Agent", "GoogleAuth/1.4 (Pixel XL PQ2A.190205.001); gzip")
            .form(&form_params)
            .send()
            .await
            .map_err(|e| ApiError::Network(format_reqwest_error(&e)))?;

        let status = resp.status();
        let body_bytes = crate::net::read_response_bytes_bounded(resp, crate::net::MAX_RESPONSE_BODY_BYTES)
            .await
            .map_err(ApiError::Network)?;
        let body = String::from_utf8_lossy(&body_bytes).to_string();

        let parsed = crate::auth::parse_key_value_response(&body);
        if !status.is_success() {
            let sanitized = parsed
                .get("Error")
                .map(|c| c.trim().to_string())
                .filter(|c| !c.is_empty())
                .unwrap_or_else(|| "authentication request rejected".to_string());
            return Err(ApiError::HttpStatus {
                status: status.as_u16(),
                body: truncate_error_body(sanitized.as_bytes()),
            });
        }

        if let Some(err_code) = parsed.get("Error") {
            return Err(ApiError::Auth(format!(
                "Google auth failed: {}",
                err_code.trim()
            )));
        }

        let token = parsed
            .get("Auth")
            .ok_or_else(|| ApiError::Auth("auth response missing Auth token".to_string()))?
            .clone();

        // Google returns `Expiry` as a Unix epoch timestamp in seconds (~1.7e9),
        // while test mocks may return relative TTL seconds (e.g. 3600).
        let ttl_secs: u64 = match parsed.get("Expiry").and_then(|s| s.parse::<i64>().ok()) {
            Some(val) if val > 1_000_000_000 => {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs() as i64;
                val.saturating_sub(now).max(0) as u64
            }
            Some(val) if val > 0 => val as u64,
            _ => 3600,
        }
        .clamp(60, 86_400 * 30);

        if let Some(ref tm) = self.token_manager {
            if tm.is_revoked() {
                return Err(ApiError::Auth("Account token was revoked".to_string()));
            }
            tm.set_token(token.clone(), Duration::from_secs(ttl_secs));
        }

        Ok(token)
    }

    pub async fn find_remote_media_by_hash(&self, sha1_hash: &[u8]) -> Result<Option<String>, ApiError> {
        let endpoint = match &self.custom_endpoint_base {
            Some(base) => format!("{}/5084965799730810217", base.trim_end_matches('/')),
            None => format!("{}/5084965799730810217", DEFAULT_PHOTOS_DATA_BASE),
        };

        let req_proto = HashCheck {
            field1: Some(hash_check::Field1Type {
                field1: Some(hash_check::field1_type::Field1Type {
                    sha1_hash: sha1_hash.to_vec(),
                }),
                field2: Some(hash_check::field1_type::Field2Type {}),
            }),
        };

        let mut req_body = Vec::new();
        req_proto.encode(&mut req_body).map_err(|e| ApiError::Protobuf(e.to_string()))?;
        let req_body = bytes::Bytes::from(req_body);

        let max_attempts = if self.token_manager.is_some() { 2 } else { 1 };
        let mut body_bytes = Vec::new();
        for attempt in 0..max_attempts {
            let bearer = self.bearer_token().await?;

            let resp = self
                .client
                .post(&endpoint)
                .header("Accept-Encoding", "gzip")
                .header("Accept-Language", &self.language)
                .header("Content-Type", "application/x-protobuf")
                .header("User-Agent", &self.user_agent)
                .header("Authorization", format!("Bearer {}", bearer))
                .body(req_body.clone())
                .send()
                .await
                .map_err(|e| ApiError::Network(format_reqwest_error(&e)))?;

            let status = resp.status();
            if status == reqwest::StatusCode::UNAUTHORIZED && attempt + 1 < max_attempts {
                self.invalidate_token_if_unauthorized(status.as_u16(), &bearer);
                continue;
            }

            let resp_bytes = crate::net::read_response_bytes_bounded(resp, crate::net::MAX_RESPONSE_BODY_BYTES)
                .await
                .map_err(ApiError::Network)?;

            if !status.is_success() {
                self.invalidate_token_if_unauthorized(status.as_u16(), &bearer);
                return Err(ApiError::HttpStatus {
                    status: status.as_u16(),
                    body: truncate_error_body(&resp_bytes),
                });
            }

            body_bytes = resp_bytes;
            break;
        }

        if let Ok(matches) = RemoteMatches::decode(&body_bytes[..]) {
            if let Some(f1) = matches.field1 {
                if let Some(f2) = f1.field2 {
                    if let Some(inner) = f2.field2 {
                        if !inner.media_key.is_empty() {
                            return Ok(Some(inner.media_key));
                        }
                    }
                }
            }
        }

        Ok(None)
    }

    pub async fn get_upload_token(&self, sha1_b64: &str, file_size: i64) -> Result<String, ApiError> {
        let endpoint = match &self.custom_endpoint_base {
            Some(base) => format!("{}/data/upload/uploadmedia/interactive", base.trim_end_matches('/')),
            None => format!("{}/data/upload/uploadmedia/interactive", DEFAULT_PHOTOS_UPLOAD_BASE),
        };

        let req_proto = GetUploadToken {
            f1: 2,
            f2: 2,
            f3: 1,
            f4: 3,
            file_size_bytes: file_size,
        };

        let mut req_body = Vec::new();
        req_proto.encode(&mut req_body).map_err(|e| ApiError::Protobuf(e.to_string()))?;
        let req_body = bytes::Bytes::from(req_body);

        let max_attempts = if self.token_manager.is_some() { 2 } else { 1 };
        for attempt in 0..max_attempts {
            let bearer = self.bearer_token().await?;

            let resp = self
                .client
                .post(&endpoint)
                .header("Accept-Encoding", "gzip")
                .header("Accept-Language", &self.language)
                .header("Content-Type", "application/x-protobuf")
                .header("User-Agent", &self.user_agent)
                .header("Authorization", format!("Bearer {}", bearer))
                .header("X-Goog-Hash", format!("sha1={}", sha1_b64))
                .header("X-Upload-Content-Length", file_size.to_string())
                .body(req_body.clone())
                .send()
                .await
                .map_err(|e| ApiError::Network(format_reqwest_error(&e)))?;

            let status = resp.status();
            if status == reqwest::StatusCode::UNAUTHORIZED && attempt + 1 < max_attempts {
                self.invalidate_token_if_unauthorized(status.as_u16(), &bearer);
                continue;
            }

            if !status.is_success() {
                self.invalidate_token_if_unauthorized(status.as_u16(), &bearer);
                let body_bytes = crate::net::read_response_bytes_bounded(resp, crate::net::MAX_RESPONSE_BODY_BYTES)
                    .await
                    .unwrap_or_default();
                return Err(ApiError::HttpStatus {
                    status: status.as_u16(),
                    body: truncate_error_body(&body_bytes),
                });
            }

            let upload_id = resp
                .headers()
                .get("X-GUploader-UploadID")
                .or_else(|| resp.headers().get("x-guploader-uploadid"))
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| ApiError::HttpStatus {
                    status: status.as_u16(),
                    body: "Missing X-GUploader-UploadID header".to_string(),
                })?
                .to_string();

            return Ok(upload_id);
        }

        Err(ApiError::Auth("Bearer token refresh retry exhausted".to_string()))
    }

    pub async fn query_upload_status(&self, upload_token: &str) -> Result<Option<i64>, ApiError> {
        let encoded_token = url::form_urlencoded::byte_serialize(upload_token.as_bytes()).collect::<String>();
        let upload_url = match &self.custom_endpoint_base {
            Some(base) => format!("{}/data/upload/uploadmedia/interactive?upload_id={}", base.trim_end_matches('/'), encoded_token),
            None => format!("{}/data/upload/uploadmedia/interactive?upload_id={}", DEFAULT_PHOTOS_UPLOAD_BASE, encoded_token),
        };

        let max_attempts = if self.token_manager.is_some() { 2 } else { 1 };
        for attempt in 0..max_attempts {
            let bearer = self.bearer_token().await?;
            let resp = self
                .client
                .post(&upload_url)
                .header("Authorization", format!("Bearer {}", bearer))
                .header("User-Agent", &self.user_agent)
                .header("Accept-Language", &self.language)
                .header("X-Goog-Upload-Protocol", "resumable")
                .header("X-Goog-Upload-Command", "query")
                .header("Content-Length", "0")
                .send()
                .await
                .map_err(|e| ApiError::Network(format_reqwest_error(&e)))?;

            let status = resp.status();
            if status == reqwest::StatusCode::UNAUTHORIZED && attempt + 1 < max_attempts {
                self.invalidate_token_if_unauthorized(status.as_u16(), &bearer);
                continue;
            }

            let upload_status_hdr = resp
                .headers()
                .get("x-goog-upload-status")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_ascii_lowercase());
            if status.is_success() {
                if matches!(upload_status_hdr.as_deref(), Some("cancelled")) {
                    return Ok(None);
                }
                if let Some(recv_str) = resp.headers().get("x-goog-upload-size-received").and_then(|v| v.to_str().ok()) {
                    if let Ok(recv) = recv_str.parse::<i64>() {
                        return Ok(Some(recv));
                    }
                }
                return Ok(Some(0));
            }

            self.invalidate_token_if_unauthorized(status.as_u16(), &bearer);
            if matches!(status.as_u16(), 404 | 410) {
                return Ok(None);
            }
            let body_bytes = crate::net::read_response_bytes_bounded(resp, crate::net::MAX_RESPONSE_BODY_BYTES)
                .await
                .unwrap_or_default();
            return Err(ApiError::HttpStatus {
                status: status.as_u16(),
                body: truncate_error_body(&body_bytes),
            });
        }

        Err(ApiError::Auth("Bearer token refresh retry exhausted".to_string()))
    }

    pub async fn upload_file_resumable<F>(
        &self,
        upload_token: &str,
        file_path: &Path,
        cancelled: Option<Arc<AtomicBool>>,
        paused: Option<Arc<AtomicBool>>,
        on_progress: F,
    ) -> Result<ScottyFinalizeToken, ApiError>
    where
        F: FnMut(i64, i64, usize) + Send + 'static,
    {
        self.upload_file_resumable_from_offset(
            upload_token,
            file_path,
            None,
            cancelled,
            paused,
            on_progress,
        )
        .await
    }

    pub async fn upload_file_resumable_from_offset<F>(
        &self,
        upload_token: &str,
        file_path: &Path,
        initial_offset: Option<i64>,
        cancelled: Option<Arc<AtomicBool>>,
        paused: Option<Arc<AtomicBool>>,
        mut on_progress: F,
    ) -> Result<ScottyFinalizeToken, ApiError>
    where
        F: FnMut(i64, i64, usize) + Send + 'static,
    {
        let metadata = std::fs::symlink_metadata(file_path).map_err(|e| ApiError::Io(e.to_string()))?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err(ApiError::Io("Path is not a regular file".to_string()));
        }
        let file_size = metadata.len() as i64;

        let encoded_token = url::form_urlencoded::byte_serialize(upload_token.as_bytes()).collect::<String>();
        let upload_url = match &self.custom_endpoint_base {
            Some(base) => format!("{}/data/upload/uploadmedia/interactive?upload_id={}", base.trim_end_matches('/'), encoded_token),
            None => format!("{}/data/upload/uploadmedia/interactive?upload_id={}", DEFAULT_PHOTOS_UPLOAD_BASE, encoded_token),
        };

        let mut current_offset: i64 = 0;
        let queried_offset = match initial_offset {
            Some(off) => Some(off),
            None => self.query_upload_status(upload_token).await?,
        };
        if let Some(recv) = queried_offset {
            if recv > file_size {
                return Err(ApiError::Io(format!(
                    "Remote upload offset ({}) exceeds local file size ({})",
                    recv, file_size
                )));
            }
            if recv > 0 {
                current_offset = recv;
                on_progress(current_offset, file_size, 1);
            }
        }

        let chunk_size: usize = 1024 * 1024; // 1 MiB chunk (multiple of 256 KiB)
        let mut open_opts = tokio::fs::OpenOptions::new();
        open_opts.read(true);
        #[cfg(unix)]
        {
            open_opts.custom_flags(libc::O_NOFOLLOW);
        }
        let mut file = open_opts
            .open(file_path)
            .await
            .map_err(|e| ApiError::Io(e.to_string()))?;
        let fd_meta = file.metadata().await.map_err(|e| ApiError::Io(e.to_string()))?;
        if !fd_meta.is_file() {
            return Err(ApiError::Io("Path is not a regular file".to_string()));
        }
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        if current_offset > 0 {
            file.seek(std::io::SeekFrom::Start(current_offset as u64))
                .await
                .map_err(|e| ApiError::Io(e.to_string()))?;
        }

        let max_auth_attempts = if self.token_manager.is_some() { 2 } else { 1 };

        // Handle empty file OR resume where server already received all bytes
        if file_size == 0 || current_offset >= file_size {
            if let Some(ref c) = cancelled {
                if c.load(Ordering::Relaxed) {
                    return Err(ApiError::Io("Upload cancelled".to_string()));
                }
            }
            if let Some(ref p) = paused {
                while p.load(Ordering::Relaxed) {
                    if let Some(ref c) = cancelled {
                        if c.load(Ordering::Relaxed) {
                            return Err(ApiError::Io("Upload cancelled".to_string()));
                        }
                    }
                    tokio::time::sleep(tokio::time::Duration::from_millis(250)).await;
                }
            }
            for attempt in 0..max_auth_attempts {
                let bearer = self.bearer_token().await?;
                let resp = self
                    .client
                    .put(&upload_url)
                    .header("Accept-Encoding", "gzip")
                    .header("Accept-Language", &self.language)
                    .header("User-Agent", &self.user_agent)
                    .header("Authorization", format!("Bearer {}", bearer))
                    .header("X-Goog-Upload-Protocol", "resumable")
                    .header("X-Goog-Upload-Command", "upload, finalize")
                    .header("X-Goog-Upload-Offset", current_offset.to_string())
                    .header("Content-Length", "0")
                    .body(Vec::new())
                    .send()
                    .await
                    .map_err(|e| ApiError::Network(format_reqwest_error(&e)))?;

                let status = resp.status();
                if status == reqwest::StatusCode::UNAUTHORIZED && attempt + 1 < max_auth_attempts {
                    self.invalidate_token_if_unauthorized(status.as_u16(), &bearer);
                    continue;
                }

                let body_bytes = crate::net::read_response_bytes_bounded(resp, crate::net::MAX_RESPONSE_BODY_BYTES)
                    .await
                    .map_err(ApiError::Network)?;
                if !status.is_success() {
                    self.invalidate_token_if_unauthorized(status.as_u16(), &bearer);
                    return Err(ApiError::HttpStatus {
                        status: status.as_u16(),
                        body: truncate_error_body(&body_bytes),
                    });
                }
                return ScottyFinalizeToken::parse(&body_bytes);
            }
            return Err(ApiError::Auth("Bearer token refresh retry exhausted".to_string()));
        }

        while current_offset < file_size {
            if let Some(ref c) = cancelled {
                if c.load(Ordering::Relaxed) {
                    return Err(ApiError::Io("Upload cancelled".to_string()));
                }
            }

            if let Some(ref p) = paused {
                if p.load(Ordering::Relaxed) {
                    while p.load(Ordering::Relaxed) {
                        if let Some(ref c) = cancelled {
                            if c.load(Ordering::Relaxed) {
                                return Err(ApiError::Io("Upload cancelled".to_string()));
                            }
                        }
                        tokio::time::sleep(tokio::time::Duration::from_millis(250)).await;
                    }
                }
            }

            let to_read = (file_size - current_offset).min(chunk_size as i64) as usize;
            let mut chunk = vec![0u8; to_read];
            file.read_exact(&mut chunk).await.map_err(|e| ApiError::Io(e.to_string()))?;

            if !self
                .rate_limiter
                .wait_cancellable(to_read, cancelled.as_deref())
                .await
            {
                return Err(ApiError::Io("Upload cancelled".to_string()));
            }

            let is_last = (current_offset + to_read as i64) >= file_size;
            let command = if is_last { "upload, finalize" } else { "upload" };
            let chunk_bytes = bytes::Bytes::from(chunk);

            let mut body_bytes = Vec::new();
            for attempt in 0..max_auth_attempts {
                let bearer = self.bearer_token().await?;
                let resp = self
                    .client
                    .put(&upload_url)
                    .header("Accept-Encoding", "gzip")
                    .header("Accept-Language", &self.language)
                    .header("User-Agent", &self.user_agent)
                    .header("Authorization", format!("Bearer {}", bearer))
                    .header("X-Goog-Upload-Protocol", "resumable")
                    .header("X-Goog-Upload-Command", command)
                    .header("X-Goog-Upload-Offset", current_offset.to_string())
                    .header("Content-Length", to_read.to_string())
                    .body(chunk_bytes.clone())
                    .send()
                    .await
                    .map_err(|e| ApiError::Network(format_reqwest_error(&e)))?;

                let status = resp.status();
                if status == reqwest::StatusCode::UNAUTHORIZED && attempt + 1 < max_auth_attempts {
                    self.invalidate_token_if_unauthorized(status.as_u16(), &bearer);
                    continue;
                }

                let resp_bytes = crate::net::read_response_bytes_bounded(resp, crate::net::MAX_RESPONSE_BODY_BYTES)
                    .await
                    .map_err(ApiError::Network)?;

                if !status.is_success() {
                    self.invalidate_token_if_unauthorized(status.as_u16(), &bearer);
                    return Err(ApiError::HttpStatus {
                        status: status.as_u16(),
                        body: String::from_utf8_lossy(&resp_bytes).to_string(),
                    });
                }

                body_bytes = resp_bytes;
                break;
            }

            current_offset += to_read as i64;
            on_progress(current_offset, file_size, 1);

            if is_last {
                return ScottyFinalizeToken::parse(&body_bytes);
            }
        }

        Err(ApiError::Io("Unexpected end of upload loop".to_string()))
    }

    pub async fn upload_file_stream<F>(
        &self,
        upload_token: &str,
        file_path: &Path,
        on_progress: F,
    ) -> Result<ScottyFinalizeToken, ApiError>
    where
        F: FnMut(i64, i64, usize) + Send + 'static,
    {
        self.upload_file_resumable(upload_token, file_path, None, None, on_progress).await
    }

    pub async fn commit_upload(
        &self,
        token: &ScottyFinalizeToken,
        file_name: &str,
        sha1_hash: &[u8],
        timestamp: i64,
    ) -> Result<String, ApiError> {
        let endpoint = match &self.custom_endpoint_base {
            Some(base) => format!("{}/16538846908252377752", base.trim_end_matches('/')),
            None => format!("{}/16538846908252377752", DEFAULT_PHOTOS_DATA_BASE),
        };

        let commit_tok = token.to_commit_token()?;
        let quality_val = if self.saver && !self.use_quota { 1 } else { 3 };

        let req_proto = CommitUpload {
            field1: Some(commit_upload::Field1Type {
                field1: Some(commit_upload::field1_type::Field1Type {
                    field1: commit_tok.field1,
                    field2: commit_tok.field2,
                }),
                file_name: file_name.to_string(),
                sha1_hash: sha1_hash.to_vec(),
                field4: Some(commit_upload::field1_type::Field4Type {
                    file_last_modified_timestamp: timestamp,
                    field2: 46_000_000,
                }),
                quality: quality_val,
                field8: None,
                field10: 1,
                field17: 0,
            }),
            field2: Some(commit_upload::Field2Type {
                model: self.model.clone(),
                make: self.make.clone(),
                android_api_version: self.android_api_version,
            }),
            field3: vec![1, 3],
        };

        let mut req_body = Vec::new();
        req_proto.encode(&mut req_body).map_err(|e| ApiError::Protobuf(e.to_string()))?;
        let req_body = bytes::Bytes::from(req_body);

        let max_attempts = if self.token_manager.is_some() { 2 } else { 1 };
        let mut body_bytes = Vec::new();
        for attempt in 0..max_attempts {
            let bearer = self.bearer_token().await?;

            let resp = self
                .client
                .post(&endpoint)
                .header("Accept-Encoding", "gzip")
                .header("Accept-Language", &self.language)
                .header("Content-Type", "application/x-protobuf")
                .header("User-Agent", &self.user_agent)
                .header("Authorization", format!("Bearer {}", bearer))
                .header("x-goog-ext-173412678-bin", "CgcIAhClARgC")
                .header("x-goog-ext-174067345-bin", "CgIIAg==")
                .body(req_body.clone())
                .send()
                .await
                .map_err(|e| ApiError::Network(format_reqwest_error(&e)))?;

            let status = resp.status();
            if status == reqwest::StatusCode::UNAUTHORIZED && attempt + 1 < max_attempts {
                self.invalidate_token_if_unauthorized(status.as_u16(), &bearer);
                continue;
            }

            let resp_bytes = crate::net::read_response_bytes_bounded(resp, crate::net::MAX_RESPONSE_BODY_BYTES)
                .await
                .map_err(ApiError::Network)?;

            if !status.is_success() {
                self.invalidate_token_if_unauthorized(status.as_u16(), &bearer);
                return Err(ApiError::HttpStatus {
                    status: status.as_u16(),
                    body: truncate_error_body(&resp_bytes),
                });
            }

            body_bytes = resp_bytes;
            break;
        }

        // Try decoding as CreateMediaItemsResponse
        if let Ok(resp_proto) = CreateMediaItemsResponse::decode(&body_bytes[..]) {
            for item in resp_proto.item {
                if let Some(res) = item.result_item {
                    if !res.media_key.is_empty() {
                        return Ok(res.media_key);
                    }
                }
            }
        }

        // Try decoding as CommitUploadResponse
        if let Ok(resp_proto) = CommitUploadResponse::decode(&body_bytes[..]) {
            if let Some(f1) = resp_proto.field1 {
                if let Some(f3) = f1.field3 {
                    if !f3.media_key.is_empty() {
                        return Ok(f3.media_key);
                    }
                }
            }
        }

        Err(ApiError::HttpStatus {
            status: 200,
            body: "Upload rejected by API: media key is empty or missing".to_string(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn commit_live_photo(
        &self,
        photo_token: &ScottyFinalizeToken,
        video_token: &ScottyFinalizeToken,
        file_name: &str,
        photo_sha1: &[u8],
        video_sha1: &[u8],
        timestamp: i64,
    ) -> Result<String, ApiError> {
        self.commit_live_photo_with_reconcile(
            photo_token,
            video_token,
            file_name,
            photo_sha1,
            video_sha1,
            timestamp,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn commit_live_photo_with_reconcile(
        &self,
        photo_token: &ScottyFinalizeToken,
        video_token: &ScottyFinalizeToken,
        file_name: &str,
        photo_sha1: &[u8],
        video_sha1: &[u8],
        timestamp: i64,
        reconcile_source_sha1: Option<&[u8]>,
    ) -> Result<String, ApiError> {
        let endpoint = match &self.custom_endpoint_base {
            Some(base) => format!("{}/16538846908252377752", base.trim_end_matches('/')),
            None => format!("{}/16538846908252377752", DEFAULT_PHOTOS_DATA_BASE),
        };

        use base64::Engine;
        let mask = base64::engine::general_purpose::STANDARD
            .decode(LIVE_PHOTO_RESULT_ITEM_MASK_BASE64)
            .unwrap_or_default();

        let storage_policy = if self.saver && !self.use_quota { 1 } else { 3 };
        let reconcile_info = reconcile_source_sha1.map(|sha1| Box::new(ReconcileInfo {
            reconcile_type: ReconcileType::Phodeo as i32,
            source_sha1: sha1.to_vec(),
            photo_upload_blueprint: None,
        }));

        let blueprint = MediaItemBlueprint {
            upload_token: photo_token.raw.clone(),
            file_name: file_name.to_string(),
            source_sha1: photo_sha1.to_vec(),
            filesystem_create_time: Some(UploadTimestamp {
                seconds: timestamp,
                nanoseconds: 0,
            }),
            filesystem_mod_time: Some(UploadTimestamp {
                seconds: timestamp,
                nanoseconds: 0,
            }),
            storage_policy,
            reconcile_info,
            upload_quality: 1,
            live_photo_info: Some(LivePhotoInfo {
                video_upload_token: video_token.raw.clone(),
                video_source_sha1: video_sha1.to_vec(),
            }),
        };

        let request = CreateMediaItemsRequest {
            blueprint_array: vec![blueprint],
            upload_device_info: Some(UploadDeviceInfo {
                model: self.model.clone(),
                make: self.make.clone(),
                android_api_version: self.android_api_version,
            }),
            result_item_mask: mask,
        };

        let mut req_body = Vec::new();
        request.encode(&mut req_body).map_err(|e| ApiError::Protobuf(e.to_string()))?;
        let req_body = bytes::Bytes::from(req_body);

        let max_attempts = if self.token_manager.is_some() { 2 } else { 1 };
        let mut body_bytes = Vec::new();
        for attempt in 0..max_attempts {
            let bearer = self.bearer_token().await?;

            let resp = self
                .client
                .post(&endpoint)
                .header("Accept-Encoding", "gzip")
                .header("Accept-Language", &self.language)
                .header("Content-Type", "application/x-protobuf")
                .header("User-Agent", &self.user_agent)
                .header("Authorization", format!("Bearer {}", bearer))
                .header("x-goog-ext-173412678-bin", "CgcIAhClARgC")
                .header("x-goog-ext-174067345-bin", "CgIIAg==")
                .body(req_body.clone())
                .send()
                .await
                .map_err(|e| ApiError::Network(format_reqwest_error(&e)))?;

            let status = resp.status();
            if status == reqwest::StatusCode::UNAUTHORIZED && attempt + 1 < max_attempts {
                self.invalidate_token_if_unauthorized(status.as_u16(), &bearer);
                continue;
            }

            let resp_bytes = crate::net::read_response_bytes_bounded(resp, crate::net::MAX_RESPONSE_BODY_BYTES)
                .await
                .map_err(ApiError::Network)?;

            if !status.is_success() {
                self.invalidate_token_if_unauthorized(status.as_u16(), &bearer);
                return Err(ApiError::HttpStatus {
                    status: status.as_u16(),
                    body: truncate_error_body(&resp_bytes),
                });
            }

            body_bytes = resp_bytes;
            break;
        }

        if let Ok(resp_proto) = CreateMediaItemsResponse::decode(&body_bytes[..]) {
            for item in resp_proto.item {
                if let Some(res) = item.result_item {
                    if !res.media_key.is_empty() {
                        return Ok(res.media_key);
                    }
                }
            }
        }

        Err(ApiError::HttpStatus {
            status: 200,
            body: "Live Photo media key not received".to_string(),
        })
    }

    pub async fn list_albums(&self) -> Result<RemoteAlbumsResult, ApiError> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct ListAlbumsResponse {
            #[serde(default)]
            albums: Vec<ListAlbumEntry>,
            next_page_token: Option<String>,
        }

        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct ListAlbumEntry {
            #[serde(default)]
            id: String,
            #[serde(default)]
            title: String,
            #[serde(default, deserialize_with = "deserialize_optional_u64")]
            media_items_count: Option<u64>,
        }

        fn deserialize_optional_u64<'de, D>(deserializer: D) -> Result<Option<u64>, D::Error>
        where
            D: serde::Deserializer<'de>,
        {
            struct Visitor;
            impl<'de> serde::de::Visitor<'de> for Visitor {
                type Value = Option<u64>;
                fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                    f.write_str("an optional integer or numeric string")
                }
                fn visit_none<E>(self) -> Result<Self::Value, E> { Ok(None) }
                fn visit_unit<E>(self) -> Result<Self::Value, E> { Ok(None) }
                fn visit_some<D2>(self, d: D2) -> Result<Self::Value, D2::Error>
                where
                    D2: serde::Deserializer<'de>,
                {
                    d.deserialize_any(Visitor)
                }
                fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> { Ok(Some(v)) }
                fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
                    Ok((v >= 0).then_some(v as u64))
                }
                fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                    Ok(v.trim().parse::<u64>().ok())
                }
            }
            deserializer.deserialize_any(Visitor)
        }

        fn is_scope_limited_body(body: &str) -> bool {
            let lower = body.to_ascii_lowercase();
            lower.contains("access_token_scope_insufficient")
                || lower.contains("insufficient authentication scopes")
                || lower.contains("permission_denied")
        }

        const SCOPE_FALLBACK_MSG: &str = "This Google account token does not expose remote album listing. Paste an album link/key or enter a new album name instead.";
        const MAX_PAGES: usize = 5;

        let base = match &self.custom_endpoint_base {
            Some(b) => b.trim_end_matches('/').to_string(),
            None => DEFAULT_PHOTOS_LIBRARY_BASE.to_string(),
        };

        let mut all_albums = Vec::new();
        let mut page_token: Option<String> = None;
        let max_attempts = if self.token_manager.is_some() { 2 } else { 1 };

        for _page in 0..MAX_PAGES {
            let url = match &page_token {
                Some(tok) if !tok.is_empty() => {
                    let encoded = url::form_urlencoded::byte_serialize(tok.as_bytes()).collect::<String>();
                    format!("{}/v1/albums?pageSize=50&pageToken={}", base, encoded)
                }
                _ => format!("{}/v1/albums?pageSize=50", base),
            };

            let mut page_bytes = Vec::new();
            for attempt in 0..max_attempts {
                let bearer = self.bearer_token().await?;

                let resp = self
                    .client
                    .get(&url)
                    .header("Accept", "application/json")
                    .header("Accept-Encoding", "gzip")
                    .header("User-Agent", &self.user_agent)
                    .header("Authorization", format!("Bearer {}", bearer))
                    .send()
                    .await
                    .map_err(|e| ApiError::Network(format_reqwest_error(&e)))?;

                let status = resp.status();
                if status == reqwest::StatusCode::UNAUTHORIZED && attempt + 1 < max_attempts {
                    self.invalidate_token_if_unauthorized(status.as_u16(), &bearer);
                    continue;
                }

                let resp_bytes = crate::net::read_response_bytes_bounded(resp, crate::net::MAX_RESPONSE_BODY_BYTES)
                    .await
                    .map_err(ApiError::Network)?;

                if status == reqwest::StatusCode::FORBIDDEN {
                    return Ok(RemoteAlbumsResult {
                        albums: Vec::new(),
                        scope_limited: true,
                        message: Some(SCOPE_FALLBACK_MSG.to_string()),
                    });
                }

                let body_str = String::from_utf8_lossy(&resp_bytes).to_string();
                if !status.is_success() {
                    if matches!(status.as_u16(), 400 | 401) && is_scope_limited_body(&body_str) {
                        return Ok(RemoteAlbumsResult {
                            albums: Vec::new(),
                            scope_limited: true,
                            message: Some(SCOPE_FALLBACK_MSG.to_string()),
                        });
                    }
                    self.invalidate_token_if_unauthorized(status.as_u16(), &bearer);
                    return Err(ApiError::HttpStatus {
                        status: status.as_u16(),
                        body: truncate_error_body(&resp_bytes),
                    });
                }

                page_bytes = resp_bytes;
                break;
            }

            let parsed: ListAlbumsResponse = serde_json::from_slice(&page_bytes)
                .map_err(|e| ApiError::Protobuf(format!("Failed to parse albums JSON: {}", e)))?;

            for entry in parsed.albums {
                if entry.id.trim().is_empty() {
                    continue;
                }
                all_albums.push(RemoteAlbum {
                    id: entry.id,
                    title: entry.title,
                    media_items_count: entry.media_items_count,
                });
            }

            match parsed.next_page_token {
                Some(tok) if !tok.trim().is_empty() => page_token = Some(tok),
                _ => break,
            }
        }

        Ok(RemoteAlbumsResult {
            albums: all_albums,
            scope_limited: false,
            message: None,
        })
    }
}

#[async_trait::async_trait]
impl AlbumApi for Api {
    async fn create_album(&self, album_name: &str, media_keys: &[String]) -> Result<String, AlbumError> {
        let endpoint = match &self.custom_endpoint_base {
            Some(base) => format!("{}/8386163679468898444", base.trim_end_matches('/')),
            None => format!("{}/8386163679468898444", DEFAULT_PHOTOS_DATA_BASE),
        };

        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;

        let proto_media_keys = media_keys
            .iter()
            .map(|k| create_album::Field4Type {
                field1: Some(create_album::field4_type::Field1Type {
                    media_key: k.clone(),
                }),
            })
            .collect();

        let req_proto = CreateAlbum {
            album_name: album_name.to_string(),
            timestamp: now,
            field3: 1,
            media_keys: proto_media_keys,
            field6: Some(create_album::Field6Type {}),
            field7: Some(create_album::Field7Type { field1: 3 }),
            device_info: Some(create_album::Field8Type {
                model: self.model.clone(),
                make: self.make.clone(),
                android_api_version: self.android_api_version,
            }),
        };

        let mut req_body = Vec::new();
        req_proto.encode(&mut req_body).map_err(|e| AlbumError::Api(e.to_string()))?;
        let req_body = bytes::Bytes::from(req_body);

        let max_attempts = if self.token_manager.is_some() { 2 } else { 1 };
        let mut body_bytes = Vec::new();
        for attempt in 0..max_attempts {
            let bearer = self.bearer_token().await.map_err(|e| AlbumError::Api(e.to_string()))?;

            let resp = self
                .client
                .post(&endpoint)
                .header("Accept-Encoding", "gzip")
                .header("Accept-Language", &self.language)
                .header("Content-Type", "application/x-protobuf")
                .header("User-Agent", &self.user_agent)
                .header("Authorization", format!("Bearer {}", bearer))
                .header("x-goog-ext-173412678-bin", "CgcIAhClARgC")
                .header("x-goog-ext-174067345-bin", "CgIIAg==")
                .body(req_body.clone())
                .send()
                .await
                .map_err(|e| AlbumError::Api(format_reqwest_error(&e)))?;

            let status = resp.status();
            if status == reqwest::StatusCode::UNAUTHORIZED && attempt + 1 < max_attempts {
                self.invalidate_token_if_unauthorized(status.as_u16(), &bearer);
                continue;
            }

            let resp_bytes = crate::net::read_response_bytes_bounded(resp, crate::net::MAX_RESPONSE_BODY_BYTES)
                .await
                .map_err(AlbumError::Api)?;

            if !status.is_success() {
                self.invalidate_token_if_unauthorized(status.as_u16(), &bearer);
                let body = String::from_utf8_lossy(&resp_bytes).to_string();
                if status == reqwest::StatusCode::NOT_FOUND {
                    return Err(AlbumError::NotFound(album_name.to_string()));
                }
                return Err(AlbumError::Api(format!("HTTP {}: {}", status.as_u16(), body)));
            }

            body_bytes = resp_bytes;
            break;
        }

        let resp_proto = CreateAlbumResponse::decode(&body_bytes[..])
            .map_err(|e| AlbumError::Api(e.to_string()))?;

        let key = resp_proto
            .field1
            .map(|f| f.album_media_key)
            .unwrap_or_default();

        if key.is_empty() {
            return Err(AlbumError::Api("create album failed: no album media key returned".to_string()));
        }

        Ok(key)
    }

    async fn add_media_to_album(&self, album_media_key: &str, media_keys: &[String]) -> Result<(), AlbumError> {
        let endpoint = match &self.custom_endpoint_base {
            Some(base) => format!("{}/484917746253879292", base.trim_end_matches('/')),
            None => format!("{}/484917746253879292", DEFAULT_PHOTOS_DATA_BASE),
        };

        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;

        let req_proto = AddMediaToAlbum {
            media_keys: media_keys.to_vec(),
            album_media_key: album_media_key.to_string(),
            field5: Some(add_media_to_album::Field5Type { field1: 2 }),
            device_info: Some(add_media_to_album::Field6Type {
                model: self.model.clone(),
                make: self.make.clone(),
                android_api_version: self.android_api_version,
            }),
            timestamp: now,
        };

        let mut req_body = Vec::new();
        req_proto.encode(&mut req_body).map_err(|e| AlbumError::Api(e.to_string()))?;
        let req_body = bytes::Bytes::from(req_body);

        let max_attempts = if self.token_manager.is_some() { 2 } else { 1 };
        for attempt in 0..max_attempts {
            let bearer = self.bearer_token().await.map_err(|e| AlbumError::Api(e.to_string()))?;

            let resp = self
                .client
                .post(&endpoint)
                .header("Accept-Encoding", "gzip")
                .header("Accept-Language", &self.language)
                .header("Content-Type", "application/x-protobuf")
                .header("User-Agent", &self.user_agent)
                .header("Authorization", format!("Bearer {}", bearer))
                .header("x-goog-ext-173412678-bin", "CgcIAhClARgC")
                .header("x-goog-ext-174067345-bin", "CgIIAg==")
                .body(req_body.clone())
                .send()
                .await
                .map_err(|e| AlbumError::Api(format_reqwest_error(&e)))?;

            let status = resp.status();
            if status == reqwest::StatusCode::UNAUTHORIZED && attempt + 1 < max_attempts {
                self.invalidate_token_if_unauthorized(status.as_u16(), &bearer);
                continue;
            }

            if !status.is_success() {
                self.invalidate_token_if_unauthorized(status.as_u16(), &bearer);
                let body_bytes = crate::net::read_response_bytes_bounded(resp, crate::net::MAX_RESPONSE_BODY_BYTES)
                    .await
                    .unwrap_or_default();
                let body = String::from_utf8_lossy(&body_bytes).to_string();
                if status == reqwest::StatusCode::NOT_FOUND {
                    return Err(AlbumError::NotFound(album_media_key.to_string()));
                }
                return Err(AlbumError::Api(format!("HTTP {}: {}", status.as_u16(), body)));
            }

            return Ok(());
        }

        Err(AlbumError::Api("Bearer token refresh retry exhausted".to_string()))
    }
}

/// Validates a Google Photos credential by performing Stage 2 bearer token
/// exchange (`master_token + androidId -> photos.native`) and verifying a light
/// API hash lookup against Google Photos.
pub async fn validate_google_photos_credential(
    credentials: &str,
    proxy: Option<&str>,
    custom_endpoint_base: Option<&str>,
) -> Result<(), ApiError> {
    let opts = ApiOptions {
        proxy: proxy.unwrap_or_default().to_string(),
        custom_endpoint_base: custom_endpoint_base.map(|s| s.to_string()),
        ..Default::default()
    };
    let api = Api::new(opts, credentials)?;
    api.bearer_token().await?;
    let _ = api.find_remote_media_by_hash(&[0u8; 20]).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_list_albums_happy_path_and_pagination() {
        use wiremock::matchers::{header, method, path, query_param};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;

        Mock::given(method("POST"))
            .and(path("/auth"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Auth=bearer_list_1\nExpiry=3600\n"))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/v1/albums"))
            .and(query_param("pageSize", "50"))
            .and(query_param("pageToken", "next_p2"))
            .and(header("Authorization", "Bearer bearer_list_1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "albums": [
                    { "id": "AF1Qip_page2_album", "title": "Japan 2026", "mediaItemsCount": 42 }
                ]
            })))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/v1/albums"))
            .and(query_param("pageSize", "50"))
            .and(header("Authorization", "Bearer bearer_list_1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "albums": [
                    { "id": "AF1Qip_page1_album", "title": "Family", "mediaItemsCount": "15" }
                ],
                "nextPageToken": "next_p2"
            })))
            .mount(&server)
            .await;

        let api = Api::new(
            ApiOptions {
                account: "alice@example.com".to_string(),
                custom_endpoint_base: Some(server.uri()),
                ..Default::default()
            },
            "androidId=123&Email=alice@example.com&Token=tok",
        )
        .unwrap();

        let result = api.list_albums().await.unwrap();
        assert!(!result.scope_limited);
        assert!(result.message.is_none());
        assert_eq!(result.albums.len(), 2);
        assert_eq!(result.albums[0].id, "AF1Qip_page1_album");
        assert_eq!(result.albums[0].title, "Family");
        assert_eq!(result.albums[0].media_items_count, Some(15));
        assert_eq!(result.albums[1].id, "AF1Qip_page2_album");
        assert_eq!(result.albums[1].title, "Japan 2026");
        assert_eq!(result.albums[1].media_items_count, Some(42));
    }

    #[tokio::test]
    async fn test_list_albums_403_graceful_scope_fallback() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;

        Mock::given(method("POST"))
            .and(path("/auth"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Auth=bearer_scope\nExpiry=3600\n"))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/v1/albums"))
            .respond_with(ResponseTemplate::new(403).set_body_json(serde_json::json!({
                "error": {
                    "code": 403,
                    "message": "Request had insufficient authentication scopes.",
                    "status": "PERMISSION_DENIED"
                }
            })))
            .mount(&server)
            .await;

        let api = Api::new(
            ApiOptions {
                account: "alice@example.com".to_string(),
                custom_endpoint_base: Some(server.uri()),
                ..Default::default()
            },
            "androidId=123&Email=alice@example.com&Token=tok",
        )
        .unwrap();

        let result = api.list_albums().await.unwrap();
        assert!(result.scope_limited);
        assert!(result.albums.is_empty());
        assert!(result.message.unwrap().contains("does not expose remote album listing"));
    }

    #[test]
    fn test_truncate_error_body_utf8_safe() {
        let short = b"short error";
        assert_eq!(truncate_error_body(short), "short error");

        // 4095 'a's + 4-byte emoji -> boundary must back up to 4095 so valid UTF-8 <= 4096
        let mut payload = vec![b'a'; 4095];
        payload.extend_from_slice("🔥".as_bytes());
        payload.extend_from_slice(b"trailing");
        let truncated = truncate_error_body(&payload);
        assert_eq!(truncated.len(), 4095);
        assert!(truncated.bytes().all(|b| b == b'a'));
    }

    #[tokio::test]
    async fn test_album_not_found_only_on_http_404() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        // From<ApiError> for AlbumError
        assert!(matches!(
            AlbumError::from(ApiError::HttpStatus {
                status: 500,
                body: "upstream route not found".to_string(),
            }),
            AlbumError::Api(_)
        ));
        assert!(matches!(
            AlbumError::from(ApiError::HttpStatus {
                status: 404,
                body: "missing".to_string(),
            }),
            AlbumError::NotFound(_)
        ));

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/auth"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Auth=tok\nExpiry=3600\n"))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/8386163679468898444"))
            .respond_with(ResponseTemplate::new(500).set_body_string("media key not found"))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/484917746253879292"))
            .respond_with(ResponseTemplate::new(502).set_body_string("upstream route not found"))
            .mount(&server)
            .await;

        let api = Api::new(
            ApiOptions {
                account: "alice@example.com".to_string(),
                custom_endpoint_base: Some(server.uri()),
                ..Default::default()
            },
            "androidId=123&Email=alice@example.com&Token=tok",
        )
        .unwrap();

        let create_err = api
            .create_album("Trip", &["mk1".to_string()])
            .await
            .unwrap_err();
        assert!(
            matches!(create_err, AlbumError::Api(_)),
            "HTTP 500 containing 'not found' must be AlbumError::Api, got {:?}",
            create_err
        );

        let add_err = api
            .add_media_to_album("AF1Qip_valid", &["mk1".to_string()])
            .await
            .unwrap_err();
        assert!(
            matches!(add_err, AlbumError::Api(_)),
            "HTTP 502 containing 'not found' must be AlbumError::Api, got {:?}",
            add_err
        );

        let server_404 = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/auth"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Auth=tok\nExpiry=3600\n"))
            .mount(&server_404)
            .await;
        Mock::given(method("POST"))
            .and(path("/484917746253879292"))
            .respond_with(ResponseTemplate::new(404).set_body_string("album missing"))
            .mount(&server_404)
            .await;
        let api_404 = Api::new(
            ApiOptions {
                account: "alice@example.com".to_string(),
                custom_endpoint_base: Some(server_404.uri()),
                ..Default::default()
            },
            "androidId=123&Email=alice@example.com&Token=tok",
        )
        .unwrap();
        assert!(matches!(
            api_404.add_media_to_album("AF1Qip_gone", &["mk1".to_string()]).await,
            Err(AlbumError::NotFound(_))
        ));
    }

    #[test]
    fn test_api_new_rejects_empty_credentials_without_custom_endpoint() {
        let res = Api::new(
            ApiOptions {
                account: "alice@example.com".to_string(),
                custom_endpoint_base: None,
                ..Default::default()
            },
            "   ",
        );
        assert!(
            res.is_err(),
            "Api::new must reject empty auth_data unless custom_endpoint_base is set"
        );
    }

    #[tokio::test]
    async fn test_api_bearer_token_fails_without_network_after_revoke() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/auth"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Auth=should_not_fetch\nExpiry=3600\n"))
            .expect(0)
            .named("revoked_token_manager_must_not_hit_auth")
            .mount(&server)
            .await;

        let tm = TokenManager::new("alice@example.com");
        tm.set_token("initial_token".to_string(), Duration::from_secs(3600));

        let mut api = Api::new(
            ApiOptions {
                account: "alice@example.com".to_string(),
                custom_endpoint_base: Some(server.uri()),
                ..Default::default()
            },
            "androidId=123&Email=alice@example.com&Token=master_secret",
        )
        .unwrap();
        api.set_token_manager(tm.clone());

        tm.invalidate_all();

        let err = api.bearer_token().await.unwrap_err();
        assert_eq!(err, ApiError::Auth("Account token was revoked".to_string()));
        server.verify().await;
    }
}
