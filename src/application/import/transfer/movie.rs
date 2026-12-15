use crate::domain::{
    import::{
        MovieDetail,
        inner::MediaFile,
        paths::{get_movie_base_name, get_movie_path_in_library, get_year_from_date},
        policy::select_largest_media_file,
    },
    media::MediaType,
};
use tracing::info;

use super::{ImportedMedia, TransferWorkflow};
use crate::application::import::library::{
    existing_records_to_legacy_files, has_equal_or_larger_video, join_remote_dir,
};
use crate::{error::AppResult, log_time};

impl TransferWorkflow {
    pub(super) async fn transfer_movie(
        &self,
        detail: &MovieDetail,
        media_files: &[&MediaFile],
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

        let drive = self.primary_drive()?;
        let rel_dir = get_movie_path_in_library("", detail)
            .trim_start_matches('/')
            .to_owned();
        let movie_path = join_remote_dir(&drive.remote_path, &rel_dir);
        let movie_dir_id = self
            .resolve_or_ensure_drive_dir(&drive, &movie_path)
            .await?;
        let (existing_files, existing_file_ids) =
            existing_records_to_legacy_files(&existing_records);

        let name_prefix = format!(
            "{}.{}.",
            detail.title,
            get_year_from_date(detail.release_date.as_str()),
        );
        let saved_filename = self
            .transfer_media_file(
                &drive,
                &movie_path,
                &movie_dir_id,
                name_prefix.as_str(),
                media_file,
            )
            .await?;
        self.cleanup_replaced_movie_files(
            movie_path.as_str(),
            &existing_files,
            &existing_file_ids,
            &saved_filename,
        )
        .await?;
        Ok(Some(ImportedMedia::Movie {
            title: detail.title.to_owned(),
            year: get_year_from_date(detail.release_date.as_str()).to_owned(),
            size: media_file.video.size,
            cost: start_time.elapsed(),
            has_failed: saved_filename.is_none(),
        }))
    }
}
