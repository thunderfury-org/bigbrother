use crate::{
    file_index::index::FileIndexService,
    import::recorded_import::{RecordedImportService, import_outcome_from},
    import::{ImportRouteContext, ImportedMedia, MediaIdentifier, MediaImporter, MetadataLookup},
    ports::ShareResolver,
};
use bigbrother_domain::{
    error::{AppError, AppResult},
    import_record::{ImportSource, RecordSummary, summarize},
};

#[derive(Debug, Default, serde::Serialize)]
pub struct ShareImportResult {
    pub url: String,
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

impl ShareImportResult {
    fn skipped(url: String, reason: &str) -> Self {
        Self {
            url,
            status: "skipped".into(),
            error: Some(reason.into()),
            ..Default::default()
        }
    }

    fn failed(url: String, message: String) -> Self {
        Self {
            url,
            status: "failed".into(),
            error: Some(message),
            ..Default::default()
        }
    }

    fn from_imported(url: String, imported: &[ImportedMedia]) -> Self {
        let outcomes = imported.iter().map(import_outcome_from).collect::<Vec<_>>();
        let (summary, status) = summarize(&outcomes);
        let (title, year, size) = summary.display_fields();
        Self {
            url,
            status: status.as_str().to_owned(),
            title,
            year,
            size,
            summary: Some(summary),
            error: None,
        }
    }
}

#[derive(Clone)]
pub struct ShareImportService {
    file_index: FileIndexService,
}

impl ShareImportService {
    pub fn new(file_index: FileIndexService) -> Self {
        Self { file_index }
    }

    pub async fn import_url(
        &self,
        source: ImportSource,
        description: Option<String>,
        resolver: &dyn ShareResolver,
        identifier: &dyn MediaIdentifier,
        importer: &dyn MediaImporter,
        recorded: &RecordedImportService,
    ) -> AppResult<ShareImportResult> {
        let url = source.raw.trim();
        if url.is_empty() {
            return Err(AppError::InvalidParameter("url must not be empty".into()));
        }
        let source = ImportSource {
            kind: source.kind,
            raw: url.to_owned(),
        };

        let raw_files = match resolver.raw_files_from_url(source.raw.as_str()).await? {
            Some(files) if !files.is_empty() => files,
            Some(_) => {
                return Ok(ShareImportResult::skipped(source.raw, "share has no files"));
            }
            None => {
                return Err(AppError::InvalidParameter(format!(
                    "unsupported share url: {}",
                    source.raw
                )));
            }
        };

        if let Err(err) = self
            .file_index
            .record_raw_files(raw_files.clone(), description.clone())
            .await
        {
            tracing::warn!(error = %err, "failed to index share url");
        }

        let descriptions: Vec<String> = description.into_iter().collect();
        let media_files = MetadataLookup::default().build_media_files(raw_files, descriptions);
        let url = source.raw.clone();
        let route = ImportRouteContext::from_import_source(&source);
        let outcome = recorded
            .execute(source, || async {
                let identified = identifier.identify(media_files.clone()).await?;
                importer
                    .import_groups_with_route(identified.groups, identified.unmatched, route)
                    .await
            })
            .await;

        match outcome {
            Ok(imported) if imported.is_empty() => {
                Ok(ShareImportResult::skipped(url, "no media matched"))
            }
            Ok(imported) => Ok(ShareImportResult::from_imported(url, &imported)),
            Err(err) => Ok(ShareImportResult::failed(url, err.to_string())),
        }
    }
}

#[cfg(test)]
#[path = "share_import_tests.rs"]
mod tests;
