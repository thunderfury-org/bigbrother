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
    domain::drive::DriveProviderKind,
    error::{AppError, AppResult},
    interface::cli::config::{
        AppConfig, DEFAULT_DRIVE_PRIORITY, DEFAULT_OPENLIST_AUTH_SERVER_BASE_URL, DriveConfig,
        DriveProviderSettings, EmbyPathMappingConfig, Pan115DriveConfig, Pan123DriveConfig,
        QuarkDriveConfig, is_valid_drive_id,
    },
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
    NotFound(String),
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
    Drives,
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
            "drives" => Ok(Self::Drives),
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
        auth_server_base_url: String,
        client_id: String,
        refresh_token: SecretStatus,
    },
    Quark {
        cookie: SecretStatus,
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

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DrivesPatch {
    drives: Vec<DrivePatch>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DrivePatch {
    #[serde(default)]
    id: Option<String>,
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
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReorderDrivesPatch {
    drive_ids: Vec<String>,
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

    pub(crate) fn list_drives(&self) -> AppResult<Vec<DriveConfigView>> {
        let disk_config = self.load_from_disk()?;
        Ok(disk_config.drives.iter().map(drive_config_view).collect())
    }

    pub(crate) async fn update_section(
        &self,
        section: &str,
        payload: serde_json::Value,
    ) -> Result<ConfigView, ConfigUpdateError> {
        let parsed_section = EditableSection::parse(section)?;

        self.mutate_config(parsed_section, move |candidate, errors| {
            apply_section_patch(candidate, parsed_section, payload, errors)
        })
        .await
    }

    pub(crate) async fn create_drive(
        &self,
        payload: serde_json::Value,
    ) -> Result<ConfigView, ConfigUpdateError> {
        self.mutate_config(EditableSection::Drives, move |candidate, errors| {
            let patch: DrivePatch = parse_patch(payload)?;
            let id = patch.id.as_deref().map(str::trim).unwrap_or("").to_owned();
            if !is_valid_drive_id(&id) {
                errors.push(FieldValidationError {
                    field: "id".to_owned(),
                    message:
                        "网盘 ID 不能为空，须为 1..=64 位字母/数字/下划线/连字符，且不能为 reorder"
                            .to_owned(),
                });
            } else if candidate.drives.iter().any(|existing| existing.id == id) {
                errors.push(FieldValidationError {
                    field: "id".to_owned(),
                    message: format!("网盘 ID `{id}` 已存在"),
                });
            }

            if let Some(drive) = build_drive_from_patch(id, patch, None, "", errors) {
                candidate.drives.push(drive);
            }
            Ok(())
        })
        .await
    }

    pub(crate) async fn update_drive(
        &self,
        drive_id: &str,
        payload: serde_json::Value,
    ) -> Result<ConfigView, ConfigUpdateError> {
        let target_id = drive_id.trim().to_owned();
        self.mutate_config(EditableSection::Drives, move |candidate, errors| {
            let patch: DrivePatch = parse_patch(payload)?;
            let Some(idx) = candidate
                .drives
                .iter()
                .position(|existing| existing.id == target_id)
            else {
                return Err(ConfigUpdateError::NotFound(format!(
                    "drive `{target_id}` not found"
                )));
            };

            if let Some(body_id) = patch.id.as_deref().map(str::trim)
                && !body_id.is_empty()
                && body_id != target_id
            {
                errors.push(FieldValidationError {
                    field: "id".to_owned(),
                    message: "请求体中的网盘 ID 与路径中的 ID 不一致".to_owned(),
                });
            }

            let existing = candidate.drives[idx].clone();
            if let Some(updated) =
                build_drive_from_patch(target_id, patch, Some(&existing), "", errors)
            {
                candidate.drives[idx] = updated;
            }
            Ok(())
        })
        .await
    }

    pub(crate) async fn delete_drive(
        &self,
        drive_id: &str,
    ) -> Result<ConfigView, ConfigUpdateError> {
        let target_id = drive_id.trim().to_owned();
        self.mutate_config(EditableSection::Drives, move |candidate, _errors| {
            let Some(idx) = candidate
                .drives
                .iter()
                .position(|existing| existing.id == target_id)
            else {
                return Err(ConfigUpdateError::NotFound(format!(
                    "drive `{target_id}` not found"
                )));
            };
            candidate.drives.remove(idx);
            Ok(())
        })
        .await
    }

    pub(crate) async fn reorder_drives(
        &self,
        payload: serde_json::Value,
    ) -> Result<ConfigView, ConfigUpdateError> {
        self.mutate_config(EditableSection::Drives, move |candidate, errors| {
            let patch: ReorderDrivesPatch = parse_patch(payload)?;
            let expected_count = candidate.drives.len();
            if patch.drive_ids.len() != expected_count {
                errors.push(FieldValidationError {
                    field: "drive_ids".to_owned(),
                    message: format!(
                        "排序列表长度 ({}) 必须与当前网盘数量 ({expected_count}) 一致",
                        patch.drive_ids.len()
                    ),
                });
                return Ok(());
            }

            let mut reordered = Vec::with_capacity(expected_count);
            let mut seen = std::collections::HashSet::with_capacity(expected_count);
            for raw_id in &patch.drive_ids {
                let id = raw_id.trim();
                if !seen.insert(id.to_owned()) {
                    errors.push(FieldValidationError {
                        field: "drive_ids".to_owned(),
                        message: format!("排序列表包含重复网盘 ID `{id}`"),
                    });
                    return Ok(());
                }
                let Some(drive) = candidate.drives.iter().find(|d| d.id == id).cloned() else {
                    errors.push(FieldValidationError {
                        field: "drive_ids".to_owned(),
                        message: format!("排序列表包含未知网盘 ID `{id}`"),
                    });
                    return Ok(());
                };
                reordered.push(drive);
            }

            for (idx, drive) in reordered.iter_mut().enumerate() {
                drive.priority = ((expected_count - idx) as i32) * DEFAULT_DRIVE_PRIORITY;
            }
            candidate.drives = reordered;
            Ok(())
        })
        .await
    }

    async fn mutate_config<F>(
        &self,
        section: EditableSection,
        mutator: F,
    ) -> Result<ConfigView, ConfigUpdateError>
    where
        F: FnOnce(&mut AppConfig, &mut Vec<FieldValidationError>) -> Result<(), ConfigUpdateError>,
    {
        let _guard = self.write_lock.lock().await;
        let mut candidate = self.load_from_disk()?;
        let mut errors = Vec::new();

        mutator(&mut candidate, &mut errors)?;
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
                .on_section_updated(section, &previous_runtime, &candidate)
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
        EditableSection::Drives => {
            let patch: DrivesPatch = parse_patch(payload)?;
            let mut seen_ids = std::collections::HashSet::with_capacity(patch.drives.len());
            let mut updated_drives = Vec::with_capacity(patch.drives.len());
            for (idx, item) in patch.drives.into_iter().enumerate() {
                let prefix = format!("drives[{idx}].");
                let id = item.id.as_deref().map(str::trim).unwrap_or("").to_owned();
                if !is_valid_drive_id(&id) {
                    errors.push(FieldValidationError {
                        field: format!("{prefix}id"),
                        message: "网盘 ID 不能为空，须为 1..=64 位字母/数字/下划线/连字符，且不能为 reorder".to_owned(),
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

fn drive_config_view(drive: &DriveConfig) -> DriveConfigView {
    let settings = match &drive.settings {
        DriveProviderSettings::Pan123(cfg) => DriveProviderView::Pan123 {
            username: cfg.username.clone(),
            password: mask_password(&cfg.password),
            auth_server_base_url: cfg.auth_server_base_url.clone(),
        },
        DriveProviderSettings::Pan115(cfg) => DriveProviderView::Pan115 {
            auth_server_base_url: cfg.auth_server_base_url.clone(),
            client_id: cfg.client_id.clone(),
            refresh_token: mask_secret(&cfg.refresh_token),
        },
        DriveProviderSettings::Quark(cfg) => DriveProviderView::Quark {
            cookie: mask_secret(&cfg.cookie),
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

fn build_drive_from_patch(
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
            DriveProviderSettings::Pan115(Pan115DriveConfig {
                auth_server_base_url,
                client_id: patch.client_id.trim().to_owned(),
                refresh_token,
            })
        }
        DriveProviderKind::Quark => {
            let prev = existing.and_then(|d| match &d.settings {
                DriveProviderSettings::Quark(cfg) => Some(cfg),
                _ => None,
            });
            let mut cookie = prev.map(|p| p.cookie.clone()).unwrap_or_default();
            apply_secret_update(
                &mut cookie,
                patch.cookie,
                &format!("{field_prefix}cookie"),
                true,
                errors,
            );
            DriveProviderSettings::Quark(QuarkDriveConfig { cookie })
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
