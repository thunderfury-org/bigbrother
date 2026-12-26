use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use sea_orm::{ConnectionTrait, DbBackend, Statement};

use crate::repo::{
    file_index::SeaOrmFileIndexRepository, media_library::SeaOrmMediaLibraryRepository,
};
use bigbrother_application::ports::{
    CommitLibraryFileInput, DriveFileUpsert, EpisodeSlotInput, FileIndexRecordInput,
    FileIndexRepository, LibraryFileMetadataInput, MediaItemUpsert, MediaLibraryRepository,
};
use bigbrother_domain::{library::LibraryFileRole, media::MediaType, share::FileHash};

use super::{DEFAULT_SQLITE_BUSY_TIMEOUT, begin_write_transaction, connect_sqlite_file};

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
    assert_eq!(busy_timeout, DEFAULT_SQLITE_BUSY_TIMEOUT.as_millis() as i64);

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

    let txn = begin_write_transaction(&db).await.unwrap();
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
async fn sqlite_file_serializes_concurrent_episode_binding_and_file_index_writes() {
    let dir = TempDbDir::new();
    let db = connect_sqlite_file(&dir.db_path()).await.unwrap();
    let media_repo = SeaOrmMediaLibraryRepository::new(db.clone());
    let file_index_repo = SeaOrmFileIndexRepository::new(db.clone());

    let mut handles = Vec::new();
    for episode in 1..=8u32 {
        let media_repo = media_repo.clone();
        let file_index_repo = file_index_repo.clone();
        handles.push(tokio::spawn(async move {
            let file_name = format!("Show.2026.S01E{episode:02}.1080p.mkv");
            let remote_path = format!("/media/电视剧/国产/Show (2026)/Season 01/{file_name}");
            let logical_rel_path = format!("电视剧/国产/Show (2026)/Season 01/{file_name}");

            file_index_repo
                .record_files(&[FileIndexRecordInput {
                    file_name: file_name.clone(),
                    file_path: "/share/Show".to_owned(),
                    size: 1024 * u64::from(episode),
                    hash_type: "md5".to_owned(),
                    hash_value: format!("{episode:032x}"),
                    description: Some("concurrent import".to_owned()),
                }])
                .await?;

            media_repo
                .commit_library_file_binding(&CommitLibraryFileInput {
                    media_item: MediaItemUpsert {
                        media_type: MediaType::Tv,
                        tmdb_id: 99_001,
                        title: "Show".to_owned(),
                        original_title: Some("Show".to_owned()),
                        year: Some("2026".to_owned()),
                        category: Some("电视剧".to_owned()),
                        subcategory: Some("国产".to_owned()),
                        library_dir_rel_path: "电视剧/国产/Show (2026)".to_owned(),
                    },
                    episode: Some(EpisodeSlotInput {
                        season_number: 1,
                        season_rel_path: "电视剧/国产/Show (2026)/Season 01".to_owned(),
                        episode_number: episode,
                        second_episode_number: None,
                    }),
                    drive_file: DriveFileUpsert {
                        drive_id: "pan123-main".to_owned(),
                        remote_file_id: format!("remote-ep-{episode}"),
                        parent_remote_file_id: Some("remote-season-1".to_owned()),
                        file_name: file_name.clone(),
                        remote_path,
                        is_dir: false,
                        size: 1024 * u64::from(episode),
                        hash: Some(FileHash::Md5(format!("{episode:032x}"))),
                        provider_meta_json: None,
                    },
                    library_file: LibraryFileMetadataInput {
                        file_role: LibraryFileRole::Video,
                        subtitle_lang: None,
                        logical_rel_path,
                        file_name,
                        extension: ".mkv".to_owned(),
                        resolution: Some("1080p".to_owned()),
                        quality: None,
                        video_codec: None,
                        audio_codec: None,
                        hdr: None,
                        release_group: None,
                    },
                })
                .await
        }));
    }

    for handle in handles {
        handle.await.unwrap().unwrap();
    }

    let bound = media_repo
        .find_media_library_files(MediaType::Tv, 99_001, Some(1), None)
        .await
        .unwrap();
    assert_eq!(bound.len(), 8);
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

#[tokio::test]
async fn rename_pending_notification_event_migration_is_idempotent_and_preserves_acked_rows() {
    use bigbrother_application::ports::{Event, Message};
    use sea_orm_migration::{MigratorTrait, SchemaManager};

    use crate::{
        migration::Migrator,
        test_support::{db_before_migration, insert_raw_event, run_migrations_through},
    };

    const TARGET_MIGRATION: &str = "m20261226_000000_rename_pending_notification_event_name";
    let db = db_before_migration(TARGET_MIGRATION).await;

    insert_raw_event(
        &db,
        "SendTelegramMessage",
        r#"{"message":"legacy pending","reply_to":null}"#,
        false,
    )
    .await;
    insert_raw_event(
        &db,
        "SendTelegramMessage",
        r#"{"message":"legacy acked","reply_to":null}"#,
        true,
    )
    .await;

    run_migrations_through(&db, TARGET_MIGRATION).await;

    // Running the target migration again must remain idempotent.
    let target_migration = Migrator::migrations()
        .into_iter()
        .find(|m| m.name() == TARGET_MIGRATION)
        .expect("target migration present");
    let manager = SchemaManager::new(&db);
    target_migration.up(&manager).await.unwrap();

    let rows = db
        .query_all_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT name, payload, ack FROM event ORDER BY id ASC",
        ))
        .await
        .unwrap();
    assert_eq!(rows.len(), 2);

    let pending_name: String = rows[0].try_get_by_index(0).unwrap();
    let pending_payload: String = rows[0].try_get_by_index(1).unwrap();
    let pending_ack: bool = rows[0].try_get_by_index(2).unwrap();
    assert_eq!(pending_name, Message::NAME);
    assert!(!pending_ack);
    let parsed: serde_json::Value = serde_json::from_str(&pending_payload).unwrap();
    assert_eq!(parsed["message"], "legacy pending");
    assert!(parsed["reply_to"].is_null());

    let acked_name: String = rows[1].try_get_by_index(0).unwrap();
    let acked_ack: bool = rows[1].try_get_by_index(2).unwrap();
    assert_eq!(acked_name, "SendTelegramMessage");
    assert!(acked_ack);
}

#[tokio::test]
async fn upgrade_event_table_migration_backfills_status_splits_pending_replies_and_is_idempotent() {
    use bigbrother_application::ports::{Event, Message};
    use sea_orm_migration::{MigratorTrait, SchemaManager};

    use crate::{
        migration::Migrator,
        test_support::{
            EventRowState, db_before_migration, insert_raw_event, list_all_event_states,
            run_latest_migrations,
        },
    };

    const TARGET_MIGRATION: &str =
        "m20261226_120000_upgrade_event_table_for_bounded_retry_and_reply_split";
    let db = db_before_migration("m20261226_000000_rename_pending_notification_event_name").await;

    insert_raw_event(
        &db,
        "SendTelegramMessage",
        r#"{"message":"legacy broadcast","reply_to":null}"#,
        false,
    )
    .await;
    insert_raw_event(
        &db,
        "SendTelegramMessage",
        r#"{"message":"legacy reply","reply_to":42}"#,
        false,
    )
    .await;
    insert_raw_event(
        &db,
        "SendTelegramMessage",
        r#"{"message":"legacy acked","reply_to":null}"#,
        true,
    )
    .await;
    insert_raw_event(
        &db,
        Message::NAME,
        r#"{"message":"pending reply","reply_to":99}"#,
        false,
    )
    .await;
    insert_raw_event(
        &db,
        Message::NAME,
        r#"{"message":"acked reply","reply_to":99}"#,
        true,
    )
    .await;
    insert_raw_event(&db, Message::NAME, "{not-json", false).await;

    run_latest_migrations(&db).await;

    // Re-running the migration must stay idempotent.
    let target_migration = Migrator::migrations()
        .into_iter()
        .find(|m| m.name() == TARGET_MIGRATION)
        .expect("target migration present");
    let manager = SchemaManager::new(&db);
    target_migration.up(&manager).await.unwrap();

    let states = list_all_event_states(&db).await;
    assert_eq!(
        states,
        vec![
            EventRowState {
                name: Message::NAME.to_owned(),
                status: "pending".to_owned(),
                attempts: 0,
                last_error: None,
            },
            EventRowState {
                name: "SendTelegramReply".to_owned(),
                status: "pending".to_owned(),
                attempts: 0,
                last_error: None,
            },
            EventRowState {
                name: "SendTelegramMessage".to_owned(),
                status: "succeeded".to_owned(),
                attempts: 0,
                last_error: None,
            },
            EventRowState {
                name: "SendTelegramReply".to_owned(),
                status: "pending".to_owned(),
                attempts: 0,
                last_error: None,
            },
            EventRowState {
                name: Message::NAME.to_owned(),
                status: "succeeded".to_owned(),
                attempts: 0,
                last_error: None,
            },
            EventRowState {
                name: Message::NAME.to_owned(),
                status: "pending".to_owned(),
                attempts: 0,
                last_error: None,
            },
        ]
    );

    let columns: Vec<String> = db
        .query_all_raw(Statement::from_string(
            DbBackend::Sqlite,
            "PRAGMA table_info('event')",
        ))
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.try_get_by_index::<String>(1).unwrap())
        .collect();
    assert!(!columns.iter().any(|c| c == "ack"));
    assert!(columns.iter().any(|c| c == "status"));
    assert!(columns.iter().any(|c| c == "attempts"));
    assert!(columns.iter().any(|c| c == "next_attempt_at"));
    assert!(columns.iter().any(|c| c == "last_error"));

    let indexes: Vec<String> = db
        .query_all_raw(Statement::from_string(
            DbBackend::Sqlite,
            "PRAGMA index_list('event')",
        ))
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.try_get_by_index::<String>(1).unwrap())
        .collect();
    assert!(!indexes.iter().any(|i| i == "idx-name-ack"));
    assert!(
        indexes
            .iter()
            .any(|i| i == "idx-event-name-status-next-attempt")
    );
}
