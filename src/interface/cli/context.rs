use sea_orm::DatabaseConnection;
use std::{
    sync::{Arc, RwLock as StdRwLock},
    time::Duration,
};
use tokio::sync::OnceCell;

use crate::{
    application::{
        delete_media::DeleteMediaService,
        drive_auth::DriveAuthorizationService,
        import::MediaImporterHandle,
        import_local_store::ImportLocalStore,
        ports::{
            DownloadUrlSource, DriveAuthGateway, DriveAuthSessionHandle,
            LibraryUpdateNotifierHandle, NoopLibraryUpdateNotifier,
        },
        sync_strm::{SyncStrmConfig, SyncStrmService},
    },
    error::AppResult,
    infrastructure::{
        cache::Cache,
        client,
        community::Pan1CommunityCatalog,
        drive_auth::Pan123DriveAuthSession,
        fs::tokio_file_store::TokioFileStore,
        import::gateway::{PanLibraryGateway, TmdbMetadataGateway},
        library_update::EmbyLibraryUpdateNotifier,
        repo::{
            file_index::SeaOrmFileIndexRepository, import_record::SeaOrmImportRecordRepository,
            subscription::SeaOrmSubscriptionRepository,
            telegram_export_state::SeaOrmTelegramExportStateRepository,
        },
        share::{pan115::Pan115ShareService, pan123::Pan123ShareService},
        title_extractor::TitleExtractorService,
    },
    interface::{
        config_coordinator::{ConfigReloadHandler, EditableSection},
        runtime::{
            FileIndexRuntimeService, IdentifyService, ImportService, ParseRuntimeService,
            ShareResolverRuntimeService, SubscriptionService,
        },
    },
};

use super::{
    config::{self, AppConfig, EmbyConfig, LibraryConfig, OpenaiConfig},
    connect_db,
};

#[cfg(test)]
#[derive(Debug, Default, Clone)]
pub(crate) struct TestEndpointOverrides {
    pub pan123_base_url: Option<String>,
    pub tmdb_base_url: Option<String>,
    pub pan115_api_url: Option<String>,
}

#[derive(Clone)]
struct LibrarySnapshot {
    gateway: PanLibraryGateway,
    library: LibraryConfig,
    notifier: LibraryUpdateNotifierHandle,
}

#[derive(Clone)]
pub(crate) struct DynamicLibraryGateway {
    snapshot: Arc<StdRwLock<LibrarySnapshot>>,
}

impl DynamicLibraryGateway {
    pub(crate) fn snapshot(&self) -> PanLibraryGateway {
        self.snapshot
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .gateway
            .clone()
    }
}

#[async_trait::async_trait]
impl DownloadUrlSource for DynamicLibraryGateway {
    async fn get_download_url(&self, file_id: i64) -> AppResult<String> {
        let gateway = self.snapshot();
        gateway.get_download_url(file_id).await
    }
}

#[derive(Clone)]
pub(crate) struct BusinessRuntime {
    pan115: client::pan115::Client,
    pan1: client::pan1::Client,
    tmdb: client::tmdb::Client,
    openai: Arc<StdRwLock<Option<client::openai::Client>>>,
    library_snapshot: Arc<StdRwLock<LibrarySnapshot>>,
    strm_download_url: String,
}

impl BusinessRuntime {
    fn snapshot_library(&self) -> LibrarySnapshot {
        self.library_snapshot
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn write_library_snapshot(&self, update: impl FnOnce(&mut LibrarySnapshot)) {
        let mut guard = self
            .library_snapshot
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        update(&mut guard);
    }

    pub(crate) fn dynamic_library_gateway(&self) -> DynamicLibraryGateway {
        DynamicLibraryGateway {
            snapshot: self.library_snapshot.clone(),
        }
    }

    pub(crate) fn pan123_client(&self) -> client::pan123::Client {
        self.library_snapshot
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .gateway
            .pan123_client()
    }

    pub(crate) fn clear_pan123_dir_cache(&self) {
        self.write_library_snapshot(|snap| {
            snap.gateway = PanLibraryGateway::new(snap.gateway.pan123_client());
        });
    }

    pub(crate) fn pan115_client(&self) -> client::pan115::Client {
        self.pan115.clone()
    }

    pub(crate) fn tmdb_client(&self) -> client::tmdb::Client {
        self.tmdb.clone()
    }

    pub(crate) fn tmdb_snapshot(&self) -> client::tmdb::Client {
        self.tmdb.snapshot()
    }

    pub(crate) fn pan1_snapshot(&self) -> client::pan1::Client {
        self.pan1.snapshot()
    }

    fn openai_snapshot(&self) -> Option<client::openai::Client> {
        self.openai
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub(crate) fn snapshot_identify_service(&self, db: DatabaseConnection) -> IdentifyService {
        let tmdb_gateway =
            TmdbMetadataGateway::new(self.tmdb.snapshot()).with_cache(Cache::new(db.clone()));
        let title_extractor = TitleExtractorService::new(self.openai_snapshot(), db);
        IdentifyService::new(tmdb_gateway, title_extractor)
    }

    pub(crate) fn snapshot_import_service(&self) -> ImportService {
        let snap = self.snapshot_library();
        ImportService::new(
            snap.gateway,
            ImportLocalStore::new(
                TokioFileStore,
                snap.library.remote_path,
                snap.library.local_path,
                self.strm_download_url.clone(),
            ),
            snap.notifier,
        )
    }

    pub(crate) fn snapshot_import_pipeline(
        &self,
        db: DatabaseConnection,
    ) -> (IdentifyService, MediaImporterHandle) {
        (
            self.snapshot_identify_service(db),
            Arc::new(self.snapshot_import_service()),
        )
    }

    pub(crate) fn snapshot_community_catalog(&self) -> Pan1CommunityCatalog {
        Pan1CommunityCatalog::new(self.pan1.snapshot())
    }

    pub(crate) fn snapshot_sync_strm_service(&self) -> SyncStrmService {
        let snap = self.snapshot_library();
        SyncStrmService::new(
            snap.gateway,
            TokioFileStore,
            SyncStrmConfig {
                remote_path: snap.library.remote_path,
                local_path: snap.library.local_path,
                strm_download_url: self.strm_download_url.clone(),
            },
            snap.notifier,
        )
    }

    pub(crate) fn snapshot_delete_media_service(&self) -> DeleteMediaService {
        let snap = self.snapshot_library();
        DeleteMediaService::new(
            snap.gateway,
            ImportLocalStore::new(
                TokioFileStore,
                snap.library.remote_path.clone(),
                snap.library.local_path,
                self.strm_download_url.clone(),
            ),
            snap.library.remote_path,
            snap.notifier,
        )
    }
}

#[async_trait::async_trait]
impl ConfigReloadHandler for BusinessRuntime {
    async fn on_section_updated(
        &self,
        section: EditableSection,
        _previous: &AppConfig,
        current: &AppConfig,
    ) {
        match section {
            EditableSection::Pan123 => {
                let old_client = self.pan123_client();
                if old_client.identity_differs(
                    &current.pan123.username,
                    &current.pan123.auth_server_base_url,
                ) {
                    // Detach old cache handle before swapping gateway so in-flight jobs finish
                    // cleanly without reading/writing the new account's token cache file,
                    // and never trigger automatic external login on credential save.
                    old_client.detach_token_cache().await;
                    let new_client = old_client.clone_fresh_with_credentials(
                        &current.pan123.username,
                        &current.pan123.password,
                        &current.pan123.auth_server_base_url,
                    );
                    let new_gateway = PanLibraryGateway::new(new_client);
                    self.write_library_snapshot(|snap| snap.gateway = new_gateway);
                } else {
                    let new_client = old_client.clone_with_password(&current.pan123.password);
                    self.write_library_snapshot(|snap| {
                        snap.gateway = snap.gateway.clone_with_client(new_client);
                    });
                }
            }
            EditableSection::Pan115 => {
                self.pan115.set_request_interval(Duration::from_millis(
                    current.pan115.get_request_interval_ms(),
                ));
            }
            EditableSection::Pan1 => {
                self.pan1.update(
                    &current.pan1.base_url,
                    &current.pan1.cookie,
                    &current.pan1.reply_message,
                );
            }
            EditableSection::Tmdb => {
                self.tmdb.update_api_key(&current.tmdb.api_key);
            }
            EditableSection::Openai => {
                let next = build_openai_client(&current.openai);
                let mut guard = self
                    .openai
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *guard = next;
            }
            EditableSection::Emby => {
                let next = build_library_update_notifier(&current.emby);
                self.write_library_snapshot(|snap| snap.notifier = next);
            }
            EditableSection::Library => {
                self.write_library_snapshot(|snap| snap.library = current.library.clone());
            }
            // Telegram runtime hot-reload is handled by TelegramRuntimeHandle registered on ConfigCoordinator.
            EditableSection::Telegram
            | EditableSection::MediaServer
            | EditableSection::EmbyProxy => {}
        }
    }
}

pub(super) struct CliContext {
    config: config::Manager,
    db: OnceCell<DatabaseConnection>,
    business_runtime: BusinessRuntime,
    share_pan123: client::pan123::Client,
}

impl CliContext {
    pub(super) fn new(data_dir: &str) -> AppResult<Self> {
        let config = config::Manager::try_from(data_dir.trim())?;
        let pan115 = client::pan115::Client::with_request_interval(Duration::from_millis(
            config.get_pan115_config().get_request_interval_ms(),
        ));
        let pan123_config = config.get_pan123_config();
        let cache_dir = format!("{}/pan123", config.get_cache_dir());
        let pan123 = client::pan123::Client::new(
            &pan123_config.username,
            &pan123_config.password,
            &pan123_config.auth_server_base_url,
            &cache_dir,
        );
        let share_pan123 =
            client::pan123::Client::new("", "", &pan123_config.auth_server_base_url, "");
        let tmdb = client::tmdb::Client::new(&config.get_tmdb_config().api_key);
        Ok(Self::from_clients(
            config,
            pan115,
            pan123,
            share_pan123,
            tmdb,
        ))
    }

    #[cfg(test)]
    pub(super) fn new_with_test_endpoints(
        data_dir: &str,
        overrides: TestEndpointOverrides,
    ) -> AppResult<Self> {
        let config = config::Manager::try_from(data_dir.trim())?;
        let interval = Duration::from_millis(config.get_pan115_config().get_request_interval_ms());
        let pan115 = match overrides.pan115_api_url.as_deref() {
            Some(url) => client::pan115::Client::new_for_test_with_interval(url, interval),
            None => client::pan115::Client::with_request_interval(interval),
        };
        let pan123_config = config.get_pan123_config();
        let cache_dir = format!("{}/pan123", config.get_cache_dir());
        let (pan123, share_pan123) = match overrides.pan123_base_url.as_deref() {
            Some(base_url) => (
                client::pan123::Client::with_open_api_base(
                    &pan123_config.username,
                    &pan123_config.password,
                    &pan123_config.auth_server_base_url,
                    &cache_dir,
                    base_url,
                ),
                client::pan123::Client::with_open_api_base(
                    "",
                    "",
                    &pan123_config.auth_server_base_url,
                    "",
                    base_url,
                ),
            ),
            None => (
                client::pan123::Client::new(
                    &pan123_config.username,
                    &pan123_config.password,
                    &pan123_config.auth_server_base_url,
                    &cache_dir,
                ),
                client::pan123::Client::new("", "", &pan123_config.auth_server_base_url, ""),
            ),
        };
        let tmdb = match overrides.tmdb_base_url.as_deref() {
            Some(base_url) => {
                client::tmdb::Client::with_host(&config.get_tmdb_config().api_key, base_url)
            }
            None => client::tmdb::Client::new(&config.get_tmdb_config().api_key),
        };
        Ok(Self::from_clients(
            config,
            pan115,
            pan123,
            share_pan123,
            tmdb,
        ))
    }

    fn from_clients(
        config: config::Manager,
        pan115: client::pan115::Client,
        pan123: client::pan123::Client,
        share_pan123: client::pan123::Client,
        tmdb: client::tmdb::Client,
    ) -> Self {
        let pan1_config = config.get_pan1_config();
        let pan1 = client::pan1::Client::new(
            &pan1_config.base_url,
            &pan1_config.cookie,
            &pan1_config.reply_message,
        );
        let openai = Arc::new(StdRwLock::new(build_openai_client(
            config.get_openai_config(),
        )));
        let library_snapshot = Arc::new(StdRwLock::new(LibrarySnapshot {
            gateway: PanLibraryGateway::new(pan123),
            library: config.get_library_config().clone(),
            notifier: build_library_update_notifier(config.get_emby_config()),
        }));
        let strm_download_url = config.get_media_server_config().get_strm_download_url();
        let business_runtime = BusinessRuntime {
            pan115,
            pan1,
            tmdb,
            openai,
            library_snapshot,
            strm_download_url,
        };

        Self {
            config,
            db: OnceCell::new(),
            business_runtime,
            share_pan123,
        }
    }

    pub(super) fn config(&self) -> &config::Manager {
        &self.config
    }

    pub(super) fn business_runtime(&self) -> BusinessRuntime {
        self.business_runtime.clone()
    }

    pub(super) fn drive_auth_service(&self) -> DriveAuthorizationService {
        DriveAuthorizationService::new(Arc::new(RuntimeDriveAuthGateway::new(
            self.business_runtime.clone(),
        )))
    }

    pub(super) async fn db(&self) -> AppResult<&DatabaseConnection> {
        self.db
            .get_or_try_init(|| async { connect_db(&self.config.get_db_dir()).await })
            .await
    }

    pub(super) fn pan115(&self) -> client::pan115::Client {
        self.business_runtime.pan115_client()
    }

    pub(super) fn tmdb(&self) -> client::tmdb::Client {
        self.business_runtime.tmdb_client()
    }

    pub(super) fn share_resolver(&self) -> ShareResolverRuntimeService {
        ShareResolverRuntimeService::new(
            Pan123ShareService::new(self.share_pan123.clone()),
            Pan115ShareService::new(self.pan115()),
        )
    }

    pub(super) async fn import_service(&self) -> AppResult<ImportService> {
        Ok(self.business_runtime.snapshot_import_service())
    }

    fn tmdb_metadata_gateway(&self, db: DatabaseConnection) -> TmdbMetadataGateway {
        TmdbMetadataGateway::new(self.tmdb()).with_cache(Cache::new(db))
    }

    pub(super) async fn identify_service(&self) -> AppResult<IdentifyService> {
        let db = self.db().await?.clone();
        Ok(self.business_runtime.snapshot_identify_service(db))
    }

    pub(super) async fn parse_service(&self) -> AppResult<ParseRuntimeService> {
        let db = self.db().await?.clone();
        let title_extractor =
            TitleExtractorService::new(self.business_runtime.openai_snapshot(), db.clone());

        Ok(ParseRuntimeService::new(
            self.tmdb_metadata_gateway(db),
            title_extractor,
        ))
    }

    pub(super) async fn file_index_service(&self) -> AppResult<FileIndexRuntimeService> {
        let db = self.db().await?.clone();
        Ok(FileIndexRuntimeService::new(
            SeaOrmFileIndexRepository::new(db),
        ))
    }

    pub(super) async fn subscription_repo(&self) -> AppResult<SeaOrmSubscriptionRepository> {
        let db = self.db().await?.clone();
        Ok(SeaOrmSubscriptionRepository::new(db))
    }

    pub(super) async fn subscription_service(
        &self,
    ) -> AppResult<(SubscriptionService, SeaOrmSubscriptionRepository)> {
        let db = self.db().await?.clone();
        let repo = SeaOrmSubscriptionRepository::new(db.clone());
        let service = SubscriptionService::new(repo.clone(), self.tmdb_metadata_gateway(db));
        Ok((service, repo))
    }

    pub(super) async fn telegram_export_index_services(
        &self,
    ) -> AppResult<(
        ShareResolverRuntimeService,
        SeaOrmFileIndexRepository,
        SeaOrmTelegramExportStateRepository,
    )> {
        let db = self.db().await?.clone();
        Ok((
            self.share_resolver(),
            SeaOrmFileIndexRepository::new(db.clone()),
            SeaOrmTelegramExportStateRepository::new(db),
        ))
    }

    pub(super) async fn import_record_repository(&self) -> AppResult<SeaOrmImportRecordRepository> {
        let db = self.db().await?.clone();
        Ok(SeaOrmImportRecordRepository::new(db))
    }
}

#[derive(Clone)]
struct RuntimeDriveAuthGateway {
    runtime: BusinessRuntime,
}

impl RuntimeDriveAuthGateway {
    fn new(runtime: BusinessRuntime) -> Self {
        Self { runtime }
    }
}

impl DriveAuthGateway for RuntimeDriveAuthGateway {
    fn snapshot_session(&self) -> DriveAuthSessionHandle {
        let client = self.runtime.pan123_client();
        let runtime = self.runtime.clone();
        Arc::new(Pan123DriveAuthSession::new(
            client,
            Arc::new(move || runtime.clear_pan123_dir_cache()),
        ))
    }
}

fn build_openai_client(openai_config: &OpenaiConfig) -> Option<client::openai::Client> {
    if openai_config.is_configured() {
        Some(client::openai::Client::new(
            &openai_config.api_key,
            &openai_config.base_url,
            &openai_config.model,
        ))
    } else {
        None
    }
}

fn build_library_update_notifier(emby: &EmbyConfig) -> LibraryUpdateNotifierHandle {
    if !emby.is_enabled() {
        return Arc::new(NoopLibraryUpdateNotifier);
    }

    let (Some(server_url), Some(api_key)) = (emby.get_server_url(), emby.get_api_key()) else {
        tracing::warn!(
            "emby.enable is true but server_url or api_key is missing; library update notify disabled"
        );
        return Arc::new(NoopLibraryUpdateNotifier);
    };

    Arc::new(EmbyLibraryUpdateNotifier::new(
        server_url,
        api_key.to_owned(),
        emby.get_local_prefix().to_owned(),
        emby.get_emby_prefix().to_owned(),
    ))
}
