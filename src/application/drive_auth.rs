use std::{
    collections::HashMap,
    sync::{
        Arc, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};

use chrono::{DateTime, Utc};
use tokio::sync::Mutex;

use crate::{
    application::ports::{
        DriveAuthAction, DriveAuthGatewayHandle, DriveAuthInspection, DriveAuthSession,
        DriveAuthVerifyOutput, DriveAuthorizationState, DriveQrPollOutcome, DriveQrSessionStart,
    },
    error::{AppError, AppResult},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveAuthLastCheck {
    pub action: DriveAuthAction,
    pub ok: bool,
    pub checked_at: DateTime<Utc>,
    pub error: Option<String>,
    pub root_entry_count: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveAuthStatus {
    pub credentials_configured: bool,
    pub status: DriveAuthorizationState,
    pub expires_at: Option<DateTime<Utc>>,
    pub has_refresh_token: bool,
    pub has_cookie: bool,
    pub last_check: Option<DriveAuthLastCheck>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveAuthOutcome {
    pub status: DriveAuthStatus,
    pub verify: DriveAuthVerifyOutput,
}

#[derive(Debug, Clone)]
pub struct DriveAuthFailure {
    pub error: AppError,
    pub status: Option<DriveAuthStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveQrPollResult {
    pub outcome: DriveQrPollOutcome,
    pub drive_auth: Option<DriveAuthStatus>,
}

struct DriveAuthEntryState {
    op_lock: Arc<Mutex<()>>,
    last_check: RwLock<Option<DriveAuthLastCheck>>,
    config_generation: AtomicU64,
}

impl Default for DriveAuthEntryState {
    fn default() -> Self {
        Self {
            op_lock: Arc::new(Mutex::new(())),
            last_check: RwLock::new(None),
            config_generation: AtomicU64::new(0),
        }
    }
}

#[derive(Clone)]
pub struct DriveAuthorizationService {
    gateway: DriveAuthGatewayHandle,
    states: Arc<RwLock<HashMap<String, Arc<DriveAuthEntryState>>>>,
}

impl DriveAuthorizationService {
    pub fn new(gateway: DriveAuthGatewayHandle) -> Self {
        Self {
            gateway,
            states: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub async fn status(&self, drive_id: &str) -> AppResult<DriveAuthStatus> {
        let session = self.gateway.snapshot_session(drive_id)?;
        let state = self.entry_state(drive_id);
        let inspection = session.inspect().await;
        Ok(build_status(&state, inspection))
    }

    pub async fn test_connection(
        &self,
        drive_id: &str,
    ) -> Result<DriveAuthOutcome, Box<DriveAuthFailure>> {
        let state = self.entry_state(drive_id);
        let _guard = state.op_lock.lock().await;
        let gen_at_start = state.config_generation.load(Ordering::SeqCst);
        let session = self.gateway.snapshot_session(drive_id).map_err(|error| {
            Box::new(DriveAuthFailure {
                error,
                status: None,
            })
        })?;
        let result = session.verify_connection().await;
        finish_check(
            session.as_ref(),
            &state,
            DriveAuthAction::Test,
            gen_at_start,
            result,
        )
        .await
    }

    pub async fn force_reauthorize(
        &self,
        drive_id: &str,
    ) -> Result<DriveAuthOutcome, Box<DriveAuthFailure>> {
        let state = self.entry_state(drive_id);
        let _guard = state.op_lock.lock().await;
        let gen_at_start = state.config_generation.load(Ordering::SeqCst);
        let session = self.gateway.snapshot_session(drive_id).map_err(|error| {
            Box::new(DriveAuthFailure {
                error,
                status: None,
            })
        })?;

        let inspection = session.inspect().await;
        if !inspection.credentials_configured {
            let err = AppError::InvalidParameter("drive credentials are not configured".to_owned());
            return finish_check(
                session.as_ref(),
                &state,
                DriveAuthAction::Reauthorize,
                gen_at_start,
                Err(err),
            )
            .await;
        }

        let result = session.reauthorize().await;
        finish_check(
            session.as_ref(),
            &state,
            DriveAuthAction::Reauthorize,
            gen_at_start,
            result,
        )
        .await
    }

    pub async fn clear_cache(&self, drive_id: &str) -> AppResult<DriveAuthStatus> {
        let state = self.entry_state(drive_id);
        let _guard = state.op_lock.lock().await;
        let session = self.gateway.snapshot_session(drive_id)?;
        session.clear_auth_cache().await?;
        write_last_check(&state, None);
        let inspection = session.inspect().await;
        Ok(build_status(&state, inspection))
    }

    pub async fn start_qr_auth(
        &self,
        drive_id: &str,
        openapi_only: bool,
    ) -> AppResult<DriveQrSessionStart> {
        let state = self.entry_state(drive_id);
        let _guard = state.op_lock.lock().await;
        let session = self.gateway.snapshot_session(drive_id)?;
        session.start_qr_auth(openapi_only).await
    }

    pub async fn poll_qr_auth(
        &self,
        drive_id: &str,
        session_id: &str,
    ) -> AppResult<DriveQrPollResult> {
        let state = self.entry_state(drive_id);
        let session = self.gateway.snapshot_session(drive_id)?;
        let outcome = session.poll_qr_auth(session_id).await?;
        let drive_auth = match &outcome {
            DriveQrPollOutcome::Confirmed { .. } => {
                state.config_generation.fetch_add(1, Ordering::SeqCst);
                write_last_check(&state, None);
                Some(build_status(&state, session.inspect().await))
            }
            DriveQrPollOutcome::FallbackPkce { .. } => {
                Some(build_status(&state, session.inspect().await))
            }
            DriveQrPollOutcome::Waiting
            | DriveQrPollOutcome::Scanned
            | DriveQrPollOutcome::Expired
            | DriveQrPollOutcome::Canceled => None,
        };
        Ok(DriveQrPollResult {
            outcome,
            drive_auth,
        })
    }

    pub fn invalidate_drive_status_feedback(&self, drive_id: &str) {
        let state = self.entry_state(drive_id);
        state.config_generation.fetch_add(1, Ordering::SeqCst);
        write_last_check(&state, None);
    }

    pub fn remove_drive_state(&self, drive_id: &str) {
        let mut guard = self
            .states
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.remove(drive_id);
    }

    fn entry_state(&self, drive_id: &str) -> Arc<DriveAuthEntryState> {
        if let Some(existing) = self
            .states
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(drive_id)
            .cloned()
        {
            return existing;
        }
        let mut guard = self
            .states
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(
            guard
                .entry(drive_id.to_owned())
                .or_insert_with(|| Arc::new(DriveAuthEntryState::default())),
        )
    }
}

async fn finish_check(
    session: &dyn DriveAuthSession,
    state: &DriveAuthEntryState,
    action: DriveAuthAction,
    gen_at_start: u64,
    result: AppResult<DriveAuthVerifyOutput>,
) -> Result<DriveAuthOutcome, Box<DriveAuthFailure>> {
    let now = Utc::now();
    let check = match &result {
        Ok(verify) => DriveAuthLastCheck {
            action,
            ok: true,
            checked_at: now,
            error: None,
            root_entry_count: Some(verify.root_entry_count),
        },
        Err(error) => DriveAuthLastCheck {
            action,
            ok: false,
            checked_at: now,
            error: Some(error.to_string()),
            root_entry_count: None,
        },
    };
    if state.config_generation.load(Ordering::SeqCst) == gen_at_start {
        write_last_check(state, Some(check));
    }
    let status = build_status(state, session.inspect().await);
    match result {
        Ok(verify) => Ok(DriveAuthOutcome { status, verify }),
        Err(error) => Err(Box::new(DriveAuthFailure {
            error,
            status: Some(status),
        })),
    }
}

fn build_status(state: &DriveAuthEntryState, inspection: DriveAuthInspection) -> DriveAuthStatus {
    let last_check = state
        .last_check
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();

    match inspection.token {
        Some(token) => {
            let status = if token.is_expired {
                DriveAuthorizationState::Expired
            } else {
                DriveAuthorizationState::Authorized
            };
            DriveAuthStatus {
                credentials_configured: inspection.credentials_configured,
                status,
                expires_at: Some(token.expires_at),
                has_refresh_token: inspection.has_refresh_token,
                has_cookie: inspection.has_cookie,
                last_check,
            }
        }
        None => {
            let status = if inspection.credentials_configured {
                DriveAuthorizationState::Unauthorized
            } else {
                DriveAuthorizationState::Unconfigured
            };
            DriveAuthStatus {
                credentials_configured: inspection.credentials_configured,
                status,
                expires_at: None,
                has_refresh_token: inspection.has_refresh_token,
                has_cookie: inspection.has_cookie,
                last_check,
            }
        }
    }
}

fn write_last_check(state: &DriveAuthEntryState, value: Option<DriveAuthLastCheck>) {
    let mut guard = state
        .last_check
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = value;
}

#[cfg(test)]
#[path = "drive_auth_tests.rs"]
mod tests;
