use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::interface::cli::config::{
    AppConfig, DriveConfig, DriveProviderSettings, EmbyPathMappingConfig,
};

const READONLY_SECTIONS: &[&str] = &["console"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SecretStatus {
    pub configured: bool,
    pub preview: Option<String>,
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
    pub drives: Vec<DriveConfigView>,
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
pub(crate) struct DriveConfigView {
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
pub(crate) enum DriveProviderView {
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

fn pending_restart_sections(startup_snapshot: &AppConfig, current: &AppConfig) -> Vec<String> {
    let mut pending = Vec::new();
    if media_server_restart_key(startup_snapshot) != media_server_restart_key(current) {
        pending.push("media_server".to_owned());
    }
    if emby_proxy_restart_key(startup_snapshot) != emby_proxy_restart_key(current) {
        pending.push("emby_proxy".to_owned());
    }
    if console_restart_key(startup_snapshot) != console_restart_key(current) {
        pending.push("console".to_owned());
    }
    pending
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
