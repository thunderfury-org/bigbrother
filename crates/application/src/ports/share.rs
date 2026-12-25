use std::sync::Arc;

use bigbrother_domain::{error::AppResult, share::RawFile};

#[async_trait::async_trait]
pub trait ShareResolver: Send + Sync {
    async fn raw_files_from_url(&self, url: &str) -> AppResult<Option<Vec<RawFile>>>;
}

pub type ShareResolverHandle = Arc<dyn ShareResolver>;
