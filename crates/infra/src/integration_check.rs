use std::{collections::HashMap, fmt, sync::Arc, time::Duration};

use crate::community::parse;
use bigbrother_application::ports::{
    IntegrationProbe, IntegrationProbeDetails, IntegrationProbeSuccess, IntegrationTarget,
};
use bigbrother_clients::{self as client, RequestError, ntfy::NtfyPublishRequest};
use bigbrother_domain::{
    error::{AppError, AppResult},
    ntfy::{
        NtfyAuthConfigError, NtfyConfigError, NtfyConfigInput, NtfyValidationOptions,
        validate_ntfy_config,
    },
};

#[derive(Debug, Clone, Default)]
pub struct LlmProbeConfig {
    pub api_key: String,
    pub base_url: String,
    pub model: String,
}

#[derive(Debug, Clone, Default)]
pub struct EmbyProbeConfig {
    pub enable: bool,
    pub server_url: Option<String>,
    pub api_key: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct TelegramProbeConfig {
    pub bot_token: String,
    pub api_url: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct NotificationTelegramProbeConfig {
    pub bot_token: String,
    pub api_url: Option<String>,
    pub chat_id: i64,
}

#[derive(Clone, Default)]
pub struct NotificationNtfyProbeConfig {
    pub server_url: String,
    pub topic: String,
    pub token: String,
    pub username: String,
    pub password: String,
}

impl fmt::Debug for NotificationNtfyProbeConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NotificationNtfyProbeConfig")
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
            .finish()
    }
}

#[derive(Clone)]
pub enum SourceSiteProbeConfig {
    Pan1(client::pan1::Client),
}

#[derive(Clone)]
pub enum NotificationProbeConfig {
    Telegram(NotificationTelegramProbeConfig),
    Ntfy(NotificationNtfyProbeConfig),
}

#[derive(Clone)]
pub struct IntegrationProbeSnapshot {
    pub sites: HashMap<String, SourceSiteProbeConfig>,
    pub notifications: HashMap<String, NotificationProbeConfig>,
    pub source_telegram: TelegramProbeConfig,
    pub tmdb: client::tmdb::Client,
    pub llm: LlmProbeConfig,
    pub emby: EmbyProbeConfig,
}

#[derive(Clone)]
pub struct RuntimeIntegrationProbe {
    snapshot_fn: Arc<dyn Fn() -> IntegrationProbeSnapshot + Send + Sync>,
}

impl RuntimeIntegrationProbe {
    pub fn new(snapshot_fn: Arc<dyn Fn() -> IntegrationProbeSnapshot + Send + Sync>) -> Self {
        Self { snapshot_fn }
    }
}

#[async_trait::async_trait]
impl IntegrationProbe for RuntimeIntegrationProbe {
    async fn probe(&self, target: IntegrationTarget) -> AppResult<IntegrationProbeSuccess> {
        let snapshot = (self.snapshot_fn)();
        tracing::debug!(target = %target.as_str(), "probing integration connectivity");
        match target {
            IntegrationTarget::SourceTelegram => probe_telegram(snapshot.source_telegram).await,
            IntegrationTarget::SourceSite { site_id } => {
                let Some(site) = snapshot.sites.get(&site_id).cloned() else {
                    return Err(AppError::NotFound(format!(
                        "未找到社区来源站点 `{site_id}`，请刷新页面或先保存配置"
                    )));
                };
                match site {
                    SourceSiteProbeConfig::Pan1(pan1) => probe_pan1(pan1).await,
                }
            }
            IntegrationTarget::NotificationChannel { channel_id } => {
                let Some(channel) = snapshot.notifications.get(&channel_id).cloned() else {
                    return Err(AppError::NotFound(format!(
                        "未找到通知渠道 `{channel_id}`，请刷新页面或先保存配置"
                    )));
                };
                match channel {
                    NotificationProbeConfig::Telegram(tg) => probe_notification_telegram(tg).await,
                    NotificationProbeConfig::Ntfy(ntfy) => probe_notification_ntfy(ntfy).await,
                }
            }
            IntegrationTarget::Tmdb => probe_tmdb(snapshot.tmdb).await,
            IntegrationTarget::Llm => probe_llm(snapshot.llm).await,
            IntegrationTarget::Emby => probe_emby(snapshot.emby).await,
        }
    }
}

async fn probe_pan1(pan1: client::pan1::Client) -> AppResult<IntegrationProbeSuccess> {
    let mut missing = Vec::new();
    if pan1.base_url().trim().is_empty() {
        missing.push("社区地址 (base_url)");
    }
    if !pan1.has_cookie() {
        missing.push("会话 Cookie (cookie)");
    }
    if !missing.is_empty() {
        return Err(AppError::InvalidParameter(format!(
            "未完整配置 123 分享社区（缺少：{}），请先保存配置",
            missing.join("、")
        )));
    }

    let html = pan1
        .probe_homepage_html()
        .await
        .map_err(|err| map_probe_error("123 分享社区", |msg| pan1.redact_sensitive(msg), err))?;

    match parse::parse_logged_in_uid(&html) {
        Some(uid) if uid > 0 => Ok(IntegrationProbeSuccess {
            message: format!("123 分享社区连接正常，Cookie 已登录（uid={uid}）"),
            details: Some(IntegrationProbeDetails::Pan1 { uid }),
        }),
        Some(_) => Err(AppError::Unauthorized(
            "123 分享社区 Cookie 未登录或已失效（首页返回 uid=0）".to_owned(),
        )),
        None => Err(AppError::ExternalService(
            "123 分享社区首页未检测到登录态标记（var uid），请确认社区地址或站点状态".to_owned(),
            false,
        )),
    }
}

async fn probe_tmdb(tmdb: client::tmdb::Client) -> AppResult<IntegrationProbeSuccess> {
    if !tmdb.has_api_key() {
        return Err(AppError::InvalidParameter(
            "未配置 TMDB API Key，请先配置并保存".to_owned(),
        ));
    }

    tmdb.probe_configuration()
        .await
        .map_err(|err| map_probe_error("TMDB", |msg| tmdb.redact_sensitive(msg), err))?;

    Ok(IntegrationProbeSuccess {
        message: "TMDB API 连接正常，API Key 验证通过".to_owned(),
        details: None,
    })
}

async fn probe_llm(cfg: LlmProbeConfig) -> AppResult<IntegrationProbeSuccess> {
    let base_url = cfg.base_url.trim();
    let api_key = cfg.api_key.trim();
    let model = cfg.model.trim();

    let mut missing = Vec::new();
    if base_url.is_empty() {
        missing.push("Base URL");
    }
    if api_key.is_empty() {
        missing.push("API Key");
    }
    if model.is_empty() {
        missing.push("模型名称 (Model)");
    }
    if !missing.is_empty() {
        return Err(AppError::InvalidParameter(format!(
            "未完整配置 LLM（缺少：{}），请先补全并保存配置",
            missing.join("、")
        )));
    }

    let client = client::openai::Client::new(api_key, base_url, model);
    let models = client
        .probe_models()
        .await
        .map_err(|err| map_probe_error("LLM", |msg| client.redact_sensitive(msg), err))?;

    let listed_count = models.len();
    let (model_listed, message) = if models.is_empty() {
        (
            None,
            format!("LLM 接口连接成功，但返回模型列表为空，暂无法校验模型「{model}」"),
        )
    } else if models.iter().any(|item| item == model) {
        (
            Some(true),
            format!("LLM 连接正常，模型「{model}」可用（共发现 {listed_count} 个模型）"),
        )
    } else {
        (
            Some(false),
            format!(
                "LLM 接口认证与连通正常，但返回列表中未包含已配置模型「{model}」（共 {listed_count} 个模型）"
            ),
        )
    };

    Ok(IntegrationProbeSuccess {
        message,
        details: Some(IntegrationProbeDetails::Llm {
            model: model.to_owned(),
            listed_models_count: Some(listed_count),
            model_listed,
        }),
    })
}

async fn probe_emby(cfg: EmbyProbeConfig) -> AppResult<IntegrationProbeSuccess> {
    let server_url = cfg
        .server_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let api_key = cfg
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());

    let mut missing = Vec::new();
    if server_url.is_none() {
        missing.push("Emby 服务地址 (server_url)");
    }
    if api_key.is_none() {
        missing.push("Emby API Key (api_key)");
    }
    if !missing.is_empty() {
        return Err(AppError::InvalidParameter(format!(
            "未完整配置 Emby（缺少：{}），请先补全并保存配置",
            missing.join("、")
        )));
    }

    let (Some(server_url), Some(api_key)) = (server_url, api_key) else {
        unreachable!("validated non-empty server_url and api_key");
    };

    let client = client::emby::Client::with_timeout(server_url, api_key, Duration::from_secs(10));
    let info = client.get_system_info().await.map_err(|err| {
        map_probe_error(
            "Emby",
            |msg| client::sanitize_error_message(msg, &[api_key]),
            err,
        )
    })?;

    let server_name = clean_opt(info.server_name);
    let version = clean_opt(info.version);
    let server_id = clean_opt(info.id);

    let mut parts = Vec::new();
    if let Some(name) = server_name.as_deref() {
        parts.push(name.to_owned());
    }
    if let Some(ver) = version.as_deref() {
        parts.push(format!("v{ver}"));
    }
    let base_msg = if parts.is_empty() {
        "Emby 连接正常".to_owned()
    } else {
        format!("Emby 连接正常（{}）", parts.join(" · "))
    };
    let message = if cfg.enable {
        base_msg
    } else {
        format!("{base_msg}（当前尚未勾选启用增量通知）")
    };

    Ok(IntegrationProbeSuccess {
        message,
        details: Some(IntegrationProbeDetails::Emby {
            server_name,
            version,
            server_id,
            notify_enabled: cfg.enable,
        }),
    })
}

async fn probe_notification_telegram(
    cfg: NotificationTelegramProbeConfig,
) -> AppResult<IntegrationProbeSuccess> {
    let mut missing = Vec::new();
    if cfg.bot_token.trim().is_empty() {
        missing.push("Bot Token");
    }
    if cfg.chat_id == 0 {
        missing.push("目标 Chat ID");
    }
    if !missing.is_empty() {
        return Err(AppError::InvalidParameter(format!(
            "未完整配置 Telegram 通知渠道（缺少：{}），请先配置并保存",
            missing.join("、")
        )));
    }

    let token = cfg.bot_token.trim();
    let api_url = cfg
        .api_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());

    let mut result = probe_telegram(TelegramProbeConfig {
        bot_token: token.to_owned(),
        api_url: api_url.map(str::to_owned),
    })
    .await?;

    let chat = client::telegram::probe_get_chat(token, api_url, cfg.chat_id)
        .await
        .map_err(|err| match err {
            RequestError::BadRequest(msg) | RequestError::NotFound(msg) => {
                let sanitized = client::sanitize_error_message(&msg, &[token]);
                AppError::ExternalService(
                    format!(
                        "Telegram 目标 Chat ID ({}) 不可用或机器人无权访问：{sanitized}",
                        cfg.chat_id
                    ),
                    false,
                )
            }
            other => map_probe_error(
                "Telegram",
                |msg| client::sanitize_error_message(msg, &[token]),
                other,
            ),
        })?;

    let chat_label = clean_opt(chat.title)
        .or_else(|| clean_opt(chat.username).map(|handle| format!("@{handle}")));
    result.message = match chat_label {
        Some(label) => format!(
            "{}，目标会话: {label} (Chat ID: {})",
            result.message, chat.id
        ),
        None => format!("{}，目标 Chat ID: {}", result.message, chat.id),
    };
    Ok(result)
}

// ADR-0004 exception (#239): ntfy lacks a general read-only topic write-permission probe
// endpoint, so connectivity testing sends one low-priority (priority=2) test notification.
async fn probe_notification_ntfy(
    cfg: NotificationNtfyProbeConfig,
) -> AppResult<IntegrationProbeSuccess> {
    let input = NtfyConfigInput {
        server_url: &cfg.server_url,
        topic: &cfg.topic,
        token: &cfg.token,
        username: &cfg.username,
        password: &cfg.password,
        title: None,
        priority: None,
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
        match first {
            NtfyConfigError::InvalidServerUrl(err) => AppError::InvalidParameter(format!(
                "ntfy 服务地址配置无效（{err}），请先修正并保存配置"
            )),
            NtfyConfigError::EmptyTopic => AppError::InvalidParameter(
                "未完整配置 ntfy 通知渠道（缺少：目标主题），请先配置并保存".to_owned(),
            ),
            NtfyConfigError::InvalidTopic(_) => AppError::InvalidParameter(
                "ntfy 目标主题格式非法，不能包含空白字符或 /、?、# 分隔符".to_owned(),
            ),
            NtfyConfigError::Auth(NtfyAuthConfigError::Conflict) => AppError::InvalidParameter(
                "ntfy 鉴权配置冲突：Access Token 与用户名密码不能同时配置".to_owned(),
            ),
            NtfyConfigError::Auth(
                NtfyAuthConfigError::MissingUsername | NtfyAuthConfigError::MissingPassword,
            ) => AppError::InvalidParameter(
                "ntfy 用户名密码鉴权配置不完整：请同时填写用户名和密码".to_owned(),
            ),
            NtfyConfigError::PriorityOutOfRange(priority) => {
                AppError::InvalidParameter(format!("ntfy 推送优先级超出范围（{priority}）"))
            }
        }
    })?;

    let client_auth = crate::notifications::ntfy::to_client_auth(&validated.auth);
    let response = client::ntfy::probe_publish(
        &validated.server_url,
        &client_auth,
        &NtfyPublishRequest {
            topic: validated.topic.clone(),
            message: "BigBrother ntfy 通知渠道连通性测试成功".to_owned(),
            title: Some("BigBrother 测试通知".to_owned()),
            priority: Some(2),
            tags: Vec::new(),
            click: None,
        },
    )
    .await
    .map_err(|err| match err {
        err @ RequestError::Unauthorized => crate::error_conversions::map_ntfy_request_error(err),
        other => map_probe_error(
            "ntfy",
            |msg| client::ntfy::redact_ntfy_secrets(msg, &client_auth),
            other,
        ),
    })?;

    let message_id = clean_opt(response.id);
    let message = match message_id.as_deref() {
        Some(id) => format!(
            "ntfy 测试推送已发送至主题「{}」（消息 ID: {id}）",
            validated.topic
        ),
        None => format!("ntfy 测试推送已发送至主题「{}」", validated.topic),
    };

    Ok(IntegrationProbeSuccess {
        message,
        details: Some(IntegrationProbeDetails::Ntfy {
            server_url: validated.server_url,
            topic: validated.topic,
            message_id,
        }),
    })
}

async fn probe_telegram(cfg: TelegramProbeConfig) -> AppResult<IntegrationProbeSuccess> {
    let token = cfg.bot_token.trim();
    if token.is_empty() {
        return Err(AppError::InvalidParameter(
            "未配置 Telegram Bot Token，请先配置并保存".to_owned(),
        ));
    }

    let api_url = cfg
        .api_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());

    let bot = client::telegram::probe_get_me(token, api_url)
        .await
        .map_err(|err| {
            map_probe_error(
                "Telegram",
                |msg| client::sanitize_error_message(msg, &[token]),
                err,
            )
        })?;

    let username = clean_opt(bot.username);
    let first_name = bot.first_name.trim().to_owned();
    let identity = match username.as_deref() {
        Some(handle) if !first_name.is_empty() => format!("@{handle} / {first_name}"),
        Some(handle) => format!("@{handle}"),
        None if !first_name.is_empty() => first_name.clone(),
        None => format!("id={}", bot.id),
    };

    Ok(IntegrationProbeSuccess {
        message: format!("Telegram 机器人连接正常（{identity}）"),
        details: Some(IntegrationProbeDetails::Telegram {
            bot_id: bot.id,
            username,
            first_name,
        }),
    })
}

fn clean_opt(raw: Option<String>) -> Option<String> {
    raw.map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn map_probe_error(
    label: &str,
    redact: impl FnOnce(&str) -> String,
    err: RequestError,
) -> AppError {
    let sanitized = redact(&err.to_string());
    match err {
        RequestError::Unauthorized => {
            AppError::Unauthorized(format!("{label} 认证失败或凭据无效 (401/403)"))
        }
        RequestError::TooManyRequests => {
            AppError::ExternalService(format!("{label} 上游请求过于频繁 (429)"), true)
        }
        RequestError::ConnectError(_) | RequestError::Timeout(_) => {
            AppError::Network(sanitized, true)
        }
        RequestError::ServerError(_) => AppError::ExternalService(sanitized, true),
        RequestError::BadRequest(_)
        | RequestError::NotFound(_)
        | RequestError::ShareCancelled(_)
        | RequestError::Other(_) => AppError::ExternalService(sanitized, false),
        RequestError::AlreadyExists => AppError::Internal(sanitized),
    }
}

#[cfg(test)]
#[path = "integration_check_tests.rs"]
mod tests;
