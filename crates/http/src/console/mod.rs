use std::sync::Arc;

use axum::{
    Router,
    extract::{OriginalUri, State},
    response::Response,
    routing::get,
};

use crate::console_assets::{AssetLookup, resolve_asset};
use bigbrother_application::{
    drive_auth::DriveAuthorizationService,
    file_index::index::FileIndexService,
    import::MediaImporterHandle,
    import::recorded_import::RecordedImportService,
    library::delete_media::DeleteMediaService,
    library::library_sync::LibrarySyncController,
    library::media_library::MediaLibraryWorkbenchService,
    ops::emby_webhook::EmbyWebhookService,
    ops::integration_check::IntegrationCheckService,
    ports::{
        CommunityCatalogHandle, DriveRegistryHandle, ImportRecordRepo, MediaLibraryRepo,
        ShareResolverHandle, SubscriptionRepo,
    },
};
use bigbrother_application::{
    import::identify::MediaIdentifyService as IdentifyService,
    playback::resolve_download_url::ResolveDownloadUrlService as MediaDownloadUrlService,
    subscription::manage::ManageSubscriptionsService as SubscriptionService,
};
use bigbrother_config::coordinator::ConfigCoordinator;

pub mod community;
pub mod files;
pub mod imports;
pub mod library;
pub(super) mod response;
pub mod settings;
pub mod share;
pub mod subscriptions;

pub(super) use response::{app_error_to_response, json_response, upstream_app_error_status};

pub type ImportPipelineFactory =
    Arc<dyn Fn() -> (IdentifyService, MediaImporterHandle) + Send + Sync>;
pub type DeleteMediaServiceFactory = Arc<dyn Fn() -> DeleteMediaService + Send + Sync>;
pub type CommunityCatalogFactory = Arc<dyn Fn() -> CommunityCatalogHandle + Send + Sync>;
pub type DriveRegistryFactory = Arc<dyn Fn() -> DriveRegistryHandle + Send + Sync>;

#[derive(Clone, Default)]
pub struct LibraryWorkbenchDeps {
    pub media_library_repo: Option<MediaLibraryRepo>,
    pub drive_registry_factory: Option<DriveRegistryFactory>,
    pub download_url_service: Option<Arc<MediaDownloadUrlService>>,
    pub config_coordinator: Option<Arc<ConfigCoordinator>>,
}

impl LibraryWorkbenchDeps {
    pub fn snapshot(&self) -> Option<(MediaLibraryWorkbenchService, String)> {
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

pub struct ConsoleDeps {
    pub import_record_repo: ImportRecordRepo,
    pub file_index_service: FileIndexService,
    pub import_pipeline_factory: ImportPipelineFactory,
    pub recorded_import: Arc<RecordedImportService>,
    pub subscription_service: SubscriptionService,
    pub subscription_repo: SubscriptionRepo,
    pub delete_media_service_factory: DeleteMediaServiceFactory,
    pub community_catalog_factory: CommunityCatalogFactory,
    pub share_resolver: ShareResolverHandle,
    pub library_sync: LibrarySyncController,
    pub media_library_repo: MediaLibraryRepo,
    pub drive_registry_factory: DriveRegistryFactory,
    pub download_url_service: Arc<MediaDownloadUrlService>,
    pub config_coordinator: ConfigCoordinator,
    pub drive_auth: DriveAuthorizationService,
    pub integration_check: IntegrationCheckService,
    pub emby_webhook: EmbyWebhookService,
    pub asset_lookup: AssetLookup,
}

async fn static_handler(
    State(asset_lookup): State<AssetLookup>,
    OriginalUri(uri): OriginalUri,
) -> Response {
    resolve_asset(uri.path(), |path| asset_lookup(path))
}

pub fn new_router(deps: ConsoleDeps) -> Router {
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
        config_coordinator: config_coordinator.clone(),
        drive_auth: Some(deps.drive_auth),
        integration_check: Some(deps.integration_check),
    });
    let emby_webhook_router = crate::emby_webhook::router(crate::emby_webhook::EmbyWebhookState {
        config_coordinator,
        service: Some(deps.emby_webhook),
    });

    Router::new()
        .merge(imports_router)
        .merge(files_router)
        .merge(share_router)
        .merge(community_router)
        .merge(subscriptions_router)
        .merge(library_router)
        .merge(settings_router)
        .merge(emby_webhook_router)
        .fallback(get(static_handler).with_state(deps.asset_lookup))
}
