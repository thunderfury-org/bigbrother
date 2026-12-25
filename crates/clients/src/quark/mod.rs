mod auth;
mod models;

use std::{
    collections::HashMap,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use futures::StreamExt;
use serde::de::DeserializeOwned;
use tokio::{
    io::AsyncWriteExt,
    sync::{Mutex, RwLock},
};

pub use auth::{QuarkQrSessionOutcome, mask_quark_token};
pub use models::{
    QuarkFile, QuarkShareEntry, QuarkUserInfo, decode_share_file_token, encode_share_file_token,
};

use auth::{
    ActiveQrSession, CachedTvToken, CachedWebSession, cookie_fingerprint, read_json_cache_file,
};
use models::{
    MkdirData, QUARK_CODE_SHARE_TOKEN_INVALID, ShareDetailData, ShareTokenData, SortListData,
    TaskStartData, TaskStatusData, TvDownloadData, TvEnvelope, TvFilesData, TvStreamingData,
    TvUserInfoData, WebDownloadItem, WebEnvelope, decode_valid_md5, extract_set_cookie_value,
    is_tv_token_invalid, map_http_status_error, map_reqwest_error, map_tv_api_error,
    map_web_api_error, map_web_http_status_error, select_raw_streaming_url,
    unescape_basic_html_entities,
};

use super::{RequestError, RequestResult};

pub const DEFAULT_QUARK_WEB_API_BASE: &str = "https://drive-pc.quark.cn";
pub const DEFAULT_QUARK_TV_API_BASE: &str = "https://open-api-drive.quark.cn";
pub const DEFAULT_QUARK_TV_AUTH_SERVER_BASE: &str = "http://api.extscreen.com/quarkdrive";

pub(super) const QUARK_TV_CLIENT_ID: &str = "d3194e61504e493eb6222857bccfed94";
pub(super) const QUARK_TV_SIGN_KEY: &str = "kw2dvtd7p4t3pjl2d9ed9yc8yej8kw2d";
pub(super) const QUARK_TV_APP_VER: &str = "1.8.2.2";
pub(super) const QUARK_TV_CHANNEL: &str = "GENERAL";
pub(super) const QUARK_TV_DEVICE_BRAND: &str = "Xiaomi";
pub(super) const QUARK_TV_PLATFORM: &str = "tv";
pub(super) const QUARK_TV_DEVICE_NAME: &str = "M2004J7AC";
pub(super) const QUARK_TV_DEVICE_MODEL: &str = "M2004J7AC";
pub(super) const QUARK_TV_BUILD_DEVICE: &str = "M2004J7AC";
pub(super) const QUARK_TV_BUILD_PRODUCT: &str = "M2004J7AC";
pub(super) const QUARK_TV_DEVICE_GPU: &str = "Adreno (TM) 550";
pub(super) const QUARK_TV_ACTIVITY_RECT: &str = "{}";
pub(super) const QUARK_TV_UA: &str = "Mozilla/5.0 (Linux; U; Android 13; zh-cn; M2004J7AC Build/UKQ1.231108.001) AppleWebKit/533.1 (KHTML, like Gecko) Mobile Safari/533.1";

const QUARK_WEB_ORIGIN: &str = "https://pan.quark.cn";
const QUARK_WEB_REFERER: &str = "https://pan.quark.cn/";
const QUARK_DESKTOP_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) quark-cloud-drive/2.5.56 Chrome/100.0.4896.160 Electron/18.3.5.12-a038f7b798 Safari/537.36 Channel/pckk_other_ch";

pub(crate) const TV_TOKEN_CACHE_FILE: &str = "tv_token.json";
pub(crate) const WEB_SESSION_CACHE_FILE: &str = "web_session.json";

const TASK_POLL_MAX_ATTEMPTS: usize = 30;
const TASK_POLL_INTERVAL_MS: u64 = 250;

pub(super) static QUARK_HTTP_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .expect("failed to create quark http client")
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuarkBaseUrls {
    pub web_api_base: String,
    pub tv_api_base: String,
    pub tv_auth_server_base: String,
}

impl Default for QuarkBaseUrls {
    fn default() -> Self {
        Self {
            web_api_base: DEFAULT_QUARK_WEB_API_BASE.to_owned(),
            tv_api_base: DEFAULT_QUARK_TV_API_BASE.to_owned(),
            tv_auth_server_base: DEFAULT_QUARK_TV_AUTH_SERVER_BASE.to_owned(),
        }
    }
}

impl QuarkBaseUrls {
    fn normalized(mut self) -> Self {
        self.web_api_base = self.web_api_base.trim_end_matches('/').to_owned();
        self.tv_api_base = self.tv_api_base.trim_end_matches('/').to_owned();
        self.tv_auth_server_base = self.tv_auth_server_base.trim_end_matches('/').to_owned();
        if self.tv_auth_server_base.is_empty() {
            self.tv_auth_server_base = DEFAULT_QUARK_TV_AUTH_SERVER_BASE.to_owned();
        }
        self
    }
}

#[derive(Debug, Clone)]
pub struct QuarkShareClient {
    web_api_base: String,
}

impl Default for QuarkShareClient {
    fn default() -> Self {
        Self::new(DEFAULT_QUARK_WEB_API_BASE)
    }
}

impl QuarkShareClient {
    pub fn new(web_api_base: &str) -> Self {
        let base = web_api_base.trim().trim_end_matches('/');
        Self {
            web_api_base: if base.is_empty() {
                DEFAULT_QUARK_WEB_API_BASE.to_owned()
            } else {
                base.to_owned()
            },
        }
    }

    pub async fn get_share_stoken(&self, pwd_id: &str, passcode: &str) -> RequestResult<String> {
        let url = format!("{}/1/clouddrive/share/sharepage/token", self.web_api_base);
        let response = QUARK_HTTP_CLIENT
            .post(&url)
            .header("Accept", "application/json, text/plain, */*")
            .header("Origin", QUARK_WEB_ORIGIN)
            .header("Referer", QUARK_WEB_REFERER)
            .header("User-Agent", QUARK_DESKTOP_UA)
            .query(&[("pr", "ucpro"), ("fr", "pc")])
            .json(&serde_json::json!({
                "pwd_id": pwd_id,
                "passcode": passcode,
            }))
            .send()
            .await
            .map_err(|e| map_reqwest_error(e, &[]))?;

        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|e| map_reqwest_error(e, &[]))?;
        if let Ok(env) = serde_json::from_str::<WebEnvelope<ShareTokenData>>(&text) {
            if env.code != 0 || env.status >= 400 {
                return Err(map_web_api_error(
                    env.status,
                    env.code,
                    &env.message,
                    "share/sharepage/token",
                ));
            }
            let data = env.data.ok_or_else(|| {
                RequestError::Other("quark share/sharepage/token returned no data".to_owned())
            })?;
            return Ok(data.stoken);
        }
        if !status.is_success() {
            return Err(map_web_http_status_error(status, &url, &text, &[]));
        }
        Err(RequestError::Other(
            "failed to decode quark share/sharepage/token response".to_owned(),
        ))
    }

    pub async fn list_share_files(
        &self,
        pwd_id: &str,
        passcode: &str,
        stoken: &str,
        pdir_fid: &str,
    ) -> RequestResult<Vec<QuarkShareEntry>> {
        let mut results = Vec::new();
        let mut page = 1usize;
        let page_size = 100usize;

        loop {
            let url = format!("{}/1/clouddrive/share/sharepage/detail", self.web_api_base);
            let page_str = page.to_string();
            let size_str = page_size.to_string();
            let response = QUARK_HTTP_CLIENT
                .get(&url)
                .header("Accept", "application/json, text/plain, */*")
                .header("Origin", QUARK_WEB_ORIGIN)
                .header("Referer", QUARK_WEB_REFERER)
                .header("User-Agent", QUARK_DESKTOP_UA)
                .query(&[
                    ("pr", "ucpro"),
                    ("fr", "pc"),
                    ("pwd_id", pwd_id),
                    ("passcode", passcode),
                    ("stoken", stoken),
                    ("pdir_fid", pdir_fid),
                    ("force", "0"),
                    ("_page", page_str.as_str()),
                    ("_size", size_str.as_str()),
                    ("_fetch_banner", "0"),
                    ("_fetch_share", "0"),
                    ("_fetch_total", "1"),
                    ("_sort", "file_type:asc,updated_at:desc"),
                ])
                .send()
                .await
                .map_err(|e| map_reqwest_error(e, &[]))?;

            let status = response.status();
            let text = response
                .text()
                .await
                .map_err(|e| map_reqwest_error(e, &[]))?;
            let env: WebEnvelope<ShareDetailData> = match serde_json::from_str(&text) {
                Ok(v) => v,
                Err(err) => {
                    if !status.is_success() {
                        return Err(map_web_http_status_error(status, &url, &text, &[]));
                    }
                    return Err(RequestError::Other(format!(
                        "decode quark share detail failed: {err}"
                    )));
                }
            };
            if env.code != 0 || env.status >= 400 {
                return Err(map_web_api_error(
                    env.status,
                    env.code,
                    &env.message,
                    "share/sharepage/detail",
                ));
            }
            let list = env.data.map(|d| d.list).unwrap_or_default();
            let fetched = list.len();
            for item in list {
                let is_dir = item.is_directory();
                results.push(QuarkShareEntry {
                    fid: item.fid,
                    file_name: unescape_basic_html_entities(&item.file_name),
                    size: item.size,
                    share_fid_token: item.share_fid_token,
                    is_dir,
                    md5: decode_valid_md5(item.md5.as_deref()),
                });
            }
            let total = env.metadata.as_ref().map(|m| m.total).unwrap_or(0);
            if fetched == 0 || fetched < page_size || (total > 0 && results.len() >= total) {
                break;
            }
            page += 1;
        }

        Ok(results)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Credentials {
    pub cookie: String,
    pub refresh_token: String,
    pub device_id: String,
}

#[derive(Debug, Clone)]
pub struct QuarkDriveClient {
    credentials: Arc<Credentials>,
    cache_dir: String,
    bases: QuarkBaseUrls,
    tv_token: Arc<RwLock<Option<CachedTvToken>>>,
    web_session: Arc<RwLock<Option<CachedWebSession>>>,
    generated_device_id: Arc<RwLock<Option<String>>>,
    web_session_present: Arc<AtomicBool>,
    tv_token_present: Arc<AtomicBool>,
    manual_cookie_invalidated: Arc<AtomicBool>,
    refresh_lock: Arc<Mutex<()>>,
    delete_lock: Arc<Mutex<()>>,
    auth_generation: Arc<AtomicU64>,
    persist_token_cache: Arc<AtomicBool>,
    persist_web_cache: Arc<AtomicBool>,
    qr_sessions: Arc<Mutex<HashMap<String, ActiveQrSession>>>,
    qr_seq: Arc<AtomicU64>,
    task_poll_interval: Duration,
}

impl Default for QuarkDriveClient {
    fn default() -> Self {
        Self::new("", "", "", "", QuarkBaseUrls::default())
    }
}

impl QuarkDriveClient {
    pub fn new(
        cookie: &str,
        refresh_token: &str,
        device_id: &str,
        cache_dir: &str,
        bases: QuarkBaseUrls,
    ) -> Self {
        let creds = Credentials {
            cookie: cookie.trim().to_owned(),
            refresh_token: refresh_token.trim().to_owned(),
            device_id: device_id.trim().to_owned(),
        };
        let bases = bases.normalized();

        let cached_tv = read_json_cache_file::<CachedTvToken>(cache_dir, TV_TOKEN_CACHE_FILE)
            .filter(|tok| {
                let manual_rt = creds.refresh_token.as_str();
                if !manual_rt.is_empty() && tok.source_refresh_token != manual_rt {
                    return false;
                }
                let manual_dev = creds.device_id.as_str();
                manual_dev.is_empty() || tok.device_id == manual_dev
            });
        let tv_present = cached_tv.is_some();

        let desired_cookie_hash = cookie_fingerprint(&creds.cookie);
        let cached_web =
            read_json_cache_file::<CachedWebSession>(cache_dir, WEB_SESSION_CACHE_FILE).filter(
                |sess| {
                    !creds.cookie.is_empty()
                        && !sess.cookie.trim().is_empty()
                        && sess.source_cookie_hash == desired_cookie_hash
                },
            );
        let web_present = cached_web.is_some();

        Self {
            credentials: Arc::new(creds),
            cache_dir: cache_dir.to_owned(),
            bases,
            tv_token: Arc::new(RwLock::new(cached_tv)),
            web_session: Arc::new(RwLock::new(cached_web)),
            generated_device_id: Arc::new(RwLock::new(None)),
            web_session_present: Arc::new(AtomicBool::new(web_present)),
            tv_token_present: Arc::new(AtomicBool::new(tv_present)),
            manual_cookie_invalidated: Arc::new(AtomicBool::new(false)),
            refresh_lock: Arc::new(Mutex::new(())),
            delete_lock: Arc::new(Mutex::new(())),
            auth_generation: Arc::new(AtomicU64::new(0)),
            persist_token_cache: Arc::new(AtomicBool::new(true)),
            persist_web_cache: Arc::new(AtomicBool::new(true)),
            qr_sessions: Arc::new(Mutex::new(HashMap::new())),
            qr_seq: Arc::new(AtomicU64::new(0)),
            task_poll_interval: Duration::from_millis(TASK_POLL_INTERVAL_MS),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_task_poll_interval(mut self, interval: Duration) -> Self {
        self.task_poll_interval = interval;
        self
    }

    pub fn tv_identity_differs(
        &self,
        refresh_token: &str,
        device_id: &str,
        tv_auth_server_base: &str,
    ) -> bool {
        let norm_auth = tv_auth_server_base.trim().trim_end_matches('/');
        let effective_auth = if norm_auth.is_empty() {
            DEFAULT_QUARK_TV_AUTH_SERVER_BASE
        } else {
            norm_auth
        };
        self.credentials.refresh_token != refresh_token.trim()
            || self.credentials.device_id != device_id.trim()
            || self.bases.tv_auth_server_base != effective_auth
    }

    pub fn clone_with_cookie(&self, cookie: &str) -> Self {
        let trimmed = cookie.trim();
        let cookie_changed = self.credentials.cookie != trimmed;
        let next_creds = Credentials {
            cookie: trimmed.to_owned(),
            refresh_token: self.credentials.refresh_token.clone(),
            device_id: self.credentials.device_id.clone(),
        };
        let (web_session, web_session_present, manual_cookie_invalidated, persist_web_cache) =
            if cookie_changed {
                // Stop in-flight requests on the superseded snapshot from mutating web_session.json.
                self.persist_web_cache.store(false, Ordering::SeqCst);
                auth::remove_cache_file(&self.cache_dir, WEB_SESSION_CACHE_FILE);
                (
                    Arc::new(RwLock::new(None)),
                    Arc::new(AtomicBool::new(false)),
                    Arc::new(AtomicBool::new(false)),
                    Arc::new(AtomicBool::new(true)),
                )
            } else {
                (
                    self.web_session.clone(),
                    self.web_session_present.clone(),
                    self.manual_cookie_invalidated.clone(),
                    self.persist_web_cache.clone(),
                )
            };
        Self {
            credentials: Arc::new(next_creds),
            cache_dir: self.cache_dir.clone(),
            bases: self.bases.clone(),
            tv_token: self.tv_token.clone(),
            web_session,
            generated_device_id: self.generated_device_id.clone(),
            web_session_present,
            tv_token_present: self.tv_token_present.clone(),
            manual_cookie_invalidated,
            refresh_lock: self.refresh_lock.clone(),
            delete_lock: self.delete_lock.clone(),
            auth_generation: self.auth_generation.clone(),
            persist_token_cache: self.persist_token_cache.clone(),
            persist_web_cache,
            qr_sessions: self.qr_sessions.clone(),
            qr_seq: self.qr_seq.clone(),
            task_poll_interval: self.task_poll_interval,
        }
    }

    async fn require_cookie(&self) -> RequestResult<String> {
        self.effective_cookie().await.ok_or_else(|| {
            RequestError::BadRequest(
                "夸克网盘未配置有效网页 Cookie，请在设置中填写夸克 Cookie 后重试".to_owned(),
            )
        })
    }

    async fn web_request<T: DeserializeOwned>(
        &self,
        method: reqwest::Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&serde_json::Value>,
    ) -> RequestResult<WebEnvelope<T>> {
        self.web_request_raw(method, path, query, body)
            .await
            .map_err(|e| e.err)
    }

    async fn web_request_raw<T: DeserializeOwned>(
        &self,
        method: reqwest::Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&serde_json::Value>,
    ) -> Result<WebEnvelope<T>, QuarkWebError> {
        let cookie = self
            .require_cookie()
            .await
            .map_err(|err| QuarkWebError { code: None, err })?;
        self.web_request_with_cookie_raw(method, path, query, body, &cookie)
            .await
            .map(|(env, _)| env)
    }

    async fn web_request_with_cookie_raw<T: DeserializeOwned>(
        &self,
        method: reqwest::Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&serde_json::Value>,
        cookie: &str,
    ) -> Result<(WebEnvelope<T>, Option<String>), QuarkWebError> {
        let url = format!("{}/1/clouddrive{}", self.bases.web_api_base, path);
        let mut req = QUARK_HTTP_CLIENT
            .request(method, &url)
            .header("Cookie", cookie)
            .header("Accept", "application/json, text/plain, */*")
            .header("Origin", QUARK_WEB_ORIGIN)
            .header("Referer", QUARK_WEB_REFERER)
            .header("User-Agent", QUARK_DESKTOP_UA)
            .query(&[("pr", "ucpro"), ("fr", "pc")])
            .query(query);
        if let Some(json_body) = body {
            req = req.json(json_body);
        }

        let secrets = [cookie];
        let response = req.send().await.map_err(|e| QuarkWebError {
            code: None,
            err: map_reqwest_error(e, &secrets),
        })?;

        let status = response.status();
        let rotated_puus = extract_set_cookie_value(response.headers(), "__puus");
        let text = response.text().await.map_err(|e| QuarkWebError {
            code: None,
            err: map_reqwest_error(e, &secrets),
        })?;

        if let Some(ref puus) = rotated_puus {
            self.rotate_puus_cookie(puus).await;
        }

        if let Ok(env) = serde_json::from_str::<WebEnvelope<T>>(&text) {
            if env.code != 0 || env.status >= 400 {
                let err = map_web_api_error(env.status, env.code, &env.message, path);
                if matches!(err, RequestError::Unauthorized) {
                    self.invalidate_web_session().await;
                }
                return Err(QuarkWebError {
                    code: Some(env.code),
                    err,
                });
            }
            return Ok((env, rotated_puus));
        }

        if !status.is_success() {
            let err = map_web_http_status_error(status, &url, &text, &secrets);
            if matches!(err, RequestError::Unauthorized) {
                self.invalidate_web_session().await;
            }
            return Err(QuarkWebError { code: None, err });
        }

        Err(QuarkWebError {
            code: None,
            err: RequestError::Other(format!("failed to decode quark web api {path} response")),
        })
    }

    async fn tv_request<T: DeserializeOwned>(
        &self,
        method: reqwest::Method,
        pathname: &str,
        extra_query: &[(&str, &str)],
    ) -> RequestResult<T> {
        let access_token = self.get_tv_access_token().await?;
        match self
            .tv_request_once::<T>(method.clone(), pathname, &access_token, extra_query)
            .await
        {
            Ok(data) => Ok(data),
            Err(TvAttemptError::TokenInvalid) => {
                let refreshed = self.force_refresh_tv_token().await?;
                self.tv_request_once::<T>(method, pathname, &refreshed, extra_query)
                    .await
                    .map_err(TvAttemptError::into_request_error)
            }
            Err(other) => Err(other.into_request_error()),
        }
    }

    async fn tv_request_once<T: DeserializeOwned>(
        &self,
        method: reqwest::Method,
        pathname: &str,
        access_token: &str,
        extra_query: &[(&str, &str)],
    ) -> Result<T, TvAttemptError> {
        let device_id = self.effective_device_id().await;
        let secrets = [access_token];
        let (status, text, url) = self
            .send_tv_signed_request(
                method,
                pathname,
                &device_id,
                access_token,
                extra_query,
                &secrets,
            )
            .await
            .map_err(TvAttemptError::Other)?;

        if let Ok(env) = serde_json::from_str::<TvEnvelope<T>>(&text) {
            if is_tv_token_invalid(env.status, env.errno, &env.error_info) {
                return Err(TvAttemptError::TokenInvalid);
            }
            if env.status >= 400 || env.errno != 0 {
                return Err(TvAttemptError::Other(map_tv_api_error(
                    env.status,
                    env.errno,
                    &env.error_info,
                    pathname,
                )));
            }
            return env.data.ok_or_else(|| {
                TvAttemptError::Other(RequestError::Other(format!(
                    "quark tv {pathname} returned no data"
                )))
            });
        }

        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(TvAttemptError::TokenInvalid);
        }
        if !status.is_success() {
            return Err(TvAttemptError::Other(map_http_status_error(
                status, &url, &text, &secrets,
            )));
        }

        Err(TvAttemptError::Other(RequestError::Other(format!(
            "failed to decode quark tv {pathname} response"
        ))))
    }

    pub async fn tv_user_info(&self) -> RequestResult<QuarkUserInfo> {
        let data: TvUserInfoData = self
            .tv_request(reqwest::Method::GET, "/user", &[("method", "user_info")])
            .await?;
        Ok(QuarkUserInfo {
            nickname: data.nickname,
        })
    }

    /// Explicitly verifies the configured Web/PC cookie channel against root `/file/sort`,
    /// even if an earlier request marked the manual cookie invalidated.
    pub async fn verify_web_root(&self) -> RequestResult<Vec<QuarkFile>> {
        let cookie = match self.effective_cookie().await {
            Some(c) => c,
            None => {
                let configured = self.credentials.cookie.trim();
                if configured.is_empty() {
                    return Err(RequestError::BadRequest(
                        "夸克网盘未配置有效网页 Cookie，请在设置中填写夸克 Cookie 后重试"
                            .to_owned(),
                    ));
                }
                configured.to_owned()
            }
        };
        let (env, rotated_puus): (WebEnvelope<SortListData>, Option<String>) = self
            .web_request_with_cookie_raw(
                reqwest::Method::GET,
                "/file/sort",
                &[
                    ("pdir_fid", "0"),
                    ("_page", "1"),
                    ("_size", "100"),
                    ("_fetch_total", "1"),
                    ("fetch_all_file", "1"),
                    ("fetch_risk_file_name", "1"),
                    ("_sort", "file_type:asc,file_name:asc"),
                ],
                None,
                &cookie,
            )
            .await
            .map_err(|e| e.err)?;
        // A successful explicit verification restores manual cookie validity.
        self.manual_cookie_invalidated
            .store(false, Ordering::SeqCst);
        if let Some(puus) = rotated_puus {
            self.rotate_puus_cookie(&puus).await;
        }
        Ok(env
            .data
            .map(|d| d.list)
            .unwrap_or_default()
            .into_iter()
            .map(|item| {
                let is_dir = item.is_directory();
                QuarkFile {
                    fid: item.fid,
                    file_name: unescape_basic_html_entities(&item.file_name),
                    size: item.size,
                    is_dir,
                    md5: decode_valid_md5(item.md5.as_deref()),
                }
            })
            .collect())
    }

    pub async fn list_files_web(&self, dir_id: &str) -> RequestResult<Vec<QuarkFile>> {
        let mut results = Vec::new();
        let mut page = 1usize;
        let page_size = 100usize;
        loop {
            let page_str = page.to_string();
            let size_str = page_size.to_string();
            let env: WebEnvelope<SortListData> = self
                .web_request(
                    reqwest::Method::GET,
                    "/file/sort",
                    &[
                        ("pdir_fid", dir_id),
                        ("_page", page_str.as_str()),
                        ("_size", size_str.as_str()),
                        ("_fetch_total", "1"),
                        ("fetch_all_file", "1"),
                        ("fetch_risk_file_name", "1"),
                        ("_sort", "file_type:asc,file_name:asc"),
                    ],
                    None,
                )
                .await?;
            let list = env.data.map(|d| d.list).unwrap_or_default();
            let fetched = list.len();
            for item in list {
                let is_dir = item.is_directory();
                results.push(QuarkFile {
                    fid: item.fid,
                    file_name: unescape_basic_html_entities(&item.file_name),
                    size: item.size,
                    is_dir,
                    md5: decode_valid_md5(item.md5.as_deref()),
                });
            }
            let total = env.metadata.as_ref().map(|m| m.total).unwrap_or(0);
            if fetched == 0 || fetched < page_size || (total > 0 && results.len() >= total) {
                break;
            }
            page += 1;
        }
        Ok(results)
    }

    pub async fn list_files_tv(&self, dir_id: &str) -> RequestResult<Vec<QuarkFile>> {
        let mut results = Vec::new();
        let mut page_index = 0usize;
        let page_size = 100usize;
        loop {
            let idx_str = page_index.to_string();
            let size_str = page_size.to_string();
            let data: TvFilesData = self
                .tv_request(
                    reqwest::Method::GET,
                    "/file",
                    &[
                        ("method", "list"),
                        ("parent_fid", dir_id),
                        ("order_by", "1"),
                        ("desc", "0"),
                        ("category", ""),
                        ("source", ""),
                        ("ex_source", ""),
                        ("list_all", "0"),
                        ("page_size", size_str.as_str()),
                        ("page_index", idx_str.as_str()),
                    ],
                )
                .await?;
            let fetched = data.files.len();
            for item in data.files {
                results.push(QuarkFile {
                    fid: item.fid,
                    file_name: unescape_basic_html_entities(&item.filename),
                    size: item.size,
                    is_dir: item.isdir == 1,
                    md5: None,
                });
            }
            if fetched == 0
                || fetched < page_size
                || (data.total_count > 0 && results.len() >= data.total_count)
            {
                break;
            }
            page_index += 1;
        }
        Ok(results)
    }

    pub async fn list_files(&self, dir_id: &str) -> RequestResult<Vec<QuarkFile>> {
        if self.effective_cookie().await.is_some() {
            self.list_files_web(dir_id).await
        } else if self.has_tv_auth_sync() {
            self.list_files_tv(dir_id).await
        } else {
            Err(RequestError::BadRequest(
                "夸克网盘未配置有效 Cookie 或 TV 授权，请先配置凭证后重试".to_owned(),
            ))
        }
    }

    pub async fn mkdir(&self, parent_dir_id: &str, name: &str) -> RequestResult<String> {
        let env: WebEnvelope<MkdirData> = self
            .web_request(
                reqwest::Method::POST,
                "/file",
                &[],
                Some(&serde_json::json!({
                    "pdir_fid": parent_dir_id,
                    "file_name": name,
                    "dir_path": "",
                    "dir_init_lock": false,
                })),
            )
            .await?;
        let fid = env
            .data
            .map(|d| d.fid)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| RequestError::Other("quark mkdir returned empty fid".to_owned()))?;
        Ok(fid)
    }

    pub async fn rename(&self, fid: &str, new_name: &str) -> RequestResult<()> {
        let _: WebEnvelope<serde_json::Value> = self
            .web_request(
                reqwest::Method::POST,
                "/file/rename",
                &[],
                Some(&serde_json::json!({
                    "fid": fid,
                    "file_name": new_name,
                })),
            )
            .await?;
        Ok(())
    }

    pub async fn trash_files(&self, file_ids: &[String]) -> RequestResult<()> {
        if file_ids.is_empty() {
            return Ok(());
        }
        let _lock = self.delete_lock.lock().await;
        let env: WebEnvelope<TaskStartData> = self
            .web_request(
                reqwest::Method::POST,
                "/file/delete",
                &[],
                Some(&serde_json::json!({
                    "action_type": 1,
                    "filelist": file_ids,
                    "exclude_fids": [],
                })),
            )
            .await?;
        if let Some(data) = env.data
            && !data.finish
            && !data.task_id.trim().is_empty()
        {
            let _ = self.poll_task(&data.task_id).await?;
        }
        Ok(())
    }

    async fn send_share_save_request(
        &self,
        pwd_id: &str,
        stoken: &str,
        fid: &str,
        fid_token: &str,
        target_parent_dir_id: &str,
    ) -> Result<WebEnvelope<TaskStartData>, QuarkWebError> {
        self.web_request_raw(
            reqwest::Method::POST,
            "/share/sharepage/save",
            &[],
            Some(&serde_json::json!({
                "fid_list": [fid],
                "fid_token_list": [fid_token],
                "to_pdir_fid": target_parent_dir_id,
                "pwd_id": pwd_id,
                "stoken": stoken,
                "pdir_fid": "0",
                "scene": "link",
            })),
        )
        .await
    }

    pub async fn save_share_file(
        &self,
        pwd_id: &str,
        passcode: &str,
        fid: &str,
        fid_token: &str,
        target_parent_dir_id: &str,
    ) -> RequestResult<String> {
        let share_client = QuarkShareClient::new(&self.bases.web_api_base);
        let mut payload = decode_share_file_token(fid_token);
        if payload.stoken.is_empty() {
            payload.stoken = share_client.get_share_stoken(pwd_id, passcode).await?;
        }
        let env = match self
            .send_share_save_request(
                pwd_id,
                &payload.stoken,
                fid,
                &payload.fid_token,
                target_parent_dir_id,
            )
            .await
        {
            Ok(env) => env,
            Err(QuarkWebError {
                code: Some(QUARK_CODE_SHARE_TOKEN_INVALID),
                err,
            }) => {
                let Some(pdir_fid) = payload.pdir_fid.as_deref() else {
                    return Err(err);
                };
                let fresh_stoken = share_client.get_share_stoken(pwd_id, passcode).await?;
                let entries = share_client
                    .list_share_files(pwd_id, passcode, &fresh_stoken, pdir_fid)
                    .await?;
                let Some(fresh_entry) = entries
                    .into_iter()
                    .find(|entry| entry.fid == fid && !entry.share_fid_token.trim().is_empty())
                else {
                    return Err(err);
                };
                self.send_share_save_request(
                    pwd_id,
                    &fresh_stoken,
                    fid,
                    fresh_entry.share_fid_token.trim(),
                    target_parent_dir_id,
                )
                .await
                .map_err(|retry_err| retry_err.err)?
            }
            Err(other) => return Err(other.err),
        };
        let task_id = env
            .data
            .map(|d| d.task_id)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                RequestError::Other("quark share/sharepage/save returned empty task_id".to_owned())
            })?;
        let saved_fids = self.poll_task(&task_id).await?;
        saved_fids.into_iter().next().ok_or_else(|| {
            RequestError::Other(
                "quark share save task completed without save_as_top_fids".to_owned(),
            )
        })
    }

    async fn poll_task(&self, task_id: &str) -> RequestResult<Vec<String>> {
        for retry_index in 0..TASK_POLL_MAX_ATTEMPTS {
            let idx_str = retry_index.to_string();
            let env: WebEnvelope<TaskStatusData> = self
                .web_request(
                    reqwest::Method::GET,
                    "/task",
                    &[("task_id", task_id), ("retry_index", idx_str.as_str())],
                    None,
                )
                .await?;
            let data = env.data.ok_or_else(|| {
                RequestError::Other("quark /task response returned no data".to_owned())
            })?;
            match data.status {
                2 => {
                    return Ok(data.save_as.map(|s| s.save_as_top_fids).unwrap_or_default());
                }
                0 | 1 => {
                    if retry_index + 1 < TASK_POLL_MAX_ATTEMPTS {
                        tokio::time::sleep(self.task_poll_interval).await;
                    }
                }
                other => {
                    return Err(RequestError::Other(format!(
                        "quark task '{task_id}' failed with status {other}"
                    )));
                }
            }
        }
        Err(RequestError::Timeout(format!(
            "quark task '{task_id}' polling timed out"
        )))
    }

    pub async fn get_tv_download_url(&self, fid: &str) -> RequestResult<String> {
        let data: TvDownloadData = self
            .tv_request(
                reqwest::Method::GET,
                "/file",
                &[
                    ("method", "download"),
                    ("group_by", "source"),
                    ("fid", fid),
                    ("resolution", "low,normal,high,super,2k,4k"),
                    ("support", "dolby_vision"),
                ],
            )
            .await?;
        if data.download_url.trim().is_empty() {
            return Err(RequestError::NotFound(format!(
                "quark tv download returned empty download_url for fid '{fid}'"
            )));
        }
        Ok(data.download_url)
    }

    pub async fn get_tv_raw_streaming_url(&self, fid: &str) -> RequestResult<Option<String>> {
        let data: TvStreamingData = self
            .tv_request(
                reqwest::Method::GET,
                "/file",
                &[
                    ("method", "streaming"),
                    ("group_by", "source"),
                    ("fid", fid),
                    ("resolution", "low,normal,high,super,2k,4k"),
                    ("support", "dolby_vision"),
                ],
            )
            .await?;
        Ok(select_raw_streaming_url(&data.video_info))
    }

    pub async fn get_tv_playback_url(&self, fid: &str) -> RequestResult<String> {
        match self.get_tv_raw_streaming_url(fid).await {
            Ok(Some(url)) => Ok(url),
            Ok(None) => {
                tracing::debug!(
                    fid = %fid,
                    "quark tv streaming returned no accessible raw direct url; falling back to download"
                );
                self.get_tv_download_url(fid).await
            }
            Err(
                err @ (RequestError::Unauthorized
                | RequestError::TooManyRequests
                | RequestError::Timeout(_)
                | RequestError::ConnectError(_)),
            ) => Err(err),
            Err(err) => {
                tracing::debug!(
                    fid = %fid,
                    error = %err,
                    "quark tv streaming failed; falling back to download"
                );
                self.get_tv_download_url(fid).await
            }
        }
    }

    pub async fn get_web_download_url(&self, fid: &str) -> RequestResult<String> {
        let env: WebEnvelope<Vec<WebDownloadItem>> = self
            .web_request(
                reqwest::Method::POST,
                "/file/download",
                &[],
                Some(&serde_json::json!({ "fids": [fid] })),
            )
            .await?;
        let item = env
            .data
            .unwrap_or_default()
            .into_iter()
            .find(|i| !i.download_url.trim().is_empty() && (i.fid.is_empty() || i.fid == fid))
            .ok_or_else(|| {
                RequestError::NotFound(format!("quark web download url missing for fid '{fid}'"))
            })?;
        Ok(item.download_url)
    }

    pub async fn download_file_to_path(&self, fid: &str, local_path: &str) -> RequestResult<()> {
        let download_url = self.get_web_download_url(fid).await?;
        let cookie = self.require_cookie().await?;
        let secrets = [cookie.as_str()];
        let response = QUARK_HTTP_CLIENT
            .get(&download_url)
            .header("Cookie", &cookie)
            .header("Referer", QUARK_WEB_REFERER)
            .header("User-Agent", QUARK_DESKTOP_UA)
            .send()
            .await
            .map_err(|e| map_reqwest_error(e, &secrets))?;

        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(map_web_http_status_error(
                status,
                &download_url,
                &body,
                &secrets,
            ));
        }

        if let Some(parent) = std::path::Path::new(local_path).parent()
            && !parent.as_os_str().is_empty()
        {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| RequestError::Other(format!("create local dir failed: {e}")))?;
        }
        let mut file = tokio::fs::File::create(local_path)
            .await
            .map_err(|e| RequestError::Other(format!("create local file failed: {e}")))?;
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let bytes = chunk.map_err(|e| map_reqwest_error(e, &secrets))?;
            file.write_all(&bytes)
                .await
                .map_err(|e| RequestError::Other(format!("write local file failed: {e}")))?;
        }
        file.flush()
            .await
            .map_err(|e| RequestError::Other(format!("flush local file failed: {e}")))?;
        Ok(())
    }
}

struct QuarkWebError {
    code: Option<i32>,
    err: RequestError,
}

enum TvAttemptError {
    TokenInvalid,
    Other(RequestError),
}

impl TvAttemptError {
    fn into_request_error(self) -> RequestError {
        match self {
            Self::TokenInvalid => RequestError::Unauthorized,
            Self::Other(err) => err,
        }
    }
}

#[cfg(test)]
#[path = "../quark_tests.rs"]
mod tests;
