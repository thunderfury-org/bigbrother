use std::sync::Arc;

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{DefaultBodyLimit, FromRequest, Multipart, State},
    http::{HeaderMap, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::post,
};
use serde::Serialize;
use tracing::{info, warn};

use bigbrother_application::ops::emby_webhook::{EmbyWebhookService, parse_emby_webhook_payload};
use bigbrother_config::coordinator::ConfigCoordinator;

use crate::console::{app_error_to_response, json_response};

const MAX_WEBHOOK_BODY_BYTES: usize = 1024 * 1024;

#[derive(Clone, Default)]
pub struct EmbyWebhookState {
    pub config_coordinator: Option<Arc<ConfigCoordinator>>,
    pub service: Option<EmbyWebhookService>,
}

#[derive(Debug, Serialize)]
struct EmbyWebhookAck {
    ok: bool,
    status: &'static str,
}

pub fn router(state: EmbyWebhookState) -> Router {
    Router::new()
        .route(
            "/api/webhooks/emby",
            post(handle_emby_webhook).layer(DefaultBodyLimit::disable()),
        )
        .with_state(state)
}

async fn handle_emby_webhook(
    State(state): State<EmbyWebhookState>,
    req: axum::extract::Request,
) -> Response {
    let (Some(coordinator), Some(service)) =
        (state.config_coordinator.as_ref(), state.service.as_ref())
    else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "emby webhook service not available",
        )
            .into_response();
    };

    // Snapshot config synchronously before the first `.await` (CODING_STANDARDS.md).
    let webhook_cfg = coordinator.current_config().media.emby.webhook;
    if !webhook_cfg.enable {
        return (StatusCode::NOT_FOUND, "emby webhook is disabled").into_response();
    }

    if let Some(expected_token) = webhook_cfg.get_token() {
        let Some(provided) = extract_webhook_token(req.uri(), req.headers()) else {
            warn!("Rejected Emby webhook request: missing token");
            return (StatusCode::UNAUTHORIZED, "missing webhook token").into_response();
        };
        if !constant_time_eq(expected_token.as_bytes(), provided.as_bytes()) {
            warn!("Rejected Emby webhook request: invalid token");
            return (StatusCode::UNAUTHORIZED, "invalid webhook token").into_response();
        }
    }

    if let Some(len) = req
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<usize>().ok())
        && len > MAX_WEBHOOK_BODY_BYTES
    {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            "emby webhook payload exceeds 1 MiB limit",
        )
            .into_response();
    }

    let (parts, body) = req.into_parts();
    let bytes = match to_bytes(body, MAX_WEBHOOK_BODY_BYTES).await {
        Ok(bytes) => bytes,
        Err(err) => {
            let msg = err.to_string();
            let status = if msg.to_ascii_lowercase().contains("length limit") {
                StatusCode::PAYLOAD_TOO_LARGE
            } else {
                StatusCode::BAD_REQUEST
            };
            return (status, format!("failed to read webhook body: {msg}")).into_response();
        }
    };

    let content_type = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.split(';').next().unwrap_or(v).trim().to_ascii_lowercase());

    let raw_json = if content_type.as_deref() == Some("multipart/form-data") {
        let rebuilt = axum::http::Request::from_parts(parts, Body::from(bytes));
        match extract_multipart_data_field(rebuilt).await {
            Ok(data) => data,
            Err(resp) => return *resp,
        }
    } else {
        bytes.to_vec()
    };

    let payload = match parse_emby_webhook_payload(&raw_json) {
        Ok(payload) => payload,
        Err(err) => return app_error_to_response(err),
    };

    match service.handle_payload(payload).await {
        Ok(outcome) => {
            info!(status = outcome.as_str(), "Processed Emby webhook callback");
            json_response(
                StatusCode::OK,
                &EmbyWebhookAck {
                    ok: true,
                    status: outcome.as_str(),
                },
            )
        }
        Err(err) => app_error_to_response(err),
    }
}

async fn extract_multipart_data_field(
    req: axum::http::Request<Body>,
) -> Result<Vec<u8>, Box<Response>> {
    let mut multipart = Multipart::from_request(req, &()).await.map_err(|err| {
        Box::new(
            (
                StatusCode::BAD_REQUEST,
                format!("invalid multipart payload: {err}"),
            )
                .into_response(),
        )
    })?;

    while let Some(field) = multipart.next_field().await.map_err(|err| {
        Box::new(
            (
                StatusCode::BAD_REQUEST,
                format!("invalid multipart field: {err}"),
            )
                .into_response(),
        )
    })? {
        if field.name() == Some("data") {
            let bytes = field.bytes().await.map_err(|err| {
                Box::new(
                    (
                        StatusCode::BAD_REQUEST,
                        format!("failed to read multipart data field: {err}"),
                    )
                        .into_response(),
                )
            })?;
            return Ok(bytes.to_vec());
        }
    }

    Err(Box::new(
        (
            StatusCode::BAD_REQUEST,
            "missing required multipart `data` field",
        )
            .into_response(),
    ))
}

fn extract_webhook_token(uri: &Uri, headers: &HeaderMap) -> Option<String> {
    if let Some(query) = uri.query() {
        for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
            if key == "token" {
                let trimmed = value.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_owned());
                }
            }
        }
    }

    if let Some(header_val) = headers
        .get("x-webhook-token")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        return Some(header_val.to_owned());
    }

    if let Some(auth_val) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
    {
        let mut parts = auth_val.splitn(2, char::is_whitespace);
        if let (Some(scheme), Some(token)) = (parts.next(), parts.next())
            && scheme.eq_ignore_ascii_case("bearer")
        {
            let trimmed = token.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }

    None
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let max_len = a.len().max(b.len());
    let mut diff = a.len() ^ b.len();
    for idx in 0..max_len {
        let byte_a = if idx < a.len() { a[idx] } else { 0 };
        let byte_b = if idx < b.len() { b[idx] } else { 0 };
        diff |= usize::from(byte_a ^ byte_b);
    }
    std::hint::black_box(diff) == 0
}

#[cfg(test)]
#[path = "emby_webhook_tests.rs"]
mod tests;
