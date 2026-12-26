use serde_json::json;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_partial_json, method, path},
};

use super::*;
use bigbrother_config::config::TelegramSourceConfig;

#[test]
fn telegram_reply_deserializes_legacy_notification_json_with_extra_fields() {
    let legacy_json = json!({
        "message": "开始处理分享",
        "reply_to": 42,
        "channel_id": null,
        "title": "忽略标题",
        "tags": ["import"]
    })
    .to_string();

    let parsed: TelegramReply = serde_json::from_str(&legacy_json).unwrap();
    assert_eq!(parsed, TelegramReply::new("开始处理分享", 42));
    assert_eq!(parsed.chat_id, None);
}

#[tokio::test]
async fn on_send_telegram_reply_targets_originating_group_chat_when_chat_id_is_set() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/bot111:tok/SendMessage"))
        .and(body_partial_json(json!({
            "chat_id": -100999,
            "text": "group reply",
            "reply_parameters": { "message_id": 15 }
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "result": {
                "message_id": 3,
                "date": 1_700_000_000,
                "chat": { "id": -100999, "type": "supergroup", "title": "test" },
                "text": "group reply"
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let bot = teloxide::Bot::new("111:tok").set_api_url(server.uri().parse().unwrap());
    let handle = TelegramRuntimeHandle::from_bot_for_test(bot, 1001);

    on_send_telegram_reply(
        handle,
        TelegramReply::new("group reply", 15).with_optional_chat_id(Some(-100999)),
    )
    .await
    .unwrap();

    server.verify().await;
}

#[tokio::test]
async fn on_send_telegram_reply_sends_reply_to_configured_source_bot() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/bot111:tok/SendMessage"))
        .and(body_partial_json(json!({
            "chat_id": 1001,
            "text": "开始处理",
            "reply_parameters": { "message_id": 7 }
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "result": {
                "message_id": 2,
                "date": 1_700_000_000,
                "chat": { "id": 1001, "type": "private" },
                "text": "开始处理"
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let bot = teloxide::Bot::new("111:tok").set_api_url(server.uri().parse().unwrap());
    let handle = TelegramRuntimeHandle::from_bot_for_test(bot, 1001);

    on_send_telegram_reply(handle, TelegramReply::new("开始处理", 7))
        .await
        .unwrap();

    server.verify().await;
}

#[tokio::test]
async fn on_send_telegram_reply_skips_when_bot_token_is_empty() {
    let handle = TelegramRuntimeHandle::from_config(&TelegramSourceConfig::default()).unwrap();

    on_send_telegram_reply(handle, TelegramReply::new("忽略回复", 9))
        .await
        .unwrap();
}

#[tokio::test]
async fn on_send_telegram_reply_maps_429_retryable_and_400_permanent() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/bot111:tok/SendMessage"))
        .respond_with(ResponseTemplate::new(429).set_body_json(json!({
            "ok": false,
            "error_code": 429,
            "description": "Too Many Requests: retry after 1",
            "parameters": { "retry_after": 1 }
        })))
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/bot111:tok/SendMessage"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "ok": false,
            "error_code": 400,
            "description": "Bad Request: message to reply not found"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let bot = teloxide::Bot::new("111:tok").set_api_url(server.uri().parse().unwrap());
    let handle = TelegramRuntimeHandle::from_bot_for_test(bot, 1001);

    let retryable = on_send_telegram_reply(handle.clone(), TelegramReply::new("first", 1))
        .await
        .unwrap_err();
    assert!(retryable.is_retryable());

    let permanent = on_send_telegram_reply(handle, TelegramReply::new("second", 2))
        .await
        .unwrap_err();
    assert!(!permanent.is_retryable());

    server.verify().await;
}
