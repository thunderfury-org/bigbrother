use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};

use crate::application::delete_media::{MediaDeleteCandidate, MediaDirDeleteItem, MediaDirEntry};

use super::console::{ConsoleContext, app_error_to_response, json_response};

#[derive(Debug, Default, Deserialize)]
pub(super) struct ListMediaDirsQuery {
    q: Option<String>,
    parent_id: Option<String>,
}

#[derive(Debug, Serialize)]
struct MediaDirsResponse {
    items: Vec<MediaDirItemJson>,
}

#[derive(Debug, Serialize)]
struct MediaDirItemJson {
    dir_id: String,
    display_name: String,
    deletable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    relative_path: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct DeleteMediaDirsRequest {
    items: Vec<DeleteMediaDirItemRequest>,
}

#[derive(Debug, Deserialize)]
pub(super) struct DeleteMediaDirItemRequest {
    dir_id: String,
    relative_path: String,
}

pub(super) async fn list_media_dirs(
    State(ctx): State<ConsoleContext>,
    Query(query): Query<ListMediaDirsQuery>,
) -> Response {
    let Some(svc) = ctx.snapshot_delete_media_service() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "delete media service not available",
        )
            .into_response();
    };

    let keyword = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let parent_id = query
        .parent_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let result = if let Some(keyword) = keyword {
        svc.search_candidates(keyword)
            .await
            .map(|candidates| candidates.into_iter().map(search_item).collect())
    } else {
        svc.list_children(parent_id)
            .await
            .map(|entries| entries.into_iter().map(browse_item).collect())
    };

    match result {
        Ok(items) => json_response(StatusCode::OK, &MediaDirsResponse { items }),
        Err(err) => app_error_to_response(err),
    }
}

pub(super) async fn delete_media_dirs(
    State(ctx): State<ConsoleContext>,
    axum::Json(body): axum::Json<DeleteMediaDirsRequest>,
) -> Response {
    let Some(svc) = ctx.snapshot_delete_media_service() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "delete media service not available",
        )
            .into_response();
    };

    let items = body
        .items
        .into_iter()
        .map(|item| MediaDirDeleteItem {
            dir_id: item.dir_id,
            relative_path: item.relative_path,
        })
        .collect::<Vec<_>>();

    match svc.delete_dirs(&items).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => app_error_to_response(err),
    }
}

fn browse_item(entry: MediaDirEntry) -> MediaDirItemJson {
    MediaDirItemJson {
        dir_id: entry.dir_id,
        display_name: entry.display_name,
        deletable: entry.deletable,
        relative_path: None,
    }
}

fn search_item(candidate: MediaDeleteCandidate) -> MediaDirItemJson {
    MediaDirItemJson {
        dir_id: candidate.dir_id,
        display_name: candidate.display_name,
        deletable: true,
        relative_path: Some(candidate.relative_path),
    }
}

#[cfg(test)]
#[path = "media_dirs_tests.rs"]
mod tests;
