use std::{
    fs,
    net::TcpListener,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use bigbrother_domain::error::AppError;

use crate::common::*;

#[tokio::test]
async fn server_starts_http_and_degrades_when_telegram_network_fails() {
    let data_dir = TempServerDataDir::new();
    let media_port = free_port();

    data_dir.write_config(&format!(
        r#"
console:
  enable: false
sources:
  telegram:
    enabled: true
    bot_token: "123456:dummy_token"
    user_id: 123
    api_url: "http://127.0.0.1:1/"
media:
  local_path: "/local"
  server:
    host: "127.0.0.1"
    port: {media_port}
    strm_path_prefix: "/strm"
"#
    ));

    let (trigger_tx, trigger_rx) = tokio::sync::oneshot::channel::<()>();
    let data_dir_path = data_dir.path().to_str().unwrap().to_string();

    let server_task = tokio::spawn(async move {
        bigbrother::run_with_shutdown(&data_dir_path, async move {
            let _ = trigger_rx.await;
        })
        .await
    });

    // Poll HTTP media server until ready (proves HTTP started and is not blocked by Telegram)
    let media_addr = format!("127.0.0.1:{media_port}");
    let mut connected = false;
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if tokio::net::TcpStream::connect(&media_addr).await.is_ok() {
            connected = true;
            break;
        }
    }
    assert!(
        connected,
        "Media server HTTP interface should be accessible even if Telegram fails"
    );

    // Verify that HTTP server responds to requests
    bigbrother_clients::install_rustls_ring_provider();
    let client = reqwest::Client::new();
    let resp = client
        .get(format!("http://{media_addr}/unknown-path"))
        .send()
        .await;
    assert!(resp.is_ok(), "HTTP server should respond to requests");

    // Verify server task is still alive (degraded mode, not aborted)
    assert!(
        !server_task.is_finished(),
        "Server task should still be running in degraded mode"
    );

    // Trigger graceful shutdown
    trigger_tx.send(()).unwrap();

    // The server should shut down cleanly within 1 second without hanging
    let join_res = tokio::time::timeout(Duration::from_secs(1), server_task)
        .await
        .expect("Server task should shut down cleanly without hanging");

    let app_res = join_res.expect("Server task should join without panic");
    assert!(app_res.is_ok(), "Server should exit cleanly with Ok(())");
}

#[tokio::test]
async fn server_fails_fast_when_http_port_is_in_use() {
    let occupied_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let occupied_port = occupied_listener.local_addr().unwrap().port();

    let data_dir = TempServerDataDir::new();
    data_dir.write_config(&format!(
        r#"
console:
  enable: false
sources:
  telegram:
    enabled: true
    bot_token: "123456:dummy_token"
    user_id: 123
    api_url: "http://127.0.0.1:1/"
media:
  local_path: "/local"
  server:
    host: "127.0.0.1"
    port: {occupied_port}
    strm_path_prefix: "/strm"
"#
    ));

    let (_trigger_tx, trigger_rx) = tokio::sync::oneshot::channel::<()>();
    let data_dir_path = data_dir.path().to_str().unwrap().to_string();

    let server_task = tokio::spawn(async move {
        bigbrother::run_with_shutdown(&data_dir_path, async move {
            let _ = trigger_rx.await;
        })
        .await
    });

    // The server should fail fast because port is already bound, without hanging in tokio::join!
    let join_res = tokio::time::timeout(Duration::from_secs(2), server_task)
        .await
        .expect("Server should fail fast when port is occupied and not hang");

    let app_res = join_res.expect("Server task should join without panic");
    assert!(
        app_res.is_err(),
        "Server should return Err on port conflict"
    );

    drop(occupied_listener);
}

#[tokio::test]
async fn server_fails_fast_when_telegram_api_url_is_invalid() {
    let data_dir = TempServerDataDir::new();
    data_dir.write_config(
        r#"
console:
  enable: false
sources:
  telegram:
    enabled: true
    bot_token: "123456:dummy_token"
    user_id: 123
    api_url: "localhost:8081"
media:
  local_path: "/local"
  server:
    host: "127.0.0.1"
    port: 0
    strm_path_prefix: "/strm"
"#,
    );

    let (_trigger_tx, trigger_rx) = tokio::sync::oneshot::channel::<()>();
    let data_dir_path = data_dir.path().to_str().unwrap().to_string();

    let server_task = tokio::spawn(async move {
        bigbrother::run_with_shutdown(&data_dir_path, async move {
            let _ = trigger_rx.await;
        })
        .await
    });

    let join_res = tokio::time::timeout(Duration::from_secs(5), server_task)
        .await
        .expect("Server should fail fast on invalid telegram api_url and not hang");

    let app_res = join_res.expect("Server task should join without panic");
    match app_res {
        Err(AppError::InvalidParameter(msg)) => {
            assert!(msg.contains("invalid telegram api_url"));
            assert!(msg.contains("localhost:8081"));
        }
        other => panic!("expected InvalidParameter error, got: {other:?}"),
    }
}

#[tokio::test]
async fn server_starts_from_empty_data_dir_with_console_enabled_and_config_roundtrip() {
    let data_dir = TempServerDataDir::new_empty();
    assert!(!data_dir.path().join("config").exists());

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
    for _ in 0..80 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if let Ok(resp) = client.get("http://127.0.0.1:3200/api/config").send().await
            && resp.status() == reqwest::StatusCode::OK
        {
            ready = true;
            let json: serde_json::Value = resp.json().await.unwrap();
            assert_eq!(json["sections"]["console"]["enable"], true);
            assert_eq!(json["sections"]["console"]["host"], "0.0.0.0");
            assert_eq!(json["sections"]["console"]["port"], 3200);
            assert_eq!(json["pending_restart_sections"], serde_json::json!([]));
            break;
        }
    }
    assert!(
        ready,
        "Console should start automatically on 3200 from an empty data directory"
    );

    // Saving media.local section creates config/config.yaml automatically
    let lib_resp = client
        .put("http://127.0.0.1:3200/api/config/media.local")
        .json(&serde_json::json!({
            "local_path": "/srv/strm"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(lib_resp.status(), reqwest::StatusCode::OK);
    assert!(data_dir.path().join("config/config.yaml").exists());

    // Changing media.server adds pending_restart_sections
    let ms_resp = client
        .put("http://127.0.0.1:3200/api/config/media.server")
        .json(&serde_json::json!({
            "host": "0.0.0.0",
            "port": 3100,
            "advertise_base_url": "https://stream.example.com",
            "strm_path_prefix": "/d"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(ms_resp.status(), reqwest::StatusCode::OK);
    let ms_json: serde_json::Value = ms_resp.json().await.unwrap();
    assert_eq!(
        ms_json["pending_restart_sections"],
        serde_json::json!(["media.server"])
    );

    // Reverting media.server back to startup defaults clears pending_restart_sections
    let revert_resp = client
        .put("http://127.0.0.1:3200/api/config/media.server")
        .json(&serde_json::json!({
            "host": "0.0.0.0",
            "port": 3100,
            "advertise_base_url": "",
            "strm_path_prefix": "/d"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(revert_resp.status(), reqwest::StatusCode::OK);
    let revert_json: serde_json::Value = revert_resp.json().await.unwrap();
    assert_eq!(
        revert_json["pending_restart_sections"],
        serde_json::json!([])
    );

    trigger_tx.send(()).unwrap();
    let join_res = tokio::time::timeout(Duration::from_secs(2), server_task)
        .await
        .expect("Server task should shut down cleanly");
    assert!(join_res.unwrap().is_ok());
}

#[tokio::test]
async fn hot_reload_tmdb_pan1_pan115_and_openai_without_restart() {
    use std::sync::atomic::AtomicUsize;
    use wiremock::{
        Mock, MockServer, Request, Respond, ResponseTemplate,
        matchers::{body_string_contains, header, method, path, query_param},
    };

    let data_dir = TempServerDataDir::new();
    seed_valid_pan123_token(&data_dir, "pan123-main", "seeded-token");

    let tmdb_mock = MockServer::start().await;
    let pan1_v1 = MockServer::start().await;
    let pan1_v2 = MockServer::start().await;
    let pan115_mock = MockServer::start().await;
    let pan123_mock = MockServer::start().await;
    let openai_v1 = MockServer::start().await;
    let openai_v2 = MockServer::start().await;

    let console_port = free_port();
    let media_port = free_port();
    let local_lib = data_dir.path().join("strm");

    data_dir.write_config(&format!(
        r#"
console:
  enable: true
  host: "127.0.0.1"
  port: {console_port}
drives:
  - id: "pan123-main"
    name: "主 123 网盘"
    provider: pan123
    enabled: true
    priority: 100
    remote_path: "/lib"
    username: "alice"
    password: "pw"
    auth_server_base_url: "https://api.oplist.org"
sources:
  telegram:
    enabled: false
    bot_token: ""
    user_id: 0
  sites:
    - id: "pan1-main"
      name: "123分享"
      provider: pan1
      enabled: true
      base_url: "{}"
      cookie: "sid=v1"
      reply_message: "msg-v1"
  parsers:
    pan115:
      request_interval_ms: 0
metadata:
  tmdb:
    api_key: "bad-key"
  llm:
    api_key: ""
    base_url: ""
    model: ""
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
"#,
        pan1_v1.uri(),
        local_lib.display()
    ));

    // TMDB mocks
    Mock::given(method("GET"))
        .and(query_param("api_key", "bad-key"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .and(query_param("api_key", "good-key"))
        .and(query_param("query", "Fight Club"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "results": [{
                "id": 550,
                "title": "Fight Club",
                "original_title": "Fight Club",
                "release_date": "1999-10-15"
            }]
        })))
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/movie/550"))
        .and(query_param("api_key", "good-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": 550,
            "title": "Fight Club",
            "origin_country": ["US"],
            "release_date": "1999-10-15"
        })))
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .and(query_param("api_key", "good-key"))
        .and(query_param("query", "The Matrix"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "results": [{
                "id": 603,
                "title": "The Matrix",
                "original_title": "The Matrix",
                "release_date": "1999-03-31"
            }]
        })))
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/movie/603"))
        .and(query_param("api_key", "good-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": 603,
            "title": "The Matrix",
            "origin_country": ["US"],
            "release_date": "1999-03-31"
        })))
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(query_param("api_key", "good-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "results": []
        })))
        .with_priority(10)
        .mount(&tmdb_mock)
        .await;

    // Pan1 v1 & v2 mocks
    let search_html = |title: &str| {
        format!(
            r#"<li class="thread" data-tid="50570"><a href="?thread-50570.htm">{title}</a></li>"#
        )
    };
    Mock::given(method("GET"))
        .and(header("cookie", "sid=v1"))
        .respond_with(ResponseTemplate::new(200).set_body_string(search_html("Thread V1")))
        .expect(1)
        .mount(&pan1_v1)
        .await;

    Mock::given(method("GET"))
        .and(header("cookie", "sid=v2"))
        .and(wiremock::matchers::query_param_is_missing(
            "thread-50570.htm",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_string(search_html("Thread V2")))
        .expect(1)
        .mount(&pan1_v2)
        .await;
    let thread_calls = Arc::new(AtomicUsize::new(0));
    Mock::given(method("GET"))
        .and(header("cookie", "sid=v2"))
        .and(wiremock::matchers::query_param("thread-50570.htm", ""))
        .respond_with({
            let thread_calls = thread_calls.clone();
            move |_req: &Request| {
                if thread_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    ResponseTemplate::new(200).set_body_string(
                        r#"<script>var uid = 9;</script><div class="message" isfirst="1">请回复后再查看</div>"#,
                    )
                } else {
                    ResponseTemplate::new(200).set_body_string(
                        r#"<script>var uid = 9;</script><div class="message" isfirst="1"><a href="https://115.com/s/unlocked115?rc=1234">link</a></div>"#,
                    )
                }
            }
        })
        .expect(2)
        .mount(&pan1_v2)
        .await;
    Mock::given(method("POST"))
        .and(header("cookie", "sid=v2"))
        .and(wiremock::matchers::query_param(
            "post-create-50570-1.htm",
            "",
        ))
        .and(body_string_contains("message=msg-v2"))
        .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"code":0,"message":"ok"}"#))
        .expect(1)
        .mount(&pan1_v2)
        .await;

    // Pan115 mock (empty share -> immediate skipped OK, exercises rate limiter cleanly)
    Mock::given(method("GET"))
        .and(path("/webapi/share/snap"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "state": true,
            "error": "",
            "errno": 0,
            "data": { "count": 0, "list": [] }
        })))
        .mount(&pan115_mock)
        .await;

    // Pan123 library + obfuscated share mocks
    mount_dynamic_pan123_library_mocks(&pan123_mock, vec![(10, "lib".to_owned())]).await;
    struct ShareItemResponder;
    impl Respond for ShareItemResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let key = request
                .url
                .query_pairs()
                .find(|(k, _)| k == "ShareKey")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let name = format!("obf_{key}.mkv");
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": {
                    "Next": "-1",
                    "InfoList": [{
                        "fileId": 77,
                        "filename": name,
                        "type": 0,
                        "size": 2048,
                        "etag": format!("etag-{key}"),
                        "parentFileId": 0,
                        "trashed": 0
                    }]
                }
            }))
        }
    }
    Mock::given(method("GET"))
        .and(path("/api/share/get"))
        .respond_with(ShareItemResponder)
        .mount(&pan123_mock)
        .await;

    // OpenAI v1 & v2 mocks
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .and(header("Authorization", "Bearer sk-v1"))
        .and(body_string_contains("model-v1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": "{\"title\": \"Fight Club\", \"year\": \"1999\", \"language\": \"en\"}"
                }
            }]
        })))
        .expect(1)
        .mount(&openai_v1)
        .await;
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .and(header("Authorization", "Bearer sk-v2"))
        .and(body_string_contains("model-v2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": "{\"title\": \"The Matrix\", \"year\": \"1999\", \"language\": \"en\"}"
                }
            }]
        })))
        .expect(1)
        .mount(&openai_v2)
        .await;

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides {
            pan123_base_url: Some(pan123_mock.uri()),
            tmdb_base_url: Some(tmdb_mock.uri()),
            pan115_api_url: Some(format!("{}/webapi/share/snap", pan115_mock.uri())),
            ..Default::default()
        },
        console_port,
    )
    .await;

    // 1. TMDB hot reload: bad key fails, updated good key succeeds immediately
    let bad_tmdb = client
        .get(format!(
            "{console_base}/api/subscriptions/candidates?query=Fight%20Club"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(
        bad_tmdb.status(),
        reqwest::StatusCode::INTERNAL_SERVER_ERROR
    );

    let put_tmdb = client
        .put(format!("{console_base}/api/config/metadata"))
        .json(&serde_json::json!({
            "tmdb": {
                "api_key": { "action": "set", "value": "good-key" }
            },
            "llm": {
                "api_key": { "action": "keep" },
                "base_url": "",
                "model": ""
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(put_tmdb.status(), reqwest::StatusCode::OK);

    let good_tmdb = client
        .get(format!(
            "{console_base}/api/subscriptions/candidates?query=Fight%20Club"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(good_tmdb.status(), reqwest::StatusCode::OK);
    let tmdb_json: serde_json::Value = good_tmdb.json().await.unwrap();
    assert_eq!(tmdb_json["candidates"][0]["title"], "Fight Club");

    // 2. Pan1 site hot reload: search v1 -> switch to v2 -> search + reply unlock uses v2
    let pan1_res1: serde_json::Value = client
        .get(format!("{console_base}/api/community/threads?q=test"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(pan1_res1["items"][0]["title"], "Thread V1");

    let put_pan1 = client
        .put(format!("{console_base}/api/sources/sites/pan1-main"))
        .json(&serde_json::json!({
            "name": "123分享",
            "provider": "pan1",
            "enabled": true,
            "base_url": pan1_v2.uri(),
            "cookie": { "action": "set", "value": "sid=v2" },
            "reply_message": "msg-v2"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(put_pan1.status(), reqwest::StatusCode::OK);

    let pan1_res2: serde_json::Value = client
        .get(format!("{console_base}/api/community/threads?q=test"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(pan1_res2["items"][0]["title"], "Thread V2");

    let unlock_resp = client
        .post(format!("{console_base}/api/community/threads/import"))
        .json(&serde_json::json!({ "tids": [50570] }))
        .send()
        .await
        .unwrap();
    assert_eq!(unlock_resp.status(), reqwest::StatusCode::OK);

    // 3. Pan115 rate limit interval hot reload: 0ms -> 240ms -> 0ms
    let warm = client
        .post(format!("{console_base}/api/shares/import"))
        .json(&serde_json::json!({ "url": "https://115.com/s/s1?rc=1" }))
        .send()
        .await
        .unwrap();
    assert_eq!(warm.status(), reqwest::StatusCode::OK);

    assert_eq!(
        client
            .put(format!("{console_base}/api/config/sources.parsers"))
            .json(&serde_json::json!({ "pan115": { "request_interval_ms": 240 } }))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );
    let t_limited = tokio::time::Instant::now();
    for key in ["s2", "s3"] {
        let r = client
            .post(format!("{console_base}/api/shares/import"))
            .json(&serde_json::json!({ "url": format!("https://115.com/s/{key}?rc=1") }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), reqwest::StatusCode::OK);
    }
    assert!(
        t_limited.elapsed() >= Duration::from_millis(200),
        "expected Pan115 rate limiter delay >= 200ms, got {:?}",
        t_limited.elapsed()
    );

    assert_eq!(
        client
            .put(format!("{console_base}/api/config/sources.parsers"))
            .json(&serde_json::json!({ "pan115": { "request_interval_ms": 0 } }))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );
    // First request resets last_request_at without waiting; second runs immediately at 0ms
    client
        .post(format!("{console_base}/api/shares/import"))
        .json(&serde_json::json!({ "url": "https://115.com/s/s4?rc=1" }))
        .send()
        .await
        .unwrap();
    let t_fast = tokio::time::Instant::now();
    client
        .post(format!("{console_base}/api/shares/import"))
        .json(&serde_json::json!({ "url": "https://115.com/s/s5?rc=1" }))
        .send()
        .await
        .unwrap();
    assert!(
        t_fast.elapsed() < Duration::from_millis(150),
        "expected fast request at 0ms interval, got {:?}",
        t_fast.elapsed()
    );

    // 4. LLM toggle & switch: disabled -> v1 -> v2 -> cleared/disabled
    let import_share = |share_key: String, desc: String| {
        let client = client.clone();
        let base = console_base.clone();
        async move {
            let resp = client
                .post(format!("{base}/api/shares/import"))
                .json(&serde_json::json!({
                    "url": format!("https://www.123684.com/s/{share_key}?pwd=123"),
                    "description": desc
                }))
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), reqwest::StatusCode::OK);
            resp.json::<serde_json::Value>().await.unwrap()
        }
    };

    let skipped_disabled = import_share("k0".into(), "obscure desc zero".into()).await;
    assert_eq!(skipped_disabled["status"], "skipped");

    assert_eq!(
        client
            .put(format!("{console_base}/api/config/metadata"))
            .json(&serde_json::json!({
                "tmdb": { "api_key": { "action": "keep" } },
                "llm": {
                    "api_key": { "action": "set", "value": "sk-v1" },
                    "base_url": openai_v1.uri(),
                    "model": "model-v1"
                }
            }))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );
    let imported_v1 = import_share("k1".into(), "obscure desc one".into()).await;
    assert_eq!(imported_v1["status"], "succeeded");
    assert_eq!(imported_v1["title"], "Fight Club");

    assert_eq!(
        client
            .put(format!("{console_base}/api/config/metadata"))
            .json(&serde_json::json!({
                "tmdb": { "api_key": { "action": "keep" } },
                "llm": {
                    "api_key": { "action": "set", "value": "sk-v2" },
                    "base_url": openai_v2.uri(),
                    "model": "model-v2"
                }
            }))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );
    let imported_v2 = import_share("k2".into(), "obscure desc two".into()).await;
    assert_eq!(imported_v2["status"], "succeeded");
    assert_eq!(imported_v2["title"], "The Matrix");

    assert_eq!(
        client
            .put(format!("{console_base}/api/config/metadata"))
            .json(&serde_json::json!({
                "tmdb": { "api_key": { "action": "keep" } },
                "llm": {
                    "api_key": { "action": "clear" },
                    "base_url": openai_v2.uri(),
                    "model": "model-v2"
                }
            }))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );
    let skipped_again = import_share("k3".into(), "obscure desc three".into()).await;
    assert_eq!(skipped_again["status"], "skipped");

    pan1_v1.verify().await;
    pan1_v2.verify().await;
    openai_v1.verify().await;
    openai_v2.verify().await;

    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn hot_reload_library_and_emby_toggle_and_path_mapping() {
    use wiremock::{
        Mock, MockServer, Request, Respond, ResponseTemplate,
        matchers::{body_json, header, method, path, query_param_is_missing},
    };

    let data_dir = TempServerDataDir::new();
    seed_valid_pan123_token(&data_dir, "pan123-main", "seeded-token");

    let pan123_mock = MockServer::start().await;
    let emby_v1 = MockServer::start().await;
    let emby_v2 = MockServer::start().await;

    let local_v1 = data_dir.path().join("local_v1");
    let local_v2 = data_dir.path().join("local_v2");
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
    enabled: false
    bot_token: ""
    user_id: 0
drives:
  - id: "pan123-main"
    name: "主 123 网盘"
    provider: pan123
    enabled: true
    priority: 100
    remote_path: "/lib_v1"
    username: "alice"
    password: "pw"
    auth_server_base_url: "https://api.oplist.org"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
  emby:
    notify:
      enable: false
"#,
        local_v1.display()
    ));

    struct LibraryListResponder;
    impl Respond for LibraryListResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let parent = request
                .url
                .query_pairs()
                .find(|(k, _)| k == "parentFileId")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let list = match parent.as_str() {
                "0" => vec![
                    serde_json::json!({
                        "fileId": 10,
                        "filename": "lib_v1",
                        "type": 1,
                        "size": 0,
                        "etag": "e10",
                        "parentFileId": 0,
                        "trashed": 0
                    }),
                    serde_json::json!({
                        "fileId": 20,
                        "filename": "lib_v2",
                        "type": 1,
                        "size": 0,
                        "etag": "e20",
                        "parentFileId": 0,
                        "trashed": 0
                    }),
                ],
                "10" => vec![serde_json::json!({
                    "fileId": 100,
                    "filename": "MovieA (2024) {tmdb-10001}",
                    "type": 1,
                    "size": 0,
                    "etag": "e100",
                    "parentFileId": 10,
                    "trashed": 0
                })],
                "100" => vec![serde_json::json!({
                    "fileId": 101,
                    "filename": "MovieA.2024.mkv",
                    "type": 0,
                    "size": 100,
                    "etag": "e101",
                    "parentFileId": 100,
                    "trashed": 0
                })],
                "20" => vec![serde_json::json!({
                    "fileId": 200,
                    "filename": "MovieB (2025) {tmdb-10002}",
                    "type": 1,
                    "size": 0,
                    "etag": "e200",
                    "parentFileId": 20,
                    "trashed": 0
                })],
                "200" => vec![serde_json::json!({
                    "fileId": 201,
                    "filename": "MovieB.2025.mkv",
                    "type": 0,
                    "size": 200,
                    "etag": "e201",
                    "parentFileId": 200,
                    "trashed": 0
                })],
                _ => Vec::new(),
            };
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "lastFileId": -1, "fileList": list }
            }))
        }
    }
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .respond_with(LibraryListResponder)
        .mount(&pan123_mock)
        .await;

    Mock::given(method("POST"))
        .and(path("/emby/Library/Media/Updated"))
        .and(header("X-Emby-Token", "emby-tok-1"))
        .and(body_json(serde_json::json!({
            "Updates": [{ "Path": "/emby_v1/MovieA (2024) {tmdb-10001}/MovieA.2024.strm", "UpdateType": "Created" }]
        })))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&emby_v1)
        .await;

    Mock::given(method("POST"))
        .and(path("/emby/Library/Media/Updated"))
        .and(header("X-Emby-Token", "emby-tok-2"))
        .and(body_json(serde_json::json!({
            "Updates": [{ "Path": "/emby_v2/MovieB (2025) {tmdb-10002}/MovieB.2025.strm", "UpdateType": "Created" }]
        })))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&emby_v2)
        .await;

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides {
            pan123_base_url: Some(pan123_mock.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;

    let run_sync = || async {
        let start = client
            .post(format!("{console_base}/api/library/sync"))
            .send()
            .await
            .unwrap();
        assert_eq!(start.status(), reqwest::StatusCode::ACCEPTED);
        wait_for_sync_idle(&client, &console_base).await
    };

    // 1. Initial: emby disabled, writes local_v1
    let sync1 = run_sync().await;
    assert_eq!(sync1["status"], "succeeded");
    let strm_v1 = local_v1.join("MovieA (2024) {tmdb-10001}/MovieA.2024.strm");
    assert!(strm_v1.exists());

    // 2. Enable Emby v1 + remove local_v1 strm so next sync emits Created to emby_v1
    fs::remove_file(&strm_v1).unwrap();
    assert_eq!(
        client
            .put(format!("{console_base}/api/config/media.emby"))
            .json(&serde_json::json!({
                "server_url": emby_v1.uri(),
                "api_key": { "action": "set", "value": "emby-tok-1" },
                "notify": {
                    "enable": true,
                    "path_mapping": {
                        "local_prefix": local_v1.to_str().unwrap(),
                        "emby_prefix": "/emby_v1"
                    }
                },
                "proxy": {
                    "enable": false,
                    "host": "0.0.0.0",
                    "port": 8097
                }
            }))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );
    let sync2 = run_sync().await;
    assert_eq!(sync2["status"], "succeeded");
    assert_eq!(sync2["created"], 1);

    // 3. Hot reload drive remote_path + media.local local_path -> lib_v2/local_v2 AND media.emby -> emby_v2
    assert_eq!(
        client
            .put(format!("{console_base}/api/drives/pan123-main"))
            .json(&serde_json::json!({
                "name": "主 123 网盘",
                "provider": "pan123",
                "enabled": true,
                "priority": 100,
                "remote_path": "/lib_v2",
                "username": "alice",
                "password": { "action": "keep" },
                "auth_server_base_url": "https://api.oplist.org"
            }))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );
    assert_eq!(
        client
            .put(format!("{console_base}/api/config/media.local"))
            .json(&serde_json::json!({
                "local_path": local_v2.to_str().unwrap()
            }))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );
    assert_eq!(
        client
            .put(format!("{console_base}/api/config/media.emby"))
            .json(&serde_json::json!({
                "server_url": emby_v2.uri(),
                "api_key": { "action": "set", "value": "emby-tok-2" },
                "notify": {
                    "enable": true,
                    "path_mapping": {
                        "local_prefix": local_v2.to_str().unwrap(),
                        "emby_prefix": "/emby_v2"
                    }
                },
                "proxy": {
                    "enable": false,
                    "host": "0.0.0.0",
                    "port": 8097
                }
            }))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );
    let sync3 = run_sync().await;
    assert_eq!(sync3["status"], "succeeded");
    let strm_v2 = local_v2.join("MovieB (2025) {tmdb-10002}/MovieB.2025.strm");
    assert!(strm_v2.exists());

    // 4. Disable Emby notify again -> remove strm and resync should not hit emby_v2 (expect(1) holds)
    fs::remove_file(&strm_v2).unwrap();
    assert_eq!(
        client
            .put(format!("{console_base}/api/config/media.emby"))
            .json(&serde_json::json!({
                "server_url": emby_v2.uri(),
                "api_key": { "action": "keep" },
                "notify": {
                    "enable": false,
                    "path_mapping": {
                        "local_prefix": local_v2.to_str().unwrap(),
                        "emby_prefix": "/emby_v2"
                    }
                },
                "proxy": {
                    "enable": false,
                    "host": "0.0.0.0",
                    "port": 8097
                }
            }))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );
    let sync4 = run_sync().await;
    assert_eq!(sync4["status"], "succeeded");
    assert!(strm_v2.exists());

    emby_v1.verify().await;
    emby_v2.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn inflight_import_and_strm_sync_keep_startup_snapshot_while_saving_new_config() {
    use std::sync::atomic::{AtomicBool, AtomicI64};
    use tokio::sync::Notify;
    use wiremock::{
        Mock, MockServer, Request, Respond, ResponseTemplate,
        matchers::{body_json, method, path, query_param, query_param_is_missing},
    };

    let data_dir = TempServerDataDir::new();
    seed_valid_pan123_token(&data_dir, "pan123-main", "seeded-token");

    let pan123_mock = MockServer::start().await;
    let tmdb_mock = MockServer::start().await;
    let emby_v1 = MockServer::start().await;
    let emby_v2 = MockServer::start().await;
    let emby_v3 = MockServer::start().await;

    let local_v1 = data_dir.path().join("local_v1");
    let local_v2 = data_dir.path().join("local_v2");
    let local_v3 = data_dir.path().join("local_v3");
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
    enabled: false
    bot_token: ""
    user_id: 0
drives:
  - id: "pan123-main"
    name: "主 123 网盘"
    provider: pan123
    enabled: true
    priority: 100
    remote_path: "/lib_v1"
    username: "alice"
    password: "pw"
    auth_server_base_url: "https://api.oplist.org"
metadata:
  tmdb:
    api_key: "tmdb_v1"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
  emby:
    server_url: "{}"
    api_key: "k1"
    notify:
      enable: true
      path_mapping:
        local_prefix: "{}"
        emby_prefix: "/emby_v1"
"#,
        local_v1.display(),
        emby_v1.uri(),
        local_v1.display()
    ));

    let sync_entered = Arc::new(Notify::new());
    let delay_lib_v1_once = Arc::new(AtomicBool::new(true));

    struct DelayedSyncListResponder {
        entered: Arc<Notify>,
        delay_once: Arc<AtomicBool>,
    }

    impl Respond for DelayedSyncListResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let parent = request
                .url
                .query_pairs()
                .find(|(k, _)| k == "parentFileId")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            match parent.as_str() {
                "0" => ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "code": 0,
                    "message": "ok",
                    "data": {
                        "lastFileId": -1,
                        "fileList": [
                            {"fileId": 10, "filename": "lib_v1", "type": 1, "size": 0, "etag": "e10", "parentFileId": 0, "trashed": 0},
                            {"fileId": 20, "filename": "lib_v2", "type": 1, "size": 0, "etag": "e20", "parentFileId": 0, "trashed": 0},
                            {"fileId": 30, "filename": "lib_v3", "type": 1, "size": 0, "etag": "e30", "parentFileId": 0, "trashed": 0}
                        ]
                    }
                })),
                "10" => {
                    let resp = ResponseTemplate::new(200).set_body_json(serde_json::json!({
                        "code": 0,
                        "message": "ok",
                        "data": {
                            "lastFileId": -1,
                            "fileList": [
                                {"fileId": 110, "filename": "SyncOne (2024) {tmdb-10003}", "type": 1, "size": 0, "etag": "e110", "parentFileId": 10, "trashed": 0}
                            ]
                        }
                    }));
                    if self.delay_once.swap(false, Ordering::SeqCst) {
                        self.entered.notify_one();
                        resp.set_delay(Duration::from_millis(450))
                    } else {
                        resp
                    }
                }
                "110" => ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "code": 0,
                    "message": "ok",
                    "data": {
                        "lastFileId": -1,
                        "fileList": [
                            {"fileId": 101, "filename": "SyncOne.2024.mkv", "type": 0, "size": 100, "etag": "e101", "parentFileId": 110, "trashed": 0}
                        ]
                    }
                })),
                "20" => ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "code": 0,
                    "message": "ok",
                    "data": {
                        "lastFileId": -1,
                        "fileList": [
                            {"fileId": 120, "filename": "SyncTwo (2025) {tmdb-10004}", "type": 1, "size": 0, "etag": "e120", "parentFileId": 20, "trashed": 0}
                        ]
                    }
                })),
                "120" => ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "code": 0,
                    "message": "ok",
                    "data": {
                        "lastFileId": -1,
                        "fileList": [
                            {"fileId": 201, "filename": "SyncTwo.2025.mkv", "type": 0, "size": 200, "etag": "e201", "parentFileId": 120, "trashed": 0}
                        ]
                    }
                })),
                _ => ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "code": 0,
                    "message": "ok",
                    "data": { "lastFileId": -1, "fileList": [] }
                })),
            }
        }
    }

    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .respond_with(DelayedSyncListResponder {
            entered: sync_entered.clone(),
            delay_once: delay_lib_v1_once,
        })
        .mount(&pan123_mock)
        .await;

    let next_dir_id = Arc::new(AtomicI64::new(6000));
    Mock::given(method("POST"))
        .and(path("/upload/v1/file/mkdir"))
        .respond_with(move |_req: &Request| {
            let id = next_dir_id.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "dirID": id }
            }))
        })
        .mount(&pan123_mock)
        .await;

    let next_file_id = Arc::new(AtomicI64::new(8001));
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/create"))
        .respond_with(move |_req: &Request| {
            let id = next_file_id.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "Reuse": true, "fileID": id }
            }))
        })
        .mount(&pan123_mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/share/get"))
        .respond_with(|req: &Request| {
            let key = req
                .url
                .query_pairs()
                .find(|(k, _)| k == "ShareKey")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let filename = if key == "first" {
                "Inception.2010.mkv"
            } else {
                "Interstellar.2014.mkv"
            };
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": {
                    "Next": "-1",
                    "InfoList": [{
                        "fileId": 99,
                        "filename": filename,
                        "type": 0,
                        "size": 4096,
                        "etag": format!("etag-{key}"),
                        "parentFileId": 0,
                        "trashed": 0
                    }]
                }
            }))
        })
        .mount(&pan123_mock)
        .await;

    // TMDB mocks: pause first import INSIDE identify while tmdb/library/emby are hot-reloaded
    let identify_entered = Arc::new(Notify::new());
    let delay_identify_once = Arc::new(AtomicBool::new(true));
    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .and(query_param("query", "Inception"))
        .and(query_param("api_key", "tmdb_v1"))
        .respond_with({
            let entered = identify_entered.clone();
            let delay_once = delay_identify_once;
            move |_req: &Request| {
                let resp = ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "results": [{"id": 27205, "title": "Inception", "original_title": "Inception", "release_date": "2010-07-16"}]
                }));
                if delay_once.swap(false, Ordering::SeqCst) {
                    entered.notify_one();
                    resp.set_delay(Duration::from_millis(450))
                } else {
                    resp
                }
            }
        })
        .expect(1)
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/movie/27205"))
        .and(query_param("api_key", "tmdb_v1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": 27205,
            "title": "Inception",
            "origin_country": ["US"],
            "release_date": "2010-07-16"
        })))
        .expect(1)
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .and(query_param("query", "Interstellar"))
        .and(query_param("api_key", "tmdb_v2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "results": [{"id": 157336, "title": "Interstellar", "original_title": "Interstellar", "release_date": "2014-11-05"}]
        })))
        .expect(1)
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/movie/157336"))
        .and(query_param("api_key", "tmdb_v2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": 157336,
            "title": "Interstellar",
            "origin_country": ["US"],
            "release_date": "2014-11-05"
        })))
        .expect(1)
        .mount(&tmdb_mock)
        .await;

    // Emby expectations
    Mock::given(method("POST"))
        .and(path("/emby/Library/Media/Updated"))
        .and(body_json(serde_json::json!({
            "Updates": [{ "Path": "/emby_v1/SyncOne (2024) {tmdb-10003}/SyncOne.2024.strm", "UpdateType": "Created" }]
        })))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&emby_v1)
        .await;

    Mock::given(method("POST"))
        .and(path("/emby/Library/Media/Updated"))
        .and(body_json(serde_json::json!({
            "Updates": [{ "Path": "/emby_v2/SyncTwo (2025) {tmdb-10004}/SyncTwo.2025.strm", "UpdateType": "Created" }]
        })))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&emby_v2)
        .await;
    Mock::given(method("POST"))
        .and(path("/emby/Library/Media/Updated"))
        .and(body_json(serde_json::json!({
            "Updates": [{
                "Path": "/emby_v2/电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.strm",
                "UpdateType": "Created"
            }]
        })))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&emby_v2)
        .await;

    Mock::given(method("POST"))
        .and(path("/emby/Library/Media/Updated"))
        .and(body_json(serde_json::json!({
            "Updates": [{
                "Path": "/emby_v3/电影/欧美/Interstellar (2014) {tmdb-157336}/Interstellar.2014.strm",
                "UpdateType": "Created"
            }]
        })))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&emby_v3)
        .await;

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides {
            pan123_base_url: Some(pan123_mock.uri()),
            tmdb_base_url: Some(tmdb_mock.uri()),
            pan115_api_url: None,
            ..Default::default()
        },
        console_port,
    )
    .await;

    // A. STRM sync isolation: start sync on v1, save v2 mid-flight without blocking
    assert_eq!(
        client
            .post(format!("{console_base}/api/library/sync"))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::ACCEPTED
    );
    sync_entered.notified().await;

    let t_save_sync = tokio::time::Instant::now();
    assert_eq!(
        client
            .put(format!("{console_base}/api/drives/pan123-main"))
            .json(&serde_json::json!({
                "name": "主 123 网盘",
                "provider": "pan123",
                "enabled": true,
                "priority": 100,
                "remote_path": "/lib_v2",
                "username": "alice",
                "password": { "action": "keep" },
                "auth_server_base_url": "https://api.oplist.org"
            }))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );
    assert_eq!(
        client
            .put(format!("{console_base}/api/config/media.local"))
            .json(&serde_json::json!({
                "local_path": local_v2.to_str().unwrap()
            }))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );
    assert_eq!(
        client
            .put(format!("{console_base}/api/config/media.emby"))
            .json(&serde_json::json!({
                "server_url": emby_v2.uri(),
                "api_key": { "action": "set", "value": "k2" },
                "notify": {
                    "enable": true,
                    "path_mapping": {
                        "local_prefix": local_v2.to_str().unwrap(),
                        "emby_prefix": "/emby_v2"
                    }
                },
                "proxy": {
                    "enable": false,
                    "host": "0.0.0.0",
                    "port": 8097
                }
            }))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );
    assert!(
        t_save_sync.elapsed() < Duration::from_millis(250),
        "saving config during in-flight sync should not block: {:?}",
        t_save_sync.elapsed()
    );

    assert_eq!(
        wait_for_sync_idle(&client, &console_base).await["status"],
        "succeeded"
    );
    assert!(
        local_v1
            .join("SyncOne (2024) {tmdb-10003}/SyncOne.2024.strm")
            .exists()
    );
    assert!(
        !local_v2
            .join("SyncOne (2024) {tmdb-10003}/SyncOne.2024.strm")
            .exists()
    );

    // Subsequent sync uses v2 snapshot
    assert_eq!(
        client
            .post(format!("{console_base}/api/library/sync"))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::ACCEPTED
    );
    assert_eq!(
        wait_for_sync_idle(&client, &console_base).await["status"],
        "succeeded"
    );
    assert!(
        local_v2
            .join("SyncTwo (2025) {tmdb-10004}/SyncTwo.2025.strm")
            .exists()
    );

    // B. Media import isolation: start import while tmdb_v1 + library_v2 + emby_v2 are active,
    // save tmdb_v2 + library_v3 + emby_v3 mid-identify without blocking; first import must finish
    // both identify (/movie/27205 with tmdb_v1) and transfer (local_v2 + emby_v2) using startup snapshot.
    let import_task = {
        let client = client.clone();
        let base = console_base.clone();
        tokio::spawn(async move {
            client
                .post(format!("{base}/api/shares/import"))
                .json(&serde_json::json!({
                    "url": "https://www.123684.com/s/first?pwd=123"
                }))
                .send()
                .await
                .unwrap()
        })
    };
    identify_entered.notified().await;

    let t_save_import = tokio::time::Instant::now();
    assert_eq!(
        client
            .put(format!("{console_base}/api/config/metadata"))
            .json(&serde_json::json!({
                "tmdb": { "api_key": { "action": "set", "value": "tmdb_v2" } },
                "llm": { "api_key": { "action": "keep" }, "base_url": "", "model": "" }
            }))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );
    assert_eq!(
        client
            .put(format!("{console_base}/api/drives/pan123-main"))
            .json(&serde_json::json!({
                "name": "主 123 网盘",
                "provider": "pan123",
                "enabled": true,
                "priority": 100,
                "remote_path": "/lib_v3",
                "username": "alice",
                "password": { "action": "keep" },
                "auth_server_base_url": "https://api.oplist.org"
            }))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );
    assert_eq!(
        client
            .put(format!("{console_base}/api/config/media.local"))
            .json(&serde_json::json!({
                "local_path": local_v3.to_str().unwrap()
            }))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );
    assert_eq!(
        client
            .put(format!("{console_base}/api/config/media.emby"))
            .json(&serde_json::json!({
                "server_url": emby_v3.uri(),
                "api_key": { "action": "set", "value": "k3" },
                "notify": {
                    "enable": true,
                    "path_mapping": {
                        "local_prefix": local_v3.to_str().unwrap(),
                        "emby_prefix": "/emby_v3"
                    }
                },
                "proxy": {
                    "enable": false,
                    "host": "0.0.0.0",
                    "port": 8097
                }
            }))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::OK
    );
    assert!(
        t_save_import.elapsed() < Duration::from_millis(250),
        "saving config during in-flight import should not block: {:?}",
        t_save_import.elapsed()
    );

    let import1 = import_task.await.unwrap();
    assert_eq!(import1.status(), reqwest::StatusCode::OK);
    assert!(
        local_v2
            .join("电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.strm")
            .exists()
    );
    assert!(
        !local_v3
            .join("电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.strm")
            .exists()
    );

    // Next import uses tmdb_v2 + library_v3 + emby_v3 snapshot
    let import2 = client
        .post(format!("{console_base}/api/shares/import"))
        .json(&serde_json::json!({
            "url": "https://www.123684.com/s/second?pwd=123"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(import2.status(), reqwest::StatusCode::OK);
    assert!(
        local_v3
            .join("电影/欧美/Interstellar (2014) {tmdb-157336}/Interstellar.2014.strm")
            .exists()
    );

    tmdb_mock.verify().await;
    emby_v1.verify().await;
    emby_v2.verify().await;
    emby_v3.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn hot_reload_pan123_account_switch_clears_token_and_dir_cache_without_login() {
    use std::sync::atomic::AtomicUsize;
    use wiremock::{
        Mock, MockServer, Request, Respond, ResponseTemplate,
        matchers::{header, method, path, query_param_is_missing},
    };

    let data_dir = TempServerDataDir::new();
    let auth_a = MockServer::start().await;
    let auth_b = MockServer::start().await;
    let open_api = MockServer::start().await;

    let console_port = free_port();
    let media_port = free_port();
    let token_file = data_dir
        .path()
        .join("cache/drives/pan123-main/open_api_token.json");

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
drives:
  - id: "pan123-main"
    name: "主 123 网盘"
    provider: pan123
    enabled: true
    priority: 100
    remote_path: "/Media"
    username: "alice"
    password: "pw"
    auth_server_base_url: "{}"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
"#,
        auth_a.uri(),
        data_dir.path().join("local").display()
    ));

    mount_pan123_oauth_flow(
        &auth_a,
        &open_api,
        Pan123OauthMock {
            client_id: "cid-alice",
            expected_username: "alice",
            access_token: "token-alice",
            refresh_token: "rt-alice",
            expected_calls: 1,
            sign_in_expected_calls: Some(1),
        },
    )
    .await;

    // Track root listing queries per token to prove dir cache is cleared on username/auth switch
    // and preserved on password-only update.
    let root_queries_alice = Arc::new(AtomicUsize::new(0));
    let root_queries_bob_a = Arc::new(AtomicUsize::new(0));
    let root_queries_bob_b = Arc::new(AtomicUsize::new(0));

    struct AccountListResponder {
        token: &'static str,
        root_id: i64,
        child_name: &'static str,
        root_counter: Arc<AtomicUsize>,
    }

    impl Respond for AccountListResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let parent = request
                .url
                .query_pairs()
                .find(|(k, _)| k == "parentFileId")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let list = if parent == "0" {
                self.root_counter.fetch_add(1, Ordering::SeqCst);
                vec![serde_json::json!({
                    "fileId": self.root_id,
                    "filename": "Media",
                    "type": 1,
                    "size": 0,
                    "etag": format!("root-{}", self.token),
                    "parentFileId": 0,
                    "trashed": 0
                })]
            } else if parent == self.root_id.to_string() {
                vec![serde_json::json!({
                    "fileId": self.root_id + 1,
                    "filename": self.child_name,
                    "type": 1,
                    "size": 0,
                    "etag": format!("child-{}", self.token),
                    "parentFileId": self.root_id,
                    "trashed": 0
                })]
            } else {
                Vec::new()
            };
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "lastFileId": -1, "fileList": list }
            }))
        }
    }

    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .and(header("Authorization", "Bearer token-alice"))
        .respond_with(AccountListResponder {
            token: "alice",
            root_id: 100,
            child_name: "Alice Movie (2024) {tmdb-1}",
            root_counter: root_queries_alice.clone(),
        })
        .mount(&open_api)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .and(header("Authorization", "Bearer token-bob-a"))
        .respond_with(AccountListResponder {
            token: "bob-a",
            root_id: 200,
            child_name: "Bob Movie A (2024) {tmdb-2}",
            root_counter: root_queries_bob_a.clone(),
        })
        .mount(&open_api)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .and(header("Authorization", "Bearer token-bob-b"))
        .respond_with(AccountListResponder {
            token: "bob-b",
            root_id: 300,
            child_name: "Bob Movie B (2024) {tmdb-3}",
            root_counter: root_queries_bob_b.clone(),
        })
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

    // 1. Alice triggers OAuth and warms dir cache (/Media -> 100) via library sync
    run_library_sync_to_completion(&client, &console_base).await;
    assert_eq!(root_queries_alice.load(Ordering::SeqCst), 1);
    assert!(
        fs::read_to_string(&token_file)
            .unwrap()
            .contains("token-alice")
    );

    // Verify auth_a mocks fired once before resetting and mounting bob mocks
    auth_a.verify().await;
    auth_a.reset().await;

    // Mount Bob's OAuth on auth_a & open_api BEFORE saving username=bob, with expect(1)
    // so we prove saving credentials does NOT trigger external login, and the subsequent
    // library sync triggers exactly 1 OAuth flow!
    mount_pan123_oauth_flow(
        &auth_a,
        &open_api,
        Pan123OauthMock {
            client_id: "cid-bob-a",
            expected_username: "bob",
            access_token: "token-bob-a",
            refresh_token: "rt-bob-a",
            expected_calls: 1,
            sign_in_expected_calls: Some(2),
        },
    )
    .await;

    let switch_user = client
        .put(format!("{console_base}/api/drives/pan123-main"))
        .json(&serde_json::json!({
            "name": "主 123 网盘",
            "provider": "pan123",
            "enabled": true,
            "priority": 100,
            "remote_path": "/Media",
            "username": "bob",
            "password": { "action": "keep" },
            "auth_server_base_url": auth_a.uri()
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(switch_user.status(), reqwest::StatusCode::OK);
    assert!(
        !token_file.exists(),
        "changing username must remove disk token cache immediately"
    );
    assert!(
        auth_a.received_requests().await.unwrap().is_empty(),
        "saving username must NOT automatically trigger external OAuth login"
    );

    run_library_sync_to_completion(&client, &console_base).await;
    assert_eq!(
        root_queries_bob_a.load(Ordering::SeqCst),
        1,
        "dir cache must be cleared so root /Media is requeried under Bob (id 200)"
    );
    assert!(
        fs::read_to_string(&token_file)
            .unwrap()
            .contains("token-bob-a")
    );

    // 3. Switch auth_server_base_url to auth_b -> clears cache without login, next request uses auth_b
    mount_pan123_oauth_flow(
        &auth_b,
        &open_api,
        Pan123OauthMock {
            client_id: "cid-bob-b",
            expected_username: "bob",
            access_token: "token-bob-b",
            refresh_token: "rt-bob-b",
            expected_calls: 1,
            sign_in_expected_calls: None,
        },
    )
    .await;
    let switch_auth = client
        .put(format!("{console_base}/api/drives/pan123-main"))
        .json(&serde_json::json!({
            "name": "主 123 网盘",
            "provider": "pan123",
            "enabled": true,
            "priority": 100,
            "remote_path": "/Media",
            "username": "bob",
            "password": { "action": "keep" },
            "auth_server_base_url": auth_b.uri()
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(switch_auth.status(), reqwest::StatusCode::OK);
    assert!(
        !token_file.exists(),
        "changing auth_server_base_url must remove disk token cache immediately"
    );
    assert!(
        auth_b.received_requests().await.unwrap().is_empty(),
        "saving auth_server_base_url must NOT trigger external OAuth login"
    );

    run_library_sync_to_completion(&client, &console_base).await;
    assert_eq!(
        root_queries_bob_b.load(Ordering::SeqCst),
        1,
        "dir cache must be cleared on auth_server_base_url change (id 300)"
    );
    assert!(
        fs::read_to_string(&token_file)
            .unwrap()
            .contains("token-bob-b")
    );

    // 4. Password-only update preserves disk token cache AND dir cache (root_queries_bob_b remains 1)
    let update_pw = client
        .put(format!("{console_base}/api/drives/pan123-main"))
        .json(&serde_json::json!({
            "name": "主 123 网盘",
            "provider": "pan123",
            "enabled": true,
            "priority": 100,
            "remote_path": "/Media",
            "username": "bob",
            "password": { "action": "set", "value": "pw2" },
            "auth_server_base_url": auth_b.uri()
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(update_pw.status(), reqwest::StatusCode::OK);
    assert!(
        fs::read_to_string(&token_file)
            .unwrap()
            .contains("token-bob-b"),
        "password-only update should keep existing disk token cache"
    );

    run_library_sync_to_completion(&client, &console_base).await;
    assert_eq!(
        root_queries_bob_b.load(Ordering::SeqCst),
        1,
        "password-only update should preserve dir cache without re-querying root"
    );

    auth_a.verify().await;
    auth_b.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn integration_connectivity_tests_cover_unconfigured_auth_failure_redaction_and_success() {
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{header, method, path, query_param},
    };

    let data_dir = TempServerDataDir::new();
    let media_port = free_port();
    let console_port = free_port();

    let pan1_mock = MockServer::start().await;
    let tmdb_mock = MockServer::start().await;
    let openai_mock = MockServer::start().await;
    let emby_mock = MockServer::start().await;
    let telegram_mock = MockServer::start().await;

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

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides {
            tmdb_base_url: Some(tmdb_mock.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;

    // 1. Unconfigured integrations all return 400 without issuing upstream requests
    for target in ["tmdb", "llm", "emby", "sources.telegram"] {
        let resp = client
            .post(format!("{console_base}/api/integrations/{target}/test"))
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            reqwest::StatusCode::BAD_REQUEST,
            "unconfigured {target}"
        );
        let json: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(json["target"], target);
        assert_eq!(json["ok"], false);
        assert_eq!(json["message"], "配置未完成");
        assert!(json["details"].is_null());
        assert!(json["error"].is_string());
    }

    // Missing dynamic site/channel returns 404 NotFound
    assert_eq!(
        client
            .post(format!("{console_base}/api/sources/sites/pan1-main/test"))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::NOT_FOUND
    );
    assert_eq!(
        client
            .post(format!("{console_base}/api/notifications/tg-main/test"))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::NOT_FOUND
    );

    let unknown_resp = client
        .post(format!("{console_base}/api/integrations/pan123/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(unknown_resp.status(), reqwest::StatusCode::BAD_REQUEST);
    let unknown_json: serde_json::Value = unknown_resp.json().await.unwrap();
    assert!(
        unknown_json["error"]
            .as_str()
            .unwrap()
            .contains("unknown integration target")
    );

    assert!(pan1_mock.received_requests().await.unwrap().is_empty());
    assert!(tmdb_mock.received_requests().await.unwrap().is_empty());
    assert!(openai_mock.received_requests().await.unwrap().is_empty());
    assert!(emby_mock.received_requests().await.unwrap().is_empty());
    assert!(telegram_mock.received_requests().await.unwrap().is_empty());

    // 2. Auth failures (401) and secret redaction on upstream 500
    let pan1_secret_v1 = "bbs_sid=pan1-e2e-secret-111";
    let pan1_secret_v2 = "bbs_sid=pan1-e2e-secret-v2-666";
    let tmdb_secret = "tmdb-e2e-secret-222";
    let openai_secret = "sk-openai-e2e-secret-333";
    let emby_secret = "emby-e2e-secret-444";
    let tg_secret_v1 = "111222:TG_E2E_SECRET_555";
    let tg_secret_v2 = "333444:TG_E2E_SECRET_V2_777";
    let all_secrets = [
        pan1_secret_v1,
        pan1_secret_v2,
        tmdb_secret,
        openai_secret,
        emby_secret,
        tg_secret_v1,
        tg_secret_v2,
    ];
    let assert_no_secrets = |body: &str, context: &str| {
        for secret in all_secrets {
            assert!(
                !body.contains(secret),
                "{context}: secret leaked in HTTP body: {body}"
            );
        }
    };

    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&pan1_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/"))
        .and(header("cookie", pan1_secret_v1))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>var uid = 0;</html>"))
        .mount(&pan1_mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/configuration"))
        .and(query_param("api_key", tmdb_secret))
        .respond_with(ResponseTemplate::new(401).set_body_string(format!("bad {tmdb_secret}")))
        .mount(&tmdb_mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(header("Authorization", format!("Bearer {openai_secret}")))
        .respond_with(ResponseTemplate::new(401).set_body_string(format!("bad {openai_secret}")))
        .mount(&openai_mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/emby/System/Info"))
        .and(header("X-Emby-Token", emby_secret))
        .respond_with(ResponseTemplate::new(401).set_body_string(format!("bad {emby_secret}")))
        .mount(&emby_mock)
        .await;

    Mock::given(method("POST"))
        .and(path(format!("/bot{tg_secret_v1}/GetWebhookInfo")))
        .respond_with(ResponseTemplate::new(401).set_body_json(serde_json::json!({
            "ok": false,
            "error_code": 401,
            "description": "Unauthorized"
        })))
        .mount(&telegram_mock)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/bot{tg_secret_v1}/getMe")))
        .respond_with(ResponseTemplate::new(401).set_body_json(serde_json::json!({
            "ok": false,
            "error_code": 401,
            "description": "Unauthorized"
        })))
        .mount(&telegram_mock)
        .await;

    let create_site_resp = client
        .post(format!("{console_base}/api/sources/sites"))
        .json(&serde_json::json!({
            "id": "pan1-main",
            "name": "123分享",
            "provider": "pan1",
            "enabled": true,
            "base_url": pan1_mock.uri(),
            "cookie": { "action": "set", "value": pan1_secret_v1 },
            "reply_message": "ok"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_site_resp.status(), reqwest::StatusCode::CREATED);

    let create_notify_resp = client
        .post(format!("{console_base}/api/notifications"))
        .json(&serde_json::json!({
            "id": "tg-main",
            "name": "主通知",
            "provider": "telegram",
            "enabled": true,
            "use_source_bot": true,
            "bot_token": { "action": "keep" },
            "chat_id": -1001234567890_i64,
            "api_url": ""
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_notify_resp.status(), reqwest::StatusCode::CREATED);

    for (section, payload) in [
        (
            "metadata",
            serde_json::json!({
                "tmdb": {
                    "api_key": { "action": "set", "value": tmdb_secret }
                },
                "llm": {
                    "api_key": { "action": "set", "value": openai_secret },
                    "base_url": format!("{}/v1", openai_mock.uri()),
                    "model": "gpt-4o-mini"
                }
            }),
        ),
        (
            "media.emby",
            serde_json::json!({
                "server_url": emby_mock.uri(),
                "api_key": { "action": "set", "value": emby_secret },
                "notify": {
                    "enable": false,
                    "path_mapping": { "local_prefix": "", "emby_prefix": "" }
                },
                "proxy": {
                    "enable": false,
                    "host": "0.0.0.0",
                    "port": 8097
                }
            }),
        ),
        (
            "sources.telegram",
            serde_json::json!({
                "enabled": false,
                "bot_token": { "action": "set", "value": tg_secret_v1 },
                "user_id": 1001,
                "api_url": telegram_mock.uri()
            }),
        ),
    ] {
        let save_resp = client
            .put(format!("{console_base}/api/config/{section}"))
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(
            save_resp.status(),
            reqwest::StatusCode::OK,
            "save {section}"
        );
    }

    for (url, expected_target) in [
        (
            format!("{console_base}/api/sources/sites/pan1-main/test"),
            "site:pan1-main",
        ),
        (format!("{console_base}/api/integrations/tmdb/test"), "tmdb"),
        (format!("{console_base}/api/integrations/llm/test"), "llm"),
        (format!("{console_base}/api/integrations/emby/test"), "emby"),
        (
            format!("{console_base}/api/integrations/sources.telegram/test"),
            "sources.telegram",
        ),
        (
            format!("{console_base}/api/notifications/tg-main/test"),
            "notification:tg-main",
        ),
    ] {
        let resp = client.post(url).send().await.unwrap();
        assert_eq!(
            resp.status(),
            reqwest::StatusCode::UNAUTHORIZED,
            "auth failure {expected_target}"
        );
        let body = resp.text().await.unwrap();
        assert_no_secrets(&body, &format!("auth failure {expected_target}"));
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(json["target"], expected_target);
        assert_eq!(json["ok"], false);
        assert_eq!(json["message"], "鉴权失败");
        assert!(json["details"].is_null());
    }

    // 500 echoing secret -> 502 with [REDACTED]
    openai_mock.reset().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(
            ResponseTemplate::new(500).set_body_string(format!("upstream error {openai_secret}")),
        )
        .mount(&openai_mock)
        .await;
    let err_500_resp = client
        .post(format!("{console_base}/api/integrations/llm/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(err_500_resp.status(), reqwest::StatusCode::BAD_GATEWAY);
    let err_500_body = err_500_resp.text().await.unwrap();
    assert_no_secrets(&err_500_body, "llm 500");
    let err_500_json: serde_json::Value = serde_json::from_str(&err_500_body).unwrap();
    assert_eq!(err_500_json["ok"], false);
    assert_eq!(err_500_json["message"], "连接测试失败");
    assert!(
        err_500_json["error"]
            .as_str()
            .unwrap()
            .contains("[REDACTED]")
    );

    // 3. Hot-reload updated credentials & verify read-only connectivity tests succeed
    pan1_mock.reset().await;
    tmdb_mock.reset().await;
    openai_mock.reset().await;
    emby_mock.reset().await;
    telegram_mock.reset().await;

    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&pan1_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/"))
        .and(header("cookie", pan1_secret_v2))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("<html><script>var uid = 25729;</script></html>"),
        )
        .expect(1)
        .mount(&pan1_mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/configuration"))
        .and(query_param("api_key", tmdb_secret))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "images": { "base_url": "http://image.tmdb.org/t/p/" }
        })))
        .expect(1)
        .mount(&tmdb_mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(header("Authorization", format!("Bearer {openai_secret}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "object": "list",
            "data": [{ "id": "gpt-4o-mini" }, { "id": "gpt-4.1" }]
        })))
        .expect(1)
        .mount(&openai_mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/emby/System/Info"))
        .and(header("X-Emby-Token", emby_secret))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ServerName": "Living Room Emby",
            "Version": "4.8.10.0",
            "Id": "emby-srv-1"
        })))
        .expect(1)
        .mount(&emby_mock)
        .await;

    Mock::given(method("GET"))
        .and(path(format!("/bot{tg_secret_v2}/getMe")))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": {
                "id": 333444,
                "is_bot": true,
                "first_name": "E2E Bot",
                "username": "e2e_test_bot"
            }
        })))
        .expect(2)
        .mount(&telegram_mock)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/bot{tg_secret_v2}/getChat")))
        .and(query_param("chat_id", "-1001234567890"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": {
                "id": -1001234567890_i64,
                "type": "supergroup",
                "title": "E2E Alerts"
            }
        })))
        .expect(1)
        .mount(&telegram_mock)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/bot{tg_secret_v2}/GetWebhookInfo")))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": { "url": "", "has_custom_certificate": false, "pending_update_count": 0 }
        })))
        .mount(&telegram_mock)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/bot{tg_secret_v2}/GetMe")))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": {
                "id": 333444,
                "is_bot": true,
                "first_name": "E2E Bot",
                "username": "e2e_test_bot",
                "can_join_groups": true,
                "can_read_all_group_messages": false,
                "supports_inline_queries": false,
                "has_main_web_app": false
            }
        })))
        .mount(&telegram_mock)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/bot{tg_secret_v2}/GetUpdates")))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": []
        })))
        .mount(&telegram_mock)
        .await;

    let pan1_reload = client
        .put(format!("{console_base}/api/sources/sites/pan1-main"))
        .json(&serde_json::json!({
            "name": "123分享",
            "provider": "pan1",
            "enabled": true,
            "base_url": pan1_mock.uri(),
            "cookie": { "action": "set", "value": pan1_secret_v2 },
            "reply_message": "ok"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(pan1_reload.status(), reqwest::StatusCode::OK);

    let tg_reload = client
        .put(format!("{console_base}/api/config/sources.telegram"))
        .json(&serde_json::json!({
            "enabled": true,
            "bot_token": { "action": "set", "value": tg_secret_v2 },
            "user_id": 1001,
            "api_url": telegram_mock.uri()
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(tg_reload.status(), reqwest::StatusCode::OK);

    let pan1_ok_resp = client
        .post(format!("{console_base}/api/sources/sites/pan1-main/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(pan1_ok_resp.status(), reqwest::StatusCode::OK);
    let pan1_ok_body = pan1_ok_resp.text().await.unwrap();
    assert_no_secrets(&pan1_ok_body, "pan1 ok");
    let pan1_ok: serde_json::Value = serde_json::from_str(&pan1_ok_body).unwrap();
    assert_eq!(pan1_ok["ok"], true);
    assert_eq!(pan1_ok["details"]["kind"], "pan1");
    assert_eq!(pan1_ok["details"]["uid"], 25729);
    assert!(pan1_ok["error"].is_null());

    let tmdb_ok_resp = client
        .post(format!("{console_base}/api/integrations/tmdb/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(tmdb_ok_resp.status(), reqwest::StatusCode::OK);
    let tmdb_ok_body = tmdb_ok_resp.text().await.unwrap();
    assert_no_secrets(&tmdb_ok_body, "tmdb ok");
    let tmdb_ok: serde_json::Value = serde_json::from_str(&tmdb_ok_body).unwrap();
    assert_eq!(tmdb_ok["ok"], true);
    assert!(tmdb_ok["details"].is_null());

    let llm_ok_resp = client
        .post(format!("{console_base}/api/integrations/llm/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(llm_ok_resp.status(), reqwest::StatusCode::OK);
    let llm_ok_body = llm_ok_resp.text().await.unwrap();
    assert_no_secrets(&llm_ok_body, "llm ok");
    let llm_ok: serde_json::Value = serde_json::from_str(&llm_ok_body).unwrap();
    assert_eq!(llm_ok["ok"], true);
    assert_eq!(llm_ok["details"]["kind"], "llm");
    assert_eq!(llm_ok["details"]["model"], "gpt-4o-mini");
    assert_eq!(llm_ok["details"]["listed_models_count"], 2);
    assert_eq!(llm_ok["details"]["model_listed"], true);

    let emby_ok_resp = client
        .post(format!("{console_base}/api/integrations/emby/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(emby_ok_resp.status(), reqwest::StatusCode::OK);
    let emby_ok_body = emby_ok_resp.text().await.unwrap();
    assert_no_secrets(&emby_ok_body, "emby ok");
    let emby_ok: serde_json::Value = serde_json::from_str(&emby_ok_body).unwrap();
    assert_eq!(emby_ok["ok"], true);
    assert_eq!(emby_ok["details"]["kind"], "emby");
    assert_eq!(emby_ok["details"]["server_name"], "Living Room Emby");
    assert_eq!(emby_ok["details"]["version"], "4.8.10.0");
    assert_eq!(emby_ok["details"]["server_id"], "emby-srv-1");
    assert_eq!(emby_ok["details"]["notify_enabled"], false);

    let tg_ok_resp = client
        .post(format!(
            "{console_base}/api/integrations/sources.telegram/test"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(tg_ok_resp.status(), reqwest::StatusCode::OK);
    let tg_ok_body = tg_ok_resp.text().await.unwrap();
    assert_no_secrets(&tg_ok_body, "sources.telegram ok");
    let tg_ok: serde_json::Value = serde_json::from_str(&tg_ok_body).unwrap();
    assert_eq!(tg_ok["ok"], true);
    assert_eq!(tg_ok["details"]["kind"], "telegram");
    assert_eq!(tg_ok["details"]["bot_id"], 333444);
    assert_eq!(tg_ok["details"]["username"], "e2e_test_bot");
    assert_eq!(tg_ok["details"]["first_name"], "E2E Bot");

    let notify_ok_resp = client
        .post(format!("{console_base}/api/notifications/tg-main/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(notify_ok_resp.status(), reqwest::StatusCode::OK);
    let notify_ok_body = notify_ok_resp.text().await.unwrap();
    assert_no_secrets(&notify_ok_body, "notification:tg-main ok");
    let notify_ok: serde_json::Value = serde_json::from_str(&notify_ok_body).unwrap();
    assert_eq!(notify_ok["ok"], true);
    assert_eq!(notify_ok["target"], "notification:tg-main");
    assert_eq!(notify_ok["details"]["bot_id"], 333444);

    pan1_mock.verify().await;
    tmdb_mock.verify().await;
    openai_mock.verify().await;
    emby_mock.verify().await;
    telegram_mock.verify().await;

    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn ntfy_channel_create_test_and_hot_reload_work_without_restart() {
    use base64::{Engine, engine::general_purpose::STANDARD as BASE64_STANDARD};
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{body_json, header, method, path},
    };

    let data_dir = TempServerDataDir::new();
    let media_port = free_port();
    let console_port = free_port();
    let ntfy_mock = MockServer::start().await;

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

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides::default(),
        console_port,
    )
    .await;

    let token = "tk_e2e_secret_123456";
    Mock::given(method("POST"))
        .and(path("/ntfy"))
        .and(header("authorization", format!("Bearer {token}").as_str()))
        .and(body_json(serde_json::json!({
            "topic": "topic-v1",
            "title": "BigBrother 测试通知",
            "message": "BigBrother ntfy 通知渠道连通性测试成功",
            "priority": 2
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": "e2e-msg-1",
            "topic": "topic-v1"
        })))
        .expect(1)
        .mount(&ntfy_mock)
        .await;

    let create_resp = client
        .post(format!("{console_base}/api/notifications"))
        .json(&serde_json::json!({
            "id": "ntfy-main",
            "name": "主 ntfy",
            "provider": "ntfy",
            "enabled": true,
            "server_url": format!("{}/ntfy/", ntfy_mock.uri()),
            "topic": "topic-v1",
            "token": { "action": "set", "value": token },
            "priority": 4,
            "tags": ["bell"]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_resp.status(), reqwest::StatusCode::CREATED);
    let create_text = create_resp.text().await.unwrap();
    assert!(!create_text.contains(token));
    let create_json: serde_json::Value = serde_json::from_str(&create_text).unwrap();
    assert_eq!(
        create_json["pending_restart_sections"],
        serde_json::json!([])
    );

    let test_v1 = client
        .post(format!("{console_base}/api/notifications/ntfy-main/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(test_v1.status(), reqwest::StatusCode::OK);
    let test_v1_json: serde_json::Value = test_v1.json().await.unwrap();
    assert_eq!(test_v1_json["ok"], true);
    assert_eq!(test_v1_json["target"], "notification:ntfy-main");
    assert_eq!(test_v1_json["details"]["kind"], "ntfy");
    assert_eq!(test_v1_json["details"]["topic"], "topic-v1");
    assert_eq!(test_v1_json["details"]["message_id"], "e2e-msg-1");

    // Hot-reload update: switch topic and auth to Basic Auth without restarting server
    let password = "pw-e2e-secret";
    let expected_basic = BASE64_STANDARD.encode(format!("ops:{password}"));
    Mock::given(method("POST"))
        .and(path("/"))
        .and(header(
            "authorization",
            format!("Basic {expected_basic}").as_str(),
        ))
        .and(body_json(serde_json::json!({
            "topic": "topic-v2",
            "title": "BigBrother 测试通知",
            "message": "BigBrother ntfy 通知渠道连通性测试成功",
            "priority": 2
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": "e2e-msg-2",
            "topic": "topic-v2"
        })))
        .expect(1)
        .mount(&ntfy_mock)
        .await;

    let upd_resp = client
        .put(format!("{console_base}/api/notifications/ntfy-main"))
        .json(&serde_json::json!({
            "name": "主 ntfy Basic",
            "provider": "ntfy",
            "enabled": true,
            "server_url": ntfy_mock.uri(),
            "topic": "topic-v2",
            "token": { "action": "clear" },
            "username": "ops",
            "password": { "action": "set", "value": password },
            "priority": 3
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(upd_resp.status(), reqwest::StatusCode::OK);
    let upd_text = upd_resp.text().await.unwrap();
    assert!(!upd_text.contains(password));
    let upd_json: serde_json::Value = serde_json::from_str(&upd_text).unwrap();
    assert_eq!(upd_json["pending_restart_sections"], serde_json::json!([]));

    let test_v2 = client
        .post(format!("{console_base}/api/notifications/ntfy-main/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(test_v2.status(), reqwest::StatusCode::OK);
    let test_v2_json: serde_json::Value = test_v2.json().await.unwrap();
    assert_eq!(test_v2_json["details"]["topic"], "topic-v2");
    assert_eq!(test_v2_json["details"]["message_id"], "e2e-msg-2");

    ntfy_mock.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}
