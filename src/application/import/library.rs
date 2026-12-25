use std::collections::HashSet;

use tracing::info;

use crate::application::ports::{DriveDirInput, LibraryFileWithDriveRecord, RegisteredDrive};
use bigbrother_domain::drive::DriveProviderKind;
use bigbrother_domain::error::{AppError, AppResult};
use bigbrother_domain::import::policy::should_skip_existing_video_size;
use bigbrother_domain::library::LibraryFileRole;
use bigbrother_domain::library::path_mapping::normalize_remote_path;
use bigbrother_domain::share::FileHash;

use super::{ImportRouteContext, TransferWorkflow};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TransferMethod {
    ShareSave,
    Upload,
}

#[derive(Clone)]
pub(super) struct CandidateDriveAttempt {
    pub drive: RegisteredDrive,
    pub method: TransferMethod,
}

pub(super) fn join_remote_dir(drive_remote_root: &str, rel_dir_path: &str) -> String {
    let clean_root = normalize_remote_path(drive_remote_root);
    let clean_rel = rel_dir_path.trim().trim_matches('/');
    if clean_rel.is_empty() {
        clean_root
    } else if clean_root == "/" {
        normalize_remote_path(&format!("/{clean_rel}"))
    } else {
        normalize_remote_path(&format!("{clean_root}/{clean_rel}"))
    }
}

fn dir_leaf_name(normalized_remote_path: &str) -> String {
    if normalized_remote_path == "/" {
        String::new()
    } else {
        normalized_remote_path
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_owned()
    }
}

pub(super) fn has_equal_or_larger_video(
    records: &[LibraryFileWithDriveRecord],
    incoming_size: u64,
) -> bool {
    should_skip_existing_video_size(
        records
            .iter()
            .filter(|r| r.library_file.file_role == LibraryFileRole::Video)
            .map(|r| r.library_file.size),
        incoming_size,
    )
}

impl TransferWorkflow {
    pub(super) fn candidate_drives_for_route(
        &self,
        route: &ImportRouteContext,
        video_hash: &FileHash,
    ) -> AppResult<Vec<CandidateDriveAttempt>> {
        let mut enabled = self.drive_registry.list_enabled_drives();
        if enabled.is_empty() {
            return Err(AppError::InvalidParameter(
                "no enabled library drive configured".into(),
            ));
        }
        enabled.sort_by_key(|a| std::cmp::Reverse(a.priority));

        let mut attempts = Vec::with_capacity(enabled.len());
        let mut tried_drive_ids = HashSet::new();
        let mut missing_cookie_provider: Option<DriveProviderKind> = None;

        if let Some(share_provider) = route.share_provider {
            for drive in &enabled {
                if drive.provider == share_provider
                    && drive.capabilities.supports_same_provider_share_save
                {
                    if drive.gateway.is_share_save_ready() {
                        tried_drive_ids.insert(drive.drive_id.clone());
                        attempts.push(CandidateDriveAttempt {
                            drive: drive.clone(),
                            method: TransferMethod::ShareSave,
                        });
                    } else if matches!(
                        share_provider,
                        DriveProviderKind::Pan115 | DriveProviderKind::Quark
                    ) {
                        missing_cookie_provider = Some(share_provider);
                    }
                }
            }
        }

        for drive in enabled {
            if tried_drive_ids.contains(&drive.drive_id) {
                continue;
            }
            if drive.capabilities.supports_hash(video_hash) {
                attempts.push(CandidateDriveAttempt {
                    drive,
                    method: TransferMethod::Upload,
                });
            }
        }

        if attempts.is_empty()
            && let Some(provider) = missing_cookie_provider
        {
            let message = match provider {
                DriveProviderKind::Pan115 => {
                    "已启用 115 网盘未配置有效 Cookie，请先扫码授权或在设置中填写 Cookie 后再导入 115 分享链接"
                }
                DriveProviderKind::Quark => {
                    "已启用夸克网盘未配置有效 Cookie，请在设置中填写夸克 Cookie 后再导入夸克分享链接"
                }
                DriveProviderKind::Pan123 => "已启用 123 云盘暂不可用于同源分享转存",
            };
            return Err(AppError::InvalidParameter(message.to_owned()));
        }

        Ok(attempts)
    }

    pub(super) async fn resolve_or_ensure_drive_dir(
        &self,
        drive: &RegisteredDrive,
        remote_dir: &str,
    ) -> AppResult<String> {
        let norm_dir = normalize_remote_path(remote_dir);
        if let Some(dir_id) = self
            .media_library
            .resolve_drive_dir_id(&drive.drive_id, &norm_dir)
            .await?
        {
            return Ok(dir_id);
        }

        let _dir_guard = self
            .lock_coordinator
            .acquire_drive_dir(&drive.drive_id, &norm_dir)
            .await?;

        if let Some(dir_id) = self
            .media_library
            .resolve_drive_dir_id(&drive.drive_id, &norm_dir)
            .await?
        {
            return Ok(dir_id);
        }

        info!(
            drive_id = %drive.drive_id,
            remote_dir = %norm_dir,
            "Ensuring remote directory in drive library"
        );
        let dir_id = drive.gateway.ensure_dir(&norm_dir).await?;
        self.media_library
            .upsert_drive_dirs(
                &drive.drive_id,
                &[DriveDirInput {
                    remote_file_id: dir_id.clone(),
                    parent_remote_file_id: None,
                    file_name: dir_leaf_name(&norm_dir),
                    remote_path: norm_dir,
                }],
            )
            .await?;
        Ok(dir_id)
    }

    pub(super) async fn heal_stale_drive_dir(
        &self,
        drive: &RegisteredDrive,
        remote_dir: &str,
        stale_dir_id: &str,
    ) -> AppResult<String> {
        let norm_dir = normalize_remote_path(remote_dir);
        let _dir_guard = self
            .lock_coordinator
            .acquire_drive_dir(&drive.drive_id, &norm_dir)
            .await?;

        if let Some(current_id) = self
            .media_library
            .resolve_drive_dir_id(&drive.drive_id, &norm_dir)
            .await?
            && current_id != stale_dir_id
        {
            return Ok(current_id);
        }

        info!(
            drive_id = %drive.drive_id,
            remote_dir = %norm_dir,
            stale_dir_id = %stale_dir_id,
            "Healing stale remote directory cache"
        );
        self.media_library
            .invalidate_drive_dir_subtree(&drive.drive_id, &norm_dir)
            .await?;
        drive
            .gateway
            .invalidate_dir_cache(stale_dir_id, &norm_dir)
            .await;

        let fresh_dir_id = drive.gateway.ensure_dir(&norm_dir).await?;
        self.media_library
            .upsert_drive_dirs(
                &drive.drive_id,
                &[DriveDirInput {
                    remote_file_id: fresh_dir_id.clone(),
                    parent_remote_file_id: None,
                    file_name: dir_leaf_name(&norm_dir),
                    remote_path: norm_dir,
                }],
            )
            .await?;
        Ok(fresh_dir_id)
    }
}
