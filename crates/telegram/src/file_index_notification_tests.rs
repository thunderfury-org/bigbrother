use super::{
    SourceContext, TelegramSourceContext, append_source_message_link_suffix,
    format_source_notification_text,
};

#[test]
fn appends_source_message_link_suffix_for_channel_source() {
    let text = append_source_message_link_suffix(
        "开始处理分享: https://115.com/s/share-id?rc=abc",
        Some("https://t.me/c/cookie_gy/123"),
    );

    assert_eq!(
        text,
        "开始处理分享: https://115.com/s/share-id?rc=abc\n\n源消息: https://t.me/c/cookie_gy/123"
    );
}

#[test]
fn does_not_append_source_message_link_suffix_for_dm_source() {
    let text = format_source_notification_text(
        "开始处理分享: https://115.com/s/share-id?rc=abc",
        Some(&SourceContext::Telegram(TelegramSourceContext {
            channel_post: false,
            reply_to_message_id: Some(7),
            source_chat_id: 42,
            source_message_id: 7,
            source_message_link: None,
        })),
    );

    assert_eq!(text, "开始处理分享: https://115.com/s/share-id?rc=abc");
}

#[test]
fn appends_source_message_link_suffix_for_channel_notification_formatting() {
    let text = format_source_notification_text(
        "开始处理分享: https://115.com/s/share-id?rc=abc",
        Some(&SourceContext::Telegram(TelegramSourceContext {
            channel_post: true,
            reply_to_message_id: None,
            source_chat_id: -1001234567890,
            source_message_id: 321,
            source_message_link: Some("https://t.me/c/1234567890/321".to_string()),
        })),
    );

    assert_eq!(
        text,
        "开始处理分享: https://115.com/s/share-id?rc=abc\n\n源消息: https://t.me/c/1234567890/321"
    );
}
