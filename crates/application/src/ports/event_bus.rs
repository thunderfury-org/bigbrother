use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Serialize, de::DeserializeOwned};

use bigbrother_domain::error::AppResult;

use super::notify::Message;

pub trait Event: Serialize + DeserializeOwned + Send + 'static {
    const NAME: &'static str;
}

impl Event for Message {
    const NAME: &'static str = "SendNotification";
}

/// Minimal object-safe publisher port over the durable event bus.
#[async_trait::async_trait]
pub trait EventPublisher: Send + Sync {
    async fn publish_raw(&self, event_name: &'static str, payload_json: String) -> AppResult<()>;

    async fn publish_raw_at(
        &self,
        event_name: &'static str,
        payload_json: String,
        _next_attempt_at: DateTime<Utc>,
    ) -> AppResult<()> {
        self.publish_raw(event_name, payload_json).await
    }
}

pub type EventPublisherHandle = Arc<dyn EventPublisher>;

pub async fn publish_event<E: Event>(publisher: &dyn EventPublisher, payload: &E) -> AppResult<()> {
    let payload_json = serde_json::to_string(payload)?;
    publisher.publish_raw(E::NAME, payload_json).await
}

pub async fn publish_event_at<E: Event>(
    publisher: &dyn EventPublisher,
    payload: &E,
    next_attempt_at: DateTime<Utc>,
) -> AppResult<()> {
    let payload_json = serde_json::to_string(payload)?;
    publisher
        .publish_raw_at(E::NAME, payload_json, next_attempt_at)
        .await
}
