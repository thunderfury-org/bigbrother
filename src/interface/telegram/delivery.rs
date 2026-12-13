use tracing::warn;

use crate::{
    application::ports::{Message, MessageSender},
    error::AppResult,
    infrastructure::telegram::sender::TelegramBotSender,
    interface::telegram::TelegramRuntimeHandle,
};

#[derive(Clone)]
pub(crate) struct TelegramDeliveryContext {
    pub(crate) telegram: TelegramRuntimeHandle,
}

impl TelegramDeliveryContext {
    pub(crate) fn new(telegram: TelegramRuntimeHandle) -> Self {
        Self { telegram }
    }
}

pub(crate) async fn on_send_telegram_message(
    ctx: TelegramDeliveryContext,
    payload: Message,
) -> AppResult<()> {
    let Some((bot, user_id)) = ctx.telegram.sender_target() else {
        warn!("Telegram bot_token is empty; skipping outbound Telegram message");
        return Ok(());
    };
    TelegramBotSender::new(bot, user_id).send(&payload).await
}

#[cfg(test)]
mod tests {
    use super::{TelegramDeliveryContext, on_send_telegram_message};
    use crate::{
        application::ports::Message,
        interface::{cli::config::TelegramConfig, telegram::TelegramRuntimeHandle},
    };
    use serde_json::json;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{body_partial_json, method, path},
    };

    fn ok_message_response(chat_id: i64, text: &str) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "result": {
                "message_id": 1,
                "date": 1_700_000_000,
                "chat": {
                    "id": chat_id,
                    "type": "private"
                },
                "text": text
            }
        }))
    }

    #[tokio::test]
    async fn delivery_refreshes_bot_and_user_id_after_config_reload_and_skips_when_cleared() {
        let mock_a = MockServer::start().await;
        let mock_b = MockServer::start().await;

        Mock::given(method("POST"))
            .and(path("/bot111:token_a/SendMessage"))
            .and(body_partial_json(json!({
                "chat_id": 1001,
                "text": "hello a"
            })))
            .respond_with(ok_message_response(1001, "hello a"))
            .expect(1)
            .mount(&mock_a)
            .await;

        Mock::given(method("POST"))
            .and(path("/bot222:token_b/SendMessage"))
            .and(body_partial_json(json!({
                "chat_id": 2002,
                "text": "hello b"
            })))
            .respond_with(ok_message_response(2002, "hello b"))
            .expect(1)
            .mount(&mock_b)
            .await;

        let handle = TelegramRuntimeHandle::from_config(&TelegramConfig {
            bot_token: "111:token_a".to_owned(),
            user_id: 1001,
            api_url: Some(mock_a.uri()),
        })
        .unwrap();
        let ctx = TelegramDeliveryContext::new(handle.clone());

        on_send_telegram_message(ctx.clone(), Message::new("hello a", None))
            .await
            .unwrap();

        handle
            .apply_config(&TelegramConfig {
                bot_token: "222:token_b".to_owned(),
                user_id: 2002,
                api_url: Some(mock_b.uri()),
            })
            .unwrap();

        on_send_telegram_message(ctx.clone(), Message::new("hello b", Some(9)))
            .await
            .unwrap();

        handle
            .apply_config(&TelegramConfig {
                bot_token: String::new(),
                user_id: 2002,
                api_url: Some(mock_b.uri()),
            })
            .unwrap();

        on_send_telegram_message(ctx, Message::new("should skip", None))
            .await
            .unwrap();

        mock_a.verify().await;
        mock_b.verify().await;
    }
}
