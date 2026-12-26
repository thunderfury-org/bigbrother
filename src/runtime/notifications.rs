use std::sync::{Arc, RwLock as StdRwLock};

use futures::future::join_all;
use tracing::{debug, error, info, warn};

use bigbrother_application::ports::{EventPublisherHandle, Message, MessageSender, publish_event};
use bigbrother_config::{
    config::{AppConfig, NotificationProviderSettings},
    coordinator::{ConfigReloadHandler, EditableSection},
};
use bigbrother_domain::error::{AppError, AppResult};
use bigbrother_infra::notifications::{
    NotificationChannelSpec, NotificationSender, NtfyChannelSpec, TelegramBotSender,
    TelegramChannelSpec, build_notification_sender,
};
use bigbrother_telegram::TelegramRuntimeHandle;

#[derive(Clone)]
struct PreparedNotificationChannel {
    id: String,
    target: Option<NotificationSender>,
    skip_reason: &'static str,
}

#[derive(Clone)]
pub(crate) struct NotificationDeliveryContext {
    telegram: TelegramRuntimeHandle,
    event_bus: EventPublisherHandle,
    channels: Arc<StdRwLock<Vec<PreparedNotificationChannel>>>,
}

impl NotificationDeliveryContext {
    pub(crate) fn new(
        telegram: TelegramRuntimeHandle,
        event_bus: EventPublisherHandle,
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
        let spec = match &channel.settings {
            NotificationProviderSettings::Telegram(tg) => {
                let resolved = tg.resolve_target(&config.sources.telegram);
                NotificationChannelSpec::Telegram(TelegramChannelSpec {
                    bot_token: resolved.bot_token,
                    api_url: resolved.api_url,
                    chat_id: resolved.chat_id,
                })
            }
            NotificationProviderSettings::Ntfy(ntfy_cfg) => {
                NotificationChannelSpec::Ntfy(NtfyChannelSpec {
                    server_url: ntfy_cfg.server_url.clone(),
                    topic: ntfy_cfg.topic.clone(),
                    token: ntfy_cfg.token.clone(),
                    username: ntfy_cfg.username.clone(),
                    password: ntfy_cfg.password.clone(),
                    title: ntfy_cfg.effective_title().to_owned(),
                    priority: ntfy_cfg.priority,
                    tags: ntfy_cfg.tags.clone(),
                })
            }
        };
        let (target, skip_reason) = match build_notification_sender(&spec) {
            Ok(sender) => (Some(sender), ""),
            Err(err) => {
                warn!(
                    channel_id = %channel.id,
                    reason = err.reason,
                    detail = %err.detail,
                    "Ignoring unavailable notification channel"
                );
                (None, err.reason)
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

pub(crate) async fn on_deliver_notification(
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
        let targeted = payload.for_channel_retry(channel_id.clone());
        match publish_event(ctx.event_bus.as_ref(), &targeted).await {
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
#[path = "notifications_tests.rs"]
mod tests;
