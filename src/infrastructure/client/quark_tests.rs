use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use base64::Engine;
use reqwest::StatusCode;
use serde_json::json;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_partial_json, header, header_exists, method, path, query_param},
};

use super::{
    QuarkBaseUrls, QuarkDriveClient, QuarkQrSessionOutcome, QuarkShareClient, TV_TOKEN_CACHE_FILE,
    WEB_SESSION_CACHE_FILE, decode_valid_md5, encode_share_file_token,
    models::{
        map_http_status_error, map_web_api_error, map_web_http_status_error, md5_hex,
        merge_cookie_value,
    },
};
use crate::infrastructure::client::RequestError;

struct TempCacheDir {
    path: PathBuf,
}

impl TempCacheDir {
    fn new() -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "bigbrother-quark-client-test-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn as_str(&self) -> &str {
        self.path.to_str().unwrap()
    }
}

impl Drop for TempCacheDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn mock_bases(server: &MockServer) -> QuarkBaseUrls {
    QuarkBaseUrls {
        web_api_base: server.uri(),
        tv_api_base: server.uri(),
        tv_auth_server_base: format!("{}/quarkdrive", server.uri()),
    }
}

#[test]
fn md5_hex_matches_rfc1321_vectors() {
    assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
    assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
    assert_eq!(
        md5_hex(b"message digest"),
        "f96b697d7cb7938d525a2f31aaf161d0"
    );
}

#[test]
fn decode_valid_md5_accepts_hex_and_16byte_base64_and_rejects_junk() {
    assert_eq!(
        decode_valid_md5(Some("ABCDEF0123456789ABCDEF0123456789")),
        Some("abcdef0123456789abcdef0123456789".to_owned())
    );
    let raw = [
        0xff, 0xd9, 0xa9, 0xbc, 0x76, 0x16, 0x54, 0x0f, 0xcd, 0x74, 0x1a, 0xfe, 0xe2, 0x23, 0xa1,
        0x2b,
    ];
    let b64 = base64::engine::general_purpose::STANDARD.encode(raw);
    assert_eq!(
        decode_valid_md5(Some(&b64)),
        Some("ffd9a9bc7616540fcd741afee223a12b".to_owned())
    );
    assert_eq!(decode_valid_md5(Some("")), None);
    assert_eq!(decode_valid_md5(Some("not-an-md5")), None);
    assert_eq!(decode_valid_md5(None), None);
}

#[test]
fn merge_cookie_value_replaces_or_appends_puus() {
    assert_eq!(
        merge_cookie_value("a=1; __puus=old; b=2", "__puus", "new"),
        "a=1; __puus=new; b=2"
    );
    assert_eq!(
        merge_cookie_value("a=1; b=2", "__puus", "fresh"),
        "a=1; b=2; __puus=fresh"
    );
}

#[tokio::test]
async fn anonymous_share_client_resolves_token_pages_and_share_cancelled() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/share/sharepage/token"))
        .and(header("origin", "https://pan.quark.cn"))
        .and(header("referer", "https://pan.quark.cn/"))
        .and(body_partial_json(
            json!({ "pwd_id": "abc123", "passcode": "1234" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "stoken": "st-token-1" }
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/share/sharepage/detail"))
        .and(query_param("pwd_id", "abc123"))
        .and(query_param("stoken", "st-token-1"))
        .and(query_param("pdir_fid", "0"))
        .and(query_param("_page", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": {
                "list": [
                    {
                        "fid": "dir001",
                        "file_name": "Season &amp; 01",
                        "size": 0,
                        "share_fid_token": "tok-dir",
                        "dir": true,
                        "file": false
                    },
                    {
                        "fid": "file001",
                        "file_name": "Inception.2010.mkv",
                        "size": 4096,
                        "share_fid_token": "tok-file-1",
                        "dir": false,
                        "file": true,
                        "md5": ""
                    }
                ]
            },
            "metadata": { "_total": 2, "_size": 100, "_page": 1 }
        })))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/share/sharepage/token"))
        .and(body_partial_json(json!({ "pwd_id": "cancelled" })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 404,
            "code": 41012,
            "message": "share cancelled"
        })))
        .mount(&server)
        .await;

    let client = QuarkShareClient::new(&server.uri());
    let stoken = client.get_share_stoken("abc123", "1234").await.unwrap();
    assert_eq!(stoken, "st-token-1");

    let entries = client
        .list_share_files("abc123", "1234", &stoken, "0")
        .await
        .unwrap();
    assert_eq!(entries.len(), 2);
    assert!(entries[0].is_dir);
    assert_eq!(entries[0].file_name, "Season & 01");
    assert!(!entries[1].is_dir);
    assert_eq!(entries[1].fid, "file001");
    assert_eq!(entries[1].share_fid_token, "tok-file-1");
    assert_eq!(entries[1].md5, None);

    let err = client.get_share_stoken("cancelled", "").await.unwrap_err();
    assert!(matches!(err, RequestError::ShareCancelled(_)));
}

#[tokio::test]
async fn web_client_rotates_puus_persists_web_session_and_handles_crud_and_share_save() {
    let server = MockServer::start().await;
    let cache_dir = TempCacheDir::new();

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/file/sort"))
        .and(query_param("pdir_fid", "0"))
        .and(header("cookie", "uid=1; __puus=old_puus"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("set-cookie", "__puus=rotated_puus; Path=/; HttpOnly")
                .set_body_json(json!({
                    "status": 200,
                    "code": 0,
                    "data": {
                        "list": [
                            { "fid": "d1", "file_name": "Movies", "size": 0, "file": false, "dir": true },
                            { "fid": "f1", "file_name": "Demo.mkv", "size": 1000, "file": true, "dir": false }
                        ]
                    },
                    "metadata": { "_total": 2, "_size": 100, "_page": 1 }
                })),
        )
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/file"))
        .and(header("cookie", "uid=1; __puus=rotated_puus"))
        .and(body_partial_json(
            json!({ "pdir_fid": "0", "file_name": "NewDir" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "fid": "new_dir_fid" }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/file"))
        .and(body_partial_json(json!({ "file_name": "ConflictDir" })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 400,
            "code": 23008,
            "message": "file is doloading[同名冲突]"
        })))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/file/rename"))
        .and(body_partial_json(
            json!({ "fid": "saved_fid_1", "file_name": "Renamed.mkv" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": {}
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/file/delete"))
        .and(body_partial_json(
            json!({ "action_type": 1, "filelist": ["saved_fid_1"] }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "finish": true, "task_id": "" }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/share/sharepage/token"))
        .and(body_partial_json(
            json!({ "pwd_id": "share99", "passcode": "pass" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "stoken": "st-99" }
        })))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/share/sharepage/save"))
        .and(body_partial_json(json!({
            "fid_list": ["src_fid"],
            "fid_token_list": ["src_tok"],
            "to_pdir_fid": "new_dir_fid",
            "pwd_id": "share99",
            "stoken": "st-99"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "task_id": "task-42" }
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/task"))
        .and(query_param("task_id", "task-42"))
        .and(query_param("retry_index", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "status": 1 }
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/task"))
        .and(query_param("task_id", "task-42"))
        .and(query_param("retry_index", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": {
                "status": 2,
                "save_as": { "save_as_top_fids": ["saved_fid_1"] }
            }
        })))
        .mount(&server)
        .await;

    let download_url = format!("{}/cdn/sub.srt", server.uri());
    Mock::given(method("POST"))
        .and(path("/1/clouddrive/file/download"))
        .and(body_partial_json(json!({ "fids": ["sub_fid"] })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": [{ "fid": "sub_fid", "download_url": download_url }]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/cdn/sub.srt"))
        .and(header("cookie", "uid=1; __puus=rotated_puus"))
        .and(header("referer", "https://pan.quark.cn/"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string("1\n00:00:01,000 --> 00:00:02,000\nHi\n"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let client = QuarkDriveClient::new(
        "uid=1; __puus=old_puus",
        "",
        "",
        cache_dir.as_str(),
        mock_bases(&server),
    )
    .with_task_poll_interval(Duration::from_millis(5));

    let root = client.list_files("0").await.unwrap();
    assert_eq!(root.len(), 2);
    assert!(cache_dir.path.join(WEB_SESSION_CACHE_FILE).exists());
    assert_eq!(
        client.effective_cookie().await.as_deref(),
        Some("uid=1; __puus=rotated_puus")
    );

    let dir_id = client.mkdir("0", "NewDir").await.unwrap();
    assert_eq!(dir_id, "new_dir_fid");

    let conflict = client.mkdir("0", "ConflictDir").await.unwrap_err();
    assert!(matches!(conflict, RequestError::AlreadyExists));

    let saved_fid = client
        .save_share_file("share99", "pass", "src_fid", "src_tok", &dir_id)
        .await
        .unwrap();
    assert_eq!(saved_fid, "saved_fid_1");

    client.rename(&saved_fid, "Renamed.mkv").await.unwrap();
    client.trash_files(&[saved_fid]).await.unwrap();

    let sub_path = cache_dir.path.join("downloaded.srt");
    client
        .download_file_to_path("sub_fid", sub_path.to_str().unwrap())
        .await
        .unwrap();
    assert!(fs::read_to_string(&sub_path).unwrap().contains("Hi"));

    // Updating config cookie invalidates old rotated web_session.json
    let reloaded = QuarkDriveClient::new(
        "uid=2; __puus=brand_new",
        "",
        "",
        cache_dir.as_str(),
        mock_bases(&server),
    );
    assert_eq!(
        reloaded.effective_cookie().await.as_deref(),
        Some("uid=2; __puus=brand_new")
    );
}

#[tokio::test]
async fn tv_qr_auth_refresh_302_download_and_half_authorized_isolation() {
    let server = MockServer::start().await;
    let cache_dir = TempCacheDir::new();

    Mock::given(method("GET"))
        .and(path("/oauth/authorize"))
        .and(header_exists("x-pan-tm"))
        .and(header_exists("x-pan-token"))
        .and(header_exists("x-pan-client-id"))
        .and(query_param("qrcode", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "qr_data": "QUJDREVGRw==",
            "query_token": "qt-1"
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/oauth/code"))
        .and(query_param("query_token", "qt-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "code": "auth-code-1"
        })))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/quarkdrive/token"))
        .and(body_partial_json(json!({ "code": "auth-code-1" })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "message": "ok",
            "data": {
                "status": 200,
                "errno": 0,
                "access_token": "tv-access-1",
                "refresh_token": "tv-refresh-1",
                "expires_in": 3600
            }
        })))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/quarkdrive/token"))
        .and(body_partial_json(
            json!({ "refresh_token": "tv-refresh-1" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "message": "ok",
            "data": {
                "status": 200,
                "errno": 0,
                "access_token": "tv-access-2",
                "refresh_token": "tv-refresh-2",
                "expires_in": 7200
            }
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/user"))
        .and(query_param("method", "user_info"))
        .and(query_param("access_token", "tv-access-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "data": { "nickname": "QuarkTester" }
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/file"))
        .and(query_param("method", "list"))
        .and(query_param("parent_fid", "0"))
        .and(query_param("access_token", "tv-access-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "data": {
                "total_count": 1,
                "files": [
                    { "fid": "tv_f1", "parent_fid": "0", "filename": "Movie.mkv", "size": 999, "isdir": 0 }
                ]
            }
        })))
        .mount(&server)
        .await;

    // First download call returns token-invalid -> auto refresh -> second call succeeds
    Mock::given(method("GET"))
        .and(path("/file"))
        .and(query_param("method", "download"))
        .and(query_param("fid", "tv_f1"))
        .and(query_param("access_token", "tv-access-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": -1,
            "errno": 10001,
            "error_info": "invalid access token"
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/file"))
        .and(query_param("method", "download"))
        .and(query_param("fid", "tv_f1"))
        .and(query_param("access_token", "tv-access-2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "data": {
                "fid": "tv_f1",
                "file_name": "Movie.mkv",
                "size": 999,
                "download_url": "https://cdn.quark.cn/direct/Movie.mkv?Expires=1900000000"
            }
        })))
        .mount(&server)
        .await;

    // TV-token-only client (no cookie)
    let client = QuarkDriveClient::new("", "", "", cache_dir.as_str(), mock_bases(&server));
    assert!(!client.has_cookie_sync());

    let qr = client.start_qr_session().await.unwrap();
    assert_eq!(qr.qrcode_data_url, "data:image/jpeg;base64,QUJDREVGRw==");

    let polled = client.poll_qr_session(&qr.session_id).await.unwrap();
    assert_eq!(
        polled,
        QuarkQrSessionOutcome::Confirmed { has_cookie: false }
    );
    assert!(cache_dir.path.join(TV_TOKEN_CACHE_FILE).exists());

    let info = client.tv_user_info().await.unwrap();
    assert_eq!(info.nickname, "QuarkTester");

    // Listing falls back to TV OpenAPI when cookie is absent
    let tv_files = client.list_files("0").await.unwrap();
    assert_eq!(tv_files.len(), 1);
    assert_eq!(tv_files[0].fid, "tv_f1");

    // Write operations fail with actionable cookie error
    let mkdir_err = client.mkdir("0", "Blocked").await.unwrap_err();
    assert!(matches!(mkdir_err, RequestError::BadRequest(_)));
    assert!(mkdir_err.to_string().contains("Cookie"));

    // Download URL triggers auto-refresh on errno 10001 and returns header-free 302 URL
    let dl = client.get_tv_download_url("tv_f1").await.unwrap();
    assert_eq!(
        dl,
        "https://cdn.quark.cn/direct/Movie.mkv?Expires=1900000000"
    );

    // Redaction hides sensitive tokens
    let redacted = client
        .redact_sensitive("failed access_token=tv-access-2 refresh=tv-refresh-2")
        .await;
    assert!(!redacted.contains("tv-access-2"));
    assert!(!redacted.contains("tv-refresh-2"));

    // clear_token_cache removes both cache files
    client.clear_token_cache().await.unwrap();
    assert!(!cache_dir.path.join(TV_TOKEN_CACHE_FILE).exists());
}

#[tokio::test]
async fn superseded_cookie_snapshot_cannot_overwrite_or_delete_new_web_session_cache() {
    let server = MockServer::start().await;
    let cache_dir = TempCacheDir::new();

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/file/sort"))
        .and(header("cookie", "uid=new; __puus=new1"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("set-cookie", "__puus=new2; Path=/")
                .set_body_json(json!({
                    "status": 200,
                    "code": 0,
                    "data": { "list": [] },
                    "metadata": { "_total": 0 }
                })),
        )
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/file/sort"))
        .and(header("cookie", "uid=old; __puus=old1"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("set-cookie", "__puus=stale_puus; Path=/")
                .set_body_json(json!({
                    "status": 401,
                    "code": 31001,
                    "message": "expired"
                })),
        )
        .mount(&server)
        .await;

    let old_client = QuarkDriveClient::new(
        "uid=old; __puus=old1",
        "",
        "",
        cache_dir.as_str(),
        mock_bases(&server),
    );
    let new_client = old_client.clone_with_cookie("uid=new; __puus=new1");

    // New snapshot rotates and writes web_session.json
    new_client.list_files_web("0").await.unwrap();
    let web_cache = cache_dir.path.join(WEB_SESSION_CACHE_FILE);
    assert!(fs::read_to_string(&web_cache).unwrap().contains("new2"));

    // In-flight request on old snapshot gets Set-Cookie + 401: must NOT touch disk web_session.json
    let err = old_client.list_files_web("0").await.unwrap_err();
    assert!(matches!(err, RequestError::Unauthorized));
    let persisted = fs::read_to_string(&web_cache).unwrap();
    assert!(persisted.contains("uid=new; __puus=new2"), "{persisted}");
}

#[tokio::test]
async fn qr_poll_handles_http_400_unconfirmed_waiting_expired_and_fatal_errors() {
    let server = MockServer::start().await;
    let cache_dir = TempCacheDir::new();

    Mock::given(method("GET"))
        .and(path("/oauth/authorize"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "qr_data": "QUJDREVGRw==",
            "query_token": "qt-wait"
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    // First poll returns real-world HTTP 400 + errno 11003 ("用户未确认授权")
    Mock::given(method("GET"))
        .and(path("/oauth/code"))
        .and(query_param("query_token", "qt-wait"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "status": -1,
            "errno": 11003,
            "error_info": "用户未确认授权",
            "req_id": "req-wait-1"
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    // Second poll returns HTTP 200 with authorization code
    Mock::given(method("GET"))
        .and(path("/oauth/code"))
        .and(query_param("query_token", "qt-wait"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "code": "auth-code-after-wait"
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/quarkdrive/token"))
        .and(body_partial_json(json!({ "code": "auth-code-after-wait" })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "message": "ok",
            "data": {
                "status": 200,
                "errno": 0,
                "access_token": "tv-access-wait",
                "refresh_token": "tv-refresh-wait",
                "expires_in": 3600
            }
        })))
        .mount(&server)
        .await;

    let client = QuarkDriveClient::new("", "", "", cache_dir.as_str(), mock_bases(&server));
    let qr = client.start_qr_session().await.unwrap();

    assert_eq!(
        client.poll_qr_session(&qr.session_id).await.unwrap(),
        QuarkQrSessionOutcome::Waiting
    );
    assert_eq!(
        client.poll_qr_session(&qr.session_id).await.unwrap(),
        QuarkQrSessionOutcome::Confirmed { has_cookie: false }
    );

    // HTTP 400 with expired error_info transitions cleanly to Expired
    Mock::given(method("GET"))
        .and(path("/oauth/authorize"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "qr_data": "QUJDREVGRw==",
            "query_token": "qt-expired"
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/oauth/code"))
        .and(query_param("query_token", "qt-expired"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "status": -1,
            "errno": 11004,
            "error_info": "二维码已过期",
            "req_id": "req-exp-1"
        })))
        .mount(&server)
        .await;

    let qr_exp = client.start_qr_session().await.unwrap();
    assert_eq!(
        client.poll_qr_session(&qr_exp.session_id).await.unwrap(),
        QuarkQrSessionOutcome::Expired
    );

    // HTTP 400 with non-waiting fatal errno surfaces an error instead of looping as Waiting
    Mock::given(method("GET"))
        .and(path("/oauth/authorize"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "qr_data": "QUJDREVGRw==",
            "query_token": "qt-fatal"
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/oauth/code"))
        .and(query_param("query_token", "qt-fatal"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "status": -1,
            "errno": 10002,
            "error_info": "invalid sign",
            "req_id": "req-fatal-1"
        })))
        .mount(&server)
        .await;

    let qr_fatal = client.start_qr_session().await.unwrap();
    let err = client
        .poll_qr_session(&qr_fatal.session_id)
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("invalid sign") && err.to_string().contains("10002"),
        "unexpected error: {err}"
    );
}

#[tokio::test]
async fn web_api_403_share_token_error_preserves_details_and_does_not_invalidate_cookie() {
    let server = MockServer::start().await;
    let cache_dir = TempCacheDir::new();

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/file/sort"))
        .and(query_param("pdir_fid", "0"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("set-cookie", "__puus=rotated_ok; Path=/")
                .set_body_json(json!({
                    "status": 200,
                    "code": 0,
                    "data": { "list": [] },
                    "metadata": { "_total": 0 }
                })),
        )
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/share/sharepage/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "stoken": "st-mismatch" }
        })))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/share/sharepage/save"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({
            "status": 403,
            "code": 41020,
            "message": "转存文件token校验异常[src_fid token校验异常]"
        })))
        .mount(&server)
        .await;

    let client = QuarkDriveClient::new(
        "uid=1; __puus=init_puus",
        "",
        "",
        cache_dir.as_str(),
        mock_bases(&server),
    );
    client.list_files_web("0").await.unwrap();
    let web_cache = cache_dir.path.join(WEB_SESSION_CACHE_FILE);
    assert!(web_cache.exists());

    let err = client
        .save_share_file("pwd1", "", "src_fid", "stale_tok", "0")
        .await
        .unwrap_err();
    assert!(
        !matches!(err, RequestError::Unauthorized),
        "code 41020 must not be misclassified as Unauthorized: {err}"
    );
    assert!(
        err.to_string().contains("41020") && err.to_string().contains("转存文件token校验异常"),
        "expected upstream 41020 context in error: {err}"
    );
    assert!(client.has_cookie_sync());
    assert_eq!(
        client.effective_cookie().await.as_deref(),
        Some("uid=1; __puus=rotated_ok")
    );
    assert!(
        web_cache.exists(),
        "valid web_session.json must survive 403/41020 share token error"
    );
}

#[tokio::test]
async fn verify_web_root_restores_invalidated_cookie_and_persists_rotated_puus() {
    let server = MockServer::start().await;
    let cache_dir = TempCacheDir::new();

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/file/sort"))
        .and(query_param("pdir_fid", "0"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "status": 401,
            "code": 31001,
            "message": "require login [guest]"
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/file/sort"))
        .and(query_param("pdir_fid", "0"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("set-cookie", "__puus=healed_puus; Path=/")
                .set_body_json(json!({
                    "status": 200,
                    "code": 0,
                    "data": { "list": [] },
                    "metadata": { "_total": 0 }
                })),
        )
        .mount(&server)
        .await;

    let client = QuarkDriveClient::new(
        "uid=1; __puus=init_puus",
        "",
        "",
        cache_dir.as_str(),
        mock_bases(&server),
    );
    let err = client.list_files_web("0").await.unwrap_err();
    assert!(matches!(err, RequestError::Unauthorized));
    assert!(!client.has_cookie_sync());

    client.verify_web_root().await.unwrap();
    assert!(client.has_cookie_sync());
    assert_eq!(
        client.effective_cookie().await.as_deref(),
        Some("uid=1; __puus=healed_puus")
    );
    let web_cache = cache_dir.path.join(WEB_SESSION_CACHE_FILE);
    assert!(
        fs::read_to_string(&web_cache)
            .unwrap()
            .contains("healed_puus")
    );
}

#[tokio::test]
async fn save_share_file_reuses_paired_stoken_and_refreshes_on_41020_with_pdir_fid() {
    let server = MockServer::start().await;
    let cache_dir = TempCacheDir::new();

    // First save uses paired st-1/tok-1 without calling /share/sharepage/token at all
    Mock::given(method("POST"))
        .and(path("/1/clouddrive/share/sharepage/save"))
        .and(body_partial_json(json!({
            "fid_list": ["src_ok"],
            "fid_token_list": ["tok-1"],
            "stoken": "st-1"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "task_id": "task-ok" }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/task"))
        .and(query_param("task_id", "task-ok"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "status": 2, "save_as": { "save_as_top_fids": ["saved_ok"] } }
        })))
        .expect(1)
        .mount(&server)
        .await;

    // Expired st-old returns 403/41020 -> refreshes stoken + detail -> retries save with fresh pair
    Mock::given(method("POST"))
        .and(path("/1/clouddrive/share/sharepage/save"))
        .and(body_partial_json(json!({
            "fid_list": ["src_retry"],
            "fid_token_list": ["tok-old"],
            "stoken": "st-old"
        })))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({
            "status": 403,
            "code": 41020,
            "message": "转存文件token校验异常[src_retry token校验异常]"
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/share/sharepage/token"))
        .and(body_partial_json(
            json!({ "pwd_id": "pwd1", "passcode": "8888" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "stoken": "st-fresh" }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/share/sharepage/detail"))
        .and(query_param("pwd_id", "pwd1"))
        .and(query_param("stoken", "st-fresh"))
        .and(query_param("pdir_fid", "dir_parent_1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": {
                "list": [{
                    "fid": "src_retry",
                    "file_name": "Ep01.mp4",
                    "size": 1000,
                    "share_fid_token": "tok-fresh",
                    "dir": false,
                    "file": true
                }]
            },
            "metadata": { "_total": 1 }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/1/clouddrive/share/sharepage/save"))
        .and(body_partial_json(json!({
            "fid_list": ["src_retry"],
            "fid_token_list": ["tok-fresh"],
            "stoken": "st-fresh"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "task_id": "task-retry-ok" }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/1/clouddrive/task"))
        .and(query_param("task_id", "task-retry-ok"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "code": 0,
            "data": { "status": 2, "save_as": { "save_as_top_fids": ["saved_retry_ok"] } }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let client = QuarkDriveClient::new(
        "uid=1; __puus=ok",
        "",
        "",
        cache_dir.as_str(),
        mock_bases(&server),
    )
    .with_task_poll_interval(Duration::from_millis(5));

    let paired_ok = encode_share_file_token("st-1", "tok-1", Some("dir_parent_1")).unwrap();
    let saved_ok = client
        .save_share_file("pwd1", "8888", "src_ok", &paired_ok, "0")
        .await
        .unwrap();
    assert_eq!(saved_ok, "saved_ok");

    let paired_stale = encode_share_file_token("st-old", "tok-old", Some("dir_parent_1")).unwrap();
    let saved_retry = client
        .save_share_file("pwd1", "8888", "src_retry", &paired_stale, "0")
        .await
        .unwrap();
    assert_eq!(saved_retry, "saved_retry_ok");
    server.verify().await;
}

#[test]
fn quark_403_classification_distinguishes_business_errors_from_login_errors() {
    let business_403 = map_web_api_error(
        403,
        41020,
        "转存文件token校验异常[fid token校验异常]",
        "/share/sharepage/save",
    );
    assert!(matches!(business_403, RequestError::Other(ref msg) if msg.contains("41020")));

    let auth_403_msg = map_web_api_error(403, 0, "require login", "/file/sort");
    assert!(matches!(auth_403_msg, RequestError::Unauthorized));

    let auth_code = map_web_api_error(200, 31001, "require login", "/file/sort");
    assert!(matches!(auth_code, RequestError::Unauthorized));

    let raw_403 = map_web_http_status_error(
        StatusCode::FORBIDDEN,
        "https://drive-pc.quark.cn/1/clouddrive/share/sharepage/save",
        "Forbidden by gateway",
        &[],
    );
    assert!(matches!(raw_403, RequestError::Other(ref msg) if msg.contains("http 403")));

    let raw_403_login = map_web_http_status_error(
        StatusCode::FORBIDDEN,
        "https://drive-pc.quark.cn/1/clouddrive/file/sort",
        "未登录，请重新登录",
        &[],
    );
    assert!(matches!(raw_403_login, RequestError::Unauthorized));

    let tv_403 = map_http_status_error(
        StatusCode::FORBIDDEN,
        "http://api.extscreen.com/quarkdrive/token",
        "invalid refresh_token",
        &[],
    );
    assert!(matches!(tv_403, RequestError::Unauthorized));
}

#[tokio::test]
async fn tv_playback_url_prefers_raw_streaming_and_falls_back_to_download() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/quarkdrive/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "message": "ok",
            "data": {
                "status": 200,
                "errno": 0,
                "access_token": "tv-access-play",
                "refresh_token": "tv-refresh-play",
                "expires_in": 3600
            }
        })))
        .mount(&server)
        .await;

    // 1. Streaming returns raw direct stream + transcoded m3u8 + inaccessible raw stream -> picks accessible raw direct URL without calling download
    Mock::given(method("GET"))
        .and(path("/file"))
        .and(query_param("method", "streaming"))
        .and(query_param("fid", "fid_raw"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "data": {
                "video_info": [
                    {
                        "resolution": "4k",
                        "format": "mov,mp4",
                        "trans_status": "raw",
                        "accessable": 0,
                        "size": 9_000_000,
                        "url": "https://video-play-p-zb.drive.quark.cn/blocked.mp4"
                    },
                    {
                        "resolution": "super",
                        "format": "mov,mp4,m4a,3gp,3g2,mj2",
                        "trans_status": "raw",
                        "accessable": 1,
                        "size": 1_316_928_735,
                        "url": "https://video-play-p-zb.drive.quark.cn/raw.mp4?sp=332&auth_key=1900000000-0-0-abc"
                    },
                    {
                        "resolution": "high",
                        "format": "m3u8",
                        "trans_status": "success",
                        "accessable": 1,
                        "size": 63_296_000,
                        "url": "https://video-play-hp-zb.drive.quark.cn/transcoded.m3u8"
                    }
                ]
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/file"))
        .and(query_param("method", "download"))
        .and(query_param("fid", "fid_raw"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;

    // 2. Streaming returns only transcoded m3u8 (no raw direct stream) -> falls back to method=download
    Mock::given(method("GET"))
        .and(path("/file"))
        .and(query_param("method", "streaming"))
        .and(query_param("fid", "fid_m3u8_only"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "data": {
                "video_info": [
                    {
                        "resolution": "high",
                        "format": "m3u8",
                        "trans_status": "raw",
                        "accessable": 1,
                        "size": 100,
                        "url": "https://video-play-hp-zb.drive.quark.cn/fake.m3u8?sp=100"
                    },
                    {
                        "resolution": "low",
                        "format": "mp4",
                        "trans_status": "success",
                        "accessable": 1,
                        "size": 200,
                        "url": "https://video-play-p-zb.drive.quark.cn/transcoded.mp4"
                    }
                ]
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/file"))
        .and(query_param("method", "download"))
        .and(query_param("fid", "fid_m3u8_only"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "data": {
                "download_url": "https://dl-c-zb-u.drive.quark.cn/fallback.mkv?Expires=1900000000"
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    // 3. Streaming fails with business error (e.g. non-video file) -> falls back to method=download
    Mock::given(method("GET"))
        .and(path("/file"))
        .and(query_param("method", "streaming"))
        .and(query_param("fid", "fid_non_video"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 400,
            "errno": 41008,
            "error_info": "not a video file"
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/file"))
        .and(query_param("method", "download"))
        .and(query_param("fid", "fid_non_video"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "data": {
                "download_url": "https://dl-c-zb-u.drive.quark.cn/subtitle.srt?Expires=1900000000"
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let client = QuarkDriveClient::new("", "tv-refresh-play", "dev-1", "", mock_bases(&server));

    assert_eq!(
        client.get_tv_playback_url("fid_raw").await.unwrap(),
        "https://video-play-p-zb.drive.quark.cn/raw.mp4?sp=332&auth_key=1900000000-0-0-abc"
    );
    assert_eq!(
        client.get_tv_playback_url("fid_m3u8_only").await.unwrap(),
        "https://dl-c-zb-u.drive.quark.cn/fallback.mkv?Expires=1900000000"
    );
    assert_eq!(
        client.get_tv_playback_url("fid_non_video").await.unwrap(),
        "https://dl-c-zb-u.drive.quark.cn/subtitle.srt?Expires=1900000000"
    );
    server.verify().await;
}

#[tokio::test]
async fn tv_playback_url_does_not_mask_unauthorized_with_download_fallback() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/quarkdrive/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 401,
            "code": 401,
            "message": "invalid refresh_token"
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/file"))
        .and(query_param("method", "download"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;

    let client = QuarkDriveClient::new("", "expired-rt", "dev-1", "", mock_bases(&server));
    let err = client.get_tv_playback_url("fid_any").await.unwrap_err();
    assert!(matches!(err, RequestError::Unauthorized));
    server.verify().await;
}
