use std::collections::{HashMap, HashSet};

use crate::{
    file_index::index::FileIndexService,
    import::{
        ImportRouteContext, ImportedMedia, MediaIdentifier, MediaImporter, MetadataLookup,
        identify::{IdentifyOutcome, UnmatchedFile},
        recorded_import::{RecordedImportService, import_outcome_from},
    },
};
use bigbrother_domain::{
    error::{AppError, AppResult},
    import::inner::{Media, MediaFile},
    import::policy::{insert_movie_media, insert_tv_media},
    import_record::{ImportSource, ImportSourceKind, RecordSummary, summarize},
};

#[derive(Debug, Default, serde::Serialize)]
pub struct ImportFileResult {
    pub id: i64,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<RecordSummary>,
}

impl ImportFileResult {
    pub(crate) fn skipped(id: i64, reason: &str) -> Self {
        Self {
            id,
            status: "skipped".into(),
            error: Some(reason.into()),
            ..Default::default()
        }
    }

    pub(crate) fn failed(id: i64, message: String) -> Self {
        Self {
            id,
            status: "failed".into(),
            error: Some(message),
            ..Default::default()
        }
    }

    pub(crate) fn from_imported(id: i64, imported: &[ImportedMedia]) -> Self {
        let outcomes = imported.iter().map(import_outcome_from).collect::<Vec<_>>();
        let (summary, status) = summarize(&outcomes);
        let (title, year, size) = summary.display_fields();
        Self {
            id,
            status: status.as_str().to_owned(),
            title,
            year,
            size,
            error: None,
            summary: Some(summary),
        }
    }
}

pub struct FileIndexImportService {
    file_index: FileIndexService,
}

impl FileIndexImportService {
    pub fn new(file_index: FileIndexService) -> Self {
        Self { file_index }
    }

    pub async fn import_from_fingerprints(
        &self,
        ids: &[i64],
        identifier: &dyn MediaIdentifier,
        importer: &dyn MediaImporter,
        recorded: &RecordedImportService,
    ) -> AppResult<Vec<ImportFileResult>> {
        let ready_files = self.file_index.get_import_ready_files(ids).await?;

        let found_ids: HashSet<i64> = ready_files.iter().map(|(id, _, _)| *id).collect();
        let missing_ids: Vec<i64> = ids
            .iter()
            .copied()
            .filter(|id| !found_ids.contains(id))
            .collect();

        if ready_files.is_empty() {
            return Err(AppError::InvalidParameter(
                "no valid files found for the given ids".into(),
            ));
        }

        let mut results = Vec::new();
        for missing_id in missing_ids {
            results.push(ImportFileResult::skipped(
                missing_id,
                "not found or unsupported hash type",
            ));
        }

        let names: HashMap<i64, String> = ready_files
            .iter()
            .map(|(id, raw_file, _)| (*id, raw_file.name.clone()))
            .collect();
        let metadata_lookup = MetadataLookup::default();
        let mut media_files = Vec::new();
        for (_, raw_file, descriptions) in &ready_files {
            media_files.extend(
                metadata_lookup.build_media_files(vec![raw_file.clone()], descriptions.clone()),
            );
        }

        let identified = identify_files_with_fallback(identifier, media_files).await;
        let mut assigned = HashSet::new();
        let mut by_id: HashMap<i64, ImportFileResult> = HashMap::new();

        for (file_id, err) in identified.failed {
            assigned.insert(file_id);
            let name = names
                .get(&file_id)
                .cloned()
                .unwrap_or_else(|| format!("file {file_id}"));
            let source = ImportSource {
                kind: ImportSourceKind::FileIndex,
                raw: format!("file_index:{file_id}:{name}"),
            };
            let message = err.to_string();
            let _ = recorded.execute(source, || async { Err(err) }).await;
            by_id.insert(file_id, ImportFileResult::failed(file_id, message));
        }

        for group in identified.groups {
            let file_ids = media_file_ids(std::slice::from_ref(&group));
            assigned.extend(file_ids.iter().copied());
            let source = source_for_media(&group);
            match recorded
                .execute(source, || async {
                    importer
                        .import_groups_with_route(
                            vec![group],
                            Vec::new(),
                            ImportRouteContext::hash_only(),
                        )
                        .await
                })
                .await
            {
                Ok(imported) => {
                    for file_id in file_ids {
                        let result = if imported.is_empty() {
                            ImportFileResult::skipped(file_id, "no media matched")
                        } else {
                            ImportFileResult::from_imported(file_id, &imported)
                        };
                        by_id.insert(file_id, result);
                    }
                }
                Err(err) => {
                    tracing::warn!(error = %err, "import from file index failed");
                    let message = err.to_string();
                    for file_id in file_ids {
                        by_id.insert(file_id, ImportFileResult::failed(file_id, message.clone()));
                    }
                }
            }
        }

        for (file_id, _, _) in &ready_files {
            if assigned.contains(file_id) {
                continue;
            }
            by_id.insert(
                *file_id,
                ImportFileResult::skipped(*file_id, "no media matched"),
            );
        }

        for (file_id, _, _) in ready_files {
            results.push(
                by_id
                    .remove(&file_id)
                    .unwrap_or_else(|| ImportFileResult::skipped(file_id, "no media matched")),
            );
        }

        Ok(results)
    }
}

pub(crate) struct IdentifiedFiles {
    pub groups: Vec<Media>,
    pub unmatched: Vec<UnmatchedFile>,
    pub failed: Vec<(i64, AppError)>,
}

pub(crate) async fn identify_files_with_fallback(
    identifier: &dyn MediaIdentifier,
    files: Vec<MediaFile>,
) -> IdentifiedFiles {
    match identifier.identify(files.clone()).await {
        Ok(IdentifyOutcome { groups, unmatched }) => IdentifiedFiles {
            groups,
            unmatched,
            failed: Vec::new(),
        },
        Err(_) => {
            let mut groups = Vec::new();
            let mut unmatched = Vec::new();
            let mut failed = Vec::new();
            for file in files {
                let Some(file_id) = parse_file_index_id(&file.video) else {
                    continue;
                };
                match identifier.identify(vec![file]).await {
                    Ok(outcome) => {
                        groups.extend(outcome.groups);
                        unmatched.extend(outcome.unmatched);
                    }
                    Err(err) => failed.push((file_id, err)),
                }
            }
            IdentifiedFiles {
                groups: merge_media_groups(groups),
                unmatched,
                failed,
            }
        }
    }
}

fn merge_media_groups(groups: Vec<Media>) -> Vec<Media> {
    let mut by_id = HashMap::new();
    for group in groups {
        match group {
            Media::Tv { detail, files } => {
                for (season, episodes) in files {
                    for (episode, media_files) in episodes {
                        for file in media_files {
                            insert_tv_media(&mut by_id, detail.clone(), season, episode, file);
                        }
                    }
                }
            }
            Media::Movie { detail, files } => {
                for file in files {
                    insert_movie_media(&mut by_id, detail.clone(), file);
                }
            }
        }
    }
    by_id.into_values().collect()
}

fn parse_file_index_id(raw: &bigbrother_domain::share::RawFile) -> Option<i64> {
    raw.id.as_deref().and_then(|id| id.parse::<i64>().ok())
}

pub(crate) fn media_file_ids(groups: &[Media]) -> HashSet<i64> {
    let mut ids = HashSet::new();
    for group in groups {
        match group {
            Media::Movie { files, .. } => {
                for file in files {
                    if let Some(id) = parse_file_index_id(&file.video) {
                        ids.insert(id);
                    }
                }
            }
            Media::Tv { files, .. } => {
                for episodes in files.values() {
                    for media_files in episodes.values() {
                        for file in media_files {
                            if let Some(id) = parse_file_index_id(&file.video) {
                                ids.insert(id);
                            }
                        }
                    }
                }
            }
        }
    }
    ids
}

fn source_for_media(group: &Media) -> ImportSource {
    let (tmdb_id, title) = match group {
        Media::Movie { detail, .. } => (detail.id, detail.title.as_str()),
        Media::Tv { detail, .. } => (detail.id, detail.name.as_str()),
    };
    ImportSource {
        kind: ImportSourceKind::FileIndex,
        raw: format!("file_index:{tmdb_id}:{title}"),
    }
}

#[cfg(test)]
#[path = "import_tests.rs"]
mod tests;
