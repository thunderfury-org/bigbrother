use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::{Arc, Mutex},
};

use chrono::{DateTime, Utc};

use super::*;
use crate::{
    domain::{library::path_mapping::normalize_remote_path, media::MediaType},
    error::AppError,
};

pub type BeforeLockedGetHook = Box<dyn FnOnce(&mut InMemoryMediaLibraryState) + Send>;

#[derive(Default)]
pub struct InMemoryMediaLibraryState {
    next_id: i64,
    pub media_items: BTreeMap<i64, MediaItemRecord>,
    pub media_seasons: BTreeMap<(i64, u32), MediaSeasonRecord>,
    pub media_episodes: BTreeMap<(i64, u32, u32), MediaEpisodeRecord>,
    pub drive_files: BTreeMap<i64, DriveFileRecord>,
    pub drive_sync_states: BTreeMap<String, DriveSyncStateRecord>,
    pub library_files: BTreeMap<i64, LibraryFileWithDriveRecord>,
    pub populated_drives: HashSet<String>,
    pub invalidated_prefixes: Vec<(String, String)>,
    pub deleted_media_item_ids: Vec<i64>,
    pub before_locked_get_hook: Option<BeforeLockedGetHook>,
}

impl InMemoryMediaLibraryState {
    fn alloc_id(&mut self) -> i64 {
        self.next_id += 1;
        self.next_id
    }

    fn bump_next_id_above(&mut self, id: i64) {
        if id >= self.next_id {
            self.next_id = id + 1;
        }
    }

    pub fn insert_bound_record(&mut self, record: LibraryFileWithDriveRecord) {
        self.bump_next_id_above(record.media_item.id);
        self.bump_next_id_above(record.drive_file.id);
        self.bump_next_id_above(record.library_file.id);
        self.media_items
            .entry(record.media_item.id)
            .or_insert_with(|| record.media_item.clone());
        self.drive_files
            .insert(record.drive_file.id, record.drive_file.clone());
        self.library_files.insert(record.library_file.id, record);
    }

    fn upsert_drive_file_entry(
        &mut self,
        input: &DriveFileUpsert,
        sync_generation: Option<i64>,
        clear_orphan: bool,
        now: DateTime<Utc>,
    ) -> DriveFileRecord {
        let normalized_path = normalize_remote_path(&input.remote_path);
        if let Some(existing_id) = self
            .drive_files
            .iter()
            .find(|(_, df)| {
                df.drive_id == input.drive_id && df.remote_file_id == input.remote_file_id
            })
            .map(|(id, _)| *id)
        {
            let mut df = self.drive_files.get(&existing_id).unwrap().clone();
            df.parent_remote_file_id = input.parent_remote_file_id.clone();
            df.file_name = input.file_name.clone();
            df.remote_path = normalized_path;
            df.is_dir = input.is_dir;
            df.size = input.size;
            df.hash = input.hash.clone();
            df.provider_meta_json = input.provider_meta_json.clone();
            df.sync_state = DriveFileSyncState::Active;
            if let Some(sync_gen) = sync_generation {
                df.sync_generation = Some(sync_gen);
            }
            if clear_orphan {
                df.is_orphaned = false;
                df.orphaned_reason = None;
                df.shadowed_by_library_file_id = None;
                df.media_item_id = None;
            }
            df.updated_at = now;
            self.drive_files.insert(existing_id, df.clone());
            df
        } else {
            let id = self.alloc_id();
            let df = DriveFileRecord {
                id,
                drive_id: input.drive_id.clone(),
                remote_file_id: input.remote_file_id.clone(),
                parent_remote_file_id: input.parent_remote_file_id.clone(),
                file_name: input.file_name.clone(),
                remote_path: normalized_path,
                is_dir: input.is_dir,
                size: input.size,
                hash: input.hash.clone(),
                provider_meta_json: input.provider_meta_json.clone(),
                sync_state: DriveFileSyncState::Active,
                sync_generation,
                is_orphaned: false,
                orphaned_reason: None,
                shadowed_by_library_file_id: None,
                media_item_id: None,
                created_at: now,
                updated_at: now,
            };
            self.drive_files.insert(id, df.clone());
            df
        }
    }

    fn build_summary(&self, item: &MediaItemRecord) -> MediaItemSummary {
        let mut drive_ids = BTreeSet::new();
        let mut library_file_count = 0u64;
        for rec in self.library_files.values() {
            if rec.media_item.id == item.id {
                library_file_count += 1;
                drive_ids.insert(rec.drive_file.drive_id.clone());
            }
        }
        MediaItemSummary {
            item: item.clone(),
            drive_ids: drive_ids.into_iter().collect(),
            library_file_count,
        }
    }

    fn build_tree(&self, item: &MediaItemRecord) -> MediaItemTree {
        let mut movie_files = Vec::new();
        let mut tv_files_by_ep: HashMap<(u32, u32), Vec<LibraryFileWithDriveRecord>> =
            HashMap::new();
        for rec in self.library_files.values() {
            if rec.media_item.id != item.id {
                continue;
            }
            if let (Some(season), Some(ep)) = (rec.season_number, rec.episode_number) {
                tv_files_by_ep
                    .entry((season, ep))
                    .or_default()
                    .push(rec.clone());
            } else {
                movie_files.push(rec.clone());
            }
        }

        let seasons = self
            .media_seasons
            .values()
            .filter(|s| s.media_item_id == item.id)
            .map(|season| {
                let episodes = self
                    .media_episodes
                    .values()
                    .filter(|e| e.media_season_id == season.id)
                    .map(|episode| MediaEpisodeTree {
                        episode: episode.clone(),
                        files: tv_files_by_ep
                            .remove(&(episode.season_number, episode.episode_number))
                            .unwrap_or_default(),
                    })
                    .collect();
                MediaSeasonTree {
                    season: season.clone(),
                    episodes,
                }
            })
            .collect();

        MediaItemTree {
            item: item.clone(),
            movie_files,
            seasons,
        }
    }
}

#[derive(Clone, Default)]
pub struct InMemoryMediaLibraryRepo {
    pub state: Arc<Mutex<InMemoryMediaLibraryState>>,
}

impl InMemoryMediaLibraryRepo {
    pub fn seed_tree(&self, tree: MediaItemTree) {
        let mut state = self.state.lock().unwrap();
        state.bump_next_id_above(tree.item.id);
        state.media_items.insert(tree.item.id, tree.item.clone());
        for file in tree.movie_files {
            state.insert_bound_record(file);
        }
        for season_tree in tree.seasons {
            state.bump_next_id_above(season_tree.season.id);
            state.media_seasons.insert(
                (tree.item.id, season_tree.season.season_number),
                season_tree.season,
            );
            for ep_tree in season_tree.episodes {
                state.bump_next_id_above(ep_tree.episode.id);
                state.media_episodes.insert(
                    (
                        tree.item.id,
                        ep_tree.episode.season_number,
                        ep_tree.episode.episode_number,
                    ),
                    ep_tree.episode,
                );
                for file in ep_tree.files {
                    state.insert_bound_record(file);
                }
            }
        }
    }

    pub fn seed_drive_dir(&self, drive_id: &str, remote_path: &str, dir_id: &str) {
        let mut state = self.state.lock().unwrap();
        let now = Utc::now();
        let normalized = normalize_remote_path(remote_path);
        let file_name = normalized
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("/")
            .to_owned();
        state.upsert_drive_file_entry(
            &DriveFileUpsert {
                drive_id: drive_id.to_owned(),
                remote_file_id: dir_id.to_owned(),
                parent_remote_file_id: None,
                file_name,
                remote_path: normalized,
                is_dir: true,
                size: 0,
                hash: None,
                provider_meta_json: None,
            },
            None,
            true,
            now,
        );
    }

    pub fn seed_library_file(&self, record: LibraryFileWithDriveRecord) {
        self.state.lock().unwrap().insert_bound_record(record);
    }

    pub fn deleted_media_item_ids(&self) -> Vec<i64> {
        self.state.lock().unwrap().deleted_media_item_ids.clone()
    }

    pub fn invalidated_prefixes(&self) -> Vec<(String, String)> {
        self.state.lock().unwrap().invalidated_prefixes.clone()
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
        let state = self.state.lock().unwrap();
        Ok(state.populated_drives.contains(drive_id)
            || state.drive_files.values().any(|df| df.drive_id == drive_id))
    }

    async fn find_media_library_files(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
        season_number: Option<u32>,
        episode_number: Option<u32>,
    ) -> AppResult<Vec<LibraryFileWithDriveRecord>> {
        let state = self.state.lock().unwrap();
        Ok(state
            .library_files
            .values()
            .filter(|rec| {
                rec.media_item.media_type == media_type
                    && rec.media_item.tmdb_id == tmdb_id
                    && season_number.is_none_or(|s| rec.season_number == Some(s))
                    && episode_number.is_none_or(|e| rec.episode_number == Some(e))
            })
            .cloned()
            .collect())
    }

    async fn commit_library_file_binding(
        &self,
        input: &CommitLibraryFileInput,
    ) -> AppResult<CommitLibraryFileResult> {
        if input.drive_file.is_dir {
            return Err(AppError::InvalidParameter(
                "cannot bind library_file to a directory drive_file".to_owned(),
            ));
        }
        let mut state = self.state.lock().unwrap();
        let now = Utc::now();

        let item_id = state
            .media_items
            .values()
            .find(|item| {
                item.media_type == input.media_item.media_type
                    && item.tmdb_id == input.media_item.tmdb_id
            })
            .map(|item| item.id);
        let media_item = if let Some(id) = item_id {
            let mut item = state.media_items.get(&id).unwrap().clone();
            item.title = input.media_item.title.clone();
            item.original_title = input.media_item.original_title.clone();
            item.year = input.media_item.year.clone();
            item.category = input.media_item.category.clone();
            item.subcategory = input.media_item.subcategory.clone();
            item.library_dir_rel_path = input.media_item.library_dir_rel_path.clone();
            item.updated_at = now;
            state.media_items.insert(id, item.clone());
            item
        } else {
            let id = state.alloc_id();
            let item = MediaItemRecord {
                id,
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
            };
            state.media_items.insert(id, item.clone());
            item
        };

        let episode_record = if let Some(ep) = &input.episode {
            let season_id = if let Some(existing) = state
                .media_seasons
                .get_mut(&(media_item.id, ep.season_number))
            {
                existing.rel_path = ep.season_rel_path.clone();
                existing.updated_at = now;
                existing.id
            } else {
                let season_id = state.alloc_id();
                state.media_seasons.insert(
                    (media_item.id, ep.season_number),
                    MediaSeasonRecord {
                        id: season_id,
                        media_item_id: media_item.id,
                        season_number: ep.season_number,
                        rel_path: ep.season_rel_path.clone(),
                        created_at: now,
                        updated_at: now,
                    },
                );
                season_id
            };
            if let Some(existing) =
                state
                    .media_episodes
                    .get_mut(&(media_item.id, ep.season_number, ep.episode_number))
            {
                existing.media_season_id = season_id;
                existing.second_episode_number = ep.second_episode_number;
                existing.updated_at = now;
                Some(existing.clone())
            } else {
                let ep_id = state.alloc_id();
                let rec = MediaEpisodeRecord {
                    id: ep_id,
                    media_item_id: media_item.id,
                    media_season_id: season_id,
                    season_number: ep.season_number,
                    episode_number: ep.episode_number,
                    second_episode_number: ep.second_episode_number,
                    created_at: now,
                    updated_at: now,
                };
                state.media_episodes.insert(
                    (media_item.id, ep.season_number, ep.episode_number),
                    rec.clone(),
                );
                Some(rec)
            }
        } else {
            None
        };

        let drive_file = state.upsert_drive_file_entry(&input.drive_file, None, true, now);
        let ep_id = episode_record.as_ref().map(|e| e.id);
        let season_number = episode_record.as_ref().map(|e| e.season_number);
        let episode_number = episode_record.as_ref().map(|e| e.episode_number);

        let existing_lf_id = state
            .library_files
            .iter()
            .find(|(_, rec)| match input.library_file.file_role {
                LibraryFileRole::Video => {
                    rec.library_file.file_role == LibraryFileRole::Video
                        && rec.media_item.id == media_item.id
                        && rec.library_file.media_episode_id == ep_id
                }
                LibraryFileRole::Subtitle => {
                    rec.library_file.logical_rel_path == input.library_file.logical_rel_path
                }
            })
            .map(|(id, _)| *id);

        let (lf_id, created_at, replaced_drive_file) = if let Some(id) = existing_lf_id {
            let old_rec = state.library_files.get(&id).unwrap().clone();
            let replaced = (old_rec.drive_file.id != drive_file.id).then_some(old_rec.drive_file);
            if let Some(ref rep) = replaced
                && let Some(df) = state.drive_files.get_mut(&rep.id)
            {
                df.media_item_id = Some(media_item.id);
                df.shadowed_by_library_file_id = None;
                df.updated_at = now;
            }
            (id, old_rec.library_file.created_at, replaced)
        } else {
            (state.alloc_id(), now, None)
        };

        let record = LibraryFileWithDriveRecord {
            media_item,
            season_number,
            episode_number,
            library_file: LibraryFileRecord {
                id: lf_id,
                media_item_id: lf_id, // replaced below
                media_episode_id: ep_id,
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
                active_drive_file_id: drive_file.id,
                created_at,
                updated_at: now,
            },
            drive_file,
        };
        let mut record = record;
        record.library_file.media_item_id = record.media_item.id;
        state.library_files.insert(lf_id, record.clone());
        Ok(CommitLibraryFileResult {
            record,
            replaced_drive_file,
        })
    }

    async fn mark_drive_file_orphaned(&self, drive_file_id: i64, reason: &str) -> AppResult<()> {
        let mut state = self.state.lock().unwrap();
        if let Some(df) = state.drive_files.get_mut(&drive_file_id) {
            df.is_orphaned = true;
            df.orphaned_reason = Some(reason.to_owned());
            df.shadowed_by_library_file_id = None;
            df.updated_at = Utc::now();
        }
        Ok(())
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
        drive_id: &str,
        remote_path: &str,
    ) -> AppResult<Option<String>> {
        let normalized = normalize_remote_path(remote_path);
        let state = self.state.lock().unwrap();
        Ok(state
            .drive_files
            .values()
            .find(|df| df.drive_id == drive_id && df.is_dir && df.remote_path == normalized)
            .map(|df| df.remote_file_id.clone()))
    }

    async fn upsert_drive_dirs(
        &self,
        drive_id: &str,
        dirs: &[DriveDirInput],
    ) -> AppResult<Vec<DriveFileRecord>> {
        let mut state = self.state.lock().unwrap();
        let now = Utc::now();
        let mut out = Vec::with_capacity(dirs.len());
        for dir in dirs {
            out.push(state.upsert_drive_file_entry(
                &DriveFileUpsert {
                    drive_id: drive_id.to_owned(),
                    remote_file_id: dir.remote_file_id.clone(),
                    parent_remote_file_id: dir.parent_remote_file_id.clone(),
                    file_name: dir.file_name.clone(),
                    remote_path: dir.remote_path.clone(),
                    is_dir: true,
                    size: 0,
                    hash: None,
                    provider_meta_json: None,
                },
                None,
                true,
                now,
            ));
        }
        Ok(out)
    }

    async fn invalidate_drive_dir_subtree(
        &self,
        drive_id: &str,
        remote_path: &str,
    ) -> AppResult<u64> {
        let normalized = normalize_remote_path(remote_path);
        let mut state = self.state.lock().unwrap();
        state
            .invalidated_prefixes
            .push((drive_id.to_owned(), normalized.clone()));
        let before = state.drive_files.len();
        state.drive_files.retain(|_, df| {
            if df.drive_id != drive_id || !df.is_dir {
                return true;
            }
            if normalized == "/" {
                return false;
            }
            let prefix = format!("{normalized}/");
            df.remote_path != normalized && !df.remote_path.starts_with(&prefix)
        });
        Ok((before - state.drive_files.len()) as u64)
    }

    async fn reconcile_drive_inventory(
        &self,
        drive_id: &str,
        entries: &[DriveFileUpsert],
        sync_generation: i64,
    ) -> AppResult<ReconcileInventoryResult> {
        let mut state = self.state.lock().unwrap();
        let now = Utc::now();
        let mut upserted_count = 0u64;
        for entry in entries {
            upserted_count += 1;
            state.upsert_drive_file_entry(entry, Some(sync_generation), false, now);
        }

        let stale_ids: Vec<i64> = state
            .drive_files
            .values()
            .filter(|df| df.drive_id == drive_id && df.sync_generation != Some(sync_generation))
            .map(|df| df.id)
            .collect();
        let bound_ids: HashSet<i64> = state
            .library_files
            .values()
            .map(|lf| lf.library_file.active_drive_file_id)
            .collect();
        let mut pruned_drive_file_ids = Vec::new();
        let mut missing_bound_drive_files = Vec::new();
        for id in stale_ids {
            if bound_ids.contains(&id) {
                let mut df = state.drive_files.get(&id).unwrap().clone();
                df.sync_state = DriveFileSyncState::Missing;
                df.updated_at = now;
                state.drive_files.insert(id, df.clone());
                missing_bound_drive_files.push(df);
            } else {
                state.drive_files.remove(&id);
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
        let mut state = self.state.lock().unwrap();
        for df in state.drive_files.values_mut() {
            if df.shadowed_by_library_file_id == Some(library_file_id) {
                df.shadowed_by_library_file_id = None;
                df.media_item_id = None;
            }
        }
        Ok(state
            .library_files
            .remove(&library_file_id)
            .map(|lf| lf.drive_file))
    }

    async fn prune_empty_media_nodes(&self) -> AppResult<u64> {
        let mut state = self.state.lock().unwrap();
        let referenced_ep_ids: HashSet<i64> = state
            .library_files
            .values()
            .filter_map(|lf| lf.library_file.media_episode_id)
            .collect();
        let ep_before = state.media_episodes.len();
        state
            .media_episodes
            .retain(|_, ep| referenced_ep_ids.contains(&ep.id));
        let referenced_season_ids: HashSet<i64> = state
            .media_episodes
            .values()
            .map(|ep| ep.media_season_id)
            .collect();
        let season_before = state.media_seasons.len();
        state
            .media_seasons
            .retain(|_, s| referenced_season_ids.contains(&s.id));
        let referenced_item_ids: HashSet<i64> = state
            .library_files
            .values()
            .map(|lf| lf.media_item.id)
            .collect();
        let item_before = state.media_items.len();
        state
            .media_items
            .retain(|id, _| referenced_item_ids.contains(id));
        Ok(((ep_before - state.media_episodes.len())
            + (season_before - state.media_seasons.len())
            + (item_before - state.media_items.len())) as u64)
    }

    async fn list_media_items(&self) -> AppResult<Vec<MediaItemSummary>> {
        let state = self.state.lock().unwrap();
        Ok(state
            .media_items
            .values()
            .map(|item| state.build_summary(item))
            .collect())
    }

    async fn search_media_items(
        &self,
        keyword: &str,
        limit: u64,
    ) -> AppResult<Vec<MediaItemSummary>> {
        let kw = keyword.to_lowercase();
        let state = self.state.lock().unwrap();
        Ok(state
            .media_items
            .values()
            .filter(|item| {
                item.title.to_lowercase().contains(&kw)
                    || item
                        .original_title
                        .as_deref()
                        .is_some_and(|orig| orig.to_lowercase().contains(&kw))
                    || item.library_dir_rel_path.to_lowercase().contains(&kw)
            })
            .take(limit as usize)
            .map(|item| state.build_summary(item))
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
            .media_items
            .values()
            .find(|item| item.media_type == media_type && item.tmdb_id == tmdb_id)
            .map(|item| state.build_tree(item)))
    }

    async fn get_media_item_tree_by_id(
        &self,
        media_item_id: i64,
    ) -> AppResult<Option<MediaItemTree>> {
        let state = self.state.lock().unwrap();
        Ok(state
            .media_items
            .get(&media_item_id)
            .map(|item| state.build_tree(item)))
    }

    async fn delete_media_item(&self, media_item_id: i64) -> AppResult<Vec<DriveFileRecord>> {
        let mut state = self.state.lock().unwrap();
        state.deleted_media_item_ids.push(media_item_id);
        state.media_items.remove(&media_item_id);
        state
            .media_seasons
            .retain(|(item_id, _), _| *item_id != media_item_id);
        state
            .media_episodes
            .retain(|(item_id, _, _), _| *item_id != media_item_id);
        let removed_lfs: Vec<LibraryFileWithDriveRecord> = state
            .library_files
            .values()
            .filter(|rec| rec.media_item.id == media_item_id)
            .cloned()
            .collect();
        let removed_lf_ids: HashSet<i64> = removed_lfs.iter().map(|r| r.library_file.id).collect();
        for df in state.drive_files.values_mut() {
            if df.media_item_id == Some(media_item_id)
                || df
                    .shadowed_by_library_file_id
                    .is_some_and(|id| removed_lf_ids.contains(&id))
            {
                df.shadowed_by_library_file_id = None;
                df.media_item_id = None;
            }
        }
        for rec in &removed_lfs {
            state.library_files.remove(&rec.library_file.id);
            state.drive_files.remove(&rec.drive_file.id);
        }
        Ok(removed_lfs.into_iter().map(|r| r.drive_file).collect())
    }

    async fn upsert_drive_sync_states(
        &self,
        records: &[DriveSyncStateUpsert],
    ) -> AppResult<Vec<DriveSyncStateRecord>> {
        let mut state = self.state.lock().unwrap();
        let now = Utc::now();
        let mut out = Vec::with_capacity(records.len());
        for input in records {
            let (id, created_at) =
                if let Some(existing) = state.drive_sync_states.get(&input.drive_id) {
                    (existing.id, existing.created_at)
                } else {
                    (state.alloc_id(), now)
                };
            let rec = DriveSyncStateRecord {
                id,
                drive_id: input.drive_id.clone(),
                status: input.status,
                started_at: input.started_at,
                finished_at: input.finished_at,
                error: input.error.clone(),
                scanned_files: input.scanned_files,
                scanned_dirs: input.scanned_dirs,
                upserted_files: input.upserted_files,
                pruned_files: input.pruned_files,
                strm_created: input.strm_created,
                strm_modified: input.strm_modified,
                strm_deleted: input.strm_deleted,
                strm_unchanged: input.strm_unchanged,
                skipped_unmatched: input.skipped_unmatched,
                created_at,
                updated_at: now,
            };
            state
                .drive_sync_states
                .insert(input.drive_id.clone(), rec.clone());
            out.push(rec);
        }
        Ok(out)
    }

    async fn list_drive_sync_states(&self) -> AppResult<Vec<DriveSyncStateRecord>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .drive_sync_states
            .values()
            .cloned()
            .collect())
    }

    async fn list_media_item_catalog_rows(&self) -> AppResult<Vec<MediaItemCatalogRow>> {
        let state = self.state.lock().unwrap();
        let mut out = Vec::with_capacity(state.media_items.len());
        for item in state.media_items.values() {
            let mut drives = BTreeSet::new();
            let mut library_file_count = 0u64;
            let mut total_size = 0u64;
            let mut resolutions = BTreeSet::new();
            let mut video_codecs = BTreeSet::new();
            let mut hdr_formats = BTreeSet::new();
            for rec in state.library_files.values() {
                if rec.media_item.id != item.id {
                    continue;
                }
                library_file_count += 1;
                total_size = total_size.saturating_add(rec.library_file.size);
                drives.insert(rec.drive_file.drive_id.clone());
                if let Some(res) = rec
                    .library_file
                    .resolution
                    .as_ref()
                    .filter(|s| !s.trim().is_empty())
                {
                    resolutions.insert(res.clone());
                }
                if let Some(codec) = rec
                    .library_file
                    .video_codec
                    .as_ref()
                    .filter(|s| !s.trim().is_empty())
                {
                    video_codecs.insert(codec.clone());
                }
                if let Some(hdr) = rec
                    .library_file
                    .hdr
                    .as_ref()
                    .filter(|s| !s.trim().is_empty())
                {
                    hdr_formats.insert(hdr.clone());
                }
            }
            let season_count = state
                .media_seasons
                .values()
                .filter(|s| s.media_item_id == item.id)
                .count() as u64;
            let episode_count = state
                .media_episodes
                .values()
                .filter(|e| e.media_item_id == item.id)
                .count() as u64;
            out.push(MediaItemCatalogRow {
                item: item.clone(),
                drive_ids: drives.into_iter().collect(),
                library_file_count,
                season_count,
                episode_count,
                total_size,
                resolutions: resolutions.into_iter().collect(),
                video_codecs: video_codecs.into_iter().collect(),
                hdr_formats: hdr_formats.into_iter().collect(),
            });
        }
        Ok(out)
    }

    async fn list_unbound_active_drive_files(&self) -> AppResult<Vec<DriveFileRecord>> {
        let state = self.state.lock().unwrap();
        let bound_ids: HashSet<i64> = state
            .library_files
            .values()
            .map(|lf| lf.library_file.active_drive_file_id)
            .collect();
        Ok(state
            .drive_files
            .values()
            .filter(|df| {
                !df.is_dir
                    && df.sync_state == DriveFileSyncState::Active
                    && !df.is_orphaned
                    && !bound_ids.contains(&df.id)
            })
            .cloned()
            .collect())
    }

    async fn list_orphaned_drive_files(&self) -> AppResult<Vec<DriveFileRecord>> {
        let state = self.state.lock().unwrap();
        Ok(state
            .drive_files
            .values()
            .filter(|df| df.is_orphaned)
            .cloned()
            .collect())
    }

    async fn get_drive_file_by_id(&self, drive_file_id: i64) -> AppResult<Option<DriveFileRecord>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .drive_files
            .get(&drive_file_id)
            .cloned())
    }

    async fn is_drive_file_bound(&self, drive_file_id: i64) -> AppResult<bool> {
        let state = self.state.lock().unwrap();
        Ok(state
            .library_files
            .values()
            .any(|lf| lf.library_file.active_drive_file_id == drive_file_id))
    }

    async fn delete_media_season(
        &self,
        media_item_id: i64,
        season_number: u32,
    ) -> AppResult<Vec<DriveFileRecord>> {
        let mut state = self.state.lock().unwrap();
        let Some(season) = state.media_seasons.remove(&(media_item_id, season_number)) else {
            return Ok(Vec::new());
        };
        let ep_ids: HashSet<i64> = state
            .media_episodes
            .values()
            .filter(|e| e.media_season_id == season.id)
            .map(|e| e.id)
            .collect();
        state
            .media_episodes
            .retain(|_, ep| ep.media_season_id != season.id);
        let removed_lfs: Vec<LibraryFileWithDriveRecord> = state
            .library_files
            .values()
            .filter(|rec| {
                rec.library_file
                    .media_episode_id
                    .is_some_and(|ep_id| ep_ids.contains(&ep_id))
                    || (rec.media_item.id == media_item_id
                        && rec.season_number == Some(season_number))
            })
            .cloned()
            .collect();
        let removed_lf_ids: HashSet<i64> = removed_lfs.iter().map(|r| r.library_file.id).collect();
        for df in state.drive_files.values_mut() {
            if df
                .shadowed_by_library_file_id
                .is_some_and(|id| removed_lf_ids.contains(&id))
            {
                df.shadowed_by_library_file_id = None;
                df.media_item_id = None;
            }
        }
        for rec in &removed_lfs {
            state.library_files.remove(&rec.library_file.id);
            state.drive_files.remove(&rec.drive_file.id);
        }
        let has_remaining_files = state
            .library_files
            .values()
            .any(|rec| rec.media_item.id == media_item_id);
        if !has_remaining_files {
            state.media_items.remove(&media_item_id);
        }
        Ok(removed_lfs.into_iter().map(|r| r.drive_file).collect())
    }

    async fn delete_media_episode(
        &self,
        media_item_id: i64,
        season_number: u32,
        episode_number: u32,
    ) -> AppResult<Vec<DriveFileRecord>> {
        let mut state = self.state.lock().unwrap();
        let Some(episode) =
            state
                .media_episodes
                .remove(&(media_item_id, season_number, episode_number))
        else {
            return Ok(Vec::new());
        };
        let removed_lfs: Vec<LibraryFileWithDriveRecord> = state
            .library_files
            .values()
            .filter(|rec| {
                rec.library_file.media_episode_id == Some(episode.id)
                    || (rec.media_item.id == media_item_id
                        && rec.season_number == Some(season_number)
                        && rec.episode_number == Some(episode_number))
            })
            .cloned()
            .collect();
        let removed_lf_ids: HashSet<i64> = removed_lfs.iter().map(|r| r.library_file.id).collect();
        for df in state.drive_files.values_mut() {
            if df
                .shadowed_by_library_file_id
                .is_some_and(|id| removed_lf_ids.contains(&id))
            {
                df.shadowed_by_library_file_id = None;
                df.media_item_id = None;
            }
        }
        for rec in &removed_lfs {
            state.library_files.remove(&rec.library_file.id);
            state.drive_files.remove(&rec.drive_file.id);
        }
        let season_has_eps = state
            .media_episodes
            .values()
            .any(|ep| ep.media_season_id == episode.media_season_id);
        if !season_has_eps {
            state.media_seasons.remove(&(media_item_id, season_number));
        }
        let has_remaining_files = state
            .library_files
            .values()
            .any(|rec| rec.media_item.id == media_item_id);
        if !has_remaining_files {
            state.media_items.remove(&media_item_id);
        }
        Ok(removed_lfs.into_iter().map(|r| r.drive_file).collect())
    }

    async fn sync_drive_file_anomaly_links(
        &self,
        shadowed_links: &[ShadowedDriveFileLink],
        orphan_links: &[OrphanMediaItemLink],
    ) -> AppResult<()> {
        let mut state = self.state.lock().unwrap();
        let now = Utc::now();
        for df in state.drive_files.values_mut() {
            if df.shadowed_by_library_file_id.is_some() {
                df.shadowed_by_library_file_id = None;
                if !df.is_orphaned {
                    df.media_item_id = None;
                }
                df.updated_at = now;
            }
        }
        for link in shadowed_links {
            if let Some(df) = state.drive_files.get_mut(&link.drive_file_id)
                && !df.is_dir
                && df.sync_state == DriveFileSyncState::Active
                && !df.is_orphaned
            {
                df.shadowed_by_library_file_id = Some(link.shadowed_by_library_file_id);
                df.media_item_id = Some(link.media_item_id);
                df.updated_at = now;
            }
        }
        for link in orphan_links {
            if let Some(df) = state.drive_files.get_mut(&link.drive_file_id)
                && df.is_orphaned
            {
                df.media_item_id = link.media_item_id;
                df.updated_at = now;
            }
        }
        Ok(())
    }

    async fn get_persisted_anomaly_counts(
        &self,
        enabled_drive_ids: &HashSet<String>,
    ) -> AppResult<PersistedAnomalyCounts> {
        let state = self.state.lock().unwrap();
        let mut counts = PersistedAnomalyCounts::default();
        let mut conflict_group_ids: HashSet<i64> = HashSet::new();
        for df in state.drive_files.values() {
            if !enabled_drive_ids.contains(&df.drive_id) {
                continue;
            }
            if df.is_orphaned {
                counts.orphaned_file_count += 1;
                if let Some(item_id) = df.media_item_id {
                    *counts.orphaned_by_item.entry(item_id).or_default() += 1;
                }
            } else if df.shadowed_by_library_file_id.is_some()
                && !df.is_dir
                && df.sync_state == DriveFileSyncState::Active
            {
                counts.shadowed_file_count += 1;
                if let Some(winner_id) = df.shadowed_by_library_file_id {
                    conflict_group_ids.insert(winner_id);
                }
                if let Some(item_id) = df.media_item_id {
                    *counts.shadowed_by_item.entry(item_id).or_default() += 1;
                }
            }
        }
        counts.conflict_group_count = u64::try_from(conflict_group_ids.len()).unwrap_or(u64::MAX);
        Ok(counts)
    }

    async fn count_orphaned_drive_files(&self) -> AppResult<u64> {
        let state = self.state.lock().unwrap();
        Ok(state
            .drive_files
            .values()
            .filter(|df| df.is_orphaned)
            .count() as u64)
    }

    async fn list_shadowed_drive_files(&self) -> AppResult<Vec<ShadowedDriveFileWithWinner>> {
        let state = self.state.lock().unwrap();
        let mut out = Vec::new();
        for df in state.drive_files.values() {
            if df.is_dir || df.sync_state != DriveFileSyncState::Active || df.is_orphaned {
                continue;
            }
            let Some(winner_lf_id) = df.shadowed_by_library_file_id else {
                continue;
            };
            let Some(winner) = state.library_files.get(&winner_lf_id) else {
                continue;
            };
            out.push(ShadowedDriveFileWithWinner {
                drive_file: df.clone(),
                winner: winner.clone(),
            });
        }
        Ok(out)
    }

    async fn list_shadowed_drive_files_for_media_item(
        &self,
        media_item_id: i64,
    ) -> AppResult<Vec<DriveFileRecord>> {
        let state = self.state.lock().unwrap();
        Ok(state
            .drive_files
            .values()
            .filter(|df| {
                !df.is_dir
                    && df.sync_state == DriveFileSyncState::Active
                    && !df.is_orphaned
                    && df.shadowed_by_library_file_id.is_some()
                    && df.media_item_id == Some(media_item_id)
            })
            .cloned()
            .collect())
    }

    async fn list_orphaned_drive_files_for_media_item(
        &self,
        media_item_id: i64,
    ) -> AppResult<Vec<DriveFileRecord>> {
        let state = self.state.lock().unwrap();
        Ok(state
            .drive_files
            .values()
            .filter(|df| {
                df.is_orphaned
                    && (df.media_item_id == Some(media_item_id) || df.media_item_id.is_none())
            })
            .cloned()
            .collect())
    }

    async fn find_media_items_by_ids(
        &self,
        media_item_ids: &[i64],
    ) -> AppResult<Vec<MediaItemRecord>> {
        let state = self.state.lock().unwrap();
        let id_set: HashSet<i64> = media_item_ids.iter().copied().collect();
        Ok(state
            .media_items
            .values()
            .filter(|item| id_set.contains(&item.id))
            .cloned()
            .collect())
    }
}
