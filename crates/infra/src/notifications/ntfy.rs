use tracing::warn;

use crate::error_conversions::map_ntfy_request_error;
use bigbrother_application::ports::{Message, MessageSender, NotificationPriority};
use bigbrother_clients::ntfy;
use bigbrother_domain::{
    error::AppResult,
    ntfy::{DEFAULT_NTFY_TITLE, NtfyAuth, merge_ntfy_tags},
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

fn map_priority(priority: NotificationPriority) -> u8 {
    match priority {
        NotificationPriority::Low => 2,
        NotificationPriority::Normal => 3,
        NotificationPriority::High => 4,
        NotificationPriority::Urgent => 5,
    }
}

fn sanitize_click_url(raw: Option<&str>, topic: &str) -> Option<String> {
    let trimmed = raw.map(str::trim).filter(|value| !value.is_empty())?;
    match url::Url::parse(trimmed) {
        Ok(parsed)
            if (parsed.scheme() == "http" || parsed.scheme() == "https")
                && !parsed.cannot_be_a_base()
                && parsed.host_str().is_some_and(|host| !host.is_empty()) =>
        {
            Some(trimmed.to_owned())
        }
        _ => {
            warn!(
                topic,
                click_url = trimmed,
                "Ignoring invalid notification click_url for ntfy channel"
            );
            None
        }
    }
}

impl MessageSender for NtfySender {
    async fn send(&self, payload: &Message) -> AppResult<()> {
        let title = payload
            .title
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .or_else(|| {
                let trimmed = self.title.trim();
                (!trimmed.is_empty()).then_some(trimmed)
            })
            .unwrap_or(DEFAULT_NTFY_TITLE);
        let priority = payload.priority.map(map_priority).unwrap_or(self.priority);
        let tags = merge_ntfy_tags(&self.tags, &payload.tags);
        let click = sanitize_click_url(payload.click_url.as_deref(), &self.topic);

        let req = ntfy::NtfyPublishRequest {
            topic: self.topic.clone(),
            message: payload.message.clone(),
            title: Some(title.to_owned()),
            priority: Some(priority),
            tags,
            click,
        };
        self.client
            .publish(&req)
            .await
            .map(|_| ())
            .map_err(map_ntfy_request_error)
    }
}
