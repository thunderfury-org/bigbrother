use axum::{
    Router,
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    application::{
        delete_media::{DeleteMediaTarget, MediaDriveBadge},
        media_library::{
            CatalogAnomalyFilter, CatalogItemSummary, CatalogPage, CatalogQuery, CatalogSort,
            CatalogSummaryCounts, LibraryAnomaliesView, LibraryFileDetailView,
            MediaEpisodeDetailView, MediaItemDetailView, MediaSeasonDetailView,
            OrphanedDriveFileView, PlaybackProbeResult, ShadowedDriveFileView,
        },
    },
    domain::{drive::DriveProviderKind, media::MediaType},
    error::AppError,
};

use super::console::{
    DeleteMediaServiceFactory, LibraryWorkbenchDeps, app_error_to_response, json_response,
};

#[derive(Clone, Default)]
pub(crate) struct LibraryWorkbenchState {
    pub(crate) workbench: LibraryWorkbenchDeps,
    pub(crate) delete_media_service_factory: Option<DeleteMediaServiceFactory>,
}

pub(crate) fn router(state: LibraryWorkbenchState) -> Router {
    Router::new()
        .route("/api/library/items", get(list_library_items))
        .route(
            "/api/library/items/{id}",
            get(get_library_item_detail).delete(delete_library_item),
        )
        .route(
            "/api/library/items/{id}/seasons/{season_number}",
            delete(delete_library_season),
        )
        .route(
            "/api/library/items/{id}/seasons/{season_number}/episodes/{episode_number}",
            delete(delete_library_episode),
        )
        .route("/api/library/anomalies", get(get_library_anomalies))
        .route(
            "/api/library/anomalies/orphans/{drive_file_id}/cleanup",
            post(cleanup_orphan_drive_file),
        )
        .route(
            "/api/library/anomalies/shadowed/{drive_file_id}",
            delete(delete_shadowed_drive_file),
        )
        .route(
            "/api/library/files/{library_file_id}/probe",
            post(probe_library_file),
        )
        .with_state(state)
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct ListLibraryItemsQuery {
    q: Option<String>,
    media_type: Option<String>,
    category: Option<String>,
    drive_id: Option<String>,
    anomaly: Option<String>,
    sort: Option<String>,
    page: Option<u64>,
    page_size: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
struct CleanupOrphanRequest {
    #[serde(default)]
    db_only: bool,
}

#[derive(Debug, Default, Deserialize)]
struct ProbeLibraryFileRequest {
    #[serde(default)]
    user_agent: Option<String>,
}

#[derive(Debug, Serialize)]
struct MediaDriveBadgeJson {
    drive_id: String,
    drive_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<DriveProviderKind>,
}

#[derive(Debug, Serialize)]
struct CatalogSummaryJson {
    total_items: u64,
    movie_count: u64,
    tv_count: u64,
    shadowed_item_count: u64,
    orphaned_item_count: u64,
    shadowed_file_count: u64,
    orphaned_file_count: u64,
}

#[derive(Debug, Serialize)]
struct CatalogItemSummaryJson {
    media_item_id: i64,
    media_type: MediaType,
    tmdb_id: u32,
    title: String,
    original_title: Option<String>,
    year: Option<String>,
    category: Option<String>,
    subcategory: Option<String>,
    library_dir_rel_path: String,
    drives: Vec<MediaDriveBadgeJson>,
    library_file_count: u64,
    season_count: u64,
    episode_count: u64,
    total_size: u64,
    resolutions: Vec<String>,
    video_codecs: Vec<String>,
    hdr_formats: Vec<String>,
    shadowed_count: u64,
    orphaned_count: u64,
    updated_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
struct CatalogPageJson {
    items: Vec<CatalogItemSummaryJson>,
    total: u64,
    page: u64,
    page_size: u64,
    total_pages: u64,
    categories: Vec<String>,
    summary: CatalogSummaryJson,
}

#[derive(Debug, Serialize)]
struct ShadowedDriveFileJson {
    drive_file_id: i64,
    drive_id: String,
    drive_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<DriveProviderKind>,
    remote_file_id: String,
    remote_path: String,
    file_name: String,
    size: u64,
    updated_at: DateTime<Utc>,
    winner_library_file_id: i64,
    winner_drive_id: String,
    winner_drive_name: String,
    winner_remote_path: String,
    winner_size: u64,
    media_item_id: i64,
    media_type: MediaType,
    tmdb_id: u32,
    media_title: String,
    season_number: Option<u32>,
    episode_number: Option<u32>,
    file_role: &'static str,
}

#[derive(Debug, Serialize)]
struct OrphanedDriveFileJson {
    drive_file_id: i64,
    drive_id: String,
    drive_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<DriveProviderKind>,
    remote_file_id: String,
    remote_path: String,
    file_name: String,
    size: u64,
    orphaned_reason: Option<String>,
    updated_at: DateTime<Utc>,
    media_item_id: Option<i64>,
    media_type: Option<MediaType>,
    tmdb_id: Option<u32>,
    media_title: Option<String>,
    season_number: Option<u32>,
    episode_number: Option<u32>,
}

#[derive(Debug, Serialize)]
struct LibraryFileDetailJson {
    library_file_id: i64,
    file_role: &'static str,
    subtitle_lang: Option<String>,
    file_name: String,
    logical_rel_path: String,
    strm_rel_path: String,
    playback_url: Option<String>,
    extension: String,
    size: u64,
    resolution: Option<String>,
    quality: Option<String>,
    video_codec: Option<String>,
    audio_codec: Option<String>,
    hdr: Option<String>,
    release_group: Option<String>,
    drive_file_id: i64,
    drive_id: String,
    drive_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<DriveProviderKind>,
    remote_file_id: String,
    remote_path: String,
    sync_state: &'static str,
    shadowed_files: Vec<ShadowedDriveFileJson>,
}

#[derive(Debug, Serialize)]
struct MediaEpisodeDetailJson {
    id: i64,
    season_number: u32,
    episode_number: u32,
    second_episode_number: Option<u32>,
    files: Vec<LibraryFileDetailJson>,
}

#[derive(Debug, Serialize)]
struct MediaSeasonDetailJson {
    id: i64,
    season_number: u32,
    rel_path: String,
    episodes: Vec<MediaEpisodeDetailJson>,
}

#[derive(Debug, Serialize)]
struct MediaItemDetailJson {
    media_item_id: i64,
    media_type: MediaType,
    tmdb_id: u32,
    title: String,
    original_title: Option<String>,
    year: Option<String>,
    category: Option<String>,
    subcategory: Option<String>,
    library_dir_rel_path: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    drives: Vec<MediaDriveBadgeJson>,
    total_size: u64,
    movie_files: Vec<LibraryFileDetailJson>,
    seasons: Vec<MediaSeasonDetailJson>,
    orphaned_files: Vec<OrphanedDriveFileJson>,
}

#[derive(Debug, Serialize)]
struct LibraryAnomaliesJson {
    shadowed_files: Vec<ShadowedDriveFileJson>,
    orphaned_files: Vec<OrphanedDriveFileJson>,
}

#[derive(Debug, Serialize)]
struct PlaybackProbeResultJson {
    library_file_id: i64,
    ok: bool,
    http_status: u16,
    latency_ms: u64,
    drive_id: String,
    drive_name: String,
    redacted_url: Option<String>,
    error: Option<String>,
}

pub(super) async fn list_library_items(
    State(state): State<LibraryWorkbenchState>,
    Query(query): Query<ListLibraryItemsQuery>,
) -> Response {
    let Some((workbench, _)) = state.workbench.snapshot() else {
        return workbench_unavailable();
    };

    let media_type = match query
        .media_type
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case("all"))
    {
        Some(raw) => match parse_media_type(raw) {
            Some(kind) => Some(kind),
            None => {
                return app_error_to_response(AppError::InvalidParameter(format!(
                    "invalid media_type: {raw}"
                )));
            }
        },
        None => None,
    };

    let anomaly = match query.anomaly.as_deref() {
        Some(raw) => match CatalogAnomalyFilter::from_str(raw) {
            Some(parsed) => parsed,
            None => {
                return app_error_to_response(AppError::InvalidParameter(format!(
                    "invalid anomaly filter: {raw}"
                )));
            }
        },
        None => CatalogAnomalyFilter::All,
    };

    let sort = match query.sort.as_deref() {
        Some(raw) => match CatalogSort::from_str(raw) {
            Some(parsed) => parsed,
            None => {
                return app_error_to_response(AppError::InvalidParameter(format!(
                    "invalid sort: {raw}"
                )));
            }
        },
        None => CatalogSort::UpdatedDesc,
    };

    let catalog_query = CatalogQuery {
        keyword: query.q,
        media_type,
        category: query.category,
        drive_id: query.drive_id,
        anomaly,
        sort,
        page: query.page.unwrap_or(1),
        page_size: query.page_size.unwrap_or(24),
    };

    match workbench.query_catalog(&catalog_query).await {
        Ok(page) => json_response(StatusCode::OK, &catalog_page_to_json(page)),
        Err(err) => app_error_to_response(err),
    }
}

pub(super) async fn get_library_item_detail(
    State(state): State<LibraryWorkbenchState>,
    Path(id): Path<i64>,
) -> Response {
    let Some((workbench, strm_download_url)) = state.workbench.snapshot() else {
        return workbench_unavailable();
    };
    match workbench.get_item_detail(id, &strm_download_url).await {
        Ok(Some(detail)) => json_response(StatusCode::OK, &item_detail_to_json(detail)),
        Ok(None) => app_error_to_response(AppError::NotFound(format!("media item {id} not found"))),
        Err(err) => app_error_to_response(err),
    }
}

pub(super) async fn delete_library_item(
    State(state): State<LibraryWorkbenchState>,
    Path(id): Path<i64>,
) -> Response {
    let Some(svc) = state
        .delete_media_service_factory
        .as_ref()
        .map(|factory| factory())
    else {
        return delete_unavailable();
    };
    let target = DeleteMediaTarget::MediaItemId {
        media_item_id: id,
        expected_relative_path: None,
    };
    match svc.delete_media_items(&[target]).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => app_error_to_response(err),
    }
}

pub(super) async fn delete_library_season(
    State(state): State<LibraryWorkbenchState>,
    Path((id, season_number)): Path<(i64, u32)>,
) -> Response {
    let Some(svc) = state
        .delete_media_service_factory
        .as_ref()
        .map(|factory| factory())
    else {
        return delete_unavailable();
    };
    let target = DeleteMediaTarget::Season {
        media_item_id: id,
        season_number,
    };
    match svc.delete_media_items(&[target]).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => app_error_to_response(err),
    }
}

pub(super) async fn delete_library_episode(
    State(state): State<LibraryWorkbenchState>,
    Path((id, season_number, episode_number)): Path<(i64, u32, u32)>,
) -> Response {
    let Some(svc) = state
        .delete_media_service_factory
        .as_ref()
        .map(|factory| factory())
    else {
        return delete_unavailable();
    };
    let target = DeleteMediaTarget::Episode {
        media_item_id: id,
        season_number,
        episode_number,
    };
    match svc.delete_media_items(&[target]).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => app_error_to_response(err),
    }
}

pub(super) async fn get_library_anomalies(State(state): State<LibraryWorkbenchState>) -> Response {
    let Some((workbench, _)) = state.workbench.snapshot() else {
        return workbench_unavailable();
    };
    match workbench.list_anomalies().await {
        Ok(view) => json_response(StatusCode::OK, &anomalies_to_json(view)),
        Err(err) => app_error_to_response(err),
    }
}

pub(super) async fn cleanup_orphan_drive_file(
    State(state): State<LibraryWorkbenchState>,
    Path(drive_file_id): Path<i64>,
    body: Bytes,
) -> Response {
    let Some(svc) = state
        .delete_media_service_factory
        .as_ref()
        .map(|factory| factory())
    else {
        return delete_unavailable();
    };
    let req = if body.is_empty() {
        CleanupOrphanRequest::default()
    } else {
        match serde_json::from_slice::<CleanupOrphanRequest>(&body) {
            Ok(parsed) => parsed,
            Err(err) => {
                return app_error_to_response(AppError::InvalidParameter(format!(
                    "invalid cleanup request json: {err}"
                )));
            }
        }
    };

    match svc
        .cleanup_orphaned_drive_file(drive_file_id, req.db_only)
        .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => app_error_to_response(err),
    }
}

pub(super) async fn delete_shadowed_drive_file(
    State(state): State<LibraryWorkbenchState>,
    Path(drive_file_id): Path<i64>,
) -> Response {
    let Some(svc) = state
        .delete_media_service_factory
        .as_ref()
        .map(|factory| factory())
    else {
        return delete_unavailable();
    };
    match svc.delete_shadowed_drive_file(drive_file_id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => app_error_to_response(err),
    }
}

pub(super) async fn probe_library_file(
    State(state): State<LibraryWorkbenchState>,
    Path(library_file_id): Path<i64>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some((workbench, _)) = state.workbench.snapshot() else {
        return workbench_unavailable();
    };
    let body_req = if body.is_empty() {
        ProbeLibraryFileRequest::default()
    } else {
        match serde_json::from_slice::<ProbeLibraryFileRequest>(&body) {
            Ok(parsed) => parsed,
            Err(err) => {
                return app_error_to_response(AppError::InvalidParameter(format!(
                    "invalid probe request json: {err}"
                )));
            }
        }
    };
    let header_ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let user_agent = body_req
        .user_agent
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .or(header_ua);

    match workbench
        .probe_library_file(library_file_id, user_agent.as_deref())
        .await
    {
        Ok(result) => json_response(StatusCode::OK, &probe_result_to_json(result)),
        Err(err) => app_error_to_response(err),
    }
}

fn workbench_unavailable() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        "media library workbench service not available",
    )
        .into_response()
}

fn delete_unavailable() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        "delete media service not available",
    )
        .into_response()
}

fn parse_media_type(raw: &str) -> Option<MediaType> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "movie" => Some(MediaType::Movie),
        "tv" => Some(MediaType::Tv),
        _ => None,
    }
}

fn badge_to_json(badge: MediaDriveBadge) -> MediaDriveBadgeJson {
    MediaDriveBadgeJson {
        drive_id: badge.drive_id,
        drive_name: badge.drive_name,
        provider: badge.provider,
    }
}

fn summary_counts_to_json(summary: CatalogSummaryCounts) -> CatalogSummaryJson {
    CatalogSummaryJson {
        total_items: summary.total_items,
        movie_count: summary.movie_count,
        tv_count: summary.tv_count,
        shadowed_item_count: summary.shadowed_item_count,
        orphaned_item_count: summary.orphaned_item_count,
        shadowed_file_count: summary.shadowed_file_count,
        orphaned_file_count: summary.orphaned_file_count,
    }
}

fn catalog_item_to_json(item: CatalogItemSummary) -> CatalogItemSummaryJson {
    CatalogItemSummaryJson {
        media_item_id: item.media_item_id,
        media_type: item.media_type,
        tmdb_id: item.tmdb_id,
        title: item.title,
        original_title: item.original_title,
        year: item.year,
        category: item.category,
        subcategory: item.subcategory,
        library_dir_rel_path: item.library_dir_rel_path,
        drives: item.drives.into_iter().map(badge_to_json).collect(),
        library_file_count: item.library_file_count,
        season_count: item.season_count,
        episode_count: item.episode_count,
        total_size: item.total_size,
        resolutions: item.resolutions,
        video_codecs: item.video_codecs,
        hdr_formats: item.hdr_formats,
        shadowed_count: item.shadowed_count,
        orphaned_count: item.orphaned_count,
        updated_at: item.updated_at,
    }
}

fn catalog_page_to_json(page: CatalogPage) -> CatalogPageJson {
    CatalogPageJson {
        items: page.items.into_iter().map(catalog_item_to_json).collect(),
        total: page.total,
        page: page.page,
        page_size: page.page_size,
        total_pages: page.total_pages,
        categories: page.categories,
        summary: summary_counts_to_json(page.summary),
    }
}

fn shadowed_to_json(view: ShadowedDriveFileView) -> ShadowedDriveFileJson {
    ShadowedDriveFileJson {
        drive_file_id: view.drive_file_id,
        drive_id: view.drive_id,
        drive_name: view.drive_name,
        provider: view.provider,
        remote_file_id: view.remote_file_id,
        remote_path: view.remote_path,
        file_name: view.file_name,
        size: view.size,
        updated_at: view.updated_at,
        winner_library_file_id: view.winner_library_file_id,
        winner_drive_id: view.winner_drive_id,
        winner_drive_name: view.winner_drive_name,
        winner_remote_path: view.winner_remote_path,
        winner_size: view.winner_size,
        media_item_id: view.media_item_id,
        media_type: view.media_type,
        tmdb_id: view.tmdb_id,
        media_title: view.media_title,
        season_number: view.season_number,
        episode_number: view.episode_number,
        file_role: view.file_role.as_str(),
    }
}

fn orphan_to_json(view: OrphanedDriveFileView) -> OrphanedDriveFileJson {
    OrphanedDriveFileJson {
        drive_file_id: view.drive_file_id,
        drive_id: view.drive_id,
        drive_name: view.drive_name,
        provider: view.provider,
        remote_file_id: view.remote_file_id,
        remote_path: view.remote_path,
        file_name: view.file_name,
        size: view.size,
        orphaned_reason: view.orphaned_reason,
        updated_at: view.updated_at,
        media_item_id: view.media_item_id,
        media_type: view.media_type,
        tmdb_id: view.tmdb_id,
        media_title: view.media_title,
        season_number: view.season_number,
        episode_number: view.episode_number,
    }
}

fn file_detail_to_json(view: LibraryFileDetailView) -> LibraryFileDetailJson {
    LibraryFileDetailJson {
        library_file_id: view.library_file_id,
        file_role: view.file_role.as_str(),
        subtitle_lang: view.subtitle_lang,
        file_name: view.file_name,
        logical_rel_path: view.logical_rel_path,
        strm_rel_path: view.strm_rel_path,
        playback_url: view.playback_url,
        extension: view.extension,
        size: view.size,
        resolution: view.resolution,
        quality: view.quality,
        video_codec: view.video_codec,
        audio_codec: view.audio_codec,
        hdr: view.hdr,
        release_group: view.release_group,
        drive_file_id: view.drive_file_id,
        drive_id: view.drive_id,
        drive_name: view.drive_name,
        provider: view.provider,
        remote_file_id: view.remote_file_id,
        remote_path: view.remote_path,
        sync_state: view.sync_state.as_str(),
        shadowed_files: view
            .shadowed_files
            .into_iter()
            .map(shadowed_to_json)
            .collect(),
    }
}

fn episode_detail_to_json(view: MediaEpisodeDetailView) -> MediaEpisodeDetailJson {
    MediaEpisodeDetailJson {
        id: view.id,
        season_number: view.season_number,
        episode_number: view.episode_number,
        second_episode_number: view.second_episode_number,
        files: view.files.into_iter().map(file_detail_to_json).collect(),
    }
}

fn season_detail_to_json(view: MediaSeasonDetailView) -> MediaSeasonDetailJson {
    MediaSeasonDetailJson {
        id: view.season.id,
        season_number: view.season.season_number,
        rel_path: view.season.rel_path,
        episodes: view
            .episodes
            .into_iter()
            .map(episode_detail_to_json)
            .collect(),
    }
}

fn item_detail_to_json(view: MediaItemDetailView) -> MediaItemDetailJson {
    MediaItemDetailJson {
        media_item_id: view.item.id,
        media_type: view.item.media_type,
        tmdb_id: view.item.tmdb_id,
        title: view.item.title,
        original_title: view.item.original_title,
        year: view.item.year,
        category: view.item.category,
        subcategory: view.item.subcategory,
        library_dir_rel_path: view.item.library_dir_rel_path,
        created_at: view.item.created_at,
        updated_at: view.item.updated_at,
        drives: view.drives.into_iter().map(badge_to_json).collect(),
        total_size: view.total_size,
        movie_files: view
            .movie_files
            .into_iter()
            .map(file_detail_to_json)
            .collect(),
        seasons: view
            .seasons
            .into_iter()
            .map(season_detail_to_json)
            .collect(),
        orphaned_files: view
            .orphaned_files
            .into_iter()
            .map(orphan_to_json)
            .collect(),
    }
}

fn anomalies_to_json(view: LibraryAnomaliesView) -> LibraryAnomaliesJson {
    LibraryAnomaliesJson {
        shadowed_files: view
            .shadowed_files
            .into_iter()
            .map(shadowed_to_json)
            .collect(),
        orphaned_files: view
            .orphaned_files
            .into_iter()
            .map(orphan_to_json)
            .collect(),
    }
}

fn probe_result_to_json(result: PlaybackProbeResult) -> PlaybackProbeResultJson {
    let (http_status, error) = match &result.error {
        None => (StatusCode::FOUND.as_u16(), None),
        Some(err) => (
            super::media::map_playback_error_status(err).as_u16(),
            Some(err.to_string()),
        ),
    };
    PlaybackProbeResultJson {
        library_file_id: result.library_file_id,
        ok: result.ok,
        http_status,
        latency_ms: result.latency_ms,
        drive_id: result.drive_id,
        drive_name: result.drive_name,
        redacted_url: result.redacted_url,
        error,
    }
}

#[cfg(test)]
#[path = "library_workbench_tests.rs"]
mod tests;
