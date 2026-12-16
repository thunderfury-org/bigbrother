use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, Mutex},
};

use chrono::Utc;

use crate::{
    application::{
        library_locks::LibraryLockCoordinator,
        ports::{
            CommitLibraryFileInput, CommitLibraryFileResult, DriveDirInput, DriveFileRecord,
            DriveFileSyncState, DriveFileUpsert, DriveRegistry, DriveRegistryHandle, FileStore,
            LibraryFileRecord, LibraryFileWithDriveRecord, LibraryGateway,
            LibraryUpdateNotifierHandle, LocalEntry, MediaItemRecord, MediaItemSummary,
            MediaItemTree, MediaLibraryRepo, MediaLibraryRepository, NoopLibraryUpdateNotifier,
            ReconcileInventoryResult, RegisteredDrive,
            library_update::test_support::RecordingLibraryUpdateNotifier,
        },
    },
    domain::{
        drive::DriveProviderKind,
        import::LibraryFile,
        library::{LibraryFileRole, parse_strm_target},
        media::MediaType,
        share::FileHash,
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

#[derive(Default)]
struct MemoryRepoState {
    next_id: i64,
    drive_files: BTreeMap<i64, DriveFileRecord>,
    library_files: BTreeMap<i64, LibraryFileWithDriveRecord>,
}

#[derive(Clone)]
struct InMemoryMediaLibraryRepo {
    state: Arc<Mutex<MemoryRepoState>>,
}

impl Default for InMemoryMediaLibraryRepo {
    fn default() -> Self {
        Self {
            state: Arc::new(Mutex::new(MemoryRepoState {
                next_id: 1,
                drive_files: BTreeMap::new(),
                library_files: BTreeMap::new(),
            })),
        }
    }
}

#[async_trait::async_trait]
impl MediaLibraryRepository for InMemoryMediaLibraryRepo {
    async fn get_library_file_with_drive_file(
        &self,
        library_file_id: i64,
    ) -> AppResult<Option<LibraryFileWithDriveRecord>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .library_files
            .get(&library_file_id)
            .cloned())
    }

    async fn find_drive_file_by_remote_id(
        &self,
        drive_id: &str,
        remote_file_id: &str,
    ) -> AppResult<Option<DriveFileRecord>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .drive_files
            .values()
            .find(|df| df.drive_id == drive_id && df.remote_file_id == remote_file_id)
            .cloned())
    }

    async fn find_drive_files_by_remote_id(
        &self,
        remote_file_id: &str,
    ) -> AppResult<Vec<DriveFileRecord>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .drive_files
            .values()
            .filter(|df| df.remote_file_id == remote_file_id)
            .cloned()
            .collect())
    }

    async fn has_any_drive_files(&self, drive_id: &str) -> AppResult<bool> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .drive_files
            .values()
            .any(|df| df.drive_id == drive_id))
    }

    async fn find_media_library_files(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
        season_number: Option<u32>,
        episode_number: Option<u32>,
    ) -> AppResult<Vec<LibraryFileWithDriveRecord>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .library_files
            .values()
            .filter(|lf| {
                lf.media_item.media_type == media_type
                    && lf.media_item.tmdb_id == tmdb_id
                    && season_number.is_none_or(|s| lf.season_number == Some(s))
                    && episode_number.is_none_or(|e| lf.episode_number == Some(e))
            })
            .cloned()
            .collect())
    }

    async fn commit_library_file_binding(
        &self,
        input: &CommitLibraryFileInput,
    ) -> AppResult<CommitLibraryFileResult> {
        let mut st = self.state.lock().unwrap();
        let now = Utc::now();
        let df_id = if let Some(existing_id) = st
            .drive_files
            .iter()
            .find(|(_, df)| {
                df.drive_id == input.drive_file.drive_id
                    && df.remote_file_id == input.drive_file.remote_file_id
            })
            .map(|(id, _)| *id)
        {
            let mut df = st.drive_files.get(&existing_id).unwrap().clone();
            df.file_name = input.drive_file.file_name.clone();
            df.remote_path = input.drive_file.remote_path.clone();
            df.size = input.drive_file.size;
            df.sync_state = DriveFileSyncState::Active;
            df.updated_at = now;
            st.drive_files.insert(existing_id, df);
            existing_id
        } else {
            let id = st.next_id;
            st.next_id += 1;
            st.drive_files.insert(
                id,
                DriveFileRecord {
                    id,
                    drive_id: input.drive_file.drive_id.clone(),
                    remote_file_id: input.drive_file.remote_file_id.clone(),
                    parent_remote_file_id: input.drive_file.parent_remote_file_id.clone(),
                    file_name: input.drive_file.file_name.clone(),
                    remote_path: input.drive_file.remote_path.clone(),
                    is_dir: input.drive_file.is_dir,
                    size: input.drive_file.size,
                    hash: input.drive_file.hash.clone(),
                    provider_meta_json: input.drive_file.provider_meta_json.clone(),
                    sync_state: DriveFileSyncState::Active,
                    sync_generation: None,
                    is_orphaned: false,
                    orphaned_reason: None,
                    created_at: now,
                    updated_at: now,
                },
            );
            id
        };
        let drive_file = st.drive_files.get(&df_id).unwrap().clone();

        let existing_lf_id = st
            .library_files
            .iter()
            .find(|(_, lf)| match input.library_file.file_role {
                LibraryFileRole::Video => {
                    lf.library_file.file_role == LibraryFileRole::Video
                        && lf.media_item.media_type == input.media_item.media_type
                        && lf.media_item.tmdb_id == input.media_item.tmdb_id
                        && lf.season_number == input.episode.as_ref().map(|e| e.season_number)
                        && lf.episode_number == input.episode.as_ref().map(|e| e.episode_number)
                }
                LibraryFileRole::Subtitle => {
                    lf.library_file.logical_rel_path == input.library_file.logical_rel_path
                }
            })
            .map(|(id, _)| *id);

        let (lf_id, replaced_drive_file) = if let Some(id) = existing_lf_id {
            let old = st.library_files.get(&id).unwrap().drive_file.clone();
            let replaced = (old.id != df_id).then_some(old);
            (id, replaced)
        } else {
            let id = st.next_id;
            st.next_id += 1;
            (id, None)
        };

        let record = LibraryFileWithDriveRecord {
            media_item: MediaItemRecord {
                id: 1,
                media_type: input.media_item.media_type,
                tmdb_id: input.media_item.tmdb_id,
                title: input.media_item.title.clone(),
                original_title: input.media_item.original_title.clone(),
                year: input.media_item.year.clone(),
                category: input.media_item.category.clone(),
                subcategory: input.media_item.subcategory.clone(),
                library_dir_rel_path: input.media_item.library_dir_rel_path.clone(),
                created_at: now,
                updated_at: now,
            },
            season_number: input.episode.as_ref().map(|e| e.season_number),
            episode_number: input.episode.as_ref().map(|e| e.episode_number),
            library_file: LibraryFileRecord {
                id: lf_id,
                media_item_id: 1,
                media_episode_id: None,
                file_role: input.library_file.file_role,
                subtitle_lang: input.library_file.subtitle_lang.clone(),
                logical_rel_path: input.library_file.logical_rel_path.clone(),
                file_name: input.library_file.file_name.clone(),
                extension: input.library_file.extension.clone(),
                size: drive_file.size,
                hash: drive_file.hash.clone(),
                resolution: input.library_file.resolution.clone(),
                quality: input.library_file.quality.clone(),
                video_codec: input.library_file.video_codec.clone(),
                audio_codec: input.library_file.audio_codec.clone(),
                hdr: input.library_file.hdr.clone(),
                release_group: input.library_file.release_group.clone(),
                active_drive_file_id: df_id,
                created_at: now,
                updated_at: now,
            },
            drive_file,
        };
        st.library_files.insert(lf_id, record.clone());
        Ok(CommitLibraryFileResult {
            record,
            replaced_drive_file,
        })
    }

    async fn rebind_library_file(
        &self,
        _library_file_id: i64,
        _new_drive_file_id: i64,
    ) -> AppResult<Option<DriveFileRecord>> {
        unimplemented!()
    }
    async fn mark_drive_file_orphaned(&self, _drive_file_id: i64, _reason: &str) -> AppResult<()> {
        unimplemented!()
    }
    async fn list_orphaned_drive_files(
        &self,
        _drive_id: Option<&str>,
    ) -> AppResult<Vec<DriveFileRecord>> {
        unimplemented!()
    }

    async fn delete_drive_file_by_id(&self, drive_file_id: i64) -> AppResult<()> {
        self.state
            .lock()
            .unwrap()
            .drive_files
            .remove(&drive_file_id);
        Ok(())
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
        drive_id: &str,
        entries: &[DriveFileUpsert],
        sync_generation: i64,
    ) -> AppResult<ReconcileInventoryResult> {
        let mut st = self.state.lock().unwrap();
        let now = Utc::now();
        let mut upserted_count = 0u64;
        for entry in entries {
            upserted_count += 1;
            if let Some(existing_id) = st
                .drive_files
                .iter()
                .find(|(_, df)| {
                    df.drive_id == drive_id && df.remote_file_id == entry.remote_file_id
                })
                .map(|(id, _)| *id)
            {
                let mut df = st.drive_files.get(&existing_id).unwrap().clone();
                df.file_name = entry.file_name.clone();
                df.remote_path = entry.remote_path.clone();
                df.size = entry.size;
                df.hash = entry.hash.clone();
                df.provider_meta_json = entry.provider_meta_json.clone();
                df.sync_state = DriveFileSyncState::Active;
                df.sync_generation = Some(sync_generation);
                df.updated_at = now;
                st.drive_files.insert(existing_id, df);
            } else {
                let id = st.next_id;
                st.next_id += 1;
                st.drive_files.insert(
                    id,
                    DriveFileRecord {
                        id,
                        drive_id: entry.drive_id.clone(),
                        remote_file_id: entry.remote_file_id.clone(),
                        parent_remote_file_id: entry.parent_remote_file_id.clone(),
                        file_name: entry.file_name.clone(),
                        remote_path: entry.remote_path.clone(),
                        is_dir: entry.is_dir,
                        size: entry.size,
                        hash: entry.hash.clone(),
                        provider_meta_json: entry.provider_meta_json.clone(),
                        sync_state: DriveFileSyncState::Active,
                        sync_generation: Some(sync_generation),
                        is_orphaned: false,
                        orphaned_reason: None,
                        created_at: now,
                        updated_at: now,
                    },
                );
            }
        }

        let stale_ids: Vec<i64> = st
            .drive_files
            .values()
            .filter(|df| df.drive_id == drive_id && df.sync_generation != Some(sync_generation))
            .map(|df| df.id)
            .collect();
        let bound_ids: HashSet<i64> = st
            .library_files
            .values()
            .map(|lf| lf.library_file.active_drive_file_id)
            .collect();
        let mut pruned_drive_file_ids = Vec::new();
        let mut missing_bound_drive_files = Vec::new();
        for id in stale_ids {
            if bound_ids.contains(&id) {
                let mut df = st.drive_files.get(&id).unwrap().clone();
                df.sync_state = DriveFileSyncState::Missing;
                st.drive_files.insert(id, df.clone());
                missing_bound_drive_files.push(df);
            } else {
                st.drive_files.remove(&id);
                pruned_drive_file_ids.push(id);
            }
        }
        Ok(ReconcileInventoryResult {
            upserted_count,
            pruned_drive_file_ids,
            missing_bound_drive_files,
        })
    }

    async fn list_drive_files_by_drive(&self, drive_id: &str) -> AppResult<Vec<DriveFileRecord>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .drive_files
            .values()
            .filter(|df| df.drive_id == drive_id)
            .cloned()
            .collect())
    }

    async fn list_all_library_files(&self) -> AppResult<Vec<LibraryFileWithDriveRecord>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .library_files
            .values()
            .cloned()
            .collect())
    }

    async fn delete_library_file(
        &self,
        library_file_id: i64,
    ) -> AppResult<Option<DriveFileRecord>> {
        let mut st = self.state.lock().unwrap();
        Ok(st.library_files.remove(&library_file_id).and_then(|lf| {
            st.drive_files
                .get(&lf.library_file.active_drive_file_id)
                .cloned()
        }))
    }

    async fn prune_empty_media_nodes(&self) -> AppResult<u64> {
        Ok(0)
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
