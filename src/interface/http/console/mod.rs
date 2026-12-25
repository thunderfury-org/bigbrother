use std::sync::Arc;

use axum::{Router, extract::OriginalUri, response::Response, routing::get};
use rust_embed::Embed;

use crate::{
    application::{
        delete_media::DeleteMediaService,
        drive_auth::DriveAuthorizationService,
        file_index::FileIndexService,
        import::MediaImporterHandle,
        integration_check::IntegrationCheckService,
        media_library::MediaLibraryWorkbenchService,
        ports::{
            CommunityCatalogHandle, DriveRegistryHandle, ImportRecordRepo, MediaLibraryRepo,
            ShareResolverHandle, SubscriptionRepo,
        },
        recorded_import::RecordedImportService,
    },
    interface::{
        config_coordinator::ConfigCoordinator,
        http::console_assets::{AssetFile, resolve_asset},
        library_sync::LibrarySyncController,
        runtime::{IdentifyService, MediaDownloadUrlService, SubscriptionService},
    },
};

pub(crate) mod community;
pub(crate) mod files;
pub(crate) mod imports;
pub(crate) mod library;
pub(super) mod response;
pub(crate) mod settings;
pub(crate) mod share;
pub(crate) mod subscriptions;

pub(super) use response::{app_error_status, app_error_to_response, json_response};

pub(crate) type ImportPipelineFactory =
    Arc<dyn Fn() -> (IdentifyService, MediaImporterHandle) + Send + Sync>;
pub(crate) type DeleteMediaServiceFactory = Arc<dyn Fn() -> DeleteMediaService + Send + Sync>;
pub(crate) type CommunityCatalogFactory = Arc<dyn Fn() -> CommunityCatalogHandle + Send + Sync>;
pub(crate) type DriveRegistryFactory = Arc<dyn Fn() -> DriveRegistryHandle + Send + Sync>;

#[derive(Clone, Default)]
pub(crate) struct LibraryWorkbenchDeps {
    pub(crate) media_library_repo: Option<MediaLibraryRepo>,
    pub(crate) drive_registry_factory: Option<DriveRegistryFactory>,
    pub(crate) download_url_service: Option<Arc<MediaDownloadUrlService>>,
    pub(crate) config_coordinator: Option<Arc<ConfigCoordinator>>,
}

impl LibraryWorkbenchDeps {
    pub(in crate::interface::http) fn snapshot(
        &self,
    ) -> Option<(MediaLibraryWorkbenchService, String)> {
        let repo = self.media_library_repo.as_ref()?.clone();
        let drives = self.drive_registry_factory.as_ref()?();
        let (local_path, strm_download_url) = self
            .config_coordinator
            .as_ref()
            .map(|coordinator| {
                let cfg = coordinator.current_config();
                (
                    cfg.media.local_path,
                    cfg.media.server.get_strm_download_url(),
                )
            })
            .unwrap_or_else(|| ("./library".to_owned(), "http://127.0.0.1:3100/d".to_owned()));
        Some((
            MediaLibraryWorkbenchService::new(
                repo,
                drives,
                self.download_url_service.clone(),
                local_path,
            ),
            strm_download_url,
        ))
    }
}

pub(crate) struct ConsoleDeps {
    pub(crate) import_record_repo: ImportRecordRepo,
    pub(crate) file_index_service: FileIndexService,
    pub(crate) import_pipeline_factory: ImportPipelineFactory,
    pub(crate) recorded_import: Arc<RecordedImportService>,
    pub(crate) subscription_service: SubscriptionService,
    pub(crate) subscription_repo: SubscriptionRepo,
    pub(crate) delete_media_service_factory: DeleteMediaServiceFactory,
    pub(crate) community_catalog_factory: CommunityCatalogFactory,
    pub(crate) share_resolver: ShareResolverHandle,
    pub(crate) library_sync: LibrarySyncController,
    pub(crate) media_library_repo: MediaLibraryRepo,
    pub(crate) drive_registry_factory: DriveRegistryFactory,
    pub(crate) download_url_service: Arc<MediaDownloadUrlService>,
    pub(crate) config_coordinator: ConfigCoordinator,
    pub(crate) drive_auth: DriveAuthorizationService,
    pub(crate) integration_check: IntegrationCheckService,
}

#[derive(Embed)]
#[folder = "web/dist"]
struct Assets;

fn embedded_lookup(path: &str) -> Option<AssetFile> {
    let file = Assets::get(path)?;
    Some(AssetFile {
        bytes: file.data,
        mime: file.metadata.mimetype().to_owned().into(),
    })
}

async fn static_handler(OriginalUri(uri): OriginalUri) -> Response {
    resolve_asset(uri.path(), embedded_lookup)
}

pub(crate) fn new_router(deps: ConsoleDeps) -> Router {
    let file_index_service = Arc::new(deps.file_index_service);
    let import_pipeline_factory = Some(deps.import_pipeline_factory);
    let recorded_import = Some(deps.recorded_import);
    let share_resolver = Some(deps.share_resolver);
    let config_coordinator = Some(Arc::new(deps.config_coordinator));
    let workbench = LibraryWorkbenchDeps {
        media_library_repo: Some(deps.media_library_repo),
        drive_registry_factory: Some(deps.drive_registry_factory),
        download_url_service: Some(deps.download_url_service),
        config_coordinator: config_coordinator.clone(),
    };

    let imports_router = imports::router(imports::ImportsState {
        repo: deps.import_record_repo,
    });
    let files_router = files::router(files::FilesState {
        file_index_service: file_index_service.clone(),
        import_pipeline_factory: import_pipeline_factory.clone(),
        recorded_import: recorded_import.clone(),
    });
    let share_router = share::router(share::ShareState {
        file_index_service: file_index_service.clone(),
        import_pipeline_factory: import_pipeline_factory.clone(),
        recorded_import: recorded_import.clone(),
        share_resolver: share_resolver.clone(),
    });
    let community_router = community::router(community::CommunityState {
        file_index_service: file_index_service.clone(),
        community_catalog_factory: Some(deps.community_catalog_factory),
        import_pipeline_factory: import_pipeline_factory.clone(),
        recorded_import: recorded_import.clone(),
        share_resolver,
    });
    let subscriptions_router = subscriptions::router(subscriptions::SubscriptionsState {
        subscription_service: Some(Arc::new(deps.subscription_service)),
        subscription_repo: Some(deps.subscription_repo),
        file_index_service,
        import_pipeline_factory,
        recorded_import,
    });
    let library_router = library::router(library::LibraryDeps {
        library_sync: Some(Arc::new(deps.library_sync)),
        workbench,
        delete_media_service_factory: Some(deps.delete_media_service_factory),
    });
    let settings_router = settings::router(settings::SettingsDeps {
        config_coordinator,
        drive_auth: Some(deps.drive_auth),
        integration_check: Some(deps.integration_check),
    });

    Router::new()
        .merge(imports_router)
        .merge(files_router)
        .merge(share_router)
        .merge(community_router)
        .merge(subscriptions_router)
        .merge(library_router)
        .merge(settings_router)
        .fallback(get(static_handler))
}
