use std::sync::Arc;

use axum::{
    Router,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};

use bigbrother_application::{
    file_index::import::{FileIndexImportService, ImportFileResult},
    file_index::index::FileIndexService,
    import::recorded_import::RecordedImportService,
    ports::{FileLocationRecord, FileSearchRecord},
};

use super::{
    ImportPipelineFactory,
    response::{app_error_to_response, bad_request, json_response},
};

const DEFAULT_LIMIT: u64 = 50;
const MAX_LIMIT: u64 = 200;

#[derive(Clone)]
pub(crate) struct FilesState {
    pub(crate) file_index_service: Arc<FileIndexService>,
    pub(crate) import_pipeline_factory: Option<ImportPipelineFactory>,
    pub(crate) recorded_import: Option<Arc<RecordedImportService>>,
}

pub(crate) fn router(state: FilesState) -> Router {
    Router::new()
        .route("/api/files", get(search_files))
        .route("/api/files/import", post(import_files))
        .with_state(state)
}

#[derive(Debug, Default, Deserialize)]
struct SearchQuery {
    q: Option<String>,
    limit: Option<u64>,
}

async fn search_files(
    State(state): State<FilesState>,
    Query(query): Query<SearchQuery>,
) -> Response {
    let keyword = query.q.unwrap_or_default();
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);

    match state.file_index_service.search_files(&keyword, limit).await {
        Ok(records) => json_response(StatusCode::OK, &file_search_to_json(records)),
        Err(err) => app_error_to_response(err),
    }
}

#[derive(Debug, Serialize)]
struct FileSearchPageJson {
    items: Vec<FileSearchItemJson>,
}

#[derive(Debug, Serialize)]
struct FileSearchItemJson {
    id: i64,
    size: u64,
    hash_type: String,
    hash_value: String,
    locations: Vec<FileLocationJson>,
}

#[derive(Debug, Serialize)]
struct FileLocationJson {
    file_name: String,
    file_path: String,
    descriptions: Vec<String>,
}

fn file_search_to_json(records: Vec<FileSearchRecord>) -> FileSearchPageJson {
    FileSearchPageJson {
        items: records
            .into_iter()
            .map(|record| FileSearchItemJson {
                id: record.id,
                size: record.size,
                hash_type: record.hash_type,
                hash_value: record.hash_value,
                locations: record
                    .locations
                    .into_iter()
                    .map(file_location_to_json)
                    .collect(),
            })
            .collect(),
    }
}

fn file_location_to_json(loc: FileLocationRecord) -> FileLocationJson {
    FileLocationJson {
        file_name: loc.file_name,
        file_path: loc.file_path,
        descriptions: loc.descriptions,
    }
}

#[derive(Debug, Deserialize)]
struct ImportFilesRequest {
    ids: Vec<i64>,
}

#[derive(Debug, Serialize)]
struct ImportFilesResponse {
    results: Vec<ImportFileResult>,
}

async fn import_files(
    State(state): State<FilesState>,
    axum::Json(body): axum::Json<ImportFilesRequest>,
) -> Response {
    let Some(((identify_service, import_service), recorded_import)) = state
        .import_pipeline_factory
        .as_ref()
        .map(|factory| factory())
        .zip(state.recorded_import.as_ref())
    else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "import service not available",
        )
            .into_response();
    };

    if body.ids.is_empty() {
        return bad_request("ids must not be empty".into());
    }

    let service = FileIndexImportService::new(state.file_index_service.as_ref().clone());

    let results = match service
        .import_from_fingerprints(
            &body.ids,
            &identify_service,
            import_service.as_ref(),
            recorded_import,
        )
        .await
    {
        Ok(results) => results,
        Err(err) => return app_error_to_response(err),
    };

    json_response(StatusCode::OK, &ImportFilesResponse { results })
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
