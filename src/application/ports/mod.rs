pub mod community;
pub mod drive;
pub mod drive_auth;
pub mod event_bus;
pub mod import;
pub mod integration_check;
pub mod library_update;
pub mod media_library;
pub mod notify;
pub mod share;

pub use community::{
    CommunityCatalog, CommunityCatalogHandle, CommunityThread, CommunityThreadShares,
};
pub use drive::{DriveRegistry, DriveRegistryHandle, RegisteredDrive};
pub use drive_auth::{
    DriveAuthAction, DriveAuthGateway, DriveAuthGatewayHandle, DriveAuthInspection,
    DriveAuthSession, DriveAuthSessionHandle, DriveAuthTokenSnapshot, DriveAuthVerifyOutput,
    DriveAuthorizationState, DriveQrAuthMode, DriveQrPollOutcome, DriveQrSessionStart,
};
pub use event_bus::{Event, EventPublisher, EventPublisherHandle, publish_event};
#[allow(unused_imports)]
pub use import::TransferSavedFile;
pub use import::{
    LibraryGateway, LibraryGatewayHandle, MetadataCatalog, MetadataCatalogHandle,
    ShareSaveFileRequest, TitleExtractor, TitleExtractorHandle,
};
pub use integration_check::{
    IntegrationProbe, IntegrationProbeDetails, IntegrationProbeHandle, IntegrationProbeSuccess,
    IntegrationTarget,
};
pub use library_update::{
    LibraryMediaUpdate, LibraryMediaUpdateKind, LibraryUpdateNotifier, LibraryUpdateNotifierHandle,
    NoopLibraryUpdateNotifier, notify_library_updates,
};
pub use media_library::{
    CommitLibraryFileInput, CommitLibraryFileResult, DriveDirInput, DriveFileRecord,
    DriveFileSyncState, DriveFileUpsert, DriveSyncStateRecord, DriveSyncStateUpsert,
    EpisodeSlotInput, LibraryFileMetadataInput, LibraryFileRecord, LibraryFileWithDriveRecord,
    MediaEpisodeRecord, MediaEpisodeTree, MediaItemCatalogRow, MediaItemRecord, MediaItemSummary,
    MediaItemTree, MediaItemUpsert, MediaLibraryRepo, MediaLibraryRepository, MediaSeasonRecord,
    MediaSeasonTree, OrphanMediaItemLink, PersistedAnomalyCounts, PersistedDriveSyncStatus,
    ReconcileInventoryResult, ShadowedDriveFileLink, ShadowedDriveFileWithWinner,
};
pub use notify::{Message, MessageSender};
pub use share::{ShareResolver, ShareResolverHandle};

use std::{sync::Arc, time::Duration};

use chrono::{DateTime, Utc};

use crate::{
    domain::{
        import_record::{ImportSourceKind, ImportStatus},
        subscription::SubscriptionMediaType,
    },
    error::AppResult,
};

#[async_trait::async_trait]
pub trait DownloadUrlCache: Send + Sync {
    async fn get_download_url(&self, key: &str) -> AppResult<Option<String>>;
    async fn set_download_url(&self, key: &str, url: &str, ttl: Duration) -> AppResult<()>;
}

pub type DownloadUrlCacheHandle = Arc<dyn DownloadUrlCache>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadUrlRequest {
    pub drive_id: String,
    pub remote_file_id: String,
    pub provider_meta_json: Option<String>,
    pub user_agent: Option<String>,
}

#[async_trait::async_trait]
pub trait DownloadUrlSource: Send + Sync {
    fn scopes_download_url_by_user_agent(&self, _drive_id: &str) -> bool {
        true
    }

    async fn get_download_url(&self, request: &DownloadUrlRequest) -> AppResult<String>;
}

pub type DownloadUrlSourceHandle = Arc<dyn DownloadUrlSource>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalEntry {
    pub path: String,
    pub is_dir: bool,
}

#[async_trait::async_trait]
pub trait FileStore: Send + Sync {
    async fn read_to_string_if_exists(&self, path: &str) -> AppResult<Option<String>>;
    async fn metadata_len_if_exists(&self, path: &str) -> AppResult<Option<u64>>;
    async fn ensure_parent_dir(&self, path: &str) -> AppResult<()>;
    async fn write(&self, path: &str, content: &[u8]) -> AppResult<()>;
    async fn read_dir(&self, path: &str) -> AppResult<Vec<LocalEntry>>;
    async fn remove_file(&self, path: &str) -> AppResult<()>;
    async fn remove_dir_all(&self, path: &str) -> AppResult<()>;
    async fn remove_file_if_exists(&self, path: &str) -> AppResult<()>;
    async fn remove_dir_all_if_exists(&self, path: &str) -> AppResult<()>;
}

pub type FileStoreHandle = Arc<dyn FileStore>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileIndexRecordInput {
    pub size: u64,
    pub hash_type: String,
    pub hash_value: String,
    pub file_name: String,
    pub file_path: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileLocationRecord {
    pub file_name: String,
    pub file_path: String,
    pub descriptions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSearchRecord {
    pub id: i64,
    pub size: u64,
    pub hash_type: String,
    pub hash_value: String,
    pub locations: Vec<FileLocationRecord>,
    pub rank: i64,
}

#[async_trait::async_trait]
pub trait FileIndexRepository: Send + Sync {
    async fn record_files(&self, files: &[FileIndexRecordInput]) -> AppResult<()>;
    async fn search_files(&self, keyword: &str, limit: u64) -> AppResult<Vec<FileSearchRecord>>;
    async fn get_records_by_ids(&self, ids: &[i64]) -> AppResult<Vec<FileSearchRecord>>;
}

pub type FileIndexRepo = Arc<dyn FileIndexRepository>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelegramExportStateRecord {
    pub source_type: String,
    pub source_value: String,
    pub description: Option<String>,
    pub status: String,
    pub error: Option<String>,
    pub attempt_count: i64,
    pub first_seen_at: String,
    pub last_attempt_at: String,
}

#[async_trait::async_trait]
pub trait TelegramExportStateRepository: Send + Sync {
    async fn get(
        &self,
        source_type: &str,
        source_value: &str,
    ) -> AppResult<Option<TelegramExportStateRecord>>;
    async fn upsert(&self, record: &TelegramExportStateRecord) -> AppResult<()>;
}

pub type TelegramExportStateRepo = Arc<dyn TelegramExportStateRepository>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportRecordCreate {
    pub source_kind: ImportSourceKind,
    pub source: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportRecordFinalize {
    pub status: ImportStatus,
    pub summary_json: String,
    pub error_kind: Option<String>,
    pub error_message: Option<String>,
    pub finished_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportRecordView {
    pub id: i64,
    pub source_kind: ImportSourceKind,
    pub source: String,
    pub status: ImportStatus,
    pub summary_json: Option<String>,
    pub error_kind: Option<String>,
    pub error_message: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportRecordFilter {
    pub status: Option<ImportStatus>,
    pub source_kind: Option<ImportSourceKind>,
    pub since: Option<DateTime<Utc>>,
    pub until: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportRecordPaging {
    pub cursor: Option<i64>,
    pub limit: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportRecordPage {
    pub items: Vec<ImportRecordView>,
    pub next_cursor: Option<i64>,
}

#[async_trait::async_trait]
pub trait ImportRecordRepository: Send + Sync {
    async fn create(&self, input: &ImportRecordCreate) -> AppResult<i64>;
    async fn finalize(&self, id: i64, update: &ImportRecordFinalize) -> AppResult<()>;
    async fn get(&self, id: i64) -> AppResult<Option<ImportRecordView>>;
    async fn list(
        &self,
        filter: &ImportRecordFilter,
        paging: ImportRecordPaging,
    ) -> AppResult<ImportRecordPage>;
}

pub type ImportRecordRepo = Arc<dyn ImportRecordRepository>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubscriptionRecord {
    pub id: i64,
    pub tmdb_id: u32,
    pub media_type: SubscriptionMediaType,
    pub title_zh: Option<String>,
    pub title_en: Option<String>,
    pub year: Option<String>,
    pub poster_path: Option<String>,
    pub overview: Option<String>,
    pub create_time: DateTime<Utc>,
    pub update_time: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubscriptionCreateInput {
    pub tmdb_id: u32,
    pub media_type: SubscriptionMediaType,
    pub title_zh: Option<String>,
    pub title_en: Option<String>,
    pub year: Option<String>,
    pub poster_path: Option<String>,
    pub overview: Option<String>,
}

#[async_trait::async_trait]
pub trait SubscriptionRepository: Send + Sync {
    async fn list_all(&self) -> AppResult<Vec<SubscriptionRecord>>;
    async fn get_by_id(&self, id: i64) -> AppResult<Option<SubscriptionRecord>>;
    async fn find_by_tmdb_id(
        &self,
        tmdb_id: u32,
        media_type: &SubscriptionMediaType,
    ) -> AppResult<Option<SubscriptionRecord>>;
    async fn create(&self, input: &SubscriptionCreateInput) -> AppResult<i64>;
    async fn update_display(
        &self,
        id: i64,
        year: Option<String>,
        poster_path: Option<String>,
        overview: Option<String>,
    ) -> AppResult<()>;
    async fn delete(&self, id: i64) -> AppResult<()>;
}

pub type SubscriptionRepo = Arc<dyn SubscriptionRepository>;
