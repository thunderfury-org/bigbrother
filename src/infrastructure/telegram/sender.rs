use teloxide::{
    prelude::Requester,
    sugar::request::RequestReplyExt,
    types::{ChatId, MessageId},
};

use crate::infrastructure::error_conversions::map_teloxide_request_err;
use bigbrother_application::ports::{Message, MessageSender};
use bigbrother_domain::error::AppResult;

#[derive(Clone)]
pub struct TelegramBotSender {
    bot: teloxide::Bot,
    chat_id: ChatId,
}

impl TelegramBotSender {
    pub fn new(bot: teloxide::Bot, chat_id: i64) -> Self {
        Self {
            bot,
            chat_id: ChatId(chat_id),
        }
    }
}

impl MessageSender for TelegramBotSender {
    async fn send(&self, payload: &Message) -> AppResult<()> {
        match payload.reply_to {
            Some(reply_to) => {
                self.bot
                    .send_message(self.chat_id, payload.message.as_str())
                    .reply_to(MessageId(reply_to))
                    .await
                    .map_err(map_teloxide_request_err)?;
            }
            None => {
                self.bot
                    .send_message(self.chat_id, payload.message.as_str())
                    .await
                    .map_err(map_teloxide_request_err)?;
            }
        };
        Ok(())
    }
}
