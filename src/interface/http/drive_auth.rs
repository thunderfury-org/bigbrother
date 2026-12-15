use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::{
    application::{
        drive_auth::{DriveAuthFailure, DriveAuthLastCheck, DriveAuthStatus},
        ports::{DriveAuthAction, DriveAuthorizationState},
    },
    error::AppError,
};

use super::console::{ConsoleContext, app_error_status, json_response};

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) struct DriveAuthLastCheckView {
    pub action: &'static str,
    pub ok: bool,
    pub checked_at: DateTime<Utc>,
    pub message: String,
    pub error: Option<String>,
    pub root_entry_count: Option<usize>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) struct DriveAuthStatusView {
    pub credentials_configured: bool,
    pub status: &'static str,
    pub expires_at: Option<DateTime<Utc>>,
    pub has_refresh_token: bool,
    pub last_check: Option<DriveAuthLastCheckView>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
struct DriveAuthErrorResponse {
    error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    drive_auth: Option<DriveAuthStatusView>,
}

impl From<&DriveAuthLastCheck> for DriveAuthLastCheckView {
    fn from(value: &DriveAuthLastCheck) -> Self {
        let message = match (value.action, value.ok, value.root_entry_count) {
            (_, true, Some(count)) => {
                format!("OpenAPI 连接正常，根目录共 {count} 个条目")
            }
            (_, true, None) => "OpenAPI 连接正常".to_owned(),
            (DriveAuthAction::Test, false, _) => "连接测试失败".to_owned(),
            (DriveAuthAction::Reauthorize, false, _) => "重新授权失败".to_owned(),
        };
        Self {
            action: match value.action {
                DriveAuthAction::Test => "test",
                DriveAuthAction::Reauthorize => "reauthorize",
            },
            ok: value.ok,
            checked_at: value.checked_at,
            message,
            error: value.error.clone(),
            root_entry_count: value.root_entry_count,
        }
    }
}

impl From<&DriveAuthStatus> for DriveAuthStatusView {
    fn from(value: &DriveAuthStatus) -> Self {
        Self {
            credentials_configured: value.credentials_configured,
            status: match value.status {
                DriveAuthorizationState::Unconfigured => "unconfigured",
                DriveAuthorizationState::Unauthorized => "unauthorized",
                DriveAuthorizationState::Authorized => "authorized",
                DriveAuthorizationState::Expired => "expired",
            },
            expires_at: value.expires_at,
            has_refresh_token: value.has_refresh_token,
            last_check: value.last_check.as_ref().map(DriveAuthLastCheckView::from),
        }
    }
}

pub(super) async fn get_drive_auth_status(
    State(ctx): State<ConsoleContext>,
    Path(drive_id): Path<String>,
) -> Response {
    let Some(service) = ctx.drive_auth.as_ref() else {
        return unavailable();
    };
    match service.status(&drive_id).await {
        Ok(status) => json_response(StatusCode::OK, &DriveAuthStatusView::from(&status)),
        Err(err) => error_response(&err),
    }
}

pub(super) async fn test_drive_auth(
    State(ctx): State<ConsoleContext>,
    Path(drive_id): Path<String>,
) -> Response {
    let Some(service) = ctx.drive_auth.as_ref() else {
        return unavailable();
    };
    match service.test_connection(&drive_id).await {
        Ok(outcome) => json_response(StatusCode::OK, &DriveAuthStatusView::from(&outcome.status)),
        Err(failure) => failure_response(&failure),
    }
}

pub(super) async fn reauthorize_drive_auth(
    State(ctx): State<ConsoleContext>,
    Path(drive_id): Path<String>,
) -> Response {
    let Some(service) = ctx.drive_auth.as_ref() else {
        return unavailable();
    };
    match service.force_reauthorize(&drive_id).await {
        Ok(outcome) => json_response(StatusCode::OK, &DriveAuthStatusView::from(&outcome.status)),
        Err(failure) => failure_response(&failure),
    }
}

fn drive_auth_error_status(error: &AppError) -> StatusCode {
    match error {
        AppError::ExternalService(_, _) | AppError::Network(_, _) => StatusCode::BAD_GATEWAY,
        other => app_error_status(other),
    }
}

pub(super) async fn clear_drive_auth_cache(
    State(ctx): State<ConsoleContext>,
    Path(drive_id): Path<String>,
) -> Response {
    let Some(service) = ctx.drive_auth.as_ref() else {
        return unavailable();
    };
    match service.clear_cache(&drive_id).await {
        Ok(status) => json_response(StatusCode::OK, &DriveAuthStatusView::from(&status)),
        Err(err) => error_response(&err),
    }
}

fn error_response(error: &AppError) -> Response {
    json_response(
        drive_auth_error_status(error),
        &DriveAuthErrorResponse {
            error: error.to_string(),
            drive_auth: None,
        },
    )
}

fn failure_response(failure: &DriveAuthFailure) -> Response {
    json_response(
        drive_auth_error_status(&failure.error),
        &DriveAuthErrorResponse {
            error: failure.error.to_string(),
            drive_auth: failure.status.as_ref().map(DriveAuthStatusView::from),
        },
    )
}

fn unavailable() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        "drive auth service not available",
    )
        .into_response()
}

#[cfg(test)]
#[path = "drive_auth_tests.rs"]
mod tests;
