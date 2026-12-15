use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use chrono::Utc;
use tokio::sync::Notify;

use super::*;
use crate::application::import::{MediaImporter, TransferWorkflow};
use crate::application::import_local_store::ImportLocalStore;
use crate::application::ports::media_library::{
    CommitLibraryFileInput, CommitLibraryFileResult, DriveDirInput, DriveFileRecord,
    DriveFileSyncState, DriveFileUpsert, MediaEpisodeRecord, MediaEpisodeTree,
    MediaLibraryRepository, MediaSeasonRecord, MediaSeasonTree, ReconcileInventoryResult,
};
use crate::application::ports::{
    DriveRegistry, FileStore, LibraryGateway, LibraryMediaUpdate, LibraryMediaUpdateKind,
    LocalEntry, MediaItemRecord, NoopLibraryUpdateNotifier, RegisteredDrive,
    library_update::test_support::RecordingLibraryUpdateNotifier,
};
use crate::domain::drive::DriveProviderKind;
use crate::domain::import::LibraryFile;
use crate::domain::import::MovieDetail as ImportMovieDetail;
use crate::domain::import::inner::{Media as ImportMedia, MediaFile as ImportMediaFile};
use crate::domain::library::LibraryFileRole;
use crate::domain::media::{MediaType, Metadata};
use crate::domain::share::{FileHash, RawFile};

#[derive(Clone, Default)]
struct FakeLibraryGateway {
    trashed: Arc<Mutex<Vec<Vec<String>>>>,
    children: Arc<Mutex<HashMap<String, Vec<LibraryFile>>>>,
    list_calls: Arc<AtomicUsize>,
    fail_trash: Option<String>,
    fail_mkdir: Option<String>,
    /// Optional synchronization hook used in `import vs delete` concurrency tests.
    mkdir_gate: Option<(Arc<Notify>, Arc<Notify>)>,
}

#[async_trait::async_trait]
impl LibraryGateway for FakeLibraryGateway {
    async fn list_library_files(&self, dir_id: &str) -> AppResult<Vec<LibraryFile>> {
        self.list_calls.fetch_add(1, Ordering::SeqCst);
        Ok(self
            .children
            .lock()
            .unwrap()
            .get(dir_id)
            .cloned()
            .unwrap_or_default())
    }

    async fn get_library_dir_id_by_path(&self, _path: &str) -> AppResult<Option<String>> {
        Ok(Some("root-dir".to_owned()))
    }

    async fn ensure_dir(&self, path: &str) -> AppResult<String> {
        if let Some((entered, release)) = &self.mkdir_gate {
            entered.notify_waiters();
            release.notified().await;
        }
        if let Some(err) = &self.fail_mkdir {
            return Err(AppError::Internal(err.clone()));
        }
        Ok(format!("dir:{path}"))
    }

    async fn list_library_dir_ids(&self, _dir_id: &str) -> AppResult<HashMap<String, String>> {
        Ok(HashMap::new())
    }

    async fn mkdir_library_dir(
        &self,
        _parent_dir_id: &str,
        _folder_name: &str,
    ) -> AppResult<String> {
        Ok("new-dir".to_owned())
    }

    async fn trash_library_files(&self, file_ids: &[String]) -> AppResult<()> {
        if let Some(err) = &self.fail_trash {
            return Err(AppError::Internal(err.clone()));
        }
        self.trashed.lock().unwrap().push(file_ids.to_vec());
        // Remove trashed IDs from mock directory children so subsequent emptiness check sees them gone.
        let mut children = self.children.lock().unwrap();
        for entries in children.values_mut() {
            entries.retain(|entry| !file_ids.contains(&entry.file_id));
        }
        Ok(())
    }

    async fn upload(
        &self,
        _parent_dir_id: &str,
        _file_name: &str,
        _hash: &FileHash,
        _size: u64,
    ) -> AppResult<Option<String>> {
        Ok(Some("uploaded-1".to_owned()))
    }

    async fn download_library_file(&self, _file_id: &str, _local_path: &str) -> AppResult<()> {
        Ok(())
    }
}

#[derive(Clone, Default)]
struct FakeDriveRegistry {
    drives: Arc<Mutex<Vec<RegisteredDrive>>>,
}

impl FakeDriveRegistry {
    fn with_drives(drives: Vec<RegisteredDrive>) -> Self {
        Self {
            drives: Arc::new(Mutex::new(drives)),
        }
    }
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
struct RecordingFileStore {
    removed_files: Arc<Mutex<Vec<String>>>,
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
    async fn remove_file_if_exists(&self, path: &str) -> AppResult<()> {
        self.removed_files.lock().unwrap().push(path.to_owned());
        Ok(())
    }
    async fn remove_dir_all_if_exists(&self, path: &str) -> AppResult<()> {
        self.removed_dirs.lock().unwrap().push(path.to_owned());
        Ok(())
    }
}

type PreWriteHook = Box<dyn FnOnce(&mut FakeMediaLibraryState) + Send>;

#[derive(Default)]
struct FakeMediaLibraryState {
    trees: BTreeMap<i64, MediaItemTree>,
    drive_dirs: HashMap<(String, String), String>,
    invalidated_prefixes: Vec<(String, String)>,
    deleted_media_item_ids: Vec<i64>,
    before_locked_get_hook: Option<PreWriteHook>,
}

#[derive(Clone, Default)]
struct FakeMediaLibraryRepo {
    state: Arc<Mutex<FakeMediaLibraryState>>,
}

impl FakeMediaLibraryRepo {
    fn seed_tree(&self, tree: MediaItemTree) {
        let mut state = self.state.lock().unwrap();
        state.trees.insert(tree.item.id, tree);
    }

    fn seed_drive_dir(&self, drive_id: &str, remote_path: &str, dir_id: &str) {
        let mut state = self.state.lock().unwrap();
        state.drive_dirs.insert(
            (drive_id.to_owned(), normalize_remote_path(remote_path)),
            dir_id.to_owned(),
        );
    }

    fn deleted_media_item_ids(&self) -> Vec<i64> {
        self.state.lock().unwrap().deleted_media_item_ids.clone()
    }

    fn invalidated_prefixes(&self) -> Vec<(String, String)> {
        self.state.lock().unwrap().invalidated_prefixes.clone()
    }
}

#[async_trait::async_trait]
impl MediaLibraryRepository for FakeMediaLibraryRepo {
    async fn get_library_file_with_drive_file(
        &self,
        _library_file_id: i64,
    ) -> AppResult<Option<crate::application::ports::LibraryFileWithDriveRecord>> {
        unimplemented!()
    }

    async fn find_drive_file_by_remote_id(
        &self,
        _drive_id: &str,
        _remote_file_id: &str,
    ) -> AppResult<Option<DriveFileRecord>> {
        unimplemented!()
    }

    async fn find_drive_files_by_remote_id(
        &self,
        _remote_file_id: &str,
    ) -> AppResult<Vec<DriveFileRecord>> {
        unimplemented!()
    }

    async fn has_any_drive_files(&self, _drive_id: &str) -> AppResult<bool> {
        Ok(true)
    }

    async fn find_media_library_files(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
        season_number: Option<u32>,
        episode_number: Option<u32>,
    ) -> AppResult<Vec<crate::application::ports::LibraryFileWithDriveRecord>> {
        let state = self.state.lock().unwrap();
        let Some(tree) = state
            .trees
            .values()
            .find(|t| t.item.media_type == media_type && t.item.tmdb_id == tmdb_id)
        else {
            return Ok(Vec::new());
        };
        Ok(collect_bound_records(tree)
            .into_iter()
            .filter(|rec| {
                (season_number.is_none() || rec.season_number == season_number)
                    && (episode_number.is_none() || rec.episode_number == episode_number)
            })
            .cloned()
            .collect())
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

    async fn mark_drive_file_orphaned(&self, _drive_file_id: i64, _reason: &str) -> AppResult<()> {
        unimplemented!()
    }

    async fn list_orphaned_drive_files(
        &self,
        _drive_id: Option<&str>,
    ) -> AppResult<Vec<DriveFileRecord>> {
        Ok(Vec::new())
    }

    async fn delete_drive_file_by_id(&self, _drive_file_id: i64) -> AppResult<()> {
        Ok(())
    }

    async fn resolve_drive_dir_id(
        &self,
        drive_id: &str,
        remote_path: &str,
    ) -> AppResult<Option<String>> {
        let state = self.state.lock().unwrap();
        Ok(state
            .drive_dirs
            .get(&(drive_id.to_owned(), normalize_remote_path(remote_path)))
            .cloned())
    }

    async fn upsert_drive_dirs(
        &self,
        _drive_id: &str,
        _dirs: &[DriveDirInput],
    ) -> AppResult<Vec<DriveFileRecord>> {
        Ok(Vec::new())
    }

    async fn invalidate_drive_dir_subtree(
        &self,
        drive_id: &str,
        remote_path: &str,
    ) -> AppResult<u64> {
        let mut state = self.state.lock().unwrap();
        let norm = normalize_remote_path(remote_path);
        state
            .invalidated_prefixes
            .push((drive_id.to_owned(), norm.clone()));
        let prefix = format!("{norm}/");
        let before = state.drive_dirs.len();
        state
            .drive_dirs
            .retain(|(d, p), _| !(d == drive_id && (p == &norm || p.starts_with(&prefix))));
        Ok((before - state.drive_dirs.len()) as u64)
    }

    async fn upsert_drive_files(
        &self,
        _files: &[DriveFileUpsert],
    ) -> AppResult<Vec<DriveFileRecord>> {
        Ok(Vec::new())
    }

    async fn reconcile_drive_inventory(
        &self,
        _drive_id: &str,
        _entries: &[DriveFileUpsert],
        _sync_generation: i64,
    ) -> AppResult<ReconcileInventoryResult> {
        unimplemented!()
    }

    async fn list_drive_files_by_drive(&self, _drive_id: &str) -> AppResult<Vec<DriveFileRecord>> {
        Ok(Vec::new())
    }

    async fn list_all_library_files(
        &self,
    ) -> AppResult<Vec<crate::application::ports::LibraryFileWithDriveRecord>> {
        Ok(Vec::new())
    }

    async fn delete_library_file(
        &self,
        _library_file_id: i64,
    ) -> AppResult<Option<DriveFileRecord>> {
        Ok(None)
    }

    async fn prune_empty_media_nodes(&self) -> AppResult<u64> {
        Ok(0)
    }

    async fn list_media_items(&self) -> AppResult<Vec<MediaItemSummary>> {
        let state = self.state.lock().unwrap();
        Ok(state.trees.values().map(tree_to_summary).collect())
    }

    async fn search_media_items(
        &self,
        keyword: &str,
        limit: u64,
    ) -> AppResult<Vec<MediaItemSummary>> {
        let kw = keyword.to_lowercase();
        let state = self.state.lock().unwrap();
        Ok(state
            .trees
            .values()
            .filter(|tree| {
                tree.item.title.to_lowercase().contains(&kw)
                    || tree
                        .item
                        .original_title
                        .as_deref()
                        .is_some_and(|orig| orig.to_lowercase().contains(&kw))
                    || tree.item.library_dir_rel_path.to_lowercase().contains(&kw)
            })
            .take(limit as usize)
            .map(tree_to_summary)
            .collect())
    }

    async fn get_media_item_tree(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
    ) -> AppResult<Option<MediaItemTree>> {
        let mut state = self.state.lock().unwrap();
        if let Some(hook) = state.before_locked_get_hook.take() {
            hook(&mut state);
        }
        Ok(state
            .trees
            .values()
            .find(|tree| tree.item.media_type == media_type && tree.item.tmdb_id == tmdb_id)
            .cloned())
    }

    async fn get_media_item_tree_by_id(
        &self,
        media_item_id: i64,
    ) -> AppResult<Option<MediaItemTree>> {
        let state = self.state.lock().unwrap();
        Ok(state.trees.get(&media_item_id).cloned())
    }

    async fn delete_media_item(&self, media_item_id: i64) -> AppResult<Vec<DriveFileRecord>> {
        let mut state = self.state.lock().unwrap();
        state.deleted_media_item_ids.push(media_item_id);
        let removed = state.trees.remove(&media_item_id);
        Ok(removed
            .map(|t| {
                collect_bound_records(&t)
                    .into_iter()
                    .map(|r| r.drive_file.clone())
                    .collect()
            })
            .unwrap_or_default())
    }
}

fn tree_to_summary(tree: &MediaItemTree) -> MediaItemSummary {
    let records = collect_bound_records(tree);
    let drive_ids: Vec<String> = records
        .iter()
        .map(|r| r.drive_file.drive_id.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    MediaItemSummary {
        item: tree.item.clone(),
        drive_ids,
        library_file_count: records.len() as u64,
    }
}

fn registered_drive(
    drive_id: &str,
    name: &str,
    provider: DriveProviderKind,
    remote_path: &str,
    gateway: FakeLibraryGateway,
) -> RegisteredDrive {
    RegisteredDrive {
        drive_id: drive_id.to_owned(),
        name: name.to_owned(),
        provider,
        priority: 100,
        remote_path: remote_path.to_owned(),
        capabilities: provider.capabilities(),
        gateway: Arc::new(gateway),
    }
}

struct BoundFileSpec<'a> {
    media_item: &'a MediaItemRecord,
    season_number: Option<u32>,
    episode_number: Option<u32>,
    file_id: i64,
    drive_id: &'a str,
    remote_file_id: &'a str,
    logical_rel_path: &'a str,
    file_role: LibraryFileRole,
    extension: &'a str,
    remote_root: &'a str,
}

fn make_bound_record(
    spec: BoundFileSpec<'_>,
) -> crate::application::ports::LibraryFileWithDriveRecord {
    let BoundFileSpec {
        media_item,
        season_number,
        episode_number,
        file_id,
        drive_id,
        remote_file_id,
        logical_rel_path,
        file_role,
        extension,
        remote_root,
    } = spec;
    let now = Utc::now();
    let file_name = logical_rel_path
        .rsplit('/')
        .next()
        .unwrap_or(logical_rel_path)
        .to_owned();
    let drive_file_id = file_id + 1000;
    crate::application::ports::LibraryFileWithDriveRecord {
        media_item: media_item.clone(),
        season_number,
        episode_number,
        library_file: crate::application::ports::LibraryFileRecord {
            id: file_id,
            media_item_id: media_item.id,
            media_episode_id: episode_number.map(|_| file_id),
            file_role,
            subtitle_lang: (file_role == LibraryFileRole::Subtitle).then(|| "zh".to_owned()),
            logical_rel_path: logical_rel_path.to_owned(),
            file_name: file_name.clone(),
            extension: extension.to_owned(),
            size: 1024,
            hash: Some(FileHash::from_type_and_value("md5", "abc").unwrap()),
            resolution: None,
            quality: None,
            video_codec: None,
            audio_codec: None,
            hdr: None,
            release_group: None,
            active_drive_file_id: drive_file_id,
            created_at: now,
            updated_at: now,
        },
        drive_file: DriveFileRecord {
            id: drive_file_id,
            drive_id: drive_id.to_owned(),
            remote_file_id: remote_file_id.to_owned(),
            parent_remote_file_id: Some("parent-dir".to_owned()),
            file_name,
            remote_path: format!("{remote_root}/{logical_rel_path}"),
            is_dir: false,
            size: 1024,
            hash: Some(FileHash::from_type_and_value("md5", "abc").unwrap()),
            provider_meta_json: None,
            sync_state: DriveFileSyncState::Active,
            sync_generation: Some(1),
            is_orphaned: false,
            orphaned_reason: None,
            created_at: now,
            updated_at: now,
        },
    }
}

fn inception_movie_tree(id: i64, drive_id: &str) -> MediaItemTree {
    let now = Utc::now();
    let item = MediaItemRecord {
        id,
        media_type: MediaType::Movie,
        tmdb_id: 27205,
        title: "Inception".to_owned(),
        original_title: Some("Inception".to_owned()),
        year: Some("2010".to_owned()),
        category: Some("电影".to_owned()),
        subcategory: Some("欧美".to_owned()),
        library_dir_rel_path: "电影/欧美/Inception (2010) {tmdb-27205}".to_owned(),
        created_at: now,
        updated_at: now,
    };
    MediaItemTree {
        movie_files: vec![
            make_bound_record(BoundFileSpec {
                media_item: &item,
                season_number: None,
                episode_number: None,
                file_id: id * 10 + 1,
                drive_id,
                remote_file_id: "remote-vid-1",
                logical_rel_path: "电影/欧美/Inception (2010) {tmdb-27205}/Inception (2010) {tmdb-27205}.mkv",
                file_role: LibraryFileRole::Video,
                extension: "mkv",
                remote_root: "/MediaA",
            }),
            make_bound_record(BoundFileSpec {
                media_item: &item,
                season_number: None,
                episode_number: None,
                file_id: id * 10 + 2,
                drive_id,
                remote_file_id: "remote-sub-1",
                logical_rel_path: "电影/欧美/Inception (2010) {tmdb-27205}/Inception (2010) {tmdb-27205}.zh.ass",
                file_role: LibraryFileRole::Subtitle,
                extension: "ass",
                remote_root: "/MediaA",
            }),
        ],
        item,
        seasons: Vec::new(),
    }
}

fn multi_drive_tv_tree(id: i64) -> MediaItemTree {
    let now = Utc::now();
    let item = MediaItemRecord {
        id,
        media_type: MediaType::Tv,
        tmdb_id: 1396,
        title: "Breaking Bad".to_owned(),
        original_title: Some("Breaking Bad".to_owned()),
        year: Some("2008".to_owned()),
        category: Some("电视剧".to_owned()),
        subcategory: Some("欧美".to_owned()),
        library_dir_rel_path: "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}".to_owned(),
        created_at: now,
        updated_at: now,
    };
    let s1 = MediaSeasonRecord {
        id: 100,
        media_item_id: id,
        season_number: 1,
        rel_path: "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01".to_owned(),
        created_at: now,
        updated_at: now,
    };
    let ep1 = MediaEpisodeRecord {
        id: 1001,
        media_item_id: id,
        media_season_id: 100,
        season_number: 1,
        episode_number: 1,
        second_episode_number: None,
        created_at: now,
        updated_at: now,
    };
    let ep2 = MediaEpisodeRecord {
        id: 1002,
        media_item_id: id,
        media_season_id: 100,
        season_number: 1,
        episode_number: 2,
        second_episode_number: None,
        created_at: now,
        updated_at: now,
    };
    MediaItemTree {
        item: item.clone(),
        movie_files: Vec::new(),
        seasons: vec![MediaSeasonTree {
            season: s1,
            episodes: vec![
                MediaEpisodeTree {
                    episode: ep1,
                    files: vec![make_bound_record(BoundFileSpec {
                        media_item: &item,
                        season_number: Some(1),
                        episode_number: Some(1),
                        file_id: 201,
                        drive_id: "pan123-main",
                        remote_file_id: "r-ep1-vid",
                        logical_rel_path: "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01/S01E01.mkv",
                        file_role: LibraryFileRole::Video,
                        extension: "mkv",
                        remote_root: "/MediaA",
                    })],
                },
                MediaEpisodeTree {
                    episode: ep2,
                    files: vec![
                        make_bound_record(BoundFileSpec {
                            media_item: &item,
                            season_number: Some(1),
                            episode_number: Some(2),
                            file_id: 202,
                            drive_id: "pan115-alt",
                            remote_file_id: "r-ep2-vid",
                            logical_rel_path: "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01/S01E02.mkv",
                            file_role: LibraryFileRole::Video,
                            extension: "mkv",
                            remote_root: "/MediaB",
                        }),
                        make_bound_record(BoundFileSpec {
                            media_item: &item,
                            season_number: Some(1),
                            episode_number: Some(2),
                            file_id: 203,
                            drive_id: "pan115-alt",
                            remote_file_id: "r-ep2-sub",
                            logical_rel_path: "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01/S01E02.zh.srt",
                            file_role: LibraryFileRole::Subtitle,
                            extension: "srt",
                            remote_root: "/MediaB",
                        }),
                    ],
                },
            ],
        }],
    }
}

#[tokio::test]
async fn search_and_virtual_browse_use_db_with_zero_remote_calls() {
    let repo = FakeMediaLibraryRepo::default();
    repo.seed_tree(inception_movie_tree(1, "pan123-main"));
    repo.seed_tree(multi_drive_tv_tree(2));

    let gw_a = FakeLibraryGateway::default();
    let gw_b = FakeLibraryGateway::default();
    let registry = FakeDriveRegistry::with_drives(vec![
        registered_drive(
            "pan123-main",
            "主 123 盘",
            DriveProviderKind::Pan123,
            "/MediaA",
            gw_a.clone(),
        ),
        registered_drive(
            "pan115-alt",
            "备用 115",
            DriveProviderKind::Pan115,
            "/MediaB",
            gw_b.clone(),
        ),
    ]);

    let service = DeleteMediaService::new(
        Arc::new(repo),
        Arc::new(registry),
        LibraryLockCoordinator::new(),
        Arc::new(RecordingFileStore::default()),
        "/local",
        Arc::new(NoopLibraryUpdateNotifier),
    );

    let root = service.list_children(None).await.unwrap();
    assert_eq!(root.len(), 2);
    assert_eq!(root[0].display_name, "电影");
    assert!(!root[0].deletable);
    assert_eq!(root[0].drive_ids, vec!["pan123-main"]);
    assert_eq!(root[0].drives[0].drive_name, "主 123 盘");
    assert_eq!(root[1].display_name, "电视剧");
    assert_eq!(root[1].drive_ids, vec!["pan115-alt", "pan123-main"]);

    let tv_cat = service.list_children(Some("电视剧")).await.unwrap();
    assert_eq!(tv_cat.len(), 1);
    assert_eq!(tv_cat[0].dir_id, "电视剧/欧美");
    assert!(!tv_cat[0].deletable);

    let tv_leaf = service.list_children(Some("电视剧/欧美")).await.unwrap();
    assert_eq!(tv_leaf.len(), 1);
    assert!(tv_leaf[0].deletable);
    assert_eq!(tv_leaf[0].dir_id, "2");
    assert_eq!(tv_leaf[0].media_item_id, Some(2));
    assert_eq!(tv_leaf[0].media_type, Some(MediaType::Tv));
    assert_eq!(tv_leaf[0].tmdb_id, Some(1396));
    assert_eq!(tv_leaf[0].library_file_count, Some(3));
    assert_eq!(
        tv_leaf[0].drives,
        vec![
            MediaDriveBadge {
                drive_id: "pan115-alt".to_owned(),
                drive_name: "备用 115".to_owned(),
                provider: Some(DriveProviderKind::Pan115),
            },
            MediaDriveBadge {
                drive_id: "pan123-main".to_owned(),
                drive_name: "主 123 盘".to_owned(),
                provider: Some(DriveProviderKind::Pan123),
            },
        ]
    );

    let candidates = service.search_candidates("Breaking").await.unwrap();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].media_item_id, 2);
    assert_eq!(candidates[0].drive_ids, vec!["pan115-alt", "pan123-main"]);

    // Verify ZERO remote API calls were issued for list.
    assert_eq!(gw_a.list_calls.load(Ordering::SeqCst), 0);
    assert_eq!(gw_b.list_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn cross_drive_delete_trashes_per_drive_cleans_local_files_and_notifies_emby() {
    let repo = FakeMediaLibraryRepo::default();
    repo.seed_tree(multi_drive_tv_tree(2));
    // pan123-main remote dir becomes empty after trashing r-ep1-vid -> should trash media_dir_id too
    repo.seed_drive_dir(
        "pan123-main",
        "/MediaA/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}",
        "dir-a-bb",
    );
    // pan115-alt remote dir still has an unrelated stray file -> must NOT trash dir-b-bb
    repo.seed_drive_dir(
        "pan115-alt",
        "/MediaB/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}",
        "dir-b-bb",
    );

    let mut children_a = HashMap::new();
    children_a.insert(
        "dir-a-bb".to_owned(),
        vec![LibraryFile {
            file_id: "r-ep1-vid".to_owned(),
            file_name: "S01E01.mkv".to_owned(),
            is_dir: false,
            size: 100,
            hash: String::new(),
        }],
    );
    let mut children_b = HashMap::new();
    children_b.insert(
        "dir-b-bb".to_owned(),
        vec![
            LibraryFile {
                file_id: "r-ep2-vid".to_owned(),
                file_name: "S01E02.mkv".to_owned(),
                is_dir: false,
                size: 100,
                hash: String::new(),
            },
            LibraryFile {
                file_id: "r-stray-readme".to_owned(),
                file_name: "README.txt".to_owned(),
                is_dir: false,
                size: 10,
                hash: String::new(),
            },
        ],
    );

    let gw_a = FakeLibraryGateway {
        children: Arc::new(Mutex::new(children_a)),
        ..Default::default()
    };
    let gw_b = FakeLibraryGateway {
        children: Arc::new(Mutex::new(children_b)),
        ..Default::default()
    };

    let registry = FakeDriveRegistry::with_drives(vec![
        registered_drive(
            "pan123-main",
            "主 123 盘",
            DriveProviderKind::Pan123,
            "/MediaA",
            gw_a.clone(),
        ),
        registered_drive(
            "pan115-alt",
            "备用 115",
            DriveProviderKind::Pan115,
            "/MediaB",
            gw_b.clone(),
        ),
    ]);
    let file_store = RecordingFileStore::default();
    let notifier = RecordingLibraryUpdateNotifier::default();

    let service = DeleteMediaService::new(
        Arc::new(repo.clone()),
        Arc::new(registry),
        LibraryLockCoordinator::new(),
        Arc::new(file_store.clone()),
        "/local",
        Arc::new(notifier.clone()),
    );

    service
        .delete_media_items(&[DeleteMediaTarget::MediaItemId {
            media_item_id: 2,
            expected_relative_path: Some("电视剧/欧美/Breaking Bad (2008) {tmdb-1396}".to_owned()),
        }])
        .await
        .unwrap();

    assert_eq!(
        gw_a.trashed.lock().unwrap().as_slice(),
        &[vec!["r-ep1-vid".to_owned()], vec!["dir-a-bb".to_owned()]]
    );
    assert_eq!(
        gw_b.trashed.lock().unwrap().as_slice(),
        &[vec!["r-ep2-vid".to_owned(), "r-ep2-sub".to_owned()]]
    );

    assert_eq!(repo.deleted_media_item_ids(), vec![2]);
    assert_eq!(
        repo.invalidated_prefixes(),
        vec![
            (
                "pan115-alt".to_owned(),
                "/MediaB/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}".to_owned(),
            ),
            (
                "pan123-main".to_owned(),
                "/MediaA/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}".to_owned(),
            ),
        ]
    );

    assert_eq!(
        file_store.removed_files.lock().unwrap().as_slice(),
        &[
            "/local/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01/S01E01.strm".to_owned(),
            "/local/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01/S01E02.strm".to_owned(),
            "/local/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01/S01E02.zh.srt".to_owned(),
        ]
    );
    assert_eq!(
        file_store.removed_dirs.lock().unwrap().as_slice(),
        &["/local/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}".to_owned()]
    );
    assert_eq!(
        notifier.batches(),
        vec![vec![LibraryMediaUpdate {
            path: "/local/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}".to_owned(),
            kind: LibraryMediaUpdateKind::Deleted,
        }]]
    );
}

#[tokio::test]
async fn delete_media_items_keeps_db_rows_if_remote_trash_fails_and_tolerates_notifier_error() {
    let repo = FakeMediaLibraryRepo::default();
    repo.seed_tree(inception_movie_tree(1, "pan123-main"));

    let failing_gw = FakeLibraryGateway {
        fail_trash: Some("boom".to_owned()),
        ..Default::default()
    };
    let registry_fail = FakeDriveRegistry::with_drives(vec![registered_drive(
        "pan123-main",
        "主 123 盘",
        DriveProviderKind::Pan123,
        "/MediaA",
        failing_gw,
    )]);

    let service_fail = DeleteMediaService::new(
        Arc::new(repo.clone()),
        Arc::new(registry_fail),
        LibraryLockCoordinator::new(),
        Arc::new(RecordingFileStore::default()),
        "/local",
        Arc::new(NoopLibraryUpdateNotifier),
    );

    let err = service_fail
        .delete_media_items(&[DeleteMediaTarget::Tmdb {
            media_type: MediaType::Movie,
            tmdb_id: 27205,
        }])
        .await
        .unwrap_err();
    assert!(err.to_string().contains("boom"));
    assert!(repo.deleted_media_item_ids().is_empty());

    // Now test succeeding even when Emby notifier fails
    let ok_gw = FakeLibraryGateway::default();
    let registry_ok = FakeDriveRegistry::with_drives(vec![registered_drive(
        "pan123-main",
        "主 123 盘",
        DriveProviderKind::Pan123,
        "/MediaA",
        ok_gw,
    )]);
    let notifier = RecordingLibraryUpdateNotifier::failing();
    let service_ok = DeleteMediaService::new(
        Arc::new(repo.clone()),
        Arc::new(registry_ok),
        LibraryLockCoordinator::new(),
        Arc::new(RecordingFileStore::default()),
        "/local",
        Arc::new(notifier.clone()),
    );
    service_ok
        .delete_media_items(&[DeleteMediaTarget::RelativePath {
            relative_path: "电影/欧美/Inception (2010) {tmdb-27205}".to_owned(),
        }])
        .await
        .unwrap();
    assert_eq!(repo.deleted_media_item_ids(), vec![1]);
    assert_eq!(notifier.flat_updates().len(), 1);
}

#[tokio::test]
async fn delete_rejects_empty_bad_paths_and_mismatched_relative_path() {
    let repo = FakeMediaLibraryRepo::default();
    repo.seed_tree(inception_movie_tree(1, "pan123-main"));
    let service = DeleteMediaService::new(
        Arc::new(repo),
        Arc::new(FakeDriveRegistry::default()),
        LibraryLockCoordinator::new(),
        Arc::new(RecordingFileStore::default()),
        "/local",
        Arc::new(NoopLibraryUpdateNotifier),
    );

    assert!(matches!(
        service.delete_media_items(&[]).await.unwrap_err(),
        AppError::InvalidParameter(_)
    ));
    assert!(matches!(
        service
            .delete_media_items(&[DeleteMediaTarget::RelativePath {
                relative_path: "电影/../Inception (2010) {tmdb-27205}".to_owned(),
            }])
            .await
            .unwrap_err(),
        AppError::InvalidParameter(_)
    ));
    assert!(matches!(
        service
            .delete_media_items(&[DeleteMediaTarget::RelativePath {
                relative_path: "电影/欧美".to_owned(),
            }])
            .await
            .unwrap_err(),
        AppError::InvalidParameter(_)
    ));
    assert!(matches!(
        service
            .delete_media_items(&[DeleteMediaTarget::MediaItemId {
                media_item_id: 1,
                expected_relative_path: Some("电影/欧美/Wrong (2010) {tmdb-999}".to_owned()),
            }])
            .await
            .unwrap_err(),
        AppError::InvalidParameter(_)
    ));
}

#[tokio::test]
async fn delete_reacquires_drive_locks_when_concurrent_op_adds_new_drive() {
    let repo = FakeMediaLibraryRepo::default();
    repo.seed_tree(inception_movie_tree(1, "pan123-main"));
    {
        // Simulate a concurrent import adding a second drive file right before the locked re-read.
        let mut state = repo.state.lock().unwrap();
        state.before_locked_get_hook = Some(Box::new(|s| {
            let tree = s.trees.get_mut(&1).unwrap();
            let extra = make_bound_record(BoundFileSpec {
                media_item: &tree.item,
                season_number: None,
                episode_number: None,
                file_id: 99,
                drive_id: "pan115-alt",
                remote_file_id: "remote-extra-sub",
                logical_rel_path: "电影/欧美/Inception (2010) {tmdb-27205}/extra.ass",
                file_role: LibraryFileRole::Subtitle,
                extension: "ass",
                remote_root: "/MediaB",
            });
            tree.movie_files.push(extra);
        }));
    }

    let gw_a = FakeLibraryGateway::default();
    let gw_b = FakeLibraryGateway::default();
    let registry = FakeDriveRegistry::with_drives(vec![
        registered_drive(
            "pan123-main",
            "主 123 盘",
            DriveProviderKind::Pan123,
            "/MediaA",
            gw_a.clone(),
        ),
        registered_drive(
            "pan115-alt",
            "备用 115",
            DriveProviderKind::Pan115,
            "/MediaB",
            gw_b.clone(),
        ),
    ]);

    let service = DeleteMediaService::new(
        Arc::new(repo.clone()),
        Arc::new(registry),
        LibraryLockCoordinator::new(),
        Arc::new(RecordingFileStore::default()),
        "/local",
        Arc::new(NoopLibraryUpdateNotifier),
    );

    service
        .delete_media_items(&[DeleteMediaTarget::MediaItemId {
            media_item_id: 1,
            expected_relative_path: None,
        }])
        .await
        .unwrap();

    assert_eq!(
        gw_a.trashed.lock().unwrap().as_slice(),
        &[vec!["remote-vid-1".to_owned(), "remote-sub-1".to_owned()]]
    );
    assert_eq!(
        gw_b.trashed.lock().unwrap().as_slice(),
        &[vec!["remote-extra-sub".to_owned()]]
    );
}

#[tokio::test]
async fn transfer_workflow_import_and_delete_are_mutually_exclusive_on_media_key() {
    let locks = LibraryLockCoordinator::new();
    let repo = FakeMediaLibraryRepo::default();
    repo.seed_tree(inception_movie_tree(1, "pan123-main"));

    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());

    let import_gw = FakeLibraryGateway {
        mkdir_gate: Some((entered.clone(), release.clone())),
        fail_mkdir: Some("stop-after-lock".to_owned()),
        ..Default::default()
    };
    let import_registry = FakeDriveRegistry::with_drives(vec![registered_drive(
        "pan123-main",
        "主 123 盘",
        DriveProviderKind::Pan123,
        "/MediaA",
        import_gw,
    )]);
    let delete_gw = FakeLibraryGateway::default();
    let registry = FakeDriveRegistry::with_drives(vec![registered_drive(
        "pan123-main",
        "主 123 盘",
        DriveProviderKind::Pan123,
        "/MediaA",
        delete_gw.clone(),
    )]);

    let importer = TransferWorkflow::new(
        Arc::new(import_registry),
        Arc::new(repo.clone()),
        locks.clone(),
        ImportLocalStore::new(
            RecordingFileStore::default(),
            "/MediaA".to_owned(),
            "/local".to_owned(),
            "http://d".to_owned(),
        ),
        Arc::new(NoopLibraryUpdateNotifier),
    );

    let delete_service = DeleteMediaService::new(
        Arc::new(repo.clone()),
        Arc::new(registry),
        locks,
        Arc::new(RecordingFileStore::default()),
        "/local",
        Arc::new(NoopLibraryUpdateNotifier),
    );

    let movie_media = ImportMedia::Movie {
        detail: ImportMovieDetail {
            id: 27205,
            title: "Inception".to_owned(),
            adult: false,
            genres: Vec::new(),
            original_language: "en".to_owned(),
            original_title: "Inception".to_owned(),
            origin_country: vec!["US".to_owned()],
            release_date: "2010-07-16".to_owned(),
        },
        files: vec![ImportMediaFile {
            metadata: Metadata::parse("Inception (2010).mkv"),
            video: RawFile {
                id: Some(1),
                name: "Inception.mkv".to_owned(),
                hash: FileHash::from_type_and_value("md5", "abc").unwrap(),
                size: 2048,
                path: "/src/Inception.mkv".to_owned(),
            },
            subtitles: Vec::new(),
            descriptions: Vec::new(),
        }],
    };

    let import_task =
        tokio::spawn(async move { importer.import_groups(vec![movie_media], vec![]).await });

    entered.notified().await;

    // Start delete while import is holding Media(Movie, 27205) lock.
    let delete_done = Arc::new(AtomicUsize::new(0));
    let delete_done_flag = delete_done.clone();
    let delete_task = tokio::spawn(async move {
        delete_service
            .delete_media_items(&[DeleteMediaTarget::MediaItemId {
                media_item_id: 1,
                expected_relative_path: None,
            }])
            .await
            .unwrap();
        delete_done_flag.store(1, Ordering::SeqCst);
    });

    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    assert_eq!(
        delete_done.load(Ordering::SeqCst),
        0,
        "delete must wait while import holds Media(Movie, 27205) lock"
    );
    assert!(delete_gw.trashed.lock().unwrap().is_empty());

    release.notify_waiters();
    let _ = import_task.await.unwrap();
    delete_task.await.unwrap();
    assert_eq!(delete_done.load(Ordering::SeqCst), 1);
    assert_eq!(repo.deleted_media_item_ids(), vec![1]);
}
