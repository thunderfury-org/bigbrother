use std::sync::Arc;

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{DefaultBodyLimit, FromRequest, Multipart, State},
    http::{HeaderMap, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::post,
};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};
use tracing::{info, warn};

use bigbrother_application::ops::emby_webhook::{
    EmbyWebhookEvent, EmbyWebhookItem, EmbyWebhookServer, EmbyWebhookService,
};
use bigbrother_config::coordinator::ConfigCoordinator;
use bigbrother_domain::error::{AppError, AppResult};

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

#[derive(Debug, Deserialize)]
struct RawEmbyWebhookPayload {
    #[serde(rename = "Event")]
    event: String,
    #[serde(default, rename = "Server")]
    server: Option<RawEmbyWebhookServer>,
    #[serde(default, rename = "Item")]
    item: Option<RawEmbyWebhookItem>,
}

#[derive(Debug, Deserialize)]
struct RawEmbyWebhookServer {
    #[serde(default, rename = "Id", deserialize_with = "deserialize_optional_id")]
    id: Option<String>,
    #[serde(default, rename = "Name")]
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawEmbyWebhookItem {
    #[serde(default, rename = "Id", deserialize_with = "deserialize_optional_id")]
    id: Option<String>,
    #[serde(default, rename = "Name")]
    name: Option<String>,
    #[serde(default, rename = "Type")]
    item_type: Option<String>,
    #[serde(default, rename = "ProductionYear")]
    production_year: Option<i32>,
    #[serde(default, rename = "CommunityRating")]
    community_rating: Option<f64>,
    #[serde(default, rename = "Genres")]
    genres: Option<Vec<String>>,
    #[serde(default, rename = "Overview")]
    overview: Option<String>,
    #[serde(default, rename = "SeriesName")]
    series_name: Option<String>,
    #[serde(
        default,
        rename = "SeriesId",
        deserialize_with = "deserialize_optional_id"
    )]
    series_id: Option<String>,
    #[serde(default, rename = "ParentIndexNumber")]
    parent_index_number: Option<i32>,
    #[serde(default, rename = "IndexNumber")]
    index_number: Option<i32>,
    #[serde(default, rename = "IndexNumberEnd")]
    index_number_end: Option<i32>,
}

fn deserialize_optional_id<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    let Some(value) = value else {
        return Ok(None);
    };
    let raw = match value {
        serde_json::Value::String(s) => s,
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Null => return Ok(None),
        other => {
            return Err(serde::de::Error::custom(format!(
                "expected string, number, or null for id, got {other}"
            )));
        }
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        Ok(None)
    } else {
        Ok(Some(trimmed.to_owned()))
    }
}

pub(crate) fn parse_emby_webhook_payload(bytes: &[u8]) -> AppResult<EmbyWebhookEvent> {
    let raw: RawEmbyWebhookPayload = serde_json::from_slice(bytes)
        .map_err(|err| AppError::InvalidParameter(format!("invalid Emby webhook JSON: {err}")))?;
    if raw.event.trim().is_empty() {
        return Err(AppError::InvalidParameter(
            "Emby webhook payload Event cannot be empty".to_owned(),
        ));
    }
    Ok(EmbyWebhookEvent {
        event: raw.event,
        server: raw.server.map(|s| EmbyWebhookServer {
            id: s.id,
            name: s.name,
        }),
        item: raw.item.map(|i| EmbyWebhookItem {
            id: i.id,
            name: i.name,
            item_type: i.item_type,
            production_year: i.production_year,
            community_rating: i.community_rating,
            genres: i.genres,
            overview: i.overview,
            series_name: i.series_name,
            series_id: i.series_id,
            season_number: i.parent_index_number,
            episode_number: i.index_number,
            episode_number_end: i.index_number_end,
        }),
    })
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

    let event = match parse_emby_webhook_payload(&raw_json) {
        Ok(event) => event,
        Err(err) => return app_error_to_response(err),
    };

    match service.handle_event(event).await {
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
                return (!trimmed.is_empty()).then(|| trimmed.to_owned());
            }
        }
    }

    if let Some(raw_header) = headers.get("x-webhook-token") {
        let trimmed = raw_header.to_str().ok().map(str::trim)?;
        return (!trimmed.is_empty()).then(|| trimmed.to_owned());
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
    // Hash both inputs to fixed-size 32-byte digests so comparison leaks neither length nor byte position.
    let digest_a = Sha256::digest(a);
    let digest_b = Sha256::digest(b);
    let mut diff = 0u8;
    for (&byte_a, &byte_b) in digest_a.iter().zip(digest_b.iter()) {
        diff |= byte_a ^ byte_b;
    }
    std::hint::black_box(diff) == 0
}

#[cfg(test)]
#[path = "emby_webhook_tests.rs"]
mod tests;
