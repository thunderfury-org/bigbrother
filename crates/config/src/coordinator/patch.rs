use serde::Deserialize;

use crate::config::{
    AppConfig, DEFAULT_DRIVE_PRIORITY, DEFAULT_OPENLIST_AUTH_SERVER_BASE_URL,
    DEFAULT_PAN1_BASE_URL, DEFAULT_PAN1_REPLY_MESSAGE, DEFAULT_QUARK_TV_AUTH_SERVER_BASE_URL,
    DriveConfig, DriveProviderSettings, EmbyPathMappingConfig, NotificationChannelConfig,
    NotificationProviderKind, NotificationProviderSettings, NtfyNotificationConfig, Pan1SiteConfig,
    Pan115DriveConfig, Pan123DriveConfig, QuarkDriveConfig, SourceSiteConfig,
    SourceSiteProviderKind, SourceSiteSettings, TelegramNotificationConfig, is_valid_instance_id,
};
use bigbrother_domain::{
    drive::DriveProviderKind,
    ntfy::{
        DEFAULT_NTFY_PRIORITY, DEFAULT_NTFY_SERVER_URL, DEFAULT_NTFY_TITLE, MAX_NTFY_PRIORITY,
        MIN_NTFY_PRIORITY, NtfyAuthConfigError, NtfyConfigError, NtfyConfigInput,
        NtfyServerUrlError, NtfyValidationOptions, normalize_ntfy_tags, validate_ntfy_config,
    },
};

use super::{
    ConfigUpdateError, EditableSection,
    validate::{
        FieldValidationError, SecretUpdate, apply_optional_secret_update, apply_secret_update,
        validate_host, validate_http_url, validate_path_value, validate_port,
        validate_strm_path_prefix,
    },
};

const MAX_PAN115_REQUEST_INTERVAL_MS: i64 = 60_000;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DrivesPatch {
    drives: Vec<DrivePatch>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DrivePatch {
    #[serde(default)]
    pub(super) id: Option<String>,
    #[serde(default)]
    name: String,
    provider: DriveProviderKind,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    priority: Option<i32>,
    #[serde(default)]
    remote_path: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: SecretUpdate,
    #[serde(default)]
    auth_server_base_url: Option<String>,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    refresh_token: SecretUpdate,
    #[serde(default)]
    cookie: SecretUpdate,
    #[serde(default)]
    device_id: String,
    #[serde(default)]
    tv_auth_server_base_url: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReorderDrivesPatch {
    pub(super) drive_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SourcesTelegramPatch {
    enabled: bool,
    #[serde(default)]
    bot_token: SecretUpdate,
    user_id: i64,
    #[serde(default)]
    api_url: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceSitesPatch {
    sites: Vec<SourceSitePatch>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SourceSitePatch {
    #[serde(default)]
    pub(super) id: Option<String>,
    #[serde(default)]
    name: String,
    provider: SourceSiteProviderKind,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    cookie: SecretUpdate,
    #[serde(default)]
    reply_message: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SourcesParsersPatch {
    pan115: Pan115ParserPatch,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pan115ParserPatch {
    request_interval_ms: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NotificationsPatch {
    notifications: Vec<NotificationChannelPatch>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NotificationChannelPatch {
    #[serde(default)]
    pub(super) id: Option<String>,
    #[serde(default)]
    name: String,
    provider: NotificationProviderKind,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    use_source_bot: Option<bool>,
    #[serde(default)]
    bot_token: SecretUpdate,
    #[serde(default)]
    chat_id: Option<i64>,
    #[serde(default)]
    api_url: Option<String>,
    #[serde(default)]
    server_url: Option<String>,
    #[serde(default)]
    topic: Option<String>,
    #[serde(default)]
    token: SecretUpdate,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    password: SecretUpdate,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    priority: Option<i64>,
    #[serde(default)]
    tags: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MetadataPatch {
    tmdb: TmdbPatch,
    llm: LlmPatch,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TmdbPatch {
    #[serde(default)]
    api_key: SecretUpdate,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LlmPatch {
    #[serde(default)]
    api_key: SecretUpdate,
    #[serde(default)]
    base_url: String,
    #[serde(default)]
    model: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MediaLocalPatch {
    #[serde(default)]
    local_path: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MediaServerPatch {
    host: String,
    port: i64,
    #[serde(default)]
    advertise_base_url: Option<String>,
    strm_path_prefix: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct EmbyPathMappingPatch {
    local_prefix: String,
    emby_prefix: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct EmbyNotifyPatch {
    enable: bool,
    path_mapping: EmbyPathMappingPatch,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EmbyProxyPatch {
    enable: bool,
    host: String,
    port: i64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct EmbyWebhookPatch {
    enable: bool,
    token: SecretUpdate,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MediaEmbyPatch {
    #[serde(default)]
    server_url: Option<String>,
    #[serde(default)]
    api_key: SecretUpdate,
    #[serde(default)]
    notify: EmbyNotifyPatch,
    proxy: EmbyProxyPatch,
    #[serde(default)]
    webhook: Option<EmbyWebhookPatch>,
}

pub(super) fn parse_patch<T: for<'de> Deserialize<'de>>(
    payload: serde_json::Value,
) -> Result<T, ConfigUpdateError> {
    serde_json::from_value(payload).map_err(|err| {
        ConfigUpdateError::Validation(vec![FieldValidationError {
            field: "_payload".to_owned(),
            message: format!("请求参数格式错误: {err}"),
        }])
    })
}

pub(super) fn apply_section_patch(
    candidate: &mut AppConfig,
    section: EditableSection,
    payload: serde_json::Value,
    errors: &mut Vec<FieldValidationError>,
) -> Result<(), ConfigUpdateError> {
    match section {
        EditableSection::Drives => {
            let patch: DrivesPatch = parse_patch(payload)?;
            let mut seen_ids = std::collections::HashSet::with_capacity(patch.drives.len());
            let mut updated_drives = Vec::with_capacity(patch.drives.len());
            for (idx, item) in patch.drives.into_iter().enumerate() {
                let prefix = format!("drives[{idx}].");
                let id = item.id.as_deref().map(str::trim).unwrap_or("").to_owned();
                if !is_valid_instance_id(&id) {
                    errors.push(FieldValidationError {
                        field: format!("{prefix}id"),
                        message: "网盘 ID 不能为空，须为 1 至 64 位字母/数字/下划线/连字符，且不能为 reorder".to_owned(),
                    });
                } else if !seen_ids.insert(id.clone()) {
                    errors.push(FieldValidationError {
                        field: format!("{prefix}id"),
                        message: format!("网盘 ID `{id}` 重复"),
                    });
                }
                let existing = candidate.drives.iter().find(|drive| drive.id == id);
                if let Some(drive) = build_drive_from_patch(id, item, existing, &prefix, errors) {
                    updated_drives.push(drive);
                }
            }
            if errors.is_empty() {
                candidate.drives = updated_drives;
            }
        }
        EditableSection::SourcesTelegram => {
            let patch: SourcesTelegramPatch = parse_patch(payload)?;
            candidate.sources.telegram.enabled = patch.enabled;
            let secret_ok = apply_secret_update(
                &mut candidate.sources.telegram.bot_token,
                patch.bot_token,
                "bot_token",
                true,
                errors,
            );
            if patch.enabled && secret_ok && candidate.sources.telegram.bot_token.trim().is_empty()
            {
                errors.push(FieldValidationError {
                    field: "bot_token".to_owned(),
                    message: "启用 Telegram 消息来源时 bot_token 不能为空".to_owned(),
                });
            }
            if patch.user_id < 0 {
                errors.push(FieldValidationError {
                    field: "user_id".to_owned(),
                    message: "user_id 必须大于或等于 0".to_owned(),
                });
            } else {
                candidate.sources.telegram.user_id = patch.user_id;
            }
            let raw_api_url = patch.api_url.as_deref().unwrap_or("");
            match validate_http_url(raw_api_url, "api_url", true, false) {
                Ok(url) => candidate.sources.telegram.api_url = url,
                Err(err) => errors.push(err),
            }
        }
        EditableSection::SourcesSites => {
            let patch: SourceSitesPatch = parse_patch(payload)?;
            let mut seen_ids = std::collections::HashSet::with_capacity(patch.sites.len());
            let mut updated_sites = Vec::with_capacity(patch.sites.len());
            for (idx, item) in patch.sites.into_iter().enumerate() {
                let prefix = format!("sites[{idx}].");
                let id = item.id.as_deref().map(str::trim).unwrap_or("").to_owned();
                if !is_valid_instance_id(&id) {
                    errors.push(FieldValidationError {
                        field: format!("{prefix}id"),
                        message: "站点 ID 不能为空，须为 1 至 64 位字母/数字/下划线/连字符，且不能为 reorder".to_owned(),
                    });
                } else if !seen_ids.insert(id.clone()) {
                    errors.push(FieldValidationError {
                        field: format!("{prefix}id"),
                        message: format!("站点 ID `{id}` 重复"),
                    });
                }
                let existing = candidate.sources.sites.iter().find(|site| site.id == id);
                if let Some(site) =
                    build_source_site_from_patch(id, item, existing, &prefix, errors)
                {
                    updated_sites.push(site);
                }
            }
            if errors.is_empty() {
                candidate.sources.sites = updated_sites;
            }
        }
        EditableSection::SourcesParsers => {
            let patch: SourcesParsersPatch = parse_patch(payload)?;
            let interval = patch.pan115.request_interval_ms;
            if !(0..=MAX_PAN115_REQUEST_INTERVAL_MS).contains(&interval) {
                errors.push(FieldValidationError {
                    field: "pan115.request_interval_ms".to_owned(),
                    message: format!(
                        "请求间隔必须在 0 到 {MAX_PAN115_REQUEST_INTERVAL_MS} 毫秒之间"
                    ),
                });
            } else {
                candidate.sources.parsers.pan115.request_interval_ms = interval as u64;
            }
        }
        EditableSection::Notifications => {
            let patch: NotificationsPatch = parse_patch(payload)?;
            let mut seen_ids = std::collections::HashSet::with_capacity(patch.notifications.len());
            let mut updated_channels = Vec::with_capacity(patch.notifications.len());
            for (idx, item) in patch.notifications.into_iter().enumerate() {
                let prefix = format!("notifications[{idx}].");
                let id = item.id.as_deref().map(str::trim).unwrap_or("").to_owned();
                if !is_valid_instance_id(&id) {
                    errors.push(FieldValidationError {
                        field: format!("{prefix}id"),
                        message: "渠道 ID 不能为空，须为 1 至 64 位字母/数字/下划线/连字符，且不能为 reorder".to_owned(),
                    });
                } else if !seen_ids.insert(id.clone()) {
                    errors.push(FieldValidationError {
                        field: format!("{prefix}id"),
                        message: format!("渠道 ID `{id}` 重复"),
                    });
                }
                let existing = candidate.notifications.iter().find(|ch| ch.id == id);
                if let Some(ch) = build_notification_from_patch(id, item, existing, &prefix, errors)
                {
                    updated_channels.push(ch);
                }
            }
            if errors.is_empty() {
                candidate.notifications = updated_channels;
            }
        }
        EditableSection::Metadata => {
            let patch: MetadataPatch = parse_patch(payload)?;
            apply_secret_update(
                &mut candidate.metadata.tmdb.api_key,
                patch.tmdb.api_key,
                "tmdb.api_key",
                true,
                errors,
            );
            apply_secret_update(
                &mut candidate.metadata.llm.api_key,
                patch.llm.api_key,
                "llm.api_key",
                true,
                errors,
            );
            match validate_http_url(&patch.llm.base_url, "llm.base_url", true, true) {
                Ok(Some(url)) => candidate.metadata.llm.base_url = url,
                Ok(None) => candidate.metadata.llm.base_url.clear(),
                Err(err) => errors.push(err),
            }
            candidate.metadata.llm.model = patch.llm.model.trim().to_owned();
        }
        EditableSection::MediaLocal => {
            let patch: MediaLocalPatch = parse_patch(payload)?;
            match validate_path_value(&patch.local_path, "local_path") {
                Ok(val) => candidate.media.local_path = val,
                Err(err) => errors.push(err),
            }
        }
        EditableSection::MediaServer => {
            let patch: MediaServerPatch = parse_patch(payload)?;
            match validate_host(&patch.host, "host") {
                Ok(host) => candidate.media.server.host = Some(host),
                Err(err) => errors.push(err),
            }
            match validate_port(patch.port, "port") {
                Ok(port) => candidate.media.server.port = Some(port),
                Err(err) => errors.push(err),
            }
            let raw_adv = patch.advertise_base_url.as_deref().unwrap_or("");
            match validate_http_url(raw_adv, "advertise_base_url", true, true) {
                Ok(url) => candidate.media.server.advertise_base_url = url,
                Err(err) => errors.push(err),
            }
            match validate_strm_path_prefix(&patch.strm_path_prefix, "strm_path_prefix") {
                Ok(prefix) => candidate.media.server.strm_path_prefix = Some(prefix),
                Err(err) => errors.push(err),
            }
        }
        EditableSection::MediaEmby => {
            let patch: MediaEmbyPatch = parse_patch(payload)?;
            let needs_server_url = patch.notify.enable || patch.proxy.enable;
            let raw_server_url = patch.server_url.as_deref().unwrap_or("");
            match validate_http_url(raw_server_url, "server_url", !needs_server_url, true) {
                Ok(url) => candidate.media.emby.server_url = url,
                Err(err) => errors.push(err),
            }
            let secret_ok = apply_optional_secret_update(
                &mut candidate.media.emby.api_key,
                patch.api_key,
                "api_key",
                errors,
            );
            if patch.notify.enable && secret_ok && candidate.media.emby.get_api_key().is_none() {
                errors.push(FieldValidationError {
                    field: "api_key".to_owned(),
                    message: "启用 Emby 通知时 api_key 不能为空".to_owned(),
                });
            }
            candidate.media.emby.notify.enable = patch.notify.enable;
            candidate.media.emby.notify.path_mapping = EmbyPathMappingConfig {
                local_prefix: patch.notify.path_mapping.local_prefix.trim().to_owned(),
                emby_prefix: patch.notify.path_mapping.emby_prefix.trim().to_owned(),
            };
            candidate.media.emby.proxy.enable = patch.proxy.enable;
            match validate_host(&patch.proxy.host, "proxy.host") {
                Ok(host) => candidate.media.emby.proxy.host = Some(host),
                Err(err) => errors.push(err),
            }
            match validate_port(patch.proxy.port, "proxy.port") {
                Ok(port) => candidate.media.emby.proxy.port = Some(port),
                Err(err) => errors.push(err),
            }
            if let Some(webhook_patch) = patch.webhook {
                candidate.media.emby.webhook.enable = webhook_patch.enable;
                apply_optional_secret_update(
                    &mut candidate.media.emby.webhook.token,
                    webhook_patch.token,
                    "webhook.token",
                    errors,
                );
            }
        }
    }

    Ok(())
}

pub(super) fn build_drive_from_patch(
    id: String,
    patch: DrivePatch,
    existing: Option<&DriveConfig>,
    field_prefix: &str,
    errors: &mut Vec<FieldValidationError>,
) -> Option<DriveConfig> {
    let start_errors = errors.len();
    let enabled = patch
        .enabled
        .unwrap_or_else(|| existing.map(|d| d.enabled).unwrap_or(true));
    let priority = patch.priority.unwrap_or_else(|| {
        existing
            .map(|d| d.priority)
            .unwrap_or(DEFAULT_DRIVE_PRIORITY)
    });
    let name = {
        let trimmed = patch.name.trim();
        if trimmed.is_empty() {
            id.clone()
        } else {
            trimmed.to_owned()
        }
    };

    let remote_field = format!("{field_prefix}remote_path");
    let remote_path = match validate_path_value(&patch.remote_path, &remote_field) {
        Ok(val) => {
            if enabled && val.is_empty() {
                errors.push(FieldValidationError {
                    field: remote_field,
                    message: "启用网盘时 remote_path 不能为空".to_owned(),
                });
            } else if !val.is_empty() && !val.starts_with('/') {
                errors.push(FieldValidationError {
                    field: remote_field,
                    message: "remote_path 必须以 '/' 开头".to_owned(),
                });
            }
            val
        }
        Err(err) => {
            errors.push(err);
            String::new()
        }
    };

    let settings = match patch.provider {
        DriveProviderKind::Pan123 => {
            let prev = existing.and_then(|d| d.pan123());
            let mut password = prev.map(|p| p.password.clone()).unwrap_or_default();
            apply_secret_update(
                &mut password,
                patch.password,
                &format!("{field_prefix}password"),
                false,
                errors,
            );
            let auth_field = format!("{field_prefix}auth_server_base_url");
            let auth_server_base_url = match patch.auth_server_base_url {
                Some(raw) => match validate_http_url(&raw, &auth_field, false, true) {
                    Ok(Some(url)) => url,
                    Ok(None) => String::new(),
                    Err(err) => {
                        errors.push(err);
                        String::new()
                    }
                },
                None => prev
                    .map(|p| p.auth_server_base_url.clone())
                    .unwrap_or_else(|| DEFAULT_OPENLIST_AUTH_SERVER_BASE_URL.to_owned()),
            };
            DriveProviderSettings::Pan123(Pan123DriveConfig {
                username: patch.username.trim().to_owned(),
                password,
                auth_server_base_url,
            })
        }
        DriveProviderKind::Pan115 => {
            let prev = existing.and_then(|d| match &d.settings {
                DriveProviderSettings::Pan115(cfg) => Some(cfg),
                _ => None,
            });
            let mut refresh_token = prev.map(|p| p.refresh_token.clone()).unwrap_or_default();
            apply_secret_update(
                &mut refresh_token,
                patch.refresh_token,
                &format!("{field_prefix}refresh_token"),
                true,
                errors,
            );
            let mut cookie = prev.map(|p| p.cookie.clone()).unwrap_or_default();
            apply_secret_update(
                &mut cookie,
                patch.cookie,
                &format!("{field_prefix}cookie"),
                true,
                errors,
            );
            DriveProviderSettings::Pan115(Pan115DriveConfig {
                client_id: patch.client_id.trim().to_owned(),
                refresh_token,
                cookie,
            })
        }
        DriveProviderKind::Quark => {
            let prev = existing.and_then(|d| d.quark());
            let mut cookie = prev.map(|p| p.cookie.clone()).unwrap_or_default();
            apply_secret_update(
                &mut cookie,
                patch.cookie,
                &format!("{field_prefix}cookie"),
                true,
                errors,
            );
            let mut refresh_token = prev.map(|p| p.refresh_token.clone()).unwrap_or_default();
            apply_secret_update(
                &mut refresh_token,
                patch.refresh_token,
                &format!("{field_prefix}refresh_token"),
                true,
                errors,
            );
            let tv_auth_field = format!("{field_prefix}tv_auth_server_base_url");
            let tv_auth_server_base_url = match patch.tv_auth_server_base_url {
                Some(raw) => match validate_http_url(&raw, &tv_auth_field, false, true) {
                    Ok(Some(url)) => url,
                    Ok(None) => DEFAULT_QUARK_TV_AUTH_SERVER_BASE_URL.to_owned(),
                    Err(err) => {
                        errors.push(err);
                        String::new()
                    }
                },
                None => prev
                    .map(|p| p.tv_auth_server_base_url.clone())
                    .unwrap_or_else(|| DEFAULT_QUARK_TV_AUTH_SERVER_BASE_URL.to_owned()),
            };
            DriveProviderSettings::Quark(QuarkDriveConfig {
                cookie,
                refresh_token,
                device_id: patch.device_id.trim().to_owned(),
                tv_auth_server_base_url,
            })
        }
    };

    if errors.len() > start_errors {
        None
    } else {
        Some(DriveConfig {
            id,
            name,
            provider: patch.provider,
            enabled,
            priority,
            remote_path,
            settings,
        })
    }
}

pub(super) fn build_source_site_from_patch(
    id: String,
    patch: SourceSitePatch,
    existing: Option<&SourceSiteConfig>,
    field_prefix: &str,
    errors: &mut Vec<FieldValidationError>,
) -> Option<SourceSiteConfig> {
    let start_errors = errors.len();
    let enabled = patch
        .enabled
        .unwrap_or_else(|| existing.map(|s| s.enabled).unwrap_or(true));
    let name = {
        let trimmed = patch.name.trim();
        if trimmed.is_empty() {
            id.clone()
        } else {
            trimmed.to_owned()
        }
    };

    let settings = match patch.provider {
        SourceSiteProviderKind::Pan1 => {
            let prev = existing.and_then(|s| s.pan1());
            let base_field = format!("{field_prefix}base_url");
            let base_url = match patch.base_url {
                Some(raw) => match validate_http_url(&raw, &base_field, false, true) {
                    Ok(Some(url)) => url,
                    Ok(None) => String::new(),
                    Err(err) => {
                        errors.push(err);
                        String::new()
                    }
                },
                None => prev
                    .map(|p| p.base_url.clone())
                    .unwrap_or_else(|| DEFAULT_PAN1_BASE_URL.to_owned()),
            };
            let mut cookie = prev.map(|p| p.cookie.clone()).unwrap_or_default();
            apply_secret_update(
                &mut cookie,
                patch.cookie,
                &format!("{field_prefix}cookie"),
                true,
                errors,
            );
            let reply_message = match patch.reply_message {
                Some(raw) => raw.trim().to_owned(),
                None => prev
                    .map(|p| p.reply_message.clone())
                    .unwrap_or_else(|| DEFAULT_PAN1_REPLY_MESSAGE.to_owned()),
            };
            SourceSiteSettings::Pan1(Pan1SiteConfig {
                base_url,
                cookie,
                reply_message,
            })
        }
    };

    if errors.len() > start_errors {
        None
    } else {
        Some(SourceSiteConfig {
            id,
            name,
            provider: patch.provider,
            enabled,
            settings,
        })
    }
}

pub(super) fn build_notification_from_patch(
    id: String,
    patch: NotificationChannelPatch,
    existing: Option<&NotificationChannelConfig>,
    field_prefix: &str,
    errors: &mut Vec<FieldValidationError>,
) -> Option<NotificationChannelConfig> {
    let start_errors = errors.len();
    let enabled = patch
        .enabled
        .unwrap_or_else(|| existing.map(|c| c.enabled).unwrap_or(true));
    let name = {
        let trimmed = patch.name.trim();
        if trimmed.is_empty() {
            id.clone()
        } else {
            trimmed.to_owned()
        }
    };

    let settings = match patch.provider {
        NotificationProviderKind::Telegram => {
            let prev = existing.and_then(|c| c.telegram());
            let use_source_bot = patch
                .use_source_bot
                .unwrap_or_else(|| prev.map(|p| p.use_source_bot).unwrap_or(false));
            let mut bot_token = prev.map(|p| p.bot_token.clone()).unwrap_or_default();
            let secret_ok = apply_secret_update(
                &mut bot_token,
                patch.bot_token,
                &format!("{field_prefix}bot_token"),
                true,
                errors,
            );
            let chat_id = patch
                .chat_id
                .unwrap_or_else(|| prev.map(|p| p.chat_id).unwrap_or(0));
            let api_field = format!("{field_prefix}api_url");
            let raw_api_url = patch.api_url.as_deref().unwrap_or("");
            let api_url = match validate_http_url(raw_api_url, &api_field, true, false) {
                Ok(url) => url,
                Err(err) => {
                    errors.push(err);
                    None
                }
            };
            if enabled && !use_source_bot {
                if secret_ok && bot_token.trim().is_empty() {
                    errors.push(FieldValidationError {
                        field: format!("{field_prefix}bot_token"),
                        message: "启用独立 Telegram 通知渠道时 bot_token 不能为空".to_owned(),
                    });
                }
                if chat_id == 0 {
                    errors.push(FieldValidationError {
                        field: format!("{field_prefix}chat_id"),
                        message: "启用独立 Telegram 通知渠道时 chat_id 不能为 0".to_owned(),
                    });
                }
            }
            NotificationProviderSettings::Telegram(TelegramNotificationConfig {
                use_source_bot,
                bot_token,
                chat_id,
                api_url,
            })
        }
        NotificationProviderKind::Ntfy => {
            let prev = existing.and_then(|c| c.ntfy());
            let server_url_field = format!("{field_prefix}server_url");
            let topic_field = format!("{field_prefix}topic");
            let server_url_raw = patch.server_url.as_deref().unwrap_or_else(|| {
                prev.map(|p| p.server_url.as_str())
                    .unwrap_or(DEFAULT_NTFY_SERVER_URL)
            });
            let topic_raw = patch
                .topic
                .as_deref()
                .unwrap_or_else(|| prev.map(|p| p.topic.as_str()).unwrap_or(""));
            let mut token = prev.map(|p| p.token.clone()).unwrap_or_default();
            let token_ok = apply_secret_update(
                &mut token,
                patch.token,
                &format!("{field_prefix}token"),
                true,
                errors,
            );
            let username = match patch.username {
                Some(raw) => raw.trim().to_owned(),
                None => prev.map(|p| p.username.clone()).unwrap_or_default(),
            };
            let mut password = prev.map(|p| p.password.clone()).unwrap_or_default();
            let password_ok = apply_secret_update(
                &mut password,
                patch.password,
                &format!("{field_prefix}password"),
                false,
                errors,
            );
            let title_raw = patch.title.as_deref().unwrap_or_else(|| {
                prev.map(|p| p.effective_title())
                    .unwrap_or(DEFAULT_NTFY_TITLE)
            });
            let priority_raw = patch.priority.unwrap_or_else(|| {
                prev.map(|p| i64::from(p.priority))
                    .unwrap_or(i64::from(DEFAULT_NTFY_PRIORITY))
            });
            let tags = match patch.tags {
                Some(raw) => normalize_ntfy_tags(raw),
                None => prev.map(|p| p.tags.clone()).unwrap_or_default(),
            };

            let input = NtfyConfigInput {
                server_url: server_url_raw,
                topic: topic_raw,
                token: &token,
                username: &username,
                password: &password,
                title: Some(title_raw),
                priority: Some(priority_raw),
            };
            let options = NtfyValidationOptions {
                default_empty_server_url: true,
                require_topic: enabled,
                validate_auth: token_ok && password_ok,
            };

            let (server_url, topic, title, priority) = match validate_ntfy_config(&input, options) {
                Ok(validated) => (
                    validated.server_url,
                    validated.topic,
                    validated.title,
                    validated.priority.unwrap_or(DEFAULT_NTFY_PRIORITY),
                ),
                Err(validation_errors) => {
                    for err in validation_errors {
                        match err {
                            NtfyConfigError::InvalidServerUrl(url_err) => {
                                let message = match url_err {
                                    NtfyServerUrlError::Empty => {
                                        format!("{server_url_field} 不能为空")
                                    }
                                    NtfyServerUrlError::Malformed(detail) => {
                                        format!("{server_url_field} 不是合法 URL: {detail}")
                                    }
                                    NtfyServerUrlError::UnsupportedScheme => {
                                        format!("{server_url_field} 仅支持 http 或 https 协议")
                                    }
                                    NtfyServerUrlError::MissingHost => {
                                        format!("{server_url_field} 必须包含有效主机名")
                                    }
                                };
                                errors.push(FieldValidationError {
                                    field: server_url_field.clone(),
                                    message,
                                });
                            }
                            NtfyConfigError::EmptyTopic => {
                                errors.push(FieldValidationError {
                                    field: topic_field.clone(),
                                    message: "启用 ntfy 通知渠道时目标主题不能为空".to_owned(),
                                });
                            }
                            NtfyConfigError::InvalidTopic(_) => {
                                errors.push(FieldValidationError {
                                    field: topic_field.clone(),
                                    message: "目标主题不能包含空白字符或 /、?、# 分隔符".to_owned(),
                                });
                            }
                            NtfyConfigError::Auth(NtfyAuthConfigError::Conflict) => {
                                errors.push(FieldValidationError {
                                    field: format!("{field_prefix}token"),
                                    message:
                                        "Access Token 与用户名密码不能同时配置，请先清除另一种鉴权凭据"
                                            .to_owned(),
                                });
                            }
                            NtfyConfigError::Auth(NtfyAuthConfigError::MissingPassword) => {
                                errors.push(FieldValidationError {
                                    field: format!("{field_prefix}password"),
                                    message: "使用用户名密码鉴权时密码不能为空".to_owned(),
                                });
                            }
                            NtfyConfigError::Auth(NtfyAuthConfigError::MissingUsername) => {
                                errors.push(FieldValidationError {
                                    field: format!("{field_prefix}username"),
                                    message: "使用用户名密码鉴权时用户名不能为空".to_owned(),
                                });
                            }
                            NtfyConfigError::PriorityOutOfRange(_) => {
                                errors.push(FieldValidationError {
                                    field: format!("{field_prefix}priority"),
                                    message: format!(
                                        "推送优先级必须在 {MIN_NTFY_PRIORITY} 到 {MAX_NTFY_PRIORITY} 之间"
                                    ),
                                });
                            }
                        }
                    }
                    (
                        String::new(),
                        topic_raw.trim().to_owned(),
                        DEFAULT_NTFY_TITLE.to_owned(),
                        DEFAULT_NTFY_PRIORITY,
                    )
                }
            };
            NotificationProviderSettings::Ntfy(NtfyNotificationConfig {
                server_url,
                topic,
                token,
                username,
                password,
                title,
                priority,
                tags,
            })
        }
    };

    if errors.len() > start_errors {
        None
    } else {
        Some(NotificationChannelConfig {
            id,
            name,
            provider: patch.provider,
            enabled,
            settings,
        })
    }
}
