use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use chrono::Utc;

use crate::{
    application::ports::{
        CommitLibraryFileInput, CommitLibraryFileResult, DriveDirInput, DriveFileRecord,
        DriveFileSyncState, DriveFileUpsert, DriveRegistry, LibraryFileRecord,
        LibraryFileWithDriveRecord, LibraryGateway, MediaItemRecord, MediaItemSummary,
        MediaItemTree, MediaLibraryRepository, ReconcileInventoryResult, RegisteredDrive,
    },
    domain::{
        drive::DriveProviderKind, library::LibraryFileRole,
        library::path_mapping::normalize_remote_path, media::MediaType,
    },
    error::AppResult,
};

pub(super) struct SingleDriveRegistry {
    drive: RegisteredDrive,
}

impl SingleDriveRegistry {
    pub(super) fn pan123(
        drive_id: &str,
        remote_path: &str,
        gateway: impl LibraryGateway + 'static,
    ) -> Self {
        Self {
            drive: RegisteredDrive {
                drive_id: drive_id.to_owned(),
                name: drive_id.to_owned(),
                provider: DriveProviderKind::Pan123,
                priority: 100,
                remote_path: remote_path.to_owned(),
                capabilities: DriveProviderKind::Pan123.capabilities(),
                gateway: Arc::new(gateway),
            },
        }
    }
}

impl DriveRegistry for SingleDriveRegistry {
    fn list_enabled_drives(&self) -> Vec<RegisteredDrive> {
        vec![self.drive.clone()]
    }

    fn get_drive(&self, drive_id: &str) -> Option<RegisteredDrive> {
        (self.drive.drive_id == drive_id).then(|| self.drive.clone())
    }
}

#[derive(Default)]
struct InMemoryMediaLibraryState {
    next_id: i64,
    media_items: Vec<MediaItemRecord>,
    drive_files: Vec<DriveFileRecord>,
    library_files: Vec<(LibraryFileRecord, Option<u32>, Option<u32>)>,
}

impl InMemoryMediaLibraryState {
    fn next_id(&mut self) -> i64 {
        self.next_id += 1;
        self.next_id
    }
}

#[derive(Clone, Default)]
pub(super) struct InMemoryMediaLibraryRepository {
    state: Arc<Mutex<InMemoryMediaLibraryState>>,
}

#[async_trait::async_trait]
impl MediaLibraryRepository for InMemoryMediaLibraryRepository {
    async fn get_library_file_with_drive_file(
        &self,
        library_file_id: i64,
    ) -> AppResult<Option<LibraryFileWithDriveRecord>> {
        let state = self.state.lock().unwrap();
        let Some((lf, season_number, episode_number)) = state
            .library_files
            .iter()
            .find(|(lf, _, _)| lf.id == library_file_id)
        else {
            return Ok(None);
        };
        let media_item = state
            .media_items
            .iter()
            .find(|item| item.id == lf.media_item_id)
            .cloned()
            .expect("media item exists");
        let drive_file = state
            .drive_files
            .iter()
            .find(|df| df.id == lf.active_drive_file_id)
            .cloned()
            .expect("drive file exists");
        Ok(Some(LibraryFileWithDriveRecord {
            media_item,
            season_number: *season_number,
            episode_number: *episode_number,
            library_file: lf.clone(),
            drive_file,
        }))
    }

    async fn find_drive_file_by_remote_id(
        &self,
        drive_id: &str,
        remote_file_id: &str,
    ) -> AppResult<Option<DriveFileRecord>> {
        let state = self.state.lock().unwrap();
        Ok(state
            .drive_files
            .iter()
            .find(|df| df.drive_id == drive_id && df.remote_file_id == remote_file_id)
            .cloned())
    }

    async fn find_drive_files_by_remote_id(
        &self,
        remote_file_id: &str,
    ) -> AppResult<Vec<DriveFileRecord>> {
        let state = self.state.lock().unwrap();
        Ok(state
            .drive_files
            .iter()
            .filter(|df| df.remote_file_id == remote_file_id)
            .cloned()
            .collect())
    }

    async fn has_any_drive_files(&self, drive_id: &str) -> AppResult<bool> {
        let state = self.state.lock().unwrap();
        Ok(state.drive_files.iter().any(|df| df.drive_id == drive_id))
    }

    async fn find_media_library_files(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
        season_number: Option<u32>,
        episode_number: Option<u32>,
    ) -> AppResult<Vec<LibraryFileWithDriveRecord>> {
        let state = self.state.lock().unwrap();
        let Some(media_item) = state
            .media_items
            .iter()
            .find(|item| item.media_type == media_type && item.tmdb_id == tmdb_id)
            .cloned()
        else {
            return Ok(Vec::new());
        };
        let mut results = Vec::new();
        for (lf, season, episode) in &state.library_files {
            if lf.media_item_id != media_item.id {
                continue;
            }
            if season_number.is_some() && *season != season_number {
                continue;
            }
            if episode_number.is_some() && *episode != episode_number {
                continue;
            }
            let drive_file = state
                .drive_files
                .iter()
                .find(|df| df.id == lf.active_drive_file_id)
                .cloned()
                .expect("drive file exists");
            results.push(LibraryFileWithDriveRecord {
                media_item: media_item.clone(),
                season_number: *season,
                episode_number: *episode,
                library_file: lf.clone(),
                drive_file,
            });
        }
        Ok(results)
    }

    async fn commit_library_file_binding(
        &self,
        input: &CommitLibraryFileInput,
    ) -> AppResult<CommitLibraryFileResult> {
        let mut state = self.state.lock().unwrap();
        let now = Utc::now();

        let media_item = if let Some(existing) = state.media_items.iter_mut().find(|item| {
            item.media_type == input.media_item.media_type
                && item.tmdb_id == input.media_item.tmdb_id
        }) {
            existing.title = input.media_item.title.clone();
            existing.original_title = input.media_item.original_title.clone();
            existing.year = input.media_item.year.clone();
            existing.category = input.media_item.category.clone();
            existing.subcategory = input.media_item.subcategory.clone();
            existing.library_dir_rel_path = input.media_item.library_dir_rel_path.clone();
            existing.updated_at = now;
            existing.clone()
        } else {
            let id = state.next_id();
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
            state.media_items.push(item.clone());
            item
        };

        let ep_id = input
            .episode
            .as_ref()
            .map(|ep| (ep.season_number as i64) * 100_000 + ep.episode_number as i64);

        let drive_file = upsert_drive_file_in_state(&mut state, &input.drive_file, now);
        let season_number = input.episode.as_ref().map(|e| e.season_number);
        let episode_number = input.episode.as_ref().map(|e| e.episode_number);

        let existing_idx = match input.library_file.file_role {
            LibraryFileRole::Video => state.library_files.iter().position(|(lf, _, _)| {
                lf.media_item_id == media_item.id
                    && lf.media_episode_id == ep_id
                    && lf.file_role == LibraryFileRole::Video
            }),
            LibraryFileRole::Subtitle => state
                .library_files
                .iter()
                .position(|(lf, _, _)| lf.logical_rel_path == input.library_file.logical_rel_path),
        };

        let (library_file, replaced_drive_file) = if let Some(idx) = existing_idx {
            let old_df_id = state.library_files[idx].0.active_drive_file_id;
            let replaced = if old_df_id != drive_file.id {
                state
                    .drive_files
                    .iter()
                    .find(|df| df.id == old_df_id)
                    .cloned()
            } else {
                None
            };
            let existing_id = state.library_files[idx].0.id;
            let created_at = state.library_files[idx].0.created_at;
            let updated = LibraryFileRecord {
                id: existing_id,
                media_item_id: media_item.id,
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
            };
            state.library_files[idx] = (updated.clone(), season_number, episode_number);
            (updated, replaced)
        } else {
            let id = state.next_id();
            let inserted = LibraryFileRecord {
                id,
                media_item_id: media_item.id,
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
                created_at: now,
                updated_at: now,
            };
            state
                .library_files
                .push((inserted.clone(), season_number, episode_number));
            (inserted, None)
        };

        Ok(CommitLibraryFileResult {
            record: LibraryFileWithDriveRecord {
                media_item,
                season_number,
                episode_number,
                library_file,
                drive_file,
            },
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

    async fn mark_drive_file_orphaned(&self, drive_file_id: i64, reason: &str) -> AppResult<()> {
        let mut state = self.state.lock().unwrap();
        if let Some(df) = state
            .drive_files
            .iter_mut()
            .find(|df| df.id == drive_file_id)
        {
            df.is_orphaned = true;
            df.orphaned_reason = Some(reason.to_owned());
        }
        Ok(())
    }

    async fn list_orphaned_drive_files(
        &self,
        drive_id: Option<&str>,
    ) -> AppResult<Vec<DriveFileRecord>> {
        let state = self.state.lock().unwrap();
        Ok(state
            .drive_files
            .iter()
            .filter(|df| df.is_orphaned && drive_id.is_none_or(|id| df.drive_id == id))
            .cloned()
            .collect())
    }

    async fn delete_drive_file_by_id(&self, drive_file_id: i64) -> AppResult<()> {
        let mut state = self.state.lock().unwrap();
        state.drive_files.retain(|df| df.id != drive_file_id);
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
            .iter()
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
            out.push(upsert_drive_file_in_state(
                &mut state,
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
        let before = state.drive_files.len();
        state.drive_files.retain(|df| {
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

    async fn upsert_drive_files(
        &self,
        files: &[DriveFileUpsert],
    ) -> AppResult<Vec<DriveFileRecord>> {
        let mut state = self.state.lock().unwrap();
        let now = Utc::now();
        Ok(files
            .iter()
            .map(|f| upsert_drive_file_in_state(&mut state, f, now))
            .collect())
    }

    async fn reconcile_drive_inventory(
        &self,
        _drive_id: &str,
        _entries: &[DriveFileUpsert],
        _sync_generation: i64,
    ) -> AppResult<ReconcileInventoryResult> {
        unimplemented!()
    }

    async fn list_drive_files_by_drive(&self, drive_id: &str) -> AppResult<Vec<DriveFileRecord>> {
        let state = self.state.lock().unwrap();
        Ok(state
            .drive_files
            .iter()
            .filter(|df| df.drive_id == drive_id)
            .cloned()
            .collect())
    }

    async fn list_all_library_files(&self) -> AppResult<Vec<LibraryFileWithDriveRecord>> {
        let state = self.state.lock().unwrap();
        let items: HashMap<i64, &MediaItemRecord> =
            state.media_items.iter().map(|i| (i.id, i)).collect();
        let dfs: HashMap<i64, &DriveFileRecord> =
            state.drive_files.iter().map(|d| (d.id, d)).collect();
        Ok(state
            .library_files
            .iter()
            .map(|(lf, season, ep)| LibraryFileWithDriveRecord {
                media_item: (*items.get(&lf.media_item_id).unwrap()).clone(),
                season_number: *season,
                episode_number: *ep,
                library_file: lf.clone(),
                drive_file: (*dfs.get(&lf.active_drive_file_id).unwrap()).clone(),
            })
            .collect())
    }

    async fn delete_library_file(
        &self,
        library_file_id: i64,
    ) -> AppResult<Option<DriveFileRecord>> {
        let mut state = self.state.lock().unwrap();
        let Some(pos) = state
            .library_files
            .iter()
            .position(|(lf, _, _)| lf.id == library_file_id)
        else {
            return Ok(None);
        };
        let (lf, _, _) = state.library_files.remove(pos);
        Ok(state
            .drive_files
            .iter()
            .find(|df| df.id == lf.active_drive_file_id)
            .cloned())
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

fn upsert_drive_file_in_state(
    state: &mut InMemoryMediaLibraryState,
    input: &DriveFileUpsert,
    now: chrono::DateTime<Utc>,
) -> DriveFileRecord {
    let normalized = normalize_remote_path(&input.remote_path);
    if let Some(existing) = state
        .drive_files
        .iter_mut()
        .find(|df| df.drive_id == input.drive_id && df.remote_file_id == input.remote_file_id)
    {
        existing.parent_remote_file_id = input.parent_remote_file_id.clone();
        existing.file_name = input.file_name.clone();
        existing.remote_path = normalized;
        existing.is_dir = input.is_dir;
        existing.size = input.size;
        existing.hash = input.hash.clone();
        existing.provider_meta_json = input.provider_meta_json.clone();
        existing.sync_state = DriveFileSyncState::Active;
        existing.is_orphaned = false;
        existing.orphaned_reason = None;
        existing.updated_at = now;
        return existing.clone();
    }
    let id = state.next_id();
    let inserted = DriveFileRecord {
        id,
        drive_id: input.drive_id.clone(),
        remote_file_id: input.remote_file_id.clone(),
        parent_remote_file_id: input.parent_remote_file_id.clone(),
        file_name: input.file_name.clone(),
        remote_path: normalized,
        is_dir: input.is_dir,
        size: input.size,
        hash: input.hash.clone(),
        provider_meta_json: input.provider_meta_json.clone(),
        sync_state: DriveFileSyncState::Active,
        sync_generation: None,
        is_orphaned: false,
        orphaned_reason: None,
        created_at: now,
        updated_at: now,
    };
    state.drive_files.push(inserted.clone());
    inserted
}
