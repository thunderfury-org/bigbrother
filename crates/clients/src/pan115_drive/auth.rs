use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use base64::{Engine, engine::general_purpose};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use super::{
    DEFAULT_QR_APP, OPEN_API_TOKEN_CACHE_FILE, PAN115_HTTP_CLIENT, Pan115DriveClient,
    WEB_SESSION_CACHE_FILE,
    models::{
        QrCookieLoginData, QrTokenData, RawEnvelope, TokenDataResp, decode_envelope,
        decode_envelope_allowing_empty, map_http_status_error, map_pan115_api_code,
        map_reqwest_error, value_as_i64,
    },
};
use crate::{
    RequestError, RequestResult, http::UA_VALUE, redact_query_param_value, sanitize_error_message,
};

const TOKEN_REFRESH_MARGIN_SECS: i64 = 120;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct CachedOpenApiToken {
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
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub updated_at: Option<time::OffsetDateTime>,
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
pub(super) enum QrSessionPhase {
    HybridCookie(Pan115QrToken),
    OpenApiPkce(Pan115QrToken),
    Failed(String),
}

#[derive(Debug, Clone)]
pub(super) struct ActiveQrSession {
    pub phase: QrSessionPhase,
    pub started_at: time::OffsetDateTime,
    pub expires_in: i64,
    pub completed: Option<Pan115QrSessionOutcome>,
}

impl ActiveQrSession {
    fn is_expired(&self) -> bool {
        (self.started_at + time::Duration::seconds(self.expires_in))
            <= time::OffsetDateTime::now_utc()
    }
}

impl Pan115DriveClient {
    pub fn has_cookie_sync(&self) -> bool {
        (!self.credentials.cookie.trim().is_empty()
            && !self.manual_cookie_invalidated.load(Ordering::SeqCst))
            || self.web_session_present.load(Ordering::SeqCst)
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
        self.web_session_present.store(false, Ordering::SeqCst);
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
        self.web_session_present.store(false, Ordering::SeqCst);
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
        self.web_session_present.store(false, Ordering::SeqCst);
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
            redact_query_param_value(&mut sanitized, key);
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
            self.web_session_present.store(true, Ordering::SeqCst);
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
        self.web_session_present.store(true, Ordering::SeqCst);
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

    #[cfg(any(test, feature = "test-support"))]
    pub async fn set_open_api_token_for_test(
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

    pub(super) async fn get_access_token_with_gen(&self) -> RequestResult<(String, u64)> {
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

    pub(super) async fn refresh_after_auth_failure(
        &self,
        failed_generation: u64,
    ) -> RequestResult<String> {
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

    pub(super) async fn clear_open_api_token_on_terminal_auth_error(&self) {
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

pub(super) fn read_json_cache_file<T: DeserializeOwned>(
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
    static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = format!("{path}.tmp.{}.{seq}", std::process::id());
    if let Err(err) = fs::write(&tmp_path, &content) {
        let _ = fs::remove_file(&tmp_path);
        return Err(RequestError::Other(format!(
            "write cache file [{path}] failed: {err}"
        )));
    }
    if let Err(err) = fs::rename(&tmp_path, &path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(RequestError::Other(format!(
            "rename cache file [{path}] failed: {err}"
        )));
    }
    Ok(())
}

fn remove_cache_file(cache_dir: &str, file_name: &str) {
    if !cache_dir.is_empty() {
        let path = format!("{cache_dir}/{file_name}");
        if Path::new(&path).exists() {
            let _ = fs::remove_file(&path);
        }
    }
}
