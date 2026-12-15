use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use crate::application::ports::{
    LocalEntry, MediaDirectoryRecord, NoopLibraryUpdateNotifier,
    library_update::test_support::RecordingLibraryUpdateNotifier,
};
use crate::domain::import::LibraryFile;
use crate::domain::share::FileHash;

use super::*;

#[derive(Clone, Default)]
struct FakeRemote {
    root_ids: Arc<Mutex<HashMap<String, String>>>,
    dirs: Arc<Mutex<HashMap<String, Vec<LibraryFile>>>>,
    downloads: Arc<Mutex<Vec<(String, String)>>>,
    fail_download: Arc<Mutex<bool>>,
}

#[async_trait::async_trait]
impl LibraryGateway for FakeRemote {
    async fn get_library_dir_id_by_path(&self, path: &str) -> AppResult<Option<String>> {
        Ok(self.root_ids.lock().unwrap().get(path).cloned())
    }

    async fn list_library_files(&self, dir_id: &str) -> AppResult<Vec<LibraryFile>> {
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

    async fn list_library_dir_ids(
        &self,
        _dir_id: &str,
    ) -> AppResult<std::collections::HashMap<String, String>> {
        unimplemented!()
    }

    async fn mkdir_library_dir(
        &self,
        _parent_dir_id: &str,
        _folder_name: &str,
    ) -> AppResult<String> {
        unimplemented!()
    }

    async fn trash_library_files(&self, _file_ids: &[String]) -> AppResult<()> {
        unimplemented!()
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

    async fn search_media_dirs(&self, _keyword: &str) -> AppResult<Vec<MediaDirectoryRecord>> {
        unimplemented!()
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

#[tokio::test]
async fn execute_syncs_expected_files_and_removes_stale_entries() {
    let remote = FakeRemote::default();
    remote
        .root_ids
        .lock()
        .unwrap()
        .insert("/remote".to_string(), "1".to_string());
    remote.dirs.lock().unwrap().insert(
        "1".to_string(),
        vec![
            LibraryFile {
                file_id: "2".to_string(),
                file_name: "show".to_string(),
                is_dir: true,
                size: 0,
                hash: String::new(),
            },
            LibraryFile {
                file_id: "3".to_string(),
                file_name: "Movie.2024.1080p.WEB-DL.mkv".to_string(),
                is_dir: false,
                size: 100,
                hash: String::new(),
            },
        ],
    );
    remote.dirs.lock().unwrap().insert(
        "2".to_string(),
        vec![LibraryFile {
            file_id: "4".to_string(),
            file_name: "《LV1魔王與獨居廢勇者》#7 (簡中字幕)【Ani-One Asia】.zh-Hans.srt"
                .to_string(),
            is_dir: false,
            size: 8,
            hash: String::new(),
        }],
    );

    let file_store = FakeFileStore::default();
    file_store.dirs.lock().unwrap().insert(
        "/local".to_string(),
        vec![
            LocalEntry {
                path: "/local/show".to_string(),
                is_dir: true,
            },
            LocalEntry {
                path: "/local/stale.strm".to_string(),
                is_dir: false,
            },
            LocalEntry {
                path: "/local/obsolete".to_string(),
                is_dir: true,
            },
        ],
    );
    file_store.dirs.lock().unwrap().insert(
        "/local/show".to_string(),
        vec![LocalEntry {
            path: "/local/show/old.srt".to_string(),
            is_dir: false,
        }],
    );
    file_store.dirs.lock().unwrap().insert(
        "/local/obsolete".to_string(),
        vec![LocalEntry {
            path: "/local/obsolete/nested".to_string(),
            is_dir: true,
        }],
    );

    let notifier = RecordingLibraryUpdateNotifier::default();
    let service = SyncStrmService::new(
        remote.clone(),
        file_store.clone(),
        SyncStrmConfig {
            remote_path: "/remote".to_string(),
            local_path: "/local".to_string(),
            strm_download_url: "https://host/d".to_string(),
        },
        Arc::new(notifier.clone()),
    );

    let report = service.execute().await.unwrap();
    assert_eq!(
        report,
        SyncReport {
            created: 2,
            modified: 0,
            deleted: 3,
            unchanged: 0,
        }
    );

    assert_eq!(
        file_store.removed_files.lock().unwrap().as_slice(),
        ["/local/show/old.srt", "/local/stale.strm"]
    );
    assert_eq!(
        file_store.removed_dirs.lock().unwrap().as_slice(),
        ["/local/obsolete"]
    );
    assert_eq!(
        remote.downloads.lock().unwrap().as_slice(),
        [(
            "4".to_string(),
            "/local/show/《LV1魔王與獨居廢勇者》#7 (簡中字幕)【Ani-One Asia】.zh-Hans.srt"
                .to_string(),
        )]
    );
    assert!(
        file_store
            .writes
            .lock()
            .unwrap()
            .iter()
            .any(
                |(path, content)| path == "/local/Movie.2024.1080p.WEB-DL.strm"
                    && content == "https://host/d/remote/Movie.2024.1080p.WEB-DL.mkv?file_id=3"
            )
    );
    assert_eq!(
        notifier.batches(),
        vec![vec![
            LibraryMediaUpdate {
                path: "/local/Movie.2024.1080p.WEB-DL.strm".to_string(),
                kind: LibraryMediaUpdateKind::Created,
            },
            LibraryMediaUpdate {
                path:
                    "/local/show/《LV1魔王與獨居廢勇者》#7 (簡中字幕)【Ani-One Asia】.zh-Hans.srt"
                        .to_string(),
                kind: LibraryMediaUpdateKind::Created,
            },
            LibraryMediaUpdate {
                path: "/local/show/old.srt".to_string(),
                kind: LibraryMediaUpdateKind::Deleted,
            },
            LibraryMediaUpdate {
                path: "/local/stale.strm".to_string(),
                kind: LibraryMediaUpdateKind::Deleted,
            },
            LibraryMediaUpdate {
                path: "/local/obsolete".to_string(),
                kind: LibraryMediaUpdateKind::Deleted,
            },
        ]]
    );
}

#[tokio::test]
async fn execute_returns_not_found_when_remote_root_is_missing() {
    let service = SyncStrmService::new(
        FakeRemote::default(),
        FakeFileStore::default(),
        SyncStrmConfig {
            remote_path: "/missing".to_string(),
            local_path: "/local".to_string(),
            strm_download_url: "https://host/d".to_string(),
        },
        noop_notifier(),
    );

    let error = service.execute().await.unwrap_err();

    assert!(matches!(error, AppError::NotFound(message) if message.contains("/missing")));
}

#[tokio::test]
async fn execute_skips_when_existing_strm_and_subtitle_are_current() {
    let remote = FakeRemote::default();
    remote
        .root_ids
        .lock()
        .unwrap()
        .insert("/remote".to_string(), "1".to_string());
    remote.dirs.lock().unwrap().insert(
        "1".to_string(),
        vec![
            LibraryFile {
                file_id: "3".to_string(),
                file_name: "Movie.2024.1080p.WEB-DL.mkv".to_string(),
                is_dir: false,
                size: 100,
                hash: String::new(),
            },
            LibraryFile {
                file_id: "4".to_string(),
                file_name: "Movie.2024.1080p.WEB-DL.zh.srt".to_string(),
                is_dir: false,
                size: 8,
                hash: String::new(),
            },
        ],
    );

    let file_store = FakeFileStore::default();
    file_store.strings.lock().unwrap().insert(
        "/local/Movie.2024.1080p.WEB-DL.strm".to_string(),
        "https://host/d/remote/Movie.2024.1080p.WEB-DL.mkv?file_id=3".to_string(),
    );
    file_store
        .sizes
        .lock()
        .unwrap()
        .insert("/local/Movie.2024.1080p.WEB-DL.zh.srt".to_string(), 8);

    let notifier = RecordingLibraryUpdateNotifier::default();
    let service = SyncStrmService::new(
        remote.clone(),
        file_store.clone(),
        SyncStrmConfig {
            remote_path: "/remote".to_string(),
            local_path: "/local".to_string(),
            strm_download_url: "https://host/d".to_string(),
        },
        Arc::new(notifier.clone()),
    );

    let report = service.execute().await.unwrap();
    assert_eq!(
        report,
        SyncReport {
            created: 0,
            modified: 0,
            deleted: 0,
            unchanged: 2,
        }
    );

    assert!(file_store.writes.lock().unwrap().is_empty());
    assert!(file_store.ensured.lock().unwrap().is_empty());
    assert!(remote.downloads.lock().unwrap().is_empty());
    assert!(notifier.batches().is_empty());
}

#[tokio::test]
async fn execute_propagates_download_failure() {
    let remote = FakeRemote::default();
    remote
        .root_ids
        .lock()
        .unwrap()
        .insert("/remote".to_string(), "1".to_string());
    remote.dirs.lock().unwrap().insert(
        "1".to_string(),
        vec![LibraryFile {
            file_id: "4".to_string(),
            file_name: "Movie.2024.1080p.WEB-DL.zh.srt".to_string(),
            is_dir: false,
            size: 8,
            hash: String::new(),
        }],
    );
    *remote.fail_download.lock().unwrap() = true;

    let service = SyncStrmService::new(
        remote,
        FakeFileStore::default(),
        SyncStrmConfig {
            remote_path: "/remote".to_string(),
            local_path: "/local".to_string(),
            strm_download_url: "https://host/d".to_string(),
        },
        noop_notifier(),
    );

    let error = service.execute().await.unwrap_err();

    assert!(
        matches!(error, AppError::ExternalService(message, _) if message.contains("download failed"))
    );
}

#[tokio::test]
async fn execute_propagates_write_failure() {
    let remote = FakeRemote::default();
    remote
        .root_ids
        .lock()
        .unwrap()
        .insert("/remote".to_string(), "1".to_string());
    remote.dirs.lock().unwrap().insert(
        "1".to_string(),
        vec![LibraryFile {
            file_id: "3".to_string(),
            file_name: "Movie.2024.1080p.WEB-DL.mkv".to_string(),
            is_dir: false,
            size: 100,
            hash: String::new(),
        }],
    );

    let file_store = FakeFileStore::default();
    *file_store.fail_write.lock().unwrap() = true;

    let service = SyncStrmService::new(
        remote,
        file_store,
        SyncStrmConfig {
            remote_path: "/remote".to_string(),
            local_path: "/local".to_string(),
            strm_download_url: "https://host/d".to_string(),
        },
        noop_notifier(),
    );

    let error = service.execute().await.unwrap_err();

    assert!(matches!(error, AppError::Internal(message) if message.contains("write failed")));
}

#[tokio::test]
async fn execute_propagates_stale_directory_removal_failure() {
    let remote = FakeRemote::default();
    remote
        .root_ids
        .lock()
        .unwrap()
        .insert("/remote".to_string(), "1".to_string());
    remote
        .dirs
        .lock()
        .unwrap()
        .insert("1".to_string(), Vec::new());

    let file_store = FakeFileStore::default();
    file_store.dirs.lock().unwrap().insert(
        "/local".to_string(),
        vec![LocalEntry {
            path: "/local/obsolete".to_string(),
            is_dir: true,
        }],
    );
    *file_store.fail_remove_dir.lock().unwrap() = true;

    let service = SyncStrmService::new(
        remote,
        file_store,
        SyncStrmConfig {
            remote_path: "/remote".to_string(),
            local_path: "/local".to_string(),
            strm_download_url: "https://host/d".to_string(),
        },
        noop_notifier(),
    );

    let error = service.execute().await.unwrap_err();

    assert!(matches!(error, AppError::Internal(message) if message.contains("remove dir failed")));
}

#[tokio::test]
async fn execute_notifies_modified_strm_and_subtitle() {
    let remote = FakeRemote::default();
    remote
        .root_ids
        .lock()
        .unwrap()
        .insert("/remote".to_string(), "1".to_string());
    remote.dirs.lock().unwrap().insert(
        "1".to_string(),
        vec![
            LibraryFile {
                file_id: "3".to_string(),
                file_name: "Movie.2024.1080p.WEB-DL.mkv".to_string(),
                is_dir: false,
                size: 100,
                hash: String::new(),
            },
            LibraryFile {
                file_id: "4".to_string(),
                file_name: "Movie.2024.1080p.WEB-DL.zh.srt".to_string(),
                is_dir: false,
                size: 8,
                hash: String::new(),
            },
        ],
    );

    let file_store = FakeFileStore::default();
    file_store.strings.lock().unwrap().insert(
        "/local/Movie.2024.1080p.WEB-DL.strm".to_string(),
        "stale-url".to_string(),
    );
    file_store
        .sizes
        .lock()
        .unwrap()
        .insert("/local/Movie.2024.1080p.WEB-DL.zh.srt".to_string(), 1);

    let notifier = RecordingLibraryUpdateNotifier::default();
    let service = SyncStrmService::new(
        remote,
        file_store,
        SyncStrmConfig {
            remote_path: "/remote".to_string(),
            local_path: "/local".to_string(),
            strm_download_url: "https://host/d".to_string(),
        },
        Arc::new(notifier.clone()),
    );

    let report = service.execute().await.unwrap();
    assert_eq!(
        report,
        SyncReport {
            created: 0,
            modified: 2,
            deleted: 0,
            unchanged: 0,
        }
    );

    assert_eq!(
        notifier.flat_updates(),
        vec![
            LibraryMediaUpdate {
                path: "/local/Movie.2024.1080p.WEB-DL.strm".to_string(),
                kind: LibraryMediaUpdateKind::Modified,
            },
            LibraryMediaUpdate {
                path: "/local/Movie.2024.1080p.WEB-DL.zh.srt".to_string(),
                kind: LibraryMediaUpdateKind::Modified,
            },
        ]
    );
}

#[tokio::test]
async fn execute_succeeds_when_library_notify_fails() {
    let remote = FakeRemote::default();
    remote
        .root_ids
        .lock()
        .unwrap()
        .insert("/remote".to_string(), "1".to_string());
    remote.dirs.lock().unwrap().insert(
        "1".to_string(),
        vec![LibraryFile {
            file_id: "3".to_string(),
            file_name: "Movie.2024.1080p.WEB-DL.mkv".to_string(),
            is_dir: false,
            size: 100,
            hash: String::new(),
        }],
    );

    let notifier = RecordingLibraryUpdateNotifier::failing();
    let service = SyncStrmService::new(
        remote,
        FakeFileStore::default(),
        SyncStrmConfig {
            remote_path: "/remote".to_string(),
            local_path: "/local".to_string(),
            strm_download_url: "https://host/d".to_string(),
        },
        Arc::new(notifier.clone()),
    );

    let report = service.execute().await.unwrap();
    assert_eq!(
        report,
        SyncReport {
            created: 1,
            modified: 0,
            deleted: 0,
            unchanged: 0,
        }
    );
    assert_eq!(notifier.flat_updates().len(), 1);
}

#[test]
fn build_media_file_strm_url_preserves_logical_path_suffix() {
    let service = SyncStrmService::new(
        FakeRemote::default(),
        FakeFileStore::default(),
        SyncStrmConfig {
            remote_path: "/remote".to_string(),
            local_path: "/local".to_string(),
            strm_download_url: "https://host/d".to_string(),
        },
        Arc::new(RecordingLibraryUpdateNotifier::default()),
    );

    let url = service.build_media_file_strm_url("电影/欧美/Inception.2010.mkv", 88);
    assert_eq!(
        url,
        "https://host/d/电影/欧美/Inception.2010.mkv?media_file_id=88"
    );
    assert_eq!(
        crate::domain::library::parse_strm_target(&url),
        Some(crate::domain::library::StrmTarget::MediaFile {
            library_file_id: 88
        })
    );
}
