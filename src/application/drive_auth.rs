use std::sync::{
    Arc, RwLock,
    atomic::{AtomicU64, Ordering},
};

use chrono::{DateTime, Utc};
use tokio::sync::Mutex;

use crate::{
    application::ports::{
        DriveAuthAction, DriveAuthGatewayHandle, DriveAuthInspection, DriveAuthSession,
        DriveAuthVerifyOutput, DriveAuthorizationState,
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
    pub status: DriveAuthStatus,
}

#[derive(Clone)]
pub struct DriveAuthorizationService {
    gateway: DriveAuthGatewayHandle,
    op_lock: Arc<Mutex<()>>,
    last_check: Arc<RwLock<Option<DriveAuthLastCheck>>>,
    config_generation: Arc<AtomicU64>,
}

impl DriveAuthorizationService {
    pub fn new(gateway: DriveAuthGatewayHandle) -> Self {
        Self {
            gateway,
            op_lock: Arc::new(Mutex::new(())),
            last_check: Arc::new(RwLock::new(None)),
            config_generation: Arc::new(AtomicU64::new(0)),
        }
    }

    pub async fn status(&self) -> DriveAuthStatus {
        let session = self.gateway.snapshot_session();
        let inspection = session.inspect().await;
        self.build_status(inspection)
    }

    pub async fn test_connection(&self) -> Result<DriveAuthOutcome, Box<DriveAuthFailure>> {
        let _guard = self.op_lock.lock().await;
        let gen_at_start = self.config_generation.load(Ordering::SeqCst);
        let session = self.gateway.snapshot_session();
        let result = session.verify_connection().await;
        self.finish_check(
            session.as_ref(),
            DriveAuthAction::Test,
            gen_at_start,
            result,
        )
        .await
    }

    pub async fn force_reauthorize(&self) -> Result<DriveAuthOutcome, Box<DriveAuthFailure>> {
        let _guard = self.op_lock.lock().await;
        let gen_at_start = self.config_generation.load(Ordering::SeqCst);
        let session = self.gateway.snapshot_session();

        let inspection = session.inspect().await;
        if !inspection.credentials_configured {
            let err = AppError::InvalidParameter("drive credentials are not configured".to_owned());
            return self
                .finish_check(
                    session.as_ref(),
                    DriveAuthAction::Reauthorize,
                    gen_at_start,
                    Err(err),
                )
                .await;
        }

        if let Err(err) = session.clear_auth_cache().await {
            return self
                .finish_check(
                    session.as_ref(),
                    DriveAuthAction::Reauthorize,
                    gen_at_start,
                    Err(err),
                )
                .await;
        }

        let result = session.verify_connection().await;
        self.finish_check(
            session.as_ref(),
            DriveAuthAction::Reauthorize,
            gen_at_start,
            result,
        )
        .await
    }

    pub async fn clear_cache(&self) -> AppResult<DriveAuthStatus> {
        let _guard = self.op_lock.lock().await;
        let session = self.gateway.snapshot_session();
        session.clear_auth_cache().await?;
        self.write_last_check(None);
        let inspection = session.inspect().await;
        Ok(self.build_status(inspection))
    }

    pub fn invalidate_status_feedback(&self) {
        self.config_generation.fetch_add(1, Ordering::SeqCst);
        self.write_last_check(None);
    }

    async fn finish_check(
        &self,
        session: &dyn DriveAuthSession,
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
        if self.config_generation.load(Ordering::SeqCst) == gen_at_start {
            self.write_last_check(Some(check));
        }
        let status = self.build_status(session.inspect().await);
        match result {
            Ok(verify) => Ok(DriveAuthOutcome { status, verify }),
            Err(error) => Err(Box::new(DriveAuthFailure { error, status })),
        }
    }

    fn build_status(&self, inspection: DriveAuthInspection) -> DriveAuthStatus {
        let last_check = self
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
                    last_check,
                }
            }
        }
    }

    fn write_last_check(&self, value: Option<DriveAuthLastCheck>) {
        let mut guard = self
            .last_check
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = value;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    use chrono::Duration;

    use super::*;
    use crate::application::ports::{
        DriveAuthGateway, DriveAuthSessionHandle, DriveAuthTokenSnapshot,
    };

    #[derive(Default)]
    struct FakeGateway {
        inspection: Mutex<DriveAuthInspectionState>,
        verify_calls: AtomicUsize,
        clear_calls: AtomicUsize,
        next_verify: Mutex<Option<AppResult<DriveAuthVerifyOutput>>>,
        promote_on_verify: Mutex<bool>,
    }

    #[derive(Default, Clone)]
    struct DriveAuthInspectionState {
        credentials_configured: bool,
        has_refresh_token: bool,
        token: Option<DriveAuthTokenSnapshot>,
    }

    impl FakeGateway {
        fn new(
            credentials_configured: bool,
            has_refresh_token: bool,
            token: Option<DriveAuthTokenSnapshot>,
        ) -> Arc<Self> {
            Arc::new(Self {
                inspection: Mutex::new(DriveAuthInspectionState {
                    credentials_configured,
                    has_refresh_token,
                    token,
                }),
                verify_calls: AtomicUsize::new(0),
                clear_calls: AtomicUsize::new(0),
                next_verify: Mutex::new(None),
                promote_on_verify: Mutex::new(true),
            })
        }

        fn set_verify_result(&self, result: AppResult<DriveAuthVerifyOutput>) {
            *self.next_verify.lock().unwrap() = Some(result);
        }

        fn set_state(
            &self,
            credentials_configured: bool,
            has_refresh_token: bool,
            token: Option<DriveAuthTokenSnapshot>,
        ) {
            *self.inspection.lock().unwrap() = DriveAuthInspectionState {
                credentials_configured,
                has_refresh_token,
                token,
            };
        }
    }

    #[async_trait::async_trait]
    impl DriveAuthSession for FakeGateway {
        async fn inspect(&self) -> DriveAuthInspection {
            let guard = self.inspection.lock().unwrap();
            DriveAuthInspection {
                credentials_configured: guard.credentials_configured,
                has_refresh_token: guard.has_refresh_token,
                token: guard.token.clone(),
            }
        }

        async fn verify_connection(&self) -> AppResult<DriveAuthVerifyOutput> {
            self.verify_calls.fetch_add(1, Ordering::SeqCst);
            let result =
                self.next_verify
                    .lock()
                    .unwrap()
                    .take()
                    .unwrap_or(Ok(DriveAuthVerifyOutput {
                        root_entry_count: 3,
                        masked_access_token: Some("tok_mask".to_owned()),
                    }));
            if result.is_ok() && *self.promote_on_verify.lock().unwrap() {
                let mut insp = self.inspection.lock().unwrap();
                insp.has_refresh_token = true;
                insp.token = Some(DriveAuthTokenSnapshot {
                    expires_at: Utc::now() + Duration::days(7),
                    is_expired: false,
                });
            }
            result
        }

        async fn clear_auth_cache(&self) -> AppResult<()> {
            self.clear_calls.fetch_add(1, Ordering::SeqCst);
            let mut insp = self.inspection.lock().unwrap();
            insp.has_refresh_token = false;
            insp.token = None;
            Ok(())
        }
    }

    impl DriveAuthGateway for Arc<FakeGateway> {
        fn snapshot_session(&self) -> DriveAuthSessionHandle {
            Arc::clone(self) as DriveAuthSessionHandle
        }
    }

    #[tokio::test]
    async fn status_covers_all_four_states_and_refresh_only_flag() {
        let gw = FakeGateway::new(false, false, None);
        let svc = DriveAuthorizationService::new(Arc::new(Arc::clone(&gw)));

        let s = svc.status().await;
        assert_eq!(s.status, DriveAuthorizationState::Unconfigured);
        assert!(!s.credentials_configured);
        assert!(!s.has_refresh_token);
        assert!(s.expires_at.is_none());

        gw.set_state(true, true, None);
        let s = svc.status().await;
        assert_eq!(s.status, DriveAuthorizationState::Unauthorized);
        assert!(s.credentials_configured);
        assert!(s.has_refresh_token);

        let future_exp = Utc::now() + Duration::hours(2);
        gw.set_state(
            true,
            true,
            Some(DriveAuthTokenSnapshot {
                expires_at: future_exp,
                is_expired: false,
            }),
        );
        let s = svc.status().await;
        assert_eq!(s.status, DriveAuthorizationState::Authorized);
        assert_eq!(s.expires_at, Some(future_exp));
        assert!(s.has_refresh_token);

        let past_exp = Utc::now() - Duration::minutes(5);
        gw.set_state(
            true,
            false,
            Some(DriveAuthTokenSnapshot {
                expires_at: past_exp,
                is_expired: true,
            }),
        );
        let s = svc.status().await;
        assert_eq!(s.status, DriveAuthorizationState::Expired);
        assert_eq!(s.expires_at, Some(past_exp));
        assert!(!s.has_refresh_token);
    }

    #[tokio::test]
    async fn force_reauthorize_requires_credentials_without_clearing_existing_token() {
        let gw = FakeGateway::new(
            false,
            false,
            Some(DriveAuthTokenSnapshot {
                expires_at: Utc::now() + Duration::hours(1),
                is_expired: false,
            }),
        );
        let svc = DriveAuthorizationService::new(Arc::new(Arc::clone(&gw)));

        let failure = svc.force_reauthorize().await.unwrap_err();
        assert!(matches!(failure.error, AppError::InvalidParameter(_)));
        assert_eq!(gw.clear_calls.load(Ordering::SeqCst), 0);
        assert_eq!(gw.verify_calls.load(Ordering::SeqCst), 0);
        let last = failure.status.last_check.unwrap();
        assert_eq!(last.action, DriveAuthAction::Reauthorize);
        assert!(!last.ok);
        assert!(last.error.is_some());
    }

    #[tokio::test]
    async fn test_force_clear_and_invalidate_lifecycle() {
        let gw = FakeGateway::new(true, false, None);
        let svc = DriveAuthorizationService::new(Arc::new(Arc::clone(&gw)));

        let out = svc.test_connection().await.unwrap();
        assert_eq!(out.status.status, DriveAuthorizationState::Authorized);
        assert_eq!(gw.verify_calls.load(Ordering::SeqCst), 1);
        assert_eq!(gw.clear_calls.load(Ordering::SeqCst), 0);
        let check = out.status.last_check.unwrap();
        assert_eq!(check.action, DriveAuthAction::Test);
        assert!(check.ok);
        assert_eq!(check.root_entry_count, Some(3));

        let out = svc.force_reauthorize().await.unwrap();
        assert_eq!(gw.clear_calls.load(Ordering::SeqCst), 1);
        assert_eq!(gw.verify_calls.load(Ordering::SeqCst), 2);
        let check = out.status.last_check.unwrap();
        assert_eq!(check.action, DriveAuthAction::Reauthorize);
        assert!(check.ok);

        let cleared = svc.clear_cache().await.unwrap();
        assert_eq!(gw.clear_calls.load(Ordering::SeqCst), 2);
        assert!(cleared.credentials_configured);
        assert_eq!(cleared.status, DriveAuthorizationState::Unauthorized);
        assert!(cleared.last_check.is_none());

        let _ = svc.test_connection().await.unwrap();
        assert!(svc.status().await.last_check.is_some());
        svc.invalidate_status_feedback();
        assert!(svc.status().await.last_check.is_none());
    }

    #[tokio::test]
    async fn test_connection_records_failure_details() {
        let gw = FakeGateway::new(true, false, None);
        gw.set_verify_result(Err(AppError::Unauthorized("bad token".to_owned())));
        let svc = DriveAuthorizationService::new(Arc::new(Arc::clone(&gw)));

        let failure = svc.test_connection().await.unwrap_err();
        assert!(matches!(failure.error, AppError::Unauthorized(_)));
        let check = failure.status.last_check.unwrap();
        assert!(!check.ok);
        assert_eq!(check.action, DriveAuthAction::Test);
        assert_eq!(check.error.as_deref(), Some("unauthorized: bad token"));
        assert!(check.root_entry_count.is_none());
    }
}
