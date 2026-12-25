use std::sync::Arc;

use chrono::{DateTime, Utc};

use bigbrother_domain::error::{AppError, AppResult};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveQrAuthMode {
    Hybrid,
    OpenApiOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveQrSessionStart {
    pub session_id: String,
    pub mode: DriveQrAuthMode,
    pub qrcode_url: String,
    pub qrcode_svg: String,
    pub qrcode_image: Option<String>,
    pub expires_in: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriveQrPollOutcome {
    Waiting,
    Scanned,
    Confirmed {
        mode: DriveQrAuthMode,
        has_cookie: bool,
    },
    FallbackPkce {
        qrcode_url: String,
        qrcode_svg: String,
        error: String,
    },
    Expired,
    Canceled,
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
    pub has_cookie: bool,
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
    async fn reauthorize(&self) -> AppResult<DriveAuthVerifyOutput> {
        self.clear_auth_cache().await?;
        self.verify_connection().await
    }
    async fn clear_auth_cache(&self) -> AppResult<()>;
    async fn start_qr_auth(&self, _openapi_only: bool) -> AppResult<DriveQrSessionStart> {
        Err(AppError::InvalidParameter(
            "this drive provider does not support QR authorization".to_owned(),
        ))
    }
    async fn poll_qr_auth(&self, _session_id: &str) -> AppResult<DriveQrPollOutcome> {
        Err(AppError::InvalidParameter(
            "this drive provider does not support QR authorization".to_owned(),
        ))
    }
}

pub type DriveAuthSessionHandle = Arc<dyn DriveAuthSession>;

pub trait DriveAuthGateway: Send + Sync {
    fn snapshot_session(&self, drive_id: &str) -> AppResult<DriveAuthSessionHandle>;
}

pub type DriveAuthGatewayHandle = Arc<dyn DriveAuthGateway>;
