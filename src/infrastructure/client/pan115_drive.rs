use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::Path,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use base64::{Engine, engine::general_purpose};
use reqwest::{Response, StatusCode};
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, RwLock};

use super::{RequestError, RequestResult, http::UA_VALUE, sanitize_error_message};

pub const DEFAULT_PAN115_CLIENT_ID: &str = "100197303";
pub const DEFAULT_QR_APP: &str = "alipaymini";

const PASSPORT_API_BASE: &str = "https://passportapi.115.com";
const QRCODE_API_BASE: &str = "https://qrcodeapi.115.com";
const PRO_API_BASE: &str = "https://proapi.115.com";
const WEB_API_BASE: &str = "https://115cdn.com";

const OPEN_API_TOKEN_CACHE_FILE: &str = "open_api_token.json";
const WEB_SESSION_CACHE_FILE: &str = "web_session.json";
const TOKEN_REFRESH_MARGIN_SECS: i64 = 120;

static PAN115_HTTP_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .expect("failed to create pan115 http client")
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pan115BaseUrls {
    pub passport_base: String,
    pub qrcode_base: String,
    pub pro_api_base: String,
    pub web_api_base: String,
}

impl Default for Pan115BaseUrls {
    fn default() -> Self {
        Self {
            passport_base: PASSPORT_API_BASE.to_owned(),
            qrcode_base: QRCODE_API_BASE.to_owned(),
            pro_api_base: PRO_API_BASE.to_owned(),
            web_api_base: WEB_API_BASE.to_owned(),
        }
    }
}

impl Pan115BaseUrls {
    fn normalized(mut self) -> Self {
        self.passport_base = self.passport_base.trim_end_matches('/').to_owned();
        self.qrcode_base = self.qrcode_base.trim_end_matches('/').to_owned();
        self.pro_api_base = self.pro_api_base.trim_end_matches('/').to_owned();
        self.web_api_base = self.web_api_base.trim_end_matches('/').to_owned();
        self
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Credentials {
    client_id: String,
    refresh_token: String,
    cookie: String,
}

impl Credentials {
    fn effective_client_id(&self) -> &str {
        let trimmed = self.client_id.trim();
        if trimmed.is_empty() {
            DEFAULT_PAN115_CLIENT_ID
        } else {
            trimmed
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedOpenApiToken {
    access_token: String,
    refresh_token: String,
    #[serde(default)]
    source_refresh_token: String,
    #[serde(with = "time::serde::rfc3339")]
    expired_at: time::OffsetDateTime,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedWebSession {
    cookie: String,
    #[serde(default, with = "time::serde::rfc3339::option")]
    updated_at: Option<time::OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pan115AuthStateSnapshot {
    pub credentials_configured: bool,
    pub access_token_present: bool,
    pub expires_at: Option<time::OffsetDateTime>,
    pub has_refresh_token: bool,
    pub has_cookie: bool,
    pub is_expired: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pan115QrToken {
    pub uid: String,
    pub time: i64,
    pub sign: String,
    pub qrcode: String,
    pub code_verifier: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pan115QrPollStatus {
    Waiting,
    Scanned,
    Confirmed,
    Expired,
    Canceled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pan115UserInfo {
    pub user_id: String,
    pub user_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pan115File {
    pub file_id: String,
    pub parent_id: String,
    pub file_name: String,
    pub is_dir: bool,
    pub size: u64,
    pub sha1: String,
    pub pick_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pan115FileInfo {
    pub file_id: String,
    pub file_name: String,
    pub is_dir: bool,
    pub size: u64,
    pub sha1: String,
    pub pick_code: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pan115QrAuthMode {
    Hybrid,
    OpenApiOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pan115QrSessionStart {
    pub session_id: String,
    pub mode: Pan115QrAuthMode,
    pub qrcode_url: String,
    pub expires_in: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pan115QrSessionOutcome {
    Waiting,
    Scanned,
    Confirmed {
        mode: Pan115QrAuthMode,
        has_cookie: bool,
    },
    FallbackPkce {
        qrcode_url: String,
        error: String,
    },
    Expired,
    Canceled,
}

#[derive(Debug, Clone)]
enum QrSessionPhase {
    HybridCookie(Pan115QrToken),
    OpenApiPkce(Pan115QrToken),
    Failed(String),
}

#[derive(Debug, Clone)]
struct ActiveQrSession {
    phase: QrSessionPhase,
    started_at: time::OffsetDateTime,
    expires_in: i64,
    completed: Option<Pan115QrSessionOutcome>,
}

impl ActiveQrSession {
    fn is_expired(&self) -> bool {
        (self.started_at + time::Duration::seconds(self.expires_in))
            <= time::OffsetDateTime::now_utc()
    }
}

#[derive(Debug, Clone)]
pub struct Pan115DriveClient {
    credentials: Arc<Credentials>,
    cache_dir: String,
    bases: Pan115BaseUrls,
    token: Arc<RwLock<Option<CachedOpenApiToken>>>,
    web_session: Arc<RwLock<Option<CachedWebSession>>>,
    has_cookie: Arc<AtomicBool>,
    manual_cookie_invalidated: Arc<AtomicBool>,
    refresh_lock: Arc<Mutex<()>>,
    delete_lock: Arc<Mutex<()>>,
    auth_generation: Arc<AtomicU64>,
    persist_token_cache: Arc<AtomicBool>,
    min_web_request_interval: Duration,
    last_web_request: Arc<Mutex<Option<tokio::time::Instant>>>,
    qr_sessions: Arc<Mutex<HashMap<String, Arc<Mutex<ActiveQrSession>>>>>,
    qr_seq: Arc<AtomicU64>,
}

impl Default for Pan115DriveClient {
    fn default() -> Self {
        Self::new("", "", "", "")
    }
}

impl Pan115DriveClient {
    pub fn new(client_id: &str, refresh_token: &str, cookie: &str, cache_dir: &str) -> Self {
        Self::with_bases(
            client_id,
            refresh_token,
            cookie,
            cache_dir,
            Pan115BaseUrls::default(),
        )
    }

    pub fn with_bases(
        client_id: &str,
        refresh_token: &str,
        cookie: &str,
        cache_dir: &str,
        bases: Pan115BaseUrls,
    ) -> Self {
        let trimmed_cookie = cookie.trim().to_owned();
        let disk_web_present = if trimmed_cookie.is_empty() && !cache_dir.is_empty() {
            read_json_cache_file::<CachedWebSession>(cache_dir, WEB_SESSION_CACHE_FILE)
                .ok()
                .flatten()
                .is_some_and(|session| !session.cookie.trim().is_empty())
        } else {
            false
        };
        let has_cookie = !trimmed_cookie.is_empty() || disk_web_present;

        Self {
            credentials: Arc::new(Credentials {
                client_id: client_id.trim().to_owned(),
                refresh_token: refresh_token.trim().to_owned(),
                cookie: trimmed_cookie,
            }),
            cache_dir: cache_dir.to_owned(),
            bases: bases.normalized(),
            token: Arc::new(RwLock::new(None)),
            web_session: Arc::new(RwLock::new(None)),
            has_cookie: Arc::new(AtomicBool::new(has_cookie)),
            manual_cookie_invalidated: Arc::new(AtomicBool::new(false)),
            refresh_lock: Arc::new(Mutex::new(())),
            delete_lock: Arc::new(Mutex::new(())),
            auth_generation: Arc::new(AtomicU64::new(0)),
            persist_token_cache: Arc::new(AtomicBool::new(true)),
            min_web_request_interval: Duration::ZERO,
            last_web_request: Arc::new(Mutex::new(None)),
            qr_sessions: Arc::new(Mutex::new(HashMap::new())),
            qr_seq: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn with_web_request_interval(mut self, interval: Duration) -> Self {
        self.min_web_request_interval = interval;
        self
    }

    pub fn identity_differs(&self, client_id: &str, refresh_token: &str) -> bool {
        let next_client = {
            let trimmed = client_id.trim();
            if trimmed.is_empty() {
                DEFAULT_PAN115_CLIENT_ID
            } else {
                trimmed
            }
        };
        self.credentials.effective_client_id() != next_client
            || self.credentials.refresh_token.trim() != refresh_token.trim()
    }

    pub fn clone_with_web_request_interval(&self, interval: Duration) -> Self {
        let mut next = self.clone();
        next.min_web_request_interval = interval;
        next
    }

    pub fn clone_with_cookie(&self, cookie: &str) -> Self {
        let mut next = (*self.credentials).clone();
        next.cookie = cookie.trim().to_owned();
        let cookie_changed = next.cookie != self.credentials.cookie;
        let (has_cookie, manual_cookie_invalidated) = if cookie_changed {
            let disk_web_present = if next.cookie.is_empty() && !self.cache_dir.is_empty() {
                read_json_cache_file::<CachedWebSession>(&self.cache_dir, WEB_SESSION_CACHE_FILE)
                    .ok()
                    .flatten()
                    .is_some_and(|session| !session.cookie.trim().is_empty())
            } else {
                false
            };
            (
                Arc::new(AtomicBool::new(!next.cookie.is_empty() || disk_web_present)),
                Arc::new(AtomicBool::new(false)),
            )
        } else {
            (
                self.has_cookie.clone(),
                self.manual_cookie_invalidated.clone(),
            )
        };
        Self {
            credentials: Arc::new(next),
            cache_dir: self.cache_dir.clone(),
            bases: self.bases.clone(),
            token: self.token.clone(),
            web_session: self.web_session.clone(),
            has_cookie,
            manual_cookie_invalidated,
            refresh_lock: self.refresh_lock.clone(),
            delete_lock: self.delete_lock.clone(),
            auth_generation: self.auth_generation.clone(),
            persist_token_cache: self.persist_token_cache.clone(),
            min_web_request_interval: self.min_web_request_interval,
            last_web_request: self.last_web_request.clone(),
            qr_sessions: self.qr_sessions.clone(),
            qr_seq: self.qr_seq.clone(),
        }
    }

    pub fn clone_fresh_with_credentials(
        &self,
        client_id: &str,
        refresh_token: &str,
        cookie: &str,
    ) -> Self {
        Self::with_bases(
            client_id,
            refresh_token,
            cookie,
            &self.cache_dir,
            self.bases.clone(),
        )
        .with_web_request_interval(self.min_web_request_interval)
    }

    pub fn has_cookie_sync(&self) -> bool {
        self.has_cookie.load(Ordering::SeqCst)
    }

    pub async fn clear_token_cache(&self) -> RequestResult<()> {
        {
            let mut guard = self.token.write().await;
            self.auth_generation.fetch_add(1, Ordering::SeqCst);
            *guard = None;
        }
        {
            let mut web_guard = self.web_session.write().await;
            *web_guard = None;
        }
        self.qr_sessions.lock().await.clear();
        self.manual_cookie_invalidated
            .store(false, Ordering::SeqCst);
        self.has_cookie
            .store(!self.credentials.cookie.trim().is_empty(), Ordering::SeqCst);
        remove_cache_file(&self.cache_dir, OPEN_API_TOKEN_CACHE_FILE);
        remove_cache_file(&self.cache_dir, WEB_SESSION_CACHE_FILE);
        Ok(())
    }

    /// Invalidates only the web cookie session (`web_session.json`), leaving OpenAPI tokens intact.
    pub async fn invalidate_web_session(&self) {
        let mut guard = self.web_session.write().await;
        *guard = None;
        if !self.credentials.cookie.trim().is_empty() {
            self.manual_cookie_invalidated.store(true, Ordering::SeqCst);
        }
        self.has_cookie.store(false, Ordering::SeqCst);
        remove_cache_file(&self.cache_dir, WEB_SESSION_CACHE_FILE);
    }

    pub async fn detach_token_cache(&self) {
        let _guard = self.token.write().await;
        self.persist_token_cache.store(false, Ordering::SeqCst);
        self.auth_generation.fetch_add(1, Ordering::SeqCst);
        remove_cache_file(&self.cache_dir, OPEN_API_TOKEN_CACHE_FILE);
    }

    pub async fn detach_drive_caches(&self) {
        self.detach_token_cache().await;
        let mut web_guard = self.web_session.write().await;
        *web_guard = None;
        self.has_cookie.store(false, Ordering::SeqCst);
        remove_cache_file(&self.cache_dir, WEB_SESSION_CACHE_FILE);
    }

    pub async fn inspect_auth_state(&self) -> Pan115AuthStateSnapshot {
        let (mem_token, disk_token) = self.read_mem_and_disk_tokens().await;
        let has_valid_access = |tok: &CachedOpenApiToken| {
            !tok.access_token.trim().is_empty() && !is_token_expired(tok)
        };

        let token = match (mem_token, disk_token) {
            (Some(mem), _) if has_valid_access(&mem) => Some(mem),
            (_, Some(disk)) if has_valid_access(&disk) => Some(disk),
            (Some(mem), _) if !mem.access_token.trim().is_empty() => Some(mem),
            (_, Some(disk)) => Some(disk),
            (Some(mem), None) => Some(mem),
            (None, None) => None,
        };

        let effective_cookie = self.effective_cookie().await;
        let has_cookie = effective_cookie.is_some();
        self.has_cookie.store(has_cookie, Ordering::SeqCst);

        let has_manual_rt = !self.credentials.refresh_token.trim().is_empty();
        let has_cached_rt = token
            .as_ref()
            .is_some_and(|t| !t.refresh_token.trim().is_empty());
        let has_refresh_token = has_manual_rt || has_cached_rt;
        let credentials_configured = has_refresh_token
            || token
                .as_ref()
                .is_some_and(|t| !t.access_token.trim().is_empty());

        match token {
            Some(tok) if !tok.access_token.trim().is_empty() => Pan115AuthStateSnapshot {
                credentials_configured,
                access_token_present: true,
                expires_at: Some(tok.expired_at),
                has_refresh_token,
                has_cookie,
                is_expired: is_token_expired(&tok),
            },
            _ => Pan115AuthStateSnapshot {
                credentials_configured,
                access_token_present: false,
                expires_at: None,
                has_refresh_token,
                has_cookie,
                is_expired: false,
            },
        }
    }

    pub async fn redact_sensitive(&self, text: &str) -> String {
        let (mem_token, disk_token) = self.read_mem_and_disk_tokens().await;
        let web_cookie = self.effective_cookie().await;
        let mut owned_secrets = Vec::new();
        if !self.credentials.refresh_token.trim().is_empty() {
            owned_secrets.push(self.credentials.refresh_token.clone());
        }
        if !self.credentials.cookie.trim().is_empty() {
            owned_secrets.push(self.credentials.cookie.clone());
        }
        if let Some(cookie) = web_cookie {
            owned_secrets.push(cookie);
        }
        for tok in [mem_token, disk_token].into_iter().flatten() {
            if !tok.access_token.trim().is_empty() {
                owned_secrets.push(tok.access_token);
            }
            if !tok.refresh_token.trim().is_empty() {
                owned_secrets.push(tok.refresh_token);
            }
        }
        let refs: Vec<&str> = owned_secrets.iter().map(String::as_str).collect();
        let mut sanitized = sanitize_error_message(text, &refs);
        for key in ["UID", "CID", "SEID", "KID"] {
            super::redact_query_param_value(&mut sanitized, key);
        }
        sanitized
    }

    pub async fn effective_cookie(&self) -> Option<String> {
        let manual = self.credentials.cookie.trim();
        if !manual.is_empty() && !self.manual_cookie_invalidated.load(Ordering::SeqCst) {
            return Some(manual.to_owned());
        }

        if let Some(cached) = self.web_session.read().await.as_ref()
            && !cached.cookie.trim().is_empty()
        {
            return Some(cached.cookie.clone());
        }

        if self.persist_token_cache.load(Ordering::SeqCst)
            && let Ok(Some(disk)) =
                read_json_cache_file::<CachedWebSession>(&self.cache_dir, WEB_SESSION_CACHE_FILE)
            && !disk.cookie.trim().is_empty()
        {
            let mut guard = self.web_session.write().await;
            *guard = Some(disk.clone());
            self.has_cookie.store(true, Ordering::SeqCst);
            return Some(disk.cookie);
        }

        None
    }

    pub async fn save_web_session(&self, cookie: &str) -> RequestResult<()> {
        let trimmed = cookie.trim();
        if trimmed.is_empty() {
            return Err(RequestError::BadRequest(
                "pan115 web session cookie cannot be empty".to_owned(),
            ));
        }
        let session = CachedWebSession {
            cookie: trimmed.to_owned(),
            updated_at: Some(time::OffsetDateTime::now_utc()),
        };
        if self.persist_token_cache.load(Ordering::SeqCst) && !self.cache_dir.is_empty() {
            write_json_cache_file(&self.cache_dir, WEB_SESSION_CACHE_FILE, &session)?;
        }
        let mut guard = self.web_session.write().await;
        *guard = Some(session);
        self.has_cookie.store(true, Ordering::SeqCst);
        Ok(())
    }

    async fn read_mem_and_disk_tokens(
        &self,
    ) -> (Option<CachedOpenApiToken>, Option<CachedOpenApiToken>) {
        let mem_token = self.token.read().await.clone();
        let disk_token = if self.persist_token_cache.load(Ordering::SeqCst)
            && !self.cache_dir.is_empty()
        {
            read_json_cache_file::<CachedOpenApiToken>(&self.cache_dir, OPEN_API_TOKEN_CACHE_FILE)
                .ok()
                .flatten()
        } else {
            None
        };
        (mem_token, disk_token)
    }

    #[cfg(test)]
    pub(crate) async fn set_open_api_token_for_test(
        &self,
        access_token: &str,
        refresh_token: &str,
        expired_at: time::OffsetDateTime,
    ) {
        let cached = CachedOpenApiToken {
            access_token: access_token.to_owned(),
            refresh_token: refresh_token.to_owned(),
            source_refresh_token: self.credentials.refresh_token.clone(),
            expired_at,
        };
        let mut guard = self.token.write().await;
        *guard = Some(cached);
    }

    async fn persist_open_api_token(&self, cached: CachedOpenApiToken) -> RequestResult<()> {
        let generation = self.auth_generation.load(Ordering::SeqCst);
        let mut guard = self.token.write().await;
        if self.auth_generation.load(Ordering::SeqCst) == generation
            && self.persist_token_cache.load(Ordering::SeqCst)
            && !self.cache_dir.is_empty()
        {
            write_json_cache_file(&self.cache_dir, OPEN_API_TOKEN_CACHE_FILE, &cached)?;
        }
        *guard = Some(cached);
        Ok(())
    }

    async fn latest_refresh_token_candidate(&self) -> Option<String> {
        let (mem, disk) = self.read_mem_and_disk_tokens().await;
        let manual = self.credentials.refresh_token.trim();

        if let Some(tok) = mem.as_ref()
            && !tok.refresh_token.trim().is_empty()
        {
            return Some(tok.refresh_token.clone());
        }
        if let Some(tok) = disk.as_ref()
            && !tok.refresh_token.trim().is_empty()
            && (manual.is_empty()
                || tok.source_refresh_token.trim().is_empty()
                || tok.source_refresh_token.trim() == manual)
        {
            return Some(tok.refresh_token.clone());
        }
        if !manual.is_empty() {
            return Some(manual.to_owned());
        }
        None
    }

    pub async fn get_access_token(&self) -> RequestResult<String> {
        Ok(self.get_access_token_with_gen().await?.0)
    }

    async fn get_access_token_with_gen(&self) -> RequestResult<(String, u64)> {
        {
            let generation = self.auth_generation.load(Ordering::SeqCst);
            let guard = self.token.read().await;
            if let Some(t) = guard.as_ref()
                && !is_token_expired(t)
                && !t.access_token.trim().is_empty()
            {
                return Ok((t.access_token.clone(), generation));
            }
        }

        let _refresh_guard = self.refresh_lock.lock().await;
        let generation = self.auth_generation.load(Ordering::SeqCst);
        let persist = self.persist_token_cache.load(Ordering::SeqCst);

        {
            let guard = self.token.read().await;
            if let Some(t) = guard.as_ref()
                && !is_token_expired(t)
                && !t.access_token.trim().is_empty()
            {
                return Ok((t.access_token.clone(), generation));
            }
        }

        if persist
            && !self.cache_dir.is_empty()
            && let Ok(Some(disk)) = read_json_cache_file::<CachedOpenApiToken>(
                &self.cache_dir,
                OPEN_API_TOKEN_CACHE_FILE,
            )
            && !is_token_expired(&disk)
            && !disk.access_token.trim().is_empty()
        {
            let mut guard = self.token.write().await;
            *guard = Some(disk.clone());
            return Ok((disk.access_token, generation));
        }

        let rt = self
            .latest_refresh_token_candidate()
            .await
            .ok_or(RequestError::Unauthorized)?;
        let refreshed = self.refresh_open_api_token_request(&rt).await?;
        self.store_refreshed_token_locked(generation, persist, refreshed)
            .await
    }

    pub async fn force_refresh(&self) -> RequestResult<String> {
        let _refresh_guard = self.refresh_lock.lock().await;
        let generation = self.auth_generation.load(Ordering::SeqCst);
        let persist = self.persist_token_cache.load(Ordering::SeqCst);
        let rt = self
            .latest_refresh_token_candidate()
            .await
            .ok_or(RequestError::Unauthorized)?;
        let refreshed = self.refresh_open_api_token_request(&rt).await?;
        let (access_token, _) = self
            .store_refreshed_token_locked(generation, persist, refreshed)
            .await?;
        Ok(access_token)
    }

    async fn refresh_after_auth_failure(&self, failed_generation: u64) -> RequestResult<String> {
        let _refresh_guard = self.refresh_lock.lock().await;
        let current_generation = self.auth_generation.load(Ordering::SeqCst);
        if current_generation != failed_generation
            && let Some(t) = self.token.read().await.as_ref()
            && !is_token_expired(t)
            && !t.access_token.trim().is_empty()
        {
            return Ok(t.access_token.clone());
        }

        let rt = self
            .latest_refresh_token_candidate()
            .await
            .ok_or(RequestError::Unauthorized)?;
        let persist = self.persist_token_cache.load(Ordering::SeqCst);
        let refreshed = self.refresh_open_api_token_request(&rt).await?;
        Ok(self
            .store_refreshed_token_locked(current_generation, persist, refreshed)
            .await?
            .0)
    }

    async fn store_refreshed_token_locked(
        &self,
        expected_generation: u64,
        persist: bool,
        refreshed: CachedOpenApiToken,
    ) -> RequestResult<(String, u64)> {
        let new_gen = self.auth_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let mut guard = self.token.write().await;
        let still_active = self.persist_token_cache.load(Ordering::SeqCst)
            && persist
            && new_gen > expected_generation;
        if still_active && !self.cache_dir.is_empty() {
            write_json_cache_file(&self.cache_dir, OPEN_API_TOKEN_CACHE_FILE, &refreshed)?;
        }
        let access_token = refreshed.access_token.clone();
        *guard = Some(refreshed);
        Ok((access_token, new_gen))
    }

    async fn clear_open_api_token_on_terminal_auth_error(&self) {
        let mut guard = self.token.write().await;
        self.auth_generation.fetch_add(1, Ordering::SeqCst);
        *guard = None;
        if self.persist_token_cache.load(Ordering::SeqCst) {
            remove_cache_file(&self.cache_dir, OPEN_API_TOKEN_CACHE_FILE);
        }
    }

    async fn refresh_open_api_token_request(
        &self,
        refresh_token: &str,
    ) -> RequestResult<CachedOpenApiToken> {
        let url = format!("{}/open/refreshToken", self.bases.passport_base);
        let resp = PAN115_HTTP_CLIENT
            .post(&url)
            .header("user-agent", UA_VALUE)
            .header("accept", "application/json")
            .form(&[("refresh_token", refresh_token)])
            .send()
            .await
            .map_err(|e| map_reqwest_error(&url, e, &[refresh_token]))?;

        let token_data = decode_envelope::<TokenDataResp>(resp, &url, &[refresh_token]).await;
        match token_data {
            Ok(data) => Ok(build_cached_open_api_token(
                data,
                &self.credentials.refresh_token,
            )?),
            Err(err @ RequestError::Unauthorized) => {
                self.clear_open_api_token_on_terminal_auth_error().await;
                Err(err)
            }
            Err(err) => Err(err),
        }
    }

    pub async fn start_cookie_qr(&self, app: Option<&str>) -> RequestResult<Pan115QrToken> {
        let app_name = app
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_QR_APP);
        let url = format!("{}/api/1.0/{app_name}/1.0/token/", self.bases.qrcode_base);
        let resp = PAN115_HTTP_CLIENT
            .get(&url)
            .header("user-agent", UA_VALUE)
            .header("accept", "application/json")
            .send()
            .await
            .map_err(|e| map_reqwest_error(&url, e, &[]))?;
        let data: QrTokenData = decode_envelope(resp, &url, &[]).await?;
        if data.uid.trim().is_empty() || data.qrcode.trim().is_empty() {
            return Err(RequestError::Other(
                "pan115 cookie qr response missing uid or qrcode".to_owned(),
            ));
        }
        Ok(Pan115QrToken {
            uid: data.uid,
            time: data.time,
            sign: data.sign,
            qrcode: data.qrcode,
            code_verifier: None,
        })
    }

    pub async fn start_pkce_qr(&self) -> RequestResult<Pan115QrToken> {
        let code_verifier = generate_pkce_verifier();
        let digest = Sha256::digest(code_verifier.as_bytes());
        let code_challenge = general_purpose::STANDARD.encode(digest);
        let url = format!("{}/open/authDeviceCode", self.bases.passport_base);
        let client_id = self.credentials.effective_client_id().to_owned();

        let resp = PAN115_HTTP_CLIENT
            .post(&url)
            .header("user-agent", UA_VALUE)
            .header("accept", "application/json")
            .form(&[
                ("client_id", client_id.as_str()),
                ("code_challenge", code_challenge.as_str()),
                ("code_challenge_method", "sha256"),
            ])
            .send()
            .await
            .map_err(|e| map_reqwest_error(&url, e, &[&code_verifier]))?;
        let data: QrTokenData = decode_envelope(resp, &url, &[&code_verifier]).await?;
        if data.uid.trim().is_empty() || data.qrcode.trim().is_empty() {
            return Err(RequestError::Other(
                "pan115 pkce qr response missing uid or qrcode".to_owned(),
            ));
        }
        Ok(Pan115QrToken {
            uid: data.uid,
            time: data.time,
            sign: data.sign,
            qrcode: data.qrcode,
            code_verifier: Some(code_verifier),
        })
    }

    pub async fn poll_qr_status(
        &self,
        uid: &str,
        time_val: i64,
        sign: &str,
    ) -> RequestResult<Pan115QrPollStatus> {
        let url = format!("{}/get/status/", self.bases.qrcode_base);
        let time_str = time_val.to_string();
        let resp = PAN115_HTTP_CLIENT
            .get(&url)
            .query(&[("uid", uid), ("time", time_str.as_str()), ("sign", sign)])
            .header("user-agent", UA_VALUE)
            .header("accept", "application/json")
            .send()
            .await
            .map_err(|e| map_reqwest_error(&url, e, &[]))?;

        let status_code = resp.status();
        let payload = resp
            .text()
            .await
            .map_err(|e| map_reqwest_error(&url, e, &[]))?;
        if !status_code.is_success() {
            return Err(map_http_status_error(status_code, &url, &payload, &[]));
        }

        let env: RawEnvelope = serde_json::from_str(&payload).map_err(|e| {
            RequestError::Other(format!(
                "decode pan115 qr status failed: {e}, payload: {payload}"
            ))
        })?;
        if !env.state.as_bool() {
            let code = env.effective_code();
            if matches!(code, 40199002 | -1) {
                return Ok(Pan115QrPollStatus::Expired);
            }
            return Err(map_pan115_api_code(code, &env.effective_message()));
        }

        let status = match &env.data {
            None => 0,
            Some(Value::Array(arr)) if arr.is_empty() => 0,
            Some(Value::Null) => 0,
            Some(Value::Object(obj)) => obj.get("status").and_then(value_as_i64).unwrap_or(0),
            Some(other) => {
                return Err(RequestError::Other(format!(
                    "unexpected pan115 qr status payload: {other}"
                )));
            }
        };

        Ok(match status {
            0 => Pan115QrPollStatus::Waiting,
            1 => Pan115QrPollStatus::Scanned,
            2 => Pan115QrPollStatus::Confirmed,
            -1 => Pan115QrPollStatus::Expired,
            -2 => Pan115QrPollStatus::Canceled,
            other => {
                return Err(RequestError::Other(format!(
                    "unknown pan115 qr status value: {other}"
                )));
            }
        })
    }

    pub async fn exchange_cookie_qr(&self, uid: &str, app: Option<&str>) -> RequestResult<String> {
        let app_name = app
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_QR_APP);
        let url = format!(
            "{}/app/1.0/{app_name}/1.0/login/qrcode/",
            self.bases.qrcode_base
        );
        let resp = PAN115_HTTP_CLIENT
            .post(&url)
            .header("user-agent", UA_VALUE)
            .header("accept", "application/json")
            .form(&[("account", uid)])
            .send()
            .await
            .map_err(|e| map_reqwest_error(&url, e, &[]))?;

        let data: QrCookieLoginData = decode_envelope(resp, &url, &[]).await?;
        let cookie_str = format_cookie_map(&data.cookie)?;
        self.save_web_session(&cookie_str).await?;
        Ok(cookie_str)
    }

    pub async fn auto_confirm_pkce_with_cookie(
        &self,
        open_uid: &str,
        cookie: &str,
    ) -> RequestResult<()> {
        let trimmed_cookie = cookie.trim();
        if trimmed_cookie.is_empty() {
            return Err(RequestError::Unauthorized);
        }

        let prompt_url = format!("{}/api/2.0/prompt.php", self.bases.qrcode_base);
        let prompt_resp = PAN115_HTTP_CLIENT
            .get(&prompt_url)
            .query(&[("uid", open_uid)])
            .header("user-agent", UA_VALUE)
            .header("cookie", trimmed_cookie)
            .header("accept", "application/json")
            .send()
            .await
            .map_err(|e| map_reqwest_error(&prompt_url, e, &[trimmed_cookie]))?;
        let _: Value =
            decode_envelope_allowing_empty(prompt_resp, &prompt_url, &[trimmed_cookie]).await?;

        let slogin_url = format!("{}/api/2.0/slogin.php", self.bases.qrcode_base);
        let slogin_resp = PAN115_HTTP_CLIENT
            .get(&slogin_url)
            .query(&[("key", open_uid), ("uid", open_uid), ("client", "0")])
            .header("user-agent", UA_VALUE)
            .header("cookie", trimmed_cookie)
            .header("accept", "application/json")
            .send()
            .await
            .map_err(|e| map_reqwest_error(&slogin_url, e, &[trimmed_cookie]))?;
        let _: Value =
            decode_envelope_allowing_empty(slogin_resp, &slogin_url, &[trimmed_cookie]).await?;
        Ok(())
    }

    pub async fn exchange_pkce_qr(&self, uid: &str, code_verifier: &str) -> RequestResult<()> {
        let url = format!("{}/open/deviceCodeToToken", self.bases.passport_base);
        let resp = PAN115_HTTP_CLIENT
            .post(&url)
            .header("user-agent", UA_VALUE)
            .header("accept", "application/json")
            .form(&[("uid", uid), ("code_verifier", code_verifier)])
            .send()
            .await
            .map_err(|e| map_reqwest_error(&url, e, &[code_verifier]))?;
        let data: TokenDataResp = decode_envelope(resp, &url, &[code_verifier]).await?;
        let cached = build_cached_open_api_token(data, "")?;
        self.persist_open_api_token(cached).await?;
        self.auth_generation.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    pub async fn start_qr_session(
        &self,
        openapi_only: bool,
    ) -> RequestResult<Pan115QrSessionStart> {
        let (mode, phase, qrcode_url) = if openapi_only {
            let pkce = self.start_pkce_qr().await?;
            let qr = pkce.qrcode.clone();
            (
                Pan115QrAuthMode::OpenApiOnly,
                QrSessionPhase::OpenApiPkce(pkce),
                qr,
            )
        } else {
            let cookie_qr = self.start_cookie_qr(None).await?;
            let qr = cookie_qr.qrcode.clone();
            (
                Pan115QrAuthMode::Hybrid,
                QrSessionPhase::HybridCookie(cookie_qr),
                qr,
            )
        };

        let expires_in = 300i64;
        let seq = self.qr_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let now = time::OffsetDateTime::now_utc();
        let session_id = format!("qr115-{seq}-{}", now.unix_timestamp());
        let entry = Arc::new(Mutex::new(ActiveQrSession {
            phase,
            started_at: now,
            expires_in,
            completed: None,
        }));

        let mut sessions = self.qr_sessions.lock().await;
        if sessions.len() >= 32 {
            let cutoff = now - time::Duration::minutes(15);
            let mut expired_keys = Vec::new();
            for (k, v) in sessions.iter() {
                if let Ok(g) = v.try_lock()
                    && g.started_at < cutoff
                {
                    expired_keys.push(k.clone());
                }
            }
            for k in expired_keys {
                sessions.remove(&k);
            }
        }
        sessions.insert(session_id.clone(), entry);

        Ok(Pan115QrSessionStart {
            session_id,
            mode,
            qrcode_url,
            expires_in,
        })
    }

    pub async fn poll_qr_session(&self, session_id: &str) -> RequestResult<Pan115QrSessionOutcome> {
        let entry = self
            .qr_sessions
            .lock()
            .await
            .get(session_id)
            .cloned()
            .ok_or_else(|| {
                RequestError::NotFound(format!("pan115 qr session '{session_id}' not found"))
            })?;

        let mut guard = entry.lock().await;
        if let Some(completed) = guard.completed.clone() {
            return Ok(completed);
        }
        if guard.is_expired() {
            guard.completed = Some(Pan115QrSessionOutcome::Expired);
            return Ok(Pan115QrSessionOutcome::Expired);
        }

        match guard.phase.clone() {
            QrSessionPhase::HybridCookie(cookie_qr) => {
                match self
                    .poll_qr_status(&cookie_qr.uid, cookie_qr.time, &cookie_qr.sign)
                    .await?
                {
                    Pan115QrPollStatus::Waiting => Ok(Pan115QrSessionOutcome::Waiting),
                    Pan115QrPollStatus::Scanned => Ok(Pan115QrSessionOutcome::Scanned),
                    Pan115QrPollStatus::Expired => {
                        guard.completed = Some(Pan115QrSessionOutcome::Expired);
                        Ok(Pan115QrSessionOutcome::Expired)
                    }
                    Pan115QrPollStatus::Canceled => {
                        guard.completed = Some(Pan115QrSessionOutcome::Canceled);
                        Ok(Pan115QrSessionOutcome::Canceled)
                    }
                    Pan115QrPollStatus::Confirmed => {
                        let cookie = self.exchange_cookie_qr(&cookie_qr.uid, None).await?;
                        let pkce_qr = match self.start_pkce_qr().await {
                            Ok(qr) => qr,
                            Err(err) => {
                                let sanitized = self.redact_sensitive(&err.to_string()).await;
                                guard.phase = QrSessionPhase::Failed(sanitized);
                                return Err(err);
                            }
                        };
                        let auto_res = async {
                            self.auto_confirm_pkce_with_cookie(&pkce_qr.uid, &cookie)
                                .await?;
                            let verifier = pkce_qr.code_verifier.as_deref().unwrap_or("");
                            self.exchange_pkce_qr(&pkce_qr.uid, verifier).await
                        }
                        .await;
                        match auto_res {
                            Ok(()) => {
                                let outcome = Pan115QrSessionOutcome::Confirmed {
                                    mode: Pan115QrAuthMode::Hybrid,
                                    has_cookie: self.has_cookie_sync(),
                                };
                                guard.completed = Some(outcome.clone());
                                Ok(outcome)
                            }
                            Err(err) => {
                                let sanitized = self.redact_sensitive(&err.to_string()).await;
                                let qrcode_url = pkce_qr.qrcode.clone();
                                guard.phase = QrSessionPhase::OpenApiPkce(pkce_qr);
                                guard.started_at = time::OffsetDateTime::now_utc();
                                Ok(Pan115QrSessionOutcome::FallbackPkce {
                                    qrcode_url,
                                    error: sanitized,
                                })
                            }
                        }
                    }
                }
            }
            QrSessionPhase::OpenApiPkce(pkce_qr) => {
                match self
                    .poll_qr_status(&pkce_qr.uid, pkce_qr.time, &pkce_qr.sign)
                    .await?
                {
                    Pan115QrPollStatus::Waiting => Ok(Pan115QrSessionOutcome::Waiting),
                    Pan115QrPollStatus::Scanned => Ok(Pan115QrSessionOutcome::Scanned),
                    Pan115QrPollStatus::Expired => {
                        guard.completed = Some(Pan115QrSessionOutcome::Expired);
                        Ok(Pan115QrSessionOutcome::Expired)
                    }
                    Pan115QrPollStatus::Canceled => {
                        guard.completed = Some(Pan115QrSessionOutcome::Canceled);
                        Ok(Pan115QrSessionOutcome::Canceled)
                    }
                    Pan115QrPollStatus::Confirmed => {
                        let verifier = pkce_qr.code_verifier.as_deref().unwrap_or("");
                        self.exchange_pkce_qr(&pkce_qr.uid, verifier).await?;
                        let outcome = Pan115QrSessionOutcome::Confirmed {
                            mode: Pan115QrAuthMode::OpenApiOnly,
                            has_cookie: self.has_cookie_sync(),
                        };
                        guard.completed = Some(outcome.clone());
                        Ok(outcome)
                    }
                }
            }
            QrSessionPhase::Failed(msg) => Err(RequestError::Other(msg)),
        }
    }

    pub async fn user_info(&self) -> RequestResult<Pan115UserInfo> {
        let url = format!("{}/open/user/info", self.bases.pro_api_base);
        let data: OpenUserInfoData = self
            .open_api_request(
                |token| {
                    PAN115_HTTP_CLIENT
                        .get(&url)
                        .header("user-agent", UA_VALUE)
                        .header("authorization", format!("Bearer {token}"))
                        .header("accept", "application/json")
                },
                &url,
            )
            .await?;
        Ok(Pan115UserInfo {
            user_id: data.user_id,
            user_name: data.user_name,
        })
    }

    pub async fn list_files(&self, cid: &str) -> RequestResult<Vec<Pan115File>> {
        let url = format!("{}/open/ufile/files", self.bases.pro_api_base);
        let mut offset = 0usize;
        let mut all_files = Vec::new();
        let limit = 1150usize;

        loop {
            let limit_str = limit.to_string();
            let offset_str = offset.to_string();
            let page_raw: Value = self
                .open_api_request_envelope_raw(
                    |token| {
                        PAN115_HTTP_CLIENT
                            .get(&url)
                            .query(&[
                                ("cid", cid),
                                ("limit", limit_str.as_str()),
                                ("offset", offset_str.as_str()),
                                ("show_dir", "1"),
                                ("cur", "1"),
                            ])
                            .header("user-agent", UA_VALUE)
                            .header("authorization", format!("Bearer {token}"))
                            .header("accept", "application/json")
                    },
                    &url,
                )
                .await?;

            let count = page_raw
                .get("count")
                .and_then(value_as_i64)
                .unwrap_or(0)
                .max(0) as usize;
            let items: Vec<OpenFileItem> = match page_raw.get("data") {
                Some(Value::Array(arr)) => serde_json::from_value(Value::Array(arr.clone()))
                    .map_err(|e| RequestError::Other(format!("decode pan115 files failed: {e}")))?,
                Some(Value::Null) | None => Vec::new(),
                Some(other) => {
                    return Err(RequestError::Other(format!(
                        "unexpected pan115 files data: {other}"
                    )));
                }
            };
            let batch_len = items.len();
            for item in items {
                if item.aid.as_deref().is_some_and(|aid| aid != "1") {
                    continue;
                }
                all_files.push(Pan115File {
                    file_id: item.fid,
                    parent_id: item.pid,
                    file_name: item.fn_name,
                    is_dir: item.fc == "0",
                    size: item.fs,
                    sha1: item.sha1,
                    pick_code: item.pc,
                });
            }

            offset += batch_len;
            if batch_len == 0 || offset >= count {
                break;
            }
        }

        Ok(all_files)
    }

    pub async fn get_info_by_id(&self, file_id: &str) -> RequestResult<Option<Pan115FileInfo>> {
        let url = format!("{}/open/folder/get_info", self.bases.pro_api_base);
        self.get_info_request(
            |token| {
                PAN115_HTTP_CLIENT
                    .get(&url)
                    .query(&[("file_id", file_id)])
                    .header("user-agent", UA_VALUE)
                    .header("authorization", format!("Bearer {token}"))
                    .header("accept", "application/json")
            },
            &url,
        )
        .await
    }

    pub async fn get_info_by_path(&self, path: &str) -> RequestResult<Option<Pan115FileInfo>> {
        let url = format!("{}/open/folder/get_info", self.bases.pro_api_base);
        self.get_info_request(
            |token| {
                PAN115_HTTP_CLIENT
                    .post(&url)
                    .header("user-agent", UA_VALUE)
                    .header("authorization", format!("Bearer {token}"))
                    .header("accept", "application/json")
                    .form(&[("path", path)])
            },
            &url,
        )
        .await
    }

    async fn get_info_request<F>(
        &self,
        build: F,
        url: &str,
    ) -> RequestResult<Option<Pan115FileInfo>>
    where
        F: Fn(&str) -> reqwest::RequestBuilder,
    {
        match self.open_api_request::<Value, _>(build, url).await {
            Ok(Value::Null) => Ok(None),
            Ok(Value::Array(mut arr)) => {
                if arr.is_empty() {
                    Ok(None)
                } else {
                    let info: OpenFolderInfoData =
                        serde_json::from_value(arr.remove(0)).map_err(|e| {
                            RequestError::Other(format!("decode pan115 info failed: {e}"))
                        })?;
                    Ok(Some(info.into_file_info()))
                }
            }
            Ok(val @ Value::Object(_)) => {
                let info: OpenFolderInfoData = serde_json::from_value(val)
                    .map_err(|e| RequestError::Other(format!("decode pan115 info failed: {e}")))?;
                Ok(Some(info.into_file_info()))
            }
            Ok(other) => Err(RequestError::Other(format!(
                "unexpected pan115 folder info payload: {other}"
            ))),
            Err(RequestError::NotFound(_)) => Ok(None),
            Err(err) => Err(err),
        }
    }

    pub async fn mkdir(&self, parent_id: &str, file_name: &str) -> RequestResult<String> {
        let url = format!("{}/open/folder/add", self.bases.pro_api_base);
        let data: MkdirData = self
            .open_api_request(
                |token| {
                    PAN115_HTTP_CLIENT
                        .post(&url)
                        .header("user-agent", UA_VALUE)
                        .header("authorization", format!("Bearer {token}"))
                        .header("accept", "application/json")
                        .form(&[("pid", parent_id), ("file_name", file_name)])
                },
                &url,
            )
            .await?;
        Ok(data.file_id)
    }

    pub async fn delete_files(
        &self,
        file_ids: &[String],
        parent_id: Option<&str>,
    ) -> RequestResult<()> {
        if file_ids.is_empty() {
            return Ok(());
        }
        let _guard = self.delete_lock.lock().await;
        let url = format!("{}/open/ufile/delete", self.bases.pro_api_base);
        for chunk in file_ids.chunks(100) {
            let joined = chunk.join(",");
            let _: Value = self
                .open_api_request_allowing_empty(
                    |token| {
                        let mut form: Vec<(&str, &str)> = vec![("file_ids", joined.as_str())];
                        if let Some(pid) = parent_id {
                            form.push(("parent_id", pid));
                        }
                        PAN115_HTTP_CLIENT
                            .post(&url)
                            .header("user-agent", UA_VALUE)
                            .header("authorization", format!("Bearer {token}"))
                            .header("accept", "application/json")
                            .form(&form)
                    },
                    &url,
                )
                .await?;
        }
        Ok(())
    }

    pub async fn rename_file(&self, file_id: &str, file_name: &str) -> RequestResult<()> {
        let url = format!("{}/open/ufile/update", self.bases.pro_api_base);
        let _: Value = self
            .open_api_request_allowing_empty(
                |token| {
                    PAN115_HTTP_CLIENT
                        .post(&url)
                        .header("user-agent", UA_VALUE)
                        .header("authorization", format!("Bearer {token}"))
                        .header("accept", "application/json")
                        .form(&[("file_id", file_id), ("file_name", file_name)])
                },
                &url,
            )
            .await?;
        Ok(())
    }

    pub async fn get_download_url(
        &self,
        pick_code: &str,
        user_agent: &str,
    ) -> RequestResult<String> {
        let trimmed_pc = pick_code.trim();
        if trimmed_pc.is_empty() {
            return Err(RequestError::BadRequest(
                "pan115 pick_code is empty".to_owned(),
            ));
        }
        let url = format!("{}/open/ufile/downurl", self.bases.pro_api_base);
        let raw_data: Value = self
            .open_api_request(
                |token| {
                    let mut req = PAN115_HTTP_CLIENT
                        .post(&url)
                        .header("authorization", format!("Bearer {token}"))
                        .header("accept", "application/json");
                    if !user_agent.trim().is_empty() {
                        req = req.header("user-agent", user_agent);
                    }
                    req.form(&[("pick_code", trimmed_pc)])
                },
                &url,
            )
            .await?;

        let map: HashMap<String, DownUrlEntry> = match raw_data {
            Value::Object(obj) if obj.is_empty() => {
                return Err(RequestError::NotFound(format!(
                    "pan115 download url not found for pick_code {trimmed_pc}"
                )));
            }
            Value::Array(arr) if arr.is_empty() => {
                return Err(RequestError::NotFound(format!(
                    "pan115 download url not found for pick_code {trimmed_pc}"
                )));
            }
            val @ Value::Object(_) => serde_json::from_value(val)
                .map_err(|e| RequestError::Other(format!("decode pan115 downurl failed: {e}")))?,
            other => {
                return Err(RequestError::Other(format!(
                    "unexpected pan115 downurl payload: {other}"
                )));
            }
        };

        let matched = map
            .values()
            .find(|entry| entry.pick_code == trimmed_pc && !entry.url.url.is_empty())
            .or_else(|| map.values().find(|entry| !entry.url.url.is_empty()));

        match matched {
            Some(entry) => Ok(entry.url.url.clone()),
            None => Err(RequestError::NotFound(format!(
                "pan115 download url empty for pick_code {trimmed_pc}"
            ))),
        }
    }

    pub async fn download_file_by_pick_code(
        &self,
        pick_code: &str,
        local_file_path: &str,
    ) -> RequestResult<()> {
        let down_url = self.get_download_url(pick_code, UA_VALUE).await?;
        super::http::download_file(&down_url, local_file_path).await
    }

    pub async fn share_receive(
        &self,
        share_code: &str,
        receive_code: &str,
        file_id: &str,
        target_cid: &str,
    ) -> RequestResult<()> {
        let cookie = self
            .effective_cookie()
            .await
            .ok_or(RequestError::Unauthorized)?;
        self.pace_web_request().await;

        let url = format!("{}/webapi/share/receive", self.bases.web_api_base);
        let resp = PAN115_HTTP_CLIENT
            .post(&url)
            .header("user-agent", UA_VALUE)
            .header("cookie", &cookie)
            .header("accept", "application/json")
            .form(&[
                ("share_code", share_code),
                ("receive_code", receive_code),
                ("file_id", file_id),
                ("cid", target_cid),
                ("is_check", "0"),
            ])
            .send()
            .await
            .map_err(|e| map_reqwest_error(&url, e, &[cookie.as_str()]))?;

        let status = resp.status();
        let payload = resp
            .text()
            .await
            .map_err(|e| map_reqwest_error(&url, e, &[cookie.as_str()]))?;
        if !status.is_success() {
            if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
                self.invalidate_web_session().await;
            }
            return Err(map_http_status_error(
                status,
                &url,
                &payload,
                &[cookie.as_str()],
            ));
        }

        let parsed: ShareReceiveResp = serde_json::from_str(&payload).map_err(|e| {
            RequestError::Other(sanitize_error_message(
                &format!("decode pan115 share/receive failed: {e}, payload: {payload}"),
                &[cookie.as_str()],
            ))
        })?;
        if parsed.state.as_bool() {
            return Ok(());
        }

        let err_msg = sanitize_error_message(&parsed.error, &[cookie.as_str()]);
        match parsed.errno {
            99 | 911 => {
                self.invalidate_web_session().await;
                Err(RequestError::Unauthorized)
            }
            4100010 | 4100012 | 4100013 => Err(RequestError::ShareCancelled(err_msg)),
            4100008 => Err(RequestError::BadRequest(format!(
                "pan115 share receive failed (errno {}): {err_msg}",
                parsed.errno
            ))),
            errno => Err(RequestError::Other(format!(
                "pan115 share receive failed (errno {errno}): {err_msg}"
            ))),
        }
    }

    async fn pace_web_request(&self) {
        if self.min_web_request_interval.is_zero() {
            return;
        }
        let mut last_guard = self.last_web_request.lock().await;
        if let Some(last) = *last_guard {
            let elapsed = last.elapsed();
            if elapsed < self.min_web_request_interval {
                tokio::time::sleep(self.min_web_request_interval - elapsed).await;
            }
        }
        *last_guard = Some(tokio::time::Instant::now());
    }

    async fn open_api_request<T, F>(&self, build: F, url: &str) -> RequestResult<T>
    where
        T: DeserializeOwned,
        F: Fn(&str) -> reqwest::RequestBuilder,
    {
        let raw = self.open_api_request_envelope_raw(build, url).await?;
        let data = raw.get("data").cloned().unwrap_or(Value::Null);
        serde_json::from_value(data)
            .map_err(|e| RequestError::Other(format!("decode pan115 open api data failed: {e}")))
    }

    async fn open_api_request_allowing_empty<T, F>(&self, build: F, url: &str) -> RequestResult<T>
    where
        T: DeserializeOwned,
        F: Fn(&str) -> reqwest::RequestBuilder,
    {
        let raw = self.open_api_request_envelope_raw(build, url).await?;
        let data = match raw.get("data").cloned() {
            None | Some(Value::Null) => Value::Object(Default::default()),
            Some(v) => v,
        };
        serde_json::from_value(data)
            .map_err(|e| RequestError::Other(format!("decode pan115 open api data failed: {e}")))
    }

    async fn open_api_request_envelope_raw<F>(&self, build: F, url: &str) -> RequestResult<Value>
    where
        F: Fn(&str) -> reqwest::RequestBuilder,
    {
        let (mut token, generation) = self.get_access_token_with_gen().await?;
        for attempt in 0..2 {
            let resp = build(&token)
                .send()
                .await
                .map_err(|e| map_reqwest_error(url, e, &[token.as_str()]))?;

            let status = resp.status();
            let payload = resp
                .text()
                .await
                .map_err(|e| map_reqwest_error(url, e, &[token.as_str()]))?;

            if status == StatusCode::UNAUTHORIZED {
                if attempt == 0 {
                    token = self.refresh_after_auth_failure(generation).await?;
                    continue;
                }
                self.clear_open_api_token_on_terminal_auth_error().await;
                return Err(RequestError::Unauthorized);
            }

            if !status.is_success() {
                return Err(map_http_status_error(
                    status,
                    url,
                    &payload,
                    &[token.as_str()],
                ));
            }

            let raw: Value = serde_json::from_str(&payload).map_err(|e| {
                RequestError::Other(sanitize_error_message(
                    &format!("decode pan115 open api response failed: {e}, payload: {payload}"),
                    &[token.as_str()],
                ))
            })?;
            let state_ok = raw.get("state").map(value_is_truthy).unwrap_or(false);
            if state_ok {
                return Ok(raw);
            }

            let code = raw.get("code").and_then(value_as_i64).unwrap_or(0);
            let message = raw
                .get("message")
                .and_then(|v| v.as_str())
                .or_else(|| raw.get("error").and_then(|v| v.as_str()))
                .unwrap_or("unknown error");

            if is_refreshable_auth_code(code) && attempt == 0 {
                token = self.refresh_after_auth_failure(generation).await?;
                continue;
            }

            if is_terminal_auth_code(code) || is_refreshable_auth_code(code) {
                self.clear_open_api_token_on_terminal_auth_error().await;
                return Err(RequestError::Unauthorized);
            }

            return Err(map_pan115_api_code(
                code,
                &sanitize_error_message(message, &[token.as_str()]),
            ));
        }

        Err(RequestError::Unauthorized)
    }
}

fn build_cached_open_api_token(
    data: TokenDataResp,
    source_refresh_token: &str,
) -> RequestResult<CachedOpenApiToken> {
    if data.access_token.trim().is_empty() || data.refresh_token.trim().is_empty() {
        return Err(RequestError::Other(
            "pan115 token response missing access_token or refresh_token".to_owned(),
        ));
    }
    let expires_in = if data.expires_in > 0 {
        data.expires_in
    } else {
        7200
    };
    Ok(CachedOpenApiToken {
        access_token: data.access_token,
        refresh_token: data.refresh_token,
        source_refresh_token: source_refresh_token.trim().to_owned(),
        expired_at: time::OffsetDateTime::now_utc() + time::Duration::seconds(expires_in),
    })
}

fn is_token_expired(token: &CachedOpenApiToken) -> bool {
    token.expired_at - time::Duration::seconds(TOKEN_REFRESH_MARGIN_SECS)
        <= time::OffsetDateTime::now_utc()
}

fn is_refreshable_auth_code(code: i64) -> bool {
    matches!(code, 99 | 40140120 | 40140125 | 40140126)
}

fn is_terminal_auth_code(code: i64) -> bool {
    matches!(code, 40140116 | 40140119 | 40140122 | 40140137)
}

fn map_pan115_api_code(code: i64, message: &str) -> RequestError {
    match code {
        40140117 => RequestError::TooManyRequests,
        20004 => RequestError::AlreadyExists,
        430004 => RequestError::NotFound(message.to_owned()),
        c if is_terminal_auth_code(c) || is_refreshable_auth_code(c) => RequestError::Unauthorized,
        _ => RequestError::Other(format!(
            "pan115 api error, code: {code}, message: {message}"
        )),
    }
}

fn map_reqwest_error(url: &str, err: reqwest::Error, secrets: &[&str]) -> RequestError {
    let is_timeout = err.is_timeout();
    let is_connect = err.is_connect();
    let sanitized_url = sanitize_error_message(url, secrets);
    let sanitized_msg = sanitize_error_message(&err.without_url().to_string(), secrets);
    if is_timeout {
        RequestError::Timeout(sanitized_msg)
    } else if is_connect {
        RequestError::ConnectError(sanitized_msg)
    } else {
        RequestError::Other(format!(
            "http request to {sanitized_url} error: {sanitized_msg}"
        ))
    }
}

fn map_http_status_error(
    status: StatusCode,
    url: &str,
    payload: &str,
    secrets: &[&str],
) -> RequestError {
    match status {
        StatusCode::UNAUTHORIZED => RequestError::Unauthorized,
        StatusCode::NOT_FOUND => RequestError::NotFound(format!(
            "resource not found, url: {}",
            sanitize_error_message(url, secrets)
        )),
        StatusCode::TOO_MANY_REQUESTS => RequestError::TooManyRequests,
        s if s.is_client_error() => RequestError::BadRequest(sanitize_error_message(
            &format!("http request to {url} failed, status: {status}, payload: {payload}"),
            secrets,
        )),
        _ => RequestError::ServerError(sanitize_error_message(
            &format!("http request to {url} failed, status: {status}, payload: {payload}"),
            secrets,
        )),
    }
}

fn format_cookie_map(map: &BTreeMap<String, String>) -> RequestResult<String> {
    let mut parts = Vec::new();
    for key in ["UID", "CID", "SEID", "KID"] {
        if let Some(val) = map.get(key)
            && !val.trim().is_empty()
        {
            parts.push(format!("{key}={}", val.trim()));
        }
    }
    for (k, v) in map {
        if !matches!(k.as_str(), "UID" | "CID" | "SEID" | "KID") && !v.trim().is_empty() {
            parts.push(format!("{k}={}", v.trim()));
        }
    }
    if parts.is_empty() {
        return Err(RequestError::Other(
            "pan115 qr login returned empty cookie map".to_owned(),
        ));
    }
    Ok(parts.join("; "))
}

pub fn mask_pan115_token(token: &str) -> String {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return "(empty)".to_owned();
    }
    let char_count = trimmed.chars().count();
    if char_count > 24 {
        let prefix: String = trimmed.chars().take(8).collect();
        let suffix: String = trimmed.chars().skip(char_count - 6).collect();
        format!("{prefix}...{suffix}")
    } else {
        "***".to_owned()
    }
}

fn generate_pkce_verifier() -> String {
    const CHARSET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut bytes = [0u8; 64];
    if let Ok(mut file) = fs::File::open("/dev/urandom") {
        use std::io::Read;
        if file.read_exact(&mut bytes).is_ok() {
            return bytes
                .iter()
                .map(|b| CHARSET[(*b as usize) % CHARSET.len()] as char)
                .collect();
        }
    }

    let now_nanos = time::OffsetDateTime::now_utc().unix_timestamp_nanos();
    let seed = format!("{now_nanos}-{}", std::process::id());
    let mut out = String::with_capacity(64);
    let mut prev = seed.into_bytes();
    while out.len() < 64 {
        let digest = Sha256::digest(&prev);
        for b in digest {
            if out.len() >= 64 {
                break;
            }
            out.push(CHARSET[(b as usize) % CHARSET.len()] as char);
        }
        prev = digest.to_vec();
    }
    out
}

fn read_json_cache_file<T: DeserializeOwned>(
    cache_dir: &str,
    file_name: &str,
) -> RequestResult<Option<T>> {
    if cache_dir.is_empty() {
        return Ok(None);
    }
    let path = format!("{cache_dir}/{file_name}");
    if !Path::new(&path).exists() {
        return Ok(None);
    }
    let content = fs::read_to_string(&path)
        .map_err(|e| RequestError::Other(format!("read cache file [{path}] failed: {e}")))?;
    serde_json::from_str(&content)
        .map(Some)
        .map_err(|e| RequestError::Other(format!("deserialize cache file [{path}] failed: {e}")))
}

fn write_json_cache_file<T: Serialize>(
    cache_dir: &str,
    file_name: &str,
    value: &T,
) -> RequestResult<()> {
    if cache_dir.is_empty() {
        return Err(RequestError::Other("cache dir is empty".to_owned()));
    }
    if !Path::new(cache_dir).exists() {
        fs::create_dir_all(cache_dir).map_err(|e| {
            RequestError::Other(format!("create cache dir [{cache_dir}] failed: {e}"))
        })?;
    }
    let path = format!("{cache_dir}/{file_name}");
    let content = serde_json::to_string(value)
        .map_err(|e| RequestError::Other(format!("serialize cache failed: {e}")))?;
    fs::write(&path, content)
        .map_err(|e| RequestError::Other(format!("write cache file [{path}] failed: {e}")))
}

fn remove_cache_file(cache_dir: &str, file_name: &str) {
    if !cache_dir.is_empty() {
        let path = format!("{cache_dir}/{file_name}");
        if Path::new(&path).exists() {
            let _ = fs::remove_file(&path);
        }
    }
}

async fn decode_envelope<T: DeserializeOwned>(
    resp: Response,
    url: &str,
    secrets: &[&str],
) -> RequestResult<T> {
    decode_envelope_inner(resp, url, secrets, false).await
}

async fn decode_envelope_allowing_empty<T: DeserializeOwned>(
    resp: Response,
    url: &str,
    secrets: &[&str],
) -> RequestResult<T> {
    decode_envelope_inner(resp, url, secrets, true).await
}

async fn decode_envelope_inner<T: DeserializeOwned>(
    resp: Response,
    url: &str,
    secrets: &[&str],
    allow_empty: bool,
) -> RequestResult<T> {
    let status = resp.status();
    let payload = resp
        .text()
        .await
        .map_err(|e| map_reqwest_error(url, e, secrets))?;
    if !status.is_success() {
        return Err(map_http_status_error(status, url, &payload, secrets));
    }
    let env: RawEnvelope = serde_json::from_str(&payload).map_err(|e| {
        RequestError::Other(sanitize_error_message(
            &format!("decode pan115 response failed: {e}, payload: {payload}"),
            secrets,
        ))
    })?;
    if !env.state.as_bool() {
        return Err(map_pan115_api_code(
            env.effective_code(),
            &sanitize_error_message(&env.effective_message(), secrets),
        ));
    }
    let data = match (env.data, allow_empty) {
        (None | Some(Value::Null), true) => Value::Object(Default::default()),
        (None, false) => {
            return Err(RequestError::Other(
                "pan115 response missing data".to_owned(),
            ));
        }
        (Some(v), _) => v,
    };
    serde_json::from_value(data).map_err(|e| {
        RequestError::Other(sanitize_error_message(
            &format!("decode pan115 data failed: {e}"),
            secrets,
        ))
    })
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum StateFlag {
    Bool(bool),
    Int(i64),
}

impl Default for StateFlag {
    fn default() -> Self {
        Self::Bool(false)
    }
}

impl StateFlag {
    fn as_bool(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            Self::Int(n) => *n != 0,
        }
    }
}

fn value_is_truthy(value: &Value) -> bool {
    match value {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64().unwrap_or(0) != 0,
        _ => false,
    }
}

fn value_as_i64(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn de_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(match value {
        Value::String(s) => s,
        Value::Number(n) => n.to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    })
}

fn de_opt_string<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(match value {
        Value::Null => None,
        Value::String(s) => Some(s),
        Value::Number(n) => Some(n.to_string()),
        other => Some(other.to_string()),
    })
}

fn de_u64<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(match value {
        Value::Number(n) => n.as_u64().unwrap_or(0),
        Value::String(s) => s.trim().parse::<u64>().unwrap_or(0),
        _ => 0,
    })
}

fn de_i64<'de, D>(deserializer: D) -> Result<i64, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(value_as_i64(&value).unwrap_or(0))
}

#[derive(Debug, Deserialize)]
struct RawEnvelope {
    #[serde(default)]
    state: StateFlag,
    #[serde(default, deserialize_with = "de_i64")]
    code: i64,
    #[serde(default, deserialize_with = "de_i64")]
    errno: i64,
    #[serde(default)]
    message: String,
    #[serde(default)]
    msg: String,
    #[serde(default)]
    error: String,
    #[serde(default)]
    data: Option<Value>,
}

impl RawEnvelope {
    fn effective_code(&self) -> i64 {
        if self.code != 0 {
            self.code
        } else {
            self.errno
        }
    }

    fn effective_message(&self) -> String {
        if !self.message.is_empty() {
            self.message.clone()
        } else if !self.error.is_empty() {
            self.error.clone()
        } else {
            self.msg.clone()
        }
    }
}

#[derive(Debug, Deserialize)]
struct TokenDataResp {
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default, deserialize_with = "de_i64")]
    expires_in: i64,
}

#[derive(Debug, Deserialize)]
struct QrTokenData {
    #[serde(default, deserialize_with = "de_string")]
    uid: String,
    #[serde(default, deserialize_with = "de_i64")]
    time: i64,
    #[serde(default)]
    sign: String,
    #[serde(default)]
    qrcode: String,
}

#[derive(Debug, Deserialize)]
struct QrCookieLoginData {
    #[serde(default)]
    cookie: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct OpenUserInfoData {
    #[serde(default, deserialize_with = "de_string")]
    user_id: String,
    #[serde(default)]
    user_name: String,
}

#[derive(Debug, Deserialize)]
struct OpenFileItem {
    #[serde(default, deserialize_with = "de_string")]
    fid: String,
    #[serde(default, deserialize_with = "de_string")]
    pid: String,
    #[serde(default, deserialize_with = "de_string")]
    fc: String,
    #[serde(default, rename = "fn")]
    fn_name: String,
    #[serde(default, deserialize_with = "de_u64")]
    fs: u64,
    #[serde(default)]
    sha1: String,
    #[serde(default)]
    pc: String,
    #[serde(default, deserialize_with = "de_opt_string")]
    aid: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OpenFolderInfoData {
    #[serde(default, deserialize_with = "de_string")]
    file_id: String,
    #[serde(default)]
    file_name: String,
    #[serde(default)]
    pick_code: String,
    #[serde(default)]
    sha1: String,
    #[serde(default, deserialize_with = "de_string")]
    file_category: String,
    #[serde(default, deserialize_with = "de_u64")]
    size_byte: u64,
}

impl OpenFolderInfoData {
    fn into_file_info(self) -> Pan115FileInfo {
        Pan115FileInfo {
            file_id: self.file_id,
            file_name: self.file_name,
            is_dir: self.file_category == "0",
            size: self.size_byte,
            sha1: self.sha1,
            pick_code: self.pick_code,
        }
    }
}

#[derive(Debug, Deserialize)]
struct MkdirData {
    #[serde(default, deserialize_with = "de_string")]
    file_id: String,
}

#[derive(Debug, Deserialize)]
struct DownUrlLink {
    #[serde(default)]
    url: String,
}

#[derive(Debug, Deserialize)]
struct DownUrlEntry {
    #[serde(default)]
    pick_code: String,
    url: DownUrlLink,
}

#[derive(Debug, Deserialize)]
struct ShareReceiveResp {
    #[serde(default)]
    state: StateFlag,
    #[serde(default, deserialize_with = "de_i64")]
    errno: i64,
    #[serde(default)]
    error: String,
}

#[cfg(test)]
#[path = "pan115_drive_tests.rs"]
mod tests;
