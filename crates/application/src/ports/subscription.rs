use std::sync::Arc;

use chrono::{DateTime, Utc};

use bigbrother_domain::{error::AppResult, subscription::SubscriptionMediaType};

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
