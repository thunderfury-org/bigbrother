use std::time::Duration;

use sea_orm::{ConnectOptions, Database};
use serde_json::json;
use tokio::time::sleep;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_partial_json, method, path},
};

use super::{NotificationDeliveryContext, on_send_telegram_message};
use crate::{
    application::ports::Message,
    infrastructure::{
        event::store::SeaOrmEventStore,
        event_bus::{Event, EventBus},
    },
    interface::{
        cli::config::{
            AppConfig, NotificationChannelConfig, NotificationProviderKind,
            NotificationProviderSettings, TelegramNotificationConfig, TelegramSourceConfig,
        },
        config_coordinator::{ConfigReloadHandler, EditableSection},
        telegram::TelegramRuntimeHandle,
    },
    migration::{Migrator, MigratorTrait},
};

async fn test_bus() -> (EventBus, SeaOrmEventStore) {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false);
    let db = Database::connect(options).await.unwrap();
    Migrator::up(&db, None).await.unwrap();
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
    let ctx = NotificationDeliveryContext::new(handle.clone(), bus, &app_cfg);

    on_send_telegram_message(ctx.clone(), Message::new("interactive reply", Some(42)))
        .await
        .unwrap();
    on_send_telegram_message(ctx.clone(), Message::new("async alert", None))
        .await
        .unwrap();

    // Reload clearing notification channels stops async alerts without affecting source handle
    let prev = app_cfg.clone();
    app_cfg.notifications.clear();
    ctx.on_section_updated(EditableSection::Notifications, &prev, &app_cfg)
        .await;
    on_send_telegram_message(ctx, Message::new("should skip", None))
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
    let ctx = NotificationDeliveryContext::new(handle, bus.clone(), &app_cfg);

    bus.subscribe(ctx, on_send_telegram_message).await.unwrap();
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
    let ctx = NotificationDeliveryContext::new(handle, bus, &app_cfg);

    let err = on_send_telegram_message(ctx, Message::for_channel("retry me", "tg-flaky"))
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
    let ctx = NotificationDeliveryContext::new(handle, bus, &app_cfg);

    on_send_telegram_message(ctx, Message::new("alert", None))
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
