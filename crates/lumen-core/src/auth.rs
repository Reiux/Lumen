use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use thiserror::Error;

pub const EMBEDDED_SETUP_AUTH_ENDPOINT: &str = "https://android.clients.google.com/auth";
pub const GOOGLE_AUTH_EMAIL_HINT: &str = "oauth-token@example.com";
pub const GOOGLE_PLAY_SERVICES_SIG: &str = "38918a453d07199354f8b19af05ec6562ced5788";
pub const GOOGLE_PHOTOS_PACKAGE: &str = "com.google.android.apps.photos";
pub const GOOGLE_PHOTOS_SIG: &str = "24bb24c05e47e0aefa68a58a766179d9b613a600";
pub const GOOGLE_PHOTOS_SERVICE: &str = "oauth2:openid https://www.googleapis.com/auth/mobileapps.native https://www.googleapis.com/auth/photos.native";

#[derive(Error, Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    #[error("Token expired or rejected by Google (HTTP 401/403). Please obtain a fresh token.")]
    Unauthorized,
    #[error("Google requires browser verification for this account (NeedsBrowser).")]
    NeedsBrowser,
    #[error("This Google account has been disabled or restricted by Google.")]
    AccountDisabled,
    #[error("Invalid credential format: {0}")]
    InvalidFormat(String),
    #[error("Network error during authentication: {0}")]
    Network(String),
    #[error("Authentication failed: {0}")]
    Other(String),
}

pub fn looks_like_auth_string(val: &str) -> bool {
    let val = val.trim();
    if !val.contains('=') {
        return false;
    }
    let params: HashMap<String, String> = url::form_urlencoded::parse(val.as_bytes())
        .into_owned()
        .collect();
    params.contains_key("Email") && params.contains_key("Token")
}

pub fn normalize_oauth_token(mut val: &str) -> Result<String, AuthError> {
    val = val.trim();
    if let Some(stripped) = val.strip_prefix("oauth_token=") {
        val = stripped.trim();
    }
    let val = val.trim_matches(|c| c == ';' || c == '"' || c == '\'');
    if val.len() < 16 || val.len() > 8192 || val.contains('\r') || val.contains('\n') {
        return Err(AuthError::InvalidFormat(
            "Enter the oauth_token cookie value from Google Embedded Setup".to_string(),
        ));
    }
    Ok(val.to_string())
}

pub fn generate_android_id() -> String {
    let rand_val: u64 = rand::random::<u64>() & 0x7fffffffffffffff;
    format!("{:016x}", rand_val)
}

pub fn build_google_photos_credential(email: &str, master_token: &str, android_id: &str) -> String {
    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    serializer.extend_pairs(&[
        ("androidId", android_id),
        ("app", GOOGLE_PHOTOS_PACKAGE),
        ("callerPkg", GOOGLE_PHOTOS_PACKAGE),
        ("callerSig", GOOGLE_PHOTOS_SIG),
        ("client_sig", GOOGLE_PHOTOS_SIG),
        ("device_country", "us"),
        ("Email", email),
        ("google_play_services_version", "240913000"),
        ("lang", "en_US"),
        ("oauth2_foreground", "1"),
        ("operatorCountry", "us"),
        ("sdk_version", "33"),
        ("service", GOOGLE_PHOTOS_SERVICE),
        ("source", "android"),
        ("Token", master_token),
    ]);
    serializer.finish()
}

pub fn parse_key_value_response(body: &str) -> HashMap<String, String> {
    let mut result = HashMap::new();
    for line in body.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            result.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    result
}

pub fn classify_auth_error_message(msg: &str) -> AuthError {
    let lower = msg.to_lowercase();
    if lower.contains("badauthentication") || lower.contains("401") || lower.contains("unauthorized") {
        AuthError::Unauthorized
    } else if lower.contains("needsbrowser") {
        AuthError::NeedsBrowser
    } else if lower.contains("accountdisabled") || lower.contains("accountdeleted") || lower.contains("restricted") {
        AuthError::AccountDisabled
    } else if lower.contains("timeout") || lower.contains("connection refused") || lower.contains("no such host") {
        AuthError::Network(msg.to_string())
    } else {
        AuthError::Other(msg.to_string())
    }
}

pub struct GoogleAuthExchange {
    pub email: String,
    pub master_token: String,
}

pub async fn exchange_embedded_setup_token(
    client: &reqwest::Client,
    endpoint: &str,
    oauth_token: &str,
    android_id: &str,
) -> Result<GoogleAuthExchange, AuthError> {
    let parsed_url = url::Url::parse(endpoint.trim())
        .map_err(|e| AuthError::InvalidFormat(format!("Invalid auth endpoint URL: {}", e)))?;
    if !parsed_url.username().is_empty() || parsed_url.password().is_some() {
        return Err(AuthError::InvalidFormat(
            "Auth endpoint URL must not contain embedded credentials".to_string(),
        ));
    }
    let host = parsed_url
        .host_str()
        .ok_or_else(|| AuthError::InvalidFormat("Auth endpoint URL is missing a host".to_string()))?;
    let is_loopback = matches!(host, "127.0.0.1" | "localhost" | "[::1]");
    match parsed_url.scheme() {
        "https" => {}
        "http" if is_loopback => {}
        _ => {
            return Err(AuthError::InvalidFormat(
                "Auth endpoint URL must use https:// (or http:// on loopback for testing)".to_string(),
            ));
        }
    }

    let clean_token = normalize_oauth_token(oauth_token)?;

    let params = [
        ("accountType", "HOSTED_OR_GOOGLE"),
        ("Email", GOOGLE_AUTH_EMAIL_HINT),
        ("has_permission", "1"),
        ("add_account", "1"),
        ("ACCESS_TOKEN", "1"),
        ("Token", clean_token.as_str()),
        ("service", "ac2dm"),
        ("source", "android"),
        ("androidId", android_id),
        ("device_country", "us"),
        ("operatorCountry", "us"),
        ("lang", "en"),
        ("sdk_version", "17"),
        ("google_play_services_version", "240913000"),
        ("client_sig", GOOGLE_PLAY_SERVICES_SIG),
        ("callerSig", GOOGLE_PLAY_SERVICES_SIG),
        ("droidguard_results", "dummy123"),
    ];

    let resp = client
        .post(endpoint)
        .header("Accept-Encoding", "identity")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("User-Agent", "GoogleAuth/1.4")
        .form(&params)
        .send()
        .await
        .map_err(|e| AuthError::Network(crate::net::format_reqwest_error(&e)))?;

    let status = resp.status();
    let body_bytes = crate::net::read_response_bytes_bounded(resp, crate::net::MAX_RESPONSE_BODY_BYTES)
        .await
        .map_err(AuthError::Network)?;
    let body = String::from_utf8_lossy(&body_bytes).to_string();

    let parsed = parse_key_value_response(&body);
    if !status.is_success() {
        let sanitized = match parsed.get("Error") {
            Some(err_code) if !err_code.trim().is_empty() => {
                format!("HTTP {}: {}", status.as_u16(), err_code.trim())
            }
            _ => format!("HTTP {}", status.as_u16()),
        };
        return Err(classify_auth_error_message(&sanitized));
    }

    if let Some(err_code) = parsed.get("Error") {
        return Err(classify_auth_error_message(err_code));
    }

    let master_token = parsed
        .get("Token")
        .ok_or_else(|| AuthError::Other("response did not contain Token".to_string()))?
        .clone();
    let email = parsed
        .get("Email")
        .ok_or_else(|| AuthError::Other("response did not contain Email".to_string()))?
        .clone();

    Ok(GoogleAuthExchange {
        email,
        master_token,
    })
}

#[derive(Clone)]
pub struct TokenManager {
    account_email: String,
    inner: Arc<RwLock<TokenState>>,
    refresh_lock: Arc<tokio::sync::Mutex<()>>,
    revoked: Arc<AtomicBool>,
}

struct TokenState {
    access_token: String,
    expires_at: SystemTime,
}

impl TokenManager {
    pub fn new(account_email: impl Into<String>) -> Self {
        Self {
            account_email: account_email.into(),
            inner: Arc::new(RwLock::new(TokenState {
                access_token: String::new(),
                expires_at: UNIX_EPOCH,
            })),
            refresh_lock: Arc::new(tokio::sync::Mutex::new(())),
            revoked: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn is_revoked(&self) -> bool {
        self.revoked.load(Ordering::SeqCst)
    }

    pub fn refresh_lock(&self) -> &Arc<tokio::sync::Mutex<()>> {
        &self.refresh_lock
    }

    pub fn account_email(&self) -> &str {
        &self.account_email
    }

    pub fn get_cached_token(&self) -> Option<String> {
        if self.is_revoked() {
            return None;
        }
        let state = self.inner.read().ok()?;
        if state.access_token.is_empty() {
            return None;
        }
        // Valid only if there are at least 5 minutes remaining before expiry
        let safety_margin = Duration::from_secs(300);
        if SystemTime::now() + safety_margin < state.expires_at {
            Some(state.access_token.clone())
        } else {
            None
        }
    }

    pub fn set_token(&self, token: String, expires_in: Duration) {
        if let Ok(mut state) = self.inner.write() {
            if self.revoked.load(Ordering::SeqCst) {
                return;
            }
            state.access_token = token;
            state.expires_at = SystemTime::now()
                .checked_add(expires_in)
                .unwrap_or_else(|| SystemTime::now() + Duration::from_secs(3600));
        }
    }

    pub fn invalidate(&self) {
        if let Ok(mut state) = self.inner.write() {
            let len = state.access_token.len();
            if len > 0 {
                state.access_token.replace_range(.., &"0".repeat(len));
            }
            state.access_token.clear();
            state.expires_at = UNIX_EPOCH;
        }
    }

    /// Invalidates all cached auth state for this account unconditionally and marks it revoked.
    pub fn invalidate_all(&self) {
        self.revoked.store(true, Ordering::SeqCst);
        self.invalidate();
    }

    /// Invalidates the cached token only if it still equals `token`, preventing a stale
    /// 401/403 from an older request from wiping out a concurrently refreshed token.
    pub fn invalidate_if_matches(&self, token: &str) {
        if let Ok(mut state) = self.inner.write() {
            if state.access_token == token {
                let len = state.access_token.len();
                if len > 0 {
                    state.access_token.replace_range(.., &"0".repeat(len));
                }
                state.access_token.clear();
                state.expires_at = UNIX_EPOCH;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_looks_like_auth_string() {
        assert!(looks_like_auth_string("Email=user@gmail.com&Token=secret_token&androidId=123"));
        assert!(!looks_like_auth_string("oauth_token=ya29.sample"));
        assert!(!looks_like_auth_string("user@gmail.com"));
    }

    #[test]
    fn test_normalize_oauth_token() {
        assert_eq!(
            normalize_oauth_token("oauth_token=1234567890abcdef;").unwrap(),
            "1234567890abcdef"
        );
        assert!(normalize_oauth_token("too_short").is_err());
    }

    #[test]
    fn test_token_manager_expiry_and_invalidation() {
        let tm = TokenManager::new("test@example.com");
        assert!(tm.get_cached_token().is_none());

        // Set token with 10 minutes expiry (> 5 min margin)
        tm.set_token("token_123".to_string(), Duration::from_secs(600));
        assert_eq!(tm.get_cached_token(), Some("token_123".to_string()));

        // Invalidate
        tm.invalidate();
        assert!(tm.get_cached_token().is_none());

        // Token with 2 minutes expiry (< 5 min margin) should be treated as expired
        tm.set_token("token_short".to_string(), Duration::from_secs(120));
        assert!(tm.get_cached_token().is_none());
    }

    #[test]
    fn test_token_manager_invalidate_all_revokes_clones_and_blocks_set_token() {
        let tm = TokenManager::new("revoked@example.com");
        let clone = tm.clone();
        assert!(!tm.is_revoked());
        assert!(!clone.is_revoked());

        tm.set_token("active_token".to_string(), Duration::from_secs(3600));
        assert_eq!(clone.get_cached_token().as_deref(), Some("active_token"));

        tm.invalidate_all();
        assert!(tm.is_revoked());
        assert!(clone.is_revoked());
        assert!(tm.get_cached_token().is_none());
        assert!(clone.get_cached_token().is_none());

        // Subsequent set_token on any clone must be a no-op
        clone.set_token("resurrected_token".to_string(), Duration::from_secs(3600));
        assert!(clone.is_revoked());
        assert!(clone.get_cached_token().is_none());
        assert!(tm.get_cached_token().is_none());
    }
}
