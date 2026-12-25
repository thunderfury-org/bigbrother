use std::sync::Arc;

use axum::{Router, body::to_bytes, http::StatusCode, response::Response};
use sea_orm::{ConnectOptions, Database};
use tower::ServiceExt;

use crate::{
    infrastructure::repo::file_index::SeaOrmFileIndexRepository,
    migration::{Migrator, MigratorTrait},
};
use bigbrother_application::{
    file_index::index::FileIndexService,
    ports::{FileIndexRecordInput, FileIndexRepository},
};

use super::*;

async fn fresh_db() -> sea_orm::DatabaseConnection {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false);
    let db = Database::connect(options).await.unwrap();
    Migrator::up(&db, None).await.unwrap();
    db
}

async fn fresh_file_repo() -> SeaOrmFileIndexRepository {
    SeaOrmFileIndexRepository::new(fresh_db().await)
}

async fn body_string(response: Response) -> String {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

async fn json_body(response: Response) -> serde_json::Value {
    serde_json::from_str(&body_string(response).await).unwrap()
}

fn router_with_files(file_repo: SeaOrmFileIndexRepository) -> Router {
    let file_service = Arc::new(FileIndexService::new(file_repo));
    router(FilesState {
        file_index_service: file_service,
        import_pipeline_factory: None,
        recorded_import: None,
    })
}

fn file_input(file_name: &str, hash: &str) -> FileIndexRecordInput {
    FileIndexRecordInput {
        size: 1024,
        hash_type: "md5".into(),
        hash_value: hash.into(),
        file_name: file_name.into(),
        file_path: "/Movies".into(),
        description: Some("from share xyz".into()),
    }
}

fn request(uri: &str) -> axum::http::Request<axum::body::Body> {
    axum::http::Request::builder()
        .uri(uri)
        .body(axum::body::Body::empty())
        .unwrap()
}

#[tokio::test]
async fn search_files_returns_matching_records_as_json() {
    let file_repo = fresh_file_repo().await;
    file_repo
        .record_files(&[file_input("movie.mkv", &"a".repeat(32))])
        .await
        .unwrap();
    let router = router_with_files(file_repo);

    let response = router.oneshot(request("/api/files?q=movie")).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["hash_type"], "md5");
    assert_eq!(items[0]["size"], 1024);
    let locations = items[0]["locations"].as_array().unwrap();
    assert_eq!(locations.len(), 1);
    assert_eq!(locations[0]["file_name"], "movie.mkv");
    assert_eq!(locations[0]["file_path"], "/Movies");
    assert_eq!(locations[0]["descriptions"][0], "from share xyz");
}

#[tokio::test]
async fn search_files_returns_empty_items_when_no_match() {
    let file_repo = fresh_file_repo().await;
    file_repo
        .record_files(&[file_input("movie.mkv", &"a".repeat(32))])
        .await
        .unwrap();
    let router = router_with_files(file_repo);

    let response = router
        .oneshot(request("/api/files?q=somethingnotpresent"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["items"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn search_files_without_query_returns_empty_items_not_400() {
    let file_repo = fresh_file_repo().await;
    file_repo
        .record_files(&[file_input("movie.mkv", &"a".repeat(32))])
        .await
        .unwrap();
    let router = router_with_files(file_repo);

    let response = router.oneshot(request("/api/files")).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["items"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn search_files_clamps_oversized_limit_to_max() {
    let file_repo = fresh_file_repo().await;
    let inputs: Vec<_> = (0..(MAX_LIMIT + 5))
        .map(|i| FileIndexRecordInput {
            size: 100 + i,
            hash_type: "md5".into(),
            hash_value: format!("{i:032x}"),
            file_name: "movie.mkv".into(),
            file_path: "/Movies".into(),
            description: None,
        })
        .collect();
    file_repo.record_files(&inputs).await.unwrap();
    let router = router_with_files(file_repo);

    let response = router
        .oneshot(request("/api/files?q=movie&limit=99999"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["items"].as_array().unwrap().len(), MAX_LIMIT as usize);
}

#[tokio::test]
async fn search_files_respects_limit_param() {
    let file_repo = fresh_file_repo().await;
    let inputs: Vec<_> = (0..3)
        .map(|i| FileIndexRecordInput {
            size: 100 + i,
            hash_type: "md5".into(),
            hash_value: format!("{i:032x}"),
            file_name: format!("movie-{i}.mkv"),
            file_path: "/Movies".into(),
            description: None,
        })
        .collect();
    file_repo.record_files(&inputs).await.unwrap();
    let router = router_with_files(file_repo);

    let response = router
        .oneshot(request("/api/files?q=movie&limit=1"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["items"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn search_files_ranks_filename_phrase_hits_first() {
    let file_repo = fresh_file_repo().await;
    file_repo
        .record_files(&[
            FileIndexRecordInput {
                size: 100,
                hash_type: "md5".into(),
                hash_value: "a".repeat(32),
                file_name: "unrelated.mkv".into(),
                file_path: "/Other".into(),
                description: Some("Love Is Blind".into()),
            },
            FileIndexRecordInput {
                size: 200,
                hash_type: "md5".into(),
                hash_value: "b".repeat(32),
                file_name: "Love.Is.Blind.S09E11.mkv".into(),
                file_path: "/Reality".into(),
                description: Some("from share xyz".into()),
            },
        ])
        .await
        .unwrap();
    let router = router_with_files(file_repo);

    let response = router
        .oneshot(request("/api/files?q=Love+Is+Blind"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(
        items[0]["locations"][0]["file_name"],
        "Love.Is.Blind.S09E11.mkv"
    );
    assert!(items[0].get("score").is_none());
    assert!(items[0].get("rank").is_none());
    assert!(items[0]["id"].is_number());
    assert!(items[0]["size"].is_number());
    assert!(items[0]["hash_type"].is_string());
    assert!(items[0]["hash_value"].is_string());
    assert!(items[0]["locations"].is_array());
}

#[tokio::test]
async fn search_files_recalls_partial_query_tokens() {
    let file_repo = fresh_file_repo().await;
    file_repo
        .record_files(&[
            FileIndexRecordInput {
                size: 100,
                hash_type: "md5".into(),
                hash_value: "a".repeat(32),
                file_name: "The.Office.mkv".into(),
                file_path: "/Sitcoms".into(),
                description: None,
            },
            FileIndexRecordInput {
                size: 200,
                hash_type: "md5".into(),
                hash_value: "b".repeat(32),
                file_name: "Love.Is.Blind.S09E11.mkv".into(),
                file_path: "/Reality".into(),
                description: Some("from share xyz".into()),
            },
        ])
        .await
        .unwrap();
    let router = router_with_files(file_repo);

    let response = router
        .oneshot(request("/api/files?q=Love+Blind"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(
        items[0]["locations"][0]["file_name"],
        "Love.Is.Blind.S09E11.mkv"
    );
    assert!(items[0].get("score").is_none());
    assert!(items[0].get("rank").is_none());
    assert!(items[0]["id"].is_number());
    assert!(items[0]["size"].is_number());
    assert!(items[0]["hash_type"].is_string());
    assert!(items[0]["hash_value"].is_string());
    assert!(items[0]["locations"].is_array());
}

#[tokio::test]
async fn import_files_returns_503_without_import_service() {
    let router = router_with_files(fresh_file_repo().await);

    let response = router
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri("/api/files/import")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(r#"{"ids":[1]}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn import_files_returns_503_for_empty_ids_without_import_service() {
    let router = router_with_files(fresh_file_repo().await);

    let response = router
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri("/api/files/import")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(r#"{"ids":[]}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}
