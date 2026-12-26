use std::{collections::HashMap, sync::Arc, time::Duration};

use tracing::{error, info, warn};

use crate::runtime::{
    MediaDownloadUrlService, ObservationProcessor,
    notifications::{NotificationDeliveryContext, on_deliver_notification},
    signal::shutdown_signal,
};
use bigbrother_application::{
    drive_auth::DriveAuthorizationService,
    import::MediaImporterHandle,
    import::media_source_observation::ProcessObservationService,
    import::recorded_import::RecordedImportService,
    library::library_sync::LibrarySyncController,
    ops::emby_webhook::EmbyWebhookService,
    ops::integration_check::IntegrationCheckService,
    ports::{
        CommunityCatalogHandle, DriveRegistryHandle, ImportRecordRepo, MediaLibraryRepo,
        SubscriptionRepo,
    },
};
use bigbrother_clients as client;
use bigbrother_config::coordinator::{ConfigCoordinator, ConfigReloadHandler, EditableSection};
use bigbrother_domain::error::{AppError, AppResult};
use bigbrother_http::{
    self as http,
    console::{self, ConsoleDeps},
    console_assets::AssetFile,
    media::{self, MediaServerContext},
};
use bigbrother_infra::{
    cache::Cache,
    event_bus::{EventBus, RetryPolicy},
    integration_check::{
        EmbyProbeConfig, IntegrationProbeSnapshot, LlmProbeConfig, NotificationNtfyProbeConfig,
        NotificationProbeConfig, NotificationTelegramProbeConfig, RuntimeIntegrationProbe,
        SourceSiteProbeConfig, TelegramProbeConfig,
    },
    repo::media_library::SeaOrmMediaLibraryRepository,
};
use bigbrother_telegram::{
    self as telegram,
    handler::{ProcessMediaSourcesHandler, on_process_media_sources},
};

use super::{context::CliContext, logger};
use bigbrother_config::config::{NotificationProviderSettings, SourceSiteSettings};

#[derive(Debug, Default, Clone)]
pub struct ServerRuntimeOptions {
    pub endpoints: super::context::EndpointOverrides,
}

pub(crate) async fn run(data_dir: &str) -> AppResult<()> {
    run_with_shutdown(data_dir, shutdown_signal("server")).await
}

pub async fn run_with_shutdown(
    data_dir: &str,
    shutdown_trigger: impl std::future::Future<Output = ()> + Send + 'static,
) -> AppResult<()> {
    run_with_shutdown_with_options(data_dir, ServerRuntimeOptions::default(), shutdown_trigger)
        .await
}

pub async fn run_with_shutdown_with_options(
    data_dir: &str,
    options: ServerRuntimeOptions,
    shutdown_trigger: impl std::future::Future<Output = ()> + Send + 'static,
) -> AppResult<()> {
    run_with_shutdown_ctx(
        CliContext::new_with_endpoints(data_dir, options.endpoints)?,
        shutdown_trigger,
    )
    .await
}

struct DriveAuthReloadHandler(DriveAuthorizationService);

#[async_trait::async_trait]
impl ConfigReloadHandler for DriveAuthReloadHandler {
    async fn on_section_updated(
        &self,
        section: EditableSection,
        previous: &bigbrother_config::config::AppConfig,
        current: &bigbrother_config::config::AppConfig,
    ) {
        if section != EditableSection::Drives {
            return;
        }
        for prev in &previous.drives {
            if !current.drives.iter().any(|curr| curr.id == prev.id) {
                self.0.remove_drive_state(&prev.id);
            }
        }
        for curr in &current.drives {
            if let Some(prev) = previous.drives.iter().find(|d| d.id == curr.id)
                && (prev.provider != curr.provider || prev.settings != curr.settings)
            {
                self.0.invalidate_drive_status_feedback(&curr.id);
            }
        }
    }
}

async fn run_with_shutdown_ctx(
    ctx: CliContext,
    shutdown_trigger: impl std::future::Future<Output = ()> + Send + 'static,
) -> AppResult<()> {
    bigbrother_clients::install_rustls_ring_provider();
    let config = ctx.config();

    logger::init(config.get_log_dir().as_str());

    let db = ctx.db().await?.clone();

    // Infrastructure
    let event_bus = EventBus::new(db.clone());
    let cache = Cache::new(db.clone());
    let business_runtime = ctx.business_runtime();
    let dynamic_gateway = business_runtime.dynamic_library_gateway();
    let drive_registry = business_runtime.drive_registry();
    let media_library_repo: MediaLibraryRepo =
        Arc::new(SeaOrmMediaLibraryRepository::new(db.clone()));
    let download_url_service = MediaDownloadUrlService::new_with_library(
        cache.clone(),
        dynamic_gateway,
        media_library_repo.clone(),
        drive_registry,
    );

    // Telegram
    let telegram_runtime =
        telegram::TelegramRuntimeHandle::from_config(config.get_telegram_source_config())?;
    let telegram_document_stage = telegram::TelegramDocumentStage::new(config.get_cache_dir());

    // Emby proxy
    let emby_config = config.get_emby_config();
    let emby_proxy_config = if emby_config.is_proxy_enabled() {
        let upstream_base_url = emby_config.get_server_url().ok_or_else(|| {
            AppError::InvalidParameter(
                "media.emby.server_url is required when media.emby.proxy.enable is true"
                    .to_string(),
            )
        })?;
        Some(EmbyProxyConfig {
            addr: emby_config.proxy.get_addr(),
            upstream_base_url,
            api_key: emby_config.get_api_key().map(str::to_owned),
            advertise_base_url: config.get_media_server_config().get_advertise_base_url(),
            strm_path_prefix: config
                .get_media_server_config()
                .get_strm_path_prefix()
                .to_string(),
        })
    } else {
        None
    };

    // Media server
    let media_server_addr = config.get_media_server_config().get_addr();
    let media_server_strm_path_prefix = config
        .get_media_server_config()
        .get_strm_path_prefix()
        .to_string();

    let media_server = media::new_router(MediaServerContext::new(
        media_server_strm_path_prefix,
        download_url_service.clone(),
    ));

    let delete_media_factory: telegram::DeleteMediaServiceFactory = {
        let runtime = business_runtime.clone();
        let db = db.clone();
        Arc::new(move || runtime.snapshot_delete_media_service(db.clone()))
    };

    // Telegram bot runtime
    let bot_runtime = telegram::BotRuntime::new(telegram::BotRuntimeArgs {
        telegram: telegram_runtime.clone(),
        event_bus: Arc::new(event_bus.clone()),
        document_stage: telegram_document_stage.clone(),
        delete_media_factory: Some(delete_media_factory.clone()),
    });

    // Event delivery
    let notification_delivery =
        NotificationDeliveryContext::new(Arc::new(event_bus.clone()), config.app_config());
    let telegram_runtime_for_replies = telegram_runtime.clone();
    let subscription_repo = ctx.subscription_repo().await?;
    let telegram_db = ctx.db().await?.clone();
    let telegram_file_index = ctx.file_index_service().await?;
    let telegram_recorded_import =
        RecordedImportService::new(ctx.import_record_repository().await?);
    let processor_factory: Arc<dyn Fn() -> ObservationProcessor + Send + Sync> = {
        let runtime = business_runtime.clone();
        let sub_repo = subscription_repo.clone();
        Arc::new(move || {
            let identify = runtime.snapshot_identify_service(telegram_db.clone());
            let import = runtime.snapshot_import_service(telegram_db.clone());
            ProcessObservationService::new(
                telegram_file_index.clone(),
                telegram_recorded_import.clone(),
                identify,
                import,
                sub_repo.clone(),
            )
        })
    };
    let event_delivery_media_handler = ProcessMediaSourcesHandler {
        processor_factory,
        event_bus: Arc::new(event_bus.clone()),
        share_resolver: Arc::new(ctx.share_resolver()),
        telegram: telegram_runtime.clone(),
        document_stage: telegram_document_stage.clone(),
    };

    // Emby proxy server
    let emby_proxy_ctx = emby_proxy_config.as_ref().map(|proxy_cfg| {
        http::emby_proxy::EmbyProxyContext::new(
            proxy_cfg.upstream_base_url.clone(),
            proxy_cfg.api_key.clone(),
            proxy_cfg.advertise_base_url.clone(),
            proxy_cfg.strm_path_prefix.clone(),
            http::emby_proxy::DbFirstDownloadUrlResolver {
                resolver: download_url_service.clone(),
            },
        )
        .expect("validated emby proxy config")
    });
    let emby_proxy_router = emby_proxy_ctx
        .as_ref()
        .cloned()
        .map(http::emby_proxy::new_router);
    let emby_proxy_addr = emby_proxy_config.map(|config| config.addr);

    // Console
    let drive_auth = ctx.drive_auth_service();
    let mut config_coordinator =
        ConfigCoordinator::new(config.config_file_path(), config.app_config().clone())
            .with_reload_handler(Arc::new(business_runtime.clone()))
            .with_reload_handler(Arc::new(DriveAuthReloadHandler(drive_auth.clone())))
            .with_reload_handler(Arc::new(telegram_runtime))
            .with_reload_handler(Arc::new(notification_delivery.clone()));
    if let Some(proxy_ctx) = emby_proxy_ctx {
        config_coordinator = config_coordinator.with_reload_handler(Arc::new(proxy_ctx));
    }
    let (console_addr, console_router, emby_webhook_service) = if config
        .get_console_config()
        .is_enabled()
    {
        let repo = ctx.import_record_repository().await?;
        let file_index_service = ctx.file_index_service().await?;
        let console_db = ctx.db().await?.clone();
        let (subscription_service, subscription_repo) = ctx.subscription_service().await?;
        let import_pipeline_factory: Arc<
            dyn Fn() -> (crate::runtime::IdentifyService, MediaImporterHandle) + Send + Sync,
        > = {
            let runtime = business_runtime.clone();
            Arc::new(move || runtime.snapshot_import_pipeline(console_db.clone()))
        };
        let community_catalog_factory: Arc<dyn Fn() -> CommunityCatalogHandle + Send + Sync> = {
            let runtime = business_runtime.clone();
            Arc::new(move || {
                Arc::new(runtime.snapshot_community_catalog()) as CommunityCatalogHandle
            })
        };
        let library_sync_controller = LibrarySyncController::from_factory({
            let runtime = business_runtime.clone();
            let media_library_repo = media_library_repo.clone();
            move || runtime.snapshot_sync_strm_service(media_library_repo.clone())
        });
        let drive_registry_factory: Arc<dyn Fn() -> DriveRegistryHandle + Send + Sync> = {
            let runtime = business_runtime.clone();
            Arc::new(move || runtime.snapshot_drive_registry())
        };
        let integration_probe = Arc::new(RuntimeIntegrationProbe::new({
            let runtime = business_runtime.clone();
            let coordinator = config_coordinator.clone();
            Arc::new(move || {
                let cfg = coordinator.current_config();
                let sites: HashMap<String, SourceSiteProbeConfig> = cfg
                    .sources
                    .sites
                    .iter()
                    .map(|site| match &site.settings {
                        SourceSiteSettings::Pan1(pan1) => (
                            site.id.clone(),
                            SourceSiteProbeConfig::Pan1(client::pan1::Client::new(
                                &pan1.base_url,
                                &pan1.cookie,
                                &pan1.reply_message,
                            )),
                        ),
                    })
                    .collect();
                let notifications: HashMap<String, NotificationProbeConfig> = cfg
                    .notifications
                    .iter()
                    .map(|channel| match &channel.settings {
                        NotificationProviderSettings::Telegram(tg) => {
                            let resolved = tg.resolve_target(&cfg.sources.telegram);
                            (
                                channel.id.clone(),
                                NotificationProbeConfig::Telegram(
                                    NotificationTelegramProbeConfig {
                                        bot_token: resolved.bot_token,
                                        api_url: resolved.api_url,
                                        chat_id: resolved.chat_id,
                                    },
                                ),
                            )
                        }
                        NotificationProviderSettings::Ntfy(ntfy) => (
                            channel.id.clone(),
                            NotificationProbeConfig::Ntfy(NotificationNtfyProbeConfig {
                                server_url: ntfy.server_url.clone(),
                                topic: ntfy.topic.clone(),
                                token: ntfy.token.clone(),
                                username: ntfy.username.clone(),
                                password: ntfy.password.clone(),
                            }),
                        ),
                    })
                    .collect();
                let emby_server_url = cfg.media.emby.get_server_url();
                let emby_api_key = cfg.media.emby.get_api_key().map(str::to_owned);
                let emby_enable = cfg.media.emby.is_notify_enabled();
                let source_telegram_api_url = cfg.sources.telegram.get_api_url().map(str::to_owned);
                IntegrationProbeSnapshot {
                    sites,
                    notifications,
                    source_telegram: TelegramProbeConfig {
                        bot_token: cfg.sources.telegram.bot_token,
                        api_url: source_telegram_api_url,
                    },
                    tmdb: runtime.tmdb_snapshot(),
                    llm: LlmProbeConfig {
                        api_key: cfg.metadata.llm.api_key,
                        base_url: cfg.metadata.llm.base_url,
                        model: cfg.metadata.llm.model,
                    },
                    emby: EmbyProbeConfig {
                        enable: emby_enable,
                        server_url: emby_server_url,
                        api_key: emby_api_key,
                    },
                }
            })
        }));
        let integration_check = IntegrationCheckService::new(integration_probe);
        let emby_webhook_service = EmbyWebhookService::new(Arc::new(event_bus.clone()));
        let recorded_import = Arc::new(RecordedImportService::new(repo.clone()));
        let import_record_repo: ImportRecordRepo = Arc::new(repo);
        let subscription_repo: SubscriptionRepo = Arc::new(subscription_repo);
        (
            Some(config.get_console_config().get_addr()),
            Some(console::new_router(ConsoleDeps {
                import_record_repo,
                file_index_service,
                import_pipeline_factory,
                recorded_import,
                subscription_service,
                subscription_repo,
                delete_media_service_factory: delete_media_factory,
                community_catalog_factory,
                share_resolver: Arc::new(ctx.share_resolver()),
                library_sync: library_sync_controller,
                media_library_repo,
                drive_registry_factory,
                download_url_service: Arc::new(download_url_service),
                config_coordinator,
                drive_auth,
                integration_check,
                emby_webhook: emby_webhook_service.clone(),
                asset_lookup: Arc::new(|path| {
                    let file = bigbrother_web_assets::get_asset(path)?;
                    Some(AssetFile {
                        bytes: file.bytes,
                        mime: file.mime,
                    })
                }),
            })),
            Some(emby_webhook_service),
        )
    } else {
        if config.get_emby_config().is_webhook_enabled() {
            warn!(
                "media.emby.webhook.enable is true while console.enable is false; Emby webhook endpoint POST /api/webhooks/emby will not be served until console is enabled"
            );
        }
        (None, None, None)
    };

    // Concurrent run
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let shutdown_tx = std::sync::Arc::new(shutdown_tx);
    let (http_stopped_tx, http_stopped_rx) = tokio::sync::oneshot::channel::<()>();

    let shutdown_tx_trigger = shutdown_tx.clone();
    tokio::spawn(async move {
        shutdown_trigger.await;
        let _ = shutdown_tx_trigger.send(true);
    });

    let shutdown_rx_telegram = shutdown_rx.clone();
    let mut shutdown_rx_event = shutdown_rx.clone();
    let mut shutdown_rx_cache = shutdown_rx.clone();

    let event_bus_for_delivery = event_bus.clone();
    let event_bus_for_cleanup = event_bus.clone();
    let shutdown_tx_servers = shutdown_tx.clone();
    let (server_result, event_result, telegram_result, _) = tokio::join!(
        // Server: HTTP servers (Media server + optional Emby proxy + optional Console)
        async {
            let mut tasks = tokio::task::JoinSet::new();
            tasks.spawn(http::run(
                "media server",
                media_server_addr,
                media_server,
                shutdown_rx.clone(),
                shutdown_signal("media server"),
            ));
            if let (Some(addr), Some(router)) = (emby_proxy_addr, emby_proxy_router) {
                tasks.spawn(http::run(
                    "emby proxy",
                    addr,
                    router,
                    shutdown_rx.clone(),
                    shutdown_signal("emby proxy"),
                ));
            }
            if let (Some(addr), Some(router)) = (console_addr, console_router) {
                tasks.spawn(http::run(
                    "console",
                    addr,
                    router,
                    shutdown_rx.clone(),
                    shutdown_signal("console"),
                ));
            }
            let mut res = Ok(());
            let mut shutting_down = *shutdown_rx.borrow();
            while let Some(joined) = tasks.join_next().await {
                match joined {
                    Ok(Ok(())) => {
                        if shutting_down {
                            continue;
                        }
                        if *shutdown_rx.borrow() {
                            shutting_down = true;
                            continue;
                        }
                        tasks.abort_all();
                        break;
                    }
                    Ok(Err(err)) => {
                        res = Err(err);
                        tasks.abort_all();
                        break;
                    }
                    Err(err) => {
                        res = Err(AppError::Internal(format!("server task failed: {err}")));
                        tasks.abort_all();
                        break;
                    }
                }
            }
            let _ = shutdown_tx_servers.send(true);
            let _ = http_stopped_tx.send(());
            res
        },
        // Event delivery
        async move {
            event_bus_for_delivery
                .subscribe_with_policy(
                    notification_delivery,
                    RetryPolicy::for_notifications(),
                    on_deliver_notification,
                )
                .await?;
            event_bus_for_delivery
                .subscribe_with_policy(
                    telegram_runtime_for_replies,
                    RetryPolicy::for_interactive_replies(),
                    telegram::on_send_telegram_reply,
                )
                .await?;
            event_bus_for_delivery
                .subscribe_with_exhausted_hook(
                    event_delivery_media_handler,
                    RetryPolicy::for_media_sources(),
                    on_process_media_sources,
                    telegram::handler::on_process_media_sources_exhausted,
                )
                .await?;
            info!("Event bus is running");
            let _ = shutdown_rx_event.wait_for(|&s| s).await;
            if tokio::time::timeout(Duration::from_secs(2), http_stopped_rx)
                .await
                .is_err()
            {
                warn!(
                    "Timed out waiting for HTTP servers to stop before flushing Emby webhook batches"
                );
            }
            if let Some(webhook_service) = emby_webhook_service {
                let flushed = webhook_service.shutdown_and_flush().await;
                if flushed > 0 {
                    info!(
                        flushed_batches = flushed,
                        "Flushed pending Emby webhook episode batches into EventBus"
                    );
                }
            }
            info!("Shutting down event bus...");
            event_bus_for_delivery.shutdown().await;
            Ok::<(), AppError>(())
        },
        // Telegram bot runtime (config-driven managed task with automatic retry & hot-reload)
        async move {
            telegram::run_managed(bot_runtime, shutdown_rx_telegram).await;
            Ok::<(), AppError>(())
        },
        // Cache cleanup
        async move {
            info!("Cache cleanup task started (interval: 12 hours)");
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_hours(12)) => {
                        match cache.clear_expired().await {
                            Ok(count) => info!("Cache cleanup completed: removed {} expired entries", count),
                            Err(e) => error!("Cache cleanup failed: {}", e),
                        }
                        match telegram_document_stage
                            .cleanup_stale_temp_files(Duration::from_secs(3600))
                            .await
                        {
                            Ok(count) if count > 0 => info!(
                                "Telegram document stage cleanup removed {} stale temp files",
                                count
                            ),
                            Ok(_) => {}
                            Err(e) => error!("Telegram document stage temp cleanup failed: {}", e),
                        }
                        match event_bus_for_cleanup
                            .prune_terminal_events(
                                Duration::from_hours(24 * 7),
                                Duration::from_hours(24 * 30),
                            )
                            .await
                        {
                            Ok(counts) if counts.total() > 0 => info!(
                                succeeded_deleted = counts.succeeded_deleted,
                                dead_letter_deleted = counts.dead_letter_deleted,
                                "Event bus cleanup removed expired terminal events"
                            ),
                            Ok(_) => {}
                            Err(e) => error!("Event bus cleanup failed: {}", e),
                        }
                    }
                    _ = async { let _ = shutdown_rx_cache.wait_for(|&s| s).await; } => {
                        info!("Shutting down cache cleanup task...");
                        break;
                    }
                }
            }
        }
    );
    server_result?;
    event_result?;
    telegram_result?;
    Ok(())
}

#[derive(Clone)]
struct EmbyProxyConfig {
    addr: String,
    upstream_base_url: String,
    api_key: Option<String>,
    advertise_base_url: String,
    strm_path_prefix: String,
}
