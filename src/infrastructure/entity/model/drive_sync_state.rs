//! `SeaORM` Entity for drive_sync_state.

use sea_orm::entity::prelude::*;

#[cfg_attr(not(test), allow(dead_code))]
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "drive_sync_state")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    #[sea_orm(unique)]
    pub drive_id: String,
    pub status: String,
    pub started_at: DateTimeUtc,
    pub finished_at: DateTimeUtc,
    #[sea_orm(column_type = "Text", nullable)]
    pub error: Option<String>,
    pub scanned_files: i64,
    pub scanned_dirs: i64,
    pub upserted_files: i64,
    pub pruned_files: i64,
    pub strm_created: i32,
    pub strm_modified: i32,
    pub strm_deleted: i32,
    pub strm_unchanged: i32,
    pub skipped_unmatched: i32,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
}

impl ActiveModelBehavior for ActiveModel {}
