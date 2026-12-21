use std::sync::{Arc, RwLock as StdRwLock};

use tracing::{debug, info, warn};

use crate::{
    application::ports::{Message, MessageSender},
    error::AppResult,
    infrastructure::telegram::sender::TelegramBotSender,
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
    channels: Arc<StdRwLock<Vec<PreparedTelegramChannel>>>,
}

impl NotificationDeliveryContext {
    pub(crate) fn new(telegram: TelegramRuntimeHandle, config: &AppConfig) -> Self {
        let prepared = build_prepared_channels(config);
        Self {
            telegram,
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
    if channels.is_empty() {
        debug!("No enabled notification channels configured; skipping outbound notification");
        return Ok(());
    }

    let mut last_err = None;
    for channel in channels {
        let Some((bot, chat_id)) = channel.target else {
            warn!(
                channel_id = %channel.id,
                "Notification channel is enabled but bot_token or chat_id is unconfigured; skipping"
            );
            continue;
        };
        if let Err(err) = TelegramBotSender::new(bot, chat_id).send(&payload).await {
            warn!(channel_id = %channel.id, error = %err, "Failed to deliver notification");
            last_err = Some(err);
        }
    }

    match last_err {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::{NotificationDeliveryContext, on_send_telegram_message};
    use crate::{
        application::ports::Message,
        interface::{
            cli::config::{
                AppConfig, NotificationChannelConfig, NotificationProviderKind,
                NotificationProviderSettings, TelegramNotificationConfig, TelegramSourceConfig,
            },
            config_coordinator::{ConfigReloadHandler, EditableSection},
            telegram::TelegramRuntimeHandle,
        },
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
    async fn reply_to_routes_to_source_telegram_while_async_notifications_route_to_channels() {
        let mock_source = MockServer::start().await;
        let mock_notify = MockServer::start().await;

        // Interactive reply goes strictly to source bot even if source polling is disabled
        Mock::given(method("POST"))
            .and(path("/bot111:source_tok/SendMessage"))
            .and(body_partial_json(json!({
                "chat_id": 1001,
                "text": "interactive reply"
            })))
            .respond_with(ok_message_response(1001, "interactive reply"))
            .expect(1)
            .mount(&mock_source)
            .await;

        // Reuse source bot channel delivers even when sources.telegram.enabled == false
        Mock::given(method("POST"))
            .and(path("/bot111:source_tok/SendMessage"))
            .and(body_partial_json(json!({
                "chat_id": 1001,
                "text": "async alert"
            })))
            .respond_with(ok_message_response(1001, "async alert"))
            .expect(1)
            .mount(&mock_source)
            .await;

        // Standalone notification channel also receives async alert on its negative group chat_id
        Mock::given(method("POST"))
            .and(path("/bot222:notify_tok/SendMessage"))
            .and(body_partial_json(json!({
                "chat_id": -100999,
                "text": "async alert"
            })))
            .respond_with(ok_message_response(-100999, "async alert"))
            .expect(1)
            .mount(&mock_notify)
            .await;

        let mut app_cfg = AppConfig::default();
        app_cfg.sources.telegram = TelegramSourceConfig {
            enabled: false,
            bot_token: "111:source_tok".to_owned(),
            user_id: 1001,
            api_url: Some(mock_source.uri()),
        };
        app_cfg.notifications = vec![
            NotificationChannelConfig {
                id: "tg-reuse".to_owned(),
                name: "Reuse Source".to_owned(),
                provider: NotificationProviderKind::Telegram,
                enabled: true,
                settings: NotificationProviderSettings::Telegram(TelegramNotificationConfig {
                    use_source_bot: true,
                    bot_token: String::new(),
                    chat_id: 0,
                    api_url: None,
                }),
            },
            NotificationChannelConfig {
                id: "tg-group".to_owned(),
                name: "Group Notify".to_owned(),
                provider: NotificationProviderKind::Telegram,
                enabled: true,
                settings: NotificationProviderSettings::Telegram(TelegramNotificationConfig {
                    use_source_bot: false,
                    bot_token: "222:notify_tok".to_owned(),
                    chat_id: -100999,
                    api_url: Some(mock_notify.uri()),
                }),
            },
        ];

        let handle = TelegramRuntimeHandle::from_config(&app_cfg.sources.telegram).unwrap();
        let ctx = NotificationDeliveryContext::new(handle.clone(), &app_cfg);

        on_send_telegram_message(ctx.clone(), Message::new("interactive reply", Some(42)))
            .await
            .unwrap();
        on_send_telegram_message(ctx.clone(), Message::new("async alert", None))
            .await
            .unwrap();

        // Reload clearing notification channels stops async alerts without affecting source handle
        let prev = app_cfg.clone();
        app_cfg.notifications.clear();
        ctx.on_section_updated(EditableSection::Notifications, &prev, &app_cfg)
            .await;
        on_send_telegram_message(ctx, Message::new("should skip", None))
            .await
            .unwrap();

        mock_source.verify().await;
        mock_notify.verify().await;
    }
}
