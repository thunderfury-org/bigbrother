use std::{
    collections::HashMap,
    sync::{Arc, Mutex as StdMutex, RwLock as StdRwLock},
    time::Duration,
};

use chrono::{DateTime, Utc};
use futures::future::join_all;
use tracing::{debug, error, info, warn};

use bigbrother_application::ports::{
    EventPublisherHandle, Message, MessageSender, publish_event_at,
};
use bigbrother_config::{
    config::{AppConfig, NotificationProviderSettings},
    coordinator::{ConfigReloadHandler, EditableSection},
};
use bigbrother_domain::error::AppError;
use bigbrother_infra::{
    event_bus::{EventOutcome, IntoEventOutcome, exponential_backoff_capped},
    notifications::{
        NotificationChannelSpec, NotificationSender, NtfyChannelSpec, TelegramChannelSpec,
        build_notification_sender,
    },
};

const DEFAULT_COOLDOWN_BASE: Duration = Duration::from_secs(10);
const DEFAULT_COOLDOWN_MAX: Duration = Duration::from_secs(300);

#[derive(Clone)]
struct PreparedNotificationChannel {
    id: String,
    target: Option<NotificationSender>,
    skip_reason: &'static str,
}

#[derive(Debug, Clone, Copy)]
struct ChannelCooldownState {
    consecutive_failures: u32,
    cooldown_until: DateTime<Utc>,
}

#[derive(Default)]
struct CooldownRegistry {
    generation: u64,
    entries: HashMap<String, ChannelCooldownState>,
}

#[derive(Clone)]
pub(crate) struct NotificationDeliveryContext {
    event_bus: EventPublisherHandle,
    channels: Arc<StdRwLock<Vec<PreparedNotificationChannel>>>,
    cooldowns: Arc<StdMutex<CooldownRegistry>>,
    cooldown_base: Duration,
    cooldown_max: Duration,
}

impl NotificationDeliveryContext {
    pub(crate) fn new(event_bus: EventPublisherHandle, config: &AppConfig) -> Self {
        let prepared = build_prepared_channels(config);
        Self {
            event_bus,
            channels: Arc::new(StdRwLock::new(prepared)),
            cooldowns: Arc::new(StdMutex::new(CooldownRegistry::default())),
            cooldown_base: DEFAULT_COOLDOWN_BASE,
            cooldown_max: DEFAULT_COOLDOWN_MAX,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_cooldown_window(mut self, base: Duration, max: Duration) -> Self {
        self.cooldown_base = base;
        self.cooldown_max = max;
        self
    }

    pub(crate) fn apply_config(&self, config: &AppConfig) {
        let prepared = build_prepared_channels(config);
        {
            let mut guard = self
                .channels
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *guard = prepared;
        }
        {
            let mut cooldowns = self
                .cooldowns
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            cooldowns.generation = cooldowns.generation.wrapping_add(1);
            cooldowns.entries.clear();
        }
    }

    fn snapshot_channels(&self) -> (Vec<PreparedNotificationChannel>, u64) {
        let channels = self
            .channels
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let generation = self
            .cooldowns
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .generation;
        (channels, generation)
    }

    fn active_cooldown(&self, channel_id: &str, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let guard = self
            .cooldowns
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .entries
            .get(channel_id)
            .filter(|state| state.cooldown_until > now)
            .map(|state| state.cooldown_until)
    }

    fn record_channel_success(&self, channel_id: &str, generation: u64) {
        let mut guard = self
            .cooldowns
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.generation != generation {
            return;
        }
        if guard.entries.remove(channel_id).is_some() {
            info!(
                channel_id,
                "Cleared notification channel cooldown after successful delivery"
            );
        }
    }

    fn record_channel_retryable_failure(
        &self,
        channel_id: &str,
        generation: u64,
        now: DateTime<Utc>,
    ) -> Option<DateTime<Utc>> {
        let (consecutive_failures, cooldown_until, cooldown_delay) = {
            let mut guard = self
                .cooldowns
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if guard.generation != generation {
                debug!(
                    channel_id,
                    "Ignoring stale retryable failure from pre-reload config generation"
                );
                return None;
            }
            let entry =
                guard
                    .entries
                    .entry(channel_id.to_owned())
                    .or_insert(ChannelCooldownState {
                        consecutive_failures: 0,
                        cooldown_until: now,
                    });
            entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
            let delay = exponential_backoff_capped(
                self.cooldown_base,
                self.cooldown_max,
                entry.consecutive_failures,
            );
            let delta =
                chrono::Duration::from_std(delay).unwrap_or_else(|_| chrono::Duration::zero());
            entry.cooldown_until = now + delta;
            (entry.consecutive_failures, entry.cooldown_until, delay)
        };
        warn!(
            channel_id,
            consecutive_failures,
            cooldown_ms = cooldown_delay.as_millis() as u64,
            cooldown_until = %cooldown_until,
            "Opened notification channel cooldown after retryable failure"
        );
        Some(cooldown_until)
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
            info!("Reloaded outbound notification channels and cleared cooldown state");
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
) -> EventOutcome {
    let (channels, generation) = ctx.snapshot_channels();

    if let Some(target_channel_id) = payload.channel_id.as_deref() {
        let Some(channel) = channels.into_iter().find(|c| c.id == target_channel_id) else {
            debug!(
                channel_id = target_channel_id,
                "Targeted notification channel no longer exists or is disabled; skipping"
            );
            return EventOutcome::Ack;
        };
        let Some(target) = channel.target else {
            warn!(
                channel_id = %channel.id,
                reason = channel.skip_reason,
                "Targeted notification channel is enabled but unavailable; skipping"
            );
            return EventOutcome::Ack;
        };
        if let Some(cooldown_until) = ctx.active_cooldown(&channel.id, Utc::now()) {
            debug!(
                channel_id = %channel.id,
                cooldown_until = %cooldown_until,
                "Targeted notification channel is in cooldown; fast-failing without HTTP request"
            );
            return EventOutcome::Retry {
                error: AppError::ExternalService(
                    format!(
                        "notification channel '{}' is in cooldown until {cooldown_until}",
                        channel.id
                    ),
                    true,
                ),
                min_retry_at: Some(cooldown_until),
            };
        }
        return match target.send(&payload).await {
            Ok(()) => {
                ctx.record_channel_success(&channel.id, generation);
                EventOutcome::Ack
            }
            Err(err) if err.is_retryable() => {
                let min_retry_at =
                    ctx.record_channel_retryable_failure(&channel.id, generation, Utc::now());
                EventOutcome::Retry {
                    error: err,
                    min_retry_at,
                }
            }
            Err(err) => {
                warn!(
                    channel_id = %channel.id,
                    error = %err,
                    "Non-retryable targeted notification channel failure"
                );
                EventOutcome::DeadLetter(err)
            }
        };
    }

    if channels.is_empty() {
        debug!("No enabled notification channels configured; skipping outbound notification");
        return EventOutcome::Ack;
    }

    let now = Utc::now();
    let mut ready = Vec::with_capacity(channels.len());
    let mut cooling: Vec<(String, DateTime<Utc>)> = Vec::new();
    for channel in channels {
        match channel.target {
            Some(target) => {
                if let Some(cooldown_until) = ctx.active_cooldown(&channel.id, now) {
                    cooling.push((channel.id, cooldown_until));
                } else {
                    ready.push((channel.id, target));
                }
            }
            None => {
                warn!(
                    channel_id = %channel.id,
                    reason = channel.skip_reason,
                    "Notification channel is enabled but unavailable; skipping"
                );
            }
        }
    }

    if ready.is_empty() {
        if let Some(earliest) = cooling.iter().map(|(_, ts)| *ts).min() {
            debug!(
                cooling_channels = cooling.len(),
                next_probe_at = %earliest,
                "All deliverable notification channels are in cooldown; rescheduling broadcast in place"
            );
            return EventOutcome::Retry {
                error: AppError::ExternalService(
                    "all deliverable notification channels are in cooldown".to_owned(),
                    true,
                ),
                min_retry_at: Some(earliest),
            };
        }
        return EventOutcome::Ack;
    }

    let results = join_all(ready.into_iter().map(|(channel_id, target)| {
        let payload = &payload;
        async move {
            let outcome = target.send(payload).await;
            (channel_id, outcome)
        }
    }))
    .await;

    let mut succeeded = 0usize;
    let mut retryable_failures: Vec<(String, AppError, Option<DateTime<Utc>>)> = Vec::new();
    let mut permanent_failures: Vec<(String, AppError)> = Vec::new();
    let fail_now = Utc::now();
    for (channel_id, outcome) in results {
        match outcome {
            Ok(()) => {
                ctx.record_channel_success(&channel_id, generation);
                succeeded += 1;
            }
            Err(err) if err.is_retryable() => {
                warn!(channel_id = %channel_id, error = %err, "Failed to deliver notification");
                let cooldown_until =
                    ctx.record_channel_retryable_failure(&channel_id, generation, fail_now);
                retryable_failures.push((channel_id, err, cooldown_until));
            }
            Err(err) => {
                warn!(
                    channel_id = %channel_id,
                    error = %err,
                    "Dropping non-retryable channel notification failure"
                );
                permanent_failures.push((channel_id, err));
            }
        }
    }

    if cooling.is_empty() && retryable_failures.is_empty() {
        if succeeded == 0
            && let Some((_, err)) = permanent_failures.into_iter().next()
        {
            return EventOutcome::DeadLetter(err);
        }
        return EventOutcome::Ack;
    }

    if succeeded == 0
        && cooling.is_empty()
        && permanent_failures.is_empty()
        && retryable_failures.len() == 1
    {
        let (_, err, min_retry_at) = retryable_failures
            .into_iter()
            .next()
            .expect("checked single retryable failure");
        return EventOutcome::Retry {
            error: err,
            min_retry_at,
        };
    }

    let enqueue_targets = cooling
        .into_iter()
        .map(|(channel_id, cooldown_until)| (channel_id, cooldown_until, "cooling"))
        .chain(
            retryable_failures
                .into_iter()
                .map(|(channel_id, _err, cooldown_until)| {
                    (
                        channel_id,
                        cooldown_until.unwrap_or(fail_now),
                        "retryable failure",
                    )
                }),
        );

    let mut published_any = false;
    let mut last_publish_err = None;
    for (channel_id, next_attempt_at, reason) in enqueue_targets {
        let targeted = payload.for_channel_retry(channel_id.clone());
        match publish_event_at(ctx.event_bus.as_ref(), &targeted, next_attempt_at).await {
            Ok(()) => {
                published_any = true;
            }
            Err(pub_err) => {
                error!(
                    channel_id = %channel_id,
                    reason,
                    error = %pub_err,
                    "Failed to enqueue targeted notification channel retry"
                );
                last_publish_err = Some(pub_err);
            }
        }
    }

    if succeeded == 0
        && !published_any
        && let Some(pub_err) = last_publish_err
    {
        return Err(pub_err).into_event_outcome();
    }

    EventOutcome::Ack
}

#[cfg(test)]
#[path = "notifications_tests.rs"]
mod tests;
