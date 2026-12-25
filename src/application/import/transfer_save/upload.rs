use tracing::error;

use crate::application::import::ImportRouteContext;
use crate::application::import::library::TransferMethod;
use crate::application::ports::{RegisteredDrive, ShareSaveFileRequest, TransferSavedFile};
use bigbrother_domain::error::{AppError, AppResult};
use bigbrother_domain::share::RawFile;

use super::TransferWorkflow;

impl TransferWorkflow {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn transfer_raw_file_with_retry_method(
        &self,
        drive: &RegisteredDrive,
        remote_dir: &str,
        parent_dir_id: &mut String,
        file_name: &str,
        raw_file: &RawFile,
        method: TransferMethod,
        route: &ImportRouteContext,
    ) -> AppResult<Option<TransferSavedFile>> {
        let first = self
            .execute_raw_file_transfer(
                drive,
                parent_dir_id.as_str(),
                file_name,
                raw_file,
                method,
                route,
            )
            .await;

        let result = match first {
            Err(AppError::NotFound(_)) => {
                *parent_dir_id = self
                    .heal_stale_drive_dir(drive, remote_dir, parent_dir_id.as_str())
                    .await?;
                self.execute_raw_file_transfer(
                    drive,
                    parent_dir_id.as_str(),
                    file_name,
                    raw_file,
                    method,
                    route,
                )
                .await
            }
            other => other,
        };

        result.inspect_err(|error| {
            error!("Failed to transfer file {}, error: {}", file_name, error);
        })
    }

    async fn execute_raw_file_transfer(
        &self,
        drive: &RegisteredDrive,
        parent_dir_id: &str,
        file_name: &str,
        raw_file: &RawFile,
        method: TransferMethod,
        route: &ImportRouteContext,
    ) -> AppResult<Option<TransferSavedFile>> {
        match method {
            TransferMethod::ShareSave => {
                drive
                    .gateway
                    .save_from_share_with_meta(&ShareSaveFileRequest {
                        share_url: route.share_url.clone().unwrap_or_default(),
                        source_file_id: raw_file.id.clone(),
                        source_file_token: raw_file.source_file_token.clone(),
                        source_file_name: Some(raw_file.name.clone()),
                        target_parent_dir_id: parent_dir_id.to_owned(),
                        target_file_name: file_name.to_owned(),
                        hash: raw_file.hash.clone(),
                        size: raw_file.size,
                    })
                    .await
            }
            TransferMethod::Upload => Ok(drive
                .gateway
                .upload(parent_dir_id, file_name, &raw_file.hash, raw_file.size)
                .await?
                .map(|remote_file_id| TransferSavedFile {
                    remote_file_id,
                    provider_meta_json: None,
                })),
        }
    }
}
