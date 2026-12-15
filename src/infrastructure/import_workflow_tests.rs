use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use tokio::sync::Notify;

use crate::{
    application::{
        import::{ImportRouteContext, ImportedMedia, TransferWorkflow},
        import_local_store::ImportLocalStore,
        library_locks::LibraryLockCoordinator,
        ports::{
            CommitLibraryFileInput, DriveDirInput, DriveFileUpsert, DriveRegistry,
            EpisodeSlotInput, LibraryFileMetadataInput, LibraryGateway, MediaItemUpsert,
            MediaLibraryRepository, NoopLibraryUpdateNotifier, RegisteredDrive,
            ShareSaveFileRequest,
        },
    },
    domain::{
        drive::DriveProviderKind,
        import::{
            LibraryFile, MovieDetail, Season, TvDetail,
            inner::{Media, MediaFile},
        },
        library::LibraryFileRole,
        media::{MediaType, Metadata},
        share::{FileHash, RawFile},
    },
    error::{AppError, AppResult},
    infrastructure::{
        db::connect_in_memory_test_db, fs::tokio_file_store::TokioFileStore,
        repo::media_library::SeaOrmMediaLibraryRepository,
    },
};

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("bigbrother-import-wf-{nanos}-{id}"));
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn str_path(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[derive(Default)]
struct TestDriveRegistry {
    enabled: Vec<RegisteredDrive>,
    all: Vec<RegisteredDrive>,
}

impl TestDriveRegistry {
    fn from_drives(drives: Vec<(bool, RegisteredDrive)>) -> Self {
        let mut enabled = Vec::new();
        let mut all = Vec::new();
        for (is_enabled, drive) in drives {
            if is_enabled {
                enabled.push(drive.clone());
            }
            all.push(drive);
        }
        Self { enabled, all }
    }

    fn single(drive: RegisteredDrive) -> Self {
        Self::from_drives(vec![(true, drive)])
    }
}

impl DriveRegistry for TestDriveRegistry {
    fn list_enabled_drives(&self) -> Vec<RegisteredDrive> {
        self.enabled.clone()
    }

    fn get_drive(&self, drive_id: &str) -> Option<RegisteredDrive> {
        self.all.iter().find(|d| d.drive_id == drive_id).cloned()
    }
}

#[derive(Default)]
struct FakeGatewayState {
    fail_on_list: bool,
    fail_ensure_dir: Option<String>,
    fail_trash: Option<String>,
    dir_ids_by_path: HashMap<String, String>,
    next_dir_id: u64,
    next_file_id: u64,
    upload_none_names: HashSet<String>,
    save_share_none_names: HashSet<String>,
    fail_upload_not_found_remaining_for_dir: HashMap<String, usize>,
    upload_delay: Duration,
    ensure_dir_calls: Vec<String>,
    list_files_calls: Vec<String>,
    list_dir_ids_calls: Vec<String>,
    upload_calls: Vec<(String, String, FileHash, u64)>,
    save_share_calls: Vec<(String, String, String)>,
    invalidated_caches: Vec<(String, String)>,
    downloads: Vec<(String, String)>,
    trashed: Vec<Vec<String>>,
    current_in_flight: usize,
    max_in_flight: usize,
}

#[derive(Clone)]
struct ConfigurableFakeGateway {
    state: Arc<Mutex<FakeGatewayState>>,
    ensure_dir_gate: Option<(Arc<Notify>, Arc<Notify>)>,
}

impl Default for ConfigurableFakeGateway {
    fn default() -> Self {
        Self {
            state: Arc::new(Mutex::new(FakeGatewayState {
                next_dir_id: 100,
                next_file_id: 1000,
                ..Default::default()
            })),
            ensure_dir_gate: None,
        }
    }
}

impl ConfigurableFakeGateway {
    fn with_fail_on_list(self) -> Self {
        self.state.lock().unwrap().fail_on_list = true;
        self
    }

    fn with_fail_ensure_dir(self, msg: &str) -> Self {
        self.state.lock().unwrap().fail_ensure_dir = Some(msg.to_owned());
        self
    }

    fn with_upload_delay(self, delay: Duration) -> Self {
        self.state.lock().unwrap().upload_delay = delay;
        self
    }

    fn list_call_count(&self) -> usize {
        let s = self.state.lock().unwrap();
        s.list_files_calls.len() + s.list_dir_ids_calls.len()
    }

    fn ensure_dir_calls(&self) -> Vec<String> {
        self.state.lock().unwrap().ensure_dir_calls.clone()
    }

    fn upload_calls(&self) -> Vec<(String, String, FileHash, u64)> {
        self.state.lock().unwrap().upload_calls.clone()
    }

    fn invalidated_caches(&self) -> Vec<(String, String)> {
        self.state.lock().unwrap().invalidated_caches.clone()
    }

    fn set_fail_not_found_for_dir(&self, dir_id: &str, count: usize) {
        self.state
            .lock()
            .unwrap()
            .fail_upload_not_found_remaining_for_dir
            .insert(dir_id.to_owned(), count);
    }

    fn set_ensure_dir_result(&self, path: &str, dir_id: &str) {
        self.state
            .lock()
            .unwrap()
            .dir_ids_by_path
            .insert(path.to_owned(), dir_id.to_owned());
    }

    fn max_in_flight(&self) -> usize {
        self.state.lock().unwrap().max_in_flight
    }
}

#[async_trait::async_trait]
impl LibraryGateway for ConfigurableFakeGateway {
    async fn list_library_files(&self, dir_id: &str) -> AppResult<Vec<LibraryFile>> {
        let mut s = self.state.lock().unwrap();
        s.list_files_calls.push(dir_id.to_owned());
        if s.fail_on_list {
            return Err(AppError::Internal(
                "list_library_files should not be called".to_owned(),
            ));
        }
        Ok(Vec::new())
    }

    async fn get_library_dir_id_by_path(&self, path: &str) -> AppResult<Option<String>> {
        let s = self.state.lock().unwrap();
        Ok(s.dir_ids_by_path.get(path).cloned())
    }

    async fn ensure_dir(&self, path: &str) -> AppResult<String> {
        if let Some((entered, release)) = &self.ensure_dir_gate {
            entered.notify_waiters();
            release.notified().await;
        }
        let mut s = self.state.lock().unwrap();
        s.ensure_dir_calls.push(path.to_owned());
        if let Some(err) = &s.fail_ensure_dir {
            return Err(AppError::ExternalService(err.clone(), false));
        }
        if let Some(id) = s.dir_ids_by_path.get(path).cloned() {
            return Ok(id);
        }
        s.next_dir_id += 1;
        let id = s.next_dir_id.to_string();
        s.dir_ids_by_path.insert(path.to_owned(), id.clone());
        Ok(id)
    }

    async fn list_library_dir_ids(&self, dir_id: &str) -> AppResult<HashMap<String, String>> {
        let mut s = self.state.lock().unwrap();
        s.list_dir_ids_calls.push(dir_id.to_owned());
        if s.fail_on_list {
            return Err(AppError::Internal(
                "list_library_dir_ids should not be called".to_owned(),
            ));
        }
        Ok(HashMap::new())
    }

    async fn mkdir_library_dir(&self, parent_dir_id: &str, folder_name: &str) -> AppResult<String> {
        self.ensure_dir(&format!("{parent_dir_id}/{folder_name}"))
            .await
    }

    async fn trash_library_files(&self, file_ids: &[String]) -> AppResult<()> {
        let mut s = self.state.lock().unwrap();
        if let Some(err) = &s.fail_trash {
            return Err(AppError::ExternalService(err.clone(), false));
        }
        s.trashed.push(file_ids.to_vec());
        Ok(())
    }

    async fn upload(
        &self,
        parent_dir_id: &str,
        file_name: &str,
        hash: &FileHash,
        size: u64,
    ) -> AppResult<Option<String>> {
        let delay = {
            let mut s = self.state.lock().unwrap();
            s.current_in_flight += 1;
            if s.current_in_flight > s.max_in_flight {
                s.max_in_flight = s.current_in_flight;
            }
            s.upload_calls.push((
                parent_dir_id.to_owned(),
                file_name.to_owned(),
                hash.clone(),
                size,
            ));
            s.upload_delay
        };

        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }

        let mut s = self.state.lock().unwrap();
        s.current_in_flight = s.current_in_flight.saturating_sub(1);

        if let Some(remaining) = s
            .fail_upload_not_found_remaining_for_dir
            .get_mut(parent_dir_id)
            && *remaining > 0
        {
            *remaining -= 1;
            return Err(AppError::NotFound(format!(
                "parent dir {parent_dir_id} not found"
            )));
        }

        if s.upload_none_names.contains(file_name) {
            return Ok(None);
        }

        s.next_file_id += 1;
        Ok(Some(s.next_file_id.to_string()))
    }

    async fn save_from_share(&self, request: &ShareSaveFileRequest) -> AppResult<Option<String>> {
        let delay = {
            let mut s = self.state.lock().unwrap();
            s.current_in_flight += 1;
            if s.current_in_flight > s.max_in_flight {
                s.max_in_flight = s.current_in_flight;
            }
            s.save_share_calls.push((
                request.target_parent_dir_id.clone(),
                request.target_file_name.clone(),
                request.share_url.clone(),
            ));
            s.upload_delay
        };

        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }

        let mut s = self.state.lock().unwrap();
        s.current_in_flight = s.current_in_flight.saturating_sub(1);

        if let Some(remaining) = s
            .fail_upload_not_found_remaining_for_dir
            .get_mut(&request.target_parent_dir_id)
            && *remaining > 0
        {
            *remaining -= 1;
            return Err(AppError::NotFound(format!(
                "parent dir {} not found",
                request.target_parent_dir_id
            )));
        }

        if s.save_share_none_names.contains(&request.target_file_name) {
            return Ok(None);
        }

        s.next_file_id += 1;
        Ok(Some(s.next_file_id.to_string()))
    }

    async fn download_library_file(&self, file_id: &str, local_path: &str) -> AppResult<()> {
        self.state
            .lock()
            .unwrap()
            .downloads
            .push((file_id.to_owned(), local_path.to_owned()));
        if let Some(parent) = std::path::Path::new(local_path).parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(local_path, b"sub-content").await?;
        Ok(())
    }

    async fn invalidate_dir_cache(&self, dir_id: &str, remote_path: &str) {
        self.state
            .lock()
            .unwrap()
            .invalidated_caches
            .push((dir_id.to_owned(), remote_path.to_owned()));
    }
}

fn registered_drive(
    drive_id: &str,
    provider: DriveProviderKind,
    priority: i32,
    remote_path: &str,
    gateway: ConfigurableFakeGateway,
) -> RegisteredDrive {
    RegisteredDrive {
        drive_id: drive_id.to_owned(),
        name: drive_id.to_owned(),
        provider,
        priority,
        remote_path: remote_path.to_owned(),
        capabilities: provider.capabilities(),
        gateway: Arc::new(gateway),
    }
}

fn movie_detail(tmdb_id: u32, title: &str, release_date: &str) -> MovieDetail {
    MovieDetail {
        id: tmdb_id,
        title: title.to_owned(),
        adult: false,
        genres: Vec::new(),
        original_language: "en".to_owned(),
        original_title: title.to_owned(),
        origin_country: vec!["US".to_owned()],
        release_date: release_date.to_owned(),
    }
}

fn tv_detail(tmdb_id: u32, name: &str, first_air_date: &str, ep_count: u32) -> TvDetail {
    TvDetail {
        id: tmdb_id,
        name: name.to_owned(),
        original_language: "en".to_owned(),
        original_name: name.to_owned(),
        origin_country: vec!["US".to_owned()],
        first_air_date: first_air_date.to_owned(),
        genres: Vec::new(),
        number_of_seasons: 1,
        number_of_episodes: ep_count,
        seasons: vec![Season {
            id: 1,
            name: "Season 1".to_owned(),
            season_number: 1,
            episode_count: ep_count,
        }],
    }
}

fn make_raw(name: &str, hash_type: &str, hash_val: &str, size: u64) -> RawFile {
    RawFile {
        id: None,
        name: name.to_owned(),
        hash: FileHash::from_type_and_value(hash_type, hash_val).unwrap(),
        size,
        path: format!("/src/{name}"),
    }
}

fn make_media_file(name: &str, hash_type: &str, hash_val: &str, size: u64) -> MediaFile {
    MediaFile {
        metadata: Metadata::parse(name),
        video: make_raw(name, hash_type, hash_val, size),
        subtitles: Vec::new(),
        descriptions: Vec::new(),
    }
}

fn build_workflow(
    registry: TestDriveRegistry,
    repo: SeaOrmMediaLibraryRepository,
    locks: LibraryLockCoordinator,
    local_dir: &TempDirGuard,
) -> TransferWorkflow {
    TransferWorkflow::new(
        Arc::new(registry),
        Arc::new(repo),
        locks,
        ImportLocalStore::new(
            TokioFileStore,
            "/MediaA".to_owned(),
            local_dir.str_path(),
            "http://127.0.0.1:18080/d".to_owned(),
        ),
        Arc::new(NoopLibraryUpdateNotifier),
    )
}

#[tokio::test]
async fn slice2_db_first_dedup_skips_equal_or_larger_movie_and_tv_without_remote_list_calls() {
    let db = connect_in_memory_test_db().await;
    let repo = SeaOrmMediaLibraryRepository::new(db);
    let local_dir = TempDirGuard::new();

    // Seed an existing movie and TV episode in DB on drive-b.
    repo.commit_library_file_binding(&CommitLibraryFileInput {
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
            drive_id: "pan123-b".to_owned(),
            remote_file_id: "remote-mov-1".to_owned(),
            parent_remote_file_id: Some("dir-mov".to_owned()),
            file_name: "Inception.2010.1080p.mkv".to_owned(),
            remote_path: "/MediaB/电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.1080p.mkv"
                .to_owned(),
            is_dir: false,
            size: 2000,
            hash: Some(
                FileHash::from_type_and_value("md5", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").unwrap(),
            ),
            provider_meta_json: None,
        },
        library_file: LibraryFileMetadataInput {
            file_role: LibraryFileRole::Video,
            subtitle_lang: None,
            logical_rel_path: "电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.1080p.mkv"
                .to_owned(),
            file_name: "Inception.2010.1080p.mkv".to_owned(),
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
            episode_number: 1,
            second_episode_number: None,
        }),
        drive_file: DriveFileUpsert {
            drive_id: "pan123-b".to_owned(),
            remote_file_id: "remote-tv-1".to_owned(),
            parent_remote_file_id: Some("dir-tv-s01".to_owned()),
            file_name: "Breaking Bad.2008.S01E01.1080p.mkv".to_owned(),
            remote_path:
                "/MediaB/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01/Breaking Bad.2008.S01E01.1080p.mkv"
                    .to_owned(),
            is_dir: false,
            size: 2000,
            hash: Some(FileHash::from_type_and_value("md5", "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb").unwrap()),
            provider_meta_json: None,
        },
        library_file: LibraryFileMetadataInput {
            file_role: LibraryFileRole::Video,
            subtitle_lang: None,
            logical_rel_path:
                "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01/Breaking Bad.2008.S01E01.1080p.mkv"
                    .to_owned(),
            file_name: "Breaking Bad.2008.S01E01.1080p.mkv".to_owned(),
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
    .unwrap();

    // Gateway fails on ANY list or ensure_dir call!
    let gw = ConfigurableFakeGateway::default()
        .with_fail_on_list()
        .with_fail_ensure_dir("ensure_dir must not run on skipped media");
    let registry = TestDriveRegistry::single(registered_drive(
        "pan123-a",
        DriveProviderKind::Pan123,
        100,
        "/MediaA",
        gw.clone(),
    ));
    let workflow = build_workflow(registry, repo, LibraryLockCoordinator::new(), &local_dir);

    let mut episodes = BTreeMap::new();
    let mut s1 = BTreeMap::new();
    s1.insert(
        1,
        vec![make_media_file(
            "Breaking.Bad.S01E01.720p.mkv",
            "md5",
            "cccccccccccccccccccccccccccccccc",
            1500,
        )],
    );
    episodes.insert(1, s1);

    let result = workflow
        .import_groups_with_route(
            vec![
                Media::Movie {
                    detail: movie_detail(27205, "Inception", "2010-07-16"),
                    files: vec![make_media_file(
                        "Inception.2010.1080p.mkv",
                        "md5",
                        "dddddddddddddddddddddddddddddddd",
                        2000,
                    )],
                },
                Media::Tv {
                    detail: tv_detail(1396, "Breaking Bad", "2008-01-20", 7),
                    files: episodes,
                },
            ],
            Vec::new(),
            ImportRouteContext::hash_only(),
        )
        .await
        .unwrap();

    assert_eq!(gw.list_call_count(), 0);
    assert!(gw.ensure_dir_calls().is_empty());
    assert!(gw.upload_calls().is_empty());
    assert!(matches!(
        result.as_slice(),
        [ImportedMedia::Tv {
            episodes,
            missing_episodes,
            has_failed: false,
            ..
        }] if episodes.is_empty() && missing_episodes.is_empty()
    ));
}

#[tokio::test]
async fn slice2_drive_then_media_locks_serialize_same_tmdb_and_allow_different_tmdb_concurrently() {
    let db = connect_in_memory_test_db().await;
    let repo = SeaOrmMediaLibraryRepository::new(db);
    let local_dir = TempDirGuard::new();
    let locks = LibraryLockCoordinator::new();

    // Part A: Same TMDB ID serializes (max_in_flight == 1)
    let gw_same = ConfigurableFakeGateway::default().with_upload_delay(Duration::from_millis(60));
    let wf_same = Arc::new(build_workflow(
        TestDriveRegistry::single(registered_drive(
            "pan123-a",
            DriveProviderKind::Pan123,
            100,
            "/MediaA",
            gw_same.clone(),
        )),
        repo.clone(),
        locks.clone(),
        &local_dir,
    ));

    let t1 = tokio::spawn({
        let wf = wf_same.clone();
        async move {
            wf.import_groups_with_route(
                vec![Media::Movie {
                    detail: movie_detail(27205, "Inception", "2010-07-16"),
                    files: vec![make_media_file(
                        "Inception.2010.720p.mkv",
                        "md5",
                        "11111111111111111111111111111111",
                        1000,
                    )],
                }],
                Vec::new(),
                ImportRouteContext::hash_only(),
            )
            .await
        }
    });
    let t2 = tokio::spawn({
        let wf = wf_same.clone();
        async move {
            wf.import_groups_with_route(
                vec![Media::Movie {
                    detail: movie_detail(27205, "Inception", "2010-07-16"),
                    files: vec![make_media_file(
                        "Inception.2010.1080p.mkv",
                        "md5",
                        "22222222222222222222222222222222",
                        2000,
                    )],
                }],
                Vec::new(),
                ImportRouteContext::hash_only(),
            )
            .await
        }
    });
    t1.await.unwrap().unwrap();
    t2.await.unwrap().unwrap();
    assert_eq!(gw_same.max_in_flight(), 1);

    // Part B: Different TMDB IDs run concurrently (max_in_flight == 2)
    let gw_diff = ConfigurableFakeGateway::default().with_upload_delay(Duration::from_millis(80));
    let wf_diff = Arc::new(build_workflow(
        TestDriveRegistry::single(registered_drive(
            "pan123-a",
            DriveProviderKind::Pan123,
            100,
            "/MediaA",
            gw_diff.clone(),
        )),
        repo.clone(),
        locks.clone(),
        &local_dir,
    ));

    let d1 = tokio::spawn({
        let wf = wf_diff.clone();
        async move {
            wf.import_groups_with_route(
                vec![Media::Movie {
                    detail: movie_detail(157336, "Interstellar", "2014-11-05"),
                    files: vec![make_media_file(
                        "Interstellar.2014.1080p.mkv",
                        "md5",
                        "33333333333333333333333333333333",
                        1000,
                    )],
                }],
                Vec::new(),
                ImportRouteContext::hash_only(),
            )
            .await
        }
    });
    let d2 = tokio::spawn({
        let wf = wf_diff.clone();
        async move {
            wf.import_groups_with_route(
                vec![Media::Movie {
                    detail: movie_detail(496243, "Parasite", "2019-05-30"),
                    files: vec![make_media_file(
                        "Parasite.2019.1080p.mkv",
                        "md5",
                        "44444444444444444444444444444444",
                        1000,
                    )],
                }],
                Vec::new(),
                ImportRouteContext::hash_only(),
            )
            .await
        }
    });
    d1.await.unwrap().unwrap();
    d2.await.unwrap().unwrap();
    assert_eq!(gw_diff.max_in_flight(), 2);

    // Part C: DriveExclusive lock blocks import until released (Drive -> Media order)
    let drive_guard = locks.acquire_drive_exclusive("pan123-a").await.unwrap();
    let gw_blocked = ConfigurableFakeGateway::default();
    let wf_blocked = Arc::new(build_workflow(
        TestDriveRegistry::single(registered_drive(
            "pan123-a",
            DriveProviderKind::Pan123,
            100,
            "/MediaA",
            gw_blocked.clone(),
        )),
        repo,
        locks,
        &local_dir,
    ));
    let done = Arc::new(AtomicUsize::new(0));
    let done_flag = done.clone();
    let blocked_task = tokio::spawn(async move {
        wf_blocked
            .import_groups_with_route(
                vec![Media::Movie {
                    detail: movie_detail(603, "The Matrix", "1999-03-31"),
                    files: vec![make_media_file(
                        "The.Matrix.1999.1080p.mkv",
                        "md5",
                        "55555555555555555555555555555555",
                        1000,
                    )],
                }],
                Vec::new(),
                ImportRouteContext::hash_only(),
            )
            .await
            .unwrap();
        done_flag.store(1, Ordering::SeqCst);
    });
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert_eq!(done.load(Ordering::SeqCst), 0);
    assert!(gw_blocked.upload_calls().is_empty());
    drop(drive_guard);
    blocked_task.await.unwrap();
    assert_eq!(done.load(Ordering::SeqCst), 1);
    assert_eq!(gw_blocked.upload_calls().len(), 1);
}

#[tokio::test]
async fn slice3_db_cached_dir_skips_ensure_dir_and_cache_miss_persists_with_drive_dir_lock() {
    let db = connect_in_memory_test_db().await;
    let repo = SeaOrmMediaLibraryRepository::new(db);
    let local_dir = TempDirGuard::new();
    let locks = LibraryLockCoordinator::new();

    // Part A: Pre-seeded dir in drive_file skips ensure_dir completely
    let cached_dir = "/MediaA/电影/欧美/Inception (2010) {tmdb-27205}";
    repo.upsert_drive_dirs(
        "pan123-a",
        &[DriveDirInput {
            remote_file_id: "cached-dir-77".to_owned(),
            parent_remote_file_id: None,
            file_name: "Inception (2010) {tmdb-27205}".to_owned(),
            remote_path: cached_dir.to_owned(),
        }],
    )
    .await
    .unwrap();

    let gw_cached = ConfigurableFakeGateway::default()
        .with_fail_on_list()
        .with_fail_ensure_dir("ensure_dir must not run on DB dir cache hit");
    let wf_cached = build_workflow(
        TestDriveRegistry::single(registered_drive(
            "pan123-a",
            DriveProviderKind::Pan123,
            100,
            "/MediaA",
            gw_cached.clone(),
        )),
        repo.clone(),
        locks.clone(),
        &local_dir,
    );
    wf_cached
        .import_groups_with_route(
            vec![Media::Movie {
                detail: movie_detail(27205, "Inception", "2010-07-16"),
                files: vec![make_media_file(
                    "Inception.2010.1080p.mkv",
                    "md5",
                    "11111111111111111111111111111111",
                    1000,
                )],
            }],
            Vec::new(),
            ImportRouteContext::hash_only(),
        )
        .await
        .unwrap();

    assert!(gw_cached.ensure_dir_calls().is_empty());
    assert_eq!(gw_cached.upload_calls()[0].0, "cached-dir-77");

    // Part B: Cache miss calls ensure_dir once and persists dir in DB
    let gw_miss = ConfigurableFakeGateway::default().with_fail_on_list();
    let wf_miss = build_workflow(
        TestDriveRegistry::single(registered_drive(
            "pan123-a",
            DriveProviderKind::Pan123,
            100,
            "/MediaA",
            gw_miss.clone(),
        )),
        repo.clone(),
        locks,
        &local_dir,
    );
    let mut s1 = BTreeMap::new();
    s1.insert(
        1,
        vec![make_media_file(
            "Breaking.Bad.S01E01.1080p.mkv",
            "md5",
            "22222222222222222222222222222222",
            1000,
        )],
    );
    s1.insert(
        2,
        vec![make_media_file(
            "Breaking.Bad.S01E02.1080p.mkv",
            "md5",
            "33333333333333333333333333333333",
            1000,
        )],
    );
    let mut seasons = BTreeMap::new();
    seasons.insert(1, s1);

    wf_miss
        .import_groups_with_route(
            vec![Media::Tv {
                detail: tv_detail(1396, "Breaking Bad", "2008-01-20", 7),
                files: seasons,
            }],
            Vec::new(),
            ImportRouteContext::hash_only(),
        )
        .await
        .unwrap();

    let season_path = "/MediaA/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01";
    assert_eq!(gw_miss.ensure_dir_calls(), vec![season_path.to_owned()]);
    assert!(
        repo.resolve_drive_dir_id("pan123-a", season_path)
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn slice3_stale_dir_not_found_invalidates_db_and_gateway_cache_and_retries_once() {
    let db = connect_in_memory_test_db().await;
    let repo = SeaOrmMediaLibraryRepository::new(db);
    let local_dir = TempDirGuard::new();
    let locks = LibraryLockCoordinator::new();

    // Part A: Stale dir "stale-13" fails upload with NotFound once -> healed to "fresh-14"
    let movie_dir = "/MediaA/电影/欧美/Inception (2010) {tmdb-27205}";
    repo.upsert_drive_dirs(
        "pan123-a",
        &[DriveDirInput {
            remote_file_id: "stale-13".to_owned(),
            parent_remote_file_id: None,
            file_name: "Inception (2010) {tmdb-27205}".to_owned(),
            remote_path: movie_dir.to_owned(),
        }],
    )
    .await
    .unwrap();

    let gw_heal = ConfigurableFakeGateway::default().with_fail_on_list();
    gw_heal.set_fail_not_found_for_dir("stale-13", 1);
    gw_heal.set_ensure_dir_result(movie_dir, "fresh-14");

    let wf_heal = build_workflow(
        TestDriveRegistry::single(registered_drive(
            "pan123-a",
            DriveProviderKind::Pan123,
            100,
            "/MediaA",
            gw_heal.clone(),
        )),
        repo.clone(),
        locks.clone(),
        &local_dir,
    );
    wf_heal
        .import_groups_with_route(
            vec![Media::Movie {
                detail: movie_detail(27205, "Inception", "2010-07-16"),
                files: vec![make_media_file(
                    "Inception.2010.1080p.mkv",
                    "md5",
                    "44444444444444444444444444444444",
                    1000,
                )],
            }],
            Vec::new(),
            ImportRouteContext::hash_only(),
        )
        .await
        .unwrap();

    assert_eq!(
        gw_heal.invalidated_caches(),
        vec![("stale-13".to_owned(), movie_dir.to_owned())]
    );
    assert_eq!(gw_heal.ensure_dir_calls(), vec![movie_dir.to_owned()]);
    assert_eq!(
        gw_heal
            .upload_calls()
            .into_iter()
            .map(|(dir, ..)| dir)
            .collect::<Vec<_>>(),
        vec!["stale-13".to_owned(), "fresh-14".to_owned()]
    );
    assert_eq!(
        repo.resolve_drive_dir_id("pan123-a", movie_dir)
            .await
            .unwrap(),
        Some("fresh-14".to_owned())
    );

    // Part B: Single retry cap - if retry ALSO returns NotFound, fail without infinite loop
    let other_dir = "/MediaA/电影/欧美/Interstellar (2014) {tmdb-157336}";
    repo.upsert_drive_dirs(
        "pan123-a",
        &[DriveDirInput {
            remote_file_id: "stale-99".to_owned(),
            parent_remote_file_id: None,
            file_name: "Interstellar (2014) {tmdb-157336}".to_owned(),
            remote_path: other_dir.to_owned(),
        }],
    )
    .await
    .unwrap();

    let gw_cap = ConfigurableFakeGateway::default().with_fail_on_list();
    gw_cap.set_fail_not_found_for_dir("stale-99", 1);
    gw_cap.set_fail_not_found_for_dir("still-bad-100", 5);
    gw_cap.set_ensure_dir_result(other_dir, "still-bad-100");

    let wf_cap = build_workflow(
        TestDriveRegistry::single(registered_drive(
            "pan123-a",
            DriveProviderKind::Pan123,
            100,
            "/MediaA",
            gw_cap.clone(),
        )),
        repo,
        locks,
        &local_dir,
    );
    let err = wf_cap
        .import_groups_with_route(
            vec![Media::Movie {
                detail: movie_detail(157336, "Interstellar", "2014-11-05"),
                files: vec![make_media_file(
                    "Interstellar.2014.1080p.mkv",
                    "md5",
                    "55555555555555555555555555555555",
                    1000,
                )],
            }],
            Vec::new(),
            ImportRouteContext::hash_only(),
        )
        .await
        .unwrap_err();

    assert!(matches!(err, AppError::NotFound(_)));
    assert_eq!(gw_cap.ensure_dir_calls(), vec![other_dir.to_owned()]);
    assert_eq!(gw_cap.upload_calls().len(), 2);
}
