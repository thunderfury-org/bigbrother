use std::collections::HashSet;
use std::time::Duration;

use crate::file_index::import::identify_files_with_fallback;
use crate::file_index::index::FileIndexService;
use crate::import::MetadataLookup;
use crate::import::recorded_import::{RecordedImportService, import_outcome_from};
use crate::import::{ImportRouteContext, ImportedMedia, MediaIdentifier, MediaImporter};
use crate::ports::{SubscriptionRecord, SubscriptionRepository};
use crate::subscription::import_filter::media_matches_subscription;
use bigbrother_domain::error::{AppError, AppResult};
use bigbrother_domain::import::inner::Media;
use bigbrother_domain::import_record::{ImportSource, ImportSourceKind, RecordSummary, summarize};

const RESCAN_FILE_SEARCH_LIMIT: u64 = 100;
const HIGH_RELEVANCE_MAX_RANK: i64 = 1;
const NO_MEDIA_MATCHED: &str = "no media matched";

#[derive(Debug, Default, serde::Serialize)]
pub struct SubscriptionRescanResult {
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<RecordSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl SubscriptionRescanResult {
    fn skipped(reason: &str) -> Self {
        Self {
            status: "skipped".into(),
            error: Some(reason.into()),
            ..Default::default()
        }
    }

    fn failed(message: String) -> Self {
        Self {
            status: "failed".into(),
            error: Some(message),
            ..Default::default()
        }
    }

    fn from_imported(imported: &[ImportedMedia]) -> Self {
        let outcomes = imported.iter().map(import_outcome_from).collect::<Vec<_>>();
        let (summary, status) = summarize(&outcomes);
        let (title, year, size) = summary.display_fields();
        Self {
            status: status.as_str().to_owned(),
            title,
            year,
            size,
            summary: Some(summary),
            error: None,
        }
    }
}

pub async fn rescan_subscription(
    subscription_id: i64,
    sub_repo: &dyn SubscriptionRepository,
    file_index: &FileIndexService,
    identifier: &dyn MediaIdentifier,
    importer: &dyn MediaImporter,
    recorded: &RecordedImportService,
) -> AppResult<SubscriptionRescanResult> {
    let subscription = sub_repo
        .get_by_id(subscription_id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("subscription {subscription_id} not found")))?;

    let mut queries = Vec::new();
    if let Some(t) = &subscription.title_en
        && !t.is_empty()
    {
        queries.push(t.as_str());
    }
    if let Some(t) = &subscription.title_zh
        && !t.is_empty()
        && !queries.contains(&t.as_str())
    {
        queries.push(t.as_str());
    }

    if queries.is_empty() {
        return Ok(SubscriptionRescanResult::skipped(NO_MEDIA_MATCHED));
    }

    let mut seen_ids = HashSet::new();
    let mut search_results = Vec::new();
    for query in &queries {
        for record in file_index
            .search_files(query, RESCAN_FILE_SEARCH_LIMIT)
            .await?
        {
            if record.rank > HIGH_RELEVANCE_MAX_RANK {
                continue;
            }
            if seen_ids.insert(record.id) {
                search_results.push(record);
            }
        }
    }
    if search_results.is_empty() {
        return Ok(SubscriptionRescanResult::skipped(NO_MEDIA_MATCHED));
    }

    let search_ids: Vec<i64> = search_results.iter().map(|record| record.id).collect();
    let ready_files = file_index.get_import_ready_files(&search_ids).await?;
    if ready_files.is_empty() {
        return Ok(SubscriptionRescanResult::skipped(NO_MEDIA_MATCHED));
    }
    let pending: Vec<_> = ready_files
        .into_iter()
        .map(|(_, raw_file, descriptions)| (raw_file, descriptions))
        .collect();

    let source = ImportSource {
        kind: ImportSourceKind::FileIndex,
        raw: subscription_rescan_source(&subscription),
    };

    let metadata_lookup = MetadataLookup::default();
    let mut media_files = Vec::new();
    for (raw_file, descriptions) in pending {
        media_files.extend(metadata_lookup.build_media_files(vec![raw_file], descriptions));
    }
    let identified = identify_files_with_fallback(identifier, media_files).await;
    let failed = identified.failed;
    let filtered_groups = groups_for_subscription(&subscription, identified.groups);

    let outcome = recorded
        .execute(source, || async {
            let imported = if filtered_groups.is_empty() && identified.unmatched.is_empty() {
                Vec::new()
            } else {
                importer
                    .import_groups_with_route(
                        filtered_groups,
                        identified.unmatched,
                        ImportRouteContext::hash_only(),
                    )
                    .await?
            };
            Ok(append_identify_failures(imported, &failed))
        })
        .await;

    match outcome {
        Ok(imported) if imported.is_empty() => {
            Ok(SubscriptionRescanResult::skipped(NO_MEDIA_MATCHED))
        }
        Ok(imported) => Ok(SubscriptionRescanResult::from_imported(&imported)),
        Err(err) => {
            tracing::warn!(error = %err, "rescan import failed");
            Ok(SubscriptionRescanResult::failed(err.to_string()))
        }
    }
}

fn subscription_rescan_source(subscription: &SubscriptionRecord) -> String {
    let title = subscription
        .title_en
        .as_deref()
        .filter(|title| !title.is_empty())
        .or(subscription
            .title_zh
            .as_deref()
            .filter(|title| !title.is_empty()))
        .unwrap_or("untitled");
    format!("subscription:{}:{title}", subscription.id)
}

fn groups_for_subscription(subscription: &SubscriptionRecord, groups: Vec<Media>) -> Vec<Media> {
    groups
        .into_iter()
        .filter(|media| {
            media_matches_subscription(media, subscription.tmdb_id, &subscription.media_type)
        })
        .collect()
}

fn append_identify_failures(
    mut imported: Vec<ImportedMedia>,
    failed: &[(i64, AppError)],
) -> Vec<ImportedMedia> {
    imported.extend(failed.iter().map(|(file_id, _err)| ImportedMedia::Movie {
        title: format!("file {file_id}"),
        year: String::new(),
        size: 0,
        cost: Duration::ZERO,
        has_failed: true,
    }));
    imported
}

#[cfg(test)]
#[path = "rescan_tests.rs"]
mod tests;
