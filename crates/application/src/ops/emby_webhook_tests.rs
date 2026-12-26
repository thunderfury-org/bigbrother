use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use chrono::{DateTime, Utc};
use tokio::time::{Duration, advance};

use super::*;
use crate::ports::{Event, EventPublisher, Message};
use bigbrother_domain::error::AppError;

#[derive(Clone, Default)]
struct RecordingPublisher {
    events: Arc<Mutex<Vec<Message>>>,
    fail_next: Arc<AtomicBool>,
}

impl RecordingPublisher {
    fn messages(&self) -> Vec<Message> {
        self.events.lock().unwrap().clone()
    }

    fn clear(&self) {
        self.events.lock().unwrap().clear();
    }

    fn fail_next_publish(&self) {
        self.fail_next.store(true, Ordering::SeqCst);
    }
}

#[async_trait::async_trait]
impl EventPublisher for RecordingPublisher {
    async fn publish_raw(&self, event_name: &'static str, payload_json: String) -> AppResult<()> {
        assert_eq!(event_name, Message::NAME);
        if self.fail_next.swap(false, Ordering::SeqCst) {
            return Err(AppError::Internal("simulated publish failure".to_owned()));
        }
        let msg: Message = serde_json::from_str(&payload_json)?;
        self.events.lock().unwrap().push(msg);
        Ok(())
    }

    async fn publish_raw_at(
        &self,
        event_name: &'static str,
        payload_json: String,
        _next_attempt_at: DateTime<Utc>,
    ) -> AppResult<()> {
        self.publish_raw(event_name, payload_json).await
    }
}

fn parse(json: serde_json::Value) -> EmbyWebhookPayload {
    let bytes = serde_json::to_vec(&json).unwrap();
    parse_emby_webhook_payload(&bytes).unwrap()
}

#[test]
fn parse_rejects_missing_or_blank_event_and_accepts_numeric_ids() {
    assert!(parse_emby_webhook_payload(br#"{"Item":{"Type":"Movie"}}"#).is_err());
    assert!(parse_emby_webhook_payload(br#"{"Event":"   "}"#).is_err());
    assert!(parse_emby_webhook_payload(br#"not json"#).is_err());

    let parsed = parse(serde_json::json!({
        "Event": "library.new",
        "Server": { "Id": 42, "Name": "Home Emby" },
        "Item": { "Id": 1001, "SeriesId": 900, "Type": "Episode", "Genres": null },
        "ExtraUnknownField": { "nested": true }
    }));
    assert_eq!(parsed.server.unwrap().id.as_deref(), Some("42"));
    let item = parsed.item.unwrap();
    assert_eq!(item.id.as_deref(), Some("1001"));
    assert_eq!(item.series_id.as_deref(), Some("900"));
    assert_eq!(item.genres, None);
}

#[tokio::test(start_paused = true)]
async fn strict_filter_ignores_non_library_new_and_non_movie_episode_types() {
    let publisher = RecordingPublisher::default();
    let svc = EmbyWebhookService::new(Arc::new(publisher.clone()));

    let ignored_cases = [
        serde_json::json!({ "Event": "system.webhooktest", "Server": { "Id": "s1" } }),
        serde_json::json!({ "Event": "playback.start", "Item": { "Type": "Movie", "Name": "A" } }),
        serde_json::json!({ "Event": "library.new" }),
        serde_json::json!({ "Event": "library.new", "Item": { "Type": "Series", "Name": "Show" } }),
        serde_json::json!({ "Event": "library.new", "Item": { "Type": "Season", "Name": "S1" } }),
        serde_json::json!({ "Event": "library.new", "Item": { "Type": "Audio", "Name": "Song" } }),
        serde_json::json!({ "Event": "library.new", "Item": { "Type": "MusicAlbum", "Name": "Album" } }),
        serde_json::json!({ "Event": "library.new", "Item": { "Type": "BoxSet", "Name": "Set" } }),
        serde_json::json!({ "Event": "library.new", "Item": { "Type": "Trailer", "Name": "T" } }),
        serde_json::json!({ "Event": "library.new", "Item": { "Type": "Video", "Name": "V" } }),
    ];

    for case in ignored_cases {
        let outcome = svc.handle_payload(parse(case)).await.unwrap();
        assert_eq!(outcome, EmbyWebhookOutcome::Ignored);
    }

    assert_eq!(svc.shutdown_and_flush().await, 0);
    assert!(publisher.messages().is_empty());
}

#[tokio::test(start_paused = true)]
async fn movie_formats_full_and_minimal_fields_and_truncates_overview() {
    let publisher = RecordingPublisher::default();
    let svc = EmbyWebhookService::new(Arc::new(publisher.clone()));

    let long_overview = "一".repeat(125);
    let expected_overview = format!("{}…", "一".repeat(120));

    let full = parse(serde_json::json!({
        "Event": "library.new",
        "Server": { "Id": "srv-1", "Name": "客厅 Emby" },
        "Item": {
            "Id": "m-1",
            "Name": "沙丘2",
            "Type": "Movie",
            "ProductionYear": 2024,
            "CommunityRating": 8.64,
            "Genres": ["科幻", " 冒险 ", "", "剧情"],
            "Overview": format!("  {long_overview}  ")
        }
    }));
    assert_eq!(
        svc.handle_payload(full).await.unwrap(),
        EmbyWebhookOutcome::Published
    );

    let minimal = parse(serde_json::json!({
        "Event": "library.new",
        "Server": { "Id": "srv-1", "Name": "客厅 Emby" },
        "Item": {
            "Id": "m-2",
            "Name": "无年份电影",
            "Type": "Movie",
            "Genres": ["   "],
            "Overview": "   "
        }
    }));
    assert_eq!(
        svc.handle_payload(minimal).await.unwrap(),
        EmbyWebhookOutcome::Published
    );

    let messages = publisher.messages();
    assert_eq!(messages.len(), 2);

    assert_eq!(messages[0].title.as_deref(), Some("Emby 电影入库"));
    assert_eq!(messages[0].tags, vec!["emby", "movie"]);
    assert_eq!(messages[0].priority, None);
    assert_eq!(messages[0].click_url, None);
    assert_eq!(messages[0].channel_id, None);
    assert_eq!(
        messages[0].message,
        format!(
            "🎬 Emby 新电影入库：沙丘2 (2024)\n⭐ 评分：8.6\n🏷️ 类型：科幻 / 冒险 / 剧情\n📝 简介：{expected_overview}"
        )
    );
    assert!(!messages[0].message.contains("客厅 Emby"));

    assert_eq!(messages[1].message, "🎬 Emby 新电影入库：无年份电影");
    svc.shutdown_and_flush().await;
}

#[tokio::test(start_paused = true)]
async fn movie_deduplicates_within_60s_per_server_and_recovers_after_publish_error() {
    let publisher = RecordingPublisher::default();
    let svc = EmbyWebhookService::new(Arc::new(publisher.clone()));

    let make_movie = |server_id: &str, item_id: Option<&str>, name: &str| {
        parse(serde_json::json!({
            "Event": "library.new",
            "Server": { "Id": server_id },
            "Item": { "Id": item_id, "Name": name, "Type": "Movie" }
        }))
    };

    assert_eq!(
        svc.handle_payload(make_movie("s1", Some("m1"), "Dune"))
            .await
            .unwrap(),
        EmbyWebhookOutcome::Published
    );
    // Duplicate within 59s is deduplicated
    advance(Duration::from_secs(59)).await;
    assert_eq!(
        svc.handle_payload(make_movie("s1", Some("m1"), "Dune"))
            .await
            .unwrap(),
        EmbyWebhookOutcome::Deduplicated
    );
    // Different server_id or item_id is not deduplicated
    assert_eq!(
        svc.handle_payload(make_movie("s2", Some("m1"), "Dune"))
            .await
            .unwrap(),
        EmbyWebhookOutcome::Published
    );
    assert_eq!(
        svc.handle_payload(make_movie("s1", Some("m2"), "Arrival"))
            .await
            .unwrap(),
        EmbyWebhookOutcome::Published
    );
    // Missing item_id is never deduplicated
    assert_eq!(
        svc.handle_payload(make_movie("s1", None, "NoId"))
            .await
            .unwrap(),
        EmbyWebhookOutcome::Published
    );
    assert_eq!(
        svc.handle_payload(make_movie("s1", None, "NoId"))
            .await
            .unwrap(),
        EmbyWebhookOutcome::Published
    );

    // At t = 60s, s1/m1 is accepted again
    advance(Duration::from_secs(1)).await;
    assert_eq!(
        svc.handle_payload(make_movie("s1", Some("m1"), "Dune"))
            .await
            .unwrap(),
        EmbyWebhookOutcome::Published
    );

    // Publish failure must not poison dedup cache
    publisher.fail_next_publish();
    assert!(
        svc.handle_payload(make_movie("s1", Some("m-fail"), "RetryMe"))
            .await
            .is_err()
    );
    assert_eq!(
        svc.handle_payload(make_movie("s1", Some("m-fail"), "RetryMe"))
            .await
            .unwrap(),
        EmbyWebhookOutcome::Published
    );

    assert_eq!(publisher.messages().len(), 7);
    svc.shutdown_and_flush().await;
}

#[tokio::test(start_paused = true)]
async fn single_episode_formats_cleanly_and_omits_redundant_titles() {
    let publisher = RecordingPublisher::default();
    let svc = EmbyWebhookService::new(Arc::new(publisher.clone()));

    let with_name = parse(serde_json::json!({
        "Event": "library.new",
        "Server": { "Id": "s1" },
        "Item": {
            "Type": "Episode",
            "SeriesId": "ser-1",
            "SeriesName": "人生切割术",
            "ParentIndexNumber": 1,
            "IndexNumber": 5,
            "Name": "冷港",
            "Overview": "第一行\n  第二行  "
        }
    }));
    assert_eq!(
        svc.handle_payload(with_name).await.unwrap(),
        EmbyWebhookOutcome::QueuedForAggregation
    );
    advance(Duration::from_secs(5)).await;
    tokio::task::yield_now().await;

    let messages = publisher.messages();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].title.as_deref(), Some("Emby 剧集入库"));
    assert_eq!(messages[0].tags, vec!["emby", "tv"]);
    assert_eq!(messages[0].priority, None);
    assert_eq!(messages[0].click_url, None);
    assert_eq!(
        messages[0].message,
        "📺 Emby 新剧集入库：人生切割术 S01E05 - 冷港\n📝 简介：第一行 第二行"
    );

    publisher.clear();
    for redundant in [
        "",
        "5",
        "05",
        "E05",
        "Episode 5",
        "Ep. 5",
        "第 5 集",
        "S01E05",
    ] {
        svc.handle_payload(parse(serde_json::json!({
            "Event": "library.new",
            "Server": { "Id": "s1" },
            "Item": {
                "Type": "Episode",
                "SeriesId": "ser-red",
                "SeriesName": "测试剧",
                "ParentIndexNumber": 1,
                "IndexNumber": 5,
                "Name": redundant
            }
        })))
        .await
        .unwrap();
        advance(Duration::from_secs(5)).await;
        tokio::task::yield_now().await;
        let msgs = publisher.messages();
        assert_eq!(msgs.len(), 1, "redundant name: {redundant:?}");
        assert_eq!(
            msgs[0].message, "📺 Emby 新剧集入库：测试剧 S01E05",
            "redundant name: {redundant:?}"
        );
        publisher.clear();
    }

    svc.shutdown_and_flush().await;
}

#[tokio::test(start_paused = true)]
async fn episode_aggregation_respects_5s_debounce_and_30s_max_wait() {
    let publisher = RecordingPublisher::default();
    let svc = EmbyWebhookService::new(Arc::new(publisher.clone()));

    let make_ep = |ep: i32| {
        parse(serde_json::json!({
            "Event": "library.new",
            "Server": { "Id": "s1" },
            "Item": {
                "Type": "Episode",
                "SeriesId": "ser-debounce",
                "SeriesName": "安多",
                "ParentIndexNumber": 1,
                "IndexNumber": ep,
                "Name": format!("Ep {ep}")
            }
        }))
    };

    // Debounce: t = 0s, 3s, 6s -> must NOT flush at 10s, flushes at 11s
    svc.handle_payload(make_ep(1)).await.unwrap();
    advance(Duration::from_secs(3)).await;
    svc.handle_payload(make_ep(2)).await.unwrap();
    advance(Duration::from_secs(3)).await;
    svc.handle_payload(make_ep(3)).await.unwrap();
    advance(Duration::from_secs(4)).await;
    tokio::task::yield_now().await;
    assert!(publisher.messages().is_empty());

    advance(Duration::from_secs(1)).await;
    tokio::task::yield_now().await;
    let msgs = publisher.messages();
    assert_eq!(msgs.len(), 1);
    assert_eq!(
        msgs[0].message,
        "📺 Emby 新剧集入库：安多 S01 E01-E03（共 3 集）"
    );

    // Max wait: events every 4s (t=0,4,8,12,16,20,24,28) flush at t=30s
    publisher.clear();
    for ep in 1..=8 {
        svc.handle_payload(make_ep(ep)).await.unwrap();
        if ep < 8 {
            advance(Duration::from_secs(4)).await;
        }
    }
    // Currently at t = 28s
    advance(Duration::from_secs(1)).await;
    tokio::task::yield_now().await;
    assert!(publisher.messages().is_empty());

    advance(Duration::from_secs(1)).await;
    tokio::task::yield_now().await;
    let msgs = publisher.messages();
    assert_eq!(msgs.len(), 1);
    assert_eq!(
        msgs[0].message,
        "📺 Emby 新剧集入库：安多 S01 E01-E08（共 8 集）"
    );

    // Next episode at t = 32s starts a fresh batch and flushes at t = 37s
    publisher.clear();
    advance(Duration::from_secs(2)).await;
    svc.handle_payload(make_ep(9)).await.unwrap();
    advance(Duration::from_secs(5)).await;
    tokio::task::yield_now().await;
    let msgs = publisher.messages();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].message, "📺 Emby 新剧集入库：安多 S01E09");

    svc.shutdown_and_flush().await;
}

#[tokio::test(start_paused = true)]
async fn episode_aggregation_expands_ranges_dedups_and_isolates_keys() {
    let publisher = RecordingPublisher::default();
    let svc = EmbyWebhookService::new(Arc::new(publisher.clone()));

    // Multi-episode range + duplicate + gap
    svc.handle_payload(parse(serde_json::json!({
        "Event": "library.new",
        "Server": { "Id": "s1" },
        "Item": {
            "Type": "Episode",
            "SeriesId": "ser-1",
            "SeriesName": "辐射",
            "ParentIndexNumber": 1,
            "IndexNumber": 1,
            "IndexNumberEnd": 3
        }
    })))
    .await
    .unwrap();
    svc.handle_payload(parse(serde_json::json!({
        "Event": "library.new",
        "Server": { "Id": "s1" },
        "Item": {
            "Type": "Episode",
            "SeriesId": "ser-1",
            "SeriesName": "辐射",
            "ParentIndexNumber": 1,
            "IndexNumber": 2
        }
    })))
    .await
    .unwrap();
    svc.handle_payload(parse(serde_json::json!({
        "Event": "library.new",
        "Server": { "Id": "s1" },
        "Item": {
            "Type": "Episode",
            "SeriesId": "ser-1",
            "SeriesName": "辐射",
            "ParentIndexNumber": 1,
            "IndexNumber": 5
        }
    })))
    .await
    .unwrap();

    // Different season (S00 special) and different server_id stay separate
    svc.handle_payload(parse(serde_json::json!({
        "Event": "library.new",
        "Server": { "Id": "s1" },
        "Item": {
            "Type": "Episode",
            "SeriesId": "ser-1",
            "SeriesName": "辐射",
            "ParentIndexNumber": 0,
            "IndexNumber": 1
        }
    })))
    .await
    .unwrap();
    svc.handle_payload(parse(serde_json::json!({
        "Event": "library.new",
        "Server": { "Id": "s2" },
        "Item": {
            "Type": "Episode",
            "SeriesName": "辐射",
            "ParentIndexNumber": 1,
            "IndexNumber": 1
        }
    })))
    .await
    .unwrap();

    // Huge IndexNumberEnd is safely capped to MAX_MULTI_EPISODE_SPAN (100)
    svc.handle_payload(parse(serde_json::json!({
        "Event": "library.new",
        "Server": { "Id": "s3" },
        "Item": {
            "Type": "Episode",
            "SeriesId": "ser-cap",
            "SeriesName": "长番",
            "ParentIndexNumber": 1,
            "IndexNumber": 1,
            "IndexNumberEnd": 999999
        }
    })))
    .await
    .unwrap();

    advance(Duration::from_secs(5)).await;
    tokio::task::yield_now().await;

    let texts: Vec<String> = publisher
        .messages()
        .into_iter()
        .map(|m| m.message)
        .collect();
    assert_eq!(texts.len(), 4);
    assert!(texts.contains(&"📺 Emby 新剧集入库：辐射 S01 E01-E03,E05（共 4 集）".to_owned()));
    assert!(texts.contains(&"📺 Emby 新剧集入库：辐射 S00E01".to_owned()));
    assert!(texts.contains(&"📺 Emby 新剧集入库：辐射 S01E01".to_owned()));
    assert!(texts.contains(&"📺 Emby 新剧集入库：长番 S01 E01-E100（共 100 集）".to_owned()));

    svc.shutdown_and_flush().await;
}

#[tokio::test(start_paused = true)]
async fn duplicate_single_episode_keeps_single_episode_format() {
    let publisher = RecordingPublisher::default();
    let svc = EmbyWebhookService::new(Arc::new(publisher.clone()));

    for _ in 0..2 {
        svc.handle_payload(parse(serde_json::json!({
            "Event": "library.new",
            "Server": { "Id": "s1" },
            "Item": {
                "Type": "Episode",
                "SeriesId": "ser-dup",
                "SeriesName": "黑袍纠察队",
                "ParentIndexNumber": 4,
                "IndexNumber": 1,
                "Name": "百货大楼",
                "Overview": "开篇简介"
            }
        })))
        .await
        .unwrap();
    }

    advance(Duration::from_secs(5)).await;
    tokio::task::yield_now().await;
    let msgs = publisher.messages();
    assert_eq!(msgs.len(), 1);
    assert_eq!(
        msgs[0].message,
        "📺 Emby 新剧集入库：黑袍纠察队 S04E01 - 百货大楼\n📝 简介：开篇简介"
    );
    svc.shutdown_and_flush().await;
}

#[tokio::test(start_paused = true)]
async fn incomplete_episode_bypasses_aggregation_and_publishes_immediately() {
    let publisher = RecordingPublisher::default();
    let svc = EmbyWebhookService::new(Arc::new(publisher.clone()));

    let missing_series = parse(serde_json::json!({
        "Event": "library.new",
        "Item": { "Type": "Episode", "ParentIndexNumber": 1, "IndexNumber": 2, "Name": "迷失" }
    }));
    let missing_season = parse(serde_json::json!({
        "Event": "library.new",
        "Item": { "Type": "Episode", "SeriesName": "某剧", "IndexNumber": 3, "Name": "特殊集" }
    }));
    let missing_ep = parse(serde_json::json!({
        "Event": "library.new",
        "Item": { "Type": "Episode", "SeriesName": "另一剧", "ParentIndexNumber": 2 }
    }));

    assert_eq!(
        svc.handle_payload(missing_series).await.unwrap(),
        EmbyWebhookOutcome::Published
    );
    assert_eq!(
        svc.handle_payload(missing_season).await.unwrap(),
        EmbyWebhookOutcome::Published
    );
    assert_eq!(
        svc.handle_payload(missing_ep).await.unwrap(),
        EmbyWebhookOutcome::Published
    );

    let texts: Vec<String> = publisher
        .messages()
        .into_iter()
        .map(|m| m.message)
        .collect();
    assert_eq!(
        texts,
        vec![
            "📺 Emby 新剧集入库：S01E02 - 迷失",
            "📺 Emby 新剧集入库：某剧 E03 - 特殊集",
            "📺 Emby 新剧集入库：另一剧 S02",
        ]
    );
    svc.shutdown_and_flush().await;
}

#[tokio::test(start_paused = true)]
async fn shutdown_and_flush_persists_pending_batches_before_debounce_elapses() {
    let publisher = RecordingPublisher::default();
    let svc = EmbyWebhookService::new(Arc::new(publisher.clone()));

    svc.handle_payload(parse(serde_json::json!({
        "Event": "library.new",
        "Server": { "Id": "s1" },
        "Item": {
            "Type": "Episode",
            "SeriesId": "ser-flush",
            "SeriesName": "幕府将军",
            "ParentIndexNumber": 1,
            "IndexNumber": 1
        }
    })))
    .await
    .unwrap();
    svc.handle_payload(parse(serde_json::json!({
        "Event": "library.new",
        "Server": { "Id": "s1" },
        "Item": {
            "Type": "Episode",
            "SeriesId": "ser-flush",
            "SeriesName": "幕府将军",
            "ParentIndexNumber": 1,
            "IndexNumber": 2
        }
    })))
    .await
    .unwrap();

    assert!(publisher.messages().is_empty());
    let flushed = svc.shutdown_and_flush().await;
    assert_eq!(flushed, 1);

    let msgs = publisher.messages();
    assert_eq!(msgs.len(), 1);
    assert_eq!(
        msgs[0].message,
        "📺 Emby 新剧集入库：幕府将军 S01 E01-E02（共 2 集）"
    );
}
