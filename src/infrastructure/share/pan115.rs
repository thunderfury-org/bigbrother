use crate::infrastructure::error_conversions::map_client_request_err;
use bigbrother_clients::pan115;
use bigbrother_domain::{
    error::{AppError, AppResult},
    share::RawFile,
};

use super::{collect::collect_pan115_directory_entries, traversal::ShareTraversal};

#[derive(Clone)]
pub struct Pan115ShareService<S> {
    share_source: S,
}

pub(crate) trait Pan115ShareSource: Clone {
    fn list_share_files(
        &self,
        share_code: &str,
        receive_code: &str,
        cid: &str,
    ) -> impl std::future::Future<Output = AppResult<Vec<pan115::FileEntry>>> + Send;
}

impl Pan115ShareSource for pan115::Client {
    async fn list_share_files(
        &self,
        share_code: &str,
        receive_code: &str,
        cid: &str,
    ) -> AppResult<Vec<pan115::FileEntry>> {
        self.list_share_files(share_code, receive_code, cid)
            .await
            .map_err(map_client_request_err)
    }
}

impl<S: Pan115ShareSource> Pan115ShareService<S> {
    pub fn new(share_source: S) -> Self {
        Self { share_source }
    }

    pub async fn raw_files_from_share(
        &self,
        share_code: &str,
        receive_code: &str,
    ) -> AppResult<Vec<RawFile>> {
        if share_code.is_empty() {
            return Err(AppError::NotFound(
                "Can not extract share code from URL".into(),
            ));
        }

        let mut traversal = ShareTraversal::new(("0".to_string(), String::new()));

        while let Some((cid, parent_path)) = traversal.next_dir() {
            let entries = self
                .share_source
                .list_share_files(share_code, receive_code, &cid)
                .await?;
            traversal.extend(collect_pan115_directory_entries(&entries, &parent_path));
        }

        Ok(traversal.into_raw_files())
    }
}
