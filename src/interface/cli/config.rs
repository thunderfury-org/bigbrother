use std::collections::HashSet;
use std::path::PathBuf;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::domain::drive::DriveProviderKind;
use crate::error::AppError;

pub(crate) const DEFAULT_OPENLIST_AUTH_SERVER_BASE_URL: &str = "https://api.oplist.org";
pub(crate) const DEFAULT_QUARK_TV_AUTH_SERVER_BASE_URL: &str =
    "http://api.extscreen.com/quarkdrive";
pub(crate) const DEFAULT_DRIVE_PRIORITY: i32 = 100;

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub(crate) struct AppConfig {
    pub media_server: MediaServerConfig,
    pub emby: EmbyConfig,
    pub emby_proxy: EmbyProxyConfig,
    pub console: ConsoleConfig,
    pub pan115: Pan115Config,
    pub drives: Vec<DriveConfig>,
    pub pan1: Pan1Config,
    pub tmdb: TmdbConfig,
    pub openai: OpenaiConfig,
    pub telegram: TelegramConfig,
    pub library: LibraryConfig,
}

impl AppConfig {
    pub fn sorted_enabled_drives(&self) -> Vec<&DriveConfig> {
        let mut enabled: Vec<(usize, &DriveConfig)> = self
            .drives
            .iter()
            .enumerate()
            .filter(|(_, drive)| drive.enabled)
            .collect();
        enabled.sort_by(|(idx_a, a), (idx_b, b)| {
            b.priority.cmp(&a.priority).then_with(|| idx_a.cmp(idx_b))
        });
        enabled.into_iter().map(|(_, drive)| drive).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveConfig {
    pub id: String,
    pub name: String,
    pub provider: DriveProviderKind,
    pub enabled: bool,
    pub priority: i32,
    pub remote_path: String,
    pub settings: DriveProviderSettings,
}

impl DriveConfig {
    pub fn normalized_remote_path(&self) -> String {
        normalize_remote_path(&self.remote_path)
    }

    pub fn pan123(&self) -> Option<&Pan123DriveConfig> {
        match &self.settings {
            DriveProviderSettings::Pan123(cfg) => Some(cfg),
            _ => None,
        }
    }

    pub fn pan115(&self) -> Option<&Pan115DriveConfig> {
        match &self.settings {
            DriveProviderSettings::Pan115(cfg) => Some(cfg),
            _ => None,
        }
    }

    pub fn quark(&self) -> Option<&QuarkDriveConfig> {
        match &self.settings {
            DriveProviderSettings::Quark(cfg) => Some(cfg),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriveProviderSettings {
    Pan123(Pan123DriveConfig),
    Pan115(Pan115DriveConfig),
    Quark(QuarkDriveConfig),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pan123DriveConfig {
    pub username: String,
    pub password: String,
    pub auth_server_base_url: String,
}

impl Default for Pan123DriveConfig {
    fn default() -> Self {
        Self {
            username: String::new(),
            password: String::new(),
            auth_server_base_url: DEFAULT_OPENLIST_AUTH_SERVER_BASE_URL.to_owned(),
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Pan115DriveConfig {
    pub client_id: String,
    pub refresh_token: String,
    pub cookie: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuarkDriveConfig {
    pub cookie: String,
    pub refresh_token: String,
    pub device_id: String,
    pub tv_auth_server_base_url: String,
}

impl Default for QuarkDriveConfig {
    fn default() -> Self {
        Self {
            cookie: String::new(),
            refresh_token: String::new(),
            device_id: String::new(),
            tv_auth_server_base_url: DEFAULT_QUARK_TV_AUTH_SERVER_BASE_URL.to_owned(),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
struct RawDriveConfig {
    id: String,
    name: String,
    provider: Option<DriveProviderKind>,
    enabled: bool,
    priority: i32,
    remote_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    password: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    auth_server_base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    client_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    refresh_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cookie: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    device_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tv_auth_server_base_url: Option<String>,
}

impl Default for RawDriveConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            provider: None,
            enabled: true,
            priority: DEFAULT_DRIVE_PRIORITY,
            remote_path: String::new(),
            username: None,
            password: None,
            auth_server_base_url: None,
            client_id: None,
            refresh_token: None,
            cookie: None,
            device_id: None,
            tv_auth_server_base_url: None,
        }
    }
}

impl Serialize for DriveConfig {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut raw = RawDriveConfig {
            id: self.id.clone(),
            name: self.name.clone(),
            provider: Some(self.provider),
            enabled: self.enabled,
            priority: self.priority,
            remote_path: self.remote_path.clone(),
            username: None,
            password: None,
            auth_server_base_url: None,
            client_id: None,
            refresh_token: None,
            cookie: None,
            device_id: None,
            tv_auth_server_base_url: None,
        };
        match &self.settings {
            DriveProviderSettings::Pan123(cfg) => {
                raw.username = Some(cfg.username.clone());
                raw.password = Some(cfg.password.clone());
                raw.auth_server_base_url = Some(cfg.auth_server_base_url.clone());
            }
            DriveProviderSettings::Pan115(cfg) => {
                raw.client_id = Some(cfg.client_id.clone());
                raw.refresh_token = Some(cfg.refresh_token.clone());
                raw.cookie = Some(cfg.cookie.clone());
            }
            DriveProviderSettings::Quark(cfg) => {
                raw.cookie = Some(cfg.cookie.clone());
                raw.refresh_token = Some(cfg.refresh_token.clone());
                raw.device_id = Some(cfg.device_id.clone());
                raw.tv_auth_server_base_url = Some(cfg.tv_auth_server_base_url.clone());
            }
        }
        raw.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for DriveConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawDriveConfig::deserialize(deserializer)?;
        let provider = raw
            .provider
            .ok_or_else(|| serde::de::Error::missing_field("provider"))?;
        let id = raw.id.trim().to_owned();
        let name = if raw.name.trim().is_empty() {
            id.clone()
        } else {
            raw.name.trim().to_owned()
        };
        let remote_path = raw.remote_path.trim().to_owned();
        let settings = match provider {
            DriveProviderKind::Pan123 => DriveProviderSettings::Pan123(Pan123DriveConfig {
                username: raw.username.unwrap_or_default().trim().to_owned(),
                password: raw.password.unwrap_or_default(),
                auth_server_base_url: normalized_url(raw.auth_server_base_url.as_deref())
                    .unwrap_or_else(|| DEFAULT_OPENLIST_AUTH_SERVER_BASE_URL.to_owned()),
            }),
            DriveProviderKind::Pan115 => DriveProviderSettings::Pan115(Pan115DriveConfig {
                client_id: raw.client_id.unwrap_or_default().trim().to_owned(),
                refresh_token: raw.refresh_token.unwrap_or_default().trim().to_owned(),
                cookie: raw.cookie.unwrap_or_default().trim().to_owned(),
            }),
            DriveProviderKind::Quark => DriveProviderSettings::Quark(QuarkDriveConfig {
                cookie: raw.cookie.unwrap_or_default().trim().to_owned(),
                refresh_token: raw.refresh_token.unwrap_or_default().trim().to_owned(),
                device_id: raw.device_id.unwrap_or_default().trim().to_owned(),
                tv_auth_server_base_url: normalized_url(raw.tv_auth_server_base_url.as_deref())
                    .unwrap_or_else(|| DEFAULT_QUARK_TV_AUTH_SERVER_BASE_URL.to_owned()),
            }),
        };

        Ok(Self {
            id,
            name,
            provider,
            enabled: raw.enabled,
            priority: raw.priority,
            remote_path,
            settings,
        })
    }
}

pub(crate) fn normalize_remote_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed == "/" {
        return "/".to_owned();
    }
    trimmed.trim_end_matches('/').to_owned()
}

pub(crate) fn is_valid_drive_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id != "reorder"
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub(crate) fn validate_drives_config(drives: &[DriveConfig]) -> Result<(), String> {
    let mut seen_ids = HashSet::new();
    for (idx, drive) in drives.iter().enumerate() {
        if !is_valid_drive_id(&drive.id) {
            return Err(format!(
                "drives[{idx}].id '{}' is invalid (must be 1..=64 ASCII [a-zA-Z0-9_-] and not 'reorder')",
                drive.id
            ));
        }
        if !seen_ids.insert(drive.id.as_str()) {
            return Err(format!(
                "duplicate drive id '{}' in drives config",
                drive.id
            ));
        }
        if drive.remote_path.contains('\0') {
            return Err(format!(
                "drives[{idx}].remote_path must not contain null bytes"
            ));
        }
        let trimmed_remote = drive.remote_path.trim();
        if drive.enabled && trimmed_remote.is_empty() {
            return Err(format!(
                "drives[{idx}] ('{}') is enabled but remote_path is empty",
                drive.id
            ));
        }
        if !trimmed_remote.is_empty() && !trimmed_remote.starts_with('/') {
            return Err(format!(
                "drives[{idx}].remote_path '{}' must start with '/'",
                drive.remote_path
            ));
        }
    }
    Ok(())
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct MediaServerConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub advertise_base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strm_path_prefix: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct EmbyConfig {
    pub enable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    pub path_mapping: EmbyPathMappingConfig,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct EmbyPathMappingConfig {
    pub local_prefix: String,
    pub emby_prefix: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct EmbyProxyConfig {
    pub enable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream_base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct ConsoleConfig {
    pub enable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

impl Default for ConsoleConfig {
    fn default() -> Self {
        Self {
            enable: true,
            host: None,
            port: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct Pan115Config {
    pub request_interval_ms: u64,
}

impl Default for Pan115Config {
    fn default() -> Self {
        Self {
            request_interval_ms: 1500,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct Pan1Config {
    pub base_url: String,
    pub cookie: String,
    pub reply_message: String,
}

impl Default for Pan1Config {
    fn default() -> Self {
        Self {
            base_url: "https://123panfx.com".to_string(),
            cookie: String::new(),
            reply_message: "感谢分享,太棒了！".to_string(),
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct LibraryConfig {
    pub local_path: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct TelegramConfig {
    pub bot_token: String,
    pub user_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_url: Option<String>,
}

impl TelegramConfig {
    pub fn get_api_url(&self) -> Option<&str> {
        self.api_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct TmdbConfig {
    pub api_key: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct OpenaiConfig {
    pub api_key: String,
    pub base_url: String,
    pub model: String,
}

impl OpenaiConfig {
    pub fn is_configured(&self) -> bool {
        !self.api_key.is_empty() && !self.base_url.is_empty() && !self.model.is_empty()
    }
}

#[derive(Default)]
pub(crate) struct Manager {
    data_dir: String,
    app_config: Box<AppConfig>,
}

impl Manager {
    pub fn get_log_dir(&self) -> String {
        format!("{}/log", self.data_dir.as_str())
    }

    pub fn get_cache_dir(&self) -> String {
        format!("{}/cache", self.data_dir.as_str())
    }

    pub fn get_db_dir(&self) -> String {
        format!("{}/db", self.data_dir.as_str())
    }

    pub fn get_media_server_config(&self) -> &MediaServerConfig {
        &self.app_config.media_server
    }

    pub fn get_emby_config(&self) -> &EmbyConfig {
        &self.app_config.emby
    }

    pub fn get_emby_proxy_config(&self) -> &EmbyProxyConfig {
        &self.app_config.emby_proxy
    }

    pub fn get_console_config(&self) -> &ConsoleConfig {
        &self.app_config.console
    }

    pub fn get_drives(&self) -> &[DriveConfig] {
        &self.app_config.drives
    }

    pub fn get_pan1_config(&self) -> &Pan1Config {
        &self.app_config.pan1
    }

    pub fn get_pan115_config(&self) -> &Pan115Config {
        &self.app_config.pan115
    }

    pub fn get_tmdb_config(&self) -> &TmdbConfig {
        &self.app_config.tmdb
    }

    pub fn get_openai_config(&self) -> &OpenaiConfig {
        &self.app_config.openai
    }

    pub fn get_telegram_config(&self) -> &TelegramConfig {
        &self.app_config.telegram
    }

    pub fn get_library_config(&self) -> &LibraryConfig {
        &self.app_config.library
    }

    pub fn config_file_path(&self) -> PathBuf {
        PathBuf::from(&self.data_dir)
            .join("config")
            .join("config.yaml")
    }

    pub fn app_config(&self) -> &AppConfig {
        &self.app_config
    }
}

impl TryFrom<&str> for Manager {
    type Error = AppError;

    fn try_from(data_dir: &str) -> Result<Self, Self::Error> {
        if data_dir.is_empty() {
            return Err(AppError::InvalidParameter(
                "config dir is empty".to_string(),
            ));
        }

        let config_file = format!("{data_dir}/config/config.yaml");
        if !std::fs::exists(config_file.as_str())? {
            return Ok(Self {
                data_dir: data_dir.to_owned(),
                app_config: Box::new(AppConfig::default()),
            });
        }

        let config: AppConfig = serde_yaml::from_str(
            std::fs::read_to_string(config_file.as_str())?.as_str(),
        )
        .map_err(|e| AppError::InvalidParameter(format!("parse config file error, {}", e)))?;
        validate_drives_config(&config.drives).map_err(AppError::InvalidParameter)?;

        Ok(Self {
            data_dir: data_dir.to_owned(),
            app_config: Box::new(config),
        })
    }
}

fn trimmed_non_empty(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|value| !value.is_empty())
}

fn normalized_or_default<'a>(raw: Option<&'a str>, default: &'a str) -> &'a str {
    trimmed_non_empty(raw).unwrap_or(default)
}

fn normalized_url(raw: Option<&str>) -> Option<String> {
    trimmed_non_empty(raw)
        .map(|url| url.trim_end_matches('/'))
        .filter(|url| !url.is_empty())
        .map(str::to_owned)
}

impl MediaServerConfig {
    #[inline]
    pub fn get_host(&self) -> &str {
        normalized_or_default(self.host.as_deref(), "0.0.0.0")
    }

    #[inline]
    pub fn get_port(&self) -> u16 {
        self.port.unwrap_or(3100)
    }

    pub fn get_addr(&self) -> String {
        format!("{}:{}", self.get_host(), self.get_port())
    }

    pub fn get_custom_advertise_base_url(&self) -> Option<String> {
        normalized_url(self.advertise_base_url.as_deref())
    }

    pub fn get_advertise_base_url(&self) -> String {
        self.get_custom_advertise_base_url()
            .unwrap_or_else(|| format!("http://{}", self.get_addr()))
    }

    pub fn get_strm_path_prefix(&self) -> &str {
        normalized_or_default(self.strm_path_prefix.as_deref(), "/d")
    }

    pub fn get_strm_download_url(&self) -> String {
        format!(
            "{}{}",
            self.get_advertise_base_url(),
            self.get_strm_path_prefix()
        )
    }
}

impl EmbyConfig {
    pub fn is_enabled(&self) -> bool {
        self.enable
    }

    pub fn get_server_url(&self) -> Option<String> {
        normalized_url(self.server_url.as_deref())
    }

    pub fn get_api_key(&self) -> Option<&str> {
        trimmed_non_empty(self.api_key.as_deref())
    }

    pub fn get_local_prefix(&self) -> &str {
        self.path_mapping.local_prefix.as_str()
    }

    pub fn get_emby_prefix(&self) -> &str {
        self.path_mapping.emby_prefix.as_str()
    }
}

impl EmbyProxyConfig {
    pub fn is_enabled(&self) -> bool {
        self.enable
    }

    pub fn get_host(&self) -> &str {
        normalized_or_default(self.host.as_deref(), "0.0.0.0")
    }

    pub fn get_port(&self) -> u16 {
        self.port.unwrap_or(8097)
    }

    pub fn get_addr(&self) -> String {
        format!("{}:{}", self.get_host(), self.get_port())
    }

    pub fn get_upstream_base_url(&self) -> Option<String> {
        normalized_url(self.upstream_base_url.as_deref())
    }

    pub fn get_api_key(&self) -> Option<&str> {
        trimmed_non_empty(self.api_key.as_deref())
    }
}

impl ConsoleConfig {
    pub fn is_enabled(&self) -> bool {
        self.enable
    }

    pub fn get_host(&self) -> &str {
        normalized_or_default(self.host.as_deref(), "0.0.0.0")
    }

    pub fn get_port(&self) -> u16 {
        self.port.unwrap_or(3200)
    }

    pub fn get_addr(&self) -> String {
        format!("{}:{}", self.get_host(), self.get_port())
    }
}

impl Pan115Config {
    pub fn get_request_interval_ms(&self) -> u64 {
        self.request_interval_ms
    }
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
