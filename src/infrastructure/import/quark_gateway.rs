use std::{collections::HashMap, sync::Arc};

use tokio::sync::RwLock;
use url::Url;

use crate::{
    application::ports::{
        DownloadUrlRequest, DownloadUrlSource, LibraryGateway, ShareSaveFileRequest,
        TransferSavedFile,
    },
    domain::{
        import::LibraryFile,
        share::{FileHash, parse_quark_share_parts as parse_share_parts},
    },
    error::{AppError, AppResult},
    infrastructure::{
        client::{
            RequestError,
            quark::{QuarkDriveClient, QuarkFile},
        },
        drive_auth::map_quark_request_error,
    },
};

use super::dir_cache::{
    LibraryDirCache, MkdirOutcome, invalidate_dir_cache, normalize_dir_path, resolve_dir_walk,
};

#[derive(Clone)]
pub struct QuarkLibraryGateway {
    quark: QuarkDriveClient,
    dir_cache: Arc<RwLock<LibraryDirCache>>,
}

impl From<QuarkFile> for LibraryFile {
    fn from(value: QuarkFile) -> Self {
        Self {
            file_id: value.fid,
            file_name: value.file_name,
            is_dir: value.is_dir,
            size: value.size,
            hash: value.md5.unwrap_or_default(),
            provider_meta_json: None,
        }
    }
}

impl QuarkLibraryGateway {
    pub fn new(quark: QuarkDriveClient) -> Self {
        Self {
            quark,
            dir_cache: Arc::new(RwLock::new(LibraryDirCache::new())),
        }
    }

    pub fn quark_client(&self) -> QuarkDriveClient {
        self.quark.clone()
    }

    pub fn clone_with_client(&self, quark: QuarkDriveClient) -> Self {
        Self {
            quark,
            dir_cache: self.dir_cache.clone(),
        }
    }

    async fn map_client_error(&self, err: RequestError) -> AppError {
        map_quark_request_error(&self.quark, err).await
    }

    async fn list_and_cache(&self, dir_id: &str) -> AppResult<Vec<QuarkFile>> {
        let files = match self.quark.list_files(dir_id).await {
            Ok(files) => files,
            Err(err) => return Err(self.map_client_error(err).await),
        };
        let dirs = files
            .iter()
            .filter(|file| file.is_dir)
            .map(|file| (file.file_name.clone(), file.fid.clone()))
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

        resolve_dir_walk(
            &self.dir_cache,
            path,
            create,
            |parent_id| async move {
                let files = self.list_and_cache(&parent_id).await?;
                Ok(files
                    .into_iter()
                    .filter(|file| file.is_dir)
                    .map(|file| (file.file_name, file.fid))
                    .collect())
            },
            |parent_id, part| async move {
                match self.quark.mkdir(&parent_id, &part).await {
                    Ok(id) => MkdirOutcome::Created(id),
                    Err(RequestError::AlreadyExists) => MkdirOutcome::AlreadyExists,
                    Err(err) => MkdirOutcome::Err(self.map_client_error(err).await),
                }
            },
        )
        .await
    }
}

#[async_trait::async_trait]
impl DownloadUrlSource for QuarkLibraryGateway {
    fn scopes_download_url_by_user_agent(&self, _drive_id: &str) -> bool {
        false
    }

    async fn get_download_url(&self, request: &DownloadUrlRequest) -> AppResult<String> {
        match self
            .quark
            .get_tv_playback_url(&request.remote_file_id)
            .await
        {
            Ok(url) => Ok(url),
            Err(err) => Err(self.map_client_error(err).await),
        }
    }
}

#[async_trait::async_trait]
impl LibraryGateway for QuarkLibraryGateway {
    async fn list_library_files(&self, dir_id: &str) -> AppResult<Vec<LibraryFile>> {
        Ok(self
            .list_and_cache(dir_id)
            .await?
            .into_iter()
            .map(LibraryFile::from)
            .collect())
    }

    async fn get_library_dir_id_by_path(&self, path: &str) -> AppResult<Option<String>> {
        self.resolve_dir(path, false).await
    }

    async fn ensure_dir(&self, path: &str) -> AppResult<String> {
        self.resolve_dir(path, true)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("quark dir not found for path '{path}'")))
    }

    async fn trash_library_files(&self, file_ids: &[String]) -> AppResult<()> {
        if file_ids.is_empty() {
            return Ok(());
        }
        if let Err(err) = self.quark.trash_files(file_ids).await {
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
        // Per ADR-0009: Quark does not support blind single-hash rapid upload.
        Ok(None)
    }

    async fn save_from_share_with_meta(
        &self,
        request: &ShareSaveFileRequest,
    ) -> AppResult<Option<TransferSavedFile>> {
        if !self.is_share_save_ready() {
            return Err(AppError::InvalidParameter(
                "已启用夸克网盘未配置有效 Cookie，请在设置中填写夸克 Cookie 后再导入夸克分享链接"
                    .to_owned(),
            ));
        }

        let parsed = Url::parse(&request.share_url).map_err(|e| {
            AppError::InvalidParameter(format!(
                "invalid quark share url '{}': {e}",
                request.share_url
            ))
        })?;
        let parts = parse_share_parts(&parsed).ok_or_else(|| {
            AppError::InvalidParameter(format!(
                "unsupported quark share url '{}'",
                request.share_url
            ))
        })?;

        let source_fid = request
            .source_file_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::InvalidParameter(
                    "missing quark source_file_id for same-provider share save".to_owned(),
                )
            })?;
        let source_token = request
            .source_file_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::InvalidParameter(
                    "missing quark source_file_token for same-provider share save".to_owned(),
                )
            })?;

        let saved_fid = match self
            .quark
            .save_share_file(
                &parts.pwd_id,
                &parts.passcode,
                source_fid,
                source_token,
                &request.target_parent_dir_id,
            )
            .await
        {
            Ok(fid) => fid,
            Err(err) => return Err(self.map_client_error(err).await),
        };

        let needs_rename = !request.target_file_name.trim().is_empty()
            && request.source_file_name.as_deref() != Some(request.target_file_name.as_str());
        if needs_rename {
            match self
                .quark
                .rename(&saved_fid, &request.target_file_name)
                .await
            {
                Ok(()) => {}
                Err(RequestError::AlreadyExists) => {
                    // Quark may return AlreadyExists when renaming a file to its own current name;
                    // verify whether the saved fid already has the target filename.
                    let siblings = self.list_and_cache(&request.target_parent_dir_id).await?;
                    let already_named = siblings
                        .iter()
                        .any(|f| f.fid == saved_fid && f.file_name == request.target_file_name);
                    if !already_named {
                        return Err(AppError::ExternalService(
                            format!(
                                "quark rename conflict for target '{}'",
                                request.target_file_name
                            ),
                            false,
                        ));
                    }
                }
                Err(err) => return Err(self.map_client_error(err).await),
            }
        }

        Ok(Some(TransferSavedFile {
            remote_file_id: saved_fid,
            provider_meta_json: None,
        }))
    }

    fn is_share_save_ready(&self) -> bool {
        self.quark.has_cookie_sync()
    }

    async fn invalidate_dir_cache(&self, dir_id: &str, remote_path: &str) {
        invalidate_dir_cache(&self.dir_cache, dir_id, remote_path).await;
    }

    async fn download_library_file(&self, file_id: &str, local_path: &str) -> AppResult<()> {
        if let Err(err) = self.quark.download_file_to_path(file_id, local_path).await {
            return Err(self.map_client_error(err).await);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "quark_gateway_tests.rs"]
mod tests;
