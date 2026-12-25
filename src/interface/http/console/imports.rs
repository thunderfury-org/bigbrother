use axum::{
    Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use bigbrother_application::ops::import_summary::format_episodes;
use bigbrother_application::ports::{
    ImportRecordFilter, ImportRecordPage, ImportRecordPaging, ImportRecordRepo, ImportRecordView,
};
use bigbrother_domain::import_record::{
    EpisodeOutcome, ImportSourceKind, ImportStatus, RecordSummary, SummaryItem,
};

use super::response::{app_error_to_response, bad_request, json_response};

const DEFAULT_LIMIT: u64 = 50;
const MAX_LIMIT: u64 = 200;
const LIST_ERROR_MESSAGE_MAX_CHARS: usize = 160;

#[derive(Clone)]
pub(crate) struct ImportsState {
    pub(crate) repo: ImportRecordRepo,
}

pub(crate) fn router(state: ImportsState) -> Router {
    Router::new()
        .route("/api/imports", get(list_imports))
        .route("/api/imports/{id}", get(get_import))
        .with_state(state)
}

#[derive(Debug, Default, Deserialize)]
struct ListQuery {
    status: Option<String>,
    source_kind: Option<String>,
    since: Option<DateTime<Utc>>,
    until: Option<DateTime<Utc>>,
    cursor: Option<i64>,
    limit: Option<u64>,
}

async fn list_imports(
    State(state): State<ImportsState>,
    Query(query): Query<ListQuery>,
) -> Response {
    let status = match query.status.as_deref() {
        Some(raw) => match ImportStatus::from_str(raw) {
            Some(value) => Some(value),
            None => return bad_request(format!("invalid status: {raw}")),
        },
        None => None,
    };
    let source_kind = query.source_kind.as_deref().map(ImportSourceKind::from_str);
    let filter = ImportRecordFilter {
        status,
        source_kind,
        since: query.since,
        until: query.until,
    };
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let paging = ImportRecordPaging {
        cursor: query.cursor,
        limit,
    };

    match state.repo.list(&filter, paging).await {
        Ok(page) => json_response(StatusCode::OK, &list_to_json(page)),
        Err(err) => app_error_to_response(err),
    }
}

async fn get_import(State(state): State<ImportsState>, Path(id): Path<i64>) -> Response {
    match state.repo.get(id).await {
        Ok(Some(view)) => json_response(StatusCode::OK, &detail_to_json(&view)),
        Ok(None) => (StatusCode::NOT_FOUND, "not found").into_response(),
        Err(err) => app_error_to_response(err),
    }
}

#[derive(Debug, Serialize)]
struct ListItemJson {
    id: i64,
    source_kind: String,
    source: String,
    status: String,
    title: String,
    year: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    season: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    episode_summary: Option<String>,
    total_size: u64,
    cost_ms: u64,
    created_at: DateTime<Utc>,
    finished_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<ImportRecordErrorJson>,
}

#[derive(Debug, Serialize)]
struct DetailJson {
    id: i64,
    source_kind: String,
    source: String,
    status: String,
    summary: Option<RecordSummary>,
    error: Option<ImportRecordErrorJson>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize)]
struct ImportRecordErrorJson {
    kind: String,
    message: String,
}

#[derive(Debug, Serialize)]
struct ImportRecordPageJson {
    items: Vec<ListItemJson>,
    next_cursor: Option<i64>,
}

fn list_to_json(page: ImportRecordPage) -> ImportRecordPageJson {
    ImportRecordPageJson {
        items: page.items.iter().map(list_item_to_json).collect(),
        next_cursor: page.next_cursor,
    }
}

fn parse_summary(view: &ImportRecordView) -> Option<RecordSummary> {
    view.summary_json
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
}

fn tv_episode_summary(episodes: &[EpisodeOutcome]) -> Option<String> {
    let succeeded: Vec<u32> = episodes
        .iter()
        .filter(|episode| episode.succeeded)
        .map(|episode| episode.episode)
        .collect();
    let failed: Vec<u32> = episodes
        .iter()
        .filter(|episode| !episode.succeeded)
        .map(|episode| episode.episode)
        .collect();
    let succeeded_text = format_episodes(&succeeded);
    let failed_text = format_episodes(&failed);
    match (succeeded_text.is_empty(), failed_text.is_empty()) {
        (true, true) => None,
        (false, true) => Some(succeeded_text),
        (true, false) => Some(format!("{failed_text} 失败")),
        (false, false) => Some(format!("{succeeded_text} / {failed_text} 失败")),
    }
}

fn excerpt_error_message(message: &str) -> String {
    let first_line = message.lines().next().unwrap_or("").trim();
    if first_line.starts_with('<') {
        return String::new();
    }
    if first_line.chars().count() <= LIST_ERROR_MESSAGE_MAX_CHARS {
        first_line.to_owned()
    } else {
        let truncated: String = first_line
            .chars()
            .take(LIST_ERROR_MESSAGE_MAX_CHARS)
            .collect();
        format!("{truncated}...")
    }
}

fn list_error(view: &ImportRecordView) -> Option<ImportRecordErrorJson> {
    Some(ImportRecordErrorJson {
        kind: view.error_kind.clone()?,
        message: excerpt_error_message(view.error_message.as_deref().unwrap_or("")),
    })
}

fn list_item_to_json(view: &ImportRecordView) -> ListItemJson {
    let summary = parse_summary(view);

    let (title, year, season, episode_summary) = match summary
        .as_ref()
        .and_then(|s| s.items.first())
    {
        Some(SummaryItem::Movie { title, year, .. }) => (title.clone(), year.clone(), None, None),
        Some(SummaryItem::Tv {
            name,
            year,
            season,
            episodes,
            ..
        }) => (
            name.clone(),
            year.clone(),
            Some(*season),
            tv_episode_summary(episodes),
        ),
        Some(SummaryItem::Skipped { .. }) | None => (String::new(), String::new(), None, None),
    };

    let total_size = summary.as_ref().map_or(0, |s| s.total_size);
    let cost_ms = summary.as_ref().map_or(0, |s| s.total_cost_ms);

    ListItemJson {
        id: view.id,
        source_kind: view.source_kind.as_str().to_owned(),
        source: view.source.clone(),
        status: view.status.as_str().to_owned(),
        title,
        year,
        season,
        episode_summary,
        total_size,
        cost_ms,
        created_at: view.created_at,
        finished_at: view.finished_at,
        error: list_error(view),
    }
}

fn detail_to_json(view: &ImportRecordView) -> DetailJson {
    let summary = parse_summary(view);
    let error = view.error_kind.as_ref().map(|kind| ImportRecordErrorJson {
        kind: kind.clone(),
        message: view.error_message.clone().unwrap_or_default(),
    });
    DetailJson {
        id: view.id,
        source_kind: view.source_kind.as_str().to_owned(),
        source: view.source.clone(),
        status: view.status.as_str().to_owned(),
        summary,
        error,
        created_at: view.created_at,
        updated_at: view.updated_at,
        finished_at: view.finished_at,
    }
}

#[cfg(test)]
#[path = "imports_tests.rs"]
mod tests;
