use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use axum::{
    Router,
    body::Bytes,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    application::{
        ports::{DriveSyncStateRecord, PersistedDriveSyncStatus},
        sync_strm::{MediaConflictCandidate, MediaSyncConflict, SyncReport, SyncTarget},
    },
    domain::drive::DriveProviderKind,
    error::AppError,
    interface::library_sync::{
        LibrarySyncController, LibrarySyncState as ControllerSyncState, StartSync,
    },
};

use super::console::{LibraryWorkbenchDeps, app_error_to_response, json_response};

#[derive(Clone, Default)]
pub(crate) struct LibrarySyncState {
    pub(crate) library_sync: Option<Arc<LibrarySyncController>>,
    pub(crate) workbench: LibraryWorkbenchDeps,
}

pub(crate) fn router(state: LibrarySyncState) -> Router {
    Router::new()
        .route(
            "/api/library/sync",
            get(get_library_sync).post(start_library_sync),
        )
        .with_state(state)
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct StartLibrarySyncRequest {
    #[serde(default)]
    drive_id: Option<String>,
}

#[derive(Debug, Serialize)]
struct DriveSyncOutcomeJson {
    drive_id: String,
    drive_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<DriveProviderKind>,
    priority: i32,
    status: &'static str,
    started_at: Option<DateTime<Utc>>,
    finished_at: Option<DateTime<Utc>>,
    scanned_files: u64,
    scanned_dirs: u64,
    upserted_files: u64,
    pruned_files: u64,
    strm_created: u32,
    strm_modified: u32,
    strm_deleted: u32,
    strm_unchanged: u32,
    skipped_unmatched: u32,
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
    shadowed_count: u64,
    orphan_count: u64,
    conflicts: Vec<MediaSyncConflictJson>,
    drives: Vec<DriveSyncOutcomeJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

pub(super) async fn get_library_sync(State(state): State<LibrarySyncState>) -> Response {
    let Some(sync) = state.library_sync.as_ref() else {
        return unavailable();
    };
    assemble_response(&state, StatusCode::OK, sync.snapshot()).await
}

pub(super) async fn start_library_sync(
    State(state): State<LibrarySyncState>,
    Query(query): Query<StartLibrarySyncRequest>,
    body: Bytes,
) -> Response {
    let Some(sync) = state.library_sync.as_ref() else {
        return unavailable();
    };

    let body_drive_id = if body.is_empty() {
        None
    } else {
        match serde_json::from_slice::<StartLibrarySyncRequest>(&body) {
            Ok(parsed) => parsed.drive_id,
            Err(err) => {
                return app_error_to_response(AppError::InvalidParameter(format!(
                    "invalid sync request json: {err}"
                )));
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
        StartSync::Started(sync_state) => {
            assemble_response(&state, StatusCode::ACCEPTED, sync_state).await
        }
        StartSync::AlreadyRunning(sync_state) => {
            assemble_response(&state, StatusCode::CONFLICT, sync_state).await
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

async fn assemble_response(
    state: &LibrarySyncState,
    http_status: StatusCode,
    controller_state: ControllerSyncState,
) -> Response {
    let Some((workbench, _)) = state.workbench.snapshot() else {
        return json_response(http_status, &fallback_response(controller_state));
    };
    let Some(repo) = state.workbench.media_library_repo.as_ref() else {
        return json_response(http_status, &fallback_response(controller_state));
    };
    let enabled_drives = workbench.drives().list_enabled_drives();
    let enabled_drive_ids: HashSet<String> = enabled_drives
        .iter()
        .map(|drive| drive.drive_id.clone())
        .collect();

    let persisted_rows = match repo.list_drive_sync_states().await {
        Ok(rows) => rows,
        Err(err) => return app_error_to_response(err),
    };
    let (conflict_count, shadowed_count, orphan_count, conflicts) =
        if matches!(controller_state, ControllerSyncState::Running { .. }) {
            let counts = match repo.get_persisted_anomaly_counts(&enabled_drive_ids).await {
                Ok(counts) => counts,
                Err(err) => return app_error_to_response(err),
            };
            // Keep the same unit as the idle/finished states: conflict groups,
            // not shadowed files (a slot may have several losing files).
            (
                u32::try_from(counts.conflict_group_count).unwrap_or(u32::MAX),
                counts.shadowed_file_count,
                counts.orphaned_file_count,
                Vec::new(),
            )
        } else {
            let summary = match workbench.get_sync_conflict_summary().await {
                Ok(summary) => summary,
                Err(err) => return app_error_to_response(err),
            };
            let conflicts: Vec<MediaSyncConflictJson> = summary
                .conflicts
                .into_iter()
                .map(conflict_to_json)
                .collect();
            let conflict_count = u32::try_from(conflicts.len()).unwrap_or(u32::MAX);
            (
                conflict_count,
                summary.shadowed_count,
                summary.orphan_count,
                conflicts,
            )
        };

    let persisted_map: HashMap<String, DriveSyncStateRecord> = persisted_rows
        .into_iter()
        .map(|rec| (rec.drive_id.clone(), rec))
        .collect();

    let (running_started_at, running_target) = match &controller_state {
        ControllerSyncState::Running {
            started_at,
            target_drive_id,
        } => (Some(*started_at), target_drive_id.as_deref()),
        _ => (None, None),
    };

    let mut drives = Vec::with_capacity(enabled_drives.len());
    let mut enabled_persisted: Vec<&DriveSyncStateRecord> = Vec::new();
    for drive in &enabled_drives {
        let persisted = persisted_map.get(&drive.drive_id);
        if let Some(rec) = persisted {
            enabled_persisted.push(rec);
        }

        let is_drive_running = running_started_at.is_some()
            && running_target.is_none_or(|target_id| target_id == drive.drive_id);

        if is_drive_running {
            drives.push(DriveSyncOutcomeJson {
                drive_id: drive.drive_id.clone(),
                drive_name: drive.name.clone(),
                provider: Some(drive.provider),
                priority: drive.priority,
                status: "running",
                started_at: running_started_at,
                finished_at: None,
                scanned_files: persisted.map(|r| r.scanned_files).unwrap_or(0),
                scanned_dirs: persisted.map(|r| r.scanned_dirs).unwrap_or(0),
                upserted_files: persisted.map(|r| r.upserted_files).unwrap_or(0),
                pruned_files: persisted.map(|r| r.pruned_files).unwrap_or(0),
                strm_created: persisted.map(|r| r.strm_created).unwrap_or(0),
                strm_modified: persisted.map(|r| r.strm_modified).unwrap_or(0),
                strm_deleted: persisted.map(|r| r.strm_deleted).unwrap_or(0),
                strm_unchanged: persisted.map(|r| r.strm_unchanged).unwrap_or(0),
                skipped_unmatched: persisted.map(|r| r.skipped_unmatched).unwrap_or(0),
                error: None,
            });
        } else if let Some(rec) = persisted {
            drives.push(DriveSyncOutcomeJson {
                drive_id: drive.drive_id.clone(),
                drive_name: drive.name.clone(),
                provider: Some(drive.provider),
                priority: drive.priority,
                status: rec.status.as_str(),
                started_at: Some(rec.started_at),
                finished_at: Some(rec.finished_at),
                scanned_files: rec.scanned_files,
                scanned_dirs: rec.scanned_dirs,
                upserted_files: rec.upserted_files,
                pruned_files: rec.pruned_files,
                strm_created: rec.strm_created,
                strm_modified: rec.strm_modified,
                strm_deleted: rec.strm_deleted,
                strm_unchanged: rec.strm_unchanged,
                skipped_unmatched: rec.skipped_unmatched,
                error: rec.error.clone(),
            });
        } else {
            drives.push(DriveSyncOutcomeJson {
                drive_id: drive.drive_id.clone(),
                drive_name: drive.name.clone(),
                provider: Some(drive.provider),
                priority: drive.priority,
                status: "idle",
                started_at: None,
                finished_at: None,
                scanned_files: 0,
                scanned_dirs: 0,
                upserted_files: 0,
                pruned_files: 0,
                strm_created: 0,
                strm_modified: 0,
                strm_deleted: 0,
                strm_unchanged: 0,
                skipped_unmatched: 0,
                error: None,
            });
        }
    }

    let latest_persisted = enabled_persisted
        .iter()
        .copied()
        .max_by_key(|rec| (rec.finished_at, rec.started_at));
    let latest_db_ts = latest_persisted.map(|rec| rec.finished_at);

    let resp = match controller_state {
        ControllerSyncState::Running {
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
            conflict_count,
            shadowed_count,
            orphan_count,
            conflicts,
            drives,
            error: None,
        },
        ControllerSyncState::Succeeded {
            started_at,
            finished_at,
            target_drive_id,
            report,
        } if latest_db_ts.is_none_or(|ts| ts <= finished_at) => LibrarySyncResponse {
            status: "succeeded",
            started_at: Some(started_at),
            finished_at: Some(finished_at),
            target_drive_id,
            created: report.created,
            modified: report.modified,
            deleted: report.deleted,
            unchanged: report.unchanged,
            skipped_unmatched: report.skipped_unmatched,
            conflict_count,
            shadowed_count,
            orphan_count,
            conflicts,
            drives,
            error: None,
        },
        ControllerSyncState::Failed {
            started_at,
            finished_at,
            target_drive_id,
            error,
        } if latest_db_ts.is_none_or(|ts| ts <= finished_at) => LibrarySyncResponse {
            status: "failed",
            started_at: Some(started_at),
            finished_at: Some(finished_at),
            target_drive_id,
            created: 0,
            modified: 0,
            deleted: 0,
            unchanged: 0,
            skipped_unmatched: 0,
            conflict_count,
            shadowed_count,
            orphan_count,
            conflicts,
            drives,
            error: Some(error.to_string()),
        },
        _ => {
            if let Some(latest) = latest_persisted {
                let batch_records: Vec<&DriveSyncStateRecord> = enabled_persisted
                    .iter()
                    .copied()
                    .filter(|rec| rec.started_at == latest.started_at)
                    .collect();
                let succeeded_in_batch = batch_records
                    .iter()
                    .copied()
                    .find(|rec| rec.status == PersistedDriveSyncStatus::Succeeded);
                let target_drive_id = (batch_records.len() == 1 && enabled_drives.len() > 1)
                    .then(|| latest.drive_id.clone());

                if let Some(rec) = succeeded_in_batch {
                    LibrarySyncResponse {
                        status: "succeeded",
                        started_at: Some(rec.started_at),
                        finished_at: Some(rec.finished_at),
                        target_drive_id,
                        created: rec.strm_created,
                        modified: rec.strm_modified,
                        deleted: rec.strm_deleted,
                        unchanged: rec.strm_unchanged,
                        skipped_unmatched: rec.skipped_unmatched,
                        conflict_count,
                        shadowed_count,
                        orphan_count,
                        conflicts,
                        drives,
                        error: None,
                    }
                } else {
                    LibrarySyncResponse {
                        status: latest.status.as_str(),
                        started_at: Some(latest.started_at),
                        finished_at: Some(latest.finished_at),
                        target_drive_id,
                        created: latest.strm_created,
                        modified: latest.strm_modified,
                        deleted: latest.strm_deleted,
                        unchanged: latest.strm_unchanged,
                        skipped_unmatched: latest.skipped_unmatched,
                        conflict_count,
                        shadowed_count,
                        orphan_count,
                        conflicts,
                        drives,
                        error: latest.error.clone(),
                    }
                }
            } else {
                LibrarySyncResponse {
                    status: "idle",
                    started_at: None,
                    finished_at: None,
                    target_drive_id: None,
                    created: 0,
                    modified: 0,
                    deleted: 0,
                    unchanged: 0,
                    skipped_unmatched: 0,
                    conflict_count,
                    shadowed_count,
                    orphan_count,
                    conflicts,
                    drives,
                    error: None,
                }
            }
        }
    };

    json_response(http_status, &resp)
}

fn fallback_response(state: ControllerSyncState) -> LibrarySyncResponse {
    match state {
        ControllerSyncState::Idle => LibrarySyncResponse {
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
            shadowed_count: 0,
            orphan_count: 0,
            conflicts: Vec::new(),
            drives: Vec::new(),
            error: None,
        },
        ControllerSyncState::Running {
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
            shadowed_count: 0,
            orphan_count: 0,
            conflicts: Vec::new(),
            drives: Vec::new(),
            error: None,
        },
        ControllerSyncState::Succeeded {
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
        ControllerSyncState::Failed {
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
    let report_drives = report.drives;
    let conflicts: Vec<MediaSyncConflictJson> =
        report.conflicts.into_iter().map(conflict_to_json).collect();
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
        shadowed_count: 0,
        orphan_count: 0,
        conflicts,
        drives: report_drives
            .into_iter()
            .map(|outcome| DriveSyncOutcomeJson {
                drive_id: outcome.drive_id,
                drive_name: outcome.drive_name,
                provider: None,
                priority: outcome.priority,
                status: outcome.status.as_str(),
                started_at: Some(started_at),
                finished_at: Some(finished_at),
                scanned_files: outcome.scanned_files,
                scanned_dirs: outcome.scanned_dirs,
                upserted_files: outcome.upserted_files,
                pruned_files: outcome.pruned_files,
                strm_created: report.created,
                strm_modified: report.modified,
                strm_deleted: report.deleted,
                strm_unchanged: report.unchanged,
                skipped_unmatched: report.skipped_unmatched,
                error: outcome.error,
            })
            .collect(),
        error,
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
