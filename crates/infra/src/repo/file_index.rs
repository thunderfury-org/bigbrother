use sea_orm::DatabaseConnection;

use crate::entity;
use bigbrother_application::ports::{FileIndexRecordInput, FileIndexRepository, FileSearchRecord};
use bigbrother_domain::error::AppResult;

#[derive(Clone)]
pub struct SeaOrmFileIndexRepository {
    db: DatabaseConnection,
}

impl SeaOrmFileIndexRepository {
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }
}

#[async_trait::async_trait]
impl FileIndexRepository for SeaOrmFileIndexRepository {
    async fn record_files(&self, files: &[FileIndexRecordInput]) -> AppResult<()> {
        entity::file_index::record_files(&self.db, files).await
    }

    async fn search_files(&self, keyword: &str, limit: u64) -> AppResult<Vec<FileSearchRecord>> {
        entity::file_index::search_files(&self.db, keyword, limit).await
    }

    async fn get_records_by_ids(&self, ids: &[i64]) -> AppResult<Vec<FileSearchRecord>> {
        entity::file_index::get_records_by_ids(&self.db, ids).await
    }
}

#[cfg(test)]
#[path = "file_index_tests.rs"]
mod tests;
