use std::sync::{Arc, RwLock as StdRwLock};

use axum::{
    Router,
    body::{Body, Bytes},
    extract::State,
    http::{HeaderMap, HeaderName, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::any,
};
use futures::future::BoxFuture;
use reqwest::Url;
use tracing::{error, info, warn};

use bigbrother_application::playback::emby_proxy::BigbrotherStrmMatcher;
use bigbrother_application::playback::resolve_download_url::ResolveDownloadUrlService as MediaDownloadUrlService;
use bigbrother_config::{
    config::AppConfig,
    coordinator::{ConfigReloadHandler, EditableSection},
};
use bigbrother_domain::{
    error::{AppError, AppResult},
    library::StrmTarget,
};

pub trait DownloadUrlResolver: Send + Sync {
    fn resolve_download_url(
        &self,
        target: StrmTarget,
        user_agent: Option<String>,
    ) -> BoxFuture<'static, AppResult<String>>;
}

#[derive(Clone)]
pub struct DbFirstDownloadUrlResolver {
    pub resolver: MediaDownloadUrlService,
}

impl DownloadUrlResolver for DbFirstDownloadUrlResolver {
    fn resolve_download_url(
        &self,
        target: StrmTarget,
        user_agent: Option<String>,
    ) -> BoxFuture<'static, AppResult<String>> {
        let resolver = self.resolver.clone();
        Box::pin(async move {
            resolver
                .resolve_target(&target, user_agent.as_deref())
                .await
        })
    }
}

#[derive(Clone)]
struct EmbyUpstreamSnapshot {
    upstream_base_url: Url,
    api_key: Option<String>,
}

#[derive(Clone)]
pub struct EmbyProxyContext {
    upstream: Arc<StdRwLock<EmbyUpstreamSnapshot>>,
    client: reqwest::Client,
    matcher: BigbrotherStrmMatcher,
    resolver: Arc<dyn DownloadUrlResolver>,
}

impl EmbyProxyContext {
    pub fn new(
        upstream_base_url: String,
        api_key: Option<String>,
        advertise_base_url: String,
        strm_path_prefix: String,
        resolver: impl DownloadUrlResolver + 'static,
    ) -> AppResult<Self> {
        let upstream_base_url = parse_upstream_url(&upstream_base_url)?;
        // reqwest 0.13 uses `rustls-no-provider` to reuse `ring` (no PQ support)
        // instead of pulling `aws-lc-sys` (~40s build).
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .build()
            .map_err(|err| {
                AppError::Internal(format!("failed to build emby proxy client: {err}"))
            })?;

        Ok(Self {
            upstream: Arc::new(StdRwLock::new(EmbyUpstreamSnapshot {
                upstream_base_url,
                api_key,
            })),
            client,
            matcher: BigbrotherStrmMatcher::new(advertise_base_url, strm_path_prefix),
            resolver: Arc::new(resolver),
        })
    }

    fn read_upstream(&self) -> EmbyUpstreamSnapshot {
        self.upstream
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn update_upstream(&self, upstream_base_url: &str, api_key: Option<&str>) -> AppResult<()> {
        let parsed = parse_upstream_url(upstream_base_url)?;
        let mut guard = self
            .upstream
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.upstream_base_url = parsed;
        guard.api_key = api_key.map(str::to_owned);
        Ok(())
    }
}

#[async_trait::async_trait]
impl ConfigReloadHandler for EmbyProxyContext {
    async fn on_section_updated(
        &self,
        section: EditableSection,
        _previous: &AppConfig,
        current: &AppConfig,
    ) {
        if section != EditableSection::MediaEmby {
            return;
        }
        let Some(server_url) = current.media.emby.get_server_url() else {
            return;
        };
        if let Err(err) = self.update_upstream(&server_url, current.media.emby.get_api_key()) {
            warn!("Failed to reload Emby proxy upstream config: {err}");
        } else {
            info!("Reloaded Emby proxy upstream URL and API key");
        }
    }
}

fn parse_upstream_url(raw: &str) -> AppResult<Url> {
    Url::parse(raw.trim_end_matches('/'))
        .map_err(|err| AppError::InvalidParameter(format!("invalid emby upstream url: {err}")))
}

pub fn new_router(ctx: EmbyProxyContext) -> Router {
    Router::new()
        .route("/{*path}", any(proxy_handler))
        .route("/", any(proxy_root_handler))
        .with_state(ctx)
}

async fn proxy_root_handler(
    State(ctx): State<EmbyProxyContext>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> Response {
    proxy_request_fallback(&ctx, method, headers, uri, body).await
}

async fn proxy_handler(
    State(ctx): State<EmbyProxyContext>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> Response {
    proxy_request(&ctx, method, headers, uri, body).await
}

async fn proxy_request(
    ctx: &EmbyProxyContext,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> Response {
    if is_video_stream_route(&method, uri.path()) {
        return proxy_video_stream(ctx, method, headers, uri, body).await;
    }

    if is_playback_info_route(&method, uri.path()) {
        return proxy_playback_info(ctx, method, headers, uri, body).await;
    }

    proxy_request_fallback(ctx, method, headers, uri, body).await
}

async fn proxy_request_fallback(
    ctx: &EmbyProxyContext,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> Response {
    match forward(ctx, method, headers, uri, body).await {
        Ok(response) => response,
        Err(err) => (StatusCode::BAD_GATEWAY, err.to_string()).into_response(),
    }
}

fn is_playback_info_route(method: &Method, path: &str) -> bool {
    (*method == Method::GET || *method == Method::POST) && playback_item_id(path).is_some()
}

fn playback_item_id(path: &str) -> Option<&str> {
    path.strip_prefix("/emby/Items/")
        .and_then(|rest| rest.strip_suffix("/PlaybackInfo"))
}

fn is_video_stream_route(method: &Method, path: &str) -> bool {
    *method == Method::GET && video_stream_item_id(path).is_some()
}

fn video_stream_item_id(path: &str) -> Option<&str> {
    let rest = path.strip_prefix("/emby/Videos/")?;
    let mut parts = rest.split('/');
    let item_id = parts.next()?;
    matches!(parts.next(), Some("stream" | "original")).then_some(item_id)
}

fn query_param(uri: &Uri, key: &str) -> Option<String> {
    uri.query()?.split('&').find_map(|pair| {
        let (left, right) = pair.split_once('=')?;
        left.eq_ignore_ascii_case(key).then(|| right.to_string())
    })
}

fn request_emby_auth_query(uri: &Uri, headers: &HeaderMap) -> Option<(String, String)> {
    if let Some(value) = query_param(uri, "api_key") {
        return Some(("api_key".to_string(), value));
    }
    if let Some(value) = query_param(uri, "X-Emby-Token") {
        return Some(("X-Emby-Token".to_string(), value));
    }
    headers
        .get("X-Emby-Token")
        .and_then(|value| value.to_str().ok())
        .map(|value| ("X-Emby-Token".to_string(), value.to_string()))
}

async fn proxy_video_stream(
    ctx: &EmbyProxyContext,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> Response {
    let Some(media_source_id) = query_param(&uri, "MediaSourceId") else {
        return proxy_request_fallback(ctx, method, headers, uri, body).await;
    };
    let Some(item_id) = video_stream_item_id(uri.path()) else {
        return proxy_request_fallback(ctx, method, headers, uri, body).await;
    };
    let request_auth_query = request_emby_auth_query(&uri, &headers);

    match fetch_item_media_sources(
        ctx,
        item_id,
        request_auth_query
            .as_ref()
            .map(|(key, value)| (key.as_str(), value.as_str())),
    )
    .await
    {
        Ok(item_json) => {
            if let Some(target) =
                bigbrother_application::playback::emby_proxy::playback_target_for_media_source(
                    &item_json,
                    media_source_id.as_str(),
                    &ctx.matcher,
                )
            {
                let user_agent = headers
                    .get(axum::http::header::USER_AGENT)
                    .and_then(|value| value.to_str().ok())
                    .map(|value| value.trim().to_owned())
                    .filter(|value| !value.is_empty());
                return match ctx.resolver.resolve_download_url(target, user_agent).await {
                    Ok(url) => {
                        (StatusCode::FOUND, [(axum::http::header::LOCATION, url)]).into_response()
                    }
                    Err(AppError::Unauthorized(_)) => {
                        (StatusCode::UNAUTHORIZED, "Unauthorized").into_response()
                    }
                    Err(AppError::NotFound(_)) => {
                        (StatusCode::NOT_FOUND, "File not found").into_response()
                    }
                    Err(err) => crate::media::map_app_error_to_response(err),
                };
            }

            proxy_request_fallback(ctx, method, headers, uri, body).await
        }
        Err(_) => proxy_request_fallback(ctx, method, headers, uri, body).await,
    }
}

async fn fetch_item_media_sources(
    ctx: &EmbyProxyContext,
    item_id: &str,
    request_auth_query: Option<(&str, &str)>,
) -> AppResult<serde_json::Value> {
    let upstream = ctx.read_upstream();
    let mut url = upstream.upstream_base_url;
    url.set_path("/Items");
    url.set_query(None);
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("Ids", item_id);
        query.append_pair("Limit", "1");
        query.append_pair("Fields", "Path,MediaSources");
        if let Some(api_key) = upstream.api_key.as_deref() {
            query.append_pair("api_key", api_key);
        } else if let Some((key, value)) = request_auth_query {
            query.append_pair(key, value);
        }
    }

    ctx.client
        .get(url)
        .send()
        .await
        .map_err(|err| {
            AppError::ExternalService(format!("failed to query emby item: {err}"), false)
        })?
        .json::<serde_json::Value>()
        .await
        .map_err(|err| {
            AppError::ExternalService(format!("failed to parse emby item response: {err}"), false)
        })
}

async fn proxy_playback_info(
    ctx: &EmbyProxyContext,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> Response {
    match forward_raw(ctx, method, headers, uri.clone(), body).await {
        Ok((status, response_headers, response_body)) => {
            if !status.is_success() {
                return build_response(status, response_headers, response_body);
            }

            let Some(item_id) = playback_item_id(uri.path()) else {
                return build_response(status, response_headers, response_body);
            };

            let Ok(mut json) = serde_json::from_slice::<serde_json::Value>(&response_body) else {
                error!(
                    "serde json failed for playback info for item_id: {}",
                    item_id
                );
                return build_response(status, response_headers, response_body);
            };

            if !bigbrother_application::playback::emby_proxy::rewrite_playback_info(
                &mut json,
                item_id,
                &ctx.matcher,
            ) {
                return build_response(status, response_headers, response_body);
            }

            match serde_json::to_vec(&json) {
                Ok(body) => {
                    let mut headers = response_headers;
                    headers.remove(axum::http::header::CONTENT_LENGTH);
                    headers.insert(
                        axum::http::header::CONTENT_TYPE,
                        axum::http::HeaderValue::from_static("application/json"),
                    );
                    build_response(status, headers, Bytes::from(body))
                }
                Err(err) => (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response(),
            }
        }
        Err(err) => (StatusCode::BAD_GATEWAY, err.to_string()).into_response(),
    }
}

async fn forward(
    ctx: &EmbyProxyContext,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> AppResult<Response> {
    let upstream_response = send_upstream_request(ctx, method, headers, uri, body).await?;
    response_from_reqwest(upstream_response).await
}

async fn forward_raw(
    ctx: &EmbyProxyContext,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> AppResult<(StatusCode, HeaderMap, Bytes)> {
    let upstream_response = send_upstream_request(ctx, method, headers, uri, body).await?;
    let status = upstream_response.status();
    let headers = upstream_response.headers().clone();
    let body = upstream_response.bytes().await.map_err(|err| {
        AppError::ExternalService(format!("failed to read emby response body: {err}"), false)
    })?;

    Ok((status, headers, body))
}

async fn send_upstream_request(
    ctx: &EmbyProxyContext,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> AppResult<reqwest::Response> {
    let upstream = ctx.read_upstream();
    let upstream = build_upstream_url(&upstream.upstream_base_url, &uri)?;

    let mut request = ctx.client.request(method, upstream);
    let connection_headers = connection_header_tokens(&headers);
    for (name, value) in headers.iter() {
        if !should_forward_request_header(name, connection_headers.as_slice()) {
            continue;
        }
        request = request.header(name, value);
    }

    request.body(body).send().await.map_err(|err| {
        AppError::ExternalService(format!("failed to proxy request to emby: {err}"), false)
    })
}

async fn response_from_reqwest(upstream_response: reqwest::Response) -> AppResult<Response> {
    let status = upstream_response.status();
    let headers = upstream_response.headers().clone();
    let connection_headers = connection_header_tokens(&headers);
    let body = Body::from_stream(upstream_response.bytes_stream());

    let mut builder = Response::builder().status(status);
    for (name, value) in headers.iter() {
        if !should_forward_response_header(name, connection_headers.as_slice()) {
            continue;
        }
        builder = builder.header(name, value);
    }

    builder
        .body(body)
        .map_err(|err| AppError::Internal(format!("failed to build proxy response: {err}")))
}

fn build_response(status: StatusCode, headers: HeaderMap, body: Bytes) -> Response {
    let connection_headers = connection_header_tokens(&headers);

    let mut builder = Response::builder().status(status);
    for (name, value) in headers.iter() {
        if !should_forward_response_header(name, connection_headers.as_slice()) {
            continue;
        }
        builder = builder.header(name, value);
    }

    builder
        .body(Body::from(body))
        .unwrap_or_else(|err| (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response())
}

fn build_upstream_url(upstream_base_url: &Url, uri: &Uri) -> AppResult<Url> {
    let mut raw = upstream_base_url.origin().ascii_serialization();
    raw.push_str(uri.path());
    if let Some(query) = uri.query() {
        raw.push('?');
        raw.push_str(query);
    }

    Url::parse(raw.as_str()).map_err(|err| {
        AppError::InvalidParameter(format!("invalid proxied emby request uri: {err}"))
    })
}

fn should_forward_request_header(name: &HeaderName, connection_headers: &[String]) -> bool {
    !is_hop_by_hop_header(name)
        && !is_connection_header_token(name, connection_headers)
        && !name.as_str().eq_ignore_ascii_case("host")
}

fn should_forward_response_header(name: &HeaderName, connection_headers: &[String]) -> bool {
    !is_hop_by_hop_header(name)
        && !is_connection_header_token(name, connection_headers)
        && !name.as_str().eq_ignore_ascii_case("content-length")
}

fn is_hop_by_hop_header(name: &HeaderName) -> bool {
    matches!(
        name.as_str().to_ascii_lowercase().as_str(),
        "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
    )
}

fn is_connection_header_token(name: &HeaderName, connection_headers: &[String]) -> bool {
    connection_headers
        .iter()
        .any(|header| name.as_str().eq_ignore_ascii_case(header.as_str()))
}

fn connection_header_tokens(headers: &HeaderMap) -> Vec<String> {
    headers
        .get_all("connection")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

#[cfg(test)]
#[path = "emby_proxy_tests.rs"]
mod db_playback_tests;

#[cfg(test)]
#[path = "emby_proxy_unit_tests.rs"]
mod tests;
