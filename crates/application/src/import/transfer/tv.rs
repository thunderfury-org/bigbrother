use std::collections::BTreeMap;

use bigbrother_domain::{
    import::{
        TvDetail,
        inner::MediaFile,
        paths::{get_tv_base_name, get_tv_path_in_library},
    },
    media::MediaType,
};

use super::{ImportRouteContext, ImportedMedia, TransferWorkflow};
use crate::import::time_guard::log_time;
use bigbrother_domain::error::AppResult;

impl TransferWorkflow {
    pub(super) async fn transfer_tv(
        &self,
        detail: &TvDetail,
        files: &BTreeMap<u32, BTreeMap<u32, Vec<&MediaFile>>>,
        route: &ImportRouteContext,
    ) -> AppResult<Vec<ImportedMedia>> {
        let (_drive_guards, _media_guard) = self
            .acquire_import_media_locks(MediaType::Tv, detail.id)
            .await?;
        log_time!(format!("transfer tv {}", get_tv_base_name(detail)));

        let tv_rel_dir = get_tv_path_in_library("", detail)
            .trim_start_matches('/')
            .to_owned();

        let mut results = Vec::new();
        for (season_number, season_files) in files {
            results.push(
                self.transfer_season(detail, season_number, season_files, &tv_rel_dir, route)
                    .await?,
            );
        }

        Ok(results)
    }
}
