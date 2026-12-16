use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use chrono::{Duration, Utc};

use super::*;
use crate::application::ports::{DriveAuthGateway, DriveAuthSessionHandle, DriveAuthTokenSnapshot};

#[derive(Default)]
struct FakeSession {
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

impl FakeSession {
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
impl DriveAuthSession for FakeSession {
    async fn inspect(&self) -> DriveAuthInspection {
        let guard = self.inspection.lock().unwrap();
        DriveAuthInspection {
            credentials_configured: guard.credentials_configured,
            has_refresh_token: guard.has_refresh_token,
            has_cookie: false,
            token: guard.token.clone(),
        }
    }

    async fn verify_connection(&self) -> AppResult<DriveAuthVerifyOutput> {
        self.verify_calls.fetch_add(1, Ordering::SeqCst);
        let result = self
            .next_verify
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

#[derive(Default)]
struct FakeGatewayRegistry {
    sessions: Mutex<HashMap<String, Arc<FakeSession>>>,
    unsupported: Mutex<HashMap<String, String>>,
}

impl FakeGatewayRegistry {
    fn with_session(drive_id: &str, session: Arc<FakeSession>) -> Arc<Self> {
        let mut sessions = HashMap::new();
        sessions.insert(drive_id.to_owned(), session);
        Arc::new(Self {
            sessions: Mutex::new(sessions),
            unsupported: Mutex::new(HashMap::new()),
        })
    }
}

impl DriveAuthGateway for FakeGatewayRegistry {
    fn snapshot_session(&self, drive_id: &str) -> AppResult<DriveAuthSessionHandle> {
        if let Some(provider) = self.unsupported.lock().unwrap().get(drive_id).cloned() {
            return Err(AppError::InvalidParameter(format!(
                "drive `{drive_id}` (provider: {provider}) does not support auth actions"
            )));
        }
        self.sessions
            .lock()
            .unwrap()
            .get(drive_id)
            .cloned()
            .map(|session| session as DriveAuthSessionHandle)
            .ok_or_else(|| AppError::NotFound(format!("drive `{drive_id}` not found")))
    }
}

#[tokio::test]
async fn status_covers_all_four_states_and_refresh_only_flag() {
    let sess = FakeSession::new(false, false, None);
    let svc = DriveAuthorizationService::new(FakeGatewayRegistry::with_session("d1", sess.clone()));

    let s = svc.status("d1").await.unwrap();
    assert_eq!(s.status, DriveAuthorizationState::Unconfigured);
    assert!(!s.credentials_configured);
    assert!(!s.has_refresh_token);
    assert!(s.expires_at.is_none());

    sess.set_state(true, true, None);
    let s = svc.status("d1").await.unwrap();
    assert_eq!(s.status, DriveAuthorizationState::Unauthorized);
    assert!(s.credentials_configured);
    assert!(s.has_refresh_token);

    let future_exp = Utc::now() + Duration::hours(2);
    sess.set_state(
        true,
        true,
        Some(DriveAuthTokenSnapshot {
            expires_at: future_exp,
            is_expired: false,
        }),
    );
    let s = svc.status("d1").await.unwrap();
    assert_eq!(s.status, DriveAuthorizationState::Authorized);
    assert_eq!(s.expires_at, Some(future_exp));
    assert!(s.has_refresh_token);

    let past_exp = Utc::now() - Duration::minutes(5);
    sess.set_state(
        true,
        false,
        Some(DriveAuthTokenSnapshot {
            expires_at: past_exp,
            is_expired: true,
        }),
    );
    let s = svc.status("d1").await.unwrap();
    assert_eq!(s.status, DriveAuthorizationState::Expired);
    assert_eq!(s.expires_at, Some(past_exp));
    assert!(!s.has_refresh_token);
}

#[tokio::test]
async fn force_reauthorize_requires_credentials_without_clearing_existing_token() {
    let sess = FakeSession::new(
        false,
        false,
        Some(DriveAuthTokenSnapshot {
            expires_at: Utc::now() + Duration::hours(1),
            is_expired: false,
        }),
    );
    let svc = DriveAuthorizationService::new(FakeGatewayRegistry::with_session("d1", sess.clone()));

    let failure = svc.force_reauthorize("d1").await.unwrap_err();
    assert!(matches!(failure.error, AppError::InvalidParameter(_)));
    assert_eq!(sess.clear_calls.load(Ordering::SeqCst), 0);
    assert_eq!(sess.verify_calls.load(Ordering::SeqCst), 0);
    let last = failure.status.unwrap().last_check.unwrap();
    assert_eq!(last.action, DriveAuthAction::Reauthorize);
    assert!(!last.ok);
    assert!(last.error.is_some());
}

#[tokio::test]
async fn test_force_clear_and_invalidate_are_isolated_per_drive_id() {
    let s1 = FakeSession::new(true, false, None);
    let s2 = FakeSession::new(true, false, None);
    let registry = FakeGatewayRegistry::with_session("d1", s1.clone());
    registry
        .sessions
        .lock()
        .unwrap()
        .insert("d2".to_owned(), s2.clone());
    registry
        .unsupported
        .lock()
        .unwrap()
        .insert("quark-1".to_owned(), "quark".to_owned());

    let svc = DriveAuthorizationService::new(registry);

    let out1 = svc.test_connection("d1").await.unwrap();
    assert_eq!(out1.status.status, DriveAuthorizationState::Authorized);
    assert_eq!(s1.verify_calls.load(Ordering::SeqCst), 1);
    assert_eq!(s2.verify_calls.load(Ordering::SeqCst), 0);
    assert!(svc.status("d2").await.unwrap().last_check.is_none());

    let out2 = svc.test_connection("d2").await.unwrap();
    assert_eq!(out2.status.status, DriveAuthorizationState::Authorized);

    // Invalidating d1 does not clear d2's last_check
    svc.invalidate_drive_status_feedback("d1");
    assert!(svc.status("d1").await.unwrap().last_check.is_none());
    assert!(svc.status("d2").await.unwrap().last_check.is_some());

    // Force reauthorize and clear_cache on d1
    let out = svc.force_reauthorize("d1").await.unwrap();
    assert_eq!(s1.clear_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        out.status.last_check.unwrap().action,
        DriveAuthAction::Reauthorize
    );

    let cleared = svc.clear_cache("d1").await.unwrap();
    assert_eq!(s1.clear_calls.load(Ordering::SeqCst), 2);
    assert_eq!(cleared.status, DriveAuthorizationState::Unauthorized);
    assert!(cleared.last_check.is_none());

    // Unknown and unsupported drives fail cleanly
    assert!(matches!(
        svc.status("missing").await.unwrap_err(),
        AppError::NotFound(_)
    ));
    let unsupported_err = svc.test_connection("quark-1").await.unwrap_err();
    assert!(matches!(
        unsupported_err.error,
        AppError::InvalidParameter(_)
    ));
    assert!(unsupported_err.status.is_none());
}

#[tokio::test]
async fn test_connection_records_failure_details() {
    let sess = FakeSession::new(true, false, None);
    sess.set_verify_result(Err(AppError::Unauthorized("bad token".to_owned())));
    let svc = DriveAuthorizationService::new(FakeGatewayRegistry::with_session("d1", sess));

    let failure = svc.test_connection("d1").await.unwrap_err();
    assert!(matches!(failure.error, AppError::Unauthorized(_)));
    let check = failure.status.unwrap().last_check.unwrap();
    assert!(!check.ok);
    assert_eq!(check.action, DriveAuthAction::Test);
    assert_eq!(check.error.as_deref(), Some("unauthorized: bad token"));
    assert!(check.root_entry_count.is_none());
}
