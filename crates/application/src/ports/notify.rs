use serde::{Deserialize, Serialize};

use bigbrother_domain::error::AppResult;

/// Channel-agnostic delivery priority hint consumed by capable notification channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationPriority {
    Low,
    Normal,
    High,
    Urgent,
}

/// Outbound notification payload carried on the durable event bus.
///
/// `message` must always remain a self-contained plain-text body readable by channels
/// that ignore structured metadata; `title`, `priority`, `tags`, and `click_url` are
/// optional hints consumed by richer channels or gracefully degraded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub message: String,
    pub reply_to: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<NotificationPriority>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub click_url: Option<String>,
}

impl Message {
    pub fn new<T: Into<String>>(text: T, reply_to: Option<i32>) -> Self {
        Self {
            message: text.into(),
            reply_to,
            channel_id: None,
            title: None,
            priority: None,
            tags: Vec::new(),
            click_url: None,
        }
    }

    pub fn for_channel<T: Into<String>>(text: T, channel_id: impl Into<String>) -> Self {
        Self {
            message: text.into(),
            reply_to: None,
            channel_id: Some(channel_id.into()),
            title: None,
            priority: None,
            tags: Vec::new(),
            click_url: None,
        }
    }

    pub fn for_channel_retry(&self, channel_id: impl Into<String>) -> Self {
        Self {
            message: self.message.clone(),
            reply_to: None,
            channel_id: Some(channel_id.into()),
            title: self.title.clone(),
            priority: self.priority,
            tags: self.tags.clone(),
            click_url: self.click_url.clone(),
        }
    }

    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn with_optional_title(mut self, title: Option<impl Into<String>>) -> Self {
        self.title = title.map(Into::into);
        self
    }

    pub fn with_priority(mut self, priority: NotificationPriority) -> Self {
        self.priority = Some(priority);
        self
    }

    pub fn with_optional_priority(mut self, priority: Option<NotificationPriority>) -> Self {
        self.priority = priority;
        self
    }

    pub fn with_tags<I, S>(mut self, tags: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.tags = tags.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_click_url(mut self, click_url: impl Into<String>) -> Self {
        self.click_url = Some(click_url.into());
        self
    }

    pub fn with_optional_click_url(mut self, click_url: Option<impl Into<String>>) -> Self {
        self.click_url = click_url.map(Into::into);
        self
    }
}

#[allow(async_fn_in_trait)]
pub trait MessageSender {
    async fn send(&self, payload: &Message) -> AppResult<()>;
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use bigbrother_domain::error::AppError;

    #[derive(Clone, Default)]
    struct FakeSender {
        payloads: Arc<Mutex<Vec<Message>>>,
        fail: bool,
    }

    impl MessageSender for FakeSender {
        async fn send(&self, payload: &Message) -> AppResult<()> {
            if self.fail {
                return Err(AppError::Internal("send failed".to_string()));
            }
            self.payloads.lock().unwrap().push(payload.clone());
            Ok(())
        }
    }

    #[tokio::test]
    async fn sender_receives_payload() {
        let sender = FakeSender::default();
        let payload = Message::new("hello", Some(1));

        sender.send(&payload).await.unwrap();

        let payloads = sender.payloads.lock().unwrap();
        assert_eq!(payloads.len(), 1);
        assert_eq!(payloads[0].message, "hello");
        assert_eq!(payloads[0].reply_to, Some(1));
    }

    #[tokio::test]
    async fn send_propagates_sender_error() {
        let sender = FakeSender {
            payloads: Arc::new(Mutex::new(Vec::new())),
            fail: true,
        };
        let payload = Message::new("hi", None);

        let error = sender.send(&payload).await.unwrap_err();

        assert!(matches!(error, AppError::Internal(message) if message.contains("send failed")));
    }

    #[test]
    fn message_constructor_sets_fields() {
        let payload = Message::new("hi", None);

        assert_eq!(payload.message, "hi");
        assert_eq!(payload.reply_to, None);
        assert_eq!(payload.channel_id, None);
        assert_eq!(payload.title, None);
        assert_eq!(payload.priority, None);
        assert!(payload.tags.is_empty());
        assert_eq!(payload.click_url, None);
    }

    #[test]
    fn message_serializes_stably_and_reads_legacy_json() {
        let payload = Message::new("hi", None);

        let json = serde_json::to_string(&payload).unwrap();
        assert_eq!(json, r#"{"message":"hi","reply_to":null}"#);

        let restored: Message = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, payload);

        let legacy_reply: Message =
            serde_json::from_str(r#"{"message":"legacy","reply_to":7}"#).unwrap();
        assert_eq!(legacy_reply, Message::new("legacy", Some(7)));
    }

    #[test]
    fn message_structured_fields_roundtrip_and_priority_is_snake_case() {
        for (priority, expected_json) in [
            (NotificationPriority::Low, r#""low""#),
            (NotificationPriority::Normal, r#""normal""#),
            (NotificationPriority::High, r#""high""#),
            (NotificationPriority::Urgent, r#""urgent""#),
        ] {
            assert_eq!(serde_json::to_string(&priority).unwrap(), expected_json);
        }

        let payload = Message::new("body", None)
            .with_title("电影入库完成")
            .with_priority(NotificationPriority::High)
            .with_tags(["import", "movie"])
            .with_click_url("https://t.me/test_channel/42");

        let json = serde_json::to_string(&payload).unwrap();
        let restored: Message = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, payload);
    }

    #[test]
    fn for_channel_retry_clears_reply_to_and_preserves_metadata() {
        let original = Message::new("body", Some(11))
            .with_title("电影入库失败")
            .with_priority(NotificationPriority::Urgent)
            .with_tags(["import", "error"])
            .with_click_url("https://t.me/test_channel/99");

        let retry = original.for_channel_retry("ntfy-main");
        assert_eq!(retry.message, "body");
        assert_eq!(retry.reply_to, None);
        assert_eq!(retry.channel_id.as_deref(), Some("ntfy-main"));
        assert_eq!(retry.title.as_deref(), Some("电影入库失败"));
        assert_eq!(retry.priority, Some(NotificationPriority::Urgent));
        assert_eq!(retry.tags, vec!["import".to_owned(), "error".to_owned()]);
        assert_eq!(
            retry.click_url.as_deref(),
            Some("https://t.me/test_channel/99")
        );
    }
}
