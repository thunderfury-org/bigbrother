use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use bigbrother_application::ports::{Event, Message};
use bigbrother_infra::event::store::SeaOrmEventStore;
use serde_json::{Value, json};
use tokio::sync::Notify;
use wiremock::{
    Mock, MockServer, Request, Respond, ResponseTemplate,
    matchers::{method, path},
};

use crate::common::{
    MockTelegramServer, TempServerDataDir, free_port, shutdown_test_server,
    start_server_and_wait_ready,
};

#[derive(Clone, Default)]
struct RecordingNtfy {
    payloads: Arc<Mutex<Vec<Value>>>,
    activity: Arc<Notify>,
}

impl RecordingNtfy {
    fn snapshot(&self) -> Vec<Value> {
        self.payloads.lock().unwrap().clone()
    }

    async fn wait_for_len(&self, expected: usize, desc: &str) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let notified = self.activity.notified();
            if self.payloads.lock().unwrap().len() >= expected {
                return;
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err()
                && self.payloads.lock().unwrap().len() < expected
            {
                panic!(
                    "timed out waiting for {desc} (got {}, expected {expected})",
                    self.payloads.lock().unwrap().len()
                );
            }
        }
    }
}

impl Respond for RecordingNtfy {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
        self.payloads.lock().unwrap().push(body);
        self.activity.notify_waiters();
        ResponseTemplate::new(200).set_body_json(json!({
            "id": "ntfy-emby-1",
            "topic": "media-alerts"
        }))
    }
}

async fn start_ntfy_mock() -> (MockServer, RecordingNtfy) {
    let server = MockServer::start().await;
    let recorder = RecordingNtfy::default();
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(recorder.clone())
        .mount(&server)
        .await;
    (server, recorder)
}

fn multipart_bytes(boundary: &str, json_data: &str) -> Vec<u8> {
    format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"data\"\r\nContent-Type: application/json\r\n\r\n{json_data}\r\n--{boundary}--\r\n"
    )
    .into_bytes()
}

fn base_config_with_channels(
    console_port: u16,
    media_port: u16,
    tg_api_url: &str,
    tg_token: &str,
    ntfy_url: &str,
    webhook_yaml: &str,
) -> String {
    format!(
        r#"
console:
  enable: true
  host: "127.0.0.1"
  port: {console_port}
media:
  server:
    host: "127.0.0.1"
    port: {media_port}
  emby:
{webhook_yaml}
notifications:
  - id: tg-main
    name: "Telegram 通知"
    provider: telegram
    enabled: true
    use_source_bot: false
    bot_token: "{tg_token}"
    chat_id: 123456
    api_url: "{tg_api_url}"
  - id: ntfy-main
    name: "ntfy 通知"
    provider: ntfy
    enabled: true
    server_url: "{ntfy_url}"
    topic: "media-alerts"
    priority: 3
    tags: ["bigbrother"]
"#
    )
}

#[tokio::test]
async fn emby_webhook_hot_reload_auth_multipart_dedup_and_multichannel_delivery() {
    let data_dir = TempServerDataDir::new();
    let media_port = free_port();
    let console_port = free_port();
    let tg_token = "123456:WEBHOOKTEST";
    let tg_mock = MockTelegramServer::start(tg_token, "noop.json", "fid-noop").await;
    let (ntfy_mock, ntfy_rec) = start_ntfy_mock().await;

    data_dir.write_config(&base_config_with_channels(
        console_port,
        media_port,
        &tg_mock.uri(),
        tg_token,
        &ntfy_mock.uri(),
        "    webhook:\n      enable: false\n",
    ));

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides::default(),
        console_port,
    )
    .await;
    let webhook_url = format!("{console_base}/api/webhooks/emby");

    // Disabled by default -> 404
    let resp = client
        .post(&webhook_url)
        .json(&json!({ "Event": "system.webhooktest" }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::NOT_FOUND);

    // Hot-reload enable + token without server_url/api_key and zero pending restarts
    let secret = "e2e_webhook_secret_2026";
    let update_resp = client
        .put(format!("{console_base}/api/config/media.emby"))
        .json(&json!({
            "server_url": "",
            "api_key": { "action": "keep" },
            "notify": { "enable": false },
            "proxy": { "enable": false, "host": "0.0.0.0", "port": 8097 },
            "webhook": {
                "enable": true,
                "token": { "action": "set", "value": secret }
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(update_resp.status(), reqwest::StatusCode::OK);
    let update_text = update_resp.text().await.unwrap();
    assert!(!update_text.contains(secret));
    let update_json: Value = serde_json::from_str(&update_text).unwrap();
    assert_eq!(update_json["pending_restart_sections"], json!([]));

    let cfg_text = client
        .get(format!("{console_base}/api/config"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!cfg_text.contains(secret));

    // Missing / wrong token -> 401
    assert_eq!(
        client
            .post(&webhook_url)
            .json(&json!({ "Event": "system.webhooktest" }))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .post(format!("{webhook_url}?token=wrong"))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::UNAUTHORIZED
    );

    // All three auth modes pass for ignored events without sending notifications
    assert_eq!(
        client
            .post(format!("{webhook_url}?token={secret}"))
            .json(&json!({ "Event": "system.webhooktest" }))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );
    assert_eq!(
        client
            .post(&webhook_url)
            .header("X-Webhook-Token", secret)
            .json(
                &json!({ "Event": "library.new", "Item": { "Type": "Series", "Name": "Ignored" } })
            )
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );
    assert_eq!(
        client
            .post(&webhook_url)
            .header("Authorization", format!("Bearer {secret}"))
            .json(&json!({ "Event": "library.new", "Item": { "Type": "Audio", "Name": "Song" } }))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );

    // Movie via JSON -> delivered to both Telegram & ntfy
    let movie_payload = json!({
        "Event": "library.new",
        "Server": { "Id": "srv-home", "Name": "客厅 Emby" },
        "Item": {
            "Id": "mov-42",
            "Name": "沙丘2",
            "Type": "Movie",
            "ProductionYear": 2024,
            "CommunityRating": 8.6,
            "Genres": ["科幻", "冒险"],
            "Overview": "保罗·厄崔迪与弗雷曼人联手复仇。"
        }
    });
    assert_eq!(
        client
            .post(format!("{webhook_url}?token={secret}"))
            .json(&movie_payload)
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );

    // Duplicate movie via multipart/form-data -> deduplicated
    let boundary = "----emby-e2e-boundary";
    let dup_mp = multipart_bytes(boundary, &movie_payload.to_string());
    let dup_resp = client
        .post(&webhook_url)
        .header("X-Webhook-Token", secret)
        .header(
            "Content-Type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(dup_mp)
        .send()
        .await
        .unwrap();
    assert_eq!(dup_resp.status(), reqwest::StatusCode::OK);
    let dup_json: Value = dup_resp.json().await.unwrap();
    assert_eq!(dup_json["status"], "deduplicated");

    // Distinct movie via multipart/form-data -> delivered
    let second_movie = json!({
        "Event": "library.new",
        "Server": { "Id": "srv-home" },
        "Item": { "Id": "mov-99", "Name": "降临", "Type": "Movie", "ProductionYear": 2016 }
    });
    let second_mp = multipart_bytes(boundary, &second_movie.to_string());
    assert_eq!(
        client
            .post(&webhook_url)
            .header("Authorization", format!("Bearer {secret}"))
            .header(
                "Content-Type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(second_mp)
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );

    tg_mock
        .wait_until("2 Telegram movie alerts", || {
            tg_mock.sent_snapshot().len() >= 2
        })
        .await;
    ntfy_rec.wait_for_len(2, "2 ntfy movie alerts").await;

    let tg_msgs = tg_mock.sent_snapshot();
    assert_eq!(tg_msgs.len(), 2);
    assert!(tg_msgs[0].1.contains("🎬 Emby 新电影入库：沙丘2 (2024)"));
    assert!(tg_msgs[0].1.contains("⭐ 评分：8.6"));
    assert!(tg_msgs[0].1.contains("🏷️ 类型：科幻 / 冒险"));
    assert!(!tg_msgs[0].1.contains("客厅 Emby"));
    assert!(tg_msgs[1].1.contains("🎬 Emby 新电影入库：降临 (2016)"));

    let ntfy_msgs = ntfy_rec.snapshot();
    assert_eq!(ntfy_msgs.len(), 2);
    assert_eq!(ntfy_msgs[0]["title"], "Emby 电影入库");
    assert_eq!(ntfy_msgs[0]["tags"], json!(["bigbrother", "emby", "movie"]));
    assert_eq!(ntfy_msgs[0]["priority"], 3);
    assert!(ntfy_msgs[0].get("click").is_none());

    // Clear token -> unauthenticated request succeeds
    client
        .put(format!("{console_base}/api/config/media.emby"))
        .json(&json!({
            "server_url": "",
            "api_key": { "action": "keep" },
            "notify": { "enable": false },
            "proxy": { "enable": false, "host": "0.0.0.0", "port": 8097 },
            "webhook": {
                "enable": true,
                "token": { "action": "clear" }
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        client
            .post(&webhook_url)
            .json(&json!({ "Event": "system.webhooktest" }))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );

    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn emby_webhook_aggregates_season_episodes_over_debounce_window() {
    let data_dir = TempServerDataDir::new();
    let media_port = free_port();
    let console_port = free_port();
    let tg_token = "123456:AGGREGATETEST";
    let tg_mock = MockTelegramServer::start(tg_token, "noop.json", "fid-noop").await;
    let (ntfy_mock, ntfy_rec) = start_ntfy_mock().await;

    data_dir.write_config(&base_config_with_channels(
        console_port,
        media_port,
        &tg_mock.uri(),
        tg_token,
        &ntfy_mock.uri(),
        "    webhook:\n      enable: true\n",
    ));

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides::default(),
        console_port,
    )
    .await;
    let webhook_url = format!("{console_base}/api/webhooks/emby");

    for payload in [
        json!({
            "Event": "library.new",
            "Server": { "Id": "srv-1" },
            "Item": {
                "Type": "Episode",
                "SeriesId": "ser-1",
                "SeriesName": "安多",
                "ParentIndexNumber": 1,
                "IndexNumber": 1
            }
        }),
        json!({
            "Event": "library.new",
            "Server": { "Id": "srv-1" },
            "Item": {
                "Type": "Episode",
                "SeriesId": "ser-1",
                "SeriesName": "安多",
                "ParentIndexNumber": 1,
                "IndexNumber": 2,
                "IndexNumberEnd": 3
            }
        }),
        json!({
            "Event": "library.new",
            "Server": { "Id": "srv-1" },
            "Item": {
                "Type": "Episode",
                "SeriesId": "ser-1",
                "SeriesName": "安多",
                "ParentIndexNumber": 1,
                "IndexNumber": 2
            }
        }),
    ] {
        let resp = client
            .post(&webhook_url)
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), reqwest::StatusCode::OK);
    }

    ntfy_rec
        .wait_for_len(1, "aggregated ntfy episode alert")
        .await;
    tg_mock
        .wait_until("aggregated Telegram episode alert", || {
            !tg_mock.sent_snapshot().is_empty()
        })
        .await;

    let tg_msgs = tg_mock.sent_snapshot();
    assert_eq!(tg_msgs.len(), 1);
    assert_eq!(
        tg_msgs[0].1,
        "📺 Emby 新剧集入库：安多 S01 E01-E03（共 3 集）"
    );

    let ntfy_msgs = ntfy_rec.snapshot();
    assert_eq!(ntfy_msgs.len(), 1);
    assert_eq!(ntfy_msgs[0]["title"], "Emby 剧集入库");
    assert_eq!(ntfy_msgs[0]["tags"], json!(["bigbrother", "emby", "tv"]));
    assert_eq!(
        ntfy_msgs[0]["message"],
        "📺 Emby 新剧集入库：安多 S01 E01-E03（共 3 集）"
    );

    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn emby_webhook_flushes_pending_episodes_to_event_bus_on_graceful_shutdown() {
    let data_dir = TempServerDataDir::new();
    let media_port = free_port();
    let console_port = free_port();
    let (ntfy_mock, ntfy_rec) = start_ntfy_mock().await;

    data_dir.write_config(&format!(
        r#"
console:
  enable: true
  host: "127.0.0.1"
  port: {console_port}
media:
  server:
    host: "127.0.0.1"
    port: {media_port}
  emby:
    webhook:
      enable: true
notifications:
  - id: ntfy-main
    name: "ntfy 通知"
    provider: ntfy
    enabled: true
    server_url: "{}"
    topic: "media-alerts"
"#,
        ntfy_mock.uri()
    ));

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides::default(),
        console_port,
    )
    .await;
    let webhook_url = format!("{console_base}/api/webhooks/emby");

    for ep in [1, 2] {
        let resp = client
            .post(&webhook_url)
            .json(&json!({
                "Event": "library.new",
                "Server": { "Id": "srv-flush" },
                "Item": {
                    "Type": "Episode",
                    "SeriesId": "ser-flush",
                    "SeriesName": "幕府将军",
                    "ParentIndexNumber": 1,
                    "IndexNumber": ep
                }
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), reqwest::StatusCode::OK);
    }

    // Immediately shut down well before the 5s debounce window elapses
    shutdown_test_server(trigger_tx, server_task).await;

    let expected_body = "📺 Emby 新剧集入库：幕府将军 S01 E01-E02（共 2 集）";
    let already_delivered = ntfy_rec
        .snapshot()
        .iter()
        .any(|m| m["message"] == expected_body);

    if !already_delivered {
        // Verify flushed event was durably persisted into SQLite EventBus
        let db = bigbrother_infra::db::connect_sqlite_file(&data_dir.path().join("db/data.db"))
            .await
            .unwrap();
        let store = SeaOrmEventStore::new(db);
        let pending = store.list_pending(Message::NAME, 20).await.unwrap();
        assert!(
            pending.iter().any(|ev| ev.payload.contains(expected_body)),
            "expected flushed event in SQLite EventBus, got: {:?}",
            pending.iter().map(|e| &e.payload).collect::<Vec<_>>()
        );

        // Restart server against same data_dir and verify durable event is delivered
        let (_client2, _console2, trigger_tx2, server_task2) = start_server_and_wait_ready(
            &data_dir,
            bigbrother::EndpointOverrides::default(),
            console_port,
        )
        .await;
        ntfy_rec
            .wait_for_len(1, "persisted shutdown-flushed episode notification")
            .await;
        assert_eq!(ntfy_rec.snapshot()[0]["message"], expected_body);
        shutdown_test_server(trigger_tx2, server_task2).await;
    }
}

#[tokio::test]
async fn console_disabled_with_webhook_enabled_does_not_block_server_startup() {
    let data_dir = TempServerDataDir::new();
    let media_port = free_port();

    data_dir.write_config(&format!(
        r#"
console:
  enable: false
media:
  server:
    host: "127.0.0.1"
    port: {media_port}
  emby:
    webhook:
      enable: true
      token: "unused-when-console-disabled"
"#
    ));

    let (trigger_tx, trigger_rx) = tokio::sync::oneshot::channel::<()>();
    let data_dir_path = data_dir.path().to_str().unwrap().to_owned();
    let server_task = tokio::spawn(async move {
        bigbrother::run_with_shutdown_with_options(
            &data_dir_path,
            bigbrother::ServerRuntimeOptions::default(),
            async move {
                let _ = trigger_rx.await;
            },
        )
        .await
    });

    bigbrother_clients::install_rustls_ring_provider();
    let client = reqwest::Client::new();
    let media_url = format!("http://127.0.0.1:{media_port}/d/missing");
    let mut ready = false;
    for _ in 0..80 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if client.get(&media_url).send().await.is_ok() {
            ready = true;
            break;
        }
    }
    assert!(
        ready,
        "media server should start even when console is disabled and webhook is enabled"
    );

    shutdown_test_server(trigger_tx, server_task).await;
}
