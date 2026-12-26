use std::sync::Arc;
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD as BASE64_STANDARD};
use chrono::Utc;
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
    event::store::{EventStatus, SeaOrmEventStore},
    event_bus::{EventBus, EventOutcome, RetryPolicy},
    test_support::{EventRowState, fresh_db, list_all_event_states},
};
use bigbrother_telegram::{TelegramReply, TelegramRuntimeHandle, on_send_telegram_reply};

async fn test_bus() -> (
    bigbrother_infra::DatabaseConnection,
    EventBus,
    SeaOrmEventStore,
) {
    let db = fresh_db().await;
    let store = SeaOrmEventStore::new(db.clone());
    (db.clone(), EventBus::new(db), store)
}

fn fast_retry_policy(max_attempts: u32) -> RetryPolicy {
    RetryPolicy {
        max_attempts,
        base_delay: Duration::from_millis(20),
        max_delay: Duration::from_millis(60),
        jitter_percent: 0,
    }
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

fn tg_channel(id: &str, token: &str, chat_id: i64, api_url: String) -> NotificationChannelConfig {
    NotificationChannelConfig {
        id: id.to_owned(),
        name: id.to_owned(),
        provider: NotificationProviderKind::Telegram,
        enabled: true,
        settings: NotificationProviderSettings::Telegram(TelegramNotificationConfig {
            use_source_bot: false,
            bot_token: token.to_owned(),
            chat_id,
            api_url: Some(api_url),
        }),
    }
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
async fn async_notifications_route_to_channels_independently_of_interactive_replies() {
    let mock_source = MockServer::start().await;
    let mock_notify = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/bot111:source_tok/SendMessage"))
        .and(body_partial_json(json!({
            "chat_id": 1001,
            "text": "interactive reply",
            "reply_parameters": { "message_id": 42 }
        })))
        .respond_with(ok_message_response(1001, "interactive reply"))
        .expect(1)
        .mount(&mock_source)
        .await;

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
        tg_channel("tg-group", "222:notify_tok", -100999, mock_notify.uri()),
    ];

    let (_db, bus, _store) = test_bus().await;
    let handle = TelegramRuntimeHandle::from_config(&app_cfg.sources.telegram).unwrap();
    let ctx = NotificationDeliveryContext::new(Arc::new(bus), &app_cfg);

    on_send_telegram_reply(handle, TelegramReply::new("interactive reply", 42))
        .await
        .unwrap();
    assert!(matches!(
        on_deliver_notification(ctx.clone(), Message::new("async alert")).await,
        EventOutcome::Ack
    ));

    let prev = app_cfg.clone();
    app_cfg.notifications.clear();
    ctx.on_section_updated(EditableSection::Notifications, &prev, &app_cfg)
        .await;
    assert!(matches!(
        on_deliver_notification(ctx, Message::new("should skip")).await,
        EventOutcome::Ack
    ));

    mock_source.verify().await;
    mock_notify.verify().await;
}

#[tokio::test]
async fn partial_delivery_failure_retries_only_failed_channel_without_duplicating_succeeded_channel()
 {
    let mock_ok = MockServer::start().await;
    let mock_flaky = MockServer::start().await;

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
            tg_channel("tg-ok", "111:ok_tok", 1001, mock_ok.uri()),
            tg_channel("tg-flaky", "222:flaky_tok", 2002, mock_flaky.uri()),
        ],
        ..Default::default()
    };

    let (_db, bus, store) = test_bus().await;
    let ctx = NotificationDeliveryContext::new(Arc::new(bus.clone()), &app_cfg)
        .with_cooldown_window(Duration::from_millis(30), Duration::from_millis(60));

    bus.subscribe_with_policy(ctx, fast_retry_policy(4), on_deliver_notification)
        .await
        .unwrap();
    bus.publish(&Message::new("partial alert")).await.unwrap();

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
        sleep(Duration::from_millis(20)).await;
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
async fn targeted_channel_failure_returns_retry_without_re_publishing() {
    let mock_flaky = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/bot222:flaky_tok/SendMessage"))
        .respond_with(retry_after_response(1))
        .expect(1)
        .mount(&mock_flaky)
        .await;

    let app_cfg = AppConfig {
        notifications: vec![tg_channel(
            "tg-flaky",
            "222:flaky_tok",
            2002,
            mock_flaky.uri(),
        )],
        ..Default::default()
    };

    let (_db, bus, store) = test_bus().await;
    let ctx = NotificationDeliveryContext::new(Arc::new(bus), &app_cfg);

    let outcome = on_deliver_notification(ctx, Message::for_channel("retry me", "tg-flaky")).await;
    assert!(matches!(
        outcome,
        EventOutcome::Retry {
            min_retry_at: Some(_),
            ..
        }
    ));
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
            tg_channel("tg-ok", "111:ok_tok", 1001, mock_ok.uri()),
            tg_channel("tg-bad", "222:bad_tok", -100999, mock_bad.uri()),
        ],
        ..Default::default()
    };

    let (_db, bus, store) = test_bus().await;
    let ctx = NotificationDeliveryContext::new(Arc::new(bus), &app_cfg);

    assert!(matches!(
        on_deliver_notification(ctx, Message::new("alert")).await,
        EventOutcome::Ack
    ));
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

#[tokio::test]
async fn mixed_telegram_and_ntfy_broadcast_supports_hot_reload() {
    let mock_source = MockServer::start().await;
    let mock_ntfy_bearer = MockServer::start().await;
    let mock_ntfy_basic = MockServer::start().await;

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

    let (_db, bus, _store) = test_bus().await;
    let ctx = NotificationDeliveryContext::new(Arc::new(bus), &app_cfg);

    assert!(matches!(
        on_deliver_notification(ctx.clone(), Message::new("第一行\n导入完成")).await,
        EventOutcome::Ack
    ));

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
    assert!(matches!(
        on_deliver_notification(ctx, Message::new("after reload")).await,
        EventOutcome::Ack
    ));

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
            tg_channel("tg-ok", "111:ok_tok", 1001, mock_tg.uri()),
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

    let (_db, bus, store) = test_bus().await;
    let ctx = NotificationDeliveryContext::new(Arc::new(bus.clone()), &app_cfg)
        .with_cooldown_window(Duration::from_millis(30), Duration::from_millis(60));

    bus.subscribe_with_policy(ctx, fast_retry_policy(4), on_deliver_notification)
        .await
        .unwrap();
    bus.publish(&Message::new("mixed alert")).await.unwrap();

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
        sleep(Duration::from_millis(20)).await;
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
async fn single_ntfy_channel_permanent_error_is_dead_letter_and_redacted() {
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

    let (_db, bus, _store) = test_bus().await;
    let ctx = NotificationDeliveryContext::new(Arc::new(bus), &app_cfg);

    let outcome = on_deliver_notification(ctx, Message::new("alert")).await;
    let EventOutcome::DeadLetter(err) = outcome else {
        panic!("expected DeadLetter, got {outcome:?}");
    };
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
            tg_channel("tg-ok", "111:ok_tok", 1001, mock_tg.uri()),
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

    let (_db, bus, store) = test_bus().await;
    let ctx = NotificationDeliveryContext::new(Arc::new(bus.clone()), &app_cfg)
        .with_cooldown_window(Duration::from_millis(30), Duration::from_millis(60));

    let payload = Message::new("电影入库失败详情")
        .with_title("电影入库失败")
        .with_priority(NotificationPriority::High)
        .with_tags(["import", "error"])
        .with_click_url("https://t.me/test_channel/88");

    bus.subscribe_with_policy(ctx, fast_retry_policy(4), on_deliver_notification)
        .await
        .unwrap();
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
        sleep(Duration::from_millis(20)).await;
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
async fn dual_channel_burst_under_slow_ntfy_does_not_block_healthy_channel_or_interactive_reply() {
    let mock_source = MockServer::start().await;
    let mock_tg = MockServer::start().await;
    let mock_ntfy_slow = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/bot333:src_tok/SendMessage"))
        .and(body_partial_json(json!({
            "chat_id": 3003,
            "text": "dm reply",
            "reply_parameters": { "message_id": 99 }
        })))
        .respond_with(ok_message_response(3003, "dm reply"))
        .expect(1)
        .mount(&mock_source)
        .await;

    Mock::given(method("POST"))
        .and(path("/bot111:ok_tok/SendMessage"))
        .respond_with(ok_message_response(1001, "ok"))
        .expect(6)
        .mount(&mock_tg)
        .await;

    // Slow failing ntfy: first call triggers cooldown; remaining 5 burst items must skip it!
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(
            ResponseTemplate::new(503)
                .set_body_string("slow unavailable")
                .set_delay(Duration::from_millis(200)),
        )
        .expect(1)
        .mount(&mock_ntfy_slow)
        .await;

    let mut app_cfg = AppConfig::default();
    app_cfg.sources.telegram = TelegramSourceConfig {
        enabled: true,
        bot_token: "333:src_tok".to_owned(),
        user_id: 3003,
        api_url: Some(mock_source.uri()),
    };
    app_cfg.notifications = vec![
        tg_channel("tg-ok", "111:ok_tok", 1001, mock_tg.uri()),
        ntfy_channel(
            "ntfy-slow",
            NtfyNotificationConfig {
                server_url: mock_ntfy_slow.uri(),
                topic: "alerts".to_owned(),
                ..Default::default()
            },
        ),
    ];

    let (_db, bus, _store) = test_bus().await;
    let tg_handle = TelegramRuntimeHandle::from_config(&app_cfg.sources.telegram).unwrap();
    let ctx = NotificationDeliveryContext::new(Arc::new(bus.clone()), &app_cfg)
        .with_cooldown_window(Duration::from_secs(10), Duration::from_secs(60));

    bus.subscribe_with_policy(
        ctx,
        RetryPolicy::for_notifications(),
        on_deliver_notification,
    )
    .await
    .unwrap();
    bus.subscribe_with_policy(
        tg_handle,
        RetryPolicy::for_interactive_replies(),
        on_send_telegram_reply,
    )
    .await
    .unwrap();

    for idx in 0..6 {
        bus.publish(&Message::new(format!("burst-{idx}")))
            .await
            .unwrap();
    }
    bus.publish(&TelegramReply::new("dm reply", 99))
        .await
        .unwrap();

    for _ in 0..100 {
        let tg_count = mock_tg.received_requests().await.unwrap_or_default().len();
        let src_count = mock_source
            .received_requests()
            .await
            .unwrap_or_default()
            .len();
        if tg_count == 6 && src_count == 1 {
            break;
        }
        sleep(Duration::from_millis(20)).await;
    }

    bus.shutdown().await;
    mock_source.verify().await;
    mock_tg.verify().await;
    mock_ntfy_slow.verify().await;
}

#[tokio::test]
async fn cooldown_half_open_probe_and_fast_fail_converges_backlogged_events_to_dead_letter() {
    let mock_tg = MockServer::start().await;
    let mock_ntfy_down = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/bot111:ok_tok/SendMessage"))
        .respond_with(ok_message_response(1001, "ok"))
        .expect(3)
        .mount(&mock_tg)
        .await;
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(503).set_body_string("down"))
        .mount(&mock_ntfy_down)
        .await;

    let app_cfg = AppConfig {
        notifications: vec![
            tg_channel("tg-ok", "111:ok_tok", 1001, mock_tg.uri()),
            ntfy_channel(
                "ntfy-down",
                NtfyNotificationConfig {
                    server_url: mock_ntfy_down.uri(),
                    topic: "alerts".to_owned(),
                    ..Default::default()
                },
            ),
        ],
        ..Default::default()
    };

    let (db, bus, store) = test_bus().await;
    let ctx = NotificationDeliveryContext::new(Arc::new(bus.clone()), &app_cfg)
        .with_cooldown_window(Duration::from_millis(150), Duration::from_millis(300));
    let policy = RetryPolicy {
        max_attempts: 3,
        base_delay: Duration::ZERO,
        max_delay: Duration::ZERO,
        jitter_percent: 0,
    };

    bus.subscribe_with_policy(ctx, policy, on_deliver_notification)
        .await
        .unwrap();

    for idx in 0..3 {
        bus.publish(&Message::new(format!("msg-{idx}")))
            .await
            .unwrap();
    }

    for _ in 0..100 {
        let pending = store.list_pending(Message::NAME, 10).await.unwrap();
        let states = list_all_event_states(&db).await;
        let dead_count = states
            .iter()
            .filter(|r| r.status == EventStatus::DeadLetter.as_str())
            .count();
        if pending.is_empty() && dead_count == 3 {
            break;
        }
        sleep(Duration::from_millis(25)).await;
    }

    bus.shutdown().await;
    mock_tg.verify().await;

    let states = list_all_event_states(&db).await;
    let dead_rows: Vec<&EventRowState> = states
        .iter()
        .filter(|r| r.status == EventStatus::DeadLetter.as_str())
        .collect();
    assert_eq!(dead_rows.len(), 3, "states={states:?}");
    for row in dead_rows {
        assert_eq!(row.attempts, 3);
        assert!(row.last_error.is_some());
    }

    // 1 initial probe + 3 half-open probes (one per cooldown window), never 3 * 3 = 9!
    let ntfy_calls = mock_ntfy_down
        .received_requests()
        .await
        .unwrap_or_default()
        .len();
    assert!(
        ntfy_calls <= 4,
        "expected cooldown to coalesce probes to <= 4 calls, got {ntfy_calls}"
    );
}

#[tokio::test]
async fn cooldown_clears_on_successful_probe_and_on_config_hot_reload() {
    let mock_ntfy = MockServer::start().await;

    // Part A: first call fails 503 (opens 120ms cooldown), next call after cooldown succeeds and clears it.
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(503).set_body_string("blip"))
        .up_to_n_times(1)
        .expect(1)
        .mount(&mock_ntfy)
        .await;
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "recovered" })))
        .expect(1)
        .mount(&mock_ntfy)
        .await;

    let app_cfg = AppConfig {
        notifications: vec![ntfy_channel(
            "ntfy-main",
            NtfyNotificationConfig {
                server_url: mock_ntfy.uri(),
                topic: "alerts".to_owned(),
                ..Default::default()
            },
        )],
        ..Default::default()
    };
    let (_db, bus, _store) = test_bus().await;
    let ctx = NotificationDeliveryContext::new(Arc::new(bus.clone()), &app_cfg)
        .with_cooldown_window(Duration::from_millis(80), Duration::from_millis(160));

    let first_outcome = on_deliver_notification(ctx.clone(), Message::new("fail once")).await;
    let EventOutcome::Retry {
        min_retry_at: Some(cooldown_until),
        ..
    } = first_outcome
    else {
        panic!("expected Retry with cooldown_until, got {first_outcome:?}");
    };
    // Immediately inside cooldown -> fast-fail without hitting mock server.
    assert!(matches!(
        on_deliver_notification(ctx.clone(), Message::for_channel("fast fail", "ntfy-main")).await,
        EventOutcome::Retry { .. }
    ));
    let wait = (cooldown_until - Utc::now())
        .to_std()
        .unwrap_or(Duration::ZERO)
        + Duration::from_millis(30);
    sleep(wait).await;
    // Probe succeeds and clears cooldown immediately.
    assert!(matches!(
        on_deliver_notification(ctx.clone(), Message::for_channel("probe ok", "ntfy-main")).await,
        EventOutcome::Ack
    ));
    mock_ntfy.verify().await;

    // Part B: long cooldown (30s) is cleared immediately by Notifications hot-reload.
    let mock_reload = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(503).set_body_string("before reload"))
        .up_to_n_times(1)
        .expect(1)
        .mount(&mock_reload)
        .await;
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "after-reload" })))
        .expect(1)
        .mount(&mock_reload)
        .await;

    let reload_cfg = AppConfig {
        notifications: vec![ntfy_channel(
            "ntfy-reload",
            NtfyNotificationConfig {
                server_url: mock_reload.uri(),
                topic: "alerts".to_owned(),
                ..Default::default()
            },
        )],
        ..Default::default()
    };
    let reload_ctx = NotificationDeliveryContext::new(Arc::new(bus), &reload_cfg)
        .with_cooldown_window(Duration::from_secs(30), Duration::from_secs(60));
    assert!(matches!(
        on_deliver_notification(reload_ctx.clone(), Message::new("trip cooldown")).await,
        EventOutcome::Retry { .. }
    ));
    reload_ctx
        .on_section_updated(EditableSection::Notifications, &reload_cfg, &reload_cfg)
        .await;
    assert!(matches!(
        on_deliver_notification(reload_ctx, Message::new("after reload")).await,
        EventOutcome::Ack
    ));
    mock_reload.verify().await;
}

#[tokio::test]
async fn all_channels_in_cooldown_reschedules_broadcast_in_place_without_resetting_attempts() {
    let mock_ntfy = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(503).set_body_string("still down"))
        .mount(&mock_ntfy)
        .await;

    let app_cfg = AppConfig {
        notifications: vec![ntfy_channel(
            "ntfy-only",
            NtfyNotificationConfig {
                server_url: mock_ntfy.uri(),
                topic: "alerts".to_owned(),
                ..Default::default()
            },
        )],
        ..Default::default()
    };

    let (db, bus, store) = test_bus().await;
    let ctx = NotificationDeliveryContext::new(Arc::new(bus.clone()), &app_cfg)
        .with_cooldown_window(Duration::from_millis(40), Duration::from_millis(80));
    let policy = RetryPolicy {
        max_attempts: 3,
        base_delay: Duration::from_millis(10),
        max_delay: Duration::from_millis(20),
        jitter_percent: 0,
    };

    bus.subscribe_with_policy(ctx, policy, on_deliver_notification)
        .await
        .unwrap();
    bus.publish(&Message::new("only broadcast")).await.unwrap();

    for _ in 0..80 {
        let pending = store.list_pending(Message::NAME, 10).await.unwrap();
        if pending.is_empty() {
            break;
        }
        sleep(Duration::from_millis(20)).await;
    }

    bus.shutdown().await;
    let states = list_all_event_states(&db).await;
    assert_eq!(states.len(), 1, "must reschedule in place: {states:?}");
    assert_eq!(states[0].status, EventStatus::DeadLetter.as_str());
    assert_eq!(states[0].attempts, 3);
}

#[tokio::test]
async fn legacy_pending_events_migrate_to_notification_and_reply_and_deliver_to_correct_targets() {
    use bigbrother_infra::test_support::{
        db_before_migration, insert_raw_event, run_latest_migrations,
    };

    let mock_source = MockServer::start().await;
    let mock_tg = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/bot222:src_tok/SendMessage"))
        .and(body_partial_json(json!({
            "chat_id": 2002,
            "text": "legacy reply body",
            "reply_parameters": { "message_id": 42 }
        })))
        .respond_with(ok_message_response(2002, "legacy reply body"))
        .expect(1)
        .mount(&mock_source)
        .await;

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
        r#"{"message":"legacy reply body","reply_to":42}"#,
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

    let mut app_cfg = AppConfig::default();
    app_cfg.sources.telegram = TelegramSourceConfig {
        enabled: true,
        bot_token: "222:src_tok".to_owned(),
        user_id: 2002,
        api_url: Some(mock_source.uri()),
    };
    app_cfg.notifications = vec![tg_channel("tg-main", "111:ok_tok", 1001, mock_tg.uri())];

    let store = SeaOrmEventStore::new(db.clone());
    let bus = EventBus::new(db.clone());
    let tg_handle = TelegramRuntimeHandle::from_config(&app_cfg.sources.telegram).unwrap();
    let ctx = NotificationDeliveryContext::new(Arc::new(bus.clone()), &app_cfg);

    bus.subscribe_with_policy(
        ctx,
        RetryPolicy::for_notifications(),
        on_deliver_notification,
    )
    .await
    .unwrap();
    bus.subscribe_with_policy(
        tg_handle,
        RetryPolicy::for_interactive_replies(),
        on_send_telegram_reply,
    )
    .await
    .unwrap();

    for _ in 0..40 {
        let pending_notif = store.list_pending(Message::NAME, 10).await.unwrap();
        let pending_reply = store.list_pending(TelegramReply::NAME, 10).await.unwrap();
        let tg_count = mock_tg.received_requests().await.unwrap_or_default().len();
        let src_count = mock_source
            .received_requests()
            .await
            .unwrap_or_default()
            .len();
        if pending_notif.is_empty() && pending_reply.is_empty() && tg_count >= 1 && src_count >= 1 {
            break;
        }
        sleep(Duration::from_millis(25)).await;
    }

    bus.shutdown().await;
    mock_tg.verify().await;
    mock_source.verify().await;

    let states = list_all_event_states(&db).await;
    assert_eq!(
        states,
        vec![
            EventRowState {
                name: Message::NAME.to_owned(),
                status: EventStatus::Succeeded.as_str().to_owned(),
                attempts: 0,
                last_error: None,
            },
            EventRowState {
                name: TelegramReply::NAME.to_owned(),
                status: EventStatus::Succeeded.as_str().to_owned(),
                attempts: 0,
                last_error: None,
            },
            EventRowState {
                name: "SendTelegramMessage".to_owned(),
                status: EventStatus::Succeeded.as_str().to_owned(),
                attempts: 0,
                last_error: None,
            },
        ]
    );
}

#[tokio::test]
async fn stale_pre_reload_failure_does_not_open_cooldown_after_config_reload() {
    let mock_old = MockServer::start().await;
    let mock_new = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(
            ResponseTemplate::new(503)
                .set_body_string("old endpoint failing slowly")
                .set_delay(Duration::from_millis(150)),
        )
        .expect(1)
        .mount(&mock_old)
        .await;
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "healthy-new" })))
        .expect(1)
        .mount(&mock_new)
        .await;

    let old_cfg = AppConfig {
        notifications: vec![ntfy_channel(
            "ntfy-main",
            NtfyNotificationConfig {
                server_url: mock_old.uri(),
                topic: "alerts".to_owned(),
                ..Default::default()
            },
        )],
        ..Default::default()
    };
    let new_cfg = AppConfig {
        notifications: vec![ntfy_channel(
            "ntfy-main",
            NtfyNotificationConfig {
                server_url: mock_new.uri(),
                topic: "alerts".to_owned(),
                ..Default::default()
            },
        )],
        ..Default::default()
    };

    let (_db, bus, _store) = test_bus().await;
    let ctx = NotificationDeliveryContext::new(Arc::new(bus), &old_cfg)
        .with_cooldown_window(Duration::from_secs(30), Duration::from_secs(60));

    let in_flight = {
        let ctx = ctx.clone();
        tokio::spawn(
            async move { on_deliver_notification(ctx, Message::new("from old config")).await },
        )
    };
    sleep(Duration::from_millis(20)).await;
    ctx.on_section_updated(EditableSection::Notifications, &old_cfg, &new_cfg)
        .await;

    let stale_outcome = in_flight.await.unwrap();
    assert!(matches!(
        stale_outcome,
        EventOutcome::Retry {
            min_retry_at: None,
            ..
        }
    ));
    // Freshly reloaded channel must NOT be placed into cooldown by the stale failure.
    assert!(matches!(
        on_deliver_notification(ctx, Message::new("from new config")).await,
        EventOutcome::Ack
    ));
    mock_old.verify().await;
    mock_new.verify().await;
}
