mod finalize;
mod upload;

use std::collections::HashSet;

use crate::application::import::ImportRouteContext;
use crate::application::import::library::{CandidateDriveAttempt, TransferMethod, join_remote_dir};
use crate::application::ports::{
    DriveFileRecord, EpisodeSlotInput, MediaItemUpsert, RegisteredDrive,
};
use bigbrother_domain::error::AppResult;
use bigbrother_domain::import::inner::MediaFile;
use bigbrother_domain::import::policy::format_video_file_name;
use bigbrother_domain::share::RawFile;

use super::{
    TransferWorkflow,
    transfer_support::{build_subtitle_transfer_plan, log_file_not_saved},
};

#[derive(Clone)]
pub(super) struct ImportTargetMedia {
    pub media_item: MediaItemUpsert,
    pub episode: Option<EpisodeSlotInput>,
}

pub(super) struct SavedMediaTransfer {
    pub committed_library_file_ids: HashSet<i64>,
    pub local_written_paths: HashSet<String>,
    pub new_drive_file_ids: HashSet<i64>,
    pub replaced_drive_files: Vec<DriveFileRecord>,
}

struct WinningVideoTransfer {
    drive: RegisteredDrive,
    method: TransferMethod,
    remote_dir: String,
    parent_dir_id: String,
    remote_file_id: String,
    provider_meta_json: Option<String>,
}

impl TransferWorkflow {
    pub(super) async fn transfer_media_file(
        &self,
        candidates: &[CandidateDriveAttempt],
        target: &ImportTargetMedia,
        rel_dir: &str,
        name_prefix: &str,
        media_file: &MediaFile,
        route: &ImportRouteContext,
    ) -> AppResult<Option<SavedMediaTransfer>> {
        let video_file_name = format_video_file_name(name_prefix, media_file);
        let Some(mut winner) = self
            .try_transfer_video_on_candidates(
                candidates,
                rel_dir,
                &video_file_name,
                &media_file.video,
                route,
            )
            .await?
        else {
            log_file_not_saved(&video_file_name);
            return Ok(None);
        };
        let video_parent_dir_id = winner.parent_dir_id.clone();

        let mut uploaded_subtitles = Vec::new();
        for (subtitle, subtitle_file_name) in
            build_subtitle_transfer_plan(media_file, &video_file_name)
        {
            let res = self
                .transfer_raw_file_with_retry_method(
                    &winner.drive,
                    &winner.remote_dir,
                    &mut winner.parent_dir_id,
                    &subtitle_file_name,
                    subtitle,
                    winner.method,
                    route,
                )
                .await;
            match res {
                Ok(Some(sub_saved)) => uploaded_subtitles.push((
                    subtitle,
                    subtitle_file_name,
                    sub_saved,
                    winner.parent_dir_id.clone(),
                )),
                Ok(None) => {
                    log_file_not_saved(&subtitle_file_name);
                    let mut cleanup_ids = vec![winner.remote_file_id];
                    cleanup_ids.extend(
                        uploaded_subtitles
                            .into_iter()
                            .map(|(_, _, saved, _)| saved.remote_file_id),
                    );
                    let _ = winner.drive.gateway.trash_library_files(&cleanup_ids).await;
                    return Ok(None);
                }
                Err(err) => {
                    let mut cleanup_ids = vec![winner.remote_file_id];
                    cleanup_ids.extend(
                        uploaded_subtitles
                            .into_iter()
                            .map(|(_, _, saved, _)| saved.remote_file_id),
                    );
                    let _ = winner.drive.gateway.trash_library_files(&cleanup_ids).await;
                    return Err(err);
                }
            }
        }

        let mut committed_library_file_ids = HashSet::new();
        let mut local_written_paths = HashSet::new();
        let mut new_drive_file_ids = HashSet::new();
        let mut replaced_drive_files = Vec::new();

        let video_commit_res = self
            .persist_and_finish_video_transfer(
                &winner.drive,
                &winner.remote_dir,
                rel_dir,
                target,
                media_file,
                video_file_name.as_str(),
                winner.remote_file_id.as_str(),
                winner.provider_meta_json,
                &video_parent_dir_id,
            )
            .await;

        let (video_commit, strm_path) = match video_commit_res {
            Ok(ok) => ok,
            Err(err) => {
                let mut cleanup_ids = vec![winner.remote_file_id];
                cleanup_ids.extend(
                    uploaded_subtitles
                        .into_iter()
                        .map(|(_, _, saved, _)| saved.remote_file_id),
                );
                let _ = winner.drive.gateway.trash_library_files(&cleanup_ids).await;
                return Err(err);
            }
        };

        committed_library_file_ids.insert(video_commit.record.library_file.id);
        new_drive_file_ids.insert(video_commit.record.drive_file.id);
        local_written_paths.insert(strm_path.clone());
        if let Some(replaced) = video_commit.replaced_drive_file {
            replaced_drive_files.push(replaced);
        }

        for (subtitle, subtitle_file_name, sub_saved, sub_parent_dir_id) in uploaded_subtitles {
            match self
                .persist_and_finish_subtitle_transfer(
                    &winner.drive,
                    &winner.remote_dir,
                    rel_dir,
                    target,
                    subtitle,
                    &subtitle_file_name,
                    &sub_saved.remote_file_id,
                    sub_saved.provider_meta_json,
                    &sub_parent_dir_id,
                )
                .await
            {
                Ok((commit_res, local_path)) => {
                    committed_library_file_ids.insert(commit_res.record.library_file.id);
                    new_drive_file_ids.insert(commit_res.record.drive_file.id);
                    local_written_paths.insert(local_path);
                    if let Some(replaced) = commit_res.replaced_drive_file {
                        replaced_drive_files.push(replaced);
                    }
                }
                Err(err) => {
                    tracing::warn!(
                        drive_id = %winner.drive.drive_id,
                        subtitle = %subtitle_file_name,
                        error = %err,
                        "Subtitle persistence failed after video commit; continuing without failing video import"
                    );
                    let _ = winner
                        .drive
                        .gateway
                        .trash_library_files(&[sub_saved.remote_file_id])
                        .await;
                }
            }
        }

        self.queue_library_update(
            strm_path,
            crate::application::ports::LibraryMediaUpdateKind::Created,
        )
        .await;

        Ok(Some(SavedMediaTransfer {
            committed_library_file_ids,
            local_written_paths,
            new_drive_file_ids,
            replaced_drive_files,
        }))
    }

    async fn try_transfer_video_on_candidates(
        &self,
        candidates: &[CandidateDriveAttempt],
        rel_dir: &str,
        video_file_name: &str,
        video: &RawFile,
        route: &ImportRouteContext,
    ) -> AppResult<Option<WinningVideoTransfer>> {
        for candidate in candidates {
            let remote_dir = join_remote_dir(&candidate.drive.remote_path, rel_dir);
            let mut parent_dir_id = self
                .resolve_or_ensure_drive_dir(&candidate.drive, &remote_dir)
                .await?;
            let res = self
                .transfer_raw_file_with_retry_method(
                    &candidate.drive,
                    &remote_dir,
                    &mut parent_dir_id,
                    video_file_name,
                    video,
                    candidate.method,
                    route,
                )
                .await?;
            if let Some(saved) = res {
                return Ok(Some(WinningVideoTransfer {
                    drive: candidate.drive.clone(),
                    method: candidate.method,
                    remote_dir,
                    parent_dir_id,
                    remote_file_id: saved.remote_file_id,
                    provider_meta_json: saved.provider_meta_json,
                }));
            }
        }
        Ok(None)
    }
}
