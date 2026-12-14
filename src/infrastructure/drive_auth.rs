use std::sync::Arc;

use chrono::{DateTime, Utc};

use crate::{
    application::ports::{
        DriveAuthInspection, DriveAuthSession, DriveAuthTokenSnapshot, DriveAuthVerifyOutput,
    },
    error::{AppError, AppResult},
    infrastructure::client::{RequestError, pan123},
};

#[derive(Clone)]
pub struct Pan123DriveAuthSession {
    client: pan123::Client,
    on_cache_cleared: Arc<dyn Fn() + Send + Sync>,
}

impl Pan123DriveAuthSession {
    pub fn new(client: pan123::Client, on_cache_cleared: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            client,
            on_cache_cleared,
        }
    }
}

#[async_trait::async_trait]
impl DriveAuthSession for Pan123DriveAuthSession {
    async fn inspect(&self) -> DriveAuthInspection {
        let state = self.client.inspect_auth_state().await;
        let token = if state.access_token_present {
            state
                .expires_at
                .and_then(|dt| {
                    DateTime::<Utc>::from_timestamp(dt.unix_timestamp(), dt.nanosecond())
                })
                .map(|expires_at| DriveAuthTokenSnapshot {
                    expires_at,
                    is_expired: state.is_expired,
                })
        } else {
            None
        };
        DriveAuthInspection {
            credentials_configured: state.credentials_configured,
            has_refresh_token: state.has_refresh_token,
            token,
        }
    }

    async fn verify_connection(&self) -> AppResult<DriveAuthVerifyOutput> {
        let token = match self.client.get_token().await {
            Ok(token) => token,
            Err(err) => return Err(map_pan123_request_error(&self.client, err).await),
        };
        let files = match self.client.list(0).await {
            Ok(files) => files,
            Err(err) => return Err(map_pan123_request_error(&self.client, err).await),
        };
        Ok(DriveAuthVerifyOutput {
            root_entry_count: files.len(),
            masked_access_token: Some(pan123::mask_token(&token)),
        })
    }

    async fn clear_auth_cache(&self) -> AppResult<()> {
        if let Err(err) = self.client.clear_token_cache().await {
            return Err(map_pan123_request_error(&self.client, err).await);
        }
        (self.on_cache_cleared)();
        Ok(())
    }
}

async fn map_pan123_request_error(client: &pan123::Client, err: RequestError) -> AppError {
    let sanitized = client.redact_sensitive(&err.to_string()).await;
    match err {
        RequestError::Unauthorized => {
            AppError::Unauthorized("123 云盘授权无效或已过期 (401)".to_owned())
        }
        RequestError::TooManyRequests => {
            AppError::ExternalService("123 云盘接口请求过于频繁 (429)".to_owned(), true)
        }
        RequestError::BadRequest(_) => AppError::InvalidParameter(sanitized),
        RequestError::NotFound(_) | RequestError::ShareCancelled(_) => {
            AppError::ExternalService(sanitized, false)
        }
        RequestError::ServerError(_) => AppError::ExternalService(sanitized, true),
        RequestError::ConnectError(_) | RequestError::Timeout(_) => {
            AppError::Network(sanitized, true)
        }
        RequestError::Other(_) => AppError::ExternalService(sanitized, false),
        RequestError::AlreadyExists => AppError::Internal(sanitized),
    }
}
