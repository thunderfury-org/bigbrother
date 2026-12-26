use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use chrono::{DateTime, Utc};
use tokio::time::{Duration, Instant, advance};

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

fn event_with_item(
    event: &str,
    server_id: Option<&str>,
    item: EmbyWebhookItem,
) -> EmbyWebhookEvent {
    EmbyWebhookEvent {
        event: event.to_owned(),
        server: server_id.map(|id| EmbyWebhookServer {
            id: Some(id.to_owned()),
            name: Some("客厅 Emby".to_owned()),
        }),
        item: Some(item),
    }
}

fn blank_item() -> EmbyWebhookItem {
    EmbyWebhookItem {
        id: None,
        name: None,
        item_type: None,
        production_year: None,
        community_rating: None,
        genres: None,
        overview: None,
        series_name: None,
        series_id: None,
        season_number: None,
        episode_number: None,
        episode_number_end: None,
    }
}

#[tokio::test(start_paused = true)]
async fn strict_filter_ignores_non_library_new_and_non_movie_episode_types() {
    let publisher = RecordingPublisher::default();
    let svc = EmbyWebhookService::new(Arc::new(publisher.clone()));

    let mut ignored_cases = vec![
        EmbyWebhookEvent {
            event: "system.webhooktest".to_owned(),
            server: Some(EmbyWebhookServer {
                id: Some("s1".to_owned()),
                name: None,
            }),
            item: None,
        },
        EmbyWebhookEvent {
            event: "library.new".to_owned(),
            server: None,
            item: None,
        },
        event_with_item(
            "playback.start",
            None,
            EmbyWebhookItem {
                item_type: Some("Movie".to_owned()),
                name: Some("A".to_owned()),
                ..blank_item()
            },
        ),
    ];
    for item_type in [
        "Series",
        "Season",
        "Audio",
        "MusicAlbum",
        "BoxSet",
        "Trailer",
        "Video",
    ] {
        ignored_cases.push(event_with_item(
            "library.new",
            None,
            EmbyWebhookItem {
                item_type: Some(item_type.to_owned()),
                name: Some("Ignored".to_owned()),
                ..blank_item()
            },
        ));
    }

    for case in ignored_cases {
        let outcome = svc.handle_event(case).await.unwrap();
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

    let full = event_with_item(
        "library.new",
        Some("srv-1"),
        EmbyWebhookItem {
            id: Some("m-1".to_owned()),
            name: Some("沙丘2".to_owned()),
            item_type: Some("Movie".to_owned()),
            production_year: Some(2024),
            community_rating: Some(8.64),
            genres: Some(vec![
                "科幻".to_owned(),
                " 冒险 ".to_owned(),
                "".to_owned(),
                "剧情".to_owned(),
            ]),
            overview: Some(format!("  {long_overview}  ")),
            ..blank_item()
        },
    );
    assert_eq!(
        svc.handle_event(full).await.unwrap(),
        EmbyWebhookOutcome::Published
    );

    let minimal = event_with_item(
        "library.new",
        Some("srv-1"),
        EmbyWebhookItem {
            id: Some("m-2".to_owned()),
            name: Some("无年份电影".to_owned()),
            item_type: Some("Movie".to_owned()),
            genres: Some(vec!["   ".to_owned()]),
            overview: Some("   ".to_owned()),
            ..blank_item()
        },
    );
    assert_eq!(
        svc.handle_event(minimal).await.unwrap(),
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
        event_with_item(
            "library.new",
            Some(server_id),
            EmbyWebhookItem {
                id: item_id.map(str::to_owned),
                name: Some(name.to_owned()),
                item_type: Some("Movie".to_owned()),
                ..blank_item()
            },
        )
    };

    assert_eq!(
        svc.handle_event(make_movie("s1", Some("m1"), "Dune"))
            .await
            .unwrap(),
        EmbyWebhookOutcome::Published
    );
    advance(Duration::from_secs(59)).await;
    assert_eq!(
        svc.handle_event(make_movie("s1", Some("m1"), "Dune"))
            .await
            .unwrap(),
        EmbyWebhookOutcome::Deduplicated
    );
    assert_eq!(
        svc.handle_event(make_movie("s2", Some("m1"), "Dune"))
            .await
            .unwrap(),
        EmbyWebhookOutcome::Published
    );
    assert_eq!(
        svc.handle_event(make_movie("s1", Some("m2"), "Arrival"))
            .await
            .unwrap(),
        EmbyWebhookOutcome::Published
    );
    assert_eq!(
        svc.handle_event(make_movie("s1", None, "NoId"))
            .await
            .unwrap(),
        EmbyWebhookOutcome::Published
    );
    assert_eq!(
        svc.handle_event(make_movie("s1", None, "NoId"))
            .await
            .unwrap(),
        EmbyWebhookOutcome::Published
    );

    advance(Duration::from_secs(1)).await;
    assert_eq!(
        svc.handle_event(make_movie("s1", Some("m1"), "Dune"))
            .await
            .unwrap(),
        EmbyWebhookOutcome::Published
    );

    publisher.fail_next_publish();
    assert!(
        svc.handle_event(make_movie("s1", Some("m-fail"), "RetryMe"))
            .await
            .is_err()
    );
    assert_eq!(
        svc.handle_event(make_movie("s1", Some("m-fail"), "RetryMe"))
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

    let with_name = event_with_item(
        "library.new",
        Some("s1"),
        EmbyWebhookItem {
            item_type: Some("Episode".to_owned()),
            series_id: Some("ser-1".to_owned()),
            series_name: Some("人生切割术".to_owned()),
            season_number: Some(1),
            episode_number: Some(5),
            name: Some("冷港".to_owned()),
            overview: Some("第一行\n  第二行  ".to_owned()),
            ..blank_item()
        },
    );
    assert_eq!(
        svc.handle_event(with_name).await.unwrap(),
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
        svc.handle_event(event_with_item(
            "library.new",
            Some("s1"),
            EmbyWebhookItem {
                item_type: Some("Episode".to_owned()),
                series_id: Some("ser-red".to_owned()),
                series_name: Some("测试剧".to_owned()),
                season_number: Some(1),
                episode_number: Some(5),
                name: Some(redundant.to_owned()),
                ..blank_item()
            },
        ))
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
        event_with_item(
            "library.new",
            Some("s1"),
            EmbyWebhookItem {
                item_type: Some("Episode".to_owned()),
                series_id: Some("ser-debounce".to_owned()),
                series_name: Some("安多".to_owned()),
                season_number: Some(1),
                episode_number: Some(ep),
                name: Some(format!("Ep {ep}")),
                ..blank_item()
            },
        )
    };

    svc.handle_event(make_ep(1)).await.unwrap();
    advance(Duration::from_secs(3)).await;
    svc.handle_event(make_ep(2)).await.unwrap();
    advance(Duration::from_secs(3)).await;
    svc.handle_event(make_ep(3)).await.unwrap();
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

    publisher.clear();
    for ep in 1..=8 {
        svc.handle_event(make_ep(ep)).await.unwrap();
        if ep < 8 {
            advance(Duration::from_secs(4)).await;
        }
    }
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

    publisher.clear();
    advance(Duration::from_secs(2)).await;
    svc.handle_event(make_ep(9)).await.unwrap();
    advance(Duration::from_secs(5)).await;
    tokio::task::yield_now().await;
    let msgs = publisher.messages();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].message, "📺 Emby 新剧集入库：安多 S01E09");

    svc.shutdown_and_flush().await;
}

#[tokio::test(start_paused = true)]
async fn episode_ingest_after_deadline_flushes_expired_batch_before_starting_new_one() {
    let publisher = RecordingPublisher::default();
    let publisher_handle: EventPublisherHandle = Arc::new(publisher.clone());
    let mut batches: HashMap<SeasonBatchKey, EpisodeBatch> = HashMap::new();
    let (ack1_tx, ack1_rx) = oneshot::channel();
    let (ack2_tx, ack2_rx) = oneshot::channel();

    let key = SeasonBatchKey {
        server_id: "s1".to_owned(),
        series_key: SeriesKey::Id("ser-race".to_owned()),
        season_number: 1,
    };
    let make_cmd = |ep: u32, ack| {
        Some(AggregatorCommand::Ingest {
            ingest: EpisodeIngest {
                key: key.clone(),
                series_name: "辐射".to_owned(),
                episodes: vec![ep],
                episode_name: None,
                overview: None,
            },
            ack,
        })
    };

    assert!(
        handle_aggregator_command(
            &publisher_handle,
            &mut batches,
            make_cmd(1, ack1_tx),
            DEFAULT_EPISODE_DEBOUNCE,
            DEFAULT_EPISODE_MAX_WAIT,
        )
        .await
    );
    ack1_rx.await.unwrap();

    // Simulate rx.recv() winning the select race after deadline has elapsed
    advance(DEFAULT_EPISODE_DEBOUNCE).await;
    assert!(
        handle_aggregator_command(
            &publisher_handle,
            &mut batches,
            make_cmd(2, ack2_tx),
            DEFAULT_EPISODE_DEBOUNCE,
            DEFAULT_EPISODE_MAX_WAIT,
        )
        .await
    );
    ack2_rx.await.unwrap();

    let msgs = publisher.messages();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].message, "📺 Emby 新剧集入库：辐射 S01E01");

    // Second episode stays in a brand-new batch starting at `now`
    assert_eq!(batches.len(), 1);
    let batch = batches.get(&key).unwrap();
    assert_eq!(batch.first_seen, Instant::now());
    assert_eq!(batch.episodes.iter().copied().collect::<Vec<_>>(), vec![2]);
}

#[tokio::test(start_paused = true)]
async fn episode_aggregation_expands_ranges_dedups_and_isolates_keys() {
    let publisher = RecordingPublisher::default();
    let svc = EmbyWebhookService::new(Arc::new(publisher.clone()));

    for item in [
        ("s1", Some("ser-1"), 1, 1, Some(3)),
        ("s1", Some("ser-1"), 1, 2, None),
        ("s1", Some("ser-1"), 1, 5, None),
        ("s1", Some("ser-1"), 0, 1, None),
        ("s2", None, 1, 1, None),
        ("s3", Some("ser-cap"), 1, 1, Some(999_999)),
    ] {
        let series_name = if item.0 == "s3" { "长番" } else { "辐射" };
        svc.handle_event(event_with_item(
            "library.new",
            Some(item.0),
            EmbyWebhookItem {
                item_type: Some("Episode".to_owned()),
                series_id: item.1.map(str::to_owned),
                series_name: Some(series_name.to_owned()),
                season_number: Some(item.2),
                episode_number: Some(item.3),
                episode_number_end: item.4,
                ..blank_item()
            },
        ))
        .await
        .unwrap();
    }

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
        svc.handle_event(event_with_item(
            "library.new",
            Some("s1"),
            EmbyWebhookItem {
                item_type: Some("Episode".to_owned()),
                series_id: Some("ser-dup".to_owned()),
                series_name: Some("黑袍纠察队".to_owned()),
                season_number: Some(4),
                episode_number: Some(1),
                name: Some("百货大楼".to_owned()),
                overview: Some("开篇简介".to_owned()),
                ..blank_item()
            },
        ))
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

    let missing_series = event_with_item(
        "library.new",
        None,
        EmbyWebhookItem {
            item_type: Some("Episode".to_owned()),
            season_number: Some(1),
            episode_number: Some(2),
            name: Some("迷失".to_owned()),
            ..blank_item()
        },
    );
    let missing_season = event_with_item(
        "library.new",
        None,
        EmbyWebhookItem {
            item_type: Some("Episode".to_owned()),
            series_name: Some("某剧".to_owned()),
            episode_number: Some(3),
            name: Some("特殊集".to_owned()),
            ..blank_item()
        },
    );
    let missing_ep = event_with_item(
        "library.new",
        None,
        EmbyWebhookItem {
            item_type: Some("Episode".to_owned()),
            series_name: Some("另一剧".to_owned()),
            season_number: Some(2),
            ..blank_item()
        },
    );

    assert_eq!(
        svc.handle_event(missing_series).await.unwrap(),
        EmbyWebhookOutcome::Published
    );
    assert_eq!(
        svc.handle_event(missing_season).await.unwrap(),
        EmbyWebhookOutcome::Published
    );
    assert_eq!(
        svc.handle_event(missing_ep).await.unwrap(),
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

    for ep in [1, 2] {
        svc.handle_event(event_with_item(
            "library.new",
            Some("s1"),
            EmbyWebhookItem {
                item_type: Some("Episode".to_owned()),
                series_id: Some("ser-flush".to_owned()),
                series_name: Some("幕府将军".to_owned()),
                season_number: Some(1),
                episode_number: Some(ep),
                ..blank_item()
            },
        ))
        .await
        .unwrap();
    }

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
