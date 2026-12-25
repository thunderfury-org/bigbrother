use std::sync::{Arc, RwLock as StdRwLock};

use futures::future::join_all;
use tracing::{debug, error, info, warn};

use crate::{
    application::ports::{Message, MessageSender},
    error::{AppError, AppResult},
    infrastructure::{
        client::ntfy::{
            MAX_NTFY_PRIORITY, MIN_NTFY_PRIORITY, NtfyAuth, is_valid_ntfy_topic,
            validate_ntfy_server_url,
        },
        event_bus::EventBus,
        ntfy::sender::NtfySender,
        telegram::sender::TelegramBotSender,
    },
    interface::{
        cli::config::{AppConfig, NotificationProviderSettings},
        config_coordinator::{ConfigReloadHandler, EditableSection},
        telegram::TelegramRuntimeHandle,
    },
};

#[derive(Clone)]
enum PreparedNotificationTarget {
    Telegram(TelegramBotSender),
    Ntfy(NtfySender),
}

impl PreparedNotificationTarget {
    async fn send(&self, payload: &Message) -> AppResult<()> {
        match self {
            Self::Telegram(sender) => sender.send(payload).await,
            Self::Ntfy(sender) => sender.send(payload).await,
        }
    }
}

#[derive(Clone)]
struct PreparedNotificationChannel {
    id: String,
    target: Option<PreparedNotificationTarget>,
    skip_reason: &'static str,
}

#[derive(Clone)]
pub(crate) struct NotificationDeliveryContext {
    telegram: TelegramRuntimeHandle,
    event_bus: EventBus,
    channels: Arc<StdRwLock<Vec<PreparedNotificationChannel>>>,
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

    fn snapshot_channels(&self) -> Vec<PreparedNotificationChannel> {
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

fn build_prepared_channels(config: &AppConfig) -> Vec<PreparedNotificationChannel> {
    let mut prepared = Vec::new();
    for channel in &config.notifications {
        if !channel.enabled {
            continue;
        }
        let (target, skip_reason) = match &channel.settings {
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

                let target = if token.is_empty() || chat_id == 0 {
                    None
                } else {
                    build_bot(token, api_url).map(|bot| {
                        PreparedNotificationTarget::Telegram(TelegramBotSender::new(bot, chat_id))
                    })
                };
                (target, "bot_token or chat_id is unconfigured")
            }
            NotificationProviderSettings::Ntfy(ntfy_cfg) => {
                let server_url = match validate_ntfy_server_url(&ntfy_cfg.server_url) {
                    Ok(url) => url,
                    Err(err) => {
                        warn!(
                            channel_id = %channel.id,
                            error = %err,
                            "Ignoring invalid ntfy server_url in notification channel"
                        );
                        prepared.push(PreparedNotificationChannel {
                            id: channel.id.clone(),
                            target: None,
                            skip_reason: "ntfy server_url is invalid",
                        });
                        continue;
                    }
                };
                let topic = ntfy_cfg.topic.trim();
                if !is_valid_ntfy_topic(topic) {
                    warn!(
                        channel_id = %channel.id,
                        "Ignoring ntfy notification channel with empty or invalid topic"
                    );
                    prepared.push(PreparedNotificationChannel {
                        id: channel.id.clone(),
                        target: None,
                        skip_reason: "ntfy topic is empty or invalid",
                    });
                    continue;
                }
                if !(MIN_NTFY_PRIORITY..=MAX_NTFY_PRIORITY).contains(&ntfy_cfg.priority) {
                    warn!(
                        channel_id = %channel.id,
                        priority = ntfy_cfg.priority,
                        "Ignoring ntfy notification channel with out-of-range priority"
                    );
                    prepared.push(PreparedNotificationChannel {
                        id: channel.id.clone(),
                        target: None,
                        skip_reason: "ntfy priority is out of range",
                    });
                    continue;
                }
                let has_token = !ntfy_cfg.token.trim().is_empty();
                let has_username = !ntfy_cfg.username.trim().is_empty();
                let has_password = !ntfy_cfg.password.is_empty();
                let auth = if has_token && (has_username || has_password) {
                    warn!(
                        channel_id = %channel.id,
                        "Ignoring ntfy notification channel with conflicting auth settings"
                    );
                    prepared.push(PreparedNotificationChannel {
                        id: channel.id.clone(),
                        target: None,
                        skip_reason: "ntfy auth settings are conflicting",
                    });
                    continue;
                } else if has_username != has_password {
                    warn!(
                        channel_id = %channel.id,
                        "Ignoring ntfy notification channel with incomplete basic auth settings"
                    );
                    prepared.push(PreparedNotificationChannel {
                        id: channel.id.clone(),
                        target: None,
                        skip_reason: "ntfy basic auth settings are incomplete",
                    });
                    continue;
                } else if has_token {
                    NtfyAuth::Bearer(ntfy_cfg.token.trim().to_owned())
                } else if has_username && has_password {
                    NtfyAuth::Basic {
                        username: ntfy_cfg.username.trim().to_owned(),
                        password: ntfy_cfg.password.clone(),
                    }
                } else {
                    NtfyAuth::None
                };

                match NtfySender::try_new(
                    &server_url,
                    auth,
                    topic,
                    ntfy_cfg.effective_title(),
                    ntfy_cfg.priority,
                    ntfy_cfg.tags.clone(),
                ) {
                    Ok(sender) => (Some(PreparedNotificationTarget::Ntfy(sender)), ""),
                    Err(err) => {
                        warn!(
                            channel_id = %channel.id,
                            error = %err,
                            "Failed to initialize ntfy notification channel"
                        );
                        (None, "ntfy client initialization failed")
                    }
                }
            }
        };
        prepared.push(PreparedNotificationChannel {
            id: channel.id.clone(),
            target,
            skip_reason,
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
        let Some(target) = channel.target else {
            warn!(
                channel_id = %channel.id,
                reason = channel.skip_reason,
                "Targeted notification channel is enabled but unavailable; skipping"
            );
            return Ok(());
        };
        return target.send(&payload).await;
    }

    if channels.is_empty() {
        debug!("No enabled notification channels configured; skipping outbound notification");
        return Ok(());
    }

    let mut deliverable = Vec::with_capacity(channels.len());
    for channel in channels {
        match channel.target {
            Some(target) => deliverable.push((channel.id, target)),
            None => {
                warn!(
                    channel_id = %channel.id,
                    reason = channel.skip_reason,
                    "Notification channel is enabled but unavailable; skipping"
                );
            }
        }
    }
    if deliverable.is_empty() {
        return Ok(());
    }

    let results = join_all(deliverable.into_iter().map(|(channel_id, target)| {
        let payload = &payload;
        async move {
            let outcome = target.send(payload).await;
            (channel_id, outcome)
        }
    }))
    .await;

    let mut succeeded = 0usize;
    let mut failures: Vec<(String, AppError)> = Vec::new();
    for (channel_id, outcome) in results {
        match outcome {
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
