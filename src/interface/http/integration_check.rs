use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::{
    application::{
        integration_check::{IntegrationCheckFailure, IntegrationCheckOutcome},
        ports::{IntegrationProbeDetails, IntegrationTarget},
    },
    error::AppError,
};

use super::console::{ConsoleContext, app_error_status, json_response};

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
            target: value.target,
            ok: value.ok,
            checked_at: value.checked_at,
            message: value.message.clone(),
            details: value.details.clone(),
            error: value.error.clone(),
        }
    }
}

pub(super) async fn test_integration(
    State(ctx): State<ConsoleContext>,
    Path(target): Path<String>,
) -> Response {
    let Some(service) = ctx.integration_check.as_ref() else {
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

    match service.test_connection(parsed_target).await {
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
