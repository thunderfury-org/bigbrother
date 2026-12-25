use std::sync::Arc;

use axum::{
    Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use serde::{Deserialize, Serialize};

use crate::interface::runtime::SubscriptionService;
use bigbrother_application::{
    file_index::index::FileIndexService,
    import::recorded_import::RecordedImportService,
    ports::{SubscriptionCreateInput, SubscriptionRepo},
    subscription::manage::SubscriptionCandidate,
};
use bigbrother_domain::subscription::SubscriptionMediaType;

use super::console::{ImportPipelineFactory, app_error_to_response, json_response};

#[derive(Clone)]
pub(crate) struct SubscriptionsState {
    pub(crate) subscription_service: Option<Arc<SubscriptionService>>,
    pub(crate) subscription_repo: Option<SubscriptionRepo>,
    pub(crate) file_index_service: Arc<FileIndexService>,
    pub(crate) import_pipeline_factory: Option<ImportPipelineFactory>,
    pub(crate) recorded_import: Option<Arc<RecordedImportService>>,
}

pub(crate) fn router(state: SubscriptionsState) -> Router {
    Router::new()
        .route(
            "/api/subscriptions",
            get(list_subscriptions).post(create_subscription),
        )
        .route("/api/subscriptions/candidates", get(search_candidates))
        .route("/api/subscriptions/{id}", delete(delete_subscription))
        .route("/api/subscriptions/{id}/rescan", post(rescan_subscription))
        .with_state(state)
}

#[derive(Deserialize)]
pub(super) struct CandidatesQuery {
    query: String,
}

#[derive(Deserialize)]
pub(super) struct CreateSubscriptionRequest {
    tmdb_id: u32,
    media_type: String,
    title_zh: Option<String>,
    title_en: Option<String>,
    #[serde(default)]
    year: Option<String>,
    #[serde(default)]
    poster_path: Option<String>,
    #[serde(default)]
    overview: Option<String>,
}

#[derive(Serialize)]
struct SubscriptionItem {
    id: i64,
    tmdb_id: u32,
    media_type: String,
    title_zh: Option<String>,
    title_en: Option<String>,
    year: Option<String>,
    poster_path: Option<String>,
    overview: Option<String>,
    create_time: String,
    update_time: String,
}

#[derive(Serialize)]
struct CandidateItem {
    tmdb_id: u32,
    media_type: String,
    title: String,
    original_title: String,
    year: Option<String>,
    poster_path: Option<String>,
    overview: Option<String>,
}

#[derive(Serialize)]
struct SubscriptionsListResponse {
    items: Vec<SubscriptionItem>,
}

#[derive(Serialize)]
struct CandidatesResponse {
    candidates: Vec<CandidateItem>,
}

#[derive(Serialize)]
struct CreateSubscriptionResponse {
    id: i64,
}

pub(super) async fn list_subscriptions(State(state): State<SubscriptionsState>) -> Response {
    let Some(svc) = state.subscription_service.as_ref() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "subscription service not available",
        )
            .into_response();
    };
    match svc.list().await {
        Ok(records) => {
            let items: Vec<SubscriptionItem> = records
                .into_iter()
                .map(|r| SubscriptionItem {
                    id: r.id,
                    tmdb_id: r.tmdb_id,
                    media_type: r.media_type.as_str().to_owned(),
                    title_zh: r.title_zh,
                    title_en: r.title_en,
                    year: r.year,
                    poster_path: r.poster_path,
                    overview: r.overview,
                    create_time: r.create_time.to_rfc3339(),
                    update_time: r.update_time.to_rfc3339(),
                })
                .collect();
            json_response(StatusCode::OK, &SubscriptionsListResponse { items })
        }
        Err(err) => app_error_to_response(err),
    }
}

pub(super) async fn search_candidates(
    State(state): State<SubscriptionsState>,
    Query(query): Query<CandidatesQuery>,
) -> Response {
    let Some(svc) = state.subscription_service.as_ref() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "subscription service not available",
        )
            .into_response();
    };
    match svc.candidates(&query.query).await {
        Ok(candidates) => {
            let items: Vec<CandidateItem> = candidates.into_iter().map(candidate_to_json).collect();
            json_response(StatusCode::OK, &CandidatesResponse { candidates: items })
        }
        Err(err) => app_error_to_response(err),
    }
}

fn candidate_to_json(c: SubscriptionCandidate) -> CandidateItem {
    CandidateItem {
        tmdb_id: c.tmdb_id,
        media_type: c.media_type.as_str().to_owned(),
        title: c.title,
        original_title: c.original_title,
        year: c.year,
        poster_path: c.poster_path,
        overview: c.overview,
    }
}

pub(super) async fn create_subscription(
    State(state): State<SubscriptionsState>,
    axum::Json(body): axum::Json<CreateSubscriptionRequest>,
) -> Response {
    let Some(svc) = state.subscription_service.as_ref() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "subscription service not available",
        )
            .into_response();
    };
    let media_type = match SubscriptionMediaType::from_str(&body.media_type) {
        Some(mt) => mt,
        None => {
            return (
                StatusCode::BAD_REQUEST,
                format!("invalid media_type: {}", body.media_type),
            )
                .into_response();
        }
    };
    let input = SubscriptionCreateInput {
        tmdb_id: body.tmdb_id,
        media_type,
        title_zh: body.title_zh,
        title_en: body.title_en,
        year: body.year,
        poster_path: body.poster_path,
        overview: body.overview,
    };
    match svc.create(input).await {
        Ok(id) => json_response(StatusCode::CREATED, &CreateSubscriptionResponse { id }),
        Err(err) => app_error_to_response(err),
    }
}

pub(super) async fn delete_subscription(
    State(state): State<SubscriptionsState>,
    Path(id): Path<i64>,
) -> Response {
    let Some(svc) = state.subscription_service.as_ref() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "subscription service not available",
        )
            .into_response();
    };
    match svc.delete(id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => app_error_to_response(err),
    }
}

pub(super) async fn rescan_subscription(
    State(state): State<SubscriptionsState>,
    Path(id): Path<i64>,
) -> Response {
    let Some((((identify_service, import_service), recorded_import), sub_repo)) = state
        .import_pipeline_factory
        .as_ref()
        .map(|factory| factory())
        .zip(state.recorded_import.as_ref())
        .zip(state.subscription_repo.as_ref())
    else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "import service not available",
        )
            .into_response();
    };

    match bigbrother_application::subscription::rescan::rescan_subscription(
        id,
        sub_repo.as_ref(),
        state.file_index_service.as_ref(),
        &identify_service,
        import_service.as_ref(),
        recorded_import,
    )
    .await
    {
        Ok(results) => json_response(StatusCode::OK, &results),
        Err(err) => app_error_to_response(err),
    }
}
