mod patch;
mod validate;
mod views;

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};

use tokio::sync::Mutex;

use crate::interface::cli::config::{
    AppConfig, DEFAULT_DRIVE_PRIORITY, is_valid_instance_id, parse_app_config_yaml,
};
use bigbrother_domain::error::{AppError, AppResult};

use self::{
    patch::{
        DrivePatch, NotificationChannelPatch, ReorderDrivesPatch, SourceSitePatch,
        apply_section_patch, build_drive_from_patch, build_notification_from_patch,
        build_source_site_from_patch, parse_patch,
    },
    views::{
        build_config_view, drive_config_view, notification_channel_view, source_site_config_view,
    },
};

#[cfg(test)]
use self::views::{SecretStatus, mask_password, mask_secret};
pub(crate) use self::{
    validate::FieldValidationError,
    views::{ConfigView, DriveConfigView, NotificationChannelView, SourceSiteView},
};

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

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
    SourcesTelegram,
    SourcesSites,
    SourcesParsers,
    Notifications,
    Metadata,
    MediaLocal,
    MediaServer,
    MediaEmby,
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
            "sources.telegram" => Ok(Self::SourcesTelegram),
            "sources.sites" => Ok(Self::SourcesSites),
            "sources.parsers" => Ok(Self::SourcesParsers),
            "notifications" => Ok(Self::Notifications),
            "metadata" => Ok(Self::Metadata),
            "media.local" => Ok(Self::MediaLocal),
            "media.server" => Ok(Self::MediaServer),
            "media.emby" => Ok(Self::MediaEmby),
            _ => Err(ConfigUpdateError::UnknownSection(raw.to_owned())),
        }
    }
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

    pub(crate) fn list_source_sites(&self) -> AppResult<Vec<SourceSiteView>> {
        let disk_config = self.load_from_disk()?;
        Ok(disk_config
            .sources
            .sites
            .iter()
            .map(source_site_config_view)
            .collect())
    }

    pub(crate) fn list_notifications(&self) -> AppResult<Vec<NotificationChannelView>> {
        let disk_config = self.load_from_disk()?;
        Ok(disk_config
            .notifications
            .iter()
            .map(notification_channel_view)
            .collect())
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
            if !is_valid_instance_id(&id) {
                errors.push(FieldValidationError {
                    field: "id".to_owned(),
                    message:
                        "网盘 ID 不能为空，须为 1 至 64 位字母/数字/下划线/连字符，且不能为 reorder"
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

    pub(crate) async fn create_source_site(
        &self,
        payload: serde_json::Value,
    ) -> Result<ConfigView, ConfigUpdateError> {
        self.mutate_config(EditableSection::SourcesSites, move |candidate, errors| {
            let patch: SourceSitePatch = parse_patch(payload)?;
            let id = patch.id.as_deref().map(str::trim).unwrap_or("").to_owned();
            if !is_valid_instance_id(&id) {
                errors.push(FieldValidationError {
                    field: "id".to_owned(),
                    message:
                        "站点 ID 不能为空，须为 1 至 64 位字母/数字/下划线/连字符，且不能为 reorder"
                            .to_owned(),
                });
            } else if candidate
                .sources
                .sites
                .iter()
                .any(|existing| existing.id == id)
            {
                errors.push(FieldValidationError {
                    field: "id".to_owned(),
                    message: format!("站点 ID `{id}` 已存在"),
                });
            }

            if let Some(site) = build_source_site_from_patch(id, patch, None, "", errors) {
                candidate.sources.sites.push(site);
            }
            Ok(())
        })
        .await
    }

    pub(crate) async fn update_source_site(
        &self,
        site_id: &str,
        payload: serde_json::Value,
    ) -> Result<ConfigView, ConfigUpdateError> {
        let target_id = site_id.trim().to_owned();
        self.mutate_config(EditableSection::SourcesSites, move |candidate, errors| {
            let patch: SourceSitePatch = parse_patch(payload)?;
            let Some(idx) = candidate
                .sources
                .sites
                .iter()
                .position(|existing| existing.id == target_id)
            else {
                return Err(ConfigUpdateError::NotFound(format!(
                    "source site `{target_id}` not found"
                )));
            };

            if let Some(body_id) = patch.id.as_deref().map(str::trim)
                && !body_id.is_empty()
                && body_id != target_id
            {
                errors.push(FieldValidationError {
                    field: "id".to_owned(),
                    message: "请求体中的站点 ID 与路径中的 ID 不一致".to_owned(),
                });
            }

            let existing = candidate.sources.sites[idx].clone();
            if let Some(updated) =
                build_source_site_from_patch(target_id, patch, Some(&existing), "", errors)
            {
                candidate.sources.sites[idx] = updated;
            }
            Ok(())
        })
        .await
    }

    pub(crate) async fn delete_source_site(
        &self,
        site_id: &str,
    ) -> Result<ConfigView, ConfigUpdateError> {
        let target_id = site_id.trim().to_owned();
        self.mutate_config(EditableSection::SourcesSites, move |candidate, _errors| {
            let Some(idx) = candidate
                .sources
                .sites
                .iter()
                .position(|existing| existing.id == target_id)
            else {
                return Err(ConfigUpdateError::NotFound(format!(
                    "source site `{target_id}` not found"
                )));
            };
            candidate.sources.sites.remove(idx);
            Ok(())
        })
        .await
    }

    pub(crate) async fn create_notification(
        &self,
        payload: serde_json::Value,
    ) -> Result<ConfigView, ConfigUpdateError> {
        self.mutate_config(EditableSection::Notifications, move |candidate, errors| {
            let patch: NotificationChannelPatch = parse_patch(payload)?;
            let id = patch.id.as_deref().map(str::trim).unwrap_or("").to_owned();
            if !is_valid_instance_id(&id) {
                errors.push(FieldValidationError {
                    field: "id".to_owned(),
                    message:
                        "渠道 ID 不能为空，须为 1 至 64 位字母/数字/下划线/连字符，且不能为 reorder"
                            .to_owned(),
                });
            } else if candidate
                .notifications
                .iter()
                .any(|existing| existing.id == id)
            {
                errors.push(FieldValidationError {
                    field: "id".to_owned(),
                    message: format!("渠道 ID `{id}` 已存在"),
                });
            }

            if let Some(ch) = build_notification_from_patch(id, patch, None, "", errors) {
                candidate.notifications.push(ch);
            }
            Ok(())
        })
        .await
    }

    pub(crate) async fn update_notification(
        &self,
        channel_id: &str,
        payload: serde_json::Value,
    ) -> Result<ConfigView, ConfigUpdateError> {
        let target_id = channel_id.trim().to_owned();
        self.mutate_config(EditableSection::Notifications, move |candidate, errors| {
            let patch: NotificationChannelPatch = parse_patch(payload)?;
            let Some(idx) = candidate
                .notifications
                .iter()
                .position(|existing| existing.id == target_id)
            else {
                return Err(ConfigUpdateError::NotFound(format!(
                    "notification channel `{target_id}` not found"
                )));
            };

            if let Some(body_id) = patch.id.as_deref().map(str::trim)
                && !body_id.is_empty()
                && body_id != target_id
            {
                errors.push(FieldValidationError {
                    field: "id".to_owned(),
                    message: "请求体中的渠道 ID 与路径中的 ID 不一致".to_owned(),
                });
            }

            let existing = candidate.notifications[idx].clone();
            if let Some(updated) =
                build_notification_from_patch(target_id, patch, Some(&existing), "", errors)
            {
                candidate.notifications[idx] = updated;
            }
            Ok(())
        })
        .await
    }

    pub(crate) async fn delete_notification(
        &self,
        channel_id: &str,
    ) -> Result<ConfigView, ConfigUpdateError> {
        let target_id = channel_id.trim().to_owned();
        self.mutate_config(EditableSection::Notifications, move |candidate, _errors| {
            let Some(idx) = candidate
                .notifications
                .iter()
                .position(|existing| existing.id == target_id)
            else {
                return Err(ConfigUpdateError::NotFound(format!(
                    "notification channel `{target_id}` not found"
                )));
            };
            candidate.notifications.remove(idx);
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
        if section == EditableSection::Drives
            && errors.is_empty()
            && let Err(msg) =
                crate::interface::cli::config::validate_drives_config(&candidate.drives)
        {
            errors.push(FieldValidationError {
                field: "drives".to_owned(),
                message: msg,
            });
        }
        if section == EditableSection::SourcesSites
            && errors.is_empty()
            && let Err(msg) = crate::interface::cli::config::validate_source_sites_config(
                &candidate.sources.sites,
            )
        {
            errors.push(FieldValidationError {
                field: "sites".to_owned(),
                message: msg,
            });
        }
        if section == EditableSection::Notifications
            && errors.is_empty()
            && let Err(msg) = crate::interface::cli::config::validate_notifications_config(
                &candidate.notifications,
            )
        {
            errors.push(FieldValidationError {
                field: "notifications".to_owned(),
                message: msg,
            });
        }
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
        parse_app_config_yaml(&raw).map_err(|err| match err {
            AppError::InvalidParameter(msg) => AppError::InvalidParameter(format!(
                "config file {} error: {msg}",
                self.config_path.display()
            )),
            other => other,
        })
    }

    fn build_view(&self, config: &AppConfig) -> ConfigView {
        build_config_view(&self.config_path, &self.startup_snapshot, config)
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
#[path = "../config_coordinator_tests.rs"]
mod tests;
