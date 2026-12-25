use tracing::{info, warn};

use crate::{
    file_index::index::FileIndexService,
    import::ImportRouteContext,
    import::ImportedMedia,
    import::MetadataLookup,
    import::recorded_import::RecordedImportService,
    import::{MediaIdentifier, MediaIdentifierHandle, MediaImporter, MediaImporterHandle},
    ports::{SubscriptionRepo, SubscriptionRepository},
    subscription::import_filter,
};
use bigbrother_domain::{error::AppResult, import_record::ImportSource, share::RawFile};

#[derive(Debug, Clone)]
pub struct MediaSourceObservation {
    pub import_source: ImportSource,
    pub description: Option<String>,
    pub channel_post: bool,
    pub raw_files: Vec<RawFile>,
}

#[derive(Debug, Clone)]
pub enum ObservationNotice {
    ImportResults(Vec<ImportedMedia>),
    PermanentError {
        error: bigbrother_domain::error::AppError,
    },
}

#[derive(Clone)]
pub struct ProcessObservationService {
    file_index: FileIndexService,
    recorded_import: RecordedImportService,
    identify: MediaIdentifierHandle,
    import: MediaImporterHandle,
    subscriptions: SubscriptionRepo,
}

impl ProcessObservationService {
    pub fn new(
        file_index: FileIndexService,
        recorded_import: RecordedImportService,
        identify: impl MediaIdentifier + 'static,
        import: impl MediaImporter + 'static,
        subscriptions: impl SubscriptionRepository + 'static,
    ) -> Self {
        Self {
            file_index,
            recorded_import,
            identify: std::sync::Arc::new(identify),
            import: std::sync::Arc::new(import),
            subscriptions: std::sync::Arc::new(subscriptions),
        }
    }
}

impl ProcessObservationService {
    pub async fn process(
        &self,
        observation: MediaSourceObservation,
    ) -> AppResult<Option<ObservationNotice>> {
        let source_kind = observation.import_source.kind.as_str();
        if let Err(err) = self
            .file_index
            .record_raw_files(
                observation.raw_files.clone(),
                observation.description.clone(),
            )
            .await
        {
            warn!(error = %err, "file index record failed (non-blocking)");
        } else {
            info!(
                source_kind,
                raw_file_count = observation.raw_files.len(),
                "Recorded raw files into file index"
            );
        }

        let should_import = should_import(
            self.subscriptions.as_ref(),
            observation.channel_post,
            &observation.description,
        )
        .await;
        info!(
            source_kind,
            should_import,
            channel_post = observation.channel_post,
            "Evaluated import policy for media source observation"
        );
        if !should_import {
            return Ok(None);
        }

        let descriptions: Vec<String> = observation.description.into_iter().collect();
        let media_files =
            MetadataLookup::default().build_media_files(observation.raw_files, descriptions);
        info!(
            source_kind,
            media_file_count = media_files.len(),
            "Built media files for import"
        );

        let is_channel_post = observation.channel_post;
        let identify = self.identify.clone();
        let import = self.import.clone();
        let subscriptions = self.subscriptions.clone();
        let route = ImportRouteContext::from_import_source(&observation.import_source);
        let outcome = self
            .recorded_import
            .execute(observation.import_source, move || async move {
                let identified = identify.identify(media_files).await?;
                let groups = if is_channel_post {
                    import_filter::filter_by_subscription(subscriptions.as_ref(), identified.groups)
                        .await
                } else {
                    identified.groups
                };
                import
                    .import_groups_with_route(groups, identified.unmatched, route)
                    .await
            })
            .await;

        match outcome {
            Ok(imported) => {
                info!(
                    source_kind,
                    imported_summary_count = imported.len(),
                    "Import completed for media source observation"
                );
                Ok(Some(ObservationNotice::ImportResults(imported)))
            }
            Err(err) if !err.is_retryable() => {
                Ok(Some(ObservationNotice::PermanentError { error: err }))
            }
            Err(err) => Err(err),
        }
    }
}

async fn should_import(
    subscription_repo: &dyn crate::ports::SubscriptionRepository,
    channel_post: bool,
    description: &Option<String>,
) -> bool {
    if !channel_post {
        return true;
    }
    let text = description.as_deref().unwrap_or_default();
    import_filter::description_matches_subscription(subscription_repo, text).await
}

#[cfg(test)]
#[path = "media_source_observation_tests.rs"]
mod tests;
