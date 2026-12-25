use crate::infrastructure::event_bus::EventBus;
use bigbrother_application::ports::{Message, MessageSender};
use bigbrother_domain::error::AppResult;

#[derive(Clone)]
pub struct EventBusPublisher {
    bus: EventBus,
}

impl EventBusPublisher {
    pub fn new(bus: EventBus) -> Self {
        Self { bus }
    }
}

impl MessageSender for EventBusPublisher {
    async fn send(&self, payload: &Message) -> AppResult<()> {
        self.bus.publish(payload).await
    }
}
