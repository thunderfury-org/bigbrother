use chrono::{DateTime, Utc};
use sea_orm::{ActiveValue::Set, EntityTrait};

use crate::{DatabaseConnection, entity::model::import_record as import_record_model};

pub use crate::db::connect_in_memory_test_db as fresh_db;

pub struct RawImportRecordInsert {
    pub source_kind: String,
    pub source: String,
    pub status: String,
    pub summary_json: Option<String>,
    pub error_kind: Option<String>,
    pub error_message: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

pub async fn insert_raw_import_record(
    db: &DatabaseConnection,
    record: RawImportRecordInsert,
) -> i64 {
    let inserted = import_record_model::Entity::insert(import_record_model::ActiveModel {
        source_kind: Set(record.source_kind),
        source: Set(record.source),
        status: Set(record.status),
        summary_json: Set(record.summary_json),
        error_kind: Set(record.error_kind),
        error_message: Set(record.error_message),
        created_at: Set(record.created_at),
        updated_at: Set(record.updated_at),
        finished_at: Set(record.finished_at),
        ..Default::default()
    })
    .exec(db)
    .await
    .unwrap();
    inserted.last_insert_id
}
