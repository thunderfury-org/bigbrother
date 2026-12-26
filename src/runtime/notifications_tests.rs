use std::sync::Arc;
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD as BASE64_STANDARD};
use serde_json::json;
use tokio::time::sleep;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_json, body_partial_json, header, method, path},
};

use super::{NotificationDeliveryContext, on_deliver_notification};
use bigbrother_application::ports::{Event, Message, NotificationPriority};
use bigbrother_config::{
    config::{
        AppConfig, NotificationChannelConfig, NotificationProviderKind,
        NotificationProviderSettings, NtfyNotificationConfig, TelegramNotificationConfig,
        TelegramSourceConfig,
    },
    coordinator::{ConfigReloadHandler, EditableSection},
};
use bigbrother_infra::{
    event::store::SeaOrmEventStore, event_bus::EventBus, test_support::fresh_db,
};
use bigbrother_telegram::TelegramRuntimeHandle;

async fn test_bus() -> (EventBus, SeaOrmEventStore) {
    let db = fresh_db().await;
    let store = SeaOrmEventStore::new(db.clone());
    (EventBus::new(db), store)
}

fn ok_message_response(chat_id: i64, text: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "ok": true,
        "result": {
            "message_id": 1,
            "date": 1_700_000_000,
            "chat": {
                "id": chat_id,
                "type": "private"
            },
            "text": text
        }
    }))
}

fn retry_after_response(seconds: u64) -> ResponseTemplate {
    ResponseTemplate::new(429).set_body_json(json!({
        "ok": false,
        "error_code": 429,
        "description": format!("Too Many Requests: retry after {seconds}"),
        "parameters": {
            "retry_after": seconds
        }
    }))
}

#[tokio::test]
async fn reply_to_routes_to_source_telegram_while_async_notifications_route_to_channels() {
    let mock_source = MockServer::start().await;
    let mock_notify = MockServer::start().await;

    // Interactive reply goes strictly to source bot even if source polling is disabled
    Mock::given(method("POST"))
        .and(path("/bot111:source_tok/SendMessage"))
        .and(body_partial_json(json!({
            "chat_id": 1001,
            "text": "interactive reply"
        })))
        .respond_with(ok_message_response(1001, "interactive reply"))
        .expect(1)
        .mount(&mock_source)
        .await;

    // Reuse source bot channel delivers even when sources.telegram.enabled == false
    Mock::given(method("POST"))
        .and(path("/bot111:source_tok/SendMessage"))
        .and(body_partial_json(json!({
            "chat_id": 1001,
            "text": "async alert"
        })))
        .respond_with(ok_message_response(1001, "async alert"))
        .expect(1)
        .mount(&mock_source)
        .await;

    // Standalone notification channel also receives async alert on its negative group chat_id
    Mock::given(method("POST"))
        .and(path("/bot222:notify_tok/SendMessage"))
        .and(body_partial_json(json!({
            "chat_id": -100999,
            "text": "async alert"
        })))
        .respond_with(ok_message_response(-100999, "async alert"))
        .expect(1)
        .mount(&mock_notify)
        .await;

    let mut app_cfg = AppConfig::default();
    app_cfg.sources.telegram = TelegramSourceConfig {
        enabled: false,
        bot_token: "111:source_tok".to_owned(),
        user_id: 1001,
        api_url: Some(mock_source.uri()),
    };
    app_cfg.notifications = vec![
        NotificationChannelConfig {
            id: "tg-reuse".to_owned(),
            name: "Reuse Source".to_owned(),
            provider: NotificationProviderKind::Telegram,
            enabled: true,
            settings: NotificationProviderSettings::Telegram(TelegramNotificationConfig {
                use_source_bot: true,
                bot_token: String::new(),
                chat_id: 0,
                api_url: None,
            }),
        },
        NotificationChannelConfig {
            id: "tg-group".to_owned(),
            name: "Group Notify".to_owned(),
            provider: NotificationProviderKind::Telegram,
            enabled: true,
            settings: NotificationProviderSettings::Telegram(TelegramNotificationConfig {
                use_source_bot: false,
                bot_token: "222:notify_tok".to_owned(),
                chat_id: -100999,
                api_url: Some(mock_notify.uri()),
            }),
        },
    ];

    let (bus, _store) = test_bus().await;
    let handle = TelegramRuntimeHandle::from_config(&app_cfg.sources.telegram).unwrap();
    let ctx = NotificationDeliveryContext::new(handle.clone(), Arc::new(bus), &app_cfg);

    on_deliver_notification(ctx.clone(), Message::new("interactive reply", Some(42)))
        .await
        .unwrap();
    on_deliver_notification(ctx.clone(), Message::new("async alert", None))
        .await
        .unwrap();

    // Reload clearing notification channels stops async alerts without affecting source handle
    let prev = app_cfg.clone();
    app_cfg.notifications.clear();
    ctx.on_section_updated(EditableSection::Notifications, &prev, &app_cfg)
        .await;
    on_deliver_notification(ctx, Message::new("should skip", None))
        .await
        .unwrap();

    mock_source.verify().await;
    mock_notify.verify().await;
}

#[tokio::test]
async fn partial_delivery_failure_retries_only_failed_channel_without_duplicating_succeeded_channel()
 {
    let mock_ok = MockServer::start().await;
    let mock_flaky = MockServer::start().await;

    // Channel A succeeds once and must never receive a duplicate retry.
    Mock::given(method("POST"))
        .and(path("/bot111:ok_tok/SendMessage"))
        .and(body_partial_json(json!({
            "chat_id": 1001,
            "text": "partial alert"
        })))
        .respond_with(ok_message_response(1001, "partial alert"))
        .expect(1)
        .mount(&mock_ok)
        .await;

    // Channel B fails once with retryable 429, then succeeds on targeted retry.
    Mock::given(method("POST"))
        .and(path("/bot222:flaky_tok/SendMessage"))
        .and(body_partial_json(json!({
            "chat_id": 2002,
            "text": "partial alert"
        })))
        .respond_with(retry_after_response(0))
        .up_to_n_times(1)
        .expect(1)
        .mount(&mock_flaky)
        .await;
    Mock::given(method("POST"))
        .and(path("/bot222:flaky_tok/SendMessage"))
        .and(body_partial_json(json!({
            "chat_id": 2002,
            "text": "partial alert"
        })))
        .respond_with(ok_message_response(2002, "partial alert"))
        .expect(1)
        .mount(&mock_flaky)
        .await;

    let app_cfg = AppConfig {
        notifications: vec![
            NotificationChannelConfig {
                id: "tg-ok".to_owned(),
                name: "OK Channel".to_owned(),
                provider: NotificationProviderKind::Telegram,
                enabled: true,
                settings: NotificationProviderSettings::Telegram(TelegramNotificationConfig {
                    use_source_bot: false,
                    bot_token: "111:ok_tok".to_owned(),
                    chat_id: 1001,
                    api_url: Some(mock_ok.uri()),
                }),
            },
            NotificationChannelConfig {
                id: "tg-flaky".to_owned(),
                name: "Flaky Channel".to_owned(),
                provider: NotificationProviderKind::Telegram,
                enabled: true,
                settings: NotificationProviderSettings::Telegram(TelegramNotificationConfig {
                    use_source_bot: false,
                    bot_token: "222:flaky_tok".to_owned(),
                    chat_id: 2002,
                    api_url: Some(mock_flaky.uri()),
                }),
            },
        ],
        ..Default::default()
    };

    let (bus, store) = test_bus().await;
    let handle = TelegramRuntimeHandle::from_config(&app_cfg.sources.telegram).unwrap();
    let ctx = NotificationDeliveryContext::new(handle, Arc::new(bus.clone()), &app_cfg);

    bus.subscribe(ctx, on_deliver_notification).await.unwrap();
    bus.publish(&Message::new("partial alert", None))
        .await
        .unwrap();

    for _ in 0..40 {
        let pending = store.list_pending(Message::NAME, 10).await.unwrap();
        let reqs_ok = mock_ok.received_requests().await.unwrap_or_default().len();
        let reqs_flaky = mock_flaky
            .received_requests()
            .await
            .unwrap_or_default()
            .len();
        if pending.is_empty() && reqs_ok >= 1 && reqs_flaky >= 2 {
            break;
        }
        sleep(Duration::from_millis(25)).await;
    }

    bus.shutdown().await;
    assert!(
        store
            .list_pending(Message::NAME, 10)
            .await
            .unwrap()
            .is_empty()
    );
    mock_ok.verify().await;
    mock_flaky.verify().await;
}

#[tokio::test]
async fn targeted_channel_failure_returns_err_without_re_publishing() {
    let mock_flaky = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/bot222:flaky_tok/SendMessage"))
        .respond_with(retry_after_response(1))
        .expect(1)
        .mount(&mock_flaky)
        .await;

    let app_cfg = AppConfig {
        notifications: vec![NotificationChannelConfig {
            id: "tg-flaky".to_owned(),
            name: "Flaky Channel".to_owned(),
            provider: NotificationProviderKind::Telegram,
            enabled: true,
            settings: NotificationProviderSettings::Telegram(TelegramNotificationConfig {
                use_source_bot: false,
                bot_token: "222:flaky_tok".to_owned(),
                chat_id: 2002,
                api_url: Some(mock_flaky.uri()),
            }),
        }],
        ..Default::default()
    };

    let (bus, store) = test_bus().await;
    let handle = TelegramRuntimeHandle::from_config(&app_cfg.sources.telegram).unwrap();
    let ctx = NotificationDeliveryContext::new(handle, Arc::new(bus), &app_cfg);

    let err = on_deliver_notification(ctx, Message::for_channel("retry me", "tg-flaky"))
        .await
        .unwrap_err();
    assert!(err.is_retryable());
    assert!(
        store
            .list_pending(Message::NAME, 10)
            .await
            .unwrap()
            .is_empty()
    );
    mock_flaky.verify().await;
}

#[tokio::test]
async fn non_retryable_partial_failure_does_not_re_enqueue_targeted_event() {
    let mock_ok = MockServer::start().await;
    let mock_bad = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/bot111:ok_tok/SendMessage"))
        .respond_with(ok_message_response(1001, "alert"))
        .expect(1)
        .mount(&mock_ok)
        .await;
    Mock::given(method("POST"))
        .and(path("/bot222:bad_tok/SendMessage"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "ok": false,
            "error_code": 400,
            "description": "Bad Request: chat not found"
        })))
        .expect(1)
        .mount(&mock_bad)
        .await;

    let app_cfg = AppConfig {
        notifications: vec![
            NotificationChannelConfig {
                id: "tg-ok".to_owned(),
                name: "OK".to_owned(),
                provider: NotificationProviderKind::Telegram,
                enabled: true,
                settings: NotificationProviderSettings::Telegram(TelegramNotificationConfig {
                    use_source_bot: false,
                    bot_token: "111:ok_tok".to_owned(),
                    chat_id: 1001,
                    api_url: Some(mock_ok.uri()),
                }),
            },
            NotificationChannelConfig {
                id: "tg-bad".to_owned(),
                name: "Bad".to_owned(),
                provider: NotificationProviderKind::Telegram,
                enabled: true,
                settings: NotificationProviderSettings::Telegram(TelegramNotificationConfig {
                    use_source_bot: false,
                    bot_token: "222:bad_tok".to_owned(),
                    chat_id: -100999,
                    api_url: Some(mock_bad.uri()),
                }),
            },
        ],
        ..Default::default()
    };

    let (bus, store) = test_bus().await;
    let handle = TelegramRuntimeHandle::from_config(&app_cfg.sources.telegram).unwrap();
    let ctx = NotificationDeliveryContext::new(handle, Arc::new(bus), &app_cfg);

    on_deliver_notification(ctx, Message::new("alert", None))
        .await
        .unwrap();

    assert!(
        store
            .list_pending(Message::NAME, 10)
            .await
            .unwrap()
            .is_empty()
    );
    mock_ok.verify().await;
    mock_bad.verify().await;
}

fn ntfy_channel(id: &str, cfg: NtfyNotificationConfig) -> NotificationChannelConfig {
    NotificationChannelConfig {
        id: id.to_owned(),
        name: id.to_owned(),
        provider: NotificationProviderKind::Ntfy,
        enabled: true,
        settings: NotificationProviderSettings::Ntfy(cfg),
    }
}

#[tokio::test]
async fn mixed_telegram_and_ntfy_broadcast_excludes_reply_to_and_supports_hot_reload() {
    let mock_source = MockServer::start().await;
    let mock_ntfy_bearer = MockServer::start().await;
    let mock_ntfy_basic = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/bot111:source_tok/SendMessage"))
        .and(body_partial_json(json!({
            "chat_id": 1001,
            "text": "interactive reply"
        })))
        .respond_with(ok_message_response(1001, "interactive reply"))
        .expect(1)
        .mount(&mock_source)
        .await;
    Mock::given(method("POST"))
        .and(path("/bot111:source_tok/SendMessage"))
        .and(body_partial_json(json!({
            "chat_id": 1001,
            "text": "第一行\n导入完成"
        })))
        .respond_with(ok_message_response(1001, "第一行\n导入完成"))
        .expect(1)
        .mount(&mock_source)
        .await;

    Mock::given(method("POST"))
        .and(path("/ntfy"))
        .and(header("authorization", "Bearer tk_bearer_1"))
        .and(body_json(json!({
            "topic": "alerts-zh",
            "title": "媒体提醒",
            "message": "第一行\n导入完成",
            "priority": 4,
            "tags": ["movie", "done"]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "m1" })))
        .expect(1)
        .mount(&mock_ntfy_bearer)
        .await;

    let expected_basic = BASE64_STANDARD.encode("ops:pw123");
    Mock::given(method("POST"))
        .and(path("/"))
        .and(header(
            "authorization",
            format!("Basic {expected_basic}").as_str(),
        ))
        .and(body_json(json!({
            "topic": "alerts-basic",
            "title": "BigBrother",
            "message": "第一行\n导入完成",
            "priority": 3
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "m2" })))
        .expect(1)
        .mount(&mock_ntfy_basic)
        .await;

    let mut app_cfg = AppConfig::default();
    app_cfg.sources.telegram = TelegramSourceConfig {
        enabled: true,
        bot_token: "111:source_tok".to_owned(),
        user_id: 1001,
        api_url: Some(mock_source.uri()),
    };
    app_cfg.notifications = vec![
        NotificationChannelConfig {
            id: "tg-main".to_owned(),
            name: "TG".to_owned(),
            provider: NotificationProviderKind::Telegram,
            enabled: true,
            settings: NotificationProviderSettings::Telegram(TelegramNotificationConfig {
                use_source_bot: true,
                bot_token: String::new(),
                chat_id: 0,
                api_url: None,
            }),
        },
        ntfy_channel(
            "ntfy-bearer",
            NtfyNotificationConfig {
                server_url: format!("{}/ntfy", mock_ntfy_bearer.uri()),
                topic: "alerts-zh".to_owned(),
                token: "tk_bearer_1".to_owned(),
                title: "媒体提醒".to_owned(),
                priority: 4,
                tags: vec!["movie".to_owned(), "done".to_owned()],
                ..Default::default()
            },
        ),
        ntfy_channel(
            "ntfy-basic",
            NtfyNotificationConfig {
                server_url: mock_ntfy_basic.uri(),
                topic: "alerts-basic".to_owned(),
                username: "ops".to_owned(),
                password: "pw123".to_owned(),
                ..Default::default()
            },
        ),
    ];

    let (bus, _store) = test_bus().await;
    let handle = TelegramRuntimeHandle::from_config(&app_cfg.sources.telegram).unwrap();
    let ctx = NotificationDeliveryContext::new(handle, Arc::new(bus), &app_cfg);

    // Interactive reply must NEVER hit ntfy mocks (verified by expect(1) on broadcast message only)
    on_deliver_notification(ctx.clone(), Message::new("interactive reply", Some(7)))
        .await
        .unwrap();
    on_deliver_notification(ctx.clone(), Message::new("第一行\n导入完成", None))
        .await
        .unwrap();

    // Hot-reload removing ntfy channels prevents further pushes to them
    let prev = app_cfg.clone();
    app_cfg
        .notifications
        .retain(|c| c.provider == NotificationProviderKind::Telegram);
    ctx.on_section_updated(EditableSection::Notifications, &prev, &app_cfg)
        .await;
    Mock::given(method("POST"))
        .and(path("/bot111:source_tok/SendMessage"))
        .and(body_partial_json(json!({
            "chat_id": 1001,
            "text": "after reload"
        })))
        .respond_with(ok_message_response(1001, "after reload"))
        .expect(1)
        .mount(&mock_source)
        .await;
    on_deliver_notification(ctx, Message::new("after reload", None))
        .await
        .unwrap();

    mock_source.verify().await;
    mock_ntfy_bearer.verify().await;
    mock_ntfy_basic.verify().await;
}

#[tokio::test]
async fn ntfy_transient_failure_retries_only_ntfy_while_permanent_error_is_dropped() {
    let mock_tg = MockServer::start().await;
    let mock_ntfy_flaky = MockServer::start().await;
    let mock_ntfy_perm = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/bot111:ok_tok/SendMessage"))
        .respond_with(ok_message_response(1001, "mixed alert"))
        .expect(1)
        .mount(&mock_tg)
        .await;

    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(503).set_body_string("unavailable"))
        .up_to_n_times(1)
        .expect(1)
        .mount(&mock_ntfy_flaky)
        .await;
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "ok-retry" })))
        .expect(1)
        .mount(&mock_ntfy_flaky)
        .await;

    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(401).set_body_string("unauthorized"))
        .expect(1)
        .mount(&mock_ntfy_perm)
        .await;

    let app_cfg = AppConfig {
        notifications: vec![
            NotificationChannelConfig {
                id: "tg-ok".to_owned(),
                name: "TG".to_owned(),
                provider: NotificationProviderKind::Telegram,
                enabled: true,
                settings: NotificationProviderSettings::Telegram(TelegramNotificationConfig {
                    use_source_bot: false,
                    bot_token: "111:ok_tok".to_owned(),
                    chat_id: 1001,
                    api_url: Some(mock_tg.uri()),
                }),
            },
            ntfy_channel(
                "ntfy-flaky",
                NtfyNotificationConfig {
                    server_url: mock_ntfy_flaky.uri(),
                    topic: "alerts".to_owned(),
                    token: "tk_flaky".to_owned(),
                    ..Default::default()
                },
            ),
            ntfy_channel(
                "ntfy-perm",
                NtfyNotificationConfig {
                    server_url: mock_ntfy_perm.uri(),
                    topic: "alerts".to_owned(),
                    token: "tk_bad".to_owned(),
                    ..Default::default()
                },
            ),
        ],
        ..Default::default()
    };

    let (bus, store) = test_bus().await;
    let handle = TelegramRuntimeHandle::from_config(&app_cfg.sources.telegram).unwrap();
    let ctx = NotificationDeliveryContext::new(handle, Arc::new(bus.clone()), &app_cfg);

    bus.subscribe(ctx, on_deliver_notification).await.unwrap();
    bus.publish(&Message::new("mixed alert", None))
        .await
        .unwrap();

    for _ in 0..40 {
        let pending = store.list_pending(Message::NAME, 10).await.unwrap();
        let tg_count = mock_tg.received_requests().await.unwrap_or_default().len();
        let flaky_count = mock_ntfy_flaky
            .received_requests()
            .await
            .unwrap_or_default()
            .len();
        if pending.is_empty() && tg_count >= 1 && flaky_count >= 2 {
            break;
        }
        sleep(Duration::from_millis(25)).await;
    }

    bus.shutdown().await;
    assert!(
        store
            .list_pending(Message::NAME, 10)
            .await
            .unwrap()
            .is_empty()
    );
    mock_tg.verify().await;
    mock_ntfy_flaky.verify().await;
    mock_ntfy_perm.verify().await;
}

#[tokio::test]
async fn single_ntfy_channel_permanent_error_is_non_retryable_and_redacted() {
    let mock_ntfy = MockServer::start().await;
    let secret = "tk_single_secret_abc";
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(403).set_body_string(format!("forbidden {secret}")))
        .expect(1)
        .mount(&mock_ntfy)
        .await;

    let app_cfg = AppConfig {
        notifications: vec![ntfy_channel(
            "ntfy-only",
            NtfyNotificationConfig {
                server_url: mock_ntfy.uri(),
                topic: "alerts".to_owned(),
                token: secret.to_owned(),
                ..Default::default()
            },
        )],
        ..Default::default()
    };

    let (bus, _store) = test_bus().await;
    let handle = TelegramRuntimeHandle::from_config(&app_cfg.sources.telegram).unwrap();
    let ctx = NotificationDeliveryContext::new(handle, Arc::new(bus), &app_cfg);

    let err = on_deliver_notification(ctx, Message::new("alert", None))
        .await
        .unwrap_err();
    assert!(!err.is_retryable(), "expected non-retryable: {err}");
    assert!(!err.to_string().contains(secret), "secret leaked: {err}");
    mock_ntfy.verify().await;
}

#[tokio::test]
async fn partial_failure_retry_preserves_structured_metadata_for_ntfy() {
    let mock_tg = MockServer::start().await;
    let mock_ntfy = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/bot111:ok_tok/SendMessage"))
        .and(body_partial_json(json!({
            "chat_id": 1001,
            "text": "电影入库失败详情\n\n🔗 https://t.me/test_channel/88"
        })))
        .respond_with(ok_message_response(
            1001,
            "电影入库失败详情\n\n🔗 https://t.me/test_channel/88",
        ))
        .expect(1)
        .mount(&mock_tg)
        .await;

    let expected_ntfy_body = json!({
        "topic": "alerts",
        "title": "电影入库失败",
        "message": "电影入库失败详情",
        "priority": 4,
        "tags": ["default", "import", "error"],
        "click": "https://t.me/test_channel/88"
    });
    Mock::given(method("POST"))
        .and(path("/"))
        .and(body_json(&expected_ntfy_body))
        .respond_with(ResponseTemplate::new(503).set_body_string("temporary"))
        .up_to_n_times(1)
        .expect(1)
        .mount(&mock_ntfy)
        .await;
    Mock::given(method("POST"))
        .and(path("/"))
        .and(body_json(&expected_ntfy_body))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "retry-ok" })))
        .expect(1)
        .mount(&mock_ntfy)
        .await;

    let app_cfg = AppConfig {
        notifications: vec![
            NotificationChannelConfig {
                id: "tg-ok".to_owned(),
                name: "TG".to_owned(),
                provider: NotificationProviderKind::Telegram,
                enabled: true,
                settings: NotificationProviderSettings::Telegram(TelegramNotificationConfig {
                    use_source_bot: false,
                    bot_token: "111:ok_tok".to_owned(),
                    chat_id: 1001,
                    api_url: Some(mock_tg.uri()),
                }),
            },
            ntfy_channel(
                "ntfy-flaky",
                NtfyNotificationConfig {
                    server_url: mock_ntfy.uri(),
                    topic: "alerts".to_owned(),
                    tags: vec!["default".to_owned()],
                    ..Default::default()
                },
            ),
        ],
        ..Default::default()
    };

    let (bus, store) = test_bus().await;
    let handle = TelegramRuntimeHandle::from_config(&app_cfg.sources.telegram).unwrap();
    let ctx = NotificationDeliveryContext::new(handle, Arc::new(bus.clone()), &app_cfg);

    let payload = Message::new("电影入库失败详情", None)
        .with_title("电影入库失败")
        .with_priority(NotificationPriority::High)
        .with_tags(["import", "error"])
        .with_click_url("https://t.me/test_channel/88");

    bus.subscribe(ctx, on_deliver_notification).await.unwrap();
    bus.publish(&payload).await.unwrap();

    for _ in 0..40 {
        let pending = store.list_pending(Message::NAME, 10).await.unwrap();
        let tg_count = mock_tg.received_requests().await.unwrap_or_default().len();
        let ntfy_count = mock_ntfy
            .received_requests()
            .await
            .unwrap_or_default()
            .len();
        if pending.is_empty() && tg_count >= 1 && ntfy_count >= 2 {
            break;
        }
        sleep(Duration::from_millis(25)).await;
    }

    bus.shutdown().await;
    assert!(
        store
            .list_pending(Message::NAME, 10)
            .await
            .unwrap()
            .is_empty()
    );
    mock_tg.verify().await;
    mock_ntfy.verify().await;
}

#[tokio::test]
async fn legacy_pending_event_migrates_and_delivers_while_acked_row_is_untouched() {
    use bigbrother_infra::test_support::{
        db_before_migration, insert_raw_event, list_all_event_states, run_latest_migrations,
    };

    let mock_tg = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/bot111:ok_tok/SendMessage"))
        .and(body_partial_json(json!({
            "chat_id": 1001,
            "text": "legacy pending body"
        })))
        .respond_with(ok_message_response(1001, "legacy pending body"))
        .expect(1)
        .mount(&mock_tg)
        .await;

    let db = db_before_migration("m20261226_000000_rename_pending_notification_event_name").await;
    insert_raw_event(
        &db,
        "SendTelegramMessage",
        r#"{"message":"legacy pending body","reply_to":null}"#,
        false,
    )
    .await;
    insert_raw_event(
        &db,
        "SendTelegramMessage",
        r#"{"message":"legacy acked body","reply_to":null}"#,
        true,
    )
    .await;

    run_latest_migrations(&db).await;

    let app_cfg = AppConfig {
        notifications: vec![NotificationChannelConfig {
            id: "tg-main".to_owned(),
            name: "TG".to_owned(),
            provider: NotificationProviderKind::Telegram,
            enabled: true,
            settings: NotificationProviderSettings::Telegram(TelegramNotificationConfig {
                use_source_bot: false,
                bot_token: "111:ok_tok".to_owned(),
                chat_id: 1001,
                api_url: Some(mock_tg.uri()),
            }),
        }],
        ..Default::default()
    };

    let store = SeaOrmEventStore::new(db.clone());
    let bus = EventBus::new(db.clone());
    let handle = TelegramRuntimeHandle::from_config(&app_cfg.sources.telegram).unwrap();
    let ctx = NotificationDeliveryContext::new(handle, Arc::new(bus.clone()), &app_cfg);

    bus.subscribe(ctx, on_deliver_notification).await.unwrap();

    for _ in 0..40 {
        let pending = store.list_pending(Message::NAME, 10).await.unwrap();
        let tg_count = mock_tg.received_requests().await.unwrap_or_default().len();
        if pending.is_empty() && tg_count >= 1 {
            break;
        }
        sleep(Duration::from_millis(25)).await;
    }

    bus.shutdown().await;
    mock_tg.verify().await;

    let states = list_all_event_states(&db).await;
    assert_eq!(
        states,
        vec![
            (Message::NAME.to_owned(), true),
            ("SendTelegramMessage".to_owned(), true),
        ]
    );
}
