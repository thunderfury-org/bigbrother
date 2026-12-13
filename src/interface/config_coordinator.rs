use std::{
    fs,
    io::Write,
    net::IpAddr,
    path::{Path, PathBuf},
    sync::{
        Arc, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::{
    error::{AppError, AppResult},
    interface::cli::config::{AppConfig, EmbyPathMappingConfig},
};

const READONLY_SECTIONS: &[&str] = &["console"];
const MAX_PAN115_REQUEST_INTERVAL_MS: i64 = 60_000;
static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SecretStatus {
    pub configured: bool,
    pub preview: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(crate) enum SecretUpdate {
    #[default]
    Keep,
    Set {
        value: String,
    },
    Clear,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct FieldValidationError {
    pub field: String,
    pub message: String,
}

#[derive(Debug)]
pub(crate) enum ConfigUpdateError {
    ReadOnlySection(String),
    UnknownSection(String),
    Validation(Vec<FieldValidationError>),
    App(AppError),
}

impl From<AppError> for ConfigUpdateError {
    fn from(value: AppError) -> Self {
        Self::App(value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EditableSection {
    Pan123,
    Pan115,
    Pan1,
    Tmdb,
    Openai,
    Telegram,
    Library,
    Emby,
    MediaServer,
    EmbyProxy,
}

#[async_trait::async_trait]
pub(crate) trait ConfigReloadHandler: Send + Sync {
    async fn on_section_updated(
        &self,
        section: EditableSection,
        previous: &AppConfig,
        current: &AppConfig,
    );
}

impl EditableSection {
    fn parse(raw: &str) -> Result<Self, ConfigUpdateError> {
        match raw {
            "console" => Err(ConfigUpdateError::ReadOnlySection(raw.to_owned())),
            "pan123" => Ok(Self::Pan123),
            "pan115" => Ok(Self::Pan115),
            "pan1" => Ok(Self::Pan1),
            "tmdb" => Ok(Self::Tmdb),
            "openai" => Ok(Self::Openai),
            "telegram" => Ok(Self::Telegram),
            "library" => Ok(Self::Library),
            "emby" => Ok(Self::Emby),
            "media_server" => Ok(Self::MediaServer),
            "emby_proxy" => Ok(Self::EmbyProxy),
            _ => Err(ConfigUpdateError::UnknownSection(raw.to_owned())),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ConfigView {
    pub config_path: String,
    pub pending_restart_sections: Vec<String>,
    pub readonly_sections: Vec<String>,
    pub sections: ConfigSectionsView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ConfigSectionsView {
    pub pan123: Pan123ConfigView,
    pub pan115: Pan115ConfigView,
    pub pan1: Pan1ConfigView,
    pub tmdb: TmdbConfigView,
    pub openai: OpenaiConfigView,
    pub telegram: TelegramConfigView,
    pub library: LibraryConfigView,
    pub emby: EmbyConfigView,
    pub media_server: MediaServerConfigView,
    pub emby_proxy: EmbyProxyConfigView,
    pub console: ConsoleConfigView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Pan123ConfigView {
    pub username: String,
    pub password: SecretStatus,
    pub auth_server_base_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Pan115ConfigView {
    pub request_interval_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Pan1ConfigView {
    pub base_url: String,
    pub cookie: SecretStatus,
    pub reply_message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct TmdbConfigView {
    pub api_key: SecretStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct OpenaiConfigView {
    pub api_key: SecretStatus,
    pub base_url: String,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct TelegramConfigView {
    pub bot_token: SecretStatus,
    pub user_id: i64,
    pub api_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct LibraryConfigView {
    pub remote_path: String,
    pub local_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct EmbyConfigView {
    pub enable: bool,
    pub server_url: Option<String>,
    pub api_key: SecretStatus,
    pub path_mapping: EmbyPathMappingConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct MediaServerConfigView {
    pub host: String,
    pub port: u16,
    pub advertise_base_url: Option<String>,
    pub effective_advertise_base_url: String,
    pub strm_path_prefix: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct EmbyProxyConfigView {
    pub enable: bool,
    pub host: String,
    pub port: u16,
    pub upstream_base_url: Option<String>,
    pub api_key: SecretStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ConsoleConfigView {
    pub enable: bool,
    pub host: String,
    pub port: u16,
    pub readonly: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pan123Patch {
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: SecretUpdate,
    auth_server_base_url: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pan115Patch {
    request_interval_ms: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pan1Patch {
    base_url: String,
    #[serde(default)]
    cookie: SecretUpdate,
    #[serde(default)]
    reply_message: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TmdbPatch {
    #[serde(default)]
    api_key: SecretUpdate,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenaiPatch {
    #[serde(default)]
    api_key: SecretUpdate,
    #[serde(default)]
    base_url: String,
    #[serde(default)]
    model: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TelegramPatch {
    #[serde(default)]
    bot_token: SecretUpdate,
    user_id: i64,
    #[serde(default)]
    api_url: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LibraryPatch {
    #[serde(default)]
    remote_path: String,
    #[serde(default)]
    local_path: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct EmbyPathMappingPatch {
    local_prefix: String,
    emby_prefix: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EmbyPatch {
    enable: bool,
    #[serde(default)]
    server_url: Option<String>,
    #[serde(default)]
    api_key: SecretUpdate,
    #[serde(default)]
    path_mapping: EmbyPathMappingPatch,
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

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EmbyProxyPatch {
    enable: bool,
    host: String,
    port: i64,
    #[serde(default)]
    upstream_base_url: Option<String>,
    #[serde(default)]
    api_key: SecretUpdate,
}

#[derive(Clone)]
pub(crate) struct ConfigCoordinator {
    config_path: PathBuf,
    startup_snapshot: AppConfig,
    current: Arc<RwLock<AppConfig>>,
    write_lock: Arc<Mutex<()>>,
    reload_handlers: Vec<Arc<dyn ConfigReloadHandler>>,
}

impl ConfigCoordinator {
    pub(crate) fn new(config_path: PathBuf, startup_snapshot: AppConfig) -> Self {
        Self {
            config_path,
            current: Arc::new(RwLock::new(startup_snapshot.clone())),
            startup_snapshot,
            write_lock: Arc::new(Mutex::new(())),
            reload_handlers: Vec::new(),
        }
    }

    pub(crate) fn with_reload_handler(mut self, handler: Arc<dyn ConfigReloadHandler>) -> Self {
        self.reload_handlers.push(handler);
        self
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn current_config(&self) -> AppConfig {
        self.current
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub(crate) fn read_view(&self) -> AppResult<ConfigView> {
        let disk_config = self.load_from_disk()?;
        Ok(self.build_view(&disk_config))
    }

    pub(crate) async fn update_section(
        &self,
        section: &str,
        payload: serde_json::Value,
    ) -> Result<ConfigView, ConfigUpdateError> {
        let parsed_section = EditableSection::parse(section)?;

        let _guard = self.write_lock.lock().await;
        let mut candidate = self.load_from_disk()?;
        let mut errors = Vec::new();

        apply_section_patch(&mut candidate, parsed_section, payload, &mut errors)?;
        if !errors.is_empty() {
            return Err(ConfigUpdateError::Validation(errors));
        }

        let config_path = self.config_path.clone();
        let to_write = candidate.clone();
        tokio::task::spawn_blocking(move || atomic_write_yaml(&config_path, &to_write))
            .await
            .map_err(|err| {
                ConfigUpdateError::App(AppError::Internal(format!(
                    "failed to join config write task: {err}"
                )))
            })??;

        let previous_runtime = {
            let mut guard = self
                .current
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            std::mem::replace(&mut *guard, candidate.clone())
        };

        for handler in &self.reload_handlers {
            handler
                .on_section_updated(parsed_section, &previous_runtime, &candidate)
                .await;
        }

        Ok(self.build_view(&candidate))
    }

    fn load_from_disk(&self) -> AppResult<AppConfig> {
        if !self.config_path.exists() {
            return Ok(AppConfig::default());
        }
        let raw = fs::read_to_string(&self.config_path)?;
        serde_yaml::from_str(&raw).map_err(|err| {
            AppError::InvalidParameter(format!(
                "parse config file {} error, {err}",
                self.config_path.display()
            ))
        })
    }

    fn build_view(&self, config: &AppConfig) -> ConfigView {
        ConfigView {
            config_path: self.config_path.display().to_string(),
            pending_restart_sections: self.pending_restart_sections(config),
            readonly_sections: READONLY_SECTIONS.iter().map(|s| (*s).to_owned()).collect(),
            sections: ConfigSectionsView {
                pan123: Pan123ConfigView {
                    username: config.pan123.username.clone(),
                    password: mask_password(&config.pan123.password),
                    auth_server_base_url: config.pan123.auth_server_base_url.clone(),
                },
                pan115: Pan115ConfigView {
                    request_interval_ms: config.pan115.request_interval_ms,
                },
                pan1: Pan1ConfigView {
                    base_url: config.pan1.base_url.clone(),
                    cookie: mask_secret(&config.pan1.cookie),
                    reply_message: config.pan1.reply_message.clone(),
                },
                tmdb: TmdbConfigView {
                    api_key: mask_secret(&config.tmdb.api_key),
                },
                openai: OpenaiConfigView {
                    api_key: mask_secret(&config.openai.api_key),
                    base_url: config.openai.base_url.clone(),
                    model: config.openai.model.clone(),
                },
                telegram: TelegramConfigView {
                    bot_token: mask_secret(&config.telegram.bot_token),
                    user_id: config.telegram.user_id,
                    api_url: config.telegram.get_api_url().map(str::to_owned),
                },
                library: LibraryConfigView {
                    remote_path: config.library.remote_path.clone(),
                    local_path: config.library.local_path.clone(),
                },
                emby: EmbyConfigView {
                    enable: config.emby.is_enabled(),
                    server_url: config.emby.get_server_url(),
                    api_key: mask_secret(config.emby.get_api_key().unwrap_or("")),
                    path_mapping: config.emby.path_mapping.clone(),
                },
                media_server: MediaServerConfigView {
                    host: config.media_server.get_host().to_owned(),
                    port: config.media_server.get_port(),
                    advertise_base_url: config.media_server.get_custom_advertise_base_url(),
                    effective_advertise_base_url: config.media_server.get_advertise_base_url(),
                    strm_path_prefix: config.media_server.get_strm_path_prefix().to_owned(),
                },
                emby_proxy: EmbyProxyConfigView {
                    enable: config.emby_proxy.is_enabled(),
                    host: config.emby_proxy.get_host().to_owned(),
                    port: config.emby_proxy.get_port(),
                    upstream_base_url: config.emby_proxy.get_upstream_base_url(),
                    api_key: mask_secret(config.emby_proxy.get_api_key().unwrap_or("")),
                },
                console: ConsoleConfigView {
                    enable: config.console.is_enabled(),
                    host: config.console.get_host().to_owned(),
                    port: config.console.get_port(),
                    readonly: true,
                },
            },
        }
    }

    fn pending_restart_sections(&self, current: &AppConfig) -> Vec<String> {
        let mut pending = Vec::new();
        if media_server_restart_key(&self.startup_snapshot) != media_server_restart_key(current) {
            pending.push("media_server".to_owned());
        }
        if emby_proxy_restart_key(&self.startup_snapshot) != emby_proxy_restart_key(current) {
            pending.push("emby_proxy".to_owned());
        }
        if console_restart_key(&self.startup_snapshot) != console_restart_key(current) {
            pending.push("console".to_owned());
        }
        pending
    }
}

fn media_server_restart_key(config: &AppConfig) -> (String, u16, String, String) {
    let ms = &config.media_server;
    (
        ms.get_host().to_owned(),
        ms.get_port(),
        ms.get_advertise_base_url(),
        ms.get_strm_path_prefix().to_owned(),
    )
}

fn emby_proxy_restart_key(
    config: &AppConfig,
) -> (bool, String, u16, Option<String>, Option<String>) {
    let ep = &config.emby_proxy;
    (
        ep.is_enabled(),
        ep.get_host().to_owned(),
        ep.get_port(),
        ep.get_upstream_base_url(),
        ep.get_api_key().map(str::to_owned),
    )
}

fn console_restart_key(config: &AppConfig) -> (bool, String, u16) {
    let console = &config.console;
    (
        console.is_enabled(),
        console.get_host().to_owned(),
        console.get_port(),
    )
}

fn parse_patch<T: for<'de> Deserialize<'de>>(
    payload: serde_json::Value,
) -> Result<T, ConfigUpdateError> {
    serde_json::from_value(payload).map_err(|err| {
        ConfigUpdateError::Validation(vec![FieldValidationError {
            field: "_payload".to_owned(),
            message: format!("请求参数格式错误: {err}"),
        }])
    })
}

fn apply_section_patch(
    candidate: &mut AppConfig,
    section: EditableSection,
    payload: serde_json::Value,
    errors: &mut Vec<FieldValidationError>,
) -> Result<(), ConfigUpdateError> {
    match section {
        EditableSection::Pan123 => {
            let patch: Pan123Patch = parse_patch(payload)?;
            candidate.pan123.username = patch.username.trim().to_owned();
            apply_secret_update(
                &mut candidate.pan123.password,
                patch.password,
                "password",
                false,
                errors,
            );
            match validate_http_url(
                &patch.auth_server_base_url,
                "auth_server_base_url",
                false,
                true,
            ) {
                Ok(Some(url)) => candidate.pan123.auth_server_base_url = url,
                Ok(None) => {}
                Err(err) => errors.push(err),
            }
        }
        EditableSection::Pan115 => {
            let patch: Pan115Patch = parse_patch(payload)?;
            if !(0..=MAX_PAN115_REQUEST_INTERVAL_MS).contains(&patch.request_interval_ms) {
                errors.push(FieldValidationError {
                    field: "request_interval_ms".to_owned(),
                    message: format!(
                        "请求间隔必须在 0 到 {MAX_PAN115_REQUEST_INTERVAL_MS} 毫秒之间"
                    ),
                });
            } else {
                candidate.pan115.request_interval_ms = patch.request_interval_ms as u64;
            }
        }
        EditableSection::Pan1 => {
            let patch: Pan1Patch = parse_patch(payload)?;
            match validate_http_url(&patch.base_url, "base_url", false, true) {
                Ok(Some(url)) => candidate.pan1.base_url = url,
                Ok(None) => {}
                Err(err) => errors.push(err),
            }
            apply_secret_update(
                &mut candidate.pan1.cookie,
                patch.cookie,
                "cookie",
                true,
                errors,
            );
            candidate.pan1.reply_message = patch.reply_message.trim().to_owned();
        }
        EditableSection::Tmdb => {
            let patch: TmdbPatch = parse_patch(payload)?;
            apply_secret_update(
                &mut candidate.tmdb.api_key,
                patch.api_key,
                "api_key",
                true,
                errors,
            );
        }
        EditableSection::Openai => {
            let patch: OpenaiPatch = parse_patch(payload)?;
            apply_secret_update(
                &mut candidate.openai.api_key,
                patch.api_key,
                "api_key",
                true,
                errors,
            );
            match validate_http_url(&patch.base_url, "base_url", true, true) {
                Ok(Some(url)) => candidate.openai.base_url = url,
                Ok(None) => candidate.openai.base_url.clear(),
                Err(err) => errors.push(err),
            }
            candidate.openai.model = patch.model.trim().to_owned();
        }
        EditableSection::Telegram => {
            let patch: TelegramPatch = parse_patch(payload)?;
            apply_secret_update(
                &mut candidate.telegram.bot_token,
                patch.bot_token,
                "bot_token",
                true,
                errors,
            );
            if patch.user_id < 0 {
                errors.push(FieldValidationError {
                    field: "user_id".to_owned(),
                    message: "user_id 必须大于或等于 0".to_owned(),
                });
            } else {
                candidate.telegram.user_id = patch.user_id;
            }
            let raw_api_url = patch.api_url.as_deref().unwrap_or("");
            match validate_http_url(raw_api_url, "api_url", true, false) {
                Ok(url) => candidate.telegram.api_url = url,
                Err(err) => errors.push(err),
            }
        }
        EditableSection::Library => {
            let patch: LibraryPatch = parse_patch(payload)?;
            match validate_path_value(&patch.remote_path, "remote_path") {
                Ok(val) => candidate.library.remote_path = val,
                Err(err) => errors.push(err),
            }
            match validate_path_value(&patch.local_path, "local_path") {
                Ok(val) => candidate.library.local_path = val,
                Err(err) => errors.push(err),
            }
        }
        EditableSection::Emby => {
            let patch: EmbyPatch = parse_patch(payload)?;
            candidate.emby.enable = patch.enable;
            let raw_server_url = patch.server_url.as_deref().unwrap_or("");
            match validate_http_url(raw_server_url, "server_url", !patch.enable, true) {
                Ok(url) => candidate.emby.server_url = url,
                Err(err) => errors.push(err),
            }
            let secret_ok = apply_optional_secret_update(
                &mut candidate.emby.api_key,
                patch.api_key,
                "api_key",
                errors,
            );
            if patch.enable && secret_ok && candidate.emby.get_api_key().is_none() {
                errors.push(FieldValidationError {
                    field: "api_key".to_owned(),
                    message: "启用 Emby 通知时 api_key 不能为空".to_owned(),
                });
            }
            candidate.emby.path_mapping = EmbyPathMappingConfig {
                local_prefix: patch.path_mapping.local_prefix.trim().to_owned(),
                emby_prefix: patch.path_mapping.emby_prefix.trim().to_owned(),
            };
        }
        EditableSection::MediaServer => {
            let patch: MediaServerPatch = parse_patch(payload)?;
            match validate_host(&patch.host, "host") {
                Ok(host) => candidate.media_server.host = Some(host),
                Err(err) => errors.push(err),
            }
            match validate_port(patch.port, "port") {
                Ok(port) => candidate.media_server.port = Some(port),
                Err(err) => errors.push(err),
            }
            let raw_adv = patch.advertise_base_url.as_deref().unwrap_or("");
            match validate_http_url(raw_adv, "advertise_base_url", true, true) {
                Ok(url) => candidate.media_server.advertise_base_url = url,
                Err(err) => errors.push(err),
            }
            match validate_strm_path_prefix(&patch.strm_path_prefix, "strm_path_prefix") {
                Ok(prefix) => candidate.media_server.strm_path_prefix = Some(prefix),
                Err(err) => errors.push(err),
            }
        }
        EditableSection::EmbyProxy => {
            let patch: EmbyProxyPatch = parse_patch(payload)?;
            candidate.emby_proxy.enable = patch.enable;
            match validate_host(&patch.host, "host") {
                Ok(host) => candidate.emby_proxy.host = Some(host),
                Err(err) => errors.push(err),
            }
            match validate_port(patch.port, "port") {
                Ok(port) => candidate.emby_proxy.port = Some(port),
                Err(err) => errors.push(err),
            }
            let raw_upstream = patch.upstream_base_url.as_deref().unwrap_or("");
            match validate_http_url(raw_upstream, "upstream_base_url", !patch.enable, true) {
                Ok(url) => candidate.emby_proxy.upstream_base_url = url,
                Err(err) => errors.push(err),
            }
            apply_optional_secret_update(
                &mut candidate.emby_proxy.api_key,
                patch.api_key,
                "api_key",
                errors,
            );
        }
    }

    Ok(())
}

fn apply_optional_secret_update(
    target: &mut Option<String>,
    update: SecretUpdate,
    field: &str,
    errors: &mut Vec<FieldValidationError>,
) -> bool {
    let mut current = target.as_deref().map(str::trim).unwrap_or("").to_owned();
    let ok = apply_secret_update(&mut current, update, field, true, errors);
    *target = if current.is_empty() {
        None
    } else {
        Some(current)
    };
    ok
}

fn apply_secret_update(
    target: &mut String,
    update: SecretUpdate,
    field: &str,
    trim_value: bool,
    errors: &mut Vec<FieldValidationError>,
) -> bool {
    match update {
        SecretUpdate::Keep => true,
        SecretUpdate::Clear => {
            target.clear();
            true
        }
        SecretUpdate::Set { value } => {
            let next = if trim_value {
                value.trim().to_owned()
            } else {
                value
            };
            if next.is_empty() {
                errors.push(FieldValidationError {
                    field: field.to_owned(),
                    message: "新值不能为空；如需清空请使用清除操作".to_owned(),
                });
                false
            } else {
                *target = next;
                true
            }
        }
    }
}

fn validate_http_url(
    raw: &str,
    field: &str,
    allow_empty: bool,
    trim_trailing_slash: bool,
) -> Result<Option<String>, FieldValidationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return if allow_empty {
            Ok(None)
        } else {
            Err(FieldValidationError {
                field: field.to_owned(),
                message: format!("{field} 不能为空"),
            })
        };
    }

    let parsed = url::Url::parse(trimmed).map_err(|err| FieldValidationError {
        field: field.to_owned(),
        message: format!("{field} 不是合法 URL: {err}"),
    })?;

    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err(FieldValidationError {
            field: field.to_owned(),
            message: format!("{field} 仅支持 http 或 https 协议"),
        });
    }

    if parsed.cannot_be_a_base() || parsed.host_str().is_none_or(str::is_empty) {
        return Err(FieldValidationError {
            field: field.to_owned(),
            message: format!("{field} 必须包含有效主机名"),
        });
    }

    let normalized = if trim_trailing_slash {
        trimmed.trim_end_matches('/').to_owned()
    } else {
        trimmed.to_owned()
    };
    Ok(Some(normalized))
}

fn validate_port(port: i64, field: &str) -> Result<u16, FieldValidationError> {
    if !(1..=65535).contains(&port) {
        return Err(FieldValidationError {
            field: field.to_owned(),
            message: "端口必须在 1 到 65535 之间".to_owned(),
        });
    }
    Ok(port as u16)
}

fn validate_host(raw: &str, field: &str) -> Result<String, FieldValidationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(FieldValidationError {
            field: field.to_owned(),
            message: "监听主机地址不能为空".to_owned(),
        });
    }
    if trimmed.parse::<IpAddr>().is_ok() {
        return Ok(trimmed.to_owned());
    }
    let valid_hostname = trimmed.len() <= 253
        && !trimmed.starts_with('.')
        && !trimmed.ends_with('.')
        && !trimmed.starts_with('-')
        && !trimmed.ends_with('-')
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    if !valid_hostname {
        return Err(FieldValidationError {
            field: field.to_owned(),
            message: "监听主机必须是合法 IP 或主机名（不含协议头与端口）".to_owned(),
        });
    }
    Ok(trimmed.to_owned())
}

fn validate_strm_path_prefix(raw: &str, field: &str) -> Result<String, FieldValidationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(FieldValidationError {
            field: field.to_owned(),
            message: "STRM 路径前缀不能为空".to_owned(),
        });
    }
    if !trimmed.starts_with('/') {
        return Err(FieldValidationError {
            field: field.to_owned(),
            message: "STRM 路径前缀必须以 / 开头（例如 /d）".to_owned(),
        });
    }
    let normalized = trimmed.trim_end_matches('/');
    if normalized.len() < 2 {
        return Err(FieldValidationError {
            field: field.to_owned(),
            message: "STRM 路径前缀不能仅为 /（例如请使用 /d）".to_owned(),
        });
    }
    if normalized.contains("//")
        || normalized
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '?' | '#'))
    {
        return Err(FieldValidationError {
            field: field.to_owned(),
            message: "STRM 路径前缀不能包含空白、连续斜杠、? 或 #".to_owned(),
        });
    }
    Ok(normalized.to_owned())
}

fn validate_path_value(raw: &str, field: &str) -> Result<String, FieldValidationError> {
    let trimmed = raw.trim();
    if trimmed.contains('\0') {
        return Err(FieldValidationError {
            field: field.to_owned(),
            message: format!("{field} 不能包含空字符"),
        });
    }
    Ok(trimmed.to_owned())
}

pub(crate) fn mask_password(value: &str) -> SecretStatus {
    SecretStatus {
        configured: !value.is_empty(),
        preview: None,
    }
}

pub(crate) fn mask_secret(value: &str) -> SecretStatus {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return SecretStatus {
            configured: false,
            preview: None,
        };
    }

    let chars: Vec<char> = trimmed.chars().collect();
    let len = chars.len();
    let preview = if len <= 4 {
        "****".to_owned()
    } else if len <= 8 {
        let head: String = chars[..1].iter().collect();
        let tail: String = chars[len - 1..].iter().collect();
        format!("{head}...{tail}")
    } else if len <= 12 {
        let head: String = chars[..2].iter().collect();
        let tail: String = chars[len - 2..].iter().collect();
        format!("{head}...{tail}")
    } else {
        let head: String = chars[..4].iter().collect();
        let tail: String = chars[len - 4..].iter().collect();
        format!("{head}...{tail}")
    };

    SecretStatus {
        configured: true,
        preview: Some(preview),
    }
}

fn atomic_write_yaml(config_path: &Path, config: &AppConfig) -> AppResult<()> {
    let yaml = serde_yaml::to_string(config)
        .map_err(|err| AppError::Internal(format!("serialize config yaml failed: {err}")))?;

    let parent = config_path.parent().ok_or_else(|| {
        AppError::Internal(format!(
            "config path {} has no parent directory",
            config_path.display()
        ))
    })?;
    if !parent.exists() {
        fs::create_dir_all(parent)?;
    }

    let counter = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = config_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("config.yaml");
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{counter}", std::process::id()));

    let write_res = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&tmp_path)?;
        file.write_all(yaml.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp_path, config_path)?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_password_never_exposes_preview() {
        assert_eq!(
            mask_password(""),
            SecretStatus {
                configured: false,
                preview: None,
            }
        );
        assert_eq!(
            mask_password("super-secret-password"),
            SecretStatus {
                configured: true,
                preview: None,
            }
        );
    }

    #[test]
    fn mask_secret_handles_short_long_and_unicode_safely() {
        assert_eq!(
            mask_secret(""),
            SecretStatus {
                configured: false,
                preview: None,
            }
        );
        assert_eq!(
            mask_secret("   "),
            SecretStatus {
                configured: false,
                preview: None,
            }
        );
        assert_eq!(
            mask_secret("abcd"),
            SecretStatus {
                configured: true,
                preview: Some("****".to_owned()),
            }
        );
        assert_eq!(
            mask_secret("abcde"),
            SecretStatus {
                configured: true,
                preview: Some("a...e".to_owned()),
            }
        );
        assert_eq!(
            mask_secret("abcdefghij"),
            SecretStatus {
                configured: true,
                preview: Some("ab...ij".to_owned()),
            }
        );
        assert_eq!(
            mask_secret("sk-1234567890abcdef"),
            SecretStatus {
                configured: true,
                preview: Some("sk-1...cdef".to_owned()),
            }
        );
        assert_eq!(
            mask_secret("密钥测试数据内容一二三四五六"),
            SecretStatus {
                configured: true,
                preview: Some("密钥测试...三四五六".to_owned()),
            }
        );
    }

    #[tokio::test]
    async fn reload_handler_receives_previous_and_current_and_read_view_does_not_overwrite_runtime()
    {
        use std::sync::atomic::AtomicUsize;

        struct RecordingHandler {
            events: std::sync::Mutex<Vec<(EditableSection, u64, u64)>>,
        }

        #[async_trait::async_trait]
        impl ConfigReloadHandler for RecordingHandler {
            async fn on_section_updated(
                &self,
                section: EditableSection,
                previous: &AppConfig,
                current: &AppConfig,
            ) {
                self.events.lock().unwrap().push((
                    section,
                    previous.pan115.get_request_interval_ms(),
                    current.pan115.get_request_interval_ms(),
                ));
            }
        }

        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "bigbrother-coordinator-test-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(dir.join("config")).unwrap();
        let config_path = dir.join("config/config.yaml");
        fs::write(&config_path, "pan115:\n  request_interval_ms: 1500\n").unwrap();

        let startup = AppConfig {
            pan115: crate::interface::cli::config::Pan115Config {
                request_interval_ms: 1500,
            },
            ..AppConfig::default()
        };
        let handler = Arc::new(RecordingHandler {
            events: std::sync::Mutex::new(Vec::new()),
        });
        let coordinator = ConfigCoordinator::new(config_path.clone(), startup)
            .with_reload_handler(handler.clone());

        // External file edit should be visible in read_view without overwriting current_config()
        fs::write(&config_path, "pan115:\n  request_interval_ms: 900\n").unwrap();
        let view = coordinator.read_view().unwrap();
        assert_eq!(view.sections.pan115.request_interval_ms, 900);
        assert_eq!(
            coordinator
                .current_config()
                .pan115
                .get_request_interval_ms(),
            1500
        );

        // Saving via update_section invokes reload handler with previous runtime (1500) -> new (2200)
        coordinator
            .update_section("pan115", serde_json::json!({ "request_interval_ms": 2200 }))
            .await
            .unwrap();

        assert_eq!(
            coordinator
                .current_config()
                .pan115
                .get_request_interval_ms(),
            2200
        );
        assert_eq!(
            *handler.events.lock().unwrap(),
            vec![(EditableSection::Pan115, 1500, 2200)]
        );

        let _ = fs::remove_dir_all(dir);
    }
}
