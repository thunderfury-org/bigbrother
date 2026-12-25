use crate::application::import::transfer_save::ImportTargetMedia;
use crate::application::ports::{EpisodeSlotInput, LibraryFileWithDriveRecord, MediaItemUpsert};
use bigbrother_domain::error::AppResult;
use bigbrother_domain::import::{TvDetail, inner::MediaFile, paths::get_year_from_date};
use bigbrother_domain::library::import_paths::{get_subcategory, get_tv_category};
use bigbrother_domain::media::MediaType;

use super::{ImportRouteContext, TransferWorkflow};

pub(super) struct TransferEpisodePlan<'a> {
    pub detail: &'a TvDetail,
    pub season_number: u32,
    pub episode_number: u32,
    pub media_file: &'a MediaFile,
    pub tv_rel_dir: &'a str,
    pub season_rel_dir: &'a str,
    pub existing_records: &'a [LibraryFileWithDriveRecord],
    pub route: &'a ImportRouteContext,
}

impl TransferWorkflow {
    pub(super) async fn transfer_episode(
        &self,
        args: &TransferEpisodePlan<'_>,
    ) -> AppResult<Option<(bool, u64)>> {
        let candidates =
            self.candidate_drives_for_route(args.route, &args.media_file.video.hash)?;
        let year = get_year_from_date(args.detail.first_air_date.as_str());
        let genre_ids: Vec<u32> = args.detail.genres.iter().map(|g| g.id).collect();
        let target = ImportTargetMedia {
            media_item: MediaItemUpsert {
                media_type: MediaType::Tv,
                tmdb_id: args.detail.id,
                title: args.detail.name.clone(),
                original_title: (!args.detail.original_name.trim().is_empty())
                    .then(|| args.detail.original_name.clone()),
                year: (!year.trim().is_empty()).then(|| year.to_owned()),
                category: Some(get_tv_category(&genre_ids).to_owned()),
                subcategory: Some(get_subcategory(&args.detail.origin_country).to_owned()),
                library_dir_rel_path: args.tv_rel_dir.to_owned(),
            },
            episode: Some(EpisodeSlotInput {
                season_number: args.season_number,
                season_rel_path: args.season_rel_dir.to_owned(),
                episode_number: args.episode_number,
                second_episode_number: args.media_file.metadata.second_episode_number,
            }),
        };
        let name_prefix = format!(
            "{}.{}.S{:02}E{:02}.",
            args.detail.name, year, args.season_number, args.episode_number
        );
        let saved = self
            .transfer_media_file(
                &candidates,
                &target,
                args.season_rel_dir,
                name_prefix.as_str(),
                args.media_file,
                args.route,
            )
            .await?;

        match saved {
            Some(saved) => {
                self.cleanup_replaced_media_files(args.existing_records, &saved)
                    .await?;
                Ok(Some((true, args.media_file.video.size)))
            }
            None => Ok(Some((false, 0))),
        }
    }
}
