use sea_orm::DatabaseConnection;

use crate::{
    application::ports::{TelegramExportStateRecord, TelegramExportStateRepository},
    infrastructure::{entity, error_conversions::map_db_err},
};
use bigbrother_domain::error::AppResult;

#[derive(Clone)]
pub struct SeaOrmTelegramExportStateRepository {
    db: DatabaseConnection,
}

impl SeaOrmTelegramExportStateRepository {
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }
}

#[async_trait::async_trait]
impl TelegramExportStateRepository for SeaOrmTelegramExportStateRepository {
    async fn get(
        &self,
        source_type: &str,
        source_value: &str,
    ) -> AppResult<Option<TelegramExportStateRecord>> {
        entity::telegram_export_state::get(&self.db, source_type, source_value)
            .await
            .map_err(map_db_err)
    }

    async fn upsert(&self, record: &TelegramExportStateRecord) -> AppResult<()> {
        entity::telegram_export_state::upsert(&self.db, record)
            .await
            .map_err(map_db_err)?;
        Ok(())
    }
}
