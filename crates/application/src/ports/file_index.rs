use std::sync::Arc;

use bigbrother_domain::error::AppResult;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileIndexRecordInput {
    pub size: u64,
    pub hash_type: String,
    pub hash_value: String,
    pub file_name: String,
    pub file_path: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileLocationRecord {
    pub file_name: String,
    pub file_path: String,
    pub descriptions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSearchRecord {
    pub id: i64,
    pub size: u64,
    pub hash_type: String,
    pub hash_value: String,
    pub locations: Vec<FileLocationRecord>,
    pub rank: i64,
}

#[async_trait::async_trait]
pub trait FileIndexRepository: Send + Sync {
    async fn record_files(&self, files: &[FileIndexRecordInput]) -> AppResult<()>;
    async fn search_files(&self, keyword: &str, limit: u64) -> AppResult<Vec<FileSearchRecord>>;
    async fn get_records_by_ids(&self, ids: &[i64]) -> AppResult<Vec<FileSearchRecord>>;
}

pub type FileIndexRepo = Arc<dyn FileIndexRepository>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelegramExportStateRecord {
    pub source_type: String,
    pub source_value: String,
    pub description: Option<String>,
    pub status: String,
    pub error: Option<String>,
    pub attempt_count: i64,
    pub first_seen_at: String,
    pub last_attempt_at: String,
}

#[async_trait::async_trait]
pub trait TelegramExportStateRepository: Send + Sync {
    async fn get(
        &self,
        source_type: &str,
        source_value: &str,
    ) -> AppResult<Option<TelegramExportStateRecord>>;
    async fn upsert(&self, record: &TelegramExportStateRecord) -> AppResult<()>;
}

pub type TelegramExportStateRepo = Arc<dyn TelegramExportStateRepository>;
