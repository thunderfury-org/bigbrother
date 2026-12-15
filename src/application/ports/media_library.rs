use std::sync::Arc;

use chrono::{DateTime, Utc};

use crate::{
    domain::{library::LibraryFileRole, media::MediaType, share::FileHash},
    error::AppResult,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DriveFileSyncState {
    Active,
    Missing,
}

impl DriveFileSyncState {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Missing => "missing",
        }
    }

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

// Interim ADR-0006 (#215): consumed by #218-#220 sync/import/delete services.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaSeasonRecord {
    pub id: i64,
    pub media_item_id: i64,
    pub season_number: u32,
    pub rel_path: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

// Interim ADR-0006 (#215): consumed by #218-#220 sync/import/delete services.
#[cfg_attr(not(test), allow(dead_code))]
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
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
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

// Interim ADR-0006 (#215): consumed by #218-#220 sync/import/delete services.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaItemSummary {
    pub item: MediaItemRecord,
    pub drive_ids: Vec<String>,
    pub library_file_count: u64,
}

// Interim ADR-0006 (#215): consumed by #218-#220 sync/import/delete services.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaEpisodeTree {
    pub episode: MediaEpisodeRecord,
    pub files: Vec<LibraryFileWithDriveRecord>,
}

// Interim ADR-0006 (#215): consumed by #218-#220 sync/import/delete services.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaSeasonTree {
    pub season: MediaSeasonRecord,
    pub episodes: Vec<MediaEpisodeTree>,
}

// Interim ADR-0006 (#215): consumed by #218-#220 sync/import/delete services.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaItemTree {
    pub item: MediaItemRecord,
    pub movie_files: Vec<LibraryFileWithDriveRecord>,
    pub seasons: Vec<MediaSeasonTree>,
}

// Interim ADR-0006 (#215): consumed by #218-#220 sync/import/delete services.
#[cfg_attr(not(test), allow(dead_code))]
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

// Interim ADR-0006 (#215): consumed by #218-#220 sync/import/delete services.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpisodeSlotInput {
    pub season_number: u32,
    pub season_rel_path: String,
    pub episode_number: u32,
    pub second_episode_number: Option<u32>,
}

// Interim ADR-0006 (#215): consumed by #218-#220 sync/import/delete services.
#[cfg_attr(not(test), allow(dead_code))]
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

// Interim ADR-0006 (#215): consumed by #218-#220 sync/import/delete services.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveDirInput {
    pub remote_file_id: String,
    pub parent_remote_file_id: Option<String>,
    pub file_name: String,
    pub remote_path: String,
}

// Interim ADR-0006 (#215): consumed by #218-#220 sync/import/delete services.
#[cfg_attr(not(test), allow(dead_code))]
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

// Interim ADR-0006 (#215): consumed by #218-#220 sync/import/delete services.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitLibraryFileInput {
    pub media_item: MediaItemUpsert,
    pub episode: Option<EpisodeSlotInput>,
    pub drive_file: DriveFileUpsert,
    pub library_file: LibraryFileMetadataInput,
}

// Interim ADR-0006 (#215): consumed by #218-#220 sync/import/delete services.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitLibraryFileResult {
    pub record: LibraryFileWithDriveRecord,
    pub replaced_drive_file: Option<DriveFileRecord>,
}

// Interim ADR-0006 (#215): consumed by #218-#220 sync/import/delete services.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconcileInventoryResult {
    pub upserted_count: u64,
    pub pruned_drive_file_ids: Vec<i64>,
    pub missing_bound_drive_files: Vec<DriveFileRecord>,
}

#[async_trait::async_trait]
pub trait MediaLibraryRepository: Send + Sync {
    async fn get_library_file_with_drive_file(
        &self,
        library_file_id: i64,
    ) -> AppResult<Option<LibraryFileWithDriveRecord>>;

    // Interim ADR-0006 (#215): consumed by #218-#220 sync/import/delete services.
    #[cfg_attr(not(test), allow(dead_code))]
    async fn find_drive_file_by_remote_id(
        &self,
        drive_id: &str,
        remote_file_id: &str,
    ) -> AppResult<Option<DriveFileRecord>>;

    async fn find_drive_files_by_remote_id(
        &self,
        remote_file_id: &str,
    ) -> AppResult<Vec<DriveFileRecord>>;

    async fn has_any_drive_files(&self, drive_id: &str) -> AppResult<bool>;

    // Interim ADR-0006 (#215): consumed by #218-#220 sync/import/delete services.
    #[cfg_attr(not(test), allow(dead_code))]
    async fn find_media_library_files(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
        season_number: Option<u32>,
        episode_number: Option<u32>,
    ) -> AppResult<Vec<LibraryFileWithDriveRecord>>;

    // Interim ADR-0006 (#215): consumed by #218-#220 sync/import/delete services.
    #[cfg_attr(not(test), allow(dead_code))]
    async fn commit_library_file_binding(
        &self,
        input: &CommitLibraryFileInput,
    ) -> AppResult<CommitLibraryFileResult>;

    #[cfg_attr(not(test), allow(dead_code))]
    async fn rebind_library_file(
        &self,
        library_file_id: i64,
        new_drive_file_id: i64,
    ) -> AppResult<Option<DriveFileRecord>>;

    #[cfg_attr(not(test), allow(dead_code))]
    async fn mark_drive_file_orphaned(&self, drive_file_id: i64, reason: &str) -> AppResult<()>;

    #[cfg_attr(not(test), allow(dead_code))]
    async fn list_orphaned_drive_files(
        &self,
        drive_id: Option<&str>,
    ) -> AppResult<Vec<DriveFileRecord>>;

    #[cfg_attr(not(test), allow(dead_code))]
    async fn delete_drive_file_by_id(&self, drive_file_id: i64) -> AppResult<()>;

    #[cfg_attr(not(test), allow(dead_code))]
    async fn resolve_drive_dir_id(
        &self,
        drive_id: &str,
        remote_path: &str,
    ) -> AppResult<Option<String>>;

    #[cfg_attr(not(test), allow(dead_code))]
    async fn upsert_drive_dirs(
        &self,
        drive_id: &str,
        dirs: &[DriveDirInput],
    ) -> AppResult<Vec<DriveFileRecord>>;

    /// Invalidates cached directory rows (`is_dir = 1`) at `remote_path` and its descendants.
    #[cfg_attr(not(test), allow(dead_code))]
    async fn invalidate_drive_dir_subtree(
        &self,
        drive_id: &str,
        remote_path: &str,
    ) -> AppResult<u64>;

    #[cfg_attr(not(test), allow(dead_code))]
    async fn upsert_drive_files(
        &self,
        files: &[DriveFileUpsert],
    ) -> AppResult<Vec<DriveFileRecord>>;

    #[cfg_attr(not(test), allow(dead_code))]
    async fn reconcile_drive_inventory(
        &self,
        drive_id: &str,
        entries: &[DriveFileUpsert],
        sync_generation: i64,
    ) -> AppResult<ReconcileInventoryResult>;

    #[cfg_attr(not(test), allow(dead_code))]
    async fn list_drive_files_by_drive(&self, drive_id: &str) -> AppResult<Vec<DriveFileRecord>>;

    #[cfg_attr(not(test), allow(dead_code))]
    async fn list_all_library_files(&self) -> AppResult<Vec<LibraryFileWithDriveRecord>>;

    #[cfg_attr(not(test), allow(dead_code))]
    async fn delete_library_file(&self, library_file_id: i64)
    -> AppResult<Option<DriveFileRecord>>;

    #[cfg_attr(not(test), allow(dead_code))]
    async fn prune_empty_media_nodes(&self) -> AppResult<u64>;

    #[cfg_attr(not(test), allow(dead_code))]
    async fn list_media_items(&self) -> AppResult<Vec<MediaItemSummary>>;

    #[cfg_attr(not(test), allow(dead_code))]
    async fn search_media_items(
        &self,
        keyword: &str,
        limit: u64,
    ) -> AppResult<Vec<MediaItemSummary>>;

    #[cfg_attr(not(test), allow(dead_code))]
    async fn get_media_item_tree(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
    ) -> AppResult<Option<MediaItemTree>>;

    #[cfg_attr(not(test), allow(dead_code))]
    async fn delete_media_item(&self, media_item_id: i64) -> AppResult<Vec<DriveFileRecord>>;
}

pub type MediaLibraryRepo = Arc<dyn MediaLibraryRepository>;
