use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use serde::{Deserialize, Deserializer};
use serde_json::Value;
use tokio::sync::Mutex;

use super::{RequestError, RequestResult, http};

const API_URL: &str = "https://115cdn.com/webapi/share/snap";
const DEFAULT_REQUEST_INTERVAL: Duration = Duration::from_millis(1500);

// Custom deserializer to handle both string and number types
fn string_or_number<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    use serde::de::Error;
    use serde_json::Value;

    let value = Value::deserialize(deserializer)?;
    match value {
        Value::String(s) => Ok(Some(s)),
        Value::Number(n) => Ok(Some(n.to_string())),
        Value::Null => Ok(None),
        _ => Err(Error::custom("expected string or number")),
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct FileEntry {
    /// File ID (present for files)
    #[serde(default, rename = "fid", deserialize_with = "string_or_number")]
    pub fid: Option<String>,

    /// Folder ID (present for folders)
    #[serde(default, rename = "cid", deserialize_with = "string_or_number")]
    pub cid: Option<String>,

    /// Name
    #[serde(rename = "n")]
    pub name: String,

    /// Size
    #[serde(rename = "s")]
    pub size: u64,

    /// SHA1 hash (for files)
    #[serde(default, rename = "sha")]
    pub sha: Option<String>,
}

impl FileEntry {
    pub fn is_file(&self) -> bool {
        self.fid.is_some()
    }
}

#[derive(Debug, Deserialize)]
struct ListResponse {
    #[serde(rename = "state")]
    state: bool,
    #[serde(rename = "error")]
    error: String,
    #[serde(rename = "errno")]
    errno: i32,

    #[serde(rename = "data")]
    data: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct ListResponseData {
    #[serde(rename = "count")]
    pub count: i32,

    #[serde(rename = "list")]
    pub list: Vec<FileEntry>,
}

#[derive(Debug, Clone)]
pub struct Client {
    api_url: Arc<str>,
    limiter: Arc<RequestLimiter>,
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

impl Client {
    pub fn new() -> Self {
        Self::with_request_interval(DEFAULT_REQUEST_INTERVAL)
    }

    pub fn with_request_interval(min_interval: Duration) -> Self {
        Self {
            api_url: Arc::from(API_URL),
            limiter: Arc::new(RequestLimiter::new(min_interval)),
        }
    }

    /// List files and folders in a shared directory
    ///
    /// # Arguments
    ///
    /// * `share_code` - The share code
    /// * `receive_code` - The receive code
    /// * `cid` - The container/folder ID (0 for root)
    pub async fn list_share_files(
        &self,
        share_code: &str,
        receive_code: &str,
        cid: &str,
    ) -> RequestResult<Vec<FileEntry>> {
        let mut files = Vec::new();

        let limit = 1000;
        let mut offset = 0;

        loop {
            self.limiter.acquire().await;
            let response = http::get_response(
                self.api_url.as_ref(),
                Some(vec![
                    ("share_code", share_code),
                    ("offset", offset.to_string().as_str()),
                    ("limit", limit.to_string().as_str()),
                    ("asc", "0"),
                    ("cid", cid),
                    ("receive_code", receive_code),
                    ("format", "json"),
                ]),
                None,
            )
            .await?;
            let response: ListResponse = decode_list_response(response).await?;

            if !response.state {
                return Err(map_list_error(response.errno, &response.error));
            }

            let data = response
                .data
                .ok_or_else(|| RequestError::Other("no data in response".to_string()))
                .and_then(decode_list_response_data)?;

            files.extend(data.list);

            // Check if there are more items
            if data.count < limit {
                break;
            }

            offset += limit;
        }

        Ok(files)
    }

    pub fn set_request_interval(&self, min_interval: Duration) {
        self.limiter.set_min_interval(min_interval);
    }

    #[cfg(test)]
    fn new_for_test(api_url: impl Into<String>) -> Self {
        Self::new_for_test_with_interval(api_url, DEFAULT_REQUEST_INTERVAL)
    }

    pub fn new_for_test_with_interval(api_url: impl Into<String>, min_interval: Duration) -> Self {
        Self {
            api_url: Arc::from(api_url.into()),
            limiter: Arc::new(RequestLimiter::new(min_interval)),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn min_request_interval(&self) -> Duration {
        self.limiter.min_interval()
    }
}

#[derive(Debug)]
struct RequestLimiter {
    min_interval_ms: AtomicU64,
    state: Mutex<Option<tokio::time::Instant>>,
}

impl RequestLimiter {
    fn new(min_interval: Duration) -> Self {
        Self {
            min_interval_ms: AtomicU64::new(duration_to_millis_clamped(min_interval)),
            state: Mutex::new(None),
        }
    }

    fn set_min_interval(&self, min_interval: Duration) {
        self.min_interval_ms
            .store(duration_to_millis_clamped(min_interval), Ordering::SeqCst);
    }

    async fn acquire(&self) {
        let mut last_request_at = self.state.lock().await;
        let min_interval = Duration::from_millis(self.min_interval_ms.load(Ordering::SeqCst));
        if let Some(previous) = *last_request_at {
            let next_allowed_at = previous + min_interval;
            let now = tokio::time::Instant::now();
            if now < next_allowed_at {
                tokio::time::sleep_until(next_allowed_at).await;
            }
        }
        *last_request_at = Some(tokio::time::Instant::now());
    }

    #[cfg(any(test, feature = "test-support"))]
    fn min_interval(&self) -> Duration {
        Duration::from_millis(self.min_interval_ms.load(Ordering::SeqCst))
    }
}

fn duration_to_millis_clamped(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

async fn decode_list_response(response: reqwest::Response) -> RequestResult<ListResponse> {
    let status = response.status();
    let url = response.url().to_string();
    let payload = response.text().await?;

    if status.is_success() {
        return serde_json::from_str::<ListResponse>(&payload).map_err(|err| {
            RequestError::Other(format!(
                "http request to {url} failed, decode payload failed, {err}, payload: {payload}",
            ))
        });
    }

    if status == reqwest::StatusCode::METHOD_NOT_ALLOWED && looks_like_pan115_risk_control(&payload)
    {
        return Err(RequestError::TooManyRequests);
    }

    match status {
        reqwest::StatusCode::UNAUTHORIZED => Err(RequestError::Unauthorized),
        reqwest::StatusCode::NOT_FOUND => Err(RequestError::NotFound(format!(
            "resource not found, url: {url}"
        ))),
        reqwest::StatusCode::TOO_MANY_REQUESTS => Err(RequestError::TooManyRequests),
        s if s.is_client_error() => Err(RequestError::BadRequest(format!(
            "http request to {url} failed, status: {status}, payload: {payload}",
        ))),
        _ => Err(RequestError::ServerError(format!(
            "http request to {url} failed, status: {status}, payload: {payload}",
        ))),
    }
}

fn looks_like_pan115_risk_control(payload: &str) -> bool {
    payload.contains("访问被阻断")
        || payload.contains("block_message")
        || payload.contains("potential threats to the server's security")
}

fn decode_list_response_data(data: Value) -> RequestResult<ListResponseData> {
    serde_json::from_value(data)
        .map_err(|err| RequestError::Other(format!("decode share list data failed, {err}")))
}

fn map_list_error(errno: i32, error: &str) -> RequestError {
    match errno {
        4100010 => RequestError::ShareCancelled(format!(
            "pan115 share cancelled, errno: {errno}, error: {error}"
        )),
        4100012 => RequestError::BadRequest(format!(
            "pan115 share requires receive code, errno: {errno}, error: {error}"
        )),
        _ => RequestError::Other(format!(
            "list share files failed, errno: {errno}, error: {error}"
        )),
    }
}

#[cfg(test)]
#[path = "pan115_tests.rs"]
mod tests;
