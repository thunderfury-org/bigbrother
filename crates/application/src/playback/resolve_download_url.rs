use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use chrono::Utc;
use tokio::sync::Notify;
use tracing::{debug, error, warn};
use url::Url;

use bigbrother_domain::{
    drive::DriveProviderKind,
    error::{AppError, AppResult},
    library::StrmTarget,
};

use crate::ports::{
    DownloadUrlCache, DownloadUrlCacheHandle, DownloadUrlRequest, DownloadUrlSource,
    DownloadUrlSourceHandle, DriveFileSyncState, DriveRegistryHandle, MediaLibraryRepo,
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

            if let Some(result) = self
                .result
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone()
            {
                return result;
            }

            notified.await;
        }
    }

    fn complete(&self, result: SharedResolveResult) {
        *self
            .result
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(result);
        self.notify.notify_waiters();
    }
}

struct InflightOwnerGuard {
    inflight: Arc<Mutex<HashMap<String, Arc<InflightResolve>>>>,
    cache_key: String,
    entry: Arc<InflightResolve>,
    completed: bool,
}

impl InflightOwnerGuard {
    fn finish(mut self, result: SharedResolveResult) {
        self.completed = true;
        self.remove_if_same_entry();
        self.entry.complete(result);
    }

    fn remove_if_same_entry(&self) {
        let mut inflight = self
            .inflight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if inflight
            .get(&self.cache_key)
            .is_some_and(|current| Arc::ptr_eq(current, &self.entry))
        {
            inflight.remove(&self.cache_key);
        }
    }
}

impl Drop for InflightOwnerGuard {
    fn drop(&mut self) {
        if self.completed {
            return;
        }
        self.remove_if_same_entry();
        self.entry.complete(Err(AppError::Internal(
            "download url resolve cancelled".to_owned(),
        )));
    }
}

#[derive(Clone)]
pub struct ResolveDownloadUrlService {
    cache: DownloadUrlCacheHandle,
    source: DownloadUrlSourceHandle,
    media_library: Option<MediaLibraryRepo>,
    drive_registry: Option<DriveRegistryHandle>,
    inflight: Arc<Mutex<HashMap<String, Arc<InflightResolve>>>>,
}

impl ResolveDownloadUrlService {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn new(
        cache: impl DownloadUrlCache + 'static,
        source: impl DownloadUrlSource + 'static,
    ) -> Self {
        Self {
            cache: Arc::new(cache),
            source: Arc::new(source),
            media_library: None,
            drive_registry: None,
            inflight: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn new_with_library(
        cache: impl DownloadUrlCache + 'static,
        source: impl DownloadUrlSource + 'static,
        media_library: MediaLibraryRepo,
        drive_registry: DriveRegistryHandle,
    ) -> Self {
        Self {
            cache: Arc::new(cache),
            source: Arc::new(source),
            media_library: Some(media_library),
            drive_registry: Some(drive_registry),
            inflight: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

impl ResolveDownloadUrlService {
    /// Resolve a playback target (`?media_file_id=<id>` or legacy `?file_id=<id>`) using
    /// DB-first lock-free lookup against `MediaLibraryRepository`, then per-drive URL cache
    /// and singleflight resolution.
    pub async fn resolve_target(
        &self,
        target: &StrmTarget,
        user_agent: Option<&str>,
    ) -> AppResult<String> {
        let (Some(media_library), Some(drive_registry)) =
            (&self.media_library, &self.drive_registry)
        else {
            return Err(AppError::Internal(
                "media library playback resolver is not configured".to_owned(),
            ));
        };

        match target {
            StrmTarget::MediaFile { library_file_id } => {
                let record = media_library
                    .get_library_file_with_drive_file(*library_file_id)
                    .await?
                    .ok_or_else(|| {
                        AppError::NotFound(format!("library file {library_file_id} not found"))
                    })?;

                if record.drive_file.is_dir
                    || record.drive_file.sync_state == DriveFileSyncState::Missing
                {
                    return Err(AppError::NotFound(format!(
                        "library file {library_file_id} has no active drive file"
                    )));
                }

                let drive_id = record.drive_file.drive_id.as_str();
                if drive_registry.get_drive(drive_id).is_none() {
                    return Err(AppError::NotFound(format!("drive '{drive_id}' not found")));
                }
                if !drive_registry
                    .list_enabled_drives()
                    .iter()
                    .any(|drive| drive.drive_id == drive_id)
                {
                    return Err(AppError::InvalidParameter(format!(
                        "drive '{drive_id}' is disabled"
                    )));
                }

                self.resolve_with_meta(
                    drive_id,
                    &record.drive_file.remote_file_id,
                    record.drive_file.provider_meta_json.as_deref(),
                    user_agent,
                )
                .await
            }
            StrmTarget::LegacyFile { file_id } => {
                let file_id = file_id.trim();
                if file_id.is_empty() {
                    return Err(AppError::InvalidParameter("file_id is required".to_owned()));
                }

                let enabled_drives = drive_registry.list_enabled_drives();
                if enabled_drives.is_empty() {
                    return Err(AppError::InvalidParameter(
                        "no enabled drive configured".to_owned(),
                    ));
                }

                let enabled_pan123_drives: Vec<_> = enabled_drives
                    .into_iter()
                    .filter(|drive| drive.provider == DriveProviderKind::Pan123)
                    .collect();

                let candidates = media_library.find_drive_files_by_remote_id(file_id).await?;
                let mut disabled_pan123_match: Option<String> = None;

                for enabled_drive in &enabled_pan123_drives {
                    if let Some(matched) = candidates.iter().find(|candidate| {
                        !candidate.is_dir
                            && candidate.sync_state == DriveFileSyncState::Active
                            && candidate.drive_id == enabled_drive.drive_id
                    }) {
                        return self
                            .resolve_with_meta(
                                &matched.drive_id,
                                &matched.remote_file_id,
                                matched.provider_meta_json.as_deref(),
                                user_agent,
                            )
                            .await;
                    }
                }

                for candidate in &candidates {
                    if !candidate.is_dir
                        && candidate.sync_state == DriveFileSyncState::Active
                        && drive_registry
                            .get_drive(&candidate.drive_id)
                            .is_some_and(|drive| drive.provider == DriveProviderKind::Pan123)
                    {
                        disabled_pan123_match = Some(candidate.drive_id.clone());
                        break;
                    }
                }
                if let Some(disabled_drive_id) = disabled_pan123_match {
                    return Err(AppError::InvalidParameter(format!(
                        "drive '{disabled_drive_id}' is disabled"
                    )));
                }

                let Some(default_pan123) = enabled_pan123_drives.first() else {
                    return Err(AppError::NotFound(format!(
                        "no enabled pan123 drive configured for legacy file_id {file_id}"
                    )));
                };

                if !media_library
                    .has_any_drive_files(&default_pan123.drive_id)
                    .await?
                {
                    return self
                        .resolve_with_meta(&default_pan123.drive_id, file_id, None, user_agent)
                        .await;
                }

                Err(AppError::NotFound(format!(
                    "legacy file_id {file_id} not found in media library"
                )))
            }
        }
    }

    /// Resolve a download URL for the given `(drive_id, file_id)` and optional `user_agent`.
    ///
    /// Returns `Ok(url)` on success, or an `AppError`:
    /// - `AppError::Unauthorized` when the source reports unauthorized
    /// - `AppError::NotFound` when the file is not found
    /// - `AppError::ExternalService` when the source encounters an error
    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn resolve(
        &self,
        drive_id: &str,
        file_id: &str,
        user_agent: Option<&str>,
    ) -> AppResult<String> {
        self.resolve_with_meta(drive_id, file_id, None, user_agent)
            .await
    }

    pub async fn resolve_with_meta(
        &self,
        drive_id: &str,
        file_id: &str,
        provider_meta_json: Option<&str>,
        user_agent: Option<&str>,
    ) -> AppResult<String> {
        let normalized_ua = user_agent.map(str::trim).filter(|ua| !ua.is_empty());
        let scoped_ua = if self.scopes_by_user_agent(drive_id) {
            normalized_ua
        } else {
            None
        };
        let cache_key = build_download_url_cache_key(drive_id, file_id, scoped_ua);
        if let Some(cached_url) = self.cache.get_download_url(&cache_key).await? {
            return Ok(cached_url);
        }
        debug!("download url cache miss for drive {drive_id} file {file_id}");

        let (entry, owner_guard) = {
            let mut inflight = self
                .inflight
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(entry) = inflight.get(&cache_key) {
                debug!(
                    "joining in-flight download url resolve for drive {drive_id} file {file_id}"
                );
                (entry.clone(), None)
            } else {
                let entry = Arc::new(InflightResolve::new());
                inflight.insert(cache_key.clone(), entry.clone());
                let guard = InflightOwnerGuard {
                    inflight: self.inflight.clone(),
                    cache_key: cache_key.clone(),
                    entry: entry.clone(),
                    completed: false,
                };
                (entry, Some(guard))
            }
        };

        let Some(owner_guard) = owner_guard else {
            return entry.wait().await;
        };

        let request = DownloadUrlRequest {
            drive_id: drive_id.to_owned(),
            remote_file_id: file_id.to_owned(),
            provider_meta_json: provider_meta_json.map(str::to_owned),
            user_agent: scoped_ua.map(str::to_owned),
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
        owner_guard.finish(result.clone());
        result
    }

    fn scopes_by_user_agent(&self, drive_id: &str) -> bool {
        if let Some(registry) = &self.drive_registry
            && let Some(drive) = registry.get_drive(drive_id)
        {
            return drive.capabilities.download_url_requires_user_agent;
        }
        self.source.scopes_download_url_by_user_agent(drive_id)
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

        if let Some(ttl) = compute_download_url_cache_ttl(&url, Utc::now().timestamp())
            && let Err(err) = self.cache.set_download_url(cache_key, &url, ttl).await
        {
            error!(
                "Failed to cache download url for drive {} file {}, {err}",
                request.drive_id, request.remote_file_id
            );
        }

        Ok(url)
    }
}

pub(crate) fn compute_download_url_cache_ttl(url: &str, now_secs: i64) -> Option<Duration> {
    let max_ttl = Duration::from_mins(30);
    let fallback_ttl = Duration::from_mins(15);
    let Ok(parsed) = Url::parse(url) else {
        return Some(fallback_ttl);
    };
    let expires_at = parsed
        .query_pairs()
        .find(|(k, _)| matches!(k.as_ref(), "t" | "Expires" | "expires" | "expired_at"))
        .and_then(|(_, v)| v.trim().parse::<i64>().ok());

    match expires_at {
        Some(t) => {
            let remaining = t.saturating_sub(now_secs).saturating_sub(300);
            if remaining <= 0 {
                None
            } else {
                Some(Duration::from_secs(u64::try_from(remaining).unwrap_or(0)).min(max_ttl))
            }
        }
        None => Some(fallback_ttl),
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
