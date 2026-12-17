use std::collections::{BTreeSet, HashMap};

use sea_orm::{
    ColumnTrait, ConnectionTrait, DbBackend, EntityTrait, FromQueryResult, QueryFilter, QueryOrder,
    QuerySelect, Statement,
};

use super::SeaOrmMediaLibraryRepository;
use crate::{
    application::ports::{
        DriveFileRecord, DriveSyncStateRecord, LibraryFileWithDriveRecord, MediaEpisodeTree,
        MediaItemCatalogRow, MediaItemSummary, MediaItemTree, MediaSeasonTree,
    },
    domain::{library::path_mapping::normalize_remote_path, media::MediaType},
    error::{AppError, AppResult},
    infrastructure::entity::{
        media_library::{
            drive_file_to_record, drive_sync_state_to_record, escape_like_pattern,
            library_file_to_record, media_episode_to_record, media_item_to_record,
            media_season_to_record, to_i32, to_u64,
        },
        model::{
            drive_file, drive_sync_state, library_file, media_episode, media_item, media_season,
        },
    },
};

pub(super) const SQLITE_IN_CHUNK_SIZE: usize = 500;

impl SeaOrmMediaLibraryRepository {
    pub(super) async fn get_library_file_with_drive_file_impl(
        &self,
        library_file_id: i64,
    ) -> AppResult<Option<LibraryFileWithDriveRecord>> {
        let Some(lf) = library_file::Entity::find_by_id(library_file_id)
            .one(&self.db)
            .await?
        else {
            return Ok(None);
        };
        let mut rows = hydrate_library_files_with_drive(&self.db, vec![lf]).await?;
        Ok(rows.pop())
    }

    pub(super) async fn find_drive_files_by_remote_id_impl(
        &self,
        remote_file_id: &str,
    ) -> AppResult<Vec<DriveFileRecord>> {
        drive_file::Entity::find()
            .filter(drive_file::Column::RemoteFileId.eq(remote_file_id))
            .order_by_asc(drive_file::Column::Id)
            .all(&self.db)
            .await?
            .into_iter()
            .map(drive_file_to_record)
            .collect()
    }

    pub(super) async fn has_any_drive_files_impl(&self, drive_id: &str) -> AppResult<bool> {
        let found = drive_file::Entity::find()
            .filter(drive_file::Column::DriveId.eq(drive_id))
            .select_only()
            .column(drive_file::Column::Id)
            .into_tuple::<i64>()
            .one(&self.db)
            .await?;
        Ok(found.is_some())
    }

    pub(super) async fn find_media_library_files_impl(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
        season_number: Option<u32>,
        episode_number: Option<u32>,
    ) -> AppResult<Vec<LibraryFileWithDriveRecord>> {
        let tmdb_id_i32 = to_i32(tmdb_id, "tmdb_id")?;
        let Some(item) = media_item::Entity::find()
            .filter(media_item::Column::MediaType.eq(media_type.as_str()))
            .filter(media_item::Column::TmdbId.eq(tmdb_id_i32))
            .one(&self.db)
            .await?
        else {
            return Ok(Vec::new());
        };

        let mut query = library_file::Entity::find()
            .filter(library_file::Column::MediaItemId.eq(item.id))
            .order_by_asc(library_file::Column::Id);

        match media_type {
            MediaType::Movie => {
                query = query.filter(library_file::Column::MediaEpisodeId.is_null());
            }
            MediaType::Tv => match (season_number, episode_number) {
                (Some(season), Some(episode)) => {
                    let season_i32 = to_i32(season, "season_number")?;
                    let ep_i32 = to_i32(episode, "episode_number")?;
                    let Some(ep) = media_episode::Entity::find()
                        .filter(media_episode::Column::MediaItemId.eq(item.id))
                        .filter(media_episode::Column::SeasonNumber.eq(season_i32))
                        .filter(media_episode::Column::EpisodeNumber.eq(ep_i32))
                        .one(&self.db)
                        .await?
                    else {
                        return Ok(Vec::new());
                    };
                    query = query.filter(library_file::Column::MediaEpisodeId.eq(ep.id));
                }
                (Some(season), None) => {
                    let season_i32 = to_i32(season, "season_number")?;
                    let ep_ids = media_episode::Entity::find()
                        .filter(media_episode::Column::MediaItemId.eq(item.id))
                        .filter(media_episode::Column::SeasonNumber.eq(season_i32))
                        .select_only()
                        .column(media_episode::Column::Id)
                        .into_tuple::<i64>()
                        .all(&self.db)
                        .await?;
                    if ep_ids.is_empty() {
                        return Ok(Vec::new());
                    }
                    query = query.filter(library_file::Column::MediaEpisodeId.is_in(ep_ids));
                }
                (None, Some(episode)) => {
                    let ep_i32 = to_i32(episode, "episode_number")?;
                    let ep_ids = media_episode::Entity::find()
                        .filter(media_episode::Column::MediaItemId.eq(item.id))
                        .filter(media_episode::Column::EpisodeNumber.eq(ep_i32))
                        .select_only()
                        .column(media_episode::Column::Id)
                        .into_tuple::<i64>()
                        .all(&self.db)
                        .await?;
                    if ep_ids.is_empty() {
                        return Ok(Vec::new());
                    }
                    query = query.filter(library_file::Column::MediaEpisodeId.is_in(ep_ids));
                }
                (None, None) => {}
            },
        }

        let files = query.all(&self.db).await?;
        hydrate_library_files_with_drive(&self.db, files).await
    }

    pub(super) async fn resolve_drive_dir_id_impl(
        &self,
        drive_id: &str,
        remote_path: &str,
    ) -> AppResult<Option<String>> {
        let normalized = normalize_remote_path(remote_path);
        drive_file::Entity::find()
            .filter(drive_file::Column::DriveId.eq(drive_id))
            .filter(drive_file::Column::RemotePath.eq(normalized))
            .filter(drive_file::Column::IsDir.eq(true))
            .select_only()
            .column(drive_file::Column::RemoteFileId)
            .into_tuple::<String>()
            .one(&self.db)
            .await
            .map_err(AppError::from)
    }

    pub(super) async fn list_drive_files_by_drive_impl(
        &self,
        drive_id: &str,
    ) -> AppResult<Vec<DriveFileRecord>> {
        drive_file::Entity::find()
            .filter(drive_file::Column::DriveId.eq(drive_id))
            .order_by_asc(drive_file::Column::Id)
            .all(&self.db)
            .await?
            .into_iter()
            .map(drive_file_to_record)
            .collect()
    }

    pub(super) async fn list_all_library_files_impl(
        &self,
    ) -> AppResult<Vec<LibraryFileWithDriveRecord>> {
        let files = library_file::Entity::find()
            .order_by_asc(library_file::Column::Id)
            .all(&self.db)
            .await?;
        hydrate_library_files_with_drive(&self.db, files).await
    }

    pub(super) async fn list_media_items_impl(&self) -> AppResult<Vec<MediaItemSummary>> {
        let items = media_item::Entity::find()
            .order_by_asc(media_item::Column::Id)
            .all(&self.db)
            .await?;
        summarize_media_items(&self.db, items).await
    }

    pub(super) async fn search_media_items_impl(
        &self,
        keyword: &str,
        limit: u64,
    ) -> AppResult<Vec<MediaItemSummary>> {
        let trimmed = keyword.trim();
        if trimmed.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let pattern = format!("%{}%", escape_like_pattern(trimmed));
        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
        let stmt = if let Ok(tmdb_num) = trimmed.parse::<i32>() {
            Statement::from_sql_and_values(
                DbBackend::Sqlite,
                r#"
                SELECT * FROM "media_item"
                WHERE "title" LIKE ? ESCAPE '\'
                   OR "original_title" LIKE ? ESCAPE '\'
                   OR "library_dir_rel_path" LIKE ? ESCAPE '\'
                   OR "tmdb_id" = ?
                ORDER BY "updated_at" DESC, "id" DESC
                LIMIT ?
                "#,
                [
                    pattern.clone().into(),
                    pattern.clone().into(),
                    pattern.into(),
                    tmdb_num.into(),
                    limit_i64.into(),
                ],
            )
        } else {
            Statement::from_sql_and_values(
                DbBackend::Sqlite,
                r#"
                SELECT * FROM "media_item"
                WHERE "title" LIKE ? ESCAPE '\'
                   OR "original_title" LIKE ? ESCAPE '\'
                   OR "library_dir_rel_path" LIKE ? ESCAPE '\'
                ORDER BY "updated_at" DESC, "id" DESC
                LIMIT ?
                "#,
                [
                    pattern.clone().into(),
                    pattern.clone().into(),
                    pattern.into(),
                    limit_i64.into(),
                ],
            )
        };
        let rows = media_item::Model::find_by_statement(stmt)
            .all(&self.db)
            .await?;
        summarize_media_items(&self.db, rows).await
    }

    pub(super) async fn get_media_item_tree_impl(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
    ) -> AppResult<Option<MediaItemTree>> {
        let tmdb_i32 = to_i32(tmdb_id, "tmdb_id")?;
        let Some(item_model) = media_item::Entity::find()
            .filter(media_item::Column::MediaType.eq(media_type.as_str()))
            .filter(media_item::Column::TmdbId.eq(tmdb_i32))
            .one(&self.db)
            .await?
        else {
            return Ok(None);
        };
        build_media_item_tree(&self.db, item_model).await.map(Some)
    }

    pub(super) async fn get_media_item_tree_by_id_impl(
        &self,
        media_item_id: i64,
    ) -> AppResult<Option<MediaItemTree>> {
        let Some(item_model) = media_item::Entity::find_by_id(media_item_id)
            .one(&self.db)
            .await?
        else {
            return Ok(None);
        };
        build_media_item_tree(&self.db, item_model).await.map(Some)
    }

    pub(super) async fn list_drive_sync_states_impl(&self) -> AppResult<Vec<DriveSyncStateRecord>> {
        drive_sync_state::Entity::find()
            .order_by_asc(drive_sync_state::Column::DriveId)
            .all(&self.db)
            .await?
            .into_iter()
            .map(drive_sync_state_to_record)
            .collect()
    }

    pub(super) async fn list_media_item_catalog_rows_impl(
        &self,
    ) -> AppResult<Vec<MediaItemCatalogRow>> {
        let items = media_item::Entity::find()
            .order_by_asc(media_item::Column::Id)
            .all(&self.db)
            .await?;
        if items.is_empty() {
            return Ok(Vec::new());
        }

        let item_ids: Vec<i64> = items.iter().map(|i| i.id).collect();
        let mut files = Vec::new();
        let mut seasons = Vec::new();
        let mut episodes = Vec::new();
        for chunk in item_ids.chunks(SQLITE_IN_CHUNK_SIZE) {
            files.extend(
                library_file::Entity::find()
                    .filter(library_file::Column::MediaItemId.is_in(chunk.iter().copied()))
                    .all(&self.db)
                    .await?,
            );
            seasons.extend(
                media_season::Entity::find()
                    .filter(media_season::Column::MediaItemId.is_in(chunk.iter().copied()))
                    .select_only()
                    .column(media_season::Column::MediaItemId)
                    .into_tuple::<i64>()
                    .all(&self.db)
                    .await?,
            );
            episodes.extend(
                media_episode::Entity::find()
                    .filter(media_episode::Column::MediaItemId.is_in(chunk.iter().copied()))
                    .select_only()
                    .column(media_episode::Column::MediaItemId)
                    .into_tuple::<i64>()
                    .all(&self.db)
                    .await?,
            );
        }

        let drive_file_ids: Vec<i64> = files
            .iter()
            .map(|f| f.active_drive_file_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut drive_ids_by_df: HashMap<i64, String> = HashMap::new();
        for chunk in drive_file_ids.chunks(SQLITE_IN_CHUNK_SIZE) {
            let rows = drive_file::Entity::find()
                .filter(drive_file::Column::Id.is_in(chunk.iter().copied()))
                .select_only()
                .column(drive_file::Column::Id)
                .column(drive_file::Column::DriveId)
                .into_tuple::<(i64, String)>()
                .all(&self.db)
                .await?;
            drive_ids_by_df.extend(rows);
        }

        #[derive(Default)]
        struct ItemStats {
            drives: BTreeSet<String>,
            file_count: u64,
            total_size: u64,
            resolutions: BTreeSet<String>,
            video_codecs: BTreeSet<String>,
            hdr_formats: BTreeSet<String>,
            season_count: u64,
            episode_count: u64,
        }

        let mut stats: HashMap<i64, ItemStats> = HashMap::new();
        for item_id in seasons {
            stats.entry(item_id).or_default().season_count += 1;
        }
        for item_id in episodes {
            stats.entry(item_id).or_default().episode_count += 1;
        }
        for file in files {
            let entry = stats.entry(file.media_item_id).or_default();
            entry.file_count += 1;
            entry.total_size = entry
                .total_size
                .saturating_add(to_u64(file.size, "library_file.size")?);
            if let Some(drive_id) = drive_ids_by_df.get(&file.active_drive_file_id) {
                entry.drives.insert(drive_id.clone());
            }
            if let Some(res) = file.resolution.filter(|s| !s.trim().is_empty()) {
                entry.resolutions.insert(res);
            }
            if let Some(codec) = file.video_codec.filter(|s| !s.trim().is_empty()) {
                entry.video_codecs.insert(codec);
            }
            if let Some(hdr) = file.hdr.filter(|s| !s.trim().is_empty()) {
                entry.hdr_formats.insert(hdr);
            }
        }

        items
            .into_iter()
            .map(|item| {
                let id = item.id;
                let entry = stats.remove(&id).unwrap_or_default();
                Ok(MediaItemCatalogRow {
                    item: media_item_to_record(item)?,
                    drive_ids: entry.drives.into_iter().collect(),
                    library_file_count: entry.file_count,
                    season_count: entry.season_count,
                    episode_count: entry.episode_count,
                    total_size: entry.total_size,
                    resolutions: entry.resolutions.into_iter().collect(),
                    video_codecs: entry.video_codecs.into_iter().collect(),
                    hdr_formats: entry.hdr_formats.into_iter().collect(),
                })
            })
            .collect()
    }

    pub(super) async fn list_unbound_active_drive_files_impl(
        &self,
    ) -> AppResult<Vec<DriveFileRecord>> {
        let stmt = Statement::from_string(
            DbBackend::Sqlite,
            r#"
            SELECT * FROM "drive_file"
            WHERE "is_dir" = 0
              AND "sync_state" = 'active'
              AND "is_orphaned" = 0
              AND NOT EXISTS (
                  SELECT 1 FROM "library_file"
                  WHERE "library_file"."active_drive_file_id" = "drive_file"."id"
              )
            ORDER BY "id" ASC
            "#,
        );
        drive_file::Model::find_by_statement(stmt)
            .all(&self.db)
            .await?
            .into_iter()
            .map(drive_file_to_record)
            .collect()
    }

    pub(super) async fn list_orphaned_drive_files_impl(&self) -> AppResult<Vec<DriveFileRecord>> {
        drive_file::Entity::find()
            .filter(drive_file::Column::IsOrphaned.eq(true))
            .order_by_asc(drive_file::Column::Id)
            .all(&self.db)
            .await?
            .into_iter()
            .map(drive_file_to_record)
            .collect()
    }

    pub(super) async fn get_drive_file_by_id_impl(
        &self,
        drive_file_id: i64,
    ) -> AppResult<Option<DriveFileRecord>> {
        drive_file::Entity::find_by_id(drive_file_id)
            .one(&self.db)
            .await?
            .map(drive_file_to_record)
            .transpose()
    }

    pub(super) async fn is_drive_file_bound_impl(&self, drive_file_id: i64) -> AppResult<bool> {
        let found = library_file::Entity::find()
            .filter(library_file::Column::ActiveDriveFileId.eq(drive_file_id))
            .select_only()
            .column(library_file::Column::Id)
            .into_tuple::<i64>()
            .one(&self.db)
            .await?;
        Ok(found.is_some())
    }
}

async fn fetch_items_map<C: ConnectionTrait>(
    db: &C,
    ids: &[i64],
) -> AppResult<HashMap<i64, crate::application::ports::MediaItemRecord>> {
    let mut map = HashMap::new();
    for chunk in ids.chunks(SQLITE_IN_CHUNK_SIZE) {
        let models = media_item::Entity::find()
            .filter(media_item::Column::Id.is_in(chunk.iter().copied()))
            .all(db)
            .await?;
        for model in models {
            let rec = media_item_to_record(model)?;
            map.insert(rec.id, rec);
        }
    }
    Ok(map)
}

async fn fetch_episodes_map<C: ConnectionTrait>(
    db: &C,
    ids: &[i64],
) -> AppResult<HashMap<i64, crate::application::ports::MediaEpisodeRecord>> {
    let mut map = HashMap::new();
    for chunk in ids.chunks(SQLITE_IN_CHUNK_SIZE) {
        let models = media_episode::Entity::find()
            .filter(media_episode::Column::Id.is_in(chunk.iter().copied()))
            .all(db)
            .await?;
        for model in models {
            let rec = media_episode_to_record(model)?;
            map.insert(rec.id, rec);
        }
    }
    Ok(map)
}

async fn fetch_drive_files_map<C: ConnectionTrait>(
    db: &C,
    ids: &[i64],
) -> AppResult<HashMap<i64, DriveFileRecord>> {
    let mut map = HashMap::new();
    for chunk in ids.chunks(SQLITE_IN_CHUNK_SIZE) {
        let models = drive_file::Entity::find()
            .filter(drive_file::Column::Id.is_in(chunk.iter().copied()))
            .all(db)
            .await?;
        for model in models {
            let rec = drive_file_to_record(model)?;
            map.insert(rec.id, rec);
        }
    }
    Ok(map)
}

async fn hydrate_library_files_with_drive<C: ConnectionTrait>(
    db: &C,
    library_files: Vec<library_file::Model>,
) -> AppResult<Vec<LibraryFileWithDriveRecord>> {
    if library_files.is_empty() {
        return Ok(Vec::new());
    }

    let item_ids: Vec<i64> = library_files
        .iter()
        .map(|f| f.media_item_id)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let episode_ids: Vec<i64> = library_files
        .iter()
        .filter_map(|f| f.media_episode_id)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let drive_file_ids: Vec<i64> = library_files
        .iter()
        .map(|f| f.active_drive_file_id)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();

    let items = fetch_items_map(db, &item_ids).await?;
    let episodes = fetch_episodes_map(db, &episode_ids).await?;
    let drive_files = fetch_drive_files_map(db, &drive_file_ids).await?;

    let mut out = Vec::with_capacity(library_files.len());
    for lf in library_files {
        let lf_rec = library_file_to_record(lf)?;
        let media_item = items.get(&lf_rec.media_item_id).cloned().ok_or_else(|| {
            AppError::Database(
                format!(
                    "missing media_item {} for library_file {}",
                    lf_rec.media_item_id, lf_rec.id
                ),
                false,
            )
        })?;
        let (season_number, episode_number) = match lf_rec.media_episode_id {
            Some(ep_id) => {
                let ep = episodes.get(&ep_id).ok_or_else(|| {
                    AppError::Database(
                        format!(
                            "missing media_episode {ep_id} for library_file {}",
                            lf_rec.id
                        ),
                        false,
                    )
                })?;
                (Some(ep.season_number), Some(ep.episode_number))
            }
            None => (None, None),
        };
        let drive_file = drive_files
            .get(&lf_rec.active_drive_file_id)
            .cloned()
            .ok_or_else(|| {
                AppError::Database(
                    format!(
                        "missing drive_file {} for library_file {}",
                        lf_rec.active_drive_file_id, lf_rec.id
                    ),
                    false,
                )
            })?;
        out.push(LibraryFileWithDriveRecord {
            media_item,
            season_number,
            episode_number,
            library_file: lf_rec,
            drive_file,
        });
    }

    Ok(out)
}

async fn summarize_media_items<C: ConnectionTrait>(
    db: &C,
    items: Vec<media_item::Model>,
) -> AppResult<Vec<MediaItemSummary>> {
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let item_ids: Vec<i64> = items.iter().map(|i| i.id).collect();
    let mut files = Vec::new();
    for chunk in item_ids.chunks(SQLITE_IN_CHUNK_SIZE) {
        let mut batch = library_file::Entity::find()
            .filter(library_file::Column::MediaItemId.is_in(chunk.iter().copied()))
            .all(db)
            .await?;
        files.append(&mut batch);
    }

    let drive_file_ids: Vec<i64> = files
        .iter()
        .map(|f| f.active_drive_file_id)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut drive_ids_by_df: HashMap<i64, String> = HashMap::new();
    for chunk in drive_file_ids.chunks(SQLITE_IN_CHUNK_SIZE) {
        let rows = drive_file::Entity::find()
            .filter(drive_file::Column::Id.is_in(chunk.iter().copied()))
            .select_only()
            .column(drive_file::Column::Id)
            .column(drive_file::Column::DriveId)
            .into_tuple::<(i64, String)>()
            .all(db)
            .await?;
        drive_ids_by_df.extend(rows);
    }

    let mut counts: HashMap<i64, u64> = HashMap::new();
    let mut drives: HashMap<i64, BTreeSet<String>> = HashMap::new();
    for file in files {
        *counts.entry(file.media_item_id).or_default() += 1;
        if let Some(drive_id) = drive_ids_by_df.get(&file.active_drive_file_id) {
            drives
                .entry(file.media_item_id)
                .or_default()
                .insert(drive_id.clone());
        }
    }

    items
        .into_iter()
        .map(|item| {
            let id = item.id;
            Ok(MediaItemSummary {
                item: media_item_to_record(item)?,
                drive_ids: drives
                    .remove(&id)
                    .map(|set| set.into_iter().collect())
                    .unwrap_or_default(),
                library_file_count: counts.get(&id).copied().unwrap_or(0),
            })
        })
        .collect()
}

async fn build_media_item_tree<C: ConnectionTrait>(
    db: &C,
    item_model: media_item::Model,
) -> AppResult<MediaItemTree> {
    let item = media_item_to_record(item_model)?;
    let all_files = library_file::Entity::find()
        .filter(library_file::Column::MediaItemId.eq(item.id))
        .order_by_asc(library_file::Column::Id)
        .all(db)
        .await?;
    let hydrated = hydrate_library_files_with_drive(db, all_files).await?;

    let mut movie_files = Vec::new();
    let mut files_by_episode: HashMap<i64, Vec<LibraryFileWithDriveRecord>> = HashMap::new();
    for file in hydrated {
        if let Some(ep_id) = file.library_file.media_episode_id {
            files_by_episode.entry(ep_id).or_default().push(file);
        } else {
            movie_files.push(file);
        }
    }

    let seasons_models = media_season::Entity::find()
        .filter(media_season::Column::MediaItemId.eq(item.id))
        .order_by_asc(media_season::Column::SeasonNumber)
        .all(db)
        .await?;
    let episodes_models = media_episode::Entity::find()
        .filter(media_episode::Column::MediaItemId.eq(item.id))
        .order_by_asc(media_episode::Column::SeasonNumber)
        .order_by_asc(media_episode::Column::EpisodeNumber)
        .all(db)
        .await?;

    let mut episodes_by_season: HashMap<i64, Vec<MediaEpisodeTree>> = HashMap::new();
    for ep_model in episodes_models {
        let ep = media_episode_to_record(ep_model)?;
        let files = files_by_episode.remove(&ep.id).unwrap_or_default();
        episodes_by_season
            .entry(ep.media_season_id)
            .or_default()
            .push(MediaEpisodeTree { episode: ep, files });
    }

    let mut seasons = Vec::with_capacity(seasons_models.len());
    for s_model in seasons_models {
        let season = media_season_to_record(s_model)?;
        let episodes = episodes_by_season.remove(&season.id).unwrap_or_default();
        seasons.push(MediaSeasonTree { season, episodes });
    }

    Ok(MediaItemTree {
        item,
        movie_files,
        seasons,
    })
}
