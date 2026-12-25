use crate::infrastructure::error_conversions::map_client_request_err;
use bigbrother_clients::pan123;
use bigbrother_domain::{
    error::{AppError, AppResult},
    share::RawFile,
};

use super::{collect::collect_pan123_directory_entries, traversal::ShareTraversal};

#[derive(Clone)]
pub struct Pan123ShareService<S> {
    share_source: S,
}

pub(crate) trait Pan123ShareSource: Clone {
    fn list_share_files(
        &self,
        share_key: &str,
        share_password: &str,
        parent_id: i64,
    ) -> impl std::future::Future<Output = AppResult<Vec<pan123::File>>> + Send;
}

impl Pan123ShareSource for pan123::Client {
    async fn list_share_files(
        &self,
        share_key: &str,
        share_password: &str,
        parent_id: i64,
    ) -> AppResult<Vec<pan123::File>> {
        self.list_share_files(share_key, share_password, parent_id)
            .await
            .map_err(map_client_request_err)
    }
}

impl<S: Pan123ShareSource> Pan123ShareService<S> {
    pub fn new(share_source: S) -> Self {
        Self { share_source }
    }

    pub async fn raw_files_from_share(
        &self,
        share_key: &str,
        share_password: &str,
    ) -> AppResult<Vec<RawFile>> {
        if share_key.is_empty() {
            return Err(AppError::NotFound(
                "Can not extract share key from URL".into(),
            ));
        }

        let mut traversal = ShareTraversal::new((0, String::new()));

        while let Some((parent_id, parent_path)) = traversal.next_dir() {
            let files = self
                .share_source
                .list_share_files(share_key, share_password, parent_id)
                .await?;
            traversal.extend(collect_pan123_directory_entries(&files, &parent_path));
        }

        Ok(traversal.into_raw_files())
    }
}
