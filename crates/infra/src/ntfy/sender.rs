use crate::error_conversions::map_ntfy_request_error;
use bigbrother_application::ports::{Message, MessageSender};
use bigbrother_clients::ntfy;
use bigbrother_domain::{
    error::AppResult,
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
