pub mod publisher;
pub mod store;

#[cfg(test)]
mod tests {
    use bigbrother_application::ports::{Event, Message};

    #[test]
    fn send_telegram_message_event_name_is_stable() {
        assert_eq!(Message::NAME, "SendTelegramMessage");
    }
}
