use super::{
    BotRuntime, BotRuntimeArgs, NO_VALID_MEDIA_SOURCE_MESSAGE, SourceHandling,
    TelegramDocumentStage, TelegramRuntimeHandle, TelegramRuntimeSnapshot, decide_source_handling,
    import_start_message,
};
use crate::interface::{
    cli::config::{AppConfig, SourcesConfig, TelegramSourceConfig},
    config_coordinator::{ConfigReloadHandler, EditableSection},
    telegram::file_index::{MediaSource, extract_media_sources},
};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use teloxide::types::{Message, UserId};

static MOD_TEST_STAGE_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempStageRoot {
    path: PathBuf,
}

impl TempStageRoot {
    fn new() -> Self {
        let idx = MOD_TEST_STAGE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "bigbrother-mod-stage-test-{}-{idx}",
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

#[test]
fn import_start_message_is_specific_for_single_share_url() {
    let message = import_start_message(&[MediaSource::ShareUrl(
        "https://115.com/s/share-id?rc=abc".to_string(),
    )]);

    assert_eq!(message, "开始处理分享: https://115.com/s/share-id?rc=abc");
}

#[test]
fn import_start_message_summarizes_multiple_media_sources() {
    let message = import_start_message(&[
        MediaSource::ShareUrl("https://115.com/s/share-id?rc=abc".to_string()),
        MediaSource::Fslink("123FSLinkV2$aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa#100#movie.mkv".into()),
    ]);

    assert_eq!(message, "发现 2 个有效来源，开始处理");
}

#[test]
fn private_message_without_media_sources_replies_once_with_supported_input_hint() {
    assert_eq!(
        decide_source_handling(false, &[]),
        SourceHandling::NotifyNoValidMediaSource
    );
    assert_eq!(
        NO_VALID_MEDIA_SOURCE_MESSAGE,
        "未发现有效分享链接，仅支持 Pan123、115 分享链接，或 fslink、.json/.cas 文件"
    );
}

#[test]
fn channel_post_without_media_sources_is_silently_ignored() {
    assert_eq!(decide_source_handling(true, &[]), SourceHandling::Ignore);
}

#[test]
fn pan189_urls_are_ignored_in_channels_and_rejected_in_private_messages() {
    for url in [
        "https://cloud.189.cn/t/share189",
        "https://cloud.189.cn/web/share?code=share189",
    ] {
        let sources = extract_media_sources(&private_text_message(url));
        assert!(sources.is_empty(), "expected no media sources for {url}");
        assert_eq!(
            decide_source_handling(true, &sources),
            SourceHandling::Ignore
        );
        assert_eq!(
            decide_source_handling(false, &sources),
            SourceHandling::NotifyNoValidMediaSource
        );
    }
}

fn private_text_message(text: &str) -> Message {
    serde_json::from_value(json!({
        "message_id": 1,
        "date": 1_700_000_000,
        "chat": {
            "id": 42,
            "type": "private"
        },
        "text": text
    }))
    .unwrap()
}

#[test]
fn former_slash_commands_are_treated_as_plain_text_without_media_sources() {
    for text in ["/help", "/delete_media foo"] {
        let sources = extract_media_sources(&private_text_message(text));
        assert!(sources.is_empty(), "{text}");
        assert_eq!(
            decide_source_handling(false, &sources),
            SourceHandling::NotifyNoValidMediaSource,
            "{text}"
        );
    }
}

#[test]
fn mixed_supported_and_unsupported_inputs_only_process_supported_sources() {
    let msg = private_text_message(
        "https://115.com/s/share-id?rc=abc\nhttps://www.themoviedb.org/tv/314784",
    );

    let sources = extract_media_sources(&msg);
    let handling = decide_source_handling(false, &sources);

    assert_eq!(
        sources,
        vec![MediaSource::ShareUrl(
            "https://115.com/s/share-id?rc=abc".to_string()
        )]
    );
    assert_eq!(
        handling,
        SourceHandling::Process {
            confirm: "开始处理分享: https://115.com/s/share-id?rc=abc".to_string()
        }
    );
}

#[test]
fn runtime_snapshot_validates_user_id_and_api_url_even_when_token_is_empty() {
    let bad_user = TelegramSourceConfig {
        enabled: true,
        bot_token: String::new(),
        user_id: -1,
        api_url: None,
    };
    let err = TelegramRuntimeSnapshot::from_config(&bad_user)
        .err()
        .expect("negative user_id should fail");
    assert!(err.to_string().contains("invalid telegram user id"));

    let bad_url = TelegramSourceConfig {
        enabled: true,
        bot_token: String::new(),
        user_id: 0,
        api_url: Some("localhost:8081".to_owned()),
    };
    let err = TelegramRuntimeSnapshot::from_config(&bad_url)
        .err()
        .expect("non-http api_url should fail");
    assert!(err.to_string().contains("invalid telegram api_url"));
    assert!(err.to_string().contains("localhost:8081"));

    let empty_ok = TelegramSourceConfig {
        enabled: true,
        bot_token: "   ".to_owned(),
        user_id: 42,
        api_url: Some("http://127.0.0.1:8081".to_owned()),
    };
    let snapshot = TelegramRuntimeSnapshot::from_config(&empty_ok).unwrap();
    assert!(snapshot.bot().is_none());
    assert!(snapshot.polling_bot().is_none());
    assert_eq!(snapshot.authorized_user_id(), UserId(42));
    assert!(snapshot.sender_target().is_none());

    // enabled=false retains bot()/sender_target() for outbound reuse but disables polling_bot()
    let disabled_polling = TelegramSourceConfig {
        enabled: false,
        bot_token: "123456:token_disabled".to_owned(),
        user_id: 42,
        api_url: Some("http://127.0.0.1:8081".to_owned()),
    };
    let disabled_snap = TelegramRuntimeSnapshot::from_config(&disabled_polling).unwrap();
    assert!(disabled_snap.bot().is_some());
    assert!(disabled_snap.polling_bot().is_none());
    assert!(disabled_snap.sender_target().is_some());
}

#[tokio::test]
async fn runtime_handle_apply_config_and_reload_handler_update_snapshots_atomically() {
    let initial = TelegramSourceConfig::default();
    let handle = TelegramRuntimeHandle::from_config(&initial).unwrap();
    assert!(handle.bot_for_origin(None).is_none());
    assert_eq!(handle.authorized_user_id(), UserId(0));
    assert!(handle.sender_target().is_none());

    // Equivalent config does not trigger modification
    assert!(
        !handle
            .apply_config(&TelegramSourceConfig::default())
            .unwrap()
    );

    // Updating non-telegram section leaves telegram unchanged
    let prev_app = AppConfig::default();
    let next_app = AppConfig {
        sources: SourcesConfig {
            telegram: TelegramSourceConfig {
                enabled: true,
                bot_token: "123456:token_a".to_owned(),
                user_id: 1001,
                api_url: Some("http://127.0.0.1:9001".to_owned()),
            },
            ..Default::default()
        },
        ..Default::default()
    };
    handle
        .on_section_updated(EditableSection::MediaLocal, &prev_app, &next_app)
        .await;
    assert!(handle.bot_for_origin(None).is_none());

    // Updating SourcesTelegram section refreshes bot, user_id, and api_url
    handle
        .on_section_updated(EditableSection::SourcesTelegram, &prev_app, &next_app)
        .await;
    let (bot, uid) = handle.sender_target().unwrap();
    assert_eq!(uid, 1001);
    assert_eq!(bot.token(), "123456:token_a");
    assert_eq!(bot.api_url().as_str(), "http://127.0.0.1:9001/");
    assert_eq!(handle.authorized_user_id(), UserId(1001));

    // Re-applying equivalent URL with trailing slash is a no-op
    assert!(
        !handle
            .apply_config(&TelegramSourceConfig {
                enabled: true,
                bot_token: " 123456:token_a ".to_owned(),
                user_id: 1001,
                api_url: Some("http://127.0.0.1:9001/".to_owned()),
            })
            .unwrap()
    );

    // Clearing bot_token returns runtime handle to idle snapshot
    assert!(
        handle
            .apply_config(&TelegramSourceConfig {
                enabled: true,
                bot_token: String::new(),
                user_id: 1001,
                api_url: Some("http://127.0.0.1:9001".to_owned()),
            })
            .unwrap()
    );
    assert!(handle.bot_for_origin(None).is_none());
    assert!(handle.sender_target().is_none());
    assert_eq!(handle.authorized_user_id(), UserId(1001));
}

#[test]
fn runtime_handle_retains_origin_bots_across_token_switches_and_purges_on_clear() {
    let key_a = super::telegram_bot_key("111:token_a").unwrap();
    let key_b = super::telegram_bot_key("222:token_b").unwrap();
    assert_ne!(key_a, key_b);
    assert!(!key_a.contains("token_a"));
    assert!(super::telegram_bot_key("   ").is_none());

    let handle = TelegramRuntimeHandle::from_config(&TelegramSourceConfig {
        enabled: true,
        bot_token: "111:token_a".to_owned(),
        user_id: 1001,
        api_url: Some("http://127.0.0.1:9001".to_owned()),
    })
    .unwrap();

    handle
        .apply_config(&TelegramSourceConfig {
            enabled: true,
            bot_token: "222:token_b".to_owned(),
            user_id: 2002,
            api_url: Some("http://127.0.0.1:9002".to_owned()),
        })
        .unwrap();

    let bot_a = handle.bot_for_origin(Some(&key_a)).unwrap();
    assert_eq!(bot_a.token(), "111:token_a");
    assert_eq!(bot_a.api_url().as_str(), "http://127.0.0.1:9001/");

    let bot_b = handle.bot_for_origin(Some(&key_b)).unwrap();
    assert_eq!(bot_b.token(), "222:token_b");
    assert_eq!(bot_b.api_url().as_str(), "http://127.0.0.1:9002/");
    assert_eq!(handle.bot_for_origin(None).unwrap().token(), "222:token_b");
    assert!(handle.bot_for_origin(Some("missing-key")).is_none());

    // Updating api_url for the same token replaces its retained bot in-place
    handle
        .apply_config(&TelegramSourceConfig {
            enabled: true,
            bot_token: "222:token_b".to_owned(),
            user_id: 2002,
            api_url: Some("http://127.0.0.1:9003".to_owned()),
        })
        .unwrap();
    assert_eq!(
        handle
            .bot_for_origin(Some(&key_b))
            .unwrap()
            .api_url()
            .as_str(),
        "http://127.0.0.1:9003/"
    );

    // Bounded retention evicts oldest beyond MAX_RETAINED_BOTS
    for idx in 0..super::MAX_RETAINED_BOTS {
        handle
            .apply_config(&TelegramSourceConfig {
                enabled: true,
                bot_token: format!("{idx}:token_{idx}"),
                user_id: 2002,
                api_url: Some("http://127.0.0.1:9004".to_owned()),
            })
            .unwrap();
    }
    assert!(handle.bot_for_origin(Some(&key_a)).is_none());

    // Clearing bot_token purges all retained bots
    handle
        .apply_config(&TelegramSourceConfig {
            enabled: true,
            bot_token: String::new(),
            user_id: 2002,
            api_url: Some("http://127.0.0.1:9004".to_owned()),
        })
        .unwrap();
    assert!(handle.bot_for_origin(None).is_none());
    let last_key = super::telegram_bot_key(&format!(
        "{}:token_{}",
        super::MAX_RETAINED_BOTS - 1,
        super::MAX_RETAINED_BOTS - 1
    ))
    .unwrap();
    assert!(handle.bot_for_origin(Some(&last_key)).is_none());
}

#[tokio::test]
async fn run_does_not_panic_and_retries_on_network_failure() {
    use sea_orm_migration::MigratorTrait;

    let mut options = sea_orm::ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false);
    let db = sea_orm::Database::connect(options).await.unwrap();
    crate::migration::Migrator::up(&db, None).await.unwrap();
    let event_bus = crate::infrastructure::event_bus::EventBus::new(db);
    let notify_service =
        crate::infrastructure::event::publisher::EventBusPublisher::new(event_bus.clone());
    let stage_root = TempStageRoot::new();
    let bot = teloxide::Bot::new("123456:dummy_token")
        .set_api_url(reqwest::Url::parse("http://127.0.0.1:1/").unwrap());
    let runtime = BotRuntime::new(BotRuntimeArgs {
        telegram: TelegramRuntimeHandle::from_bot_for_test(bot.clone(), 123),
        notify_service,
        event_bus: std::sync::Arc::new(event_bus),
        document_stage: TelegramDocumentStage::new(stage_root.path()),
        delete_media_factory: None,
    });

    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

    let handle = tokio::spawn(async move {
        super::run_session_with_retry(
            bot,
            runtime,
            shutdown_rx,
            std::time::Duration::from_millis(30),
            std::time::Duration::from_millis(200),
        )
        .await;
    });

    // Let it attempt multiple retries in the background
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    // Verify task did not panic or exit prematurely
    assert!(
        !handle.is_finished(),
        "telegram task should keep retrying in background"
    );

    // Now trigger shutdown signal
    shutdown_tx.send(true).unwrap();

    // The task should stop cleanly within 500ms
    let join_res = tokio::time::timeout(std::time::Duration::from_millis(500), handle)
        .await
        .expect("telegram task should stop cleanly on shutdown signal");

    assert!(
        join_res.is_ok(),
        "telegram task should exit cleanly without panic"
    );
}

#[tokio::test]
async fn run_deletes_configured_webhook_before_polling() {
    use sea_orm_migration::MigratorTrait;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };

    let mut options = sea_orm::ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false);
    let db = sea_orm::Database::connect(options).await.unwrap();
    crate::migration::Migrator::up(&db, None).await.unwrap();
    let event_bus = crate::infrastructure::event_bus::EventBus::new(db);
    let notify_service =
        crate::infrastructure::event::publisher::EventBusPublisher::new(event_bus.clone());

    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/bot123456:dummy_token/GetWebhookInfo"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": {
                "url": "https://example.com/webhook",
                "has_custom_certificate": false,
                "pending_update_count": 0
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/bot123456:dummy_token/DeleteWebhook"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": true,
            "description": "Webhook was deleted"
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/bot123456:dummy_token/GetMe"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": {
                "id": 123456,
                "is_bot": true,
                "first_name": "Test Bot",
                "username": "test_bot",
                "can_join_groups": true,
                "can_read_all_group_messages": false,
                "supports_inline_queries": false,
                "has_main_web_app": false
            }
        })))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/bot123456:dummy_token/GetUpdates"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": []
        })))
        .mount(&server)
        .await;

    let stage_root = TempStageRoot::new();
    let bot = teloxide::Bot::new("123456:dummy_token")
        .set_api_url(reqwest::Url::parse(&format!("{}/", server.uri())).unwrap());
    let runtime = BotRuntime::new(BotRuntimeArgs {
        telegram: TelegramRuntimeHandle::from_bot_for_test(bot.clone(), 123),
        notify_service,
        event_bus: std::sync::Arc::new(event_bus),
        document_stage: TelegramDocumentStage::new(stage_root.path()),
        delete_media_factory: None,
    });

    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

    let handle = tokio::spawn(async move {
        super::run_session_with_retry(
            bot,
            runtime,
            shutdown_rx,
            std::time::Duration::from_millis(30),
            std::time::Duration::from_millis(200),
        )
        .await;
    });

    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    shutdown_tx.send(true).unwrap();
    let _ = tokio::time::timeout(std::time::Duration::from_millis(500), handle).await;

    server.verify().await;
}

#[tokio::test]
async fn run_shutdown_cancels_in_flight_stalled_request_promptly() {
    use sea_orm_migration::MigratorTrait;

    let mut options = sea_orm::ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false);
    let db = sea_orm::Database::connect(options).await.unwrap();
    crate::migration::Migrator::up(&db, None).await.unwrap();
    let event_bus = crate::infrastructure::event_bus::EventBus::new(db);
    let notify_service =
        crate::infrastructure::event::publisher::EventBusPublisher::new(event_bus.clone());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let stall_server = tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                use tokio::io::AsyncReadExt;
                let mut buf = [0u8; 1024];
                while let Ok(n) = socket.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                }
            });
        }
    });

    let stage_root = TempStageRoot::new();
    let bot = teloxide::Bot::new("123456:dummy_token")
        .set_api_url(reqwest::Url::parse(&format!("http://{addr}/")).unwrap());
    let runtime = BotRuntime::new(BotRuntimeArgs {
        telegram: TelegramRuntimeHandle::from_bot_for_test(bot.clone(), 123),
        notify_service,
        event_bus: std::sync::Arc::new(event_bus),
        document_stage: TelegramDocumentStage::new(stage_root.path()),
        delete_media_factory: None,
    });

    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

    let handle = tokio::spawn(async move {
        super::run_session_with_retry(
            bot,
            runtime,
            shutdown_rx,
            std::time::Duration::from_millis(30),
            std::time::Duration::from_millis(200),
        )
        .await;
    });

    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(
        !handle.is_finished(),
        "telegram task should be in-flight/stalled"
    );

    shutdown_tx.send(true).unwrap();

    let join_res = tokio::time::timeout(std::time::Duration::from_millis(500), handle)
        .await
        .expect("telegram task should cancel in-flight stalled request promptly on shutdown");

    assert!(join_res.is_ok(), "telegram task should exit cleanly");
    stall_server.abort();
}

#[tokio::test]
async fn run_stays_idle_without_polling_when_bot_token_is_empty() {
    use sea_orm_migration::MigratorTrait;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::any};

    for empty_token in ["", "   "] {
        let mut options = sea_orm::ConnectOptions::new("sqlite::memory:");
        options.sqlx_logging(false);
        let db = sea_orm::Database::connect(options).await.unwrap();
        crate::migration::Migrator::up(&db, None).await.unwrap();
        let event_bus = crate::infrastructure::event_bus::EventBus::new(db);
        let notify_service =
            crate::infrastructure::event::publisher::EventBusPublisher::new(event_bus.clone());

        let server = MockServer::start().await;
        Mock::given(any())
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&server)
            .await;

        let stage_root = TempStageRoot::new();
        let bot = teloxide::Bot::new(empty_token)
            .set_api_url(reqwest::Url::parse(&format!("{}/", server.uri())).unwrap());
        let runtime = BotRuntime::new(BotRuntimeArgs {
            telegram: TelegramRuntimeHandle::from_bot_for_test(bot.clone(), 123),
            notify_service,
            event_bus: std::sync::Arc::new(event_bus),
            document_stage: TelegramDocumentStage::new(stage_root.path()),
            delete_media_factory: None,
        });

        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

        let handle = tokio::spawn(async move {
            super::run_managed_with_options(
                runtime,
                shutdown_rx,
                std::time::Duration::from_millis(20),
                std::time::Duration::from_millis(200),
            )
            .await;
        });

        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        assert!(
            !handle.is_finished(),
            "idle telegram task should remain alive until shutdown"
        );

        shutdown_tx.send(true).unwrap();

        let join_res = tokio::time::timeout(std::time::Duration::from_millis(500), handle)
            .await
            .expect("idle telegram task should stop cleanly on shutdown");
        assert!(join_res.is_ok(), "idle telegram task should exit cleanly");

        server.verify().await;
    }
}

async fn test_bot_runtime(
    config: &TelegramSourceConfig,
) -> (TelegramRuntimeHandle, BotRuntime, TempStageRoot) {
    use sea_orm_migration::MigratorTrait;

    let mut options = sea_orm::ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false);
    let db = sea_orm::Database::connect(options).await.unwrap();
    crate::migration::Migrator::up(&db, None).await.unwrap();
    let event_bus = crate::infrastructure::event_bus::EventBus::new(db);
    let notify_service =
        crate::infrastructure::event::publisher::EventBusPublisher::new(event_bus.clone());
    let handle = TelegramRuntimeHandle::from_config(config).unwrap();
    let stage_root = TempStageRoot::new();
    let runtime = BotRuntime::new(BotRuntimeArgs {
        telegram: handle.clone(),
        notify_service,
        event_bus: std::sync::Arc::new(event_bus),
        document_stage: TelegramDocumentStage::new(stage_root.path()),
        delete_media_factory: None,
    });
    (handle, runtime, stage_root)
}

async fn mount_basic_telegram_mock(
    server: &wiremock::MockServer,
    token: &str,
    poll_delay: std::time::Duration,
) -> (
    std::sync::Arc<tokio::sync::Notify>,
    std::sync::Arc<tokio::sync::Notify>,
) {
    use std::sync::Arc;
    use tokio::sync::Notify;
    use wiremock::{
        Mock, Request, Respond, ResponseTemplate,
        matchers::{method, path},
    };

    struct GetMeResponder(Arc<Notify>);
    impl Respond for GetMeResponder {
        fn respond(&self, _request: &Request) -> ResponseTemplate {
            self.0.notify_waiters();
            ResponseTemplate::new(200).set_body_json(json!({
                "ok": true,
                "result": {
                    "id": 123456,
                    "is_bot": true,
                    "first_name": "Test Bot",
                    "username": "test_bot",
                    "can_join_groups": true,
                    "can_read_all_group_messages": false,
                    "supports_inline_queries": false,
                    "has_main_web_app": false
                }
            }))
        }
    }

    struct GetUpdatesResponder {
        polled: Arc<Notify>,
        delay: std::time::Duration,
    }
    impl Respond for GetUpdatesResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let is_graceful_ack = serde_json::from_slice::<serde_json::Value>(&request.body)
                .ok()
                .and_then(|v| v.get("timeout").and_then(|t| t.as_u64()))
                == Some(0);
            if is_graceful_ack {
                return ResponseTemplate::new(200).set_body_json(json!({
                    "ok": true,
                    "result": []
                }));
            }
            self.polled.notify_waiters();
            ResponseTemplate::new(200)
                .set_delay(self.delay)
                .set_body_json(json!({
                    "ok": true,
                    "result": []
                }))
        }
    }

    let get_me_notify = Arc::new(Notify::new());
    let poll_notify = Arc::new(Notify::new());

    Mock::given(method("POST"))
        .and(path(format!("/bot{token}/GetWebhookInfo")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "result": {
                "url": "",
                "has_custom_certificate": false,
                "pending_update_count": 0
            }
        })))
        .mount(server)
        .await;

    Mock::given(method("POST"))
        .and(path(format!("/bot{token}/GetMe")))
        .respond_with(GetMeResponder(get_me_notify.clone()))
        .mount(server)
        .await;

    Mock::given(method("POST"))
        .and(path(format!("/bot{token}/GetUpdates")))
        .respond_with(GetUpdatesResponder {
            polled: poll_notify.clone(),
            delay: poll_delay,
        })
        .mount(server)
        .await;

    (get_me_notify, poll_notify)
}

#[tokio::test]
async fn managed_runtime_idle_then_starts_reloads_and_returns_to_idle() {
    use std::time::Duration;
    use wiremock::MockServer;

    let mock_a = MockServer::start().await;
    let mock_b = MockServer::start().await;
    let (_me_a, poll_a) =
        mount_basic_telegram_mock(&mock_a, "111:token_a", Duration::from_millis(20)).await;
    let (_me_b, poll_b) =
        mount_basic_telegram_mock(&mock_b, "222:token_b", Duration::from_millis(20)).await;

    let (handle, runtime, _stage_root) = test_bot_runtime(&TelegramSourceConfig::default()).await;
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let task = tokio::spawn(async move {
        super::run_managed_with_options(
            runtime,
            shutdown_rx,
            Duration::from_millis(25),
            Duration::from_millis(400),
        )
        .await;
    });

    // Empty start stays idle without polling
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(mock_a.received_requests().await.unwrap().is_empty());
    assert!(mock_b.received_requests().await.unwrap().is_empty());

    // Non-empty token with enabled=false also stays idle without polling
    handle
        .apply_config(&TelegramSourceConfig {
            enabled: false,
            bot_token: "111:token_a".to_owned(),
            user_id: 1001,
            api_url: Some(mock_a.uri()),
        })
        .unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(mock_a.received_requests().await.unwrap().is_empty());
    assert!(handle.bot_for_origin(None).is_some());

    // Saving enabled=true launches polling on mock_a
    handle
        .apply_config(&TelegramSourceConfig {
            enabled: true,
            bot_token: "111:token_a".to_owned(),
            user_id: 1001,
            api_url: Some(mock_a.uri()),
        })
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), poll_a.notified())
        .await
        .expect("mock_a should start polling");

    // Switching to token_b stops mock_a and launches mock_b
    handle
        .apply_config(&TelegramSourceConfig {
            enabled: true,
            bot_token: "222:token_b".to_owned(),
            user_id: 2002,
            api_url: Some(mock_b.uri()),
        })
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), poll_b.notified())
        .await
        .expect("mock_b should start polling");

    tokio::time::sleep(Duration::from_millis(60)).await;
    let count_a = mock_a.received_requests().await.unwrap().len();
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(
        mock_a.received_requests().await.unwrap().len(),
        count_a,
        "mock_a should receive no further requests after reload"
    );

    // Clearing bot_token stops mock_b and returns to idle standby
    handle
        .apply_config(&TelegramSourceConfig {
            enabled: true,
            bot_token: String::new(),
            user_id: 2002,
            api_url: Some(mock_b.uri()),
        })
        .unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;
    let count_b = mock_b.received_requests().await.unwrap().len();
    tokio::time::sleep(Duration::from_millis(140)).await;
    assert_eq!(
        mock_b.received_requests().await.unwrap().len(),
        count_b,
        "mock_b should stop polling after token clear"
    );
    assert!(!task.is_finished());

    shutdown_tx.send(true).unwrap();
    tokio::time::timeout(Duration::from_millis(500), task)
        .await
        .expect("managed telegram task should shut down cleanly")
        .unwrap();
}

#[tokio::test]
async fn managed_runtime_forces_abort_when_old_poller_stalls_during_graceful_shutdown() {
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::Notify;
    use wiremock::{
        Mock, MockServer, Request, Respond, ResponseTemplate,
        matchers::{method, path},
    };

    struct StalledPollResponder(Arc<Notify>);
    impl Respond for StalledPollResponder {
        fn respond(&self, _request: &Request) -> ResponseTemplate {
            self.0.notify_waiters();
            ResponseTemplate::new(200)
                .set_delay(Duration::from_secs(10))
                .set_body_json(json!({ "ok": true, "result": [] }))
        }
    }

    let mock_stalled = MockServer::start().await;
    let stalled_entered = Arc::new(Notify::new());
    Mock::given(method("POST"))
        .and(path("/bot111:stalled/GetWebhookInfo"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "result": { "url": "", "has_custom_certificate": false, "pending_update_count": 0 }
        })))
        .mount(&mock_stalled)
        .await;
    Mock::given(method("POST"))
        .and(path("/bot111:stalled/GetMe"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "result": {
                "id": 111,
                "is_bot": true,
                "first_name": "Stalled",
                "username": "stalled_bot",
                "can_join_groups": true,
                "can_read_all_group_messages": false,
                "supports_inline_queries": false,
                "has_main_web_app": false
            }
        })))
        .mount(&mock_stalled)
        .await;
    Mock::given(method("POST"))
        .and(path("/bot111:stalled/GetUpdates"))
        .respond_with(StalledPollResponder(stalled_entered.clone()))
        .mount(&mock_stalled)
        .await;

    let mock_new = MockServer::start().await;
    let (_new_me, new_poll) =
        mount_basic_telegram_mock(&mock_new, "222:fresh", Duration::from_millis(20)).await;

    let (handle, runtime, _stage_root) = test_bot_runtime(&TelegramSourceConfig {
        enabled: true,
        bot_token: "111:stalled".to_owned(),
        user_id: 1001,
        api_url: Some(mock_stalled.uri()),
    })
    .await;

    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let task = tokio::spawn(async move {
        super::run_managed_with_options(
            runtime,
            shutdown_rx,
            Duration::from_millis(25),
            Duration::from_millis(150),
        )
        .await;
    });

    tokio::time::timeout(Duration::from_secs(2), stalled_entered.notified())
        .await
        .expect("old poller should enter stalled GetUpdates");

    handle
        .apply_config(&TelegramSourceConfig {
            enabled: true,
            bot_token: "222:fresh".to_owned(),
            user_id: 2002,
            api_url: Some(mock_new.uri()),
        })
        .unwrap();

    tokio::time::timeout(Duration::from_secs(2), new_poll.notified())
        .await
        .expect("managed runtime should abort stalled poller after timeout and start new poller");

    shutdown_tx.send(true).unwrap();
    tokio::time::timeout(Duration::from_millis(500), task)
        .await
        .expect("managed runtime should shut down cleanly")
        .unwrap();
}

#[tokio::test]
async fn managed_runtime_replaces_retry_backoff_immediately_on_config_update() {
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::Notify;
    use wiremock::{
        Mock, MockServer, Request, Respond, ResponseTemplate,
        matchers::{method, path},
    };

    struct FailGetMeResponder(Arc<Notify>);
    impl Respond for FailGetMeResponder {
        fn respond(&self, _request: &Request) -> ResponseTemplate {
            self.0.notify_waiters();
            ResponseTemplate::new(500).set_body_json(json!({
                "ok": false,
                "error_code": 500,
                "description": "upstream error"
            }))
        }
    }

    let mock_fail = MockServer::start().await;
    let fail_get_me = Arc::new(Notify::new());
    Mock::given(method("POST"))
        .and(path("/bot111:dead/GetWebhookInfo"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "result": { "url": "", "has_custom_certificate": false, "pending_update_count": 0 }
        })))
        .mount(&mock_fail)
        .await;
    Mock::given(method("POST"))
        .and(path("/bot111:dead/GetMe"))
        .respond_with(FailGetMeResponder(fail_get_me.clone()))
        .mount(&mock_fail)
        .await;

    let mock_ok = MockServer::start().await;
    let (ok_me, _ok_poll) =
        mount_basic_telegram_mock(&mock_ok, "222:ok", Duration::from_millis(20)).await;

    let (handle, runtime, _stage_root) = test_bot_runtime(&TelegramSourceConfig {
        enabled: true,
        bot_token: "111:dead".to_owned(),
        user_id: 1001,
        api_url: Some(mock_fail.uri()),
    })
    .await;

    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let task = tokio::spawn(async move {
        super::run_managed_with_options(
            runtime,
            shutdown_rx,
            Duration::from_secs(30),
            Duration::from_millis(200),
        )
        .await;
    });

    // Wait until GetMe actually failed so the session enters the 30s retry backoff
    tokio::time::timeout(Duration::from_secs(2), fail_get_me.notified())
        .await
        .expect("initial session should attempt GetMe against mock_fail");
    tokio::time::sleep(Duration::from_millis(20)).await;

    handle
        .apply_config(&TelegramSourceConfig {
            enabled: true,
            bot_token: "222:ok".to_owned(),
            user_id: 2002,
            api_url: Some(mock_ok.uri()),
        })
        .unwrap();

    tokio::time::timeout(Duration::from_secs(1), ok_me.notified())
        .await
        .expect("config update should cancel 30s backoff immediately and connect to mock_ok");

    shutdown_tx.send(true).unwrap();
    tokio::time::timeout(Duration::from_millis(500), task)
        .await
        .expect("managed runtime should shut down cleanly")
        .unwrap();
}

async fn test_ingress_env(
    bot_token: &str,
    user_id: i64,
    api_url: String,
) -> (
    sea_orm::DatabaseConnection,
    teloxide::Bot,
    BotRuntime,
    TelegramDocumentStage,
    TempStageRoot,
) {
    use sea_orm_migration::MigratorTrait;

    let mut options = sea_orm::ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false);
    let db = sea_orm::Database::connect(options).await.unwrap();
    crate::migration::Migrator::up(&db, None).await.unwrap();

    let event_bus = crate::infrastructure::event_bus::EventBus::new(db.clone());
    let notify_service =
        crate::infrastructure::event::publisher::EventBusPublisher::new(event_bus.clone());
    let handle = TelegramRuntimeHandle::from_config(&TelegramSourceConfig {
        enabled: true,
        bot_token: bot_token.to_owned(),
        user_id,
        api_url: Some(api_url),
    })
    .unwrap();
    let bot = handle.bot_for_origin(None).unwrap();
    let stage_root = TempStageRoot::new();
    let stage = TelegramDocumentStage::new(stage_root.path());
    let runtime = BotRuntime::new(BotRuntimeArgs {
        telegram: handle,
        notify_service,
        event_bus: std::sync::Arc::new(event_bus),
        document_stage: stage.clone(),
        delete_media_factory: None,
    });
    (db, bot, runtime, stage, stage_root)
}

fn private_document_message(user_id: i64, file_id: &str, file_name: &str) -> Message {
    serde_json::from_value(json!({
        "message_id": 11,
        "date": 1_700_000_000,
        "chat": {
            "id": user_id,
            "type": "private"
        },
        "from": {
            "id": user_id,
            "is_bot": false,
            "first_name": "Operator"
        },
        "document": {
            "file_id": file_id,
            "file_unique_id": format!("uniq-{file_id}"),
            "file_name": file_name,
            "file_size": 31
        }
    }))
    .unwrap()
}

fn channel_document_message(file_id: &str, file_name: &str) -> Message {
    serde_json::from_value(json!({
        "message_id": 321,
        "date": 1_700_000_000,
        "chat": {
            "id": -1001234567890i64,
            "title": "Public Channel",
            "username": "test_channel",
            "type": "channel"
        },
        "document": {
            "file_id": file_id,
            "file_unique_id": format!("uniq-{file_id}"),
            "file_name": file_name,
            "file_size": 31
        }
    }))
    .unwrap()
}

#[tokio::test]
async fn ingress_stages_private_and_channel_documents_before_publishing() {
    use crate::infrastructure::event::store::SeaOrmEventStore;
    use crate::interface::telegram::file_index::ProcessMediaSources;
    use bigbrother_application::ports::Event;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };

    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/bot111:tok/GetFile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "result": {
                "file_id": "doc-staged",
                "file_unique_id": "uniq-doc-staged",
                "file_size": 31,
                "file_path": "staged.json"
            }
        })))
        .expect(2)
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/file/bot111:tok/staged.json"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string(r#"{"commonPath":"/demo","files":[]}"#),
        )
        .expect(2)
        .mount(&mock)
        .await;

    let (db, bot, runtime, stage, _root) = test_ingress_env("111:tok", 1001, mock.uri()).await;

    super::handle_message(
        bot.clone(),
        runtime.clone(),
        private_document_message(1001, "doc-staged", "staged.json"),
    )
    .await
    .unwrap();
    super::handle_channel_post(
        bot.clone(),
        runtime,
        channel_document_message("doc-staged", "staged.json"),
    )
    .await
    .unwrap();

    mock.verify().await;

    let store = SeaOrmEventStore::new(db);
    let pending = store
        .list_pending(ProcessMediaSources::NAME, 10)
        .await
        .unwrap();
    assert_eq!(pending.len(), 2);

    let expected_bot_key = super::telegram_bot_key(bot.token());
    for record in &pending {
        let payload: ProcessMediaSources = serde_json::from_str(&record.payload).unwrap();
        assert_eq!(payload.telegram_bot_key, expected_bot_key);
        let stage_key = payload
            .staged_document_key
            .as_deref()
            .expect("staged_document_key should be populated at ingress");
        assert_eq!(
            stage.read_bytes(stage_key).await.unwrap(),
            Some(br#"{"commonPath":"/demo","files":[]}"#.to_vec())
        );
    }

    let notices = store
        .list_pending(bigbrother_application::ports::Message::NAME, 10)
        .await
        .unwrap();
    assert_eq!(notices.len(), 1);
    assert!(notices[0].payload.contains("开始处理文件: staged.json"));
}

#[tokio::test]
async fn ingress_skips_publishing_and_notifies_on_permanent_tg_document_error() {
    use crate::infrastructure::event::store::SeaOrmEventStore;
    use crate::interface::telegram::file_index::ProcessMediaSources;
    use bigbrother_application::ports::Event;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };

    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/bot111:tok/GetFile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "result": {
                "file_id": "doc-huge",
                "file_unique_id": "uniq-doc-huge",
                "file_size": super::document_stage::MAX_TELEGRAM_DOCUMENT_BYTES + 1,
                "file_path": "huge.json"
            }
        })))
        .expect(2)
        .mount(&mock)
        .await;

    let (db, bot, runtime, _stage, _root) = test_ingress_env("111:tok", 1001, mock.uri()).await;

    super::handle_message(
        bot.clone(),
        runtime.clone(),
        private_document_message(1001, "doc-huge", "huge.json"),
    )
    .await
    .unwrap();
    super::handle_channel_post(
        bot,
        runtime,
        channel_document_message("doc-huge", "huge.json"),
    )
    .await
    .unwrap();

    mock.verify().await;

    let store = SeaOrmEventStore::new(db);
    assert!(
        store
            .list_pending(ProcessMediaSources::NAME, 10)
            .await
            .unwrap()
            .is_empty()
    );
    let notices = store
        .list_pending(bigbrother_application::ports::Message::NAME, 10)
        .await
        .unwrap();
    assert_eq!(notices.len(), 2);
    assert!(notices[0].payload.contains("JSON/CAS 文件处理失败"));
    assert!(!notices[0].payload.contains("开始处理文件"));
    assert!(notices[1].payload.contains("JSON/CAS 文件处理失败"));
    assert!(notices[1].payload.contains("https://t.me/test_channel/321"));
}

#[tokio::test]
async fn ingress_falls_back_to_deferred_fetch_when_retryable_download_exhausts_retries() {
    use crate::infrastructure::event::store::SeaOrmEventStore;
    use crate::interface::telegram::file_index::ProcessMediaSources;
    use bigbrother_application::ports::Event;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };

    let mock = MockServer::start().await;
    let expected_attempts = (super::document_stage::DEFAULT_INGRESS_RETRY_DELAYS.len() + 1) as u64;
    Mock::given(method("POST"))
        .and(path("/bot111:tok/GetFile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "result": {
                "file_id": "doc-flaky",
                "file_unique_id": "uniq-doc-flaky",
                "file_size": 31,
                "file_path": "flaky.json"
            }
        })))
        .expect(expected_attempts)
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/file/bot111:tok/flaky.json"))
        .respond_with(ResponseTemplate::new(500))
        .expect(expected_attempts)
        .mount(&mock)
        .await;

    let (db, bot, runtime, _stage, root) = test_ingress_env("111:tok", 1001, mock.uri()).await;

    super::handle_message(
        bot.clone(),
        runtime,
        private_document_message(1001, "doc-flaky", "flaky.json"),
    )
    .await
    .unwrap();

    mock.verify().await;

    let store = SeaOrmEventStore::new(db);
    let pending = store
        .list_pending(ProcessMediaSources::NAME, 10)
        .await
        .unwrap();
    assert_eq!(pending.len(), 1);
    let payload: ProcessMediaSources = serde_json::from_str(&pending[0].payload).unwrap();
    assert_eq!(payload.staged_document_key, None);
    assert_eq!(
        payload.telegram_bot_key,
        super::telegram_bot_key(bot.token())
    );

    let notices = store
        .list_pending(bigbrother_application::ports::Message::NAME, 10)
        .await
        .unwrap();
    assert_eq!(notices.len(), 1);
    assert!(notices[0].payload.contains("开始处理文件: flaky.json"));
    assert!(!root.path().join("telegram_documents").exists());
}
