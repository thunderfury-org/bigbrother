use std::{
    fs,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

use super::{
    QUARK_HTTP_CLIENT, QUARK_TV_ACTIVITY_RECT, QUARK_TV_APP_VER, QUARK_TV_BUILD_DEVICE,
    QUARK_TV_BUILD_PRODUCT, QUARK_TV_CHANNEL, QUARK_TV_CLIENT_ID, QUARK_TV_DEVICE_BRAND,
    QUARK_TV_DEVICE_GPU, QUARK_TV_DEVICE_MODEL, QUARK_TV_DEVICE_NAME, QUARK_TV_PLATFORM,
    QUARK_TV_SIGN_KEY, QUARK_TV_UA, QuarkDriveClient, TV_TOKEN_CACHE_FILE, WEB_SESSION_CACHE_FILE,
    models::{
        TvAuthorizeResp, TvCodeResp, TvTokenServerResp, is_tv_qr_expired, is_tv_qr_waiting,
        map_http_status_error, map_reqwest_error, map_tv_api_error, md5_hex, merge_cookie_value,
    },
};
use crate::infrastructure::client::{
    RequestError, RequestResult, redact_query_param_value, sanitize_error_message,
};

const TOKEN_REFRESH_MARGIN_SECS: i64 = 120;
const DEFAULT_TV_TOKEN_TTL_SECS: i64 = 7200;
const DEFAULT_QR_EXPIRES_IN_SECS: i64 = 300;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct CachedTvToken {
    pub device_id: String,
    pub access_token: String,
    pub refresh_token: String,
    #[serde(default)]
    pub source_refresh_token: String,
    #[serde(with = "time::serde::rfc3339")]
    pub expired_at: time::OffsetDateTime,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct CachedWebSession {
    pub cookie: String,
    #[serde(default)]
    pub source_cookie_hash: String,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub updated_at: Option<time::OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuarkAuthStateSnapshot {
    pub credentials_configured: bool,
    pub access_token_present: bool,
    pub expires_at: Option<time::OffsetDateTime>,
    pub has_refresh_token: bool,
    pub has_cookie: bool,
    pub is_expired: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuarkQrSessionStart {
    pub session_id: String,
    pub qrcode_data_url: String,
    pub expires_in: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuarkQrSessionOutcome {
    Waiting,
    Confirmed { has_cookie: bool },
    Expired,
}

#[derive(Debug, Clone)]
pub(super) struct ActiveQrSession {
    pub device_id: String,
    pub query_token: String,
    pub started_at: time::OffsetDateTime,
    pub expires_in: i64,
    pub completed: Option<QuarkQrSessionOutcome>,
}

impl ActiveQrSession {
    fn is_expired(&self) -> bool {
        (self.started_at + time::Duration::seconds(self.expires_in))
            <= time::OffsetDateTime::now_utc()
    }
}

pub fn mask_quark_token(token: &str) -> String {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "****".to_owned();
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}****{tail}")
}

pub(super) fn cookie_fingerprint(cookie: &str) -> String {
    let trimmed = cookie.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut hasher = Sha256::new();
    hasher.update(trimmed.as_bytes());
    hex::encode(hasher.finalize())
}

pub(super) fn generate_tv_req_sign(
    method: &str,
    pathname: &str,
    device_id: &str,
    timestamp_ms: i64,
) -> (String, String, String) {
    let tm = timestamp_ms.to_string();
    let req_id = md5_hex(format!("{device_id}{tm}").as_bytes());
    let token_data = format!("{method}&{pathname}&{tm}&{QUARK_TV_SIGN_KEY}");
    let mut sha = Sha256::new();
    sha.update(token_data.as_bytes());
    let x_pan_token = hex::encode(sha.finalize());
    (tm, x_pan_token, req_id)
}

fn generate_default_device_id() -> String {
    let now_nanos = time::OffsetDateTime::now_utc().unix_timestamp_nanos();
    md5_hex(format!("bigbrother-quark-tv-{now_nanos}").as_bytes())
}

pub(super) fn read_json_cache_file<T: DeserializeOwned>(cache_dir: &str, name: &str) -> Option<T> {
    if cache_dir.is_empty() {
        return None;
    }
    let path = Path::new(cache_dir).join(name);
    let content = fs::read_to_string(path).ok()?;
    serde_json::from_str::<T>(&content).ok()
}

pub(super) fn write_json_cache_file<T: Serialize>(
    cache_dir: &str,
    name: &str,
    value: &T,
) -> RequestResult<()> {
    if cache_dir.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(cache_dir).map_err(|e| {
        RequestError::Other(format!("create quark cache dir '{cache_dir}' failed: {e}"))
    })?;
    let target = Path::new(cache_dir).join(name);
    static TMP_SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = Path::new(cache_dir).join(format!(".{name}.{seq}.tmp"));
    let content = serde_json::to_string_pretty(value)
        .map_err(|e| RequestError::Other(format!("serialize quark cache failed: {e}")))?;
    fs::write(&tmp, content)
        .map_err(|e| RequestError::Other(format!("write quark cache tmp failed: {e}")))?;
    fs::rename(&tmp, &target).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        RequestError::Other(format!("commit quark cache file failed: {e}"))
    })?;
    Ok(())
}

pub(super) fn remove_cache_file(cache_dir: &str, name: &str) {
    if cache_dir.is_empty() {
        return;
    }
    let _ = fs::remove_file(Path::new(cache_dir).join(name));
}

impl QuarkDriveClient {
    pub fn has_configured_cookie(&self) -> bool {
        !self.credentials.cookie.trim().is_empty()
    }

    pub fn has_cookie_sync(&self) -> bool {
        (!self.credentials.cookie.trim().is_empty()
            && !self.manual_cookie_invalidated.load(Ordering::SeqCst))
            || self.web_session_present.load(Ordering::SeqCst)
    }

    pub fn has_tv_auth_sync(&self) -> bool {
        !self.credentials.refresh_token.trim().is_empty()
            || self.tv_token_present.load(Ordering::SeqCst)
    }

    pub async fn effective_cookie(&self) -> Option<String> {
        {
            let guard = self.web_session.read().await;
            if let Some(session) = guard.as_ref()
                && !session.cookie.trim().is_empty()
            {
                return Some(session.cookie.clone());
            }
        }
        if !self.manual_cookie_invalidated.load(Ordering::SeqCst) {
            let trimmed = self.credentials.cookie.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
        None
    }

    pub(super) async fn rotate_puus_cookie(&self, new_puus: &str) {
        let current = match self.effective_cookie().await {
            Some(c) => c,
            None => return,
        };
        let merged = merge_cookie_value(&current, "__puus", new_puus);
        if merged == current {
            return;
        }
        let session = CachedWebSession {
            cookie: merged,
            source_cookie_hash: cookie_fingerprint(&self.credentials.cookie),
            updated_at: Some(time::OffsetDateTime::now_utc()),
        };
        {
            let mut guard = self.web_session.write().await;
            *guard = Some(session.clone());
        }
        self.web_session_present.store(true, Ordering::SeqCst);
        if self.persist_web_cache.load(Ordering::SeqCst) {
            let _ = write_json_cache_file(&self.cache_dir, WEB_SESSION_CACHE_FILE, &session);
        }
    }

    pub async fn invalidate_web_session(&self) {
        {
            let mut guard = self.web_session.write().await;
            *guard = None;
        }
        if !self.credentials.cookie.trim().is_empty() {
            self.manual_cookie_invalidated.store(true, Ordering::SeqCst);
        }
        self.web_session_present.store(false, Ordering::SeqCst);
        if self.persist_web_cache.load(Ordering::SeqCst) {
            remove_cache_file(&self.cache_dir, WEB_SESSION_CACHE_FILE);
        }
    }

    pub async fn clear_token_cache(&self) -> RequestResult<()> {
        {
            let mut guard = self.tv_token.write().await;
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
        self.web_session_present.store(false, Ordering::SeqCst);
        self.tv_token_present.store(false, Ordering::SeqCst);
        remove_cache_file(&self.cache_dir, TV_TOKEN_CACHE_FILE);
        remove_cache_file(&self.cache_dir, WEB_SESSION_CACHE_FILE);
        Ok(())
    }

    pub async fn detach_tv_token_cache(&self) {
        {
            let _guard = self.tv_token.write().await;
            self.persist_token_cache.store(false, Ordering::SeqCst);
            self.auth_generation.fetch_add(1, Ordering::SeqCst);
            self.tv_token_present.store(false, Ordering::SeqCst);
        }
        remove_cache_file(&self.cache_dir, TV_TOKEN_CACHE_FILE);
    }

    pub async fn detach_drive_caches(&self) {
        self.detach_tv_token_cache().await;
        self.persist_web_cache.store(false, Ordering::SeqCst);
        {
            let mut web_guard = self.web_session.write().await;
            *web_guard = None;
            self.web_session_present.store(false, Ordering::SeqCst);
        }
        remove_cache_file(&self.cache_dir, WEB_SESSION_CACHE_FILE);
    }

    pub async fn inspect_auth_state(&self) -> QuarkAuthStateSnapshot {
        let cached = self.tv_token.read().await.clone();
        let has_cookie = self.effective_cookie().await.is_some();
        let has_manual_rt = !self.credentials.refresh_token.trim().is_empty();
        let has_cached_rt = cached
            .as_ref()
            .is_some_and(|t| !t.refresh_token.trim().is_empty());
        let has_refresh_token = has_manual_rt || has_cached_rt;
        let now = time::OffsetDateTime::now_utc();
        let (access_token_present, expires_at, is_expired) = match cached {
            Some(tok) if !tok.access_token.trim().is_empty() => (
                true,
                Some(tok.expired_at),
                tok.expired_at <= now + time::Duration::seconds(TOKEN_REFRESH_MARGIN_SECS),
            ),
            _ => (false, None, false),
        };
        let credentials_configured = has_cookie || has_refresh_token || access_token_present;
        QuarkAuthStateSnapshot {
            credentials_configured,
            access_token_present,
            expires_at,
            has_refresh_token,
            has_cookie,
            is_expired,
        }
    }

    pub(super) async fn effective_device_id(&self) -> String {
        let configured = self.credentials.device_id.trim();
        if !configured.is_empty() {
            return configured.to_owned();
        }
        {
            let guard = self.tv_token.read().await;
            if let Some(tok) = guard.as_ref()
                && !tok.device_id.trim().is_empty()
            {
                return tok.device_id.clone();
            }
        }
        let mut guard = self.generated_device_id.write().await;
        if let Some(existing) = guard.as_ref() {
            return existing.clone();
        }
        let created = generate_default_device_id();
        *guard = Some(created.clone());
        created
    }

    pub async fn get_tv_access_token(&self) -> RequestResult<String> {
        let now = time::OffsetDateTime::now_utc();
        {
            let guard = self.tv_token.read().await;
            if let Some(tok) = guard.as_ref()
                && !tok.access_token.trim().is_empty()
                && tok.expired_at > now + time::Duration::seconds(TOKEN_REFRESH_MARGIN_SECS)
            {
                return Ok(tok.access_token.clone());
            }
        }
        self.refresh_tv_token_serialized(false).await
    }

    pub async fn force_refresh_tv_token(&self) -> RequestResult<String> {
        self.refresh_tv_token_serialized(true).await
    }

    async fn refresh_tv_token_serialized(&self, force: bool) -> RequestResult<String> {
        let _lock = self.refresh_lock.lock().await;
        let now = time::OffsetDateTime::now_utc();
        let (cached_rt, cached_device_id, generation) = {
            let guard = self.tv_token.read().await;
            if !force
                && let Some(tok) = guard.as_ref()
                && !tok.access_token.trim().is_empty()
                && tok.expired_at > now + time::Duration::seconds(TOKEN_REFRESH_MARGIN_SECS)
            {
                return Ok(tok.access_token.clone());
            }
            (
                guard
                    .as_ref()
                    .map(|t| t.refresh_token.clone())
                    .filter(|s| !s.trim().is_empty()),
                guard
                    .as_ref()
                    .map(|t| t.device_id.clone())
                    .filter(|s| !s.trim().is_empty()),
                self.auth_generation.load(Ordering::SeqCst),
            )
        };

        let refresh_token = cached_rt
            .or_else(|| {
                let manual = self.credentials.refresh_token.trim();
                (!manual.is_empty()).then(|| manual.to_owned())
            })
            .ok_or_else(|| {
                RequestError::BadRequest(
                    "夸克网盘尚未完成 TV 扫码授权或配置 refresh_token，请先扫码授权以启用原画 302 播放"
                        .to_owned(),
                )
            })?;

        let device_id = match cached_device_id {
            Some(id) if self.credentials.device_id.trim().is_empty() => id,
            _ => self.effective_device_id().await,
        };

        let token = self
            .exchange_tv_token(&device_id, &refresh_token, true)
            .await?;
        self.commit_tv_token(token.clone(), generation).await?;
        Ok(token.access_token)
    }

    async fn commit_tv_token(
        &self,
        token: CachedTvToken,
        expected_generation: u64,
    ) -> RequestResult<()> {
        let should_persist = {
            let mut guard = self.tv_token.write().await;
            if self.auth_generation.load(Ordering::SeqCst) != expected_generation {
                return Ok(());
            }
            *guard = Some(token.clone());
            self.tv_token_present.store(true, Ordering::SeqCst);
            self.persist_token_cache.load(Ordering::SeqCst)
        };
        if should_persist {
            write_json_cache_file(&self.cache_dir, TV_TOKEN_CACHE_FILE, &token)?;
        }
        Ok(())
    }

    pub(super) async fn exchange_tv_token(
        &self,
        device_id: &str,
        credential: &str,
        is_refresh: bool,
    ) -> RequestResult<CachedTvToken> {
        let pathname = "/token";
        let now_ms = (time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64;
        let (_, _, req_id) = generate_tv_req_sign("POST", pathname, device_id, now_ms);
        let url = format!("{}{}", self.bases.tv_auth_server_base, pathname);

        let mut body = serde_json::json!({
            "req_id": req_id,
            "app_ver": QUARK_TV_APP_VER,
            "device_id": device_id,
            "device_brand": QUARK_TV_DEVICE_BRAND,
            "platform": QUARK_TV_PLATFORM,
            "device_name": QUARK_TV_DEVICE_NAME,
            "device_model": QUARK_TV_DEVICE_MODEL,
            "build_device": QUARK_TV_BUILD_DEVICE,
            "build_product": QUARK_TV_BUILD_PRODUCT,
            "device_gpu": QUARK_TV_DEVICE_GPU,
            "activity_rect": QUARK_TV_ACTIVITY_RECT,
            "channel": QUARK_TV_CHANNEL,
        });
        if let Some(obj) = body.as_object_mut() {
            if is_refresh {
                obj.insert(
                    "refresh_token".to_owned(),
                    serde_json::Value::String(credential.to_owned()),
                );
            } else {
                obj.insert(
                    "code".to_owned(),
                    serde_json::Value::String(credential.to_owned()),
                );
            }
        }

        let secrets = [credential, self.credentials.refresh_token.as_str()];
        let response = QUARK_HTTP_CLIENT
            .post(&url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/plain, */*")
            .json(&body)
            .send()
            .await
            .map_err(|e| map_reqwest_error(e, &secrets))?;

        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|e| map_reqwest_error(e, &secrets))?;
        if !status.is_success() {
            return Err(map_http_status_error(status, &url, &text, &secrets));
        }

        let parsed: TvTokenServerResp = serde_json::from_str(&text).map_err(|e| {
            RequestError::Other(format!("decode quark tv token response failed: {e}"))
        })?;
        if parsed.code != 200 {
            if matches!(parsed.code, 401 | 403)
                || parsed.message.to_ascii_lowercase().contains("token")
            {
                return Err(RequestError::Unauthorized);
            }
            return Err(RequestError::Other(format!(
                "quark tv token exchange failed (code {}): {}",
                parsed.code, parsed.message
            )));
        }
        let data = parsed.data.ok_or_else(|| {
            RequestError::Other("quark tv token response missing data".to_owned())
        })?;
        if data.status >= 400 || data.errno != 0 {
            return Err(map_tv_api_error(
                data.status,
                data.errno,
                &data.error_info,
                "token",
            ));
        }
        if data.access_token.trim().is_empty() {
            return Err(RequestError::Other(
                "quark tv token response returned empty access_token".to_owned(),
            ));
        }
        let next_rt = if data.refresh_token.trim().is_empty() {
            if is_refresh {
                credential.to_owned()
            } else {
                return Err(RequestError::Other(
                    "quark tv token response returned empty refresh_token".to_owned(),
                ));
            }
        } else {
            data.refresh_token
        };
        let ttl_secs = if data.expires_in > 0 {
            data.expires_in
        } else {
            DEFAULT_TV_TOKEN_TTL_SECS
        };

        Ok(CachedTvToken {
            device_id: device_id.to_owned(),
            access_token: data.access_token,
            refresh_token: next_rt,
            source_refresh_token: self.credentials.refresh_token.trim().to_owned(),
            expired_at: time::OffsetDateTime::now_utc() + time::Duration::seconds(ttl_secs),
        })
    }

    pub(super) async fn send_tv_signed_request(
        &self,
        method: reqwest::Method,
        pathname: &str,
        device_id: &str,
        access_token: &str,
        extra_query: &[(&str, &str)],
        secrets: &[&str],
    ) -> RequestResult<(reqwest::StatusCode, String, String)> {
        let now_ms = (time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64;
        let (tm, x_pan_token, req_id) =
            generate_tv_req_sign(method.as_str(), pathname, device_id, now_ms);
        let url = format!("{}{}", self.bases.tv_api_base, pathname);

        let response = QUARK_HTTP_CLIENT
            .request(method, &url)
            .header("Accept", "application/json, text/plain, */*")
            .header("User-Agent", QUARK_TV_UA)
            .header("x-pan-tm", &tm)
            .header("x-pan-token", &x_pan_token)
            .header("x-pan-client-id", QUARK_TV_CLIENT_ID)
            .query(&[
                ("req_id", req_id.as_str()),
                ("access_token", access_token),
                ("app_ver", QUARK_TV_APP_VER),
                ("device_id", device_id),
                ("device_brand", QUARK_TV_DEVICE_BRAND),
                ("platform", QUARK_TV_PLATFORM),
                ("device_name", QUARK_TV_DEVICE_NAME),
                ("device_model", QUARK_TV_DEVICE_MODEL),
                ("build_device", QUARK_TV_BUILD_DEVICE),
                ("build_product", QUARK_TV_BUILD_PRODUCT),
                ("device_gpu", QUARK_TV_DEVICE_GPU),
                ("activity_rect", QUARK_TV_ACTIVITY_RECT),
                ("channel", QUARK_TV_CHANNEL),
            ])
            .query(extra_query)
            .send()
            .await
            .map_err(|e| map_reqwest_error(e, secrets))?;

        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|e| map_reqwest_error(e, secrets))?;
        Ok((status, text, url))
    }

    pub async fn start_qr_session(&self) -> RequestResult<QuarkQrSessionStart> {
        let device_id = self.effective_device_id().await;
        let (status, text, url) = self
            .send_tv_signed_request(
                reqwest::Method::GET,
                "/oauth/authorize",
                &device_id,
                "",
                &[
                    ("auth_type", "code"),
                    ("client_id", QUARK_TV_CLIENT_ID),
                    ("scope", "netdisk"),
                    ("qrcode", "1"),
                    ("qr_width", "460"),
                    ("qr_height", "460"),
                ],
                &[],
            )
            .await?;
        if !status.is_success() {
            return Err(map_http_status_error(status, &url, &text, &[]));
        }

        let parsed: TvAuthorizeResp = serde_json::from_str(&text)
            .map_err(|e| RequestError::Other(format!("decode quark qr authorize failed: {e}")))?;
        if parsed.status >= 400 || parsed.errno != 0 {
            return Err(map_tv_api_error(
                parsed.status,
                parsed.errno,
                &parsed.error_info,
                "oauth/authorize",
            ));
        }
        if parsed.qr_data.trim().is_empty() || parsed.query_token.trim().is_empty() {
            return Err(RequestError::Other(
                "quark oauth/authorize returned empty qr_data or query_token".to_owned(),
            ));
        }

        let qrcode_data_url = if parsed.qr_data.starts_with("data:") {
            parsed.qr_data
        } else {
            format!("data:image/jpeg;base64,{}", parsed.qr_data.trim())
        };
        let seq = self.qr_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let session_id = format!("quark-qr-{seq}");
        let session = ActiveQrSession {
            device_id,
            query_token: parsed.query_token,
            started_at: time::OffsetDateTime::now_utc(),
            expires_in: DEFAULT_QR_EXPIRES_IN_SECS,
            completed: None,
        };
        {
            let mut sessions = self.qr_sessions.lock().await;
            sessions.retain(|_, s| !s.is_expired());
            sessions.insert(session_id.clone(), session);
        }
        Ok(QuarkQrSessionStart {
            session_id,
            qrcode_data_url,
            expires_in: DEFAULT_QR_EXPIRES_IN_SECS,
        })
    }

    pub async fn poll_qr_session(&self, session_id: &str) -> RequestResult<QuarkQrSessionOutcome> {
        let session = {
            let sessions = self.qr_sessions.lock().await;
            sessions.get(session_id).cloned().ok_or_else(|| {
                RequestError::NotFound(format!("quark qr session '{session_id}' not found"))
            })?
        };
        if let Some(done) = session.completed {
            return Ok(done);
        }
        if session.is_expired() {
            return Ok(QuarkQrSessionOutcome::Expired);
        }

        let (status, text, url) = self
            .send_tv_signed_request(
                reqwest::Method::GET,
                "/oauth/code",
                &session.device_id,
                "",
                &[
                    ("client_id", QUARK_TV_CLIENT_ID),
                    ("scope", "netdisk"),
                    ("query_token", session.query_token.as_str()),
                ],
                &[],
            )
            .await?;
        let parsed = match serde_json::from_str::<TvCodeResp>(&text) {
            Ok(parsed) => parsed,
            Err(err) => {
                if !status.is_success() {
                    return Err(map_http_status_error(status, &url, &text, &[]));
                }
                return Err(RequestError::Other(format!(
                    "decode quark oauth/code failed: {err}"
                )));
            }
        };

        if parsed.errno != 0 || parsed.code.trim().is_empty() {
            if is_tv_qr_expired(&parsed.error_info) {
                let mut sessions = self.qr_sessions.lock().await;
                if let Some(entry) = sessions.get_mut(session_id) {
                    entry.completed = Some(QuarkQrSessionOutcome::Expired);
                }
                return Ok(QuarkQrSessionOutcome::Expired);
            }
            if is_tv_qr_waiting(parsed.errno, &parsed.error_info)
                || (status.is_success() && parsed.errno == 0)
            {
                return Ok(QuarkQrSessionOutcome::Waiting);
            }
            if status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
                return Err(map_http_status_error(status, &url, &text, &[]));
            }
            let effective_status = if parsed.status > 0 {
                parsed.status
            } else {
                i32::from(status.as_u16())
            };
            return Err(map_tv_api_error(
                effective_status,
                parsed.errno,
                &parsed.error_info,
                "oauth/code",
            ));
        }

        if !status.is_success() {
            return Err(map_http_status_error(status, &url, &text, &[]));
        }

        let generation = self.auth_generation.load(Ordering::SeqCst);
        let token = self
            .exchange_tv_token(&session.device_id, parsed.code.trim(), false)
            .await?;
        self.commit_tv_token(token, generation).await?;
        let has_cookie = self.effective_cookie().await.is_some();
        let outcome = QuarkQrSessionOutcome::Confirmed { has_cookie };
        {
            let mut sessions = self.qr_sessions.lock().await;
            if let Some(entry) = sessions.get_mut(session_id) {
                entry.completed = Some(outcome.clone());
            }
        }
        Ok(outcome)
    }

    pub async fn redact_sensitive(&self, message: &str) -> String {
        let mut owned: Vec<String> = Vec::new();
        if !self.credentials.cookie.trim().is_empty() {
            owned.push(self.credentials.cookie.clone());
        }
        if !self.credentials.refresh_token.trim().is_empty() {
            owned.push(self.credentials.refresh_token.clone());
        }
        if let Some(web) = self.web_session.read().await.as_ref()
            && !web.cookie.trim().is_empty()
        {
            owned.push(web.cookie.clone());
        }
        if let Some(tv) = self.tv_token.read().await.as_ref() {
            if !tv.access_token.trim().is_empty() {
                owned.push(tv.access_token.clone());
            }
            if !tv.refresh_token.trim().is_empty() {
                owned.push(tv.refresh_token.clone());
            }
        }
        let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
        let mut sanitized = sanitize_error_message(message, &refs);
        redact_query_param_value(&mut sanitized, "access_token");
        redact_query_param_value(&mut sanitized, "refresh_token");
        redact_query_param_value(&mut sanitized, "query_token");
        sanitized
    }
}
