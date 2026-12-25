use crate::application::import::library::has_equal_or_larger_video;
use crate::application::import::transfer_save::ImportTargetMedia;
use crate::application::ports::MediaItemUpsert;
use bigbrother_domain::library::import_paths::{CATEGORY_MOVIE, get_subcategory};
use bigbrother_domain::{
    import::{
        MovieDetail,
        inner::MediaFile,
        paths::{get_movie_base_name, get_movie_path_in_library, get_year_from_date},
        policy::select_largest_media_file,
    },
    media::MediaType,
};
use tracing::info;

use super::{ImportRouteContext, ImportedMedia, TransferWorkflow};
use crate::log_time;
use bigbrother_domain::error::AppResult;

impl TransferWorkflow {
    pub(super) async fn transfer_movie(
        &self,
        detail: &MovieDetail,
        media_files: &[&MediaFile],
        route: &ImportRouteContext,
    ) -> AppResult<Option<ImportedMedia>> {
        let (_drive_guards, _media_guard) = self
            .acquire_import_media_locks(MediaType::Movie, detail.id)
            .await?;
        log_time!(format!("transfer movie {}", get_movie_base_name(detail)));
        let start_time = std::time::Instant::now();

        let media_file =
            select_largest_media_file(media_files, format!("movie {}", detail.title).as_str())?;
        let existing_records = self
            .media_library
            .find_media_library_files(MediaType::Movie, detail.id, None, None)
            .await?;

        if has_equal_or_larger_video(&existing_records, media_file.video.size) {
            info!(
                "Skipping movie {} because an equal or larger file already exists in library",
                media_file.video.name
            );
            return Ok(None);
        }

        let candidates = self.candidate_drives_for_route(route, &media_file.video.hash)?;
        let rel_dir = get_movie_path_in_library("", detail)
            .trim_start_matches('/')
            .to_owned();
        let year = get_year_from_date(detail.release_date.as_str());
        let target = ImportTargetMedia {
            media_item: MediaItemUpsert {
                media_type: MediaType::Movie,
                tmdb_id: detail.id,
                title: detail.title.clone(),
                original_title: (!detail.original_title.trim().is_empty())
                    .then(|| detail.original_title.clone()),
                year: (!year.trim().is_empty()).then(|| year.to_owned()),
                category: Some(CATEGORY_MOVIE.to_owned()),
                subcategory: Some(get_subcategory(&detail.origin_country).to_owned()),
                library_dir_rel_path: rel_dir.clone(),
            },
            episode: None,
        };

        let name_prefix = format!("{}.{}.", detail.title, year);
        let saved = self
            .transfer_media_file(
                &candidates,
                &target,
                &rel_dir,
                name_prefix.as_str(),
                media_file,
                route,
            )
            .await?;
        if let Some(saved) = &saved {
            self.cleanup_replaced_media_files(&existing_records, saved)
                .await?;
        }
        Ok(Some(ImportedMedia::Movie {
            title: detail.title.to_owned(),
            year: year.to_owned(),
            size: media_file.video.size,
            cost: start_time.elapsed(),
            has_failed: saved.is_none(),
        }))
    }
}
