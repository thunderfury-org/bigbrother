use crate::application::ports::{Event, Message};

pub mod publisher;
pub mod store;

impl Event for Message {
    const NAME: &'static str = "SendTelegramMessage";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn send_telegram_message_event_name_is_stable() {
        assert_eq!(Message::NAME, "SendTelegramMessage");
    }
}
