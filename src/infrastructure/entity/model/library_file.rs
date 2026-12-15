//! `SeaORM` Entity for library_file.

use sea_orm::entity::prelude::*;

#[cfg_attr(not(test), allow(dead_code))]
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "library_file")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub media_item_id: i64,
    pub media_episode_id: Option<i64>,
    pub file_role: String,
    pub subtitle_lang: Option<String>,
    #[sea_orm(column_type = "Text")]
    pub logical_rel_path: String,
    #[sea_orm(column_type = "Text")]
    pub file_name: String,
    pub extension: String,
    pub size: i64,
    pub hash_type: Option<String>,
    pub hash_value: Option<String>,
    pub resolution: Option<String>,
    pub quality: Option<String>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub hdr: Option<String>,
    pub release_group: Option<String>,
    pub active_drive_file_id: i64,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
}

impl ActiveModelBehavior for ActiveModel {}
