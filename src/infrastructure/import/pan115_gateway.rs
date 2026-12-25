use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use serde::Deserialize;
use tokio::sync::{Mutex, RwLock};
use url::Url;

use crate::{
    application::ports::{
        DownloadUrlRequest, DownloadUrlSource, LibraryGateway, ShareSaveFileRequest,
        TransferSavedFile,
    },
    domain::{
        import::LibraryFile,
        share::{FileHash, parse_pan115_share_parts as parse_share_parts},
    },
    error::{AppError, AppResult},
    infrastructure::{
        client::{
            RequestError,
            pan115_drive::{Pan115DriveClient, Pan115File},
        },
        drive_auth::map_pan115_request_error,
    },
};

use super::dir_cache::{
    LibraryDirCache, MkdirOutcome, invalidate_dir_cache, normalize_dir_path, resolve_dir_walk,
};

#[derive(Clone)]
pub struct Pan115LibraryGateway {
    pan115: Pan115DriveClient,
    dir_cache: Arc<RwLock<LibraryDirCache>>,
    share_save_locks: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
}

#[derive(Deserialize)]
struct Pan115ProviderMeta {
    #[serde(default, alias = "pick_code")]
    pickcode: Option<String>,
}

impl From<Pan115File> for LibraryFile {
    fn from(value: Pan115File) -> Self {
        let provider_meta_json = (!value.is_dir && !value.pick_code.trim().is_empty())
            .then(|| serde_json::json!({ "pickcode": value.pick_code.trim() }).to_string());
        Self {
            file_id: value.file_id,
            file_name: value.file_name,
            is_dir: value.is_dir,
            size: value.size,
            hash: value.sha1,
            provider_meta_json,
        }
    }
}

impl Pan115LibraryGateway {
    pub fn new(pan115: Pan115DriveClient) -> Self {
        Self {
            pan115,
            dir_cache: Arc::new(RwLock::new(LibraryDirCache::new())),
            share_save_locks: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn pan115_client(&self) -> Pan115DriveClient {
        self.pan115.clone()
    }

    pub fn clone_with_client(&self, pan115: Pan115DriveClient) -> Self {
        Self {
            pan115,
            dir_cache: self.dir_cache.clone(),
            share_save_locks: self.share_save_locks.clone(),
        }
    }

    async fn share_save_dir_lock(&self, parent_dir_id: &str) -> Arc<Mutex<()>> {
        let mut guard = self.share_save_locks.lock().await;
        Arc::clone(
            guard
                .entry(parent_dir_id.to_owned())
                .or_insert_with(|| Arc::new(Mutex::new(()))),
        )
    }

    async fn map_client_error(&self, err: RequestError) -> AppError {
        map_pan115_request_error(&self.pan115, err).await
    }

    async fn list_and_cache(&self, dir_id: &str) -> AppResult<Vec<Pan115File>> {
        let files = match self.pan115.list_files(dir_id).await {
            Ok(files) => files,
            Err(err) => return Err(self.map_client_error(err).await),
        };
        let dirs = files
            .iter()
            .filter(|file| file.is_dir)
            .map(|file| (file.file_name.clone(), file.file_id.clone()))
            .collect::<HashMap<_, _>>();
        self.dir_cache.write().await.put_children(dir_id, dirs);
        Ok(files)
    }

    async fn resolve_dir(&self, path: &str, create: bool) -> AppResult<Option<String>> {
        let normalized = normalize_dir_path(path);
        if normalized.is_empty() {
            return Ok(Some("0".to_owned()));
        }

        if let Some(cached) = self.dir_cache.read().await.get_path(&normalized) {
            return Ok(Some(cached));
        }

        match self.pan115.get_info_by_path(&normalized).await {
            Ok(Some(info)) if info.is_dir => {
                self.dir_cache
                    .write()
                    .await
                    .put_dir(&normalized, &info.file_id);
                return Ok(Some(info.file_id));
            }
            Ok(Some(_)) => {
                return if create {
                    Err(AppError::InvalidParameter(format!(
                        "pan115 path '{normalized}' is a file, expected directory"
                    )))
                } else {
                    Ok(None)
                };
            }
            Ok(None) if !create => return Ok(None),
            Ok(None) => {}
            Err(err) => return Err(self.map_client_error(err).await),
        }

        resolve_dir_walk(
            &self.dir_cache,
            path,
            create,
            |parent_id| async move {
                let files = self.list_and_cache(&parent_id).await?;
                Ok(files
                    .into_iter()
                    .filter(|file| file.is_dir)
                    .map(|file| (file.file_name, file.file_id))
                    .collect())
            },
            |parent_id, part| async move {
                match self.pan115.mkdir(&parent_id, &part).await {
                    Ok(id) => MkdirOutcome::Created(id),
                    Err(RequestError::AlreadyExists) => MkdirOutcome::AlreadyExists,
                    Err(err) => MkdirOutcome::Err(self.map_client_error(err).await),
                }
            },
        )
        .await
    }
}

fn parse_pickcode_from_meta(meta_json: Option<&str>) -> Option<String> {
    let raw = meta_json?.trim();
    if raw.is_empty() {
        return None;
    }
    serde_json::from_str::<Pan115ProviderMeta>(raw)
        .ok()
        .and_then(|meta| meta.pickcode)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn select_saved_file(
    before_ids: &HashSet<String>,
    after: &[Pan115File],
    request: &ShareSaveFileRequest,
) -> Option<Pan115File> {
    let sha1_trimmed = match &request.hash {
        FileHash::Sha1(s) => s.trim(),
        FileHash::Md5(_) => "",
    };
    let new_files: Vec<&Pan115File> = after
        .iter()
        .filter(|f| !f.is_dir && !before_ids.contains(&f.file_id))
        .collect();

    if !new_files.is_empty() {
        if let Some(found) = new_files
            .iter()
            .find(|f| f.file_name == request.target_file_name)
        {
            return Some((*found).clone());
        }
        if !sha1_trimmed.is_empty()
            && let Some(found) = new_files
                .iter()
                .find(|f| f.sha1.eq_ignore_ascii_case(sha1_trimmed) && f.size == request.size)
        {
            return Some((*found).clone());
        }
        if new_files.len() == 1 {
            return Some((*new_files[0]).clone());
        }
        if let Some(found) = new_files.iter().find(|f| f.size == request.size) {
            return Some((*found).clone());
        }
    }

    if let Some(found) = after
        .iter()
        .find(|f| !f.is_dir && f.file_name == request.target_file_name)
    {
        return Some(found.clone());
    }
    if !sha1_trimmed.is_empty()
        && let Some(found) = after.iter().find(|f| {
            !f.is_dir && f.sha1.eq_ignore_ascii_case(sha1_trimmed) && f.size == request.size
        })
    {
        return Some(found.clone());
    }

    None
}

#[async_trait::async_trait]
impl DownloadUrlSource for Pan115LibraryGateway {
    fn scopes_download_url_by_user_agent(&self, _drive_id: &str) -> bool {
        true
    }

    async fn get_download_url(&self, request: &DownloadUrlRequest) -> AppResult<String> {
        let pick_code = match parse_pickcode_from_meta(request.provider_meta_json.as_deref()) {
            Some(pc) => pc,
            None => match self.pan115.get_info_by_id(&request.remote_file_id).await {
                Ok(Some(info)) if !info.pick_code.trim().is_empty() => info.pick_code,
                Ok(_) => {
                    return Err(AppError::NotFound(format!(
                        "pan115 pickcode missing for file_id {}",
                        request.remote_file_id
                    )));
                }
                Err(err) => return Err(self.map_client_error(err).await),
            },
        };

        let ua = request.user_agent.as_deref().unwrap_or("");
        match self.pan115.get_download_url(&pick_code, ua).await {
            Ok(url) => Ok(url),
            Err(err) => Err(self.map_client_error(err).await),
        }
    }
}

#[async_trait::async_trait]
impl LibraryGateway for Pan115LibraryGateway {
    async fn list_library_files(&self, dir_id: &str) -> AppResult<Vec<LibraryFile>> {
        Ok(self
            .list_and_cache(dir_id)
            .await?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    async fn get_library_dir_id_by_path(&self, path: &str) -> AppResult<Option<String>> {
        self.resolve_dir(path, false).await
    }

    async fn ensure_dir(&self, path: &str) -> AppResult<String> {
        self.resolve_dir(path, true)
            .await?
            .ok_or_else(|| AppError::Internal("ensure_dir must create missing directories".into()))
    }

    async fn trash_library_files(&self, file_ids: &[String]) -> AppResult<()> {
        if let Err(err) = self.pan115.delete_files(file_ids, None).await {
            return Err(self.map_client_error(err).await);
        }
        self.dir_cache.write().await.remove_ids(file_ids);
        Ok(())
    }

    async fn upload(
        &self,
        _parent_dir_id: &str,
        _file_name: &str,
        _hash: &FileHash,
        _size: u64,
    ) -> AppResult<Option<String>> {
        Err(AppError::InvalidParameter(
            "pan115 does not support hash-only rapid upload".to_owned(),
        ))
    }

    fn is_share_save_ready(&self) -> bool {
        self.pan115.has_cookie_sync()
    }

    async fn save_from_share_with_meta(
        &self,
        request: &ShareSaveFileRequest,
    ) -> AppResult<Option<TransferSavedFile>> {
        let parsed_url = Url::parse(&request.share_url)
            .map_err(|e| AppError::InvalidParameter(format!("invalid pan115 share url: {e}")))?;
        let Some((share_code, receive_code)) = parse_share_parts(&parsed_url) else {
            return Err(AppError::InvalidParameter(format!(
                "unsupported pan115 share url: {}",
                request.share_url
            )));
        };
        let Some(source_file_id) = request
            .source_file_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Ok(None);
        };

        let dir_lock = self
            .share_save_dir_lock(&request.target_parent_dir_id)
            .await;
        let _dir_guard = dir_lock.lock().await;

        let before = self.list_and_cache(&request.target_parent_dir_id).await?;
        let before_ids: HashSet<String> = before.into_iter().map(|f| f.file_id).collect();

        if let Err(err) = self
            .pan115
            .share_receive(
                &share_code,
                &receive_code,
                source_file_id,
                &request.target_parent_dir_id,
            )
            .await
        {
            return Err(self.map_client_error(err).await);
        }

        let after = self.list_and_cache(&request.target_parent_dir_id).await?;
        let Some(mut saved) = select_saved_file(&before_ids, &after, request) else {
            return Ok(None);
        };

        let target_name = request.target_file_name.trim();
        if !target_name.is_empty() && saved.file_name != target_name {
            if let Err(err) = self.pan115.rename_file(&saved.file_id, target_name).await {
                return Err(self.map_client_error(err).await);
            }
            saved.file_name = target_name.to_owned();
        }

        let pick_code = if !saved.pick_code.trim().is_empty() {
            Some(saved.pick_code.trim().to_owned())
        } else {
            match self.pan115.get_info_by_id(&saved.file_id).await {
                Ok(Some(info)) => {
                    let trimmed = info.pick_code.trim().to_owned();
                    (!trimmed.is_empty()).then_some(trimmed)
                }
                Ok(None) => None,
                Err(err) => return Err(self.map_client_error(err).await),
            }
        };

        Ok(Some(TransferSavedFile {
            remote_file_id: saved.file_id,
            provider_meta_json: pick_code
                .map(|pc| serde_json::json!({ "pickcode": pc }).to_string()),
        }))
    }

    async fn download_library_file(&self, file_id: &str, local_path: &str) -> AppResult<()> {
        let info = match self.pan115.get_info_by_id(file_id).await {
            Ok(Some(info)) => info,
            Ok(None) => {
                return Err(AppError::NotFound(format!(
                    "pan115 file not found for file_id {file_id}"
                )));
            }
            Err(err) => return Err(self.map_client_error(err).await),
        };
        if info.pick_code.trim().is_empty() {
            return Err(AppError::NotFound(format!(
                "pan115 pickcode missing for file_id {file_id}"
            )));
        }
        match self
            .pan115
            .download_file_by_pick_code(&info.pick_code, local_path)
            .await
        {
            Ok(()) => Ok(()),
            Err(err) => Err(self.map_client_error(err).await),
        }
    }

    async fn invalidate_dir_cache(&self, dir_id: &str, remote_path: &str) {
        invalidate_dir_cache(&self.dir_cache, dir_id, remote_path).await;
    }
}

#[cfg(test)]
#[path = "pan115_gateway_tests.rs"]
mod tests;
