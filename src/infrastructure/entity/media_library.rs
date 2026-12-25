use chrono::{DateTime, Utc};
use sea_orm::{ActiveValue::Set, DbErr};

use crate::{
    application::ports::{
        DriveFileRecord, DriveFileSyncState, DriveFileUpsert, DriveSyncStateRecord,
        DriveSyncStateUpsert, LibraryFileRecord, MediaEpisodeRecord, MediaItemRecord,
        MediaSeasonRecord, PersistedDriveSyncStatus,
    },
    domain::{
        library::{LibraryFileRole, path_mapping::normalize_remote_path},
        media::MediaType,
        share::FileHash,
    },
    error::{AppError, AppResult},
    infrastructure::{
        entity::model::{
            drive_file, drive_sync_state, library_file, media_episode, media_item, media_season,
        },
        error_conversions,
    },
};

pub fn map_db_err(err: DbErr) -> AppError {
    let msg = err.to_string();
    if msg.contains("UNIQUE") || msg.contains("FOREIGN KEY") || msg.contains("CHECK") {
        AppError::InvalidParameter(msg)
    } else {
        error_conversions::map_db_err(err)
    }
}

pub fn escape_like_pattern(value: &str) -> String {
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

pub fn to_i32(value: u32, field: &str) -> AppResult<i32> {
    i32::try_from(value)
        .map_err(|_| AppError::InvalidParameter(format!("{field} {value} out of range")))
}

pub fn to_i64(value: u64, field: &str) -> AppResult<i64> {
    i64::try_from(value)
        .map_err(|_| AppError::InvalidParameter(format!("{field} {value} out of range")))
}

pub fn to_u32(value: i32, field: &str) -> AppResult<u32> {
    u32::try_from(value)
        .map_err(|_| AppError::Database(format!("negative {field}: {value}"), false))
}

pub fn to_u64(value: i64, field: &str) -> AppResult<u64> {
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

pub fn media_item_to_record(model: media_item::Model) -> AppResult<MediaItemRecord> {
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

pub fn media_season_to_record(model: media_season::Model) -> AppResult<MediaSeasonRecord> {
    Ok(MediaSeasonRecord {
        id: model.id,
        media_item_id: model.media_item_id,
        season_number: to_u32(model.season_number, "season_number")?,
        rel_path: model.rel_path,
        created_at: model.created_at,
        updated_at: model.updated_at,
    })
}

pub fn media_episode_to_record(model: media_episode::Model) -> AppResult<MediaEpisodeRecord> {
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

pub fn drive_file_to_record(model: drive_file::Model) -> AppResult<DriveFileRecord> {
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
        shadowed_by_library_file_id: model.shadowed_by_library_file_id,
        media_item_id: model.media_item_id,
        created_at: model.created_at,
        updated_at: model.updated_at,
    })
}

pub fn library_file_to_record(model: library_file::Model) -> AppResult<LibraryFileRecord> {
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

pub fn drive_file_active_model(
    input: &DriveFileUpsert,
    sync_generation: Option<i64>,
    now: DateTime<Utc>,
) -> AppResult<drive_file::ActiveModel> {
    let size = to_i64(input.size, "drive_file.size")?;
    let normalized_path = normalize_remote_path(&input.remote_path);
    let hash_type = input.hash.as_ref().map(|h| h.hash_type().to_owned());
    let hash_value = input.hash.as_ref().map(|h| h.hash_value().to_owned());
    Ok(drive_file::ActiveModel {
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
        shadowed_by_library_file_id: Set(None),
        media_item_id: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    })
}

pub fn drive_sync_state_to_record(
    model: drive_sync_state::Model,
) -> AppResult<DriveSyncStateRecord> {
    let status = PersistedDriveSyncStatus::from_str(&model.status).ok_or_else(|| {
        AppError::Database(
            format!("invalid drive_sync_state.status: {}", model.status),
            false,
        )
    })?;
    Ok(DriveSyncStateRecord {
        id: model.id,
        drive_id: model.drive_id,
        status,
        started_at: model.started_at,
        finished_at: model.finished_at,
        error: model.error,
        scanned_files: to_u64(model.scanned_files, "drive_sync_state.scanned_files")?,
        scanned_dirs: to_u64(model.scanned_dirs, "drive_sync_state.scanned_dirs")?,
        upserted_files: to_u64(model.upserted_files, "drive_sync_state.upserted_files")?,
        pruned_files: to_u64(model.pruned_files, "drive_sync_state.pruned_files")?,
        strm_created: to_u32(model.strm_created, "drive_sync_state.strm_created")?,
        strm_modified: to_u32(model.strm_modified, "drive_sync_state.strm_modified")?,
        strm_deleted: to_u32(model.strm_deleted, "drive_sync_state.strm_deleted")?,
        strm_unchanged: to_u32(model.strm_unchanged, "drive_sync_state.strm_unchanged")?,
        skipped_unmatched: to_u32(
            model.skipped_unmatched,
            "drive_sync_state.skipped_unmatched",
        )?,
        created_at: model.created_at,
        updated_at: model.updated_at,
    })
}

pub fn drive_sync_state_active_model(
    input: &DriveSyncStateUpsert,
    now: DateTime<Utc>,
) -> AppResult<drive_sync_state::ActiveModel> {
    Ok(drive_sync_state::ActiveModel {
        drive_id: Set(input.drive_id.clone()),
        status: Set(input.status.as_str().to_owned()),
        started_at: Set(input.started_at),
        finished_at: Set(input.finished_at),
        error: Set(input.error.clone()),
        scanned_files: Set(to_i64(
            input.scanned_files,
            "drive_sync_state.scanned_files",
        )?),
        scanned_dirs: Set(to_i64(input.scanned_dirs, "drive_sync_state.scanned_dirs")?),
        upserted_files: Set(to_i64(
            input.upserted_files,
            "drive_sync_state.upserted_files",
        )?),
        pruned_files: Set(to_i64(input.pruned_files, "drive_sync_state.pruned_files")?),
        strm_created: Set(to_i32(input.strm_created, "drive_sync_state.strm_created")?),
        strm_modified: Set(to_i32(
            input.strm_modified,
            "drive_sync_state.strm_modified",
        )?),
        strm_deleted: Set(to_i32(input.strm_deleted, "drive_sync_state.strm_deleted")?),
        strm_unchanged: Set(to_i32(
            input.strm_unchanged,
            "drive_sync_state.strm_unchanged",
        )?),
        skipped_unmatched: Set(to_i32(
            input.skipped_unmatched,
            "drive_sync_state.skipped_unmatched",
        )?),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    })
}
