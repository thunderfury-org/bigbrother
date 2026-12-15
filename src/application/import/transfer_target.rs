use std::collections::HashMap;

use crate::domain::import::inner::MediaFile;

use super::{TransferWorkflow, transfer_support::existing_season_dir_id};
use crate::domain::import::TvDetail;
use crate::error::AppResult;
use tracing::info;

type ResolvedSeasonTarget = (
    String,
    HashMap<u32, Vec<MediaFile>>,
    HashMap<String, String>,
);

impl TransferWorkflow {
    pub(super) async fn resolve_season_target(
        &self,
        detail: &TvDetail,
        season_number: &u32,
        tv_dir_id: &str,
        season_dir: &str,
        season_dir_ids: &HashMap<String, String>,
    ) -> AppResult<ResolvedSeasonTarget> {
        match existing_season_dir_id(season_dir, season_dir_ids) {
            Some(id) => {
                let (files, file_ids) = self.list_episode_files_in_library(id).await?;
                Ok((id.to_owned(), files, file_ids))
            }
            None => {
                let id = self
                    .library_gateway
                    .mkdir_library_dir(tv_dir_id, season_dir)
                    .await?;
                info!(
                    "Tv series {} season {} folder {} created in library, id: {}",
                    detail.name, season_number, season_dir, id
                );
                Ok((id, HashMap::new(), HashMap::new()))
            }
        }
    }
}
