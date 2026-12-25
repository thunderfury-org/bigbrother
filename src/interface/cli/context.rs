use sea_orm::DatabaseConnection;
use std::{
    collections::HashMap,
    str::FromStr,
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
        library_locks::LibraryLockCoordinator,
        ports::{
            DownloadUrlRequest, DownloadUrlSource, DriveAuthGateway, DriveAuthSessionHandle,
            DriveRegistry, DriveRegistryHandle, LibraryGateway, LibraryGatewayHandle,
            LibraryUpdateNotifierHandle, MediaLibraryRepo, NoopLibraryUpdateNotifier,
            RegisteredDrive,
        },
        sync_strm::{SyncStrmConfig, SyncStrmService},
    },
    infrastructure::{
        cache::Cache,
        community::Pan1CommunityCatalog,
        drive_auth::{Pan115DriveAuthSession, Pan123DriveAuthSession, QuarkDriveAuthSession},
        fs::tokio_file_store::TokioFileStore,
        import::{
            gateway::{PanLibraryGateway, TmdbMetadataGateway},
            pan115_gateway::Pan115LibraryGateway,
            quark_gateway::QuarkLibraryGateway,
        },
        library_update::EmbyLibraryUpdateNotifier,
        repo::{
            file_index::SeaOrmFileIndexRepository, import_record::SeaOrmImportRecordRepository,
            media_library::SeaOrmMediaLibraryRepository,
            subscription::SeaOrmSubscriptionRepository,
            telegram_export_state::SeaOrmTelegramExportStateRepository,
        },
        share::{pan115::Pan115ShareService, pan123::Pan123ShareService, quark::QuarkShareService},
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
use bigbrother_clients::{
    self as client,
    pan115_drive::Pan115DriveClient,
    quark::{QuarkBaseUrls, QuarkDriveClient, QuarkShareClient},
};
use bigbrother_domain::{
    drive::DriveProviderKind,
    error::{AppError, AppResult},
    import::LibraryFile,
    share::FileHash,
};

use super::{
    config::{
        self, AppConfig, DEFAULT_OPENLIST_AUTH_SERVER_BASE_URL, DriveConfig, DriveProviderSettings,
        EmbyConfig, LlmConfig, Pan115DriveConfig, Pan123DriveConfig, QuarkDriveConfig,
    },
    connect_db,
};

#[cfg(test)]
#[derive(Debug, Default, Clone)]
pub(crate) struct TestEndpointOverrides {
    pub pan123_base_url: Option<String>,
    pub tmdb_base_url: Option<String>,
    pub pan115_api_url: Option<String>,
    pub pan115_drive_base_url: Option<String>,
    pub quark_web_api_base: Option<String>,
    pub quark_tv_api_base: Option<String>,
    pub quark_tv_auth_server_base: Option<String>,
}

#[derive(Clone)]
struct DriveRuntimeEntry {
    config: DriveConfig,
    pan123_gateway: Option<PanLibraryGateway>,
    pan115_gateway: Option<Pan115LibraryGateway>,
    quark_gateway: Option<QuarkLibraryGateway>,
}

#[derive(Clone)]
struct UnimplementedLibraryGateway {
    message: String,
}

#[async_trait::async_trait]
impl LibraryGateway for UnimplementedLibraryGateway {
    async fn list_library_files(&self, _dir_id: &str) -> AppResult<Vec<LibraryFile>> {
        Err(AppError::InvalidParameter(self.message.clone()))
    }

    async fn get_library_dir_id_by_path(&self, _path: &str) -> AppResult<Option<String>> {
        Err(AppError::InvalidParameter(self.message.clone()))
    }

    async fn ensure_dir(&self, _path: &str) -> AppResult<String> {
        Err(AppError::InvalidParameter(self.message.clone()))
    }

    async fn trash_library_files(&self, _file_ids: &[String]) -> AppResult<()> {
        Err(AppError::InvalidParameter(self.message.clone()))
    }

    async fn upload(
        &self,
        _parent_dir_id: &str,
        _file_name: &str,
        _hash: &FileHash,
        _size: u64,
    ) -> AppResult<Option<String>> {
        Err(AppError::InvalidParameter(self.message.clone()))
    }

    async fn download_library_file(&self, _file_id: &str, _local_path: &str) -> AppResult<()> {
        Err(AppError::InvalidParameter(self.message.clone()))
    }
}

#[derive(Clone)]
struct LibrarySnapshot {
    drives_by_id: HashMap<String, DriveRuntimeEntry>,
    ordered_enabled_ids: Vec<String>,
    local_path: String,
    notifier: LibraryUpdateNotifierHandle,
    cache_dir_root: String,
    pan123_base_url_override: Option<String>,
    pan115_drive_base_url_override: Option<String>,
    quark_web_api_base_override: Option<String>,
    quark_tv_api_base_override: Option<String>,
    quark_tv_auth_server_base_override: Option<String>,
    pan115_request_interval: Duration,
}

impl LibrarySnapshot {
    fn to_registered_drive(&self, entry: &DriveRuntimeEntry) -> RegisteredDrive {
        let gateway: LibraryGatewayHandle = match (
            &entry.pan123_gateway,
            &entry.pan115_gateway,
            &entry.quark_gateway,
        ) {
            (Some(gw), _, _) => Arc::new(gw.clone()),
            (_, Some(gw), _) => Arc::new(gw.clone()),
            (_, _, Some(gw)) => Arc::new(gw.clone()),
            (None, None, None) => Arc::new(UnimplementedLibraryGateway {
                message: format!(
                    "drive '{}' provider '{}' adapter not implemented yet",
                    entry.config.id, entry.config.provider
                ),
            }),
        };
        RegisteredDrive {
            drive_id: entry.config.id.clone(),
            name: entry.config.name.clone(),
            provider: entry.config.provider,
            priority: entry.config.priority,
            remote_path: entry.config.normalized_remote_path(),
            capabilities: entry.config.provider.capabilities(),
            gateway,
        }
    }

    fn to_drive_registry(&self) -> DriveRegistryHandle {
        let drives_by_id = self
            .drives_by_id
            .values()
            .map(|entry| (entry.config.id.clone(), self.to_registered_drive(entry)))
            .collect();
        Arc::new(SnapshotDriveRegistry {
            drives_by_id,
            ordered_enabled_ids: self.ordered_enabled_ids.clone(),
        })
    }

    fn primary_active_pan123_remote_path(&self) -> String {
        self.ordered_enabled_ids
            .iter()
            .filter_map(|id| self.drives_by_id.get(id))
            .find(|entry| {
                entry.config.provider == DriveProviderKind::Pan123 && entry.pan123_gateway.is_some()
            })
            .map(|entry| entry.config.normalized_remote_path())
            .unwrap_or_default()
    }
}

#[derive(Clone)]
pub(crate) struct DynamicLibraryGateway {
    snapshot: Arc<StdRwLock<LibrarySnapshot>>,
}

impl DynamicLibraryGateway {
    fn read_snapshot(&self) -> LibrarySnapshot {
        self.snapshot
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl DriveRegistry for DynamicLibraryGateway {
    fn list_enabled_drives(&self) -> Vec<RegisteredDrive> {
        let snap = self.read_snapshot();
        snap.ordered_enabled_ids
            .iter()
            .filter_map(|id| snap.drives_by_id.get(id))
            .map(|entry| snap.to_registered_drive(entry))
            .collect()
    }

    fn get_drive(&self, drive_id: &str) -> Option<RegisteredDrive> {
        let snap = self.read_snapshot();
        snap.drives_by_id
            .get(drive_id)
            .map(|entry| snap.to_registered_drive(entry))
    }
}

#[async_trait::async_trait]
impl DownloadUrlSource for DynamicLibraryGateway {
    fn scopes_download_url_by_user_agent(&self, drive_id: &str) -> bool {
        let snap = self.read_snapshot();
        snap.drives_by_id
            .get(drive_id)
            .map(|entry| {
                entry
                    .config
                    .provider
                    .capabilities()
                    .download_url_requires_user_agent
            })
            .unwrap_or(true)
    }

    async fn get_download_url(&self, request: &DownloadUrlRequest) -> AppResult<String> {
        enum DownloadGateway {
            Pan123(PanLibraryGateway),
            Pan115(Pan115LibraryGateway),
            Quark(QuarkLibraryGateway),
        }

        let gateway = {
            let snap = self.read_snapshot();
            let entry = snap.drives_by_id.get(&request.drive_id).ok_or_else(|| {
                AppError::NotFound(format!("drive '{}' not found", request.drive_id))
            })?;
            if !entry.config.enabled {
                return Err(AppError::InvalidParameter(format!(
                    "drive '{}' is disabled",
                    request.drive_id
                )));
            }
            if let Some(gw) = &entry.pan123_gateway {
                DownloadGateway::Pan123(gw.clone())
            } else if let Some(gw) = &entry.pan115_gateway {
                DownloadGateway::Pan115(gw.clone())
            } else if let Some(gw) = &entry.quark_gateway {
                DownloadGateway::Quark(gw.clone())
            } else {
                return Err(AppError::InvalidParameter(format!(
                    "drive '{}' provider '{}' does not support download url resolution yet",
                    entry.config.id, entry.config.provider
                )));
            }
        };
        match gateway {
            DownloadGateway::Pan123(gw) => gw.get_download_url(request).await,
            DownloadGateway::Pan115(gw) => gw.get_download_url(request).await,
            DownloadGateway::Quark(gw) => gw.get_download_url(request).await,
        }
    }
}

struct SnapshotDriveRegistry {
    drives_by_id: HashMap<String, RegisteredDrive>,
    ordered_enabled_ids: Vec<String>,
}

impl DriveRegistry for SnapshotDriveRegistry {
    fn list_enabled_drives(&self) -> Vec<RegisteredDrive> {
        self.ordered_enabled_ids
            .iter()
            .filter_map(|id| self.drives_by_id.get(id))
            .cloned()
            .collect()
    }

    fn get_drive(&self, drive_id: &str) -> Option<RegisteredDrive> {
        self.drives_by_id.get(drive_id).cloned()
    }
}

#[derive(Clone)]
pub(crate) struct BusinessRuntime {
    pan115: client::pan115::Client,
    pan1: client::pan1::Client,
    tmdb: client::tmdb::Client,
    llm: Arc<StdRwLock<Option<client::openai::Client>>>,
    library_snapshot: Arc<StdRwLock<LibrarySnapshot>>,
    lock_coordinator: LibraryLockCoordinator,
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

    pub(crate) fn drive_registry(&self) -> DriveRegistryHandle {
        Arc::new(self.dynamic_library_gateway())
    }

    pub(crate) fn snapshot_drive_registry(&self) -> DriveRegistryHandle {
        self.snapshot_library().to_drive_registry()
    }

    pub(crate) fn clear_drive_dir_cache(&self, drive_id: &str) {
        self.write_library_snapshot(|snap| {
            if let Some(entry) = snap.drives_by_id.get_mut(drive_id) {
                if let Some(gw) = &entry.pan123_gateway {
                    entry.pan123_gateway = Some(PanLibraryGateway::new(gw.pan123_client()));
                }
                if let Some(gw) = &entry.pan115_gateway {
                    entry.pan115_gateway = Some(Pan115LibraryGateway::new(gw.pan115_client()));
                }
                if let Some(gw) = &entry.quark_gateway {
                    entry.quark_gateway = Some(QuarkLibraryGateway::new(gw.quark_client()));
                }
            }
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

    fn llm_snapshot(&self) -> Option<client::openai::Client> {
        self.llm
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub(crate) fn snapshot_identify_service(&self, db: DatabaseConnection) -> IdentifyService {
        let tmdb_gateway =
            TmdbMetadataGateway::new(self.tmdb.snapshot()).with_cache(Cache::new(db.clone()));
        let title_extractor = TitleExtractorService::new(self.llm_snapshot(), db);
        IdentifyService::new(tmdb_gateway, title_extractor)
    }

    pub(crate) fn snapshot_import_service(&self, db: DatabaseConnection) -> ImportService {
        let snap = self.snapshot_library();
        let fallback_remote_path = snap.primary_active_pan123_remote_path();
        let drive_registry = snap.to_drive_registry();
        let media_library: MediaLibraryRepo = Arc::new(SeaOrmMediaLibraryRepository::new(db));
        ImportService::new(
            drive_registry,
            media_library,
            self.lock_coordinator.clone(),
            ImportLocalStore::new(
                TokioFileStore,
                fallback_remote_path,
                snap.local_path,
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
            self.snapshot_identify_service(db.clone()),
            Arc::new(self.snapshot_import_service(db)),
        )
    }

    pub(crate) fn snapshot_community_catalog(&self) -> Pan1CommunityCatalog {
        Pan1CommunityCatalog::new(self.pan1.snapshot())
    }

    pub(crate) fn snapshot_sync_strm_service(
        &self,
        media_library: MediaLibraryRepo,
    ) -> SyncStrmService {
        let snap = self.snapshot_library();
        let drive_registry = snap.to_drive_registry();
        SyncStrmService::new(
            drive_registry,
            media_library,
            self.lock_coordinator.clone(),
            Arc::new(TokioFileStore),
            snap.notifier,
            SyncStrmConfig {
                local_path: snap.local_path,
                strm_download_url: self.strm_download_url.clone(),
            },
        )
    }

    pub(crate) fn snapshot_delete_media_service(
        &self,
        db: DatabaseConnection,
    ) -> DeleteMediaService {
        let snap = self.snapshot_library();
        let drive_registry = snap.to_drive_registry();
        DeleteMediaService::new(
            Arc::new(SeaOrmMediaLibraryRepository::new(db)),
            drive_registry,
            self.lock_coordinator.clone(),
            Arc::new(TokioFileStore),
            snap.local_path,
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
            EditableSection::Drives => {
                // Collect clients whose identity/provider changed or whose drive was removed
                // so we can detach their token caches BEFORE swapping in any new clients.
                let mut pan123_to_detach = Vec::new();
                let mut pan115_to_detach_tokens = Vec::new();
                let mut pan115_to_detach_all = Vec::new();
                let mut quark_to_detach_tv = Vec::new();
                let mut quark_to_detach_all = Vec::new();
                let current_by_id: HashMap<&str, &DriveConfig> = current
                    .drives
                    .iter()
                    .map(|drive| (drive.id.as_str(), drive))
                    .collect();

                {
                    let snap = self.snapshot_library();
                    for (drive_id, entry) in &snap.drives_by_id {
                        if let Some(old_gw) = &entry.pan123_gateway {
                            let old_client = old_gw.pan123_client();
                            match current_by_id.get(drive_id.as_str()).copied() {
                                None => pan123_to_detach.push(old_client),
                                Some(next_drive) => match next_drive.pan123() {
                                    None => pan123_to_detach.push(old_client),
                                    Some(next_pan123)
                                        if old_client.identity_differs(
                                            &next_pan123.username,
                                            &next_pan123.auth_server_base_url,
                                        ) =>
                                    {
                                        pan123_to_detach.push(old_client);
                                    }
                                    Some(_) => {}
                                },
                            }
                        }
                        if let Some(old_gw) = &entry.pan115_gateway {
                            let old_client = old_gw.pan115_client();
                            match current_by_id.get(drive_id.as_str()).copied() {
                                None => pan115_to_detach_all.push(old_client),
                                Some(next_drive) => match next_drive.pan115() {
                                    None => pan115_to_detach_all.push(old_client),
                                    Some(next_pan115)
                                        if old_client.identity_differs(
                                            &next_pan115.client_id,
                                            &next_pan115.refresh_token,
                                        ) =>
                                    {
                                        pan115_to_detach_tokens.push(old_client);
                                    }
                                    Some(_) => {}
                                },
                            }
                        }
                        if let Some(old_gw) = &entry.quark_gateway {
                            let old_client = old_gw.quark_client();
                            match current_by_id.get(drive_id.as_str()).copied() {
                                None => quark_to_detach_all.push(old_client),
                                Some(next_drive) => match next_drive.quark() {
                                    None => quark_to_detach_all.push(old_client),
                                    Some(next_quark) => {
                                        let effective_tv_auth = snap
                                            .quark_tv_auth_server_base_override
                                            .as_deref()
                                            .unwrap_or(&next_quark.tv_auth_server_base_url);
                                        if old_client.tv_identity_differs(
                                            &next_quark.refresh_token,
                                            &next_quark.device_id,
                                            effective_tv_auth,
                                        ) {
                                            quark_to_detach_tv.push(old_client);
                                        }
                                    }
                                },
                            }
                        }
                    }
                }

                for old_client in pan123_to_detach {
                    old_client.detach_token_cache().await;
                }
                for old_client in pan115_to_detach_tokens {
                    old_client.detach_token_cache().await;
                }
                for old_client in pan115_to_detach_all {
                    old_client.detach_drive_caches().await;
                }
                for old_client in quark_to_detach_tv {
                    old_client.detach_tv_token_cache().await;
                }
                for old_client in quark_to_detach_all {
                    old_client.detach_drive_caches().await;
                }

                self.write_library_snapshot(|snap| {
                    let mut next_entries = HashMap::with_capacity(current.drives.len());
                    for drive in &current.drives {
                        let (pan123_gateway, pan115_gateway, quark_gateway) = match &drive.settings
                        {
                            DriveProviderSettings::Pan123(cfg) => {
                                let gw = match snap
                                    .drives_by_id
                                    .get(&drive.id)
                                    .and_then(|old| old.pan123_gateway.as_ref())
                                {
                                    Some(old_gw)
                                        if !old_gw.pan123_client().identity_differs(
                                            &cfg.username,
                                            &cfg.auth_server_base_url,
                                        ) =>
                                    {
                                        let new_client = old_gw
                                            .pan123_client()
                                            .clone_with_password(&cfg.password);
                                        old_gw.clone_with_client(new_client)
                                    }
                                    Some(old_gw) => {
                                        let new_client =
                                            old_gw.pan123_client().clone_fresh_with_credentials(
                                                &cfg.username,
                                                &cfg.password,
                                                &cfg.auth_server_base_url,
                                            );
                                        PanLibraryGateway::new(new_client)
                                    }
                                    None => PanLibraryGateway::new(build_pan123_client(
                                        &drive.id,
                                        cfg,
                                        &snap.cache_dir_root,
                                        snap.pan123_base_url_override.as_deref(),
                                    )),
                                };
                                (Some(gw), None, None)
                            }
                            DriveProviderSettings::Pan115(cfg) => {
                                let gw = match snap
                                    .drives_by_id
                                    .get(&drive.id)
                                    .and_then(|old| old.pan115_gateway.as_ref())
                                {
                                    Some(old_gw)
                                        if !old_gw.pan115_client().identity_differs(
                                            &cfg.client_id,
                                            &cfg.refresh_token,
                                        ) =>
                                    {
                                        let new_client = old_gw
                                            .pan115_client()
                                            .clone_with_cookie(&cfg.cookie)
                                            .with_web_request_interval(
                                                snap.pan115_request_interval,
                                            );
                                        old_gw.clone_with_client(new_client)
                                    }
                                    Some(old_gw) => {
                                        let new_client = old_gw
                                            .pan115_client()
                                            .clone_fresh_with_credentials(
                                                &cfg.client_id,
                                                &cfg.refresh_token,
                                                &cfg.cookie,
                                            )
                                            .with_web_request_interval(
                                                snap.pan115_request_interval,
                                            );
                                        Pan115LibraryGateway::new(new_client)
                                    }
                                    None => Pan115LibraryGateway::new(build_pan115_client(
                                        &drive.id,
                                        cfg,
                                        &snap.cache_dir_root,
                                        snap.pan115_drive_base_url_override.as_deref(),
                                        snap.pan115_request_interval,
                                    )),
                                };
                                (None, Some(gw), None)
                            }
                            DriveProviderSettings::Quark(cfg) => {
                                let effective_tv_auth = snap
                                    .quark_tv_auth_server_base_override
                                    .as_deref()
                                    .unwrap_or(&cfg.tv_auth_server_base_url);
                                let gw = match snap
                                    .drives_by_id
                                    .get(&drive.id)
                                    .and_then(|old| old.quark_gateway.as_ref())
                                {
                                    Some(old_gw)
                                        if !old_gw.quark_client().tv_identity_differs(
                                            &cfg.refresh_token,
                                            &cfg.device_id,
                                            effective_tv_auth,
                                        ) =>
                                    {
                                        let new_client =
                                            old_gw.quark_client().clone_with_cookie(&cfg.cookie);
                                        old_gw.clone_with_client(new_client)
                                    }
                                    _ => QuarkLibraryGateway::new(build_quark_client(
                                        &drive.id,
                                        cfg,
                                        &snap.cache_dir_root,
                                        snap.quark_web_api_base_override.as_deref(),
                                        snap.quark_tv_api_base_override.as_deref(),
                                        snap.quark_tv_auth_server_base_override.as_deref(),
                                    )),
                                };
                                (None, None, Some(gw))
                            }
                        };
                        next_entries.insert(
                            drive.id.clone(),
                            DriveRuntimeEntry {
                                config: drive.clone(),
                                pan123_gateway,
                                pan115_gateway,
                                quark_gateway,
                            },
                        );
                    }
                    snap.drives_by_id = next_entries;
                    snap.ordered_enabled_ids = current
                        .sorted_enabled_drives()
                        .into_iter()
                        .map(|d| d.id.clone())
                        .collect();
                });
            }
            EditableSection::SourcesParsers => {
                let interval =
                    Duration::from_millis(current.sources.parsers.pan115.get_request_interval_ms());
                self.pan115.set_request_interval(interval);
                self.write_library_snapshot(|snap| {
                    snap.pan115_request_interval = interval;
                    for entry in snap.drives_by_id.values_mut() {
                        if let Some(gw) = &entry.pan115_gateway {
                            let new_client =
                                gw.pan115_client().clone_with_web_request_interval(interval);
                            entry.pan115_gateway = Some(gw.clone_with_client(new_client));
                        }
                    }
                });
            }
            // ADR-0010 interim boundary: `BusinessRuntime` currently holds one live `pan1` client
            // fed by `active_pan1_site()`; multi-site runtime dispatch stays scoped to follow-up work.
            EditableSection::SourcesSites => {
                if let Some(site) = current.active_pan1_site() {
                    self.pan1
                        .update(&site.base_url, &site.cookie, &site.reply_message);
                } else {
                    self.pan1.update("", "", "");
                }
            }
            EditableSection::Metadata => {
                self.tmdb.update_api_key(&current.metadata.tmdb.api_key);
                let next = build_llm_client(&current.metadata.llm);
                let mut guard = self
                    .llm
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *guard = next;
            }
            EditableSection::MediaEmby => {
                let next = build_library_update_notifier(&current.media.emby);
                self.write_library_snapshot(|snap| snap.notifier = next);
            }
            EditableSection::MediaLocal => {
                self.write_library_snapshot(|snap| {
                    snap.local_path = current.media.local_path.clone()
                });
            }
            // Telegram inbound, notifications delivery, media server & emby proxy are handled by their dedicated reload handlers / restart checks.
            EditableSection::SourcesTelegram
            | EditableSection::Notifications
            | EditableSection::MediaServer => {}
        }
    }
}

pub(super) struct CliContext {
    config: config::Manager,
    db: OnceCell<DatabaseConnection>,
    business_runtime: BusinessRuntime,
    share_pan123: client::pan123::Client,
    share_quark: QuarkShareClient,
}

impl CliContext {
    pub(super) fn new(data_dir: &str) -> AppResult<Self> {
        let config = config::Manager::from_str(data_dir.trim())?;
        let interval =
            Duration::from_millis(config.get_pan115_parser_config().get_request_interval_ms());
        let pan115 = client::pan115::Client::with_request_interval(interval);
        let cache_dir_root = config.get_cache_dir();
        let drives_by_id = build_drive_entries(
            config.get_drives(),
            &cache_dir_root,
            None,
            None,
            None,
            None,
            None,
            interval,
        );
        let share_auth_base = first_pan123_auth_base(config.get_drives());
        let share_pan123 = client::pan123::Client::new("", "", share_auth_base, "");
        let share_quark = QuarkShareClient::default();
        let tmdb = client::tmdb::Client::new(&config.get_tmdb_config().api_key);
        Ok(Self::from_clients(
            config,
            pan115,
            drives_by_id,
            cache_dir_root,
            None,
            None,
            None,
            None,
            None,
            interval,
            share_pan123,
            share_quark,
            tmdb,
        ))
    }

    #[cfg(test)]
    pub(super) fn new_with_test_endpoints(
        data_dir: &str,
        overrides: TestEndpointOverrides,
    ) -> AppResult<Self> {
        let config = config::Manager::from_str(data_dir.trim())?;
        let interval =
            Duration::from_millis(config.get_pan115_parser_config().get_request_interval_ms());
        let pan115 = match overrides.pan115_api_url.as_deref() {
            Some(url) => client::pan115::Client::new_for_test_with_interval(url, interval),
            None => client::pan115::Client::with_request_interval(interval),
        };
        let cache_dir_root = config.get_cache_dir();
        let drives_by_id = build_drive_entries(
            config.get_drives(),
            &cache_dir_root,
            overrides.pan123_base_url.as_deref(),
            overrides.pan115_drive_base_url.as_deref(),
            overrides.quark_web_api_base.as_deref(),
            overrides.quark_tv_api_base.as_deref(),
            overrides.quark_tv_auth_server_base.as_deref(),
            interval,
        );
        let share_auth_base = first_pan123_auth_base(config.get_drives());
        let share_pan123 = match overrides.pan123_base_url.as_deref() {
            Some(base_url) => {
                client::pan123::Client::with_open_api_base("", "", share_auth_base, "", base_url)
            }
            None => client::pan123::Client::new("", "", share_auth_base, ""),
        };
        let share_quark = match overrides.quark_web_api_base.as_deref() {
            Some(base_url) => QuarkShareClient::new(base_url),
            None => QuarkShareClient::default(),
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
            drives_by_id,
            cache_dir_root,
            overrides.pan123_base_url,
            overrides.pan115_drive_base_url,
            overrides.quark_web_api_base,
            overrides.quark_tv_api_base,
            overrides.quark_tv_auth_server_base,
            interval,
            share_pan123,
            share_quark,
            tmdb,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn from_clients(
        config: config::Manager,
        pan115: client::pan115::Client,
        drives_by_id: HashMap<String, DriveRuntimeEntry>,
        cache_dir_root: String,
        pan123_base_url_override: Option<String>,
        pan115_drive_base_url_override: Option<String>,
        quark_web_api_base_override: Option<String>,
        quark_tv_api_base_override: Option<String>,
        quark_tv_auth_server_base_override: Option<String>,
        pan115_request_interval: Duration,
        share_pan123: client::pan123::Client,
        share_quark: QuarkShareClient,
        tmdb: client::tmdb::Client,
    ) -> Self {
        // ADR-0010 interim boundary: seed single runtime `pan1` client from `active_pan1_site()`.
        let pan1 = if let Some(pan1_config) = config.app_config().active_pan1_site() {
            client::pan1::Client::new(
                &pan1_config.base_url,
                &pan1_config.cookie,
                &pan1_config.reply_message,
            )
        } else {
            client::pan1::Client::new("", "", "")
        };
        let llm = Arc::new(StdRwLock::new(build_llm_client(config.get_llm_config())));
        let ordered_enabled_ids = config
            .app_config()
            .sorted_enabled_drives()
            .into_iter()
            .map(|d| d.id.clone())
            .collect();
        let library_snapshot = Arc::new(StdRwLock::new(LibrarySnapshot {
            drives_by_id,
            ordered_enabled_ids,
            local_path: config.get_media_config().local_path.clone(),
            notifier: build_library_update_notifier(config.get_emby_config()),
            cache_dir_root,
            pan123_base_url_override,
            pan115_drive_base_url_override,
            quark_web_api_base_override,
            quark_tv_api_base_override,
            quark_tv_auth_server_base_override,
            pan115_request_interval,
        }));
        let strm_download_url = config.get_media_server_config().get_strm_download_url();
        let business_runtime = BusinessRuntime {
            pan115,
            pan1,
            tmdb,
            llm,
            library_snapshot,
            lock_coordinator: LibraryLockCoordinator::new(),
            strm_download_url,
        };

        Self {
            config,
            db: OnceCell::new(),
            business_runtime,
            share_pan123,
            share_quark,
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
            QuarkShareService::new(self.share_quark.clone()),
        )
    }

    pub(super) async fn import_service(&self) -> AppResult<ImportService> {
        let db = self.db().await?.clone();
        Ok(self.business_runtime.snapshot_import_service(db))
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
            TitleExtractorService::new(self.business_runtime.llm_snapshot(), db.clone());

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

    pub(super) async fn media_library_repo(&self) -> AppResult<MediaLibraryRepo> {
        let db = self.db().await?.clone();
        Ok(Arc::new(SeaOrmMediaLibraryRepository::new(db)))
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
    fn snapshot_session(&self, drive_id: &str) -> AppResult<DriveAuthSessionHandle> {
        let snap = self.runtime.snapshot_library();
        let entry = snap
            .drives_by_id
            .get(drive_id)
            .ok_or_else(|| AppError::NotFound(format!("drive '{drive_id}' not found")))?;
        match (
            &entry.pan123_gateway,
            &entry.pan115_gateway,
            &entry.quark_gateway,
        ) {
            (Some(gw), _, _) => {
                let client = gw.pan123_client();
                let runtime = self.runtime.clone();
                let owned_drive_id = drive_id.to_owned();
                Ok(Arc::new(Pan123DriveAuthSession::new(
                    client,
                    Arc::new(move || runtime.clear_drive_dir_cache(&owned_drive_id)),
                )))
            }
            (_, Some(gw), _) => {
                let client = gw.pan115_client();
                let runtime = self.runtime.clone();
                let owned_drive_id = drive_id.to_owned();
                Ok(Arc::new(Pan115DriveAuthSession::new(
                    client,
                    Arc::new(move || runtime.clear_drive_dir_cache(&owned_drive_id)),
                )))
            }
            (_, _, Some(gw)) => {
                let client = gw.quark_client();
                let runtime = self.runtime.clone();
                let owned_drive_id = drive_id.to_owned();
                Ok(Arc::new(QuarkDriveAuthSession::new(
                    client,
                    Arc::new(move || runtime.clear_drive_dir_cache(&owned_drive_id)),
                )))
            }
            (None, None, None) => Err(AppError::InvalidParameter(format!(
                "drive '{drive_id}' provider '{}' does not support OAuth auth session",
                entry.config.provider
            ))),
        }
    }
}

fn drive_cache_dir(cache_dir_root: &str, drive_id: &str) -> String {
    format!("{cache_dir_root}/drives/{drive_id}")
}

fn build_pan123_client(
    drive_id: &str,
    cfg: &Pan123DriveConfig,
    cache_dir_root: &str,
    open_api_base: Option<&str>,
) -> client::pan123::Client {
    let cache_dir = drive_cache_dir(cache_dir_root, drive_id);
    #[cfg(test)]
    if let Some(base_url) = open_api_base {
        return client::pan123::Client::with_open_api_base(
            &cfg.username,
            &cfg.password,
            &cfg.auth_server_base_url,
            &cache_dir,
            base_url,
        );
    }
    let _ = open_api_base;
    client::pan123::Client::new(
        &cfg.username,
        &cfg.password,
        &cfg.auth_server_base_url,
        &cache_dir,
    )
}

fn build_pan115_client(
    drive_id: &str,
    cfg: &Pan115DriveConfig,
    cache_dir_root: &str,
    pan115_drive_base_url: Option<&str>,
    request_interval: Duration,
) -> Pan115DriveClient {
    let cache_dir = drive_cache_dir(cache_dir_root, drive_id);
    #[cfg(test)]
    if let Some(base_url) = pan115_drive_base_url {
        return Pan115DriveClient::with_bases(
            &cfg.client_id,
            &cfg.refresh_token,
            &cfg.cookie,
            &cache_dir,
            client::pan115_drive::Pan115BaseUrls {
                passport_base: base_url.to_owned(),
                qrcode_base: base_url.to_owned(),
                pro_api_base: base_url.to_owned(),
                web_api_base: base_url.to_owned(),
            },
        )
        .with_web_request_interval(request_interval);
    }
    let _ = pan115_drive_base_url;
    Pan115DriveClient::new(&cfg.client_id, &cfg.refresh_token, &cfg.cookie, &cache_dir)
        .with_web_request_interval(request_interval)
}

fn build_quark_client(
    drive_id: &str,
    cfg: &QuarkDriveConfig,
    cache_dir_root: &str,
    quark_web_api_base: Option<&str>,
    quark_tv_api_base: Option<&str>,
    quark_tv_auth_server_base: Option<&str>,
) -> QuarkDriveClient {
    let cache_dir = drive_cache_dir(cache_dir_root, drive_id);
    #[cfg_attr(not(test), allow(unused_mut))]
    let mut bases = QuarkBaseUrls {
        tv_auth_server_base: cfg.tv_auth_server_base_url.clone(),
        ..QuarkBaseUrls::default()
    };
    #[cfg(test)]
    {
        if let Some(url) = quark_web_api_base {
            bases.web_api_base = url.to_owned();
        }
        if let Some(url) = quark_tv_api_base {
            bases.tv_api_base = url.to_owned();
        }
        if let Some(url) = quark_tv_auth_server_base {
            bases.tv_auth_server_base = url.to_owned();
        }
    }
    let _ = (
        quark_web_api_base,
        quark_tv_api_base,
        quark_tv_auth_server_base,
    );
    let client = QuarkDriveClient::new(
        &cfg.cookie,
        &cfg.refresh_token,
        &cfg.device_id,
        &cache_dir,
        bases,
    );
    #[cfg(test)]
    let client = client.with_task_poll_interval(Duration::from_millis(5));
    client
}

#[allow(clippy::too_many_arguments)]
fn build_drive_entries(
    drives: &[DriveConfig],
    cache_dir_root: &str,
    open_api_base: Option<&str>,
    pan115_drive_base_url: Option<&str>,
    quark_web_api_base: Option<&str>,
    quark_tv_api_base: Option<&str>,
    quark_tv_auth_server_base: Option<&str>,
    pan115_request_interval: Duration,
) -> HashMap<String, DriveRuntimeEntry> {
    let mut entries = HashMap::with_capacity(drives.len());
    for drive in drives {
        let (pan123_gateway, pan115_gateway, quark_gateway) = match &drive.settings {
            DriveProviderSettings::Pan123(cfg) => (
                Some(PanLibraryGateway::new(build_pan123_client(
                    &drive.id,
                    cfg,
                    cache_dir_root,
                    open_api_base,
                ))),
                None,
                None,
            ),
            DriveProviderSettings::Pan115(cfg) => (
                None,
                Some(Pan115LibraryGateway::new(build_pan115_client(
                    &drive.id,
                    cfg,
                    cache_dir_root,
                    pan115_drive_base_url,
                    pan115_request_interval,
                ))),
                None,
            ),
            DriveProviderSettings::Quark(cfg) => (
                None,
                None,
                Some(QuarkLibraryGateway::new(build_quark_client(
                    &drive.id,
                    cfg,
                    cache_dir_root,
                    quark_web_api_base,
                    quark_tv_api_base,
                    quark_tv_auth_server_base,
                ))),
            ),
        };
        entries.insert(
            drive.id.clone(),
            DriveRuntimeEntry {
                config: drive.clone(),
                pan123_gateway,
                pan115_gateway,
                quark_gateway,
            },
        );
    }
    entries
}

fn first_pan123_auth_base(drives: &[DriveConfig]) -> &str {
    drives
        .iter()
        .find_map(|d| d.pan123().map(|cfg| cfg.auth_server_base_url.as_str()))
        .unwrap_or(DEFAULT_OPENLIST_AUTH_SERVER_BASE_URL)
}

fn build_llm_client(llm_config: &LlmConfig) -> Option<client::openai::Client> {
    if llm_config.is_configured() {
        Some(client::openai::Client::new(
            &llm_config.api_key,
            &llm_config.base_url,
            &llm_config.model,
        ))
    } else {
        None
    }
}

fn build_library_update_notifier(emby: &EmbyConfig) -> LibraryUpdateNotifierHandle {
    if !emby.is_notify_enabled() {
        return Arc::new(NoopLibraryUpdateNotifier);
    }

    let (Some(server_url), Some(api_key)) = (emby.get_server_url(), emby.get_api_key()) else {
        tracing::warn!(
            "media.emby.notify.enable is true but server_url or api_key is missing; library update notify disabled"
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
