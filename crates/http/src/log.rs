use axum::{body::Body, http::Request, response::Response};
use std::task::{Context, Poll};
use std::time::Instant;
use tower::{Layer, Service};
use trace_id::TraceId;
use tracing::{Instrument, info, info_span};

#[derive(Clone)]
pub struct LogLayer;

impl<S> Layer<S> for LogLayer {
    type Service = LogMiddleware<S>;

    fn layer(&self, inner: S) -> Self::Service {
        LogMiddleware { inner }
    }
}

#[derive(Clone)]
pub struct LogMiddleware<S> {
    inner: S,
}

impl<S> Service<Request<Body>> for LogMiddleware<S>
where
    S: Service<Request<Body>, Response = Response> + Clone + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = S::Error;
    type Future = std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Self::Response, Self::Error>> + Send>,
    >;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, req: Request<Body>) -> Self::Future {
        let method = req.method().clone();
        let redacted_uri = redact_uri_for_log(req.uri());

        let user_agent = req
            .headers()
            .get("user-agent")
            .and_then(|h| h.to_str().ok())
            .map(|s| s.to_string())
            .unwrap_or_else(|| "-".to_string());

        let referer = req
            .headers()
            .get("referer")
            .and_then(|h| h.to_str().ok())
            .map(redact_url_query)
            .unwrap_or_else(|| "-".to_string());

        let trace_id = req
            .extensions()
            .get::<TraceId>()
            .cloned()
            .unwrap_or_default();
        let span = info_span!(
            "request",
            trace_id = %trace_id.as_str()
        );

        let start = Instant::now();
        let future = self.inner.call(req);

        Box::pin(
            async move {
                let response = future.await?;

                let status = response.status();
                let latency_ms = start.elapsed().as_millis();
                info!(
                    "{} \"{}\" {} \"{}\" \"{}\" {}ms",
                    method,
                    redacted_uri,
                    status.as_u16(),
                    referer,
                    user_agent,
                    latency_ms
                );

                Ok(response)
            }
            .instrument(span),
        )
    }
}

const SENSITIVE_QUERY_KEYS: &[&str] = &[
    "token",
    "api_key",
    "x-emby-token",
    "access_token",
    "secret",
    "password",
];

pub(crate) fn redact_uri_for_log(uri: &axum::http::Uri) -> String {
    let raw = uri.to_string();
    redact_url_query(&raw)
}

fn redact_url_query(raw: &str) -> String {
    let Some((prefix, rest)) = raw.split_once('?') else {
        return raw.to_owned();
    };
    let (query, fragment) = match rest.split_once('#') {
        Some((q, f)) => (q, Some(f)),
        None => (rest, None),
    };

    let redacted_pairs: Vec<String> = query
        .split('&')
        .map(|pair| {
            let Some((raw_key, _raw_val)) = pair.split_once('=') else {
                return pair.to_owned();
            };
            if is_sensitive_query_key(raw_key) {
                format!("{raw_key}=[REDACTED]")
            } else {
                pair.to_owned()
            }
        })
        .collect();

    let mut out = String::with_capacity(raw.len());
    out.push_str(prefix);
    out.push('?');
    out.push_str(&redacted_pairs.join("&"));
    if let Some(frag) = fragment {
        out.push('#');
        out.push_str(frag);
    }
    out
}

fn is_sensitive_query_key(raw_key: &str) -> bool {
    if SENSITIVE_QUERY_KEYS
        .iter()
        .any(|k| raw_key.eq_ignore_ascii_case(k))
    {
        return true;
    }
    let decoded = url::form_urlencoded::parse(format!("{raw_key}=").as_bytes())
        .next()
        .map(|(k, _)| k.into_owned());
    match decoded {
        Some(key) => SENSITIVE_QUERY_KEYS
            .iter()
            .any(|k| key.eq_ignore_ascii_case(k)),
        None => false,
    }
}

#[cfg(test)]
#[path = "log_tests.rs"]
mod tests;
