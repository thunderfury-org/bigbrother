use std::{sync::Arc, time::Duration};

use bigbrother_domain::error::AppResult;

#[async_trait::async_trait]
pub trait DownloadUrlCache: Send + Sync {
    async fn get_download_url(&self, key: &str) -> AppResult<Option<String>>;
    async fn set_download_url(&self, key: &str, url: &str, ttl: Duration) -> AppResult<()>;
}

pub type DownloadUrlCacheHandle = Arc<dyn DownloadUrlCache>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadUrlRequest {
    pub drive_id: String,
    pub remote_file_id: String,
    pub provider_meta_json: Option<String>,
    pub user_agent: Option<String>,
}

#[async_trait::async_trait]
pub trait DownloadUrlSource: Send + Sync {
    fn scopes_download_url_by_user_agent(&self, _drive_id: &str) -> bool {
        true
    }

    async fn get_download_url(&self, request: &DownloadUrlRequest) -> AppResult<String>;
}

pub type DownloadUrlSourceHandle = Arc<dyn DownloadUrlSource>;
