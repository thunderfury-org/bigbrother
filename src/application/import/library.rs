use std::collections::HashMap;

use tracing::info;

use crate::application::ports::{DriveDirInput, LibraryFileWithDriveRecord, RegisteredDrive};
use crate::domain::import::inner::MediaFile;
use crate::domain::import::policy::{
    group_video_and_subtitle_files, should_skip_existing_video_size,
};
use crate::domain::library::LibraryFileRole;
use crate::domain::library::path_mapping::normalize_remote_path;
use crate::domain::media::Metadata;
use crate::domain::share::{FileHash, RawFile};
use crate::error::AppResult;

use super::TransferWorkflow;

pub(super) fn join_remote_dir(drive_remote_root: &str, rel_dir_path: &str) -> String {
    let clean_root = normalize_remote_path(drive_remote_root);
    let clean_rel = rel_dir_path.trim().trim_matches('/');
    if clean_rel.is_empty() {
        clean_root
    } else if clean_root == "/" {
        normalize_remote_path(&format!("/{clean_rel}"))
    } else {
        normalize_remote_path(&format!("{clean_root}/{clean_rel}"))
    }
}

fn dir_leaf_name(normalized_remote_path: &str) -> String {
    if normalized_remote_path == "/" {
        String::new()
    } else {
        normalized_remote_path
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_owned()
    }
}

pub(super) fn has_equal_or_larger_video(
    records: &[LibraryFileWithDriveRecord],
    incoming_size: u64,
) -> bool {
    should_skip_existing_video_size(
        records
            .iter()
            .filter(|r| r.library_file.file_role == LibraryFileRole::Video)
            .map(|r| r.library_file.size),
        incoming_size,
    )
}

pub(super) fn existing_records_to_legacy_files(
    records: &[LibraryFileWithDriveRecord],
) -> (Vec<MediaFile>, HashMap<String, String>) {
    let mut raw_files = Vec::new();
    let mut file_ids_by_name = HashMap::new();
    for rec in records {
        file_ids_by_name.insert(
            rec.library_file.file_name.clone(),
            rec.drive_file.remote_file_id.clone(),
        );
        raw_files.push((
            Metadata::parse(&rec.library_file.file_name),
            RawFile {
                id: rec.drive_file.remote_file_id.parse::<i64>().ok(),
                name: rec.library_file.file_name.clone(),
                hash: rec
                    .library_file
                    .hash
                    .clone()
                    .unwrap_or_else(|| FileHash::Md5(String::new())),
                size: rec.library_file.size,
                path: String::new(),
            },
        ));
    }
    (
        group_video_and_subtitle_files(raw_files, Vec::new()),
        file_ids_by_name,
    )
}

impl TransferWorkflow {
    pub(super) async fn resolve_or_ensure_drive_dir(
        &self,
        drive: &RegisteredDrive,
        remote_dir: &str,
    ) -> AppResult<String> {
        let norm_dir = normalize_remote_path(remote_dir);
        if let Some(dir_id) = self
            .media_library
            .resolve_drive_dir_id(&drive.drive_id, &norm_dir)
            .await?
        {
            return Ok(dir_id);
        }

        let _dir_guard = self
            .lock_coordinator
            .acquire_drive_dir(&drive.drive_id, &norm_dir)
            .await?;

        if let Some(dir_id) = self
            .media_library
            .resolve_drive_dir_id(&drive.drive_id, &norm_dir)
            .await?
        {
            return Ok(dir_id);
        }

        info!(
            drive_id = %drive.drive_id,
            remote_dir = %norm_dir,
            "Ensuring remote directory in drive library"
        );
        let dir_id = drive.gateway.ensure_dir(&norm_dir).await?;
        self.media_library
            .upsert_drive_dirs(
                &drive.drive_id,
                &[DriveDirInput {
                    remote_file_id: dir_id.clone(),
                    parent_remote_file_id: None,
                    file_name: dir_leaf_name(&norm_dir),
                    remote_path: norm_dir,
                }],
            )
            .await?;
        Ok(dir_id)
    }

    pub(super) async fn heal_stale_drive_dir(
        &self,
        drive: &RegisteredDrive,
        remote_dir: &str,
        stale_dir_id: &str,
    ) -> AppResult<String> {
        let norm_dir = normalize_remote_path(remote_dir);
        let _dir_guard = self
            .lock_coordinator
            .acquire_drive_dir(&drive.drive_id, &norm_dir)
            .await?;

        if let Some(current_id) = self
            .media_library
            .resolve_drive_dir_id(&drive.drive_id, &norm_dir)
            .await?
            && current_id != stale_dir_id
        {
            return Ok(current_id);
        }

        info!(
            drive_id = %drive.drive_id,
            remote_dir = %norm_dir,
            stale_dir_id = %stale_dir_id,
            "Healing stale remote directory cache"
        );
        self.media_library
            .invalidate_drive_dir_subtree(&drive.drive_id, &norm_dir)
            .await?;
        drive
            .gateway
            .invalidate_dir_cache(stale_dir_id, &norm_dir)
            .await;

        let fresh_dir_id = drive.gateway.ensure_dir(&norm_dir).await?;
        self.media_library
            .upsert_drive_dirs(
                &drive.drive_id,
                &[DriveDirInput {
                    remote_file_id: fresh_dir_id.clone(),
                    parent_remote_file_id: None,
                    file_name: dir_leaf_name(&norm_dir),
                    remote_path: norm_dir,
                }],
            )
            .await?;
        Ok(fresh_dir_id)
    }
}
