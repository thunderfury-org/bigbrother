use std::collections::HashMap;

use crate::application::ports::RegisteredDrive;
use crate::domain::import::{TvDetail, inner::MediaFile, paths::get_year_from_date};
use crate::error::AppResult;

use super::TransferWorkflow;

pub(super) struct TransferEpisodePlan<'a> {
    pub drive: &'a RegisteredDrive,
    pub detail: &'a TvDetail,
    pub season_number: u32,
    pub episode_number: u32,
    pub media_file: &'a MediaFile,
    pub season_full_path: &'a str,
    pub season_dir_id: &'a str,
    pub existing_files: &'a [MediaFile],
    pub existing_file_ids: &'a HashMap<String, String>,
}

impl TransferWorkflow {
    pub(super) async fn transfer_episode(
        &self,
        args: &TransferEpisodePlan<'_>,
    ) -> AppResult<Option<(bool, u64)>> {
        let name_prefix = format!(
            "{}.{}.S{:02}E{:02}.",
            args.detail.name,
            get_year_from_date(args.detail.first_air_date.as_str()),
            args.season_number,
            args.episode_number
        );
        let saved_filename = self
            .transfer_media_file(
                args.drive,
                args.season_full_path,
                args.season_dir_id,
                name_prefix.as_str(),
                args.media_file,
            )
            .await?;

        match saved_filename {
            Some(name) => {
                self.cleanup_replaced_episode_files(
                    args.season_full_path,
                    (!args.existing_files.is_empty()).then_some(args.existing_files),
                    args.existing_file_ids,
                    name.as_str(),
                )
                .await?;

                Ok(Some((true, args.media_file.video.size)))
            }
            None => Ok(Some((false, 0))),
        }
    }
}
