//! `SeaORM` Entity for drive_file.

use sea_orm::entity::prelude::*;

#[cfg_attr(not(test), allow(dead_code))]
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "drive_file")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub drive_id: String,
    pub remote_file_id: String,
    pub parent_remote_file_id: Option<String>,
    #[sea_orm(column_type = "Text")]
    pub file_name: String,
    #[sea_orm(column_type = "Text")]
    pub remote_path: String,
    pub is_dir: bool,
    pub size: i64,
    pub hash_type: Option<String>,
    pub hash_value: Option<String>,
    #[sea_orm(column_type = "Text", nullable)]
    pub provider_meta_json: Option<String>,
    pub sync_state: String,
    pub sync_generation: Option<i64>,
    pub is_orphaned: bool,
    #[sea_orm(column_type = "Text", nullable)]
    pub orphaned_reason: Option<String>,
    pub shadowed_by_library_file_id: Option<i64>,
    pub media_item_id: Option<i64>,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
}

impl ActiveModelBehavior for ActiveModel {}
