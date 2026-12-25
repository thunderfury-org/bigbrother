use std::sync::Arc;

use axum::{Router, body::to_bytes, http::StatusCode};
use sea_orm::{ConnectOptions, Database};
use tower::ServiceExt;

use crate::{
    infrastructure::{
        import::gateway::TmdbMetadataGateway,
        repo::{file_index::SeaOrmFileIndexRepository, subscription::SeaOrmSubscriptionRepository},
    },
    migration::{Migrator, MigratorTrait},
};
use bigbrother_application::{
    file_index::index::FileIndexService,
    ports::{SubscriptionCreateInput, SubscriptionRepo, SubscriptionRepository},
    subscription::manage::ManageSubscriptionsService,
};
use bigbrother_clients::tmdb;
use bigbrother_domain::subscription::SubscriptionMediaType;

use super::*;

async fn fresh_db() -> sea_orm::DatabaseConnection {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false);
    let db = Database::connect(options).await.unwrap();
    Migrator::up(&db, None).await.unwrap();
    db
}

fn request(uri: &str) -> axum::http::Request<axum::body::Body> {
    axum::http::Request::builder()
        .uri(uri)
        .body(axum::body::Body::empty())
        .unwrap()
}

async fn router_without_service() -> Router {
    let db = fresh_db().await;
    let file_service = Arc::new(FileIndexService::new(SeaOrmFileIndexRepository::new(db)));
    router(SubscriptionsState {
        subscription_service: None,
        subscription_repo: None,
        file_index_service: file_service,
        import_pipeline_factory: None,
        recorded_import: None,
    })
}

async fn subscription_router_with(
    db: sea_orm::DatabaseConnection,
) -> (Router, SeaOrmSubscriptionRepository) {
    let file_service = Arc::new(FileIndexService::new(SeaOrmFileIndexRepository::new(
        db.clone(),
    )));
    let sub_repo = SeaOrmSubscriptionRepository::new(db);
    let tmdb = TmdbMetadataGateway::new(tmdb::Client::new("test"));
    let sub_service = ManageSubscriptionsService::new(sub_repo.clone(), tmdb);
    let sub_repo_port: SubscriptionRepo = Arc::new(sub_repo.clone());
    let router = router(SubscriptionsState {
        subscription_service: Some(Arc::new(sub_service)),
        subscription_repo: Some(sub_repo_port),
        file_index_service: file_service,
        import_pipeline_factory: None,
        recorded_import: None,
    });
    (router, sub_repo)
}

async fn subscription_router_with_seeded() -> (Router, SeaOrmSubscriptionRepository) {
    let db = fresh_db().await;
    let (router, sub_repo) = subscription_router_with(db).await;
    sub_repo
        .create(&SubscriptionCreateInput {
            tmdb_id: 27205,
            media_type: SubscriptionMediaType::Movie,
            title_zh: Some("盗梦空间".into()),
            title_en: Some("Inception".into()),
            year: Some("2010".into()),
            poster_path: Some("/inception.jpg".into()),
            overview: Some("A thief who steals corporate secrets.".into()),
        })
        .await
        .unwrap();
    (router, sub_repo)
}

#[tokio::test]
async fn subscription_list_returns_503_without_service() {
    let router = router_without_service().await;

    let response = router.oneshot(request("/api/subscriptions")).await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn subscription_create_returns_503_without_service() {
    let router = router_without_service().await;

    let response = router
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri("/api/subscriptions")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(
                    r#"{"tmdb_id":27205,"media_type":"movie","title_en":"Inception"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn subscription_delete_returns_503_without_service() {
    let router = router_without_service().await;

    let response = router
        .oneshot(
            axum::http::Request::builder()
                .method("DELETE")
                .uri("/api/subscriptions/1")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn subscription_candidates_returns_503_without_service() {
    let router = router_without_service().await;

    let response = router
        .oneshot(request("/api/subscriptions/candidates?query=test"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn subscription_list_returns_seeded_item() {
    let (router, _repo) = subscription_router_with_seeded().await;
    let response = router.oneshot(request("/api/subscriptions")).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 65536).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let items = json["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["tmdb_id"].as_u64().unwrap(), 27205);
    assert_eq!(items[0]["media_type"].as_str().unwrap(), "movie");
    assert_eq!(items[0]["title_en"].as_str().unwrap(), "Inception");
    assert_eq!(items[0]["year"].as_str().unwrap(), "2010");
    assert_eq!(items[0]["poster_path"].as_str().unwrap(), "/inception.jpg");
    assert_eq!(
        items[0]["overview"].as_str().unwrap(),
        "A thief who steals corporate secrets."
    );
}

#[tokio::test]
async fn subscription_create_then_list_returns_display_fields() {
    let (router, _sub_repo) = subscription_router_with(fresh_db().await).await;
    let create = router
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri("/api/subscriptions")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(
                    r#"{"tmdb_id":1396,"media_type":"tv","title_zh":"绝命毒师","title_en":"Breaking Bad","year":"2008","poster_path":"/breaking-bad.jpg","overview":"A chemistry teacher turned meth maker."}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create.status(), StatusCode::CREATED);

    let response = router.oneshot(request("/api/subscriptions")).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 65536).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let item = &json["items"][0];
    assert_eq!(item["tmdb_id"].as_u64().unwrap(), 1396);
    assert_eq!(item["media_type"].as_str().unwrap(), "tv");
    assert_eq!(item["year"].as_str().unwrap(), "2008");
    assert_eq!(item["poster_path"].as_str().unwrap(), "/breaking-bad.jpg");
    assert_eq!(
        item["overview"].as_str().unwrap(),
        "A chemistry teacher turned meth maker."
    );
}

#[tokio::test]
async fn subscription_create_returns_201_with_valid_input() {
    let (router, _sub_repo) = subscription_router_with(fresh_db().await).await;
    let response = router
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri("/api/subscriptions")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(
                    r#"{"tmdb_id":27205,"media_type":"movie","title_en":"Inception"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let body = to_bytes(response.into_body(), 65536).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(json["id"].as_i64().unwrap() > 0);
}

#[tokio::test]
async fn subscription_create_returns_400_with_empty_titles() {
    let (router, _sub_repo) = subscription_router_with(fresh_db().await).await;
    let response = router
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri("/api/subscriptions")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(
                    r#"{"tmdb_id":1,"media_type":"movie"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn subscription_create_returns_400_with_invalid_media_type() {
    let (router, _sub_repo) = subscription_router_with(fresh_db().await).await;
    let response = router
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri("/api/subscriptions")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(
                    r#"{"tmdb_id":1,"media_type":"invalid","title_en":"Test"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn subscription_delete_returns_204() {
    let (router, _repo) = subscription_router_with_seeded().await;
    let response = router
        .oneshot(
            axum::http::Request::builder()
                .method("DELETE")
                .uri("/api/subscriptions/1")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn subscription_create_duplicate_returns_400() {
    let (router, _repo) = subscription_router_with_seeded().await;
    let response = router
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri("/api/subscriptions")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(
                    r#"{"tmdb_id":27205,"media_type":"movie","title_en":"Inception"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}
