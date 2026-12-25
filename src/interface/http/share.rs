use std::sync::Arc;

use axum::{
    Router,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
};
use serde::Deserialize;

use bigbrother_application::ops::import_summary::source_for_share_url;
use bigbrother_application::{
    file_index::index::FileIndexService, import::recorded_import::RecordedImportService,
    import::share_import::ShareImportService, ports::ShareResolverHandle,
};

use super::console::{ImportPipelineFactory, app_error_to_response, json_response};

#[derive(Clone)]
pub(crate) struct ShareState {
    pub(crate) file_index_service: Arc<FileIndexService>,
    pub(crate) import_pipeline_factory: Option<ImportPipelineFactory>,
    pub(crate) recorded_import: Option<Arc<RecordedImportService>>,
    pub(crate) share_resolver: Option<ShareResolverHandle>,
}

pub(crate) fn router(state: ShareState) -> Router {
    Router::new()
        .route("/api/shares/import", post(import_share))
        .with_state(state)
}

#[derive(Debug, Deserialize)]
pub(super) struct ImportShareRequest {
    url: String,
    #[serde(default)]
    description: Option<String>,
}

pub(super) async fn import_share(
    State(state): State<ShareState>,
    axum::Json(body): axum::Json<ImportShareRequest>,
) -> Response {
    let url = body.url.trim();
    if url.is_empty() {
        return (StatusCode::BAD_REQUEST, "url must not be empty").into_response();
    }

    let Some(((identify_service, import_service), recorded_import)) = state
        .import_pipeline_factory
        .as_ref()
        .map(|factory| factory())
        .zip(state.recorded_import.as_ref())
    else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "import service not available",
        )
            .into_response();
    };
    let Some(share_resolver) = state.share_resolver.as_ref() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "share resolver not available",
        )
            .into_response();
    };

    let service = ShareImportService::new(state.file_index_service.as_ref().clone());
    match service
        .import_url(
            source_for_share_url(url),
            body.description,
            share_resolver.as_ref(),
            &identify_service,
            import_service.as_ref(),
            recorded_import.as_ref(),
        )
        .await
    {
        Ok(result) => json_response(StatusCode::OK, &result),
        Err(err) => app_error_to_response(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        infrastructure::repo::{
            file_index::SeaOrmFileIndexRepository, import_record::SeaOrmImportRecordRepository,
        },
        migration::{Migrator, MigratorTrait},
    };
    use axum::body::to_bytes;
    use bigbrother_application::file_index::index::FileIndexService;
    use sea_orm::{ConnectOptions, Database};
    use tower::ServiceExt;

    async fn fresh_db() -> sea_orm::DatabaseConnection {
        let mut options = ConnectOptions::new("sqlite::memory:");
        options.sqlx_logging(false);
        let db = Database::connect(options).await.unwrap();
        Migrator::up(&db, None).await.unwrap();
        db
    }

    async fn router_without_import() -> axum::Router {
        let db = fresh_db().await;
        let files = Arc::new(FileIndexService::new(SeaOrmFileIndexRepository::new(db)));
        router(ShareState {
            file_index_service: files,
            import_pipeline_factory: None,
            recorded_import: None,
            share_resolver: None,
        })
    }

    fn post_json(uri: &str, body: &str) -> axum::http::Request<axum::body::Body> {
        axum::http::Request::builder()
            .method("POST")
            .uri(uri)
            .header("content-type", "application/json")
            .body(axum::body::Body::from(body.to_owned()))
            .unwrap()
    }

    #[tokio::test]
    async fn import_share_returns_400_for_blank_url() {
        let router = router_without_import().await;
        let response = router
            .oneshot(post_json("/api/shares/import", r#"{"url":"  "}"#))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert_eq!(bytes.as_ref(), b"url must not be empty");
    }

    #[tokio::test]
    async fn import_share_returns_503_without_import_service() {
        let router = router_without_import().await;
        let response = router
            .oneshot(post_json(
                "/api/shares/import",
                r#"{"url":"https://www.123684.com/s/share-key?pwd=pass"}"#,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert_eq!(bytes.as_ref(), b"import service not available");
    }

    #[tokio::test]
    async fn import_share_rejects_pan189_url_with_400() {
        use std::sync::Arc;

        use crate::{
            infrastructure::{
                fs::tokio_file_store::TokioFileStore,
                import::gateway::{PanLibraryGateway, TmdbMetadataGateway},
                repo::media_library::SeaOrmMediaLibraryRepository,
                share::{
                    pan115::Pan115ShareService, pan123::Pan123ShareService,
                    resolver::ShareResolverService,
                },
                title_extractor::TitleExtractorService,
            },
            interface::runtime::{IdentifyService, ImportService, ShareResolverRuntimeService},
        };
        use bigbrother_application::{
            import::local_store::ImportLocalStore,
            library::library_locks::LibraryLockCoordinator,
            ports::{
                DriveRegistry, DriveRegistryHandle, ImportRecordFilter, ImportRecordPaging,
                ImportRecordRepository, MediaLibraryRepo, NoopLibraryUpdateNotifier,
                RegisteredDrive,
            },
        };
        use bigbrother_clients::{pan115, pan123, tmdb};
        use bigbrother_domain::drive::DriveProviderKind;

        struct SinglePan123DriveRegistry(RegisteredDrive);
        impl DriveRegistry for SinglePan123DriveRegistry {
            fn list_enabled_drives(&self) -> Vec<RegisteredDrive> {
                vec![self.0.clone()]
            }
            fn get_drive(&self, drive_id: &str) -> Option<RegisteredDrive> {
                (self.0.drive_id == drive_id).then(|| self.0.clone())
            }
        }

        let db = fresh_db().await;
        let repo = SeaOrmImportRecordRepository::new(db.clone());
        let files = FileIndexService::new(SeaOrmFileIndexRepository::new(db.clone()));
        let pan123_client = pan123::Client::new("", "", "https://api.oplist.org", "/tmp/unused");
        let pan115_client = pan115::Client::new();
        let drive_registry: DriveRegistryHandle =
            Arc::new(SinglePan123DriveRegistry(RegisteredDrive {
                drive_id: "pan123-main".to_owned(),
                name: "Pan123".to_owned(),
                provider: DriveProviderKind::Pan123,
                priority: 100,
                remote_path: "/remote".to_owned(),
                capabilities: DriveProviderKind::Pan123.capabilities(),
                gateway: Arc::new(PanLibraryGateway::new(pan123_client.clone())),
            }));
        let media_library: MediaLibraryRepo =
            Arc::new(SeaOrmMediaLibraryRepository::new(db.clone()));
        let import_service = ImportService::new(
            drive_registry,
            media_library,
            LibraryLockCoordinator::new(),
            ImportLocalStore::new(
                TokioFileStore,
                "/remote".into(),
                "/local".into(),
                "http://127.0.0.1:3100/d".into(),
            ),
            Arc::new(NoopLibraryUpdateNotifier),
        );
        let identify_service = IdentifyService::new(
            TmdbMetadataGateway::new(tmdb::Client::new("test")),
            TitleExtractorService::new(None, db),
        );
        let share_resolver: Arc<ShareResolverRuntimeService> = Arc::new(ShareResolverService::new(
            Pan123ShareService::new(pan123_client),
            Pan115ShareService::new(pan115_client),
            crate::infrastructure::share::quark::QuarkShareService::new(
                bigbrother_clients::quark::QuarkShareClient::default(),
            ),
        ));

        let importer: bigbrother_application::import::MediaImporterHandle =
            Arc::new(import_service);
        let router = router(ShareState {
            file_index_service: Arc::new(files),
            import_pipeline_factory: Some(Arc::new(move || {
                (identify_service.clone(), importer.clone())
            })),
            recorded_import: Some(Arc::new(RecordedImportService::new(repo.clone()))),
            share_resolver: Some(share_resolver),
        });

        let response = router
            .oneshot(post_json(
                "/api/shares/import",
                r#"{"url":"https://cloud.189.cn/t/share189"}"#,
            ))
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(body.contains("unsupported share url"), "{body}");

        let page = repo
            .list(
                &ImportRecordFilter::default(),
                ImportRecordPaging {
                    cursor: None,
                    limit: 10,
                },
            )
            .await
            .unwrap();
        assert!(page.items.is_empty());
    }
}
