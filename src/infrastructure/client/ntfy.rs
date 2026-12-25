use std::fmt;

use base64::{Engine, engine::general_purpose::STANDARD as BASE64_STANDARD};
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use serde::{Deserialize, Serialize};

use super::{
    RequestError, RequestResult, map_probe_reqwest_error, map_probe_status_error,
    probe_http_client, sanitize_error_message,
};

pub const DEFAULT_NTFY_SERVER_URL: &str = "https://ntfy.sh";
pub const DEFAULT_NTFY_TITLE: &str = "BigBrother";
pub const DEFAULT_NTFY_PRIORITY: u8 = 3;
pub const MIN_NTFY_PRIORITY: u8 = 1;
pub const MAX_NTFY_PRIORITY: u8 = 5;

#[derive(Clone, Default, PartialEq, Eq)]
pub enum NtfyAuth {
    #[default]
    None,
    Bearer(String),
    Basic {
        username: String,
        password: String,
    },
}

impl fmt::Debug for NtfyAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => f.write_str("None"),
            Self::Bearer(_) => f.write_str("Bearer([REDACTED])"),
            Self::Basic { username, .. } => f
                .debug_struct("Basic")
                .field("username", username)
                .field("password", &"[REDACTED]")
                .finish(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NtfyPublishRequest {
    pub topic: String,
    pub message: String,
    pub title: Option<String>,
    pub priority: Option<u8>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct NtfyPublishResponse {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub topic: Option<String>,
}

#[derive(Serialize)]
struct PublishJsonPayload<'a> {
    topic: &'a str,
    message: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    priority: Option<u8>,
    #[serde(skip_serializing_if = "is_empty_slice")]
    tags: &'a [String],
}

fn is_empty_slice(slice: &[String]) -> bool {
    slice.is_empty()
}

pub fn is_valid_ntfy_topic(topic: &str) -> bool {
    !topic.is_empty()
        && !topic
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '/' | '?' | '#'))
}

pub fn normalize_ntfy_tags(tags: impl IntoIterator<Item = String>) -> Vec<String> {
    tags.into_iter()
        .map(|tag| tag.trim().to_owned())
        .filter(|tag| !tag.is_empty())
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NtfyAuthConfigError {
    Conflict,
    MissingUsername,
    MissingPassword,
}

pub fn resolve_ntfy_auth(
    token: &str,
    username: &str,
    password: &str,
) -> Result<NtfyAuth, NtfyAuthConfigError> {
    let trimmed_token = token.trim();
    let trimmed_username = username.trim();
    let has_token = !trimmed_token.is_empty();
    let has_username = !trimmed_username.is_empty();
    let has_password = !password.is_empty();

    if has_token && (has_username || has_password) {
        Err(NtfyAuthConfigError::Conflict)
    } else if has_username && !has_password {
        Err(NtfyAuthConfigError::MissingPassword)
    } else if !has_username && has_password {
        Err(NtfyAuthConfigError::MissingUsername)
    } else if has_token {
        Ok(NtfyAuth::Bearer(trimmed_token.to_owned()))
    } else if has_username && has_password {
        Ok(NtfyAuth::Basic {
            username: trimmed_username.to_owned(),
            password: password.to_owned(),
        })
    } else {
        Ok(NtfyAuth::None)
    }
}

pub fn validate_ntfy_server_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("ntfy server_url must not be empty".to_owned());
    }
    let parsed = url::Url::parse(trimmed)
        .map_err(|err| format!("ntfy server_url is not a valid URL: {err}"))?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err("ntfy server_url must use http or https scheme".to_owned());
    }
    if parsed.cannot_be_a_base() || parsed.host_str().is_none_or(str::is_empty) {
        return Err("ntfy server_url must include a valid host".to_owned());
    }
    Ok(trimmed.trim_end_matches('/').to_owned())
}

pub fn build_auth_header_value(auth: &NtfyAuth) -> Option<String> {
    match auth {
        NtfyAuth::None => None,
        NtfyAuth::Bearer(token) => {
            let trimmed = token.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(format!("Bearer {trimmed}"))
            }
        }
        NtfyAuth::Basic { username, password } => {
            let trimmed_user = username.trim();
            if trimmed_user.is_empty() && password.is_empty() {
                None
            } else {
                let encoded = BASE64_STANDARD.encode(format!("{trimmed_user}:{password}"));
                Some(format!("Basic {encoded}"))
            }
        }
    }
}

fn ntfy_secret_values(auth: &NtfyAuth) -> Vec<String> {
    let mut secrets = Vec::new();
    match auth {
        NtfyAuth::None => {}
        NtfyAuth::Bearer(token) => {
            let trimmed = token.trim();
            if !trimmed.is_empty() {
                secrets.push(format!("Bearer {trimmed}"));
                secrets.push(trimmed.to_owned());
            }
        }
        NtfyAuth::Basic { username, password } => {
            let encoded = BASE64_STANDARD.encode(format!("{}:{}", username.trim(), password));
            secrets.push(format!("Basic {encoded}"));
            secrets.push(encoded);
            if !password.is_empty() {
                secrets.push(password.clone());
            }
        }
    }
    secrets
}

pub fn redact_ntfy_secrets(message: &str, auth: &NtfyAuth) -> String {
    let owned = ntfy_secret_values(auth);
    let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
    sanitize_error_message(message, &refs)
}

#[derive(Clone)]
pub struct Client {
    server_url: String,
    auth: NtfyAuth,
    http: reqwest::Client,
}

impl Client {
    pub fn new(server_url: &str, auth: NtfyAuth) -> RequestResult<Self> {
        Self::with_client(server_url, auth, probe_http_client().clone())
    }

    #[cfg(test)]
    pub fn with_timeout(
        server_url: &str,
        auth: NtfyAuth,
        timeout: std::time::Duration,
    ) -> RequestResult<Self> {
        let http = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|err| RequestError::Other(format!("failed to create ntfy client: {err}")))?;
        Self::with_client(server_url, auth, http)
    }

    fn with_client(server_url: &str, auth: NtfyAuth, http: reqwest::Client) -> RequestResult<Self> {
        let normalized_url = validate_ntfy_server_url(server_url)
            .map_err(|msg| RequestError::BadRequest(redact_ntfy_secrets(&msg, &auth)))?;
        Ok(Self {
            server_url: normalized_url,
            auth,
            http,
        })
    }

    pub async fn publish(&self, req: &NtfyPublishRequest) -> RequestResult<NtfyPublishResponse> {
        let topic = req.topic.trim();
        if !is_valid_ntfy_topic(topic) {
            return Err(RequestError::BadRequest(
                "ntfy topic is invalid or empty".to_owned(),
            ));
        }

        let owned_secrets = ntfy_secret_values(&self.auth);
        let secret_refs: Vec<&str> = owned_secrets.iter().map(String::as_str).collect();

        let payload = PublishJsonPayload {
            topic,
            message: &req.message,
            title: req.title.as_deref(),
            priority: req.priority,
            tags: &req.tags,
        };
        let body = serde_json::to_vec(&payload).map_err(|err| {
            RequestError::Other(sanitize_error_message(
                &format!("serialize ntfy payload failed: {err}"),
                &secret_refs,
            ))
        })?;

        let mut builder = self
            .http
            .post(&self.server_url)
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json")
            .body(body);

        if let Some(auth_value) = build_auth_header_value(&self.auth) {
            let mut header_val = HeaderValue::from_str(&auth_value).map_err(|err| {
                RequestError::BadRequest(sanitize_error_message(
                    &format!("invalid ntfy authorization header: {err}"),
                    &secret_refs,
                ))
            })?;
            header_val.set_sensitive(true);
            builder = builder.header(AUTHORIZATION, header_val);
        }

        let response = builder
            .send()
            .await
            .map_err(|err| map_probe_reqwest_error(err, &secret_refs))?;

        let status = response.status();
        let final_url = response.url().to_string();
        let text = response
            .text()
            .await
            .map_err(|err| map_probe_reqwest_error(err, &secret_refs))?;

        if status.is_success() {
            return Ok(serde_json::from_str::<NtfyPublishResponse>(&text).unwrap_or_default());
        }

        Err(map_probe_status_error(
            status,
            &final_url,
            &text,
            &secret_refs,
        ))
    }
}

pub async fn probe_publish(
    server_url: &str,
    auth: &NtfyAuth,
    req: &NtfyPublishRequest,
) -> RequestResult<NtfyPublishResponse> {
    Client::new(server_url, auth.clone())?.publish(req).await
}

#[cfg(test)]
#[path = "ntfy_tests.rs"]
mod tests;
