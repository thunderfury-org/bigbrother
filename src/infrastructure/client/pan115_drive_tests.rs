use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use base64::{Engine, engine::general_purpose};
use serde_json::json;
use sha2::{Digest, Sha256};
use time::Duration;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_string_contains, header, header_exists, method, path, query_param},
};

use super::*;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempCacheDir {
    path: PathBuf,
}

impl TempCacheDir {
    fn new() -> Self {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("bb-pan115-drive-test-{}-{n}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn as_str(&self) -> &str {
        self.path.to_str().unwrap()
    }

    fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempCacheDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn mock_bases(server: &MockServer) -> Pan115BaseUrls {
    let uri = server.uri();
    Pan115BaseUrls {
        passport_base: uri.clone(),
        qrcode_base: uri.clone(),
        pro_api_base: uri.clone(),
        web_api_base: uri,
    }
}

#[tokio::test]
async fn pkce_qr_flow_uses_std_base64_sha256_and_saves_only_open_api_token() {
    let server = MockServer::start().await;
    let cache = TempCacheDir::new();
    let client = Pan115DriveClient::with_bases("", "", "", cache.as_str(), mock_bases(&server));

    Mock::given(method("POST"))
        .and(path("/open/authDeviceCode"))
        .and(body_string_contains(format!(
            "client_id={DEFAULT_PAN115_CLIENT_ID}"
        )))
        .and(body_string_contains("code_challenge_method=sha256"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "code": 0,
            "message": "",
            "data": {
                "uid": "open-uid-1",
                "time": 1700000000,
                "sign": "open-sign-1",
                "qrcode": "https://115.com/scan/open-uid-1"
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let qr = client.start_pkce_qr().await.unwrap();
    let verifier = qr.code_verifier.clone().expect("verifier must be set");
    assert_eq!(verifier.len(), 64);

    // Verify sent request actually contained standard base64(sha256(verifier))
    let expected_challenge = general_purpose::STANDARD.encode(Sha256::digest(verifier.as_bytes()));
    let requests = server.received_requests().await.unwrap();
    let form_body = String::from_utf8_lossy(&requests[0].body);
    let parsed_form: Vec<(String, String)> = url::form_urlencoded::parse(form_body.as_bytes())
        .into_owned()
        .collect();
    assert!(
        parsed_form
            .iter()
            .any(|(k, v)| k == "code_challenge" && v == &expected_challenge)
    );
    assert!(
        parsed_form
            .iter()
            .any(|(k, v)| k == "client_id" && v == DEFAULT_PAN115_CLIENT_ID)
    );

    Mock::given(method("POST"))
        .and(path("/open/deviceCodeToToken"))
        .and(body_string_contains("uid=open-uid-1"))
        .and(body_string_contains(format!("code_verifier={verifier}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "code": 0,
            "message": "",
            "data": {
                "access_token": "at_pkce_1",
                "refresh_token": "rt_pkce_1",
                "expires_in": 7200
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    client.exchange_pkce_qr(&qr.uid, &verifier).await.unwrap();
    assert!(cache.file(OPEN_API_TOKEN_CACHE_FILE).exists());
    assert!(!cache.file(WEB_SESSION_CACHE_FILE).exists());
    assert!(!client.has_cookie_sync());

    let state = client.inspect_auth_state().await;
    assert!(state.credentials_configured);
    assert!(state.access_token_present);
    assert!(state.has_refresh_token);
    assert!(!state.has_cookie);
    assert!(!state.is_expired);
}

#[tokio::test]
async fn hybrid_cookie_qr_polls_saves_web_session_and_auto_confirms_pkce() {
    let server = MockServer::start().await;
    let cache = TempCacheDir::new();
    let client = Pan115DriveClient::with_bases("", "", "", cache.as_str(), mock_bases(&server));

    Mock::given(method("GET"))
        .and(path("/api/1.0/alipaymini/1.0/token/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "code": 0,
            "data": {
                "uid": "web-uid-1",
                "time": 1700000100,
                "sign": "web-sign-1",
                "qrcode": "https://115.com/scan/web-uid-1"
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    // 1st poll: empty array [] => Waiting; 2nd poll: status 2 => Confirmed
    Mock::given(method("GET"))
        .and(path("/get/status/"))
        .and(query_param("uid", "web-uid-1"))
        .and(query_param("time", "1700000100"))
        .and(query_param("sign", "web-sign-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "code": 0,
            "data": []
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/get/status/"))
        .and(query_param("uid", "web-uid-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "code": 0,
            "data": { "status": 2, "msg": "confirmed", "version": "2.0" }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/app/1.0/alipaymini/1.0/login/qrcode/"))
        .and(body_string_contains("account=web-uid-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "code": 0,
            "data": {
                "cookie": {
                    "UID": "u1",
                    "CID": "c1",
                    "SEID": "s1",
                    "KID": "k1"
                }
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let expected_cookie = "UID=u1; CID=c1; SEID=s1; KID=k1";
    Mock::given(method("GET"))
        .and(path("/api/2.0/prompt.php"))
        .and(query_param("uid", "open-uid-2"))
        .and(header("cookie", expected_cookie))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "state": 1 })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/2.0/slogin.php"))
        .and(query_param("key", "open-uid-2"))
        .and(query_param("uid", "open-uid-2"))
        .and(query_param("client", "0"))
        .and(header("cookie", expected_cookie))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "state": 1 })))
        .expect(1)
        .mount(&server)
        .await;

    let cookie_qr = client.start_cookie_qr(None).await.unwrap();
    assert_eq!(
        client
            .poll_qr_status(&cookie_qr.uid, cookie_qr.time, &cookie_qr.sign)
            .await
            .unwrap(),
        Pan115QrPollStatus::Waiting
    );
    assert_eq!(
        client
            .poll_qr_status(&cookie_qr.uid, cookie_qr.time, &cookie_qr.sign)
            .await
            .unwrap(),
        Pan115QrPollStatus::Confirmed
    );

    let cookie = client
        .exchange_cookie_qr(&cookie_qr.uid, None)
        .await
        .unwrap();
    assert_eq!(cookie, expected_cookie);
    assert!(client.has_cookie_sync());
    assert!(cache.file(WEB_SESSION_CACHE_FILE).exists());

    client
        .auto_confirm_pkce_with_cookie("open-uid-2", &cookie)
        .await
        .unwrap();
    server.verify().await;
}

#[tokio::test]
async fn single_use_refresh_rotation_coalesces_concurrency_and_persists_newest_token() {
    let server = MockServer::start().await;
    let cache = TempCacheDir::new();
    let client = Pan115DriveClient::with_bases(
        "cid-custom",
        "rt_seed",
        "",
        cache.as_str(),
        mock_bases(&server),
    );

    Mock::given(method("POST"))
        .and(path("/open/refreshToken"))
        .and(body_string_contains("refresh_token=rt_seed"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "data": {
                "access_token": "at_rot_1",
                "refresh_token": "rt_rot_1",
                "expires_in": 7200
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let (r1, r2, r3) = tokio::join!(
        client.get_access_token(),
        client.get_access_token(),
        client.get_access_token()
    );
    assert_eq!(r1.unwrap(), "at_rot_1");
    assert_eq!(r2.unwrap(), "at_rot_1");
    assert_eq!(r3.unwrap(), "at_rot_1");

    // Simulate process restart with same manual config seed: expires within margin, so must rotate from disk rt_rot_1!
    let mut disk_tok: CachedOpenApiToken =
        serde_json::from_str(&fs::read_to_string(cache.file(OPEN_API_TOKEN_CACHE_FILE)).unwrap())
            .unwrap();
    disk_tok.expired_at = time::OffsetDateTime::now_utc() + Duration::seconds(30);
    fs::write(
        cache.file(OPEN_API_TOKEN_CACHE_FILE),
        serde_json::to_string(&disk_tok).unwrap(),
    )
    .unwrap();

    Mock::given(method("POST"))
        .and(path("/open/refreshToken"))
        .and(body_string_contains("refresh_token=rt_rot_1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "data": {
                "access_token": "at_rot_2",
                "refresh_token": "rt_rot_2",
                "expires_in": 7200
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let restarted = Pan115DriveClient::with_bases(
        "cid-custom",
        "rt_seed",
        "",
        cache.as_str(),
        mock_bases(&server),
    );
    assert_eq!(restarted.get_access_token().await.unwrap(), "at_rot_2");

    // force_refresh uses rt_rot_2 directly without clearing first
    Mock::given(method("POST"))
        .and(path("/open/refreshToken"))
        .and(body_string_contains("refresh_token=rt_rot_2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "data": {
                "access_token": "at_rot_3",
                "refresh_token": "rt_rot_3",
                "expires_in": 7200
            }
        })))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(restarted.force_refresh().await.unwrap(), "at_rot_3");
    server.verify().await;
}

#[tokio::test]
async fn open_api_retries_once_on_40140120_and_terminal_error_keeps_web_session() {
    let server = MockServer::start().await;
    let cache = TempCacheDir::new();
    let client = Pan115DriveClient::with_bases("", "", "", cache.as_str(), mock_bases(&server));
    client
        .save_web_session("UID=u; CID=c; SEID=s")
        .await
        .unwrap();
    client
        .set_open_api_token_for_test(
            "at_stale",
            "rt_1",
            time::OffsetDateTime::now_utc() + Duration::hours(2),
        )
        .await;

    Mock::given(method("GET"))
        .and(path("/open/user/info"))
        .and(header("authorization", "Bearer at_stale"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": false,
            "code": 40140120,
            "message": "access_token invalid"
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/open/refreshToken"))
        .and(body_string_contains("refresh_token=rt_1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "data": {
                "access_token": "at_fresh",
                "refresh_token": "rt_2",
                "expires_in": 7200
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/open/user/info"))
        .and(header("authorization", "Bearer at_fresh"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "data": { "user_id": 12345, "user_name": "tester" }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let user = client.user_info().await.unwrap();
    assert_eq!(user.user_id, "12345");
    assert_eq!(user.user_name, "tester");

    // Terminal refresh error clears open_api_token.json but keeps web_session.json
    Mock::given(method("POST"))
        .and(path("/open/refreshToken"))
        .and(body_string_contains("refresh_token=rt_2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": false,
            "code": 40140116,
            "message": "refresh_token invalid"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let err = client.force_refresh().await.unwrap_err();
    assert!(matches!(err, RequestError::Unauthorized));
    assert!(!cache.file(OPEN_API_TOKEN_CACHE_FILE).exists());
    assert!(cache.file(WEB_SESSION_CACHE_FILE).exists());
    assert!(client.has_cookie_sync());
}

#[tokio::test]
async fn files_info_mkdir_delete_rename_and_ua_downurl() {
    let server = MockServer::start().await;
    let cache = TempCacheDir::new();
    let client = Pan115DriveClient::with_bases("", "", "", cache.as_str(), mock_bases(&server));
    client
        .set_open_api_token_for_test(
            "at_ok",
            "rt_ok",
            time::OffsetDateTime::now_utc() + Duration::hours(2),
        )
        .await;

    // Pagination & aid filtering on list_files
    Mock::given(method("GET"))
        .and(path("/open/ufile/files"))
        .and(query_param("cid", "100"))
        .and(query_param("offset", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "count": 3,
            "offset": 0,
            "data": [
                { "fid": 101, "pid": 100, "fc": "0", "fn": "Season 1", "fs": 0, "sha1": "", "pc": "pc_dir", "aid": "1" },
                { "fid": "102", "pid": "100", "fc": "1", "fn": "Ep1.mkv", "fs": 5000, "sha1": "AAAA", "pc": "pc_ep1", "aid": "1" }
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/open/ufile/files"))
        .and(query_param("cid", "100"))
        .and(query_param("offset", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "count": 3,
            "offset": 2,
            "data": [
                { "fid": "103", "pid": "100", "fc": "1", "fn": "Trashed.mkv", "fs": 10, "sha1": "", "pc": "pc_t", "aid": "2" }
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let files = client.list_files("100").await.unwrap();
    assert_eq!(files.len(), 2);
    assert!(files[0].is_dir);
    assert_eq!(files[0].file_id, "101");
    assert!(!files[1].is_dir);
    assert_eq!(files[1].pick_code, "pc_ep1");

    // get_info_by_path: empty array => None; get_info_by_id: array-wrapped => Some
    Mock::given(method("POST"))
        .and(path("/open/folder/get_info"))
        .and(body_string_contains("path=%2FMissing"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "data": []
        })))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(client.get_info_by_path("/Missing").await.unwrap(), None);

    Mock::given(method("GET"))
        .and(path("/open/folder/get_info"))
        .and(query_param("file_id", "102"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "data": [{
                "file_id": 102,
                "file_name": "Ep1.mkv",
                "pick_code": "pc_ep1",
                "sha1": "AAAA",
                "file_category": "1",
                "size_byte": 5000
            }]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let info = client.get_info_by_id("102").await.unwrap().unwrap();
    assert_eq!(info.pick_code, "pc_ep1");

    // mkdir AlreadyExists (20004) + delete + rename
    Mock::given(method("POST"))
        .and(path("/open/folder/add"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": false,
            "code": 20004,
            "message": "folder already exists"
        })))
        .expect(1)
        .mount(&server)
        .await;
    assert!(matches!(
        client.mkdir("100", "Season 1").await.unwrap_err(),
        RequestError::AlreadyExists
    ));

    Mock::given(method("POST"))
        .and(path("/open/ufile/delete"))
        .and(body_string_contains("file_ids=102"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "state": true, "code": 0 })))
        .expect(1)
        .mount(&server)
        .await;
    client.delete_files(&["102".into()], None).await.unwrap();

    Mock::given(method("POST"))
        .and(path("/open/ufile/update"))
        .and(body_string_contains("file_id=102"))
        .and(body_string_contains("file_name=Renamed.mkv"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "state": true, "code": 0 })))
        .expect(1)
        .mount(&server)
        .await;
    client.rename_file("102", "Renamed.mkv").await.unwrap();

    // downurl forwards custom UA and even empty "" UA verbatim
    Mock::given(method("POST"))
        .and(path("/open/ufile/downurl"))
        .and(header("user-agent", "Infuse-Direct/8.0"))
        .and(body_string_contains("pick_code=pc_ep1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "data": {
                "102": {
                    "file_name": "Ep1.mkv",
                    "file_size": 5000,
                    "pick_code": "pc_ep1",
                    "sha1": "AAAA",
                    "url": { "url": "https://cdn.115.example/dl?t=1900000000" }
                }
            }
        })))
        .expect(1)
        .mount(&server)
        .await;
    let dl1 = client
        .get_download_url("pc_ep1", "Infuse-Direct/8.0")
        .await
        .unwrap();
    assert_eq!(dl1, "https://cdn.115.example/dl?t=1900000000");

    Mock::given(method("POST"))
        .and(path("/open/ufile/downurl"))
        .and(|req: &wiremock::Request| !req.headers.contains_key("user-agent"))
        .and(body_string_contains("pick_code=pc_empty"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "data": {
                "104": {
                    "pick_code": "pc_empty",
                    "url": { "url": "https://cdn.115.example/dl-empty" }
                }
            }
        })))
        .expect(1)
        .mount(&server)
        .await;
    let dl2 = client.get_download_url("pc_empty", "").await.unwrap();
    assert_eq!(dl2, "https://cdn.115.example/dl-empty");
}

#[tokio::test]
async fn share_receive_and_cookie_override_and_isolation() {
    let server = MockServer::start().await;
    let cache = TempCacheDir::new();
    let client = Pan115DriveClient::with_bases(
        "",
        "",
        "UID=manual; CID=c; SEID=s",
        cache.as_str(),
        mock_bases(&server),
    );
    client
        .set_open_api_token_for_test(
            "at_keep",
            "rt_keep",
            time::OffsetDateTime::now_utc() + Duration::hours(2),
        )
        .await;
    fs::write(
        cache.file(OPEN_API_TOKEN_CACHE_FILE),
        r#"{"access_token":"at_keep","refresh_token":"rt_keep","expired_at":"2035-01-01T00:00:00Z"}"#,
    )
    .unwrap();
    client
        .save_web_session("UID=qr; CID=qr_c; SEID=qr_s")
        .await
        .unwrap();

    // Non-empty config cookie overrides web_session.json
    Mock::given(method("POST"))
        .and(path("/webapi/share/receive"))
        .and(header("cookie", "UID=manual; CID=c; SEID=s"))
        .and(header_exists("user-agent"))
        .and(body_string_contains("share_code=sc115"))
        .and(body_string_contains("receive_code=rc12"))
        .and(body_string_contains("file_id=f999"))
        .and(body_string_contains("cid=dir55"))
        .and(body_string_contains("is_check=0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "errno": 0,
            "error": ""
        })))
        .expect(1)
        .mount(&server)
        .await;
    client
        .share_receive("sc115", "rc12", "f999", "dir55")
        .await
        .unwrap();

    // Clearing config cookie falls back to QR web_session.json without disturbing open_api_token.json
    let client_qr_fallback = client.clone_with_cookie("");
    assert!(client_qr_fallback.has_cookie_sync());
    assert!(cache.file(OPEN_API_TOKEN_CACHE_FILE).exists());

    // Cookie invalid (errno 99) invalidates only web_session.json and keeps open_api_token.json
    Mock::given(method("POST"))
        .and(path("/webapi/share/receive"))
        .and(header("cookie", "UID=qr; CID=qr_c; SEID=qr_s"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": false,
            "errno": 99,
            "error": "请先登录"
        })))
        .expect(1)
        .mount(&server)
        .await;
    let err = client_qr_fallback
        .share_receive("sc115", "rc12", "f999", "dir55")
        .await
        .unwrap_err();
    assert!(matches!(err, RequestError::Unauthorized));
    assert!(!client_qr_fallback.has_cookie_sync());
    assert!(!cache.file(WEB_SESSION_CACHE_FILE).exists());
    assert!(cache.file(OPEN_API_TOKEN_CACHE_FILE).exists());

    // redact_sensitive strips secrets (from manual config and/or cached tokens)
    let redacted = client
        .redact_sensitive("err at_keep rt_keep UID=manual; CID=c; SEID=s")
        .await;
    assert!(!redacted.contains("at_keep"));
    assert!(!redacted.contains("rt_keep"));
    assert!(!redacted.contains("manual"));
    assert!(!redacted.contains("SEID=s"));

    // clear_token_cache removes both files
    client_qr_fallback
        .save_web_session("UID=qr2; CID=c; SEID=s")
        .await
        .unwrap();
    client_qr_fallback.clear_token_cache().await.unwrap();
    assert!(!Path::new(&cache.file(OPEN_API_TOKEN_CACHE_FILE)).exists());
    assert!(!Path::new(&cache.file(WEB_SESSION_CACHE_FILE)).exists());
}

#[tokio::test]
async fn clone_preserves_shared_cookie_state_and_detach_drive_caches_clears_all() {
    let server = MockServer::start().await;
    let cache = TempCacheDir::new();
    let client =
        Pan115DriveClient::with_bases("", "rt_keep", "", cache.as_str(), mock_bases(&server));
    let interval_clone =
        client.clone_with_web_request_interval(std::time::Duration::from_millis(50));
    let same_cookie_clone = client.clone_with_cookie("");
    assert!(!client.has_cookie_sync());
    assert!(!interval_clone.has_cookie_sync());
    assert!(!same_cookie_clone.has_cookie_sync());

    // Saving web session on original updates both interval_clone and same_cookie_clone
    client
        .save_web_session("UID=s1; CID=c1; SEID=se1")
        .await
        .unwrap();
    assert!(client.has_cookie_sync());
    assert!(interval_clone.has_cookie_sync());
    assert!(same_cookie_clone.has_cookie_sync());

    // Writing an OpenAPI token file too, then detaching drive caches removes both files
    fs::write(
        cache.file(OPEN_API_TOKEN_CACHE_FILE),
        r#"{"access_token":"at_s1","refresh_token":"rt_s1","expired_at":"2035-01-01T00:00:00Z"}"#,
    )
    .unwrap();
    assert!(cache.file(OPEN_API_TOKEN_CACHE_FILE).exists());
    assert!(cache.file(WEB_SESSION_CACHE_FILE).exists());

    client.detach_drive_caches().await;
    assert!(!client.has_cookie_sync());
    assert!(!interval_clone.has_cookie_sync());
    assert!(!cache.file(OPEN_API_TOKEN_CACHE_FILE).exists());
    assert!(!cache.file(WEB_SESSION_CACHE_FILE).exists());
}

#[tokio::test]
async fn poll_qr_session_does_not_repoll_consumed_cookie_qr_when_pkce_start_fails() {
    let server = MockServer::start().await;
    let cache = TempCacheDir::new();

    Mock::given(method("GET"))
        .and(path("/api/1.0/alipaymini/1.0/token/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": {
                "uid": "cookie_uid_fail",
                "time": 1700000000,
                "sign": "cookie_sign",
                "qrcode": "https://115.com/qr/cookie-fail"
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/get/status/"))
        .and(query_param("uid", "cookie_uid_fail"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": { "status": 2 }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/app/1.0/alipaymini/1.0/login/qrcode/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": {
                "cookie": {
                    "UID": "qr_uid",
                    "CID": "qr_cid",
                    "SEID": "qr_seid",
                    "KID": "qr_kid"
                }
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/open/authDeviceCode"))
        .respond_with(ResponseTemplate::new(500).set_body_string("upstream error"))
        .mount(&server)
        .await;

    let client = Pan115DriveClient::with_bases("", "", "", cache.as_str(), mock_bases(&server));
    let start = client.start_qr_session(false).await.unwrap();

    // First poll consumes cookie QR and fails when /open/authDeviceCode fails
    assert!(client.poll_qr_session(&start.session_id).await.is_err());
    // Second poll fails immediately from QrSessionPhase::Failed without re-polling /get/status/
    assert!(client.poll_qr_session(&start.session_id).await.is_err());
    assert!(client.has_cookie_sync());
    server.verify().await;
}
