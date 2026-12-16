use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Mutex as StdMutex, Weak},
};

use tokio::sync::{
    Mutex as AsyncMutex, OwnedMutexGuard, OwnedRwLockReadGuard, OwnedRwLockWriteGuard,
    RwLock as AsyncRwLock,
};

use crate::{
    domain::{library::path_mapping::normalize_remote_path, media::MediaType},
    error::AppResult,
};

const PRUNE_THRESHOLD: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MediaLockKey {
    pub media_type: MediaType,
    pub tmdb_id: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DriveDirLockKey {
    pub drive_id: String,
    pub normalized_remote_path: String,
}

impl DriveDirLockKey {
    pub fn new(drive_id: impl Into<String>, remote_path: &str) -> Self {
        Self {
            drive_id: drive_id.into(),
            normalized_remote_path: normalize_remote_path(remote_path),
        }
    }
}

struct WeakLockMap<K, L> {
    entries: StdMutex<HashMap<K, Weak<L>>>,
}

impl<K, L> Default for WeakLockMap<K, L> {
    fn default() -> Self {
        Self {
            entries: StdMutex::new(HashMap::new()),
        }
    }
}

impl<K, L> WeakLockMap<K, L>
where
    K: Eq + std::hash::Hash + Clone,
{
    fn get_or_insert_with(&self, key: K, create: impl FnOnce() -> L) -> Arc<L> {
        let mut map = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if map.len() >= PRUNE_THRESHOLD {
            map.retain(|_, weak| weak.strong_count() > 0);
        }
        if let Some(existing) = map.get(&key).and_then(Weak::upgrade) {
            return existing;
        }
        let arc = Arc::new(create());
        map.insert(key, Arc::downgrade(&arc));
        arc
    }

    #[cfg(test)]
    fn live_count(&self) -> usize {
        let mut map = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.retain(|_, weak| weak.strong_count() > 0);
        map.len()
    }
}

/// Four-layer fine-grained async lock coordinator for Media Library mutations.
///
/// Lock layers and strict acquisition order (`Drive -> Media -> DriveDir`):
/// 1. **Per-drive Sync coordination** (`drive_id`): shared for imports/deletes, exclusive for sync.
/// 2. **Media exclusion** (`(media_type, tmdb_id)`): serializes import/delete for one movie or series.
/// 3. **Drive directory creation** (`(drive_id, normalized_remote_path)`): serializes `ensure_dir`.
/// 4. **Playback**: lock-free (relies on SQLite WAL + `busy_timeout`).
#[derive(Clone, Default)]
pub struct LibraryLockCoordinator {
    inner: Arc<CoordinatorInner>,
}

#[derive(Default)]
struct CoordinatorInner {
    drive_locks: WeakLockMap<String, AsyncRwLock<()>>,
    media_locks: WeakLockMap<MediaLockKey, AsyncMutex<()>>,
    drive_dir_locks: WeakLockMap<DriveDirLockKey, AsyncMutex<()>>,
}

pub struct DriveSharedGuard(#[allow(dead_code)] OwnedRwLockReadGuard<()>);
pub struct DriveExclusiveGuard(#[allow(dead_code)] OwnedRwLockWriteGuard<()>);
pub struct MediaLockGuard(#[allow(dead_code)] OwnedMutexGuard<()>);
pub struct DriveDirLockGuard(#[allow(dead_code)] OwnedMutexGuard<()>);

impl LibraryLockCoordinator {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn acquire_drive_shared(&self, drive_id: &str) -> AppResult<DriveSharedGuard> {
        let lock = self
            .inner
            .drive_locks
            .get_or_insert_with(drive_id.to_owned(), || AsyncRwLock::new(()));
        Ok(DriveSharedGuard(lock.read_owned().await))
    }

    pub async fn acquire_drives_shared(
        &self,
        drive_ids: &[&str],
    ) -> AppResult<Vec<DriveSharedGuard>> {
        let sorted: BTreeSet<&str> = drive_ids.iter().copied().collect();
        let mut guards = Vec::with_capacity(sorted.len());
        for drive_id in sorted {
            guards.push(self.acquire_drive_shared(drive_id).await?);
        }
        Ok(guards)
    }

    pub async fn acquire_drive_exclusive(&self, drive_id: &str) -> AppResult<DriveExclusiveGuard> {
        let lock = self
            .inner
            .drive_locks
            .get_or_insert_with(drive_id.to_owned(), || AsyncRwLock::new(()));
        Ok(DriveExclusiveGuard(lock.write_owned().await))
    }

    pub async fn acquire_media(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
    ) -> AppResult<MediaLockGuard> {
        let key = MediaLockKey {
            media_type,
            tmdb_id,
        };
        let lock = self
            .inner
            .media_locks
            .get_or_insert_with(key, || AsyncMutex::new(()));
        Ok(MediaLockGuard(lock.lock_owned().await))
    }

    pub async fn acquire_drives_and_media(
        &self,
        drive_ids: &[&str],
        media_type: MediaType,
        tmdb_id: u32,
    ) -> AppResult<(Vec<DriveSharedGuard>, MediaLockGuard)> {
        let drive_guards = self.acquire_drives_shared(drive_ids).await?;
        let media_guard = self.acquire_media(media_type, tmdb_id).await?;
        Ok((drive_guards, media_guard))
    }

    pub async fn acquire_drive_dir(
        &self,
        drive_id: &str,
        remote_path: &str,
    ) -> AppResult<DriveDirLockGuard> {
        let key = DriveDirLockKey::new(drive_id, remote_path);
        let lock = self
            .inner
            .drive_dir_locks
            .get_or_insert_with(key, || AsyncMutex::new(()));
        Ok(DriveDirLockGuard(lock.lock_owned().await))
    }

    #[cfg(test)]
    pub(crate) fn live_lock_counts(&self) -> (usize, usize, usize) {
        (
            self.inner.drive_locks.live_count(),
            self.inner.media_locks.live_count(),
            self.inner.drive_dir_locks.live_count(),
        )
    }
}

#[cfg(test)]
#[path = "library_locks_tests.rs"]
mod tests;
