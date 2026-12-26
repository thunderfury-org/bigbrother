use serde::{Deserialize, Serialize};
use teloxide::{
    payloads::SendMessageSetters,
    prelude::Requester,
    types::{ChatId, MessageId, ReplyParameters},
};
use tracing::warn;

use crate::{TelegramRuntimeHandle, document_stage::map_teloxide_request_err};
use bigbrother_application::ports::Event;
use bigbrother_domain::error::AppResult;

/// In-band interactive reply bound to an inbound Telegram conversation.
///
/// Kept isolated from `SendNotification` (`Message`) so outbound notification
/// channel outages cannot delay or block interactive bot replies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramReply {
    pub message: String,
    pub reply_to: i32,
}

impl TelegramReply {
    pub fn new(message: impl Into<String>, reply_to: i32) -> Self {
        Self {
            message: message.into(),
            reply_to,
        }
    }
}

impl Event for TelegramReply {
    const NAME: &'static str = "SendTelegramReply";
}

pub async fn on_send_telegram_reply(
    telegram: TelegramRuntimeHandle,
    payload: TelegramReply,
) -> AppResult<()> {
    let Some((bot, user_id)) = telegram.sender_target() else {
        warn!("sources.telegram bot_token is empty; skipping interactive reply message");
        return Ok(());
    };
    bot.send_message(ChatId(user_id), payload.message)
        .reply_parameters(ReplyParameters::new(MessageId(payload.reply_to)))
        .await
        .map_err(map_teloxide_request_err)?;
    Ok(())
}

#[cfg(test)]
#[path = "reply_tests.rs"]
mod tests;
