use super::{
    ProcessMediaSourcesHandler, deliver_observation_notice, error_prefix, observation_from_payload,
    on_process_media_sources, resolve_share_url_raw_files,
};
use crate::{
    application::{
        file_index::FileIndexService,
        import::{
            ImportedMedia, MediaIdentifier, MediaImporter,
            identify::{IdentifyOutcome, UnmatchedFile},
        },
        media_source_observation::{ObservationNotice, ProcessObservationService},
        ports::{Message, MessageSender, ShareResolver},
        recorded_import::RecordedImportService,
    },
    domain::{
        import::inner::{Media, MediaFile},
        import_record::ImportSourceKind,
        share::RawFile,
    },
    error::{AppError, AppResult},
    infrastructure::{
        client::{pan115, pan123},
        event::{publisher::EventBusPublisher, store::SeaOrmEventStore},
        event_bus::EventBus,
        repo::{
            file_index::SeaOrmFileIndexRepository, import_record::SeaOrmImportRecordRepository,
            subscription::SeaOrmSubscriptionRepository,
        },
        share::{
            pan115::Pan115ShareService, pan123::Pan123ShareService, resolver::ShareResolverService,
        },
    },
    interface::{
        cli::config::TelegramSourceConfig,
        telegram::{
            TelegramDocumentStage, TelegramRuntimeHandle,
            file_index::{MediaSource, ProcessMediaSources, SourceContext, TelegramSourceContext},
            telegram_bot_key,
        },
    },
    migration::{Migrator, MigratorTrait},
};
use sea_orm::{ConnectOptions, Database};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;
use tokio::sync::Notify;
use wiremock::{
    Mock, MockServer, Request, Respond, ResponseTemplate,
    matchers::{any, method, path, query_param},
};

static HANDLER_TEST_STAGE_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempStageRoot {
    path: PathBuf,
}

impl TempStageRoot {
    fn new() -> Self {
        let idx = HANDLER_TEST_STAGE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "bigbrother-handler-stage-test-{}-{idx}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempStageRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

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
        source_file_token: None,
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
        telegram_bot_key: None,
        staged_document_key: None,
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
        telegram_bot_key: None,
        staged_document_key: None,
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

async fn build_test_handler(
    telegram: TelegramRuntimeHandle,
    pan115_api_url: Option<String>,
    active_version: Arc<AtomicUsize>,
    recorded_versions: Arc<Mutex<Vec<usize>>>,
) -> (
    sea_orm::DatabaseConnection,
    ProcessMediaSourcesHandler,
    TempStageRoot,
) {
    build_test_handler_with_importer(
        telegram,
        pan115_api_url,
        VersionedImporterFactory {
            active_version,
            recorded_versions,
        },
    )
    .await
}

#[derive(Clone)]
struct VersionedImporterFactory {
    active_version: Arc<AtomicUsize>,
    recorded_versions: Arc<Mutex<Vec<usize>>>,
}

impl VersionedImporterFactory {
    fn create(&self) -> VersionedImporter {
        VersionedImporter {
            version: self.active_version.load(Ordering::SeqCst),
            recorded: self.recorded_versions.clone(),
        }
    }
}

async fn build_test_handler_with_importer(
    telegram: TelegramRuntimeHandle,
    pan115_api_url: Option<String>,
    importer_factory: VersionedImporterFactory,
) -> (
    sea_orm::DatabaseConnection,
    ProcessMediaSourcesHandler,
    TempStageRoot,
) {
    let stage_root = TempStageRoot::new();
    let handler_stage = TelegramDocumentStage::new(stage_root.path());
    let (db, handler) = build_test_handler_with_custom_importer(
        telegram,
        pan115_api_url,
        handler_stage,
        move || importer_factory.create(),
    )
    .await;
    (db, handler, stage_root)
}

async fn build_test_handler_with_custom_importer<I, F>(
    telegram: TelegramRuntimeHandle,
    pan115_api_url: Option<String>,
    document_stage: TelegramDocumentStage,
    make_importer: F,
) -> (sea_orm::DatabaseConnection, ProcessMediaSourcesHandler)
where
    I: MediaImporter + 'static,
    F: Fn() -> I + Send + Sync + 'static,
{
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false);
    let db = Database::connect(options).await.unwrap();
    Migrator::up(&db, None).await.unwrap();

    let event_bus = EventBus::new(db.clone());
    let file_index = FileIndexService::new(SeaOrmFileIndexRepository::new(db.clone()));
    let recorded_import = RecordedImportService::new(SeaOrmImportRecordRepository::new(db.clone()));
    let sub_repo = SeaOrmSubscriptionRepository::new(db.clone());

    let processor_factory: Arc<dyn Fn() -> ProcessObservationService + Send + Sync> = {
        Arc::new(move || {
            ProcessObservationService::new(
                file_index.clone(),
                recorded_import.clone(),
                EmptyIdentifier,
                make_importer(),
                sub_repo.clone(),
            )
        })
    };

    let pan115_client = match pan115_api_url {
        Some(url) => pan115::Client::new_for_test_with_interval(url, Duration::from_millis(0)),
        None => pan115::Client::default(),
    };
    let share_resolver = ShareResolverService::new(
        Pan123ShareService::new(pan123::Client::default()),
        Pan115ShareService::new(pan115_client),
        crate::infrastructure::share::quark::QuarkShareService::new(
            crate::infrastructure::client::quark::QuarkShareClient::default(),
        ),
    );
    let handler = ProcessMediaSourcesHandler {
        processor_factory,
        notify_service: EventBusPublisher::new(event_bus),
        share_resolver,
        telegram,
        document_stage,
    };
    (db, handler)
}

#[tokio::test]
async fn on_process_media_sources_captures_processor_snapshot_before_share_resolve() {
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
    let telegram =
        TelegramRuntimeHandle::from_bot_for_test(teloxide::Bot::new("123456:dummy_token"), 1001);
    let (_db, handler, _stage_root) = build_test_handler(
        telegram,
        Some(format!("{}/webapi/share/snap", pan115_mock.uri())),
        active_version.clone(),
        recorded_versions.clone(),
    )
    .await;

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
                    telegram_bot_key: None,
                    staged_document_key: None,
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
            telegram_bot_key: None,
            staged_document_key: None,
        },
    )
    .await
    .unwrap();

    assert_eq!(*recorded_versions.lock().unwrap(), vec![1, 2]);
    pan115_mock.verify().await;
}

#[tokio::test]
async fn on_process_media_sources_uses_refreshed_bot_snapshot_for_tg_document_download() {
    let mock_a = MockServer::start().await;
    let mock_b = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&mock_a)
        .await;
    Mock::given(method("POST"))
        .and(path("/bot222:token_b/GetFile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": {
                "file_id": "doc-1",
                "file_unique_id": "uniq-1",
                "file_size": 31,
                "file_path": "batch.json"
            }
        })))
        .expect(1)
        .mount(&mock_b)
        .await;
    Mock::given(method("GET"))
        .and(path("/file/bot222:token_b/batch.json"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string(r#"{"commonPath":"/demo","files":[]}"#),
        )
        .expect(1)
        .mount(&mock_b)
        .await;

    let telegram = TelegramRuntimeHandle::from_config(&TelegramSourceConfig {
        enabled: true,
        bot_token: "111:token_a".to_owned(),
        user_id: 1001,
        api_url: Some(mock_a.uri()),
    })
    .unwrap();
    telegram
        .apply_config(&TelegramSourceConfig {
            enabled: true,
            bot_token: "222:token_b".to_owned(),
            user_id: 2002,
            api_url: Some(mock_b.uri()),
        })
        .unwrap();

    let recorded_versions = Arc::new(Mutex::new(Vec::new()));
    let (_db, handler, _stage_root) = build_test_handler(
        telegram,
        None,
        Arc::new(AtomicUsize::new(1)),
        recorded_versions.clone(),
    )
    .await;

    on_process_media_sources(
        handler,
        ProcessMediaSources {
            source: MediaSource::TgDocument {
                file_id: "doc-1".into(),
                file_name: "batch.json".into(),
            },
            description: None,
            source_context: None,
            channel_post: false,
            reply_to_message_id: Some(7),
            telegram_bot_key: None,
            staged_document_key: None,
        },
    )
    .await
    .unwrap();

    assert_eq!(*recorded_versions.lock().unwrap(), vec![1]);
    mock_a.verify().await;
    mock_b.verify().await;
}

#[tokio::test]
async fn on_process_media_sources_uses_originating_bot_for_queued_tg_document_after_token_switch() {
    let mock_a = MockServer::start().await;
    let mock_b = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/bot111:token_a/GetFile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": {
                "file_id": "doc-a",
                "file_unique_id": "uniq-a",
                "file_size": 31,
                "file_path": "queued_a.json"
            }
        })))
        .expect(1)
        .mount(&mock_a)
        .await;
    Mock::given(method("GET"))
        .and(path("/file/bot111:token_a/queued_a.json"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string(r#"{"commonPath":"/demo","files":[]}"#),
        )
        .expect(1)
        .mount(&mock_a)
        .await;

    Mock::given(method("POST"))
        .and(path("/bot222:token_b/GetFile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": {
                "file_id": "doc-b",
                "file_unique_id": "uniq-b",
                "file_size": 31,
                "file_path": "current_b.json"
            }
        })))
        .expect(1)
        .mount(&mock_b)
        .await;
    Mock::given(method("GET"))
        .and(path("/file/bot222:token_b/current_b.json"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string(r#"{"commonPath":"/demo","files":[]}"#),
        )
        .expect(1)
        .mount(&mock_b)
        .await;

    let telegram = TelegramRuntimeHandle::from_config(&TelegramSourceConfig {
        enabled: true,
        bot_token: "111:token_a".to_owned(),
        user_id: 1001,
        api_url: Some(mock_a.uri()),
    })
    .unwrap();
    telegram
        .apply_config(&TelegramSourceConfig {
            enabled: true,
            bot_token: "222:token_b".to_owned(),
            user_id: 2002,
            api_url: Some(mock_b.uri()),
        })
        .unwrap();

    let recorded_versions = Arc::new(Mutex::new(Vec::new()));
    let (db, handler, _stage_root) = build_test_handler(
        telegram,
        None,
        Arc::new(AtomicUsize::new(1)),
        recorded_versions.clone(),
    )
    .await;

    // 1. Queued document from old poller (token_a) downloads from mock_a
    on_process_media_sources(
        handler.clone(),
        ProcessMediaSources {
            source: MediaSource::TgDocument {
                file_id: "doc-a".into(),
                file_name: "queued_a.json".into(),
            },
            description: None,
            source_context: None,
            channel_post: false,
            reply_to_message_id: Some(7),
            telegram_bot_key: telegram_bot_key("111:token_a"),
            staged_document_key: None,
        },
    )
    .await
    .unwrap();

    // 2. Document from new poller (token_b) downloads from mock_b
    on_process_media_sources(
        handler.clone(),
        ProcessMediaSources {
            source: MediaSource::TgDocument {
                file_id: "doc-b".into(),
                file_name: "current_b.json".into(),
            },
            description: None,
            source_context: None,
            channel_post: false,
            reply_to_message_id: Some(8),
            telegram_bot_key: telegram_bot_key("222:token_b"),
            staged_document_key: None,
        },
    )
    .await
    .unwrap();

    // 3. Unknown originating bot key fails cleanly without hitting mock_a or mock_b
    on_process_media_sources(
        handler,
        ProcessMediaSources {
            source: MediaSource::TgDocument {
                file_id: "doc-x".into(),
                file_name: "unknown.json".into(),
            },
            description: None,
            source_context: None,
            channel_post: false,
            reply_to_message_id: Some(9),
            telegram_bot_key: Some("unknown-bot-key".to_owned()),
            staged_document_key: None,
        },
    )
    .await
    .unwrap();

    assert_eq!(*recorded_versions.lock().unwrap(), vec![1, 1]);
    mock_a.verify().await;
    mock_b.verify().await;

    let pending = SeaOrmEventStore::new(db)
        .list_pending(
            <Message as crate::infrastructure::event_bus::Event>::NAME,
            10,
        )
        .await
        .unwrap();
    assert_eq!(pending.len(), 3);
    assert!(pending[2].payload.contains("JSON/CAS 文件处理失败"));
}

#[tokio::test]
async fn on_process_media_sources_skips_tg_document_when_bot_token_is_cleared() {
    let mock_b = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&mock_b)
        .await;

    let telegram = TelegramRuntimeHandle::from_config(&TelegramSourceConfig {
        enabled: true,
        bot_token: "222:token_b".to_owned(),
        user_id: 2002,
        api_url: Some(mock_b.uri()),
    })
    .unwrap();
    telegram
        .apply_config(&TelegramSourceConfig {
            enabled: true,
            bot_token: String::new(),
            user_id: 2002,
            api_url: Some(mock_b.uri()),
        })
        .unwrap();

    let (db, handler, _stage_root) = build_test_handler(
        telegram,
        None,
        Arc::new(AtomicUsize::new(1)),
        Arc::new(Mutex::new(Vec::new())),
    )
    .await;

    on_process_media_sources(
        handler,
        ProcessMediaSources {
            source: MediaSource::TgDocument {
                file_id: "doc-2".into(),
                file_name: "empty.json".into(),
            },
            description: None,
            source_context: None,
            channel_post: false,
            reply_to_message_id: Some(9),
            telegram_bot_key: None,
            staged_document_key: None,
        },
    )
    .await
    .unwrap();

    mock_b.verify().await;
    let pending = SeaOrmEventStore::new(db)
        .list_pending(
            <Message as crate::infrastructure::event_bus::Event>::NAME,
            10,
        )
        .await
        .unwrap();
    assert_eq!(pending.len(), 1);
    assert!(pending[0].payload.contains("JSON/CAS 文件处理失败"));
}

#[tokio::test]
async fn on_process_media_sources_uses_staged_document_after_restart_without_bot_calls() {
    let mock_a = MockServer::start().await;
    let mock_b = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&mock_a)
        .await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&mock_b)
        .await;

    let stage_root = TempStageRoot::new();
    let stage = TelegramDocumentStage::new(stage_root.path());
    let stage_key = stage
        .write_bytes(br#"{"commonPath":"/demo","files":[]}"#)
        .await
        .unwrap();

    // Fresh handle after simulated restart: only token_b exists in config
    let restarted_telegram = TelegramRuntimeHandle::from_config(&TelegramSourceConfig {
        enabled: true,
        bot_token: "222:token_b".to_owned(),
        user_id: 2002,
        api_url: Some(mock_b.uri()),
    })
    .unwrap();

    let called = Arc::new(AtomicUsize::new(0));
    let called_clone = called.clone();
    #[derive(Clone)]
    struct CountingImporter(Arc<AtomicUsize>);
    #[async_trait::async_trait]
    impl MediaImporter for CountingImporter {
        async fn import_groups(
            &self,
            _groups: Vec<Media>,
            _unmatched: Vec<UnmatchedFile>,
        ) -> AppResult<Vec<ImportedMedia>> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(Vec::new())
        }
    }

    let (db, handler) = build_test_handler_with_custom_importer(
        restarted_telegram,
        None,
        stage.clone(),
        move || CountingImporter(called_clone.clone()),
    )
    .await;

    on_process_media_sources(
        handler,
        ProcessMediaSources {
            source: MediaSource::TgDocument {
                file_id: "doc-a".into(),
                file_name: "queued_a.json".into(),
            },
            description: None,
            source_context: None,
            channel_post: false,
            reply_to_message_id: Some(7),
            telegram_bot_key: telegram_bot_key("111:token_a"),
            staged_document_key: Some(stage_key.clone()),
        },
    )
    .await
    .unwrap();

    assert_eq!(called.load(Ordering::SeqCst), 1);
    assert_eq!(stage.read_bytes(&stage_key).await.unwrap(), None);
    mock_a.verify().await;
    mock_b.verify().await;

    let pending = SeaOrmEventStore::new(db)
        .list_pending(
            <Message as crate::infrastructure::event_bus::Event>::NAME,
            10,
        )
        .await
        .unwrap();
    assert_eq!(pending.len(), 1);
    assert!(pending[0].payload.contains("没有新入库的媒体"));
}

#[tokio::test]
async fn on_process_media_sources_removes_staged_file_on_invalid_json_error() {
    let mock_b = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&mock_b)
        .await;

    let stage_root = TempStageRoot::new();
    let stage = TelegramDocumentStage::new(stage_root.path());
    let stage_key = stage.write_bytes(b"{not-valid-json").await.unwrap();

    let telegram = TelegramRuntimeHandle::from_config(&TelegramSourceConfig {
        enabled: true,
        bot_token: "222:token_b".to_owned(),
        user_id: 2002,
        api_url: Some(mock_b.uri()),
    })
    .unwrap();

    let (db, handler) =
        build_test_handler_with_custom_importer(telegram, None, stage.clone(), || {
            VersionedImporter {
                version: 1,
                recorded: Arc::new(Mutex::new(Vec::new())),
            }
        })
        .await;

    on_process_media_sources(
        handler,
        ProcessMediaSources {
            source: MediaSource::TgDocument {
                file_id: "doc-bad-json".into(),
                file_name: "broken.json".into(),
            },
            description: None,
            source_context: None,
            channel_post: false,
            reply_to_message_id: Some(10),
            telegram_bot_key: telegram_bot_key("111:token_a"),
            staged_document_key: Some(stage_key.clone()),
        },
    )
    .await
    .unwrap();

    assert_eq!(stage.read_bytes(&stage_key).await.unwrap(), None);
    mock_b.verify().await;

    let pending = SeaOrmEventStore::new(db)
        .list_pending(
            <Message as crate::infrastructure::event_bus::Event>::NAME,
            10,
        )
        .await
        .unwrap();
    assert_eq!(pending.len(), 1);
    assert!(pending[0].payload.contains("JSON/CAS 文件处理失败"));
}

#[tokio::test]
async fn on_process_media_sources_preserves_staged_file_on_retryable_process_error_then_removes() {
    #[derive(Clone)]
    struct FailOnceImporter(Arc<AtomicUsize>);

    #[async_trait::async_trait]
    impl MediaImporter for FailOnceImporter {
        async fn import_groups(
            &self,
            _groups: Vec<Media>,
            _unmatched: Vec<UnmatchedFile>,
        ) -> AppResult<Vec<ImportedMedia>> {
            if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
                Err(AppError::Network("temporary failure".into(), true))
            } else {
                Ok(Vec::new())
            }
        }
    }

    let stage_root = TempStageRoot::new();
    let stage = TelegramDocumentStage::new(stage_root.path());
    let stage_key = stage
        .write_bytes(br#"{"commonPath":"/demo","files":[]}"#)
        .await
        .unwrap();

    let telegram = TelegramRuntimeHandle::from_config(&TelegramSourceConfig::default()).unwrap();
    let attempts = Arc::new(AtomicUsize::new(0));
    let attempts_clone = attempts.clone();
    let (db, handler) =
        build_test_handler_with_custom_importer(telegram, None, stage.clone(), move || {
            FailOnceImporter(attempts_clone.clone())
        })
        .await;

    let payload = ProcessMediaSources {
        source: MediaSource::TgDocument {
            file_id: "doc-retry".into(),
            file_name: "retry.json".into(),
        },
        description: None,
        source_context: None,
        channel_post: false,
        reply_to_message_id: Some(11),
        telegram_bot_key: None,
        staged_document_key: Some(stage_key.clone()),
    };

    let err = on_process_media_sources(handler.clone(), payload.clone())
        .await
        .unwrap_err();
    assert!(err.is_retryable());
    assert!(
        stage.read_bytes(&stage_key).await.unwrap().is_some(),
        "staged document must remain on disk across retryable processing errors"
    );

    on_process_media_sources(handler, payload).await.unwrap();
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert_eq!(stage.read_bytes(&stage_key).await.unwrap(), None);

    let pending = SeaOrmEventStore::new(db)
        .list_pending(
            <Message as crate::infrastructure::event_bus::Event>::NAME,
            10,
        )
        .await
        .unwrap();
    assert_eq!(pending.len(), 1);
    assert!(pending[0].payload.contains("没有新入库的媒体"));
}

#[tokio::test]
async fn on_process_media_sources_rejects_invalid_staged_key_without_calling_bot() {
    let mock_b = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&mock_b)
        .await;

    let telegram = TelegramRuntimeHandle::from_config(&TelegramSourceConfig {
        enabled: true,
        bot_token: "222:token_b".to_owned(),
        user_id: 2002,
        api_url: Some(mock_b.uri()),
    })
    .unwrap();

    let (db, handler, _stage_root) = build_test_handler(
        telegram,
        None,
        Arc::new(AtomicUsize::new(1)),
        Arc::new(Mutex::new(Vec::new())),
    )
    .await;

    on_process_media_sources(
        handler,
        ProcessMediaSources {
            source: MediaSource::TgDocument {
                file_id: "doc-x".into(),
                file_name: "escape.json".into(),
            },
            description: None,
            source_context: None,
            channel_post: false,
            reply_to_message_id: Some(12),
            telegram_bot_key: telegram_bot_key("222:token_b"),
            staged_document_key: Some("../escape.bin".to_owned()),
        },
    )
    .await
    .unwrap();

    mock_b.verify().await;
    let pending = SeaOrmEventStore::new(db)
        .list_pending(
            <Message as crate::infrastructure::event_bus::Event>::NAME,
            10,
        )
        .await
        .unwrap();
    assert_eq!(pending.len(), 1);
    assert!(pending[0].payload.contains("JSON/CAS 文件处理失败"));
}

#[tokio::test]
async fn on_process_media_sources_missing_staged_file_falls_back_to_origin_bot_only() {
    let mock_a = MockServer::start().await;
    let mock_b = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/bot111:token_a/GetFile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": {
                "file_id": "doc-a",
                "file_unique_id": "uniq-a",
                "file_size": 31,
                "file_path": "fallback_a.json"
            }
        })))
        .expect(1)
        .mount(&mock_a)
        .await;
    Mock::given(method("GET"))
        .and(path("/file/bot111:token_a/fallback_a.json"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string(r#"{"commonPath":"/demo","files":[]}"#),
        )
        .expect(1)
        .mount(&mock_a)
        .await;

    Mock::given(any())
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&mock_b)
        .await;

    // Case 1: in-process hot-reload retains token_a -> falls back to mock_a when stage file is absent
    let telegram_retained = TelegramRuntimeHandle::from_config(&TelegramSourceConfig {
        enabled: true,
        bot_token: "111:token_a".to_owned(),
        user_id: 1001,
        api_url: Some(mock_a.uri()),
    })
    .unwrap();
    telegram_retained
        .apply_config(&TelegramSourceConfig {
            enabled: true,
            bot_token: "222:token_b".to_owned(),
            user_id: 2002,
            api_url: Some(mock_b.uri()),
        })
        .unwrap();

    let recorded_versions = Arc::new(Mutex::new(Vec::new()));
    let (_db1, handler1, _stage_root1) = build_test_handler(
        telegram_retained,
        None,
        Arc::new(AtomicUsize::new(1)),
        recorded_versions.clone(),
    )
    .await;

    on_process_media_sources(
        handler1,
        ProcessMediaSources {
            source: MediaSource::TgDocument {
                file_id: "doc-a".into(),
                file_name: "fallback_a.json".into(),
            },
            description: None,
            source_context: None,
            channel_post: false,
            reply_to_message_id: Some(13),
            telegram_bot_key: telegram_bot_key("111:token_a"),
            staged_document_key: Some("tgdoc-missing-1.bin".to_owned()),
        },
    )
    .await
    .unwrap();
    assert_eq!(*recorded_versions.lock().unwrap(), vec![1]);

    // Case 2: restarted runtime lacks token_a and stage file is absent -> skips cleanly without calling mock_b
    let telegram_restarted = TelegramRuntimeHandle::from_config(&TelegramSourceConfig {
        enabled: true,
        bot_token: "222:token_b".to_owned(),
        user_id: 2002,
        api_url: Some(mock_b.uri()),
    })
    .unwrap();
    let (db2, handler2, _stage_root2) = build_test_handler(
        telegram_restarted,
        None,
        Arc::new(AtomicUsize::new(1)),
        Arc::new(Mutex::new(Vec::new())),
    )
    .await;

    on_process_media_sources(
        handler2,
        ProcessMediaSources {
            source: MediaSource::TgDocument {
                file_id: "doc-a".into(),
                file_name: "missing_after_restart.json".into(),
            },
            description: None,
            source_context: None,
            channel_post: false,
            reply_to_message_id: Some(14),
            telegram_bot_key: telegram_bot_key("111:token_a"),
            staged_document_key: Some("tgdoc-missing-2.bin".to_owned()),
        },
    )
    .await
    .unwrap();

    mock_a.verify().await;
    mock_b.verify().await;
    let pending2 = SeaOrmEventStore::new(db2)
        .list_pending(
            <Message as crate::infrastructure::event_bus::Event>::NAME,
            10,
        )
        .await
        .unwrap();
    assert_eq!(pending2.len(), 1);
    assert!(pending2[0].payload.contains("JSON/CAS 文件处理失败"));
}
