use std::{collections::HashSet, fs, io::BufReader, time::Duration};

use time::OffsetDateTime;
use tokio::time::sleep;
use tracing::info;

use bigbrother_application::file_index::index::FileIndexService;
use bigbrother_application::ports::{
    FileIndexRepository, ShareResolver, TelegramExportStateRecord, TelegramExportStateRepository,
};
use bigbrother_domain::{
    error::{AppError, AppResult},
    share::ShareFileParser,
};
use bigbrother_telegram::{
    export::{ExportRoot, extract_media_sources, message_description},
    file_index::MediaSource,
};

pub type TelegramExportIndexRuntimeRunner = TelegramExportIndexRunner;

const STATUS_PENDING: &str = "pending";
const STATUS_SUCCEEDED: &str = "succeeded";
const STATUS_FAILED: &str = "failed";
const STATUS_PERMANENT_FAILED: &str = "permanent_failed";

#[derive(Clone)]
pub struct TelegramExportIndexRunner {
    share_resolver: bigbrother_application::ports::ShareResolverHandle,
    file_index_service: FileIndexService,
    state_repo: bigbrother_application::ports::TelegramExportStateRepo,
}

impl TelegramExportIndexRunner {
    pub fn new(
        share_resolver: impl ShareResolver + 'static,
        file_repo: impl FileIndexRepository + 'static,
        state_repo: impl TelegramExportStateRepository + 'static,
    ) -> Self {
        Self {
            share_resolver: std::sync::Arc::new(share_resolver),
            file_index_service: FileIndexService::new(file_repo),
            state_repo: std::sync::Arc::new(state_repo),
        }
    }
}

impl TelegramExportIndexRunner {
    pub async fn run(&self, input: &str, delay_ms: u64, retry_all: bool) -> AppResult<()> {
        info!(input = %input, delay_ms, retry_all, "starting telegram export file-index run");

        let file = fs::File::open(input)?;
        let reader = BufReader::new(file);
        let root: ExportRoot = serde_json::from_reader(reader).map_err(|err| {
            AppError::InvalidParameter(format!("invalid telegram export json: {err}"))
        })?;
        let mut seen = HashSet::new();
        let mut total = 0usize;
        let mut succeeded = 0usize;
        let mut failed = 0usize;

        for msg in &root.messages {
            let description = message_description(msg);
            for source in extract_media_sources(msg) {
                let (source_type, source_value) = match source {
                    MediaSource::ShareUrl(url) => ("url".to_owned(), url),
                    MediaSource::Fslink(fslink) => ("fslink".to_owned(), fslink),
                    MediaSource::TgDocument { .. } => continue,
                };
                let key = state_key(&source_type, &source_value);
                if !seen.insert(key) {
                    continue;
                }
                total += 1;

                let mut record = self
                    .state_repo
                    .get(&source_type, &source_value)
                    .await?
                    .unwrap_or_else(|| TelegramExportStateRecord {
                        source_type: source_type.clone(),
                        source_value: source_value.clone(),
                        description: description.clone(),
                        status: STATUS_PENDING.into(),
                        error: None,
                        attempt_count: 0,
                        first_seen_at: now_string(),
                        last_attempt_at: now_string(),
                    });

                if record.description.is_none() {
                    record.description = description.clone();
                }

                if !retry_all
                    && (record.status == STATUS_SUCCEEDED
                        || record.status == STATUS_PERMANENT_FAILED)
                {
                    info!(
                        source_type = %record.source_type,
                        source_value = %record.source_value,
                        status = %record.status,
                        "skipping terminal source"
                    );
                    succeeded += 1;
                    continue;
                }

                record.attempt_count += 1;
                record.status = STATUS_PENDING.into();
                record.error = None;
                record.last_attempt_at = now_string();
                self.state_repo.upsert(&record).await?;
                info!(
                    source_type = %record.source_type,
                    source_value = %record.source_value,
                    attempt_count = record.attempt_count,
                    "processing source"
                );

                let result = match record.source_type.as_str() {
                    "url" => {
                        self.process_url(&record.source_value, record.description.clone())
                            .await
                    }
                    "fslink" => {
                        self.process_fslink(&record.source_value, record.description.clone())
                            .await
                    }
                    other => Err(AppError::InvalidParameter(format!(
                        "unsupported source type: {other}"
                    ))),
                };

                match result {
                    Ok(()) => {
                        record.status = STATUS_SUCCEEDED.into();
                        record.error = None;
                        succeeded += 1;
                        info!(
                            source_type = %record.source_type,
                            source_value = %record.source_value,
                            "source succeeded"
                        );
                    }
                    Err(err) => {
                        record.status = classify_error_status(&err).into();
                        record.error = Some(err.to_string());
                        failed += 1;
                        info!(
                            source_type = %record.source_type,
                            source_value = %record.source_value,
                            status = %record.status,
                            error = %err,
                            "source failed"
                        );
                    }
                }

                self.state_repo.upsert(&record).await?;
                if record.source_type == "url" && delay_ms > 0 {
                    info!(delay_ms, "sleeping after url source");
                    sleep(Duration::from_millis(delay_ms)).await;
                }
            }
        }

        info!(
            total,
            succeeded, failed, "finished telegram export file-index run"
        );

        Ok(())
    }

    async fn process_url(&self, url: &str, description: Option<String>) -> AppResult<()> {
        let raw_files = self
            .share_resolver
            .raw_files_from_url(url)
            .await?
            .ok_or_else(|| AppError::InvalidParameter(format!("unsupported share url: {url}")))?;
        self.file_index_service
            .record_raw_files(raw_files, description)
            .await
    }

    async fn process_fslink(&self, fslink: &str, description: Option<String>) -> AppResult<()> {
        // Unparseable fslinks can't recover on retry; mark them as non-retryable here so
        // classify_error_status keeps its simple "ExternalService(_, false) == permanent" rule.
        let raw_files = ShareFileParser::parse_fslink(fslink)
            .map_err(|err| AppError::ExternalService(err.to_string(), false))?;
        self.file_index_service
            .record_raw_files(raw_files, description)
            .await
    }
}

#[cfg(test)]
fn merge_sources_into_state(
    root: &ExportRoot,
    state: &mut std::collections::HashMap<String, TelegramExportStateRecord>,
) {
    for msg in &root.messages {
        let description = message_description(msg);
        for source in extract_media_sources(msg) {
            let (source_type, source_value) = match source {
                MediaSource::ShareUrl(url) => ("url".to_owned(), url),
                MediaSource::Fslink(fslink) => ("fslink".to_owned(), fslink),
                MediaSource::TgDocument { .. } => continue,
            };
            let key = state_key(&source_type, &source_value);
            state
                .entry(key)
                .or_insert_with(|| TelegramExportStateRecord {
                    source_type,
                    source_value,
                    description: description.clone(),
                    status: STATUS_PENDING.into(),
                    error: None,
                    attempt_count: 0,
                    first_seen_at: now_string(),
                    last_attempt_at: now_string(),
                });
        }
    }
}

fn state_key(source_type: &str, source_value: &str) -> String {
    format!("{source_type}\0{source_value}")
}

fn now_string() -> String {
    OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_owned())
}

fn classify_error_status(err: &AppError) -> &'static str {
    if matches!(err, AppError::ExternalService(_, false)) {
        STATUS_PERMANENT_FAILED
    } else {
        STATUS_FAILED
    }
}

#[cfg(test)]
#[path = "telegram_export_tests.rs"]
mod tests;
