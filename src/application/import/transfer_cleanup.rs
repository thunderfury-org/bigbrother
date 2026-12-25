use std::collections::{BTreeMap, HashMap};

use tracing::{info, warn};

use crate::application::import::transfer_save::SavedMediaTransfer;
use crate::application::ports::{
    DriveFileRecord, LibraryFileWithDriveRecord, LibraryMediaUpdateKind,
};
use bigbrother_domain::error::AppResult;
use bigbrother_domain::library::LibraryFileRole;

use super::TransferWorkflow;

impl TransferWorkflow {
    pub(super) async fn cleanup_replaced_media_files(
        &self,
        existing_records: &[LibraryFileWithDriveRecord],
        saved: &SavedMediaTransfer,
    ) -> AppResult<()> {
        let mut obsolete_drive_files: HashMap<i64, DriveFileRecord> = HashMap::new();
        for df in &saved.replaced_drive_files {
            if !saved.new_drive_file_ids.contains(&df.id) {
                obsolete_drive_files.insert(df.id, df.clone());
            }
        }

        let mut first_local_err = None;
        for existing in existing_records {
            match existing.library_file.file_role {
                LibraryFileRole::Video => {
                    let old_strm_path = self.local().local_strm_path_for_rel(
                        &existing.library_file.logical_rel_path,
                        &existing.library_file.extension,
                    );
                    if !saved.local_written_paths.contains(&old_strm_path)
                        && let Err(err) = self.remove_local_file_and_notify(old_strm_path).await
                        && first_local_err.is_none()
                    {
                        first_local_err = Some(err);
                    }
                }
                LibraryFileRole::Subtitle => {
                    if !saved
                        .committed_library_file_ids
                        .contains(&existing.library_file.id)
                    {
                        self.media_library
                            .delete_library_file(existing.library_file.id)
                            .await?;
                        if !saved.new_drive_file_ids.contains(&existing.drive_file.id) {
                            obsolete_drive_files
                                .insert(existing.drive_file.id, existing.drive_file.clone());
                        }
                        let old_sub_path = self
                            .local()
                            .local_path_for_rel(&existing.library_file.logical_rel_path);
                        if !saved.local_written_paths.contains(&old_sub_path)
                            && let Err(err) = self.remove_local_file_and_notify(old_sub_path).await
                            && first_local_err.is_none()
                        {
                            first_local_err = Some(err);
                        }
                    }
                }
            }
        }

        self.trash_replaced_drive_files(obsolete_drive_files.into_values().collect())
            .await?;
        if let Some(err) = first_local_err {
            return Err(err);
        }
        Ok(())
    }

    async fn remove_local_file_and_notify(&self, local_file_path: String) -> AppResult<()> {
        info!("Deleting local file {}", local_file_path);
        self.local()
            .remove_local_file_if_exists(local_file_path.as_str())
            .await?;
        self.queue_library_update(local_file_path, LibraryMediaUpdateKind::Deleted)
            .await;
        Ok(())
    }

    async fn trash_replaced_drive_files(
        &self,
        obsolete_drive_files: Vec<DriveFileRecord>,
    ) -> AppResult<()> {
        if obsolete_drive_files.is_empty() {
            return Ok(());
        }

        let mut by_drive: BTreeMap<String, Vec<DriveFileRecord>> = BTreeMap::new();
        for df in obsolete_drive_files {
            by_drive.entry(df.drive_id.clone()).or_default().push(df);
        }

        for (drive_id, files) in by_drive {
            let Some(drive) = self.drive_registry.get_drive(&drive_id) else {
                let reason = format!("drive '{drive_id}' not found in registry");
                for df in files {
                    warn!(
                        drive_id = %df.drive_id,
                        drive_file_id = df.id,
                        remote_file_id = %df.remote_file_id,
                        reason = %reason,
                        "Replaced drive missing; marking drive file orphaned"
                    );
                    self.media_library
                        .mark_drive_file_orphaned(df.id, &reason)
                        .await?;
                }
                continue;
            };

            let remote_ids: Vec<String> = files
                .iter()
                .map(|df| {
                    info!(
                        drive_id = %df.drive_id,
                        file_name = %df.file_name,
                        remote_file_id = %df.remote_file_id,
                        "Trashing replaced file from library drive"
                    );
                    df.remote_file_id.clone()
                })
                .collect();

            match drive.gateway.trash_library_files(&remote_ids).await {
                Ok(()) => {
                    for df in files {
                        self.media_library.delete_drive_file_by_id(df.id).await?;
                    }
                }
                Err(err) => {
                    let reason = err.to_string();
                    for df in files {
                        warn!(
                            drive_id = %df.drive_id,
                            drive_file_id = df.id,
                            remote_file_id = %df.remote_file_id,
                            error = %reason,
                            "Failed to trash replaced drive file; marking orphaned"
                        );
                        self.media_library
                            .mark_drive_file_orphaned(df.id, &reason)
                            .await?;
                    }
                }
            }
        }

        Ok(())
    }
}
