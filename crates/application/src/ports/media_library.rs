use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use chrono::{DateTime, Utc};

use bigbrother_domain::{
    error::AppResult, library::LibraryFileRole, media::MediaType, share::FileHash,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DriveFileSyncState {
    Active,
    Missing,
}

impl DriveFileSyncState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Missing => "missing",
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "active" => Some(Self::Active),
            "missing" => Some(Self::Missing),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaItemRecord {
    pub id: i64,
    pub media_type: MediaType,
    pub tmdb_id: u32,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<String>,
    pub category: Option<String>,
    pub subcategory: Option<String>,
    pub library_dir_rel_path: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaSeasonRecord {
    pub id: i64,
    pub media_item_id: i64,
    pub season_number: u32,
    pub rel_path: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaEpisodeRecord {
    pub id: i64,
    pub media_item_id: i64,
    pub media_season_id: i64,
    pub season_number: u32,
    pub episode_number: u32,
    pub second_episode_number: Option<u32>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveFileRecord {
    pub id: i64,
    pub drive_id: String,
    pub remote_file_id: String,
    pub parent_remote_file_id: Option<String>,
    pub file_name: String,
    pub remote_path: String,
    pub is_dir: bool,
    pub size: u64,
    pub hash: Option<FileHash>,
    pub provider_meta_json: Option<String>,
    pub sync_state: DriveFileSyncState,
    pub sync_generation: Option<i64>,
    pub is_orphaned: bool,
    pub orphaned_reason: Option<String>,
    pub shadowed_by_library_file_id: Option<i64>,
    pub media_item_id: Option<i64>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PersistedDriveSyncStatus {
    Succeeded,
    Failed,
}

impl PersistedDriveSyncStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "succeeded" => Some(Self::Succeeded),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveSyncStateRecord {
    pub id: i64,
    pub drive_id: String,
    pub status: PersistedDriveSyncStatus,
    pub started_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
    pub error: Option<String>,
    pub scanned_files: u64,
    pub scanned_dirs: u64,
    pub upserted_files: u64,
    pub pruned_files: u64,
    pub strm_created: u32,
    pub strm_modified: u32,
    pub strm_deleted: u32,
    pub strm_unchanged: u32,
    pub skipped_unmatched: u32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveSyncStateUpsert {
    pub drive_id: String,
    pub status: PersistedDriveSyncStatus,
    pub started_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
    pub error: Option<String>,
    pub scanned_files: u64,
    pub scanned_dirs: u64,
    pub upserted_files: u64,
    pub pruned_files: u64,
    pub strm_created: u32,
    pub strm_modified: u32,
    pub strm_deleted: u32,
    pub strm_unchanged: u32,
    pub skipped_unmatched: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryFileRecord {
    pub id: i64,
    pub media_item_id: i64,
    pub media_episode_id: Option<i64>,
    pub file_role: LibraryFileRole,
    pub subtitle_lang: Option<String>,
    pub logical_rel_path: String,
    pub file_name: String,
    pub extension: String,
    pub size: u64,
    pub hash: Option<FileHash>,
    pub resolution: Option<String>,
    pub quality: Option<String>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub hdr: Option<String>,
    pub release_group: Option<String>,
    pub active_drive_file_id: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryFileWithDriveRecord {
    pub media_item: MediaItemRecord,
    pub season_number: Option<u32>,
    pub episode_number: Option<u32>,
    pub library_file: LibraryFileRecord,
    pub drive_file: DriveFileRecord,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaItemSummary {
    pub item: MediaItemRecord,
    pub drive_ids: Vec<String>,
    pub library_file_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaItemCatalogRow {
    pub item: MediaItemRecord,
    pub drive_ids: Vec<String>,
    pub library_file_count: u64,
    pub season_count: u64,
    pub episode_count: u64,
    pub total_size: u64,
    pub resolutions: Vec<String>,
    pub video_codecs: Vec<String>,
    pub hdr_formats: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaEpisodeTree {
    pub episode: MediaEpisodeRecord,
    pub files: Vec<LibraryFileWithDriveRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaSeasonTree {
    pub season: MediaSeasonRecord,
    pub episodes: Vec<MediaEpisodeTree>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaItemTree {
    pub item: MediaItemRecord,
    pub movie_files: Vec<LibraryFileWithDriveRecord>,
    pub seasons: Vec<MediaSeasonTree>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaItemUpsert {
    pub media_type: MediaType,
    pub tmdb_id: u32,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<String>,
    pub category: Option<String>,
    pub subcategory: Option<String>,
    pub library_dir_rel_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpisodeSlotInput {
    pub season_number: u32,
    pub season_rel_path: String,
    pub episode_number: u32,
    pub second_episode_number: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveFileUpsert {
    pub drive_id: String,
    pub remote_file_id: String,
    pub parent_remote_file_id: Option<String>,
    pub file_name: String,
    pub remote_path: String,
    pub is_dir: bool,
    pub size: u64,
    pub hash: Option<FileHash>,
    pub provider_meta_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveDirInput {
    pub remote_file_id: String,
    pub parent_remote_file_id: Option<String>,
    pub file_name: String,
    pub remote_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryFileMetadataInput {
    pub file_role: LibraryFileRole,
    pub subtitle_lang: Option<String>,
    pub logical_rel_path: String,
    pub file_name: String,
    pub extension: String,
    pub resolution: Option<String>,
    pub quality: Option<String>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub hdr: Option<String>,
    pub release_group: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitLibraryFileInput {
    pub media_item: MediaItemUpsert,
    pub episode: Option<EpisodeSlotInput>,
    pub drive_file: DriveFileUpsert,
    pub library_file: LibraryFileMetadataInput,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitLibraryFileResult {
    pub record: LibraryFileWithDriveRecord,
    pub replaced_drive_file: Option<DriveFileRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconcileInventoryResult {
    pub upserted_count: u64,
    pub pruned_drive_file_ids: Vec<i64>,
    pub missing_bound_drive_files: Vec<DriveFileRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShadowedDriveFileLink {
    pub drive_file_id: i64,
    pub shadowed_by_library_file_id: i64,
    pub media_item_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrphanMediaItemLink {
    pub drive_file_id: i64,
    pub media_item_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShadowedDriveFileWithWinner {
    pub drive_file: DriveFileRecord,
    pub winner: LibraryFileWithDriveRecord,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PersistedAnomalyCounts {
    pub shadowed_file_count: u64,
    pub orphaned_file_count: u64,
    /// Number of conflict groups: distinct winning `library_file` ids among
    /// shadowed files on enabled drives. Matches `SyncConflictSummary::conflicts.len()`.
    pub conflict_group_count: u64,
    pub shadowed_by_item: HashMap<i64, u64>,
    pub orphaned_by_item: HashMap<i64, u64>,
}

#[async_trait::async_trait]
pub trait MediaLibraryRepository: Send + Sync {
    async fn get_library_file_with_drive_file(
        &self,
        library_file_id: i64,
    ) -> AppResult<Option<LibraryFileWithDriveRecord>>;

    async fn find_drive_files_by_remote_id(
        &self,
        remote_file_id: &str,
    ) -> AppResult<Vec<DriveFileRecord>>;

    async fn has_any_drive_files(&self, drive_id: &str) -> AppResult<bool>;

    async fn find_media_library_files(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
        season_number: Option<u32>,
        episode_number: Option<u32>,
    ) -> AppResult<Vec<LibraryFileWithDriveRecord>>;

    async fn commit_library_file_binding(
        &self,
        input: &CommitLibraryFileInput,
    ) -> AppResult<CommitLibraryFileResult>;

    async fn mark_drive_file_orphaned(&self, drive_file_id: i64, reason: &str) -> AppResult<()>;

    async fn delete_drive_file_by_id(&self, drive_file_id: i64) -> AppResult<()>;

    async fn resolve_drive_dir_id(
        &self,
        drive_id: &str,
        remote_path: &str,
    ) -> AppResult<Option<String>>;

    async fn upsert_drive_dirs(
        &self,
        drive_id: &str,
        dirs: &[DriveDirInput],
    ) -> AppResult<Vec<DriveFileRecord>>;

    /// Invalidates cached directory rows (`is_dir = 1`) at `remote_path` and its descendants.
    async fn invalidate_drive_dir_subtree(
        &self,
        drive_id: &str,
        remote_path: &str,
    ) -> AppResult<u64>;

    async fn reconcile_drive_inventory(
        &self,
        drive_id: &str,
        entries: &[DriveFileUpsert],
        sync_generation: i64,
    ) -> AppResult<ReconcileInventoryResult>;

    async fn list_drive_files_by_drive(&self, drive_id: &str) -> AppResult<Vec<DriveFileRecord>>;

    async fn list_all_library_files(&self) -> AppResult<Vec<LibraryFileWithDriveRecord>>;

    async fn delete_library_file(&self, library_file_id: i64)
    -> AppResult<Option<DriveFileRecord>>;

    async fn prune_empty_media_nodes(&self) -> AppResult<u64>;

    async fn list_media_items(&self) -> AppResult<Vec<MediaItemSummary>>;

    async fn search_media_items(
        &self,
        keyword: &str,
        limit: u64,
    ) -> AppResult<Vec<MediaItemSummary>>;

    async fn get_media_item_tree(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
    ) -> AppResult<Option<MediaItemTree>>;

    async fn get_media_item_tree_by_id(
        &self,
        media_item_id: i64,
    ) -> AppResult<Option<MediaItemTree>>;

    async fn delete_media_item(&self, media_item_id: i64) -> AppResult<Vec<DriveFileRecord>>;

    async fn upsert_drive_sync_states(
        &self,
        records: &[DriveSyncStateUpsert],
    ) -> AppResult<Vec<DriveSyncStateRecord>>;

    async fn list_drive_sync_states(&self) -> AppResult<Vec<DriveSyncStateRecord>>;

    async fn list_media_item_catalog_rows(&self) -> AppResult<Vec<MediaItemCatalogRow>>;

    async fn list_orphaned_drive_files(&self) -> AppResult<Vec<DriveFileRecord>>;

    async fn get_drive_file_by_id(&self, drive_file_id: i64) -> AppResult<Option<DriveFileRecord>>;

    async fn is_drive_file_bound(&self, drive_file_id: i64) -> AppResult<bool>;

    async fn delete_media_season(
        &self,
        media_item_id: i64,
        season_number: u32,
    ) -> AppResult<Vec<DriveFileRecord>>;

    async fn delete_media_episode(
        &self,
        media_item_id: i64,
        season_number: u32,
        episode_number: u32,
    ) -> AppResult<Vec<DriveFileRecord>>;

    async fn sync_drive_file_anomaly_links(
        &self,
        shadowed_links: &[ShadowedDriveFileLink],
        orphan_links: &[OrphanMediaItemLink],
    ) -> AppResult<()>;

    /// Persisted anomaly counts restricted to the given enabled drive ids.
    async fn get_persisted_anomaly_counts(
        &self,
        enabled_drive_ids: &HashSet<String>,
    ) -> AppResult<PersistedAnomalyCounts>;

    async fn count_orphaned_drive_files(&self) -> AppResult<u64>;

    async fn list_shadowed_drive_files(&self) -> AppResult<Vec<ShadowedDriveFileWithWinner>>;

    async fn list_shadowed_drive_files_for_media_item(
        &self,
        media_item_id: i64,
    ) -> AppResult<Vec<DriveFileRecord>>;

    async fn list_orphaned_drive_files_for_media_item(
        &self,
        media_item_id: i64,
    ) -> AppResult<Vec<DriveFileRecord>>;

    async fn find_media_items_by_ids(
        &self,
        media_item_ids: &[i64],
    ) -> AppResult<Vec<MediaItemRecord>>;
}

pub type MediaLibraryRepo = Arc<dyn MediaLibraryRepository>;

#[cfg(any(test, feature = "test-support"))]
#[path = "media_library_test_support.rs"]
pub mod test_support;
