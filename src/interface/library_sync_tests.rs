use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::Notify;

use super::*;
use crate::{
    application::{
        library_locks::LibraryLockCoordinator,
        ports::{
            DriveRegistry, DriveRegistryHandle, FileStore, LibraryGateway, LibraryMediaUpdate,
            LibraryUpdateNotifier, LocalEntry, MediaDirectoryRecord, MediaLibraryRepo,
            RegisteredDrive,
        },
        sync_strm::{SyncStrmConfig, SyncTarget},
    },
    domain::{drive::DriveProviderKind, import::LibraryFile, share::FileHash},
    error::AppResult,
    infrastructure::repo::media_library::SeaOrmMediaLibraryRepository,
    migration::{Migrator, MigratorTrait},
};

#[derive(Clone, Default)]
struct StubRemote {
    dirs: Arc<HashMap<String, Vec<LibraryFile>>>,
    root_ids: Arc<HashMap<String, String>>,
    gate_root: Option<(String, Arc<Notify>, Arc<tokio::sync::Mutex<()>>)>,
}

#[async_trait::async_trait]
impl LibraryGateway for StubRemote {
    async fn list_library_files(&self, dir_id: &str) -> AppResult<Vec<LibraryFile>> {
        if let Some((gated_path, entered, gate)) = &self.gate_root
            && self.root_ids.get(gated_path).map(String::as_str) == Some(dir_id)
        {
            entered.notify_one();
            let _guard = gate.lock().await;
        }
        Ok(self.dirs.get(dir_id).cloned().unwrap_or_default())
    }

    async fn get_library_dir_id_by_path(&self, path: &str) -> AppResult<Option<String>> {
        Ok(self.root_ids.get(path).cloned())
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
    async fn trash_library_files(&self, _file_ids: &[String]) -> AppResult<()> {
        unimplemented!()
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
    async fn search_media_dirs(&self, _keyword: &str) -> AppResult<Vec<MediaDirectoryRecord>> {
        unimplemented!()
    }
}

#[derive(Clone)]
struct StubRegistry {
    drive: RegisteredDrive,
}

impl DriveRegistry for StubRegistry {
    fn list_enabled_drives(&self) -> Vec<RegisteredDrive> {
        vec![self.drive.clone()]
    }

    fn get_drive(&self, drive_id: &str) -> Option<RegisteredDrive> {
        (self.drive.drive_id == drive_id).then(|| self.drive.clone())
    }
}

#[derive(Clone, Default)]
struct RecordingFileStore {
    writes: Arc<Mutex<Vec<(String, String)>>>,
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
    async fn write(&self, path: &str, content: &[u8]) -> AppResult<()> {
        self.writes.lock().unwrap().push((
            path.to_owned(),
            String::from_utf8_lossy(content).into_owned(),
        ));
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
    async fn remove_file_if_exists(&self, _path: &str) -> AppResult<()> {
        Ok(())
    }
    async fn remove_dir_all_if_exists(&self, _path: &str) -> AppResult<()> {
        Ok(())
    }
}

#[derive(Clone, Default)]
struct RecordingNotifier {
    batches: Arc<Mutex<Vec<Vec<LibraryMediaUpdate>>>>,
}

#[async_trait::async_trait]
impl LibraryUpdateNotifier for RecordingNotifier {
    async fn notify(&self, updates: &[LibraryMediaUpdate]) -> AppResult<()> {
        self.batches.lock().unwrap().push(updates.to_vec());
        Ok(())
    }
}

#[tokio::test]
async fn from_factory_isolates_inflight_sync_from_subsequent_factory_updates() {
    let mut options = sea_orm::ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false);
    let db = sea_orm::Database::connect(options).await.unwrap();
    Migrator::up(&db, None).await.unwrap();
    let media_library: MediaLibraryRepo = Arc::new(SeaOrmMediaLibraryRepository::new(db));
    let locks = LibraryLockCoordinator::new();

    let entered = Arc::new(Notify::new());
    let gate = Arc::new(tokio::sync::Mutex::new(()));
    let hold = gate.lock().await;

    let mut root_ids = HashMap::new();
    root_ids.insert("/v1".to_owned(), "1".to_owned());
    root_ids.insert("/v2".to_owned(), "2".to_owned());
    let mut dirs = HashMap::new();
    dirs.insert(
        "1".to_owned(),
        vec![LibraryFile {
            file_id: "10".to_owned(),
            file_name: "Movie (2024) {tmdb-100}".to_owned(),
            is_dir: true,
            size: 0,
            hash: String::new(),
        }],
    );
    dirs.insert(
        "10".to_owned(),
        vec![LibraryFile {
            file_id: "101".to_owned(),
            file_name: "Movie.2024.mkv".to_owned(),
            is_dir: false,
            size: 100,
            hash: String::new(),
        }],
    );
    dirs.insert(
        "2".to_owned(),
        vec![LibraryFile {
            file_id: "20".to_owned(),
            file_name: "Show (2025) {tmdb-200}".to_owned(),
            is_dir: true,
            size: 0,
            hash: String::new(),
        }],
    );
    dirs.insert(
        "20".to_owned(),
        vec![LibraryFile {
            file_id: "202".to_owned(),
            file_name: "Show.2025.mkv".to_owned(),
            is_dir: false,
            size: 200,
            hash: String::new(),
        }],
    );

    let remote = StubRemote {
        dirs: Arc::new(dirs),
        root_ids: Arc::new(root_ids),
        gate_root: Some(("/v1".to_owned(), entered.clone(), gate.clone())),
    };
    let store = RecordingFileStore::default();
    let notifier_v1 = Arc::new(RecordingNotifier::default());
    let notifier_v2 = Arc::new(RecordingNotifier::default());

    let current_cfg = Arc::new(Mutex::new((
        "/v1".to_owned(),
        SyncStrmConfig {
            local_path: "/local_v1".to_owned(),
            strm_download_url: "http://host/d".to_owned(),
        },
        notifier_v1.clone() as Arc<dyn LibraryUpdateNotifier>,
    )));

    let controller = LibrarySyncController::from_factory({
        let current_cfg = current_cfg.clone();
        let remote = remote.clone();
        let store = store.clone();
        let media_library = media_library.clone();
        let locks = locks.clone();
        move || {
            let (remote_path, cfg, notifier) = current_cfg.lock().unwrap().clone();
            let registry: DriveRegistryHandle = Arc::new(StubRegistry {
                drive: RegisteredDrive {
                    drive_id: "pan123-main".into(),
                    name: "主盘".into(),
                    provider: DriveProviderKind::Pan123,
                    priority: 100,
                    remote_path,
                    capabilities: DriveProviderKind::Pan123.capabilities(),
                    gateway: Arc::new(remote.clone()),
                },
            });
            SyncStrmService::new(
                registry,
                media_library.clone(),
                locks.clone(),
                Arc::new(store.clone()),
                notifier,
                cfg,
            )
        }
    });

    assert!(matches!(
        controller.try_start(SyncTarget::AllEnabled),
        StartSync::Started(_)
    ));
    entered.notified().await;

    // Swap factory config while sync v1 is in-flight
    *current_cfg.lock().unwrap() = (
        "/v2".to_owned(),
        SyncStrmConfig {
            local_path: "/local_v2".to_owned(),
            strm_download_url: "http://host/d".to_owned(),
        },
        notifier_v2.clone() as Arc<dyn LibraryUpdateNotifier>,
    );

    drop(hold);
    while matches!(controller.snapshot(), LibrarySyncState::Running { .. }) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(matches!(
        controller.snapshot(),
        LibrarySyncState::Succeeded { .. }
    ));
    assert_eq!(store.writes.lock().unwrap().len(), 1);
    assert_eq!(
        store.writes.lock().unwrap()[0].0,
        "/local_v1/Movie (2024) {tmdb-100}/Movie.2024.strm"
    );
    assert_eq!(notifier_v1.batches.lock().unwrap().len(), 1);
    assert!(notifier_v2.batches.lock().unwrap().is_empty());

    // Next sync uses v2 snapshot
    assert!(matches!(
        controller.try_start(SyncTarget::AllEnabled),
        StartSync::Started(_)
    ));
    while matches!(controller.snapshot(), LibrarySyncState::Running { .. }) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(store.writes.lock().unwrap().len(), 2);
    assert_eq!(
        store.writes.lock().unwrap()[1].0,
        "/local_v2/Show (2025) {tmdb-200}/Show.2025.strm"
    );
    assert_eq!(notifier_v2.batches.lock().unwrap().len(), 1);
}
