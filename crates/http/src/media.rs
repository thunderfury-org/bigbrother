use std::{collections::HashMap, sync::Arc};

use axum::{
    Router,
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    routing::get,
};
use reqwest::StatusCode;
use tracing::error;

use bigbrother_application::playback::resolve_download_url::ResolveDownloadUrlService as MediaDownloadUrlService;
use bigbrother_application::playback::resolve_download_url::ResolveDownloadUrlService;
use bigbrother_domain::{error::AppError, library::parse_strm_target_from_query_params};

#[derive(Clone)]
pub struct MediaServerContext {
    pub path_prefix: String,
    pub resolver: Arc<MediaDownloadUrlService>,
}

impl MediaServerContext {
    pub fn new(path_prefix: String, resolver: MediaDownloadUrlService) -> Self {
        Self {
            path_prefix,
            resolver: Arc::new(resolver),
        }
    }
}

pub fn new_router(ctx: MediaServerContext) -> Router {
    let path = format!("{}/{{*path}}", ctx.path_prefix);
    Router::new()
        .route(path.as_str(), get(redirect))
        .with_state(ctx)
}

async fn redirect(
    State(ctx): State<MediaServerContext>,
    headers: HeaderMap,
    Path(path): Path<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let user_agent = headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty());
    redirect_with_resolver(ctx.resolver.as_ref(), path, params, user_agent).await
}

async fn redirect_with_resolver(
    resolver: &ResolveDownloadUrlService,
    path: String,
    params: HashMap<String, String>,
    user_agent: Option<&str>,
) -> Response {
    let target = match parse_strm_target_from_query_params(&params) {
        Ok(target) => target,
        Err(msg) => return (StatusCode::BAD_REQUEST, msg).into_response(),
    };

    match resolver.resolve_target(&target, user_agent).await {
        Ok(url) => (StatusCode::FOUND, [(axum::http::header::LOCATION, url)]).into_response(),
        Err(AppError::Unauthorized(_)) => {
            error!(
                "Unauthorized to get download url of file {}, target: {:?}",
                path, target
            );
            (StatusCode::UNAUTHORIZED, "Unauthorized").into_response()
        }
        Err(AppError::NotFound(_)) => {
            error!("File {} not found, target: {:?}", path, target);
            (StatusCode::NOT_FOUND, "File not found").into_response()
        }
        Err(e) => {
            error!(
                "Failed to get download url of file {}, target: {:?}, {}",
                path, target, e
            );
            map_app_error_to_response(e)
        }
    }
}

pub(super) fn map_playback_error_status(error: &AppError) -> StatusCode {
    match error {
        AppError::Unauthorized(_) => StatusCode::UNAUTHORIZED,
        AppError::NotFound(_) => StatusCode::NOT_FOUND,
        AppError::Network(_, _) | AppError::ExternalService(_, _) => StatusCode::BAD_GATEWAY,
        other => super::console::app_error_status(other),
    }
}

pub fn map_app_error_to_response(error: AppError) -> Response {
    let status = map_playback_error_status(&error);
    let body = match &error {
        AppError::Internal(_) => "Failed to get download url".to_owned(),
        _ => error.to_string(),
    };
    (status, body).into_response()
}

#[cfg(test)]
#[path = "media_tests.rs"]
mod tests;
