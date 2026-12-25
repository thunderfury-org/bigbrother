use sea_orm::DatabaseConnection;

use crate::{entity, error_conversions::map_db_err};
use bigbrother_application::ports::{
    ImportRecordCreate, ImportRecordFilter, ImportRecordFinalize, ImportRecordPage,
    ImportRecordPaging, ImportRecordRepository, ImportRecordView,
};
use bigbrother_domain::error::AppResult;

#[derive(Clone)]
pub struct SeaOrmImportRecordRepository {
    db: DatabaseConnection,
}

impl SeaOrmImportRecordRepository {
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }
}

#[async_trait::async_trait]
impl ImportRecordRepository for SeaOrmImportRecordRepository {
    async fn create(&self, input: &ImportRecordCreate) -> AppResult<i64> {
        entity::import_record::insert(&self.db, input)
            .await
            .map_err(map_db_err)
    }

    async fn finalize(&self, id: i64, update: &ImportRecordFinalize) -> AppResult<()> {
        entity::import_record::finalize(&self.db, id, update)
            .await
            .map_err(map_db_err)?;
        Ok(())
    }

    async fn get(&self, id: i64) -> AppResult<Option<ImportRecordView>> {
        entity::import_record::find_by_id(&self.db, id)
            .await
            .map_err(map_db_err)
    }

    async fn list(
        &self,
        filter: &ImportRecordFilter,
        paging: ImportRecordPaging,
    ) -> AppResult<ImportRecordPage> {
        entity::import_record::list(&self.db, filter, paging)
            .await
            .map_err(map_db_err)
    }
}

#[cfg(test)]
#[path = "import_record_tests.rs"]
mod tests;
