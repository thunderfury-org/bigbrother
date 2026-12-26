use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use bigbrother_application::import::ImportedMedia;
use bigbrother_application::ports::{
    Message as OutboundMessage, MessageSender, NotificationPriority,
};
use bigbrother_domain::error::{AppError, AppResult};

use super::{
    SourceContext, TelegramSourceContext, append_source_message_link_suffix,
    format_source_notification_text, send_import_error, send_import_results,
    send_observation_notification,
};

#[derive(Clone, Default)]
struct RecordingSender {
    payloads: Arc<Mutex<Vec<OutboundMessage>>>,
}

impl MessageSender for RecordingSender {
    async fn send(&self, payload: &OutboundMessage) -> AppResult<()> {
        self.payloads.lock().unwrap().push(payload.clone());
        Ok(())
    }
}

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
async fn import_and_observation_notifications_populate_structured_metadata() {
    let sender = RecordingSender::default();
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
        &sender,
        Some(&ch_ctx),
        None,
        &[movie_ok.clone(), movie_fail, tv_ok, tv_fail, skipped],
    )
    .await;
    send_import_results(&sender, Some(&dm_ctx), Some(9), &[movie_ok]).await;
    send_import_results(&sender, Some(&ch_ctx), None, &[]).await;
    send_import_error(
        &sender,
        Some(&ch_ctx),
        None,
        "分享处理失败",
        &AppError::InvalidParameter("bad link".to_owned()),
    )
    .await;
    send_observation_notification(&sender, Some(&dm_ctx), Some(9), "import_start", "开始处理")
        .await;

    let payloads = sender.payloads.lock().unwrap();
    assert_eq!(payloads.len(), 9);

    assert_eq!(payloads[0].title.as_deref(), Some("电影入库完成"));
    assert_eq!(payloads[0].priority, None);
    assert_eq!(payloads[0].tags, vec!["import", "movie"]);
    assert_eq!(
        payloads[0].click_url.as_deref(),
        Some("https://t.me/c/1234567890/321")
    );
    assert!(
        payloads[0]
            .message
            .contains("源消息: https://t.me/c/1234567890/321")
    );

    assert_eq!(payloads[1].title.as_deref(), Some("电影入库失败"));
    assert_eq!(payloads[1].priority, Some(NotificationPriority::High));
    assert_eq!(payloads[1].tags, vec!["import", "error"]);

    assert_eq!(payloads[2].title.as_deref(), Some("剧集入库完成"));
    assert_eq!(payloads[2].priority, None);
    assert_eq!(payloads[2].tags, vec!["import", "tv"]);

    assert_eq!(payloads[3].title.as_deref(), Some("剧集入库失败"));
    assert_eq!(payloads[3].priority, Some(NotificationPriority::High));
    assert_eq!(payloads[3].tags, vec!["import", "error"]);

    assert_eq!(payloads[4].title.as_deref(), Some("部分文件未识别"));
    assert_eq!(payloads[4].priority, None);
    assert_eq!(payloads[4].tags, vec!["import", "skipped"]);

    // DM import keeps reply_to and omits click_url & suffix.
    assert_eq!(payloads[5].title.as_deref(), Some("电影入库完成"));
    assert_eq!(payloads[5].reply_to, Some(9));
    assert_eq!(payloads[5].click_url, None);
    assert!(!payloads[5].message.contains("源消息:"));

    // No new media.
    assert_eq!(payloads[6].title.as_deref(), Some("无新媒体入库"));
    assert_eq!(payloads[6].priority, Some(NotificationPriority::Low));
    assert_eq!(payloads[6].tags, vec!["import"]);
    assert_eq!(
        payloads[6].click_url.as_deref(),
        Some("https://t.me/c/1234567890/321")
    );

    // Import error.
    assert_eq!(payloads[7].title.as_deref(), Some("分享处理失败"));
    assert_eq!(payloads[7].priority, Some(NotificationPriority::High));
    assert_eq!(payloads[7].tags, vec!["import", "error"]);
    assert_eq!(
        payloads[7].click_url.as_deref(),
        Some("https://t.me/c/1234567890/321")
    );

    // Observation notification leaves optional metadata empty while keeping reply_to.
    assert_eq!(payloads[8].title, None);
    assert_eq!(payloads[8].priority, None);
    assert!(payloads[8].tags.is_empty());
    assert_eq!(payloads[8].click_url, None);
    assert_eq!(payloads[8].reply_to, Some(9));
}
