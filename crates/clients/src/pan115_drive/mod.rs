mod auth;
mod models;

use std::{
    collections::HashMap,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, AtomicU64},
    },
    time::Duration,
};

use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::{Mutex, RwLock};

pub use auth::{Pan115QrAuthMode, Pan115QrSessionOutcome, mask_pan115_token};
pub use models::{Pan115File, Pan115FileInfo, Pan115UserInfo};

#[cfg(test)]
use auth::Pan115QrPollStatus;
use auth::{ActiveQrSession, CachedOpenApiToken, CachedWebSession, read_json_cache_file};
use models::{
    DownUrlEntry, MkdirData, OpenFileItem, OpenFolderInfoData, OpenUserInfoData, ShareReceiveResp,
    is_refreshable_auth_code, is_terminal_auth_code, map_http_status_error, map_pan115_api_code,
    map_reqwest_error, value_as_i64, value_is_truthy,
};

use super::{RequestError, RequestResult, http::UA_VALUE, sanitize_error_message};

pub const DEFAULT_PAN115_CLIENT_ID: &str = "100197303";
pub const DEFAULT_QR_APP: &str = "alipaymini";

const PASSPORT_API_BASE: &str = "https://passportapi.115.com";
const QRCODE_API_BASE: &str = "https://qrcodeapi.115.com";
const PRO_API_BASE: &str = "https://proapi.115.com";
const WEB_API_BASE: &str = "https://115cdn.com";

pub(crate) const OPEN_API_TOKEN_CACHE_FILE: &str = "open_api_token.json";
pub(crate) const WEB_SESSION_CACHE_FILE: &str = "web_session.json";

static PAN115_HTTP_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    crate::install_rustls_ring_provider();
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
pub(super) struct Credentials {
    pub client_id: String,
    pub refresh_token: String,
    pub cookie: String,
}

impl Credentials {
    pub(super) fn effective_client_id(&self) -> &str {
        let trimmed = self.client_id.trim();
        if trimmed.is_empty() {
            DEFAULT_PAN115_CLIENT_ID
        } else {
            trimmed
        }
    }
}

#[derive(Debug, Clone)]
pub struct Pan115DriveClient {
    credentials: Arc<Credentials>,
    cache_dir: String,
    bases: Pan115BaseUrls,
    token: Arc<RwLock<Option<CachedOpenApiToken>>>,
    web_session: Arc<RwLock<Option<CachedWebSession>>>,
    web_session_present: Arc<AtomicBool>,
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
        let disk_web_present = if !cache_dir.is_empty() {
            read_json_cache_file::<CachedWebSession>(cache_dir, WEB_SESSION_CACHE_FILE)
                .ok()
                .flatten()
                .is_some_and(|session| !session.cookie.trim().is_empty())
        } else {
            false
        };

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
            web_session_present: Arc::new(AtomicBool::new(disk_web_present)),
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
        let manual_cookie_invalidated = if cookie_changed {
            Arc::new(AtomicBool::new(false))
        } else {
            self.manual_cookie_invalidated.clone()
        };
        Self {
            credentials: Arc::new(next),
            cache_dir: self.cache_dir.clone(),
            bases: self.bases.clone(),
            token: self.token.clone(),
            web_session: self.web_session.clone(),
            web_session_present: self.web_session_present.clone(),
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

#[cfg(test)]
#[path = "../pan115_drive_tests.rs"]
mod tests;
