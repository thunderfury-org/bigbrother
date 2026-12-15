use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::{Router, body::to_bytes, http::StatusCode, response::Response};
use sea_orm::DatabaseConnection;
use tower::ServiceExt;

use crate::{
    application::{
        delete_media::DeleteMediaService,
        file_index::FileIndexService,
        library_locks::LibraryLockCoordinator,
        ports::{
            CommitLibraryFileInput, DriveFileUpsert, DriveRegistry, EpisodeSlotInput, FileStore,
            LibraryFileMetadataInput, LibraryGateway, LibraryMediaUpdate, LibraryMediaUpdateKind,
            LibraryUpdateNotifier, LocalEntry, MediaItemUpsert, MediaLibraryRepository,
            RegisteredDrive, library_update::test_support::RecordingLibraryUpdateNotifier,
        },
    },
    domain::{
        drive::DriveProviderKind, import::LibraryFile, library::LibraryFileRole, media::MediaType,
        share::FileHash,
    },
    error::AppResult,
    infrastructure::repo::{
        file_index::SeaOrmFileIndexRepository, import_record::SeaOrmImportRecordRepository,
        media_library::SeaOrmMediaLibraryRepository,
    },
    interface::http::console::ConsoleContext,
    migration::{Migrator, MigratorTrait},
};

#[derive(Clone, Default)]
struct FakeLibraryGateway {
    trashed: Arc<Mutex<Vec<Vec<String>>>>,
    list_calls: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl LibraryGateway for FakeLibraryGateway {
    async fn list_library_files(&self, _dir_id: &str) -> AppResult<Vec<LibraryFile>> {
        self.list_calls.fetch_add(1, Ordering::SeqCst);
        Ok(Vec::new())
    }

    async fn get_library_dir_id_by_path(&self, _path: &str) -> AppResult<Option<String>> {
        Ok(None)
    }

    async fn ensure_dir(&self, _path: &str) -> AppResult<String> {
        unimplemented!()
    }

    async fn list_library_dir_ids(&self, _dir_id: &str) -> AppResult<HashMap<String, String>> {
        unimplemented!()
    }

    async fn mkdir_library_dir(
        &self,
        _parent_dir_id: &str,
        _folder_name: &str,
    ) -> AppResult<String> {
        unimplemented!()
    }

    async fn trash_library_files(&self, file_ids: &[String]) -> AppResult<()> {
        self.trashed.lock().unwrap().push(file_ids.to_vec());
        Ok(())
    }

    async fn upload(
        &self,
        _parent_dir_id: &str,
        _file_name: &str,
        _hash: &FileHash,
        _size: u64,
    ) -> AppResult<Option<String>> {
        unimplemented!()
    }

    async fn download_library_file(&self, _file_id: &str, _local_path: &str) -> AppResult<()> {
        unimplemented!()
    }
}

#[derive(Clone, Default)]
struct FakeDriveRegistry {
    drives: Vec<RegisteredDrive>,
}

impl DriveRegistry for FakeDriveRegistry {
    fn list_enabled_drives(&self) -> Vec<RegisteredDrive> {
        self.drives.clone()
    }

    fn get_drive(&self, drive_id: &str) -> Option<RegisteredDrive> {
        self.drives.iter().find(|d| d.drive_id == drive_id).cloned()
    }
}

#[derive(Clone, Default)]
struct RecordingFileStore {
    removed_files: Arc<Mutex<Vec<String>>>,
    removed_dirs: Arc<Mutex<Vec<String>>>,
}

#[async_trait::async_trait]
impl FileStore for RecordingFileStore {
    async fn read_to_string_if_exists(&self, _path: &str) -> AppResult<Option<String>> {
        Ok(None)
    }
    async fn metadata_len_if_exists(&self, _path: &str) -> AppResult<Option<u64>> {
        Ok(None)
    }
    async fn ensure_parent_dir(&self, _path: &str) -> AppResult<()> {
        Ok(())
    }
    async fn write(&self, _path: &str, _content: &[u8]) -> AppResult<()> {
        Ok(())
    }
    async fn read_dir(&self, _path: &str) -> AppResult<Vec<LocalEntry>> {
        Ok(Vec::new())
    }
    async fn remove_file(&self, _path: &str) -> AppResult<()> {
        Ok(())
    }
    async fn remove_dir_all(&self, _path: &str) -> AppResult<()> {
        Ok(())
    }
    async fn remove_file_if_exists(&self, path: &str) -> AppResult<()> {
        self.removed_files.lock().unwrap().push(path.to_owned());
        Ok(())
    }
    async fn remove_dir_all_if_exists(&self, path: &str) -> AppResult<()> {
        self.removed_dirs.lock().unwrap().push(path.to_owned());
        Ok(())
    }
}

async fn fresh_db() -> DatabaseConnection {
    let mut options = sea_orm::ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false);
    let db = sea_orm::Database::connect(options).await.unwrap();
    Migrator::up(&db, None).await.unwrap();
    db
}

fn registered_drive(
    drive_id: &str,
    name: &str,
    provider: DriveProviderKind,
    remote_path: &str,
    gateway: FakeLibraryGateway,
) -> RegisteredDrive {
    RegisteredDrive {
        drive_id: drive_id.to_owned(),
        name: name.to_owned(),
        provider,
        priority: 100,
        remote_path: remote_path.to_owned(),
        capabilities: provider.capabilities(),
        gateway: Arc::new(gateway),
    }
}

async fn seed_sample_library(db: &DatabaseConnection) -> (i64, i64) {
    let repo = SeaOrmMediaLibraryRepository::new(db.clone());
    let movie_res = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: MediaItemUpsert {
                media_type: MediaType::Movie,
                tmdb_id: 27205,
                title: "Inception".to_owned(),
                original_title: Some("Inception".to_owned()),
                year: Some("2010".to_owned()),
                category: Some("电影".to_owned()),
                subcategory: Some("欧美".to_owned()),
                library_dir_rel_path: "电影/欧美/Inception (2010) {tmdb-27205}".to_owned(),
            },
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: "pan123-main".to_owned(),
                remote_file_id: "r-inc-1".to_owned(),
                parent_remote_file_id: Some("r-inc-dir".to_owned()),
                file_name: "Inception (2010) {tmdb-27205}.mkv".to_owned(),
                remote_path: "/MediaA/电影/欧美/Inception (2010) {tmdb-27205}/Inception (2010) {tmdb-27205}.mkv".to_owned(),
                is_dir: false,
                size: 1024,
                hash: Some(FileHash::from_type_and_value("md5", "inc1").unwrap()),
                provider_meta_json: None,
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path: "电影/欧美/Inception (2010) {tmdb-27205}/Inception (2010) {tmdb-27205}.mkv".to_owned(),
                file_name: "Inception (2010) {tmdb-27205}.mkv".to_owned(),
                extension: "mkv".to_owned(),
                resolution: Some("1080p".to_owned()),
                quality: None,
                video_codec: None,
                audio_codec: None,
                hdr: None,
                release_group: None,
            },
        })
        .await
        .unwrap();

    let tv_ep1 = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: MediaItemUpsert {
                media_type: MediaType::Tv,
                tmdb_id: 1396,
                title: "Breaking Bad".to_owned(),
                original_title: Some("Breaking Bad".to_owned()),
                year: Some("2008".to_owned()),
                category: Some("电视剧".to_owned()),
                subcategory: Some("欧美".to_owned()),
                library_dir_rel_path: "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}".to_owned(),
            },
            episode: Some(EpisodeSlotInput {
                season_number: 1,
                season_rel_path: "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01".to_owned(),
                episode_number: 1,
                second_episode_number: None,
            }),
            drive_file: DriveFileUpsert {
                drive_id: "pan123-main".to_owned(),
                remote_file_id: "r-bb-ep1".to_owned(),
                parent_remote_file_id: None,
                file_name: "S01E01.mkv".to_owned(),
                remote_path:
                    "/MediaA/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01/S01E01.mkv"
                        .to_owned(),
                is_dir: false,
                size: 2048,
                hash: Some(FileHash::from_type_and_value("md5", "bb1").unwrap()),
                provider_meta_json: None,
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path:
                    "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01/S01E01.mkv".to_owned(),
                file_name: "S01E01.mkv".to_owned(),
                extension: "mkv".to_owned(),
                resolution: None,
                quality: None,
                video_codec: None,
                audio_codec: None,
                hdr: None,
                release_group: None,
            },
        })
        .await
        .unwrap();

    repo.commit_library_file_binding(&CommitLibraryFileInput {
        media_item: MediaItemUpsert {
            media_type: MediaType::Tv,
            tmdb_id: 1396,
            title: "Breaking Bad".to_owned(),
            original_title: Some("Breaking Bad".to_owned()),
            year: Some("2008".to_owned()),
            category: Some("电视剧".to_owned()),
            subcategory: Some("欧美".to_owned()),
            library_dir_rel_path: "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}".to_owned(),
        },
        episode: Some(EpisodeSlotInput {
            season_number: 1,
            season_rel_path: "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01".to_owned(),
            episode_number: 2,
            second_episode_number: None,
        }),
        drive_file: DriveFileUpsert {
            drive_id: "pan115-alt".to_owned(),
            remote_file_id: "r-bb-ep2".to_owned(),
            parent_remote_file_id: None,
            file_name: "S01E02.mkv".to_owned(),
            remote_path: "/MediaB/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01/S01E02.mkv"
                .to_owned(),
            is_dir: false,
            size: 2048,
            hash: Some(FileHash::from_type_and_value("sha1", "bb2").unwrap()),
            provider_meta_json: None,
        },
        library_file: LibraryFileMetadataInput {
            file_role: LibraryFileRole::Video,
            subtitle_lang: None,
            logical_rel_path: "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01/S01E02.mkv"
                .to_owned(),
            file_name: "S01E02.mkv".to_owned(),
            extension: "mkv".to_owned(),
            resolution: None,
            quality: None,
            video_codec: None,
            audio_codec: None,
            hdr: None,
            release_group: None,
        },
    })
    .await
    .unwrap();

    (movie_res.record.media_item.id, tv_ep1.record.media_item.id)
}

struct TestSetup {
    db: DatabaseConnection,
    router: Router,
    gw_a: FakeLibraryGateway,
    gw_b: FakeLibraryGateway,
    file_store: RecordingFileStore,
    notifier: RecordingLibraryUpdateNotifier,
    movie_id: i64,
    tv_id: i64,
}

async fn setup_with_seeded_db() -> TestSetup {
    let db = fresh_db().await;
    let (movie_id, tv_id) = seed_sample_library(&db).await;

    let gw_a = FakeLibraryGateway::default();
    let gw_b = FakeLibraryGateway::default();
    let registry = FakeDriveRegistry {
        drives: vec![
            registered_drive(
                "pan123-main",
                "主 123 盘",
                DriveProviderKind::Pan123,
                "/MediaA",
                gw_a.clone(),
            ),
            registered_drive(
                "pan115-alt",
                "备用 115",
                DriveProviderKind::Pan115,
                "/MediaB",
                gw_b.clone(),
            ),
        ],
    };
    let file_store = RecordingFileStore::default();
    let notifier = RecordingLibraryUpdateNotifier::default();
    let service = DeleteMediaService::new(
        Arc::new(SeaOrmMediaLibraryRepository::new(db.clone())),
        Arc::new(registry),
        LibraryLockCoordinator::new(),
        Arc::new(file_store.clone()),
        "/local",
        Arc::new(notifier.clone()) as Arc<dyn LibraryUpdateNotifier>,
    );

    let repo = SeaOrmImportRecordRepository::new(db.clone());
    let file_service = FileIndexService::new(SeaOrmFileIndexRepository::new(db.clone()));
    let router = crate::interface::http::console::new_router(
        ConsoleContext::new_with_delete_media(repo, file_service, service),
    );

    TestSetup {
        db,
        router,
        gw_a,
        gw_b,
        file_store,
        notifier,
        movie_id,
        tv_id,
    }
}

fn request(uri: &str) -> axum::http::Request<axum::body::Body> {
    axum::http::Request::builder()
        .uri(uri)
        .body(axum::body::Body::empty())
        .unwrap()
}

async fn json_body(response: Response) -> serde_json::Value {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn list_without_service_returns_503() {
    let db = fresh_db().await;
    let repo = SeaOrmImportRecordRepository::new(db.clone());
    let file_service = FileIndexService::new(SeaOrmFileIndexRepository::new(db));
    let router = crate::interface::http::console::new_router(ConsoleContext::new_without_import(
        repo,
        file_service,
    ));
    let response = router.oneshot(request("/api/media-dirs")).await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn delete_without_service_returns_503() {
    let db = fresh_db().await;
    let repo = SeaOrmImportRecordRepository::new(db.clone());
    let file_service = FileIndexService::new(SeaOrmFileIndexRepository::new(db));
    let router = crate::interface::http::console::new_router(ConsoleContext::new_without_import(
        repo,
        file_service,
    ));
    let response = router
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri("/api/media-dirs/delete")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(r#"{"items":[]}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn list_root_and_parent_browse_virtual_tree_with_drive_badges_and_zero_remote_calls() {
    let setup = setup_with_seeded_db().await;

    let response = setup
        .router
        .clone()
        .oneshot(request("/api/media-dirs"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json = json_body(response).await;
    assert_eq!(json["items"][0]["dir_id"], "电影");
    assert_eq!(json["items"][0]["display_name"], "电影");
    assert_eq!(json["items"][0]["deletable"], false);
    assert!(json["items"][0].get("relative_path").is_none());
    assert_eq!(
        json["items"][0]["drive_ids"],
        serde_json::json!(["pan123-main"])
    );
    assert_eq!(json["items"][0]["drives"][0]["drive_name"], "主 123 盘");
    assert_eq!(json["items"][0]["drives"][0]["provider"], "pan123");

    assert_eq!(json["items"][1]["dir_id"], "电视剧");
    assert_eq!(
        json["items"][1]["drive_ids"],
        serde_json::json!(["pan115-alt", "pan123-main"])
    );

    let sub_resp = setup
        .router
        .clone()
        .oneshot(request(
            "/api/media-dirs?parent_id=%E7%94%B5%E8%A7%86%E5%89%A7%2F%E6%AC%A7%E7%BE%8E",
        ))
        .await
        .unwrap();
    assert_eq!(sub_resp.status(), StatusCode::OK);
    let sub_json = json_body(sub_resp).await;
    assert_eq!(sub_json["items"].as_array().unwrap().len(), 1);
    let leaf = &sub_json["items"][0];
    assert_eq!(leaf["dir_id"], setup.tv_id.to_string());
    assert_eq!(leaf["display_name"], "Breaking Bad (2008) {tmdb-1396}");
    assert_eq!(leaf["deletable"], true);
    assert_eq!(leaf["media_item_id"], setup.tv_id);
    assert_eq!(leaf["media_type"], "tv");
    assert_eq!(leaf["tmdb_id"], 1396);
    assert_eq!(leaf["library_file_count"], 2);
    assert_eq!(
        leaf["relative_path"],
        "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}"
    );

    assert_eq!(setup.gw_a.list_calls.load(Ordering::SeqCst), 0);
    assert_eq!(setup.gw_b.list_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn search_query_ignores_parent_id_and_returns_db_drive_metadata() {
    let setup = setup_with_seeded_db().await;
    let response = setup
        .router
        .oneshot(request("/api/media-dirs?q=Inception&parent_id=999"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json = json_body(response).await;
    assert_eq!(json["items"].as_array().unwrap().len(), 1);
    assert_eq!(json["items"][0]["dir_id"], setup.movie_id.to_string());
    assert_eq!(json["items"][0]["media_item_id"], setup.movie_id);
    assert_eq!(json["items"][0]["media_type"], "movie");
    assert_eq!(json["items"][0]["tmdb_id"], 27205);
    assert_eq!(
        json["items"][0]["relative_path"],
        "电影/欧美/Inception (2010) {tmdb-27205}"
    );
    assert_eq!(json["items"][0]["deletable"], true);
    assert_eq!(
        json["items"][0]["drive_ids"],
        serde_json::json!(["pan123-main"])
    );
    assert_eq!(setup.gw_a.list_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn delete_by_dir_id_and_relative_path_trashes_multi_drive_files_and_deletes_db_rows() {
    let setup = setup_with_seeded_db().await;
    let payload = serde_json::json!({
        "items": [
            {
                "dir_id": setup.tv_id.to_string(),
                "relative_path": "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}"
            }
        ]
    });
    let response = setup
        .router
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri("/api/media-dirs/delete")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        setup.gw_a.trashed.lock().unwrap().as_slice(),
        &[vec!["r-bb-ep1".to_owned()]]
    );
    assert_eq!(
        setup.gw_b.trashed.lock().unwrap().as_slice(),
        &[vec!["r-bb-ep2".to_owned()]]
    );

    let repo = SeaOrmMediaLibraryRepository::new(setup.db.clone());
    assert!(
        repo.get_media_item_tree(MediaType::Tv, 1396)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        repo.get_media_item_tree(MediaType::Movie, 27205)
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(
        setup.file_store.removed_dirs.lock().unwrap().as_slice(),
        &["/local/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}".to_owned()]
    );
    assert_eq!(
        setup.notifier.batches(),
        vec![vec![LibraryMediaUpdate {
            path: "/local/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}".to_owned(),
            kind: LibraryMediaUpdateKind::Deleted,
        }]]
    );
}

#[tokio::test]
async fn delete_by_media_item_id_and_tmdb_work() {
    let setup = setup_with_seeded_db().await;
    let payload = serde_json::json!({
        "items": [
            { "media_item_id": setup.movie_id },
            { "media_type": "tv", "tmdb_id": 1396 }
        ]
    });
    let response = setup
        .router
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri("/api/media-dirs/delete")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let repo = SeaOrmMediaLibraryRepository::new(setup.db.clone());
    assert!(repo.list_media_items().await.unwrap().is_empty());
}

#[tokio::test]
async fn delete_rejects_non_media_path_and_incomplete_tmdb_pair() {
    let setup = setup_with_seeded_db().await;
    let response = setup
        .router
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri("/api/media-dirs/delete")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(
                    r#"{"items":[{"dir_id":"2","relative_path":"电影"}]}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    let half_tmdb = setup
        .router
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri("/api/media-dirs/delete")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(
                    r#"{"items":[{"media_type":"movie"}]}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(half_tmdb.status(), StatusCode::BAD_REQUEST);
}
