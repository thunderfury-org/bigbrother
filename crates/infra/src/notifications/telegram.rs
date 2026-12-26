use std::borrow::Cow;

use teloxide::{
    prelude::Requester,
    sugar::request::RequestReplyExt,
    types::{ChatId, MessageId},
};

use super::NotificationChannelBuildError;
use crate::error_conversions::map_teloxide_request_err;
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

pub(crate) fn build_telegram_bot(
    token: &str,
    api_url: Option<&str>,
) -> Result<teloxide::Bot, NotificationChannelBuildError> {
    let parsed_api_url = match api_url.map(str::trim).filter(|value| !value.is_empty()) {
        Some(raw) => match url::Url::parse(raw) {
            Ok(url)
                if (url.scheme() == "http" || url.scheme() == "https")
                    && !url.cannot_be_a_base()
                    && url.host_str().is_some_and(|host| !host.is_empty()) =>
            {
                Some(url)
            }
            Ok(_) => {
                return Err(NotificationChannelBuildError {
                    reason: "telegram api_url is invalid",
                    detail: format!("invalid notification telegram api_url: {raw}"),
                });
            }
            Err(err) => {
                return Err(NotificationChannelBuildError {
                    reason: "telegram api_url is invalid",
                    detail: format!("malformed notification telegram api_url '{raw}': {err}"),
                });
            }
        },
        None => None,
    };

    let mut bot = teloxide::Bot::new(token);
    if let Some(url) = parsed_api_url {
        bot = bot.set_api_url(url);
    }
    Ok(bot)
}

pub(crate) fn render_telegram_message_text(payload: &Message) -> Cow<'_, str> {
    let Some(click_url) = payload
        .click_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Cow::Borrowed(payload.message.as_str());
    };

    if payload.message.contains(click_url) {
        return Cow::Borrowed(payload.message.as_str());
    }

    if payload.message.is_empty() {
        Cow::Owned(format!("🔗 {click_url}"))
    } else {
        Cow::Owned(format!("{}\n\n🔗 {click_url}", payload.message))
    }
}

impl MessageSender for TelegramBotSender {
    async fn send(&self, payload: &Message) -> AppResult<()> {
        let text = render_telegram_message_text(payload);
        match payload.reply_to {
            Some(reply_to) => {
                self.bot
                    .send_message(self.chat_id, text.as_ref())
                    .reply_to(MessageId(reply_to))
                    .await
                    .map_err(map_teloxide_request_err)?;
            }
            None => {
                self.bot
                    .send_message(self.chat_id, text.as_ref())
                    .await
                    .map_err(map_teloxide_request_err)?;
            }
        };
        Ok(())
    }
}
