use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::config::{
    AppConfig, DriveConfig, DriveProviderSettings, EmbyPathMappingConfig,
    NotificationChannelConfig, NotificationProviderSettings, SourceSiteConfig, SourceSiteSettings,
};

const READONLY_SECTIONS: &[&str] = &["console"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretStatus {
    pub configured: bool,
    pub preview: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConfigView {
    pub config_path: String,
    pub pending_restart_sections: Vec<String>,
    pub readonly_sections: Vec<String>,
    pub sections: ConfigSectionsView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConfigSectionsView {
    pub drives: Vec<DriveConfigView>,
    pub sources: SourcesConfigView,
    pub notifications: Vec<NotificationChannelView>,
    pub metadata: MetadataConfigView,
    pub media: MediaConfigView,
    pub console: ConsoleConfigView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DriveConfigView {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub priority: i32,
    pub remote_path: String,
    #[serde(flatten)]
    pub settings: DriveProviderView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "provider", rename_all = "snake_case")]
pub enum DriveProviderView {
    Pan123 {
        username: String,
        password: SecretStatus,
        auth_server_base_url: String,
    },
    Pan115 {
        client_id: String,
        refresh_token: SecretStatus,
        cookie: SecretStatus,
    },
    Quark {
        cookie: SecretStatus,
        refresh_token: SecretStatus,
        device_id: String,
        tv_auth_server_base_url: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourcesConfigView {
    pub telegram: TelegramSourceConfigView,
    pub sites: Vec<SourceSiteView>,
    pub parsers: SourceParsersConfigView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TelegramSourceConfigView {
    pub enabled: bool,
    pub bot_token: SecretStatus,
    pub user_id: i64,
    pub api_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceSiteView {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    #[serde(flatten)]
    pub settings: SourceSiteProviderView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "provider", rename_all = "snake_case")]
pub enum SourceSiteProviderView {
    Pan1 {
        base_url: String,
        cookie: SecretStatus,
        reply_message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceParsersConfigView {
    pub pan115: Pan115ParserConfigView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Pan115ParserConfigView {
    pub request_interval_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NotificationChannelView {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    #[serde(flatten)]
    pub settings: NotificationProviderView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "provider", rename_all = "snake_case")]
pub enum NotificationProviderView {
    Telegram {
        use_source_bot: bool,
        bot_token: SecretStatus,
        chat_id: i64,
        api_url: Option<String>,
    },
    Ntfy {
        server_url: String,
        topic: String,
        token: SecretStatus,
        username: String,
        password: SecretStatus,
        title: String,
        priority: u8,
        tags: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MetadataConfigView {
    pub tmdb: TmdbConfigView,
    pub llm: LlmConfigView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TmdbConfigView {
    pub api_key: SecretStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LlmConfigView {
    pub api_key: SecretStatus,
    pub base_url: String,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MediaConfigView {
    pub local_path: String,
    pub server: MediaServerConfigView,
    pub emby: EmbyConfigView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MediaServerConfigView {
    pub host: String,
    pub port: u16,
    pub advertise_base_url: Option<String>,
    pub effective_advertise_base_url: String,
    pub strm_path_prefix: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EmbyConfigView {
    pub server_url: Option<String>,
    pub api_key: SecretStatus,
    pub notify: EmbyNotifyConfigView,
    pub proxy: EmbyProxyConfigView,
    pub webhook: EmbyWebhookConfigView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EmbyNotifyConfigView {
    pub enable: bool,
    pub path_mapping: EmbyPathMappingConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EmbyProxyConfigView {
    pub enable: bool,
    pub host: String,
    pub port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EmbyWebhookConfigView {
    pub enable: bool,
    pub token: SecretStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConsoleConfigView {
    pub enable: bool,
    pub host: String,
    pub port: u16,
    pub readonly: bool,
}

pub(super) fn build_config_view(
    config_path: &Path,
    startup_snapshot: &AppConfig,
    config: &AppConfig,
) -> ConfigView {
    ConfigView {
        config_path: config_path.display().to_string(),
        pending_restart_sections: pending_restart_sections(startup_snapshot, config),
        readonly_sections: READONLY_SECTIONS.iter().map(|s| (*s).to_owned()).collect(),
        sections: ConfigSectionsView {
            drives: config.drives.iter().map(drive_config_view).collect(),
            sources: SourcesConfigView {
                telegram: TelegramSourceConfigView {
                    enabled: config.sources.telegram.enabled,
                    bot_token: mask_secret(&config.sources.telegram.bot_token),
                    user_id: config.sources.telegram.user_id,
                    api_url: config.sources.telegram.get_api_url().map(str::to_owned),
                },
                sites: config
                    .sources
                    .sites
                    .iter()
                    .map(source_site_config_view)
                    .collect(),
                parsers: SourceParsersConfigView {
                    pan115: Pan115ParserConfigView {
                        request_interval_ms: config.sources.parsers.pan115.request_interval_ms,
                    },
                },
            },
            notifications: config
                .notifications
                .iter()
                .map(notification_channel_view)
                .collect(),
            metadata: MetadataConfigView {
                tmdb: TmdbConfigView {
                    api_key: mask_secret(&config.metadata.tmdb.api_key),
                },
                llm: LlmConfigView {
                    api_key: mask_secret(&config.metadata.llm.api_key),
                    base_url: config.metadata.llm.base_url.clone(),
                    model: config.metadata.llm.model.clone(),
                },
            },
            media: MediaConfigView {
                local_path: config.media.local_path.clone(),
                server: MediaServerConfigView {
                    host: config.media.server.get_host().to_owned(),
                    port: config.media.server.get_port(),
                    advertise_base_url: config.media.server.get_custom_advertise_base_url(),
                    effective_advertise_base_url: config.media.server.get_advertise_base_url(),
                    strm_path_prefix: config.media.server.get_strm_path_prefix().to_owned(),
                },
                emby: EmbyConfigView {
                    server_url: config.media.emby.get_server_url(),
                    api_key: mask_secret(config.media.emby.get_api_key().unwrap_or("")),
                    notify: EmbyNotifyConfigView {
                        enable: config.media.emby.is_notify_enabled(),
                        path_mapping: config.media.emby.notify.path_mapping.clone(),
                    },
                    proxy: EmbyProxyConfigView {
                        enable: config.media.emby.is_proxy_enabled(),
                        host: config.media.emby.proxy.get_host().to_owned(),
                        port: config.media.emby.proxy.get_port(),
                    },
                    webhook: EmbyWebhookConfigView {
                        enable: config.media.emby.is_webhook_enabled(),
                        token: mask_secret(config.media.emby.get_webhook_token().unwrap_or("")),
                    },
                },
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

pub(super) fn drive_config_view(drive: &DriveConfig) -> DriveConfigView {
    let settings = match &drive.settings {
        DriveProviderSettings::Pan123(cfg) => DriveProviderView::Pan123 {
            username: cfg.username.clone(),
            password: mask_password(&cfg.password),
            auth_server_base_url: cfg.auth_server_base_url.clone(),
        },
        DriveProviderSettings::Pan115(cfg) => DriveProviderView::Pan115 {
            client_id: cfg.client_id.clone(),
            refresh_token: mask_secret(&cfg.refresh_token),
            cookie: mask_secret(&cfg.cookie),
        },
        DriveProviderSettings::Quark(cfg) => DriveProviderView::Quark {
            cookie: mask_secret(&cfg.cookie),
            refresh_token: mask_secret(&cfg.refresh_token),
            device_id: cfg.device_id.clone(),
            tv_auth_server_base_url: cfg.tv_auth_server_base_url.clone(),
        },
    };
    DriveConfigView {
        id: drive.id.clone(),
        name: drive.name.clone(),
        enabled: drive.enabled,
        priority: drive.priority,
        remote_path: drive.remote_path.clone(),
        settings,
    }
}

pub(super) fn source_site_config_view(site: &SourceSiteConfig) -> SourceSiteView {
    let settings = match &site.settings {
        SourceSiteSettings::Pan1(cfg) => SourceSiteProviderView::Pan1 {
            base_url: cfg.base_url.clone(),
            cookie: mask_secret(&cfg.cookie),
            reply_message: cfg.reply_message.clone(),
        },
    };
    SourceSiteView {
        id: site.id.clone(),
        name: site.name.clone(),
        enabled: site.enabled,
        settings,
    }
}

pub(super) fn notification_channel_view(
    channel: &NotificationChannelConfig,
) -> NotificationChannelView {
    let settings = match &channel.settings {
        NotificationProviderSettings::Telegram(cfg) => NotificationProviderView::Telegram {
            use_source_bot: cfg.use_source_bot,
            bot_token: mask_secret(&cfg.bot_token),
            chat_id: cfg.chat_id,
            api_url: cfg.get_api_url().map(str::to_owned),
        },
        NotificationProviderSettings::Ntfy(cfg) => NotificationProviderView::Ntfy {
            server_url: cfg.server_url.clone(),
            topic: cfg.topic.clone(),
            token: mask_secret(&cfg.token),
            username: cfg.username.clone(),
            password: mask_password(&cfg.password),
            title: cfg.effective_title().to_owned(),
            priority: cfg.priority,
            tags: cfg.tags.clone(),
        },
    };
    NotificationChannelView {
        id: channel.id.clone(),
        name: channel.name.clone(),
        enabled: channel.enabled,
        settings,
    }
}

fn pending_restart_sections(startup_snapshot: &AppConfig, current: &AppConfig) -> Vec<String> {
    let mut pending = Vec::new();
    if media_server_restart_key(startup_snapshot) != media_server_restart_key(current) {
        pending.push("media.server".to_owned());
    }
    if emby_proxy_restart_key(startup_snapshot) != emby_proxy_restart_key(current) {
        pending.push("media.emby.proxy".to_owned());
    }
    if console_restart_key(startup_snapshot) != console_restart_key(current) {
        pending.push("console".to_owned());
    }
    pending
}

fn media_server_restart_key(config: &AppConfig) -> (String, u16, String, String) {
    let ms = &config.media.server;
    (
        ms.get_host().to_owned(),
        ms.get_port(),
        ms.get_advertise_base_url(),
        ms.get_strm_path_prefix().to_owned(),
    )
}

fn emby_proxy_restart_key(config: &AppConfig) -> (bool, String, u16) {
    let ep = &config.media.emby.proxy;
    (ep.enable, ep.get_host().to_owned(), ep.get_port())
}

fn console_restart_key(config: &AppConfig) -> (bool, String, u16) {
    let console = &config.console;
    (
        console.is_enabled(),
        console.get_host().to_owned(),
        console.get_port(),
    )
}

pub fn mask_password(value: &str) -> SecretStatus {
    SecretStatus {
        configured: !value.is_empty(),
        preview: None,
    }
}

pub fn mask_secret(value: &str) -> SecretStatus {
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
