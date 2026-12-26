use std::time::Duration;

use bigbrother_application::import::ImportedMedia;
use bigbrother_application::ports::{Event, Message as OutboundMessage, NotificationPriority};
use bigbrother_domain::error::AppError;

use super::{
    SourceContext, TelegramSourceContext, append_source_message_link_suffix,
    format_source_notification_text, send_import_error, send_import_results,
    send_observation_feedback,
};
use crate::{reply::TelegramReply, test_support::InMemoryEventPublisher};

fn channel_context(link: &str) -> SourceContext {
    SourceContext::Telegram(TelegramSourceContext {
        channel_post: true,
        reply_to_message_id: None,
        source_chat_id: -1001234567890,
        source_message_id: 321,
        source_message_link: Some(link.to_owned()),
    })
}

fn dm_context(reply_to: i32) -> SourceContext {
    SourceContext::Telegram(TelegramSourceContext {
        channel_post: false,
        reply_to_message_id: Some(reply_to),
        source_chat_id: 42,
        source_message_id: reply_to,
        source_message_link: None,
    })
}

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
        Some(&dm_context(7)),
    );

    assert_eq!(text, "开始处理分享: https://115.com/s/share-id?rc=abc");
}

#[test]
fn appends_source_message_link_suffix_for_channel_notification_formatting() {
    let text = format_source_notification_text(
        "开始处理分享: https://115.com/s/share-id?rc=abc",
        Some(&channel_context("https://t.me/c/1234567890/321")),
    );

    assert_eq!(
        text,
        "开始处理分享: https://115.com/s/share-id?rc=abc\n\n源消息: https://t.me/c/1234567890/321"
    );
}

#[tokio::test]
async fn import_and_observation_notifications_route_replies_and_structured_broadcasts() {
    let bus = InMemoryEventPublisher::default();
    let ch_ctx = channel_context("https://t.me/c/1234567890/321");
    let dm_ctx = dm_context(9);

    let movie_ok = ImportedMedia::Movie {
        title: "Inception".to_owned(),
        year: "2010".to_owned(),
        size: 1024,
        cost: Duration::from_secs(1),
        has_failed: false,
    };
    let movie_fail = ImportedMedia::Movie {
        title: "Dune".to_owned(),
        year: "2021".to_owned(),
        size: 1024,
        cost: Duration::from_secs(2),
        has_failed: true,
    };
    let tv_ok = ImportedMedia::Tv {
        name: "Show".to_owned(),
        year: "2024".to_owned(),
        season: 1,
        episodes: vec![1],
        missing_episodes: Vec::new(),
        max_episode_number: 1,
        total_size: 1024,
        number_of_episodes: 1,
        cost: Duration::from_secs(1),
        has_failed: false,
        failed_episodes: Vec::new(),
    };
    let tv_fail = ImportedMedia::Tv {
        name: "Show".to_owned(),
        year: "2024".to_owned(),
        season: 1,
        episodes: Vec::new(),
        missing_episodes: Vec::new(),
        max_episode_number: 0,
        total_size: 0,
        number_of_episodes: 1,
        cost: Duration::from_secs(1),
        has_failed: true,
        failed_episodes: vec![2],
    };
    let skipped = ImportedMedia::Skipped {
        count: 1,
        files: vec!["sample.txt".to_owned()],
    };

    send_import_results(
        &bus,
        Some(&ch_ctx),
        None,
        &[movie_ok.clone(), movie_fail, tv_ok, tv_fail, skipped],
    )
    .await;
    send_import_results(&bus, Some(&dm_ctx), Some(9), &[movie_ok]).await;
    send_import_results(&bus, Some(&ch_ctx), None, &[]).await;
    send_import_error(
        &bus,
        Some(&ch_ctx),
        None,
        "分享处理失败",
        &AppError::InvalidParameter("bad link".to_owned()),
    )
    .await;
    let group_ctx = SourceContext::Telegram(TelegramSourceContext {
        channel_post: false,
        reply_to_message_id: Some(12),
        source_chat_id: -100555,
        source_message_id: 12,
        source_message_link: None,
    });
    send_observation_feedback(&bus, Some(&dm_ctx), Some(9), "import_start", "开始处理").await;
    send_observation_feedback(
        &bus,
        Some(&group_ctx),
        Some(12),
        "import_start",
        "群组开始处理",
    )
    .await;

    let events = bus.recorded_events();
    assert_eq!(events.len(), 10);

    let parse_notif = |idx: usize| -> OutboundMessage {
        assert_eq!(events[idx].event_name, OutboundMessage::NAME);
        serde_json::from_str(&events[idx].payload).unwrap()
    };
    let parse_reply = |idx: usize| -> TelegramReply {
        assert_eq!(events[idx].event_name, TelegramReply::NAME);
        serde_json::from_str(&events[idx].payload).unwrap()
    };

    let n0 = parse_notif(0);
    assert_eq!(n0.title.as_deref(), Some("电影入库完成"));
    assert_eq!(n0.priority, None);
    assert_eq!(n0.tags, vec!["import", "movie"]);
    assert_eq!(
        n0.click_url.as_deref(),
        Some("https://t.me/c/1234567890/321")
    );
    assert!(n0.message.contains("源消息: https://t.me/c/1234567890/321"));

    let n1 = parse_notif(1);
    assert_eq!(n1.title.as_deref(), Some("电影入库失败"));
    assert_eq!(n1.priority, Some(NotificationPriority::High));
    assert_eq!(n1.tags, vec!["import", "error"]);

    let n2 = parse_notif(2);
    assert_eq!(n2.title.as_deref(), Some("剧集入库完成"));
    assert_eq!(n2.priority, None);
    assert_eq!(n2.tags, vec!["import", "tv"]);

    let n3 = parse_notif(3);
    assert_eq!(n3.title.as_deref(), Some("剧集入库失败"));
    assert_eq!(n3.priority, Some(NotificationPriority::High));
    assert_eq!(n3.tags, vec!["import", "error"]);

    let n4 = parse_notif(4);
    assert_eq!(n4.title.as_deref(), Some("部分文件未识别"));
    assert_eq!(n4.priority, None);
    assert_eq!(n4.tags, vec!["import", "skipped"]);

    // DM import routes to SendTelegramReply without source link suffix and leaves chat_id unset so it follows sources.telegram.user_id.
    let r5 = parse_reply(5);
    assert_eq!(r5.reply_to, 9);
    assert_eq!(r5.chat_id, None);
    assert!(!r5.message.contains("源消息:"));

    // No new media.
    let n6 = parse_notif(6);
    assert_eq!(n6.title.as_deref(), Some("无新媒体入库"));
    assert_eq!(n6.priority, Some(NotificationPriority::Low));
    assert_eq!(n6.tags, vec!["import"]);
    assert_eq!(
        n6.click_url.as_deref(),
        Some("https://t.me/c/1234567890/321")
    );

    // Import error.
    let n7 = parse_notif(7);
    assert_eq!(n7.title.as_deref(), Some("分享处理失败"));
    assert_eq!(n7.priority, Some(NotificationPriority::High));
    assert_eq!(n7.tags, vec!["import", "error"]);
    assert_eq!(
        n7.click_url.as_deref(),
        Some("https://t.me/c/1234567890/321")
    );

    // Interactive feedback routes to SendTelegramReply; DM leaves chat_id unset while groups preserve chat_id.
    let r8 = parse_reply(8);
    assert_eq!(r8.reply_to, 9);
    assert_eq!(r8.chat_id, None);
    assert_eq!(r8.message, "开始处理");

    let r9 = parse_reply(9);
    assert_eq!(r9.reply_to, 12);
    assert_eq!(r9.chat_id, Some(-100555));
    assert_eq!(r9.message, "群组开始处理");
}
