use std::collections::HashSet;

mod mutations;
mod queries;

use sea_orm::DatabaseConnection;

use crate::{
    application::ports::{
        CommitLibraryFileInput, CommitLibraryFileResult, DriveDirInput, DriveFileRecord,
        DriveFileUpsert, DriveSyncStateRecord, DriveSyncStateUpsert, LibraryFileWithDriveRecord,
        MediaItemCatalogRow, MediaItemRecord, MediaItemSummary, MediaItemTree,
        MediaLibraryRepository, OrphanMediaItemLink, PersistedAnomalyCounts,
        ReconcileInventoryResult, ShadowedDriveFileLink, ShadowedDriveFileWithWinner,
    },
    domain::media::MediaType,
    error::AppResult,
};

#[derive(Clone)]
pub struct SeaOrmMediaLibraryRepository {
    db: DatabaseConnection,
}

impl SeaOrmMediaLibraryRepository {
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }
}

#[async_trait::async_trait]
impl MediaLibraryRepository for SeaOrmMediaLibraryRepository {
    async fn get_library_file_with_drive_file(
        &self,
        library_file_id: i64,
    ) -> AppResult<Option<LibraryFileWithDriveRecord>> {
        self.get_library_file_with_drive_file_impl(library_file_id)
            .await
    }

    async fn find_drive_files_by_remote_id(
        &self,
        remote_file_id: &str,
    ) -> AppResult<Vec<DriveFileRecord>> {
        self.find_drive_files_by_remote_id_impl(remote_file_id)
            .await
    }

    async fn has_any_drive_files(&self, drive_id: &str) -> AppResult<bool> {
        self.has_any_drive_files_impl(drive_id).await
    }

    async fn find_media_library_files(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
        season_number: Option<u32>,
        episode_number: Option<u32>,
    ) -> AppResult<Vec<LibraryFileWithDriveRecord>> {
        self.find_media_library_files_impl(media_type, tmdb_id, season_number, episode_number)
            .await
    }

    async fn commit_library_file_binding(
        &self,
        input: &CommitLibraryFileInput,
    ) -> AppResult<CommitLibraryFileResult> {
        self.commit_library_file_binding_impl(input).await
    }

    async fn mark_drive_file_orphaned(&self, drive_file_id: i64, reason: &str) -> AppResult<()> {
        self.mark_drive_file_orphaned_impl(drive_file_id, reason)
            .await
    }

    async fn delete_drive_file_by_id(&self, drive_file_id: i64) -> AppResult<()> {
        self.delete_drive_file_by_id_impl(drive_file_id).await
    }

    async fn resolve_drive_dir_id(
        &self,
        drive_id: &str,
        remote_path: &str,
    ) -> AppResult<Option<String>> {
        self.resolve_drive_dir_id_impl(drive_id, remote_path).await
    }

    async fn upsert_drive_dirs(
        &self,
        drive_id: &str,
        dirs: &[DriveDirInput],
    ) -> AppResult<Vec<DriveFileRecord>> {
        self.upsert_drive_dirs_impl(drive_id, dirs).await
    }

    async fn invalidate_drive_dir_subtree(
        &self,
        drive_id: &str,
        remote_path: &str,
    ) -> AppResult<u64> {
        self.invalidate_drive_dir_subtree_impl(drive_id, remote_path)
            .await
    }

    async fn reconcile_drive_inventory(
        &self,
        drive_id: &str,
        entries: &[DriveFileUpsert],
        sync_generation: i64,
    ) -> AppResult<ReconcileInventoryResult> {
        self.reconcile_drive_inventory_impl(drive_id, entries, sync_generation)
            .await
    }

    async fn list_drive_files_by_drive(&self, drive_id: &str) -> AppResult<Vec<DriveFileRecord>> {
        self.list_drive_files_by_drive_impl(drive_id).await
    }

    async fn list_all_library_files(&self) -> AppResult<Vec<LibraryFileWithDriveRecord>> {
        self.list_all_library_files_impl().await
    }

    async fn delete_library_file(
        &self,
        library_file_id: i64,
    ) -> AppResult<Option<DriveFileRecord>> {
        self.delete_library_file_impl(library_file_id).await
    }

    async fn prune_empty_media_nodes(&self) -> AppResult<u64> {
        self.prune_empty_media_nodes_impl().await
    }

    async fn list_media_items(&self) -> AppResult<Vec<MediaItemSummary>> {
        self.list_media_items_impl().await
    }

    async fn search_media_items(
        &self,
        keyword: &str,
        limit: u64,
    ) -> AppResult<Vec<MediaItemSummary>> {
        self.search_media_items_impl(keyword, limit).await
    }

    async fn get_media_item_tree(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
    ) -> AppResult<Option<MediaItemTree>> {
        self.get_media_item_tree_impl(media_type, tmdb_id).await
    }

    async fn get_media_item_tree_by_id(
        &self,
        media_item_id: i64,
    ) -> AppResult<Option<MediaItemTree>> {
        self.get_media_item_tree_by_id_impl(media_item_id).await
    }

    async fn delete_media_item(&self, media_item_id: i64) -> AppResult<Vec<DriveFileRecord>> {
        self.delete_media_item_impl(media_item_id).await
    }

    async fn upsert_drive_sync_states(
        &self,
        records: &[DriveSyncStateUpsert],
    ) -> AppResult<Vec<DriveSyncStateRecord>> {
        self.upsert_drive_sync_states_impl(records).await
    }

    async fn list_drive_sync_states(&self) -> AppResult<Vec<DriveSyncStateRecord>> {
        self.list_drive_sync_states_impl().await
    }

    async fn list_media_item_catalog_rows(&self) -> AppResult<Vec<MediaItemCatalogRow>> {
        self.list_media_item_catalog_rows_impl().await
    }

    #[cfg(test)]
    async fn list_unbound_active_drive_files(&self) -> AppResult<Vec<DriveFileRecord>> {
        self.list_unbound_active_drive_files_impl().await
    }

    async fn list_orphaned_drive_files(&self) -> AppResult<Vec<DriveFileRecord>> {
        self.list_orphaned_drive_files_impl().await
    }

    async fn get_drive_file_by_id(&self, drive_file_id: i64) -> AppResult<Option<DriveFileRecord>> {
        self.get_drive_file_by_id_impl(drive_file_id).await
    }

    async fn is_drive_file_bound(&self, drive_file_id: i64) -> AppResult<bool> {
        self.is_drive_file_bound_impl(drive_file_id).await
    }

    async fn delete_media_season(
        &self,
        media_item_id: i64,
        season_number: u32,
    ) -> AppResult<Vec<DriveFileRecord>> {
        self.delete_media_season_impl(media_item_id, season_number)
            .await
    }

    async fn delete_media_episode(
        &self,
        media_item_id: i64,
        season_number: u32,
        episode_number: u32,
    ) -> AppResult<Vec<DriveFileRecord>> {
        self.delete_media_episode_impl(media_item_id, season_number, episode_number)
            .await
    }

    async fn sync_drive_file_anomaly_links(
        &self,
        shadowed_links: &[ShadowedDriveFileLink],
        orphan_links: &[OrphanMediaItemLink],
    ) -> AppResult<()> {
        self.sync_drive_file_anomaly_links_impl(shadowed_links, orphan_links)
            .await
    }

    async fn get_persisted_anomaly_counts(
        &self,
        enabled_drive_ids: &HashSet<String>,
    ) -> AppResult<PersistedAnomalyCounts> {
        self.get_persisted_anomaly_counts_impl(enabled_drive_ids)
            .await
    }

    async fn count_orphaned_drive_files(&self) -> AppResult<u64> {
        self.count_orphaned_drive_files_impl().await
    }

    async fn list_shadowed_drive_files(&self) -> AppResult<Vec<ShadowedDriveFileWithWinner>> {
        self.list_shadowed_drive_files_impl().await
    }

    async fn list_shadowed_drive_files_for_media_item(
        &self,
        media_item_id: i64,
    ) -> AppResult<Vec<DriveFileRecord>> {
        self.list_shadowed_drive_files_for_media_item_impl(media_item_id)
            .await
    }

    async fn list_orphaned_drive_files_for_media_item(
        &self,
        media_item_id: i64,
    ) -> AppResult<Vec<DriveFileRecord>> {
        self.list_orphaned_drive_files_for_media_item_impl(media_item_id)
            .await
    }

    async fn find_media_items_by_ids(
        &self,
        media_item_ids: &[i64],
    ) -> AppResult<Vec<MediaItemRecord>> {
        self.find_media_items_by_ids_impl(media_item_ids).await
    }
}

#[cfg(test)]
#[path = "../media_library_tests.rs"]
mod tests;
