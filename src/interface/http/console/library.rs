use std::sync::Arc;

use axum::Router;

use crate::{
    application::library_sync::LibrarySyncController,
    interface::http::{
        library::{self, LibrarySyncState},
        library_workbench::{self, LibraryWorkbenchState},
        media_dirs::{self, MediaDirsState},
    },
};

use super::{DeleteMediaServiceFactory, LibraryWorkbenchDeps};

pub(crate) struct LibraryDeps {
    pub(crate) library_sync: Option<Arc<LibrarySyncController>>,
    pub(crate) workbench: LibraryWorkbenchDeps,
    pub(crate) delete_media_service_factory: Option<DeleteMediaServiceFactory>,
}

pub(crate) fn router(deps: LibraryDeps) -> Router {
    let media_dirs_router = media_dirs::router(MediaDirsState {
        delete_media_service_factory: deps.delete_media_service_factory.clone(),
    });
    let sync_router = library::router(LibrarySyncState {
        library_sync: deps.library_sync,
        workbench: deps.workbench.clone(),
    });
    let workbench_router = library_workbench::router(LibraryWorkbenchState {
        workbench: deps.workbench,
        delete_media_service_factory: deps.delete_media_service_factory,
    });

    Router::new()
        .merge(media_dirs_router)
        .merge(sync_router)
        .merge(workbench_router)
}
