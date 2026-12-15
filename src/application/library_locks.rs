use std::{
    collections::{BTreeSet, HashMap},
    future::Future,
    sync::{Arc, Mutex as StdMutex, Weak},
};

use tokio::sync::{
    Mutex as AsyncMutex, OwnedMutexGuard, OwnedRwLockReadGuard, OwnedRwLockWriteGuard,
    RwLock as AsyncRwLock,
};

use crate::{
    domain::{library::path_mapping::normalize_remote_path, media::MediaType},
    error::{AppError, AppResult},
};

const PRUNE_THRESHOLD: usize = 128;

tokio::task_local! {
    static TASK_LOCK_ORDER: Arc<StdMutex<LockOrderState>>;
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MediaLockKey {
    pub media_type: MediaType,
    pub tmdb_id: u32,
}

// Interim ADR-0006 (#215): drive_dir locks consumed by #219 import dir creation.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DriveDirLockKey {
    pub drive_id: String,
    pub normalized_remote_path: String,
}

#[cfg_attr(not(test), allow(dead_code))]
impl DriveDirLockKey {
    pub fn new(drive_id: impl Into<String>, remote_path: &str) -> Self {
        Self {
            drive_id: drive_id.into(),
            normalized_remote_path: normalize_remote_path(remote_path),
        }
    }
}

#[derive(Debug, Default)]
struct LockOrderState {
    held_drives: BTreeSet<String>,
    held_media: BTreeSet<MediaLockKey>,
    held_drive_dirs: BTreeSet<DriveDirLockKey>,
}

#[derive(Debug, Clone)]
enum LockRankKey {
    Drive(String),
    Media(MediaLockKey),
    DriveDir(DriveDirLockKey),
}

struct OrderReservation {
    state: Option<Arc<StdMutex<LockOrderState>>>,
    key: LockRankKey,
}

impl OrderReservation {
    fn none(key: LockRankKey) -> Self {
        Self { state: None, key }
    }

    fn reserve(state: Arc<StdMutex<LockOrderState>>, key: LockRankKey) -> AppResult<Self> {
        {
            let mut guard = state
                .lock()
                .map_err(|_| AppError::Internal("lock order state poisoned".to_owned()))?;
            match &key {
                LockRankKey::Drive(drive_id) => {
                    if !guard.held_media.is_empty() || !guard.held_drive_dirs.is_empty() {
                        return Err(AppError::Internal(format!(
                            "lock order violation: cannot acquire drive lock '{drive_id}' while holding media or drive_dir lock"
                        )));
                    }
                    if guard.held_drives.contains(drive_id) {
                        return Err(AppError::Internal(format!(
                            "lock order violation: drive lock '{drive_id}' already held in current scope"
                        )));
                    }
                    if let Some(last) = guard.held_drives.iter().next_back()
                        && drive_id <= last
                    {
                        return Err(AppError::Internal(format!(
                            "lock order violation: drive lock '{drive_id}' must be acquired in lexicographical order after '{last}'"
                        )));
                    }
                    guard.held_drives.insert(drive_id.clone());
                }
                LockRankKey::Media(media_key) => {
                    if !guard.held_drive_dirs.is_empty() {
                        return Err(AppError::Internal(format!(
                            "lock order violation: cannot acquire media lock ({}, {}) while holding drive_dir lock",
                            media_key.media_type, media_key.tmdb_id
                        )));
                    }
                    if guard.held_media.contains(media_key) {
                        return Err(AppError::Internal(format!(
                            "lock order violation: media lock ({}, {}) already held in current scope",
                            media_key.media_type, media_key.tmdb_id
                        )));
                    }
                    if let Some(last) = guard.held_media.iter().next_back()
                        && media_key <= last
                    {
                        return Err(AppError::Internal(format!(
                            "lock order violation: media lock ({}, {}) must be acquired in canonical order after ({}, {})",
                            media_key.media_type, media_key.tmdb_id, last.media_type, last.tmdb_id
                        )));
                    }
                    guard.held_media.insert(media_key.clone());
                }
                LockRankKey::DriveDir(dir_key) => {
                    if guard.held_drive_dirs.contains(dir_key) {
                        return Err(AppError::Internal(format!(
                            "lock order violation: drive_dir lock ({}, {}) already held in current scope",
                            dir_key.drive_id, dir_key.normalized_remote_path
                        )));
                    }
                    if let Some(last) = guard.held_drive_dirs.iter().next_back()
                        && dir_key <= last
                    {
                        return Err(AppError::Internal(format!(
                            "lock order violation: drive_dir lock ({}, {}) must be acquired in canonical order after ({}, {})",
                            dir_key.drive_id,
                            dir_key.normalized_remote_path,
                            last.drive_id,
                            last.normalized_remote_path
                        )));
                    }
                    guard.held_drive_dirs.insert(dir_key.clone());
                }
            }
        }
        Ok(Self {
            state: Some(state),
            key,
        })
    }
}

impl Drop for OrderReservation {
    fn drop(&mut self) {
        let Some(state) = &self.state else {
            return;
        };
        if let Ok(mut guard) = state.lock() {
            match &self.key {
                LockRankKey::Drive(drive_id) => {
                    guard.held_drives.remove(drive_id);
                }
                LockRankKey::Media(media_key) => {
                    guard.held_media.remove(media_key);
                }
                LockRankKey::DriveDir(dir_key) => {
                    guard.held_drive_dirs.remove(dir_key);
                }
            }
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
            .expect("weak lock registry mutex poisoned");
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
            .expect("weak lock registry mutex poisoned");
        map.retain(|_, weak| weak.strong_count() > 0);
        map.len()
    }
}

/// Four-layer fine-grained async lock coordinator for Media Library mutations.
///
/// Lock layers and strict acquisition order (to prevent deadlocks):
/// 1. **Per-drive Sync coordination** (`drive_id`): shared for concurrent imports/deletes on a drive,
///    exclusive for full remote reconciliation on that drive.
/// 2. **Media exclusion** (`(media_type, tmdb_id)`): serializes import/delete for one movie or series.
/// 3. **Drive directory creation** (`(drive_id, normalized_remote_path)`): serializes `ensure_dir` / `mkdir`.
/// 4. **Playback**: lock-free (never acquires layers 1-3; relies on SQLite WAL + `busy_timeout`).
///
/// Callers acquiring multiple locks in one operation must acquire them in order
/// `Drive -> Media -> DriveDir` (and lexicographically within the same rank) via
/// [`LibraryLockCoordinator::session`], guard chaining, or [`LibraryLockCoordinator::with_lock_order_scope`].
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

/// Explicit per-operation lock-ordering session that enforces `Drive -> Media -> DriveDir`
/// across `.await` points without requiring task-local wrappers.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone)]
pub struct LibraryLockSession {
    coordinator: LibraryLockCoordinator,
    order: Arc<StdMutex<LockOrderState>>,
}

pub struct DriveSharedGuard {
    _guard: OwnedRwLockReadGuard<()>,
    _reservation: OrderReservation,
    coordinator: LibraryLockCoordinator,
    order: Option<Arc<StdMutex<LockOrderState>>>,
}

pub struct DriveExclusiveGuard {
    _guard: OwnedRwLockWriteGuard<()>,
    _reservation: OrderReservation,
    coordinator: LibraryLockCoordinator,
    order: Option<Arc<StdMutex<LockOrderState>>>,
}

pub struct MediaLockGuard {
    _guard: OwnedMutexGuard<()>,
    _reservation: OrderReservation,
    coordinator: LibraryLockCoordinator,
    order: Option<Arc<StdMutex<LockOrderState>>>,
}

#[cfg_attr(not(test), allow(dead_code))]
pub struct DriveDirLockGuard {
    _guard: OwnedMutexGuard<()>,
    _reservation: OrderReservation,
}

impl LibraryLockCoordinator {
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn session(&self) -> LibraryLockSession {
        LibraryLockSession {
            coordinator: self.clone(),
            order: Arc::new(StdMutex::new(LockOrderState::default())),
        }
    }

    /// Runs `fut` inside a task-local lock-order scope so direct `coordinator.acquire_*` calls
    /// also enforce `Drive -> Media -> DriveDir` ordering.
    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn with_lock_order_scope<F, T>(fut: F) -> T
    where
        F: Future<Output = T>,
    {
        TASK_LOCK_ORDER
            .scope(Arc::new(StdMutex::new(LockOrderState::default())), fut)
            .await
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn acquire_drive_shared(&self, drive_id: &str) -> AppResult<DriveSharedGuard> {
        let task_order = TASK_LOCK_ORDER.try_with(Arc::clone).ok();
        self.acquire_drive_shared_with_order(drive_id, task_order)
            .await
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn acquire_drives_shared(
        &self,
        drive_ids: &[&str],
    ) -> AppResult<Vec<DriveSharedGuard>> {
        let task_order = TASK_LOCK_ORDER.try_with(Arc::clone).ok();
        self.acquire_drives_shared_with_order(drive_ids, task_order)
            .await
    }

    pub async fn acquire_drive_exclusive(&self, drive_id: &str) -> AppResult<DriveExclusiveGuard> {
        let task_order = TASK_LOCK_ORDER.try_with(Arc::clone).ok();
        self.acquire_drive_exclusive_with_order(drive_id, task_order)
            .await
    }

    pub async fn acquire_media(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
    ) -> AppResult<MediaLockGuard> {
        let task_order = TASK_LOCK_ORDER.try_with(Arc::clone).ok();
        self.acquire_media_with_order(media_type, tmdb_id, task_order)
            .await
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn acquire_drive_dir(
        &self,
        drive_id: &str,
        remote_path: &str,
    ) -> AppResult<DriveDirLockGuard> {
        let task_order = TASK_LOCK_ORDER.try_with(Arc::clone).ok();
        self.acquire_drive_dir_with_order(drive_id, remote_path, task_order)
            .await
    }

    async fn acquire_drive_shared_with_order(
        &self,
        drive_id: &str,
        order: Option<Arc<StdMutex<LockOrderState>>>,
    ) -> AppResult<DriveSharedGuard> {
        let key = LockRankKey::Drive(drive_id.to_owned());
        let reservation = match &order {
            Some(state) => OrderReservation::reserve(Arc::clone(state), key)?,
            None => OrderReservation::none(key),
        };
        let lock = self
            .inner
            .drive_locks
            .get_or_insert_with(drive_id.to_owned(), || AsyncRwLock::new(()));
        let guard = lock.read_owned().await;
        Ok(DriveSharedGuard {
            _guard: guard,
            _reservation: reservation,
            coordinator: self.clone(),
            order,
        })
    }

    async fn acquire_drives_shared_with_order(
        &self,
        drive_ids: &[&str],
        order: Option<Arc<StdMutex<LockOrderState>>>,
    ) -> AppResult<Vec<DriveSharedGuard>> {
        let sorted: BTreeSet<&str> = drive_ids.iter().copied().collect();
        let mut guards = Vec::with_capacity(sorted.len());
        for drive_id in sorted {
            guards.push(
                self.acquire_drive_shared_with_order(drive_id, order.clone())
                    .await?,
            );
        }
        Ok(guards)
    }

    async fn acquire_drive_exclusive_with_order(
        &self,
        drive_id: &str,
        order: Option<Arc<StdMutex<LockOrderState>>>,
    ) -> AppResult<DriveExclusiveGuard> {
        let key = LockRankKey::Drive(drive_id.to_owned());
        let reservation = match &order {
            Some(state) => OrderReservation::reserve(Arc::clone(state), key)?,
            None => OrderReservation::none(key),
        };
        let lock = self
            .inner
            .drive_locks
            .get_or_insert_with(drive_id.to_owned(), || AsyncRwLock::new(()));
        let guard = lock.write_owned().await;
        Ok(DriveExclusiveGuard {
            _guard: guard,
            _reservation: reservation,
            coordinator: self.clone(),
            order,
        })
    }

    async fn acquire_media_with_order(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
        order: Option<Arc<StdMutex<LockOrderState>>>,
    ) -> AppResult<MediaLockGuard> {
        let media_key = MediaLockKey {
            media_type,
            tmdb_id,
        };
        let rank_key = LockRankKey::Media(media_key.clone());
        let reservation = match &order {
            Some(state) => OrderReservation::reserve(Arc::clone(state), rank_key)?,
            None => OrderReservation::none(rank_key),
        };
        let lock = self
            .inner
            .media_locks
            .get_or_insert_with(media_key, || AsyncMutex::new(()));
        let guard = lock.lock_owned().await;
        Ok(MediaLockGuard {
            _guard: guard,
            _reservation: reservation,
            coordinator: self.clone(),
            order,
        })
    }

    #[cfg_attr(not(test), allow(dead_code))]
    async fn acquire_drive_dir_with_order(
        &self,
        drive_id: &str,
        remote_path: &str,
        order: Option<Arc<StdMutex<LockOrderState>>>,
    ) -> AppResult<DriveDirLockGuard> {
        let dir_key = DriveDirLockKey::new(drive_id, remote_path);
        let rank_key = LockRankKey::DriveDir(dir_key.clone());
        let reservation = match &order {
            Some(state) => OrderReservation::reserve(Arc::clone(state), rank_key)?,
            None => OrderReservation::none(rank_key),
        };
        let lock = self
            .inner
            .drive_dir_locks
            .get_or_insert_with(dir_key, || AsyncMutex::new(()));
        let guard = lock.lock_owned().await;
        Ok(DriveDirLockGuard {
            _guard: guard,
            _reservation: reservation,
        })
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

#[cfg_attr(not(test), allow(dead_code))]
impl LibraryLockSession {
    pub async fn acquire_drive_shared(&self, drive_id: &str) -> AppResult<DriveSharedGuard> {
        self.coordinator
            .acquire_drive_shared_with_order(drive_id, Some(Arc::clone(&self.order)))
            .await
    }

    pub async fn acquire_drives_shared(
        &self,
        drive_ids: &[&str],
    ) -> AppResult<Vec<DriveSharedGuard>> {
        self.coordinator
            .acquire_drives_shared_with_order(drive_ids, Some(Arc::clone(&self.order)))
            .await
    }

    pub async fn acquire_drive_exclusive(&self, drive_id: &str) -> AppResult<DriveExclusiveGuard> {
        self.coordinator
            .acquire_drive_exclusive_with_order(drive_id, Some(Arc::clone(&self.order)))
            .await
    }

    pub async fn acquire_media(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
    ) -> AppResult<MediaLockGuard> {
        self.coordinator
            .acquire_media_with_order(media_type, tmdb_id, Some(Arc::clone(&self.order)))
            .await
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn acquire_drive_dir(
        &self,
        drive_id: &str,
        remote_path: &str,
    ) -> AppResult<DriveDirLockGuard> {
        self.coordinator
            .acquire_drive_dir_with_order(drive_id, remote_path, Some(Arc::clone(&self.order)))
            .await
    }
}

#[cfg_attr(not(test), allow(dead_code))]
impl DriveSharedGuard {
    pub async fn acquire_media(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
    ) -> AppResult<MediaLockGuard> {
        self.coordinator
            .acquire_media_with_order(media_type, tmdb_id, self.order.clone())
            .await
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn acquire_drive_dir(
        &self,
        drive_id: &str,
        remote_path: &str,
    ) -> AppResult<DriveDirLockGuard> {
        self.coordinator
            .acquire_drive_dir_with_order(drive_id, remote_path, self.order.clone())
            .await
    }
}

#[cfg_attr(not(test), allow(dead_code))]
impl DriveExclusiveGuard {
    pub async fn acquire_media(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
    ) -> AppResult<MediaLockGuard> {
        self.coordinator
            .acquire_media_with_order(media_type, tmdb_id, self.order.clone())
            .await
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn acquire_drive_dir(
        &self,
        drive_id: &str,
        remote_path: &str,
    ) -> AppResult<DriveDirLockGuard> {
        self.coordinator
            .acquire_drive_dir_with_order(drive_id, remote_path, self.order.clone())
            .await
    }
}

#[cfg_attr(not(test), allow(dead_code))]
impl MediaLockGuard {
    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn acquire_drive_dir(
        &self,
        drive_id: &str,
        remote_path: &str,
    ) -> AppResult<DriveDirLockGuard> {
        self.coordinator
            .acquire_drive_dir_with_order(drive_id, remote_path, self.order.clone())
            .await
    }
}

#[cfg(test)]
#[path = "library_locks_tests.rs"]
mod tests;
