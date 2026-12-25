pub mod emby;
pub mod ntfy;
pub mod openai;
pub mod pan1;
pub mod pan115;
pub mod pan115_drive;
pub mod pan123;
pub mod quark;
pub mod telegram;
pub mod tmdb;

mod http;

use std::{sync::LazyLock, time::Duration};

use reqwest::StatusCode;

pub(crate) const MAX_PROBE_ERROR_PAYLOAD_CHARS: usize = 240;

/// Installs `ring` as the process-default `rustls` `CryptoProvider`.
///
/// `reqwest` 0.13 uses `rustls-no-provider` to avoid pulling `aws-lc-sys`
/// alongside the `ring` provider already brought in by `teloxide` / `sea-orm`.
/// Safe to call multiple times; subsequent calls are no-ops.
#[allow(deprecated)] // Reuses `ring` (no PQ support) to avoid the ~40s aws-lc-sys build.
pub fn install_rustls_ring_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

static PROBE_HTTP_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    install_rustls_ring_provider();
    reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .expect("failed to create probe http client")
});

pub(crate) fn probe_http_client() -> &'static reqwest::Client {
    &PROBE_HTTP_CLIENT
}

pub fn sanitize_error_message(message: &str, secrets: &[&str]) -> String {
    let mut sanitized = message.to_owned();
    for secret in secrets {
        let trimmed = secret.trim();
        if !trimmed.is_empty() {
            sanitized = sanitized.replace(trimmed, "[REDACTED]");
        }
    }
    redact_query_param_value(&mut sanitized, "api_key");
    redact_query_param_value(&mut sanitized, "refresh_ui");
    redact_query_param_value(&mut sanitized, "accesstoken");
    redact_query_param_value(&mut sanitized, "password");
    redact_authorization_header(&mut sanitized);
    redact_telegram_bot_token(&mut sanitized);
    sanitized
}

pub(crate) fn redact_authorization_header(text: &mut String) {
    let needle = b"authorization";
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut pos = 0usize;

    while pos < bytes.len() {
        let Some(rel_idx) = bytes[pos..]
            .windows(needle.len())
            .position(|w| w.eq_ignore_ascii_case(needle))
        else {
            out.push_str(&text[pos..]);
            break;
        };
        let key_start = pos + rel_idx;
        let key_end = key_start + needle.len();
        let after_key = &bytes[key_end..];

        // Match optional closing quote (`"authorization":`), optional horizontal whitespace, then `:`.
        let mut sep = 0usize;
        if matches!(after_key.first(), Some(b'"' | b'\'')) {
            sep += 1;
        }
        while matches!(after_key.get(sep), Some(b' ' | b'\t')) {
            sep += 1;
        }
        if after_key.get(sep) != Some(&b':') {
            out.push_str(&text[pos..key_end]);
            pos = key_end;
            continue;
        }
        sep += 1;
        while matches!(after_key.get(sep), Some(b' ' | b'\t')) {
            sep += 1;
        }

        let header_end = key_end + sep;
        out.push_str(&text[pos..header_end]);

        let after_ws = &text[header_end..];
        let (quote, content) = match after_ws.as_bytes().first().copied() {
            Some(q @ (b'"' | b'\'')) => {
                out.push(q as char);
                (Some(q as char), &after_ws[1..])
            }
            _ => (None, after_ws),
        };
        let val_end = match quote {
            Some(q) => content.find([q, '\r', '\n']).unwrap_or(content.len()),
            None => content
                .find(['\r', '\n', ';', '"', '\'', '}', ']', ','])
                .unwrap_or(content.len()),
        };
        if val_end > 0 {
            out.push_str("[REDACTED]");
        }
        pos = header_end + usize::from(quote.is_some()) + val_end;
    }

    *text = out;
}

pub(crate) fn redact_telegram_bot_token(text: &mut String) {
    let needle = "/bot";
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();

    while let Some(idx) = rest.find(needle) {
        let prefix_end = idx + needle.len();
        out.push_str(&rest[..prefix_end]);
        let after_bot = &rest[prefix_end..];
        let val_end = after_bot
            .find(|c: char| {
                matches!(
                    c,
                    '/' | '?' | '#' | '&' | ' ' | '\t' | '\r' | '\n' | '"' | '\'' | ']' | ')' | ','
                )
            })
            .unwrap_or(after_bot.len());
        if val_end > 0 {
            out.push_str("[REDACTED]");
        }
        rest = &after_bot[val_end..];
    }
    out.push_str(rest);
    *text = out;
}

pub(crate) fn truncate_error_payload(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    match trimmed.char_indices().nth(max_chars) {
        Some((byte_idx, _)) => format!("{}...", &trimmed[..byte_idx]),
        None => trimmed.to_owned(),
    }
}

pub(crate) fn redact_query_param_value(text: &mut String, param: &str) {
    let needle = format!("{param}=");
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();

    while let Some(idx) = rest.find(&needle) {
        let prefix_end = idx + needle.len();
        out.push_str(&rest[..prefix_end]);
        out.push_str("[REDACTED]");
        let after_eq = &rest[prefix_end..];
        let val_end = after_eq
            .find(|c: char| {
                matches!(
                    c,
                    '&' | ';' | ' ' | '\t' | '\r' | '\n' | '"' | '\'' | ']' | ')' | ','
                )
            })
            .unwrap_or(after_eq.len());
        rest = &after_eq[val_end..];
    }
    out.push_str(rest);
    *text = out;
}

pub(crate) fn map_probe_reqwest_error(err: reqwest::Error, secrets: &[&str]) -> RequestError {
    let is_timeout = err.is_timeout();
    let is_connect = err.is_connect();
    let sanitized = sanitize_error_message(&err.without_url().to_string(), secrets);
    if is_timeout {
        RequestError::Timeout(sanitized)
    } else if is_connect {
        RequestError::ConnectError(sanitized)
    } else {
        RequestError::Other(sanitized)
    }
}

pub(crate) fn map_probe_status_error(
    status: StatusCode,
    url: &str,
    payload: &str,
    secrets: &[&str],
) -> RequestError {
    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        return RequestError::Unauthorized;
    }

    let sanitized_url = sanitize_error_message(url, secrets);
    if status == StatusCode::NOT_FOUND {
        return RequestError::NotFound(format!("resource not found, url: {sanitized_url}"));
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        return RequestError::TooManyRequests;
    }

    let sanitized_payload = sanitize_error_message(payload, secrets);
    let truncated_payload =
        truncate_error_payload(&sanitized_payload, MAX_PROBE_ERROR_PAYLOAD_CHARS);
    let message = format!(
        "http request to {sanitized_url} failed, status: {status}, payload: {truncated_payload}",
    );
    if status.is_client_error() {
        RequestError::BadRequest(message)
    } else {
        RequestError::ServerError(message)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RequestError {
    #[error("already exists")]
    AlreadyExists,

    #[error("share cancelled, {0}")]
    ShareCancelled(String),

    #[error("unauthorized")]
    Unauthorized,

    #[error("not found, {0}")]
    NotFound(String),

    #[error("too many requests")]
    TooManyRequests,

    #[error("bad request, {0}")]
    BadRequest(String),

    #[error("connect error, {0}")]
    ConnectError(String),

    #[error("timeout, {0}")]
    Timeout(String),

    #[error("server error, {0}")]
    ServerError(String),

    #[error("error, {0}")]
    Other(String),
}

pub type RequestResult<T> = std::result::Result<T, RequestError>;

impl From<reqwest_middleware::Error> for RequestError {
    fn from(e: reqwest_middleware::Error) -> Self {
        match e {
            reqwest_middleware::Error::Reqwest(e) => Self::from(e),
            reqwest_middleware::Error::Middleware(e) => {
                Self::Other(format!("middleware error: {e}"))
            }
        }
    }
}

impl From<reqwest::Error> for RequestError {
    fn from(e: reqwest::Error) -> Self {
        if e.is_timeout() {
            Self::Timeout(e.to_string())
        } else if e.is_connect() {
            Self::ConnectError(e.to_string())
        } else {
            let url = e.url().map(|u| u.to_string()).unwrap_or_default();
            Self::Other(format!("http request to {url} error: {e}"))
        }
    }
}
