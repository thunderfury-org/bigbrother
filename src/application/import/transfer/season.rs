use std::collections::{BTreeMap, HashMap, HashSet};

use futures::stream::{FuturesUnordered, StreamExt};
use tracing::info;

use crate::application::import::library::{
    existing_records_to_legacy_files, has_equal_or_larger_video, join_remote_dir,
};
use crate::application::import::transfer_support::{
    SeasonTransferState, accumulate_episode_transfer_result, build_imported_tv_result,
};
use crate::application::ports::{LibraryFileWithDriveRecord, RegisteredDrive};
use crate::domain::import::{
    TvDetail, inner::MediaFile, paths::get_tv_base_name, policy::select_largest_media_file,
};
use crate::domain::library::LibraryFileRole;
use crate::domain::media::MediaType;
use crate::{error::AppResult, log_time};

use super::episode::TransferEpisodePlan;
use super::{ImportedMedia, TransferWorkflow};

const EPISODE_TRANSFER_CONCURRENCY: usize = 4;

impl TransferWorkflow {
    pub(super) async fn transfer_season(
        &self,
        detail: &TvDetail,
        season_number: &u32,
        season_files: &BTreeMap<u32, Vec<&MediaFile>>,
        tv_rel_dir: &str,
    ) -> AppResult<ImportedMedia> {
        log_time!(format!(
            "transfer tv {} season {:02}",
            get_tv_base_name(detail),
            season_number
        ));
        let start_time = std::time::Instant::now();

        let existing_records = self
            .media_library
            .find_media_library_files(MediaType::Tv, detail.id, Some(*season_number), None)
            .await?;

        let mut existing_by_episode: HashMap<u32, Vec<LibraryFileWithDriveRecord>> = HashMap::new();
        let mut existing_episode_numbers = HashSet::new();
        for rec in existing_records {
            if let Some(ep_num) = rec.episode_number {
                if rec.library_file.file_role == LibraryFileRole::Video {
                    existing_episode_numbers.insert(ep_num);
                }
                existing_by_episode.entry(ep_num).or_default().push(rec);
            }
        }

        let mut pending_episodes = Vec::new();
        for (&episode_number, files) in season_files {
            let media_file = select_largest_media_file(
                files,
                format!(
                    "tv series {} season {} episode {}",
                    detail.name, season_number, episode_number
                )
                .as_str(),
            )?;
            let existing_for_ep = existing_by_episode
                .get(&episode_number)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            if has_equal_or_larger_video(existing_for_ep, media_file.video.size) {
                info!(
                    "Skipping {} S{:02}E{:02} because an equal or larger file already exists in library",
                    detail.name, season_number, episode_number
                );
                continue;
            }
            pending_episodes.push((episode_number, media_file, existing_for_ep));
        }

        if pending_episodes.is_empty() {
            return Ok(build_imported_tv_result(
                detail,
                *season_number,
                SeasonTransferState::default(),
                &existing_episode_numbers,
                start_time.elapsed(),
            ));
        }

        let drive = self.primary_drive()?;
        let season_rel_dir = format!("{tv_rel_dir}/Season {:02}", season_number);
        let season_full_path = join_remote_dir(&drive.remote_path, &season_rel_dir);
        let season_dir_id = self
            .resolve_or_ensure_drive_dir(&drive, &season_full_path)
            .await?;

        let mut state = SeasonTransferState::default();
        let episode_results = self
            .transfer_season_episodes(
                &drive,
                detail,
                *season_number,
                &season_full_path,
                &season_dir_id,
                &pending_episodes,
            )
            .await?;
        for (episode_number, res) in episode_results {
            accumulate_episode_transfer_result(&mut state, episode_number, res);
        }

        Ok(build_imported_tv_result(
            detail,
            *season_number,
            state,
            &existing_episode_numbers,
            start_time.elapsed(),
        ))
    }

    async fn transfer_season_episodes(
        &self,
        drive: &RegisteredDrive,
        detail: &TvDetail,
        season_number: u32,
        season_full_path: &str,
        season_dir_id: &str,
        pending_episodes: &[(u32, &MediaFile, &[LibraryFileWithDriveRecord])],
    ) -> AppResult<Vec<(u32, Option<(bool, u64)>)>> {
        let mut next_index = 0;
        let mut in_flight = FuturesUnordered::new();
        let mut results = Vec::with_capacity(pending_episodes.len());
        let mut first_err = None;

        loop {
            while first_err.is_none()
                && next_index < pending_episodes.len()
                && in_flight.len() < EPISODE_TRANSFER_CONCURRENCY
            {
                let (episode_number, media_file, existing_records) = pending_episodes[next_index];
                next_index += 1;
                in_flight.push(async move {
                    let (existing_files, existing_file_ids) =
                        existing_records_to_legacy_files(existing_records);
                    let result = self
                        .transfer_episode(&TransferEpisodePlan {
                            drive,
                            detail,
                            season_number,
                            episode_number,
                            media_file,
                            season_full_path,
                            season_dir_id,
                            existing_files: &existing_files,
                            existing_file_ids: &existing_file_ids,
                        })
                        .await;
                    (episode_number, result)
                });
            }

            match in_flight.next().await {
                Some((episode_number, Ok(value))) => results.push((episode_number, value)),
                Some((_, Err(err))) => {
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                }
                None => break,
            }
        }

        if let Some(err) = first_err {
            return Err(err);
        }

        results.sort_unstable_by_key(|(episode_number, _)| *episode_number);
        Ok(results)
    }
}
