use std::sync::Arc;

use chrono::{DateTime, Utc};
use qrcode::{QrCode, render::svg};

use crate::{
    application::ports::{
        DriveAuthInspection, DriveAuthSession, DriveAuthTokenSnapshot, DriveAuthVerifyOutput,
        DriveQrAuthMode, DriveQrPollOutcome, DriveQrSessionStart,
    },
    error::{AppError, AppResult},
    infrastructure::client::{
        RequestError, pan115_drive,
        pan115_drive::{Pan115DriveClient, Pan115QrAuthMode, Pan115QrSessionOutcome},
        pan123,
        quark::{self, QuarkDriveClient, QuarkQrSessionOutcome},
    },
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
            has_cookie: false,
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

#[derive(Clone)]
pub struct Pan115DriveAuthSession {
    client: Pan115DriveClient,
    on_cache_cleared: Arc<dyn Fn() + Send + Sync>,
}

impl Pan115DriveAuthSession {
    pub fn new(client: Pan115DriveClient, on_cache_cleared: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            client,
            on_cache_cleared,
        }
    }

    async fn verify_token_connectivity(
        &self,
        access_token: &str,
    ) -> AppResult<DriveAuthVerifyOutput> {
        if let Err(err) = self.client.user_info().await {
            return Err(map_pan115_request_error(&self.client, err).await);
        }
        let files = match self.client.list_files("0").await {
            Ok(files) => files,
            Err(err) => return Err(map_pan115_request_error(&self.client, err).await),
        };
        Ok(DriveAuthVerifyOutput {
            root_entry_count: files.len(),
            masked_access_token: Some(pan115_drive::mask_pan115_token(access_token)),
        })
    }
}

#[async_trait::async_trait]
impl DriveAuthSession for Pan115DriveAuthSession {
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
            has_cookie: state.has_cookie,
            token,
        }
    }

    async fn verify_connection(&self) -> AppResult<DriveAuthVerifyOutput> {
        let token = match self.client.get_access_token().await {
            Ok(token) => token,
            Err(err) => return Err(map_pan115_request_error(&self.client, err).await),
        };
        self.verify_token_connectivity(&token).await
    }

    async fn reauthorize(&self) -> AppResult<DriveAuthVerifyOutput> {
        let token = match self.client.force_refresh().await {
            Ok(token) => token,
            Err(err) => return Err(map_pan115_request_error(&self.client, err).await),
        };
        self.verify_token_connectivity(&token).await
    }

    async fn clear_auth_cache(&self) -> AppResult<()> {
        if let Err(err) = self.client.clear_token_cache().await {
            return Err(map_pan115_request_error(&self.client, err).await);
        }
        (self.on_cache_cleared)();
        Ok(())
    }

    async fn start_qr_auth(&self, openapi_only: bool) -> AppResult<DriveQrSessionStart> {
        let start = match self.client.start_qr_session(openapi_only).await {
            Ok(start) => start,
            Err(err) => return Err(map_pan115_request_error(&self.client, err).await),
        };
        let qrcode_svg = render_qr_svg(&start.qrcode_url)?;
        Ok(DriveQrSessionStart {
            session_id: start.session_id,
            mode: map_qr_mode(start.mode),
            qrcode_url: start.qrcode_url,
            qrcode_svg,
            qrcode_image: None,
            expires_in: start.expires_in,
        })
    }

    async fn poll_qr_auth(&self, session_id: &str) -> AppResult<DriveQrPollOutcome> {
        let outcome = match self.client.poll_qr_session(session_id).await {
            Ok(outcome) => outcome,
            Err(err) => return Err(map_pan115_request_error(&self.client, err).await),
        };
        Ok(match outcome {
            Pan115QrSessionOutcome::Waiting => DriveQrPollOutcome::Waiting,
            Pan115QrSessionOutcome::Scanned => DriveQrPollOutcome::Scanned,
            Pan115QrSessionOutcome::Confirmed { mode, has_cookie } => {
                DriveQrPollOutcome::Confirmed {
                    mode: map_qr_mode(mode),
                    has_cookie,
                }
            }
            Pan115QrSessionOutcome::FallbackPkce { qrcode_url, error } => {
                let qrcode_svg = render_qr_svg(&qrcode_url)?;
                DriveQrPollOutcome::FallbackPkce {
                    qrcode_url,
                    qrcode_svg,
                    error,
                }
            }
            Pan115QrSessionOutcome::Expired => DriveQrPollOutcome::Expired,
            Pan115QrSessionOutcome::Canceled => DriveQrPollOutcome::Canceled,
        })
    }
}

fn map_qr_mode(mode: Pan115QrAuthMode) -> DriveQrAuthMode {
    match mode {
        Pan115QrAuthMode::Hybrid => DriveQrAuthMode::Hybrid,
        Pan115QrAuthMode::OpenApiOnly => DriveQrAuthMode::OpenApiOnly,
    }
}

fn render_qr_svg(content: &str) -> AppResult<String> {
    let code = QrCode::new(content.as_bytes())
        .map_err(|e| AppError::Internal(format!("generate pan115 qr svg failed: {e}")))?;
    Ok(code
        .render::<svg::Color<'_>>()
        .min_dimensions(220, 220)
        .dark_color(svg::Color("#111827"))
        .light_color(svg::Color("#ffffff"))
        .build())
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

pub(crate) async fn map_pan115_request_error(
    client: &Pan115DriveClient,
    err: RequestError,
) -> AppError {
    let sanitized = client.redact_sensitive(&err.to_string()).await;
    match err {
        RequestError::Unauthorized => {
            AppError::Unauthorized("115 网盘授权无效或已过期，请扫码授权或检查凭据".to_owned())
        }
        RequestError::TooManyRequests => {
            AppError::ExternalService("115 网盘接口请求过于频繁 (429)".to_owned(), true)
        }
        RequestError::BadRequest(_) => AppError::InvalidParameter(sanitized),
        RequestError::NotFound(_) | RequestError::ShareCancelled(_) => {
            AppError::NotFound(sanitized)
        }
        RequestError::ServerError(_) => AppError::ExternalService(sanitized, true),
        RequestError::ConnectError(_) | RequestError::Timeout(_) => {
            AppError::Network(sanitized, true)
        }
        RequestError::Other(_) => AppError::ExternalService(sanitized, false),
        RequestError::AlreadyExists => AppError::Internal(sanitized),
    }
}

#[derive(Clone)]
pub struct QuarkDriveAuthSession {
    client: QuarkDriveClient,
    on_cache_cleared: Arc<dyn Fn() + Send + Sync>,
}

impl QuarkDriveAuthSession {
    pub fn new(client: QuarkDriveClient, on_cache_cleared: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            client,
            on_cache_cleared,
        }
    }

    async fn verify_channels(&self, access_token: &str) -> AppResult<DriveAuthVerifyOutput> {
        if let Err(err) = self.client.tv_user_info().await {
            return Err(map_quark_request_error(&self.client, err).await);
        }
        let files = if self.client.has_configured_cookie()
            || self.client.effective_cookie().await.is_some()
        {
            match self.client.verify_web_root().await {
                Ok(files) => files,
                Err(err) => return Err(map_quark_request_error(&self.client, err).await),
            }
        } else {
            match self.client.list_files_tv("0").await {
                Ok(files) => files,
                Err(err) => return Err(map_quark_request_error(&self.client, err).await),
            }
        };
        Ok(DriveAuthVerifyOutput {
            root_entry_count: files.len(),
            masked_access_token: Some(quark::mask_quark_token(access_token)),
        })
    }
}

#[async_trait::async_trait]
impl DriveAuthSession for QuarkDriveAuthSession {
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
            has_cookie: state.has_cookie,
            token,
        }
    }

    async fn verify_connection(&self) -> AppResult<DriveAuthVerifyOutput> {
        let token = match self.client.get_tv_access_token().await {
            Ok(token) => token,
            Err(err) => {
                if self.client.effective_cookie().await.is_some() && !self.client.has_tv_auth_sync()
                {
                    return Err(AppError::InvalidParameter(
                        "已配置夸克网页 Cookie，但尚未完成夸克 TV 扫码授权，请完成扫码以启用原画 302 播放"
                            .to_owned(),
                    ));
                }
                return Err(map_quark_request_error(&self.client, err).await);
            }
        };
        self.verify_channels(&token).await
    }

    async fn reauthorize(&self) -> AppResult<DriveAuthVerifyOutput> {
        let token = match self.client.force_refresh_tv_token().await {
            Ok(token) => token,
            Err(err) => return Err(map_quark_request_error(&self.client, err).await),
        };
        self.verify_channels(&token).await
    }

    async fn clear_auth_cache(&self) -> AppResult<()> {
        if let Err(err) = self.client.clear_token_cache().await {
            return Err(map_quark_request_error(&self.client, err).await);
        }
        (self.on_cache_cleared)();
        Ok(())
    }

    async fn start_qr_auth(&self, _openapi_only: bool) -> AppResult<DriveQrSessionStart> {
        let start = match self.client.start_qr_session().await {
            Ok(start) => start,
            Err(err) => return Err(map_quark_request_error(&self.client, err).await),
        };
        Ok(DriveQrSessionStart {
            session_id: start.session_id,
            mode: DriveQrAuthMode::OpenApiOnly,
            qrcode_url: String::new(),
            qrcode_svg: String::new(),
            qrcode_image: Some(start.qrcode_data_url),
            expires_in: start.expires_in,
        })
    }

    async fn poll_qr_auth(&self, session_id: &str) -> AppResult<DriveQrPollOutcome> {
        let outcome = match self.client.poll_qr_session(session_id).await {
            Ok(outcome) => outcome,
            Err(err) => return Err(map_quark_request_error(&self.client, err).await),
        };
        Ok(match outcome {
            QuarkQrSessionOutcome::Waiting => DriveQrPollOutcome::Waiting,
            QuarkQrSessionOutcome::Confirmed { has_cookie } => DriveQrPollOutcome::Confirmed {
                mode: DriveQrAuthMode::OpenApiOnly,
                has_cookie,
            },
            QuarkQrSessionOutcome::Expired => DriveQrPollOutcome::Expired,
        })
    }
}

pub(crate) async fn map_quark_request_error(
    client: &QuarkDriveClient,
    err: RequestError,
) -> AppError {
    let sanitized = client.redact_sensitive(&err.to_string()).await;
    match err {
        RequestError::Unauthorized => AppError::Unauthorized(
            "夸克网盘授权无效或已过期，请检查 Cookie 或重新完成 TV 扫码授权".to_owned(),
        ),
        RequestError::TooManyRequests => {
            AppError::ExternalService("夸克网盘接口请求过于频繁 (429)".to_owned(), true)
        }
        RequestError::BadRequest(_) => AppError::InvalidParameter(sanitized),
        RequestError::NotFound(_) | RequestError::ShareCancelled(_) => {
            AppError::NotFound(sanitized)
        }
        RequestError::ServerError(_) => AppError::ExternalService(sanitized, true),
        RequestError::ConnectError(_) | RequestError::Timeout(_) => {
            AppError::Network(sanitized, true)
        }
        RequestError::Other(_) => AppError::ExternalService(sanitized, false),
        RequestError::AlreadyExists => AppError::Internal(sanitized),
    }
}

#[cfg(test)]
#[path = "drive_auth_tests.rs"]
mod tests;
