use axum::{
    body::Bytes,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    application::sync_strm::{
        DriveSyncOutcome, MediaConflictCandidate, MediaSyncConflict, SyncReport, SyncTarget,
    },
    interface::library_sync::{LibrarySyncState, StartSync},
};

use super::console::{ConsoleContext, json_response};

#[derive(Debug, Default, Deserialize)]
pub(super) struct StartLibrarySyncRequest {
    #[serde(default)]
    drive_id: Option<String>,
}

#[derive(Debug, Serialize)]
struct DriveSyncOutcomeJson {
    drive_id: String,
    drive_name: String,
    priority: i32,
    status: &'static str,
    scanned_files: u64,
    upserted_files: u64,
    pruned_files: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Debug, Serialize)]
struct MediaConflictCandidateJson {
    drive_id: String,
    drive_name: String,
    drive_priority: i32,
    remote_path: String,
    size: u64,
}

#[derive(Debug, Serialize)]
struct MediaSyncConflictJson {
    media_type: &'static str,
    tmdb_id: u32,
    season_number: Option<u32>,
    episode_number: Option<u32>,
    file_role: &'static str,
    winner_drive_id: String,
    winner_logical_rel_path: String,
    winner_size: u64,
    candidates: Vec<MediaConflictCandidateJson>,
}

#[derive(Debug, Serialize)]
struct LibrarySyncResponse {
    status: &'static str,
    started_at: Option<DateTime<Utc>>,
    finished_at: Option<DateTime<Utc>>,
    target_drive_id: Option<String>,
    created: u32,
    modified: u32,
    deleted: u32,
    unchanged: u32,
    skipped_unmatched: u32,
    conflict_count: u32,
    conflicts: Vec<MediaSyncConflictJson>,
    drives: Vec<DriveSyncOutcomeJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

pub(super) async fn get_library_sync(State(ctx): State<ConsoleContext>) -> Response {
    let Some(sync) = ctx.library_sync.as_ref() else {
        return unavailable();
    };
    json_response(StatusCode::OK, &to_response(sync.snapshot()))
}

pub(super) async fn start_library_sync(
    State(ctx): State<ConsoleContext>,
    Query(query): Query<StartLibrarySyncRequest>,
    body: Bytes,
) -> Response {
    let Some(sync) = ctx.library_sync.as_ref() else {
        return unavailable();
    };

    let body_drive_id = if body.is_empty() {
        None
    } else {
        match serde_json::from_slice::<StartLibrarySyncRequest>(&body) {
            Ok(parsed) => parsed.drive_id,
            Err(err) => {
                return (
                    StatusCode::BAD_REQUEST,
                    format!("invalid sync request json: {err}"),
                )
                    .into_response();
            }
        }
    };

    let target = body_drive_id
        .or(query.drive_id)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .map(SyncTarget::Drive)
        .unwrap_or(SyncTarget::AllEnabled);

    match sync.try_start(target) {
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
            target_drive_id: None,
            created: 0,
            modified: 0,
            deleted: 0,
            unchanged: 0,
            skipped_unmatched: 0,
            conflict_count: 0,
            conflicts: Vec::new(),
            drives: Vec::new(),
            error: None,
        },
        LibrarySyncState::Running {
            started_at,
            target_drive_id,
        } => LibrarySyncResponse {
            status: "running",
            started_at: Some(started_at),
            finished_at: None,
            target_drive_id,
            created: 0,
            modified: 0,
            deleted: 0,
            unchanged: 0,
            skipped_unmatched: 0,
            conflict_count: 0,
            conflicts: Vec::new(),
            drives: Vec::new(),
            error: None,
        },
        LibrarySyncState::Succeeded {
            started_at,
            finished_at,
            target_drive_id,
            report,
        } => with_report(
            "succeeded",
            started_at,
            finished_at,
            target_drive_id,
            report,
            None,
        ),
        LibrarySyncState::Failed {
            started_at,
            finished_at,
            target_drive_id,
            error,
        } => with_report(
            "failed",
            started_at,
            finished_at,
            target_drive_id,
            SyncReport::default(),
            Some(error.to_string()),
        ),
    }
}

fn with_report(
    status: &'static str,
    started_at: DateTime<Utc>,
    finished_at: DateTime<Utc>,
    target_drive_id: Option<String>,
    report: SyncReport,
    error: Option<String>,
) -> LibrarySyncResponse {
    LibrarySyncResponse {
        status,
        started_at: Some(started_at),
        finished_at: Some(finished_at),
        target_drive_id,
        created: report.created,
        modified: report.modified,
        deleted: report.deleted,
        unchanged: report.unchanged,
        skipped_unmatched: report.skipped_unmatched,
        conflict_count: report.conflict_count,
        conflicts: report.conflicts.into_iter().map(conflict_to_json).collect(),
        drives: report.drives.into_iter().map(drive_to_json).collect(),
        error,
    }
}

fn drive_to_json(outcome: DriveSyncOutcome) -> DriveSyncOutcomeJson {
    DriveSyncOutcomeJson {
        drive_id: outcome.drive_id,
        drive_name: outcome.drive_name,
        priority: outcome.priority,
        status: outcome.status.as_str(),
        scanned_files: outcome.scanned_files,
        upserted_files: outcome.upserted_files,
        pruned_files: outcome.pruned_files,
        error: outcome.error,
    }
}

fn conflict_to_json(conflict: MediaSyncConflict) -> MediaSyncConflictJson {
    MediaSyncConflictJson {
        media_type: conflict.media_type.as_str(),
        tmdb_id: conflict.tmdb_id,
        season_number: conflict.season_number,
        episode_number: conflict.episode_number,
        file_role: conflict.file_role.as_str(),
        winner_drive_id: conflict.winner_drive_id,
        winner_logical_rel_path: conflict.winner_logical_rel_path,
        winner_size: conflict.winner_size,
        candidates: conflict
            .candidates
            .into_iter()
            .map(candidate_to_json)
            .collect(),
    }
}

fn candidate_to_json(candidate: MediaConflictCandidate) -> MediaConflictCandidateJson {
    MediaConflictCandidateJson {
        drive_id: candidate.drive_id,
        drive_name: candidate.drive_name,
        drive_priority: candidate.drive_priority,
        remote_path: candidate.remote_path,
        size: candidate.size,
    }
}

#[cfg(test)]
#[path = "library_tests.rs"]
mod tests;
