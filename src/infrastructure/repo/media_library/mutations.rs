use std::collections::{BTreeSet, HashMap};

use chrono::{DateTime, Utc};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, Condition, ConnectionTrait, DbBackend,
    EntityTrait, QueryFilter, QueryOrder, QuerySelect, Statement, sea_query::OnConflict,
};

use super::{SeaOrmMediaLibraryRepository, queries::SQLITE_IN_CHUNK_SIZE};
use crate::{
    application::ports::{
        CommitLibraryFileInput, CommitLibraryFileResult, DriveDirInput, DriveFileRecord,
        DriveFileSyncState, DriveFileUpsert, DriveSyncStateRecord, DriveSyncStateUpsert,
        LibraryFileWithDriveRecord, MediaItemUpsert, OrphanMediaItemLink, ReconcileInventoryResult,
        ShadowedDriveFileLink,
    },
    domain::{
        library::{LibraryFileRole, path_mapping::normalize_remote_path},
        media::MediaType,
    },
    error::{AppError, AppResult},
    infrastructure::{
        db::begin_write_transaction,
        entity::{
            media_library::{
                drive_file_active_model, drive_file_to_record, drive_sync_state_active_model,
                drive_sync_state_to_record, escape_like_pattern, library_file_to_record,
                map_db_err, media_item_to_record, to_i32, to_u32,
            },
            model::{
                drive_file, drive_sync_state, library_file, media_episode, media_item, media_season,
            },
        },
        error_conversions::map_db_err as map_raw_db_err,
    },
};

const DRIVE_FILE_UPSERT_BATCH_SIZE: usize = 50;

impl SeaOrmMediaLibraryRepository {
    pub(super) async fn commit_library_file_binding_impl(
        &self,
        input: &CommitLibraryFileInput,
    ) -> AppResult<CommitLibraryFileResult> {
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

        let txn = begin_write_transaction(&self.db)
            .await
            .map_err(map_raw_db_err)?;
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

        let new_drive_model = upsert_single_drive_file(&txn, &input.drive_file).await?;
        let existing_lf = match input.library_file.file_role {
            LibraryFileRole::Video => {
                let mut q = library_file::Entity::find()
                    .filter(library_file::Column::MediaItemId.eq(item_model.id))
                    .filter(library_file::Column::FileRole.eq(LibraryFileRole::Video.as_str()));
                q = match &episode_model {
                    Some(ep) => q.filter(library_file::Column::MediaEpisodeId.eq(ep.id)),
                    None => q.filter(library_file::Column::MediaEpisodeId.is_null()),
                };
                q.one(&txn).await.map_err(map_raw_db_err)?
            }
            LibraryFileRole::Subtitle => library_file::Entity::find()
                .filter(
                    library_file::Column::LogicalRelPath.eq(&input.library_file.logical_rel_path),
                )
                .one(&txn)
                .await
                .map_err(map_raw_db_err)?,
        };

        let now = Utc::now();
        let (lf_model, replaced_drive_file) = if let Some(existing) = existing_lf {
            let old_drive_id = existing.active_drive_file_id;
            let replaced = if old_drive_id != new_drive_model.id {
                if let Some(old_df) = drive_file::Entity::find_by_id(old_drive_id)
                    .one(&txn)
                    .await
                    .map_err(map_raw_db_err)?
                {
                    let mut active_old: drive_file::ActiveModel = old_df.into();
                    active_old.media_item_id = Set(Some(item_model.id));
                    active_old.shadowed_by_library_file_id = Set(None);
                    let updated_old = active_old.update(&txn).await.map_err(map_db_err)?;
                    Some(drive_file_to_record(updated_old)?)
                } else {
                    None
                }
            } else {
                None
            };
            let active = build_library_file_active_model(
                Some(existing),
                item_model.id,
                episode_model.as_ref().map(|e| e.id),
                &new_drive_model,
                &input.library_file,
                now,
            );
            (active.update(&txn).await.map_err(map_db_err)?, replaced)
        } else {
            let active = build_library_file_active_model(
                None,
                item_model.id,
                episode_model.as_ref().map(|e| e.id),
                &new_drive_model,
                &input.library_file,
                now,
            );
            (active.insert(&txn).await.map_err(map_db_err)?, None)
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
        txn.commit().await.map_err(map_raw_db_err)?;
        Ok(CommitLibraryFileResult {
            record,
            replaced_drive_file,
        })
    }

    pub(super) async fn mark_drive_file_orphaned_impl(
        &self,
        drive_file_id: i64,
        reason: &str,
    ) -> AppResult<()> {
        let existing = drive_file::Entity::find_by_id(drive_file_id)
            .one(&self.db)
            .await
            .map_err(map_raw_db_err)?
            .ok_or_else(|| AppError::NotFound(format!("drive_file {drive_file_id} not found")))?;
        let mut active: drive_file::ActiveModel = existing.into();
        active.is_orphaned = Set(true);
        active.orphaned_reason = Set(Some(reason.to_owned()));
        active.shadowed_by_library_file_id = Set(None);
        active.updated_at = Set(Utc::now());
        active.update(&self.db).await.map_err(map_db_err)?;
        Ok(())
    }

    pub(super) async fn delete_drive_file_by_id_impl(&self, drive_file_id: i64) -> AppResult<()> {
        drive_file::Entity::delete_by_id(drive_file_id)
            .exec(&self.db)
            .await
            .map_err(map_db_err)?;
        Ok(())
    }

    pub(super) async fn upsert_drive_dirs_impl(
        &self,
        drive_id: &str,
        dirs: &[DriveDirInput],
    ) -> AppResult<Vec<DriveFileRecord>> {
        if dirs.is_empty() {
            return Ok(Vec::new());
        }
        let entries: Vec<DriveFileUpsert> = dirs
            .iter()
            .map(|dir| DriveFileUpsert {
                drive_id: drive_id.to_owned(),
                remote_file_id: dir.remote_file_id.clone(),
                parent_remote_file_id: dir.parent_remote_file_id.clone(),
                file_name: dir.file_name.clone(),
                remote_path: dir.remote_path.clone(),
                is_dir: true,
                size: 0,
                hash: None,
                provider_meta_json: None,
            })
            .collect();

        let now = Utc::now();
        let txn = begin_write_transaction(&self.db)
            .await
            .map_err(map_raw_db_err)?;
        batch_upsert_drive_files(&txn, &entries, None, true, now).await?;

        let remote_ids: Vec<String> = dirs.iter().map(|d| d.remote_file_id.clone()).collect();
        let mut by_remote_id: HashMap<String, DriveFileRecord> = HashMap::new();
        for chunk in remote_ids.chunks(SQLITE_IN_CHUNK_SIZE) {
            let rows = drive_file::Entity::find()
                .filter(drive_file::Column::DriveId.eq(drive_id))
                .filter(drive_file::Column::RemoteFileId.is_in(chunk.iter().cloned()))
                .all(&txn)
                .await
                .map_err(map_raw_db_err)?;
            for row in rows {
                let rec = drive_file_to_record(row)?;
                by_remote_id.insert(rec.remote_file_id.clone(), rec);
            }
        }
        txn.commit().await.map_err(map_raw_db_err)?;

        Ok(dirs
            .iter()
            .filter_map(|d| by_remote_id.get(&d.remote_file_id).cloned())
            .collect())
    }

    pub(super) async fn invalidate_drive_dir_subtree_impl(
        &self,
        drive_id: &str,
        remote_path: &str,
    ) -> AppResult<u64> {
        let normalized = normalize_remote_path(remote_path);
        let txn = begin_write_transaction(&self.db)
            .await
            .map_err(map_raw_db_err)?;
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
        txn.commit().await.map_err(map_raw_db_err)?;
        Ok(result)
    }

    pub(super) async fn reconcile_drive_inventory_impl(
        &self,
        drive_id: &str,
        entries: &[DriveFileUpsert],
        sync_generation: i64,
    ) -> AppResult<ReconcileInventoryResult> {
        for entry in entries {
            if entry.drive_id != drive_id {
                return Err(AppError::InvalidParameter(format!(
                    "entry drive_id {} does not match target drive_id {drive_id}",
                    entry.drive_id
                )));
            }
        }

        let now = Utc::now();
        let txn = begin_write_transaction(&self.db)
            .await
            .map_err(map_raw_db_err)?;
        batch_upsert_drive_files(&txn, entries, Some(sync_generation), false, now).await?;
        let upserted_count = entries.len() as u64;

        let stale_rows = drive_file::Entity::find()
            .filter(drive_file::Column::DriveId.eq(drive_id))
            .filter(
                Condition::any()
                    .add(drive_file::Column::SyncGeneration.is_null())
                    .add(drive_file::Column::SyncGeneration.ne(sync_generation)),
            )
            .order_by_asc(drive_file::Column::Id)
            .all(&txn)
            .await
            .map_err(map_raw_db_err)?;

        let mut pruned_drive_file_ids = Vec::new();
        let mut missing_bound_drive_files = Vec::new();

        if !stale_rows.is_empty() {
            let stale_ids: Vec<i64> = stale_rows.iter().map(|r| r.id).collect();
            let mut bound_ids: BTreeSet<i64> = BTreeSet::new();
            for chunk in stale_ids.chunks(SQLITE_IN_CHUNK_SIZE) {
                let ids = library_file::Entity::find()
                    .filter(library_file::Column::ActiveDriveFileId.is_in(chunk.iter().copied()))
                    .select_only()
                    .column(library_file::Column::ActiveDriveFileId)
                    .into_tuple::<i64>()
                    .all(&txn)
                    .await
                    .map_err(map_raw_db_err)?;
                bound_ids.extend(ids);
            }

            let mut unbound_ids = Vec::new();
            let mut bound_row_ids = Vec::new();
            for row in stale_rows {
                if bound_ids.contains(&row.id) {
                    bound_row_ids.push(row.id);
                    let mut rec = drive_file_to_record(row)?;
                    rec.sync_state = DriveFileSyncState::Missing;
                    rec.updated_at = now;
                    missing_bound_drive_files.push(rec);
                } else {
                    unbound_ids.push(row.id);
                }
            }

            for chunk in bound_row_ids.chunks(SQLITE_IN_CHUNK_SIZE) {
                drive_file::Entity::update_many()
                    .col_expr(
                        drive_file::Column::SyncState,
                        DriveFileSyncState::Missing.as_str().into(),
                    )
                    .col_expr(drive_file::Column::UpdatedAt, now.into())
                    .filter(drive_file::Column::Id.is_in(chunk.iter().copied()))
                    .exec(&txn)
                    .await
                    .map_err(map_db_err)?;
            }

            for chunk in unbound_ids.chunks(SQLITE_IN_CHUNK_SIZE) {
                drive_file::Entity::delete_many()
                    .filter(drive_file::Column::Id.is_in(chunk.iter().copied()))
                    .exec(&txn)
                    .await
                    .map_err(map_db_err)?;
            }
            pruned_drive_file_ids = unbound_ids;
        }

        txn.commit().await.map_err(map_raw_db_err)?;
        Ok(ReconcileInventoryResult {
            upserted_count,
            pruned_drive_file_ids,
            missing_bound_drive_files,
        })
    }

    pub(super) async fn delete_library_file_impl(
        &self,
        library_file_id: i64,
    ) -> AppResult<Option<DriveFileRecord>> {
        let txn = begin_write_transaction(&self.db)
            .await
            .map_err(map_raw_db_err)?;
        let Some(lf) = library_file::Entity::find_by_id(library_file_id)
            .one(&txn)
            .await
            .map_err(map_raw_db_err)?
        else {
            txn.commit().await.map_err(map_raw_db_err)?;
            return Ok(None);
        };
        let bound_df = drive_file::Entity::find_by_id(lf.active_drive_file_id)
            .one(&txn)
            .await
            .map_err(map_raw_db_err)?
            .map(drive_file_to_record)
            .transpose()?;
        clear_shadowed_links_for_library_files(&txn, &[library_file_id]).await?;
        library_file::Entity::delete_by_id(library_file_id)
            .exec(&txn)
            .await
            .map_err(map_db_err)?;
        txn.commit().await.map_err(map_raw_db_err)?;
        Ok(bound_df)
    }

    pub(super) async fn prune_empty_media_nodes_impl(&self) -> AppResult<u64> {
        let txn = begin_write_transaction(&self.db)
            .await
            .map_err(map_raw_db_err)?;
        let pruned = prune_empty_media_nodes_in_txn(&txn).await?;
        txn.commit().await.map_err(map_raw_db_err)?;
        Ok(pruned)
    }

    pub(super) async fn delete_media_item_impl(
        &self,
        media_item_id: i64,
    ) -> AppResult<Vec<DriveFileRecord>> {
        let txn = begin_write_transaction(&self.db)
            .await
            .map_err(map_raw_db_err)?;
        let drive_file_ids = library_file::Entity::find()
            .filter(library_file::Column::MediaItemId.eq(media_item_id))
            .select_only()
            .column(library_file::Column::ActiveDriveFileId)
            .into_tuple::<i64>()
            .all(&txn)
            .await
            .map_err(map_raw_db_err)?;

        let bound_drive_files = load_drive_files_by_ids(&txn, &drive_file_ids).await?;

        drive_file::Entity::update_many()
            .col_expr(
                drive_file::Column::ShadowedByLibraryFileId,
                sea_orm::sea_query::Expr::value(Option::<i64>::None),
            )
            .col_expr(
                drive_file::Column::MediaItemId,
                sea_orm::sea_query::Expr::value(Option::<i64>::None),
            )
            .filter(drive_file::Column::MediaItemId.eq(media_item_id))
            .exec(&txn)
            .await
            .map_err(map_db_err)?;

        media_item::Entity::delete_by_id(media_item_id)
            .exec(&txn)
            .await
            .map_err(map_db_err)?;

        delete_drive_files_by_ids(&txn, &drive_file_ids).await?;

        txn.commit().await.map_err(map_raw_db_err)?;
        Ok(bound_drive_files)
    }

    pub(super) async fn upsert_drive_sync_states_impl(
        &self,
        records: &[DriveSyncStateUpsert],
    ) -> AppResult<Vec<DriveSyncStateRecord>> {
        if records.is_empty() {
            return Ok(Vec::new());
        }
        let now = Utc::now();
        let txn = begin_write_transaction(&self.db)
            .await
            .map_err(map_raw_db_err)?;
        let on_conflict = OnConflict::columns([drive_sync_state::Column::DriveId])
            .update_columns([
                drive_sync_state::Column::Status,
                drive_sync_state::Column::StartedAt,
                drive_sync_state::Column::FinishedAt,
                drive_sync_state::Column::Error,
                drive_sync_state::Column::ScannedFiles,
                drive_sync_state::Column::ScannedDirs,
                drive_sync_state::Column::UpsertedFiles,
                drive_sync_state::Column::PrunedFiles,
                drive_sync_state::Column::StrmCreated,
                drive_sync_state::Column::StrmModified,
                drive_sync_state::Column::StrmDeleted,
                drive_sync_state::Column::StrmUnchanged,
                drive_sync_state::Column::SkippedUnmatched,
                drive_sync_state::Column::UpdatedAt,
            ])
            .to_owned();

        let mut models = Vec::with_capacity(records.len());
        for record in records {
            models.push(drive_sync_state_active_model(record, now)?);
        }
        drive_sync_state::Entity::insert_many(models)
            .on_conflict(on_conflict)
            .exec(&txn)
            .await
            .map_err(map_db_err)?;

        let drive_ids: Vec<String> = records.iter().map(|r| r.drive_id.clone()).collect();
        let rows = drive_sync_state::Entity::find()
            .filter(drive_sync_state::Column::DriveId.is_in(drive_ids))
            .order_by_asc(drive_sync_state::Column::DriveId)
            .all(&txn)
            .await
            .map_err(map_raw_db_err)?;
        txn.commit().await.map_err(map_raw_db_err)?;

        rows.into_iter().map(drive_sync_state_to_record).collect()
    }

    pub(super) async fn delete_media_season_impl(
        &self,
        media_item_id: i64,
        season_number: u32,
    ) -> AppResult<Vec<DriveFileRecord>> {
        let season_i32 = to_i32(season_number, "season_number")?;
        let txn = begin_write_transaction(&self.db)
            .await
            .map_err(map_raw_db_err)?;
        let Some(season) = media_season::Entity::find()
            .filter(media_season::Column::MediaItemId.eq(media_item_id))
            .filter(media_season::Column::SeasonNumber.eq(season_i32))
            .one(&txn)
            .await
            .map_err(map_raw_db_err)?
        else {
            txn.commit().await.map_err(map_raw_db_err)?;
            return Ok(Vec::new());
        };

        let ep_ids = media_episode::Entity::find()
            .filter(media_episode::Column::MediaSeasonId.eq(season.id))
            .select_only()
            .column(media_episode::Column::Id)
            .into_tuple::<i64>()
            .all(&txn)
            .await
            .map_err(map_raw_db_err)?;

        let mut library_file_ids = Vec::new();
        let mut drive_file_ids = Vec::new();
        for chunk in ep_ids.chunks(SQLITE_IN_CHUNK_SIZE) {
            let rows = library_file::Entity::find()
                .filter(library_file::Column::MediaEpisodeId.is_in(chunk.iter().copied()))
                .select_only()
                .column(library_file::Column::Id)
                .column(library_file::Column::ActiveDriveFileId)
                .into_tuple::<(i64, i64)>()
                .all(&txn)
                .await
                .map_err(map_raw_db_err)?;
            for (lf_id, df_id) in rows {
                library_file_ids.push(lf_id);
                drive_file_ids.push(df_id);
            }
        }

        let bound_drive_files = load_drive_files_by_ids(&txn, &drive_file_ids).await?;
        clear_shadowed_links_for_library_files(&txn, &library_file_ids).await?;
        media_season::Entity::delete_by_id(season.id)
            .exec(&txn)
            .await
            .map_err(map_db_err)?;
        delete_drive_files_by_ids(&txn, &drive_file_ids).await?;
        prune_empty_media_nodes_in_txn(&txn).await?;

        txn.commit().await.map_err(map_raw_db_err)?;
        Ok(bound_drive_files)
    }

    pub(super) async fn delete_media_episode_impl(
        &self,
        media_item_id: i64,
        season_number: u32,
        episode_number: u32,
    ) -> AppResult<Vec<DriveFileRecord>> {
        let season_i32 = to_i32(season_number, "season_number")?;
        let ep_i32 = to_i32(episode_number, "episode_number")?;
        let txn = begin_write_transaction(&self.db)
            .await
            .map_err(map_raw_db_err)?;
        let Some(episode) = media_episode::Entity::find()
            .filter(media_episode::Column::MediaItemId.eq(media_item_id))
            .filter(media_episode::Column::SeasonNumber.eq(season_i32))
            .filter(media_episode::Column::EpisodeNumber.eq(ep_i32))
            .one(&txn)
            .await
            .map_err(map_raw_db_err)?
        else {
            txn.commit().await.map_err(map_raw_db_err)?;
            return Ok(Vec::new());
        };

        let lf_rows = library_file::Entity::find()
            .filter(library_file::Column::MediaEpisodeId.eq(episode.id))
            .select_only()
            .column(library_file::Column::Id)
            .column(library_file::Column::ActiveDriveFileId)
            .into_tuple::<(i64, i64)>()
            .all(&txn)
            .await
            .map_err(map_raw_db_err)?;
        let library_file_ids: Vec<i64> = lf_rows.iter().map(|(lf_id, _)| *lf_id).collect();
        let drive_file_ids: Vec<i64> = lf_rows.iter().map(|(_, df_id)| *df_id).collect();

        let bound_drive_files = load_drive_files_by_ids(&txn, &drive_file_ids).await?;
        clear_shadowed_links_for_library_files(&txn, &library_file_ids).await?;
        media_episode::Entity::delete_by_id(episode.id)
            .exec(&txn)
            .await
            .map_err(map_db_err)?;
        delete_drive_files_by_ids(&txn, &drive_file_ids).await?;
        prune_empty_media_nodes_in_txn(&txn).await?;

        txn.commit().await.map_err(map_raw_db_err)?;
        Ok(bound_drive_files)
    }

    pub(super) async fn sync_drive_file_anomaly_links_impl(
        &self,
        shadowed_links: &[ShadowedDriveFileLink],
        orphan_links: &[OrphanMediaItemLink],
    ) -> AppResult<()> {
        let txn = begin_write_transaction(&self.db)
            .await
            .map_err(map_raw_db_err)?;
        txn.execute_unprepared(
            r#"
            UPDATE "drive_file"
            SET "shadowed_by_library_file_id" = NULL,
                "media_item_id" = CASE WHEN "is_orphaned" = 1 THEN "media_item_id" ELSE NULL END
            WHERE "shadowed_by_library_file_id" IS NOT NULL
            "#,
        )
        .await
        .map_err(map_db_err)?;

        for link in shadowed_links {
            drive_file::Entity::update_many()
                .col_expr(
                    drive_file::Column::ShadowedByLibraryFileId,
                    sea_orm::sea_query::Expr::value(Some(link.shadowed_by_library_file_id)),
                )
                .col_expr(
                    drive_file::Column::MediaItemId,
                    sea_orm::sea_query::Expr::value(Some(link.media_item_id)),
                )
                .filter(drive_file::Column::Id.eq(link.drive_file_id))
                .filter(drive_file::Column::IsOrphaned.eq(false))
                .exec(&txn)
                .await
                .map_err(map_db_err)?;
        }

        for link in orphan_links {
            drive_file::Entity::update_many()
                .col_expr(
                    drive_file::Column::MediaItemId,
                    sea_orm::sea_query::Expr::value(link.media_item_id),
                )
                .filter(drive_file::Column::Id.eq(link.drive_file_id))
                .filter(drive_file::Column::IsOrphaned.eq(true))
                .exec(&txn)
                .await
                .map_err(map_db_err)?;
        }

        txn.commit().await.map_err(map_raw_db_err)?;
        Ok(())
    }
}

async fn clear_shadowed_links_for_library_files<C: ConnectionTrait>(
    txn: &C,
    library_file_ids: &[i64],
) -> AppResult<()> {
    for chunk in library_file_ids.chunks(SQLITE_IN_CHUNK_SIZE) {
        drive_file::Entity::update_many()
            .col_expr(
                drive_file::Column::ShadowedByLibraryFileId,
                sea_orm::sea_query::Expr::value(Option::<i64>::None),
            )
            .col_expr(
                drive_file::Column::MediaItemId,
                sea_orm::sea_query::Expr::value(Option::<i64>::None),
            )
            .filter(drive_file::Column::ShadowedByLibraryFileId.is_in(chunk.iter().copied()))
            .exec(txn)
            .await
            .map_err(map_db_err)?;
    }
    Ok(())
}

async fn prune_empty_media_nodes_in_txn<C: ConnectionTrait>(txn: &C) -> AppResult<u64> {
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
    Ok(ep_res.rows_affected() + season_res.rows_affected() + item_res.rows_affected())
}

async fn load_drive_files_by_ids<C: ConnectionTrait>(
    txn: &C,
    drive_file_ids: &[i64],
) -> AppResult<Vec<DriveFileRecord>> {
    let mut bound_drive_files = Vec::new();
    for chunk in drive_file_ids.chunks(SQLITE_IN_CHUNK_SIZE) {
        let rows = drive_file::Entity::find()
            .filter(drive_file::Column::Id.is_in(chunk.iter().copied()))
            .order_by_asc(drive_file::Column::Id)
            .all(txn)
            .await
            .map_err(map_raw_db_err)?;
        for row in rows {
            bound_drive_files.push(drive_file_to_record(row)?);
        }
    }
    bound_drive_files.sort_by_key(|df| df.id);
    Ok(bound_drive_files)
}

async fn delete_drive_files_by_ids<C: ConnectionTrait>(
    txn: &C,
    drive_file_ids: &[i64],
) -> AppResult<()> {
    for chunk in drive_file_ids.chunks(SQLITE_IN_CHUNK_SIZE) {
        drive_file::Entity::delete_many()
            .filter(drive_file::Column::Id.is_in(chunk.iter().copied()))
            .exec(txn)
            .await
            .map_err(map_db_err)?;
    }
    Ok(())
}

async fn batch_upsert_drive_files<C: ConnectionTrait>(
    db: &C,
    entries: &[DriveFileUpsert],
    sync_generation: Option<i64>,
    clear_orphan: bool,
    now: DateTime<Utc>,
) -> AppResult<()> {
    if entries.is_empty() {
        return Ok(());
    }
    let mut update_cols = vec![
        drive_file::Column::ParentRemoteFileId,
        drive_file::Column::FileName,
        drive_file::Column::RemotePath,
        drive_file::Column::IsDir,
        drive_file::Column::Size,
        drive_file::Column::HashType,
        drive_file::Column::HashValue,
        drive_file::Column::ProviderMetaJson,
        drive_file::Column::SyncState,
        drive_file::Column::UpdatedAt,
    ];
    if sync_generation.is_some() {
        update_cols.push(drive_file::Column::SyncGeneration);
    }
    if clear_orphan {
        update_cols.push(drive_file::Column::IsOrphaned);
        update_cols.push(drive_file::Column::OrphanedReason);
        update_cols.push(drive_file::Column::ShadowedByLibraryFileId);
        update_cols.push(drive_file::Column::MediaItemId);
    }
    let on_conflict = OnConflict::columns([
        drive_file::Column::DriveId,
        drive_file::Column::RemoteFileId,
    ])
    .update_columns(update_cols)
    .to_owned();

    for chunk in entries.chunks(DRIVE_FILE_UPSERT_BATCH_SIZE) {
        let mut models = Vec::with_capacity(chunk.len());
        for entry in chunk {
            models.push(drive_file_active_model(entry, sync_generation, now)?);
        }
        drive_file::Entity::insert_many(models)
            .on_conflict(on_conflict.clone())
            .exec(db)
            .await
            .map_err(map_db_err)?;
    }
    Ok(())
}

async fn upsert_single_drive_file<C: ConnectionTrait>(
    db: &C,
    input: &DriveFileUpsert,
) -> AppResult<drive_file::Model> {
    let now = Utc::now();
    batch_upsert_drive_files(db, std::slice::from_ref(input), None, true, now).await?;
    drive_file::Entity::find()
        .filter(drive_file::Column::DriveId.eq(&input.drive_id))
        .filter(drive_file::Column::RemoteFileId.eq(&input.remote_file_id))
        .one(db)
        .await
        .map_err(map_raw_db_err)?
        .ok_or_else(|| {
            AppError::Database(
                format!(
                    "upserted drive_file ({}, {}) missing",
                    input.drive_id, input.remote_file_id
                ),
                false,
            )
        })
}

async fn upsert_media_item<C: ConnectionTrait>(
    db: &C,
    input: &MediaItemUpsert,
) -> AppResult<media_item::Model> {
    let tmdb_id = to_i32(input.tmdb_id, "tmdb_id")?;
    let now = Utc::now();
    let existing = media_item::Entity::find()
        .filter(media_item::Column::MediaType.eq(input.media_type.as_str()))
        .filter(media_item::Column::TmdbId.eq(tmdb_id))
        .one(db)
        .await
        .map_err(map_raw_db_err)?;
    let mut active: media_item::ActiveModel = match existing {
        Some(model) => model.into(),
        None => media_item::ActiveModel {
            media_type: Set(input.media_type.as_str().to_owned()),
            tmdb_id: Set(tmdb_id),
            created_at: Set(now),
            ..Default::default()
        },
    };
    active.title = Set(input.title.clone());
    active.original_title = Set(input.original_title.clone());
    active.year = Set(input.year.clone());
    active.category = Set(input.category.clone());
    active.subcategory = Set(input.subcategory.clone());
    active.library_dir_rel_path = Set(input.library_dir_rel_path.clone());
    active.updated_at = Set(now);
    active
        .save(db)
        .await
        .and_then(|m| m.try_into())
        .map_err(map_db_err)
}

async fn upsert_media_season<C: ConnectionTrait>(
    db: &C,
    media_item_id: i64,
    season_number: u32,
    rel_path: &str,
) -> AppResult<media_season::Model> {
    let season_i32 = to_i32(season_number, "season_number")?;
    let now = Utc::now();
    let existing = media_season::Entity::find()
        .filter(media_season::Column::MediaItemId.eq(media_item_id))
        .filter(media_season::Column::SeasonNumber.eq(season_i32))
        .one(db)
        .await
        .map_err(map_raw_db_err)?;
    let mut active: media_season::ActiveModel = match existing {
        Some(model) => model.into(),
        None => media_season::ActiveModel {
            media_item_id: Set(media_item_id),
            season_number: Set(season_i32),
            created_at: Set(now),
            ..Default::default()
        },
    };
    active.rel_path = Set(rel_path.to_owned());
    active.updated_at = Set(now);
    active
        .save(db)
        .await
        .and_then(|m| m.try_into())
        .map_err(map_db_err)
}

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
    let existing = media_episode::Entity::find()
        .filter(media_episode::Column::MediaItemId.eq(media_item_id))
        .filter(media_episode::Column::SeasonNumber.eq(season_i32))
        .filter(media_episode::Column::EpisodeNumber.eq(ep_i32))
        .one(db)
        .await
        .map_err(map_raw_db_err)?;
    let mut active: media_episode::ActiveModel = match existing {
        Some(model) => model.into(),
        None => media_episode::ActiveModel {
            media_item_id: Set(media_item_id),
            season_number: Set(season_i32),
            episode_number: Set(ep_i32),
            created_at: Set(now),
            ..Default::default()
        },
    };
    active.media_season_id = Set(media_season_id);
    active.second_episode_number = Set(second_ep_i32);
    active.updated_at = Set(now);
    active
        .save(db)
        .await
        .and_then(|m| m.try_into())
        .map_err(map_db_err)
}

fn build_library_file_active_model(
    existing: Option<library_file::Model>,
    media_item_id: i64,
    media_episode_id: Option<i64>,
    drive_model: &drive_file::Model,
    meta: &crate::application::ports::LibraryFileMetadataInput,
    now: DateTime<Utc>,
) -> library_file::ActiveModel {
    let mut active: library_file::ActiveModel = match existing {
        Some(model) => model.into(),
        None => library_file::ActiveModel {
            created_at: Set(now),
            ..Default::default()
        },
    };
    active.media_item_id = Set(media_item_id);
    active.media_episode_id = Set(media_episode_id);
    active.file_role = Set(meta.file_role.as_str().to_owned());
    active.subtitle_lang = Set(meta.subtitle_lang.clone());
    active.logical_rel_path = Set(meta.logical_rel_path.clone());
    active.file_name = Set(meta.file_name.clone());
    active.extension = Set(meta.extension.clone());
    active.size = Set(drive_model.size);
    active.hash_type = Set(drive_model.hash_type.clone());
    active.hash_value = Set(drive_model.hash_value.clone());
    active.resolution = Set(meta.resolution.clone());
    active.quality = Set(meta.quality.clone());
    active.video_codec = Set(meta.video_codec.clone());
    active.audio_codec = Set(meta.audio_codec.clone());
    active.hdr = Set(meta.hdr.clone());
    active.release_group = Set(meta.release_group.clone());
    active.active_drive_file_id = Set(drive_model.id);
    active.updated_at = Set(now);
    active
}
