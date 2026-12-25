use axum::{
    Router,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};

use bigbrother_application::library::delete_media::{
    DeleteMediaTarget, MediaDeleteCandidate, MediaDirEntry, MediaDriveBadge,
};
use bigbrother_domain::{
    drive::DriveProviderKind,
    error::{AppError, AppResult},
    media::MediaType,
};

use super::console::{DeleteMediaServiceFactory, app_error_to_response, json_response};

#[derive(Clone, Default)]
pub(crate) struct MediaDirsState {
    pub(crate) delete_media_service_factory: Option<DeleteMediaServiceFactory>,
}

pub(crate) fn router(state: MediaDirsState) -> Router {
    Router::new()
        .route("/api/media-dirs", get(list_media_dirs))
        .route("/api/media-dirs/delete", post(delete_media_dirs))
        .with_state(state)
}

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
struct MediaDriveBadgeJson {
    drive_id: String,
    drive_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<DriveProviderKind>,
}

#[derive(Debug, Serialize)]
struct MediaDirItemJson {
    dir_id: String,
    display_name: String,
    deletable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    relative_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    media_item_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    media_type: Option<MediaType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tmdb_id: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    year: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    library_file_count: Option<u64>,
    drive_ids: Vec<String>,
    drives: Vec<MediaDriveBadgeJson>,
}

#[derive(Debug, Deserialize)]
pub(super) struct DeleteMediaDirsRequest {
    items: Vec<DeleteMediaDirItemRequest>,
}

#[derive(Debug, Deserialize)]
pub(super) struct DeleteMediaDirItemRequest {
    #[serde(default)]
    dir_id: Option<String>,
    #[serde(default)]
    relative_path: Option<String>,
    #[serde(default)]
    media_item_id: Option<i64>,
    #[serde(default)]
    media_type: Option<MediaType>,
    #[serde(default)]
    tmdb_id: Option<u32>,
}

pub(super) async fn list_media_dirs(
    State(state): State<MediaDirsState>,
    Query(query): Query<ListMediaDirsQuery>,
) -> Response {
    let Some(svc) = state
        .delete_media_service_factory
        .as_ref()
        .map(|factory| factory())
    else {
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
    State(state): State<MediaDirsState>,
    axum::Json(body): axum::Json<DeleteMediaDirsRequest>,
) -> Response {
    let Some(svc) = state
        .delete_media_service_factory
        .as_ref()
        .map(|factory| factory())
    else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "delete media service not available",
        )
            .into_response();
    };

    let mut targets = Vec::with_capacity(body.items.len());
    for item in body.items {
        match request_item_to_target(item) {
            Ok(target) => targets.push(target),
            Err(err) => return app_error_to_response(err),
        }
    }

    match svc.delete_media_items(&targets).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => app_error_to_response(err),
    }
}

fn request_item_to_target(item: DeleteMediaDirItemRequest) -> AppResult<DeleteMediaTarget> {
    let expected_relative_path = item
        .relative_path
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    if let Some(media_item_id) = item.media_item_id {
        return Ok(DeleteMediaTarget::MediaItemId {
            media_item_id,
            expected_relative_path,
        });
    }

    match (item.media_type, item.tmdb_id) {
        (Some(media_type), Some(tmdb_id)) => {
            return Ok(DeleteMediaTarget::Tmdb {
                media_type,
                tmdb_id,
            });
        }
        (Some(_), None) | (None, Some(_)) => {
            return Err(AppError::InvalidParameter(
                "media_type and tmdb_id must be provided together".to_owned(),
            ));
        }
        (None, None) => {}
    }

    if let Some(dir_id) = item
        .dir_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && let Ok(media_item_id) = dir_id.parse::<i64>()
        && media_item_id > 0
    {
        return Ok(DeleteMediaTarget::MediaItemId {
            media_item_id,
            expected_relative_path,
        });
    }

    if let Some(relative_path) = expected_relative_path {
        return Ok(DeleteMediaTarget::RelativePath { relative_path });
    }

    Err(AppError::InvalidParameter(
        "delete item must specify media_item_id, (media_type, tmdb_id), or relative_path"
            .to_owned(),
    ))
}

fn badge_json(badge: MediaDriveBadge) -> MediaDriveBadgeJson {
    MediaDriveBadgeJson {
        drive_id: badge.drive_id,
        drive_name: badge.drive_name,
        provider: badge.provider,
    }
}

fn browse_item(entry: MediaDirEntry) -> MediaDirItemJson {
    MediaDirItemJson {
        dir_id: entry.dir_id,
        display_name: entry.display_name,
        deletable: entry.deletable,
        relative_path: entry.relative_path,
        media_item_id: entry.media_item_id,
        media_type: entry.media_type,
        tmdb_id: entry.tmdb_id,
        title: entry.title,
        year: entry.year,
        library_file_count: entry.library_file_count,
        drive_ids: entry.drive_ids,
        drives: entry.drives.into_iter().map(badge_json).collect(),
    }
}

fn search_item(candidate: MediaDeleteCandidate) -> MediaDirItemJson {
    MediaDirItemJson {
        dir_id: candidate.media_item_id.to_string(),
        display_name: candidate.display_name,
        deletable: true,
        relative_path: Some(candidate.relative_path),
        media_item_id: Some(candidate.media_item_id),
        media_type: Some(candidate.media_type),
        tmdb_id: Some(candidate.tmdb_id),
        title: Some(candidate.title),
        year: candidate.year,
        library_file_count: Some(candidate.library_file_count),
        drive_ids: candidate.drive_ids,
        drives: candidate.drives.into_iter().map(badge_json).collect(),
    }
}

#[cfg(test)]
#[path = "media_dirs_tests.rs"]
mod tests;
