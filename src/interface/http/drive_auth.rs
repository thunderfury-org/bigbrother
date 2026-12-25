use axum::{
    Router,
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    application::{
        drive_auth::{
            DriveAuthFailure, DriveAuthLastCheck, DriveAuthStatus, DriveAuthorizationService,
            DriveQrPollResult,
        },
        ports::{
            DriveAuthAction, DriveAuthorizationState, DriveQrAuthMode, DriveQrPollOutcome,
            DriveQrSessionStart,
        },
    },
    error::AppError,
};

use super::console::{app_error_status, json_response};

#[derive(Clone, Default)]
pub(crate) struct DriveAuthState {
    pub(crate) drive_auth: Option<DriveAuthorizationService>,
}

pub(crate) fn router(state: DriveAuthState) -> Router {
    Router::new()
        .route("/api/drives/{drive_id}/auth", get(get_drive_auth_status))
        .route("/api/drives/{drive_id}/auth/test", post(test_drive_auth))
        .route(
            "/api/drives/{drive_id}/auth/reauthorize",
            post(reauthorize_drive_auth),
        )
        .route(
            "/api/drives/{drive_id}/auth/cache/clear",
            post(clear_drive_auth_cache),
        )
        .route(
            "/api/drives/{drive_id}/auth/qrcode",
            post(start_drive_qr_auth),
        )
        .route(
            "/api/drives/{drive_id}/auth/qrcode/{session_id}",
            get(poll_drive_qr_auth),
        )
        .with_state(state)
}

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
    pub has_cookie: bool,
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
            has_cookie: value.has_cookie,
            last_check: value.last_check.as_ref().map(DriveAuthLastCheckView::from),
        }
    }
}

pub(super) async fn get_drive_auth_status(
    State(state): State<DriveAuthState>,
    Path(drive_id): Path<String>,
) -> Response {
    let Some(service) = state.drive_auth.as_ref() else {
        return unavailable();
    };
    match service.status(&drive_id).await {
        Ok(status) => json_response(StatusCode::OK, &DriveAuthStatusView::from(&status)),
        Err(err) => error_response(&err),
    }
}

pub(super) async fn test_drive_auth(
    State(state): State<DriveAuthState>,
    Path(drive_id): Path<String>,
) -> Response {
    let Some(service) = state.drive_auth.as_ref() else {
        return unavailable();
    };
    match service.test_connection(&drive_id).await {
        Ok(outcome) => json_response(StatusCode::OK, &DriveAuthStatusView::from(&outcome.status)),
        Err(failure) => failure_response(&failure),
    }
}

pub(super) async fn reauthorize_drive_auth(
    State(state): State<DriveAuthState>,
    Path(drive_id): Path<String>,
) -> Response {
    let Some(service) = state.drive_auth.as_ref() else {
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

#[derive(Debug, Deserialize, Default)]
struct StartDriveQrAuthRequest {
    #[serde(default)]
    openapi_only: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
struct DriveQrSessionStartView {
    session_id: String,
    mode: &'static str,
    qrcode_url: String,
    qrcode_svg: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    qrcode_image: Option<String>,
    expires_in: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
struct DriveQrPollView {
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    has_cookie: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    qrcode_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    qrcode_svg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    drive_auth: Option<DriveAuthStatusView>,
}

fn qr_mode_str(mode: DriveQrAuthMode) -> &'static str {
    match mode {
        DriveQrAuthMode::Hybrid => "hybrid",
        DriveQrAuthMode::OpenApiOnly => "openapi_only",
    }
}

impl From<&DriveQrSessionStart> for DriveQrSessionStartView {
    fn from(value: &DriveQrSessionStart) -> Self {
        Self {
            session_id: value.session_id.clone(),
            mode: qr_mode_str(value.mode),
            qrcode_url: value.qrcode_url.clone(),
            qrcode_svg: value.qrcode_svg.clone(),
            qrcode_image: value.qrcode_image.clone(),
            expires_in: value.expires_in,
        }
    }
}

impl From<&DriveQrPollResult> for DriveQrPollView {
    fn from(value: &DriveQrPollResult) -> Self {
        let drive_auth = value.drive_auth.as_ref().map(DriveAuthStatusView::from);
        match &value.outcome {
            DriveQrPollOutcome::Waiting => Self {
                status: "waiting",
                mode: None,
                has_cookie: None,
                qrcode_url: None,
                qrcode_svg: None,
                error: None,
                drive_auth,
            },
            DriveQrPollOutcome::Scanned => Self {
                status: "scanned",
                mode: None,
                has_cookie: None,
                qrcode_url: None,
                qrcode_svg: None,
                error: None,
                drive_auth,
            },
            DriveQrPollOutcome::Confirmed { mode, has_cookie } => Self {
                status: "confirmed",
                mode: Some(qr_mode_str(*mode)),
                has_cookie: Some(*has_cookie),
                qrcode_url: None,
                qrcode_svg: None,
                error: None,
                drive_auth,
            },
            DriveQrPollOutcome::FallbackPkce {
                qrcode_url,
                qrcode_svg,
                error,
            } => Self {
                status: "fallback_pkce",
                mode: Some("openapi_only"),
                has_cookie: None,
                qrcode_url: Some(qrcode_url.clone()),
                qrcode_svg: Some(qrcode_svg.clone()),
                error: Some(error.clone()),
                drive_auth,
            },
            DriveQrPollOutcome::Expired => Self {
                status: "expired",
                mode: None,
                has_cookie: None,
                qrcode_url: None,
                qrcode_svg: None,
                error: None,
                drive_auth,
            },
            DriveQrPollOutcome::Canceled => Self {
                status: "canceled",
                mode: None,
                has_cookie: None,
                qrcode_url: None,
                qrcode_svg: None,
                error: None,
                drive_auth,
            },
        }
    }
}

pub(super) async fn clear_drive_auth_cache(
    State(state): State<DriveAuthState>,
    Path(drive_id): Path<String>,
) -> Response {
    let Some(service) = state.drive_auth.as_ref() else {
        return unavailable();
    };
    match service.clear_cache(&drive_id).await {
        Ok(status) => json_response(StatusCode::OK, &DriveAuthStatusView::from(&status)),
        Err(err) => error_response(&err),
    }
}

pub(super) async fn start_drive_qr_auth(
    State(state): State<DriveAuthState>,
    Path(drive_id): Path<String>,
    body: Bytes,
) -> Response {
    let Some(service) = state.drive_auth.as_ref() else {
        return unavailable();
    };
    let req: StartDriveQrAuthRequest = if body.iter().all(|b| b.is_ascii_whitespace()) {
        StartDriveQrAuthRequest::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(parsed) => parsed,
            Err(err) => {
                return error_response(&AppError::InvalidParameter(format!(
                    "invalid qr auth request json: {err}"
                )));
            }
        }
    };
    match service.start_qr_auth(&drive_id, req.openapi_only).await {
        Ok(start) => json_response(StatusCode::OK, &DriveQrSessionStartView::from(&start)),
        Err(err) => error_response(&err),
    }
}

pub(super) async fn poll_drive_qr_auth(
    State(state): State<DriveAuthState>,
    Path((drive_id, session_id)): Path<(String, String)>,
) -> Response {
    let Some(service) = state.drive_auth.as_ref() else {
        return unavailable();
    };
    match service.poll_qr_auth(&drive_id, &session_id).await {
        Ok(result) => json_response(StatusCode::OK, &DriveQrPollView::from(&result)),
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
