use std::sync::Arc;

use bigbrother_domain::error::AppResult;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalEntry {
    pub path: String,
    pub is_dir: bool,
}

#[async_trait::async_trait]
pub trait FileStore: Send + Sync {
    async fn read_to_string_if_exists(&self, path: &str) -> AppResult<Option<String>>;
    async fn metadata_len_if_exists(&self, path: &str) -> AppResult<Option<u64>>;
    async fn ensure_parent_dir(&self, path: &str) -> AppResult<()>;
    async fn write(&self, path: &str, content: &[u8]) -> AppResult<()>;
    async fn read_dir(&self, path: &str) -> AppResult<Vec<LocalEntry>>;
    async fn remove_file(&self, path: &str) -> AppResult<()>;
    async fn remove_dir_all(&self, path: &str) -> AppResult<()>;
    async fn remove_file_if_exists(&self, path: &str) -> AppResult<()>;
    async fn remove_dir_all_if_exists(&self, path: &str) -> AppResult<()>;
}

pub type FileStoreHandle = Arc<dyn FileStore>;
