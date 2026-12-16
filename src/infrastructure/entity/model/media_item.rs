//! `SeaORM` Entity for media_item.

use sea_orm::entity::prelude::*;

#[cfg_attr(not(test), allow(dead_code))]
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "media_item")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub media_type: String,
    pub tmdb_id: i32,
    #[sea_orm(column_type = "Text")]
    pub title: String,
    #[sea_orm(column_type = "Text", nullable)]
    pub original_title: Option<String>,
    pub year: Option<String>,
    pub category: Option<String>,
    pub subcategory: Option<String>,
    #[sea_orm(column_type = "Text")]
    pub library_dir_rel_path: String,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
}

impl ActiveModelBehavior for ActiveModel {}
