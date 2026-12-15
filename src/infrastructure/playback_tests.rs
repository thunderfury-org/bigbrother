use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use tokio::sync::Notify;

use crate::{
    application::{
        library_locks::LibraryLockCoordinator,
        ports::{
            CommitLibraryFileInput, DownloadUrlRequest, DownloadUrlSource, DriveFileUpsert,
            DriveRegistry, DriveRegistryHandle, LibraryFileMetadataInput, LibraryGateway,
            MediaDirectoryRecord, MediaItemUpsert, MediaLibraryRepo, RegisteredDrive,
        },
        resolve_download_url::ResolveDownloadUrlService,
    },
    domain::{
        drive::DriveProviderKind,
        import::LibraryFile,
        library::{LibraryFileRole, StrmTarget},
        media::MediaType,
        share::FileHash,
    },
    error::{AppError, AppResult},
    infrastructure::{
        cache::Cache, db::connect_in_memory_test_db,
        repo::media_library::SeaOrmMediaLibraryRepository,
    },
};

#[derive(Clone)]
struct NoopGateway;

#[async_trait::async_trait]
impl LibraryGateway for NoopGateway {
    async fn list_library_files(&self, _dir_id: &str) -> AppResult<Vec<LibraryFile>> {
        Ok(Vec::new())
    }
    async fn get_library_dir_id_by_path(&self, _path: &str) -> AppResult<Option<String>> {
        Ok(None)
    }
    async fn ensure_dir(&self, _path: &str) -> AppResult<String> {
        Ok("0".to_owned())
    }
    async fn list_library_dir_ids(&self, _dir_id: &str) -> AppResult<HashMap<String, String>> {
        Ok(HashMap::new())
    }
    async fn mkdir_library_dir(
        &self,
        _parent_dir_id: &str,
        _folder_name: &str,
    ) -> AppResult<String> {
        Ok("0".to_owned())
    }
    async fn trash_library_files(&self, _file_ids: &[String]) -> AppResult<()> {
        Ok(())
    }
    async fn upload(
        &self,
        _parent_dir_id: &str,
        _file_name: &str,
        _hash: &FileHash,
        _size: u64,
    ) -> AppResult<Option<String>> {
        Ok(None)
    }
    async fn download_library_file(&self, _file_id: &str, _local_path: &str) -> AppResult<()> {
        Ok(())
    }
    async fn search_media_dirs(&self, _keyword: &str) -> AppResult<Vec<MediaDirectoryRecord>> {
        Ok(Vec::new())
    }
}

struct FakeDriveRegistry {
    enabled: Vec<RegisteredDrive>,
    all: Vec<RegisteredDrive>,
}

impl FakeDriveRegistry {
    fn new(drives: Vec<(RegisteredDrive, bool)>) -> Self {
        let mut enabled = Vec::new();
        let mut all = Vec::new();
        for (drive, is_enabled) in drives {
            if is_enabled {
                enabled.push(drive.clone());
            }
            all.push(drive);
        }
        Self { enabled, all }
    }
}

impl DriveRegistry for FakeDriveRegistry {
    fn list_enabled_drives(&self) -> Vec<RegisteredDrive> {
        self.enabled.clone()
    }

    fn get_drive(&self, drive_id: &str) -> Option<RegisteredDrive> {
        self.all.iter().find(|d| d.drive_id == drive_id).cloned()
    }
}

fn registered_drive(drive_id: &str, provider: DriveProviderKind, priority: i32) -> RegisteredDrive {
    RegisteredDrive {
        drive_id: drive_id.to_owned(),
        name: drive_id.to_owned(),
        provider,
        priority,
        remote_path: "/lib".to_owned(),
        capabilities: provider.capabilities(),
        gateway: Arc::new(NoopGateway),
    }
}

type MockDownloadUrlResponses = HashMap<(String, String), AppResult<String>>;

#[derive(Clone, Default)]
struct RecordingSource {
    responses: Arc<Mutex<MockDownloadUrlResponses>>,
    requests: Arc<Mutex<Vec<DownloadUrlRequest>>>,
    calls: Arc<AtomicUsize>,
    delay: Duration,
    notify_on_call: Option<Arc<Notify>>,
}

impl RecordingSource {
    fn insert(&self, drive_id: &str, remote_file_id: &str, result: AppResult<String>) {
        self.responses
            .lock()
            .unwrap()
            .insert((drive_id.to_owned(), remote_file_id.to_owned()), result);
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn requests(&self) -> Vec<DownloadUrlRequest> {
        self.requests.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl DownloadUrlSource for RecordingSource {
    async fn get_download_url(&self, request: &DownloadUrlRequest) -> AppResult<String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.requests.lock().unwrap().push(request.clone());
        if let Some(notify) = &self.notify_on_call {
            notify.notify_waiters();
        }
        if !self.delay.is_zero() {
            tokio::time::sleep(self.delay).await;
        }
        self.responses
            .lock()
            .unwrap()
            .get(&(request.drive_id.clone(), request.remote_file_id.clone()))
            .cloned()
            .unwrap_or_else(|| Err(AppError::NotFound("missing remote file".to_owned())))
    }
}

async fn setup_repo() -> (MediaLibraryRepo, Cache) {
    let db = connect_in_memory_test_db().await;
    let repo: MediaLibraryRepo = Arc::new(SeaOrmMediaLibraryRepository::new(db.clone()));
    let cache = Cache::new(db);
    (repo, cache)
}

#[tokio::test]
async fn resolve_target_media_file_queries_sqlite_passes_provider_meta_and_scopes_pan115_by_ua() {
    let (repo, cache) = setup_repo().await;
    let committed = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: MediaItemUpsert {
                media_type: MediaType::Movie,
                tmdb_id: 27205,
                title: "Inception".to_owned(),
                original_title: None,
                year: Some("2010".to_owned()),
                category: Some("电影".to_owned()),
                subcategory: Some("欧美".to_owned()),
                library_dir_rel_path: "电影/欧美/Inception (2010) {tmdb-27205}".to_owned(),
            },
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: "pan115-main".to_owned(),
                remote_file_id: "fid_115".to_owned(),
                parent_remote_file_id: Some("cid_1".to_owned()),
                file_name: "Inception.mkv".to_owned(),
                remote_path: "/lib/Inception.mkv".to_owned(),
                is_dir: false,
                size: 12_000,
                hash: Some(FileHash::Sha1("a".repeat(40))),
                provider_meta_json: Some(r#"{"pickcode":"pc_999"}"#.to_owned()),
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path: "电影/欧美/Inception (2010) {tmdb-27205}/Inception.mkv"
                    .to_owned(),
                file_name: "Inception.mkv".to_owned(),
                extension: ".mkv".to_owned(),
                resolution: Some("2160p".to_owned()),
                quality: None,
                video_codec: None,
                audio_codec: None,
                hdr: None,
                release_group: None,
            },
        })
        .await
        .unwrap();

    let registry: DriveRegistryHandle = Arc::new(FakeDriveRegistry::new(vec![(
        registered_drive("pan115-main", DriveProviderKind::Pan115, 10),
        true,
    )]));
    let source = RecordingSource::default();
    source.insert(
        "pan115-main",
        "fid_115",
        Ok("https://cdn.115.example/video.mkv".to_owned()),
    );

    let service =
        ResolveDownloadUrlService::new_with_library(cache, source.clone(), repo, registry);
    let target = StrmTarget::MediaFile {
        library_file_id: committed.record.library_file.id,
    };

    // 1. First UA hits source and receives provider_meta_json + normalized UA
    let url1 = service
        .resolve_target(&target, Some("  Infuse/8.0  "))
        .await
        .unwrap();
    assert_eq!(url1, "https://cdn.115.example/video.mkv");
    assert_eq!(source.calls(), 1);
    let reqs = source.requests();
    assert_eq!(
        reqs[0].provider_meta_json.as_deref(),
        Some(r#"{"pickcode":"pc_999"}"#)
    );
    assert_eq!(reqs[0].user_agent.as_deref(), Some("Infuse/8.0"));

    // 2. Same UA hits SQLite cache without calling source
    let url2 = service
        .resolve_target(&target, Some("Infuse/8.0"))
        .await
        .unwrap();
    assert_eq!(url2, url1);
    assert_eq!(source.calls(), 1);

    // 3. Different UA misses cache for Pan115 and forwards new UA
    let url3 = service
        .resolve_target(&target, Some("VidHub/1.5"))
        .await
        .unwrap();
    assert_eq!(url3, url1);
    assert_eq!(source.calls(), 2);
    assert_eq!(
        source.requests()[1].user_agent.as_deref(),
        Some("VidHub/1.5")
    );
}

#[tokio::test]
async fn resolve_target_pan123_shares_sqlite_cache_and_singleflight_across_user_agents() {
    let (repo, cache) = setup_repo().await;
    let committed = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: MediaItemUpsert {
                media_type: MediaType::Movie,
                tmdb_id: 100,
                title: "Dune".to_owned(),
                original_title: None,
                year: Some("2021".to_owned()),
                category: Some("电影".to_owned()),
                subcategory: Some("欧美".to_owned()),
                library_dir_rel_path: "电影/欧美/Dune (2021) {tmdb-100}".to_owned(),
            },
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: "pan123-main".to_owned(),
                remote_file_id: "777".to_owned(),
                parent_remote_file_id: Some("1".to_owned()),
                file_name: "Dune.mkv".to_owned(),
                remote_path: "/lib/Dune.mkv".to_owned(),
                is_dir: false,
                size: 5_000,
                hash: None,
                provider_meta_json: None,
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path: "电影/欧美/Dune (2021) {tmdb-100}/Dune.mkv".to_owned(),
                file_name: "Dune.mkv".to_owned(),
                extension: ".mkv".to_owned(),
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

    let registry: DriveRegistryHandle = Arc::new(FakeDriveRegistry::new(vec![(
        registered_drive("pan123-main", DriveProviderKind::Pan123, 10),
        true,
    )]));
    let source = RecordingSource {
        delay: Duration::from_millis(40),
        ..Default::default()
    };
    source.insert(
        "pan123-main",
        "777",
        Ok("https://cdn.123.example/dune.mkv".to_owned()),
    );

    let service = Arc::new(ResolveDownloadUrlService::new_with_library(
        cache,
        source.clone(),
        repo,
        registry,
    ));
    let target = StrmTarget::MediaFile {
        library_file_id: committed.record.library_file.id,
    };

    // Concurrent calls with different UAs coalesce into one upstream call on Pan123
    let (r1, r2) = tokio::join!(
        service.resolve_target(&target, Some("Infuse/8.0")),
        service.resolve_target(&target, Some("VidHub/1.5")),
    );
    assert_eq!(r1.unwrap(), "https://cdn.123.example/dune.mkv");
    assert_eq!(r2.unwrap(), "https://cdn.123.example/dune.mkv");
    assert_eq!(source.calls(), 1);
    assert_eq!(source.requests()[0].user_agent, None);

    // Subsequent call with yet another UA hits shared SQLite cache
    let r3 = service
        .resolve_target(&target, Some("mpv/0.38"))
        .await
        .unwrap();
    assert_eq!(r3, "https://cdn.123.example/dune.mkv");
    assert_eq!(source.calls(), 1);
}

#[tokio::test]
async fn resolve_target_legacy_file_id_grace_fallback_and_populated_404() {
    let (repo, cache) = setup_repo().await;
    // Pan115 has higher priority (5), Pan123-a is 10, Pan123-b is 20
    let registry: DriveRegistryHandle = Arc::new(FakeDriveRegistry::new(vec![
        (
            registered_drive("pan115-top", DriveProviderKind::Pan115, 5),
            true,
        ),
        (
            registered_drive("pan123-a", DriveProviderKind::Pan123, 10),
            true,
        ),
        (
            registered_drive("pan123-b", DriveProviderKind::Pan123, 20),
            true,
        ),
    ]));
    let source = RecordingSource::default();
    source.insert(
        "pan123-a",
        "42",
        Ok("https://cdn.123.example/pre-sync-42.mkv".to_owned()),
    );
    source.insert(
        "pan123-b",
        "200",
        Ok("https://cdn.123.example/b-200.mkv".to_owned()),
    );

    let service =
        ResolveDownloadUrlService::new_with_library(cache, source.clone(), repo.clone(), registry);

    // Even if Pan115 has files, Pan123-a has no drive_file rows yet -> grace fallback to Pan123-a!
    repo.upsert_drive_files(&[DriveFileUpsert {
        drive_id: "pan115-top".to_owned(),
        remote_file_id: "300".to_owned(),
        parent_remote_file_id: Some("0".to_owned()),
        file_name: "on115.mkv".to_owned(),
        remote_path: "/lib/on115.mkv".to_owned(),
        is_dir: false,
        size: 100,
        hash: None,
        provider_meta_json: None,
    }])
    .await
    .unwrap();

    let grace_url = service
        .resolve_target(
            &StrmTarget::LegacyFile {
                file_id: "42".to_owned(),
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(grace_url, "https://cdn.123.example/pre-sync-42.mkv");
    assert_eq!(source.calls(), 1);

    // Populate Pan123 inventory for pan123-a and pan123-b
    repo.upsert_drive_files(&[
        DriveFileUpsert {
            drive_id: "pan123-a".to_owned(),
            remote_file_id: "100".to_owned(),
            parent_remote_file_id: Some("0".to_owned()),
            file_name: "a100.mkv".to_owned(),
            remote_path: "/lib/a100.mkv".to_owned(),
            is_dir: false,
            size: 100,
            hash: None,
            provider_meta_json: None,
        },
        DriveFileUpsert {
            drive_id: "pan123-b".to_owned(),
            remote_file_id: "200".to_owned(),
            parent_remote_file_id: Some("0".to_owned()),
            file_name: "b200.mkv".to_owned(),
            remote_path: "/lib/b200.mkv".to_owned(),
            is_dir: false,
            size: 200,
            hash: None,
            provider_meta_json: None,
        },
    ])
    .await
    .unwrap();

    // 1. Existing file on pan123-b resolves via pan123-b
    let b_url = service
        .resolve_target(
            &StrmTarget::LegacyFile {
                file_id: "200".to_owned(),
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(b_url, "https://cdn.123.example/b-200.mkv");
    assert_eq!(source.calls(), 2);

    // 2. File only present on pan115 ("300") is NOT treated as legacy Pan123 file -> 404 without calling source
    let err_115 = service
        .resolve_target(
            &StrmTarget::LegacyFile {
                file_id: "300".to_owned(),
            },
            None,
        )
        .await
        .unwrap_err();
    assert!(matches!(err_115, AppError::NotFound(_)));
    assert_eq!(source.calls(), 2);

    // 3. Absent file ("999") once Pan123 inventory is populated -> 404 without calling source
    let err_absent = service
        .resolve_target(
            &StrmTarget::LegacyFile {
                file_id: "999".to_owned(),
            },
            None,
        )
        .await
        .unwrap_err();
    assert!(matches!(err_absent, AppError::NotFound(_)));
    assert_eq!(source.calls(), 2);
}

#[tokio::test]
async fn resolve_target_never_acquires_library_write_locks() {
    let (repo, cache) = setup_repo().await;
    let committed = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: MediaItemUpsert {
                media_type: MediaType::Movie,
                tmdb_id: 555,
                title: "LockFree".to_owned(),
                original_title: None,
                year: Some("2024".to_owned()),
                category: Some("电影".to_owned()),
                subcategory: Some("欧美".to_owned()),
                library_dir_rel_path: "电影/欧美/LockFree (2024) {tmdb-555}".to_owned(),
            },
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: "pan123-main".to_owned(),
                remote_file_id: "555".to_owned(),
                parent_remote_file_id: Some("1".to_owned()),
                file_name: "LockFree.mkv".to_owned(),
                remote_path: "/lib/LockFree.mkv".to_owned(),
                is_dir: false,
                size: 1000,
                hash: None,
                provider_meta_json: None,
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path: "电影/欧美/LockFree (2024) {tmdb-555}/LockFree.mkv".to_owned(),
                file_name: "LockFree.mkv".to_owned(),
                extension: ".mkv".to_owned(),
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

    let registry: DriveRegistryHandle = Arc::new(FakeDriveRegistry::new(vec![(
        registered_drive("pan123-main", DriveProviderKind::Pan123, 10),
        true,
    )]));
    let source = RecordingSource::default();
    source.insert(
        "pan123-main",
        "555",
        Ok("https://cdn.123.example/555.mkv".to_owned()),
    );
    let service = ResolveDownloadUrlService::new_with_library(cache, source, repo, registry);

    // Hold exclusive Layer 1-3 locks across playback!
    let locks = LibraryLockCoordinator::new();
    let session = locks.session();
    let _sync_guard = session
        .acquire_drive_exclusive("pan123-main")
        .await
        .unwrap();
    let _media_guard = session.acquire_media(MediaType::Movie, 555).await.unwrap();
    let _dir_guard = session
        .acquire_drive_dir("pan123-main", "/lib")
        .await
        .unwrap();

    let url = tokio::time::timeout(
        Duration::from_millis(200),
        service.resolve_target(
            &StrmTarget::MediaFile {
                library_file_id: committed.record.library_file.id,
            },
            None,
        ),
    )
    .await
    .expect("playback must not block on LibraryLockCoordinator locks")
    .unwrap();
    assert_eq!(url, "https://cdn.123.example/555.mkv");
}
