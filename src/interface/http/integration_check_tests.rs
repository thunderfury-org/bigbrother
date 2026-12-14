use std::sync::Arc;

use axum::{Router, body::to_bytes, http::StatusCode};
use serde_json::Value;
use tokio::sync::Mutex;
use tower::ServiceExt;

use crate::{
    application::{
        file_index::FileIndexService,
        integration_check::IntegrationCheckService,
        ports::{
            IntegrationProbe, IntegrationProbeDetails, IntegrationProbeSuccess, IntegrationTarget,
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
struct StubProbeState {
    last_target: Option<IntegrationTarget>,
    next_result: Option<AppResult<IntegrationProbeSuccess>>,
}

#[derive(Clone, Default)]
struct StubProbe {
    state: Arc<Mutex<StubProbeState>>,
}

impl StubProbe {
    async fn set_next(&self, result: AppResult<IntegrationProbeSuccess>) {
        self.state.lock().await.next_result = Some(result);
    }

    async fn last_target(&self) -> Option<IntegrationTarget> {
        self.state.lock().await.last_target
    }
}

#[async_trait::async_trait]
impl IntegrationProbe for StubProbe {
    async fn probe(&self, target: IntegrationTarget) -> AppResult<IntegrationProbeSuccess> {
        let mut guard = self.state.lock().await;
        guard.last_target = Some(target);
        guard
            .next_result
            .take()
            .expect("stub integration probe result configured")
    }
}

async fn setup_router(service: Option<IntegrationCheckService>) -> Router {
    let mut options = sea_orm::ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false);
    let db = sea_orm::Database::connect(options).await.unwrap();
    Migrator::up(&db, None).await.unwrap();
    let repo = SeaOrmImportRecordRepository::new(db.clone());
    let files = FileIndexService::new(SeaOrmFileIndexRepository::new(db));
    let ctx = match service {
        Some(svc) => ConsoleContext::new_with_integration_check(repo, files, svc),
        None => ConsoleContext::new_without_import(repo, files),
    };
    new_router(ctx)
}

async fn post_test(router: &Router, target: &str) -> (StatusCode, String) {
    let request = axum::http::Request::builder()
        .method("POST")
        .uri(format!("/api/integrations/{target}/test"))
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

#[tokio::test]
async fn integration_test_route_returns_503_when_service_unavailable() {
    let router = setup_router(None).await;
    let (status, _) = post_test(&router, "tmdb").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn integration_test_route_rejects_unknown_target_with_400() {
    let probe = Arc::new(StubProbe::default());
    let router = setup_router(Some(IntegrationCheckService::new(probe.clone()))).await;

    let (status, body) = post_test(&router, "pan123").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let json: Value = serde_json::from_str(&body).unwrap();
    assert!(
        json["error"]
            .as_str()
            .unwrap()
            .contains("unknown integration target")
    );
    assert!(probe.last_target().await.is_none());
}

#[tokio::test]
async fn integration_test_route_maps_success_and_error_statuses() {
    let probe = Arc::new(StubProbe::default());
    let router = setup_router(Some(IntegrationCheckService::new(probe.clone()))).await;

    // 200 OK with structured details
    probe
        .set_next(Ok(IntegrationProbeSuccess {
            message: "OpenAI 连接正常，模型「gpt-4o-mini」可用".to_owned(),
            details: Some(IntegrationProbeDetails::Openai {
                model: "gpt-4o-mini".to_owned(),
                listed_models_count: Some(3),
                model_listed: Some(true),
            }),
        }))
        .await;
    let (status, body) = post_test(&router, "openai").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(probe.last_target().await, Some(IntegrationTarget::Openai));
    let json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["target"], "openai");
    assert_eq!(json["ok"], true);
    assert!(json["checked_at"].is_string());
    assert_eq!(json["details"]["kind"], "openai");
    assert_eq!(json["details"]["model"], "gpt-4o-mini");
    assert_eq!(json["details"]["listed_models_count"], 3);
    assert_eq!(json["details"]["model_listed"], true);
    assert!(json["error"].is_null());

    // 400 Bad Request for unconfigured integration
    probe
        .set_next(Err(AppError::InvalidParameter(
            "未配置 TMDB API Key".to_owned(),
        )))
        .await;
    let (status, body) = post_test(&router, "tmdb").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["target"], "tmdb");
    assert_eq!(json["ok"], false);
    assert_eq!(json["message"], "配置未完成");
    assert!(json["details"].is_null());
    assert!(
        json["error"]
            .as_str()
            .unwrap()
            .contains("未配置 TMDB API Key")
    );

    // 401 Unauthorized for invalid credentials
    probe
        .set_next(Err(AppError::Unauthorized("cookie invalid".to_owned())))
        .await;
    let (status, body) = post_test(&router, "pan1").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["target"], "pan1");
    assert_eq!(json["ok"], false);
    assert_eq!(json["message"], "鉴权失败");
    assert!(json["error"].as_str().unwrap().contains("cookie invalid"));

    // 502 Bad Gateway for ExternalService & Network errors
    for err in [
        AppError::ExternalService("upstream 500".to_owned(), true),
        AppError::Network("connect timed out".to_owned(), true),
    ] {
        probe.set_next(Err(err)).await;
        let (status, body) = post_test(&router, "telegram").await;
        assert_eq!(status, StatusCode::BAD_GATEWAY);
        let json: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(json["target"], "telegram");
        assert_eq!(json["ok"], false);
        assert_eq!(json["message"], "连接测试失败");
        assert!(json["error"].is_string());
    }
}
