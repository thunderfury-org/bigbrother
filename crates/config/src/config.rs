use std::collections::HashSet;
use std::path::PathBuf;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use bigbrother_domain::drive::DriveProviderKind;
use bigbrother_domain::error::{AppError, AppResult};
use bigbrother_domain::ntfy::{
    DEFAULT_NTFY_PRIORITY, DEFAULT_NTFY_SERVER_URL, DEFAULT_NTFY_TITLE, MAX_NTFY_PRIORITY,
    MIN_NTFY_PRIORITY, NtfyAuthConfigError, NtfyConfigError, NtfyConfigInput,
    NtfyValidationOptions, normalize_ntfy_tags, validate_ntfy_config,
};

pub const DEFAULT_OPENLIST_AUTH_SERVER_BASE_URL: &str = "https://api.oplist.org";
pub const DEFAULT_QUARK_TV_AUTH_SERVER_BASE_URL: &str = "http://api.extscreen.com/quarkdrive";
pub const DEFAULT_PAN1_BASE_URL: &str = "https://123panfx.com";
pub const DEFAULT_PAN1_REPLY_MESSAGE: &str = "感谢分享,太棒了！";
pub const DEFAULT_DRIVE_PRIORITY: i32 = 100;

const LEGACY_TOP_LEVEL_KEYS: &[(&str, &str)] = &[
    ("pan1", "sources.sites"),
    ("pan115", "sources.parsers.pan115"),
    ("telegram", "sources.telegram 与 notifications"),
    ("tmdb", "metadata.tmdb"),
    ("openai", "metadata.llm"),
    ("library", "media.local_path"),
    ("media_server", "media.server"),
    ("emby", "media.emby"),
    ("emby_proxy", "media.emby.proxy"),
];

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct AppConfig {
    pub drives: Vec<DriveConfig>,
    pub sources: SourcesConfig,
    pub notifications: Vec<NotificationChannelConfig>,
    pub metadata: MetadataConfig,
    pub media: MediaConfig,
    pub console: ConsoleConfig,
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

    // ADR-0010 interim boundary: community search/unlock runtime currently dispatches to a
    // single active Pan1 site while multi-site schema & CRUD are rolled out first. Follow-up
    // increment will introduce a site-aware community catalog/dispatch adapter keyed by site_id.
    pub fn active_pan1_site(&self) -> Option<&Pan1SiteConfig> {
        self.sources
            .sites
            .iter()
            .filter(|site| site.enabled)
            .find_map(|site| site.pan1())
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

pub fn normalize_remote_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed == "/" {
        return "/".to_owned();
    }
    trimmed.trim_end_matches('/').to_owned()
}

pub fn is_valid_instance_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id != "reorder"
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn validate_drives_config(drives: &[DriveConfig]) -> Result<(), String> {
    let mut seen_ids = HashSet::new();
    for (idx, drive) in drives.iter().enumerate() {
        if !is_valid_instance_id(&drive.id) {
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

// ── Sources ──

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "snake_case")]
pub struct SourcesConfig {
    pub telegram: TelegramSourceConfig,
    pub sites: Vec<SourceSiteConfig>,
    pub parsers: SourceParsersConfig,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "snake_case")]
pub struct TelegramSourceConfig {
    pub enabled: bool,
    pub bot_token: String,
    pub user_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_url: Option<String>,
}

impl TelegramSourceConfig {
    #[cfg(test)]
    pub fn is_polling_active(&self) -> bool {
        self.enabled && !self.bot_token.trim().is_empty()
    }

    pub fn get_api_url(&self) -> Option<&str> {
        self.api_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceSiteProviderKind {
    Pan1,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceSiteConfig {
    pub id: String,
    pub name: String,
    pub provider: SourceSiteProviderKind,
    pub enabled: bool,
    pub settings: SourceSiteSettings,
}

impl SourceSiteConfig {
    pub fn pan1(&self) -> Option<&Pan1SiteConfig> {
        match &self.settings {
            SourceSiteSettings::Pan1(cfg) => Some(cfg),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceSiteSettings {
    Pan1(Pan1SiteConfig),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pan1SiteConfig {
    pub base_url: String,
    pub cookie: String,
    pub reply_message: String,
}

impl Default for Pan1SiteConfig {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_PAN1_BASE_URL.to_owned(),
            cookie: String::new(),
            reply_message: DEFAULT_PAN1_REPLY_MESSAGE.to_owned(),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
struct RawSourceSiteConfig {
    id: String,
    name: String,
    provider: Option<SourceSiteProviderKind>,
    enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cookie: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reply_message: Option<String>,
}

impl Default for RawSourceSiteConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            provider: None,
            enabled: true,
            base_url: None,
            cookie: None,
            reply_message: None,
        }
    }
}

impl Serialize for SourceSiteConfig {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut raw = RawSourceSiteConfig {
            id: self.id.clone(),
            name: self.name.clone(),
            provider: Some(self.provider),
            enabled: self.enabled,
            base_url: None,
            cookie: None,
            reply_message: None,
        };
        match &self.settings {
            SourceSiteSettings::Pan1(cfg) => {
                raw.base_url = Some(cfg.base_url.clone());
                raw.cookie = Some(cfg.cookie.clone());
                raw.reply_message = Some(cfg.reply_message.clone());
            }
        }
        raw.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SourceSiteConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawSourceSiteConfig::deserialize(deserializer)?;
        let provider = raw
            .provider
            .ok_or_else(|| serde::de::Error::missing_field("provider"))?;
        let id = raw.id.trim().to_owned();
        let name = if raw.name.trim().is_empty() {
            id.clone()
        } else {
            raw.name.trim().to_owned()
        };
        let settings = match provider {
            SourceSiteProviderKind::Pan1 => SourceSiteSettings::Pan1(Pan1SiteConfig {
                base_url: normalized_url(raw.base_url.as_deref())
                    .unwrap_or_else(|| DEFAULT_PAN1_BASE_URL.to_owned()),
                cookie: raw.cookie.unwrap_or_default().trim().to_owned(),
                reply_message: raw
                    .reply_message
                    .unwrap_or_else(|| DEFAULT_PAN1_REPLY_MESSAGE.to_owned())
                    .trim()
                    .to_owned(),
            }),
        };

        Ok(Self {
            id,
            name,
            provider,
            enabled: raw.enabled,
            settings,
        })
    }
}

pub fn validate_source_sites_config(sites: &[SourceSiteConfig]) -> Result<(), String> {
    let mut seen_ids = HashSet::new();
    for (idx, site) in sites.iter().enumerate() {
        if !is_valid_instance_id(&site.id) {
            return Err(format!(
                "sources.sites[{idx}].id '{}' is invalid (must be 1..=64 ASCII [a-zA-Z0-9_-] and not 'reorder')",
                site.id
            ));
        }
        if !seen_ids.insert(site.id.as_str()) {
            return Err(format!(
                "duplicate site id '{}' in sources.sites config",
                site.id
            ));
        }
    }
    Ok(())
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "snake_case")]
pub struct SourceParsersConfig {
    pub pan115: Pan115ParserConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "snake_case")]
pub struct Pan115ParserConfig {
    pub request_interval_ms: u64,
}

impl Default for Pan115ParserConfig {
    fn default() -> Self {
        Self {
            request_interval_ms: 1500,
        }
    }
}

impl Pan115ParserConfig {
    pub fn get_request_interval_ms(&self) -> u64 {
        self.request_interval_ms
    }
}

// ── Notifications ──

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationProviderKind {
    Telegram,
    Ntfy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationChannelConfig {
    pub id: String,
    pub name: String,
    pub provider: NotificationProviderKind,
    pub enabled: bool,
    pub settings: NotificationProviderSettings,
}

impl NotificationChannelConfig {
    pub fn telegram(&self) -> Option<&TelegramNotificationConfig> {
        match &self.settings {
            NotificationProviderSettings::Telegram(cfg) => Some(cfg),
            _ => None,
        }
    }

    pub fn ntfy(&self) -> Option<&NtfyNotificationConfig> {
        match &self.settings {
            NotificationProviderSettings::Ntfy(cfg) => Some(cfg),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationProviderSettings {
    Telegram(TelegramNotificationConfig),
    Ntfy(NtfyNotificationConfig),
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TelegramNotificationConfig {
    pub use_source_bot: bool,
    pub bot_token: String,
    pub chat_id: i64,
    pub api_url: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ResolvedTelegramNotificationTarget {
    pub bot_token: String,
    pub api_url: Option<String>,
    pub chat_id: i64,
}

impl std::fmt::Debug for ResolvedTelegramNotificationTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResolvedTelegramNotificationTarget")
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

impl TelegramNotificationConfig {
    pub fn get_api_url(&self) -> Option<&str> {
        self.api_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
    }

    pub fn resolve_target(
        &self,
        source: &TelegramSourceConfig,
    ) -> ResolvedTelegramNotificationTarget {
        if self.use_source_bot {
            let chat_id = if self.chat_id != 0 {
                self.chat_id
            } else {
                source.user_id
            };
            ResolvedTelegramNotificationTarget {
                bot_token: source.bot_token.trim().to_owned(),
                api_url: source.get_api_url().map(str::to_owned),
                chat_id,
            }
        } else {
            ResolvedTelegramNotificationTarget {
                bot_token: self.bot_token.trim().to_owned(),
                api_url: self.get_api_url().map(str::to_owned),
                chat_id: self.chat_id,
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct NtfyNotificationConfig {
    pub server_url: String,
    pub topic: String,
    pub token: String,
    pub username: String,
    pub password: String,
    pub title: String,
    pub priority: u8,
    pub tags: Vec<String>,
}

impl std::fmt::Debug for NtfyNotificationConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NtfyNotificationConfig")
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

impl Default for NtfyNotificationConfig {
    fn default() -> Self {
        Self {
            server_url: DEFAULT_NTFY_SERVER_URL.to_owned(),
            topic: String::new(),
            token: String::new(),
            username: String::new(),
            password: String::new(),
            title: DEFAULT_NTFY_TITLE.to_owned(),
            priority: DEFAULT_NTFY_PRIORITY,
            tags: Vec::new(),
        }
    }
}

impl NtfyNotificationConfig {
    pub fn effective_title(&self) -> &str {
        let trimmed = self.title.trim();
        if trimmed.is_empty() {
            DEFAULT_NTFY_TITLE
        } else {
            trimmed
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
struct RawNotificationChannelConfig {
    id: String,
    name: String,
    provider: Option<NotificationProviderKind>,
    enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    use_source_bot: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bot_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chat_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    api_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    server_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    topic: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    password: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    priority: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tags: Option<Vec<String>>,
}

impl Default for RawNotificationChannelConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            provider: None,
            enabled: true,
            use_source_bot: None,
            bot_token: None,
            chat_id: None,
            api_url: None,
            server_url: None,
            topic: None,
            token: None,
            username: None,
            password: None,
            title: None,
            priority: None,
            tags: None,
        }
    }
}

impl Serialize for NotificationChannelConfig {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut raw = RawNotificationChannelConfig {
            id: self.id.clone(),
            name: self.name.clone(),
            provider: Some(self.provider),
            enabled: self.enabled,
            ..Default::default()
        };
        match &self.settings {
            NotificationProviderSettings::Telegram(cfg) => {
                raw.use_source_bot = Some(cfg.use_source_bot);
                raw.bot_token = Some(cfg.bot_token.clone());
                raw.chat_id = Some(cfg.chat_id);
                raw.api_url = cfg.get_api_url().map(str::to_owned);
            }
            NotificationProviderSettings::Ntfy(cfg) => {
                raw.server_url = Some(cfg.server_url.clone());
                raw.topic = Some(cfg.topic.clone());
                raw.token = if cfg.token.trim().is_empty() {
                    None
                } else {
                    Some(cfg.token.clone())
                };
                raw.username = if cfg.username.trim().is_empty() {
                    None
                } else {
                    Some(cfg.username.clone())
                };
                raw.password = if cfg.password.is_empty() {
                    None
                } else {
                    Some(cfg.password.clone())
                };
                raw.title = Some(cfg.effective_title().to_owned());
                raw.priority = Some(cfg.priority);
                raw.tags = if cfg.tags.is_empty() {
                    None
                } else {
                    Some(cfg.tags.clone())
                };
            }
        }
        raw.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for NotificationChannelConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawNotificationChannelConfig::deserialize(deserializer)?;
        let provider = raw
            .provider
            .ok_or_else(|| serde::de::Error::missing_field("provider"))?;
        let id = raw.id.trim().to_owned();
        let name = if raw.name.trim().is_empty() {
            id.clone()
        } else {
            raw.name.trim().to_owned()
        };
        let settings = match provider {
            NotificationProviderKind::Telegram => {
                NotificationProviderSettings::Telegram(TelegramNotificationConfig {
                    use_source_bot: raw.use_source_bot.unwrap_or(false),
                    bot_token: raw.bot_token.unwrap_or_default().trim().to_owned(),
                    chat_id: raw.chat_id.unwrap_or(0),
                    api_url: normalized_url(raw.api_url.as_deref()),
                })
            }
            NotificationProviderKind::Ntfy => {
                let server_url = match raw.server_url.as_deref().map(str::trim) {
                    None | Some("") => DEFAULT_NTFY_SERVER_URL.to_owned(),
                    Some(non_empty) => {
                        let stripped = non_empty.trim_end_matches('/');
                        if stripped.is_empty() {
                            non_empty.to_owned()
                        } else {
                            stripped.to_owned()
                        }
                    }
                };
                let title = raw
                    .title
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .unwrap_or(DEFAULT_NTFY_TITLE)
                    .to_owned();
                NotificationProviderSettings::Ntfy(NtfyNotificationConfig {
                    server_url,
                    topic: raw.topic.unwrap_or_default().trim().to_owned(),
                    token: raw.token.unwrap_or_default().trim().to_owned(),
                    username: raw.username.unwrap_or_default().trim().to_owned(),
                    password: raw.password.unwrap_or_default(),
                    title,
                    priority: raw.priority.unwrap_or(DEFAULT_NTFY_PRIORITY),
                    tags: normalize_ntfy_tags(raw.tags.unwrap_or_default()),
                })
            }
        };

        Ok(Self {
            id,
            name,
            provider,
            enabled: raw.enabled,
            settings,
        })
    }
}

pub fn validate_notifications_config(channels: &[NotificationChannelConfig]) -> Result<(), String> {
    let mut seen_ids = HashSet::new();
    for (idx, channel) in channels.iter().enumerate() {
        if !is_valid_instance_id(&channel.id) {
            return Err(format!(
                "notifications[{idx}].id '{}' is invalid (must be 1..=64 ASCII [a-zA-Z0-9_-] and not 'reorder')",
                channel.id
            ));
        }
        if !seen_ids.insert(channel.id.as_str()) {
            return Err(format!(
                "duplicate channel id '{}' in notifications config",
                channel.id
            ));
        }
        if let NotificationProviderSettings::Ntfy(cfg) = &channel.settings {
            let input = NtfyConfigInput {
                server_url: &cfg.server_url,
                topic: &cfg.topic,
                token: &cfg.token,
                username: &cfg.username,
                password: &cfg.password,
                title: Some(&cfg.title),
                priority: Some(i64::from(cfg.priority)),
            };
            let options = NtfyValidationOptions {
                default_empty_server_url: false,
                require_topic: channel.enabled,
                validate_auth: true,
            };
            if let Err(errs) = validate_ntfy_config(&input, options) {
                let first = errs.into_iter().next().expect("non-empty ntfy errors");
                return Err(match first {
                    NtfyConfigError::InvalidServerUrl(err) => {
                        format!("notifications[{idx}].server_url is invalid: {err}")
                    }
                    NtfyConfigError::EmptyTopic => {
                        format!(
                            "notifications[{idx}] ('{}') is enabled but ntfy topic is empty",
                            channel.id
                        )
                    }
                    NtfyConfigError::InvalidTopic(topic) => {
                        format!(
                            "notifications[{idx}].topic '{topic}' is invalid (must not contain whitespace, '/', '?', or '#')"
                        )
                    }
                    NtfyConfigError::PriorityOutOfRange(priority) => {
                        format!(
                            "notifications[{idx}].priority {priority} is out of range ({MIN_NTFY_PRIORITY}..={MAX_NTFY_PRIORITY})"
                        )
                    }
                    NtfyConfigError::Auth(NtfyAuthConfigError::Conflict) => {
                        format!(
                            "notifications[{idx}] ('{}') has conflicting auth settings: token cannot be combined with username/password",
                            channel.id
                        )
                    }
                    NtfyConfigError::Auth(
                        NtfyAuthConfigError::MissingUsername | NtfyAuthConfigError::MissingPassword,
                    ) => {
                        format!(
                            "notifications[{idx}] ('{}') has incomplete basic auth: both username and password must be set",
                            channel.id
                        )
                    }
                });
            }
        }
    }
    Ok(())
}

// ── Metadata ──

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "snake_case")]
pub struct MetadataConfig {
    pub tmdb: TmdbConfig,
    pub llm: LlmConfig,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "snake_case")]
pub struct TmdbConfig {
    pub api_key: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "snake_case")]
pub struct LlmConfig {
    pub api_key: String,
    pub base_url: String,
    pub model: String,
}

impl LlmConfig {
    pub fn is_configured(&self) -> bool {
        !self.api_key.is_empty() && !self.base_url.is_empty() && !self.model.is_empty()
    }
}

// ── Media ──

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "snake_case")]
pub struct MediaConfig {
    pub local_path: String,
    pub server: MediaServerConfig,
    pub emby: EmbyConfig,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "snake_case")]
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
#[serde(default, deny_unknown_fields, rename_all = "snake_case")]
pub struct EmbyConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    pub notify: EmbyNotifyConfig,
    pub proxy: EmbyProxyConfig,
    pub webhook: EmbyWebhookConfig,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "snake_case")]
pub struct EmbyNotifyConfig {
    pub enable: bool,
    pub path_mapping: EmbyPathMappingConfig,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "snake_case")]
pub struct EmbyPathMappingConfig {
    pub local_prefix: String,
    pub emby_prefix: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "snake_case")]
pub struct EmbyProxyConfig {
    pub enable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

#[derive(Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "snake_case")]
pub struct EmbyWebhookConfig {
    pub enable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

impl std::fmt::Debug for EmbyWebhookConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EmbyWebhookConfig")
            .field("enable", &self.enable)
            .field(
                "token",
                &if self.get_token().is_some() {
                    Some("[REDACTED]")
                } else {
                    None
                },
            )
            .finish()
    }
}

impl EmbyWebhookConfig {
    pub fn get_token(&self) -> Option<&str> {
        trimmed_non_empty(self.token.as_deref())
    }
}

// ── Console ──

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "snake_case")]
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

// ── Manager & Parsing ──

pub fn parse_app_config_yaml(raw: &str) -> AppResult<AppConfig> {
    if raw.trim().is_empty() {
        return Ok(AppConfig::default());
    }

    let value: serde_yaml::Value = serde_yaml::from_str(raw)
        .map_err(|e| AppError::InvalidParameter(format!("parse config file error, {e}")))?;

    if let serde_yaml::Value::Mapping(map) = &value {
        let mut found_legacy = Vec::new();
        for (legacy_key, target_path) in LEGACY_TOP_LEVEL_KEYS {
            if map.contains_key(serde_yaml::Value::String((*legacy_key).to_owned())) {
                found_legacy.push(format!("{legacy_key} -> {target_path}"));
            }
        }
        if !found_legacy.is_empty() {
            return Err(AppError::InvalidParameter(format!(
                "检测到旧版平铺 config.yaml 顶级配置键，请按新版功能聚合结构迁移后重启（参考 ADR-0010）：{}",
                found_legacy.join("; ")
            )));
        }
    }

    let config: AppConfig = serde_yaml::from_value(value)
        .map_err(|e| AppError::InvalidParameter(format!("parse config file error, {e}")))?;
    validate_drives_config(&config.drives).map_err(AppError::InvalidParameter)?;
    validate_source_sites_config(&config.sources.sites).map_err(AppError::InvalidParameter)?;
    validate_notifications_config(&config.notifications).map_err(AppError::InvalidParameter)?;
    Ok(config)
}

#[derive(Default)]
pub struct Manager {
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

    pub fn get_media_config(&self) -> &MediaConfig {
        &self.app_config.media
    }

    pub fn get_media_server_config(&self) -> &MediaServerConfig {
        &self.app_config.media.server
    }

    pub fn get_emby_config(&self) -> &EmbyConfig {
        &self.app_config.media.emby
    }

    pub fn get_console_config(&self) -> &ConsoleConfig {
        &self.app_config.console
    }

    pub fn get_drives(&self) -> &[DriveConfig] {
        &self.app_config.drives
    }

    #[cfg(test)]
    pub fn get_sources_config(&self) -> &SourcesConfig {
        &self.app_config.sources
    }

    pub fn get_pan115_parser_config(&self) -> &Pan115ParserConfig {
        &self.app_config.sources.parsers.pan115
    }

    #[cfg(test)]
    pub fn get_notifications(&self) -> &[NotificationChannelConfig] {
        &self.app_config.notifications
    }

    pub fn get_tmdb_config(&self) -> &TmdbConfig {
        &self.app_config.metadata.tmdb
    }

    pub fn get_llm_config(&self) -> &LlmConfig {
        &self.app_config.metadata.llm
    }

    pub fn get_telegram_source_config(&self) -> &TelegramSourceConfig {
        &self.app_config.sources.telegram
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

impl std::str::FromStr for Manager {
    type Err = AppError;

    fn from_str(data_dir: &str) -> Result<Self, Self::Err> {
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

        let raw = std::fs::read_to_string(config_file.as_str())?;
        let config = parse_app_config_yaml(&raw)?;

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
    pub fn is_notify_enabled(&self) -> bool {
        self.notify.enable
    }

    pub fn is_proxy_enabled(&self) -> bool {
        self.proxy.enable
    }

    pub fn get_server_url(&self) -> Option<String> {
        normalized_url(self.server_url.as_deref())
    }

    pub fn get_api_key(&self) -> Option<&str> {
        trimmed_non_empty(self.api_key.as_deref())
    }

    pub fn get_local_prefix(&self) -> &str {
        self.notify.path_mapping.local_prefix.as_str()
    }

    pub fn get_emby_prefix(&self) -> &str {
        self.notify.path_mapping.emby_prefix.as_str()
    }

    pub fn is_webhook_enabled(&self) -> bool {
        self.webhook.enable
    }

    pub fn get_webhook_token(&self) -> Option<&str> {
        self.webhook.get_token()
    }
}

impl EmbyProxyConfig {
    pub fn get_host(&self) -> &str {
        normalized_or_default(self.host.as_deref(), "0.0.0.0")
    }

    pub fn get_port(&self) -> u16 {
        self.port.unwrap_or(8097)
    }

    pub fn get_addr(&self) -> String {
        format!("{}:{}", self.get_host(), self.get_port())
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

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
