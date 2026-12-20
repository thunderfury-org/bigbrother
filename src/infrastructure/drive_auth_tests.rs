use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::json;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_string_contains, header, method, path, query_param},
};

use super::Pan115DriveAuthSession;
use crate::{
    application::ports::{DriveAuthSession, DriveQrAuthMode, DriveQrPollOutcome},
    infrastructure::client::pan115_drive::{Pan115BaseUrls, Pan115DriveClient},
};

struct TempDirGuard {
    path: String,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = format!(
            "{}/{prefix}-{}-{nanos}",
            std::env::temp_dir().display(),
            std::process::id()
        );
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn test_bases(server: &MockServer) -> Pan115BaseUrls {
    Pan115BaseUrls {
        passport_base: server.uri(),
        qrcode_base: server.uri(),
        pro_api_base: server.uri(),
        web_api_base: server.uri(),
    }
}

#[tokio::test]
async fn pan115_hybrid_qr_auto_confirms_open_api_and_persists_both_files_and_verifies() {
    let server = MockServer::start().await;
    let dir = TempDirGuard::new("bb-pan115-auth-hybrid");
    let client = Pan115DriveClient::with_bases("app-115", "", "", &dir.path, test_bases(&server));
    let clears = Arc::new(AtomicUsize::new(0));
    let session = Pan115DriveAuthSession::new(
        client,
        Arc::new({
            let clears = Arc::clone(&clears);
            move || {
                clears.fetch_add(1, Ordering::SeqCst);
            }
        }),
    );

    Mock::given(method("GET"))
        .and(path("/api/1.0/alipaymini/1.0/token/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": {
                "uid": "cookie-uid-1",
                "time": 1700000000,
                "sign": "cookie-sign-1",
                "qrcode": "https://115.com/qr/cookie-1"
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let start = session.start_qr_auth(false).await.unwrap();
    assert_eq!(start.mode, DriveQrAuthMode::Hybrid);
    assert_eq!(start.qrcode_url, "https://115.com/qr/cookie-1");
    assert!(start.qrcode_svg.contains("<svg"));

    // Poll 1: waiting
    Mock::given(method("GET"))
        .and(path("/get/status/"))
        .and(query_param("uid", "cookie-uid-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": { "status": 0 }
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    assert_eq!(
        session.poll_qr_auth(&start.session_id).await.unwrap(),
        DriveQrPollOutcome::Waiting
    );

    // Poll 2: scanned
    Mock::given(method("GET"))
        .and(path("/get/status/"))
        .and(query_param("uid", "cookie-uid-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": { "status": 1 }
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    assert_eq!(
        session.poll_qr_auth(&start.session_id).await.unwrap(),
        DriveQrPollOutcome::Scanned
    );

    // Poll 3: confirmed -> exchange cookie -> start PKCE -> prompt + slogin -> exchange token
    Mock::given(method("GET"))
        .and(path("/get/status/"))
        .and(query_param("uid", "cookie-uid-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": { "status": 2 }
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/app/1.0/alipaymini/1.0/login/qrcode/"))
        .and(body_string_contains("account=cookie-uid-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": {
                "cookie": { "UID": "u1", "CID": "c1", "SEID": "s1", "KID": "k1" }
            }
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/open/authDeviceCode"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": {
                "uid": "open-uid-1",
                "time": 1700000100,
                "sign": "open-sign-1",
                "qrcode": "https://115.com/qr/open-1"
            }
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/2.0/prompt.php"))
        .and(query_param("uid", "open-uid-1"))
        .and(header("cookie", "UID=u1; CID=c1; SEID=s1; KID=k1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "state": 1 })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/2.0/slogin.php"))
        .and(query_param("key", "open-uid-1"))
        .and(header("cookie", "UID=u1; CID=c1; SEID=s1; KID=k1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "state": 1 })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/open/deviceCodeToToken"))
        .and(body_string_contains("uid=open-uid-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "data": {
                "access_token": "hybrid-at-secret-1234567890",
                "refresh_token": "hybrid-rt-secret-1234567890",
                "expires_in": 7200
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let outcome = session.poll_qr_auth(&start.session_id).await.unwrap();
    assert_eq!(
        outcome,
        DriveQrPollOutcome::Confirmed {
            mode: DriveQrAuthMode::Hybrid,
            has_cookie: true,
        }
    );

    let insp = session.inspect().await;
    assert!(insp.credentials_configured);
    assert!(insp.has_refresh_token);
    assert!(insp.has_cookie);
    assert!(insp.token.is_some());
    assert!(fs::exists(format!("{}/open_api_token.json", dir.path)).unwrap());
    assert!(fs::exists(format!("{}/web_session.json", dir.path)).unwrap());

    // Verify OpenAPI user_info + root file list
    Mock::given(method("GET"))
        .and(path("/open/user/info"))
        .and(header(
            "authorization",
            "Bearer hybrid-at-secret-1234567890",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "data": { "user_id": "u1", "user_name": "Alice" }
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/open/ufile/files"))
        .and(query_param("cid", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "count": 2,
            "data": [
                { "fid": "1", "pid": "0", "fc": "0", "fn": "Media", "aid": "1" },
                { "fid": "2", "pid": "0", "fc": "1", "fn": "a.mkv", "fs": 10, "aid": "1" }
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let verify = session.verify_connection().await.unwrap();
    assert_eq!(verify.root_entry_count, 2);
    assert_eq!(
        verify.masked_access_token.as_deref(),
        Some("hybrid-a...567890")
    );
    server.verify().await;
}

#[tokio::test]
async fn pan115_hybrid_qr_fallback_to_pkce_preserves_cookie_and_completes_on_second_scan() {
    let server = MockServer::start().await;
    let dir = TempDirGuard::new("bb-pan115-auth-fallback");
    let client = Pan115DriveClient::with_bases("app-115", "", "", &dir.path, test_bases(&server));
    let session = Pan115DriveAuthSession::new(client, Arc::new(|| {}));

    Mock::given(method("GET"))
        .and(path("/api/1.0/alipaymini/1.0/token/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": {
                "uid": "cookie-uid-fb",
                "time": 1700000000,
                "sign": "cookie-sign-fb",
                "qrcode": "https://115.com/qr/cookie-fb"
            }
        })))
        .expect(1)
        .mount(&server)
        .await;
    let start = session.start_qr_auth(false).await.unwrap();

    Mock::given(method("GET"))
        .and(path("/get/status/"))
        .and(query_param("uid", "cookie-uid-fb"))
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
                "cookie": { "UID": "u_fb", "CID": "c_fb", "SEID": "s_fb" }
            }
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/open/authDeviceCode"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": {
                "uid": "open-uid-fb",
                "time": 1700000200,
                "sign": "open-sign-fb",
                "qrcode": "https://115.com/qr/open-fb"
            }
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/2.0/prompt.php"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 0,
            "code": 40199001,
            "message": "auto confirm rejected; cookie=UID=u_fb"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let fb_outcome = session.poll_qr_auth(&start.session_id).await.unwrap();
    match fb_outcome {
        DriveQrPollOutcome::FallbackPkce {
            qrcode_url,
            qrcode_svg,
            error,
        } => {
            assert_eq!(qrcode_url, "https://115.com/qr/open-fb");
            assert!(qrcode_svg.contains("<svg"));
            assert!(!error.contains("u_fb"), "error must redact cookie: {error}");
        }
        other => panic!("expected FallbackPkce, got {other:?}"),
    }
    // Cookie was still persisted even though auto-confirm failed
    assert!(session.inspect().await.has_cookie);
    assert!(fs::exists(format!("{}/web_session.json", dir.path)).unwrap());

    // Subsequent poll on the SAME session_id completes via PKCE QR scan
    Mock::given(method("GET"))
        .and(path("/get/status/"))
        .and(query_param("uid", "open-uid-fb"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": { "status": 2 }
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/open/deviceCodeToToken"))
        .and(body_string_contains("uid=open-uid-fb"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "data": {
                "access_token": "pkce-at",
                "refresh_token": "pkce-rt",
                "expires_in": 7200
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let second = session.poll_qr_auth(&start.session_id).await.unwrap();
    assert_eq!(
        second,
        DriveQrPollOutcome::Confirmed {
            mode: DriveQrAuthMode::OpenApiOnly,
            has_cookie: true,
        }
    );
    assert!(fs::exists(format!("{}/open_api_token.json", dir.path)).unwrap());
    server.verify().await;
}

#[tokio::test]
async fn pan115_openapi_only_qr_does_not_write_web_session() {
    let server = MockServer::start().await;
    let dir = TempDirGuard::new("bb-pan115-auth-open-only");
    let client = Pan115DriveClient::with_bases("app-115", "", "", &dir.path, test_bases(&server));
    let session = Pan115DriveAuthSession::new(client, Arc::new(|| {}));

    Mock::given(method("POST"))
        .and(path("/open/authDeviceCode"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": {
                "uid": "open-only-1",
                "time": 1700000300,
                "sign": "s",
                "qrcode": "https://115.com/qr/open-only"
            }
        })))
        .expect(1)
        .mount(&server)
        .await;
    let start = session.start_qr_auth(true).await.unwrap();
    assert_eq!(start.mode, DriveQrAuthMode::OpenApiOnly);

    Mock::given(method("GET"))
        .and(path("/get/status/"))
        .and(query_param("uid", "open-only-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": 1,
            "data": { "status": 2 }
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/open/deviceCodeToToken"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "data": {
                "access_token": "only-at",
                "refresh_token": "only-rt",
                "expires_in": 7200
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let outcome = session.poll_qr_auth(&start.session_id).await.unwrap();
    assert_eq!(
        outcome,
        DriveQrPollOutcome::Confirmed {
            mode: DriveQrAuthMode::OpenApiOnly,
            has_cookie: false,
        }
    );
    assert!(fs::exists(format!("{}/open_api_token.json", dir.path)).unwrap());
    assert!(!fs::exists(format!("{}/web_session.json", dir.path)).unwrap());
    server.verify().await;
}

#[tokio::test]
async fn pan115_reauthorize_refreshes_without_wiping_refresh_token_and_clear_removes_both() {
    let server = MockServer::start().await;
    let dir = TempDirGuard::new("bb-pan115-auth-reauth");

    fs::write(
        format!("{}/open_api_token.json", dir.path),
        json!({
            "access_token": "old-at",
            "refresh_token": "rt_latest_from_disk",
            "source_refresh_token": "",
            "expired_at": "2099-01-01T00:00:00Z"
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        format!("{}/web_session.json", dir.path),
        json!({
            "cookie": "UID=kept_u; CID=kept_c"
        })
        .to_string(),
    )
    .unwrap();

    let client = Pan115DriveClient::with_bases("app-115", "", "", &dir.path, test_bases(&server));
    let clears = Arc::new(AtomicUsize::new(0));
    let session = Pan115DriveAuthSession::new(
        client,
        Arc::new({
            let clears = Arc::clone(&clears);
            move || {
                clears.fetch_add(1, Ordering::SeqCst);
            }
        }),
    );

    Mock::given(method("POST"))
        .and(path("/open/refreshToken"))
        .and(body_string_contains("refresh_token=rt_latest_from_disk"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "data": {
                "access_token": "reauth-at",
                "refresh_token": "rt_rotated_new",
                "expires_in": 7200
            }
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/open/user/info"))
        .and(header("authorization", "Bearer reauth-at"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "data": { "user_id": "u1", "user_name": "Bob" }
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/open/ufile/files"))
        .and(query_param("cid", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "count": 0,
            "data": []
        })))
        .expect(1)
        .mount(&server)
        .await;

    let out = session.reauthorize().await.unwrap();
    assert_eq!(out.root_entry_count, 0);
    // reauthorize must NOT wipe tokens/web_session before refreshing
    assert!(fs::exists(format!("{}/web_session.json", dir.path)).unwrap());
    assert!(
        fs::read_to_string(format!("{}/open_api_token.json", dir.path))
            .unwrap()
            .contains("rt_rotated_new")
    );
    assert_eq!(clears.load(Ordering::SeqCst), 0);

    // clear_auth_cache removes both files and fires callback
    session.clear_auth_cache().await.unwrap();
    assert_eq!(clears.load(Ordering::SeqCst), 1);
    assert!(!fs::exists(format!("{}/open_api_token.json", dir.path)).unwrap());
    assert!(!fs::exists(format!("{}/web_session.json", dir.path)).unwrap());
    assert!(!session.inspect().await.has_cookie);
    server.verify().await;
}

#[tokio::test]
async fn quark_auth_session_keeps_failing_when_configured_cookie_is_invalid_and_maps_app_errors() {
    use super::{QuarkDriveAuthSession, map_quark_request_error};
    use crate::{
        error::AppError,
        infrastructure::client::{
            RequestError,
            quark::{QuarkBaseUrls, QuarkDriveClient},
        },
    };

    let server = MockServer::start().await;
    let dir = TempDirGuard::new("quark-auth");

    Mock::given(method("POST"))
        .and(path("/quarkdrive/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "message": "ok",
            "data": {
                "status": 200,
                "errno": 0,
                "access_token": "qk-at-1",
                "refresh_token": "qk-rt-1",
                "expires_in": 3600
            }
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/user"))
        .and(query_param("method", "user_info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 200,
            "errno": 0,
            "data": { "nickname": "Tester" }
        })))
        .mount(&server)
        .await;

    // Configured cookie returns 31001 Unauthorized on every check
    Mock::given(method("GET"))
        .and(path("/1/clouddrive/file/sort"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": 401,
            "code": 31001,
            "message": "cookie invalid"
        })))
        .expect(2)
        .mount(&server)
        .await;

    // Must NOT fall back to TV listing during verify_connection when cookie is configured
    Mock::given(method("GET"))
        .and(path("/file"))
        .and(query_param("method", "list"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;

    let client = QuarkDriveClient::new(
        "uid=bad; __puus=expired",
        "qk-rt-1",
        "dev-1",
        &dir.path,
        QuarkBaseUrls {
            web_api_base: server.uri(),
            tv_api_base: server.uri(),
            tv_auth_server_base: format!("{}/quarkdrive", server.uri()),
        },
    );
    let session = QuarkDriveAuthSession::new(client.clone(), Arc::new(|| {}));

    // Both 1st and 2nd verify_connection calls must fail with Unauthorized (never silently skip cookie)
    assert!(matches!(
        session.verify_connection().await.unwrap_err(),
        AppError::Unauthorized(_)
    ));
    assert!(matches!(
        session.verify_connection().await.unwrap_err(),
        AppError::Unauthorized(_)
    ));

    // Lock AppError mappings for Quark RequestError variants
    assert!(matches!(
        map_quark_request_error(&client, RequestError::Unauthorized).await,
        AppError::Unauthorized(_)
    ));
    assert!(matches!(
        map_quark_request_error(&client, RequestError::TooManyRequests).await,
        AppError::ExternalService(_, true)
    ));
    assert!(matches!(
        map_quark_request_error(&client, RequestError::NotFound("missing".into())).await,
        AppError::NotFound(_)
    ));
    assert!(matches!(
        map_quark_request_error(&client, RequestError::ShareCancelled("gone".into())).await,
        AppError::NotFound(_)
    ));
    assert!(matches!(
        map_quark_request_error(&client, RequestError::ServerError("500".into())).await,
        AppError::ExternalService(_, true)
    ));
    assert!(matches!(
        map_quark_request_error(&client, RequestError::Timeout("timeout".into())).await,
        AppError::Network(_, true)
    ));
    assert!(matches!(
        map_quark_request_error(&client, RequestError::ConnectError("refused".into())).await,
        AppError::Network(_, true)
    ));
    assert!(matches!(
        map_quark_request_error(&client, RequestError::BadRequest("bad".into())).await,
        AppError::InvalidParameter(_)
    ));

    server.verify().await;
}
