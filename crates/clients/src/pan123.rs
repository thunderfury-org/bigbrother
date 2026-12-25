fn normalize_auth_server_base_url(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        DEFAULT_AUTH_SERVER_BASE_URL.to_owned()
    } else {
        trimmed.trim_end_matches("/").to_owned()
    }
}

use std::{
    collections::HashMap,
    fs,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use base64::{Engine, engine::general_purpose};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::json;
use tokio::sync::{Mutex, RwLock};

use super::{RequestError, RequestResult, http};

const OPEN_API_BASE: &str = "https://open-api.123pan.com";
const WEB_API_BASE: &str = "https://yun.123pan.com/b";
const LOGIN_API_BASE: &str = "https://login.123pan.com";
const DEFAULT_AUTH_SERVER_BASE_URL: &str = "https://api.oplist.org";

const PLATFORM_KEY: &str = "Platform";
const PLATFORM_VALUE: &str = "open_platform";

const TOKEN_CACHE_FILE: &str = "open_api_token.json";

#[derive(Debug, Deserialize)]
struct CommonResponse<T> {
    code: i32,
    message: String,
    data: Option<T>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct File {
    #[serde(rename = "FileId", alias = "fileId", alias = "fileID")]
    pub file_id: i64,
    #[serde(rename = "FileName", alias = "filename")]
    pub file_name: String,
    /// 0: file, 1: folder
    #[serde(rename = "Type", alias = "type")]
    pub file_type: i32,
    #[serde(rename = "Size", alias = "size")]
    pub size: u64,
    #[serde(rename = "Etag", alias = "etag")]
    pub etag: String,
    #[allow(dead_code)]
    #[serde(default, alias = "parentFileId")]
    pub parent_file_id: Option<i64>,
    /// 0: normal, 1: in trash
    #[serde(default)]
    pub trashed: i32,
}

impl File {
    pub fn is_dir(&self) -> bool {
        self.file_type == 1
    }
}

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchPathFile {
    pub file_id: i64,
    pub file_name: String,
    pub is_dir: bool,
    pub path: String,
}

#[derive(Debug, Deserialize)]
struct OpenApiFileListResponse {
    #[serde(default, rename = "lastFileId")]
    last_file_id: i64,
    #[serde(default, rename = "Next", alias = "next")]
    next: String,
    #[serde(default, rename = "InfoList", alias = "fileList")]
    file_list: Vec<File>,
}

#[derive(Debug, Deserialize)]
struct FastUploadResponse {
    #[serde(alias = "Reuse", alias = "reuse")]
    reuse: bool,
    #[serde(alias = "fileID", alias = "FileId")]
    file_id: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct MkdirResponse {
    #[serde(rename = "dirID")]
    dir_id: i64,
}

#[derive(Debug, Deserialize)]
struct TrashResponse {}

#[derive(Debug, Deserialize)]
struct FileDetail {
    #[serde(rename = "FileId", alias = "fileId", alias = "fileID")]
    file_id: i64,
    #[serde(rename = "FileName", alias = "filename")]
    file_name: String,
    #[serde(default, alias = "parentFileID", alias = "parentFileId")]
    parent_file_id: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct MultiGetResponse {
    #[serde(rename = "infoList", alias = "fileList")]
    file_list: Vec<FileDetail>,
}

#[derive(Debug, Deserialize)]
struct DownloadInfo {
    #[serde(rename = "downloadUrl")]
    download_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedToken {
    #[serde(rename = "token")]
    access_token: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(rename = "expire", with = "time::serde::rfc3339")]
    expired_at: time::OffsetDateTime,
}

#[derive(Debug, Deserialize)]
struct RefreshTokenResp {
    #[serde(default, rename = "access_token")]
    access_token: String,
    #[serde(default, rename = "refresh_token")]
    refresh_token: String,
    #[serde(default, rename = "expires_in")]
    expires_in: i64,
    #[serde(default)]
    code: i32,
    #[serde(default)]
    message: String,
    #[serde(default)]
    error_description: String,
    #[serde(default)]
    error: String,
    #[serde(default)]
    text: String,
}

#[derive(Debug, Deserialize)]
struct AuthRequestsResp {
    #[serde(default)]
    text: String,
}

#[derive(Debug, Deserialize)]
struct WebLoginData {
    #[serde(default)]
    token: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CallbackFragmentData {
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default)]
    message_err: String,
}

#[derive(Debug, Clone)]
struct OAuthParams {
    client_id: String,
    redirect_uri: String,
    scope: String,
    state: String,
}

#[derive(Debug, Default, Clone)]
struct Credentials {
    username: String,
    password: String,
    auth_server_base_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthStateSnapshot {
    pub credentials_configured: bool,
    pub access_token_present: bool,
    pub expires_at: Option<time::OffsetDateTime>,
    pub has_refresh_token: bool,
    pub is_expired: bool,
}

#[derive(Debug, Clone)]
pub struct Client {
    credentials: Arc<Credentials>,
    cache_dir: String,
    open_api_base: String,
    web_api_base: String,
    login_api_base: String,
    token: Arc<RwLock<Option<CachedToken>>>,
    refresh_lock: Arc<Mutex<()>>,
    auth_generation: Arc<AtomicU64>,
    persist_token_cache: Arc<AtomicBool>,
}

impl Default for Client {
    fn default() -> Self {
        Self::new("", "", "", "")
    }
}

impl Client {
    pub fn new(
        username: &str,
        password: &str,
        auth_server_base_url: &str,
        cache_dir: &str,
    ) -> Self {
        Self::with_bases(
            username,
            password,
            auth_server_base_url,
            cache_dir,
            OPEN_API_BASE,
            WEB_API_BASE,
            LOGIN_API_BASE,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_open_api_base(
        username: &str,
        password: &str,
        auth_server_base_url: &str,
        cache_dir: &str,
        open_api_base: &str,
    ) -> Self {
        let base = open_api_base.trim_end_matches('/');
        Self::with_bases(
            username,
            password,
            auth_server_base_url,
            cache_dir,
            base,
            base,
            base,
        )
    }

    fn with_bases(
        username: &str,
        password: &str,
        auth_server_base_url: &str,
        cache_dir: &str,
        open_api_base: &str,
        web_api_base: &str,
        login_api_base: &str,
    ) -> Self {
        Self {
            credentials: Arc::new(Credentials {
                username: username.to_owned(),
                password: password.to_owned(),
                auth_server_base_url: normalize_auth_server_base_url(auth_server_base_url),
            }),
            cache_dir: cache_dir.to_owned(),
            open_api_base: open_api_base.to_owned(),
            web_api_base: web_api_base.to_owned(),
            login_api_base: login_api_base.to_owned(),
            token: Arc::new(RwLock::new(None)),
            refresh_lock: Arc::new(Mutex::new(())),
            auth_generation: Arc::new(AtomicU64::new(0)),
            persist_token_cache: Arc::new(AtomicBool::new(true)),
        }
    }

    pub fn identity_differs(&self, username: &str, auth_server_base_url: &str) -> bool {
        self.credentials.username.trim() != username.trim()
            || self.credentials.auth_server_base_url
                != normalize_auth_server_base_url(auth_server_base_url)
    }

    pub fn clone_with_password(&self, password: &str) -> Self {
        let mut next = (*self.credentials).clone();
        next.password = password.to_owned();
        Self {
            credentials: Arc::new(next),
            cache_dir: self.cache_dir.clone(),
            open_api_base: self.open_api_base.clone(),
            web_api_base: self.web_api_base.clone(),
            login_api_base: self.login_api_base.clone(),
            token: self.token.clone(),
            refresh_lock: self.refresh_lock.clone(),
            auth_generation: self.auth_generation.clone(),
            persist_token_cache: self.persist_token_cache.clone(),
        }
    }

    pub async fn clear_token_cache(&self) -> RequestResult<()> {
        let mut guard = self.token.write().await;
        self.auth_generation.fetch_add(1, Ordering::SeqCst);
        *guard = None;
        self.remove_token_cache_file();
        Ok(())
    }

    /// Detach this client handle from on-disk token caching when switching accounts:
    /// removes `open_api_token.json` immediately and prevents in-flight tasks holding this
    /// snapshot from reading or overwriting the new account's disk cache, while preserving
    /// any existing in-memory token so in-flight requests can finish cleanly.
    pub async fn detach_token_cache(&self) {
        let _guard = self.token.write().await;
        self.persist_token_cache.store(false, Ordering::SeqCst);
        self.auth_generation.fetch_add(1, Ordering::SeqCst);
        self.remove_token_cache_file();
    }

    pub fn clone_fresh_with_credentials(
        &self,
        username: &str,
        password: &str,
        auth_server_base_url: &str,
    ) -> Self {
        Self::with_bases(
            username,
            password,
            auth_server_base_url,
            &self.cache_dir,
            &self.open_api_base,
            &self.web_api_base,
            &self.login_api_base,
        )
    }

    fn remove_token_cache_file(&self) {
        if !self.cache_dir.is_empty() {
            let path = format!("{}/{}", self.cache_dir, TOKEN_CACHE_FILE);
            if Path::new(&path).exists() {
                let _ = fs::remove_file(&path);
            }
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn set_token_for_test(&self, token: &str, expired_at: time::OffsetDateTime) {
        let mut guard = self.token.write().await;
        *guard = Some(CachedToken {
            access_token: token.to_owned(),
            refresh_token: String::new(),
            expired_at,
        });
    }

    async fn read_mem_and_disk_tokens(&self) -> (Option<CachedToken>, Option<CachedToken>) {
        let mem_token = self.token.read().await.clone();
        let disk_token = if self.persist_token_cache.load(Ordering::SeqCst) {
            self.read_token_from_cache_file(TOKEN_CACHE_FILE)
                .ok()
                .flatten()
        } else {
            None
        };
        (mem_token, disk_token)
    }

    pub async fn inspect_auth_state(&self) -> AuthStateSnapshot {
        let credentials_configured = !self.credentials.username.trim().is_empty()
            && !self.credentials.password.trim().is_empty();

        let (mem_token, disk_token) = self.read_mem_and_disk_tokens().await;
        let has_valid_access =
            |tok: &CachedToken| !tok.access_token.trim().is_empty() && !self.is_expired(tok);

        let token = match (mem_token, disk_token) {
            (Some(mem), _) if has_valid_access(&mem) => Some(mem),
            (_, Some(disk)) if has_valid_access(&disk) => Some(disk),
            (Some(mem), _) if !mem.access_token.trim().is_empty() => Some(mem),
            (_, Some(disk)) => Some(disk),
            (Some(mem), None) => Some(mem),
            (None, None) => None,
        };

        match token {
            Some(tok) if !tok.access_token.trim().is_empty() => AuthStateSnapshot {
                credentials_configured,
                access_token_present: true,
                expires_at: Some(tok.expired_at),
                has_refresh_token: !tok.refresh_token.trim().is_empty(),
                is_expired: self.is_expired(&tok),
            },
            Some(tok) => AuthStateSnapshot {
                credentials_configured,
                access_token_present: false,
                expires_at: None,
                has_refresh_token: !tok.refresh_token.trim().is_empty(),
                is_expired: false,
            },
            None => AuthStateSnapshot {
                credentials_configured,
                access_token_present: false,
                expires_at: None,
                has_refresh_token: false,
                is_expired: false,
            },
        }
    }

    pub async fn redact_sensitive(&self, text: &str) -> String {
        let (mem_token, disk_token) = self.read_mem_and_disk_tokens().await;
        let mut owned_secrets = Vec::new();
        if !self.credentials.password.trim().is_empty() {
            owned_secrets.push(self.credentials.password.clone());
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
        sanitize_error_message(text, &refs)
    }

    pub async fn get_download_url(&self, file_id: i64) -> RequestResult<String> {
        let download_info = self
            .get::<DownloadInfo>(
                self.build_api_url("/api/v1/file/download_info"),
                Some(vec![("fileId", file_id.to_string().as_str())]),
            )
            .await?;
        if download_info.download_url.is_empty() {
            Err(RequestError::Other(
                "get download url failed, empty download url".to_string(),
            ))
        } else {
            Ok(download_info.download_url)
        }
    }

    pub async fn download_file(&self, file_id: i64, local_file_path: &str) -> RequestResult<()> {
        let download_url = self.get_download_url(file_id).await?;
        http::download_file(download_url.as_str(), local_file_path).await
    }

    pub async fn list(&self, file_id: i64) -> RequestResult<Vec<File>> {
        let parent_file_id = file_id.to_string();
        let mut last_file_id = 0i64;
        let mut files = Vec::new();

        loop {
            let last_file_id_value = last_file_id.to_string();
            let page = self
                .get::<OpenApiFileListResponse>(
                    self.build_api_url("/api/v2/file/list"),
                    Some(vec![
                        ("parentFileId", parent_file_id.as_str()),
                        ("limit", "100"),
                        ("lastFileId", last_file_id_value.as_str()),
                    ]),
                )
                .await?;
            let next_last_file_id = page.last_file_id;
            let raw_empty = page.file_list.is_empty();
            files.extend(page.file_list.into_iter().filter(|f| f.trashed == 0));

            if next_last_file_id <= 0 || raw_empty || next_last_file_id == last_file_id {
                break;
            }
            last_file_id = next_last_file_id;
        }

        Ok(files)
    }

    #[cfg(test)]
    pub async fn list_dir_ids(&self, file_id: i64) -> RequestResult<HashMap<String, i64>> {
        let files = self.list(file_id).await?;
        let dir_ids = files
            .into_iter()
            .filter(|f| f.is_dir())
            .map(|f| (f.file_name.clone(), f.file_id))
            .collect::<HashMap<_, _>>();
        Ok(dir_ids)
    }

    pub async fn search(&self, file_name: &str) -> RequestResult<Vec<File>> {
        self.get::<OpenApiFileListResponse>(
            self.build_api_url("/api/v2/file/list"),
            Some(vec![
                ("parentFileId", "0"),
                ("limit", "10"),
                ("lastFileId", "0"),
                ("searchData", file_name),
            ]),
        )
        .await
        .map(|r| r.file_list.into_iter().filter(|f| f.trashed == 0).collect())
    }

    #[cfg(test)]
    pub async fn search_dirs_with_paths(
        &self,
        file_name: &str,
    ) -> RequestResult<Vec<SearchPathFile>> {
        let search_results = self
            .search(file_name)
            .await?
            .into_iter()
            .filter(|file| file.is_dir())
            .collect::<Vec<_>>();

        let mut files = Vec::with_capacity(search_results.len());
        for file in search_results {
            let path = self.resolve_path(file.file_id).await?;
            files.push(SearchPathFile {
                file_id: file.file_id,
                file_name: file.file_name,
                is_dir: true,
                path,
            });
        }

        Ok(files)
    }

    pub async fn fast_upload(
        &self,
        parent_file_id: i64,
        file_name: &str,
        etag: &str,
        size: u64,
    ) -> RequestResult<Option<i64>> {
        self.post::<_, FastUploadResponse>(
            self.build_api_url("/upload/v2/file/create"),
            None,
            Some(&json!(
                {
                    "parentFileID": parent_file_id,
                    "filename": file_name,
                    "etag": etag,
                    "size": size,
                    "duplicate": 2,
                }
            )),
        )
        .await
        .map(|r| if r.reuse { r.file_id } else { None })
    }

    pub async fn fast_upload_with_sha1(
        &self,
        parent_file_id: i64,
        file_name: &str,
        sha1: &str,
        size: u64,
    ) -> RequestResult<Option<i64>> {
        self.post::<_, FastUploadResponse>(
            self.build_api_url("/upload/v2/file/sha1_reuse"),
            None,
            Some(&json!(
                {
                    "parentFileID": parent_file_id,
                    "filename": file_name,
                    "sha1": sha1,
                    "size": size,
                    "duplicate": 2,
                }
            )),
        )
        .await
        .map(|r| if r.reuse { r.file_id } else { None })
    }

    pub async fn mkdir(&self, parent_file_id: i64, folder_name: &str) -> RequestResult<i64> {
        self.post::<_, MkdirResponse>(
            self.build_api_url("/upload/v1/file/mkdir"),
            None,
            Some(&json!(
                {
                    "name": folder_name,
                    "parentID": parent_file_id,
                }
            )),
        )
        .await
        .map(|r| r.dir_id)
    }

    pub async fn trash_files(&self, file_ids: &[i64]) -> RequestResult<()> {
        for chunk in file_ids.chunks(100) {
            self.post::<_, TrashResponse>(
                self.build_api_url("/api/v1/file/trash"),
                None,
                Some(&json!({ "fileIDs": chunk })),
            )
            .await
            .map(|_| ())?;
        }

        Ok(())
    }

    #[allow(dead_code)]
    pub async fn mkdir_by_path(&self, folder_path: &str) -> RequestResult<i64> {
        if folder_path.is_empty() || folder_path == "/" {
            return Ok(0);
        }

        let parts = folder_path
            .split("/")
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        let mut current_file_id = 0;
        for part in parts {
            match self.mkdir(current_file_id, part).await {
                Ok(dir_id) => current_file_id = dir_id,
                Err(e) => match e {
                    RequestError::AlreadyExists => {
                        current_file_id = self.get_dir_id(current_file_id, part).await?;
                    }
                    _ => return Err(e),
                },
            }
        }
        Ok(current_file_id)
    }

    #[allow(dead_code)]
    async fn get_dir_id(&self, parent_file_id: i64, folder_name: &str) -> RequestResult<i64> {
        self.list(parent_file_id)
            .await?
            .into_iter()
            .find(|f| f.is_dir() && f.file_name == folder_name)
            .map(|f| f.file_id)
            .ok_or(RequestError::NotFound(format!(
                "folder {} not found in parent {}",
                folder_name, parent_file_id
            )))
    }

    pub async fn list_share_files(
        &self,
        share_key: &str,
        share_password: &str,
        parent_file_id: i64,
    ) -> RequestResult<Vec<File>> {
        let file_id_str = parent_file_id.to_string();
        let mut files = Vec::new();
        // Page 0 and 1 both return the first page; start at 1 so later pages do not duplicate.
        let mut page = 1;

        loop {
            let page_value = page.to_string();
            let query = Some(vec![
                ("ShareKey", share_key),
                ("SharePwd", share_password),
                ("limit", "100"),
                ("next", "0"),
                ("orderBy", "file_name"),
                ("orderDirection", "asc"),
                ("Page", page_value.as_str()),
                ("parentFileId", file_id_str.as_str()),
                ("event", "homeListFile"),
            ]);
            let response: CommonResponse<OpenApiFileListResponse> =
                http::get(self.build_web_api_url("/api/share/get"), query, None).await?;
            let page_data = self.process_response(response)?;
            let next = page_data.next;
            let page_len = page_data.file_list.len();
            files.extend(page_data.file_list.into_iter().filter(|f| f.trashed == 0));

            if next == "-1" || page_len < 100 {
                break;
            }
            page += 1;
        }

        Ok(files)
    }

    #[allow(dead_code)]
    pub async fn get_file_id_by_path(&self, path: &str) -> RequestResult<Option<i64>> {
        if path.is_empty() {
            return Ok(None);
        }

        let parts: Vec<&str> = path.split("/").filter(|s| !s.is_empty()).collect();
        let last_part = parts.last().unwrap();
        let search_results = self.search(last_part).await?;

        'outer: for search_result in &search_results {
            if search_result.file_name != *last_part {
                continue;
            }

            let mut chain_names = vec![search_result.file_name.clone()];
            let mut current_id = match search_result.parent_file_id {
                Some(pid) => pid,
                None => {
                    if parts.len() == 1 {
                        return Ok(Some(search_result.file_id));
                    }
                    continue;
                }
            };

            for _ in 1..parts.len() {
                let details = self.mutli_get(&[current_id]).await?;
                let detail = match details.get(&current_id) {
                    Some(d) => d,
                    None => continue 'outer,
                };
                chain_names.push(detail.file_name.clone());
                match detail.parent_file_id {
                    Some(pid) if pid > 0 => current_id = pid,
                    _ => {
                        if chain_names.len() == parts.len() {
                            break;
                        }
                        continue 'outer;
                    }
                }
            }

            if chain_names.len() != parts.len() {
                continue;
            }

            chain_names.reverse();
            if chain_names.iter().zip(parts.iter()).all(|(a, b)| a == b) {
                return Ok(Some(search_result.file_id));
            }
        }
        Ok(None)
    }

    async fn mutli_get(&self, file_ids: &[i64]) -> RequestResult<HashMap<i64, FileDetail>> {
        self.post::<_, MultiGetResponse>(
            self.build_api_url("/api/v1/file/infos"),
            None,
            Some(&json!({ "fileIds": file_ids })),
        )
        .await
        .map(|r| r.file_list.into_iter().map(|f| (f.file_id, f)).collect())
    }

    #[cfg(test)]
    async fn resolve_path(&self, file_id: i64) -> RequestResult<String> {
        let mut parts = Vec::new();
        let mut current_id = file_id;

        loop {
            let details = self.mutli_get(&[current_id]).await?;
            let detail = match details.get(&current_id) {
                Some(d) => d,
                None => break,
            };
            parts.push(detail.file_name.clone());
            match detail.parent_file_id {
                Some(pid) if pid > 0 => current_id = pid,
                _ => break,
            }
        }

        parts.reverse();
        Ok(format!("/{}", parts.join("/")))
    }

    async fn get<T: DeserializeOwned>(
        &self,
        url: String,
        query: Option<Vec<(&str, &str)>>,
    ) -> RequestResult<T> {
        let token = format!("Bearer {}", self.get_token().await?);
        let headers = Some(vec![
            (PLATFORM_KEY, PLATFORM_VALUE),
            (http::AUTH_KEY, token.as_str()),
        ]);
        let response: CommonResponse<T> = http::get(url.as_str(), query, headers).await?;
        self.process_response(response)
    }

    async fn post<P: Serialize, T: DeserializeOwned>(
        &self,
        url: String,
        query: Option<Vec<(&str, &str)>>,
        payload: Option<&P>,
    ) -> RequestResult<T> {
        let token = format!("Bearer {}", self.get_token().await?);
        let headers = Some(vec![
            (PLATFORM_KEY, PLATFORM_VALUE),
            (http::AUTH_KEY, token.as_str()),
        ]);
        let response: CommonResponse<T> = http::post(url.as_str(), query, headers, payload).await?;
        self.process_response(response)
    }

    pub async fn get_token(&self) -> RequestResult<String> {
        {
            let token_guard = self.token.read().await;
            if let Some(t) = token_guard.as_ref()
                && !self.is_expired(t)
                && !t.access_token.is_empty()
            {
                return Ok(t.access_token.to_owned());
            }
        }

        let _refresh_guard = self.refresh_lock.lock().await;
        let generation = self.auth_generation.load(Ordering::SeqCst);
        let persist = self.persist_token_cache.load(Ordering::SeqCst);

        {
            let token_guard = self.token.read().await;
            if let Some(t) = token_guard.as_ref()
                && !self.is_expired(t)
                && !t.access_token.is_empty()
            {
                return Ok(t.access_token.to_owned());
            }
        }

        if persist
            && let Ok(Some(t)) = self.read_token_from_cache_file(TOKEN_CACHE_FILE)
            && !self.is_expired(&t)
            && !t.access_token.is_empty()
        {
            let mut token_guard = self.token.write().await;
            if self.auth_generation.load(Ordering::SeqCst) == generation
                && self.persist_token_cache.load(Ordering::SeqCst)
            {
                *token_guard = Some(t.clone());
            }
            return Ok(t.access_token.to_owned());
        }

        let cached = self
            .get_access_token_with(&self.credentials, persist)
            .await?;
        let mut token_guard = self.token.write().await;
        let still_same_gen = self.auth_generation.load(Ordering::SeqCst) == generation;
        let still_persist = self.persist_token_cache.load(Ordering::SeqCst);
        if still_same_gen && still_persist {
            self.write_token_to_cache_file(TOKEN_CACHE_FILE, &cached)?;
            *token_guard = Some(cached.clone());
        } else if !still_persist {
            // Detached in-flight snapshot: keep token in memory only; never write to disk cache.
            *token_guard = Some(cached.clone());
        }
        Ok(cached.access_token.to_owned())
    }

    fn process_response<T: DeserializeOwned>(&self, resp: CommonResponse<T>) -> RequestResult<T> {
        match resp.code {
            0 => match resp.data {
                Some(d) => Ok(d),
                None => {
                    // Return empty JSON object so caller can deserialize to Option<T> or ignore
                    Ok(serde_json::from_str("{}").unwrap())
                }
            },
            1 => Err(RequestError::AlreadyExists),
            401 => Err(RequestError::Unauthorized),
            429 => Err(RequestError::TooManyRequests),
            5066 => Err(RequestError::NotFound(resp.message)),
            5103 | 5104 => Err(RequestError::ShareCancelled(resp.message)),
            _ => Err(RequestError::Other(format!(
                "api error, code: {}, message: {}",
                resp.code, resp.message
            ))),
        }
    }

    #[inline]
    fn build_api_url(&self, path: &str) -> String {
        format!("{}{}", self.open_api_base, path)
    }

    #[inline]
    fn build_web_api_url(&self, path: &str) -> String {
        format!("{}{}", self.web_api_base, path)
    }

    fn read_token_from_cache_file(&self, file_name: &str) -> RequestResult<Option<CachedToken>> {
        if self.cache_dir.is_empty() {
            return Err(RequestError::Other("cache dir is empty".to_string()));
        }

        let path = format!("{}/{}", self.cache_dir, file_name);
        if !Path::new(&path).exists() {
            return Ok(None);
        }

        match fs::read_to_string(&path) {
            Ok(c) => match serde_json::from_str(&c) {
                Ok(t) => Ok(Some(t)),
                Err(e) => Err(RequestError::Other(format!(
                    "deserialize token cache file [{}] failed, {}",
                    path, e
                ))),
            },
            Err(e) => Err(RequestError::Other(format!(
                "read token cache file [{}] failed, {}",
                path, e
            ))),
        }
    }

    fn write_token_to_cache_file(&self, file_name: &str, token: &CachedToken) -> RequestResult<()> {
        if self.cache_dir.is_empty() {
            return Err(RequestError::Other("cache dir is empty".to_string()));
        }

        let path = format!("{}/{}", self.cache_dir, file_name);
        if !Path::new(&self.cache_dir).exists() {
            fs::create_dir_all(&self.cache_dir).map_err(|e| {
                RequestError::Other(format!(
                    "create cache dir [{}] failed, {}",
                    self.cache_dir, e
                ))
            })?;
        }

        match serde_json::to_string(token) {
            Ok(c) => match fs::write(&path, c) {
                Ok(_) => Ok(()),
                Err(e) => Err(RequestError::Other(format!(
                    "write token to cache file [{}] failed, {}",
                    path, e
                ))),
            },
            Err(e) => Err(RequestError::Other(format!(
                "serialize token failed, {}",
                e
            ))),
        }
    }

    fn is_expired(&self, token: &CachedToken) -> bool {
        token.expired_at - time::Duration::seconds(60) <= time::OffsetDateTime::now_utc()
    }

    async fn fetch_oauth_params(&self, auth_server_base_url: &str) -> RequestResult<OAuthParams> {
        let requests_url = format!("{}/123cloud/requests", auth_server_base_url);
        let resp: AuthRequestsResp = http::get(
            &requests_url,
            Some(vec![
                ("client_uid", ""),
                ("client_key", ""),
                ("driver_txt", "123cloud_oa"),
                ("server_use", "true"),
            ]),
            None,
        )
        .await?;

        if resp.text.is_empty() {
            return Err(RequestError::Other(
                "failed to get 123pan oauth requests params from auth server, empty response"
                    .to_string(),
            ));
        }

        let parsed_url = url::Url::parse(&resp.text).map_err(|e| {
            RequestError::Other(format!(
                "failed to parse oauth authorize url [{}] from auth server: {}",
                resp.text, e
            ))
        })?;

        let mut client_id = String::new();
        let mut redirect_uri = String::new();
        let mut scope = "user:base,file:all:read,file:all:write".to_string();
        let mut state = "OpenList".to_string();

        for (k, v) in parsed_url.query_pairs() {
            match k.as_ref() {
                "client_id" => client_id = v.into_owned(),
                "redirect_uri" => redirect_uri = v.into_owned(),
                "scope" => scope = v.into_owned(),
                "state" => state = v.into_owned(),
                _ => {}
            }
        }

        if client_id.is_empty() {
            return Err(RequestError::Other(format!(
                "client_id missing in oauth authorize url [{}] from auth server",
                resp.text
            )));
        }
        if redirect_uri.is_empty() {
            return Err(RequestError::Other(format!(
                "redirect_uri missing in oauth authorize url [{}] from auth server",
                resp.text
            )));
        }

        Ok(OAuthParams {
            client_id,
            redirect_uri,
            scope,
            state,
        })
    }

    async fn login_web(&self, creds: &Credentials) -> RequestResult<String> {
        ensure_credentials_configured(creds)?;

        let login_url = format!("{}/api/user/sign_in", self.login_api_base);
        let body = json!({
            "passport": creds.username.trim(),
            "password": creds.password.trim(),
            "remember": true,
        });

        let response: CommonResponse<WebLoginData> =
            http::post(login_url, None, None, Some(&body)).await?;

        if response.code != 0 && response.code != 200 {
            return Err(RequestError::Other(format!(
                "123pan web login failed, code: {}, message: {}",
                response.code, response.message
            )));
        }

        let web_token = response
            .data
            .and_then(|d| d.token)
            .filter(|t| !t.trim().is_empty())
            .ok_or_else(|| {
                RequestError::Other(format!(
                    "123pan web login failed, empty token returned, message: {}",
                    response.message
                ))
            })?;

        Ok(web_token)
    }

    async fn reauthorize_with_credentials(
        &self,
        creds: &Credentials,
    ) -> RequestResult<CachedToken> {
        ensure_credentials_configured(creds)?;
        let oauth_params = self.fetch_oauth_params(&creds.auth_server_base_url).await?;
        let web_token = self.login_web(creds).await?;

        let authorize_url = format!("{}/api/v1/oauth2/user/authorize", self.open_api_base);
        let query = vec![
            ("client_id", oauth_params.client_id.as_str()),
            ("redirect_uri", oauth_params.redirect_uri.as_str()),
            ("scope", oauth_params.scope.as_str()),
            ("state", oauth_params.state.as_str()),
            ("response_type", "code"),
            ("accesstoken", web_token.as_str()),
        ];

        let no_redirect_client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| RequestError::Other(format!("failed to build http client: {}", e)))?;

        let secrets = [web_token.as_str(), creds.password.as_str()];
        let auth_resp = no_redirect_client
            .get(&authorize_url)
            .query(&query)
            .send()
            .await
            .map_err(|e| {
                sanitized_reqwest_error("123pan oauth authorize request failed", e, &secrets)
            })?;

        let auth_loc = auth_resp
            .headers()
            .get("location")
            .and_then(|h| h.to_str().ok())
            .ok_or_else(|| {
                RequestError::Other(format!(
                    "123pan oauth authorize failed: status {}, expected 302 with Location header",
                    auth_resp.status()
                ))
            })?;

        let callback_url = if auth_loc.starts_with("http://") || auth_loc.starts_with("https://") {
            auth_loc.to_string()
        } else {
            format!("{}{}", creds.auth_server_base_url, auth_loc)
        };

        let cb_resp = no_redirect_client
            .get(&callback_url)
            .send()
            .await
            .map_err(|e| {
                sanitized_reqwest_error("123pan oauth callback request failed", e, &secrets)
            })?;

        let cb_loc = cb_resp
            .headers()
            .get("location")
            .and_then(|h| h.to_str().ok())
            .ok_or_else(|| {
                RequestError::Other(format!(
                    "123pan oauth callback failed: status {}, expected 302 with Location header",
                    cb_resp.status()
                ))
            })?;

        let fragment = if let Some(idx) = cb_loc.find('#') {
            &cb_loc[idx + 1..]
        } else {
            return Err(RequestError::Other(format!(
                "123pan oauth callback location [{}] missing fragment '#'",
                cb_loc
            )));
        };

        let data = decode_callback_fragment(fragment)?;

        if !data.message_err.is_empty() {
            return Err(RequestError::Other(format!(
                "123pan oauth authorization failed, server message: {}",
                data.message_err
            )));
        }

        if data.access_token.is_empty() || data.refresh_token.is_empty() {
            return Err(RequestError::Other(
                "123pan oauth authorization failed: empty access_token or refresh_token in response"
                    .to_string(),
            ));
        }

        let expired_at = extract_jwt_expiration(&data.access_token)
            .unwrap_or_else(|| time::OffsetDateTime::now_utc() + time::Duration::days(30));

        Ok(CachedToken {
            access_token: data.access_token,
            refresh_token: data.refresh_token,
            expired_at,
        })
    }

    async fn refresh_token_via_auth_server(
        &self,
        auth_server_base_url: &str,
        refresh_token: &str,
    ) -> RequestResult<CachedToken> {
        let renew_url = format!("{}/123cloud/renewapi", auth_server_base_url);
        let resp: RefreshTokenResp = http::get(
            &renew_url,
            Some(vec![
                ("refresh_ui", refresh_token),
                ("server_use", "true"),
                ("driver_txt", "123cloud_oa"),
            ]),
            None,
        )
        .await
        .map_err(|err| sanitize_request_error(err, &[refresh_token]))?;

        if resp.code != 0 {
            let err = if !resp.error_description.is_empty() {
                &resp.error_description
            } else if !resp.text.is_empty() {
                &resp.text
            } else if !resp.message.is_empty() {
                &resp.message
            } else if !resp.error.is_empty() {
                &resp.error
            } else {
                "unknown error"
            };
            return Err(RequestError::Other(format!(
                "pan123 open api refresh token error, code: {}, message: {}",
                resp.code, err
            )));
        }

        if resp.access_token.is_empty() || resp.refresh_token.is_empty() {
            return Err(RequestError::Other(
                "pan123 open api refresh token error, empty access_token or refresh_token"
                    .to_string(),
            ));
        }

        if resp.expires_in <= 0 {
            return Err(RequestError::Other(format!(
                "pan123 open api refresh token error, invalid expires_in: {}",
                resp.expires_in
            )));
        }

        Ok(CachedToken {
            access_token: resp.access_token,
            refresh_token: resp.refresh_token,
            expired_at: time::OffsetDateTime::now_utc() + time::Duration::seconds(resp.expires_in),
        })
    }

    #[cfg_attr(not(test), allow(dead_code))]
    async fn get_access_token(&self) -> RequestResult<CachedToken> {
        let persist = self.persist_token_cache.load(Ordering::SeqCst);
        self.get_access_token_with(&self.credentials, persist).await
    }

    async fn get_access_token_with(
        &self,
        creds: &Credentials,
        allow_disk_refresh_token: bool,
    ) -> RequestResult<CachedToken> {
        let cached_rt = if allow_disk_refresh_token {
            self.read_token_from_cache_file(TOKEN_CACHE_FILE)
                .ok()
                .flatten()
                .map(|t| t.refresh_token)
                .filter(|s| !s.trim().is_empty())
        } else {
            None
        };

        if let Some(rt) = cached_rt {
            match self
                .refresh_token_via_auth_server(&creds.auth_server_base_url, &rt)
                .await
            {
                Ok(token) => return Ok(token),
                Err(e) => {
                    let sanitized = sanitize_error_message(&e.to_string(), &[rt.as_str()]);
                    tracing::warn!(
                        "pan123 refresh token via auth server failed: {}, falling back to credentials re-authorization",
                        sanitized
                    );
                }
            }
        }

        self.reauthorize_with_credentials(creds).await
    }
}

fn ensure_credentials_configured(creds: &Credentials) -> RequestResult<()> {
    if creds.username.trim().is_empty() || creds.password.trim().is_empty() {
        return Err(RequestError::BadRequest(
            "123pan username or password is not configured".to_string(),
        ));
    }
    Ok(())
}

fn sanitized_reqwest_error(context: &str, err: reqwest::Error, secrets: &[&str]) -> RequestError {
    RequestError::Other(sanitize_error_message(
        &format!("{context}: {}", err.without_url()),
        secrets,
    ))
}

pub fn mask_token(token: &str) -> String {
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

fn sanitize_request_error(err: RequestError, secrets: &[&str]) -> RequestError {
    match err {
        RequestError::BadRequest(msg) => {
            RequestError::BadRequest(sanitize_error_message(&msg, secrets))
        }
        RequestError::NotFound(msg) => {
            RequestError::NotFound(sanitize_error_message(&msg, secrets))
        }
        RequestError::ServerError(msg) => {
            RequestError::ServerError(sanitize_error_message(&msg, secrets))
        }
        RequestError::ConnectError(msg) => {
            RequestError::ConnectError(sanitize_error_message(&msg, secrets))
        }
        RequestError::Timeout(msg) => RequestError::Timeout(sanitize_error_message(&msg, secrets)),
        RequestError::ShareCancelled(msg) => {
            RequestError::ShareCancelled(sanitize_error_message(&msg, secrets))
        }
        RequestError::Other(msg) => RequestError::Other(sanitize_error_message(&msg, secrets)),
        RequestError::Unauthorized
        | RequestError::TooManyRequests
        | RequestError::AlreadyExists => err,
    }
}

fn sanitize_error_message(message: &str, secrets: &[&str]) -> String {
    let mut sanitized = message.to_owned();
    for secret in secrets {
        let trimmed = secret.trim();
        if !trimmed.is_empty() {
            sanitized = sanitized.replace(trimmed, "[REDACTED]");
        }
    }
    redact_query_param_value(&mut sanitized, "refresh_ui");
    redact_query_param_value(&mut sanitized, "accesstoken");
    redact_query_param_value(&mut sanitized, "password");
    sanitized
}

fn redact_query_param_value(text: &mut String, param: &str) {
    let needle = format!("{param}=");
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();

    while let Some(idx) = rest.find(&needle) {
        let prefix_end = idx + needle.len();
        out.push_str(&rest[..prefix_end]);
        out.push_str("[REDACTED]");
        let after_eq = &rest[prefix_end..];
        let val_end = after_eq
            .find(|c: char| {
                matches!(
                    c,
                    '&' | ' ' | '\t' | '\r' | '\n' | '"' | '\'' | ']' | ')' | ','
                )
            })
            .unwrap_or(after_eq.len());
        rest = &after_eq[val_end..];
    }
    out.push_str(rest);
    *text = out;
}

fn decode_callback_fragment(fragment: &str) -> RequestResult<CallbackFragmentData> {
    let clean_fragment = fragment.trim().trim_start_matches("#");
    let raw_bytes = general_purpose::STANDARD
        .decode(clean_fragment)
        .or_else(|_| general_purpose::URL_SAFE.decode(clean_fragment))
        .or_else(|_| general_purpose::STANDARD_NO_PAD.decode(clean_fragment))
        .or_else(|_| general_purpose::URL_SAFE_NO_PAD.decode(clean_fragment))
        .map_err(|e| {
            RequestError::Other(format!("decode callback fragment base64 failed: {}", e))
        })?;

    serde_json::from_slice::<CallbackFragmentData>(&raw_bytes)
        .map_err(|e| RequestError::Other(format!("parse callback fragment json failed: {}", e)))
}

fn extract_jwt_expiration(token: &str) -> Option<time::OffsetDateTime> {
    let parts: Vec<&str> = token.split(".").collect();
    if parts.len() < 2 {
        return None;
    }
    let payload_b64 = parts[1];
    let decoded = general_purpose::URL_SAFE_NO_PAD
        .decode(payload_b64)
        .or_else(|_| general_purpose::STANDARD_NO_PAD.decode(payload_b64))
        .or_else(|_| general_purpose::URL_SAFE.decode(payload_b64))
        .or_else(|_| general_purpose::STANDARD.decode(payload_b64))
        .ok()?;

    #[derive(Deserialize)]
    struct JwtPayload {
        exp: Option<i64>,
    }
    let payload: JwtPayload = serde_json::from_slice(&decoded).ok()?;
    payload
        .exp
        .and_then(|exp| time::OffsetDateTime::from_unix_timestamp(exp).ok())
}

#[cfg(test)]
#[path = "pan123_tests.rs"]
mod tests;
