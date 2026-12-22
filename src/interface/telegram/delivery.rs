use std::sync::{Arc, RwLock as StdRwLock};

use tracing::{debug, error, info, warn};

use crate::{
    application::ports::{Message, MessageSender},
    error::{AppError, AppResult},
    infrastructure::{event_bus::EventBus, telegram::sender::TelegramBotSender},
    interface::{
        cli::config::{AppConfig, NotificationProviderSettings},
        config_coordinator::{ConfigReloadHandler, EditableSection},
        telegram::TelegramRuntimeHandle,
    },
};

#[derive(Clone)]
struct PreparedTelegramChannel {
    id: String,
    target: Option<(teloxide::Bot, i64)>,
}

#[derive(Clone)]
pub(crate) struct NotificationDeliveryContext {
    telegram: TelegramRuntimeHandle,
    event_bus: EventBus,
    channels: Arc<StdRwLock<Vec<PreparedTelegramChannel>>>,
}

impl NotificationDeliveryContext {
    pub(crate) fn new(
        telegram: TelegramRuntimeHandle,
        event_bus: EventBus,
        config: &AppConfig,
    ) -> Self {
        let prepared = build_prepared_channels(config);
        Self {
            telegram,
            event_bus,
            channels: Arc::new(StdRwLock::new(prepared)),
        }
    }

    pub(crate) fn apply_config(&self, config: &AppConfig) {
        let prepared = build_prepared_channels(config);
        let mut guard = self
            .channels
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = prepared;
    }

    fn snapshot_channels(&self) -> Vec<PreparedTelegramChannel> {
        self.channels
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

#[async_trait::async_trait]
impl ConfigReloadHandler for NotificationDeliveryContext {
    async fn on_section_updated(
        &self,
        section: EditableSection,
        _previous: &AppConfig,
        current: &AppConfig,
    ) {
        if matches!(
            section,
            EditableSection::Notifications | EditableSection::SourcesTelegram
        ) {
            self.apply_config(current);
            info!("Reloaded outbound notification channels");
        }
    }
}

fn build_prepared_channels(config: &AppConfig) -> Vec<PreparedTelegramChannel> {
    let mut prepared = Vec::new();
    for channel in &config.notifications {
        if !channel.enabled {
            continue;
        }
        let target = match &channel.settings {
            NotificationProviderSettings::Telegram(tg) => {
                let (token, api_url, chat_id) = if tg.use_source_bot {
                    let chat_id = if tg.chat_id != 0 {
                        tg.chat_id
                    } else {
                        config.sources.telegram.user_id
                    };
                    (
                        config.sources.telegram.bot_token.trim(),
                        config.sources.telegram.get_api_url(),
                        chat_id,
                    )
                } else {
                    (tg.bot_token.trim(), tg.get_api_url(), tg.chat_id)
                };

                if token.is_empty() || chat_id == 0 {
                    None
                } else {
                    build_bot(token, api_url).map(|bot| (bot, chat_id))
                }
            }
        };
        prepared.push(PreparedTelegramChannel {
            id: channel.id.clone(),
            target,
        });
    }
    prepared
}

fn build_bot(token: &str, api_url: Option<&str>) -> Option<teloxide::Bot> {
    let parsed_api_url = match api_url {
        Some(raw) => match reqwest::Url::parse(raw) {
            Ok(url)
                if (url.scheme() == "http" || url.scheme() == "https")
                    && !url.cannot_be_a_base() =>
            {
                Some(url)
            }
            Ok(_) => {
                warn!("Ignoring invalid notification telegram api_url: {raw}");
                return None;
            }
            Err(err) => {
                warn!("Ignoring malformed notification telegram api_url '{raw}': {err}");
                return None;
            }
        },
        None => None,
    };

    let mut bot = teloxide::Bot::new(token);
    if let Some(url) = parsed_api_url {
        bot = bot.set_api_url(url);
    }
    Some(bot)
}

pub(crate) async fn on_send_telegram_message(
    ctx: NotificationDeliveryContext,
    payload: Message,
) -> AppResult<()> {
    if payload.reply_to.is_some() {
        let Some((bot, user_id)) = ctx.telegram.sender_target() else {
            warn!("sources.telegram bot_token is empty; skipping interactive reply message");
            return Ok(());
        };
        return TelegramBotSender::new(bot, user_id).send(&payload).await;
    }

    let channels = ctx.snapshot_channels();

    if let Some(target_channel_id) = payload.channel_id.as_deref() {
        let Some(channel) = channels.into_iter().find(|c| c.id == target_channel_id) else {
            debug!(
                channel_id = target_channel_id,
                "Targeted notification channel no longer exists or is disabled; skipping"
            );
            return Ok(());
        };
        let Some((bot, chat_id)) = channel.target else {
            warn!(
                channel_id = %channel.id,
                "Targeted notification channel is enabled but bot_token or chat_id is unconfigured; skipping"
            );
            return Ok(());
        };
        return TelegramBotSender::new(bot, chat_id).send(&payload).await;
    }

    if channels.is_empty() {
        debug!("No enabled notification channels configured; skipping outbound notification");
        return Ok(());
    }

    let mut deliverable = Vec::with_capacity(channels.len());
    for channel in channels {
        match channel.target {
            Some((bot, chat_id)) => deliverable.push((channel.id, bot, chat_id)),
            None => {
                warn!(
                    channel_id = %channel.id,
                    "Notification channel is enabled but bot_token or chat_id is unconfigured; skipping"
                );
            }
        }
    }
    if deliverable.is_empty() {
        return Ok(());
    }

    let mut succeeded = 0usize;
    let mut failures: Vec<(String, AppError)> = Vec::new();
    for (channel_id, bot, chat_id) in deliverable {
        match TelegramBotSender::new(bot, chat_id).send(&payload).await {
            Ok(()) => {
                succeeded += 1;
            }
            Err(err) => {
                warn!(channel_id = %channel_id, error = %err, "Failed to deliver notification");
                failures.push((channel_id, err));
            }
        }
    }

    if failures.is_empty() {
        return Ok(());
    }

    if succeeded == 0 && failures.len() == 1 {
        let (_, err) = failures.into_iter().next().expect("checked single failure");
        return Err(err);
    }

    let mut published_any = false;
    let mut last_publish_err = None;
    for (channel_id, err) in failures {
        if !err.is_retryable() {
            warn!(
                channel_id = %channel_id,
                error = %err,
                "Dropping non-retryable channel notification failure"
            );
            continue;
        }
        let targeted = Message::for_channel(payload.message.clone(), channel_id.clone());
        match ctx.event_bus.publish(&targeted).await {
            Ok(()) => {
                published_any = true;
            }
            Err(pub_err) => {
                error!(
                    channel_id = %channel_id,
                    error = %pub_err,
                    "Failed to re-enqueue failed notification channel for isolated retry"
                );
                last_publish_err = Some(pub_err);
            }
        }
    }

    if succeeded == 0
        && !published_any
        && let Some(pub_err) = last_publish_err
    {
        return Err(pub_err);
    }

    Ok(())
}

#[cfg(test)]
#[path = "delivery_tests.rs"]
mod tests;
