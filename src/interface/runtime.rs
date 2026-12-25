use crate::{
    application::{
        file_index::FileIndexService,
        import::{ParseService, TransferWorkflow, identify::MediaIdentifyService},
        media_source_observation::ProcessObservationService,
        resolve_download_url::ResolveDownloadUrlService,
        subscription::manage::ManageSubscriptionsService,
    },
    infrastructure::{event::publisher::EventBusPublisher, share::resolver::ShareResolverService},
};
use bigbrother_clients::{pan115, pan123, quark};

pub type ShareResolverRuntimeService =
    ShareResolverService<pan123::Client, pan115::Client, quark::QuarkShareClient>;
pub type ImportService = TransferWorkflow;
pub type IdentifyService = MediaIdentifyService;
pub type NotifyService = EventBusPublisher;
pub type MediaDownloadUrlService = ResolveDownloadUrlService;
pub type FileIndexRuntimeService = FileIndexService;
pub type ParseRuntimeService = ParseService;
pub type SubscriptionService = ManageSubscriptionsService;
pub type ObservationProcessor = ProcessObservationService;
