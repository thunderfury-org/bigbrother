pub mod ntfy;
pub mod telegram;

use std::fmt;

use bigbrother_application::ports::{Message, MessageSender};
use bigbrother_domain::{
    error::AppResult,
    ntfy::{
        MAX_NTFY_PRIORITY, MIN_NTFY_PRIORITY, NtfyAuthConfigError, NtfyConfigError,
        NtfyConfigInput, NtfyValidationOptions, normalize_ntfy_tags, validate_ntfy_config,
    },
};

pub use self::ntfy::NtfySender;
pub use self::telegram::TelegramBotSender;

#[derive(Clone, PartialEq, Eq)]
pub struct TelegramChannelSpec {
    pub bot_token: String,
    pub api_url: Option<String>,
    pub chat_id: i64,
}

impl fmt::Debug for TelegramChannelSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TelegramChannelSpec")
            .field(
                "bot_token",
                &if self.bot_token.trim().is_empty() {
                    ""
                } else {
                    "[REDACTED]"
                },
            )
            .field("api_url", &self.api_url)
            .field("chat_id", &self.chat_id)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct NtfyChannelSpec {
    pub server_url: String,
    pub topic: String,
    pub token: String,
    pub username: String,
    pub password: String,
    pub title: String,
    pub priority: u8,
    pub tags: Vec<String>,
}

impl fmt::Debug for NtfyChannelSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NtfyChannelSpec")
            .field("server_url", &self.server_url)
            .field("topic", &self.topic)
            .field(
                "token",
                &if self.token.trim().is_empty() {
                    ""
                } else {
                    "[REDACTED]"
                },
            )
            .field("username", &self.username)
            .field(
                "password",
                &if self.password.is_empty() {
                    ""
                } else {
                    "[REDACTED]"
                },
            )
            .field("title", &self.title)
            .field("priority", &self.priority)
            .field("tags", &self.tags)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationChannelSpec {
    Telegram(TelegramChannelSpec),
    Ntfy(NtfyChannelSpec),
}

#[derive(Clone)]
pub enum NotificationSender {
    Telegram(TelegramBotSender),
    Ntfy(NtfySender),
}

impl MessageSender for NotificationSender {
    async fn send(&self, payload: &Message) -> AppResult<()> {
        match self {
            Self::Telegram(sender) => sender.send(payload).await,
            Self::Ntfy(sender) => sender.send(payload).await,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationChannelBuildError {
    pub reason: &'static str,
    pub detail: String,
}

pub fn build_notification_sender(
    spec: &NotificationChannelSpec,
) -> Result<NotificationSender, NotificationChannelBuildError> {
    match spec {
        NotificationChannelSpec::Telegram(tg) => {
            let token = tg.bot_token.trim();
            if token.is_empty() || tg.chat_id == 0 {
                return Err(NotificationChannelBuildError {
                    reason: "bot_token or chat_id is unconfigured",
                    detail: "bot_token is empty or chat_id is 0".to_owned(),
                });
            }
            let bot = telegram::build_telegram_bot(token, tg.api_url.as_deref())?;
            Ok(NotificationSender::Telegram(TelegramBotSender::new(
                bot, tg.chat_id,
            )))
        }
        NotificationChannelSpec::Ntfy(ntfy_spec) => {
            let input = NtfyConfigInput {
                server_url: &ntfy_spec.server_url,
                topic: &ntfy_spec.topic,
                token: &ntfy_spec.token,
                username: &ntfy_spec.username,
                password: &ntfy_spec.password,
                title: Some(&ntfy_spec.title),
                priority: Some(i64::from(ntfy_spec.priority)),
            };
            let validated = validate_ntfy_config(
                &input,
                NtfyValidationOptions {
                    default_empty_server_url: false,
                    require_topic: true,
                    validate_auth: true,
                },
            )
            .map_err(|errs| {
                let first = errs.into_iter().next().expect("non-empty ntfy errors");
                map_ntfy_build_error(first)
            })?;

            let priority = validated
                .priority
                .expect("priority supplied for validation");
            let sender = NtfySender::try_new(
                &validated.server_url,
                validated.auth,
                validated.topic,
                validated.title,
                priority,
                normalize_ntfy_tags(ntfy_spec.tags.clone()),
            )
            .map_err(|err| NotificationChannelBuildError {
                reason: "ntfy client initialization failed",
                detail: err.to_string(),
            })?;
            Ok(NotificationSender::Ntfy(sender))
        }
    }
}

fn map_ntfy_build_error(err: NtfyConfigError) -> NotificationChannelBuildError {
    match err {
        NtfyConfigError::InvalidServerUrl(url_err) => NotificationChannelBuildError {
            reason: "ntfy server_url is invalid",
            detail: url_err.to_string(),
        },
        NtfyConfigError::EmptyTopic | NtfyConfigError::InvalidTopic(_) => {
            NotificationChannelBuildError {
                reason: "ntfy topic is empty or invalid",
                detail: "ntfy topic is empty or contains invalid characters".to_owned(),
            }
        }
        NtfyConfigError::PriorityOutOfRange(priority) => NotificationChannelBuildError {
            reason: "ntfy priority is out of range",
            detail: format!(
                "ntfy priority {priority} is outside {MIN_NTFY_PRIORITY}..={MAX_NTFY_PRIORITY}"
            ),
        },
        NtfyConfigError::Auth(NtfyAuthConfigError::Conflict) => NotificationChannelBuildError {
            reason: "ntfy auth settings are conflicting",
            detail: "token cannot be combined with username/password".to_owned(),
        },
        NtfyConfigError::Auth(
            NtfyAuthConfigError::MissingUsername | NtfyAuthConfigError::MissingPassword,
        ) => NotificationChannelBuildError {
            reason: "ntfy basic auth settings are incomplete",
            detail: "both username and password must be provided".to_owned(),
        },
    }
}

#[cfg(test)]
#[path = "notifications_tests.rs"]
mod tests;
