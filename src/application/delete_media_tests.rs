use std::sync::{Arc, Mutex};

use super::*;
use crate::application::ports::{
    FileStore, LocalEntry, MediaDirectoryRecord, NoopLibraryUpdateNotifier,
    library_update::test_support::RecordingLibraryUpdateNotifier,
};
use crate::domain::import::LibraryFile;
use crate::domain::share::FileHash;

#[derive(Clone, Default)]
struct FakeLibraryGateway {
    records: Arc<Vec<MediaDirectoryRecord>>,
    trashed: Arc<Mutex<Vec<Vec<String>>>>,
    root_path: Option<String>,
    root_id: Option<String>,
    children: Arc<std::collections::HashMap<String, Vec<LibraryFile>>>,
    path_lookups: Arc<Mutex<Vec<String>>>,
}

#[async_trait::async_trait]
impl LibraryGateway for FakeLibraryGateway {
    async fn list_library_files(&self, dir_id: &str) -> AppResult<Vec<LibraryFile>> {
        Ok(self.children.get(dir_id).cloned().unwrap_or_default())
    }

    async fn get_library_dir_id_by_path(&self, path: &str) -> AppResult<Option<String>> {
        self.path_lookups.lock().unwrap().push(path.to_owned());
        if self.root_path.as_deref() == Some(path) {
            return Ok(self.root_id.clone());
        }
        Ok(None)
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

    async fn search_media_dirs(&self, _keyword: &str) -> AppResult<Vec<MediaDirectoryRecord>> {
        Ok(self.records.as_ref().clone())
    }
}

#[derive(Clone, Default)]
struct RecordingFileStore {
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
    async fn remove_file_if_exists(&self, _path: &str) -> AppResult<()> {
        Ok(())
    }
    async fn remove_dir_all_if_exists(&self, path: &str) -> AppResult<()> {
        self.removed_dirs.lock().unwrap().push(path.to_owned());
        Ok(())
    }
}

fn local_store(file_store: RecordingFileStore) -> ImportLocalStore {
    ImportLocalStore::new(
        file_store,
        "/remote".into(),
        "/local".into(),
        "http://d".into(),
    )
}

#[tokio::test]
async fn search_candidates_keeps_tmdb_dirs_under_root() {
    let service = DeleteMediaService::new(
        FakeLibraryGateway {
            records: Arc::new(vec![
                MediaDirectoryRecord {
                    dir_id: "1".to_string(),
                    display_name: "Breaking Bad (2008) {tmdb-1396}".to_string(),
                    remote_path: "/remote/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}".to_string(),
                },
                MediaDirectoryRecord {
                    dir_id: "2".to_string(),
                    display_name: "not-media".to_string(),
                    remote_path: "/remote/misc/not-media".to_string(),
                },
                MediaDirectoryRecord {
                    dir_id: "3".to_string(),
                    display_name: "Alien (1979) {tmdb-348}".to_string(),
                    remote_path: "/other/电影/欧美/Alien (1979) {tmdb-348}".to_string(),
                },
            ]),
            ..FakeLibraryGateway::default()
        },
        local_store(RecordingFileStore::default()),
        "/remote".to_string(),
        std::sync::Arc::new(NoopLibraryUpdateNotifier),
    );

    let candidates = service.search_candidates("bad").await.unwrap();

    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].dir_id, "1");
    assert_eq!(
        candidates[0].relative_path,
        "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}"
    );
}

#[tokio::test]
async fn search_candidates_rejects_paths_outside_root_with_same_text_prefix() {
    let service = DeleteMediaService::new(
        FakeLibraryGateway {
            records: Arc::new(vec![MediaDirectoryRecord {
                dir_id: "1".to_string(),
                display_name: "Breaking Bad (2008) {tmdb-1396}".to_string(),
                remote_path: "/remote_backup/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}"
                    .to_string(),
            }]),
            ..FakeLibraryGateway::default()
        },
        local_store(RecordingFileStore::default()),
        "/remote".to_string(),
        std::sync::Arc::new(NoopLibraryUpdateNotifier),
    );

    let candidates = service.search_candidates("bad").await.unwrap();

    assert!(candidates.is_empty());
}

fn dir_file(file_id: &str, file_name: &str) -> LibraryFile {
    LibraryFile {
        file_id: file_id.to_owned(),
        file_name: file_name.to_owned(),
        is_dir: true,
        size: 0,
        hash: String::new(),
    }
}

fn file_entry(file_id: &str, file_name: &str) -> LibraryFile {
    LibraryFile {
        file_id: file_id.to_owned(),
        file_name: file_name.to_owned(),
        is_dir: false,
        size: 10,
        hash: String::new(),
    }
}

fn browse_gateway() -> FakeLibraryGateway {
    let mut children = std::collections::HashMap::new();
    children.insert(
        "1".to_string(),
        vec![
            file_entry("11", "readme.txt"),
            dir_file("3", "电视剧"),
            dir_file("2", "电影"),
        ],
    );
    children.insert(
        "2".to_string(),
        vec![dir_file("21", "欧美"), dir_file("22", "国产")],
    );
    children.insert(
        "21".to_string(),
        vec![
            dir_file("211", "Inception (2010) {tmdb-27205}"),
            file_entry("212", "notes.txt"),
            dir_file("213", "misc"),
        ],
    );
    FakeLibraryGateway {
        root_path: Some("/remote".into()),
        root_id: Some("1".to_string()),
        children: Arc::new(children),
        ..FakeLibraryGateway::default()
    }
}

#[tokio::test]
async fn list_children_resolves_root_path_only_when_parent_id_is_absent() {
    let library = browse_gateway();
    let service = DeleteMediaService::new(
        library.clone(),
        local_store(RecordingFileStore::default()),
        "/remote".to_string(),
        std::sync::Arc::new(NoopLibraryUpdateNotifier),
    );

    let root_entries = service.list_children(None).await.unwrap();
    assert_eq!(
        library.path_lookups.lock().unwrap().as_slice(),
        &["/remote".to_string()]
    );
    assert_eq!(
        root_entries,
        vec![
            MediaDirEntry {
                dir_id: "2".to_string(),
                display_name: "电影".into(),
                deletable: false,
            },
            MediaDirEntry {
                dir_id: "3".to_string(),
                display_name: "电视剧".into(),
                deletable: false,
            },
        ]
    );

    let child_entries = service.list_children(Some("21")).await.unwrap();
    assert_eq!(library.path_lookups.lock().unwrap().len(), 1);
    assert_eq!(
        child_entries,
        vec![
            MediaDirEntry {
                dir_id: "211".to_string(),
                display_name: "Inception (2010) {tmdb-27205}".into(),
                deletable: true,
            },
            MediaDirEntry {
                dir_id: "213".to_string(),
                display_name: "misc".into(),
                deletable: false,
            },
        ]
    );
}

#[tokio::test]
async fn list_children_returns_not_found_when_root_is_missing() {
    let service = DeleteMediaService::new(
        FakeLibraryGateway::default(),
        local_store(RecordingFileStore::default()),
        "/remote".to_string(),
        std::sync::Arc::new(NoopLibraryUpdateNotifier),
    );

    let err = service.list_children(None).await.unwrap_err();
    assert!(matches!(err, AppError::NotFound(_)));
}

#[tokio::test]
async fn delete_dirs_trashes_all_ids_once_and_removes_local_dirs() {
    let library = FakeLibraryGateway::default();
    let file_store = RecordingFileStore::default();
    let notifier = RecordingLibraryUpdateNotifier::default();
    let service = DeleteMediaService::new(
        library.clone(),
        local_store(file_store.clone()),
        "/remote".to_string(),
        std::sync::Arc::new(notifier.clone()),
    );

    service
        .delete_dirs(&[
            MediaDirDeleteItem {
                dir_id: "77".to_string(),
                relative_path: "电影/欧美/Inception (2010) {tmdb-27205}".into(),
            },
            MediaDirDeleteItem {
                dir_id: "88".to_string(),
                relative_path: "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}".into(),
            },
        ])
        .await
        .unwrap();

    assert_eq!(
        library.trashed.lock().unwrap().as_slice(),
        &[vec!["77".to_string(), "88".to_string()]]
    );
    assert_eq!(
        file_store.removed_dirs.lock().unwrap().as_slice(),
        &[
            String::from("/local/电影/欧美/Inception (2010) {tmdb-27205}"),
            String::from("/local/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}"),
        ]
    );
    assert_eq!(
        notifier.batches(),
        vec![vec![
            LibraryMediaUpdate {
                path: "/local/电影/欧美/Inception (2010) {tmdb-27205}".to_string(),
                kind: LibraryMediaUpdateKind::Deleted,
            },
            LibraryMediaUpdate {
                path: "/local/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}".to_string(),
                kind: LibraryMediaUpdateKind::Deleted,
            },
        ]]
    );
}

#[tokio::test]
async fn delete_dirs_succeeds_when_library_notify_fails() {
    let notifier = RecordingLibraryUpdateNotifier::failing();
    let service = DeleteMediaService::new(
        FakeLibraryGateway::default(),
        local_store(RecordingFileStore::default()),
        "/remote".to_string(),
        std::sync::Arc::new(notifier.clone()),
    );

    service
        .delete_dirs(&[MediaDirDeleteItem {
            dir_id: "77".to_string(),
            relative_path: "电影/欧美/Inception (2010) {tmdb-27205}".into(),
        }])
        .await
        .unwrap();
    assert_eq!(notifier.flat_updates().len(), 1);
}

#[tokio::test]
async fn delete_dirs_rejects_empty_items_parent_paths_and_non_media_names() {
    let library = FakeLibraryGateway::default();
    let service = DeleteMediaService::new(
        library.clone(),
        local_store(RecordingFileStore::default()),
        "/remote".to_string(),
        std::sync::Arc::new(NoopLibraryUpdateNotifier),
    );

    let empty = service.delete_dirs(&[]).await.unwrap_err();
    assert!(matches!(empty, AppError::InvalidParameter(_)));

    let parent = service
        .delete_dirs(&[MediaDirDeleteItem {
            dir_id: "2".to_string(),
            relative_path: "电影/../Inception (2010) {tmdb-27205}".into(),
        }])
        .await
        .unwrap_err();
    assert!(matches!(parent, AppError::InvalidParameter(_)));

    let category = service
        .delete_dirs(&[MediaDirDeleteItem {
            dir_id: "2".to_string(),
            relative_path: "电影/欧美".into(),
        }])
        .await
        .unwrap_err();
    assert!(matches!(category, AppError::InvalidParameter(_)));

    assert!(library.trashed.lock().unwrap().is_empty());
}
