use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use crate::{
    application::{
        library_locks::LibraryLockCoordinator,
        ports::{
            DriveRegistry, DriveRegistryHandle, FileStore, LibraryGateway,
            LibraryUpdateNotifierHandle, LocalEntry, MediaLibraryRepo, MediaLibraryRepository,
            NoopLibraryUpdateNotifier, RegisteredDrive,
            library_update::test_support::RecordingLibraryUpdateNotifier,
            media_library::test_support::InMemoryMediaLibraryRepo,
        },
    },
    domain::{
        drive::DriveProviderKind, import::LibraryFile, library::parse_strm_target, share::FileHash,
    },
    error::{AppError, AppResult},
};

use super::*;

#[derive(Clone, Default)]
struct FakeRemote {
    root_ids: Arc<Mutex<HashMap<String, String>>>,
    dirs: Arc<Mutex<HashMap<String, Vec<LibraryFile>>>>,
    downloads: Arc<Mutex<Vec<(String, String)>>>,
    trashed: Arc<Mutex<Vec<Vec<String>>>>,
    fail_download: Arc<Mutex<bool>>,
    fail_list: Arc<Mutex<Option<AppError>>>,
}

#[async_trait::async_trait]
impl LibraryGateway for FakeRemote {
    async fn get_library_dir_id_by_path(&self, path: &str) -> AppResult<Option<String>> {
        if let Some(err) = self.fail_list.lock().unwrap().clone() {
            return Err(err);
        }
        Ok(self.root_ids.lock().unwrap().get(path).cloned())
    }

    async fn list_library_files(&self, dir_id: &str) -> AppResult<Vec<LibraryFile>> {
        if let Some(err) = self.fail_list.lock().unwrap().clone() {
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

    async fn download_library_file(&self, file_id: &str, local_path: &str) -> AppResult<()> {
        if *self.fail_download.lock().unwrap() {
            return Err(AppError::ExternalService(
                "download failed".to_string(),
                false,
            ));
        }
        self.downloads
            .lock()
            .unwrap()
            .push((file_id.to_owned(), local_path.to_string()));
        Ok(())
    }
}

#[derive(Clone)]
struct FakeDriveSpec {
    drive_id: String,
    name: String,
    priority: i32,
    enabled: bool,
    remote_path: String,
    remote: FakeRemote,
}

#[derive(Clone, Default)]
struct FakeDriveRegistry {
    drives: Arc<Mutex<Vec<FakeDriveSpec>>>,
}

impl FakeDriveRegistry {
    fn add_drive(&self, spec: FakeDriveSpec) {
        self.drives.lock().unwrap().push(spec);
    }

    fn to_registered(spec: &FakeDriveSpec) -> RegisteredDrive {
        RegisteredDrive {
            drive_id: spec.drive_id.clone(),
            name: spec.name.clone(),
            provider: DriveProviderKind::Pan123,
            priority: spec.priority,
            remote_path: spec.remote_path.clone(),
            capabilities: DriveProviderKind::Pan123.capabilities(),
            gateway: Arc::new(spec.remote.clone()),
        }
    }
}

impl DriveRegistry for FakeDriveRegistry {
    fn list_enabled_drives(&self) -> Vec<RegisteredDrive> {
        let drives = self.drives.lock().unwrap();
        let mut indexed: Vec<(usize, &FakeDriveSpec)> = drives
            .iter()
            .enumerate()
            .filter(|(_, d)| d.enabled)
            .collect();
        indexed.sort_by(|(ia, a), (ib, b)| b.priority.cmp(&a.priority).then_with(|| ia.cmp(ib)));
        indexed
            .into_iter()
            .map(|(_, spec)| Self::to_registered(spec))
            .collect()
    }

    fn get_drive(&self, drive_id: &str) -> Option<RegisteredDrive> {
        self.drives
            .lock()
            .unwrap()
            .iter()
            .find(|d| d.drive_id == drive_id)
            .map(Self::to_registered)
    }
}

#[derive(Clone, Default)]
struct FakeFileStore {
    strings: Arc<Mutex<HashMap<String, String>>>,
    sizes: Arc<Mutex<HashMap<String, u64>>>,
    dirs: Arc<Mutex<HashMap<String, Vec<LocalEntry>>>>,
    ensured: Arc<Mutex<Vec<String>>>,
    writes: Arc<Mutex<Vec<(String, String)>>>,
    removed_files: Arc<Mutex<Vec<String>>>,
    removed_dirs: Arc<Mutex<Vec<String>>>,
    fail_write: Arc<Mutex<bool>>,
    fail_remove_dir: Arc<Mutex<bool>>,
}

#[async_trait::async_trait]
impl FileStore for FakeFileStore {
    async fn read_to_string_if_exists(&self, path: &str) -> AppResult<Option<String>> {
        Ok(self.strings.lock().unwrap().get(path).cloned())
    }

    async fn metadata_len_if_exists(&self, path: &str) -> AppResult<Option<u64>> {
        Ok(self.sizes.lock().unwrap().get(path).copied())
    }

    async fn ensure_parent_dir(&self, path: &str) -> AppResult<()> {
        self.ensured.lock().unwrap().push(path.to_string());
        Ok(())
    }

    async fn write(&self, path: &str, content: &[u8]) -> AppResult<()> {
        if *self.fail_write.lock().unwrap() {
            return Err(AppError::Internal("write failed".to_string()));
        }
        let text = String::from_utf8(content.to_vec()).unwrap();
        self.writes
            .lock()
            .unwrap()
            .push((path.to_string(), text.clone()));
        self.strings.lock().unwrap().insert(path.to_string(), text);
        Ok(())
    }

    async fn read_dir(&self, path: &str) -> AppResult<Vec<LocalEntry>> {
        Ok(self
            .dirs
            .lock()
            .unwrap()
            .get(path)
            .cloned()
            .unwrap_or_default())
    }

    async fn remove_file(&self, path: &str) -> AppResult<()> {
        self.removed_files.lock().unwrap().push(path.to_string());
        Ok(())
    }

    async fn remove_dir_all(&self, path: &str) -> AppResult<()> {
        if *self.fail_remove_dir.lock().unwrap() {
            return Err(AppError::Internal("remove dir failed".to_string()));
        }
        self.removed_dirs.lock().unwrap().push(path.to_string());
        Ok(())
    }

    async fn remove_file_if_exists(&self, path: &str) -> AppResult<()> {
        self.remove_file(path).await
    }

    async fn remove_dir_all_if_exists(&self, path: &str) -> AppResult<()> {
        self.remove_dir_all(path).await
    }
}

fn noop_notifier() -> LibraryUpdateNotifierHandle {
    Arc::new(NoopLibraryUpdateNotifier)
}

fn build_service(
    registry: FakeDriveRegistry,
    repo: InMemoryMediaLibraryRepo,
    file_store: FakeFileStore,
    notifier: LibraryUpdateNotifierHandle,
) -> SyncStrmService {
    SyncStrmService::new(
        Arc::new(registry) as DriveRegistryHandle,
        Arc::new(repo) as MediaLibraryRepo,
        LibraryLockCoordinator::new(),
        Arc::new(file_store),
        notifier,
        SyncStrmConfig {
            local_path: "/local".to_string(),
            strm_download_url: "https://host/d".to_string(),
        },
    )
}

#[tokio::test]
async fn execute_syncs_local_id_strm_rewrites_legacy_and_cleans_stale() {
    let remote = FakeRemote::default();
    remote
        .root_ids
        .lock()
        .unwrap()
        .insert("/remote".into(), "1".into());
    remote.dirs.lock().unwrap().insert(
        "1".into(),
        vec![
            LibraryFile {
                file_id: "2".into(),
                file_name: "电影".into(),
                is_dir: true,
                size: 0,
                hash: String::new(),
                provider_meta_json: None,
            },
            LibraryFile {
                file_id: "99".into(),
                file_name: "Unmatched.Video.mkv".into(),
                is_dir: false,
                size: 10,
                hash: String::new(),
                provider_meta_json: None,
            },
        ],
    );
    remote.dirs.lock().unwrap().insert(
        "2".into(),
        vec![LibraryFile {
            file_id: "3".into(),
            file_name: "Inception (2010) {tmdb-27205}".into(),
            is_dir: true,
            size: 0,
            hash: String::new(),
            provider_meta_json: None,
        }],
    );
    remote.dirs.lock().unwrap().insert(
        "3".into(),
        vec![
            LibraryFile {
                file_id: "10".into(),
                file_name: "Inception.2010.1080p.WEB-DL.mkv".into(),
                is_dir: false,
                size: 1000,
                hash: "e10".into(),
                provider_meta_json: None,
            },
            LibraryFile {
                file_id: "11".into(),
                file_name: "Inception.2010.zh-Hans.srt".into(),
                is_dir: false,
                size: 80,
                hash: "e11".into(),
                provider_meta_json: None,
            },
        ],
    );

    let file_store = FakeFileStore::default();
    // Pre-seed legacy `?file_id=` .strm plus stale file & dir
    file_store.strings.lock().unwrap().insert(
        "/local/电影/Inception (2010) {tmdb-27205}/Inception.2010.1080p.WEB-DL.strm".into(),
        "https://host/d/remote/电影/Inception (2010) {tmdb-27205}/Inception.2010.1080p.WEB-DL.mkv?file_id=10".into(),
    );
    file_store.dirs.lock().unwrap().insert(
        "/local".into(),
        vec![
            LocalEntry {
                path: "/local/电影".into(),
                is_dir: true,
            },
            LocalEntry {
                path: "/local/stale.strm".into(),
                is_dir: false,
            },
            LocalEntry {
                path: "/local/obsolete".into(),
                is_dir: true,
            },
        ],
    );
    file_store.dirs.lock().unwrap().insert(
        "/local/电影".into(),
        vec![LocalEntry {
            path: "/local/电影/Inception (2010) {tmdb-27205}".into(),
            is_dir: true,
        }],
    );
    file_store.dirs.lock().unwrap().insert(
        "/local/电影/Inception (2010) {tmdb-27205}".into(),
        vec![LocalEntry {
            path: "/local/电影/Inception (2010) {tmdb-27205}/old.srt".into(),
            is_dir: false,
        }],
    );

    let registry = FakeDriveRegistry::default();
    registry.add_drive(FakeDriveSpec {
        drive_id: "pan123-main".into(),
        name: "主盘".into(),
        priority: 100,
        enabled: true,
        remote_path: "/remote".into(),
        remote: remote.clone(),
    });
    let repo = InMemoryMediaLibraryRepo::default();
    let notifier = RecordingLibraryUpdateNotifier::default();
    let service = build_service(
        registry,
        repo.clone(),
        file_store.clone(),
        Arc::new(notifier.clone()),
    );

    let report = service.execute().await.unwrap();
    assert_eq!(report.created, 1); // subtitle
    assert_eq!(report.modified, 1); // legacy strm rewritten
    assert_eq!(report.deleted, 3); // old.srt, stale.strm, obsolete dir
    assert_eq!(report.unchanged, 0);
    assert_eq!(report.skipped_unmatched, 1);
    assert_eq!(report.conflict_count, 0);
    assert!(remote.trashed.lock().unwrap().is_empty());

    let lf_id = repo.list_all_library_files().await.unwrap()[0]
        .library_file
        .id;
    let written_strm = file_store
        .strings
        .lock()
        .unwrap()
        .get("/local/电影/Inception (2010) {tmdb-27205}/Inception.2010.1080p.WEB-DL.strm")
        .unwrap()
        .clone();
    assert_eq!(
        written_strm,
        format!(
            "https://host/d/电影/Inception (2010) {{tmdb-27205}}/Inception.2010.1080p.WEB-DL.mkv?media_file_id={lf_id}"
        )
    );
    assert_eq!(
        remote.downloads.lock().unwrap().as_slice(),
        [(
            "11".to_string(),
            "/local/电影/Inception (2010) {tmdb-27205}/Inception.2010.zh-Hans.srt".to_string(),
        )]
    );
    assert_eq!(notifier.batches().len(), 1);
}

#[tokio::test]
async fn execute_returns_not_found_when_remote_root_is_missing() {
    let registry = FakeDriveRegistry::default();
    registry.add_drive(FakeDriveSpec {
        drive_id: "pan123-main".into(),
        name: "主盘".into(),
        priority: 100,
        enabled: true,
        remote_path: "/missing".into(),
        remote: FakeRemote::default(),
    });
    let service = build_service(
        registry,
        InMemoryMediaLibraryRepo::default(),
        FakeFileStore::default(),
        noop_notifier(),
    );

    let error = service.execute().await.unwrap_err();
    assert!(matches!(error, AppError::NotFound(msg) if msg.contains("/missing")));
}

#[tokio::test]
async fn execute_skips_when_existing_strm_and_subtitle_are_current() {
    let remote = FakeRemote::default();
    remote
        .root_ids
        .lock()
        .unwrap()
        .insert("/remote".into(), "1".into());
    remote.dirs.lock().unwrap().insert(
        "1".into(),
        vec![LibraryFile {
            file_id: "2".into(),
            file_name: "Inception (2010) {tmdb-27205}".into(),
            is_dir: true,
            size: 0,
            hash: String::new(),
            provider_meta_json: None,
        }],
    );
    remote.dirs.lock().unwrap().insert(
        "2".into(),
        vec![
            LibraryFile {
                file_id: "10".into(),
                file_name: "Inception.2010.mkv".into(),
                is_dir: false,
                size: 1000,
                hash: String::new(),
                provider_meta_json: None,
            },
            LibraryFile {
                file_id: "11".into(),
                file_name: "Inception.2010.zh.srt".into(),
                is_dir: false,
                size: 8,
                hash: String::new(),
                provider_meta_json: None,
            },
        ],
    );

    let registry = FakeDriveRegistry::default();
    registry.add_drive(FakeDriveSpec {
        drive_id: "pan123-main".into(),
        name: "主盘".into(),
        priority: 100,
        enabled: true,
        remote_path: "/remote".into(),
        remote: remote.clone(),
    });
    let file_store = FakeFileStore::default();
    let notifier = RecordingLibraryUpdateNotifier::default();
    let service = build_service(
        registry,
        InMemoryMediaLibraryRepo::default(),
        file_store.clone(),
        Arc::new(notifier.clone()),
    );

    // First sync writes local files.
    let first = service.execute().await.unwrap();
    assert_eq!(first.created, 2);
    file_store.writes.lock().unwrap().clear();
    file_store.ensured.lock().unwrap().clear();
    remote.downloads.lock().unwrap().clear();
    file_store.sizes.lock().unwrap().insert(
        "/local/Inception (2010) {tmdb-27205}/Inception.2010.zh.srt".into(),
        8,
    );

    // Second sync is a complete no-op.
    let second = service.execute().await.unwrap();
    assert_eq!(second.unchanged, 2);
    assert_eq!(second.created, 0);
    assert_eq!(second.modified, 0);
    assert_eq!(second.deleted, 0);
    assert!(file_store.writes.lock().unwrap().is_empty());
    assert!(remote.downloads.lock().unwrap().is_empty());
    assert_eq!(notifier.batches().len(), 1);
}

#[tokio::test]
async fn execute_propagates_download_write_and_dir_errors_and_handles_notify_failure() {
    let make_remote = || {
        let remote = FakeRemote::default();
        remote
            .root_ids
            .lock()
            .unwrap()
            .insert("/remote".into(), "1".into());
        remote.dirs.lock().unwrap().insert(
            "1".into(),
            vec![LibraryFile {
                file_id: "2".into(),
                file_name: "Inception (2010) {tmdb-27205}".into(),
                is_dir: true,
                size: 0,
                hash: String::new(),
                provider_meta_json: None,
            }],
        );
        remote.dirs.lock().unwrap().insert(
            "2".into(),
            vec![
                LibraryFile {
                    file_id: "10".into(),
                    file_name: "Inception.2010.mkv".into(),
                    is_dir: false,
                    size: 1000,
                    hash: String::new(),
                    provider_meta_json: None,
                },
                LibraryFile {
                    file_id: "11".into(),
                    file_name: "Inception.2010.zh.srt".into(),
                    is_dir: false,
                    size: 8,
                    hash: String::new(),
                    provider_meta_json: None,
                },
            ],
        );
        remote
    };

    // Download failure
    let remote = make_remote();
    *remote.fail_download.lock().unwrap() = true;
    let reg = FakeDriveRegistry::default();
    reg.add_drive(FakeDriveSpec {
        drive_id: "d1".into(),
        name: "D1".into(),
        priority: 100,
        enabled: true,
        remote_path: "/remote".into(),
        remote,
    });
    let err = build_service(
        reg,
        InMemoryMediaLibraryRepo::default(),
        FakeFileStore::default(),
        noop_notifier(),
    )
    .execute()
    .await
    .unwrap_err();
    assert!(matches!(err, AppError::ExternalService(msg, _) if msg.contains("download failed")));

    // Write failure
    let reg = FakeDriveRegistry::default();
    reg.add_drive(FakeDriveSpec {
        drive_id: "d1".into(),
        name: "D1".into(),
        priority: 100,
        enabled: true,
        remote_path: "/remote".into(),
        remote: make_remote(),
    });
    let fs = FakeFileStore::default();
    *fs.fail_write.lock().unwrap() = true;
    let err = build_service(
        reg,
        InMemoryMediaLibraryRepo::default(),
        fs,
        noop_notifier(),
    )
    .execute()
    .await
    .unwrap_err();
    assert!(matches!(err, AppError::Internal(msg) if msg.contains("write failed")));

    // Notify failure does not fail execute()
    let reg = FakeDriveRegistry::default();
    reg.add_drive(FakeDriveSpec {
        drive_id: "d1".into(),
        name: "D1".into(),
        priority: 100,
        enabled: true,
        remote_path: "/remote".into(),
        remote: make_remote(),
    });
    let notifier = RecordingLibraryUpdateNotifier::failing();
    let report = build_service(
        reg,
        InMemoryMediaLibraryRepo::default(),
        FakeFileStore::default(),
        Arc::new(notifier.clone()),
    )
    .execute()
    .await
    .unwrap();
    assert_eq!(report.created, 2);
    assert_eq!(notifier.flat_updates().len(), 2);
}

#[tokio::test]
async fn execute_target_drive_validates_unknown_and_disabled() {
    let reg = FakeDriveRegistry::default();
    reg.add_drive(FakeDriveSpec {
        drive_id: "disabled-drive".into(),
        name: "Disabled".into(),
        priority: 10,
        enabled: false,
        remote_path: "/remote".into(),
        remote: FakeRemote::default(),
    });
    let service = build_service(
        reg,
        InMemoryMediaLibraryRepo::default(),
        FakeFileStore::default(),
        noop_notifier(),
    );

    let not_found = service
        .execute_target(SyncTarget::Drive("missing".into()))
        .await
        .unwrap_err();
    assert!(matches!(not_found, AppError::NotFound(_)));

    let disabled = service
        .execute_target(SyncTarget::Drive("disabled-drive".into()))
        .await
        .unwrap_err();
    assert!(matches!(disabled, AppError::InvalidParameter(_)));
}

#[test]
fn build_media_file_strm_url_preserves_logical_path_suffix() {
    let service = build_service(
        FakeDriveRegistry::default(),
        InMemoryMediaLibraryRepo::default(),
        FakeFileStore::default(),
        noop_notifier(),
    );

    let url = service.build_media_file_strm_url("电影/欧美/Inception.2010.mkv", 88);
    assert_eq!(
        url,
        "https://host/d/电影/欧美/Inception.2010.mkv?media_file_id=88"
    );
    assert_eq!(
        parse_strm_target(&url),
        Some(crate::domain::library::StrmTarget::MediaFile {
            library_file_id: 88
        })
    );
}

#[tokio::test]
async fn execute_persists_provider_meta_json_from_library_files() {
    let remote = FakeRemote::default();
    remote
        .root_ids
        .lock()
        .unwrap()
        .insert("/remote".into(), "0".into());
    remote.dirs.lock().unwrap().insert(
        "0".into(),
        vec![LibraryFile {
            file_id: "501".into(),
            file_name: "电影".into(),
            is_dir: true,
            size: 0,
            hash: String::new(),
            provider_meta_json: None,
        }],
    );
    remote.dirs.lock().unwrap().insert(
        "501".into(),
        vec![LibraryFile {
            file_id: "502".into(),
            file_name: "欧美".into(),
            is_dir: true,
            size: 0,
            hash: String::new(),
            provider_meta_json: None,
        }],
    );
    remote.dirs.lock().unwrap().insert(
        "502".into(),
        vec![LibraryFile {
            file_id: "503".into(),
            file_name: "Inception (2010) {tmdb-27205}".into(),
            is_dir: true,
            size: 0,
            hash: String::new(),
            provider_meta_json: None,
        }],
    );
    remote.dirs.lock().unwrap().insert(
        "503".into(),
        vec![LibraryFile {
            file_id: "f-115-1".into(),
            file_name: "Inception.2010.mkv".into(),
            is_dir: false,
            size: 4096,
            hash: "0123456789abcdef0123456789abcdef01234567".into(),
            provider_meta_json: Some(r#"{"pickcode":"pc-sync-1"}"#.into()),
        }],
    );

    let reg = FakeDriveRegistry::default();
    reg.add_drive(FakeDriveSpec {
        drive_id: "pan115-sync".into(),
        name: "115".into(),
        priority: 100,
        enabled: true,
        remote_path: "/remote".into(),
        remote,
    });
    let repo = InMemoryMediaLibraryRepo::default();
    let report = build_service(reg, repo.clone(), FakeFileStore::default(), noop_notifier())
        .execute()
        .await
        .unwrap();

    assert_eq!(report.created, 1);
    let drive_files = repo.list_drive_files_by_drive("pan115-sync").await.unwrap();
    let saved_video = drive_files
        .iter()
        .find(|f| f.remote_file_id == "f-115-1")
        .unwrap();
    assert_eq!(
        saved_video.provider_meta_json.as_deref(),
        Some(r#"{"pickcode":"pc-sync-1"}"#)
    );
}

#[tokio::test]
async fn execute_target_persists_per_drive_sync_state_and_retains_other_drives() {
    let remote_a = FakeRemote::default();
    remote_a
        .root_ids
        .lock()
        .unwrap()
        .insert("/remote_a".into(), "a0".into());
    remote_a.dirs.lock().unwrap().insert(
        "a0".into(),
        vec![LibraryFile {
            file_id: "a1".into(),
            file_name: "Inception (2010) {tmdb-27205}".into(),
            is_dir: true,
            size: 0,
            hash: String::new(),
            provider_meta_json: None,
        }],
    );
    remote_a.dirs.lock().unwrap().insert(
        "a1".into(),
        vec![LibraryFile {
            file_id: "a2".into(),
            file_name: "Inception.2010.mkv".into(),
            is_dir: false,
            size: 1000,
            hash: String::new(),
            provider_meta_json: None,
        }],
    );

    let remote_b = FakeRemote::default();
    remote_b
        .root_ids
        .lock()
        .unwrap()
        .insert("/remote_b".into(), "b0".into());
    remote_b.dirs.lock().unwrap().insert("b0".into(), vec![]);

    let reg = FakeDriveRegistry::default();
    reg.add_drive(FakeDriveSpec {
        drive_id: "drive-a".into(),
        name: "A".into(),
        priority: 100,
        enabled: true,
        remote_path: "/remote_a".into(),
        remote: remote_a.clone(),
    });
    reg.add_drive(FakeDriveSpec {
        drive_id: "drive-b".into(),
        name: "B".into(),
        priority: 50,
        enabled: true,
        remote_path: "/remote_b".into(),
        remote: remote_b.clone(),
    });
    let repo = InMemoryMediaLibraryRepo::default();
    let svc = build_service(
        reg.clone(),
        repo.clone(),
        FakeFileStore::default(),
        noop_notifier(),
    );

    // 1. Full sync persists both drives.
    let report = svc.execute().await.unwrap();
    assert_eq!(report.drives[0].scanned_files, 1);
    assert_eq!(report.drives[0].scanned_dirs, 2);
    assert_eq!(report.drives[0].upserted_files, 3);
    let states = repo.list_drive_sync_states().await.unwrap();
    assert_eq!(states.len(), 2);

    let first_b = states
        .iter()
        .find(|s| s.drive_id == "drive-b")
        .unwrap()
        .clone();

    // 2. Targeted single-drive sync on drive-a fails; drive-b keeps previous Succeeded state.
    *remote_a.fail_list.lock().unwrap() = Some(AppError::Network("timeout".into(), true));
    let err = svc
        .execute_target(SyncTarget::Drive("drive-a".into()))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("timeout"));

    let states_after = repo.list_drive_sync_states().await.unwrap();
    let after_a = states_after
        .iter()
        .find(|s| s.drive_id == "drive-a")
        .unwrap();
    let after_b = states_after
        .iter()
        .find(|s| s.drive_id == "drive-b")
        .unwrap();
    assert_eq!(
        after_a.status,
        crate::application::ports::PersistedDriveSyncStatus::Failed
    );
    assert!(after_a.error.as_deref().unwrap().contains("timeout"));
    assert_eq!(after_b.status, first_b.status);
    assert_eq!(after_b.finished_at, first_b.finished_at);
}
