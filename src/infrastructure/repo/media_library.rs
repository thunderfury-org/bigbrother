// Interim ADR-0006 (#215): wired into CliContext and runtime services in #217-#220.
#![cfg_attr(not(test), allow(dead_code))]

use sea_orm::DatabaseConnection;

use crate::{
    application::ports::{
        CommitLibraryFileInput, CommitLibraryFileResult, DriveDirInput, DriveFileRecord,
        DriveFileUpsert, LibraryFileWithDriveRecord, MediaItemSummary, MediaItemTree,
        MediaLibraryRepository, ReconcileInventoryResult,
    },
    domain::media::MediaType,
    error::AppResult,
    infrastructure::entity,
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
        entity::media_library::get_library_file_with_drive_file(&self.db, library_file_id).await
    }

    async fn find_drive_file_by_remote_id(
        &self,
        drive_id: &str,
        remote_file_id: &str,
    ) -> AppResult<Option<DriveFileRecord>> {
        entity::media_library::find_drive_file_by_remote_id(&self.db, drive_id, remote_file_id)
            .await
    }

    async fn find_drive_files_by_remote_id(
        &self,
        remote_file_id: &str,
    ) -> AppResult<Vec<DriveFileRecord>> {
        entity::media_library::find_drive_files_by_remote_id(&self.db, remote_file_id).await
    }

    async fn has_any_drive_files(&self, drive_id: &str) -> AppResult<bool> {
        entity::media_library::has_any_drive_files(&self.db, drive_id).await
    }

    async fn find_media_library_files(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
        season_number: Option<u32>,
        episode_number: Option<u32>,
    ) -> AppResult<Vec<LibraryFileWithDriveRecord>> {
        entity::media_library::find_media_library_files(
            &self.db,
            media_type,
            tmdb_id,
            season_number,
            episode_number,
        )
        .await
    }

    async fn commit_library_file_binding(
        &self,
        input: &CommitLibraryFileInput,
    ) -> AppResult<CommitLibraryFileResult> {
        entity::media_library::commit_library_file_binding(&self.db, input).await
    }

    async fn rebind_library_file(
        &self,
        library_file_id: i64,
        new_drive_file_id: i64,
    ) -> AppResult<Option<DriveFileRecord>> {
        entity::media_library::rebind_library_file(&self.db, library_file_id, new_drive_file_id)
            .await
    }

    async fn mark_drive_file_orphaned(&self, drive_file_id: i64, reason: &str) -> AppResult<()> {
        entity::media_library::mark_drive_file_orphaned(&self.db, drive_file_id, reason).await
    }

    async fn list_orphaned_drive_files(
        &self,
        drive_id: Option<&str>,
    ) -> AppResult<Vec<DriveFileRecord>> {
        entity::media_library::list_orphaned_drive_files(&self.db, drive_id).await
    }

    async fn delete_drive_file_by_id(&self, drive_file_id: i64) -> AppResult<()> {
        entity::media_library::delete_drive_file_by_id(&self.db, drive_file_id).await
    }

    async fn resolve_drive_dir_id(
        &self,
        drive_id: &str,
        remote_path: &str,
    ) -> AppResult<Option<String>> {
        entity::media_library::resolve_drive_dir_id(&self.db, drive_id, remote_path).await
    }

    async fn upsert_drive_dirs(
        &self,
        drive_id: &str,
        dirs: &[DriveDirInput],
    ) -> AppResult<Vec<DriveFileRecord>> {
        entity::media_library::upsert_drive_dirs(&self.db, drive_id, dirs).await
    }

    async fn invalidate_drive_dir_subtree(
        &self,
        drive_id: &str,
        remote_path: &str,
    ) -> AppResult<u64> {
        entity::media_library::invalidate_drive_dir_subtree(&self.db, drive_id, remote_path).await
    }

    async fn upsert_drive_files(
        &self,
        files: &[DriveFileUpsert],
    ) -> AppResult<Vec<DriveFileRecord>> {
        entity::media_library::upsert_drive_files(&self.db, files).await
    }

    async fn reconcile_drive_inventory(
        &self,
        drive_id: &str,
        entries: &[DriveFileUpsert],
        sync_generation: i64,
    ) -> AppResult<ReconcileInventoryResult> {
        entity::media_library::reconcile_drive_inventory(
            &self.db,
            drive_id,
            entries,
            sync_generation,
        )
        .await
    }

    async fn list_drive_files_by_drive(&self, drive_id: &str) -> AppResult<Vec<DriveFileRecord>> {
        entity::media_library::list_drive_files_by_drive(&self.db, drive_id).await
    }

    async fn list_all_library_files(&self) -> AppResult<Vec<LibraryFileWithDriveRecord>> {
        entity::media_library::list_all_library_files(&self.db).await
    }

    async fn delete_library_file(
        &self,
        library_file_id: i64,
    ) -> AppResult<Option<DriveFileRecord>> {
        entity::media_library::delete_library_file(&self.db, library_file_id).await
    }

    async fn prune_empty_media_nodes(&self) -> AppResult<u64> {
        entity::media_library::prune_empty_media_nodes(&self.db).await
    }

    async fn list_media_items(&self) -> AppResult<Vec<MediaItemSummary>> {
        entity::media_library::list_media_items(&self.db).await
    }

    async fn search_media_items(
        &self,
        keyword: &str,
        limit: u64,
    ) -> AppResult<Vec<MediaItemSummary>> {
        entity::media_library::search_media_items(&self.db, keyword, limit).await
    }

    async fn get_media_item_tree(
        &self,
        media_type: MediaType,
        tmdb_id: u32,
    ) -> AppResult<Option<MediaItemTree>> {
        entity::media_library::get_media_item_tree(&self.db, media_type, tmdb_id).await
    }

    async fn get_media_item_tree_by_id(
        &self,
        media_item_id: i64,
    ) -> AppResult<Option<MediaItemTree>> {
        entity::media_library::get_media_item_tree_by_id(&self.db, media_item_id).await
    }

    async fn delete_media_item(&self, media_item_id: i64) -> AppResult<Vec<DriveFileRecord>> {
        entity::media_library::delete_media_item(&self.db, media_item_id).await
    }
}

#[cfg(test)]
#[path = "media_library_tests.rs"]
mod tests;
