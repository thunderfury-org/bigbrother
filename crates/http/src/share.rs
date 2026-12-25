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
pub struct ShareState {
    pub file_index_service: Arc<FileIndexService>,
    pub import_pipeline_factory: Option<ImportPipelineFactory>,
    pub recorded_import: Option<Arc<RecordedImportService>>,
    pub share_resolver: Option<ShareResolverHandle>,
}

pub fn router(state: ShareState) -> Router {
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
    use crate::test_support::{
        InMemoryFileIndexRepository, InMemoryImportRecordRepository, NoopMetadataCatalog,
    };
    use axum::body::to_bytes;
    use bigbrother_application::file_index::index::FileIndexService;
    use tower::ServiceExt;

    async fn router_without_import() -> axum::Router {
        let files = Arc::new(FileIndexService::new(InMemoryFileIndexRepository::default()));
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

        use bigbrother_application::{
            import::{
                TransferWorkflow, identify::MediaIdentifyService, local_store::ImportLocalStore,
            },
            library::library_locks::LibraryLockCoordinator,
            ports::{
                DriveRegistry, DriveRegistryHandle, FileStore, ImportRecordFilter,
                ImportRecordPaging, ImportRecordRepository, LibraryGateway, LocalEntry,
                MediaLibraryRepo, NoopLibraryUpdateNotifier, RegisteredDrive, ShareResolver,
                media_library::test_support::InMemoryMediaLibraryRepo,
            },
        };
        use bigbrother_domain::{
            drive::DriveProviderKind,
            error::{AppError, AppResult},
            import::LibraryFile,
            share::{FileHash, RawFile, is_supported_share_url},
        };

        #[derive(Clone)]
        struct NoopLibraryGateway;

        #[async_trait::async_trait]
        impl LibraryGateway for NoopLibraryGateway {
            async fn list_library_files(&self, _dir_id: &str) -> AppResult<Vec<LibraryFile>> {
                Ok(Vec::new())
            }
            async fn get_library_dir_id_by_path(&self, _path: &str) -> AppResult<Option<String>> {
                Ok(None)
            }
            async fn ensure_dir(&self, _path: &str) -> AppResult<String> {
                Ok("0".to_owned())
            }
            async fn trash_library_files(&self, _file_ids: &[String]) -> AppResult<()> {
                Ok(())
            }
            async fn upload(
                &self,
                _parent_dir_id: &str,
                _file_name: &str,
                _hash: &FileHash,
                _size: u64,
            ) -> AppResult<Option<String>> {
                Ok(None)
            }
            async fn download_library_file(
                &self,
                _file_id: &str,
                _local_path: &str,
            ) -> AppResult<()> {
                Ok(())
            }
        }

        #[derive(Clone)]
        struct NoopFileStore;

        #[async_trait::async_trait]
        impl FileStore for NoopFileStore {
            async fn read_to_string_if_exists(&self, _path: &str) -> AppResult<Option<String>> {
                Ok(None)
            }
            async fn metadata_len_if_exists(&self, _path: &str) -> AppResult<Option<u64>> {
                Ok(None)
            }
            async fn ensure_parent_dir(&self, _path: &str) -> AppResult<()> {
                Ok(())
            }
            async fn write(&self, _path: &str, _content: &[u8]) -> AppResult<()> {
                Ok(())
            }
            async fn read_dir(&self, _path: &str) -> AppResult<Vec<LocalEntry>> {
                Ok(Vec::new())
            }
            async fn remove_file(&self, _path: &str) -> AppResult<()> {
                Ok(())
            }
            async fn remove_dir_all(&self, _path: &str) -> AppResult<()> {
                Ok(())
            }
            async fn remove_file_if_exists(&self, _path: &str) -> AppResult<()> {
                Ok(())
            }
            async fn remove_dir_all_if_exists(&self, _path: &str) -> AppResult<()> {
                Ok(())
            }
        }

        struct NoopTitleExtractor;

        #[async_trait::async_trait]
        impl bigbrother_application::ports::TitleExtractor for NoopTitleExtractor {
            async fn extract_title(
                &self,
                _description: &str,
            ) -> AppResult<Option<bigbrother_domain::media::Title>> {
                Ok(None)
            }
        }

        struct RejectUnsupportedShareResolver;

        #[async_trait::async_trait]
        impl ShareResolver for RejectUnsupportedShareResolver {
            async fn raw_files_from_url(&self, url: &str) -> AppResult<Option<Vec<RawFile>>> {
                let parsed = reqwest::Url::parse(url).map_err(|err| {
                    AppError::InvalidParameter(format!("invalid share url: {err}"))
                })?;
                if !is_supported_share_url(&parsed) {
                    return Err(AppError::InvalidParameter(format!(
                        "unsupported share url: {url}"
                    )));
                }
                Ok(Some(Vec::new()))
            }
        }

        struct SinglePan123DriveRegistry(RegisteredDrive);
        impl DriveRegistry for SinglePan123DriveRegistry {
            fn list_enabled_drives(&self) -> Vec<RegisteredDrive> {
                vec![self.0.clone()]
            }
            fn get_drive(&self, drive_id: &str) -> Option<RegisteredDrive> {
                (self.0.drive_id == drive_id).then(|| self.0.clone())
            }
        }

        let repo = InMemoryImportRecordRepository::default();
        let files = FileIndexService::new(InMemoryFileIndexRepository::default());
        let drive_registry: DriveRegistryHandle =
            Arc::new(SinglePan123DriveRegistry(RegisteredDrive {
                drive_id: "pan123-main".to_owned(),
                name: "Pan123".to_owned(),
                provider: DriveProviderKind::Pan123,
                priority: 100,
                remote_path: "/remote".to_owned(),
                capabilities: DriveProviderKind::Pan123.capabilities(),
                gateway: Arc::new(NoopLibraryGateway),
            }));
        let media_library: MediaLibraryRepo = Arc::new(InMemoryMediaLibraryRepo::default());
        let import_service = TransferWorkflow::new(
            drive_registry,
            media_library,
            LibraryLockCoordinator::new(),
            ImportLocalStore::new(
                NoopFileStore,
                "/remote".into(),
                "/local".into(),
                "http://127.0.0.1:3100/d".into(),
            ),
            Arc::new(NoopLibraryUpdateNotifier),
        );
        let identify_service = MediaIdentifyService::new(NoopMetadataCatalog, NoopTitleExtractor);
        let share_resolver: ShareResolverHandle = Arc::new(RejectUnsupportedShareResolver);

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
