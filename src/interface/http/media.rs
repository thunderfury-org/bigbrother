use std::{collections::HashMap, sync::Arc};

use axum::{
    Router,
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{IntoResponse, Redirect, Response},
    routing::get,
};
use reqwest::StatusCode;
use tracing::error;

use crate::{
    application::{ports::DriveRegistryHandle, resolve_download_url::ResolveDownloadUrlService},
    error::AppError,
    interface::runtime::MediaDownloadUrlService,
};

#[derive(Clone)]
pub(crate) struct MediaServerContext {
    pub path_prefix: String,
    pub resolver: Arc<MediaDownloadUrlService>,
    pub drive_registry: DriveRegistryHandle,
}

impl MediaServerContext {
    pub(crate) fn new(
        path_prefix: String,
        resolver: MediaDownloadUrlService,
        drive_registry: DriveRegistryHandle,
    ) -> Self {
        Self {
            path_prefix,
            resolver: Arc::new(resolver),
            drive_registry,
        }
    }
}

pub(crate) fn new_router(ctx: MediaServerContext) -> Router {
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
    let Some(primary_drive) = ctx.drive_registry.get_primary_drive() else {
        return map_app_error_to_response(AppError::InvalidParameter(
            "no enabled drive configured".to_owned(),
        ));
    };
    let user_agent = headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty());
    redirect_with_resolver(
        ctx.resolver.as_ref(),
        &primary_drive.drive_id,
        path,
        params,
        user_agent,
    )
    .await
}

async fn redirect_with_resolver(
    resolver: &ResolveDownloadUrlService,
    drive_id: &str,
    path: String,
    params: HashMap<String, String>,
    user_agent: Option<&str>,
) -> Response {
    let Some(file_id) = params
        .get("file_id")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
    else {
        return (StatusCode::BAD_REQUEST, "file_id is required").into_response();
    };

    match resolver.resolve(drive_id, file_id, user_agent).await {
        Ok(url) => Redirect::to(url.as_str()).into_response(),
        Err(AppError::Unauthorized(_)) => {
            error!(
                "Unauthorized to get download url of file {}, id: {}",
                path, file_id
            );
            (StatusCode::UNAUTHORIZED, "Unauthorized").into_response()
        }
        Err(AppError::NotFound(_)) => {
            error!("File {} not found, id: {}", path, file_id);
            (StatusCode::NOT_FOUND, "File not found").into_response()
        }
        Err(e) => {
            error!(
                "Failed to get download url of file {}, id: {}, {}",
                path, file_id, e
            );
            map_app_error_to_response(e)
        }
    }
}

pub(crate) fn map_app_error_to_response(error: AppError) -> Response {
    match &error {
        AppError::InvalidParameter(_) => {
            (StatusCode::BAD_REQUEST, error.to_string()).into_response()
        }
        AppError::NotFound(_) => (StatusCode::NOT_FOUND, error.to_string()).into_response(),
        AppError::Unauthorized(_) => (StatusCode::UNAUTHORIZED, error.to_string()).into_response(),
        AppError::Database(_, _) | AppError::Network(_, _) | AppError::ExternalService(_, _) => {
            (StatusCode::BAD_GATEWAY, error.to_string()).into_response()
        }
        AppError::Internal(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Failed to get download url",
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        application::ports::{DownloadUrlCache, DownloadUrlRequest, DownloadUrlSource},
        error::AppResult,
    };
    use axum::http::StatusCode as HttpStatusCode;
    use std::{
        collections::HashMap,
        sync::{Arc, Mutex},
        time::Duration,
    };

    #[derive(Clone, Default)]
    struct FakeCache {
        stored: Arc<Mutex<HashMap<String, String>>>,
    }

    #[async_trait::async_trait]
    impl DownloadUrlCache for FakeCache {
        async fn get_download_url(&self, key: &str) -> AppResult<Option<String>> {
            Ok(self.stored.lock().unwrap().get(key).cloned())
        }

        async fn set_download_url(&self, key: &str, url: &str, _ttl: Duration) -> AppResult<()> {
            self.stored
                .lock()
                .unwrap()
                .insert(key.to_string(), url.to_string());
            Ok(())
        }
    }

    #[derive(Clone)]
    enum FakeSourceResult {
        Url(String),
        NotFound,
        Error,
    }

    #[derive(Clone)]
    struct FakeSource {
        result: FakeSourceResult,
    }

    #[async_trait::async_trait]
    impl DownloadUrlSource for FakeSource {
        async fn get_download_url(&self, _request: &DownloadUrlRequest) -> AppResult<String> {
            match &self.result {
                FakeSourceResult::Url(url) => Ok(url.clone()),
                FakeSourceResult::NotFound => Err(AppError::NotFound("missing".to_string())),
                FakeSourceResult::Error => {
                    Err(AppError::ExternalService("upstream failed".into(), false))
                }
            }
        }
    }

    fn resolver(result: FakeSourceResult) -> ResolveDownloadUrlService {
        ResolveDownloadUrlService::new(FakeCache::default(), FakeSource { result })
    }

    #[tokio::test]
    async fn test_redirect_missing_file_id() {
        let response = redirect_with_resolver(
            &resolver(FakeSourceResult::Url("https://example.com".into())),
            "pan123-main",
            "test.mp4".to_string(),
            HashMap::new(),
            None,
        )
        .await;

        let (parts, _body) = response.into_parts();
        assert_eq!(parts.status, HttpStatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn test_redirect_empty_file_id() {
        let mut params = HashMap::new();
        params.insert("file_id".to_string(), "   ".to_string());

        let response = redirect_with_resolver(
            &resolver(FakeSourceResult::Url("https://example.com".into())),
            "pan123-main",
            "test.mp4".to_string(),
            params,
            None,
        )
        .await;

        let (parts, body) = response.into_parts();
        assert_eq!(parts.status, HttpStatusCode::BAD_REQUEST);

        let body_bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
        let body_str = String::from_utf8_lossy(&body_bytes);
        assert!(body_str.contains("file_id is required"));
    }

    #[tokio::test]
    async fn test_redirect_from_cache() {
        let cache = FakeCache::default();
        let test_url = "https://example.com/download/test.mp4";

        // Resolve once to populate the cache via the service's public API.
        let resolver = ResolveDownloadUrlService::new(
            cache.clone(),
            FakeSource {
                result: FakeSourceResult::Url(test_url.to_string()),
            },
        );
        resolver
            .resolve("pan123-main", "12345", None)
            .await
            .unwrap();

        // Now resolve with a source that would fail — should hit cache.
        let resolver = ResolveDownloadUrlService::new(
            cache.clone(),
            FakeSource {
                result: FakeSourceResult::NotFound,
            },
        );

        let mut params = HashMap::new();
        params.insert("file_id".to_string(), "12345".to_string());

        let response = redirect_with_resolver(
            &resolver,
            "pan123-main",
            "test.mp4".to_string(),
            params,
            None,
        )
        .await;

        let (parts, _body) = response.into_parts();
        assert_eq!(parts.status, HttpStatusCode::SEE_OTHER);
        assert_eq!(parts.headers.get("location").unwrap(), test_url);
    }

    #[tokio::test]
    async fn test_redirect_not_found() {
        let response = redirect_with_resolver(
            &resolver(FakeSourceResult::NotFound),
            "pan123-main",
            "test.mp4".to_string(),
            HashMap::from([("file_id".to_string(), "12345".to_string())]),
            None,
        )
        .await;

        let (parts, _body) = response.into_parts();
        assert_eq!(parts.status, HttpStatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn test_redirect_dependency_error_maps_to_bad_gateway() {
        let response = redirect_with_resolver(
            &resolver(FakeSourceResult::Error),
            "pan123-main",
            "test.mp4".to_string(),
            HashMap::from([("file_id".to_string(), "12345".to_string())]),
            None,
        )
        .await;

        let (parts, _body) = response.into_parts();
        assert_eq!(parts.status, HttpStatusCode::BAD_GATEWAY);
    }
}
