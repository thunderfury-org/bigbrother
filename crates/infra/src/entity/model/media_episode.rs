//! `SeaORM` Entity for media_episode.

use sea_orm::entity::prelude::*;

#[cfg_attr(not(test), allow(dead_code))]
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "media_episode")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub media_item_id: i64,
    pub media_season_id: i64,
    pub season_number: i32,
    pub episode_number: i32,
    pub second_episode_number: Option<i32>,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
}

impl ActiveModelBehavior for ActiveModel {}
