mod episode;
mod movie;
mod season;
mod tv;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use tracing::info;

use crate::application::library_locks::{DriveSharedGuard, MediaLockGuard};
use crate::application::ports::{
    LibraryMediaUpdate, LibraryUpdateNotifier, notify_library_updates,
};
use crate::domain::import::inner::{Media, MediaFile};
use crate::domain::media::MediaType;
use crate::error::AppResult;

use super::identify::UnmatchedFile;
use super::{ImportRouteContext, ImportedMedia, TransferWorkflow};

impl TransferWorkflow {
    pub(crate) async fn import_groups_with_route(
        &self,
        groups: Vec<Media>,
        unmatched: Vec<UnmatchedFile>,
        route: ImportRouteContext,
    ) -> AppResult<Vec<ImportedMedia>> {
        let buffer = BufferingLibraryUpdateNotifier::default();
        let scoped = Self {
            drive_registry: self.drive_registry.clone(),
            media_library: self.media_library.clone(),
            local: self.local.clone(),
            metadata_lookup: self.metadata_lookup.clone(),
            notifier: Arc::new(buffer.clone()),
            lock_coordinator: self.lock_coordinator.clone(),
        };
        let result = scoped.execute_import_plan(&groups, &route).await;
        notify_library_updates(self.notifier.as_ref(), &buffer.take()).await;
        let mut results = result?;
        info!(
            media_group_count = groups.len(),
            unmatched_count = unmatched.len(),
            "Executed import plan"
        );

        if !unmatched.is_empty() {
            results.push(ImportedMedia::Skipped {
                count: unmatched.len(),
                files: unmatched
                    .iter()
                    .map(|u| format!("{}/{}", u.file_path, u.file_name))
                    .collect(),
            });
        }

        Ok(results)
    }

    async fn execute_import_plan(
        &self,
        medias: &[Media],
        route: &ImportRouteContext,
    ) -> AppResult<Vec<ImportedMedia>> {
        let mut results = Vec::with_capacity(medias.len());
        for media in medias {
            match media {
                Media::Movie { detail, files } => {
                    let refs: Vec<&MediaFile> = files.iter().collect();
                    if let Some(imported) = self.transfer_movie(detail, &refs, route).await? {
                        results.push(imported);
                    }
                }
                Media::Tv { detail, files } => {
                    let refs = borrow_tv_files(files);
                    results.extend(self.transfer_tv(detail, &refs, route).await?);
                }
            }
        }

        Ok(results)
    }

    pub(super) async fn acquire_import_media_locks(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
    ) -> AppResult<(Vec<DriveSharedGuard>, MediaLockGuard)> {
        let enabled = self.drive_registry.list_enabled_drives();
        let drive_ids: Vec<&str> = enabled.iter().map(|d| d.drive_id.as_str()).collect();
        let session = self.lock_coordinator.session();
        let drive_guards = session.acquire_drives_shared(&drive_ids).await?;
        let media_guard = session.acquire_media(media_type, tmdb_id).await?;
        Ok((drive_guards, media_guard))
    }
}

#[derive(Clone, Default)]
struct BufferingLibraryUpdateNotifier {
    updates: Arc<Mutex<Vec<LibraryMediaUpdate>>>,
}

impl BufferingLibraryUpdateNotifier {
    fn take(&self) -> Vec<LibraryMediaUpdate> {
        std::mem::take(&mut *self.updates.lock().unwrap())
    }
}

#[async_trait::async_trait]
impl LibraryUpdateNotifier for BufferingLibraryUpdateNotifier {
    async fn notify(&self, updates: &[LibraryMediaUpdate]) -> AppResult<()> {
        self.updates.lock().unwrap().extend_from_slice(updates);
        Ok(())
    }
}

fn borrow_tv_files(
    files: &BTreeMap<u32, BTreeMap<u32, Vec<MediaFile>>>,
) -> BTreeMap<u32, BTreeMap<u32, Vec<&MediaFile>>> {
    files
        .iter()
        .map(|(&season, episodes)| {
            let eps = episodes
                .iter()
                .map(|(&ep, files)| (ep, files.iter().collect()))
                .collect();
            (season, eps)
        })
        .collect()
}
