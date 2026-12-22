use reqwest::StatusCode;
use serde::{Deserialize, de::DeserializeOwned};

use super::{
    MAX_PROBE_ERROR_PAYLOAD_CHARS, RequestError, RequestResult, map_probe_reqwest_error,
    map_probe_status_error, probe_http_client, sanitize_error_message, truncate_error_payload,
};

const DEFAULT_TELEGRAM_API_URL: &str = "https://api.telegram.org";

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct BotInfo {
    pub id: u64,
    #[serde(default)]
    pub username: Option<String>,
    pub first_name: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct ChatInfo {
    pub id: i64,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TelegramResponse<T> {
    ok: bool,
    result: Option<T>,
    error_code: Option<u16>,
    description: Option<String>,
}

pub async fn probe_get_me(bot_token: &str, api_url: Option<&str>) -> RequestResult<BotInfo> {
    telegram_get(bot_token, api_url, "getMe", &[], true).await
}

pub async fn probe_get_chat(
    bot_token: &str,
    api_url: Option<&str>,
    chat_id: i64,
) -> RequestResult<ChatInfo> {
    if chat_id == 0 {
        return Err(RequestError::BadRequest(
            "telegram chat_id must be non-zero".to_owned(),
        ));
    }
    let chat_id_str = chat_id.to_string();
    telegram_get(
        bot_token,
        api_url,
        "getChat",
        &[("chat_id", chat_id_str)],
        false,
    )
    .await
}

async fn telegram_get<T: DeserializeOwned>(
    bot_token: &str,
    api_url: Option<&str>,
    endpoint: &str,
    query: &[(&str, String)],
    treat_forbidden_as_unauthorized: bool,
) -> RequestResult<T> {
    let token = bot_token.trim();
    if token.is_empty() {
        return Err(RequestError::BadRequest(
            "telegram bot_token is not configured".to_owned(),
        ));
    }

    let base_raw = api_url
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_TELEGRAM_API_URL);
    let secrets = [token];

    let mut url = reqwest::Url::parse(base_raw).map_err(|err| {
        RequestError::BadRequest(sanitize_error_message(
            &format!("invalid telegram api_url: {err}"),
            &secrets,
        ))
    })?;
    if (url.scheme() != "http" && url.scheme() != "https") || url.cannot_be_a_base() {
        return Err(RequestError::BadRequest(sanitize_error_message(
            &format!("invalid telegram api_url '{base_raw}'"),
            &secrets,
        )));
    }
    url.path_segments_mut()
        .map_err(|()| RequestError::BadRequest("invalid telegram api_url".to_owned()))?
        .pop_if_empty()
        .push(&format!("bot{token}"))
        .push(endpoint);
    if !query.is_empty() {
        url.query_pairs_mut().extend_pairs(query);
    }

    let response = probe_http_client()
        .get(url)
        .header("accept", "application/json")
        .send()
        .await
        .map_err(|err| map_probe_reqwest_error(err, &secrets))?;

    let status = response.status();
    let final_url = response.url().to_string();
    let payload = response
        .text()
        .await
        .map_err(|err| map_probe_reqwest_error(err, &secrets))?;

    if status == StatusCode::UNAUTHORIZED
        || (treat_forbidden_as_unauthorized && status == StatusCode::FORBIDDEN)
    {
        return Err(RequestError::Unauthorized);
    }

    match serde_json::from_str::<TelegramResponse<T>>(&payload) {
        Ok(parsed) => {
            if parsed.ok {
                return parsed.result.ok_or_else(|| {
                    RequestError::Other(format!("telegram {endpoint} succeeded without result"))
                });
            }
            let code = parsed.error_code.unwrap_or_else(|| status.as_u16());
            let desc = parsed.description.as_deref().unwrap_or("");
            if code == 401
                || (treat_forbidden_as_unauthorized && code == 403)
                || (code == 404 && matches!(desc, "Not Found" | "Unauthorized"))
            {
                return Err(RequestError::Unauthorized);
            }
            if code == 429 {
                return Err(RequestError::TooManyRequests);
            }
            let raw_msg = if desc.trim().is_empty() {
                format!("telegram {endpoint} failed ({code})")
            } else {
                format!("telegram {endpoint} failed ({code}): {desc}")
            };
            let msg = truncate_error_payload(
                &sanitize_error_message(&raw_msg, &secrets),
                MAX_PROBE_ERROR_PAYLOAD_CHARS,
            );
            if !treat_forbidden_as_unauthorized && matches!(code, 400 | 403) {
                Err(RequestError::BadRequest(msg))
            } else if code >= 500 || status.is_server_error() {
                Err(RequestError::ServerError(msg))
            } else {
                Err(RequestError::Other(msg))
            }
        }
        Err(err) => {
            if !treat_forbidden_as_unauthorized && status == StatusCode::FORBIDDEN {
                let sanitized = sanitize_error_message(
                    &format!("telegram {endpoint} forbidden (403)"),
                    &secrets,
                );
                Err(RequestError::BadRequest(sanitized))
            } else if !status.is_success() {
                Err(map_probe_status_error(
                    status, &final_url, &payload, &secrets,
                ))
            } else {
                let sanitized = sanitize_error_message(
                    &format!("decode telegram {endpoint} response failed: {err}"),
                    &secrets,
                );
                Err(RequestError::Other(truncate_error_payload(
                    &sanitized,
                    MAX_PROBE_ERROR_PAYLOAD_CHARS,
                )))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path, query_param},
    };

    #[tokio::test]
    async fn probe_get_me_returns_bot_info_with_and_without_trailing_slash() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/bot123456:secret_token/getMe"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "ok": true,
                "result": {
                    "id": 123456,
                    "is_bot": true,
                    "first_name": "BigBrother Bot",
                    "username": "bigbrother_bot"
                }
            })))
            .expect(2)
            .mount(&server)
            .await;

        let base = server.uri();
        let with_slash = format!("{base}/");
        for api_url in [base.as_str(), with_slash.as_str()] {
            let info = probe_get_me("123456:secret_token", Some(api_url))
                .await
                .unwrap();
            assert_eq!(info.id, 123456);
            assert_eq!(info.username.as_deref(), Some("bigbrother_bot"));
            assert_eq!(info.first_name, "BigBrother Bot");
        }
        server.verify().await;
    }

    #[tokio::test]
    async fn probe_get_me_maps_401_and_404_invalid_token_to_unauthorized() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/botbad-tok-1/getMe"))
            .respond_with(ResponseTemplate::new(401).set_body_json(serde_json::json!({
                "ok": false,
                "error_code": 401,
                "description": "Unauthorized"
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/botbad-tok-2/getMe"))
            .respond_with(ResponseTemplate::new(404).set_body_json(serde_json::json!({
                "ok": false,
                "error_code": 404,
                "description": "Not Found"
            })))
            .mount(&server)
            .await;

        let err_401 = probe_get_me("bad-tok-1", Some(&server.uri()))
            .await
            .unwrap_err();
        assert!(matches!(err_401, RequestError::Unauthorized));

        let err_404 = probe_get_me("bad-tok-2", Some(&server.uri()))
            .await
            .unwrap_err();
        assert!(matches!(err_404, RequestError::Unauthorized));
    }

    #[tokio::test]
    async fn probe_get_me_redacts_echoed_token_in_500_errors() {
        let server = MockServer::start().await;
        let secret = "999888:ABC_TOKEN_SECRET";
        Mock::given(method("GET"))
            .and(path(format!("/bot{secret}/getMe")))
            .respond_with(ResponseTemplate::new(500).set_body_string(format!(
                "upstream failed at /bot{secret}/getMe with token {secret}"
            )))
            .mount(&server)
            .await;

        let err = probe_get_me(secret, Some(&server.uri())).await.unwrap_err();
        let msg = err.to_string();
        assert!(matches!(err, RequestError::ServerError(_)));
        assert!(!msg.contains(secret), "token leaked in error: {msg}");
        assert!(msg.contains("[REDACTED]"));
    }

    #[tokio::test]
    async fn probe_get_chat_returns_chat_info_and_maps_inaccessible_chat_errors() {
        let server = MockServer::start().await;
        let secret = "123456:chat_probe_tok";

        Mock::given(method("GET"))
            .and(path(format!("/bot{secret}/getChat")))
            .and(query_param("chat_id", "-100123456"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "ok": true,
                "result": {
                    "id": -100123456,
                    "type": "supergroup",
                    "title": "Media Alerts"
                }
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(format!("/bot{secret}/getChat")))
            .and(query_param("chat_id", "-100999"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "ok": false,
                "error_code": 400,
                "description": "Bad Request: chat not found"
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(format!("/bot{secret}/getChat")))
            .and(query_param("chat_id", "-100888"))
            .respond_with(ResponseTemplate::new(403).set_body_json(serde_json::json!({
                "ok": false,
                "error_code": 403,
                "description": "Forbidden: bot is not a member of the supergroup chat"
            })))
            .expect(1)
            .mount(&server)
            .await;

        let chat = probe_get_chat(secret, Some(&server.uri()), -100123456)
            .await
            .unwrap();
        assert_eq!(chat.id, -100123456);
        assert_eq!(chat.kind, "supergroup");
        assert_eq!(chat.title.as_deref(), Some("Media Alerts"));

        let err_400 = probe_get_chat(secret, Some(&server.uri()), -100999)
            .await
            .unwrap_err();
        assert!(matches!(err_400, RequestError::BadRequest(ref m) if m.contains("chat not found")));

        let err_403 = probe_get_chat(secret, Some(&server.uri()), -100888)
            .await
            .unwrap_err();
        assert!(
            matches!(err_403, RequestError::BadRequest(ref m) if m.contains("not a member")),
            "expected BadRequest for inaccessible chat, got {err_403:?}"
        );

        server.verify().await;
    }
}
