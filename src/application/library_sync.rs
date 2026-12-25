use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use tracing::{error, info};

use crate::application::sync_strm::{SyncReport, SyncStrmService, SyncTarget};
use bigbrother_domain::error::AppError;

#[derive(Debug, Clone)]
pub(crate) enum LibrarySyncState {
    Idle,
    Running {
        started_at: DateTime<Utc>,
        target_drive_id: Option<String>,
    },
    Succeeded {
        started_at: DateTime<Utc>,
        finished_at: DateTime<Utc>,
        target_drive_id: Option<String>,
        report: SyncReport,
    },
    Failed {
        started_at: DateTime<Utc>,
        finished_at: DateTime<Utc>,
        target_drive_id: Option<String>,
        error: AppError,
    },
}

#[derive(Debug, Clone)]
pub(crate) enum StartSync {
    Started(LibrarySyncState),
    AlreadyRunning(LibrarySyncState),
}

#[derive(Clone)]
pub(crate) struct LibrarySyncController {
    service_factory: Arc<dyn Fn() -> SyncStrmService + Send + Sync>,
    state: Arc<Mutex<LibrarySyncState>>,
}

impl LibrarySyncController {
    #[cfg(test)]
    pub(crate) fn new(service: SyncStrmService) -> Self {
        Self::from_factory(move || service.clone())
    }

    pub(crate) fn from_factory<F>(factory: F) -> Self
    where
        F: Fn() -> SyncStrmService + Send + Sync + 'static,
    {
        Self {
            service_factory: Arc::new(factory),
            state: Arc::new(Mutex::new(LibrarySyncState::Idle)),
        }
    }

    pub(crate) fn snapshot(&self) -> LibrarySyncState {
        self.state
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone()
    }

    pub(crate) fn try_start(&self, target: SyncTarget) -> StartSync {
        let started_at = Utc::now();
        let target_drive_id = match &target {
            SyncTarget::AllEnabled => None,
            SyncTarget::Drive(drive_id) => Some(drive_id.clone()),
        };
        let running = LibrarySyncState::Running {
            started_at,
            target_drive_id: target_drive_id.clone(),
        };
        {
            let mut state = self.state.lock().unwrap_or_else(|err| err.into_inner());
            if matches!(*state, LibrarySyncState::Running { .. }) {
                return StartSync::AlreadyRunning(state.clone());
            }
            *state = running.clone();
        }

        let service = (self.service_factory)();
        let state = self.state.clone();
        tokio::spawn(async move {
            info!(
                target_drive_id = target_drive_id.as_deref().unwrap_or("all"),
                "Starting library strm sync"
            );
            let result = service.execute_target(target).await;
            let finished_at = Utc::now();
            let mut guard = state.lock().unwrap_or_else(|err| err.into_inner());
            *guard = match result {
                Ok(report) => {
                    info!(
                        created = report.created,
                        modified = report.modified,
                        deleted = report.deleted,
                        unchanged = report.unchanged,
                        skipped_unmatched = report.skipped_unmatched,
                        conflict_count = report.conflict_count,
                        drives = report.drives.len(),
                        "Library strm sync completed"
                    );
                    LibrarySyncState::Succeeded {
                        started_at,
                        finished_at,
                        target_drive_id,
                        report,
                    }
                }
                Err(error) => {
                    error!(error = %error, "Library strm sync failed");
                    LibrarySyncState::Failed {
                        started_at,
                        finished_at,
                        target_drive_id,
                        error,
                    }
                }
            };
        });
        StartSync::Started(running)
    }
}

#[cfg(test)]
#[path = "library_sync_tests.rs"]
mod tests;
