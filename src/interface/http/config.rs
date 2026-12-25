use std::sync::Arc;

use axum::{
    Router,
    extract::{Path, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, put},
};
use serde::Serialize;

use crate::interface::config_coordinator::{
    ConfigCoordinator, ConfigUpdateError, DriveConfigView, FieldValidationError,
    NotificationChannelView, SourceSiteView,
};

use super::console::{app_error_to_response, json_response};

#[derive(Clone, Default)]
pub(crate) struct ConfigState {
    pub(crate) config_coordinator: Option<Arc<ConfigCoordinator>>,
}

pub(crate) fn router(state: ConfigState) -> Router {
    Router::new()
        .route("/api/config", get(get_config))
        .route("/api/config/{section}", put(update_config_section))
        .route("/api/drives", get(list_drives).post(create_drive))
        .route("/api/drives/reorder", put(reorder_drives))
        .route(
            "/api/drives/{drive_id}",
            put(update_drive).delete(delete_drive),
        )
        .route(
            "/api/sources/sites",
            get(list_source_sites).post(create_source_site),
        )
        .route(
            "/api/sources/sites/{site_id}",
            put(update_source_site).delete(delete_source_site),
        )
        .route(
            "/api/notifications",
            get(list_notifications).post(create_notification),
        )
        .route(
            "/api/notifications/{channel_id}",
            put(update_notification).delete(delete_notification),
        )
        .with_state(state)
}

#[derive(Debug, Serialize)]
struct ConfigErrorResponse {
    error: String,
    errors: Vec<FieldValidationError>,
}

#[derive(Debug, Serialize)]
struct DriveListResponse {
    drives: Vec<DriveConfigView>,
}

#[derive(Debug, Serialize)]
struct SourceSiteListResponse {
    sites: Vec<SourceSiteView>,
}

#[derive(Debug, Serialize)]
struct NotificationListResponse {
    notifications: Vec<NotificationChannelView>,
}

pub(super) async fn get_config(State(state): State<ConfigState>) -> Response {
    let Some(coordinator) = state.config_coordinator.as_ref() else {
        return unavailable();
    };
    match coordinator.read_view() {
        Ok(view) => json_response(StatusCode::OK, &view),
        Err(err) => app_error_to_response(err),
    }
}

pub(super) async fn update_config_section(
    State(state): State<ConfigState>,
    Path(section): Path<String>,
    body: Result<axum::Json<serde_json::Value>, JsonRejection>,
) -> Response {
    let Some(coordinator) = state.config_coordinator.as_ref() else {
        return unavailable();
    };
    let payload = match extract_json_payload(body) {
        Ok(payload) => payload,
        Err(resp) => return *resp,
    };

    map_config_update_result(
        StatusCode::OK,
        coordinator.update_section(&section, payload).await,
    )
}

pub(super) async fn list_drives(State(state): State<ConfigState>) -> Response {
    let Some(coordinator) = state.config_coordinator.as_ref() else {
        return unavailable();
    };
    match coordinator.list_drives() {
        Ok(drives) => json_response(StatusCode::OK, &DriveListResponse { drives }),
        Err(err) => app_error_to_response(err),
    }
}

pub(super) async fn create_drive(
    State(state): State<ConfigState>,
    body: Result<axum::Json<serde_json::Value>, JsonRejection>,
) -> Response {
    let Some(coordinator) = state.config_coordinator.as_ref() else {
        return unavailable();
    };
    let payload = match extract_json_payload(body) {
        Ok(payload) => payload,
        Err(resp) => return *resp,
    };

    map_config_update_result(StatusCode::CREATED, coordinator.create_drive(payload).await)
}

pub(super) async fn update_drive(
    State(state): State<ConfigState>,
    Path(drive_id): Path<String>,
    body: Result<axum::Json<serde_json::Value>, JsonRejection>,
) -> Response {
    let Some(coordinator) = state.config_coordinator.as_ref() else {
        return unavailable();
    };
    let payload = match extract_json_payload(body) {
        Ok(payload) => payload,
        Err(resp) => return *resp,
    };

    map_config_update_result(
        StatusCode::OK,
        coordinator.update_drive(&drive_id, payload).await,
    )
}

pub(super) async fn delete_drive(
    State(state): State<ConfigState>,
    Path(drive_id): Path<String>,
) -> Response {
    let Some(coordinator) = state.config_coordinator.as_ref() else {
        return unavailable();
    };

    map_config_update_result(StatusCode::OK, coordinator.delete_drive(&drive_id).await)
}

pub(super) async fn reorder_drives(
    State(state): State<ConfigState>,
    body: Result<axum::Json<serde_json::Value>, JsonRejection>,
) -> Response {
    let Some(coordinator) = state.config_coordinator.as_ref() else {
        return unavailable();
    };
    let payload = match extract_json_payload(body) {
        Ok(payload) => payload,
        Err(resp) => return *resp,
    };

    map_config_update_result(StatusCode::OK, coordinator.reorder_drives(payload).await)
}

pub(super) async fn list_source_sites(State(state): State<ConfigState>) -> Response {
    let Some(coordinator) = state.config_coordinator.as_ref() else {
        return unavailable();
    };
    match coordinator.list_source_sites() {
        Ok(sites) => json_response(StatusCode::OK, &SourceSiteListResponse { sites }),
        Err(err) => app_error_to_response(err),
    }
}

pub(super) async fn create_source_site(
    State(state): State<ConfigState>,
    body: Result<axum::Json<serde_json::Value>, JsonRejection>,
) -> Response {
    let Some(coordinator) = state.config_coordinator.as_ref() else {
        return unavailable();
    };
    let payload = match extract_json_payload(body) {
        Ok(payload) => payload,
        Err(resp) => return *resp,
    };

    map_config_update_result(
        StatusCode::CREATED,
        coordinator.create_source_site(payload).await,
    )
}

pub(super) async fn update_source_site(
    State(state): State<ConfigState>,
    Path(site_id): Path<String>,
    body: Result<axum::Json<serde_json::Value>, JsonRejection>,
) -> Response {
    let Some(coordinator) = state.config_coordinator.as_ref() else {
        return unavailable();
    };
    let payload = match extract_json_payload(body) {
        Ok(payload) => payload,
        Err(resp) => return *resp,
    };

    map_config_update_result(
        StatusCode::OK,
        coordinator.update_source_site(&site_id, payload).await,
    )
}

pub(super) async fn delete_source_site(
    State(state): State<ConfigState>,
    Path(site_id): Path<String>,
) -> Response {
    let Some(coordinator) = state.config_coordinator.as_ref() else {
        return unavailable();
    };

    map_config_update_result(
        StatusCode::OK,
        coordinator.delete_source_site(&site_id).await,
    )
}

pub(super) async fn list_notifications(State(state): State<ConfigState>) -> Response {
    let Some(coordinator) = state.config_coordinator.as_ref() else {
        return unavailable();
    };
    match coordinator.list_notifications() {
        Ok(notifications) => {
            json_response(StatusCode::OK, &NotificationListResponse { notifications })
        }
        Err(err) => app_error_to_response(err),
    }
}

pub(super) async fn create_notification(
    State(state): State<ConfigState>,
    body: Result<axum::Json<serde_json::Value>, JsonRejection>,
) -> Response {
    let Some(coordinator) = state.config_coordinator.as_ref() else {
        return unavailable();
    };
    let payload = match extract_json_payload(body) {
        Ok(payload) => payload,
        Err(resp) => return *resp,
    };

    map_config_update_result(
        StatusCode::CREATED,
        coordinator.create_notification(payload).await,
    )
}

pub(super) async fn update_notification(
    State(state): State<ConfigState>,
    Path(channel_id): Path<String>,
    body: Result<axum::Json<serde_json::Value>, JsonRejection>,
) -> Response {
    let Some(coordinator) = state.config_coordinator.as_ref() else {
        return unavailable();
    };
    let payload = match extract_json_payload(body) {
        Ok(payload) => payload,
        Err(resp) => return *resp,
    };

    map_config_update_result(
        StatusCode::OK,
        coordinator.update_notification(&channel_id, payload).await,
    )
}

pub(super) async fn delete_notification(
    State(state): State<ConfigState>,
    Path(channel_id): Path<String>,
) -> Response {
    let Some(coordinator) = state.config_coordinator.as_ref() else {
        return unavailable();
    };

    map_config_update_result(
        StatusCode::OK,
        coordinator.delete_notification(&channel_id).await,
    )
}

fn extract_json_payload(
    body: Result<axum::Json<serde_json::Value>, JsonRejection>,
) -> Result<serde_json::Value, Box<Response>> {
    match body {
        Ok(axum::Json(payload)) => Ok(payload),
        Err(rejection) => Err(Box::new(json_response(
            StatusCode::BAD_REQUEST,
            &ConfigErrorResponse {
                error: format!("invalid JSON payload: {rejection}"),
                errors: Vec::new(),
            },
        ))),
    }
}

fn map_config_update_result<T: Serialize>(
    ok_status: StatusCode,
    res: Result<T, ConfigUpdateError>,
) -> Response {
    match res {
        Ok(view) => json_response(ok_status, &view),
        Err(ConfigUpdateError::ReadOnlySection(name)) => json_response(
            StatusCode::FORBIDDEN,
            &ConfigErrorResponse {
                error: format!(
                    "{name} section is read-only; edit config.yaml and restart the server"
                ),
                errors: Vec::new(),
            },
        ),
        Err(ConfigUpdateError::UnknownSection(name)) => json_response(
            StatusCode::BAD_REQUEST,
            &ConfigErrorResponse {
                error: format!("unknown config section: {name}"),
                errors: Vec::new(),
            },
        ),
        Err(ConfigUpdateError::NotFound(message)) => json_response(
            StatusCode::NOT_FOUND,
            &ConfigErrorResponse {
                error: message,
                errors: Vec::new(),
            },
        ),
        Err(ConfigUpdateError::Validation(errors)) => {
            let summary = errors
                .iter()
                .map(|err| format!("{}: {}", err.field, err.message))
                .collect::<Vec<_>>()
                .join("; ");
            json_response(
                StatusCode::BAD_REQUEST,
                &ConfigErrorResponse {
                    error: summary,
                    errors,
                },
            )
        }
        Err(ConfigUpdateError::App(err)) => app_error_to_response(err),
    }
}

fn unavailable() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        "config service not available",
    )
        .into_response()
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
