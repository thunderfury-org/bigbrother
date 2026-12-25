use serde::{Deserialize, Serialize};

use super::{
    MAX_PROBE_ERROR_PAYLOAD_CHARS, RequestError, RequestResult, map_probe_reqwest_error,
    map_probe_status_error, probe_http_client, sanitize_error_message, truncate_error_payload,
};

const CHAT_COMPLETIONS_PATH: &str = "/chat/completions";

#[derive(Debug, Clone, Serialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Serialize)]
struct ChatCompletionRequest {
    model: String,
    messages: Vec<ChatMessage>,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    message: ChatResponseMessage,
}

#[derive(Debug, Deserialize)]
struct ChatResponseMessage {
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ModelItem {
    id: String,
}

#[derive(Debug, Clone)]
pub struct Client {
    api_key: String,
    base_url: String,
    model: String,
}

impl Client {
    pub fn new(api_key: &str, base_url: &str, model: &str) -> Self {
        Self {
            api_key: api_key.to_owned(),
            base_url: base_url.trim().trim_end_matches('/').to_owned(),
            model: model.to_owned(),
        }
    }

    pub fn redact_sensitive(&self, text: &str) -> String {
        sanitize_error_message(text, &[self.api_key.as_str()])
    }

    pub async fn probe_models(&self) -> RequestResult<Vec<String>> {
        let api_key = self.api_key.trim();
        let base_url = self.base_url.trim();
        let model = self.model.trim();
        if api_key.is_empty() || base_url.is_empty() || model.is_empty() {
            return Err(RequestError::BadRequest(
                "openai configuration is incomplete".to_owned(),
            ));
        }

        let url = format!("{base_url}/models");
        let secrets = [api_key];
        let response = probe_http_client()
            .get(&url)
            .bearer_auth(api_key)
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

        if status.is_success() {
            let value: serde_json::Value = serde_json::from_str(&payload).map_err(|err| {
                RequestError::Other(sanitize_error_message(
                    &format!("decode openai models response failed: {err}"),
                    &secrets,
                ))
            })?;
            if let Some(error_val) = value.get("error").filter(|v| !v.is_null()) {
                let err_text = error_val
                    .get("message")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned)
                    .unwrap_or_else(|| error_val.to_string());
                let code_text = error_val.get("code").and_then(|v| v.as_str()).unwrap_or("");
                let lower_err = err_text.to_ascii_lowercase();
                let lower_code = code_text.to_ascii_lowercase();
                if lower_code == "invalid_api_key"
                    || lower_err.contains("invalid_api_key")
                    || lower_err.contains("invalid api key")
                    || lower_err.contains("incorrect api key")
                    || lower_err.contains("unauthorized")
                    || lower_err.contains("401")
                {
                    return Err(RequestError::Unauthorized);
                }
                let sanitized = sanitize_error_message(&err_text, &secrets);
                return Err(RequestError::Other(truncate_error_payload(
                    &sanitized,
                    MAX_PROBE_ERROR_PAYLOAD_CHARS,
                )));
            }
            let Some(data) = value.get("data").and_then(|v| v.as_array()) else {
                return Err(RequestError::Other(
                    "unexpected openai models response: missing data array".to_owned(),
                ));
            };
            let models = data
                .iter()
                .map(|item| serde_json::from_value::<ModelItem>(item.clone()).map(|m| m.id))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|err| {
                    RequestError::Other(sanitize_error_message(
                        &format!("decode openai models item failed: {err}"),
                        &secrets,
                    ))
                })?;
            return Ok(models);
        }

        Err(map_probe_status_error(
            status, &final_url, &payload, &secrets,
        ))
    }

    #[cfg(test)]
    fn with_host(api_key: &str, host: &str, model: &str) -> Self {
        Self {
            api_key: api_key.to_owned(),
            base_url: host.trim_end_matches('/').to_owned(),
            model: model.to_owned(),
        }
    }

    pub async fn chat_completion(
        &self,
        messages: Vec<ChatMessage>,
    ) -> RequestResult<Option<String>> {
        let url = format!("{}{}", self.base_url, CHAT_COMPLETIONS_PATH);
        let auth = format!("Bearer {}", self.api_key);
        let headers = [("Authorization", auth.as_str())];

        let payload = ChatCompletionRequest {
            model: self.model.clone(),
            messages,
        };

        let response: ChatCompletionResponse =
            super::http::post(url, None, Some(headers.to_vec()), Some(&payload)).await?;

        Ok(response
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.message.content))
    }
}

#[cfg(test)]
mod tests {
    use super::super::RequestError;
    use super::*;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{header, method, path},
    };

    fn client(server: &MockServer) -> Client {
        Client::with_host("test-key", server.uri().as_str(), "gpt-4.1-mini")
    }

    #[tokio::test]
    async fn chat_completion_sends_auth_and_model_returns_content() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .and(header("Authorization", "Bearer test-key"))
            .and(header("content-type", "application/json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "choices": [{
                    "message": {
                        "role": "assistant",
                        "content": "{\"title\": \"民调局异闻录\", \"year\": \"2024\", \"language\": \"zh\"}"
                    }
                }]
            })))
            .mount(&server)
            .await;

        let result = client(&server)
            .chat_completion(vec![ChatMessage {
                role: "user".to_string(),
                content: "民调局异闻录第三季".to_string(),
            }])
            .await
            .unwrap();

        assert_eq!(
            result.unwrap(),
            "{\"title\": \"民调局异闻录\", \"year\": \"2024\", \"language\": \"zh\"}"
        );
    }

    #[tokio::test]
    async fn chat_completion_returns_none_when_content_is_null() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "choices": [{
                    "message": {
                        "role": "assistant",
                        "content": null
                    }
                }]
            })))
            .mount(&server)
            .await;

        let result = client(&server)
            .chat_completion(vec![ChatMessage {
                role: "user".to_string(),
                content: "some text".to_string(),
            }])
            .await
            .unwrap();

        assert!(result.is_none());
    }

    #[tokio::test]
    async fn chat_completion_returns_error_on_unauthorized() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;

        let result = client(&server)
            .chat_completion(vec![ChatMessage {
                role: "user".to_string(),
                content: "test".to_string(),
            }])
            .await;

        assert!(matches!(result, Err(RequestError::Unauthorized)));
    }

    #[tokio::test]
    async fn chat_completion_returns_error_on_rate_limit() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .respond_with(ResponseTemplate::new(429))
            .mount(&server)
            .await;

        let result = client(&server)
            .chat_completion(vec![ChatMessage {
                role: "user".to_string(),
                content: "test".to_string(),
            }])
            .await;

        assert!(matches!(result, Err(RequestError::TooManyRequests)));
    }
}
