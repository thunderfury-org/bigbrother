use std::{path::Path, time::Duration};

pub use sea_orm::DatabaseConnection;
use sea_orm::{
    ConnectOptions, Database, DbErr, SqliteTransactionMode, TransactionOptions, TransactionTrait,
    sqlx::sqlite::{SqliteJournalMode, SqliteSynchronous},
};

use crate::migration::{Migrator, MigratorTrait};
use bigbrother_domain::error::{AppError, AppResult};

pub const DEFAULT_SQLITE_BUSY_TIMEOUT: Duration = Duration::from_millis(15_000);
const SQLITE_FILE_MAX_CONNECTIONS: u32 = 8;

/// Opens a SQLite write transaction using `BEGIN IMMEDIATE` so concurrent
/// read-then-write transactions wait for `busy_timeout` instead of failing
/// immediately with `SQLITE_BUSY` on deferred read-to-write lock upgrades.
pub async fn begin_write_transaction<C>(db: &C) -> Result<C::Transaction, DbErr>
where
    C: TransactionTrait,
{
    db.begin_with_options(TransactionOptions {
        sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
        ..Default::default()
    })
    .await
}

pub async fn connect_sqlite_file(db_path: &Path) -> AppResult<DatabaseConnection> {
    if let Some(parent) = db_path.parent()
        && !parent.as_os_str().is_empty()
        && !std::fs::exists(parent)?
    {
        std::fs::create_dir_all(parent)?;
    }

    let conn_str = format!("sqlite:{}?mode=rwc", db_path.display());
    let mut opt = ConnectOptions::new(conn_str);
    opt.sqlx_logging(false)
        .min_connections(1)
        .max_connections(SQLITE_FILE_MAX_CONNECTIONS)
        .map_sqlx_sqlite_opts(|opts| {
            opts.create_if_missing(true)
                .journal_mode(SqliteJournalMode::Wal)
                .synchronous(SqliteSynchronous::Normal)
                .busy_timeout(DEFAULT_SQLITE_BUSY_TIMEOUT)
                .foreign_keys(true)
        });

    let db = Database::connect(opt)
        .await
        .map_err(|err| AppError::Database(format!("failed to connect database: {err}"), false))?;

    Migrator::up(&db, None)
        .await
        .map_err(|err| AppError::Database(format!("failed to run migration: {err}"), false))?;
    crate::entity::file_index::backfill_file_location_fts(&db).await?;

    Ok(db)
}

#[cfg(any(test, feature = "test-support"))]
pub async fn connect_in_memory_test_db() -> DatabaseConnection {
    let mut opt = ConnectOptions::new("sqlite::memory:");
    opt.sqlx_logging(false)
        .max_connections(1)
        .map_sqlx_sqlite_opts(|opts| {
            opts.busy_timeout(DEFAULT_SQLITE_BUSY_TIMEOUT)
                .foreign_keys(true)
        });
    let db = Database::connect(opt).await.unwrap();
    Migrator::up(&db, None).await.unwrap();
    db
}

#[cfg(test)]
#[path = "db_tests.rs"]
mod tests;
