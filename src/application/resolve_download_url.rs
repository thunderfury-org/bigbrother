use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use tokio::sync::{Mutex, Notify};
use tracing::{debug, error, warn};

use crate::error::{AppError, AppResult};

use super::ports::{
    DownloadUrlCache, DownloadUrlCacheHandle, DownloadUrlRequest, DownloadUrlSource,
    DownloadUrlSourceHandle,
};

type SharedResolveResult = AppResult<String>;

#[derive(Debug)]
struct InflightResolve {
    result: Mutex<Option<SharedResolveResult>>,
    notify: Notify,
}

impl InflightResolve {
    fn new() -> Self {
        Self {
            result: Mutex::new(None),
            notify: Notify::new(),
        }
    }

    async fn wait(&self) -> SharedResolveResult {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            if let Some(result) = self.result.lock().await.clone() {
                return result;
            }

            notified.await;
        }
    }

    async fn complete(&self, result: SharedResolveResult) {
        *self.result.lock().await = Some(result);
        self.notify.notify_waiters();
    }
}

#[derive(Clone)]
pub struct ResolveDownloadUrlService {
    cache: DownloadUrlCacheHandle,
    source: DownloadUrlSourceHandle,
    inflight: Arc<Mutex<HashMap<String, Arc<InflightResolve>>>>,
}

impl ResolveDownloadUrlService {
    pub fn new(
        cache: impl DownloadUrlCache + 'static,
        source: impl DownloadUrlSource + 'static,
    ) -> Self {
        Self {
            cache: Arc::new(cache),
            source: Arc::new(source),
            inflight: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

impl ResolveDownloadUrlService {
    /// Resolve a download URL for the given `(drive_id, file_id)` and optional `user_agent`.
    ///
    /// Returns `Ok(url)` on success, or an `AppError`:
    /// - `AppError::Unauthorized` when the source reports unauthorized
    /// - `AppError::NotFound` when the file is not found
    /// - `AppError::ExternalService` when the source encounters an error
    pub async fn resolve(
        &self,
        drive_id: &str,
        file_id: &str,
        user_agent: Option<&str>,
    ) -> AppResult<String> {
        let normalized_ua = user_agent.map(str::trim).filter(|ua| !ua.is_empty());
        let cache_key = build_download_url_cache_key(drive_id, file_id, normalized_ua);
        if let Some(cached_url) = self.cache.get_download_url(&cache_key).await? {
            return Ok(cached_url);
        }
        debug!("download url cache miss for drive {drive_id} file {file_id}");

        let (entry, owner) = {
            let mut inflight = self.inflight.lock().await;
            if let Some(entry) = inflight.get(&cache_key) {
                debug!(
                    "joining in-flight download url resolve for drive {drive_id} file {file_id}"
                );
                (entry.clone(), false)
            } else {
                let entry = Arc::new(InflightResolve::new());
                inflight.insert(cache_key.clone(), entry.clone());
                (entry, true)
            }
        };

        if !owner {
            return entry.wait().await;
        }

        let request = DownloadUrlRequest {
            drive_id: drive_id.to_owned(),
            remote_file_id: file_id.to_owned(),
            user_agent: normalized_ua.map(str::to_owned),
        };
        let started_at = Instant::now();
        let result = self.resolve_uncached(&request, &cache_key).await;
        match &result {
            Ok(_) => {
                debug!(
                    "resolved download url for drive {} file {} in {:?}",
                    request.drive_id,
                    request.remote_file_id,
                    started_at.elapsed()
                );
            }
            Err(err) => {
                warn!(
                    "download url resolve failed for drive {} file {} after {:?}: {err}",
                    request.drive_id,
                    request.remote_file_id,
                    started_at.elapsed()
                );
            }
        }
        entry.complete(result.clone()).await;
        self.inflight.lock().await.remove(&cache_key);
        result
    }

    async fn resolve_uncached(
        &self,
        request: &DownloadUrlRequest,
        cache_key: &str,
    ) -> SharedResolveResult {
        let url = self.source.get_download_url(request).await?;
        if url.is_empty() {
            return Err(AppError::ExternalService(
                "download url source returned empty url".to_owned(),
                false,
            ));
        }

        if let Err(err) = self
            .cache
            .set_download_url(cache_key, &url, Duration::from_mins(30))
            .await
        {
            error!(
                "Failed to cache download url for drive {} file {}, {err}",
                request.drive_id, request.remote_file_id
            );
        }

        Ok(url)
    }
}

pub(crate) fn build_download_url_cache_key(
    drive_id: &str,
    file_id: &str,
    user_agent: Option<&str>,
) -> String {
    match user_agent.map(str::trim).filter(|ua| !ua.is_empty()) {
        Some(ua) => format!(
            "drive:{drive_id}:download_url:{file_id}:ua_{:016x}",
            fnv1a_64(ua)
        ),
        None => format!("drive:{drive_id}:download_url:{file_id}"),
    }
}

fn fnv1a_64(input: &str) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

#[cfg(test)]
#[path = "resolve_download_url_tests.rs"]
mod tests;
