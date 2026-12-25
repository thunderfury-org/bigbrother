use std::{path::Path, sync::LazyLock};

use reqwest::{IntoUrl, StatusCode};
use reqwest_middleware::{ClientBuilder, ClientWithMiddleware};
use reqwest_retry::{RetryTransientMiddleware, policies::ExponentialBackoff};
use serde::{Serialize, de::DeserializeOwned};

use super::{RequestError, RequestResult};

pub const UA_VALUE: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36";
pub const AUTH_KEY: &str = "Authorization";

static HTTP_CLIENT: LazyLock<ClientWithMiddleware> = LazyLock::new(|| {
    super::install_rustls_ring_provider();
    let req_client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .expect("failed to create http client");

    let retry_policy = ExponentialBackoff::builder().build_with_max_retries(3);
    ClientBuilder::new(req_client)
        // Retry failed requests.
        .with(RetryTransientMiddleware::new_with_policy(retry_policy))
        .build()
});

pub async fn download_file(url: &str, path: &str) -> RequestResult<()> {
    let response = HTTP_CLIENT.get(url).send().await?;
    let status = response.status();
    let url = response.url().to_string();
    let payload = response.bytes().await?;

    if status.is_success() {
        // write payload to file
        tokio::fs::create_dir_all(Path::new(path).parent().unwrap())
            .await
            .map_err(|e| RequestError::Other(format!("create dir failed, {}", e)))?;
        tokio::fs::write(path, payload)
            .await
            .map_err(|e| RequestError::Other(format!("write file failed, {}", e)))?;
        return Ok(());
    }

    match status {
        StatusCode::NOT_FOUND => Err(RequestError::NotFound(url)),
        s if s.is_client_error() => Err(RequestError::BadRequest(format!(
            "http request to {url} failed, status: {status}, payload: {payload:?}",
        ))),
        _ => Err(RequestError::ServerError(format!(
            "http request to {url} failed, status: {status}, payload: {payload:?}",
        ))),
    }
}

pub async fn get<U: IntoUrl, T: DeserializeOwned>(
    url: U,
    query: Option<Vec<(&str, &str)>>,
    headers: Option<Vec<(&str, &str)>>,
) -> RequestResult<T> {
    let response = get_response(url, query, headers).await?;
    process_response(response).await
}

pub async fn get_response<U: IntoUrl>(
    url: U,
    query: Option<Vec<(&str, &str)>>,
    headers: Option<Vec<(&str, &str)>>,
) -> RequestResult<reqwest::Response> {
    let mut request = HTTP_CLIENT.get(url);
    if let Some(q) = query {
        request = request.query(&q);
    }
    for (k, v) in default_headers() {
        request = request.header(k, v);
    }
    if let Some(h) = headers {
        for (k, v) in h {
            request = request.header(k, v);
        }
    }

    request
        .send()
        .await
        .map_err(|e| RequestError::Other(format!("http get failed, {}", e)))
}

pub async fn post<U: IntoUrl, P: Serialize, T: DeserializeOwned>(
    url: U,
    query: Option<Vec<(&str, &str)>>,
    headers: Option<Vec<(&str, &str)>>,
    payload: Option<&P>,
) -> RequestResult<T> {
    let response = post_response(url, query, headers, payload).await?;
    process_response(response).await
}

pub async fn post_response<U: IntoUrl, P: Serialize>(
    url: U,
    query: Option<Vec<(&str, &str)>>,
    headers: Option<Vec<(&str, &str)>>,
    payload: Option<&P>,
) -> RequestResult<reqwest::Response> {
    let mut request = HTTP_CLIENT.post(url);
    if let Some(q) = query {
        request = request.query(&q);
    }
    for (k, v) in default_headers() {
        request = request.header(k, v);
    }
    if let Some(h) = headers {
        for (k, v) in h {
            request = request.header(k, v);
        }
    }
    if let Some(p) = payload {
        match serde_json::to_vec(p) {
            Ok(body) => {
                request = request.header("content-type", "application/json");
                request = request.body(body);
            }
            Err(err) => {
                return Err(RequestError::Other(format!(
                    "serialize http payload failed, {}",
                    err
                )));
            }
        }
    }

    request
        .send()
        .await
        .map_err(|e| RequestError::Other(format!("http post failed, {}", e)))
}

pub async fn get_text<U: IntoUrl>(
    url: U,
    headers: Option<Vec<(&str, &str)>>,
) -> RequestResult<String> {
    let mut request = HTTP_CLIENT.get(url);
    request = request.header("user-agent", UA_VALUE);
    request = request.header("accept", "text/html,application/xhtml+xml;q=0.9,*/*;q=0.8");
    if let Some(h) = headers {
        for (k, v) in h {
            request = request.header(k, v);
        }
    }
    let response = request
        .send()
        .await
        .map_err(|e| RequestError::Other(format!("http get failed, {}", e)))?;
    read_success_text(response).await
}

pub async fn post_form<U: IntoUrl>(
    url: U,
    form: &[(&str, &str)],
    headers: Option<Vec<(&str, &str)>>,
) -> RequestResult<String> {
    let mut request = HTTP_CLIENT.post(url).form(form);
    request = request.header("user-agent", UA_VALUE);
    request = request.header("accept", "*/*");
    if let Some(h) = headers {
        for (k, v) in h {
            request = request.header(k, v);
        }
    }
    let response = request
        .send()
        .await
        .map_err(|e| RequestError::Other(format!("http post failed, {}", e)))?;
    read_success_text(response).await
}

async fn read_success_text(response: reqwest::Response) -> RequestResult<String> {
    let status = response.status();
    let url = response.url().to_string();
    let payload = response.text().await?;
    if status.is_success() {
        Ok(payload)
    } else {
        Err(status_to_error(status, &url, &payload))
    }
}

async fn process_response<T: DeserializeOwned>(response: reqwest::Response) -> RequestResult<T> {
    let status = response.status();
    let url = response.url().to_string();
    let payload = response.text().await?;

    if status.is_success() {
        return match serde_json::from_str::<T>(&payload) {
            Ok(data) => Ok(data),
            Err(e) => Err(RequestError::Other(format!(
                "http request to {url} failed, decode payload failed, {e}, payload: {payload}",
            ))),
        };
    }

    Err(status_to_error(status, &url, &payload))
}

pub(super) fn status_to_error(status: StatusCode, url: &str, payload: &str) -> RequestError {
    match status {
        StatusCode::UNAUTHORIZED => RequestError::Unauthorized,
        StatusCode::NOT_FOUND => {
            RequestError::NotFound(format!("resource not found, url: {}", url))
        }
        StatusCode::TOO_MANY_REQUESTS => RequestError::TooManyRequests,
        s if s.is_client_error() => RequestError::BadRequest(format!(
            "http request to {url} failed, status: {status}, payload: {payload}",
        )),
        _ => RequestError::ServerError(format!(
            "http request to {url} failed, status: {status}, payload: {payload}",
        )),
    }
}

fn default_headers() -> Vec<(&'static str, &'static str)> {
    vec![
        ("user-agent", UA_VALUE),
        ("accept", "application/json;charset=UTF-8"),
        ("accept-encoding", "gzip, deflate, br"),
    ]
}

#[cfg(test)]
#[path = "http_tests.rs"]
mod tests;
