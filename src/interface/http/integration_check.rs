use axum::{
    Router,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
};
use chrono::{DateTime, Utc};
use serde::Serialize;

use bigbrother_application::{
    ops::integration_check::{
        IntegrationCheckFailure, IntegrationCheckOutcome, IntegrationCheckService,
    },
    ports::{IntegrationProbeDetails, IntegrationTarget},
};
use bigbrother_domain::error::AppError;

use super::console::{app_error_status, json_response};

#[derive(Clone, Default)]
pub(crate) struct IntegrationCheckState {
    pub(crate) integration_check: Option<IntegrationCheckService>,
}

pub(crate) fn router(state: IntegrationCheckState) -> Router {
    Router::new()
        .route("/api/sources/sites/{site_id}/test", post(test_source_site))
        .route(
            "/api/notifications/{channel_id}/test",
            post(test_notification_channel),
        )
        .route("/api/integrations/{target}/test", post(test_integration))
        .with_state(state)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) struct IntegrationCheckView {
    pub target: IntegrationTarget,
    pub ok: bool,
    pub checked_at: DateTime<Utc>,
    pub message: String,
    pub details: Option<IntegrationProbeDetails>,
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
struct IntegrationCheckErrorResponse {
    error: String,
}

impl From<&IntegrationCheckOutcome> for IntegrationCheckView {
    fn from(value: &IntegrationCheckOutcome) -> Self {
        Self {
            target: value.target.clone(),
            ok: value.ok,
            checked_at: value.checked_at,
            message: value.message.clone(),
            details: value.details.clone(),
            error: value.error.clone(),
        }
    }
}

pub(super) async fn test_integration(
    State(state): State<IntegrationCheckState>,
    Path(target): Path<String>,
) -> Response {
    let Some(service) = state.integration_check.as_ref() else {
        return unavailable();
    };

    let parsed_target = match IntegrationTarget::parse(&target) {
        Ok(value) => value,
        Err(message) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &IntegrationCheckErrorResponse { error: message },
            );
        }
    };

    run_integration_check(service, parsed_target).await
}

pub(super) async fn test_source_site(
    State(state): State<IntegrationCheckState>,
    Path(site_id): Path<String>,
) -> Response {
    let Some(service) = state.integration_check.as_ref() else {
        return unavailable();
    };
    run_integration_check(service, IntegrationTarget::SourceSite { site_id }).await
}

pub(super) async fn test_notification_channel(
    State(state): State<IntegrationCheckState>,
    Path(channel_id): Path<String>,
) -> Response {
    let Some(service) = state.integration_check.as_ref() else {
        return unavailable();
    };
    run_integration_check(
        service,
        IntegrationTarget::NotificationChannel { channel_id },
    )
    .await
}

async fn run_integration_check(
    service: &bigbrother_application::ops::integration_check::IntegrationCheckService,
    target: IntegrationTarget,
) -> Response {
    match service.test_connection(target).await {
        Ok(outcome) => json_response(StatusCode::OK, &IntegrationCheckView::from(&outcome)),
        Err(failure) => failure_response(&failure),
    }
}

fn integration_check_error_status(error: &AppError) -> StatusCode {
    match error {
        AppError::ExternalService(_, _) | AppError::Network(_, _) => StatusCode::BAD_GATEWAY,
        other => app_error_status(other),
    }
}

fn failure_response(failure: &IntegrationCheckFailure) -> Response {
    json_response(
        integration_check_error_status(&failure.error),
        &IntegrationCheckView::from(&failure.outcome),
    )
}

fn unavailable() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        "integration check service not available",
    )
        .into_response()
}

#[cfg(test)]
#[path = "integration_check_tests.rs"]
mod tests;
