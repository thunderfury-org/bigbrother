//! `SeaORM` Entity for media_season.

use sea_orm::entity::prelude::*;

#[cfg_attr(not(test), allow(dead_code))]
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "media_season")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub media_item_id: i64,
    pub season_number: i32,
    #[sea_orm(column_type = "Text")]
    pub rel_path: String,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
}

impl ActiveModelBehavior for ActiveModel {}
