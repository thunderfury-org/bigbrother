use std::collections::HashMap;

use tracing::info;

use crate::domain::{import::inner::MediaFile, share::RawFile};
use crate::error::AppResult;

use super::TransferWorkflow;

impl TransferWorkflow {
    pub(super) async fn list_episode_files_in_library(
        &self,
        season_dir_id: &str,
    ) -> AppResult<(HashMap<u32, Vec<MediaFile>>, HashMap<String, String>)> {
        let (media_files, file_ids_by_name) =
            self.list_media_files_in_library(season_dir_id).await?;

        let grouped_files = media_files
            .into_iter()
            .map(|f| (f.metadata.episode_number.unwrap_or_default(), f))
            .fold(HashMap::new(), |mut acc, (episode, file)| {
                acc.entry(episode).or_insert_with(Vec::new).push(file);
                acc
            });

        Ok((grouped_files, file_ids_by_name))
    }

    pub(super) async fn list_movie_files_in_library(
        &self,
        movie_dir_id: &str,
    ) -> AppResult<(Vec<MediaFile>, HashMap<String, String>)> {
        self.list_media_files_in_library(movie_dir_id).await
    }

    async fn list_media_files_in_library(
        &self,
        dir_id: &str,
    ) -> AppResult<(Vec<MediaFile>, HashMap<String, String>)> {
        let files = self.library_gateway.list_library_files(dir_id).await?;

        let mut raw_files = Vec::new();
        let mut file_ids_by_name = HashMap::new();
        for file in &files {
            if file.is_dir {
                continue;
            }

            file_ids_by_name.insert(file.file_name.clone(), file.file_id.clone());
            raw_files.push(RawFile {
                id: file.file_id.parse::<i64>().ok(),
                name: file.file_name.to_owned(),
                hash: file.hash.as_str().into(),
                size: file.size,
                path: "".to_owned(),
            });
        }

        let media_files = self
            .metadata_lookup
            .build_media_files(raw_files, Vec::new());
        Ok((media_files, file_ids_by_name))
    }

    pub(super) async fn get_or_create_dir_in_library(&self, path: &str) -> AppResult<String> {
        info!("Checking if dir {} exists in library", path);
        let id = self.library_gateway.ensure_dir(path).await?;
        info!("Dir {} ready in library, id: {}", path, id);
        Ok(id)
    }
}
