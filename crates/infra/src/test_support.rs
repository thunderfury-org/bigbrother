use chrono::{DateTime, Utc};
use sea_orm::{
    ActiveValue::Set, ConnectOptions, ConnectionTrait, Database, DbBackend, EntityTrait, Statement,
};
use sea_orm_migration::MigratorTrait;

use crate::{
    DatabaseConnection, entity::model::import_record as import_record_model, migration::Migrator,
};

pub use crate::db::connect_in_memory_test_db as fresh_db;

pub async fn db_before_migration(target_name: &str) -> DatabaseConnection {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false);
    let db = Database::connect(options).await.unwrap();
    let migrations = Migrator::migrations();
    let idx = migrations
        .iter()
        .position(|m| m.name() == target_name)
        .unwrap_or_else(|| panic!("migration `{target_name}` not found"));
    Migrator::up(&db, Some(idx as u32)).await.unwrap();
    db
}

pub async fn run_migrations_through(db: &DatabaseConnection, target_name: &str) {
    let migrations = Migrator::migrations();
    let target_idx = migrations
        .iter()
        .position(|m| m.name() == target_name)
        .unwrap_or_else(|| panic!("migration `{target_name}` not found"));
    let applied = Migrator::get_applied_migrations(db).await.unwrap().len();
    if target_idx + 1 > applied {
        let steps = (target_idx + 1 - applied) as u32;
        Migrator::up(db, Some(steps)).await.unwrap();
    }
}

pub async fn run_latest_migrations(db: &DatabaseConnection) {
    Migrator::up(db, None).await.unwrap();
}

/// Inserts a row using the legacy pre-`m20261226_120000` `event` schema (`ack` column).
pub async fn insert_raw_event(db: &DatabaseConnection, name: &str, payload: &str, ack: bool) {
    let stmt = Statement::from_sql_and_values(
        DbBackend::Sqlite,
        "INSERT INTO event (name, payload, ack, create_time, update_time) VALUES (?, ?, ?, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
        [name.into(), payload.into(), i64::from(ack).into()],
    );
    db.execute_raw(stmt).await.unwrap();
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRowState {
    pub name: String,
    pub status: String,
    pub attempts: i32,
    pub last_error: Option<String>,
}

pub async fn list_all_event_states(db: &DatabaseConnection) -> Vec<EventRowState> {
    db.query_all_raw(Statement::from_string(
        DbBackend::Sqlite,
        "SELECT name, status, attempts, last_error FROM event ORDER BY id ASC",
    ))
    .await
    .unwrap()
    .into_iter()
    .map(|row| EventRowState {
        name: row.try_get_by_index::<String>(0).unwrap(),
        status: row.try_get_by_index::<String>(1).unwrap(),
        attempts: row.try_get_by_index::<i32>(2).unwrap(),
        last_error: row.try_get_by_index::<Option<String>>(3).unwrap(),
    })
    .collect()
}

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
