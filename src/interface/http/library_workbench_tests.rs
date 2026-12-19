use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{Router, body::to_bytes, http::StatusCode};
use serde_json::Value;
use tower::ServiceExt;

use crate::{
    application::{
        delete_media::DeleteMediaService,
        file_index::FileIndexService,
        library_locks::LibraryLockCoordinator,
        ports::{
            CommitLibraryFileInput, DownloadUrlCache, DownloadUrlRequest, DownloadUrlSource,
            DriveFileUpsert, DriveRegistry, DriveRegistryHandle, EpisodeSlotInput, FileStore,
            LibraryFileMetadataInput, LibraryGateway, LocalEntry, MediaItemUpsert,
            MediaLibraryRepo, NoopLibraryUpdateNotifier, RegisteredDrive, ShadowedDriveFileLink,
        },
        resolve_download_url::ResolveDownloadUrlService,
    },
    domain::{
        drive::DriveProviderKind, import::LibraryFile, library::LibraryFileRole, media::MediaType,
        share::FileHash,
    },
    error::{AppError, AppResult},
    infrastructure::repo::{
        file_index::SeaOrmFileIndexRepository, import_record::SeaOrmImportRecordRepository,
        media_library::SeaOrmMediaLibraryRepository,
    },
    interface::http::console::{ConsoleContext, new_router},
    migration::{Migrator, MigratorTrait},
};

#[derive(Clone, Default)]
struct FakeGateway {
    trashed: Arc<Mutex<Vec<Vec<String>>>>,
    dirs: Arc<Mutex<HashMap<String, Vec<LibraryFile>>>>,
}

#[async_trait::async_trait]
impl LibraryGateway for FakeGateway {
    async fn list_library_files(&self, dir_id: &str) -> AppResult<Vec<LibraryFile>> {
        Ok(self
            .dirs
            .lock()
            .unwrap()
            .get(dir_id)
            .cloned()
            .unwrap_or_default())
    }
    async fn get_library_dir_id_by_path(&self, _path: &str) -> AppResult<Option<String>> {
        Ok(None)
    }
    async fn ensure_dir(&self, _path: &str) -> AppResult<String> {
        unimplemented!()
    }
    async fn trash_library_files(&self, file_ids: &[String]) -> AppResult<()> {
        self.trashed.lock().unwrap().push(file_ids.to_vec());
        Ok(())
    }
    async fn upload(
        &self,
        _p: &str,
        _n: &str,
        _h: &FileHash,
        _s: u64,
    ) -> AppResult<Option<String>> {
        unimplemented!()
    }
    async fn download_library_file(&self, _file_id: &str, _local_path: &str) -> AppResult<()> {
        Ok(())
    }
}

#[derive(Clone, Default)]
struct FakeDriveRegistry {
    drives: Arc<Mutex<Vec<RegisteredDrive>>>,
}

impl DriveRegistry for FakeDriveRegistry {
    fn list_enabled_drives(&self) -> Vec<RegisteredDrive> {
        self.drives.lock().unwrap().clone()
    }

    fn get_drive(&self, drive_id: &str) -> Option<RegisteredDrive> {
        self.drives
            .lock()
            .unwrap()
            .iter()
            .find(|d| d.drive_id == drive_id)
            .cloned()
    }
}

#[derive(Clone, Default)]
struct FakeFileStore {
    removed_files: Arc<Mutex<Vec<String>>>,
}

#[async_trait::async_trait]
impl FileStore for FakeFileStore {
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
    async fn remove_file(&self, path: &str) -> AppResult<()> {
        self.removed_files.lock().unwrap().push(path.to_owned());
        Ok(())
    }
    async fn remove_dir_all(&self, _path: &str) -> AppResult<()> {
        Ok(())
    }
    async fn remove_file_if_exists(&self, path: &str) -> AppResult<()> {
        self.removed_files.lock().unwrap().push(path.to_owned());
        Ok(())
    }
    async fn remove_dir_all_if_exists(&self, _path: &str) -> AppResult<()> {
        Ok(())
    }
}

#[derive(Clone, Default)]
struct NoopUrlCache;

#[async_trait::async_trait]
impl DownloadUrlCache for NoopUrlCache {
    async fn get_download_url(&self, _key: &str) -> AppResult<Option<String>> {
        Ok(None)
    }
    async fn set_download_url(&self, _key: &str, _url: &str, _ttl: Duration) -> AppResult<()> {
        Ok(())
    }
}

#[derive(Clone)]
struct FakeDownloadUrlSource {
    responses: Arc<Mutex<HashMap<String, AppResult<String>>>>,
    seen_uas: Arc<Mutex<Vec<Option<String>>>>,
}

impl Default for FakeDownloadUrlSource {
    fn default() -> Self {
        Self {
            responses: Arc::new(Mutex::new(HashMap::new())),
            seen_uas: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

#[async_trait::async_trait]
impl DownloadUrlSource for FakeDownloadUrlSource {
    async fn get_download_url(&self, request: &DownloadUrlRequest) -> AppResult<String> {
        self.seen_uas
            .lock()
            .unwrap()
            .push(request.user_agent.clone());
        match self.responses.lock().unwrap().get(&request.remote_file_id) {
            Some(res) => res.clone(),
            None => Err(AppError::NotFound(format!(
                "missing remote {}",
                request.remote_file_id
            ))),
        }
    }
}

async fn fresh_db() -> sea_orm::DatabaseConnection {
    let mut options = sea_orm::ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false);
    let db = sea_orm::Database::connect(options).await.unwrap();
    Migrator::up(&db, None).await.unwrap();
    db
}

struct TestEnv {
    router: Router,
    repo: MediaLibraryRepo,
    main_gateway: FakeGateway,
    backup_gateway: FakeGateway,
    file_store: FakeFileStore,
    url_source: FakeDownloadUrlSource,
}

async fn setup_workbench() -> TestEnv {
    let db = fresh_db().await;
    let import_repo = SeaOrmImportRecordRepository::new(db.clone());
    let file_service = FileIndexService::new(SeaOrmFileIndexRepository::new(db.clone()));
    let repo: MediaLibraryRepo = Arc::new(SeaOrmMediaLibraryRepository::new(db));

    let main_gateway = FakeGateway::default();
    let backup_gateway = FakeGateway::default();
    let drives_vec = vec![
        RegisteredDrive {
            drive_id: "pan123-main".into(),
            name: "主盘".into(),
            provider: DriveProviderKind::Pan123,
            priority: 100,
            remote_path: "/Media".into(),
            capabilities: DriveProviderKind::Pan123.capabilities(),
            gateway: Arc::new(main_gateway.clone()),
        },
        RegisteredDrive {
            drive_id: "pan115-backup".into(),
            name: "115备份".into(),
            provider: DriveProviderKind::Pan115,
            priority: 50,
            remote_path: "/Media".into(),
            capabilities: DriveProviderKind::Pan115.capabilities(),
            gateway: Arc::new(backup_gateway.clone()),
        },
    ];
    let registry: DriveRegistryHandle = Arc::new(FakeDriveRegistry {
        drives: Arc::new(Mutex::new(drives_vec)),
    });
    let file_store = FakeFileStore::default();
    let delete_svc = DeleteMediaService::new(
        repo.clone(),
        registry.clone(),
        LibraryLockCoordinator::new(),
        Arc::new(file_store.clone()),
        "/local".to_owned(),
        Arc::new(NoopLibraryUpdateNotifier),
    );
    let url_source = FakeDownloadUrlSource::default();
    let download_url_svc = Arc::new(ResolveDownloadUrlService::new_with_library(
        NoopUrlCache,
        url_source.clone(),
        repo.clone(),
        registry.clone(),
    ));

    let router = new_router(ConsoleContext::new_with_library_workbench(
        import_repo,
        file_service,
        repo.clone(),
        registry,
        delete_svc,
        Some(download_url_svc),
    ));

    TestEnv {
        router,
        repo,
        main_gateway,
        backup_gateway,
        file_store,
        url_source,
    }
}

async fn seed_movie_and_tv(env: &TestEnv) -> (i64, i64, i64, i64, i64) {
    // 1. Movie on pan123-main + shadowed duplicate on pan115-backup
    let movie_res = env
        .repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: MediaItemUpsert {
                media_type: MediaType::Movie,
                tmdb_id: 27205,
                title: "盗梦空间".into(),
                original_title: Some("Inception".into()),
                year: Some("2010".into()),
                category: Some("电影".into()),
                subcategory: Some("科幻".into()),
                library_dir_rel_path: "电影/科幻/盗梦空间 (2010) {tmdb-27205}".into(),
            },
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: "pan123-main".into(),
                remote_file_id: "m-main-1".into(),
                parent_remote_file_id: Some("m-dir".into()),
                file_name: "Inception.2010.2160p.mkv".into(),
                remote_path:
                    "/Media/电影/科幻/盗梦空间 (2010) {tmdb-27205}/Inception.2010.2160p.mkv".into(),
                is_dir: false,
                size: 10_000_000_000,
                hash: None,
                provider_meta_json: None,
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path: "电影/科幻/盗梦空间 (2010) {tmdb-27205}/Inception.2010.2160p.mkv"
                    .into(),
                file_name: "Inception.2010.2160p.mkv".into(),
                extension: "mkv".into(),
                resolution: Some("4K".into()),
                quality: Some("WEB-DL".into()),
                video_codec: Some("HEVC".into()),
                audio_codec: Some("Atmos".into()),
                hdr: Some("Dolby Vision".into()),
                release_group: Some("GROUP".into()),
            },
        })
        .await
        .unwrap();

    // Shadowed duplicate for Movie on pan115-backup
    env.repo
        .reconcile_drive_inventory(
            "pan115-backup",
            &[DriveFileUpsert {
                drive_id: "pan115-backup".into(),
                remote_file_id: "m-bak-shadow".into(),
                parent_remote_file_id: Some("m-bak-dir".into()),
                file_name: "Inception.2010.1080p.mkv".into(),
                remote_path:
                    "/Media/电影/科幻/盗梦空间 (2010) {tmdb-27205}/Inception.2010.1080p.mkv".into(),
                is_dir: false,
                size: 4_000_000_000,
                hash: None,
                provider_meta_json: None,
            }],
            2,
        )
        .await
        .unwrap();
    let unbound = env.repo.list_unbound_active_drive_files().await.unwrap();
    let shadowed_df_id = unbound
        .iter()
        .find(|d| d.remote_file_id == "m-bak-shadow")
        .unwrap()
        .id;
    env.repo
        .sync_drive_file_anomaly_links(
            &[ShadowedDriveFileLink {
                drive_file_id: shadowed_df_id,
                shadowed_by_library_file_id: movie_res.record.library_file.id,
                media_item_id: movie_res.record.media_item.id,
            }],
            &[],
        )
        .await
        .unwrap();

    // 2. TV show with S01E01 and S02E01
    let ep1_res = env
        .repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: MediaItemUpsert {
                media_type: MediaType::Tv,
                tmdb_id: 1396,
                title: "绝命毒师".into(),
                original_title: Some("Breaking Bad".into()),
                year: Some("2008".into()),
                category: Some("剧集".into()),
                subcategory: Some("美剧".into()),
                library_dir_rel_path: "剧集/美剧/绝命毒师 (2008) {tmdb-1396}".into(),
            },
            episode: Some(EpisodeSlotInput {
                season_number: 1,
                episode_number: 1,
                second_episode_number: None,
                season_rel_path: "剧集/美剧/绝命毒师 (2008) {tmdb-1396}/Season 01".into(),
            }),
            drive_file: DriveFileUpsert {
                drive_id: "pan123-main".into(),
                remote_file_id: "tv-s1e1".into(),
                parent_remote_file_id: Some("tv-s1-dir".into()),
                file_name: "Breaking.Bad.S01E01.1080p.mkv".into(),
                remote_path: "/Media/剧集/美剧/绝命毒师 (2008) {tmdb-1396}/Season 01/Breaking.Bad.S01E01.1080p.mkv".into(),
                is_dir: false,
                size: 2_000_000_000,
                hash: None,
                provider_meta_json: None,
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path: "剧集/美剧/绝命毒师 (2008) {tmdb-1396}/Season 01/Breaking.Bad.S01E01.1080p.mkv".into(),
                file_name: "Breaking.Bad.S01E01.1080p.mkv".into(),
                extension: "mkv".into(),
                resolution: Some("1080p".into()),
                quality: Some("BluRay".into()),
                video_codec: Some("x264".into()),
                audio_codec: None,
                hdr: None,
                release_group: None,
            },
        })
        .await
        .unwrap();

    env.repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: MediaItemUpsert {
                media_type: MediaType::Tv,
                tmdb_id: 1396,
                title: "绝命毒师".into(),
                original_title: Some("Breaking Bad".into()),
                year: Some("2008".into()),
                category: Some("剧集".into()),
                subcategory: Some("美剧".into()),
                library_dir_rel_path: "剧集/美剧/绝命毒师 (2008) {tmdb-1396}".into(),
            },
            episode: Some(EpisodeSlotInput {
                season_number: 2,
                episode_number: 1,
                second_episode_number: None,
                season_rel_path: "剧集/美剧/绝命毒师 (2008) {tmdb-1396}/Season 02".into(),
            }),
            drive_file: DriveFileUpsert {
                drive_id: "pan115-backup".into(),
                remote_file_id: "tv-s2e1".into(),
                parent_remote_file_id: Some("tv-s2-dir".into()),
                file_name: "Breaking.Bad.S02E01.1080p.mkv".into(),
                remote_path: "/Media/剧集/美剧/绝命毒师 (2008) {tmdb-1396}/Season 02/Breaking.Bad.S02E01.1080p.mkv".into(),
                is_dir: false,
                size: 2_200_000_000,
                hash: None,
                provider_meta_json: None,
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path: "剧集/美剧/绝命毒师 (2008) {tmdb-1396}/Season 02/Breaking.Bad.S02E01.1080p.mkv".into(),
                file_name: "Breaking.Bad.S02E01.1080p.mkv".into(),
                extension: "mkv".into(),
                resolution: Some("1080p".into()),
                quality: Some("BluRay".into()),
                video_codec: Some("x264".into()),
                audio_codec: None,
                hdr: None,
                release_group: None,
            },
        })
        .await
        .unwrap();

    // 3. Orphaned file inside TV media dir (missing episode number / unmatched)
    env.repo
        .reconcile_drive_inventory(
            "pan123-main",
            &[
                DriveFileUpsert {
                    drive_id: "pan123-main".into(),
                    remote_file_id: "m-main-1".into(),
                    parent_remote_file_id: Some("m-dir".into()),
                    file_name: "Inception.2010.2160p.mkv".into(),
                    remote_path: "/Media/电影/科幻/盗梦空间 (2010) {tmdb-27205}/Inception.2010.2160p.mkv".into(),
                    is_dir: false,
                    size: 10_000_000_000,
                    hash: None,
                    provider_meta_json: None,
                },
                DriveFileUpsert {
                    drive_id: "pan123-main".into(),
                    remote_file_id: "tv-s1e1".into(),
                    parent_remote_file_id: Some("tv-s1-dir".into()),
                    file_name: "Breaking.Bad.S01E01.1080p.mkv".into(),
                    remote_path: "/Media/剧集/美剧/绝命毒师 (2008) {tmdb-1396}/Season 01/Breaking.Bad.S01E01.1080p.mkv".into(),
                    is_dir: false,
                    size: 2_000_000_000,
                    hash: None,
                    provider_meta_json: None,
                },
                DriveFileUpsert {
                    drive_id: "pan123-main".into(),
                    remote_file_id: "tv-orphan-1".into(),
                    parent_remote_file_id: Some("tv-dir".into()),
                    file_name: "Special.Featurette.mkv".into(),
                    remote_path: "/Media/剧集/美剧/绝命毒师 (2008) {tmdb-1396}/Special.Featurette.mkv".into(),
                    is_dir: false,
                    size: 150_000_000,
                    hash: None,
                    provider_meta_json: None,
                },
            ],
            3,
        )
        .await
        .unwrap();
    let unbound_main = env.repo.list_unbound_active_drive_files().await.unwrap();
    let orphan_df_id = unbound_main
        .iter()
        .find(|d| d.remote_file_id == "tv-orphan-1")
        .unwrap()
        .id;
    env.repo
        .mark_drive_file_orphaned(orphan_df_id, "missing episode number in tv directory")
        .await
        .unwrap();

    (
        movie_res.record.media_item.id,
        movie_res.record.library_file.id,
        ep1_res.record.media_item.id,
        shadowed_df_id,
        orphan_df_id,
    )
}

fn req(method: &str, uri: &str) -> axum::http::Request<axum::body::Body> {
    axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .body(axum::body::Body::empty())
        .unwrap()
}

fn json_req(method: &str, uri: &str, body: Value) -> axum::http::Request<axum::body::Body> {
    axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(axum::body::Body::from(body.to_string()))
        .unwrap()
}

async fn json_body(response: axum::http::Response<axum::body::Body>) -> Value {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn catalog_list_supports_filters_sorting_pagination_and_rejects_bad_params() {
    let env = setup_workbench().await;
    let (_movie_id, _movie_lf_id, _tv_id, _, _) = seed_movie_and_tv(&env).await;

    let resp = env
        .router
        .clone()
        .oneshot(req(
            "GET",
            "/api/library/items?sort=size_desc&page=1&page_size=10",
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["total"], 2);
    assert_eq!(body["summary"]["movie_count"], 1);
    assert_eq!(body["summary"]["tv_count"], 1);
    assert_eq!(body["summary"]["shadowed_file_count"], 1);
    assert_eq!(body["summary"]["orphaned_file_count"], 1);
    assert_eq!(body["items"][0]["tmdb_id"], 27205);
    assert_eq!(body["items"][0]["shadowed_count"], 1);
    assert_eq!(body["items"][1]["tmdb_id"], 1396);
    assert_eq!(body["items"][1]["orphaned_count"], 1);

    // Filter by anomaly=orphaned & sort=files_desc
    let resp_orphan = env
        .router
        .clone()
        .oneshot(req(
            "GET",
            "/api/library/items?anomaly=orphaned&sort=files_desc",
        ))
        .await
        .unwrap();
    assert_eq!(resp_orphan.status(), StatusCode::OK);
    let orphan_body = json_body(resp_orphan).await;
    assert_eq!(orphan_body["total"], 1);
    assert_eq!(orphan_body["items"][0]["tmdb_id"], 1396);

    // Filter by q=27205, anomaly=any, sort=title_asc / year_desc
    let resp_q = env
        .router
        .clone()
        .oneshot(req(
            "GET",
            "/api/library/items?q=27205&anomaly=any&sort=year_desc&media_type=movie",
        ))
        .await
        .unwrap();
    assert_eq!(resp_q.status(), StatusCode::OK);
    let q_body = json_body(resp_q).await;
    assert_eq!(q_body["total"], 1);
    assert_eq!(q_body["items"][0]["title"], "盗梦空间");

    // Invalid query parameters return 400
    for bad in [
        "/api/library/items?media_type=anime",
        "/api/library/items?anomaly=bogus",
        "/api/library/items?sort=random",
    ] {
        let resp_bad = env.router.clone().oneshot(req("GET", bad)).await.unwrap();
        assert_eq!(resp_bad.status(), StatusCode::BAD_REQUEST, "{bad}");
    }
}

#[tokio::test]
async fn item_detail_and_granular_season_episode_deletes_work() {
    let env = setup_workbench().await;
    let (movie_id, _movie_lf_id, tv_id, _, _) = seed_movie_and_tv(&env).await;

    // 1. Fetch movie detail -> includes playback URL, drive path, shadowed duplicate
    let resp = env
        .router
        .clone()
        .oneshot(req("GET", &format!("/api/library/items/{movie_id}")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let movie_detail = json_body(resp).await;
    assert_eq!(movie_detail["movie_files"].as_array().unwrap().len(), 1);
    assert_eq!(
        movie_detail["movie_files"][0]["shadowed_files"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(
        movie_detail["movie_files"][0]["playback_url"]
            .as_str()
            .unwrap()
            .contains("media_file_id=")
    );

    // 2. Delete S01E01 of TV -> S01 pruned, S02 remains
    let del_ep = env
        .router
        .clone()
        .oneshot(req(
            "DELETE",
            &format!("/api/library/items/{tv_id}/seasons/1/episodes/1"),
        ))
        .await
        .unwrap();
    assert_eq!(del_ep.status(), StatusCode::NO_CONTENT);

    let tv_after_ep = json_body(
        env.router
            .clone()
            .oneshot(req("GET", &format!("/api/library/items/{tv_id}")))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(tv_after_ep["seasons"].as_array().unwrap().len(), 1);
    assert_eq!(tv_after_ep["seasons"][0]["season_number"], 2);

    // 3. Delete Season 2 -> whole TV item pruned -> subsequent GET returns 404
    let del_season = env
        .router
        .clone()
        .oneshot(req(
            "DELETE",
            &format!("/api/library/items/{tv_id}/seasons/2"),
        ))
        .await
        .unwrap();
    assert_eq!(del_season.status(), StatusCode::NO_CONTENT);

    let tv_gone = env
        .router
        .clone()
        .oneshot(req("GET", &format!("/api/library/items/{tv_id}")))
        .await
        .unwrap();
    assert_eq!(tv_gone.status(), StatusCode::NOT_FOUND);

    // 4. Whole movie delete
    let del_movie = env
        .router
        .clone()
        .oneshot(req("DELETE", &format!("/api/library/items/{movie_id}")))
        .await
        .unwrap();
    assert_eq!(del_movie.status(), StatusCode::NO_CONTENT);
    assert!(!env.main_gateway.trashed.lock().unwrap().is_empty());
    assert!(!env.backup_gateway.trashed.lock().unwrap().is_empty());
    assert!(!env.file_store.removed_files.lock().unwrap().is_empty());
}

#[tokio::test]
async fn anomalies_governance_and_playback_probe_enforce_guards_and_redact_urls() {
    let env = setup_workbench().await;
    let (_movie_id, movie_lf_id, _tv_id, shadowed_df_id, orphan_df_id) =
        seed_movie_and_tv(&env).await;

    // 1. List global anomalies
    let anomalies = json_body(
        env.router
            .clone()
            .oneshot(req("GET", "/api/library/anomalies"))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(anomalies["shadowed_files"].as_array().unwrap().len(), 1);
    assert_eq!(anomalies["orphaned_files"].as_array().unwrap().len(), 1);

    // 2. Guard: deleting an actively bound drive_file as shadowed must fail with 400
    let bound_df_id = env
        .repo
        .get_library_file_with_drive_file(movie_lf_id)
        .await
        .unwrap()
        .unwrap()
        .drive_file
        .id;
    let resp_bound = env
        .router
        .clone()
        .oneshot(req(
            "DELETE",
            &format!("/api/library/anomalies/shadowed/{bound_df_id}"),
        ))
        .await
        .unwrap();
    assert_eq!(resp_bound.status(), StatusCode::BAD_REQUEST);

    // 3. Delete shadowed duplicate succeeds (204)
    let resp_shadowed = env
        .router
        .clone()
        .oneshot(req(
            "DELETE",
            &format!("/api/library/anomalies/shadowed/{shadowed_df_id}"),
        ))
        .await
        .unwrap();
    assert_eq!(resp_shadowed.status(), StatusCode::NO_CONTENT);

    // 4. Cleanup orphaned file db_only=true succeeds without remote trash
    let trashed_before = env.main_gateway.trashed.lock().unwrap().len();
    let resp_orphan = env
        .router
        .clone()
        .oneshot(json_req(
            "POST",
            &format!("/api/library/anomalies/orphans/{orphan_df_id}/cleanup"),
            serde_json::json!({ "db_only": true }),
        ))
        .await
        .unwrap();
    assert_eq!(resp_orphan.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        env.main_gateway.trashed.lock().unwrap().len(),
        trashed_before
    );

    // 5. Playback 302 probe redacts query secrets and maps upstream errors
    env.url_source.responses.lock().unwrap().insert(
        "m-main-1".into(),
        Ok("https://cdn.example.com/stream.mkv?auth_key=supersecret&uid=42".into()),
    );
    let probe_ok = env
        .router
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri(format!("/api/library/files/{movie_lf_id}/probe"))
                .header("user-agent", "Infuse/7.0")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(probe_ok.status(), StatusCode::OK);
    let probe_body = json_body(probe_ok).await;
    assert_eq!(probe_body["ok"], true);
    assert_eq!(probe_body["http_status"], 302);
    let redacted = probe_body["redacted_url"].as_str().unwrap();
    assert!(!redacted.contains("supersecret"), "{redacted}");
    assert!(redacted.contains("auth_key=***"), "{redacted}");
    // pan123 does not scope URLs by UA; verify pan115 forwards custom UA header
    assert_eq!(
        env.url_source.seen_uas.lock().unwrap().last().unwrap(),
        &None
    );

    let tv_rows = env.repo.list_all_library_files().await.unwrap();
    let pan115_lf_id = tv_rows
        .iter()
        .find(|r| r.drive_file.drive_id == "pan115-backup")
        .unwrap()
        .library_file
        .id;
    env.url_source.responses.lock().unwrap().insert(
        "tv-s2e1".into(),
        Ok("https://cdn115.example.com/s02e01.mkv?t=token115".into()),
    );
    let probe_115 = env
        .router
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri(format!("/api/library/files/{pan115_lf_id}/probe"))
                .header("user-agent", "Infuse/7.0")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(probe_115.status(), StatusCode::OK);
    let probe_115_body = json_body(probe_115).await;
    assert_eq!(probe_115_body["ok"], true);
    assert_eq!(
        probe_115_body["redacted_url"],
        "https://cdn115.example.com/s02e01.mkv?t=***"
    );
    assert_eq!(
        env.url_source.seen_uas.lock().unwrap().last().unwrap(),
        &Some("Infuse/7.0".to_owned())
    );

    // Missing library_file returns 404
    let probe_missing = env
        .router
        .clone()
        .oneshot(req("POST", "/api/library/files/999999/probe"))
        .await
        .unwrap();
    assert_eq!(probe_missing.status(), StatusCode::NOT_FOUND);
}
