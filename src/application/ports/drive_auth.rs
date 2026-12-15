use std::sync::Arc;

use chrono::{DateTime, Utc};

use crate::error::AppResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveAuthorizationState {
    Unconfigured,
    Unauthorized,
    Authorized,
    Expired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveAuthAction {
    Test,
    Reauthorize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveAuthTokenSnapshot {
    pub expires_at: DateTime<Utc>,
    pub is_expired: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveAuthInspection {
    pub credentials_configured: bool,
    pub has_refresh_token: bool,
    pub token: Option<DriveAuthTokenSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveAuthVerifyOutput {
    pub root_entry_count: usize,
    pub masked_access_token: Option<String>,
}

#[async_trait::async_trait]
pub trait DriveAuthSession: Send + Sync {
    async fn inspect(&self) -> DriveAuthInspection;
    async fn verify_connection(&self) -> AppResult<DriveAuthVerifyOutput>;
    async fn clear_auth_cache(&self) -> AppResult<()>;
}

pub type DriveAuthSessionHandle = Arc<dyn DriveAuthSession>;

pub trait DriveAuthGateway: Send + Sync {
    fn snapshot_session(&self, drive_id: &str) -> AppResult<DriveAuthSessionHandle>;
}

pub type DriveAuthGatewayHandle = Arc<dyn DriveAuthGateway>;
