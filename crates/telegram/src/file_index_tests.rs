use super::*;
use serde_json::json;
use teloxide::types::Message;

#[test]
fn message_description_ignores_fslink_lines() {
    let description = message_description_from_text(
        "资源说明\n123FSLinkV2$aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa#100#movie.mkv",
    );

    assert_eq!(description.as_deref(), Some("资源说明"));
}

#[test]
fn message_description_returns_none_for_fslink_only_text() {
    let description =
        message_description_from_text("123FSLinkV2$aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa#100#movie.mkv");

    assert_eq!(description, None);
}

#[test]
fn extract_media_sources_ignores_unsupported_links() {
    for text in [
        "https://www.themoviedb.org/tv/314784",
        "https://cloud.189.cn/t/share189",
        "https://cloud.189.cn/web/share?code=share189",
    ] {
        let msg: Message = serde_json::from_value(json!({
            "message_id": 1,
            "date": 1_700_000_000,
            "chat": {
                "id": 42,
                "type": "private"
            },
            "text": text
        }))
        .unwrap();

        assert!(extract_media_sources(&msg).is_empty(), "{text}");
    }
}

#[test]
fn extract_media_sources_keeps_supported_share_links_and_deduplicates_them() {
    let msg: Message = serde_json::from_value(json!({
        "message_id": 1,
        "date": 1_700_000_000,
        "chat": {
            "id": 42,
            "type": "private"
        },
        "text": "https://115.com/s/share-id?rc=abc\nhttps://115.com/s/share-id?rc=abc\nhttps://www.themoviedb.org/tv/314784"
    }))
    .unwrap();

    assert_eq!(
        extract_media_sources(&msg),
        vec![MediaSource::ShareUrl(
            "https://115.com/s/share-id?rc=abc".to_string()
        )]
    );
}

#[test]
fn process_media_sources_deserializes_legacy_payload_shape() {
    let payload: ProcessMediaSources = serde_json::from_value(json!({
        "source": {
            "ShareUrl": "https://115.com/s/share-id?rc=abc"
        },
        "description": "资源说明",
        "channel_post": true,
        "reply_to_message_id": null
    }))
    .unwrap();

    assert!(matches!(
        payload.source,
        MediaSource::ShareUrl(ref url) if url == "https://115.com/s/share-id?rc=abc"
    ));
    assert_eq!(payload.description.as_deref(), Some("资源说明"));
    assert!(payload.channel_post);
    assert_eq!(payload.reply_to_message_id, None);
}

#[test]
fn process_media_sources_deserializes_new_telegram_source_context_shape() {
    let payload: ProcessMediaSources = serde_json::from_value(json!({
        "source": {
            "ShareUrl": "https://115.com/s/share-id?rc=abc"
        },
        "description": "资源说明",
        "source_context": {
            "telegram": {
                "channel_post": true,
                "reply_to_message_id": null,
                "source_chat_id": -1001234567890i64,
                "source_message_id": 321,
                "source_message_link": "https://t.me/c/1234567890/321"
            }
        }
    }))
    .unwrap();

    assert!(matches!(
        payload.source,
        MediaSource::ShareUrl(ref url) if url == "https://115.com/s/share-id?rc=abc"
    ));
    assert_eq!(payload.description.as_deref(), Some("资源说明"));
}

#[test]
fn process_media_sources_tg_document_deserializes_legacy_and_roundtrips_stage_key() {
    let legacy: ProcessMediaSources = serde_json::from_value(json!({
        "source": {
            "TgDocument": {
                "file_id": "doc-legacy",
                "file_name": "legacy.json"
            }
        },
        "description": null,
        "telegram_bot_key": "bot-hash-a"
    }))
    .unwrap();
    assert_eq!(legacy.telegram_bot_key.as_deref(), Some("bot-hash-a"));
    assert_eq!(legacy.staged_document_key, None);

    let staged = ProcessMediaSources {
        staged_document_key: Some("tgdoc-1-2-3.bin".to_owned()),
        ..legacy
    };
    let encoded = serde_json::to_value(&staged).unwrap();
    assert_eq!(encoded["staged_document_key"], "tgdoc-1-2-3.bin");
    let decoded: ProcessMediaSources = serde_json::from_value(encoded).unwrap();
    assert_eq!(
        decoded.staged_document_key.as_deref(),
        Some("tgdoc-1-2-3.bin")
    );
}

#[test]
fn builds_public_channel_source_message_link() {
    let msg: Message = serde_json::from_value(json!({
        "message_id": 321,
        "date": 1_700_000_000,
        "chat": {
            "id": -1001234567890i64,
            "title": "公开频道",
            "username": "cookie_gy",
            "type": "channel"
        },
        "sender_chat": {
            "id": -1001234567890i64,
            "title": "公开频道",
            "username": "cookie_gy",
            "type": "channel"
        }
    }))
    .unwrap();

    let context = telegram_source_context_from_message(&msg, true, None);

    assert_eq!(
        context.source_message_link(),
        Some("https://t.me/cookie_gy/321")
    );
}

#[test]
fn builds_private_channel_source_message_link() {
    let msg: Message = serde_json::from_value(json!({
        "message_id": 321,
        "date": 1_700_000_000,
        "chat": {
            "id": -1001234567890i64,
            "title": "私有频道",
            "type": "channel"
        },
        "sender_chat": {
            "id": -1001234567890i64,
            "title": "私有频道",
            "type": "channel"
        }
    }))
    .unwrap();

    let context = telegram_source_context_from_message(&msg, true, None);

    assert_eq!(
        context.source_message_link(),
        Some("https://t.me/c/1234567890/321")
    );
}
