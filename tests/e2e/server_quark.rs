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
    matchers::{body_partial_json, header, method, path, query_param},
};

use bigbrother::EndpointOverrides;
use bigbrother_application::ports::MediaLibraryRepository;
use bigbrother_domain::error::AppResult;
use bigbrother_domain::media::MediaType;
use bigbrother_infra::repo::media_library::SeaOrmMediaLibraryRepository;

static QUARK_SERVER_DIR_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempQuarkDataDir {
    path: PathBuf,
}

impl TempQuarkDataDir {
    fn new() -> Self {
        let counter = QUARK_SERVER_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "bigbrother-quark-e2e-{}-{counter}",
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

impl Drop for TempQuarkDataDir {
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

async fn start_quark_server(
    data_dir: &TempQuarkDataDir,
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

async fn stop_quark_server(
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
async fn quark_qr_auth_share_import_hashless_boundary_and_302_playback_end_to_end() {
    let data_dir = TempQuarkDataDir::new();
    let quark_mock = MockServer::start().await;
    let tmdb_mock = MockServer::start().await;
    let console_port = free_port();
    let media_port = free_port();
    let local_dir = data_dir.path().join("media");
    let sub_md5 = "0123456789abcdef0123456789abcdef";
    let start_subdir_fid = "0123456789abcdef0123456789abcdef";

    data_dir.write_config(&format!(
        r#"
console:
  enable: true
  host: "127.0.0.1"
  port: {console_port}
metadata:
  tmdb:
    api_key: "tmdb-key"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
    advertise_base_url: "http://127.0.0.1:{media_port}"
    strm_path_prefix: "/d"
drives:
  - id: "quark-main"
    name: "夸克主库"
    provider: quark
    enabled: true
    priority: 100
    remote_path: "/QuarkMedia"
    cookie: "uid=q1; __puus=init_puus"
    tv_auth_server_base_url: "{}/quarkdrive"
"#,
        local_dir.display(),
        quark_mock.uri()
    ));

    mount_tmdb_inception(&tmdb_mock).await;

    // 1. TV QR Auth mocks
    Mock::given(method("GET"))
        .and(path("/oauth/authorize"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "qr_data": "QUJDREVGRw==",
            "query_token": "qt-e2e-1"
        })))
        .mount(&quark_mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/oauth/code"))
        .and(query_param("query_token", "qt-e2e-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "code": "code-e2e-1"
        })))
        .mount(&quark_mock)
        .await;

    Mock::given(method("POST"))
        .and(path("/quarkdrive/token"))
        .and(body_partial_json(json!({ "code": "code-e2e-1" })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "message": "ok",
            "data": {
                "status": 200,
                "errno": 0,
                "access_token": "at-e2e-1",
                "refresh_token": "rt-e2e-1",
                "expires_in": 3600
            }
        })))
        .mount(&quark_mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/user"))
        .and(query_param("method", "user_info"))
        .and(query_param("access_token", "at-e2e-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "data": { "nickname": "E2EQuark" }
        })))
        .mount(&quark_mock)
        .await;

    // 2. Anonymous Share Resolution mocks (starting from fragment subdir fid)
    // /share/sharepage/token must be called only ONCE for the whole share resolution + save flow;
    // any extra call simulates Quark minting a different stoken that invalidates share_fid_token.
    Mock::given(method("POST"))
        .and(path("/1/clouddrive/share/sharepage/token"))
        .and(body_partial_json(
            json!({ "pwd_id": "qmovie1", "passcode": "8888" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "stoken": "st-e2e-1" }
        })))
        .up_to_n_times(1)
        .expect(1)
        .mount(&quark_mock)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/share/sharepage/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "stoken": "st-e2e-mismatched-2" }
        })))
        .expect(0)
        .mount(&quark_mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/share/sharepage/detail"))
        .and(query_param("pwd_id", "qmovie1"))
        .and(query_param("stoken", "st-e2e-1"))
        .and(query_param("pdir_fid", start_subdir_fid))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": {
                "list": [
                    {
                        "fid": "src_vid_1",
                        "file_name": "Inception.2010.1080p.mkv",
                        "size": 2048000,
                        "share_fid_token": "tok_vid_1",
                        "dir": false,
                        "file": true,
                        "md5": ""
                    },
                    {
                        "fid": "src_sub_1",
                        "file_name": "Inception.2010.1080p.zh.srt",
                        "size": 512,
                        "share_fid_token": "tok_sub_1",
                        "dir": false,
                        "file": true,
                        "md5": sub_md5
                    }
                ]
            },
            "metadata": { "_total": 2, "_size": 100, "_page": 1 }
        })))
        .mount(&quark_mock)
        .await;

    // 3. Web/PC Directory listing + mkdir + share save + task + rename + subtitle download mocks
    Mock::given(method("GET"))
        .and(path("/1/clouddrive/file/sort"))
        .and(query_param("pdir_fid", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": {
                "list": [
                    { "fid": "d_root_lib", "file_name": "QuarkMedia", "size": 0, "file": false, "dir": true }
                ]
            },
            "metadata": { "_total": 1 }
        })))
        .with_priority(1)
        .mount(&quark_mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/file/sort"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "list": [] },
            "metadata": { "_total": 0 }
        })))
        .with_priority(10)
        .mount(&quark_mock)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/file"))
        .respond_with(|req: &wiremock::Request| {
            let body: serde_json::Value = req.body_json().unwrap_or_default();
            let name = body["file_name"].as_str().unwrap_or("dir");
            ResponseTemplate::new(200).set_body_json(json!({
                "status": 200,
                "code": 0,
                "data": { "fid": format!("fid_{name}") }
            }))
        })
        .mount(&quark_mock)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/share/sharepage/save"))
        .and(body_partial_json(
            json!({ "fid_list": ["src_vid_1"], "fid_token_list": ["tok_vid_1"], "stoken": "st-e2e-1" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "task_id": "task_vid" }
        })))
        .mount(&quark_mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/task"))
        .and(query_param("task_id", "task_vid"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "status": 2, "save_as": { "save_as_top_fids": ["saved_vid_1"] } }
        })))
        .mount(&quark_mock)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/share/sharepage/save"))
        .and(body_partial_json(
            json!({ "fid_list": ["src_sub_1"], "fid_token_list": ["tok_sub_1"], "stoken": "st-e2e-1" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "task_id": "task_sub" }
        })))
        .mount(&quark_mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/task"))
        .and(query_param("task_id", "task_sub"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "status": 2, "save_as": { "save_as_top_fids": ["saved_sub_1"] } }
        })))
        .mount(&quark_mock)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/file/rename"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": {}
        })))
        .mount(&quark_mock)
        .await;

    let sub_dl_url = format!("{}/cdn/saved_sub_1.srt", quark_mock.uri());
    Mock::given(method("POST"))
        .and(path("/1/clouddrive/file/download"))
        .and(body_partial_json(json!({ "fids": ["saved_sub_1"] })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": [{ "fid": "saved_sub_1", "download_url": sub_dl_url }]
        })))
        .mount(&quark_mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/cdn/saved_sub_1.srt"))
        .and(header("cookie", "uid=q1; __puus=init_puus"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("1\n00:00:01,000 --> 00:00:02,000\nInception\n"),
        )
        .mount(&quark_mock)
        .await;

    // 4. TV OpenAPI 302 playback mock (prefers method=streaming raw stream and must be hit only ONCE across different player UAs!)
    let expires_ts = Utc::now().timestamp() + 3600;
    let direct_play_url = format!(
        "https://video-play-p-zb.drive.quark.cn/direct/saved_vid_1.mkv?Expires={expires_ts}"
    );
    Mock::given(method("GET"))
        .and(path("/file"))
        .and(query_param("method", "streaming"))
        .and(query_param("fid", "saved_vid_1"))
        .and(query_param("access_token", "at-e2e-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "data": {
                "video_info": [
                    {
                        "resolution": "super",
                        "format": "matroska,webm",
                        "trans_status": "raw",
                        "accessable": 1,
                        "size": 2048000,
                        "url": direct_play_url
                    }
                ]
            }
        })))
        .expect(1)
        .mount(&quark_mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/file"))
        .and(query_param("method", "download"))
        .and(query_param("fid", "saved_vid_1"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&quark_mock)
        .await;

    let endpoints = EndpointOverrides {
        tmdb_base_url: Some(tmdb_mock.uri()),
        quark_web_api_base: Some(quark_mock.uri()),
        quark_tv_api_base: Some(quark_mock.uri()),
        quark_tv_auth_server_base: Some(format!("{}/quarkdrive", quark_mock.uri())),
        ..Default::default()
    };

    let (client, console_base, trigger_tx, server_task) =
        start_quark_server(&data_dir, endpoints, console_port).await;

    // Step A: Before TV QR auth, auth status reports has_cookie=true & unauthorized; test_connection fails with TV QR guidance
    let initial_status: serde_json::Value = client
        .get(format!("{console_base}/api/drives/quark-main/auth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(initial_status["status"], "unauthorized");
    assert_eq!(initial_status["has_cookie"], true);

    let half_test = client
        .post(format!("{console_base}/api/drives/quark-main/auth/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(half_test.status(), reqwest::StatusCode::BAD_REQUEST);
    let half_body: serde_json::Value = half_test.json().await.unwrap();
    assert!(half_body["error"].as_str().unwrap().contains("TV 扫码授权"));

    // Step B: Complete Web QR auth & verify both channels
    let qr_start: serde_json::Value = client
        .post(format!("{console_base}/api/drives/quark-main/auth/qrcode"))
        .json(&json!({ "openapi_only": true }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        qr_start["qrcode_image"],
        "data:image/jpeg;base64,QUJDREVGRw=="
    );
    let session_id = qr_start["session_id"].as_str().unwrap();

    let qr_poll: serde_json::Value = client
        .get(format!(
            "{console_base}/api/drives/quark-main/auth/qrcode/{session_id}"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(qr_poll["status"], "confirmed");
    assert_eq!(qr_poll["has_cookie"], true);
    assert_eq!(qr_poll["drive_auth"]["status"], "authorized");

    let verify_resp = client
        .post(format!("{console_base}/api/drives/quark-main/auth/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(verify_resp.status(), reqwest::StatusCode::OK);

    // Step C: Import Quark share link with fragment subdir
    let share_url =
        format!("https://pan.quark.cn/s/qmovie1?pwd=8888#/list/share/{start_subdir_fid}-Movies");
    let import_resp = client
        .post(format!("{console_base}/api/shares/import"))
        .json(&json!({ "url": share_url }))
        .send()
        .await
        .unwrap();
    assert_eq!(import_resp.status(), reqwest::StatusCode::OK);
    let import_json: serde_json::Value = import_resp.json().await.unwrap();
    assert_eq!(import_json["status"], "succeeded", "{import_json}");

    let imports_page: serde_json::Value = client
        .get(format!(
            "{console_base}/api/imports?source_kind=quark&limit=10"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let import_records = imports_page["items"].as_array().unwrap();
    assert_eq!(import_records.len(), 1);
    assert_eq!(import_records[0]["source_kind"], "quark");
    assert_eq!(import_records[0]["status"], "succeeded");

    // Verify File Index recorded ONLY the subtitle with valid MD5 (skipped hashless video)
    let file_search: serde_json::Value = client
        .get(format!("{console_base}/api/files?q=Inception&limit=20"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let indexed_items = file_search["items"].as_array().unwrap();
    assert_eq!(indexed_items.len(), 1);
    assert_eq!(indexed_items[0]["hash_value"], sub_md5);

    // Verify DB binding & .strm playback URL
    let db = bigbrother::connect_db(data_dir.path().join("db").to_str().unwrap())
        .await
        .unwrap();
    let repo = SeaOrmMediaLibraryRepository::new(db);
    let library_files = repo
        .find_media_library_files(MediaType::Movie, 27205, None, None)
        .await
        .unwrap();
    let video = library_files
        .iter()
        .find(|f| f.library_file.file_role == bigbrother_domain::library::LibraryFileRole::Video)
        .expect("video library file expected");
    assert_eq!(video.drive_file.drive_id, "quark-main");
    assert_eq!(video.drive_file.remote_file_id, "saved_vid_1");
    assert_eq!(video.drive_file.hash, None);

    let strm_path = local_dir
        .join(&video.library_file.logical_rel_path)
        .with_extension("strm");
    let strm_url = fs::read_to_string(&strm_path).unwrap();
    assert!(
        strm_url
            .trim()
            .ends_with(&format!("?media_file_id={}", video.library_file.id)),
        "unexpected strm url: {strm_url}"
    );

    // Step D: 302 playback without UA scoping (two distinct player UAs hit cache after 1 TV call)
    let no_redirect = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    for ua in ["Infuse/8.0", "Emby/4.8"] {
        let play_resp = no_redirect
            .get(strm_url.trim())
            .header("User-Agent", ua)
            .send()
            .await
            .unwrap();
        assert_eq!(play_resp.status(), reqwest::StatusCode::FOUND);
        assert_eq!(
            play_resp
                .headers()
                .get("location")
                .unwrap()
                .to_str()
                .unwrap(),
            direct_play_url
        );
    }

    stop_quark_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn cli_auth_quark_completes_qr_flow_and_verifies_connection() {
    let data_dir = TempQuarkDataDir::new();
    let quark_mock = MockServer::start().await;

    data_dir.write_config(&format!(
        r#"
drives:
  - id: "quark-cli"
    name: "夸克 CLI"
    provider: quark
    enabled: true
    priority: 100
    remote_path: "/Quark"
    tv_auth_server_base_url: "{}/quarkdrive"
"#,
        quark_mock.uri()
    ));

    Mock::given(method("GET"))
        .and(path("/oauth/authorize"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "qr_data": "QUJDREVGRw==",
            "query_token": "qt-cli-1"
        })))
        .mount(&quark_mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/oauth/code"))
        .and(query_param("query_token", "qt-cli-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "code": "code-cli-1"
        })))
        .mount(&quark_mock)
        .await;

    Mock::given(method("POST"))
        .and(path("/quarkdrive/token"))
        .and(body_partial_json(json!({ "code": "code-cli-1" })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "message": "ok",
            "data": {
                "status": 200,
                "errno": 0,
                "access_token": "at-cli-1",
                "refresh_token": "rt-cli-1",
                "expires_in": 3600
            }
        })))
        .mount(&quark_mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/user"))
        .and(query_param("method", "user_info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "data": { "nickname": "CliUser" }
        })))
        .mount(&quark_mock)
        .await;

    Mock::given(method("GET"))
        .and(path("/file"))
        .and(query_param("method", "list"))
        .and(query_param("parent_fid", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "data": { "total_count": 0, "files": [] }
        })))
        .mount(&quark_mock)
        .await;

    bigbrother::run_auth_quark_with_endpoints(
        data_dir.path().to_str().unwrap(),
        Some("quark-cli"),
        Duration::from_millis(0),
        EndpointOverrides {
            quark_web_api_base: Some(quark_mock.uri()),
            quark_tv_api_base: Some(quark_mock.uri()),
            quark_tv_auth_server_base: Some(format!("{}/quarkdrive", quark_mock.uri())),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    assert!(
        data_dir
            .path()
            .join("cache/drives/quark-cli/tv_token.json")
            .exists()
    );
    assert!(
        data_dir
            .path()
            .join("cache/drives/quark-cli/quark_qr.jpg")
            .exists()
    );
}
