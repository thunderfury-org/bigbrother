use super::*;
use std::{
    fs,
    net::TcpListener,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

static TEMP_DIR_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempServerDataDir {
    path: PathBuf,
}

impl TempServerDataDir {
    fn new() -> Self {
        let dir = Self::new_empty();
        fs::create_dir_all(dir.path.join("config")).unwrap();
        dir
    }

    fn new_empty() -> Self {
        let counter = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "bigbrother-server-test-{}-{counter}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn write_config(&self, config: &str) {
        fs::write(self.path.join("config/config.yaml"), config).unwrap();
    }
}

impl Drop for TempServerDataDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    port
}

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
        run_with_shutdown(&data_dir_path, async move {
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
        run_with_shutdown(&data_dir_path, async move {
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
        run_with_shutdown(&data_dir_path, async move {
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
        run_with_shutdown(&data_dir_path, async move {
            let _ = trigger_rx.await;
        })
        .await
    });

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
        run_with_shutdown(&data_dir_path, async move {
            let _ = trigger_rx.await;
        })
        .await
    });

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

async fn start_server_and_wait_ready(
    data_dir: &TempServerDataDir,
    endpoints: super::super::context::TestEndpointOverrides,
    console_port: u16,
) -> (
    reqwest::Client,
    String,
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<AppResult<()>>,
) {
    let (trigger_tx, trigger_rx) = tokio::sync::oneshot::channel::<()>();
    let data_dir_path = data_dir.path().to_str().unwrap().to_string();
    let server_task = tokio::spawn(async move {
        run_with_shutdown_and_endpoints(&data_dir_path, endpoints, async move {
            let _ = trigger_rx.await;
        })
        .await
    });

    let client = reqwest::Client::new();
    let console_base = format!("http://127.0.0.1:{console_port}");
    let mut ready = false;
    for _ in 0..80 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if let Ok(resp) = client
            .get(format!("{console_base}/api/config"))
            .send()
            .await
            && resp.status() == reqwest::StatusCode::OK
        {
            ready = true;
            break;
        }
    }
    assert!(
        ready,
        "Console HTTP server should become ready on {console_base}"
    );
    (client, console_base, trigger_tx, server_task)
}

async fn shutdown_test_server(
    trigger_tx: tokio::sync::oneshot::Sender<()>,
    server_task: tokio::task::JoinHandle<AppResult<()>>,
) {
    let _ = trigger_tx.send(());
    let join_res = tokio::time::timeout(Duration::from_secs(3), server_task)
        .await
        .expect("Server task should shut down cleanly");
    assert!(join_res.unwrap().is_ok());
}

fn seed_valid_pan123_token(data_dir: &TempServerDataDir, drive_id: &str, token: &str) {
    let cache_dir = data_dir.path().join("cache/drives").join(drive_id);
    fs::create_dir_all(&cache_dir).unwrap();
    let expires = (time::OffsetDateTime::now_utc() + time::Duration::hours(2))
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    fs::write(
        cache_dir.join("open_api_token.json"),
        serde_json::json!({
            "token": token,
            "refresh_token": "rt-seeded",
            "expire": expires
        })
        .to_string(),
    )
    .unwrap();
}

async fn wait_for_sync_idle(client: &reqwest::Client, console_base: &str) -> serde_json::Value {
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(25)).await;
        let state: serde_json::Value = client
            .get(format!("{console_base}/api/library/sync"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if state["status"] != "running" {
            return state;
        }
    }
    panic!("library sync timed out");
}

async fn mount_dynamic_pan123_library_mocks(
    pan123_mock: &wiremock::MockServer,
    root_entries: Vec<(i64, String)>,
) {
    use std::sync::atomic::AtomicI64;
    use wiremock::{
        Mock, Request, Respond, ResponseTemplate,
        matchers::{method, path, query_param_is_missing},
    };

    struct ListResponder {
        roots: Vec<(i64, String)>,
    }

    impl Respond for ListResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let parent = request
                .url
                .query_pairs()
                .find(|(k, _)| k == "parentFileId")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let list = if parent == "0" {
                self.roots
                    .iter()
                    .map(|(id, name)| {
                        serde_json::json!({
                            "fileId": id,
                            "filename": name,
                            "type": 1,
                            "size": 0,
                            "etag": format!("e{id}"),
                            "parentFileId": 0,
                            "trashed": 0
                        })
                    })
                    .collect::<Vec<_>>()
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

    let next_dir_id = Arc::new(AtomicI64::new(5000));
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .respond_with(ListResponder {
            roots: root_entries,
        })
        .mount(pan123_mock)
        .await;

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
        .mount(pan123_mock)
        .await;

    let next_file_id = Arc::new(AtomicI64::new(9001));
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
        .mount(pan123_mock)
        .await;
}

struct Pan123OauthMock<'a> {
    client_id: &'a str,
    expected_username: &'a str,
    access_token: &'a str,
    refresh_token: &'a str,
    expected_calls: u64,
    sign_in_expected_calls: Option<u64>,
}

async fn mount_pan123_oauth_flow(
    auth_mock: &wiremock::MockServer,
    open_api_mock: &wiremock::MockServer,
    spec: Pan123OauthMock<'_>,
) {
    use base64::{Engine, engine::general_purpose};
    use wiremock::{
        Mock, ResponseTemplate,
        matchers::{body_json_string, method, path, query_param},
    };

    let Pan123OauthMock {
        client_id,
        expected_username,
        access_token,
        refresh_token,
        expected_calls,
        sign_in_expected_calls,
    } = spec;

    let auth_url = format!(
        "{}/auth?client_id={client_id}&redirect_uri={}/callback&scope=user:base&state=OpenList",
        auth_mock.uri(),
        auth_mock.uri()
    );
    Mock::given(method("GET"))
        .and(path("/123cloud/requests"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "text": auth_url
        })))
        .expect(expected_calls)
        .mount(auth_mock)
        .await;

    if let Some(sign_in_calls) = sign_in_expected_calls {
        Mock::given(method("POST"))
            .and(path("/api/user/sign_in"))
            .and(body_json_string(
                serde_json::json!({
                    "passport": expected_username,
                    "password": "pw",
                    "remember": true
                })
                .to_string(),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "token": format!("jwt-{expected_username}") }
            })))
            .expect(sign_in_calls)
            .mount(open_api_mock)
            .await;
    }

    Mock::given(method("GET"))
        .and(path("/api/v1/oauth2/user/authorize"))
        .and(query_param("client_id", client_id))
        .respond_with(ResponseTemplate::new(302).insert_header(
            "Location",
            format!(
                "{}/callback?code=code-{client_id}&state=OpenList",
                auth_mock.uri()
            ),
        ))
        .expect(expected_calls)
        .mount(open_api_mock)
        .await;

    let fragment = general_purpose::STANDARD.encode(
        serde_json::json!({
            "access_token": access_token,
            "refresh_token": refresh_token
        })
        .to_string(),
    );
    Mock::given(method("GET"))
        .and(path("/callback"))
        .and(query_param("code", format!("code-{client_id}")))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("Location", format!("{}/#{}", auth_mock.uri(), fragment)),
        )
        .expect(expected_calls)
        .mount(auth_mock)
        .await;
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
        super::super::context::TestEndpointOverrides {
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
        super::super::context::TestEndpointOverrides {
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
        super::super::context::TestEndpointOverrides {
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
        super::super::context::TestEndpointOverrides {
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

struct MockTelegramServer {
    server: wiremock::MockServer,
    queue: std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<serde_json::Value>>>,
    next_id: std::sync::Arc<std::sync::atomic::AtomicI64>,
    get_me_count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    poll_count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    graceful_ack_count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    get_file_ids: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    downloaded_files: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    sent_messages: std::sync::Arc<std::sync::Mutex<Vec<(i64, String)>>>,
    sent_message_payloads: std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
    edited_messages: std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
    callback_answers: std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
    activity: std::sync::Arc<tokio::sync::Notify>,
}

impl MockTelegramServer {
    async fn start(token: &str, file_name: &str, file_id: &str) -> Self {
        use std::collections::VecDeque;
        use std::sync::{
            Arc, Mutex,
            atomic::{AtomicI64, AtomicUsize},
        };
        use tokio::sync::Notify;
        use wiremock::{
            Mock, MockServer, Request, Respond, ResponseTemplate,
            matchers::{method, path},
        };

        struct GetMeResponder {
            count: Arc<AtomicUsize>,
            activity: Arc<Notify>,
        }
        impl Respond for GetMeResponder {
            fn respond(&self, _request: &Request) -> ResponseTemplate {
                self.count.fetch_add(1, Ordering::SeqCst);
                self.activity.notify_waiters();
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "ok": true,
                    "result": {
                        "id": 777,
                        "is_bot": true,
                        "first_name": "Test Bot",
                        "username": "test_bot",
                        "can_join_groups": true,
                        "can_read_all_group_messages": false,
                        "supports_inline_queries": false,
                        "has_main_web_app": false
                    }
                }))
            }
        }

        struct QueuedUpdatesResponder {
            queue: Arc<Mutex<VecDeque<serde_json::Value>>>,
            poll_count: Arc<AtomicUsize>,
            graceful_ack_count: Arc<AtomicUsize>,
            activity: Arc<Notify>,
        }
        impl Respond for QueuedUpdatesResponder {
            fn respond(&self, request: &Request) -> ResponseTemplate {
                let is_graceful_ack = serde_json::from_slice::<serde_json::Value>(&request.body)
                    .ok()
                    .and_then(|v| v.get("timeout").and_then(|t| t.as_u64()))
                    == Some(0);
                if is_graceful_ack {
                    self.graceful_ack_count.fetch_add(1, Ordering::SeqCst);
                    self.activity.notify_waiters();
                    return ResponseTemplate::new(200).set_body_json(serde_json::json!({
                        "ok": true,
                        "result": []
                    }));
                }

                let updates: Vec<serde_json::Value> = {
                    let mut guard = self.queue.lock().unwrap();
                    guard.drain(..).collect()
                };
                self.poll_count.fetch_add(1, Ordering::SeqCst);
                self.activity.notify_waiters();
                let mut template = ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "ok": true,
                    "result": updates
                }));
                if updates.is_empty() {
                    template = template.set_delay(Duration::from_millis(25));
                }
                template
            }
        }

        struct GetFileResponder {
            expected_file_id: String,
            file_path: String,
            get_file_ids: Arc<Mutex<Vec<String>>>,
            activity: Arc<Notify>,
        }
        impl Respond for GetFileResponder {
            fn respond(&self, request: &Request) -> ResponseTemplate {
                let requested_id = serde_json::from_slice::<serde_json::Value>(&request.body)
                    .ok()
                    .and_then(|v| {
                        v.get("file_id")
                            .and_then(|id| id.as_str())
                            .map(str::to_owned)
                    })
                    .unwrap_or_default();
                self.get_file_ids.lock().unwrap().push(requested_id.clone());
                self.activity.notify_waiters();
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "ok": true,
                    "result": {
                        "file_id": if requested_id.is_empty() { self.expected_file_id.clone() } else { requested_id },
                        "file_unique_id": "uniq-doc",
                        "file_size": 31,
                        "file_path": self.file_path
                    }
                }))
            }
        }

        struct DownloadFileResponder {
            file_name: String,
            downloaded_files: Arc<Mutex<Vec<String>>>,
            activity: Arc<Notify>,
        }
        impl Respond for DownloadFileResponder {
            fn respond(&self, _request: &Request) -> ResponseTemplate {
                self.downloaded_files
                    .lock()
                    .unwrap()
                    .push(self.file_name.clone());
                self.activity.notify_waiters();
                ResponseTemplate::new(200).set_body_string(r#"{"commonPath":"/demo","files":[]}"#)
            }
        }

        struct SendMessageResponder {
            sent_messages: Arc<Mutex<Vec<(i64, String)>>>,
            sent_message_payloads: Arc<Mutex<Vec<serde_json::Value>>>,
            activity: Arc<Notify>,
        }
        impl Respond for SendMessageResponder {
            fn respond(&self, request: &Request) -> ResponseTemplate {
                let body: serde_json::Value =
                    serde_json::from_slice(&request.body).unwrap_or_default();
                let chat_id = body
                    .get("chat_id")
                    .and_then(|v| v.as_i64())
                    .unwrap_or_default();
                let text = body
                    .get("text")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_owned();
                self.sent_messages
                    .lock()
                    .unwrap()
                    .push((chat_id, text.clone()));
                self.sent_message_payloads.lock().unwrap().push(body);
                self.activity.notify_waiters();
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "ok": true,
                    "result": {
                        "message_id": 900,
                        "date": 1_700_000_000,
                        "chat": {
                            "id": chat_id,
                            "type": "private"
                        },
                        "text": text
                    }
                }))
            }
        }

        struct EditMessageResponder {
            edited_messages: Arc<Mutex<Vec<serde_json::Value>>>,
            activity: Arc<Notify>,
        }
        impl Respond for EditMessageResponder {
            fn respond(&self, request: &Request) -> ResponseTemplate {
                let body: serde_json::Value =
                    serde_json::from_slice(&request.body).unwrap_or_default();
                let chat_id = body
                    .get("chat_id")
                    .and_then(|v| v.as_i64())
                    .unwrap_or_default();
                let text = body
                    .get("text")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_owned();
                self.edited_messages.lock().unwrap().push(body);
                self.activity.notify_waiters();
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "ok": true,
                    "result": {
                        "message_id": 900,
                        "date": 1_700_000_000,
                        "chat": {
                            "id": chat_id,
                            "type": "private"
                        },
                        "text": text
                    }
                }))
            }
        }

        struct AnswerCallbackResponder {
            callback_answers: Arc<Mutex<Vec<serde_json::Value>>>,
            activity: Arc<Notify>,
        }
        impl Respond for AnswerCallbackResponder {
            fn respond(&self, request: &Request) -> ResponseTemplate {
                let body: serde_json::Value =
                    serde_json::from_slice(&request.body).unwrap_or_default();
                self.callback_answers.lock().unwrap().push(body);
                self.activity.notify_waiters();
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "ok": true,
                    "result": true
                }))
            }
        }

        let server = MockServer::start().await;
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let next_id = Arc::new(AtomicI64::new(1));
        let get_me_count = Arc::new(AtomicUsize::new(0));
        let poll_count = Arc::new(AtomicUsize::new(0));
        let graceful_ack_count = Arc::new(AtomicUsize::new(0));
        let get_file_ids = Arc::new(Mutex::new(Vec::new()));
        let downloaded_files = Arc::new(Mutex::new(Vec::new()));
        let sent_messages = Arc::new(Mutex::new(Vec::new()));
        let sent_message_payloads = Arc::new(Mutex::new(Vec::new()));
        let edited_messages = Arc::new(Mutex::new(Vec::new()));
        let callback_answers = Arc::new(Mutex::new(Vec::new()));
        let activity = Arc::new(Notify::new());

        Mock::given(method("POST"))
            .and(path(format!("/bot{token}/GetWebhookInfo")))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "ok": true,
                "result": {
                    "url": "",
                    "has_custom_certificate": false,
                    "pending_update_count": 0
                }
            })))
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path(format!("/bot{token}/GetMe")))
            .respond_with(GetMeResponder {
                count: get_me_count.clone(),
                activity: activity.clone(),
            })
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path(format!("/bot{token}/GetUpdates")))
            .respond_with(QueuedUpdatesResponder {
                queue: queue.clone(),
                poll_count: poll_count.clone(),
                graceful_ack_count: graceful_ack_count.clone(),
                activity: activity.clone(),
            })
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path(format!("/bot{token}/GetFile")))
            .respond_with(GetFileResponder {
                expected_file_id: file_id.to_owned(),
                file_path: file_name.to_owned(),
                get_file_ids: get_file_ids.clone(),
                activity: activity.clone(),
            })
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path(format!("/file/bot{token}/{file_name}")))
            .respond_with(DownloadFileResponder {
                file_name: file_name.to_owned(),
                downloaded_files: downloaded_files.clone(),
                activity: activity.clone(),
            })
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path(format!("/bot{token}/SendMessage")))
            .respond_with(SendMessageResponder {
                sent_messages: sent_messages.clone(),
                sent_message_payloads: sent_message_payloads.clone(),
                activity: activity.clone(),
            })
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path(format!("/bot{token}/EditMessageText")))
            .respond_with(EditMessageResponder {
                edited_messages: edited_messages.clone(),
                activity: activity.clone(),
            })
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path(format!("/bot{token}/AnswerCallbackQuery")))
            .respond_with(AnswerCallbackResponder {
                callback_answers: callback_answers.clone(),
                activity: activity.clone(),
            })
            .mount(&server)
            .await;

        Self {
            server,
            queue,
            next_id,
            get_me_count,
            poll_count,
            graceful_ack_count,
            get_file_ids,
            downloaded_files,
            sent_messages,
            sent_message_payloads,
            edited_messages,
            callback_answers,
            activity,
        }
    }

    fn uri(&self) -> String {
        self.server.uri()
    }

    fn enqueue_private_text(&self, user_id: i64, text: &str) {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        self.queue.lock().unwrap().push_back(serde_json::json!({
            "update_id": id,
            "message": {
                "message_id": id,
                "date": 1_700_000_000,
                "chat": { "id": user_id, "type": "private" },
                "from": {
                    "id": user_id,
                    "is_bot": false,
                    "first_name": "Operator"
                },
                "text": text
            }
        }));
    }

    fn enqueue_private_document(&self, user_id: i64, file_id: &str, file_name: &str) {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        self.queue.lock().unwrap().push_back(serde_json::json!({
            "update_id": id,
            "message": {
                "message_id": id,
                "date": 1_700_000_000,
                "chat": { "id": user_id, "type": "private" },
                "from": {
                    "id": user_id,
                    "is_bot": false,
                    "first_name": "Operator"
                },
                "document": {
                    "file_id": file_id,
                    "file_unique_id": format!("uniq-{file_id}"),
                    "file_name": file_name,
                    "file_size": 31
                }
            }
        }));
    }

    fn enqueue_callback_query(&self, user_id: i64, message_id: i64, data: &str) {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        self.queue.lock().unwrap().push_back(serde_json::json!({
            "update_id": id,
            "callback_query": {
                "id": format!("cb-{id}"),
                "from": {
                    "id": user_id,
                    "is_bot": false,
                    "first_name": "Operator"
                },
                "chat_instance": "ci-e2e",
                "message": {
                    "message_id": message_id,
                    "date": 1_700_000_000,
                    "chat": { "id": user_id, "type": "private" },
                    "text": "candidate list"
                },
                "data": data
            }
        }));
    }

    async fn wait_until(&self, desc: &str, mut cond: impl FnMut() -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let notified = self.activity.notified();
            if cond() {
                return;
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() && !cond() {
                panic!("timed out waiting for {desc}");
            }
        }
    }

    async fn request_count(&self) -> usize {
        self.server.received_requests().await.unwrap().len()
    }

    fn sent_snapshot(&self) -> Vec<(i64, String)> {
        self.sent_messages.lock().unwrap().clone()
    }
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
        super::super::context::TestEndpointOverrides::default(),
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

fn staged_document_files(data_dir: &TempServerDataDir) -> Vec<PathBuf> {
    let dir = data_dir.path().join("cache/telegram_documents");
    if !dir.exists() {
        return Vec::new();
    }
    fs::read_dir(dir)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect()
}

async fn mount_delayed_pan115_hold(
    server: &wiremock::MockServer,
    delay: Duration,
) -> (Arc<std::sync::atomic::AtomicBool>, Arc<tokio::sync::Notify>) {
    use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
    use tokio::sync::Notify;
    use wiremock::{
        Mock, Request, Respond, ResponseTemplate,
        matchers::{method, path, query_param},
    };

    struct HoldResponder {
        entered: Arc<AtomicBool>,
        notify: Arc<Notify>,
        delay: Duration,
    }
    impl Respond for HoldResponder {
        fn respond(&self, _request: &Request) -> ResponseTemplate {
            self.entered.store(true, AtomicOrdering::SeqCst);
            self.notify.notify_waiters();
            ResponseTemplate::new(200)
                .set_delay(self.delay)
                .set_body_json(serde_json::json!({
                    "state": true,
                    "error": "",
                    "errno": 0,
                    "data": { "count": 0, "list": [] }
                }))
        }
    }

    let entered = Arc::new(AtomicBool::new(false));
    let notify = Arc::new(Notify::new());
    Mock::given(method("GET"))
        .and(path("/webapi/share/snap"))
        .and(query_param("share_code", "hold"))
        .respond_with(HoldResponder {
            entered: entered.clone(),
            notify: notify.clone(),
            delay,
        })
        .expect(1)
        .mount(server)
        .await;
    (entered, notify)
}

async fn wait_for_atomic_flag(
    desc: &str,
    flag: &std::sync::atomic::AtomicBool,
    notify: &tokio::sync::Notify,
) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let notified = notify.notified();
        if flag.load(Ordering::SeqCst) {
            return;
        }
        if tokio::time::timeout_at(deadline, notified).await.is_err()
            && !flag.load(Ordering::SeqCst)
        {
            panic!("timed out waiting for {desc}");
        }
    }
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
        super::super::context::TestEndpointOverrides {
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
        super::super::context::TestEndpointOverrides {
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
        super::super::context::TestEndpointOverrides {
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
async fn pan123_drive_auth_end_to_end_lifecycle_test_reauthorize_cache_clear_and_reload() {
    use wiremock::{
        Mock, MockServer, Request, Respond, ResponseTemplate,
        matchers::{header, method, path, query_param_is_missing},
    };

    let data_dir = TempServerDataDir::new();
    let auth_mock = MockServer::start().await;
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
    username: ""
    password: ""
    auth_server_base_url: "{}"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
"#,
        auth_mock.uri(),
        data_dir.path().join("local").display()
    ));

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        super::super::context::TestEndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;

    // 1. Unconfigured initial state
    let init_status: serde_json::Value = client
        .get(format!("{console_base}/api/drives/pan123-main/auth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(init_status["credentials_configured"], false);
    assert_eq!(init_status["status"], "unconfigured");
    assert_eq!(init_status["has_refresh_token"], false);
    assert!(init_status["expires_at"].is_null());
    assert!(init_status["last_check"].is_null());

    // Reauthorize fails honestly with 400 when unconfigured
    let unconf_resp = client
        .post(format!(
            "{console_base}/api/drives/pan123-main/auth/reauthorize"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(unconf_resp.status(), reqwest::StatusCode::BAD_REQUEST);
    let unconf_json: serde_json::Value = unconf_resp.json().await.unwrap();
    assert_eq!(unconf_json["drive_auth"]["status"], "unconfigured");
    assert_eq!(unconf_json["drive_auth"]["last_check"]["ok"], false);
    assert_eq!(
        unconf_json["drive_auth"]["last_check"]["action"],
        "reauthorize"
    );

    // 2. Save credentials -> reloads credentials WITHOUT triggering OAuth login,
    //    and clears previous last_check feedback via DriveAuthReloadHandler.
    mount_pan123_oauth_flow(
        &auth_mock,
        &open_api,
        Pan123OauthMock {
            client_id: "cid-1",
            expected_username: "alice",
            access_token: "e2e-token-1",
            refresh_token: "e2e-rt-1",
            expected_calls: 1,
            sign_in_expected_calls: Some(1),
        },
    )
    .await;

    let save_resp = client
        .put(format!("{console_base}/api/drives/pan123-main"))
        .json(&serde_json::json!({
            "name": "主 123 网盘",
            "provider": "pan123",
            "enabled": true,
            "priority": 100,
            "remote_path": "/Media",
            "username": "alice",
            "password": { "action": "set", "value": "pw" },
            "auth_server_base_url": auth_mock.uri()
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(save_resp.status(), reqwest::StatusCode::OK);
    assert!(
        auth_mock.received_requests().await.unwrap().is_empty(),
        "saving credentials must NOT automatically trigger external login"
    );

    let after_save: serde_json::Value = client
        .get(format!("{console_base}/api/drives/pan123-main/auth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(after_save["credentials_configured"], true);
    assert_eq!(after_save["status"], "unauthorized");
    assert!(after_save["last_check"].is_null());

    // 3. First test_connection issues token-1, lists root, caches token, warms dir cache via /api/media-dirs
    let root_calls = Arc::new(AtomicUsize::new(0));
    struct E2eListResponder {
        root_calls: Arc<AtomicUsize>,
    }
    impl Respond for E2eListResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let parent = request
                .url
                .query_pairs()
                .find(|(k, _)| k == "parentFileId")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let list = if parent == "0" {
                self.root_calls.fetch_add(1, Ordering::SeqCst);
                vec![serde_json::json!({
                    "fileId": 100,
                    "filename": "Media",
                    "type": 1,
                    "size": 0,
                    "etag": "e-root",
                    "parentFileId": 0,
                    "trashed": 0
                })]
            } else if parent == "100" {
                vec![serde_json::json!({
                    "fileId": 101,
                    "filename": "Movie (2025) {tmdb-1}",
                    "type": 1,
                    "size": 0,
                    "etag": "e-child",
                    "parentFileId": 100,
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
        .and(header("Authorization", "Bearer e2e-token-1"))
        .respond_with(E2eListResponder {
            root_calls: root_calls.clone(),
        })
        .mount(&open_api)
        .await;

    let test1_resp = client
        .post(format!("{console_base}/api/drives/pan123-main/auth/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(test1_resp.status(), reqwest::StatusCode::OK);
    let test1_body = test1_resp.text().await.unwrap();
    assert!(!test1_body.contains("e2e-token-1"));
    assert!(!test1_body.contains("e2e-rt-1"));
    let test1_json: serde_json::Value = serde_json::from_str(&test1_body).unwrap();
    assert_eq!(test1_json["status"], "authorized");
    assert_eq!(test1_json["has_refresh_token"], true);
    assert!(test1_json["expires_at"].is_string());
    assert_eq!(test1_json["last_check"]["action"], "test");
    assert_eq!(test1_json["last_check"]["ok"], true);
    assert_eq!(test1_json["last_check"]["root_entry_count"], 1);
    assert!(
        fs::read_to_string(&token_file)
            .unwrap()
            .contains("e2e-token-1")
    );

    // Second test reuses cached token without hitting OAuth again (expected_calls=1 still holds!)
    let test2_resp = client
        .post(format!("{console_base}/api/drives/pan123-main/auth/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(test2_resp.status(), reqwest::StatusCode::OK);
    assert_eq!(root_calls.load(Ordering::SeqCst), 2);

    // Warm dir cache via library sync -> queries /Media (parent=100)
    run_library_sync_to_completion(&client, &console_base).await;
    assert_eq!(root_calls.load(Ordering::SeqCst), 3);

    auth_mock.verify().await;
    auth_mock.reset().await;
    open_api.reset().await;

    // 4. Clear token cache -> deletes disk token file & clears dir cache, preserves credentials in config.yaml
    let clear_resp = client
        .post(format!(
            "{console_base}/api/drives/pan123-main/auth/cache/clear"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(clear_resp.status(), reqwest::StatusCode::OK);
    let clear_json: serde_json::Value = clear_resp.json().await.unwrap();
    assert_eq!(clear_json["credentials_configured"], true);
    assert_eq!(clear_json["status"], "unauthorized");
    assert_eq!(clear_json["has_refresh_token"], false);
    assert!(clear_json["expires_at"].is_null());
    assert!(clear_json["last_check"].is_null());
    assert!(
        !token_file.exists(),
        "cache/drives/pan123-main/open_api_token.json must be deleted"
    );
    let config_yaml = fs::read_to_string(data_dir.path().join("config/config.yaml")).unwrap();
    assert!(config_yaml.contains("alice"));
    assert!(config_yaml.contains("password: pw"));

    // 5. Force reauthorize issues fresh token-2 and resets dir cache verification
    mount_pan123_oauth_flow(
        &auth_mock,
        &open_api,
        Pan123OauthMock {
            client_id: "cid-2",
            expected_username: "alice",
            access_token: "e2e-token-2",
            refresh_token: "e2e-rt-2",
            expected_calls: 1,
            sign_in_expected_calls: Some(1),
        },
    )
    .await;
    let root_calls_after_clear = Arc::new(AtomicUsize::new(0));
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .and(header("Authorization", "Bearer e2e-token-2"))
        .respond_with(E2eListResponder {
            root_calls: root_calls_after_clear.clone(),
        })
        .mount(&open_api)
        .await;

    let reauth_resp = client
        .post(format!(
            "{console_base}/api/drives/pan123-main/auth/reauthorize"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(reauth_resp.status(), reqwest::StatusCode::OK);
    let reauth_json: serde_json::Value = reauth_resp.json().await.unwrap();
    assert_eq!(reauth_json["status"], "authorized");
    assert_eq!(reauth_json["last_check"]["action"], "reauthorize");
    assert_eq!(reauth_json["last_check"]["ok"], true);
    assert!(
        fs::read_to_string(&token_file)
            .unwrap()
            .contains("e2e-token-2")
    );
    assert_eq!(root_calls_after_clear.load(Ordering::SeqCst), 1);

    // Confirm PanLibraryGateway dir cache was cleared too: library sync re-queries root (parent 0 -> count becomes 2)
    run_library_sync_to_completion(&client, &console_base).await;
    assert_eq!(
        root_calls_after_clear.load(Ordering::SeqCst),
        2,
        "dir cache must have been cleared by clear_cache/reauthorize"
    );

    auth_mock.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn pan123_drive_auth_expired_refresh_and_secret_redacted_failures() {
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{header, method, path, query_param},
    };

    let data_dir = TempServerDataDir::new();
    let auth_mock = MockServer::start().await;
    let open_api = MockServer::start().await;

    let console_port = free_port();
    let media_port = free_port();
    let token_file = data_dir
        .path()
        .join("cache/drives/pan123-main/open_api_token.json");
    fs::create_dir_all(token_file.parent().unwrap()).unwrap();
    fs::write(
        &token_file,
        serde_json::json!({
            "token": "seed-expired-token",
            "refresh_token": "seed-rt-secret-777",
            "expire": "2020-01-01T00:00:00Z"
        })
        .to_string(),
    )
    .unwrap();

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
    username: "bob"
    password: "bob-password-secret-888"
    auth_server_base_url: "{}"
media:
  server:
    host: "127.0.0.1"
    port: {media_port}
"#,
        auth_mock.uri()
    ));

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        super::super::context::TestEndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;

    // 1. Expired disk token surfaced accurately
    let expired_status: serde_json::Value = client
        .get(format!("{console_base}/api/drives/pan123-main/auth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(expired_status["credentials_configured"], true);
    assert_eq!(expired_status["status"], "expired");
    assert_eq!(expired_status["has_refresh_token"], true);
    assert_eq!(expired_status["expires_at"], "2020-01-01T00:00:00Z");

    // 2. Test connection renews via /123cloud/renewapi and calls OpenAPI root list
    Mock::given(method("GET"))
        .and(path("/123cloud/renewapi"))
        .and(query_param("refresh_ui", "seed-rt-secret-777"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "access_token": "renewed-token-secret-999",
            "refresh_token": "renewed-rt-secret-999",
            "expires_in": 3600
        })))
        .expect(1)
        .mount(&auth_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(header("Authorization", "Bearer renewed-token-secret-999"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "lastFileId": -1, "fileList": [] }
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    let renew_resp = client
        .post(format!("{console_base}/api/drives/pan123-main/auth/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(renew_resp.status(), reqwest::StatusCode::OK);
    let renew_body = renew_resp.text().await.unwrap();
    assert!(!renew_body.contains("renewed-token-secret-999"));
    assert!(!renew_body.contains("renewed-rt-secret-999"));
    let renew_json: serde_json::Value = serde_json::from_str(&renew_body).unwrap();
    assert_eq!(renew_json["status"], "authorized");
    assert_eq!(renew_json["last_check"]["ok"], true);
    auth_mock.verify().await;
    open_api.verify().await;

    // 3. Reauthorize failure when web login fails (echoing password upstream must STILL be redacted!)
    auth_mock.reset().await;
    open_api.reset().await;
    let auth_url = format!(
        "{}/auth?client_id=cid&redirect_uri={}/callback&scope=user:base&state=OpenList",
        auth_mock.uri(),
        auth_mock.uri()
    );
    Mock::given(method("GET"))
        .and(path("/123cloud/requests"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "text": auth_url
        })))
        .mount(&auth_mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/user/sign_in"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 500,
            "message": "invalid password bob-password-secret-888 for bob"
        })))
        .mount(&open_api)
        .await;

    let fail_resp = client
        .post(format!(
            "{console_base}/api/drives/pan123-main/auth/reauthorize"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(fail_resp.status(), reqwest::StatusCode::BAD_GATEWAY);
    let fail_body = fail_resp.text().await.unwrap();
    assert!(
        !fail_body.contains("bob-password-secret-888"),
        "password must never appear in HTTP error body: {fail_body}"
    );
    assert!(!fail_body.contains("renewed-token-secret-999"));
    assert!(!fail_body.contains("renewed-rt-secret-999"));
    let fail_json: serde_json::Value = serde_json::from_str(&fail_body).unwrap();
    assert_eq!(fail_json["drive_auth"]["last_check"]["ok"], false);
    assert_eq!(
        fail_json["drive_auth"]["last_check"]["action"],
        "reauthorize"
    );
    assert!(
        fail_json["drive_auth"]["last_check"]["error"]
            .as_str()
            .unwrap()
            .contains("[REDACTED]"),
        "sanitized error should retain context with redaction: {fail_body}"
    );

    let persisted_err_status: serde_json::Value = client
        .get(format!("{console_base}/api/drives/pan123-main/auth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(persisted_err_status["last_check"]["ok"], false);
    assert_eq!(persisted_err_status["last_check"]["action"], "reauthorize");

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
        super::super::context::TestEndpointOverrides {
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
async fn multi_drive_pan123_token_caches_and_auth_endpoints_are_isolated() {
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
    let token_a = data_dir
        .path()
        .join("cache/drives/pan123-a/open_api_token.json");
    let token_b = data_dir
        .path()
        .join("cache/drives/pan123-b/open_api_token.json");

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
  - id: "pan123-a"
    name: "Pan123 Account A"
    provider: pan123
    enabled: true
    priority: 10
    remote_path: "/lib-a"
    username: "alice"
    password: "pw"
    auth_server_base_url: "{}"
  - id: "pan123-b"
    name: "Pan123 Account B"
    provider: pan123
    enabled: true
    priority: 20
    remote_path: "/lib-b"
    username: "bob"
    password: "pw"
    auth_server_base_url: "{}"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
"#,
        auth_a.uri(),
        auth_b.uri(),
        data_dir.path().join("local").display()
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

    struct TokenScopedRootResponder {
        name: &'static str,
    }
    impl Respond for TokenScopedRootResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let parent = request
                .url
                .query_pairs()
                .find(|(k, _)| k == "parentFileId")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let list = if parent == "0" {
                vec![serde_json::json!({
                    "fileId": 100,
                    "filename": self.name,
                    "type": 1,
                    "size": 0,
                    "etag": format!("root-{}", self.name),
                    "parentFileId": 0,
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
        .and(header("Authorization", "Bearer token-a"))
        .respond_with(TokenScopedRootResponder { name: "folder-a" })
        .mount(&open_api)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .and(header("Authorization", "Bearer token-b"))
        .respond_with(TokenScopedRootResponder { name: "folder-b" })
        .mount(&open_api)
        .await;

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        super::super::context::TestEndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;

    // 1. Both drives initially unauthorized with no token files
    let status_a0: serde_json::Value = client
        .get(format!("{console_base}/api/drives/pan123-a/auth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let status_b0: serde_json::Value = client
        .get(format!("{console_base}/api/drives/pan123-b/auth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status_a0["status"], "unauthorized");
    assert_eq!(status_b0["status"], "unauthorized");
    assert!(!token_a.exists());
    assert!(!token_b.exists());

    // 2. Authorize pan123-a -> only token_a is created; pan123-b stays unauthorized
    let test_a = client
        .post(format!("{console_base}/api/drives/pan123-a/auth/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(test_a.status(), reqwest::StatusCode::OK);
    let test_a_json: serde_json::Value = test_a.json().await.unwrap();
    assert_eq!(test_a_json["status"], "authorized");
    assert!(token_a.exists());
    assert!(fs::read_to_string(&token_a).unwrap().contains("token-a"));
    assert!(!token_b.exists());

    let status_b1: serde_json::Value = client
        .get(format!("{console_base}/api/drives/pan123-b/auth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status_b1["status"], "unauthorized");

    // 3. Authorize pan123-b -> token_b is created separately without overwriting token_a
    let test_b = client
        .post(format!("{console_base}/api/drives/pan123-b/auth/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(test_b.status(), reqwest::StatusCode::OK);
    let test_b_json: serde_json::Value = test_b.json().await.unwrap();
    assert_eq!(test_b_json["status"], "authorized");
    assert!(fs::read_to_string(&token_a).unwrap().contains("token-a"));
    assert!(fs::read_to_string(&token_b).unwrap().contains("token-b"));

    // 4. Changing pan123-a username invalidates ONLY pan123-a; pan123-b keeps token & auth state
    let update_a = client
        .put(format!("{console_base}/api/drives/pan123-a"))
        .json(&serde_json::json!({
            "name": "Pan123 Account A2",
            "provider": "pan123",
            "enabled": true,
            "priority": 10,
            "remote_path": "/lib-a",
            "username": "alice-v2",
            "password": { "action": "keep" },
            "auth_server_base_url": auth_a.uri()
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(update_a.status(), reqwest::StatusCode::OK);
    assert!(!token_a.exists(), "pan123-a token cache should be removed");
    assert!(
        fs::read_to_string(&token_b).unwrap().contains("token-b"),
        "pan123-b token cache must remain intact"
    );

    let status_a2: serde_json::Value = client
        .get(format!("{console_base}/api/drives/pan123-a/auth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let status_b2: serde_json::Value = client
        .get(format!("{console_base}/api/drives/pan123-b/auth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status_a2["status"], "unauthorized");
    assert_eq!(status_b2["status"], "authorized");

    // 5. CRUD + reorder + provider auth capability mapping (Pan115 -> 200, Quark -> 400, missing -> 404)
    let create_115 = client
        .post(format!("{console_base}/api/drives"))
        .json(&serde_json::json!({
            "id": "pan115-extra",
            "name": "115 Extra",
            "provider": "pan115",
            "enabled": true,
            "priority": 30,
            "remote_path": "/115-lib",
            "client_id": "cid-115",
            "refresh_token": { "action": "set", "value": "rt-115" }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_115.status(), reqwest::StatusCode::CREATED);

    let create_quark = client
        .post(format!("{console_base}/api/drives"))
        .json(&serde_json::json!({
            "id": "quark-extra",
            "name": "Quark Extra",
            "provider": "quark",
            "enabled": true,
            "priority": 25,
            "remote_path": "/quark-lib",
            "cookie": { "action": "set", "value": "qk=cookie" }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_quark.status(), reqwest::StatusCode::CREATED);

    let reorder = client
        .put(format!("{console_base}/api/drives/reorder"))
        .json(&serde_json::json!({
            "drive_ids": ["pan123-b", "pan115-extra", "quark-extra", "pan123-a"]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(reorder.status(), reqwest::StatusCode::OK);
    let reorder_json: serde_json::Value = reorder.json().await.unwrap();
    let ordered_ids: Vec<&str> = reorder_json["sections"]["drives"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ordered_ids,
        vec!["pan123-b", "pan115-extra", "quark-extra", "pan123-a"]
    );

    let pan115_status = client
        .get(format!("{console_base}/api/drives/pan115-extra/auth"))
        .send()
        .await
        .unwrap();
    assert_eq!(pan115_status.status(), reqwest::StatusCode::OK);

    let quark_auth = client
        .post(format!("{console_base}/api/drives/quark-extra/auth/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(quark_auth.status(), reqwest::StatusCode::BAD_REQUEST);

    let missing_auth = client
        .get(format!("{console_base}/api/drives/does-not-exist/auth"))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_auth.status(), reqwest::StatusCode::NOT_FOUND);

    // 6. Deleting pan123-b detaches/removes its token cache and yields 404 on auth
    let delete_b = client
        .delete(format!("{console_base}/api/drives/pan123-b"))
        .send()
        .await
        .unwrap();
    assert_eq!(delete_b.status(), reqwest::StatusCode::OK);
    assert!(!token_b.exists());

    let after_delete_b = client
        .get(format!("{console_base}/api/drives/pan123-b/auth"))
        .send()
        .await
        .unwrap();
    assert_eq!(after_delete_b.status(), reqwest::StatusCode::NOT_FOUND);

    auth_a.verify().await;
    auth_b.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}

async fn run_library_sync_to_completion(client: &reqwest::Client, console_base: &str) {
    let start_resp = client
        .post(format!("{console_base}/api/library/sync"))
        .send()
        .await
        .unwrap();
    assert!(
        start_resp.status() == reqwest::StatusCode::ACCEPTED
            || start_resp.status() == reqwest::StatusCode::OK,
        "unexpected POST /api/library/sync status: {}",
        start_resp.status()
    );

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let status_json: serde_json::Value = client
            .get(format!("{console_base}/api/library/sync"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        match status_json["status"].as_str() {
            Some("succeeded") => return,
            Some("failed") => panic!("library sync failed unexpectedly: {status_json}"),
            _ => {}
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for /api/library/sync completion: {status_json}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn full_server_http_delete_uses_media_db_trashes_multi_drive_and_notifies_emby() {
    use std::sync::{Arc, Mutex};
    use wiremock::{
        Mock, MockServer, Request, Respond, ResponseTemplate,
        matchers::{body_json, header, method, path, query_param_is_missing},
    };

    use crate::{
        application::ports::{
            CommitLibraryFileInput, DriveDirInput, DriveFileUpsert, LibraryFileMetadataInput,
            MediaItemUpsert, MediaLibraryRepository,
        },
        infrastructure::repo::media_library::SeaOrmMediaLibraryRepository,
    };
    use bigbrother_domain::{library::LibraryFileRole, media::MediaType, share::FileHash};

    let data_dir = TempServerDataDir::new();
    let local_dir = data_dir.path().join("local");
    fs::create_dir_all(&local_dir).unwrap();
    let auth_a = MockServer::start().await;
    let auth_b = MockServer::start().await;
    let open_api = MockServer::start().await;
    let emby_mock = MockServer::start().await;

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
  emby:
    server_url: "{}"
    api_key: "emby-key"
    notify:
      enable: true
      path_mapping:
        local_prefix: "{}"
        emby_prefix: "/emby-media"
"#,
        auth_a.uri(),
        auth_b.uri(),
        local_dir.display(),
        emby_mock.uri(),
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
    let list_calls_during_browse = Arc::new(AtomicUsize::new(0));

    struct TrashRecorder {
        log: Arc<Mutex<Vec<Vec<i64>>>>,
    }
    impl Respond for TrashRecorder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap_or_default();
            let ids = body["fileIDs"]
                .as_array()
                .map(|arr| arr.iter().filter_map(|v| v.as_i64()).collect())
                .unwrap_or_default();
            self.log.lock().unwrap().push(ids);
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
        .respond_with(TrashRecorder {
            log: trashed_a.clone(),
        })
        .mount(&open_api)
        .await;

    Mock::given(method("POST"))
        .and(path("/api/v1/file/trash"))
        .and(header("Authorization", "Bearer token-b"))
        .respond_with(TrashRecorder {
            log: trashed_b.clone(),
        })
        .mount(&open_api)
        .await;

    struct ListCounter(Arc<AtomicUsize>);
    impl Respond for ListCounter {
        fn respond(&self, _request: &Request) -> ResponseTemplate {
            self.0.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "lastFileId": -1, "fileList": [] }
            }))
        }
    }

    // Never permit remote search (`searchData`), and record any non-search list calls.
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .respond_with(ListCounter(list_calls_during_browse.clone()))
        .mount(&open_api)
        .await;

    Mock::given(method("POST"))
        .and(path("/emby/Library/Media/Updated"))
        .and(header("X-Emby-Token", "emby-key"))
        .and(body_json(serde_json::json!({
            "Updates": [{
                "Path": "/emby-media/电影/欧美/Inception (2010) {tmdb-27205}",
                "UpdateType": "Deleted"
            }]
        })))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&emby_mock)
        .await;

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        super::super::context::TestEndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;

    // Seed Media Library SQLite DB and local .strm/subtitle files after server migrations ran.
    let db = super::super::connect_db(data_dir.path().join("db").to_str().unwrap())
        .await
        .unwrap();
    let repo = SeaOrmMediaLibraryRepository::new(db.clone());
    let movie_vid = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: MediaItemUpsert {
                media_type: MediaType::Movie,
                tmdb_id: 27205,
                title: "Inception".to_owned(),
                original_title: Some("Inception".to_owned()),
                year: Some("2010".to_owned()),
                category: Some("电影".to_owned()),
                subcategory: Some("欧美".to_owned()),
                library_dir_rel_path: "电影/欧美/Inception (2010) {tmdb-27205}".to_owned(),
            },
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: "pan123-a".to_owned(),
                remote_file_id: "101".to_owned(),
                parent_remote_file_id: Some("100".to_owned()),
                file_name: "Inception (2010) {tmdb-27205}.mkv".to_owned(),
                remote_path:
                    "/MediaA/电影/欧美/Inception (2010) {tmdb-27205}/Inception (2010) {tmdb-27205}.mkv"
                        .to_owned(),
                is_dir: false,
                size: 1024,
                hash: Some(FileHash::from_type_and_value("md5", "aa").unwrap()),
                provider_meta_json: None,
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path:
                    "电影/欧美/Inception (2010) {tmdb-27205}/Inception (2010) {tmdb-27205}.mkv"
                        .to_owned(),
                file_name: "Inception (2010) {tmdb-27205}.mkv".to_owned(),
                extension: "mkv".to_owned(),
                resolution: Some("1080p".to_owned()),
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
            media_type: MediaType::Movie,
            tmdb_id: 27205,
            title: "Inception".to_owned(),
            original_title: Some("Inception".to_owned()),
            year: Some("2010".to_owned()),
            category: Some("电影".to_owned()),
            subcategory: Some("欧美".to_owned()),
            library_dir_rel_path: "电影/欧美/Inception (2010) {tmdb-27205}".to_owned(),
        },
        episode: None,
        drive_file: DriveFileUpsert {
            drive_id: "pan123-b".to_owned(),
            remote_file_id: "202".to_owned(),
            parent_remote_file_id: Some("200".to_owned()),
            file_name: "Inception (2010) {tmdb-27205}.zh.ass".to_owned(),
            remote_path:
                "/MediaB/电影/欧美/Inception (2010) {tmdb-27205}/Inception (2010) {tmdb-27205}.zh.ass"
                    .to_owned(),
            is_dir: false,
            size: 128,
            hash: Some(FileHash::from_type_and_value("md5", "bb").unwrap()),
            provider_meta_json: None,
        },
        library_file: LibraryFileMetadataInput {
            file_role: LibraryFileRole::Subtitle,
            subtitle_lang: Some("zh".to_owned()),
            logical_rel_path:
                "电影/欧美/Inception (2010) {tmdb-27205}/Inception (2010) {tmdb-27205}.zh.ass"
                    .to_owned(),
            file_name: "Inception (2010) {tmdb-27205}.zh.ass".to_owned(),
            extension: "ass".to_owned(),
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
    repo.upsert_drive_dirs(
        "pan123-a",
        &[DriveDirInput {
            remote_file_id: "100".to_owned(),
            parent_remote_file_id: Some("10".to_owned()),
            file_name: "Inception (2010) {tmdb-27205}".to_owned(),
            remote_path: "/MediaA/电影/欧美/Inception (2010) {tmdb-27205}".to_owned(),
        }],
    )
    .await
    .unwrap();

    let media_local_dir = local_dir.join("电影/欧美/Inception (2010) {tmdb-27205}");
    fs::create_dir_all(&media_local_dir).unwrap();
    let local_strm = media_local_dir.join("Inception (2010) {tmdb-27205}.strm");
    let local_sub = media_local_dir.join("Inception (2010) {tmdb-27205}.zh.ass");
    fs::write(&local_strm, "http://127.0.0.1/strm/101").unwrap();
    fs::write(&local_sub, "[Script Info]").unwrap();

    // 1. Browse & Search read purely from SQLite DB with drive badges (zero Pan123 requests)
    let browse_root: serde_json::Value = client
        .get(format!("{console_base}/api/media-dirs"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(browse_root["items"][0]["dir_id"], "电影");
    assert_eq!(browse_root["items"][0]["deletable"], false);
    assert_eq!(
        browse_root["items"][0]["drive_ids"],
        serde_json::json!(["pan123-a", "pan123-b"])
    );

    let search_resp: serde_json::Value = client
        .get(format!("{console_base}/api/media-dirs?q=Inception"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let item = &search_resp["items"][0];
    let media_item_id = movie_vid.record.media_item.id;
    assert_eq!(item["dir_id"], media_item_id.to_string());
    assert_eq!(item["media_item_id"], media_item_id);
    assert_eq!(item["media_type"], "movie");
    assert_eq!(item["tmdb_id"], 27205);
    assert_eq!(item["library_file_count"], 2);
    assert_eq!(
        item["drive_ids"],
        serde_json::json!(["pan123-a", "pan123-b"])
    );
    assert_eq!(item["drives"][0]["drive_name"], "主盘 A");
    assert_eq!(item["drives"][1]["drive_name"], "副盘 B");
    assert_eq!(list_calls_during_browse.load(Ordering::SeqCst), 0);

    // 2. Delete executes multi-drive remote trash, DB deletion, local cleanup, and Emby notification
    let del_resp = client
        .post(format!("{console_base}/api/media-dirs/delete"))
        .json(&serde_json::json!({
            "items": [{
                "dir_id": media_item_id.to_string(),
                "relative_path": "电影/欧美/Inception (2010) {tmdb-27205}"
            }]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(del_resp.status(), reqwest::StatusCode::NO_CONTENT);

    assert_eq!(
        trashed_a.lock().unwrap().as_slice(),
        &[vec![101], vec![100]]
    );
    assert_eq!(trashed_b.lock().unwrap().as_slice(), &[vec![202]]);
    assert!(!local_strm.exists());
    assert!(!local_sub.exists());
    assert!(!media_local_dir.exists());
    assert!(repo.list_media_items().await.unwrap().is_empty());

    let after_del: serde_json::Value = client
        .get(format!("{console_base}/api/media-dirs"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(after_del["items"].as_array().unwrap().len(), 0);

    auth_a.verify().await;
    auth_b.verify().await;
    emby_mock.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn full_server_telegram_delete_command_and_callback_flow() {
    use std::sync::{Arc, Mutex};
    use wiremock::{
        Mock, MockServer, Request, Respond, ResponseTemplate,
        matchers::{header, method, path},
    };

    use crate::{
        application::ports::{
            CommitLibraryFileInput, DriveFileUpsert, EpisodeSlotInput, LibraryFileMetadataInput,
            MediaItemUpsert, MediaLibraryRepository,
        },
        infrastructure::repo::media_library::SeaOrmMediaLibraryRepository,
    };
    use bigbrother_domain::{library::LibraryFileRole, media::MediaType, share::FileHash};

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
        super::super::context::TestEndpointOverrides {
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
    let db = super::super::connect_db(data_dir.path().join("db").to_str().unwrap())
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

async fn wait_for_tcp_ready(addr: &str) {
    for _ in 0..80 {
        if tokio::net::TcpStream::connect(addr).await.is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("server listener failed to become ready on {addr}");
}

async fn seed_pan123_library_file(
    db_dir: &Path,
    drive_id: &str,
    remote_file_id: &str,
    title: &str,
    tmdb_id: u32,
) -> i64 {
    use crate::{
        application::ports::{
            CommitLibraryFileInput, DriveFileUpsert, LibraryFileMetadataInput, MediaItemUpsert,
            MediaLibraryRepo,
        },
        infrastructure::repo::media_library::SeaOrmMediaLibraryRepository,
    };
    use bigbrother_domain::{library::LibraryFileRole, media::MediaType};

    let db_dir_str = db_dir.to_str().unwrap().to_owned();
    let db = super::super::connect_db(&db_dir_str).await.unwrap();
    let repo: MediaLibraryRepo = Arc::new(SeaOrmMediaLibraryRepository::new(db));
    let committed = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: MediaItemUpsert {
                media_type: MediaType::Movie,
                tmdb_id,
                title: title.to_owned(),
                original_title: None,
                year: Some("2024".to_owned()),
                category: Some("Movies".to_owned()),
                subcategory: None,
                library_dir_rel_path: format!("Movies/{title}"),
            },
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: drive_id.to_owned(),
                remote_file_id: remote_file_id.to_owned(),
                parent_remote_file_id: Some("0".to_owned()),
                file_name: format!("{title}.mkv"),
                remote_path: format!("/lib/{title}.mkv"),
                is_dir: false,
                size: 1_048_576,
                hash: None,
                provider_meta_json: None,
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path: format!("Movies/{title}/{title}.mkv"),
                file_name: format!("{title}.mkv"),
                extension: ".mkv".to_owned(),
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
    committed.record.library_file.id
}

#[tokio::test]
async fn e2e_media_server_db_first_playback_routes_to_bound_drive_and_returns_404_when_missing() {
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{header, method, path, query_param},
    };

    let data_dir = TempServerDataDir::new();
    seed_valid_pan123_token(&data_dir, "pan123-a", "token-a");
    seed_valid_pan123_token(&data_dir, "pan123-b", "token-b");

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
    enabled: false
    bot_token: ""
    user_id: 0
drives:
  - id: "pan123-a"
    name: "Pan123 A"
    provider: pan123
    enabled: true
    priority: 20
    remote_path: "/lib-a"
    username: "alice"
    password: "pw"
  - id: "pan123-b"
    name: "Pan123 B"
    provider: pan123
    enabled: true
    priority: 10
    remote_path: "/lib-b"
    username: "bob"
    password: "pw"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
    strm_path_prefix: "/strm"
"#,
        data_dir.path().join("local").display()
    ));

    let media_file_id = seed_pan123_library_file(
        &data_dir.path().join("db"),
        "pan123-b",
        "777",
        "Dune",
        438631,
    )
    .await;

    Mock::given(method("GET"))
        .and(path("/api/v1/file/download_info"))
        .and(query_param("fileId", "777"))
        .and(header("Authorization", "Bearer token-b"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "downloadUrl": "https://cdn.b.example/777.mkv" }
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    let (_client, _console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        super::super::context::TestEndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;
    wait_for_tcp_ready(&format!("127.0.0.1:{media_port}")).await;

    let no_redirect = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    let hit = no_redirect
        .get(format!(
            "http://127.0.0.1:{media_port}/strm/Movies/Dune/Dune.mkv?media_file_id={media_file_id}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(hit.status(), reqwest::StatusCode::FOUND);
    assert_eq!(
        hit.headers().get("location").unwrap().to_str().unwrap(),
        "https://cdn.b.example/777.mkv"
    );

    let missing = no_redirect
        .get(format!(
            "http://127.0.0.1:{media_port}/strm/Movies/Missing/Missing.mkv?media_file_id=999999"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), reqwest::StatusCode::NOT_FOUND);

    let invalid = no_redirect
        .get(format!(
            "http://127.0.0.1:{media_port}/strm/Movies/Invalid.mkv?media_file_id=0"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(invalid.status(), reqwest::StatusCode::BAD_REQUEST);

    open_api.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn e2e_media_server_legacy_file_id_grace_fallback_then_404_when_inventory_populated() {
    use crate::{
        application::ports::{DriveFileUpsert, MediaLibraryRepo},
        infrastructure::repo::media_library::SeaOrmMediaLibraryRepository,
    };
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{header, method, path, query_param},
    };

    let data_dir = TempServerDataDir::new();
    seed_valid_pan123_token(&data_dir, "pan123-a", "token-a");
    seed_valid_pan123_token(&data_dir, "pan123-b", "token-b");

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
    enabled: false
    bot_token: ""
    user_id: 0
drives:
  - id: "pan123-a"
    name: "Pan123 A"
    provider: pan123
    enabled: true
    priority: 20
    remote_path: "/lib-a"
    username: "alice"
    password: "pw"
  - id: "pan123-b"
    name: "Pan123 B"
    provider: pan123
    enabled: true
    priority: 10
    remote_path: "/lib-b"
    username: "bob"
    password: "pw"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
    strm_path_prefix: "/strm"
"#,
        data_dir.path().join("local").display()
    ));

    Mock::given(method("GET"))
        .and(path("/api/v1/file/download_info"))
        .and(query_param("fileId", "555"))
        .and(header("Authorization", "Bearer token-a"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "downloadUrl": "https://cdn.legacy.example/555.mkv" }
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v1/file/download_info"))
        .and(query_param("fileId", "888"))
        .and(header("Authorization", "Bearer token-a"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "downloadUrl": "https://cdn.populated.example/888.mkv" }
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    let (_client, _console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        super::super::context::TestEndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;
    wait_for_tcp_ready(&format!("127.0.0.1:{media_port}")).await;

    let no_redirect = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    // 1. Before any Pan123 drive_file rows exist in SQLite: grace fallback resolves on primary Pan123 drive.
    let pre_sync = no_redirect
        .get(format!(
            "http://127.0.0.1:{media_port}/strm/Legacy/OldMovie.mkv?file_id=555"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(pre_sync.status(), reqwest::StatusCode::FOUND);
    assert_eq!(
        pre_sync
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap(),
        "https://cdn.legacy.example/555.mkv"
    );

    // 2. Populate Pan123 inventory in SQLite for pan123-a (`remote_file_id = "888"` only).
    let db_dir_str = data_dir.path().join("db").to_str().unwrap().to_owned();
    let db = super::super::connect_db(&db_dir_str).await.unwrap();
    let repo: MediaLibraryRepo = Arc::new(SeaOrmMediaLibraryRepository::new(db));
    repo.reconcile_drive_inventory(
        "pan123-a",
        &[DriveFileUpsert {
            drive_id: "pan123-a".to_owned(),
            remote_file_id: "888".to_owned(),
            parent_remote_file_id: Some("0".to_owned()),
            file_name: "Synced.mkv".to_owned(),
            remote_path: "/lib-a/Synced.mkv".to_owned(),
            is_dir: false,
            size: 2_048,
            hash: None,
            provider_meta_json: None,
        }],
        1,
    )
    .await
    .unwrap();

    let present = no_redirect
        .get(format!(
            "http://127.0.0.1:{media_port}/strm/Synced.mkv?file_id=888"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(present.status(), reqwest::StatusCode::FOUND);
    assert_eq!(
        present.headers().get("location").unwrap().to_str().unwrap(),
        "https://cdn.populated.example/888.mkv"
    );

    // 3. Unknown legacy file_id returns 404 immediately once inventory is populated.
    let absent = no_redirect
        .get(format!(
            "http://127.0.0.1:{media_port}/strm/Missing.mkv?file_id=556"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(absent.status(), reqwest::StatusCode::NOT_FOUND);

    open_api.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn e2e_emby_proxy_rewrites_and_shares_singleflight_with_media_server() {
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{header, method, path, query_param},
    };

    let data_dir = TempServerDataDir::new();
    seed_valid_pan123_token(&data_dir, "pan123-a", "token-a");

    let open_api = MockServer::start().await;
    let emby_upstream = MockServer::start().await;
    let console_port = free_port();
    let media_port = free_port();
    let emby_proxy_port = free_port();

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
  - id: "pan123-a"
    name: "Pan123 A"
    provider: pan123
    enabled: true
    priority: 10
    remote_path: "/lib-a"
    username: "alice"
    password: "pw"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
    advertise_base_url: "http://bb.example:3100"
    strm_path_prefix: "/d"
  emby:
    server_url: "{}"
    api_key: "emby-secret"
    proxy:
      enable: true
      host: "127.0.0.1"
      port: {emby_proxy_port}
"#,
        data_dir.path().join("local").display(),
        emby_upstream.uri()
    ));

    let media_file_id =
        seed_pan123_library_file(&data_dir.path().join("db"), "pan123-a", "909", "Hero", 550).await;

    let local_strm =
        format!("http://bb.example:3100/d/Movies/Hero/Hero.mkv?media_file_id={media_file_id}");
    let legacy_strm = "http://bb.example:3100/d/Legacy/Old.mkv?file_id=910";

    Mock::given(method("POST"))
        .and(path("/emby/Items/42/PlaybackInfo"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "MediaSources": [
                {
                    "Id": "ms-local",
                    "Path": local_strm,
                    "SupportsDirectPlay": false,
                    "SupportsDirectStream": false,
                    "SupportsTranscoding": true,
                    "TranscodingUrl": "http://emby.example/transcode",
                    "TranscodeReasons": ["ContainerNotSupported"]
                },
                {
                    "Id": "ms-legacy",
                    "Path": legacy_strm,
                    "SupportsDirectPlay": false,
                    "SupportsDirectStream": false,
                    "SupportsTranscoding": true
                }
            ]
        })))
        .expect(1)
        .mount(&emby_upstream)
        .await;

    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("Ids", "42"))
        .and(query_param("api_key", "emby-secret"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "Items": [{
                "Id": "42",
                "Path": local_strm,
                "MediaSources": [{
                    "Id": "ms-local",
                    "Path": local_strm
                }]
            }]
        })))
        .expect(1)
        .mount(&emby_upstream)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v1/file/download_info"))
        .and(query_param("fileId", "909"))
        .and(header("Authorization", "Bearer token-a"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(150))
                .set_body_json(serde_json::json!({
                    "code": 0,
                    "message": "ok",
                    "data": { "downloadUrl": "https://cdn.shared.example/909.mkv" }
                })),
        )
        .expect(1)
        .mount(&open_api)
        .await;

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        super::super::context::TestEndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;
    wait_for_tcp_ready(&format!("127.0.0.1:{media_port}")).await;
    wait_for_tcp_ready(&format!("127.0.0.1:{emby_proxy_port}")).await;

    let no_redirect = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    // 1. PlaybackInfo rewrite handles both `?media_file_id=` and legacy `?file_id=`
    let pb_resp = no_redirect
        .post(format!(
            "http://127.0.0.1:{emby_proxy_port}/emby/Items/42/PlaybackInfo"
        ))
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(pb_resp.status(), reqwest::StatusCode::OK);
    let pb_json: serde_json::Value = pb_resp.json().await.unwrap();
    assert_eq!(pb_json["MediaSources"][0]["SupportsDirectPlay"], true);
    assert_eq!(pb_json["MediaSources"][0]["SupportsDirectStream"], true);
    assert_eq!(pb_json["MediaSources"][0]["SupportsTranscoding"], false);
    assert!(pb_json["MediaSources"][0].get("TranscodingUrl").is_none());
    assert!(pb_json["MediaSources"][0].get("TranscodeReasons").is_none());
    assert_eq!(
        pb_json["MediaSources"][0]["DirectStreamUrl"],
        "/Videos/42/stream?MediaSourceId=ms-local&Static=true"
    );
    assert_eq!(pb_json["MediaSources"][1]["SupportsDirectPlay"], true);
    assert_eq!(
        pb_json["MediaSources"][1]["DirectStreamUrl"],
        "/Videos/42/stream?MediaSourceId=ms-legacy&Static=true"
    );

    // 2. Concurrent stream hits on emby_proxy and media_server coalesce via shared singleflight
    let emby_stream_fut = no_redirect
        .get(format!(
            "http://127.0.0.1:{emby_proxy_port}/emby/Videos/42/stream?MediaSourceId=ms-local"
        ))
        .send();
    let media_stream_fut = no_redirect
        .get(format!(
            "http://127.0.0.1:{media_port}/d/Movies/Hero/Hero.mkv?media_file_id={media_file_id}"
        ))
        .send();

    let (emby_res, media_res) = tokio::join!(emby_stream_fut, media_stream_fut);
    let emby_res = emby_res.unwrap();
    let media_res = media_res.unwrap();

    assert_eq!(emby_res.status(), reqwest::StatusCode::FOUND);
    assert_eq!(media_res.status(), reqwest::StatusCode::FOUND);
    assert_eq!(
        emby_res
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap(),
        "https://cdn.shared.example/909.mkv"
    );
    assert_eq!(
        media_res
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap(),
        "https://cdn.shared.example/909.mkv"
    );

    emby_upstream.verify().await;
    open_api.verify().await;

    // 3. Hot-reloading media.emby.{server_url, api_key} updates running emby_proxy upstream with no restart pending
    let emby_upstream_v2 = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/emby/Items/42/PlaybackInfo"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "MediaSources": [
                {
                    "Id": "ms-local",
                    "Path": local_strm,
                    "SupportsDirectPlay": false,
                    "SupportsDirectStream": false,
                    "SupportsTranscoding": true
                }
            ]
        })))
        .expect(1)
        .mount(&emby_upstream_v2)
        .await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("Ids", "42"))
        .and(query_param("api_key", "emby-secret-v2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "Items": [{
                "Id": "42",
                "Path": local_strm,
                "MediaSources": [{
                    "Id": "ms-local",
                    "Path": local_strm
                }]
            }]
        })))
        .expect(1)
        .mount(&emby_upstream_v2)
        .await;

    let reload_resp = client
        .put(format!("{console_base}/api/config/media.emby"))
        .json(&serde_json::json!({
            "server_url": emby_upstream_v2.uri(),
            "api_key": { "action": "set", "value": "emby-secret-v2" },
            "notify": {
                "enable": false,
                "path_mapping": { "local_prefix": "", "emby_prefix": "" }
            },
            "proxy": {
                "enable": true,
                "host": "127.0.0.1",
                "port": emby_proxy_port
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(reload_resp.status(), reqwest::StatusCode::OK);
    let reload_json: serde_json::Value = reload_resp.json().await.unwrap();
    assert_eq!(
        reload_json["pending_restart_sections"],
        serde_json::json!([])
    );

    let pb_v2 = no_redirect
        .post(format!(
            "http://127.0.0.1:{emby_proxy_port}/emby/Items/42/PlaybackInfo"
        ))
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(pb_v2.status(), reqwest::StatusCode::OK);
    let stream_v2 = no_redirect
        .get(format!(
            "http://127.0.0.1:{emby_proxy_port}/emby/Videos/42/stream?MediaSourceId=ms-local"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(stream_v2.status(), reqwest::StatusCode::FOUND);
    emby_upstream_v2.verify().await;

    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn e2e_multi_drive_library_sync_reconciles_conflicts_legacy_strm_and_remote_deletes() {
    use std::sync::atomic::AtomicBool;
    use wiremock::{
        Mock, MockServer, Request, Respond, ResponseTemplate,
        matchers::{header, method, path, query_param, query_param_is_missing},
    };

    use crate::{
        application::ports::MediaLibraryRepository,
        infrastructure::repo::media_library::SeaOrmMediaLibraryRepository,
    };

    let data_dir = TempServerDataDir::new();
    seed_valid_pan123_token(&data_dir, "pan123-a", "token-a");
    seed_valid_pan123_token(&data_dir, "pan123-b", "token-b");

    let open_api = MockServer::start().await;
    let subtitle_cdn = MockServer::start().await;
    let emby_mock = MockServer::start().await;
    let console_port = free_port();
    let media_port = free_port();
    let local_dir = data_dir.path().join("local");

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
  - id: "pan123-a"
    name: "主盘 A"
    provider: pan123
    enabled: true
    priority: 100
    remote_path: "/lib-a"
    username: "alice"
    password: "pw"
  - id: "pan123-b"
    name: "备份盘 B"
    provider: pan123
    enabled: true
    priority: 50
    remote_path: "/lib-b"
    username: "bob"
    password: "pw"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
    strm_path_prefix: "/strm"
  emby:
    server_url: "{}"
    api_key: "emby-k"
    notify:
      enable: true
      path_mapping:
        local_prefix: "{}"
        emby_prefix: "/emby"
"#,
        local_dir.display(),
        emby_mock.uri(),
        local_dir.display()
    ));

    // Seed legacy ?file_id= .strm before initial multi-drive sync
    let inception_dir = local_dir.join("电影/Inception (2010) {tmdb-27205}");
    fs::create_dir_all(&inception_dir).unwrap();
    let inception_strm = inception_dir.join("Inception.2010.strm");
    fs::write(
        &inception_strm,
        format!(
            "http://127.0.0.1:{media_port}/strm/lib-a/电影/Inception (2010) {{tmdb-27205}}/Inception.2010.mkv?file_id=1001"
        ),
    )
    .unwrap();

    // Never call remote trash during library sync
    Mock::given(method("POST"))
        .and(path("/api/v1/file/trash"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&open_api)
        .await;

    let include_interstellar = Arc::new(AtomicBool::new(true));

    struct DriveAResponder;
    impl Respond for DriveAResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let parent = request
                .url
                .query_pairs()
                .find(|(k, _)| k == "parentFileId")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let list = match parent.as_str() {
                "0" => vec![serde_json::json!({
                    "fileId": 10, "filename": "lib-a", "type": 1, "size": 0, "etag": "ea0", "parentFileId": 0, "trashed": 0
                })],
                "10" => vec![serde_json::json!({
                    "fileId": 11, "filename": "电影", "type": 1, "size": 0, "etag": "ea1", "parentFileId": 10, "trashed": 0
                })],
                "11" => vec![serde_json::json!({
                    "fileId": 12, "filename": "Inception (2010) {tmdb-27205}", "type": 1, "size": 0, "etag": "ea2", "parentFileId": 11, "trashed": 0
                })],
                "12" => vec![
                    serde_json::json!({
                        "fileId": 1001, "filename": "Inception.2010.mkv", "type": 0, "size": 1000, "etag": "ea1001", "parentFileId": 12, "trashed": 0
                    }),
                    serde_json::json!({
                        "fileId": 1002, "filename": "Inception.2010.zh.srt", "type": 0, "size": 11, "etag": "ea1002", "parentFileId": 12, "trashed": 0
                    }),
                ],
                _ => Vec::new(),
            };
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "lastFileId": -1, "fileList": list }
            }))
        }
    }

    struct DriveBResponder {
        include_interstellar: Arc<AtomicBool>,
    }
    impl Respond for DriveBResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let parent = request
                .url
                .query_pairs()
                .find(|(k, _)| k == "parentFileId")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let list = match parent.as_str() {
                "0" => vec![serde_json::json!({
                    "fileId": 20, "filename": "lib-b", "type": 1, "size": 0, "etag": "eb0", "parentFileId": 0, "trashed": 0
                })],
                "20" => vec![serde_json::json!({
                    "fileId": 21, "filename": "电影", "type": 1, "size": 0, "etag": "eb1", "parentFileId": 20, "trashed": 0
                })],
                "21" => {
                    let mut dirs = vec![serde_json::json!({
                        "fileId": 22, "filename": "Inception (2010) {tmdb-27205}", "type": 1, "size": 0, "etag": "eb2", "parentFileId": 21, "trashed": 0
                    })];
                    if self.include_interstellar.load(Ordering::SeqCst) {
                        dirs.push(serde_json::json!({
                            "fileId": 23, "filename": "Interstellar (2014) {tmdb-157336}", "type": 1, "size": 0, "etag": "eb3", "parentFileId": 21, "trashed": 0
                        }));
                    }
                    dirs
                }
                "22" => vec![serde_json::json!({
                    "fileId": 2001, "filename": "Inception.2010.mkv", "type": 0, "size": 5000, "etag": "eb2001", "parentFileId": 22, "trashed": 0
                })],
                "23" if self.include_interstellar.load(Ordering::SeqCst) => {
                    vec![serde_json::json!({
                        "fileId": 2002, "filename": "Interstellar.2014.mkv", "type": 0, "size": 2000, "etag": "eb2002", "parentFileId": 23, "trashed": 0
                    })]
                }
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
        .and(header("Authorization", "Bearer token-a"))
        .respond_with(DriveAResponder)
        .mount(&open_api)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .and(header("Authorization", "Bearer token-b"))
        .respond_with(DriveBResponder {
            include_interstellar: include_interstellar.clone(),
        })
        .mount(&open_api)
        .await;

    // Subtitle download flow from pan123-a (fileId 1002)
    Mock::given(method("GET"))
        .and(path("/api/v1/file/download_info"))
        .and(query_param("fileId", "1002"))
        .and(header("Authorization", "Bearer token-a"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "downloadUrl": format!("{}/subtitles/1002.srt", subtitle_cdn.uri()) }
        })))
        .expect(1)
        .mount(&open_api)
        .await;
    Mock::given(method("GET"))
        .and(path("/subtitles/1002.srt"))
        .respond_with(ResponseTemplate::new(200).set_body_string("1\n00:00:01\n"))
        .expect(1)
        .mount(&subtitle_cdn)
        .await;

    // Playback download_info routes to pan123-b (fileId 2001, larger file winner)
    Mock::given(method("GET"))
        .and(path("/api/v1/file/download_info"))
        .and(query_param("fileId", "2001"))
        .and(header("Authorization", "Bearer token-b"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "downloadUrl": "https://cdn.b.example/2001.mkv" }
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    let emby_batches: Arc<std::sync::Mutex<Vec<Vec<serde_json::Value>>>> =
        Arc::new(std::sync::Mutex::new(Vec::new()));
    Mock::given(method("POST"))
        .and(path("/emby/Library/Media/Updated"))
        .and(header("X-Emby-Token", "emby-k"))
        .respond_with({
            let emby_batches = emby_batches.clone();
            move |req: &Request| {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                let updates = body["Updates"].as_array().cloned().unwrap_or_default();
                emby_batches.lock().unwrap().push(updates);
                ResponseTemplate::new(204)
            }
        })
        .mount(&emby_mock)
        .await;

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        super::super::context::TestEndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;
    wait_for_tcp_ready(&format!("127.0.0.1:{media_port}")).await;

    // 1. Full multi-drive sync reconciles all enabled drives and resolves cross-drive conflicts
    let start_all = client
        .post(format!("{console_base}/api/library/sync"))
        .send()
        .await
        .unwrap();
    assert_eq!(start_all.status(), reqwest::StatusCode::ACCEPTED);

    let full_report = loop {
        let json: serde_json::Value = client
            .get(format!("{console_base}/api/library/sync"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if json["status"] == "succeeded" {
            break json;
        }
        assert_ne!(json["status"], "failed", "sync failed: {json}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };

    assert!(full_report["target_drive_id"].is_null());
    assert_eq!(full_report["conflict_count"], 1);
    assert_eq!(full_report["conflicts"][0]["tmdb_id"], 27205);
    assert_eq!(full_report["conflicts"][0]["winner_drive_id"], "pan123-b");
    assert_eq!(full_report["conflicts"][0]["winner_size"], 5000);
    assert_eq!(full_report["drives"].as_array().unwrap().len(), 2);
    assert_eq!(full_report["drives"][0]["status"], "succeeded");
    assert_eq!(full_report["drives"][1]["status"], "succeeded");

    // Legacy ?file_id= .strm rewritten to ?media_file_id=<id> and plays via winner drive pan123-b
    let rewritten_url = fs::read_to_string(&inception_strm).unwrap();
    assert!(
        rewritten_url.contains("?media_file_id="),
        "expected ?media_file_id= rewrite, got: {rewritten_url}"
    );
    assert!(!rewritten_url.contains("file_id=1001"));

    let no_redirect = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let play_resp = no_redirect.get(&rewritten_url).send().await.unwrap();
    assert_eq!(play_resp.status(), reqwest::StatusCode::FOUND);
    assert_eq!(
        play_resp
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap(),
        "https://cdn.b.example/2001.mkv"
    );

    // Subtitle downloaded from pan123-a and Interstellar .strm created from pan123-b
    assert_eq!(
        fs::read_to_string(inception_dir.join("Inception.2010.zh.srt")).unwrap(),
        "1\n00:00:01\n"
    );
    let interstellar_strm =
        local_dir.join("电影/Interstellar (2014) {tmdb-157336}/Interstellar.2014.strm");
    assert!(interstellar_strm.exists());

    // 2. Targeted drive sync on pan123-b removes deleted Interstellar without touching pan123-a
    include_interstellar.store(false, Ordering::SeqCst);
    let start_b = client
        .post(format!("{console_base}/api/library/sync"))
        .json(&serde_json::json!({ "drive_id": "pan123-b" }))
        .send()
        .await
        .unwrap();
    assert_eq!(start_b.status(), reqwest::StatusCode::ACCEPTED);

    let b_report = loop {
        let json: serde_json::Value = client
            .get(format!("{console_base}/api/library/sync"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if json["status"] == "succeeded" && json["target_drive_id"] == "pan123-b" {
            break json;
        }
        assert_ne!(json["status"], "failed", "targeted sync failed: {json}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };

    let drives = b_report["drives"].as_array().unwrap();
    assert_eq!(drives.len(), 2);
    assert!(
        drives
            .iter()
            .any(|d| d["drive_id"] == "pan123-a" && d["status"] == "succeeded")
    );
    let drive_b = drives
        .iter()
        .find(|d| d["drive_id"] == "pan123-b")
        .expect("pan123-b should be included in persistent drive sync status");
    assert_eq!(drive_b["status"], "succeeded");
    assert!(!interstellar_strm.exists());
    assert!(inception_dir.join("Inception.2010.zh.srt").exists());

    // DB retains pan123-a's 2 media drive_files (video + sub) plus pan123-b's Inception (Interstellar pruned)
    let db_dir_str = data_dir.path().join("db").to_str().unwrap().to_owned();
    let db = super::super::connect_db(&db_dir_str).await.unwrap();
    let repo = SeaOrmMediaLibraryRepository::new(db);
    assert_eq!(
        repo.list_drive_files_by_drive("pan123-a")
            .await
            .unwrap()
            .iter()
            .filter(|f| !f.is_dir)
            .count(),
        2
    );
    assert_eq!(
        repo.list_drive_files_by_drive("pan123-b")
            .await
            .unwrap()
            .iter()
            .filter(|f| !f.is_dir)
            .count(),
        1
    );

    {
        let batches = emby_batches.lock().unwrap();
        assert_eq!(batches.len(), 2);
        assert!(batches[1].iter().any(|u| {
            u["UpdateType"] == "Deleted"
                && u["Path"]
                    == "/emby/电影/Interstellar (2014) {tmdb-157336}/Interstellar.2014.strm"
        }));
    }

    subtitle_cdn.verify().await;
    open_api.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn e2e_multi_drive_import_routing_priority_db_dedup_and_local_id_playback() {
    use std::sync::atomic::AtomicI64;
    use wiremock::{
        Mock, MockServer, Request, ResponseTemplate,
        matchers::{header, method, path, query_param, query_param_is_missing},
    };

    use crate::{
        application::ports::{FileIndexRecordInput, FileIndexRepository, MediaLibraryRepository},
        infrastructure::repo::{
            file_index::SeaOrmFileIndexRepository, media_library::SeaOrmMediaLibraryRepository,
        },
    };
    use bigbrother_domain::media::MediaType;

    let data_dir = TempServerDataDir::new();
    seed_valid_pan123_token(&data_dir, "pan123-high", "token-high");
    seed_valid_pan123_token(&data_dir, "pan123-low", "token-low");

    let open_api = MockServer::start().await;
    let tmdb_mock = MockServer::start().await;
    let emby_mock = MockServer::start().await;
    let console_port = free_port();
    let media_port = free_port();
    let local_dir = data_dir.path().join("local");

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
metadata:
  tmdb:
    api_key: "tmdb-k"
drives:
  - id: "pan123-disabled"
    name: "禁用盘"
    provider: pan123
    enabled: false
    priority: 999
    remote_path: "/lib-disabled"
    username: "off"
    password: "pw"
  - id: "pan123-high"
    name: "高优先级盘"
    provider: pan123
    enabled: true
    priority: 100
    remote_path: "/lib-high"
    username: "alice"
    password: "pw"
  - id: "pan123-low"
    name: "低优先级盘"
    provider: pan123
    enabled: true
    priority: 50
    remote_path: "/lib-low"
    username: "bob"
    password: "pw"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
    strm_path_prefix: "/strm"
  emby:
    server_url: "{}"
    api_key: "emby-k"
    notify:
      enable: true
      path_mapping:
        local_prefix: "{}"
        emby_prefix: "/emby"
"#,
        local_dir.display(),
        emby_mock.uri(),
        local_dir.display()
    ));

    // Share responses: m1 (2000), equal (2000), smaller (1500)
    Mock::given(method("GET"))
        .and(path("/api/share/get"))
        .respond_with(|req: &Request| {
            let key = req
                .url
                .query_pairs()
                .find(|(k, _)| k == "ShareKey")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let (size, etag) = match key.as_str() {
                "m1" => (2000u64, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
                "equal" => (2000u64, "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
                "smaller" => (1500u64, "cccccccccccccccccccccccccccccccc"),
                _ => (1000u64, "dddddddddddddddddddddddddddddddd"),
            };
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": {
                    "Next": "-1",
                    "InfoList": [{
                        "fileId": 100,
                        "filename": "Inception.2010.mkv",
                        "type": 0,
                        "size": size,
                        "etag": etag,
                        "parentFileId": 0,
                        "trashed": 0
                    }]
                }
            }))
        })
        .mount(&open_api)
        .await;

    // TMDB mocks for Inception (27205) and Interstellar (157336)
    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .and(query_param("query", "Inception"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "results": [{"id": 27205, "title": "Inception", "original_title": "Inception", "release_date": "2010-07-16"}]
        })))
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/movie/27205"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": 27205,
            "title": "Inception",
            "origin_country": ["US"],
            "release_date": "2010-07-16"
        })))
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .and(query_param("query", "Interstellar"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "results": [{"id": 157336, "title": "Interstellar", "original_title": "Interstellar", "release_date": "2014-11-05"}]
        })))
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/movie/157336"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": 157336,
            "title": "Interstellar",
            "origin_country": ["US"],
            "release_date": "2014-11-05"
        })))
        .mount(&tmdb_mock)
        .await;

    let high_list_calls = Arc::new(AtomicUsize::new(0));
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .and(header("Authorization", "Bearer token-high"))
        .respond_with({
            let high_list_calls = high_list_calls.clone();
            move |_req: &Request| {
                high_list_calls.fetch_add(1, Ordering::SeqCst);
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "code": 0,
                    "message": "ok",
                    "data": { "lastFileId": -1, "fileList": [] }
                }))
            }
        })
        .mount(&open_api)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .and(header("Authorization", "Bearer token-low"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "lastFileId": -1, "fileList": [] }
        })))
        .mount(&open_api)
        .await;

    let next_dir_id = Arc::new(AtomicI64::new(5000));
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
        .mount(&open_api)
        .await;

    // Share-link MD5 upload routes ONLY to pan123-high
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/create"))
        .and(header("Authorization", "Bearer token-high"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "Reuse": true, "fileID": 9101 }
        })))
        .expect(1)
        .mount(&open_api)
        .await;
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/create"))
        .and(header("Authorization", "Bearer token-low"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&open_api)
        .await;

    // Hash-only SHA1 import tries pan123-high first, misses rapid upload (Reuse: false), and falls back to pan123-low
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/sha1_reuse"))
        .and(header("Authorization", "Bearer token-high"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "Reuse": false }
        })))
        .expect(1)
        .mount(&open_api)
        .await;
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/sha1_reuse"))
        .and(header("Authorization", "Bearer token-low"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "Reuse": true, "fileID": 9201 }
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v1/file/download_info"))
        .and(query_param("fileId", "9101"))
        .and(header("Authorization", "Bearer token-high"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "downloadUrl": "https://cdn.high.example/9101.mkv" }
        })))
        .expect(1)
        .mount(&open_api)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/file/download_info"))
        .and(query_param("fileId", "9201"))
        .and(header("Authorization", "Bearer token-low"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "downloadUrl": "https://cdn.low.example/9201.mkv" }
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    let emby_updates = Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
    Mock::given(method("POST"))
        .and(path("/emby/Library/Media/Updated"))
        .respond_with({
            let emby_updates = emby_updates.clone();
            move |req: &Request| {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                if let Some(arr) = body["Updates"].as_array() {
                    emby_updates.lock().unwrap().extend(arr.clone());
                }
                ResponseTemplate::new(204)
            }
        })
        .mount(&emby_mock)
        .await;

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        super::super::context::TestEndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            tmdb_base_url: Some(tmdb_mock.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;
    wait_for_tcp_ready(&format!("127.0.0.1:{media_port}")).await;

    // 1. Share import routes to highest-priority enabled drive pan123-high
    let r1 = client
        .post(format!("{console_base}/api/shares/import"))
        .json(&serde_json::json!({ "url": "https://www.123684.com/s/m1?pwd=123" }))
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), reqwest::StatusCode::OK);
    let list_calls_after_m1 = high_list_calls.load(Ordering::SeqCst);
    assert!(list_calls_after_m1 > 0);

    // 2. DB-first dedup: equal & smaller sizes skip with ZERO remote directory-listing calls
    for key in ["equal", "smaller"] {
        let r = client
            .post(format!("{console_base}/api/shares/import"))
            .json(&serde_json::json!({
                "url": format!("https://www.123684.com/s/{key}?pwd=123")
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), reqwest::StatusCode::OK);
    }
    assert_eq!(
        high_list_calls.load(Ordering::SeqCst),
        list_calls_after_m1,
        "DB-first dedup must make zero remote directory-listing calls"
    );

    // 3. Hash-only (File Index) SHA1 import routes pan123-high -> falls back to pan123-low
    let db_dir_str = data_dir.path().join("db").to_str().unwrap().to_owned();
    let db = super::super::connect_db(&db_dir_str).await.unwrap();
    let file_index_repo = SeaOrmFileIndexRepository::new(db.clone());
    file_index_repo
        .record_files(&[FileIndexRecordInput {
            size: 3000,
            hash_type: "sha1".to_owned(),
            hash_value: "1111111111111111111111111111111111111111".to_owned(),
            file_name: "Interstellar.2014.mkv".to_owned(),
            file_path: "/Movies".to_owned(),
            description: Some("Interstellar 2014".to_owned()),
        }])
        .await
        .unwrap();
    let search_json: serde_json::Value = client
        .get(format!("{console_base}/api/files?q=Interstellar"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let indexed_id = search_json["items"][0]["id"].as_i64().unwrap();
    let file_import_resp = client
        .post(format!("{console_base}/api/files/import"))
        .json(&serde_json::json!({ "ids": [indexed_id] }))
        .send()
        .await
        .unwrap();
    assert_eq!(file_import_resp.status(), reqwest::StatusCode::OK);

    // Verify DB bindings, .strm ?media_file_id= URLs, Emby Created updates, and HTTP playback
    let lib_repo = SeaOrmMediaLibraryRepository::new(db);
    let inc_records = lib_repo
        .find_media_library_files(MediaType::Movie, 27205, None, None)
        .await
        .unwrap();
    assert_eq!(inc_records.len(), 1);
    assert_eq!(inc_records[0].drive_file.drive_id, "pan123-high");
    assert_eq!(inc_records[0].drive_file.remote_file_id, "9101");

    let int_records = lib_repo
        .find_media_library_files(MediaType::Movie, 157336, None, None)
        .await
        .unwrap();
    assert_eq!(int_records.len(), 1);
    assert_eq!(int_records[0].drive_file.drive_id, "pan123-low");
    assert_eq!(int_records[0].drive_file.remote_file_id, "9201");

    let inc_strm = fs::read_to_string(
        local_dir.join("电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.strm"),
    )
    .unwrap();
    let int_strm = fs::read_to_string(
        local_dir.join("电影/欧美/Interstellar (2014) {tmdb-157336}/Interstellar.2014.strm"),
    )
    .unwrap();
    assert!(
        inc_strm.contains(&format!(
            "?media_file_id={}",
            inc_records[0].library_file.id
        )),
        "expected ?media_file_id in Inception .strm: {inc_strm}"
    );
    assert!(
        int_strm.contains(&format!(
            "?media_file_id={}",
            int_records[0].library_file.id
        )),
        "expected ?media_file_id in Interstellar .strm: {int_strm}"
    );

    let no_redirect = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let play_inc = no_redirect.get(&inc_strm).send().await.unwrap();
    assert_eq!(play_inc.status(), reqwest::StatusCode::FOUND);
    assert_eq!(
        play_inc
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap(),
        "https://cdn.high.example/9101.mkv"
    );
    let play_int = no_redirect.get(&int_strm).send().await.unwrap();
    assert_eq!(play_int.status(), reqwest::StatusCode::FOUND);
    assert_eq!(
        play_int
            .headers()
            .get("location")
            .unwrap()
            .to_str()
            .unwrap(),
        "https://cdn.low.example/9201.mkv"
    );

    {
        let updates = emby_updates.lock().unwrap();
        assert!(updates.iter().any(|u| {
            u["UpdateType"] == "Created"
                && u["Path"] == "/emby/电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.strm"
        }));
        assert!(updates.iter().any(|u| {
            u["UpdateType"] == "Created"
                && u["Path"]
                    == "/emby/电影/欧美/Interstellar (2014) {tmdb-157336}/Interstellar.2014.strm"
        }));
    }

    open_api.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn e2e_import_stale_parent_dir_heals_cache_and_retries_once() {
    use wiremock::{
        Mock, MockServer, Request, ResponseTemplate,
        matchers::{body_partial_json, header, method, path, query_param},
    };

    use crate::{
        application::ports::{DriveDirInput, MediaLibraryRepository},
        infrastructure::repo::media_library::SeaOrmMediaLibraryRepository,
    };
    use bigbrother_domain::media::MediaType;

    let data_dir = TempServerDataDir::new();
    seed_valid_pan123_token(&data_dir, "pan123-a", "token-a");

    let open_api = MockServer::start().await;
    let tmdb_mock = MockServer::start().await;
    let emby_mock = MockServer::start().await;
    let console_port = free_port();
    let media_port = free_port();
    let local_dir = data_dir.path().join("local");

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
metadata:
  tmdb:
    api_key: "tmdb-k"
drives:
  - id: "pan123-a"
    name: "主盘 A"
    provider: pan123
    enabled: true
    priority: 100
    remote_path: "/lib-a"
    username: "alice"
    password: "pw"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
    strm_path_prefix: "/strm"
  emby:
    server_url: "{}"
    api_key: "emby-k"
    notify:
      enable: true
      path_mapping:
        local_prefix: "{}"
        emby_prefix: "/emby"
"#,
        local_dir.display(),
        emby_mock.uri(),
        local_dir.display()
    ));

    // Pre-seed stale cached dir id 999 in SQLite before starting server
    let stale_remote_dir = "/lib-a/电影/欧美/Interstellar (2014) {tmdb-157336}";
    let db_dir_str = data_dir.path().join("db").to_str().unwrap().to_owned();
    let seed_db = super::super::connect_db(&db_dir_str).await.unwrap();
    let seed_repo = SeaOrmMediaLibraryRepository::new(seed_db.clone());
    seed_repo
        .upsert_drive_dirs(
            "pan123-a",
            &[DriveDirInput {
                remote_file_id: "999".to_owned(),
                parent_remote_file_id: None,
                file_name: "Interstellar (2014) {tmdb-157336}".to_owned(),
                remote_path: stale_remote_dir.to_owned(),
            }],
        )
        .await
        .unwrap();
    drop(seed_repo);
    let _ = seed_db.close().await;

    Mock::given(method("GET"))
        .and(path("/api/share/get"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": {
                "Next": "-1",
                "InfoList": [{
                    "fileId": 55,
                    "filename": "Interstellar.2014.mkv",
                    "type": 0,
                    "size": 4096,
                    "etag": "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
                    "parentFileId": 0,
                    "trashed": 0
                }]
            }
        })))
        .mount(&open_api)
        .await;

    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .and(query_param("query", "Interstellar"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "results": [{"id": 157336, "title": "Interstellar", "original_title": "Interstellar", "release_date": "2014-11-05"}]
        })))
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/movie/157336"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": 157336,
            "title": "Interstellar",
            "origin_country": ["US"],
            "release_date": "2014-11-05"
        })))
        .mount(&tmdb_mock)
        .await;

    // 1. Upload to stale dir 999 returns pan123 code 5066 (AppError::NotFound)
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/create"))
        .and(header("Authorization", "Bearer token-a"))
        .and(body_partial_json(
            serde_json::json!({ "parentFileID": 999 }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 5066,
            "message": "parent dir deleted",
            "data": null
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    // 2. Healing ensures directory chain -> returns fresh dirID 7001
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param("parentFileId", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": {
                "lastFileId": -1,
                "fileList": [
                    {"fileId": 10, "filename": "lib-a", "type": 1, "size": 0, "etag": "e10", "parentFileId": 0, "trashed": 0}
                ]
            }
        })))
        .mount(&open_api)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param("parentFileId", "10"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": {
                "lastFileId": -1,
                "fileList": [
                    {"fileId": 11, "filename": "电影", "type": 1, "size": 0, "etag": "e11", "parentFileId": 10, "trashed": 0}
                ]
            }
        })))
        .mount(&open_api)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param("parentFileId", "11"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": {
                "lastFileId": -1,
                "fileList": [
                    {"fileId": 12, "filename": "欧美", "type": 1, "size": 0, "etag": "e12", "parentFileId": 11, "trashed": 0}
                ]
            }
        })))
        .mount(&open_api)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param("parentFileId", "12"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "lastFileId": -1, "fileList": [] }
        })))
        .mount(&open_api)
        .await;
    Mock::given(method("POST"))
        .and(path("/upload/v1/file/mkdir"))
        .respond_with(|req: &Request| {
            let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
            assert_eq!(body["parentID"], 12);
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "dirID": 7001 }
            }))
        })
        .expect(1)
        .mount(&open_api)
        .await;

    // 3. Single retry against fresh dirID 7001 succeeds with fileID 8002
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/create"))
        .and(header("Authorization", "Bearer token-a"))
        .and(body_partial_json(
            serde_json::json!({ "parentFileID": 7001 }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "Reuse": true, "fileID": 8002 }
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    Mock::given(method("POST"))
        .and(path("/emby/Library/Media/Updated"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&emby_mock)
        .await;

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        super::super::context::TestEndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            tmdb_base_url: Some(tmdb_mock.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;

    let resp = client
        .post(format!("{console_base}/api/shares/import"))
        .json(&serde_json::json!({ "url": "https://www.123684.com/s/stale1?pwd=123" }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::OK);

    let db = super::super::connect_db(&db_dir_str).await.unwrap();
    let repo = SeaOrmMediaLibraryRepository::new(db);
    assert_eq!(
        repo.resolve_drive_dir_id("pan123-a", stale_remote_dir)
            .await
            .unwrap()
            .as_deref(),
        Some("7001")
    );
    let records = repo
        .find_media_library_files(MediaType::Movie, 157336, None, None)
        .await
        .unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].drive_file.remote_file_id, "8002");

    let strm_path =
        local_dir.join("电影/欧美/Interstellar (2014) {tmdb-157336}/Interstellar.2014.strm");
    assert!(
        fs::read_to_string(&strm_path)
            .unwrap()
            .contains(&format!("?media_file_id={}", records[0].library_file.id))
    );

    emby_mock.verify().await;
    open_api.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn e2e_cross_drive_upgrade_trashes_old_marks_orphaned_on_failure_and_serializes_concurrent_tmdb()
 {
    use std::sync::atomic::AtomicI64;
    use wiremock::{
        Mock, MockServer, Request, ResponseTemplate,
        matchers::{body_partial_json, header, method, path, query_param, query_param_is_missing},
    };

    use crate::{
        application::ports::MediaLibraryRepository,
        infrastructure::repo::media_library::SeaOrmMediaLibraryRepository,
    };
    use bigbrother_domain::{library::LibraryFileRole, media::MediaType};

    let data_dir = TempServerDataDir::new();
    seed_valid_pan123_token(&data_dir, "pan123-a", "token-a");
    seed_valid_pan123_token(&data_dir, "pan123-b", "token-b");

    let open_api = MockServer::start().await;
    let subtitle_cdn = MockServer::start().await;
    let tmdb_mock = MockServer::start().await;
    let emby_mock = MockServer::start().await;
    let console_port = free_port();
    let media_port = free_port();
    let local_dir = data_dir.path().join("local");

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
metadata:
  tmdb:
    api_key: "tmdb-k"
drives:
  - id: "pan123-a"
    name: "盘 A"
    provider: pan123
    enabled: true
    priority: 100
    remote_path: "/lib-a"
    username: "alice"
    password: "pw"
  - id: "pan123-b"
    name: "盘 B"
    provider: pan123
    enabled: true
    priority: 50
    remote_path: "/lib-b"
    username: "bob"
    password: "pw"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
    strm_path_prefix: "/strm"
  emby:
    server_url: "{}"
    api_key: "emby-k"
    notify:
      enable: true
      path_mapping:
        local_prefix: "{}"
        emby_prefix: "/emby"
"#,
        local_dir.display(),
        emby_mock.uri(),
        local_dir.display()
    ));

    // Share payloads:
    // - inc1: Inception 1000 + zh.srt
    // - inc2: Inception 5000 (no subtitle)
    // - inc3: Inception 9000 (no subtitle)
    // - mat_small: Matrix 2000
    // - mat_large: Matrix 4000
    Mock::given(method("GET"))
        .and(path("/api/share/get"))
        .respond_with(|req: &Request| {
            let key = req
                .url
                .query_pairs()
                .find(|(k, _)| k == "ShareKey")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let items = match key.as_str() {
                "inc1" => vec![
                    serde_json::json!({
                        "fileId": 10, "filename": "Inception.2010.mkv", "type": 0,
                        "size": 1000, "etag": "11111111111111111111111111111111",
                        "parentFileId": 0, "trashed": 0
                    }),
                    serde_json::json!({
                        "fileId": 11, "filename": "Inception.2010.zh.srt", "type": 0,
                        "size": 25, "etag": "22222222222222222222222222222222",
                        "parentFileId": 0, "trashed": 0
                    }),
                ],
                "inc2" => vec![serde_json::json!({
                    "fileId": 20, "filename": "Inception.2010.mkv", "type": 0,
                    "size": 5000, "etag": "33333333333333333333333333333333",
                    "parentFileId": 0, "trashed": 0
                })],
                "inc3" => vec![serde_json::json!({
                    "fileId": 30, "filename": "Inception.2010.mkv", "type": 0,
                    "size": 9000, "etag": "44444444444444444444444444444444",
                    "parentFileId": 0, "trashed": 0
                })],
                "mat_small" => vec![serde_json::json!({
                    "fileId": 40, "filename": "The.Matrix.1999.mkv", "type": 0,
                    "size": 2000, "etag": "55555555555555555555555555555555",
                    "parentFileId": 0, "trashed": 0
                })],
                _ => vec![serde_json::json!({
                    "fileId": 50, "filename": "The.Matrix.1999.mkv", "type": 0,
                    "size": 4000, "etag": "66666666666666666666666666666666",
                    "parentFileId": 0, "trashed": 0
                })],
            };
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "Next": "-1", "InfoList": items }
            }))
        })
        .mount(&open_api)
        .await;

    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .and(query_param("query", "Inception"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "results": [{"id": 27205, "title": "Inception", "original_title": "Inception", "release_date": "2010-07-16"}]
        })))
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/movie/27205"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": 27205,
            "title": "Inception",
            "origin_country": ["US"],
            "release_date": "2010-07-16"
        })))
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .and(query_param("query", "The Matrix"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "results": [{"id": 603, "title": "The Matrix", "original_title": "The Matrix", "release_date": "1999-03-30"}]
        })))
        .mount(&tmdb_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/movie/603"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": 603,
            "title": "The Matrix",
            "origin_country": ["US"],
            "release_date": "1999-03-30"
        })))
        .mount(&tmdb_mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "lastFileId": -1, "fileList": [] }
        })))
        .mount(&open_api)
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
        .mount(&open_api)
        .await;

    // Upload mocks per drive & size
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/create"))
        .and(header("Authorization", "Bearer token-a"))
        .and(body_partial_json(serde_json::json!({ "size": 1000 })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0, "message": "ok", "data": { "Reuse": true, "fileID": 9101 }
        })))
        .expect(1)
        .mount(&open_api)
        .await;
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/create"))
        .and(header("Authorization", "Bearer token-a"))
        .and(body_partial_json(serde_json::json!({ "size": 25 })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0, "message": "ok", "data": { "Reuse": true, "fileID": 9102 }
        })))
        .expect(1)
        .mount(&open_api)
        .await;
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/create"))
        .and(header("Authorization", "Bearer token-b"))
        .and(body_partial_json(serde_json::json!({ "size": 5000 })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0, "message": "ok", "data": { "Reuse": true, "fileID": 9201 }
        })))
        .expect(1)
        .mount(&open_api)
        .await;
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/create"))
        .and(header("Authorization", "Bearer token-a"))
        .and(body_partial_json(serde_json::json!({ "size": 9000 })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0, "message": "ok", "data": { "Reuse": true, "fileID": 9103 }
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    // Matrix concurrent upload mocks (2000 & 4000) with slight delay to expose any missing lock
    let next_mat_id = Arc::new(AtomicI64::new(9300));
    Mock::given(method("POST"))
        .and(path("/upload/v2/file/create"))
        .and(header("Authorization", "Bearer token-a"))
        .and(body_partial_json(
            serde_json::json!({ "filename": "The Matrix.1999.mkv" }),
        ))
        .respond_with(move |_req: &Request| {
            let id = next_mat_id.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(80))
                .set_body_json(serde_json::json!({
                    "code": 0, "message": "ok", "data": { "Reuse": true, "fileID": id }
                }))
        })
        .mount(&open_api)
        .await;

    // Subtitle download for inc1
    Mock::given(method("GET"))
        .and(path("/api/v1/file/download_info"))
        .and(query_param("fileId", "9102"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "downloadUrl": format!("{}/sub/9102.srt", subtitle_cdn.uri()) }
        })))
        .expect(1)
        .mount(&open_api)
        .await;
    Mock::given(method("GET"))
        .and(path("/sub/9102.srt"))
        .respond_with(ResponseTemplate::new(200).set_body_string("1\n00:00:01\n"))
        .expect(1)
        .mount(&subtitle_cdn)
        .await;

    // Trash on pan123-a succeeds and receives old video (9101) + subtitle (9102)
    let trashed_a_ids = Arc::new(std::sync::Mutex::new(Vec::<i64>::new()));
    Mock::given(method("POST"))
        .and(path("/api/v1/file/trash"))
        .and(header("Authorization", "Bearer token-a"))
        .respond_with({
            let trashed_a_ids = trashed_a_ids.clone();
            move |req: &Request| {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                if let Some(arr) = body["fileIDs"].as_array() {
                    trashed_a_ids
                        .lock()
                        .unwrap()
                        .extend(arr.iter().filter_map(|v| v.as_i64()));
                }
                ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "code": 0, "message": "ok", "data": null
                }))
            }
        })
        .mount(&open_api)
        .await;

    // Trash on pan123-b returns an API error to test orphan flagging without rolling back new import
    Mock::given(method("POST"))
        .and(path("/api/v1/file/trash"))
        .and(header("Authorization", "Bearer token-b"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 40001, "message": "remote trash error", "data": null
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    let emby_updates = Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
    Mock::given(method("POST"))
        .and(path("/emby/Library/Media/Updated"))
        .respond_with({
            let emby_updates = emby_updates.clone();
            move |req: &Request| {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                if let Some(arr) = body["Updates"].as_array() {
                    emby_updates.lock().unwrap().extend(arr.clone());
                }
                ResponseTemplate::new(204)
            }
        })
        .mount(&emby_mock)
        .await;

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        super::super::context::TestEndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            tmdb_base_url: Some(tmdb_mock.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;

    // Step 1: Import inc1 (size 1000 + .zh.srt) onto pan123-a
    let r1 = client
        .post(format!("{console_base}/api/shares/import"))
        .json(&serde_json::json!({ "url": "https://www.123684.com/s/inc1?pwd=123" }))
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), reqwest::StatusCode::OK);
    let inc_dir = local_dir.join("电影/欧美/Inception (2010) {tmdb-27205}");
    let inc_strm = inc_dir.join("Inception.2010.strm");
    let inc_sub = inc_dir.join("Inception.2010.zh.srt");
    assert!(inc_strm.exists());
    assert_eq!(fs::read_to_string(&inc_sub).unwrap(), "1\n00:00:01\n");

    // Step 2: Reorder so pan123-b is primary -> upgrade inc2 (size 5000, no sub)
    let reorder1 = client
        .put(format!("{console_base}/api/drives/reorder"))
        .json(&serde_json::json!({ "drive_ids": ["pan123-b", "pan123-a"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(reorder1.status(), reqwest::StatusCode::OK);

    let r2 = client
        .post(format!("{console_base}/api/shares/import"))
        .json(&serde_json::json!({ "url": "https://www.123684.com/s/inc2?pwd=123" }))
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), reqwest::StatusCode::OK);

    // Old .zh.srt deleted locally & trashed remotely on pan123-a (9101 + 9102)
    assert!(
        !inc_sub.exists(),
        "obsolete local subtitle should be removed"
    );
    {
        let mut ids = trashed_a_ids.lock().unwrap().clone();
        ids.sort_unstable();
        assert_eq!(ids, vec![9101, 9102]);
    }
    {
        let updates = emby_updates.lock().unwrap();
        assert!(updates.iter().any(|u| {
            u["UpdateType"] == "Deleted"
                && u["Path"]
                    == "/emby/电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.zh.srt"
        }));
    }

    // Step 3: Reorder back so pan123-a is primary -> upgrade inc3 (size 9000); pan123-b trash fails 500
    let reorder2 = client
        .put(format!("{console_base}/api/drives/reorder"))
        .json(&serde_json::json!({ "drive_ids": ["pan123-a", "pan123-b"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(reorder2.status(), reqwest::StatusCode::OK);

    let r3 = client
        .post(format!("{console_base}/api/shares/import"))
        .json(&serde_json::json!({ "url": "https://www.123684.com/s/inc3?pwd=123" }))
        .send()
        .await
        .unwrap();
    assert_eq!(r3.status(), reqwest::StatusCode::OK);

    let db_dir_str = data_dir.path().join("db").to_str().unwrap().to_owned();
    let db = super::super::connect_db(&db_dir_str).await.unwrap();
    let repo = SeaOrmMediaLibraryRepository::new(db);

    let inc_records = repo
        .find_media_library_files(MediaType::Movie, 27205, None, None)
        .await
        .unwrap();
    assert_eq!(inc_records.len(), 1);
    assert_eq!(
        inc_records[0].library_file.file_role,
        LibraryFileRole::Video
    );
    assert_eq!(inc_records[0].library_file.size, 9000);
    assert_eq!(inc_records[0].drive_file.drive_id, "pan123-a");
    assert_eq!(inc_records[0].drive_file.remote_file_id, "9103");
    assert!(fs::read_to_string(&inc_strm).unwrap().contains(&format!(
        "?media_file_id={}",
        inc_records[0].library_file.id
    )));

    // Old pan123-a files (9101, 9102) were deleted from DB; pan123-b (9201) is flagged orphaned
    let drive_a_files = repo.list_drive_files_by_drive("pan123-a").await.unwrap();
    assert!(
        !drive_a_files
            .iter()
            .any(|f| f.remote_file_id == "9101" || f.remote_file_id == "9102")
    );
    let drive_b_files = repo.list_drive_files_by_drive("pan123-b").await.unwrap();
    let orphaned_9201 = drive_b_files
        .iter()
        .find(|f| f.remote_file_id == "9201")
        .expect("replaced drive_file 9201 on pan123-b must be retained as orphaned");
    assert!(orphaned_9201.is_orphaned);
    assert!(orphaned_9201.orphaned_reason.is_some());

    // Step 4: Concurrent same-TMDB imports (The Matrix 2000 & 4000) serialize cleanly -> winner size 4000
    let (mat_a, mat_b) = tokio::join!(
        client
            .post(format!("{console_base}/api/shares/import"))
            .json(&serde_json::json!({ "url": "https://www.123684.com/s/mat_small?pwd=123" }))
            .send(),
        client
            .post(format!("{console_base}/api/shares/import"))
            .json(&serde_json::json!({ "url": "https://www.123684.com/s/mat_large?pwd=123" }))
            .send()
    );
    assert_eq!(mat_a.unwrap().status(), reqwest::StatusCode::OK);
    assert_eq!(mat_b.unwrap().status(), reqwest::StatusCode::OK);

    let mat_records = repo
        .find_media_library_files(MediaType::Movie, 603, None, None)
        .await
        .unwrap();
    assert_eq!(mat_records.len(), 1);
    assert_eq!(mat_records[0].library_file.size, 4000);
    let mat_strm = fs::read_to_string(
        local_dir.join("电影/欧美/The Matrix (1999) {tmdb-603}/The Matrix.1999.strm"),
    )
    .unwrap();
    assert!(mat_strm.contains(&format!(
        "?media_file_id={}",
        mat_records[0].library_file.id
    )));

    subtitle_cdn.verify().await;
    open_api.verify().await;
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
        super::super::context::TestEndpointOverrides::default(),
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
