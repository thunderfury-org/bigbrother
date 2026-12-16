use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use sea_orm::{ConnectionTrait, DbBackend, Statement, TransactionTrait};

use super::connect_sqlite_file;

static TEMP_DB_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDbDir {
    path: PathBuf,
}

impl TempDbDir {
    fn new() -> Self {
        let counter = TEMP_DB_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("bigbrother-db-{}-{counter}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn db_path(&self) -> PathBuf {
        self.path.join("data.db")
    }
}

impl Drop for TempDbDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[tokio::test]
async fn sqlite_file_enables_wal_busy_timeout_and_foreign_keys() {
    let dir = TempDbDir::new();
    let db = connect_sqlite_file(&dir.db_path()).await.unwrap();

    let journal_mode: String = db
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "PRAGMA journal_mode",
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(journal_mode.to_ascii_lowercase(), "wal");

    let busy_timeout: i64 = db
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "PRAGMA busy_timeout",
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(busy_timeout, 5000);

    let foreign_keys: i64 = db
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "PRAGMA foreign_keys",
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(foreign_keys, 1);
}

#[tokio::test]
async fn sqlite_file_allows_concurrent_reads_while_write_transaction_is_open() {
    let dir = TempDbDir::new();
    let db = connect_sqlite_file(&dir.db_path()).await.unwrap();

    let txn = db.begin().await.unwrap();
    txn.execute_unprepared(
        "INSERT INTO media_item (media_type, tmdb_id, title, library_dir_rel_path, created_at, updated_at)
         VALUES ('movie', 27205, 'Inception', '电影/欧美/Inception (2010) {tmdb-27205}', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
    )
    .await
    .unwrap();

    // Concurrent read on a different pooled connection must succeed immediately without SQLITE_BUSY.
    let visible_before_commit: i64 = db
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT COUNT(*) FROM media_item",
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(visible_before_commit, 0);

    txn.commit().await.unwrap();

    let visible_after_commit: i64 = db
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT COUNT(*) FROM media_item",
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(visible_after_commit, 1);
}

#[tokio::test]
async fn migrations_create_media_library_tables_and_preserve_existing_tables() {
    let db = super::connect_in_memory_test_db().await;

    let tables = db
        .query_all_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name",
        ))
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.try_get_by_index::<String>(0).unwrap())
        .collect::<Vec<_>>();

    for required in [
        "media_item",
        "media_season",
        "media_episode",
        "drive_file",
        "library_file",
        "file_index",
        "file_location",
        "file_description",
        "file_location_description",
        "file_location_fts",
        "subscription",
        "import_record",
    ] {
        assert!(
            tables.iter().any(|t| t == required),
            "expected table {required} in {tables:?}"
        );
    }
}
