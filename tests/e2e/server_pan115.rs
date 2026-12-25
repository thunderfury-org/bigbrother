use std::{
    fs,
    net::TcpListener,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

use chrono::Utc;
use serde_json::json;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_string_contains, header, method, path, query_param},
};

use bigbrother::EndpointOverrides;
use bigbrother_application::ports::MediaLibraryRepository;
use bigbrother_domain::error::AppResult;
use bigbrother_domain::media::MediaType;
use bigbrother_infra::repo::media_library::SeaOrmMediaLibraryRepository;

static PAN115_SERVER_DIR_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempPan115DataDir {
    path: PathBuf,
}

impl TempPan115DataDir {
    fn new() -> Self {
        let counter = PAN115_SERVER_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "bigbrother-pan115-e2e-{}-{counter}",
            std::process::id()
        ));
        fs::create_dir_all(path.join("config")).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn write_config(&self, config: &str) {
        fs::write(self.path.join("config/config.yaml"), config).unwrap();
    }
}

impl Drop for TempPan115DataDir {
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

async fn start_pan115_server(
    data_dir: &TempPan115DataDir,
    endpoints: EndpointOverrides,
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
        bigbrother::run_with_shutdown_with_options(
            &data_dir_path,
            bigbrother::ServerRuntimeOptions { endpoints },
            async move {
                let _ = trigger_rx.await;
            },
        )
        .await
    });

    bigbrother_clients::install_rustls_ring_provider();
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

async fn stop_pan115_server(
    trigger_tx: tokio::sync::oneshot::Sender<()>,
    server_task: tokio::task::JoinHandle<AppResult<()>>,
) {
    let _ = trigger_tx.send(());
    let join_res = tokio::time::timeout(Duration::from_secs(3), server_task)
        .await
        .expect("server shutdown timeout");
    assert!(join_res.unwrap().is_ok());
}

async fn mount_tmdb_inception(tmdb: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/search/movie"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "page": 1,
            "total_results": 1,
            "results": [{
                "id": 27205,
                "title": "Inception",
                "original_title": "Inception",
                "release_date": "2010-07-16"
            }]
        })))
        .mount(tmdb)
        .await;
    Mock::given(method("GET"))
        .and(path("/movie/27205"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 27205,
            "title": "Inception",
            "original_title": "Inception",
            "release_date": "2010-07-16",
            "origin_country": ["US"],
            "production_countries": [{ "iso_3166_1": "US", "name": "United States" }],
            "genres": [{ "id": 28, "name": "Action" }]
        })))
        .mount(tmdb)
        .await;
}

#[tokio::test]
async fn pan115_hybrid_qr_auth_share_import_and_ua_playback_end_to_end() {
    let data_dir = TempPan115DataDir::new();
    let pan115_drive_mock = MockServer::start().await;
    let pan115_share_mock = MockServer::start().await;
    let tmdb_mock = MockServer::start().await;
    let console_port = free_port();
    let media_port = free_port();
    let local_dir = data_dir.path().join("media");

    data_dir.write_config(&format!(
        r#"
console:
  enable: true
  host: "127.0.0.1"
  port: {console_port}
sources:
  parsers:
    pan115:
      request_interval_ms: 0
metadata:
  tmdb:
    api_key: "tmdb-e2e-key"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
    advertise_base_url: "http://127.0.0.1:{media_port}"
    strm_path_prefix: "/d"
drives:
  - id: "pan115-main"
    name: "主 115 网盘"
    provider: pan115
    enabled: true
    priority: 100
    remote_path: "/Media"
"#,
        local_dir.to_string_lossy()
    ));

    mount_tmdb_inception(&tmdb_mock).await;

    // QR Hybrid auth flow
    Mock::given(method("GET"))
        .and(path("/api/1.0/alipaymini/1.0/token/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": {
                "uid": "e2e-cookie-uid",
                "time": 1700000000,
                "sign": "e2e-cookie-sign",
                "qrcode": "https://115.com/qr/e2e-hybrid"
            }
        })))
        .expect(1)
        .mount(&pan115_drive_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/get/status/"))
        .and(query_param("uid", "e2e-cookie-uid"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": { "status": 2 }
        })))
        .expect(1)
        .mount(&pan115_drive_mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/app/1.0/alipaymini/1.0/login/qrcode/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": {
                "cookie": { "UID": "e2e_u", "CID": "e2e_c", "SEID": "e2e_s", "KID": "e2e_k" }
            }
        })))
        .expect(1)
        .mount(&pan115_drive_mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/open/authDeviceCode"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": {
                "uid": "e2e-open-uid",
                "time": 1700000100,
                "sign": "e2e-open-sign",
                "qrcode": "https://115.com/qr/e2e-open"
            }
        })))
        .expect(1)
        .mount(&pan115_drive_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/2.0/prompt.php"))
        .and(query_param("uid", "e2e-open-uid"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "state": 1 })))
        .expect(1)
        .mount(&pan115_drive_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/2.0/slogin.php"))
        .and(query_param("key", "e2e-open-uid"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "state": 1 })))
        .expect(1)
        .mount(&pan115_drive_mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/open/deviceCodeToToken"))
        .and(body_string_contains("uid=e2e-open-uid"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "data": {
                "access_token": "e2e-at-v1-secret",
                "refresh_token": "e2e-rt-v1-secret",
                "expires_in": 7200
            }
        })))
        .expect(1)
        .mount(&pan115_drive_mock)
        .await;

    // Refresh + Verify
    Mock::given(method("POST"))
        .and(path("/open/refreshToken"))
        .and(body_string_contains("refresh_token=e2e-rt-v1-secret"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "data": {
                "access_token": "e2e-at-v2-secret",
                "refresh_token": "e2e-rt-v2-secret",
                "expires_in": 7200
            }
        })))
        .expect(1)
        .mount(&pan115_drive_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/open/user/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "data": { "user_id": "e2e_u", "user_name": "E2E User" }
        })))
        .mount(&pan115_drive_mock)
        .await;

    // Directory resolution + Share Save
    Mock::given(method("GET"))
        .and(path("/webapi/share/snap"))
        .and(query_param("share_code", "e2eshare"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "errno": 0,
            "error": "",
            "data": {
                "count": 1,
                "list": [{
                    "fid": 7001,
                    "n": "Inception.2010.1080p.mkv",
                    "s": 5000,
                    "sha": "0123456789ABCDEF0123456789ABCDEF01234567"
                }]
            }
        })))
        .expect(1)
        .mount(&pan115_share_mock)
        .await;

    Mock::given(method("POST"))
        .and(path("/open/folder/get_info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "data": {
                "file_id": "900",
                "file_name": "Inception (2010) {tmdb-27205}",
                "pick_code": "pc_dir_900",
                "file_category": "0",
                "size_byte": 0
            }
        })))
        .expect(1)
        .mount(&pan115_drive_mock)
        .await;

    // 1st list_files(cid=900) before snapshot (empty), then 2nd after snapshot (returns saved file)
    Mock::given(method("GET"))
        .and(path("/open/ufile/files"))
        .and(query_param("cid", "900"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "count": 0,
            "data": []
        })))
        .up_to_n_times(1)
        .mount(&pan115_drive_mock)
        .await;

    Mock::given(method("POST"))
        .and(path("/webapi/share/receive"))
        .and(header(
            "cookie",
            "UID=e2e_u; CID=e2e_c; SEID=e2e_s; KID=e2e_k",
        ))
        .and(body_string_contains("share_code=e2eshare"))
        .and(body_string_contains("file_id=7001"))
        .and(body_string_contains("cid=900"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "errno": 0,
            "error": ""
        })))
        .expect(1)
        .mount(&pan115_drive_mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/open/ufile/files"))
        .and(query_param("cid", "900"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "count": 1,
            "data": [{
                "fid": "9101",
                "pid": "900",
                "fc": "1",
                "fn": "Inception.orig.mkv",
                "fs": 5000,
                "sha1": "0123456789ABCDEF0123456789ABCDEF01234567",
                "pc": "pc_video_e2e",
                "aid": "1"
            }]
        })))
        .expect(1)
        .mount(&pan115_drive_mock)
        .await;

    Mock::given(method("POST"))
        .and(path("/open/ufile/update"))
        .and(body_string_contains("file_id=9101"))
        .and(body_string_contains("file_name=Inception.2010.1080p.mkv"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0
        })))
        .expect(1)
        .mount(&pan115_drive_mock)
        .await;

    let future_t = Utc::now().timestamp() + 1200;
    let infuse_cdn = format!("https://cdn.115.example/infuse/play.mkv?t={future_t}");
    let vlc_cdn = format!("https://cdn.115.example/vlc/play.mkv?t={future_t}");

    Mock::given(method("POST"))
        .and(path("/open/ufile/downurl"))
        .and(header("user-agent", "Infuse/8.0"))
        .and(body_string_contains("pick_code=pc_video_e2e"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "data": {
                "9101": {
                    "pick_code": "pc_video_e2e",
                    "url": { "url": infuse_cdn }
                }
            }
        })))
        .expect(1)
        .mount(&pan115_drive_mock)
        .await;

    Mock::given(method("POST"))
        .and(path("/open/ufile/downurl"))
        .and(header("user-agent", "VLC/3.0"))
        .and(body_string_contains("pick_code=pc_video_e2e"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "data": {
                "9101": {
                    "pick_code": "pc_video_e2e",
                    "url": { "url": vlc_cdn }
                }
            }
        })))
        .expect(1)
        .mount(&pan115_drive_mock)
        .await;

    // 0-root files mock for reauthorize verify_connection
    Mock::given(method("GET"))
        .and(path("/open/ufile/files"))
        .and(query_param("cid", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "count": 0,
            "data": []
        })))
        .mount(&pan115_drive_mock)
        .await;

    let (client, console_base, trigger_tx, server_task) = start_pan115_server(
        &data_dir,
        EndpointOverrides {
            tmdb_base_url: Some(tmdb_mock.uri()),
            pan115_api_url: Some(format!("{}/webapi/share/snap", pan115_share_mock.uri())),
            pan115_drive_base_url: Some(pan115_drive_mock.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;

    // 1. Start + poll hybrid QR auth over HTTP
    let qr_start_resp = client
        .post(format!("{console_base}/api/drives/pan115-main/auth/qrcode"))
        .json(&json!({ "openapi_only": false }))
        .send()
        .await
        .unwrap();
    assert_eq!(qr_start_resp.status(), reqwest::StatusCode::OK);
    let qr_start: serde_json::Value = qr_start_resp.json().await.unwrap();
    let session_id = qr_start["session_id"].as_str().unwrap();

    let qr_poll_resp = client
        .get(format!(
            "{console_base}/api/drives/pan115-main/auth/qrcode/{session_id}"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(qr_poll_resp.status(), reqwest::StatusCode::OK);
    let qr_poll_body = qr_poll_resp.text().await.unwrap();
    assert!(!qr_poll_body.contains("e2e_u"));
    assert!(!qr_poll_body.contains("e2e-at-v1-secret"));
    let qr_poll: serde_json::Value = serde_json::from_str(&qr_poll_body).unwrap();
    assert_eq!(qr_poll["status"], "confirmed");
    assert_eq!(qr_poll["has_cookie"], true);

    let status_json: serde_json::Value = client
        .get(format!("{console_base}/api/drives/pan115-main/auth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status_json["status"], "authorized");
    assert_eq!(status_json["has_cookie"], true);

    // 2. Reauthorize preserves refresh_token and rotates to v2
    let reauth_resp = client
        .post(format!(
            "{console_base}/api/drives/pan115-main/auth/reauthorize"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(reauth_resp.status(), reqwest::StatusCode::OK);
    let reauth_body = reauth_resp.text().await.unwrap();
    assert!(!reauth_body.contains("e2e-at-v2-secret"));
    assert!(!reauth_body.contains("e2e-rt-v2-secret"));

    // 3. Import 115 share link -> saves into 115 library and creates .strm
    let import_resp = client
        .post(format!("{console_base}/api/shares/import"))
        .json(&json!({ "url": "https://115cdn.com/s/e2eshare?password=pass" }))
        .send()
        .await
        .unwrap();
    assert_eq!(import_resp.status(), reqwest::StatusCode::OK);
    let import_json: serde_json::Value = import_resp.json().await.unwrap();
    assert_eq!(
        import_json["status"], "succeeded",
        "expected share import to succeed, got: {import_json}"
    );

    let strm_path =
        local_dir.join("电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.1080p.strm");
    assert!(
        strm_path.exists(),
        "strm should be written at {strm_path:?}"
    );
    let strm_url = fs::read_to_string(&strm_path).unwrap();

    // Check DB persisted pickcode meta
    let db = bigbrother::connect_db(data_dir.path().join("db").to_str().unwrap())
        .await
        .unwrap();
    let repo = SeaOrmMediaLibraryRepository::new(db);
    let records = repo
        .find_media_library_files(MediaType::Movie, 27205, None, None)
        .await
        .unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(
        records[0].drive_file.provider_meta_json.as_deref(),
        Some(r#"{"pickcode":"pc_video_e2e"}"#)
    );

    // 4. Playback 302 uses pickcode + caches per User-Agent cleanly
    let no_redirect = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let play_1 = no_redirect
        .get(strm_url.trim())
        .header("User-Agent", "Infuse/8.0")
        .send()
        .await
        .unwrap();
    assert_eq!(play_1.status(), reqwest::StatusCode::FOUND);
    assert_eq!(play_1.headers()["location"], infuse_cdn);

    // Second request with same UA hits cache (downurl mock has expect(1))
    let play_1_cached = no_redirect
        .get(strm_url.trim())
        .header("User-Agent", "Infuse/8.0")
        .send()
        .await
        .unwrap();
    assert_eq!(play_1_cached.status(), reqwest::StatusCode::FOUND);
    assert_eq!(play_1_cached.headers()["location"], infuse_cdn);

    // Different UA misses cache and forwards VLC UA
    let play_2 = no_redirect
        .get(strm_url.trim())
        .header("User-Agent", "VLC/3.0")
        .send()
        .await
        .unwrap();
    assert_eq!(play_2.status(), reqwest::StatusCode::FOUND);
    assert_eq!(play_2.headers()["location"], vlc_cdn);

    // 5. Clear auth cache wipes both files and resets has_cookie
    let clear_resp = client
        .post(format!(
            "{console_base}/api/drives/pan115-main/auth/cache/clear"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(clear_resp.status(), reqwest::StatusCode::OK);
    let after_clear: serde_json::Value = client
        .get(format!("{console_base}/api/drives/pan115-main/auth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(after_clear["status"], "unconfigured");
    assert_eq!(after_clear["credentials_configured"], false);
    assert_eq!(after_clear["has_refresh_token"], false);
    assert_eq!(after_clear["has_cookie"], false);
    let drive_cache = data_dir.path().join("cache/drives/pan115-main");
    assert!(!drive_cache.join("open_api_token.json").exists());
    assert!(!drive_cache.join("web_session.json").exists());

    pan115_drive_mock.verify().await;
    pan115_share_mock.verify().await;
    stop_pan115_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn pan115_without_cookie_fails_share_import_with_explicit_error() {
    let data_dir = TempPan115DataDir::new();
    let pan115_share_mock = MockServer::start().await;
    let tmdb_mock = MockServer::start().await;
    let console_port = free_port();
    let media_port = free_port();
    let local_dir = data_dir.path().join("media");

    data_dir.write_config(&format!(
        r#"
console:
  enable: true
  host: "127.0.0.1"
  port: {console_port}
metadata:
  tmdb:
    api_key: "tmdb-e2e-key"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
drives:
  - id: "pan115-nocookie"
    name: "115 无 Cookie"
    provider: pan115
    enabled: true
    priority: 100
    remote_path: "/Media"
    refresh_token: "rt-only"
"#,
        local_dir.to_string_lossy()
    ));

    mount_tmdb_inception(&tmdb_mock).await;
    Mock::given(method("GET"))
        .and(path("/webapi/share/snap"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "errno": 0,
            "error": "",
            "data": {
                "count": 1,
                "list": [{
                    "fid": 8001,
                    "n": "Inception.2010.1080p.mkv",
                    "s": 5000,
                    "sha": "0123456789ABCDEF0123456789ABCDEF01234567"
                }]
            }
        })))
        .mount(&pan115_share_mock)
        .await;

    let (client, console_base, trigger_tx, server_task) = start_pan115_server(
        &data_dir,
        EndpointOverrides {
            tmdb_base_url: Some(tmdb_mock.uri()),
            pan115_api_url: Some(format!("{}/webapi/share/snap", pan115_share_mock.uri())),
            ..Default::default()
        },
        console_port,
    )
    .await;

    let resp = client
        .post(format!("{console_base}/api/shares/import"))
        .json(&json!({ "url": "https://115cdn.com/s/nocookie?password=pass" }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(
        body["status"], "failed",
        "expected failure body, got: {body}"
    );
    let err_msg = body["error"].as_str().unwrap_or_default();
    assert!(err_msg.contains("Cookie"), "unexpected error: {body}");

    stop_pan115_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn run_auth_pan115_with_ctx_completes_hybrid_qr_and_verifies() {
    let data_dir = TempPan115DataDir::new();
    let pan115_mock = MockServer::start().await;

    data_dir.write_config(
        r#"
drives:
  - id: pan115-cli
    name: CLI 115
    provider: pan115
    enabled: true
    priority: 100
    remote_path: /Media
"#,
    );

    Mock::given(method("GET"))
        .and(path("/api/1.0/alipaymini/1.0/token/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": {
                "uid": "cli-uid-1",
                "time": 1700000000,
                "sign": "cli-sign-1",
                "qrcode": "https://115.com/qr/cli-hybrid"
            }
        })))
        .expect(1)
        .mount(&pan115_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/get/status/"))
        .and(query_param("uid", "cli-uid-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": { "status": 2 }
        })))
        .expect(1)
        .mount(&pan115_mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/app/1.0/alipaymini/1.0/login/qrcode/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": { "cookie": { "UID": "cli_u", "CID": "cli_c", "SEID": "cli_s" } }
        })))
        .expect(1)
        .mount(&pan115_mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/open/authDeviceCode"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": {
                "uid": "cli-open-uid",
                "time": 1700000100,
                "sign": "cli-open-sign",
                "qrcode": "https://115.com/qr/cli-open"
            }
        })))
        .expect(1)
        .mount(&pan115_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/2.0/prompt.php"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "state": 1 })))
        .expect(1)
        .mount(&pan115_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/2.0/slogin.php"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "state": 1 })))
        .expect(1)
        .mount(&pan115_mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/open/deviceCodeToToken"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "data": {
                "access_token": "cli-at-secret-123456",
                "refresh_token": "cli-rt-secret-123456",
                "expires_in": 7200
            }
        })))
        .expect(1)
        .mount(&pan115_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/open/user/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "data": { "user_id": "cli_u", "user_name": "CLI User" }
        })))
        .expect(1)
        .mount(&pan115_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/open/ufile/files"))
        .and(query_param("cid", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "count": 1,
            "data": [
                { "fid": "1", "pid": "0", "fc": "0", "fn": "Media", "aid": "1" }
            ]
        })))
        .expect(1)
        .mount(&pan115_mock)
        .await;

    bigbrother::run_auth_pan115_with_endpoints(
        data_dir.path().to_str().unwrap(),
        None,
        false,
        Duration::ZERO,
        EndpointOverrides {
            pan115_drive_base_url: Some(pan115_mock.uri()),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let drive_cache = data_dir.path().join("cache/drives/pan115-cli");
    assert!(drive_cache.join("open_api_token.json").exists());
    assert!(drive_cache.join("web_session.json").exists());
    pan115_mock.verify().await;
}
