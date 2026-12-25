use sea_orm::DatabaseConnection;

use crate::infrastructure::{entity::event, error_conversions::map_db_err};
use bigbrother_domain::error::AppResult;

#[derive(Debug, Clone)]
pub struct EventRecord {
    pub id: i64,
    pub payload: String,
}

#[derive(Clone)]
pub struct SeaOrmEventStore {
    db: DatabaseConnection,
}

impl SeaOrmEventStore {
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }

    pub async fn append(&self, name: &str, payload: &str) -> AppResult<()> {
        event::add_record(&self.db, name, payload)
            .await
            .map_err(map_db_err)?;
        Ok(())
    }

    pub async fn list_pending(&self, name: &str, limit: u64) -> AppResult<Vec<EventRecord>> {
        Ok(event::list_next_records(&self.db, name, limit)
            .await
            .map_err(map_db_err)?
            .into_iter()
            .map(|record| EventRecord {
                id: record.id,
                payload: record.payload,
            })
            .collect())
    }

    pub async fn ack(&self, id: i64) -> AppResult<()> {
        event::mark_as_acknowledged(&self.db, id)
            .await
            .map_err(map_db_err)?;
        Ok(())
    }
}
