use std::sync::Arc;

use axum::{Router, body::to_bytes, http::StatusCode, response::Response};
use chrono::{TimeZone, Utc};
use sea_orm::{ConnectOptions, Database};
use tower::ServiceExt;

use crate::{
    infrastructure::repo::import_record::SeaOrmImportRecordRepository,
    migration::{Migrator, MigratorTrait},
};
use bigbrother_application::ports::{
    ImportRecordCreate, ImportRecordFinalize, ImportRecordRepo, ImportRecordRepository,
};
use bigbrother_domain::import_record::{
    EpisodeOutcome, ImportSourceKind, ImportStatus, RecordSummary, SummaryItem,
};

use super::*;

async fn fresh_db() -> sea_orm::DatabaseConnection {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false);
    let db = Database::connect(options).await.unwrap();
    Migrator::up(&db, None).await.unwrap();
    db
}

async fn fresh_repo() -> SeaOrmImportRecordRepository {
    SeaOrmImportRecordRepository::new(fresh_db().await)
}

async fn seed_record(
    repo: &SeaOrmImportRecordRepository,
    seconds: i64,
    terminal_status: Option<ImportStatus>,
    error: Option<(&str, &str)>,
) -> i64 {
    let id = repo
        .create(&ImportRecordCreate {
            source_kind: ImportSourceKind::Pan123,
            source: format!("https://www.123684.com/s/{seconds}"),
            created_at: Utc.timestamp_opt(seconds, 0).unwrap(),
        })
        .await
        .unwrap();
    if let Some(status) = terminal_status {
        let summary = RecordSummary {
            items: vec![SummaryItem::Movie {
                title: "TestMovie".into(),
                year: "2024".into(),
                size: 1_000_000_000,
                cost_ms: 5000,
                succeeded: true,
            }],
            total_size: 1_000_000_000,
            total_cost_ms: 5000,
            skipped_files: vec![],
        };
        repo.finalize(
            id,
            &ImportRecordFinalize {
                status,
                summary_json: serde_json::to_string(&summary).unwrap(),
                error_kind: error.map(|e| e.0.to_owned()),
                error_message: error.map(|e| e.1.to_owned()),
                finished_at: Utc.timestamp_opt(seconds + 100, 0).unwrap(),
            },
        )
        .await
        .unwrap();
    }
    id
}

async fn seed_finalized(
    repo: &SeaOrmImportRecordRepository,
    seconds: i64,
    status: ImportStatus,
    summary_json: String,
    error: Option<(&str, &str)>,
) -> i64 {
    let id = repo
        .create(&ImportRecordCreate {
            source_kind: ImportSourceKind::Pan115,
            source: format!("https://115cdn.com/s/{seconds}"),
            created_at: Utc.timestamp_opt(seconds, 0).unwrap(),
        })
        .await
        .unwrap();
    repo.finalize(
        id,
        &ImportRecordFinalize {
            status,
            summary_json,
            error_kind: error.map(|e| e.0.to_owned()),
            error_message: error.map(|e| e.1.to_owned()),
            finished_at: Utc.timestamp_opt(seconds + 100, 0).unwrap(),
        },
    )
    .await
    .unwrap();
    id
}

fn episode(episode: u32, succeeded: bool) -> EpisodeOutcome {
    EpisodeOutcome { episode, succeeded }
}

fn tv_summary(
    name: &str,
    episodes: Vec<EpisodeOutcome>,
    missing_episodes: Vec<u32>,
) -> RecordSummary {
    RecordSummary {
        items: vec![SummaryItem::Tv {
            name: name.into(),
            year: "2025".into(),
            season: 1,
            episodes,
            missing_episodes,
            max_episode_number: 15,
            number_of_episodes: 20,
            total_size: 0,
            cost_ms: 106,
        }],
        total_size: 0,
        total_cost_ms: 106,
        skipped_files: vec![],
    }
}

async fn first_list_item(repo: SeaOrmImportRecordRepository) -> serde_json::Value {
    let router = router_with(repo);
    let response = router.oneshot(request("/api/imports")).await.unwrap();
    json_body(response).await["items"][0].clone()
}

async fn body_string(response: Response) -> String {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

async fn json_body(response: Response) -> serde_json::Value {
    serde_json::from_str(&body_string(response).await).unwrap()
}

fn router_with(repo: SeaOrmImportRecordRepository) -> Router {
    let repo: ImportRecordRepo = Arc::new(repo);
    router(ImportsState { repo })
}

fn request(uri: &str) -> axum::http::Request<axum::body::Body> {
    axum::http::Request::builder()
        .uri(uri)
        .body(axum::body::Body::empty())
        .unwrap()
}

#[tokio::test]
async fn list_returns_records_as_json_newest_first() {
    let repo = fresh_repo().await;
    seed_record(&repo, 1_700_000_000, Some(ImportStatus::Succeeded), None).await;
    seed_record(&repo, 1_700_000_100, Some(ImportStatus::Failed), None).await;
    let router = router_with(repo);

    let response = router.oneshot(request("/api/imports")).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["status"], "failed");
    assert_eq!(items[1]["status"], "succeeded");
    // list returns flat fields, not nested summary
    assert!(items[0]["title"].is_string());
    assert!(items[0]["cost_ms"].is_number());
    assert!(items[0]["summary"].is_null());
}

#[tokio::test]
async fn list_filters_by_status() {
    let repo = fresh_repo().await;
    seed_record(&repo, 1_700_000_000, Some(ImportStatus::Succeeded), None).await;
    seed_record(&repo, 1_700_000_100, Some(ImportStatus::Failed), None).await;
    let router = router_with(repo);

    let response = router
        .oneshot(request("/api/imports?status=failed"))
        .await
        .unwrap();
    let body = json_body(response).await;
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["status"], "failed");
}

#[tokio::test]
async fn list_rejects_unknown_status_with_400() {
    let repo = fresh_repo().await;
    let router = router_with(repo);
    let response = router
        .oneshot(request("/api/imports?status=mystery"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn get_detail_returns_404_when_missing() {
    let repo = fresh_repo().await;
    let router = router_with(repo);
    let response = router.oneshot(request("/api/imports/9999")).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn get_detail_returns_record_with_parsed_summary() {
    let repo = fresh_repo().await;
    let id = seed_record(&repo, 1_700_000_000, Some(ImportStatus::Succeeded), None).await;
    let router = router_with(repo);

    let response = router
        .oneshot(request(&format!("/api/imports/{id}")))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["id"], id);
    assert_eq!(body["status"], "succeeded");
    assert!(body["summary"].is_object());
}

#[tokio::test]
async fn get_detail_returns_error_block_when_record_had_failure() {
    let repo = fresh_repo().await;
    let id = seed_record(
        &repo,
        1_700_000_000,
        Some(ImportStatus::Failed),
        Some(("network", "upstream timeout")),
    )
    .await;
    let router = router_with(repo);

    let response = router
        .oneshot(request(&format!("/api/imports/{id}")))
        .await
        .unwrap();
    let body = json_body(response).await;
    assert_eq!(body["error"]["kind"], "network");
    assert_eq!(body["error"]["message"], "upstream timeout");
}

#[tokio::test]
async fn list_tv_episode_summary_uses_this_run_not_missing_episodes() {
    let repo = fresh_repo().await;
    seed_finalized(
        &repo,
        1_700_000_000,
        ImportStatus::Succeeded,
        serde_json::to_string(&tv_summary(
            "入青云",
            vec![episode(15, true)],
            (1..14).collect(),
        ))
        .unwrap(),
        None,
    )
    .await;
    let item = first_list_item(repo).await;
    assert_eq!(item["title"], "入青云");
    assert_eq!(item["season"], 1);
    assert_eq!(item["episode_summary"], "E15");
    assert!(item["error"].is_null());
    let summary = item["episode_summary"].as_str().unwrap();
    assert!(!summary.contains('/'), "{summary}");
    assert!(!summary.contains("1/"), "{summary}");
}

#[tokio::test]
async fn list_empty_tv_stays_succeeded_without_zero_of_n() {
    let repo = fresh_repo().await;
    seed_finalized(
        &repo,
        1_700_000_000,
        ImportStatus::Succeeded,
        serde_json::to_string(&tv_summary("欢迎回我的频道", vec![], (1..20).collect())).unwrap(),
        None,
    )
    .await;
    let item = first_list_item(repo).await;
    assert_eq!(item["status"], "succeeded");
    assert_eq!(item["title"], "欢迎回我的频道");
    assert_eq!(item["season"], 1);
    assert!(item["episode_summary"].is_null());
    assert!(item["error"].is_null());
}

#[tokio::test]
async fn list_failed_row_with_empty_summary_includes_error_excerpt() {
    let repo = fresh_repo().await;
    seed_finalized(
        &repo,
        1_700_000_000,
        ImportStatus::Failed,
        "{}".into(),
        Some((
            "internal",
            "internal error: error, api error, code: 200020, message: OpenAPI only",
        )),
    )
    .await;
    let item = first_list_item(repo).await;
    assert_eq!(item["title"], "");
    assert_eq!(item["error"]["kind"], "internal");
    assert_eq!(
        item["error"]["message"],
        "internal error: error, api error, code: 200020, message: OpenAPI only"
    );
    assert!(item["summary"].is_null());
}

#[tokio::test]
async fn list_failed_tv_episodes_keep_title_and_mark_failures() {
    let repo = fresh_repo().await;
    seed_finalized(
        &repo,
        1_700_000_000,
        ImportStatus::Failed,
        serde_json::to_string(&tv_summary(
            "大唐迷雾",
            (1..=14).map(|n| episode(n, false)).collect(),
            vec![],
        ))
        .unwrap(),
        None,
    )
    .await;
    let item = first_list_item(repo).await;
    assert_eq!(item["title"], "大唐迷雾");
    assert_eq!(item["episode_summary"], "E01-E14 失败");
    assert!(item["error"].is_null());
}

#[tokio::test]
async fn list_error_excerpt_drops_html_and_truncates() {
    let repo = fresh_repo().await;
    let long = "x".repeat(200);
    seed_finalized(
        &repo,
        1_700_000_000,
        ImportStatus::Failed,
        "{}".into(),
        Some(("internal", &format!("{long}\nsecond line"))),
    )
    .await;
    let item = first_list_item(repo).await;
    let message = item["error"]["message"].as_str().unwrap();
    assert_eq!(message.chars().count(), 163);
    assert!(message.ends_with("..."));
    assert!(!message.contains("second line"));

    let repo = fresh_repo().await;
    seed_finalized(
        &repo,
        1_700_000_100,
        ImportStatus::Failed,
        "{}".into(),
        Some(("internal", "<!DOCTYPE html>\n<html>")),
    )
    .await;
    let item = first_list_item(repo).await;
    assert_eq!(item["error"]["kind"], "internal");
    assert_eq!(item["error"]["message"], "");
}

#[tokio::test]
async fn get_detail_does_not_truncate_error_message() {
    let repo = fresh_repo().await;
    let long = format!("{}\nsecond line", "x".repeat(200));
    let id = seed_finalized(
        &repo,
        1_700_000_000,
        ImportStatus::Failed,
        "{}".into(),
        Some(("internal", &long)),
    )
    .await;
    let router = router_with(repo);
    let response = router
        .oneshot(request(&format!("/api/imports/{id}")))
        .await
        .unwrap();
    let body = json_body(response).await;
    assert_eq!(body["error"]["message"], long);
}

#[test]
fn tv_episode_summary_formats_mixed_outcomes() {
    assert_eq!(
        super::tv_episode_summary(&[episode(15, true), episode(16, false)]),
        Some("E15 / E16 失败".into())
    );
    assert_eq!(super::tv_episode_summary(&[]), None);
}

#[tokio::test]
async fn legacy_pan189_import_record_remains_readable_via_list_and_detail_apis() {
    use crate::infrastructure::entity::model::import_record as import_record_model;
    use sea_orm::{ActiveValue::Set, EntityTrait};

    let db = fresh_db().await;
    let created_at = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
    let finished_at = Utc.timestamp_opt(1_700_000_050, 0).unwrap();
    let summary = RecordSummary {
        items: vec![SummaryItem::Movie {
            title: "TestMovie".into(),
            year: "2024".into(),
            size: 1_000_000_000,
            cost_ms: 5000,
            succeeded: true,
        }],
        total_size: 1_000_000_000,
        total_cost_ms: 5000,
        skipped_files: vec![],
    };

    let inserted = import_record_model::Entity::insert(import_record_model::ActiveModel {
        source_kind: Set("pan189".to_owned()),
        source: Set("https://cloud.189.cn/t/legacy189".to_owned()),
        status: Set(ImportStatus::Succeeded.as_str().to_owned()),
        summary_json: Set(Some(serde_json::to_string(&summary).unwrap())),
        error_kind: Set(None),
        error_message: Set(None),
        created_at: Set(created_at),
        updated_at: Set(finished_at),
        finished_at: Set(Some(finished_at)),
        ..Default::default()
    })
    .exec(&db)
    .await
    .unwrap();
    let id = inserted.last_insert_id;

    let repo = SeaOrmImportRecordRepository::new(db);
    repo.create(&ImportRecordCreate {
        source_kind: ImportSourceKind::Pan123,
        source: "https://www.123684.com/s/other123".to_owned(),
        created_at: Utc.timestamp_opt(1_700_000_100, 0).unwrap(),
    })
    .await
    .unwrap();

    let router = router_with(repo);

    let list_response = router
        .clone()
        .oneshot(request("/api/imports"))
        .await
        .unwrap();
    assert_eq!(list_response.status(), StatusCode::OK);
    let list_body = json_body(list_response).await;
    let items = list_body["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    let legacy_item = items.iter().find(|item| item["id"] == id).unwrap();
    assert_eq!(legacy_item["source_kind"], "other");
    assert_eq!(legacy_item["source"], "https://cloud.189.cn/t/legacy189");
    assert_eq!(legacy_item["title"], "TestMovie");

    let other_filtered = router
        .clone()
        .oneshot(request("/api/imports?source_kind=other"))
        .await
        .unwrap();
    assert_eq!(other_filtered.status(), StatusCode::OK);
    let other_body = json_body(other_filtered).await;
    let other_items = other_body["items"].as_array().unwrap();
    assert_eq!(other_items.len(), 1);
    assert_eq!(other_items[0]["id"], id);
    assert_eq!(other_items[0]["source_kind"], "other");
    assert_eq!(other_items[0]["source"], "https://cloud.189.cn/t/legacy189");

    let detail_response = router
        .oneshot(request(&format!("/api/imports/{id}")))
        .await
        .unwrap();
    assert_eq!(detail_response.status(), StatusCode::OK);
    let detail_body = json_body(detail_response).await;
    assert_eq!(detail_body["id"], id);
    assert_eq!(detail_body["source_kind"], "other");
    assert_eq!(detail_body["source"], "https://cloud.189.cn/t/legacy189");
    assert!(detail_body["summary"].is_object());
    assert_eq!(detail_body["summary"]["items"][0]["title"], "TestMovie");
}
