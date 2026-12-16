use std::collections::BTreeMap;

use reqwest::{Response, StatusCode};
use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::Value;

use crate::infrastructure::client::{
    RequestError, RequestResult, http::status_to_error, sanitize_error_message,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pan115UserInfo {
    pub user_id: String,
    pub user_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pan115File {
    pub file_id: String,
    pub parent_id: String,
    pub file_name: String,
    pub is_dir: bool,
    pub size: u64,
    pub sha1: String,
    pub pick_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pan115FileInfo {
    pub file_id: String,
    pub file_name: String,
    pub is_dir: bool,
    pub size: u64,
    pub sha1: String,
    pub pick_code: String,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(super) enum StateFlag {
    Bool(bool),
    Int(i64),
}

impl Default for StateFlag {
    fn default() -> Self {
        Self::Bool(false)
    }
}

impl StateFlag {
    pub(super) fn as_bool(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            Self::Int(n) => *n != 0,
        }
    }
}

pub(super) fn value_is_truthy(value: &Value) -> bool {
    match value {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64().unwrap_or(0) != 0,
        _ => false,
    }
}

pub(super) fn value_as_i64(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn de_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(match value {
        Value::String(s) => s,
        Value::Number(n) => n.to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    })
}

fn de_opt_string<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(match value {
        Value::Null => None,
        Value::String(s) => Some(s),
        Value::Number(n) => Some(n.to_string()),
        other => Some(other.to_string()),
    })
}

fn de_u64<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(match value {
        Value::Number(n) => n.as_u64().unwrap_or(0),
        Value::String(s) => s.trim().parse::<u64>().unwrap_or(0),
        _ => 0,
    })
}

fn de_i64<'de, D>(deserializer: D) -> Result<i64, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(value_as_i64(&value).unwrap_or(0))
}

#[derive(Debug, Deserialize)]
pub(super) struct RawEnvelope {
    #[serde(default)]
    pub state: StateFlag,
    #[serde(default, deserialize_with = "de_i64")]
    pub code: i64,
    #[serde(default, deserialize_with = "de_i64")]
    pub errno: i64,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub msg: String,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub data: Option<Value>,
}

impl RawEnvelope {
    pub(super) fn effective_code(&self) -> i64 {
        if self.code != 0 {
            self.code
        } else {
            self.errno
        }
    }

    pub(super) fn effective_message(&self) -> String {
        if !self.message.is_empty() {
            self.message.clone()
        } else if !self.error.is_empty() {
            self.error.clone()
        } else {
            self.msg.clone()
        }
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct TokenDataResp {
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: String,
    #[serde(default, deserialize_with = "de_i64")]
    pub expires_in: i64,
}

#[derive(Debug, Deserialize)]
pub(super) struct QrTokenData {
    #[serde(default, deserialize_with = "de_string")]
    pub uid: String,
    #[serde(default, deserialize_with = "de_i64")]
    pub time: i64,
    #[serde(default)]
    pub sign: String,
    #[serde(default)]
    pub qrcode: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct QrCookieLoginData {
    #[serde(default)]
    pub cookie: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct OpenUserInfoData {
    #[serde(default, deserialize_with = "de_string")]
    pub user_id: String,
    #[serde(default)]
    pub user_name: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct OpenFileItem {
    #[serde(default, deserialize_with = "de_string")]
    pub fid: String,
    #[serde(default, deserialize_with = "de_string")]
    pub pid: String,
    #[serde(default, deserialize_with = "de_string")]
    pub fc: String,
    #[serde(default, rename = "fn")]
    pub fn_name: String,
    #[serde(default, deserialize_with = "de_u64")]
    pub fs: u64,
    #[serde(default)]
    pub sha1: String,
    #[serde(default)]
    pub pc: String,
    #[serde(default, deserialize_with = "de_opt_string")]
    pub aid: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct OpenFolderInfoData {
    #[serde(default, deserialize_with = "de_string")]
    pub file_id: String,
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub pick_code: String,
    #[serde(default)]
    pub sha1: String,
    #[serde(default, deserialize_with = "de_string")]
    pub file_category: String,
    #[serde(default, deserialize_with = "de_u64")]
    pub size_byte: u64,
}

impl OpenFolderInfoData {
    pub(super) fn into_file_info(self) -> Pan115FileInfo {
        Pan115FileInfo {
            file_id: self.file_id,
            file_name: self.file_name,
            is_dir: self.file_category == "0",
            size: self.size_byte,
            sha1: self.sha1,
            pick_code: self.pick_code,
        }
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct MkdirData {
    #[serde(default, deserialize_with = "de_string")]
    pub file_id: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct DownUrlLink {
    #[serde(default)]
    pub url: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct DownUrlEntry {
    #[serde(default)]
    pub pick_code: String,
    pub url: DownUrlLink,
}

#[derive(Debug, Deserialize)]
pub(super) struct ShareReceiveResp {
    #[serde(default)]
    pub state: StateFlag,
    #[serde(default, deserialize_with = "de_i64")]
    pub errno: i64,
    #[serde(default)]
    pub error: String,
}

pub(super) fn is_refreshable_auth_code(code: i64) -> bool {
    matches!(code, 99 | 40140120 | 40140125 | 40140126)
}

pub(super) fn is_terminal_auth_code(code: i64) -> bool {
    matches!(code, 40140116 | 40140119 | 40140122 | 40140137)
}

pub(super) fn map_pan115_api_code(code: i64, message: &str) -> RequestError {
    match code {
        40140117 => RequestError::TooManyRequests,
        20004 => RequestError::AlreadyExists,
        430004 => RequestError::NotFound(message.to_owned()),
        c if is_terminal_auth_code(c) || is_refreshable_auth_code(c) => RequestError::Unauthorized,
        _ => RequestError::Other(format!(
            "pan115 api error, code: {code}, message: {message}"
        )),
    }
}

pub(super) fn map_reqwest_error(url: &str, err: reqwest::Error, secrets: &[&str]) -> RequestError {
    let is_timeout = err.is_timeout();
    let is_connect = err.is_connect();
    let sanitized_url = sanitize_error_message(url, secrets);
    let sanitized_msg = sanitize_error_message(&err.without_url().to_string(), secrets);
    if is_timeout {
        RequestError::Timeout(sanitized_msg)
    } else if is_connect {
        RequestError::ConnectError(sanitized_msg)
    } else {
        RequestError::Other(format!(
            "http request to {sanitized_url} error: {sanitized_msg}"
        ))
    }
}

pub(super) fn map_http_status_error(
    status: StatusCode,
    url: &str,
    payload: &str,
    secrets: &[&str],
) -> RequestError {
    let sanitized_url = sanitize_error_message(url, secrets);
    let sanitized_payload = sanitize_error_message(payload, secrets);
    status_to_error(status, &sanitized_url, &sanitized_payload)
}

pub(super) async fn decode_envelope<T: DeserializeOwned>(
    resp: Response,
    url: &str,
    secrets: &[&str],
) -> RequestResult<T> {
    decode_envelope_inner(resp, url, secrets, false).await
}

pub(super) async fn decode_envelope_allowing_empty<T: DeserializeOwned>(
    resp: Response,
    url: &str,
    secrets: &[&str],
) -> RequestResult<T> {
    decode_envelope_inner(resp, url, secrets, true).await
}

async fn decode_envelope_inner<T: DeserializeOwned>(
    resp: Response,
    url: &str,
    secrets: &[&str],
    allow_empty: bool,
) -> RequestResult<T> {
    let status = resp.status();
    let payload = resp
        .text()
        .await
        .map_err(|e| map_reqwest_error(url, e, secrets))?;
    if !status.is_success() {
        return Err(map_http_status_error(status, url, &payload, secrets));
    }
    let env: RawEnvelope = serde_json::from_str(&payload).map_err(|e| {
        RequestError::Other(sanitize_error_message(
            &format!("decode pan115 response failed: {e}, payload: {payload}"),
            secrets,
        ))
    })?;
    if !env.state.as_bool() {
        return Err(map_pan115_api_code(
            env.effective_code(),
            &sanitize_error_message(&env.effective_message(), secrets),
        ));
    }
    let data = match (env.data, allow_empty) {
        (None | Some(Value::Null), true) => Value::Object(Default::default()),
        (None, false) => {
            return Err(RequestError::Other(
                "pan115 response missing data".to_owned(),
            ));
        }
        (Some(v), _) => v,
    };
    serde_json::from_value(data).map_err(|e| {
        RequestError::Other(sanitize_error_message(
            &format!("decode pan115 data failed: {e}"),
            secrets,
        ))
    })
}
