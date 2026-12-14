use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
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
            DriveAuthTokenSnapshot, DriveAuthVerifyOutput,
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
}

#[derive(Clone)]
struct FakeDriveAuthGateway {
    state: Arc<Mutex<FakeGatewayState>>,
}

impl FakeDriveAuthGateway {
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
impl DriveAuthSession for FakeDriveAuthGateway {
    async fn inspect(&self) -> DriveAuthInspection {
        self.state
            .lock()
            .await
            .inspection
            .clone()
            .unwrap_or(DriveAuthInspection {
                credentials_configured: false,
                has_refresh_token: false,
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
}

impl DriveAuthGateway for FakeDriveAuthGateway {
    fn snapshot_session(&self) -> DriveAuthSessionHandle {
        Arc::new(self.clone())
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
        ("GET", "/api/drive/pan123/auth"),
        ("POST", "/api/drive/pan123/auth/test"),
        ("POST", "/api/drive/pan123/auth/reauthorize"),
        ("POST", "/api/drive/pan123/auth/cache/clear"),
    ] {
        let (status, _) = send(&router, method, uri).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{method} {uri}");
    }
}

#[tokio::test]
async fn drive_auth_routes_cover_status_test_reauthorize_clear_and_failure_statuses() {
    let gateway = FakeDriveAuthGateway::with_inspection(DriveAuthInspection {
        credentials_configured: true,
        has_refresh_token: false,
        token: None,
    });
    let service = DriveAuthorizationService::new(Arc::new(gateway.clone()));
    let router = setup_router(Some(service)).await;

    // 1. Initial GET: unauthorized
    let (status, body) = send(&router, "GET", "/api/drive/pan123/auth").await;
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

    // 2. Test connection succeeds -> authorized
    let (status, body) = send(&router, "POST", "/api/drive/pan123/auth/test").await;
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

    // 3. Reauthorize clears cache first and records action="reauthorize"
    let (status, body) = send(&router, "POST", "/api/drive/pan123/auth/reauthorize").await;
    assert_eq!(status, StatusCode::OK);
    let json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["last_check"]["action"], "reauthorize");
    assert_eq!(
        gateway
            .state
            .lock()
            .await
            .clear_calls
            .load(Ordering::SeqCst),
        1
    );

    // 4. Clear cache resets token state while credentials_configured remains true
    let (status, body) = send(&router, "POST", "/api/drive/pan123/auth/cache/clear").await;
    assert_eq!(status, StatusCode::OK);
    let json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["credentials_configured"], true);
    assert_eq!(json["status"], "unauthorized");
    assert!(json["last_check"].is_null());

    // 5. Upstream 401 failure returns 401 JSON with error + drive_auth
    {
        let mut guard = gateway.state.lock().await;
        guard.verify_result = Some(Err(AppError::Unauthorized("invalid token".into())));
    }
    let (status, body) = send(&router, "POST", "/api/drive/pan123/auth/test").await;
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
        let mut guard = gateway.state.lock().await;
        guard.inspection = Some(DriveAuthInspection {
            credentials_configured: false,
            has_refresh_token: false,
            token: None,
        });
    }
    let (status, body) = send(&router, "POST", "/api/drive/pan123/auth/reauthorize").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["drive_auth"]["status"], "unconfigured");
    assert_eq!(json["drive_auth"]["last_check"]["ok"], false);
    assert_eq!(json["drive_auth"]["last_check"]["action"], "reauthorize");
    assert_eq!(json["drive_auth"]["last_check"]["message"], "重新授权失败");
}
