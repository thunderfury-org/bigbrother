use crate::application::ports::RegisteredDrive;
use crate::domain::share::FileHash;
use crate::error::{AppError, AppResult};
use tracing::error;

use super::TransferWorkflow;

impl TransferWorkflow {
    pub(super) async fn transfer_raw_file_with_retry(
        &self,
        drive: &RegisteredDrive,
        remote_dir: &str,
        parent_dir_id: &mut String,
        file_name: &str,
        size: u64,
        hash: &FileHash,
    ) -> AppResult<Option<String>> {
        let first = drive
            .gateway
            .upload(parent_dir_id.as_str(), file_name, hash, size)
            .await;

        let result = match first {
            Err(AppError::NotFound(_)) => {
                *parent_dir_id = self
                    .heal_stale_drive_dir(drive, remote_dir, parent_dir_id.as_str())
                    .await?;
                drive
                    .gateway
                    .upload(parent_dir_id.as_str(), file_name, hash, size)
                    .await
            }
            other => other,
        };

        result.inspect_err(|error| {
            error!("Failed to transfer file {}, error: {}", file_name, error);
        })
    }
}
