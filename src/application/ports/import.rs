use std::sync::Arc;

use crate::{
    domain::{
        import::{LibraryFile, MovieDetail, SearchMovieResult, SearchTvResult, TvDetail},
        media::Title,
        share::FileHash,
    },
    error::AppResult,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferSavedFile {
    pub remote_file_id: String,
    pub provider_meta_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareSaveFileRequest {
    pub share_url: String,
    pub source_file_id: Option<String>,
    pub target_parent_dir_id: String,
    pub target_file_name: String,
    pub hash: FileHash,
    pub size: u64,
}

#[async_trait::async_trait]
pub trait LibraryGateway: Send + Sync {
    async fn list_library_files(&self, dir_id: &str) -> AppResult<Vec<LibraryFile>>;
    async fn get_library_dir_id_by_path(&self, path: &str) -> AppResult<Option<String>>;
    async fn ensure_dir(&self, path: &str) -> AppResult<String>;
    async fn trash_library_files(&self, file_ids: &[String]) -> AppResult<()>;
    async fn upload(
        &self,
        parent_dir_id: &str,
        file_name: &str,
        hash: &FileHash,
        size: u64,
    ) -> AppResult<Option<String>>;
    async fn save_from_share(&self, request: &ShareSaveFileRequest) -> AppResult<Option<String>> {
        self.upload(
            &request.target_parent_dir_id,
            &request.target_file_name,
            &request.hash,
            request.size,
        )
        .await
    }
    async fn save_from_share_with_meta(
        &self,
        request: &ShareSaveFileRequest,
    ) -> AppResult<Option<TransferSavedFile>> {
        Ok(self
            .save_from_share(request)
            .await?
            .map(|remote_file_id| TransferSavedFile {
                remote_file_id,
                provider_meta_json: None,
            }))
    }
    fn is_share_save_ready(&self) -> bool {
        true
    }
    async fn invalidate_dir_cache(&self, _dir_id: &str, _remote_path: &str) {}
    async fn download_library_file(&self, file_id: &str, local_path: &str) -> AppResult<()>;
}

pub type LibraryGatewayHandle = Arc<dyn LibraryGateway>;

#[async_trait::async_trait]
pub trait MetadataCatalog: Send + Sync {
    async fn search_movie(&self, title: &str, year: &str) -> AppResult<Vec<SearchMovieResult>>;
    async fn get_movie_detail(&self, id: u32) -> AppResult<Option<MovieDetail>>;
    async fn search_tv(&self, title: &str, year: &str) -> AppResult<Vec<SearchTvResult>>;
    async fn get_tv_detail(&self, id: u32) -> AppResult<Option<TvDetail>>;
}

pub type MetadataCatalogHandle = Arc<dyn MetadataCatalog>;

#[async_trait::async_trait]
pub trait TitleExtractor: Send + Sync {
    async fn extract_title(&self, description: &str) -> AppResult<Option<Title>>;
}

pub type TitleExtractorHandle = Arc<dyn TitleExtractor>;
