use std::collections::{BTreeSet, HashMap};

use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, Condition, ConnectionTrait, DbBackend, DbErr,
    EntityTrait, FromQueryResult, QueryFilter, QueryOrder, QuerySelect, Statement,
    TransactionSession, TransactionTrait,
};

use crate::{
    application::ports::{
        CommitLibraryFileInput, CommitLibraryFileResult, DriveDirInput, DriveFileRecord,
        DriveFileSyncState, DriveFileUpsert, LibraryFileRecord, LibraryFileWithDriveRecord,
        MediaEpisodeRecord, MediaEpisodeTree, MediaItemRecord, MediaItemSummary, MediaItemTree,
        MediaItemUpsert, MediaSeasonRecord, MediaSeasonTree, ReconcileInventoryResult,
    },
    domain::{
        library::{LibraryFileRole, path_mapping::normalize_remote_path},
        media::MediaType,
        share::FileHash,
    },
    error::{AppError, AppResult},
    infrastructure::entity::model::{
        drive_file, library_file, media_episode, media_item, media_season,
    },
};

#[cfg_attr(not(test), allow(dead_code))]
pub fn map_db_err(err: DbErr) -> AppError {
    let msg = err.to_string();
    if msg.contains("UNIQUE") || msg.contains("FOREIGN KEY") || msg.contains("CHECK") {
        AppError::InvalidParameter(msg)
    } else {
        AppError::from(err)
    }
}

#[cfg_attr(not(test), allow(dead_code))]
fn escape_like_pattern(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

#[cfg_attr(not(test), allow(dead_code))]
fn to_i32(value: u32, field: &str) -> AppResult<i32> {
    i32::try_from(value)
        .map_err(|_| AppError::InvalidParameter(format!("{field} {value} out of range")))
}

#[cfg_attr(not(test), allow(dead_code))]
fn to_i64(value: u64, field: &str) -> AppResult<i64> {
    i64::try_from(value)
        .map_err(|_| AppError::InvalidParameter(format!("{field} {value} out of range")))
}

fn to_u32(value: i32, field: &str) -> AppResult<u32> {
    u32::try_from(value)
        .map_err(|_| AppError::Database(format!("negative {field}: {value}"), false))
}

fn to_u64(value: i64, field: &str) -> AppResult<u64> {
    u64::try_from(value)
        .map_err(|_| AppError::Database(format!("negative {field}: {value}"), false))
}

fn hash_from_cols(
    hash_type: Option<String>,
    hash_value: Option<String>,
) -> AppResult<Option<FileHash>> {
    match (hash_type, hash_value) {
        (None, None) => Ok(None),
        (Some(ht), Some(hv)) => FileHash::from_type_and_value(&ht, &hv)
            .map(Some)
            .ok_or_else(|| {
                AppError::Database(format!("invalid stored file hash ({ht}, {hv})"), false)
            }),
        _ => Err(AppError::Database(
            "inconsistent partial hash columns in database".to_owned(),
            false,
        )),
    }
}

fn media_item_to_record(model: media_item::Model) -> AppResult<MediaItemRecord> {
    let media_type = MediaType::from_str(&model.media_type).ok_or_else(|| {
        AppError::Database(format!("invalid media_type: {}", model.media_type), false)
    })?;
    Ok(MediaItemRecord {
        id: model.id,
        media_type,
        tmdb_id: to_u32(model.tmdb_id, "tmdb_id")?,
        title: model.title,
        original_title: model.original_title,
        year: model.year,
        category: model.category,
        subcategory: model.subcategory,
        library_dir_rel_path: model.library_dir_rel_path,
        created_at: model.created_at,
        updated_at: model.updated_at,
    })
}

#[cfg_attr(not(test), allow(dead_code))]
fn media_season_to_record(model: media_season::Model) -> AppResult<MediaSeasonRecord> {
    Ok(MediaSeasonRecord {
        id: model.id,
        media_item_id: model.media_item_id,
        season_number: to_u32(model.season_number, "season_number")?,
        rel_path: model.rel_path,
        created_at: model.created_at,
        updated_at: model.updated_at,
    })
}

fn media_episode_to_record(model: media_episode::Model) -> AppResult<MediaEpisodeRecord> {
    Ok(MediaEpisodeRecord {
        id: model.id,
        media_item_id: model.media_item_id,
        media_season_id: model.media_season_id,
        season_number: to_u32(model.season_number, "season_number")?,
        episode_number: to_u32(model.episode_number, "episode_number")?,
        second_episode_number: model
            .second_episode_number
            .map(|v| to_u32(v, "second_episode_number"))
            .transpose()?,
        created_at: model.created_at,
        updated_at: model.updated_at,
    })
}

fn drive_file_to_record(model: drive_file::Model) -> AppResult<DriveFileRecord> {
    let sync_state = DriveFileSyncState::from_str(&model.sync_state).ok_or_else(|| {
        AppError::Database(format!("invalid sync_state: {}", model.sync_state), false)
    })?;
    Ok(DriveFileRecord {
        id: model.id,
        drive_id: model.drive_id,
        remote_file_id: model.remote_file_id,
        parent_remote_file_id: model.parent_remote_file_id,
        file_name: model.file_name,
        remote_path: model.remote_path,
        is_dir: model.is_dir,
        size: to_u64(model.size, "drive_file.size")?,
        hash: hash_from_cols(model.hash_type, model.hash_value)?,
        provider_meta_json: model.provider_meta_json,
        sync_state,
        sync_generation: model.sync_generation,
        is_orphaned: model.is_orphaned,
        orphaned_reason: model.orphaned_reason,
        created_at: model.created_at,
        updated_at: model.updated_at,
    })
}

fn library_file_to_record(model: library_file::Model) -> AppResult<LibraryFileRecord> {
    let file_role = LibraryFileRole::from_str(&model.file_role).ok_or_else(|| {
        AppError::Database(format!("invalid file_role: {}", model.file_role), false)
    })?;
    Ok(LibraryFileRecord {
        id: model.id,
        media_item_id: model.media_item_id,
        media_episode_id: model.media_episode_id,
        file_role,
        subtitle_lang: model.subtitle_lang,
        logical_rel_path: model.logical_rel_path,
        file_name: model.file_name,
        extension: model.extension,
        size: to_u64(model.size, "library_file.size")?,
        hash: hash_from_cols(model.hash_type, model.hash_value)?,
        resolution: model.resolution,
        quality: model.quality,
        video_codec: model.video_codec,
        audio_codec: model.audio_codec,
        hdr: model.hdr,
        release_group: model.release_group,
        active_drive_file_id: model.active_drive_file_id,
        created_at: model.created_at,
        updated_at: model.updated_at,
    })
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

    let items = media_item::Entity::find()
        .filter(media_item::Column::Id.is_in(item_ids))
        .all(db)
        .await?
        .into_iter()
        .map(|m| media_item_to_record(m).map(|r| (r.id, r)))
        .collect::<AppResult<HashMap<_, _>>>()?;

    let episodes = if episode_ids.is_empty() {
        HashMap::new()
    } else {
        media_episode::Entity::find()
            .filter(media_episode::Column::Id.is_in(episode_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|m| media_episode_to_record(m).map(|r| (r.id, r)))
            .collect::<AppResult<HashMap<_, _>>>()?
    };

    let drive_files = drive_file::Entity::find()
        .filter(drive_file::Column::Id.is_in(drive_file_ids))
        .all(db)
        .await?
        .into_iter()
        .map(|m| drive_file_to_record(m).map(|r| (r.id, r)))
        .collect::<AppResult<HashMap<_, _>>>()?;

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

pub async fn get_library_file_with_drive_file<C: ConnectionTrait>(
    db: &C,
    library_file_id: i64,
) -> AppResult<Option<LibraryFileWithDriveRecord>> {
    let Some(lf) = library_file::Entity::find_by_id(library_file_id)
        .one(db)
        .await?
    else {
        return Ok(None);
    };
    let mut rows = hydrate_library_files_with_drive(db, vec![lf]).await?;
    Ok(rows.pop())
}

#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_drive_file_by_remote_id<C: ConnectionTrait>(
    db: &C,
    drive_id: &str,
    remote_file_id: &str,
) -> AppResult<Option<DriveFileRecord>> {
    drive_file::Entity::find()
        .filter(drive_file::Column::DriveId.eq(drive_id))
        .filter(drive_file::Column::RemoteFileId.eq(remote_file_id))
        .one(db)
        .await?
        .map(drive_file_to_record)
        .transpose()
}

pub async fn find_drive_files_by_remote_id<C: ConnectionTrait>(
    db: &C,
    remote_file_id: &str,
) -> AppResult<Vec<DriveFileRecord>> {
    drive_file::Entity::find()
        .filter(drive_file::Column::RemoteFileId.eq(remote_file_id))
        .order_by_asc(drive_file::Column::Id)
        .all(db)
        .await?
        .into_iter()
        .map(drive_file_to_record)
        .collect()
}

pub async fn has_any_drive_files<C: ConnectionTrait>(db: &C, drive_id: &str) -> AppResult<bool> {
    let found = drive_file::Entity::find()
        .filter(drive_file::Column::DriveId.eq(drive_id))
        .select_only()
        .column(drive_file::Column::Id)
        .into_tuple::<i64>()
        .one(db)
        .await?;
    Ok(found.is_some())
}

#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_media_library_files<C: ConnectionTrait>(
    db: &C,
    media_type: MediaType,
    tmdb_id: u32,
    season_number: Option<u32>,
    episode_number: Option<u32>,
) -> AppResult<Vec<LibraryFileWithDriveRecord>> {
    let tmdb_id_i32 = to_i32(tmdb_id, "tmdb_id")?;
    let Some(item) = media_item::Entity::find()
        .filter(media_item::Column::MediaType.eq(media_type.as_str()))
        .filter(media_item::Column::TmdbId.eq(tmdb_id_i32))
        .one(db)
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
                    .one(db)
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
                    .all(db)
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
                    .all(db)
                    .await?;
                if ep_ids.is_empty() {
                    return Ok(Vec::new());
                }
                query = query.filter(library_file::Column::MediaEpisodeId.is_in(ep_ids));
            }
            (None, None) => {}
        },
    }

    let files = query.all(db).await?;
    hydrate_library_files_with_drive(db, files).await
}

#[cfg_attr(not(test), allow(dead_code))]
async fn upsert_media_item<C: ConnectionTrait>(
    db: &C,
    input: &MediaItemUpsert,
) -> AppResult<media_item::Model> {
    let tmdb_id = to_i32(input.tmdb_id, "tmdb_id")?;
    let now = Utc::now();
    if let Some(existing) = media_item::Entity::find()
        .filter(media_item::Column::MediaType.eq(input.media_type.as_str()))
        .filter(media_item::Column::TmdbId.eq(tmdb_id))
        .one(db)
        .await?
    {
        let mut active: media_item::ActiveModel = existing.into();
        active.title = Set(input.title.clone());
        active.original_title = Set(input.original_title.clone());
        active.year = Set(input.year.clone());
        active.category = Set(input.category.clone());
        active.subcategory = Set(input.subcategory.clone());
        active.library_dir_rel_path = Set(input.library_dir_rel_path.clone());
        active.updated_at = Set(now);
        return active.update(db).await.map_err(map_db_err);
    }

    let active = media_item::ActiveModel {
        media_type: Set(input.media_type.as_str().to_owned()),
        tmdb_id: Set(tmdb_id),
        title: Set(input.title.clone()),
        original_title: Set(input.original_title.clone()),
        year: Set(input.year.clone()),
        category: Set(input.category.clone()),
        subcategory: Set(input.subcategory.clone()),
        library_dir_rel_path: Set(input.library_dir_rel_path.clone()),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    };
    active.insert(db).await.map_err(map_db_err)
}

#[cfg_attr(not(test), allow(dead_code))]
async fn upsert_media_season<C: ConnectionTrait>(
    db: &C,
    media_item_id: i64,
    season_number: u32,
    rel_path: &str,
) -> AppResult<media_season::Model> {
    let season_i32 = to_i32(season_number, "season_number")?;
    let now = Utc::now();
    if let Some(existing) = media_season::Entity::find()
        .filter(media_season::Column::MediaItemId.eq(media_item_id))
        .filter(media_season::Column::SeasonNumber.eq(season_i32))
        .one(db)
        .await?
    {
        let mut active: media_season::ActiveModel = existing.into();
        active.rel_path = Set(rel_path.to_owned());
        active.updated_at = Set(now);
        return active.update(db).await.map_err(map_db_err);
    }

    let active = media_season::ActiveModel {
        media_item_id: Set(media_item_id),
        season_number: Set(season_i32),
        rel_path: Set(rel_path.to_owned()),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    };
    active.insert(db).await.map_err(map_db_err)
}

#[cfg_attr(not(test), allow(dead_code))]
async fn upsert_media_episode<C: ConnectionTrait>(
    db: &C,
    media_item_id: i64,
    media_season_id: i64,
    season_number: u32,
    episode_number: u32,
    second_episode_number: Option<u32>,
) -> AppResult<media_episode::Model> {
    let season_i32 = to_i32(season_number, "season_number")?;
    let ep_i32 = to_i32(episode_number, "episode_number")?;
    let second_ep_i32 = second_episode_number
        .map(|v| to_i32(v, "second_episode_number"))
        .transpose()?;
    let now = Utc::now();
    if let Some(existing) = media_episode::Entity::find()
        .filter(media_episode::Column::MediaItemId.eq(media_item_id))
        .filter(media_episode::Column::SeasonNumber.eq(season_i32))
        .filter(media_episode::Column::EpisodeNumber.eq(ep_i32))
        .one(db)
        .await?
    {
        let mut active: media_episode::ActiveModel = existing.into();
        active.media_season_id = Set(media_season_id);
        active.second_episode_number = Set(second_ep_i32);
        active.updated_at = Set(now);
        return active.update(db).await.map_err(map_db_err);
    }

    let active = media_episode::ActiveModel {
        media_item_id: Set(media_item_id),
        media_season_id: Set(media_season_id),
        season_number: Set(season_i32),
        episode_number: Set(ep_i32),
        second_episode_number: Set(second_ep_i32),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    };
    active.insert(db).await.map_err(map_db_err)
}

#[cfg_attr(not(test), allow(dead_code))]
async fn upsert_single_drive_file<C: ConnectionTrait>(
    db: &C,
    input: &DriveFileUpsert,
    sync_generation: Option<i64>,
    clear_orphan: bool,
) -> AppResult<drive_file::Model> {
    let size = to_i64(input.size, "drive_file.size")?;
    let normalized_path = normalize_remote_path(&input.remote_path);
    let hash_type = input.hash.as_ref().map(|h| h.hash_type().to_owned());
    let hash_value = input.hash.as_ref().map(|h| h.hash_value().to_owned());
    let now = Utc::now();

    if let Some(existing) = drive_file::Entity::find()
        .filter(drive_file::Column::DriveId.eq(&input.drive_id))
        .filter(drive_file::Column::RemoteFileId.eq(&input.remote_file_id))
        .one(db)
        .await?
    {
        let mut active: drive_file::ActiveModel = existing.into();
        active.parent_remote_file_id = Set(input.parent_remote_file_id.clone());
        active.file_name = Set(input.file_name.clone());
        active.remote_path = Set(normalized_path);
        active.is_dir = Set(input.is_dir);
        active.size = Set(size);
        active.hash_type = Set(hash_type);
        active.hash_value = Set(hash_value);
        active.provider_meta_json = Set(input.provider_meta_json.clone());
        active.sync_state = Set(DriveFileSyncState::Active.as_str().to_owned());
        if let Some(sync_gen) = sync_generation {
            active.sync_generation = Set(Some(sync_gen));
        }
        if clear_orphan {
            active.is_orphaned = Set(false);
            active.orphaned_reason = Set(None);
        }
        active.updated_at = Set(now);
        return active.update(db).await.map_err(map_db_err);
    }

    let active = drive_file::ActiveModel {
        drive_id: Set(input.drive_id.clone()),
        remote_file_id: Set(input.remote_file_id.clone()),
        parent_remote_file_id: Set(input.parent_remote_file_id.clone()),
        file_name: Set(input.file_name.clone()),
        remote_path: Set(normalized_path),
        is_dir: Set(input.is_dir),
        size: Set(size),
        hash_type: Set(hash_type),
        hash_value: Set(hash_value),
        provider_meta_json: Set(input.provider_meta_json.clone()),
        sync_state: Set(DriveFileSyncState::Active.as_str().to_owned()),
        sync_generation: Set(sync_generation),
        is_orphaned: Set(false),
        orphaned_reason: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    };
    active.insert(db).await.map_err(map_db_err)
}

#[cfg_attr(not(test), allow(dead_code))]
pub async fn commit_library_file_binding<C>(
    db: &C,
    input: &CommitLibraryFileInput,
) -> AppResult<CommitLibraryFileResult>
where
    C: ConnectionTrait + TransactionTrait,
{
    if input.drive_file.is_dir {
        return Err(AppError::InvalidParameter(
            "cannot bind library_file to a directory drive_file".to_owned(),
        ));
    }
    match (input.media_item.media_type, &input.episode) {
        (MediaType::Movie, Some(_)) => {
            return Err(AppError::InvalidParameter(
                "movie library_file cannot include episode slot".to_owned(),
            ));
        }
        (MediaType::Tv, None) => {
            return Err(AppError::InvalidParameter(
                "tv library_file requires episode slot".to_owned(),
            ));
        }
        _ => {}
    }

    let txn = db.begin().await?;
    let item_model = upsert_media_item(&txn, &input.media_item).await?;
    let episode_model = match &input.episode {
        Some(ep) => {
            let season =
                upsert_media_season(&txn, item_model.id, ep.season_number, &ep.season_rel_path)
                    .await?;
            let episode = upsert_media_episode(
                &txn,
                item_model.id,
                season.id,
                ep.season_number,
                ep.episode_number,
                ep.second_episode_number,
            )
            .await?;
            Some(episode)
        }
        None => None,
    };

    let new_drive_model = upsert_single_drive_file(&txn, &input.drive_file, None, true).await?;
    let existing_lf = match input.library_file.file_role {
        LibraryFileRole::Video => {
            let mut q = library_file::Entity::find()
                .filter(library_file::Column::MediaItemId.eq(item_model.id))
                .filter(library_file::Column::FileRole.eq(LibraryFileRole::Video.as_str()));
            q = match &episode_model {
                Some(ep) => q.filter(library_file::Column::MediaEpisodeId.eq(ep.id)),
                None => q.filter(library_file::Column::MediaEpisodeId.is_null()),
            };
            q.one(&txn).await?
        }
        LibraryFileRole::Subtitle => {
            library_file::Entity::find()
                .filter(
                    library_file::Column::LogicalRelPath.eq(&input.library_file.logical_rel_path),
                )
                .one(&txn)
                .await?
        }
    };

    let now = Utc::now();
    let (lf_model, replaced_drive_file) = if let Some(existing) = existing_lf {
        let old_drive_id = existing.active_drive_file_id;
        let replaced = if old_drive_id != new_drive_model.id {
            drive_file::Entity::find_by_id(old_drive_id)
                .one(&txn)
                .await?
                .map(drive_file_to_record)
                .transpose()?
        } else {
            None
        };

        let mut active: library_file::ActiveModel = existing.into();
        active.media_item_id = Set(item_model.id);
        active.media_episode_id = Set(episode_model.as_ref().map(|e| e.id));
        active.file_role = Set(input.library_file.file_role.as_str().to_owned());
        active.subtitle_lang = Set(input.library_file.subtitle_lang.clone());
        active.logical_rel_path = Set(input.library_file.logical_rel_path.clone());
        active.file_name = Set(input.library_file.file_name.clone());
        active.extension = Set(input.library_file.extension.clone());
        active.size = Set(new_drive_model.size);
        active.hash_type = Set(new_drive_model.hash_type.clone());
        active.hash_value = Set(new_drive_model.hash_value.clone());
        active.resolution = Set(input.library_file.resolution.clone());
        active.quality = Set(input.library_file.quality.clone());
        active.video_codec = Set(input.library_file.video_codec.clone());
        active.audio_codec = Set(input.library_file.audio_codec.clone());
        active.hdr = Set(input.library_file.hdr.clone());
        active.release_group = Set(input.library_file.release_group.clone());
        active.active_drive_file_id = Set(new_drive_model.id);
        active.updated_at = Set(now);
        let updated = active.update(&txn).await.map_err(map_db_err)?;
        (updated, replaced)
    } else {
        let active = library_file::ActiveModel {
            media_item_id: Set(item_model.id),
            media_episode_id: Set(episode_model.as_ref().map(|e| e.id)),
            file_role: Set(input.library_file.file_role.as_str().to_owned()),
            subtitle_lang: Set(input.library_file.subtitle_lang.clone()),
            logical_rel_path: Set(input.library_file.logical_rel_path.clone()),
            file_name: Set(input.library_file.file_name.clone()),
            extension: Set(input.library_file.extension.clone()),
            size: Set(new_drive_model.size),
            hash_type: Set(new_drive_model.hash_type.clone()),
            hash_value: Set(new_drive_model.hash_value.clone()),
            resolution: Set(input.library_file.resolution.clone()),
            quality: Set(input.library_file.quality.clone()),
            video_codec: Set(input.library_file.video_codec.clone()),
            audio_codec: Set(input.library_file.audio_codec.clone()),
            hdr: Set(input.library_file.hdr.clone()),
            release_group: Set(input.library_file.release_group.clone()),
            active_drive_file_id: Set(new_drive_model.id),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        };
        let inserted = active.insert(&txn).await.map_err(map_db_err)?;
        (inserted, None)
    };

    let record = LibraryFileWithDriveRecord {
        media_item: media_item_to_record(item_model)?,
        season_number: episode_model
            .as_ref()
            .map(|e| to_u32(e.season_number, "season_number"))
            .transpose()?,
        episode_number: episode_model
            .as_ref()
            .map(|e| to_u32(e.episode_number, "episode_number"))
            .transpose()?,
        library_file: library_file_to_record(lf_model)?,
        drive_file: drive_file_to_record(new_drive_model)?,
    };
    txn.commit().await?;
    Ok(CommitLibraryFileResult {
        record,
        replaced_drive_file,
    })
}

#[cfg_attr(not(test), allow(dead_code))]
pub async fn rebind_library_file<C>(
    db: &C,
    library_file_id: i64,
    new_drive_file_id: i64,
) -> AppResult<Option<DriveFileRecord>>
where
    C: ConnectionTrait + TransactionTrait,
{
    let txn = db.begin().await?;
    let lf = library_file::Entity::find_by_id(library_file_id)
        .one(&txn)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("library_file {library_file_id} not found")))?;
    let new_df = drive_file::Entity::find_by_id(new_drive_file_id)
        .one(&txn)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("drive_file {new_drive_file_id} not found")))?;
    if new_df.is_dir {
        return Err(AppError::InvalidParameter(
            "cannot rebind library_file to a directory drive_file".to_owned(),
        ));
    }

    let old_drive_id = lf.active_drive_file_id;
    if old_drive_id == new_drive_file_id {
        txn.commit().await?;
        return Ok(None);
    }

    let old_df = drive_file::Entity::find_by_id(old_drive_id)
        .one(&txn)
        .await?
        .map(drive_file_to_record)
        .transpose()?;

    let mut active: library_file::ActiveModel = lf.into();
    active.active_drive_file_id = Set(new_drive_file_id);
    active.size = Set(new_df.size);
    active.hash_type = Set(new_df.hash_type);
    active.hash_value = Set(new_df.hash_value);
    active.updated_at = Set(Utc::now());
    active.update(&txn).await.map_err(map_db_err)?;

    txn.commit().await?;
    Ok(old_df)
}

#[cfg_attr(not(test), allow(dead_code))]
pub async fn mark_drive_file_orphaned<C: ConnectionTrait>(
    db: &C,
    drive_file_id: i64,
    reason: &str,
) -> AppResult<()> {
    let existing = drive_file::Entity::find_by_id(drive_file_id)
        .one(db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("drive_file {drive_file_id} not found")))?;
    let mut active: drive_file::ActiveModel = existing.into();
    active.is_orphaned = Set(true);
    active.orphaned_reason = Set(Some(reason.to_owned()));
    active.updated_at = Set(Utc::now());
    active.update(db).await.map_err(map_db_err)?;
    Ok(())
}

#[cfg_attr(not(test), allow(dead_code))]
pub async fn list_orphaned_drive_files<C: ConnectionTrait>(
    db: &C,
    drive_id: Option<&str>,
) -> AppResult<Vec<DriveFileRecord>> {
    let mut query = drive_file::Entity::find()
        .filter(drive_file::Column::IsOrphaned.eq(true))
        .order_by_asc(drive_file::Column::Id);
    if let Some(drive_id) = drive_id {
        query = query.filter(drive_file::Column::DriveId.eq(drive_id));
    }
    query
        .all(db)
        .await?
        .into_iter()
        .map(drive_file_to_record)
        .collect()
}

#[cfg_attr(not(test), allow(dead_code))]
pub async fn delete_drive_file_by_id<C: ConnectionTrait>(
    db: &C,
    drive_file_id: i64,
) -> AppResult<()> {
    drive_file::Entity::delete_by_id(drive_file_id)
        .exec(db)
        .await
        .map_err(map_db_err)?;
    Ok(())
}

#[cfg_attr(not(test), allow(dead_code))]
pub async fn resolve_drive_dir_id<C: ConnectionTrait>(
    db: &C,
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
        .one(db)
        .await
        .map_err(AppError::from)
}

#[cfg_attr(not(test), allow(dead_code))]
pub async fn upsert_drive_dirs<C>(
    db: &C,
    drive_id: &str,
    dirs: &[DriveDirInput],
) -> AppResult<Vec<DriveFileRecord>>
where
    C: ConnectionTrait + TransactionTrait,
{
    if dirs.is_empty() {
        return Ok(Vec::new());
    }
    let txn = db.begin().await?;
    let mut out = Vec::with_capacity(dirs.len());
    for dir in dirs {
        let model = upsert_single_drive_file(
            &txn,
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
        )
        .await?;
        out.push(drive_file_to_record(model)?);
    }
    txn.commit().await?;
    Ok(out)
}

#[cfg_attr(not(test), allow(dead_code))]
pub async fn invalidate_drive_dir_subtree<C>(
    db: &C,
    drive_id: &str,
    remote_path: &str,
) -> AppResult<u64>
where
    C: ConnectionTrait + TransactionTrait,
{
    let normalized = normalize_remote_path(remote_path);
    let txn = db.begin().await?;
    let result = if normalized == "/" {
        drive_file::Entity::delete_many()
            .filter(drive_file::Column::DriveId.eq(drive_id))
            .filter(drive_file::Column::IsDir.eq(true))
            .exec(&txn)
            .await
            .map_err(map_db_err)?
            .rows_affected
    } else {
        let like_prefix = format!("{}/%", escape_like_pattern(&normalized));
        let stmt = Statement::from_sql_and_values(
            DbBackend::Sqlite,
            r#"
            DELETE FROM "drive_file"
            WHERE "drive_id" = ?
              AND "is_dir" = 1
              AND ("remote_path" = ? OR "remote_path" LIKE ? ESCAPE '\')
            "#,
            [drive_id.into(), normalized.into(), like_prefix.into()],
        );
        txn.execute_raw(stmt)
            .await
            .map_err(map_db_err)?
            .rows_affected()
    };
    txn.commit().await?;
    Ok(result)
}

#[cfg_attr(not(test), allow(dead_code))]
pub async fn upsert_drive_files<C>(
    db: &C,
    files: &[DriveFileUpsert],
) -> AppResult<Vec<DriveFileRecord>>
where
    C: ConnectionTrait + TransactionTrait,
{
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let txn = db.begin().await?;
    let mut out = Vec::with_capacity(files.len());
    for file in files {
        let model = upsert_single_drive_file(&txn, file, None, false).await?;
        out.push(drive_file_to_record(model)?);
    }
    txn.commit().await?;
    Ok(out)
}

#[cfg_attr(not(test), allow(dead_code))]
pub async fn reconcile_drive_inventory<C>(
    db: &C,
    drive_id: &str,
    entries: &[DriveFileUpsert],
    sync_generation: i64,
) -> AppResult<ReconcileInventoryResult>
where
    C: ConnectionTrait + TransactionTrait,
{
    let txn = db.begin().await?;
    let mut upserted_count = 0u64;
    for entry in entries {
        if entry.drive_id != drive_id {
            return Err(AppError::InvalidParameter(format!(
                "entry drive_id {} does not match target drive_id {drive_id}",
                entry.drive_id
            )));
        }
        upsert_single_drive_file(&txn, entry, Some(sync_generation), false).await?;
        upserted_count += 1;
    }

    let stale_rows = drive_file::Entity::find()
        .filter(drive_file::Column::DriveId.eq(drive_id))
        .filter(
            Condition::any()
                .add(drive_file::Column::SyncGeneration.is_null())
                .add(drive_file::Column::SyncGeneration.ne(sync_generation)),
        )
        .order_by_asc(drive_file::Column::Id)
        .all(&txn)
        .await?;

    let mut pruned_drive_file_ids = Vec::new();
    let mut missing_bound_drive_files = Vec::new();

    if !stale_rows.is_empty() {
        let stale_ids: Vec<i64> = stale_rows.iter().map(|r| r.id).collect();
        let bound_ids: BTreeSet<i64> = library_file::Entity::find()
            .filter(library_file::Column::ActiveDriveFileId.is_in(stale_ids))
            .select_only()
            .column(library_file::Column::ActiveDriveFileId)
            .into_tuple::<i64>()
            .all(&txn)
            .await?
            .into_iter()
            .collect();

        let mut unbound_ids = Vec::new();
        let now = Utc::now();
        for row in stale_rows {
            if bound_ids.contains(&row.id) {
                let mut active: drive_file::ActiveModel = row.into();
                active.sync_state = Set(DriveFileSyncState::Missing.as_str().to_owned());
                active.updated_at = Set(now);
                let updated = active.update(&txn).await.map_err(map_db_err)?;
                missing_bound_drive_files.push(drive_file_to_record(updated)?);
            } else {
                unbound_ids.push(row.id);
            }
        }

        if !unbound_ids.is_empty() {
            drive_file::Entity::delete_many()
                .filter(drive_file::Column::Id.is_in(unbound_ids.clone()))
                .exec(&txn)
                .await
                .map_err(map_db_err)?;
            pruned_drive_file_ids = unbound_ids;
        }
    }

    txn.commit().await?;
    Ok(ReconcileInventoryResult {
        upserted_count,
        pruned_drive_file_ids,
        missing_bound_drive_files,
    })
}

#[cfg_attr(not(test), allow(dead_code))]
pub async fn list_drive_files_by_drive<C: ConnectionTrait>(
    db: &C,
    drive_id: &str,
) -> AppResult<Vec<DriveFileRecord>> {
    drive_file::Entity::find()
        .filter(drive_file::Column::DriveId.eq(drive_id))
        .order_by_asc(drive_file::Column::Id)
        .all(db)
        .await?
        .into_iter()
        .map(drive_file_to_record)
        .collect()
}

#[cfg_attr(not(test), allow(dead_code))]
pub async fn list_all_library_files<C: ConnectionTrait>(
    db: &C,
) -> AppResult<Vec<LibraryFileWithDriveRecord>> {
    let files = library_file::Entity::find()
        .order_by_asc(library_file::Column::Id)
        .all(db)
        .await?;
    hydrate_library_files_with_drive(db, files).await
}

#[cfg_attr(not(test), allow(dead_code))]
pub async fn delete_library_file<C>(
    db: &C,
    library_file_id: i64,
) -> AppResult<Option<DriveFileRecord>>
where
    C: ConnectionTrait + TransactionTrait,
{
    let txn = db.begin().await?;
    let Some(lf) = library_file::Entity::find_by_id(library_file_id)
        .one(&txn)
        .await?
    else {
        txn.commit().await?;
        return Ok(None);
    };
    let bound_df = drive_file::Entity::find_by_id(lf.active_drive_file_id)
        .one(&txn)
        .await?
        .map(drive_file_to_record)
        .transpose()?;
    library_file::Entity::delete_by_id(library_file_id)
        .exec(&txn)
        .await
        .map_err(map_db_err)?;
    txn.commit().await?;
    Ok(bound_df)
}

#[cfg_attr(not(test), allow(dead_code))]
pub async fn prune_empty_media_nodes<C>(db: &C) -> AppResult<u64>
where
    C: ConnectionTrait + TransactionTrait,
{
    let txn = db.begin().await?;
    let ep_res = txn
        .execute_unprepared(
            r#"
            DELETE FROM "media_episode"
            WHERE NOT EXISTS (
                SELECT 1 FROM "library_file"
                WHERE "library_file"."media_episode_id" = "media_episode"."id"
            )
            "#,
        )
        .await
        .map_err(map_db_err)?;
    let season_res = txn
        .execute_unprepared(
            r#"
            DELETE FROM "media_season"
            WHERE NOT EXISTS (
                SELECT 1 FROM "media_episode"
                WHERE "media_episode"."media_season_id" = "media_season"."id"
            )
            "#,
        )
        .await
        .map_err(map_db_err)?;
    let item_res = txn
        .execute_unprepared(
            r#"
            DELETE FROM "media_item"
            WHERE NOT EXISTS (
                SELECT 1 FROM "library_file"
                WHERE "library_file"."media_item_id" = "media_item"."id"
            )
            "#,
        )
        .await
        .map_err(map_db_err)?;
    txn.commit().await?;
    Ok(ep_res.rows_affected() + season_res.rows_affected() + item_res.rows_affected())
}

#[cfg_attr(not(test), allow(dead_code))]
async fn summarize_media_items<C: ConnectionTrait>(
    db: &C,
    items: Vec<media_item::Model>,
) -> AppResult<Vec<MediaItemSummary>> {
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let item_ids: Vec<i64> = items.iter().map(|i| i.id).collect();
    let files = library_file::Entity::find()
        .filter(library_file::Column::MediaItemId.is_in(item_ids))
        .all(db)
        .await?;
    let drive_file_ids: Vec<i64> = files
        .iter()
        .map(|f| f.active_drive_file_id)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let drive_ids_by_df: HashMap<i64, String> = if drive_file_ids.is_empty() {
        HashMap::new()
    } else {
        drive_file::Entity::find()
            .filter(drive_file::Column::Id.is_in(drive_file_ids))
            .select_only()
            .column(drive_file::Column::Id)
            .column(drive_file::Column::DriveId)
            .into_tuple::<(i64, String)>()
            .all(db)
            .await?
            .into_iter()
            .collect()
    };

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

#[cfg_attr(not(test), allow(dead_code))]
pub async fn list_media_items<C: ConnectionTrait>(db: &C) -> AppResult<Vec<MediaItemSummary>> {
    let items = media_item::Entity::find()
        .order_by_asc(media_item::Column::Id)
        .all(db)
        .await?;
    summarize_media_items(db, items).await
}

#[cfg_attr(not(test), allow(dead_code))]
pub async fn search_media_items<C: ConnectionTrait>(
    db: &C,
    keyword: &str,
    limit: u64,
) -> AppResult<Vec<MediaItemSummary>> {
    let trimmed = keyword.trim();
    if trimmed.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let pattern = format!("%{}%", escape_like_pattern(trimmed));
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
                i64::try_from(limit).unwrap_or(i64::MAX).into(),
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
                i64::try_from(limit).unwrap_or(i64::MAX).into(),
            ],
        )
    };
    let rows = media_item::Model::find_by_statement(stmt).all(db).await?;
    summarize_media_items(db, rows).await
}

#[cfg_attr(not(test), allow(dead_code))]
pub async fn get_media_item_tree<C: ConnectionTrait>(
    db: &C,
    media_type: MediaType,
    tmdb_id: u32,
) -> AppResult<Option<MediaItemTree>> {
    let tmdb_i32 = to_i32(tmdb_id, "tmdb_id")?;
    let Some(item_model) = media_item::Entity::find()
        .filter(media_item::Column::MediaType.eq(media_type.as_str()))
        .filter(media_item::Column::TmdbId.eq(tmdb_i32))
        .one(db)
        .await?
    else {
        return Ok(None);
    };

    build_media_item_tree(db, item_model).await.map(Some)
}

pub async fn get_media_item_tree_by_id<C: ConnectionTrait>(
    db: &C,
    media_item_id: i64,
) -> AppResult<Option<MediaItemTree>> {
    let Some(item_model) = media_item::Entity::find_by_id(media_item_id)
        .one(db)
        .await?
    else {
        return Ok(None);
    };
    build_media_item_tree(db, item_model).await.map(Some)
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

#[cfg_attr(not(test), allow(dead_code))]
pub async fn delete_media_item<C>(db: &C, media_item_id: i64) -> AppResult<Vec<DriveFileRecord>>
where
    C: ConnectionTrait + TransactionTrait,
{
    let txn = db.begin().await?;
    let drive_file_ids = library_file::Entity::find()
        .filter(library_file::Column::MediaItemId.eq(media_item_id))
        .select_only()
        .column(library_file::Column::ActiveDriveFileId)
        .into_tuple::<i64>()
        .all(&txn)
        .await?;

    let bound_drive_files = if drive_file_ids.is_empty() {
        Vec::new()
    } else {
        drive_file::Entity::find()
            .filter(drive_file::Column::Id.is_in(drive_file_ids.clone()))
            .order_by_asc(drive_file::Column::Id)
            .all(&txn)
            .await?
            .into_iter()
            .map(drive_file_to_record)
            .collect::<AppResult<Vec<_>>>()?
    };

    media_item::Entity::delete_by_id(media_item_id)
        .exec(&txn)
        .await
        .map_err(map_db_err)?;

    if !drive_file_ids.is_empty() {
        drive_file::Entity::delete_many()
            .filter(drive_file::Column::Id.is_in(drive_file_ids))
            .exec(&txn)
            .await
            .map_err(map_db_err)?;
    }

    txn.commit().await?;
    Ok(bound_drive_files)
}
