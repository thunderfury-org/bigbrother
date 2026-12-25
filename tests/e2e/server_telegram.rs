use std::{fs, sync::atomic::Ordering, time::Duration};

use crate::common::*;

#[tokio::test]
async fn server_with_empty_telegram_token_stays_idle_without_polling() {
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::any};

    let data_dir = TempServerDataDir::new();
    let media_port = free_port();
    let console_port = free_port();
    let mock_server = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&mock_server)
        .await;

    data_dir.write_config(&format!(
        r#"
console:
  enable: true
  host: "127.0.0.1"
  port: {console_port}
sources:
  telegram:
    enabled: false
    bot_token: ""
    user_id: 0
    api_url: "{}"
media:
  server:
    host: "127.0.0.1"
    port: {media_port}
"#,
        mock_server.uri()
    ));

    let (trigger_tx, trigger_rx) = tokio::sync::oneshot::channel::<()>();
    let data_dir_path = data_dir.path().to_str().unwrap().to_string();
    let server_task = tokio::spawn(async move {
        bigbrother::run_with_shutdown(&data_dir_path, async move {
            let _ = trigger_rx.await;
        })
        .await
    });

    bigbrother_clients::install_rustls_ring_provider();
    let client = reqwest::Client::new();
    let mut ready = false;
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if let Ok(resp) = client
            .get(format!("http://127.0.0.1:{console_port}/api/config"))
            .send()
            .await
            && resp.status() == reqwest::StatusCode::OK
        {
            ready = true;
            break;
        }
    }
    assert!(ready, "Console endpoint should respond");

    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!server_task.is_finished());

    trigger_tx.send(()).unwrap();
    let join_res = tokio::time::timeout(Duration::from_secs(2), server_task)
        .await
        .expect("Server task should shut down cleanly");
    assert!(join_res.unwrap().is_ok());

    mock_server.verify().await;
}

#[tokio::test]
async fn hot_reload_telegram_from_empty_standby_through_config_switch_to_clear_idle() {
    let data_dir = TempServerDataDir::new();
    let media_port = free_port();
    let console_port = free_port();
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
"#
    ));

    let mock_a = MockTelegramServer::start("111:token_a", "batch_a.json", "doc-a").await;
    let mock_b = MockTelegramServer::start("222:token_b", "batch_b.json", "doc-b").await;

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides::default(),
        console_port,
    )
    .await;

    // 1. Empty startup stays in idle standby without contacting Telegram APIs
    let initial_cfg: serde_json::Value = client
        .get(format!("{console_base}/api/config"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        initial_cfg["sections"]["sources"]["telegram"]["bot_token"]["configured"],
        false
    );
    assert_eq!(
        initial_cfg["pending_restart_sections"],
        serde_json::json!([])
    );
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(mock_a.request_count().await, 0);
    assert_eq!(mock_b.request_count().await, 0);

    // 2. Save valid sources.telegram config -> starts polling mock_a and processes private document
    let save_a = client
        .put(format!("{console_base}/api/config/sources.telegram"))
        .json(&serde_json::json!({
            "enabled": true,
            "bot_token": { "action": "set", "value": "111:token_a" },
            "user_id": 1001,
            "api_url": mock_a.uri()
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(save_a.status(), reqwest::StatusCode::OK);
    let save_a_json: serde_json::Value = save_a.json().await.unwrap();
    assert_eq!(
        save_a_json["pending_restart_sections"],
        serde_json::json!([])
    );

    mock_a
        .wait_until("mock_a first GetUpdates poll", || {
            mock_a.poll_count.load(Ordering::SeqCst) >= 1
        })
        .await;

    // Stranger 9999 should be ignored without reply
    let polls_before_stranger = mock_a.poll_count.load(Ordering::SeqCst);
    mock_a.enqueue_private_text(9999, "https://115.com/s/stranger");
    mock_a
        .wait_until("mock_a poll delivering stranger update", || {
            mock_a.poll_count.load(Ordering::SeqCst) > polls_before_stranger
        })
        .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(mock_a.sent_snapshot().is_empty());

    // Authorized user 1001 sends private .json document -> downloads from mock_a and notifies chat 1001
    mock_a.enqueue_private_document(1001, "doc-a", "batch_a.json");
    mock_a
        .wait_until(
            "mock_a document download and outbound notifications",
            || {
                let sent = mock_a.sent_snapshot();
                sent.iter()
                    .any(|(uid, msg)| *uid == 1001 && msg.contains("开始处理文件: batch_a.json"))
                    && sent
                        .iter()
                        .any(|(uid, msg)| *uid == 1001 && msg.contains("没有新入库的媒体"))
            },
        )
        .await;
    assert_eq!(
        mock_a.get_file_ids.lock().unwrap().as_slice(),
        ["doc-a".to_owned()]
    );
    assert_eq!(
        mock_a.downloaded_files.lock().unwrap().as_slice(),
        ["batch_a.json".to_owned()]
    );
    assert!(
        mock_a.sent_snapshot().iter().all(|(uid, _)| *uid == 1001),
        "only authorized user 1001 should receive replies on mock_a"
    );

    // 3. Hot-update bot_token, user_id, and api_url -> stops mock_a and switches to mock_b
    let save_b = client
        .put(format!("{console_base}/api/config/sources.telegram"))
        .json(&serde_json::json!({
            "enabled": true,
            "bot_token": { "action": "set", "value": "222:token_b" },
            "user_id": 2002,
            "api_url": mock_b.uri()
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(save_b.status(), reqwest::StatusCode::OK);
    let save_b_json: serde_json::Value = save_b.json().await.unwrap();
    assert_eq!(
        save_b_json["pending_restart_sections"],
        serde_json::json!([])
    );

    mock_b
        .wait_until("mock_b first GetUpdates poll", || {
            mock_b.poll_count.load(Ordering::SeqCst) >= 1
        })
        .await;
    let mock_a_after_switch = mock_a.request_count().await;

    // Old user_id 1001 is immediately unauthorized on mock_b
    let polls_before_old_1001 = mock_b.poll_count.load(Ordering::SeqCst);
    mock_b.enqueue_private_text(1001, "stale user text");
    mock_b
        .wait_until("mock_b poll delivering old user_id 1001", || {
            mock_b.poll_count.load(Ordering::SeqCst) > polls_before_old_1001
        })
        .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(mock_b.sent_snapshot().is_empty());

    // New user_id 2002 sends document -> downloaded & delivered via mock_b
    mock_b.enqueue_private_document(2002, "doc-b", "batch_b.json");
    mock_b
        .wait_until(
            "mock_b document download and outbound notifications",
            || {
                let sent = mock_b.sent_snapshot();
                sent.iter()
                    .any(|(uid, msg)| *uid == 2002 && msg.contains("开始处理文件: batch_b.json"))
                    && sent
                        .iter()
                        .any(|(uid, msg)| *uid == 2002 && msg.contains("没有新入库的媒体"))
            },
        )
        .await;
    assert_eq!(
        mock_b.get_file_ids.lock().unwrap().as_slice(),
        ["doc-b".to_owned()]
    );
    assert_eq!(
        mock_b.downloaded_files.lock().unwrap().as_slice(),
        ["batch_b.json".to_owned()]
    );
    assert_eq!(
        mock_a.request_count().await,
        mock_a_after_switch,
        "mock_a must not receive any further requests after switching to mock_b"
    );

    // 4. Update user_id only (bot_token: keep) -> restarts poller and applies new auth + delivery user_id
    let get_me_before_uid_change = mock_b.get_me_count.load(Ordering::SeqCst);
    let save_uid = client
        .put(format!("{console_base}/api/config/sources.telegram"))
        .json(&serde_json::json!({
            "enabled": true,
            "bot_token": { "action": "keep" },
            "user_id": 3003,
            "api_url": mock_b.uri()
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(save_uid.status(), reqwest::StatusCode::OK);

    mock_b
        .wait_until("mock_b GetMe after user_id reload", || {
            mock_b.get_me_count.load(Ordering::SeqCst) > get_me_before_uid_change
        })
        .await;
    let poll_after_uid_get_me = mock_b.poll_count.load(Ordering::SeqCst);
    mock_b
        .wait_until("mock_b GetUpdates after user_id reload", || {
            mock_b.poll_count.load(Ordering::SeqCst) > poll_after_uid_get_me
        })
        .await;

    let polls_before_old_2002 = mock_b.poll_count.load(Ordering::SeqCst);
    mock_b.enqueue_private_text(2002, "old user 2002");
    mock_b
        .wait_until("mock_b poll delivering old user_id 2002", || {
            mock_b.poll_count.load(Ordering::SeqCst) > polls_before_old_2002
        })
        .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        mock_b.sent_snapshot().iter().all(|(uid, _)| *uid != 3003),
        "old user_id 2002 must not trigger reply"
    );
    let sent_before_3003 = mock_b.sent_snapshot().len();

    mock_b.enqueue_private_text(3003, "plain text without links");
    mock_b
        .wait_until("mock_b reply delivered to new user_id 3003", || {
            mock_b.sent_snapshot()[sent_before_3003..]
                .iter()
                .any(|(uid, msg)| *uid == 3003 && msg.contains("未发现有效分享链接"))
        })
        .await;
    assert!(
        mock_b.sent_snapshot()[sent_before_3003..]
            .iter()
            .all(|(uid, _)| *uid == 3003),
        "only new user_id 3003 should receive replies after user_id reload"
    );

    // 5. Disable & clear bot_token -> graceful stop and return to idle standby
    let acks_before_clear = mock_b.graceful_ack_count.load(Ordering::SeqCst);
    let clear_resp = client
        .put(format!("{console_base}/api/config/sources.telegram"))
        .json(&serde_json::json!({
            "enabled": false,
            "bot_token": { "action": "clear" },
            "user_id": 3003,
            "api_url": mock_b.uri()
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(clear_resp.status(), reqwest::StatusCode::OK);
    let clear_json: serde_json::Value = clear_resp.json().await.unwrap();
    assert_eq!(
        clear_json["sections"]["sources"]["telegram"]["bot_token"]["configured"],
        false
    );

    mock_b
        .wait_until("mock_b graceful shutdown GetUpdates ack", || {
            mock_b.graceful_ack_count.load(Ordering::SeqCst) > acks_before_clear
        })
        .await;
    tokio::time::sleep(Duration::from_millis(80)).await;
    let mock_b_settled_requests = mock_b.request_count().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        mock_b.request_count().await,
        mock_b_settled_requests,
        "mock_b must stay completely idle with zero retry/polling requests after clearing bot_token"
    );

    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn queued_telegram_document_uses_originating_bot_after_token_hot_reload() {
    let data_dir = TempServerDataDir::new();
    let media_port = free_port();
    let console_port = free_port();

    let pan115_mock = wiremock::MockServer::start().await;
    let (hold_entered, hold_notify) =
        mount_delayed_pan115_hold(&pan115_mock, Duration::from_millis(700)).await;

    let mock_a = MockTelegramServer::start("111:token_a", "queued.json", "doc-queued").await;
    let mock_b = MockTelegramServer::start("222:token_b", "unused.json", "doc-b").await;

    data_dir.write_config(&format!(
        r#"
console:
  enable: true
  host: "127.0.0.1"
  port: {console_port}
sources:
  telegram:
    enabled: true
    bot_token: "111:token_a"
    user_id: 1001
    api_url: "{}"
media:
  server:
    host: "127.0.0.1"
    port: {media_port}
"#,
        mock_a.uri()
    ));

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides {
            pan115_api_url: Some(format!("{}/webapi/share/snap", pan115_mock.uri())),
            ..Default::default()
        },
        console_port,
    )
    .await;

    mock_a
        .wait_until("mock_a first GetUpdates poll", || {
            mock_a.poll_count.load(Ordering::SeqCst) >= 1
        })
        .await;

    // 1. Block EventWorker on a slow Pan115 share import before enqueueing queued.json
    mock_a.enqueue_private_text(1001, "https://115.com/s/hold?rc=1");
    wait_for_atomic_flag(
        "Pan115 hold entered EventWorker",
        &hold_entered,
        &hold_notify,
    )
    .await;

    // 2. Send queued.json: ingress stages bytes from mock_a and queues ProcessMediaSources in SQLite
    mock_a.enqueue_private_document(1001, "doc-queued", "queued.json");
    mock_a
        .wait_until(
            "queued.json staged from mock_a and persisted to EventBus",
            || {
                let downloaded = mock_a
                    .downloaded_files
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|f| f == "queued.json");
                let queued_published = mock_a
                    .sent_snapshot()
                    .iter()
                    .any(|(uid, msg)| *uid == 1001 && msg.contains("开始处理文件: queued.json"));
                downloaded && queued_published
            },
        )
        .await;
    assert_eq!(staged_document_files(&data_dir).len(), 1);

    // 3. Hot-reload to mock_b while queued.json sits waiting behind hold in EventBus
    let save_b = client
        .put(format!("{console_base}/api/config/sources.telegram"))
        .json(&serde_json::json!({
            "enabled": true,
            "bot_token": { "action": "set", "value": "222:token_b" },
            "user_id": 2002,
            "api_url": mock_b.uri()
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(save_b.status(), reqwest::StatusCode::OK);

    mock_b
        .wait_until("mock_b first GetUpdates poll", || {
            mock_b.poll_count.load(Ordering::SeqCst) >= 1
        })
        .await;
    let mock_a_after_switch = mock_a.request_count().await;

    // 4. Once hold finishes, queued.json finishes via staged bytes without calling mock_b GetFile
    mock_b
        .wait_until(
            "mock_b received completion notices for hold and queued.json",
            || {
                mock_b
                    .sent_snapshot()
                    .iter()
                    .filter(|(uid, msg)| *uid == 2002 && msg.contains("没有新入库的媒体"))
                    .count()
                    >= 2
            },
        )
        .await;

    assert_eq!(
        mock_a.get_file_ids.lock().unwrap().as_slice(),
        ["doc-queued".to_owned()]
    );
    assert_eq!(
        mock_a.request_count().await,
        mock_a_after_switch,
        "mock_a must not receive extra requests after switching to mock_b"
    );
    assert!(
        mock_b.get_file_ids.lock().unwrap().is_empty(),
        "mock_b must not be asked to download queued.json staged under mock_a"
    );
    assert!(mock_b.downloaded_files.lock().unwrap().is_empty());
    assert!(
        staged_document_files(&data_dir).is_empty(),
        "staged document file should be deleted after queued event completes"
    );
    pan115_mock.verify().await;

    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn queued_telegram_document_survives_token_hot_reload_and_server_restart() {
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path, query_param},
    };

    let data_dir = TempServerDataDir::new();
    let media_port = free_port();
    let console_port = free_port();

    let pan115_mock_1 = MockServer::start().await;
    let (hold_entered, hold_notify) =
        mount_delayed_pan115_hold(&pan115_mock_1, Duration::from_secs(10)).await;

    let mock_a = MockTelegramServer::start("111:token_a", "queued.json", "doc-queued").await;
    let mock_b = MockTelegramServer::start("222:token_b", "unused.json", "doc-b").await;

    data_dir.write_config(&format!(
        r#"
console:
  enable: true
  host: "127.0.0.1"
  port: {console_port}
sources:
  telegram:
    enabled: true
    bot_token: "111:token_a"
    user_id: 1001
    api_url: "{}"
media:
  server:
    host: "127.0.0.1"
    port: {media_port}
"#,
        mock_a.uri()
    ));

    let (client_1, console_base_1, trigger_tx_1, server_task_1) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides {
            pan115_api_url: Some(format!("{}/webapi/share/snap", pan115_mock_1.uri())),
            ..Default::default()
        },
        console_port,
    )
    .await;

    mock_a
        .wait_until("mock_a first GetUpdates poll", || {
            mock_a.poll_count.load(Ordering::SeqCst) >= 1
        })
        .await;

    // 1. Block EventWorker on a long Pan115 share call while queuing queued.json
    mock_a.enqueue_private_text(1001, "https://115.com/s/hold?rc=1");
    wait_for_atomic_flag(
        "Pan115 hold entered EventWorker",
        &hold_entered,
        &hold_notify,
    )
    .await;

    mock_a.enqueue_private_document(1001, "doc-queued", "queued.json");
    mock_a
        .wait_until(
            "queued.json staged from mock_a and persisted to EventBus",
            || {
                let downloaded = mock_a
                    .downloaded_files
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|f| f == "queued.json");
                let queued_published = mock_a
                    .sent_snapshot()
                    .iter()
                    .any(|(uid, msg)| *uid == 1001 && msg.contains("开始处理文件: queued.json"));
                downloaded && queued_published
            },
        )
        .await;

    // 2. Hot-reload Telegram token & user_id to mock_b, then shut down server #1 while both events are pending
    let save_b = client_1
        .put(format!("{console_base_1}/api/config/sources.telegram"))
        .json(&serde_json::json!({
            "enabled": true,
            "bot_token": { "action": "set", "value": "222:token_b" },
            "user_id": 2002,
            "api_url": mock_b.uri()
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(save_b.status(), reqwest::StatusCode::OK);

    mock_b
        .wait_until("mock_b first GetUpdates poll before restart", || {
            mock_b.poll_count.load(Ordering::SeqCst) >= 1
        })
        .await;
    let mock_a_requests_before_restart = mock_a.request_count().await;

    shutdown_test_server(trigger_tx_1, server_task_1).await;

    let persisted_yaml = fs::read_to_string(data_dir.path().join("config/config.yaml")).unwrap();
    assert!(persisted_yaml.contains("222:token_b"));
    assert!(!persisted_yaml.contains("111:token_a"));
    assert_eq!(
        staged_document_files(&data_dir).len(),
        1,
        "staged document must remain on disk across shutdown while event is pending"
    );

    // 3. Restart server #2 on the same data_dir; only token_b exists in config
    let pan115_mock_2 = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/webapi/share/snap"))
        .and(query_param("share_code", "hold"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "state": true,
            "error": "",
            "errno": 0,
            "data": { "count": 0, "list": [] }
        })))
        .expect(1)
        .mount(&pan115_mock_2)
        .await;

    let mock_b_sent_before_restart = mock_b.sent_snapshot().len();
    let (_client_2, _console_base_2, trigger_tx_2, server_task_2) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides {
            pan115_api_url: Some(format!("{}/webapi/share/snap", pan115_mock_2.uri())),
            ..Default::default()
        },
        console_port,
    )
    .await;

    mock_b
        .wait_until("mock_b received completion notices after restart", || {
            mock_b.sent_snapshot()[mock_b_sent_before_restart..]
                .iter()
                .filter(|(uid, msg)| *uid == 2002 && msg.contains("没有新入库的媒体"))
                .count()
                >= 2
        })
        .await;

    assert!(
        mock_b
            .sent_snapshot()
            .iter()
            .all(|(_, msg)| !msg.contains("JSON/CAS 文件处理失败")),
        "queued document should import cleanly across restart without bot-missing error"
    );
    assert_eq!(
        mock_a.request_count().await,
        mock_a_requests_before_restart,
        "mock_a must receive zero requests after server restart"
    );
    assert!(mock_b.get_file_ids.lock().unwrap().is_empty());
    assert!(mock_b.downloaded_files.lock().unwrap().is_empty());
    assert!(
        staged_document_files(&data_dir).is_empty(),
        "staged document file should be deleted after successful post-restart processing"
    );
    pan115_mock_2.verify().await;

    shutdown_test_server(trigger_tx_2, server_task_2).await;
}

#[tokio::test]
async fn full_server_telegram_delete_command_and_callback_flow() {
    use std::sync::{Arc, Mutex};
    use wiremock::{
        Mock, MockServer, Request, Respond, ResponseTemplate,
        matchers::{header, method, path},
    };

    use bigbrother_application::ports::{
        CommitLibraryFileInput, DriveFileUpsert, EpisodeSlotInput, LibraryFileMetadataInput,
        MediaItemUpsert, MediaLibraryRepository,
    };
    use bigbrother_domain::{library::LibraryFileRole, media::MediaType, share::FileHash};
    use bigbrother_infra::repo::media_library::SeaOrmMediaLibraryRepository;

    let data_dir = TempServerDataDir::new();
    let local_dir = data_dir.path().join("local");
    fs::create_dir_all(&local_dir).unwrap();

    let token = "123456:tg_delete_e2e";
    let tg = MockTelegramServer::start(token, "unused.json", "unused-id").await;
    let auth_a = MockServer::start().await;
    let auth_b = MockServer::start().await;
    let open_api = MockServer::start().await;

    let console_port = free_port();
    let media_port = free_port();

    data_dir.write_config(&format!(
        r#"
console:
  enable: true
  host: "127.0.0.1"
  port: {console_port}
sources:
  telegram:
    enabled: true
    bot_token: "{token}"
    user_id: 42
    api_url: "{}"
drives:
  - id: "pan123-a"
    name: "主盘 A"
    provider: pan123
    enabled: true
    priority: 100
    remote_path: "/MediaA"
    username: "alice"
    password: "pw"
    auth_server_base_url: "{}"
  - id: "pan123-b"
    name: "副盘 B"
    provider: pan123
    enabled: true
    priority: 90
    remote_path: "/MediaB"
    username: "bob"
    password: "pw"
    auth_server_base_url: "{}"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
"#,
        tg.uri(),
        auth_a.uri(),
        auth_b.uri(),
        local_dir.display()
    ));

    mount_pan123_oauth_flow(
        &auth_a,
        &open_api,
        Pan123OauthMock {
            client_id: "cid-a",
            expected_username: "alice",
            access_token: "token-a",
            refresh_token: "rt-a",
            expected_calls: 1,
            sign_in_expected_calls: Some(1),
        },
    )
    .await;
    mount_pan123_oauth_flow(
        &auth_b,
        &open_api,
        Pan123OauthMock {
            client_id: "cid-b",
            expected_username: "bob",
            access_token: "token-b",
            refresh_token: "rt-b",
            expected_calls: 1,
            sign_in_expected_calls: Some(1),
        },
    )
    .await;

    let trashed_a: Arc<Mutex<Vec<Vec<i64>>>> = Arc::new(Mutex::new(Vec::new()));
    let trashed_b: Arc<Mutex<Vec<Vec<i64>>>> = Arc::new(Mutex::new(Vec::new()));
    struct TrashRecorder(Arc<Mutex<Vec<Vec<i64>>>>);
    impl Respond for TrashRecorder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap_or_default();
            let ids = body["fileIDs"]
                .as_array()
                .map(|arr| arr.iter().filter_map(|v| v.as_i64()).collect())
                .unwrap_or_default();
            self.0.lock().unwrap().push(ids);
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": null
            }))
        }
    }
    Mock::given(method("POST"))
        .and(path("/api/v1/file/trash"))
        .and(header("Authorization", "Bearer token-a"))
        .respond_with(TrashRecorder(trashed_a.clone()))
        .mount(&open_api)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/file/trash"))
        .and(header("Authorization", "Bearer token-b"))
        .respond_with(TrashRecorder(trashed_b.clone()))
        .mount(&open_api)
        .await;

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;
    let _ = (client, console_base);

    tg.wait_until("Telegram bot startup polling", || {
        tg.poll_count.load(Ordering::SeqCst) >= 1
    })
    .await;

    // Seed cross-drive TV show in SQLite + local .strm files
    let db = bigbrother::connect_db(data_dir.path().join("db").to_str().unwrap())
        .await
        .unwrap();
    let repo = SeaOrmMediaLibraryRepository::new(db.clone());
    let ep1 = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: MediaItemUpsert {
                media_type: MediaType::Tv,
                tmdb_id: 1396,
                title: "Breaking Bad".to_owned(),
                original_title: Some("Breaking Bad".to_owned()),
                year: Some("2008".to_owned()),
                category: Some("电视剧".to_owned()),
                subcategory: Some("欧美".to_owned()),
                library_dir_rel_path: "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}".to_owned(),
            },
            episode: Some(EpisodeSlotInput {
                season_number: 1,
                season_rel_path: "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01".to_owned(),
                episode_number: 1,
                second_episode_number: None,
            }),
            drive_file: DriveFileUpsert {
                drive_id: "pan123-a".to_owned(),
                remote_file_id: "301".to_owned(),
                parent_remote_file_id: None,
                file_name: "S01E01.mkv".to_owned(),
                remote_path:
                    "/MediaA/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01/S01E01.mkv"
                        .to_owned(),
                is_dir: false,
                size: 100,
                hash: Some(FileHash::from_type_and_value("md5", "e1").unwrap()),
                provider_meta_json: None,
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path:
                    "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01/S01E01.mkv".to_owned(),
                file_name: "S01E01.mkv".to_owned(),
                extension: "mkv".to_owned(),
                resolution: None,
                quality: None,
                video_codec: None,
                audio_codec: None,
                hdr: None,
                release_group: None,
            },
        })
        .await
        .unwrap();
    repo.commit_library_file_binding(&CommitLibraryFileInput {
        media_item: MediaItemUpsert {
            media_type: MediaType::Tv,
            tmdb_id: 1396,
            title: "Breaking Bad".to_owned(),
            original_title: Some("Breaking Bad".to_owned()),
            year: Some("2008".to_owned()),
            category: Some("电视剧".to_owned()),
            subcategory: Some("欧美".to_owned()),
            library_dir_rel_path: "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}".to_owned(),
        },
        episode: Some(EpisodeSlotInput {
            season_number: 1,
            season_rel_path: "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01".to_owned(),
            episode_number: 2,
            second_episode_number: None,
        }),
        drive_file: DriveFileUpsert {
            drive_id: "pan123-b".to_owned(),
            remote_file_id: "302".to_owned(),
            parent_remote_file_id: None,
            file_name: "S01E02.mkv".to_owned(),
            remote_path: "/MediaB/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01/S01E02.mkv"
                .to_owned(),
            is_dir: false,
            size: 100,
            hash: Some(FileHash::from_type_and_value("md5", "e2").unwrap()),
            provider_meta_json: None,
        },
        library_file: LibraryFileMetadataInput {
            file_role: LibraryFileRole::Video,
            subtitle_lang: None,
            logical_rel_path: "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01/S01E02.mkv"
                .to_owned(),
            file_name: "S01E02.mkv".to_owned(),
            extension: "mkv".to_owned(),
            resolution: None,
            quality: None,
            video_codec: None,
            audio_codec: None,
            hdr: None,
            release_group: None,
        },
    })
    .await
    .unwrap();

    let tv_dir = local_dir.join("电视剧/欧美/Breaking Bad (2008) {tmdb-1396}");
    fs::create_dir_all(tv_dir.join("Season 01")).unwrap();
    fs::write(
        tv_dir.join("Season 01/S01E01.strm"),
        "http://127.0.0.1/strm/301",
    )
    .unwrap();
    fs::write(
        tv_dir.join("Season 01/S01E02.strm"),
        "http://127.0.0.1/strm/302",
    )
    .unwrap();

    let media_item_id = ep1.record.media_item.id;

    // 1. User sends `/delete Breaking`
    tg.enqueue_private_text(42, "/delete Breaking");
    tg.wait_until("Telegram /delete candidate reply", || {
        !tg.sent_message_payloads.lock().unwrap().is_empty()
    })
    .await;

    let sel_data = format!("del:sel:{media_item_id}");
    {
        let payloads = tg.sent_message_payloads.lock().unwrap();
        let kb = &payloads[0]["reply_markup"]["inline_keyboard"];
        assert_eq!(kb[0][0]["callback_data"], sel_data);
        let btn_text = kb[0][0]["text"].as_str().unwrap();
        assert!(btn_text.contains("Breaking Bad"));
        assert!(btn_text.contains("主盘 A"));
        assert!(btn_text.contains("副盘 B"));
    }

    // 2. User selects candidate -> bot edits message with confirmation keyboard
    tg.enqueue_callback_query(42, 900, &sel_data);
    tg.wait_until("Telegram confirmation edit", || {
        !tg.edited_messages.lock().unwrap().is_empty()
    })
    .await;

    let confirm_data = format!("del:yes:{media_item_id}");
    {
        let edited = tg.edited_messages.lock().unwrap();
        assert_eq!(
            edited[0]["reply_markup"]["inline_keyboard"][0][0]["callback_data"],
            confirm_data
        );
    }

    // 3. User confirms deletion -> cross-drive trash + DB cleanup + local cleanup
    tg.enqueue_callback_query(42, 900, &confirm_data);
    tg.wait_until("Telegram deletion completion edit", || {
        tg.edited_messages.lock().unwrap().len() >= 2
    })
    .await;

    assert!(
        tg.edited_messages.lock().unwrap()[1]["text"]
            .as_str()
            .unwrap()
            .contains("已删除媒体")
    );
    assert_eq!(tg.callback_answers.lock().unwrap().len(), 2);
    assert_eq!(trashed_a.lock().unwrap().as_slice(), &[vec![301]]);
    assert_eq!(trashed_b.lock().unwrap().as_slice(), &[vec![302]]);
    assert!(!tv_dir.exists());
    assert!(repo.list_media_items().await.unwrap().is_empty());

    auth_a.verify().await;
    auth_b.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}
