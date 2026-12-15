use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use tokio::sync::Notify;

use crate::{
    application::{
        library_locks::LibraryLockCoordinator,
        ports::{
            CommitLibraryFileInput, DriveFileSyncState, DriveFileUpsert, DriveRegistry,
            DriveRegistryHandle, EpisodeSlotInput, FileStore, LibraryFileMetadataInput,
            LibraryGateway, LibraryMediaUpdateKind, LibraryUpdateNotifierHandle, LocalEntry,
            MediaDirectoryRecord, MediaItemUpsert, MediaLibraryRepo, MediaLibraryRepository,
            NoopLibraryUpdateNotifier, RegisteredDrive,
            library_update::test_support::RecordingLibraryUpdateNotifier,
        },
        sync_strm::{DriveSyncStatus, SyncStrmConfig, SyncStrmService, SyncTarget},
    },
    domain::{
        drive::DriveProviderKind,
        import::LibraryFile,
        library::{LibraryFileRole, StrmTarget, parse_strm_target},
        media::MediaType,
        share::FileHash,
    },
    error::{AppError, AppResult},
    infrastructure::repo::media_library::SeaOrmMediaLibraryRepository,
    migration::{Migrator, MigratorTrait},
};

#[derive(Clone, Default)]
struct MockRemote {
    root_ids: Arc<Mutex<HashMap<String, String>>>,
    dirs: Arc<Mutex<HashMap<String, Vec<LibraryFile>>>>,
    downloads: Arc<Mutex<Vec<(String, String)>>>,
    trashed: Arc<Mutex<Vec<Vec<String>>>>,
    fail_with: Arc<Mutex<Option<AppError>>>,
    gate: Option<(Arc<Notify>, Arc<tokio::sync::Mutex<()>>)>,
}

#[async_trait::async_trait]
impl LibraryGateway for MockRemote {
    async fn get_library_dir_id_by_path(&self, path: &str) -> AppResult<Option<String>> {
        if let Some((entered, mutex)) = &self.gate {
            entered.notify_one();
            let _guard = mutex.lock().await;
        }
        if let Some(err) = self.fail_with.lock().unwrap().clone() {
            return Err(err);
        }
        Ok(self.root_ids.lock().unwrap().get(path).cloned())
    }

    async fn list_library_files(&self, dir_id: &str) -> AppResult<Vec<LibraryFile>> {
        if let Some(err) = self.fail_with.lock().unwrap().clone() {
            return Err(err);
        }
        Ok(self
            .dirs
            .lock()
            .unwrap()
            .get(dir_id)
            .cloned()
            .unwrap_or_default())
    }

    async fn ensure_dir(&self, _path: &str) -> AppResult<String> {
        unimplemented!()
    }
    async fn list_library_dir_ids(&self, _dir_id: &str) -> AppResult<HashMap<String, String>> {
        unimplemented!()
    }
    async fn mkdir_library_dir(&self, _p: &str, _n: &str) -> AppResult<String> {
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
    async fn download_library_file(&self, file_id: &str, local_path: &str) -> AppResult<()> {
        self.downloads
            .lock()
            .unwrap()
            .push((file_id.to_owned(), local_path.to_owned()));
        Ok(())
    }
    async fn search_media_dirs(&self, _k: &str) -> AppResult<Vec<MediaDirectoryRecord>> {
        unimplemented!()
    }
}

#[derive(Clone)]
struct DriveEntry {
    id: String,
    name: String,
    priority: i32,
    enabled: bool,
    remote_path: String,
    remote: MockRemote,
}

#[derive(Clone, Default)]
struct TestDriveRegistry {
    drives: Arc<Mutex<Vec<DriveEntry>>>,
}

impl TestDriveRegistry {
    fn push(&self, entry: DriveEntry) {
        self.drives.lock().unwrap().push(entry);
    }

    fn as_registered(e: &DriveEntry) -> RegisteredDrive {
        RegisteredDrive {
            drive_id: e.id.clone(),
            name: e.name.clone(),
            provider: DriveProviderKind::Pan123,
            priority: e.priority,
            remote_path: e.remote_path.clone(),
            capabilities: DriveProviderKind::Pan123.capabilities(),
            gateway: Arc::new(e.remote.clone()),
        }
    }
}

impl DriveRegistry for TestDriveRegistry {
    fn list_enabled_drives(&self) -> Vec<RegisteredDrive> {
        let drives = self.drives.lock().unwrap();
        let mut indexed: Vec<(usize, &DriveEntry)> = drives
            .iter()
            .enumerate()
            .filter(|(_, d)| d.enabled)
            .collect();
        indexed.sort_by(|(ia, a), (ib, b)| b.priority.cmp(&a.priority).then_with(|| ia.cmp(ib)));
        indexed
            .into_iter()
            .map(|(_, d)| Self::as_registered(d))
            .collect()
    }

    fn get_drive(&self, drive_id: &str) -> Option<RegisteredDrive> {
        self.drives
            .lock()
            .unwrap()
            .iter()
            .find(|d| d.id == drive_id)
            .map(Self::as_registered)
    }
}

#[derive(Clone, Default)]
struct MemoryFileStore {
    files: Arc<Mutex<HashMap<String, String>>>,
    sizes: Arc<Mutex<HashMap<String, u64>>>,
    removed_files: Arc<Mutex<Vec<String>>>,
    removed_dirs: Arc<Mutex<Vec<String>>>,
}

impl MemoryFileStore {
    fn snapshot_tree(&self, dir: &str) -> Vec<LocalEntry> {
        let files = self.files.lock().unwrap();
        let sizes = self.sizes.lock().unwrap();
        let prefix = if dir.ends_with('/') {
            dir.to_owned()
        } else {
            format!("{dir}/")
        };
        let mut seen = HashMap::<String, bool>::new();
        for path in files.keys().chain(sizes.keys()) {
            if let Some(rest) = path.strip_prefix(&prefix) {
                if let Some((first, _)) = rest.split_once('/') {
                    seen.insert(format!("{prefix}{first}"), true);
                } else if !rest.is_empty() {
                    seen.insert(path.clone(), false);
                }
            }
        }
        let mut entries: Vec<LocalEntry> = seen
            .into_iter()
            .map(|(path, is_dir)| LocalEntry { path, is_dir })
            .collect();
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        entries
    }
}

#[async_trait::async_trait]
impl FileStore for MemoryFileStore {
    async fn read_to_string_if_exists(&self, path: &str) -> AppResult<Option<String>> {
        Ok(self.files.lock().unwrap().get(path).cloned())
    }
    async fn metadata_len_if_exists(&self, path: &str) -> AppResult<Option<u64>> {
        Ok(self.sizes.lock().unwrap().get(path).copied())
    }
    async fn ensure_parent_dir(&self, _path: &str) -> AppResult<()> {
        Ok(())
    }
    async fn write(&self, path: &str, content: &[u8]) -> AppResult<()> {
        self.files.lock().unwrap().insert(
            path.to_owned(),
            String::from_utf8_lossy(content).into_owned(),
        );
        Ok(())
    }
    async fn read_dir(&self, path: &str) -> AppResult<Vec<LocalEntry>> {
        Ok(self.snapshot_tree(path))
    }
    async fn remove_file(&self, path: &str) -> AppResult<()> {
        self.files.lock().unwrap().remove(path);
        self.sizes.lock().unwrap().remove(path);
        self.removed_files.lock().unwrap().push(path.to_owned());
        Ok(())
    }
    async fn remove_dir_all(&self, path: &str) -> AppResult<()> {
        let prefix = format!("{}/", path.trim_end_matches('/'));
        self.files
            .lock()
            .unwrap()
            .retain(|k, _| k != path && !k.starts_with(&prefix));
        self.sizes
            .lock()
            .unwrap()
            .retain(|k, _| k != path && !k.starts_with(&prefix));
        self.removed_dirs.lock().unwrap().push(path.to_owned());
        Ok(())
    }
    async fn remove_file_if_exists(&self, path: &str) -> AppResult<()> {
        self.remove_file(path).await
    }
    async fn remove_dir_all_if_exists(&self, path: &str) -> AppResult<()> {
        self.remove_dir_all(path).await
    }
}

async fn setup_repo() -> MediaLibraryRepo {
    let mut options = sea_orm::ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false);
    let db = sea_orm::Database::connect(options).await.unwrap();
    Migrator::up(&db, None).await.unwrap();
    Arc::new(SeaOrmMediaLibraryRepository::new(db))
}

fn dir(id: &str, name: &str) -> LibraryFile {
    LibraryFile {
        file_id: id.to_owned(),
        file_name: name.to_owned(),
        is_dir: true,
        size: 0,
        hash: String::new(),
    }
}

fn file(id: &str, name: &str, size: u64, hash: &str) -> LibraryFile {
    LibraryFile {
        file_id: id.to_owned(),
        file_name: name.to_owned(),
        is_dir: false,
        size,
        hash: hash.to_owned(),
    }
}

fn movie_remote(
    root: &str,
    folder: &str,
    video_id: &str,
    video_name: &str,
    size: u64,
) -> MockRemote {
    let remote = MockRemote::default();
    remote
        .root_ids
        .lock()
        .unwrap()
        .insert(root.to_owned(), "r0".into());
    remote
        .dirs
        .lock()
        .unwrap()
        .insert("r0".into(), vec![dir("d1", "电影")]);
    remote
        .dirs
        .lock()
        .unwrap()
        .insert("d1".into(), vec![dir("d2", "欧美")]);
    remote
        .dirs
        .lock()
        .unwrap()
        .insert("d2".into(), vec![dir("d3", folder)]);
    remote.dirs.lock().unwrap().insert(
        "d3".into(),
        vec![file(video_id, video_name, size, &format!("h-{video_id}"))],
    );
    remote
}

fn service_with(
    registry: TestDriveRegistry,
    repo: MediaLibraryRepo,
    locks: LibraryLockCoordinator,
    file_store: MemoryFileStore,
    notifier: LibraryUpdateNotifierHandle,
) -> SyncStrmService {
    SyncStrmService::new(
        Arc::new(registry) as DriveRegistryHandle,
        repo,
        locks,
        Arc::new(file_store),
        notifier,
        SyncStrmConfig {
            local_path: "/local".into(),
            strm_download_url: "http://host/d".into(),
        },
    )
}

#[tokio::test]
async fn multi_drive_tie_breaking_larger_size_then_priority_then_existing_and_never_deletes_remote()
{
    let repo = setup_repo().await;
    let file_store = MemoryFileStore::default();
    let registry = TestDriveRegistry::default();

    // Case 1: larger size on lower-priority drive wins.
    let drive_high = movie_remote(
        "/MediaA",
        "Inception (2010) {tmdb-27205}",
        "a1",
        "Inception.2010.1080p.mkv",
        2_000,
    );
    let drive_low = movie_remote(
        "/MediaB",
        "Inception (2010) {tmdb-27205}",
        "b1",
        "Inception.2010.2160p.mkv",
        8_000,
    );

    registry.push(DriveEntry {
        id: "drive-high".into(),
        name: "高速盘".into(),
        priority: 100,
        enabled: true,
        remote_path: "/MediaA".into(),
        remote: drive_high.clone(),
    });
    registry.push(DriveEntry {
        id: "drive-low".into(),
        name: "备用盘".into(),
        priority: 50,
        enabled: true,
        remote_path: "/MediaB".into(),
        remote: drive_low.clone(),
    });

    let service = service_with(
        registry.clone(),
        repo.clone(),
        LibraryLockCoordinator::new(),
        file_store.clone(),
        Arc::new(NoopLibraryUpdateNotifier),
    );

    let r1 = service.execute().await.unwrap();
    assert_eq!(r1.conflict_count, 1);
    assert_eq!(r1.conflicts[0].winner_drive_id, "drive-low");
    assert_eq!(r1.conflicts[0].winner_size, 8_000);
    assert!(drive_high.trashed.lock().unwrap().is_empty());
    assert!(drive_low.trashed.lock().unwrap().is_empty());

    // Both physical drive_files are kept in DB.
    assert_eq!(
        repo.list_drive_files_by_drive("drive-high")
            .await
            .unwrap()
            .into_iter()
            .filter(|d| !d.is_dir)
            .count(),
        1
    );
    assert_eq!(
        repo.list_drive_files_by_drive("drive-low")
            .await
            .unwrap()
            .into_iter()
            .filter(|d| !d.is_dir)
            .count(),
        1
    );
    let all_lf = repo.list_all_library_files().await.unwrap();
    assert_eq!(all_lf.len(), 1);
    assert_eq!(all_lf[0].drive_file.drive_id, "drive-low");

    // Case 2: Equal sizes now -> higher priority drive (drive-high) wins and updates .strm & metadata!
    drive_low.dirs.lock().unwrap().insert(
        "d3".into(),
        vec![file("b1", "Inception.2010.2160p.mkv", 2_000, "hb1")],
    );
    let r2 = service.execute().await.unwrap();
    assert_eq!(r2.conflict_count, 1);
    assert_eq!(r2.conflicts[0].winner_drive_id, "drive-high");
    let all_lf = repo.list_all_library_files().await.unwrap();
    assert_eq!(all_lf.len(), 1);
    assert_eq!(all_lf[0].drive_file.drive_id, "drive-high");
    assert_eq!(all_lf[0].library_file.file_name, "Inception.2010.1080p.mkv");
    assert!(
        file_store.files.lock().unwrap().contains_key(
            "/local/电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.1080p.strm"
        )
    );
    assert!(
        !file_store.files.lock().unwrap().contains_key(
            "/local/电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.2160p.strm"
        )
    );

    // Case 3: Equal size AND equal priority -> existing binding (drive-high) stays bound!
    registry.drives.lock().unwrap()[1].priority = 100;
    // Also swap order so drive-low comes first in registry slice to verify existing binding wins.
    registry.drives.lock().unwrap().swap(0, 1);
    let r3 = service.execute().await.unwrap();
    assert_eq!(r3.conflict_count, 1);
    assert_eq!(r3.conflicts[0].winner_drive_id, "drive-high");
}

#[tokio::test]
async fn remote_deletion_fails_over_or_prunes_empty_media_nodes_and_local_files() {
    let repo = setup_repo().await;
    let file_store = MemoryFileStore::default();
    let registry = TestDriveRegistry::default();
    let notifier = RecordingLibraryUpdateNotifier::default();

    let drive_a = movie_remote(
        "/MediaA",
        "Inception (2010) {tmdb-27205}",
        "a1",
        "Inception.2010.2160p.mkv",
        8_000,
    );
    let drive_b = movie_remote(
        "/MediaB",
        "Inception (2010) {tmdb-27205}",
        "b1",
        "Inception.2010.1080p.mkv",
        4_000,
    );
    registry.push(DriveEntry {
        id: "drive-a".into(),
        name: "A".into(),
        priority: 100,
        enabled: true,
        remote_path: "/MediaA".into(),
        remote: drive_a.clone(),
    });
    registry.push(DriveEntry {
        id: "drive-b".into(),
        name: "B".into(),
        priority: 50,
        enabled: true,
        remote_path: "/MediaB".into(),
        remote: drive_b.clone(),
    });

    let service = service_with(
        registry.clone(),
        repo.clone(),
        LibraryLockCoordinator::new(),
        file_store.clone(),
        Arc::new(notifier.clone()),
    );
    service.execute().await.unwrap();
    assert_eq!(
        repo.list_all_library_files().await.unwrap()[0]
            .drive_file
            .drive_id,
        "drive-a"
    );

    // Delete winner on drive-a, then sync ONLY drive-a: must fail over cleanly to drive-b!
    drive_a.dirs.lock().unwrap().insert("d3".into(), Vec::new());
    let failover = service
        .execute_target(SyncTarget::Drive("drive-a".into()))
        .await
        .unwrap();
    assert_eq!(failover.conflict_count, 0);
    assert_eq!(
        repo.list_all_library_files().await.unwrap()[0]
            .drive_file
            .drive_id,
        "drive-b"
    );
    assert!(
        repo.list_drive_files_by_drive("drive-a")
            .await
            .unwrap()
            .into_iter()
            .all(|df| df.sync_state != DriveFileSyncState::Missing)
    );

    // Delete remaining replica on drive-b too -> library_file & media_item pruned, local dir removed!
    drive_b.dirs.lock().unwrap().insert("d3".into(), Vec::new());
    let cleanup = service.execute().await.unwrap();
    assert!(cleanup.deleted >= 1);
    assert!(repo.list_all_library_files().await.unwrap().is_empty());
    assert!(repo.list_media_items().await.unwrap().is_empty());
    assert!(file_store.files.lock().unwrap().is_empty());
    assert!(
        notifier
            .flat_updates()
            .iter()
            .any(|u| u.kind == LibraryMediaUpdateKind::Deleted)
    );
}

#[tokio::test]
async fn rename_subtitle_and_move_across_tmdb_folders_reconcile_without_constraint_errors() {
    let repo = setup_repo().await;
    let file_store = MemoryFileStore::default();
    let registry = TestDriveRegistry::default();

    let remote = MockRemote::default();
    remote
        .root_ids
        .lock()
        .unwrap()
        .insert("/Media".into(), "r0".into());
    remote.dirs.lock().unwrap().insert(
        "r0".into(),
        vec![
            dir("m1", "OldTitle (2020) {tmdb-100}"),
            dir("m2", "NewTitle (2021) {tmdb-200}"),
        ],
    );
    remote.dirs.lock().unwrap().insert(
        "m1".into(),
        vec![
            file("f1", "OldTitle.2020.mkv", 5000, "hf1"),
            file("s1", "OldTitle.2020.zh.srt", 100, "hs1"),
        ],
    );
    remote.dirs.lock().unwrap().insert("m2".into(), vec![]);

    registry.push(DriveEntry {
        id: "main".into(),
        name: "Main".into(),
        priority: 100,
        enabled: true,
        remote_path: "/Media".into(),
        remote: remote.clone(),
    });
    let service = service_with(
        registry,
        repo.clone(),
        LibraryLockCoordinator::new(),
        file_store.clone(),
        Arc::new(NoopLibraryUpdateNotifier),
    );
    service.execute().await.unwrap();
    assert_eq!(repo.list_media_items().await.unwrap().len(), 1);
    assert_eq!(repo.list_all_library_files().await.unwrap().len(), 2);

    // Move f1 into {tmdb-200} and rename subtitle s1 in-place (keeping same remote_file_id!)
    remote.dirs.lock().unwrap().insert(
        "m1".into(),
        vec![file("s1", "OldTitle.2020.zh-Hans.srt", 120, "hs1")],
    );
    remote.dirs.lock().unwrap().insert(
        "m2".into(),
        vec![file("f1", "NewTitle.2021.mkv", 5000, "hf1")],
    );

    service.execute().await.unwrap();
    let all = repo.list_all_library_files().await.unwrap();
    assert_eq!(all.len(), 2);
    assert!(
        all.iter().any(|lf| lf.media_item.tmdb_id == 200
            && lf.library_file.file_role == LibraryFileRole::Video)
    );
    assert!(all.iter().any(|lf| {
        lf.media_item.tmdb_id == 100
            && lf.library_file.logical_rel_path
                == "OldTitle (2020) {tmdb-100}/OldTitle.2020.zh-Hans.srt"
    }));
}

#[tokio::test]
async fn partial_drive_failure_preserves_failed_drive_data_and_reports_outcomes() {
    let repo = setup_repo().await;
    let file_store = MemoryFileStore::default();
    let registry = TestDriveRegistry::default();

    let drive_a = movie_remote(
        "/A",
        "MovieA (2020) {tmdb-101}",
        "a1",
        "MovieA.2020.mkv",
        2_000,
    );
    let drive_b = movie_remote(
        "/B",
        "MovieB (2021) {tmdb-102}",
        "b1",
        "MovieB.2021.mkv",
        3_000,
    );
    registry.push(DriveEntry {
        id: "drive-a".into(),
        name: "A".into(),
        priority: 100,
        enabled: true,
        remote_path: "/A".into(),
        remote: drive_a.clone(),
    });
    registry.push(DriveEntry {
        id: "drive-b".into(),
        name: "B".into(),
        priority: 50,
        enabled: true,
        remote_path: "/B".into(),
        remote: drive_b.clone(),
    });

    let service = service_with(
        registry,
        repo.clone(),
        LibraryLockCoordinator::new(),
        file_store.clone(),
        Arc::new(NoopLibraryUpdateNotifier),
    );
    service.execute().await.unwrap();
    assert_eq!(repo.list_all_library_files().await.unwrap().len(), 2);

    // Drive B encounters network error during next sync; Drive A succeeds.
    *drive_b.fail_with.lock().unwrap() = Some(AppError::ExternalService("timeout".into(), true));

    let partial = service.execute().await.unwrap();
    assert_eq!(partial.drives.len(), 2);
    assert_eq!(partial.drives[0].status, DriveSyncStatus::Succeeded);
    assert_eq!(partial.drives[1].status, DriveSyncStatus::Failed);
    assert!(
        partial.drives[1]
            .error
            .as_deref()
            .unwrap()
            .contains("timeout")
    );
    // Drive B's MovieB must remain intact in DB and local `.strm`!
    assert_eq!(repo.list_all_library_files().await.unwrap().len(), 2);
    assert!(
        file_store
            .files
            .lock()
            .unwrap()
            .contains_key("/local/电影/欧美/MovieB (2021) {tmdb-102}/MovieB.2021.strm")
    );
}

#[tokio::test]
async fn drive_lock_isolation_and_concurrent_import_around_sync_are_preserved() {
    let repo = setup_repo().await;
    let file_store = MemoryFileStore::default();
    let registry = TestDriveRegistry::default();
    let locks = LibraryLockCoordinator::new();

    let entered = Arc::new(Notify::new());
    let gate = Arc::new(tokio::sync::Mutex::new(()));
    let hold = gate.lock().await;

    let mut drive_a = movie_remote(
        "/A",
        "MovieA (2020) {tmdb-101}",
        "a1",
        "MovieA.2020.mkv",
        2_000,
    );
    drive_a.gate = Some((entered.clone(), gate.clone()));
    registry.push(DriveEntry {
        id: "drive-a".into(),
        name: "A".into(),
        priority: 100,
        enabled: true,
        remote_path: "/A".into(),
        remote: drive_a,
    });
    registry.push(DriveEntry {
        id: "drive-b".into(),
        name: "B".into(),
        priority: 50,
        enabled: true,
        remote_path: "/B".into(),
        remote: movie_remote(
            "/B",
            "MovieB (2021) {tmdb-102}",
            "b1",
            "MovieB.2021.mkv",
            2_000,
        ),
    });

    let service = service_with(
        registry,
        repo.clone(),
        locks.clone(),
        file_store.clone(),
        Arc::new(NoopLibraryUpdateNotifier),
    );
    let sync_task = tokio::spawn(async move {
        service
            .execute_target(SyncTarget::Drive("drive-a".into()))
            .await
            .unwrap()
    });

    entered.notified().await;

    // While drive-a holds exclusive lock, drive-b shared lock + playback DB reads proceed immediately,
    // AND an import on drive-b with `sync_generation: None` succeeds!
    let _b_shared = tokio::time::timeout(
        std::time::Duration::from_millis(200),
        locks.acquire_drive_shared("drive-b"),
    )
    .await
    .expect("drive-b shared lock must not be blocked by drive-a sync")
    .unwrap();
    repo.commit_library_file_binding(&CommitLibraryFileInput {
        media_item: MediaItemUpsert {
            media_type: MediaType::Movie,
            tmdb_id: 102,
            title: "MovieB".into(),
            original_title: None,
            year: Some("2021".into()),
            category: Some("电影".into()),
            subcategory: Some("欧美".into()),
            library_dir_rel_path: "电影/欧美/MovieB (2021) {tmdb-102}".into(),
        },
        episode: None,
        drive_file: DriveFileUpsert {
            drive_id: "drive-b".into(),
            remote_file_id: "b1".into(),
            parent_remote_file_id: None,
            file_name: "MovieB.2021.mkv".into(),
            remote_path: "/B/电影/欧美/MovieB (2021) {tmdb-102}/MovieB.2021.mkv".into(),
            is_dir: false,
            size: 2_000,
            hash: None,
            provider_meta_json: None,
        },
        library_file: LibraryFileMetadataInput {
            file_role: LibraryFileRole::Video,
            subtitle_lang: None,
            logical_rel_path: "电影/欧美/MovieB (2021) {tmdb-102}/MovieB.2021.mkv".into(),
            file_name: "MovieB.2021.mkv".into(),
            extension: ".mkv".into(),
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
    // Playback query also lock-free
    assert_eq!(repo.list_all_library_files().await.unwrap().len(), 1);
    drop(_b_shared);

    drop(hold);
    sync_task.await.unwrap();

    // Both drive-a synced movie AND concurrent drive-b imported movie (`sync_generation: None`) exist!
    let all = repo.list_all_library_files().await.unwrap();
    assert_eq!(all.len(), 2);
    let drive_a_lf = all
        .iter()
        .find(|f| f.drive_file.drive_id == "drive-a")
        .unwrap();
    let strm_body = file_store
        .files
        .lock()
        .unwrap()
        .get("/local/电影/欧美/MovieA (2020) {tmdb-101}/MovieA.2020.strm")
        .unwrap()
        .clone();
    assert_eq!(
        parse_strm_target(&strm_body),
        Some(StrmTarget::MediaFile {
            library_file_id: drive_a_lf.library_file.id
        })
    );
}
