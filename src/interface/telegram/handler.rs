use tracing::{info, warn};

use crate::{
    application::media_source_observation::{MediaSourceObservation, ObservationNotice},
    application::ports::MessageSender,
    domain::import_record::ImportSource,
    domain::share::RawFile,
    error::{AppError, AppResult},
    infrastructure::share::file_parser::ShareFileParser,
    interface::import::{source_for_fslink, source_for_share_url, source_for_telegram_document},
    interface::runtime::{NotifyService, ObservationProcessor, ShareResolverRuntimeService},
    interface::telegram::file_index::{
        MediaSource, ProcessMediaSources, send_import_error, send_import_results,
    },
};

const MAX_TELEGRAM_DOCUMENT_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Clone)]
pub struct ProcessMediaSourcesHandler {
    pub processor_factory: std::sync::Arc<dyn Fn() -> ObservationProcessor + Send + Sync>,
    pub notify_service: NotifyService,
    pub share_resolver: ShareResolverRuntimeService,
    pub bot: teloxide::Bot,
}

pub async fn on_process_media_sources(
    handler: ProcessMediaSourcesHandler,
    payload: ProcessMediaSources,
) -> AppResult<()> {
    // Capture task snapshot at entry before share resolution & identification run.
    let processor = (handler.processor_factory)();
    let reply_to = payload.source_reply_to_message_id();
    let source_context = payload.source_context().cloned();
    let error_prefix = error_prefix(&payload.source);
    info!(
        source_kind = payload.source.kind(),
        channel_post = payload.source_channel_post(),
        reply_to = ?reply_to,
        source_chat_id = ?payload.source_chat_id(),
        source_message_id = ?payload.source_message_id(),
        source_message_link = ?payload.source_message_link(),
        "Processing media source observation"
    );

    let raw_files =
        match fetch_raw_files(&handler.share_resolver, &handler.bot, &payload.source).await {
            Ok(files) => files,
            Err(err) if !err.is_retryable() => {
                warn!(error = %err, "skipping permanent error");
                send_import_error(
                    &handler.notify_service,
                    source_context.as_ref(),
                    reply_to,
                    error_prefix,
                    &err,
                )
                .await;
                return Ok(());
            }
            Err(err) => return Err(err),
        };
    info!(
        source_kind = payload.source.kind(),
        raw_file_count = raw_files.len(),
        "Fetched raw files for media source observation"
    );

    let notice = processor
        .process(observation_from_payload(&payload, raw_files))
        .await?;
    deliver_observation_notice(
        &handler.notify_service,
        source_context.as_ref(),
        reply_to,
        error_prefix,
        notice,
    )
    .await;
    Ok(())
}

fn observation_from_payload(
    payload: &ProcessMediaSources,
    raw_files: Vec<RawFile>,
) -> MediaSourceObservation {
    MediaSourceObservation {
        import_source: import_source_of(&payload.source),
        description: payload.description.clone(),
        channel_post: payload.source_channel_post(),
        raw_files,
    }
}

fn import_source_of(source: &MediaSource) -> ImportSource {
    match source {
        MediaSource::ShareUrl(url) => source_for_share_url(url),
        MediaSource::Fslink(raw) => source_for_fslink(raw),
        MediaSource::TgDocument { file_name, .. } => source_for_telegram_document(file_name),
    }
}

fn error_prefix(source: &MediaSource) -> &'static str {
    match source {
        MediaSource::ShareUrl(_) => "分享处理失败",
        MediaSource::Fslink(_) => "秒传处理失败",
        MediaSource::TgDocument { .. } => "JSON/CAS 文件处理失败",
    }
}

async fn fetch_raw_files(
    resolver: &dyn crate::application::ports::ShareResolver,
    bot: &teloxide::Bot,
    source: &MediaSource,
) -> AppResult<Vec<RawFile>> {
    match source {
        MediaSource::ShareUrl(url) => resolve_share_url_raw_files(resolver, url).await,
        MediaSource::Fslink(fslink) => ShareFileParser::parse_fslink(fslink),
        MediaSource::TgDocument { file_id, file_name } => {
            fetch_tg_document(bot, file_id, file_name).await
        }
    }
}

async fn resolve_share_url_raw_files(
    resolver: &dyn crate::application::ports::ShareResolver,
    raw_url: &str,
) -> AppResult<Vec<RawFile>> {
    resolver
        .raw_files_from_url(raw_url)
        .await?
        .ok_or_else(|| AppError::InvalidParameter(format!("unsupported share url: {raw_url}")))
}

async fn fetch_tg_document(
    bot: &teloxide::Bot,
    file_id: &str,
    file_name: &str,
) -> AppResult<Vec<RawFile>> {
    use teloxide::net::Download;
    use teloxide::prelude::Requester;

    let file = bot
        .get_file(teloxide::types::FileId(file_id.to_string()))
        .await?;
    let size = u64::from(file.meta.size);
    if size > MAX_TELEGRAM_DOCUMENT_BYTES {
        return Err(AppError::InvalidParameter(format!(
            "Telegram document too large ({file_name}): {size} bytes exceeds 10MB limit"
        )));
    }

    let mut content = Vec::with_capacity(file.meta.size.try_into().unwrap_or_default());
    bot.download_file(&file.path, &mut content).await?;
    ShareFileParser::parse_json_bytes(content)
}

async fn deliver_observation_notice(
    notify_service: &impl MessageSender,
    source_context: Option<&crate::interface::telegram::file_index::SourceContext>,
    reply_to: Option<i32>,
    error_prefix: &str,
    notice: Option<ObservationNotice>,
) {
    match notice {
        Some(ObservationNotice::ImportResults(imported)) => {
            send_import_results(notify_service, source_context, reply_to, &imported).await;
        }
        Some(ObservationNotice::PermanentError { error }) => {
            send_import_error(
                notify_service,
                source_context,
                reply_to,
                error_prefix,
                &error,
            )
            .await;
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{
        deliver_observation_notice, error_prefix, observation_from_payload,
        resolve_share_url_raw_files,
    };
    use crate::application::import::ImportedMedia;
    use crate::application::media_source_observation::ObservationNotice;
    use crate::application::ports::ShareResolver;
    use crate::application::ports::{Message, MessageSender};
    use crate::domain::import_record::ImportSourceKind;
    use crate::domain::share::RawFile;
    use crate::error::{AppError, AppResult};
    use crate::interface::telegram::file_index::{
        MediaSource, ProcessMediaSources, SourceContext, TelegramSourceContext,
    };
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    #[derive(Clone)]
    struct FakeShareResolver {
        result: AppResult<Option<Vec<RawFile>>>,
    }

    #[async_trait::async_trait]
    impl ShareResolver for FakeShareResolver {
        async fn raw_files_from_url(&self, _url: &str) -> AppResult<Option<Vec<RawFile>>> {
            self.result.clone()
        }
    }

    #[derive(Clone, Default)]
    struct FakeSender {
        payloads: Arc<Mutex<Vec<Message>>>,
    }

    impl MessageSender for FakeSender {
        async fn send(&self, payload: &Message) -> AppResult<()> {
            self.payloads.lock().unwrap().push(payload.clone());
            Ok(())
        }
    }

    fn telegram_context(channel_post: bool, reply_to: Option<i32>) -> SourceContext {
        SourceContext::Telegram(TelegramSourceContext {
            channel_post,
            reply_to_message_id: reply_to,
            source_chat_id: -1001234567890,
            source_message_id: 321,
            source_message_link: Some("https://t.me/c/1234567890/321".into()),
        })
    }

    fn sample_raw_file() -> RawFile {
        RawFile {
            id: None,
            name: "Inception.2010.1080p.mkv".into(),
            hash: crate::domain::share::FileHash::Md5("a".repeat(32)),
            size: 1000,
            path: "/share".into(),
        }
    }

    #[test]
    fn observation_from_payload_prefers_source_context_and_keeps_import_source() {
        let payload = ProcessMediaSources {
            source: MediaSource::ShareUrl("https://115.com/s/share-id?rc=abc".into()),
            description: Some("Inception".into()),
            source_context: Some(telegram_context(true, None)),
            channel_post: false,
            reply_to_message_id: Some(7),
        };

        let observation = observation_from_payload(&payload, vec![sample_raw_file()]);
        assert_eq!(observation.import_source.kind, ImportSourceKind::Pan115);
        assert_eq!(
            observation.import_source.raw,
            "https://115.com/s/share-id?rc=abc"
        );
        assert_eq!(observation.description.as_deref(), Some("Inception"));
        assert!(observation.channel_post);
        assert_eq!(observation.raw_files.len(), 1);
    }

    #[test]
    fn observation_from_payload_maps_telegram_document_source() {
        let payload = ProcessMediaSources {
            source: MediaSource::TgDocument {
                file_id: "file-1".into(),
                file_name: "dump.json".into(),
            },
            description: None,
            source_context: None,
            channel_post: false,
            reply_to_message_id: Some(8),
        };

        let observation = observation_from_payload(&payload, Vec::new());
        assert_eq!(observation.import_source.kind, ImportSourceKind::Telegram);
        assert_eq!(observation.import_source.raw, "dump.json");
        assert!(!observation.channel_post);
    }

    #[test]
    fn error_prefix_matches_source_kind() {
        assert_eq!(
            error_prefix(&MediaSource::ShareUrl("https://115.com/s/a".into())),
            "分享处理失败"
        );
        assert_eq!(
            error_prefix(&MediaSource::Fslink("123FSLinkV2$x".into())),
            "秒传处理失败"
        );
        assert_eq!(
            error_prefix(&MediaSource::TgDocument {
                file_id: "1".into(),
                file_name: "a.json".into(),
            }),
            "JSON/CAS 文件处理失败"
        );
    }

    #[tokio::test]
    async fn resolve_share_url_raw_files_rejects_unsupported_provider() {
        let err = resolve_share_url_raw_files(
            &FakeShareResolver { result: Ok(None) },
            "https://example.com/share",
        )
        .await
        .unwrap_err();

        assert!(matches!(err, AppError::InvalidParameter(_)));
        assert!(err.to_string().contains("unsupported share url"));
    }

    #[tokio::test]
    async fn resolve_share_url_raw_files_keeps_supported_provider_failures_visible() {
        let err = resolve_share_url_raw_files(
            &FakeShareResolver {
                result: Err(AppError::InvalidParameter("share password invalid".into())),
            },
            "https://115.com/s/share-id?rc=bad",
        )
        .await
        .unwrap_err();

        assert!(err.to_string().contains("share password invalid"));
    }

    #[tokio::test]
    async fn deliver_import_results_keeps_reply_to_and_source_link() {
        let sender = FakeSender::default();
        let payloads = sender.payloads.clone();

        deliver_observation_notice(
            &sender,
            Some(&telegram_context(true, Some(7))),
            Some(7),
            "分享处理失败",
            Some(ObservationNotice::ImportResults(vec![
                ImportedMedia::Movie {
                    title: "Inception".into(),
                    year: "2010".into(),
                    size: 2 * 1024 * 1024 * 1024,
                    cost: Duration::from_secs(2),
                    has_failed: false,
                },
            ])),
        )
        .await;

        let payloads = payloads.lock().unwrap();
        assert_eq!(payloads.len(), 1);
        assert_eq!(payloads[0].reply_to, Some(7));
        assert!(payloads[0].message.contains("Inception"));
        assert!(
            payloads[0]
                .message
                .contains("源消息: https://t.me/c/1234567890/321")
        );
    }

    #[tokio::test]
    async fn deliver_permanent_error_uses_source_prefix_and_transport_context() {
        let sender = FakeSender::default();
        let payloads = sender.payloads.clone();

        deliver_observation_notice(
            &sender,
            Some(&telegram_context(true, None)),
            None,
            "秒传处理失败",
            Some(ObservationNotice::PermanentError {
                error: AppError::InvalidParameter("bad fslink".into()),
            }),
        )
        .await;

        let payloads = payloads.lock().unwrap();
        assert_eq!(payloads.len(), 1);
        assert_eq!(payloads[0].reply_to, None);
        assert!(payloads[0].message.starts_with("秒传处理失败: 参数错误："));
        assert!(payloads[0].message.contains("bad fslink"));
        assert!(
            payloads[0]
                .message
                .contains("源消息: https://t.me/c/1234567890/321")
        );
    }

    #[tokio::test]
    async fn deliver_skips_notification_when_outcome_has_no_notice() {
        let sender = FakeSender::default();
        let payloads = sender.payloads.clone();

        deliver_observation_notice(
            &sender,
            Some(&telegram_context(true, Some(7))),
            Some(7),
            "分享处理失败",
            None,
        )
        .await;

        assert!(payloads.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn on_process_media_sources_captures_processor_snapshot_before_share_resolve() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        use sea_orm::{ConnectOptions, Database};
        use tokio::sync::Notify;
        use wiremock::{
            Mock, MockServer, Request, Respond, ResponseTemplate,
            matchers::{method, path, query_param},
        };

        use super::{ProcessMediaSourcesHandler, on_process_media_sources};
        use crate::{
            application::{
                file_index::FileIndexService,
                import::{
                    ImportedMedia, MediaIdentifier, MediaImporter,
                    identify::{IdentifyOutcome, UnmatchedFile},
                },
                media_source_observation::ProcessObservationService,
                recorded_import::RecordedImportService,
            },
            domain::import::inner::{Media, MediaFile},
            infrastructure::{
                client::{pan115, pan123},
                event::publisher::EventBusPublisher,
                event_bus::EventBus,
                repo::{
                    file_index::SeaOrmFileIndexRepository,
                    import_record::SeaOrmImportRecordRepository,
                    subscription::SeaOrmSubscriptionRepository,
                },
                share::{
                    pan115::Pan115ShareService, pan123::Pan123ShareService,
                    resolver::ShareResolverService,
                },
            },
            migration::{Migrator, MigratorTrait},
        };

        #[derive(Clone)]
        struct EmptyIdentifier;

        #[async_trait::async_trait]
        impl MediaIdentifier for EmptyIdentifier {
            async fn identify(&self, _files: Vec<MediaFile>) -> AppResult<IdentifyOutcome> {
                Ok(IdentifyOutcome {
                    groups: Vec::new(),
                    unmatched: Vec::new(),
                })
            }
        }

        #[derive(Clone)]
        struct VersionedImporter {
            version: usize,
            recorded: Arc<Mutex<Vec<usize>>>,
        }

        #[async_trait::async_trait]
        impl MediaImporter for VersionedImporter {
            async fn import_groups(
                &self,
                _groups: Vec<Media>,
                _unmatched: Vec<UnmatchedFile>,
            ) -> AppResult<Vec<ImportedMedia>> {
                self.recorded.lock().unwrap().push(self.version);
                Ok(Vec::new())
            }
        }

        struct DelayedSnapResponder {
            entered: Arc<Notify>,
        }

        impl Respond for DelayedSnapResponder {
            fn respond(&self, _request: &Request) -> ResponseTemplate {
                self.entered.notify_one();
                ResponseTemplate::new(200)
                    .set_delay(Duration::from_millis(350))
                    .set_body_json(serde_json::json!({
                        "state": true,
                        "error": "",
                        "errno": 0,
                        "data": { "count": 0, "list": [] }
                    }))
            }
        }

        let mut options = ConnectOptions::new("sqlite::memory:");
        options.sqlx_logging(false);
        let db = Database::connect(options).await.unwrap();
        Migrator::up(&db, None).await.unwrap();

        let pan115_mock = MockServer::start().await;
        let share_entered = Arc::new(Notify::new());
        Mock::given(method("GET"))
            .and(path("/webapi/share/snap"))
            .and(query_param("share_code", "first"))
            .respond_with(DelayedSnapResponder {
                entered: share_entered.clone(),
            })
            .expect(1)
            .mount(&pan115_mock)
            .await;
        Mock::given(method("GET"))
            .and(path("/webapi/share/snap"))
            .and(query_param("share_code", "second"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "state": true,
                "error": "",
                "errno": 0,
                "data": { "count": 0, "list": [] }
            })))
            .expect(1)
            .mount(&pan115_mock)
            .await;

        let active_version = Arc::new(AtomicUsize::new(1));
        let recorded_versions = Arc::new(Mutex::new(Vec::new()));
        let event_bus = EventBus::new(db.clone());
        let file_index = FileIndexService::new(SeaOrmFileIndexRepository::new(db.clone()));
        let recorded_import =
            RecordedImportService::new(SeaOrmImportRecordRepository::new(db.clone()));
        let sub_repo = SeaOrmSubscriptionRepository::new(db);

        let processor_factory: Arc<dyn Fn() -> ProcessObservationService + Send + Sync> = {
            let active_version = active_version.clone();
            let recorded_versions = recorded_versions.clone();
            Arc::new(move || {
                ProcessObservationService::new(
                    file_index.clone(),
                    recorded_import.clone(),
                    EmptyIdentifier,
                    VersionedImporter {
                        version: active_version.load(Ordering::SeqCst),
                        recorded: recorded_versions.clone(),
                    },
                    sub_repo.clone(),
                )
            })
        };

        let share_resolver = ShareResolverService::new(
            Pan123ShareService::new(pan123::Client::default()),
            Pan115ShareService::new(pan115::Client::new_for_test_with_interval(
                format!("{}/webapi/share/snap", pan115_mock.uri()),
                Duration::from_millis(0),
            )),
        );
        let handler = ProcessMediaSourcesHandler {
            processor_factory,
            notify_service: EventBusPublisher::new(event_bus),
            share_resolver,
            bot: teloxide::Bot::new("123456:dummy_token"),
        };

        let first_task = {
            let handler = handler.clone();
            tokio::spawn(async move {
                on_process_media_sources(
                    handler,
                    ProcessMediaSources {
                        source: MediaSource::ShareUrl("https://115.com/s/first?rc=abc".into()),
                        description: None,
                        source_context: None,
                        channel_post: false,
                        reply_to_message_id: None,
                    },
                )
                .await
            })
        };

        share_entered.notified().await;
        active_version.store(2, Ordering::SeqCst);

        first_task.await.unwrap().unwrap();
        on_process_media_sources(
            handler,
            ProcessMediaSources {
                source: MediaSource::ShareUrl("https://115.com/s/second?rc=abc".into()),
                description: None,
                source_context: None,
                channel_post: false,
                reply_to_message_id: None,
            },
        )
        .await
        .unwrap();

        assert_eq!(*recorded_versions.lock().unwrap(), vec![1, 2]);
        pan115_mock.verify().await;
    }
}
