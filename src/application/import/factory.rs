use std::sync::Arc;

use crate::{
    application::{
        import_local_store::ImportLocalStore,
        library_locks::LibraryLockCoordinator,
        ports::{
            DriveRegistryHandle, LibraryMediaUpdate, LibraryMediaUpdateKind,
            LibraryUpdateNotifierHandle, MediaLibraryRepo, notify_library_updates,
        },
    },
    domain::import::inner::Media,
    error::AppResult,
};

use super::identify::UnmatchedFile;
use super::metadata::MetadataLookup;
use super::{ImportRouteContext, ImportedMedia};

#[async_trait::async_trait]
pub trait MediaImporter: Send + Sync {
    async fn import_groups(
        &self,
        groups: Vec<Media>,
        unmatched: Vec<UnmatchedFile>,
    ) -> AppResult<Vec<ImportedMedia>>;

    async fn import_groups_with_route(
        &self,
        groups: Vec<Media>,
        unmatched: Vec<UnmatchedFile>,
        _route: ImportRouteContext,
    ) -> AppResult<Vec<ImportedMedia>> {
        self.import_groups(groups, unmatched).await
    }
}

pub type MediaImporterHandle = Arc<dyn MediaImporter>;

#[derive(Clone)]
pub(crate) struct TransferWorkflow {
    pub(super) drive_registry: DriveRegistryHandle,
    pub(super) media_library: MediaLibraryRepo,
    pub(super) local: ImportLocalStore,
    pub(super) metadata_lookup: MetadataLookup,
    pub(super) notifier: LibraryUpdateNotifierHandle,
    pub(super) lock_coordinator: LibraryLockCoordinator,
}

impl TransferWorkflow {
    pub(crate) fn new(
        drive_registry: DriveRegistryHandle,
        media_library: MediaLibraryRepo,
        lock_coordinator: LibraryLockCoordinator,
        local: ImportLocalStore,
        notifier: LibraryUpdateNotifierHandle,
    ) -> Self {
        Self {
            drive_registry,
            media_library,
            local,
            metadata_lookup: MetadataLookup::default(),
            notifier,
            lock_coordinator,
        }
    }

    pub(super) fn local(&self) -> &ImportLocalStore {
        &self.local
    }

    pub(super) async fn queue_library_update(&self, path: String, kind: LibraryMediaUpdateKind) {
        notify_library_updates(self.notifier.as_ref(), &[LibraryMediaUpdate { path, kind }]).await;
    }
}

#[async_trait::async_trait]
impl MediaImporter for TransferWorkflow {
    async fn import_groups(
        &self,
        groups: Vec<Media>,
        unmatched: Vec<UnmatchedFile>,
    ) -> AppResult<Vec<ImportedMedia>> {
        TransferWorkflow::import_groups_with_route(
            self,
            groups,
            unmatched,
            ImportRouteContext::hash_only(),
        )
        .await
    }

    async fn import_groups_with_route(
        &self,
        groups: Vec<Media>,
        unmatched: Vec<UnmatchedFile>,
        route: ImportRouteContext,
    ) -> AppResult<Vec<ImportedMedia>> {
        TransferWorkflow::import_groups_with_route(self, groups, unmatched, route).await
    }
}
