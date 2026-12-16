use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use super::*;

#[derive(Clone, Default)]
struct FakeCache {
    stored: Arc<Mutex<HashMap<String, String>>>,
    ttls: Arc<Mutex<Vec<(String, Duration)>>>,
}

impl FakeCache {
    fn with_download_url(drive_id: &str, file_id: &str, url: &str) -> Self {
        let cache = Self::default();
        cache.stored.lock().unwrap().insert(
            build_download_url_cache_key(drive_id, file_id, None),
            url.to_owned(),
        );
        cache
    }
}

#[async_trait::async_trait]
impl DownloadUrlCache for FakeCache {
    async fn get_download_url(&self, key: &str) -> AppResult<Option<String>> {
        Ok(self.stored.lock().unwrap().get(key).cloned())
    }

    async fn set_download_url(&self, key: &str, url: &str, ttl: Duration) -> AppResult<()> {
        self.stored
            .lock()
            .unwrap()
            .insert(key.to_owned(), url.to_owned());
        self.ttls.lock().unwrap().push((key.to_owned(), ttl));
        Ok(())
    }
}

type DriveResultMap = Arc<Mutex<HashMap<(String, String), Result<String, &'static str>>>>;

#[derive(Clone)]
struct FakeSource {
    results: DriveResultMap,
    calls: Arc<AtomicUsize>,
    requests: Arc<Mutex<Vec<DownloadUrlRequest>>>,
    delay: Duration,
}

impl FakeSource {
    fn new(default_result: Result<String, &'static str>) -> Self {
        Self {
            results: Arc::new(Mutex::new(HashMap::from([(
                ("pan123-main".to_owned(), "1".to_owned()),
                default_result,
            )]))),
            calls: Arc::new(AtomicUsize::new(0)),
            requests: Arc::new(Mutex::new(Vec::new())),
            delay: Duration::ZERO,
        }
    }

    fn with_results(
        results: impl IntoIterator<Item = ((String, String), Result<String, &'static str>)>,
    ) -> Self {
        Self {
            results: Arc::new(Mutex::new(results.into_iter().collect())),
            calls: Arc::new(AtomicUsize::new(0)),
            requests: Arc::new(Mutex::new(Vec::new())),
            delay: Duration::ZERO,
        }
    }

    fn with_delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl DownloadUrlSource for FakeSource {
    async fn get_download_url(&self, request: &DownloadUrlRequest) -> AppResult<String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.requests.lock().unwrap().push(request.clone());
        if !self.delay.is_zero() {
            tokio::time::sleep(self.delay).await;
        }

        let result = self
            .results
            .lock()
            .unwrap()
            .get(&(request.drive_id.clone(), request.remote_file_id.clone()))
            .cloned()
            .unwrap_or(Err("not_found"));

        match result {
            Ok(url) => Ok(url),
            Err("not_found") => Err(AppError::NotFound("missing".to_string())),
            Err("unauthorized") => Err(AppError::Unauthorized("unauthorized".to_string())),
            Err(kind) => Err(AppError::ExternalService(kind.to_string(), false)),
        }
    }
}

#[tokio::test]
async fn resolve_returns_cached_url() {
    let cache = FakeCache::with_download_url("pan123-main", "1", "https://cached");
    let source = FakeSource::new(Ok("https://remote".to_string()));
    let service = ResolveDownloadUrlService::new(cache, source.clone());

    let result = service.resolve("pan123-main", "1", None).await.unwrap();
    assert_eq!(result, "https://cached");
    assert_eq!(source.calls(), 0);
}

#[tokio::test]
async fn resolve_isolates_cache_by_drive_id_and_user_agent() {
    let source = FakeSource::with_results([
        (
            ("drive-a".to_owned(), "42".to_owned()),
            Ok("https://a/42".to_owned()),
        ),
        (
            ("drive-b".to_owned(), "42".to_owned()),
            Ok("https://b/42".to_owned()),
        ),
    ]);
    let service = ResolveDownloadUrlService::new(FakeCache::default(), source.clone());

    assert_eq!(
        service.resolve("drive-a", "42", None).await.unwrap(),
        "https://a/42"
    );
    assert_eq!(
        service.resolve("drive-b", "42", None).await.unwrap(),
        "https://b/42"
    );
    // Different UA misses cache and forwards UA to source
    assert_eq!(
        service
            .resolve("drive-a", "42", Some("CustomPlayer/1.0"))
            .await
            .unwrap(),
        "https://a/42"
    );
    // Same UA hits cache
    assert_eq!(
        service
            .resolve("drive-a", "42", Some("CustomPlayer/1.0"))
            .await
            .unwrap(),
        "https://a/42"
    );
    assert_eq!(source.calls(), 3);
    assert_eq!(
        source.requests.lock().unwrap()[2].user_agent.as_deref(),
        Some("CustomPlayer/1.0")
    );
}

#[tokio::test]
async fn resolve_maps_not_found_unauthorized_and_errors() {
    let service =
        ResolveDownloadUrlService::new(FakeCache::default(), FakeSource::new(Err("not_found")));
    assert!(matches!(
        service.resolve("pan123-main", "1", None).await.unwrap_err(),
        AppError::NotFound(_)
    ));

    let service =
        ResolveDownloadUrlService::new(FakeCache::default(), FakeSource::new(Err("unauthorized")));
    assert!(matches!(
        service.resolve("pan123-main", "1", None).await.unwrap_err(),
        AppError::Unauthorized(_)
    ));

    let service =
        ResolveDownloadUrlService::new(FakeCache::default(), FakeSource::new(Err("boom")));
    assert!(matches!(
        service.resolve("pan123-main", "1", None).await.unwrap_err(),
        AppError::ExternalService(_, _)
    ));

    let service =
        ResolveDownloadUrlService::new(FakeCache::default(), FakeSource::new(Ok(String::new())));
    assert!(matches!(
        service.resolve("pan123-main", "1", None).await.unwrap_err(),
        AppError::ExternalService(_, false)
    ));
}

#[tokio::test]
async fn resolve_coalesces_concurrent_cache_misses_for_same_file_id() {
    let source =
        FakeSource::new(Ok("https://remote".to_string())).with_delay(Duration::from_millis(50));
    let service = Arc::new(ResolveDownloadUrlService::new(
        FakeCache::default(),
        source.clone(),
    ));

    let mut handles = Vec::new();
    for _ in 0..8 {
        let service = service.clone();
        handles.push(tokio::spawn(async move {
            service.resolve("pan123-main", "1", None).await
        }));
    }

    let mut urls = Vec::new();
    for handle in handles {
        match handle.await.unwrap() {
            Ok(url) => urls.push(url),
            Err(other) => panic!("expected ok, got {other:?}"),
        }
    }

    assert_eq!(urls, vec!["https://remote".to_string(); 8]);
    assert_eq!(source.calls(), 1);
}

#[tokio::test]
async fn resolve_does_not_coalesce_different_drives_or_file_ids() {
    let source = FakeSource::with_results([
        (
            ("pan123-main".to_owned(), "1".to_owned()),
            Ok("https://remote/1".to_string()),
        ),
        (
            ("pan123-main".to_owned(), "2".to_owned()),
            Ok("https://remote/2".to_string()),
        ),
        (
            ("pan123-backup".to_owned(), "1".to_owned()),
            Ok("https://remote/backup-1".to_string()),
        ),
    ])
    .with_delay(Duration::from_millis(20));
    let service = Arc::new(ResolveDownloadUrlService::new(
        FakeCache::default(),
        source.clone(),
    ));

    let first = {
        let service = service.clone();
        tokio::spawn(async move { service.resolve("pan123-main", "1", None).await })
    };
    let second = {
        let service = service.clone();
        tokio::spawn(async move { service.resolve("pan123-main", "2", None).await })
    };
    let third = {
        let service = service.clone();
        tokio::spawn(async move { service.resolve("pan123-backup", "1", None).await })
    };

    assert_eq!(first.await.unwrap().unwrap(), "https://remote/1");
    assert_eq!(second.await.unwrap().unwrap(), "https://remote/2");
    assert_eq!(third.await.unwrap().unwrap(), "https://remote/backup-1");
    assert_eq!(source.calls(), 3);
}

#[tokio::test]
async fn resolve_cleans_inflight_after_failure_and_allows_retry() {
    let source = FakeSource::new(Err("boom")).with_delay(Duration::from_millis(50));
    let service = Arc::new(ResolveDownloadUrlService::new(
        FakeCache::default(),
        source.clone(),
    ));

    let first = {
        let service = service.clone();
        tokio::spawn(async move { service.resolve("pan123-main", "1", None).await })
    };
    let second = {
        let service = service.clone();
        tokio::spawn(async move { service.resolve("pan123-main", "1", None).await })
    };

    assert!(matches!(
        first.await.unwrap().unwrap_err(),
        AppError::ExternalService(_, _)
    ));
    assert!(matches!(
        second.await.unwrap().unwrap_err(),
        AppError::ExternalService(_, _)
    ));
    assert_eq!(source.calls(), 1);

    let retry = service.resolve("pan123-main", "1", None).await.unwrap_err();
    assert!(matches!(retry, AppError::ExternalService(_, _)));
    assert_eq!(source.calls(), 2);
}

mod target_resolution_tests {
    use std::collections::HashSet;

    use chrono::Utc;

    use super::*;
    use crate::{
        application::ports::{
            CommitLibraryFileInput, CommitLibraryFileResult, DriveDirInput, DriveFileRecord,
            DriveFileSyncState, DriveFileUpsert, DriveRegistry, DriveRegistryHandle,
            LibraryFileRecord, LibraryFileWithDriveRecord, LibraryGateway, MediaItemRecord,
            MediaItemSummary, MediaItemTree, MediaLibraryRepo, MediaLibraryRepository,
            ReconcileInventoryResult, RegisteredDrive,
        },
        domain::{
            drive::DriveProviderKind, import::LibraryFile, library::LibraryFileRole,
            media::MediaType, share::FileHash,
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

    fn drive(id: &str, provider: DriveProviderKind, priority: i32) -> RegisteredDrive {
        RegisteredDrive {
            drive_id: id.to_owned(),
            name: id.to_owned(),
            provider,
            priority,
            remote_path: "/lib".to_owned(),
            capabilities: provider.capabilities(),
            gateway: Arc::new(NoopGateway),
        }
    }

    #[derive(Default)]
    struct FakeMediaLibraryRepo {
        library_files: Mutex<HashMap<i64, LibraryFileWithDriveRecord>>,
        drive_files: Mutex<Vec<DriveFileRecord>>,
        populated_drives: Mutex<HashSet<String>>,
    }

    #[async_trait::async_trait]
    impl MediaLibraryRepository for FakeMediaLibraryRepo {
        async fn get_library_file_with_drive_file(
            &self,
            library_file_id: i64,
        ) -> AppResult<Option<LibraryFileWithDriveRecord>> {
            Ok(self
                .library_files
                .lock()
                .unwrap()
                .get(&library_file_id)
                .cloned())
        }

        async fn find_drive_file_by_remote_id(
            &self,
            drive_id: &str,
            remote_file_id: &str,
        ) -> AppResult<Option<DriveFileRecord>> {
            Ok(self
                .drive_files
                .lock()
                .unwrap()
                .iter()
                .find(|df| df.drive_id == drive_id && df.remote_file_id == remote_file_id)
                .cloned())
        }

        async fn find_drive_files_by_remote_id(
            &self,
            remote_file_id: &str,
        ) -> AppResult<Vec<DriveFileRecord>> {
            Ok(self
                .drive_files
                .lock()
                .unwrap()
                .iter()
                .filter(|df| df.remote_file_id == remote_file_id)
                .cloned()
                .collect())
        }

        async fn has_any_drive_files(&self, drive_id: &str) -> AppResult<bool> {
            Ok(self.populated_drives.lock().unwrap().contains(drive_id))
        }

        async fn find_media_library_files(
            &self,
            _media_type: MediaType,
            _tmdb_id: u32,
            _season_number: Option<u32>,
            _episode_number: Option<u32>,
        ) -> AppResult<Vec<LibraryFileWithDriveRecord>> {
            Ok(Vec::new())
        }
        async fn commit_library_file_binding(
            &self,
            _input: &CommitLibraryFileInput,
        ) -> AppResult<CommitLibraryFileResult> {
            unimplemented!()
        }
        async fn rebind_library_file(
            &self,
            _library_file_id: i64,
            _new_drive_file_id: i64,
        ) -> AppResult<Option<DriveFileRecord>> {
            unimplemented!()
        }
        async fn mark_drive_file_orphaned(
            &self,
            _drive_file_id: i64,
            _reason: &str,
        ) -> AppResult<()> {
            unimplemented!()
        }
        async fn list_orphaned_drive_files(
            &self,
            _drive_id: Option<&str>,
        ) -> AppResult<Vec<DriveFileRecord>> {
            unimplemented!()
        }
        async fn delete_drive_file_by_id(&self, _drive_file_id: i64) -> AppResult<()> {
            unimplemented!()
        }
        async fn resolve_drive_dir_id(
            &self,
            _drive_id: &str,
            _remote_path: &str,
        ) -> AppResult<Option<String>> {
            unimplemented!()
        }
        async fn upsert_drive_dirs(
            &self,
            _drive_id: &str,
            _dirs: &[DriveDirInput],
        ) -> AppResult<Vec<DriveFileRecord>> {
            unimplemented!()
        }
        async fn invalidate_drive_dir_subtree(
            &self,
            _drive_id: &str,
            _remote_path: &str,
        ) -> AppResult<u64> {
            unimplemented!()
        }
        async fn upsert_drive_files(
            &self,
            _files: &[DriveFileUpsert],
        ) -> AppResult<Vec<DriveFileRecord>> {
            unimplemented!()
        }
        async fn reconcile_drive_inventory(
            &self,
            _drive_id: &str,
            _entries: &[DriveFileUpsert],
            _sync_generation: i64,
        ) -> AppResult<ReconcileInventoryResult> {
            unimplemented!()
        }
        async fn list_drive_files_by_drive(
            &self,
            _drive_id: &str,
        ) -> AppResult<Vec<DriveFileRecord>> {
            unimplemented!()
        }
        async fn list_all_library_files(&self) -> AppResult<Vec<LibraryFileWithDriveRecord>> {
            unimplemented!()
        }
        async fn delete_library_file(
            &self,
            _library_file_id: i64,
        ) -> AppResult<Option<DriveFileRecord>> {
            unimplemented!()
        }
        async fn prune_empty_media_nodes(&self) -> AppResult<u64> {
            unimplemented!()
        }
        async fn list_media_items(&self) -> AppResult<Vec<MediaItemSummary>> {
            unimplemented!()
        }
        async fn search_media_items(
            &self,
            _keyword: &str,
            _limit: u64,
        ) -> AppResult<Vec<MediaItemSummary>> {
            unimplemented!()
        }
        async fn get_media_item_tree(
            &self,
            _media_type: MediaType,
            _tmdb_id: u32,
        ) -> AppResult<Option<MediaItemTree>> {
            unimplemented!()
        }
        async fn get_media_item_tree_by_id(
            &self,
            _media_item_id: i64,
        ) -> AppResult<Option<MediaItemTree>> {
            unimplemented!()
        }
        async fn delete_media_item(&self, _media_item_id: i64) -> AppResult<Vec<DriveFileRecord>> {
            unimplemented!()
        }
    }

    fn sample_record(
        id: i64,
        drive_id: &str,
        remote_file_id: &str,
        sync_state: DriveFileSyncState,
        is_dir: bool,
    ) -> LibraryFileWithDriveRecord {
        let now = Utc::now();
        LibraryFileWithDriveRecord {
            media_item: MediaItemRecord {
                id: 1,
                media_type: MediaType::Movie,
                tmdb_id: 27205,
                title: "Inception".to_owned(),
                original_title: None,
                year: Some("2010".to_owned()),
                category: None,
                subcategory: None,
                library_dir_rel_path: "Inception".to_owned(),
                created_at: now,
                updated_at: now,
            },
            season_number: None,
            episode_number: None,
            library_file: LibraryFileRecord {
                id,
                media_item_id: 1,
                media_episode_id: None,
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path: "Inception/Inception.mkv".to_owned(),
                file_name: "Inception.mkv".to_owned(),
                extension: ".mkv".to_owned(),
                size: 1000,
                hash: None,
                resolution: None,
                quality: None,
                video_codec: None,
                audio_codec: None,
                hdr: None,
                release_group: None,
                active_drive_file_id: id,
                created_at: now,
                updated_at: now,
            },
            drive_file: DriveFileRecord {
                id,
                drive_id: drive_id.to_owned(),
                remote_file_id: remote_file_id.to_owned(),
                parent_remote_file_id: None,
                file_name: "Inception.mkv".to_owned(),
                remote_path: "/lib/Inception.mkv".to_owned(),
                is_dir,
                size: 1000,
                hash: None,
                provider_meta_json: None,
                sync_state,
                sync_generation: None,
                is_orphaned: false,
                orphaned_reason: None,
                created_at: now,
                updated_at: now,
            },
        }
    }

    #[tokio::test]
    async fn resolve_target_rejects_missing_missing_state_dir_and_disabled_drive() {
        let repo = Arc::new(FakeMediaLibraryRepo::default());
        repo.library_files.lock().unwrap().insert(
            10,
            sample_record(10, "pan123-main", "1", DriveFileSyncState::Missing, false),
        );
        repo.library_files.lock().unwrap().insert(
            11,
            sample_record(11, "pan123-main", "1", DriveFileSyncState::Active, true),
        );
        repo.library_files.lock().unwrap().insert(
            12,
            sample_record(
                12,
                "pan123-disabled",
                "1",
                DriveFileSyncState::Active,
                false,
            ),
        );
        repo.library_files.lock().unwrap().insert(
            13,
            sample_record(13, "pan123-removed", "1", DriveFileSyncState::Active, false),
        );

        let registry: DriveRegistryHandle = Arc::new(FakeDriveRegistry::new(vec![
            (drive("pan123-main", DriveProviderKind::Pan123, 10), true),
            (
                drive("pan123-disabled", DriveProviderKind::Pan123, 20),
                false,
            ),
        ]));
        let source = FakeSource::new(Ok("https://cdn.example/1".to_owned()));
        let service = ResolveDownloadUrlService::new_with_library(
            FakeCache::default(),
            source.clone(),
            repo as MediaLibraryRepo,
            registry,
        );

        assert!(matches!(
            service
                .resolve_target(
                    &StrmTarget::MediaFile {
                        library_file_id: 999
                    },
                    None
                )
                .await
                .unwrap_err(),
            AppError::NotFound(_)
        ));
        assert!(matches!(
            service
                .resolve_target(
                    &StrmTarget::MediaFile {
                        library_file_id: 10
                    },
                    None
                )
                .await
                .unwrap_err(),
            AppError::NotFound(_)
        ));
        assert!(matches!(
            service
                .resolve_target(
                    &StrmTarget::MediaFile {
                        library_file_id: 11
                    },
                    None
                )
                .await
                .unwrap_err(),
            AppError::NotFound(_)
        ));
        assert!(matches!(
            service
                .resolve_target(
                    &StrmTarget::MediaFile {
                        library_file_id: 12
                    },
                    None
                )
                .await
                .unwrap_err(),
            AppError::InvalidParameter(_)
        ));
        assert!(matches!(
            service
                .resolve_target(
                    &StrmTarget::MediaFile {
                        library_file_id: 13
                    },
                    None
                )
                .await
                .unwrap_err(),
            AppError::NotFound(_)
        ));
        assert_eq!(source.calls(), 0);
    }

    #[test]
    fn compute_download_url_cache_ttl_caps_by_t_and_skips_near_expiry() {
        let now = 1_700_000_000i64;
        assert_eq!(
            compute_download_url_cache_ttl("https://cdn.example/video.mkv", now),
            Some(Duration::from_secs(30 * 60))
        );
        assert_eq!(
            compute_download_url_cache_ttl(&format!("https://cdn.example/v?t={}", now + 3600), now),
            Some(Duration::from_secs(30 * 60))
        );
        assert_eq!(
            compute_download_url_cache_ttl(&format!("https://cdn.example/v?t={}", now + 1200), now),
            Some(Duration::from_secs(900))
        );
        assert_eq!(
            compute_download_url_cache_ttl(&format!("https://cdn.example/v?t={}", now + 300), now),
            None
        );
        assert_eq!(
            compute_download_url_cache_ttl(&format!("https://cdn.example/v?t={}", now + 100), now),
            None
        );
    }

    #[tokio::test]
    async fn resolve_uses_t_query_param_for_cache_ttl_and_skips_short_lived_urls() {
        let now = Utc::now().timestamp();
        let short_url = format!("https://cdn.example/short?t={}", now + 120);
        let medium_url = format!("https://cdn.example/medium?t={}", now + 1200);
        let cache = FakeCache::default();

        #[derive(Clone)]
        struct DynamicUrlSource {
            urls: HashMap<String, String>,
            calls: Arc<AtomicUsize>,
        }
        #[async_trait::async_trait]
        impl DownloadUrlSource for DynamicUrlSource {
            async fn get_download_url(&self, request: &DownloadUrlRequest) -> AppResult<String> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                Ok(self.urls[&request.remote_file_id].clone())
            }
        }

        let dyn_source = DynamicUrlSource {
            urls: HashMap::from([
                ("short".to_owned(), short_url.clone()),
                ("medium".to_owned(), medium_url.clone()),
            ]),
            calls: Arc::new(AtomicUsize::new(0)),
        };
        let service = ResolveDownloadUrlService::new(cache.clone(), dyn_source.clone());

        assert_eq!(
            service
                .resolve("pan115-main", "short", Some("Infuse"))
                .await
                .unwrap(),
            short_url
        );
        assert_eq!(
            service
                .resolve("pan115-main", "medium", Some("Infuse"))
                .await
                .unwrap(),
            medium_url
        );
        // Short URL was not cached -> hits source again
        assert_eq!(
            service
                .resolve("pan115-main", "short", Some("Infuse"))
                .await
                .unwrap(),
            short_url
        );
        // Medium URL was cached -> does not hit source again
        assert_eq!(
            service
                .resolve("pan115-main", "medium", Some("Infuse"))
                .await
                .unwrap(),
            medium_url
        );

        assert_eq!(dyn_source.calls.load(Ordering::SeqCst), 3);
        let ttls = cache.ttls.lock().unwrap();
        assert_eq!(ttls.len(), 1);
        assert!(ttls[0].1 <= Duration::from_secs(900));
        assert!(ttls[0].1 >= Duration::from_secs(895));
    }
}
