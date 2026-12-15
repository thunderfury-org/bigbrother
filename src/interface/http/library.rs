use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::{
    application::sync_strm::SyncReport,
    interface::library_sync::{LibrarySyncState, StartSync},
};

use super::console::{ConsoleContext, json_response};

#[derive(Debug, Serialize)]
struct LibrarySyncResponse {
    status: &'static str,
    started_at: Option<DateTime<Utc>>,
    finished_at: Option<DateTime<Utc>>,
    created: u32,
    modified: u32,
    deleted: u32,
    unchanged: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

pub(super) async fn get_library_sync(State(ctx): State<ConsoleContext>) -> Response {
    let Some(sync) = ctx.library_sync.as_ref() else {
        return unavailable();
    };
    json_response(StatusCode::OK, &to_response(sync.snapshot()))
}

pub(super) async fn start_library_sync(State(ctx): State<ConsoleContext>) -> Response {
    let Some(sync) = ctx.library_sync.as_ref() else {
        return unavailable();
    };
    match sync.try_start() {
        StartSync::Started(state) => json_response(StatusCode::ACCEPTED, &to_response(state)),
        StartSync::AlreadyRunning(state) => {
            json_response(StatusCode::CONFLICT, &to_response(state))
        }
    }
}

fn unavailable() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        "library sync service not available",
    )
        .into_response()
}

fn to_response(state: LibrarySyncState) -> LibrarySyncResponse {
    match state {
        LibrarySyncState::Idle => LibrarySyncResponse {
            status: "idle",
            started_at: None,
            finished_at: None,
            created: 0,
            modified: 0,
            deleted: 0,
            unchanged: 0,
            error: None,
        },
        LibrarySyncState::Running { started_at } => LibrarySyncResponse {
            status: "running",
            started_at: Some(started_at),
            finished_at: None,
            created: 0,
            modified: 0,
            deleted: 0,
            unchanged: 0,
            error: None,
        },
        LibrarySyncState::Succeeded {
            started_at,
            finished_at,
            report,
        } => with_report("succeeded", started_at, finished_at, report, None),
        LibrarySyncState::Failed {
            started_at,
            finished_at,
            error,
        } => with_report(
            "failed",
            started_at,
            finished_at,
            SyncReport::default(),
            Some(error.to_string()),
        ),
    }
}

fn with_report(
    status: &'static str,
    started_at: DateTime<Utc>,
    finished_at: DateTime<Utc>,
    report: SyncReport,
    error: Option<String>,
) -> LibrarySyncResponse {
    LibrarySyncResponse {
        status,
        started_at: Some(started_at),
        finished_at: Some(finished_at),
        created: report.created,
        modified: report.modified,
        deleted: report.deleted,
        unchanged: report.unchanged,
        error,
    }
}

#[cfg(test)]
#[path = "library_tests.rs"]
mod tests;
