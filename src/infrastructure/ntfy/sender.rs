use bigbrother_application::ports::{Message, MessageSender};
use bigbrother_clients::{RequestError, ntfy};
use bigbrother_domain::{
    error::{AppError, AppResult},
    ntfy::{DEFAULT_NTFY_TITLE, NtfyAuth},
};

#[derive(Clone)]
pub struct NtfySender {
    client: ntfy::Client,
    topic: String,
    title: String,
    priority: u8,
    tags: Vec<String>,
}

impl NtfySender {
    pub fn new(
        client: ntfy::Client,
        topic: impl Into<String>,
        title: impl Into<String>,
        priority: u8,
        tags: Vec<String>,
    ) -> Self {
        Self {
            client,
            topic: topic.into(),
            title: title.into(),
            priority,
            tags,
        }
    }

    pub fn try_new(
        server_url: &str,
        auth: NtfyAuth,
        topic: impl Into<String>,
        title: impl Into<String>,
        priority: u8,
        tags: Vec<String>,
    ) -> AppResult<Self> {
        let client =
            ntfy::Client::new(server_url, to_client_auth(&auth)).map_err(map_ntfy_request_error)?;
        Ok(Self::new(client, topic, title, priority, tags))
    }
}

pub(crate) fn to_client_auth(auth: &NtfyAuth) -> ntfy::NtfyAuth {
    match auth {
        NtfyAuth::None => ntfy::NtfyAuth::None,
        NtfyAuth::Bearer(token) => ntfy::NtfyAuth::Bearer(token.clone()),
        NtfyAuth::Basic { username, password } => ntfy::NtfyAuth::Basic {
            username: username.clone(),
            password: password.clone(),
        },
    }
}

pub(crate) fn map_ntfy_request_error(err: RequestError) -> AppError {
    match err {
        RequestError::ConnectError(msg) | RequestError::Timeout(msg) => {
            AppError::Network(msg, true)
        }
        RequestError::TooManyRequests => {
            AppError::ExternalService("ntfy 请求频率受限 (429)".to_owned(), true)
        }
        RequestError::ServerError(msg) => AppError::ExternalService(msg, true),
        RequestError::Unauthorized => {
            AppError::Unauthorized("ntfy 鉴权失败或无权发布到目标主题 (401/403)".to_owned())
        }
        RequestError::NotFound(msg) => AppError::NotFound(msg),
        RequestError::BadRequest(msg) => AppError::InvalidParameter(msg),
        RequestError::ShareCancelled(msg) | RequestError::Other(msg) => {
            AppError::ExternalService(msg, false)
        }
        RequestError::AlreadyExists => {
            AppError::Internal("unexpected already exists error".to_owned())
        }
    }
}

impl MessageSender for NtfySender {
    async fn send(&self, payload: &Message) -> AppResult<()> {
        let trimmed_title = self.title.trim();
        let title = if trimmed_title.is_empty() {
            DEFAULT_NTFY_TITLE
        } else {
            trimmed_title
        };
        let req = ntfy::NtfyPublishRequest {
            topic: self.topic.clone(),
            message: payload.message.clone(),
            title: Some(title.to_owned()),
            priority: Some(self.priority),
            tags: self.tags.clone(),
        };
        self.client
            .publish(&req)
            .await
            .map(|_| ())
            .map_err(map_ntfy_request_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_retryable_ntfy_errors() {
        for err in [
            RequestError::ConnectError("conn refused".to_owned()),
            RequestError::Timeout("timed out".to_owned()),
            RequestError::TooManyRequests,
            RequestError::ServerError("status: 500".to_owned()),
        ] {
            let mapped = map_ntfy_request_error(err);
            assert!(mapped.is_retryable(), "expected retryable: {mapped}");
        }
    }

    #[test]
    fn maps_non_retryable_ntfy_errors_including_unauthorized() {
        for err in [
            RequestError::Unauthorized,
            RequestError::NotFound("resource not found".to_owned()),
            RequestError::BadRequest("status: 400".to_owned()),
            RequestError::BadRequest("status: 413".to_owned()),
            RequestError::Other("unexpected".to_owned()),
            RequestError::ShareCancelled("cancelled".to_owned()),
            RequestError::AlreadyExists,
        ] {
            let mapped = map_ntfy_request_error(err);
            assert!(!mapped.is_retryable(), "expected non-retryable: {mapped}");
        }
        assert!(matches!(
            map_ntfy_request_error(RequestError::Unauthorized),
            AppError::Unauthorized(_)
        ));
    }
}
