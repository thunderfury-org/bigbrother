use serde_json::json;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_json, body_partial_json, method, path},
};

use super::{
    NotificationChannelSpec, NtfyChannelSpec, NtfySender, TelegramBotSender, TelegramChannelSpec,
    build_notification_sender, telegram::render_telegram_message_text,
};
use bigbrother_application::ports::{Message, MessageSender, NotificationPriority};
use bigbrother_domain::ntfy::NtfyAuth;

fn ok_telegram_response(chat_id: i64, text: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "ok": true,
        "result": {
            "message_id": 1,
            "date": 1_700_000_000,
            "chat": { "id": chat_id, "type": "private" },
            "text": text
        }
    }))
}

#[test]
fn channel_specs_redact_secrets_in_debug() {
    let tg = TelegramChannelSpec {
        bot_token: "111:super_secret_bot".to_owned(),
        api_url: Some("https://api.example.com".to_owned()),
        chat_id: 42,
    };
    let tg_dbg = format!("{tg:?}");
    assert!(!tg_dbg.contains("super_secret_bot"));
    assert!(tg_dbg.contains("[REDACTED]"));

    let ntfy = NtfyChannelSpec {
        server_url: "https://ntfy.example.com".to_owned(),
        topic: "alerts".to_owned(),
        token: "tk_secret_123".to_owned(),
        username: "ops".to_owned(),
        password: "pw_secret_456".to_owned(),
        title: "Title".to_owned(),
        priority: 3,
        tags: vec!["media".to_owned()],
    };
    let ntfy_dbg = format!("{ntfy:?}");
    assert!(!ntfy_dbg.contains("tk_secret_123"));
    assert!(!ntfy_dbg.contains("pw_secret_456"));
    assert!(ntfy_dbg.contains("[REDACTED]"));
}

#[test]
fn factory_validates_telegram_and_ntfy_specs() {
    let unconfigured_tg =
        build_notification_sender(&NotificationChannelSpec::Telegram(TelegramChannelSpec {
            bot_token: "   ".to_owned(),
            api_url: None,
            chat_id: 1001,
        }))
        .err()
        .expect("expected error");
    assert_eq!(
        unconfigured_tg.reason,
        "bot_token or chat_id is unconfigured"
    );

    let zero_chat =
        build_notification_sender(&NotificationChannelSpec::Telegram(TelegramChannelSpec {
            bot_token: "111:tok".to_owned(),
            api_url: None,
            chat_id: 0,
        }))
        .err()
        .expect("expected error");
    assert_eq!(zero_chat.reason, "bot_token or chat_id is unconfigured");

    let bad_scheme_tg =
        build_notification_sender(&NotificationChannelSpec::Telegram(TelegramChannelSpec {
            bot_token: "111:tok".to_owned(),
            api_url: Some("ftp://tg.example.com".to_owned()),
            chat_id: 1001,
        }))
        .err()
        .expect("expected error");
    assert_eq!(bad_scheme_tg.reason, "telegram api_url is invalid");

    let malformed_tg =
        build_notification_sender(&NotificationChannelSpec::Telegram(TelegramChannelSpec {
            bot_token: "111:tok".to_owned(),
            api_url: Some("not-a-url".to_owned()),
            chat_id: 1001,
        }))
        .err()
        .expect("expected error");
    assert_eq!(malformed_tg.reason, "telegram api_url is invalid");

    assert!(
        build_notification_sender(&NotificationChannelSpec::Telegram(TelegramChannelSpec {
            bot_token: "111:tok".to_owned(),
            api_url: Some("https://tg.example.com".to_owned()),
            chat_id: -100123,
        }))
        .is_ok()
    );

    let ntfy_cases = [
        (
            NtfyChannelSpec {
                server_url: "ftp://bad".to_owned(),
                topic: "alerts".to_owned(),
                token: String::new(),
                username: String::new(),
                password: String::new(),
                title: String::new(),
                priority: 3,
                tags: Vec::new(),
            },
            "ntfy server_url is invalid",
        ),
        (
            NtfyChannelSpec {
                server_url: "https://ntfy.sh".to_owned(),
                topic: "bad/topic".to_owned(),
                token: String::new(),
                username: String::new(),
                password: String::new(),
                title: String::new(),
                priority: 3,
                tags: Vec::new(),
            },
            "ntfy topic is empty or invalid",
        ),
        (
            NtfyChannelSpec {
                server_url: "https://ntfy.sh".to_owned(),
                topic: "alerts".to_owned(),
                token: String::new(),
                username: String::new(),
                password: String::new(),
                title: String::new(),
                priority: 6,
                tags: Vec::new(),
            },
            "ntfy priority is out of range",
        ),
        (
            NtfyChannelSpec {
                server_url: "https://ntfy.sh".to_owned(),
                topic: "alerts".to_owned(),
                token: "tk".to_owned(),
                username: "u".to_owned(),
                password: "p".to_owned(),
                title: String::new(),
                priority: 3,
                tags: Vec::new(),
            },
            "ntfy auth settings are conflicting",
        ),
        (
            NtfyChannelSpec {
                server_url: "https://ntfy.sh".to_owned(),
                topic: "alerts".to_owned(),
                token: String::new(),
                username: "u".to_owned(),
                password: String::new(),
                title: String::new(),
                priority: 3,
                tags: Vec::new(),
            },
            "ntfy basic auth settings are incomplete",
        ),
    ];

    for (spec, expected_reason) in ntfy_cases {
        let err = build_notification_sender(&NotificationChannelSpec::Ntfy(spec))
            .err()
            .expect("expected error");
        assert_eq!(err.reason, expected_reason);
    }

    assert!(
        build_notification_sender(&NotificationChannelSpec::Ntfy(NtfyChannelSpec {
            server_url: "https://ntfy.sh/".to_owned(),
            topic: "alerts".to_owned(),
            token: "tk_123".to_owned(),
            username: String::new(),
            password: String::new(),
            title: "Media".to_owned(),
            priority: 4,
            tags: vec![" media ".to_owned(), "".to_owned()],
        }))
        .is_ok()
    );
}

#[tokio::test]
async fn ntfy_sender_overrides_title_priority_merges_tags_and_filters_click_url() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/override"))
        .and(body_json(json!({
            "topic": "alerts",
            "title": "电影入库完成",
            "message": "body",
            "priority": 4,
            "tags": ["media", "ops", "import", "movie"],
            "click": "https://t.me/test_channel/42"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "1" })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/fallback"))
        .and(body_json(json!({
            "topic": "alerts",
            "title": "默认标题",
            "message": "body",
            "priority": 2,
            "tags": ["media", "ops"]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "2" })))
        .expect(1)
        .mount(&server)
        .await;

    let override_sender = NtfySender::try_new(
        &format!("{}/override", server.uri()),
        NtfyAuth::None,
        "alerts",
        "默认标题",
        2,
        vec!["media".to_owned(), "ops".to_owned()],
    )
    .unwrap();
    override_sender
        .send(
            &Message::new("body", None)
                .with_title("  电影入库完成  ")
                .with_priority(NotificationPriority::High)
                .with_tags(["ops", "import", " ", "movie", "import"])
                .with_click_url("  https://t.me/test_channel/42  "),
        )
        .await
        .unwrap();

    // Blank title, None priority, and invalid click_url fall back gracefully without failing send.
    let fallback_sender = NtfySender::try_new(
        &format!("{}/fallback", server.uri()),
        NtfyAuth::None,
        "alerts",
        "默认标题",
        2,
        vec!["media".to_owned(), "ops".to_owned()],
    )
    .unwrap();
    fallback_sender
        .send(
            &Message::new("body", None)
                .with_title("   ")
                .with_click_url("javascript:alert(1)"),
        )
        .await
        .unwrap();

    // Verify all 4 priority enum mappings.
    for (prio, expected) in [
        (NotificationPriority::Low, 2),
        (NotificationPriority::Normal, 3),
        (NotificationPriority::High, 4),
        (NotificationPriority::Urgent, 5),
    ] {
        let route = format!("/prio-{expected}");
        Mock::given(method("POST"))
            .and(path(route.as_str()))
            .and(body_json(json!({
                "topic": "alerts",
                "title": "BigBrother",
                "message": "ping",
                "priority": expected
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "p" })))
            .expect(1)
            .mount(&server)
            .await;

        NtfySender::try_new(
            &format!("{}{route}", server.uri()),
            NtfyAuth::None,
            "alerts",
            "   ",
            1,
            Vec::new(),
        )
        .unwrap()
        .send(&Message::new("ping", None).with_priority(prio))
        .await
        .unwrap();
    }

    server.verify().await;
}

#[test]
fn render_telegram_message_text_appends_click_url_only_when_missing() {
    let without_url = Message::new("plain body", None)
        .with_title("Ignored Title")
        .with_priority(NotificationPriority::Urgent)
        .with_tags(["import", "movie"]);
    assert_eq!(render_telegram_message_text(&without_url), "plain body");

    let with_missing_url =
        Message::new("plain body", None).with_click_url("https://t.me/test_channel/77");
    assert_eq!(
        render_telegram_message_text(&with_missing_url),
        "plain body\n\n🔗 https://t.me/test_channel/77"
    );

    let already_included = Message::new("导入完成\n\n源消息: https://t.me/test_channel/77", None)
        .with_click_url("https://t.me/test_channel/77");
    assert_eq!(
        render_telegram_message_text(&already_included),
        "导入完成\n\n源消息: https://t.me/test_channel/77"
    );

    let empty_body = Message::new("", None).with_click_url("https://t.me/test_channel/77");
    assert_eq!(
        render_telegram_message_text(&empty_body),
        "🔗 https://t.me/test_channel/77"
    );
}

#[tokio::test]
async fn telegram_sender_preserves_reply_to_and_appends_missing_click_url() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/bot111:tok/SendMessage"))
        .and(body_partial_json(json!({
            "chat_id": 1001,
            "text": "导入完成\n\n🔗 https://t.me/test_channel/55",
            "reply_parameters": { "message_id": 9 }
        })))
        .respond_with(ok_telegram_response(
            1001,
            "导入完成\n\n🔗 https://t.me/test_channel/55",
        ))
        .expect(1)
        .mount(&server)
        .await;

    let bot = super::telegram::build_telegram_bot("111:tok", Some(&server.uri())).unwrap();
    let sender = TelegramBotSender::new(bot, 1001);
    sender
        .send(
            &Message::new("导入完成", Some(9))
                .with_title("Should Not Duplicate")
                .with_priority(NotificationPriority::High)
                .with_tags(["import"])
                .with_click_url("https://t.me/test_channel/55"),
        )
        .await
        .unwrap();

    server.verify().await;
}
