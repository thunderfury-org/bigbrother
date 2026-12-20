use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use axum::{Router, body::to_bytes, http::StatusCode};
use chrono::{TimeZone, Utc};
use serde_json::Value;
use tokio::sync::Mutex;
use tower::ServiceExt;

use crate::{
    application::{
        drive_auth::DriveAuthorizationService,
        file_index::FileIndexService,
        ports::{
            DriveAuthGateway, DriveAuthInspection, DriveAuthSession, DriveAuthSessionHandle,
            DriveAuthTokenSnapshot, DriveAuthVerifyOutput, DriveQrAuthMode, DriveQrPollOutcome,
            DriveQrSessionStart,
        },
    },
    error::{AppError, AppResult},
    infrastructure::repo::{
        file_index::SeaOrmFileIndexRepository, import_record::SeaOrmImportRecordRepository,
    },
    interface::http::console::{ConsoleContext, new_router},
    migration::{Migrator, MigratorTrait},
};

#[derive(Default)]
struct FakeGatewayState {
    inspection: Option<DriveAuthInspection>,
    verify_result: Option<AppResult<DriveAuthVerifyOutput>>,
    verify_calls: AtomicUsize,
    clear_calls: AtomicUsize,
    qr_start_calls: Vec<bool>,
    qr_poll_outcomes: Vec<AppResult<DriveQrPollOutcome>>,
}

#[derive(Clone)]
struct FakeDriveSession {
    state: Arc<Mutex<FakeGatewayState>>,
}

impl FakeDriveSession {
    fn with_inspection(inspection: DriveAuthInspection) -> Self {
        Self {
            state: Arc::new(Mutex::new(FakeGatewayState {
                inspection: Some(inspection),
                verify_result: Some(Ok(DriveAuthVerifyOutput {
                    root_entry_count: 5,
                    masked_access_token: Some("abc***xyz".to_owned()),
                })),
                ..Default::default()
            })),
        }
    }
}

#[async_trait::async_trait]
impl DriveAuthSession for FakeDriveSession {
    async fn inspect(&self) -> DriveAuthInspection {
        self.state
            .lock()
            .await
            .inspection
            .clone()
            .unwrap_or(DriveAuthInspection {
                credentials_configured: false,
                has_refresh_token: false,
                has_cookie: false,
                token: None,
            })
    }

    async fn verify_connection(&self) -> AppResult<DriveAuthVerifyOutput> {
        let mut guard = self.state.lock().await;
        guard.verify_calls.fetch_add(1, Ordering::SeqCst);
        let result = guard
            .verify_result
            .clone()
            .unwrap_or(Ok(DriveAuthVerifyOutput {
                root_entry_count: 0,
                masked_access_token: None,
            }));
        if result.is_ok() {
            let configured = guard
                .inspection
                .as_ref()
                .map(|i| i.credentials_configured)
                .unwrap_or(true);
            guard.inspection = Some(DriveAuthInspection {
                credentials_configured: configured,
                has_refresh_token: true,
                has_cookie: guard
                    .inspection
                    .as_ref()
                    .map(|i| i.has_cookie)
                    .unwrap_or(false),
                token: Some(DriveAuthTokenSnapshot {
                    expires_at: Utc.with_ymd_and_hms(2030, 1, 2, 3, 4, 5).unwrap(),
                    is_expired: false,
                }),
            });
        }
        result
    }

    async fn clear_auth_cache(&self) -> AppResult<()> {
        let mut guard = self.state.lock().await;
        guard.clear_calls.fetch_add(1, Ordering::SeqCst);
        if let Some(insp) = guard.inspection.as_mut() {
            insp.has_refresh_token = false;
            insp.token = None;
        }
        Ok(())
    }

    async fn start_qr_auth(&self, openapi_only: bool) -> AppResult<DriveQrSessionStart> {
        let mut guard = self.state.lock().await;
        guard.qr_start_calls.push(openapi_only);
        Ok(DriveQrSessionStart {
            session_id: "sess-qr-1".to_owned(),
            mode: if openapi_only {
                DriveQrAuthMode::OpenApiOnly
            } else {
                DriveQrAuthMode::Hybrid
            },
            qrcode_url: "https://115.com/qr/test".to_owned(),
            qrcode_svg: "<svg>qr</svg>".to_owned(),
            qrcode_image: None,
            expires_in: 300,
        })
    }

    async fn poll_qr_auth(&self, _session_id: &str) -> AppResult<DriveQrPollOutcome> {
        let mut guard = self.state.lock().await;
        if guard.qr_poll_outcomes.is_empty() {
            return Ok(DriveQrPollOutcome::Waiting);
        }
        let next = guard.qr_poll_outcomes.remove(0);
        if let Ok(DriveQrPollOutcome::Confirmed { has_cookie, .. }) = &next {
            guard.inspection = Some(DriveAuthInspection {
                credentials_configured: true,
                has_refresh_token: true,
                has_cookie: *has_cookie,
                token: Some(DriveAuthTokenSnapshot {
                    expires_at: Utc.with_ymd_and_hms(2030, 1, 2, 3, 4, 5).unwrap(),
                    is_expired: false,
                }),
            });
        }
        next
    }
}

#[derive(Clone, Default)]
struct FakeDriveAuthGateway {
    sessions: Arc<std::sync::Mutex<HashMap<String, FakeDriveSession>>>,
    unsupported: Arc<std::sync::Mutex<Vec<String>>>,
}

impl FakeDriveAuthGateway {
    fn with_session(drive_id: &str, session: FakeDriveSession) -> Self {
        let gateway = Self::default();
        gateway
            .sessions
            .lock()
            .unwrap()
            .insert(drive_id.to_owned(), session);
        gateway
    }

    fn insert_session(&self, drive_id: &str, session: FakeDriveSession) {
        self.sessions
            .lock()
            .unwrap()
            .insert(drive_id.to_owned(), session);
    }

    fn mark_unsupported(&self, drive_id: &str) {
        self.unsupported.lock().unwrap().push(drive_id.to_owned());
    }
}

impl DriveAuthGateway for FakeDriveAuthGateway {
    fn snapshot_session(&self, drive_id: &str) -> AppResult<DriveAuthSessionHandle> {
        if self
            .unsupported
            .lock()
            .unwrap()
            .iter()
            .any(|id| id == drive_id)
        {
            return Err(AppError::InvalidParameter(format!(
                "drive '{drive_id}' provider does not support oauth auth session"
            )));
        }
        self.sessions
            .lock()
            .unwrap()
            .get(drive_id)
            .map(|session| Arc::new(session.clone()) as DriveAuthSessionHandle)
            .ok_or_else(|| AppError::NotFound(format!("drive '{drive_id}' not found")))
    }
}

async fn setup_router(service: Option<DriveAuthorizationService>) -> Router {
    let mut options = sea_orm::ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false);
    let db = sea_orm::Database::connect(options).await.unwrap();
    Migrator::up(&db, None).await.unwrap();
    let repo = SeaOrmImportRecordRepository::new(db.clone());
    let files = FileIndexService::new(SeaOrmFileIndexRepository::new(db));
    let ctx = match service {
        Some(svc) => ConsoleContext::new_with_drive_auth(repo, files, svc),
        None => ConsoleContext::new_without_import(repo, files),
    };
    new_router(ctx)
}

async fn send(router: &Router, method: &str, uri: &str) -> (StatusCode, String) {
    let request = axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

#[tokio::test]
async fn drive_auth_routes_return_503_when_service_unavailable() {
    let router = setup_router(None).await;
    for (method, uri) in [
        ("GET", "/api/drives/pan123-main/auth"),
        ("POST", "/api/drives/pan123-main/auth/test"),
        ("POST", "/api/drives/pan123-main/auth/reauthorize"),
        ("POST", "/api/drives/pan123-main/auth/cache/clear"),
    ] {
        let (status, _) = send(&router, method, uri).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{method} {uri}");
    }
}

#[tokio::test]
async fn drive_auth_routes_return_404_on_unknown_drive_and_400_on_unsupported_provider() {
    let gateway = FakeDriveAuthGateway::with_session(
        "pan123-main",
        FakeDriveSession::with_inspection(DriveAuthInspection {
            credentials_configured: true,
            has_refresh_token: false,
            has_cookie: false,
            token: None,
        }),
    );
    gateway.mark_unsupported("quark-1");
    let service = DriveAuthorizationService::new(Arc::new(gateway));
    let router = setup_router(Some(service)).await;

    for (method, uri) in [
        ("GET", "/api/drives/missing-drive/auth"),
        ("POST", "/api/drives/missing-drive/auth/test"),
        ("POST", "/api/drives/missing-drive/auth/reauthorize"),
        ("POST", "/api/drives/missing-drive/auth/cache/clear"),
    ] {
        let (status, body) = send(&router, method, uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}");
        let json: Value = serde_json::from_str(&body).unwrap();
        assert!(json["error"].as_str().unwrap().contains("missing-drive"));
        assert!(json.get("drive_auth").is_none());
    }

    let (status, body) = send(&router, "POST", "/api/drives/quark-1/auth/test").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let json: Value = serde_json::from_str(&body).unwrap();
    assert!(json["error"].as_str().unwrap().contains("quark-1"));
    assert!(json.get("drive_auth").is_none());
}

#[tokio::test]
async fn drive_auth_routes_cover_status_test_reauthorize_clear_and_isolation() {
    let session_a = FakeDriveSession::with_inspection(DriveAuthInspection {
        credentials_configured: true,
        has_refresh_token: false,
        has_cookie: false,
        token: None,
    });
    let session_b = FakeDriveSession::with_inspection(DriveAuthInspection {
        credentials_configured: true,
        has_refresh_token: false,
        has_cookie: false,
        token: None,
    });
    let gateway = FakeDriveAuthGateway::with_session("pan123-a", session_a.clone());
    gateway.insert_session("pan123-b", session_b.clone());

    let service = DriveAuthorizationService::new(Arc::new(gateway));
    let router = setup_router(Some(service)).await;

    // 1. Initial GET: unauthorized on pan123-a
    let (status, body) = send(&router, "GET", "/api/drives/pan123-a/auth").await;
    assert_eq!(status, StatusCode::OK);
    let json: Value = serde_json::from_str(&body).unwrap();
    let obj = json.as_object().unwrap();
    assert!(!obj.contains_key("access_token"));
    assert!(!obj.contains_key("refresh_token"));
    assert!(!obj.contains_key("password"));
    assert!(!body.contains("abc***xyz"));
    assert_eq!(json["credentials_configured"], true);
    assert_eq!(json["status"], "unauthorized");
    assert_eq!(json["has_refresh_token"], false);
    assert!(json["expires_at"].is_null());
    assert!(json["last_check"].is_null());

    // 2. Test connection on pan123-a succeeds -> authorized; pan123-b stays unauthorized
    let (status, body) = send(&router, "POST", "/api/drives/pan123-a/auth/test").await;
    assert_eq!(status, StatusCode::OK);
    let json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["status"], "authorized");
    assert_eq!(json["has_refresh_token"], true);
    assert_eq!(json["expires_at"], "2030-01-02T03:04:05Z");
    assert_eq!(json["last_check"]["action"], "test");
    assert_eq!(json["last_check"]["ok"], true);
    assert_eq!(
        json["last_check"]["message"],
        "OpenAPI 连接正常，根目录共 5 个条目"
    );
    assert_eq!(json["last_check"]["root_entry_count"], 5);

    let (status_b, body_b) = send(&router, "GET", "/api/drives/pan123-b/auth").await;
    assert_eq!(status_b, StatusCode::OK);
    let json_b: Value = serde_json::from_str(&body_b).unwrap();
    assert_eq!(json_b["status"], "unauthorized");
    assert!(json_b["last_check"].is_null());

    // 3. Reauthorize clears cache first and records action="reauthorize"
    let (status, body) = send(&router, "POST", "/api/drives/pan123-a/auth/reauthorize").await;
    assert_eq!(status, StatusCode::OK);
    let json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["last_check"]["action"], "reauthorize");
    assert_eq!(
        session_a
            .state
            .lock()
            .await
            .clear_calls
            .load(Ordering::SeqCst),
        1
    );
    assert_eq!(
        session_b
            .state
            .lock()
            .await
            .clear_calls
            .load(Ordering::SeqCst),
        0
    );

    // 4. Clear cache resets token state while credentials_configured remains true
    let (status, body) = send(&router, "POST", "/api/drives/pan123-a/auth/cache/clear").await;
    assert_eq!(status, StatusCode::OK);
    let json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["credentials_configured"], true);
    assert_eq!(json["status"], "unauthorized");
    assert!(json["last_check"].is_null());

    // 5. Upstream 401 failure returns 401 JSON with error + drive_auth
    {
        let mut guard = session_a.state.lock().await;
        guard.verify_result = Some(Err(AppError::Unauthorized("invalid token".into())));
    }
    let (status, body) = send(&router, "POST", "/api/drives/pan123-a/auth/test").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let json: Value = serde_json::from_str(&body).unwrap();
    assert!(json["error"].as_str().unwrap().contains("invalid token"));
    assert_eq!(json["drive_auth"]["last_check"]["ok"], false);
    assert_eq!(json["drive_auth"]["last_check"]["action"], "test");
    assert_eq!(json["drive_auth"]["last_check"]["message"], "连接测试失败");
    assert!(
        json["drive_auth"]["last_check"]["error"]
            .as_str()
            .unwrap()
            .contains("invalid token")
    );

    // 6. Unconfigured reauthorize returns 400 BAD_REQUEST
    {
        let mut guard = session_a.state.lock().await;
        guard.inspection = Some(DriveAuthInspection {
            credentials_configured: false,
            has_refresh_token: false,
            has_cookie: false,
            token: None,
        });
    }
    let (status, body) = send(&router, "POST", "/api/drives/pan123-a/auth/reauthorize").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["drive_auth"]["status"], "unconfigured");
    assert_eq!(json["drive_auth"]["last_check"]["ok"], false);
    assert_eq!(json["drive_auth"]["last_check"]["action"], "reauthorize");
    assert_eq!(json["drive_auth"]["last_check"]["message"], "重新授权失败");
}

async fn send_json(router: &Router, method: &str, uri: &str, body: &str) -> (StatusCode, String) {
    let request = axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(axum::body::Body::from(body.to_owned()))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

#[tokio::test]
async fn drive_qr_auth_routes_handle_start_fallback_and_confirm() {
    let session = FakeDriveSession::with_inspection(DriveAuthInspection {
        credentials_configured: false,
        has_refresh_token: false,
        has_cookie: false,
        token: None,
    });
    {
        let mut guard = session.state.lock().await;
        guard.qr_poll_outcomes = vec![
            Ok(DriveQrPollOutcome::Scanned),
            Ok(DriveQrPollOutcome::FallbackPkce {
                qrcode_url: "https://115.com/qr/pkce".to_owned(),
                qrcode_svg: "<svg>pkce</svg>".to_owned(),
                error: "auto confirm failed".to_owned(),
            }),
            Ok(DriveQrPollOutcome::Confirmed {
                mode: DriveQrAuthMode::OpenApiOnly,
                has_cookie: true,
            }),
        ];
    }

    let gateway = FakeDriveAuthGateway::with_session("pan115-main", session.clone());
    let service = DriveAuthorizationService::new(Arc::new(gateway));
    let router = setup_router(Some(service)).await;

    // 1. Start without body -> defaults to openapi_only=false (hybrid)
    let (status, body) = send(&router, "POST", "/api/drives/pan115-main/auth/qrcode").await;
    assert_eq!(status, StatusCode::OK);
    let json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["session_id"], "sess-qr-1");
    assert_eq!(json["mode"], "hybrid");
    assert_eq!(json["qrcode_svg"], "<svg>qr</svg>");
    assert_eq!(json["expires_in"], 300);

    // 2. Start with openapi_only=true
    let (status, body) = send_json(
        &router,
        "POST",
        "/api/drives/pan115-main/auth/qrcode",
        r#"{"openapi_only":true}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["mode"], "openapi_only");
    assert_eq!(session.state.lock().await.qr_start_calls, vec![false, true]);

    // 3. Poll scanned
    let (status, body) = send(
        &router,
        "GET",
        "/api/drives/pan115-main/auth/qrcode/sess-qr-1",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["status"], "scanned");
    assert!(json.get("drive_auth").is_none());

    // 4. Poll fallback_pkce returns PKCE QR + error + drive_auth
    let (status, body) = send(
        &router,
        "GET",
        "/api/drives/pan115-main/auth/qrcode/sess-qr-1",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["status"], "fallback_pkce");
    assert_eq!(json["mode"], "openapi_only");
    assert_eq!(json["qrcode_svg"], "<svg>pkce</svg>");
    assert_eq!(json["error"], "auto confirm failed");
    assert!(json.get("drive_auth").is_some());

    // 5. Poll confirmed returns confirmed + updated drive_auth
    let (status, body) = send(
        &router,
        "GET",
        "/api/drives/pan115-main/auth/qrcode/sess-qr-1",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["status"], "confirmed");
    assert_eq!(json["has_cookie"], true);
    assert_eq!(json["drive_auth"]["status"], "authorized");
    assert_eq!(json["drive_auth"]["has_cookie"], true);
}
